// SPDX-License-Identifier: Apache-2.0
//! UDP datagrams over IPv4 and IPv6 (RFC 768, RFC 8200 section 8.1).

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::{Ipv4Addr, Ipv6Addr, pseudo_v4, pseudo_v6};

/// Length of the UDP header.
pub const UDP_HEADER_LEN: usize = 8;

/// A parsed UDP datagram.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UdpDatagram<'a> {
    pub src_port: u16,
    pub dst_port: u16,
    pub payload: &'a [u8],
}

fn parse_common(segment: &[u8]) -> Result<(u16, u16, &[u8], u16), NetError> {
    if segment.len() < UDP_HEADER_LEN {
        return Err(NetError::Short);
    }
    let src_port = u16::from_be_bytes([segment[0], segment[1]]);
    let dst_port = u16::from_be_bytes([segment[2], segment[3]]);
    let length = usize::from(u16::from_be_bytes([segment[4], segment[5]]));
    let checksum = u16::from_be_bytes([segment[6], segment[7]]);
    if length < UDP_HEADER_LEN || length > segment.len() {
        return Err(NetError::BadLength);
    }
    Ok((
        src_port,
        dst_port,
        &segment[UDP_HEADER_LEN..length],
        checksum,
    ))
}

/// Parses a UDP datagram from IPv4. A zero checksum means "not computed" and
/// is accepted; any other checksum must verify.
pub fn parse_v4(src: Ipv4Addr, dst: Ipv4Addr, segment: &[u8]) -> Result<UdpDatagram<'_>, NetError> {
    let (src_port, dst_port, payload, stored) = parse_common(segment)?;
    if stored != 0
        && pseudo_v4(
            src,
            dst,
            crate::ipv4::PROTO_UDP,
            &segment[..payload.len() + 8],
        ) != 0
    {
        return Err(NetError::BadChecksum);
    }
    Ok(UdpDatagram {
        src_port,
        dst_port,
        payload,
    })
}

/// Parses a UDP datagram from IPv6. The checksum is mandatory and zero is
/// rejected.
pub fn parse_v6(src: Ipv6Addr, dst: Ipv6Addr, segment: &[u8]) -> Result<UdpDatagram<'_>, NetError> {
    let (src_port, dst_port, payload, stored) = parse_common(segment)?;
    if stored == 0 {
        return Err(NetError::BadChecksum);
    }
    if pseudo_v6(src, dst, crate::ipv6::NH_UDP, &segment[..payload.len() + 8]) != 0 {
        return Err(NetError::BadChecksum);
    }
    Ok(UdpDatagram {
        src_port,
        dst_port,
        payload,
    })
}

fn build_common(
    out: &mut Vec<u8>,
    src_port: u16,
    dst_port: u16,
    payload: &[u8],
) -> Result<usize, NetError> {
    let length = UDP_HEADER_LEN
        .checked_add(payload.len())
        .filter(|l| *l <= usize::from(u16::MAX))
        .ok_or(NetError::TooLong)?;
    if payload.len() > 65_507 {
        return Err(NetError::TooLong);
    }
    let start = out.len();
    out.extend_from_slice(&src_port.to_be_bytes());
    out.extend_from_slice(&dst_port.to_be_bytes());
    out.extend_from_slice(&(length as u16).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(payload);
    Ok(start)
}

/// Appends a UDP datagram for IPv4 to `out` and returns it with its checksum.
/// A computed checksum of zero is sent as 0xffff, as RFC 768 requires.
pub fn build_v4(
    out: &mut Vec<u8>,
    src: Ipv4Addr,
    dst: Ipv4Addr,
    src_port: u16,
    dst_port: u16,
    payload: &[u8],
) -> Result<(), NetError> {
    let start = build_common(out, src_port, dst_port, payload)?;
    let sum = pseudo_v4(src, dst, crate::ipv4::PROTO_UDP, &out[start..]);
    let sum = if sum == 0 { 0xffff } else { sum };
    out[start + 6..start + 8].copy_from_slice(&sum.to_be_bytes());
    Ok(())
}

/// Appends a UDP datagram for IPv6 to `out`. A computed checksum of zero is
/// sent as 0xffff, because zero means "no checksum" in IPv4 only.
pub fn build_v6(
    out: &mut Vec<u8>,
    src: Ipv6Addr,
    dst: Ipv6Addr,
    src_port: u16,
    dst_port: u16,
    payload: &[u8],
) -> Result<(), NetError> {
    let start = build_common(out, src_port, dst_port, payload)?;
    let sum = pseudo_v6(src, dst, crate::ipv6::NH_UDP, &out[start..]);
    let sum = if sum == 0 { 0xffff } else { sum };
    out[start + 6..start + 8].copy_from_slice(&sum.to_be_bytes());
    Ok(())
}
