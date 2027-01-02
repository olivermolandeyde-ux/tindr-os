// SPDX-License-Identifier: Apache-2.0
//! From boxes with a place to what is painted, in the order it is painted, and where the
//! links are.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use zelqa_design::Color;
use zelqa_gfx::FP;

use super::boxes::{Bx, Maker, face_of};
use super::dom::Dom;
use super::drawing::{self, MOST_PAGE_STEPS};
use super::fields::{self, Control, Fields};
use super::flow::{Flow, Frag, Mark};
use super::letters::Fonts;
use super::look::{
    Again, Drawn, Fit, Framed, Look, Part as BoxPart, Position, Rule, Spread, Window,
};
use super::pictures::{Pictures, Pix, chosen, source};
use super::sheet::{Beside, Boxes, Holding, Sheets};
use super::value::{Ink, Len};
use crate::html::Element;
use crate::layout::{
    Action, Area, Cut, Interactive, Layout, MAX_INTERACTIVE, MAX_ITEMS, Paint, PxRect, Round,
    Stroke, Stuck, Turn, View, cross,
};

/// The most pixels of all drawings of a page: 24 MiB.
const MOST_DRAWN: usize = 6 * 1024 * 1024;
/// The most pixels gone over in all of a page's drawings.
const MOST_PAGE_WORK: u64 = 192 * 1024 * 1024;

/// The furthest down anything is shown.
const LOWEST: i32 = 2_000_000;

fn color(ink: Ink) -> Color {
    Color::rgb(ink.r, ink.g, ink.b)
}

/// How round the corners of a box as large as `rect` are.
/// Where the caret is below the top of `frag`, and how high it is.
fn caret_in(frag: &Frag<'_>, depth: usize) -> Option<(i32, i32)> {
    frag.kids.iter().find_map(|kid| {
        if kid.look.as_ref().is_some_and(|l| l.caret) {
            Some((kid.y, kid.h))
        } else if depth < 4 {
            caret_in(kid, depth + 1).map(|(y, h)| (kid.y + y, h))
        } else {
            None
        }
    })
}

fn rounded(look: &Look, rect: PxRect) -> Round {
    let (w, h) = (rect.w.max(0), rect.h.max(0));
    let wide = look.radius.each_ref().map(|r| r.of(w).max(0));
    let down = look.radius_down.as_ref().unwrap_or(&look.radius);
    let tall = down.each_ref().map(|r| r.of(h).max(0));
    // Where two on a side have no room, all are less by the same share.
    let sides = [
        (wide[0].saturating_add(wide[1]), w),
        (wide[2].saturating_add(wide[3]), w),
        (tall[0].saturating_add(tall[3]), h),
        (tall[1].saturating_add(tall[2]), h),
    ];
    let tight = sides.into_iter().filter(|(sum, room)| sum > room);
    let least = tight.min_by_key(|(sum, room)| i64::from(*room) * 65_536 / i64::from(*sum));
    let own = Round { wide, tall };
    match least {
        Some((sum, room)) => own.each(|r| (i64::from(r) * i64::from(room) / i64::from(sum)) as i32),
        None => own,
    }
}

/// What is inside the lines of a box, and how round that is.
fn within(rect: PxRect, round: Round, look: &Look) -> (PxRect, Round) {
    let [top, right, low, left] = look.border;
    let inner = PxRect::new(
        rect.x + left,
        rect.y + top,
        (rect.w - left - right).max(0),
        (rect.h - top - low).max(0),
    );
    (inner, round.within(look.border))
}

/// One of the parts of a box, and how round that is.
fn part_of(look: &Look, rect: PxRect, round: Round, part: BoxPart) -> (PxRect, Round) {
    if part == BoxPart::Border {
        return (rect, round);
    }
    let (inner, round) = within(rect, round, look);
    if part == BoxPart::Padding {
        return (inner, round);
    }
    let pad = [0, 1, 2, 3].map(|n| look.padding[n].size(Some(rect.w)).unwrap_or(0));
    let content = PxRect::new(
        inner.x + pad[3],
        inner.y + pad[0],
        (inner.w - pad[1] - pad[3]).max(0),
        (inner.h - pad[0] - pad[2]).max(0),
    );
    (content, round.within(pad))
}

/// The part of a box that what is in it is seen in, and how large all of that is.
fn inside_of(frag: &Frag<'_>, look: &Look, (x, y): (i32, i32)) -> (PxRect, (i32, i32)) {
    let whole = PxRect::new(x, y, frag.w, frag.h);
    let (rect, _) = part_of(look, whole, Round::default(), BoxPart::Padding);
    let line = look.border;
    let far = frag.far(0);
    let pad = |n: usize| look.padding[n].size(Some(frag.w)).unwrap_or(0).max(0);
    // What goes past the edge of its content has the same edge after it.
    let reach = |far: i32, long: i32, n: usize| {
        let edge = long - line[n] - pad(n);
        if far > edge { far + pad(n) } else { far }
    };
    let wide = reach(far.0, frag.w, 1) - line[3];
    // How high it all is in a box of lines and blocks tells `filled`, with all its edges.
    use super::look::Display::{Flex, Grid, InlineFlex, InlineGrid};
    let high = match look.display {
        Flex | InlineFlex | Grid | InlineGrid => reach(far.1, frag.h, 2),
        _ => far.1,
    };
    let high = high.max(frag.filled - line[2]) - line[0];
    (rect, (wide.max(rect.w), high.max(rect.h)))
}

/// What holds for all that is painted inside a box.
#[derive(Debug, Clone, Copy)]
struct Inside {
    x: i32,
    y: i32,
    /// Where the box around this ends, which what sticks does not leave.
    foot: i32,
    cut: PxRect,
    /// The innermost box with round corners that cuts this off.
    round: Option<(PxRect, Round)>,
    /// The colour behind the words, before anything shows through it.
    behind: Ink,
    /// How much of it all is seen, and what is seen through it.
    fade: f32,
    through: Ink,
}

struct Painter<'a> {
    /// For each thing that can be pressed, where in the page it stands.
    order: Vec<usize>,
    /// The label asked about last, and the field it names.
    named: Option<(usize, Option<usize>)>,
    pictures: &'a Pictures,
    drawings: BTreeMap<usize, Rc<Look>>,
    maker: &'a Maker<'a>,
    /// The pixels of the drawings so far, and how much more work they may be.
    drawn: usize,
    work: u64,
    dom: &'a Dom<'a>,
    layout: Layout,
    cut: Cut,
    whole: PxRect,
    low: i32,
    depth: usize,
    /// Where the ground of the box being painted ended, and what was cut then.
    ground: Option<(usize, Cut)>,
    /// The boxes that are seen only through the words in them.
    seen_in: Vec<(PxRect, Rc<Look>)>,
    /// How high the window is, and whether what is painted now stays in it.
    high: i32,
    sticking: bool,
    /// The box that is scrolled by itself that is painted now.
    area: Option<usize>,
    /// What there was around one that has just begun.
    opened: Option<Opened>,
}

/// What holds again when a box that is scrolled by itself has ended.
#[derive(Debug, Clone, Copy)]
struct Opened {
    area: usize,
    around: Option<usize>,
    whole: PxRect,
    sticking: bool,
    low: i32,
    presses: usize,
    paint: usize,
}

/// A box that is painted after what is around it, by its layer.
type Late<'f, 'b> = Vec<(i32, &'f Frag<'b>, Inside)>;

impl<'a> Painter<'a> {
    /// Paints something, after saying what cuts it off when that is new.
    fn push(&mut self, paint: Paint, inside: &Inside) {
        if self.layout.paints.len() + 1 >= MAX_ITEMS {
            return;
        }
        let cut = Cut {
            rect: inside.cut,
            round: inside.round,
        };
        if self.cut != cut {
            self.cut = cut;
            self.say_cut(cut);
        }
        self.layout.paints.push(paint);
    }

    fn say_cut(&mut self, cut: Cut) {
        let none = cut.rect == self.whole && cut.round.is_none();
        self.layout.paints.push(Paint::Cut((!none).then_some(cut)));
    }

    /// Room for a page of its own, inside the edges of its `<iframe>`.
    fn framed(&mut self, key: u32, look: &Look, rect: PxRect, inside: &Inside) {
        let edge = |n: usize| look.border[n] + look.padding[n].of(rect.w).clamp(0, rect.w);
        let place = PxRect::new(
            rect.x + edge(3),
            rect.y + edge(0),
            (rect.w - edge(1) - edge(3)).max(0),
            (rect.h - edge(0) - edge(2)).max(0),
        );
        let which = self.layout.frames.len();
        self.layout.frames.push(crate::layout::Framed {
            key,
            place,
            layout: None,
            behind: None,
            down: 0,
        });
        self.push(Paint::Frame { rect: place, which }, inside);
    }

