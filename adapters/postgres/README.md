# comfort-adapter-postgres

Async PostgreSQL persistence and deadlock-free double-entry economy adapter for **Comfort Framework**.

Part of [Comfort Framework](https://github.com/YanIanZ/Comfort), an independent, lightweight, memory-safe multiplayer game server framework and SDK written in Rust.

## What's inside

- **Async**: `tokio-postgres` + `tokio-postgres-rustls`; TLS is **required** for remote traffic (custom CA roots supported), DSN redacted in debug output.
- **Deadlock-free**: deterministic account lock ordering (`ordered_lock_pair`) eliminates AB/BA row-lock deadlocks on concurrent transfers.
- **Bounded**: query concurrency semaphore, per-statement deadlines, parameterized queries only.
- **Idempotent ledger**: double-entry credit/debit with `IdempotencyKey` replay; compare-and-swap `KeyValueStore` with `VersionToken`.
- **Reconnect verified**: backend termination (`pg_terminate_backend`) and forced process kill are exercised by the test suite.

## Usage

Enable via the `comfort` facade:

```toml
[dependencies]
comfort = { version = "1.1.1", features = ["postgres"] }
```

Or directly:

```toml
[dependencies]
comfort-adapter-postgres = "1.1.1"
```

## Part of Comfort Framework

Implements `comfort-storage` contracts. Exposed as `comfort::adapters::postgres` behind the `postgres` feature (in `extended`).

## License

A2NC 1.0 for covered portions (custom source-available). See [LICENSE](https://github.com/YanIanZ/Comfort/blob/main/LICENSE).
