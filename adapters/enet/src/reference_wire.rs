//! Standard ENet 1.3 wire protocol interoperability endpoint (`#![forbid(unsafe_code)]`).
//!
//! `comfort-adapter-enet` distinguishes two explicit UDP wire protocols:
//! 1. [`crate::EnetEndpoint`]: Comfort's cookie-authenticated reliable/sequenced UDP wire protocol
//!    (`ENET_MAGIC = 0x4345`), hardened against spoofed IP amplification prior to peer state allocation.
//! 2. [`Enet13Host`] (this module): Standard reference ENet 1.3 (`libenet 1.3.x`) wire protocol
//!    supporting `CONNECT`, `VERIFY_CONNECT`, `ACKNOWLEDGE`, `PING`, `SEND_RELIABLE`,
//!    `SEND_UNRELIABLE`, and `DISCONNECT` for direct binary interoperability with C `libenet` peers.
//!
//! Security note: Standard ENet 1.3's `CONNECT` -> `VERIFY_CONNECT` handshake allocates a peer
//! slot before receiving the third-leg `ACKNOWLEDGE` and carries no cryptographic cookie. Pair
//! [`Enet13Host`] with `comfort_security::shield::ShieldEngine` pre-auth IP/subnet rate limits
//! when exposed to untrusted networks.

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;

use bytes::{BufMut, Bytes, BytesMut};
use comfort_core::{ComfortError, ComfortResult};

const ENET13_MINIMUM_MTU: u32 = 576;
const ENET13_MAXIMUM_MTU: u32 = 4096;
const ENET13_MINIMUM_WINDOW_SIZE: u32 = 4096;
const ENET13_MAXIMUM_WINDOW_SIZE: u32 = 65536;
const ENET13_MINIMUM_CHANNEL_COUNT: u32 = 1;
const ENET13_MAXIMUM_CHANNEL_COUNT: u32 = 255;
const ENET13_MAX_PEER_ID: u16 = 0x0FFF;

const CMD_ACKNOWLEDGE: u8 = 1;
const CMD_CONNECT: u8 = 2;
const CMD_VERIFY_CONNECT: u8 = 3;
const CMD_DISCONNECT: u8 = 4;
const CMD_PING: u8 = 5;
const CMD_SEND_RELIABLE: u8 = 6;
const CMD_SEND_UNRELIABLE: u8 = 7;
const CMD_BANDWIDTH_LIMIT: u8 = 10;
const CMD_THROTTLE_CONFIGURE: u8 = 11;
const CMD_MASK: u8 = 0x0F;

const CMD_FLAG_ACKNOWLEDGE: u8 = 1 << 7;
const HEADER_FLAG_COMPRESSED: u16 = 1 << 14;
const HEADER_FLAG_SENT_TIME: u16 = 1 << 15;
const HEADER_SESSION_MASK: u16 = 3 << 12;
const HEADER_SESSION_SHIFT: u16 = 12;

/// Lifecycle state of an ENet 1.3 wire peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enet13PeerState {
    /// Sent `VERIFY_CONNECT`, waiting for client's `ACKNOWLEDGE`.
    VerifyingConnect,
    /// Three-way ENet 1.3 handshake completed.
    Connected,
}

/// Event emitted by [`Enet13Host::handle_datagram`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Enet13Event {
    /// Peer completed the 3-way ENet 1.3 `CONNECT` -> `VERIFY_CONNECT` -> `ACKNOWLEDGE` handshake.
    Connected {
        /// Local peer slot ID (`0..max_peers`).
        peer_id: u16,
        /// Remote socket address.
        addr: SocketAddr,
        /// Application `data` word passed in `enet_host_connect`.
        connect_data: u32,
    },
    /// Reliable or unreliable packet received from an established ENet 1.3 peer.
    Received {
        /// Local peer slot ID.
        peer_id: u16,
        /// Remote socket address.
        addr: SocketAddr,
        /// ENet channel (`0..channel_count`).
        channel: u8,
        /// `true` if delivered via `ENET_PROTOCOL_COMMAND_SEND_RELIABLE`.
        reliable: bool,
        /// Packet payload bytes.
        payload: Bytes,
    },
    /// Peer disconnected cleanly (`ENET_PROTOCOL_COMMAND_DISCONNECT`).
    Disconnected {
        /// Local peer slot ID.
        peer_id: u16,
        /// Remote socket address.
        addr: SocketAddr,
        /// Application disconnect word.
        data: u32,
    },
}

