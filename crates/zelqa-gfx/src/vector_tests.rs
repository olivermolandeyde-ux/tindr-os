// SPDX-License-Identifier: Apache-2.0
//! Host tests for the vector paths, gradient paints, shadows and blur.

use super::*;
use std::boxed::Box;
use std::vec;
use std::vec::Vec;

fn new_canvas(w: u32, h: u32) -> Canvas<'static> {
    // Leak the buffer so the test can keep the canvas and read its pixels.
    let buf = vec![0u32; (w * h) as usize];
    let leaked: &'static mut [u32] = Box::leak(buf.into_boxed_slice());
    Canvas::new(leaked, w, h).unwrap()
}

#[test]
fn path_flattens_curves_and_bounds_them() {
    let mut p = Path::new();
    p.move_to(10 * FP, 20 * FP)
        .quad_to(30 * FP, 0, 50 * FP, 20 * FP)
        .cubic_to(60 * FP, 30 * FP, 70 * FP, 30 * FP, 80 * FP, 20 * FP)
        .close();
    assert!(!p.is_overflowed());
    assert_eq!(p.contour_count(), 1);
    assert!(p.len() > 10, "curves were flattened into many points");
    let (min_x, min_y, max_x, max_y) = p.bounds().unwrap();
    assert_eq!((min_x, max_x), (10 * FP, 80 * FP));
    // The quadratic dips above y = 20 px (midpoint at y = 10 px).
    assert!((9 * FP..=11 * FP).contains(&min_y), "min_y = {min_y}");
    // The cubic rises below y = 20 px (its midpoint is at y = 27.5 px).
    assert!((27 * FP..=28 * FP).contains(&max_y), "max_y = {max_y}");
    // Every flattened point stays inside the convex hull of the curve.
    for i in 0..p.n_contours {
        for pt in p.contour(i) {
            assert!(pt.x >= min_x && pt.x <= max_x);
            assert!(pt.y >= min_y && pt.y <= max_y);
        }
    }
    assert_eq!(Path::new().bounds(), None);
    assert!(Path::new().is_empty());
}

#[test]
fn path_reports_overflow_instead_of_corrupting() {
    let mut p = Path::new();
    p.move_to(0, 0);
    for i in 1..300 {
        p.line_to(i, i);
    }
    assert!(p.is_overflowed());
    assert_eq!(p.len(), MAX_POINTS);
    let mut many = Path::new();
    for i in 0..(MAX_CONTOURS + 2) {
        many.move_to(i as i32, 0).line_to(i as i32 + 10, 10);
    }
    assert!(many.is_overflowed());
    assert_eq!(many.contour_count(), MAX_CONTOURS);
}

#[test]
fn fill_path_solid_is_solid_inside_and_antialiased_on_diagonals() {
    let mut c = new_canvas(40, 40);
    let sq = Path::rect(8 * FP, 8 * FP, 16 * FP, 16 * FP);
    c.fill_path(&sq, Color::rgb(255, 255, 255), 255);
    assert_eq!(c.get(16, 16), Some(0x00FF_FFFF));
    assert_eq!(c.get(8, 16), Some(0x00FF_FFFF));
    assert_eq!(c.get(7, 16), Some(0));
    assert_eq!(c.get(30, 16), Some(0));
    assert_eq!(c.get(16, 4), Some(0));

    // A long diagonal that is not 45° must show a coverage ramp of partial
    // shades rather than a 1-bit staircase.
    let (w, h) = (96, 80);
    let mut c = new_canvas(w, h);
    c.fill(Color::rgb(0, 0, 0));
    let mut t = Path::new();
    t.move_to(6 * FP, 74 * FP)
        .line_to(90 * FP, 12 * FP)
        .line_to(90 * FP, 74 * FP)
        .close();
    c.fill_path(&t, Color::rgb(255, 255, 255), 255);
    assert_eq!(c.get(80, 60), Some(0x00FF_FFFF));
    assert_eq!(c.get(5, 5), Some(0));
    let mut shades: Vec<u8> = c
        .pixels()
        .iter()
        .filter(|&&p| p > 0 && p < 0x00FF_FFFF)
        .map(|&p| (p & 0xFF) as u8)
        .collect();
    assert!(
        shades.len() >= 20,
        "expected a coverage ramp, got {}",
        shades.len()
    );
    shades.sort_unstable();
    shades.dedup();
    assert!(shades.len() >= 8, "only {} shade steps", shades.len());
}

