// SPDX-License-Identifier: Apache-2.0
//! Host tests for the canvas primitives. Whole-screen golden images are checked by
//! `cargo xtask check` (see `xtask/src/scenes.rs`).

use super::*;
use std::boxed::Box;
use std::vec;

fn canvas(buf: &mut [u32], w: u32, h: u32) -> Canvas<'_> {
    Canvas::new(buf, w, h).unwrap()
}

#[test]
fn canvas_rejects_bad_sizes() {
    let mut b = vec![0u32; 10];
    assert!(Canvas::new(&mut b, 4, 3).is_none());
    assert!(Canvas::new(&mut b, 0, 3).is_none());
    assert!(Canvas::new(&mut b, 5, 2).is_some());
}

#[test]
fn formats_encode_channels() {
    let c = 0x00_11_22_33;
    assert_eq!(Format::Bgrx.encode(c), 0x0011_2233);
    assert_eq!(Format::Rgbx.encode(c), 0x0033_2211);
    let m = Format::Masks {
        r: 0xF800,
        g: 0x07E0,
        b: 0x001F,
    };
    assert_eq!(m.encode(0x00FF_FFFF), 0xFFFF);
    assert_eq!(m.encode(0x00FF_0000), 0xF800);
}

#[test]
fn mix_is_exact_at_ends_and_rounds() {
    assert_eq!(mix(0x000000, 0xFFFFFF, 0), 0);
    assert_eq!(mix(0x000000, 0xFFFFFF, 255), 0xFFFFFF);
    assert_eq!(mix(0x000000, 0xFFFFFF, 128), 0x808080);
}

#[test]
fn fill_rect_clips() {
    let mut b = vec![0u32; 16];
    let mut c = canvas(&mut b, 4, 4);
    c.fill_rect(Rect::new(-2, 2, 4, 10), Color::rgb(1, 2, 3));
    let set: std::vec::Vec<_> = (0..16).filter(|&i| b[i] != 0).collect();
    assert_eq!(set, [8, 9, 12, 13]);
}

#[test]
fn gradient_is_monotonic_on_average_and_dithered() {
    let (w, h) = (64, 256);
    let mut b = vec![0u32; w * h];
    let mut c = canvas(&mut b, w as u32, h as u32);
    c.vertical_gradient(
        Rect::new(0, 0, w as i32, h as i32),
        Color::rgb(0, 0, 0),
        Color::rgb(0, 0, 40),
    );
    let row_avg = |y: usize| b[y * w..(y + 1) * w].iter().map(|p| p & 0xFF).sum::<u32>();
    assert_eq!(row_avg(0), 0);
    assert_eq!(row_avg(h - 1), 40 * w as u32);
    // The dither pattern repeats every 4 rows, so compare 4-row blocks.
    let block = |b: usize| (4 * b..4 * b + 4).map(row_avg).sum::<u32>();
    for b in 1..h / 4 {
        assert!(
            block(b) >= block(b - 1),
            "block {b} darker than the one above"
        );
    }
    // A shallow gradient must mix two neighbouring values inside one row (no bands).
    let mid = &b[100 * w..101 * w];
    assert!(mid.iter().any(|&p| p != mid[0]));
}

#[test]
fn round_rect_corners_are_soft_and_centre_solid() {
    let mut b = vec![0u32; 40 * 40];
    let mut c = canvas(&mut b, 40, 40);
    c.fill_round_rect(Rect::new(0, 0, 40, 40), 10, Color::rgb(255, 255, 255), 255);
    assert_eq!(b[20 * 40 + 20], 0xFFFFFF);
    assert_eq!(b[0], 0, "corner pixel outside the radius stays empty");
    let edge = b[2 * 40 + 2] & 0xFF;
    assert!(edge > 0 && edge < 255 || edge == 0, "anti-aliased");
    assert!(
        (1..255).any(|v| b.iter().any(|&p| p & 0xFF == v)),
        "some partial coverage"
    );
}

