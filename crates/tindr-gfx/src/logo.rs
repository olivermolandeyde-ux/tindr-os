// SPDX-License-Identifier: Apache-2.0
//! The official Tindr mark: two notched mountain peaks, drawn as polygons.
//!
//! Oliver designed the artwork (`assets/brand/tindr-logo.png`). The peaks are not
//! plain triangles: each is a concave hexagon — a chevron with a V-shaped notch
//! — and a gap of background sits between them. The vertices below were fitted
//! to the long edges of that artwork (source pixels, hundredths) so the kernel
//! can draw the mark in our own rasteriser, crisp at any size (D31).

use crate::{Canvas, Color, FP};

/// Tight bounding box of the mark, in hundredths of a source pixel of the
/// 1536×1024 original (inclusive min; the size is `W` × `H`).
pub const X0: i32 = 39355;
pub const Y0: i32 = 33588;
pub const W: i32 = 74575;
pub const H: i32 = 33912;

/// The left, higher peak, walking clockwise from the summit.
pub const LEFT: [(i32, i32); 6] = [
    (70559, 33588),
    (83498, 47666),
    (79225, 52750),
    (73250, 46599),
    (59834, 67500),
    (39355, 67500),
];

/// The right, lower peak, walking clockwise from the summit.
pub const RIGHT: [(i32, i32); 6] = [
    (90402, 40907),
    (113930, 67500),
    (110312, 67500),
    (93135, 54509),
    (86049, 67500),
    (67916, 67500),
];

/// Height in pixels that keeps the mark's aspect ratio at `width` pixels.
pub fn height_for_width(width: i32) -> i32 {
    if width <= 0 {
        0
    } else {
        (i64::from(width) * i64::from(H) / i64::from(W)) as i32
    }
}

/// Draws the mark in `color` with its tight box at (`x`, `y`) and width `width`
/// pixels. The height follows [`height_for_width`].
pub fn draw(c: &mut Canvas<'_>, x: i32, y: i32, width: i32, color: Color) {
    if width <= 0 {
        return;
    }
    let height = height_for_width(width);
    if height <= 0 {
        return;
    }
    let map = |px: i32, py: i32| -> (i32, i32) {
        let xf = i64::from(x) * i64::from(FP)
            + (i64::from(px) - i64::from(X0)) * i64::from(width) * i64::from(FP) / i64::from(W);
        let yf = i64::from(y) * i64::from(FP)
            + (i64::from(py) - i64::from(Y0)) * i64::from(height) * i64::from(FP) / i64::from(H);
        (xf as i32, yf as i32)
    };
    for poly in [&LEFT, &RIGHT] {
        let pts = poly.map(|(px, py)| map(px, py));
        c.fill_polygon(&pts, color, 255);
    }
}
