// SPDX-License-Identifier: Apache-2.0
//! The control center: the switches and tools people reach for often, behind one
//! icon in the top bar. Everything else is a row in Settings.

use super::*;

/// What a click on an item does.
#[derive(Clone, Copy)]
enum Act {
    /// Flips this row of Settings and shows whether it is on.
    Switch(usize),
    /// Steps this row of Settings to its next value.
    Next(usize),
    /// Opens this tool's own panel.
    Open(Tool),
    Settings,
}

/// The items. The first row is icons alone; the second holds the ones an icon does
/// not explain, with their names under them. Every item has a name for a screen reader.
const ITEMS: [(&str, Glyph, Act); 10] = [
    ("Mørkt tema", Glyph::Moon, Act::Switch(0)),
    ("Varsler", Glyph::Bell, Act::Switch(2)),
    ("Apper", Glyph::Grid, Act::Open(Tool::Palette)),
    ("Angre", Glyph::Undo, Act::Open(Tool::History)),
    ("Innstillinger", Glyph::Gear, Act::Settings),
    ("Animasjoner", Glyph::Motion, Act::Switch(1)),
    ("Side om side", Glyph::Tiles, Act::Switch(4)),
    ("Bakgrunn", Glyph::Picture, Act::Next(3)),
    ("Utklipp", Glyph::Clipboard, Act::Open(Tool::Clipboard)),
    ("Tidsreise", Glyph::Clock, Act::Open(Tool::TimeTravel)),
];
/// Items in the first row.
const PLAIN: usize = 5;

/// The icon of each Settings row.
pub(crate) const ROW_GLYPHS: [Glyph; SETTINGS_ROWS.len()] = [
    Glyph::Moon,
    Glyph::Motion,
    Glyph::Bell,
    Glyph::Picture,
    Glyph::Tiles,
    Glyph::Archive,
    Glyph::Lock,
    Glyph::Window,
];

/// What the top bar's icons and the control center can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Search,
    Palette,
    Clipboard,
    History,
    TimeTravel,
    Tiling,
    Session,
    Access,
    Backup,
}

/// Icon button `slot` in the top bar, counted from the right edge.
fn bar_button_rect(slot: i32, w: i32, k: i32) -> Rect {
    let side = 28 * k;
    Rect::new(
        w - 12 * k - side - slot * (side + 6 * k),
        (panel_h(k) - side) / 2,
        side,
        side,
    )
}

pub(crate) fn control_button_rect(w: i32, k: i32) -> Rect {
    bar_button_rect(0, w, k)
}

pub(crate) fn search_button_rect(w: i32, k: i32) -> Rect {
    bar_button_rect(1, w, k)
}

pub(crate) fn panel_rect(w: i32, k: i32) -> Rect {
    Rect::new(w - 432 * k, panel_h(k) + 8 * k, 420 * k, 166 * k)
}

/// The button face of item `index`.
pub(crate) fn item_rect(index: usize, w: i32, k: i32) -> Rect {
    let panel = panel_rect(w, k);
    let (count, column, y) = if index < PLAIN {
        (PLAIN, index, 16)
    } else {
        (ITEMS.len() - PLAIN, index - PLAIN, 80)
    };
    let cell = (panel.w - 16 * k) / count as i32;
    Rect::new(
        panel.x + 8 * k + column as i32 * cell + (cell - 48 * k) / 2,
        panel.y + y * k,
        48 * k,
        48 * k,
    )
}

/// The line icons of the top bar and the control center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Glyph {
    Search,
    Sliders,
    Moon,
    Bell,
    Motion,
    Tiles,
    Grid,
    Clipboard,
    Undo,
    Clock,
    Gear,
    Picture,
    Archive,
    Lock,
    Window,
}

/// Points on a circle, in tenths of a glyph unit: 16 steps from three o'clock, clockwise.
const CIRCLE: [(i32, i32); 17] = [
    (1000, 0),
    (924, 383),
    (707, 707),
    (383, 924),
    (0, 1000),
    (-383, 924),
    (-707, 707),
    (-924, 383),
    (-1000, 0),
    (-924, -383),
    (-707, -707),
    (-383, -924),
    (0, -1000),
    (383, -924),
    (707, -707),
    (924, -383),
    (1000, 0),
];

