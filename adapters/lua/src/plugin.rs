//! Bounded plugin lifecycle and capability registry.
//!
//! A plugin is a named unit of optional gameplay logic registered by the host
//! with an explicit capability allowlist and resource budget. Registration is
//! deny-by-default: a plugin that requests a capability not granted by the
//! operator fails to register rather than starting with reduced authority.
//!
//! The registry is bounded: it caps the number of live plugins, the number of
//! installed hooks per plugin, and the total host-output byte budget across
//! all plugins, so a misbehaving host integration cannot grow memory without
//! bound.

use std::collections::{HashMap, HashSet};

use comfort_core::{ComfortError, ComfortResult};
use comfort_engine::GameEvent;

use super::{ScriptCapability, ScriptExecutionOutcome, ScriptSandboxConfig};

/// Declares what a plugin may do and how much it may consume.
#[derive(Clone, Debug)]
pub struct PluginManifest {
    /// Stable plugin identifier (non-empty, at most 64 bytes).
    pub name: String,
    /// Capabilities the plugin requests. Registration fails if any requested
    /// capability is not in the operator grant set.
    pub requested_capabilities: HashSet<ScriptCapability>,
    /// Per-invocation sandbox limits applied to every hook execution.
    pub sandbox: ScriptSandboxConfig,
    /// Maximum number of hooks this plugin may install.
    pub max_hooks: usize,
}

impl PluginManifest {
    /// Validates manifest invariants against the operator's grant set.
    pub fn validate(&self, granted: &HashSet<ScriptCapability>) -> ComfortResult<()> {
        let name = self.name.as_str();
        if name.is_empty() || name.len() > 64 {
            return Err(ComfortError::config("plugin name must be 1..=64 bytes"));
        }
        if !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(ComfortError::config(
                "plugin name may contain ASCII alphanumerics, '_' and '-' only",
            ));
        }
        if self.max_hooks == 0 || self.max_hooks > 64 {
            return Err(ComfortError::config("plugin max_hooks must be 1..=64"));
        }
        for cap in &self.requested_capabilities {
            if !granted.contains(cap) {
                return Err(ComfortError::forbidden(format!(
                    "plugin {name} requests ungranted capability {cap:?}"
                )));
            }
        }
        if self.sandbox.max_instructions == 0 {
            return Err(ComfortError::config(
                "plugin sandbox max_instructions must be non-zero",
            ));
        }
        if self.sandbox.max_memory_bytes == 0 {
            return Err(ComfortError::config(
                "plugin sandbox max_memory_bytes must be non-zero",
            ));
        }
        Ok(())
    }
}

/// A registered hook: a function from a script outcome to host actions.
/// Hooks receive the sandboxed outcome and return bounded output events.
pub type PluginHookFn =
    dyn Fn(&ScriptExecutionOutcome) -> ComfortResult<Vec<GameEvent>> + Send + Sync;

/// A named entry point owned by a plugin.
pub struct PluginHook {
    /// Hook identifier unique within the owning plugin (at most 64 bytes).
    pub name: String,
    /// The hook implementation.
    pub handler: Box<PluginHookFn>,
}

impl std::fmt::Debug for PluginHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginHook")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Runtime status of a registered plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    /// Registered and eligible to execute hooks.
    Active,
    /// Registered but not eligible to execute hooks.
    Disabled,
}

/// A plugin registered with the registry.
#[derive(Debug)]
pub struct RegisteredPlugin {
    /// The manifest supplied at registration.
    pub manifest: PluginManifest,
    /// Current lifecycle status.
    pub status: PluginStatus,
    /// Installed hooks, bounded by manifest.max_hooks.
    pub hooks: Vec<PluginHook>,
}

/// Hard limits for the registry itself.
#[derive(Clone, Copy, Debug)]
pub struct RegistryLimits {
    /// Maximum number of registered plugins.
    pub max_plugins: usize,
    /// Maximum total installed hooks across all plugins.
    pub max_total_hooks: usize,
    /// Maximum combined emitted-event payload bytes per hook dispatch.
    pub max_dispatch_output_bytes: usize,
}

impl Default for RegistryLimits {
    fn default() -> Self {
        Self {
            max_plugins: 64,
            max_total_hooks: 256,
            max_dispatch_output_bytes: 64 * 1024,
        }
    }
}

/// Result of dispatching one hook.
#[derive(Debug)]
pub struct HookDispatch {
    /// Plugin that owns the executed hook.
    pub plugin: String,
    /// Hook that was executed.
    pub hook: String,
    /// Events the hook produced (already bounded by the dispatch budget).
    pub events: Vec<GameEvent>,
}

