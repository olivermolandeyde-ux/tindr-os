// SPDX-License-Identifier: Apache-2.0
//! Pictures with their own transparency, scaled into a square.

use crate::Canvas;
use zelqa_design::Color;

/// Draws a `source`×`source` RGBA picture, `pitch` bytes per row, scaled into
/// the square `side`×`side` at (`x`, `y`).
pub fn sprite(
    c: &mut Canvas<'_>,
    data: &[u8],
    pitch: usize,
    source: u32,
    (x, y, side): (i32, i32, i32),
) {
    let side = side.max(1) as u32;
    for ty in 0..side {
        for tx in 0..side {
            // The exact square of source under this pixel, in units of 1/`side` of a
            // source pixel: edge pixels count by how much of them it covers. Whole
            // pixels only would make thin rims uneven when shrinking.
            let (left, right) = (tx * source, (tx + 1) * source);
            let (top, bottom) = (ty * source, (ty + 1) * source);
            let cover = |at: u32, from: u32, to: u32| {
                u64::from(((at + 1) * side).min(to) - (at * side).max(from))
            };
            let (mut r, mut g, mut b, mut a, mut n) = (0u64, 0u64, 0u64, 0u64, 0u64);
            for sy in top / side..bottom.div_ceil(side) {
                for sx in left / side..right.div_ceil(side) {
                    let at = sy as usize * pitch + sx as usize * 4;
                    let Some(&[pr, pg, pb, pa]) = data.get(at..at + 4) else {
                        continue;
                    };
                    let part = cover(sx, left, right) * cover(sy, top, bottom);
                    let weight = u64::from(pa) * part;
                    r += u64::from(pr) * weight;
                    g += u64::from(pg) * weight;
                    b += u64::from(pb) * weight;
                    a += weight;
                    n += part;
                }
            }
            if a == 0 {
                continue;
            }
            let colour = Color::rgb((r / a) as u8, (g / a) as u8, (b / a) as u8);
            c.blend(x + tx as i32, y + ty as i32, colour, (a / n) as u8);
        }
    }
}
