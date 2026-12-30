//! S2 Trusted Reverse-Proxy CIDR allowlist, spoof-resistant `X-Forwarded-For` / `Forwarded`
//! client IP extraction, and safe CORS policy evaluation.

use std::net::{IpAddr, Ipv6Addr};

use comfort_core::{ComfortError, ComfortResult};

/// Parsed IPv4 or IPv6 CIDR network block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpCidr {
    /// IPv4 network prefix (`0..=32`).
    V4 {
        /// Network base address (masked).
        network: u32,
        /// Subnet mask.
        mask: u32,
    },
    /// IPv6 network prefix (`0..=128`).
    V6 {
        /// Network base address (masked).
        network: u128,
        /// Subnet mask.
        mask: u128,
    },
}

impl IpCidr {
    /// Parses `"127.0.0.1/32"`, `"10.0.0.0/8"`, `"::1/128"`, or a bare host IP `"127.0.0.1"`.
    pub fn parse(raw: &str) -> ComfortResult<Self> {
        let trimmed = raw.trim();
        let (addr_part, prefix_opt) = match trimmed.split_once('/') {
            Some((a, p)) => (a.trim(), Some(p.trim())),
            None => (trimmed, None),
        };
        let ip: IpAddr = addr_part
            .parse()
            .map_err(|e| ComfortError::config(format!("invalid CIDR IP '{trimmed}': {e}")))?;

        match ip {
            IpAddr::V4(v4) => {
                let prefix: u8 = match prefix_opt {
                    Some(p) => p
                        .parse()
                        .map_err(|_| ComfortError::config("invalid IPv4 CIDR prefix"))?,
                    None => 32,
                };
                if prefix > 32 {
                    return Err(ComfortError::config("IPv4 CIDR prefix must be 0..=32"));
                }
                let mask = if prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - prefix)
                };
                Ok(Self::V4 {
                    network: u32::from(v4) & mask,
                    mask,
                })
            }
            IpAddr::V6(v6) => {
                let prefix: u8 = match prefix_opt {
                    Some(p) => p
                        .parse()
                        .map_err(|_| ComfortError::config("invalid IPv6 CIDR prefix"))?,
                    None => 128,
                };
                if prefix > 128 {
                    return Err(ComfortError::config("IPv6 CIDR prefix must be 0..=128"));
                }
                let mask = if prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - prefix)
                };
                Ok(Self::V6 {
                    network: u128::from(v6) & mask,
                    mask,
                })
            }
        }
    }

    /// Returns `true` if `ip` belongs to this CIDR range (unwrapping IPv4-mapped IPv6 addresses).
    pub fn contains(&self, ip: IpAddr) -> bool {
        let canonical = canonicalize_ip(ip);
        match (*self, canonical) {
            (Self::V4 { network, mask }, IpAddr::V4(v4)) => (u32::from(v4) & mask) == network,
            (Self::V6 { network, mask }, IpAddr::V6(v6)) => (u128::from(v6) & mask) == network,
            _ => false,
        }
    }
}

/// Normalizes IPv4-mapped IPv6 addresses (`::ffff:1.2.3.4`) into native `IpAddr::V4` so attackers
/// cannot evade IPv4 rate limits or CIDR checks via dual-stack sockets.
pub const fn canonicalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(v4) => IpAddr::V4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
    }
}

/// Allowlist of trusted reverse proxies permitted to supply client forwarding headers.
#[derive(Clone, Debug, Default)]
pub struct TrustedProxyPolicy {
    cidrs: Vec<IpCidr>,
}

impl TrustedProxyPolicy {
    /// Parses a list of CIDR strings. Empty list = trust NO proxy headers (direct socket IP only).
    pub fn from_cidr_strings(entries: &[String]) -> ComfortResult<Self> {
        let mut cidrs = Vec::with_capacity(entries.len());
        for s in entries {
            cidrs.push(IpCidr::parse(s)?);
        }
        Ok(Self { cidrs })
    }