/// Draws `glyph` with thin round strokes on a 24×24 grid centred in `r`; `size` is
/// the grid's side in pixels.
pub(crate) fn draw_glyph(
    c: &mut Canvas<'_>,
    glyph: Glyph,
    r: Rect,
    size: i32,
    color: zelqa_design::Color,
) {
    // Grid coordinates are in tenths, so 240 is the whole side; the canvas takes 1/256 px.
    let (ox, oy) = ((2 * r.x + r.w - size) * 128, (2 * r.y + r.h - size) * 128);
    let at = |(x, y): (i32, i32)| (ox + x * size * 256 / 240, oy + y * size * 256 / 240);
    let width = 18 * size * 256 / 240;
    let mut line = |pts: &[(i32, i32)]| {
        let pts: Vec<(i32, i32)> = pts.iter().map(|&p| at(p)).collect();
        c.stroke(&pts, width, color, 255);
    };
    let arc = |cx: i32, cy: i32, radius: i32, from: usize, to: usize| -> Vec<(i32, i32)> {
        (from..=to)
            .map(|i| {
                let (x, y) = CIRCLE[i % 16];
                (cx + x * radius / 1000, cy + y * radius / 1000)
            })
            .collect()
    };
    let square = |x: i32, y: i32, side_x: i32, side_y: i32| {
        [
            (x, y),
            (x + side_x, y),
            (x + side_x, y + side_y),
            (x, y + side_y),
            (x, y),
        ]
    };
    match glyph {
        Glyph::Search => {
            line(&arc(105, 105, 65, 0, 16));
            line(&[(153, 153), (205, 205)]);
        }
        Glyph::Sliders => {
            line(&[(35, 80), (120, 80)]);
            line(&arc(145, 80, 25, 0, 16));
            line(&[(170, 80), (205, 80)]);
            line(&[(35, 160), (70, 160)]);
            line(&arc(95, 160, 25, 0, 16));
            line(&[(120, 160), (205, 160)]);
        }
        Glyph::Moon => {
            // Outer edge the long way round, inner edge back.
            let mut pts = arc(115, 125, 80, 0, 12);
            pts.extend([(98, 75), (105, 105), (130, 132), (163, 140), (195, 125)]);
            line(&pts);
        }
        Glyph::Bell => {
            let mut pts = vec![(45, 170), (65, 145), (65, 100)];
            pts.extend(arc(120, 95, 55, 8, 16));
            pts.extend([(175, 145), (195, 170), (45, 170)]);
            line(&pts);
            line(&[(105, 200), (120, 205), (135, 200)]);
        }
        Glyph::Motion => {
            line(&[(35, 75), (115, 75)]);
            line(&[(55, 120), (110, 120)]);
            line(&[(35, 165), (115, 165)]);
            line(&[(145, 65), (200, 120), (145, 175)]);
        }
        Glyph::Tiles => {
            line(&square(35, 50, 170, 140));
            line(&[(120, 50), (120, 190)]);
        }
        Glyph::Grid => {
            for (x, y) in [(40, 40), (135, 40), (40, 135), (135, 135)] {
                line(&square(x, y, 65, 65));
            }
        }
        Glyph::Clipboard => {
            line(&[
                (85, 50),
                (50, 50),
                (50, 210),
                (190, 210),
                (190, 50),
                (155, 50),
            ]);
            line(&square(85, 32, 70, 36));
            line(&[(85, 115), (155, 115)]);
            line(&[(85, 155), (135, 155)]);
        }
        Glyph::Undo => {
            line(&[(80, 45), (40, 85), (80, 125)]);
            let mut pts = vec![(40, 85), (140, 85)];
            pts.extend(arc(140, 140, 55, 12, 20));
            pts.push((90, 195));
            line(&pts);
        }
        Glyph::Clock => {
            line(&arc(120, 120, 85, 0, 16));
            line(&[(120, 70), (120, 120), (155, 140)]);
        }
        Glyph::Gear => {
            line(&arc(120, 120, 60, 0, 16));
            line(&arc(120, 120, 22, 0, 16));
            for i in 0..8 {
                let (x, y) = CIRCLE[i * 2];
                line(&[
                    (120 + x * 62 / 1000, 120 + y * 62 / 1000),
                    (120 + x * 88 / 1000, 120 + y * 88 / 1000),
                ]);
            }
        }
        Glyph::Picture => {
            line(&square(35, 45, 170, 150));
            line(&[(35, 175), (90, 115), (130, 155), (155, 130), (205, 175)]);
            line(&arc(150, 88, 14, 0, 16));
        }
        Glyph::Archive => {
            line(&square(35, 45, 170, 45));
            line(&[(50, 90), (50, 200), (190, 200), (190, 90)]);
            line(&[(98, 130), (142, 130)]);
        }
        Glyph::Lock => {
            line(&square(50, 110, 140, 95));
            let mut pts = vec![(80, 110), (80, 80)];
            pts.extend(arc(120, 80, 40, 8, 16));
            pts.push((160, 110));
            line(&pts);
        }
        Glyph::Window => {
            line(&square(35, 45, 170, 150));
            line(&[(35, 88), (205, 88)]);
        }
    }
}

