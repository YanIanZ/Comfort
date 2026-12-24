# Deployment: Docker, systemd & Reverse Proxy (C8)

## Deployment Profiles

Comfort supports three primary deployment topologies:

### 1. Single-Process Embedded TLS (Simplest)
Comfort terminates TLS 1.3 directly on `public_bind` (`0.0.0.0:8443`), serves UDP/ENet gameplay on `0.0.0.0:17091`, persists state to local WAL SQLite (`/var/lib/comfort/world.sqlite3`), and exposes health/Prometheus metrics strictly on loopback (`127.0.0.1:9100`).

### 2. Behind a Trusted Reverse Proxy (`deploy/proxy/`)
Nginx (`deploy/proxy/nginx-https.conf`) or Caddy (`deploy/proxy/Caddyfile`) terminates public port `443` and forwards HTTP/WebSocket traffic over loopback.
- Set `trusted_proxies = ["127.0.0.1/32"]` in `comfort.toml`.
- Block external direct access to Comfort's upstream HTTP port in your host firewall so attackers cannot bypass the proxy and spoof `X-Forwarded-For`.
- **Critical UDP Note**: HTTP reverse proxies (`Nginx`, `Caddy`, standard HTTP CDN proxies) **do not** proxy or encrypt UDP/ENet gameplay port `17091/udp`. Game clients connect directly to UDP `17091` (or through a dedicated L4 UDP spectrum/scrubbing proxy).

### 3. Hardened Container or `systemd` Service
- **Docker**: `deploy/docker/Dockerfile` builds a multi-stage minimal image running as unprivileged UID `10001` with `read_only: true`, `cap_drop: [ALL]`, `no-new-privileges:true`, and loopback-bound port `127.0.0.1:9100:9100` in `deploy/docker/docker-compose.yml`. *(Container runtime build untested on local dev run; verified via Cargo locked build)*.
- **systemd**: `deploy/systemd/comfort-server.service` uses `LoadCredential=` for TLS keys, `ProtectSystem=strict`, `PrivateDevices=yes`, `MemoryDenyWriteExecute=yes`, and zero-downtime `ExecReload` via `/admin/tls/reload`. *(Linux systemd unit syntax provided as reference; untested on macOS host)*.
