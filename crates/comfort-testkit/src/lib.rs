#![forbid(unsafe_code)]
//! # `comfort-testkit`
//!
//! Deterministic simulation, fault-injection, and network conditioning utilities for testing
//! Comfort Engine and downstream games reproducibly without wall-clock flakiness.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use comfort_core::{ComfortError, ComfortResult};

/// Thread-safe deterministic manual clock for reproducible simulation and TTL testing.
#[derive(Clone, Debug)]
pub struct ManualClock {
    now_ms: Arc<AtomicU64>,
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new(1_700_000_000_000)
    }
}

impl ManualClock {
    /// Creates a manual clock starting at `initial_unix_ms`.
    pub fn new(initial_unix_ms: u64) -> Self {
        Self {
            now_ms: Arc::new(AtomicU64::new(initial_unix_ms)),
        }
    }

    /// Returns the current simulated timestamp in milliseconds.
    pub fn now_ms(&self) -> u64 {
        self.now_ms.load(Ordering::SeqCst)
    }

    /// Advances simulated time by `delta`.
    pub fn advance(&self, delta: Duration) -> u64 {
        let add = u64::try_from(delta.as_millis()).unwrap_or(u64::MAX);
        self.now_ms
            .fetch_add(add, Ordering::SeqCst)
            .saturating_add(add)
    }

    /// Sets simulated time directly.
    pub fn set_ms(&self, unix_ms: u64) {
        self.now_ms.store(unix_ms, Ordering::SeqCst);
    }
}

/// Pure-Rust SplitMix64 + Xoshiro256** deterministic pseudo-random generator for reproducible tests.
#[derive(Clone, Debug)]
pub struct DeterministicRng {
    s: [u64; 4],
}

impl DeterministicRng {
    /// Initializes the PRNG from a single 64-bit seed using SplitMix64 expansion.
    pub fn from_seed(mut seed: u64) -> Self {
        let mut next_sm = || {
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        Self {
            s: [next_sm(), next_sm(), next_sm(), next_sm()],
        }
    }

    /// Generates the next deterministic `u64`.
    pub fn next_u64(&mut self) -> u64 {
        let result = (self.s[1].wrapping_mul(5)).rotate_left(7).wrapping_mul(9);
        let t = self.s[1] << 17;
        self.s[2] ^= self.s[0];
        self.s[3] ^= self.s[1];
        self.s[1] ^= self.s[2];
        self.s[0] ^= self.s[3];
        self.s[2] ^= t;
        self.s[3] = self.s[3].rotate_left(45);
        result
    }

    /// Generates a uniform integer in `0..upper` (`upper > 0`).
    pub fn next_below(&mut self, upper: u64) -> u64 {
        if upper <= 1 {
            return 0;
        }
        self.next_u64() % upper
    }

    /// Returns `true` with probability `ppm / 1_000_000` (parts per million).
    pub fn chance_ppm(&mut self, ppm: u32) -> bool {
        if ppm == 0 {
            return false;
        }
        if ppm >= 1_000_000 {
            return true;
        }
        (self.next_u64() % 1_000_000) < u64::from(ppm)
    }

    /// Fills `buf` with deterministic pseudo-random bytes.
    pub fn fill_bytes(&mut self, buf: &mut [u8]) {
        for chunk in buf.chunks_mut(8) {
            let word = self.next_u64().to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
    }
}

/// Simulated datagram in transit across [`SimulatedNetwork`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimulatedPacket {
    /// Timestamp (ms) when the packet becomes deliverable.
    pub deliver_at_ms: u64,
    /// Monotonic sequence tie-breaker.
    pub seq: u64,
    /// Source socket address.
    pub from: SocketAddr,
    /// Destination socket address.
    pub to: SocketAddr,
    /// Wire payload bytes.
    pub payload: Bytes,
}

impl Ord for SimulatedPacket {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.deliver_at_ms, self.seq).cmp(&(other.deliver_at_ms, other.seq))
    }
}

