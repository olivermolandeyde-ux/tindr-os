// SPDX-License-Identifier: Apache-2.0
//! Draws only what has changed. The desktop is drawn from the back to the front, and one
//! picture taken along the way is kept, so the next one can start there: a typed letter
//! costs a line of text and not every shadow and pane of glass on the screen.

use super::*;
use core::fmt::{Debug, Write};

/// How far the drawing had come when a picture was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Everything behind the front window: what stays while that window is moved.
    Under,
    /// Everything but the inside of the front window: what stays while people type.
    Shell,
    /// Everything behind the search field.
    BehindSearch,
}

/// What a caller keeps between two calls of [`Desktop::render_layers`].
#[derive(Debug, Default)]
pub struct Layers {
    pixels: Vec<u32>,
    kept: Option<(Stage, u64)>,
    /// The shell the last picture was made of, when nothing was drawn over the windows.
    plain: Option<u64>,
    /// The desktop without any windows, while one of them is being moved.
    empty: Option<Vec<u32>>,
    /// The caret that is part of the kept picture: that of a front window under the dock.
    caret: Option<Caret>,
}

/// The light on what the pointer is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Light {
    pub rect: Rect,
    radius: i32,
    color: Color,
    alpha: u8,
}

impl Light {
    pub fn draw(&self, c: &mut Canvas<'_>) {
        c.fill_round_rect(self.rect, self.radius, self.color, self.alpha);
    }
}

/// FNV-1a over text, so whatever has a `Debug` form can be part of a key.
struct Key(u64);

impl Write for Key {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for b in s.bytes() {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
        Ok(())
    }
}

impl Key {
    fn of(what: impl Debug) -> u64 {
        let mut key = Self(0xcbf2_9ce4_8422_2325);
        // Writing to a number cannot fail.
        let _ = write!(key, "{what:?}");
        key.0
    }
}

impl Layers {
    /// With `keep` false every picture is drawn from the start: for screens so large that
    /// there is no memory for one more.
    fn keep(&mut self, stage: Stage, key: u64, c: &Canvas<'_>, keep: bool) {
        if !keep {
            return;
        }
        if self.pixels.len() == c.pixels().len() {
            self.pixels.copy_from_slice(c.pixels());
        } else {
            self.pixels = c.pixels().to_vec();
        }
        self.kept = Some((stage, key));
    }
}

impl Desktop {
    /// Everything that shows inside the window of `app`.
    fn content_key(&self, app: AppId) -> u64 {
        if let Some(hosted) = self.hosted.get(app) {
            return Key::of(hosted.serial);
        }
        match app {
            AppId::Files => Key::of((self.files_place, self.files_selected)),
            AppId::Terminal => Key::of((&self.term_lines, &self.term_input)),
            AppId::Editor => Key::of((&self.editor_text, self.editor_at(), self.editor_first)),
            AppId::Images => Key::of(self.image_index),
            AppId::Monitor => Key::of((
                &self.system_stats,
                self.monitor_samples,
                self.monitor_paused,
                self.input_events,
                self.notifications.len(),
            )),
            AppId::Calculator => Key::of((&self.calc_expr, self.calc_shown)),
            AppId::Settings => {
                let on = ROWS.map(|row| self.switch_on(row));
                Key::of((
                    self.settings_index,
                    on,
                    self.wallpaper,
                    self.prefs.bits(),
                    self.keyboard,
                    self.page(),
                ))
            }
            AppId::Browser => {
                let b = &self.browser;
                Key::of((
                    &b.page,
                    b.hist_pos,
                    b.history.len(),
                    &b.form,
                    &b.status,
                    b.scroll,
                    self.keyboard,
                ))
            }
        }
    }

