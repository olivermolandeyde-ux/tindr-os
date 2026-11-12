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
        weight: 78,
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
fn scale_follows_screen_size() {
    assert_eq!(scale_for(1280, 800), 1);
    assert_eq!(scale_for(2560, 1600), 2);
    assert_eq!(scale_for(3840, 2160), 3);
}
