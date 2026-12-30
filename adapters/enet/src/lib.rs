#![forbid(unsafe_code)]
//! # `comfort-adapter-enet`
//!
//! Pure-Rust, memory-safe ENet-style reliable and sequenced UDP adapter with:
//! - **Stateless HMAC-SHA256 Handshake Cookies**: Zero session state allocated prior to source-IP
//!   ownership proof, and pre-auth responses never exceed request byte size (anti-amplification).
//! - **Multi-Channel Delivery**:
//!   - [`DeliveryMode::ReliableOrdered`] with sliding 32-packet ACK bitmask, RTO retransmission,
//!     bounded unacked window, and duplicate suppression.
//!   - [`DeliveryMode::UnreliableSequenced`] dropping stale out-of-order movement updates without
//!     head-of-line blocking.
//! - This uses the Comfort wire protocol. Standard ENet clients use a different handshake and framing.
//! - **Generic Transport Boundary**: Carries opaque channel payloads; game-specific packet opcodes
//!   remain strictly in downstream consumers.

pub mod reference_wire;

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::net::SocketAddr;

use bytes::{BufMut, Bytes, BytesMut};
use comfort_core::{ComfortError, ComfortResult, SessionId};
use hmac::{Hmac, KeyInit, Mac};
use rand::RngCore;
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

/// Wire magic `"CE"` (`0x4345`) for Comfort ENet-compatible UDP packets.
pub const ENET_MAGIC: u16 = 0x4345;
const PKT_CLIENT_HELLO: u8 = 0x01;
const PKT_COOKIE_CHALLENGE: u8 = 0x02;
const PKT_CONNECT_CONFIRM: u8 = 0x03;
const PKT_CONNECT_ACK: u8 = 0x04;
const PKT_DATA_RELIABLE: u8 = 0x10;
const PKT_DATA_UNRELIABLE_SEQ: u8 = 0x11;
const PKT_ACK_ONLY: u8 = 0x12;
const PKT_DISCONNECT: u8 = 0x1F;

/// Minimum padded `PKT_CLIENT_HELLO` size in bytes so `CookieChallenge` (`43` bytes) never amplifies!
pub const MIN_CLIENT_HELLO_BYTES: usize = 48;

/// Channel delivery guarantee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryMode {
    /// Guaranteed in-order delivery with ACK bitmask tracking and RTO retransmission.
    ReliableOrdered,
    /// Best-effort delivery that discards packets older than the highest received sequence.
    UnreliableSequenced,
}

/// Decoded inbound message delivered from an established UDP peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnetMessage {
    /// Authenticated/verified transport session ID.
    pub session_id: SessionId,
    /// Remote peer UDP address.
    pub peer_addr: SocketAddr,
    /// Logical channel (`0..=15`).
    pub channel: u8,
    /// Delivery guarantee mode used by sender.
    pub mode: DeliveryMode,
    /// Payload bytes.
    pub payload: Bytes,
}

#[derive(Debug)]
struct UnackedEntry {
    packet_bytes: Bytes,
    last_sent_ms: u64,
    attempts: u8,
}

#[derive(Debug, Default)]
struct ChannelState {
    next_send_reliable_seq: u32,
    next_expect_reliable_seq: u32,
    sent_unreliable_seq: u32,
    highest_unreliable_seq: Option<u32>,
    out_of_order: BTreeMap<u32, Bytes>,
    unacked: BTreeMap<u32, UnackedEntry>,
}

#[derive(Debug)]
struct PeerState {
    session_id: SessionId,
    peer_addr: SocketAddr,
    last_seen_ms: u64,
    channels: [ChannelState; 8],
    dirty_acks: [Option<(u32, u32)>; 8],
}

/// Configuration for [`EnetEndpoint`].
#[derive(Clone, Debug)]
pub struct EnetConfig {
    /// Maximum concurrent established peers.
    pub max_peers: usize,
    /// Maximum datagram MTU in bytes.
    pub mtu: usize,
    /// Maximum unacknowledged reliable packets per channel.
    pub max_unacked_per_channel: usize,
    /// Retransmission timeout in milliseconds.
    pub rto_ms: u64,
    /// Maximum retransmit attempts before disconnecting dead peer.
    pub max_retries: u8,
    /// Cookie validity window in seconds.
    pub cookie_ttl_secs: u64,
    /// Peer idle timeout in milliseconds.
    pub idle_timeout_ms: u64,
}

impl Default for EnetConfig {
    fn default() -> Self {
        Self {
            max_peers: 2048,
            mtu: 1200,
            max_unacked_per_channel: 64,
            rto_ms: 150,
            max_retries: 8,
            cookie_ttl_secs: 15,
            idle_timeout_ms: 30_000,
        }
    }
}

// One challenge costs 1000 units. Millisecond refills retain fractional
// credit across calls without floating-point rounding or per-address state.
struct ChallengeBudget {
    per_second: u32,
    capacity: u64,
    credit: u64,
    last_ms: u64,
}

impl ChallengeBudget {
    fn new(per_second: u32, burst: u32) -> Self {
        let capacity = u64::from(burst) * 1000;
        Self {
            per_second,
            capacity,
            credit: capacity,
            last_ms: 0,
        }
    }

    fn take(&mut self, now_ms: u64) -> bool {
        let elapsed = now_ms.saturating_sub(self.last_ms);
        self.last_ms = self.last_ms.max(now_ms);
        let refill = elapsed.saturating_mul(u64::from(self.per_second));
        self.credit = self.capacity.min(self.credit.saturating_add(refill));
        if self.credit < 1000 {
            return false;
        }
        self.credit -= 1000;
        true
    }
}

