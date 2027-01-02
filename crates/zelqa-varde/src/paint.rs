// SPDX-License-Identifier: Apache-2.0
//! Draws a tree that has been laid out, in ZELQA's own materials.

use crate::canvas::Picture;
use crate::edit::{Edit, row_of, rows, veil};
use crate::image;
use crate::layout::{
    BOX, Layout, SWITCH, WALLPAPERS, arrow, cross, face, fitted, label_style, lines, picked, plays,
    style_of, theme, width_of, write,
};
use crate::menu::{Menu, Tip, room_for_name};
use crate::tree::{Kind, Look, Node, Tree, prop};
use crate::web::Stop;
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use zelqa_browser::layout::PxRect;
use zelqa_browser::render::paint_at;
use zelqa_design::{Appearance, Color, Palette, type_scale as ts};
use zelqa_gfx::{Canvas, FP, Rect, Style, sprite};
use zelqa_look::{hex, outline, overlay, ring, round_cover, switch};

/// Space between the edge of a field and its text.
pub(crate) const FIELD_PAD: i32 = 10;

/// What a field's placeholder may begin with to have a sign inside the field, before
/// what is written: how wide it is, which sign, and the placeholder itself.
pub(crate) fn field_lead(hint: &str) -> (i32, &str, &str) {
    let signs = [("søk:", 26), ("lås:", 26), ("usikker:", 118)];
    for (sign, wide) in signs {
        if let Some(rest) = hint.strip_prefix(sign) {
            return (wide, sign.trim_end_matches(':'), rest);
        }
    }
    (0, "", hint)
}
/// The height of a choice in an open picker.
pub(crate) const CHOICE_H: i32 = 32;
/// How wide the bar beside a scrolling area is, with the space around it.
pub(crate) const BAR_W: i32 = 12;

/// How wide a web page in `r` is laid out, in CSS pixels: as wide as `r`, less its scroll
/// bar when it is too high.
pub(crate) fn page_width(page: &crate::web::Page, r: Rect, k: i32) -> i32 {
    page.view.set((r.h / k).max(1));
    page.width_in((r.w / k).max(1), BAR_W)
}

/// All that decides how the app looks right now.
pub(crate) struct Scene<'a> {
    pub tree: &'a Tree,
    pub layout: &'a Layout,
    pub p: &'a Palette,
    pub k: i32,
    pub hover: Option<i32>,
    pub pressed: Option<i32>,
    pub focus: Option<i32>,
    /// The user got to the focus with the keyboard, so it is shown.
    pub by_keys: bool,
    pub caret: bool,
    pub edits: &'a [Edit],
    pub scrolled: &'a [(i32, i32)],
    pub pictures: &'a [(i32, &'a Picture)],
    /// The open picker, and the choice the keyboard is on.
    pub open: Option<(i32, usize)>,
    /// The open list of a choice on a web page.
    pub menu: Option<&'a Menu>,
    /// What is told of a field on a web page.
    pub tip: Option<&'a Tip>,
    /// The link of a web page the keyboard is on.
    pub link: Option<(i32, usize)>,
    /// What is dragged, and where the pointer is.
    pub dragged: Option<(i32, i32, i32)>,
}

/// The number of a node limited to what the app says it can be, as (value, from, to).
pub(crate) fn range(n: &Node) -> (i32, i32, i32) {
    let from = n.number(prop::FROM, 0);
    let to = n.number(prop::TO, 100).max(from);
    (n.number(prop::NUMBER, from).clamp(from, to), from, to)
}

fn baseline(r: Rect, style: &Style) -> i32 {
    r.y + r.h / 2 + style.size as i32 * 35 / 100
}

/// Where the list of an open picker is: under it, or above when there is no room.
pub(crate) fn list_of(r: Rect, choices: usize, h: i32, k: i32) -> Rect {
    let high = choices as i32 * CHOICE_H * k + 8 * k;
    let below = r.y + r.h + 4 * k;
    let y = match below + high <= h || r.y < h - below {
        true => below,
        false => (r.y - 4 * k - high).max(0),
    };
    Rect::new(r.x, y, r.w, high)
}

/// The bar of a scrolling area that is `whole` high and has gone `gone` of `reach`.
pub(crate) fn bar_of(r: Rect, reach: i32, gone: i32, k: i32) -> Rect {
    let whole = r.h + reach;
    let track = r.h - 8 * k;
    let h = (track * r.h / whole.max(1)).clamp(24 * k, track.max(24 * k));
    let along = i64::from(track - h) * i64::from(gone) / i64::from(reach.max(1));
    let y = r.y + 4 * k + along as i32;
    Rect::new(r.x + r.w - 9 * k, y, 5 * k, h)
}

/// How far the text of a one-line field is pushed left so that the caret is seen.
pub(crate) fn pushed(text: &str, edit: Option<&Edit>, style: &Style, room: i32) -> i32 {
    let at = edit.map_or(0, |e| width_of(&text[..e.caret.min(text.len())], style));
    (at + 2 - room).max(0)
}

