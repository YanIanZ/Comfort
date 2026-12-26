# Configuration & Secrets

Comfort uses layered, strictly validated configuration (`ComfortConfig`):
1. Safe bounded defaults (`ComfortConfig::default()`).
2. TOML configuration file (`ComfortConfig::from_toml_str` / `ComfortConfig::load_from_path`).
3. Environment overrides (`COMFORT_SERVER_NAME`, `COMFORT_TCP_BIND`, `COMFORT_UDP_BIND`, `COMFORT_HTTPS_BIND`, `COMFORT_ADMIN_BIND`).
4. Invariant verification (`ComfortConfig::validate()`).

## Example `comfort.toml` (No Real Secrets)

```toml
server_name = "eu-central-01"

[engine]
tick_rate_hz = 20
max_commands_per_tick = 4096
shutdown_timeout_ms = 5000
log_buffer_capacity = 2048

[transport]
tcp_bind = "0.0.0.0:17091"
udp_bind = "0.0.0.0:17091"
max_connections = 2048
max_frame_bytes = 65536
session_queue_capacity = 128
fair_quantum_frames = 16
idle_timeout_ms = 30000

[gateway]
public_bind = "0.0.0.0:8443"
admin_bind = "127.0.0.1:9100"
allow_non_loopback_admin = false
max_header_bytes = 16384
max_headers = 64
max_body_bytes = 262144
max_ws_frame_bytes = 65536
max_concurrent_requests = 1024
handshake_timeout_ms = 5000
request_timeout_ms = 10000
idle_timeout_ms = 15000
enable_hsts = true
allow_tls12 = false
tls_cert_path = "/etc/comfort/tls/fullchain.pem"
tls_key_path = "/etc/comfort/tls/privkey.pem"
trusted_proxies = []
cors_allowed_origins = ["https://play.example.invalid"]
ws_allowed_origins = ["https://play.example.invalid"]

[shield]
limiter_table_capacity = 16384
entry_ttl_ms = 60000
per_ip_rps = 60
per_ip_burst = 120
per_subnet_rps = 300
per_subnet_burst = 600
pre_auth_global_rps = 500
max_connections_per_ip = 16
overload_enter_utilization_pct = 85
overload_exit_utilization_pct = 70

[world]
chunk_size = 16
default_width_chunks = 8
default_height_chunks = 4
interest_radius_chunks = 2
default_inventory_slots = 36

[storage]
backend = "sqlite"
path = "/var/lib/comfort/world.sqlite3"
max_pending_ops = 2048
```

## Loading Secrets Safely (`SecretValue`)

Never store database DSNs, signing keys, or admin passwords in TOML files. Use `comfort::security::auth::SecretValue`:
- `SecretValue::from_env_or_file("COMFORT_DB_PASSWORD")` checks `COMFORT_DB_PASSWORD_FILE` first (compatible with Docker Secrets, Kubernetes secret mounts, and systemd `LoadCredential=`), falling back to `COMFORT_DB_PASSWORD`.
- `Debug` and `Display` always render `[REDACTED]`, and memory is zeroed on `Drop`.

### Transport frame queue allowance

Each engine transport hub enforces a shared byte limit for its inbound and outbound frame
queues. Its default allowance is 256 bytes per configured session slot across
`max_connections × session_queue_capacity`, with room for at least one maximum-sized frame.
Each queued frame is charged for its payload and frame structure. The per-session frame
count and per-IP connection limits still apply.

Queued frames hold their own payload bytes, so a small frame cannot keep a larger receive
buffer in the queue. The budget is reclaimed when a frame is dequeued or its session is
removed. At capacity, transport backpressure counters record rejected frames. The same
allowance is used in the configuration admission estimate. Socket buffers, frames already
delivered to the application, and other process memory have separate lifetimes.

### Loading custom deployment limits

Applications that use custom values in `[resource_budget]` or override
`gateway.max_response_body_bytes`, `gateway.max_websocket_connections` or
`gateway.ws_allowed_origins` should
load the file with `DeploymentConfig::load_from_path`. Pass that configuration
to `ComfortEngine::from_deployment`. When starting a gateway, pass its
`gateway_limits` and `ws_allowed_origins` to `spawn_gateway_with_limits_and_origins`.
The existing `spawn_gateway_with_limits` constructor defaults to Origin-less native
clients only; browser clients require an explicitly configured allowlist. This preserves
the pre-RC.1 `GatewayConfig` field layout while retaining TOML support. Origin is not a
substitute for authentication.

Existing Rust applications can keep constructing `ComfortConfig` and
`GatewayConfig` with their original fields. The standard constructors use the
default resource limits. The legacy TOML loader reports an error when a file
sets custom deployment limits that require the deployment loader.
