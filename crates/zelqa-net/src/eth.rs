// SPDX-License-Identifier: Apache-2.0
//! Ethernet II framing.

use alloc::vec::Vec;

use crate::NetError;
use crate::addr::MacAddr;

/// Length of an Ethernet II header.
pub const ETH_HEADER_LEN: usize = 14;
/// Smallest frame Ethernet pads to on the wire.
pub const ETH_MIN_FRAME: usize = 60;

/// EtherType values the stack understands.
pub const ETHERTYPE_IPV4: u16 = 0x0800;
pub const ETHERTYPE_IPV6: u16 = 0x86dd;
pub const ETHERTYPE_ARP: u16 = 0x0806;

/// A parsed Ethernet II frame. Trailing padding stays in `payload`; the IP
/// layer uses its own length fields and ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EthFrame<'a> {
    pub dst: MacAddr,
    pub src: MacAddr,
    pub ethertype: u16,
    pub payload: &'a [u8],
}

/// Parses an Ethernet II frame. Rejects anything shorter than the header.
pub fn parse(frame: &[u8]) -> Result<EthFrame<'_>, NetError> {
    if frame.len() < ETH_HEADER_LEN {
        return Err(NetError::Short);
    }
    let mut dst = [0u8; 6];
    let mut src = [0u8; 6];
    dst.copy_from_slice(&frame[0..6]);
    src.copy_from_slice(&frame[6..12]);
    let ethertype = u16::from_be_bytes([frame[12], frame[13]]);
    Ok(EthFrame {
        dst: MacAddr(dst),
        src: MacAddr(src),
        ethertype,
        payload: &frame[ETH_HEADER_LEN..],
    })
}

/// Appends an Ethernet II header followed by `payload` to `out`.
pub fn build(out: &mut Vec<u8>, dst: MacAddr, src: MacAddr, ethertype: u16, payload: &[u8]) {
    out.extend_from_slice(&dst.0);
    out.extend_from_slice(&src.0);
    out.extend_from_slice(&ethertype.to_be_bytes());
    out.extend_from_slice(payload);
}
