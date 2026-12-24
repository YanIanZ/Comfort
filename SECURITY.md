# Security Policy

## Supported Versions

| Version | Supported          |
| ------- | ------------------ |
| 1.0.x   | :white_check_mark: |
| < 1.0.0 | :x:                |

## Reporting a Vulnerability

**Do not open public GitHub issues for suspected security vulnerabilities.**

Please report security issues privately using [GitHub Private Vulnerability Reporting](https://github.com/YanIanZ/Comfort/security/advisories/new) on `YanIanZ/Comfort`.

Include:
1. Affected crate(s), adapter(s), version, and feature flags.
2. Minimal reproduction configuration or proof-of-concept test (local only — never test against third-party or public infrastructure).
3. Impact assessment (denial of service, memory exhaustion, authentication bypass, TLS downgrade, privilege escalation, or sandbox escape).

### Response Targets
- **Initial acknowledgment**: Within 48 hours.
- **Triage & severity classification**: Within 5 business days.
- **Coordinated fix & advisory**: Scheduled based on severity, with credit to reporters unless anonymity is requested.

## Security Boundaries & Known Operational Limits

Comfort Framework provides robust **application-layer and transport-layer hardening**, including:
- `rustls` TLS 1.3 / TLS 1.2 termination with atomic certificate hot-reload and expiration monitoring (`comfort-security`, `comfort-adapter-http`).
- Strict header, body, WebSocket frame, deadline, and concurrency bounds (`comfort-adapter-http`).
- Trusted-proxy CIDR validation before honoring `X-Forwarded-For` / `Forwarded` headers.
- Bounded LRU+TTL per-IP, per-subnet (IPv4 `/24`, IPv6 `/64`), and per-session token-bucket rate limiting, pre-authentication admission budgets, stateless UDP handshake cookies against amplification/spoofing, and hysteresis-based overload shedding (`comfort-security::shield`, `comfort-adapter-enet`).
- Argon2id password hashing, HMAC-SHA256 / CSPRNG session tokens with rotation and revocation, and deny-by-default RBAC (`comfort-security::auth`).
- Capability-sandboxed scripting with instruction fuel and memory ceilings (`comfort-adapter-lua`).

### Important Limitations (Residual Risks)
1. **Volumetric Link Saturation**: No user-space or kernel-space host software can mitigate volumetric L3/L4 floods that saturate physical upstream NIC or ISP transit capacity. Production deployments facing volumetric DDoS require upstream network scrubbing (BGP/Anycast L3/L4 scrubbing or UDP proxy spectrum protection).
2. **HTTPS vs. UDP/ENet Encryption**: Enabling HTTPS (`comfort-adapter-http`) encrypts HTTP/WebSocket control-plane and gateway traffic only. It does **not** automatically encrypt raw UDP or ENet gameplay packets; UDP payload confidentiality/authenticity requires session-key AEAD framing or DTLS/QUIC at the transport layer.
3. **CDN HTTP Proxies**: Placing an HTTP CDN (e.g., Cloudflare HTTP proxy) in front of the HTTPS gateway protects HTTP/WebSocket ports only and does not protect direct UDP gameplay ports unless a dedicated UDP proxy/scrubbing service and host firewall origin restrictions are configured.
