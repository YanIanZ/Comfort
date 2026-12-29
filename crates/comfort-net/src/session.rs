//! Connection lifecycle, per-IP quotas, bounded session queues, and quantum fair scheduling.

use std::collections::{HashMap, VecDeque};
use std::mem::size_of;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::sync::Notify;

use bytes::Bytes;

use comfort_core::{ComfortError, ComfortResult, PlayerId, SessionId};

use crate::codec::{WireFrame, FRAME_HEADER_LEN, UDP_PACKET_BYTES};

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SessionRoute {
    External,
    Tcp(SocketAddr),
    Udp(SocketAddr),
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
    route: SessionRoute,
    inbound: VecDeque<WireFrame>,
    outbound: VecDeque<WireFrame>,
    latest_tail: Option<u64>,
    inbound_bytes: usize,
    outbound_bytes: usize,
    writer: Option<Arc<Notify>>,
    auth_deadline: Option<tokio::time::Instant>,
    dropped_inbound: u64,
    dropped_outbound: u64,
    debt_milli: u64,
    udp_credit: u16,
}

impl SessionEntry {
    fn new(id: SessionId, peer_addr: SocketAddr, route: SessionRoute, now_ms: u64) -> Self {
        Self {
            id,
            peer_addr,
            state: ConnectionState::Handshaking,
            player_id: None,
            connected_at_ms: now_ms,
            last_seen_ms: now_ms,
            route,
            inbound: VecDeque::new(),
            outbound: VecDeque::new(),
            latest_tail: None,
            inbound_bytes: 0,
            outbound_bytes: 0,
            writer: None,
            auth_deadline: None,
            dropped_inbound: 0,
            dropped_outbound: 0,
            debt_milli: 0,
            udp_credit: 0,
        }
    }

    /// Number of queued inbound frames waiting for engine consumption.
    pub fn inbound_len(&self) -> usize {
        self.inbound.len()
    }

    /// Pending inbound payload and frame metadata charged to this session.
    pub fn queued_inbound_bytes(&self) -> usize {
        self.inbound_bytes
    }

