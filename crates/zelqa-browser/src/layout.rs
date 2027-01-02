// SPDX-License-Identifier: Apache-2.0
//! Block and inline layout for the ZELQA browser. Produces positioned paint
//! items and the interactive regions (links and form controls) from an HTML
//! document and a stylesheet. All arithmetic is integer and deterministic.

use crate::web::finish::{Done, Filter};
use crate::web::letters::Lettering;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use zelqa_design::{Color, Palette, type_scale as ts};
use zelqa_gfx::{FP, Style as FontStyle, TextFace, Typeface};

use crate::css::{Align, Display, Style, Stylesheet};
use crate::html::{Document, Element, Node};

/// Maximum number of paint items in one page.
pub const MAX_ITEMS: usize = 40_000;
/// Maximum number of links and controls in one page.
pub const MAX_INTERACTIVE: usize = 8192;
/// Maximum nesting depth of the layout walk.
pub const MAX_LAYOUT_DEPTH: usize = 208;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl PxRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        PxRect { x, y, w, h }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    Text,
    Checkbox,
    Button,
    Submit,
}

/// How round each corner of a box is, across and down: at the top the left and the right,
/// then at the bottom the right and the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Round {
    pub wide: [i32; 4],
    pub tall: [i32; 4],
}

impl Round {
    pub fn of(round: [i32; 4]) -> Self {
        Round {
            wide: round,
            tall: round,
        }
    }

    pub fn most(self) -> i32 {
        let all = self.wide.into_iter().zip(self.tall);
        all.map(|(w, t)| w.max(t)).max().unwrap_or(0)
    }

    /// How round they all are, when they are the same and parts of circles.
    pub fn even(self) -> Option<i32> {
        let one = self.wide[0];
        let same = self.wide.iter().chain(&self.tall).all(|r| *r == one);
        same.then_some(one)
    }

    pub fn each(self, change: impl Fn(i32) -> i32) -> Self {
        let own = |r: i32| if r > 0 { change(r).max(0) } else { 0 };
        Round {
            wide: self.wide.map(own),
            tall: self.tall.map(own),
        }
    }

    /// Of what is inside lines as wide as `border`.
    pub fn within(self, [top, right, low, left]: [i32; 4]) -> Self {
        let less = |all: [i32; 4], by: [i32; 4]| {
            let mut out = [0; 4];
            for (n, out) in out.iter_mut().enumerate() {
                *out = (all[n] - by[n]).max(0);
            }
            out
        };
        Round {
            wide: less(self.wide, [left, right, right, left]),
            tall: less(self.tall, [top, top, low, low]),
        }
    }
}

/// How a line round a box is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stroke {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
    /// As if what is in it were pressed in or stood out: two sides are darker.
    Inset,
    Outset,
    /// The same twice, for half of the line each and the other way round.
    Groove,
    Ridge,
}

/// What a box cuts off all that is in it by: its sides, and the round corners it, or one
/// around it, has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    pub rect: PxRect,
    pub round: Option<(PxRect, Round)>,
}

/// Which way a blend goes, from the corner of its box, in 1/256 CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Run {
    Along {
        from: (i32, i32),
        to: (i32, i32),
    },
    Out {
        at: (i32, i32),
        reach: (i32, i32),
    },
    /// Round a point, from so many 65,536ths of a turn past straight up.
    Round {
        at: (i32, i32),
        from: i32,
    },
}

/// A colour in a blend, and where it is: 65,536 is the end of its run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stop {
    pub at: i32,
    pub ink: Color,
    pub covers: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paint {
    Panel {
        rect: PxRect,
        color: Option<Color>,
        border: i32,
        border_color: Option<Color>,
    },
    Text {
        x: i32,
        baseline: i32,
        text: String,
        px: u32,
        bold: bool,
        face: TextFace,
        /// Letters the page brought along, before those of `face`.
        own: Option<Lettering>,
        color: Color,
        underline: bool,
        width: i32,
        /// More room between the letters, in thousandths of their size.
        tracking: i32,
        /// The size to the 256th of a pixel, where it is not a whole one, or 0.
        fine: u32,
    },
    Bullet {
        x: i32,
        y: i32,
        color: Color,
    },
    /// The shadow of a box, drawn only outside it.
    Shade {
        /// The shadow where it is, before its edge is made soft.
        rect: PxRect,
        round: Round,
        blur: i32,
        ink: (Color, u8),
        /// The box it is of, and how round that is.
        of: (PxRect, Round),
        /// Drawn in the box, where the shadow is not.
        inside: bool,
    },
    /// The soft shadow of words.
    Haze {
        x: i32,
        baseline: i32,
        text: String,
        px: u32,
        bold: bool,
        face: TextFace,
        own: Option<Lettering>,
        ink: (Color, u8),
        width: i32,
        tracking: i32,
        fine: u32,
        blur: i32,
    },
    /// A box of a page from the web: round corners, colours that may be seen through and
    /// go over into each other, and a line of its own on each side.
    Box {
        rect: PxRect,
        round: Round,
        /// The colour, and how much it covers.
        fill: (Color, u8),
        border: [i32; 4],
        lines: [(Color, u8); 4],
        strokes: [Stroke; 4],
    },
    /// Colours that go over into each other, in a box of a page from the web.
    /// What has been painted so far in this box is changed.
    Behind {
        rect: PxRect,
        round: Round,
        filters: Rc<[Filter]>,
    },
    Blend {
        rect: PxRect,
        round: Round,
        run: Run,
        stops: Vec<Stop>,
        /// After the last colour it begins again.
        repeats: bool,
        /// How large each piece is, from the corner of `rect`, over and over.
        piece: (i32, i32),
        /// Where the first of them begins, from that corner.
        begins: (i32, i32),
    },
    /// What of the paints after this one is turned, or made larger or smaller, as one.
    Turn(Turn),
    /// What of the paints after this one is in a box that is scrolled by itself.
    Area(View),
    /// From here on nothing is painted outside this, or anywhere again.
    Cut(Option<Cut>),
    /// One of the layout's `pictures`, stretched to this.
    Picture {
        rect: PxRect,
        which: usize,
        /// How much of it is seen, of 255.
        seen: u8,
    },
    /// One of the layout's `frames`.
    Frame {
        rect: PxRect,
        which: usize,
    },
    /// The same over and over, to fill this.
    Tiles {
        rect: PxRect,
        which: usize,
        /// How large each is, and how far it is from one to the next.
        size: (i32, i32),
        step: (i32, i32),
        /// Where the first of them begins, from the corner of `rect`: at it or before it.
        begins: (i32, i32),
        seen: u8,
        /// Only its form counts, and it is all of this colour.
        tint: Option<Color>,
    },
    Image {
        rect: PxRect,
        src: String,
    },
    Input {
        rect: PxRect,
        kind: InputKind,
        id: String,
        text: String,
        checked: bool,
        focused: bool,
        /// The byte of `text` the caret is before.
        caret: usize,
        /// See [`FormState::hold_slide`].
        slide: i32,
        /// The page's own colours for a button: behind and in front.
        colors: Option<(Color, Color)>,
    },
}

/// A box that is scrolled by itself: what is in it is only seen there, as far moved up and
/// to the left as it has `gone`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct View {
    pub rect: PxRect,
    pub gone: (i32, i32),
    /// How far it can go.
    pub most: (i32, i32),
    /// Whether there are bars that show how far it has gone, across and down.
    pub bars: [bool; 2],
    /// How many paints are in it.
    pub many: usize,
}

/// How wide the bar of such a box is, and the air round it.
const BAR: i32 = 6;
const BAR_AIR: i32 = 2;

impl View {
    /// How long its bar across (0) or down (1) may go, how long it is, and where it begins.
    fn along(&self, way: usize) -> (i32, i32, i32) {
        let (long, gone, most) = match way {
            0 => (self.rect.w, self.gone.0, self.most.0),
            _ => (self.rect.h, self.gone.1, self.most.1),
        };
        let room = (long - 2 * BAR_AIR).max(0);
        let own = i64::from(long) * i64::from(room) / i64::from(long + most).max(1);
        let own = (own as i32).clamp(24.min(room), room);
        let at = i64::from(room - own) * i64::from(gone) / i64::from(most.max(1));
        (room, own, BAR_AIR + at as i32)
    }

    /// The bar that shows how far it is scrolled, across (0) or down (1), over what is in it.
    pub fn bar(&self, way: usize) -> Option<PxRect> {
        let r = self.rect;
        let (_, own, at) = self.along(way);
        self.bars[way].then(|| match way {
            0 => PxRect::new(r.x + at, r.y + r.h - BAR_AIR - BAR, own, BAR),
            _ => PxRect::new(r.x + r.w - BAR_AIR - BAR, r.y + at, BAR, own),
        })
    }
}