/// Bounded, deny-by-default plugin registry.
#[derive(Debug)]
pub struct PluginRegistry {
    limits: RegistryLimits,
    granted: HashSet<ScriptCapability>,
    plugins: HashMap<String, RegisteredPlugin>,
    total_hooks: usize,
    failures: HashMap<String, u8>,
}

impl PluginRegistry {
    /// Creates a registry with limits and the operator's capability grants.
    pub fn new(limits: RegistryLimits, granted: HashSet<ScriptCapability>) -> Self {
        Self {
            limits,
            granted,
            plugins: HashMap::new(),
            total_hooks: 0,
            failures: HashMap::new(),
        }
    }

    /// Number of live plugins.
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    /// True when no plugin is registered.
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    /// Installs a plugin after validating its manifest against the grant set.
    /// Re-registering an existing name is rejected; a failed registration
    /// leaves the registry unchanged.
    pub fn register(&mut self, manifest: PluginManifest) -> ComfortResult<()> {
        manifest.validate(&self.granted)?;
        if self.plugins.len() >= self.limits.max_plugins {
            return Err(ComfortError::limit_exceeded(format!(
                "plugin registry full: max_plugins={}",
                self.limits.max_plugins
            )));
        }
        if self.total_hooks + manifest.max_hooks > self.limits.max_total_hooks {
            return Err(ComfortError::limit_exceeded(format!(
                "plugin hook budget exceeded: total {} + requested {} > max_total_hooks {}",
                self.total_hooks, manifest.max_hooks, self.limits.max_total_hooks
            )));
        }
        if self.plugins.contains_key(&manifest.name) {
            return Err(ComfortError::conflict(format!(
                "plugin {} already registered",
                manifest.name
            )));
        }
        self.plugins.insert(
            manifest.name.clone(),
            RegisteredPlugin {
                manifest,
                status: PluginStatus::Active,
                hooks: Vec::new(),
            },
        );
        Ok(())
    }

    /// Installs a hook into an active plugin. Hook names must be unique within
    /// the plugin and at most 64 bytes. Fails if the plugin is disabled,
    /// unknown, or the hook count would exceed the plugin's max_hooks.
    pub fn install_hook(
        &mut self,
        plugin: &str,
        name: &str,
        handler: Box<PluginHookFn>,
    ) -> ComfortResult<()> {
        if name.is_empty() || name.len() > 64 {
            return Err(ComfortError::config("hook name must be 1..=64 bytes"));
        }
        let max_hooks = self
            .plugins
            .get(plugin)
            .map(|p| p.manifest.max_hooks)
            .ok_or_else(|| ComfortError::not_found(format!("plugin {plugin} not registered")))?;
        let registered = self.plugins.get_mut(plugin).expect("checked above");
        if registered.status != PluginStatus::Active {
            return Err(ComfortError::conflict(format!(
                "plugin {plugin} is disabled"
            )));
        }
        if registered.hooks.iter().any(|h| h.name == name) {
            return Err(ComfortError::conflict(format!(
                "hook {name} already installed on plugin {plugin}"
            )));
        }
        if registered.hooks.len() >= max_hooks {
            return Err(ComfortError::limit_exceeded(format!(
                "plugin {plugin} hook budget exhausted: max_hooks={max_hooks}"
            )));
        }
        if self.total_hooks >= self.limits.max_total_hooks {
            return Err(ComfortError::limit_exceeded(format!(
                "registry hook budget exhausted: max_total_hooks={}",
                self.limits.max_total_hooks
            )));
        }
        self.total_hooks += 1;
        registered.hooks.push(PluginHook {
            name: name.to_owned(),
            handler,
        });
        Ok(())
    }

    /// Revokes a capability for all current and future registrations.
    /// Affected plugins stay disabled until removed and reconfigured.
    pub fn revoke(&mut self, capability: ScriptCapability) -> usize {
        self.granted.remove(&capability);
        let mut count = 0;
        for plugin in self.plugins.values_mut() {
            if plugin.manifest.requested_capabilities.contains(&capability) {
                plugin.status = PluginStatus::Disabled;
                count += 1;
            }
        }
        count
    }

