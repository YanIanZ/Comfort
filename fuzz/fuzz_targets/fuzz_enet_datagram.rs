#![no_main]
use std::net::SocketAddr;

use bytes::Bytes;
use comfort_adapter_enet::{EnetConfig, EnetEndpoint};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut ep = EnetEndpoint::with_secret(EnetConfig::default(), [0x42; 32]);
    let peer: SocketAddr = ([203, 0, 113, 5], 40000).into();
    let _ = ep.handle_datagram(peer, Bytes::copy_from_slice(data), 1_000_000);
});
