//! Connection lifecycle, per-IP quotas, bounded session queues, and quantum fair scheduling.

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};

use comfort_core::{ComfortError, ComfortResult, PlayerId, SessionId};

use crate::codec::WireFrame;

/// Lifecycle state of a network session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Transport connected; awaiting authentication/handshake completion.
    Handshaking,
    /// Authenticated gameplay session.
    Authenticated,
    /// Graceful shutdown or disconnect drain in progress.
    Draining,
    /// Terminated session awaiting table cleanup.
    Closed,
}

/// Inbound frame tagged with its originating [`SessionId`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionEnvelope {
    /// Originating session identifier.
    pub session_id: SessionId,
    /// Peer socket address.
    pub peer_addr: SocketAddr,
    /// Decoded wire frame.
    pub frame: WireFrame,
}

/// Per-session state with bounded inbound and outbound queues.
#[derive(Debug)]
pub struct SessionEntry {
    /// Unique session ID.
    pub id: SessionId,
    /// Remote peer socket address.
    pub peer_addr: SocketAddr,
    /// Current lifecycle state.
    pub state: ConnectionState,
    /// Bound authenticated player entity, if any.
    pub player_id: Option<PlayerId>,
    /// Timestamp (ms) when connection opened.
    pub connected_at_ms: u64,
    /// Timestamp (ms) of last valid inbound frame.
    pub last_seen_ms: u64,
    inbound: VecDeque<WireFrame>,
    outbound: VecDeque<WireFrame>,
    queue_capacity: usize,
    dropped_inbound: u64,
    dropped_outbound: u64,
}

impl SessionEntry {
    fn new(id: SessionId, peer_addr: SocketAddr, now_ms: u64, queue_capacity: usize) -> Self {
        let cap = queue_capacity.max(1);
        Self {
            id,
            peer_addr,
            state: ConnectionState::Handshaking,
            player_id: None,
            connected_at_ms: now_ms,
            last_seen_ms: now_ms,
            inbound: VecDeque::with_capacity(cap.min(64)),
            outbound: VecDeque::with_capacity(cap.min(64)),
            queue_capacity: cap,
            dropped_inbound: 0,
            dropped_outbound: 0,
        }
    }

    /// Number of queued inbound frames waiting for engine consumption.
    pub fn inbound_len(&self) -> usize {
        self.inbound.len()
    }

    /// Number of queued outbound frames waiting to flush to socket.
    pub fn outbound_len(&self) -> usize {
        self.outbound.len()
    }

    /// Total inbound frames rejected due to per-session backpressure.
    pub fn dropped_inbound(&self) -> u64 {
        self.dropped_inbound
    }

    /// Total outbound frames dropped due to slow-consumer queue overflow.
    pub fn dropped_outbound(&self) -> u64 {
        self.dropped_outbound
    }
}

/// Snapshot of transport connection and queue pressure metrics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransportMetrics {
    /// Currently active sessions.
    pub active_sessions: usize,
    /// Currently authenticated sessions.
    pub authenticated_sessions: usize,
    /// Total connections accepted over server lifetime.
    pub accepted_total: u64,
    /// Total connection attempts rejected by global or per-IP quotas.
    pub rejected_quota_total: u64,
    /// Total inbound frames rejected due to per-session queue backpressure.
    pub inbound_backpressure_drops: u64,
    /// Total outbound frames rejected due to slow client outbound saturation.
    pub outbound_backpressure_drops: u64,
    /// Total idle sessions reaped.
    pub idle_reaped_total: u64,
}

/// Manages active sessions, global and per-IP connection quotas, and quantum round-robin fair scheduling.
#[derive(Debug)]
pub struct ConnectionTable {
    next_raw_id: u64,
    max_connections: usize,
    max_per_ip: u32,
    queue_capacity: usize,
    fair_quantum: usize,
    idle_timeout_ms: u64,
    sessions: HashMap<SessionId, SessionEntry>,
    by_addr: HashMap<SocketAddr, SessionId>,
    ip_counts: HashMap<IpAddr, u32>,
    ready_ring: VecDeque<SessionId>,
    metrics: TransportMetrics,
}

