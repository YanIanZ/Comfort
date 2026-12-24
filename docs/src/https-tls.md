# HTTPS, TLS Hot-Reload & ACME (S1)

## `rustls` Configuration (`TlsCertManager`)

Comfort uses `rustls` (`ring` cryptographic backend) with zero OpenSSL dependency:
- **Protocol Versions**. TLS 1.3 is the default. Enable compatibility with TLS 1.2 clients by setting `gateway.allow_tls12 = true`.
- **Client Verification**: `build_secure_client_config` loads Mozilla `webpki-roots` (plus optional custom CA PEMs for staging tests) with mandatory SAN/hostname verification. Insecure certificate-verification bypasses do not exist in the codebase.

## Atomic Zero-Downtime Certificate Reload

`TlsCertManager` implements `rustls::server::ResolvesServerCert`:
1. `reload_from_pem_files(cert_path, key_path)` parses the new PEM chain and private key, verifies X.509 DER structure (`x509-parser`), and calls `CertifiedKey::keys_match()`.
2. If the new key is corrupt or mismatched, the reload returns `Err(ErrorKind::Tls)` and **leaves the currently active certificate untouched**.
3. On validation success, the active `Arc<CertifiedKey>` swaps atomically and increments `reload_generation` without dropping active connections.
4. Remaining validity until the earliest configured certificate expiry is exported via `comfort_tls_expiry_remaining_seconds` on `/metrics` and classified via `CertExpiryStatus` (`Healthy`, `Warning` <30d, `Critical` <7d, `ExpiredOrNotYetValid`).

Register named certificates through `TlsCertManager::set_domain_certificate`. The manager validates each leaf against its DNS name and supports up to 128 named slots. The original certificate serves as the fallback. Calling the same method again replaces that domain's certificate for future TLS connections.

Keep PEM files in a directory writable by the server operator or the certificate renewal process. File-backed TLS uses regular files with limits of 256 KiB for the certificate chain and 32 KiB for the private key. The PEM file reader clears its buffers when they are released.

## ACME HTTP-01 & TLS-ALPN-01 Support (`AcmeChallengeStore`)

`TlsCertManager::acme_store()` exposes challenge responders for an external ACME client. Run account registration, order validation, issuance and renewal through an ACME client until Comfort implements and qualifies those operations.
- **HTTP-01**: `acme.register_http01(token, key_authorization, ttl_secs)` automatically serves `GET /.well-known/acme-challenge/<token>` from `comfort-adapter-http` with bounded 256-entry capacity and TTL expiry.
- **TLS-ALPN-01 (RFC 8737)**: `acme.register_tls_alpn01(domain, key_authorization, ttl_secs)` generates an ephemeral X.509 certificate containing the critical `id-pe-acmeIdentifier` (`1.3.6.1.5.5.7.1.31`) SHA-256 extension and serves it exclusively when `ClientHello` negotiates ALPN `acme-tls/1`.

## HSTS Policy

`Strict-Transport-Security: max-age=31536000; includeSubDomains` is emitted **only** when TLS is active and `gateway.enable_hsts = true` (enable only after verifying production certificate renewal).
