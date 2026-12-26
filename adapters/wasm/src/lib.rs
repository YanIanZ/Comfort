#![forbid(unsafe_code)]
//! # `comfort-adapter-wasm`
//!
//! Optional capability-sandboxed WebAssembly plugin runtime (**H8 / ADR 0006**) powered by
//! [`wasmi`] (`2.0`).
//!
//! ## Security & Isolation Invariants
//! - **Excluded from `minimal`**: Keeps `comfort` `--features minimal` free of WASM runtime weight.
//! - **Deny-by-default imports (zero WASI)**: Guests cannot import `wasi_snapshot_preview1`,
//!   filesystem, socket, clock, or random syscalls. Only explicitly granted `"comfort"` host
//!   functions matching [`ScriptSandboxConfig::capabilities`] are linked; undeclared or ungranted
//!   imports fail module validation with [`comfort_core::ErrorKind::Forbidden`].
//! - **Deterministic fuel termination**: `wasmi::Config::consume_fuel(true)` bounds every guest
//!   call to `sandbox.max_instructions`.
//! - **Hard linear-memory & instance limits**: `wasmi::StoreLimitsBuilder` restricts each store
//!   to at most `1` memory, `1` table (`<= 256` elements), `1` instance, and
//!   `sandbox.max_memory_bytes` (`trap_on_grow_failure(true)`).
//! - **Bounded module & host-output budgets**: Caps `.wasm` binary input bytes (`max_module_bytes`)
//!   and host-side variable/event allocations (`max_host_output_bytes`).
//!
//! ## Examples
//!
//! ```
//! use std::collections::HashMap;
//! use comfort_adapter_wasm::{WasmSandbox, WasmSandboxConfig};
//!
//! // Minimal valid WebAssembly module exporting `(func (export "on_tick"))`:
//! let wasm_noop: &[u8] = &[
//!     0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // magic + version 1
//!     0x01, 0x04, 0x01, 0x60, 0x00, 0x00,             // type 0: () -> ()
//!     0x03, 0x02, 0x01, 0x00,                         // func 0 uses type 0
//!     0x07, 0x0b, 0x01, 0x07, b'o', b'n', b'_', b't', b'i', b'c', b'k', 0x00, 0x00,
//!     0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b,             // code: empty body + end
//! ];
//!
//! let sandbox = WasmSandbox::new(WasmSandboxConfig::default())?;
//! let module = sandbox.compile(wasm_noop)?;
//! let outcome = sandbox.execute(&module, "on_tick", &HashMap::new())?;
//! assert_eq!(outcome.score_awarded, 0);
//! # Ok::<(), comfort_core::ComfortError>(())
//! ```

use std::collections::HashMap;
use std::sync::Arc;

pub use comfort_adapter_lua::plugin::{
    HookDispatch, PluginHook, PluginHookFn, PluginManifest, PluginRegistry, PluginStatus,
    RegisteredPlugin, RegistryLimits,
};
pub use comfort_adapter_lua::{ScriptCapability, ScriptExecutionOutcome, ScriptSandboxConfig};
use comfort_core::{ComfortError, ComfortResult};
use comfort_engine::GameEvent;
use wasmi::{
    Caller, Config, Engine, Extern, ExternType, Linker, Module, Store, StoreLimits,
    StoreLimitsBuilder,
};

const HOST_MODULE: &str = "comfort";
const MAX_KEY_BYTES: usize = 64;
const MAX_TOPIC_BYTES: usize = 64;
const MAX_PAYLOAD_BYTES: usize = 4096;
const MAX_SCORE_PER_CALL: i64 = 100_000;

/// Configuration for the `wasmi`-backed WebAssembly plugin sandbox.
#[derive(Clone, Debug)]
pub struct WasmSandboxConfig {
    /// Shared script capability allowlist, instruction fuel, and linear-memory ceiling.
    pub sandbox: ScriptSandboxConfig,
    /// Maximum `.wasm` module binary size accepted for compilation (default: `512 KiB`).
    pub max_module_bytes: usize,
    /// Maximum cumulative host-side output bytes (`vars` + `emitted_events`) per invocation.
    pub max_host_output_bytes: usize,
}

impl Default for WasmSandboxConfig {
    fn default() -> Self {
        // One WebAssembly linear-memory page is 64 KiB; default to 2 pages (128 KiB).
        let sandbox = ScriptSandboxConfig {
            max_memory_bytes: 128 * 1024,
            max_instructions: 50_000,
            ..ScriptSandboxConfig::default()
        };
        Self {
            sandbox,
            max_module_bytes: 512 * 1024,
            max_host_output_bytes: 32 * 1024,
        }
    }
}