impl ConnectionTable {
    /// Creates a bounded connection manager and fair scheduler.
    pub fn new(
        max_connections: usize,
        max_per_ip: u32,
        queue_capacity: usize,
        fair_quantum: usize,
        idle_timeout_ms: u64,
    ) -> Self {
        Self {
            next_raw_id: 1,
            max_connections: max_connections.max(1),
            max_per_ip: max_per_ip.max(1),
            queue_capacity: queue_capacity.max(1),
            fair_quantum: fair_quantum.max(1),
            idle_timeout_ms: idle_timeout_ms.max(500),
            sessions: HashMap::new(),
            by_addr: HashMap::new(),
            ip_counts: HashMap::new(),
            ready_ring: VecDeque::new(),
            metrics: TransportMetrics::default(),
        }
    }

    /// Admits a new connection if within global and per-IP connection quotas.
    pub fn admit(&mut self, peer_addr: SocketAddr, now_ms: u64) -> ComfortResult<SessionId> {
        if let Some(&existing) = self.by_addr.get(&peer_addr) {
            return Ok(existing);
        }
        if self.sessions.len() >= self.max_connections {
            self.metrics.rejected_quota_total += 1;
            return Err(ComfortError::overloaded(
                "global transport connection limit reached",
            ));
        }
        let ip = peer_addr.ip();
        let current_ip_count = self.ip_counts.get(&ip).copied().unwrap_or(0);
        if current_ip_count >= self.max_per_ip {
            self.metrics.rejected_quota_total += 1;
            return Err(ComfortError::rate_limited(format!(
                "per-IP connection quota ({}) exceeded for {ip}",
                self.max_per_ip
            )));
        }

        let id = SessionId::from_raw_unchecked(self.next_raw_id);
        self.next_raw_id = self.next_raw_id.saturating_add(1);

        self.sessions.insert(
            id,
            SessionEntry::new(id, peer_addr, now_ms, self.queue_capacity),
        );
        self.by_addr.insert(peer_addr, id);
        self.ip_counts.insert(ip, current_ip_count + 1);
        self.metrics.accepted_total += 1;
        self.metrics.active_sessions = self.sessions.len();
        Ok(id)
    }

    /// Looks up a session ID by remote socket address.
    pub fn session_by_addr(&self, peer_addr: &SocketAddr) -> Option<SessionId> {
        self.by_addr.get(peer_addr).copied()
    }

