//! S4 Comfort Firewall: Safe dry-run Linux `nftables` ruleset planner with rollback scripts
//! and cross-platform application-level temporary blocklist fallback.
//!
//! **Safety invariant**: Comfort NEVER modifies host kernel firewall rules automatically.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;

use comfort_core::{ComfortError, ComfortResult};

use crate::proxy::{canonicalize_ip, IpCidr};

/// Specification for generating a least-privilege Linux `nftables` protection table.
#[derive(Clone, Debug)]
pub struct NftablesPlanSpec {
    /// Dedicated table name isolated from system firewall tables (`comfort_shield`).
    pub table_name: String,
    /// Public HTTPS port.
    pub https_port: u16,
    /// Public UDP/ENet game port.
    pub udp_game_port: u16,
    /// Loopback admin port (explicitly blocked on non-loopback interfaces!).
    pub admin_port: u16,
    /// Optional upstream HTTP CDN/proxy origin allowlist CIDRs (when empty, direct HTTPS allowed).
    pub https_allowed_origin_cidrs: Vec<String>,
    /// Temporary dynamic blocklist timeout in seconds (never permanent blanket bans).
    pub dynamic_block_ttl_secs: u32,
}

impl Default for NftablesPlanSpec {
    fn default() -> Self {
        Self {
            table_name: "comfort_shield".into(),
            https_port: 8443,
            udp_game_port: 17091,
            admin_port: 9100,
            https_allowed_origin_cidrs: Vec::new(),
            dynamic_block_ttl_secs: 300,
        }
    }
}

/// Generated dry-run `nftables` apply & rollback artifacts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NftablesPlan {
    /// Atomic `nft -f` script to create/replace ONLY the isolated `inet comfort_shield` table.
    pub apply_script: String,
    /// Safe one-command rollback script (`delete table inet comfort_shield`).
    pub rollback_script: String,
    /// True because Comfort strictly emits dry-run plans for operator review (`nft -c -f`).
    pub dry_run_only: bool,
}

/// Generates auditable Linux `nftables` scripts without executing privileged commands.
#[derive(Debug)]
pub struct FirewallPlanner;

impl FirewallPlanner {
    /// Validates `spec` and produces atomic `apply_script` and `rollback_script` artifacts.
    pub fn generate_nftables_plan(spec: &NftablesPlanSpec) -> ComfortResult<NftablesPlan> {
        if spec.table_name.is_empty()
            || !spec
                .table_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(ComfortError::config("invalid nftables table_name"));
        }
        if spec.dynamic_block_ttl_secs < 10 || spec.dynamic_block_ttl_secs > 86_400 {
            return Err(ComfortError::config(
                "dynamic_block_ttl_secs must be 10..=86400 (permanent bans disallowed)",
            ));
        }
        if spec.https_allowed_origin_cidrs.len() > 256 {
            return Err(ComfortError::config(
                "HTTPS origin allowlist exceeds 256 CIDRs",
            ));
        }
        let mut origin_v4 = Vec::new();
        let mut origin_v6 = Vec::new();
        for raw in &spec.https_allowed_origin_cidrs {
            match IpCidr::parse(raw)? {
                IpCidr::V4 { network, mask } => {
                    origin_v4.push(format!("{}/{}", Ipv4Addr::from(network), mask.count_ones()));
                }
                IpCidr::V6 { network, mask } => {
                    origin_v6.push(format!("{}/{}", Ipv6Addr::from(network), mask.count_ones()));
                }
            }
        }

        let port = spec.https_port;
        let mut origin_rule = String::new();
        for (family, origins) in [("ip", origin_v4), ("ip6", origin_v6)] {
            if !origins.is_empty() {
                let _ = writeln!(
                    origin_rule,
                    "        tcp dport {port} {family} saddr {{ {} }} accept",
                    origins.join(", ")
                );
            }
        }
        if origin_rule.is_empty() {
            let _ = write!(origin_rule, "        tcp dport {port} accept");
        } else {
            let _ = write!(origin_rule, "        tcp dport {port} drop");
        }

        let t = &spec.table_name;
        let ttl = spec.dynamic_block_ttl_secs;
        let apply_script = format!(
            "# Comfort Firewall Dry-Run Artifact (Verify with: sudo nft -c -f comfort-shield.nft)\n\
             table inet {t}\n\
             delete table inet {t}\n\
             table inet {t} {{\n\
             \x20   set temp_block_v4 {{\n\
             \x20       type ipv4_addr\n\
             \x20       size 16384\n\
             \x20       flags timeout\n\
             \x20       timeout {ttl}s\n\
             \x20   }}\n\
             \x20   set temp_block_v6 {{\n\
             \x20       type ipv6_addr\n\
             \x20       size 16384\n\
             \x20       flags timeout\n\
             \x20       timeout {ttl}s\n\
             \x20   }}\n\
             \x20   chain input {{\n\
             \x20       type filter hook input priority -10; policy accept;\n\
             \x20       iif \"lo\" accept\n\
             \x20       tcp dport {admin} iif != \"lo\" drop\n\
             \x20       ip saddr @temp_block_v4 drop\n\
             \x20       ip6 saddr @temp_block_v6 drop\n\
             {origin_rule}\n\
             \x20       udp dport {udp} accept\n\
             \x20   }}\n\
             }}\n",
            admin = spec.admin_port,
            udp = spec.udp_game_port,
        );

        let rollback_script = format!(
            "# Safe rollback: removes ONLY Comfort's isolated table without touching SSH or host rules\n\
             delete table inet {t}\n"
        );

        Ok(NftablesPlan {
            apply_script,
            rollback_script,
            dry_run_only: true,
        })
    }
}

/// Cross-platform in-process temporary blocklist fallback (used on macOS, Windows, and non-root containers).
#[derive(Debug)]
pub struct AppFirewallFallback {
    capacity: usize,
    entries: Mutex<HashMap<IpAddr, u64>>,
}

impl AppFirewallFallback {
    /// Creates a bounded temporary blocklist (`max_entries`).
    pub fn new(max_entries: usize) -> Self {
        Self {
            capacity: max_entries.max(64),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Temporarily blocks `ip` for `ttl_ms` (capped at 1 hour to prevent accidental permanent lockouts).
    pub fn block_temporarily(&self, ip: IpAddr, ttl_ms: u64, now_ms: u64) {
        let ip = canonicalize_ip(ip);
        let capped_ttl = ttl_ms.clamp(1_000, 3_600_000);
        let mut guard = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.retain(|_, &mut exp| exp > now_ms);
        if guard.len() >= self.capacity {
            if let Some(&oldest_ip) = guard.iter().min_by_key(|(_, &exp)| exp).map(|(k, _)| k) {
                guard.remove(&oldest_ip);
            }
        }
        guard.insert(ip, now_ms.saturating_add(capped_ttl));
    }

    /// Removes `ip` immediately (operator rollback/unblock).
    pub fn unblock(&self, ip: IpAddr) -> bool {
        let ip = canonicalize_ip(ip);
        let mut guard = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.remove(&ip).is_some()
    }

    /// Clears all temporary blocks immediately.
    pub fn clear_all(&self) {
        let mut guard = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.clear();
    }

    /// Checks if `ip` is currently blocked at `now_ms`.
    pub fn is_blocked(&self, ip: IpAddr, now_ms: u64) -> bool {
        let ip = canonicalize_ip(ip);
        let mut guard = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(&exp) = guard.get(&ip) {
            if exp > now_ms {
                return true;
            }
            guard.remove(&ip);
        }
        false
    }
}
