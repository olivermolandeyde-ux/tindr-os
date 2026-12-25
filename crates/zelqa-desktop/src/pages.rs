// SPDX-License-Identifier: Apache-2.0
//! Pages and panels: a list with buttons under it. Backup, access, session and history
//! belong to Settings and take the place of its list when the window has room; clipboard
//! and time travel, which act on the window in front, are always panels of their own.

use super::*;

const HEAD_H: i32 = 54;
const ROW_H: i32 = 44;
const BUTTON_H: i32 = 38;
const GAP: i32 = 12;
/// Widest useful page.
const WIDTH: i32 = 480;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Setting(Row),
    Clipboard,
    TimeTravel,
}

/// What a page shows. All of them have the same shape.
#[derive(Debug)]
pub(crate) struct Page {
    kind: Kind,
    /// One line that says how things stand.
    status: String,
    rows: Vec<Line>,
    /// What is said instead when there are no rows.
    empty: &'static str,
    /// Name, whether it can be used now, and whether the keyboard is on it. The first
    /// is what people mostly come for.
    buttons: Vec<(&'static str, bool, bool)>,
}

#[derive(Debug)]
struct Line {
    icon: LineIcon,
    name: String,
    detail: String,
    chosen: bool,
    /// A row that is left out is drawn faintly.
    skipped: bool,
}

/// "første utkast" as the start of a line.
fn capital(text: &str) -> String {
    let mut rest = text.chars();
    let first: String = rest
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .collect();
    first + rest.as_str()
}

/// What an app may do, in words people use.
fn rights_in_words(rights: &[String]) -> String {
    let mut words: Vec<&str> = Vec::new();
    for right in rights {
        let word = match right.split(" = ").next().unwrap_or("") {
            "perm.file.read" => "lese filer",
            "perm.file.write" => "skrive filer",
            "perm.net" => "bruke nettet",
            "perm.device" => "styre maskinvare",
            "perm.registry" => "snakke med tjenester",
            other => other,
        };
        if !words.contains(&word) {
            words.push(word);
        }
    }
    if words.is_empty() {
        return String::from("Ingen tillatelser");
    }
    words.join(", ")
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
    let w = ((page.w - (count - 1) * GAP * k) / count).min(190 * k);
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
    pub(crate) fn page(&self) -> Option<Page> {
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
                    icon: LineIcon::Document,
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
                kind: Kind::Setting(Row::Backup),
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
                let built_in = AppId::ALL.get(i);
                let mut detail = match built_in {
                    Some(_) => String::from("Innebygd · når verken filer eller nettet"),
                    None => format!("Prøvepakke · {}", rights_in_words(&app.granted)),
                };
                let denied = self.access_report.denied(i);
                if !denied.is_empty() {
                    detail += &format!(" · nektet: {}", rights_in_words(&denied));
                }
                // "zelqa.limited" is the package; people know it as "Limited".
                let short = app.app.rsplit('.').next().unwrap_or(&app.app);
                let name = built_in.map_or_else(|| capital(short), |app| String::from(app.title()));
                Line {
                    icon: LineIcon::Lock,
                    name,
                    detail,
                    chosen: i == self.access_selected.min(last),
                    skipped: false,
                }
            });
            return Some(Page {
                kind: Kind::Setting(Row::Access),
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
                kind: Kind::Setting(Row::Session),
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
                    LineIcon::Redo,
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
                kind: Kind::Setting(Row::History),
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
        if self.clipboard_open {
            let entries = self.clipboard.entries();
            let last = entries.len().saturating_sub(1);
            let rows = entries.iter().enumerate().map(|(i, entry)| Line {
                icon: if entry.pinned {
                    LineIcon::Pin
                } else {
                    LineIcon::Clipboard
                },
                name: entry.text.replace('\n', " "),
                detail: String::from(if entry.pinned { "Festet" } else { "" }),
                chosen: i == self.clipboard_selected.min(last),
                skipped: false,
            });
            let loose = entries.iter().any(|entry| !entry.pinned);
            return Some(Page {
                kind: Kind::Clipboard,
                status: String::from("Velg et utklipp for å lime det inn"),
                rows: rows.collect(),
                empty: "Det du kopierer, havner her",
                buttons: vec![
                    ("Lim inn", !entries.is_empty(), self.clipboard_focus == 0),
                    (
                        "Kopier",
                        self.copy_source_text().is_some(),
                        self.clipboard_focus == 1,
                    ),
                    ("Tøm", loose, self.clipboard_focus == 2),
                ],
            });
        }
        if self.timetravel_open {
            let revisions = self.notes.timeline.revisions();
            let last = revisions.len().saturating_sub(1);
            let rows = revisions.iter().enumerate().map(|(i, revision)| Line {
                icon: LineIcon::Document,
                name: capital(&revision.label),
                detail: if i == last {
                    String::from("Nå")
                } else {
                    format!("{} byte", revision.size)
                },
                chosen: i == self.timetravel_selected.min(last),
                skipped: false,
            });
            return Some(Page {
                kind: Kind::TimeTravel,
                status: String::from("Velg en tidligere versjon av notater.txt"),
                rows: rows.collect(),
                empty: "Det finnes ingen tidligere versjoner",
                buttons: Vec::new(),
            });
        }
        None
    }

    /// Whether any page is open.
    pub(crate) fn page_open(&self) -> bool {
        self.backup_open
            || self.access_open
            || self.session_open
            || self.history_open
            || self.clipboard_open
            || self.timetravel_open
    }

    /// The rows that are on screen: all, or as many as there is room for around the
    /// chosen one.
    fn page_window(&self, page: &Page) -> core::ops::Range<usize> {
        let k = self.k();
        let n = page.rows.len();
        let (at, inside_window) = self.page_place(page);
        let bottom = if inside_window {
            at.y + at.h
        } else {
            dock_rect(self.viewport_w, self.viewport_h, k).y - 28 * k
        };
        let room = bottom - at.y - (HEAD_H + GAP + BUTTON_H) * k;
        let fits = (room / (ROW_H * k)).max(1) as usize;
        if n <= fits {
            return 0..n;
        }
        let chosen = page.rows.iter().position(|r| r.chosen).unwrap_or(0);
        let first = (chosen + 1).saturating_sub(fits).min(n - fits);
        first..first + fits
    }

    /// Where a page with this many rows goes, and whether that is inside Settings.
    fn page_place(&self, page: &Page) -> (Rect, bool) {
        let k = self.k();
        let rows = page.rows.len();
        let front = self.workspace();
        let settings_active = front
            .windows
            .iter()
            .any(|w| front.active == Some(w.id) && w.app == AppId::Settings);
        // A Settings app in a process of its own fills its window itself.
        if settings_active
            && !self.is_hosted(AppId::Settings)
            && matches!(page.kind, Kind::Setting(_))
            && let Some(r) = self.settings_content()
            && r.w >= 420 * k
            && r.h >= page_height(rows.min(3), k)
        {
            return (r, true);
        }
        let w = (WIDTH * k).min(self.viewport_w - 64 * k);
        let x = (self.viewport_w - w) / 2;
        let h = page_height(rows, k);
        let y = ((self.viewport_h - h) / 2).max(panel_h(k) + 20 * k);
        (Rect::new(x, y, w, h), false)
    }

    /// True when a page is open in the Settings window, in place of the list.
    pub(crate) fn page_in_settings(&self) -> bool {
        self.page().is_some_and(|p| self.page_place(&p).1)
    }

    fn page_part_rect(&self, page: &Page, part: Part) -> Rect {
        let k = self.k();
        let at = self.page_place(page).0;
        let shown = self.page_window(page);
        match part {
            Part::Back => back_rect(at, k),
            Part::Row(i) => row_rect(at, i.wrapping_sub(shown.start), k),
            Part::Button(i) => button_rect(at, shown.len(), page.buttons.len(), i, k),
        }
    }

    pub(crate) fn page_row_center(&self, index: usize) -> Option<(i32, i32)> {
        let page = self.page()?;
        self.page_window(&page)
            .contains(&index)
            .then(|| center(self.page_part_rect(&page, Part::Row(index))))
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
    /// The part of an open page under the pointer. `None` when the page does not have the
    /// pointer at all.
    pub(crate) fn page_hover(&self, x: i32, y: i32) -> Option<Option<Rect>> {
        let page = self.page()?;
        let hit = self.page_hit(&page, x, y);
        let (at, inside_window) = self.page_place(&page);
        if hit.is_none() && inside_window && !inside(at, x, y) {
            return None;
        }
        Some(hit.map(|part| self.page_part_rect(&page, part)))
    }

    fn page_hit(&self, page: &Page, x: i32, y: i32) -> Option<Part> {
        let rows = self.page_window(page).map(Part::Row);
        let buttons = (0..page.buttons.len()).map(Part::Button);
        [Part::Back]
            .into_iter()
            .chain(rows)
            .chain(buttons)
            .find(|&part| inside(self.page_part_rect(page, part), x, y))
    }

    pub(crate) fn page_pointer(&mut self, x: i32, y: i32) -> bool {
        let Some(page) = self.page() else {
            return false;
        };
        let shown = self.page_window(&page);
        let hit = self.page_hit(&page, x, y);
        let (at, inside_window) = self.page_place(&page);
        let margin = 16 * self.k();
        let around = Rect::new(
            at.x - margin,
            at.y - margin,
            at.w + 2 * margin,
            page_height(shown.len(), self.k()) + 2 * margin,
        );
        if hit.is_none() {
            if inside_window && !inside(at, x, y) {
                // The rest of the desktop works as if the list were showing.
                self.close_overlays();
                return false;
            }
            if !inside_window && !inside(around, x, y) {
                self.close_overlays();
            }
            return true;
        }
        match (hit, page.kind) {
            (Some(Part::Back), _) => self.close_overlays(),
            (Some(Part::Row(i)), Kind::Setting(Row::Backup)) => {
                self.backup_selected = i;
                if let Some(skip) = self.backup_skip.get_mut(i) {
                    *skip = !*skip;
                }
            }
            (Some(Part::Row(i)), Kind::Setting(Row::Access)) => self.access_selected = i,
            (Some(Part::Row(i)), Kind::Clipboard) => {
                self.clipboard_selected = i;
                let _ = self.paste_clipboard_selected();
            }
            (Some(Part::Row(i)), Kind::TimeTravel) => {
                self.timetravel_selected = i;
                self.restore_note_revision();
            }
            (Some(Part::Button(slot)), Kind::Setting(Row::Backup)) => {
                self.backup_focus = slot;
                self.activate_backup_focus();
            }
            (Some(Part::Button(slot)), Kind::Setting(Row::Session)) => {
                self.session_focus = slot;
                self.activate_session_focus();
            }
            (Some(Part::Button(slot)), Kind::Setting(Row::History)) => {
                self.history_focus = slot;
                self.activate_history_focus();
            }
            (Some(Part::Button(slot)), Kind::Clipboard) => self.clipboard_act(slot),
            _ => {}
        }
        true
    }

    /// Draws the open page if it belongs in the Settings window (`in_settings`) or if it
    /// is a panel of its own.
    pub(crate) fn draw_page(&self, c: &mut Canvas<'_>, k: i32, p: &Palette, in_settings: bool) {
        let Some(page) = self.page() else {
            return;
        };
        let (at, inside_window) = self.page_place(&page);
        let shown = self.page_window(&page);
        if inside_window != in_settings {
            return;
        }
        if !inside_window {
            let m = 16 * k;
            let h = if page.buttons.is_empty() {
                (HEAD_H + shown.len().max(1) as i32 * ROW_H) * k
            } else {
                page_height(shown.len(), k)
            };
            let around = Rect::new(at.x - m, at.y - m, at.w + 2 * m, h + 2 * m);
            let under = Rect::new(0, panel_h(k), c.width(), c.height() - panel_h(k));
            look::dim(c, p, under);
            look::overlay(c, p, around, k);
        }
        let (bold, body, small) = (
            style(ts::BODY, ts::WEIGHT_BOLD, k),
            style(ts::BODY, ts::WEIGHT_REGULAR, k),
            style(ts::CAPTION, ts::WEIGHT_REGULAR, k),
        );
        let back = back_rect(at, k);
        let ink = look::metal(c, p, back, back.h / 2, false, k);
        let icon = if inside_window {
            LineIcon::Back
        } else {
            LineIcon::Close
        };
        line_icons::draw(c, icon, back, 16 * k, ink);
        let title = match page.kind {
            Kind::Setting(row) => row.name(),
            Kind::Clipboard => "Utklipp",
            Kind::TimeTravel => "Tidsreise",
        };
        draw_text(c, title, at.x + 44 * k, at.y + 18 * k, bold, p.text);
        draw_text(
            c,
            &page.status,
            at.x + 44 * k,
            at.y + 35 * k,
            small,
            p.text_muted,
        );

        let all = shown.len().max(1) as i32 * ROW_H * k;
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
        for (i, line) in page.rows[shown.clone()].iter().enumerate() {
            let r = row_rect(at, i, k);
            if i > 0 {
                let rule = Rect::new(r.x + 50 * k, r.y, r.w - 50 * k, k);
                c.fill_round_rect(rule, 0, p.line, 200);
            }
            if line.chosen {
                let mark = Rect::new(r.x + 3 * k, r.y + 3 * k, r.w - 6 * k, r.h - 6 * k);
                c.fill_round_rect(mark, 9 * k, p.accent, 34);
                zelqa_look::chosen(c, p, mark, 9 * k, k);
            }
            let face = Rect::new(r.x + 10 * k, r.y + 7 * k, 30 * k, 30 * k);
            let ink = look::metal(c, p, face, 8 * k, false, k);
            line_icons::draw(c, line.icon, face, 17 * k, ink);
            let ink = if line.skipped { p.text_muted } else { p.text };
            // The name has the row; what is said about it gets at most the other half.
            let left = r.x + 52 * k;
            let right = r.x + r.w - 14 * k;
            let half = (right - left) / 2;
            let name_w = text_w(&line.name, body);
            let detail = fit(
                &line.detail,
                small,
                half.max(right - left - name_w - 16 * k),
            );
            let x = right - text_w(&detail, small);
            draw_text(c, &detail, x, r.y + 26 * k, small, p.text_muted);
            let gap = if detail.is_empty() { 0 } else { 16 * k };
            let name = fit(&line.name, body, x - gap - left);
            draw_text(c, &name, left, r.y + 27 * k, body, ink);
        }
        if shown.len() < page.rows.len() {
            // Where in the list this is.
            let track = all - 16 * k;
            let n = page.rows.len() as i32;
            let bar = Rect::new(
                first.x + first.w - 6 * k,
                first.y + 8 * k + track * shown.start as i32 / n,
                3 * k,
                (track * shown.len() as i32 / n).max(12 * k),
            );
            c.fill_round_rect(bar, k, p.text_muted, 180);
        }
        let face = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        for (slot, &(label, enabled, focused)) in page.buttons.iter().enumerate() {
            let r = button_rect(at, shown.len(), page.buttons.len(), slot, k);
            let ink = if enabled && slot == 0 {
                // What the page is for.
                look::shadow(c, p, r, 10 * k, (3 * k, 6 * k), 70);
                c.fill_round_rect(r, 10 * k, p.signal, 255);
                look::outline(c, p, r, 10 * k, 80, k);
                p.on_signal
            } else if enabled {
                look::metal(c, p, r, 10 * k, false, k)
            } else {
                c.fill_round_rect(r, 10 * k, p.slot, 60);
                p.text_muted
            };
            let x = r.x + (r.w - text_w(label, face)) / 2;
            draw_text(c, label, x, r.y + (r.h + 9 * k) / 2, face, ink);
            if focused && self.keyboard {
                look::ring(c, p, r, 10 * k, k);
            }
        }
    }
}