impl WasmSandboxConfig {
    /// Validates sandbox bounds before creating an engine.
    pub fn validate(&self) -> ComfortResult<()> {
        if self.sandbox.max_instructions == 0 {
            return Err(ComfortError::config(
                "wasm max_instructions fuel must be > 0",
            ));
        }
        if self.sandbox.max_memory_bytes == 0 || self.sandbox.max_memory_bytes > 64 * 1024 * 1024 {
            return Err(ComfortError::config(
                "wasm max_memory_bytes must be 1..=67108864",
            ));
        }
        if self.max_module_bytes < 8 || self.max_module_bytes > 8 * 1024 * 1024 {
            return Err(ComfortError::config(
                "wasm max_module_bytes must be 8..=8388608",
            ));
        }
        if self.max_host_output_bytes == 0 || self.max_host_output_bytes > 4 * 1024 * 1024 {
            return Err(ComfortError::config(
                "wasm max_host_output_bytes must be 1..=4194304",
            ));
        }
        Ok(())
    }
}

/// Validated, pre-compiled WebAssembly plugin module bound to a [`WasmSandbox`].
pub struct CompiledWasmPlugin {
    module: Module,
    byte_len: usize,
}

impl std::fmt::Debug for CompiledWasmPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledWasmPlugin")
            .field("byte_len", &self.byte_len)
            .finish_non_exhaustive()
    }
}

impl CompiledWasmPlugin {
    /// Original `.wasm` binary length in bytes.
    pub fn byte_len(&self) -> usize {
        self.byte_len
    }
}

struct GuestStoreState {
    limits: StoreLimits,
    vars: HashMap<String, i64>,
    emitted_events: Vec<GameEvent>,
    score_awarded: i64,
    host_output_bytes: usize,
    max_host_output_bytes: usize,
    max_memory_bytes: usize,
    host_violation: Option<ComfortError>,
}

/// Capability-sandboxed `wasmi` runtime enforcing fuel, memory, and import isolation.
pub struct WasmSandbox {
    cfg: WasmSandboxConfig,
    engine: Engine,
}

impl std::fmt::Debug for WasmSandbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WasmSandbox")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

impl WasmSandbox {
    /// Creates a fuel-metered `wasmi` sandbox with `cfg`.
    pub fn new(cfg: WasmSandboxConfig) -> ComfortResult<Self> {
        cfg.validate()?;
        let mut engine_cfg = Config::default();
        engine_cfg.consume_fuel(true);
        let engine = Engine::new(&engine_cfg);
        Ok(Self { cfg, engine })
    }

    /// Returns the sandbox configuration.
    pub fn config(&self) -> &WasmSandboxConfig {
        &self.cfg
    }

    /// Validates `.wasm` binary bounds, compiles bytecode, and enforces deny-by-default imports.
    pub fn compile(&self, wasm_bytes: &[u8]) -> ComfortResult<CompiledWasmPlugin> {
        if wasm_bytes.len() > self.cfg.max_module_bytes {
            return Err(ComfortError::limit_exceeded(format!(
                "wasm module ({} bytes) exceeds max_module_bytes ({})",
                wasm_bytes.len(),
                self.cfg.max_module_bytes
            )));
        }
        if !wasm_bytes.starts_with(b"\0asm") {
            return Err(ComfortError::validation(
                "wasm module must start with binary \\0asm magic header",
            ));
        }

        let module = Module::new(&self.engine, wasm_bytes)
            .map_err(|err| ComfortError::script(format!("wasm compile failed: {err}")))?;

        let mut memory_exports = 0usize;
        for export in module.exports() {
            if let ExternType::Memory(mem_ty) = export.ty() {
                memory_exports += 1;
                let min_bytes = usize::try_from(mem_ty.minimum())
                    .unwrap_or(usize::MAX)
                    .saturating_mul(65_536);
                if min_bytes > self.cfg.sandbox.max_memory_bytes {
                    return Err(ComfortError::limit_exceeded(format!(
                        "wasm initial memory ({min_bytes} bytes) exceeds max_memory_bytes ({})",
                        self.cfg.sandbox.max_memory_bytes
                    )));
                }
            }
        }
        if memory_exports > 1 {
            return Err(ComfortError::validation(
                "wasm guest must not export more than one linear memory",
            ));
        }

        for import in module.imports() {
            if import.module() != HOST_MODULE {
                return Err(ComfortError::forbidden(format!(
                    "undeclared wasm import module '{}' (WASI and external imports are disabled)",
                    import.module()
                )));
            }
            if !matches!(import.ty(), ExternType::Func(_)) {
                return Err(ComfortError::forbidden(format!(
                    "unsupported non-function wasm import '{}::{}'",
                    import.module(),
                    import.name()
                )));
            }
            let required_cap = match import.name() {
                "get_var" | "set_var" => ScriptCapability::StateVars,
                "emit_event" => ScriptCapability::EmitEvents,
                "grant_score" => ScriptCapability::GrantScore,
                other => {
                    return Err(ComfortError::forbidden(format!(
                        "undeclared Comfort host import '{HOST_MODULE}::{other}'"
                    )))
                }
            };
            if !self.cfg.sandbox.capabilities.contains(&required_cap) {
                return Err(ComfortError::forbidden(format!(
                    "wasm import '{HOST_MODULE}::{}' requires ungranted capability {required_cap:?}",
                    import.name()
                )));
            }
        }

        Ok(CompiledWasmPlugin {
            module,
            byte_len: wasm_bytes.len(),
        })
    }