#[test]
fn stroke_and_fill_below_cover_expected_sides() {
    let mut b = vec![0u32; 32 * 32];
    let mut c = canvas(&mut b, 32, 32);
    let line = [(0, 16 * FP), (32 * FP, 16 * FP)];
    c.fill_below(&line, Color::rgb(0, 0, 200), 255);
    assert_eq!(c.get(5, 5), Some(0));
    assert_eq!(c.get(5, 20), Some(200));
    c.stroke(&line, 2 * FP, Color::rgb(200, 0, 0), 255);
    assert_eq!(c.get(10, 16).unwrap() >> 16, 200);
    assert_eq!(c.get(10, 15).unwrap() >> 16, 200);
    assert_eq!(c.get(10, 12), Some(0));
}

#[test]
fn text_wrapping_breaks_between_words() {
    let mut b = vec![0u32; 200 * 100];
    let mut c = canvas(&mut b, 200, 100);
    let s = Style {
        size: 15,
        weight: zelqa_font::WEIGHT_REGULAR,
        tracking: 0,
    };
    let lh = 20 * FP;
    let one = c.text_wrapped(
        "kort",
        0,
        20 * FP,
        190 * FP,
        lh,
        &s,
        Color::rgb(255, 255, 255),
    );
    assert_eq!(one, 40 * FP);
    let three = c.text_wrapped(
        "dette er en lang setning som må brytes over flere linjer her",
        0,
        20 * FP,
        190 * FP,
        lh,
        &s,
        Color::rgb(255, 255, 255),
    );
    assert!(three >= 60 * FP, "wrapped onto at least two lines");
}

#[test]
fn present_converts_and_respects_stride() {
    let mut b = vec![0x00AA_BBCC; 4];
    let c = canvas(&mut b, 2, 2);
    let mut fb = vec![0u32; 3 * 2];
    present(&c, &mut fb, 2, 2, 3, Format::Rgbx);
    assert_eq!(fb, [0xCCBBAA, 0xCCBBAA, 0, 0xCCBBAA, 0xCCBBAA, 0]);
}

#[test]
fn present_regions_converts_only_named_rectangles() {
    let mut b = vec![0x00AA_BBCC; 4 * 4];
    let c = canvas(&mut b, 4, 4);
    let mut fb = vec![0u32; 5 * 4];
    present_regions(
        &c,
        &mut fb,
        4,
        4,
        5,
        Format::Rgbx,
        &[
            Rect::new(1, 1, 2, 2),
            Rect::new(-5, -5, 2, 2),
            Rect::new(3, 3, 10, 10),
            Rect::new(8, 8, 2, 2),
        ],
    );
    for (i, &px) in fb.iter().enumerate() {
        let in_region = matches!(i, 6 | 7 | 11 | 12 | 18);
        assert_eq!(px, if in_region { 0xCCBBAA } else { 0 }, "fb[{i}]");
    }
    // A rectangle in the stride padding is ignored.
    assert_eq!(fb[4], 0);
}

#[test]
fn scale_follows_screen_size() {
    assert_eq!(scale_for(1280, 800), 1);
    for (w, h) in [(1680, 1050), (1920, 1080), (1920, 1200)] {
        assert_eq!(scale_for(w, h), 1, "{w}x{h}");
    }
    assert_eq!(scale_for(2560, 1440), 2);
    assert_eq!(scale_for(2880, 1864), 2);
    assert_eq!(scale_for(2560, 1600), 2);
    assert_eq!(scale_for(3840, 2160), 3);
}

#[test]
fn fill_polygon_is_solid_inside_and_empty_outside() {
    let mut b = vec![0u32; 40 * 40];
    let mut c = canvas(&mut b, 40, 40);
    // Axis-aligned square covering pixels 8..24 in both axes (edge at 8 and 24).
    let sq = [
        (8 * FP, 8 * FP),
        (24 * FP, 8 * FP),
        (24 * FP, 24 * FP),
        (8 * FP, 24 * FP),
    ];
    c.fill_polygon(&sq, Color::rgb(255, 255, 255), 255);
    assert_eq!(c.get(16, 16), Some(0x00FF_FFFF));
    // Pixel 8 has its centre at 8.5, half a pixel inside the left edge, so it is solid.
    assert_eq!(c.get(8, 16), Some(0x00FF_FFFF));
    // Pixel 7 has its centre at 7.5, half a pixel outside, so coverage is 0.
    assert_eq!(c.get(7, 16), Some(0));
    assert_eq!(c.get(4, 16), Some(0));
    assert_eq!(c.get(30, 16), Some(0));
    assert_eq!(c.get(16, 4), Some(0));
    // A concave notch: chevron opening downward, like the logo's right peak.
    let mut b = vec![0u32; 40 * 40];
    let mut c = canvas(&mut b, 40, 40);
    let chev = [
        (20 * FP, 4 * FP),
        (36 * FP, 36 * FP),
        (28 * FP, 36 * FP),
        (20 * FP, 20 * FP),
        (12 * FP, 36 * FP),
        (4 * FP, 36 * FP),
    ];
    c.fill_polygon(&chev, Color::rgb(200, 200, 200), 255);
    assert_eq!(c.get(20, 10), Some(0x00C8_C8C8));
    // The notch, on the baseline between the two inner feet, is empty.
    assert_eq!(c.get(20, 32), Some(0));
}