/// Deterministic, I/O-decoupled ENet-style protocol endpoint (usable over real `UdpSocket` or `SimulatedNetwork`).
pub struct EnetEndpoint {
    cfg: EnetConfig,
    cookie_secret: [u8; 32],
    consumed_cookies: BTreeSet<(u64, [u8; 32])>,
    next_session_raw: u64,
    peers_by_addr: HashMap<SocketAddr, PeerState>,
    addr_by_session: HashMap<SessionId, SocketAddr>,
    outbound_wire: Vec<(SocketAddr, Bytes)>,
    outbound_limit: usize,
    queued_challenges: usize,
    challenge_budget: ChallengeBudget,
    challenge_rate_drops: u64,
    amplification_blocked: u64,
    invalid_cookies: u64,
    retransmits_total: u64,
}

impl std::fmt::Debug for EnetEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnetEndpoint")
            .field("config", &self.cfg)
            .field("active_peers", &self.peers_by_addr.len())
            .field("queued_datagrams", &self.outbound_wire.len())
            .finish_non_exhaustive()
    }
}

impl EnetEndpoint {
    /// Creates a new server/peer endpoint with a CSPRNG cookie secret.
    pub fn new(cfg: EnetConfig) -> Self {
        let mut secret = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut secret);
        Self::with_secret(cfg, secret)
    }

    /// Creates an endpoint with an explicit 32-byte cookie secret (for deterministic simulation tests).
    pub fn with_secret(cfg: EnetConfig, cookie_secret: [u8; 32]) -> Self {
        let rate = comfort_core::ShieldConfig::default().pre_auth_global_rps;
        let outbound_limit = cfg.max_peers.saturating_mul(4).clamp(64, 8192);
        Self {
            cfg,
            cookie_secret,
            consumed_cookies: BTreeSet::new(),
            next_session_raw: 1,
            peers_by_addr: HashMap::new(),
            addr_by_session: HashMap::new(),
            outbound_wire: Vec::new(),
            outbound_limit,
            queued_challenges: 0,
            challenge_budget: ChallengeBudget::new(rate, rate.saturating_mul(2)),
            challenge_rate_drops: 0,
            amplification_blocked: 0,
            invalid_cookies: 0,
            retransmits_total: 0,
        }
    }

    /// Sets an endpoint-wide token bucket for cookie challenges before serving traffic.
    /// The bucket starts full. Both arguments must be positive. The default uses Shield’s
    /// pre-auth rate and two seconds of burst capacity, plus the queue limit. Calling this builder again resets the bucket.
    ///
    /// Supply trusted monotonic milliseconds to [`Self::handle_datagram`]. Clock
    /// rollback grants no credit. Drains release queue slots without refilling
    /// the bucket. Over-budget hellos return `rate_limited` without a reply.
    ///
    /// ```
    /// use comfort_adapter_enet::{EnetConfig, EnetEndpoint};
    /// let endpoint = EnetEndpoint::new(EnetConfig::default())
    ///     .with_challenge_rate_limit(100, 25).unwrap();
    /// ```
    pub fn with_challenge_rate_limit(mut self, per_second: u32, burst: u32) -> ComfortResult<Self> {
        if per_second == 0 || burst == 0 {
            return Err(ComfortError::validation(
                "challenge rate and burst must be positive",
            ));
        }
        self.challenge_budget = ChallengeBudget::new(per_second, burst);
        Ok(self)
    }

    /// Builds a padded `ClientHello` packet (`>= 48` bytes to prevent amplification).
    pub fn build_client_hello(client_nonce: u64) -> Bytes {
        let mut buf = BytesMut::with_capacity(MIN_CLIENT_HELLO_BYTES);
        buf.put_u16(ENET_MAGIC);
        buf.put_u8(PKT_CLIENT_HELLO);
        buf.put_u64(client_nonce);
        // Zero-pad to MIN_CLIENT_HELLO_BYTES (48 bytes)
        buf.resize(MIN_CLIENT_HELLO_BYTES, 0);
        buf.freeze()
    }

    /// Extracts `(client_nonce, issued_sec, cookie_tag)` from a server `CookieChallenge` and builds `ConnectConfirm`.
    pub fn build_connect_confirm_from_challenge(challenge: &[u8]) -> ComfortResult<Bytes> {
        if challenge.len() != 43
            || u16::from_be_bytes([challenge[0], challenge[1]]) != ENET_MAGIC
            || challenge[2] != PKT_COOKIE_CHALLENGE
        {
            return Err(ComfortError::validation("malformed CookieChallenge packet"));
        }
        let mut out = BytesMut::with_capacity(43);
        out.put_u16(ENET_MAGIC);
        out.put_u8(PKT_CONNECT_CONFIRM);
        out.extend_from_slice(&challenge[3..43]);
        Ok(out.freeze())
    }

    /// Checks whether `pkt` is a `ConnectAck` and returns the assigned server [`SessionId`].
    pub fn parse_connect_ack(pkt: &[u8]) -> Option<SessionId> {
        if pkt.len() == 11
            && u16::from_be_bytes([pkt[0], pkt[1]]) == ENET_MAGIC
            && pkt[2] == PKT_CONNECT_ACK
        {
            let raw = u64::from_be_bytes([
                pkt[3], pkt[4], pkt[5], pkt[6], pkt[7], pkt[8], pkt[9], pkt[10],
            ]);
            SessionId::new(raw)
        } else {
            None
        }
    }

    /// Registers a peer after a ConnectAck. New peers beyond the cap are ignored.
    /// Use [`Self::try_register_connected_peer`] for explicit admission errors.
    pub fn register_connected_peer(
        &mut self,
        server_addr: SocketAddr,
        session_id: SessionId,
        now_ms: u64,
    ) {
        let _ = self.try_register_connected_peer(server_addr, session_id, now_ms);
    }

    /// Registers a client-side peer unless the peer table is full or the session ID is already bound.
    pub fn try_register_connected_peer(
        &mut self,
        server_addr: SocketAddr,
        session_id: SessionId,
        now_ms: u64,
    ) -> ComfortResult<()> {
        if self
            .addr_by_session
            .get(&session_id)
            .is_some_and(|addr| *addr != server_addr)
        {
            return Err(ComfortError::conflict("ENet session ID is already bound"));
        }
        if let Some(existing) = self.peers_by_addr.get(&server_addr) {
            self.addr_by_session.remove(&existing.session_id);
        } else if self.peers_by_addr.len() >= self.cfg.max_peers {
            return Err(ComfortError::overloaded("max ENet peers reached"));
        }
        self.addr_by_session.insert(session_id, server_addr);
        self.peers_by_addr.insert(
            server_addr,
            PeerState {
                session_id,
                peer_addr: server_addr,
                last_seen_ms: now_ms,
                channels: Default::default(),
                dirty_acks: [None; 8],
            },
        );
        Ok(())
    }

    /// Processes an inbound UDP datagram at `now_ms`, returning zero or more ordered [`EnetMessage`] items.
    /// The challenge queue reserves at most a quarter of the outbound slots.
    /// Either drain releases those slots. See [`Self::with_challenge_rate_limit`]
    /// for a time budget. Apply ingress policing before processing untrusted datagrams.
    pub fn handle_datagram(
        &mut self,
        from: SocketAddr,
        datagram: Bytes,
        now_ms: u64,
    ) -> ComfortResult<Vec<EnetMessage>> {
        if datagram.len() < 3 || datagram.len() > self.cfg.mtu {
            return Err(ComfortError::validation(
                "UDP datagram outside valid size bounds",
            ));
        }
        if u16::from_be_bytes([datagram[0], datagram[1]]) != ENET_MAGIC {
            return Err(ComfortError::validation("invalid ENet magic"));
        }

        match datagram[2] {
            PKT_CLIENT_HELLO => {
                // Anti-amplification invariant: refuse unpadded small hellos without replying!
                if datagram.len() < MIN_CLIENT_HELLO_BYTES {
                    self.amplification_blocked += 1;
                    return Err(ComfortError::validation(
                        "unpadded ClientHello rejected (anti-amplification)",
                    ));
                }
                if self.queued_challenges >= self.outbound_limit / 4
                    || self.outbound_wire.len() >= self.outbound_limit
                {
                    return Err(ComfortError::overloaded("ENet challenge queue full"));
                }
                if !self.challenge_budget.take(now_ms) {
                    self.challenge_rate_drops = self.challenge_rate_drops.saturating_add(1);
                    return Err(ComfortError::rate_limited("ENet challenge rate exhausted"));
                }
                let nonce = u64::from_be_bytes([
                    datagram[3],
                    datagram[4],
                    datagram[5],
                    datagram[6],
                    datagram[7],
                    datagram[8],
                    datagram[9],
                    datagram[10],
                ]);
                let issued_sec = now_ms / 1000;
                let tag = self.compute_cookie(from, nonce, issued_sec);
                let mut reply = BytesMut::with_capacity(43);
                reply.put_u16(ENET_MAGIC);
                reply.put_u8(PKT_COOKIE_CHALLENGE);
                reply.put_u64(nonce);
                reply.put_u64(issued_sec);
                reply.extend_from_slice(&tag[..24]);
                debug_assert!(reply.len() <= datagram.len());
                self.outbound_wire.push((from, reply.freeze()));
                self.queued_challenges += 1;
                Ok(Vec::new())
            }
            PKT_CONNECT_CONFIRM => {
                if datagram.len() != 43 {
                    return Err(ComfortError::validation("invalid ConnectConfirm length"));
                }
                let nonce = u64::from_be_bytes([
                    datagram[3],
                    datagram[4],
                    datagram[5],
                    datagram[6],
                    datagram[7],
                    datagram[8],
                    datagram[9],
                    datagram[10],
                ]);
                let issued_sec = u64::from_be_bytes([
                    datagram[11],
                    datagram[12],
                    datagram[13],
                    datagram[14],
                    datagram[15],
                    datagram[16],
                    datagram[17],
                    datagram[18],
                ]);
                let now_sec = now_ms / 1000;
                if issued_sec > now_sec || now_sec - issued_sec > self.cfg.cookie_ttl_secs {
                    self.invalid_cookies += 1;
                    return Err(ComfortError::unauthorized("expired handshake cookie"));
                }
                let expected = self.compute_cookie(from, nonce, issued_sec);
                if expected[..24].ct_eq(&datagram[19..43]).unwrap_u8() != 1 {
                    self.invalid_cookies += 1;
                    return Err(ComfortError::unauthorized("invalid handshake cookie"));
                }
                if self.outbound_wire.len() >= self.outbound_limit {
                    return Err(ComfortError::overloaded(
                        "ENet outbound datagram queue full",
                    ));
                }
                let session_id = if let Some(existing) = self.peers_by_addr.get(&from) {
                    existing.session_id
                } else {
                    if self.peers_by_addr.len() >= self.cfg.max_peers {
                        return Err(ComfortError::overloaded("max ENet peers reached"));
                    }
                    // Retain accepted challenges across disconnects until expiry.
                    // Duplicate confirms on a live session still resend its ACK.
                    for _ in 0..8 {
                        if !self.consumed_cookies.first().is_some_and(|(time, _)| {
                            now_sec.saturating_sub(*time) > self.cfg.cookie_ttl_secs
                        }) {
                            break;
                        }
                        self.consumed_cookies.pop_first();
                    }
                    if self.consumed_cookies.len() >= self.cfg.max_peers.saturating_mul(2).max(64) {
                        return Err(ComfortError::overloaded(
                            "handshake replay budget exhausted",
                        ));
                    }
                    if !self.consumed_cookies.insert((issued_sec, expected)) {
                        self.invalid_cookies += 1;
                        return Err(ComfortError::unauthorized("consumed handshake cookie"));
                    }
                    let id = SessionId::from_raw_unchecked(self.next_session_raw);
                    self.next_session_raw =
                        self.next_session_raw.checked_add(1).ok_or_else(|| {
                            ComfortError::overloaded("ENet session identifiers exhausted")
                        })?;
                    self.addr_by_session.insert(id, from);
                    self.peers_by_addr.insert(
                        from,
                        PeerState {
                            session_id: id,
                            peer_addr: from,
                            last_seen_ms: now_ms,
                            channels: Default::default(),
                            dirty_acks: [None; 8],
                        },
                    );
                    id
                };
                let mut ack = BytesMut::with_capacity(11);
                ack.put_u16(ENET_MAGIC);
                ack.put_u8(PKT_CONNECT_ACK);
                ack.put_u64(session_id.get());
                self.outbound_wire.push((from, ack.freeze()));
                Ok(Vec::new())
            }
            PKT_DATA_RELIABLE => self.handle_reliable_data(from, datagram, now_ms),
            PKT_DATA_UNRELIABLE_SEQ => self.handle_unreliable_data(from, datagram, now_ms),
            PKT_ACK_ONLY => {
                self.handle_ack(from, &datagram, now_ms)?;
                Ok(Vec::new())
            }
            PKT_DISCONNECT => {
                if datagram.len() != 3 {
                    return Err(ComfortError::validation("invalid disconnect length"));
                }
                self.disconnect_addr(&from);
                Ok(Vec::new())
            }
            _ => Err(ComfortError::validation("unknown ENet packet type")),
        }
    }

    fn handle_reliable_data(
        &mut self,
        from: SocketAddr,
        datagram: Bytes,
        now_ms: u64,
    ) -> ComfortResult<Vec<EnetMessage>> {
        // Header: [magic:2][type:1][ch:1][seq:4][ack_base:4][ack_mask:4] = 16 bytes
        if datagram.len() < 16 {
            return Err(ComfortError::validation("truncated reliable packet"));
        }
        let ch = datagram[3] as usize;
        if ch >= 8 {
            return Err(ComfortError::validation("channel out of range 0..8"));
        }
        let seq = u32::from_be_bytes([datagram[4], datagram[5], datagram[6], datagram[7]]);
        let ack_base = u32::from_be_bytes([datagram[8], datagram[9], datagram[10], datagram[11]]);
        let ack_mask = u32::from_be_bytes([datagram[12], datagram[13], datagram[14], datagram[15]]);

        let peer = self
            .peers_by_addr
            .get_mut(&from)
            .ok_or_else(|| ComfortError::unauthorized("unestablished UDP peer"))?;
        let session_id = peer.session_id;
        let cstate = &mut peer.channels[ch];
        Self::apply_ack_bitmask(cstate, ack_base, ack_mask);

        let mut delivered = Vec::new();
        let payload = datagram.slice(16..);
        if seq == cstate.next_expect_reliable_seq {
            peer.last_seen_ms = now_ms;
            delivered.push(EnetMessage {
                session_id,
                peer_addr: from,
                channel: datagram[3],
                mode: DeliveryMode::ReliableOrdered,
                payload,
            });
            cstate.next_expect_reliable_seq = cstate.next_expect_reliable_seq.wrapping_add(1);
            while let Some(buffered) = cstate.out_of_order.remove(&cstate.next_expect_reliable_seq)
            {
                delivered.push(EnetMessage {
                    session_id,
                    peer_addr: from,
                    channel: datagram[3],
                    mode: DeliveryMode::ReliableOrdered,
                    payload: buffered,
                });
                cstate.next_expect_reliable_seq = cstate.next_expect_reliable_seq.wrapping_add(1);
            }
        } else if seq.wrapping_sub(cstate.next_expect_reliable_seq) <= 32 {
            if let std::collections::btree_map::Entry::Vacant(slot) = cstate.out_of_order.entry(seq)
            {
                slot.insert(payload);
                peer.last_seen_ms = now_ms;
            }
        }

        let mask = Self::compute_recv_mask(cstate);
        peer.dirty_acks[ch] = Some((cstate.next_expect_reliable_seq, mask));
        Ok(delivered)
    }

    fn handle_unreliable_data(
        &mut self,
        from: SocketAddr,
        datagram: Bytes,
        now_ms: u64,
    ) -> ComfortResult<Vec<EnetMessage>> {
        // Header: [magic:2][type:1][ch:1][seq:4] = 8 bytes
        if datagram.len() < 8 {
            return Err(ComfortError::validation("truncated unreliable packet"));
        }
        let ch = datagram[3] as usize;
        if ch >= 8 {
            return Err(ComfortError::validation("channel out of range 0..8"));
        }
        let seq = u32::from_be_bytes([datagram[4], datagram[5], datagram[6], datagram[7]]);
        let peer = self
            .peers_by_addr
            .get_mut(&from)
            .ok_or_else(|| ComfortError::unauthorized("unestablished UDP peer"))?;
        let cstate = &mut peer.channels[ch];
        if let Some(previous) = cstate.highest_unreliable_seq {
            // Serial arithmetic keeps zero valid at wrap and rejects the ambiguous half range.
            let advance = seq.wrapping_sub(previous);
            if advance == 0 || advance >= 1 << 31 {
                return Ok(Vec::new());
            }
        }
        peer.last_seen_ms = now_ms;
        cstate.highest_unreliable_seq = Some(seq);
        Ok(vec![EnetMessage {
            session_id: peer.session_id,
            peer_addr: from,
            channel: datagram[3],
            mode: DeliveryMode::UnreliableSequenced,
            payload: datagram.slice(8..),
        }])
    }

    fn handle_ack(&mut self, from: SocketAddr, datagram: &[u8], now_ms: u64) -> ComfortResult<()> {
        if datagram.len() != 12 {
            return Err(ComfortError::validation("invalid ACK packet size"));
        }
        let ch = datagram[3] as usize;
        if ch >= 8 {
            return Err(ComfortError::validation("channel out of range 0..8"));
        }
        let ack_base = u32::from_be_bytes([datagram[4], datagram[5], datagram[6], datagram[7]]);
        let ack_mask = u32::from_be_bytes([datagram[8], datagram[9], datagram[10], datagram[11]]);
        let peer = self
            .peers_by_addr
            .get_mut(&from)
            .ok_or_else(|| ComfortError::unauthorized("unestablished UDP peer"))?;
        let channel = &mut peer.channels[ch];
        let before = channel.unacked.len();
        Self::apply_ack_bitmask(channel, ack_base, ack_mask);
        if channel.unacked.len() < before {
            peer.last_seen_ms = now_ms;
        }
        Ok(())
    }

    fn apply_ack_bitmask(cstate: &mut ChannelState, ack_base: u32, ack_mask: u32) {
        // Everything strictly below ack_base is cumulatively acknowledged.
        if cstate.next_send_reliable_seq.wrapping_sub(ack_base) >= 1 << 31 {
            return;
        }
        cstate
            .unacked
            .retain(|&seq, _| seq.wrapping_sub(ack_base) < 1 << 31);
        for bit in 0..32u32 {
            if (ack_mask & (1u32 << bit)) != 0 {
                let acked_seq = ack_base.wrapping_add(bit + 1);
                cstate.unacked.remove(&acked_seq);
            }
        }
    }

    fn compute_recv_mask(cstate: &ChannelState) -> u32 {
        let base = cstate.next_expect_reliable_seq;
        let mut mask = 0u32;
        for bit in 0..32u32 {
            if cstate
                .out_of_order
                .contains_key(&base.wrapping_add(bit + 1))
            {
                mask |= 1u32 << bit;
            }
        }
        mask
    }

    /// Queues a message to an established session on `channel` (`0..8`).
    pub fn send(
        &mut self,
        session_id: SessionId,
        channel: u8,
        mode: DeliveryMode,
        payload: Bytes,
        now_ms: u64,
    ) -> ComfortResult<()> {
        let ch = channel as usize;
        if ch >= 8 {
            return Err(ComfortError::validation("ENet channel must be 0..8"));
        }
        if payload.len() + 16 > self.cfg.mtu {
            return Err(ComfortError::limit_exceeded("payload exceeds ENet MTU"));
        }
        if self.outbound_wire.len() >= self.outbound_limit {
            return Err(ComfortError::overloaded(
                "ENet outbound datagram queue full",
            ));
        }
        let addr = *self
            .addr_by_session
            .get(&session_id)
            .ok_or_else(|| ComfortError::not_found("ENet session not found"))?;
        let peer = self
            .peers_by_addr
            .get_mut(&addr)
            .ok_or_else(|| ComfortError::not_found("ENet peer missing"))?;
        let cstate = &mut peer.channels[ch];

        match mode {
            DeliveryMode::ReliableOrdered => {
                if cstate.unacked.len() >= self.cfg.max_unacked_per_channel {
                    return Err(ComfortError::limit_exceeded(
                        "ENet reliable send window full (backpressure)",
                    ));
                }
                let seq = cstate.next_send_reliable_seq;
                cstate.next_send_reliable_seq = cstate.next_send_reliable_seq.wrapping_add(1);
                let recv_mask = Self::compute_recv_mask(cstate);

                let mut pkt = BytesMut::with_capacity(16 + payload.len());
                pkt.put_u16(ENET_MAGIC);
                pkt.put_u8(PKT_DATA_RELIABLE);
                pkt.put_u8(channel);
                pkt.put_u32(seq);
                pkt.put_u32(cstate.next_expect_reliable_seq);
                pkt.put_u32(recv_mask);
                pkt.extend_from_slice(&payload);
                let frozen = pkt.freeze();

                cstate.unacked.insert(
                    seq,
                    UnackedEntry {
                        packet_bytes: frozen.clone(),
                        last_sent_ms: now_ms,
                        attempts: 1,
                    },
                );
                self.outbound_wire.push((addr, frozen));
            }
            DeliveryMode::UnreliableSequenced => {
                cstate.sent_unreliable_seq = cstate.sent_unreliable_seq.wrapping_add(1);
                let seq = cstate.sent_unreliable_seq;
                let mut pkt = BytesMut::with_capacity(8 + payload.len());
                pkt.put_u16(ENET_MAGIC);
                pkt.put_u8(PKT_DATA_UNRELIABLE_SEQ);
                pkt.put_u8(channel);
                pkt.put_u32(seq);
                pkt.extend_from_slice(&payload);
                self.outbound_wire.push((addr, pkt.freeze()));
            }
        }
        Ok(())
    }

    /// Flushes standalone ACKs, triggers RTO retransmissions, and disconnects dead/idle peers.
    pub fn tick_maintenance(&mut self, now_ms: u64) -> Vec<SessionId> {
        let mut dead_addrs = Vec::new();

        for (&addr, peer) in &mut self.peers_by_addr {
            if now_ms.saturating_sub(peer.last_seen_ms) > self.cfg.idle_timeout_ms {
                dead_addrs.push(addr);
                continue;
            }
            for (ch, pending) in peer.dirty_acks.iter_mut().enumerate() {
                if self.outbound_wire.len() >= self.outbound_limit {
                    break;
                }
                let Some((ack_base, ack_mask)) = pending.take() else {
                    continue;
                };
                let mut ack = BytesMut::with_capacity(12);
                ack.put_u16(ENET_MAGIC);
                ack.put_u8(PKT_ACK_ONLY);
                ack.put_u8(ch as u8);
                ack.put_u32(ack_base);
                ack.put_u32(ack_mask);
                self.outbound_wire.push((addr, ack.freeze()));
            }

            let mut peer_failed = false;
            for cstate in &mut peer.channels {
                for entry in cstate.unacked.values_mut() {
                    let backoff_shift = u32::from(entry.attempts.saturating_sub(1).min(4));
                    let effective_rto_ms = self
                        .cfg
                        .rto_ms
                        .saturating_mul(1u64 << backoff_shift)
                        .min(self.cfg.idle_timeout_ms.max(self.cfg.rto_ms));
                    if now_ms.saturating_sub(entry.last_sent_ms) >= effective_rto_ms {
                        if entry.attempts >= self.cfg.max_retries {
                            peer_failed = true;
                            break;
                        }
                        if self.outbound_wire.len() >= self.outbound_limit {
                            break;
                        }
                        entry.attempts += 1;
                        entry.last_sent_ms = now_ms;
                        self.retransmits_total += 1;
                        self.outbound_wire
                            .push((peer.peer_addr, entry.packet_bytes.clone()));
                    }
                }
                if peer_failed {
                    break;
                }
            }
            if peer_failed {
                dead_addrs.push(addr);
            }
        }

        let mut disconnected = Vec::new();
        for addr in dead_addrs {
            if let Some(id) = self.disconnect_addr(&addr) {
                disconnected.push(id);
            }
        }
        disconnected
    }

    /// Drains all wire UDP datagrams ready to transmit onto a socket.
    pub fn drain_outbound_datagrams(&mut self) -> Vec<(SocketAddr, Bytes)> {
        self.queued_challenges = 0;
        std::mem::take(&mut self.outbound_wire)
    }

    /// Drains wire UDP datagrams in round-robin peer order (`quantum_per_peer` datagrams per peer
    /// per pass) so one noisy peer's burst or retransmissions cannot head-of-line-delay others.
    pub fn drain_fair_outbound_datagrams(
        &mut self,
        quantum_per_peer: usize,
    ) -> Vec<(SocketAddr, Bytes)> {
        self.queued_challenges = 0;
        let raw = std::mem::take(&mut self.outbound_wire);
        if raw.len() <= 1 {
            return raw;
        }
        let quantum = quantum_per_peer.max(1);
        let mut buckets: HashMap<SocketAddr, VecDeque<Bytes>> = HashMap::new();
        let mut ring: VecDeque<SocketAddr> = VecDeque::new();
        for (addr, pkt) in raw {
            let entry = buckets.entry(addr).or_insert_with(|| {
                ring.push_back(addr);
                VecDeque::new()
            });
            entry.push_back(pkt);
        }
        let mut out = Vec::new();
        while let Some(addr) = ring.pop_front() {
            if let Some(q) = buckets.get_mut(&addr) {
                for _ in 0..quantum {
                    if let Some(pkt) = q.pop_front() {
                        out.push((addr, pkt));
                    } else {
                        break;
                    }
                }
                if !q.is_empty() {
                    ring.push_back(addr);
                }
            }
        }
        out
    }

    /// Disconnects a peer by socket address.
    pub fn disconnect_addr(&mut self, addr: &SocketAddr) -> Option<SessionId> {
        let peer = self.peers_by_addr.remove(addr)?;
        self.addr_by_session.remove(&peer.session_id);
        if self.outbound_wire.len() < self.outbound_limit {
            let mut bye = BytesMut::with_capacity(3);
            bye.put_u16(ENET_MAGIC);
            bye.put_u8(PKT_DISCONNECT);
            self.outbound_wire.push((*addr, bye.freeze()));
        }
        Some(peer.session_id)
    }

    /// Active established peer count.
    pub fn active_peers(&self) -> usize {
        self.peers_by_addr.len()
    }

    /// Count of challenges denied by the endpoint rate, excluding queue saturation.
    pub fn challenge_rate_drops(&self) -> u64 {
        self.challenge_rate_drops
    }

    /// Count of unpadded hello amplification attempts dropped silently.
    pub fn amplification_blocked(&self) -> u64 {
        self.amplification_blocked
    }

    /// Count of forged or expired handshake cookies rejected.
    pub fn invalid_cookies(&self) -> u64 {
        self.invalid_cookies
    }

    /// Total RTO packet retransmissions executed.
    pub fn retransmits_total(&self) -> u64 {
        self.retransmits_total
    }

    fn compute_cookie(&self, addr: SocketAddr, nonce: u64, issued_sec: u64) -> [u8; 32] {
        let mut mac =
            HmacSha256::new_from_slice(&self.cookie_secret).expect("HMAC accepts 32-byte key");
        mac.update(&addr.to_string().into_bytes());
        mac.update(&nonce.to_be_bytes());
        mac.update(&issued_sec.to_be_bytes());
        let bytes = mac.finalize().into_bytes();
        let mut out = [0u8; 32];
        out.copy_from_slice(&bytes);
        out
    }
}

