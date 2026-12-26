// SPDX-License-Identifier: Apache-2.0
//! The search field in the middle of the screen: apps, settings and files by name, and
//! the answer to a sum while it is typed.

use super::*;

const WIDTH: i32 = 600;
const FIELD_H: i32 = 58;
const ROW_H: i32 = 46;
const PAD: i32 = 8;
/// Height of the row of apps under an empty field.
const APPS_H: i32 = 92;

/// A panel that has no window of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Clipboard,
    TimeTravel,
    Control,
}

const PANELS: [Panel; 3] = [Panel::Clipboard, Panel::TimeTravel, Panel::Control];

impl Panel {
    fn name(self) -> &'static str {
        match self {
            Panel::Clipboard => "Utklipp",
            Panel::TimeTravel => "Tidsreise",
            Panel::Control => "Kontrollsenter",
        }
    }

    fn icon(self) -> LineIcon {
        match self {
            Panel::Clipboard => LineIcon::Clipboard,
            Panel::TimeTravel => LineIcon::Clock,
            Panel::Control => LineIcon::Sliders,
        }
    }
}

/// One thing the search field can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Found {
    Answer(String),
    App(AppId),
    Panel(Panel),
    Setting(Row),
    File(String),
}

/// An exact fraction, so that 0,1 + 0,2 is 0,3.
#[derive(Clone, Copy)]
struct Ratio(i128, i128);

impl Ratio {
    fn new(num: i128, den: i128) -> Option<Self> {
        if den == 0 {
            return None;
        }
        let (mut a, mut b) = (num.unsigned_abs(), den.unsigned_abs());
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let g = i128::try_from(a.max(1)).ok()? * den.signum();
        let limit = 1i128 << 60;
        let out = Self(num / g, den / g);
        // Small enough that the next step cannot overflow.
        (out.0.abs() < limit && out.1 < limit).then_some(out)
    }

    fn apply(self, op: u8, b: Self) -> Option<Self> {
        match op {
            b'+' => Self::new(self.0 * b.1 + b.0 * self.1, self.1 * b.1),
            b'-' => Self::new(self.0 * b.1 - b.0 * self.1, self.1 * b.1),
            b'*' => Self::new(self.0 * b.0, self.1 * b.1),
            _ => Self::new(self.0 * b.1, self.1 * b.0),
        }
    }

    /// Up to six decimals with a Norwegian decimal comma, and "ca." when there are more.
    fn text(self) -> String {
        const SCALE: i128 = 1_000_000;
        let n = (self.0.abs() * SCALE + self.1 / 2) / self.1;
        let about = if self.0 * SCALE % self.1 == 0 {
            ""
        } else {
            "ca. "
        };
        let sign = if self.0 < 0 && n != 0 { "-" } else { "" };
        let (whole, part) = (n / SCALE, n % SCALE);
        if part == 0 {
            return format!("{about}{sign}{whole}");
        }
        let part = format!("{part:06}");
        format!("{about}{sign}{whole},{}", part.trim_end_matches('0'))
    }
}

/// Reads sums, products and brackets from left to right.
struct Sum<'a> {
    text: &'a [u8],
    at: usize,
}