/// How something is turned and made larger: a point `p` from `origin` goes to `by` times
/// that, and as far as `moved` on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// `[a b c d]` in 65,536ths: x goes to ax + cy, and y to bx + dy.
    pub by: [i32; 4],
    pub origin: (i32, i32),
    /// In 256ths of a pixel.
    pub moved: (i32, i32),
    /// Where what is turned stands before that, and how many paints it is.
    pub rect: PxRect,
    pub many: usize,
    /// What is done to it before it is turned, and the corner its shape is counted from.
    pub finish: Option<Rc<Done>>,
    pub corner: (i32, i32),
}

impl Turn {
    fn matrix(&self) -> [f32; 4] {
        self.by.map(|v| v as f32 / 65_536.0)
    }

    /// Where a point goes.
    pub fn to(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let [a, b, c, d] = self.matrix();
        let (ox, oy) = (self.origin.0 as f32, self.origin.1 as f32);
        let (x, y) = (x - ox, y - oy);
        let moved = (self.moved.0 as f32 / 256.0, self.moved.1 as f32 / 256.0);
        (a * x + c * y + ox + moved.0, b * x + d * y + oy + moved.1)
    }

    /// Where the point is that goes here; `None` when all is one line.
    pub fn back(&self, (x, y): (f32, f32)) -> Option<(f32, f32)> {
        let [a, b, c, d] = self.matrix();
        let whole = a * d - b * c;
        if (-1e-6..1e-6).contains(&whole) {
            return None;
        }
        let (ox, oy) = (self.origin.0 as f32, self.origin.1 as f32);
        let x = x - ox - self.moved.0 as f32 / 256.0;
        let y = y - oy - self.moved.1 as f32 / 256.0;
        Some(((d * x - c * y) / whole + ox, (a * y - b * x) / whole + oy))
    }

    /// The box round where the corners of `r` go, by `way`.
    pub fn around(r: PxRect, mut way: impl FnMut((f32, f32)) -> Option<(f32, f32)>) -> PxRect {
        let (left, top) = (r.x as f32, r.y as f32);
        let (right, low) = (left + r.w as f32, top + r.h as f32);
        let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for at in [(left, top), (right, top), (left, low), (right, low)] {
            let Some((x, y)) = way(at) else {
                return PxRect::default();
            };
            out = [out[0].min(x), out[1].min(y), out[2].max(x), out[3].max(y)];
        }
        // To whole pixels, a hair past one being on it.
        let down = |v: f32| (v + 0.01).clamp(-1e7, 1e7);
        let floor = |v: f32| v as i32 - i32::from((v as i32) as f32 > v);
        let (x, y) = (floor(down(out[0])), floor(down(out[1])));
        let (x1, y1) = (-floor(down(-out[2])), -floor(down(-out[3])));
        PxRect::new(x, y, x1 - x, y1 - y)
    }
}

impl Paint {
    /// About where it paints.
    pub fn bounds(&self) -> Option<PxRect> {
        let wider =
            |r: PxRect, by: i32| PxRect::new(r.x - by, r.y - by, r.w + 2 * by, r.h + 2 * by);
        let size = |px: u32| px as i32;
        Some(match self {
            Paint::Text {
                x,
                baseline,
                px,
                width,
                ..
            } => {
                let px = size(*px);
                PxRect::new(
                    x - px / 4,
                    baseline - px * 5 / 4,
                    width + px / 2,
                    px * 7 / 4,
                )
            }
            Paint::Haze {
                x,
                baseline,
                px,
                width,
                blur,
                ..
            } => {
                let px = size(*px);
                wider(
                    PxRect::new(*x, baseline - px, *width, px * 3 / 2),
                    blur + px / 4,
                )
            }
            Paint::Bullet { x, y, .. } => PxRect::new(x - 8, y - 8, 16, 16),
            Paint::Panel { rect, .. }
            | Paint::Box { rect, .. }
            | Paint::Blend { rect, .. }
            | Paint::Behind { rect, .. }
            | Paint::Frame { rect, .. }
            | Paint::Picture { rect, .. }
            | Paint::Tiles { rect, .. }
            | Paint::Image { rect, .. }
            | Paint::Input { rect, .. } => *rect,
            Paint::Shade { rect, blur, .. } => wider(*rect, *blur),
            Paint::Turn(turn) => Turn::around(turn.rect, |p| Some(turn.to(p))),
            Paint::Area(view) => view.rect,
            Paint::Cut(_) => return None,
        })
    }