#[cfg(test)]
mod tests {
    use comfort_testkit::SimulatedNetwork;

    use super::*;

    #[test]
    fn independent_sequences_reject_replay_at_zero_and_wrap() {
        let mut endpoint = EnetEndpoint::with_secret(EnetConfig::default(), [1; 32]);
        let peer = ([127, 0, 0, 1], 9001).into();
        let id = SessionId::new(7).unwrap();
        endpoint.try_register_connected_peer(peer, id, 0).unwrap();
        endpoint
            .send(id, 0, DeliveryMode::UnreliableSequenced, Bytes::new(), 0)
            .unwrap();
        for (seq, count) in [(u32::MAX, 1), (0, 1), (0, 0), (u32::MAX, 0), (1, 1)] {
            let mut packet = BytesMut::new();
            packet.put_u16(ENET_MAGIC);
            packet.put_u8(PKT_DATA_UNRELIABLE_SEQ);
            packet.put_u8(0);
            packet.put_u32(seq);
            assert_eq!(
                endpoint
                    .handle_datagram(peer, packet.freeze(), 1)
                    .unwrap()
                    .len(),
                count
            );
        }
    }

    #[test]
    fn default_challenge_budget_is_temporal() {
        let mut endpoint = EnetEndpoint::with_secret(Default::default(), [7; 32]);
        let hello = EnetEndpoint::build_client_hello(1);
        let peer = "127.0.0.1:4000".parse().unwrap();
        let rate = comfort_core::ShieldConfig::default().pre_auth_global_rps;
        for _ in 0..rate * 2 {
            endpoint.handle_datagram(peer, hello.clone(), 0).unwrap();
            assert_eq!(endpoint.drain_outbound_datagrams().len(), 1);
        }
        assert!(endpoint.handle_datagram(peer, hello.clone(), 0).is_err());
        assert_eq!(endpoint.challenge_rate_drops(), 1);
        assert_eq!(endpoint.active_peers(), 0);
        assert!(endpoint.handle_datagram(peer, hello, 1000).is_ok());
    }

