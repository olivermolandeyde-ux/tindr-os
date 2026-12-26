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
use core::cell::Cell;
use zelqa_design::{Color, Palette, radius, type_scale as ts};
use zelqa_experience::backup::{BackupError, BackupManifest};
use zelqa_experience::permissions::AccessReport;
use zelqa_experience::permissions::installed_packages;
use zelqa_experience::session::{NoteRevision, Session, SessionError, SessionUi, WorkspaceState};
use zelqa_experience::timetravel::{Revision, Timeline};
use zelqa_gfx::{
    Canvas, FP, Family, Rect, Style as FontStyle, TextFace, Typeface, scale_for, system_fonts,
};
pub use zelqa_ui::Key;
use zelqa_ui::Theme;

use caret::{Caret, CodeView};
use control::Tool;
use line_icons::LineIcon;
use settings::{ROWS, Row, settings_row_rect};

mod account;
pub use account::answer as account_answer;
pub mod caret;
pub mod clock;
pub mod control;
pub mod fade;
mod finder;
pub mod hosted;
mod kept;
pub mod layers;
mod line_icons;
pub mod look;
mod overview;
mod pages;
pub mod prefs;
pub mod settings;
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
    /// Height of what the app shows, at scale 1, when it cannot do with less.
    fn content_height(self) -> i32 {
        match self {
            AppId::Settings => settings::LIST_H,
            AppId::Calculator => 280,
            _ => 120,
        }
    }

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
    /// Its place on the desktop. The order of the windows says which is in front; the place
    /// stays, so a window does not move when it is clicked.
    place: usize,
    /// Where it was dragged to, from the corner of the desktop area.
    moved: Option<(i32, i32)>,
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
    /// When it was first shown, in seconds on the machine's clock.
    since: Option<u64>,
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
/// The folder Bilder: what the picture viewer shows.
const PICTURES: [FileEntry; 3] = [
    FileEntry {
        name: "Fjord.png",
        kind: "bilde",
    },
    FileEntry {
        name: "Fjell.png",
        kind: "bilde",
    },
    FileEntry {
        name: "Skog.png",
        kind: "bilde",
    },
];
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
    /// How far down the page is scrolled, in CSS pixels.
    scroll: i32,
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
            scroll: 0,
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
        self.scroll = 0;
        true
    }
}

/// What every app may reach: the ones that are part of the desktop, which ask for nothing
/// but its window, and then the installed packages.
fn all_apps() -> AccessReport {
    let mut report = AccessReport::new();
    for app in AppId::ALL {
        report.add(&format!("zelqa.desktop.{}", app.slug()), &[], &[]);
    }
    for package in installed_packages().apps() {
        let words = |rights: &[String]| -> Vec<String> { rights.to_vec() };
        let (declared, granted) = (words(&package.declared), words(&package.granted));
        let declared: Vec<&str> = declared.iter().map(String::as_str).collect();
        let granted: Vec<&str> = granted.iter().map(String::as_str).collect();
        report.add(&package.app, &declared, &granted);
    }
    report
}

/// How long a notification stays.
const NOTICE_SECONDS: u64 = 7;
/// The number of the notice sound, as `zelqa_audio::chime` counts them.
pub(crate) const NOTICE_CHIME: u8 = 1;

/// The longest text the editor takes, in bytes. A session holds it too, in every undo step.
const EDITOR_MAX: usize = 16 * 1024;

/// The step of the welcome that is only a look at the sign-in screen to come.
const SIGN_IN_PREVIEW: u32 = 11;

/// Complete desktop state: workspaces, shell and per-app state.
#[derive(Debug, Clone)]
pub struct Desktop {
    /// The time, the date and the short date; `None` when the machine has no clock.
    wall_time: Option<(String, String, String)>,
    /// What `wall_time` was made from, to be made again when the choices change.
    wall_seconds: u64,
    pub(crate) prefs: prefs::Prefs,
    /// A sound waiting to be played, and whether there is anything to play it on.
    pub(crate) chime: Option<u8>,
    pub(crate) sound_card: bool,
    /// The page the settings app is on, or is asked to show.
    pub(crate) app_page: u32,
    /// The step of the welcome the settings app is on; 0 when it shows its pages.
    pub(crate) welcome: u32,
    /// The welcome of a first start is not over: it came by itself, or is to.
    pub(crate) welcome_due: bool,
    /// Its window was opened by the desktop, not by the user, and goes when it is over.
    pub(crate) welcome_opened: bool,
    pub(crate) account: account::Account,
    pub theme: Theme,
    pub workspaces: Vec<Workspace>,
    pub current: usize,
    next_id: u32,
    pub control_open: bool,
    /// The control center item the keyboard is on.
    control_focus: Option<usize>,
    search_index: zelqa_search::Index,
    pub search_open: bool,
    /// All workspaces side by side, to choose among.
    overview_open: bool,
    /// Ctrl and Alt are held: the arrows are for the workspaces.
    held_alt: bool,
    pub search_query: String,
    search_selected: usize,
    /// The app the keyboard is on under an empty search field.
    search_app: Option<usize>,
    /// Whether the keyboard was used last: only then is its place marked.
    keyboard: bool,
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
    clipboard_focus: usize,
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
    /// Index into [`PLACES`]: the folder that Files shows.
    files_place: usize,
    files_selected: usize,
    term_lines: Vec<String>,
    term_input: String,
    editor_text: String,
    /// The byte the editor's caret is before. Beyond the end means after the last letter.
    editor_caret: usize,
    /// The line of the editor's text that is at the top of its window.
    editor_first: usize,
    /// The column that Up and Down keep to, also past shorter lines.
    editor_column: Option<usize>,
    /// The window that follows the pointer, and where in it the pointer holds.
    dragging: Option<(u32, i32, i32)>,
    hosted: hosted::HostedApps,
    /// Where the caret was in the picture drawn last.
    caret: Cell<Option<Caret>>,
    image_index: usize,
    system_stats: Option<SystemStats>,
    monitor_samples: u32,
    monitor_paused: bool,
    calc_expr: String,
    /// Whether the answer to `calc_expr` is shown.
    calc_shown: bool,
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

impl Default for Desktop {
    fn default() -> Self {
        Self::new()
    }
}

impl Desktop {
    pub fn new() -> Self {
        Desktop {
            wall_time: None,
            wall_seconds: 0,
            prefs: prefs::Prefs::default(),
            chime: None,
            sound_card: false,
            app_page: hosted::FIRST_PAGE,
            welcome: 0,
            welcome_due: false,
            welcome_opened: false,
            account: Default::default(),
            theme: Theme::Dark,
            workspaces: vec![Workspace::new("Hoved")],
            current: 0,
            next_id: 1,
            control_open: false,
            control_focus: None,
            search_index: {
                let mut index = zelqa_search::Index::new();
                for path in SEARCH_PATHS {
                    index.insert(path);
                }
                index.build();
                index
            },
            search_open: false,
            overview_open: false,
            held_alt: false,
            search_query: String::new(),
            search_selected: 0,
            search_app: None,
            keyboard: false,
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
            clipboard_focus: 0,
            saved_session: None,
            session_open: false,
            session_focus: 0,
            access_report: all_apps(),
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
            files_place: 0,
            files_selected: 0,
            term_lines: Vec::new(),
            term_input: String::new(),
            editor_text: String::new(),
            editor_caret: usize::MAX,
            editor_first: usize::MAX,
            editor_column: None,
            dragging: None,
            hosted: hosted::HostedApps::default(),
            caret: Cell::new(None),
            image_index: 0,
            system_stats: None,
            monitor_samples: 0,
            monitor_paused: false,
            calc_expr: String::new(),
            calc_shown: false,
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
        let suggested = scale_for(self.viewport_w as u32, self.viewport_h as u32) as i32;
        match self.prefs.scale() {
            1 => 1,
            // Doubled only where there is room for the desktop twice as large.
            2 if self.viewport_w >= 1600 && self.viewport_h >= 1000 => 2,
            _ => suggested,
        }
    }

    pub fn workspace(&self) -> &Workspace {
        &self.workspaces[self.current]
    }

    fn workspace_mut(&mut self) -> &mut Workspace {
        &mut self.workspaces[self.current]
    }

    pub fn open_app(&mut self, app: AppId) {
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
        let taken = |place: &usize| {
            ws.windows
                .iter()
                .any(|w| w.place == *place && w.moved.is_none())
        };
        let place = (0..).find(|place| !taken(place)).unwrap_or(0);
        ws.windows.push(Window {
            id,
            app,
            minimized: false,
            maximized: false,
            place,
            moved: None,
        });
        ws.active = Some(id);
        self.bring_to_front(id);
    }

    /// The windows that show, the front one last, and where they are.
    fn window_rects(&self, size: (i32, i32), k: i32) -> Vec<(&Window, Rect)> {
        self.window_rects_of(self.workspace(), size, k)
    }

    /// The same for any workspace, as the overview shows them.
    fn window_rects_of<'a>(
        &'a self,
        ws: &'a Workspace,
        (w, h): (i32, i32),
        k: i32,
    ) -> Vec<(&'a Window, Rect)> {
        let area = desktop_area(w, h, k);
        let visible: Vec<&Window> = ws.windows.iter().filter(|w| !w.minimized).collect();
        let count = visible.len();
        let rect = |win: &Window| {
            let place = match ws.layout {
                LayoutMode::Floating => win.place,
                LayoutMode::Tiling => visible.iter().filter(|w| w.place < win.place).count(),
            };
            // An app in its own process says how large it wants to be.
            let wanted = self.hosted.get(win.app).and_then(|a| a.wanted);
            match wanted {
                Some(size) if ws.layout == LayoutMode::Floating && !win.maximized => {
                    sized_rect(win, place, size, area, k)
                }
                _ => window_rect(win, place, count, area, k, ws.layout),
            }
        };
        // The first welcome stands in the middle until it is moved.
        let middle = |win: &Window, r: Rect| {
            let welcome = self.welcome_opened && self.welcoming();
            let first = (welcome || self.locked()) && win.app == AppId::Settings;
            let floating = ws.layout == LayoutMode::Floating;
            if !first || !floating || win.moved.is_some() || win.maximized {
                return r;
            }
            // Of the screen, not of the room beside the icons.
            let (x, y) = ((w - r.w) / 2, area.y + (area.h - r.h) / 2);
            Rect::new(x, y, r.w, r.h)
        };
        visible
            .iter()
            .map(|&win| (win, middle(win, rect(win))))
            .collect()
    }