#[test]
fn fill_path_follows_nonzero_winding_for_holes() {
    // Same-direction rectangles with the non-zero rule stay solid, while a
    // reversed inner contour cuts a hole.
    let outer = |p: &mut Path| {
        p.move_to(4 * FP, 4 * FP)
            .line_to(36 * FP, 4 * FP)
            .line_to(36 * FP, 36 * FP)
            .line_to(4 * FP, 36 * FP)
            .close();
    };
    let mut c = new_canvas(40, 40);
    let mut lit = Path::new();
    outer(&mut lit);
    lit.move_to(12 * FP, 12 * FP)
        .line_to(28 * FP, 12 * FP)
        .line_to(28 * FP, 28 * FP)
        .line_to(12 * FP, 28 * FP)
        .close();
    c.fill_path(&lit, Color::rgb(200, 200, 200), 255);
    assert_eq!(
        c.get(20, 20),
        Some(0x00C8_C8C8),
        "same winding stays filled"
    );
    assert_eq!(c.get(6, 6), Some(0x00C8_C8C8));

    let mut c = new_canvas(40, 40);
    let mut ring = Path::new();
    outer(&mut ring);
    ring.move_to(12 * FP, 12 * FP)
        .line_to(12 * FP, 28 * FP)
        .line_to(28 * FP, 28 * FP)
        .line_to(28 * FP, 12 * FP)
        .close();
    c.fill_path(&ring, Color::rgb(200, 200, 200), 255);
    assert_eq!(c.get(20, 20), Some(0), "reversed inner contour is a hole");
    assert_eq!(c.get(6, 6), Some(0x00C8_C8C8), "outer contour is filled");
}

#[test]
fn fill_path_blends_alpha_over_background() {
    let mut c = new_canvas(16, 16);
    c.fill(Color::rgb(0, 0, 0));
    let sq = Path::rect(0, 0, 16 * FP, 16 * FP);
    c.fill_path(&sq, Color::rgb(200, 100, 50), 128);
    let want = mix(0, rgb(Color::rgb(200, 100, 50)), 128);
    assert_eq!(c.get(8, 8), Some(want));
    // Alpha zero and an empty path draw nothing.
    let before = c.pixels().to_vec();
    c.fill_path(&sq, Color::rgb(255, 255, 255), 0);
    c.fill_path(&Path::new(), Color::rgb(255, 255, 255), 255);
    assert_eq!(c.pixels(), before.as_slice());
}

