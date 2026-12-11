//! Egress policy: SSRF-safe URL validation shared by HTTP, MCP, and connectors.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

use crate::WebGateError;

/// Egress policy for outbound retrieval.
#[derive(Clone, Debug, Default)]
pub struct EgressPolicy {
    /// When true, private/loopback/link-local destinations are allowed
    /// (operator opt-in for local sidecars such as Crawl4AI on loopback).
    pub allow_private_networks: bool,
}

/// DNS resolution seam so validation is deterministic in tests.
pub trait DnsResolver: Send + Sync {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, WebGateError>;
}

/// Resolves via the system resolver.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemDnsResolver;

impl DnsResolver for SystemDnsResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, WebGateError> {
        (host, 0)
            .to_socket_addrs()
            .map(|addrs| addrs.map(|addr| addr.ip()).collect())
            .map_err(|e| {
                WebGateError::InvalidRequest(format!("dns resolution failed for {host}: {e}"))
            })
    }
}

/// Validate a URL against the egress policy: scheme, literal IPs, and resolved
/// addresses. Rejects loopback, private, link-local, multicast, reserved, and
/// cloud-metadata destinations unless `allow_private_networks` is set.
pub fn validate_egress_url(
    raw: &str,
    policy: &EgressPolicy,
    resolver: &dyn DnsResolver,
) -> Result<(), WebGateError> {
    let url = url::Url::parse(raw.trim())
        .map_err(|e| WebGateError::InvalidRequest(format!("invalid url: {e}")))?;
    match url.scheme() {
        "http" | "https" => {}
        other => {
            return Err(WebGateError::PolicyDenied(format!(
                "scheme {other:?} is not allowed for egress"
            )));
        }
    }
    let host = url
        .host_str()
        .ok_or_else(|| WebGateError::InvalidRequest("url has no host".to_string()))?;

    // The url crate returns IPv6 literals with brackets; strip them for parsing.
    let host_bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = host_bare.parse::<IpAddr>() {
        return check_ip(ip, policy, host);
    }
    let addresses = resolver.resolve(host)?;
    if addresses.is_empty() {
        return Err(WebGateError::InvalidRequest(format!(
            "host {host} resolved to no addresses"
        )));
    }
    for ip in addresses {
        check_ip(ip, policy, host)?;
    }
    Ok(())
}

fn check_ip(ip: IpAddr, policy: &EgressPolicy, host: &str) -> Result<(), WebGateError> {
    if policy.allow_private_networks || is_public(ip) {
        return Ok(());
    }
    Err(WebGateError::PolicyDenied(format!(
        "destination {ip} for host {host} is not an allowed public address"
    )))
}

/// True when the address is globally routable and not a reserved/special-use range.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    match octets[0] {
        0 => false,                                          // "this" network
        10 => false,                                         // private
        127 => false,                                        // loopback
        169 if octets[1] == 254 => false, // link-local (incl. cloud metadata 169.254.169.254)
        172 if octets[1] >= 16 && octets[1] <= 31 => false, // private
        192 if octets[1] == 168 => false, // private
        192 if octets[1] == 0 && octets[2] == 0 => false, // IETF protocol assignments
        198 if octets[1] >= 18 && octets[1] <= 19 => false, // benchmarking
        198 if octets[1] == 51 && octets[2] == 100 => false, // documentation
        203 if octets[1] == 0 && octets[2] == 113 => false, // documentation
        100 if octets[1] >= 64 && octets[1] <= 127 => false, // shared address space (CGNAT)
        224..=239 => false,               // multicast
        240..=255 => false,               // reserved / broadcast
        _ => true,
    }
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if ip.is_loopback() || ip.is_unspecified() {
        return false;
    }
    if ip.is_multicast() {
        return false;
    }
    // Unique local addresses fc00::/7.
    if (ip.segments()[0] & 0xfe00) == 0xfc00 {
        return false;
    }
    // Link-local fe80::/10.
    if (ip.segments()[0] & 0xffc0) == 0xfe80 {
        return false;
    }
    // IPv4-mapped and IPv4-translated: validate the embedded v4 address.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    // Teredo and 6to4 embed public v4; treat 2002::/16 and 64:ff9b::/96 as
    // special-use and reject to stay conservative.
    let seg0 = ip.segments()[0];
    let special_use = seg0 == 0x2002 || (seg0 == 0x0064 && ip.segments()[1] == 0xff9b);
    !special_use
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeResolver(Vec<IpAddr>);

    impl DnsResolver for FakeResolver {
        fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, WebGateError> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn rejects_non_http_schemes() {
        let policy = EgressPolicy::default();
        let resolver = FakeResolver(vec![]);
        assert!(matches!(
            validate_egress_url("file:///etc/passwd", &policy, &resolver),
            Err(WebGateError::PolicyDenied(_))
        ));
        assert!(matches!(
            validate_egress_url("gopher://example.com", &policy, &resolver),
            Err(WebGateError::PolicyDenied(_))
        ));
    }

    #[test]
    fn rejects_literal_private_and_metadata_ips() {
        let policy = EgressPolicy::default();
        let resolver = FakeResolver(vec![]);
        for url in [
            "http://127.0.0.1:8080/admin",
            "http://10.0.0.5/",
            "http://172.16.0.1/",
            "http://192.168.1.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://[::1]/",
            "http://[fc00::1]/",
            "http://[fe80::1]/",
        ] {
            assert!(
                matches!(
                    validate_egress_url(url, &policy, &resolver),
                    Err(WebGateError::PolicyDenied(_))
                ),
                "expected denial for {url}"
            );
        }
    }

    #[test]
    fn allows_public_and_rejects_via_dns() {
        let policy = EgressPolicy::default();
        let ok = FakeResolver(vec![IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34))]);
        assert!(validate_egress_url("https://example.com/", &policy, &ok).is_ok());

        let bad = FakeResolver(vec![IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))]);
        assert!(matches!(
            validate_egress_url("https://rebind.example.com/", &policy, &bad),
            Err(WebGateError::PolicyDenied(_))
        ));
    }

    #[test]
    fn private_allowed_when_opted_in() {
        let policy = EgressPolicy {
            allow_private_networks: true,
        };
        let resolver = FakeResolver(vec![]);
        assert!(validate_egress_url("http://127.0.0.1:11235/", &policy, &resolver).is_ok());
    }

    #[test]
    fn ipv4_mapped_v6_is_checked() {
        assert!(!is_public(IpAddr::V6(Ipv6Addr::from_segments([
            0, 0, 0, 0, 0, 0xffff, 0x7f00, 0x0001
        ]))));
        assert!(is_public(IpAddr::V6(Ipv6Addr::from_segments([
            0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 1
        ]))));
    }
}
