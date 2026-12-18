// SPDX-License-Identifier: Apache-2.0
//! ICMP echo request/reply for IPv4 (RFC 792) and ICMPv6 echo (RFC 4443).

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::{Ipv6Addr, checksum, checksum_verifies, pseudo_v6};

pub const ICMPV4_ECHO_REPLY: u8 = 0;
pub const ICMPV4_ECHO_REQUEST: u8 = 8;
pub const ICMPV6_ECHO_REQUEST: u8 = 128;
pub const ICMPV6_ECHO_REPLY: u8 = 129;

/// A parsed echo message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Echo<'a> {
    /// True for a reply, false for a request.
    pub reply: bool,
    pub identifier: u16,
    pub sequence: u16,
    pub data: &'a [u8],
}

/// Parses an ICMPv4 echo request or reply, verifying its checksum.
pub fn parse_echo_v4(message: &[u8]) -> Result<Echo<'_>, NetError> {
    if message.len() < 8 {
        return Err(NetError::Short);
    }
    if message[1] != 0 {
        return Err(NetError::BadField);
    }
    let reply = match message[0] {
        ICMPV4_ECHO_REQUEST => false,
        ICMPV4_ECHO_REPLY => true,
        _ => return Err(NetError::Unsupported),
    };
    if !checksum_verifies(message) {
        return Err(NetError::BadChecksum);
    }
    Ok(Echo {
        reply,
        identifier: u16::from_be_bytes([message[4], message[5]]),
        sequence: u16::from_be_bytes([message[6], message[7]]),
        data: &message[8..],
    })
}

/// Builds an ICMPv4 echo request or reply with its checksum.
pub fn build_echo_v4(out: &mut Vec<u8>, reply: bool, identifier: u16, sequence: u16, data: &[u8]) {
    let start = out.len();
    out.push(if reply {
        ICMPV4_ECHO_REPLY
    } else {
        ICMPV4_ECHO_REQUEST
    });
    out.extend_from_slice(&[0, 0, 0]);
    out.extend_from_slice(&identifier.to_be_bytes());
    out.extend_from_slice(&sequence.to_be_bytes());
    out.extend_from_slice(data);
    let sum = checksum(&out[start..]);
    out[start + 2..start + 4].copy_from_slice(&sum.to_be_bytes());
}

/// Parses an ICMPv6 echo request or reply, verifying the checksum over the
/// IPv6 pseudo-header.
pub fn parse_echo_v6(src: Ipv6Addr, dst: Ipv6Addr, message: &[u8]) -> Result<Echo<'_>, NetError> {
    if message.len() < 8 {
        return Err(NetError::Short);
    }
    if message[1] != 0 {
        return Err(NetError::BadField);
    }
    let reply = match message[0] {
        ICMPV6_ECHO_REQUEST => false,
        ICMPV6_ECHO_REPLY => true,
        _ => return Err(NetError::Unsupported),
    };
    if pseudo_v6(src, dst, crate::ipv6::NH_ICMPV6, message) != 0 {
        return Err(NetError::BadChecksum);
    }
    Ok(Echo {
        reply,
        identifier: u16::from_be_bytes([message[4], message[5]]),
        sequence: u16::from_be_bytes([message[6], message[7]]),
        data: &message[8..],
    })
}

/// Builds an ICMPv6 echo message with its pseudo-header checksum.
pub fn build_echo_v6(
    out: &mut Vec<u8>,
    src: Ipv6Addr,
    dst: Ipv6Addr,
    reply: bool,
    identifier: u16,
    sequence: u16,
    data: &[u8],
) {
    let start = out.len();
    out.push(if reply {
        ICMPV6_ECHO_REPLY
    } else {
        ICMPV6_ECHO_REQUEST
    });
    out.extend_from_slice(&[0, 0, 0]);
    out.extend_from_slice(&identifier.to_be_bytes());
    out.extend_from_slice(&sequence.to_be_bytes());
    out.extend_from_slice(data);
    let sum = pseudo_v6(src, dst, crate::ipv6::NH_ICMPV6, &out[start..]);
    out[start + 2..start + 4].copy_from_slice(&sum.to_be_bytes());
}