#[test]
fn linear_gradient_hits_stops_and_dithers_between_them() {
    // A 256-pixel run: pixel 0 is at t = 0 and pixel 255 at t = 1000.
    let (w, h) = (256, 8);
    let mut c = new_canvas(w, h);
    let sq = Path::rect(0, 0, (w as i32) * FP, (h as i32) * FP);
    let g = LinearGradient::new(
        Point::new(FP / 2, FP / 2),
        Point::new(255 * FP + FP / 2, FP / 2),
        &[
            Stop::new(0, Color::rgb(0, 0, 0)),
            Stop::new(1000, Color::rgb(0, 0, 40)),
        ],
    )
    .unwrap();
    c.fill_path(&sq, g, 255);
    assert_eq!(c.get(0, 4), Some(0));
    assert_eq!(c.get(255, 4), Some(40));
    // The red and green channels stay zero; blue rises monotonically in 4-row blocks.
    let pixels: Vec<u32> = c.pixels().to_vec();
    for &p in &pixels {
        assert_eq!(p & 0x00FF_FF00, 0);
    }
    // The 4×4 Bayer matrix repeats every 4 pixels, so compare 4-pixel blocks.
    let block_sum = |bx: usize| -> u32 {
        let mut total = 0;
        for x in bx * 4..(bx + 1) * 4 {
            for y in 0..h as usize {
                total += pixels[y * w as usize + x];
            }
        }
        total
    };
    for bx in 1..(w as usize / 4) {
        assert!(
            block_sum(bx) >= block_sum(bx - 1),
            "block {bx} darker than {}",
            bx - 1
        );
    }
    // One row is shallow enough to be dithered, so its pixels are not all equal.
    let dithered = (0..h as usize).any(|y| {
        let start = y * w as usize;
        pixels[start..start + w as usize]
            .iter()
            .any(|&p| p != pixels[start])
    });
    assert!(dithered, "expected ordered dithering inside a row");
    // A three-stop gradient reaches the middle stop exactly.
    let mut c = new_canvas(101, 4);
    let sq = Path::rect(0, 0, 101 * FP, 4 * FP);
    let g = LinearGradient::new(
        Point::new(FP / 2, FP / 2),
        Point::new(100 * FP + FP / 2, FP / 2),
        &[
            Stop::new(0, Color::rgb(255, 0, 0)),
            Stop::new(500, Color::rgb(0, 128, 0)),
            Stop::new(1000, Color::rgb(0, 0, 255)),
        ],
    )
    .unwrap();
    c.fill_path(&sq, g, 255);
    assert_eq!(c.get(0, 2), Some(0x00FF_0000));
    assert_eq!(c.get(50, 2), Some(0x0000_8000));
    assert_eq!(c.get(100, 2), Some(0x0000_00FF));
}

#[test]
fn radial_gradient_goes_from_centre_colour_to_edge_colour() {
    let mut c = new_canvas(64, 64);
    let mut circle = Path::new();
    circle
        .move_to(62 * FP, 32 * FP)
        .cubic_to(62 * FP, 48 * FP, 48 * FP, 62 * FP, 32 * FP, 62 * FP)
        .cubic_to(16 * FP, 62 * FP, 2 * FP, 48 * FP, 2 * FP, 32 * FP)
        .cubic_to(2 * FP, 16 * FP, 16 * FP, 2 * FP, 32 * FP, 2 * FP)
        .cubic_to(48 * FP, 2 * FP, 62 * FP, 16 * FP, 62 * FP, 32 * FP)
        .close();
    let g = RadialGradient::new(
        Point::new(32 * FP, 32 * FP),
        30 * FP,
        &[
            Stop::new(0, Color::rgb(255, 255, 255)),
            Stop::new(1000, Color::rgb(255, 0, 0)),
        ],
    )
    .unwrap();
    c.fill_path(&circle, g, 255);
    let centre = c.get(32, 32).unwrap();
    let near_edge = c.get(58, 32).unwrap_or(0);
    let cr = (centre >> 16) & 0xFF;
    let cg = (centre >> 8) & 0xFF;
    assert!(
        cr > 240 && cg > 240,
        "centre should be near white: {centre:#x}"
    );
    // At x = 58 the pixel is 26.5 px from the centre, close to the 30 px edge.
    let er = (near_edge >> 16) & 0xFF;
    let eg = (near_edge >> 8) & 0xFF;
    assert!(
        er > 240 && eg < 60,
        "edge should be near red: {near_edge:#x}"
    );
    assert_eq!(c.get(0, 0), Some(0), "outside the circle stays empty");
}

