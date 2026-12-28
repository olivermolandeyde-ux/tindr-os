// SPDX-License-Identifier: Apache-2.0
//! A font in one weight, ready to set words in.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use zelqa_font::{FP, Style, Typeface, fill_contours};

use crate::font::{Contour, PARTS};
use crate::{Broken, Font};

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
    weight: u16,
    swaps: BTreeMap<u16, u16>,
    /// How far it leans when it was not drawn leaning, in thousandths of its height.
    lean: i32,
    held: RefCell<BTreeMap<u16, Rc<Drawn>>>,
}

impl Face {
    pub fn new(font: Rc<Font>, weight: u16, lean: bool) -> Self {
        Face {
            swaps: font.swaps(weight),
            font,
            weight,
            lean: if lean { 200 } else { 0 },
            held: RefCell::default(),
        }
    }

    pub fn read(file: &[u8], weight: u16) -> Result<Self, Broken> {
        Ok(Face::new(Rc::new(Font::read(file)?), weight, false))
    }

    pub fn tall(&self) -> Option<[f32; 3]> {
        self.font.tall()
    }

    fn glyph(&self, c: char) -> Option<u16> {
        let own = self.font.glyph(c)?;
        Some(self.swaps.get(&own).copied().unwrap_or(own))
    }

    fn drawn(&self, glyph: u16) -> Rc<Drawn> {
        if let Some(drawn) = self.held.borrow().get(&glyph) {
            return drawn.clone();
        }
        let (lines, wide) = self.font.outline(glyph, self.weight);
        let drawn = Rc::new(Drawn { lines, wide });
        let mut held = self.held.borrow_mut();
        if held.len() >= HELD {
            held.clear();
        }
        held.insert(glyph, drawn.clone());
        drawn
    }

    /// Parts of a font unit in 1/256 pixels.
    fn scaled(&self, parts: i32, size: u32) -> i32 {
        let whole = i64::from(self.font.units()) * PARTS as i64;
        (i64::from(parts) * i64::from(size) * i64::from(FP) / whole) as i32
    }
}

impl Typeface for Face {
    fn has_glyph(&self, c: char) -> bool {
        self.glyph(c).is_some()
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        let own = self.glyph(c).map_or(0, |g| self.drawn(g).wide);
        let more = i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000;
        self.scaled(own, style.size) + more as i32
    }

    fn kern(&self, left: char, right: char, style: &Style) -> i32 {
        let (Some(a), Some(b)) = (self.glyph(left), self.glyph(right)) else {
            return 0;
        };
        let step = i32::from(self.font.pair(a, b)) * PARTS as i32;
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
        let drawn = self.drawn(glyph);
        let place = |&(px, py): &(i32, i32)| {
            let px = px + (i64::from(py) * i64::from(self.lean) / 1000) as i32;
            (
                x + self.scaled(px, style.size),
                baseline - self.scaled(py, style.size),
            )
        };
        let lines: Vec<Contour> = drawn
            .lines
            .iter()
            .map(|line| line.iter().map(place).collect())
            .collect();
        let each: Vec<&[(i32, i32)]> = lines.iter().map(Vec::as_slice).collect();
        fill_contours(&each, plot);
    }
}
