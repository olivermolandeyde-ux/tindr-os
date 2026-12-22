// SPDX-License-Identifier: Apache-2.0
//! The pages Settings opens: backup, access, session and history. In a Settings window
//! with room for it a page takes the place of the list; otherwise it is a panel of its own.

use super::*;

const HEAD_H: i32 = 54;
const ROW_H: i32 = 44;
const BUTTON_H: i32 = 38;
const GAP: i32 = 12;
/// Widest useful page.
const WIDTH: i32 = 560;

/// What a page shows. All four have the same shape.
struct Page {
    row: Row,
    /// One line that says how things stand.
    status: String,
    rows: Vec<Line>,
    /// What is said instead when there are no rows.
    empty: &'static str,
    /// Name, whether it can be used now, and whether the keyboard is on it.
    buttons: Vec<(&'static str, bool, bool)>,
}

struct Line {
    icon: LineIcon,
    name: String,
    detail: String,
    chosen: bool,
    /// A row that is left out is drawn faintly.
    skipped: bool,
}

/// A part of a page that can be clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Back,
    Row(usize),
    Button(usize),
}

fn row_rect(page: Rect, index: usize, k: i32) -> Rect {
    let y = page.y + (HEAD_H + index as i32 * ROW_H) * k;
    Rect::new(page.x, y, page.w, ROW_H * k)
}

fn button_rect(page: Rect, rows: usize, count: usize, slot: usize, k: i32) -> Rect {
    let count = count.max(1) as i32;
    let w = (page.w - (count - 1) * GAP * k) / count;
    Rect::new(
        page.x + slot as i32 * (w + GAP * k),
        page.y + (HEAD_H + rows.max(1) as i32 * ROW_H + GAP) * k,
        w,
        BUTTON_H * k,
    )
}

fn back_rect(page: Rect, k: i32) -> Rect {
    Rect::new(page.x, page.y + 4 * k, 32 * k, 32 * k)
}

fn page_height(rows: usize, k: i32) -> i32 {
    (HEAD_H + rows.max(1) as i32 * ROW_H + GAP + BUTTON_H) * k
}

impl Desktop {
    /// The page that is open.
    fn page(&self) -> Option<Page> {
        let plural =
            |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        if self.backup_open {
            let saved = self.backup_manifest_text.is_some();
            let status = match self.backup_status.as_str() {
                "ingen" => "Ingen kopi er laget ennå",
                "verifisert" => "Kopien stemmer med filene",
                "avvik" => "Filene er endret siden kopien ble laget",
                "ingen valgt" => "Velg minst én fil",
                _ => "Kopien er laget",
            };
            let files = self
                .backup_manifest_text
                .as_ref()
                .and_then(|text| BackupManifest::from_text(text).ok())
                .map(|m| m.files)
                .unwrap_or_default();
            let last = files.len().saturating_sub(1);
            let rows = files.iter().enumerate().map(|(i, file)| {
                let skipped = self.backup_skip.get(i).copied().unwrap_or(false);
                let size = plural(file.size as usize, "byte", "byte");
                Line {
                    icon: LineIcon::Clipboard,
                    name: String::from(zelqa_search::file_name(&file.path)),
                    detail: if skipped {
                        String::from("Hoppes over")
                    } else {
                        size
                    },
                    chosen: i == self.backup_selected.min(last),
                    skipped,
                }
            });
            return Some(Page {
                row: Row::Backup,
                status: String::from(status),
                rows: rows.collect(),
                empty: "Kopien tar vare på notatene og utklippene dine",
                buttons: vec![
                    ("Lag kopi", true, self.backup_focus == 0),
                    ("Kontroller", saved, self.backup_focus == 1),
                    ("Hent tilbake", saved, self.backup_focus == 2),
                ],
            });
        }
        if self.access_open {
            let apps = self.access_report.apps();
            let last = apps.len().saturating_sub(1);
            let rows = apps.iter().enumerate().map(|(i, app)| {
                let denied = self.access_report.denied(i).len();
                let mut detail = plural(app.granted.len(), "tillatelse", "tillatelser");
                if denied > 0 {
                    detail += &format!(", {denied} nektet");
                }
                // "zelqa.limited" is the package; people know it as "Limited".
                let short = app.app.rsplit('.').next().unwrap_or(&app.app);
                let mut name = String::from(short);
                if let Some(first) = name.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                Line {
                    icon: LineIcon::Lock,
                    name,
                    detail,
                    chosen: i == self.access_selected.min(last),
                    skipped: false,
                }
            });
            return Some(Page {
                row: Row::Access,
                status: String::from("Hva hver app har lov til"),
                rows: rows.collect(),
                empty: "Ingen apper er installert",
                buttons: Vec::new(),
            });
        }
        if self.session_open {
            let saved = self.saved_session.is_some();
            let status = if saved {
                "En økt er lagret"
            } else {
                "Ingen økt er lagret"
            };
            return Some(Page {
                row: Row::Session,
                status: String::from(status),
                rows: Vec::new(),
                empty: "En økt husker vinduene, tekstene og innstillingene dine",
                buttons: vec![
                    ("Lagre økt", true, self.session_focus == 0),
                    ("Gjenopprett", saved, self.session_focus == 1),
                ],
            });
        }
        if self.history_open {
            let last = match self.history_last_action.as_str() {
                "" => String::from("Ingenting er endret ennå"),
                slug => {
                    let app = AppId::ALL.into_iter().find(|a| a.slug() == slug);
                    format!("Sist endret i {}", app.map_or(slug, |a| a.title()))
                }
            };
            let counts = [
                (LineIcon::Undo, "Kan angres", self.undo_stack.undo_depth()),
                (
                    LineIcon::Clock,
                    "Kan gjøres om",
                    self.undo_stack.redo_depth(),
                ),
            ];
            let rows = counts.map(|(icon, name, n)| Line {
                icon,
                name: String::from(name),
                detail: plural(n, "endring", "endringer"),
                chosen: false,
                skipped: false,
            });
            return Some(Page {
                row: Row::History,
                status: last,
                rows: rows.into(),
                empty: "",
                buttons: vec![
                    ("Angre", self.undo_stack.can_undo(), self.history_focus == 0),
                    (
                        "Gjør om",
                        self.undo_stack.can_redo(),
                        self.history_focus == 1,
                    ),
                ],
            });
        }
        None
    }

