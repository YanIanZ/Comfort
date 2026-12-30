# Service SDK v1

Use the HTTP adapter with a TlsCertManager, bounded GatewayLimits and exact
browser origins. For service clients use spawn_mtls_gateway with a dedicated
CA. Enforce permissions for each operation. Use AdminMetricsRead for metrics,
AdminCertReload for certificate replacement and AdminShieldOverride for
admission changes. Keep admin credentials out of gameplay and logs.

Pass canonical addresses from checked_client_ip only after rejecting duplicate
headers. Enforce check_endpoint with fixed numeric route IDs. Use Argon2id on
bounded blocking workers. Construct roles from server policy. Issue an opaque
ticket only after GameplayConnect. A separate server must use an authenticated
redemption call to the vault owner. Do not copy bearer sessions into game packets.
Use record_security for denied or failed operations without embedding identifiers.

Upgrade from 1.3 by removing unknown configuration fields, initializing TLS for
non-loopback HTTP, normalizing proxy chains and handling HTTP 400 or 429.
See [transport](SECURE_TRANSPORT.md) and the [local example](ARCHITECTURE.md).
