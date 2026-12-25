//! C5 Gameplay SDK: Typed command router, validated declarative Dialog DSL, bounded Event Bus,
//! Quest progression tracker, and scheduled world Activities.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use comfort_core::{
    AccountId, ActivityId, ComfortError, ComfortResult, ItemId, PlayerId, QuestId, SlugId,
    TickNumber, WorldId,
};
use comfort_security::auth::{AuthenticatedPrincipal, Permission};
use serde::{Deserialize, Serialize};

/// Execution context passed to typed gameplay commands.
#[derive(Clone, Debug)]
pub struct CommandContext {
    /// Invoking player entity ID.
    pub player_id: PlayerId,
    /// Authenticated principal & roles for RBAC checks.
    pub principal: AuthenticatedPrincipal,
    /// Current world of the player.
    pub world_id: WorldId,
    /// Current engine tick.
    pub tick: TickNumber,
}

type CommandFn =
    Arc<dyn Fn(&CommandContext, &[&str]) -> ComfortResult<String> + Send + Sync + 'static>;

struct RegisteredCommand {
    name: String,
    usage: String,
    required_permission: Option<Permission>,
    handler: CommandFn,
}

/// Typed slash-command router with input length guards and automatic RBAC enforcement.
#[derive(Default)]
pub struct CommandRouter {
    commands: HashMap<String, RegisteredCommand>,
}

impl std::fmt::Debug for CommandRouter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandRouter")
            .field("command_count", &self.commands.len())
            .finish()
    }
}

impl CommandRouter {
    /// Creates an empty command router.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a slash command (without leading `'/'`), optional RBAC [`Permission`], and handler.
    pub fn register<F>(
        &mut self,
        name: &str,
        usage: &str,
        required_permission: Option<Permission>,
        handler: F,
    ) -> ComfortResult<()>
    where
        F: Fn(&CommandContext, &[&str]) -> ComfortResult<String> + Send + Sync + 'static,
    {
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty()
            || key.len() > 32
            || !key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(ComfortError::config("invalid command name"));
        }
        if self.commands.contains_key(&key) {
            return Err(ComfortError::conflict(format!(
                "duplicate command '/{key}'"
            )));
        }
        self.commands.insert(
            key.clone(),
            RegisteredCommand {
                name: key,
                usage: usage.to_owned(),
                required_permission,
                handler: Arc::new(handler),
            },
        );
        Ok(())
    }

    /// Parses and dispatches a raw chat command line (`"/warp SPAWN"`), enforcing RBAC and bounds.
    pub fn execute(&self, ctx: &CommandContext, raw_line: &str) -> ComfortResult<String> {
        let trimmed = raw_line.trim();
        if trimmed.len() > 256 {
            return Err(ComfortError::limit_exceeded(
                "command line exceeds 256 bytes",
            ));
        }
        let body = trimmed
            .strip_prefix('/')
            .ok_or_else(|| ComfortError::validation("command must start with '/'"))?;
        let tokens: Vec<&str> = body.split_whitespace().take(17).collect();
        if tokens.is_empty() {
            return Err(ComfortError::validation("empty command"));
        }
        if tokens.len() > 16 {
            return Err(ComfortError::limit_exceeded("too many command arguments"));
        }

        let cmd_name = tokens[0].to_ascii_lowercase();
        if cmd_name == "help" {
            let mut list: Vec<String> = self
                .commands
                .values()
                .filter(|c| {
                    c.required_permission
                        .map(|p| ctx.principal.require(p).is_ok())
                        .unwrap_or(true)
                })
                .map(|c| format!("/{} — {}", c.name, c.usage))
                .collect();
            list.sort();
            return Ok(list.join("\n"));
        }

        let entry = self
            .commands
            .get(&cmd_name)
            .ok_or_else(|| ComfortError::not_found(format!("unknown command '/{cmd_name}'")))?;
        if let Some(perm) = entry.required_permission {
            ctx.principal.require(perm)?;
        }
        (entry.handler)(ctx, &tokens[1..])
    }
}

/// Declarative widget inside a [`DialogSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DialogWidget {
    /// Static informational text paragraph.
    Label {
        /// Body copy.
        text: String,
    },
    /// Validated text input field.
    TextInput {
        /// Field identifier returned on submission.
        id: SlugId,
        /// Prompt label.
        label: String,
        /// Maximum allowed byte length (`1..=256`).
        max_len: usize,
        /// Whether empty values are rejected.
        required: bool,
    },
    /// Action button submitting the dialog.
    Button {
        /// Action identifier matched against client submission.
        action_id: SlugId,
        /// Button caption.
        caption: String,
    },
}

/// Validated, protocol-neutral server dialog definition protecting against forged button/field injections.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DialogSpec {
    /// Unique dialog identifier.
    pub dialog_id: SlugId,
    /// Header title.
    pub title: String,
    /// Ordered widgets.
    pub widgets: Vec<DialogWidget>,
}

impl DialogSpec {
    /// Starts building a new validated dialog.
    pub fn builder(dialog_id: &str, title: impl Into<String>) -> ComfortResult<DialogBuilder> {
        Ok(DialogBuilder {
            dialog_id: SlugId::parse(dialog_id)?,
            title: title.into(),
            widgets: Vec::new(),
        })
    }

