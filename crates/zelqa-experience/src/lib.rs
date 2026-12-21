// SPDX-License-Identifier: Apache-2.0
//! Pure logic for the ZELQA experience features (M20): clipboard history,
//! undo/redo, saved desktop sessions, file time travel, permission reports
//! and built-in backups.
//!
//! Everything is `no_std` + `alloc`. The session and backup formats are
//! versioned text with hex-encoded payloads and an FNV-1a checksum line, and
//! every decoder is defensive: arbitrary input yields `Ok` or an error, never
//! a panic. The host tests fuzz all decoders.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

pub mod backup;
pub mod clipboard;
pub mod permissions;
pub mod session;
pub mod timetravel;
pub mod undo;

#[cfg(test)]
mod tests;

/// FNV-1a 64-bit checksum used by the M20 text formats.
pub fn checksum(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Lower-case hex encoding.
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

/// Strict hex decoding; returns `None` for odd length or non-hex bytes.
pub(crate) fn hex_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Splits a format-envelope body into lines and its trailing checksum line.
/// The text must end with `\n` and have a final `sum <16 hex>` line.
pub(crate) fn split_checksum(text: &str) -> Option<(&str, &str)> {
    let content = text.strip_suffix('\n')?;
    let body_end = content.rfind('\n').map_or(0, |i| i + 1);
    let body = &text[..body_end];
    let sum_line = &content[body_end..];
    Some((body, sum_line))
}

/// Parses a 16-digit hex checksum value.
pub(crate) fn parse_sum(line: &str) -> Option<u64> {
    let rest = line.strip_prefix("sum ")?;
    let bytes = hex_decode(rest)?;
    if bytes.len() != 8 {
        return None;
    }
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes);
    Some(u64::from_be_bytes(raw))
}

/// Formats the trailing checksum line for a body.
pub(crate) fn sum_line(body: &str) -> String {
    let mut line = String::new();
    let _ = writeln!(line, "sum {:016x}", checksum(body.as_bytes()));
    line
}

/// Parses an unsigned decimal number without leading `+` or whitespace.
pub(crate) fn parse_u64(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Parses an unsigned decimal number that fits in `u32`.
pub(crate) fn parse_u32(text: &str) -> Option<u32> {
    let value = parse_u64(text)?;
    u32::try_from(value).ok()
}
