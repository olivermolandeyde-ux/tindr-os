// SPDX-License-Identifier: Apache-2.0
//! Read-only system images (`ZELSYS1`, M15 T1) and A/B update metadata.
//!
//! A system image is a sealed container: no code in the running system may
//! mutate it. The layout is fixed and little-endian.
//!
//! Header, 256 bytes:
//! - 0..8: magic `ZELSYS1\0`
//! - 8..12: format version (1)
//! - 12..16: flags (must be 0)
//! - 16..20: file count (1..=1024)
//! - 20..24: file table length in bytes (`file_count * 160`)
//! - 24..32: build id (nonzero)
//! - 32..64: canonical version text `major.minor.patch`, zero padded
//! - 64..96: SHA-256 of the payload (file table + file data)
//! - 96..100: CRC-32 of the payload
//! - 100..104: CRC-32 of the header (bytes 0..100, four zero bytes, 104..112)
//! - 104..112: total image length in bytes (must equal the slice length)
//! - 112..256: reserved (must be 0)
//!
//! Payload:
//! - `file_count` entries of 160 bytes:
//!   - 0..2: path length (1..=96)
//!   - 2..4: flags (must be 0)
//!   - 4..8: reserved (must be 0)
//!   - 8..16: absolute byte offset of the file data
//!   - 16..24: file length (0..=64 MiB)
//!   - 24..56: SHA-256 of the file data
//!   - 56..64: reserved (must be 0)
//!   - 64..160: UTF-8 relative path, zero padded
//! - file data, packed contiguously in the same order as the table.
//!
//! Entries must be sorted strictly by path and file data has no gaps or
//! overlap. Every limit and checksum is validated by [`SystemImage::parse`],
//! which never panics on malformed input. SHA-256 comes from the reviewed
//! `sha2` crate; CRC-32 is only a fast integrity check.

#![no_std]

#[cfg(test)]
extern crate std;

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use sha2::{Digest, Sha256};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ab_tests;

pub mod ab;
pub mod disk;

/// Magic at the start of every system image.
pub const MAGIC: &[u8; 8] = b"ZELSYS1\0";
/// System image format version written and accepted by this crate.
pub const VERSION: u32 = 1;
/// Fixed header length.
pub const HEADER_LEN: usize = 256;
/// Fixed file-table entry length.
pub const ENTRY_LEN: usize = 160;
/// Longest path in bytes.
pub const MAX_PATH: usize = 96;
/// Largest number of files in one image.
pub const MAX_FILES: usize = 1024;
/// Largest single file in bytes.
pub const MAX_FILE_SIZE: u64 = 64 * 1024 * 1024;
/// Largest complete image in bytes.
pub const MAX_IMAGE_SIZE: usize = 256 * 1024 * 1024;
/// Offset of the path bytes inside a table entry.
const ENTRY_PATH: usize = 64;

/// A semantic version `major.minor.patch` with 16-bit components.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl Version {
    /// Parses a canonical `major.minor.patch` string: ASCII digits only and
    /// no leading zeros except for zero itself.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let bytes = text.as_bytes();
        if bytes.is_empty() || bytes.len() > 17 {
            return Err(Error::BadVersionText);
        }
        let mut parts = text.split('.');
        let major = parse_part(parts.next().ok_or(Error::BadVersionText)?)?;
        let minor = parse_part(parts.next().ok_or(Error::BadVersionText)?)?;
        let patch = parse_part(parts.next().ok_or(Error::BadVersionText)?)?;
        if parts.next().is_some() {
            return Err(Error::BadVersionText);
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }

    /// Canonical text for this version.
    pub fn to_text(self) -> String {
        let mut out = String::new();
        push_u16(&mut out, self.major);
        out.push('.');
        push_u16(&mut out, self.minor);
        out.push('.');
        push_u16(&mut out, self.patch);
        out
    }

    /// Encodes the version into the fixed 32-byte header field.
    fn encode_text(self) -> [u8; 32] {
        let text = self.to_text();
        let mut out = [0u8; 32];
        out[..text.len()].copy_from_slice(text.as_bytes());
        out
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

fn parse_part(text: &str) -> Result<u16, Error> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > 5 || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(Error::BadVersionText);
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return Err(Error::BadVersionText);
    }
    let mut value = 0u32;
    for &b in bytes {
        value = value * 10 + u32::from(b - b'0');
    }
    u16::try_from(value).map_err(|_| Error::BadVersionText)
}

