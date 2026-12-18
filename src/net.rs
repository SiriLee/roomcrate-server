use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use ipnet::IpNet;

/// Normalize IPv4-mapped IPv6 addresses to IPv4.
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        IpAddr::V4(_) => ip,
    }
}

/// Apply the trusted-proxy rule to obtain the client address.
///
/// Forwarding headers are ignored unless the peer is inside `trusted`.
pub fn resolve_client_ip(peer: IpAddr, forwarded_for: Option<&str>, trusted: &[IpNet]) -> IpAddr {
    let peer = canonical_ip(peer);
    if trusted.is_empty() || !is_trusted(peer, trusted) {
        return peer;
    }
    let Some(header) = forwarded_for else {
        return peer;
    };
    let mut chain = Vec::new();
    for part in header.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return peer;
        }
        match part.parse::<IpAddr>() {
            Ok(ip) => chain.push(canonical_ip(ip)),
            Err(_) => return peer,
        }
    }
    if chain.is_empty() {
        return peer;
    }
    for candidate in chain.iter().rev() {
        if !is_trusted(*candidate, trusted) {
            return *candidate;
        }
    }
    chain[0]
}

pub fn is_trusted(ip: IpAddr, trusted: &[IpNet]) -> bool {
    let ip = canonical_ip(ip);
    trusted.iter().any(|network| network.contains(&ip))
}

pub fn ipv6_prefix_64(ip: Ipv6Addr) -> Ipv6Addr {
    let segments = ip.segments();
    Ipv6Addr::new(
        segments[0],
        segments[1],
        segments[2],
        segments[3],
        0,
        0,
        0,
        0,
    )
}

pub fn is_unspecified(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4 == Ipv4Addr::UNSPECIFIED,
        IpAddr::V6(v6) => v6 == Ipv6Addr::UNSPECIFIED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trusted(networks: &[&str]) -> Vec<IpNet> {
        networks
            .iter()
            .map(|network| network.parse().expect("cidr"))
            .collect()
    }

    #[test]
    fn forwarding_headers_are_ignored_without_trusted_proxies() {
        let peer: IpAddr = "192.168.1.20".parse().expect("ip");
        assert_eq!(resolve_client_ip(peer, Some("203.0.113.9"), &[]), peer);
    }

    #[test]
    fn forwarding_headers_are_ignored_from_untrusted_peers() {
        let peer: IpAddr = "192.168.1.20".parse().expect("ip");
        assert_eq!(
            resolve_client_ip(peer, Some("203.0.113.9"), &trusted(&["127.0.0.1/32"])),
            peer
        );
    }

    #[test]
    fn trusted_proxy_selects_rightmost_untrusted_address() {
        let peer: IpAddr = "127.0.0.1".parse().expect("ip");
        let header = "203.0.113.9, 127.0.0.1";
        assert_eq!(
            resolve_client_ip(peer, Some(header), &trusted(&["127.0.0.0/8"])),
            "203.0.113.9".parse::<IpAddr>().expect("ip")
        );
    }

    #[test]
    fn invalid_or_all_trusted_headers_fall_back_safely() {
        let peer: IpAddr = "127.0.0.1".parse().expect("ip");
        let trusted = trusted(&["127.0.0.0/8", "10.0.0.0/8"]);
        assert_eq!(resolve_client_ip(peer, Some("not-an-ip"), &trusted), peer);
        assert_eq!(
            resolve_client_ip(peer, Some("10.0.0.5, 127.0.0.1"), &trusted),
            "10.0.0.5".parse::<IpAddr>().expect("ip")
        );
    }

    #[test]
    fn ipv4_mapped_addresses_are_normalized() {
        let mapped: IpAddr = "::ffff:192.168.1.5".parse().expect("ip");
        assert_eq!(
            canonical_ip(mapped),
            "192.168.1.5".parse::<IpAddr>().expect("ip")
        );
    }
}
