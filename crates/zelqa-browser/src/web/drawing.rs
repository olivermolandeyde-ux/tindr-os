// SPDX-License-Identifier: Apache-2.0
//! The drawings that stand in pages (`<svg>`): what they hold is read into shapes, with
//! the colours the page's style gives them, and the shapes are drawn at the size the box
//! turns out to be.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use zelqa_draw::{Cap, Fill, Ink as Paint, Join, Matrix, Outline, Pen, Sheet, Stop};

use super::boxes::Maker;
use super::dom::{Child, Dom};
use super::look::{Display, Look};
use super::pictures::Pix;
use super::sheet::{Decl, declarations};
use super::value::{Ink, filled, ink};

/// The most shapes of one drawing, the most elements followed into each other, and the
/// largest a drawing is drawn, each way.
const MOST_SHAPES: usize = 2000;
const DEEPEST: usize = 24;
/// The most elements gone through in all of a page's drawings, those of `use` each time.
const MOST_PAGE_WALKED: usize = 100_000;
const LARGEST: i32 = 1600;
/// The most pixels gone over in one drawing, counting each shape's.
const MOST_WORK: u64 = 96 * 1024 * 1024;
/// The most corners of the pieces of one stroke.
const MOST_CORNERS: u64 = 400_000;
/// The most steps of all the outlines of a page's drawings, however often each is used.
pub const MOST_PAGE_STEPS: usize = 400_000;

#[derive(Debug, Clone)]
enum Color {
    None,
    Flat(Ink),
    /// A gradient of the page, by its `id`.
    Named(String, Ink),
}

/// How what is drawn looks; each is handed down to what is inside.
#[derive(Debug, Clone)]
struct Style {
    fill: Color,
    stroke: Color,
    fill_part: f32,
    stroke_part: f32,
    /// How much of all of it is seen: of the elements around it and its own.
    seen: f32,
    odd: bool,
    pen: Pen,
    /// Whether the stroke keeps its width however the drawing is stretched.
    keeps: bool,
    hidden: bool,
    /// Said to be nowhere, and the colour it says `currentColor` is.
    gone: bool,
    ink: Option<Ink>,
    /// The stroke is painted first, and the fill over it.
    under: bool,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            fill: Color::Flat(Ink::BLACK),
            stroke: Color::None,
            fill_part: 1.0,
            stroke_part: 1.0,
            seen: 1.0,
            odd: false,
            pen: Pen::default(),
            keeps: false,
            hidden: false,
            gone: false,
            ink: None,
            under: false,
        }
    }
}

#[derive(Debug, Clone)]
struct Gradient {
    radial: bool,
    /// `x1 y1 x2 y2`, or `cx cy r`.
    at: [f32; 4],
    /// Counted in the drawing's own measure, and not from the box of what it fills.
    own_measure: bool,
    by: Matrix,
    stops: Vec<Stop>,
}

#[derive(Debug)]
struct Shape {
    outline: Rc<Outline>,
    by: Matrix,
    style: Style,
    fill: Option<Gradient>,
    stroke: Option<Gradient>,
    words: Option<Words>,
}

/// Some words, and where the line they stand on begins.
#[derive(Debug, Clone)]
struct Words {
    text: String,
    look: Rc<Look>,
    at: (f32, f32),
}

/// Where the next words of a `<text>` go.
#[derive(Debug, Default)]
struct Quill {
    at: (f32, f32),
    /// The first of those that are to be moved together by where they are to be anchored,
    /// and how much of their width that is.
    first: usize,
    anchor: f32,
    /// Whether the last letter was a space.
    spaced: bool,
}

#[derive(Debug)]
pub struct Drawing {
    /// What of the drawing's own measure is seen: left, top, width and height.
    seen: Option<[f32; 4]>,
    /// Where it stands in a box of another shape, and whether it covers it.
    align: (f32, f32),
    cover: bool,
    stretch: bool,
    shapes: Vec<Shape>,
}

