// SPDX-License-Identifier: Apache-2.0
//! Where every node goes. Sizes are in screen pixels, `k` of them to each step.

use crate::canvas;
use crate::tree::{Kind, Look, Node, Tree, event, prop};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_design::{Color, type_scale as ts};
use zelqa_gfx::{Canvas, FP, Family, FontStack, Rect, Style, TextFace, Typeface};

/// The contract's steps for gaps and padding: none, xs, s, m, l, xl.
const STEPS: [i32; 6] = [0, 4, 8, 14, 22, 32];
pub(crate) const CONTROL_H: i32 = 34;
pub(crate) const SWITCH: (i32, i32) = (44, 24);
pub(crate) const BOX: i32 = 20;
/// The width a field has where nothing stretches it.
const FIELD_W: i32 = 240;
/// A scrolling area is never lower than this, however little room there is.
const SCROLL_MIN: i32 = 80;
/// The height of a line of a list.
pub(crate) const LINE_H: i32 = 28;
/// The tallest a key of a grid is.
pub(crate) const KEY_H: i32 = 72;
/// The size of a wallpaper to choose, when nothing else says.
const THUMB: (i32, i32) = (112, 70);

/// The wallpaper a button stands for: its text is `bakgrunn:` and the number.
pub(crate) fn picked(text: &str) -> Option<usize> {
    let number = text.strip_prefix("bakgrunn:")?.parse().ok()?;
    (number < WALLPAPERS).then_some(number)
}

/// The size of a user's picture to choose.
const FACE: (i32, i32) = (96, 96);

/// The user's picture a button or a sign stands for: `bruker:` and the number.
pub(crate) fn face(text: &str) -> Option<usize> {
    let number = text.strip_prefix("bruker:")?.parse().ok()?;
    (number < FACES).then_some(number)
}

/// How many such pictures there are.
const FACES: usize = zelqa_look::FACES;

/// The theme a button stands for: `tema:` and 1 for the dark one, 0 for the light.
pub(crate) fn theme(text: &str) -> Option<bool> {
    match text {
        "tema:0" => Some(false),
        "tema:1" => Some(true),
        _ => None,
    }
}

/// The size of a field that cannot be written in yet: its text is `felt:` and what it
/// would hold.
const BOX_FIELD: (i32, i32) = (360, 36);

/// The side of a round key that plays a sound.
const PLAY_KEY: i32 = 34;

/// Whether a button is one that plays a sound: its text is `spill:` and which.
pub(crate) fn plays(text: &str) -> bool {
    text.starts_with("spill:")
}

/// The side of a button that shows a pointer.
const ARROW_KEY: i32 = 60;

/// The pointer a button stands for, and how high it is drawn: `peker:` and which one, or
/// `pekerstr:`, which one and the size.
pub(crate) fn arrow(text: &str) -> Option<(usize, i32)> {
    let (which, size) = match text.strip_prefix("pekerstr:") {
        Some(rest) => {
            let (which, size) = rest.split_once(':')?;
            (which, *[20, 30, 40].get(size.parse::<usize>().ok()?)?)
        }
        None => (text.strip_prefix("peker:")?, 36),
    };
    let which = which.parse().ok()?;
    (which < 2).then_some((which, size))
}

/// How many pictures the sheet of wallpapers holds.
pub(crate) const WALLPAPERS: usize = 12;

/// The side of an icon.
pub(crate) const ICON: i32 = 20;

/// The browser's own shapes, told by how a label or a sign begins: a round key with a
/// sign (`tegn:`), a shortcut with its letter over its name (`side:`), a line of a list
/// of pages, title and place with a tab between (`rad:`), and the mark of the browser.
pub(crate) const SIGN_KEY: i32 = 36;
/// A tab of a browser (`fane:`): how wide it is at most and at least, how high, and how
/// wide the cross beside it (`lukkfane:`) is, which stands on the same tab.
pub(crate) const TAB: (i32, i32, i32) = (200, 34, 34);
pub(crate) const TAB_CROSS: i32 = 26;
pub(crate) const SHORTCUT: (i32, i32) = (116, 100);
pub(crate) const PAGE_ROW: i32 = 46;
pub(crate) const MARK: i32 = 72;
/// A page's sign on a large tile, at the top of the page (`stor:`).
pub(crate) const BIG_TILE: i32 = 56;

