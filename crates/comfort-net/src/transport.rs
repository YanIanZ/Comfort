//! Generic async TCP and UDP transport listeners and clients with graceful cancellation.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use comfort_core::{ComfortError, ComfortResult, SessionId, TransportConfig};
use smallvec::{IntoIter, SmallVec};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::watch;

use crate::codec::{BufferPool, FrameCodec, WireFrame, FRAME_HEADER_LEN, UDP_PACKET_BYTES};
use crate::session::{ConnectionTable, SessionEnvelope, SessionRoute, TransportMetrics};

fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// Cooperative cancellation controller for graceful server shutdown.
#[derive(Clone, Debug)]
pub struct ShutdownController {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl Default for ShutdownController {
    fn default() -> Self {
        Self::new()
    }
}

impl ShutdownController {
    /// Creates a new shutdown signal pair (`is_shutting_down() == false`).
    pub fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
            rx,
        }
    }

    /// Broadcasts shutdown to all transport listeners and worker loops.
    pub fn trigger(&self) {
        let _ = self.tx.send(true);
    }

    /// Checks synchronously whether shutdown has been triggered.
    pub fn is_triggered(&self) -> bool {
        *self.rx.borrow()
    }

    /// Waits asynchronously until shutdown is triggered.
    pub async fn cancelled(&mut self) {
        if *self.rx.borrow() {
            return;
        }
        while self.rx.changed().await.is_ok() {
            if *self.rx.borrow() {
                break;
            }
        }
    }
}

/// Shared thread-safe transport hub backed by [`ConnectionTable`] and [`BufferPool`].
#[derive(Clone, Debug)]
pub struct TransportHub {
    table: Arc<Mutex<ConnectionTable>>,
    pool: Arc<BufferPool>,
    codec: FrameCodec,
    idle_timeout: Duration,
    max_frame_bytes: usize,
}

impl TransportHub {
    /// Builds a transport hub from [`TransportConfig`] and per-IP connection quota.
    pub fn from_config(cfg: &TransportConfig, max_per_ip: u32) -> Self {
        Self::with_queue_byte_limit(cfg, max_per_ip, cfg.queued_frame_budget_bytes())
    }

    /// Creates a shared hub with an explicit aggregate queued frame byte allowance.
    ///
    /// Use a smaller limit to reserve more headroom for application state:
    ///
    /// ```
    /// use comfort_core::TransportConfig;
    /// use comfort_net::TransportHub;
    /// let hub = TransportHub::with_queue_byte_limit(&TransportConfig::default(), 16, 2 << 20);
    /// assert_eq!(hub.queued_frame_bytes(), 0);
    /// ```
    pub fn with_queue_byte_limit(cfg: &TransportConfig, max_per_ip: u32, limit: usize) -> Self {
        let table = ConnectionTable::new(
            cfg.max_connections,
            max_per_ip,
            cfg.session_queue_capacity,
            cfg.fair_quantum_frames,
            cfg.idle_timeout_ms,
        )
        .with_queue_byte_limit(limit);
        Self {
            table: Arc::new(Mutex::new(table)),
            pool: Arc::new(BufferPool::new(
                512,
                2048,
                cfg.max_frame_bytes.saturating_add(64),
            )),
            codec: FrameCodec::new(cfg.max_frame_bytes),
            idle_timeout: Duration::from_millis(cfg.idle_timeout_ms.max(1)),
            max_frame_bytes: cfg.max_frame_bytes,
        }
    }

    /// Bytes currently charged to the shared inbound and outbound frame queues.
    pub fn queued_frame_bytes(&self) -> usize {
        self.with_table(|table| table.queued_bytes())
    }

    /// Returns the configured [`FrameCodec`].
    pub fn codec(&self) -> FrameCodec {
        self.codec
    }

    /// Returns the shared [`BufferPool`].
    pub fn buffer_pool(&self) -> &Arc<BufferPool> {
        &self.pool
    }

    /// Polls a fair quantum-scheduled batch of inbound frames across all connected sessions.
    pub fn poll_fair_inbound(&self, max_frames: usize) -> Vec<SessionEnvelope> {
        let mut guard = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.poll_fair_inbound(max_frames)
    }

    /// Polls fair-scheduled inbound frames into a reusable caller-owned buffer.
    pub fn poll_fair_inbound_into(&self, out: &mut Vec<SessionEnvelope>, max_frames: usize) {
        self.with_table(|table| table.poll_fair_inbound_into(out, max_frames));
    }

    /// Queues an outbound frame to `session_id`.
    pub fn send_to(&self, session_id: SessionId, frame: WireFrame) -> ComfortResult<()> {
        if frame.payload.len() > self.max_frame_bytes {
            return Err(ComfortError::limit_exceeded(
                "outbound frame exceeds max_frame_bytes",
            ));
        }
        let mut guard = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.push_outbound(session_id, frame)
    }

