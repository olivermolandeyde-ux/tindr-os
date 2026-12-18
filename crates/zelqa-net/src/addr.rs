// SPDX-License-Identifier: Apache-2.0
//! Link-layer and network-layer addresses, socket addresses and checksums.

use core::fmt;
use core::str::FromStr;

use crate::NetError;

/// A 48-bit Ethernet address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MacAddr(pub [u8; 6]);

impl MacAddr {
    /// The all-ones broadcast address.
    pub const BROADCAST: MacAddr = MacAddr([0xff; 6]);
    /// The all-zeroes address (unknown or unset).
    pub const ZERO: MacAddr = MacAddr([0; 6]);

    /// Builds an address from six bytes.
    pub const fn new(bytes: [u8; 6]) -> Self {
        MacAddr(bytes)
    }

    /// True for the broadcast address.
    pub fn is_broadcast(&self) -> bool {
        self.0 == [0xff; 6]
    }

    /// True for group (multicast) addresses: the low bit of the first byte.
    pub fn is_multicast(&self) -> bool {
        self.0[0] & 1 != 0
    }
}

impl fmt::Display for MacAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = &self.0;
        write!(
            f,
            "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            b[0], b[1], b[2], b[3], b[4], b[5]
        )
    }
}

impl FromStr for MacAddr {
    type Err = NetError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut out = [0u8; 6];
        let mut parts = s.split(':');
        for slot in &mut out {
            let p = parts.next().ok_or(NetError::BadAddress)?;
            if p.len() != 2 || !p.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(NetError::BadAddress);
            }
            *slot = u8::from_str_radix(p, 16).map_err(|_| NetError::BadAddress)?;
        }
        if parts.next().is_some() {
            return Err(NetError::BadAddress);
        }
        Ok(MacAddr(out))
    }
}

/// An IPv4 address in network byte order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Ipv4Addr(pub [u8; 4]);

impl Ipv4Addr {
    /// The unspecified address `0.0.0.0`.
    pub const UNSPECIFIED: Ipv4Addr = Ipv4Addr([0; 4]);
    /// Limited broadcast `255.255.255.255`.
    pub const BROADCAST: Ipv4Addr = Ipv4Addr([255; 4]);

    /// Builds an address from four octets.
    pub const fn new(a: u8, b: u8, c: u8, d: u8) -> Self {
        Ipv4Addr([a, b, c, d])
    }

    /// The four octets.
    pub const fn octets(&self) -> [u8; 4] {
        self.0
    }

    /// True for `0.0.0.0`.
    pub fn is_unspecified(&self) -> bool {
        self.0 == [0; 4]
    }

    /// True for `255.255.255.255`.
    pub fn is_broadcast(&self) -> bool {
        self.0 == [255; 4]
    }

    /// True for class-D multicast addresses (`224.0.0.0/4`).
    pub fn is_multicast(&self) -> bool {
        self.0[0] & 0xf0 == 0xe0
    }

    /// The address as a host-order `u32` (first octet in the top eight bits).
    pub const fn to_u32(self) -> u32 {
        u32::from_be_bytes(self.0)
    }

    /// Builds an address from a host-order `u32`.
    pub const fn from_u32(v: u32) -> Self {
        Ipv4Addr(v.to_be_bytes())
    }
}

impl fmt::Display for Ipv4Addr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}.{}", self.0[0], self.0[1], self.0[2], self.0[3])
    }
}

impl FromStr for Ipv4Addr {
    type Err = NetError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut out = [0u8; 4];
        let mut parts = s.split('.');
        for slot in &mut out {
            let p = parts.next().ok_or(NetError::BadAddress)?;
            if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(NetError::BadAddress);
            }
            let v: u16 = p.parse().map_err(|_| NetError::BadAddress)?;
            if v > 255 {
                return Err(NetError::BadAddress);
            }
            *slot = v as u8;
        }
        if parts.next().is_some() {
            return Err(NetError::BadAddress);
        }
        Ok(Ipv4Addr(out))
    }
}

/// An IPv6 address in network byte order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Ipv6Addr(pub [u8; 16]);

