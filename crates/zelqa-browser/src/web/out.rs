// SPDX-License-Identifier: Apache-2.0
//! From boxes with a place to what is painted, in the order it is painted, and where the
//! links are.

use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use zelqa_design::Color;

use super::boxes::{Maker, PLAIN, face_of};
use super::dom::Dom;
use super::flow::{Flow, Frag, Mark};
use super::look::{Look, Position, Window};
use super::sheet::Sheets;
use super::value::{Ink, Len};
use crate::html::Element;
use crate::layout::{Action, Interactive, Layout, MAX_INTERACTIVE, MAX_ITEMS, Paint, PxRect};

/// The furthest down anything is shown.
const LOWEST: i32 = 2_000_000;

fn color(ink: Ink) -> Color {
    Color::rgb(ink.r, ink.g, ink.b)
}

fn cross(a: PxRect, b: PxRect) -> PxRect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (right, low) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    PxRect::new(x, y, (right - x).max(0), (low - y).max(0))
}

/// What holds for all that is painted inside a box.
#[derive(Debug, Clone, Copy)]
struct Inside {
    x: i32,
    y: i32,
    cut: PxRect,
    behind: Ink,
    fade: f32,
}

struct Painter<'a> {
    dom: &'a Dom<'a>,
    layout: Layout,
    cut: PxRect,
    whole: PxRect,
    low: i32,
    depth: usize,
}

/// A box that is painted after what is around it, by its layer.
type Late<'f, 'b> = Vec<(i32, &'f Frag<'b>, Inside)>;

impl<'a> Painter<'a> {
    fn push(&mut self, paint: Paint, cut: PxRect) {
        if self.layout.paints.len() + 1 >= MAX_ITEMS {
            return;
        }
        if self.cut != cut {
            self.cut = cut;
            let cut = (cut != self.whole).then_some(cut);
            self.layout.paints.push(Paint::Cut(cut));
        }
        self.layout.paints.push(paint);
    }

