//! Kubernetes' IP and CIDR libraries: `ip(string)`, `isIP(string)`,
//! `ip.isCanonical(string)`, `cidr(string)`, `isCIDR(string)` and the methods
//! on both types. Parsing follows Go's `net/netip` (no leading zeros in IPv4
//! octets, no IPv4 shorthand), plus Kubernetes' own rules: zones and
//! IPv4-mapped IPv6 addresses are rejected.
//!
//! Equality: Kubernetes compares IPs by address and CIDRs by address and
//! prefix length, without masking (`cidr("10.0.0.1/8") != cidr("10.0.0.0/8")`).
//! The derived `PartialEq` here does the same.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use super::goquote::{quote, quote_bytes};

/// An IP address as Kubernetes' CEL library holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ip(IpAddr);

/// A network in CIDR notation, as Kubernetes' CEL library holds it: the
/// address keeps the host bits it was written with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cidr {
    addr: IpAddr,
    bits: u8,
}

/// An address parsed like Go's `netip.ParseAddr`, with its zone.
pub(crate) struct ParsedAddr {
    pub(crate) addr: IpAddr,
    pub(crate) zone: Option<Vec<u8>>,
}

fn addr_error(input: &[u8], msg: &str, at: Option<&[u8]>) -> String {
    match at {
        Some(at) if !at.is_empty() => format!(
            "ParseAddr({}): {msg} (at {})",
            quote_bytes(input),
            quote_bytes(at)
        ),
        _ => format!("ParseAddr({}): {msg}", quote_bytes(input)),
    }
}

/// Go's `parseIPv4Fields` over `input[off..end]`.
fn parse_ipv4_fields(input: &[u8], off: usize, end: usize) -> Result<[u8; 4], String> {
    let s = &input[off..end];
    let mut fields = [0u8; 4];
    let mut val: u32 = 0;
    let mut pos = 0;
    let mut dig_len = 0;
    for (i, &c) in s.iter().enumerate() {
        if c.is_ascii_digit() {
            if dig_len == 1 && val == 0 {
                return Err(addr_error(
                    input,
                    "IPv4 field has octet with leading zero",
                    None,
                ));
            }
            val = val * 10 + u32::from(c - b'0');
            dig_len += 1;
            if val > 255 {
                return Err(addr_error(input, "IPv4 field has value >255", None));
            }
        } else if c == b'.' {
            if i == 0 || i == s.len() - 1 || s[i - 1] == b'.' {
                return Err(addr_error(
                    input,
                    "IPv4 field must have at least one digit",
                    Some(&s[i..]),
                ));
            }
            if pos == 3 {
                return Err(addr_error(input, "IPv4 address too long", None));
            }
            fields[pos] = val as u8;
            pos += 1;
            val = 0;
            dig_len = 0;
        } else {
            return Err(addr_error(input, "unexpected character", Some(&s[i..])));
        }
    }
    if pos < 3 {
        return Err(addr_error(input, "IPv4 address too short", None));
    }
    fields[3] = val as u8;
    Ok(fields)
}

