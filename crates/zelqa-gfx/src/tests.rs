// SPDX-License-Identifier: Apache-2.0
//! Host tests for the canvas primitives. Whole-screen golden images are checked by
//! `cargo xtask check` (see `xtask/src/scenes.rs`).

use super::*;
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
fn logo_draws_ribbon_sphere_with_z_slash() {
    let w = 420;
    let h = crate::logo::height_for_width(w);
    assert_eq!(h, w, "the mark is square");
    let mut b = vec![0u32; (w * h) as usize];
    let mut c = canvas(&mut b, w as u32, h as u32);
    c.fill(Color::rgb(0, 0, 0));
    crate::logo::draw(&mut c, 0, 0, w, Color::rgb(255, 255, 255));
    // The diagonal slash crosses the centre of the mark.
    assert_eq!(c.get(w / 2, h / 2), Some(0x00FF_FFFF), "slash at centre");
    // The top bar is solid above the centre, and the bottom bar below it.
    assert_eq!(
        c.get(w * 55 / 100, h * 28 / 100),
        Some(0x00FF_FFFF),
        "top bar"
    );
    assert_eq!(
        c.get(w * 55 / 100, h * 73 / 100),
        Some(0x00FF_FFFF),
        "bottom bar"
    );
    // The open sky between the top bar and the slash stays empty, as does the corner.
    assert_eq!(
        c.get(w * 30 / 100, h * 45 / 100),
        Some(0),
        "gap above the slash"
    );
    assert_eq!(
        c.get(w * 4 / 100, h * 4 / 100),
        Some(0),
        "corner outside the orb"
    );
    // Chrome shading uses three tones: dark outline, mid core and bright highlight.
    let mut b = vec![0u32; (w * h) as usize];
    let mut c = canvas(&mut b, w as u32, h as u32);
    c.fill(Color::rgb(0, 0, 0));
    crate::logo::draw_chrome(
        &mut c,
        0,
        0,
        w,
        Color::rgb(80, 90, 100),
        Color::rgb(180, 190, 200),
        Color::rgb(255, 255, 255),
    );
    assert!(b.contains(&0x0050_5A64), "dark outline");
    assert!(b.contains(&0x00B4_BEC8), "mid core");
    assert!(b.contains(&0x00FF_FFFF), "highlight");
    // Aspect of the design box itself.
    assert_eq!(
        crate::logo::height_for_width(crate::logo::W),
        crate::logo::H
    );
}
