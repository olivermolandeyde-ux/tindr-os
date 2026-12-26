// SPDX-License-Identifier: Apache-2.0
//! The control center: the switches and tools people reach for often, behind one
//! icon in the top bar. Everything else is a row in Settings.

use super::*;
use crate::settings::THUMBS_PER_LINE;

/// The switches, with their names: people should not have to guess what one turns off.
const SWITCHES: [Row; 4] = [Row::DarkTheme, Row::Notices, Row::Motion, Row::Tiling];

/// What a round button does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Clipboard,
    Undo,
    TimeTravel,
    Settings,
}

/// The round buttons: icons alone. A screen reader gets the names.
const BUTTONS: [(&str, LineIcon, Act); 4] = [
    ("Utklipp", LineIcon::Clipboard, Act::Clipboard),
    ("Angre", LineIcon::Undo, Act::Undo),
    ("Tidsreise", LineIcon::Clock, Act::TimeTravel),
    ("Innstillinger", LineIcon::Gear, Act::Settings),
];

/// The items in order: the switches, the pictures of the wallpapers, the buttons.
#[derive(Clone, Copy)]
enum Item {
    Switch(Row),
    Wallpaper(usize),
    Button(&'static str, LineIcon, Act),
}

const PICTURES: usize = look::WALLPAPERS.len();
pub(crate) const ITEMS: usize = SWITCHES.len() + PICTURES + BUTTONS.len();

fn item(index: usize) -> Item {
    if let Some(&row) = SWITCHES.get(index) {
        return Item::Switch(row);
    }
    let index = index - SWITCHES.len();
    if index < PICTURES {
        return Item::Wallpaper(index);
    }
    let (name, icon, act) = BUTTONS[(index - PICTURES) % BUTTONS.len()];
    Item::Button(name, icon, act)
}

/// What the top bar's icons and the control center can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Search,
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

/// Beside the other two, on a machine with a Wi-Fi card.
pub(crate) fn wifi_button_rect(w: i32, k: i32) -> Rect {
    bar_button_rect(2, w, k)
}

/// How it stands with the Wi-Fi, as its sign in the top bar shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiSign {
    /// On no network.
    Alone,
    Joining,
    Joined,
}

pub(crate) fn panel_rect(w: i32, k: i32) -> Rect {
    Rect::new(w - 380 * k, panel_h(k) + 8 * k, 368 * k, 262 * k)
}

/// The face of item `index`.
pub(crate) fn item_rect(index: usize, w: i32, k: i32) -> Rect {
    let panel = panel_rect(w, k);
    let (count, column, top, fw, fh) = match item(index) {
        Item::Switch(..) => (SWITCHES.len(), index, 18, 60, 46),
        // Two lines of pictures.
        Item::Wallpaper(i) => {
            let line = (i / THUMBS_PER_LINE) as i32;
            (
                THUMBS_PER_LINE,
                i % THUMBS_PER_LINE,
                106 + line * 40,
                50,
                31,
            )
        }
        Item::Button(..) => (
            BUTTONS.len(),
            index - SWITCHES.len() - PICTURES,
            200,
            44,
            44,
        ),
    };
    let cell = (panel.w - 20 * k) / count as i32;
    Rect::new(
        panel.x + 10 * k + column as i32 * cell + (cell - fw * k) / 2,
        panel.y + top * k,
        fw * k,
        fh * k,
    )
}

/// Where the name under switch `index` is.
pub(crate) fn name_rect(index: usize, w: i32, k: i32) -> Rect {
    let r = item_rect(index, w, k);
    let tw = text_w(
        SWITCHES[index].name(),
        style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
    );
    Rect::new(r.x + (r.w - tw) / 2, r.y + r.h + 6 * k, tw, 14 * k)
}