/// Go's `parseIPv6`, which also reads an optional `%zone`.
fn parse_ipv6(input: &[u8]) -> Result<ParsedAddr, String> {
    let mut s = input;
    let mut zone = None;
    if let Some(i) = s.iter().position(|&c| c == b'%') {
        let z = &s[i + 1..];
        if z.is_empty() {
            return Err(addr_error(input, "zone must be a non-empty string", None));
        }
        zone = Some(z.to_vec());
        s = &s[..i];
    }
    let zone_len = zone.as_ref().map_or(0, |z| z.len() + 1);

    let mut ip = [0u8; 16];
    let mut ellipsis: Option<usize> = None;
    if s.starts_with(b"::") {
        ellipsis = Some(0);
        s = &s[2..];
        if s.is_empty() {
            return Ok(ParsedAddr {
                addr: IpAddr::V6(Ipv6Addr::UNSPECIFIED),
                zone,
            });
        }
    }

    let mut i = 0;
    while i < 16 {
        let mut off = 0;
        let mut acc: u32 = 0;
        while off < s.len() {
            let c = s[off];
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => break,
            };
            acc = (acc << 4) + u32::from(d);
            if off > 3 {
                return Err(addr_error(
                    input,
                    "each group must have 4 or less digits",
                    Some(s),
                ));
            }
            if acc > 0xffff {
                return Err(addr_error(input, "IPv6 field has value >=2^16", Some(s)));
            }
            off += 1;
        }
        if off == 0 {
            return Err(addr_error(
                input,
                "each colon-separated field must have at least one digit",
                Some(s),
            ));
        }

        if off < s.len() && s[off] == b'.' {
            if ellipsis.is_none() && i != 12 {
                return Err(addr_error(
                    input,
                    "embedded IPv4 address must replace the final 2 fields of the address",
                    Some(s),
                ));
            }
            if i + 4 > 16 {
                return Err(addr_error(
                    input,
                    "too many hex fields to fit an embedded IPv4 at the end of the address",
                    Some(s),
                ));
            }
            let end = input.len() - zone_len;
            let fields = parse_ipv4_fields(input, end - s.len(), end)?;
            ip[i..i + 4].copy_from_slice(&fields);
            s = b"";
            i += 4;
            break;
        }

        ip[i] = (acc >> 8) as u8;
        ip[i + 1] = acc as u8;
        i += 2;

        s = &s[off..];
        if s.is_empty() {
            break;
        }
        if s[0] != b':' {
            return Err(addr_error(
                input,
                "unexpected character, want colon",
                Some(s),
            ));
        } else if s.len() == 1 {
            return Err(addr_error(
                input,
                "colon must be followed by more characters",
                Some(s),
            ));
        }
        s = &s[1..];
        if s[0] == b':' {
            if ellipsis.is_some() {
                return Err(addr_error(input, "multiple :: in address", Some(s)));
            }
            ellipsis = Some(i);
            s = &s[1..];
            if s.is_empty() {
                break;
            }
        }
    }

    if !s.is_empty() {
        return Err(addr_error(input, "trailing garbage after address", Some(s)));
    }

    if i < 16 {
        let Some(e) = ellipsis else {
            return Err(addr_error(input, "address string too short", None));
        };
        let n = 16 - i;
        ip.copy_within(e..i, e + n);
        ip[e..e + n].fill(0);
    } else if ellipsis.is_some() {
        return Err(addr_error(
            input,
            "the :: must expand to at least one field of zeros",
            None,
        ));
    }
    Ok(ParsedAddr {
        addr: IpAddr::V6(Ipv6Addr::from(ip)),
        zone,
    })
}

/// Go's `netip.ParseAddr`, over bytes because URL hosts may hold any byte.
pub(crate) fn go_parse_addr(s: &[u8]) -> Result<ParsedAddr, String> {
    for &c in s {
        match c {
            b'.' => {
                let f = parse_ipv4_fields(s, 0, s.len())?;
                return Ok(ParsedAddr {
                    addr: IpAddr::V4(Ipv4Addr::from(f)),
                    zone: None,
                });
            }
            b':' => return parse_ipv6(s),
            b'%' => return Err(addr_error(s, "missing IPv6 address", None)),
            _ => {}
        }
    }
    Err(addr_error(s, "unable to parse IP", None))
}

fn is_4in6(addr: &IpAddr) -> bool {
    match addr {
        IpAddr::V4(_) => false,
        IpAddr::V6(v6) => {
            let o = v6.octets();
            o[..10].iter().all(|b| *b == 0) && o[10] == 0xff && o[11] == 0xff
        }
    }
}