    /// The picture of an `<img>`, inside its edges.
    #[inline(never)]
    fn picture(&mut self, frag: &Frag<'_>, rect: PxRect, inside: &Inside) {
        let (Some(at), Some(look)) = (frag.at, &frag.look) else {
            return;
        };
        let el = self.dom.nodes[at].el;
        let drawing = self.drawings.get(&at).cloned();
        if el.tag == "iframe" {
            return self.framed(el.key, look, rect, inside);
        }
        if el.tag == "img" && super::pictures::waits(el) && self.layout.waiting.len() < 4000 {
            let window = (self.maker.window.wide, self.maker.window.high);
            let el = chosen(self.dom, at, window);
            let source = source(el, window).filter(|s| self.pictures.is_here(s).is_none());
            if let Some(source) = source {
                self.layout.waiting.push((rect.y, source.to_string()));
            }
        }
        if (!matches!(el.tag.as_str(), "img" | "canvas" | "video")
            && !super::pictures::is_pictured(el)
            && drawing.is_none())
            || inside.fade <= 0.0
        {
            return;
        }
        let edge = |n: usize| look.border[n] + look.padding[n].of(rect.w).clamp(0, rect.w);
        let shown = PxRect::new(
            rect.x + edge(3),
            rect.y + edge(0),
            rect.w - edge(1) - edge(3),
            rect.h - edge(0) - edge(2),
        );
        if shown.w <= 0 || shown.h <= 0 {
            return;
        }
        let pix = match &drawing {
            // Drawn at the size it is seen, while there is room for more.
            Some(look) if self.drawn < MOST_DRAWN => {
                let size = (shown.w as f32, shown.h as f32);
                let read = drawing::read(self.maker, at, look, size);
                read.draw(shown.w, shown.h, &mut self.work).map(Rc::new)
            }
            Some(_) => None,
            None => {
                let window = (self.maker.window.wide, self.maker.window.high);
                source(chosen(self.dom, at, window), window).and_then(|s| self.pictures.have(s))
            }
        };
        let Some(pix) = pix else {
            return;
        };
        if drawing.is_some() {
            self.drawn += pix.px.len();
        }
        let which = self.picture_number(pix);
        // Cut to the round corners of the box, as its ground is.
        let mut cut = *inside;
        let round = rounded(look, rect);
        if round.most() > 0 {
            let (inner, round) = within(rect, round, look);
            cut.round = Some((inner, round));
            cut.cut = cross(cut.cut, inner);
        }
        // Kept in its shape, it is larger than the box and cut, or smaller and in the middle.
        let mut drawn = shown;
        if look.fit != Fit::Stretch {
            let (pw, ph) = {
                let pix = &self.layout.pictures[which];
                (i64::from(pix.w.max(1)), i64::from(pix.h.max(1)))
            };
            let (w, h) = (i64::from(shown.w), i64::from(shown.h));
            let wider = w * ph > h * pw;
            let by_width = wider == (look.fit == Fit::Cover);
            let (dw, dh) = if by_width {
                (w, w * ph / pw)
            } else {
                (h * pw / ph, h)
            };
            let fit = |v: i64| v.clamp(1, 100_000) as i32;
            let (x, y) = match look.object_at {
                Some([x, y]) => (x.of(shown.w, fit(dw)), y.of(shown.h, fit(dh))),
                None => ((shown.w - fit(dw)) / 2, (shown.h - fit(dh)) / 2),
            };
            drawn = PxRect::new(shown.x + x, shown.y + y, fit(dw), fit(dh));
            cut.cut = cross(cut.cut, shown);
        }
        let seen = (inside.fade.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        self.push(
            Paint::Picture {
                rect: drawn,
                which,
                seen,
            },
            &cut,
        );
    }

    fn panel(&mut self, look: &Look, rect: PxRect, inside: &Inside) {
        if look.masked {
            self.through(look, rect, inside);
            return;
        }
        if look.in_words {
            return;
        }
        let ink = |i: Ink| {
            let i = i.faded(inside.fade);
            (color(i), i.a)
        };
        if let Some(filters) = &look.behind {
            let paint = Paint::Behind {
                rect,
                round: rounded(look, rect),
                filters: filters.clone(),
            };
            self.push(paint, inside);
        }
        let lines = look.border != [0; 4] && look.border_ink.iter().any(|i| i.a > 0);
        let filled = look.paper.a > 0;
        let round = rounded(look, rect);
        // The first is on top of the others.
        for shade in look.shades.iter().rev().filter(|s| !s.inside) {
            let (more, by) = (shade.more, shade.by);
            let moved = PxRect::new(
                rect.x + by.0 - more,
                rect.y + by.1 - more,
                rect.w + 2 * more,
                rect.h + 2 * more,
            );
            let soft = shade.blur;
            let wide = PxRect::new(
                moved.x - soft,
                moved.y - soft,
                moved.w + 2 * soft,
                moved.h + 2 * soft,
            );
            let seen = cross(wide, inside.cut);
            if rect.w > 0 && rect.h > 0 && seen.w > 0 && seen.h > 0 {
                let paint = Paint::Shade {
                    rect: moved,
                    round: round.each(|r| r + more),
                    blur: soft,
                    ink: ink(shade.ink),
                    of: (rect, round),
                    inside: false,
                };
                self.push(paint, inside);
            }
        }
        let seen = cross(rect, inside.cut);
        if seen.w == 0 || seen.h == 0 {
            return;
        }
        // The edge a field has by itself is drawn thinner than the room it takes.
        const PLAIN: [Ink; 2] = [
            Ink::rgba(0x76, 0x76, 0x76, 255),
            Ink::rgba(0xc9, 0xc9, 0xc9, 255),
        ];
        let is_plain = look.control
            && look.border == [2; 4]
            && PLAIN.iter().any(|p| look.border_ink == [*p; 4]);
        let mut paint = Paint::Box {
            rect,
            round,
            fill: ink(look.paper),
            border: if is_plain { [1; 4] } else { look.border },
            lines: look.border_ink.map(ink),
            strokes: if is_plain {
                [Stroke::Solid; 4]
            } else {
                look.strokes
            },
        };
        let last = look.seen_in.last().copied().unwrap_or(BoxPart::Border);
        if look.blends.is_empty() && last == BoxPart::Border {
            if filled || lines {
                self.push(paint, inside);
            }
            return;
        }
        // The colour, the blends and pictures over it, and the lines over them all.
        if filled {
            let (rect, round) = part_of(look, rect, round, last);
            self.push(
                Paint::Box {
                    rect,
                    round,
                    fill: ink(look.paper),
                    border: [0; 4],
                    lines: [ink(Ink::NONE); 4],
                    strokes: [Stroke::Solid; 4],
                },
                inside,
            );
        }
        for n in (0..look.blends.len()).rev() {
            self.ground_layer(look, n, (rect, round), inside, None);
        }
        if lines {
            if let Paint::Box { fill, .. } = &mut paint {
                fill.1 = 0;
            }
            self.push(paint, inside);
        }
    }

    /// The colour of a box, seen only where the picture it is painted through is.
    #[inline(never)]
    fn through(&mut self, look: &Look, rect: PxRect, inside: &Inside) {
        let Some(mask) = &look.mask else {
            return;
        };
        if look.paper.a == 0 {
            return;
        }
        let mut own = look.clone();
        own.blends.clone_from(&mask.layers);
        own.sizes.clone_from(&mask.sizes);
        own.places.clone_from(&mask.places);
        own.again.clone_from(&mask.again);
        // Counted from the edges of all of the box.
        (own.begins_in, own.seen_in) = (vec![BoxPart::Border], Vec::new());
        let round = rounded(look, rect);
        for n in 0..own.blends.len() {
            if own.blends[n].picture.is_some() {
                self.ground_layer(&own, n, (rect, round), inside, Some(look.paper));
            }
        }
    }

    /// One of the blends and pictures behind what a box holds; with `tint` only the form
    /// of a picture, in that colour.
    #[inline(never)]
    fn ground_layer(
        &mut self,
        look: &Look,
        n: usize,
        (rect, round): (PxRect, Round),
        inside: &Inside,
        tint: Option<Ink>,
    ) {
        fn nth<T: Clone>(all: &[T], n: usize) -> Option<T> {
            all.get(n % all.len().max(1)).cloned()
        }
        let layer = &look.blends[n];
        if layer.is_none() {
            return;
        }
        let begins_in = nth(&look.begins_in, n).unwrap_or(BoxPart::Padding);
        let seen_in = nth(&look.seen_in, n).unwrap_or(BoxPart::Border);
        let (room, _) = part_of(look, rect, round, begins_in);
        let (area, area_round) = part_of(look, rect, round, seen_in);
        if area.w <= 0 || area.h <= 0 {
            return;
        }
        let pix = match &layer.picture {
            Some(source) => match self.pictures.get(source) {
                Some(pix) => Some(pix),
                None => return,
            },
            None => None,
        };
        // How large it is by itself, and so its shape.
        let own = pix.as_ref().map(|p| {
            let wide = p.wide.max(1);
            (
                wide as f32,
                (p.h as f32 * wide as f32 / p.w.max(1) as f32).max(1.0),
            )
        });
        let (rw, rh) = (room.w as f32, room.h as f32);
        let again = nth(&look.again, n).unwrap_or([Again::On; 2]);
        let (mut w, mut h) = match (nth(&look.sizes, n), own) {
            (Some(how @ (Spread::Cover | Spread::Contain)), Some((ow, oh))) => {
                let (x, y) = (rw / ow, rh / oh);
                let by = if (x > y) == (how == Spread::Cover) {
                    x
                } else {
                    y
                };
                (ow * by, oh * by)
            }
            (Some(Spread::Said([a, b])), _) => {
                let said =
                    |len: &Len, room: f32| (!len.is_auto()).then(|| len.exact(room).max(0.0));
                match (said(&a, rw), said(&b, rh), own) {
                    (Some(w), Some(h), _) => (w, h),
                    (Some(w), None, Some((ow, oh))) => (w, w * oh / ow),
                    (None, Some(h), Some((ow, oh))) => (h * ow / oh, h),
                    (Some(w), None, None) => (w, rh),
                    (None, Some(h), None) => (rw, h),
                    (None, None, own) => own.unwrap_or((rw, rh)),
                }
            }
            (_, own) => own.unwrap_or((rw, rh)),
        };
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        // Rounded to a whole number of them, the other side follows where nobody said it.
        let free = |side: usize| match nth(&look.sizes, n) {
            Some(Spread::Said(said)) => said[side].is_auto(),
            None => true,
            _ => false,
        };
        let fit = |size: f32, room: f32| room / super::value::round(room / size).max(1) as f32;
        let shape = h / w;
        if again[0] == Again::Round && rw > 0.0 {
            w = fit(w, rw);
            if free(1) && own.is_some() && again[1] != Again::Round {
                h = w * shape;
            }
        }
        if again[1] == Again::Round && rh > 0.0 {
            h = fit(h, rh);
            if free(0) && own.is_some() && again[0] != Again::Round {
                w = h / shape;
            }
        }
        let size = [w, h].map(|v| super::value::round(v).clamp(1, 60_000));
        let place = nth(&look.places, n).unwrap_or_default();
        let mut whole = area;
        let (mut begins, mut step) = ([0; 2], size);
        for side in 0..2 {
            let (room_at, room_size) = [(room.x, room.w), (room.y, room.h)][side];
            let mut at = room_at + place[side].of(room_size, size[side]);
            let mut once = again[side] == Again::Once;
            if again[side] == Again::Space {
                let many = room_size / size[side];
                if many >= 2 {
                    at = room_at;
                    step[side] = size[side] + (room_size - many * size[side]) / (many - 1);
                } else {
                    once = true;
                }
            }
            let (from, long) = match side {
                0 => (&mut whole.x, &mut whole.w),
                _ => (&mut whole.y, &mut whole.h),
            };
            if once {
                let end = (at + size[side]).min(*from + *long);
                let start = at.max(*from);
                begins[side] = at - start;
                (*from, *long) = (start, end - start);
                step[side] = size[side].max(1);
            } else {
                begins[side] = -(*from - at).rem_euclid(step[side]);
            }
        }
        if whole.w <= 0 || whole.h <= 0 {
            return;
        }
        // Cut to the round corners of the box, as its ground is.
        let mut cut = *inside;
        if area_round.most() > 0 && (pix.is_some() || whole != area) {
            cut.round = Some((area, area_round));
            cut.cut = cross(cut.cut, area);
        }
        if let Some(pix) = pix {
            let which = self.picture_number(pix);
            let paint = Paint::Tiles {
                rect: whole,
                which,
                size: (size[0], size[1]),
                step: (step[0], step[1]),
                begins: (begins[0], begins[1]),
                seen: match tint {
                    Some(ink) => ink.faded(inside.fade).a,
                    None => (inside.fade.clamp(0.0, 1.0) * 255.0) as u8,
                },
                tint: tint.map(color),
            };
            self.push(paint, &cut);
            return;
        }
        let piece = PxRect::new(0, 0, size[0], size[1]);
        let (run, stops) = layer.laid(piece, |i| i.faded(inside.fade));
        let paint = Paint::Blend {
            rect: whole,
            round: if whole == area {
                area_round
            } else {
                Round::default()
            },
            run,
            stops,
            repeats: layer.repeats,
            piece: (step[0], step[1]),
            begins: (begins[0], begins[1]),
        };
        self.push(paint, &cut);
    }

    /// The number of a picture among those of the layout.
    fn picture_number(&mut self, pix: Rc<Pix>) -> usize {
        let all = &mut self.layout.pictures;
        let known = all.iter().position(|p| Rc::ptr_eq(p, &pix));
        known.unwrap_or_else(|| {
            all.push(pix);
            all.len() - 1
        })
    }

    /// The shadows along the inside of a box, over its ground.
    fn hollow(&mut self, look: &Look, rect: PxRect, inside: &Inside) {
        let (rect, round) = within(rect, rounded(look, rect), look);
        if rect.w <= 0 || rect.h <= 0 || look.masked {
            return;
        }
        for shade in look.shades.iter().rev().filter(|s| s.inside) {
            let (more, by) = (shade.more, shade.by);
            let ink = shade.ink.faded(inside.fade);
            let paint = Paint::Shade {
                rect: PxRect::new(
                    rect.x + by.0 + more,
                    rect.y + by.1 + more,
                    (rect.w - 2 * more).max(0),
                    (rect.h - 2 * more).max(0),
                ),
                round: round.each(|r| r - more),
                blur: shade.blur,
                ink: (color(ink), ink.a),
                of: (rect, round),
                inside: true,
            };
            self.push(paint, inside);
        }
    }

    /// The box that words at `at` are to show, the innermost.
    fn behind_words(&self, at: (i32, i32)) -> Option<(PxRect, Rc<Look>)> {
        let mut all = self.seen_in.iter().rev();
        all.find(|(rect, _)| rect.contains(at.0, at.1 - 2)).cloned()
    }

    /// Words with the colours of the box they are to show, a letter at a time.
    fn shown_through(
        &mut self,
        text: &str,
        (x, base): (i32, i32),
        look: &Look,
        (ground, over): (PxRect, &Look),
        inside: &Inside,
    ) {
        let mut from = 0;
        let many = text.len() > 400;
        for (at, c) in text.char_indices() {
            let end = at + c.len_utf8();
            if !(many && end < text.len()) {
                let part = &text[from..end];
                let left = super::boxes::whole(super::boxes::wide(&text[..from], look));
                let wide = super::boxes::whole(super::boxes::wide(part, look));
                let middle = (
                    x + left + wide / 2 - ground.x,
                    base - look.size() as i32 / 3 - ground.y,
                );
                let ink = over.blends.iter().rev().fold(over.paper, |under, blend| {
                    let ink = blend.at(PxRect::new(0, 0, ground.w, ground.h), middle);
                    ink.over(under)
                });
                let ink = ink.over(inside.behind);
                let ink = ink.faded(inside.fade * look.faint).over(inside.through);
                self.push(
                    Paint::Text {
                        x: x + left,
                        baseline: base,
                        text: part.to_string(),
                        px: look.size(),
                        bold: look.bold,
                        face: face_of(look),
                        own: look.own.clone(),
                        color: color(ink),
                        underline: look.underline,
                        width: wide,
                        tracking: look.tracking(),
                        fine: look.fine(),
                    },
                    inside,
                );
                from = end;
            }
        }
    }

    /// The line round a box that takes no room.
    fn outline(&mut self, look: &Look, rect: PxRect, inside: &Inside) {
        let Some((wide, own, stroke)) = look.outline.filter(|o| o.0 > 0 && o.1.a > 0) else {
            return;
        };
        let by = wide + look.outline_off;
        let around = PxRect::new(rect.x - by, rect.y - by, rect.w + 2 * by, rect.h + 2 * by);
        let own = own.faded(inside.fade);
        self.push(
            Paint::Box {
                rect: around,
                round: rounded(look, rect).each(|r| r + by),
                fill: (color(own), 0),
                border: [wide; 4],
                lines: [(color(own), own.a); 4],
                strokes: [stroke; 4],
            },
            inside,
        );
    }

    /// How far the area at `at` is scrolled: as before, or so that the caret is seen.
    fn scrolled(&self, at: usize, frag: &Frag<'_>) -> i32 {
        let fields = self.maker.fields;
        let most = (frag.filled - frag.h).max(0);
        let held = fields.scroll.borrow().get(&at).map_or(0, |s| s.0);
        let mut offset = held.min(most);
        if fields.follow
            && fields.focus.is_some_and(|f| f.0 == at)
            && let Some((top, high)) = caret_in(frag, 0)
        {
            offset = offset
                .min(top - 3)
                .max(top + high + 3 - frag.h)
                .clamp(0, most);
        }
        fields.scroll.borrow_mut().insert(at, (offset, most));
        offset
    }

    /// A field that can be used, at `rect`.
    fn pressable(&mut self, at: usize, rect: PxRect, cut: PxRect) {
        let el = self.dom.nodes[at].el;
        let kind = match fields::control(el) {
            // Its choices are pressed, one by one.
            _ if fields::is_list(el) => return,
            Some(kind) => kind,
            None => match fields::list_of(self.dom, at) {
                Some(list) if !fields::disabled(self.dom, list) => Control::Plain,
                _ => return,
            },
        };
        let rect = cross(rect, cut);
        let full = self.layout.interactive.len() >= MAX_INTERACTIVE;
        if rect.w <= 0 || rect.h <= 0 || full || fields::disabled(self.dom, at) {
            return;
        }
        let id = at.to_string();
        let action = match kind {
            Control::Line(_) | Control::Area => Action::TextInput { id },
            Control::Slide | Control::Colour => Action::Button { id },
            Control::Tick | Control::Radio => Action::Checkbox { id },
            Control::Hidden => return,
            _ => Action::Button { id },
        };
        self.layout.interactive.push(Interactive { rect, action });
        self.order.push(at);
    }

    /// The tick in a box, the dot of a radio button, the wedge of a choice.
    fn chosen(&mut self, at: Option<usize>, look: &Look, rect: PxRect, inside: &Inside) {
        let Some(at) = at else {
            return;
        };
        let look_is_bare = look.bare;
        let fill = |painter: &mut Self, r: PxRect, round: i32, ink: Color| {
            painter.push(
                Paint::Box {
                    rect: r,
                    round: Round::of([round; 4]),
                    fill: (ink, 255),
                    border: [0; 4],
                    lines: [(ink, 0); 4],
                    strokes: [Stroke::Solid; 4],
                },
                inside,
            );
        };
        let fields = self.maker.fields;
        let kind = fields::control(self.dom.nodes[at].el);
        let off = || fields::disabled(self.dom, at);
        let ticked = || fields.is_ticked(self.dom, at);
        let white = Color::rgb(255, 255, 255);
        let blue = match (off(), look.accent) {
            (true, _) => Color::rgb(160, 160, 160),
            (_, Some(ink)) if ink.a > 0 => color(ink),
            (_, Some(_)) => color(look.ink),
            _ => Color::rgb(11, 87, 208),
        };
        let line_of = |rect: PxRect, high: i32| {
            PxRect::new(rect.x, rect.y + (rect.h - high) / 2, rect.w, high)
        };
        let grey = Color::rgb(222, 222, 222);
        let el = self.dom.nodes[at].el;
        if matches!(el.tag.as_str(), "progress" | "meter") {
            let said = |name: &str, or: f32| {
                let v = el.attr(name).and_then(|v| v.trim().parse::<f32>().ok());
                v.filter(|v| v.is_finite()).unwrap_or(or)
            };
            let least = if el.tag == "meter" {
                said("min", 0.0)
            } else {
                0.0
            };
            let most = said("max", 1.0).max(least + 1e-6);
            let part = ((said("value", least) - least) / (most - least)).clamp(0.0, 1.0);
            let line = line_of(rect, rect.h.min(8.max(rect.h / 2)));
            // Where the page has its own ground and edges for it, only how far it has come.
            let line = match look_is_bare {
                true => PxRect::new(
                    rect.x + look.border[3],
                    rect.y + look.border[0],
                    rect.w - look.border[1] - look.border[3],
                    rect.h - look.border[0] - look.border[2],
                ),
                false => line,
            };
            if !look_is_bare {
                fill(self, line, line.h / 2, grey);
            }
            let own = PxRect {
                w: super::value::round(line.w as f32 * part),
                ..line
            };
            let ink = if el.tag == "meter" {
                Color::rgb(16, 124, 16)
            } else {
                blue
            };
            if own.w > 0 {
                let round = if look_is_bare {
                    0
                } else {
                    own.h.min(own.w) / 2
                };
                fill(self, own, round, ink);
            }
            return;
        }
        match kind {
            Some(Control::Slide) if !look_is_bare => {
                let part = fields.slid(self.dom, at);
                let line = line_of(rect, 6.min(rect.h));
                fill(self, line, line.h / 2, grey);
                let knob = 16.min(rect.h).min(rect.w);
                let far = super::value::round((rect.w - knob) as f32 * part);
                let own = PxRect {
                    w: far + knob / 2,
                    ..line
                };
                fill(self, own, line.h / 2, blue);
                let knob = PxRect::new(rect.x + far, rect.y + (rect.h - knob) / 2, knob, knob);
                fill(self, knob, knob.h / 2, blue);
            }
            Some(Control::Colour) => {
                let said = fields.text(self.dom, at);
                let ink = super::value::ink(&said, Ink::BLACK).unwrap_or(Ink::BLACK);
                let inner = |n: usize| look.border[n] + look.padding[n].of(rect.w);
                let own = PxRect::new(
                    rect.x + inner(3),
                    rect.y + inner(0).min(rect.h / 3),
                    rect.w - inner(1) - inner(3),
                    rect.h - inner(0).min(rect.h / 3) - inner(2).min(rect.h / 3),
                );
                fill(self, own, 1, color(ink));
            }
            Some(Control::Tick | Control::Radio) if !look_is_bare => {
                // A square no larger than it looks well, in the middle of its box.
                let side = rect.w.min(rect.h).min(20);
                if side < 8 {
                    return;
                }
                let square = PxRect::new(
                    rect.x + (rect.w - side) / 2,
                    rect.y + (rect.h - side) / 2,
                    side,
                    side,
                );
                let part = |by: i32| {
                    PxRect::new(square.x + by, square.y + by, side - 2 * by, side - 2 * by)
                };
                let edge = match off() {
                    true => Color::rgb(190, 190, 190),
                    false => Color::rgb(118, 118, 118),
                };
                let inside_of = match off() {
                    true => Color::rgb(244, 244, 244),
                    false => white,
                };
                let round = if kind == Some(Control::Radio) {
                    side / 2
                } else {
                    2
                };
                fill(self, square, round, if ticked() { blue } else { edge });
                if kind == Some(Control::Radio) {
                    fill(self, part(if ticked() { 2 } else { 1 }), round, inside_of);
                    if ticked() {
                        fill(self, part(4), round, blue);
                    }
                    return;
                }
                if !ticked() {
                    fill(self, part(1), 1, inside_of);
                    return;
                }
                // Two strokes, of small squares.
                let dot = (side / 7).max(1);
                let step = |n: i32| n * side / 12;
                let along = [
                    (2, 6),
                    (3, 7),
                    (4, 8),
                    (5, 7),
                    (6, 6),
                    (7, 5),
                    (8, 4),
                    (9, 3),
                ];
                for (x, y) in along {
                    let r = PxRect::new(square.x + step(x), square.y + step(y), dot + 1, dot + 1);
                    fill(self, r, 0, white);
                }
            }
            Some(Control::Choice)
                if rect.w >= 16 && !look_is_bare && !fields::is_list(self.dom.nodes[at].el) =>
            {
                let (x, y) = (rect.x + rect.w - 13, rect.y + rect.h / 2 - 2);
                for row in 0..4 {
                    let r = PxRect::new(x + row, y + row, 8 - 2 * row, 1);
                    fill(self, r, 0, Color::rgb(60, 60, 60));
                }
            }
            _ => {}
        }
    }

    /// The words that lead somewhere, or that name a field.
    fn link(&mut self, at: usize, rect: PxRect, cut: PxRect) {
        let el = self.dom.nodes[at].el;
        let action = if el.tag == "label" {
            let named = match self.named {
                Some((label, named)) if label == at => named,
                _ => fields::labelled(self.dom, at),
            };
            self.named = Some((at, named));
            let Some(named) = named else {
                return;
            };
            Action::Button {
                id: format!("label:{named}"),
            }
        } else if let Some(href) = el.attr("href") {
            Action::Link {
                href: href.to_string(),
            }
        } else {
            return;
        };
        let rect = cross(rect, cut);
        if rect.w <= 0 || rect.h <= 0 || self.layout.interactive.len() >= MAX_INTERACTIVE {
            return;
        }
        // Words of one link on one line are one place to click.
        if let Some(last) = self.layout.interactive.last_mut()
            && last.action == action
            && last.rect.y == rect.y
            && last.rect.h == rect.h
            && rect.x >= last.rect.x
            && rect.x <= last.rect.x + last.rect.w + 12
        {
            last.rect.w = (rect.x + rect.w - last.rect.x).max(last.rect.w);
            return;
        }
        self.layout.interactive.push(Interactive { rect, action });
        self.order.push(at);
    }

    fn name(&mut self, at: usize, y: i32) {
        let el = self.dom.nodes[at].el;
        let name = el.attr("id");
        let name = name.or_else(|| el.attr("name").filter(|_| el.tag == "a"));
        if let Some(name) = name
            && self.layout.anchors.len() < MAX_INTERACTIVE
        {
            self.layout.anchors.push((name.to_string(), y));
        }
    }

    /// Paints a box that others are layered by, and all that is in it. What is to be behind
    /// more than this box is left in `under`, if there is such a box around it.
    fn stack<'f, 'b>(
        &mut self,
        frag: &'f Frag<'b>,
        inside: Inside,
        linked: bool,
        under: Option<&mut Late<'f, 'b>>,
    ) {
        self.depth += 1;
        if self.depth > super::flow::DEEPEST {
            self.depth -= 1;
            return;
        }
        let clear = frag.look.as_ref().is_some_and(|l| l.opacity <= 0.0);
        let clear = clear.then_some(self.layout.paints.len());
        let stuck = self.begin_stuck(frag, &inside);
        let turned = self.begin_turn(frag, &inside);
        let mut inside = inside;
        if turned.is_some() {
            // What cuts it off cuts all of it, turned.
            (inside.cut, inside.round) = (self.whole, None);
        }
        let mut late: Late<'f, 'b> = Vec::new();
        let before = self.ground.take();
        let around = self.opened.take();
        self.own(frag, inside, linked, &mut late, Part::All);
        let opened = self.opened.take();
        let ground = core::mem::replace(&mut self.ground, before);
        late.sort_by_key(|l| (l.0, l.1.order));
        let over = late.split_off(late.partition_point(|l| l.0 < 0));
        for (_, frag, inside) in over {
            self.stack(frag, inside, linked, Some(&mut late));
        }
        let holds = frag.look.as_ref().is_none_or(|l| {
            let own = l.layer.is_some() || l.opacity < 1.0 || l.is_shifted() || l.is_finished();
            own || opened.is_some() || l.position == Position::Fixed
        });
        match under {
            Some(under) if !holds => under.append(&mut late),
            _ if late.is_empty() => {}
            _ => self.beneath(late, ground, linked),
        }
        if let Some(opened) = opened {
            self.end_area(&opened);
        }
        self.opened = around;
        if let Some(turned) = turned {
            self.end_turn(turned);
        }
        if let Some(stuck) = stuck {
            self.end_stuck(stuck);
        }
        if let Some(at) = clear {
            self.unpaint(at);
        }
        self.depth -= 1;
    }

    /// Puts what has been painted since `end` before what was painted since `at`.
    fn lead(&mut self, end: usize, at: usize) {
        let more = self.layout.paints.len() - end;
        self.layout.paints[at..].rotate_right(more);
        for s in &mut self.layout.stuck {
            if s.paints.0 >= end {
                s.paints = (s.paints.0 - (end - at), s.paints.1 - (end - at));
            } else if s.paints.0 >= at {
                s.paints = (s.paints.0 + more, s.paints.1 + more);
            }
        }
        for a in &mut self.layout.areas {
            if a.paint >= end {
                a.paint -= end - at;
            } else if a.paint >= at {
                a.paint += more;
            }
        }
    }

    /// No such cut: whatever is painted next says its own.
    fn forget_cut(&mut self) {
        self.cut = Cut {
            rect: PxRect::new(0, 0, -1, -1),
            round: None,
        };
    }

    /// Begins what is turned as one: where its paints, its places and what can be pressed
    /// in it begin.
    #[inline(never)]
    fn begin_turn(&mut self, frag: &Frag<'_>, inside: &Inside) -> Option<[usize; 4]> {
        let look = frag.look.as_ref().filter(|l| l.is_finished());
        let finish = look.and_then(|l| l.finish.as_ref());
        if frag.turn.is_none() && finish.is_none() {
            return None;
        }
        let even = ([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], (0, 0));
        let (m, origin) = frag.turn.unwrap_or(even);
        let part = |v: f32| (v * 65_536.0).clamp(-2e9, 2e9) as i32;
        let turn = Turn {
            by: [part(m[0]), part(m[1]), part(m[2]), part(m[3])],
            origin: (
                inside.x + frag.x + frag.moved.0 + origin.0,
                inside.y + frag.y + frag.moved.1 + origin.1,
            ),
            moved: (
                super::value::round(m[4] * 256.0),
                super::value::round(m[5] * 256.0),
            ),
            rect: PxRect::default(),
            many: 0,
            finish: finish.map(|f| f.laid((frag.w, frag.h))),
            corner: (
                inside.x + frag.x + frag.moved.0,
                inside.y + frag.y + frag.moved.1,
            ),
        };
        let before = self.layout.paints.len();
        self.push(Paint::Turn(turn), inside);
        let after = self.layout.paints.len();
        self.forget_cut();
        let l = &self.layout;
        (after > before).then_some([
            after - 1,
            l.places.len(),
            l.interactive.len(),
            l.areas.len(),
        ])
    }

    fn end_turn(&mut self, [at, places, presses, areas]: [usize; 4]) {
        self.forget_cut();
        let l = &mut self.layout;
        let (before, inside) = l.paints.split_at_mut(at + 1);
        let Some(Paint::Turn(turn)) = before.last_mut() else {
            return;
        };
        turn.many = inside.len();
        let mut deep = 0;
        let mut round: Option<PxRect> = None;
        for paint in inside.iter() {
            // What is turned in it has told where all of it is.
            if deep > 0 {
                deep -= 1;
                continue;
            }
            match paint {
                Paint::Turn(turn) => deep = turn.many,
                Paint::Area(view) => deep = view.many,
                _ => {}
            }
            if let Some(b) = paint.bounds() {
                let a = round.unwrap_or(b);
                let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                let (right, low) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
                round = Some(PxRect::new(x, y, right - x, low - y));
            }
        }
        turn.rect = round.unwrap_or_default();
        if let Some(done) = turn.finish.as_ref().filter(|_| round.is_some()) {
            let [left, up, right, down] = done.reach();
            let r = &mut turn.rect;
            *r = PxRect::new(r.x - left, r.y - up, r.w + left + right, r.h + up + down);
        }
        let turn = turn.clone();
        let to = |r: PxRect| Turn::around(r, |p| Some(turn.to(p)));
        for (key, r) in &mut l.places[places..] {
            // Further out it is only turned again.
            if !l.sizes.iter().any(|s| s.0 == *key) {
                l.sizes.push((*key, (r.w, r.h)));
            }
            *r = to(*r);
        }
        for a in &mut l.areas[areas..] {
            if a.within.is_none_or(|w| w < areas) && a.turn.is_none() {
                a.turn = Some(turn.clone());
            }
        }
        for press in &mut l.interactive[presses..] {
            press.rect = to(press.rect);
        }
    }

    /// Where the name in the upper line of a box stands in it, and how wide it is.
    fn name_of(&self, frag: &Frag<'_>, look: &Look) -> Option<(i32, i32)> {
        if look.framed != Framed::Box {
            return None;
        }
        let name = |f: &&Frag<'_>| f.look.as_ref().is_some_and(|l| l.framed == Framed::Name);
        frag.kids.iter().find(name).map(|n| (n.x, n.w))
    }

    /// A box whose upper line is open from `x` and so `wide` on.
    fn open_panel(&mut self, look: &Look, rect: PxRect, (x, wide): (i32, i32), inside: &Inside) {
        let sides = [(0, x), (x + wide, rect.w - x - wide)];
        for (x, wide) in sides {
            // The whole box each time, as far as this side of the name goes.
            let own = PxRect::new(rect.x + x, rect.y - 400, wide, rect.h + 800);
            let part = Inside {
                cut: cross(inside.cut, own),
                ..*inside
            };
            self.panel(look, rect, &part);
        }
        // Under the name it has the two sides' ground, and its foot.
        let mut rest = look.clone();
        rest.border[0] = 0;
        let own = PxRect::new(rect.x + x, rect.y - 400, wide, rect.h + 800);
        let part = Inside {
            cut: cross(inside.cut, own),
            ..*inside
        };
        self.panel(&rest, rect, &part);
    }

    /// The line under words, over them or through them, when it is not as is usual.
    fn rules(&mut self, look: &Look, at: (i32, i32), wide: i32, ink: Color, inside: &Inside) {
        let usual = Rule::default();
        let rule = look.rule.as_deref().unwrap_or(&usual);
        let (raised, px) = rule.of.unwrap_or((look.raised, look.px));
        let px = super::value::round(px);
        let at = (at.0, at.1 + look.raised - raised);
        let thick = match rule.thick {
            Some(v) => super::value::round(v).max(1),
            None => super::value::round(px as f32 / 16.0).max(1),
        };
        let ink = match rule.ink {
            Some(own) => color(
                own.over(inside.behind)
                    .faded(inside.fade * look.faint)
                    .over(inside.through),
            ),
            None => ink,
        };
        let (x, base) = at;
        let under = base + rule.off.map_or(1 + thick.max(px / 14), super::value::round);
        let places = [
            (look.underline, under),
            (look.struck, base - px * 3 / 10),
            (rule.over, base - px),
        ];
        for (_, y) in places.into_iter().filter(|p| p.0) {
            let mut line = |x: i32, y: i32, w: i32, h: i32, round: i32| {
                let paint = Paint::Box {
                    rect: PxRect::new(x, y, w, h),
                    round: Round::of([round; 4]),
                    fill: (ink, 255),
                    border: [0; 4],
                    lines: [(ink, 0); 4],
                    strokes: [Stroke::Solid; 4],
                };
                self.push(paint, inside);
            };
            match rule.how {
                Drawn::Solid => line(x, y, wide, thick, 0),
                Drawn::Double => {
                    line(x, y, wide, thick, 0);
                    line(x, y + 2 * thick, wide, thick, 0);
                }
                Drawn::Dotted | Drawn::Dashed => {
                    let (own, round) = match rule.how {
                        Drawn::Dotted => (thick, if thick > 2 { thick / 2 } else { 0 }),
                        _ => (3 * thick, 0),
                    };
                    let step = if rule.how == Drawn::Dotted {
                        2 * own
                    } else {
                        5 * thick
                    };
                    // They stand at the same places whatever words they are under.
                    let first = x.div_euclid(step) * step;
                    for n in 0..(wide / step + 2).min(400) {
                        let from = (first + n * step).max(x);
                        let to = (first + n * step + own).min(x + wide);
                        if to > from {
                            line(from, y, to - from, thick, round);
                        }
                    }
                }
                Drawn::Wavy => {
                    // Up and down in steps of one pixel.
                    let high = (thick + 1).max(2);
                    let long = 4 * high;
                    for n in 0..wide.min(2000) {
                        let at = (x + n).rem_euclid(long);
                        let up = if at < long / 2 { at } else { long - at };
                        line(x + n, y + up * high / (long / 2), 1, thick, 0);
                    }
                }
            }
        }
    }

    /// Whether a box may be scrolled by itself.
    fn scrolls(&self, frag: &Frag<'_>) -> bool {
        let by_hand = |l: &Rc<Look>| l.cut && l.scrolls != [false; 2];
        frag.look.as_ref().is_some_and(by_hand)
            || frag
                .at
                .is_some_and(|at| self.maker.fields.rolled.contains_key(&at))
    }

    /// Begins what is scrolled by itself in a box, if more is in it than is seen: what
    /// holds inside it.
    #[inline(never)]
    fn begin_area(&mut self, frag: &Frag<'_>, look: &Look, inside: &mut Inside) {
        let Some(at) = frag.at else {
            return;
        };
        let held = self.maker.fields.rolled.get(&at).copied();
        let gone = held.unwrap_or_default();
        // An area to write in has its own way.
        if self.dom.nodes[at].el.tag == "textarea" {
            return;
        }
        if !look.cut || (look.scrolls == [false; 2] && gone == (0, 0)) {
            return;
        }
        let (rect, (wide, high)) = inside_of(frag, look, (inside.x, inside.y));
        let most = ((wide - rect.w).max(0), (high - rect.h).max(0));
        let turns = [look.scrolls[0] && most.0 > 0, look.scrolls[1] && most.1 > 0];
        if (turns == [false; 2] && gone == (0, 0)) || most == (0, 0) || rect.w < 2 || rect.h < 2 {
            return;
        }
        let gone = (gone.0.clamp(0, most.0), gone.1.clamp(0, most.1));
        let paint = self.layout.paints.len();
        let view = View {
            rect,
            gone,
            most,
            bars: if look.barless { [false; 2] } else { turns },
            many: 0,
        };
        self.push(Paint::Area(view), inside);
        let now = self.layout.paints.len();
        if now == paint {
            return;
        }
        let l = &mut self.layout;
        let area = l.areas.len();
        l.areas.push(Area {
            at,
            key: self.dom.nodes[at].el.key,
            within: self.area,
            paint: now - 1,
            rect,
            most,
            turns,
            places: (l.places.len(), 0),
            anchors: (l.anchors.len(), 0),
            ..Area::default()
        });
        self.opened = Some(Opened {
            area,
            around: self.area,
            whole: self.whole,
            sticking: self.sticking,
            low: self.low,
            presses: l.interactive.len(),
            paint: now - 1,
        });
        self.forget_cut();
        self.area = Some(area);
        self.sticking = false;
        self.whole = PxRect::new(-LOWEST, -LOWEST, 2 * LOWEST, 2 * LOWEST);
        (inside.cut, inside.round) = (self.whole, None);
        inside.foot += most.1;
        // What is to be behind the rest is so in here.
        let cut = Cut {
            rect: self.whole,
            round: None,
        };
        self.ground = Some((now, cut));
    }

    #[inline(never)]
    fn end_area(&mut self, opened: &Opened) {
        self.forget_cut();
        self.area = opened.around;
        self.sticking = opened.sticking;
        self.whole = opened.whole;
        self.low = opened.low;
        let l = &mut self.layout;
        let n = opened.area;
        let many = l.paints.len() - opened.paint - 1;
        if let Some(Paint::Area(view)) = l.paints.get_mut(opened.paint) {
            view.many = many;
        }
        l.areas[n].places.1 = l.places.len();
        l.areas[n].anchors.1 = l.anchors.len();
        let further: Vec<usize> = (l.areas[n + 1..].iter())
            .flat_map(|a| a.whole.iter().map(|w| w.0))
            .collect();
        l.areas[n].whole = (opened.presses..l.interactive.len())
            .filter(|p| !further.contains(p))
            .map(|p| (p, l.interactive[p].rect))
            .collect();
    }

    /// What is fixed in the window, or sticks to it or to a box that is scrolled by itself:
    /// how it is to stay there. What sticks inside something else that is cut off stays by
    /// that, which does not move here.
    #[inline(never)]
    fn begin_stuck(&mut self, frag: &Frag<'_>, inside: &Inside) -> Option<Stuck> {
        let look = frag.look.as_ref()?;
        let fixed = look.position == Position::Fixed;
        let fixed = fixed && self.area.is_none();
        if self.sticking || !(fixed || look.sticks) || look.opacity <= 0.0 {
            return None;
        }
        let (x, y) = (
            inside.x + frag.x + frag.moved.0,
            inside.y + frag.y + frag.moved.1,
        );
        let rect = PxRect::new(x, y, frag.w, frag.h);
        let (from, room) = if fixed {
            ((None, None), (0, LOWEST))
        } else {
            let edge = |n: usize| look.inset[n].size(Some(self.high));
            let from = (edge(0), edge(2));
            let under = look.margin[2].size(None).unwrap_or(0).max(0);
            let down = (inside.foot - under - (y + frag.h)).max(0);
            if inside.cut != self.whole || from == (None, None) {
                return None;
            }
            (from, ((y - inside.y).max(0), down))
        };
        self.sticking = true;
        self.forget_cut();
        let layout = &self.layout;
        Some(Stuck {
            paints: (layout.paints.len(), 0),
            places: (layout.places.len(), 0),
            presses: vec![layout.interactive.len()],
            rect,
            from,
            room,
            gone: 0,
            area: self.area,
        })
    }

    fn end_stuck(&mut self, mut stuck: Stuck) {
        self.sticking = false;
        self.forget_cut();
        stuck.paints.1 = self.layout.paints.len();
        stuck.places.1 = self.layout.places.len();
        let begun = stuck.presses.pop().unwrap_or(0);
        stuck.presses.extend(begun..self.layout.interactive.len());
        self.layout.stuck.push(stuck);
    }

    /// Paints `all` right over the ground of the box they belong to, which ended at `ground`
    /// with this for a cut, and so under the rest of it.
    #[inline(never)]
    fn beneath(&mut self, mut all: Late<'_, '_>, ground: Option<(usize, Cut)>, linked: bool) {
        let (at, cut) = ground.unwrap_or((
            0,
            Cut {
                rect: self.whole,
                round: None,
            },
        ));
        let (end, after) = (self.layout.paints.len(), self.cut);
        all.sort_by_key(|l| l.0);
        self.forget_cut();
        for (_, frag, inside) in all {
            self.stack(frag, inside, linked, None);
        }
        if self.layout.paints.len() > end {
            self.say_cut(cut);
            self.lead(end, at);
        }
        self.cut = after;
    }

    /// Notes where what is in a box stands, when none of it is seen: scripts still ask.
    fn unseen(&mut self, frag: &Frag<'_>, (x, y): (i32, i32), depth: usize) {
        if depth > super::flow::DEEPEST {
            return;
        }
        for mark in &frag.marks {
            if let Mark::Place {
                at,
                x: left,
                y: top,
                w,
                h,
            } = mark
            {
                let key = self.dom.nodes[*at].el.key;
                if key != 0 {
                    let rect = PxRect::new(x + left, y + top, *w, *h);
                    self.layout.places.push((key, rect));
                }
            }
        }
        for kid in &frag.kids {
            let (x, y) = (x + kid.x + kid.moved.0, y + kid.y + kid.moved.1);
            if let Some(key) = kid
                .at
                .map(|at| self.dom.nodes[at].el.key)
                .filter(|&k| k != 0)
            {
                self.layout
                    .places
                    .push((key, PxRect::new(x, y, kid.w, kid.h)));
            }
            self.unseen(kid, (x, y), depth + 1);
        }
    }

    /// Takes away what has been painted since `at`: it is as clear as glass, though it can
    /// still be pressed.
    fn unpaint(&mut self, at: usize) {
        let l = &mut self.layout;
        l.paints.truncate(at);
        for s in &mut l.stuck {
            s.paints = (s.paints.0.min(at), s.paints.1.min(at));
        }
        for a in &mut l.areas {
            a.paint = a.paint.min(at);
        }
    }

    fn own<'f, 'b>(
        &mut self,
        frag: &'f Frag<'b>,
        around: Inside,
        linked: bool,
        late: &mut Late<'f, 'b>,
        part: Part,
    ) {
        let mut inside = around;
        inside.x += frag.x + frag.moved.0;
        inside.y += frag.y + frag.moved.1;
        let rect = PxRect::new(inside.x, inside.y, frag.w, frag.h);
        if let Some(look) = &frag.look {
            let edge = look.border[2] + look.padding[2].size(Some(frag.w)).unwrap_or(0);
            inside.foot = inside.y + frag.h - edge;
        }
        if self.ground.is_none() && frag.look.as_ref().is_none_or(|l| l.opacity <= 0.0) {
            self.ground = Some((self.layout.paints.len(), self.cut));
        }
        if let Some(at) = frag.at
            && part != Part::Grounds
        {
            self.name(at, rect.y);
            let key = self.dom.nodes[at].el.key;
            if key != 0 {
                self.layout.places.push((key, rect));
            }
        }
        if let Some(look) = &frag.look
            && let Some(clip) = look.clip.as_ref().filter(|_| look.is_free())
        {
            let at = |n: usize, whole: i32| {
                clip[n]
                    .size(Some(whole))
                    .unwrap_or(if n == 1 || n == 2 { whole } else { 0 })
            };
            let (top, right, low, left) =
                (at(0, frag.h), at(1, frag.w), at(2, frag.h), at(3, frag.w));
            let own = PxRect::new(
                rect.x + left,
                rect.y + top,
                (right - left).max(0),
                (low - top).max(0),
            );
            inside.cut = cross(inside.cut, own);
        }
        let hidden = frag.look.as_ref().is_some_and(|l| l.hidden);
        if let Some(look) = &frag.look {
            let seen = look.opacity.max(0.0) * look.faint;
            if seen < 1.0 {
                if inside.fade >= 1.0 {
                    inside.through = inside.behind;
                }
                inside.fade *= seen;
            }
            if !hidden && part != Part::Rest {
                // What stands over a table is not on its ground.
                let (over, under) = frag.above;
                let ground = PxRect::new(rect.x, rect.y + over, rect.w, rect.h - over - under);
                match self.name_of(frag, look) {
                    Some((x, wide)) => self.open_panel(look, ground, (x, wide), &inside),
                    None => self.panel(look, ground, &inside),
                }
                self.hollow(look, ground, &inside);
                self.outline(look, ground, &inside);
                self.picture(frag, rect, &inside);
                self.chosen(frag.at, look, rect, &inside);
            }
            if self.ground.is_none() {
                self.ground = Some((self.layout.paints.len(), self.cut));
            }
            // A thin stripe or a few dots are not what the words stand on.
            let whole = |n: usize| match look.sizes.get(n % look.sizes.len().max(1)) {
                Some(Spread::Said(size)) => size
                    .iter()
                    .all(|s| s.is_auto() || *s == Len::Sum(0.0, 100.0)),
                _ => true,
            };
            if look.in_words && self.seen_in.len() < 1000 {
                self.seen_in.push((rect, look.clone()));
            }
            let over = look.blends.iter().enumerate().rev();
            let over = over.filter(|(n, _)| whole(*n)).map(|(_, b)| b.middle());
            for ink in core::iter::once(look.paper).chain(over) {
                if look.in_words {
                    break;
                }
                inside.behind = ink.over(inside.behind);
            }
            if look.cut {
                let round = rounded(look, rect);
                let (cut, round) = within(rect, round, look);
                if round.most() > 0 {
                    inside.round = Some((cut, round));
                }
                inside.cut = cross(inside.cut, cut);
            }
        }
        if part != Part::Grounds
            && let Some(at) = frag.at
            && self.dom.nodes[at].el.tag == "textarea"
        {
            inside.y -= self.scrolled(at, frag);
        }
        // So small that nothing in it is meant to be seen, only read aloud.
        if inside.cut.w <= 1 || inside.cut.h <= 1 {
            if part != Part::Grounds {
                self.unseen(frag, (inside.x, inside.y), 0);
            }
            return;
        }
        let seen = cross(rect, around.cut);
        if seen.w > 0 && seen.h > 0 && !hidden {
            self.low = self.low.max(seen.y + seen.h);
        }
        let mut linked = linked;
        let clicked = !linked && !hidden && frag.h > 0 && part != Part::Grounds;
        // A field inside its own label is pressed as itself.
        let own = |link: usize| {
            self.dom.nodes[link].el.tag == "label"
                && frag
                    .at
                    .is_some_and(|at| fields::control(self.dom.nodes[at].el).is_some())
        };
        if let Some(link) = frag.link.filter(|&l| clicked && !own(l)) {
            self.link(link, rect, around.cut);
            // What leads somewhere inside a label still does.
            linked = self.dom.nodes[link].el.tag != "label";
        }
        if let Some(at) = frag.at.filter(|_| !hidden && part != Part::Grounds) {
            self.pressable(at, rect, around.cut);
        }
        if let Some(look) = frag.look.as_ref().filter(|l| l.cut)
            && let Some(key) = frag.at.map(|at| self.dom.nodes[at].el.key)
            && key != 0
            && part != Part::Grounds
        {
            let (_, all) = inside_of(frag, look, (inside.x, inside.y));
            self.layout.inside.push((key, all));
        }
        if let Some(look) = &frag.look
            && self.scrolls(frag)
        {
            self.begin_area(frag, look, &mut inside);
        }
        if part != Part::Grounds {
            for mark in &frag.marks {
                self.mark(mark, &inside, linked);
            }
        }
        let floats = |kid: &Frag<'_>| kid.look.as_ref().is_some_and(|l| l.float.is_some());
        // What floats is over the grounds of the boxes beside it, and under their words.
        let parts: &[(bool, Part)] = match part {
            Part::Grounds => &[(false, Part::Grounds)],
            _ if frag.kids.iter().any(floats) => {
                let first = if part == Part::All {
                    Part::Grounds
                } else {
                    Part::None
                };
                &[(false, first), (true, Part::All), (false, Part::Rest)]
            }
            _ => &[(false, part)],
        };
        for (which, part) in parts {
            for kid in &frag.kids {
                if floats(kid) != *which || *part == Part::None {
                    continue;
                }
                // `z-index` counts for a box that is placed, or laid out by a flex or
                // grid box; on any other it says nothing.
                let lays = frag.look.as_ref().is_some_and(|l| {
                    use super::look::Display::{Flex, Grid, InlineFlex, InlineGrid};
                    matches!(l.display, Flex | InlineFlex | Grid | InlineGrid)
                });
                let layer = kid.look.as_ref().and_then(|l| {
                    let placed = l.position != Position::Normal;
                    let z = l.layer.filter(|_| placed || lays);
                    // What is turned, moved or seen through is one thing, over the rest.
                    let whole = placed || l.is_shifted() || l.opacity < 1.0 || l.is_finished();
                    (whole || z.is_some()).then(|| z.unwrap_or(0))
                });
                match layer {
                    Some(_) if *part == Part::Grounds => {}
                    Some(layer) => late.push((layer, kid, inside)),
                    // What is in it is seen as one, wherever it is over what is beside it.
                    None if self.scrolls(kid) => {
                        if *part != Part::Grounds {
                            self.stack(kid, inside, linked, Some(late));
                        }
                    }
                    None => {
                        self.depth += 1;
                        if self.depth <= super::flow::DEEPEST {
                            self.own(kid, inside, linked, late, *part);
                        }
                        self.depth -= 1;
                    }
                }
            }
        }
    }

    /// Words with signs that have colours of their own: those as pictures, and the words
    /// between them.
    #[inline(never)]
    fn with_signs(&mut self, mark: &Mark, inside: &Inside, linked: bool) {
        let Mark::Words {
            x,
            base,
            text,
            look,
            link,
            wide: all,
        } = mark
        else {
            return;
        };
        let mut from = 0;
        for part in text.split_inclusive(super::signs::is_sign) {
            let words = part.trim_end_matches(super::signs::is_sign);
            let (at, sign) = (from, part[words.len()..].chars().next());
            let room = super::boxes::wide(words, look);
            from += super::boxes::wide(part, look);
            let pixel = |v: i32| x + (v + FP / 2).div_euclid(FP);
            if !words.is_empty() {
                let own = Mark::Words {
                    x: pixel(at),
                    base: *base,
                    text: words.to_string(),
                    wide: super::boxes::whole(room),
                    look: look.clone(),
                    link: *link,
                };
                self.mark(&own, inside, linked);
            }
            let Some(sign) = sign.filter(|_| !look.hidden && look.ink.a > 0) else {
                continue;
            };
            let (over, high) = super::signs::stands(look.size());
            let left = inside.x + pixel(at + room);
            let wide = inside.x + pixel(from) - left;
            let rect = PxRect::new(left, inside.y + base - over, wide, high);
            let seen = cross(rect, inside.cut);
            if seen.w == 0 || seen.h == 0 || rect.y > LOWEST {
                continue;
            }
            self.low = self.low.max(seen.y + seen.h);
            if let Some(pix) = self.maker.fonts.signs.get(sign, look.size()) {
                let which = self.picture_number(pix);
                let seen = inside.fade * look.faint * f32::from(look.ink.a) / 255.0;
                let seen = (seen.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                self.push(Paint::Picture { rect, which, seen }, inside);
            }
        }
        if let Some(link) = link.filter(|_| !linked) {
            let size = look.size() as i32;
            let high = look.line_height().max(size);
            let over = (high - size * 6 / 5) / 2 + size;
            let rect = PxRect::new(inside.x + x, inside.y + base - over, *all, high);
            self.link(link, rect, inside.cut);
        }
    }

    fn mark(&mut self, mark: &Mark, inside: &Inside, linked: bool) {
        match mark {
            Mark::Name(at, y) => self.name(*at, inside.y + y),
            Mark::Line(..) => {}
            Mark::Place { at, x, y, w, h } => {
                let key = self.dom.nodes[*at].el.key;
                if key != 0 {
                    let rect = PxRect::new(inside.x + x, inside.y + y, *w, *h);
                    self.layout.places.push((key, rect));
                }
            }
            Mark::Back { x, y, w, h, look } => {
                if !look.hidden {
                    let rect = PxRect::new(inside.x + x, inside.y + y, *w, *h);
                    let inside = Inside {
                        fade: inside.fade * look.faint,
                        ..*inside
                    };
                    self.panel(look, rect, &inside);
                    if look.in_words && self.seen_in.len() < 1000 {
                        self.seen_in.push((rect, look.clone()));
                    }
                }
            }
            Mark::Words {
                x,
                base,
                text,
                wide,
                look,
                link,
            } => {
                if look.shaped && text.starts_with('•') {
                    if !look.hidden {
                        let (size, _, up) = super::flow::shape_size(look);
                        let (left, top) = (inside.x + x, inside.y + base - up);
                        let rect = PxRect::new(left, top, size, size);
                        self.panel(&super::flow::shape_of(look), rect, inside);
                    }
                    return;
                }
                if text.contains(super::signs::is_sign) {
                    self.with_signs(mark, inside, linked);
                    return;
                }
                let (x, base) = (inside.x + x, inside.y + base);
                let through = match look.ink.a < 255 && !self.seen_in.is_empty() {
                    true => self.behind_words((x, base)),
                    false => None,
                };
                if look.hidden || (look.ink.a == 0 && through.is_none()) {
                    return;
                }
                let size = look.size() as i32;
                let rect = PxRect::new(x, base - size, *wide, size * 5 / 4);
                let seen = cross(rect, inside.cut);
                if seen.w == 0 || seen.h == 0 || base > LOWEST {
                    return;
                }
                let ink = look.ink.over(inside.behind);
                let ink = ink.faded(inside.fade * look.faint).over(inside.through);
                self.low = self.low.max(seen.y + seen.h);
                for shade in look.word_shades.iter().rev() {
                    let own = shade.ink.faded(inside.fade * look.faint);
                    self.push(
                        Paint::Haze {
                            x: x + shade.by.0,
                            baseline: base + shade.by.1,
                            text: text.clone(),
                            px: look.size(),
                            bold: look.bold,
                            face: face_of(look),
                            own: look.own.clone(),
                            ink: (color(own), own.a),
                            width: *wide,
                            tracking: look.tracking(),
                            fine: look.fine(),
                            blur: shade.blur,
                        },
                        inside,
                    );
                }
                if let Some((ground, over)) = through {
                    self.shown_through(text, (x, base), look, (ground, &over), inside);
                    return;
                }
                // Large words have a line of their own size.
                let own_rule = look.rule.is_some() || (look.underline && size > 24);
                self.push(
                    Paint::Text {
                        x,
                        baseline: base,
                        text: text.clone(),
                        px: look.size(),
                        bold: look.bold,
                        face: face_of(look),
                        own: look.own.clone(),
                        color: color(ink),
                        underline: look.underline && !own_rule && link.is_some_or_text(text),
                        width: *wide,
                        tracking: look.tracking(),
                        fine: look.fine(),
                    },
                    inside,
                );
                if own_rule && link.is_some_or_text(text) {
                    self.rules(look, (x, base), *wide, color(ink), inside);
                } else if look.struck {
                    let line = PxRect::new(x, base - size * 3 / 10, *wide, (size / 14).max(1));
                    self.push(
                        Paint::Box {
                            rect: line,
                            round: Round::default(),
                            fill: (color(ink), 255),
                            border: [0; 4],
                            lines: [(color(ink), 0); 4],
                            strokes: [Stroke::Solid; 4],
                        },
                        inside,
                    );
                }
                if let Some(link) = link.filter(|_| !linked) {
                    let high = look.line_height().max(size);
                    let over = (high - size * 6 / 5) / 2 + size;
                    self.link(link, PxRect::new(x, base - over, *wide, high), inside.cut);
                }
            }
        }
    }
}

/// What of a box and all in it is painted: where something floats, first the grounds, then
/// what floats, and then the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    None,
    Grounds,
    Rest,
    All,
}

trait Underlined {
    fn is_some_or_text(&self, text: &str) -> bool;
}

impl Underlined for Option<usize> {
    /// Space alone has no line under it.
    fn is_some_or_text(&self, text: &str) -> bool {
        self.is_some() || !text.trim().is_empty()
    }
}

/// A page laid out, and the colour of the paper it asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub layout: Layout,
    pub behind: Option<Color>,
}

