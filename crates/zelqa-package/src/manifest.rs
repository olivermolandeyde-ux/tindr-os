// SPDX-License-Identifier: Apache-2.0
//! The `ZELQAPK1` manifest: strict line-based text with bounded fields.
//!
//! Each non-empty line is either a comment (`#...`) or `key = value`. Required
//! single-value fields are `name`, `version`, `entry` and `sha256`. Every other
//! line is one permission:
//!
//! - `perm.file.read = /absolute/path`
//! - `perm.file.write = /absolute/path`
//! - `perm.net = udp` or `perm.net = tcp`
//! - `perm.device = hhhh:hhhh` (vendor:device in lowercase hex)
//! - `perm.registry = name`
//! - `perm.gate = name`

use alloc::vec::Vec;

use crate::{Error, hex_val, parse_hex_digest};

/// Largest manifest text accepted, in bytes.
pub const MAX_MANIFEST: usize = 4096;
/// Longest package name accepted.
pub const MAX_NAME: usize = 48;
/// Longest entry path accepted.
pub const MAX_ENTRY: usize = 64;
/// Longest file permission path accepted.
pub const MAX_PATH: usize = 128;
/// Longest registry or gate name accepted.
pub const MAX_IDENT: usize = 48;
/// Most permission lines in one manifest.
pub const MAX_PERMISSIONS: usize = 32;
/// Most entries in one permission list.
pub const MAX_PERMISSION_ENTRIES: usize = 16;

/// A semantic `major.minor.patch` version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl Version {
    /// Parses `major.minor.patch`, each 0..=65535 with no leading zeros.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let major = parse_part(parts.next()?)?;
        let minor = parse_part(parts.next()?)?;
        let patch = parse_part(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }
}

fn parse_part(part: &str) -> Option<u16> {
    let bytes = part.as_bytes();
    if bytes.is_empty() || bytes.len() > 5 {
        return None;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return None;
    }
    if bytes.iter().any(|b| !b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u16>().ok()
}

/// The permissions a manifest requests. Empty means the app gets no file,
/// network, device, registry or gate access at all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Permissions<'a> {
    pub file_read: Vec<&'a str>,
    pub file_write: Vec<&'a str>,
    pub udp: bool,
    pub tcp: bool,
    pub devices: Vec<(u16, u16)>,
    pub registry: Vec<&'a str>,
    pub gates: Vec<&'a str>,
}

impl Permissions<'_> {
    /// Total number of permission entries of every kind.
    pub fn total(&self) -> usize {
        self.file_read.len()
            + self.file_write.len()
            + self.devices.len()
            + self.registry.len()
            + self.gates.len()
            + usize::from(self.udp)
            + usize::from(self.tcp)
    }

    /// True when the manifest asks for nothing beyond running its own code.
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }
}

/// A parsed manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest<'a> {
    pub name: &'a str,
    pub version: Version,
    pub entry: &'a str,
    pub elf_sha256: [u8; 32],
    pub permissions: Permissions<'a>,
}

/// True when `name` is a valid package name: 1..=48 lowercase ASCII letters,
/// digits, `-`, `_` or `.`, starting and ending with a letter or digit and
/// never containing `..`.
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_NAME {
        return false;
    }
    let alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !alnum(bytes[0]) || !alnum(bytes[bytes.len() - 1]) {
        return false;
    }
    if !bytes
        .iter()
        .all(|&b| alnum(b) || b == b'-' || b == b'_' || b == b'.')
    {
        return false;
    }
    !name.contains("..")
}

/// True when `name` is a valid registry or gate identifier.
pub fn valid_identifier(name: &str) -> bool {
    name.len() <= MAX_IDENT && valid_name(name)
}

/// True when `entry` is a safe relative path: 1..=64 bytes, `/` separated, no
/// empty, `.` or `..` component, no backslash or control byte.
pub fn valid_entry(entry: &str) -> bool {
    if entry.is_empty() || entry.len() > MAX_ENTRY {
        return false;
    }
    if entry.starts_with('/') || entry.ends_with('/') {
        return false;
    }
    for part in entry.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        if part.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\') {
            return false;
        }
    }
    true
}

/// True when `path` is a normalized absolute file permission path: starts with
/// `/`, no trailing `/`, no empty, `.` or `..` component, at most 128 bytes.
/// The bare root `/` is not accepted as a permission path.
pub fn valid_file_path(path: &str) -> bool {
    if path.len() < 2 || path.len() > MAX_PATH {
        return false;
    }
    if !path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    for part in path[1..].split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        if part.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\') {
            return false;
        }
    }
    true
}

/// Parses `hhhh:hhhh` in lowercase hex.
pub fn parse_device(text: &str) -> Option<(u16, u16)> {
    let bytes = text.as_bytes();
    if bytes.len() != 9 || bytes[4] != b':' {
        return None;
    }
    let mut digits = [0u8; 8];
    let mut n = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        if i == 4 {
            continue;
        }
        digits[n] = hex_val(b)?;
        n += 1;
    }
    let value = |d: &[u8]| -> u16 {
        ((d[0] as u16) << 12) | ((d[1] as u16) << 8) | ((d[2] as u16) << 4) | d[3] as u16
    };
    Some((value(&digits[..4]), value(&digits[4..])))
}

