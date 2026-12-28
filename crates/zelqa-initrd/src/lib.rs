// SPDX-License-Identifier: Apache-2.0
//! The initrd archive format (`ZELQAIN1`, D81).
//!
//! The archive is read-only and lives in the kernel image until the filesystem
//! arrives in M8. Layout (all integers are little-endian):
//!
//! - bytes 0..8: magic `ZELQAIN1`
//! - bytes 8..12: version (1)
//! - bytes 12..16: entry count
//! - count * 20 bytes: entry table. Each entry is
//!   `name_len: u16, reserved: u16, name_off: u32, data_off: u32, data_len: u32,
//!   checksum: u32` (FNV-1a over the data bytes)
//! - the name bytes and data bytes follow the table.
//!
//! The parser checks every range, the checksum, the path rules and that no two
//! entries overlap or share a name. It never panics on malformed input.
#![no_std]

#[cfg(test)]
extern crate std;

extern crate alloc;

use alloc::vec::Vec;

/// Magic at the start of every archive.
pub const MAGIC: &[u8; 8] = b"ZELQAIN1";
/// Format version written and accepted by this crate.
pub const VERSION: u32 = 1;
/// Fixed archive header length.
pub const HEADER_LEN: usize = 16;
/// Fixed entry record length.
pub const ENTRY_LEN: usize = 20;
/// Longest name accepted, in bytes.
pub const MAX_NAME: usize = 64;
/// Most entries one archive may hold.
pub const MAX_ENTRIES: usize = 512;
/// Largest archive this format can describe (offsets are `u32`).
pub const MAX_ARCHIVE: usize = u32::MAX as usize;

/// Why an archive or a name was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    TooShort,
    BadMagic,
    BadVersion,
    BadCount,
    Truncated,
    BadName,
    BadOffsets,
    Overlap,
    Duplicate,
    Checksum,
    TooManyEntries,
    ArchiveTooLarge,
}

/// One archive entry, borrowed from the archive bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub data: &'a [u8],
}

/// A parsed archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive<'a> {
    entries: Vec<Entry<'a>>,
}

/// FNV-1a, 32-bit. Used only to detect a corrupted image, not for security.
pub fn checksum(data: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for &b in data {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Checks the initrd path rules: UTF-8, 1..=64 bytes, relative, `/` separated,
/// no empty, `.` or `..` component, no NUL or control bytes.
pub fn valid_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_NAME {
        return false;
    }
    if name.starts_with('/') || name.ends_with('/') {
        return false;
    }
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        if part.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\') {
            return false;
        }
    }
    true
}

impl<'a> Archive<'a> {
    /// Parses and validates an archive.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::TooShort);
        }
        if &bytes[..8] != MAGIC {
            return Err(Error::BadMagic);
        }
        let version = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        if version != VERSION {
            return Err(Error::BadVersion);
        }
        let count = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        if count == 0 {
            return Err(Error::BadCount);
        }
        if count > MAX_ENTRIES {
            return Err(Error::TooManyEntries);
        }
        let table_end = HEADER_LEN
            .checked_add(count.checked_mul(ENTRY_LEN).ok_or(Error::BadCount)?)
            .ok_or(Error::BadCount)?;
        if table_end > bytes.len() {
            return Err(Error::Truncated);
        }
        let mut entries: Vec<Entry<'a>> = Vec::with_capacity(count);
        let mut ranges: Vec<(usize, usize)> = Vec::with_capacity(count * 2);
        for i in 0..count {
            let at = HEADER_LEN + i * ENTRY_LEN;
            let rec = &bytes[at..at + ENTRY_LEN];
            let name_len = u16::from_le_bytes([rec[0], rec[1]]) as usize;
            let reserved = u16::from_le_bytes([rec[2], rec[3]]);
            if reserved != 0 {
                return Err(Error::BadOffsets);
            }
            let name_off = u32::from_le_bytes([rec[4], rec[5], rec[6], rec[7]]) as usize;
            let data_off = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
            let data_len = u32::from_le_bytes([rec[12], rec[13], rec[14], rec[15]]) as usize;
            let want = u32::from_le_bytes([rec[16], rec[17], rec[18], rec[19]]);
            if name_len == 0 || name_len > MAX_NAME {
                return Err(Error::BadName);
            }
            let name_end = name_off.checked_add(name_len).ok_or(Error::BadOffsets)?;
            let data_end = data_off.checked_add(data_len).ok_or(Error::BadOffsets)?;
            if name_off < table_end || data_off < table_end {
                return Err(Error::BadOffsets);
            }
            if name_end > bytes.len() || data_end > bytes.len() {
                return Err(Error::Truncated);
            }
            if name_off < data_end && data_off < name_end {
                return Err(Error::Overlap);
            }
            for &(s, e) in &ranges {
                if (name_off < e && s < name_end) || (data_off < e && s < data_end) {
                    return Err(Error::Overlap);
                }
            }
            let name_bytes = &bytes[name_off..name_end];
            let Ok(name) = core::str::from_utf8(name_bytes) else {
                return Err(Error::BadName);
            };
            if !valid_name(name) {
                return Err(Error::BadName);
            }
            if entries.iter().any(|e| e.name == name) {
                return Err(Error::Duplicate);
            }
            let data = &bytes[data_off..data_end];
            if checksum(data) != want {
                return Err(Error::Checksum);
            }
            ranges.push((name_off, name_end));
            ranges.push((data_off, data_end));
            entries.push(Entry { name, data });
        }
        Ok(Self { entries })
    }

    pub fn entries(&self) -> &[Entry<'a>] {
        &self.entries
    }

    /// The bytes of the entry named `name`, if present.
    pub fn find(&self, name: &str) -> Option<&'a [u8]> {
        self.entries.iter().find(|e| e.name == name).map(|e| e.data)
    }
}