    /// Where a page with this many rows goes, and whether that is inside Settings.
    fn page_place(&self, rows: usize) -> (Rect, bool) {
        let k = self.k();
        let front = self.workspace();
        let settings_active = front
            .windows
            .iter()
            .any(|w| front.active == Some(w.id) && w.app == AppId::Settings);
        if settings_active
            && let Some(r) = self.settings_content()
            && r.w >= 420 * k
            && r.h >= page_height(rows, k)
        {
            return (r, true);
        }
        let w = (WIDTH * k).min(self.viewport_w - 64 * k);
        let x = (self.viewport_w - w) / 2;
        let y = panel_h(k) + 60 * k;
        (Rect::new(x, y, w, page_height(rows, k)), false)
    }

    /// True when a page is open in the Settings window, in place of the list.
    pub(crate) fn page_in_settings(&self) -> bool {
        self.page().is_some_and(|p| self.page_place(p.rows.len()).1)
    }

    fn page_part_rect(&self, page: &Page, part: Part) -> Rect {
        let k = self.k();
        let at = self.page_place(page.rows.len()).0;
        match part {
            Part::Back => back_rect(at, k),
            Part::Row(i) => row_rect(at, i, k),
            Part::Button(i) => button_rect(at, page.rows.len(), page.buttons.len(), i, k),
        }
    }

    pub(crate) fn page_row_center(&self, index: usize) -> Option<(i32, i32)> {
        let page = self.page()?;
        (index < page.rows.len()).then(|| center(self.page_part_rect(&page, Part::Row(index))))
    }

    pub(crate) fn page_button_center(&self, slot: usize) -> Option<(i32, i32)> {
        let page = self.page()?;
        (slot < page.buttons.len()).then(|| center(self.page_part_rect(&page, Part::Button(slot))))
    }

    /// The arrow that goes back to the list.
    pub fn page_back_center(&self) -> Option<(i32, i32)> {
        let page = self.page()?;
        Some(center(self.page_part_rect(&page, Part::Back)))
    }