    #[test]
    fn challenge_rate_survives_drains_address_changes_and_clock_rollback() {
        let mut server = EnetEndpoint::with_secret(EnetConfig::default(), [7; 32])
            .with_challenge_rate_limit(2, 2)
            .unwrap();
        let addr = "203.0.113.10:54321".parse().unwrap();
        let other = "203.0.113.11:54321".parse().unwrap();
        let hello = EnetEndpoint::build_client_hello(1);
        server.handle_datagram(addr, hello.clone(), 1000).unwrap();
        let challenge = server.drain_outbound_datagrams().remove(0).1;
        server.handle_datagram(addr, hello.clone(), 1000).unwrap();
        assert_eq!(server.drain_fair_outbound_datagrams(1).len(), 1);
        for t in [1000, 1250, 0, 1499] {
            let err = server.handle_datagram(other, hello.clone(), t).unwrap_err();
            assert_eq!(err.code(), "rate_limited");
            assert!(server.drain_outbound_datagrams().is_empty());
            assert_eq!(server.active_peers(), 0);
        }
        // An outstanding cookie can still complete while the bucket is empty.
        let confirm = EnetEndpoint::build_connect_confirm_from_challenge(&challenge).unwrap();
        server.handle_datagram(addr, confirm, 1499).unwrap();
        assert_eq!(server.active_peers(), 1);
        server.handle_datagram(other, hello.clone(), 1500).unwrap();
        assert!(server.handle_datagram(other, hello.clone(), 1500).is_err());
        // Even a saturated refill grants at most a burst.
        for _ in 0..2 {
            server
                .handle_datagram(other, hello.clone(), u64::MAX)
                .unwrap();
        }
        assert!(server.handle_datagram(other, hello, u64::MAX).is_err());
    }

