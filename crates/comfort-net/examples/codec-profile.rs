#![forbid(unsafe_code)]
//! Isolate owned datagram decode and allocation pressure from network I/O.
//! Run with cargo run --release -p comfort-net --example codec-profile.
//! Append -- --pooled 1 or -- --pooled 4 for the UDP receive buffer path.

use bytes::{Bytes, BytesMut};
use comfort_core::TransportConfig;
use comfort_net::{FrameCodec, TransportHub, WireFrame};
use std::hint::black_box;
use std::time::Instant;

const ITERS: usize = 2_000_000;

fn main() {
    let codec = FrameCodec::new(65_536);
    let frames = [
        WireFrame::new(1, Bytes::from_static(b"mv:124.5,88.0")).unwrap(),
        WireFrame::new(1, Bytes::from_static(b"mv:125.0,88.0")).unwrap(),
        WireFrame::new(2, Bytes::from_static(b"act:swing")).unwrap(),
        WireFrame::new(3, Bytes::from_static(b"ping:99812")).unwrap(),
    ];
    let args = std::env::args().skip(1).take(3).collect::<Vec<_>>();
    match args.as_slice() {
        [] => {}
        [mode, count] if mode == "--pooled" && matches!(count.as_str(), "1" | "4") => {
            return pooled(&frames[..count.parse::<usize>().unwrap()]);
        }
        _ => panic!("usage: codec-profile [--pooled 1|4]"),
    }
    for count in [1, 4] {
        let mut packet = BytesMut::with_capacity(512);
        assert_eq!(
            codec
                .encode_batch(&frames[..count], 1200, &mut packet)
                .unwrap(),
            count
        );
        assert_eq!(
            &codec.decode_datagram(packet.clone().freeze()).unwrap()[..],
            &frames[..count]
        );
        let start = Instant::now();
        for _ in 0..ITERS {
            black_box(packet.clone().freeze());
        }
        let copy = start.elapsed().as_nanos();
        let start = Instant::now();
        for _ in 0..ITERS {
            let decoded = codec
                .decode_datagram(black_box(packet.clone().freeze()))
                .unwrap();
            black_box(decoded);
        }
        println!("{count},{copy},{}", start.elapsed().as_nanos());
    }
}

// Mirror spawn_udp_listener through decode, omitting socket and table work.
// The default bounded queue detaches payloads before the pool recycles.
fn pooled(frames: &[WireFrame]) {
    let hub = TransportHub::from_config(&TransportConfig::default(), 16);
    let pool = hub.buffer_pool();
    let codec = hub.codec();
    let mut packet = BytesMut::with_capacity(512);
    assert_eq!(
        codec.encode_batch(frames, 1200, &mut packet).unwrap(),
        frames.len()
    );
    let receive = || {
        let mut buf = pool.acquire();
        buf.extend_from_slice(&packet);
        let datagram = buf.split().freeze();
        let decoded = codec.decode_datagram(black_box(datagram)).unwrap();
        (buf, decoded)
    };
    let (buf, decoded) = receive();
    assert_eq!(decoded.as_slice(), frames);
    drop(decoded);
    pool.recycle(buf);
    let start = Instant::now();
    for _ in 0..ITERS {
        let (buf, decoded) = receive();
        drop(black_box(decoded));
        pool.recycle(buf);
    }
    let elapsed = start.elapsed().as_nanos();
    assert_eq!(pool.available(), 1);
    println!("{},{elapsed}", frames.len());
}
