use std::net::UdpSocket;
use std::process::Command;
use std::time::Duration;

use bytes::Bytes;
use comfort_adapter_enet::{EnetConfig, EnetEndpoint};

#[test]
#[ignore = "requires a local C compiler, pkg-config, and reference libenet"]
fn reference_enet_connect_uses_a_different_wire_protocol() {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("isolated probe listener");
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("probe deadline");
    let dir = std::env::temp_dir().join(format!("comfort-enet-reference-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("test directory");
    let executable = dir.join(if cfg!(windows) { "probe.exe" } else { "probe" });
    let flags = Command::new("pkg-config")
        .args(["--cflags", "--libs", "libenet"])
        .output()
        .expect("pkg-config");
    assert!(flags.status.success(), "libenet is required");
    let flags = std::str::from_utf8(&flags.stdout).expect("pkg-config output");
    let version = Command::new("pkg-config")
        .args(["--modversion", "libenet"])
        .output()
        .expect("libenet version");
    assert!(version.status.success());
    eprintln!(
        "libenet {}",
        String::from_utf8_lossy(&version.stdout).trim()
    );
    let compiled = Command::new("cc")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/enet_reference_probe.c"
        ))
        .args(flags.split_whitespace())
        .arg("-o")
        .arg(&executable)
        .status()
        .expect("compile reference client");
    assert!(compiled.success());
    let sent = Command::new(&executable)
        .arg(
            socket
                .local_addr()
                .expect("listener address")
                .port()
                .to_string(),
        )
        .status()
        .expect("run reference client");
    assert!(sent.success());
    let mut datagram = [0; 1200];
    let (len, from) = socket
        .recv_from(&mut datagram)
        .expect("reference CONNECT datagram");
    let mut endpoint = EnetEndpoint::with_secret(EnetConfig::default(), [42; 32]);
    let reference = endpoint.handle_datagram(from, Bytes::copy_from_slice(&datagram[..len]), 1000);
    assert!(reference.is_err());
    assert_eq!(endpoint.active_peers(), 0);
    assert!(endpoint.drain_outbound_datagrams().is_empty());

    endpoint
        .handle_datagram(from, EnetEndpoint::build_client_hello(1), 1000)
        .expect("same endpoint accepts a Comfort hello");
    assert_eq!(endpoint.drain_outbound_datagrams().len(), 1);
    std::fs::remove_dir_all(dir).expect("cleanup probe files");
}
