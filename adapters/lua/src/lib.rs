#![forbid(unsafe_code)]
//! # `comfort-adapter-lua`
//!
//! Capability-sandboxed gameplay scripting (**C5 + P3**):
//! - **Zero-C-Dependency Embedded `ComfortScriptVm`**: Deterministic rule/quest scripting language
//!   supporting integer/string variables, arithmetic, conditionals, bounded `repeat N { ... }`
//!   loops, and explicit capability-gated host actions (`emit_event`, `set_var`, `grant_score`).
//!   Enforces strict instruction fuel, memory byte quota, and nesting depth limits with zero unsafe
//!   or external runtime dependencies.
//! - **Optional `luau` Feature (`LuauSandbox`)**: Embeds Roblox Luau (`mlua` with `luau` feature)
//!   in strict sandbox mode (`sandbox(true)`), enforcing `set_memory_limit`, VM interrupt fuel
//!   counting (`max_instructions`), and capability-filtered host bindings with zero filesystem,
//!   network, or OS process access.
//!
//! ## Examples
//!
//! ```
//! use std::collections::HashMap;
//! use comfort_adapter_lua::{ComfortScriptVm, ScriptCapability, ScriptSandboxConfig};
//!
//! let mut cfg = ScriptSandboxConfig::default();
//! cfg.capabilities.insert(ScriptCapability::EmitEvents);
//! let vm = ComfortScriptVm::new(cfg);
//!
//! let mut inputs = HashMap::new();
//! inputs.insert("streak".to_owned(), 3);
//! let out = vm.execute("set score 10\nmul score streak\nemit bonus ready", &inputs)?;
//! assert_eq!(out.vars.get("score"), Some(&30));
//! assert_eq!(out.emitted_events.len(), 1);
//! # Ok::<(), comfort_core::ComfortError>(())
//! ```

use std::collections::{HashMap, HashSet};

use comfort_core::{ComfortError, ComfortResult};
use comfort_engine::GameEvent;
use serde::{Deserialize, Serialize};

pub mod plugin;
pub mod subprocess;

/// Explicit capabilities that an operator must grant before a script can invoke host actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScriptCapability {
    /// Read and mutate script-scoped state variables.
    StateVars,
    /// Emit custom gameplay events onto the engine [`comfort_engine::EventBus`].
    EmitEvents,
    /// Award bounded activity/minigame points.
    GrantScore,
}

/// Hard resource isolation limits for a single script execution invocation.
#[derive(Clone, Debug)]
pub struct ScriptSandboxConfig {
    /// Maximum VM instructions / statements allowed before aborting with `FuelExhausted`.
    pub max_instructions: u64,
    /// Maximum guest heap / state allocation in bytes.
    pub max_memory_bytes: usize,
    /// Maximum control-flow nesting / call recursion depth.
    pub max_depth: usize,
    /// Explicit allowlist of host capabilities (deny-by-default!).
    pub capabilities: HashSet<ScriptCapability>,
}

impl Default for ScriptSandboxConfig {
    fn default() -> Self {
        let mut caps = HashSet::new();
        caps.insert(ScriptCapability::StateVars);
        Self {
            max_instructions: 10_000,
            max_memory_bytes: 65_536,
            max_depth: 16,
            capabilities: caps,
        }
    }
}

fn check_deadline(deadline: std::time::Instant) -> ComfortResult<()> {
    if std::time::Instant::now() >= deadline {
        return Err(ComfortError::script("script deadline exceeded"));
    }
    Ok(())
}

fn validate_script_input(
    config: &ScriptSandboxConfig,
    source: &str,
    inputs: &HashMap<String, i64>,
) -> ComfortResult<()> {
    let input_bytes = inputs.keys().fold(source.len(), |total, key| {
        total
            .saturating_add(key.len())
            .saturating_add(std::mem::size_of::<(String, i64)>())
    });
    if config.max_depth > 128 {
        return Err(ComfortError::config("script nesting ceiling exceeds 128"));
    }
    if input_bytes > config.max_memory_bytes {
        return Err(ComfortError::limit_exceeded(
            "script inputs exceed memory budget",
        ));
    }
    Ok(())
}