    #[test]
    fn challenge_rate_rejects_zero_policy_and_only_charges_queued_replies() {
        let endpoint = || {
            EnetEndpoint::with_secret(
                EnetConfig {
                    max_peers: 1,
                    ..EnetConfig::default()
                },
                [7; 32],
            )
        };
        assert!(endpoint().with_challenge_rate_limit(0, 1).is_err());
        assert!(endpoint().with_challenge_rate_limit(1, 0).is_err());
        let mut server = endpoint().with_challenge_rate_limit(1, 17).unwrap();
        let addr = "203.0.113.10:54321".parse().unwrap();
        let hello = EnetEndpoint::build_client_hello(1);
        assert!(server.handle_datagram(addr, hello.slice(..8), 0).is_err());
        for _ in 0..16 {
            server.handle_datagram(addr, hello.clone(), 0).unwrap();
        }
        assert_eq!(
            server
                .handle_datagram(addr, hello.clone(), 0)
                .unwrap_err()
                .code(),
            "overloaded"
        );
        assert_eq!(server.drain_outbound_datagrams().len(), 16);
        server.handle_datagram(addr, hello.clone(), 0).unwrap();
        assert!(server.handle_datagram(addr, hello, 0).is_err());
    }

    #[test]
    fn challenge_queue_is_bounded_per_drain() {
        let mut server = EnetEndpoint::with_secret(
            EnetConfig {
                max_peers: 1,
                ..EnetConfig::default()
            },
            [7; 32],
        );
        let addr = "203.0.113.10:54321".parse().expect("addr");
        let hello = EnetEndpoint::build_client_hello(1);
        for fair in [false, true] {
            for _ in 0..16 {
                server
                    .handle_datagram(addr, hello.clone(), 1000)
                    .expect("hello");
            }
            assert!(server.handle_datagram(addr, hello.clone(), 1000).is_err());
            let replies = if fair {
                server.drain_fair_outbound_datagrams(1)
            } else {
                server.drain_outbound_datagrams()
            };
            assert_eq!(replies.len(), 16);
            assert!(replies.iter().all(|(_, reply)| reply.len() <= hello.len()));
            assert_eq!(server.active_peers(), 0);
        }
        server
            .handle_datagram(addr, hello, 1000)
            .expect("released slots");
    }