#[derive(Debug, Default)]
struct Enet13Channel {
    outgoing_reliable_seq: u16,
    outgoing_unreliable_seq: u16,
    incoming_reliable_seq: u16,
    incoming_unreliable_seq: u16,
    out_of_order: BTreeMap<u16, Bytes>,
}

#[derive(Debug)]
struct Enet13Peer {
    local_peer_id: u16,
    outgoing_peer_id: u16,
    incoming_session_id: u8,
    outgoing_session_id: u8,
    addr: SocketAddr,
    state: Enet13PeerState,
    connect_id: u32,
    connect_data: u32,
    verify_reliable_seq: u16,
    outgoing_reliable_seq_0xff: u16,
    channel_count: u8,
    mtu: u32,
    channels: Vec<Enet13Channel>,
    last_seen_ms: u64,
}

impl Enet13Peer {
    fn encode_header_peer_id(&self) -> u16 {
        (self.outgoing_peer_id & ENET13_MAX_PEER_ID)
            | (u16::from(self.outgoing_session_id & 3) << HEADER_SESSION_SHIFT)
            | HEADER_FLAG_SENT_TIME
    }
}

/// Pure-Rust standard ENet 1.3 (`libenet 1.3.x`) wire host.
#[derive(Debug)]
pub struct Enet13Host {
    max_peers: u16,
    max_channels: u8,
    mtu: u32,
    peers: HashMap<u16, Enet13Peer>,
    by_addr: HashMap<SocketAddr, u16>,
    outbound: Vec<(SocketAddr, Bytes)>,
    outbound_limit: usize,
}

impl Enet13Host {
    /// Creates a standard ENet 1.3 host accepting up to `max_peers` (`<= 4095`) and `max_channels`.
    pub fn new(max_peers: u16, max_channels: u8, mtu: u32) -> ComfortResult<Self> {
        if max_peers == 0 || max_peers > ENET13_MAX_PEER_ID {
            return Err(ComfortError::config("ENet 1.3 max_peers must be 1..=4095"));
        }
        if max_channels == 0 {
            return Err(ComfortError::config("ENet 1.3 max_channels must be >= 1"));
        }
        let mtu = mtu.clamp(ENET13_MINIMUM_MTU, ENET13_MAXIMUM_MTU);
        let outbound_limit = usize::from(max_peers).saturating_mul(8).clamp(64, 8192);
        Ok(Self {
            max_peers,
            max_channels,
            mtu,
            peers: HashMap::new(),
            by_addr: HashMap::new(),
            outbound: Vec::new(),
            outbound_limit,
        })
    }

    /// Number of currently connected ENet 1.3 peers.
    pub fn connected_peers(&self) -> usize {
        self.peers
            .values()
            .filter(|p| p.state == Enet13PeerState::Connected)
            .count()
    }

    /// Drains queued wire datagrams ready for `UdpSocket::send_to`.
    pub fn drain_outbound(&mut self) -> Vec<(SocketAddr, Bytes)> {
        std::mem::take(&mut self.outbound)
    }

    fn allocate_peer_slot(&self) -> Option<u16> {
        (0..self.max_peers).find(|id| !self.peers.contains_key(id))
    }

    fn queue_datagram(&mut self, addr: SocketAddr, bytes: Bytes) -> ComfortResult<()> {
        if self.outbound.len() >= self.outbound_limit {
            return Err(ComfortError::overloaded("ENet 1.3 outbound queue full"));
        }
        self.outbound.push((addr, bytes));
        Ok(())
    }