/// Side-effect output collected deterministically from a sandboxed script run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptExecutionOutcome {
    /// Total instructions consumed (`<= max_instructions`).
    pub instructions_used: u64,
    /// Peak bytes tracked in guest variables (`<= max_memory_bytes`).
    pub memory_bytes_used: usize,
    /// Final integer variables produced by the script.
    pub vars: HashMap<String, i64>,
    /// Gameplay events emitted via `emit_event` (if `ScriptCapability::EmitEvents` was granted).
    pub emitted_events: Vec<GameEvent>,
    /// Awarded score delta (if `ScriptCapability::GrantScore` was granted).
    pub score_awarded: i64,
}

/// Pure-Rust, zero-C-dependency deterministic rule & quest script sandbox.
///
/// Supported line-oriented DSL commands:
/// - `set <var> <int_or_var>`
/// - `add <var> <int_or_var>`
/// - `sub <var> <int_or_var>`
/// - `mul <var> <int_or_var>`
/// - `if_gt <lhs> <rhs> {` ... `}`
/// - `if_eq <lhs> <rhs> {` ... `}`
/// - `repeat <count> {` ... `}`
/// - `emit <topic> <payload>` (requires [`ScriptCapability::EmitEvents`])
/// - `grant_score <amount>` (requires [`ScriptCapability::GrantScore`])
#[derive(Debug)]
pub struct ComfortScriptVm {
    cfg: ScriptSandboxConfig,
}

impl ComfortScriptVm {
    /// Creates a sandboxed script VM enforcing `cfg`.
    pub fn new(cfg: ScriptSandboxConfig) -> Self {
        Self { cfg }
    }

    /// Executes `source` with initial integer bindings `inputs`, aborting cleanly if fuel, memory,
    /// depth, or capability limits are violated.
    pub fn execute(
        &self,
        source: &str,
        inputs: &HashMap<String, i64>,
    ) -> ComfortResult<ScriptExecutionOutcome> {
        self.execute_until(
            source,
            inputs,
            std::time::Instant::now() + std::time::Duration::from_millis(500),
        )
    }

    /// Runs with a cooperative monotonic deadline and the configured fuel cap.
    /// Use the subprocess sandbox for a hard wall-clock bound.
    ///
    /// ```
    /// let vm=comfort_adapter_lua::ComfortScriptVm::new(Default::default());
    /// assert!(vm.execute_until("",&Default::default(),std::time::Instant::now()).is_err());
    /// ```
    pub fn execute_until(
        &self,
        source: &str,
        inputs: &HashMap<String, i64>,
        deadline: std::time::Instant,
    ) -> ComfortResult<ScriptExecutionOutcome> {
        check_deadline(deadline)?;
        validate_script_input(&self.cfg, source, inputs)?;
        let lines: Vec<&str> = source
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("--"))
            .collect();

        let mut outcome = ScriptExecutionOutcome {
            vars: inputs.clone(),
            ..ScriptExecutionOutcome::default()
        };
        outcome.memory_bytes_used = Self::estimate_mem(&outcome);
        if outcome.memory_bytes_used > self.cfg.max_memory_bytes {
            return Err(ComfortError::limit_exceeded(
                "initial script memory exceeds limit",
            ));
        }

