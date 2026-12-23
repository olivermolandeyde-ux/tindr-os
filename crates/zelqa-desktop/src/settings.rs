// SPDX-License-Identifier: Apache-2.0
//! The Settings window: cards of rows, each with an icon, a name and its control.

use super::*;

/// The rows, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    DarkTheme,
    Motion,
    Notices,
    Wallpaper,
    Tiling,
    Backup,
    Access,
    Session,
    History,
}

pub(crate) const ROWS: [Row; 9] = [
    Row::DarkTheme,
    Row::Motion,
    Row::Notices,
    Row::Wallpaper,
    Row::Tiling,
    Row::Backup,
    Row::Access,
    Row::Session,
    Row::History,
];
/// Rows from here on open a panel instead of changing a value.
const PANELS: usize = 5;

impl Row {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Row::DarkTheme => "Mørkt tema",
            Row::Motion => "Animasjoner",
            Row::Notices => "Varsler",
            Row::Wallpaper => "Bakgrunn",
            Row::Tiling => "Side om side",
            Row::Backup => "Sikkerhetskopi",
            Row::Access => "Tilganger",
            Row::Session => "Økt",
            Row::History => "Historikk",
        }
    }

    /// Other words people look for this row with.
    pub(crate) fn also(self) -> &'static str {
        match self {
            Row::DarkTheme => "lyst natt dark mode farger",
            Row::Motion => "bevegelse effekter",
            Row::Notices => "notifikasjoner beskjeder",
            Row::Wallpaper => "wallpaper skrivebordsbilde",
            Row::Tiling => "flis vinduer dele skjerm",
            Row::Backup => "backup kopi",
            Row::Access => "tillatelser rettigheter personvern sikkerhet",
            Row::Session => "gjenopprett session",
            Row::History => "angre gjør om undo",
        }
    }

    /// Whether this row opens a page instead of changing a value.
    pub(crate) fn opens_page(self) -> bool {
        self as usize >= PANELS
    }

    pub(crate) fn icon(self) -> LineIcon {
        match self {
            Row::DarkTheme => LineIcon::Moon,
            Row::Motion => LineIcon::Motion,
            Row::Notices => LineIcon::Bell,
            Row::Wallpaper => LineIcon::Picture,
            Row::Tiling => LineIcon::Tiles,
            Row::Backup => LineIcon::Archive,
            Row::Access => LineIcon::Lock,
            Row::Session => LineIcon::Window,
            Row::History => LineIcon::Undo,
        }
    }
}

const ROW_H: i32 = 40;
/// Space between the card of values and the card of panels.
const CARD_GAP: i32 = 12;
/// A wallpaper picture and the space after it.
const THUMB: (i32, i32, i32) = (48, 30, 8);

/// Rows are a little lower when the window cannot be as tall as they would like.
fn row_h(content: Rect, k: i32) -> i32 {
    ((content.h - CARD_GAP * k) / ROWS.len() as i32).clamp(28 * k, ROW_H * k)
}

/// Row `i` inside the content area `content`.
pub(crate) fn settings_row_rect(content: Rect, i: usize, k: i32) -> Rect {
    let gap = if i < PANELS { 0 } else { CARD_GAP };
    let row_h = row_h(content, k);
    Rect::new(
        content.x,
        content.y + i as i32 * row_h + gap * k,
        content.w,
        row_h,
    )
}

/// Picture `choice` on the background row, when the window is wide enough for all.
fn thumb_rect(content: Rect, choice: usize, k: i32) -> Option<Rect> {
    let (w, h, gap) = THUMB;
    let count = look::WALLPAPERS.len() as i32;
    let row = settings_row_rect(content, Row::Wallpaper as usize, k);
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

/// Height the content area needs for every row.
pub(crate) const LIST_H: i32 = ROWS.len() as i32 * ROW_H + CARD_GAP;

/// The wallpaper whose picture is at (`x`, `y`).
pub(crate) fn thumb_at(content: Rect, x: i32, y: i32, k: i32) -> Option<usize> {
    (0..look::WALLPAPERS.len())
        .find(|&i| thumb_rect(content, i, k).is_some_and(|r| inside(r, x, y)))
}

impl Desktop {
    /// The content area of the Settings window, when it is open.
    pub(crate) fn settings_content(&self) -> Option<Rect> {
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
    pub fn settings_row_center(&self, row: Row) -> Option<(i32, i32)> {
        let k = self.k();
        let r = settings_row_rect(self.settings_content()?, row as usize, k);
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
        if self.page_in_settings() {
            self.draw_page(c, k, p, true);
            return;
        }
        // Smaller words when the window is narrow, so they stay clear of the switches.
        let size = if r.w < 230 * k { ts::CAPTION } else { ts::BODY };
        let body = style(size, ts::WEIGHT_REGULAR, k);
        let caption = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        for (from, to) in [(0, PANELS), (PANELS, ROWS.len())] {
            let first = settings_row_rect(r, from, k);
            let h = (to - from) as i32 * first.h;
            look::card(c, p, Rect::new(first.x, first.y, first.w, h), k);
        }
        for (i, which) in ROWS.into_iter().enumerate() {
            let row = settings_row_rect(r, i, k);
            let mid = row.y + row.h / 2;
            if i != 0 && i != PANELS {
                let inset = 48 * k;
                let line = Rect::new(row.x + inset, row.y, row.w - inset, k);
                c.fill_round_rect(line, 0, p.line, 200);
            }
            if i == self.settings_index {
                let mark = Rect::new(row.x + 3 * k, row.y + 3 * k, row.w - 6 * k, row.h - 6 * k);
                c.fill_round_rect(mark, 9 * k, p.accent, 34);
            }
            let face = Rect::new(row.x + 10 * k, mid - 14 * k, 28 * k, 28 * k);
            let ink = look::metal(c, p, face, 8 * k, false, k);
            line_icons::draw(c, which.icon(), face, 16 * k, ink);
            let at = row.x + 48 * k;
            draw_text(c, which.name(), at, mid + 5 * k, body, p.text);
            let right = row.x + row.w - 14 * k;
            match which {
                Row::Wallpaper if thumb_rect(r, 0, k).is_some() => {
                    for choice in 0..look::WALLPAPERS.len() {
                        let Some(at) = thumb_rect(r, choice, k) else {
                            continue;
                        };
                        look::picture(c, p, choice, at, choice == self.wallpaper, k);
                    }
                }
                Row::Wallpaper => {
                    let value = look::WALLPAPERS[self.wallpaper].0;
                    let x = right - text_w(value, caption);
                    draw_text(c, value, x, mid + 5 * k, caption, p.text_muted);
                }
                _ if i < PANELS => {
                    let track = Rect::new(right - 40 * k, mid - 11 * k, 40 * k, 22 * k);
                    look::switch(c, p, track, self.switch_on(which), k);
                }
                _ => {
                    let at = Rect::new(right - 12 * k, row.y, 12 * k, row.h);
                    line_icons::draw_chevron(c, at, k, p.text_muted);
                }
            }
        }
    }
}