impl Scene<'_> {
    fn edit(&self, id: i32) -> Option<&Edit> {
        self.edits.iter().find(|e| e.id == id)
    }

    pub fn draw(&self, c: &mut Canvas<'_>) {
        for &root in &self.tree.roots {
            self.node(c, root);
        }
        for &(i, reach) in &self.layout.reach {
            if reach > 0 && !self.tree.nodes.is_empty() {
                let id = self.tree.nodes[i].id;
                let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
                let ink = match self.tree.nodes[i].kind {
                    Kind::Web => crate::web::paper().text,
                    _ => self.p.text,
                };
                self.bar(c, self.layout.rects[i], reach, gone.clamp(0, reach), ink);
            }
        }
        if let Some((id, on)) = self.open
            && let Some(i) = self.tree.find(id)
        {
            self.list(c, i, on);
        }
        if let Some(menu) = self.menu {
            self.menu_list(c, menu);
        }
        if let Some(tip) = self.tip {
            self.told(c, tip);
        }
        if let Some((id, x, y)) = self.dragged
            && let Some(i) = self.tree.find(id)
        {
            let r = self.layout.rects[i];
            let ghost = Rect::new(x - r.w / 2, y - r.h / 2, r.w, r.h);
            c.fill_round_rect(ghost, 8 * self.k, self.p.signal, 70);
            outline(c, self.p, ghost, 8 * self.k, 120, self.k);
        }
    }

    /// A web page on its white paper, moved as far as it has been scrolled.
    fn page(&self, c: &mut Canvas<'_>, n: &Node, r: Rect) {
        let Some(page) = &n.page else {
            return;
        };
        let k = self.k;
        let light = crate::web::paper();
        let width = page_width(page, r, k);
        let laid = page.laid(width);
        let gone = self
            .scrolled
            .iter()
            .find(|s| s.0 == n.id)
            .map_or(0, |s| s.1);
        let gone = gone.clamp(0, (laid.height * k - r.h).max(0));
        page.set_down(gone / k);
        let laid = page.laid(width);
        let clip = self
            .tree
            .find(n.id)
            .map_or(r, |i| cross(r, self.layout.clips[i]));
        let shown = PxRect::new(clip.x, clip.y, clip.w, clip.h);
        let at = ((r.x, r.y - gone), k);
        let behind = page.behind(width).unwrap_or(light.surface);
        paint_at(c, &laid, light, behind, at, shown, |_| None);
        if self.focus == Some(n.id)
            && self.by_keys
            && let Some((id, on)) = self.link
            && id == n.id
            // Fields and buttons show it themselves, as the page styles them.
            && let Some((link, Stop::Link(_))) = page.stops(width).get(on)
        {
            let around = Rect::new(
                r.x + link.x * k - 2 * k,
                r.y - gone + link.y * k - 2 * k,
                link.w * k + 4 * k,
                link.h * k + 4 * k,
            );
            c.within(clip, |c| outline(c, self.p, around, 4 * k, 255, 2 * k));
        }
    }

    pub fn bar(&self, c: &mut Canvas<'_>, r: Rect, reach: i32, gone: i32, ink: Color) {
        let bar = bar_of(r, reach, gone, self.k);
        c.fill_round_rect(bar, bar.w / 2, ink, 90);
    }

    fn node(&self, c: &mut Canvas<'_>, i: usize) {
        let (n, r) = (&self.tree.nodes[i], self.layout.rects[i]);
        let clip = self.layout.clips[i];
        let shown = cross(r, clip);
        let sees = |kind| matches!(kind, Kind::Column | Kind::Row | Kind::Layers | Kind::Grid);
        if (shown.w <= 0 || shown.h <= 0) && !sees(n.kind) {
            return;
        }
        // What stands out from a control, its shadow and its ring, is not cut by the clip
        // unless something scrolls there.
        c.within(clip, |c| {
            self.ground(c, n, r);
            self.own(c, n, r)
        });
        if n.kind != Kind::Picker {
            for &child in &n.children {
                self.node(c, child);
            }
        }
    }

    /// What lies behind a node and its children: the panel of a list, and the mark on
    /// its chosen line, which takes in the sign before the name.
    fn ground(&self, c: &mut Canvas<'_>, n: &Node, r: Rect) {
        let (p, k) = (self.p, self.k);
        // A quiet area that scrolls has no box of its own.
        if n.kind == Kind::Scroll && n.look() != Look::Muted {
            self.well(c, r, 12 * k);
        }
        // Every other line of a table is a shade darker, to follow it across.
        if n.kind == Kind::Column {
            let tables = n.children.iter().filter(|&&c| self.is_table_line(c));
            for &row in tables.skip(1).step_by(2) {
                c.fill_round_rect(self.layout.rects[row], 6 * k, p.text, 12);
            }
        }
        // A quiet column is a group: a card with a line between what it holds.
        if n.kind == Kind::Column && n.look() == Look::Muted {
            c.fill_round_rect(r, 12 * k, p.text, 16);
            if p.is_high() {
                rim(c, r, 12 * k, p.line, 255, k);
            }
            let line = if p.is_high() {
                (p.line, 255)
            } else {
                (p.text, 26)
            };
            let pad = crate::layout::step(n.number(prop::PADDING, 0), k);
            let gap = crate::layout::step(n.number(prop::GAP, 0), k);
            for &child in n.children.iter().skip(1) {
                let top = self.layout.rects[child].y - gap / 2;
                let hair = Rect::new(r.x + pad, top, r.w - 2 * pad, k);
                c.fill_round_rect(hair, 0, line.0, line.1);
            }
        }
        if n.kind != Kind::Row {
            return;
        }
        // A quiet row of buttons is one control with segments: a track under them all.
        if n.look() == Look::Muted {
            let ends = n.children.first().zip(n.children.last());
            if let Some((&first, &last)) = ends {
                let (a, b) = (self.layout.rects[first], self.layout.rects[last]);
                let track = Rect::new(
                    a.x - 3 * k,
                    a.y - 3 * k,
                    b.x + b.w - a.x + 6 * k,
                    a.h + 6 * k,
                );
                c.fill_round_rect(track, 11 * k, p.text, 16);
                self.high_edge(c, track, 11 * k);
            }
        }
        for &child in &n.children {
            let button = &self.tree.nodes[child];
            if let Some(left) = self.layout.lines[child]
                && button.look() == Look::Strong
            {
                let line = self.layout.rects[child];
                let left = left - 4 * k;
                let mark = Rect::new(left, line.y, line.x + line.w - left, line.h);
                // A plain fill says which line: the signs have colours of their own.
                c.fill_round_rect(mark, 8 * k, p.text, 46);
                zelqa_look::chosen(c, p, mark, 8 * k, k);
            }
        }
    }

    /// Whether a button is one of the segments of a quiet row.
    fn is_segment(&self, n: &Node) -> bool {
        let button = self.index(n);
        self.tree.nodes.iter().any(|row| {
            row.kind == Kind::Row && row.look() == Look::Muted && row.children.contains(&button)
        })
    }

    /// A line of a list that has cells beside its name.
    fn is_table_line(&self, i: usize) -> bool {
        let n = &self.tree.nodes[i];
        let cell = |&c: &usize| {
            let n = &self.tree.nodes[c];
            n.kind == Kind::Text && n.has(prop::MAX_WIDTH)
        };
        n.children.iter().any(|&c| self.layout.lines[c].is_some()) && n.children.iter().any(cell)
    }

    fn own(&self, c: &mut Canvas<'_>, n: &Node, r: Rect) {
        let (p, k) = (self.p, self.k);
        let hovered = self.hover == Some(n.id);
        let pressed = self.pressed == Some(n.id) && hovered;
        let focused = self.focus == Some(n.id);
        match n.kind {
            Kind::Text => {
                let look = n.look();
                let room = r.w - 2 * crate::layout::step(n.number(prop::PADDING, 0), k);
                let (style, line) = fitted(&n.text, look, room, k);
                let ink = match look {
                    Look::Muted => p.text_muted,
                    _ => p.text,
                };
                let pad = crate::layout::step(n.number(prop::PADDING, 0), k);
                let mut y = r.y + pad;
                for text in lines(&n.text, &style, r.w - 2 * pad) {
                    let row = Rect::new(r.x, y, r.w, line);
                    let at = (r.x + pad, baseline(row, &style));
                    write(c, text.trim_end(), at, &style, ink);
                    y += line;
                }
            }
            Kind::Button if n.text.is_empty() => {}
            Kind::Button if arrow(&n.text).is_some() => {
                let round = 10 * k;
                let chosen = n.look() == Look::Strong;
                c.fill_round_rect(r, round, if chosen { p.signal } else { p.text }, 34);
                if chosen {
                    outline(c, p, r, round, 90, k);
                    ring(c, p, r, round, k);
                }
                self.light(c, r, round, hovered, pressed);
                let (which, high) = arrow(&n.text).unwrap_or((0, 36));
                let side = high * k;
                let at = (r.x + (r.w - side * 2 / 3) / 2, r.y + (r.h - side) / 2, side);
                match which {
                    0 => sprite(c, &ARROW_PLAIN[11 * 64 * 4..], 18 * 64 * 4, 64, at),
                    _ => sprite(c, ARROW_OWN, 64 * 4, 64, at),
                }
            }
            Kind::Button if face(&n.text).is_some() => {
                // Round, in the middle of its cell.
                let side = r.w.min(r.h) - 8 * k;
                let at = Rect::new(r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side, side);
                if n.look() == Look::Strong {
                    let around = Rect::new(at.x - 3 * k, at.y - 3 * k, side + 6 * k, side + 6 * k);
                    c.fill_round_rect(around, around.w / 2, p.signal, 255);
                }
                zelqa_look::portrait(c, face(&n.text).unwrap_or(0), at);
                self.light(c, at, side / 2, hovered, pressed);
            }
            Kind::Button if n.text.starts_with("felt:") => {
                // An empty field, faint: what it would hold is named in it.
                // A broken edge and no fill: nothing can be written here yet.
                self.dashed_edge(c, r);
                let (style, _) = style_of(Look::Normal, k);
                let name = n.text.trim_start_matches("felt:");
                let at = (r.x + 12 * k, baseline(r, &style));
                write(c, name, at, &style, p.text_muted);
                let mark = "Kommer";
                let at = (r.x + r.w - 12 * k - width_of(mark, &style), at.1);
                write(c, mark, at, &style, p.text_muted);
            }
            Kind::Button if plays(&n.text) => {
                // A round key with the sign for playing; faint when nothing can sound.
                let round = r.h / 2;
                let off = n.is_off();
                c.fill_round_rect(r, round, p.text, if off { 14 } else { 34 });
                self.high_edge(c, r, round);
                let ink = if off { p.text_muted } else { p.text };
                let (mid_x, mid_y, half) = (r.x + r.w / 2, r.y + r.h / 2, 6 * k);
                for row in -half..half {
                    let long = (half - row.abs()) * 3 / 2;
                    let line = Rect::new(mid_x - 3 * k, mid_y + row, long, 1);
                    c.fill_round_rect(line, 0, ink, if off { 120 } else { 255 });
                }
                if !off {
                    self.light(c, r, round, hovered, pressed);
                }
            }
            Kind::Button if theme(&n.text).is_some() => {
                // A small desktop in the colours of the theme: its bar, a window, a dock.
                let dark = theme(&n.text) == Some(true);
                let round = 8 * k;
                if n.look() == Look::Strong {
                    let around = Rect::new(r.x - 3 * k, r.y - 3 * k, r.w + 6 * k, r.h + 6 * k);
                    c.fill_round_rect(around, round + 3 * k, p.signal, 255);
                }
                let (desk, pane, ink) = match dark {
                    true => (0x001a_1d24, 0x002b_303a, 0x0090_98a6),
                    false => (0x00d9_dee6, 0x00ff_ffff, 0x0078_8290),
                };
                c.fill_round_rect(r, round, hex(desk), 255);
                let part = |x: i32, y: i32, w: i32, h: i32| {
                    let (x, w) = (r.x + r.w * x / 100, r.w * w / 100);
                    Rect::new(x, r.y + r.h * y / 100, w, r.h * h / 100)
                };
                // The bar follows the round corners above and is straight below.
                let bar = part(0, 0, 100, 12);
                c.fill_round_rect(
                    Rect::new(r.x, r.y, r.w, bar.h + round),
                    round,
                    hex(pane),
                    255,
                );
                c.fill_round_rect(Rect::new(r.x, r.y + bar.h, r.w, round), 0, hex(desk), 255);
                c.fill_round_rect(part(18, 25, 64, 50), 5 * k, hex(pane), 255);
                c.fill_round_rect(part(25, 36, 36, 6), 2 * k, hex(ink), 255);
                c.fill_round_rect(part(25, 50, 48, 6), 2 * k, hex(ink), 140);
                c.fill_round_rect(part(32, 83, 36, 11), 4 * k, hex(pane), 255);
                self.edge(c, r, round, p.text, 40);
                self.light(c, r, round, hovered, pressed);
            }
            Kind::Button if picked(&n.text).is_some() => {
                let round = 8 * k;
                if n.look() == Look::Strong {
                    let around = Rect::new(r.x - 3 * k, r.y - 3 * k, r.w + 6 * k, r.h + 6 * k);
                    c.fill_round_rect(around, round + 3 * k, p.signal, 255);
                }
                thumbnail(c, picked(&n.text).unwrap_or(0), r, round);
                self.light(c, r, round, hovered, pressed);
            }
            Kind::Button if n.text.starts_with("tegn:") => {
                let name = n.text.trim_start_matches("tegn:");
                self.light(c, r, r.h / 2, hovered, pressed);
                let side = 18 * k;
                let at = Rect::new(r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side, side);
                if p.is_high() && n.is_off() {
                    self.dashed_edge(c, r);
                } else {
                    self.high_edge(c, r, 10 * k);
                }
                let ink = match name {
                    _ if n.is_off() => p.text_muted,
                    "stjerne-full" => p.signal,
                    _ => p.text,
                };
                icon(c, name, at, ink);
            }
            Kind::Button if n.text.starts_with("fane:") => {
                let name = n.text.trim_start_matches("fane:");
                let (shown, name) = match name.strip_prefix('*') {
                    Some(name) => (true, name),
                    None => (false, name),
                };
                let (coming, name) = match name.strip_prefix('~') {
                    Some(name) => (true, name),
                    None => (false, name),
                };
                // The one shown is raised, together with the cross that stands on it.
                if shown {
                    let next = self.index(n) + 1;
                    let cross = self.tree.nodes.get(next);
                    let cross = cross.filter(|n| n.text.starts_with("lukkfane:"));
                    let wide = cross.map_or(0, |_| self.layout.rects[next].w);
                    let whole = Rect::new(r.x, r.y, r.w + wide, r.h);
                    c.fill_round_rect(whole, 10 * k, p.text, 34);
                    self.high_edge(c, whole, 10 * k);
                }
                self.light(c, r, 10 * k, hovered, pressed);
                let side = 18 * k;
                let at = Rect::new(r.x + 8 * k, r.y + (r.h - side) / 2, side, side);
                if coming {
                    let dot = 8 * k;
                    let on = Rect::new(at.x + (side - dot) / 2, r.y + (r.h - dot) / 2, dot, dot);
                    c.fill_round_rect(on, dot / 2, p.signal, 255);
                } else {
                    badge(c, name, at, 6 * k, ts::CAPTION * k as u32);
                }
                let style = label_style(k);
                let x = at.x + side + 8 * k;
                let room = r.x + r.w - x - 4 * k;
                if room > 12 * k {
                    let text = fit(name, &style, room);
                    let ink = if shown { p.text } else { p.text_muted };
                    write(c, &text, (x, baseline(r, &style)), &style, ink);
                }
            }
            Kind::Button if n.text.starts_with("lukkfane:") => {
                let side = 20 * k;
                let spot = Rect::new(r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side, side);
                self.light(c, spot, side / 2, hovered, pressed);
                let side = 12 * k;
                let at = Rect::new(r.x + (r.w - side) / 2, r.y + (r.h - side) / 2, side, side);
                icon(c, "lukk", at, p.text);
            }
            Kind::Button if n.text.starts_with("side:") => {
                let name = n.text.trim_start_matches("side:");
                c.fill_round_rect(r, 16 * k, p.text, 12);
                self.high_edge(c, r, 16 * k);
                self.light(c, r, 16 * k, hovered, pressed);
                // One being taken away has a cross on its corner.
                let (leaving, name) = match name.strip_prefix('×') {
                    Some(name) => (true, name),
                    None => (false, name),
                };
                let side = 58 * k;
                let at = Rect::new(r.x + (r.w - side) / 2, r.y + 8 * k, side, side);
                badge(c, name, at, 18 * k, (ts::TITLE + 10) * k as u32);
                if leaving {
                    let dot = 22 * k;
                    let on = Rect::new(at.x + at.w - dot / 2, at.y - dot / 3, dot, dot);
                    c.fill_round_rect(on, dot / 2, hex(0x00d6_4545), 255);
                    let style = label_style(k);
                    let x = on.x + (on.w - width_of("×", &style)) / 2;
                    write(c, "×", (x, baseline(on, &style)), &style, hex(0x00ff_ffff));
                }
                let style = label_style(k);
                let text = fit(name, &style, r.w - 8 * k);
                let x = r.x + (r.w - width_of(&text, &style)) / 2;
                write(c, &text, (x, r.y + r.h - 12 * k), &style, p.text);
            }
            Kind::Button if n.text.starts_with("rad:") => {
                let line = n.text.trim_start_matches("rad:");
                let (title, place) = line.split_once('\t').unwrap_or((line, ""));
                self.light(c, r, 10 * k, hovered, pressed);
                let side = 28 * k;
                let at = Rect::new(r.x + 10 * k, r.y + (r.h - side) / 2, side, side);
                badge(c, title, at, side / 2, ts::BODY * k as u32);
                let mut style = label_style(k);
                style.weight = ts::WEIGHT_REGULAR;
                let quiet = fit(place, &style, r.w * 2 / 5);
                let right = r.x + r.w - 14 * k - width_of(&quiet, &style);
                write(
                    c,
                    &quiet,
                    (right, baseline(r, &style)),
                    &style,
                    p.text_muted,
                );
                let x = at.x + at.w + 12 * k;
                let text = fit(title, &style, right - x - 16 * k);
                write(c, &text, (x, baseline(r, &style)), &style, p.text);
            }
            Kind::Button => {
                // A key as tall as those of a grid is round.
                let key = r.h >= 48 * k;
                let round = match self.is_segment(n) {
                    true => (8 * k).min(r.h / 2),
                    false if key => r.h / 2,
                    false => (12 * k).min(r.h / 2),
                };
                let line = self.layout.lines[self.index(n)].is_some();
                // Flat keys, told apart by their colour alone: no shine and no shadow.
                let ink = match n.look() {
                    // High contrast: what cannot be used has no fill and a broken edge.
                    _ if (p.is_high() && n.is_off() || n.is_coming()) && !line => {
                        self.dashed_edge(c, r);
                        p.text_muted
                    }
                    // The chosen line of a list has its mark behind it already.
                    Look::Strong if line => p.text,
                    // The chosen segment is raised from its track, not painted over.
                    Look::Strong if self.is_segment(n) => {
                        // Lighter than its track: white in the light theme.
                        if p.text.r < 128 {
                            c.fill_round_rect(r, 8 * k, p.surface_raised, 255);
                            self.edge(c, r, 8 * k, p.text, 40);
                        } else {
                            c.fill_round_rect(r, 8 * k, p.text, 56);
                        }
                        zelqa_look::chosen(c, p, r, 8 * k, k);
                        p.text
                    }
                    Look::Normal if self.is_segment(n) => p.text_muted,
                    Look::Strong => {
                        c.fill_round_rect(r, round, p.signal, 255);
                        p.on_signal
                    }
                    Look::Muted => {
                        // The lines of a list are told apart by their places.
                        if !line {
                            c.fill_round_rect(r, round, p.text, if key { 84 } else { 14 });
                            self.high_edge(c, r, round);
                        }
                        // One that cannot be used now is written faintly.
                        if n.is_off() { p.text_muted } else { p.text }
                    }
                    Look::Tinted => {
                        c.fill_round_rect(r, round, p.signal, 96);
                        self.high_edge(c, r, round);
                        p.text
                    }
                    Look::Normal | Look::Large => {
                        c.fill_round_rect(r, round, p.text, 34);
                        self.high_edge(c, r, round);
                        p.text
                    }
                };
                // The chosen line's mark is one piece: the pointer lights none of it.
                if !(line && n.look() == Look::Strong) {
                    // A line of a list is lit as it is marked: with the sign before it.
                    let lit = match self.layout.lines[self.index(n)] {
                        Some(left) => {
                            let left = left - 4 * k;
                            Rect::new(left, r.y, r.x + r.w - left, r.h)
                        }
                        None => r,
                    };
                    let round = if line { (10 * k).min(lit.h / 2) } else { round };
                    self.light(c, lit, round, hovered, pressed);
                }
                // A single sign, as on a key pad, is drawn large enough to aim at.
                let mut style = label_style(k);
                // The lines of a list are read, not pressed: only the chosen one is heavy.
                if line && n.look() != Look::Strong {
                    style.weight = ts::WEIGHT_REGULAR;
                }
                if key {
                    // The signs of the sums are drawn larger than the figures.
                    let sign = matches!(n.text.as_str(), "÷" | "×" | "−" | "+" | "=" | "⌫");
                    let size = if sign { ts::TITLE + 18 } else { ts::TITLE + 8 };
                    style.size = size * k as u32;
                } else if matches!(n.text.as_str(), "‹" | "›") {
                    style.size = (ts::TITLE + 10) * k as u32;
                } else if n.text.chars().count() == 1 && !line {
                    style.size = ts::TITLE * k as u32;
                }
                // Text too wide for the button ends in dots.
                let text = fit(&n.text, &style, r.w - if line { 24 * k } else { 16 * k });
                let x = match line {
                    true => r.x + 4 * k,
                    false => r.x + (r.w - width_of(&text, &style)) / 2,
                };
                write(c, &text, (x, baseline(r, &style)), &style, ink);
            }
            // The drawing of the browser's icon on its own, in the colour of the text.
            Kind::Icon if n.text == "merke:nett" => mark(c, r, p.text),
            // ZELQA's own mark, as in the top bar.
            Kind::Icon if n.text == "merke:zelqa" => {
                zelqa_gfx::logo::draw(c, r.x, r.y, r.w, p.text);
            }
            // A warning is in the signal colour, so that it is not taken for the rest.
            Kind::Icon if n.text == "varsel" => icon(c, &n.text, r, p.signal),
            Kind::Icon if face(&n.text).is_some() => {
                zelqa_look::portrait(c, face(&n.text).unwrap_or(0), r);
            }
            // A sign of a settings page stands white on a tile of its own colour.
            Kind::Icon if n.text.starts_with("flis:") => {
                let name = n.text.trim_start_matches("flis:");
                c.fill_round_rect(r, 6 * k, hex(tile(name)), 255);
                let inside = Rect::new(r.x + 3 * k, r.y + 3 * k, r.w - 6 * k, r.h - 6 * k);
                icon(c, name, inside, hex(0x00ff_ffff));
            }
            Kind::Icon if n.text == "stor:wifi" => {
                c.fill_round_rect(r, 14 * k, hex(tile("wifi")), 255);
                let inset = 10 * k;
                let inside = Rect::new(r.x + inset, r.y + inset, r.w - 2 * inset, r.h - 2 * inset);
                let white = hex(0x00ff_ffff);
                zelqa_look::waves(c, inside, 4, (white, white));
            }
            // A lock beside a name, quieter than the name.
            Kind::Icon if n.text == "svak:lås" => {
                let inside = Rect::new(r.x + 2 * k, r.y + 2 * k, r.w - 4 * k, r.h - 4 * k);
                icon(c, "lås", inside, p.text_muted);
            }
            Kind::Icon if n.text.starts_with("signal:") => {
                let lit = n.text.trim_start_matches("signal:").parse().unwrap_or(0);
                zelqa_look::waves(c, r, lit, (p.signal, p.text));
            }
            Kind::Icon => match picture(&n.text) {
                // A little larger than a sign in lines: a list line has the height for it.
                Some(at) => {
                    let side = r.w.min(r.h) + 6 * k;
                    let (x, y) = (r.x + (r.w - side) / 2, r.y + (r.h - side) / 2);
                    let data = &PICTURES[at * PICTURE_SIDE * 4..];
                    let row = PICTURES_ALL * PICTURE_SIDE * 4;
                    sprite(c, data, row, PICTURE_SIDE as u32, (x, y, side));
                }
                None => icon(c, &n.text, r, p.text),
            },
            Kind::Field => self.field(c, n, r, focused),
            Kind::TextArea => self.area(c, n, r, focused),
            Kind::Checkbox | Kind::Switch => {
                let on = n.number(prop::ON, 0) != 0;
                let (style, _) = style_of(Look::Normal, k);
                let wide = if n.kind == Kind::Switch {
                    let (w, h) = (SWITCH.0 * k, SWITCH.1 * k);
                    let track = Rect::new(r.x, r.y + (r.h - h) / 2, w, h);
                    switch(c, p, track, on, k);
                    self.light(c, track, h / 2, hovered, pressed);
                    w
                } else {
                    let side = BOX * k;
                    let square = Rect::new(r.x, r.y + (r.h - side) / 2, side, side);
                    self.tick(c, square, on);
                    self.light(c, square, 6 * k, hovered, pressed);
                    side
                };
                let at = (r.x + wide + 10 * k, baseline(r, &style));
                write(c, &n.text, at, &style, p.text);
            }
            Kind::Progress => {
                self.track(c, r);
                let part = n.number(prop::PERCENT, 0).clamp(0, 100);
                let w = r.w * part / 100;
                if w > 0 {
                    let done = Rect::new(r.x, r.y, w.max(r.h), r.h);
                    c.fill_round_rect(done, r.h / 2, p.signal, 255);
                }
            }
            Kind::Slider => {
                let (value, from, to) = range(n);
                let line = Rect::new(r.x, r.y + r.h / 2 - 3 * k, r.w, 6 * k);
                self.track(c, line);
                let side = 20 * k;
                let span = i64::from(to) - i64::from(from);
                let gone = (i64::from(value) - i64::from(from)) * i64::from(r.w - side);
                let x = r.x + (gone / span.max(1)) as i32;
                let done = Rect::new(line.x, line.y, x - r.x + side / 2, line.h);
                c.fill_round_rect(done, 3 * k, p.signal, 255);
                let knob = Rect::new(x, r.y + (r.h - side) / 2, side, side);
                zelqa_look::shadow(c, p, knob, side / 2, (2 * k, 5 * k), 90);
                c.fill_round_rect(knob, side / 2, hex(0x00f7_f9fb), 255);
                self.light(c, knob, side / 2, false, self.pressed == Some(n.id));
            }
            Kind::Picker => {
                self.well(c, r, 10 * k);
                self.light(c, r, 10 * k, hovered, pressed);
                let (style, _) = style_of(Look::Normal, k);
                let chosen = usize::try_from(n.number(prop::NUMBER, 0)).unwrap_or(0);
                if let Some(&child) = n.children.get(chosen) {
                    let at = (r.x + 14 * k, baseline(r, &style));
                    write(c, &self.tree.nodes[child].text, at, &style, p.text);
                }
                let (x, y) = (r.x + r.w - 18 * k, r.y + r.h / 2);
                let at = |dx: i32, dy: i32| ((x + dx * k) * FP, (y + dy * k) * FP);
                let sign = [at(-5, -2), at(0, 3), at(5, -2)];
                c.stroke(&sign, 2 * k * FP, p.text_muted, 255);
            }
            Kind::Canvas => {
                if let Some((_, picture)) = self.pictures.iter().find(|x| x.0 == n.id) {
                    blit(c, picture, r.x, r.y);
                }
            }
            Kind::Image => {
                if let Some(picture) = &n.image {
                    let fill = n.number(prop::FILL, 0) != 0;
                    image::scaled(picture, (r.w, r.h), fill, k, |x, y, px| {
                        // Squares of two greys show through what is not opaque, so
                        // that dark and light drawings are both seen.
                        if px >> 24 < 255 {
                            let odd = (x / (8 * k) + y / (8 * k)) % 2 != 0;
                            let grey = if odd { 150 } else { 190 };
                            c.blend(r.x + x, r.y + y, Color::rgb(grey, grey, grey), 255);
                        }
                        pixel(c, r.x + x, r.y + y, px);
                    });
                    if n.is_choosable() {
                        self.light(c, r, 0, hovered, pressed);
                    }
                } else if n.has(prop::MAX_WIDTH) {
                    // A small picture that cannot be: a quiet square with as much of
                    // the end of its name as there is room for.
                    let (style, line) = style_of(Look::Muted, k);
                    self.well(c, r, 8 * k);
                    let mut name: String = n.hint.clone();
                    let room = r.w - 12 * k;
                    if width_of(&name, &style) > room {
                        let mut tail: Vec<char> = name.chars().collect();
                        while !tail.is_empty() {
                            name = core::iter::once('…').chain(tail.iter().copied()).collect();
                            if width_of(&name, &style) <= room {
                                break;
                            }
                            tail.remove(0);
                        }
                    }
                    let x = r.x + (r.w - width_of(&name, &style)) / 2;
                    write(
                        c,
                        "?",
                        (r.x + (r.w - width_of("?", &style)) / 2, r.y + r.h / 2),
                        &style,
                        p.text_muted,
                    );
                    write(c, &name, (x, r.y + r.h / 2 + line), &style, p.text_muted);
                    if n.is_choosable() {
                        self.light(c, r, 8 * k, hovered, pressed);
                    }
                } else {
                    let (style, line) = style_of(Look::Muted, k);
                    let words = "Kan ikke vise: for stort eller ukjent format";
                    let at = (
                        r.x + (r.w - width_of(words, &style)) / 2,
                        r.y + (r.h + line / 2) / 2,
                    );
                    write(c, words, at, &style, p.text_muted);
                }
            }
            Kind::Web => self.page(c, n, r),
            Kind::Column | Kind::Row | Kind::Grid | Kind::Scroll | Kind::Layers => {}
        }
        if focused && self.by_keys && !matches!(n.kind, Kind::Field | Kind::TextArea) {
            let round = match n.kind {
                Kind::Switch | Kind::Checkbox => 6 * k,
                Kind::Slider => r.h / 2,
                _ => 12 * k,
            };
            match n.kind {
                // What has the keyboard in a page shows it itself, and a page fills the
                // window: its own mark is just inside its edge.
                Kind::Web => {
                    let inside = n.page.as_ref().is_some_and(|p| p.writing().is_some());
                    if !inside && self.link.is_none_or(|l| l.0 != n.id) {
                        rim(c, r, 0, p.signal, 255, 2 * k);
                    }
                }
                _ => ring(c, p, r, round, k),
            }
        }
    }

    /// The edge of something that can be pressed or filled in: faint, or in high
    /// contrast a full line.
    fn edge(&self, c: &mut Canvas<'_>, r: Rect, round: i32, ink: Color, alpha: u8) {
        match self.p.is_high() {
            true => rim(c, r, round, self.p.line, 255, self.k),
            false => rim(c, r, round, ink, alpha, self.k),
        }
    }

    /// Where high contrast needs an edge that the ordinary appearances do without.
    fn high_edge(&self, c: &mut Canvas<'_>, r: Rect, round: i32) {
        if self.p.is_high() {
            rim(c, r, round, self.p.line, 255, self.k);
        }
    }

    /// The broken edge round a key or a field that is not built yet, and in high contrast
    /// round one that cannot be used.
    fn dashed_edge(&self, c: &mut Canvas<'_>, r: Rect) {
        let (k, t) = (self.k, 2 * self.k);
        // The hairline colour is too faint to say that here is a key, above all on a light
        // surface: the muted text colour is used, and in high contrast the full line.
        let (ink, alpha) = match self.p.is_high() {
            true => (self.p.line, 255),
            false => (self.p.text_muted, 180),
        };
        let dash = 4 * k;
        // Evenly set out so that a side begins and ends with a dash: the four corners are
        // then whole and alike, whatever the size.
        let places = |length: i32| {
            let n = ((length + dash) / (2 * dash)).max(2);
            (0..n).map(move |i| i * (length - dash).max(0) / (n - 1))
        };
        for x in places(r.w) {
            let w = dash.min(r.w);
            c.fill_round_rect(Rect::new(r.x + x, r.y, w, t), 0, ink, alpha);
            c.fill_round_rect(Rect::new(r.x + x, r.y + r.h - t, w, t), 0, ink, alpha);
        }
        // The sides stop short of the top and the bottom: a corner drawn twice is darker.
        let (top, bottom) = (r.y + t, r.y + r.h - t);
        for y in places(r.h) {
            let y0 = (r.y + y).max(top);
            let h = (r.y + y + dash).min(bottom) - y0;
            if h > 0 {
                c.fill_round_rect(Rect::new(r.x, y0, t, h), 0, ink, alpha);
                c.fill_round_rect(Rect::new(r.x + r.w - t, y0, t, h), 0, ink, alpha);
            }
        }
    }

    /// What stands in an empty field, and its colour. In high contrast it ends in dots
    /// and is dimmer than what is typed, so that it is not read as a value.
    fn hint<'h>(&self, hint: &'h str) -> (Cow<'h, str>, Color) {
        match self.p.is_high() {
            true if !hint.is_empty() && !hint.ends_with('…') => {
                (Cow::Owned(format!("{hint}…")), self.p.line)
            }
            true => (Cow::Borrowed(hint), self.p.line),
            false => (Cow::Borrowed(hint), self.p.text_muted),
        }
    }

    /// Light on what the pointer is over, and shade on what it presses.
    fn light(&self, c: &mut Canvas<'_>, r: Rect, round: i32, hovered: bool, pressed: bool) {
        if pressed {
            c.fill_round_rect(r, round, self.p.shadow, 60);
        } else if hovered {
            c.fill_round_rect(r, round, self.p.glass_edge, 28);
        }
    }

    /// A hollow in the surface, for what the user fills.
    fn well(&self, c: &mut Canvas<'_>, r: Rect, round: i32) {
        c.fill_round_rect(r, round, self.p.background_bottom, 150);
        self.edge(c, r, round, self.p.text, 40);
    }

    fn track(&self, c: &mut Canvas<'_>, r: Rect) {
        c.fill_round_rect(r, r.h / 2, self.p.text, 44);
        self.high_edge(c, r, r.h / 2);
    }

    fn tick(&self, c: &mut Canvas<'_>, r: Rect, on: bool) {
        let k = self.k;
        if !on {
            self.well(c, r, 6 * k);
            return;
        }
        c.fill_round_rect(r, 6 * k, self.p.signal, 255);
        let at = |x: i32, y: i32| (r.x * FP + r.w * FP * x / 20, r.y * FP + r.h * FP * y / 20);
        let sign = [at(5, 10), at(9, 14), at(15, 6)];
        c.stroke(&sign, 5 * k * FP / 2, self.p.on_signal, 255);
    }

    fn frame(&self, c: &mut Canvas<'_>, r: Rect, focused: bool) {
        // A tall field of one line, as the one a start page searches with, is rounder; an
        // area of many lines is much higher and keeps its corners.
        let tall = (44 * self.k..=64 * self.k).contains(&r.h);
        let round = if tall { r.h / 2 } else { 10 * self.k };
        self.well(c, r, round);
        if focused {
            rim(c, r, round, self.p.signal, 255, 2 * self.k);
        }
    }

    fn field(&self, c: &mut Canvas<'_>, n: &Node, r: Rect, focused: bool) {
        let (p, k) = (self.p, self.k);
        self.frame(c, r, focused);
        let (style, line) = style_of(Look::Normal, k);
        let (lead, sign, hint) = field_lead(&n.hint);
        if lead > 0 {
            let side = 16 * k;
            let at = Rect::new(
                r.x + (FIELD_PAD + 2) * k,
                r.y + (r.h - side) / 2,
                side,
                side,
            );
            match sign {
                "usikker" => {
                    icon(c, "varsel", at, p.signal);
                    let x = at.x + side + 6 * k;
                    write(
                        c,
                        "Ikke sikker",
                        (x, baseline(r, &style)),
                        &style,
                        p.text_muted,
                    );
                }
                sign => icon(c, sign, at, p.text_muted),
            }
        }
        let left = r.x + (FIELD_PAD + lead) * k;
        let room = Rect::new(left, r.y, r.w - (2 * FIELD_PAD + lead) * k, r.h);
        let edit = self.edit(n.id).filter(|_| focused);
        // A secret is drawn as its dots, with the caret among them.
        let dots = n.is_secret().then(|| veil(&n.text));
        let veiled = edit.filter(|_| n.is_secret()).map(|e| e.veiled(&n.text));
        let edit = veiled.as_ref().or(edit);
        let text = dots.as_deref().unwrap_or(&n.text);
        let base = baseline(r, &style);
        c.within(cross(room, self.layout.clips[self.index(n)]), |c| {
            if text.is_empty() {
                let (words, ink) = self.hint(hint);
                write(c, &words, (room.x, base), &style, ink);
            }
            if edit.is_none() && width_of(text, &style) > room.w {
                write(
                    c,
                    &fit(text, &style, room.w),
                    (room.x, base),
                    &style,
                    p.text,
                );
                return;
            }
            let x = room.x - pushed(text, edit, &style, room.w);
            let row = Rect::new(x, r.y + (r.h - line) / 2, room.w, line);
            self.words(c, text, (0, text.len()), row, edit, base);
        });
    }

    fn index(&self, n: &Node) -> usize {
        self.tree.find(n.id).unwrap_or(0)
    }

    /// One row of a text the user can write in, with what is marked and the caret.
    fn words(
        &self,
        c: &mut Canvas<'_>,
        text: &str,
        (from, to): (usize, usize),
        row: Rect,
        edit: Option<&Edit>,
        base: i32,
    ) {
        let (style, _) = style_of(Look::Normal, self.k);
        let x_of = |at: usize| row.x + width_of(&text[from..at.clamp(from, to)], &style);
        if let Some(edit) = edit {
            let (a, b) = edit.marked();
            if a < b && a <= to && b >= from {
                // A marked line shift is seen as a little more after the line.
                let more = if b > to { 6 * self.k } else { 0 };
                let w = x_of(b) + more - x_of(a);
                let mark = Rect::new(x_of(a), row.y, w, row.h);
                c.fill_round_rect(mark, 0, self.p.signal, 90);
            }
        }
        write(c, &text[from..to], (row.x, base), &style, self.p.text);
        if let Some(edit) = edit
            && self.caret
            && edit.caret >= from
            && edit.caret <= to
        {
            let caret = Rect::new(
                x_of(edit.caret),
                row.y + self.k,
                2 * self.k,
                row.h - 2 * self.k,
            );
            c.fill_round_rect(caret, 0, self.p.signal, 255);
        }
    }

    fn area(&self, c: &mut Canvas<'_>, n: &Node, r: Rect, focused: bool) {
        let k = self.k;
        self.frame(c, r, focused);
        let (style, line) = style_of(Look::Normal, k);
        let room = area_room(r, k);
        let edit = self.edit(n.id).filter(|_| focused);
        let gone = self
            .scrolled
            .iter()
            .find(|s| s.0 == n.id)
            .map_or(0, |s| s.1);
        let inside = Rect::new(r.x + 2 * k, r.y + 2 * k, r.w - 4 * k, r.h - 4 * k);
        c.within(cross(inside, self.layout.clips[self.index(n)]), |c| {
            if n.text.is_empty() {
                let top = Rect::new(room.x, room.y, room.w, line);
                let at = (room.x, baseline(top, &style));
                let (words, ink) = self.hint(&n.hint);
                write(c, &words, at, &style, ink);
            }
            let rows = rows(&n.text, &style, Some(room.w));
            // The caret is at the start of a row, not also at the end of the one before.
            let at = edit.map(|e| row_of(&rows, e.caret));
            let first = (gone / line).max(0) as usize;
            let seen = (r.h / line + 2) as usize;
            for (i, &row) in rows.iter().enumerate().skip(first).take(seen) {
                let y = room.y + i as i32 * line - gone;
                let place = Rect::new(room.x, y, room.w, line);
                let scene = Scene {
                    caret: self.caret && at == Some(i),
                    ..*self
                };
                scene.words(c, &n.text, row, place, edit, baseline(place, &style));
            }
        });
    }

    /// What the reader is told about a field, with a sign that it is to be seen to.
    fn told(&self, c: &mut Canvas<'_>, tip: &Tip) {
        let k = self.k;
        let p = Appearance::Light.with_contrast(self.p.is_high()).palette();
        let (style, _) = style_of(Look::Normal, k);
        let wide = crate::layout::width_of(&tip.words, &style);
        let r = tip.frame(wide, (c.width(), c.height(), k));
        overlay(c, p, r, k);
        c.fill_round_rect(r, 10 * k, p.surface_raised, 255);
        let sign = Rect::new(r.x + 10 * k, r.y + (r.h - 18 * k) / 2, 18 * k, 18 * k);
        c.fill_round_rect(sign, 9 * k, p.signal, 255);
        let mark = Rect::new(sign.x + 8 * k, sign.y + 4 * k, 2 * k, 6 * k);
        c.fill_round_rect(mark, k, p.on_signal, 255);
        let dot = Rect::new(mark.x, mark.y + 8 * k, 2 * k, 2 * k);
        c.fill_round_rect(dot, k, p.on_signal, 255);
        let room = r.w - 48 * k;
        let at = (sign.x + sign.w + 8 * k, baseline(r, &style));
        write(c, &fit(&tip.words, &style, room), at, &style, p.text);
    }

    /// The open list of a choice on a web page.
    fn menu_list(&self, c: &mut Canvas<'_>, menu: &Menu) {
        // It is a part of the page it is opened on, which is on light paper.
        let k = self.k;
        let light = Appearance::Light.with_contrast(self.p.is_high());
        let p = light.palette();
        let (w, h) = (c.width(), c.height());
        let r = menu.frame(w, h, k);
        overlay(c, p, r, k);
        c.fill_round_rect(r, 12 * k, p.surface_raised, 250);
        let (style, _) = style_of(Look::Normal, k);
        let rows = menu.rows(h, k);
        let seen = menu.choices.iter().enumerate().skip(menu.first).take(rows);
        for (row, (n, (name, usable))) in seen.enumerate() {
            let y = r.y + 4 * k + row as i32 * CHOICE_H * k;
            let place = Rect::new(r.x + 4 * k, y, r.w - 8 * k, CHOICE_H * k);
            let ink = if n == menu.on {
                c.fill_round_rect(place, 8 * k, p.signal, 255);
                p.on_signal
            } else if *usable {
                p.text
            } else {
                p.text_muted
            };
            let at = (place.x + 10 * k, baseline(place, &style));
            write(
                c,
                &fit(name, &style, room_for_name(r.w, k)),
                at,
                &style,
                ink,
            );
        }
        if rows < menu.choices.len() {
            let row = CHOICE_H * k;
            let gone = menu.first as i32 * row;
            let reach = (menu.choices.len() - rows) as i32 * row;
            self.bar(c, r, reach, gone, p.text);
        }
    }

    fn list(&self, c: &mut Canvas<'_>, i: usize, on: usize) {
        let (p, k) = (self.p, self.k);
        let n = &self.tree.nodes[i];
        let r = list_of(self.layout.rects[i], n.children.len(), c.height(), k);
        overlay(c, p, r, k);
        c.fill_round_rect(r, 12 * k, p.surface_raised, 235);
        let (style, _) = style_of(Look::Normal, k);
        for (row, &child) in n.children.iter().enumerate() {
            let y = r.y + 4 * k + row as i32 * CHOICE_H * k;
            let place = Rect::new(r.x + 4 * k, y, r.w - 8 * k, CHOICE_H * k);
            let ink = if row == on {
                c.fill_round_rect(place, 8 * k, p.signal, 255);
                p.on_signal
            } else {
                p.text
            };
            let at = (place.x + 10 * k, baseline(place, &style));
            write(c, &self.tree.nodes[child].text, at, &style, ink);
        }
    }
}