/// Lays out the page of `root` for a window of `wide` by `high` CSS pixels.
pub fn show(root: &Element, sheets: &Sheets, wide: i32, high: i32) -> Shown {
    show_in(root, sheets, &Rc::default(), wide, high)
}

/// As [`show`], with the fonts the page brings along as far as they have come. Those its
/// words still need are asked for in `fonts`.
pub fn show_in(root: &Element, sheets: &Sheets, fonts: &Rc<Fonts>, wide: i32, high: i32) -> Shown {
    let pictures = Pictures::default();
    show_with(root, sheets, (fonts, &pictures), wide, high)
}

/// As [`show_in`], also with the pictures of the page as far as they have come.
pub fn show_with(
    root: &Element,
    sheets: &Sheets,
    (fonts, pictures): (&Rc<Fonts>, &Pictures),
    wide: i32,
    high: i32,
) -> Shown {
    let fields = Fields::default();
    show_filled(root, sheets, (fonts, pictures, &fields), wide, high)
}

/// As [`show_with`], with what has been written and chosen in the page's fields.
pub fn show_filled(
    root: &Element,
    sheets: &Sheets,
    (fonts, pictures, fields): (&Rc<Fonts>, &Pictures, &Fields),
    wide: i32,
    high: i32,
) -> Shown {
    fields.moves.begin();
    let shown = show_once(root, sheets, (fonts, pictures, fields), wide, high);
    fields.moves.end();
    shown
}