/// Go's `Addr.String()`: dotted IPv4, or RFC 5952 IPv6 with the longest run
/// of two or more zero groups shortened to `::`.
fn go_addr_string(addr: &IpAddr) -> String {
    match addr {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            format!("{}.{}.{}.{}", o[0], o[1], o[2], o[3])
        }
        IpAddr::V6(v6) => {
            if is_4in6(addr) {
                let o = v6.octets();
                return format!("::ffff:{}.{}.{}.{}", o[12], o[13], o[14], o[15]);
            }
            let seg = v6.segments();
            let (mut zero_start, mut zero_end) = (255usize, 255usize);
            for i in 0..8 {
                let mut j = i;
                while j < 8 && seg[j] == 0 {
                    j += 1;
                }
                let l = j - i;
                if l >= 2 && l > zero_end - zero_start {
                    zero_start = i;
                    zero_end = j;
                }
            }
            let mut out = String::new();
            let mut i = 0;
            while i < 8 {
                if i == zero_start {
                    out.push_str("::");
                    i = zero_end;
                    if i >= 8 {
                        break;
                    }
                } else if i > 0 {
                    out.push(':');
                }
                out.push_str(&format!("{:x}", seg[i]));
                i += 1;
            }
            out
        }
    }
}

/// Kubernetes' `parseIPAddr`.
fn parse_ip_addr(raw: &str) -> Result<IpAddr, String> {
    let parsed = go_parse_addr(raw.as_bytes()).map_err(|e| {
        format!(
            "IP Address {} parse error during conversion from string: {e}",
            quote(raw)
        )
    })?;
    if parsed.zone.is_some() {
        return Err(format!(
            "IP address {} with zone value is not allowed",
            quote(raw)
        ));
    }
    if is_4in6(&parsed.addr) {
        return Err(format!(
            "IPv4-mapped IPv6 address {} is not allowed",
            quote(raw)
        ));
    }
    Ok(parsed.addr)
}

/// `isIP(string)`.
pub fn is_ip(s: &str) -> bool {
    parse_ip_addr(s).is_ok()
}

/// `ip.isCanonical(string)`: whether the string is the address's canonical
/// form, or the parse error.
pub fn ip_is_canonical(s: &str) -> Result<bool, String> {
    let addr = parse_ip_addr(s)?;
    Ok(go_addr_string(&addr) == s)
}

/// `isCIDR(string)`.
pub fn is_cidr(s: &str) -> bool {
    parse_cidr(s).is_ok()
}

fn bits_of(addr: &IpAddr) -> u32 {
    match addr {
        IpAddr::V4(_) => 32,
        IpAddr::V6(_) => 128,
    }
}

fn mask_addr(addr: &IpAddr, bits: u8) -> IpAddr {
    match addr {
        IpAddr::V4(v4) => {
            let v = u32::from(*v4);
            let mask = if bits == 0 {
                0
            } else {
                u32::MAX << (32 - u32::from(bits))
            };
            IpAddr::V4(Ipv4Addr::from(v & mask))
        }
        IpAddr::V6(v6) => {
            let v = u128::from(*v6);
            let mask = if bits == 0 {
                0
            } else {
                u128::MAX << (128 - u32::from(bits))
            };
            IpAddr::V6(Ipv6Addr::from(v & mask))
        }
    }
}

impl Ip {
    /// `ip(string)`.
    pub fn parse(s: &str) -> Result<Ip, String> {
        parse_ip_addr(s).map(Ip)
    }

    /// `family()`: 4 or 6.
    pub fn family(&self) -> i64 {
        match self.0 {
            IpAddr::V4(_) => 4,
            IpAddr::V6(_) => 6,
        }
    }

    /// `isUnspecified()`: `0.0.0.0` or `::`.
    pub fn is_unspecified(&self) -> bool {
        match self.0 {
            IpAddr::V4(v4) => v4 == Ipv4Addr::UNSPECIFIED,
            IpAddr::V6(v6) => v6 == Ipv6Addr::UNSPECIFIED,
        }
    }