    /// Marks a session as authenticated and binds an optional [`PlayerId`].
    pub fn mark_authenticated(
        &mut self,
        session_id: SessionId,
        player_id: Option<PlayerId>,
    ) -> ComfortResult<()> {
        let entry = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| ComfortError::not_found("session not found"))?;
        if entry.state != ConnectionState::Authenticated {
            entry.state = ConnectionState::Authenticated;
            self.metrics.authenticated_sessions += 1;
        }
        entry.player_id = player_id;
        Ok(())
    }

    /// Enqueues an inbound frame for `session_id`, enforcing bounded per-session queue capacity.
    pub fn push_inbound(
        &mut self,
        session_id: SessionId,
        frame: WireFrame,
        now_ms: u64,
    ) -> ComfortResult<()> {
        let entry = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| ComfortError::not_found("session not found"))?;
        if matches!(
            entry.state,
            ConnectionState::Draining | ConnectionState::Closed
        ) {
            return Err(ComfortError::shutdown("session is draining or closed"));
        }
        entry.last_seen_ms = now_ms;
        if entry.inbound.len() >= entry.queue_capacity {
            entry.dropped_inbound += 1;
            self.metrics.inbound_backpressure_drops += 1;
            return Err(ComfortError::limit_exceeded(
                "per-session inbound queue full (backpressure)",
            ));
        }
        let was_empty = entry.inbound.is_empty();
        entry.inbound.push_back(frame);
        if was_empty {
            self.ready_ring.push_back(session_id);
        }
        Ok(())
    }

    /// Drains up to `max_frames` across active sessions using quantum round-robin fair scheduling.
    ///
    /// Every ready session gets up to `fair_quantum` frames popped per rotation so a flooding peer
    /// cannot starve normal players.
    pub fn poll_fair_inbound(&mut self, max_frames: usize) -> Vec<SessionEnvelope> {
        if self.ready_ring.is_empty() || max_frames == 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(
            max_frames
                .min(self.ready_ring.len().saturating_mul(self.fair_quantum))
                .min(256),
        );
        self.poll_fair_inbound_into(&mut out, max_frames);
        out
    }

    /// Drains up to `max_frames` fair-scheduled inbound frames into caller-owned `out` buffer
    /// so steady-state engine ticks incur zero vector allocations.
    pub fn poll_fair_inbound_into(&mut self, out: &mut Vec<SessionEnvelope>, max_frames: usize) {
        out.clear();
        if self.ready_ring.is_empty() || max_frames == 0 {
            return;
        }
        let mut rotations = self.ready_ring.len();

        while out.len() < max_frames && rotations > 0 {
            rotations -= 1;
            let Some(session_id) = self.ready_ring.pop_front() else {
                break;
            };
            let Some(entry) = self.sessions.get_mut(&session_id) else {
                continue;
            };
            let peer_addr = entry.peer_addr;
            let budget = self.fair_quantum.min(max_frames - out.len());
            for _ in 0..budget {
                if let Some(frame) = entry.inbound.pop_front() {
                    out.push(SessionEnvelope {
                        session_id,
                        peer_addr,
                        frame,
                    });
                } else {
                    break;
                }
            }
            if !entry.inbound.is_empty() {
                self.ready_ring.push_back(session_id);
                rotations = rotations.max(1);
            }
        }
    }

    /// Enqueues an outbound frame destined for `session_id`.
    pub fn push_outbound(&mut self, session_id: SessionId, frame: WireFrame) -> ComfortResult<()> {
        let entry = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| ComfortError::not_found("session not found"))?;
        if entry.outbound.len() >= entry.queue_capacity {
            entry.dropped_outbound += 1;
            self.metrics.outbound_backpressure_drops += 1;
            return Err(ComfortError::limit_exceeded(
                "per-session outbound queue full (slow consumer)",
            ));
        }
        entry.outbound.push_back(frame);
        Ok(())
    }

    /// Drains up to `max_frames` outbound frames queued for `session_id`.
    pub fn drain_outbound(&mut self, session_id: SessionId, max_frames: usize) -> Vec<WireFrame> {
        let Some(entry) = self.sessions.get_mut(&session_id) else {
            return Vec::new();
        };
        let n = max_frames.min(entry.outbound.len());
        entry.outbound.drain(..n).collect()
    }

    /// Drains up to `max_per_session` outbound frames across all sessions with pending data.
    pub fn drain_all_outbound(
        &mut self,
        max_per_session: usize,
    ) -> Vec<(SocketAddr, Vec<WireFrame>)> {
        let mut out = Vec::new();
        for entry in self.sessions.values_mut() {
            if !entry.outbound.is_empty() {
                let n = max_per_session.min(entry.outbound.len());
                let frames: Vec<WireFrame> = entry.outbound.drain(..n).collect();
                out.push((entry.peer_addr, frames));
            }
        }
        out
    }

    /// Removes and returns a session entry, decrementing per-IP quotas cleanly.
    pub fn disconnect(&mut self, session_id: SessionId) -> Option<SessionEntry> {
        let mut entry = self.sessions.remove(&session_id)?;
        if entry.state == ConnectionState::Authenticated {
            self.metrics.authenticated_sessions =
                self.metrics.authenticated_sessions.saturating_sub(1);
        }
        entry.state = ConnectionState::Closed;
        self.by_addr.remove(&entry.peer_addr);
        let ip = entry.peer_addr.ip();
        if let Some(count) = self.ip_counts.get_mut(&ip) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.ip_counts.remove(&ip);
            }
        }
        self.metrics.active_sessions = self.sessions.len();
        Some(entry)
    }

    /// Disconnects all sessions idle longer than `idle_timeout_ms`.
    pub fn reap_idle(&mut self, now_ms: u64) -> Vec<SessionId> {
        if self.sessions.is_empty() {
            return Vec::new();
        }
        let expired: Vec<SessionId> = self
            .sessions
            .values()
            .filter(|e| now_ms.saturating_sub(e.last_seen_ms) > self.idle_timeout_ms)
            .map(|e| e.id)
            .collect();
        for id in &expired {
            self.disconnect(*id);
            self.metrics.idle_reaped_total += 1;
        }
        expired
    }

    /// Borrows a session entry by ID.
    pub fn get(&self, session_id: SessionId) -> Option<&SessionEntry> {
        self.sessions.get(&session_id)
    }

    /// Returns current connection utilization percentage (`0..=100`).
    pub fn utilization_pct(&self) -> u8 {
        let pct = (self.sessions.len().saturating_mul(100)) / self.max_connections;
        u8::try_from(pct.min(100)).unwrap_or(100)
    }

    /// Returns a snapshot of transport metrics.
    pub fn metrics(&self) -> TransportMetrics {
        self.metrics
    }
}