    /// Returns `true` if `ip` is in the trusted reverse-proxy allowlist.
    pub fn is_trusted(&self, ip: IpAddr) -> bool {
        let ip = canonicalize_ip(ip);
        self.cidrs.iter().any(|c| c.contains(ip))
    }

    /// Extracts the authoritative client IP using right-to-left trusted-hop traversal.
    ///
    /// Security rule:
    /// 1. If `peer_ip` is NOT trusted, `x_forwarded_for` and `forwarded` are completely ignored.
    /// 2. If `peer_ip` IS trusted, walks hops from rightmost (closest to our proxy) to leftmost,
    ///    returning the first non-trusted valid IP so client-prepended fake `X-Forwarded-For` values
    ///    cannot spoof identity.
    pub fn resolve_client_ip(
        &self,
        peer_ip: IpAddr,
        x_forwarded_for: Option<&str>,
        rfc7239_forwarded: Option<&str>,
    ) -> IpAddr {
        self.checked_client_ip(peer_ip, x_forwarded_for, rfc7239_forwarded)
            .unwrap_or_else(|| canonicalize_ip(peer_ip))
    }

    /// Resolves the same chain as [Self::resolve_client_ip], returning `None`
    /// for ambiguous or malformed forwarding data from a trusted peer.
    /// Direct callers should reject repeated header lines before calling.
    ///
    /// ```
    /// use comfort_security::proxy::TrustedProxyPolicy;
    /// let policy = TrustedProxyPolicy::from_cidr_strings(&["10.0.0.0/8".into()]).unwrap();
    /// let peer = "10.0.0.1".parse().unwrap();
    /// assert_eq!(policy.checked_client_ip(peer, Some("bad"), None), None);
    /// ```
    pub fn checked_client_ip(
        &self,
        peer_ip: IpAddr,
        x_forwarded_for: Option<&str>,
        rfc7239_forwarded: Option<&str>,
    ) -> Option<IpAddr> {
        let peer_ip = canonicalize_ip(peer_ip);
        if !self.is_trusted(peer_ip) {
            return Some(peer_ip);
        }

        let chain = match (x_forwarded_for, rfc7239_forwarded) {
            (Some(value), None) | (None, Some(value)) => value,
            (None, None) => return Some(peer_ip),
            _ => return None,
        };
        // Refuse ambiguous or overlong chains. Never truncate the nearest hops.
        let mut client = None;
        for (index, hop) in chain.rsplit(',').enumerate() {
            if index >= 16 {
                return None;
            }
            let token = if x_forwarded_for.is_some() {
                hop
            } else {
                let mut address = None;
                for field in hop.split(';') {
                    let (name, value) = field.split_once('=')?;
                    let name = name.trim();
                    let value = value.trim();
                    // Support simple quoted values only. Never interpret a delimiter
                    // inside a quoted extension as a new identity parameter.
                    let inner = if let Some(rest) = value.strip_prefix('"') {
                        rest.strip_suffix('"')?
                    } else {
                        value
                    };
                    if name.is_empty()
                        || name.contains(['"', '\\'])
                        || inner.contains(['"', '\\'])
                        || value.is_empty()
                    {
                        return None;
                    }
                    if name.eq_ignore_ascii_case("for") && address.replace(value).is_some() {
                        return None;
                    }
                }
                address?
            };
            let candidate = canonicalize_ip(parse_forwarded_ip_token(token)?);
            if client.is_none() && !self.is_trusted(candidate) {
                client = Some(candidate);
            }
        }
        Some(client.unwrap_or(peer_ip))
    }
}

fn parse_forwarded_ip_token(raw: &str) -> Option<IpAddr> {
    let s = raw.trim();
    let s = if let Some(quoted) = s.strip_prefix('"') {
        quoted.strip_suffix('"')?
    } else {
        s
    };
    if let Some(host) = s.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return host.parse::<Ipv6Addr>().ok().map(IpAddr::V6);
    }
    s.parse()
        .ok()
        .or_else(|| s.parse::<std::net::SocketAddr>().ok().map(|addr| addr.ip()))
}