    /// Everything that decides how the picture looks when `stage` is reached.
    fn stage_key(&self, stage: Stage, (w, h): (i32, i32), k: i32) -> u64 {
        let ws = self.workspace();
        let rects = self.window_rects((w, h), k);
        let (front, behind) = match rects.split_last() {
            Some((front, behind)) => (Some(front), behind),
            None => (None, &[][..]),
        };
        let behind: Vec<_> = behind
            .iter()
            .map(|(w, r)| (w.id, w.app, *r, self.content_key(w.app)))
            .collect();
        let under = Key::of((
            (
                w,
                h,
                self.theme,
                self.wallpaper,
                &self.wall_time,
                self.prefs.bits(),
            ),
            (self.workspaces.len(), self.current, ws.active, behind),
            (front.map(|(w, _)| (w.id, w.app)), self.search_open),
            (self.control_open, self.wifi_sign.map(|s| s as u8)),
        ));
        if stage == Stage::Under {
            return under;
        }
        let inside = |w: &Window| self.content_key(w.app);
        let split = self.content_is_apart((w, h), k);
        let apps: Vec<_> = ws.windows.iter().map(|w| w.app).collect();
        let front = front.map(|(w, r)| (*r, (!split).then(|| inside(w)), self.typing()));
        let shell = Key::of((under, apps, front));
        if stage == Stage::Shell {
            return shell;
        }
        let content = rects.last().map(|(w, _)| inside(w));
        {
            let cards = self.notifications.iter().map(|n| (&n.title, &n.body));
            Key::of((shell, content, cards.collect::<Vec<_>>()))
        }
    }

    /// Whether what is typed goes to the active window, and not to a panel over it.
    pub(crate) fn typing(&self) -> bool {
        !self.control_open && !self.search_open && !self.page_open()
    }

    /// Whether the inside of the front window can be drawn after the dock: not when the
    /// dock or its shadow lies over it.
    fn content_is_apart(&self, (w, h): (i32, i32), k: i32) -> bool {
        let shelf = dock_rect(w, h, k);
        let reach = 24 * k;
        let around = Rect::new(
            shelf.x - reach,
            shelf.y - 12 * k,
            shelf.w + 2 * reach,
            shelf.h + 40 * k,
        );
        let rects = self.window_rects((w, h), k);
        !rects.last().is_some_and(|&(_, r)| overlap(r, around))
    }

    fn draw_front(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let rects = self.window_rects((c.width(), c.height()), k);
        if let Some(&(win, r)) = rects.last() {
            self.draw_content(c, win, r, k, p);
        }
    }

    /// Draws up to `to` on a picture that has come to `from`; from the wallpaper if `None`.
    /// `empty` gets the desktop without windows, for their glass, and must hold it when the
    /// drawing goes on from behind the front window.
    fn draw_stages(
        &self,
        c: &mut Canvas<'_>,
        from: Option<Stage>,
        to: Stage,
        empty: &mut Option<Vec<u32>>,
    ) {
        let (w, h) = (c.width(), c.height());
        let k = self.k();
        let p = self.appearance().palette();
        let apart = self.content_is_apart((w, h), k);
        if from.is_none() {
            self.draw_backdrop(c, k);
            self.draw_bar(c, k, p);
            let any = !self.window_rects((w, h), k).is_empty();
            *empty = any.then(|| c.pixels().to_vec());
            self.draw_windows_behind(c, empty.as_deref(), k, p);
        }
        if to == Stage::Under {
            return;
        }
        if matches!(from, None | Some(Stage::Under)) {
            self.draw_front_frame(c, empty.as_deref(), k, p);
            if !apart {
                self.draw_front(c, k, p);
            }
            self.draw_dock(c, k, p);
        }
        if to == Stage::Shell {
            return;
        }
        if apart {
            self.draw_front(c, k, p);
        }
        self.draw_control(c, k, p);
        self.draw_page(c, k, p, false);
        self.draw_overview(c, k, p);
        // A notification is for now: it lies over what is dimmed.
        self.draw_notifications(c, k, p);
        self.hide_covered_caret(w, h, k);
    }

    /// Everything above the wallpaper, so a caller can keep the wallpaper and
    /// repaint only this.
    pub fn render_over(&self, c: &mut Canvas<'_>) {
        self.render_without_caret(c);
        if let Some(caret) = self.caret() {
            caret.draw(c);
        }
    }

    /// [`Self::render_over`] while the caret is hidden.
    pub fn render_without_caret(&self, c: &mut Canvas<'_>) {
        self.caret.set(None);
        if self.sign_in_shows() {
            self.draw_sign_in(c);
            return;
        }
        self.draw_stages(c, None, Stage::BehindSearch, &mut None);
        self.draw_search(c);
    }

    fn draw_search(&self, c: &mut Canvas<'_>) {
        let k = self.k();
        self.draw_finder(c, k, self.appearance().palette());
    }

