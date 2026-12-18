// SPDX-License-Identifier: Apache-2.0
//! DNS client message codec (RFC 1035): name encoding and decoding with
//! compression-pointer guards, A/AAAA/CNAME queries and responses.

use alloc::string::String;
use alloc::vec::Vec;

use crate::NetError;
use crate::addr::{Ipv4Addr, Ipv6Addr};

pub const TYPE_A: u16 = 1;
pub const TYPE_CNAME: u16 = 5;
pub const TYPE_AAAA: u16 = 28;
pub const CLASS_IN: u16 = 1;

/// Largest number of records the response parser accepts.
pub const MAX_RECORDS: usize = 64;
/// Largest number of compression jumps for one name.
pub const MAX_JUMPS: usize = 16;
/// Largest DNS name in wire form.
pub const MAX_NAME_LEN: usize = 255;

/// Why a DNS response could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsError {
    /// The bytes are not a well-formed DNS message.
    Format(NetError),
    /// The response is for another transaction.
    WrongId,
    /// The response is a query (QR = 0), not an answer.
    NotResponse,
    /// The response is truncated (TC = 1); retry over TCP.
    Truncated,
    /// The server returned a non-zero RCODE.
    Rcode(u8),
}

impl From<NetError> for DnsError {
    fn from(e: NetError) -> Self {
        DnsError::Format(e)
    }
}

/// Encodes a domain name as length-prefixed labels. A trailing dot is
/// allowed; the root name is a single zero byte. Labels are 1..=63 bytes and
/// the wire form is at most 255 bytes. UTF-8 bytes pass through unchanged.
pub fn encode_name(out: &mut Vec<u8>, name: &str) -> Result<(), NetError> {
    let start = out.len();
    let bytes = name.as_bytes();
    if bytes.is_empty() {
        return Err(NetError::BadAddress);
    }
    if bytes == b"." {
        out.push(0);
        return Ok(());
    }
    let mut trimmed = bytes;
    if let Some(rest) = trimmed.strip_suffix(b".") {
        trimmed = rest;
    }
    if trimmed.is_empty() {
        return Err(NetError::BadAddress);
    }
    for label in trimmed.split(|b| *b == b'.') {
        if label.is_empty() || label.len() > 63 {
            return Err(NetError::BadAddress);
        }
        if out.len() - start + label.len() + 2 > MAX_NAME_LEN {
            return Err(NetError::BadAddress);
        }
        out.push(label.len() as u8);
        out.extend_from_slice(label);
    }
    out.push(0);
    Ok(())
}

/// Decodes a wire-format name starting at `start`. Returns the dotted name
/// (no trailing dot, empty for the root) and the offset of the first byte
/// after the name in its original position. Compression pointers are followed
/// with a jump limit and a pointer-bounds check; a loop returns
/// [`NetError::BadHeader`].
pub fn decode_name(msg: &[u8], start: usize) -> Result<(String, usize), NetError> {
    if start >= msg.len() {
        return Err(NetError::Short);
    }
    let mut name = String::new();
    let mut pos = start;
    let mut after: Option<usize> = None;
    let mut jumps = 0usize;
    let mut wire_len = 0usize;
    loop {
        if pos >= msg.len() {
            return Err(NetError::Short);
        }
        let len = msg[pos];
        match len & 0xc0 {
            0x00 => {
                if len == 0 {
                    if after.is_none() {
                        after = Some(pos + 1);
                    }
                    wire_len += 1;
                    if wire_len > MAX_NAME_LEN {
                        return Err(NetError::BadHeader);
                    }
                    break;
                }
                let label_len = usize::from(len);
                let end = pos + 1 + label_len;
                if end > msg.len() {
                    return Err(NetError::Short);
                }
                if !name.is_empty() {
                    name.push('.');
                }
                match core::str::from_utf8(&msg[pos + 1..end]) {
                    Ok(s) => name.push_str(s),
                    Err(_) => return Err(NetError::BadAddress),
                }
                wire_len += label_len + 1;
                if wire_len > MAX_NAME_LEN {
                    return Err(NetError::BadHeader);
                }
                pos = end;
            }
            0xc0 => {
                if pos + 1 >= msg.len() {
                    return Err(NetError::Short);
                }
                let target = (usize::from(len & 0x3f) << 8) | usize::from(msg[pos + 1]);
                if after.is_none() {
                    after = Some(pos + 2);
                }
                jumps += 1;
                if jumps > MAX_JUMPS {
                    return Err(NetError::BadHeader);
                }
                if target >= msg.len() {
                    return Err(NetError::BadHeader);
                }
                pos = target;
            }
            _ => return Err(NetError::BadHeader),
        }
    }
    Ok((name, after.unwrap_or(pos)))
}

/// Builds a recursive query for `name` and `qtype`.
pub fn build_query(id: u16, name: &str, qtype: u16) -> Result<Vec<u8>, NetError> {
    let mut out = Vec::with_capacity(64);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&0x0100u16.to_be_bytes()); // RD
    out.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]);
    encode_name(&mut out, name)?;
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    Ok(out)
}