/// `text`, or as much of it as `room` pixels hold, followed by dots.
pub(crate) fn fit(text: &str, style: &Style, room: i32) -> String {
    let mut text = String::from(text);
    if width_of(&text, style) > room {
        while !text.is_empty() && width_of(&format!("{text}..."), style) > room {
            text.pop();
        }
        text.push_str("...");
    }
    text
}

/// Where the text of a text area is, inside its frame.
pub(crate) fn area_room(r: Rect, k: i32) -> Rect {
    let pad = 14 * k;
    Rect::new(
        r.x + pad,
        r.y + pad - 2 * k,
        (r.w - 2 * pad - 4 * k).max(k),
        (r.h - 2 * pad + 4 * k).max(k),
    )
}

/// A line just inside the edge of a rounded rectangle.
fn rim(c: &mut Canvas<'_>, r: Rect, round: i32, ink: Color, alpha: u8, wide: i32) {
    let round = round.min(r.w / 2).min(r.h / 2).max(wide);
    for y in 0..r.h {
        let corner = y < round || y >= r.h - round;
        let edge = y < wide || y >= r.h - wide;
        let mut dot = |x: i32| {
            let outer = round_cover(r.w, r.h, round, x, y);
            let (ix, iy) = (x - wide, y - wide);
            let within = ix >= 0 && iy >= 0 && ix < r.w - 2 * wide && iy < r.h - 2 * wide;
            let inner = match within {
                true => round_cover(r.w - 2 * wide, r.h - 2 * wide, round - wide, ix, iy),
                false => 0,
            };
            let part = u32::from(outer.saturating_sub(inner)) * u32::from(alpha) / 255;
            c.blend(r.x + x, r.y + y, ink, part as u8);
        };
        if edge {
            (0..r.w).for_each(&mut dot);
        } else {
            let side = if corner { round } else { wide };
            (0..side).chain(r.w - side..r.w).for_each(&mut dot);
        }
    }
}