fn show_once(
    root: &Element,
    sheets: &Sheets,
    (fonts, pictures, fields): (&Rc<Fonts>, &Pictures, &Fields),
    wide: i32,
    high: i32,
) -> Shown {
    let mut dom = Dom::new(root);
    fields.show_in(&mut dom);
    let wide = wide.clamp(120, 4000);
    let mut holding = sheets.holding(wide as f32, high.max(200) as f32);
    // How wide the boxes that rules ask about are is only known when the page has been laid
    // out, and so is the room of what is written in fields. What comes of that may change
    // it in turn. Most often all of it is as it was the last time.
    let asks = sheets.asks_of_boxes();
    let (boxes, mut widths) = fields.known.borrow().on(&dom);
    let knows = !boxes.is_empty();
    if asks && knows {
        holding.ask(boxes);
    }
    let mut round = 0;
    loop {
        let mut got = BTreeMap::new();
        let (shown, unsure) = pass(
            &dom,
            sheets,
            (fonts, pictures, fields),
            (wide, high),
            &holding,
            (&widths, asks.then_some(&mut got)),
            !asks || knows || round > 0,
        );
        round += 1;
        let last = round == 4;
        if asks && holding.ask(got) && !last {
            continue;
        }
        let mut again = unsure;
        let mut real = BTreeMap::new();
        for (n, i) in shown.layout.interactive.iter().enumerate() {
            if let Action::TextInput { id } = &i.action
                && let Ok(at) = id.parse()
            {
                let whole = shown.layout.whole(n).unwrap_or(i.rect).w;
                // One that was known is the other to be looked at anew for.
                again |= widths.get(&at).is_some_and(|known| *known != whole);
                real.insert(at, whole);
            }
        }
        if again && !last {
            widths = real;
            continue;
        }
        let widths = if widths.is_empty() { widths } else { real };
        let mut known = fields.known.borrow_mut();
        known.learn(&dom, holding.boxes(), &widths);
        return shown;
    }
}

