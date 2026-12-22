// SPDX-License-Identifier: Apache-2.0
//! ZELQA desktop shell: window manager, workspaces, command palette,
//! notifications, settings and seven core apps built on `zelqa-ui`.
//!
//! `no_std` Rust with integer drawing on `zelqa-gfx`; D103 rebuilds the UI in
//! Varde after M22. All state changes are deterministic and exposed as an
//! accessibility report and a script report for host/QEMU comparison.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_design::{Color, Palette, radius, type_scale as ts};
use zelqa_experience::backup::{BackupError, BackupManifest};
use zelqa_experience::permissions::AccessReport;
use zelqa_experience::permissions::installed_packages;
use zelqa_experience::session::{NoteRevision, Session, SessionError, SessionUi, WorkspaceState};
use zelqa_experience::timetravel::{Revision, Timeline};
use zelqa_gfx::{Canvas, FP, Rect, Style as FontStyle, Typeface, scale_for, system_fonts};
pub use zelqa_ui::Key;
use zelqa_ui::Theme;

pub mod look;
#[cfg(test)]
mod tests;

/// A built-in application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppId {
    Files,
    Terminal,
    Editor,
    Images,
    Monitor,
    Calculator,
    Settings,
    Browser,
}

impl AppId {
    pub const ALL: [AppId; 8] = [
        AppId::Files,
        AppId::Terminal,
        AppId::Editor,
        AppId::Images,
        AppId::Monitor,
        AppId::Calculator,
        AppId::Settings,
        AppId::Browser,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            AppId::Files => "Filer",
            AppId::Terminal => "Terminal",
            AppId::Editor => "Editor",
            AppId::Images => "Bilder",
            AppId::Monitor => "System",
            AppId::Calculator => "Kalkulator",
            AppId::Settings => "Innstillinger",
            AppId::Browser => "Nett",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            AppId::Files => "files",
            AppId::Terminal => "terminal",
            AppId::Editor => "editor",
            AppId::Images => "images",
            AppId::Monitor => "monitor",
            AppId::Calculator => "calculator",
            AppId::Settings => "settings",
            AppId::Browser => "browser",
        }
    }

    pub const fn short(self) -> &'static str {
        match self {
            AppId::Files => "Fil",
            AppId::Terminal => "Ter",
            AppId::Editor => "Edi",
            AppId::Images => "Bil",
            AppId::Monitor => "Sys",
            AppId::Calculator => "Kal",
            AppId::Settings => "Inn",
            AppId::Browser => "Net",
        }
    }
}

/// Window arrangement for one workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    Floating,
    Tiling,
}

impl LayoutMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            LayoutMode::Floating => "floating",
            LayoutMode::Tiling => "tiling",
        }
    }

    pub const fn toggled(self) -> LayoutMode {
        match self {
            LayoutMode::Floating => LayoutMode::Tiling,
            LayoutMode::Tiling => LayoutMode::Floating,
        }
    }
}

/// One window in a workspace. Rectangles are derived from the layout mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: u32,
    pub app: AppId,
    pub minimized: bool,
    pub maximized: bool,
}

/// One workspace with its windows and active window.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub name: String,
    pub windows: Vec<Window>,
    pub active: Option<u32>,
    pub layout: LayoutMode,
}

impl Workspace {
    fn new(name: impl Into<String>) -> Self {
        Workspace {
            name: name.into(),
            windows: Vec::new(),
            active: None,
            layout: LayoutMode::Floating,
        }
    }
}

/// A desktop notification card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileEntry {
    name: &'static str,
    kind: &'static str,
}

const FILES: [FileEntry; 6] = [
    FileEntry {
        name: "Dokumenter",
        kind: "mappe",
    },
    FileEntry {
        name: "Bilder",
        kind: "mappe",
    },
    FileEntry {
        name: "Prosjekter",
        kind: "mappe",
    },
    FileEntry {
        name: "notater.txt",
        kind: "tekst",
    },
    FileEntry {
        name: "budsjett.csv",
        kind: "data",
    },
    FileEntry {
        name: "logo.png",
        kind: "bilde",
    },
];

const IMAGE_NAMES: [&str; 3] = ["Fjord", "Fjell", "Skog"];

/// Real desktop paths indexed for the system search overlay: the files shown in
/// Files and the image scenes shown in Images.
const SEARCH_PATHS: [&str; 9] = [
    "/Dokumenter",
    "/Bilder",
    "/Prosjekter",
    "/notater.txt",
    "/budsjett.csv",
    "/logo.png",
    "/Bilder/Fjord.png",
    "/Bilder/Fjell.png",
    "/Bilder/Skog.png",
];
/// Maximum number of search hits shown in the overlay at once.
const SEARCH_MAX: usize = 8;

/// File whose revisions the time-travel view manages (M20 T3).
const NOTES_PATH: &str = "/notater.txt";
/// Seed revisions of notater.txt: (timestamp, label, content), oldest first.
const NOTES_SEED: [(u64, &str, &str); 3] = [
    (1000, "første", "Første utkast\n"),
    (2000, "andre", "Andre utkast\nblåbærsyltetøy\n"),
    (3000, "ferdig", "Ferdig notat\nblåbærsyltetøy æøå\n"),
];
/// Logical clock step for new revisions.
const CLOCK_STEP: u64 = 1000;

const IMAGE_PNGS: [&[u8]; 3] = [
    include_bytes!("../../../assets/png/zelqa-fjord.png"),
    include_bytes!("../../../assets/png/zelqa-fjell.png"),
    include_bytes!("../../../assets/png/zelqa-skog.png"),
];
const SETTINGS_ROWS: [&str; 4] = ["Mørkt tema", "Animasjoner", "Varsler", "Bakgrunn"];

/// Viewport used by pointer hit-testing until a caller sets a different size.
pub const DEFAULT_VIEWPORT_W: i32 = 1024;
pub const DEFAULT_VIEWPORT_H: i32 = 768;

/// A real system monitor sample supplied by the caller (kernel performance
/// counters or a host measurement). The desktop never invents CPU/RAM values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemStats {
    pub cpu_pct: u32,
    pub ram_mb: u32,
    pub ram_total_mb: u32,
}

impl SystemStats {
    pub const fn new(cpu_pct: u32, ram_mb: u32, ram_total_mb: u32) -> Self {
        SystemStats {
            cpu_pct,
            ram_mb,
            ram_total_mb,
        }
    }
}

/// Revision history of one desktop file: metadata timeline from
/// `zelqa-experience` plus the stored content of each revision.
#[derive(Debug, Clone)]
struct NoteHistory {
    timeline: Timeline,
    contents: Vec<String>,
}

impl NoteHistory {
    fn new() -> Self {
        let mut history = NoteHistory {
            timeline: Timeline::new(NOTES_PATH),
            contents: Vec::new(),
        };
        for (stamp, label, content) in NOTES_SEED {
            history.record(stamp, label, content);
        }
        history
    }

    fn record(&mut self, stamp: u64, label: &str, content: &str) {
        let before = self.timeline.len();
        let accepted = self.timeline.record(stamp, label, content.as_bytes());
        if accepted && self.timeline.len() > before {
            self.contents.push(String::from(content));
        }
        while self.contents.len() > self.timeline.len() {
            self.contents.remove(0);
        }
    }

    fn current(&self) -> &str {
        self.contents.last().map(String::as_str).unwrap_or("")
    }

    /// All revisions as `(timestamp, label, content)`, oldest first.
    fn snapshot(&self) -> Vec<NoteRevision> {
        self.timeline
            .revisions()
            .iter()
            .zip(self.contents.iter())
            .map(|(rev, content)| NoteRevision {
                timestamp: rev.timestamp,
                label: rev.label.clone(),
                content: content.clone(),
            })
            .collect()
    }

    /// Replaces the history with saved revisions. Returns false when an entry
    /// is rejected or the timeline would not hold every saved revision.
    fn restore(&mut self, entries: &[NoteRevision]) -> bool {
        let mut history = NoteHistory {
            timeline: Timeline::new(NOTES_PATH),
            contents: Vec::new(),
        };
        for entry in entries {
            history.record(entry.timestamp, &entry.label, &entry.content);
        }
        if history.contents.len() != entries.len() {
            return false;
        }
        *self = history;
        true
    }
}

/// State of the M21 browser app: current page, history, form values, the
/// loaded page script and a short status line.
#[derive(Debug, Clone)]
struct BrowserState {
    page: String,
    history: Vec<String>,
    hist_pos: usize,
    doc: zelqa_browser::html::Document,
    sheet: zelqa_browser::css::Stylesheet,
    form: zelqa_browser::layout::FormState,
    js: Option<zelqa_browser::js::Js>,
    status: String,
}

impl BrowserState {
    fn new() -> Self {
        let mut state = BrowserState {
            page: String::new(),
            history: Vec::new(),
            hist_pos: 0,
            doc: zelqa_browser::html::Document {
                root: zelqa_browser::html::Element {
                    tag: String::from("#document"),
                    attrs: Vec::new(),
                    children: Vec::new(),
                },
            },
            sheet: zelqa_browser::css::Stylesheet::default(),
            form: zelqa_browser::layout::FormState::new(),
            js: None,
            status: String::from("Klar"),
        };
        state.history.push(String::from("hjem"));
        state.hist_pos = 0;
        state.load("hjem");
        state
    }

    fn page(&self) -> &'static zelqa_browser::pages::Page {
        zelqa_browser::pages::page(&self.page).unwrap_or_else(zelqa_browser::pages::start)
    }

    fn load(&mut self, id: &str) -> bool {
        let Some(page) = zelqa_browser::pages::page(id) else {
            self.status = format!("Fant ikke siden: {id}");
            return false;
        };
        self.form = zelqa_browser::layout::FormState::new();
        self.js = None;
        let doc = zelqa_browser::html::parse(page.html).unwrap_or_else(|_| {
            zelqa_browser::html::Document {
                root: zelqa_browser::html::Element {
                    tag: String::from("#document"),
                    attrs: Vec::new(),
                    children: Vec::new(),
                },
            }
        });
        self.sheet = zelqa_browser::css::Stylesheet::parse(page.css).unwrap_or_default();
        self.js = zelqa_browser::js::Js::load(&doc, &mut self.form).ok();
        self.doc = doc;
        self.page = String::from(page.id);
        self.status = String::from("Klar");
        true
    }
}

/// Complete desktop state: workspaces, shell and per-app state.
#[derive(Debug, Clone)]
pub struct Desktop {
    /// Time and date to show; `None` while the system has no wall clock.
    wall_time: Option<(String, String)>,
    pub theme: Theme,
    pub workspaces: Vec<Workspace>,
    pub current: usize,
    next_id: u32,
    pub palette_open: bool,
    pub palette_query: String,
    palette_index: usize,
    search_index: zelqa_search::Index,
    pub search_open: bool,
    pub search_query: String,
    search_selected: usize,
    search_last_opened: Option<String>,
    notes: NoteHistory,
    clock: u64,
    pub timetravel_open: bool,
    timetravel_selected: usize,
    undo_stack: zelqa_experience::undo::UndoStack,
    pub history_open: bool,
    history_focus: usize,
    history_last_action: String,
    clipboard: zelqa_experience::clipboard::Clipboard,
    pub clipboard_open: bool,
    clipboard_selected: usize,
    saved_session: Option<String>,
    pub session_open: bool,
    session_focus: usize,
    access_report: AccessReport,
    pub access_open: bool,
    access_selected: usize,
    backup_manifest_text: Option<String>,
    backup_contents: Vec<(String, Vec<u8>)>,
    backup_status: String,
    pub backup_open: bool,
    backup_focus: usize,
    backup_selected: usize,
    backup_skip: Vec<bool>,
    pub notifications: Vec<Notification>,
    animations: bool,
    notifications_enabled: bool,
    files_selected: usize,
    term_lines: Vec<String>,
    term_input: String,
    editor_text: String,
    image_index: usize,
    system_stats: Option<SystemStats>,
    monitor_samples: u32,
    monitor_paused: bool,
    calc_expr: String,
    calc_result: i32,
    settings_index: usize,
    /// Index into [`look::WALLPAPERS`].
    wallpaper: usize,
    term_history: Vec<String>,
    term_history_pos: usize,
    viewport_w: i32,
    viewport_h: i32,
    input_events: u32,
    browser: BrowserState,
}

fn contains_ignore_case(hay: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    if n.len() > h.len() {
        return false;
    }
    for i in 0..=h.len() - n.len() {
        if h[i..i + n.len()]
            .iter()
            .zip(n)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return true;
        }
    }
    false
}

fn parse_i32(s: &str) -> Option<i32> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let (neg, digits) = match t.as_bytes()[0] {
        b'-' => (true, &t[1..]),
        b'+' => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut v: i32 = 0;
    for b in digits.bytes() {
        v = v.checked_mul(10)?.checked_add(i32::from(b - b'0'))?;
    }
    Some(if neg { -v } else { v })
}

fn eval_calc(expr: &str) -> Option<i32> {
    let s = expr.trim();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut op: Option<(usize, u8)> = None;
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && matches!(b, b'+' | b'-' | b'*') {
            op = Some((i, b));
            break;
        }
    }
    let (i, b) = op?;
    let a = parse_i32(&s[..i])?;
    let c = parse_i32(&s[i + 1..])?;
    match b {
        b'+' => a.checked_add(c),
        b'-' => a.checked_sub(c),
        b'*' => a.checked_mul(c),
        _ => None,
    }
}

impl Default for Desktop {
    fn default() -> Self {
        Self::new()
    }
}

impl Desktop {
    pub fn new() -> Self {
        Desktop {
            wall_time: None,
            theme: Theme::Dark,
            workspaces: vec![Workspace::new("Hoved")],
            current: 0,
            next_id: 1,
            palette_open: false,
            palette_query: String::new(),
            palette_index: 0,
            search_index: {
                let mut index = zelqa_search::Index::new();
                for path in SEARCH_PATHS {
                    index.insert(path);
                }
                index.build();
                index
            },
            search_open: false,
            search_query: String::new(),
            search_selected: 0,
            search_last_opened: None,
            notes: NoteHistory::new(),
            clock: NOTES_SEED[NOTES_SEED.len() - 1].0,
            timetravel_open: false,
            timetravel_selected: 0,
            undo_stack: zelqa_experience::undo::UndoStack::new(64),
            history_open: false,
            history_focus: 0,
            history_last_action: String::new(),
            clipboard: zelqa_experience::clipboard::Clipboard::new(),
            clipboard_open: false,
            clipboard_selected: 0,
            saved_session: None,
            session_open: false,
            session_focus: 0,
            access_report: installed_packages(),
            access_open: false,
            access_selected: 0,
            backup_manifest_text: None,
            backup_contents: Vec::new(),
            backup_status: String::from("ingen"),
            backup_open: false,
            backup_focus: 0,
            backup_selected: 0,
            backup_skip: Vec::new(),
            notifications: Vec::new(),
            animations: true,
            notifications_enabled: true,
            files_selected: 0,
            term_lines: Vec::new(),
            term_input: String::new(),
            editor_text: String::new(),
            image_index: 0,
            system_stats: None,
            monitor_samples: 0,
            monitor_paused: false,
            calc_expr: String::new(),
            calc_result: 0,
            settings_index: 0,
            wallpaper: 0,
            term_history: Vec::new(),
            term_history_pos: 0,
            viewport_w: DEFAULT_VIEWPORT_W,
            viewport_h: DEFAULT_VIEWPORT_H,
            input_events: 0,
            browser: BrowserState::new(),
        }
    }

    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// Shows `time` (`"00:13"`) and `date` in the top bar and the big clock.
    pub fn set_clock(&mut self, time: &str, date: &str) {
        self.wall_time = Some((String::from(time), String::from(date)));
    }

    pub fn viewport(&self) -> (i32, i32) {
        (self.viewport_w, self.viewport_h)
    }

    /// Sets the render/viewport size used for pointer hit-testing.
    pub fn set_viewport(&mut self, width: i32, height: i32) {
        if width > 0 && height > 0 {
            self.viewport_w = width;
            self.viewport_h = height;
        }
    }

    fn k(&self) -> i32 {
        scale_for(self.viewport_w as u32, self.viewport_h as u32) as i32
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspaces[self.current]
    }

    fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.current]
    }

    pub fn open_app(&mut self, app: AppId) {
        self.palette_open = false;
        self.search_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_open = false;
        if let Some(w) = self
            .workspace_mut()
            .windows
            .iter_mut()
            .find(|w| w.app == app)
        {
            w.minimized = false;
            let id = w.id;
            self.workspace_mut().active = Some(id);
            self.bring_to_front(id);
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let ws = self.workspace_mut();
        ws.windows.push(Window {
            id,
            app,
            minimized: false,
            maximized: false,
        });
        ws.active = Some(id);
        self.bring_to_front(id);
    }

    fn bring_to_front(&mut self, id: u32) {
        let ws = self.workspace_mut();
        if let Some(pos) = ws.windows.iter().position(|w| w.id == id) {
            let w = ws.windows.remove(pos);
            ws.windows.push(w);
        }
    }

    pub fn close_active(&mut self) {
        if let Some(id) = self.workspace().active {
            self.close_window(id);
        }
    }

    pub fn close_window(&mut self, id: u32) {
        let ws = self.workspace_mut();
        ws.windows.retain(|w| w.id != id);
        if ws.active == Some(id) {
            ws.active = ws
                .windows
                .iter()
                .rev()
                .find(|w| !w.minimized)
                .map(|w| w.id)
                .or_else(|| ws.windows.last().map(|w| w.id));
        }
    }

    pub fn cycle_focus(&mut self, dir: i32) -> bool {
        let ws = self.workspace_mut();
        if ws.windows.is_empty() {
            ws.active = None;
            return false;
        }
        let cur = ws
            .active
            .and_then(|a| ws.windows.iter().position(|w| w.id == a));
        let next = match cur {
            Some(cur) => (cur as i32 + dir).rem_euclid(ws.windows.len() as i32) as usize,
            None if dir >= 0 => 0,
            None => ws.windows.len() - 1,
        };
        let id = ws.windows[next].id;
        ws.windows[next].minimized = false;
        ws.active = Some(id);
        self.bring_to_front(id);
        true
    }

    pub fn toggle_minimize_active(&mut self) {
        if let Some(id) = self.workspace().active {
            self.toggle_minimize_window(id);
        }
    }

    fn toggle_minimize_window(&mut self, id: u32) {
        let ws = self.workspace_mut();
        if let Some(w) = ws.windows.iter_mut().find(|w| w.id == id) {
            w.minimized = !w.minimized;
        }
        if ws
            .windows
            .iter()
            .find(|w| w.id == id)
            .is_some_and(|w| w.minimized)
        {
            let next = ws.windows.iter().rev().find(|w| !w.minimized).map(|w| w.id);
            ws.active = next.or(Some(id));
        } else if ws.windows.iter().any(|w| w.id == id && !w.minimized) {
            ws.active = Some(id);
            self.bring_to_front(id);
        }
    }

    pub fn toggle_maximize_active(&mut self) {
        if let Some(id) = self.workspace().active {
            self.toggle_maximize_window(id);
        }
    }

    fn toggle_maximize_window(&mut self, id: u32) {
        let ws = self.workspace_mut();
        if let Some(w) = ws.windows.iter_mut().find(|w| w.id == id) {
            w.maximized = !w.maximized;
        }
    }

    /// Accepts a real system monitor sample. Returns false while paused.
    pub fn submit_system_stats(&mut self, stats: SystemStats) -> bool {
        if self.monitor_paused {
            return false;
        }
        let total = stats.ram_total_mb.max(1);
        self.system_stats = Some(SystemStats {
            cpu_pct: stats.cpu_pct.min(100),
            ram_mb: stats.ram_mb.min(total),
            ram_total_mb: total,
        });
        self.monitor_samples = self.monitor_samples.saturating_add(1);
        true
    }

    pub fn system_stats(&self) -> Option<SystemStats> {
        self.system_stats
    }

    pub fn toggle_tiling(&mut self) {
        let ws = self.workspace_mut();
        ws.layout = ws.layout.toggled();
        for w in &mut ws.windows {
            w.maximized = false;
        }
    }

    pub fn new_workspace(&mut self) {
        // Saved sessions hold at most `MAX_WORKSPACES` workspaces.
        if self.workspaces.len() >= zelqa_experience::session::MAX_WORKSPACES as usize {
            return;
        }
        let n = self.workspaces.len() + 1;
        self.workspaces.push(Workspace::new(format!("Arbeid {n}")));
        self.current = self.workspaces.len() - 1;
    }

    pub fn switch_workspace(&mut self, index: usize) -> bool {
        if index < self.workspaces.len() {
            self.current = index;
            true
        } else {
            false
        }
    }

    /// Centre of a dock app button, for pointer input and layout tests.
    pub fn dock_button_center(&self, app: AppId) -> (i32, i32) {
        let i = AppId::ALL.iter().position(|a| *a == app).unwrap_or(0);
        center(dock_button_rect(
            i,
            self.viewport_w,
            self.viewport_h,
            self.k(),
        ))
    }

    pub fn palette_button_center(&self) -> (i32, i32) {
        center(palette_button_rect(self.viewport_w, self.k()))
    }

    pub fn search_button_center(&self) -> (i32, i32) {
        center(search_button_rect(self.viewport_w, self.k()))
    }

    pub fn timetravel_button_center(&self) -> (i32, i32) {
        center(timetravel_button_rect(self.viewport_w, self.k()))
    }

    pub fn history_button_center(&self) -> (i32, i32) {
        center(history_button_rect(self.viewport_w, self.k()))
    }

    pub fn clipboard_button_center(&self) -> (i32, i32) {
        center(clipboard_button_rect(self.viewport_w, self.k()))
    }

    pub fn session_button_center(&self) -> (i32, i32) {
        center(session_button_rect(self.viewport_w, self.k()))
    }

    pub fn access_button_center(&self) -> (i32, i32) {
        center(access_button_rect(self.viewport_w, self.k()))
    }

    pub fn backup_button_center(&self) -> (i32, i32) {
        center(backup_button_rect(self.viewport_w, self.k()))
    }

    /// Centre of the backup overlay action button (0 backup, 1 verify, 2 restore).
    pub fn backup_action_center(&self, slot: usize) -> Option<(i32, i32)> {
        if slot > 2 {
            return None;
        }
        Some(center(backup_action_rect(
            self.viewport_w,
            self.k(),
            self.backup_rows(),
            slot,
        )))
    }

    fn backup_rows(&self) -> usize {
        self.backup_contents.len()
    }

    /// Opens or closes the built-in backup overlay.
    pub fn toggle_backup(&mut self) {
        self.backup_open = !self.backup_open;
        self.palette_open = false;
        self.search_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_focus = 0;
    }

    /// The user data files a backup covers: the note and the clipboard history
    /// text.
    fn backup_user_files(&self) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        files.push((
            String::from("/notater.txt"),
            self.notes.current().as_bytes().to_vec(),
        ));
        let mut clips = String::new();
        for entry in self.clipboard.entries() {
            clips.push_str(&format!(
                "{} {}\n",
                u8::from(entry.pinned),
                zelqa_experience::hex_encode(entry.text.as_bytes())
            ));
        }
        files.push((String::from("/utklipp.txt"), clips.into_bytes()));
        files
    }

    /// Creates a backup manifest from the current user data and keeps the
    /// backed-up contents for verification and restore.
    pub fn create_backup(&mut self) -> bool {
        let files = self.backup_user_files();
        let mut manifest = BackupManifest::new(self.clock);
        for (path, content) in &files {
            if !manifest.add(path, content) {
                return false;
            }
        }
        self.backup_manifest_text = Some(manifest.to_text());
        self.backup_skip = vec![false; files.len()];
        self.backup_selected = 0;
        self.backup_contents = files;
        self.backup_status = String::from("lagret");
        true
    }

    /// Verifies the saved backup manifest against the live user data.
    pub fn verify_backup(&mut self) -> bool {
        let Some(text) = self.backup_manifest_text.clone() else {
            self.backup_status = String::from("ingen");
            return false;
        };
        let Ok(manifest) = BackupManifest::from_text(&text) else {
            self.backup_status = String::from("avvik");
            return false;
        };
        let files = self.backup_user_files();
        let refs: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(path, content)| (path.as_str(), content.as_slice()))
            .collect();
        match manifest.verify(&refs) {
            Ok(()) => {
                self.backup_status = String::from("verifisert");
                true
            }
            Err(BackupError::Missing) => {
                self.backup_status = String::from("mangler");
                false
            }
            Err(_) => {
                self.backup_status = String::from("avvik");
                false
            }
        }
    }

    /// Restores the backed-up note and clipboard contents, records a `backup`
    /// revision of the note and opens the editor with the restored text.
    fn restore_backup(&mut self) -> bool {
        let Some(text) = self.backup_manifest_text.clone() else {
            return false;
        };
        let Ok(manifest) = BackupManifest::from_text(&text) else {
            self.backup_status = String::from("avvik");
            return false;
        };
        let refs: Vec<(&str, &[u8])> = self
            .backup_contents
            .iter()
            .map(|(path, content)| (path.as_str(), content.as_slice()))
            .collect();
        if manifest.verify(&refs).is_err() {
            self.backup_status = String::from("avvik");
            return false;
        }
        if self.backup_skip.iter().all(|skip| *skip) {
            self.backup_status = String::from("ingen valgt");
            return false;
        }
        let selected = |path: &str| -> Option<Vec<u8>> {
            self.backup_contents
                .iter()
                .enumerate()
                .find_map(|(i, (p, content))| {
                    if p == path && !self.backup_skip.get(i).copied().unwrap_or(false) {
                        Some(content.clone())
                    } else {
                        None
                    }
                })
        };
        let note = selected("/notater.txt");
        let clip = selected("/utklipp.txt");
        let mut restored_note = false;
        if let Some(note) = note {
            let Ok(note_text) = String::from_utf8(note) else {
                return false;
            };
            self.clock = self.clock.saturating_add(CLOCK_STEP);
            let stamp = self.clock;
            self.notes.record(stamp, "backup", &note_text);
            self.editor_text = note_text;
            restored_note = true;
        }
        if let Some(clip) = clip
            && let Ok(clip_text) = String::from_utf8(clip)
        {
            let mut pairs: Vec<(String, bool)> = Vec::new();
            for line in clip_text.lines() {
                if let Some((pin, hex)) = line.split_once(' ')
                    && let Some(bytes) = zelqa_experience::hex_decode(hex)
                    && let Ok(text) = String::from_utf8(bytes)
                {
                    pairs.push((text, pin == "1"));
                }
            }
            let refs: Vec<(&str, bool)> = pairs
                .iter()
                .map(|(text, pinned)| (text.as_str(), *pinned))
                .collect();
            self.clipboard = zelqa_experience::clipboard::Clipboard::from_pairs(&refs);
        }
        if restored_note {
            self.open_app(AppId::Editor);
        }
        self.backup_open = false;
        self.backup_status = String::from("gjenopprettet");
        true
    }

    fn activate_backup_focus(&mut self) {
        match self.backup_focus {
            0 => {
                let _ = self.create_backup();
            }
            1 => {
                let _ = self.verify_backup();
            }
            _ => {
                let _ = self.restore_backup();
            }
        }
    }

    /// Centre of the visible access row at `index`.
    pub fn access_item_center(&self, index: usize) -> Option<(i32, i32)> {
        if index >= self.access_report.apps().len() {
            return None;
        }
        Some(center(access_item_rect(self.viewport_w, self.k(), index)))
    }

    /// Number of apps in the access report.
    pub fn access_len(&self) -> usize {
        self.access_report.apps().len()
    }

    /// Opens or closes the app access overview.
    pub fn toggle_access(&mut self) {
        self.access_open = !self.access_open;
        self.palette_open = false;
        self.search_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.backup_open = false;
        self.access_selected = 0;
    }

    /// Centre of the session overlay action button (0 save, 1 restore).
    pub fn session_action_center(&self, slot: usize) -> Option<(i32, i32)> {
        if slot > 1 {
            return None;
        }
        Some(center(session_action_rect(self.viewport_w, self.k(), slot)))
    }

    /// Opens or closes the saved session overlay.
    pub fn toggle_session(&mut self) {
        self.session_open = !self.session_open;
        self.palette_open = false;
        self.search_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.access_open = false;
        self.backup_open = false;
        self.session_focus = if self.saved_session.is_some() { 1 } else { 0 };
    }

    /// Captures the restorable desktop state: every workspace's open apps and
    /// active app, clipboard, undo snapshots, editor text, UI settings and
    /// note revisions.
    pub fn to_session(&self) -> Session {
        let mut workspaces = Vec::with_capacity(self.workspaces.len());
        for ws in &self.workspaces {
            let open_apps: Vec<u8> = ws
                .windows
                .iter()
                .filter_map(|w| AppId::ALL.iter().position(|a| *a == w.app).map(|i| i as u8))
                .collect();
            let active_app = ws
                .active
                .and_then(|id| ws.windows.iter().find(|w| w.id == id))
                .and_then(|w| AppId::ALL.iter().position(|a| *a == w.app))
                .map(|i| i as u8);
            workspaces.push(WorkspaceState {
                open_apps,
                active_app,
            });
        }
        let current = &workspaces[self.current];
        let undo_entries: Vec<String> = self.undo_stack.snapshots().to_vec();
        Session {
            current_workspace: self.current as u32,
            workspace_count: self.workspaces.len() as u32,
            open_apps: current.open_apps.clone(),
            active_app: current.active_app,
            workspaces,
            clipboard: self.clipboard.clone(),
            undo_depth: undo_entries.len() as u32,
            undo_entries,
            editor_text: self.editor_text.clone(),
            ui: SessionUi {
                light_theme: self.theme == Theme::Light,
                animations: self.animations,
                notifications: self.notifications_enabled,
                settings_index: self.settings_index as u8,
                files_selected: self.files_selected as u8,
                image_index: self.image_index as u8,
                calc_expr: self.calc_expr.clone(),
                calc_result: self.calc_result,
                wallpaper: self.wallpaper as u8,
            },
            notes: self.notes.snapshot(),
        }
    }

    /// Serializes the current desktop state to the saved-session text format.
    pub fn to_session_text(&self) -> String {
        self.to_session().to_text()
    }

    /// Rebuilds a desktop from a saved-session text. Invalid or truncated
    /// sessions are rejected with the decoder's error.
    pub fn restore_from_text(text: &str) -> Result<Desktop, SessionError> {
        let session = Session::from_text(text)?;
        Desktop::from_session(&session).ok_or(SessionError::Range)
    }

    fn from_session(session: &Session) -> Option<Desktop> {
        session.validate().ok()?;
        let workspace_count = session.workspace_count as usize;
        let mut d = Desktop::new();
        d.workspaces = (0..workspace_count)
            .map(|i| {
                Workspace::new(if i == 0 {
                    String::from("Hoved")
                } else {
                    format!("Arbeid {}", i + 1)
                })
            })
            .collect();
        for (index, ws) in session.workspaces.iter().enumerate() {
            d.current = index;
            for app_index in &ws.open_apps {
                if usize::from(*app_index) >= AppId::ALL.len() {
                    return None;
                }
                let app = AppId::ALL[usize::from(*app_index)];
                d.open_app(app);
            }
            if let Some(active) = ws.active_app {
                let app = *AppId::ALL.get(usize::from(active))?;
                let id = {
                    let ws = d.workspace_mut();
                    let win = ws.windows.iter_mut().find(|w| w.app == app)?;
                    win.minimized = false;
                    win.id
                };
                d.workspace_mut().active = Some(id);
            } else {
                d.workspace_mut().active = None;
            }
        }
        d.current = session.current_workspace as usize;
        d.clipboard = session.clipboard.clone();
        d.undo_stack.restore(&session.undo_entries);
        d.editor_text = session.editor_text.clone();
        d.theme = if session.ui.light_theme {
            Theme::Light
        } else {
            Theme::Dark
        };
        d.animations = session.ui.animations;
        d.notifications_enabled = session.ui.notifications;
        d.settings_index = usize::from(session.ui.settings_index) % SETTINGS_ROWS.len();
        d.wallpaper = usize::from(session.ui.wallpaper) % look::WALLPAPERS.len();
        d.files_selected = usize::from(session.ui.files_selected) % FILES.len();
        d.image_index = usize::from(session.ui.image_index) % IMAGE_NAMES.len();
        d.calc_expr = session.ui.calc_expr.clone();
        d.calc_result = session.ui.calc_result;
        if !session.notes.is_empty() {
            if !d.notes.restore(&session.notes) {
                return None;
            }
            d.clock = session
                .notes
                .iter()
                .map(|note| note.timestamp)
                .max()
                .unwrap_or(d.clock);
        }
        Some(d)
    }

    /// Saves the current state as the in-memory session snapshot.
    pub fn save_session(&mut self) -> bool {
        self.saved_session = Some(self.to_session_text());
        true
    }

    /// Restores the desktop from the in-memory session snapshot, keeping the
    /// snapshot so it can be restored again.
    fn restore_saved_session(&mut self) -> bool {
        let Some(text) = self.saved_session.clone() else {
            return false;
        };
        let Ok(session) = Session::from_text(&text) else {
            return false;
        };
        let Some(restored) = Desktop::from_session(&session) else {
            return false;
        };
        let saved = self.saved_session.clone();
        *self = restored;
        self.saved_session = saved;
        self.session_open = false;
        true
    }

    fn activate_session_focus(&mut self) {
        if self.session_focus == 0 {
            let _ = self.save_session();
        } else {
            let _ = self.restore_saved_session();
        }
    }

    /// Centre of the visible clipboard history row at `index`.
    pub fn clipboard_entry_center(&self, index: usize) -> Option<(i32, i32)> {
        if index >= self.clipboard.len() {
            return None;
        }
        Some(center(clipboard_entry_rect(
            self.viewport_w,
            self.k(),
            index,
        )))
    }

    /// Centre of the clipboard overlay action button (0 paste, 1 copy, 2 clear).
    pub fn clipboard_action_center(&self, slot: usize) -> Option<(i32, i32)> {
        if slot > 2 {
            return None;
        }
        Some(center(clipboard_action_rect(
            self.viewport_w,
            self.k(),
            self.clipboard.len(),
            slot,
        )))
    }

    /// Number of clipboard history entries.
    pub fn clipboard_len(&self) -> usize {
        self.clipboard.len()
    }

    /// Opens or closes the clipboard history overlay.
    pub fn toggle_clipboard(&mut self) {
        self.clipboard_open = !self.clipboard_open;
        self.palette_open = false;
        self.search_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_open = false;
        self.clipboard_selected = 0;
    }

    /// Text the active app would copy into the shared clipboard.
    fn copy_source_text(&self) -> Option<String> {
        let id = self.workspace().active?;
        let app = self.workspace().windows.iter().find(|w| w.id == id)?.app;
        let text = match app {
            AppId::Editor => self.editor_text.clone(),
            AppId::Terminal => self.term_input.clone(),
            AppId::Calculator => self.calc_expr.clone(),
            AppId::Files => String::from(FILES[self.files_selected].name),
            AppId::Images => String::from(IMAGE_NAMES[self.image_index]),
            _ => String::new(),
        };
        if text.is_empty() { None } else { Some(text) }
    }

    /// Copies the active app's text to the front of the clipboard history.
    pub fn copy_active_to_clipboard(&mut self) -> bool {
        let Some(text) = self.copy_source_text() else {
            return false;
        };
        self.clipboard.copy(&text)
    }

    /// Pastes the selected clipboard entry into the active text surface and
    /// moves the entry to the front. Returns true when text was inserted.
    fn paste_clipboard_selected(&mut self) -> bool {
        if self.clipboard.is_empty() {
            return false;
        }
        let index = self
            .clipboard_selected
            .min(self.clipboard.len().saturating_sub(1));
        let Some(text) = self.clipboard.select(index) else {
            return false;
        };
        self.clipboard_selected = 0;
        let Some(id) = self.workspace().active else {
            return false;
        };
        let Some(app) = self
            .workspace()
            .windows
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.app)
        else {
            return false;
        };
        let before = self.undo_snapshot();
        let pasted = match app {
            AppId::Editor => {
                let mut inserted = false;
                for ch in text.chars() {
                    if self.editor_text.len() + ch.len_utf8() > 512 {
                        break;
                    }
                    self.editor_text.push(ch);
                    inserted = true;
                }
                inserted
            }
            AppId::Terminal => {
                let mut inserted = false;
                for ch in text.chars() {
                    if ch.is_control() {
                        continue;
                    }
                    if self.term_input.len() + ch.len_utf8() > 64 {
                        break;
                    }
                    self.term_input.push(ch);
                    inserted = true;
                }
                inserted
            }
            AppId::Calculator => {
                let mut inserted = false;
                for ch in text.chars() {
                    if self.calc_expr.len() >= 32 {
                        break;
                    }
                    if matches!(ch, '0'..='9' | '+' | '-' | '*') {
                        self.calc_expr.push(ch);
                        inserted = true;
                    }
                }
                inserted
            }
            _ => false,
        };
        if pasted && self.undo_snapshot() != before {
            self.undo_stack.record(&before);
            self.history_last_action = String::from("clipboard");
        }
        pasted
    }

    /// Centre of the history overlay action button (0 undo, 1 redo).
    pub fn history_action_center(&self, slot: usize) -> Option<(i32, i32)> {
        if slot > 1 {
            return None;
        }
        Some(center(history_action_rect(self.viewport_w, self.k(), slot)))
    }

    /// Number of available undo steps.
    pub fn undo_depth(&self) -> usize {
        self.undo_stack.undo_depth()
    }

    /// Number of available redo steps.
    pub fn redo_depth(&self) -> usize {
        self.undo_stack.redo_depth()
    }

    /// Number of recorded revisions of notater.txt.
    pub fn note_revisions(&self) -> &[Revision] {
        self.notes.timeline.revisions()
    }

    /// Current content of notater.txt.
    pub fn note_content(&self) -> &str {
        self.notes.current()
    }

    /// Centre of the visible time-travel revision row at `index`.
    pub fn timetravel_item_center(&self, index: usize) -> Option<(i32, i32)> {
        if index >= self.notes.timeline.len() {
            return None;
        }
        Some(center(timetravel_item_rect(
            self.viewport_w,
            self.k(),
            index,
        )))
    }

    /// Centre of the visible search hit at `index`.
    pub fn search_item_center(&self, index: usize) -> Option<(i32, i32)> {
        let shown = self.search_results().len();
        if index >= shown {
            return None;
        }
        Some(center(search_item_rect(self.viewport_w, self.k(), index)))
    }

    /// Path of the most recent search hit that was opened, if any.
    pub fn search_last_opened(&self) -> Option<&str> {
        self.search_last_opened.as_deref()
    }

    pub fn layout_button_center(&self) -> (i32, i32) {
        center(layout_button_rect(self.viewport_w, self.k()))
    }

    pub fn workspace_button_center(&self, index: usize) -> Option<(i32, i32)> {
        if index < self.workspaces.len() {
            Some(center(workspace_button_rect(index, self.k())))
        } else {
            None
        }
    }

    pub fn new_workspace_button_center(&self) -> (i32, i32) {
        center(new_workspace_button_rect(self.workspaces.len(), self.k()))
    }

    /// Centre of the visible command-palette row at `index`.
    pub fn palette_item_center(&self, index: usize) -> Option<(i32, i32)> {
        let matches = self.palette_matches();
        if index >= matches.len() {
            return None;
        }
        let (w, k) = (self.viewport_w, self.k());
        let pw = 420 * k;
        let px0 = (w - pw) / 2;
        let py0 = 90 * k;
        let ry = py0 + (58 + index as i32 * 34) * k;
        Some(center(Rect::new(px0 + 10 * k, ry, pw - 20 * k, 30 * k)))
    }

    /// Centre of a visible window's title-bar control (0 minimize,
    /// 1 maximize, 2 close). Returns `None` for minimized or missing windows.
    pub fn window_control_center(&self, id: u32, slot: usize) -> Option<(i32, i32)> {
        let ws = self.workspace();
        let k = self.k();
        let visible: Vec<&Window> = ws.windows.iter().filter(|w| !w.minimized).collect();
        let idx = visible.iter().position(|w| w.id == id)?;
        let rect = window_rect(
            visible[idx],
            idx,
            visible.len(),
            desktop_area(self.viewport_w, self.viewport_h, k),
            k,
            ws.layout,
        );
        Some(center(window_control_rect(rect, slot, k)))
    }

    pub fn notify(&mut self, title: &str, body: &str) {
        if !self.notifications_enabled {
            return;
        }
        if self.notifications.len() >= 4 {
            self.notifications.remove(0);
        }
        self.notifications.push(Notification {
            title: String::from(title),
            body: String::from(body),
        });
    }

    pub fn dismiss_notifications(&mut self) {
        self.notifications.clear();
    }

    pub fn toggle_palette(&mut self) {
        self.palette_open = !self.palette_open;
        self.palette_query.clear();
        self.palette_index = 0;
        self.search_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_open = false;
    }

    /// Opens or closes the shared undo/redo history overlay.
    pub fn toggle_history(&mut self) {
        self.history_open = !self.history_open;
        self.palette_open = false;
        self.search_open = false;
        self.timetravel_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_open = false;
        self.history_focus = if self.undo_stack.can_undo() { 0 } else { 1 };
    }

    /// Undoes the most recent edit across editor, files, images, calculator
    /// and settings. Returns false when the undo stack is empty.
    pub fn undo(&mut self) -> bool {
        let current = self.undo_snapshot();
        let Some(previous) = self.undo_stack.undo(&current) else {
            return false;
        };
        if !self.apply_undo_snapshot(&previous) {
            return false;
        }
        self.notify("Angre", "Angret siste endring");
        true
    }

    /// Redoes the most recently undone edit. Returns false when the redo stack
    /// is empty.
    pub fn redo(&mut self) -> bool {
        let current = self.undo_snapshot();
        let Some(next) = self.undo_stack.redo(&current) else {
            return false;
        };
        if !self.apply_undo_snapshot(&next) {
            return false;
        }
        self.notify("Gjør om", "Gjorde om siste endring");
        true
    }

    fn activate_history_focus(&mut self) {
        if self.history_focus == 0 {
            let _ = self.undo();
        } else {
            let _ = self.redo();
        }
    }

    /// Encodes the undoable state: files selection, settings row, image index,
    /// theme and switches, calculator expression/result, editor text and
    /// terminal input.
    fn undo_snapshot(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.files_selected,
            self.settings_index,
            self.image_index,
            self.theme.as_str(),
            u8::from(self.animations),
            u8::from(self.notifications_enabled),
            zelqa_experience::hex_encode(self.calc_expr.as_bytes()),
            self.calc_result,
            zelqa_experience::hex_encode(self.editor_text.as_bytes()),
            zelqa_experience::hex_encode(self.term_input.as_bytes()),
            self.wallpaper
        )
    }

    fn apply_undo_snapshot(&mut self, snapshot: &str) -> bool {
        let parts: Vec<&str> = snapshot.split('|').collect();
        if parts.len() != 11 {
            return false;
        }
        let parse_index = |text: &str, max: usize| -> Option<usize> {
            text.parse::<usize>().ok().filter(|value| *value < max)
        };
        let Some(files) = parse_index(parts[0], FILES.len()) else {
            return false;
        };
        let Some(settings) = parse_index(parts[1], SETTINGS_ROWS.len()) else {
            return false;
        };
        let Some(image) = parse_index(parts[2], IMAGE_NAMES.len()) else {
            return false;
        };
        let theme = match parts[3] {
            "dark" => Theme::Dark,
            "light" => Theme::Light,
            _ => return false,
        };
        let animations = match parts[4] {
            "0" => false,
            "1" => true,
            _ => return false,
        };
        let notifications = match parts[5] {
            "0" => false,
            "1" => true,
            _ => return false,
        };
        let Some(calc_expr) =
            zelqa_experience::hex_decode(parts[6]).and_then(|bytes| String::from_utf8(bytes).ok())
        else {
            return false;
        };
        let Ok(calc_result) = parts[7].parse::<i32>() else {
            return false;
        };
        let Some(editor) =
            zelqa_experience::hex_decode(parts[8]).and_then(|bytes| String::from_utf8(bytes).ok())
        else {
            return false;
        };
        let Some(term) =
            zelqa_experience::hex_decode(parts[9]).and_then(|bytes| String::from_utf8(bytes).ok())
        else {
            return false;
        };
        let Some(wallpaper) = parse_index(parts[10], look::WALLPAPERS.len()) else {
            return false;
        };
        if editor.len() > 512 || calc_expr.len() > 32 || term.len() > 64 {
            return false;
        }
        self.wallpaper = wallpaper;
        self.files_selected = files;
        self.settings_index = settings;
        self.image_index = image;
        self.theme = theme;
        self.animations = animations;
        self.notifications_enabled = notifications;
        self.calc_expr = calc_expr;
        self.calc_result = calc_result;
        self.editor_text = editor;
        self.term_input = term;
        true
    }

    /// Timestamp of the revision selected in the time-travel overlay, if any.
    pub fn selected_revision_timestamp(&self) -> Option<u64> {
        self.notes
            .timeline
            .revisions()
            .get(self.timetravel_selected)
            .map(|revision| revision.timestamp)
    }

    /// Replaces the note history with revisions loaded from a real file store
    /// (for example the VFS revision log). Returns false when the entries are
    /// rejected; the existing history is kept in that case.
    pub fn load_note_revisions(&mut self, entries: &[(u64, String, String)]) -> bool {
        let notes: Vec<NoteRevision> = entries
            .iter()
            .map(|(timestamp, label, content)| NoteRevision {
                timestamp: *timestamp,
                label: label.clone(),
                content: content.clone(),
            })
            .collect();
        if notes.is_empty() || !self.notes.restore(&notes) {
            return false;
        }
        self.clock = notes
            .iter()
            .map(|n| n.timestamp)
            .max()
            .unwrap_or(self.clock);
        true
    }

    /// Opens or closes the time-travel view for notater.txt.
    pub fn toggle_timetravel(&mut self) {
        self.timetravel_open = !self.timetravel_open;
        self.palette_open = false;
        self.search_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_open = false;
        self.timetravel_selected = self.notes.timeline.len().saturating_sub(1);
    }

    /// Saves the editor buffer as a new revision of notater.txt when it
    /// changed. Returns true when a new revision was recorded.
    fn save_note_from_editor(&mut self) -> bool {
        if self.editor_text.is_empty() || self.editor_text == self.notes.current() {
            return false;
        }
        self.clock = self.clock.saturating_add(CLOCK_STEP);
        let stamp = self.clock;
        let text = self.editor_text.clone();
        self.notes.record(stamp, "lagret", &text);
        self.notify("Tidsreise", "Lagret ny versjon av notater.txt");
        true
    }

    /// Rolls notater.txt back to the selected revision: the editor buffer gets
    /// the old content and the rollback is recorded as a new revision.
    fn restore_note_revision(&mut self) {
        let Some((_index, content, label, was_newest)) = self.timetravel_target() else {
            return;
        };
        if was_newest {
            self.timetravel_open = false;
            self.notify("Tidsreise", "Nyeste versjon er aktiv");
            return;
        }
        self.clock = self.clock.saturating_add(CLOCK_STEP);
        let stamp = self.clock;
        self.notes.record(stamp, "rollback", &content);
        self.editor_text = content;
        self.open_app(AppId::Editor);
        self.timetravel_open = false;
        self.notify("Tidsreise", &format!("Rullet tilbake til {label}"));
    }

    fn timetravel_target(&self) -> Option<(usize, String, String, bool)> {
        let revisions = self.notes.timeline.revisions();
        if revisions.is_empty() {
            return None;
        }
        let index = self.timetravel_selected.min(revisions.len() - 1);
        let content = self.notes.contents.get(index)?.clone();
        let label = revisions[index].label.clone();
        Some((index, content, label, index + 1 == revisions.len()))
    }

    /// Opens or closes the system search overlay.
    pub fn toggle_search(&mut self) {
        self.search_open = !self.search_open;
        self.palette_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_open = false;
        self.search_query.clear();
        self.search_selected = 0;
    }

    fn search_results(&self) -> Vec<zelqa_search::Hit<'_>> {
        let mut out = Vec::new();
        let _ = self
            .search_index
            .query(&self.search_query, SEARCH_MAX, &mut out);
        out
    }

    fn open_search_selected(&mut self) {
        let results = self.search_results();
        if results.is_empty() {
            return;
        }
        let idx = self.search_selected.min(results.len() - 1);
        let path = String::from(results[idx].path);
        self.open_search_path(&path);
    }

    /// Opens a search hit in the app that owns it: Files for folders and root
    /// files, Images for the image scenes under `/Bilder`.
    fn open_search_path(&mut self, path: &str) {
        let name = zelqa_search::file_name(path);
        if let Some(pos) = FILES.iter().position(|f| f.name == name) {
            self.open_app(AppId::Files);
            self.files_selected = pos;
        } else if let Some(stem) = name.strip_suffix(".png")
            && let Some(pos) = IMAGE_NAMES.iter().position(|n| *n == stem)
        {
            self.open_app(AppId::Images);
            self.image_index = pos;
        } else {
            self.open_app(AppId::Files);
        }
        self.search_last_opened = Some(String::from(path));
        self.search_open = false;
        self.search_query.clear();
        self.search_selected = 0;
        self.notify("Systemsøk", &format!("Åpnet {name}"));
    }

    fn palette_matches(&self) -> Vec<AppId> {
        AppId::ALL
            .into_iter()
            .filter(|a| contains_ignore_case(a.title(), &self.palette_query))
            .collect()
    }

    fn run_palette_selected(&mut self) {
        let matches = self.palette_matches();
        if matches.is_empty() {
            return;
        }
        let idx = self.palette_index.min(matches.len() - 1);
        let app = matches[idx];
        self.open_app(app);
        self.notify("Kommandopalett", &format!("Åpnet {}", app.title()));
    }

    fn app_key(&mut self, app: AppId, key: Key) -> bool {
        let before = self.undo_snapshot();
        let changed = self.app_key_inner(app, key);
        if changed && self.undo_snapshot() != before {
            self.undo_stack.record(&before);
            self.history_last_action = String::from(match app {
                AppId::Files => "files",
                AppId::Editor => "editor",
                AppId::Images => "images",
                AppId::Calculator => "calculator",
                AppId::Settings => "settings",
                AppId::Terminal => "terminal",
                AppId::Monitor => "monitor",
                AppId::Browser => "browser",
            });
        }
        changed
    }

    fn app_key_inner(&mut self, app: AppId, key: Key) -> bool {
        match app {
            AppId::Terminal => match key {
                Key::Char(c) if !c.is_control() && self.term_input.len() < 64 => {
                    self.term_history_pos = self.term_history.len();
                    self.term_input.push(c);
                    true
                }
                Key::Backspace => {
                    self.term_history_pos = self.term_history.len();
                    self.term_input.pop().is_some()
                }
                Key::Up => {
                    if self.term_history.is_empty() || self.term_history_pos == 0 {
                        false
                    } else {
                        self.term_history_pos -= 1;
                        self.term_input = self.term_history[self.term_history_pos].clone();
                        true
                    }
                }
                Key::Down => {
                    if self.term_history_pos >= self.term_history.len() {
                        false
                    } else {
                        self.term_history_pos += 1;
                        self.term_input = if self.term_history_pos == self.term_history.len() {
                            String::new()
                        } else {
                            self.term_history[self.term_history_pos].clone()
                        };
                        true
                    }
                }
                Key::Enter => {
                    self.term_execute();
                    true
                }
                _ => false,
            },
            AppId::Editor => match key {
                Key::Char(c) if !c.is_control() && self.editor_text.len() < 512 => {
                    self.editor_text.push(c);
                    true
                }
                Key::Backspace => self.editor_text.pop().is_some(),
                Key::Enter if self.editor_text.len() < 512 => {
                    self.editor_text.push('\n');
                    true
                }
                Key::Escape => self.save_note_from_editor(),
                _ => false,
            },
            AppId::Files => match key {
                Key::Down => {
                    if self.files_selected + 1 < FILES.len() {
                        self.files_selected += 1;
                        true
                    } else {
                        false
                    }
                }
                Key::Up => {
                    if self.files_selected > 0 {
                        self.files_selected -= 1;
                        true
                    } else {
                        false
                    }
                }
                Key::Enter => {
                    self.notify(
                        "Filer",
                        &format!("Valgte {}", FILES[self.files_selected].name),
                    );
                    true
                }
                _ => false,
            },
            AppId::Images => match key {
                Key::Right => {
                    self.image_index = (self.image_index + 1) % IMAGE_NAMES.len();
                    true
                }
                Key::Left => {
                    self.image_index =
                        (self.image_index + IMAGE_NAMES.len() - 1) % IMAGE_NAMES.len();
                    true
                }
                _ => false,
            },
            AppId::Monitor => match key {
                Key::Space => {
                    self.monitor_paused = !self.monitor_paused;
                    true
                }
                _ => false,
            },
            AppId::Calculator => match key {
                Key::Char(c) if !c.is_control() && matches!(c, '0'..='9' | '+' | '-' | '*') => {
                    if self.calc_expr.len() < 32 {
                        self.calc_expr.push(c);
                    }
                    true
                }
                Key::Char('c') | Key::Char('C') | Key::Escape => {
                    self.calc_expr.clear();
                    self.calc_result = 0;
                    true
                }
                Key::Backspace => self.calc_expr.pop().is_some(),
                Key::Enter => {
                    self.calc_result = eval_calc(&self.calc_expr).unwrap_or(0);
                    true
                }
                _ => false,
            },
            AppId::Settings => match key {
                Key::Down => {
                    self.settings_index = (self.settings_index + 1) % SETTINGS_ROWS.len();
                    true
                }
                Key::Up => {
                    self.settings_index =
                        (self.settings_index + SETTINGS_ROWS.len() - 1) % SETTINGS_ROWS.len();
                    true
                }
                Key::Enter | Key::Space => {
                    self.change_setting(self.settings_index);
                    true
                }
                _ => false,
            },
            AppId::Browser => self.browser_key(key),
        }
    }

    /// Flips the switch on settings row `row`, or steps to the next wallpaper.
    fn change_setting(&mut self, row: usize) {
        match row {
            0 => self.theme = self.theme.toggled(),
            1 => self.animations = !self.animations,
            2 => self.notifications_enabled = !self.notifications_enabled,
            _ => self.wallpaper = (self.wallpaper + 1) % look::WALLPAPERS.len(),
        }
    }

    /// Index into [`look::WALLPAPERS`] of the chosen background.
    pub fn wallpaper(&self) -> usize {
        self.wallpaper
    }

    /// Where settings row `row` is on screen, when Settings is open.
    pub fn settings_row_center(&self, row: usize) -> Option<(i32, i32)> {
        let k = self.k();
        let ws = self.workspace();
        let visible: Vec<&Window> = ws.windows.iter().filter(|w| !w.minimized).collect();
        let (index, win) = visible
            .iter()
            .enumerate()
            .find(|(_, w)| w.app == AppId::Settings)?;
        let area = desktop_area(self.viewport_w, self.viewport_h, k);
        let r = window_rect(win, index, visible.len(), area, k, ws.layout);
        Some(center(settings_row_rect(window_content(r, k), row, k)))
    }

    /// Layout of the current browser page at `width` CSS pixels.
    fn browser_layout(&self, width: i32, palette: &Palette) -> zelqa_browser::layout::Layout {
        zelqa_browser::layout::layout_document(
            &self.browser.doc,
            &self.browser.sheet,
            palette,
            width.max(160),
            &self.browser.form,
        )
    }

    /// Current browser page id.
    pub fn browser_page(&self) -> &str {
        &self.browser.page
    }

    /// Current browser URL shown in the toolbar.
    pub fn browser_url(&self) -> String {
        format!("zelqa://{}", self.browser.page)
    }

    /// Short browser status line.
    pub fn browser_status(&self) -> &str {
        &self.browser.status
    }

    /// Navigates the browser to a built-in page (`hjem`, `artikkel`, `skjema`
    /// with or without `.html`) and records it in the history.
    pub fn browser_navigate(&mut self, url: &str) -> bool {
        let Some(page) = zelqa_browser::pages::page(url) else {
            self.browser.status = format!("Fant ikke siden: {url}");
            return false;
        };
        if !self.browser.load(page.id) {
            return false;
        }
        self.browser.history.truncate(self.browser.hist_pos + 1);
        if self.browser.history.last().map(String::as_str) != Some(page.id) {
            self.browser.history.push(String::from(page.id));
        }
        self.browser.hist_pos = self.browser.history.len() - 1;
        true
    }

    /// Goes back in the browser history.
    pub fn browser_back(&mut self) -> bool {
        if self.browser.hist_pos == 0 {
            return false;
        }
        self.browser.hist_pos -= 1;
        let id = self.browser.history[self.browser.hist_pos].clone();
        self.browser.load(&id)
    }

    /// Goes forward in the browser history.
    pub fn browser_forward(&mut self) -> bool {
        if self.browser.hist_pos + 1 >= self.browser.history.len() {
            return false;
        }
        self.browser.hist_pos += 1;
        let id = self.browser.history[self.browser.hist_pos].clone();
        self.browser.load(&id)
    }

    /// Text set on an element by a page script, if any.
    pub fn browser_text(&self, id: &str) -> Option<&str> {
        self.browser.form.text(id)
    }

    /// Value of a form field in the browser page.
    pub fn browser_input(&self, id: &str) -> &str {
        self.browser.form.value(id)
    }

    fn browser_focus_key(action: &zelqa_browser::layout::Action) -> String {
        match action {
            zelqa_browser::layout::Action::Link { href } => format!("link:{href}"),
            zelqa_browser::layout::Action::TextInput { id }
            | zelqa_browser::layout::Action::Checkbox { id }
            | zelqa_browser::layout::Action::Button { id } => id.clone(),
        }
    }

    fn browser_page_palette(&self) -> &'static Palette {
        self.theme.appearance().palette()
    }

    fn browser_items(&self) -> Vec<zelqa_browser::layout::Interactive> {
        let p = self.browser_page_palette();
        self.browser_layout(760, p).interactive
    }

    /// Moves keyboard focus to the next or previous link or form control.
    pub fn browser_focus_next(&mut self, dir: i32) -> bool {
        let items = self.browser_items();
        if items.is_empty() {
            return false;
        }
        let keys: Vec<String> = items
            .iter()
            .map(|i| Self::browser_focus_key(&i.action))
            .collect();
        let current = self
            .browser
            .form
            .focus
            .as_ref()
            .and_then(|focus| keys.iter().position(|k| k == focus));
        let next = match current {
            Some(pos) => (pos as i32 + dir).rem_euclid(keys.len() as i32) as usize,
            None if dir >= 0 => 0,
            None => keys.len() - 1,
        };
        self.browser.form.focus = Some(keys[next].clone());
        true
    }

    /// Focuses a specific browser control by its key (text/checkbox/button id
    /// or `link:<href>`). Returns false when the page has no such control.
    pub fn browser_focus_target(&mut self, key: &str) -> bool {
        let items = self.browser_items();
        let exists = items
            .iter()
            .any(|i| Self::browser_focus_key(&i.action) == key);
        if exists {
            self.browser.form.focus = Some(String::from(key));
        }
        exists
    }

    fn browser_activate_focused(&mut self) -> bool {
        let Some(focus) = self.browser.form.focus.clone() else {
            return false;
        };
        let items = self.browser_items();
        let Some(item) = items
            .iter()
            .find(|i| Self::browser_focus_key(&i.action) == focus)
        else {
            return false;
        };
        let action = item.action.clone();
        self.browser_activate_action(&action)
    }

    fn browser_activate_action(&mut self, action: &zelqa_browser::layout::Action) -> bool {
        use zelqa_browser::layout::Action;
        match action {
            Action::Link { href } => self.browser_navigate(href),
            Action::TextInput { id } => {
                self.browser.form.focus = Some(id.clone());
                true
            }
            Action::Checkbox { id } => {
                let now = !self.browser.form.checked(id);
                self.browser.form.set_checked(id, now);
                self.browser.form.focus = Some(id.clone());
                true
            }
            Action::Button { id } => {
                self.browser.form.focus = Some(id.clone());
                let handler = self.browser_onclick(id);
                if let Some(handler) = handler {
                    match self.browser.js.as_mut() {
                        Some(js) => {
                            if js.run_handler(&handler, &mut self.browser.form).is_err() {
                                self.browser.status = String::from("Skriptfeil");
                                return false;
                            }
                        }
                        None => {
                            let doc = self.browser.doc.clone();
                            match zelqa_browser::js::Js::load(&doc, &mut self.browser.form) {
                                Ok(mut js) => {
                                    let _ = js.run_handler(&handler, &mut self.browser.form);
                                    self.browser.js = Some(js);
                                }
                                Err(_) => {
                                    self.browser.status = String::from("Skriptfeil");
                                    return false;
                                }
                            }
                        }
                    }
                }
                true
            }
        }
    }

    fn browser_onclick(&self, id: &str) -> Option<String> {
        self.browser
            .doc
            .root
            .find_id(id)
            .and_then(|el| el.attr("onclick"))
            .map(String::from)
    }

    fn browser_focused_is_text(&self) -> Option<String> {
        let focus = self.browser.form.focus.clone()?;
        let items = self.browser_items();
        items.iter().find_map(|item| match &item.action {
            zelqa_browser::layout::Action::TextInput { id }
                if Self::browser_focus_key(&item.action) == focus =>
            {
                Some(id.clone())
            }
            _ => None,
        })
    }

    fn browser_key(&mut self, key: Key) -> bool {
        match key {
            Key::Escape => {
                if self.browser.form.focus.is_some() {
                    self.browser.form.focus = None;
                    true
                } else {
                    false
                }
            }
            Key::Char(c) => {
                if let Some(id) = self.browser_focused_is_text() {
                    self.browser.form.push_value(&id, c);
                    true
                } else if c == ' ' {
                    self.browser_activate_focused()
                } else {
                    false
                }
            }
            Key::Backspace => {
                if let Some(id) = self.browser_focused_is_text() {
                    self.browser.form.pop_value(&id);
                    true
                } else {
                    false
                }
            }
            Key::Enter => self.browser_activate_focused(),
            Key::Space => {
                if let Some(id) = self.browser_focused_is_text() {
                    self.browser.form.push_value(&id, ' ');
                    true
                } else {
                    self.browser_activate_focused()
                }
            }
            _ => false,
        }
    }

    fn browser_pointer(&mut self, _id: u32, r: Rect, x: i32, y: i32, k: i32) -> bool {
        let bar_h = 30 * k;
        let content = Rect::new(
            r.x + 12 * k,
            r.y + bar_h + 10 * k,
            r.w - 24 * k,
            r.h - bar_h - 20 * k,
        );
        if !inside(content, x, y) {
            return false;
        }
        let tb_h = 28 * k;
        let back = Rect::new(content.x, content.y, 54 * k, tb_h - 4 * k);
        let fwd = Rect::new(content.x + 58 * k, content.y, 48 * k, tb_h - 4 * k);
        if inside(back, x, y) {
            let _ = self.browser_back();
            return true;
        }
        if inside(fwd, x, y) {
            let _ = self.browser_forward();
            return true;
        }
        let page_rect = Rect::new(content.x, content.y + tb_h, content.w, content.h - tb_h);
        if !inside(page_rect, x, y) {
            return true;
        }
        let palette = self.browser_page_palette();
        let layout = self.browser_layout(page_rect.w, palette);
        let lx = x - page_rect.x;
        let ly = y - page_rect.y;
        if let Some(item) = zelqa_browser::layout::hit_test(&layout, lx, ly) {
            let action = item.action.clone();
            self.browser.form.focus = Some(Self::browser_focus_key(&action));
            self.browser_activate_action(&action);
        } else {
            self.browser.form.focus = None;
        }
        true
    }

    fn draw_browser(&self, c: &mut Canvas<'_>, r: Rect, k: i32, p: &Palette) {
        let tb_h = 28 * k;
        c.fill_rect(Rect::new(r.x, r.y, r.w, tb_h), p.surface);
        let caption = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        let back = Rect::new(r.x, r.y, 54 * k, tb_h - 4 * k);
        let fwd = Rect::new(r.x + 58 * k, r.y, 48 * k, tb_h - 4 * k);
        let can_back = self.browser.hist_pos > 0;
        let can_fwd = self.browser.hist_pos + 1 < self.browser.history.len();
        for (rect, label, enabled) in [(back, "Tilbake", can_back), (fwd, "Frem", can_fwd)] {
            c.fill_round_rect(
                rect,
                radius::SMALL as i32 * k,
                if enabled { p.accent } else { p.surface_raised },
                255,
            );
            draw_text(
                c,
                label,
                rect.x + 8 * k,
                rect.y + 16 * k,
                style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                if enabled { p.on_accent } else { p.text_muted },
            );
        }
        let addr = Rect::new(r.x + 112 * k, r.y, (r.w - 112 * k).max(0), tb_h - 4 * k);
        c.fill_round_rect(addr, radius::SMALL as i32 * k, p.surface_raised, 255);
        let url = format!(
            "zelqa://{} · {}",
            self.browser.page,
            self.browser.page().title
        );
        draw_text(
            c,
            &url,
            addr.x + 8 * k,
            addr.y + 16 * k,
            caption,
            p.text_muted,
        );
        let page_rect = Rect::new(r.x, r.y + tb_h, r.w, r.h - tb_h);
        if page_rect.w <= 0 || page_rect.h <= 0 {
            return;
        }
        let layout = self.browser_layout(page_rect.w, p);
        zelqa_browser::render::paint_at(
            c,
            &layout,
            p,
            p.surface_raised,
            (page_rect.x, page_rect.y),
            zelqa_browser::layout::PxRect::new(page_rect.x, page_rect.y, page_rect.w, page_rect.h),
            zelqa_browser::pages::image,
        );
    }

    fn term_execute(&mut self) {
        let input = core::mem::take(&mut self.term_input);
        let trimmed = input.trim();
        self.term_lines.push(format!("zelqa> {trimmed}"));
        if trimmed.is_empty() {
            self.term_history_pos = self.term_history.len();
            return;
        }
        if self.term_history.last().map(String::as_str) != Some(trimmed) {
            self.term_history.push(String::from(trimmed));
        }
        self.term_history_pos = self.term_history.len();
        let mut parts = trimmed.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();
        match cmd {
            "hjelp" | "help" => {
                self.term_lines.push(String::from(
                    "kommandoer: hjelp, ls, klar, ekko <tekst>, tid",
                ));
            }
            "ls" => {
                let names: Vec<&str> = FILES.iter().map(|f| f.name).collect();
                self.term_lines.push(names[..3].join("  "));
                self.term_lines.push(names[3..].join("  "));
            }
            "klar" | "clear" => self.term_lines.clear(),
            "ekko" | "echo" => self.term_lines.push(String::from(rest)),
            "tid" => self.term_lines.push(String::from("12:00")),
            _ => self.term_lines.push(format!("ukjent kommando: {cmd}")),
        }
    }

    /// Delivers one key. Tab/Backtab cycle window focus; Escape closes the
    /// palette or clears a calculator entry; other keys go to the active app.
    pub fn handle(&mut self, key: Key) -> bool {
        self.input_events = self.input_events.saturating_add(1);
        if self.backup_open {
            let rows = self.backup_rows();
            match key {
                Key::Escape => self.backup_open = false,
                Key::Left => self.backup_focus = (self.backup_focus + 2) % 3,
                Key::Right => self.backup_focus = (self.backup_focus + 1) % 3,
                Key::Down if rows > 0 => {
                    self.backup_selected = (self.backup_selected + 1) % rows;
                }
                Key::Up if rows > 0 => {
                    self.backup_selected = (self.backup_selected + rows - 1) % rows;
                }
                Key::Space if rows > 0 => {
                    if let Some(skip) = self.backup_skip.get_mut(self.backup_selected) {
                        *skip = !*skip;
                    }
                }
                Key::Enter => self.activate_backup_focus(),
                _ => {}
            }
            return true;
        }
        if self.access_open {
            match key {
                Key::Escape => self.access_open = false,
                Key::Down => {
                    let n = self.access_report.apps().len();
                    if n > 0 {
                        self.access_selected = (self.access_selected + 1) % n;
                    }
                }
                Key::Up => {
                    let n = self.access_report.apps().len();
                    if n > 0 {
                        self.access_selected = (self.access_selected + n - 1) % n;
                    }
                }
                _ => {}
            }
            return true;
        }
        if self.session_open {
            match key {
                Key::Escape => self.session_open = false,
                Key::Left => self.session_focus = 0,
                Key::Right => self.session_focus = 1,
                Key::Enter => self.activate_session_focus(),
                _ => {}
            }
            return true;
        }
        if self.clipboard_open {
            match key {
                Key::Escape => self.clipboard_open = false,
                Key::Down => {
                    let n = self.clipboard.len();
                    if n > 0 {
                        self.clipboard_selected = (self.clipboard_selected + 1) % n;
                    }
                }
                Key::Up => {
                    let n = self.clipboard.len();
                    if n > 0 {
                        self.clipboard_selected = (self.clipboard_selected + n - 1) % n;
                    }
                }
                Key::Space => {
                    if !self.clipboard.is_empty() {
                        let index = self
                            .clipboard_selected
                            .min(self.clipboard.len().saturating_sub(1));
                        let _ = self.clipboard.toggle_pin(index);
                    }
                }
                Key::Enter => {
                    let _ = self.paste_clipboard_selected();
                }
                _ => {}
            }
            return true;
        }
        if self.history_open {
            match key {
                Key::Escape => self.history_open = false,
                Key::Left => self.history_focus = 0,
                Key::Right => self.history_focus = 1,
                Key::Enter => self.activate_history_focus(),
                _ => {}
            }
            return true;
        }
        if self.timetravel_open {
            match key {
                Key::Escape => self.timetravel_open = false,
                Key::Down => {
                    let n = self.notes.timeline.len();
                    if n > 0 {
                        self.timetravel_selected = (self.timetravel_selected + 1) % n;
                    }
                }
                Key::Up => {
                    let n = self.notes.timeline.len();
                    if n > 0 {
                        self.timetravel_selected = (self.timetravel_selected + n - 1) % n;
                    }
                }
                Key::Enter => self.restore_note_revision(),
                _ => {}
            }
            return true;
        }
        if self.search_open {
            match key {
                Key::Escape => self.search_open = false,
                Key::Down => {
                    let n = self.search_results().len();
                    if n > 0 {
                        self.search_selected = (self.search_selected + 1) % n;
                    }
                }
                Key::Up => {
                    let n = self.search_results().len();
                    if n > 0 {
                        self.search_selected = (self.search_selected + n - 1) % n;
                    }
                }
                Key::Enter => self.open_search_selected(),
                Key::Backspace => {
                    self.search_query.pop();
                    self.search_selected = 0;
                }
                Key::Char(c) if !c.is_control() && self.search_query.len() < 64 => {
                    self.search_query.push(c);
                    self.search_selected = 0;
                }
                _ => {}
            }
            return true;
        }
        if self.palette_open {
            match key {
                Key::Escape => self.palette_open = false,
                Key::Down => {
                    let n = self.palette_matches().len();
                    if n > 0 {
                        self.palette_index = (self.palette_index + 1) % n;
                    }
                }
                Key::Up => {
                    let n = self.palette_matches().len();
                    if n > 0 {
                        self.palette_index = (self.palette_index + n - 1) % n;
                    }
                }
                Key::Enter => self.run_palette_selected(),
                Key::Backspace => {
                    self.palette_query.pop();
                    self.palette_index = 0;
                }
                Key::Char(c) if !c.is_control() && self.palette_query.len() < 32 => {
                    self.palette_query.push(c);
                    self.palette_index = 0;
                }
                _ => {}
            }
            return true;
        }
        let Some(id) = self.workspace().active else {
            return match key {
                Key::Tab => self.cycle_focus(1),
                Key::Backtab => self.cycle_focus(-1),
                _ => false,
            };
        };
        let Some(app) = self
            .workspace()
            .windows
            .iter()
            .find(|w| w.id == id)
            .map(|w| w.app)
        else {
            return false;
        };
        if app == AppId::Browser {
            match key {
                Key::Tab => return self.browser_focus_next(1),
                Key::Backtab => return self.browser_focus_next(-1),
                _ => {}
            }
        } else {
            match key {
                Key::Tab => return self.cycle_focus(1),
                Key::Backtab => return self.cycle_focus(-1),
                _ => {}
            }
        }
        self.app_key(app, key)
    }

    /// Delivers one left-button pointer click at viewport coordinates.
    /// Hit areas match the drawn panel, dock, window title bars and palette.
    pub fn handle_pointer(&mut self, x: i32, y: i32) -> bool {
        self.input_events = self.input_events.saturating_add(1);
        let (w, h) = (self.viewport_w, self.viewport_h);
        let k = self.k();
        if self.backup_open {
            let rows = self.backup_rows();
            for row in 0..rows {
                if inside(backup_file_rect(w, k, row), x, y) {
                    self.backup_selected = row;
                    if let Some(skip) = self.backup_skip.get_mut(row) {
                        *skip = !*skip;
                    }
                    return true;
                }
            }
            for slot in 0..3 {
                if inside(backup_action_rect(w, k, rows, slot), x, y) {
                    self.backup_focus = slot;
                    self.activate_backup_focus();
                    return true;
                }
            }
            if inside(backup_panel_rect(w, k, rows), x, y) {
                return true;
            }
            if inside(backup_button_rect(w, k), x, y) {
                self.toggle_backup();
                return true;
            }
            self.backup_open = false;
            return true;
        }
        if inside(backup_button_rect(w, k), x, y) {
            self.toggle_backup();
            return true;
        }
        if self.access_open {
            let shown = self.access_report.apps().len();
            for i in 0..shown {
                if inside(access_item_rect(w, k, i), x, y) {
                    self.access_selected = i;
                    return true;
                }
            }
            if inside(access_panel_rect(w, k, shown), x, y) {
                return true;
            }
            if inside(access_button_rect(w, k), x, y) {
                self.toggle_access();
                return true;
            }
            self.access_open = false;
            return true;
        }
        if inside(access_button_rect(w, k), x, y) {
            self.toggle_access();
            return true;
        }
        if self.session_open {
            for slot in 0..2 {
                if inside(session_action_rect(w, k, slot), x, y) {
                    self.session_focus = slot;
                    self.activate_session_focus();
                    return true;
                }
            }
            if inside(session_panel_rect(w, k), x, y) {
                return true;
            }
            if inside(session_button_rect(w, k), x, y) {
                self.toggle_session();
                return true;
            }
            self.session_open = false;
            return true;
        }
        if inside(session_button_rect(w, k), x, y) {
            self.toggle_session();
            return true;
        }
        if self.clipboard_open {
            let shown = self.clipboard.len();
            for i in 0..shown {
                if inside(clipboard_entry_rect(w, k, i), x, y) {
                    self.clipboard_selected = i;
                    let _ = self.paste_clipboard_selected();
                    return true;
                }
            }
            for slot in 0..3 {
                if inside(clipboard_action_rect(w, k, shown, slot), x, y) {
                    match slot {
                        0 => {
                            let _ = self.paste_clipboard_selected();
                        }
                        1 => {
                            let _ = self.copy_active_to_clipboard();
                        }
                        _ => {
                            self.clipboard.clear_unpinned();
                            self.clipboard_selected = self
                                .clipboard_selected
                                .min(self.clipboard.len().saturating_sub(1));
                        }
                    }
                    return true;
                }
            }
            if inside(clipboard_panel_rect(w, k, shown), x, y) {
                return true;
            }
            if inside(clipboard_button_rect(w, k), x, y) {
                self.toggle_clipboard();
                return true;
            }
            self.clipboard_open = false;
            return true;
        }
        if inside(clipboard_button_rect(w, k), x, y) {
            self.toggle_clipboard();
            return true;
        }
        if self.history_open {
            for slot in 0..2 {
                if inside(history_action_rect(w, k, slot), x, y) {
                    self.history_focus = slot;
                    self.activate_history_focus();
                    return true;
                }
            }
            if inside(history_panel_rect(w, k), x, y) {
                return true;
            }
            if inside(history_button_rect(w, k), x, y) {
                self.toggle_history();
                return true;
            }
            self.history_open = false;
            return true;
        }
        if inside(history_button_rect(w, k), x, y) {
            self.toggle_history();
            return true;
        }
        if self.timetravel_open {
            let shown = self.notes.timeline.len();
            for i in 0..shown {
                if inside(timetravel_item_rect(w, k, i), x, y) {
                    self.timetravel_selected = i;
                    self.restore_note_revision();
                    return true;
                }
            }
            if inside(timetravel_panel_rect(w, k, shown), x, y) {
                return true;
            }
            if inside(timetravel_button_rect(w, k), x, y) {
                self.toggle_timetravel();
                return true;
            }
            self.timetravel_open = false;
            return true;
        }
        if inside(timetravel_button_rect(w, k), x, y) {
            self.toggle_timetravel();
            return true;
        }
        if self.search_open {
            let shown = self.search_results().len();
            for i in 0..shown {
                if inside(search_item_rect(w, k, i), x, y) {
                    self.search_selected = i;
                    self.open_search_selected();
                    return true;
                }
            }
            if inside(search_panel_rect(w, k, shown), x, y) {
                return true;
            }
            if inside(search_button_rect(w, k), x, y) {
                self.toggle_search();
                return true;
            }
            if inside(palette_button_rect(w, k), x, y) {
                self.toggle_palette();
                return true;
            }
            self.search_open = false;
            return true;
        }
        if inside(search_button_rect(w, k), x, y) {
            self.toggle_search();
            return true;
        }
        if self.palette_open {
            let pw = 420 * k;
            let px0 = (w - pw) / 2;
            let py0 = 90 * k;
            let matches = self.palette_matches();
            let ph = (86 + matches.len() as i32 * 34) * k;
            for (i, _) in matches.iter().enumerate() {
                let ry = py0 + (58 + i as i32 * 34) * k;
                let item = Rect::new(px0 + 10 * k, ry, pw - 20 * k, 30 * k);
                if inside(item, x, y) {
                    self.palette_index = i;
                    self.run_palette_selected();
                    return true;
                }
            }
            if inside(Rect::new(px0, py0, pw, ph), x, y) {
                return true;
            }
            if inside(palette_button_rect(w, k), x, y) {
                self.toggle_palette();
                return true;
            }
            self.palette_open = false;
            return true;
        }
        if inside(palette_button_rect(w, k), x, y) {
            self.toggle_palette();
            return true;
        }
        if inside(layout_button_rect(w, k), x, y) {
            self.toggle_tiling();
            return true;
        }
        for i in 0..self.workspaces.len() {
            if inside(workspace_button_rect(i, k), x, y) {
                return self.switch_workspace(i);
            }
        }
        if inside(new_workspace_button_rect(self.workspaces.len(), k), x, y) {
            self.new_workspace();
            return true;
        }
        for (i, app) in AppId::ALL.into_iter().enumerate() {
            if inside(dock_button_rect(i, w, h, k), x, y) {
                self.open_app(app);
                return true;
            }
        }
        // The icon column lies under the windows, which start to its right.
        for (i, app) in COLUMN.into_iter().enumerate() {
            if inside(column_rect(i, k), x, y) {
                self.open_app(app);
                return true;
            }
        }
        let visible: Vec<(u32, Rect)> = {
            let ws = self.workspace();
            let vis: Vec<&Window> = ws.windows.iter().filter(|w| !w.minimized).collect();
            vis.iter()
                .enumerate()
                .map(|(idx, win)| {
                    (
                        win.id,
                        window_rect(win, idx, vis.len(), desktop_area(w, h, k), k, ws.layout),
                    )
                })
                .collect()
        };
        for (id, r) in visible.into_iter().rev() {
            if !inside(r, x, y) {
                continue;
            }
            if y < r.y + TITLE_H * k {
                for slot in 0..3 {
                    if inside(window_control_rect(r, slot, k), x, y) {
                        match slot {
                            0 => self.toggle_minimize_window(id),
                            1 => self.toggle_maximize_window(id),
                            _ => self.close_window(id),
                        }
                        return true;
                    }
                }
            }
            if let Some(app) = self
                .workspace()
                .windows
                .iter()
                .find(|w| w.id == id)
                .map(|w| w.app)
                && app == AppId::Browser
                && self.browser_pointer(id, r, x, y, k)
            {
                return true;
            }
            let settings = self
                .workspace()
                .windows
                .iter()
                .any(|w| w.id == id && w.app == AppId::Settings);
            let content = window_content(r, k);
            let row = (0..SETTINGS_ROWS.len()).find(|&i| {
                let row = settings_row_rect(content, i, k);
                settings
                    && inside(content, x, y.min(content.y + content.h - 1))
                    && inside(row, x, y)
            });
            if let Some(row) = row {
                self.workspace_mut().active = Some(id);
                self.settings_index = row;
                let before = self.undo_snapshot();
                self.change_setting(row);
                self.undo_stack.record(&before);
                return true;
            }
            let still_open = self
                .workspace()
                .windows
                .iter()
                .any(|w| w.id == id && !w.minimized);
            if still_open {
                self.workspace_mut().active = Some(id);
                self.bring_to_front(id);
                return true;
            }
        }
        false
    }

    /// Canonical accessibility report for the current desktop state.
    pub fn a11y(&self) -> Vec<String> {
        let mut out = Vec::new();
        let ws = self.workspace();
        let active = ws
            .active
            .and_then(|id| ws.windows.iter().find(|w| w.id == id))
            .map(|w| w.app.slug())
            .unwrap_or("-");
        out.push(format!(
            "desktop theme={} workspace={} of={} layout={} active={} palette={} notifications={}",
            self.theme.as_str(),
            ws.name,
            self.workspaces.len(),
            ws.layout.as_str(),
            active,
            self.palette_open,
            self.notifications.len()
        ));
        out.push(format!(
            "panel brand=\"ZELQA\" workspace=\"{}\" clock=\"{}\"",
            ws.name,
            self.wall_time
                .as_ref()
                .map_or("", |(time, _)| time.as_str())
        ));
        for w in &ws.windows {
            out.push(format!(
                "window id={} app={} title=\"{}\" focused={} minimized={} maximized={}",
                w.id,
                w.app.slug(),
                w.app.title(),
                ws.active == Some(w.id),
                w.minimized,
                w.maximized
            ));
        }
        if self.palette_open {
            let matches = self.palette_matches();
            out.push(format!(
                "palette query=\"{}\" selected={} matches={}",
                self.palette_query,
                self.palette_index,
                matches.len()
            ));
            for (i, a) in matches.iter().enumerate() {
                out.push(format!(
                    "palette-item index={i} app={} title=\"{}\"",
                    a.slug(),
                    a.title()
                ));
            }
        }
        if self.search_open {
            let mut results = Vec::new();
            let total = self
                .search_index
                .query(&self.search_query, SEARCH_MAX, &mut results);
            out.push(format!(
                "search query=\"{}\" selected={} matches={} shown={}",
                self.search_query,
                self.search_selected,
                total,
                results.len()
            ));
            for (i, hit) in results.iter().enumerate() {
                out.push(format!(
                    "search-item index={i} path=\"{}\" rank={}",
                    hit.path,
                    rank_name(hit.rank)
                ));
            }
        }
        if self.backup_open {
            let saved = self.backup_manifest_text.is_some();
            out.push(format!(
                "backup open=true saved={saved} files={} status=\"{}\"",
                self.backup_rows(),
                self.backup_status
            ));
            if let Some(text) = &self.backup_manifest_text
                && let Ok(manifest) = BackupManifest::from_text(text)
            {
                for (i, file) in manifest.files.iter().enumerate() {
                    let include = !self.backup_skip.get(i).copied().unwrap_or(false);
                    out.push(format!(
                        "backup-file index={i} path=\"{}\" size={} checksum={:016x} include={include}",
                        file.path, file.size, file.checksum
                    ));
                }
            }
            out.push(String::from("backup-button action=backup enabled=true"));
            out.push(format!("backup-button action=verify enabled={saved}"));
            out.push(format!("backup-button action=restore enabled={saved}"));
        }
        if self.access_open {
            let lines = self.access_report.lines();
            out.push(format!(
                "access open=true apps={} selected={}",
                lines.len(),
                self.access_selected
            ));
            for (i, line) in lines.iter().enumerate() {
                out.push(format!("access-app index={i} {line}"));
            }
        }
        if self.session_open {
            let session = self.to_session();
            let active = session
                .active_app
                .and_then(|i| AppId::ALL.get(usize::from(i)))
                .map(|a| a.slug())
                .unwrap_or("-");
            let saved = self.saved_session.is_some();
            out.push(format!(
                "session open=true saved={saved} workspaces={} current={} apps={} active={active} clipboard={} undo={}",
                session.workspace_count,
                session.current_workspace,
                session.open_apps.len(),
                session.clipboard.len(),
                session.undo_depth
            ));
            out.push(String::from("session-button action=save enabled=true"));
            out.push(format!("session-button action=restore enabled={saved}"));
        }
        if self.clipboard_open {
            let pinned = self
                .clipboard
                .entries()
                .iter()
                .filter(|entry| entry.pinned)
                .count();
            out.push(format!(
                "clipboard open=true selected={} entries={} pinned={}",
                self.clipboard_selected,
                self.clipboard.len(),
                pinned
            ));
            for (i, entry) in self.clipboard.entries().iter().enumerate() {
                out.push(format!(
                    "clipboard-entry index={i} pinned={} text=\"{}\"",
                    entry.pinned,
                    entry.text.replace('\n', "\\n")
                ));
            }
            let can_clear = self.clipboard.entries().iter().any(|entry| !entry.pinned);
            out.push(format!(
                "clipboard-button action=paste enabled={}",
                !self.clipboard.is_empty()
            ));
            out.push(format!(
                "clipboard-button action=copy enabled={}",
                self.copy_source_text().is_some()
            ));
            out.push(format!("clipboard-button action=clear enabled={can_clear}"));
        }
        if self.history_open {
            out.push(format!(
                "history open=true undo={} redo={} focus={} last=\"{}\"",
                self.undo_stack.undo_depth(),
                self.undo_stack.redo_depth(),
                if self.history_focus == 0 {
                    "undo"
                } else {
                    "redo"
                },
                self.history_last_action
            ));
            out.push(format!(
                "history-button action=undo enabled={}",
                self.undo_stack.can_undo()
            ));
            out.push(format!(
                "history-button action=redo enabled={}",
                self.undo_stack.can_redo()
            ));
        }
        if self.timetravel_open {
            let revisions = self.notes.timeline.revisions();
            out.push(format!(
                "timetravel file=\"{}\" selected={} revisions={} current_size={} current_checksum={:016x}",
                NOTES_PATH,
                self.timetravel_selected,
                revisions.len(),
                self.notes.current().len(),
                zelqa_experience::checksum(self.notes.current().as_bytes())
            ));
            for (i, revision) in revisions.iter().enumerate() {
                out.push(format!(
                    "timetravel-revision index={i} time={} size={} checksum={:016x} label=\"{}\"",
                    revision.timestamp, revision.size, revision.checksum, revision.label
                ));
            }
        }
        for n in &self.notifications {
            out.push(format!(
                "notification title=\"{}\" body=\"{}\"",
                n.title, n.body
            ));
        }
        match active {
            "files" => out.push(format!(
                "app app=files selected={} count={} name=\"{}\" kind=\"{}\"",
                self.files_selected,
                FILES.len(),
                FILES[self.files_selected].name,
                FILES[self.files_selected].kind
            )),
            "terminal" => {
                let last = self.term_lines.last().map(String::as_str).unwrap_or("");
                out.push(format!(
                    "app app=terminal lines={} input=\"{}\" last=\"{}\"",
                    self.term_lines.len(),
                    self.term_input,
                    last
                ));
            }
            "editor" => out.push(format!(
                "app app=editor chars={} text=\"{}\"",
                self.editor_text.chars().count(),
                self.editor_text.replace('\n', "\\n")
            )),
            "images" => out.push(format!(
                "app app=images index={} of={} name=\"{}\"",
                self.image_index,
                IMAGE_NAMES.len(),
                IMAGE_NAMES[self.image_index]
            )),
            "monitor" => {
                let (cpu, ram, total) = match self.system_stats {
                    Some(s) => (
                        format!("{}%", s.cpu_pct),
                        format!("{}MB", s.ram_mb),
                        format!("{}MB", s.ram_total_mb),
                    ),
                    None => (String::from("-"), String::from("-"), String::from("-")),
                };
                out.push(format!(
                    "app app=monitor samples={} paused={} cpu={} ram={} total={} windows={} notifications={} input={}",
                    self.monitor_samples,
                    self.monitor_paused,
                    cpu,
                    ram,
                    total,
                    ws.windows.len(),
                    self.notifications.len(),
                    self.input_events
                ));
            }
            "calculator" => out.push(format!(
                "app app=calculator expr=\"{}\" result={}",
                self.calc_expr, self.calc_result
            )),
            "settings" => out.push(format!(
                "app app=settings index={} row=\"{}\" theme={} animations={} notifications={} wallpaper={}",
                self.settings_index,
                SETTINGS_ROWS[self.settings_index],
                self.theme.as_str(),
                self.animations,
                self.notifications_enabled,
                look::WALLPAPERS[self.wallpaper].0
            )),
            "browser" => {
                let palette = self.theme.appearance().palette();
                let layout = self.browser_layout(760, palette);
                let interactive = &layout.interactive;
                let links = interactive
                    .iter()
                    .filter(|i| matches!(i.action, zelqa_browser::layout::Action::Link { .. }))
                    .count();
                let controls = interactive.len() - links;
                out.push(format!(
                    "app app=browser page=\"{}\" url=\"zelqa://{}\" title=\"{}\" links={} controls={} focus=\"{}\" status=\"{}\"",
                    self.browser.page,
                    self.browser.page,
                    self.browser.page().title,
                    links,
                    controls,
                    self.browser.form.focus.as_deref().unwrap_or("-"),
                    self.browser.status
                ));
                for (index, item) in interactive.iter().enumerate() {
                    match &item.action {
                        zelqa_browser::layout::Action::Link { href } => out.push(format!(
                            "browser-item index={index} kind=link href=\"{href}\""
                        )),
                        zelqa_browser::layout::Action::TextInput { id } => out.push(format!(
                            "browser-item index={index} kind=text id=\"{id}\" value=\"{}\"",
                            self.browser.form.value(id)
                        )),
                        zelqa_browser::layout::Action::Checkbox { id } => out.push(format!(
                            "browser-item index={index} kind=checkbox id=\"{id}\" checked={}",
                            self.browser.form.checked(id)
                        )),
                        zelqa_browser::layout::Action::Button { id } => out.push(format!(
                            "browser-item index={index} kind=button id=\"{id}\""
                        )),
                    }
                }
                for (id, text) in self.browser.form.text_overrides() {
                    out.push(format!("browser-text id=\"{id}\" text=\"{text}\""));
                }
            }
            _ => out.push(String::from("app app=none")),
        }
        out
    }

    /// Deterministic FNV-1a checksum of a rendered 512x384 frame.
    pub fn frame_digest(&self) -> u32 {
        const W: u32 = 512;
        const H: u32 = 384;
        let mut buf = vec![0u32; (W * H) as usize];
        if let Some(mut c) = Canvas::new(&mut buf, W, H) {
            self.render(&mut c);
        }
        let mut hash = 0x811c_9dc5u32;
        for &pixel in &buf {
            hash ^= pixel;
            hash = hash.wrapping_mul(0x0100_0193);
        }
        hash
    }

    /// Draws the desktop into `c`.
    pub fn render(&self, c: &mut Canvas<'_>) {
        look::wallpaper(c, self.wallpaper);
        self.render_over(c);
    }

    /// The icon column and the big clock, under the windows.
    fn draw_backdrop(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        for (i, app) in COLUMN.into_iter().enumerate() {
            let r = column_rect(i, k);
            look::slot(c, p, r, 11 * k, false, k);
            let glyph = Rect::new(r.x + 6 * k, r.y + 6 * k, r.w - 12 * k, r.h - 12 * k);
            look::icon(c, app, glyph);
            let st = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
            let tw = text_w(app.title(), st);
            let x = r.x + (r.w - tw) / 2;
            draw_text(
                c,
                app.title(),
                x + k,
                r.y + r.h + 18 * k,
                st,
                p.background_bottom,
            );
            draw_text(c, app.title(), x, r.y + r.h + 17 * k, st, p.text);
        }
        if let Some((time, date)) = &self.wall_time {
            let right = c.width() - 36 * k;
            let big = style(84, ts::WEIGHT_THIN, k);
            let top = panel_h(k) + 26 * k;
            draw_text(
                c,
                time,
                right - text_w(time, big),
                top + 70 * k,
                big,
                p.text,
            );
            let small = style(ts::BODY, ts::WEIGHT_REGULAR, k);
            draw_text(
                c,
                date,
                right - text_w(date, small),
                top + 100 * k,
                small,
                p.text,
            );
        }
    }

    /// Everything above the wallpaper, so a caller can keep the wallpaper and
    /// repaint only this.
    pub fn render_over(&self, c: &mut Canvas<'_>) {
        let (w, h) = (c.width(), c.height());
        let k = scale_for(w as u32, h as u32) as i32;
        let p = self.theme.appearance().palette();
        let panel_h = panel_h(k);
        self.draw_backdrop(c, k, p);
        // Top panel: glass with the chrome line under it.
        look::glass(c, p, Rect::new(0, 0, w, panel_h), 0, k);
        look::chrome_line(c, p, panel_h - k, k);
        zelqa_gfx::logo::draw(c, 10 * k, 9 * k, 22 * k, p.text);
        draw_text(
            c,
            "ZELQA",
            38 * k,
            (panel_h + 14 * k) / 2,
            style(ts::BODY, ts::WEIGHT_BOLD, k),
            p.text,
        );
        let mut x = 110 * k;
        for i in 0..self.workspaces.len() {
            let label = format!("{}", i + 1);
            let active = i == self.current;
            let bw = 38 * k;
            if active {
                c.fill_round_rect(
                    Rect::new(x, 8 * k, bw, panel_h - 16 * k),
                    radius::SMALL as i32 * k,
                    p.accent,
                    180,
                );
            }
            draw_text(
                c,
                &label,
                x + 10 * k,
                (panel_h + 12 * k) / 2,
                style(ts::CAPTION, ts::WEIGHT_BOLD, k),
                if active { p.on_accent } else { p.text_muted },
            );
            x += bw + 6 * k;
        }
        let plus = new_workspace_button_rect(self.workspaces.len(), k);
        c.fill_round_rect(plus, radius::SMALL as i32 * k, p.surface, 255);
        let plus_w = text_w("+", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "+",
            plus.x + (plus.w - plus_w) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            p.text_muted,
        );
        let bak_btn = backup_button_rect(w, k);
        c.fill_round_rect(
            bak_btn,
            radius::SMALL as i32 * k,
            if self.backup_open {
                p.accent
            } else {
                p.surface
            },
            if self.backup_open { 200 } else { 0 },
        );
        let bakw = text_w("Backup", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Backup",
            bak_btn.x + (bak_btn.w - bakw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.backup_open {
                p.on_accent
            } else {
                p.text
            },
        );
        let acc_btn = access_button_rect(w, k);
        c.fill_round_rect(
            acc_btn,
            radius::SMALL as i32 * k,
            if self.access_open {
                p.accent
            } else {
                p.surface
            },
            if self.access_open { 200 } else { 0 },
        );
        let accw = text_w("Tilgang", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Tilgang",
            acc_btn.x + (acc_btn.w - accw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.access_open {
                p.on_accent
            } else {
                p.text
            },
        );
        let sess_btn = session_button_rect(w, k);
        c.fill_round_rect(
            sess_btn,
            radius::SMALL as i32 * k,
            if self.session_open {
                p.accent
            } else {
                p.surface
            },
            if self.session_open { 200 } else { 0 },
        );
        let sessw = text_w("Økt", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Økt",
            sess_btn.x + (sess_btn.w - sessw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.session_open {
                p.on_accent
            } else {
                p.text
            },
        );
        let clip_btn = clipboard_button_rect(w, k);
        c.fill_round_rect(
            clip_btn,
            radius::SMALL as i32 * k,
            if self.clipboard_open {
                p.accent
            } else {
                p.surface
            },
            if self.clipboard_open { 200 } else { 0 },
        );
        let clipw = text_w("Klipp", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Klipp",
            clip_btn.x + (clip_btn.w - clipw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.clipboard_open {
                p.on_accent
            } else {
                p.text
            },
        );
        let hist_btn = history_button_rect(w, k);
        c.fill_round_rect(
            hist_btn,
            radius::SMALL as i32 * k,
            if self.history_open {
                p.accent
            } else {
                p.surface
            },
            if self.history_open { 200 } else { 0 },
        );
        let histw = text_w("Angre", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Angre",
            hist_btn.x + (hist_btn.w - histw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.history_open {
                p.on_accent
            } else {
                p.text
            },
        );
        let tid_btn = timetravel_button_rect(w, k);
        c.fill_round_rect(
            tid_btn,
            radius::SMALL as i32 * k,
            if self.timetravel_open {
                p.accent
            } else {
                p.surface
            },
            if self.timetravel_open { 200 } else { 0 },
        );
        let tidw = text_w("Tid", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Tid",
            tid_btn.x + (tid_btn.w - tidw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.timetravel_open {
                p.on_accent
            } else {
                p.text
            },
        );
        let search_btn = search_button_rect(w, k);
        c.fill_round_rect(
            search_btn,
            radius::SMALL as i32 * k,
            if self.search_open {
                p.accent
            } else {
                p.surface
            },
            if self.search_open { 200 } else { 0 },
        );
        let sw = text_w("Søk", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Søk",
            search_btn.x + (search_btn.w - sw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.search_open {
                p.on_accent
            } else {
                p.text
            },
        );
        let layout_btn = layout_button_rect(w, k);
        let tiling = matches!(self.workspace().layout, LayoutMode::Tiling);
        c.fill_round_rect(
            layout_btn,
            radius::SMALL as i32 * k,
            p.accent,
            if tiling { 200 } else { 0 },
        );
        let lw = text_w("Flis", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Flis",
            layout_btn.x + (layout_btn.w - lw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if tiling { p.on_accent } else { p.text },
        );
        let palette_btn = palette_button_rect(w, k);
        c.fill_round_rect(
            palette_btn,
            radius::SMALL as i32 * k,
            if self.palette_open {
                p.accent
            } else {
                p.surface
            },
            if self.palette_open { 200 } else { 0 },
        );
        let plw = text_w("Palett", style(ts::CAPTION, ts::WEIGHT_BOLD, k));
        draw_text(
            c,
            "Palett",
            palette_btn.x + (palette_btn.w - plw) / 2,
            (panel_h + 12 * k) / 2,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if self.palette_open {
                p.on_accent
            } else {
                p.text
            },
        );
        if let Some((time, date)) = &self.wall_time {
            // The date is under the big clock; the bar has room for the time.
            let _ = date;
            let st = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
            let tw = text_w(time, st);
            draw_text(c, time, (w - tw) / 2, (panel_h + 12 * k) / 2, st, p.text);
        }
        // Desktop area and dock.
        let area = desktop_area(w, h, k);
        let ws = self.workspace();
        let visible: Vec<&Window> = ws.windows.iter().filter(|w| !w.minimized).collect();
        for (idx, win) in visible.iter().enumerate() {
            let rect = window_rect(win, idx, visible.len(), area, k, ws.layout);
            self.draw_window(c, win, rect, ws.active == Some(win.id), k, p);
        }
        // Dock: a glass shelf of chrome buttons.
        let shelf = dock_rect(w, h, k);
        look::shadow(c, p, shelf, 18 * k, (12 * k, 24 * k), 150);
        look::glass(c, p, shelf, 18 * k, k);
        let active_app = ws
            .active
            .and_then(|id| ws.windows.iter().find(|w| w.id == id))
            .map(|w| w.app);
        for (i, app) in AppId::ALL.into_iter().enumerate() {
            let r = dock_button_rect(i, w, h, k);
            let focused = active_app == Some(app);
            look::slot(c, p, r, 11 * k, focused, k);
            let glyph = Rect::new(r.x + 6 * k, r.y + 6 * k, r.w - 12 * k, r.h - 12 * k);
            look::icon(c, app, glyph);
            if ws.windows.iter().any(|w| w.app == app) {
                let lamp = Rect::new(r.x + r.w / 2 - 7 * k, r.y + r.h + 3 * k, 14 * k, 3 * k);
                c.fill_round_rect(lamp, 2 * k, p.accent_strong, 255);
            }
        }
        // Notification cards, bottom right over the dock: the newest lowest, and clear of
        // the windows' titles and buttons.
        for (i, n) in self.notifications.iter().rev().take(3).enumerate() {
            let card = notification_rect(i, w, h, k);
            look::shadow(c, p, card, radius::LARGE as i32 * k, (6 * k, 14 * k), 110);
            look::glass(c, p, card, radius::LARGE as i32 * k, k);
            let bar = Rect::new(card.x + 10 * k, card.y + 12 * k, 3 * k, card.h - 24 * k);
            c.fill_round_rect(bar, k, p.accent, 255);
            let x = card.x + 22 * k;
            let bold = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
            draw_text(c, &n.title, x, card.y + 21 * k, bold, p.text);
            let regular = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
            draw_text(c, &n.body, x, card.y + 39 * k, regular, p.text);
        }
        // Command palette overlay.
        if self.palette_open {
            let pw = 420 * k;
            let px0 = (w - pw) / 2;
            let py0 = 90 * k;
            let matches = self.palette_matches();
            let ph = (86 + matches.len() as i32 * 34) * k;
            c.fill_round_rect(
                Rect::new(px0, py0, pw, ph),
                radius::LARGE as i32 * k,
                p.surface_raised,
                250,
            );
            c.fill_round_rect(
                Rect::new(px0 + 12 * k, py0 + 12 * k, pw - 24 * k, 34 * k),
                radius::SMALL as i32 * k,
                p.surface,
                255,
            );
            let q = if self.palette_query.is_empty() {
                "Skriv for å søke…"
            } else {
                self.palette_query.as_str()
            };
            draw_text(
                c,
                q,
                px0 + 22 * k,
                py0 + 35 * k,
                style(ts::BODY, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            for (i, a) in matches.iter().enumerate() {
                let ry = py0 + (58 + i as i32 * 34) * k;
                if i == self.palette_index.min(matches.len().saturating_sub(1)) {
                    c.fill_round_rect(
                        Rect::new(px0 + 10 * k, ry, pw - 20 * k, 30 * k),
                        radius::SMALL as i32 * k,
                        p.accent,
                        64,
                    );
                }
                draw_text(
                    c,
                    a.title(),
                    px0 + 24 * k,
                    ry + 21 * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text,
                );
            }
        }
        // System search overlay.
        if self.search_open {
            let mut results = Vec::new();
            let _ = self
                .search_index
                .query(&self.search_query, SEARCH_MAX, &mut results);
            let pw = 440 * k;
            let px0 = (w - pw) / 2;
            let py0 = 90 * k;
            let ph = (86 + results.len().max(1) as i32 * 34) * k;
            c.fill_round_rect(
                Rect::new(px0, py0, pw, ph),
                radius::LARGE as i32 * k,
                p.surface_raised,
                250,
            );
            c.fill_round_rect(
                Rect::new(px0 + 12 * k, py0 + 12 * k, pw - 24 * k, 34 * k),
                radius::SMALL as i32 * k,
                p.surface,
                255,
            );
            let q = if self.search_query.is_empty() {
                "Søk etter filer…"
            } else {
                self.search_query.as_str()
            };
            draw_text(
                c,
                q,
                px0 + 22 * k,
                py0 + 35 * k,
                style(ts::BODY, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            if results.is_empty() {
                draw_text(
                    c,
                    "Ingen treff",
                    px0 + 24 * k,
                    py0 + (58 + 21) * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text_muted,
                );
            }
            for (i, hit) in results.iter().enumerate() {
                let ry = py0 + (58 + i as i32 * 34) * k;
                if i == self.search_selected.min(results.len() - 1) {
                    c.fill_round_rect(
                        Rect::new(px0 + 10 * k, ry, pw - 20 * k, 30 * k),
                        radius::SMALL as i32 * k,
                        p.accent,
                        64,
                    );
                }
                draw_text(
                    c,
                    hit.path,
                    px0 + 24 * k,
                    ry + 21 * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text,
                );
                let tag = rank_label_ui(hit.rank);
                let tw = text_w(tag, style(ts::CAPTION, ts::WEIGHT_REGULAR, k));
                draw_text(
                    c,
                    tag,
                    px0 + pw - 24 * k - tw,
                    ry + 21 * k,
                    style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                    p.text_muted,
                );
            }
        }
        // Built-in backup overlay.
        if self.backup_open {
            let rows = self.backup_rows();
            let panel = backup_panel_rect(w, k, rows);
            c.fill_round_rect(panel, radius::LARGE as i32 * k, p.surface_raised, 250);
            draw_text(
                c,
                "Sikkerhetskopi",
                panel.x + 16 * k,
                panel.y + 28 * k,
                style(ts::BODY, ts::WEIGHT_BOLD, k),
                p.text,
            );
            draw_text(
                c,
                &format!("Status: {}", self.backup_status),
                panel.x + 160 * k,
                panel.y + 28 * k,
                style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            if rows == 0 {
                draw_text(
                    c,
                    "Ingen backup ennå",
                    panel.x + 24 * k,
                    panel.y + 58 * k + 18 * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text_muted,
                );
            }
            if let Some(text) = &self.backup_manifest_text
                && let Ok(manifest) = BackupManifest::from_text(text)
            {
                for (i, file) in manifest.files.iter().enumerate() {
                    let r = backup_file_rect(w, k, i);
                    if i == self.backup_selected.min(rows - 1) {
                        c.fill_round_rect(r, radius::SMALL as i32 * k, p.accent, 64);
                    }
                    let mark = if self.backup_skip.get(i).copied().unwrap_or(false) {
                        " (hoppet over)"
                    } else {
                        ""
                    };
                    let line = format!(
                        "{}{mark} · {} B · {:08x}",
                        file.path,
                        file.size,
                        (file.checksum & 0xffff_ffff) as u32
                    );
                    draw_text(
                        c,
                        &line,
                        r.x + 14 * k,
                        r.y + 20 * k,
                        style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                        p.text,
                    );
                }
            }
            let labels = ["Lag backup", "Verifiser", "Gjenopprett"];
            for (slot, label) in labels.iter().enumerate() {
                let r = backup_action_rect(w, k, rows, slot);
                let enabled = slot == 0 || self.backup_manifest_text.is_some();
                let focused = self.backup_focus == slot;
                c.fill_round_rect(
                    r,
                    radius::SMALL as i32 * k,
                    if enabled && focused {
                        p.accent
                    } else {
                        p.surface
                    },
                    255,
                );
                let lw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k));
                draw_text(
                    c,
                    label,
                    r.x + (r.w - lw) / 2,
                    r.y + (r.h + 10 * k) / 2,
                    style(ts::CAPTION, ts::WEIGHT_BOLD, k),
                    if !enabled {
                        p.text_muted
                    } else if focused {
                        p.on_accent
                    } else {
                        p.text
                    },
                );
            }
        }
        // App access overview.
        if self.access_open {
            let rows = self.access_report.apps().len();
            let panel = access_panel_rect(w, k, rows);
            c.fill_round_rect(panel, radius::LARGE as i32 * k, p.surface_raised, 250);
            draw_text(
                c,
                "Tilgang",
                panel.x + 16 * k,
                panel.y + 28 * k,
                style(ts::BODY, ts::WEIGHT_BOLD, k),
                p.text,
            );
            draw_text(
                c,
                "Deklarert · innvilget · avslått",
                panel.x + 84 * k,
                panel.y + 28 * k,
                style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            for (i, access) in self.access_report.apps().iter().enumerate() {
                let r = access_item_rect(w, k, i);
                if i == self.access_selected.min(rows - 1) {
                    c.fill_round_rect(r, radius::SMALL as i32 * k, p.accent, 64);
                }
                let denied = self.access_report.denied(i).len();
                let line = format!(
                    "{} — {} innvilget · {} avslått",
                    access.app,
                    access.granted.len(),
                    denied
                );
                draw_text(
                    c,
                    &line,
                    r.x + 14 * k,
                    r.y + 20 * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text,
                );
            }
        }
        // Saved session overlay.
        if self.session_open {
            let panel = session_panel_rect(w, k);
            c.fill_round_rect(panel, radius::LARGE as i32 * k, p.surface_raised, 250);
            draw_text(
                c,
                "Økt",
                panel.x + 16 * k,
                panel.y + 28 * k,
                style(ts::BODY, ts::WEIGHT_BOLD, k),
                p.text,
            );
            draw_text(
                c,
                if self.saved_session.is_some() {
                    "Økt lagret"
                } else {
                    "Ingen lagret økt"
                },
                panel.x + 60 * k,
                panel.y + 28 * k,
                style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            let labels = ["Lagre økt", "Gjenopprett"];
            for (slot, label) in labels.iter().enumerate() {
                let r = session_action_rect(w, k, slot);
                let enabled = slot == 0 || self.saved_session.is_some();
                let focused = self.session_focus == slot;
                c.fill_round_rect(
                    r,
                    radius::SMALL as i32 * k,
                    if enabled && focused {
                        p.accent
                    } else {
                        p.surface
                    },
                    255,
                );
                let lw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k));
                draw_text(
                    c,
                    label,
                    r.x + (r.w - lw) / 2,
                    r.y + (r.h + 10 * k) / 2,
                    style(ts::CAPTION, ts::WEIGHT_BOLD, k),
                    if !enabled {
                        p.text_muted
                    } else if focused {
                        p.on_accent
                    } else {
                        p.text
                    },
                );
            }
        }
        // Clipboard history overlay.
        if self.clipboard_open {
            let rows = self.clipboard.len();
            let panel = clipboard_panel_rect(w, k, rows);
            c.fill_round_rect(panel, radius::LARGE as i32 * k, p.surface_raised, 250);
            draw_text(
                c,
                "Utklipp",
                panel.x + 16 * k,
                panel.y + 28 * k,
                style(ts::BODY, ts::WEIGHT_BOLD, k),
                p.text,
            );
            draw_text(
                c,
                "Mellomrom: pin · Enter: lim inn",
                panel.x + 110 * k,
                panel.y + 28 * k,
                style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            if rows == 0 {
                draw_text(
                    c,
                    "Tom utklippshistorikk",
                    panel.x + 24 * k,
                    panel.y + 58 * k + 21 * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text_muted,
                );
            }
            for (i, entry) in self.clipboard.entries().iter().enumerate() {
                let r = clipboard_entry_rect(w, k, i);
                if i == self.clipboard_selected.min(rows - 1) {
                    c.fill_round_rect(r, radius::SMALL as i32 * k, p.accent, 64);
                }
                let preview: String = entry.text.replace('\n', " ").chars().take(40).collect();
                let text = if entry.pinned {
                    format!("* {preview}")
                } else {
                    preview
                };
                draw_text(
                    c,
                    &text,
                    r.x + 14 * k,
                    r.y + 20 * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text,
                );
            }
            let labels = ["Lim inn", "Kopier", "Tøm"];
            for (slot, label) in labels.iter().enumerate() {
                let r = clipboard_action_rect(w, k, rows, slot);
                let enabled = match slot {
                    0 => !self.clipboard.is_empty(),
                    1 => self.copy_source_text().is_some(),
                    _ => self.clipboard.entries().iter().any(|entry| !entry.pinned),
                };
                c.fill_round_rect(
                    r,
                    radius::SMALL as i32 * k,
                    if enabled { p.accent } else { p.surface },
                    220,
                );
                let lw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k));
                draw_text(
                    c,
                    label,
                    r.x + (r.w - lw) / 2,
                    r.y + (r.h + 10 * k) / 2,
                    style(ts::CAPTION, ts::WEIGHT_BOLD, k),
                    if enabled { p.on_accent } else { p.text_muted },
                );
            }
        }
        // Shared undo/redo history overlay.
        if self.history_open {
            let panel = history_panel_rect(w, k);
            c.fill_round_rect(panel, radius::LARGE as i32 * k, p.surface_raised, 250);
            draw_text(
                c,
                "Historikk",
                panel.x + 16 * k,
                panel.y + 28 * k,
                style(ts::BODY, ts::WEIGHT_BOLD, k),
                p.text,
            );
            let last = if self.history_last_action.is_empty() {
                "-"
            } else {
                self.history_last_action.as_str()
            };
            draw_text(
                c,
                &format!(
                    "Angre {} · Gjør om {} · Siste: {last}",
                    self.undo_stack.undo_depth(),
                    self.undo_stack.redo_depth()
                ),
                panel.x + 16 * k,
                panel.y + 54 * k,
                style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            for slot in 0..2 {
                let r = history_action_rect(w, k, slot);
                let enabled = if slot == 0 {
                    self.undo_stack.can_undo()
                } else {
                    self.undo_stack.can_redo()
                };
                let focused = self.history_focus == slot;
                let bg = if !enabled {
                    p.surface
                } else if focused {
                    p.accent
                } else {
                    p.surface
                };
                c.fill_round_rect(r, radius::SMALL as i32 * k, bg, 255);
                let fg = if !enabled {
                    p.text_muted
                } else if focused {
                    p.on_accent
                } else {
                    p.text
                };
                let label = if slot == 0 { "Angre" } else { "Gjør om" };
                let lw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k));
                draw_text(
                    c,
                    label,
                    r.x + (r.w - lw) / 2,
                    r.y + (r.h + 10 * k) / 2,
                    style(ts::CAPTION, ts::WEIGHT_BOLD, k),
                    fg,
                );
            }
        }
        // Time-travel overlay for notater.txt.
        if self.timetravel_open {
            let revisions = self.notes.timeline.revisions();
            let pw = 520 * k;
            let px0 = (w - pw) / 2;
            let py0 = 90 * k;
            let ph = (86 + revisions.len().max(1) as i32 * 34) * k;
            c.fill_round_rect(
                Rect::new(px0, py0, pw, ph),
                radius::LARGE as i32 * k,
                p.surface_raised,
                250,
            );
            c.fill_round_rect(
                Rect::new(px0 + 12 * k, py0 + 12 * k, pw - 24 * k, 34 * k),
                radius::SMALL as i32 * k,
                p.surface,
                255,
            );
            draw_text(
                c,
                &format!("Tidsreise · {NOTES_PATH}"),
                px0 + 22 * k,
                py0 + 35 * k,
                style(ts::BODY, ts::WEIGHT_REGULAR, k),
                p.text_muted,
            );
            for (i, revision) in revisions.iter().enumerate() {
                let ry = py0 + (58 + i as i32 * 34) * k;
                if i == self.timetravel_selected.min(revisions.len() - 1) {
                    c.fill_round_rect(
                        Rect::new(px0 + 10 * k, ry, pw - 20 * k, 30 * k),
                        radius::SMALL as i32 * k,
                        p.accent,
                        64,
                    );
                }
                let text = format!(
                    "#{} {} · {} B · {:08x}",
                    i + 1,
                    revision.label,
                    revision.size,
                    (revision.checksum & 0xffff_ffff) as u32
                );
                draw_text(
                    c,
                    &text,
                    px0 + 24 * k,
                    ry + 21 * k,
                    style(ts::BODY, ts::WEIGHT_REGULAR, k),
                    p.text,
                );
                if i + 1 == revisions.len() {
                    let tag = "nå";
                    let tw = text_w(tag, style(ts::CAPTION, ts::WEIGHT_REGULAR, k));
                    draw_text(
                        c,
                        tag,
                        px0 + pw - 24 * k - tw,
                        ry + 21 * k,
                        style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
                        p.text_muted,
                    );
                }
            }
        }
    }

    fn draw_window(
        &self,
        c: &mut Canvas<'_>,
        win: &Window,
        r: Rect,
        focused: bool,
        k: i32,
        p: &Palette,
    ) {
        let round = 14 * k;
        let (drop, blur, alpha) = if focused {
            (26 * k, 34 * k, 190)
        } else {
            (16 * k, 24 * k, 130)
        };
        look::shadow(c, p, r, round, (drop, blur), alpha);
        look::glass(c, p, r, round, k);
        let bar_h = TITLE_H * k;
        c.fill_rect(Rect::new(r.x + k, r.y + bar_h, r.w - 2 * k, k), p.line);
        let title = win.app.title().to_uppercase();
        draw_text(
            c,
            &title,
            r.x + 16 * k,
            r.y + 26 * k,
            style(ts::CAPTION, ts::WEIGHT_BOLD, k),
            if focused { p.text } else { p.text_muted },
        );
        // Window controls: minimize, maximize, close.
        for slot in 0..3 {
            let b = window_control_rect(r, slot, k);
            // The rectangle takes the click; the button itself is smaller.
            let face = Rect::new(b.x + 4 * k, b.y + 4 * k, b.w - 8 * k, b.h - 8 * k);
            look::window_button(c, slot, face);
        }
        self.draw_app(c, win.app, window_content(r, k), k, p);
    }

    fn draw_app(&self, c: &mut Canvas<'_>, app: AppId, r: Rect, k: i32, p: &Palette) {
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        let caption = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        let bold = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        let line = line_h(ts::BODY, k);
        match app {
            AppId::Files => {
                let columns = files_columns(r, k);
                if let Some(side) = columns.sidebar {
                    c.fill_rect(Rect::new(r.x + side, r.y - 10 * k, k, r.h + 20 * k), p.line);
                    for (i, place) in PLACES.into_iter().enumerate() {
                        let y = r.y + (6 + i as i32 * 32) * k;
                        if i == 0 {
                            let chip = Rect::new(r.x - 4 * k, y - 4 * k, side - 4 * k, 28 * k);
                            c.fill_round_rect(chip, 8 * k, p.text, 28);
                        }
                        let glyph = Rect::new(r.x + 4 * k, y + 2 * k, 16 * k, 16 * k);
                        look::icon(c, look::Glyph::Folder, glyph);
                        draw_text(c, place, r.x + 28 * k, y + 15 * k, caption, p.text);
                    }
                }
                let (x, kind_x) = (columns.name - 30 * k, columns.kind);
                draw_text(c, "Filnavn", columns.name, r.y + 14 * k, bold, p.text_muted);
                draw_text(c, "Type", kind_x, r.y + 14 * k, bold, p.text_muted);
                for (i, f) in FILES.iter().enumerate() {
                    let ry = r.y + (24 + i as i32 * 30) * k;
                    if ry + 24 * k > r.y + r.h {
                        break;
                    }
                    if i == self.files_selected {
                        c.fill_round_rect(
                            Rect::new(x - 6 * k, ry, r.x + r.w - x + 10 * k, 26 * k),
                            radius::SMALL as i32 * k,
                            p.accent,
                            70,
                        );
                    }
                    let glyph = Rect::new(x, ry + 4 * k, 18 * k, 18 * k);
                    let symbol = match f.kind {
                        "mappe" => look::Glyph::Folder,
                        "bilde" => look::Glyph::FileImage,
                        _ => look::Glyph::FileText,
                    };
                    look::icon(c, symbol, glyph);
                    draw_text(c, f.name, columns.name, ry + 18 * k, body, p.text);
                    draw_text(c, f.kind, kind_x, ry + 18 * k, caption, p.text_muted);
                }
            }
            AppId::Terminal => {
                let rows = (r.h / line).max(1) as usize;
                let start = self.term_lines.len().saturating_sub(rows.saturating_sub(1));
                let mut y = r.y + 16 * k;
                for line_text in &self.term_lines[start..] {
                    draw_text(c, line_text, r.x, y, body, p.text);
                    y += line;
                }
                draw_text(
                    c,
                    &format!("zelqa> {}", self.term_input),
                    r.x,
                    y,
                    body,
                    p.accent,
                );
            }
            AppId::Editor => {
                let mut y = r.y + 18 * k;
                for raw in self.editor_text.split('\n') {
                    let shown: String = raw.chars().take(48).collect();
                    draw_text(c, &shown, r.x, y, body, p.text);
                    y += line;
                    if y > r.y + r.h - 4 * k {
                        break;
                    }
                }
                if self.editor_text.is_empty() {
                    draw_text(c, "Skriv noe…", r.x, r.y + 18 * k, body, p.text_muted);
                }
            }
            AppId::Images => {
                let img = Rect::new(r.x, r.y, r.w, (r.h - 28 * k).max(40 * k));
                c.fill_round_rect(img, radius::SMALL as i32 * k, p.surface, 255);
                if let Some(decoded) = decode_image(self.image_index) {
                    let iw = decoded.width() as i32;
                    let ih = decoded.height() as i32;
                    if iw > 0 && ih > 0 {
                        let scale = (img.w / iw).min(img.h / ih).max(1);
                        let ox = img.x + (img.w - iw * scale) / 2;
                        let oy = img.y + (img.h - ih * scale) / 2;
                        for y in 0..ih {
                            for x in 0..iw {
                                if let Some(px) = decoded.pixel(x as u32, y as u32) {
                                    c.fill_rect(
                                        Rect::new(ox + x * scale, oy + y * scale, scale, scale),
                                        Color::rgb(px.r, px.g, px.b),
                                    );
                                }
                            }
                        }
                    }
                }
                let cap = format!(
                    "{} · {} / {}",
                    IMAGE_NAMES[self.image_index],
                    self.image_index + 1,
                    IMAGE_NAMES.len()
                );
                let cw = text_w(&cap, bold);
                draw_text(
                    c,
                    &cap,
                    img.x + (img.w - cw) / 2,
                    img.y + img.h + 20 * k,
                    bold,
                    p.text,
                );
            }
            AppId::Monitor => {
                let (cpu_pct, ram_mb, ram_total) = match self.system_stats {
                    Some(s) => (
                        Some(s.cpu_pct as i32),
                        Some(s.ram_mb as i32),
                        Some(s.ram_total_mb as i32),
                    ),
                    None => (None, None, None),
                };
                let cpu_label = match cpu_pct {
                    Some(v) => format!("CPU {v} %"),
                    None => String::from("CPU —"),
                };
                draw_text(c, &cpu_label, r.x, r.y + 18 * k, bold, p.text);
                let bw = r.w;
                c.fill_round_rect(Rect::new(r.x, r.y + 26 * k, bw, 10 * k), 5 * k, p.line, 255);
                if let Some(v) = cpu_pct {
                    c.fill_round_rect(
                        Rect::new(r.x, r.y + 26 * k, bw * v.clamp(0, 100) / 100, 10 * k),
                        5 * k,
                        p.accent,
                        255,
                    );
                }
                let ram_label = match (ram_mb, ram_total) {
                    (Some(v), Some(t)) => format!("Minne {v} / {t} MB"),
                    _ => String::from("Minne —"),
                };
                draw_text(c, &ram_label, r.x, r.y + 60 * k, bold, p.text);
                c.fill_round_rect(Rect::new(r.x, r.y + 68 * k, bw, 10 * k), 5 * k, p.line, 255);
                if let (Some(v), Some(t)) = (ram_mb, ram_total) {
                    let fill = if t > 0 { bw * v.clamp(0, t) / t } else { 0 };
                    c.fill_round_rect(
                        Rect::new(r.x, r.y + 68 * k, fill, 10 * k),
                        5 * k,
                        p.accent,
                        255,
                    );
                }
                draw_text(
                    c,
                    &format!(
                        "Vinduer {} · Varsler {} · Inndata {}",
                        self.workspace().windows.len(),
                        self.notifications.len(),
                        self.input_events
                    ),
                    r.x,
                    r.y + 104 * k,
                    caption,
                    p.text_muted,
                );
                draw_text(
                    c,
                    if self.monitor_paused {
                        "Pauses · Mellomrom"
                    } else {
                        "Live · Mellomrom"
                    },
                    r.x,
                    r.y + 128 * k,
                    caption,
                    p.text_muted,
                );
            }
            AppId::Calculator => {
                c.fill_round_rect(
                    Rect::new(r.x, r.y, r.w, 44 * k),
                    radius::SMALL as i32 * k,
                    p.surface,
                    255,
                );
                let expr = if self.calc_expr.is_empty() {
                    "0"
                } else {
                    self.calc_expr.as_str()
                };
                draw_text(c, expr, r.x + 10 * k, r.y + 28 * k, body, p.text);
                draw_text(
                    c,
                    &format!("= {}", self.calc_result),
                    r.x,
                    r.y + 64 * k,
                    bold,
                    p.accent,
                );
                let keys = [
                    "7", "8", "9", "+", "4", "5", "6", "-", "1", "2", "3", "*", "0", "C", "=", "",
                ];
                let gap = 6 * k;
                let bw = (r.w - gap * 3) / 4;
                let bh = ((r.h - 78 * k - gap * 3) / 4).clamp(18 * k, 34 * k);
                for (i, label) in keys.iter().enumerate() {
                    let cx = r.x + (i as i32 % 4) * (bw + gap);
                    let cy = r.y + 78 * k + (i as i32 / 4) * (bh + gap);
                    c.fill_round_rect(
                        Rect::new(cx, cy, bw, bh),
                        radius::SMALL as i32 * k,
                        p.surface,
                        255,
                    );
                    let lw = text_w(label, bold);
                    draw_text(
                        c,
                        label,
                        cx + (bw - lw) / 2,
                        cy + (bh + 10 * k) / 2,
                        bold,
                        p.text,
                    );
                }
            }
            AppId::Settings => {
                for (i, row) in SETTINGS_ROWS.iter().enumerate() {
                    let ry = settings_row_rect(r, i, k).y;
                    if i == self.settings_index {
                        c.fill_round_rect(
                            settings_row_rect(r, i, k),
                            radius::SMALL as i32 * k,
                            p.accent,
                            60,
                        );
                    }
                    draw_text(c, row, r.x, ry + 18 * k, body, p.text);
                    let value = match i {
                        0 if matches!(self.theme, Theme::Dark) => "mørk",
                        0 => "lys",
                        1 if self.animations => "på",
                        1 => "av",
                        2 if self.notifications_enabled => "på",
                        2 => "av",
                        _ => look::WALLPAPERS[self.wallpaper].0,
                    };
                    let vw = text_w(value, caption);
                    draw_text(c, value, r.x + r.w - vw, ry + 18 * k, caption, p.accent);
                }
            }
            AppId::Browser => self.draw_browser(c, r, k, p),
        }
    }
}

/// The area inside a window that its app draws in.
fn window_content(r: Rect, k: i32) -> Rect {
    let bar_h = TITLE_H * k;
    Rect::new(
        r.x + 12 * k,
        r.y + bar_h + 10 * k,
        r.w - 24 * k,
        r.h - bar_h - 20 * k,
    )
}

/// Row `i` of Settings inside the content area `content`.
fn settings_row_rect(content: Rect, i: usize, k: i32) -> Rect {
    Rect::new(
        content.x - 4 * k,
        content.y + i as i32 * 34 * k,
        content.w + 8 * k,
        28 * k,
    )
}

fn inside(r: Rect, x: i32, y: i32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

fn center(r: Rect) -> (i32, i32) {
    (r.x + r.w / 2, r.y + r.h / 2)
}

/// Height of a window's title bar at scale 1.
const TITLE_H: i32 = 42;
/// Side and spacing of the chrome buttons in the dock at scale 1.
const DOCK_BUTTON: i32 = 46;
const DOCK_GAP: i32 = 10;
/// The apps that also sit in the icon column on the left.
const COLUMN: [AppId; 3] = [AppId::Files, AppId::Terminal, AppId::Settings];

fn panel_h(k: i32) -> i32 {
    40 * k
}

fn dock_rect(w: i32, h: i32, k: i32) -> Rect {
    let n = AppId::ALL.len() as i32;
    let dw = (n * (DOCK_BUTTON + DOCK_GAP) - DOCK_GAP + 24) * k;
    let dh = (DOCK_BUTTON + 18) * k;
    Rect::new((w - dw) / 2, h - dh - 14 * k, dw, dh)
}

fn column_rect(index: usize, k: i32) -> Rect {
    Rect::new(
        34 * k,
        panel_h(k) + (22 + index as i32 * 88) * k,
        46 * k,
        46 * k,
    )
}

fn search_button_rect(w: i32, k: i32) -> Rect {
    let label = "Søk";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let lb = layout_button_rect(w, k);
    Rect::new(lb.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn backup_button_rect(w: i32, k: i32) -> Rect {
    let label = "Backup";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let ab = access_button_rect(w, k);
    Rect::new(ab.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn backup_panel_rect(w: i32, k: i32, rows: usize) -> Rect {
    let pw = 576 * k;
    Rect::new(
        (w - pw) / 2,
        90 * k,
        pw,
        (104 + 26 * rows.max(1) as i32) * k,
    )
}

fn backup_file_rect(w: i32, k: i32, index: usize) -> Rect {
    let panel = backup_panel_rect(w, k, index + 1);
    let ry = panel.y + (58 + index as i32 * 26) * k;
    Rect::new(panel.x + 12 * k, ry, panel.w - 24 * k, 24 * k)
}

fn backup_action_rect(w: i32, k: i32, rows: usize, slot: usize) -> Rect {
    let panel = backup_panel_rect(w, k, rows);
    Rect::new(
        panel.x + (16 + slot as i32 * 184) * k,
        panel.y + (58 + 26 * rows.max(1) as i32 + 8) * k,
        176 * k,
        30 * k,
    )
}

fn access_button_rect(w: i32, k: i32) -> Rect {
    let label = "Tilgang";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let sb = session_button_rect(w, k);
    Rect::new(sb.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn access_panel_rect(w: i32, k: i32, rows: usize) -> Rect {
    let pw = 560 * k;
    Rect::new((w - pw) / 2, 90 * k, pw, (86 + 32 * rows.max(1) as i32) * k)
}

fn access_item_rect(w: i32, k: i32, index: usize) -> Rect {
    let panel = access_panel_rect(w, k, index + 1);
    let ry = panel.y + (58 + index as i32 * 32) * k;
    Rect::new(panel.x + 10 * k, ry, panel.w - 20 * k, 28 * k)
}

fn session_button_rect(w: i32, k: i32) -> Rect {
    let label = "Økt";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let cb = clipboard_button_rect(w, k);
    Rect::new(cb.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn session_panel_rect(w: i32, k: i32) -> Rect {
    Rect::new((w - 400 * k) / 2, 90 * k, 400 * k, 118 * k)
}

fn session_action_rect(w: i32, k: i32, slot: usize) -> Rect {
    let panel = session_panel_rect(w, k);
    Rect::new(
        panel.x + (16 + slot as i32 * 190) * k,
        panel.y + 72 * k,
        178 * k,
        32 * k,
    )
}

fn clipboard_button_rect(w: i32, k: i32) -> Rect {
    let label = "Klipp";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let hb = history_button_rect(w, k);
    Rect::new(hb.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn clipboard_panel_rect(w: i32, k: i32, rows: usize) -> Rect {
    let pw = 464 * k;
    Rect::new(
        (w - pw) / 2,
        90 * k,
        pw,
        (102 + 34 * rows.max(1) as i32) * k,
    )
}

fn clipboard_entry_rect(w: i32, k: i32, index: usize) -> Rect {
    let panel = clipboard_panel_rect(w, k, index + 1);
    let ry = panel.y + (58 + index as i32 * 34) * k;
    Rect::new(panel.x + 10 * k, ry, panel.w - 20 * k, 30 * k)
}

fn clipboard_action_rect(w: i32, k: i32, rows: usize, slot: usize) -> Rect {
    let panel = clipboard_panel_rect(w, k, rows);
    Rect::new(
        panel.x + (12 + slot as i32 * 150) * k,
        panel.y + (58 + 34 * rows.max(1) as i32 + 6) * k,
        140 * k,
        30 * k,
    )
}

fn history_button_rect(w: i32, k: i32) -> Rect {
    let label = "Angre";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let tb = timetravel_button_rect(w, k);
    Rect::new(tb.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn history_panel_rect(w: i32, k: i32) -> Rect {
    Rect::new((w - 360 * k) / 2, 90 * k, 360 * k, 118 * k)
}

fn history_action_rect(w: i32, k: i32, slot: usize) -> Rect {
    let panel = history_panel_rect(w, k);
    Rect::new(
        panel.x + (16 + slot as i32 * 174) * k,
        panel.y + 72 * k,
        154 * k,
        32 * k,
    )
}

fn timetravel_button_rect(w: i32, k: i32) -> Rect {
    let label = "Tid";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let sb = search_button_rect(w, k);
    Rect::new(sb.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn timetravel_panel_rect(w: i32, k: i32, shown: usize) -> Rect {
    let pw = 520 * k;
    let px0 = (w - pw) / 2;
    let py0 = 90 * k;
    let ph = (86 + shown.max(1) as i32 * 34) * k;
    Rect::new(px0, py0, pw, ph)
}

fn timetravel_item_rect(w: i32, k: i32, index: usize) -> Rect {
    let panel = timetravel_panel_rect(w, k, index + 1);
    let ry = panel.y + (58 + index as i32 * 34) * k;
    Rect::new(panel.x + 10 * k, ry, panel.w - 20 * k, 30 * k)
}

fn search_panel_rect(w: i32, k: i32, shown: usize) -> Rect {
    let pw = 440 * k;
    let px0 = (w - pw) / 2;
    let py0 = 90 * k;
    let ph = (86 + shown.max(1) as i32 * 34) * k;
    Rect::new(px0, py0, pw, ph)
}

fn search_item_rect(w: i32, k: i32, index: usize) -> Rect {
    let panel = search_panel_rect(w, k, index + 1);
    let ry = panel.y + (58 + index as i32 * 34) * k;
    Rect::new(panel.x + 10 * k, ry, panel.w - 20 * k, 30 * k)
}

fn rank_name(rank: u8) -> &'static str {
    match rank {
        zelqa_search::RANK_EXACT => "exact",
        zelqa_search::RANK_PREFIX => "prefix",
        _ => "substring",
    }
}

fn rank_label_ui(rank: u8) -> &'static str {
    match rank {
        zelqa_search::RANK_EXACT => "eksakt",
        zelqa_search::RANK_PREFIX => "prefiks",
        _ => "delstreng",
    }
}

fn palette_button_rect(w: i32, k: i32) -> Rect {
    let clock = "12:00";
    let clock_w = text_w(clock, style(ts::CAPTION, ts::WEIGHT_REGULAR, k));
    let label = "Palett";
    let pw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    Rect::new(
        w - 20 * k - clock_w - 12 * k - pw,
        8 * k,
        pw,
        panel_h(k) - 16 * k,
    )
}

fn layout_button_rect(w: i32, k: i32) -> Rect {
    let label = "Flis";
    let bw = text_w(label, style(ts::CAPTION, ts::WEIGHT_BOLD, k)) + 20 * k;
    let pb = palette_button_rect(w, k);
    Rect::new(pb.x - 6 * k - bw, 8 * k, bw, panel_h(k) - 16 * k)
}

fn workspace_button_rect(index: usize, k: i32) -> Rect {
    Rect::new(
        110 * k + index as i32 * 44 * k,
        8 * k,
        38 * k,
        panel_h(k) - 16 * k,
    )
}

fn new_workspace_button_rect(count: usize, k: i32) -> Rect {
    Rect::new(
        110 * k + count as i32 * 44 * k,
        8 * k,
        24 * k,
        panel_h(k) - 16 * k,
    )
}

fn dock_button_rect(index: usize, w: i32, h: i32, k: i32) -> Rect {
    let shelf = dock_rect(w, h, k);
    Rect::new(
        shelf.x + (12 + index as i32 * (DOCK_BUTTON + DOCK_GAP)) * k,
        shelf.y + 9 * k,
        DOCK_BUTTON * k,
        DOCK_BUTTON * k,
    )
}

fn desktop_area(w: i32, h: i32, k: i32) -> Rect {
    let top = panel_h(k) + 14 * k;
    Rect::new(
        112 * k,
        top,
        w - 126 * k,
        dock_rect(w, h, k).y - 12 * k - top,
    )
}

fn window_control_rect(win_rect: Rect, slot: usize, k: i32) -> Rect {
    Rect::new(
        win_rect.x + win_rect.w - (10 + (3 - slot as i32) * 22) * k,
        win_rect.y + 10 * k,
        22 * k,
        22 * k,
    )
}

fn decode_image(index: usize) -> Option<zelqa_png::Image> {
    zelqa_png::decode(IMAGE_PNGS.get(index)?).ok()
}

fn window_rect(
    win: &Window,
    idx: usize,
    count: usize,
    area: Rect,
    k: i32,
    layout: LayoutMode,
) -> Rect {
    if win.maximized {
        return area;
    }
    match layout {
        LayoutMode::Tiling => {
            let gap = 10 * k;
            let w = ((area.w - gap * (count as i32 - 1)) / count as i32).max(120 * k);
            let x = area.x + idx as i32 * (w + gap);
            Rect::new(x, area.y, w, area.h)
        }
        LayoutMode::Floating => {
            let w = (area.w * 68 / 100).max(220 * k);
            let h = (area.h * 72 / 100).max(180 * k);
            let step = 26 * k;
            let x = area.x + 8 * k + idx as i32 * step;
            let y = area.y + 8 * k + idx as i32 * step;
            Rect::new(x.min(area.x + area.w - w), y.min(area.y + area.h - h), w, h)
        }
    }
}

/// Notification card `i`, the newest being 0 and lowest.
fn notification_rect(i: usize, w: i32, h: i32, k: i32) -> Rect {
    let (cw, ch) = (270 * k, 52 * k);
    let bottom = dock_rect(w, h, k).y - 14 * k;
    Rect::new(
        w - cw - 16 * k,
        bottom - (i as i32 + 1) * ch - i as i32 * 10 * k,
        cw,
        ch,
    )
}

/// The places in the sidebar of Files.
const PLACES: [&str; 5] = ["Hjem", "Dokumenter", "Prosjekter", "Bilder", "Nedlastinger"];

/// Where the columns of Files start. They are measured, so no text runs into the next.
struct FilesColumns {
    /// Width of the sidebar; `None` when the window is too narrow for one.
    sidebar: Option<i32>,
    name: i32,
    kind: i32,
}

fn files_columns(content: Rect, k: i32) -> FilesColumns {
    let widest = |texts: &mut dyn Iterator<Item = &str>, size: u32| {
        let st = style(size, ts::WEIGHT_REGULAR, k);
        texts.map(|t| text_w(t, st)).max().unwrap_or(0)
    };
    let names = widest(&mut FILES.iter().map(|f| f.name), ts::BODY);
    let kinds = widest(&mut FILES.iter().map(|f| f.kind), ts::CAPTION);
    let side = widest(&mut PLACES.into_iter(), ts::CAPTION) + (28 + 12) * k;
    let list = (18 + 30) * k + names + 16 * k + kinds;
    let sidebar = (side + list <= content.w).then_some(side);
    let name = content.x + sidebar.map_or(0, |s| s + 18 * k) + 30 * k;
    FilesColumns {
        sidebar,
        name,
        kind: (content.x + content.w * 68 / 100).max(name + names + 16 * k),
    }
}

fn style(size: u32, weight: u32, k: i32) -> FontStyle {
    FontStyle {
        size: size.saturating_mul(k as u32),
        weight,
        tracking: ts::TRACKING_BODY,
    }
}

fn text_w(text: &str, style: FontStyle) -> i32 {
    (system_fonts().measure(text, &style) / FP).max(0)
}

fn line_h(size: u32, k: i32) -> i32 {
    let s = (size as i32) * k;
    ((s * ts::LINE_HEIGHT as i32) / 1000).max(k)
}

fn draw_text(
    c: &mut Canvas<'_>,
    text: &str,
    x: i32,
    baseline: i32,
    style: FontStyle,
    color: zelqa_design::Color,
) {
    c.text(text, x * FP, baseline * FP, &style, color);
}

/// Demo desktop drawn by `test=desktop`: tiled Files, Terminal and Calculator,
/// opened through real panel/dock pointer input, plus a welcome notification.
pub fn demo_desktop() -> Desktop {
    let mut d = Desktop::new();
    d.theme = Theme::Dark;
    let (lx, ly) = d.layout_button_center();
    let _ = d.handle_pointer(lx, ly);
    for app in [AppId::Files, AppId::Terminal] {
        let (x, y) = d.dock_button_center(app);
        let _ = d.handle_pointer(x, y);
    }
    for ch in "ls".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    let (cx, cy) = d.dock_button_center(AppId::Calculator);
    let _ = d.handle_pointer(cx, cy);
    for ch in "12+30".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    d.notify("Velkommen til ZELQA", "Skrivebordet er klart");
    d
}

/// Draws the desktop scene (`test=desktop` and host render).
pub fn desktop_scene(c: &mut Canvas<'_>) {
    demo_desktop().render(c);
}

/// Canonical accessibility dump of the demo desktop.
pub fn desktop_a11y() -> Vec<String> {
    demo_desktop().a11y()
}

/// M20 experience scene: the demo desktop with a created and verified backup
/// overlay open.
fn experience_desktop() -> Desktop {
    let mut d = demo_desktop();
    let (bx, by) = d.backup_button_center();
    let _ = d.handle_pointer(bx, by);
    let (s0x, s0y) = d.backup_action_center(0).unwrap();
    let _ = d.handle_pointer(s0x, s0y);
    let (s1x, s1y) = d.backup_action_center(1).unwrap();
    let _ = d.handle_pointer(s1x, s1y);
    d
}

/// Draws the M20 experience scene (`test=experience` and host render).
pub fn experience_scene(c: &mut Canvas<'_>) {
    experience_desktop().render(c);
}

/// Canonical accessibility dump of the experience scene.
pub fn experience_a11y() -> Vec<String> {
    experience_desktop().a11y()
}

/// Desktop with the browser app open and maximized on `page`; the form demo
/// fills the fields and runs the page script through real key input.
fn browser_desktop(page: &str) -> Desktop {
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Browser);
    if let Some((x, y)) = d.window_control_center(1, 1) {
        let _ = d.handle_pointer(x, y);
    }
    let _ = d.browser_navigate(page);
    if page == "skjema" {
        let _ = d.browser_focus_target("navn");
        for ch in "Åse".chars() {
            let _ = d.handle(Key::Char(ch));
        }
        let _ = d.browser_focus_target("abonner");
        let _ = d.handle(Key::Space);
        let _ = d.browser_focus_target("send");
        let _ = d.handle(Key::Enter);
        let _ = d.browser_focus_target("teller");
        let _ = d.handle(Key::Enter);
        let _ = d.handle(Key::Enter);
    }
    d
}

/// Draws the browser home page scene (`test=browser`).
pub fn browser_scene(c: &mut Canvas<'_>) {
    browser_desktop("hjem").render(c);
}

/// Draws the browser article scene (`test=browser-article`).
pub fn browser_article_scene(c: &mut Canvas<'_>) {
    browser_desktop("artikkel").render(c);
}

/// Draws the browser form scene (`test=browser-form`).
pub fn browser_form_scene(c: &mut Canvas<'_>) {
    browser_desktop("skjema").render(c);
}

/// Canonical accessibility dump of the browser scene for `page`.
pub fn browser_scene_a11y(page: &str) -> Vec<String> {
    browser_desktop(page).a11y()
}

/// Deterministic browser interaction script: link navigation with Tab and
/// Enter, history back/forward, text entry, checkbox, buttons and JavaScript.
pub fn browser_script_report() -> Vec<String> {
    let mut out = Vec::new();
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Browser);
    let dump = |d: &Desktop, out: &mut Vec<String>| {
        for line in d.a11y() {
            if line.starts_with("app app=browser")
                || line.starts_with("browser-item")
                || line.starts_with("browser-text")
            {
                out.push(format!("browser {line}"));
            }
        }
    };
    out.push(format!(
        "browser start page={} url={} status=\"{}\"",
        d.browser_page(),
        d.browser_url(),
        d.browser_status()
    ));
    dump(&d, &mut out);
    // Tab focuses the first link and Enter follows it.
    let _ = d.handle(Key::Tab);
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "browser link page={} url={}",
        d.browser_page(),
        d.browser_url()
    ));
    // History back and forward return to the article.
    let _ = d.browser_back();
    out.push(format!("browser back page={}", d.browser_page()));
    let _ = d.browser_forward();
    out.push(format!("browser forward page={}", d.browser_page()));
    out.push(frame_line("browser-article", &d));
    // Unknown URL fails cleanly without changing the page.
    let ok = d.browser_navigate("finnes-ikke");
    out.push(format!(
        "browser missing ok={ok} page={} status=\"{}\"",
        d.browser_page(),
        d.browser_status()
    ));
    // Form page: type, toggle the checkbox, submit and run the counter.
    let _ = d.browser_navigate("skjema");
    let _ = d.handle(Key::Tab);
    out.push(format!(
        "browser focus name={}",
        d.browser_focused_is_text()
            .unwrap_or_else(|| String::from("-"))
    ));
    for ch in "Åse".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    out.push(format!(
        "browser typed value=\"{}\"",
        d.browser_input("navn")
    ));
    let _ = d.handle(Key::Tab);
    let _ = d.handle(Key::Space);
    out.push(format!(
        "browser checkbox checked={}",
        d.a11y()
            .iter()
            .any(|l| l.contains("kind=checkbox id=\"abonner\" checked=true"))
    ));
    let _ = d.handle(Key::Tab);
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "browser submit text=\"{}\"",
        d.browser_text("svar").unwrap_or("-")
    ));
    let _ = d.handle(Key::Tab);
    let _ = d.handle(Key::Enter);
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "browser counter text=\"{}\"",
        d.browser_text("tall").unwrap_or("-")
    ));
    dump(&d, &mut out);
    out.push(frame_line("browser-form", &d));
    let _ = d.browser_navigate("hjem");
    out.push(frame_line("browser-home", &d));
    out
}

/// M20 feature check lines: each feature name is followed by `ok` when the
/// script report has a matching frame for it.
pub fn experience_features() -> Vec<String> {
    const FEATURES: [(&str, &str); 7] = [
        ("search", "search"),
        ("timetravel", "timetravel"),
        ("undo", "history"),
        ("clipboard", "clipboard"),
        ("session", "session"),
        ("access", "access"),
        ("backup", "backup"),
    ];
    let script = script_report();
    let mut out = Vec::new();
    for (feature, frame) in FEATURES {
        let prefix = format!("{frame} frame=");
        if script.iter().any(|line| line.starts_with(&prefix)) {
            out.push(format!("experience-{feature}: ok"));
        }
    }
    out
}

fn open_via_dock(d: &mut Desktop, app: AppId) {
    let (x, y) = d.dock_button_center(app);
    let _ = d.handle_pointer(x, y);
}

fn frame_line(name: &str, d: &Desktop) -> String {
    format!("{name} frame={:08x}", d.frame_digest())
}

/// Fixed UI script per app, run on host and guest; each line is deterministic.
/// Apps are opened from the dock with pointer clicks; window controls, layout,
/// workspaces and the command palette are reached through real pointer input,
/// and every app also emits a rendered-frame checksum.
pub fn script_report() -> Vec<String> {
    let mut out = Vec::new();

    // Files: selection and activation.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Files);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "files {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    out.push(format!("files notifications={}", d.notifications.len()));
    out.push(frame_line("files", &d));

    // Terminal: help, ls, echo, time, unknown command, then history recall.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Terminal);
    for cmd in ["hjelp", "ls", "ekko hei", "tid", "ukjent"] {
        for ch in cmd.chars() {
            let _ = d.handle(Key::Char(ch));
        }
        let _ = d.handle(Key::Enter);
    }
    out.push(format!(
        "terminal {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    let _ = d.handle(Key::Up);
    let recalled = d.term_input.clone();
    let _ = d.handle(Key::Down);
    out.push(format!("terminal history=\"{recalled}\""));
    out.push(frame_line("terminal", &d));

    // Editor: type, newline, backspace.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei\nZelqa!".chars() {
        if ch == '\n' {
            let _ = d.handle(Key::Enter);
        } else {
            let _ = d.handle(Key::Char(ch));
        }
    }
    let _ = d.handle(Key::Backspace);
    out.push(format!(
        "editor {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    out.push(frame_line("editor", &d));

    // Images: cycle right twice, left once through decoded PNG scenes.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Images);
    let _ = d.handle(Key::Right);
    let _ = d.handle(Key::Right);
    let _ = d.handle(Key::Left);
    out.push(format!(
        "images {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    out.push(frame_line("images", &d));

    // Monitor: accepts real caller samples, pause freezes the shown values.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Monitor);
    let _ = d.submit_system_stats(SystemStats::new(37, 512, 2048));
    let _ = d.submit_system_stats(SystemStats::new(41, 520, 2048));
    let _ = d.handle(Key::Space);
    let rejected = !d.submit_system_stats(SystemStats::new(99, 999, 2048));
    out.push(format!(
        "monitor {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    out.push(format!("monitor paused_rejected={rejected}"));
    out.push(frame_line("monitor", &d));

    // Calculator: two expressions and clear.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Calculator);
    for ch in "12+30".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "calculator add {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    let _ = d.handle(Key::Escape);
    out.push(format!(
        "calculator clear {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    for ch in "7*6".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "calculator mul {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    out.push(frame_line("calculator", &d));

    // Settings: toggle theme, animations, notifications; notifications mute.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Settings);
    let _ = d.handle(Key::Enter); // theme
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Enter); // animations
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Enter); // notifications off
    let settings_line = d.a11y().last().cloned().unwrap_or_default();
    out.push(format!("settings {settings_line}"));
    out.push(frame_line("settings", &d));
    open_via_dock(&mut d, AppId::Files);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "settings muted_notifications={}",
        d.notifications.len()
    ));

    // Window manager: layout button, window controls and workspace buttons.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Files);
    open_via_dock(&mut d, AppId::Terminal);
    open_via_dock(&mut d, AppId::Editor);
    let (lx, ly) = d.layout_button_center();
    let _ = d.handle_pointer(lx, ly);
    if let Some((x, y)) = d.window_control_center(3, 1) {
        let _ = d.handle_pointer(x, y);
    }
    if let Some((x, y)) = d.window_control_center(3, 0) {
        let _ = d.handle_pointer(x, y);
    }
    if let Some((x, y)) = d.window_control_center(2, 2) {
        let _ = d.handle_pointer(x, y);
    }
    let (nx, ny) = d.new_workspace_button_center();
    let _ = d.handle_pointer(nx, ny);
    open_via_dock(&mut d, AppId::Calculator);
    if let Some((x, y)) = d.workspace_button_center(0) {
        let _ = d.handle_pointer(x, y);
    }
    let line = d.a11y().first().cloned().unwrap_or_default();
    out.push(format!("wm {line} windows={}", d.workspace().windows.len()));
    out.push(format!(
        "wm workspace2 name={} current={}",
        d.workspaces[1].name, d.current
    ));
    out.push(frame_line("wm", &d));

    // Command palette: open with panel click, filter, run.
    let mut d = Desktop::new();
    let (x, y) = d.palette_button_center();
    let _ = d.handle_pointer(x, y);
    for ch in "kal".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "palette {}",
        d.a11y().first().cloned().unwrap_or_default()
    ));
    out.push(format!(
        "palette notifications={} title={}",
        d.notifications.len(),
        d.notifications
            .last()
            .map(|n| n.title.as_str())
            .unwrap_or("")
    ));
    out.push(frame_line("palette", &d));

    // System search: open from the panel, rank prefix hits, navigate, open.
    let mut d = Desktop::new();
    let (sx, sy) = d.search_button_center();
    let _ = d.handle_pointer(sx, sy);
    for ch in "fj".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    for line in d.a11y() {
        if line.starts_with("search ") || line.starts_with("search-item ") {
            out.push(format!("search {line}"));
        }
    }
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Enter);
    let active_app = d
        .workspace()
        .windows
        .iter()
        .find(|w| Some(w.id) == d.workspace().active)
        .map(|w| w.app.slug())
        .unwrap_or("-");
    out.push(format!(
        "search opened={} app={active_app} image={}",
        d.search_last_opened().unwrap_or("-"),
        IMAGE_NAMES[d.image_index]
    ));
    out.push(frame_line("search", &d));

    // System search: exact hit opened with a pointer click, no-match Enter and
    // Escape, then a folder opened through Enter.
    let mut d = Desktop::new();
    d.toggle_search();
    for ch in "skog.png".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    if let Some((hx, hy)) = d.search_item_center(0) {
        let _ = d.handle_pointer(hx, hy);
    }
    let exact_app = d
        .workspace()
        .windows
        .iter()
        .find(|w| Some(w.id) == d.workspace().active)
        .map(|w| w.app.slug())
        .unwrap_or("-");
    out.push(format!(
        "search exact opened={} app={exact_app} image={}",
        d.search_last_opened().unwrap_or("-"),
        IMAGE_NAMES[d.image_index]
    ));
    d.toggle_search();
    for ch in "zzz".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    let still_open = d.search_open;
    let _ = d.handle(Key::Escape);
    out.push(format!(
        "search empty enter_open={still_open} open={}",
        d.search_open
    ));
    d.toggle_search();
    for ch in "dok".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Enter);
    let folder_line = d.a11y().last().cloned().unwrap_or_default();
    out.push(format!(
        "search folder {folder_line} opened={}",
        d.search_last_opened().unwrap_or("-")
    ));
    out.push(frame_line("search-folder", &d));

    // Time travel: the editor saves a new revision, the panel opens the
    // timeline, an older revision is selected and rolled back into the editor.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Escape);
    let (tx, ty) = d.timetravel_button_center();
    let _ = d.handle_pointer(tx, ty);
    for line in d.a11y() {
        if line.starts_with("timetravel ") || line.starts_with("timetravel-revision ") {
            out.push(format!("timetravel {line}"));
        }
    }
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Up);
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "timetravel restored {}",
        d.a11y().last().map(String::as_str).unwrap_or("")
    ));
    let (tx, ty) = d.timetravel_button_center();
    let _ = d.handle_pointer(tx, ty);
    let last_rev = d
        .a11y()
        .into_iter()
        .rfind(|l| l.starts_with("timetravel-revision "))
        .unwrap_or_default();
    out.push(format!("timetravel after {last_rev}"));
    let _ = d.handle(Key::Escape);
    out.push(frame_line("timetravel", &d));

    // Undo everywhere: editor typing, files selection and a settings toggle
    // share one history with visible controls. Pointer click undoes, Enter
    // undoes again, Right+Enter redoes, Escape closes.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "ab".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    open_via_dock(&mut d, AppId::Files);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Down);
    open_via_dock(&mut d, AppId::Settings);
    let _ = d.handle(Key::Enter);
    let (hx, hy) = d.history_button_center();
    let _ = d.handle_pointer(hx, hy);
    for line in d.a11y() {
        if line.starts_with("history ") || line.starts_with("history-button ") {
            out.push(line);
        }
    }
    let (ux, uy) = d.history_action_center(0).unwrap();
    let _ = d.handle_pointer(ux, uy);
    out.push(format!(
        "history undo undo={} redo={} theme={} settings={} editor={}",
        d.undo_depth(),
        d.redo_depth(),
        d.theme.as_str(),
        d.settings_index,
        d.editor_text
    ));
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "history undo2 undo={} redo={} files={}",
        d.undo_depth(),
        d.redo_depth(),
        d.files_selected
    ));
    let _ = d.handle(Key::Right);
    let _ = d.handle(Key::Enter);
    out.push(format!(
        "history redo undo={} redo={} files={}",
        d.undo_depth(),
        d.redo_depth(),
        d.files_selected
    ));
    let _ = d.handle(Key::Escape);
    out.push(frame_line("history", &d));

    // Clipboard history: copy from the editor, paste into the terminal, pin
    // the entry, copy from the terminal and clear unpinned entries.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "blåbær".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let (kx, ky) = d.clipboard_button_center();
    let _ = d.handle_pointer(kx, ky);
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    let _ = d.handle_pointer(cx, cy);
    for line in d.a11y() {
        if line.starts_with("clipboard ")
            || line.starts_with("clipboard-entry ")
            || line.starts_with("clipboard-button ")
        {
            out.push(line);
        }
    }
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Terminal);
    for ch in "ekko ".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let (kx, ky) = d.clipboard_button_center();
    let _ = d.handle_pointer(kx, ky);
    let _ = d.handle(Key::Space); // pin the pasted entry
    let _ = d.handle(Key::Enter);
    let pasted = d.term_input.clone();
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    let _ = d.handle_pointer(cx, cy); // copy "ekko blåbær" from the terminal
    let (tx, ty) = d.clipboard_action_center(2).unwrap();
    let _ = d.handle_pointer(tx, ty); // clear unpinned entries
    for line in d.a11y() {
        if line.starts_with("clipboard ")
            || line.starts_with("clipboard-entry ")
            || line.starts_with("clipboard-button ")
        {
            out.push(line);
        }
    }
    let _ = d.handle(Key::Escape);
    let _ = d.handle(Key::Enter);
    let last = d.term_lines.last().cloned().unwrap_or_default();
    out.push(format!(
        "clipboard pasted input=\"{pasted}\" last=\"{last}\""
    ));
    out.push(frame_line("clipboard", &d));

    // Session restore: save two workspaces with apps and clipboard, change the
    // state, restore from the saved session and compare.
    let mut d = Desktop::new();
    let (nx, ny) = d.new_workspace_button_center();
    let _ = d.handle_pointer(nx, ny);
    if let Some((x, y)) = d.workspace_button_center(0) {
        let _ = d.handle_pointer(x, y);
    }
    open_via_dock(&mut d, AppId::Editor);
    for ch in "notat".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let (kx, ky) = d.clipboard_button_center();
    let _ = d.handle_pointer(kx, ky);
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    let _ = d.handle_pointer(cx, cy);
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Terminal);
    let (ox, oy) = d.session_button_center();
    let _ = d.handle_pointer(ox, oy);
    let (sx, sy) = d.session_action_center(0).unwrap();
    let _ = d.handle_pointer(sx, sy);
    for line in d.a11y() {
        if line.starts_with("session ") || line.starts_with("session-button ") {
            out.push(line);
        }
    }
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Calculator);
    if let Some((x, y)) = d.workspace_button_center(1) {
        let _ = d.handle_pointer(x, y);
    }
    let (ox, oy) = d.session_button_center();
    let _ = d.handle_pointer(ox, oy);
    let (rx, ry) = d.session_action_center(1).unwrap();
    let _ = d.handle_pointer(rx, ry);
    out.push(format!(
        "session restored {}",
        d.a11y().first().cloned().unwrap_or_default()
    ));
    out.push(format!(
        "session app {}",
        d.a11y().last().cloned().unwrap_or_default()
    ));
    out.push(format!(
        "session clipboard entries={} current=\"{}\" undo_depth={}",
        d.clipboard_len(),
        d.clipboard.current().unwrap_or(""),
        d.to_session().undo_depth
    ));
    out.push(frame_line("session", &d));

    // App access overview: open from the panel, move the selection and list
    // declared, granted and denied rights for every built-in app.
    let mut d = Desktop::new();
    let (ax, ay) = d.access_button_center();
    let _ = d.handle_pointer(ax, ay);
    let _ = d.handle(Key::Down);
    let _ = d.handle(Key::Down);
    for line in d.a11y() {
        if line.starts_with("access ") || line.starts_with("access-app ") {
            out.push(line);
        }
    }
    let _ = d.handle(Key::Escape);
    out.push(frame_line("access", &d));

    // Built-in backup: create a manifest of the user files, verify it, change
    // the note, detect the mismatch, restore from the backup and verify again.
    let mut d = Desktop::new();
    open_via_dock(&mut d, AppId::Editor);
    for ch in "Hei".chars() {
        let _ = d.handle(Key::Char(ch));
    }
    let _ = d.handle(Key::Escape);
    let (bx, by) = d.backup_button_center();
    let _ = d.handle_pointer(bx, by);
    let (s0x, s0y) = d.backup_action_center(0).unwrap();
    let _ = d.handle_pointer(s0x, s0y);
    let (s1x, s1y) = d.backup_action_center(1).unwrap();
    let _ = d.handle_pointer(s1x, s1y);
    for line in d.a11y() {
        if line.starts_with("backup ")
            || line.starts_with("backup-file ")
            || line.starts_with("backup-button ")
        {
            out.push(line);
        }
    }
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Editor);
    let _ = d.handle(Key::Char('!'));
    let _ = d.handle(Key::Escape);
    let (bx, by) = d.backup_button_center();
    let _ = d.handle_pointer(bx, by);
    let (s1x, s1y) = d.backup_action_center(1).unwrap();
    let _ = d.handle_pointer(s1x, s1y);
    let mismatch = d
        .a11y()
        .into_iter()
        .find(|l| l.starts_with("backup "))
        .unwrap_or_default();
    out.push(format!("backup mismatch {mismatch}"));
    let (s2x, s2y) = d.backup_action_center(2).unwrap();
    let _ = d.handle_pointer(s2x, s2y);
    out.push(format!(
        "backup restored {}",
        d.a11y().last().cloned().unwrap_or_default()
    ));
    out.push(format!("backup note=\"{}\"", d.note_content()));
    let (bx, by) = d.backup_button_center();
    let _ = d.handle_pointer(bx, by);
    let (s1x, s1y) = d.backup_action_center(1).unwrap();
    let _ = d.handle_pointer(s1x, s1y);
    let verified = d
        .a11y()
        .into_iter()
        .find(|l| l.starts_with("backup "))
        .unwrap_or_default();
    out.push(format!("backup verified {verified}"));
    let _ = d.handle(Key::Escape);
    out.push(frame_line("backup", &d));

    // Browser: link navigation, history, form, checkbox and page scripts.
    out.extend(browser_script_report());

    out
}

/// Side of the square that holds the pointer at scale 1.
const POINTER_BOX: i32 = 16;

/// The rectangle [`draw_pointer`] touches for a pointer at `(x, y)`.
pub fn pointer_rect(screen_width: i32, screen_height: i32, x: i32, y: i32) -> Rect {
    let k = scale_for(screen_width as u32, screen_height as u32) as i32;
    Rect::new(x, y, POINTER_BOX * k, POINTER_BOX * k)
}

/// Draws the arrow pointer with its tip at `(x, y)`.
pub fn draw_pointer(c: &mut Canvas<'_>, x: i32, y: i32) {
    let k = scale_for(c.width() as u32, c.height() as u32) as i32;
    look::icon(
        c,
        look::Glyph::Pointer,
        Rect::new(x, y, POINTER_BOX * k, POINTER_BOX * k),
    );
}
