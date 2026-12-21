// SPDX-License-Identifier: Apache-2.0
//! Saved desktop session: workspaces, open apps, clipboard history and undo
//! depth, in a versioned text format with a checksum line.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::clipboard::{ClipEntry, Clipboard, MAX_ENTRIES as MAX_CLIP, MAX_TEXT};
use crate::{hex_decode, hex_encode, parse_sum, parse_u32, split_checksum, sum_line};

/// Maximum number of windows/apps recorded in a session.
pub const MAX_APPS: usize = 64;
/// Maximum number of workspaces.
pub const MAX_WORKSPACES: u32 = 16;
/// Maximum recorded undo depth.
pub const MAX_UNDO_DEPTH: u32 = 1000;

/// Errors from decoding a saved session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionError {
    /// Missing header, unknown line, bad token or missing trailing newline.
    Format,
    /// Unknown format version.
    Version,
    /// Checksum line does not match the body.
    Checksum,
    /// A value is out of its allowed range or internally inconsistent.
    Range,
}

/// A saved desktop session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Session {
    pub current_workspace: u32,
    pub workspace_count: u32,
    pub open_apps: Vec<u8>,
    pub active_app: Option<u8>,
    pub clipboard: Clipboard,
    pub undo_depth: u32,
}

impl Session {
    /// A fresh single-workspace session with no apps.
    pub fn new() -> Self {
        Self {
            current_workspace: 0,
            workspace_count: 1,
            open_apps: Vec::new(),
            active_app: None,
            clipboard: Clipboard::new(),
            undo_depth: 0,
        }
    }

    /// Checks the invariants that must hold for a valid session.
    pub fn validate(&self) -> Result<(), SessionError> {
        if self.workspace_count == 0
            || self.workspace_count > MAX_WORKSPACES
            || self.current_workspace >= self.workspace_count
        {
            return Err(SessionError::Range);
        }
        if self.open_apps.len() > MAX_APPS {
            return Err(SessionError::Range);
        }
        if let Some(active) = self.active_app
            && !self.open_apps.contains(&active)
        {
            return Err(SessionError::Range);
        }
        if self.undo_depth > MAX_UNDO_DEPTH {
            return Err(SessionError::Range);
        }
        if self.clipboard.len() > MAX_CLIP {
            return Err(SessionError::Range);
        }
        if self
            .clipboard
            .entries()
            .iter()
            .any(|e| e.text.len() > MAX_TEXT)
        {
            return Err(SessionError::Range);
        }
        Ok(())
    }

    /// Serializes the session to the versioned text format.
    pub fn to_text(&self) -> String {
        let mut body = String::from("ZELQA-SESSION 1\n");
        body.push_str(&format!(
            "workspaces {} {}\n",
            self.current_workspace, self.workspace_count
        ));
        body.push_str(&format!("apps {}", self.open_apps.len()));
        for app in &self.open_apps {
            body.push_str(&format!(" {app}"));
        }
        match self.active_app {
            Some(active) => body.push_str(&format!(" {active}\n")),
            None => body.push_str(" none\n"),
        }
        body.push_str(&format!("undo {}\n", self.undo_depth));
        body.push_str(&format!("clip {}\n", self.clipboard.len()));
        for entry in self.clipboard.entries() {
            body.push_str(&format!(
                "clip {} {} {}\n",
                u8::from(entry.pinned),
                entry.text.len(),
                hex_encode(entry.text.as_bytes())
            ));
        }
        let sum = sum_line(&body);
        body.push_str(&sum);
        body
    }