fn push_u16(out: &mut String, value: u16) {
    let mut digits = [0u8; 5];
    let mut n = value;
    let mut len = 0;
    loop {
        digits[len] = b'0' + (n % 10) as u8;
        n /= 10;
        len += 1;
        if n == 0 {
            break;
        }
    }
    for i in (0..len).rev() {
        out.push(char::from(digits[i]));
    }
}

/// Why a system image or update operation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Slice is shorter than the 256-byte header.
    TooShort,
    /// Image is larger than 256 MiB.
    TooLarge,
    /// Magic is not `ZELSYS1\0`.
    BadMagic,
    /// Unsupported format version.
    BadVersion,
    /// Header flags are not zero.
    BadFlags,
    /// Reserved header bytes are not zero.
    BadReserved,
    /// Header CRC-32 does not match.
    BadHeaderCrc,
    /// Declared total length is larger than the slice.
    Truncated,
    /// Declared total length is smaller than the slice.
    TrailingData,
    /// File count is zero.
    NoFiles,
    /// File count exceeds 1024.
    TooManyFiles,
    /// Table length is not `file_count * 160`.
    BadTableLength,
    /// Version text is not canonical `major.minor.patch`.
    BadVersionText,
    /// Build id is zero.
    BadBuildId,
    /// Payload CRC-32 does not match.
    BadPayloadCrc,
    /// Payload SHA-256 does not match.
    BadPayloadHash,
    /// Entry path length is zero or over 96.
    BadPathLength,
    /// Entry flags are not zero.
    BadEntryFlags,
    /// Entry reserved bytes are not zero.
    BadEntryReserved,
    /// Entry path is empty, absolute, or contains a bad component.
    BadPath,
    /// Bytes after the path inside its entry are not zero.
    BadPathPadding,
    /// Paths are not in strictly increasing order.
    PathsNotSorted,
    /// The same path appears twice.
    DuplicatePath,
    /// File data offset is not the next packed offset.
    BadOffset,
    /// File length exceeds 64 MiB.
    BadFileSize,
    /// Entry lengths overflow the image or exceed its limit.
    ImageTooLarge,
    /// File content SHA-256 does not match its entry.
    BadFileHash,
    /// A file with this path already exists in the builder.
    DuplicateAdded,
}

impl Error {
    /// A short stable text for logs and test failures.
    pub fn message(self) -> &'static str {
        match self {
            Error::TooShort => "image is shorter than its header",
            Error::TooLarge => "image exceeds 256 MiB",
            Error::BadMagic => "image magic is not ZELSYS1",
            Error::BadVersion => "unsupported image format version",
            Error::BadFlags => "image flags are not zero",
            Error::BadReserved => "reserved header bytes are not zero",
            Error::BadHeaderCrc => "header CRC-32 does not match",
            Error::Truncated => "image length is shorter than the header says",
            Error::TrailingData => "image has bytes after its declared length",
            Error::NoFiles => "system image has no files",
            Error::TooManyFiles => "system image has more than 1024 files",
            Error::BadTableLength => "file table length does not match the file count",
            Error::BadVersionText => "version is not canonical major.minor.patch",
            Error::BadBuildId => "build id is zero",
            Error::BadPayloadCrc => "payload CRC-32 does not match",
            Error::BadPayloadHash => "payload SHA-256 does not match",
            Error::BadPathLength => "entry path length is zero or over 96",
            Error::BadEntryFlags => "entry flags are not zero",
            Error::BadEntryReserved => "entry reserved bytes are not zero",
            Error::BadPath => "entry path is not a normalized relative UTF-8 path",
            Error::BadPathPadding => "entry path padding is not zero",
            Error::PathsNotSorted => "entries are not sorted by path",
            Error::DuplicatePath => "entry path appears twice",
            Error::BadOffset => "file data offset is not the next packed offset",
            Error::BadFileSize => "file length exceeds 64 MiB",
            Error::ImageTooLarge => "image contents exceed 256 MiB",
            Error::BadFileHash => "file SHA-256 does not match its entry",
            Error::DuplicateAdded => "file path was already added to the builder",
        }
    }
}

/// Computes SHA-256 with the reviewed `sha2` crate.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let out = hasher.finalize();
    let mut digest = [0u8; 32];
    digest.copy_from_slice(&out);
    digest
}