impl Sum<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self.text.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        self.text.get(self.at).copied()
    }

    /// Terms joined by one of `ops`; `deep` counts the brackets around them.
    fn chain(&mut self, product: bool, deep: u8) -> Option<Ratio> {
        let ops: &[u8] = if product { b"*/" } else { b"+-" };
        let mut left = self.term(product, deep)?;
        while let Some(op) = self.peek().filter(|b| ops.contains(b)) {
            self.at += 1;
            left = left.apply(op, self.term(product, deep)?)?;
        }
        Some(left)
    }

    fn term(&mut self, product: bool, deep: u8) -> Option<Ratio> {
        if !product {
            return self.chain(true, deep);
        }
        match self.peek()? {
            b'-' if deep < 16 => {
                self.at += 1;
                Ratio(0, 1).apply(b'-', self.term(true, deep + 1)?)
            }
            b'(' if deep < 16 => {
                self.at += 1;
                let inner = self.chain(false, deep + 1)?;
                (self.peek()? == b')').then(|| self.at += 1)?;
                Some(inner)
            }
            _ => self.number(),
        }
    }

    /// Whether exactly three digits follow the space at this place.
    fn thousand(&self) -> bool {
        let rest = &self.text[self.at + 1..];
        rest.iter().take_while(|b| b.is_ascii_digit()).count() == 3
    }

    fn number(&mut self) -> Option<Ratio> {
        let (mut value, mut den, mut digits, mut comma) = (0i128, 1i128, 0, false);
        while let Some(&b) = self.text.get(self.at) {
            match b {
                b'0'..=b'9' if digits < 15 => {
                    value = value * 10 + i128::from(b - b'0');
                    digits += 1;
                    if comma {
                        den *= 10;
                    }
                }
                b',' | b'.' if !comma => comma = true,
                // 1 000 is one number.
                b' ' if !comma && digits > 0 && self.thousand() => {}
                _ => break,
            }
            self.at += 1;
        }
        if self.peek() == Some(b'%') {
            self.at += 1;
            den *= 100;
        }
        (digits > 0).then(|| Ratio::new(value, den))?
    }
}

/// Whether `text` was meant as a sum: it starts like one and has something to work out.
fn looks_like_a_sum(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit() || "(-".contains(c))
        && text.contains(['+', '*', '/', '×', '÷', '(', '%', '^'])
}

/// The answer to `text`, if it is a sum and not just a number.
pub(crate) fn answer(text: &str) -> Option<String> {
    let text = text
        .replace(['×', 'x'], "*")
        .replace('÷', "/")
        .replace(['−', '–'], "-");
    let text = text.trim().trim_end_matches('=');
    // 2026-12-23 is a date, not a sum; 1000-20-30 is one.
    let parts: Vec<&str> = text.split('-').collect();
    if let [year, month, day] = parts[..]
        && (year.len(), month.len(), day.len()) == (4, 2, 2)
        && month.parse().is_ok_and(|m: u8| (1..=12).contains(&m))
        && day.parse().is_ok_and(|d: u8| (1..=31).contains(&d))
    {
        return None;
    }
    let has_op = text
        .trim_start_matches([' ', '-'])
        .contains(['+', '-', '*', '/', '%']);
    has_op.then(|| calculate(text))?
}

/// What `text` comes to, if it is a sum that can be worked out or just a number.
pub(crate) fn calculate(text: &str) -> Option<String> {
    let mut sum = Sum {
        text: text.as_bytes(),
        at: 0,
    };
    let value = sum.chain(false, 0)?;
    sum.peek().is_none().then(|| value.text())
}

/// Where the field is from the top: a good fifth down, a little above the middle.
fn top(h: i32, k: i32) -> i32 {
    (h * 21 / 100).max(panel_h(k) + 20 * k)
}

/// How many rows there is room for between the field and the dock.
fn search_room(w: i32, h: i32, k: i32) -> usize {
    let bottom = dock_rect(w, h, k).y - 12 * k;
    ((bottom - top(h, k) - (FIELD_H + 2 * PAD) * k) / (ROW_H * k)).max(1) as usize
}

pub(crate) fn search_panel_rect((w, h): (i32, i32), k: i32, below: i32) -> Rect {
    let pw = (WIDTH * k).min(w - 32 * k);
    Rect::new((w - pw) / 2, top(h, k), pw, FIELD_H * k + below)
}

pub(crate) fn search_item_rect(w: (i32, i32), k: i32, index: usize) -> Rect {
    let panel = search_panel_rect(w, k, 0);
    Rect::new(
        panel.x + PAD * k,
        panel.y + (FIELD_H + PAD + index as i32 * ROW_H) * k,
        panel.w - 2 * PAD * k,
        ROW_H * k,
    )
}

fn suggestion_rect(w: (i32, i32), k: i32, index: usize) -> Rect {
    let panel = search_panel_rect(w, k, 0);
    let cell = (panel.w - 2 * PAD * k) / AppId::ALL.len() as i32;
    Rect::new(
        panel.x + PAD * k + index as i32 * cell,
        panel.y + (FIELD_H + 6) * k,
        cell,
        (APPS_H - 12) * k,
    )
}

