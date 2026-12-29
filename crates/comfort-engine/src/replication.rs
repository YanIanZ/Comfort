//! Acknowledged per-session position deltas over host-authorized interest sets.
//! The host selects visible IDs and encodes frames. No client-selected interest.

use crate::EngineState;
use comfort_core::{ComfortError, ComfortResult, PlayerId, SessionId, WorldId};

/// A change relative to the last acknowledged baseline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Create or replace the actor's absolute position.
    Position(PlayerId, f32, f32),
    /// Remove an actor that disappeared or left the interest set.
    Remove(PlayerId),
}

/// A single atomic application update. A receiver must ignore duplicate and
/// older sequences and request a reset if its baseline differs.
#[derive(Debug)]
pub struct Update {
    /// Monotonic within a session. Never reuse a stream on reconnect.
    pub sequence: u64,
    /// Required receiver sequence. None means clear and replace the scene.
    pub base: Option<u64>,
    /// Scene to which the changes apply.
    pub world: WorldId,
    /// Ascending actor IDs. At most twice the configured actor limit.
    pub changes: Vec<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Position(PlayerId, f32, f32);

/// One acknowledged set and at most one outstanding update per recipient.
/// Drop on disconnect. Charge the configured limit against host memory budgets.
#[derive(Debug)]
pub struct PositionStream {
    owner: SessionId,
    player: PlayerId,
    limit: usize,
    ack: Option<(u64, WorldId)>,
    sequence: u64,
    baseline: Vec<Position>,
    staged: Vec<Position>,
    pending: Option<Update>,
}

impl PositionStream {
    /// Bind a fresh stream to an authenticated session and its server player.
    /// Valid limits are 1 through 512 visible actors.
    pub fn new(owner: SessionId, player: PlayerId, limit: usize) -> ComfortResult<Self> {
        if owner.get() == 0 || player.get() == 0 || !(1..=512).contains(&limit) {
            return Err(ComfortError::validation(
                "invalid replication binding or limit",
            ));
        }
        Ok(Self {
            owner,
            player,
            limit,
            ack: None,
            sequence: 0,
            baseline: Vec::new(),
            staged: Vec::new(),
            pending: None,
        })
    }

    /// Stage a complete authorized interest set in ascending order. A second
    /// stage fails until acknowledgment or reset. No changes means no packet.
    /// Do not pass raw client IDs. Apply host visibility rules first.
    ///
    /// ```
    /// use comfort_core::{SessionId, WorldId};
    /// use comfort_engine::{ComfortEngine, replication::PositionStream};
    /// let mut engine=ComfortEngine::new(Default::default())?;
    /// let id=SessionId::new(1).unwrap();
    /// let player=engine.state_mut().spawn_player(id,WorldId::parse("ROOM")?,4.,4.)?;
    /// let mut stream=PositionStream::new(id,player,16)?;
    /// let seq=stream.stage(engine.state(),&[player])?.unwrap().sequence;
    /// // After receiving the authenticated peer's application acknowledgment
    /// stream.acknowledge(id,seq)?;
    /// assert!(stream.stage(engine.state(),&[player])?.is_none());
    /// # Ok::<(),comfort_core::ComfortError>(())
    /// ```
    pub fn stage(
        &mut self,
        state: &EngineState,
        visible: &[PlayerId],
    ) -> ComfortResult<Option<&Update>> {
        if self.pending.is_some() {
            return Err(ComfortError::overloaded(
                "replication update awaiting acknowledgment",
            ));
        }
        if visible.len() > self.limit {
            return Err(ComfortError::limit_exceeded(
                "interest set exceeds replication budget",
            ));
        }
        let viewer = state
            .players
            .get(&self.player)
            .filter(|p| p.session_id == self.owner)
            .ok_or_else(|| ComfortError::unauthorized("stale replication owner"))?;
        let world = &viewer.world_id;
        self.staged.clear();
        for &id in visible {
            if self.staged.last().is_some_and(|prev| prev.0 >= id) {
                return Err(ComfortError::validation(
                    "interest IDs must be unique and sorted",
                ));
            }
            let actor = state
                .players
                .get(&id)
                .filter(|p| &p.world_id == world)
                .ok_or_else(|| ComfortError::forbidden("actor outside scene"))?;
            let (x, y) = (actor.body.x, actor.body.y);
            if !x.is_finite() || !y.is_finite() {
                return Err(ComfortError::validation("invalid actor position"));
            }
            self.staged.push(Position(id, x, y));
        }
        let base = self
            .ack
            .as_ref()
            .filter(|(_, w)| w == world)
            .map(|(seq, _)| *seq);
        let old = if base.is_some() {
            self.baseline.as_slice()
        } else {
            &[]
        };
        let mut prior = old.iter().peekable();
        let mut changes = Vec::new();
        for &pos in &self.staged {
            while let Some(prev) = prior.next_if(|p| p.0 < pos.0) {
                changes.push(Change::Remove(prev.0));
            }
            if prior.next_if(|p| p.0 == pos.0) != Some(&pos) {
                changes.push(Change::Position(pos.0, pos.1, pos.2));
            }
        }
        changes.extend(prior.map(|p| Change::Remove(p.0)));
        if changes.is_empty() && base.is_some() {
            return Ok(None);
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| ComfortError::limit_exceeded("replication sequence exhausted"))?;
        self.pending = Some(Update {
            sequence: self.sequence,
            base,
            world: world.clone(),
            changes,
        });
        Ok(self.pending.as_ref())
    }