    /// The same picture as [`Self::render_without_caret`] gives over `wallpaper`, on a
    /// canvas that still holds the one before it. What did not change since then is taken
    /// from `layers`. Returns the part of the canvas that was drawn, or `None` for all.
    pub fn render_layers(
        &self,
        c: &mut Canvas<'_>,
        wallpaper: &[u32],
        layers: &mut Layers,
        keep: bool,
    ) -> Option<Rect> {
        let size = (c.width(), c.height());
        let k = self.k();
        if self.sign_in_shows() {
            // Nothing drawn before the lock is kept or shown.
            layers.kept = None;
            layers.plain = None;
            c.copy_from(wallpaper);
            self.caret.set(None);
            self.draw_sign_in(c);
            return None;
        }
        let quiet = !self.control_open && !self.page_open() && !self.overview_open;
        let shell = self.stage_key(Stage::Shell, size, k);
        let apart = self.content_is_apart(size, k);
        let plain = quiet && !self.search_open && self.notifications.is_empty() && apart;
        // A panel is open: what is under it is drawn again each time, but from the shell.
        let want = if self.search_open && quiet {
            Stage::BehindSearch
        } else if self.dragging.is_some() {
            Stage::Under
        } else {
            Stage::Shell
        };
        let mut from = layers
            .kept
            .filter(|&(stage, key)| {
                (stage != Stage::BehindSearch || want == Stage::BehindSearch)
                    && key == self.stage_key(stage, size, k)
                    && layers.pixels.len() == c.pixels().len()
            })
            .map(|(stage, _)| stage);
        let was_plain = layers.plain.take();
        layers.plain = plain.then_some(shell);
        if from == Some(Stage::Shell) && plain && was_plain == Some(shell) {
            // Only the inside of the front window can differ.
            let r = self
                .window_rects(size, k)
                .last()
                .map_or(Rect::new(0, 0, 0, 0), |&(_, r)| r);
            c.copy_part(&layers.pixels, r);
            self.caret.set(None);
            self.draw_front(c, k, self.appearance().palette());
            return Some(r);
        }
        // Kept pixels of a window under the dock hold its text already, so the caret in
        // it is not noted again by drawing.
        self.caret.set(
            layers
                .caret
                .filter(|_| from == Some(Stage::Shell) && !apart),
        );
        c.copy_from(if from.is_some() {
            &layers.pixels
        } else {
            wallpaper
        });
        if from != Some(want) {
            // On the way to what is kept for next time, unless that is further back.
            if !(want == Stage::Under && from == Some(Stage::Shell)) {
                self.draw_stages(c, from, want, &mut layers.empty);
                from = Some(want);
                layers.keep(want, self.stage_key(want, size, k), c, keep);
                layers.caret = self.caret.get().filter(|_| !apart);
            }
        }
        if from != Some(Stage::BehindSearch) {
            self.draw_stages(c, from, Stage::BehindSearch, &mut layers.empty);
        }
        if want != Stage::Under {
            layers.empty = None;
        }
        self.draw_search(c);
        None
    }

    /// What the pointer is over that answers a click, and how round it is. Whoever shows the
    /// picture lights it up.
    pub fn hover(&self, x: i32, y: i32) -> Option<Light> {
        // Nothing of the desktop is under the pointer behind the sign-in screen.
        if self.sign_in_shows() {
            return None;
        }
        let (rect, radius) = self.hover_place(x, y)?;
        // White cannot be seen on what is nearly white already.
        let (color, mut alpha) = match self.theme {
            Theme::Dark => (Color::rgb(255, 255, 255), 34),
            Theme::Light => (Color::rgb(16, 24, 32), 30),
        };
        if self.prefs.contrast() {
            alpha *= 2;
        }
        Some(Light {
            rect,
            radius,
            color,
            alpha,
        })
    }

