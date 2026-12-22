// SPDX-License-Identifier: Apache-2.0
//! A narrow, safe scan of AML byte code for a statically described COM port.
//!
//! This is **not** an AML interpreter (that comes with M17). It recognises one common, fully
//! static pattern (ACPI 6.5, 19.6 and 6.4):
//!
//! ```text
//! Device (COMx) { Name (_HID, EisaId ("PNP0501")) ... Name (_CRS, ResourceTemplate () {
//!     IO (Decode16, base, base, align, 8) ... }) }
//! ```
//!
//! and returns `base`. Anything else (a `_CRS` method, ranges, other devices) yields `None`, and
//! the kernel then falls back to the screen log. Decision D18.

/// `NameOp '_HID' DWordPrefix EISAID("PNP0501")` (compressed EISA id 0x0105D041 is stored as the
/// bytes 41 D0 05 01).
const HID_PNP0501: [u8; 10] = [0x08, b'_', b'H', b'I', b'D', 0x0C, 0x41, 0xD0, 0x05, 0x01];
/// `NameOp '_CRS' BufferOp`.
const CRS_BUFFER: [u8; 6] = [0x08, b'_', b'C', b'R', b'S', 0x11];
/// `ExtOpPrefix DeviceOp`: the start of the next device ends the search window.
const DEVICE_OP: [u8; 2] = [0x5B, 0x82];
/// How far after `_HID` the `_CRS` may be.
const WINDOW: usize = 512;

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Decodes an AML PkgLength (ACPI 6.5, 20.2.4). Returns (length, bytes used).
pub fn pkg_length(b: &[u8]) -> Option<(usize, usize)> {
    let lead = *b.first()?;
    let follow = usize::from(lead >> 6);
    if follow == 0 {
        return Some((usize::from(lead & 0x3F), 1));
    }
    let mut len = usize::from(lead & 0x0F);
    for i in 0..follow {
        len |= usize::from(*b.get(1 + i)?) << (4 + 8 * i);
    }
    Some((len, 1 + follow))
}

/// Decodes a ComputationalData integer (ByteConst/WordConst/DWordConst, Zero, One).
fn integer(b: &[u8]) -> Option<(usize, usize)> {
    match *b.first()? {
        0x00 => Some((0, 1)),
        0x01 => Some((1, 1)),
        0x0A => Some((usize::from(*b.get(1)?), 2)),
        0x0B => Some((usize::from(u16::from_le_bytes([*b.get(1)?, *b.get(2)?])), 3)),
        0x0C => Some((
            u32::from_le_bytes([*b.get(1)?, *b.get(2)?, *b.get(3)?, *b.get(4)?]) as usize,
            5,
        )),
        _ => None,
    }
}

/// The first fixed I/O port range in a resource template (small IO descriptor, tag 0x47, or
/// fixed-location IO, tag 0x4B).
pub fn first_io_port(res: &[u8]) -> Option<u16> {
    let mut i = 0;
    while i < res.len() {
        let tag = res[i];
        if tag == 0x79 {
            return None; // End tag
        }
        if tag & 0x80 != 0 {
            // Large descriptor: 1 byte tag, 2 byte length.
            let len = usize::from(u16::from_le_bytes([*res.get(i + 1)?, *res.get(i + 2)?]));
            i = i.checked_add(3 + len)?;
            continue;
        }
        let len = usize::from(tag & 0x07);
        let body = res.get(i + 1..i + 1 + len)?;
        match tag >> 3 {
            0x08 if len == 7 => {
                let min = u16::from_le_bytes([body[1], body[2]]);
                let max = u16::from_le_bytes([body[3], body[4]]);
                let count = body[6];
                return (min == max && min != 0 && count >= 8).then_some(min);
            }
            0x09 if len == 3 => {
                let base = u16::from_le_bytes([body[0], body[1]]) & 0x3FF;
                return (base != 0 && body[2] >= 8).then_some(base);
            }
            _ => {}
        }
        i += 1 + len;
    }
    None
}

/// Base I/O port of the first statically described PNP0501 (16550) device in `aml`.
pub fn com_port(aml: &[u8]) -> Option<u16> {
    let mut from = 0;
    while let Some(rel) = find(aml.get(from..)?, &HID_PNP0501) {
        let hid = from + rel;
        let after = hid + HID_PNP0501.len();
        let mut window = &aml[after..aml.len().min(after + WINDOW)];
        if let Some(next_dev) = find(window, &DEVICE_OP) {
            window = &window[..next_dev];
        }
        if let Some(port) = find(window, &CRS_BUFFER).and_then(|c| crs_port(&window[c + 6..])) {
            return Some(port);
        }
        from = after;
    }
    None
}

/// Parses `PkgLength BufferSize ByteList` after `BufferOp` and finds the I/O port.
fn crs_port(b: &[u8]) -> Option<u16> {
    let (pkg_len, used) = pkg_length(b)?;
    let pkg = b.get(used..pkg_len)?; // PkgLength counts its own bytes
    let (size, used2) = integer(pkg)?;
    let bytes = pkg.get(used2..)?;
    first_io_port(&bytes[..size.min(bytes.len())])
}

/// `NameOp '_HID' StringPrefix "ARMH0011"`: Arm's PL011.
const HID_ARMH0011: [u8; 15] = *b"\x08_HID\x0dARMH0011\x00";

/// Register base of the first statically described PL011 in `aml`: its `_CRS`
/// buffer's Memory32Fixed descriptor.
pub fn pl011(aml: &[u8]) -> Option<u64> {
    let mut from = 0;
    while let Some(rel) = find(aml.get(from..)?, &HID_ARMH0011) {
        let after = from + rel + HID_ARMH0011.len();
        let mut window = &aml[after..aml.len().min(after + WINDOW)];
        if let Some(next_dev) = find(window, &DEVICE_OP) {
            window = &window[..next_dev];
        }
        if let Some(base) = find(window, &CRS_BUFFER).and_then(|c| crs_memory(&window[c + 6..])) {
            return Some(base);
        }
        from = after;
    }
    None
}

/// The base of a Memory32Fixed descriptor that starts a resource template.
fn crs_memory(b: &[u8]) -> Option<u64> {
    let (pkg_len, used) = pkg_length(b)?;
    let pkg = b.get(used..pkg_len)?;
    let (_, used2) = integer(pkg)?;
    let res = pkg.get(used2..)?.get(..12)?;
    if res[..3] != [0x86, 9, 0] {
        return None;
    }
    let base = u32::from_le_bytes([res[4], res[5], res[6], res[7]]);
    (base != 0).then_some(u64::from(base))
}