    /// Runs the built-in interpreter with exactly the manifest grants.
    /// Three consecutive guest failures disable execution until operator review.
    /// Native hook functions are trusted host code outside this sandbox.
    ///
    /// ```
    /// use comfort_adapter_lua::plugin::PluginRegistry;
    /// let mut registry=PluginRegistry::new(Default::default(),Default::default());
    /// assert!(registry.execute_script("unknown","",&Default::default()).is_err());
    /// ```
    pub fn execute_script(
        &mut self,
        plugin: &str,
        source: &str,
        inputs: &HashMap<String, i64>,
    ) -> ComfortResult<ScriptExecutionOutcome> {
        let entry = self
            .plugins
            .get_mut(plugin)
            .ok_or_else(|| ComfortError::not_found("unknown plugin"))?;
        if entry.status != PluginStatus::Active {
            return Err(ComfortError::forbidden("inactive plugin"));
        }
        let mut cfg = entry.manifest.sandbox.clone();
        cfg.capabilities
            .clone_from(&entry.manifest.requested_capabilities);
        let result = crate::ComfortScriptVm::new(cfg).execute(source, inputs);
        if result.is_err() {
            let failures = self
                .failures
                .entry(entry.manifest.name.clone())
                .or_default();
            *failures = failures.saturating_add(1);
            if *failures >= 3 {
                entry.status = PluginStatus::Disabled;
            }
        } else {
            self.failures.remove(plugin);
        }
        result
    }

    /// Enables or disables a plugin. Unknown plugins are an error.
    pub fn set_status(&mut self, plugin: &str, status: PluginStatus) -> ComfortResult<()> {
        let registered = self
            .plugins
            .get_mut(plugin)
            .ok_or_else(|| ComfortError::not_found(format!("plugin {plugin} not registered")))?;
        if status == PluginStatus::Active {
            registered.manifest.validate(&self.granted)?;
            self.failures.remove(plugin);
        }
        registered.status = status;
        Ok(())
    }

    /// Removes a plugin and reclaims its hook budget.
    pub fn unregister(&mut self, plugin: &str) -> ComfortResult<()> {
        let removed = self
            .plugins
            .remove(plugin)
            .ok_or_else(|| ComfortError::not_found(format!("plugin {plugin} not registered")))?;
        self.failures.remove(plugin);
        self.total_hooks -= removed.hooks.len();
        Ok(())
    }

    /// Dispatches one hook if its plugin is active, enforcing the dispatch
    /// output byte budget. Returns the bounded host events.
    pub fn dispatch(
        &self,
        plugin: &str,
        hook: &str,
        outcome: &ScriptExecutionOutcome,
    ) -> ComfortResult<HookDispatch> {
        let registered = self
            .plugins
            .get(plugin)
            .ok_or_else(|| ComfortError::not_found(format!("plugin {plugin} not registered")))?;
        if registered.status != PluginStatus::Active {
            return Err(ComfortError::conflict(format!(
                "plugin {plugin} is disabled"
            )));
        }
        let hook_entry = registered
            .hooks
            .iter()
            .find(|h| h.name == hook)
            .ok_or_else(|| {
                ComfortError::not_found(format!("hook {hook} not installed on plugin {plugin}"))
            })?;
        let events = (hook_entry.handler)(outcome)?;
        if !events.is_empty()
            && !registered
                .manifest
                .requested_capabilities
                .contains(&ScriptCapability::EmitEvents)
        {
            return Err(ComfortError::forbidden("hook lacks EmitEvents"));
        }
        let mut bytes = events
            .len()
            .saturating_mul(std::mem::size_of::<GameEvent>());
        for event in &events {
            bytes = bytes.saturating_add(estimate_event_bytes(event));
        }
        if bytes > self.limits.max_dispatch_output_bytes {
            return Err(ComfortError::limit_exceeded(format!(
                "hook output {bytes} bytes exceeds dispatch budget {}",
                self.limits.max_dispatch_output_bytes
            )));
        }
        Ok(HookDispatch {
            plugin: plugin.to_owned(),
            hook: hook.to_owned(),
            events,
        })
    }

    /// Returns the names of all registered plugins.
    pub fn plugin_names(&self) -> Vec<&str> {
        self.plugins.keys().map(String::as_str).collect()
    }

    /// Returns a snapshot of a plugin's status.
    pub fn status(&self, plugin: &str) -> Option<PluginStatus> {
        self.plugins.get(plugin).map(|p| p.status)
    }
}