impl Desktop {
    /// What the field offers for the words in it, best first.
    pub(crate) fn finder_results(&self) -> Vec<Found> {
        let query = self.search_query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<Found> = answer(&query).map(Found::Answer).into_iter().collect();
        // Names that start with the words come before names that only contain them.
        for start in [true, false] {
            let hit = |name: &str| {
                let name = name.to_lowercase();
                name.starts_with(&query) == start && name.contains(&query)
            };
            out.extend(
                AppId::ALL
                    .into_iter()
                    .filter(|a| hit(a.title()))
                    .map(Found::App),
            );
            out.extend(
                PANELS
                    .into_iter()
                    .filter(|p| hit(p.name()))
                    .map(Found::Panel),
            );
            out.extend(
                ROWS.into_iter()
                    .filter(|r| hit(r.name()))
                    .map(Found::Setting),
            );
        }
        let mut files = Vec::new();
        let _ = self.search_index.query(&query, SEARCH_MAX, &mut files);
        out.extend(files.iter().map(|f| Found::File(String::from(f.path))));
        // Other words for the same settings come last, and only once enough is typed to
        // mean one of them.
        if query.chars().count() >= 3 {
            let also = ROWS.into_iter().filter(|r| {
                !r.name().to_lowercase().contains(&query)
                    && r.also().split(' ').any(|word| word.starts_with(&query))
            });
            out.extend(also.map(Found::Setting));
        }
        let room = search_room(self.viewport_w, self.viewport_h, self.k());
        out.truncate(SEARCH_MAX.min(room));
        out
    }

    /// Height of what is under the field.
    fn finder_below(&self, k: i32) -> i32 {
        let shown = self.finder_results().len() as i32;
        if self.search_query.trim().is_empty() {
            APPS_H * k
        } else {
            (2 * PAD + shown.max(1) * ROW_H) * k
        }
    }

    pub fn search_item_center(&self, index: usize) -> Option<(i32, i32)> {
        (index < self.finder_results().len())
            .then(|| center(search_item_rect(self.viewport(), self.k(), index)))
    }

    /// App `index` in the row under an empty field.
    pub fn search_app_center(&self, index: usize) -> Option<(i32, i32)> {
        (self.search_open && self.search_query.trim().is_empty() && index < AppId::ALL.len())
            .then(|| center(suggestion_rect(self.viewport(), self.k(), index)))
    }

    /// Moves along the row of apps under an empty field. False when it is not shown.
    pub(crate) fn finder_app_key(&mut self, key: Key) -> bool {
        if !self.search_query.trim().is_empty() {
            return false;
        }
        let n = AppId::ALL.len();
        self.search_app = match key {
            Key::Right | Key::Down | Key::Tab => Some(self.search_app.map_or(0, |i| (i + 1) % n)),
            Key::Left | Key::Up | Key::Backtab => {
                Some(self.search_app.map_or(n - 1, |i| (i + n - 1) % n))
            }
            Key::Enter => {
                if let Some(i) = self.search_app {
                    self.close_overlays();
                    self.open_app(AppId::ALL[i]);
                }
                return true;
            }
            _ => return false,
        };
        true
    }

    pub(crate) fn open_search_selected(&mut self) {
        let results = self.finder_results();
        let index = self.search_selected.min(results.len().saturating_sub(1));
        match results.into_iter().nth(index) {
            None => {}
            Some(Found::File(path)) => self.open_search_path(&path),
            Some(Found::App(app)) => {
                self.close_overlays();
                self.open_app(app);
            }
            Some(Found::Panel(panel)) => match panel {
                Panel::Clipboard => self.toggle_clipboard(),
                Panel::TimeTravel => self.toggle_timetravel(),
                Panel::Control => self.toggle_control(),
            },
            Some(Found::Setting(row)) => {
                self.close_overlays();
                self.open_app(AppId::Settings);
                self.settings_index = row as usize;
                self.app_page = crate::hosted::page_of(row);
                // What was searched for is shown, not the welcome, which is over.
                self.welcome_due &= !self.welcoming();
                self.welcome_opened = false;
                self.welcome = 0;
                if row.opens_page() {
                    self.change_setting(row);
                }
            }
            Some(Found::Answer(text)) => {
                self.close_overlays();
                // The number alone can be pasted where numbers are taken.
                let text = text.trim_start_matches("ca. ");
                self.clipboard.copy(text);
                self.notify("Søk", &format!("Kopierte {text}"));
            }
        }
    }