/// Builds an archive. Used by `kernel/build.rs`; tests use it to make fixtures.
#[derive(Debug, Default)]
pub struct Builder<'a> {
    entries: Vec<(&'a str, &'a [u8])>,
}

impl<'a> Builder<'a> {
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Adds one file. Names are checked with [`valid_name`]; duplicates are refused.
    pub fn add(&mut self, name: &'a str, data: &'a [u8]) -> Result<(), Error> {
        if !valid_name(name) {
            return Err(Error::BadName);
        }
        if self.entries.iter().any(|(n, _)| *n == name) {
            return Err(Error::Duplicate);
        }
        if self.entries.len() >= MAX_ENTRIES {
            return Err(Error::TooManyEntries);
        }
        self.entries.push((name, data));
        Ok(())
    }

    /// Produces the archive bytes.
    pub fn finish(self) -> Result<Vec<u8>, Error> {
        if self.entries.is_empty() {
            return Err(Error::BadCount);
        }
        let table_end = HEADER_LEN + self.entries.len() * ENTRY_LEN;
        let mut total = table_end;
        for (name, data) in &self.entries {
            total = total
                .checked_add(name.len())
                .and_then(|n| n.checked_add(data.len()))
                .ok_or(Error::ArchiveTooLarge)?;
        }
        if total > MAX_ARCHIVE {
            return Err(Error::ArchiveTooLarge);
        }
        let mut out = alloc::vec![0u8; total];
        out[..8].copy_from_slice(MAGIC);
        out[8..12].copy_from_slice(&VERSION.to_le_bytes());
        out[12..16].copy_from_slice(&(self.entries.len() as u32).to_le_bytes());
        let mut cursor = table_end;
        for (i, (name, data)) in self.entries.iter().enumerate() {
            let name_off = cursor;
            out[name_off..name_off + name.len()].copy_from_slice(name.as_bytes());
            cursor += name.len();
            let data_off = cursor;
            out[data_off..data_off + data.len()].copy_from_slice(data);
            cursor += data.len();
            let at = HEADER_LEN + i * ENTRY_LEN;
            let rec = &mut out[at..at + ENTRY_LEN];
            rec[0..2].copy_from_slice(&(name.len() as u16).to_le_bytes());
            rec[2..4].copy_from_slice(&0u16.to_le_bytes());
            rec[4..8].copy_from_slice(&(name_off as u32).to_le_bytes());
            rec[8..12].copy_from_slice(&(data_off as u32).to_le_bytes());
            rec[12..16].copy_from_slice(&(data.len() as u32).to_le_bytes());
            rec[16..20].copy_from_slice(&checksum(data).to_le_bytes());
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut b = Builder::new();
        b.add("system/hearth.elf", b"HEARTH").unwrap();
        b.add("services/hello.manifest", b"name = hello\n").unwrap();
        b.add("programs/hello-c.elf", b"CELF-DATA").unwrap();
        b.finish().unwrap()
    }

    #[test]
    fn roundtrip_and_find() {
        let bytes = sample();
        let a = Archive::parse(&bytes).unwrap();
        assert_eq!(a.entries().len(), 3);
        assert_eq!(a.find("system/hearth.elf"), Some(&b"HEARTH"[..]));
        assert_eq!(
            a.find("services/hello.manifest"),
            Some(&b"name = hello\n"[..])
        );
        assert_eq!(a.find("programs/hello-c.elf"), Some(&b"CELF-DATA"[..]));
        assert_eq!(a.find("missing"), None);
    }

    #[test]
    fn builder_rejects_bad_and_duplicate_names() {
        let mut b = Builder::new();
        assert_eq!(b.add("", b"x"), Err(Error::BadName));
        assert_eq!(b.add("/abs", b"x"), Err(Error::BadName));
        assert_eq!(b.add("../x", b"x"), Err(Error::BadName));
        assert_eq!(b.add("a//b", b"x"), Err(Error::BadName));
        assert_eq!(b.add("a/./b", b"x"), Err(Error::BadName));
        assert_eq!(b.add("a\\b", b"x"), Err(Error::BadName));
        assert_eq!(b.add("a\0b", b"x"), Err(Error::BadName));
        let long = "a".repeat(MAX_NAME + 1);
        assert_eq!(b.add(&long, b"x"), Err(Error::BadName));
        b.add("a", b"1").unwrap();
        assert_eq!(b.add("a", b"2"), Err(Error::Duplicate));
        assert_eq!(Builder::new().finish(), Err(Error::BadCount));
    }

    #[test]
    fn parse_refuses_corruption() {
        let valid = sample();
        let mut bad = valid.clone();
        bad[0] ^= 0xff;
        assert_eq!(Archive::parse(&bad).unwrap_err(), Error::BadMagic);
        let mut bad = valid.clone();
        bad[9] = 9;
        assert_eq!(Archive::parse(&bad).unwrap_err(), Error::BadVersion);
        assert_eq!(Archive::parse(&valid[..10]).unwrap_err(), Error::TooShort);
        let mut bad = valid.clone();
        bad[12] = 0;
        bad[13] = 0;
        bad[14] = 0;
        bad[15] = 0;
        assert_eq!(Archive::parse(&bad).unwrap_err(), Error::BadCount);
        let mut bad = valid.clone();
        bad[12..16].copy_from_slice(&(MAX_ENTRIES as u32 + 1).to_le_bytes());
        assert_eq!(Archive::parse(&bad).unwrap_err(), Error::TooManyEntries);
        let mut bad = valid.clone();
        bad.truncate(valid.len() - 1);
        assert_eq!(Archive::parse(&bad).unwrap_err(), Error::Truncated);
        // Flip one byte of the first entry's data: checksum must catch it.
        let mut bad = valid.clone();
        let rec = &bad[HEADER_LEN..HEADER_LEN + ENTRY_LEN];
        let data_off = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]) as usize;
        bad[data_off] ^= 0x01;
        assert_eq!(Archive::parse(&bad).unwrap_err(), Error::Checksum);
        // A duplicate name in the table: append a second "a" and point entry 2 at it.
        let mut b = Builder::new();
        b.add("a", b"1").unwrap();
        b.add("b", b"2").unwrap();
        let mut dup = b.finish().unwrap();
        let new_name = dup.len() as u32;
        dup.extend_from_slice(b"a");
        let at = HEADER_LEN + ENTRY_LEN;
        dup[at..at + 2].copy_from_slice(&1u16.to_le_bytes());
        dup[at + 4..at + 8].copy_from_slice(&new_name.to_le_bytes());
        assert_eq!(Archive::parse(&dup).unwrap_err(), Error::Duplicate);
    }

    #[test]
    fn parse_refuses_overlap_and_bad_offsets() {
        let mut bytes = sample();
        let first_data = &bytes[HEADER_LEN..HEADER_LEN + ENTRY_LEN];
        let data_off =
            u32::from_le_bytes([first_data[8], first_data[9], first_data[10], first_data[11]]);
        // Second entry's name starts inside the first entry's data.
        let at = HEADER_LEN + ENTRY_LEN;
        bytes[at + 4..at + 8].copy_from_slice(&data_off.to_le_bytes());
        let err = Archive::parse(&bytes).unwrap_err();
        assert!(matches!(
            err,
            Error::Overlap | Error::Checksum | Error::BadName
        ));
        // An offset below the table.
        let mut bytes = sample();
        bytes[HEADER_LEN + 4..HEADER_LEN + 8].copy_from_slice(&0u32.to_le_bytes());
        let _ = Archive::parse(&bytes).unwrap_err();
        // Reserved field must be zero.
        let mut bytes = sample();
        bytes[HEADER_LEN + 2] = 1;
        assert_eq!(Archive::parse(&bytes).unwrap_err(), Error::BadOffsets);
    }

    #[test]
    fn max_name_and_entry_limits() {
        let mut b = Builder::new();
        let name = "a".repeat(MAX_NAME);
        b.add(&name, b"").unwrap();
        let bytes = b.finish().unwrap();
        assert_eq!(Archive::parse(&bytes).unwrap().find(&name), Some(&[][..]));
        // Empty data has checksum 0x811c_9dc5 and must still parse.
        assert_eq!(checksum(b""), 0x811c_9dc5);
    }

    #[test]
    fn fuzz_mutated_archives_never_panic() {
        let valid = sample();
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..5000 {
            let mut bytes = valid.clone();
            let flips = (next() % 4 + 1) as usize;
            for _ in 0..flips {
                let at = (next() as usize) % bytes.len();
                bytes[at] ^= (next() as u8) | 1;
            }
            let _ = Archive::parse(&bytes);
        }
        for len in 0..valid.len() {
            let _ = Archive::parse(&valid[..len]);
        }
        let mut big = valid.clone();
        big.push(0);
        assert!(Archive::parse(&big).is_ok());
    }
}
