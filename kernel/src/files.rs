// SPDX-License-Identifier: Apache-2.0
//! M14 T4: file grants handed from the picker to an app Task.
//!
//! A grant is one `ObjectKind::File` object: an owner Task, a validated path,
//! the rights (Read or Read+Write) and an expiry time in milliseconds. The
//! picker mints it into the target Task's Ledger through `SYS_FILE_PICK`; the
//! target reaches the bytes only through `SYS_FILE_READ`/`SYS_FILE_WRITE`, so
//! the path is never exposed as a path-based permission.

use crate::sync::SpinLock;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use zelqa_ledger::{READ, WRITE};
use zelqa_sched::{ERR_BAD_HANDLE, ERR_DENIED, ERR_FAULT, ERR_NOMEM, ERR_TOO_BIG};

/// Lifetime of a grant when the picker passes TTL 0 (10 minutes).
pub(crate) const DEFAULT_TTL_MS: u64 = 10 * 60 * 1000;
/// Largest file a picked-file write may produce.
const MAX_GRANT_FILE: usize = 256 * 1024;

struct Grant {
    owner: u32,
    path: String,
    rights: u32,
    expires_ms: u64,
}

static FILES: SpinLock<Vec<Option<Grant>>> = SpinLock::new(Vec::new());
/// Number of times `create` recycled a released slot (regression evidence for M14 T4).
static REUSED: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    crate::time::now() / 1_000_000
}

/// Creates a live grant for `owner` and returns its object id.
pub(crate) fn create(owner: u32, path: String, rights: u32, expires_ms: u64) -> Result<u32, u64> {
    let mut table = FILES.lock();
    let grant = Some(Grant {
        owner,
        path,
        rights,
        expires_ms,
    });
    if let Some(idx) = table.iter().position(|g| g.is_none()) {
        table[idx] = grant;
        REUSED.fetch_add(1, Ordering::Relaxed);
        return Ok(idx as u32);
    }
    if table.len() >= u32::MAX as usize {
        return Err(ERR_NOMEM);
    }
    table.push(grant);
    Ok((table.len() - 1) as u32)
}

/// Drops a grant and clears its slot so `create` can reuse it. Returns true
/// when the slot held a live grant (cleanup evidence).
pub(crate) fn release(id: u32) -> bool {
    let mut table = FILES.lock();
    let Some(slot) = table.get_mut(id as usize) else {
        return false;
    };
    slot.take().is_some()
}

/// Number of released slots reused by later grants (M14 T4 regression check).
pub(crate) fn reuse_count() -> u64 {
    REUSED.load(Ordering::Relaxed)
}

/// Number of live grants in the table; must be zero once every Task ended.
pub(crate) fn live_count() -> usize {
    FILES.lock().iter().filter(|g| g.is_some()).count()
}

/// Owner Task of a live grant, if any.
pub(crate) fn owner(id: u32) -> Option<u32> {
    let table = FILES.lock();
    table
        .get(id as usize)
        .and_then(|g| g.as_ref())
        .map(|g| g.owner)
}

/// Copies a live grant's fields after checking the owner, the right bit and
/// the expiry. A stale handle is `ERR_BAD_HANDLE`; a missing right or an
/// expired grant is `ERR_DENIED`.
fn check(id: u32, owner: u32, need: u32) -> Result<String, u64> {
    let table = FILES.lock();
    let Some(grant) = table.get(id as usize).and_then(|g| g.as_ref()) else {
        return Err(ERR_BAD_HANDLE);
    };
    if grant.owner != owner {
        return Err(ERR_BAD_HANDLE);
    }
    if grant.rights & need != need {
        return Err(ERR_DENIED);
    }
    if now_ms() > grant.expires_ms {
        return Err(ERR_DENIED);
    }
    Ok(grant.path.clone())
}

/// Reads up to `len` bytes at `offset` from the granted file. Reading at or
/// past the end returns an empty vector. Checks expiry on every call.
pub(crate) fn read(id: u32, owner: u32, offset: u64, len: usize) -> Result<Vec<u8>, u64> {
    let path = check(id, owner, READ)?;
    let data = crate::unix::read_file_path(&path)?;
    let start = usize::try_from(offset).map_err(|_| ERR_FAULT)?;
    if start >= data.len() {
        return Ok(Vec::new());
    }
    let end = start.saturating_add(len).min(data.len());
    Ok(data[start..end].to_vec())
}

/// Writes `data` at `offset`, zero-extending a gap and preserving bytes after
/// the written range. Checks the write bit and expiry on every call.
pub(crate) fn write(id: u32, owner: u32, offset: u64, data: &[u8]) -> Result<usize, u64> {
    let path = check(id, owner, WRITE)?;
    let start = usize::try_from(offset).map_err(|_| ERR_FAULT)?;
    let end = start.checked_add(data.len()).ok_or(ERR_TOO_BIG)?;
    if end > MAX_GRANT_FILE {
        return Err(ERR_TOO_BIG);
    }
    let mut bytes = crate::unix::read_file_path(&path)?;
    if bytes.len() < start {
        bytes.resize(start, 0);
    }
    if bytes.len() < end {
        bytes.resize(end, 0);
    }
    bytes[start..end].copy_from_slice(data);
    crate::unix::write_file_path(&path, &bytes)?;
    Ok(data.len())
}