#[test]
fn gradient_constructors_validate_stops() {
    let two = [
        Stop::new(0, Color::rgb(0, 0, 0)),
        Stop::new(1000, Color::rgb(255, 255, 255)),
    ];
    let p0 = Point::new(0, 0);
    let p1 = Point::new(10 * FP, 0);
    assert!(LinearGradient::new(p0, p1, &two).is_some());
    assert!(LinearGradient::new(p0, p0, &two).is_none(), "equal points");
    assert!(LinearGradient::new(p0, p1, &two[..1]).is_none(), "one stop");
    let mut many = [two[0]; MAX_STOPS + 1];
    for (i, s) in many.iter_mut().enumerate() {
        *s = Stop::new(i as u16, Color::rgb(0, 0, 0));
    }
    assert!(
        LinearGradient::new(p0, p1, &many).is_none(),
        "too many stops"
    );
    let not_ascending = [
        Stop::new(500, Color::rgb(0, 0, 0)),
        Stop::new(500, Color::rgb(1, 1, 1)),
    ];
    assert!(LinearGradient::new(p0, p1, &not_ascending).is_none());
    let too_high = [
        Stop::new(0, Color::rgb(0, 0, 0)),
        Stop::new(1001, Color::rgb(1, 1, 1)),
    ];
    assert!(LinearGradient::new(p0, p1, &too_high).is_none());
    assert!(RadialGradient::new(p0, 0, &two).is_none(), "zero radius");
    assert!(RadialGradient::new(p0, 5 * FP, &two).is_some());
    // Color converts to a solid paint; a valid gradient converts to its variant.
    let solid: Paint = Color::rgb(1, 2, 3).into();
    assert_eq!(solid, Paint::Solid(Color::rgb(1, 2, 3)));
    let g = LinearGradient::new(p0, p1, &two).unwrap();
    assert!(matches!(Paint::from(g), Paint::Linear(_)));
    // A gradient whose first stop starts at 50 stays at that colour before it.
    let mut c = new_canvas(10, 2);
    let sq = Path::rect(0, 0, 10 * FP, 2 * FP);
    let late = LinearGradient::new(
        Point::new(5 * FP, FP / 2),
        Point::new(9 * FP, FP / 2),
        &[
            Stop::new(500, Color::rgb(10, 20, 30)),
            Stop::new(1000, Color::rgb(200, 100, 50)),
        ],
    )
    .unwrap();
    c.fill_path(&sq, late, 255);
    assert_eq!(c.get(0, 1), Some(0x000A_141E));
}

#[test]
fn stroke_path_has_round_caps_and_closes_closed_contours() {
    let mut c = new_canvas(64, 64);
    let mut line = Path::new();
    line.move_to(10 * FP, 20 * FP).line_to(52 * FP, 20 * FP);
    c.stroke_path(&line, 4 * FP, Color::rgb(255, 255, 255), 255);
    assert_eq!(c.get(30, 20), Some(0x00FF_FFFF));
    assert_eq!(c.get(30, 18), Some(0x00FF_FFFF));
    assert_eq!(c.get(30, 14), Some(0));
    // Round cap: just before the end point still has coverage, far before has none.
    assert!(
        c.get(8, 20).unwrap() > 0,
        "round cap reaches 2 px past the end"
    );
    assert_eq!(c.get(5, 20), Some(0));

    // A closed contour also strokes the closing edge; the centre stays empty.
    let mut c = new_canvas(64, 64);
    let sq = Path::rect(12 * FP, 12 * FP, 40 * FP, 40 * FP);
    c.stroke_path(&sq, 4 * FP, Color::rgb(255, 255, 255), 255);
    assert_eq!(c.get(12, 20), Some(0x00FF_FFFF), "left edge");
    assert_eq!(c.get(51, 20), Some(0x00FF_FFFF), "right edge");
    assert_eq!(c.get(20, 12), Some(0x00FF_FFFF), "top edge");
    assert_eq!(c.get(32, 32), Some(0), "interior is empty");

    // A gradient paint works on strokes too: left end is darker than right.
    let mut c = new_canvas(64, 64);
    let mut line = Path::new();
    line.move_to(4 * FP, 30 * FP).line_to(60 * FP, 30 * FP);
    let g = LinearGradient::new(
        Point::new(4 * FP, 30 * FP),
        Point::new(60 * FP, 30 * FP),
        &[
            Stop::new(0, Color::rgb(0, 0, 0)),
            Stop::new(1000, Color::rgb(200, 200, 200)),
        ],
    )
    .unwrap();
    c.stroke_path(&line, 6 * FP, g, 255);
    let left = c.get(6, 30).unwrap();
    let right = c.get(58, 30).unwrap();
    assert!(left < right, "gradient stroke: left {left} right {right}");
    assert!(left > 0, "left end is not pure black");
}