    /// Validates an untrusted client dialog submission (`clicked_action` + `inputs` map) against
    /// this dialog's declared buttons and field length/required constraints!
    pub fn validate_submission(
        &self,
        clicked_action: &str,
        inputs: &HashMap<String, String>,
    ) -> ComfortResult<()> {
        let button_exists = self.widgets.iter().any(|w| match w {
            DialogWidget::Button { action_id, .. } => action_id.as_str() == clicked_action,
            _ => false,
        });
        if !button_exists {
            return Err(ComfortError::validation(format!(
                "forged or undeclared dialog button action '{clicked_action}'"
            )));
        }

        let mut declared_inputs = HashSet::new();
        for widget in &self.widgets {
            if let DialogWidget::TextInput {
                id,
                max_len,
                required,
                ..
            } = widget
            {
                declared_inputs.insert(id.as_str());
                let val = inputs.get(id.as_str()).map(String::as_str).unwrap_or("");
                if *required && val.trim().is_empty() {
                    return Err(ComfortError::validation(format!(
                        "dialog field '{}' is required",
                        id
                    )));
                }
                if val.len() > *max_len {
                    return Err(ComfortError::limit_exceeded(format!(
                        "dialog field '{}' exceeds max_len {}",
                        id, max_len
                    )));
                }
            }
        }

        for supplied_key in inputs.keys() {
            if !declared_inputs.contains(supplied_key.as_str()) {
                return Err(ComfortError::validation(format!(
                    "undeclared dialog input field '{supplied_key}'"
                )));
            }
        }
        Ok(())
    }
}

/// Fluent builder for [`DialogSpec`].
#[derive(Debug)]
pub struct DialogBuilder {
    dialog_id: SlugId,
    title: String,
    widgets: Vec<DialogWidget>,
}

impl DialogBuilder {
    /// Appends a read-only text label.
    pub fn label(mut self, text: impl Into<String>) -> Self {
        self.widgets.push(DialogWidget::Label { text: text.into() });
        self
    }

    /// Appends a bounded text input field (`max_len` clamped to `1..=256`).
    pub fn text_input(
        mut self,
        id: &str,
        label: impl Into<String>,
        max_len: usize,
        required: bool,
    ) -> ComfortResult<Self> {
        self.widgets.push(DialogWidget::TextInput {
            id: SlugId::parse(id)?,
            label: label.into(),
            max_len: max_len.clamp(1, 256),
            required,
        });
        Ok(self)
    }

    /// Appends a submit button.
    pub fn button(mut self, action_id: &str, caption: impl Into<String>) -> ComfortResult<Self> {
        self.widgets.push(DialogWidget::Button {
            action_id: SlugId::parse(action_id)?,
            caption: caption.into(),
        });
        Ok(self)
    }

    /// Finalizes the [`DialogSpec`], ensuring at least one interactive button exists.
    pub fn build(self) -> ComfortResult<DialogSpec> {
        if self.widgets.len() > 32 {
            return Err(ComfortError::limit_exceeded("dialog exceeds 32 widgets"));
        }
        let has_button = self
            .widgets
            .iter()
            .any(|w| matches!(w, DialogWidget::Button { .. }));
        if !has_button {
            return Err(ComfortError::validation(
                "dialog must declare at least one button",
            ));
        }
        Ok(DialogSpec {
            dialog_id: self.dialog_id,
            title: self.title,
            widgets: self.widgets,
        })
    }
}

/// Typed authoritative gameplay events published on [`EventBus`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GameEvent {
    /// Player entered a world.
    PlayerJoinedWorld {
        /// Player entity ID.
        player_id: PlayerId,
        /// Target world ID.
        world_id: WorldId,
    },
    /// Player moved to new coordinates.
    PlayerMoved {
        /// Player entity ID.
        player_id: PlayerId,
        /// World ID.
        world_id: WorldId,
        /// Tile X.
        x: f32,
        /// Tile Y.
        y: f32,
    },
    /// World tile changed.
    TileMutated {
        /// World ID.
        world_id: WorldId,
        /// Tile X.
        tx: u32,
        /// Tile Y.
        ty: u32,
        /// New foreground item raw ID.
        fg_raw: u32,
    },
    /// Player completed a quest.
    QuestCompleted {
        /// Account ID.
        account_id: AccountId,
        /// Completed quest ID.
        quest_id: QuestId,
    },
    /// Timed activity transitioned state.
    ActivityPhaseChanged {
        /// Activity ID.
        activity_id: ActivityId,
        /// New phase (static name: "warmup", "active", "completed").
        phase: &'static str,
    },
    /// Extensible downstream custom event.
    Custom {
        /// Topic slug.
        topic: String,
        /// JSON/text payload.
        payload: String,
    },
}

/// Bounded per-tick event bus preventing runaway recursive event storms.
#[derive(Debug)]
pub struct EventBus {
    capacity: usize,
    queue: VecDeque<GameEvent>,
    dropped_total: u64,
}