/// Puts a finished picture on the canvas with its corner at (`x`, `y`).
fn blit(c: &mut Canvas<'_>, picture: &Picture, x: i32, y: i32) {
    for (row, line) in picture
        .px
        .chunks_exact(picture.w.max(1) as usize)
        .enumerate()
    {
        for (column, &px) in line.iter().enumerate() {
            pixel(c, x + column as i32, y + row as i32, px);
        }
    }
}

/// One pixel of a [`Picture`], whose colours are multiplied by how opaque it is.
fn pixel(c: &mut Canvas<'_>, x: i32, y: i32, px: u32) {
    let a = px >> 24;
    if a > 0 {
        let straight = |shift: u32| ((px >> shift & 255) * 255 + a / 2).div_euclid(a);
        let ink = Color::rgb(
            straight(16).min(255) as u8,
            straight(8).min(255) as u8,
            straight(0).min(255) as u8,
        );
        c.blend(x, y, ink, a as u8);
    }
}

/// The nodes in the order they are drawn, without the choices of pickers.
pub(crate) fn order(tree: &Tree) -> Vec<usize> {
    let mut out = Vec::new();
    let mut next: Vec<usize> = tree.roots.iter().rev().copied().collect();
    while let Some(i) = next.pop() {
        out.push(i);
        if tree.nodes[i].kind != Kind::Picker {
            next.extend(tree.nodes[i].children.iter().rev());
        }
    }
    out
}

