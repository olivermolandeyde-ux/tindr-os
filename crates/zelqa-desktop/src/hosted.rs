// SPDX-License-Identifier: Apache-2.0
//! Apps that run in a process of their own. The desktop keeps the window: its title, its
//! place and its buttons. What is inside it is a picture the app made, and what the user
//! does there goes back to the app. Nothing here talks to processes; the display service
//! takes the events and brings the pictures.

use alloc::vec::Vec;
use zelqa_gfx::{Canvas, Rect};

use crate::SIGN_IN_PREVIEW;
use crate::settings::Row;
use crate::{AppId, Desktop, Key, TITLE_H, inside, look};
use zelqa_window::setting;

/// The pages of the settings app.
const PAGES: u32 = 15;
/// The page it opens on: appearance, under the two for the radios.
pub(crate) const FIRST_PAGE: u32 = 2;

/// The page of the settings app that has what settings row `row` has.
pub(crate) fn page_of(row: Row) -> u32 {
    match row {
        Row::DarkTheme | Row::Motion | Row::Tiling => FIRST_PAGE,
        Row::Wallpaper => 3,
        Row::Notices => 4,
        Row::Backup | Row::Access => 9,
        Row::Session | Row::History => 10,
    }
}

/// How far the pointer goes for a mouse that says `d`, at `speed` (0 slow, 1 ordinary,
/// 2 fast). What slow leaves over is kept in `rest`, so that small moves add up.
pub fn scaled_motion(speed: u32, d: i16, rest: &mut i16) -> i16 {
    match speed {
        0 => {
            let whole = d.saturating_add(*rest);
            *rest = whole % 2;
            whole / 2
        }
        2 => d.saturating_mul(2),
        _ => d,
    }
}