    /// Processes a single inbound ENet 1.3 UDP datagram and returns emitted protocol events.
    pub fn handle_datagram(
        &mut self,
        from: SocketAddr,
        datagram: Bytes,
        now_ms: u64,
    ) -> ComfortResult<Vec<Enet13Event>> {
        if datagram.len() < 4 || datagram.len() > self.mtu as usize {
            return Err(ComfortError::validation("ENet 1.3 datagram outside MTU"));
        }
        let raw_peer_header = u16::from_be_bytes([datagram[0], datagram[1]]);
        if (raw_peer_header & HEADER_FLAG_COMPRESSED) != 0 {
            return Err(ComfortError::validation(
                "range-coder compressed ENet 1.3 packets not enabled",
            ));
        }
        let has_sent_time = (raw_peer_header & HEADER_FLAG_SENT_TIME) != 0;
        let peer_id = raw_peer_header & ENET13_MAX_PEER_ID;
        let session_id = ((raw_peer_header & HEADER_SESSION_MASK) >> HEADER_SESSION_SHIFT) as u8;
        let (sent_time, mut cursor) = if has_sent_time {
            if datagram.len() < 8 {
                return Err(ComfortError::validation(
                    "truncated ENet 1.3 sentTime header",
                ));
            }
            (u16::from_be_bytes([datagram[2], datagram[3]]), 4usize)
        } else {
            (0u16, 2usize)
        };

        if peer_id != ENET13_MAX_PEER_ID {
            let peer = self
                .peers
                .get(&peer_id)
                .filter(|peer| peer.addr == from && peer.incoming_session_id == session_id)
                .ok_or_else(|| ComfortError::unauthorized("unknown ENet 1.3 session"))?;
            if peer.state == Enet13PeerState::VerifyingConnect
                && datagram[cursor] & CMD_MASK != CMD_ACKNOWLEDGE
            {
                return Err(ComfortError::unauthorized("ENet verification pending"));
            }
        }
        let mut events = Vec::new();
        let mut acks_to_send: Vec<(u8, u16, u16)> = Vec::new();
        let mut commands_seen = 0usize;

        while cursor < datagram.len() {
            commands_seen += 1;
            if commands_seen > 32 {
                return Err(ComfortError::limit_exceeded(
                    "ENet 1.3 packet exceeds 32 commands",
                ));
            }
            if cursor + 4 > datagram.len() {
                return Err(ComfortError::validation(
                    "truncated ENet 1.3 command header",
                ));
            }
            let cmd_byte = datagram[cursor];
            let channel_id = datagram[cursor + 1];
            let reliable_seq = u16::from_be_bytes([datagram[cursor + 2], datagram[cursor + 3]]);
            let cmd = cmd_byte & CMD_MASK;
            let must_ack = (cmd_byte & CMD_FLAG_ACKNOWLEDGE) != 0;
            cursor += 4;

            match cmd {
                CMD_CONNECT => {
                    // Remaining ENetProtocolConnect fields after 4-byte command header = 44 bytes (total 48):
                    if peer_id != ENET13_MAX_PEER_ID
                        || !has_sent_time
                        || channel_id != 0xff
                        || commands_seen != 1
                        || cursor + 44 != datagram.len()
                    {
                        return Err(ComfortError::validation("malformed ENet 1.3 CONNECT"));
                    }
                    let outgoing_peer_id =
                        u16::from_be_bytes([datagram[cursor], datagram[cursor + 1]]);
                    let req_in_sess = datagram[cursor + 2];
                    let req_out_sess = datagram[cursor + 3];
                    let req_mtu = u32::from_be_bytes([
                        datagram[cursor + 4],
                        datagram[cursor + 5],
                        datagram[cursor + 6],
                        datagram[cursor + 7],
                    ]);
                    let req_window = u32::from_be_bytes([
                        datagram[cursor + 8],
                        datagram[cursor + 9],
                        datagram[cursor + 10],
                        datagram[cursor + 11],
                    ]);
                    let req_channels = u32::from_be_bytes([
                        datagram[cursor + 12],
                        datagram[cursor + 13],
                        datagram[cursor + 14],
                        datagram[cursor + 15],
                    ]);
                    let in_bw = u32::from_be_bytes([
                        datagram[cursor + 16],
                        datagram[cursor + 17],
                        datagram[cursor + 18],
                        datagram[cursor + 19],
                    ]);
                    let out_bw = u32::from_be_bytes([
                        datagram[cursor + 20],
                        datagram[cursor + 21],
                        datagram[cursor + 22],
                        datagram[cursor + 23],
                    ]);
                    let throttle_interval = u32::from_be_bytes([
                        datagram[cursor + 24],
                        datagram[cursor + 25],
                        datagram[cursor + 26],
                        datagram[cursor + 27],
                    ]);
                    let throttle_accel = u32::from_be_bytes([
                        datagram[cursor + 28],
                        datagram[cursor + 29],
                        datagram[cursor + 30],
                        datagram[cursor + 31],
                    ]);
                    let throttle_decel = u32::from_be_bytes([
                        datagram[cursor + 32],
                        datagram[cursor + 33],
                        datagram[cursor + 34],
                        datagram[cursor + 35],
                    ]);
                    let connect_id = u32::from_be_bytes([
                        datagram[cursor + 36],
                        datagram[cursor + 37],
                        datagram[cursor + 38],
                        datagram[cursor + 39],
                    ]);
                    let connect_data = u32::from_be_bytes([
                        datagram[cursor + 40],
                        datagram[cursor + 41],
                        datagram[cursor + 42],
                        datagram[cursor + 43],
                    ]);
                    cursor += 44;

                    if !(ENET13_MINIMUM_CHANNEL_COUNT..=ENET13_MAXIMUM_CHANNEL_COUNT)
                        .contains(&req_channels)
                        || outgoing_peer_id >= ENET13_MAX_PEER_ID
                    {
                        return Err(ComfortError::validation(
                            "invalid ENet 1.3 CONNECT parameters",
                        ));
                    }

                    if self.outbound.len() >= self.outbound_limit {
                        return Err(ComfortError::overloaded("ENet 1.3 outbound queue full"));
                    }
                    let local_id = if let Some(&existing_id) = self.by_addr.get(&from) {
                        if let Some(existing) = self.peers.get(&existing_id) {
                            if existing.state == Enet13PeerState::Connected {
                                return Err(ComfortError::conflict("ENet peer already connected"));
                            }
                            if existing.connect_id == connect_id {
                                existing_id
                            } else {
                                self.peers.remove(&existing_id);
                                self.by_addr.remove(&from);
                                self.allocate_peer_slot().ok_or_else(|| {
                                    ComfortError::overloaded("ENet 1.3 peer slots full")
                                })?
                            }
                        } else {
                            self.allocate_peer_slot().ok_or_else(|| {
                                ComfortError::overloaded("ENet 1.3 peer slots full")
                            })?
                        }
                    } else {
                        self.allocate_peer_slot()
                            .ok_or_else(|| ComfortError::overloaded("ENet 1.3 peer slots full"))?
                    };

                    // Exact libenet 1.3 session ID negotiation (`protocol.c: enet_protocol_handle_connect`):
                    let mut incoming_session_id = if req_out_sess == 0xFF {
                        0u8
                    } else {
                        req_out_sess
                    };
                    incoming_session_id = (incoming_session_id.wrapping_add(1)) & 3;

                    let mut outgoing_session_id = if req_in_sess == 0xFF {
                        incoming_session_id
                    } else {
                        req_in_sess
                    };
                    outgoing_session_id = (outgoing_session_id.wrapping_add(1)) & 3;

                    let negotiated_channels = (req_channels as u8).clamp(1, self.max_channels);
                    let negotiated_mtu = req_mtu.clamp(ENET13_MINIMUM_MTU, self.mtu);
                    let negotiated_window =
                        req_window.clamp(ENET13_MINIMUM_WINDOW_SIZE, ENET13_MAXIMUM_WINDOW_SIZE);

                    let verify_seq = 1u16;
                    let peer = Enet13Peer {
                        local_peer_id: local_id,
                        outgoing_peer_id,
                        incoming_session_id,
                        outgoing_session_id,
                        addr: from,
                        state: Enet13PeerState::VerifyingConnect,
                        connect_id,
                        connect_data,
                        verify_reliable_seq: verify_seq,
                        outgoing_reliable_seq_0xff: verify_seq,
                        channel_count: negotiated_channels,
                        mtu: negotiated_mtu,
                        channels: (0..negotiated_channels)
                            .map(|_| Enet13Channel::default())
                            .collect(),
                        last_seen_ms: now_ms,
                    };

                    // VERIFY_CONNECT acknowledges CONNECT itself. A separate
                    // ACK would make the unauthenticated reply larger than CONNECT.
                    let now_time16 = (now_ms & 0xFFFF) as u16;
                    let mut out = BytesMut::with_capacity(48);
                    out.put_u16(peer.encode_header_peer_id());
                    out.put_u16(now_time16);
                    out.put_u8(CMD_VERIFY_CONNECT | CMD_FLAG_ACKNOWLEDGE);
                    out.put_u8(0xFF);
                    out.put_u16(verify_seq);
                    out.put_u16(local_id);
                    out.put_u8(outgoing_session_id);
                    out.put_u8(incoming_session_id);
                    out.put_u32(negotiated_mtu);
                    out.put_u32(negotiated_window);
                    out.put_u32(u32::from(negotiated_channels));
                    out.put_u32(in_bw);
                    out.put_u32(out_bw);
                    out.put_u32(throttle_interval.max(1));
                    out.put_u32(throttle_accel);
                    out.put_u32(throttle_decel);
                    out.put_u32(connect_id);

                    self.by_addr.insert(from, local_id);
                    self.peers.insert(local_id, peer);
                    self.queue_datagram(from, out.freeze())?;
                }
                CMD_ACKNOWLEDGE => {
                    if cursor + 4 > datagram.len() {
                        return Err(ComfortError::validation("truncated ENet 1.3 ACKNOWLEDGE"));
                    }
                    let recv_seq = u16::from_be_bytes([datagram[cursor], datagram[cursor + 1]]);
                    let _recv_sent_time =
                        u16::from_be_bytes([datagram[cursor + 2], datagram[cursor + 3]]);
                    cursor += 4;

                    let peer = self
                        .peers
                        .get_mut(&peer_id)
                        .filter(|p| p.addr == from && p.incoming_session_id == session_id)
                        .ok_or_else(|| ComfortError::unauthorized("unknown ENet 1.3 peer ACK"))?;
                    if peer.state == Enet13PeerState::VerifyingConnect {
                        if channel_id != 0xff || recv_seq != peer.verify_reliable_seq {
                            return Err(ComfortError::unauthorized(
                                "invalid ENet verification ACK",
                            ));
                        }
                        peer.last_seen_ms = now_ms;
                        peer.state = Enet13PeerState::Connected;
                        events.push(Enet13Event::Connected {
                            peer_id: peer.local_peer_id,
                            addr: from,
                            connect_data: peer.connect_data,
                        });
                    }
                }
                CMD_PING => {
                    let peer = self
                        .peers
                        .get_mut(&peer_id)
                        .filter(|p| p.addr == from && p.incoming_session_id == session_id)
                        .ok_or_else(|| ComfortError::unauthorized("unknown ENet 1.3 peer PING"))?;
                    peer.last_seen_ms = now_ms;
                    if must_ack {
                        acks_to_send.push((channel_id, reliable_seq, sent_time));
                    }
                }
                CMD_SEND_RELIABLE => {
                    if cursor + 2 > datagram.len() {
                        return Err(ComfortError::validation("truncated ENet 1.3 SEND_RELIABLE"));
                    }
                    let data_len =
                        u16::from_be_bytes([datagram[cursor], datagram[cursor + 1]]) as usize;
                    cursor += 2;
                    if cursor + data_len > datagram.len() {
                        return Err(ComfortError::validation(
                            "ENet 1.3 SEND_RELIABLE payload exceeds datagram",
                        ));
                    }
                    let payload = datagram.slice(cursor..cursor + data_len);
                    cursor += data_len;

                    let peer = self
                        .peers
                        .get_mut(&peer_id)
                        .filter(|p| {
                            p.addr == from
                                && p.incoming_session_id == session_id
                                && p.state == Enet13PeerState::Connected
                        })
                        .ok_or_else(|| ComfortError::unauthorized("unconnected ENet 1.3 peer"))?;
                    if channel_id >= peer.channel_count {
                        return Err(ComfortError::validation("ENet 1.3 channel out of bounds"));
                    }
                    peer.last_seen_ms = now_ms;
                    let ch = &mut peer.channels[channel_id as usize];
                    let expected = ch.incoming_reliable_seq.wrapping_add(1);
                    if reliable_seq == expected {
                        ch.incoming_reliable_seq = expected;
                        events.push(Enet13Event::Received {
                            peer_id: peer.local_peer_id,
                            addr: from,
                            channel: channel_id,
                            reliable: true,
                            payload,
                        });
                        while let Some(buffered) = ch
                            .out_of_order
                            .remove(&ch.incoming_reliable_seq.wrapping_add(1))
                        {
                            ch.incoming_reliable_seq = ch.incoming_reliable_seq.wrapping_add(1);
                            events.push(Enet13Event::Received {
                                peer_id: peer.local_peer_id,
                                addr: from,
                                channel: channel_id,
                                reliable: true,
                                payload: buffered,
                            });
                        }
                    } else if reliable_seq.wrapping_sub(expected) < 32 && ch.out_of_order.len() < 32
                    {
                        ch.out_of_order.entry(reliable_seq).or_insert(payload);
                    }
                    if must_ack {
                        acks_to_send.push((channel_id, reliable_seq, sent_time));
                    }
                }
                CMD_SEND_UNRELIABLE => {
                    if cursor + 4 > datagram.len() {
                        return Err(ComfortError::validation(
                            "truncated ENet 1.3 SEND_UNRELIABLE",
                        ));
                    }
                    let unreli_seq = u16::from_be_bytes([datagram[cursor], datagram[cursor + 1]]);
                    let data_len =
                        u16::from_be_bytes([datagram[cursor + 2], datagram[cursor + 3]]) as usize;
                    cursor += 4;
                    if cursor + data_len > datagram.len() {
                        return Err(ComfortError::validation(
                            "ENet 1.3 SEND_UNRELIABLE payload exceeds datagram",
                        ));
                    }
                    let payload = datagram.slice(cursor..cursor + data_len);
                    cursor += data_len;

                    let peer = self
                        .peers
                        .get_mut(&peer_id)
                        .filter(|p| {
                            p.addr == from
                                && p.incoming_session_id == session_id
                                && p.state == Enet13PeerState::Connected
                        })
                        .ok_or_else(|| ComfortError::unauthorized("unconnected ENet 1.3 peer"))?;
                    if channel_id >= peer.channel_count {
                        return Err(ComfortError::validation("ENet 1.3 channel out of bounds"));
                    }
                    peer.last_seen_ms = now_ms;
                    let ch = &mut peer.channels[channel_id as usize];
                    if unreli_seq.wrapping_sub(ch.incoming_unreliable_seq) < 0x8000
                        && (unreli_seq != ch.incoming_unreliable_seq
                            || ch.incoming_unreliable_seq == 0)
                    {
                        ch.incoming_unreliable_seq = unreli_seq;
                        events.push(Enet13Event::Received {
                            peer_id: peer.local_peer_id,
                            addr: from,
                            channel: channel_id,
                            reliable: false,
                            payload,
                        });
                    }
                }
                CMD_BANDWIDTH_LIMIT => {
                    if cursor + 8 > datagram.len() {
                        return Err(ComfortError::validation(
                            "truncated ENet 1.3 BANDWIDTH_LIMIT",
                        ));
                    }
                    cursor += 8;
                    if must_ack {
                        acks_to_send.push((channel_id, reliable_seq, sent_time));
                    }
                }
                CMD_THROTTLE_CONFIGURE => {
                    if cursor + 12 > datagram.len() {
                        return Err(ComfortError::validation(
                            "truncated ENet 1.3 THROTTLE_CONFIGURE",
                        ));
                    }
                    cursor += 12;
                    if must_ack {
                        acks_to_send.push((channel_id, reliable_seq, sent_time));
                    }
                }
                CMD_DISCONNECT => {
                    if cursor + 4 > datagram.len() {
                        return Err(ComfortError::validation("truncated ENet 1.3 DISCONNECT"));
                    }
                    let disc_data = u32::from_be_bytes([
                        datagram[cursor],
                        datagram[cursor + 1],
                        datagram[cursor + 2],
                        datagram[cursor + 3],
                    ]);
                    cursor += 4;
                    if let Some(peer) = self
                        .peers
                        .get(&peer_id)
                        .filter(|p| p.addr == from && p.incoming_session_id == session_id)
                    {
                        let header_id = peer.encode_header_peer_id();
                        let local_id = peer.local_peer_id;
                        if must_ack {
                            let mut ack_pkt = BytesMut::with_capacity(12);
                            ack_pkt.put_u16(header_id);
                            ack_pkt.put_u16((now_ms & 0xFFFF) as u16);
                            ack_pkt.put_u8(CMD_ACKNOWLEDGE);
                            ack_pkt.put_u8(channel_id);
                            ack_pkt.put_u16(0);
                            ack_pkt.put_u16(reliable_seq);
                            ack_pkt.put_u16(sent_time);
                            let _ = self.queue_datagram(from, ack_pkt.freeze());
                        }
                        self.peers.remove(&peer_id);
                        self.by_addr.remove(&from);
                        events.push(Enet13Event::Disconnected {
                            peer_id: local_id,
                            addr: from,
                            data: disc_data,
                        });
                    }
                }
                CMD_VERIFY_CONNECT => {
                    return Err(ComfortError::validation(
                        "unexpected server-bound VERIFY_CONNECT",
                    ));
                }
                _ => {
                    return Err(ComfortError::validation("unsupported ENet 1.3 command"));
                }
            }
        }

        if !acks_to_send.is_empty() {
            if let Some(peer) = self.peers.get(&peer_id) {
                let mut pkt = BytesMut::with_capacity(4 + 8 * acks_to_send.len());
                pkt.put_u16(peer.encode_header_peer_id());
                pkt.put_u16((now_ms & 0xFFFF) as u16);
                for (ch, rseq, stime) in acks_to_send {
                    pkt.put_u8(CMD_ACKNOWLEDGE);
                    pkt.put_u8(ch);
                    pkt.put_u16(0);
                    pkt.put_u16(rseq);
                    pkt.put_u16(stime);
                }
                self.queue_datagram(from, pkt.freeze())?;
            }
        }

        Ok(events)
    }