    /// `isLoopback()`: `127.0.0.0/8` or `::1`.
    pub fn is_loopback(&self) -> bool {
        match self.0 {
            IpAddr::V4(v4) => v4.octets()[0] == 127,
            IpAddr::V6(v6) => v6 == Ipv6Addr::LOCALHOST,
        }
    }

    /// `isLinkLocalMulticast()`: `224.0.0.0/24` or `ff02::/16` (any flags).
    pub fn is_link_local_multicast(&self) -> bool {
        match self.0 {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                o[0] == 224 && o[1] == 0 && o[2] == 0
            }
            IpAddr::V6(v6) => v6.segments()[0] & 0xff0f == 0xff02,
        }
    }

    /// `isLinkLocalUnicast()`: `169.254.0.0/16` or `fe80::/10`.
    pub fn is_link_local_unicast(&self) -> bool {
        match self.0 {
            IpAddr::V4(v4) => {
                let o = v4.octets();
                o[0] == 169 && o[1] == 254
            }
            IpAddr::V6(v6) => v6.segments()[0] & 0xffc0 == 0xfe80,
        }
    }

    fn is_multicast(&self) -> bool {
        match self.0 {
            IpAddr::V4(v4) => v4.octets()[0] & 0xf0 == 0xe0,
            IpAddr::V6(v6) => v6.octets()[0] == 0xff,
        }
    }

    /// `isGlobalUnicast()`, as Go defines it: not unspecified, the IPv4
    /// broadcast address, loopback, multicast or link-local unicast. Private
    /// ranges count as global unicast.
    pub fn is_global_unicast(&self) -> bool {
        if let IpAddr::V4(v4) = self.0
            && (v4 == Ipv4Addr::UNSPECIFIED || v4 == Ipv4Addr::BROADCAST)
        {
            return false;
        }
        !self.is_unspecified()
            && !self.is_loopback()
            && !self.is_multicast()
            && !self.is_link_local_unicast()
    }
}

impl fmt::Display for Ip {
    /// The canonical form, as `string(ip)` returns it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&go_addr_string(&self.0))
    }
}

fn prefix_error(input: &str, msg: &str) -> String {
    format!("netip.ParsePrefix({}): {msg}", quote(input))
}

/// Go's `netip.ParsePrefix`.
fn go_parse_prefix(s: &str) -> Result<Cidr, String> {
    let Some(i) = s.rfind('/') else {
        return Err(prefix_error(s, "no '/'"));
    };
    let parsed = go_parse_addr(&s.as_bytes()[..i]).map_err(|e| prefix_error(s, &e))?;
    if matches!(parsed.addr, IpAddr::V6(_)) && parsed.zone.is_some() {
        return Err(prefix_error(s, "IPv6 zones cannot be present in a prefix"));
    }
    let bits_str = &s[i + 1..];
    let bad_bits = || prefix_error(s, &format!("bad bits after slash: {}", quote(bits_str)));
    let bb = bits_str.as_bytes();
    if bb.len() > 1 && !(b'1'..=b'9').contains(&bb[0]) {
        return Err(bad_bits());
    }
    if bb.is_empty() || !bb.iter().all(u8::is_ascii_digit) {
        return Err(bad_bits());
    }
    let bits: i64 = bits_str.parse().map_err(|_| bad_bits())?;
    if bits > i64::from(bits_of(&parsed.addr)) {
        return Err(prefix_error(s, "prefix length out of range"));
    }
    Ok(Cidr {
        addr: parsed.addr,
        bits: bits as u8,
    })
}

/// Kubernetes' `parseCIDR`.
fn parse_cidr(raw: &str) -> Result<Cidr, String> {
    let c = go_parse_prefix(raw)
        .map_err(|e| format!("network address parse error during conversion from string: {e}"))?;
    if is_4in6(&c.addr) {
        return Err(format!(
            "IPv4-mapped IPv6 address {} is not allowed",
            quote(raw)
        ));
    }
    Ok(c)
}