    fn hover_place(&self, x: i32, y: i32) -> Option<(Rect, i32)> {
        let (w, h, k) = (self.viewport_w, self.viewport_h, self.k());
        if self.dragging.is_some() {
            return None;
        }
        let first = |mut rects: &mut dyn Iterator<Item = Rect>, radius: i32| {
            let hit = Iterator::find(&mut rects, |&r| inside(r, x, y));
            hit.map(|r| (r, radius * k))
        };
        let bar = [
            control::search_button_rect(w, k),
            control::control_button_rect(w, k),
        ];
        let wifi = self.wifi_sign.map(|_| control::wifi_button_rect(w, k));
        if let Some(hit) = first(&mut bar.into_iter().chain(wifi), 9) {
            return Some(hit);
        }
        if self.overview_open && y >= panel_h(k) {
            return self.overview_hover(x, y).map(|r| (r, 14 * k));
        }
        if self.control_open {
            return first(
                &mut (0..control::ITEMS).map(|i| control::item_rect(i, w, k)),
                12,
            );
        }
        if let Some(over) = self.page_hover(x, y) {
            return over.map(|r| (r, 10 * k));
        }
        if self.search_open {
            return self.finder_hover(x, y).map(|r| (r, 11 * k));
        }
        if let Some(i) = self.notification_at(x, y) {
            return Some((notification_rect(i, w, h, k), radius::LARGE as i32 * k));
        }
        let count = self.workspaces.len();
        let mut spaces = (0..count)
            .map(|i| workspace_button_rect(i, k))
            .chain([new_workspace_button_rect(count, k)])
            .map(|r| Rect::new(r.x, 8 * k, r.w, panel_h(k) - 16 * k));
        if let Some(hit) = first(&mut spaces, 8) {
            return Some(hit);
        }
        if let Some(hit) = first(
            &mut (0..AppId::ALL.len()).map(|i| dock_button_rect(i, w, h, k)),
            11,
        ) {
            return Some(hit);
        }
        // What lies over a window: light on something half covered would fall on the cover.
        let mut over = vec![dock_rect(w, h, k)];
        over.extend((0..self.notifications.len().min(3)).map(|i| notification_rect(i, w, h, k)));
        let bare = |hit: Option<(Rect, i32)>, over: &[Rect]| {
            hit.filter(|(r, _)| !over.iter().any(|&o| overlap(o, *r)))
        };
        for (win, r) in self.window_rects((w, h), k).into_iter().rev() {
            if !inside(r, x, y) {
                over.push(r);
                continue;
            }
            // The three round buttons of a window are pictures of their own: no light is
            // laid over them (the owner's wish).
            if y < r.y + TITLE_H * k {
                return None;
            }
            // What lights up inside an app of its own process is its own business.
            if self.is_hosted(win.app) {
                return None;
            }
            let content = window_content(r, k);
            let hit = match win.app {
                AppId::Calculator => first(
                    &mut (0..CALC_KEYS.len()).map(|i| calc_key_rect(content, i, k)),
                    10,
                ),
                AppId::Settings if inside(content, x, y) => first(
                    &mut (0..ROWS.len()).map(|i| {
                        let r = settings_row_rect(content, i, k);
                        Rect::new(r.x + 3 * k, r.y + 3 * k, r.w - 6 * k, r.h - 6 * k)
                    }),
                    9,
                ),
                AppId::Files if inside(content, x, y) => {
                    let side = files_columns(content, k).sidebar;
                    let places = (0..PLACES.len())
                        .filter_map(|i| side.map(|side| files_place_rect(content, i, side, k)));
                    let rows = files_in(self.files_place).len();
                    let rows = (0..rows).map(|i| files_row_rect(content, i, k));
                    first(&mut places.chain(rows), 8)
                }
                _ => None,
            };
            return bare(hit, &over);
        }
        let hit = first(&mut (0..COLUMN.len()).map(|i| column_rect(i, k)), 11);
        bare(hit, &over)
    }

    /// The pointer moved with the button down. `true` when a window moved with it.
    pub fn drag(&mut self, x: i32, y: i32) -> bool {
        let Some((id, dx, dy)) = self.dragging else {
            return false;
        };
        let area = desktop_area(self.viewport_w, self.viewport_h, self.k());
        let ws = self.workspace_mut();
        let floats = ws.layout == LayoutMode::Floating;
        let Some(win) = ws.windows.iter_mut().find(|w| w.id == id) else {
            return false;
        };
        let to = Some((x - dx - area.x, y - dy - area.y));
        if !floats || win.maximized || win.moved == to {
            return false;
        }
        win.moved = to;
        true
    }

    /// The button was let go.
    pub fn drop_window(&mut self) {
        self.dragging = None;
    }
}
