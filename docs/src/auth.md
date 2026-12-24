# Authentication, RBAC & Secret Vault (S5)

## Argon2id Password Hashing (`PasswordVault`)

`PasswordVault` uses audited RustCrypto `argon2` (`Algorithm::Argon2id`, `Version::V0x13`) with 128-bit `OsRng` salts (default OWASP interactive profile: `19,456 KiB` memory, `2` iterations, `1` lane). Passwords are accepted as `&SecretValue` (`8..=256` bytes) and never logged.

## Session Tokens, Rotation & Revocation (`AuthGuardVault`)

- **Issuance (`issue_session`)**: Generates 256-bit `OsRng` nonces bound with HMAC-SHA256 tags (`cf1.<nonce>.<tag>`), storing only SHA-256 hashes of token IDs inside a bounded session map.
- **Constant-Time Verification (`authenticate`)**: Verifies HMAC tags using `subtle::ConstantTimeEq` and purges expired tokens automatically.
- **Session Rotation (`rotate_session`)**: Atomically revokes the presented token and issues a fresh token on privilege elevation or periodic refresh to prevent session fixation.
- **Emergency Revocation**: `revoke_token` invalidates one session; `revoke_all_for_account(account_id, now_ms)` terminates every active token for a compromised account.

## Deny-by-Default RBAC Separation

Gameplay roles and administrative roles are strictly isolated:

| Role | Granted Permissions |
|---|---|
| `Role::Player` | `GameplayConnect`, `GameplayTrade` (*zero admin access*) |
| `Role::Moderator` | `GameplayConnect`, `GameplayTrade`, `ModModerate` (*zero admin access*) |
| `Role::MetricsReader` | `AdminMetricsRead` (*read-only `/metrics` scraping*) |
| `Role::SecurityAdmin` | `AdminMetricsRead`, `AdminCertReload`, `AdminFirewallManage`, `AdminShieldOverride` |

All authentication failures and RBAC denials append redacted entries to `AuthGuardVault::recent_audits`.