impl PartialOrd for SimulatedPacket {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Deterministic virtual packet link supporting MTU enforcement, loss, latency, and jitter/reordering.
#[derive(Debug)]
pub struct SimulatedNetwork {
    rng: DeterministicRng,
    base_latency_ms: u64,
    jitter_ms: u64,
    loss_ppm: u32,
    mtu: usize,
    max_in_flight: usize,
    next_seq: u64,
    in_flight: BinaryHeap<Reverse<SimulatedPacket>>,
    dropped_count: u64,
}

impl SimulatedNetwork {
    /// Creates a deterministic virtual packet switch.
    pub fn new(
        seed: u64,
        base_latency_ms: u64,
        jitter_ms: u64,
        loss_ppm: u32,
        mtu: usize,
        max_in_flight: usize,
    ) -> Self {
        Self {
            rng: DeterministicRng::from_seed(seed),
            base_latency_ms,
            jitter_ms,
            loss_ppm,
            mtu: mtu.max(64),
            max_in_flight: max_in_flight.max(16),
            next_seq: 0,
            in_flight: BinaryHeap::new(),
            dropped_count: 0,
        }
    }

    /// Enqueues a datagram onto the virtual wire at `now_ms`.
    pub fn send(
        &mut self,
        now_ms: u64,
        from: SocketAddr,
        to: SocketAddr,
        payload: Bytes,
    ) -> ComfortResult<bool> {
        if payload.len() > self.mtu {
            return Err(ComfortError::limit_exceeded(format!(
                "packet size {} exceeds simulated MTU {}",
                payload.len(),
                self.mtu
            )));
        }
        if self.in_flight.len() >= self.max_in_flight || self.rng.chance_ppm(self.loss_ppm) {
            self.dropped_count += 1;
            return Ok(false);
        }
        let jitter = if self.jitter_ms > 0 {
            self.rng.next_below(self.jitter_ms + 1)
        } else {
            0
        };
        let seq = self.next_seq;
        self.next_seq += 1;
        self.in_flight.push(Reverse(SimulatedPacket {
            deliver_at_ms: now_ms
                .saturating_add(self.base_latency_ms)
                .saturating_add(jitter),
            seq,
            from,
            to,
            payload,
        }));
        Ok(true)
    }

    /// Drains all packets whose `deliver_at_ms <= now_ms`.
    pub fn poll_ready(&mut self, now_ms: u64) -> Vec<SimulatedPacket> {
        let mut ready = Vec::new();
        while let Some(Reverse(top)) = self.in_flight.peek() {
            if top.deliver_at_ms <= now_ms {
                if let Some(Reverse(pkt)) = self.in_flight.pop() {
                    ready.push(pkt);
                }
            } else {
                break;
            }
        }
        ready
    }

    /// Total packets dropped due to loss probability or queue saturation.
    pub fn dropped_count(&self) -> u64 {
        self.dropped_count
    }
}

/// Deterministic fault injection controller for storage and I/O testing.
#[derive(Clone, Debug)]
pub struct FaultInjector {
    ops_count: Arc<AtomicU64>,
    fail_every: u64,
}

impl FaultInjector {
    /// Creates an injector that triggers an error every `fail_every` operations (`0` = disabled).
    pub fn every(fail_every: u64) -> Self {
        Self {
            ops_count: Arc::new(AtomicU64::new(0)),
            fail_every,
        }
    }

    /// Checks whether the current operation should fail with an injected fault.
    pub fn check(&self, subsystem: &str) -> ComfortResult<()> {
        let n = self.ops_count.fetch_add(1, Ordering::SeqCst) + 1;
        if self.fail_every > 0 && n.is_multiple_of(self.fail_every) {
            return Err(ComfortError::storage(format!(
                "injected deterministic fault #{n} in {subsystem}"
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_rng_is_reproducible() {
        let mut a = DeterministicRng::from_seed(0xC0FF_EE42);
        let mut b = DeterministicRng::from_seed(0xC0FF_EE42);
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn simulated_network_delivers_after_latency_and_enforces_mtu() {
        let mut net = SimulatedNetwork::new(7, 25, 5, 0, 128, 64);
        let a: SocketAddr = "127.0.0.1:1000".parse().expect("addr");
        let b: SocketAddr = "127.0.0.1:2000".parse().expect("addr");

        assert!(net
            .send(100, a, b, Bytes::from_static(b"hello"))
            .expect("within mtu"));
        assert!(net.poll_ready(110).is_empty());
        let ready = net.poll_ready(135);
        assert_eq!(ready.len(), 1);
        assert_eq!(&ready[0].payload[..], b"hello");

        assert!(net.send(100, a, b, Bytes::from(vec![0u8; 256])).is_err());
    }
}
