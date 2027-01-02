// SPDX-License-Identifier: Apache-2.0
//! A font in one weight, ready to set words in.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use zelqa_font::{FP, Style, Typeface, fill_contours};

use crate::font::{Contour, PARTS};
use crate::swaps::Joins;
use crate::{Broken, Cut, Font};

/// Outlines that are held at a time. A page seldom uses more letters than this.
const HELD: usize = 1024;

#[derive(Debug)]
struct Drawn {
    lines: Vec<Contour>,
    wide: i32,
}

/// A font a page brought along, in the weight it asked for.
#[derive(Debug)]
pub struct Face {
    font: Rc<Font>,
    cut: Cut,
    places: Rc<[f32]>,
    /// Its letters are drawn otherwise by how large they are shown.
    optical: bool,
    swaps: BTreeMap<u16, u16>,
    /// How far it leans when it was not drawn leaning, in thousandths of its height.
    lean: i32,
    /// It was not drawn as heavy as it is to be, and its lines are made thicker.
    thick: bool,
    joins: Joins,
    held: RefCell<BTreeMap<(u16, u32), Rc<Drawn>>>,
    /// The size that was asked for last, and where the font is on its axes for that.
    sized: RefCell<(u32, Rc<[f32]>)>,
}

/// Letters from here on are the outlines of a face by their numbers: no writing has any
/// there.
pub const OUTLINE: u32 = 0x5_0000;

impl Face {
    pub fn new(font: Rc<Font>, cut: impl Into<Cut>, lean: bool) -> Self {
        let cut: Cut = cut.into();
        let places: Rc<[f32]> = font.places(&cut).into();
        let optical = font.ends(*b"opsz").is_some() && cut.of(*b"opsz").is_none();
        Face {
            swaps: font.swaps(&places),
            joins: font.joins(),
            font,
            cut,
            sized: RefCell::new((0, places.clone())),
            places,
            optical,
            lean: if lean { 200 } else { 0 },
            thick: false,
            held: RefCell::default(),
        }
    }

    /// The same with thicker lines, when `thick`: for a font that has no heavy letters.
    pub fn thickened(self, thick: bool) -> Self {
        Face { thick, ..self }
    }

    /// How much is added to the lines of letters this large, in parts of a font unit: a
    /// 24th of their size when they are small, and a 32nd when they are large.
    fn added(&self, size: u32) -> f32 {
        let part = (size.clamp(9, 36) - 9) as f32 / 27.0;
        let part = 1.0 / 24.0 + part * (1.0 / 32.0 - 1.0 / 24.0);
        f32::from(self.font.units()) * PARTS * part
    }

    pub fn read(file: &[u8], weight: u16) -> Result<Self, Broken> {
        Ok(Face::new(Rc::new(Font::read(file)?), weight, false))
    }

    pub fn tall(&self) -> Option<[f32; 4]> {
        self.font.tall()
    }

    fn glyph(&self, c: char) -> Option<u16> {
        if let Some(glyph) = (c as u32).checked_sub(OUTLINE).filter(|g| *g < 1 << 16) {
            return Some(glyph as u16);
        }
        let own = self.font.glyph(c)?;
        Some(self.swaps.get(&own).copied().unwrap_or(own))
    }

    /// How many of the first of these letters are drawn as one, and the sign that stands for
    /// it in this face.
    pub fn join(&self, letters: &[char]) -> Option<(usize, char)> {
        if self.joins.is_empty() {
            return None;
        }
        let all = self.joins.get(&self.glyph(*letters.first()?)?)?;
        all.iter().find_map(|(rest, whole)| {
            let after = letters.get(1..=rest.len())?;
            let fits = after
                .iter()
                .zip(rest)
                .all(|(c, g)| self.glyph(*c) == Some(*g));
            let sign = char::from_u32(OUTLINE + u32::from(*whole))?;
            fits.then_some((1 + rest.len(), sign))
        })
    }

    /// Where the font is on its axes for letters of this size.
    fn places_at(&self, size: u32) -> Rc<[f32]> {
        if !self.optical {
            return self.places.clone();
        }
        let mut sized = self.sized.borrow_mut();
        if sized.0 == size {
            return sized.1.clone();
        }
        let mut cut = self.cut.clone();
        cut.others.push((*b"opsz", size.min(1000) as i32 * 1000));
        *sized = (size, self.font.places(&cut).into());
        sized.1.clone()
    }

