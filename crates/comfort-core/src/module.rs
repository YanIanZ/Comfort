//! Explicit, instance-owned typed state registry and deterministic module lifecycle.

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::error::{ComfortError, ComfortResult};
use crate::ids::TickNumber;

/// Explicit per-engine typed resource container (replaces global mutable service locators).
#[derive(Default)]
pub struct TypedRegistry {
    resources: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl fmt::Debug for TypedRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TypedRegistry")
            .field("resource_count", &self.resources.len())
            .finish()
    }
}

impl TypedRegistry {
    /// Creates an empty typed registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces a typed resource owned by this engine instance.
    pub fn insert<T: Send + Sync + 'static>(&mut self, value: T) -> Option<T> {
        self.resources
            .insert(TypeId::of::<T>(), Box::new(value))
            .and_then(|prev| prev.downcast::<T>().ok().map(|b| *b))
    }

    /// Borrows an immutable reference to a registered resource.
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.resources
            .get(&TypeId::of::<T>())
            .and_then(|boxed| boxed.downcast_ref::<T>())
    }

    /// Borrows a mutable reference to a registered resource.
    pub fn get_mut<T: Send + Sync + 'static>(&mut self) -> Option<&mut T> {
        self.resources
            .get_mut(&TypeId::of::<T>())
            .and_then(|boxed| boxed.downcast_mut::<T>())
    }

    /// Checks if resource `T` is present.
    pub fn contains<T: Send + Sync + 'static>(&self) -> bool {
        self.resources.contains_key(&TypeId::of::<T>())
    }

    /// Returns the number of registered resources.
    pub fn len(&self) -> usize {
        self.resources.len()
    }

    /// Returns `true` if no resources are registered.
    pub fn is_empty(&self) -> bool {
        self.resources.is_empty()
    }
}

/// Lifecycle state of a registered [`Module`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleState {
    /// Registered, not yet initialized.
    Registered,
    /// `on_init` completed.
    Initialized,
    /// `on_start` completed; actively receiving `on_tick`.
    Running,
    /// `on_stop` completed in reverse dependency order.
    Stopped,
}

/// Pluggable engine or game module with explicit dependency ordering and deterministic lifecycle.
pub trait Module: Send + Sync {
    /// Unique static module name (e.g. `"combat"`, `"economy"`).
    fn name(&self) -> &'static str;

    /// Names of modules that must be initialized/started before this module.
    fn dependencies(&self) -> &'static [&'static str] {
        &[]
    }

    /// Called once during bootstrap to register resources in [`TypedRegistry`].
    fn on_init(&mut self, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        Ok(())
    }

    /// Called when the runtime transitions into active execution.
    fn on_start(&mut self, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        Ok(())
    }

    /// Called once per authoritative simulation tick while running.
    fn on_tick(&mut self, _tick: TickNumber, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        Ok(())
    }

    /// Called in reverse topological order during graceful shutdown.
    fn on_stop(&mut self, _registry: &mut TypedRegistry) -> ComfortResult<()> {
        Ok(())
    }
}

struct ModuleEntry {
    module: Box<dyn Module>,
    state: ModuleState,
}

/// Manages module registration, cycle-free topological ordering, tick execution, and reverse shutdown.
#[derive(Default)]
pub struct ModuleManager {
    entries: Vec<ModuleEntry>,
    order: Vec<usize>,
}

impl fmt::Debug for ModuleManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<(&str, ModuleState)> = self
            .entries
            .iter()
            .map(|e| (e.module.name(), e.state))
            .collect();
        f.debug_struct("ModuleManager")
            .field("modules", &names)
            .finish()
    }
}