impl Cidr {
    /// `cidr(string)`. The error message repeats Kubernetes' prefix twice, as
    /// Kubernetes does.
    pub fn parse(s: &str) -> Result<Cidr, String> {
        parse_cidr(s)
            .map_err(|e| format!("network address parse error during conversion from string: {e}"))
    }

    /// `ip()`: the address as written, host bits included.
    pub fn ip(&self) -> Ip {
        Ip(self.addr)
    }

    /// `prefixLength()`.
    pub fn prefix_length(&self) -> i64 {
        i64::from(self.bits)
    }

    /// `masked()`: the network with the host bits cleared.
    pub fn masked(&self) -> Cidr {
        Cidr {
            addr: mask_addr(&self.addr, self.bits),
            bits: self.bits,
        }
    }

    /// `containsIP(ip)`: false when the families differ.
    pub fn contains_ip(&self, ip: &Ip) -> bool {
        if bits_of(&self.addr) != bits_of(&ip.0) {
            return false;
        }
        mask_addr(&ip.0, self.bits) == mask_addr(&self.addr, self.bits)
    }

    /// `containsIP(string)`: parses the string with `ip()` first. When the
    /// string is not a valid IP, Kubernetes reports `no such overload`
    /// instead of the parse error, and so does this.
    pub fn contains_ip_str(&self, ip: &str) -> Result<bool, String> {
        let ip = Ip::parse(ip).map_err(|_| "no such overload".to_owned())?;
        Ok(self.contains_ip(&ip))
    }

    /// `containsCIDR(cidr)`: whether `other` lies inside this network.
    pub fn contains_cidr(&self, other: &Cidr) -> bool {
        self.overlaps(other) && self.bits <= other.bits
    }

    /// `containsCIDR(string)`: parses the string with `cidr()` first.
    pub fn contains_cidr_str(&self, other: &str) -> Result<bool, String> {
        Ok(self.contains_cidr(&Cidr::parse(other)?))
    }

    /// Go's `Prefix.Overlaps`.
    fn overlaps(&self, o: &Cidr) -> bool {
        if self == o {
            return true;
        }
        if bits_of(&self.addr) != bits_of(&o.addr) {
            return false;
        }
        let min_bits = self.bits.min(o.bits);
        if min_bits == 0 {
            return true;
        }
        mask_addr(&self.addr, min_bits) == mask_addr(&o.addr, min_bits)
    }
}