#[test]
fn shadow_is_soft_offset_and_checks_its_scratch_buffer() {
    let mut c = new_canvas(100, 100);
    c.fill(Color::rgb(0, 0, 0));
    let rect = Path::rect(20 * FP, 20 * FP, 24 * FP, 24 * FP);
    let need = shadow_scratch_len(&rect, 4).unwrap();
    assert!(need > 24 * 24);
    assert!(need < 60 * 60);
    let mut scratch = vec![0u8; need];
    assert!(c.shadow(
        &rect,
        (16, 12),
        4,
        Color::rgb(255, 255, 255),
        255,
        &mut scratch
    ));
    // Centre of the shifted rectangle is bright.
    let inside = c.get(44, 44).unwrap();
    assert!(inside > 180, "shadow centre: {inside:#x}");
    // Far above-left there is nothing.
    assert_eq!(c.get(4, 4), Some(0));
    assert_eq!(c.get(20, 20), Some(0), "the original shape is not painted");
    // Just past the right edge of the shifted rectangle is a soft edge.
    let edge = c.get(64, 44).unwrap() & 0xFF;
    assert!(edge > 0 && edge < 200, "soft right edge: {edge}");
    let edge_left = c.get(32, 44).unwrap() & 0xFF;
    assert!(
        edge_left > 0 && edge_left < 200,
        "soft left edge: {edge_left}"
    );

    // Too small scratch buffer: returns false and changes nothing.
    let mut c = new_canvas(100, 100);
    c.fill(Color::rgb(0, 0, 0));
    let before = c.pixels().to_vec();
    let mut small = vec![0u8; need - 1];
    assert!(!c.shadow(
        &rect,
        (16, 12),
        4,
        Color::rgb(255, 255, 255),
        255,
        &mut small
    ));
    assert_eq!(c.pixels(), before.as_slice());

    // Radius zero: a hard copy of the offset shape.
    let mut c = new_canvas(100, 100);
    c.fill(Color::rgb(0, 0, 0));
    let need0 = shadow_scratch_len(&rect, 0).unwrap();
    let mut scratch0 = vec![0u8; need0];
    assert!(c.shadow(
        &rect,
        (16, 12),
        0,
        Color::rgb(255, 0, 0),
        255,
        &mut scratch0
    ));
    assert_eq!(c.get(44, 44), Some(0x00FF_0000));
    assert_eq!(c.get(34, 44), Some(0), "no blur reaches left of the edge");
    assert_eq!(c.get(59, 44), Some(0x00FF_0000), "inside the right edge");

    // Empty path and zero alpha are harmless no-ops.
    let mut c = new_canvas(10, 10);
    assert!(c.shadow(
        &Path::new(),
        (1, 1),
        2,
        Color::rgb(255, 255, 255),
        255,
        &mut []
    ));
    assert!(c.shadow(&rect, (1, 1), 2, Color::rgb(255, 255, 255), 0, &mut []));
}