/// How wide the insides of the boxes are that go by names for rules to ask of.
fn measured(frag: &Frag<'_>, boxes: &mut Boxes) {
    if let (Some(look), Some(at)) = (&frag.look, frag.at)
        && let Some(names) = &look.holds
    {
        let inner = frag.w - super::value::nearest(super::flow::across(look));
        boxes.insert(at, (inner as f32, names.clone()));
    }
    for kid in &frag.kids {
        measured(kid, boxes);
    }
}

/// Lays the page out once. What asks of boxes is told in `boxes` how wide they are. Without
/// `paints` that is all.
#[inline(never)]
fn pass(
    dom: &Dom<'_>,
    sheets: &Sheets,
    (fonts, pictures, fields): (&Rc<Fonts>, &Pictures, &Fields),
    (wide, high): (i32, i32),
    holding: &Holding,
    (widths, boxes): (&BTreeMap<usize, i32>, Option<&mut Boxes>),
    paints: bool,
) -> (Shown, bool) {
    let plain = {
        let mut known = fields.known.borrow_mut();
        known.looks.begin(&sheets.faces, fonts.round());
        known.plain()
    };
    let top = dom
        .nodes
        .iter()
        .position(|n| n.el.tag == "html")
        .unwrap_or(0);
    let window = Window {
        held: wide as f32,
        wide: wide as f32,
        high: high.max(200) as f32,
        rem: 16.0,
    };
    let drawings = RefCell::default();
    let mut maker = Maker {
        drawings: &drawings,
        ids: RefCell::default(),
        outlines: RefCell::default(),
        steps_left: Cell::new(MOST_PAGE_STEPS),
        walked: Cell::new(0),
        dom,
        plain: &plain,
        sheets,
        fonts,
        pictures,
        fields,
        widths,
        unsure: Cell::new(false),
        holding,
        window,
        counted: RefCell::default(),
        last: RefCell::default(),
        level: Cell::new(0),
        parts: [Beside::Letter, Beside::Marker, Beside::Placeholder]
            .into_iter()
            .filter(|p| sheets.speaks_of(*p))
            .collect(),
    };
    // The size of the letters of `<html>` is what `rem` counts by.
    let mut around = Look::of_page(&sheets.registered);
    around.old = dom.nodes[top].el.attr(crate::html::OLD_WAYS).is_some();
    maker.window.rem = maker.look(top, &around, None).px.max(1.0);
    let mut made = Vec::new();
    maker.make(top, &around, None, &mut made);
    let mut layout = Layout {
        width: wide,
        height: 1,
        ..Layout::default()
    };
    let Some(mut body) = made.into_iter().find(|b| b.is_block()) else {
        let shown = Shown {
            layout,
            behind: None,
        };
        return (shown, false);
    };
    // The paper of the page is that of its outermost box, or else of its body.
    let is_body = |b: &Bx| b.at.is_some_and(|at| dom.nodes[at].el.tag == "body");
    let papers = core::iter::once(&body).chain(body.kids.iter().filter(|k| is_body(k)));
    let mut behind = None;
    let mut canvas = None;
    let mut from = None;
    for b in papers.take(2) {
        let ink = b
            .look
            .blends
            .last()
            .map_or(b.look.paper, |l| l.first().over(b.look.paper));
        if (ink.a > 0 || !b.look.blends.is_empty()) && behind.is_none() {
            behind = Some(ink.over(Ink::rgba(255, 255, 255, 255)));
            from = Some(b.at);
            // Blends and pictures go on over all of the window too.
            if !b.look.blends.is_empty() {
                let mut own = Look::first();
                own.blends.clone_from(&b.look.blends);
                own.sizes.clone_from(&b.look.sizes);
                own.places.clone_from(&b.look.places);
                own.again.clone_from(&b.look.again);
                own.paper = b.look.paper;
                canvas = Some(own);
            }
        }
    }
    // A page that goes on past the window must not end in a box as high as it.
    if let Some(from) = from {
        let bare = |look: &Rc<Look>| {
            let mut bare = (**look).clone();
            bare.paper = Ink::NONE;
            bare.blends.clear();
            Rc::new(bare)
        };
        if body.at == from {
            body.look = bare(&body.look);
        }
        for kid in &mut body.kids {
            if kid.at == from {
                kid.look = bare(&kid.look);
            }
        }
    }
    // In the old days the body went down to the foot of the window.
    if around.old {
        for kid in body
            .kids
            .iter_mut()
            .filter(|k| k.at.is_some_and(|at| dom.nodes[at].el.tag == "body"))
        {
            let own = Rc::make_mut(&mut kid.look);
            if own.height.is_auto() && own.least[1].size(None).unwrap_or(0) == 0 {
                let room = |n: usize| own.margin[n].of(wide);
                let edge = |n: usize| own.border[n] + own.padding[n].of(wide);
                let edges = if own.border_box { 0 } else { edge(0) + edge(2) };
                own.least[1] = Len::px((high.max(200) - room(0) - room(2) - edges).max(0) as f32);
            }
        }
    }
    // The outermost boxes never cut the page off: the window scrolls instead.
    let mut open = (*body.look).clone();
    let shut = open.cut && open.scrolls == [false; 2];
    open.cut = false;
    body.look = Rc::new(open);
    for kid in &mut body.kids {
        // But a body that is scrolled inside a page that is not is as any box.
        let own = shut && kid.look.scrolls[1];
        if kid.look.cut && !own && kid.at.is_some_and(|at| dom.nodes[at].el.tag == "body") {
            let mut open = (*kid.look).clone();
            open.cut = false;
            kid.look = Rc::new(open);
        }
    }
    let mut flow = Flow::new((wide, high.max(200)));
    let page = flow.page(&body);
    if let Some(boxes) = boxes {
        measured(&page, boxes);
    }
    if !paints {
        let shown = Shown {
            layout,
            behind: None,
        };
        return (shown, false);
    }
    let whole = PxRect::new(0, -LOWEST, wide, 2 * LOWEST);
    let mut painter = Painter {
        order: Vec::new(),
        named: None,
        drawings: drawings.borrow().clone(),
        maker: &maker,
        drawn: 0,
        work: MOST_PAGE_WORK,
        pictures,
        dom,
        layout: Layout::default(),
        cut: Cut {
            rect: whole,
            round: None,
        },
        whole,
        low: 0,
        depth: 0,
        ground: None,
        seen_in: Vec::new(),
        high,
        sticking: false,
        area: None,
        opened: None,
    };
    let inside = Inside {
        x: 0,
        y: 0,
        foot: LOWEST,
        cut: whole,
        round: None,
        behind: behind.unwrap_or(Ink::rgba(255, 255, 255, 255)),
        fade: 1.0,
        through: Ink::rgba(255, 255, 255, 255),
    };
    painter.stack(&page, inside, false, None);
    let low = painter.low.max(page.y + page.h);
    if let Some(look) = canvas {
        let (at, cut) = (painter.layout.paints.len(), painter.cut);
        painter.forget_cut();
        painter.panel(&look, PxRect::new(0, 0, wide, low.max(high)), &inside);
        painter.say_cut(cut);
        painter.lead(at, 0);
    }
    layout.paints = painter.layout.paints;
    // In the order of the page, which the keyboard goes by: what is placed by others is
    // painted out of it.
    let mut pressed: Vec<(usize, (usize, Interactive))> = painter
        .order
        .into_iter()
        .zip(painter.layout.interactive.into_iter().enumerate())
        .collect();
    pressed.sort_by_key(|p| p.0);
    layout.stuck = painter.layout.stuck;
    let at: BTreeMap<usize, usize> = (pressed.iter().enumerate())
        .map(|(now, (_, (was, _)))| (*was, now))
        .collect();
    for one in &mut layout.stuck {
        one.presses
            .retain_mut(|n| at.get(n).map(|now| *n = *now).is_some());
    }
    layout.areas = painter.layout.areas;
    for area in &mut layout.areas {
        area.whole
            .retain_mut(|(n, _)| at.get(n).map(|now| *n = *now).is_some());
    }
    let tracks = core::mem::take(&mut flow.tracks).into_iter();
    layout.tracks = tracks
        .map(|(at, own)| (dom.nodes[at].el.key, own))
        .collect();
    layout.sizes = painter.layout.sizes;
    layout.inside = painter.layout.inside;
    layout.interactive = pressed.into_iter().map(|p| p.1.1).collect();
    layout.anchors = painter.layout.anchors;
    layout.places = painter.layout.places;
    layout.pictures = painter.layout.pictures;
    layout.frames = painter.layout.frames;
    layout.height = low.clamp(1, LOWEST);
    // All stands as if nothing had been scrolled, until here.
    for n in 0..layout.areas.len() {
        let held = fields.rolled.get(&layout.areas[n].at).copied();
        layout.roll(n, held.unwrap_or_default());
    }
    if !layout.areas.is_empty() {
        layout.settle();
    }
    let shown = Shown {
        layout,
        behind: behind.map(color),
    };
    (shown, maker.unsure.get())
}