impl Desktop {
    /// Closes whatever panel is open over the desktop.
    pub(crate) fn close_overlays(&mut self) {
        self.control_open = false;
        self.palette_open = false;
        self.search_open = false;
        self.timetravel_open = false;
        self.history_open = false;
        self.clipboard_open = false;
        self.session_open = false;
        self.access_open = false;
        self.backup_open = false;
    }

    pub fn control_button_center(&self) -> (i32, i32) {
        center(control_button_rect(self.viewport_w, self.k()))
    }

    pub fn search_button_center(&self) -> (i32, i32) {
        center(search_button_rect(self.viewport_w, self.k()))
    }

    /// Centre of item `index` while the control center is open.
    pub fn control_item_center(&self, index: usize) -> Option<(i32, i32)> {
        (self.control_open && index < ITEMS.len())
            .then(|| center(item_rect(index, self.viewport_w, self.k())))
    }

    /// Opens or closes the control center.
    pub fn toggle_control(&mut self) {
        let open = !self.control_open;
        self.close_overlays();
        self.control_open = open;
        self.control_focus = None;
    }

    /// Whether the switch on Settings row `row` is on.
    pub(crate) fn switch_on(&self, row: usize) -> bool {
        match row {
            0 => matches!(self.theme, Theme::Dark),
            1 => self.animations,
            2 => self.notifications_enabled,
            _ => matches!(self.workspace().layout, LayoutMode::Tiling),
        }
    }

    fn control_activate(&mut self, index: usize) {
        match ITEMS[index].2 {
            // These leave the panel open, so several can be set in a row.
            Act::Switch(row) | Act::Next(row) => self.change_setting_undoable(row),
            Act::Open(Tool::Palette) => self.toggle_palette(),
            Act::Open(Tool::Clipboard) => self.toggle_clipboard(),
            Act::Open(Tool::History) => self.toggle_history(),
            Act::Open(_) => self.toggle_timetravel(),
            Act::Settings => {
                self.close_overlays();
                self.open_app(AppId::Settings);
            }
        }
    }

    pub(crate) fn control_key(&mut self, key: Key) {
        match key {
            Key::Escape => self.control_open = false,
            Key::Right | Key::Down | Key::Tab => {
                self.control_focus = Some(self.control_focus.map_or(0, |i| (i + 1) % ITEMS.len()));
            }
            Key::Left | Key::Up | Key::Backtab => {
                let last = ITEMS.len() - 1;
                self.control_focus = Some(
                    self.control_focus
                        .map_or(last, |i| (i + last) % ITEMS.len()),
                );
            }
            Key::Enter | Key::Space => {
                if let Some(index) = self.control_focus {
                    self.control_activate(index);
                }
            }
            _ => {}
        }
    }

    /// A click while the control center is open.
    pub(crate) fn control_pointer(&mut self, x: i32, y: i32) {
        let (w, k) = (self.viewport_w, self.k());
        if let Some(index) = (0..ITEMS.len()).find(|&i| inside(item_rect(i, w, k), x, y)) {
            self.control_activate(index);
        } else if !inside(panel_rect(w, k), x, y) {
            self.control_open = false;
        }
    }