    /// A click while the search field is open.
    pub(crate) fn finder_pointer(&mut self, x: i32, y: i32) {
        let (w, k) = (self.viewport(), self.k());
        if self.search_query.trim().is_empty() {
            let hit = (0..AppId::ALL.len()).find(|&i| inside(suggestion_rect(w, k, i), x, y));
            if let Some(i) = hit {
                self.close_overlays();
                self.open_app(AppId::ALL[i]);
                return;
            }
        }
        let shown = self.finder_results().len();
        if let Some(i) = (0..shown).find(|&i| inside(search_item_rect(w, k, i), x, y)) {
            self.search_selected = i;
            self.open_search_selected();
        } else if !inside(search_panel_rect(w, k, self.finder_below(k)), x, y) {
            self.search_open = false;
        }
    }

    /// The app or answer in the search panel that is under the pointer.
    pub(crate) fn finder_hover(&self, x: i32, y: i32) -> Option<Rect> {
        let (w, k) = (self.viewport(), self.k());
        let apps = if self.search_query.trim().is_empty() {
            AppId::ALL.len()
        } else {
            0
        };
        (0..apps)
            .map(|i| suggestion_rect(w, k, i))
            .chain((0..self.finder_results().len()).map(|i| search_item_rect(w, k, i)))
            .find(|&r| inside(r, x, y))
    }

    pub(crate) fn finder_a11y(&self, out: &mut Vec<String>) {
        if !self.search_open {
            return;
        }
        let mut files = Vec::new();
        let total = self
            .search_index
            .query(self.search_query.trim(), SEARCH_MAX, &mut files);
        let found = self.finder_results();
        let shown_files = found.iter().filter(|f| matches!(f, Found::File(_))).count();
        out.push(format!(
            "search query=\"{}\" selected={} matches={} shown={}",
            self.search_query,
            self.search_selected,
            total + found.len() - shown_files,
            found.len()
        ));
        for (i, item) in found.iter().enumerate() {
            out.push(match item {
                Found::Answer(text) => format!("search-answer index={i} text=\"{text}\""),
                Found::App(app) => format!("search-app index={i} name=\"{}\"", app.title()),
                Found::Panel(panel) => {
                    format!("search-panel index={i} name=\"{}\"", panel.name())
                }
                Found::Setting(row) => {
                    format!("search-setting index={i} name=\"{}\"", row.name())
                }
                Found::File(path) => {
                    let rank = files.iter().find(|h| h.path == path).map_or(0, |h| h.rank);
                    format!(
                        "search-item index={i} path=\"{path}\" rank={}",
                        rank_name(rank)
                    )
                }
            });
        }
    }