pub(crate) fn step(n: i32, k: i32) -> i32 {
    STEPS[n.clamp(0, STEPS.len() as i32 - 1) as usize] * k
}

pub(crate) fn style_of(look: Look, k: i32) -> (Style, i32) {
    let (size, weight) = match look {
        Look::Strong => (ts::TITLE, ts::WEIGHT_BOLD),
        Look::Large => (ts::DISPLAY + 12, ts::WEIGHT_BOLD),
        _ => (ts::BODY, ts::WEIGHT_REGULAR),
    };
    let line = (size * k as u32 * ts::LINE_HEIGHT).div_ceil(1000);
    let style = Style {
        size: size * k as u32,
        weight,
        tracking: match look {
            Look::Large => ts::TRACKING_DISPLAY,
            _ => ts::TRACKING_BODY,
        },
    };
    (style, line as i32)
}

/// The style `text` is drawn in: a large one is made smaller when the line would
/// otherwise break, so that an answer keeps its place. The height of the line stays.
pub(crate) fn fitted(text: &str, look: Look, room: i32, k: i32) -> (Style, i32) {
    let (mut style, line) = style_of(look, k);
    if look == Look::Large {
        while style.size > ts::BODY * k as u32 && width_of(text, &style) > room {
            style.size -= 1;
        }
    }
    (style, line)
}

pub(crate) fn label_style(k: i32) -> Style {
    Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_BOLD,
        tracking: ts::TRACKING_BODY,
    }
}

/// The letters of an app's window.
pub(crate) fn fonts() -> FontStack<'static> {
    TextFace::new(Family::Ui, false).stack()
}

pub(crate) fn width_of(text: &str, style: &Style) -> i32 {
    (fonts().measure(text, style) / FP).max(0)
}

/// Draws one line with its left end at `x`.
pub(crate) fn write(c: &mut Canvas<'_>, text: &str, at: (i32, i32), style: &Style, ink: Color) {
    c.text_with(&fonts(), text, at.0 * FP, at.1 * FP, style, ink);
}

/// `text` in lines no wider than `room`, broken at spaces where there are any.
pub(crate) fn lines(text: &str, style: &Style, room: i32) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            let mut longer = line.clone();
            longer.push_str(word);
            if width_of(longer.trim_end(), style) <= room {
                line = longer;
                continue;
            }
            if !line.is_empty() {
                out.push(core::mem::take(&mut line));
            }
            // A word that is wider than the line is broken where it must be.
            for ch in word.chars() {
                line.push(ch);
                if line.chars().count() > 1 && width_of(&line, style) > room {
                    line.pop();
                    out.push(core::mem::take(&mut line));
                    line.push(ch);
                }
            }
        }
        out.push(line);
    }
    out
}

/// The places of the nodes of one tree, by their index in it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Layout {
    pub rects: Vec<Rect>,
    /// What each node is cut off by: the scrolling area it is in.
    pub clips: Vec<Rect>,
    /// How far each scrolling area can go, by index.
    pub reach: Vec<(usize, i32)>,
    /// Which nodes are the line of a list, drawn across it from the left, and where
    /// their rows begin.
    pub lines: Vec<Option<i32>>,
}

pub(crate) struct Arrange<'a> {
    pub tree: &'a Tree,
    pub k: i32,
    /// How far each scrolling area has gone, by id.
    pub scrolled: &'a [(i32, i32)],
    pub out: Layout,
}

const NOWHERE: Rect = Rect {
    x: 0,
    y: 0,
    w: 0,
    h: 0,
};