    /// Sends a standard ENet 1.3 reliable or unreliable packet to an established `peer_id`.
    pub fn send(
        &mut self,
        peer_id: u16,
        channel: u8,
        reliable: bool,
        payload: &[u8],
        now_ms: u64,
    ) -> ComfortResult<()> {
        let peer = self
            .peers
            .get_mut(&peer_id)
            .filter(|p| p.state == Enet13PeerState::Connected)
            .ok_or_else(|| ComfortError::not_found("ENet 1.3 peer not connected"))?;
        if channel >= peer.channel_count {
            return Err(ComfortError::validation("ENet 1.3 channel out of range"));
        }
        if payload.len() + 16 > peer.mtu as usize {
            return Err(ComfortError::limit_exceeded(
                "ENet 1.3 payload exceeds negotiated MTU",
            ));
        }
        let len16 = u16::try_from(payload.len())
            .map_err(|_| ComfortError::limit_exceeded("ENet 1.3 payload too large"))?;
        let header_id = peer.encode_header_peer_id();
        let addr = peer.addr;
        let ch = &mut peer.channels[channel as usize];

        let mut pkt = BytesMut::with_capacity(16 + payload.len());
        pkt.put_u16(header_id);
        pkt.put_u16((now_ms & 0xFFFF) as u16);
        if reliable {
            ch.outgoing_reliable_seq = ch.outgoing_reliable_seq.wrapping_add(1);
            pkt.put_u8(CMD_SEND_RELIABLE | CMD_FLAG_ACKNOWLEDGE);
            pkt.put_u8(channel);
            pkt.put_u16(ch.outgoing_reliable_seq);
            pkt.put_u16(len16);
        } else {
            ch.outgoing_unreliable_seq = ch.outgoing_unreliable_seq.wrapping_add(1);
            pkt.put_u8(CMD_SEND_UNRELIABLE);
            pkt.put_u8(channel);
            pkt.put_u16(ch.outgoing_reliable_seq);
            pkt.put_u16(ch.outgoing_unreliable_seq);
            pkt.put_u16(len16);
        }
        pkt.extend_from_slice(payload);
        self.queue_datagram(addr, pkt.freeze())
    }