/// Safe-by-default Cross-Origin Resource Sharing (CORS) policy.
#[derive(Clone, Debug, Default)]
pub struct CorsPolicy {
    allowed_origins: Vec<String>,
}

impl CorsPolicy {
    /// Builds a CORS allowlist, rejecting insecure wildcard `"*"` entries.
    pub fn new(origins: Vec<String>) -> ComfortResult<Self> {
        for o in &origins {
            if o.trim() == "*" {
                return Err(ComfortError::config(
                    "wildcard '*' CORS origin is disallowed by secure gateway policy; list explicit origins",
                ));
            }
        }
        Ok(Self {
            allowed_origins: origins,
        })
    }

    /// Returns the echoed `Access-Control-Allow-Origin` header value if `request_origin` is explicitly allowed.
    pub fn evaluate_origin<'a>(&'a self, request_origin: &str) -> Option<&'a str> {
        self.allowed_origins
            .iter()
            .find(|o| o.eq_ignore_ascii_case(request_origin.trim()))
            .map(String::as_str)
    }
}

/// Safe-by-default WebSocket `Origin` validation policy.
///
/// Browsers always send `Origin` on WebSocket upgrades; non-browser clients (native
/// Comfort connections) typically do not. An empty allowlist rejects every upgrade with
/// an Origin header, including same-origin browser requests. Browser deployments must
/// list exact origins (scheme + host + optional port). Origin is not authentication.
#[derive(Clone, Debug, Default)]
pub struct WebSocketOriginPolicy {
    allowed_origins: Vec<String>,
}

impl WebSocketOriginPolicy {
    /// Builds a WebSocket Origin allowlist, rejecting insecure wildcard `"*"` entries.
    pub fn new(origins: Vec<String>) -> ComfortResult<Self> {
        for o in &origins {
            let origin = o.trim();
            if origin.is_empty() || origin.eq_ignore_ascii_case("null") || origin.contains('*') {
                return Err(ComfortError::config(
                    "empty, opaque or wildcard WebSocket origins are disallowed; list explicit origins",
                ));
            }
        }
        Ok(Self {
            allowed_origins: origins,
        })
    }

    /// Returns `true` when the upgrade may proceed.
    ///
    /// `None` (no `Origin` header) is accepted for native clients; a present `Origin`
    /// must match one allowlisted value exactly (case-insensitive, trimmed).
    pub fn allows(&self, request_origin: Option<&str>) -> bool {
        match request_origin {
            None => true,
            Some(origin) => self
                .allowed_origins
                .iter()
                .any(|o| o.trim().eq_ignore_ascii_case(origin.trim())),
        }
    }
}

#[cfg(test)]
mod ws_origin_tests {
    use super::*;

    #[test]
    fn empty_allowlist_accepts_native_and_rejects_browser_origins() {
        let policy = WebSocketOriginPolicy::new(Vec::new()).unwrap();
        assert!(policy.allows(None), "Origin-less native client must pass");
        assert!(!policy.allows(Some("https://evil.example")));
    }

    #[test]
    fn allowlisted_origin_matches_case_insensitively_and_trims() {
        let policy = WebSocketOriginPolicy::new(vec!["https://game.example".to_string()]).unwrap();
        assert!(policy.allows(Some("https://game.example")));
        assert!(policy.allows(Some("  HTTPS://GAME.EXAMPLE  ")));
        assert!(!policy.allows(Some("https://game.example.evil.tld")));
        assert!(!policy.allows(Some("http://game.example")));
    }

    #[test]
    fn wildcard_allowlist_is_rejected() {
        for invalid in ["*", "https://*.example", "null", ""] {
            assert!(WebSocketOriginPolicy::new(vec![invalid.to_owned()]).is_err());
        }
    }
}