/// CRC-32 (IEEE, reflected polynomial `0xedb88320`), matching `zelqa-fs`.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// Checks whether `path` is a normalized relative UTF-8 path and returns it.
pub fn validate_path(path: &str) -> Result<(), Error> {
    let bytes = path.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_PATH {
        return Err(Error::BadPathLength);
    }
    if bytes[0] == b'/' || bytes[bytes.len() - 1] == b'/' {
        return Err(Error::BadPath);
    }
    for &b in bytes {
        if b == 0 || b == b'\\' || b < 0x20 || b == 0x7f {
            return Err(Error::BadPath);
        }
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(Error::BadPath);
        }
    }
    Ok(())
}

fn read_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn read_u64(bytes: &[u8], at: usize) -> u64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(raw)
}

/// CRC-32 of the header with its own CRC field treated as zero.
/// Callers must pass a slice of at least 112 bytes.
fn compute_header_crc(header: &[u8]) -> u32 {
    let mut combined = Vec::with_capacity(108);
    combined.extend_from_slice(&header[..100]);
    combined.extend_from_slice(&[0u8; 4]);
    combined.extend_from_slice(&header[104..112]);
    crc32(&combined)
}

/// One decoded table entry plus its packed offset and size.
struct TableEntry<'a> {
    file: File<'a>,
    offset: u64,
    size: u64,
}

/// One validated file in a system image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File<'a> {
    pub path: &'a str,
    pub data: &'a [u8],
    pub sha256: [u8; 32],
}

/// A parsed, fully validated read-only system image borrowing its bytes.
#[derive(Clone, Copy, Debug)]
pub struct SystemImage<'a> {
    bytes: &'a [u8],
    version: Version,
    version_text: &'a str,
    build_id: u64,
    file_count: usize,
    table_len: usize,
    payload_sha256: [u8; 32],
    payload_crc32: u32,
}

impl<'a> SystemImage<'a> {
    /// Parses and validates a complete ZELSYS1 image. Every field, limit,
    /// checksum and per-file hash is checked; malformed input returns an error.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::TooShort);
        }
        if bytes.len() > MAX_IMAGE_SIZE {
            return Err(Error::TooLarge);
        }
        if &bytes[..8] != MAGIC {
            return Err(Error::BadMagic);
        }
        if read_u32(bytes, 8) != VERSION {
            return Err(Error::BadVersion);
        }
        if read_u32(bytes, 12) != 0 {
            return Err(Error::BadFlags);
        }
        if bytes[112..HEADER_LEN].iter().any(|&b| b != 0) {
            return Err(Error::BadReserved);
        }
        if read_u32(bytes, 100) != compute_header_crc(bytes) {
            return Err(Error::BadHeaderCrc);
        }
        let total_len = read_u64(bytes, 104);
        if total_len > bytes.len() as u64 {
            return Err(Error::Truncated);
        }
        if total_len < bytes.len() as u64 {
            return Err(Error::TrailingData);
        }
        let count = read_u32(bytes, 16) as usize;
        if count == 0 {
            return Err(Error::NoFiles);
        }
        if count > MAX_FILES {
            return Err(Error::TooManyFiles);
        }
        let table_len = read_u32(bytes, 20) as usize;
        if table_len != count * ENTRY_LEN {
            return Err(Error::BadTableLength);
        }
        let build_id = read_u64(bytes, 24);
        if build_id == 0 {
            return Err(Error::BadBuildId);
        }
        let version_text_bytes = &bytes[32..64];
        let text_len = version_text_bytes
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(version_text_bytes.len());
        if text_len == 0 || version_text_bytes[text_len..].iter().any(|&b| b != 0) {
            return Err(Error::BadVersionText);
        }
        let version_text = core::str::from_utf8(&version_text_bytes[..text_len])
            .map_err(|_| Error::BadVersionText)?;
        let version = Version::parse(version_text)?;
        if version.encode_text() != version_text_bytes {
            return Err(Error::BadVersionText);
        }
        let payload = &bytes[HEADER_LEN..];
        let stored_crc = read_u32(bytes, 96);
        if crc32(payload) != stored_crc {
            return Err(Error::BadPayloadCrc);
        }
        let mut stored_sha = [0u8; 32];
        stored_sha.copy_from_slice(&bytes[64..96]);
        if sha256(payload) != stored_sha {
            return Err(Error::BadPayloadHash);
        }
        let files = FileTable {
            bytes,
            count,
            table_len,
        };
        files.validate()?;
        Ok(Self {
            bytes,
            version,
            version_text,
            build_id,
            file_count: count,
            table_len,
            payload_sha256: stored_sha,
            payload_crc32: stored_crc,
        })
    }

    /// Declared system version.
    pub fn version(&self) -> Version {
        self.version
    }

    /// Canonical version text stored in the image.
    pub fn version_text(&self) -> &'a str {
        self.version_text
    }

    /// Build id stored in the image.
    pub fn build_id(&self) -> u64 {
        self.build_id
    }

    /// Number of files in the image.
    pub fn file_count(&self) -> usize {
        self.file_count
    }

    /// SHA-256 of the payload recorded in the header.
    pub fn payload_sha256(&self) -> [u8; 32] {
        self.payload_sha256
    }

    /// CRC-32 of the payload recorded in the header.
    pub fn payload_crc32(&self) -> u32 {
        self.payload_crc32
    }

    /// Complete validated image bytes.
    pub fn as_bytes(&self) -> &'a [u8] {
        self.bytes
    }

    /// Returns file `index`, or `None` when out of range.
    pub fn file(&self, index: usize) -> Option<File<'a>> {
        if index >= self.file_count {
            return None;
        }
        let table = FileTable {
            bytes: self.bytes,
            count: self.file_count,
            table_len: self.table_len,
        };
        table.entry(index).ok().map(|e| e.file)
    }

    /// Looks up a file by exact normalized path using binary search.
    pub fn find(&self, path: &str) -> Option<File<'a>> {
        let table = FileTable {
            bytes: self.bytes,
            count: self.file_count,
            table_len: self.table_len,
        };
        table.find(path).ok()
    }

    /// Returns the bytes of `path`, or `None` when it is not in the image.
    pub fn read(&self, path: &str) -> Option<&'a [u8]> {
        self.find(path).map(|f| f.data)
    }
}