    /// Executes exported zero-argument function `export_name` (`() -> ()` or `() -> i32`) in a
    /// fresh isolated [`wasmi::Store`].
    pub fn execute(
        &self,
        plugin: &CompiledWasmPlugin,
        export_name: &str,
        inputs: &HashMap<String, i64>,
    ) -> ComfortResult<ScriptExecutionOutcome> {
        let initial_host_bytes = inputs.keys().fold(0usize, |total, key| {
            total
                .saturating_add(key.len())
                .saturating_add(std::mem::size_of::<(String, i64)>())
        });
        if initial_host_bytes > self.cfg.max_host_output_bytes
            || initial_host_bytes > self.cfg.sandbox.max_memory_bytes
        {
            return Err(ComfortError::limit_exceeded(
                "wasm initial inputs exceed sandbox memory/output budget",
            ));
        }

        let limits = StoreLimitsBuilder::new()
            .memory_size(self.cfg.sandbox.max_memory_bytes)
            .memories(1)
            .tables(1)
            .table_elements(256)
            .instances(1)
            .trap_on_grow_failure(true)
            .build();

        let state = GuestStoreState {
            limits,
            vars: inputs.clone(),
            emitted_events: Vec::new(),
            score_awarded: 0,
            host_output_bytes: initial_host_bytes,
            max_host_output_bytes: self.cfg.max_host_output_bytes,
            max_memory_bytes: self.cfg.sandbox.max_memory_bytes,
            host_violation: None,
        };

        let mut store = Store::new(&self.engine, state);
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(self.cfg.sandbox.max_instructions)
            .map_err(|e| ComfortError::script(format!("failed configuring wasm fuel: {e}")))?;

        let linker = self.build_linker()?;
        let instance = linker
            .instantiate_and_start(&mut store, &plugin.module)
            .map_err(|err| Self::classify_wasmi_err(&mut store, "instantiation", err))?;

        let func = instance.get_func(&store, export_name).ok_or_else(|| {
            ComfortError::not_found(format!("wasm export '{export_name}' not found"))
        })?;

        let call_result = if let Ok(typed) = func.typed::<(), ()>(&store) {
            typed.call(&mut store, ())
        } else if let Ok(typed_i32) = func.typed::<(), i32>(&store) {
            typed_i32.call(&mut store, ()).map(|_| ())
        } else {
            return Err(ComfortError::validation(format!(
                "wasm export '{export_name}' must have signature () -> () or () -> i32"
            )));
        };

        if let Err(err) = call_result {
            return Err(Self::classify_wasmi_err(&mut store, export_name, err));
        }
        if let Some(violation) = store.data_mut().host_violation.take() {
            return Err(violation);
        }

        let remaining_fuel = store.get_fuel().unwrap_or(0);
        let instructions_used = self
            .cfg
            .sandbox
            .max_instructions
            .saturating_sub(remaining_fuel);

        let linear_mem_bytes = instance
            .exports(&store)
            .find_map(|ext| match ext.into_extern() {
                Extern::Memory(mem) => Some(mem.data_size(&store)),
                _ => None,
            })
            .unwrap_or(0);

        let final_state = store.into_data();
        let total_mem_used = linear_mem_bytes.saturating_add(final_state.host_output_bytes);
        if total_mem_used > self.cfg.sandbox.max_memory_bytes
            && linear_mem_bytes > self.cfg.sandbox.max_memory_bytes
        {
            return Err(ComfortError::limit_exceeded(
                "wasm linear memory exceeded sandbox ceiling",
            ));
        }

        Ok(ScriptExecutionOutcome {
            instructions_used,
            memory_bytes_used: total_mem_used,
            vars: final_state.vars,
            emitted_events: final_state.emitted_events,
            score_awarded: final_state.score_awarded,
        })
    }