    /// Reaps idle sessions exceeding `idle_timeout_ms`.
    pub fn reap_idle(&self, now_ms: u64) -> Vec<SessionId> {
        let mut guard = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.reap_idle(now_ms)
    }

    /// Current transport metrics snapshot.
    pub fn metrics(&self) -> TransportMetrics {
        let guard = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.metrics()
    }

    /// Current connection utilization percentage (`0..=100`).
    pub fn utilization_pct(&self) -> u8 {
        let guard = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.utilization_pct()
    }

    /// Borrows internal connection table lock for low-level operations.
    pub fn with_table<R>(&self, f: impl FnOnce(&mut ConnectionTable) -> R) -> R {
        let mut guard = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut guard)
    }
}

/// Spawns a bounded, graceful-shutdown TCP framed transport listener.
///
/// Returns the bound local [`SocketAddr`] (useful when binding port `0` in tests).
pub async fn spawn_tcp_listener(
    bind_addr: SocketAddr,
    hub: TransportHub,
    mut shutdown: ShutdownController,
) -> ComfortResult<SocketAddr> {
    let listener = TcpListener::bind(bind_addr).await?;
    let local_addr = listener.local_addr()?;
    let route = SessionRoute::Tcp(local_addr);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => break,
                accepted = listener.accept() => {
                    let Ok((stream, peer_addr)) = accepted else {
                        continue;
                    };
                    let _ = stream.set_nodelay(true);
                    let now_ms = unix_ms_now();
                    let session_id = match hub.with_table(|t| t.admit_on(route, peer_addr, now_ms)) {
                        Ok(id) => id,
                        Err(_) => {
                            drop(stream);
                            continue;
                        }
                    };
                    let conn_hub = hub.clone();
                    let conn_shutdown = shutdown.clone();
                    tokio::spawn(async move {
                        handle_tcp_connection(stream, session_id, conn_hub, conn_shutdown).await;
                    });
                }
            }
        }
    });

    Ok(local_addr)
}

async fn handle_tcp_connection(
    mut stream: TcpStream,
    session_id: SessionId,
    hub: TransportHub,
    mut shutdown: ShutdownController,
) {
    let codec = hub.codec();
    let mut read_buf = hub.buffer_pool().acquire();
    let mut write_buf = hub.buffer_pool().acquire();
    let mut flush_tick = tokio::time::interval(Duration::from_millis(5));
    flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let idle = tokio::time::sleep(hub.idle_timeout);
    tokio::pin!(idle);
    'connection: loop {
        tokio::select! {
            biased;
            () = shutdown.cancelled() => break,
            () = &mut idle => break,
            _ = flush_tick.tick() => {
                let outbound = hub.with_table(|table| table.drain_outbound(session_id, 32));
                let mut remaining = outbound.as_slice();
                while let Some(first) = remaining.first() {
                    write_buf.clear();
                    let packet_limit = 16_384.max(first.payload.len().saturating_add(FRAME_HEADER_LEN));
                    let Ok(packed) = codec.encode_batch(remaining, packet_limit, &mut write_buf) else {
                        break 'connection;
                    };
                    tokio::select! {
                        biased;
                        () = shutdown.cancelled() => break 'connection,
                        () = &mut idle => break 'connection,
                        result = stream.write_all(&write_buf) => {
                            if result.is_err() {
                                break 'connection;
                            }
                        }
                    }
                    remaining = &remaining[packed..];
                }
            }
            read_res = stream.read_buf(&mut read_buf) => {
                match read_res {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let now_ms = unix_ms_now();
                        loop {
                            match codec.decode_stream(&mut read_buf) {
                                Ok(Some(frames)) => {
                                    let queued = hub.with_table(|table| {
                                        frames.into_iter().try_for_each(|frame| {
                                            table.push_inbound(session_id, frame, now_ms)
                                        })
                                    });
                                    if queued.is_err() {
                                        break 'connection;
                                    }
                                    idle.set(tokio::time::sleep(hub.idle_timeout));
                                }
                                Ok(None) => break,
                                Err(_) => break 'connection,
                            }
                        }
                    }
                }
            }
        }
    }

    hub.with_table(|t| {
        t.disconnect(session_id);
    });
    hub.buffer_pool().recycle(read_buf);
    hub.buffer_pool().recycle(write_buf);
}