    pub(crate) fn control_a11y(&self, out: &mut Vec<String>) {
        if !self.control_open {
            return;
        }
        let focus = self
            .control_focus
            .map_or(String::from("-"), |i| format!("{i}"));
        out.push(format!(
            "control open=true focus={focus} items={}",
            ITEMS.len()
        ));
        for (i, (name, _, act)) in ITEMS.iter().enumerate() {
            out.push(match act {
                Act::Switch(row) => {
                    let on = self.switch_on(*row);
                    format!("control-switch index={i} name=\"{name}\" on={on}")
                }
                _ => format!("control-button index={i} name=\"{name}\""),
            });
        }
    }

    /// The two icons at the right end of the top bar.
    pub(crate) fn draw_bar_buttons(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let w = c.width();
        for (r, glyph, open) in [
            (search_button_rect(w, k), Glyph::Search, self.search_open),
            (control_button_rect(w, k), Glyph::Sliders, self.control_open),
        ] {
            if open {
                c.fill_round_rect(r, radius::SMALL as i32 * k, p.accent, 200);
            }
            let ink = if open { p.on_accent } else { p.text };
            draw_glyph(c, glyph, r, 18 * k, ink);
        }
    }

    pub(crate) fn draw_control(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        if !self.control_open {
            return;
        }
        let w = c.width();
        let panel = panel_rect(w, k);
        let round = 18 * k;
        look::shadow(c, p, panel, round, (12 * k, 24 * k), 150);
        look::glass(c, p, panel, round, k);
        // The panel can lie over a bright window or wallpaper: keep the words readable.
        c.fill_round_rect(panel, round, p.surface_raised, 110);
        let small = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        for (i, &(name, glyph, act)) in ITEMS.iter().enumerate() {
            let r = item_rect(i, w, k);
            let on = matches!(act, Act::Switch(row) if self.switch_on(row));
            look::metal(c, p, r, 14 * k, on, k);
            // The metal is the same in both themes, so what is on it is too.
            let dark = Theme::Dark.appearance().palette();
            let ink = if on { dark.on_accent } else { dark.text };
            draw_glyph(c, glyph, r, 22 * k, ink);
            if i >= PLAIN {
                let x = r.x + (r.w - text_w(name, small)) / 2;
                draw_text(c, name, x, r.y + r.h + 18 * k, small, p.text);
            }
            if self.control_focus == Some(i) {
                let lamp = Rect::new(r.x + r.w / 2 - 7 * k, r.y + r.h + 3 * k, 14 * k, 2 * k);
                c.fill_round_rect(lamp, k, p.accent_strong, 255);
            }
        }
    }

    /// Opens `tool` the way a person does: with clicks, from the top bar, the
    /// control center or Settings.
    pub fn click_tool(&mut self, tool: Tool) -> bool {
        let control = match tool {
            Tool::Search => {
                let (x, y) = self.search_button_center();
                return self.handle_pointer(x, y);
            }
            Tool::Tiling => Some(6),
            Tool::Palette => Some(2),
            Tool::Clipboard => Some(8),
            Tool::History => Some(3),
            Tool::TimeTravel => Some(9),
            Tool::Session | Tool::Access | Tool::Backup => None,
        };
        if let Some(index) = control {
            let (bx, by) = self.control_button_center();
            if !self.control_open {
                let _ = self.handle_pointer(bx, by);
            }
            let Some((x, y)) = self.control_item_center(index) else {
                return false;
            };
            let done = self.handle_pointer(x, y);
            if self.control_open {
                // A switch leaves the panel open; put it away again.
                let _ = self.handle_pointer(bx, by);
            }
            return done;
        }
        let row = match tool {
            Tool::Backup => 5,
            Tool::Access => 6,
            _ => 7,
        };
        let (x, y) = self.dock_button_center(AppId::Settings);
        let _ = self.handle_pointer(x, y);
        let Some((x, y)) = self.settings_row_center(row) else {
            return false;
        };
        self.handle_pointer(x, y)
    }
}

/// A small arrow that points right: this row opens something.
pub(crate) fn draw_chevron(c: &mut Canvas<'_>, r: Rect, k: i32, color: zelqa_design::Color) {
    let (x, y) = ((r.x + r.w / 2) * 256, (r.y + r.h / 2) * 256);
    let d = 4 * 256 * k;
    c.stroke(
        &[(x - d / 2, y - d), (x + d / 2, y), (x - d / 2, y + d)],
        3 * 256 * k / 2,
        color,
        255,
    );
}