impl Ipv6Addr {
    /// The unspecified address `::`.
    pub const UNSPECIFIED: Ipv6Addr = Ipv6Addr([0; 16]);
    /// The loopback address `::1`.
    pub const LOOPBACK: Ipv6Addr = Ipv6Addr([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);

    /// Builds an address from sixteen bytes.
    pub const fn new(bytes: [u8; 16]) -> Self {
        Ipv6Addr(bytes)
    }

    /// The sixteen octets.
    pub const fn octets(&self) -> [u8; 16] {
        self.0
    }

    /// True for `::`.
    pub fn is_unspecified(&self) -> bool {
        self.0 == [0; 16]
    }

    /// True for `fe80::/10` link-local unicast.
    pub fn is_unicast_link_local(&self) -> bool {
        self.0[0] == 0xfe && self.0[1] & 0xc0 == 0x80
    }

    /// True for `ff00::/8` multicast.
    pub fn is_multicast(&self) -> bool {
        self.0[0] == 0xff
    }

    /// True for `fc00::/7` unique local unicast.
    pub fn is_unique_local(&self) -> bool {
        self.0[0] & 0xfe == 0xfc
    }

    /// The eight 16-bit groups in network order.
    pub const fn segments(&self) -> [u16; 8] {
        let b = &self.0;
        [
            u16::from_be_bytes([b[0], b[1]]),
            u16::from_be_bytes([b[2], b[3]]),
            u16::from_be_bytes([b[4], b[5]]),
            u16::from_be_bytes([b[6], b[7]]),
            u16::from_be_bytes([b[8], b[9]]),
            u16::from_be_bytes([b[10], b[11]]),
            u16::from_be_bytes([b[12], b[13]]),
            u16::from_be_bytes([b[14], b[15]]),
        ]
    }

    /// Builds an address from eight 16-bit groups in network order.
    pub const fn from_segments(segs: [u16; 8]) -> Self {
        let mut out = [0u8; 16];
        let mut i = 0;
        while i < 8 {
            let b = segs[i].to_be_bytes();
            out[i * 2] = b[0];
            out[i * 2 + 1] = b[1];
            i += 1;
        }
        Ipv6Addr(out)
    }
}

/// Prints an IPv6 address in RFC 5952 canonical form: lower-case hex, no
/// leading zeros, and the longest run of two or more zero groups replaced by
/// `::` (the first run wins a tie).
impl fmt::Display for Ipv6Addr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // RFC 5952 section 5: IPv4-mapped addresses use dotted-quad text.
        if self.0[..10] == [0; 10] && self.0[10] == 0xff && self.0[11] == 0xff {
            return write!(
                f,
                "::ffff:{}.{}.{}.{}",
                self.0[12], self.0[13], self.0[14], self.0[15]
            );
        }
        let segs = self.segments();
        let mut best_at = 0usize;
        let mut best_len = 0usize;
        let mut i = 0usize;
        while i < 8 {
            if segs[i] == 0 {
                let start = i;
                while i < 8 && segs[i] == 0 {
                    i += 1;
                }
                let len = i - start;
                if len > best_len {
                    best_at = start;
                    best_len = len;
                }
            } else {
                i += 1;
            }
        }
        if best_len < 2 {
            write!(
                f,
                "{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
                segs[0], segs[1], segs[2], segs[3], segs[4], segs[5], segs[6], segs[7]
            )
        } else {
            let mut first = true;
            let mut j = 0usize;
            while j < 8 {
                if j == best_at {
                    f.write_str("::")?;
                    j += best_len;
                    first = true;
                    continue;
                }
                if !first {
                    f.write_str(":")?;
                }
                write!(f, "{:x}", segs[j])?;
                first = false;
                j += 1;
            }
            Ok(())
        }
    }
}

impl FromStr for Ipv6Addr {
    type Err = NetError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.is_empty() {
            return Err(NetError::BadAddress);
        }
        // Split around the one allowed "::".
        let (head, tail) = match s.split_once("::") {
            Some((h, t)) => {
                if t.contains("::") {
                    return Err(NetError::BadAddress);
                }
                (h, Some(t))
            }
            None => (s, None),
        };
        let mut hbuf = [0u16; 8];
        let mut hn = 0usize;
        parse_groups(head, &mut hbuf, &mut hn)?;
        match tail {
            None => {
                if hn != 8 {
                    return Err(NetError::BadAddress);
                }
                Ok(Ipv6Addr::from_segments(hbuf))
            }
            Some(tail) => {
                let mut tbuf = [0u16; 8];
                let mut tn = 0usize;
                parse_groups(tail, &mut tbuf, &mut tn)?;
                if hn + tn > 7 {
                    // "::" must stand for at least one group.
                    return Err(NetError::BadAddress);
                }
                let mut groups = [0u16; 8];
                groups[..hn].copy_from_slice(&hbuf[..hn]);
                groups[8 - tn..].copy_from_slice(&tbuf[..tn]);
                Ok(Ipv6Addr::from_segments(groups))
            }
        }
    }
}

/// Parses colon-separated hex groups (and a trailing dotted-quad IPv4 tail)
/// into `groups`, advancing `n`.
fn parse_groups(part: &str, groups: &mut [u16; 8], n: &mut usize) -> Result<(), NetError> {
    if part.is_empty() {
        return Ok(());
    }
    let pieces: &[&str] = &part.split(':').collect::<alloc::vec::Vec<&str>>();
    for (idx, p) in pieces.iter().enumerate() {
        if p.contains('.') {
            if idx + 1 != pieces.len() || *n + 2 > 8 {
                return Err(NetError::BadAddress);
            }
            let v4: Ipv4Addr = p.parse()?;
            let o = v4.octets();
            groups[*n] = u16::from_be_bytes([o[0], o[1]]);
            groups[*n + 1] = u16::from_be_bytes([o[2], o[3]]);
            *n += 2;
            continue;
        }
        if p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(NetError::BadAddress);
        }
        if *n >= 8 {
            return Err(NetError::BadAddress);
        }
        groups[*n] = u16::from_str_radix(p, 16).map_err(|_| NetError::BadAddress)?;
        *n += 1;
    }
    Ok(())
}