    /// Moves it down on the page.
    fn lower(&mut self, by: i32) {
        match self {
            Paint::Text { baseline: y, .. }
            | Paint::Haze { baseline: y, .. }
            | Paint::Bullet { y, .. } => *y += by,
            Paint::Panel { rect, .. }
            | Paint::Box { rect, .. }
            | Paint::Blend { rect, .. }
            | Paint::Behind { rect, .. }
            | Paint::Frame { rect, .. }
            | Paint::Picture { rect, .. }
            | Paint::Tiles { rect, .. }
            | Paint::Image { rect, .. }
            | Paint::Input { rect, .. } => rect.y += by,
            Paint::Shade { rect, of, .. } => {
                rect.y += by;
                of.0.y += by;
            }
            Paint::Cut(Some(cut)) => {
                cut.rect.y += by;
                if let Some((rect, _)) = &mut cut.round {
                    rect.y += by;
                }
            }
            Paint::Turn(turn) => {
                turn.origin.1 += by;
                turn.corner.1 += by;
                turn.rect.y += by;
            }
            Paint::Area(view) => view.rect.y += by,
            Paint::Cut(None) => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Link { href: String },
    TextInput { id: String },
    Checkbox { id: String },
    Button { id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interactive {
    pub rect: PxRect,
    pub action: Action,
}

/// The longest text a field takes, in bytes.
const FIELD_MAX: usize = 1024;

/// Form values, checkbox states, DOM text overrides and keyboard focus that
/// layout and paint consult.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormState {
    values: Vec<(String, String)>,
    checked: Vec<(String, bool)>,
    texts: Vec<(String, String)>,
    pub focus: Option<String>,
    /// A field, and how many bytes of its text are after the caret. Every other field has
    /// the caret at the end.
    caret: Option<(String, usize)>,
    /// How far the text of that field was slid to the left when it was last clicked, in
    /// CSS pixels: it stays there as long as the caret can be seen.
    slide: i32,
}

impl FormState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn value(&self, id: &str) -> &str {
        self.values
            .iter()
            .rev()
            .find(|(key, _)| key == id)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    pub fn set_value(&mut self, id: &str, text: &str) {
        if let Some(slot) = self.values.iter_mut().find(|(key, _)| key == id) {
            slot.1 = text.to_string();
        } else if self.values.len() < 64 {
            self.values.push((id.to_string(), text.to_string()));
        }
    }

    /// The byte of the field's text that the caret is before.
    pub fn caret(&self, id: &str) -> usize {
        let text = self.value(id);
        let after = self.caret.iter().find(|(field, _)| field == id);
        let mut at = text
            .len()
            .saturating_sub(after.map_or(0, |(_, after)| *after));
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// Puts the caret before byte `at`; `false` when it was there already.
    pub fn put_caret(&mut self, id: &str, at: usize) -> bool {
        let moved = at != self.caret(id);
        if self.caret.as_ref().is_none_or(|(field, _)| field != id) {
            self.slide = 0;
        }
        self.caret = Some((id.to_string(), self.value(id).len() - at));
        moved
    }

    pub fn hold_slide(&mut self, slide: i32) {
        self.slide = slide;
    }

    /// See [`Self::hold_slide`].
    pub fn held_slide(&self, id: &str) -> i32 {
        let held = self.caret.as_ref().is_some_and(|(field, _)| field == id);
        if held { self.slide } else { 0 }
    }

    /// Moves the caret one letter; `false` at the end of the text.
    pub fn step(&mut self, id: &str, right: bool) -> bool {
        let (before, after) = self.value(id).split_at(self.caret(id));
        let to = if right {
            before.len() + after.chars().next().map_or(0, char::len_utf8)
        } else {
            before.len() - before.chars().next_back().map_or(0, char::len_utf8)
        };
        self.put_caret(id, to)
    }

    /// Moves the caret to the start or the end.
    pub fn jump(&mut self, id: &str, end: bool) -> bool {
        let to = if end { self.value(id).len() } else { 0 };
        self.put_caret(id, to)
    }

    /// Types `ch` where the caret is.
    pub fn push_value(&mut self, id: &str, ch: char) {
        if ch.is_control() {
            return;
        }
        let mut text = self.value(id).to_string();
        if text.len() + ch.len_utf8() > FIELD_MAX {
            return;
        }
        // The caret is counted from the end, so it stays after the new letter.
        text.insert(self.caret(id), ch);
        self.set_value(id, &text);
    }

    /// Takes away the letter before the caret.
    pub fn pop_value(&mut self, id: &str) {
        let mut text = self.value(id).to_string();
        if let Some(last) = text[..self.caret(id)].chars().next_back() {
            text.remove(self.caret(id) - last.len_utf8());
            self.set_value(id, &text);
        }
    }

    /// Takes away the letter after the caret; `false` when there is none.
    pub fn remove_after(&mut self, id: &str) -> bool {
        let at = self.caret(id);
        let mut text = self.value(id).to_string();
        if at == text.len() {
            return false;
        }
        text.remove(at);
        self.set_value(id, &text);
        self.put_caret(id, at);
        true
    }

    pub fn checked(&self, id: &str) -> bool {
        self.checked
            .iter()
            .rev()
            .find(|(key, _)| key == id)
            .is_some_and(|(_, v)| *v)
    }

    pub fn set_checked(&mut self, id: &str, on: bool) {
        if let Some(slot) = self.checked.iter_mut().find(|(key, _)| key == id) {
            slot.1 = on;
        } else if self.checked.len() < 64 {
            self.checked.push((id.to_string(), on));
        }
    }

    /// Text override for an element id (used by JavaScript `textContent`).
    pub fn text(&self, id: &str) -> Option<&str> {
        self.texts
            .iter()
            .rev()
            .find(|(key, _)| key == id)
            .map(|(_, v)| v.as_str())
    }

    /// All `textContent` overrides set by scripts, in insertion order.
    pub fn text_overrides(&self) -> &[(String, String)] {
        &self.texts
    }

    pub fn set_text(&mut self, id: &str, text: &str) {
        if let Some(slot) = self.texts.iter_mut().find(|(key, _)| key == id) {
            slot.1 = text.to_string();
        } else if self.texts.len() < 64 {
            self.texts.push((id.to_string(), text.to_string()));
        }
    }
}

/// Result of laying out a page: paint items and interactive regions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Layout {
    pub width: i32,
    pub height: i32,
    pub paints: Vec<Paint>,
    pub interactive: Vec<Interactive>,
    /// Where each element a `#` link can lead to begins: its name and height.
    pub anchors: Vec<(String, i32)>,
    pub pictures: Vec<alloc::rc::Rc<crate::web::pictures::Pix>>,
    /// The pages that stand in it.
    pub frames: Vec<Framed>,
    /// Pictures that are to be asked for when the page is moved near them: how far down.
    pub waiting: Vec<(i32, String)>,
    /// Where each box stands, by the number scripts know its element by.
    pub places: Vec<(u32, PxRect)>,
    /// What stays in sight as the page is moved, the last on top.
    pub stuck: Vec<Stuck>,
    /// What is scrolled by itself, those around before those in them.
    pub areas: Vec<Area>,
    /// How large all is that is in the boxes that cut off some of it, by their number.
    pub inside: Vec<(u32, (i32, i32))>,
    /// How large boxes that are turned are by themselves, by their number.
    pub sizes: Vec<(u32, (i32, i32))>,
    /// How large the columns and the rows of each grid came to be, in parts of a pixel.
    pub tracks: Vec<Tracks>,
}

/// The columns and the rows of one grid, by the number of its element.
pub type Tracks = (u32, alloc::rc::Rc<[Vec<i32>; 2]>);

/// A page that stands in another: the number of its element, where it is shown, and it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Framed {
    pub key: u32,
    pub place: PxRect,
    /// Once it is there; what it has behind its words, and how far down one is in it.
    pub layout: Option<Rc<Layout>>,
    pub behind: Option<Color>,
    pub down: i32,
}

/// A box that is scrolled by itself. All in it stands in [`Layout`] where it is seen now,
/// but for what is painted and the `rect` and `whole` here: that is as if nothing had gone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Area {
    /// Its element, by its place in the page, and by its number.
    pub at: usize,
    pub key: u32,
    /// The one around it.
    pub within: Option<usize>,
    /// Where it is said in [`Layout::paints`].
    pub paint: usize,
    pub rect: PxRect,
    pub gone: (i32, i32),
    pub most: (i32, i32),
    /// Which ways its reader can scroll it, and not only scripts.
    pub turns: [bool; 2],
    /// Where what is in it is in [`Layout::places`] and [`Layout::anchors`], from and to.
    pub places: (usize, usize),
    pub anchors: (usize, usize),
    /// What can be pressed in it, not in one further in, and all of where that is.
    pub whole: Vec<(usize, PxRect)>,
    /// What it is turned by, with what is around it.
    pub turn: Option<Turn>,
}

pub(crate) fn cross(a: PxRect, b: PxRect) -> PxRect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (right, low) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    PxRect::new(x, y, (right - x).max(0), (low - y).max(0))
}

/// A part of the page that stays in the window as the page is moved under it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stuck {
    /// Where it stands in [`Layout::paints`] and [`Layout::places`], from and to.
    pub paints: (usize, usize),
    pub places: (usize, usize),
    /// What can be pressed in it, by its place in [`Layout::interactive`].
    pub presses: Vec<usize>,
    /// Where it is on the page now.
    pub rect: PxRect,
    /// How far from the top and the foot of the window it is to stay; neither for what is
    /// fixed there.
    pub from: (Option<i32>, Option<i32>),
    /// How far up and down it may go from where it belongs.
    pub room: (i32, i32),
    /// How far it has gone.
    pub gone: i32,
    /// The area it stays in, if not in the window.
    pub area: Option<usize>,
}

impl Stuck {
    /// How far it is to go with the page moved `down`, in a window so high.
    fn wanted(&self, down: i32, high: i32) -> i32 {
        let y = self.rect.y - self.gone;
        let to = match self.from {
            (None, None) => down,
            (top, foot) => {
                let up = foot.map_or(0, |f| (down + high - f - self.rect.h - y).min(0));
                top.map_or(up, |t| (down + t - y).max(up))
            }
        };
        to.clamp(-self.room.0, self.room.1)
    }
}

impl Layout {
    /// How far what holds a stuck one is moved, and how high that is.
    fn window_of(&self, s: &Stuck, down: i32, high: i32) -> (i32, i32) {
        match s.area.and_then(|a| self.areas.get(a)) {
            Some(a) => (a.rect.y + a.gone.1, a.rect.h),
            None => (down, high),
        }
    }

    /// Whether something is to be moved when the page is `down` in a window so high.
    pub fn is_unstuck(&self, down: i32, high: i32) -> bool {
        self.stuck.iter().any(|s| {
            let (down, high) = self.window_of(s, down, high);
            s.wanted(down, high) != s.gone
        })
    }

    /// Moves what stays in the window to where it is to be now.
    pub fn stick(&mut self, down: i32, high: i32) {
        for n in 0..self.stuck.len() {
            let (down, high) = self.window_of(&self.stuck[n], down, high);
            let s = &mut self.stuck[n];
            let to = s.wanted(down, high);
            let by = to - s.gone;
            if by == 0 {
                continue;
            }
            s.gone = to;
            s.rect.y += by;
            let (from, end) = s.paints;
            let paints = self.paints.get_mut(from..end);
            paints.into_iter().flatten().for_each(|p| p.lower(by));
            let places = self.places.get_mut(s.places.0..s.places.1);
            places.into_iter().flatten().for_each(|p| p.1.y += by);
            let presses = s.presses.clone();
            for &at in &presses {
                if let Some(press) = self.interactive.get_mut(at) {
                    press.rect.y += by;
                }
            }
            // The areas in it go along, and what stays in those.
            for area in &mut self.areas {
                let inside = (from..end).contains(&area.paint);
                if inside {
                    area.rect.y += by;
                }
                for (at, whole) in &mut area.whole {
                    if inside || presses.contains(at) {
                        whole.y += by;
                    }
                }
            }
            for (m, other) in self.stuck.iter_mut().enumerate() {
                if m != n && other.paints.0 >= from && other.paints.1 <= end {
                    other.rect.y += by;
                }
            }
            if !self.areas.is_empty() {
                self.settle();
            }
        }
    }

    /// Where what stands at `r` in `area` is seen.
    fn seen(&self, mut r: PxRect, mut area: Option<usize>) -> PxRect {
        while let Some(a) = area.and_then(|a| self.areas.get(a)) {
            r = cross(
                PxRect::new(r.x - a.gone.0, r.y - a.gone.1, r.w, r.h),
                a.rect,
            );
            if let Some(turn) = &a.turn {
                r = Turn::around(r, |p| Some(turn.to(p)));
            }
            area = a.within;
        }
        r
    }