/// Record data in an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordData {
    A(Ipv4Addr),
    Aaaa(Ipv6Addr),
    Cname(String),
    Other(Vec<u8>),
}

/// One resource record from the answer section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub rtype: u16,
    pub class: u16,
    pub ttl: u32,
    pub data: RecordData,
}

/// A parsed DNS response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub id: u16,
    pub authoritative: bool,
    pub recursion_available: bool,
    pub rcode: u8,
    pub answers: Vec<Record>,
}

/// Parses a DNS response. Questions are skipped, answers are decoded and
/// authority/additional sections are skipped with bounds checks.
pub fn parse_response(msg: &[u8], expect_id: u16) -> Result<Response, DnsError> {
    if msg.len() < 12 {
        return Err(NetError::Short.into());
    }
    let id = u16::from_be_bytes([msg[0], msg[1]]);
    if id != expect_id {
        return Err(DnsError::WrongId);
    }
    let flags = u16::from_be_bytes([msg[2], msg[3]]);
    if flags & 0x8000 == 0 {
        return Err(DnsError::NotResponse);
    }
    if flags & 0x0200 != 0 {
        return Err(DnsError::Truncated);
    }
    let rcode = (flags & 0x000f) as u8;
    if rcode != 0 {
        return Err(DnsError::Rcode(rcode));
    }
    let qd = usize::from(u16::from_be_bytes([msg[4], msg[5]]));
    let an = usize::from(u16::from_be_bytes([msg[6], msg[7]]));
    let ns = usize::from(u16::from_be_bytes([msg[8], msg[9]]));
    let ar = usize::from(u16::from_be_bytes([msg[10], msg[11]]));
    if an > MAX_RECORDS || qd > 16 || ns > MAX_RECORDS || ar > MAX_RECORDS {
        return Err(NetError::BadLength.into());
    }
    let mut pos = 12usize;
    for _ in 0..qd {
        let (_, next) = decode_name(msg, pos)?;
        pos = next;
        if msg.len() - pos < 4 {
            return Err(NetError::Short.into());
        }
        pos += 4;
    }
    let total = an
        .checked_add(ns)
        .and_then(|n| n.checked_add(ar))
        .ok_or(NetError::BadLength)?;
    let mut answers = Vec::new();
    for index in 0..total {
        let (name, next) = decode_name(msg, pos)?;
        pos = next;
        if msg.len() - pos < 10 {
            return Err(NetError::Short.into());
        }
        let rtype = u16::from_be_bytes([msg[pos], msg[pos + 1]]);
        let class = u16::from_be_bytes([msg[pos + 2], msg[pos + 3]]);
        let ttl = u32::from_be_bytes([msg[pos + 4], msg[pos + 5], msg[pos + 6], msg[pos + 7]]);
        let rdlen = usize::from(u16::from_be_bytes([msg[pos + 8], msg[pos + 9]]));
        pos += 10;
        if rdlen > msg.len() - pos {
            return Err(NetError::Short.into());
        }
        let rdata_end = pos + rdlen;
        let data = if index < an {
            match (rtype, rdlen) {
                (TYPE_A, 4) => RecordData::A(Ipv4Addr([
                    msg[pos],
                    msg[pos + 1],
                    msg[pos + 2],
                    msg[pos + 3],
                ])),
                (TYPE_AAAA, 16) => {
                    let mut b = [0u8; 16];
                    b.copy_from_slice(&msg[pos..pos + 16]);
                    RecordData::Aaaa(Ipv6Addr(b))
                }
                (TYPE_CNAME, _) => {
                    let (target, cname_next) = decode_name(msg, pos)?;
                    if cname_next > rdata_end {
                        return Err(NetError::BadLength.into());
                    }
                    RecordData::Cname(target)
                }
                _ => RecordData::Other(msg[pos..rdata_end].to_vec()),
            }
        } else {
            RecordData::Other(Vec::new())
        };
        pos = rdata_end;
        if index < an {
            answers.push(Record {
                name,
                rtype,
                class,
                ttl,
                data,
            });
        }
    }
    Ok(Response {
        id,
        authoritative: flags & 0x0400 != 0,
        recursion_available: flags & 0x0080 != 0,
        rcode,
        answers,
    })
}

/// Returns the first IPv4 answer, if any.
pub fn first_a(resp: &Response) -> Option<Ipv4Addr> {
    resp.answers.iter().find_map(|r| match r.data {
        RecordData::A(ip) => Some(ip),
        _ => None,
    })
}

/// Returns the first IPv6 answer, if any.
pub fn first_aaaa(resp: &Response) -> Option<Ipv6Addr> {
    resp.answers.iter().find_map(|r| match r.data {
        RecordData::Aaaa(ip) => Some(ip),
        _ => None,
    })
}