impl Desktop {
    /// Closes whatever panel is open over the desktop.
    pub(crate) fn close_overlays(&mut self) {
        self.control_open = false;
        self.search_open = false;
        self.overview_open = false;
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

    /// Where the Wi-Fi sign is, when there is one.
    pub fn wifi_button_center(&self) -> Option<(i32, i32)> {
        let rect = wifi_button_rect(self.viewport_w, self.k());
        self.wifi_sign.map(|_| center(rect))
    }

    /// How it stands with the Wi-Fi; `None` without a card. `true` when that is new.
    pub fn set_wifi_sign(&mut self, sign: Option<WifiSign>) -> bool {
        let new = self.wifi_sign != sign;
        self.wifi_sign = sign;
        new
    }

    /// Opens Settings on the page where a network is chosen.
    pub(crate) fn open_wifi_page(&mut self) {
        self.close_overlays();
        self.open_app(AppId::Settings);
        self.app_page = 0;
        self.welcome_due &= !self.welcoming();
        self.welcome_opened = false;
        self.welcome = 0;
    }

    pub fn search_button_center(&self) -> (i32, i32) {
        center(search_button_rect(self.viewport_w, self.k()))
    }

    /// Centre of item `index` while the control center is open.
    pub fn control_item_center(&self, index: usize) -> Option<(i32, i32)> {
        (self.control_open && index < ITEMS)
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
    pub(crate) fn switch_on(&self, row: Row) -> bool {
        match row {
            Row::DarkTheme => matches!(self.theme, Theme::Dark),
            Row::Motion => self.animations,
            Row::Notices => self.notifications_enabled,
            Row::Tiling => matches!(self.workspace().layout, LayoutMode::Tiling),
            Row::Wallpaper | Row::Backup | Row::Access | Row::Session | Row::History => false,
        }
    }

    fn control_activate(&mut self, index: usize) {
        // Switches, pictures and Undo leave the panel open, to be used again.
        match item(index) {
            Item::Switch(row) => self.change_setting_undoable(row),
            Item::Wallpaper(choice) => self.pick_wallpaper(choice),
            Item::Button(_, _, act) => match act {
                Act::Clipboard => self.toggle_clipboard(),
                Act::Undo => {
                    let _ = self.undo();
                }
                Act::TimeTravel => self.toggle_timetravel(),
                Act::Settings => {
                    self.close_overlays();
                    self.open_app(AppId::Settings);
                }
            },
        }
    }

    pub(crate) fn control_key(&mut self, key: Key) {
        match key {
            Key::Escape => self.control_open = false,
            Key::Right | Key::Tab => {
                self.control_focus = Some(self.control_focus.map_or(0, |i| (i + 1) % ITEMS));
            }
            Key::Left | Key::Backtab => {
                let last = ITEMS - 1;
                self.control_focus = Some(self.control_focus.map_or(last, |i| (i + last) % ITEMS));
            }
            Key::Down | Key::Up => {
                let (w, k) = (self.viewport_w, self.k());
                let Some(from) = self.control_focus else {
                    self.control_focus = Some(0);
                    return;
                };
                let at = item_rect(from, w, k);
                // The nearest item in the next row that way.
                let next = (0..ITEMS)
                    .map(|i| (i, item_rect(i, w, k)))
                    .filter(|(_, r)| {
                        if key == Key::Down {
                            r.y > at.y
                        } else {
                            r.y < at.y
                        }
                    })
                    .min_by_key(|(_, r)| {
                        let across = (r.x + r.w / 2 - at.x - at.w / 2).abs();
                        ((r.y - at.y).abs(), across)
                    });
                self.control_focus = Some(next.map_or(from, |(i, _)| i));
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
        if let Some(index) = (0..ITEMS).find(|&i| inside(item_rect(i, w, k), x, y)) {
            self.control_activate(index);
        } else if !inside(panel_rect(w, k), x, y) {
            self.control_open = false;
        }
    }

    pub(crate) fn control_a11y(&self, out: &mut Vec<String>) {
        if let Some(sign) = self.wifi_sign {
            let state = match sign {
                WifiSign::Alone => "ikke tilkoblet",
                WifiSign::Joining => "kobler til",
                WifiSign::Joined => "tilkoblet",
            };
            out.push(format!("bar-button name=\"Wi-Fi\" state=\"{state}\""));
        }
        if !self.control_open {
            return;
        }
        let focus = self
            .control_focus
            .map_or(String::from("-"), |i| format!("{i}"));
        out.push(format!("control open=true focus={focus} items={ITEMS}"));
        for i in 0..ITEMS {
            out.push(match item(i) {
                Item::Switch(row) => {
                    let (name, on) = (row.name(), self.switch_on(row));
                    format!("control-switch index={i} name=\"{name}\" on={on}")
                }
                Item::Wallpaper(choice) => format!(
                    "control-wallpaper index={i} name=\"{}\" chosen={}",
                    look::WALLPAPERS[choice].0,
                    choice == self.wallpaper
                ),
                Item::Button(name, ..) => format!("control-button index={i} name=\"{name}\""),
            });
        }
    }

    /// The two icons at the right end of the top bar.
    pub(crate) fn draw_bar_buttons(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let w = c.width();
        if let Some(sign) = self.wifi_sign {
            // Blue on a network, grey on none.
            let blue = match self.theme() {
                crate::Theme::Dark => zelqa_design::Color::rgb(0x4d, 0xa3, 0xff),
                crate::Theme::Light => zelqa_design::Color::rgb(0x14, 0x66, 0xd8),
            };
            let (lit, ink) = match sign {
                WifiSign::Alone => (4, p.text_muted),
                WifiSign::Joining => (2, blue),
                WifiSign::Joined => (4, blue),
            };
            let r = wifi_button_rect(w, k);
            let inside = Rect::new(r.x + 4 * k, r.y + 4 * k, r.w - 8 * k, r.h - 8 * k);
            zelqa_look::waves(c, inside, lit, (ink, p.text_muted));
        }
        for (r, glyph, open) in [
            (search_button_rect(w, k), LineIcon::Search, self.search_open),
            (
                control_button_rect(w, k),
                LineIcon::Sliders,
                self.control_open,
            ),
        ] {
            if open {
                c.fill_round_rect(r, 8 * k, p.accent, 60);
                zelqa_look::chosen(c, p, r, 8 * k, k);
            }
            line_icons::draw(c, glyph, r, 18 * k, p.text);
        }
    }

    pub(crate) fn draw_control(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        if !self.control_open {
            return;
        }
        let w = c.width();
        let panel = panel_rect(w, k);
        look::overlay(c, p, panel, k);
        let small = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        for top in [96, 186] {
            let line = Rect::new(panel.x + 16 * k, panel.y + top * k, panel.w - 32 * k, k);
            c.fill_round_rect(line, 0, p.line, 200);
        }
        for i in 0..ITEMS {
            let r = item_rect(i, w, k);
            let round = match item(i) {
                Item::Switch(row) => {
                    // On is honey gold, like every other thing that is on.
                    let ink = if self.switch_on(row) {
                        look::shadow(c, p, r, 14 * k, (3 * k, 6 * k), 70);
                        c.fill_round_rect(r, 14 * k, p.signal, 255);
                        look::outline(c, p, r, 14 * k, 80, k);
                        p.on_signal
                    } else {
                        look::metal(c, p, r, 14 * k, false, k)
                    };
                    line_icons::draw(c, row.icon(), r, 26 * k, ink);
                    let at = name_rect(i, w, k);
                    draw_text(c, row.name(), at.x, at.y + 11 * k, small, p.text);
                    14 * k
                }
                Item::Wallpaper(choice) => {
                    look::picture(c, p, choice, r, choice == self.wallpaper, k);
                    8 * k
                }
                Item::Button(_, icon, _) => {
                    let idle = icon == LineIcon::Undo && !self.undo_stack.can_undo();
                    let ink = if idle {
                        c.fill_round_rect(r, r.h / 2, p.slot, 60);
                        p.text_muted
                    } else {
                        look::metal(c, p, r, r.h / 2, false, k)
                    };
                    line_icons::draw(c, icon, r, 22 * k, ink);
                    r.h / 2
                }
            };
            if self.control_focus == Some(i) {
                look::ring(c, p, r, round, k);
            }
        }
    }

    /// Opens `tool` the way a person does: with clicks, from the top bar, the
    /// control center or Settings.
    pub fn click_tool(&mut self, tool: Tool) -> bool {
        if self.sign_in_shows() {
            return false;
        }
        let button = |act: Act| {
            let i = BUTTONS.iter().position(|b| b.2 == act);
            i.map(|i| SWITCHES.len() + PICTURES + i)
        };
        let control = match tool {
            Tool::Search => {
                let (x, y) = self.search_button_center();
                return self.handle_pointer(x, y);
            }
            Tool::Tiling => SWITCHES.iter().position(|&r| r == Row::Tiling),
            Tool::Clipboard => button(Act::Clipboard),
            Tool::TimeTravel => button(Act::TimeTravel),
            Tool::Session | Tool::Access | Tool::Backup | Tool::History => None,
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
            Tool::Backup => Row::Backup,
            Tool::Access => Row::Access,
            Tool::History => Row::History,
            _ => Row::Session,
        };
        let (x, y) = self.dock_button_center(AppId::Settings);
        let _ = self.handle_pointer(x, y);
        let Some((x, y)) = self.settings_row_center(row) else {
            return false;
        };
        self.handle_pointer(x, y)
    }
}
