// SPDX-License-Identifier: Apache-2.0
//! The ZELQA mark: a hexagon whose lower edge pours out into a drop.
//!
//! The artwork is the owner's (`docs/third-party.md`). It is kept as a
//! coverage mask, so it is drawn in whatever colour the surface needs.

use crate::{Canvas, Color};

/// Side of the square coverage mask.
const SIDE: usize = 512;

const MASK: &[u8; SIDE * SIDE] = include_bytes!("../../../assets/brand/zelqa-mark-512.alpha");

/// Width and height of the design box.
pub const W: i32 = SIDE as i32;
pub const H: i32 = SIDE as i32;

/// Height of the mark drawn `width` wide.
pub fn height_for_width(width: i32) -> i32 {
    (i64::from(width.max(0)) * i64::from(H) / i64::from(W)) as i32
}

/// Coverage of pixel (`x`, `y`) of a mark `width` pixels wide. Shrinking
/// averages every mask value under the pixel; enlarging blends the four
/// nearest ones.
fn coverage(x: usize, y: usize, width: usize) -> u8 {
    let at = |x: usize, y: usize| u32::from(MASK[y.min(SIDE - 1) * SIDE + x.min(SIDE - 1)]);
    if width < SIDE {
        let (x0, x1) = (x * SIDE / width, (x + 1) * SIDE / width);
        let (y0, y1) = (y * SIDE / width, (y + 1) * SIDE / width);
        let mut sum = 0;
        for sy in y0..y1 {
            for sx in x0..x1 {
                sum += at(sx, sy);
            }
        }
        (sum / ((x1 - x0) * (y1 - y0)) as u32) as u8
    } else {
        // Source position of the pixel's centre in 24.8.
        let source = |p: usize| ((2 * p + 1) * SIDE * 128 / width).saturating_sub(128);
        let (sx, sy) = (source(x), source(y));
        let (x0, y0) = (sx >> 8, sy >> 8);
        let (fx, fy) = ((sx & 0xff) as u32, (sy & 0xff) as u32);
        let top = at(x0, y0) * (256 - fx) + at(x0 + 1, y0) * fx;
        let bottom = at(x0, y0 + 1) * (256 - fx) + at(x0 + 1, y0 + 1) * fx;
        ((top * (256 - fy) + bottom * fy) >> 16) as u8
    }
}

/// Draws the mark in `color` with its top left corner at (`x`, `y`).
pub fn draw(c: &mut Canvas<'_>, x: i32, y: i32, width: i32, color: Color) {
    if width <= 0 {
        return;
    }
    let side = width as usize;
    // Only the part on the canvas: the mark may hang over an edge.
    let columns = (-x).max(0)..width.min(c.width().saturating_sub(x));
    for row in (-y).max(0)..width.min(c.height().saturating_sub(y)) {
        for column in columns.clone() {
            let alpha = coverage(column as usize, row as usize, side);
            c.blend(x + column, y + row, color, alpha);
        }
    }
}
