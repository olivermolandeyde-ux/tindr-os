// SPDX-License-Identifier: Apache-2.0
//! Application packages (`ZELQAPK1`, M14 T1/T2).
//!
//! A package is a signed container around one application ELF and its manifest.
//! The layout is fixed and little-endian:
//!
//! - bytes 0..8: magic `ZELQAPK1`
//! - bytes 8..12: format version (1)
//! - bytes 12..16: flags (must be 0)
//! - bytes 16..20: key id (nonzero; selects a root key without changing the format)
//! - bytes 20..24: manifest length (1..=4096)
//! - bytes 24..28: ELF length (1..=16 MiB)
//! - bytes 28..32: signature length (64, Ed25519)
//! - bytes 32..40: reserved (must be 0)
//! - next 64 bytes: the Ed25519 signature over the signing message
//! - next `manifest_len` bytes: the UTF-8 manifest text
//! - the remaining `elf_len` bytes: the application ELF
//!
//! The manifest is line-based text (`key = value`). It carries the name, version,
//! entry ELF name, the SHA-256 of the ELF as lowercase hex, and the least-privilege
//! permission list (file paths, network protocols, devices, registry names, gates).
//! The parser checks every field, length and bound and never panics on malformed
//! input. No cryptography is implemented here: SHA-256 and Ed25519 come from the
//! reviewed crates recorded in `docs/third-party.md`.
#![no_std]

#[cfg(test)]
extern crate std;

extern crate alloc;

use alloc::vec::Vec;
use sha2::{Digest, Sha256};

#[cfg(test)]
mod tests;

pub mod manifest;
pub mod verify;

pub use manifest::{MAX_MANIFEST, Manifest, Permissions, Version};
pub use verify::{RootKey, TEST_ROOT_KEY, TEST_ROOTS, sign_package, verify, verify_signature};

/// Magic at the start of every application package.
pub const MAGIC: &[u8; 8] = b"ZELQAPK1";
/// Package format version written and accepted by this crate.
pub const VERSION: u32 = 1;
/// Fixed header length.
pub const HEADER_LEN: usize = 40;
/// Ed25519 signature length.
pub const SIGNATURE_LEN: usize = 64;
/// Largest ELF image one package may carry.
pub const MAX_ELF: usize = 16 * 1024 * 1024;
/// Domain separator prefixed to every signing message (T2).
pub const SIGNING_DOMAIN: &[u8] = b"ZELQAPK1-SIGN-v1\0";
/// Root key id used by the test packages and the embedded test root key.
pub const TEST_KEY_ID: u32 = 1;

/// Why a package or manifest was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    // Container header and layout.
    TooShort,
    BadMagic,
    BadVersion,
    BadFlags,
    BadKeyId,
    BadSignatureLength,
    BadReserved,
    ManifestEmpty,
    ManifestTooLarge,
    ElfEmpty,
    ElfTooLarge,
    Truncated,
    TrailingData,
    ElfHashMismatch,
    // Manifest encoding and syntax.
    BadUtf8,
    BadLine,
    BadCharacter,
    UnknownKey,
    DuplicateKey,
    MissingField,
    TooManyPermissions,
    // Manifest field values.
    BadName,
    BadVersionString,
    BadEntry,
    BadSha256,
    BadPath,
    BadNet,
    BadDevice,
    BadIdentifier,
    DuplicatePermission,
    // Signature verification (T2).
    UnsupportedKey,
    SignatureInvalid,
}