    /// Retrieve the exact update for a bounded retry. Recheck visibility before
    /// retransmitting. Reset after permission changes, travel or retry timeout.
    pub fn pending(&self) -> Option<&Update> {
        self.pending.as_ref()
    }

    /// Commit the staged baseline only for the matching authenticated route.
    /// Acknowledgment confers no gameplay authority.
    pub fn acknowledge(&mut self, session: SessionId, sequence: u64) -> ComfortResult<()> {
        if session != self.owner {
            return Err(ComfortError::unauthorized(
                "foreign replication acknowledgment",
            ));
        }
        let update = self
            .pending
            .take_if(|u| u.sequence == sequence)
            .ok_or_else(|| ComfortError::conflict("unknown replication acknowledgment"))?;
        self.ack = Some((sequence, update.world));
        std::mem::swap(&mut self.baseline, &mut self.staged);
        Ok(())
    }

    /// Invalidate pending and confirmed state without reusing sequence numbers.
    /// Next stage produces a full replacement, even for an empty scene.
    pub fn reset(&mut self) {
        self.pending = None;
        self.ack = None;
        self.baseline.clear();
        self.staged.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComfortEngine;

    #[test]
    fn receipts_do_not_advance_foreign_lost_or_reset_baselines() {
        let mut engine = ComfortEngine::new(Default::default()).unwrap();
        let s = engine.state_mut();
        let world = WorldId::parse("ONE").unwrap();
        let other = WorldId::parse("TWO").unwrap();
        let owner = SessionId::new(1).unwrap();
        let foreign = SessionId::new(2).unwrap();
        let a = s.spawn_player(owner, world.clone(), 4., 4.).unwrap();
        let b = s.spawn_player(foreign, world, 5., 4.).unwrap();
        let c = s
            .spawn_player(SessionId::new(3).unwrap(), other.clone(), 6., 4.)
            .unwrap();
        let mut stream = PositionStream::new(owner, a, 2).unwrap();
        assert!(PositionStream::new(foreign, a, 1)
            .unwrap()
            .stage(s, &[a])
            .is_err());
        for bad in [&[a, b, c][..], &[a, a], &[b, a], &[c]] {
            assert!(stream.stage(s, bad).is_err());
            assert!(stream.pending().is_none());
        }
        let initial = stream.stage(s, &[a, b]).unwrap().unwrap();
        assert_eq!(initial.base, None);
        assert_eq!(initial.changes.len(), 2);
        assert!(stream.stage(s, &[a]).is_err());
        assert!(stream.acknowledge(foreign, 1).is_err());
        assert!(stream.acknowledge(owner, 2).is_err());
        assert_eq!(stream.pending().unwrap().sequence, 1);
        stream.acknowledge(owner, 1).unwrap();
        assert!(stream.stage(s, &[a, b]).unwrap().is_none());
        s.teleport_player(b, 8., 4.).unwrap();
        let update = stream.stage(s, &[b]).unwrap().unwrap();
        assert_eq!(update.base, Some(1));
        assert_eq!(
            update.changes,
            [Change::Remove(a), Change::Position(b, 8., 4.)]
        );
        stream.reset();
        let fresh = stream.stage(s, &[]).unwrap().unwrap();
        assert_eq!((fresh.base, fresh.sequence), (None, 3));
        assert!(stream.acknowledge(owner, 2).is_err());
        stream.acknowledge(owner, 3).unwrap();
        s.transfer_world(a, other, 4., 4.).unwrap();
        assert_eq!(stream.stage(s, &[c]).unwrap().unwrap().base, None);
        stream.reset();
        s.despawn_player(a);
        assert!(stream.stage(s, &[c]).is_err());
    }
}