impl fmt::Display for Cidr {
    /// `string(cidr)`: the address as written and the prefix length.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", go_addr_string(&self.addr), self.bits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ip {
        Ip::parse(s).unwrap()
    }

    fn cidr(s: &str) -> Cidr {
        Cidr::parse(s).unwrap()
    }

    #[test]
    fn parses_ips_like_go() {
        assert_eq!(ip("192.168.0.1").family(), 4);
        assert_eq!(ip("2001:DB8::1").to_string(), "2001:db8::1");
        assert_eq!(ip("::1.2.3.4").to_string(), "::102:304");
        assert_eq!(ip("1:0:0:1:0:0:0:1").to_string(), "1:0:0:1::1");
        assert_eq!(ip("1:0:0:1:0:0:1:1").to_string(), "1::1:0:0:1:1");
        assert_eq!(
            Ip::parse("01.2.3.4").unwrap_err(),
            "IP Address \"01.2.3.4\" parse error during conversion from string: \
             ParseAddr(\"01.2.3.4\"): IPv4 field has octet with leading zero"
        );
        assert_eq!(
            Ip::parse("1.2.3").unwrap_err(),
            "IP Address \"1.2.3\" parse error during conversion from string: \
             ParseAddr(\"1.2.3\"): IPv4 address too short"
        );
        assert_eq!(
            Ip::parse("1:2::3::4").unwrap_err(),
            "IP Address \"1:2::3::4\" parse error during conversion from string: \
             ParseAddr(\"1:2::3::4\"): multiple :: in address (at \":4\")"
        );
        assert!(!is_ip("localhost"));
        assert!(!is_ip(""));
    }

    #[test]
    fn rejects_mapped_addresses_and_zones() {
        assert_eq!(
            Ip::parse("::ffff:1.2.3.4").unwrap_err(),
            "IPv4-mapped IPv6 address \"::ffff:1.2.3.4\" is not allowed"
        );
        assert_eq!(
            Ip::parse("fe80::1%eth0").unwrap_err(),
            "IP address \"fe80::1%eth0\" with zone value is not allowed"
        );
        assert_eq!(
            ip_is_canonical("::ffff:1.2.3.4").unwrap_err(),
            "IPv4-mapped IPv6 address \"::ffff:1.2.3.4\" is not allowed"
        );
        assert!(!is_cidr("::ffff:1.2.3.4/120"));
    }

    #[test]
    fn classifies_addresses() {
        assert!(ip("0.0.0.0").is_unspecified());
        assert!(ip("::").is_unspecified());
        assert!(ip("127.0.0.2").is_loopback());
        assert!(ip("::1").is_loopback());
        assert!(ip("224.0.0.1").is_link_local_multicast());
        assert!(ip("ff32::1").is_link_local_multicast());
        assert!(ip("169.254.1.1").is_link_local_unicast());
        assert!(ip("fe80::1").is_link_local_unicast());
        assert!(ip("10.0.0.1").is_global_unicast());
        assert!(!ip("255.255.255.255").is_global_unicast());
        assert!(!ip("ff00::1").is_global_unicast());
    }

    #[test]
    fn canonical_form() {
        assert_eq!(ip_is_canonical("127.0.0.1"), Ok(true));
        assert_eq!(ip_is_canonical("2001:db8::1"), Ok(true));
        assert_eq!(ip_is_canonical("2001:DB8::1"), Ok(false));
        assert_eq!(ip_is_canonical("2001:db8:0:0:0:0:0:1"), Ok(false));
    }

    #[test]
    fn cidrs() {
        let c = cidr("10.0.0.1/8");
        assert_eq!(c.to_string(), "10.0.0.1/8");
        assert_eq!(c.ip().to_string(), "10.0.0.1");
        assert_eq!(c.prefix_length(), 8);
        assert_eq!(c.masked().to_string(), "10.0.0.0/8");
        assert_ne!(c, cidr("10.0.0.0/8"));
        assert_eq!(c.masked(), cidr("10.0.0.0/8"));
        assert_eq!(cidr("2001:db8::1/32").masked().to_string(), "2001:db8::/32");
        assert!(c.contains_ip(&ip("10.255.0.1")));
        assert!(!c.contains_ip(&ip("11.0.0.1")));
        assert!(!cidr("0.0.0.0/0").contains_ip(&ip("::1")));
        assert_eq!(c.contains_ip_str("10.1.2.3"), Ok(true));
        assert_eq!(
            c.contains_ip_str("10.0.0.0/16").unwrap_err(),
            "no such overload"
        );
        assert!(c.contains_cidr(&cidr("10.1.0.0/16")));
        assert!(!c.contains_cidr(&cidr("10.0.0.0/7")));
        assert!(!cidr("10.1.0.0/16").contains_cidr(&c));
        assert_eq!(c.contains_cidr_str("10.0.0.0/8"), Ok(true));
        assert_eq!(
            Cidr::parse("10.0.0.0/33").unwrap_err(),
            "network address parse error during conversion from string: \
             network address parse error during conversion from string: \
             netip.ParsePrefix(\"10.0.0.0/33\"): prefix length out of range"
        );
        assert_eq!(
            Cidr::parse("10.0.0.0/08").unwrap_err(),
            "network address parse error during conversion from string: \
             network address parse error during conversion from string: \
             netip.ParsePrefix(\"10.0.0.0/08\"): bad bits after slash: \"08\""
        );
        assert!(!is_cidr("10.0.0.0"));
        assert!(!is_cidr("fe80::1%eth0/64"));
    }
}