/// The owner's pictures of files and folders (`docs/third-party.md`), 64x64 RGBA each,
/// side by side. Made by `assets/icons/files/build.py`.
const PICTURES: &[u8] = include_bytes!("../../../assets/icons/zelqa-files.rgba");
const PICTURE_SIDE: usize = 64;
/// Their names, in sheet order.
const PICTURE_NAMES: [&str; 13] = [
    "fil-mappe",
    "fil-tekst",
    "fil-bilde",
    "fil-musikk",
    "fil-video",
    "fil-zip",
    "fil-app",
    "fil-mappe-ned",
    "fil-mappe-apper",
    "fil-mappe-bilder",
    "fil-mappe-foto",
    "fil-kurv",
    "fil-kurv-full",
];
const PICTURES_ALL: usize = PICTURE_NAMES.len();
const _: () = assert!(PICTURES.len() == PICTURES_ALL * PICTURE_SIDE * PICTURE_SIDE * 4);

/// The browser's mark, one byte of cover a pixel. Made by `assets/icons/apps/build.py`.
const MARK_COVER: &[u8] = include_bytes!("../../../assets/icons/zelqa-browser-mark.a8");
const MARK_SIDE: usize = 192;
const _: () = assert!(MARK_COVER.len() == MARK_SIDE * MARK_SIDE);