    /// Parses and validates a saved session.
    pub fn from_text(text: &str) -> Result<Self, SessionError> {
        let (body, sum_line) = split_checksum(text).ok_or(SessionError::Format)?;
        let sum = parse_sum(sum_line).ok_or(SessionError::Format)?;
        if sum != crate::checksum(body.as_bytes()) {
            return Err(SessionError::Checksum);
        }
        let mut lines = body.lines();
        let header = lines.next().ok_or(SessionError::Format)?;
        if header != "ZELQA-SESSION 1" {
            if let Some(version) = header.strip_prefix("ZELQA-SESSION ") {
                return Err(if parse_u32(version).is_some() {
                    SessionError::Version
                } else {
                    SessionError::Format
                });
            }
            return Err(SessionError::Format);
        }

        let ws = lines.next().ok_or(SessionError::Format)?;
        let mut ws_parts = ws.split(' ');
        if ws_parts.next() != Some("workspaces") {
            return Err(SessionError::Format);
        }
        let current_workspace =
            parse_u32(ws_parts.next().ok_or(SessionError::Format)?).ok_or(SessionError::Format)?;
        let workspace_count =
            parse_u32(ws_parts.next().ok_or(SessionError::Format)?).ok_or(SessionError::Format)?;
        if ws_parts.next().is_some() {
            return Err(SessionError::Format);
        }

        let apps_line = lines.next().ok_or(SessionError::Format)?;
        let mut apps_parts = apps_line.split(' ');
        if apps_parts.next() != Some("apps") {
            return Err(SessionError::Format);
        }
        let app_count = parse_u32(apps_parts.next().ok_or(SessionError::Format)?)
            .ok_or(SessionError::Format)? as usize;
        if app_count > MAX_APPS {
            return Err(SessionError::Range);
        }
        let mut open_apps = Vec::with_capacity(app_count);
        for _ in 0..app_count {
            let token = apps_parts.next().ok_or(SessionError::Format)?;
            let value = parse_u32(token).ok_or(SessionError::Format)?;
            open_apps.push(u8::try_from(value).map_err(|_| SessionError::Range)?);
        }
        let active_token = apps_parts.next().ok_or(SessionError::Format)?;
        let active_app = if active_token == "none" {
            None
        } else {
            let value = parse_u32(active_token).ok_or(SessionError::Format)?;
            Some(u8::try_from(value).map_err(|_| SessionError::Range)?)
        };
        if apps_parts.next().is_some() {
            return Err(SessionError::Format);
        }

        let undo_line = lines.next().ok_or(SessionError::Format)?;
        let undo_depth = match undo_line.strip_prefix("undo ") {
            Some(rest) => parse_u32(rest).ok_or(SessionError::Format)?,
            None => return Err(SessionError::Format),
        };

        let clip_line = lines.next().ok_or(SessionError::Format)?;
        let clip_count = match clip_line.strip_prefix("clip ") {
            Some(rest) => parse_u32(rest).ok_or(SessionError::Format)? as usize,
            None => return Err(SessionError::Format),
        };
        if clip_count > MAX_CLIP {
            return Err(SessionError::Range);
        }
        let mut entries = Vec::with_capacity(clip_count);
        for _ in 0..clip_count {
            let line = lines.next().ok_or(SessionError::Format)?;
            let mut parts = line.split(' ');
            if parts.next() != Some("clip") {
                return Err(SessionError::Format);
            }
            let pin = match parts.next().ok_or(SessionError::Format)? {
                "0" => false,
                "1" => true,
                _ => return Err(SessionError::Format),
            };
            let len = parse_u32(parts.next().ok_or(SessionError::Format)?)
                .ok_or(SessionError::Format)? as usize;
            if len > MAX_TEXT {
                return Err(SessionError::Range);
            }
            let hex = parts.next().ok_or(SessionError::Format)?;
            if parts.next().is_some() {
                return Err(SessionError::Format);
            }
            let bytes = hex_decode(hex).ok_or(SessionError::Format)?;
            if bytes.len() != len {
                return Err(SessionError::Format);
            }
            let text = String::from_utf8(bytes).map_err(|_| SessionError::Format)?;
            entries.push(ClipEntry { text, pinned: pin });
        }
        if lines.next().is_some() {
            return Err(SessionError::Format);
        }

        let session = Session {
            current_workspace,
            workspace_count,
            open_apps,
            active_app,
            clipboard: Clipboard::from_entries(entries),
            undo_depth,
        };
        session.validate()?;
        Ok(session)
    }
}
