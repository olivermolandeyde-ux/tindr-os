// SPDX-License-Identifier: Apache-2.0
//! Per-surface undo/redo history ("angre overalt").

use alloc::string::String;
use alloc::vec::Vec;

/// Bounded undo and redo stacks of previous states.
#[derive(Debug, Clone)]
pub struct UndoStack {
    undo: Vec<String>,
    redo: Vec<String>,
    limit: usize,
}

impl UndoStack {
    /// Creates a stack keeping at most `limit` undo steps (minimum one).
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: limit.max(1),
        }
    }

    /// Maximum number of undo steps.
    pub fn limit(&self) -> usize {
        self.limit
    }

    /// Number of available undo steps.
    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    /// Number of available redo steps.
    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// True when an undo is possible.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// True when a redo is possible.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Records `before` as the state to return to after a new edit. A new edit
    /// discards the redo branch and caps the history at `limit`.
    pub fn record(&mut self, before: &str) {
        self.redo.clear();
        self.undo.push(String::from(before));
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
    }

    /// Undoes one edit: pushes `current` to the redo stack and returns the
    /// previous state, or `None` when nothing can be undone.
    pub fn undo(&mut self, current: &str) -> Option<String> {
        let previous = self.undo.pop()?;
        self.redo.push(String::from(current));
        Some(previous)
    }

    /// Redoes one edit: pushes `current` to the undo stack and returns the
    /// later state, or `None` when nothing can be redone.
    pub fn redo(&mut self, current: &str) -> Option<String> {
        let next = self.redo.pop()?;
        self.undo.push(String::from(current));
        Some(next)
    }

    /// Drops all history.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// The recorded undo snapshots, oldest first (used by saved sessions).
    pub fn snapshots(&self) -> &[String] {
        &self.undo
    }

    /// Replaces the undo history with saved `snapshots`; the redo branch is
    /// cleared and the list is capped at `limit`.
    pub fn restore(&mut self, snapshots: &[String]) {
        self.undo.clear();
        self.redo.clear();
        for snapshot in snapshots {
            self.record(snapshot);
        }
    }
}