#[test]
fn blur_softens_edges_and_keeps_uniform_regions_exact() {
    // A uniform region stays exactly the same colour after blurring.
    let mut c = new_canvas(80, 40);
    let base = Color::rgb(10, 20, 30);
    c.fill(base);
    let region = Rect::new(0, 0, 80, 40);
    let mut scratch = vec![0u32; blur_scratch_len(region)];
    assert!(c.blur(region, 3, &mut scratch));
    assert!(c.pixels().iter().all(|&p| p == rgb(base)));

    // A sharp black/white edge becomes a monotone ramp with partial shades.
    let (w, h) = (64, 16);
    let mut c = new_canvas(w, h);
    c.fill(Color::rgb(0, 0, 0));
    c.fill_rect(Rect::new(0, 0, 32, 16), Color::rgb(255, 255, 255));
    let region = Rect::new(0, 0, w as i32, h as i32);
    let mut scratch = vec![0u32; blur_scratch_len(region)];
    assert!(c.blur(region, 4, &mut scratch));
    let row: Vec<u32> = (0..w as i32).map(|x| c.get(x, 8).unwrap() & 0xFF).collect();
    assert_eq!(row[0], 255, "left edge pixel keeps its colour");
    assert_eq!(row[w as usize - 1], 0, "right edge pixel keeps its colour");
    for x in 1..row.len() {
        assert!(row[x] <= row[x - 1], "ramp is not monotone at {x}: {row:?}");
    }
    assert!(
        row.iter().any(|&v| v > 20 && v < 235),
        "expected partial shades in the ramp: {row:?}"
    );
    assert!(row[32] > 90 && row[32] < 170, "edge midpoint: {}", row[32]);

    // Radius zero is a no-op; too small scratch returns false and changes nothing.
    let mut c = new_canvas(16, 16);
    c.fill(Color::rgb(5, 6, 7));
    let before = c.pixels().to_vec();
    let mut tiny = vec![0u32; 10];
    let region = Rect::new(0, 0, 16, 16);
    assert!(!c.blur(region, 2, &mut tiny));
    assert_eq!(c.pixels(), before.as_slice());
    assert!(c.blur(region, 0, &mut tiny));
    assert_eq!(c.pixels(), before.as_slice());
    // A region partly outside the canvas only needs scratch for the clipped part.
    let mut clip_scratch = vec![0u32; 16 * 5];
    assert!(c.blur(Rect::new(-10, -10, 26, 15), 1, &mut clip_scratch));
    assert_eq!(
        c.pixels(),
        before.as_slice(),
        "uniform stays uniform after clipping"
    );
}

#[test]
fn vector_drawing_is_deterministic() {
    let draw = |buf: &mut [u32]| {
        let mut c = Canvas::new(buf, 96, 72).unwrap();
        c.fill(Color::rgb(4, 8, 12));
        let mut p = Path::new();
        p.move_to(10 * FP, 50 * FP)
            .cubic_to(20 * FP, 4 * FP, 60 * FP, 4 * FP, 80 * FP, 40 * FP)
            .quad_to(88 * FP, 58 * FP, 60 * FP, 64 * FP)
            .close();
        let g = LinearGradient::new(
            Point::new(10 * FP, 10 * FP),
            Point::new(80 * FP, 64 * FP),
            &[
                Stop::new(0, Color::rgb(200, 40, 40)),
                Stop::new(400, Color::rgb(20, 160, 120)),
                Stop::new(1000, Color::rgb(40, 60, 220)),
            ],
        )
        .unwrap();
        c.fill_path(&p, g, 220);
        c.stroke_path(&p, 3 * FP, Color::rgb(250, 230, 120), 200);
        let need = shadow_scratch_len(&p, 5).unwrap();
        let mut mask = vec![0u8; need];
        assert!(c.shadow(&p, (6, 7), 5, Color::rgb(0, 0, 0), 160, &mut mask));
        let region = Rect::new(4, 4, 40, 30);
        let mut px = vec![0u32; blur_scratch_len(region)];
        assert!(c.blur(region, 3, &mut px));
    };
    let mut a = vec![0u32; 96 * 72];
    let mut b = vec![0u32; 96 * 72];
    draw(&mut a);
    draw(&mut b);
    assert_eq!(a, b);
    assert!(a.iter().any(|&p| p != a[0]), "the scene drew something");
}