/// All the words painted, for tests and for those who listen.
pub fn words(layout: &Layout) -> String {
    let each = layout.paints.iter().filter_map(|p| match p {
        Paint::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    each.collect()
}

/// The largest a drawing from a file of its own is made, each way, and the size of one
/// that says none.
const DRAWN_AT_MOST: f32 = 1200.0;
const DRAWN_UNSAID: f32 = 300.0;
/// The side a small one is drawn with, so that it is sharp where it is shown larger.
const DRAWN_SHARP: f32 = 480.0;

/// A drawing that is a file of its own (`.svg`), made into the pixels of a picture.
pub fn drawn_file(file: &[u8]) -> Option<Pix> {
    let text = core::str::from_utf8(file).ok()?;
    if !text.contains("<svg") {
        return None;
    }
    let mut drawing = crate::html::parse_page(text).root.find_tag("svg")?.clone();
    let said = |name: &str| {
        let value = drawing.attr(name)?.trim();
        let value = value.strip_suffix("px").unwrap_or(value);
        value.parse::<f32>().ok().filter(|v| *v >= 1.0)
    };
    let shape = super::drawing::view_box(&drawing).map(|[_, _, w, h]| (w, h));
    let (w, h) = match (said("width"), said("height"), shape) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((bw, bh))) => (w, w * bh / bw),
        (None, Some(h), Some((bw, bh))) => (h * bw / bh, h),
        (w, h, shape) => shape.unwrap_or((w.unwrap_or(DRAWN_UNSAID), h.unwrap_or(150.0))),
    };
    // One that has not said what part of it is shown shows as much as it is large.
    if shape.is_none() {
        let all = alloc::format!("0 0 {w} {h}");
        drawing.attrs.push(("viewbox".into(), all));
    }
    // Small ones, icons and names most often, are drawn larger than they say they are.
    let drawn = (DRAWN_AT_MOST / w.max(h)).min((DRAWN_SHARP / w.max(h)).clamp(1.0, 4.0));
    let wide = (w as i32).clamp(1, DRAWN_AT_MOST as i32);
    let size = |v: f32| ((v * drawn) as i32).max(1);
    let (w, h) = (size(w), size(h));
    drawing
        .attrs
        .retain(|a| !matches!(a.0.as_str(), "width" | "height" | "style"));
    drawing.attrs.push((
        "style".into(),
        alloc::format!("display:block;width:{w}px;height:{h}px"),
    ));
    let mut sheets = Sheets::default();
    sheets.add("body { margin: 0 }");
    let mut inside = Vec::new();
    drawing.walk(&mut inside);
    for style in inside.iter().filter(|e| e.tag == "style") {
        sheets.add(&style.text());
    }
    let node = |tag: &str, child: Element| Element {
        key: 0,
        tag: tag.into(),
        attrs: Vec::new(),
        children: Vec::from([crate::html::Node::Element(child)]),
    };
    let page = node("html", node("body", drawing));
    let shown = show(&page, &sheets, w.max(120), h);
    // One with nothing drawn in it is still a picture, as large as it says.
    let Some(drawn) = shown.layout.pictures.first() else {
        let (w, h) = (wide.clamp(1, 512), (h * wide / w.max(1)).clamp(1, 512));
        return Some(Pix {
            w,
            h,
            wide,
            px: alloc::vec![0u32; (w * h) as usize],
        });
    };
    Some(Pix {
        w: drawn.w,
        h: drawn.h,
        wide,
        px: drawn.px.clone(),
    })
}
