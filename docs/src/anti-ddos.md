# Comfort Shield Anti-DDoS & Firewall (S3, S4)

## Multi-Tier Rate Limiting (`ShieldEngine`)

`ShieldEngine` protects pre-authentication and session endpoints without unbounded RAM growth:

1. **Global Pre-Auth Budget (`pre_auth_global_rps`)**: Caps total unauthenticated handshakes/logins per second.
2. **NAT & IPv6 Subnet Bucket (`per_subnet_rps`)**: Aggregates IPv4 `/24` and IPv6 `/64` prefixes so an attacker rotating IPv6 privacy addresses within a `/64` cannot bypass per-IP limits, while generous subnet burst budgets keep households/CGNAT carriers working cleanly.
3. **Per-IP Bucket (`per_ip_rps`)**: Bounds individual source IPs inside a fixed-capacity LRU+TTL table (`limiter_table_capacity`, `entry_ttl_ms`).
4. **Dedicated Authenticated Session Bucket**: Established players use `check_authenticated_session(session_id, ...)`, isolating legitimate players behind shared NAT from unauthenticated flood drops.
5. **Sliding 64-Packet Replay Window (`ReplayWindow`)**: Rejects duplicate or stale sequence numbers in O(1) bitmask operations.

## Hysteresis Overload Shedding & Operator Override

To prevent rapid flapping under load spikes, `ShieldEngine::update_utilization(pct)` uses dual watermarks:
- Enters `OverloadMode::SheddingPreAuth` when utilization `>= overload_enter_utilization_pct` (default `85%`).
- Remains in shedding mode until utilization drops `<= overload_exit_utilization_pct` (default `70%`).
- Operators can override via `POST /admin/shield/override` (`auto`, `force_normal`, `force_shed`) with `Permission::AdminShieldOverride`.

## Dry-Run Linux `nftables` Planner & App Fallback (`FirewallPlanner`)

Comfort **never** edits host kernel firewall tables automatically:
- `FirewallPlanner::generate_nftables_plan(&spec)` emits an isolated `table inet comfort_shield` script with expiring timeout sets (`timeout 300s` — never permanent blanket bans), non-loopback admin port drop rules (`tcp dport 9100 iif != "lo" drop`), and a one-line `rollback_script` (`delete table inet comfort_shield`) that leaves SSH and host firewall tables untouched.
- Verify syntax before applying on Linux *(host execution untested on macOS dev host)*:
  ```bash
  sudo nft -c -f comfort-shield.nft   # dry-run syntax check
  sudo nft -f comfort-shield.nft      # apply isolated table
  sudo nft delete table inet comfort_shield # instant rollback
  ```
- On macOS, Windows, and unprivileged containers, `AppFirewallFallback` provides an in-memory TTL-expiring temporary IP blocklist with `unblock(ip)` and `clear_all()` operator controls.