        self.exec_block(&lines, 0, lines.len(), 0, &mut outcome, deadline)?;
        check_deadline(deadline)?;
        Ok(outcome)
    }

    fn consume_fuel(&self, outcome: &mut ScriptExecutionOutcome) -> ComfortResult<()> {
        outcome.instructions_used = outcome.instructions_used.saturating_add(1);
        if outcome.instructions_used > self.cfg.max_instructions {
            return Err(ComfortError::script(format!(
                "script instruction fuel exhausted ({})",
                self.cfg.max_instructions
            )));
        }
        Ok(())
    }

    fn check_memory(&self, outcome: &mut ScriptExecutionOutcome) -> ComfortResult<()> {
        let used = Self::estimate_mem(outcome);
        outcome.memory_bytes_used = outcome.memory_bytes_used.max(used);
        if used > self.cfg.max_memory_bytes {
            return Err(ComfortError::script(format!(
                "script memory limit exceeded ({} > {})",
                used, self.cfg.max_memory_bytes
            )));
        }
        Ok(())
    }

    fn estimate_mem(outcome: &ScriptExecutionOutcome) -> usize {
        let var_bytes: usize = outcome.vars.keys().map(|k| k.len() + 16).sum();
        let ev_bytes: usize = outcome
            .emitted_events
            .iter()
            .map(|e| match e {
                GameEvent::Custom { topic, payload } => topic.len() + payload.len() + 32,
                _ => 32,
            })
            .sum();
        var_bytes + ev_bytes
    }

    fn resolve_val(token: &str, vars: &HashMap<String, i64>) -> ComfortResult<i64> {
        if let Ok(n) = token.parse::<i64>() {
            return Ok(n);
        }
        vars.get(token)
            .copied()
            .ok_or_else(|| ComfortError::script("undefined script variable"))
    }

    fn find_matching_brace(lines: &[&str], open_idx: usize, end: usize) -> ComfortResult<usize> {
        let mut depth = 0usize;
        for (i, line) in lines.iter().enumerate().take(end).skip(open_idx) {
            if line.ends_with('{') {
                depth += 1;
            } else if *line == "}" {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(i);
                }
            }
        }
        Err(ComfortError::script("unclosed '{' block in script"))
    }

    fn exec_block(
        &self,
        lines: &[&str],
        start: usize,
        end: usize,
        depth: usize,
        outcome: &mut ScriptExecutionOutcome,
        deadline: std::time::Instant,
    ) -> ComfortResult<()> {
        if depth > self.cfg.max_depth.min(64) {
            return Err(ComfortError::script("script nesting depth limit exceeded"));
        }
        let mut pc = start;
        while pc < end {
            check_deadline(deadline)?;
            self.consume_fuel(outcome)?;
            let line = lines[pc];
            if line == "}" {
                return Err(ComfortError::script("unexpected '}'"));
            }
            let parts: Vec<&str> = line.split_whitespace().take(5).collect();
            match parts.as_slice() {
                ["set", name, expr] => {
                    self.require_cap(ScriptCapability::StateVars)?;
                    let val = Self::resolve_val(expr, &outcome.vars)?;
                    outcome.vars.insert((*name).to_owned(), val);
                    self.check_memory(outcome)?;
                    pc += 1;
                }
                ["add", name, expr] => {
                    self.require_cap(ScriptCapability::StateVars)?;
                    let rhs = Self::resolve_val(expr, &outcome.vars)?;
                    let lhs = Self::resolve_val(name, &outcome.vars)?;
                    outcome
                        .vars
                        .insert((*name).to_owned(), lhs.saturating_add(rhs));
                    pc += 1;
                }
                ["sub", name, expr] => {
                    self.require_cap(ScriptCapability::StateVars)?;
                    let rhs = Self::resolve_val(expr, &outcome.vars)?;
                    let lhs = Self::resolve_val(name, &outcome.vars)?;
                    outcome
                        .vars
                        .insert((*name).to_owned(), lhs.saturating_sub(rhs));
                    pc += 1;
                }
                ["mul", name, expr] => {
                    self.require_cap(ScriptCapability::StateVars)?;
                    let rhs = Self::resolve_val(expr, &outcome.vars)?;
                    let lhs = Self::resolve_val(name, &outcome.vars)?;
                    outcome
                        .vars
                        .insert((*name).to_owned(), lhs.saturating_mul(rhs));
                    pc += 1;
                }
                ["if_gt", lhs_tok, rhs_tok, "{"] => {
                    let close_idx = Self::find_matching_brace(lines, pc, end)?;
                    let lhs = Self::resolve_val(lhs_tok, &outcome.vars)?;
                    let rhs = Self::resolve_val(rhs_tok, &outcome.vars)?;
                    if lhs > rhs {
                        self.exec_block(lines, pc + 1, close_idx, depth + 1, outcome, deadline)?;
                    }
                    pc = close_idx + 1;
                }
                ["if_eq", lhs_tok, rhs_tok, "{"] => {
                    let close_idx = Self::find_matching_brace(lines, pc, end)?;
                    let lhs = Self::resolve_val(lhs_tok, &outcome.vars)?;
                    let rhs = Self::resolve_val(rhs_tok, &outcome.vars)?;
                    if lhs == rhs {
                        self.exec_block(lines, pc + 1, close_idx, depth + 1, outcome, deadline)?;
                    }
                    pc = close_idx + 1;
                }
                ["repeat", count_tok, "{"] => {
                    let close_idx = Self::find_matching_brace(lines, pc, end)?;
                    let count = Self::resolve_val(count_tok, &outcome.vars)?;
                    if count < 0 {
                        return Err(ComfortError::script("repeat count must be >= 0"));
                    }
                    for _ in 0..count {
                        check_deadline(deadline)?;
                        self.consume_fuel(outcome)?;
                        self.exec_block(lines, pc + 1, close_idx, depth + 1, outcome, deadline)?;
                    }
                    pc = close_idx + 1;
                }
                ["emit", topic, payload] => {
                    self.require_cap(ScriptCapability::EmitEvents)?;
                    outcome.emitted_events.push(GameEvent::Custom {
                        topic: (*topic).to_owned(),
                        payload: (*payload).to_owned(),
                    });
                    self.check_memory(outcome)?;
                    pc += 1;
                }
                ["grant_score", amount_tok] => {
                    self.require_cap(ScriptCapability::GrantScore)?;
                    let amt = Self::resolve_val(amount_tok, &outcome.vars)?;
                    if !(0..=100_000).contains(&amt) {
                        return Err(ComfortError::script("grant_score outside allowed bounds"));
                    }
                    outcome.score_awarded = outcome
                        .score_awarded
                        .checked_add(amt)
                        .filter(|n| *n <= 100_000)
                        .ok_or_else(|| {
                            ComfortError::limit_exceeded("script score budget exceeded")
                        })?;
                    pc += 1;
                }
                _ => return Err(ComfortError::script("invalid script syntax")),
            }
        }
        Ok(())
    }

    fn require_cap(&self, cap: ScriptCapability) -> ComfortResult<()> {
        if self.cfg.capabilities.contains(&cap) {
            Ok(())
        } else {
            Err(ComfortError::forbidden(format!(
                "script lacks required capability {cap:?}"
            )))
        }
    }
}

