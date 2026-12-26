#![forbid(unsafe_code)]
//! Isolated synthetic TCP qualification. See the LoadLab guide for the CLI and limits.

mod measurements;
mod participant;
mod service;

use comfort::prelude::*;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type ResultBox<T> = Result<T, Box<dyn std::error::Error>>;
const DEADLINE: Duration = Duration::from_millis(750);
const FRAME: usize = 512;
const JOIN: u8 = 2;
const SYNC: u8 = 3;
const MOVE: u8 = 1;
const REJECT: u8 = 4;

fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Debug)]
struct Run {
    address: SocketAddr,
    total: usize,
    seconds: u64,
    tickets: String,
    offset: usize,
    count: usize,
    rate: u64,
    spacing_us: u64,
    burst: usize,
    sizes: Vec<usize>,
    aliases: bool,
    reject_every: u64,
    reconnect_every: usize,
    slow_every: usize,
    timeout: u64,
}

impl Run {
    fn parse(mut args: impl Iterator<Item = String>) -> ResultBox<Self> {
        let usage = "ADDRESS:PORT TOTAL SECONDS TICKETS [--rate 5 --spacing-us 5000 --burst 1 --sizes 24,64,256 --aliases --offset 0 --count TOTAL --reject-every 0 --reconnect-every 0 --slow-every 0 --timeout 240 --private-lab]";
        let address: SocketAddr = args.next().ok_or(usage)?.parse()?;
        let total = args.next().ok_or(usage)?.parse()?;
        let seconds = args.next().ok_or(usage)?.parse()?;
        let tickets = args.next().ok_or(usage)?;
        let mut r = Self {
            address,
            total,
            seconds,
            tickets,
            offset: 0,
            count: total,
            rate: 5,
            spacing_us: 5000,
            burst: 1,
            sizes: vec![24, 64, 256],
            aliases: false,
            reject_every: 0,
            reconnect_every: 0,
            slow_every: 0,
            timeout: 240,
        };
        let mut private = false;
        while let Some(k) = args.next() {
            let mut value = || args.next().ok_or(usage);
            match k.as_str() {
                "--offset" => r.offset = value()?.parse()?,
                "--count" => r.count = value()?.parse()?,
                "--timeout" => r.timeout = value()?.parse()?,
                "--rate" => r.rate = value()?.parse()?,
                "--spacing-us" => r.spacing_us = value()?.parse()?,
                "--burst" => r.burst = value()?.parse()?,
                "--sizes" => {
                    r.sizes = value()?
                        .split(',')
                        .take(17)
                        .map(str::parse)
                        .collect::<Result<_, _>>()?
                }
                "--aliases" => r.aliases = true,
                "--private-lab" => private = true,
                "--reject-every" => r.reject_every = value()?.parse()?,
                "--reconnect-every" => r.reconnect_every = value()?.parse()?,
                "--slow-every" => r.slow_every = value()?.parse()?,
                _ => return Err(usage.into()),
            }
        }
        let ip = address.ip();
        if !(1..=25_000).contains(&total)
            || !(1..=86_400).contains(&seconds)
            || !(1..=total).contains(&r.count)
            || r.offset > total - r.count
            || !(1..=500).contains(&r.burst)
            || r.spacing_us > 1_000_000
            || r.rate > 10
            || !(5..=3600).contains(&r.timeout)
            || r.sizes.is_empty()
            || r.sizes.len() > 16
            || r.sizes.iter().any(|n| !(16..=FRAME).contains(n))
            || (r.aliases && (!cfg!(target_os = "linux") || !ip.is_loopback() || !ip.is_ipv4()))
            || !(ip.is_loopback()
                || private && matches!(ip, std::net::IpAddr::V4(v) if v.is_private()))
        {
            return Err(usage.into());
        }
        Ok(r)
    }
    fn runtime(&self) -> std::io::Result<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(self.count.div_ceil(2000).min(6))
            .enable_all()
            .build()
    }
}

/// Run the server with command-line arguments. Only lab credentials are accepted.
pub fn server() -> ResultBox<()> {
    let run = Run::parse(std::env::args().skip(1))?;
    // Keep the tick owner off the socket executors. Each worker owns its
    // reactor for the lifetime of the connections assigned to it.
    let drivers = (0..run.total.div_ceil(2000).min(6))
        .map(|_| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("lab-io")
                .enable_all()
                .build()
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    let handles = drivers
        .iter()
        .map(|rt| rt.handle().clone())
        .collect::<Vec<_>>();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(service::serve(run, &handles))
}

/// Run a generator for a disjoint range of the synthetic participants.
pub fn generator() -> ResultBox<()> {
    let run = Run::parse(std::env::args().skip(1))?;
    run.runtime()?.block_on(participant::generate(run))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(s: &str) -> ResultBox<Run> {
        Run::parse(s.split_whitespace().map(str::to_owned))
    }
    #[test]
    fn bounds_and_lab_scope_are_explicit() {
        let valid = "127.0.0.1:3000 20000 5 tickets";
        for bad in [
            "--count 0",
            "--count 20001",
            "--count 4 --offset 19997",
            "--sizes 8",
            "--sizes 513",
            "--burst 0",
            "--rate 11",
            "--timeout 0",
            "--unknown",
        ] {
            assert!(options(&format!("{valid} {bad}")).is_err());
        }
        assert!(options("192.0.2.1:1234 1000 5 tickets --private-lab").is_err());
        assert!(options("10.0.0.1:1234 1000 5 tickets").is_err());
        assert!(options(&format!("{valid} --offset 10000 --count 10000 --rate 5")).is_ok());
    }
}
