// SPDX-License-Identifier: Apache-2.0
//! Built-in backup manifest: one line per file with size and checksum, a
//! version header and a checksum line, with verification against live data.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{
    checksum, hex_decode, hex_encode, parse_sum, parse_u32, parse_u64, split_checksum, sum_line,
};

/// Maximum files in one backup manifest.
pub const MAX_FILES: usize = 4096;

/// One backed-up file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupFile {
    pub path: String,
    pub size: u64,
    pub checksum: u64,
}

/// Errors from decoding or verifying a backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupError {
    /// Bad syntax, missing header or missing trailing newline.
    Format,
    /// Unknown backup format version.
    Version,
    /// The manifest checksum line is wrong.
    Checksum,
    /// The manifest is larger than `MAX_FILES`.
    TooMany,
    /// A manifest entry has no matching file.
    Missing,
    /// A file's size or checksum differs from the manifest.
    Mismatch,
}

/// A backup manifest for user data.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BackupManifest {
    pub created: u64,
    pub files: Vec<BackupFile>,
}

impl BackupManifest {
    /// An empty manifest created at `created`.
    pub fn new(created: u64) -> Self {
        Self {
            created,
            files: Vec::new(),
        }
    }

    /// Adds a file; empty paths and duplicates are rejected.
    pub fn add(&mut self, path: &str, content: &[u8]) -> bool {
        if path.is_empty()
            || self.files.len() >= MAX_FILES
            || self.files.iter().any(|file| file.path == path)
        {
            return false;
        }
        self.files.push(BackupFile {
            path: String::from(path),
            size: content.len() as u64,
            checksum: checksum(content),
        });
        true
    }

    /// Serializes the manifest.
    pub fn to_text(&self) -> String {
        let mut body = String::from("ZELQA-BACKUP 1\n");
        body.push_str(&format!("created {}\n", self.created));
        for file in &self.files {
            body.push_str(&format!(
                "file {} {} {:016x}\n",
                hex_encode(file.path.as_bytes()),
                file.size,
                file.checksum
            ));
        }
        let sum = sum_line(&body);
        body.push_str(&sum);
        body
    }

    /// Parses a manifest and verifies its checksum line.
    pub fn from_text(text: &str) -> Result<Self, BackupError> {
        let (body, sum_line) = split_checksum(text).ok_or(BackupError::Format)?;
        let sum = parse_sum(sum_line).ok_or(BackupError::Format)?;
        if sum != checksum(body.as_bytes()) {
            return Err(BackupError::Checksum);
        }
        let mut lines = body.lines();
        let header = lines.next().ok_or(BackupError::Format)?;
        if header != "ZELQA-BACKUP 1" {
            if let Some(version) = header.strip_prefix("ZELQA-BACKUP ") {
                return Err(if parse_u32(version).is_some() {
                    BackupError::Version
                } else {
                    BackupError::Format
                });
            }
            return Err(BackupError::Format);
        }
        let created_line = lines.next().ok_or(BackupError::Format)?;
        let created = match created_line.strip_prefix("created ") {
            Some(rest) => parse_u64(rest).ok_or(BackupError::Format)?,
            None => return Err(BackupError::Format),
        };
        let mut files = Vec::new();
        for line in lines {
            let mut parts = line.split(' ');
            if parts.next() != Some("file") {
                return Err(BackupError::Format);
            }
            let path_hex = parts.next().ok_or(BackupError::Format)?;
            let size =
                parse_u64(parts.next().ok_or(BackupError::Format)?).ok_or(BackupError::Format)?;
            let checksum_hex = parts.next().ok_or(BackupError::Format)?;
            if parts.next().is_some() {
                return Err(BackupError::Format);
            }
            let path_bytes = hex_decode(path_hex).ok_or(BackupError::Format)?;
            let path = String::from_utf8(path_bytes).map_err(|_| BackupError::Format)?;
            if path.is_empty() {
                return Err(BackupError::Format);
            }
            let checksum_bytes = hex_decode(checksum_hex).ok_or(BackupError::Format)?;
            if checksum_bytes.len() != 8 {
                return Err(BackupError::Format);
            }
            let mut raw = [0u8; 8];
            raw.copy_from_slice(&checksum_bytes);
            if files.len() >= MAX_FILES {
                return Err(BackupError::TooMany);
            }
            files.push(BackupFile {
                path,
                size,
                checksum: u64::from_be_bytes(raw),
            });
        }
        Ok(Self { created, files })
    }

    /// Verifies that every manifest entry matches one of `files` (path,
    /// content) in size and checksum.
    pub fn verify(&self, files: &[(&str, &[u8])]) -> Result<(), BackupError> {
        for entry in &self.files {
            let (_, content) = files
                .iter()
                .find(|(path, _)| *path == entry.path)
                .ok_or(BackupError::Missing)?;
            if content.len() as u64 != entry.size || checksum(content) != entry.checksum {
                return Err(BackupError::Mismatch);
            }
        }
        Ok(())
    }
}