/// Decoded view over the validated file table.
struct FileTable<'a> {
    bytes: &'a [u8],
    count: usize,
    table_len: usize,
}

impl<'a> FileTable<'a> {
    fn validate(&self) -> Result<(), Error> {
        let data_start = HEADER_LEN
            .checked_add(self.table_len)
            .ok_or(Error::ImageTooLarge)?;
        if data_start > self.bytes.len() {
            return Err(Error::Truncated);
        }
        let mut expected_offset = data_start as u64;
        let mut previous: Option<&'a [u8]> = None;
        for index in 0..self.count {
            let entry = self.entry(index)?;
            let path = entry.file.path;
            if let Some(prev) = previous {
                match prev.cmp(path.as_bytes()) {
                    core::cmp::Ordering::Less => {}
                    core::cmp::Ordering::Equal => return Err(Error::DuplicatePath),
                    core::cmp::Ordering::Greater => return Err(Error::PathsNotSorted),
                }
            }
            previous = Some(path.as_bytes());
            if entry.offset != expected_offset {
                return Err(Error::BadOffset);
            }
            if entry.size > MAX_FILE_SIZE {
                return Err(Error::BadFileSize);
            }
            expected_offset = expected_offset
                .checked_add(entry.size)
                .ok_or(Error::ImageTooLarge)?;
            if expected_offset > self.bytes.len() as u64 {
                return Err(Error::Truncated);
            }
            if sha256(entry.file.data) != entry.file.sha256 {
                return Err(Error::BadFileHash);
            }
        }
        if expected_offset != self.bytes.len() as u64 {
            return Err(Error::ImageTooLarge);
        }
        Ok(())
    }

    fn entry(&self, index: usize) -> Result<TableEntry<'a>, Error> {
        let base = HEADER_LEN + index * ENTRY_LEN;
        let raw = self
            .bytes
            .get(base..base + ENTRY_LEN)
            .ok_or(Error::Truncated)?;
        let path_len = read_u16(raw, 0) as usize;
        if path_len == 0 || path_len > MAX_PATH {
            return Err(Error::BadPathLength);
        }
        if read_u16(raw, 2) != 0 {
            return Err(Error::BadEntryFlags);
        }
        if read_u32(raw, 4) != 0 || read_u64(raw, 56) != 0 {
            return Err(Error::BadEntryReserved);
        }
        let offset = read_u64(raw, 8);
        let size = read_u64(raw, 16);
        let mut digest = [0u8; 32];
        digest.copy_from_slice(&raw[24..56]);
        let path_bytes = &raw[ENTRY_PATH..ENTRY_PATH + path_len];
        if raw[ENTRY_PATH + path_len..].iter().any(|&b| b != 0) {
            return Err(Error::BadPathPadding);
        }
        let path = core::str::from_utf8(path_bytes).map_err(|_| Error::BadPath)?;
        validate_path(path)?;
        if size > MAX_FILE_SIZE {
            return Err(Error::BadFileSize);
        }
        let start = usize::try_from(offset).map_err(|_| Error::BadOffset)?;
        let len = usize::try_from(size).map_err(|_| Error::BadFileSize)?;
        let end = start.checked_add(len).ok_or(Error::BadFileSize)?;
        let data = self.bytes.get(start..end).ok_or(Error::Truncated)?;
        Ok(TableEntry {
            file: File {
                path,
                data,
                sha256: digest,
            },
            offset,
            size,
        })
    }

    fn find(&self, path: &str) -> Result<File<'a>, Error> {
        let mut lo = 0usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let entry = self.entry(mid)?;
            match entry.file.path.cmp(path) {
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
                core::cmp::Ordering::Equal => return Ok(entry.file),
            }
        }
        Err(Error::BadPath)
    }
}

