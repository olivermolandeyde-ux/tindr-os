// SPDX-License-Identifier: Apache-2.0
//! IPv4 header parsing and building (RFC 791). Fragments are rejected with
//! [`NetError::Fragmented`]; reassembly is not supported.

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::{Ipv4Addr, checksum, checksum_verifies};

/// Protocol numbers used by the stack.
pub const PROTO_ICMP: u8 = 1;
pub const PROTO_TCP: u8 = 6;
pub const PROTO_UDP: u8 = 17;

/// Minimum IPv4 header length without options.
pub const IPV4_HEADER_LEN: usize = 20;

/// A parsed IPv4 packet with its payload sliced to the declared total length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv4Packet<'a> {
    pub header_len: usize,
    pub dscp_ecn: u8,
    pub total_len: u16,
    pub identification: u16,
    pub ttl: u8,
    pub protocol: u8,
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub payload: &'a [u8],
}

/// Parses and validates an IPv4 packet: version 4, header length 5..=15
/// words, total length within the buffer, header checksum, and no fragments.
pub fn parse(packet: &[u8]) -> Result<Ipv4Packet<'_>, NetError> {
    if packet.len() < IPV4_HEADER_LEN {
        return Err(NetError::Short);
    }
    let version = packet[0] >> 4;
    if version != 4 {
        return Err(NetError::BadVersion);
    }
    let header_len = usize::from(packet[0] & 0x0f) * 4;
    if header_len < IPV4_HEADER_LEN || header_len > packet.len() {
        return Err(NetError::BadHeader);
    }
    let total_len = u16::from_be_bytes([packet[2], packet[3]]);
    let total = usize::from(total_len);
    if total < header_len || total > packet.len() {
        return Err(NetError::BadLength);
    }
    if !checksum_verifies(&packet[..header_len]) {
        return Err(NetError::BadChecksum);
    }
    let flags_frag = u16::from_be_bytes([packet[6], packet[7]]);
    // MF bit (0x2000) or a non-zero fragment offset means a fragment.
    if flags_frag & 0x3fff != 0 {
        return Err(NetError::Fragmented);
    }
    let payload = &packet[header_len..total];
    Ok(Ipv4Packet {
        header_len,
        dscp_ecn: packet[1],
        total_len,
        identification: u16::from_be_bytes([packet[4], packet[5]]),
        ttl: packet[8],
        protocol: packet[9],
        src: Ipv4Addr([packet[12], packet[13], packet[14], packet[15]]),
        dst: Ipv4Addr([packet[16], packet[17], packet[18], packet[19]]),
        payload,
    })
}

/// Appends an IPv4 header and `payload` to `out`. The header has no options.
pub fn build(
    out: &mut Vec<u8>,
    src: Ipv4Addr,
    dst: Ipv4Addr,
    protocol: u8,
    ttl: u8,
    identification: u16,
    payload: &[u8],
) -> Result<(), NetError> {
    let total = IPV4_HEADER_LEN
        .checked_add(payload.len())
        .filter(|t| *t <= usize::from(u16::MAX))
        .ok_or(NetError::TooLong)?;
    let start = out.len();
    out.extend_from_slice(&[0x45, 0, 0, 0, 0, 0, 0, 0, ttl, protocol, 0, 0]);
    out.extend_from_slice(&src.0);
    out.extend_from_slice(&dst.0);
    out[start + 2..start + 4].copy_from_slice(&(total as u16).to_be_bytes());
    out[start + 4..start + 6].copy_from_slice(&identification.to_be_bytes());
    let sum = checksum(&out[start..start + IPV4_HEADER_LEN]);
    out[start + 10..start + 12].copy_from_slice(&sum.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

/// True when `dst` is the limited broadcast address or the subnet broadcast
/// address of `self_ip` under `mask`.
pub fn is_broadcast_for(self_ip: Ipv4Addr, mask: Ipv4Addr, dst: Ipv4Addr) -> bool {
    if dst.is_broadcast() {
        return true;
    }
    let m = mask.to_u32();
    if m == 0 || m == u32::MAX {
        return false;
    }
    let d = dst.to_u32();
    d & m == self_ip.to_u32() & m && d & !m == !m
}

/// Whether `dst` is on the same net as `self_ip`, so that it is reached without a router.
pub fn is_near(self_ip: Ipv4Addr, mask: Ipv4Addr, dst: Ipv4Addr) -> bool {
    (self_ip.to_u32() ^ dst.to_u32()) & mask.to_u32() == 0
}

/// Who a packet to `dst` is handed to: `dst` itself when it is near, else the router,
/// which passes it on. Without a router `dst` is tried all the same.
pub fn next_hop(
    self_ip: Ipv4Addr,
    mask: Ipv4Addr,
    router: Option<Ipv4Addr>,
    dst: Ipv4Addr,
) -> Ipv4Addr {
    match router {
        Some(router) if !is_near(self_ip, mask, dst) => router,
        _ => dst,
    }
}