impl Error {
    /// A short stable text for logs and test failures.
    pub fn message(self) -> &'static str {
        match self {
            Error::TooShort => "package is shorter than its header",
            Error::BadMagic => "package magic is not ZELQAPK1",
            Error::BadVersion => "unsupported package format version",
            Error::BadFlags => "package flags are not zero",
            Error::BadKeyId => "package key id is zero",
            Error::BadSignatureLength => "signature length is not 64",
            Error::BadReserved => "reserved header bytes are not zero",
            Error::ManifestEmpty => "manifest is empty",
            Error::ManifestTooLarge => "manifest exceeds 4096 bytes",
            Error::ElfEmpty => "ELF payload is empty",
            Error::ElfTooLarge => "ELF payload exceeds 16 MiB",
            Error::Truncated => "package ends before its declared parts",
            Error::TrailingData => "package has bytes after its declared parts",
            Error::ElfHashMismatch => "SHA-256 of the ELF does not match the manifest",
            Error::BadUtf8 => "manifest is not UTF-8",
            Error::BadLine => "manifest line is not `key = value`",
            Error::BadCharacter => "manifest has a carriage return or control byte",
            Error::UnknownKey => "manifest key is not known",
            Error::DuplicateKey => "manifest field appears more than once",
            Error::MissingField => "manifest is missing a required field",
            Error::TooManyPermissions => "manifest lists too many permissions",
            Error::BadName => "package name is not valid",
            Error::BadVersionString => "version is not major.minor.patch",
            Error::BadEntry => "entry path is not a valid relative path",
            Error::BadSha256 => "sha256 is not 64 lowercase hex digits",
            Error::BadPath => "file permission path is not a normalized absolute path",
            Error::BadNet => "network permission is not udp or tcp",
            Error::BadDevice => "device permission is not hhhh:hhhh",
            Error::BadIdentifier => "registry or gate name is not valid",
            Error::DuplicatePermission => "permission is listed more than once",
            Error::UnsupportedKey => "package key id has no trusted root key",
            Error::SignatureInvalid => "package signature does not verify",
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

/// Formats a digest as 64 lowercase hex digits.
pub fn hex_digest(digest: &[u8; 32]) -> [u8; 64] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = [0u8; 64];
    for (i, &b) in digest.iter().enumerate() {
        out[i * 2] = HEX[(b >> 4) as usize];
        out[i * 2 + 1] = HEX[(b & 0x0f) as usize];
    }
    out
}

/// Decodes exactly 64 lowercase hex digits.
pub fn parse_hex_digest(text: &str) -> Option<[u8; 32]> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = hex_val(bytes[i * 2])?;
        let lo = hex_val(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

/// Value of one lowercase hex digit.
pub(crate) fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

/// Builds the 40-byte header for the given sizes and key.
pub fn header_bytes(key_id: u32, manifest_len: u32, elf_len: u32) -> [u8; HEADER_LEN] {
    let mut out = [0u8; HEADER_LEN];
    out[..8].copy_from_slice(MAGIC);
    out[8..12].copy_from_slice(&VERSION.to_le_bytes());
    out[12..16].copy_from_slice(&0u32.to_le_bytes());
    out[16..20].copy_from_slice(&key_id.to_le_bytes());
    out[20..24].copy_from_slice(&manifest_len.to_le_bytes());
    out[24..28].copy_from_slice(&elf_len.to_le_bytes());
    out[28..32].copy_from_slice(&(SIGNATURE_LEN as u32).to_le_bytes());
    out
}

/// The bytes an Ed25519 signature covers: domain separator, header and manifest.
/// The manifest carries the ELF hash, so the ELF is bound to the signature too.
pub fn signing_message(
    key_id: u32,
    manifest_len: u32,
    elf_len: u32,
    manifest_bytes: &[u8],
) -> Result<Vec<u8>, Error> {
    if key_id == 0 {
        return Err(Error::BadKeyId);
    }
    if manifest_bytes.is_empty() {
        return Err(Error::ManifestEmpty);
    }
    if manifest_len as usize != manifest_bytes.len() {
        return Err(Error::BadLine);
    }
    if manifest_bytes.len() > MAX_MANIFEST {
        return Err(Error::ManifestTooLarge);
    }
    if elf_len == 0 {
        return Err(Error::ElfEmpty);
    }
    if elf_len as usize > MAX_ELF {
        return Err(Error::ElfTooLarge);
    }
    let mut out = Vec::with_capacity(SIGNING_DOMAIN.len() + HEADER_LEN + manifest_bytes.len());
    out.extend_from_slice(SIGNING_DOMAIN);
    out.extend_from_slice(&header_bytes(key_id, manifest_len, elf_len));
    out.extend_from_slice(manifest_bytes);
    Ok(out)
}

/// A validated package, borrowed from its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package<'a> {
    pub key_id: u32,
    pub signature: [u8; SIGNATURE_LEN],
    pub manifest_bytes: &'a [u8],
    pub manifest: Manifest<'a>,
    pub elf: &'a [u8],
    pub elf_sha256: [u8; 32],
}

impl<'a> Package<'a> {
    /// Parses and validates a package: header, bounds, manifest, ELF hash.
    /// Signature verification is [`Package::verify`] (M14 T2).
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::TooShort);
        }
        if &bytes[..8] != MAGIC {
            return Err(Error::BadMagic);
        }
        let u32_at = |off: usize| -> u32 {
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };
        let version = u32_at(8);
        if version != VERSION {
            return Err(Error::BadVersion);
        }
        if u32_at(12) != 0 {
            return Err(Error::BadFlags);
        }
        let key_id = u32_at(16);
        if key_id == 0 {
            return Err(Error::BadKeyId);
        }
        let manifest_len = u32_at(20) as usize;
        let elf_len = u32_at(24) as usize;
        if u32_at(28) as usize != SIGNATURE_LEN {
            return Err(Error::BadSignatureLength);
        }
        if bytes[32..40].iter().any(|&b| b != 0) {
            return Err(Error::BadReserved);
        }
        if manifest_len == 0 {
            return Err(Error::ManifestEmpty);
        }
        if manifest_len > MAX_MANIFEST {
            return Err(Error::ManifestTooLarge);
        }
        if elf_len == 0 {
            return Err(Error::ElfEmpty);
        }
        if elf_len > MAX_ELF {
            return Err(Error::ElfTooLarge);
        }
        let total = HEADER_LEN
            .checked_add(SIGNATURE_LEN)
            .and_then(|v| v.checked_add(manifest_len))
            .and_then(|v| v.checked_add(elf_len))
            .ok_or(Error::Truncated)?;
        if bytes.len() < total {
            return Err(Error::Truncated);
        }
        if bytes.len() > total {
            return Err(Error::TrailingData);
        }
        let mut signature = [0u8; SIGNATURE_LEN];
        signature.copy_from_slice(&bytes[HEADER_LEN..HEADER_LEN + SIGNATURE_LEN]);
        let manifest_start = HEADER_LEN + SIGNATURE_LEN;
        let manifest_bytes = &bytes[manifest_start..manifest_start + manifest_len];
        let manifest = Manifest::parse(manifest_bytes)?;
        let elf = &bytes[manifest_start + manifest_len..];
        let elf_sha256 = sha256(elf);
        if elf_sha256 != manifest.elf_sha256 {
            return Err(Error::ElfHashMismatch);
        }
        Ok(Self {
            key_id,
            signature,
            manifest_bytes,
            manifest,
            elf,
            elf_sha256,
        })
    }

    /// Rebuilds the signing message for signature verification.
    pub fn signing_message(&self) -> Result<Vec<u8>, Error> {
        signing_message(
            self.key_id,
            self.manifest_bytes.len() as u32,
            self.elf.len() as u32,
            self.manifest_bytes,
        )
    }
}

