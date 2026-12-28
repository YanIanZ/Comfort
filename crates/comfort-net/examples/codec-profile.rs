#![forbid(unsafe_code)]
//! Isolate owned datagram decode and allocation pressure from network I/O.
//! Run with cargo run --release -p comfort-net --example codec-profile.

use bytes::{Bytes, BytesMut};
use comfort_net::{FrameCodec, WireFrame};
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let codec = FrameCodec::new(65_536);
    let frames = [
        WireFrame::new(1, Bytes::from_static(b"mv:124.5,88.0")).unwrap(),
        WireFrame::new(1, Bytes::from_static(b"mv:125.0,88.0")).unwrap(),
        WireFrame::new(2, Bytes::from_static(b"act:swing")).unwrap(),
        WireFrame::new(3, Bytes::from_static(b"ping:99812")).unwrap(),
    ];
    const ITERS: usize = 2_000_000;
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