    pub(crate) fn draw_finder(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        if !self.search_open {
            return;
        }
        let w = (c.width(), c.height());
        let panel = search_panel_rect(w, k, self.finder_below(k));
        let under = Rect::new(0, panel_h(k), w.0, w.1 - panel_h(k));
        look::dim(c, p, under);
        look::overlay(c, p, panel, k);
        let field = Rect::new(panel.x, panel.y, panel.w, FIELD_H * k);
        let glass = Rect::new(field.x + 16 * k, field.y, 26 * k, field.h);
        line_icons::draw(c, LineIcon::Search, glass, 24 * k, p.text);
        let big = style(ts::TITLE, ts::WEIGHT_REGULAR, k);
        let (tx, ty) = (field.x + 56 * k, field.y + 36 * k);
        if self.search_query.is_empty() {
            draw_text(c, "Søk eller regn ut", tx + 4 * k, ty, big, p.text_muted);
        }
        // The end of a long text is what matters while it is typed.
        let room = field.x + field.w - 20 * k - tx;
        let mut shown = self.search_query.as_str();
        while !shown.is_empty() && text_w(shown, big) > room {
            let mut rest = shown.chars();
            rest.next();
            shown = rest.as_str();
        }
        draw_text(c, shown, tx, ty, big, p.text);
        let caret = tx + text_w(shown, big) + k;
        self.note_caret(Rect::new(caret, field.y + 17 * k, 2 * k, 25 * k), p.accent);
        let line = Rect::new(field.x + k, field.y + field.h, field.w - 2 * k, k);
        c.fill_round_rect(line, 0, p.line, 200);

        let small = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        if self.search_query.trim().is_empty() {
            for (i, app) in AppId::ALL.into_iter().enumerate() {
                let cell = suggestion_rect(w, k, i);
                let face = Rect::new(
                    cell.x + (cell.w - 44 * k) / 2,
                    cell.y + 6 * k,
                    44 * k,
                    44 * k,
                );
                if self.search_app == Some(i) {
                    let r = Rect::new(cell.x, cell.y, cell.w, cell.h);
                    c.fill_round_rect(r, 12 * k, p.accent, 46);
                    zelqa_look::chosen(c, p, r, 12 * k, k);
                }
                look::app_icon(c, p, app, face, k);
                let x = cell.x + (cell.w - text_w(app.title(), small)) / 2;
                draw_text(c, app.title(), x, cell.y + 70 * k, small, p.text_muted);
            }
            return;
        }
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        let found = self.finder_results();
        if found.is_empty() {
            let row = search_item_rect(w, k, 0);
            let typed = self.search_query.trim();
            let words = if typed.ends_with(['+', '-', '*', '/', '(', '×', '÷', ',']) {
                "Skriv resten av regnestykket"
            } else if looks_like_a_sum(typed) {
                "Dette kan ikke regnes ut"
            } else {
                "Ingen treff"
            };
            draw_text(c, words, tx, row.y + 29 * k, body, p.text_muted);
        }
        for (i, item) in found.iter().enumerate() {
            let row = search_item_rect(w, k, i);
            if i == self.search_selected.min(found.len() - 1) {
                c.fill_round_rect(row, 12 * k, p.accent, 46);
                zelqa_look::chosen(c, p, row, 12 * k, k);
            }
            let face = Rect::new(row.x + 6 * k, row.y + 7 * k, 32 * k, 32 * k);
            let metal = |c: &mut Canvas<'_>, glyph| {
                let ink = look::metal(c, p, face, 9 * k, false, k);
                line_icons::draw(c, glyph, face, 18 * k, ink);
            };
            let (name, kind) = match item {
                Found::Answer(text) => {
                    look::app_icon(c, p, AppId::Calculator, face, k);
                    (format!("= {text}"), "Enter kopierer")
                }
                Found::App(app) => {
                    look::app_icon(c, p, *app, face, k);
                    // Said, since a file can have the same name as an app.
                    (String::from(app.title()), "App")
                }
                Found::Panel(panel) => {
                    metal(c, panel.icon());
                    (String::from(panel.name()), "")
                }
                Found::Setting(setting) => {
                    metal(c, setting.icon());
                    (String::from(setting.name()), "Innstilling")
                }
                Found::File(path) => {
                    let name = zelqa_search::file_name(path);
                    let (glyph, kind) = if name.ends_with(".png") {
                        (look::Glyph::FileImage, "Bilde")
                    } else if name.contains('.') {
                        (look::Glyph::FileText, "Fil")
                    } else {
                        (look::Glyph::Folder, "Mappe")
                    };
                    look::icon(c, glyph, face);
                    (String::from(name), kind)
                }
            };
            draw_text(c, &name, tx, row.y + 29 * k, body, p.text);
            let x = row.x + row.w - 12 * k - text_w(kind, small);
            draw_text(c, kind, x, row.y + 28 * k, small, p.text_muted);
        }
    }
}
