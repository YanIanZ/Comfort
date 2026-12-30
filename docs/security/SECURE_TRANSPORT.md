# Secure transport contract v1

Use TLS with server identity verification for login, WSS and ticket redemption.
Use TlsCertManager to validate replacements before swapping and monitor
CertificateMetadata::status_at. Fail closed on expiry. A peer capability bit
cannot establish encryption. Legacy TCP, UDP and ENet do not secure credentials.
Require authenticated encrypted links between services. Use spawn_mtls_gateway for private HTTP services with a dedicated client CA and build_mtls_client_config with the private server CA. Both require TLS 1.3. Replace the listener and drain old connections to rotate trust roots. Certificate membership alone cannot authorize a route. QUIC and DTLS remain unqualified. Do not fall back to plaintext.

AuthGuardVault accepts a trusted account and roles only after authentication.
For a game connection use issue_game_ticket over HTTPS. Service IDs are exact
case-sensitive ASCII (1–64 letters, digits, dots, hyphens or underscores).
The verifier supplies its own ID. Each session retains one pending ticket for
at most 30 seconds and never beyond parent expiry. A later issue replaces it.
The opaque ticket includes a linkable session locator and a random 256-bit
secret. Never log either. The vault keeps a SHA-256 digest of the secret.

Consumption checks audience, expiry and proof and removes the pending record
under the same lock. Invalid redemption does not consume a valid ticket.
Keep GameGrant bound to one server connection. Check verify_game_grant on
access or game_principal immediately before a trade. Rotation and logout
invalidate later checks. In-flight operations need transaction-level fencing
for stronger guarantees. Different processes cannot redeem independently.

Migration for HTTP listeners: provide an initialized TLS manager on any
non-loopback bind or when configuring HSTS or PEM paths. A reverse proxy
terminating TLS on the same host can forward to a loopback HTTP listener.
Management remains a separate listener. Keep it on loopback.