    /// Registers `manifest` into [`PluginRegistry`] and binds `(hook_name, wasm_export)` pairs
    /// backed by a pre-compiled WebAssembly plugin.
    pub fn register_plugin(
        &self,
        registry: &mut PluginRegistry,
        manifest: PluginManifest,
        wasm_bytes: &[u8],
        hooks: &[(&str, &str)],
    ) -> ComfortResult<()> {
        let hook_sandbox = Arc::new(Self::new(WasmSandboxConfig {
            sandbox: manifest.sandbox.clone(),
            max_module_bytes: self.cfg.max_module_bytes,
            max_host_output_bytes: self.cfg.max_host_output_bytes,
        })?);
        let compiled = Arc::new(hook_sandbox.compile(wasm_bytes)?);
        let plugin_name = manifest.name.clone();
        registry.register(manifest)?;

        for (hook_name, export_name) in hooks {
            let sb = Arc::clone(&hook_sandbox);
            let module = Arc::clone(&compiled);
            let export = (*export_name).to_owned();
            if let Err(err) = registry.install_hook(
                &plugin_name,
                hook_name,
                Box::new(move |seed| {
                    let out = sb.execute(&module, &export, &seed.vars)?;
                    Ok(out.emitted_events)
                }),
            ) {
                let _ = registry.unregister(&plugin_name);
                return Err(err);
            }
        }
        Ok(())
    }

    fn classify_wasmi_err(
        store: &mut Store<GuestStoreState>,
        phase: &str,
        err: wasmi::Error,
    ) -> ComfortError {
        if let Some(violation) = store.data_mut().host_violation.take() {
            return violation;
        }
        let msg = err.to_string();
        if msg.contains("all fuel consumed") || matches!(store.get_fuel(), Ok(0)) {
            return ComfortError::script(format!("wasm instruction fuel exhausted in {phase}"));
        }
        ComfortError::script(format!("wasm trap in {phase}: {msg}"))
    }

    fn build_linker(&self) -> ComfortResult<Linker<GuestStoreState>> {
        let mut linker = Linker::<GuestStoreState>::new(&self.engine);
        let caps = &self.cfg.sandbox.capabilities;

        if caps.contains(&ScriptCapability::StateVars) {
            linker
                .func_wrap(
                    HOST_MODULE,
                    "get_var",
                    |mut caller: Caller<'_, GuestStoreState>,
                     key_ptr: i32,
                     key_len: i32|
                     -> Result<i64, wasmi::Error> {
                        let key = read_guest_utf8(&mut caller, key_ptr, key_len, MAX_KEY_BYTES)?;
                        Ok(caller.data().vars.get(&key).copied().unwrap_or(0))
                    },
                )
                .map_err(|e| ComfortError::script(format!("linker get_var failed: {e}")))?;

            linker
                .func_wrap(
                    HOST_MODULE,
                    "set_var",
                    |mut caller: Caller<'_, GuestStoreState>,
                     key_ptr: i32,
                     key_len: i32,
                     value: i64|
                     -> Result<i32, wasmi::Error> {
                        let key = read_guest_utf8(&mut caller, key_ptr, key_len, MAX_KEY_BYTES)?;
                        if key.is_empty() {
                            return fail_host(
                                &mut caller,
                                ComfortError::validation("wasm set_var key must not be empty"),
                            );
                        }
                        let added = if caller.data().vars.contains_key(&key) {
                            0
                        } else {
                            key.len().saturating_add(std::mem::size_of::<i64>())
                        };
                        charge_host_output(&mut caller, added)?;
                        caller.data_mut().vars.insert(key, value);
                        Ok(0)
                    },
                )
                .map_err(|e| ComfortError::script(format!("linker set_var failed: {e}")))?;
        }

        if caps.contains(&ScriptCapability::EmitEvents) {
            linker
                .func_wrap(
                    HOST_MODULE,
                    "emit_event",
                    |mut caller: Caller<'_, GuestStoreState>,
                     topic_ptr: i32,
                     topic_len: i32,
                     payload_ptr: i32,
                     payload_len: i32|
                     -> Result<i32, wasmi::Error> {
                        let topic =
                            read_guest_utf8(&mut caller, topic_ptr, topic_len, MAX_TOPIC_BYTES)?;
                        if topic.is_empty() {
                            return fail_host(
                                &mut caller,
                                ComfortError::validation("wasm emit_event topic must not be empty"),
                            );
                        }
                        let payload = read_guest_utf8(
                            &mut caller,
                            payload_ptr,
                            payload_len,
                            MAX_PAYLOAD_BYTES,
                        )?;
                        let cost = topic
                            .len()
                            .saturating_add(payload.len())
                            .saturating_add(std::mem::size_of::<GameEvent>());
                        charge_host_output(&mut caller, cost)?;
                        caller
                            .data_mut()
                            .emitted_events
                            .push(GameEvent::Custom { topic, payload });
                        Ok(0)
                    },
                )
                .map_err(|e| ComfortError::script(format!("linker emit_event failed: {e}")))?;
        }

        if caps.contains(&ScriptCapability::GrantScore) {
            linker
                .func_wrap(
                    HOST_MODULE,
                    "grant_score",
                    |mut caller: Caller<'_, GuestStoreState>,
                     amount: i64|
                     -> Result<i32, wasmi::Error> {
                        if !(0..=MAX_SCORE_PER_CALL).contains(&amount) {
                            return fail_host(
                                &mut caller,
                                ComfortError::validation(
                                    "wasm grant_score outside allowed 0..=100000 range",
                                ),
                            );
                        }
                        let next = caller
                            .data()
                            .score_awarded
                            .checked_add(amount)
                            .filter(|total| *total <= MAX_SCORE_PER_CALL * 10);
                        match next {
                            Some(total) => {
                                caller.data_mut().score_awarded = total;
                                Ok(0)
                            }
                            None => fail_host(
                                &mut caller,
                                ComfortError::limit_exceeded("wasm cumulative score cap exceeded"),
                            ),
                        }
                    },
                )
                .map_err(|e| ComfortError::script(format!("linker grant_score failed: {e}")))?;
        }

        Ok(linker)
    }
}