    #[test]
    fn blocks_amplification_and_spoofed_cookies_before_session_alloc() {
        let mut server = EnetEndpoint::with_secret(EnetConfig::default(), [7u8; 32]);
        let client_addr: SocketAddr = "203.0.113.10:54321".parse().expect("addr");
        let spoof_addr: SocketAddr = "198.51.100.99:11111".parse().expect("addr");

        // Tiny 8-byte spoofed packet must be rejected with ZERO outbound reply bytes!
        let tiny = Bytes::from_static(&[0x43, 0x45, PKT_CLIENT_HELLO, 1, 2, 3, 4, 5]);
        assert!(server.handle_datagram(spoof_addr, tiny, 1000).is_err());
        assert!(server.drain_outbound_datagrams().is_empty());
        assert_eq!(server.amplification_blocked(), 1);
        assert_eq!(server.active_peers(), 0);

        // Valid padded ClientHello receives challenge <= request size:
        let hello = EnetEndpoint::build_client_hello(0xABCD_1234);
        server
            .handle_datagram(client_addr, hello.clone(), 1000)
            .expect("hello");
        let mut replies = server.drain_outbound_datagrams();
        assert_eq!(replies.len(), 1);
        let (_, challenge) = replies.pop().expect("challenge");
        assert!(challenge.len() <= hello.len());
        assert_eq!(server.active_peers(), 0); // Still zero memory allocated for peer!

        // Replay cookie from a different IP fails HMAC check:
        let confirm =
            EnetEndpoint::build_connect_confirm_from_challenge(&challenge).expect("confirm");
        assert!(server
            .handle_datagram(spoof_addr, confirm.clone(), 1000)
            .is_err());
        assert_eq!(server.invalid_cookies(), 1);

        // Genuine client succeeds:
        server
            .handle_datagram(client_addr, confirm.clone(), 1000)
            .expect("confirm ok");
        assert_eq!(server.active_peers(), 1);
        server
            .handle_datagram(client_addr, confirm.clone(), 1001)
            .expect("retry ACK");
        server.disconnect_addr(&client_addr).unwrap();
        assert!(server.handle_datagram(client_addr, confirm, 1002).is_err());
        assert_eq!(server.active_peers(), 0);
    }