#[test]
fn fill_polygon_diagonals_have_a_coverage_ramp() {
    // A long diagonal that is not 45° (so it is not phase-locked to the pixel
    // grid) must show a ramp of partial shades, not a 1-bit staircase.
    let (w, h) = (96, 80);
    let mut b = vec![0u32; w * h];
    let mut c = canvas(&mut b, w as u32, h as u32);
    c.fill(Color::rgb(0, 0, 0));
    let tri = [(6 * FP, 74 * FP), (90 * FP, 12 * FP), (90 * FP, 74 * FP)];
    c.fill_polygon(&tri, Color::rgb(255, 255, 255), 255);
    assert_eq!(c.get(80, 60), Some(0x00FF_FFFF));
    assert_eq!(c.get(5, 5), Some(0));
    let mut shades: std::vec::Vec<u32> = b
        .iter()
        .copied()
        .filter(|&p| p > 0 && p < 0x00FF_FFFF)
        .collect();
    shades.sort_unstable();
    shades.dedup();
    assert!(
        shades.len() >= 8,
        "diagonal should show a coverage ramp, got {} shades: {shades:?}",
        shades.len()
    );
    let lum = |p: u32| p & 0xFF;
    assert!(
        lum(shades[0]) < 80,
        "darkest step too bright: {:#x}",
        shades[0]
    );
    assert!(
        lum(*shades.last().unwrap()) > 175,
        "lightest step too dark: {:#x}",
        shades.last().unwrap()
    );
}

#[test]
fn logo_draws_hexagon_pouring_into_a_drop() {
    for w in [64, 420, 700] {
        let h = crate::logo::height_for_width(w);
        assert_eq!(h, w, "the mark is square");
        let mut b = vec![0u32; (w * h) as usize];
        let mut c = canvas(&mut b, w as u32, h as u32);
        c.fill(Color::rgb(0, 0, 0));
        crate::logo::draw(&mut c, 0, 0, w, Color::rgb(255, 255, 255));
        let at = |x: i32, y: i32| c.get(w * x / 1000, h * y / 1000);
        assert_eq!(at(498, 58), Some(0x00FF_FFFF), "top edge at {w}");
        assert_eq!(at(129, 425), Some(0x00FF_FFFF), "left edge at {w}");
        assert_eq!(at(792, 850), Some(0x00FF_FFFF), "drop at {w}");
        assert_eq!(at(498, 280), Some(0), "hollow hexagon at {w}");
        assert_eq!(at(40, 40), Some(0), "background removed at {w}");
    }
    // Colour follows the caller, and a mark hanging over an edge is clipped.
    let mut b = vec![0u32; 100 * 100];
    let mut c = canvas(&mut b, 100, 100);
    c.fill(Color::rgb(0, 0, 0));
    crate::logo::draw(&mut c, -50, -50, 420, Color::rgb(80, 90, 100));
    assert!(b.contains(&0x0050_5A64), "drawn in the given colour");
    // Aspect of the design box itself.
    assert_eq!(
        crate::logo::height_for_width(crate::logo::W),
        crate::logo::H
    );
}

