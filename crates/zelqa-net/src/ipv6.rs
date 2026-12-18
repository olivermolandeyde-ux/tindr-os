// SPDX-License-Identifier: Apache-2.0
//! IPv6 fixed header and extension header walking (RFC 8200).

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::Ipv6Addr;

/// Length of the fixed IPv6 header.
pub const IPV6_HEADER_LEN: usize = 40;
/// Most extension headers a packet may chain before the payload.
pub const MAX_EXTENSIONS: usize = 8;

/// Next-header values for extension headers the stack walks.
pub const NH_TCP: u8 = 6;
pub const NH_UDP: u8 = 17;
pub const NH_HOP_BY_HOP: u8 = 0;
pub const NH_ROUTING: u8 = 43;
pub const NH_FRAGMENT: u8 = 44;
pub const NH_AUTH: u8 = 51;
pub const NH_DEST_OPTS: u8 = 60;
pub const NH_ICMPV6: u8 = 58;

/// A parsed IPv6 packet with extension headers skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ipv6Packet<'a> {
    pub traffic_class: u8,
    pub flow_label: u32,
    pub hop_limit: u8,
    /// The first next-header value after the fixed header (before extensions).
    pub first_next_header: u8,
    /// The transport protocol after all extension headers.
    pub next_header: u8,
    pub src: Ipv6Addr,
    pub dst: Ipv6Addr,
    pub payload: &'a [u8],
}

/// Parses an IPv6 packet, walking hop-by-hop, routing and destination-options
/// extension headers (up to [`MAX_EXTENSIONS`] links). A fragment header
/// returns [`NetError::Fragmented`]; authentication headers are skipped by
/// their declared length.
pub fn parse(packet: &[u8]) -> Result<Ipv6Packet<'_>, NetError> {
    if packet.len() < IPV6_HEADER_LEN {
        return Err(NetError::Short);
    }
    let version = packet[0] >> 4;
    if version != 6 {
        return Err(NetError::BadVersion);
    }
    let traffic_class = ((packet[0] & 0x0f) << 4) | (packet[1] >> 4);
    let flow_label =
        (u32::from(packet[1] & 0x0f) << 16) | (u32::from(packet[2]) << 8) | u32::from(packet[3]);
    let payload_len = usize::from(u16::from_be_bytes([packet[4], packet[5]]));
    let first_next_header = packet[6];
    let hop_limit = packet[7];
    let end = IPV6_HEADER_LEN
        .checked_add(payload_len)
        .ok_or(NetError::BadLength)?;
    if end > packet.len() {
        return Err(NetError::BadLength);
    }
    let mut src = [0u8; 16];
    let mut dst = [0u8; 16];
    src.copy_from_slice(&packet[8..24]);
    dst.copy_from_slice(&packet[24..40]);
    let mut next = first_next_header;
    let mut offset = IPV6_HEADER_LEN;
    let mut links = 0usize;
    loop {
        match next {
            NH_HOP_BY_HOP | NH_ROUTING | NH_DEST_OPTS => {
                if links >= MAX_EXTENSIONS {
                    return Err(NetError::BadHeader);
                }
                links += 1;
                if end - offset < 8 {
                    return Err(NetError::Short);
                }
                let following = packet[offset];
                let hdr_len = (usize::from(packet[offset + 1]) + 1) * 8;
                if hdr_len < 8 || hdr_len > end - offset {
                    return Err(NetError::BadHeader);
                }
                offset += hdr_len;
                next = following;
            }
            NH_FRAGMENT => return Err(NetError::Fragmented),
            NH_AUTH => {
                if links >= MAX_EXTENSIONS {
                    return Err(NetError::BadHeader);
                }
                links += 1;
                if end - offset < 8 {
                    return Err(NetError::Short);
                }
                let following = packet[offset];
                let hdr_len = (usize::from(packet[offset + 1]) + 2) * 4;
                if hdr_len < 8 || hdr_len > end - offset {
                    return Err(NetError::BadHeader);
                }
                offset += hdr_len;
                next = following;
            }
            _ => break,
        }
    }
    Ok(Ipv6Packet {
        traffic_class,
        flow_label,
        hop_limit,
        first_next_header,
        next_header: next,
        src: Ipv6Addr(src),
        dst: Ipv6Addr(dst),
        payload: &packet[offset..end],
    })
}

/// Appends a fixed IPv6 header and `payload` to `out`.
pub fn build(
    out: &mut Vec<u8>,
    src: Ipv6Addr,
    dst: Ipv6Addr,
    next_header: u8,
    hop_limit: u8,
    payload: &[u8],
) -> Result<(), NetError> {
    if payload.len() > usize::from(u16::MAX) {
        return Err(NetError::TooLong);
    }
    let first = 0x60u8;
    out.push(first);
    out.extend_from_slice(&[0, 0, 0]);
    out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    out.push(next_header);
    out.push(hop_limit);
    out.extend_from_slice(&src.0);
    out.extend_from_slice(&dst.0);
    out.extend_from_slice(payload);
    Ok(())
}
