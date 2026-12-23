// SPDX-License-Identifier: Apache-2.0
//! Saved desktop session: every workspace with its open apps and active app,
//! clipboard history, undo snapshots, editor text, UI settings and note
//! revisions, in a versioned text format with a checksum line.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::clipboard::{ClipEntry, Clipboard, MAX_ENTRIES as MAX_CLIP, MAX_TEXT};
use crate::{hex_decode, hex_encode, parse_sum, parse_u32, split_checksum, sum_line};

/// Maximum number of windows/apps recorded per workspace in a session.
pub const MAX_APPS: usize = 64;
/// Maximum number of workspaces.
pub const MAX_WORKSPACES: u32 = 16;
/// Maximum recorded undo depth.
pub const MAX_UNDO_DEPTH: u32 = 1000;
/// Maximum note revisions in a session.
pub const MAX_NOTES: usize = 64;
/// Maximum byte length of a saved text field (editor, note, label, snapshot).
pub const MAX_FIELD: usize = 40 * 1024;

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

/// Open windows and active window of one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspaceState {
    pub open_apps: Vec<u8>,
    pub active_app: Option<u8>,
    /// Windows side by side instead of floating.
    pub tiling: bool,
}

/// One saved note revision.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NoteRevision {
    pub timestamp: u64,
    pub label: String,
    pub content: String,
}

/// UI settings that belong to the desktop session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUi {
    pub light_theme: bool,
    pub animations: bool,
    pub notifications: bool,
    pub settings_index: u8,
    pub files_selected: u8,
    pub image_index: u8,
    pub calc_expr: String,
    /// Whether the calculator shows the answer to `calc_expr`.
    pub calc_shown: bool,
    /// Chosen background; 0 in sessions saved before it.
    pub wallpaper: u8,
    /// The desktop's smaller choices as bits; written last, and 0 (all as it comes)
    /// in sessions saved before them.
    pub prefs: u16,
}

impl Default for SessionUi {
    fn default() -> Self {
        Self {
            light_theme: false,
            animations: true,
            notifications: true,
            settings_index: 0,
            files_selected: 0,
            image_index: 0,
            calc_expr: String::new(),
            calc_shown: false,
            wallpaper: 0,
            prefs: 0,
        }
    }
}

/// A saved desktop session.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Session {
    pub current_workspace: u32,
    pub workspace_count: u32,
    /// Open apps of the current workspace (mirrors `workspaces[current]`).
    pub open_apps: Vec<u8>,
    /// Active app of the current workspace (mirrors `workspaces[current]`).
    pub active_app: Option<u8>,
    pub workspaces: Vec<WorkspaceState>,
    pub clipboard: Clipboard,
    pub undo_depth: u32,
    pub undo_entries: Vec<String>,
    pub editor_text: String,
    pub ui: SessionUi,
    pub notes: Vec<NoteRevision>,
}

impl Session {
    /// A fresh single-workspace session with no apps.
    pub fn new() -> Self {
        Self {
            current_workspace: 0,
            workspace_count: 1,
            open_apps: Vec::new(),
            active_app: None,
            workspaces: alloc::vec![WorkspaceState::default()],
            clipboard: Clipboard::new(),
            undo_depth: 0,
            undo_entries: Vec::new(),
            editor_text: String::new(),
            ui: SessionUi::default(),
            notes: Vec::new(),
        }
    }