    #[test]
    fn preauth_challenges_reserve_capacity_for_established_peers() {
        let cfg = EnetConfig {
            max_peers: 1,
            ..EnetConfig::default()
        };
        let mut endpoint = EnetEndpoint::with_secret(cfg, [156; 32]);
        let from = "127.0.0.1:17091".parse().expect("address");
        let ipv6 = "[::1]:17091".parse().expect("IPv6 address");
        let session = SessionId::new(1).expect("session");
        endpoint
            .try_register_connected_peer(from, session, 1000)
            .expect("registered");
        assert!(endpoint
            .try_register_connected_peer(ipv6, SessionId::new(2).expect("session"), 1000)
            .is_err());

        let hello = EnetEndpoint::build_client_hello(42);
        for idx in 0..64 {
            let result = endpoint.handle_datagram(ipv6, hello.clone(), 1000);
            assert_eq!(result.is_ok(), idx < 16);
        }
        for _ in 0..48 {
            endpoint
                .send(
                    session,
                    0,
                    DeliveryMode::UnreliableSequenced,
                    Bytes::from_static(b"data"),
                    1000,
                )
                .expect("established capacity");
        }
        assert!(endpoint
            .send(
                session,
                0,
                DeliveryMode::UnreliableSequenced,
                Bytes::new(),
                1000
            )
            .is_err());
        assert_eq!(endpoint.drain_outbound_datagrams().len(), 64);
        endpoint
            .handle_datagram(ipv6, hello, 1000)
            .expect("pre-auth budget reset");
        assert!(!format!("{endpoint:?}").contains("cookie_secret"));
    }