/// The numbers of a list such as `viewBox`.
fn numbers(text: &str) -> Vec<f32> {
    let each = text.split([' ', ',', '\n', '\t', '\r']);
    each.filter_map(|w| w.trim_end_matches("px").parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .take(32)
        .collect()
}

/// A length, where a share is of `whole`.
fn length(text: Option<&str>, whole: f32) -> f32 {
    let Some(text) = text else { return 0.0 };
    let text = text.trim();
    // The units of paper, at 96 pixels to the inch.
    let units = [
        ("px", 1.0),
        ("pt", 4.0 / 3.0),
        ("pc", 16.0),
        ("in", 96.0),
        ("cm", 37.795),
        ("mm", 3.7795),
    ];
    let value = match text.strip_suffix('%') {
        Some(share) => share.parse::<f32>().map(|v| v * whole / 100.0),
        None => {
            let found = units
                .iter()
                .find_map(|(u, k)| Some((text.strip_suffix(u)?, *k)));
            let (number, k) = found.unwrap_or((text, 1.0));
            number.trim().parse::<f32>().map(|v| v * k)
        }
    };
    value.ok().filter(|v| v.is_finite()).unwrap_or(0.0)
}

/// What `<svg>` says of the part that is seen, and how large it is by itself.
pub fn view_box(el: &crate::html::Element) -> Option<[f32; 4]> {
    let n = numbers(el.attr("viewbox")?);
    let all = <[f32; 4]>::try_from(n.get(..4)?).ok()?;
    (all[2] > 0.0 && all[3] > 0.0).then_some(all)
}

struct Reader<'m, 'a> {
    maker: &'m Maker<'a>,
    shapes: Vec<Shape>,
    steps: usize,
    /// How wide and high the measure is that shares are of.
    view: (f32, f32),
    /// Those that have been read, by their `id`.
    gradients: BTreeMap<String, Option<Gradient>>,
}

/// The measure shares of a length that is neither across nor down are of.
fn slant((w, h): (f32, f32)) -> f32 {
    zelqa_draw::sqrt((w * w + h * h) / 2.0)
}

impl Reader<'_, '_> {
    fn dom(&self) -> &Dom<'_> {
        self.maker.dom
    }

    /// The element with this `id`.
    fn named(&self, id: &str) -> Option<usize> {
        let mut held = self.maker.ids.borrow_mut();
        let ids = held.get_or_insert_with(|| {
            let mut ids = BTreeMap::new();
            for (at, node) in self.dom().nodes.iter().enumerate() {
                if let Some(id) = node.el.attr("id") {
                    ids.entry(String::from(id)).or_insert(at);
                }
            }
            ids
        });
        ids.get(id).copied()
    }

    /// The measure of the part `[x y w h]` of a drawing inside, placed at `at` as large as
    /// `size`, and how places in it are moved there.
    fn framed(
        &mut self,
        part: Option<[f32; 4]>,
        at: (f32, f32),
        size: (f32, f32),
        by: Matrix,
    ) -> (Matrix, (f32, f32)) {
        let by = by.of(Matrix::moved(at.0, at.1));
        match part {
            Some([x, y, w, h]) => {
                let k = (size.0 / w).min(size.1 / h);
                let by = by
                    .of(Matrix::moved(
                        (size.0 - w * k) / 2.0,
                        (size.1 - h * k) / 2.0,
                    ))
                    .of(Matrix::scaled(k, k))
                    .of(Matrix::moved(-x, -y));
                (by, (w, h))
            }
            None => (by, size),
        }
    }

    /// How element `at` looks, and what its style says of drawing.
    fn style(&self, at: usize, parent: &Look, from: &Style) -> (Rc<Look>, Style) {
        let look = self.maker.look(at, parent, None);
        let said = self.maker.said(at);
        let el = self.dom().nodes[at].el;
        let own = el.attr("style").map(declarations).unwrap_or_default();
        let value = |name: &str| -> Option<String> {
            let all = said.iter().flat_map(|s| s.iter()).chain(&own);
            let mut found: Option<&Decl> = None;
            for d in all.filter(|d| d.name == name) {
                if found.is_none_or(|f| d.important || !f.important) {
                    found = Some(d);
                }
            }
            let text = match found {
                Some(d) => d.value.as_str(),
                None => el.attr(name)?,
            };
            let text = match text.contains("var(") {
                true => filled(text, &look.names)?,
                false => String::from(text),
            };
            let text = text.trim();
            (text != "inherit").then(|| String::from(text))
        };
        let mut style = from.clone();
        // The older way to say the colour, where no rule says it.
        let ruled = said
            .iter()
            .flat_map(|s| s.iter())
            .chain(&own)
            .any(|d| d.name == "color");
        if ruled {
            style.ink = None;
        } else if let Some(said) = el
            .attr("color")
            .and_then(|c| ink(&c.to_ascii_lowercase(), look.ink))
        {
            style.ink = Some(said);
        }
        let current = style.ink.unwrap_or(look.ink);
        let color = |text: &str, was: &Color| {
            let lower = text.to_ascii_lowercase();
            if lower == "none" {
                return Color::None;
            }
            if lower == "currentcolor" {
                return Color::Flat(current);
            }
            if let Some(rest) = text.strip_prefix("url(")
                && let Some((inner, after)) = rest.split_once(')')
            {
                let id = inner.trim_matches(['"', '\'', ' ']).trim_start_matches('#');
                let other = ink(after.trim(), current).unwrap_or(Ink::NONE);
                return Color::Named(String::from(id), other);
            }
            ink(&lower, current).map_or_else(|| was.clone(), Color::Flat)
        };
        if let Some(v) = value("fill") {
            style.fill = color(&v, &style.fill);
        }
        if let Some(v) = value("stroke") {
            style.stroke = color(&v, &style.stroke);
        }
        let part = |v: String| {
            let v = v.trim();
            let v = match v.strip_suffix('%') {
                Some(p) => p.parse::<f32>().map(|p| p / 100.0),
                None => v.parse::<f32>(),
            };
            v.ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0))
        };
        if let Some(v) = value("fill-opacity").and_then(part) {
            style.fill_part = v;
        }
        if let Some(v) = value("stroke-opacity").and_then(part) {
            style.stroke_part = v;
        }
        // Of the element itself, not handed down but what it is part of.
        style.seen *= value("opacity").and_then(part).unwrap_or(1.0);
        if let Some(v) = value("fill-rule") {
            style.odd = v == "evenodd";
        }
        if let Some(v) = value("stroke-width") {
            let v = v.trim();
            let em = |unit: &str, of: f32| {
                v.strip_suffix(unit)?
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .map(|n| n * of)
            };
            let wide = em("rem", self.maker.window.rem)
                .or_else(|| em("em", look.px))
                .unwrap_or_else(|| length(Some(v), slant(self.view)));
            style.pen.wide = wide.max(0.0);
        }
        if let Some(v) = value("stroke-linecap") {
            style.pen.cap = match v.as_str() {
                "round" => Cap::Round,
                "square" => Cap::Square,
                _ => Cap::Flat,
            };
        }
        if let Some(v) = value("stroke-linejoin") {
            style.pen.join = match v.as_str() {
                "round" => Join::Round,
                "bevel" => Join::Cut,
                _ => Join::Sharp,
            };
        }
        if let Some(v) = value("stroke-miterlimit") {
            style.pen.sharpest = length(Some(&v), 1.0).max(1.0);
        }
        if let Some(v) = value("stroke-dasharray") {
            let of = slant(self.view);
            let each = v.split([' ', ',']).filter(|w| !w.is_empty()).take(32);
            style.pen.dashes = each.map(|w| length(Some(w), of)).collect();
        }
        if let Some(v) = value("stroke-dashoffset") {
            style.pen.from = length(Some(&v), 100.0);
        }
        if let Some(v) = value("paint-order") {
            style.under = v.trim_start().starts_with("stroke");
        }
        if let Some(v) = value("vector-effect") {
            style.keeps = v == "non-scaling-stroke";
        }
        style.hidden = from.hidden || look.hidden;
        if let Some(v) = value("visibility") {
            style.hidden = v != "visible";
        }
        style.gone = value("display").is_some_and(|v| v == "none");
        (look, style)
    }

    /// How element `at` looks where it stands, and the colour said there by an element
    /// itself. A gradient's colours are those of its own place, not of who uses it.
    fn standing(&self, at: usize) -> (Rc<Look>, Option<Ink>) {
        let mut line = Vec::from([at]);
        while let Some(up) = self.dom().nodes[line[line.len() - 1]].parent {
            line.push(up);
        }
        let mut look = Rc::new(Look::first());
        let mut color = None;
        for &here in line.iter().rev() {
            look = self.maker.look(here, &look, None);
            let el = self.dom().nodes[here].el;
            let style = el.attr("style").map(declarations).unwrap_or_default();
            let ruled = self
                .maker
                .said(here)
                .into_iter()
                .flat_map(|s| s.iter())
                .chain(&style);
            if ruled.into_iter().any(|d| d.name == "color") {
                color = None;
            } else if let Some(said) = el
                .attr("color")
                .and_then(|c| ink(&c.to_ascii_lowercase(), look.ink))
            {
                color = Some(said);
            }
        }
        (look, color)
    }

    /// What the elements around the drawing hand down to it.
    fn handed_down(&self, at: usize) -> Style {
        let mut line = Vec::new();
        let mut up = self.dom().nodes[at].parent;
        while let Some(here) = up {
            line.push(here);
            up = self.dom().nodes[here].parent;
        }
        let mut look = Rc::new(Look::first());
        let mut style = Style::default();
        for &here in line.iter().rev() {
            let (own, next) = self.style(here, &look, &style);
            (look, style) = (own, next);
            // How much is seen of them, and whether they are, is the layout's to say.
            (style.seen, style.gone, style.hidden) = (1.0, false, false);
        }
        style
    }

    fn gradient(&self, id: &str, depth: usize) -> Option<Gradient> {
        let at = self.named(id)?;
        let el = self.dom().nodes[at].el;
        let radial = match el.tag.as_str() {
            "lineargradient" => false,
            "radialgradient" => true,
            _ => return None,
        };
        // Its stops may be those of another.
        let link = el
            .attr("href")
            .or_else(|| el.attr("xlink:href"))
            .and_then(|h| h.strip_prefix('#'));
        let other = (depth < 4)
            .then(|| link.and_then(|id| self.gradient(id, depth + 1)))
            .flatten();
        let own_measure = match el.attr("gradientunits") {
            Some(v) => v == "userSpaceOnUse",
            None => other.as_ref().is_some_and(|o| o.own_measure),
        };
        // What it does not say itself, the one it points to may.
        let said = |name: &str| {
            let mut from = Some(el);
            for _ in 0..4 {
                let here = from?;
                if let Some(v) = here.attr(name) {
                    return Some(v);
                }
                let link = here.attr("href").or_else(|| here.attr("xlink:href"));
                let id = link.and_then(|h| h.strip_prefix('#'))?;
                from = self.named(id).map(|at| self.dom().nodes[at].el);
            }
            None
        };
        let view = self.view;
        let coord = |name: &str, fallback: f32| {
            let of = match name {
                _ if !own_measure => 1.0,
                "x1" | "x2" | "cx" => view.0,
                "y1" | "y2" | "cy" => view.1,
                _ => slant(view),
            };
            said(name).map(|v| {
                let v = v.trim();
                match v.strip_suffix('%') {
                    Some(p) => p.parse::<f32>().unwrap_or(0.0) / 100.0 * of,
                    None => v.parse::<f32>().unwrap_or(fallback),
                }
            })
        };
        let at_values = match radial {
            false => [
                coord("x1", 0.0).unwrap_or(0.0),
                coord("y1", 0.0).unwrap_or(0.0),
                coord("x2", 1.0).unwrap_or(1.0),
                coord("y2", 0.0).unwrap_or(0.0),
            ],
            true => [
                coord("cx", 0.5).unwrap_or(0.5),
                coord("cy", 0.5).unwrap_or(0.5),
                coord("r", 0.5).unwrap_or(0.5),
                0.0,
            ],
        };
        let mut stops = Vec::new();
        let (look, color) = self.standing(at);
        for child in &self.dom().nodes[at].children {
            let Child::Element(inner) = child else {
                continue;
            };
            let el = self.dom().nodes[*inner].el;
            if el.tag != "stop" || stops.len() >= 64 {
                continue;
            }
            let own = self.maker.look(*inner, &look, None);
            let current = color.unwrap_or(own.ink);
            let said = self.maker.said(*inner);
            let style = el.attr("style").map(declarations).unwrap_or_default();
            let value = |name: &str| {
                let mut all = said.iter().flat_map(|s| s.iter()).chain(&style);
                let found = all.rfind(|d| d.name == name);
                let text = found.map(|d| d.value.as_str()).or_else(|| el.attr(name))?;
                match text.contains("var(") {
                    true => filled(text, &own.names),
                    false => Some(String::from(text)),
                }
            };
            let color = value("stop-color")
                .and_then(|v| {
                    let v = v.trim().to_ascii_lowercase();
                    match v.as_str() {
                        "currentcolor" => Some(current),
                        v => ink(v, current),
                    }
                })
                .unwrap_or(Ink::BLACK);
            let part = value("stop-opacity").map_or(1.0, |v| length(Some(&v), 1.0).clamp(0.0, 1.0));
            let offset = el.attr("offset").map_or(0.0, |v| {
                let v = v.trim();
                match v.strip_suffix('%') {
                    Some(p) => p.parse::<f32>().unwrap_or(0.0) / 100.0,
                    None => v.parse::<f32>().unwrap_or(0.0),
                }
            });
            let last = stops.last().map_or(0.0, |s: &Stop| s.at);
            stops.push(Stop {
                at: offset.clamp(0.0, 1.0).max(last),
                ink: [color.r, color.g, color.b, (f32::from(color.a) * part) as u8],
            });
        }
        if stops.is_empty() {
            stops = other.as_ref().map(|o| o.stops.clone()).unwrap_or_default();
        }
        let by = el
            .attr("gradienttransform")
            .and_then(Matrix::read)
            .unwrap_or_default();
        Some(Gradient {
            radial,
            at: at_values,
            own_measure,
            by,
            stops,
        })
    }

    /// The outline of element `at`, read once however often it is used.
    fn outline(&self, at: usize, make: impl FnOnce() -> Outline) -> Rc<Outline> {
        if let Some(held) = self.maker.outlines.borrow().get(&at) {
            return held.clone();
        }
        let made = Rc::new(make());
        self.maker.outlines.borrow_mut().insert(at, made.clone());
        made
    }

    fn named_paint(&mut self, color: &Color) -> Option<Gradient> {
        let Color::Named(id, _) = color else {
            return None;
        };
        if let Some(held) = self.gradients.get(id) {
            return held.clone();
        }
        let made = self.gradient(id, 0);
        self.gradients.insert(id.clone(), made.clone());
        made
    }

    fn add(&mut self, at: usize, outline: Rc<Outline>, by: Matrix, style: &Style) {
        if style.hidden || outline.0.is_empty() || self.shapes.len() >= MOST_SHAPES {
            return;
        }
        let left = self.maker.steps_left.get();
        let Some(left) = left.checked_sub(outline.0.len()) else {
            return;
        };
        self.maker.steps_left.set(left);
        let mut style = style.clone();
        let own_long = self.dom().nodes[at].el.attr("pathlength");
        let own_long = own_long.and_then(|v| v.trim().parse::<f32>().ok());
        if let Some(own_long) = own_long.filter(|v| *v > 0.0 && !style.pen.dashes.is_empty()) {
            // Its dashes are counted as if it were so long.
            let long: f32 = outline
                .straight(Matrix::default(), 1.0)
                .iter()
                .map(|(spots, closed)| {
                    let back = spots.first().filter(|_| *closed);
                    let each = spots.iter().skip(1).chain(back).zip(spots);
                    each.map(|(b, a)| {
                        zelqa_draw::sqrt((b.0 - a.0) * (b.0 - a.0) + (b.1 - a.1) * (b.1 - a.1))
                    })
                    .sum::<f32>()
                })
                .sum();
            let k = long / own_long;
            style.pen.from *= k;
            for dash in &mut style.pen.dashes {
                *dash *= k;
            }
        }
        let fill = self.named_paint(&style.fill);
        let stroke = self.named_paint(&style.stroke);
        self.shapes.push(Shape {
            outline,
            by,
            style,
            fill,
            stroke,
            words: None,
        });
    }

    /// Takes in element `at`, and what is inside it.
    fn walk(&mut self, at: usize, parent: &Look, from: &Style, by: Matrix, depth: usize) {
        self.steps += 1;
        // Also all of a page's drawings together may only be gone through so much.
        let gone = self.maker.walked.get() + 1;
        self.maker.walked.set(gone);
        if depth > DEEPEST || self.steps > 10_000 || gone > MOST_PAGE_WALKED {
            return;
        }
        let el = self.dom().nodes[at].el;
        match el.tag.as_str() {
            "defs" | "title" | "desc" | "metadata" | "style" | "script" | "lineargradient"
            | "radialgradient" | "clippath" | "mask" | "pattern" | "marker" | "filter"
            | "symbol" => return,
            _ => {}
        }
        let (look, style) = self.style(at, parent, from);
        if look.display == Display::None || style.gone {
            return;
        }
        let by = match el.attr("transform").and_then(Matrix::read) {
            Some(own) => {
                // What it turns and stretches round.
                let origin = numbers(el.attr("transform-origin").unwrap_or(""));
                let (x, y) = match origin[..] {
                    [x, y, ..] => (x, y),
                    _ => (0.0, 0.0),
                };
                let own = Matrix::moved(x, y).of(own).of(Matrix::moved(-x, -y));
                by.of(own)
            }
            None => by,
        };
        let view = self.view;
        let rem = self.maker.window.rem;
        let value = |name: &str| {
            let letters = |unit: &str, of: f32| {
                let v = el.attr(name)?.trim().strip_suffix(unit)?.trim();
                v.parse::<f32>().ok().map(|n| n * of)
            };
            if let Some(size) = letters("rem", rem).or_else(|| letters("em", look.px)) {
                return size;
            }
            let of = match name {
                "x" | "cx" | "x1" | "x2" | "width" | "rx" => view.0,
                "y" | "cy" | "y1" | "y2" | "height" | "ry" => view.1,
                _ => slant(view),
            };
            length(el.attr(name), of)
        };
        match el.tag.as_str() {
            "path" => {
                let outline = self.outline(at, || Outline::read(el.attr("d").unwrap_or("")));
                self.add(at, outline, by, &style);
            }
            "rect" => {
                let (rx, ry) = (el.attr("rx"), el.attr("ry"));
                // Said once, it goes for both ways.
                let round = (
                    length(rx.or(ry), if rx.is_some() { view.0 } else { view.1 }),
                    length(ry.or(rx), if ry.is_some() { view.1 } else { view.0 }),
                );
                let outline = Rc::new(Outline::rect(
                    value("x"),
                    value("y"),
                    value("width"),
                    value("height"),
                    round,
                ));
                self.add(at, outline, by, &style);
            }
            "circle" => {
                let r = value("r");
                let outline = Rc::new(Outline::ellipse((value("cx"), value("cy")), r, r));
                self.add(at, outline, by, &style);
            }
            "ellipse" => {
                let outline = Rc::new(Outline::ellipse(
                    (value("cx"), value("cy")),
                    value("rx"),
                    value("ry"),
                ));
                self.add(at, outline, by, &style);
            }
            "line" => {
                let mut outline = Outline::default();
                outline
                    .0
                    .push(zelqa_draw::Step::Move((value("x1"), value("y1"))));
                outline
                    .0
                    .push(zelqa_draw::Step::Line((value("x2"), value("y2"))));
                // A line has nothing to fill.
                let mut style = style.clone();
                style.fill = Color::None;
                self.add(at, Rc::new(outline), by, &style);
            }
            "polyline" | "polygon" => {
                let text = el.attr("points").unwrap_or("");
                let outline = self.outline(at, || Outline::points(text, el.tag == "polygon"));
                self.add(at, outline, by, &style);
            }
            "use" => {
                let link = el.attr("href").or_else(|| el.attr("xlink:href"));
                let Some(of) = link
                    .and_then(|h| h.strip_prefix('#'))
                    .and_then(|id| self.named(id))
                else {
                    return;
                };
                let place = (value("x"), value("y"));
                let other = self.dom().nodes[of].el;
                if other.tag == "symbol" || other.tag == "svg" {
                    // Its own measure, as large as `use` says or else the whole of this.
                    let said = |name: &str, of: f32| {
                        let said = el.attr(name).or_else(|| other.attr(name));
                        let letters = |unit: &str, times: f32| {
                            let n = said?.trim().strip_suffix(unit)?.trim();
                            n.parse::<f32>().ok().map(|n| n * times)
                        };
                        let in_letters = letters("rem", rem).or_else(|| letters("em", look.px));
                        let size = in_letters.unwrap_or_else(|| length(said, of));
                        if size > 0.0 { size } else { of }
                    };
                    let size = (said("width", view.0), said("height", view.1));
                    let (inner, measure) = self.framed(view_box(other), place, size, by);
                    let (look, style) = self.style(of, &look, &style);
                    let was = core::mem::replace(&mut self.view, measure);
                    self.children(of, &look, &style, inner, depth + 1);
                    self.view = was;
                } else {
                    let by = by.of(Matrix::moved(place.0, place.1));
                    self.walk(of, &look, &style, by, depth + 1);
                }
            }
            "svg" => {
                let size = |name: &str, of: f32| {
                    let size = length(el.attr(name), of);
                    if size > 0.0 { size } else { of }
                };
                let size = (size("width", view.0), size("height", view.1));
                let (inner, measure) =
                    self.framed(view_box(el), (value("x"), value("y")), size, by);
                let was = core::mem::replace(&mut self.view, measure);
                self.children(at, &look, &style, inner, depth + 1);
                self.view = was;
            }
            "text" => {
                let mut pen = Quill {
                    first: self.shapes.len(),
                    spaced: true,
                    ..Quill::default()
                };
                self.words(at, (&look, &style), by, &mut pen, 0);
                self.anchored(&pen);
            }
            "g" | "a" => self.children(at, &look, &style, by, depth + 1),
            // The first that would be drawn, and no other.
            "switch" => {
                let first = self.dom().nodes[at].children.iter().find_map(|c| match c {
                    Child::Element(k) => Some(*k),
                    Child::Text(_) => None,
                });
                if let Some(k) = first {
                    self.walk(k, &look, &style, by, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// Moves the words since the last that said where they stand by how wide they are.
    fn anchored(&mut self, pen: &Quill) {
        let Some(from) = self.shapes.get(pen.first).and_then(|s| s.words.as_ref()) else {
            return;
        };
        let by = (pen.at.0 - from.at.0) * pen.anchor;
        for shape in &mut self.shapes[pen.first..] {
            if let Some(words) = &mut shape.words {
                words.at.0 -= by;
            }
        }
    }

    /// The words of `<text>` or a `<tspan>` in it.
    fn words(
        &mut self,
        at: usize,
        (look, style): (&Rc<Look>, &Style),
        by: Matrix,
        pen: &mut Quill,
        depth: usize,
    ) {
        let el = self.dom().nodes[at].el;
        let view = self.view;
        // The first of a list is where all of it begins: each letter by itself is rare.
        let place = |name: &str, of: f32| -> Option<f32> {
            let first = el.attr(name)?.split([' ', ',']).find(|w| !w.is_empty())?;
            Some(match first.strip_suffix("em") {
                Some(ems) => ems.parse::<f32>().ok()? * look.px,
                None => length(Some(first), of),
            })
        };
        let (x, y) = (place("x", view.0), place("y", view.1));
        let said = self.maker.said(at);
        let own = el.attr("style").map(declarations).unwrap_or_default();
        let value = |name: &str| {
            let mut found = said.iter().flat_map(|s| s.iter()).chain(&own);
            let found = found.rfind(|d| d.name == name);
            found.map(|d| d.value.as_str()).or_else(|| el.attr(name))
        };
        let anchor = value("text-anchor").map(|v| match v.trim() {
            "middle" => 0.5,
            "end" => 1.0,
            _ => 0.0,
        });
        let hangs = value("dominant-baseline").or_else(|| value("alignment-baseline"));
        let lower = match hangs.map(str::trim) {
            Some("middle" | "central") => 0.35 * look.px,
            Some("hanging" | "text-before-edge") => 0.8 * look.px,
            Some("text-after-edge" | "ideographic") => -0.2 * look.px,
            _ => 0.0,
        };
        let (dx, dy) = (place("dx", view.0), place("dy", view.1));
        if x.is_some() || depth == 0 {
            self.anchored(pen);
            (pen.first, pen.spaced) = (self.shapes.len(), true);
        }
        if let Some(anchor) = anchor {
            pen.anchor = anchor;
        }
        pen.at = (x.unwrap_or(pen.at.0), y.unwrap_or(pen.at.1));
        pen.at.0 += dx.unwrap_or(0.0);
        pen.at.1 += dy.unwrap_or(0.0);
        let kids: Vec<Result<usize, String>> = self.dom().nodes[at]
            .children
            .iter()
            .map(|c| match c {
                Child::Element(k) => Ok(*k),
                Child::Text(text) => Err(String::from(&**text)),
            })
            .collect();
        for kid in kids {
            let text = match kid {
                Ok(k) => {
                    let tag = self.dom().nodes[k].el.tag.as_str();
                    if depth < DEEPEST && matches!(tag, "tspan" | "a" | "textpath") {
                        let (inner, own) = self.style(k, look, style);
                        if !own.gone {
                            self.words(k, (&inner, &own), by, pen, depth + 1);
                        }
                    }
                    continue;
                }
                Err(text) => text,
            };
            // Spaces are one, and none where the words begin.
            let mut shown = String::new();
            for c in text.chars() {
                if c.is_ascii_whitespace() {
                    if !core::mem::replace(&mut pen.spaced, true) {
                        shown.push(' ');
                    }
                } else {
                    shown.push(c);
                    pen.spaced = false;
                }
            }
            if shown.is_empty() || self.shapes.len() >= MOST_SHAPES {
                continue;
            }
            let look = self.maker.lettered(&shown, look);
            let wide = super::boxes::wide(&shown, &look) as f32 / zelqa_gfx::FP as f32;
            let left = self.maker.steps_left.get();
            let Some(left) = left.checked_sub(8 * shown.len()) else {
                return;
            };
            self.maker.steps_left.set(left);
            let fill = self.named_paint(&style.fill);
            if !style.hidden {
                self.shapes.push(Shape {
                    outline: Rc::default(),
                    by,
                    style: style.clone(),
                    fill,
                    stroke: None,
                    words: Some(Words {
                        text: shown,
                        look,
                        at: (pen.at.0, pen.at.1 + lower),
                    }),
                });
            }
            pen.at.0 += wide;
        }
    }

    fn children(&mut self, at: usize, look: &Look, style: &Style, by: Matrix, depth: usize) {
        let inner: Vec<usize> = self.dom().nodes[at]
            .children
            .iter()
            .filter_map(|c| match c {
                Child::Element(k) => Some(*k),
                Child::Text(_) => None,
            })
            .collect();
        for k in inner {
            self.walk(k, look, style, by, depth);
        }
    }
}

/// Reads the drawing of `<svg>` element `at`, which looks like `look`.
pub fn read(maker: &Maker<'_>, at: usize, look: &Look, shown: (f32, f32)) -> Drawing {
    let el = maker.dom.nodes[at].el;
    let ratio = el.attr("preserveaspectratio").unwrap_or("").trim();
    let part = |name: &str| {
        if ratio.contains(&alloc::format!("{name}Min")) {
            0.0
        } else if ratio.contains(&alloc::format!("{name}Max")) {
            1.0
        } else {
            0.5
        }
    };
    // Without a viewBox its measure is that of the box it is shown in.
    let view = view_box(el).map_or(shown, |[.., w, h]| (w, h));
    let mut reader = Reader {
        maker,
        shapes: Vec::new(),
        steps: 0,
        view,
        gradients: BTreeMap::new(),
    };
    let around = reader.handed_down(at);
    let (_, style) = reader.style(at, look, &around);
    reader.children(at, look, &style, Matrix::default(), 0);
    Drawing {
        seen: view_box(el),
        align: (part("x"), part("Y")),
        cover: ratio.ends_with("slice"),
        stretch: ratio.starts_with("none"),
        shapes: reader.shapes,
    }
}

fn inked(
    color: &Color,
    gradient: Option<&Gradient>,
    bounds: Option<[f32; 4]>,
    by: Matrix,
) -> Option<Paint> {
    match (color, gradient) {
        (Color::None, _) => None,
        (Color::Flat(c), _) => Some(Paint::Flat([c.r, c.g, c.b, c.a])),
        (Color::Named(_, other), None) => {
            (other.a > 0).then_some(Paint::Flat([other.r, other.g, other.b, other.a]))
        }
        (Color::Named(_, other), Some(g)) => {
            let flat = !g.own_measure && bounds.is_none_or(|[x0, y0, x1, y1]| x1 <= x0 || y1 <= y0);
            if flat {
                return (other.a > 0).then_some(Paint::Flat([other.r, other.g, other.b, other.a]));
            }
            let around = match g.own_measure {
                true => by,
                false => {
                    let [x0, y0, x1, y1] = bounds?;
                    by.of(Matrix::moved(x0, y0))
                        .of(Matrix::scaled(x1 - x0, y1 - y0))
                }
            };
            let to = around.of(g.by).undone()?;
            let stops = g.stops.clone();
            Some(match g.radial {
                false => Paint::Along {
                    from: (g.at[0], g.at[1]),
                    till: (g.at[2], g.at[3]),
                    stops,
                    to,
                },
                true => Paint::Out {
                    middle: (g.at[0], g.at[1]),
                    far: g.at[2],
                    inner: ((g.at[0], g.at[1]), 0.0),
                    stops,
                    to,
                },
            })
        }
    }
}

impl Drawing {
    /// The drawing at `w` by `h` pixels, as far as it is not too large to be drawn.
    pub fn draw(&self, w: i32, h: i32, left: &mut u64) -> Option<Pix> {
        if w <= 0 || h <= 0 || self.shapes.is_empty() {
            return None;
        }
        let shrink = (LARGEST as f32 / w.max(h) as f32).min(1.0);
        let (w, h) = (
            ((w as f32 * shrink) as i32).max(1),
            ((h as f32 * shrink) as i32).max(1),
        );
        let base = match self.seen {
            Some([x, y, vw, vh]) => {
                let (mut kx, mut ky) = (w as f32 / vw, h as f32 / vh);
                if !self.stretch {
                    let k = if self.cover { kx.max(ky) } else { kx.min(ky) };
                    (kx, ky) = (k, k);
                }
                let (left, top) = (
                    (w as f32 - vw * kx) * self.align.0,
                    (h as f32 - vh * ky) * self.align.1,
                );
                Matrix::moved(left, top)
                    .of(Matrix::scaled(kx, ky))
                    .of(Matrix::moved(-x, -y))
            }
            None => Matrix::scaled(shrink, shrink),
        };
        let mut sheet = Sheet::new(w, h);
        let mut work = 0u64;
        'shapes: for shape in &self.shapes {
            let by = base.of(shape.by);
            if let Some(words) = &shape.words {
                written(&mut sheet, words, shape, by);
                continue;
            }
            let lines = shape.outline.straight(by, 1.0);
            let s = &shape.style;
            let bounds = shape.outline.bounds();
            let spots: u64 = lines.iter().map(|c| c.0.len() as u64).sum();
            // What a fill or a stroke goes over: its box, and each side on every row.
            let price = |all: &[Vec<(f32, f32)>]| {
                let mut around = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                let mut rows = 0.0f32;
                for piece in all {
                    let next = piece.iter().skip(1).chain(piece.first());
                    for (a, b) in piece.iter().zip(next) {
                        let (top, low) = (a.1.min(b.1).max(0.0), a.1.max(b.1).min(h as f32));
                        rows += (low - top).max(0.0);
                        around = [
                            around[0].min(a.0),
                            around[1].min(a.1),
                            around[2].max(a.0),
                            around[3].max(a.1),
                        ];
                    }
                }
                let across = around[2].min(w as f32) - around[0].max(0.0);
                let down = around[3].min(h as f32) - around[1].max(0.0);
                (across.max(0.0) * down.max(0.0)) as u64 + (rows as u64).saturating_mul(64)
            };
            let mut spend = |cost: u64| {
                work = work.saturating_add(cost);
                if work > MOST_WORK || cost > *left {
                    return false;
                }
                *left -= cost;
                true
            };
            // The stroke is under the fill when the page says so.
            for stroke_now in [s.under, !s.under] {
                if stroke_now {
                    if let Some(paint) = inked(&s.stroke, shape.stroke.as_ref(), bounds, by) {
                        let size = if s.keeps { 1.0 } else { by.size() };
                        let mut pen = s.pen.clone();
                        pen.wide *= size;
                        pen.from *= size;
                        for d in &mut pen.dashes {
                            *d *= size;
                        }
                        // A wide round stroke has many corners at every spot of its line.
                        let round = pen.cap == Cap::Round || pen.join == Join::Round;
                        let each = if round {
                            16 + (pen.wide as u64).min(180)
                        } else {
                            8
                        };
                        if spots.saturating_mul(each) > MOST_CORNERS {
                            break 'shapes;
                        }
                        let all = pen.along(&lines, 1.0);
                        if !spend(price(&all)) {
                            break 'shapes;
                        }
                        sheet.fill(&all, Fill::Round, &paint, s.stroke_part * s.seen, None);
                    }
                } else {
                    if let Some(paint) = inked(&s.fill, shape.fill.as_ref(), bounds, by) {
                        let all: Vec<_> = lines.iter().map(|c| c.0.clone()).collect();
                        if !spend(price(&all)) {
                            break 'shapes;
                        }
                        let how = if s.odd { Fill::Odd } else { Fill::Round };
                        sheet.fill(&all, how, &paint, s.fill_part * s.seen, None);
                    }
                }
            }
        }
        Some(Pix {
            w: sheet.w,
            h: sheet.h,
            wide: sheet.w,
            px: sheet.px,
        })
    }
}

/// Writes some words on the sheet.
fn written(sheet: &mut Sheet, words: &Words, shape: &Shape, by: Matrix) {
    let ink = match (&shape.style.fill, &shape.fill) {
        (Color::None, _) => return,
        (Color::Flat(ink), _) => *ink,
        // Words are of one colour: the one in the middle of those it goes over in.
        (Color::Named(..), Some(g)) if !g.stops.is_empty() => {
            let [r, g, b, a] = g.stops[g.stops.len() / 2].ink;
            Ink { r, g, b, a }
        }
        (Color::Named(_, other), _) => *other,
    };
    let seen = shape.style.fill_part * shape.style.seen * f32::from(ink.a) / 255.0;
    if seen <= 0.0 {
        return;
    }
    let (w, h) = (sheet.w, sheet.h);
    letters_on(
        &words.text,
        &words.look,
        words.at,
        by,
        (w, h),
        &mut |x, y, covers| {
            let px = &mut sheet.px[(y * w + x) as usize];
            let part = covers * seen;
            let mix = |n: u32, own: u8| {
                let was = (*px >> n & 255) as f32;
                (super::value::round(f32::from(own) * part + was * (1.0 - part)) as u32).min(255)
                    << n
            };
            *px = mix(0, ink.b) | mix(8, ink.g) | mix(16, ink.r) | mix(24, 255);
        },
    );
}

/// Writes `text` from `place` on, `by` leading to the pixels of a picture `w` by `h`:
/// gives each place in it, and how much of it is covered.
pub(super) fn letters_on(
    text: &str,
    look: &Look,
    place: (f32, f32),
    by: Matrix,
    (w, h): (i32, i32),
    plot: &mut dyn FnMut(i32, i32, f32),
) {
    use crate::layout::{Fine, font_style};
    use zelqa_gfx::{FP, Typeface};
    let size = look.px * by.size();
    if !(0.5..2000.0).contains(&size) {
        return;
    }
    let style = font_style(
        super::value::round(size).max(1) as u32,
        look.bold,
        look.tracking(),
    );
    let fine = (size * 256.0) as u32;
    let face = super::boxes::face_of(look);
    let draw = |x: i32, y: i32, plot: &mut dyn FnMut(i32, i32, u8)| match &look.own {
        Some(own) => {
            let face = Fine {
                face: own,
                size: fine,
            };
            face.draw_text(text, x, y, &style, plot);
        }
        None => {
            let face = Fine {
                face: &face.stack(),
                size: fine,
            };
            face.draw_text(text, x, y, &style, plot);
        }
    };
    let mut put = |x: i32, y: i32, covers: f32| {
        if x >= 0 && y >= 0 && x < w && y < h {
            plot(x, y, covers);
        }
    };
    let from = by.at(place);
    let [a, b, ..] = by.0;
    if a > 0.0 && (-0.001..0.001).contains(&(b / a)) {
        let fp = |v: f32| (v * FP as f32) as i32;
        let base = super::value::round(from.1) * FP;
        draw(fp(from.0), base, &mut |x, y, own| {
            put(x, y, f32::from(own) / 255.0);
        });
        return;
    }
    // Turned, they are written straight first, and each point is fetched from there.
    let long = super::boxes::wide(text, look) as f32 / FP as f32 * by.size();
    let (wide, over, high) = (
        long as i32 + 4,
        (size * 1.1) as i32 + 1,
        (size * 1.5) as i32 + 2,
    );
    if wide > 2 * LARGEST || high > LARGEST {
        return;
    }
    let mut own = alloc::vec![0u8; (wide * high) as usize];
    draw(0, over * FP, &mut |x, y, v| {
        if x >= 0 && y >= 0 && x < wide && y < high {
            let at = &mut own[(y * wide + x) as usize];
            *at = (*at).max(v);
        }
    });
    let k = by.size();
    let to = Matrix::moved(from.0, from.1)
        .of(Matrix([by.0[0], by.0[1], by.0[2], by.0[3], 0.0, 0.0]))
        .of(Matrix::scaled(1.0 / k, 1.0 / k))
        .of(Matrix::moved(0.0, -over as f32));
    let Some(back) = to.undone() else {
        return;
    };
    let corners = [(0, 0), (wide, 0), (0, high), (wide, high)];
    let corners = corners.map(|(x, y)| to.at((x as f32, y as f32)));
    let span = |of: fn(&(f32, f32)) -> f32, most: i32| {
        let low = corners.iter().map(of).fold(f32::MAX, f32::min);
        let high = corners.iter().map(of).fold(f32::MIN, f32::max);
        (low as i32 - 1).max(0)..(high as i32 + 2).min(most)
    };
    let at = |x: i32, y: i32| match x >= 0 && y >= 0 && x < wide && y < high {
        true => f32::from(own[(y * wide + x) as usize]) / 255.0,
        false => 0.0,
    };
    for y in span(|c| c.1, h) {
        for x in span(|c| c.0, w) {
            let (fx, fy) = back.at((x as f32 + 0.5, y as f32 + 0.5));
            let (fx, fy) = (fx - 0.5, fy - 0.5);
            let (ix, iy) = (super::value::floor(fx), super::value::floor(fy));
            let (px, py) = (fx - ix as f32, fy - iy as f32);
            let top = at(ix, iy) * (1.0 - px) + at(ix + 1, iy) * px;
            let low = at(ix, iy + 1) * (1.0 - px) + at(ix + 1, iy + 1) * px;
            let covers = top * (1.0 - py) + low * py;
            if covers > 0.0 {
                put(x, y, covers);
            }
        }
    }
}
