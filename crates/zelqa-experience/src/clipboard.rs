// SPDX-License-Identifier: Apache-2.0
//! Clipboard history: newest first, duplicates move to the front, pinned
//! entries survive trimming and explicit clearing.

use alloc::string::String;
use alloc::vec::Vec;

/// Maximum number of stored entries.
pub const MAX_ENTRIES: usize = 32;
/// Maximum byte length of one clipboard text.
pub const MAX_TEXT: usize = 4096;

/// One clipboard history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipEntry {
    pub text: String,
    pub pinned: bool,
}

/// Clipboard with history.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Clipboard {
    entries: Vec<ClipEntry>,
}

impl Clipboard {
    /// An empty clipboard.
    pub fn new() -> Self {
        Self::default()
    }

    /// All entries, newest first.
    pub fn entries(&self) -> &[ClipEntry] {
        &self.entries
    }

    /// Number of stored entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the history is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The text that would be pasted right now.
    pub fn current(&self) -> Option<&str> {
        self.entries.first().map(|e| e.text.as_str())
    }

    /// Copies `text` to the front. Empty or oversized text is rejected.
    /// Copying existing text moves it to the front and keeps its pin.
    pub fn copy(&mut self, text: &str) -> bool {
        if text.is_empty() || text.len() > MAX_TEXT {
            return false;
        }
        let pinned = if let Some(pos) = self.entries.iter().position(|e| e.text == text) {
            self.entries.remove(pos).pinned
        } else {
            false
        };
        self.entries.insert(
            0,
            ClipEntry {
                text: String::from(text),
                pinned,
            },
        );
        self.trim();
        true
    }

    fn trim(&mut self) {
        while self.entries.len() > MAX_ENTRIES {
            if let Some(pos) = self.entries.iter().rposition(|e| !e.pinned) {
                self.entries.remove(pos);
            } else {
                self.entries.pop();
            }
        }
    }

    /// Picks entry `index` for pasting: it moves to the front and its text is
    /// returned.
    pub fn select(&mut self, index: usize) -> Option<String> {
        if index >= self.entries.len() {
            return None;
        }
        let entry = self.entries.remove(index);
        let text = entry.text.clone();
        self.entries.insert(0, entry);
        Some(text)
    }

    /// Toggles the pin on entry `index`.
    pub fn toggle_pin(&mut self, index: usize) -> bool {
        match self.entries.get_mut(index) {
            Some(entry) => {
                entry.pinned = !entry.pinned;
                true
            }
            None => false,
        }
    }

    /// Removes entry `index`.
    pub fn remove(&mut self, index: usize) -> Option<ClipEntry> {
        if index < self.entries.len() {
            Some(self.entries.remove(index))
        } else {
            None
        }
    }

    /// Drops every unpinned entry, keeping pinned entries in order.
    pub fn clear_unpinned(&mut self) {
        self.entries.retain(|e| e.pinned);
    }

    /// Clears the history completely.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Replaces the history with `entries`, dropping excess unpinned entries.
    pub(crate) fn from_entries(entries: Vec<ClipEntry>) -> Self {
        let mut clipboard = Clipboard { entries };
        clipboard.trim();
        clipboard
    }

    /// Builds a history from `(text, pinned)` pairs in newest-first order.
    /// Empty or oversized texts are skipped.
    pub fn from_pairs(pairs: &[(&str, bool)]) -> Self {
        let entries: Vec<ClipEntry> = pairs
            .iter()
            .filter(|(text, _)| !text.is_empty() && text.len() <= MAX_TEXT)
            .map(|(text, pinned)| ClipEntry {
                text: String::from(*text),
                pinned: *pinned,
            })
            .collect();
        Self::from_entries(entries)
    }
}