    #[test]
    fn repeated_reliable_packets_coalesce_ack_state() {
        let mut receiver = EnetEndpoint::with_secret(EnetConfig::default(), [0; 32]);
        let mut sender = EnetEndpoint::with_secret(EnetConfig::default(), [1; 32]);
        let local = "[::1]:17091".parse().expect("local");
        let peer = "[::1]:17092".parse().expect("peer");
        let session = SessionId::new(1).expect("session");
        receiver
            .try_register_connected_peer(peer, session, 0)
            .expect("receiver");
        sender
            .try_register_connected_peer(local, session, 0)
            .expect("sender");
        sender
            .send(
                session,
                0,
                DeliveryMode::ReliableOrdered,
                Bytes::from_static(b"data"),
                0,
            )
            .expect("reliable data");
        let (_, packet) = sender
            .drain_outbound_datagrams()
            .pop()
            .expect("one datagram");
        for idx in 0..100 {
            let messages = receiver
                .handle_datagram(peer, packet.clone(), 1)
                .expect("valid packet");
            assert_eq!(messages.len(), usize::from(idx == 0));
        }
        assert!(receiver.tick_maintenance(2).is_empty());
        let acknowledgements = receiver.drain_outbound_datagrams();
        assert_eq!(acknowledgements.len(), 1);
        assert_eq!(acknowledgements[0].1[2], PKT_ACK_ONLY);
    }

    #[test]
    fn reliable_ordered_recovers_from_30_percent_packet_loss() {
        let mut server = EnetEndpoint::with_secret(EnetConfig::default(), [9u8; 32]);
        let mut client = EnetEndpoint::with_secret(EnetConfig::default(), [3u8; 32]);
        let s_addr: SocketAddr = "127.0.0.1:17091".parse().expect("s");
        let c_addr: SocketAddr = "127.0.0.1:50001".parse().expect("c");

        // Handshake
        let hello = EnetEndpoint::build_client_hello(99);
        server.handle_datagram(c_addr, hello, 0).expect("hello");
        let (_, challenge) = server.drain_outbound_datagrams().remove(0);
        let confirm = EnetEndpoint::build_connect_confirm_from_challenge(&challenge).expect("cf");
        server.handle_datagram(c_addr, confirm, 5).expect("confirm");
        let (_, ack_pkt) = server.drain_outbound_datagrams().remove(0);
        let sess_id = EnetEndpoint::parse_connect_ack(&ack_pkt).expect("ack");
        client.register_connected_peer(s_addr, sess_id, 10);

        // Send 20 reliable messages over a lossy (30% loss, 20ms jitter) simulated network!
        let mut net = SimulatedNetwork::new(0xBEEF, 15, 20, 300_000, 1200, 512);
        for i in 0..20u32 {
            client
                .send(
                    sess_id,
                    0,
                    DeliveryMode::ReliableOrdered,
                    Bytes::from(format!("msg-{i}")),
                    10,
                )
                .expect("send");
        }

        let mut received = Vec::new();
        for now_ms in (10..4000).step_by(10) {
            client.tick_maintenance(now_ms);
            server.tick_maintenance(now_ms);

            for (to, pkt) in client.drain_outbound_datagrams() {
                let _ = net.send(now_ms, c_addr, to, pkt);
            }
            for (to, pkt) in server.drain_outbound_datagrams() {
                let _ = net.send(now_ms, s_addr, to, pkt);
            }
            for wire in net.poll_ready(now_ms) {
                if wire.to == s_addr {
                    let msgs = server
                        .handle_datagram(wire.from, wire.payload, now_ms)
                        .expect("srv handle");
                    for m in msgs {
                        received.push(String::from_utf8(m.payload.to_vec()).expect("utf8"));
                    }
                } else {
                    let _ = client.handle_datagram(wire.from, wire.payload, now_ms);
                }
            }
            if received.len() == 20 {
                break;
            }
        }

        let expected: Vec<String> = (0..20).map(|i| format!("msg-{i}")).collect();
        assert_eq!(received, expected);
        assert!(server.retransmits_total() + client.retransmits_total() > 0);
    }
}