/// Spawns a bounded, graceful-shutdown UDP framed datagram listener.
pub async fn spawn_udp_listener(
    bind_addr: SocketAddr,
    hub: TransportHub,
    mut shutdown: ShutdownController,
) -> ComfortResult<(SocketAddr, Arc<UdpSocket>)> {
    let socket = Arc::new(UdpSocket::bind(bind_addr).await?);
    let local_addr = socket.local_addr()?;
    let worker_sock = Arc::clone(&socket);
    let route = SessionRoute::Udp(local_addr);

    tokio::spawn(async move {
        let codec = hub.codec();
        let mut recv_buf = vec![0u8; 65_536];
        let mut flush_tick = tokio::time::interval(Duration::from_millis(5));
        flush_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut idle_tick = tokio::time::interval(Duration::from_millis(250));
        idle_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        'listener: loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => break,
                _ = idle_tick.tick() => {
                    hub.with_table(|table| table.reap_listener_idle(route, unix_ms_now()));
                }
                _ = flush_tick.tick() => {
                    let pending = hub.with_table(|t| t.drain_listener_outbound(route, 16));
                    let mut send_buf = hub.buffer_pool().acquire();
                    for (peer_addr, frames) in pending {
                        let mut remaining = frames.as_slice();
                        while !remaining.is_empty() {
                            send_buf.clear();
                            match codec.encode_batch(remaining, UDP_PACKET_BYTES, &mut send_buf) {
                                Ok(packed) => {
                                    tokio::select! {
                                        biased;
                                        () = shutdown.cancelled() => {
                                            hub.buffer_pool().recycle(send_buf);
                                            break 'listener;
                                        }
                                        _ = worker_sock.send_to(&send_buf, peer_addr) => {}
                                    }
                                    remaining = &remaining[packed..];
                                }
                                Err(_) => remaining = &remaining[1..],
                            }
                        }
                    }
                    hub.buffer_pool().recycle(send_buf);
                }
                res = worker_sock.recv_from(&mut recv_buf) => {
                    let Ok((len, peer_addr)) = res else {
                        continue;
                    };
                    // A3: decode from a pooled buffer instead of allocating a fresh
                    // Bytes per datagram (removes one alloc + copy per received packet).
                    let mut datagram_buf = hub.buffer_pool().acquire();
                    datagram_buf.extend_from_slice(&recv_buf[..len]);
                    let datagram = datagram_buf.split().freeze();
                    if let Ok(frames) = codec.decode_datagram(datagram) {
                        let now_ms = unix_ms_now();
                        hub.with_table(|table| {
                            if let Ok(session_id) = table.admit_on(route, peer_addr, now_ms) {
                                for frame in frames {
                                    let _ = table.push_inbound(session_id, frame, now_ms);
                                }
                            }
                        });
                    }
                    hub.buffer_pool().recycle(datagram_buf);
                }
            }
        }
        hub.with_table(|table| table.disconnect_listener(route));
    });

    Ok((local_addr, socket))
}

/// Lightweight framed TCP client helper for examples and integration tests.
#[derive(Debug)]
pub struct FramedTcpClient {
    stream: TcpStream,
    codec: FrameCodec,
    read_buf: bytes::BytesMut,
    write_buf: bytes::BytesMut,
    pending: IntoIter<[WireFrame; 4]>,
}

impl FramedTcpClient {
    /// Connects to a Comfort TCP listener.
    pub async fn connect(addr: SocketAddr, max_frame_bytes: usize) -> ComfortResult<Self> {
        let stream = TcpStream::connect(addr).await?;
        Ok(Self::from_stream(stream, max_frame_bytes))
    }

    /// Wraps a connected Tokio stream, preserving its local and peer addresses.
    pub fn from_stream(stream: TcpStream, max_frame_bytes: usize) -> Self {
        let _ = stream.set_nodelay(true);
        Self {
            stream,
            codec: FrameCodec::new(max_frame_bytes),
            read_buf: bytes::BytesMut::with_capacity(4096),
            write_buf: bytes::BytesMut::with_capacity(4096),
            pending: SmallVec::new().into_iter(),
        }
    }

    /// Sends a single [`WireFrame`].
    pub async fn send(&mut self, frame: &WireFrame) -> ComfortResult<()> {
        self.write_buf.clear();
        self.codec.encode(frame, &mut self.write_buf)?;
        self.stream.write_all(&self.write_buf).await?;
        Ok(())
    }

    /// Reads the next decoded [`WireFrame`] with a deadline.
    pub async fn recv_timeout(&mut self, timeout: Duration) -> ComfortResult<WireFrame> {
        tokio::time::timeout(timeout, async {
            loop {
                if let Some(frame) = self.pending.next() {
                    return Ok(frame);
                }
                if let Some(batch) = self.codec.decode_stream(&mut self.read_buf)? {
                    self.pending = batch.into_iter();
                    continue;
                }
                let n = self.stream.read_buf(&mut self.read_buf).await?;
                if n == 0 {
                    return Err(ComfortError::transport("peer closed TCP connection"));
                }
            }
        })
        .await
        .map_err(|_| ComfortError::transport("TCP recv timed out"))?
    }
}
