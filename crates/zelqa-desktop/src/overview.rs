// SPDX-License-Identifier: Apache-2.0
//! All the workspaces at once, the shortcuts that move between them, and the wheel.
//!
//! A trackpad's gestures for this stay with the machine ZELQA runs in when it is a
//! virtual one, so each has a shortcut: Ctrl+Alt with an arrow. Left and right go to the
//! workspace beside, up shows them all, down puts that away.

use crate::hosted::AppEvent;
use crate::{Desktop, Key, draw_text, inside, look, panel_h, style, text_w};
use zelqa_design::{Palette, type_scale as ts};
use zelqa_gfx::{Canvas, Rect};

/// How far one notch of the wheel goes, at scale 1.
const NOTCH: i32 = 48;

impl Desktop {
    /// Says whether Alt is held, for the keys that follow.
    pub fn set_held_alt(&mut self, alt: bool) {
        self.held_alt = alt;
    }

    pub fn overview_open(&self) -> bool {
        self.overview_open
    }

    pub fn toggle_overview(&mut self) {
        let open = !self.overview_open;
        self.close_overlays();
        self.overview_open = open;
    }

    /// `true` when `key` was one of the desktop's own.
    pub(crate) fn shortcut_of_the_desktop(&mut self, key: Key) -> bool {
        let both = self.held_alt && self.hosted.held_keys.1;
        // While all are shown the keyboard is for choosing among them: nothing gets to
        // the windows that are behind.
        if !self.overview_open && !both {
            return false;
        }
        match key {
            Key::Left => {
                let to = self.current.saturating_sub(1);
                self.switch_workspace(to);
            }
            Key::Right => {
                self.switch_workspace(self.current + 1);
            }
            Key::Up if !self.overview_open => self.toggle_overview(),
            Key::Down if both => self.overview_open = false,
            Key::Escape | Key::Enter => self.overview_open = false,
            _ => return self.overview_open,
        }
        true
    }

    /// The wheel turned by `steps` notches with the pointer at (`x`, `y`): the app whose
    /// window is there hears of it. `true` when something is to be drawn again.
    pub fn wheel(&mut self, x: i32, y: i32, steps: i32) -> bool {
        if self.sign_in_shows() {
            return false;
        }
        let steps = if self.prefs.natural() { -steps } else { steps };
        if self.overview_open || self.control_open || self.search_open || self.page_open() {
            return false;
        }
        let k = self.k();
        let size = (self.viewport_w, self.viewport_h);
        let under = self
            .window_rects(size, k)
            .iter()
            .rev()
            .find(|(_, r)| inside(*r, x, y))
            .map(|&(win, r)| (win.app, crate::hosted::body(r, k)));
        let Some((app, body)) = under.filter(|u| self.is_hosted(u.0)) else {
            return false;
        };
        // Away from the user shows what is above.
        self.hosted.queue.push(AppEvent::Wheel {
            app,
            x: x - body.x,
            y: y - body.y,
            dy: -steps.clamp(-16, 16) * NOTCH * k,
        });
        false
    }

    /// Where the card of workspace `index` is in the overview.
    pub fn overview_card(&self, index: usize) -> Option<Rect> {
        let count = self.workspaces.len() as i32;
        let (w, h) = (self.viewport_w, self.viewport_h);
        let k = self.k();
        let gap = 16 * k;
        let wide = ((w - gap * (count + 1)) / count.max(1)).clamp(1, w / 3);
        let high = wide * h / w.max(1);
        let left = (w - count * wide - (count - 1) * gap) / 2;
        let i = i32::try_from(index).ok()?;
        (i < count).then(|| Rect::new(left + i * (wide + gap), (h - high) / 2, wide, high))
    }

    /// A click in the overview: on a card goes there, anywhere else puts it away.
    pub(crate) fn overview_pointer(&mut self, x: i32, y: i32) {
        let hit = (0..self.workspaces.len())
            .find(|&i| self.overview_card(i).is_some_and(|r| inside(r, x, y)));
        if let Some(i) = hit {
            self.switch_workspace(i);
        }
        self.overview_open = false;
    }

    pub(crate) fn overview_hover(&self, x: i32, y: i32) -> Option<Rect> {
        (0..self.workspaces.len())
            .filter_map(|i| self.overview_card(i))
            .find(|&r| inside(r, x, y))
    }

    pub(crate) fn draw_overview(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        if !self.overview_open {
            return;
        }
        let (w, h) = (c.width(), c.height());
        // Below the top bar, which goes on answering.
        let below = Rect::new(0, panel_h(k), w, h - panel_h(k));
        c.fill_round_rect(below, 0, p.background_bottom, 215);
        let small = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        for (i, ws) in self.workspaces.iter().enumerate() {
            let Some(card) = self.overview_card(i) else {
                continue;
            };
            let here = i == self.current;
            if here {
                let rim = Rect::new(
                    card.x - 3 * k,
                    card.y - 3 * k,
                    card.w + 6 * k,
                    card.h + 6 * k,
                );
                c.fill_round_rect(rim, 16 * k, p.signal, 255);
            }
            c.fill_round_rect(card, 14 * k, p.surface, 255);
            if p.is_high() && !here {
                look::outline(c, p, card, 14 * k, 255, k);
            }
            if ws.windows.iter().all(|win| win.minimized) {
                let at = card.x + (card.w - text_w("Tomt", small)) / 2;
                draw_text(
                    c,
                    "Tomt",
                    at,
                    card.y + card.h / 2 + 4 * k,
                    small,
                    p.text_muted,
                );
            }
            // Its windows, as small as the card is to the screen.
            let scale = |v: i32, of: i32, to: i32| {
                (i64::from(v) * i64::from(to) / i64::from(of.max(1))) as i32
            };
            for (win, r) in self.window_rects_of(ws, (w, h), k) {
                let small_window = Rect::new(
                    card.x + scale(r.x, w, card.w),
                    card.y + scale(r.y, h, card.h),
                    scale(r.w, w, card.w),
                    scale(r.h, h, card.h),
                );
                // A window with its title bar, and its app's sign in the middle.
                c.fill_round_rect(small_window, 6 * k, p.text, 46);
                if p.is_high() {
                    look::outline(c, p, small_window, 6 * k, 255, k);
                }
                let bar = (small_window.h / 10).max(4 * k);
                let top = Rect::new(small_window.x, small_window.y, small_window.w, bar);
                c.fill_round_rect(top, 4 * k, p.text, 50);
                let side = (small_window.w.min(small_window.h) / 3).min(40 * k);
                if side >= 12 * k {
                    let sign = Rect::new(
                        small_window.x + (small_window.w - side) / 2,
                        small_window.y + (small_window.h - side) / 2 - 8 * k,
                        side,
                        side,
                    );
                    look::app_icon(c, p, win.app, sign, k);
                    let name = self.window_title(win.app);
                    if text_w(name, small) + 8 * k <= small_window.w {
                        let at = small_window.x + (small_window.w - text_w(name, small)) / 2;
                        draw_text(c, name, at, sign.y + sign.h + 16 * k, small, p.text);
                    }
                }
            }
            let label = ws.name.as_str();
            let at = card.x + (card.w - text_w(label, small)) / 2;
            draw_text(c, label, at, card.y + card.h + 22 * k, small, p.text);
        }
    }
}