/// Draws the browser's mark in `ink`, filling `r`.
fn mark(c: &mut Canvas<'_>, r: Rect, ink: Color) {
    let side = r.w.min(r.h).max(1) as usize;
    let (left, top) = (r.x + (r.w - side as i32) / 2, r.y + (r.h - side as i32) / 2);
    for y in 0..side {
        let rows = y * MARK_SIDE / side..((y + 1) * MARK_SIDE / side).max(y * MARK_SIDE / side + 1);
        for x in 0..side {
            // The mean of the pixels of the drawing under this one.
            let from = x * MARK_SIDE / side;
            let columns = from..((x + 1) * MARK_SIDE / side).max(from + 1);
            let (mut sum, mut n) = (0usize, 0usize);
            for sy in rows.clone() {
                for sx in columns.clone() {
                    sum += usize::from(MARK_COVER.get(sy * MARK_SIDE + sx).copied().unwrap_or(0));
                    n += 1;
                }
            }
            if sum > 0 {
                c.blend(left + x as i32, top + y as i32, ink, (sum / n) as u8);
            }
        }
    }
}

fn picture(name: &str) -> Option<usize> {
    PICTURE_NAMES.iter().position(|&n| n == name)
}

/// Small pictures of the wallpapers, 112x70 RGB each, in the order of the desktop's list.
const THUMBS: &[u8] = include_bytes!("../../../assets/wallpaper/zelqa-thumbs-112x70.rgb");
const _: () = assert!(THUMBS.len() == WALLPAPERS * 112 * 70 * 3);

