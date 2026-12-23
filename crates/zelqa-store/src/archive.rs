// SPDX-License-Identifier: Apache-2.0
//! A folder and all in it as one run of bytes: what is kept on the data disk.
//!
//! After the mark come the entries, a folder before what is in it: one byte for the
//! kind, the length of the path (2 bytes), the length of the content (4 bytes), the path
//! and the content. Paths are relative, with `/` between the names.

use alloc::vec::Vec;

const MARK: &[u8; 8] = b"ZELQAARK";

/// A file or a folder, by its path below the folder that is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry<'a> {
    pub path: &'a str,
    /// The content of a file; a folder has none.
    pub data: Option<&'a [u8]>,
}

/// Whether a path stays below the folder it is put in.
fn inside(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\0')
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}

/// The bytes of an archive that has no entries yet.
pub fn empty() -> Vec<u8> {
    MARK.to_vec()
}

/// Adds an entry. False, and nothing added, for a path or content that cannot be kept.
pub fn push(out: &mut Vec<u8>, entry: &Entry<'_>) -> bool {
    let data = entry.data.unwrap_or(&[]);
    let (Ok(path), Ok(len)) = (u16::try_from(entry.path.len()), u32::try_from(data.len())) else {
        return false;
    };
    if !inside(entry.path) {
        return false;
    }
    out.push(u8::from(entry.data.is_some()));
    out.extend_from_slice(&path.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(entry.path.as_bytes());
    out.extend_from_slice(data);
    true
}

/// The entries of an archive, or `None` when it is not one, all through.
pub fn entries(bytes: &[u8]) -> Option<Vec<Entry<'_>>> {
    let mut rest = bytes.strip_prefix(MARK)?;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let (head, after) = rest.split_at_checked(7)?;
        let path = usize::from(u16::from_le_bytes([head[1], head[2]]));
        let len = u32::from_le_bytes([head[3], head[4], head[5], head[6]]) as usize;
        let (path, after) = after.split_at_checked(path)?;
        let (data, after) = after.split_at_checked(len)?;
        let path = core::str::from_utf8(path).ok().filter(|p| inside(p))?;
        let data = match head[0] {
            0 if len == 0 => None,
            1 => Some(data),
            _ => return None,
        };
        out.push(Entry { path, data });
        rest = after;
    }
    Some(out)
}