    /// Keeps the convenience fields in step with `workspaces` and checks the
    /// invariants that must hold for a valid session.
    pub fn validate(&self) -> Result<(), SessionError> {
        if self.workspace_count == 0
            || self.workspace_count > MAX_WORKSPACES
            || self.current_workspace >= self.workspace_count
            || self.workspaces.len() != self.workspace_count as usize
        {
            return Err(SessionError::Range);
        }
        for ws in &self.workspaces {
            if ws.open_apps.len() > MAX_APPS {
                return Err(SessionError::Range);
            }
            if let Some(active) = ws.active_app
                && !ws.open_apps.contains(&active)
            {
                return Err(SessionError::Range);
            }
        }
        let current = &self.workspaces[self.current_workspace as usize];
        if self.open_apps != current.open_apps || self.active_app != current.active_app {
            return Err(SessionError::Range);
        }
        if self.undo_depth > MAX_UNDO_DEPTH || self.undo_entries.len() != self.undo_depth as usize {
            return Err(SessionError::Range);
        }
        if self.undo_entries.iter().any(|e| e.len() > MAX_FIELD)
            || self.editor_text.len() > MAX_FIELD
            || self.ui.calc_expr.len() > 32
        {
            return Err(SessionError::Range);
        }
        if self.notes.len() > MAX_NOTES {
            return Err(SessionError::Range);
        }
        let mut last_stamp = 0u64;
        for note in &self.notes {
            if note.timestamp < last_stamp
                || note.content.len() > MAX_FIELD
                || note.label.len() > 64
            {
                return Err(SessionError::Range);
            }
            last_stamp = note.timestamp;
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
        let mut body = String::from("ZELQA-SESSION 2\n");
        body.push_str(&format!(
            "workspaces {} {}\n",
            self.current_workspace, self.workspace_count
        ));
        for ws in &self.workspaces {
            body.push_str(&format!("ws {}", ws.open_apps.len()));
            for app in &ws.open_apps {
                body.push_str(&format!(" {app}"));
            }
            match ws.active_app {
                Some(active) => body.push_str(&format!(" {active}")),
                None => body.push_str(" none"),
            }
            // Left out when it is not so: sessions saved before it existed still load.
            body.push_str(if ws.tiling { " tiled\n" } else { "\n" });
        }
        body.push_str(&format!("undo {}\n", self.undo_entries.len()));
        for entry in &self.undo_entries {
            body.push_str(&format!("undo-snap {}\n", hex_encode(entry.as_bytes())));
        }
        body.push_str(&format!("clip {}\n", self.clipboard.len()));
        for entry in self.clipboard.entries() {
            body.push_str(&format!(
                "clip {} {} {}\n",
                u8::from(entry.pinned),
                entry.text.len(),
                hex_encode(entry.text.as_bytes())
            ));
        }
        body.push_str(&format!(
            "ui {} {} {} {} {} {} {} {} {} {}\n",
            u8::from(self.ui.light_theme),
            u8::from(self.ui.animations),
            u8::from(self.ui.notifications),
            self.ui.settings_index,
            self.ui.files_selected,
            self.ui.image_index,
            hex_encode(self.ui.calc_expr.as_bytes()),
            u8::from(self.ui.calc_shown),
            self.ui.wallpaper,
            self.ui.prefs
        ));
        body.push_str(&format!(
            "editor {}\n",
            hex_encode(self.editor_text.as_bytes())
        ));
        body.push_str(&format!("notes {}\n", self.notes.len()));
        for note in &self.notes {
            body.push_str(&format!(
                "note {} {} {}\n",
                note.timestamp,
                hex_encode(note.label.as_bytes()),
                hex_encode(note.content.as_bytes())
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
        if header != "ZELQA-SESSION 2" {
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
        if workspace_count == 0 || workspace_count > MAX_WORKSPACES {
            return Err(SessionError::Range);
        }
        if current_workspace >= workspace_count {
            return Err(SessionError::Range);
        }

        let mut workspaces = Vec::with_capacity(workspace_count as usize);
        for _ in 0..workspace_count {
            let line = lines.next().ok_or(SessionError::Format)?;
            let mut parts = line.split(' ');
            if parts.next() != Some("ws") {
                return Err(SessionError::Format);
            }
            let app_count = parse_u32(parts.next().ok_or(SessionError::Format)?)
                .ok_or(SessionError::Format)? as usize;
            if app_count > MAX_APPS {
                return Err(SessionError::Range);
            }
            let mut open_apps = Vec::with_capacity(app_count);
            for _ in 0..app_count {
                let token = parts.next().ok_or(SessionError::Format)?;
                let value = parse_u32(token).ok_or(SessionError::Format)?;
                open_apps.push(u8::try_from(value).map_err(|_| SessionError::Range)?);
            }
            let active_token = parts.next().ok_or(SessionError::Format)?;
            let active_app = if active_token == "none" {
                None
            } else {
                let value = parse_u32(active_token).ok_or(SessionError::Format)?;
                Some(u8::try_from(value).map_err(|_| SessionError::Range)?)
            };
            let tiling = match parts.next() {
                None => false,
                Some("tiled") => true,
                Some(_) => return Err(SessionError::Format),
            };
            if parts.next().is_some() {
                return Err(SessionError::Format);
            }
            if let Some(active) = active_app
                && !open_apps.contains(&active)
            {
                return Err(SessionError::Range);
            }
            workspaces.push(WorkspaceState {
                open_apps,
                active_app,
                tiling,
            });
        }

        let undo_line = lines.next().ok_or(SessionError::Format)?;
        let undo_depth = match undo_line.strip_prefix("undo ") {
            Some(rest) => parse_u32(rest).ok_or(SessionError::Format)?,
            None => return Err(SessionError::Format),
        };
        if undo_depth > MAX_UNDO_DEPTH {
            return Err(SessionError::Range);
        }
        let mut undo_entries = Vec::with_capacity(undo_depth as usize);
        for _ in 0..undo_depth {
            let line = lines.next().ok_or(SessionError::Format)?;
            let Some(hex) = line.strip_prefix("undo-snap ") else {
                return Err(SessionError::Format);
            };
            let bytes = hex_decode(hex).ok_or(SessionError::Format)?;
            if bytes.len() > MAX_FIELD {
                return Err(SessionError::Range);
            }
            undo_entries.push(String::from_utf8(bytes).map_err(|_| SessionError::Format)?);
        }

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

        let ui_line = lines.next().ok_or(SessionError::Format)?;
        let mut ui_parts = ui_line.split(' ');
        if ui_parts.next() != Some("ui") {
            return Err(SessionError::Format);
        }
        let flag = |token: Option<&str>| -> Result<bool, SessionError> {
            match token.ok_or(SessionError::Format)? {
                "0" => Ok(false),
                "1" => Ok(true),
                _ => Err(SessionError::Format),
            }
        };
        let light_theme = flag(ui_parts.next())?;
        let animations = flag(ui_parts.next())?;
        let notifications = flag(ui_parts.next())?;
        let settings_index = parse_u32(ui_parts.next().ok_or(SessionError::Format)?)
            .ok_or(SessionError::Format)? as u8;
        let files_selected = parse_u32(ui_parts.next().ok_or(SessionError::Format)?)
            .ok_or(SessionError::Format)? as u8;
        let image_index = parse_u32(ui_parts.next().ok_or(SessionError::Format)?)
            .ok_or(SessionError::Format)? as u8;
        let calc_bytes =
            hex_decode(ui_parts.next().ok_or(SessionError::Format)?).ok_or(SessionError::Format)?;
        let calc_expr = String::from_utf8(calc_bytes).map_err(|_| SessionError::Format)?;
        let calc_shown = match ui_parts.next().ok_or(SessionError::Format)? {
            "0" => false,
            "1" => true,
            _ => return Err(SessionError::Format),
        };
        let wallpaper = match ui_parts.next() {
            Some(token) => u8::try_from(parse_u32(token).ok_or(SessionError::Format)?)
                .map_err(|_| SessionError::Format)?,
            None => 0,
        };
        let prefs = match ui_parts.next() {
            Some(token) => u16::try_from(parse_u32(token).ok_or(SessionError::Format)?)
                .map_err(|_| SessionError::Format)?,
            None => 0,
        };
        if ui_parts.next().is_some() {
            return Err(SessionError::Format);
        }
        let ui = SessionUi {
            light_theme,
            animations,
            notifications,
            settings_index,
            files_selected,
            image_index,
            calc_expr,
            calc_shown,
            wallpaper,
            prefs,
        };

        let editor_line = lines.next().ok_or(SessionError::Format)?;
        let Some(editor_hex) = editor_line.strip_prefix("editor ") else {
            return Err(SessionError::Format);
        };
        let editor_bytes = hex_decode(editor_hex).ok_or(SessionError::Format)?;
        if editor_bytes.len() > MAX_FIELD {
            return Err(SessionError::Range);
        }
        let editor_text = String::from_utf8(editor_bytes).map_err(|_| SessionError::Format)?;

        let notes_line = lines.next().ok_or(SessionError::Format)?;
        let note_count = match notes_line.strip_prefix("notes ") {
            Some(rest) => parse_u32(rest).ok_or(SessionError::Format)? as usize,
            None => return Err(SessionError::Format),
        };
        if note_count > MAX_NOTES {
            return Err(SessionError::Range);
        }
        let mut notes = Vec::with_capacity(note_count);
        for _ in 0..note_count {
            let line = lines.next().ok_or(SessionError::Format)?;
            let mut parts = line.split(' ');
            if parts.next() != Some("note") {
                return Err(SessionError::Format);
            }
            let timestamp = parse_u64_token(parts.next().ok_or(SessionError::Format)?)?;
            let label_bytes = hex_decode(parts.next().ok_or(SessionError::Format)?)
                .ok_or(SessionError::Format)?;
            let content_bytes = hex_decode(parts.next().ok_or(SessionError::Format)?)
                .ok_or(SessionError::Format)?;
            if parts.next().is_some() {
                return Err(SessionError::Format);
            }
            if label_bytes.len() > 64 || content_bytes.len() > MAX_FIELD {
                return Err(SessionError::Range);
            }
            let label = String::from_utf8(label_bytes).map_err(|_| SessionError::Format)?;
            let content = String::from_utf8(content_bytes).map_err(|_| SessionError::Format)?;
            notes.push(NoteRevision {
                timestamp,
                label,
                content,
            });
        }
        if lines.next().is_some() {
            return Err(SessionError::Format);
        }

        let current = &workspaces[current_workspace as usize];
        let session = Session {
            current_workspace,
            workspace_count,
            open_apps: current.open_apps.clone(),
            active_app: current.active_app,
            workspaces,
            clipboard: Clipboard::from_entries(entries),
            undo_depth,
            undo_entries,
            editor_text,
            ui,
            notes,
        };
        session.validate()?;
        Ok(session)
    }
}

fn parse_u64_token(token: &str) -> Result<u64, SessionError> {
    if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SessionError::Format);
    }
    token.parse::<u64>().map_err(|_| SessionError::Format)
}
