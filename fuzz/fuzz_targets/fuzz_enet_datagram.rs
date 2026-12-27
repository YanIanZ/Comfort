#![no_main]
use std::net::SocketAddr;

use bytes::Bytes;
use comfort_adapter_enet::{EnetConfig, EnetEndpoint};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut ep = EnetEndpoint::with_secret(EnetConfig::default(), [0x42; 32]);
    let peer: SocketAddr = ([203, 0, 113, 5], 40000).into();
    let packet = Bytes::copy_from_slice(data);
    let _ = ep.handle_datagram(peer, packet.clone(), 1_000_000);
    let replies = ep.drain_outbound_datagrams();
    assert!(replies.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() <= data.len());
    let hello = EnetEndpoint::build_client_hello(1);
    ep.handle_datagram(peer, hello, 1_000_000).unwrap();
    let challenge = ep.drain_outbound_datagrams().pop().unwrap().1;
    let confirm = EnetEndpoint::build_connect_confirm_from_challenge(&challenge).unwrap();
    ep.handle_datagram(peer, confirm, 1_000_000).unwrap();
    let _ = ep.handle_datagram(peer, packet.clone(), 1_000_001);
    let _ = ep.handle_datagram(peer, packet, 1_000_002);
    ep.tick_maintenance(1_000_003);
    assert!(ep.active_peers() <= 1);
});
