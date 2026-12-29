//! Generic async TCP and UDP transport listeners and clients with graceful cancellation.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use comfort_core::{ComfortError, ComfortResult, SessionId, TransportConfig};
use smallvec::{IntoIter, SmallVec};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream, UdpSocket};
use tokio::sync::{watch, Notify};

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

/// Transport-level delivery. No variant implies application commit or receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Delivery {
    /// Ordered byte stream until failure or disconnect.
    OrderedStream,
    /// Packets can be lost, duplicated or reordered.
    Datagram,
    /// Manually managed queue. Consult the owning adapter for guarantees.
    External,
}

/// Shared thread-safe transport hub backed by [`ConnectionTable`] and [`BufferPool`].
#[derive(Clone, Debug)]
pub struct TransportHub {
    table: Arc<Mutex<ConnectionTable>>,
    pool: Arc<BufferPool>,
    codec: FrameCodec,
    idle_timeout: Duration,
    auth_timeout: Option<Duration>,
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
                cfg.max_frame_bytes.clamp(128, 2048),
                cfg.max_frame_bytes.saturating_add(64),
            )),
            codec: FrameCodec::new(cfg.max_frame_bytes),
            auth_timeout: None,
            idle_timeout: Duration::from_millis(cfg.idle_timeout_ms.max(1)),
            max_frame_bytes: cfg.max_frame_bytes,
        }
    }

    /// Require authentication within a fixed deadline on TCP listeners using
    /// this handle. Frames cannot extend the deadline. Existing listeners and
    /// other clones keep their own policy.
    ///
    /// ```
    /// # use comfort_net::TransportHub;
    /// # use comfort_core::TransportConfig;
    /// let hub = TransportHub::from_config(&TransportConfig::default(), 16)
    ///     .with_auth_timeout(std::time::Duration::from_secs(5))?;
    /// # Ok::<(), comfort_core::ComfortError>(())
    /// ```
    pub fn with_auth_timeout(mut self, timeout: Duration) -> ComfortResult<Self> {
        if timeout.is_zero() || timeout > Duration::from_secs(60) {
            return Err(ComfortError::config(
                "TCP auth timeout must be within 60 seconds",
            ));
        }
        self.auth_timeout = Some(timeout);
        Ok(self)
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

    /// Describes the delivery available on a live route. External sessions
    /// carry no implicit reliability guarantee.
    pub fn delivery(&self, id: SessionId) -> ComfortResult<Delivery> {
        self.with_table(|t| match t.route(id) {
            Some(SessionRoute::Tcp(_)) => Ok(Delivery::OrderedStream),
            Some(SessionRoute::Udp(_)) => Ok(Delivery::Datagram),
            Some(SessionRoute::External) => Ok(Delivery::External),
            None => Err(ComfortError::not_found("session not found")),
        })
    }

    /// Queue a complete, independently usable snapshot for an authenticated peer.
    /// Returns true only when replacing a pending snapshot of the same key
    /// and channel at the FIFO tail. Never use for deltas, receipts or commands.
    /// Use a stable server-owned key per entity and state generation.
    ///
    /// ```
    /// use comfort_net::{TransportHub, WireFrame};
    /// let hub=TransportHub::from_config(&Default::default(),2);
    /// let id=hub.with_table(|t|t.admit(([127,0,0,1],9000).into(),0)).unwrap();
    /// hub.with_table(|t|t.mark_authenticated(id,None)).unwrap();
    /// for (state,replaced) in [("position1",false),("position2",true)]{
    ///     assert_eq!(hub.send_latest(id,42,WireFrame::new(1,state).unwrap()).unwrap(),replaced);
    /// }
    /// ```
    pub fn send_latest(&self, id: SessionId, key: u64, frame: WireFrame) -> ComfortResult<bool> {
        if frame.payload.len() > self.max_frame_bytes {
            return Err(ComfortError::limit_exceeded(
                "snapshot exceeds max_frame_bytes",
            ));
        }
        self.with_table(|t| t.enqueue(id, Some(key), frame))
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

/// Accepts one TCP connection, retrying listener errors until success or cancellation.
///
/// The first interrupted, reset or aborted connection is retried immediately.
/// Other failures back off from 10 to 50 ms. Drop this future to stop retrying.
/// Use a shutdown branch because permanent errors are retried indefinitely.
///
/// ```no_run
/// # async fn example(listener: tokio::net::TcpListener, mut stop: comfort_net::ShutdownController) {
/// tokio::select! {
///     () = stop.cancelled() => (),
///     (stream, _) = comfort_net::transport::accept_with_retry(&listener) => drop(stream),
/// }
/// # }
/// ```
pub async fn accept_with_retry(listener: &tokio::net::TcpListener) -> (TcpStream, SocketAddr) {
    retry_accept(|| listener.accept()).await
}

async fn retry_accept<T, F>(mut accept: impl FnMut() -> F) -> T
where
    F: std::future::Future<Output = std::io::Result<T>>,
{
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted};
    let mut delay_ms = 10;
    let mut first = true;
    loop {
        match accept().await {
            Ok(connection) => return connection,
            Err(e)
                if first
                    && matches!(e.kind(), Interrupted | ConnectionAborted | ConnectionReset) => {}
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                delay_ms = (delay_ms * 2).min(50);
            }
        }
        first = false;
    }
}

