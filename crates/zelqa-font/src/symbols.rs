// SPDX-License-Identifier: Apache-2.0
//! The filled signs that web pages use: squares, discs, triangles, a star and a heart,
//! as outlines in thousandths of the size. Drawn for ZELQA from plain geometry.

use crate::fjord::fill_contours;
use crate::{FP, Style, Typeface};
use alloc::vec::Vec;

/// A sign, its advance and its one outline, both from the baseline upwards.
type Sign = (char, i16, &'static [(i16, i16)]);

/// In order of their numbers, for the search.
const SIGNS: &[Sign] = &[
    ('\u{2023}', 380, &[(310, 300), (70, 439), (70, 161)]),
    (
        '\u{25a0}',
        640,
        &[(70, 90), (570, 90), (570, 590), (70, 590)],
    ),
    (
        '\u{25aa}',
        400,
        &[(70, 210), (330, 210), (330, 470), (70, 470)],
    ),
    ('\u{25b2}', 660, &[(330, 630), (70, 180), (590, 180)]),
    ('\u{25b4}', 512, &[(256, 545), (70, 222), (442, 222)]),
    ('\u{25b6}', 590, &[(520, 330), (70, 590), (70, 70)]),
    ('\u{25b8}', 463, &[(393, 330), (70, 516), (70, 144)]),
    ('\u{25ba}', 590, &[(520, 330), (70, 590), (70, 70)]),
    ('\u{25bc}', 660, &[(330, 30), (590, 480), (70, 480)]),
    ('\u{25be}', 512, &[(256, 115), (442, 438), (70, 437)]),
    ('\u{25c0}', 590, &[(70, 330), (520, 70), (520, 590)]),
    ('\u{25c2}', 462, &[(70, 330), (392, 144), (392, 516)]),
    ('\u{25c4}', 590, &[(70, 330), (520, 70), (520, 590)]),
    (
        '\u{25cf}',
        680,
        &[
            (610, 330),
            (608, 365),
            (601, 400),
            (589, 433),
            (574, 465),
            (554, 494),
            (531, 521),
            (504, 544),
            (475, 564),
            (443, 579),
            (410, 591),
            (375, 598),
            (340, 600),
            (305, 598),
            (270, 591),
            (237, 579),
            (205, 564),
            (176, 544),
            (149, 521),
            (126, 494),
            (106, 465),
            (91, 433),
            (79, 400),
            (72, 365),
            (70, 330),
            (72, 295),
            (79, 260),
            (91, 227),
            (106, 195),
            (126, 166),
            (149, 139),
            (176, 116),
            (205, 96),
            (237, 81),
            (270, 69),
            (305, 62),
            (340, 60),
            (375, 62),
            (410, 69),
            (443, 81),
            (475, 96),
            (504, 116),
            (531, 139),
            (554, 166),
            (574, 195),
            (589, 227),
            (601, 260),
            (608, 295),
        ],
    ),
    (
        '\u{2605}',
        823,
        &[
            (411, 700),
            (317, 449),
            (50, 437),
            (259, 271),
            (188, 13),
            (411, 160),
            (635, 13),
            (564, 271),
            (773, 437),
            (505, 449),
        ],
    ),
    (
        '\u{2665}',
        780,
        &[
            (390, 450),
            (391, 457),
            (396, 476),
            (408, 504),
            (430, 535),
            (462, 563),
            (503, 582),
            (550, 588),
            (598, 580),
            (642, 557),
            (678, 522),
            (702, 479),
            (710, 430),
            (702, 380),
            (678, 331),
            (642, 284),
            (598, 240),
            (550, 198),
            (503, 158),
            (462, 120),
            (430, 85),
            (408, 54),
            (396, 31),
            (391, 15),
            (390, 10),
            (389, 15),
            (384, 31),
            (372, 54),
            (350, 85),
            (318, 120),
            (277, 158),
            (230, 198),
            (182, 240),
            (138, 284),
            (102, 331),
            (78, 380),
            (70, 430),
            (78, 479),
            (102, 522),
            (138, 557),
            (182, 580),
            (230, 588),
            (277, 582),
            (318, 563),
            (350, 535),
            (372, 504),
            (384, 476),
            (389, 457),
        ],
    ),
];

/// The face of the filled signs. It has no letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Symbols;

/// The filled signs, for the fallbacks of a stack.
pub static SYMBOLS: Symbols = Symbols;

fn sign(c: char) -> Option<&'static Sign> {
    let at = SIGNS.binary_search_by_key(&c, |s| s.0).ok()?;
    Some(&SIGNS[at])
}

fn to_fp(units: i16, size: u32) -> i32 {
    (i64::from(units) * i64::from(size) * i64::from(FP) / 1000) as i32
}

impl Typeface for Symbols {
    fn has_glyph(&self, c: char) -> bool {
        sign(c).is_some()
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        sign(c).map_or(0, |s| to_fp(s.1, style.size))
            + (i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000) as i32
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        let Some(&(_, _, outline)) = sign(c) else {
            return;
        };
        let points: Vec<(i32, i32)> = outline
            .iter()
            .map(|&(px, py)| (x + to_fp(px, style.size), baseline - to_fp(py, style.size)))
            .collect();
        fill_contours(&[&points], plot);
    }
}