/// An IPv4 or IPv6 address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IpAddr {
    V4(Ipv4Addr),
    V6(Ipv6Addr),
}

impl IpAddr {
    /// The protocol version: 4 or 6.
    pub fn version(&self) -> u8 {
        match self {
            IpAddr::V4(_) => 4,
            IpAddr::V6(_) => 6,
        }
    }

    /// The IPv4 address, if this is one.
    pub fn as_v4(&self) -> Option<Ipv4Addr> {
        match self {
            IpAddr::V4(a) => Some(*a),
            IpAddr::V6(_) => None,
        }
    }

    /// The IPv6 address, if this is one.
    pub fn as_v6(&self) -> Option<Ipv6Addr> {
        match self {
            IpAddr::V6(a) => Some(*a),
            IpAddr::V4(_) => None,
        }
    }

    /// True for the unspecified address of either family.
    pub fn is_unspecified(&self) -> bool {
        match self {
            IpAddr::V4(a) => a.is_unspecified(),
            IpAddr::V6(a) => a.is_unspecified(),
        }
    }
}

impl fmt::Display for IpAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IpAddr::V4(a) => write!(f, "{a}"),
            IpAddr::V6(a) => write!(f, "{a}"),
        }
    }
}

/// An IP address with a transport port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SocketAddr {
    pub ip: IpAddr,
    pub port: u16,
}

impl SocketAddr {
    /// An IPv4 socket address.
    pub const fn v4(ip: Ipv4Addr, port: u16) -> Self {
        SocketAddr {
            ip: IpAddr::V4(ip),
            port,
        }
    }

    /// An IPv6 socket address.
    pub const fn v6(ip: Ipv6Addr, port: u16) -> Self {
        SocketAddr {
            ip: IpAddr::V6(ip),
            port,
        }
    }

    /// The port.
    pub const fn port(&self) -> u16 {
        self.port
    }
}

impl fmt::Display for SocketAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.ip {
            IpAddr::V4(a) => write!(f, "{a}:{}", self.port),
            IpAddr::V6(a) => write!(f, "[{a}]:{}", self.port),
        }
    }
}

/// Adds the bytes to a running one's-complement sum (RFC 1071). Callers pass
/// the result back in for each chunk and finish with [`finish_sum`].
pub fn add_sum(mut sum: u32, data: &[u8]) -> u32 {
    let mut i = 0;
    while i + 1 < data.len() {
        sum += u32::from(u16::from_be_bytes([data[i], data[i + 1]]));
        i += 2;
    }
    if i < data.len() {
        sum += u32::from(data[i]) << 8;
    }
    sum
}

/// Folds the running sum to 16 bits and complements it.
pub fn finish_sum(mut sum: u32) -> u16 {
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// The Internet checksum of one buffer.
pub fn checksum(data: &[u8]) -> u16 {
    finish_sum(add_sum(0, data))
}

/// True when a buffer that contains its own checksum field sums to zero.
pub fn checksum_verifies(data: &[u8]) -> bool {
    finish_sum(add_sum(0, data)) == 0
}

/// The TCP/UDP checksum over an IPv4 pseudo-header and the segment.
pub fn pseudo_v4(src: Ipv4Addr, dst: Ipv4Addr, protocol: u8, segment: &[u8]) -> u16 {
    let mut sum = add_sum(0, &src.0);
    sum = add_sum(sum, &dst.0);
    sum = add_sum(sum, &[0, protocol]);
    sum = add_sum(sum, &(segment.len() as u16).to_be_bytes());
    finish_sum(add_sum(sum, segment))
}

/// The TCP/UDP/ICMPv6 checksum over an IPv6 pseudo-header and the payload.
pub fn pseudo_v6(src: Ipv6Addr, dst: Ipv6Addr, next_header: u8, payload: &[u8]) -> u16 {
    let mut sum = add_sum(0, &src.0);
    sum = add_sum(sum, &dst.0);
    let mut len = [0u8; 4];
    len[0] = (payload.len() >> 24) as u8;
    len[1] = (payload.len() >> 16) as u8;
    len[2] = (payload.len() >> 8) as u8;
    len[3] = payload.len() as u8;
    sum = add_sum(sum, &len);
    sum = add_sum(sum, &[0, 0, 0, next_header]);
    finish_sum(add_sum(sum, payload))
}
