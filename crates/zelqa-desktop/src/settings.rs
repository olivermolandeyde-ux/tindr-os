// SPDX-License-Identifier: Apache-2.0
//! The Settings window: cards of rows, each with an icon, a name and its control.

use super::*;

const ROW_H: i32 = 42;
/// Space between the card of values and the card of panels.
const CARD_GAP: i32 = 14;
/// A wallpaper picture and the space after it.
const THUMB: (i32, i32, i32) = (48, 30, 8);

/// Row `i` inside the content area `content`.
pub(crate) fn settings_row_rect(content: Rect, i: usize, k: i32) -> Rect {
    let gap = if i < SETTINGS_PANELS { 0 } else { CARD_GAP };
    Rect::new(
        content.x,
        content.y + (i as i32 * ROW_H + gap) * k,
        content.w,
        ROW_H * k,
    )
}

/// Picture `choice` on the background row, when the window is wide enough for all.
fn thumb_rect(content: Rect, choice: usize, k: i32) -> Option<Rect> {
    let (w, h, gap) = THUMB;
    let count = look::WALLPAPERS.len() as i32;
    let row = settings_row_rect(content, 3, k);
    let all = (count * (w + gap) - gap + 14) * k;
    (row.w >= all + 160 * k).then(|| {
        Rect::new(
            row.x + row.w - all + choice as i32 * (w + gap) * k,
            row.y + (row.h - h * k) / 2,
            w * k,
            h * k,
        )
    })
}

/// The wallpaper whose picture is at (`x`, `y`).
pub(crate) fn thumb_at(content: Rect, x: i32, y: i32, k: i32) -> Option<usize> {
    (0..look::WALLPAPERS.len())
        .find(|&i| thumb_rect(content, i, k).is_some_and(|r| inside(r, x, y)))
}

impl Desktop {
    /// The content area of the Settings window, when it is open.
    fn settings_content(&self) -> Option<Rect> {
        let k = self.k();
        let ws = self.workspace();
        let visible: Vec<&Window> = ws.windows.iter().filter(|w| !w.minimized).collect();
        let (index, win) = visible
            .iter()
            .enumerate()
            .find(|(_, w)| w.app == AppId::Settings)?;
        let area = desktop_area(self.viewport_w, self.viewport_h, k);
        let r = window_rect(win, index, visible.len(), area, k, ws.layout);
        Some(window_content(r, k))
    }

    /// The name on settings row `row`, when Settings is open: a click there acts on
    /// the row itself, not on one of its pictures.
    pub fn settings_row_center(&self, row: usize) -> Option<(i32, i32)> {
        let k = self.k();
        let r = settings_row_rect(self.settings_content()?, row, k);
        Some((r.x + 80 * k, r.y + r.h / 2))
    }

    /// The picture of wallpaper `choice` in Settings, when it is shown.
    pub fn wallpaper_thumb_center(&self, choice: usize) -> Option<(i32, i32)> {
        thumb_rect(self.settings_content()?, choice, self.k()).map(center)
    }

    /// Changes the background to `choice`, which Undo can take back.
    pub(crate) fn pick_wallpaper(&mut self, choice: usize) {
        let before = self.undo_snapshot();
        self.wallpaper = choice % look::WALLPAPERS.len();
        if self.undo_snapshot() != before {
            self.undo_stack.record(&before);
            self.history_last_action = String::from("settings");
        }
    }

    pub(crate) fn draw_settings(&self, c: &mut Canvas<'_>, r: Rect, k: i32, p: &Palette) {
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        let caption = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        for (from, to) in [(0, SETTINGS_PANELS), (SETTINGS_PANELS, SETTINGS_ROWS.len())] {
            let first = settings_row_rect(r, from, k);
            let h = (to - from) as i32 * ROW_H * k;
            look::card(c, p, Rect::new(first.x, first.y, first.w, h), k);
        }
        for (i, name) in SETTINGS_ROWS.iter().enumerate() {
            let row = settings_row_rect(r, i, k);
            if i != 0 && i != SETTINGS_PANELS {
                let inset = if row.w >= 260 * k { 48 } else { 14 } * k;
                let line = Rect::new(row.x + inset, row.y, row.w - inset, k);
                c.fill_round_rect(line, 0, p.glass_edge, 22);
            }
            if i == self.settings_index {
                let mark = Rect::new(row.x + 3 * k, row.y + 3 * k, row.w - 6 * k, row.h - 6 * k);
                c.fill_round_rect(mark, 9 * k, p.accent, 34);
            }
            // A narrow window keeps the names and the controls, and lets the icons go.
            let icons = row.w >= 260 * k;
            let face = Rect::new(row.x + 10 * k, row.y + 7 * k, 28 * k, 28 * k);
            if icons {
                look::metal(c, p, face, 8 * k, false, k);
                let ink = Theme::Dark.appearance().palette().text;
                control::draw_glyph(c, control::ROW_GLYPHS[i], face, 16 * k, ink);
            }
            let at = row.x + if icons { 50 } else { 14 } * k;
            draw_text(c, name, at, row.y + 26 * k, body, p.text);
            let right = row.x + row.w - 14 * k;
            match i {
                3 if thumb_rect(r, 0, k).is_some() => {
                    for choice in 0..look::WALLPAPERS.len() {
                        let Some(at) = thumb_rect(r, choice, k) else {
                            continue;
                        };
                        if choice == self.wallpaper {
                            let ring =
                                Rect::new(at.x - 3 * k, at.y - 3 * k, at.w + 6 * k, at.h + 6 * k);
                            c.fill_round_rect(ring, 8 * k, p.accent_strong, 255);
                        }
                        look::thumbnail(c, choice, at, 6 * k);
                    }
                }
                3 => {
                    let value = look::WALLPAPERS[self.wallpaper].0;
                    let x = right - text_w(value, caption);
                    draw_text(c, value, x, row.y + 25 * k, caption, p.text_muted);
                }
                _ if i < SETTINGS_PANELS => {
                    let track = Rect::new(right - 42 * k, row.y + 9 * k, 42 * k, 24 * k);
                    look::switch(c, p, track, self.switch_on(i), k);
                }
                _ => {
                    let at = Rect::new(right - 12 * k, row.y, 12 * k, row.h);
                    control::draw_chevron(c, at, k, p.text_muted);
                }
            }
        }
    }
}