    /// A click while a page is open. Returns false when no page is.
    pub(crate) fn page_pointer(&mut self, x: i32, y: i32) -> bool {
        let Some(page) = self.page() else {
            return false;
        };
        let rows = (0..page.rows.len()).map(Part::Row);
        let buttons = (0..page.buttons.len()).map(Part::Button);
        let hit = [Part::Back]
            .into_iter()
            .chain(rows)
            .chain(buttons)
            .find(|&part| inside(self.page_part_rect(&page, part), x, y));
        let margin = 16 * self.k();
        let at = self.page_place(page.rows.len()).0;
        let around = Rect::new(
            at.x - margin,
            at.y - margin,
            at.w + 2 * margin,
            at.h + 2 * margin,
        );
        match (hit, page.row) {
            (Some(Part::Back), _) => self.close_overlays(),
            (Some(Part::Row(i)), Row::Backup) => {
                self.backup_selected = i;
                if let Some(skip) = self.backup_skip.get_mut(i) {
                    *skip = !*skip;
                }
            }
            (Some(Part::Row(i)), Row::Access) => self.access_selected = i,
            (Some(Part::Button(slot)), Row::Backup) => {
                self.backup_focus = slot;
                self.activate_backup_focus();
            }
            (Some(Part::Button(slot)), Row::Session) => {
                self.session_focus = slot;
                self.activate_session_focus();
            }
            (Some(Part::Button(slot)), Row::History) => {
                self.history_focus = slot;
                self.activate_history_focus();
            }
            (Some(_), _) => {}
            (None, _) if inside(around, x, y) => {}
            (None, _) => self.close_overlays(),
        }
        true
    }

    /// Draws the open page if it belongs in the Settings window (`in_settings`) or if it
    /// is a panel of its own.
    pub(crate) fn draw_page(&self, c: &mut Canvas<'_>, k: i32, p: &Palette, in_settings: bool) {
        let Some(page) = self.page() else {
            return;
        };
        let (at, inside_window) = self.page_place(page.rows.len());
        if inside_window != in_settings {
            return;
        }
        if !inside_window {
            let m = 16 * k;
            let around = Rect::new(at.x - m, at.y - m, at.w + 2 * m, at.h + 2 * m);
            look::overlay(c, p, around, k);
        }
        let dark = Theme::Dark.appearance().palette();
        let (bold, body, small) = (
            style(ts::BODY, ts::WEIGHT_BOLD, k),
            style(ts::BODY, ts::WEIGHT_REGULAR, k),
            style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
        );
        let back = back_rect(at, k);
        look::metal(c, p, back, back.h / 2, false, k);
        line_icons::draw(c, LineIcon::Back, back, 16 * k, dark.text);
        draw_text(
            c,
            page.row.name(),
            at.x + 44 * k,
            at.y + 18 * k,
            bold,
            p.text,
        );
        draw_text(
            c,
            &page.status,
            at.x + 44 * k,
            at.y + 35 * k,
            small,
            p.text_muted,
        );

        let all = page.rows.len().max(1) as i32 * ROW_H * k;
        let first = row_rect(at, 0, k);
        look::card(c, p, Rect::new(first.x, first.y, first.w, all), k);
        if page.rows.is_empty() {
            draw_text(
                c,
                page.empty,
                first.x + 16 * k,
                first.y + 27 * k,
                body,
                p.text_muted,
            );
        }
        for (i, line) in page.rows.iter().enumerate() {
            let r = row_rect(at, i, k);
            if i > 0 {
                let rule = Rect::new(r.x + 50 * k, r.y, r.w - 50 * k, k);
                c.fill_round_rect(rule, 0, p.line, 200);
            }
            if line.chosen {
                let mark = Rect::new(r.x + 3 * k, r.y + 3 * k, r.w - 6 * k, r.h - 6 * k);
                c.fill_round_rect(mark, 9 * k, p.accent, 34);
            }
            let face = Rect::new(r.x + 10 * k, r.y + 7 * k, 30 * k, 30 * k);
            look::metal(c, p, face, 8 * k, false, k);
            line_icons::draw(c, line.icon, face, 17 * k, dark.text);
            let ink = if line.skipped { p.text_muted } else { p.text };
            draw_text(c, &line.name, r.x + 52 * k, r.y + 27 * k, body, ink);
            let x = r.x + r.w - 14 * k - text_w(&line.detail, small);
            draw_text(c, &line.detail, x, r.y + 26 * k, small, p.text_muted);
        }
        for (slot, &(label, enabled, focused)) in page.buttons.iter().enumerate() {
            let r = button_rect(at, page.rows.len(), page.buttons.len(), slot, k);
            let lit = enabled && focused;
            if enabled {
                look::metal(c, p, r, 10 * k, lit, k);
            } else {
                c.fill_round_rect(r, 10 * k, p.slot, 60);
            }
            let ink = match (enabled, lit) {
                (false, _) => p.text_muted,
                (_, true) => dark.on_accent,
                _ => dark.text,
            };
            let face = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
            let x = r.x + (r.w - text_w(label, face)) / 2;
            draw_text(c, label, x, r.y + (r.h + 9 * k) / 2, face, ink);
        }
    }
}