    /// Initiates a clean `ENET_PROTOCOL_COMMAND_DISCONNECT` for `peer_id`.
    pub fn disconnect(&mut self, peer_id: u16, data: u32, now_ms: u64) -> ComfortResult<()> {
        let peer = self
            .peers
            .remove(&peer_id)
            .ok_or_else(|| ComfortError::not_found("ENet 1.3 peer not found"))?;
        self.by_addr.remove(&peer.addr);
        let seq = peer.outgoing_reliable_seq_0xff.wrapping_add(1);
        let mut pkt = BytesMut::with_capacity(12);
        pkt.put_u16(peer.encode_header_peer_id());
        pkt.put_u16((now_ms & 0xFFFF) as u16);
        pkt.put_u8(CMD_DISCONNECT);
        pkt.put_u8(0xFF);
        pkt.put_u16(seq);
        pkt.put_u32(data);
        self.queue_datagram(peer.addr, pkt.freeze())
    }

    /// Reaps peers idle longer than `idle_timeout_ms`.
    pub fn reap_idle(&mut self, now_ms: u64, idle_timeout_ms: u64) -> Vec<u16> {
        let expired: Vec<u16> = self
            .peers
            .values()
            .filter(|p| now_ms.saturating_sub(p.last_seen_ms) > idle_timeout_ms)
            .map(|p| p.local_peer_id)
            .collect();
        for id in &expired {
            if let Some(removed) = self.peers.remove(id) {
                self.by_addr.remove(&removed.addr);
            }
        }
        expired
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_reply_fits_request_and_requires_control_channel_ack() {
        let mut host = Enet13Host::new(1, 1, 1200).unwrap();
        let peer = ([127, 0, 0, 1], 9000).into();
        let mut connect = [0u8; 52];
        connect[..2].copy_from_slice(&(HEADER_FLAG_SENT_TIME | ENET13_MAX_PEER_ID).to_be_bytes());
        connect[4] = CMD_CONNECT | CMD_FLAG_ACKNOWLEDGE;
        connect[5] = 0xff;
        connect[7] = 1;
        connect[12..16].copy_from_slice(&1200u32.to_be_bytes());
        connect[20..24].copy_from_slice(&1u32.to_be_bytes());
        host.handle_datagram(peer, Bytes::copy_from_slice(&connect), 1)
            .unwrap();
        let reply = host.drain_outbound().pop().unwrap().1;
        assert!(reply.len() <= connect.len());
        let session = host.peers[&0].incoming_session_id;
        let mut ack = [0u8; 10];
        ack[..2].copy_from_slice(&(u16::from(session) << HEADER_SESSION_SHIFT).to_be_bytes());
        ack[2] = CMD_ACKNOWLEDGE;
        ack[7] = 1;
        assert!(host
            .handle_datagram(peer, Bytes::copy_from_slice(&ack), 2)
            .is_err());
        assert_eq!(host.connected_peers(), 0);
        ack[3] = 0xff;
        host.handle_datagram(peer, Bytes::copy_from_slice(&ack), 3)
            .unwrap();
        assert_eq!(host.connected_peers(), 1);
    }
}