/// One box blur the plain way, one line at a time: what the fast one must equal.
fn box_axis_rgb(data: &mut [u32], w: usize, h: usize, r: usize, horizontal: bool) {
    let win = 2 * r + 1;
    let mut ring = [[0u32; 3]; 2 * MAX_BLUR_RADIUS as usize + 1];
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let max_pos = inner as isize - 1;
    let unpack = |p: u32| [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF];
    for line in 0..outer {
        let idx = |k: usize| {
            if horizontal {
                line * w + k
            } else {
                k * w + line
            }
        };
        let mut sum = [0u32; 3];
        for k in 0..win {
            let pos = (k as isize - r as isize).clamp(0, max_pos) as usize;
            let c = unpack(data[idx(pos)]);
            for ch in 0..3 {
                sum[ch] += c[ch];
            }
        }
        for x in 0..inner {
            let i = idx(x);
            let orig = unpack(data[i]);
            ring[x % win] = orig;
            let q = |s: u32| (s + win as u32 / 2) / win as u32;
            data[i] = (q(sum[0]) << 16) | (q(sum[1]) << 8) | q(sum[2]);
            if x + 1 >= inner {
                break;
            }
            let rem_pos = (x as isize - r as isize).clamp(0, max_pos) as usize;
            let out_val = if rem_pos == x {
                orig
            } else {
                ring[rem_pos % win]
            };
            for ch in 0..3 {
                sum[ch] -= out_val[ch];
            }
            let add_pos = (x as isize + r as isize + 1).min(max_pos) as usize;
            let c = unpack(data[idx(add_pos)]);
            for ch in 0..3 {
                sum[ch] += c[ch];
            }
        }
    }
}

#[test]
fn fast_blur_equals_plain_blur() {
    let mut seed = 5u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 8
    };
    for (w, h, r) in [
        (1, 1, 1),
        (1, 9, 3),
        (9, 1, 3),
        (3, 4, 40),
        (31, 17, 1),
        (64, 48, 10),
        (50, 70, 22),
        (300, 20, 255),
    ] {
        let mut fast: Vec<u32> = (0..w * h).map(|_| next() & 0xff_ffff).collect();
        if r == 255 {
            fast.fill(0xff_ffff);
        }
        let mut plain = fast.clone();
        box_blur_rgb(&mut fast, w, h, r);
        for _ in 0..3 {
            box_axis_rgb(&mut plain, w, h, r, true);
            box_axis_rgb(&mut plain, w, h, r, false);
        }
        assert_eq!(fast, plain, "{w}x{h} radius {r}");
    }
}

/// The quick blur of a picture differs from the full one by at most a few steps, and a
/// plain colour stays exactly as it was.
#[test]
fn soft_blur_is_close_to_blur() {
    let (w, h) = (203u32, 117u32);
    let scene = |x: usize, y: usize| {
        if (x / 40 + y / 30).is_multiple_of(2) {
            0x00c0_8040
        } else {
            0x0020_3050
        }
    };
    for (radius, shrink) in [(10, 2), (20, 4)] {
        let mut a: Vec<u32> = (0..(w * h) as usize)
            .map(|i| scene(i % w as usize, i / w as usize))
            .collect();
        let mut b = a.clone();
        let r = Rect::new(3, 5, 190, 101);
        let mut scratch = vec![0; blur_scratch_len(r)];
        assert!(
            Canvas::new(&mut a, w, h)
                .unwrap()
                .blur(r, radius, &mut scratch)
        );
        Canvas::new(&mut b, w, h)
            .unwrap()
            .soft_blur(r, radius, shrink);
        let worst = a.iter().zip(&b).map(|(&a, &b)| {
            [16, 8, 0]
                .map(|s| ((a >> s) & 0xff).abs_diff((b >> s) & 0xff))
                .into_iter()
                .max()
                .unwrap()
        });
        let worst = worst.max().unwrap();
        assert!(worst <= 14, "radius {radius}: off by {worst}");
        assert_eq!(a[0], b[0], "outside the region");
    }
    let mut flat = vec![0x0012_3456; 50 * 40];
    Canvas::new(&mut flat, 50, 40)
        .unwrap()
        .soft_blur(Rect::new(0, 0, 50, 40), 20, 4);
    assert!(flat.iter().all(|&p| p == 0x0012_3456));
    // Regions partly or wholly outside, and tiny ones, are fine.
    for r in [
        Rect::new(-9, -9, 12, 12),
        Rect::new(48, 38, 90, 90),
        Rect::new(70, 0, 5, 5),
        Rect::new(3, 3, 1, 1),
    ] {
        Canvas::new(&mut flat, 50, 40).unwrap().soft_blur(r, 20, 4);
    }
}
