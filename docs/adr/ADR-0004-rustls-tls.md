# ADR-0004: rustls for TLS

Status: accepted

## Context

TLS is mandatory for HTTPS and optional for game transports.

## Decision

Use rustls (maintained, audited). TLS 1.3 preferred, TLS 1.2 where needed.
No OpenSSL dependency. Certificates are PEM with atomic reload.

## Consequences

- No C dependency for TLS.
- rustls supports TLS 1.3 and modern cipher suites.
- Some niche algorithms (certain legacy curves) are unsupported.