/// Builds a canonical ZELSYS1 image in memory.
#[derive(Debug)]
pub struct SystemBuilder {
    version: Version,
    build_id: u64,
    files: Vec<(String, Vec<u8>)>,
}

impl SystemBuilder {
    /// Creates a builder for `version` and a nonzero `build_id`.
    pub fn new(version: Version, build_id: u64) -> Result<Self, Error> {
        if build_id == 0 {
            return Err(Error::BadBuildId);
        }
        Ok(Self {
            version,
            build_id,
            files: Vec::new(),
        })
    }

    /// Adds one file. Paths are sorted by `build`; duplicates are refused.
    pub fn add(&mut self, path: &str, data: &[u8]) -> Result<(), Error> {
        validate_path(path)?;
        if data.len() as u64 > MAX_FILE_SIZE {
            return Err(Error::BadFileSize);
        }
        if self.files.iter().any(|(p, _)| p == path) {
            return Err(Error::DuplicateAdded);
        }
        self.files.push((String::from(path), data.to_vec()));
        Ok(())
    }

    /// Produces the complete canonical image bytes.
    pub fn build(self) -> Result<Vec<u8>, Error> {
        if self.files.is_empty() {
            return Err(Error::NoFiles);
        }
        if self.files.len() > MAX_FILES {
            return Err(Error::TooManyFiles);
        }
        let mut files = self.files;
        files.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let table_len = files.len() * ENTRY_LEN;
        let data_start = HEADER_LEN + table_len;
        let mut total_len = data_start;
        for (_, data) in &files {
            total_len = total_len
                .checked_add(data.len())
                .ok_or(Error::ImageTooLarge)?;
        }
        if total_len > MAX_IMAGE_SIZE {
            return Err(Error::ImageTooLarge);
        }
        let mut payload = Vec::with_capacity(total_len - HEADER_LEN);
        let mut offset = data_start as u64;
        for (path, data) in &files {
            let path_bytes = path.as_bytes();
            let mut entry = [0u8; ENTRY_LEN];
            entry[0..2].copy_from_slice(&(path_bytes.len() as u16).to_le_bytes());
            entry[8..16].copy_from_slice(&offset.to_le_bytes());
            entry[16..24].copy_from_slice(&(data.len() as u64).to_le_bytes());
            entry[24..56].copy_from_slice(&sha256(data));
            entry[ENTRY_PATH..ENTRY_PATH + path_bytes.len()].copy_from_slice(path_bytes);
            payload.extend_from_slice(&entry);
            offset += data.len() as u64;
        }
        for (_, data) in &files {
            payload.extend_from_slice(data);
        }
        let payload_sha = sha256(&payload);
        let payload_crc = crc32(&payload);
        let mut header = [0u8; HEADER_LEN];
        header[..8].copy_from_slice(MAGIC);
        header[8..12].copy_from_slice(&VERSION.to_le_bytes());
        header[16..20].copy_from_slice(&(files.len() as u32).to_le_bytes());
        header[20..24].copy_from_slice(&(table_len as u32).to_le_bytes());
        header[24..32].copy_from_slice(&self.build_id.to_le_bytes());
        header[32..64].copy_from_slice(&self.version.encode_text());
        header[64..96].copy_from_slice(&payload_sha);
        header[96..100].copy_from_slice(&payload_crc.to_le_bytes());
        header[104..112].copy_from_slice(&(total_len as u64).to_le_bytes());
        let header_crc = compute_header_crc(&header);
        header[100..104].copy_from_slice(&header_crc.to_le_bytes());
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(&header);
        out.extend_from_slice(&payload);
        Ok(out)
    }
}
