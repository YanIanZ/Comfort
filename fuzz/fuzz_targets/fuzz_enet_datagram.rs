#![no_main]
use std::net::SocketAddr;

use bytes::Bytes;
use comfort_adapter_enet::{EnetConfig, EnetEndpoint};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    check_challenge_window(data);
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

// Draining replies or rotating the sender must never restore the initial burst.
// Bound both work and replies independently of the input length.
fn check_challenge_window(data: &[u8]) {
    let Some((&rate_byte, times)) = data.split_first() else {
        return;
    };
    let rate = u32::from(rate_byte) + 1;
    let mut server = EnetEndpoint::with_secret(EnetConfig::default(), [0x42; 32])
        .with_challenge_rate_limit(rate, 2)
        .unwrap();
    let hello = EnetEndpoint::build_client_hello(7);
    let mut replies = 0u64;
    let mut latest = 0u64;
    for (i, &time) in times.iter().take(16).enumerate() {
        let addr = SocketAddr::from(([203, 0, 113, i as u8 + 1], 40000));
        let elapsed = u64::from(time) * 4;
        latest = latest.max(elapsed);
        let result = server.handle_datagram(addr, hello.clone(), 1000 + elapsed);
        let sent = server.drain_outbound_datagrams().len();
        if let Err(err) = &result {
            assert_eq!(err.code(), "rate_limited");
        }
        assert_eq!(sent, usize::from(result.is_ok()));
        replies += sent as u64;
        assert!(replies <= 2 + latest * u64::from(rate) / 1000);
        assert_eq!(server.active_peers(), 0);
    }
}