    /// What can be pressed in areas can be so where it is seen.
    pub(crate) fn settle(&mut self) {
        for n in 0..self.areas.len() {
            for i in 0..self.areas[n].whole.len() {
                let (at, whole) = self.areas[n].whole[i];
                let seen = self.seen(whole, Some(n));
                if let Some(press) = self.interactive.get_mut(at) {
                    press.rect = seen;
                }
            }
        }
    }

    /// All of what can be pressed there, also what is not in sight.
    pub fn whole(&self, press: usize) -> Option<PxRect> {
        let all = self.areas.iter().flat_map(|a| &a.whole);
        let in_area = all.into_iter().find(|w| w.0 == press).map(|w| w.1);
        in_area.or_else(|| Some(self.interactive.get(press)?.rect))
    }

    /// Scrolls an area to where it has gone so far, or as near as it can. Whether it moved.
    pub fn roll(&mut self, area: usize, to: (i32, i32)) -> bool {
        let Some(a) = self.areas.get_mut(area) else {
            return false;
        };
        let to = (to.0.clamp(0, a.most.0), to.1.clamp(0, a.most.1));
        let (x, y) = (a.gone.0 - to.0, a.gone.1 - to.1);
        if (x, y) == (0, 0) {
            return false;
        }
        a.gone = to;
        let (places, anchors, at) = (a.places, a.anchors, a.paint);
        let mut turn = None;
        let mut out = Some(area);
        while let Some(a) = out.filter(|_| turn.is_none()) {
            (turn, out) = (self.areas[a].turn.clone(), self.areas[a].within);
        }
        if let Some(Paint::Area(view)) = self.paints.get_mut(at) {
            view.gone = to;
        }
        // Turned, it moves another way.
        let (x, y) = turn.map_or((x, y), |t| {
            let [a, b, c, d] = t.by.map(i64::from);
            let (x, y) = (i64::from(x), i64::from(y));
            (
                ((a * x + c * y) >> 16) as i32,
                ((b * x + d * y) >> 16) as i32,
            )
        });
        let places = self.places.get_mut(places.0..places.1);
        for (_, r) in places.into_iter().flatten() {
            (r.x, r.y) = (r.x + x, r.y + y);
        }
        let anchors = self.anchors.get_mut(anchors.0..anchors.1);
        for (_, down) in anchors.into_iter().flatten() {
            *down += y;
        }
        self.settle();
        true
    }

    /// The innermost area that is seen at a point.
    pub fn area_at(&self, x: i32, y: i32) -> Option<usize> {
        let seen = |n: &usize| {
            self.seen(self.areas[*n].rect, self.areas[*n].within)
                .contains(x, y)
        };
        (0..self.areas.len()).rev().find(seen)
    }

    /// The bar of an area at a point, or a little beside it: which area, and which way.
    pub fn bar_at(&self, x: i32, y: i32) -> Option<(usize, usize)> {
        let n = self.area_at(x, y)?;
        let Paint::Area(view) = self.paints.get(self.areas[n].paint)? else {
            return None;
        };
        let near = |way: &usize| {
            let bar = view.bar(*way)?;
            let wide = PxRect::new(bar.x - 4, bar.y - 4, bar.w + 8, bar.h + 8);
            let seen = self.seen(wide, self.areas[n].within);
            seen.contains(x, y).then_some(())
        };
        [1, 0]
            .into_iter()
            .find(|w| near(w).is_some())
            .map(|w| (n, w))
    }

    /// Scrolls an area as its bar is drawn `by` pixels from where it was with it at `from`.
    pub fn draw_bar(&mut self, (area, way): (usize, usize), from: i32, by: i32) -> bool {
        let Some(a) = self.areas.get(area) else {
            return false;
        };
        let Some(Paint::Area(view)) = self.paints.get(a.paint) else {
            return false;
        };
        let (room, own, _) = view.along(way);
        let most = if way == 0 { a.most.0 } else { a.most.1 };
        let to = i64::from(by) * i64::from(most) / i64::from((room - own).max(1));
        let to = (i64::from(from) + to).clamp(0, i64::from(most)) as i32;
        let gone = a.gone;
        self.roll(area, if way == 0 { (to, gone.1) } else { (gone.0, to) })
    }

    /// Turns the wheel over a point: the innermost area there that can go on that way does.
    pub fn wheel(&mut self, (x, y): (i32, i32), by: i32) -> Option<usize> {
        let mut area = self.area_at(x, y);
        while let Some(n) = area {
            let a = &self.areas[n];
            let (gone, within) = (a.gone, a.within);
            if a.turns[1] && self.roll(n, (gone.0, gone.1 + by)) {
                return Some(n);
            }
            area = within;
        }
        None
    }

    /// Scrolls the areas around so that the part of the page at `r` in `area` is seen, and
    /// at their top if it is to be `first`.
    fn bring(&mut self, mut r: PxRect, mut area: Option<usize>, first: bool) -> bool {
        let mut moved = false;
        while let Some(n) = area.filter(|n| *n < self.areas.len()) {
            let a = &self.areas[n];
            let near = |from: i32, long: i32, begins: i32, room: i32, gone: i32| {
                let (least, most) = (from + long - begins - room, from - begins);
                if first || long > room {
                    most
                } else {
                    gone.max(least).min(most)
                }
            };
            let y = near(r.y, r.h, a.rect.y, a.rect.h, a.gone.1);
            let x = match first {
                true => a.gone.0,
                false => near(r.x, r.w, a.rect.x, a.rect.w, a.gone.0),
            };
            moved |= self.roll(n, (x, y));
            let a = &self.areas[n];
            r = cross(
                PxRect::new(r.x - a.gone.0, r.y - a.gone.1, r.w, r.h),
                a.rect,
            );
            area = a.within;
        }
        moved
    }

    /// Scrolls the areas around something that can be pressed so that it is seen.
    pub fn bring_press(&mut self, press: usize) -> bool {
        let holds = |a: &Area| a.whole.iter().find(|w| w.0 == press).map(|w| w.1);
        let mut all = self.areas.iter().enumerate();
        match all.find_map(|(n, a)| Some((n, holds(a)?))) {
            Some((n, r)) => self.bring(r, Some(n), false),
            None => false,
        }
    }

    /// Scrolls the areas around the place a `#` link names to it, and says how far down on
    /// the page it is then.
    pub fn bring_anchor(&mut self, name: &str) -> Option<(i32, bool)> {
        let at = self.anchors.iter().position(|a| a.0 == name)?;
        let holds = |a: &Area| (a.anchors.0..a.anchors.1).contains(&at);
        let mut moved = false;
        // The areas outermost last; each moves what is in it, and so the name too.
        for n in (0..self.areas.len())
            .rev()
            .filter(|&n| holds(&self.areas[n]))
            .collect::<Vec<_>>()
        {
            let a = &self.areas[n];
            let top = self.seen_top(n);
            let to = a.gone.1 + self.anchors[at].1 - top;
            let across = a.gone.0;
            moved |= self.roll(n, (across, to));
        }
        Some((self.anchors[at].1, moved))
    }

    /// Where the top of an area is on the page now, also when it is out of sight.
    fn seen_top(&self, area: usize) -> i32 {
        let mut y = self.areas[area].rect.y;
        let mut around = self.areas[area].within;
        while let Some(a) = around.and_then(|a| self.areas.get(a)) {
            y -= a.gone.1;
            around = a.within;
        }
        y
    }

    /// What stays in the window or an area and lies over the page here.
    pub fn over(&self, x: i32, y: i32) -> Option<&Stuck> {
        let mut all = self.stuck.iter().rev();
        all.find(|s| self.seen(s.rect, s.area).contains(x, y))
    }
}

struct Ctx<'a> {
    sheet: &'a Stylesheet,
    palette: &'a Palette,
    form: &'a FormState,
    paints: Vec<Paint>,
    interactive: Vec<Interactive>,
    overflow: bool,
    anchors: Vec<(String, i32)>,
}

#[derive(Debug, Clone)]
struct Frag {
    text: String,
    px: u32,
    bold: bool,
    face: TextFace,
    color: Color,
    underline: bool,
    href: Option<String>,
    width: i32,
    /// The id of a checkbox that stands here instead of text.
    checkbox: Option<String>,
}

/// The side of a checkbox.
const CHECKBOX: i32 = 18;

/// Letters in a size that is not a whole number of pixels. Their shapes are those of the
/// nearest whole one, and the room they take is that of the size asked for: over a line
/// the difference is several pixels.
pub(crate) struct Fine<'a, T: Typeface + ?Sized> {
    pub face: &'a T,
    /// The size asked for, in 256ths of a pixel, or 0 where it is the whole one.
    pub size: u32,
}