/// Optional Roblox Luau VM sandbox (available when compiled with `--features luau`).
#[cfg(feature = "luau")]
pub mod luau_vm {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    use comfort_core::{ComfortError, ComfortResult};
    use comfort_engine::GameEvent;
    use mlua::{Lua, VmState};

    use super::{
        validate_script_input, ScriptCapability, ScriptExecutionOutcome, ScriptSandboxConfig,
    };

    /// Capability-sandboxed Roblox Luau VM enforcing instruction interrupts and byte memory caps.
    #[derive(Debug)]
    pub struct LuauSandbox {
        cfg: ScriptSandboxConfig,
    }

    impl LuauSandbox {
        /// Creates a Luau sandbox with `cfg`.
        pub fn new(cfg: ScriptSandboxConfig) -> Self {
            Self { cfg }
        }

        /// Executes Luau source inside an isolated `sandbox(true)` VM instance.
        pub fn execute(
            &self,
            luau_source: &str,
            inputs: &HashMap<String, i64>,
        ) -> ComfortResult<ScriptExecutionOutcome> {
            self.execute_until(
                luau_source,
                inputs,
                std::time::Instant::now() + std::time::Duration::from_millis(500),
            )
        }

        /// Checks the deadline on entry, Luau interrupts and before returning output.
        /// Native callbacks and compilation are not preemptible.
        ///
        /// ```
        /// let vm=comfort_adapter_lua::luau_vm::LuauSandbox::new(Default::default());
        /// assert!(vm.execute_until("",&Default::default(),std::time::Instant::now()).is_err());
        /// ```
        pub fn execute_until(
            &self,
            luau_source: &str,
            inputs: &HashMap<String, i64>,
            deadline: std::time::Instant,
        ) -> ComfortResult<ScriptExecutionOutcome> {
            super::check_deadline(deadline)?;
            validate_script_input(&self.cfg, luau_source, inputs)?;
            let lua = Lua::new();

            let state_table = lua
                .create_table()
                .map_err(|e| ComfortError::script(e.to_string()))?;
            for (k, v) in inputs {
                state_table
                    .set(k.as_str(), *v)
                    .map_err(|e| ComfortError::script(e.to_string()))?;
            }
            lua.globals()
                .set("ctx", state_table.clone())
                .map_err(|e| ComfortError::script(e.to_string()))?;

            let events_shared = Arc::new(std::sync::Mutex::new((Vec::<GameEvent>::new(), 0_usize)));
            if self
                .cfg
                .capabilities
                .contains(&ScriptCapability::EmitEvents)
            {
                let ev_ref = Arc::clone(&events_shared);
                let max_event_bytes = self.cfg.max_memory_bytes;
                let emit_fn = lua
                    .create_function(move |_, (topic, payload): (mlua::String, mlua::String)| {
                        let topic = topic.to_str()?;
                        let payload = payload.to_str()?;
                        let mut events = ev_ref.lock().map_err(|_| {
                            mlua::Error::RuntimeError("Luau event output unavailable".into())
                        })?;
                        let used = events
                            .1
                            .saturating_add(std::mem::size_of::<GameEvent>())
                            .saturating_add(topic.len())
                            .saturating_add(payload.len());
                        if used > max_event_bytes {
                            return Err(mlua::Error::RuntimeError(
                                "Luau event output exceeds memory budget".into(),
                            ));
                        }
                        events.0.push(GameEvent::Custom {
                            topic: topic.to_owned(),
                            payload: payload.to_owned(),
                        });
                        events.1 = used;
                        Ok(())
                    })
                    .map_err(|e| ComfortError::script(e.to_string()))?;
                lua.globals()
                    .set("emit_event", emit_fn)
                    .map_err(|e| ComfortError::script(e.to_string()))?;
            }

            lua.sandbox(true)
                .map_err(|e| ComfortError::script(format!("Luau sandbox init failed: {e}")))?;
            state_table.set_readonly(false);

            let baseline_mem = lua.used_memory();
            // Luau's ahead-of-time bytecode compiler allocates ~256 KiB temporary AST/IR scratch space;
            // enforce hard allocator ceiling at baseline + max(max_memory_bytes, 512 KiB), and verify
            // post-execution retained guest heap against `cfg.max_memory_bytes`.
            let hard_ceiling =
                baseline_mem.saturating_add(self.cfg.max_memory_bytes.max(512 * 1024));
            lua.set_memory_limit(hard_ceiling)
                .map_err(|e| ComfortError::script(format!("Luau mem limit init failed: {e}")))?;

            let steps = Arc::new(AtomicU64::new(0));
            let max_steps = self.cfg.max_instructions;
            let steps_hook = Arc::clone(&steps);
            lua.set_interrupt(move |_| {
                let cur = steps_hook.fetch_add(1, Ordering::Relaxed) + 1;
                if std::time::Instant::now() >= deadline {
                    return Err(mlua::Error::RuntimeError("script deadline exceeded".into()));
                }
                if cur > max_steps {
                    Err(mlua::Error::RuntimeError(
                        "Luau instruction fuel exhausted".into(),
                    ))
                } else {
                    Ok(VmState::Continue)
                }
            });

            lua.load(luau_source)
                .exec()
                .map_err(|e| ComfortError::script(format!("Luau runtime error: {e}")))?;

            let mut out_vars = HashMap::new();
            let mut output_bytes = 0usize;
            for pair in state_table.pairs::<String, i64>() {
                let (k, v) = pair.map_err(|e| ComfortError::script(e.to_string()))?;
                output_bytes = output_bytes
                    .saturating_add(k.len())
                    .saturating_add(std::mem::size_of::<(String, i64)>());
                if output_bytes > self.cfg.max_memory_bytes {
                    return Err(ComfortError::limit_exceeded(
                        "Luau variable output exceeds memory budget",
                    ));
                }
                out_vars.insert(k, v);
            }
            if !self.cfg.capabilities.contains(&ScriptCapability::StateVars) && &out_vars != inputs
            {
                return Err(ComfortError::forbidden(
                    "Luau state changes require StateVars",
                ));
            }
            let (emitted, emitted_bytes) = std::mem::take(
                &mut *events_shared
                    .lock()
                    .map_err(|_| ComfortError::script("Luau event output unavailable"))?,
            );

            let _ = lua.gc_collect();
            let retained = lua.used_memory().saturating_sub(baseline_mem);
            let accounted = retained.max(output_bytes).saturating_add(emitted_bytes);
            if accounted > self.cfg.max_memory_bytes {
                return Err(ComfortError::script(format!(
                    "Luau retained memory {} exceeds max_memory_bytes {}",
                    accounted, self.cfg.max_memory_bytes
                )));
            }

            super::check_deadline(deadline)?;
            Ok(ScriptExecutionOutcome {
                instructions_used: steps.load(Ordering::Relaxed),
                memory_bytes_used: accounted,
                vars: out_vars,
                emitted_events: emitted,
                score_awarded: 0,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cumulative_award_is_limited() {
        let mut cfg = ScriptSandboxConfig::default();
        cfg.capabilities.insert(ScriptCapability::GrantScore);
        assert!(ComfortScriptVm::new(cfg)
            .execute("grant_score 100000\ngrant_score 1", &HashMap::new())
            .is_err());
    }

    #[test]
    fn sandbox_executes_valid_script_and_aborts_infinite_or_unprivileged_scripts() {
        let mut cfg = ScriptSandboxConfig {
            max_instructions: 50,
            ..ScriptSandboxConfig::default()
        };
        cfg.capabilities.insert(ScriptCapability::EmitEvents);

        let vm = ComfortScriptVm::new(cfg);
        let mut inputs = HashMap::new();
        inputs.insert("combo".into(), 3);

        let ok = vm
            .execute(
                "
                set points 10
                repeat combo {
                    add points 5
                }
                if_gt points 20 {
                    emit streak_bonus unlocked
                }
                ",
                &inputs,
            )
            .expect("valid script");
        assert_eq!(ok.vars.get("points"), Some(&25));
        assert_eq!(ok.emitted_events.len(), 1);

        // Capability denial when GrantScore is not in allowlist:
        assert!(vm.execute("grant_score 500", &inputs).is_err());

        // Fuel exhaustion on runaway loop (> 50 instructions):
        let runaway = vm.execute(
            "
            set x 0
            repeat 999999 {
                add x 1
            }
            ",
            &inputs,
        );
        assert!(runaway.is_err());
    }

    #[cfg(feature = "luau")]
    #[test]
    fn luau_sandbox_enforces_fuel_and_capabilities() {
        let mut cfg = ScriptSandboxConfig {
            max_instructions: 200,
            ..ScriptSandboxConfig::default()
        };
        cfg.capabilities.insert(ScriptCapability::EmitEvents);
        let vm = luau_vm::LuauSandbox::new(cfg);
        let mut inputs = HashMap::new();
        inputs.insert("hp".into(), 40);

        let res = vm
            .execute(
                "ctx.hp = ctx.hp + 15; emit_event('healed', tostring(ctx.hp))",
                &inputs,
            )
            .expect("luau ok");
        assert_eq!(res.vars.get("hp"), Some(&55));
        assert_eq!(res.emitted_events.len(), 1);

        let output_cfg = ScriptSandboxConfig {
            max_memory_bytes: 2048,
            capabilities: [ScriptCapability::EmitEvents].into_iter().collect(),
            ..ScriptSandboxConfig::default()
        };
        let output_vm = luau_vm::LuauSandbox::new(output_cfg);
        assert!(output_vm
            .execute("ctx.new_value = 1", &HashMap::new())
            .is_err());
        let output_error = output_vm.execute(
            "local message = string.rep('a', 512); for i=1,10 do emit_event('message', message) end",
            &HashMap::new(),
        ).expect_err("host event cap");
        assert!(output_error
            .to_string()
            .contains("event output exceeds memory budget"));

        // Infinite loop killed by Luau VM interrupt fuel budget!
        assert!(vm.execute("while true do end", &inputs).is_err());
        // Memory bomb killed by Luau hard allocator cap!
        assert!(vm
            .execute("local bomb = string.rep('A', 1048576)", &inputs)
            .is_err());
    }
}
