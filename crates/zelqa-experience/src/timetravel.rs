// SPDX-License-Identifier: Apache-2.0
//! File time travel: a bounded, time-ordered revision list per path.

use alloc::string::String;
use alloc::vec::Vec;

/// Maximum revisions kept per path (oldest are dropped).
pub const MAX_REVISIONS: usize = 64;

/// One recorded revision of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Revision {
    /// Monotonic timestamp in nanoseconds.
    pub timestamp: u64,
    /// Size in bytes.
    pub size: u64,
    /// FNV-1a checksum of the content.
    pub checksum: u64,
    /// Short human-readable label ("saved", "backup", ...).
    pub label: String,
}

/// Revision history of one path, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Timeline {
    path: String,
    revisions: Vec<Revision>,
}

impl Timeline {
    /// An empty timeline for `path`.
    pub fn new(path: &str) -> Self {
        Self {
            path: String::from(path),
            revisions: Vec::new(),
        }
    }

    /// The path this timeline belongs to.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Drops the oldest revision, unless it is the only one.
    pub fn forget_oldest(&mut self) {
        if self.revisions.len() > 1 {
            self.revisions.remove(0);
        }
    }

    /// All revisions, oldest first.
    pub fn revisions(&self) -> &[Revision] {
        &self.revisions
    }

    /// Number of recorded revisions.
    pub fn len(&self) -> usize {
        self.revisions.len()
    }

    /// True when nothing was recorded.
    pub fn is_empty(&self) -> bool {
        self.revisions.is_empty()
    }

    /// Records a revision from a snapshot of `content`. The timestamp must be
    /// strictly newer than the last recorded one; otherwise nothing changes
    /// and `false` is returned. When the content is identical to the newest
    /// revision no new entry is added and `true` is returned.
    pub fn record(&mut self, timestamp: u64, label: &str, content: &[u8]) -> bool {
        if let Some(last) = self.revisions.last()
            && timestamp <= last.timestamp
        {
            return false;
        }
        let checksum = crate::checksum(content);
        if let Some(last) = self.revisions.last()
            && last.checksum == checksum
            && last.size == content.len() as u64
        {
            return true;
        }
        self.revisions.push(Revision {
            timestamp,
            size: content.len() as u64,
            checksum,
            label: String::from(label),
        });
        while self.revisions.len() > MAX_REVISIONS {
            self.revisions.remove(0);
        }
        true
    }

    /// The newest revision.
    pub fn newest(&self) -> Option<&Revision> {
        self.revisions.last()
    }

    /// The newest revision with `timestamp <= at`, i.e. the state of the file
    /// at that point in time.
    pub fn at(&self, at: u64) -> Option<&Revision> {
        self.revisions
            .iter()
            .rev()
            .find(|revision| revision.timestamp <= at)
    }

    /// The revision that restoring to `at` would produce, or `None` when the
    /// file did not exist then or already has that revision.
    pub fn rollback_target(&self, at: u64) -> Option<&Revision> {
        let target = self.at(at)?;
        if let Some(newest) = self.newest()
            && newest.timestamp == target.timestamp
        {
            return None;
        }
        Some(target)
    }
}