/// Shapes that lie partly or wholly outside the canvas never touch memory they should not.
#[test]
fn shapes_outside_the_canvas_are_ignored() {
    let c = Color::rgb(255, 0, 0);
    for r in [
        Rect::new(70, 2, 4, 9),
        Rect::new(-20, 2, 4, 9),
        Rect::new(2, 70, 9, 4),
        Rect::new(2, -20, 9, 4),
        Rect::new(5, 5, -3, 4),
        Rect::new(5, 5, 4, -3),
        Rect::new(i32::MAX - 2, 0, 9, 9),
    ] {
        let mut px = vec![7u32; 40 * 30];
        let mut canvas = Canvas::new(&mut px, 40, 30).unwrap();
        canvas.fill_rect(r, c);
        canvas.fill_round_rect(r, 0, c, 90);
        canvas.fill_round_rect(r, 3, c, 90);
        canvas.vertical_gradient(r, c, c);
        canvas.soft_blur(r, 10, 2);
        if r.w > 0 && r.h > 0 {
            canvas.put(r, &vec![9; (r.w * r.h) as usize]);
        }
        assert!(px.iter().all(|&p| p == 7), "{r:?}");
    }
}

type Draw<'a> = Box<dyn FnMut(&mut Canvas<'_>) + 'a>;

/// What is drawn within a rectangle never lands outside it, whichever way it is drawn.
#[test]
fn nothing_is_drawn_outside_the_limits() {
    use crate::vector::Path;
    use std::vec::Vec;
    let (w, h) = (64i32, 48i32);
    let r = Rect::new(20, 10, 18, 15);
    let white = Color::rgb(255, 255, 255);
    let all = Rect::new(-5, -5, 80, 60);
    let circle = {
        let mut p = Path::new();
        p.move_to(0, 0)
            .line_to(64 * FP, 4 * FP)
            .line_to(30 * FP, 48 * FP)
            .close();
        p
    };
    let mut scratch = vec![0u8; crate::shadow_scratch_len(&circle, 6).unwrap()];
    let mut draws: Vec<Draw<'_>> = vec![
        Box::new(|c| c.fill_rect(all, white)),
        Box::new(|c| c.fill_round_rect(all, 9, white, 200)),
        Box::new(|c| c.fill_round_rect(all, 0, white, 200)),
        Box::new(|c| c.vertical_gradient(all, white, white)),
        Box::new(|c| c.fill_below(&[(0, 0), (64 * FP, 0)], white, 200)),
        Box::new(|c| c.stroke(&[(0, 0), (64 * FP, 48 * FP)], 20 * FP, white, 255)),
        Box::new(|c| c.fill_polygon(&[(0, 0), (64 * FP, 0), (0, 48 * FP)], white, 255)),
        Box::new(|c| c.fill_path(&circle, white, 255)),
        Box::new(|c| c.stroke_path(&circle, 9 * FP, white, 255)),
        Box::new(|c| c.put(Rect::new(0, 0, 64, 48), &[0xff_ffff; 64 * 48])),
        Box::new(|c| c.copy_part(&[0xff_ffff; 64 * 48], all)),
        Box::new(|c| c.blend(3, 3, white, 255)),
        Box::new(|c| {
            c.shadow(&circle, (4, 4), 6, white, 255, &mut scratch);
        }),
    ];
    for (i, draw) in draws.iter_mut().enumerate() {
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w as u32, h as u32).unwrap();
        c.within(r, |c| draw(c));
        c.blend(1, 1, white, 255);
        assert_eq!(
            c.get(1, 1),
            Some(0xff_ffff),
            "{i}: the limits are lifted again"
        );
        for (at, &p) in px.iter().enumerate() {
            let (x, y) = (at as i32 % w, at as i32 / w);
            let within = x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
            assert!(p == 0 || within || (x, y) == (1, 1), "{i} at {x},{y}");
        }
    }
}

/// Limits inside limits only make the place smaller.
#[test]
fn limits_do_not_reach_outside_the_ones_around_them() {
    let mut px = vec![0u32; 100];
    let mut c = canvas(&mut px, 10, 10);
    let white = Color::rgb(255, 255, 255);
    c.within(Rect::new(2, 2, 3, 3), |c| {
        c.within(Rect::new(0, 0, 10, 10), |c| {
            c.fill_rect(Rect::new(0, 0, 10, 10), white)
        });
        c.within(Rect::new(7, 7, 2, 2), |c| c.blend(7, 7, white, 255));
    });
    assert_eq!(px.iter().filter(|&&p| p != 0).count(), 9);
}