/// Draws wallpaper `number` small, with round corners.
fn thumbnail(c: &mut Canvas<'_>, number: usize, r: Rect, radius: i32) {
    for y in 0..r.h {
        for x in 0..r.w {
            let cover = round_cover(r.w, r.h, radius, x, y);
            if cover == 0 {
                continue;
            }
            let (sx, sy) = (
                x as usize * 112 / r.w as usize,
                y as usize * 70 / r.h as usize,
            );
            let at = ((number * 70 + sy) * 112 + sx) * 3;
            if let Some(&[red, green, blue]) = THUMBS.get(at..at + 3) {
                c.blend(r.x + x, r.y + y, Color::rgb(red, green, blue), cover);
            }
        }
    }
}

/// The two pointers: the sheet the desktop takes its own from (the twelfth picture on
/// it), and the owner's arrow.
const ARROW_PLAIN: &[u8] = include_bytes!("../../../assets/icons/zelqa-desktop-icons.rgba");
const ARROW_OWN: &[u8] = include_bytes!("../../../assets/pointers/zelqa-arrow-64.rgba");

/// The mouse, as a sign in lines.
const MOUSE: &[&[(i32, i32)]] = &[
    &[(5, 5), (6, 3), (10, 3), (11, 5), (11, 11), (9, 13)],
    &[(9, 13), (7, 13), (5, 11), (5, 5)],
    &[(8, 3), (8, 7)],
];

/// Draws the sign called `name` in `r`, in lines on a grid of sixteen. A name that is
/// not known is a file.
/// The colour of the tile behind a page's sign: muted, so that white reads on each.
fn tile(name: &str) -> u32 {
    match name {
        "wifi" | "bluetooth" | "skjerm" => 0x002f_6fb0,
        "innstillinger" | "klokke" | "info" => 0x005d_6675,
        "bilde" | "mappe" => 0x002a_8577,
        "lyd" | "bjelle" => 0x00b4_4a5c,
        "lås" | "tekst" => 0x006f_5ba7,
        _ => 0x00a8_6a1f,
    }
}

