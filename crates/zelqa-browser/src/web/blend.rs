// SPDX-License-Identifier: Apache-2.0
//! Colours that go over into each other: straight across a box in any direction, or out
//! from a point in it.

use alloc::rc::Rc;
use alloc::vec::Vec;
use zelqa_design::Color;

use super::sheet::split_top;
use super::value::{Ink, Len, Units, ink, length, number};
use crate::layout::{PxRect, Run, Stop};

/// The end of the last colour, in the parts [`Stop::at`] counts by.
pub const WHOLE: i32 = 65_536;
const FP: f32 = 256.0;

#[derive(Debug, Clone, PartialEq)]
enum Way {
    /// How far right and how far down each step goes.
    Along(f32, f32),
    /// Round a point, from this many degrees past straight up.
    Round(f32, (Len, Len)),
    /// To a corner: right or left, and down or up.
    Corner(f32, f32),
    Out {
        circle: bool,
        at: (Len, Len),
        size: Size,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum Size {
    NearSide,
    FarSide,
    NearCorner,
    FarCorner,
    Said(Len, Option<Len>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Blend {
    /// A picture in its place, by where it is: see [`super::pictures::told`].
    pub picture: Option<Rc<str>>,
    way: Way,
    stops: Vec<(Option<Len>, Ink)>,
    pub repeats: bool,
}

/// The sine and cosine of `degrees`, closely enough for a box as wide as a screen.
pub fn turned(degrees: f32) -> (f32, f32) {
    let part = |degrees: f32| {
        let mut d = degrees % 360.0;
        if d < 0.0 {
            d += 360.0;
        }
        let sign = if d >= 180.0 { -1.0 } else { 1.0 };
        let d = if d >= 180.0 { d - 180.0 } else { d };
        let d = if d > 90.0 { 180.0 - d } else { d };
        let x = d * core::f32::consts::PI / 180.0;
        let y = x * x;
        sign * x * (1.0 - y / 6.0 * (1.0 - y / 20.0 * (1.0 - y / 42.0 * (1.0 - y / 72.0))))
    };
    (part(degrees), part(degrees + 90.0))
}

fn root(v: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let mut guess = if v > 1.0 { v } else { 1.0 };
    for _ in 0..24 {
        guess = (guess + v / guess) / 2.0;
    }
    guess
}

/// The blends and pictures `raw` names, the one on top first; `value` is the same in small
/// letters. A layer with neither is there too, since the others are counted by it, unless
/// none has any.
pub fn blends(raw: &str, value: &str, units: &Units, current: Ink) -> Vec<Blend> {
    let each = split_top(value, ',').into_iter().zip(split_top(raw, ','));
    let mut any = false;
    let each = each.take(16).map(|(one, raw)| {
        let picture = super::pictures::address(raw).map(Rc::from);
        let found = match picture {
            Some(picture) => Some(Blend {
                picture: Some(picture),
                way: Way::Along(0.0, 1.0),
                stops: Vec::new(),
                repeats: false,
            }),
            None => blend(one, units, current),
        };
        any |= found.is_some();
        found.unwrap_or(Blend {
            picture: None,
            way: Way::Along(0.0, 1.0),
            stops: Vec::new(),
            repeats: false,
        })
    });
    let all: Vec<Blend> = each.collect();
    if any { all } else { Vec::new() }
}

fn blend(text: &str, units: &Units, current: Ink) -> Option<Blend> {
    let at = text.find("gradient(")?;
    let inner = &text[at + 9..];
    let mut depth = 1;
    let close = inner.bytes().position(|b| {
        depth += i32::from(b == b'(') - i32::from(b == b')');
        depth == 0
    })?;
    let mut parts = split_top(&inner[..close], ',');
    let head = parts.first()?.trim();
    let kind = &text[..at];
    // One that has no colour first says how the blend goes.
    let is_ink = |part: &str| {
        split_top(part, ' ')
            .iter()
            .any(|w| ink(w, current).is_some())
    };
    let head = if is_ink(head) {
        ""
    } else {
        parts.remove(0).trim()
    };
    let mut stops = Vec::new();
    for part in parts.iter().take(64) {
        let words = split_top(part, ' ');
        let Some(own) = words.iter().find_map(|w| ink(w, current)) else {
            continue;
        };
        // Round a point it is said how far in degrees.
        let place = |w: &&str| match kind.ends_with("conic-") {
            true => angle(w)
                .map(|d| Len::Sum(0.0, d / 3.6))
                .or_else(|| length(w, units)),
            false => length(w, units),
        };
        let places: Vec<Len> = words.iter().filter_map(place).collect();
        match &places[..] {
            [] => stops.push((None, own)),
            all => stops.extend(all.iter().take(2).map(|p| (Some(p.clone()), own))),
        }
    }
    let first = stops.first()?.1;
    if stops.len() == 1 {
        stops.push((None, first));
    }
    let way = if kind.ends_with("conic-") {
        let (from, at) = match head.split_once("at ") {
            Some((from, _)) => (from, &head[from.len()..]),
            None => (head, ""),
        };
        let Way::Out { at, .. } = outwards(at, units) else {
            return None;
        };
        let from = from.trim().strip_prefix("from").and_then(angle);
        Way::Round(from.unwrap_or(0.0), at)
    } else if kind.ends_with("radial-") {
        outwards(head, units)
    } else {
        along(head)
    };
    Some(Blend {
        picture: None,
        way,
        stops,
        repeats: kind.contains("repeating-"),
    })
}

/// An angle, in degrees.
pub fn angle(text: &str) -> Option<f32> {
    let (v, unit) = number(text.trim())?;
    match unit {
        "deg" => Some(v),
        "turn" => Some(v * 360.0),
        "grad" => Some(v * 0.9),
        "rad" => Some(v * 180.0 / core::f32::consts::PI),
        "" if v == 0.0 => Some(0.0),
        _ => None,
    }
}

fn along(head: &str) -> Way {
    if let Some(to) = head.strip_prefix("to ") {
        let has = |word: &str| to.split_ascii_whitespace().any(|w| w == word);
        let one = |more: &str, less: &str| f32::from(i8::from(has(more)) - i8::from(has(less)));
        let (x, y) = (one("right", "left"), one("bottom", "top"));
        return match (x == 0.0, y == 0.0) {
            (false, false) => Way::Corner(x, y),
            (true, true) => Way::Along(0.0, 1.0),
            _ => Way::Along(x, y),
        };
    }
    let degrees = angle(head);
    let (sine, cosine) = turned(degrees.unwrap_or(180.0));
    Way::Along(sine, -cosine)
}

fn outwards(head: &str, units: &Units) -> Way {
    let (shape, place) = match head.split_once("at ") {
        Some((shape, place)) => (shape, place),
        None => (head, ""),
    };
    let mut circle = shape.contains("circle");
    let mut size = Size::FarCorner;
    let mut said = Vec::new();
    for word in split_top(shape, ' ') {
        match word {
            "closest-side" => size = Size::NearSide,
            "farthest-side" => size = Size::FarSide,
            "closest-corner" => size = Size::NearCorner,
            _ => said.extend(length(word, units)),
        }
    }
    let mut said = said.into_iter();
    if let Some(first) = said.next() {
        let second = said.next();
        circle |= second.is_none();
        size = Size::Said(first, second);
    }
    let half = Len::Sum(0.0, 50.0);
    let mut at = (half.clone(), half);
    let mut across = true;
    for word in split_top(place, ' ') {
        let share = |v: f32| Len::Sum(0.0, v);
        match word {
            "left" => at.0 = share(0.0),
            "right" => at.0 = share(100.0),
            "top" => at.1 = share(0.0),
            "bottom" => at.1 = share(100.0),
            "center" => {}
            _ => {
                let Some(len) = length(word, units) else {
                    continue;
                };
                if across {
                    at.0 = len;
                } else {
                    at.1 = len;
                }
            }
        }
        across = false;
    }
    Way::Out { circle, at, size }
}

impl Blend {
    /// Neither colours nor a picture.
    pub fn is_none(&self) -> bool {
        self.picture.is_none() && self.stops.is_empty()
    }

    /// The one colour it is most like.
    pub fn middle(&self) -> Ink {
        let (first, last) = (self.stops.first(), self.stops.last());
        match (first, last) {
            (Some(a), Some(b)) => a.1.toward(b.1, 0.5),
            _ => Ink::NONE,
        }
    }

    pub fn first(&self) -> Ink {
        self.stops.first().map_or(Ink::NONE, |s| s.1)
    }

    /// Its colour at one place in a box as large as `rect`, from the corner of it.
    pub fn at(&self, rect: PxRect, (x, y): (i32, i32)) -> Ink {
        let (run, stops) = self.laid(rect, |i| i);
        let (x, y) = (x as f32 * FP, y as f32 * FP);
        let f = |v: i32| v as f32;
        let along = match run {
            Run::Along { from, to } => {
                let (dx, dy) = (f(to.0) - f(from.0), f(to.1) - f(from.1));
                let long = dx * dx + dy * dy;
                ((x - f(from.0)) * dx + (y - f(from.1)) * dy) / if long > 0.0 { long } else { 1.0 }
            }
            Run::Out { at, reach } => {
                let (dx, dy) = ((x - f(at.0)) / f(reach.0), (y - f(at.1)) / f(reach.1));
                root(dx * dx + dy * dy)
            }
            Run::Round { at, from } => {
                let turn = crate::render::turned_to(x - f(at.0), y - f(at.1));
                (turn - i64::from(from)).rem_euclid(65_536) as f32 / 65_536.0
            }
        };
        let along = (along * WHOLE as f32) as i32;
        let after = stops.iter().position(|s| s.at > along);
        let ink = |s: &Stop| Ink::rgba(s.ink.r, s.ink.g, s.ink.b, s.covers);
        match after {
            Some(0) => ink(&stops[0]),
            Some(n) => {
                let (a, b) = (&stops[n - 1], &stops[n]);
                let part = (along - a.at) as f32 / (b.at - a.at).max(1) as f32;
                ink(a).toward(ink(b), part)
            }
            None => stops.last().map_or(Ink::NONE, ink),
        }
    }

    /// How it goes in a box as large as `rect`, from its corner, and where its colours are.
    pub fn laid(&self, rect: PxRect, faded: impl Fn(Ink) -> Ink) -> (Run, Vec<Stop>) {
        let (w, h) = (rect.w.max(1) as f32, rect.h.max(1) as f32);
        let fp = |v: f32| (v * FP).clamp(-1e8, 1e8) as i32;
        let (run, long) = match &self.way {
            Way::Out { circle, at, size } => {
                let part = |len: &Len, whole: f32| match len {
                    Len::Sum(px, share) => px + share * whole / 100.0,
                    _ => whole / 2.0,
                };
                let (x, y) = (part(&at.0, w), part(&at.1, h));
                let off = |v: f32, whole: f32| {
                    let (a, b) = (v, whole - v);
                    let (a, b) = (if a < 0.0 { -a } else { a }, if b < 0.0 { -b } else { b });
                    if a < b { (a, b) } else { (b, a) }
                };
                let ((near_x, far_x), (near_y, far_y)) = (off(x, w), off(y, h));
                let less = |a: f32, b: f32| if a < b { a } else { b };
                let more = |a: f32, b: f32| if a < b { b } else { a };
                const ROOT2: f32 = core::f32::consts::SQRT_2;
                let (rx, ry) = match (size, circle) {
                    (Size::Said(a, b), _) => {
                        let rx = part(a, w);
                        (rx, b.as_ref().map_or(rx, |b| part(b, h)))
                    }
                    (Size::NearSide, true) => (less(near_x, near_y), less(near_x, near_y)),
                    (Size::FarSide, true) => (more(far_x, far_y), more(far_x, far_y)),
                    (Size::NearCorner, true) => {
                        let r = root(near_x * near_x + near_y * near_y);
                        (r, r)
                    }
                    (Size::FarCorner, true) => {
                        let r = root(far_x * far_x + far_y * far_y);
                        (r, r)
                    }
                    (Size::NearSide, false) => (near_x, near_y),
                    (Size::FarSide, false) => (far_x, far_y),
                    (Size::NearCorner, false) => (near_x * ROOT2, near_y * ROOT2),
                    (Size::FarCorner, false) => (far_x * ROOT2, far_y * ROOT2),
                };
                let (rx, ry) = (more(rx, 0.1), more(ry, 0.1));
                let run = Run::Out {
                    at: (fp(x), fp(y)),
                    reach: (fp(rx).max(1), fp(ry).max(1)),
                };
                (run, rx)
            }
            Way::Round(from, at) => {
                let part = |len: &Len, whole: f32| len.exact(whole);
                let run = Run::Round {
                    at: (fp(part(&at.0, w)), fp(part(&at.1, h))),
                    from: (from / 360.0 * WHOLE as f32) as i32,
                };
                (run, 1.0)
            }
            way => {
                let (dx, dy) = match way {
                    // The middle line goes through the other two corners.
                    Way::Corner(x, y) => {
                        let long = root(w * w + h * h);
                        (x * h / long, y * w / long)
                    }
                    Way::Along(x, y) => (*x, *y),
                    Way::Out { .. } | Way::Round(..) => (0.0, 1.0),
                };
                let size = |v: f32| if v < 0.0 { -v } else { v };
                let long = size(w * dx) + size(h * dy);
                let (mx, my) = (w / 2.0, h / 2.0);
                let half = long / 2.0;
                let run = Run::Along {
                    from: (fp(mx - dx * half), fp(my - dy * half)),
                    to: (fp(mx + dx * half), fp(my + dy * half)),
                };
                (run, if long > 0.1 { long } else { 0.1 })
            }
        };
        (run, self.placed(long, faded))
    }

    /// Its colours with a place each, none before the one ahead of it.
    fn placed(&self, long: f32, faded: impl Fn(Ink) -> Ink) -> Vec<Stop> {
        let count = self.stops.len();
        let mut places: Vec<Option<f32>> = self
            .stops
            .iter()
            .map(|(place, _)| match place {
                Some(Len::Sum(px, share)) => Some(px / long + share / 100.0),
                _ => None,
            })
            .collect();
        places[0] = places[0].or(Some(0.0));
        places[count - 1] = places[count - 1].or(Some(1.0));
        let mut last = places[0].unwrap_or(0.0);
        for place in places.iter_mut().flatten() {
            if *place < last {
                *place = last;
            }
            last = *place;
        }
        // Those that say nothing share out the room between the ones that do.
        let mut from = 0;
        for to in 1..count {
            let (Some(a), Some(b)) = (places[from], places[to]) else {
                continue;
            };
            let steps = (to - from) as f32;
            for (n, place) in places[from..to].iter_mut().enumerate().skip(1) {
                *place = Some(a + (b - a) * n as f32 / steps);
            }
            from = to;
        }
        let each = self.stops.iter().zip(places);
        each.map(|((_, own), place)| {
            let own = faded(*own);
            Stop {
                at: (place.unwrap_or(0.0) * WHOLE as f32).clamp(-1e9, 1e9) as i32,
                ink: Color::rgb(own.r, own.g, own.b),
                covers: own.a,
            }
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNITS: Units = Units {
        em: 16.0,
        rem: 16.0,
        wide: 800.0,
        high: 600.0,
        held: 800.0,
        zero: 8.0,
        line: 20.0,
    };

    fn laid(text: &str, w: i32, h: i32) -> (Run, Vec<Stop>) {
        let all = blends(text, text, &UNITS, Ink::BLACK);
        assert_eq!(all.len(), 1, "{text}");
        all[0].laid(PxRect::new(0, 0, w, h), |i| i)
    }

    #[test]
    fn a_blend_goes_the_way_it_says() {
        let near = |run: Run, from: (i32, i32), to: (i32, i32)| {
            let Run::Along { from: a, to: b } = run else {
                panic!("{run:?}");
            };
            for (is, want) in [(a.0, from.0), (a.1, from.1), (b.0, to.0), (b.1, to.1)] {
                assert!((is - want * 256).abs() < 40, "{run:?}: {from:?} {to:?}");
            }
        };
        near(
            laid("linear-gradient(red, blue)", 200, 100).0,
            (100, 0),
            (100, 100),
        );
        near(
            laid("linear-gradient(90deg, red, blue)", 200, 100).0,
            (0, 50),
            (200, 50),
        );
        near(
            laid("linear-gradient(to left, red, blue)", 200, 100).0,
            (200, 50),
            (0, 50),
        );
        near(
            laid("linear-gradient(135deg, red, blue)", 100, 100).0,
            (0, 0),
            (100, 100),
        );
        near(
            laid("linear-gradient(to top right, red, blue)", 100, 100).0,
            (0, 100),
            (100, 0),
        );
        // The line in the middle goes through the two other corners.
        near(
            laid("linear-gradient(to bottom right, red, blue)", 200, 100).0,
            (60, -30),
            (140, 130),
        );
    }

    #[test]
    fn colours_have_the_places_they_say_and_share_out_the_rest() {
        let places = |text: &str| -> Vec<i32> {
            laid(text, 100, 200)
                .1
                .iter()
                .map(|s| (s.at * 100 + WHOLE / 2) / WHOLE)
                .collect()
        };
        assert_eq!(places("linear-gradient(red, yellow, green)"), [0, 50, 100]);
        assert_eq!(
            places("linear-gradient(red, yellow 20%, green)"),
            [0, 20, 100]
        );
        assert_eq!(
            places("linear-gradient(red 20px 50px, blue 0)"),
            [10, 25, 25]
        );
        assert_eq!(
            places("linear-gradient(red, white, blue, black 90%)"),
            [0, 30, 60, 90]
        );
    }

    #[test]
    fn a_blend_goes_out_from_a_point() {
        let (run, _) = laid("radial-gradient(circle at 25% top, red, blue)", 200, 100);
        let Run::Out { at, reach } = run else {
            panic!("{run:?}");
        };
        assert_eq!(at, (50 * 256, 0));
        // To the farthest corner: 150 across and 100 down.
        assert!(
            (reach.0 - 46_150).abs() < 40 && reach.0 == reach.1,
            "{reach:?}"
        );
        let (run, _) = laid("radial-gradient(red, blue)", 200, 100);
        assert!(matches!(run, Run::Out { reach: (x, y), .. } if x > 2 * y - 4 && x > 36_000));
        let (run, _) = laid("radial-gradient(30px 20px at 5px 6px, red, blue)", 200, 100);
        assert_eq!(
            run,
            Run::Out {
                at: (1280, 1536),
                reach: (7680, 5120)
            }
        );
    }
}