    fn panel(&mut self, look: &Look, rect: PxRect, inside: &Inside) {
        if look.masked {
            return;
        }
        let fill = look
            .blend
            .map_or((look.paper, look.paper, true), |b| (b.from, b.to, b.down));
        // One over the other: what shows through a blend is the plain colour under it.
        let under = look.paper;
        let mixed = |i: Ink| {
            if look.blend.is_none() || under.a == 0 {
                i
            } else if under.a == 255 {
                i.over(under)
            } else {
                Ink {
                    a: i.a.max(under.a),
                    ..i.over(under)
                }
            }
        };
        let ink = |i: Ink| {
            let i = i.faded(inside.fade);
            (color(i), i.a)
        };
        let lines = look.border != [0; 4] && look.border_ink.iter().any(|i| i.a > 0);
        let filled = fill.0.a > 0 || fill.1.a > 0 || under.a > 0;
        let round = look
            .radius
            .of(rect.w.min(rect.h))
            .clamp(0, rect.w.min(rect.h).max(0) / 2);
        // The first is on top of the others.
        for shade in look.shades.iter().rev() {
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
                    round: if round > 0 { (round + more).max(0) } else { 0 },
                    blur: soft,
                    ink: ink(shade.ink),
                    of: (rect, round),
                };
                self.push(paint, inside.cut);
            }
        }
        if (!filled && !lines) || cross(rect, inside.cut).w == 0 || cross(rect, inside.cut).h == 0 {
            return;
        }
        let paint = Paint::Box {
            rect,
            round,
            fill: [ink(mixed(fill.0)), ink(mixed(fill.1))],
            down: fill.2,
            border: look.border,
            lines: look.border_ink.map(ink),
        };
        self.push(paint, inside.cut);
    }

    fn link(&mut self, at: usize, rect: PxRect, cut: PxRect) {
        let Some(href) = self.dom.nodes[at].el.attr("href") else {
            return;
        };
        let rect = cross(rect, cut);
        if rect.w <= 0 || rect.h <= 0 || self.layout.interactive.len() >= MAX_INTERACTIVE {
            return;
        }
        // Words of one link on one line are one place to click.
        if let Some(last) = self.layout.interactive.last_mut()
            && matches!(&last.action, Action::Link { href: h } if h == href)
            && last.rect.y == rect.y
            && last.rect.h == rect.h
            && rect.x >= last.rect.x
            && rect.x <= last.rect.x + last.rect.w + 12
        {
            last.rect.w = (rect.x + rect.w - last.rect.x).max(last.rect.w);
            return;
        }
        self.layout.interactive.push(Interactive {
            rect,
            action: Action::Link {
                href: href.to_string(),
            },
        });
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

    /// Paints a box that others are layered by, and all that is in it.
    fn stack<'f, 'b>(&mut self, frag: &'f Frag<'b>, inside: Inside, linked: bool) {
        self.depth += 1;
        if self.depth > super::flow::DEEPEST {
            self.depth -= 1;
            return;
        }
        let mut late: Late<'f, 'b> = Vec::new();
        self.own(frag, inside, linked, &mut late, Part::All);
        late.sort_by_key(|l| l.0);
        for (_, frag, inside) in late {
            self.stack(frag, inside, linked);
        }
        self.depth -= 1;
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
        if let Some(at) = frag.at
            && part != Part::Grounds
        {
            self.name(at, rect.y);
        }
        let hidden = frag.look.as_ref().is_some_and(|l| l.hidden);
        if let Some(look) = &frag.look {
            if look.opacity <= 0.0 {
                return;
            }
            inside.fade *= look.opacity;
            if !hidden && part != Part::Rest {
                self.panel(look, rect, &inside);
            }
            let blend = look.blend.map(|b| b.from.toward(b.to, 0.5));
            for ink in core::iter::once(look.paper).chain(blend) {
                inside.behind = ink.faded(inside.fade).over(inside.behind);
            }
            if look.cut {
                let line = look.border;
                let cut = PxRect::new(
                    rect.x + line[3],
                    rect.y + line[0],
                    rect.w - line[1] - line[3],
                    rect.h - line[0] - line[2],
                );
                inside.cut = cross(inside.cut, cut);
            }
        }
        // So small that nothing in it is meant to be seen, only read aloud.
        if inside.cut.w <= 1 || inside.cut.h <= 1 {
            return;
        }
        let seen = cross(rect, around.cut);
        if seen.w > 0 && seen.h > 0 && !hidden {
            self.low = self.low.max(seen.y + seen.h);
        }
        let mut linked = linked;
        let clicked = !linked && !hidden && frag.h > 0 && part != Part::Grounds;
        if let Some(link) = frag.link.filter(|_| clicked) {
            self.link(link, rect, around.cut);
            linked = true;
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
                let layer = kid.look.as_ref().and_then(|l| {
                    let placed = l.position != Position::Normal || l.layer.is_some();
                    placed.then(|| l.layer.unwrap_or(0))
                });
                match layer {
                    // What is to be behind is painted before the rest, right on the ground.
                    Some(layer) if layer < 0 => {}
                    Some(_) if *part == Part::Grounds => {}
                    Some(layer) => late.push((layer, kid, inside)),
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

    /// What is behind all else in a box: painted before its words.
    fn under(&mut self, frag: &Frag<'_>, inside: Inside) {
        for kid in &frag.kids {
            let layer = kid.look.as_ref().and_then(|l| l.layer);
            if layer.is_some_and(|l| l < 0) {
                self.stack(kid, inside, false);
            }
        }
    }

    fn mark(&mut self, mark: &Mark, inside: &Inside, linked: bool) {
        match mark {
            Mark::Name(at, y) => self.name(*at, inside.y + y),
            Mark::Back { x, y, w, h, look } => {
                if !look.hidden {
                    let rect = PxRect::new(inside.x + x, inside.y + y, *w, *h);
                    self.panel(look, rect, inside);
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
                if look.hidden || look.ink.a == 0 {
                    return;
                }
                let (x, base) = (inside.x + x, inside.y + base);
                let size = look.size() as i32;
                let rect = PxRect::new(x, base - size, *wide, size * 5 / 4);
                let seen = cross(rect, inside.cut);
                if seen.w == 0 || seen.h == 0 || base > LOWEST {
                    return;
                }
                let ink = look.ink.faded(inside.fade).over(inside.behind);
                self.low = self.low.max(seen.y + seen.h);
                self.push(
                    Paint::Text {
                        x,
                        baseline: base,
                        text: text.clone(),
                        px: look.size(),
                        bold: look.bold,
                        face: face_of(look),
                        color: color(ink),
                        underline: look.underline && link.is_some_or_text(text),
                        width: *wide,
                        tracking: look.tracking(),
                    },
                    inside.cut,
                );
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
    let mut plain = Sheets::default();
    plain.add(PLAIN);
    let dom = Dom::new(root);
    let wide = wide.clamp(120, 4000);
    let top = dom
        .nodes
        .iter()
        .position(|n| n.el.tag == "html")
        .unwrap_or(0);
    let window = Window {
        wide: wide as f32,
        high: high.max(200) as f32,
        rem: 16.0,
    };
    let mut maker = Maker {
        dom: &dom,
        plain: &plain,
        sheets,
        holding: sheets.holding(window.wide, window.high),
        window,
    };
    // The size of the letters of `<html>` is what `rem` counts by.
    maker.window.rem = maker.look(top, &Look::first(), None).px.max(1.0);
    let mut made = Vec::new();
    maker.make(top, &Look::first(), None, &mut made);
    let mut layout = Layout {
        width: wide,
        height: 1,
        ..Layout::default()
    };
    let Some(mut body) = made.into_iter().find(|b| b.is_block()) else {
        return Shown {
            layout,
            behind: None,
        };
    };
    // The paper of the page is that of its outermost box, or else of its body.
    let papers = core::iter::once(&body).chain(body.kids.iter().filter(|k| k.at.is_some()));
    let mut behind = None;
    let mut from = None;
    for b in papers.take(2) {
        let ink = b
            .look
            .blend
            .map_or(b.look.paper, |l| l.from.over(b.look.paper));
        if ink.a > 0 && behind.is_none() {
            behind = Some(ink.over(Ink::rgba(255, 255, 255, 255)));
            from = Some(b.at);
        }
    }
    // A page that goes on past the window must not end in a box as high as it.
    if let Some(from) = from {
        let bare = |look: &Rc<Look>| {
            let mut bare = (**look).clone();
            if bare.blend.is_none() {
                bare.paper = Ink::NONE;
            }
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
    // The outermost boxes never cut the page off: the window scrolls instead.
    let mut open = (*body.look).clone();
    open.cut = false;
    if open.height == Len::Sum(0.0, 100.0) {
        open.height = Len::Auto;
        open.least[1] = Len::px(high as f32);
    }
    body.look = Rc::new(open);
    for kid in &mut body.kids {
        if kid.look.cut && kid.at.is_some_and(|at| dom.nodes[at].el.tag == "body") {
            let mut open = (*kid.look).clone();
            open.cut = false;
            kid.look = Rc::new(open);
        }
    }
    let mut flow = Flow::new((wide, high.max(200)));
    let page = flow.page(&body);
    let whole = PxRect::new(0, -LOWEST, wide, 2 * LOWEST);
    let mut painter = Painter {
        dom: &dom,
        layout: Layout::default(),
        cut: whole,
        whole,
        low: 0,
        depth: 0,
    };
    let inside = Inside {
        x: 0,
        y: 0,
        cut: whole,
        behind: behind.unwrap_or(Ink::rgba(255, 255, 255, 255)),
        fade: 1.0,
    };
    painter.under(&page, inside);
    painter.stack(&page, inside, false);
    let low = painter.low.max(page.y + page.h);
    layout.paints = painter.layout.paints;
    layout.interactive = painter.layout.interactive;
    layout.anchors = painter.layout.anchors;
    layout.height = low.clamp(1, LOWEST);
    Shown {
        layout,
        behind: behind.map(color),
    }
}

/// All the words painted, for tests and for those who listen.
pub fn words(layout: &Layout) -> String {
    let each = layout.paints.iter().filter_map(|p| match p {
        Paint::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    each.collect()
}