/// What an app is to be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEvent {
    /// Its window was opened: it is to be started.
    Open(AppId),
    /// Its window is gone: it is to be stopped.
    Close(AppId),
    /// What it shows is wanted in words.
    Describe(AppId),
    /// The user wants out of an app that may not answer: Ctrl+Shift+Escape. Its
    /// process is to be stopped, and the window goes when it has.
    ForceQuit(AppId),
    /// The wheel turned over its window, at a point of the inside of it.
    Wheel { app: AppId, x: i32, y: i32, dy: i32 },
    /// The inside of its window in pixels, `k` of them to each of its own.
    Size {
        app: AppId,
        w: i32,
        h: i32,
        k: i32,
        dark: bool,
        contrast: bool,
    },
    /// Where the pointer is, from the corner of the inside of the window.
    Pointer {
        app: AppId,
        what: AppPointer,
        x: i32,
        y: i32,
    },
    Key {
        app: AppId,
        key: Key,
        shift: bool,
        ctrl: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppPointer {
    Move,
    Down,
    Up,
    Leave,
}

#[derive(Debug, Clone)]
pub(crate) struct Hosted {
    pub app: AppId,
    open: bool,
    told: Option<(i32, i32, i32, bool, bool)>,
    /// The size the app would like the inside of its window to be, at scale 1.
    pub wanted: Option<(i32, i32)>,
    /// Width, height and pixels of the last picture.
    picture: Option<(i32, i32, Vec<u32>)>,
    /// Counts the pictures, so that a new one is seen to be new.
    pub serial: u64,
    /// What it last said it shows: lines of role, name and state.
    pub described: alloc::string::String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HostedApps {
    pub apps: Vec<Hosted>,
    pub queue: Vec<AppEvent>,
    /// The app whose window the button went down in, while it is held.
    held: Option<AppId>,
    /// The app the pointer is over.
    over: Option<AppId>,
    /// Shift and Ctrl, as they are held on the keyboard.
    pub held_keys: (bool, bool),
}

impl HostedApps {
    /// Drops the keys and the pointer's doings that no app has been given yet.
    pub(crate) fn forget_input(&mut self) {
        self.queue
            .retain(|e| !matches!(e, AppEvent::Key { .. } | AppEvent::Pointer { .. }));
        self.held = None;
        self.over = None;
    }

    pub fn get(&self, app: AppId) -> Option<&Hosted> {
        self.apps.iter().find(|a| a.app == app)
    }

    fn get_mut(&mut self, app: AppId) -> Option<&mut Hosted> {
        self.apps.iter_mut().find(|a| a.app == app)
    }
}

/// The most letters one paste gives an app.
const MAX_PASTE: usize = 512;

/// The inside of the window at `r`: all of it under the title bar.
pub(crate) fn body(r: Rect, k: i32) -> Rect {
    let bar = TITLE_H * k;
    Rect::new(r.x + k, r.y + bar, r.w - 2 * k, r.h - bar - k)
}

impl Desktop {
    /// From now on `app` is a process of its own.
    pub fn host_app(&mut self, app: AppId) {
        // The viewer in a process of its own shows the files there are: the built-in
        // sample pictures are not offered beside them.
        if app == AppId::Images {
            self.forget_sample_pictures();
        }
        if self.hosted.get(app).is_none() {
            self.hosted.apps.push(Hosted {
                app,
                open: false,
                told: None,
                wanted: None,
                picture: None,
                serial: 0,
                described: Default::default(),
            });
        }
    }

    pub fn is_hosted(&self, app: AppId) -> bool {
        self.hosted.get(app).is_some()
    }

    /// How large the app would like the inside of its window to be, at scale 1.
    pub fn set_app_size(&mut self, app: AppId, w: i32, h: i32) {
        if let Some(a) = self.hosted.get_mut(app) {
            a.wanted = Some((w.clamp(200, 4000), h.clamp(80, 4000)));
        }
    }

    /// The app's newest picture, `0x00RRGGBB` pixels row by row. `true` when it shows.
    pub fn set_app_picture(&mut self, app: AppId, w: i32, h: i32, px: &[u32]) -> bool {
        let len = w.max(0) as usize * h.max(0) as usize;
        let Some(a) = self.hosted.get_mut(app) else {
            return false;
        };
        if !a.open || len == 0 || px.len() < len {
            return false;
        }
        let kept = match &mut a.picture {
            Some((_, _, kept)) if kept.len() == len => {
                kept.copy_from_slice(&px[..len]);
                core::mem::take(kept)
            }
            _ => px[..len].to_vec(),
        };
        a.picture = Some((w, h, kept));
        a.serial += 1;
        true
    }

    /// Asks an open app to say what it shows. Its answer comes to
    /// [`Self::set_app_description`].
    pub fn ask_description(&mut self, app: AppId) {
        if self.hosted.get(app).is_some_and(|a| a.open) {
            self.hosted.queue.push(AppEvent::Describe(app));
        }
    }

    pub fn set_app_description(&mut self, app: AppId, text: alloc::string::String) {
        if let Some(a) = self.hosted.get_mut(app) {
            a.described = text;
        }
    }

    /// The lines an open app's answer adds to the report of the desktop.
    pub(crate) fn app_elements(&self, app: AppId) -> impl Iterator<Item = alloc::string::String> {
        let said = self.hosted.get(app).map_or("", |a| a.described.as_str());
        said.lines().filter_map(move |line| {
            let mut parts = line.split('\t');
            let (role, name, state) = (parts.next()?, parts.next()?, parts.next()?);
            Some(alloc::format!(
                "element app={} role={role} name=\"{name}\" state=\"{state}\"",
                app.slug()
            ))
        })
    }

    /// The app's process is gone: so is its window.
    pub fn app_ended(&mut self, app: AppId) {
        for ws in &mut self.workspaces {
            ws.windows.retain(|w| w.app != app);
            if ws
                .active
                .is_some_and(|id| ws.windows.iter().all(|w| w.id != id))
            {
                ws.active = ws.windows.iter().rev().find(|w| !w.minimized).map(|w| w.id);
            }
        }
        if let Some(a) = self.hosted.get_mut(app) {
            a.open = false;
            a.told = None;
            a.picture = None;
            a.described.clear();
        }
        if app == AppId::Settings {
            // The app stopped by itself: the welcome was not finished, and comes again
            // at the next start.
            self.welcome = 0;
            self.welcome_opened = false;
        }
    }

    /// The settings as the settings app knows them, by the keys of
    /// [`zelqa_window::setting`]. What only the machine knows is 0 here.
    pub fn app_settings(&self) -> [u32; setting::NAMES.len()] {
        let mut out = [0; setting::NAMES.len()];
        out[usize::from(setting::DARK)] = u32::from(self.switch_on(Row::DarkTheme));
        out[usize::from(setting::MOTION)] = u32::from(self.switch_on(Row::Motion));
        out[usize::from(setting::TILING)] = u32::from(self.switch_on(Row::Tiling));
        out[usize::from(setting::NOTICES)] = u32::from(self.switch_on(Row::Notices));
        out[usize::from(setting::WALLPAPER)] = self.wallpaper() as u32;
        // The page the app is on, or that search or a session asked for.
        out[usize::from(setting::PAGE)] = self.app_page;
        out[usize::from(setting::WELCOME)] = self.welcome;
        out[usize::from(setting::ACCOUNT)] = u32::from(self.user_name().is_some());
        out[usize::from(setting::ACCOUNT_ANSWER)] = self.account_answer();
        out[usize::from(setting::MAIL)] =
            u32::from(self.mail_confirmed()) + 2 * u32::from(self.mail.may_reset);
        out[usize::from(setting::MAIL_ANSWER)] = self.mail_word();
        out[usize::from(setting::STORAGE)] = u32::from(self.storage);
        let prefs = self.prefs;
        out[usize::from(setting::CLOCK)] = u32::from(prefs.clock());
        out[usize::from(setting::ICONS)] = u32::from(prefs.icons());
        out[usize::from(setting::HOUR12)] = u32::from(prefs.hour12());
        out[usize::from(setting::DATE)] = u32::from(prefs.date());
        out[usize::from(setting::SPEED)] = prefs.speed();
        out[usize::from(setting::NATURAL)] = u32::from(prefs.natural());
        out[usize::from(setting::USER)] = prefs.user();
        out[usize::from(setting::WIDTH)] = self.viewport_w.max(0) as u32;
        out[usize::from(setting::HEIGHT)] = self.viewport_h.max(0) as u32;
        out[usize::from(setting::ARROW)] = prefs.arrow();
        out[usize::from(setting::ARROW_SIZE)] = prefs.size();
        out[usize::from(setting::SCALE)] = prefs.scale();
        out[usize::from(setting::LAYOUT)] = prefs.layout();
        out[usize::from(setting::CONTRAST)] = u32::from(prefs.contrast());
        out[usize::from(setting::VOLUME)] = prefs.volume();
        out[usize::from(setting::SOUND_CARD)] = u32::from(self.sound_card);
        out[usize::from(setting::START_SOUND)] = u32::from(prefs.start_sound());
        out[usize::from(setting::NOTICE_SOUND)] = u32::from(prefs.notice_sound());
        out[usize::from(setting::WIFI_ON)] = u32::from(prefs.wifi());
        out
    }

    /// Changes one of the smaller choices, which Undo can take back.
    fn set_pref(&mut self, key: u8, value: u32) -> bool {
        let mut prefs = self.prefs;
        let on = value == 1;
        match key {
            setting::CLOCK if value <= 1 => prefs.set_clock(on),
            setting::ICONS if value <= 1 => prefs.set_icons(on),
            setting::HOUR12 if value <= 1 => prefs.set_hour12(on),
            setting::DATE if value <= 1 => prefs.set_date(on),
            setting::NATURAL if value <= 1 => prefs.set_natural(on),
            setting::CONTRAST if value <= 1 => prefs.set_contrast(on),
            setting::SPEED if value <= 2 => prefs.set_speed(value),
            setting::USER if value <= crate::prefs::USERS => prefs.set_user(value),
            setting::ARROW if value <= 1 => prefs.set_arrow(value),
            setting::ARROW_SIZE if value <= 2 => prefs.set_size(value),
            setting::SCALE if value <= 2 => prefs.set_scale(value),
            setting::LAYOUT if value < crate::prefs::LAYOUTS => prefs.set_layout(value),
            setting::START_SOUND if value <= 1 => prefs.set_start_sound(on),
            setting::NOTICE_SOUND if value <= 1 => prefs.set_notice_sound(on),
            setting::WIFI_ON if value <= 1 => prefs.set_wifi(on),
            _ => return false,
        }
        if prefs == self.prefs {
            return false;
        }
        let before = self.undo_snapshot();
        self.set_prefs(prefs);
        self.record_setting(&before);
        true
    }

    /// The keyboard the user has, as `zelqa_input::Layout::from_number` takes it.
    pub fn keyboard_layout(&self) -> u32 {
        self.prefs.layout()
    }

    /// How fast the pointer is to go: 0 slow, 1 ordinary, 2 fast.
    pub fn pointer_speed(&self) -> u32 {
        self.prefs.speed()
    }

    /// A change asked for by `app`: only the settings app has a say.
    pub fn set_app_setting_from(&mut self, app: AppId, key: u8, value: u32) -> bool {
        app == AppId::Settings && self.set_app_setting(key, value)
    }

    /// Closes the app's window on every workspace.
    fn close_all_of(&mut self, app: AppId) {
        let back = self.current;
        for at in 0..self.workspaces.len() {
            self.current = at;
            let windows = self.workspace().windows.iter();
            if let Some(id) = windows.filter(|w| w.app == app).map(|w| w.id).next() {
                self.close_window(id);
            }
        }
        self.current = back;
    }

    /// The settings app asked for a change. What is not a setting, or not a value of
    /// one, does nothing. `true` when the picture of the desktop changed.
    pub fn set_app_setting(&mut self, key: u8, value: u32) -> bool {
        // Behind the sign-in screen nothing is chosen.
        if self.locked() {
            return false;
        }
        self.apply_setting(key, value)
    }

    /// [`Self::set_app_setting`] for the desktop itself: what was kept from before is
    /// taken also while the screen is locked.
    pub(crate) fn apply_setting(&mut self, key: u8, value: u32) -> bool {
        let row = match key {
            setting::DARK => Row::DarkTheme,
            setting::MOTION => Row::Motion,
            setting::TILING => Row::Tiling,
            setting::NOTICES => Row::Notices,
            setting::WALLPAPER => {
                let choice = value as usize;
                if choice >= look::WALLPAPERS.len() {
                    return false;
                }
                self.pick_wallpaper(choice);
                return true;
            }
            // Where the app is: kept, so that a search for another page is a change.
            // Where the welcome is: not a choice, and nothing Undo goes back to.
            setting::WELCOME => {
                // Step 11 is no step: it shows what signing in looks like.
                if value == SIGN_IN_PREVIEW {
                    self.preview_sign_in(true);
                    return true;
                }
                if value < SIGN_IN_PREVIEW {
                    self.preview_sign_in(false);
                    let was = self.welcome;
                    self.welcome = value;
                    if value == 0 && was != 0 && self.welcome_due {
                        self.welcome_due = false;
                        if self.welcome_opened {
                            self.close_all_of(AppId::Settings);
                            // The window goes: the screen has to be drawn again.
                            return true;
                        }
                    }
                }
                return false;
            }
            setting::PAGE => {
                if value < PAGES {
                    self.app_page = value;
                }
                return false;
            }
            // Heard when asked for, also a sound that is otherwise off.
            // The answer is told the app with the other settings.
            setting::MAKE_USER => {
                self.make_user();
                return false;
            }
            setting::SEND_CODE => {
                self.mail_register();
                return false;
            }
            setting::CONFIRM_MAIL => {
                self.mail_confirm();
                return false;
            }
            setting::JOIN => {
                self.join_wifi();
                return false;
            }
            setting::LEAVE => {
                self.leave_wifi();
                return false;
            }
            setting::NEW_PASSWORD => {
                self.new_password();
                return false;
            }
            setting::PLAY => {
                if value <= u32::from(crate::NOTICE_CHIME) {
                    self.chime = Some(value as u8);
                }
                return false;
            }
            // Not something for Undo: it is dragged through many values on the way.
            setting::VOLUME => {
                if value > 100 || value == self.prefs.volume() {
                    return false;
                }
                let mut prefs = self.prefs;
                prefs.set_volume(value);
                self.set_prefs(prefs);
                // The new loudness is heard.
                self.chime = Some(crate::NOTICE_CHIME);
                return true;
            }
            setting::OPEN => {
                match value {
                    1 => self.toggle_backup(),
                    2 => self.toggle_access(),
                    3 => self.toggle_history(),
                    4 => self.toggle_session(),
                    _ => return false,
                }
                return true;
            }
            setting::CLOCK..=setting::USER
            | setting::ARROW
            | setting::ARROW_SIZE
            | setting::SCALE
            | setting::LAYOUT
            | setting::CONTRAST
            | setting::START_SOUND
            | setting::NOTICE_SOUND
            | setting::WIFI_ON => {
                return self.set_pref(key, value);
            }
            _ => return false,
        };
        if value > 1 || self.switch_on(row) == (value == 1) {
            return false;
        }
        self.change_setting_undoable(row);
        true
    }

    /// What the apps are to be told since the last time.
    pub fn app_events(&mut self) -> Vec<AppEvent> {
        let (w, h) = (self.viewport_w, self.viewport_h);
        let k = self.k();
        let dark = self.theme == zelqa_ui::Theme::Dark;
        let contrast = self.prefs.contrast();
        let mut out = Vec::new();
        for i in 0..self.hosted.apps.len() {
            let app = self.hosted.apps[i].app;
            let exists = self
                .workspaces
                .iter()
                .any(|ws| ws.windows.iter().any(|w| w.app == app));
            // Minimized and elsewhere it keeps the size it had.
            let size = self
                .window_rects((w, h), k)
                .iter()
                .find(|(win, _)| win.app == app)
                .map(|&(_, r)| body(r, k));
            let a = &mut self.hosted.apps[i];
            if exists != a.open {
                a.open = exists;
                a.told = None;
                if !exists {
                    a.picture = None;
                }
                out.push(if exists {
                    AppEvent::Open(app)
                } else {
                    AppEvent::Close(app)
                });
            }
            if let Some(r) = size.filter(|_| a.open) {
                let now = (r.w, r.h, k, dark, contrast);
                if a.told != Some(now) && r.w > 0 && r.h > 0 {
                    a.told = Some(now);
                    out.push(AppEvent::Size {
                        app,
                        w: r.w,
                        h: r.h,
                        k,
                        dark,
                        contrast,
                    });
                }
            }
        }
        out.append(&mut self.hosted.queue);
        out
    }

    fn body_of(&self, app: AppId) -> Option<Rect> {
        let (w, h) = (self.viewport_w, self.viewport_h);
        let k = self.k();
        let rects = self.window_rects((w, h), k);
        let found = rects.iter().find(|(win, _)| win.app == app);
        found.map(|&(_, r)| body(r, k))
    }

    fn app_pointer(&mut self, app: AppId, what: AppPointer, (x, y): (i32, i32)) {
        if let Some(r) = self.body_of(app) {
            let (x, y) = (x - r.x, y - r.y);
            let queue = &mut self.hosted.queue;
            // Only the newest of a row of moves is of any use.
            if what == AppPointer::Move
                && let Some(AppEvent::Pointer {
                    app: last,
                    what: AppPointer::Move,
                    x: lx,
                    y: ly,
                }) = queue.last_mut()
                && *last == app
            {
                (*lx, *ly) = (x, y);
                return;
            }
            queue.push(AppEvent::Pointer { app, what, x, y });
        }
    }

    /// The button went down inside the window of a hosted app.
    pub(crate) fn app_press(&mut self, app: AppId, at: (i32, i32)) {
        self.hosted.held = Some(app);
        self.app_pointer(app, AppPointer::Down, at);
    }

    /// The button is up again, if it was held in an app.
    pub fn app_release(&mut self, at: (i32, i32)) {
        if let Some(app) = self.hosted.held.take() {
            self.app_pointer(app, AppPointer::Up, at);
        }
    }

    /// The pointer moved. While the button is held the app it went down in hears of it;
    /// else the app under it does.
    pub fn move_over_apps(&mut self, x: i32, y: i32) {
        if self.sign_in_shows() {
            return;
        }
        if let Some(app) = self.hosted.held {
            self.app_pointer(app, AppPointer::Move, (x, y));
            return;
        }
        let (w, h) = (self.viewport_w, self.viewport_h);
        let k = self.k();
        let over =
            if self.control_open || self.search_open || self.overview_open || self.page_open() {
                None
            } else {
                let rects = self.window_rects((w, h), k);
                let top = rects.iter().rev().find(|(_, r)| inside(*r, x, y));
                top.filter(|(win, r)| self.is_hosted(win.app) && inside(body(*r, k), x, y))
                    .map(|(win, _)| win.app)
            };
        if let Some(before) = self.hosted.over.filter(|&b| Some(b) != over) {
            self.hosted.queue.push(AppEvent::Pointer {
                app: before,
                what: AppPointer::Leave,
                x: 0,
                y: 0,
            });
        }
        self.hosted.over = over;
        if let Some(app) = over {
            self.app_pointer(app, AppPointer::Move, (x, y));
        }
    }

    /// Says whether Shift and Ctrl are held, for the keys that follow.
    pub fn set_held_keys(&mut self, shift: bool, ctrl: bool) {
        self.hosted.held_keys = (shift, ctrl);
    }

    pub(crate) fn app_gets_key(&mut self, app: AppId, key: Key) {
        let (shift, ctrl) = self.hosted.held_keys;
        if shift && ctrl && key == Key::Escape {
            self.hosted.queue.push(AppEvent::ForceQuit(app));
            return;
        }
        self.hosted.queue.push(AppEvent::Key {
            app,
            key,
            shift,
            ctrl,
        });
    }

    /// Gives `app` a text as if it were typed, with nothing held down: what is pasted
    /// from the clipboard history comes while Ctrl is still under the finger.
    pub(crate) fn type_into(&mut self, app: AppId, text: &str) {
        if text.chars().count() > MAX_PASTE {
            self.notify("Utklipp", "Bare de første 512 tegnene ble limt inn");
        }
        for c in text.chars().take(MAX_PASTE) {
            let key = match c {
                '\n' => Key::Enter,
                // Tab moves between the fields of an app: a space keeps the words apart.
                ' ' | '\t' => Key::Space,
                c if c.is_control() => continue,
                c => Key::Char(c),
            };
            self.hosted.queue.push(AppEvent::Key {
                app,
                key,
                shift: false,
                ctrl: false,
            });
        }
    }

    /// Draws the inside of a hosted app's window: its picture, with the corners of the
    /// window, or nothing while there is none.
    pub(crate) fn draw_hosted(&self, c: &mut Canvas<'_>, app: AppId, r: Rect, k: i32) {
        let Some((w, h, px)) = self.hosted.get(app).and_then(|a| a.picture.as_ref()) else {
            return;
        };
        let round = 13 * k;
        // Where the picture does not reach, the window is plain.
        let plain = self.appearance().palette().surface;
        for y in 0..r.h {
            for x in 0..r.w {
                if x >= *w || y >= *h {
                    let cover = zelqa_look::round_cover(r.w, r.h, round, x, y.max(r.h / 2));
                    c.blend(r.x + x, r.y + y, plain, cover);
                }
            }
        }
        for y in 0..r.h.min(*h) {
            for x in 0..r.w.min(*w) {
                // Only the lower corners of the window are round.
                let cover = zelqa_look::round_cover(r.w, r.h, round, x, y.max(r.h / 2));
                let colour = zelqa_look::hex(px[(y * w + x) as usize] & 0x00ff_ffff);
                c.blend(r.x + x, r.y + y, colour, cover);
            }
        }
    }
}