impl ModuleManager {
    /// Creates an empty module manager.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a module, rejecting duplicate names.
    pub fn register<M: Module + 'static>(&mut self, module: M) -> ComfortResult<()> {
        let name = module.name();
        if name.trim().is_empty() {
            return Err(ComfortError::config("module name must not be empty"));
        }
        if self.entries.iter().any(|e| e.module.name() == name) {
            return Err(ComfortError::conflict(format!(
                "duplicate module registration: {name}"
            )));
        }
        self.entries.push(ModuleEntry {
            module: Box::new(module),
            state: ModuleState::Registered,
        });
        self.order.clear();
        Ok(())
    }

    /// Computes topological initialization order, detecting missing or circular dependencies.
    pub fn resolve_order(&mut self) -> ComfortResult<Vec<&'static str>> {
        let mut index_by_name = HashMap::with_capacity(self.entries.len());
        for (idx, entry) in self.entries.iter().enumerate() {
            index_by_name.insert(entry.module.name(), idx);
        }

        for entry in &self.entries {
            for dep in entry.module.dependencies() {
                if !index_by_name.contains_key(dep) {
                    return Err(ComfortError::config(format!(
                        "module '{}' depends on unregistered module '{}'",
                        entry.module.name(),
                        dep
                    )));
                }
            }
        }

        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();
        let mut sorted = Vec::with_capacity(self.entries.len());

        fn dfs(
            idx: usize,
            entries: &[ModuleEntry],
            index_by_name: &HashMap<&'static str, usize>,
            visiting: &mut HashSet<usize>,
            visited: &mut HashSet<usize>,
            sorted: &mut Vec<usize>,
        ) -> ComfortResult<()> {
            if visited.contains(&idx) {
                return Ok(());
            }
            if !visiting.insert(idx) {
                return Err(ComfortError::config(format!(
                    "circular module dependency detected involving '{}'",
                    entries[idx].module.name()
                )));
            }
            for dep in entries[idx].module.dependencies() {
                let dep_idx = index_by_name[dep];
                dfs(dep_idx, entries, index_by_name, visiting, visited, sorted)?;
            }
            visiting.remove(&idx);
            visited.insert(idx);
            sorted.push(idx);
            Ok(())
        }

        for idx in 0..self.entries.len() {
            dfs(
                idx,
                &self.entries,
                &index_by_name,
                &mut visiting,
                &mut visited,
                &mut sorted,
            )?;
        }

        let names = sorted
            .iter()
            .map(|&i| self.entries[i].module.name())
            .collect();
        self.order = sorted;
        Ok(names)
    }

    /// Initializes and starts all registered modules in topological dependency order.
    ///
    /// Failure atomicity: if a module's `on_init` or `on_start` returns an error, every
    /// module that already reached `Initialized` or `Running` is stopped in reverse
    /// dependency order before the original error is returned. The failed module is
    /// marked `Stopped` so a retry starts from a clean slate instead of assuming
    /// half-initialized state.
    pub fn init_and_start(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
        if self.order.len() != self.entries.len() {
            self.resolve_order()?;
        }
        let order = self.order.clone();
        for &idx in &order {
            if self.entries[idx].state == ModuleState::Registered {
                if let Err(err) = self.entries[idx].module.on_init(registry) {
                    self.entries[idx].state = ModuleState::Stopped;
                    let _ = self.stop_all(registry);
                    return Err(err);
                }
                self.entries[idx].state = ModuleState::Initialized;
            }
        }
        for &idx in &order {
            if self.entries[idx].state == ModuleState::Initialized {
                if let Err(err) = self.entries[idx].module.on_start(registry) {
                    self.entries[idx].state = ModuleState::Stopped;
                    let _ = self.stop_all(registry);
                    return Err(err);
                }
                self.entries[idx].state = ModuleState::Running;
            }
        }
        Ok(())
    }

    /// Returns `true` when every registered module is `Running`.
    pub fn all_running(&self) -> bool {
        !self.entries.is_empty()
            && self
                .entries
                .iter()
                .all(|entry| entry.state == ModuleState::Running)
    }

    /// Number of registered modules in any lifecycle state.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no modules are registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Advances all running modules by one authoritative simulation tick without heap allocation.
    pub fn tick_all(
        &mut self,
        tick: TickNumber,
        registry: &mut TypedRegistry,
    ) -> ComfortResult<()> {
        let len = self.order.len();
        for pos in 0..len {
            let idx = self.order[pos];
            if self.entries[idx].state == ModuleState::Running {
                self.entries[idx].module.on_tick(tick, registry)?;
            }
        }
        Ok(())
    }

    /// Stops all initialized/running modules in reverse dependency order, collecting first error if any.
    pub fn stop_all(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
        let order = self.order.clone();
        let mut first_err = None;
        for &idx in order.iter().rev() {
            if matches!(
                self.entries[idx].state,
                ModuleState::Initialized | ModuleState::Running
            ) {
                if let Err(err) = self.entries[idx].module.on_stop(registry) {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
                self.entries[idx].state = ModuleState::Stopped;
            }
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    /// Queries the current [`ModuleState`] of a named module.
    pub fn state_of(&self, name: &str) -> Option<ModuleState> {
        self.entries
            .iter()
            .find(|e| e.module.name() == name)
            .map(|e| e.state)
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    struct FailsInit {
        log: &'static str,
    }
    impl Module for FailsInit {
        fn name(&self) -> &'static str {
            "fails_init"
        }
        fn on_init(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
            let trace = registry.get_mut::<Vec<String>>().expect("trace");
            trace.push(self.log.to_owned());
            Err(ComfortError::config("init failure"))
        }
    }

    struct Healthy {
        name: &'static str,
        deps: &'static [&'static str],
    }
    impl Module for Healthy {
        fn name(&self) -> &'static str {
            self.name
        }
        fn dependencies(&self) -> &'static [&'static str] {
            self.deps
        }
        fn on_init(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
            registry
                .get_mut::<Vec<String>>()
                .expect("trace")
                .push(format!("init:{}", self.name));
            Ok(())
        }
        fn on_start(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
            registry
                .get_mut::<Vec<String>>()
                .expect("trace")
                .push(format!("start:{}", self.name));
            Ok(())
        }
        fn on_stop(&mut self, registry: &mut TypedRegistry) -> ComfortResult<()> {
            registry
                .get_mut::<Vec<String>>()
                .expect("trace")
                .push(format!("stop:{}", self.name));
            Ok(())
        }
    }

    #[test]
    fn failed_init_stops_previously_started_modules_in_reverse_order() {
        let mut registry = TypedRegistry::new();
        registry.insert(Vec::<String>::new());
        let mut manager = ModuleManager::new();
        manager
            .register(Healthy {
                name: "base",
                deps: &[],
            })
            .expect("register base");
        manager
            .register(FailsInit {
                log: "init:fails_init",
            })
            .expect("register failing");
        assert!(manager.init_and_start(&mut registry).is_err());
        let trace = registry.get::<Vec<String>>().expect("trace").clone();
        // base initialized, then failing module failed init, then base was rolled back.
        assert_eq!(
            trace,
            vec!["init:base", "init:fails_init", "stop:base"],
            "rollback must stop started modules in reverse order"
        );
        assert_eq!(manager.state_of("fails_init"), Some(ModuleState::Stopped));
        assert_eq!(manager.state_of("base"), Some(ModuleState::Stopped));
        assert!(!manager.all_running());
    }

    #[test]
    fn all_running_reports_state_after_successful_start() {
        let mut registry = TypedRegistry::new();
        registry.insert(Vec::<String>::new());
        let mut manager = ModuleManager::new();
        assert!(manager.is_empty());
        assert!(!manager.all_running());
        manager
            .register(Healthy {
                name: "only",
                deps: &[],
            })
            .expect("register");
        assert_eq!(manager.len(), 1);
        assert!(!manager.all_running());
        manager.init_and_start(&mut registry).expect("start");
        assert_eq!(
            manager.state_of("only"),
            Some(ModuleState::Running),
            "single registered module must be Running after init_and_start"
        );
        assert!(manager.all_running());
        manager.stop_all(&mut registry).expect("stop");
        assert!(!manager.all_running());
    }
}