fn estimate_event_bytes(event: &GameEvent) -> usize {
    match event {
        GameEvent::Custom { topic, payload } => topic.len().saturating_add(payload.len()),
        _ => 64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn granted(cap: ScriptCapability) -> HashSet<ScriptCapability> {
        [cap].into_iter().collect()
    }

    fn manifest(name: &str, caps: &[ScriptCapability]) -> PluginManifest {
        PluginManifest {
            name: name.to_owned(),
            requested_capabilities: caps.iter().copied().collect(),
            sandbox: ScriptSandboxConfig::default(),
            max_hooks: 1,
        }
    }

    #[test]
    fn manifest_controls_runtime_and_quarantine() {
        let cap = ScriptCapability::StateVars;
        let mut r = PluginRegistry::new(Default::default(), granted(cap));
        r.register(manifest("empty", &[])).unwrap();
        for _ in 0..3 {
            assert!(r
                .execute_script("empty", "set a 1", &HashMap::new())
                .is_err());
        }
        assert_eq!(r.status("empty"), Some(PluginStatus::Disabled));
        r.register(manifest("allowed", &[cap])).unwrap();
        assert!(r
            .execute_script("allowed", "set a 1", &HashMap::new())
            .is_ok());
        assert_eq!(r.revoke(cap), 1);
        assert!(r.set_status("allowed", PluginStatus::Active).is_err());
        assert!(r
            .execute_script("allowed", "set a 1", &HashMap::new())
            .is_err());
    }

    #[test]
    fn registration_is_deny_by_default() {
        let mut registry = PluginRegistry::new(
            RegistryLimits::default(),
            granted(ScriptCapability::StateVars),
        );
        assert!(registry
            .register(manifest("bad-plugin", &[ScriptCapability::EmitEvents]))
            .is_err());
        assert!(registry.is_empty());

        registry
            .register(manifest("good-plugin", &[ScriptCapability::StateVars]))
            .expect("granted capability");
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn hook_install_and_dispatch_respect_status_and_budget() {
        let mut registry = PluginRegistry::new(
            RegistryLimits::default(),
            granted(ScriptCapability::EmitEvents),
        );
        registry
            .register(manifest("hooks", &[ScriptCapability::EmitEvents]))
            .expect("register");

        registry
            .install_hook(
                "hooks",
                "on_score",
                Box::new(|outcome| {
                    Ok(vec![GameEvent::Custom {
                        topic: "score".into(),
                        payload: outcome.score_awarded.to_string(),
                    }])
                }),
            )
            .expect("install");

        let outcome = ScriptExecutionOutcome {
            score_awarded: 7,
            ..ScriptExecutionOutcome::default()
        };
        let dispatch = registry
            .dispatch("hooks", "on_score", &outcome)
            .expect("dispatch");
        assert_eq!(dispatch.events.len(), 1);

        registry
            .set_status("hooks", PluginStatus::Disabled)
            .expect("disable");
        assert!(registry.dispatch("hooks", "on_score", &outcome).is_err());
        registry
            .set_status("hooks", PluginStatus::Active)
            .expect("enable");
        assert!(registry.dispatch("hooks", "on_score", &outcome).is_ok());
    }

    #[test]
    fn registry_limits_are_enforced() {
        let limits = RegistryLimits {
            max_plugins: 1,
            max_total_hooks: 2,
            max_dispatch_output_bytes: 16,
        };
        let mut registry = PluginRegistry::new(limits, granted(ScriptCapability::EmitEvents));
        registry
            .register(manifest("a", &[ScriptCapability::EmitEvents]))
            .expect("first plugin");
        assert!(registry
            .register(manifest("b", &[ScriptCapability::EmitEvents]))
            .is_err());

        registry
            .install_hook("a", "h1", Box::new(|_| Ok(Vec::new())))
            .expect("first hook");
        assert!(registry
            .install_hook("a", "h2", Box::new(|_| Ok(Vec::new())))
            .is_err());

        let mut registry2 = PluginRegistry::new(
            RegistryLimits {
                max_plugins: 8,
                max_total_hooks: 64,
                max_dispatch_output_bytes: 16,
            },
            granted(ScriptCapability::EmitEvents),
        );
        registry2
            .register(manifest("big", &[ScriptCapability::EmitEvents]))
            .expect("register big");
        registry2
            .install_hook(
                "big",
                "h",
                Box::new(|_| {
                    Ok(vec![GameEvent::Custom {
                        topic: "t".into(),
                        payload: "x".repeat(128),
                    }])
                }),
            )
            .expect("install big hook");
        assert!(registry2
            .dispatch("big", "h", &ScriptExecutionOutcome::default())
            .is_err());
    }

    #[test]
    fn unregister_reclaims_hook_budget() {
        let limits = RegistryLimits {
            max_plugins: 8,
            max_total_hooks: 2,
            max_dispatch_output_bytes: 1024,
        };
        let mut registry = PluginRegistry::new(limits, granted(ScriptCapability::EmitEvents));
        registry
            .register(manifest("a", &[ScriptCapability::EmitEvents]))
            .expect("register a");
        registry
            .install_hook("a", "h", Box::new(|_| Ok(Vec::new())))
            .expect("hook");
        registry.unregister("a").expect("unregister");
        registry
            .register(manifest("b", &[ScriptCapability::EmitEvents]))
            .expect("register b");
        registry
            .install_hook("b", "h", Box::new(|_| Ok(Vec::new())))
            .expect("hook b");
    }
}
