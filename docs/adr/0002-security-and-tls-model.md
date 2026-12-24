# ADR 0002: Security, TLS, and Management Plane Isolation

- **Status**: Accepted
- **Date**: 2026-12-24

## Context
Game servers increasingly expose HTTPS endpoints (login/session bootstrap, asset metadata, webhooks, WebSockets, health/metrics) alongside UDP/TCP game transports. Common vulnerabilities include OpenSSL memory bugs, stale certificates after renewal, spoofed `X-Forwarded-For` headers bypassing IP rate limits, and admin APIs accidentally bound to `0.0.0.0`.

## Decision
1. **TLS Stack**: Use `rustls` (backed by `ring`) with TLS 1.3 preferred and optional TLS 1.2 compatibility. Disallow insecure client certificate verification bypasses.
2. **Atomic Certificate Reload**: Store active `CertifiedKey` inside a custom `ResolvesServerCert` implementation backed by atomic pointer/read-optimized lock swap, validating PEM chain + private key match and parsing X.509 `notAfter` expiry timestamps before swapping.
3. **ACME Integration**: Provide a built-in HTTP-01 (`/.well-known/acme-challenge/<token>`) and TLS-ALPN-01 (`acme-tls/1`) challenge responder state machine compatible with standard ACME renewal workflows and staging servers.
4. **Trusted Proxy Sanitization**: Ignore `X-Forwarded-For` and `Forwarded` headers unless the immediate peer socket IP matches an explicitly configured trusted proxy CIDR allowlist.
5. **Admin Plane Isolation**: Bind management, metrics, and administrative endpoints to loopback (`127.0.0.1` / `::1`) by default and enforce deny-by-default RBAC permissions distinct from gameplay session tokens.

## Consequences
- Certificate renewals occur with zero dropped connections.
- Direct untrusted clients cannot spoof source IPs to evade rate limiters.
- Transport documentation explicitly distinguishes HTTPS protection from UDP/ENet traffic.