impl<T: Typeface + ?Sized> Fine<'_, T> {
    fn part(&self, room: i32, style: &FontStyle) -> i32 {
        if self.size == 0 || style.size == 0 {
            return room;
        }
        let whole = i64::from(style.size) * 256;
        let room = i64::from(room) * i64::from(self.size);
        // To the nearest, so that many small roundings do not lean one way.
        (room + whole / 2).div_euclid(whole) as i32
    }
}

impl<T: Typeface + ?Sized> Typeface for Fine<'_, T> {
    fn has_glyph(&self, c: char) -> bool {
        self.face.has_glyph(c)
    }

    fn advance(&self, c: char, style: &FontStyle) -> i32 {
        self.part(self.face.advance(c, style), style)
    }

    fn joined(&self, text: &str, style: &FontStyle) -> Option<String> {
        self.face.joined(text, style)
    }

    fn kern(&self, left: char, right: char, style: &FontStyle) -> i32 {
        self.part(self.face.kern(left, right, style), style)
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &FontStyle,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        self.face.draw_glyph(c, x, baseline, style, plot);
    }
}

pub(crate) fn font_style(px: u32, bold: bool, tracking: i32) -> FontStyle {
    FontStyle {
        size: px,
        weight: if bold {
            ts::WEIGHT_BOLD
        } else {
            ts::WEIGHT_REGULAR
        },
        tracking,
    }
}

pub fn text_width(text: &str, px: u32, bold: bool, face: TextFace) -> i32 {
    (face
        .stack()
        .measure(text, &font_style(px, bold, ts::TRACKING_BODY))
        / FP)
        .max(0)
}

/// Line height in pixels for a font size.
pub fn line_height(px: u32) -> i32 {
    (px as i32 * 13 / 10 + 2).max(12)
}

/// Lays out the body of `doc` at `width` CSS pixels.
pub fn layout_document(
    doc: &Document,
    sheet: &Stylesheet,
    palette: &Palette,
    width: i32,
    form: &FormState,
) -> Layout {
    let width = width.clamp(160, 2000);
    let mut ctx = Ctx {
        sheet,
        palette,
        form,
        anchors: Vec::new(),
        paints: Vec::new(),
        interactive: Vec::new(),
        overflow: false,
    };
    let root_style = Style::defaults_for("html", &Style::default());
    let body = doc.body().unwrap_or(&doc.root);
    let root_style = match doc.root.find_tag("html") {
        Some(html) => sheet.resolve(html, &[], &root_style, width),
        None => root_style,
    };
    let style = sheet.resolve(body, &[], &root_style, width);
    let height = ctx.layout_block(body, &[], &style, 0, 0, width, 0).max(1);
    if ctx.paints.len() > MAX_ITEMS {
        ctx.paints.truncate(MAX_ITEMS);
    }
    Layout {
        width,
        height,
        paints: ctx.paints,
        interactive: ctx.interactive,
        anchors: ctx.anchors,
        areas: Vec::new(),
        sizes: Vec::new(),
        tracks: Vec::new(),
        inside: Vec::new(),
        pictures: Vec::new(),
        waiting: Vec::new(),
        frames: Vec::new(),
        places: Vec::new(),
        stuck: Vec::new(),
    }
}