fn add_unique<T: PartialEq>(list: &mut Vec<T>, value: T) -> Result<(), Error> {
    if list.contains(&value) {
        return Err(Error::DuplicatePermission);
    }
    if list.len() >= MAX_PERMISSION_ENTRIES {
        return Err(Error::TooManyPermissions);
    }
    list.push(value);
    Ok(())
}

impl<'a> Manifest<'a> {
    /// Parses and validates manifest text. Every failure is a distinct
    /// [`Error`] variant; the parser never panics.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.is_empty() {
            return Err(Error::ManifestEmpty);
        }
        if bytes.len() > MAX_MANIFEST {
            return Err(Error::ManifestTooLarge);
        }
        // Strict line endings and printable text only.
        if bytes.iter().any(|&b| (b < 0x20 && b != b'\n') || b == 0x7f) {
            return Err(Error::BadCharacter);
        }
        let text = core::str::from_utf8(bytes).map_err(|_| Error::BadUtf8)?;

        let mut name: Option<&'a str> = None;
        let mut version_text: Option<&'a str> = None;
        let mut entry: Option<&'a str> = None;
        let mut sha256_text: Option<&'a str> = None;
        let mut permissions = Permissions::default();
        let mut permission_lines = 0usize;

        for line in text.split('\n') {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once(" = ").ok_or(Error::BadLine)?;
            if key.is_empty() || value.is_empty() {
                return Err(Error::BadLine);
            }
            if key.bytes().any(|b| {
                !(b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'.'
                    || b == b'_'
                    || b == b'-')
            }) {
                return Err(Error::BadLine);
            }
            if value.starts_with(' ') || value.ends_with(' ') || value.starts_with('\t') {
                return Err(Error::BadCharacter);
            }
            let single = |slot: &mut Option<&'a str>| -> Result<&'a str, Error> {
                if slot.is_some() {
                    return Err(Error::DuplicateKey);
                }
                *slot = Some(value);
                Ok(value)
            };
            match key {
                "name" => {
                    let v = single(&mut name)?;
                    if !valid_name(v) {
                        return Err(Error::BadName);
                    }
                }
                "version" => {
                    let v = single(&mut version_text)?;
                    if Version::parse(v).is_none() {
                        return Err(Error::BadVersionString);
                    }
                }
                "entry" => {
                    let v = single(&mut entry)?;
                    if !valid_entry(v) {
                        return Err(Error::BadEntry);
                    }
                }
                "sha256" => {
                    let v = single(&mut sha256_text)?;
                    if parse_hex_digest(v).is_none() {
                        return Err(Error::BadSha256);
                    }
                }
                "perm.file.read" | "perm.file.write" | "perm.net" | "perm.device"
                | "perm.registry" | "perm.gate" => {
                    permission_lines += 1;
                    if permission_lines > MAX_PERMISSIONS {
                        return Err(Error::TooManyPermissions);
                    }
                    match key {
                        "perm.file.read" => {
                            if !valid_file_path(value) {
                                return Err(Error::BadPath);
                            }
                            add_unique(&mut permissions.file_read, value)?;
                        }
                        "perm.file.write" => {
                            if !valid_file_path(value) {
                                return Err(Error::BadPath);
                            }
                            add_unique(&mut permissions.file_write, value)?;
                        }
                        "perm.net" => match value {
                            "udp" => {
                                if permissions.udp {
                                    return Err(Error::DuplicatePermission);
                                }
                                permissions.udp = true;
                            }
                            "tcp" => {
                                if permissions.tcp {
                                    return Err(Error::DuplicatePermission);
                                }
                                permissions.tcp = true;
                            }
                            _ => return Err(Error::BadNet),
                        },
                        "perm.device" => {
                            let device = parse_device(value).ok_or(Error::BadDevice)?;
                            add_unique(&mut permissions.devices, device)?;
                        }
                        "perm.registry" => {
                            if !valid_identifier(value) {
                                return Err(Error::BadIdentifier);
                            }
                            add_unique(&mut permissions.registry, value)?;
                        }
                        "perm.gate" => {
                            if !valid_identifier(value) {
                                return Err(Error::BadIdentifier);
                            }
                            add_unique(&mut permissions.gates, value)?;
                        }
                        _ => return Err(Error::UnknownKey),
                    }
                }
                _ => return Err(Error::UnknownKey),
            }
        }

        let name = name.ok_or(Error::MissingField)?;
        let version_text = version_text.ok_or(Error::MissingField)?;
        let version = Version::parse(version_text).ok_or(Error::BadVersionString)?;
        let entry = entry.ok_or(Error::MissingField)?;
        let sha256_text = sha256_text.ok_or(Error::MissingField)?;
        let elf_sha256 = parse_hex_digest(sha256_text).ok_or(Error::BadSha256)?;
        Ok(Self {
            name,
            version,
            entry,
            elf_sha256,
            permissions,
        })
    }
}