    fn bring_to_front(&mut self, id: u32) {
        let ws = self.workspace_mut();
        if let Some(pos) = ws.windows.iter().position(|w| w.id == id) {
            let w = ws.windows.remove(pos);
            ws.windows.push(w);
        }
    }

    /// True while Settings shows a step of the welcome. Step 11 is not one: it shows
    /// what signing in will look like.
    fn welcoming(&self) -> bool {
        self.welcome != 0 && self.welcome != SIGN_IN_PREVIEW
    }

    /// What is on the screen for a window of `app`.
    pub(crate) fn window_title(&self, app: AppId) -> &'static str {
        match app == AppId::Settings && self.welcome_opened && self.welcoming() {
            true => "Velkommen",
            false => app.title(),
        }
    }

    /// What is done once, when what was kept from before is known: the choices, or
    /// `None` on a disk that has none. `at_start` is what [`Desktop::kept_settings`] gave
    /// when the desktop started: what has been changed since stands, the rest is taken
    /// from what was kept. A new disk, or one where the first welcome was never
    /// finished, is welcomed. Somebody who has begun to use the desktop meanwhile is
    /// left alone, and welcomed at the next start. `true` when the welcome was opened.
    pub fn start_with(&mut self, kept: Option<&str>, at_start: &str) -> bool {
        let now = self.kept_settings();
        let chosen = now != at_start;
        let due = match kept {
            Some(text) => {
                self.take_kept_settings(&kept::not_changed(text, at_start, &now));
                text.lines().any(|line| line == kept::WELCOME_DUE)
            }
            None => true,
        };
        if !due {
            return false;
        }
        self.welcome_due = true;
        let looking_at_something = self.search_open
            || self.control_open
            || self.overview_open
            || self.timetravel_open
            || self.history_open
            || self.clipboard_open
            || self.session_open
            || self.access_open
            || self.backup_open;
        let untouched = !chosen
            && !looking_at_something
            && self.workspaces.iter().all(|w| w.windows.is_empty());
        if untouched {
            self.open_app(AppId::Settings);
            self.welcome = 1;
            self.welcome_opened = true;
        }
        untouched
    }

    pub fn close_active(&mut self) {
        if let Some(id) = self.workspace().active {
            self.close_window(id);
        }
    }