/// The colours a page's letter stands on.
const COLOURS: [u32; 6] = [
    0x002f_6fde,
    0x00d6_4545,
    0x001f_9d73,
    0x008a_55d7,
    0x00c9_771b,
    0x0017_90a8,
];

/// A coloured square with the first letter of a name: the same name, the same colour.
fn badge(c: &mut Canvas<'_>, name: &str, r: Rect, round: i32, size: u32) {
    let hash = name
        .bytes()
        .fold(1u32, |h, b| h.wrapping_mul(37).wrapping_add(u32::from(b)));
    let colour = COLOURS[(hash >> 3) as usize % COLOURS.len()];
    c.fill_round_rect(r, round, hex(colour), 255);
    let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
    let style = Style {
        size,
        weight: ts::WEIGHT_BOLD,
        tracking: ts::TRACKING_BODY,
    };
    let x = r.x + (r.w - width_of(&letter, &style)) / 2;
    write(
        c,
        &letter,
        (x, baseline(r, &style)),
        &style,
        hex(0x00ff_ffff),
    );
}

fn icon(c: &mut Canvas<'_>, name: &str, r: Rect, ink: Color) {
    let side = r.w.min(r.h);
    let at = |&(x, y): &(i32, i32)| (r.x * FP + x * side * FP / 16, r.y * FP + y * side * FP / 16);
    let strokes: &[&[(i32, i32)]] = match name {
        "mappe" => &[&[(2, 4), (6, 4), (8, 6), (14, 6), (14, 13), (2, 13), (2, 4)]],
        "bilde" => &[
            &[(2, 3), (14, 3), (14, 13), (2, 13), (2, 3)],
            &[(3, 12), (7, 8), (9, 10), (11, 7), (13, 10)],
        ],
        "tekst" => &[
            &[(3, 2), (13, 2), (13, 14), (3, 14), (3, 2)],
            &[(6, 6), (10, 6)],
            &[(6, 9), (10, 9)],
        ],
        "tilbake" => &[&[(10, 3), (5, 8), (10, 13)]],
        "frem" => &[&[(6, 3), (11, 8), (6, 13)]],
        "oppdater" => &[
            &[
                (13, 5),
                (11, 3),
                (8, 2),
                (5, 3),
                (3, 5),
                (2, 8),
                (3, 11),
                (5, 13),
                (8, 14),
            ],
            &[(8, 14), (11, 13), (13, 11)],
            &[(13, 2), (13, 5), (10, 5)],
        ],
        "stjerne" | "stjerne-full" => &[&[
            (8, 1),
            (10, 6),
            (15, 6),
            (11, 9),
            (13, 14),
            (8, 11),
            (3, 14),
            (5, 9),
            (1, 6),
            (6, 6),
            (8, 1),
        ]],
        "hjem" => &[
            &[(2, 8), (8, 2), (14, 8)],
            &[(4, 7), (4, 14), (12, 14), (12, 7)],
        ],
        "pluss" => &[&[(8, 2), (8, 14)], &[(2, 8), (14, 8)]],
        "lukk" => &[&[(3, 3), (13, 13)], &[(13, 3), (3, 13)]],
        "stopp" => &[&[(3, 3), (13, 13)], &[(13, 3), (3, 13)]],
        "terminal" => &[
            &[(2, 3), (14, 3), (14, 13), (2, 13), (2, 3)],
            &[(4, 6), (6, 8), (4, 10)],
            &[(8, 11), (11, 11)],
        ],
        "innstillinger" => &[
            &[(2, 5), (14, 5)],
            &[(6, 3), (6, 7)],
            &[(2, 11), (14, 11)],
            &[(10, 9), (10, 13)],
        ],
        "klokke" => &[
            &[(5, 2), (11, 2), (14, 5), (14, 11), (11, 14), (5, 14)],
            &[(5, 14), (2, 11), (2, 5), (5, 2)],
            &[(8, 5), (8, 8), (11, 10)],
        ],
        "valgt" => &[&[(3, 8), (6, 11), (13, 4)]],
        "lås" => &[
            &[(3, 7), (13, 7), (13, 14), (3, 14), (3, 7)],
            &[(5, 7), (5, 4), (7, 2), (9, 2), (11, 4), (11, 7)],
        ],
        "info" => &[
            &[(5, 2), (11, 2), (14, 5), (14, 11), (11, 14), (5, 14)],
            &[(5, 14), (2, 11), (2, 5), (5, 2)],
            &[(8, 7), (8, 11)],
            &[(8, 4), (8, 5)],
        ],
        "person" => &[
            &[(6, 2), (10, 2), (11, 4), (10, 7), (6, 7), (5, 4), (6, 2)],
            &[(3, 14), (3, 11), (5, 9), (11, 9), (13, 11), (13, 14)],
        ],
        "ned" => &[
            &[(8, 2), (8, 10)],
            &[(4, 7), (8, 11), (12, 7)],
            &[(3, 14), (13, 14)],
        ],
        "apper" => &[
            &[(2, 2), (7, 2), (7, 7), (2, 7), (2, 2)],
            &[(9, 2), (14, 2), (14, 7), (9, 7), (9, 2)],
            &[(2, 9), (7, 9), (7, 14), (2, 14), (2, 9)],
            &[(9, 9), (14, 9), (14, 14), (9, 14), (9, 9)],
        ],
        "kurv" => &[
            &[(3, 4), (13, 4)],
            &[(6, 4), (6, 2), (10, 2), (10, 4)],
            &[(4, 4), (5, 14), (11, 14), (12, 4)],
            &[(7, 7), (7, 11)],
            &[(9, 7), (9, 11)],
        ],
        "mus" => MOUSE,
        "skjerm" => &[
            &[(2, 3), (14, 3), (14, 11), (2, 11), (2, 3)],
            &[(8, 11), (8, 14)],
            &[(5, 14), (11, 14)],
        ],
        "wifi" => &[
            &[(2, 6), (5, 4), (8, 3), (11, 4), (14, 6)],
            &[(4, 9), (6, 7), (8, 6), (10, 7), (12, 9)],
            &[(7, 12), (8, 11), (9, 12), (8, 13), (7, 12)],
        ],
        "bluetooth" => &[&[(4, 5), (12, 11), (8, 14), (8, 2), (12, 5), (4, 11)]],
        "lyd" => &[
            &[(2, 6), (5, 6), (8, 3), (8, 13), (5, 10), (2, 10), (2, 6)],
            &[(11, 6), (12, 8), (11, 10)],
            &[(12, 4), (14, 8), (12, 12)],
        ],
        "språk" => &[
            &[(5, 2), (11, 2), (14, 5), (14, 11), (11, 14), (5, 14)],
            &[(5, 14), (2, 11), (2, 5), (5, 2)],
            &[(2, 8), (14, 8)],
            &[(8, 2), (6, 5), (6, 11), (8, 14), (10, 11), (10, 5), (8, 2)],
        ],
        "bjelle" => &[
            &[(3, 12), (13, 12)],
            &[(4, 12), (4, 7), (6, 4), (8, 3), (10, 4), (12, 7), (12, 12)],
            &[(7, 14), (9, 14)],
        ],
        "varsel" => &[
            &[(8, 2), (15, 14), (1, 14), (8, 2)],
            &[(8, 6), (8, 9)],
            &[(8, 11), (8, 12)],
        ],
        "søk" => &[
            &[(4, 3), (9, 3), (11, 5), (11, 9), (9, 11), (4, 11)],
            &[(4, 11), (2, 9), (2, 5), (4, 3)],
            &[(10, 10), (14, 14)],
        ],
        _ => &[
            &[(3, 2), (10, 2), (13, 5), (13, 14), (3, 14), (3, 2)],
            &[(10, 2), (10, 5), (13, 5)],
        ],
    };
    let wide = side * FP / 11;
    for line in strokes {
        let mut points = [(0, 0); 16];
        let n = line.len().min(points.len());
        for (to, from) in points.iter_mut().zip(*line) {
            *to = at(from);
        }
        if name == "stjerne-full" {
            c.fill_polygon(&points[..n], ink, 255);
        }
        c.stroke(&points[..n], wide, ink, 230);
    }
}