/// Assembles a package from a manifest, an ELF and a signature. The manifest
/// must already carry the SHA-256 of `elf`, and the result is parsed again so
/// the builder cannot emit a package the parser would reject.
pub fn assemble(
    key_id: u32,
    manifest: &str,
    elf: &[u8],
    signature: [u8; SIGNATURE_LEN],
) -> Result<Vec<u8>, Error> {
    let manifest_bytes = manifest.as_bytes();
    let mut out = Vec::with_capacity(HEADER_LEN + SIGNATURE_LEN + manifest_bytes.len() + elf.len());
    out.extend_from_slice(&header_bytes(
        key_id,
        manifest_bytes.len() as u32,
        elf.len() as u32,
    ));
    out.extend_from_slice(&signature);
    out.extend_from_slice(manifest_bytes);
    out.extend_from_slice(elf);
    Package::parse(&out)?;
    Ok(out)
}

/// Renders the canonical manifest text for the given fields. Used by tests and
/// by the host build to create test packages; the parser accepts any ordering
/// and comments.
pub fn render_manifest(
    name: &str,
    version: &str,
    entry: &str,
    elf_sha256: &[u8; 32],
    permissions: &[&str],
) -> alloc::string::String {
    use alloc::string::String;
    let mut out = String::new();
    out.push_str("name = ");
    out.push_str(name);
    out.push('\n');
    out.push_str("version = ");
    out.push_str(version);
    out.push('\n');
    out.push_str("entry = ");
    out.push_str(entry);
    out.push('\n');
    out.push_str("sha256 = ");
    let hex = hex_digest(elf_sha256);
    // The digest is ASCII hex, so this cannot fail.
    out.push_str(core::str::from_utf8(&hex).unwrap_or(""));
    out.push('\n');
    for line in permissions {
        out.push_str(line);
        out.push('\n');
    }
    out
}