impl<'a> Arrange<'a> {
    pub fn new(tree: &'a Tree, k: i32, scrolled: &'a [(i32, i32)]) -> Self {
        let n = tree.nodes.len();
        Self {
            tree,
            k,
            scrolled,
            out: Layout {
                rects: vec![NOWHERE; n],
                clips: vec![NOWHERE; n],
                lines: vec![None; n],
                reach: Vec::new(),
            },
        }
    }

    fn node(&self, i: usize) -> &'a Node {
        &self.tree.nodes[i]
    }

    /// Whether the node takes all the width there is.
    fn fills(&self, i: usize) -> bool {
        let n = self.node(i);
        match n.kind {
            Kind::Grid | Kind::Scroll | Kind::Progress | Kind::Slider | Kind::TextArea => true,
            Kind::Web => true,
            Kind::Button => n.text.starts_with("rad:"),
            // A field with a largest width of its own takes what a row has left.
            Kind::Field => n.has(prop::MAX_WIDTH),
            // A canvas that wants to know its size gets all there is.
            Kind::Canvas => n.callback(event::SIZE).is_some(),
            // A picture gets all there is, unless the app has said how wide it may be.
            // One that cannot be shown keeps the same place, so that what is under it
            // does not jump.
            Kind::Image => n.number(prop::MAX_WIDTH, 0) == 0,
            Kind::Column | Kind::Row | Kind::Layers => {
                n.has(prop::SPREAD)
                    || n.number(prop::ALIGN, 0) == 3
                    || n.children.iter().any(|&c| self.fills(c))
            }
            _ => false,
        }
    }

    fn gap(&self, n: &Node) -> i32 {
        step(n.number(prop::GAP, 0), self.k)
    }

    /// A grid of small pictures has as many columns as there is room for across; every
    /// other grid has the number the app asked for.
    fn columns(&self, n: &Node, room: i32) -> usize {
        let asked = n.number(prop::COLUMNS, 2).clamp(1, 12);
        let small = |&c: &usize| {
            let child = self.node(c);
            child.kind == Kind::Image && child.has(prop::MAX_WIDTH)
        };
        let Some(&first) = n.children.first().filter(|_| n.children.iter().all(small)) else {
            return asked as usize;
        };
        let wide = self
            .node(first)
            .number(prop::MAX_WIDTH, 0)
            .saturating_mul(self.k);
        let gap = self.gap(n);
        let fit = (room + gap) / (wide.max(1) + gap).max(1);
        fit.clamp(1, 24) as usize
    }

    /// The size the node wants when it can be `room` wide.
    pub fn measure(&self, i: usize, room: i32) -> (i32, i32) {
        let (n, k) = (self.node(i), self.k);
        let room = match n.number(prop::MAX_WIDTH, 0) {
            0 => room,
            most => room.min(most.saturating_mul(k)),
        }
        .max(0);
        let pad = step(n.number(prop::PADDING, 0), k);
        let inner = (room - 2 * pad).max(0);
        let (w, h) = match n.kind {
            Kind::Column | Kind::Scroll => {
                let sizes = n.children.iter().map(|&c| self.measure(c, inner));
                let (w, h) = sizes.fold((0, 0), |a, b| (a.0.max(b.0), a.1 + b.1));
                let gaps = self.gap(n) * (n.children.len() as i32 - 1).max(0);
                match n.kind {
                    Kind::Scroll => (inner, (h + gaps).min(SCROLL_MIN * k)),
                    _ => (w, h + gaps),
                }
            }
            Kind::Row => {
                let rows = self.rows(n, inner);
                let w = rows.iter().map(|r| r.width).max().unwrap_or(0);
                let h: i32 = rows.iter().map(|r| r.height).sum();
                (w, h + self.gap(n) * (rows.len() as i32 - 1).max(0))
            }
            Kind::Layers => {
                let sizes = n.children.iter().map(|&c| self.measure(c, inner));
                sizes.fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)))
            }
            Kind::Grid => {
                let heights = self.grid_heights(n, inner);
                let gaps = self.gap(n) * (heights.len() as i32 - 1).max(0);
                (inner, heights.iter().sum::<i32>() + gaps)
            }
            Kind::Text => {
                let (style, line) = fitted(&n.text, n.look(), inner, k);
                if self.is_column_cell(i) {
                    let wide = n.number(prop::MAX_WIDTH, 0).saturating_mul(k);
                    (wide.min(inner), line)
                } else {
                    let lines = lines(&n.text, &style, inner);
                    let w = lines.iter().map(|l| width_of(l.trim_end(), &style)).max();
                    (w.unwrap_or(0), line * lines.len() as i32)
                }
            }
            // A button without a name is only there for its key.
            Kind::Button if n.text.is_empty() => (0, 0),
            Kind::Button if n.text.starts_with("tegn:") => (SIGN_KEY * k, SIGN_KEY * k),
            Kind::Button if n.text.starts_with("fane:") => (TAB.0 * k, TAB.2 * k),
            Kind::Button if n.text.starts_with("lukkfane:") => (TAB_CROSS * k, TAB.2 * k),
            Kind::Button if n.text.starts_with("side:") => (SHORTCUT.0 * k, SHORTCUT.1 * k),
            Kind::Button if n.text.starts_with("rad:") => (inner, PAGE_ROW * k),
            Kind::Button if picked(&n.text).is_some() || theme(&n.text).is_some() => {
                (THUMB.0 * k, THUMB.1 * k)
            }
            Kind::Button if face(&n.text).is_some() => (FACE.0 * k, FACE.1 * k),
            Kind::Button if arrow(&n.text).is_some() => (ARROW_KEY * k, ARROW_KEY * k),
            Kind::Button if plays(&n.text) => (PLAY_KEY * k, PLAY_KEY * k),
            Kind::Button if n.text.starts_with("felt:") => {
                ((BOX_FIELD.0 * k).min(inner), BOX_FIELD.1 * k)
            }
            Kind::Button => (width_of(&n.text, &label_style(k)) + 32 * k, CONTROL_H * k),
            // The user's picture stands larger than a sign.
            Kind::Icon if face(&n.text).is_some() => (2 * ICON * k, 2 * ICON * k),
            Kind::Icon if n.text.starts_with("stor:") => (BIG_TILE * k, BIG_TILE * k),
            Kind::Icon if n.text == "merke:nett" || n.text == "merke:zelqa" => (MARK * k, MARK * k),
            Kind::Icon => (ICON * k, ICON * k),
            // One whose width the app has said takes that, as far as there is room.
            Kind::Field if n.has(prop::MAX_WIDTH) => (inner, CONTROL_H * k),
            Kind::Field => (FIELD_W * k, CONTROL_H * k),
            Kind::TextArea => (inner, SCROLL_MIN * k),
            Kind::Checkbox | Kind::Switch => {
                let (style, line) = style_of(Look::Normal, k);
                let (w, h) = match n.kind {
                    Kind::Switch => SWITCH,
                    _ => (BOX, BOX),
                };
                let words = match n.text.is_empty() {
                    true => 0,
                    false => 10 * k + width_of(&n.text, &style),
                };
                (w * k + words, line.max(h * k))
            }
            Kind::Web => (inner, SCROLL_MIN * k),
            Kind::Progress => (inner, 8 * k),
            Kind::Slider => (inner, 24 * k),
            Kind::Picker => {
                let (style, _) = style_of(Look::Normal, k);
                let words = n.children.iter().map(|&c| &self.node(c).text);
                let widest = words.map(|t| width_of(t, &style)).max().unwrap_or(0);
                (widest + 48 * k, CONTROL_H * k)
            }
            // With a height of its own it takes all the width, and only that height.
            Kind::Canvas if self.fills(i) && n.has(prop::MIN_HEIGHT) => (inner, 0),
            Kind::Canvas if self.fills(i) => (inner, SCROLL_MIN * k),
            Kind::Image if self.fills(i) => (inner, SCROLL_MIN * k),
            // At its own size, and smaller when it does not fit across.
            Kind::Image => match n.image.as_deref() {
                Some(picture) => {
                    let w = (picture.w * k).min(inner);
                    let h = i64::from(picture.h) * i64::from(w) / i64::from(picture.w.max(1));
                    (w, h.min(i64::from(i32::MAX / 2)) as i32)
                }
                // A small picture that cannot be keeps its square.
                None if n.has(prop::MAX_WIDTH) => {
                    let side = n.number(prop::MAX_WIDTH, 0).saturating_mul(k).min(inner);
                    (side, side)
                }
                None => (0, 0),
            },
            Kind::Canvas => {
                let (w, h) = canvas::size(&n.text);
                (w * k, h * k)
            }
        };
        let w = if self.fills(i) { inner } else { w.min(inner) };
        let least = n.number(prop::MIN_HEIGHT, 0).saturating_mul(k);
        (w + 2 * pad, (h + 2 * pad).max(least))
    }

    /// The children of a row, broken into more rows when there is no room for all.
    fn rows(&self, n: &Node, room: i32) -> Vec<Line> {
        let gap = self.gap(n);
        let mut rows: Vec<Line> = Vec::new();
        let tab = self.tab_width(n, room);
        for &child in &n.children {
            let fills = self.fills(child);
            // What fills a row says how little it can do with.
            let (w, h) = self.measure(child, if fills { 120 * self.k } else { room });
            let w = if self.is_tab(child) { tab } else { w };
            match rows.last_mut() {
                Some(row) if row.width + gap + w <= room => {
                    row.width += gap + w;
                    row.height = row.height.max(h);
                    row.items.push((child, w, fills));
                }
                // The name of a list line that is too long for the room left beside its
                // sign ends in dots, and stays on the line.
                Some(row)
                    if n.number(prop::SPREAD, 0) == 3
                        && self.is_line(child)
                        && room - row.width - gap >= 40 * self.k =>
                {
                    let w = room - row.width - gap;
                    row.width = room;
                    row.height = row.height.max(h);
                    row.items.push((child, w, fills));
                }
                Some(row) if n.number(prop::SPREAD, 0) == 3 => {
                    // Spread apart, as a list row is: a long button gives way, and ends
                    // in dots, rather than pushing the rest to a line of its own.
                    let over = row.width + gap + w - room;
                    // The name of a list line gives way further than other buttons.
                    let long = row.items.iter_mut().find(|i| {
                        let least = if self.is_line(i.0) { 40 } else { 96 };
                        self.node(i.0).kind == Kind::Button && i.1 - over >= least * self.k
                    });
                    match long {
                        Some(long) => {
                            long.1 -= over;
                            row.width = room;
                            row.height = row.height.max(h);
                            row.items.push((child, w, fills));
                        }
                        None => rows.push(Line {
                            items: vec![(child, w, fills)],
                            width: w,
                            height: h,
                        }),
                    }
                }
                _ => rows.push(Line {
                    items: vec![(child, w, fills)],
                    width: w,
                    height: h,
                }),
            }
        }
        // In a spread row, a quiet or chosen button that comes first is the line of a list,
        // and takes the room the rest leaves.
        if n.number(prop::SPREAD, 0) == 3 {
            for row in &mut rows {
                let Some(at) = self.line_of(row) else {
                    continue;
                };
                if !row.items.iter().any(|i| i.2) {
                    let others = row.width - row.items[at].1;
                    row.items[at].1 = room - others;
                    row.width = room;
                }
                // The lines of a list stand closer than other buttons.
                if self.is_line(row.items[at].0) {
                    row.height = LINE_H * self.k;
                }
            }
        }
        // With more room the ones that fill can be another height.
        for row in &mut rows {
            let eager = row.items.iter().filter(|i| i.2).count() as i32;
            if eager > 0 {
                let more = (room - row.width).max(0);
                let mut left = eager;
                let mut spare = more;
                // Those with a largest width take no more than that, and the others share
                // what they leave.
                let most = |child: usize| match self.node(child).number(prop::MAX_WIDTH, 0) {
                    0 => i32::MAX,
                    n => n.saturating_mul(self.k),
                };
                let mut shares: Vec<usize> =
                    (0..row.items.len()).filter(|&i| row.items[i].2).collect();
                shares.sort_by_key(|&i| most(row.items[i].0));
                for i in shares {
                    let item = &mut row.items[i];
                    let part = (spare / left).min((most(item.0) - item.1).max(0));
                    item.1 += part;
                    spare -= part;
                    left -= 1;
                }
                row.width = room.max(row.width);
                let heights = row.items.iter().map(|i| self.measure(i.0, i.1).1);
                row.height = heights.max().unwrap_or(0);
            }
        }
        rows
    }

    fn is_tab(&self, i: usize) -> bool {
        let n = self.node(i);
        n.kind == Kind::Button && n.text.starts_with("fane:")
    }

    /// How wide each tab of a row is: they share what the rest leaves.
    fn tab_width(&self, n: &Node, room: i32) -> i32 {
        let tabs = n.children.iter().filter(|&&c| self.is_tab(c)).count() as i32;
        let others = n.children.iter().filter(|&&c| !self.is_tab(c));
        let others: i32 = others.map(|&c| self.measure(c, room).0).sum();
        let gaps = self.gap(n) * (n.children.len() as i32 - 1).max(0);
        let each = (room - others - gaps) / tabs.max(1);
        each.clamp(TAB.1 * self.k, TAB.0 * self.k)
    }

    fn is_line(&self, i: usize) -> bool {
        let n = self.node(i);
        n.kind == Kind::Button && matches!(n.look(), Look::Muted | Look::Strong)
    }

    /// A text given a width in a row is a cell of a column: it takes that width,
    /// whatever it says, so that the columns stand under each other.
    fn is_column_cell(&self, i: usize) -> bool {
        let n = self.node(i);
        n.kind == Kind::Text && n.has(prop::MAX_WIDTH)
    }

    /// The item that takes the room of a list line: the first that is no sign and no
    /// cell, when it is the button of the line, or the heading over a column of names.
    fn line_of(&self, row: &Line) -> Option<usize> {
        let at = row
            .items
            .iter()
            .position(|i| self.node(i.0).kind != Kind::Icon && !self.is_column_cell(i.0))?;
        let heading = self.node(row.items[at].0).kind == Kind::Text
            && row.items[at + 1..].iter().any(|i| self.is_column_cell(i.0));
        (heading || self.is_line(row.items[at].0)).then_some(at)
    }

    fn cell_width(&self, n: &Node, room: i32) -> i32 {
        let columns = self.columns(n, room) as i32;
        ((room - self.gap(n) * (columns - 1)) / columns).max(0)
    }

    fn grid_heights(&self, n: &Node, room: i32) -> Vec<i32> {
        let w = self.cell_width(n, room);
        n.children
            .chunks(self.columns(n, room))
            .map(|row| {
                // A key in a grid is as high as it is wide, up to a thumb's width.
                let heights = row.iter().map(|&c| match self.node(c).kind {
                    // A wallpaper keeps its shape.
                    Kind::Button if picked(&self.node(c).text).is_some() => w * 5 / 8,
                    Kind::Button if face(&self.node(c).text).is_some() => w.min(FACE.1 * self.k),
                    Kind::Button => w.min(KEY_H * self.k),
                    _ => self.measure(c, w).1,
                });
                heights.max().unwrap_or(0)
            })
            .collect()
    }

    /// Whether the node takes the height that is left over.
    fn grows(&self, i: usize) -> bool {
        let n = self.node(i);
        match n.kind {
            Kind::Scroll | Kind::TextArea | Kind::Web => true,
            Kind::Canvas => self.fills(i) && !n.has(prop::MIN_HEIGHT),
            Kind::Image => self.fills(i),
            Kind::Column | Kind::Layers => n.children.iter().any(|&c| self.grows(c)),
            Kind::Row => n.children.iter().any(|&c| self.grows(c)),
            _ => false,
        }
    }

    /// Puts node `i` in `r`, and its children inside it.
    pub fn place(&mut self, i: usize, r: Rect, clip: Rect) {
        self.out.rects[i] = r;
        self.out.clips[i] = clip;
        let (n, k) = (self.node(i), self.k);
        let pad = step(n.number(prop::PADDING, 0), k);
        let inner = Rect::new(
            r.x + pad,
            r.y + pad,
            (r.w - 2 * pad).max(0),
            (r.h - 2 * pad).max(0),
        );
        let gap = self.gap(n);
        let align = n.number(prop::ALIGN, if n.kind == Kind::Row { 1 } else { 0 });
        match n.kind {
            Kind::Column => self.place_column(n, inner, clip),
            Kind::Web => {
                if let Some(page) = &n.page {
                    let high = page.laid(crate::paint::page_width(page, r, k)).height * k;
                    self.out.reach.push((i, (high - r.h).max(0)));
                }
            }
            Kind::Scroll => {
                let id = n.id;
                let sizes: Vec<i32> = n
                    .children
                    .iter()
                    .map(|&c| self.measure(c, inner.w).1)
                    .collect();
                let mut all = sizes.iter().sum::<i32>() + gap * (sizes.len() as i32 - 1).max(0);
                let mut wide = inner.w;
                // With a bar beside it, what scrolls is narrower, so that the bar covers
                // nothing.
                if all > inner.h {
                    wide = (inner.w - crate::paint::BAR_W * k).max(0);
                    let heights = n.children.iter().map(|&c| self.measure(c, wide).1);
                    all = heights.sum::<i32>() + gap * (sizes.len() as i32 - 1).max(0);
                }
                let reach = (all - inner.h).max(0);
                let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
                self.out.reach.push((i, reach));
                let tall = Rect::new(inner.x, inner.y - gone.clamp(0, reach), wide, all);
                // One column that asks to stand in the middle gets all the height there
                // is while it fits, and scrolls like any other when it does not.
                match n.children[..] {
                    [only] if reach == 0 && self.node(only).number(prop::SPREAD, 0) == 1 => {
                        self.place(only, inner, cross(clip, r));
                    }
                    _ => self.place_column(n, tall, cross(clip, r)),
                }
            }
            Kind::Row => {
                let mut y = inner.y;
                let rows = self.rows(n, inner.w);
                let single = rows.len() == 1;
                for row in rows {
                    // One row that holds something that grows is as high as there is room.
                    let grown = single && row.items.iter().any(|i| self.grows(i.0));
                    // A row with a least height has its content in the middle of it.
                    let tall = grown || (single && n.has(prop::MIN_HEIGHT));
                    let height = if tall { inner.h } else { row.height };
                    let spare = (inner.w - row.width).max(0);
                    let between = row.items.len() as i32 - 1;
                    let (mut x, mut extra) = (inner.x, 0);
                    match n.number(prop::SPREAD, 0) {
                        1 => x += spare / 2,
                        2 => x += spare,
                        3 if between > 0 => extra = spare / between,
                        _ => {}
                    }
                    let spread = n.number(prop::SPREAD, 0) == 3;
                    if spread
                        && let Some(at) = self.line_of(&row)
                        && self.is_line(row.items[at].0)
                    {
                        self.out.lines[row.items[at].0] = Some(inner.x);
                    }
                    for (child, w, _) in row.items {
                        let h = match align {
                            _ if spread && self.is_line(child) => LINE_H * k,
                            3 => height,
                            _ if grown && self.grows(child) => height,
                            _ => self.measure(child, w).1,
                        };
                        let down = match align {
                            1 => (height - h) / 2,
                            2 => height - h,
                            _ => 0,
                        };
                        self.place(child, Rect::new(x, y + down, w, h), clip);
                        x += w + gap + extra;
                    }
                    y += height + gap;
                }
            }
            Kind::Layers => {
                for &child in &n.children {
                    let (w, h) = self.measure(child, inner.w);
                    let h = if self.grows(child) { inner.h } else { h };
                    self.place(child, Rect::new(inner.x, inner.y, w, h), clip);
                }
            }
            Kind::Grid => {
                let w = self.cell_width(n, inner.w);
                let mut y = inner.y;
                let heights = self.grid_heights(n, inner.w);
                for (row, h) in n.children.chunks(self.columns(n, inner.w)).zip(heights) {
                    for (column, &child) in row.iter().enumerate() {
                        let mut x = inner.x + column as i32 * (w + gap);
                        let mut wide = w;
                        // Small pictures keep their own width, so that a square one stays
                        // square, and stand close together.
                        let n = self.node(child);
                        let most = n.number(prop::MAX_WIDTH, 0).saturating_mul(k);
                        if n.kind == Kind::Image && most > 0 && most < w {
                            x = inner.x + column as i32 * (most + gap);
                            wide = most;
                        }
                        self.place(child, Rect::new(x, y, wide, h), clip);
                    }
                    y += h + gap;
                }
            }
            // The choices of a picker have no place before it is open.
            _ => {}
        }
    }

    fn place_column(&mut self, n: &'a Node, r: Rect, clip: Rect) {
        let gap = self.gap(n);
        let align = n.number(prop::ALIGN, 0);
        let mut sizes: Vec<(i32, i32)> = Vec::new();
        for &child in &n.children {
            let (w, h) = self.measure(child, r.w);
            // A column that centres what it holds, straight in an area that scrolls,
            // centres it in the whole area.
            let c = self.node(child);
            let centred =
                n.kind == Kind::Scroll && c.kind == Kind::Column && c.number(prop::ALIGN, 0) == 1;
            sizes.push((if align == 3 || centred { r.w } else { w }, h));
        }
        let between = n.children.len() as i32 - 1;
        let used = sizes.iter().map(|s| s.1).sum::<i32>() + gap * between.max(0);
        let mut spare = r.h - used;
        let mut left = n.children.iter().filter(|&&c| self.grows(c)).count() as i32;
        if left > 0 {
            // Also less than they asked for, when there is not enough.
            for (size, &child) in sizes.iter_mut().zip(&n.children) {
                if self.grows(child) {
                    let part = spare / left;
                    let h = (size.1 + part).max(SCROLL_MIN * self.k / 2);
                    spare -= h - size.1;
                    size.1 = h;
                    left -= 1;
                }
            }
        }
        let spare = spare.max(0);
        let (mut y, mut extra) = (r.y, 0);
        match n.number(prop::SPREAD, 0) {
            1 => y += spare / 2,
            2 => y += spare,
            3 if between > 0 => extra = spare / between,
            _ => {}
        }
        for (&child, (w, h)) in n.children.iter().zip(sizes) {
            let x = match align {
                1 => r.x + (r.w - w) / 2,
                2 => r.x + r.w - w,
                _ => r.x,
            };
            self.place(child, Rect::new(x, y, w, h), clip);
            y += h + gap + extra;
        }
    }
}

struct Line {
    /// Child, width, and whether it takes what is left over.
    items: Vec<(usize, i32, bool)>,
    width: i32,
    height: i32,
}

/// What two rectangles have in common.
pub(crate) fn cross(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    Rect::new(x, y, (right - x).max(0), (bottom - y).max(0))
}

pub(crate) fn inside(r: Rect, x: i32, y: i32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}