/// Spawns a bounded, graceful-shutdown TCP framed transport listener.
///
/// Returns the bound local [`SocketAddr`] (useful when binding port `0` in tests).
pub async fn spawn_tcp_listener(
    bind_addr: SocketAddr,
    hub: TransportHub,
    shutdown: ShutdownController,
) -> ComfortResult<SocketAddr> {
    spawn_tcp_listener_on(bind_addr, hub, shutdown, &[]).await
}

/// Serves an individual TCP listener using a bounded set of Tokio I/O runtimes.
///
/// Admission, queues and deterministic frame consumption stay on the same hub.
/// An empty list keeps the accepting runtime. Otherwise accepted connections are
/// distributed round-robin. All runtimes must enable I/O and time, and must
/// outlive the listener and its connections.
///
/// ```no_run
/// # async fn run(hub: comfort_net::TransportHub) -> comfort_core::ComfortResult<()> {
/// let stop = comfort_net::ShutdownController::new();
/// let workers = [tokio::runtime::Handle::current()];
/// let addr = comfort_net::transport::spawn_tcp_listener_on(
///     ([127,0,0,1],0).into(), hub, stop.clone(), &workers).await?;
/// stop.trigger();
/// # Ok(()) }
/// ```
pub async fn spawn_tcp_listener_on(
    bind_addr: SocketAddr,
    hub: TransportHub,
    mut shutdown: ShutdownController,
    workers: &[tokio::runtime::Handle],
) -> ComfortResult<SocketAddr> {
    if workers.len() > 32 {
        return Err(ComfortError::config("at most 32 TCP I/O runtimes"));
    }
    let workers = workers.to_vec();
    let mut next = 0;
    let socket = if bind_addr.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.bind(bind_addr)?;
    // Limit unaccepted connections even on hosts with a higher somaxconn.
    let listener = socket.listen(128)?;
    let local_addr = listener.local_addr()?;
    let route = SessionRoute::Tcp(local_addr);

    tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                () = shutdown.cancelled() => break,
                (stream, peer_addr) = accept_with_retry(&listener) => {
                    let worker = if workers.is_empty() {
                        tokio::runtime::Handle::current()
                    } else {
                        let runtime = workers[next].clone();
                        next = (next + 1) % workers.len();
                        runtime
                    };
                    let stream = if workers.is_empty() {stream} else {
                        let _entered=worker.enter();
                        let Ok(moved)=stream.into_std().and_then(TcpStream::from_std) else {continue;};
                        moved
                    };
                    let _ = stream.set_nodelay(true);
                    let writer = Arc::new(Notify::new());
                    let now_ms = unix_ms_now();
                    let deadline = hub.auth_timeout.map(|d| tokio::time::Instant::now() + d);
                    let session_id = match hub.with_table(|t| {
                        let id = t.admit_on(route, peer_addr, now_ms)?;
                        t.attach_writer(id, Arc::clone(&writer), deadline);
                        Ok::<_, ComfortError>(id)
                    }) {
                        Ok(id) => id,
                        Err(_) => {
                            drop(stream);
                            continue;
                        }
                    };
                    let conn_hub = hub.clone();
                    let conn_shutdown = shutdown.clone();
                    worker.spawn(async move {
                        handle_tcp_connection(stream, session_id, conn_hub, conn_shutdown, writer, deadline).await;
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
    writer: Arc<Notify>,
    deadline: Option<tokio::time::Instant>,
) {
    let codec = hub.codec();
    let mut read_buf = hub.buffer_pool().acquire();
    let mut write_buf = hub.buffer_pool().acquire();
    let mut outbound = Vec::new();

    // Retain one shutdown subscription instead of unlinking and registering
    // the watch waiter on every read, notification and write.
    let cancelled = shutdown.cancelled();
    tokio::pin!(cancelled);
    let idle = tokio::time::sleep(hub.idle_timeout.min(Duration::from_secs(10)));
    tokio::pin!(idle);
    let mut pending = deadline.is_some();
    let auth = tokio::time::sleep_until(deadline.unwrap_or_else(tokio::time::Instant::now));
    tokio::pin!(auth);
    'connection: loop {
        tokio::select! {
            biased;
            () = &mut cancelled => break,
            () = &mut idle => break,
            () = &mut auth, if pending => {
                if !hub.with_table(|t| t.get(session_id).is_some_and(|s|
                    s.state == crate::session::ConnectionState::Authenticated)) {
                    break;
                }
                pending = false;
            }
            () = writer.notified() => {
                if !hub.with_table(|table| table.take_tcp_batch(session_id, &mut outbound)) {
                    break;
                }
                let mut remaining = outbound.as_slice();
                while let Some(first) = remaining.first() {
                    write_buf.clear();
                    let packet_limit = 16_384.max(first.payload.len().saturating_add(FRAME_HEADER_LEN));
                    let Ok(packed) = codec.encode_batch(remaining, packet_limit, &mut write_buf) else {
                        break 'connection;
                    };
                    let write = stream.write_all(&write_buf);
                    tokio::pin!(write);
                    loop {
                        tokio::select! {
                            biased;
                            () = &mut cancelled => break 'connection,
                            () = &mut idle => break 'connection,
                            () = &mut auth, if pending => {
                                if !hub.with_table(|t| t.get(session_id).is_some_and(|s|
                                    s.state == crate::session::ConnectionState::Authenticated)) {
                                    break 'connection;
                                }
                                pending = false;
                            }
                            result = &mut write => {
                                if result.is_err() { break 'connection; }
                                break;
                            }
                        }
                    }
                    remaining = &remaining[packed..];
                }
                outbound.clear();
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
                                    idle.as_mut().reset(tokio::time::Instant::now() + hub.idle_timeout);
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
                                let mut accepted = false;
                                for frame in frames {
                                    if table.push_inbound(session_id, frame, now_ms).is_err() {
                                        break;
                                    }
                                    accepted = true;
                                }
                                if accepted {
                                    table.credit_datagram(session_id, len);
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
            read_buf: bytes::BytesMut::with_capacity(max_frame_bytes.clamp(128, 4096)),
            write_buf: bytes::BytesMut::with_capacity(max_frame_bytes.clamp(128, 4096)),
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

#[cfg(test)]
mod accept_tests {
    use super::*;
    use std::io::ErrorKind;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn transient_retry_is_immediate_but_repeated_failures_are_paced() {
        for (kind, expected) in [
            (ErrorKind::Interrupted, [0, 0, 10, 30, 70, 120, 170]),
            (ErrorKind::ConnectionAborted, [0, 0, 10, 30, 70, 120, 170]),
            (ErrorKind::ConnectionReset, [0, 0, 10, 30, 70, 120, 170]),
            (ErrorKind::Other, [0, 10, 30, 70, 120, 170, 220]),
        ] {
            let start = Instant::now();
            let mut calls = 0;
            let recovered = retry_accept(|| {
                assert_eq!(start.elapsed().as_millis(), expected[calls]);
                calls += 1;
                std::future::ready(if calls == expected.len() {
                    Ok(42)
                } else {
                    Err(kind.into())
                })
            })
            .await;
            assert_eq!(recovered, 42);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_interrupts_an_active_retry_timer() {
        let mut stop = ShutdownController::new();
        let trigger = stop.clone();
        let mut attempts = 0;
        let start = Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(15)).await;
            trigger.trigger();
        });
        tokio::select! {
            () = retry_accept(|| {
                attempts += 1;
                std::future::ready(Err(ErrorKind::Other.into()))
            }) => panic!("unexpected connection"),
            () = stop.cancelled() => {}
        }
        assert_eq!(attempts, 2);
        assert_eq!(start.elapsed(), Duration::from_millis(15));
    }
}

#[cfg(test)]
mod hypernet_tests {
    use super::*;
    use bytes::Bytes;

    fn frame(channel: u8, len: usize) -> WireFrame {
        WireFrame::new(channel, Bytes::from(vec![3; len])).unwrap()
    }

    #[test]
    fn fifo_barriers_and_transport_limits_survive_replacement() {
        let hub = TransportHub::from_config(&Default::default(), 4);
        let addr = SocketAddr::from(([127, 0, 0, 1], 8080));
        for (route, delivery) in [
            (SessionRoute::External, Delivery::External),
            (SessionRoute::Tcp(addr), Delivery::OrderedStream),
            (SessionRoute::Udp(addr), Delivery::Datagram),
        ] {
            let id = hub.with_table(|t| t.admit_on(route, addr, 0)).unwrap();
            assert_eq!(hub.delivery(id).unwrap(), delivery);
            assert!(hub.send_latest(id, 1, frame(1, 1)).is_err());
            hub.with_table(|t| t.mark_authenticated(id, None)).unwrap();
            assert!(!hub.send_latest(id, 1, frame(1, 1)).unwrap());
            assert!(hub.send_latest(id, 1, frame(1, 2)).unwrap());
            if delivery == Delivery::Datagram {
                assert!(hub.send_latest(id, 1, frame(1, UDP_PACKET_BYTES)).is_err());
            }
            hub.send_to(id, frame(1, 3)).unwrap();
            for (key, ch, n) in [(1, 1, 4), (2, 1, 5), (2, 2, 6)] {
                assert!(!hub.send_latest(id, key, frame(ch, n)).unwrap());
            }
            let queued = hub.with_table(|t| t.drain_outbound(id, 10));
            assert_eq!(
                queued.iter().map(|f| f.payload.len()).collect::<Vec<_>>(),
                [2, 3, 4, 5, 6]
            );
            assert!(!hub.send_latest(id, 2, frame(2, 1)).unwrap());
            hub.with_table(|t| t.disconnect(id));
            assert_eq!(hub.queued_frame_bytes(), 0);
            assert!(hub.delivery(id).is_err());
        }
    }

    #[test]
    fn byte_pressure_retains_old_snapshot_and_receipt() {
        let cap = 2 * size_of::<WireFrame>() + 4;
        let hub = TransportHub::with_queue_byte_limit(&Default::default(), 2, cap);
        let id = hub
            .with_table(|t| t.admit(([127, 0, 0, 1], 8080).into(), 0))
            .unwrap();
        hub.with_table(|t| t.mark_authenticated(id, None)).unwrap();
        hub.send_to(id, frame(1, 1)).unwrap();
        hub.send_latest(id, 3, frame(1, 3)).unwrap();
        assert!(hub.send_latest(id, 3, frame(1, 4)).is_err());
        assert_eq!(hub.metrics().outbound_backpressure_drops, 1);
        assert_eq!(hub.queued_frame_bytes(), cap);
        assert_eq!(
            hub.with_table(|t| t.drain_outbound(id, 2)),
            [frame(1, 1), frame(1, 3)]
        );
        assert_eq!(hub.queued_frame_bytes(), 0);
    }
}