    fn drawn(&self, glyph: u16, size: u32) -> Rc<Drawn> {
        let key = (glyph, if self.optical { size } else { 0 });
        if let Some(drawn) = self.held.borrow().get(&key) {
            return drawn.clone();
        }
        let (lines, wide) = self.font.outline(glyph, &self.places_at(size));
        let drawn = Rc::new(Drawn { lines, wide });
        let mut held = self.held.borrow_mut();
        if held.len() >= HELD {
            held.clear();
        }
        held.insert(key, drawn.clone());
        drawn
    }

    /// Parts of a font unit in 1/256 pixels.
    fn scaled(&self, parts: i32, size: u32) -> i32 {
        let whole = i64::from(self.font.units()) * PARTS as i64;
        (i64::from(parts) * i64::from(size) * i64::from(FP) / whole) as i32
    }
}

/// Outlines whose lines are `more` thicker, half of it to each side, and moved so that
/// their left and their foot stay where they were.
fn swollen_by(lines: &[Contour], more: f32) -> Vec<Contour> {
    let area = |line: &Contour| -> i64 {
        let next = line.iter().cycle().skip(1);
        let each = line.iter().zip(next);
        each.map(|(a, b)| i64::from(a.0) * i64::from(b.1) - i64::from(b.0) * i64::from(a.1))
            .sum()
    };
    // Which way round the outer ones go: they are larger than the holes in them.
    let way = if lines.iter().map(area).sum::<i64>() < 0 {
        -1.0
    } else {
        1.0
    };
    let half = more / 2.0;
    let swell = |line: &Contour| -> Contour {
        let mut points = line.clone();
        points.dedup();
        while points.len() > 1 && points.first() == points.last() {
            points.pop();
        }
        let count = points.len();
        if count < 3 {
            return points;
        }
        let toward = |a: (i32, i32), b: (i32, i32)| {
            let (x, y) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
            let long = root(x * x + y * y).max(0.001);
            (x / long, y / long)
        };
        (0..count)
            .map(|n| {
                let here = points[n];
                let into = toward(points[(n + count - 1) % count], here);
                let out = toward(here, points[(n + 1) % count]);
                // Out along the middle of the corner, but not far where it is sharp.
                let open = (1.0 + into.0 * out.0 + into.1 * out.1).max(0.5);
                let x = (into.1 + out.1) / open * half * way;
                let y = -(into.0 + out.0) / open * half * way;
                (here.0 + (x + half) as i32, here.1 + (y + half) as i32)
            })
            .collect()
    };
    lines.iter().map(swell).collect()
}

/// The square root, found by going nearer a few times.
fn root(v: f32) -> f32 {
    if v <= 0.0 {
        return 0.0;
    }
    let mut near = f32::from_bits((v.to_bits() >> 1) + 0x1fbd_1df5);
    for _ in 0..3 {
        near = 0.5 * (near + v / near);
    }
    near
}

impl Typeface for Face {
    fn has_glyph(&self, c: char) -> bool {
        self.glyph(c).is_some()
    }

    fn joined(&self, text: &str, style: &Style) -> Option<String> {
        if self.joins.is_empty() || style.tracking != 0 {
            return None;
        }
        let all: Vec<char> = text.chars().collect();
        let (mut at, mut any, mut out) = (0, false, String::new());
        while at < all.len() {
            let (count, sign) = self.join(&all[at..]).unwrap_or((1, all[at]));
            any |= count > 1;
            out.push(sign);
            at += count;
        }
        any.then_some(out)
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        let own = self.glyph(c).map_or(0, |g| self.drawn(g, style.size).wide);
        let more = i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000;
        self.scaled(own, style.size) + more as i32
    }

    fn kern(&self, left: char, right: char, style: &Style) -> i32 {
        let (Some(a), Some(b)) = (self.glyph(left), self.glyph(right)) else {
            return 0;
        };
        let step = (self.font.pair(a, b, &self.places_at(style.size)) * PARTS) as i32;
        self.scaled(step, style.size)
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let Some(glyph) = self.glyph(c) else {
            return;
        };
        let drawn = self.drawn(glyph, style.size);
        let place = |&(px, py): &(i32, i32)| {
            let px = px + (i64::from(py) * i64::from(self.lean) / 1000) as i32;
            (
                x + self.scaled(px, style.size),
                baseline - self.scaled(py, style.size),
            )
        };
        let swollen;
        let own = match self.thick {
            true => {
                swollen = swollen_by(&drawn.lines, self.added(style.size));
                &swollen
            }
            false => &drawn.lines,
        };
        let lines: Vec<Contour> = own
            .iter()
            .map(|line| line.iter().map(place).collect())
            .collect();
        let each: Vec<&[(i32, i32)]> = lines.iter().map(Vec::as_slice).collect();
        fill_contours(&each, plot);
    }
}