impl Ctx<'_> {
    fn note_anchor(&mut self, el: &Element, y: i32) {
        let name = el.attr("id");
        let name = name.or_else(|| el.attr("name").filter(|_| el.tag == "a"));
        if let Some(name) = name
            && self.anchors.len() < MAX_INTERACTIVE
        {
            self.anchors.push((name.to_string(), y));
        }
    }

    /// The dot or number before an item of a list.
    fn push_marker(&mut self, style: &Style, x: i32, y: i32, color: Color) {
        if style.number == 0 {
            self.push_paint(Paint::Bullet {
                x: x - 10,
                y: y + line_height(style.font_px) / 2,
                color,
            });
            return;
        }
        let text = format!("{}.", style.number);
        let face = TextFace::new(style.family, style.italic);
        let width = text_width(&text, style.font_px, style.bold, face);
        self.push_paint(Paint::Text {
            x: x - width - 6,
            baseline: y + line_height(style.font_px) - 4,
            text,
            px: style.font_px,
            bold: style.bold,
            face,
            own: None,
            color,
            underline: false,
            width,
            tracking: ts::TRACKING_BODY,
            fine: 0,
        });
    }

    fn push_paint(&mut self, paint: Paint) {
        if self.paints.len() < MAX_ITEMS {
            self.paints.push(paint);
        } else {
            self.overflow = true;
        }
    }

    fn push_interactive(&mut self, rect: PxRect, action: Action) {
        if self.interactive.len() < MAX_INTERACTIVE {
            self.interactive.push(Interactive { rect, action });
        }
    }

    /// Lays out a block element. One that is a link, or stands directly inside one, can
    /// be followed wherever it is clicked.
    #[allow(clippy::too_many_arguments)]
    fn layout_block(
        &mut self,
        el: &Element,
        ancestors: &[&Element],
        style: &Style,
        x: i32,
        y: i32,
        max_w: i32,
        depth: usize,
    ) -> i32 {
        let before = self.interactive.len();
        let used = self.layout_box(el, ancestors, style, x, y, max_w, depth);
        let link = if el.tag == "a" {
            Some(el)
        } else {
            ancestors.last().copied().filter(|a| a.tag == "a")
        };
        if let Some(href) = link.and_then(|a| a.attr("href"))
            && used > 0
        {
            // One link for the whole box, not one more for every run of words in it.
            let mut at = before;
            while at < self.interactive.len() {
                if matches!(&self.interactive[at].action, Action::Link { href: h } if h == href) {
                    self.interactive.remove(at);
                } else {
                    at += 1;
                }
            }
            let wide = (max_w - style.margin_left - style.margin_right).max(20);
            let rect = PxRect::new(
                x + style.margin_left,
                y + style.margin_top,
                style.width.map_or(wide, |w| w.clamp(20, wide)),
                (used - style.margin_top - style.margin_bottom).max(1),
            );
            let href = href.to_string();
            self.push_interactive(rect, Action::Link { href });
        }
        used
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_box(
        &mut self,
        el: &Element,
        ancestors: &[&Element],
        style: &Style,
        x: i32,
        y: i32,
        max_w: i32,
        depth: usize,
    ) -> i32 {
        if depth > MAX_LAYOUT_DEPTH || self.overflow {
            return 0;
        }
        self.note_anchor(el, y);
        let outer_w = style
            .width
            .map(|w| {
                w.min(max_w - style.margin_left - style.margin_right)
                    .max(20)
            })
            .unwrap_or((max_w - style.margin_left - style.margin_right).max(20));
        let border = style.border.max(0);
        let pad = style.padding;
        let box_x = x + style.margin_left;
        let box_y = y + style.margin_top;
        let content_x = box_x + border + pad[3];
        let content_w = (outer_w - 2 * border - pad[1] - pad[3]).max(10);
        let children_y = box_y + border + pad[0];
        let mut chain: Vec<&Element> = ancestors.to_vec();
        chain.push(el);
        // A script `textContent` override replaces the element's whole text.
        if let Some(id) = el.attr("id")
            && let Some(over) = self.form.text(id)
        {
            let mut cy = children_y;
            let mut line = Vec::new();
            let mut line_used = 0i32;
            let mut line_h = 0i32;
            let color = style.color.unwrap_or(self.palette.text);
            self.add_words(
                over,
                style.font_px,
                style.bold,
                TextFace::new(style.family, style.italic),
                color,
                style.underline,
                None,
                content_x,
                content_w,
                &mut cy,
                &mut line,
                &mut line_used,
                &mut line_h,
                style.align,
            );
            self.flush_line(
                &mut line,
                &mut cy,
                style,
                content_x,
                content_w,
                &mut line_h,
                &mut line_used,
            );
            let height = (cy - children_y).max(1);
            let total_h = (border * 2 + pad[0] + pad[2] + height).max(1);
            if style.background.is_some() || border > 0 {
                self.push_paint(Paint::Panel {
                    rect: PxRect::new(box_x, box_y, outer_w, total_h),
                    color: style.background,
                    border,
                    border_color: style.border_color.or(Some(self.palette.line)),
                });
            }
            if style.list_bullet {
                self.push_marker(style, content_x, children_y, color);
            }
            return style.margin_top + total_h + style.margin_bottom;
        }
        // First collect child paints off to the side so the panel can go behind.
        let saved_paints = core::mem::take(&mut self.paints);
        let saved_interactive = core::mem::take(&mut self.interactive);
        let saved_overflow = self.overflow;
        let children_h = self.layout_children(
            el,
            &chain,
            style,
            content_x,
            children_y,
            content_w,
            depth + 1,
        );
        let child_paints = core::mem::replace(&mut self.paints, saved_paints);
        let child_interactive = core::mem::replace(&mut self.interactive, saved_interactive);
        let child_overflow = self.overflow;
        self.overflow = saved_overflow;
        if child_paints.len() > MAX_ITEMS || child_interactive.len() > MAX_INTERACTIVE {
            self.overflow = true;
        }
        let mut height = border * 2 + pad[0] + pad[2] + children_h;
        if let Some(h) = style.height {
            height = height.max(h.min(4000));
        }
        height = height.max(1);
        if style.background.is_some() || border > 0 {
            self.push_paint(Paint::Panel {
                rect: PxRect::new(box_x, box_y, outer_w, height),
                color: style.background,
                border,
                border_color: style.border_color.or(Some(self.palette.line)),
            });
        }
        if style.list_bullet {
            let color = style.color.unwrap_or(self.palette.text);
            self.push_marker(style, content_x, children_y, color);
        }
        for paint in child_paints {
            self.push_paint(paint);
        }
        for item in child_interactive {
            self.push_interactive(item.rect, item.action);
        }
        if child_overflow {
            self.overflow = true;
        }
        style.margin_top + height + style.margin_bottom
    }

    /// Lays out children in block flow, gathering consecutive inline nodes
    /// into inline runs.
    #[allow(clippy::too_many_arguments)]
    fn layout_children(
        &mut self,
        el: &Element,
        chain: &[&Element],
        parent_style: &Style,
        x: i32,
        y: i32,
        width: i32,
        depth: usize,
    ) -> i32 {
        let mut cy = y;
        let mut inline: Vec<&Node> = Vec::new();
        let mut items = 0u32;
        for child in &el.children {
            let is_block = match child {
                Node::Text(_) => false,
                Node::Element(child_el) => {
                    let style = self.sheet.resolve(child_el, chain, parent_style, width);
                    style.display == Display::Block
                }
            };
            if is_block {
                if !inline.is_empty() {
                    cy += self.layout_inline_run(&inline, chain, parent_style, x, cy, width, depth);
                    inline.clear();
                }
                if let Node::Element(child_el) = child {
                    let mut style = self.sheet.resolve(child_el, chain, parent_style, width);
                    if el.tag == "ol" && child_el.tag == "li" {
                        items += 1;
                        style.number = items;
                    }
                    if style.display == Display::None {
                        continue;
                    }
                    cy += self.layout_block(child_el, chain, &style, x, cy, width, depth + 1);
                }
            } else if let Node::Element(child_el) = child {
                let style = self.sheet.resolve(child_el, chain, parent_style, width);
                if style.display != Display::None {
                    inline.push(child);
                }
            } else {
                inline.push(child);
            }
        }
        if !inline.is_empty() {
            cy += self.layout_inline_run(&inline, chain, parent_style, x, cy, width, depth);
        }
        (cy - y).max(1)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_inline_run(
        &mut self,
        nodes: &[&Node],
        chain: &[&Element],
        parent_style: &Style,
        x: i32,
        y: i32,
        width: i32,
        depth: usize,
    ) -> i32 {
        let mut cy = y;
        let mut line: Vec<Frag> = Vec::new();
        let mut line_used = 0i32;
        let mut line_h = 0i32;
        for node in nodes {
            self.add_inline_node(
                node,
                chain,
                parent_style,
                None,
                x,
                width,
                &mut cy,
                &mut line,
                &mut line_used,
                &mut line_h,
                depth,
            );
        }
        self.flush_line(
            &mut line,
            &mut cy,
            parent_style,
            x,
            width,
            &mut line_h,
            &mut line_used,
        );
        (cy - y).max(1)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_inline_node(
        &mut self,
        node: &Node,
        chain: &[&Element],
        style: &Style,
        href: Option<String>,
        x: i32,
        width: i32,
        cy: &mut i32,
        line: &mut Vec<Frag>,
        line_used: &mut i32,
        line_h: &mut i32,
        depth: usize,
    ) {
        match node {
            Node::Text(text) => {
                let color = if href.is_some() {
                    style.color.unwrap_or(self.palette.accent)
                } else {
                    style.color.unwrap_or(self.palette.text)
                };
                // Preformatted: each line is one unbreakable word, its spaces kept.
                let lines: Vec<String> = if style.pre {
                    let face = TextFace::new(style.family, style.italic);
                    let held = |l: &str| {
                        let l = l.trim_end_matches('\r').replace('\t', "    ");
                        // A line too wide for the page is broken between its words, not
                        // in the middle of one; only its indent is held then.
                        if text_width(&l, style.font_px, style.bold, face) > width {
                            let words = l.trim_start_matches(' ');
                            let indent = "\u{a0}".repeat(l.len() - words.len());
                            return indent + words;
                        }
                        l.replace(' ', "\u{a0}")
                    };
                    text.split('\n').map(held).collect()
                } else {
                    Vec::from([text.clone()])
                };
                for (n, words) in lines.iter().enumerate() {
                    if n > 0 {
                        if line.is_empty() {
                            *cy += line_height(style.font_px);
                        } else {
                            self.flush_line(line, cy, style, x, width, line_h, line_used);
                        }
                    }
                    self.add_words(
                        words,
                        style.font_px,
                        style.bold,
                        TextFace::new(style.family, style.italic),
                        color,
                        style.underline || href.is_some(),
                        href.clone(),
                        x,
                        width,
                        cy,
                        line,
                        line_used,
                        line_h,
                        style.align,
                    );
                }
            }
            Node::Element(el) => {
                let child_style = self.sheet.resolve(el, chain, style, width);
                if child_style.display == Display::None {
                    return;
                }
                if child_style.display != Display::Block {
                    self.note_anchor(el, *cy);
                }
                if child_style.display == Display::Block {
                    self.flush_line(line, cy, style, x, width, line_h, line_used);
                    let used = self.layout_block(el, chain, &child_style, x, *cy, width, depth + 1);
                    *cy += used;
                    return;
                }
                match el.tag.as_str() {
                    "br" => {
                        if line.is_empty() {
                            *cy += line_height(child_style.font_px);
                        } else {
                            self.flush_line(line, cy, style, x, width, line_h, line_used);
                        }
                    }
                    "img" => {
                        self.flush_line(line, cy, style, x, width, line_h, line_used);
                        let attr_px = |name: &str| -> Option<i32> {
                            el.attr(name).and_then(|v| v.trim().parse::<i32>().ok())
                        };
                        let iw = child_style
                            .width
                            .or_else(|| attr_px("width"))
                            .unwrap_or(160)
                            .clamp(16, 600);
                        let ih = child_style
                            .height
                            .or_else(|| attr_px("height"))
                            .unwrap_or((iw * 2 / 3).max(16))
                            .clamp(16, 600);
                        let src = el.attr("src").unwrap_or("").to_string();
                        let rect = PxRect::new(x, *cy, iw.min(width), ih);
                        self.push_paint(Paint::Image { rect, src });
                        *cy += rect.h + 8;
                    }
                    // A checkbox stands in the line, with its words after it.
                    "input" if el.attr("type") == Some("checkbox") => {
                        let wide = CHECKBOX + 4;
                        if *line_used + wide > width {
                            self.flush_line(line, cy, style, x, width, line_h, line_used);
                        }
                        line.push(Frag {
                            text: String::new(),
                            px: style.font_px,
                            bold: false,
                            face: TextFace::default(),
                            color: self.palette.text,
                            underline: false,
                            href: None,
                            width: wide,
                            checkbox: Some(el.attr("id").unwrap_or("").to_string()),
                        });
                        *line_used += wide;
                        *line_h = (*line_h).max(CHECKBOX + 8);
                    }
                    "input" | "button" => {
                        self.flush_line(line, cy, style, x, width, line_h, line_used);
                        self.place_control(el, &child_style, x, width, cy, line_h);
                    }
                    _ => {
                        let next_href = if el.tag == "a" {
                            el.attr("href").map(str::to_string).or(href)
                        } else {
                            href
                        };
                        let mut inner_chain: Vec<&Element> = chain.to_vec();
                        inner_chain.push(el);
                        if let Some(id) = el.attr("id")
                            && let Some(override_text) = self.form.text(id)
                        {
                            let color = if next_href.is_some() {
                                child_style.color.unwrap_or(self.palette.accent)
                            } else {
                                child_style.color.unwrap_or(self.palette.text)
                            };
                            self.add_words(
                                override_text,
                                child_style.font_px,
                                child_style.bold,
                                TextFace::new(child_style.family, child_style.italic),
                                color,
                                child_style.underline || next_href.is_some(),
                                next_href,
                                x,
                                width,
                                cy,
                                line,
                                line_used,
                                line_h,
                                child_style.align,
                            );
                            return;
                        }
                        for sub in &el.children {
                            self.add_inline_node(
                                sub,
                                &inner_chain,
                                &child_style,
                                next_href.clone(),
                                x,
                                width,
                                cy,
                                line,
                                line_used,
                                line_h,
                                depth + 1,
                            );
                        }
                        // Empty inline elements (e.g. a span with only text via
                        // textContent) have nothing more to paint.
                    }
                }
            }
        }
    }

    fn place_control(
        &mut self,
        el: &Element,
        style: &Style,
        x: i32,
        width: i32,
        cy: &mut i32,
        _line_h: &mut i32,
    ) {
        let kind_attr = el.attr("type").unwrap_or("text");
        let id = el.attr("id").unwrap_or("").to_string();
        let focused = self.form.focus.as_deref() == Some(id.as_str());
        let ink = style.color.unwrap_or(self.palette.text);
        let colors = style.background.map(|behind| (behind, ink));
        match el.tag.as_str() {
            "button" | "input" if kind_attr == "submit" && el.tag == "input" => {
                let label = el.attr("value").unwrap_or("Send").to_string();
                let bw = (text_width(&label, style.font_px, true, TextFace::default()) + 28)
                    .clamp(64, width.max(64));
                let rect = PxRect::new(x, *cy, bw, 28);
                self.push_paint(Paint::Input {
                    rect,
                    kind: InputKind::Submit,
                    id: id.clone(),
                    text: label,
                    checked: false,
                    focused,
                    caret: 0,
                    slide: 0,
                    colors,
                });
                self.push_interactive(rect, Action::Button { id });
                *cy += 36;
            }
            "button" => {
                let label = el.text();
                let bw = (text_width(&label, style.font_px, true, TextFace::default()) + 28)
                    .clamp(64, width.max(64));
                let rect = PxRect::new(x, *cy, bw, 28);
                self.push_paint(Paint::Input {
                    rect,
                    kind: InputKind::Button,
                    id: id.clone(),
                    text: label,
                    checked: false,
                    focused,
                    caret: 0,
                    slide: 0,
                    colors,
                });
                self.push_interactive(rect, Action::Button { id });
                *cy += 36;
            }
            "input" => {
                let w = style.width.unwrap_or(220).clamp(80, width.max(80));
                let rect = PxRect::new(x, *cy, w, 26);
                let value = self.form.value(&id).to_string();
                self.push_paint(Paint::Input {
                    rect,
                    kind: InputKind::Text,
                    id: id.clone(),
                    text: value,
                    checked: false,
                    focused,
                    caret: self.form.caret(&id),
                    slide: self.form.held_slide(&id),
                    colors: None,
                });
                self.push_interactive(rect, Action::TextInput { id });
                *cy += 34;
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_words(
        &mut self,
        text: &str,
        px: u32,
        bold: bool,
        face: TextFace,
        color: Color,
        underline: bool,
        href: Option<String>,
        x: i32,
        max_w: i32,
        cy: &mut i32,
        line: &mut Vec<Frag>,
        line_used: &mut i32,
        line_h: &mut i32,
        align: Align,
    ) {
        let lh = line_height(px);
        let leading = text.starts_with(|c: char| c.is_ascii_whitespace());
        // Split into words that keep a trailing space when whitespace follows,
        // so spaces between inline elements are preserved.
        let mut tokens: Vec<(String, bool)> = Vec::new();
        let mut cur = String::new();
        let mut pending_space = false;
        for ch in text.chars() {
            // Only these divide words; a no-break space is part of one.
            if ch.is_ascii_whitespace() {
                if !cur.is_empty() {
                    pending_space = true;
                }
            } else {
                if !cur.is_empty() && pending_space {
                    tokens.push((core::mem::take(&mut cur), true));
                    pending_space = false;
                }
                cur.push(ch);
            }
        }
        if !cur.is_empty() {
            tokens.push((cur, pending_space));
        }
        // Nothing but space, as between two links: it parts them. It is of neither.
        if tokens.is_empty() && leading && line.last().is_some_and(|f| !f.text.ends_with(' ')) {
            let w = text_width(" ", px, bold, face);
            line.push(Frag {
                text: String::from(" "),
                px,
                bold,
                face,
                color,
                underline: false,
                href: None,
                width: w,
                checkbox: None,
            });
            *line_used += w;
        }
        let mut first = true;
        for (token, space_after) in tokens {
            let mut word = String::new();
            if first {
                if leading && !line.is_empty() {
                    word.push(' ');
                }
                first = false;
            }
            word.push_str(&token.replace('\u{a0}', " "));
            if space_after {
                word.push(' ');
            }
            let mut w = text_width(&word, px, bold, face);
            if *line_used + w > max_w && *line_used > 0 {
                let align_style = Style {
                    align,
                    ..Style::default()
                };
                self.flush_line(line, cy, &align_style, x, max_w, line_h, line_used);
                *line_h = lh;
                // Only the space put in front here; spaces that hold are the word's own.
                if word.len() > token.len() + usize::from(space_after) {
                    word.remove(0);
                }
                w = text_width(&word, px, bold, face);
            }
            if w > max_w {
                // Break a very long word into chunks that fit.
                let mut chunk = String::new();
                // Each letter's width is added up: measuring the growing piece again
                // for every letter would take forever for a very long word.
                let mut filled = 0;
                let mut one = [0u8; 4];
                for ch in word.chars() {
                    let wide = text_width(ch.encode_utf8(&mut one), px, bold, face);
                    if filled + wide > max_w && !chunk.is_empty() {
                        let cw = text_width(&chunk, px, bold, face);
                        if *line_used + cw > max_w && *line_used > 0 {
                            let align_style = Style {
                                align,
                                ..Style::default()
                            };
                            self.flush_line(line, cy, &align_style, x, max_w, line_h, line_used);
                        }
                        line.push(Frag {
                            text: core::mem::take(&mut chunk),
                            px,
                            bold,
                            face,
                            color,
                            underline,
                            href: href.clone(),
                            width: cw,
                            checkbox: None,
                        });
                        *line_used += cw;
                        *line_h = (*line_h).max(lh);
                        filled = 0;
                    }
                    chunk.push(ch);
                    filled += wide;
                }
                if !chunk.is_empty() {
                    let cw = text_width(&chunk, px, bold, face);
                    if *line_used + cw > max_w && *line_used > 0 {
                        let align_style = Style {
                            align,
                            ..Style::default()
                        };
                        self.flush_line(line, cy, &align_style, x, max_w, line_h, line_used);
                    }
                    line.push(Frag {
                        text: chunk,
                        px,
                        bold,
                        face,
                        color,
                        underline,
                        href: href.clone(),
                        width: cw,
                        checkbox: None,
                    });
                    *line_used += cw;
                    *line_h = (*line_h).max(lh);
                }
                continue;
            }
            if !word.is_empty() {
                line.push(Frag {
                    text: word,
                    px,
                    bold,
                    face,
                    color,
                    underline,
                    href: href.clone(),
                    width: w,
                    checkbox: None,
                });
                *line_used += w;
                *line_h = (*line_h).max(lh);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flush_line(
        &mut self,
        line: &mut Vec<Frag>,
        cy: &mut i32,
        align_style: &Style,
        x: i32,
        width: i32,
        line_h: &mut i32,
        line_used: &mut i32,
    ) {
        if line.is_empty() {
            *line_h = 0;
            *line_used = 0;
            return;
        }
        let total: i32 = line.iter().map(|f| f.width).sum();
        let mut tx = x + match align_style.align {
            Align::Left => 0,
            Align::Center => ((width - total) / 2).max(0),
            Align::Right => (width - total).max(0),
        };
        let lh = (*line_h).max(1);
        let mut link_run: Option<(String, PxRect)> = None;
        for frag in line.iter() {
            if let Some(id) = &frag.checkbox {
                let rect = PxRect::new(tx, *cy + (lh - CHECKBOX) / 2, CHECKBOX, CHECKBOX);
                self.push_paint(Paint::Input {
                    rect,
                    kind: InputKind::Checkbox,
                    id: id.clone(),
                    text: String::new(),
                    checked: self.form.checked(id),
                    focused: self.form.focus.as_deref() == Some(id),
                    caret: 0,
                    slide: 0,
                    colors: None,
                });
                self.push_interactive(rect, Action::Checkbox { id: id.clone() });
                tx += frag.width;
                continue;
            }
            let rect = PxRect::new(tx, *cy, frag.width, lh);
            // Words beside something taller stand in the middle of the line.
            let baseline = *cy + lh - 4 - (lh - line_height(frag.px)).max(0) / 2;
            self.push_paint(Paint::Text {
                x: tx,
                baseline,
                text: frag.text.clone(),
                px: frag.px,
                bold: frag.bold,
                face: frag.face,
                own: None,
                color: frag.color,
                underline: frag.underline,
                width: frag.width,
                tracking: ts::TRACKING_BODY,
                fine: 0,
            });
            match (&frag.href, &mut link_run) {
                (Some(href), Some((run_href, run_rect))) if run_href == href => {
                    let new_right = rect.x + rect.w;
                    let right = (run_rect.x + run_rect.w).max(new_right);
                    run_rect.w = right - run_rect.x;
                    run_rect.h = run_rect.h.max(rect.h);
                }
                (Some(href), _) => {
                    if let Some((old_href, old_rect)) = link_run.take() {
                        self.push_interactive(old_rect, Action::Link { href: old_href });
                    }
                    link_run = Some((href.clone(), rect));
                }
                (None, _) => {
                    if let Some((old_href, old_rect)) = link_run.take() {
                        self.push_interactive(old_rect, Action::Link { href: old_href });
                    }
                }
            }
            tx += frag.width;
        }
        if let Some((href, rect)) = link_run {
            self.push_interactive(rect, Action::Link { href });
        }
        *cy += lh;
        line.clear();
        *line_h = 0;
        *line_used = 0;
    }
}

/// Finds the interactive region under a point, topmost last.
pub fn hit_test(layout: &Layout, x: i32, y: i32) -> Option<&Interactive> {
    layout
        .interactive
        .iter()
        .rev()
        .find(|item| item.rect.contains(x, y))
}

/// Returns the interactive regions in keyboard focus order.
pub fn focus_order(layout: &Layout) -> Vec<Interactive> {
    layout.interactive.clone()
}

/// Resolves a form submission: returns the field values as `id=value` lines.
pub fn form_summary(form: &FormState, doc: &Document) -> Vec<String> {
    let mut out = Vec::new();
    let mut els = Vec::new();
    doc.root.walk(&mut els);
    for el in els {
        if el.tag != "input" && el.tag != "button" {
            continue;
        }
        let Some(id) = el.attr("id") else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let kind = el.attr("type").unwrap_or("text");
        match kind {
            "checkbox" => out.push(format!("{id}={}", u8::from(form.checked(id)))),
            "submit" | "button" => {}
            _ if el.tag == "button" => {}
            _ => out.push(format!("{id}={}", form.value(id))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::Stylesheet;
    use crate::html;
    use alloc::vec;
    use zelqa_design::Appearance;

    fn sample() -> (Document, Stylesheet) {
        let doc = html::parse(
            "<body><h1>Tittel</h1><p class=\"lead\">Hei på deg, blåbærsyltetøy og mere tekst som brytes over flere linjer i en smal spalte.</p><ul><li>en</li><li>to</li></ul><p><a href=\"article.html\">Les mer</a></p><form><input id=\"navn\" type=\"text\"><input id=\"ok\" type=\"checkbox\"><button id=\"send\">Send inn</button></form></body>",
        )
        .unwrap();
        let sheet = Stylesheet::parse("body { background: #ffffff; color: #111111 } .lead { color: #333333 } h1 { color: #222222 }").unwrap();
        (doc, sheet)
    }

    #[test]
    fn lays_out_blocks_inline_text_lists_and_forms() {
        let (doc, sheet) = sample();
        let palette = Appearance::Light.palette();
        let form = FormState::new();
        let layout = layout_document(&doc, &sheet, palette, 320, &form);
        assert!(layout.height > 200);
        assert!(
            layout
                .paints
                .iter()
                .any(|p| matches!(p, Paint::Text { text, .. } if text.contains("Tittel")))
        );
        assert_eq!(
            layout
                .paints
                .iter()
                .filter(|p| matches!(p, Paint::Bullet { .. }))
                .count(),
            2
        );
        assert!(layout.paints.iter().any(|p| matches!(
            p,
            Paint::Input {
                kind: InputKind::Text,
                ..
            }
        )));
        assert!(layout.paints.iter().any(|p| matches!(
            p,
            Paint::Input {
                kind: InputKind::Checkbox,
                ..
            }
        )));
        assert!(
            layout
                .interactive
                .iter()
                .any(|i| matches!(i.action, Action::Link { .. }))
        );
        assert!(
            layout
                .interactive
                .iter()
                .any(|i| matches!(i.action, Action::Checkbox { .. }))
        );
    }

    /// The words after a checkbox stand beside it, and a button has the page's colours.
    #[test]
    fn a_checkbox_stands_in_the_line_and_buttons_take_the_colours_of_the_page() {
        let html = r#"<body><p><input id="a" type="checkbox"> Ja takk</p><button id="b" class="x">OK</button></body>"#;
        let doc = html::parse(html).unwrap();
        let sheet = Stylesheet::parse(".x { background: #26343f; color: #ffffff }").unwrap();
        let palette = zelqa_design::Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, 400, &FormState::new());
        let boxed = layout.interactive[0].rect;
        let words = layout.paints.iter().find_map(|p| match p {
            Paint::Text { x, baseline, .. } => Some((*x, *baseline)),
            _ => None,
        });
        let (x, baseline) = words.unwrap();
        assert!(x >= boxed.x + boxed.w && baseline > boxed.y && baseline <= boxed.y + boxed.h);
        let colors = layout.paints.iter().find_map(|p| match p {
            Paint::Input { id, colors, .. } if id == "b" => *colors,
            _ => None,
        });
        let own = (Color::rgb(0x26, 0x34, 0x3f), Color::rgb(255, 255, 255));
        assert_eq!(colors, Some(own));
    }

    #[test]
    fn narrow_layout_wraps_more_lines_than_wide() {
        let (doc, sheet) = sample();
        let palette = Appearance::Light.palette();
        let form = FormState::new();
        let wide = layout_document(&doc, &sheet, palette, 600, &form);
        let narrow = layout_document(&doc, &sheet, palette, 220, &form);
        let lines = |l: &Layout| {
            let mut ys: Vec<i32> = l
                .paints
                .iter()
                .filter_map(|p| match p {
                    Paint::Text {
                        px: 16, baseline, ..
                    } => Some(*baseline),
                    _ => None,
                })
                .collect();
            ys.sort_unstable();
            ys.dedup();
            ys.len()
        };
        assert!(lines(&narrow) > lines(&wide));
        assert!(narrow.height > wide.height);
    }

    #[test]
    fn form_state_reaches_paint_and_summary() {
        let (doc, sheet) = sample();
        let palette = Appearance::Light.palette();
        let mut form = FormState::new();
        form.set_value("navn", "Åse");
        form.set_checked("ok", true);
        form.set_text("tittel", "Ny");
        let layout = layout_document(&doc, &sheet, palette, 400, &form);
        assert!(
            layout.paints.iter().any(
                |p| matches!(p, Paint::Input { id, text, .. } if id == "navn" && text == "Åse")
            )
        );
        assert!(
            layout
                .paints
                .iter()
                .any(|p| matches!(p, Paint::Input { id, checked, .. } if id == "ok" && *checked))
        );
        assert_eq!(
            form_summary(&form, &doc),
            vec!["navn=Åse".to_string(), "ok=1".to_string()]
        );
    }

    #[test]
    fn hit_test_finds_links_and_controls() {
        let (doc, sheet) = sample();
        let palette = Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, 400, &FormState::new());
        let link = layout
            .interactive
            .iter()
            .find(|i| matches!(i.action, Action::Link { .. }))
            .unwrap();
        let hit = hit_test(&layout, link.rect.x + 2, link.rect.y + 2).unwrap();
        assert_eq!(hit.action, link.action);
        assert!(hit_test(&layout, -50, -50).is_none());
        assert_eq!(focus_order(&layout).len(), layout.interactive.len());
    }

    #[test]
    fn fuzz_layout_never_panics() {
        let palette = Appearance::Light.palette();
        let alphabet = b"<>/=\"'&; abcdivpscript\xc3\xa5\xc3\xb8";
        let mut state = 0x0bad_f00du32;
        for _ in 0..200 {
            let mut s = String::new();
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = (state >> 16) as usize % 120;
            for _ in 0..len {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push(char::from(
                    alphabet[(state >> 16) as usize % alphabet.len()],
                ));
            }
            if let Ok(doc) = html::parse(&s) {
                let sheet = Stylesheet::parse(
                    "p { color: red; margin: 2px } div { padding: 1px; border: 1px solid gray }",
                )
                .unwrap();
                let layout = layout_document(&doc, &sheet, palette, 260, &FormState::new());
                assert!(layout.height >= 1);
            }
        }
    }
}