    pub fn close_window(&mut self, id: u32) {
        // A welcome that is closed is over: Settings opens on its pages again.
        let settings = |w: &Window| w.id == id && w.app == AppId::Settings;
        if self.workspace_mut().windows.iter().any(settings) {
            // Closed with the welcome on screen, the first one is over.
            self.welcome_due &= !self.welcoming();
            self.welcome_opened = false;
            self.welcome = 0;
        }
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
        // As they were opened: the order they lie in changes with every step.
        let mut order: Vec<u32> = ws.windows.iter().map(|w| w.id).collect();
        order.sort_unstable();
        let cur = ws.active.and_then(|a| order.iter().position(|&id| id == a));
        let next = match cur {
            Some(cur) => (cur as i32 + dir).rem_euclid(ws.windows.len() as i32) as usize,
            None if dir >= 0 => 0,
            None => ws.windows.len() - 1,
        };
        let id = order[next];
        if let Some(win) = ws.windows.iter_mut().find(|w| w.id == id) {
            win.minimized = false;
        }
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

    /// Whether a window shows how busy the machine is, so that somebody should measure it.
    pub fn wants_stats(&self) -> bool {
        let ws = self.workspace();
        let shown = |w: &Window| w.app == AppId::Monitor && !w.minimized;
        !self.monitor_paused && ws.windows.iter().any(shown)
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
        // As many as the top bar has room for.
        let k = self.k();
        let room = clock::clock_areas(self.viewport_w, self.viewport_h)[0].x - 150 * k;
        if self.workspaces.len() as i32 >= (room / (44 * k)).clamp(1, SHOWN_WORKSPACES) {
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

    /// Centre of the backup overlay action button (0 backup, 1 verify, 2 restore).
    pub fn backup_action_center(&self, slot: usize) -> Option<(i32, i32)> {
        self.backup_open.then(|| self.page_button_center(slot))?
    }

    fn backup_rows(&self) -> usize {
        self.backup_contents.len()
    }

    /// Opens or closes the built-in backup overlay.
    pub fn toggle_backup(&mut self) {
        let open = !self.backup_open;
        self.close_overlays();
        self.backup_open = open;
        self.backup_focus = 0;
    }

    /// The user data files a backup covers: the note and the clipboard history
    /// text.
    fn backup_user_files(&self) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        // An editor in a process of its own writes its files itself: the desktop does
        // not have their text, and does not claim to keep it.
        if !self.is_hosted(AppId::Editor) {
            files.push((
                String::from("/notater.txt"),
                self.notes.current().as_bytes().to_vec(),
            ));
        }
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
        if self.is_hosted(AppId::Editor) {
            self.notify("Sikkerhetskopi", "Tekstfilene i Editor er ikke med");
        }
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
            self.editor_caret = usize::MAX;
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
        self.access_open.then(|| self.page_row_center(index))?
    }

    /// Number of apps in the access report.
    pub fn access_len(&self) -> usize {
        self.access_report.apps().len()
    }

    /// Opens or closes the app access overview.
    pub fn toggle_access(&mut self) {
        let open = !self.access_open;
        self.close_overlays();
        self.access_open = open;
        self.access_selected = 0;
    }

    /// Centre of the session overlay action button (0 save, 1 restore).
    pub fn session_action_center(&self, slot: usize) -> Option<(i32, i32)> {
        self.session_open.then(|| self.page_button_center(slot))?
    }

    /// Opens or closes the saved session overlay.
    pub fn toggle_session(&mut self) {
        let open = !self.session_open;
        self.close_overlays();
        self.session_open = open;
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
                tiling: matches!(ws.layout, LayoutMode::Tiling),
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
                calc_shown: self.calc_shown,
                wallpaper: self.wallpaper as u8,
                prefs: self.prefs.bits(),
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
            if ws.tiling {
                d.workspace_mut().layout = LayoutMode::Tiling;
            }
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
        d.settings_index = usize::from(session.ui.settings_index) % ROWS.len();
        d.app_page = hosted::page_of(ROWS[d.settings_index]);
        d.wallpaper = usize::from(session.ui.wallpaper) % look::WALLPAPERS.len();
        d.prefs = prefs::Prefs::from_bits(session.ui.prefs);
        d.files_selected = usize::from(session.ui.files_selected) % FILES.len();
        d.image_index = usize::from(session.ui.image_index) % IMAGE_NAMES.len();
        d.calc_expr = session.ui.calc_expr.clone();
        d.calc_shown = session.ui.calc_shown;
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
        // The screen, the clock and what is not part of a session stay as they are.
        let before = core::mem::replace(self, restored);
        self.viewport_w = before.viewport_w;
        self.viewport_h = before.viewport_h;
        self.wall_time = before.wall_time;
        self.saved_session = before.saved_session;
        self.backup_manifest_text = before.backup_manifest_text;
        self.backup_contents = before.backup_contents;
        self.backup_status = before.backup_status;
        self.backup_skip = before.backup_skip;
        self.system_stats = before.system_stats;
        self.input_events = before.input_events;
        // The welcome is no part of a session: where it is, and that it waits.
        self.welcome = before.welcome;
        self.welcome_due = before.welcome_due;
        self.welcome_opened = before.welcome_opened;
        // Nor are the apps in processes of their own, or what the machine can do.
        self.hosted = before.hosted;
        self.sound_card = before.sound_card;
        // A session holds no user: a restore neither unlocks nor forgets.
        self.account = before.account;
        if self.hosted.get(AppId::Images).is_some() {
            self.forget_sample_pictures();
        }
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
        self.clipboard_open.then(|| self.page_row_center(index))?
    }

    /// Centre of the clipboard overlay action button (0 paste, 1 copy, 2 clear).
    pub fn clipboard_action_center(&self, slot: usize) -> Option<(i32, i32)> {
        self.clipboard_open.then(|| self.page_button_center(slot))?
    }

    /// Number of clipboard history entries.
    pub fn clipboard_len(&self) -> usize {
        self.clipboard.len()
    }

    /// Takes the built-in sample pictures out of what the search knows of.
    pub(crate) fn forget_sample_pictures(&mut self) {
        let mut index = zelqa_search::Index::new();
        for path in SEARCH_PATHS {
            if !path.starts_with("/Bilder/") {
                index.insert(path);
            }
        }
        index.build();
        self.search_index = index;
    }

    /// Opens or closes the clipboard history overlay.
    pub fn toggle_clipboard(&mut self) {
        let open = !self.clipboard_open;
        self.close_overlays();
        self.clipboard_open = open;
        self.clipboard_selected = 0;
        self.clipboard_focus = 0;
    }

    /// Text the active app would copy into the shared clipboard.
    /// The clipboard page's buttons: paste, copy and empty.
    pub(crate) fn clipboard_act(&mut self, button: usize) {
        match button {
            0 => {
                let _ = self.paste_clipboard_selected();
            }
            1 => {
                let _ = self.copy_active_to_clipboard();
            }
            _ => {
                self.clipboard.clear_unpinned();
                let last = self.clipboard.len().saturating_sub(1);
                self.clipboard_selected = self.clipboard_selected.min(last);
            }
        }
    }

    fn copy_source_text(&self) -> Option<String> {
        let id = self.workspace().active?;
        let app = self.workspace().windows.iter().find(|w| w.id == id)?.app;
        // What an app in a process of its own has on its screen is not known here.
        if self.is_hosted(app) {
            return None;
        }
        let text = match app {
            AppId::Editor => self.editor_text.clone(),
            AppId::Terminal => self.term_input.clone(),
            AppId::Calculator => self.calc_expr.clone(),
            AppId::Files => self
                .file_entry()
                .map_or_else(String::new, |f| String::from(f.name)),
            AppId::Images => String::from(IMAGE_NAMES[self.image_index]),
            _ => String::new(),
        };
        if text.is_empty() { None } else { Some(text) }
    }

    /// Copies the active app's text to the front of the clipboard history.
    pub fn copy_active_to_clipboard(&mut self) -> bool {
        let front = self.workspace().active;
        let hosted = self
            .workspace()
            .windows
            .iter()
            .any(|w| Some(w.id) == front && self.is_hosted(w.app));
        if hosted {
            self.notify("Utklipp", "Bruk Ctrl+C og Ctrl+V inne i appen");
        }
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
        if self.is_hosted(app) {
            self.type_into(app, &text);
            return true;
        }
        let before = self.undo_snapshot();
        let pasted = match app {
            AppId::Editor => {
                let mut inserted = false;
                for ch in text.chars() {
                    if self.editor_text.len() + ch.len_utf8() > EDITOR_MAX {
                        break;
                    }
                    self.editor_insert(ch);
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
                    if is_calc_key(ch) {
                        inserted |= self.calc_type(ch);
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
        self.history_open.then(|| self.page_button_center(slot))?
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
        self.timetravel_open.then(|| self.page_row_center(index))?
    }

    /// Path of the most recent search hit that was opened, if any.
    pub fn search_last_opened(&self) -> Option<&str> {
        self.search_last_opened.as_deref()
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

    /// Centre of a visible window's title-bar control (0 minimize,
    /// 1 maximize, 2 close). Returns `None` for minimized or missing windows.
    pub fn window_control_center(&self, id: u32, slot: usize) -> Option<(i32, i32)> {
        let k = self.k();
        let (_, rect) = self
            .window_rects((self.viewport_w, self.viewport_h), k)
            .into_iter()
            .find(|(w, _)| w.id == id)?;
        Some(center(window_control_rect(rect, slot, k)))
    }

    /// The machine has a sound card that can be used.
    pub fn found_sound_card(&mut self) {
        self.sound_card = true;
    }

    /// How loud the start of the desktop is to be heard; 0 for not at all.
    pub fn start_volume(&self) -> u8 {
        if self.prefs.start_sound() {
            self.prefs.volume() as u8
        } else {
            0
        }
    }

    /// The sound that is due, as its number and how loud; asked for once. Nothing is
    /// due while a pointer button is `held`: what is dragged is heard when let go.
    pub fn take_chime(&mut self, held: bool) -> Option<(u8, u8)> {
        if held {
            return None;
        }
        let chime = self.chime.take()?;
        let volume = self.prefs.volume() as u8;
        (volume > 0).then_some((chime, volume))
    }

    pub fn notify(&mut self, title: &str, body: &str) {
        if !self.notifications_enabled {
            return;
        }
        if self.prefs.notice_sound() {
            self.chime = Some(NOTICE_CHIME);
        }
        if self.notifications.len() >= 4 {
            self.notifications.remove(0);
        }
        self.notifications.push(Notification {
            title: String::from(title),
            body: String::from(body),
            since: None,
        });
    }

    /// Tells what the time is, in seconds: a notification goes away by itself after a while.
    /// `true` when one did.
    pub fn age_notifications(&mut self, now: u64) -> bool {
        let before = self.notifications.len();
        self.notifications.retain_mut(|n| {
            let since = *n.since.get_or_insert(now);
            // A clock that is set back does not keep it for ever.
            (since..since + NOTICE_SECONDS).contains(&now)
        });
        self.notifications.len() != before
    }

    /// The card under a point; clicking it puts it away.
    pub(crate) fn notification_at(&self, x: i32, y: i32) -> Option<usize> {
        let (w, h, k) = (self.viewport_w, self.viewport_h, self.k());
        let shown = self.notifications.len().min(3);
        (0..shown).find(|&i| inside(notification_rect(i, w, h, k), x, y))
    }

    pub fn dismiss_notifications(&mut self) {
        self.notifications.clear();
    }

    /// Opens or closes the shared undo/redo history overlay.
    pub fn toggle_history(&mut self) {
        let open = !self.history_open;
        self.close_overlays();
        self.history_open = open;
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
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.files_selected,
            self.settings_index,
            self.image_index,
            self.theme.as_str(),
            u8::from(self.animations),
            u8::from(self.notifications_enabled),
            zelqa_experience::hex_encode(self.calc_expr.as_bytes()),
            u8::from(self.calc_shown),
            zelqa_experience::hex_encode(self.editor_text.as_bytes()),
            zelqa_experience::hex_encode(self.term_input.as_bytes()),
            self.wallpaper,
            self.prefs.bits()
        )
    }

    fn apply_undo_snapshot(&mut self, snapshot: &str) -> bool {
        let parts: Vec<&str> = snapshot.split('|').collect();
        // Steps saved before the smaller choices have one part less.
        if parts.len() != 11 && parts.len() != 12 {
            return false;
        }
        let parse_index = |text: &str, max: usize| -> Option<usize> {
            text.parse::<usize>().ok().filter(|value| *value < max)
        };
        let Some(files) = parse_index(parts[0], FILES.len()) else {
            return false;
        };
        let Some(settings) = parse_index(parts[1], ROWS.len()) else {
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
        let calc_shown = match parts[7] {
            "0" => false,
            "1" => true,
            _ => return false,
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
        if editor.len() > EDITOR_MAX || calc_expr.len() > 32 || term.len() > 64 {
            return false;
        }
        self.wallpaper = wallpaper;
        if let Some(bits) = parts.get(11).and_then(|p| p.parse().ok()) {
            let mut prefs = prefs::Prefs::from_bits(bits);
            // How loud it is now stays: Undo never holds it, so it takes nothing back.
            prefs.set_volume(self.prefs.volume());
            self.set_prefs(prefs);
        }
        if self.files_selected != files {
            self.files_place = 0;
        }
        self.files_selected = files;
        self.settings_index = settings;
        self.image_index = image;
        self.theme = theme;
        self.animations = animations;
        self.notifications_enabled = notifications;
        self.calc_expr = calc_expr;
        self.calc_shown = calc_shown;
        if self.editor_text != editor {
            // After what came back or went away.
            let same = self.editor_text.chars().rev().zip(editor.chars().rev());
            let tail: usize = same
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum();
            self.editor_caret = editor.len() - tail;
            self.editor_text = editor;
        }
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
        // An editor in a process of its own keeps the versions of its files itself; the
        // desktop has none to show.
        if self.is_hosted(AppId::Editor) {
            self.close_overlays();
            self.open_app(AppId::Editor);
            self.notify("Tidsreise", "Tidligere versjoner ligger under «Versjoner»");
            return;
        }
        let open = !self.timetravel_open;
        self.close_overlays();
        self.timetravel_open = open;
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
        if self.is_hosted(AppId::Editor) {
            self.timetravel_open = false;
            self.open_app(AppId::Editor);
            self.notify("Tidsreise", "Se «Versjoner» i Editor");
            return;
        }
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
        self.editor_caret = usize::MAX;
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
        let open = !self.search_open;
        self.close_overlays();
        self.search_open = open;
        self.search_query.clear();
        self.search_selected = 0;
        self.search_app = None;
    }

    /// Opens a search hit in the app that owns it: Files for folders and root
    /// files, Images for the image scenes under `/Bilder`.
    fn open_search_path(&mut self, path: &str) {
        let name = zelqa_search::file_name(path);
        if let Some(pos) = FILES.iter().position(|f| f.name == name) {
            self.open_app(AppId::Files);
            self.files_place = 0;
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

    fn app_key(&mut self, app: AppId, key: Key) -> bool {
        if self.is_hosted(app) {
            self.app_gets_key(app, key);
            return false;
        }
        let before = self.undo_snapshot();
        let changed = self.app_key_inner(app, key);
        if app == AppId::Editor {
            self.follow_caret();
        }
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

    /// The caret in the editor, always between two letters of the text there is now.
    fn editor_at(&self) -> usize {
        let mut at = self.editor_caret.min(self.editor_text.len());
        while !self.editor_text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn editor_insert(&mut self, c: char) {
        let at = self.editor_at();
        self.editor_text.insert(at, c);
        self.editor_caret = at + c.len_utf8();
    }

    /// The keys that move the caret or remove a letter beside it.
    fn editor_move(&mut self, key: Key) -> bool {
        let at = self.editor_at();
        let column = self.editor_column.take();
        let text = &self.editor_text;
        let before = text[..at].chars().next_back().map(|c| at - c.len_utf8());
        let after = text[at..].chars().next().map(|c| at + c.len_utf8());
        let to = match key {
            Key::Left => before,
            Key::Right => after,
            Key::Backspace => {
                let Some(before) = before else {
                    return false;
                };
                self.editor_text.remove(before);
                self.editor_caret = before;
                return true;
            }
            Key::Delete => {
                if after.is_none() {
                    return false;
                }
                self.editor_text.remove(at);
                self.editor_caret = at;
                return true;
            }
            Key::Up | Key::Down | Key::Home | Key::End => {
                let Some(view) = self.editor_view() else {
                    return false;
                };
                let row = view.row(at);
                match key {
                    Key::Home => Some(view.lines[row].0),
                    Key::End => Some(view.end_of(text, row)),
                    key => {
                        let column = column.unwrap_or_else(|| view.column_of(text, at));
                        self.editor_column = Some(column);
                        view.beside(text, at, column, key == Key::Down)
                    }
                }
            }
            _ => None,
        };
        if let Some(to) = to {
            self.editor_caret = to;
        }
        to.is_some_and(|to| to != at)
    }

    /// Scrolls the editor no further than it takes to show the caret.
    fn follow_caret(&mut self) {
        if let Some(view) = self.editor_view() {
            self.editor_first = view.first;
        }
    }

    /// How the text lies in the editor's window, when that is the active one.
    fn editor_view(&self) -> Option<CodeView> {
        let k = self.k();
        let active = self.workspace().active;
        let (_, r) = self
            .window_rects((self.viewport_w, self.viewport_h), k)
            .into_iter()
            .find(|(w, _)| Some(w.id) == active && w.app == AppId::Editor)?;
        Some(CodeView::new(
            &self.editor_text,
            self.editor_at(),
            self.editor_first,
            window_content(r, k),
            k,
        ))
    }

    /// The file or folder that is chosen in Files.
    fn file_entry(&self) -> Option<FileEntry> {
        files_in(self.files_place).get(self.files_selected).copied()
    }

    fn go_to_place(&mut self, place: usize) {
        self.files_place = place;
        self.files_selected = 0;
    }

    /// Opens what is chosen in Files: a folder here, a file in the app for it.
    fn open_file(&mut self) {
        let Some(entry) = self.file_entry() else {
            return;
        };
        let stem = entry.name.split('.').next().unwrap_or("");
        if let Some(place) = PLACES.iter().position(|&p| p == entry.name) {
            self.go_to_place(place);
        } else if let Some(i) = IMAGE_NAMES.iter().position(|&n| n == stem) {
            self.image_index = i;
            self.open_app(AppId::Images);
        } else if entry.name == "notater.txt" {
            if self.editor_text.is_empty() {
                self.editor_text = String::from(self.notes.current());
                self.editor_caret = usize::MAX;
            }
            self.open_app(AppId::Editor);
        } else {
            self.notify("Filer", &format!("Fant ingen app for {}", entry.name));
        }
    }

    /// A click in Files: a place in the sidebar, or a row. A click on the chosen row opens it.
    fn files_pointer(&mut self, r: Rect, x: i32, y: i32, k: i32) {
        if let Some(side) = files_columns(r, k).sidebar {
            let hit = (0..PLACES.len()).find(|&i| inside(files_place_rect(r, i, side, k), x, y));
            if let Some(place) = hit {
                self.go_to_place(place);
                return;
            }
        }
        let rows = files_in(self.files_place).len();
        if let Some(row) = (0..rows).find(|&i| inside(files_row_rect(r, i, k), x, y)) {
            if self.files_selected == row {
                self.open_file();
            } else {
                self.files_selected = row;
            }
        }
    }

    /// One more key in the sum. After an answer a digit starts a new sum, and a sign goes on
    /// with the answer.
    fn calc_type(&mut self, c: char) -> bool {
        if self.calc_shown {
            let answer = self.calc_result();
            let goes_on =
                "+-*/%".contains(c) && answer.starts_with(|c: char| c == '-' || c.is_ascii_digit());
            self.calc_expr = if goes_on { answer } else { String::new() };
            self.calc_shown = false;
        }
        if self.calc_expr.len() < 32 {
            self.calc_expr.push(if c == '.' { ',' } else { c });
        }
        true
    }

    /// What the calculator shows under the sum.
    fn calc_result(&self) -> String {
        if !self.calc_shown {
            return String::from("0");
        }
        finder::calculate(&self.calc_expr).unwrap_or_else(|| String::from("Går ikke"))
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
                Key::Char(c)
                    if !c.is_control() && self.editor_text.len() + c.len_utf8() <= EDITOR_MAX =>
                {
                    self.editor_insert(c);
                    true
                }
                Key::Enter if self.editor_text.len() < EDITOR_MAX => {
                    self.editor_insert('\n');
                    true
                }
                Key::Escape => self.save_note_from_editor(),
                Key::Char(_) | Key::Enter => {
                    self.notify("Editor", "Teksten er så lang som den kan bli");
                    true
                }
                key => self.editor_move(key),
            },
            AppId::Files => match key {
                Key::Down => {
                    if self.files_selected + 1 < files_in(self.files_place).len() {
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
                    self.open_file();
                    true
                }
                Key::Backspace if self.files_place != 0 => {
                    self.go_to_place(0);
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
                Key::Char(c) if is_calc_key(c) => self.calc_type(c),
                Key::Char('c' | 'C') | Key::Escape => {
                    self.calc_expr.clear();
                    self.calc_shown = false;
                    true
                }
                Key::Backspace => {
                    self.calc_shown = false;
                    self.calc_expr.pop().is_some()
                }
                Key::Enter | Key::Char('=') => {
                    self.calc_shown = !self.calc_expr.is_empty();
                    true
                }
                _ => false,
            },
            AppId::Settings => match key {
                Key::Down => {
                    self.settings_index = (self.settings_index + 1) % ROWS.len();
                    true
                }
                Key::Up => {
                    self.settings_index = (self.settings_index + ROWS.len() - 1) % ROWS.len();
                    true
                }
                Key::Enter | Key::Space => {
                    self.change_setting(ROWS[self.settings_index]);
                    true
                }
                Key::Left | Key::Right if ROWS[self.settings_index] == Row::Wallpaper => {
                    let count = look::WALLPAPERS.len();
                    let step = if key == Key::Right { 1 } else { count - 1 };
                    self.wallpaper = (self.wallpaper + step) % count;
                    true
                }
                _ => false,
            },
            AppId::Browser => self.browser_key(key),
        }
    }

    /// Flips the switch on settings row `row`, steps to the next wallpaper or opens the row's panel.
    fn change_setting(&mut self, row: Row) {
        match row {
            Row::DarkTheme => self.theme = self.theme.toggled(),
            Row::Motion => self.animations = !self.animations,
            Row::Notices => self.notifications_enabled = !self.notifications_enabled,
            Row::Wallpaper => self.wallpaper = (self.wallpaper + 1) % look::WALLPAPERS.len(),
            Row::Tiling => self.toggle_tiling(),
            Row::Backup => self.toggle_backup(),
            Row::Access => self.toggle_access(),
            Row::Session => self.toggle_session(),
            Row::History => self.toggle_history(),
        }
    }

    /// The same from a click, which Undo can take back.
    /// Remembers `before` so that Undo can go back to it.
    pub(crate) fn record_setting(&mut self, before: &str) {
        self.undo_stack.record(before);
        self.history_last_action = String::from("settings");
    }

    pub(crate) fn change_setting_undoable(&mut self, row: Row) {
        let before = self.undo_snapshot();
        self.change_setting(row);
        if self.undo_snapshot() != before {
            self.undo_stack.record(&before);
            self.history_last_action = String::from("settings");
        }
    }

    /// How the pointer is to look, for [`draw_pointer_as`].
    pub fn pointer_look(&self) -> u32 {
        self.prefs.arrow() | self.prefs.size() << 1 | (self.k() as u32) << 3
    }

    /// Index into [`look::WALLPAPERS`] of the chosen background.
    pub fn wallpaper(&self) -> usize {
        self.wallpaper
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

    /// How things look now: the theme, with high contrast when that is chosen.
    pub(crate) fn appearance(&self) -> zelqa_design::Appearance {
        self.theme.appearance().with_contrast(self.prefs.contrast())
    }

    fn browser_page_palette(&self) -> &'static Palette {
        // Pages bring their own light colours, so their fields are light in both themes.
        Theme::Light.appearance().palette()
    }

    /// Size of the page's part of the browser window, in CSS pixels.
    fn browser_view(&self) -> (i32, i32) {
        let k = self.k();
        let rects = self.window_rects((self.viewport_w, self.viewport_h), k);
        let Some(&(_, r)) = rects.iter().find(|(w, _)| w.app == AppId::Browser) else {
            return (760, 480);
        };
        let r = window_content(r, k);
        ((r.w / k).max(1), (r.h / k - BROWSER_BAR).max(1))
    }

    /// Moves the page up or down. False when it is already as far as it goes.
    fn browser_scroll(&mut self, by: i32) -> bool {
        let (w, h) = self.browser_view();
        let page = self.browser_layout(w, self.browser_page_palette()).height;
        let to = (self.browser.scroll + by).clamp(0, (page - h).max(0));
        let moved = to != self.browser.scroll;
        self.browser.scroll = to;
        moved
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
        // Bring it into view, with a little of what is around it.
        let (w, h) = self.browser_view();
        let layout = self.browser_layout(w, self.browser_page_palette());
        let at = layout
            .interactive
            .iter()
            .find(|i| Self::browser_focus_key(&i.action) == keys[next])
            .map(|i| (i.rect.y, i.rect.y + i.rect.h));
        if let Some((top, bottom)) = at {
            let scroll = self.browser.scroll;
            if top < scroll {
                self.browser_scroll(top - 24 - scroll);
            } else if bottom > scroll + h {
                self.browser_scroll(bottom + 24 - scroll - h);
            }
        }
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
            Key::Left | Key::Right | Key::Home | Key::End | Key::Delete => {
                let Some(id) = self.browser_focused_is_text() else {
                    return false;
                };
                let form = &mut self.browser.form;
                match key {
                    Key::Left => form.step(&id, false),
                    Key::Right => form.step(&id, true),
                    Key::Home => form.jump(&id, false),
                    Key::End => form.jump(&id, true),
                    _ => form.remove_after(&id),
                }
            }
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
            Key::Down => self.browser_scroll(60),
            Key::Up => self.browser_scroll(-60),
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
        let content = window_content(r, k);
        if !inside(content, x, y) {
            return false;
        }
        let tb_h = BROWSER_BAR * k;
        let [back, fwd] = browser_arrows(content, k);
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
        let layout = self.browser_layout(page_rect.w / k, palette);
        if x >= page_rect.x + page_rect.w - 14 * k && layout.height > page_rect.h / k {
            // A click on the scroll bar goes to that place in the page.
            let middle = (y - page_rect.y) * layout.height / page_rect.h - page_rect.h / k / 2;
            self.browser_scroll(middle - self.browser.scroll);
            return true;
        }
        let lx = (x - page_rect.x) / k;
        let ly = (y - page_rect.y) / k + self.browser.scroll;
        if let Some(item) = zelqa_browser::layout::hit_test(&layout, lx, ly) {
            let action = item.action.clone();
            if let zelqa_browser::layout::Action::TextInput { id } = &action {
                let form = &self.browser.form;
                let slide = if form.focus.as_deref() == Some(id) {
                    zelqa_browser::render::field_slide(form, id, item.rect.w)
                } else {
                    0
                };
                let at = zelqa_browser::render::field_at(form.value(id), slide, lx - item.rect.x);
                self.browser.form.put_caret(id, at);
                self.browser.form.hold_slide(slide);
            }
            self.browser.form.focus = Some(Self::browser_focus_key(&action));
            self.browser_activate_action(&action);
        } else {
            self.browser.form.focus = None;
        }
        true
    }

    fn draw_browser(&self, c: &mut Canvas<'_>, (r, k): (Rect, i32), typing: bool, p: &Palette) {
        let tb_h = BROWSER_BAR * k;
        let [back, fwd] = browser_arrows(r, k);
        let can_back = self.browser.hist_pos > 0;
        let can_fwd = self.browser.hist_pos + 1 < self.browser.history.len();
        for (face, icon, enabled) in [
            (back, LineIcon::Back, can_back),
            (fwd, LineIcon::Forward, can_fwd),
        ] {
            let ink = if enabled {
                look::metal(c, p, face, face.h / 2, false, k)
            } else {
                c.fill_round_rect(face, face.h / 2, p.slot, 60);
                p.text_muted
            };
            line_icons::draw(c, icon, face, 15 * k, ink);
        }
        let x = fwd.x + fwd.w + 10 * k;
        let addr = Rect::new(x, r.y, (r.x + r.w - x).max(0), 30 * k);
        c.fill_round_rect(addr, 10 * k, p.background_bottom, 170);
        let caption = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        let regular = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        let title = self.browser.page().title;
        let url = format!("zelqa://{}", self.browser.page);
        let y = addr.y + 20 * k;
        // The name first; the address gets what is left, if that is enough to read.
        let title = fit(title, caption, addr.w - 28 * k);
        draw_text(c, &title, addr.x + 14 * k, y, caption, p.text);
        let after = addr.x + 26 * k + text_w(&title, caption);
        let left = addr.x + addr.w - 14 * k - after;
        if left > 60 * k {
            draw_text(
                c,
                &fit(&url, regular, left),
                after,
                y,
                regular,
                p.text_muted,
            );
        }
        let page_rect = Rect::new(r.x, r.y + tb_h, r.w, r.h - tb_h);
        if page_rect.w <= 0 || page_rect.h <= 0 {
            return;
        }
        let page_palette = self.browser_page_palette();
        let layout = self.browser_layout(page_rect.w / k, page_palette);
        // A page shorter than the window goes on in its own colour.
        let background = match layout.paints.first() {
            Some(zelqa_browser::layout::Paint::Panel {
                rect,
                color: Some(color),
                ..
            }) if rect.w >= page_rect.w / k => *color,
            _ => p.surface_raised,
        };
        let field = zelqa_browser::render::paint_at(
            c,
            &layout,
            page_palette,
            background,
            ((page_rect.x, page_rect.y - self.browser.scroll * k), k),
            zelqa_browser::layout::PxRect::new(page_rect.x, page_rect.y, page_rect.w, page_rect.h),
            zelqa_browser::pages::image,
        );
        if let Some(caret) = field.filter(|_| typing) {
            self.note_caret(caret, page_palette.accent);
        }
        // What the keyboard is on is marked: a link or a button shows nothing by itself.
        // A field shows it already, with its edge and caret.
        let marked = self.keyboard && self.browser_focused_is_text().is_none();
        let focused = self.browser.form.focus.as_ref().filter(|_| marked);
        let at = focused.and_then(|focus| {
            let mut all = layout.interactive.iter();
            all.find(|i| &Self::browser_focus_key(&i.action) == focus)
        });
        if let Some(item) = at {
            let r = Rect::new(
                page_rect.x + item.rect.x * k,
                page_rect.y + (item.rect.y - self.browser.scroll) * k,
                item.rect.w * k,
                item.rect.h * k,
            );
            c.within(page_rect, |c| look::ring(c, p, r, 4 * k, k));
        }
        let view = page_rect.h / k;
        if layout.height > view {
            // Where in the page this is.
            let track = page_rect.h - 8 * k;
            let bar = Rect::new(
                page_rect.x + page_rect.w - 9 * k,
                page_rect.y + 4 * k + track * self.browser.scroll / layout.height,
                5 * k,
                (track * view / layout.height).max(20 * k),
            );
            c.fill_round_rect(bar, 2 * k, page_palette.text_muted, 150);
        }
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
            "tid" => {
                let now = self.wall_time.as_ref();
                let line = now.map(|(time, date, _)| format!("{time}  {date}"));
                self.term_lines
                    .push(line.unwrap_or_else(|| String::from("maskinen har ingen klokke")));
            }
            _ => self.term_lines.push(format!("ukjent kommando: {cmd}")),
        }
    }

    /// Delivers one key. Tab/Backtab cycle window focus; Escape closes the
    /// palette or clears a calculator entry; other keys go to the active app.
    pub fn handle(&mut self, key: Key) -> bool {
        self.input_events = self.input_events.saturating_add(1);
        self.keyboard = true;
        if self.locked() {
            // Every key is for the sign-in screen: none is a shortcut.
            if self.workspace().windows.is_empty() {
                self.show_sign_in();
            }
            let (shift, _) = self.hosted.held_keys;
            self.hosted.queue.push(hosted::AppEvent::Key {
                app: AppId::Settings,
                key,
                shift,
                ctrl: false,
            });
            return true;
        }
        if self.shortcut_of_the_desktop(key) {
            return true;
        }
        // Tab moves along a page's buttons, as the arrows do.
        let key = match key {
            Key::Tab if self.page_open() => Key::Right,
            Key::Backtab if self.page_open() => Key::Left,
            key => key,
        };
        if key == Key::Find {
            self.toggle_search();
            return true;
        }
        if self.control_open {
            self.control_key(key);
            return true;
        }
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
                Key::Left => self.clipboard_focus = (self.clipboard_focus + 2) % 3,
                Key::Right => self.clipboard_focus = (self.clipboard_focus + 1) % 3,
                Key::Enter => self.clipboard_act(self.clipboard_focus),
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
            if self.finder_app_key(key) {
                return true;
            }
            match key {
                Key::Escape => self.search_open = false,
                Key::Down => {
                    let n = self.finder_results().len();
                    if n > 0 {
                        self.search_selected = (self.search_selected + 1) % n;
                    }
                }
                Key::Up => {
                    let n = self.finder_results().len();
                    if n > 0 {
                        self.search_selected = (self.search_selected + n - 1) % n;
                    }
                }
                Key::Enter => self.open_search_selected(),
                Key::Backspace => {
                    self.search_query.pop();
                    self.search_selected = 0;
                }
                Key::Char(c) if !c.is_control() && self.search_query.chars().count() < 48 => {
                    self.search_query.push(c);
                    self.search_selected = 0;
                }
                Key::Space
                    if !self.search_query.is_empty() && self.search_query.chars().count() < 48 =>
                {
                    self.search_query.push(' ');
                }
                _ => {}
            }
            return true;
        }
        // A minimized window can be the active one, to be brought back; it hears nothing.
        let seen = |id: &u32| {
            let windows = &self.workspace().windows;
            windows.iter().any(|w| w.id == *id && !w.minimized)
        };
        let Some(id) = self.workspace().active.filter(seen) else {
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
        // An app with a process of its own has keys of its own: Tab completes a name in
        // the terminal and goes from button to button. With Ctrl it changes window.
        let kept = self.is_hosted(app) && !self.hosted.held_keys.1;
        if kept && matches!(key, Key::Tab | Key::Backtab) {
            return self.app_key(app, key);
        }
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
        // Where text is typed, the space bar types a space.
        let key = match (app, key) {
            (AppId::Terminal | AppId::Editor, Key::Space) => Key::Char(' '),
            (_, key) => key,
        };
        self.app_key(app, key)
    }

    /// Delivers one left-button pointer click at viewport coordinates.
    /// Hit areas match the drawn panel, dock, window title bars and palette.
    pub fn handle_pointer(&mut self, x: i32, y: i32) -> bool {
        self.dragging = None;
        self.input_events = self.input_events.saturating_add(1);
        self.keyboard = false;
        let (w, h) = (self.viewport_w, self.viewport_h);
        let k = self.k();
        if self.locked() {
            let rects = self.window_rects((w, h), k);
            let on = rects.iter().any(|(_, r)| inside(hosted::body(*r, k), x, y));
            if on {
                self.app_press(AppId::Settings, (x, y));
            }
            return true;
        }
        if self.overview_open && y >= panel_h(k) {
            self.overview_pointer(x, y);
            return true;
        }
        // The top bar's icons answer whatever panel is open.
        if inside(control::search_button_rect(w, k), x, y) {
            self.toggle_search();
            return true;
        }
        if inside(control::control_button_rect(w, k), x, y) {
            self.toggle_control();
            return true;
        }
        if let Some(i) = self.notification_at(x, y) {
            // Card 0 is the newest.
            self.notifications.remove(self.notifications.len() - 1 - i);
            return true;
        }
        if self.control_open {
            self.control_pointer(x, y);
            return true;
        }
        if self.page_pointer(x, y) {
            return true;
        }
        if self.search_open {
            self.finder_pointer(x, y);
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
        let visible: Vec<(u32, Rect)> = self
            .window_rects((w, h), k)
            .into_iter()
            .map(|(win, r)| (win.id, r))
            .collect();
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
                && self.is_hosted(app)
                && inside(hosted::body(r, k), x, y)
            {
                self.workspace_mut().active = Some(id);
                self.bring_to_front(id);
                self.app_press(app, (x, y));
                return true;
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
                // What is typed next goes where the click was.
                self.workspace_mut().active = Some(id);
                self.bring_to_front(id);
                return true;
            }
            let content = window_content(r, k);
            let calculator = self
                .workspace()
                .windows
                .iter()
                .any(|w| w.id == id && w.app == AppId::Calculator);
            let key = (0..CALC_KEYS.len())
                .find(|&i| calculator && inside(calc_key_rect(content, i, k), x, y));
            if let Some(key) = key {
                self.workspace_mut().active = Some(id);
                self.bring_to_front(id);
                return self.app_key(
                    AppId::Calculator,
                    match CALC_KEYS[key] {
                        '=' => Key::Enter,
                        c => Key::Char(c),
                    },
                );
            }
            let settings = self
                .workspace()
                .windows
                .iter()
                .any(|w| w.id == id && w.app == AppId::Settings);
            let row = (0..ROWS.len()).find(|&i| {
                let row = settings_row_rect(content, i, k);
                settings
                    && inside(content, x, y.min(content.y + content.h - 1))
                    && inside(row, x, y)
            });
            if let Some(row) = row {
                self.workspace_mut().active = Some(id);
                self.bring_to_front(id);
                self.settings_index = row;
                if let Some(choice) = settings::thumb_at(content, x, y, k) {
                    self.pick_wallpaper(choice);
                    return true;
                }
                // Where the pictures are shown, a click beside them only chooses the row.
                if ROWS[row] == Row::Wallpaper && settings::shows_pictures(content, k) {
                    return true;
                }
                self.change_setting_undoable(ROWS[row]);
                return true;
            }
            let still_open = self
                .workspace()
                .windows
                .iter()
                .any(|w| w.id == id && !w.minimized);
            if still_open {
                let files = self
                    .workspace()
                    .windows
                    .iter()
                    .any(|w| w.id == id && w.app == AppId::Files);
                // The place in the text is found in the picture that was clicked.
                let editor = self
                    .workspace()
                    .windows
                    .iter()
                    .any(|w| w.id == id && w.app == AppId::Editor);
                if editor && y >= r.y + TITLE_H * k {
                    let at = self.editor_at();
                    let view = CodeView::new(&self.editor_text, at, self.editor_first, content, k);
                    self.editor_caret = view.at(&self.editor_text, x, y);
                    self.editor_first = view.first;
                    self.editor_column = None;
                }
                // A press on the title takes hold of the window.
                self.dragging = (y < r.y + TITLE_H * k).then_some((id, x - r.x, y - r.y));
                self.workspace_mut().active = Some(id);
                self.bring_to_front(id);
                if files && inside(content, x, y) {
                    self.files_pointer(content, x, y, k);
                }
                return true;
            }
        }
        // The icon column lies under the windows.
        let icons = self.prefs.icons().then_some(COLUMN);
        for (i, app) in icons.into_iter().flatten().enumerate() {
            if inside(column_rect(i, k), x, y) {
                self.open_app(app);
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
            "desktop theme={} workspace={} of={} layout={} active={} notifications={}",
            self.theme.as_str(),
            ws.name,
            self.workspaces.len(),
            ws.layout.as_str(),
            active,
            self.notifications.len()
        ));
        out.push(format!(
            "panel brand=\"ZELQA\" workspace=\"{}\" clock=\"{}\"",
            ws.name,
            self.wall_time
                .as_ref()
                .map_or("", |(time, ..)| time.as_str())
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
            if !w.minimized {
                out.extend(self.app_elements(w.app));
            }
        }
        self.control_a11y(&mut out);
        self.finder_a11y(&mut out);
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
                files_in(self.files_place).len(),
                self.file_entry().map_or("-", |f| f.name),
                self.file_entry().map_or("-", |f| f.kind)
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
                self.calc_expr,
                self.calc_result()
            )),
            "settings" => out.push(format!(
                "app app=settings index={} row=\"{}\" theme={} animations={} notifications={} wallpaper={}",
                self.settings_index,
                ROWS[self.settings_index].name(),
                self.theme.as_str(),
                self.animations,
                self.notifications_enabled,
                look::WALLPAPERS[self.wallpaper].0
            )),
            "browser" => {
                let palette = self.appearance().palette();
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

    /// The sign-in screen: the wallpaper and the one window, with nothing to close it.
    fn draw_locked(&self, c: &mut Canvas<'_>) {
        let k = self.k();
        let p = self.appearance().palette();
        for (_, r) in self.window_rects((c.width(), c.height()), k) {
            look::glass(c, p, r, 14 * k, k);
            c.fill_round_rect(r, 14 * k, p.background_bottom, 225);
            self.draw_hosted(c, AppId::Settings, r, k);
        }
    }

    /// The icon column and the big clock, under the windows.
    fn draw_backdrop(&self, c: &mut Canvas<'_>, k: i32) {
        // The wallpaper is the same in both themes, so what is written on it is too.
        let p = Theme::Dark
            .appearance()
            .with_contrast(self.prefs.contrast())
            .palette();
        let icons = self.prefs.icons().then_some(COLUMN);
        for (i, app) in icons.into_iter().flatten().enumerate() {
            let r = column_rect(i, k);
            look::app_icon(c, p, app, r, k);
            let st = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
            let tw = text_w(app.title(), st);
            let x = r.x + (r.w - tw) / 2;
            look::text_on_wallpaper(c, p, app.title(), (x, r.y + r.h + 17 * k), st, k);
        }
        if self.prefs.clock() {
            self.draw_big_clock(c, k, p);
        }
    }

    fn draw_bar(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let (w, h) = (c.width(), c.height());
        let panel_h = panel_h(k);
        // Top panel: glass with the chrome line under it.
        look::glass(c, p, Rect::new(0, 0, w, panel_h), 0, k);
        c.fill_round_rect(Rect::new(0, 0, w, panel_h), 0, p.background_bottom, 90);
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
            let small = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
            if active {
                let pill = Rect::new(x, 8 * k, bw, panel_h - 16 * k);
                c.fill_round_rect(pill, 8 * k, p.accent, 60);
                zelqa_look::chosen(c, p, pill, 8 * k, k);
            }
            let ink = if active { p.text } else { p.text_muted };
            let at = x + (bw - text_w(&label, small)) / 2;
            draw_text(c, &label, at, (panel_h + 10 * k) / 2, small, ink);
            x += bw + 6 * k;
        }
        let plus = new_workspace_button_rect(self.workspaces.len(), k);
        let (px, py) = ((plus.x + plus.w / 2) * 256, (plus.y + plus.h / 2) * 256);
        let arm = 5 * 256 * k;
        for line in [
            [(px - arm, py), (px + arm, py)],
            [(px, py - arm), (px, py + arm)],
        ] {
            c.stroke(&line, 3 * 256 * k / 2, p.text_muted, 255);
        }
        // What has the keyboard now, after a thin divider.
        let divider = Rect::new(plus.x + plus.w + 8 * k, 12 * k, k, panel_h - 24 * k);
        let front = self.workspace();
        let name = front
            .active
            .and_then(|id| front.windows.iter().find(|w| w.id == id))
            .map_or("Skrivebord", |w| self.window_title(w.app));
        let small = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        let at = divider.x + 14 * k;
        // The clock keeps its place; the name gives way.
        if at + text_w(name, small) < clock::clock_areas(w, h)[0].x {
            zelqa_look::hair(c, p, divider, 60);
            draw_text(c, name, at, (panel_h + 10 * k) / 2, small, p.text);
        }
        self.draw_bar_buttons(c, k, p);
        self.draw_bar_clock(c, k, p);
    }

    /// All windows but the front one. A window's glass shows `empty`, the desktop without
    /// windows, and not the windows under it: their buttons and text would only be smudges
    /// behind its own.
    fn draw_windows_behind(&self, c: &mut Canvas<'_>, empty: Option<&[u32]>, k: i32, p: &Palette) {
        let rects = self.window_rects((c.width(), c.height()), k);
        if let Some((_, behind)) = rects.split_last() {
            for &(win, r) in behind {
                self.draw_window(c, win, (r, empty), k, p);
                self.draw_content(c, win, r, k, p);
            }
        }
    }

    /// The front window without what is in it.
    fn draw_front_frame(&self, c: &mut Canvas<'_>, empty: Option<&[u32]>, k: i32, p: &Palette) {
        let rects = self.window_rects((c.width(), c.height()), k);
        if let Some(&(win, r)) = rects.last() {
            self.draw_window(c, win, (r, empty), k, p);
        }
    }

    fn draw_dock(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let (w, h) = (c.width(), c.height());
        let ws = self.workspace();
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
            look::app_icon(c, p, app, r, k);
            // A dot under what is open, and a bar under what has the keyboard.
            if ws.windows.iter().any(|w| w.app == app) {
                let half = if active_app == Some(app) {
                    8 * k
                } else {
                    2 * k
                };
                let y = r.y + r.h + 3 * k;
                let lamp = Rect::new(r.x + r.w / 2 - half, y, 2 * half, 3 * k);
                c.fill_round_rect(lamp, 2 * k, p.accent_strong, 255);
            }
        }
    }

    /// Notification cards, bottom right over the dock: the newest lowest, and clear of the
    /// windows' titles and buttons.
    fn draw_notifications(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let (w, h) = (c.width(), c.height());
        for (i, n) in self.notifications.iter().rev().take(3).enumerate() {
            let card = notification_rect(i, w, h, k);
            look::shadow(c, p, card, radius::LARGE as i32 * k, (6 * k, 14 * k), 110);
            look::glass(c, p, card, radius::LARGE as i32 * k, k);
            let bar = Rect::new(card.x + 10 * k, card.y + 12 * k, 3 * k, card.h - 24 * k);
            c.fill_round_rect(bar, k, p.accent, 255);
            let x = card.x + 22 * k;
            let bold = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
            let room = card.x + card.w - 14 * k - x;
            draw_text(
                c,
                &fit(&n.title, bold, room),
                x,
                card.y + 21 * k,
                bold,
                p.text,
            );
            let regular = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
            draw_text(
                c,
                &fit(&n.body, regular, room),
                x,
                card.y + 39 * k,
                regular,
                p.text,
            );
        }
    }

    fn draw_window(
        &self,
        c: &mut Canvas<'_>,
        win: &Window,
        (r, empty): (Rect, Option<&[u32]>),
        k: i32,
        p: &Palette,
    ) {
        let focused = self.workspace().active == Some(win.id);
        let round = 14 * k;
        // Two soft layers: one that lifts the edge and one that falls far below.
        let (far, alpha) = if focused {
            ((18 * k, 48 * k), 120)
        } else {
            ((12 * k, 32 * k), 90)
        };
        look::shadow(c, p, r, round, far, alpha);
        look::shadow(c, p, r, round, (2 * k, 6 * k), 100);
        look::glass_over(c, p, r, round, empty, k);
        let bar_h = TITLE_H * k;
        // The title bar lets a little of the wallpaper through, and is near enough the
        // content under it that the window is one thing.
        c.within(Rect::new(r.x, r.y, r.w, bar_h), |c| {
            c.fill_round_rect(r, round, p.surface, 190);
        });
        look::well(
            c,
            p,
            Rect::new(r.x + k, r.y + bar_h, r.w - 2 * k, r.h - bar_h - k),
            round - k,
        );
        let edge = Rect::new(r.x + k, r.y + bar_h, r.w - 2 * k, k);
        zelqa_look::hair(c, p, edge, 36);
        let title = self.window_title(win.app);
        draw_text(
            c,
            title,
            r.x + 16 * k,
            r.y + 26 * k,
            style(ts::CAPTION + 2, ts::WEIGHT_BOLD, k),
            if focused { p.text } else { p.text_muted },
        );
        // Window controls: minimize, maximize, close.
        for slot in 0..3 {
            let b = window_control_rect(r, slot, k);
            // The rectangle takes the click; the button itself is smaller.
            let face = Rect::new(b.x + 5 * k, b.y + 5 * k, b.w - 10 * k, b.h - 10 * k);
            look::window_button(c, slot, face);
        }
        // High contrast: a signal edge just outside says which window is typed in.
        if focused {
            let around = Rect::new(r.x - 2 * k, r.y - 2 * k, r.w + 4 * k, r.h + 4 * k);
            zelqa_look::chosen(c, p, around, round + 2 * k, k);
        }
    }

    fn draw_content(&self, c: &mut Canvas<'_>, win: &Window, r: Rect, k: i32, p: &Palette) {
        // Panels and the search field take the keyboard from the window.
        let typing = self.workspace().active == Some(win.id) && self.typing();
        // Whatever an app draws, it stays inside its own window.
        let bar = TITLE_H * k;
        let body = Rect::new(r.x + k, r.y + bar, r.w - 2 * k, r.h - bar - k);
        c.within(body, |c| {
            if self.is_hosted(win.app) {
                self.draw_hosted(c, win.app, body, k);
            } else {
                self.draw_app(c, win.app, (window_content(r, k), k), typing, p);
            }
        });
        let caret = self.caret.get().filter(|_| typing).map(|caret| caret.rect);
        if caret.is_some_and(|at| !inside(body, at.x, at.y) || !inside(body, at.x, at.y + at.h)) {
            self.caret.set(None);
        }
    }

    /// Text in letters of equal width, broken where the window ends. `at` is where the caret
    /// is, and `ink` gives the colour of the text that starts at a byte.
    fn draw_code(
        &self,
        c: &mut Canvas<'_>,
        (r, k): (Rect, i32),
        (text, at, first): (&str, usize, usize),
        ink: impl Fn(usize) -> Color,
        caret: Option<Color>,
    ) {
        let view = CodeView::new(text, at, first, r, k);
        let mono = TextFace::new(Family::Mono, false).stack();
        let shown = view.lines.iter().enumerate().skip(view.first);
        for (row, &(from, to)) in shown.take(view.room) {
            let y = view.baseline(row);
            let line = &text[from..to];
            c.text_with(&mono, line, r.x * FP, y * FP, &view.face, ink(from));
        }
        if let Some(color) = caret {
            self.note_caret(view.caret(text, at), color);
        }
    }

    fn draw_app(
        &self,
        c: &mut Canvas<'_>,
        app: AppId,
        (r, k): (Rect, i32),
        typing: bool,
        p: &Palette,
    ) {
        let caret = typing.then_some(p.accent);
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        let caption = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        let bold = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        match app {
            AppId::Files => {
                let columns = files_columns(r, k);
                if let Some(side) = columns.sidebar {
                    c.fill_rect(Rect::new(r.x + side, r.y - 10 * k, k, r.h + 20 * k), p.line);
                    for (i, place) in PLACES.into_iter().enumerate() {
                        let y = r.y + (6 + i as i32 * 32) * k;
                        if i == self.files_place {
                            let chip = files_place_rect(r, i, side, k);
                            c.fill_round_rect(chip, 8 * k, p.text, 28);
                            zelqa_look::chosen(c, p, chip, 8 * k, k);
                        }
                        let glyph = Rect::new(r.x + 4 * k, y + 2 * k, 16 * k, 16 * k);
                        look::icon(c, look::Glyph::Folder, glyph);
                        draw_text(c, place, r.x + 28 * k, y + 15 * k, caption, p.text);
                    }
                }
                let (x, kind_x) = (columns.name - 30 * k, columns.kind);
                draw_text(c, "Filnavn", columns.name, r.y + 14 * k, bold, p.text_muted);
                draw_text(c, "Type", kind_x, r.y + 14 * k, bold, p.text_muted);
                let files = files_in(self.files_place);
                if files.is_empty() {
                    let y = r.y + 42 * k;
                    draw_text(c, "Mappen er tom", columns.name, y, body, p.text_muted);
                }
                for (i, f) in files.iter().enumerate() {
                    let row = files_row_rect(r, i, k);
                    let ry = row.y;
                    if ry + 24 * k > r.y + r.h {
                        break;
                    }
                    if i == self.files_selected {
                        c.fill_round_rect(row, radius::SMALL as i32 * k, p.accent, 70);
                        zelqa_look::chosen(c, p, row, radius::SMALL as i32 * k, k);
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
                let mut text = self.term_lines.join("\n");
                if !text.is_empty() {
                    text.push('\n');
                }
                let typed = text.len();
                text.push_str("zelqa> ");
                text.push_str(&self.term_input);
                self.draw_code(
                    c,
                    (r, k),
                    (&text, text.len(), usize::MAX),
                    |at| if at >= typed { p.accent } else { p.text },
                    caret,
                );
            }
            AppId::Editor => {
                let text = (
                    self.editor_text.as_str(),
                    self.editor_at(),
                    self.editor_first,
                );
                self.draw_code(c, (r, k), text, |_| p.text, caret);
                if self.editor_text.is_empty() {
                    let face = style(ts::BODY - 1, ts::WEIGHT_REGULAR, k);
                    let at = ((r.x + 12 * k) * FP, (r.y + 16 * k) * FP);
                    let mono = TextFace::new(Family::Mono, false).stack();
                    c.text_with(&mono, "Skriv noe…", at.0, at.1, &face, p.text_muted);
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
                    match (&self.system_stats, self.monitor_paused) {
                        (None, _) => "Ingen målinger ennå",
                        (_, true) => "Pauset · mellomrom fortsetter",
                        _ => "Måler nå · mellomrom stopper",
                    },
                    r.x,
                    r.y + 128 * k,
                    caption,
                    p.text_muted,
                );
            }
            AppId::Calculator => {
                let shown = Rect::new(r.x, r.y, r.w, CALC_DISPLAY * k);
                c.fill_round_rect(shown, 10 * k, p.background_bottom, 170);
                let right = r.x + r.w - 14 * k;
                let sum = self.calc_expr.replace('*', "×");
                let ew = text_w(&sum, caption);
                let at = r.y + 22 * k;
                draw_text(c, &sum, right - ew, at, caption, p.text_muted);
                let result = self.calc_result();
                let big = style(ts::HEADING, ts::WEIGHT_REGULAR, k);
                let rw = text_w(&result, big);
                draw_text(c, &result, right - rw, r.y + 56 * k, big, p.text);
                for (i, key) in CALC_KEYS.into_iter().enumerate() {
                    let face = calc_key_rect(r, i, k);
                    let equals = key == '=';
                    let ink = look::metal(c, p, face, 9 * k, equals, k);
                    let label = String::from(if key == '*' { '×' } else { key });
                    let title = style(ts::BODY, ts::WEIGHT_BOLD, k);
                    let x = face.x + (face.w - text_w(&label, title)) / 2;
                    draw_text(c, &label, x, face.y + (face.h + 11 * k) / 2, title, ink);
                }
            }
            AppId::Settings => self.draw_settings(c, r, k, p),
            AppId::Browser => self.draw_browser(c, (r, k), typing, p),
        }
    }
}

/// Height of the calculator's display at scale 1.
const CALC_DISPLAY: i32 = 70;
/// The calculator's keys, row by row; the last one is twice as wide.
const CALC_KEYS: [char; 19] = [
    'C', '(', ')', '/', '7', '8', '9', '*', '4', '5', '6', '-', '1', '2', '3', '+', '0', ',', '=',
];

/// What can be part of a sum.
fn is_calc_key(c: char) -> bool {
    c.is_ascii_digit() || "+-*/(),.%".contains(c)
}

/// Where calculator key `i` is inside the content area `r`.
fn calc_key_rect(r: Rect, i: usize, k: i32) -> Rect {
    let gap = 8 * k;
    let top = (CALC_DISPLAY + 12) * k;
    let w = (r.w - gap * 3) / 4;
    let h = ((r.h - top - gap * 4) / 5).clamp(18 * k, 48 * k);
    let (column, row) = (i as i32 % 4, i as i32 / 4);
    let wide = if i == CALC_KEYS.len() - 1 { w + gap } else { 0 };
    Rect::new(
        r.x + column * (w + gap),
        r.y + top + row * (h + gap),
        w + wide,
        h,
    )
}

/// Height of the browser's own bar at scale 1.
const BROWSER_BAR: i32 = 40;

/// The back and forward buttons in the browser's content area.
fn browser_arrows(r: Rect, k: i32) -> [Rect; 2] {
    [0, 1].map(|i| Rect::new(r.x + i * 36 * k, r.y, 30 * k, 30 * k))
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

fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// `text`, or as much of it as fits in `width` pixels with "…" after it.
fn fit(text: &str, face: FontStyle, width: i32) -> String {
    if text_w(text, face) <= width {
        return String::from(text);
    }
    let mut kept = String::from(text);
    while kept.pop().is_some() {
        let short = format!("{}…", kept.trim_end());
        if text_w(&short, face) <= width {
            return short;
        }
    }
    String::new()
}

fn inside(r: Rect, x: i32, y: i32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

fn center(r: Rect) -> (i32, i32) {
    (r.x + r.w / 2, r.y + r.h / 2)
}

/// The most workspaces the top bar shows; narrow screens have room for fewer.
const SHOWN_WORKSPACES: i32 = 6;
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

fn rank_name(rank: u8) -> &'static str {
    match rank {
        zelqa_search::RANK_EXACT => "exact",
        zelqa_search::RANK_PREFIX => "prefix",
        _ => "substring",
    }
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
        win_rect.x + win_rect.w - (8 + (3 - slot as i32) * 28) * k,
        win_rect.y + (TITLE_H - 28) * k / 2,
        28 * k,
        28 * k,
    )
}

fn decode_image(index: usize) -> Option<zelqa_png::Image> {
    zelqa_png::decode(IMAGE_PNGS.get(index)?).ok()
}

/// A floating window whose inside is `w` by `h` at scale 1, as far as the screen allows.
fn sized_rect(win: &Window, idx: usize, (w, h): (i32, i32), area: Rect, k: i32) -> Rect {
    let w = (w * k + 2 * k).min(area.w);
    let h = ((h + TITLE_H) * k + k).min(area.h);
    let (across, down) = (46 * k, (TITLE_H + 2) * k);
    let step = idx as i32 % 6;
    let x = area.x + (area.w - w) / 2 + step * across;
    let y = area.y + (area.h - h) / 3 + step * down;
    let (x, y) = match win.moved {
        None => (x.min(area.x + area.w - w), y.min(area.y + area.h - h)),
        Some((x, y)) => {
            let part = (120 * k).min(w);
            (
                (area.x + x).clamp(part - w, area.x + area.w - part),
                (area.y + y).clamp(area.y - 8 * k, area.y + area.h - TITLE_H * k),
            )
        }
    };
    Rect::new(x, y, w, h)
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
            // Side by side while each is wide enough to use, else in rows. The last row
            // shares the whole width between those it has.
            let count = count.max(1) as i32;
            // Never more than two rows: a third leaves too little height to use.
            let fit = (area.w + gap) / (260 * k + gap);
            let columns = fit.max((count + 1) / 2).clamp(1, count);
            let rows = (count + columns - 1) / columns;
            let (row, column) = (idx as i32 / columns, idx as i32 % columns);
            let here = (count - row * columns).min(columns);
            let w = (area.w - gap * (here - 1)) / here;
            let h = (area.h - gap * (rows - 1)) / rows;
            Rect::new(area.x + column * (w + gap), area.y + row * (h + gap), w, h)
        }
        LayoutMode::Floating => {
            let w = (area.w * 68 / 100).max(220 * k);
            // At least what the app needs, as far as the screen allows.
            let needs = (win.app.content_height() + TITLE_H + 20) * k;
            let usual = area.h * 72 / 100;
            let h = usual.max(needs).min(area.h);
            // From a little left of the middle, and far enough apart to see each title and
            // grab each window. When there is no room for one more, a new row of them starts
            // a little to the left.
            let (across, down) = (46 * k, (TITLE_H + 2) * k);
            let left = ((area.w - w) / 2 - 30 * k).max(8 * k);
            let top = ((area.h - usual) / 3).max(8 * k);
            let steps = ((area.w - w - left) / across).min((area.h - usual - top) / down);
            let row = steps.max(0) + 1;
            let (lap, step) = (idx as i32 / row, idx as i32 % row);
            let x = area.x + (left - lap * 30 * k).max(0) + step * across;
            let y = area.y + top + step * down;
            let (x, y) = match win.moved {
                None => (x.min(area.x + area.w - w), y.min(area.y + area.h - h)),
                // Enough of the title always stays in reach.
                Some((x, y)) => {
                    let part = 120 * k;
                    (
                        (area.x + x).clamp(part - w, area.x + area.w - part),
                        (area.y + y).clamp(area.y - 8 * k, area.y + area.h - TITLE_H * k),
                    )
                }
            };
            Rect::new(x, y, w, h)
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

/// What is in place `place` of [`PLACES`].
fn files_in(place: usize) -> &'static [FileEntry] {
    match place {
        0 => &FILES,
        3 => &PICTURES,
        _ => &[],
    }
}

/// Where row `i` of the list in Files is, and place `i` of its sidebar.
fn files_row_rect(r: Rect, i: usize, k: i32) -> Rect {
    let x = files_columns(r, k).name - 36 * k;
    Rect::new(
        x,
        r.y + (24 + i as i32 * 30) * k,
        r.x + r.w - x + 4 * k,
        26 * k,
    )
}

fn files_place_rect(r: Rect, i: usize, side: i32, k: i32) -> Rect {
    Rect::new(
        r.x - 4 * k,
        r.y + (2 + i as i32 * 32) * k,
        side - 4 * k,
        28 * k,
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

fn draw_text(
    c: &mut Canvas<'_>,
    text: &str,
    x: i32,
    baseline: i32,
    style: FontStyle,
    color: zelqa_design::Color,
) {
    // Letters the font lacks are drawn as empty boxes: no text of our own may have any.
    #[cfg(test)]
    for ch in text.chars() {
        assert!(
            system_fonts().has_glyph(ch),
            "no glyph for {ch:?} in {text:?}"
        );
    }
    c.text(text, x * FP, baseline * FP, &style, color);
}

/// Demo desktop drawn by `test=desktop`: tiled Files, Terminal and Calculator,
/// opened through real panel/dock pointer input, plus a welcome notification.
pub fn demo_desktop() -> Desktop {
    let mut d = Desktop::new();
    d.theme = Theme::Dark;
    let _ = d.click_tool(Tool::Tiling);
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
    let _ = d.click_tool(Tool::Backup);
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
    let _ = d.click_tool(Tool::Tiling);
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

    // The search field runs apps: open with a click, filter, run.
    let mut d = Desktop::new();
    let _ = d.click_tool(Tool::Search);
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
    let _ = d.click_tool(Tool::Search);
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
    let _ = d.click_tool(Tool::TimeTravel);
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
    let _ = d.click_tool(Tool::TimeTravel);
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
    let _ = d.click_tool(Tool::History);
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
    let _ = d.click_tool(Tool::Clipboard);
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
    let _ = d.click_tool(Tool::Clipboard);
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
    let _ = d.click_tool(Tool::Clipboard);
    let (cx, cy) = d.clipboard_action_center(1).unwrap();
    let _ = d.handle_pointer(cx, cy);
    let _ = d.handle(Key::Escape);
    open_via_dock(&mut d, AppId::Terminal);
    let _ = d.click_tool(Tool::Session);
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
    let _ = d.click_tool(Tool::Session);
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
    let _ = d.click_tool(Tool::Access);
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
    let _ = d.click_tool(Tool::Backup);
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
    let _ = d.click_tool(Tool::Backup);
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
    let _ = d.click_tool(Tool::Backup);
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
/// The box of the largest pointer: what is put back when the pointer moves.
const POINTER_MAX: i32 = 32;

/// The rectangle [`draw_pointer`] touches for a pointer at `(x, y)`.
pub fn pointer_rect(screen_width: i32, screen_height: i32, x: i32, y: i32) -> Rect {
    // The settings can double the desktop on a screen that would not be doubled by itself.
    let k = (scale_for(screen_width as u32, screen_height as u32) as i32).max(2);
    Rect::new(x, y, POINTER_MAX * k, POINTER_MAX * k)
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

/// The owner's arrow (`docs/third-party.md`), 64x64 RGBA with the tip at the top left.
/// Made by `assets/pointers/build.py`.
const OWN_ARROW: &[u8] = include_bytes!("../../../assets/pointers/zelqa-arrow-64.rgba");
const _: () = assert!(OWN_ARROW.len() == 64 * 64 * 4);

/// The arrow of the settings: which one in bit 0, how large in bits 1 and 2, and the
/// scale of the desktop above them (0 for what the canvas suggests).
pub fn draw_pointer_as(c: &mut Canvas<'_>, x: i32, y: i32, look: u32) {
    let k = match (look >> 3) as i32 {
        0 => scale_for(c.width() as u32, c.height() as u32) as i32,
        k => k,
    };
    // A quarter or a half again as large.
    let side = POINTER_BOX * k * [4, 6, 8][((look >> 1) & 3).min(2) as usize] / 4;
    if look & 1 == 0 {
        look::icon(c, look::Glyph::Pointer, Rect::new(x, y, side, side));
    } else {
        zelqa_gfx::sprite(c, OWN_ARROW, 64 * 4, 64, (x, y, side));
    }
}
