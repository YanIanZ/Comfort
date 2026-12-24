# Troubleshooting

## `config_error`: `gateway.admin_bind must bind loopback`
**Cause**: `gateway.admin_bind` was set to `0.0.0.0` or a public LAN IP while `allow_non_loopback_admin` is `false`.
**Fix**: Keep `admin_bind = "127.0.0.1:9100"` and access metrics via local Prometheus agent or SSH tunnel. Only enable `allow_non_loopback_admin = true` inside an isolated private management VLAN with strict firewall ACLs.

## `tls_error`: `certificate and private key mismatch` during `/admin/tls/reload`
**Cause**: `fullchain.pem` was updated before `privkey.pem` (or vice versa) during ACME deployment.
**Impact**: Zero outage—`TlsCertManager` rejected the mismatched reload and kept serving the previous valid certificate.
**Fix**: Update both files atomically before invoking `/admin/tls/reload`.

## All Clients Show the Reverse Proxy's IP (`127.0.0.1`)
**Cause**: `gateway.trusted_proxies` is empty (secure default).
**Fix**: Add your reverse proxy's exact IP/CIDR (e.g. `trusted_proxies = ["127.0.0.1/32"]`) **only after** confirming external clients cannot connect directly to Comfort's upstream HTTP port.

## `413 Payload Too Large` or Disconnected TCP/WebSocket Clients
**Cause**: Client sent an HTTP body larger than `gateway.max_body_bytes` (`256 KiB` default), a WebSocket frame larger than `max_ws_frame_bytes` (`64 KiB` default), or an unmasked client WebSocket frame.
**Fix**: Compress payloads, chunk transfers, or raise the explicit bound in `comfort.toml` within validated limits.

## UDP / ENet `ClientHello` Gets No Response
**Cause**: Custom client sent a `ClientHello` shorter than `MIN_CLIENT_HELLO_BYTES` (`48` bytes). Comfort silently drops unpadded hellos to prevent UDP amplification attacks.
**Fix**: Pad `ClientHello` datagrams to at least `48` bytes (`EnetEndpoint::build_client_hello`).