    /// Bytes charged to this session's pending outbound frames, excluding
    /// batches already taken by a transport worker.
    pub fn queued_outbound_bytes(&self) -> usize {
        self.outbound_bytes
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
    oldest_seen_lower_bound: u64,
    sessions: HashMap<SessionId, SessionEntry>,
    by_addr: HashMap<(SessionRoute, SocketAddr), SessionId>,
    ip_counts: HashMap<IpAddr, u32>,
    admission: Option<Arc<dyn ListenerAdmission>>,
    frame_rate: u64,
    burst_milli: u64,
    ready_ring: VecDeque<SessionId>,
    departures: Option<VecDeque<(SessionId, PlayerId)>>,
    metrics: TransportMetrics,
    queue_byte_limit: Option<usize>,
    inbound_limit: usize,
    outbound_limit: usize,
    queued_bytes: usize,
}

fn frame_queue_bytes(frame: &WireFrame) -> usize {
    frame.payload.len().saturating_add(size_of::<WireFrame>())
}

fn drain_outbound_frames(
    entry: &mut SessionEntry,
    count: usize,
    queued_bytes: &mut usize,
) -> Vec<WireFrame> {
    entry
        .outbound
        .drain(..count)
        .inspect(|frame| {
            let bytes = frame_queue_bytes(frame);
            entry.outbound_bytes -= bytes;
            *queued_bytes -= bytes;
        })
        .collect()
}

fn prepare_queued_frame(
    frame: WireFrame,
    queued_bytes: &mut usize,
    limit: Option<usize>,
) -> ComfortResult<WireFrame> {
    let total = queued_bytes
        .checked_add(frame_queue_bytes(&frame))
        .filter(|&total| limit.is_none_or(|limit| total <= limit))
        .ok_or_else(|| {
            ComfortError::overloaded("shared transport frame queue byte budget reached")
        })?;
    let frame = if limit.is_some() {
        // Detach slices from receive buffers and caller-owned backing storage.
        WireFrame {
            channel: frame.channel,
            payload: Bytes::copy_from_slice(&frame.payload),
        }
    } else {
        frame
    };
    *queued_bytes = total;
    Ok(frame)
}

/// Admission policy for TCP and UDP listeners. Invoked under the table lock.
/// Implementations must return immediately and avoid re-entering the hub.
pub trait ListenerAdmission: std::fmt::Debug + Send + Sync {
    /// Checks a new endpoint before allocating session state.
    fn admit(&self, ip: IpAddr, active: usize, capacity: usize, now_ms: u64) -> ComfortResult<()>;
}

impl ConnectionTable {
    /// Configures listener admission and per-session frame limits before starting listeners.
    /// The frame limits also apply to manually admitted sessions.
    ///
    /// ```
    /// # use comfort_net::session::{ConnectionTable, ListenerAdmission};
    /// # use std::sync::Arc;
    /// # fn configure(table: &mut ConnectionTable, policy: Arc<dyn ListenerAdmission>) {
    /// table.set_listener_policy(policy, 60, 120);
    /// # }
    /// ```
    pub fn set_listener_policy(
        &mut self,
        policy: Arc<dyn ListenerAdmission>,
        frames_per_second: u32,
        burst: u32,
    ) {
        self.admission = Some(policy);
        self.frame_rate = u64::from(frames_per_second.max(1));
        self.burst_milli = u64::from(burst.max(1)) * 1000;
    }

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
            oldest_seen_lower_bound: u64::MAX,
            sessions: HashMap::new(),
            by_addr: HashMap::new(),
            ip_counts: HashMap::new(),
            admission: None,
            frame_rate: 120,
            burst_milli: 240_000,
            ready_ring: VecDeque::new(),
            departures: None,
            metrics: TransportMetrics::default(),
            queue_byte_limit: None,
            inbound_limit: usize::MAX,
            outbound_limit: usize::MAX,
            queued_bytes: 0,
        }
    }

    pub(crate) fn with_queue_byte_limit(mut self, limit: usize) -> Self {
        self.queue_byte_limit = Some(limit);
        self
    }

    pub(crate) fn queued_bytes(&self) -> usize {
        self.queued_bytes
    }

    /// Admits a manually managed connection within global and per-IP connection quotas.
    pub fn admit(&mut self, peer_addr: SocketAddr, now_ms: u64) -> ComfortResult<SessionId> {
        self.admit_on(SessionRoute::External, peer_addr, now_ms)
    }

    pub(crate) fn admit_on(
        &mut self,
        route: SessionRoute,
        peer_addr: SocketAddr,
        now_ms: u64,
    ) -> ComfortResult<SessionId> {
        if let Some(&existing) = self.by_addr.get(&(route, peer_addr)) {
            // A different TCP stream cannot inherit credentials or a writer.
            if matches!(route, SessionRoute::Tcp(_)) {
                self.metrics.rejected_quota_total += 1;
                return Err(ComfortError::overloaded(
                    "previous TCP session still active",
                ));
            }
            return Ok(existing);
        }
        // Pending lifecycle notifications reserve their former admission slot.
        // This bounds the queue even when the simulation stalls.
        if self.sessions.len() + self.departures.as_ref().map_or(0, VecDeque::len)
            >= self.max_connections
        {
            self.metrics.rejected_quota_total += 1;
            return Err(ComfortError::overloaded(
                "global transport connection limit reached",
            ));
        }
        let ip = peer_addr.ip().to_canonical();
        let current_ip_count = self.ip_counts.get(&ip).copied().unwrap_or(0);
        if current_ip_count >= self.max_per_ip {
            self.metrics.rejected_quota_total += 1;
            return Err(ComfortError::rate_limited(
                "per-IP connection quota exceeded",
            ));
        }

        if let Some(policy) = self
            .admission
            .as_ref()
            .filter(|_| route != SessionRoute::External)
        {
            policy
                .admit(ip, self.sessions.len(), self.max_connections, now_ms)
                .inspect_err(|_| self.metrics.rejected_quota_total += 1)?;
        }
        let id = SessionId::from_raw_unchecked(self.next_raw_id);
        self.next_raw_id = self
            .next_raw_id
            .checked_add(1)
            .ok_or_else(|| ComfortError::overloaded("session identifier space exhausted"))?;

        self.sessions
            .insert(id, SessionEntry::new(id, peer_addr, route, now_ms));
        self.oldest_seen_lower_bound = self.oldest_seen_lower_bound.min(now_ms);
        self.by_addr.insert((route, peer_addr), id);
        self.ip_counts.insert(ip, current_ip_count + 1);
        self.metrics.accepted_total += 1;
        self.metrics.active_sessions = self.sessions.len();
        Ok(id)
    }

    /// Looks up a manually admitted session by remote socket address. If only listener sessions
    /// match, returns the earliest admitted active session for that address.
    pub fn session_by_addr(&self, peer_addr: &SocketAddr) -> Option<SessionId> {
        self.by_addr
            .get(&(SessionRoute::External, *peer_addr))
            .copied()
            .or_else(|| {
                self.sessions
                    .values()
                    .filter(|entry| entry.peer_addr == *peer_addr)
                    .map(|entry| entry.id)
                    .min_by_key(|id| id.get())
            })
    }

    /// Marks a session as authenticated and binds an optional [`PlayerId`].
    /// A player binding can be established once. Disconnect before changing
    /// identities so queued frames and cleanup retain their original owner.
    pub fn mark_authenticated(
        &mut self,
        session_id: SessionId,
        player_id: Option<PlayerId>,
    ) -> ComfortResult<()> {
        let entry = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| ComfortError::not_found("session not found"))?;
        if entry
            .auth_deadline
            .is_some_and(|end| tokio::time::Instant::now() >= end)
        {
            return Err(ComfortError::unauthorized(
                "authentication deadline elapsed",
            ));
        }
        if matches!(
            entry.state,
            ConnectionState::Draining | ConnectionState::Closed
        ) || (entry.player_id.is_some() && entry.player_id != player_id)
        {
            return Err(ComfortError::conflict("session owner cannot change"));
        }
        entry.auth_deadline = None;
        if entry.state != ConnectionState::Authenticated {
            entry.state = ConnectionState::Authenticated;
            self.metrics.authenticated_sessions += 1;
        }
        entry.player_id = player_id;
        Ok(())
    }

    /// Bound each sender within the shared queue budget before admitting peers.
    /// Rejected frames consume no queue space. Surface the error to the sender.
    ///
    /// ```
    /// let hub = comfort_net::TransportHub::from_config(&Default::default(), 16);
    /// hub.with_table(|t| t.set_inbound_byte_limit(64 * 1024))?;
    /// # Ok::<(),comfort_core::ComfortError>(())
    /// ```
    pub fn set_inbound_byte_limit(&mut self, bytes: usize) -> ComfortResult<()> {
        if bytes < size_of::<WireFrame>() || self.queue_byte_limit.is_none_or(|total| bytes > total)
        {
            return Err(ComfortError::config(
                "inbound limit must fit the shared byte budget",
            ));
        }
        if !self.sessions.is_empty() {
            return Err(ComfortError::conflict(
                "configure inbound budget before admission",
            ));
        }
        self.inbound_limit = bytes;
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
        // Reuse the idle timestamp for refill. Debt never exceeds the burst
        // (at most u32::MAX * 1000), including after long idle periods.
        let elapsed = now_ms.saturating_sub(entry.last_seen_ms);
        let refill = elapsed.saturating_mul(self.frame_rate);
        let debt = entry.debt_milli.saturating_sub(refill) + 1000;
        if debt > self.burst_milli {
            entry.dropped_inbound += 1;
            self.metrics.inbound_backpressure_drops += 1;
            return Err(ComfortError::rate_limited("session frame rate exceeded"));
        }
        if entry.inbound.len() >= self.queue_capacity {
            entry.dropped_inbound += 1;
            self.metrics.inbound_backpressure_drops += 1;
            return Err(ComfortError::limit_exceeded(
                "per-session inbound queue full (backpressure)",
            ));
        }
        let bytes = frame_queue_bytes(&frame);
        if bytes > self.inbound_limit.saturating_sub(entry.inbound_bytes) {
            entry.dropped_inbound += 1;
            self.metrics.inbound_backpressure_drops += 1;
            return Err(ComfortError::overloaded(
                "session inbound byte budget reached",
            ));
        }
        let was_empty = entry.inbound.is_empty();
        match prepare_queued_frame(frame, &mut self.queued_bytes, self.queue_byte_limit) {
            Ok(frame) => entry.inbound.push_back(frame),
            Err(err) => {
                entry.dropped_inbound += 1;
                self.metrics.inbound_backpressure_drops += 1;
                return Err(err);
            }
        }
        entry.inbound_bytes += bytes;
        entry.debt_milli = debt;
        entry.last_seen_ms = entry.last_seen_ms.max(now_ms);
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
                    entry.inbound_bytes -= frame_queue_bytes(&frame);
                    self.queued_bytes -= frame_queue_bytes(&frame);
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

    pub(crate) fn credit_datagram(&mut self, session_id: SessionId, bytes: usize) {
        if let Some(entry) = self.sessions.get_mut(&session_id) {
            entry.udp_credit = entry
                .udp_credit
                .saturating_add(u16::try_from(bytes).unwrap_or(u16::MAX));
        }
    }

    pub(crate) fn route(&self, id: SessionId) -> Option<SessionRoute> {
        self.sessions.get(&id).map(|e| e.route)
    }

    /// Limit each receiver's pending payload plus frame metadata before
    /// admitting any sessions. Existing aggregate and frame count limits apply.
    /// Rejections preserve queued frames. The caller must handle backpressure.
    ///
    /// ```
    /// let hub=comfort_net::TransportHub::from_config(&Default::default(),16);
    /// hub.with_table(|t|t.set_outbound_byte_limit(64*1024))?;
    /// # Ok::<(),comfort_core::ComfortError>(())
    /// ```
    pub fn set_outbound_byte_limit(&mut self, bytes: usize) -> ComfortResult<()> {
        if bytes < size_of::<WireFrame>() || self.queue_byte_limit.is_none_or(|total| bytes > total)
        {
            return Err(ComfortError::config(
                "outbound limit requires a bounded hub and must fit its byte budget",
            ));
        }
        if !self.sessions.is_empty() {
            return Err(ComfortError::conflict(
                "configure outbound budget before admission",
            ));
        }
        self.outbound_limit = bytes;
        Ok(())
    }

    /// Enqueues an outbound frame destined for `session_id`.
    pub fn push_outbound(&mut self, session_id: SessionId, frame: WireFrame) -> ComfortResult<()> {
        self.enqueue(session_id, None, frame).map(|_| ())
    }

    pub(crate) fn enqueue(
        &mut self,
        session_id: SessionId,
        key: Option<u64>,
        frame: WireFrame,
    ) -> ComfortResult<bool> {
        if frame.channel & crate::CHANNEL_BATCH_FLAG != 0 {
            return Err(ComfortError::validation("reserved channel"));
        }
        let entry = self
            .sessions
            .get_mut(&session_id)
            .ok_or_else(|| ComfortError::not_found("session not found"))?;
        if matches!(entry.route, SessionRoute::Udp(_))
            && frame.payload.len() > UDP_PACKET_BYTES - FRAME_HEADER_LEN
        {
            return Err(ComfortError::limit_exceeded(
                "outbound frame exceeds UDP packet size",
            ));
        }
        if key.is_some() && entry.state != ConnectionState::Authenticated {
            return Err(ComfortError::unauthorized(
                "snapshot requires authenticated session",
            ));
        }
        // Only the tail can be superseded. A drained queue has no candidate,
        // even if its old key is still present. Normal pushes clear the key.
        let tail = entry
            .outbound
            .back_mut()
            .filter(|f| key.is_some() && entry.latest_tail == key && f.channel == frame.channel);
        let replaced = tail.as_deref().map_or(0, frame_queue_bytes);
        let next = (entry.outbound_bytes - replaced)
            .checked_add(frame_queue_bytes(&frame))
            .filter(|&n| n <= self.outbound_limit)
            .ok_or_else(|| {
                entry.dropped_outbound += 1;
                self.metrics.outbound_backpressure_drops += 1;
                ComfortError::overloaded("receiver queue byte limit reached")
            })?;
        if let Some(old) = tail {
            let mut charged = self.queued_bytes - replaced;
            let replacement = prepare_queued_frame(frame, &mut charged, self.queue_byte_limit)
                .inspect_err(|_| {
                    entry.dropped_outbound += 1;
                    self.metrics.outbound_backpressure_drops += 1;
                })?;
            *old = replacement;
            entry.outbound_bytes = next;
            self.queued_bytes = charged;
            return Ok(true);
        }
        // A standalone frame is an upper bound on its share of a batched
        // datagram. Charge only after the queue actually accepts the frame.
        let charge = if matches!(entry.route, SessionRoute::Udp(_))
            && entry.state != ConnectionState::Authenticated
        {
            u16::try_from(FRAME_HEADER_LEN + frame.payload.len()).expect("UDP packet fits MTU")
        } else {
            0
        };
        if charge > entry.udp_credit {
            self.metrics.outbound_backpressure_drops += 1;
            return Err(ComfortError::limit_exceeded(
                "UDP reply exceeds unverified request budget",
            ));
        }
        if entry.outbound.len() >= self.queue_capacity {
            entry.dropped_outbound += 1;
            self.metrics.outbound_backpressure_drops += 1;
            return Err(ComfortError::limit_exceeded(
                "per-session outbound queue full (slow consumer)",
            ));
        }
        match prepare_queued_frame(frame, &mut self.queued_bytes, self.queue_byte_limit) {
            Ok(frame) => {
                entry.udp_credit -= charge;
                let first = entry.outbound.is_empty();
                entry.outbound_bytes = next;
                entry.latest_tail = key;
                entry.outbound.push_back(frame);
                if first {
                    if let Some(writer) = &entry.writer {
                        writer.notify_one();
                    }
                }
            }
            Err(err) => {
                entry.dropped_outbound += 1;
                self.metrics.outbound_backpressure_drops += 1;
                return Err(err);
            }
        }
        Ok(false)
    }

    // Install before releasing the admission lock. Notify retains a permit even
    // when the socket task is not yet waiting, and coalesces bursts per writer.
    pub(crate) fn attach_writer(
        &mut self,
        id: SessionId,
        writer: Arc<Notify>,
        deadline: Option<tokio::time::Instant>,
    ) {
        if let Some(entry) = self.sessions.get_mut(&id) {
            entry.writer = Some(writer);
            entry.auth_deadline = deadline;
        }
    }

    pub(crate) fn take_tcp_batch(&mut self, id: SessionId, dst: &mut Vec<WireFrame>) -> bool {
        let Some(entry) = self.sessions.get_mut(&id) else {
            return false;
        };
        dst.clear();
        let n = entry.outbound.len().min(32);
        for frame in entry.outbound.drain(..n) {
            let bytes = frame_queue_bytes(&frame);
            self.queued_bytes -= bytes;
            entry.outbound_bytes -= bytes;
            dst.push(frame);
        }
        if !entry.outbound.is_empty() {
            if let Some(writer) = &entry.writer {
                writer.notify_one();
            }
        }
        true
    }

    /// Drains up to `max_frames` outbound frames queued for `session_id`.
    pub fn drain_outbound(&mut self, session_id: SessionId, max_frames: usize) -> Vec<WireFrame> {
        let Some(entry) = self.sessions.get_mut(&session_id) else {
            return Vec::new();
        };
        let n = max_frames.min(entry.outbound.len());
        drain_outbound_frames(entry, n, &mut self.queued_bytes)
    }

    /// Drains up to `max_per_session` outbound frames across all sessions with pending data.
    pub fn drain_all_outbound(
        &mut self,
        max_per_session: usize,
    ) -> Vec<(SocketAddr, Vec<WireFrame>)> {
        self.drain_outbound_matching(max_per_session, |_| true)
    }

    pub(crate) fn drain_listener_outbound(
        &mut self,
        route: SessionRoute,
        max_per_session: usize,
    ) -> Vec<(SocketAddr, Vec<WireFrame>)> {
        self.drain_outbound_matching(max_per_session, |entry| entry.route == route)
    }

    fn drain_outbound_matching(
        &mut self,
        max_per_session: usize,
        matches: impl Fn(&SessionEntry) -> bool,
    ) -> Vec<(SocketAddr, Vec<WireFrame>)> {
        let mut out = Vec::new();
        for entry in self.sessions.values_mut() {
            if !entry.outbound.is_empty() && matches(entry) {
                let n = max_per_session.min(entry.outbound.len());
                let frames = drain_outbound_frames(entry, n, &mut self.queued_bytes);
                out.push((entry.peer_addr, frames));
            }
        }
        out
    }

    /// Track departures of authenticated players for simulation cleanup.
    /// Call before admission and drain every tick. Each pending entry reserves
    /// one connection slot, so a stalled consumer cannot grow the queue.
    ///
    /// ```
    /// use comfort_net::ConnectionTable;
    /// let mut table = ConnectionTable::new(16, 4, 8, 1, 30000);
    /// table.track_departures();
    /// let mut departed = Vec::new();
    /// table.drain_departures(&mut departed);
    /// ```
    pub fn track_departures(&mut self) {
        self.departures.get_or_insert_with(VecDeque::new);
    }

    /// Replace the scratch list with departed session and player pairs.
    /// Verify ownership in the simulation before despawning.
    pub fn drain_departures(&mut self, out: &mut Vec<(SessionId, PlayerId)>) {
        out.clear();
        if let Some(queue) = &mut self.departures {
            out.extend(queue.drain(..));
        }
    }

    /// Removes and returns a session entry, decrementing per-IP quotas cleanly.
    pub fn disconnect(&mut self, session_id: SessionId) -> Option<SessionEntry> {
        let entry = self.remove_session(session_id)?;
        if !entry.inbound.is_empty() {
            self.ready_ring.retain(|&ready| ready != session_id);
        }
        Some(entry)
    }

    fn remove_session(&mut self, session_id: SessionId) -> Option<SessionEntry> {
        let mut entry = self.sessions.remove(&session_id)?;
        if entry.state == ConnectionState::Authenticated {
            if let (Some(queue), Some(player)) = (&mut self.departures, entry.player_id) {
                queue.push_back((session_id, player));
            }
            self.metrics.authenticated_sessions =
                self.metrics.authenticated_sessions.saturating_sub(1);
        }
        if let Some(writer) = entry.writer.take() {
            writer.notify_one();
        }
        entry.state = ConnectionState::Closed;
        self.by_addr.remove(&(entry.route, entry.peer_addr));
        // Charges already track fair polls, partial drains and tail replacement.
        self.queued_bytes -= entry.inbound_bytes + entry.outbound_bytes;
        let ip = entry.peer_addr.ip().to_canonical();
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
        // Activity only moves last_seen_ms forward. Until the earliest
        // possible expiry, even a completely full table needs no traversal.
        let idle_timeout_ms = self.idle_timeout_ms;
        if now_ms.saturating_sub(self.oldest_seen_lower_bound) <= idle_timeout_ms {
            return Vec::new();
        }
        let mut oldest = u64::MAX;
        let expired = self.disconnect_matching(|entry| {
            if now_ms.saturating_sub(entry.last_seen_ms) > idle_timeout_ms {
                return true;
            }
            oldest = oldest.min(entry.last_seen_ms);
            false
        });
        self.oldest_seen_lower_bound = oldest;
        self.metrics.idle_reaped_total += expired.len() as u64;
        expired
    }

    pub(crate) fn reap_listener_idle(&mut self, route: SessionRoute, now_ms: u64) {
        let idle_timeout_ms = self.idle_timeout_ms;
        if now_ms.saturating_sub(self.oldest_seen_lower_bound) <= idle_timeout_ms {
            return;
        }
        let expired = self.disconnect_matching(|entry| {
            entry.route == route && now_ms.saturating_sub(entry.last_seen_ms) > idle_timeout_ms
        });
        self.metrics.idle_reaped_total += expired.len() as u64;
    }

    pub(crate) fn disconnect_listener(&mut self, route: SessionRoute) {
        self.disconnect_matching(|entry| entry.route == route);
    }

    fn disconnect_matching(
        &mut self,
        mut matches: impl FnMut(&SessionEntry) -> bool,
    ) -> Vec<SessionId> {
        let ids: Vec<_> = self
            .sessions
            .values()
            .filter(|entry| matches(entry))
            .map(|entry| entry.id)
            .collect();
        for &id in &ids {
            self.remove_session(id);
        }
        if !ids.is_empty() {
            self.ready_ring.retain(|id| self.sessions.contains_key(id));
        }
        ids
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

#[cfg(test)]
mod writer_tests {
    use super::*;

    #[test]
    fn authenticated_owner_survives_rebinding_attempts() {
        let mut t = ConnectionTable::new(1, 1, 1, 1, 1000);
        t.track_departures();
        let id = t.admit(([127, 0, 0, 1], 42).into(), 0).unwrap();
        let owner = PlayerId::new(1).unwrap();
        t.mark_authenticated(id, None).unwrap();
        for _ in 0..2 {
            t.mark_authenticated(id, Some(owner)).unwrap();
        }
        assert!(t.mark_authenticated(id, None).is_err());
        assert!(t
            .mark_authenticated(id, Some(PlayerId::new(2).unwrap()))
            .is_err());
        assert_eq!(t.metrics().authenticated_sessions, 1);
        t.disconnect(id);
        let mut departed = Vec::new();
        t.drain_departures(&mut departed);
        assert_eq!(departed, [(id, owner)]);
        assert_eq!(t.metrics().authenticated_sessions, 0);
    }

    #[test]
    fn departures_reserve_capacity_and_expired_handshakes_fail_closed() {
        let mut table = ConnectionTable::new(1, 1, 8, 4, 1000);
        table.track_departures();
        let peer = ([127, 0, 0, 1], 5000).into();
        let player = PlayerId::new(7).unwrap();
        let first = table.admit(peer, 0).unwrap();
        table.attach_writer(
            first,
            Arc::new(Notify::new()),
            Some(tokio::time::Instant::now()),
        );
        table
            .push_inbound(
                first,
                WireFrame::new(1, Bytes::from_static(b"hello")).unwrap(),
                500,
            )
            .unwrap();
        assert!(table.mark_authenticated(first, Some(player)).is_err());
        table.disconnect(first);
        let next = table.admit(peer, 600).unwrap();
        table.mark_authenticated(next, Some(player)).unwrap();
        assert_eq!(table.reap_idle(1601), vec![next]);
        assert!(table.admit(peer, 1700).is_err());
        let mut departed = Vec::new();
        table.drain_departures(&mut departed);
        assert_eq!(departed, [(next, player)]);
        assert!(table.admit(peer, 1700).is_ok());
        table.drain_departures(&mut departed);
        assert!(departed.is_empty());
    }

    #[test]
    fn inbound_isolation_survives_rejection_poll_and_disconnect() {
        let frame = WireFrame::new(1, "bounded").unwrap();
        let cap = frame_queue_bytes(&frame);
        let mut t = ConnectionTable::new(2, 2, 8, 1, 1000).with_queue_byte_limit(2 * cap);
        assert!(t.set_inbound_byte_limit(0).is_err());
        assert!(t.set_inbound_byte_limit(2 * cap + 1).is_err());
        t.set_inbound_byte_limit(cap).unwrap();
        let a = t.admit(([127, 0, 0, 1], 9001).into(), 0).unwrap();
        let b = t.admit(([127, 0, 0, 1], 9002).into(), 0).unwrap();
        assert!(t.set_inbound_byte_limit(cap).is_err());
        t.push_inbound(a, frame.clone(), 1).unwrap();
        assert!(t.push_inbound(a, frame.clone(), 1).is_err());
        t.push_inbound(b, frame.clone(), 1).unwrap();
        assert_eq!(t.queued_bytes(), 2 * cap);
        assert_eq!(t.poll_fair_inbound(1)[0].session_id, a);
        assert_eq!(t.get(a).unwrap().queued_inbound_bytes(), 0);
        t.push_inbound(a, frame, 2).unwrap();
        assert_eq!(t.poll_fair_inbound(1)[0].session_id, b);
        t.disconnect(a);
        assert_eq!(t.queued_bytes(), 0);
        assert_eq!(t.metrics().inbound_backpressure_drops, 1);
    }

    #[test]
    fn disconnect_refunds_only_the_remaining_duplex_charge() {
        let mut t = ConnectionTable::new(2, 2, 64, 1, 1000).with_queue_byte_limit(65536);
        let other = t.admit(([127, 0, 0, 1], 9002).into(), 0).unwrap();
        t.push_outbound(other, WireFrame::new(1, "keep").unwrap())
            .unwrap();
        let baseline = t.queued_bytes();
        for n in 1..32 {
            let id = t.admit(([127, 0, 0, 1], 9001).into(), 0).unwrap();
            t.mark_authenticated(id, None).unwrap();
            for size in 1..=n {
                let f = WireFrame::new(1, Bytes::from(vec![1; size])).unwrap();
                t.push_inbound(id, f.clone(), 1).unwrap();
                t.push_outbound(id, f).unwrap();
            }
            t.enqueue(id, Some(3), WireFrame::new(1, "longer").unwrap())
                .unwrap();
            assert!(t
                .enqueue(id, Some(3), WireFrame::new(1, "x").unwrap())
                .unwrap());
            t.poll_fair_inbound(n / 2);
            t.drain_outbound(id, n / 3);
            let entry = t.disconnect(id).unwrap();
            assert_eq!(
                entry.inbound_bytes + entry.outbound_bytes,
                entry
                    .inbound
                    .iter()
                    .chain(&entry.outbound)
                    .map(frame_queue_bytes)
                    .sum::<usize>()
            );
            assert_eq!(t.queued_bytes(), baseline);
        }
    }

    #[test]
    fn slow_peer_does_not_consume_another_receivers_budget() {
        let frame = |n| WireFrame::new(1, Bytes::from(vec![7; n])).unwrap();
        let cap = 2 * frame_queue_bytes(&frame(8));
        let mut t = ConnectionTable::new(2, 2, 8, 4, 1000).with_queue_byte_limit(cap * 2);
        assert!(t.set_outbound_byte_limit(0).is_err());
        assert!(t.set_outbound_byte_limit(cap * 2 + 1).is_err());
        t.set_outbound_byte_limit(cap).unwrap();
        let slow = t.admit(([127, 0, 0, 1], 9001).into(), 0).unwrap();
        let fast = t.admit(([127, 0, 0, 1], 9002).into(), 0).unwrap();
        t.mark_authenticated(slow, None).unwrap();
        assert!(t.set_outbound_byte_limit(cap * 2).is_err());
        let receipt = WireFrame::new(1, "receipt!").unwrap();
        t.push_outbound(slow, receipt.clone()).unwrap();
        assert!(!t.enqueue(slow, Some(2), frame(8)).unwrap());
        for _ in 0..1000 {
            assert!(t.enqueue(slow, Some(2), frame(9)).is_err());
            assert!(t.push_outbound(slow, frame(1)).is_err());
            t.push_outbound(fast, receipt.clone()).unwrap();
            assert_eq!(t.drain_outbound(fast, 1), std::slice::from_ref(&receipt));
            assert_eq!(t.queued_bytes(), cap);
        }
        assert_eq!(t.metrics().outbound_backpressure_drops, 2000);
        assert_eq!(t.get(slow).unwrap().queued_outbound_bytes(), cap);
        assert!(t.enqueue(slow, Some(2), frame(4)).unwrap());
        assert_eq!(t.queued_bytes(), cap - 4);
        assert_eq!(t.drain_all_outbound(1)[0].1, [receipt]);
        assert_eq!(
            t.get(slow).unwrap().queued_outbound_bytes(),
            frame_queue_bytes(&frame(4))
        );
        t.push_outbound(slow, frame(12)).unwrap();
        t.disconnect(slow);
        assert_eq!(t.queued_bytes(), 0);
    }

    #[test]
    fn overlapping_tcp_endpoints_never_share_identity() {
        let mut table = ConnectionTable::new(4, 4, 8, 4, 1000);
        let peer = ([127, 0, 0, 1], 5000).into();
        let bind = ([127, 0, 0, 1], 5001).into();
        let route = SessionRoute::Tcp(bind);
        let old = table.admit_on(route, peer, 0).unwrap();
        table.mark_authenticated(old, None).unwrap();
        assert!(table.admit_on(route, peer, 1).is_err());
        assert_eq!(table.metrics().authenticated_sessions, 1);
        table.disconnect(old);
        assert_ne!(old, table.admit_on(route, peer, 2).unwrap());
        assert_eq!(table.metrics().authenticated_sessions, 0);
        let udp = SessionRoute::Udp(bind);
        assert_eq!(
            table.admit_on(udp, peer, 3).unwrap(),
            table.admit_on(udp, peer, 4).unwrap()
        );
    }

    #[tokio::test]
    async fn writer_retains_early_notification_and_rearms_after_batch_limit() {
        let mut table = ConnectionTable::new(1, 1, 64, 4, 1000).with_queue_byte_limit(8192);
        let peer = ([127, 0, 0, 1], 5000).into();
        let route = SessionRoute::Tcp(([127, 0, 0, 1], 5001).into());
        let id = table.admit_on(route, peer, 0).unwrap();
        let writer = Arc::new(Notify::new());
        table.attach_writer(id, writer.clone(), None);
        let mut batch = Vec::new();
        for i in 0..33 {
            table
                .push_outbound(id, WireFrame::new(1, Bytes::from(vec![i])).unwrap())
                .unwrap();
        }
        for n in [32, 1] {
            tokio::time::timeout(std::time::Duration::from_secs(1), writer.notified())
                .await
                .unwrap();
            assert!(table.take_tcp_batch(id, &mut batch));
            assert_eq!(batch.len(), n);
            assert_eq!(
                table.get(id).unwrap().queued_outbound_bytes(),
                table.queued_bytes()
            );
        }
        assert_eq!(batch[0].payload[0], 32);
        assert_eq!(table.queued_bytes(), 0);
        table.disconnect(id);
        tokio::time::timeout(std::time::Duration::from_secs(1), writer.notified())
            .await
            .unwrap();
        assert!(!table.take_tcp_batch(id, &mut batch));
    }
}