impl EventBus {
    /// Creates an event bus with hard queue capacity.
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(16);
        Self {
            capacity: cap,
            queue: VecDeque::with_capacity(cap.min(256)),
            dropped_total: 0,
        }
    }

    /// Publishes an event if within capacity.
    pub fn publish(&mut self, event: GameEvent) -> ComfortResult<()> {
        if self.queue.len() >= self.capacity {
            self.dropped_total += 1;
            return Err(ComfortError::limit_exceeded("event bus capacity exceeded"));
        }
        self.queue.push_back(event);
        Ok(())
    }

    /// Drains all currently queued events in FIFO order.
    pub fn drain(&mut self) -> Vec<GameEvent> {
        if self.queue.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.queue.len());
        out.extend(self.queue.drain(..));
        out
    }

    /// Drains queued events into caller-owned `dst` without allocating a new `Vec`.
    pub fn drain_into(&mut self, dst: &mut Vec<GameEvent>) {
        dst.clear();
        dst.extend(self.queue.drain(..));
    }

    /// Clears all currently queued events in O(1) without allocating a drained vector.
    pub fn clear(&mut self) {
        self.queue.clear();
    }

    /// Number of currently queued events.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// True if no events are queued.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Total dropped events over lifetime.
    pub fn dropped_total(&self) -> u64 {
        self.dropped_total
    }
}

/// Objective definition for a multi-step quest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestDefinition {
    /// Unique quest ID.
    pub id: QuestId,
    /// Human-readable title.
    pub title: String,
    /// Required item or action target count (`> 0`).
    pub target_progress: u32,
    /// Currency reward granted upon completion.
    pub reward_coins: u64,
    /// Optional item reward `(ItemId, count)`.
    pub reward_item: Option<(ItemId, u16)>,
}

/// Per-account deterministic quest state tracker preventing double-claim exploits.
#[derive(Clone, Debug, Default)]
pub struct QuestTracker {
    defs: HashMap<QuestId, QuestDefinition>,
    progress: HashMap<(AccountId, QuestId), u32>,
    claimed: HashSet<(AccountId, QuestId)>,
}

impl QuestTracker {
    /// Creates an empty quest tracker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a quest definition.
    pub fn register_quest(&mut self, def: QuestDefinition) -> ComfortResult<()> {
        if def.target_progress == 0 {
            return Err(ComfortError::validation(
                "quest target_progress must be > 0",
            ));
        }
        self.defs.insert(def.id.clone(), def);
        Ok(())
    }

    /// Advances `account`'s progress on `quest_id` by `delta`, returning clamped `(current, target)`.
    pub fn record_progress(
        &mut self,
        account: AccountId,
        quest_id: &QuestId,
        delta: u32,
    ) -> ComfortResult<(u32, u32)> {
        let def = self
            .defs
            .get(quest_id)
            .ok_or_else(|| ComfortError::not_found("unknown quest"))?;
        let entry = self
            .progress
            .entry((account, quest_id.clone()))
            .or_insert(0);
        *entry = entry.saturating_add(delta).min(def.target_progress);
        Ok((*entry, def.target_progress))
    }

    /// Atomically claims quest completion once `progress == target_progress`. Rejects duplicate claims!
    pub fn claim_reward(
        &mut self,
        account: AccountId,
        quest_id: &QuestId,
    ) -> ComfortResult<QuestDefinition> {
        let def = self
            .defs
            .get(quest_id)
            .cloned()
            .ok_or_else(|| ComfortError::not_found("unknown quest"))?;
        let key = (account, quest_id.clone());
        if self.claimed.contains(&key) {
            return Err(ComfortError::conflict("quest reward already claimed"));
        }
        let cur = self.progress.get(&key).copied().unwrap_or(0);
        if cur < def.target_progress {
            return Err(ComfortError::validation("quest objective incomplete"));
        }
        self.claimed.insert(key);
        Ok(def)
    }
}

/// Lifecycle phase of a timed server/world activity (e.g. tournament, harvest festival).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivityPhase {
    /// Countdown announcement phase before active gameplay.
    Warmup,
    /// Live scoring/gameplay phase.
    Active,
    /// Post-event summary / cooldown phase.
    Completed,
}

/// Tick-driven scheduled activity state machine.
#[derive(Clone, Debug)]
pub struct ScheduledActivity {
    /// Activity ID.
    pub id: ActivityId,
    /// Current phase.
    pub phase: ActivityPhase,
    /// Tick when active phase begins.
    pub start_tick: TickNumber,
    /// Tick when active phase ends.
    pub end_tick: TickNumber,
}

impl ScheduledActivity {
    /// Advances phase based on `current_tick`, returning `Some(new_phase)` when a transition occurs.
    pub fn advance(&mut self, current_tick: TickNumber) -> Option<ActivityPhase> {
        let next = if current_tick < self.start_tick {
            ActivityPhase::Warmup
        } else if current_tick < self.end_tick {
            ActivityPhase::Active
        } else {
            ActivityPhase::Completed
        };
        if next != self.phase {
            self.phase = next;
            Some(next)
        } else {
            None
        }
    }
}
