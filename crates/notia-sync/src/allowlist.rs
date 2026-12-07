use std::net::IpAddr;

use crate::SyncError;

/// Remote addresses allowed to use the sync server. Empty allows every address.
#[derive(Clone, Debug, Default)]
pub struct IpAllowlist {
    rules: Vec<IpRule>,
}

impl IpAllowlist {
    pub fn parse<I, S>(entries: I) -> Result<Self, SyncError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut rules = Vec::new();
        for entry in entries {
            for text in entry.as_ref().split(',').map(str::trim) {
                if text.is_empty() {
                    continue;
                }
                let rule = parse_rule(text).ok_or_else(|| {
                    SyncError::new(format!(
                        "invalid IP allowlist entry `{text}`: use an exact IPv4 or IPv6 address, or CIDR such as 192.168.1.0/24"
                    ))
                })?;
                rules.push(rule);
            }
        }
        Ok(Self { rules })
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn allows(&self, ip: IpAddr) -> bool {
        self.rules.is_empty() || self.rules.iter().any(|rule| rule.matches(normalize(ip)))
    }
}

#[derive(Clone, Copy, Debug)]
enum IpRule {
    Exact(IpAddr),
    V4 { network: u32, prefix: u8 },
    V6 { network: u128, prefix: u8 },
}

impl IpRule {
    fn matches(&self, ip: IpAddr) -> bool {
        match (*self, ip) {
            (Self::Exact(expected), ip) => expected == ip,
            (Self::V4 { network, prefix }, IpAddr::V4(ip)) => {
                v4_bits_match(u32::from(ip), network, prefix)
            }
            (Self::V6 { network, prefix }, IpAddr::V6(ip)) => {
                v6_bits_match(u128::from(ip), network, prefix)
            }
            _ => false,
        }
    }
}

fn parse_rule(text: &str) -> Option<IpRule> {
    if let Ok(ip) = text.parse::<IpAddr>() {
        return Some(IpRule::Exact(normalize(ip)));
    }
    let (base, prefix) = text.split_once('/')?;
    if prefix.contains('/') || prefix.is_empty() {
        return None;
    }
    let prefix = prefix.parse::<u8>().ok()?;
    let ip = normalize(base.parse::<IpAddr>().ok()?);
    match ip {
        IpAddr::V4(ip) if prefix <= 32 => Some(IpRule::V4 {
            network: u32::from(ip),
            prefix,
        }),
        IpAddr::V6(ip) if prefix <= 128 => Some(IpRule::V6 {
            network: u128::from(ip),
            prefix,
        }),
        _ => None,
    }
}

fn normalize(ip: IpAddr) -> IpAddr {
    if let IpAddr::V6(ip6) = ip
        && let Some(ip4) = ip6.to_ipv4_mapped()
    {
        return IpAddr::V4(ip4);
    }
    ip
}

fn v4_bits_match(ip: u32, network: u32, prefix: u8) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    ip & mask == network & mask
}

fn v6_bits_match(ip: u128, network: u128, prefix: u8) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    ip & mask == network & mask
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allows(list: &IpAllowlist, ip: &str) -> bool {
        list.allows(ip.parse().unwrap())
    }

    #[test]
    fn empty_allows_every_address() {
        let list = IpAllowlist::parse(["", "  "]).unwrap();
        assert!(list.is_empty());
        assert!(allows(&list, "192.0.2.1"));
        assert!(allows(&list, "2001:db8::1"));
    }

    #[test]
    fn exact_ipv4_and_ipv6_match() {
        let list = IpAllowlist::parse(["192.0.2.10,2001:db8::10"]).unwrap();
        assert!(allows(&list, "192.0.2.10"));
        assert!(allows(&list, "2001:db8::10"));
        assert!(!allows(&list, "192.0.2.11"));
        assert!(!allows(&list, "2001:db8::11"));
    }

    #[test]
    fn ipv4_and_ipv6_cidrs_match_prefixes() {
        let list = IpAllowlist::parse(["192.0.2.0/24", "2001:db8::/32"]).unwrap();
        assert!(allows(&list, "192.0.2.10"));
        assert!(!allows(&list, "192.0.3.10"));
        assert!(allows(&list, "2001:db8:abcd::1"));
        assert!(!allows(&list, "2001:db9::1"));
    }

    #[test]
    fn ipv4_mapped_ipv6_matches_ipv4_rules() {
        let list = IpAllowlist::parse(["192.0.2.0/24"]).unwrap();
        assert!(allows(&list, "::ffff:192.0.2.10"));
    }

    #[test]
    fn malformed_entries_are_rejected() {
        for entry in [
            "192.0.2.1/33",
            "2001:db8::1/129",
            "example.com",
            "192.0.2.1/",
        ] {
            assert!(IpAllowlist::parse([entry]).is_err(), "{entry}");
        }
    }
}