fn fail_host<T>(
    caller: &mut Caller<'_, GuestStoreState>,
    err: ComfortError,
) -> Result<T, wasmi::Error> {
    let msg = err.to_string();
    caller.data_mut().host_violation = Some(err);
    Err(wasmi::Error::new(msg))
}

fn charge_host_output(
    caller: &mut Caller<'_, GuestStoreState>,
    added_bytes: usize,
) -> Result<(), wasmi::Error> {
    let next = caller.data().host_output_bytes.saturating_add(added_bytes);
    if next > caller.data().max_host_output_bytes || next > caller.data().max_memory_bytes {
        return fail_host(
            caller,
            ComfortError::limit_exceeded(format!(
                "wasm host output ({next} bytes) exceeds budget ({})",
                caller
                    .data()
                    .max_host_output_bytes
                    .min(caller.data().max_memory_bytes)
            )),
        );
    }
    caller.data_mut().host_output_bytes = next;
    Ok(())
}

fn read_guest_utf8(
    caller: &mut Caller<'_, GuestStoreState>,
    ptr: i32,
    len: i32,
    max_len: usize,
) -> Result<String, wasmi::Error> {
    if ptr < 0 || len < 0 {
        return fail_host(
            caller,
            ComfortError::validation("wasm guest slice pointer/length must be non-negative"),
        );
    }
    let ptr = usize::try_from(ptr).unwrap_or(usize::MAX);
    let len = usize::try_from(len).unwrap_or(usize::MAX);
    if len > max_len {
        return fail_host(
            caller,
            ComfortError::limit_exceeded(format!(
                "wasm guest slice ({len} bytes) exceeds {max_len} limit"
            )),
        );
    }
    let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
        return fail_host(
            caller,
            ComfortError::validation("wasm guest must export 'memory' to pass strings"),
        );
    };
    let end = match ptr.checked_add(len) {
        Some(end) => end,
        None => {
            return fail_host(
                caller,
                ComfortError::validation("wasm guest slice overflow"),
            )
        }
    };
    let data = memory.data(&*caller);
    let Some(raw) = data.get(ptr..end) else {
        return fail_host(
            caller,
            ComfortError::validation("wasm guest slice out of linear memory bounds"),
        );
    };
    match std::str::from_utf8(raw) {
        Ok(s) => Ok(s.to_owned()),
        Err(_) => fail_host(
            caller,
            ComfortError::validation("wasm guest string is not valid UTF-8"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use comfort_core::ErrorKind;

    // Minimal pure-Rust WebAssembly binary encoder for deterministic zero-dependency test modules.
    fn push_leb_u32(out: &mut Vec<u8>, mut val: u32) {
        loop {
            let mut byte = (val & 0x7f) as u8;
            val >>= 7;
            if val != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if val == 0 {
                break;
            }
        }
    }

    fn push_leb_i32(out: &mut Vec<u8>, mut val: i32) {
        loop {
            let byte = (val & 0x7f) as u8;
            val >>= 7;
            let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
            out.push(if done { byte } else { byte | 0x80 });
            if done {
                break;
            }
        }
    }

    fn push_leb_i64(out: &mut Vec<u8>, mut val: i64) {
        loop {
            let byte = (val & 0x7f) as u8;
            val >>= 7;
            let done = (val == 0 && (byte & 0x40) == 0) || (val == -1 && (byte & 0x40) != 0);
            out.push(if done { byte } else { byte | 0x80 });
            if done {
                break;
            }
        }
    }

    fn push_name(out: &mut Vec<u8>, s: &str) {
        push_leb_u32(out, u32::try_from(s.len()).expect("len"));
        out.extend_from_slice(s.as_bytes());
    }

    fn push_section(wasm: &mut Vec<u8>, id: u8, payload: &[u8]) {
        wasm.push(id);
        push_leb_u32(wasm, u32::try_from(payload.len()).expect("len"));
        wasm.extend_from_slice(payload);
    }

    /// Builds a valid `.wasm` module reading `combo` via `comfort.get_var`, setting `points` via
    /// `comfort.set_var`, emitting `quest_done:ok` via `comfort.emit_event`, and awarding score
    /// via `comfort.grant_score`, plus exporting `"on_quest"`, `"infinite_loop"`, `"oom_grow"`,
    /// `"bad_ptr"`, `"flood_events"`, and `"trap_now"`.
    fn build_full_plugin_wasm() -> Vec<u8> {
        let mut wasm = b"\0asm\x01\x00\x00\x00".to_vec();

        // Section 1: Types
        // 0: (i32, i32) -> i64          (get_var)
        // 1: (i32, i32, i64) -> i32     (set_var)
        // 2: (i32, i32, i32, i32) -> i32 (emit_event)
        // 3: (i64) -> i32               (grant_score)
        // 4: () -> ()                   (exported hooks)
        let types = [
            0x05, // 5 types
            0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7e, // 0
            0x60, 0x03, 0x7f, 0x7f, 0x7e, 0x01, 0x7f, // 1
            0x60, 0x04, 0x7f, 0x7f, 0x7f, 0x7f, 0x01, 0x7f, // 2
            0x60, 0x01, 0x7e, 0x01, 0x7f, // 3
            0x60, 0x00, 0x00, // 4
        ];
        push_section(&mut wasm, 1, &types);

        // Section 2: Imports (funcs 0..=3)
        let mut imports = Vec::new();
        push_leb_u32(&mut imports, 4);
        for (name, ty_idx) in [
            ("get_var", 0u32),
            ("set_var", 1),
            ("emit_event", 2),
            ("grant_score", 3),
        ] {
            push_name(&mut imports, "comfort");
            push_name(&mut imports, name);
            imports.push(0x00);
            push_leb_u32(&mut imports, ty_idx);
        }
        push_section(&mut wasm, 2, &imports);

        // Section 3: Functions (funcs 4..=9, all type 4)
        push_section(&mut wasm, 3, &[0x06, 4, 4, 4, 4, 4, 4]);

        // Section 5: Memory (1 page minimum = 64 KiB, max 8 pages)
        push_section(&mut wasm, 5, &[0x01, 0x01, 0x01, 0x08]);

        // Section 7: Exports ("memory" + 6 functions)
        let mut exports = Vec::new();
        push_leb_u32(&mut exports, 7);
        push_name(&mut exports, "memory");
        exports.push(0x02);
        exports.push(0x00);
        for (name, fn_idx) in [
            ("on_quest", 4u32),
            ("infinite_loop", 5),
            ("oom_grow", 6),
            ("bad_ptr", 7),
            ("flood_events", 8),
            ("trap_now", 9),
        ] {
            push_name(&mut exports, name);
            exports.push(0x00);
            push_leb_u32(&mut exports, fn_idx);
        }
        push_section(&mut wasm, 7, &exports);

        // Section 10: Code
        let mut bodies: Vec<Vec<u8>> = Vec::new();

        // Func 4: on_quest
        // Data layout at 0: "combo" (0..5), "points" (5..11), "quest_done" (11..21), "ok" (21..23)
        let mut f4 = vec![0x01, 0x01, 0x7e]; // 1 local of i64 ($0)
                                             // local.0 = get_var(0, 5) * 10 + 25
        f4.push(0x41);
        push_leb_i32(&mut f4, 0);
        f4.push(0x41);
        push_leb_i32(&mut f4, 5);
        f4.extend_from_slice(&[0x10, 0x00]); // call get_var
        f4.push(0x42);
        push_leb_i64(&mut f4, 10);
        f4.push(0x7e); // i64.mul
        f4.push(0x42);
        push_leb_i64(&mut f4, 25);
        f4.push(0x7c); // i64.add
        f4.extend_from_slice(&[0x21, 0x00]); // local.set 0
                                             // set_var("points" @ 5..11, local.0)
        f4.push(0x41);
        push_leb_i32(&mut f4, 5);
        f4.push(0x41);
        push_leb_i32(&mut f4, 6);
        f4.extend_from_slice(&[0x20, 0x00, 0x10, 0x01, 0x1a]); // local.get 0, call set_var, drop
                                                               // emit_event("quest_done" @ 11..21, "ok" @ 21..23)
        for v in [11, 10, 21, 2] {
            f4.push(0x41);
            push_leb_i32(&mut f4, v);
        }
        f4.extend_from_slice(&[0x10, 0x02, 0x1a]); // call emit_event, drop
                                                   // grant_score(local.0)
        f4.extend_from_slice(&[0x20, 0x00, 0x10, 0x03, 0x1a]); // call grant_score, drop
        f4.push(0x0b);
        bodies.push(f4);

        // Func 5: infinite_loop -> (loop (br 0))
        bodies.push(vec![0x00, 0x03, 0x40, 0x0c, 0x00, 0x0b, 0x0b]);

        // Func 6: oom_grow -> memory.grow(4 pages = +256 KiB, exceeding 128 KiB cap)
        let mut f6 = vec![0x00, 0x41];
        push_leb_i32(&mut f6, 4);
        f6.extend_from_slice(&[0x40, 0x00, 0x1a, 0x0b]);
        bodies.push(f6);

        // Func 7: bad_ptr -> emit_event(70_000, 10, 21, 2) out of bounds of 64 KiB page
        let mut f7 = vec![0x00];
        for v in [70_000, 10, 21, 2] {
            f7.push(0x41);
            push_leb_i32(&mut f7, v);
        }
        f7.extend_from_slice(&[0x10, 0x02, 0x1a, 0x0b]);
        bodies.push(f7);

        // Func 8: flood_events -> loops 200 times calling emit_event("quest_done", "ok")
        let mut f8 = vec![0x01, 0x01, 0x7f]; // 1 local i32 counter
        f8.extend_from_slice(&[0x03, 0x40]); // loop
        for v in [11, 10, 21, 2] {
            f8.push(0x41);
            push_leb_i32(&mut f8, v);
        }
        f8.extend_from_slice(&[0x10, 0x02, 0x1a]); // call emit_event, drop
        f8.extend_from_slice(&[0x20, 0x00, 0x41, 0x01, 0x6a, 0x22, 0x00]); // local.0 += 1
        f8.push(0x41);
        push_leb_i32(&mut f8, 200);
        f8.extend_from_slice(&[0x49, 0x0d, 0x00]); // i32.lt_u, br_if 0
        f8.extend_from_slice(&[0x0b, 0x0b]);
        bodies.push(f8);

        // Func 9: trap_now -> unreachable (0x00)
        bodies.push(vec![0x00, 0x00, 0x0b]);

        let mut code_sec = Vec::new();
        push_leb_u32(&mut code_sec, u32::try_from(bodies.len()).expect("len"));
        for body in bodies {
            push_leb_u32(&mut code_sec, u32::try_from(body.len()).expect("len"));
            code_sec.extend_from_slice(&body);
        }
        push_section(&mut wasm, 10, &code_sec);

        // Section 11: Data at offset 0 -> "combopointsquest_doneok"
        let literal = b"combopointsquest_doneok";
        let mut data_sec = vec![0x01, 0x00, 0x41, 0x00, 0x0b];
        push_leb_u32(&mut data_sec, u32::try_from(literal.len()).expect("len"));
        data_sec.extend_from_slice(literal);
        push_section(&mut wasm, 11, &data_sec);

        wasm
    }

    fn build_wasi_import_wasm() -> Vec<u8> {
        let mut wasm = b"\0asm\x01\x00\x00\x00".to_vec();
        push_section(&mut wasm, 1, &[0x01, 0x60, 0x00, 0x00]);
        let mut imports = vec![0x01];
        push_name(&mut imports, "wasi_snapshot_preview1");
        push_name(&mut imports, "proc_exit");
        imports.extend_from_slice(&[0x00, 0x00]);
        push_section(&mut wasm, 2, &imports);
        wasm
    }

    fn all_caps_config() -> WasmSandboxConfig {
        let sandbox = ScriptSandboxConfig {
            capabilities: [
                ScriptCapability::StateVars,
                ScriptCapability::EmitEvents,
                ScriptCapability::GrantScore,
            ]
            .into_iter()
            .collect(),
            max_instructions: 5_000,
            max_memory_bytes: 128 * 1024,
            ..ScriptSandboxConfig::default()
        };
        WasmSandboxConfig {
            sandbox,
            max_host_output_bytes: 512,
            ..WasmSandboxConfig::default()
        }
    }

    #[test]
    fn wasm_executes_capability_checked_guest_and_integrates_with_plugin_registry() {
        let wasm = build_full_plugin_wasm();
        let sandbox = WasmSandbox::new(all_caps_config()).expect("sandbox");
        let compiled = sandbox.compile(&wasm).expect("compile");

        let mut inputs = HashMap::new();
        inputs.insert("combo".to_owned(), 4);

        let out = sandbox
            .execute(&compiled, "on_quest", &inputs)
            .expect("execute on_quest");
        assert!(out.instructions_used > 0 && out.instructions_used <= 5_000);
        assert_eq!(out.vars.get("points"), Some(&65));
        assert_eq!(out.score_awarded, 65);
        assert_eq!(
            out.emitted_events,
            vec![GameEvent::Custom {
                topic: "quest_done".to_owned(),
                payload: "ok".to_owned(),
            }]
        );

        // Verify PluginRegistry integration & dispatch
        let granted = sandbox.config().sandbox.capabilities.clone();
        let mut registry = PluginRegistry::new(RegistryLimits::default(), granted.clone());
        let manifest = PluginManifest {
            name: "quest-wasm".to_owned(),
            requested_capabilities: granted,
            sandbox: sandbox.config().sandbox.clone(),
            max_hooks: 2,
        };
        sandbox
            .register_plugin(&mut registry, manifest, &wasm, &[("on_quest", "on_quest")])
            .expect("register wasm plugin");

        let seed = ScriptExecutionOutcome {
            vars: inputs,
            ..ScriptExecutionOutcome::default()
        };
        let dispatch = registry
            .dispatch("quest-wasm", "on_quest", &seed)
            .expect("dispatch wasm hook");
        assert_eq!(dispatch.events.len(), 1);
    }

    #[test]
    fn wasm_rejects_wasi_and_ungranted_capability_imports() {
        let sandbox = WasmSandbox::new(all_caps_config()).expect("sandbox");
        let wasi_err = sandbox
            .compile(&build_wasi_import_wasm())
            .expect_err("WASI import must be forbidden");
        assert_eq!(wasi_err.kind(), ErrorKind::Forbidden);

        // Without GrantScore capability, compiling build_full_plugin_wasm must fail closed.
        let mut restricted_cfg = WasmSandboxConfig::default();
        restricted_cfg
            .sandbox
            .capabilities
            .insert(ScriptCapability::EmitEvents);
        let restricted = WasmSandbox::new(restricted_cfg).expect("restricted sandbox");
        let cap_err = restricted
            .compile(&build_full_plugin_wasm())
            .expect_err("ungranted import must be rejected");
        assert_eq!(cap_err.kind(), ErrorKind::Forbidden);
    }

    #[test]
    fn wasm_isolates_fuel_exhaustion_memory_grow_oob_pointers_output_floods_and_traps() {
        let wasm = build_full_plugin_wasm();
        let sandbox = WasmSandbox::new(all_caps_config()).expect("sandbox");
        let compiled = sandbox.compile(&wasm).expect("compile");
        let empty = HashMap::new();

        // 1. Infinite loop aborted by fuel budget
        let fuel_err = sandbox
            .execute(&compiled, "infinite_loop", &empty)
            .expect_err("infinite loop must exhaust fuel");
        assert_eq!(fuel_err.kind(), ErrorKind::Script);
        assert!(fuel_err.to_string().contains("fuel"));

        // 2. Linear memory.grow past max_memory_bytes traps cleanly
        let mem_err = sandbox
            .execute(&compiled, "oom_grow", &empty)
            .expect_err("memory.grow past limit must trap");
        assert_eq!(mem_err.kind(), ErrorKind::Script);

        // 3. Out-of-bounds host slice pointer rejected cleanly
        let ptr_err = sandbox
            .execute(&compiled, "bad_ptr", &empty)
            .expect_err("OOB pointer must fail validation");
        assert_eq!(ptr_err.kind(), ErrorKind::Validation);

        // 4. Host event flood aborted when max_host_output_bytes (512 B) is exceeded
        let flood_err = sandbox
            .execute(&compiled, "flood_events", &empty)
            .expect_err("event flood must hit host output budget");
        assert_eq!(flood_err.kind(), ErrorKind::LimitExceeded);

        // 5. Explicit guest `unreachable` trap isolated cleanly, and subsequent valid execution works!
        let trap_err = sandbox
            .execute(&compiled, "trap_now", &empty)
            .expect_err("unreachable must trap");
        assert_eq!(trap_err.kind(), ErrorKind::Script);

        let healthy = sandbox
            .execute(&compiled, "on_quest", &empty)
            .expect("sandbox remains healthy after guest traps");
        assert_eq!(healthy.vars.get("points"), Some(&25));
    }
}
