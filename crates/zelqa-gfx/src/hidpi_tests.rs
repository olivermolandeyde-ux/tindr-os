// SPDX-License-Identifier: Apache-2.0
//! Host tests for integer HiDPI scaling.

use super::*;
use crate::vector::Path;
use zelqa_font::{WEIGHT_REGULAR, system_fonts};

const PNG_DEMO: &[u8] = include_bytes!("../../../assets/png/zelqa-demo.png");

#[test]
fn scale_accepts_only_valid_integer_factors() {
    assert!(Scale::new(0).is_none());
    assert!(Scale::new(9).is_none());
    for f in 1..=hidpi::MAX_FACTOR {
        let s = Scale::new(f).unwrap();
        assert_eq!(s.factor(), f);
        assert_eq!(s.length(7), 7 * f as i32);
        assert_eq!(s.length(-7), -7 * f as i32);
    }
    let s = Scale::new(2).unwrap();
    assert_eq!(s.rect(Rect::new(3, 4, 5, 6)), Rect::new(6, 8, 10, 12));
    // Saturating at the extremes.
    assert_eq!(s.length(i32::MAX), i32::MAX);
    assert_eq!(s.length(i32::MIN), i32::MIN);
}

#[test]
fn scaled_path_doubles_points_and_keeps_contours() {
    let p = Path::rect(10, 20, 30, 40);
    let s = Scale::new(2).unwrap();
    let q = s.path(&p);
    assert_eq!(q.len(), p.len());
    assert_eq!(q.contour_count(), p.contour_count());
    assert_eq!(q.bounds(), Some((20, 40, 80, 120)));
    assert!(q.is_overflowed() == p.is_overflowed());
    assert!(p.scaled(0).is_empty());
    assert!(p.scaled(-2).is_empty());
}

#[test]
fn scaled_style_measures_and_draws_larger_text() {
    let base = Style {
        size: 24,
        weight: WEIGHT_REGULAR,
        tracking: 0,
    };
    let s = Scale::new(2).unwrap();
    let doubled = s.style(&base);
    assert_eq!(doubled.size, 48);
    assert_eq!(doubled.weight, base.weight);
    assert_eq!(doubled.tracking, base.tracking);

    let fonts = system_fonts();
    let w0 = fonts.measure("ZELQA", &base);
    let w1 = fonts.measure("ZELQA", &doubled);
    assert!(
        w1 >= w0 * 2 && w1 <= w0 * 2 + 5 * FP,
        "measure base={w0} doubled={w1}"
    );
    let ink = |style: &Style| {
        let mut sum = 0u32;
        fonts.draw_glyph('A', 0, style.size as i32 * FP, style, &mut |_, _, a| {
            sum += u32::from(a);
        });
        sum
    };
    let ink0 = ink(&base);
    let ink1 = ink(&doubled);
    assert!(ink0 > 0, "base glyph produced no coverage");
    assert!(ink1 > ink0 * 2, "base ink={ink0}, doubled ink={ink1}");
}

#[test]
fn scaled_image_replicates_each_pixel_into_a_block() {
    let img = zelqa_png::decode(PNG_DEMO).unwrap();
    let s = Scale::new(2).unwrap();
    let big = s.image(&img).unwrap();
    assert_eq!(big.width(), img.width() * 2);
    assert_eq!(big.height(), img.height() * 2);
    for y in 0..img.height() {
        for x in 0..img.width() {
            let px = img.pixel(x, y).unwrap();
            for dy in 0..2 {
                for dx in 0..2 {
                    assert_eq!(big.pixel(x * 2 + dx, y * 2 + dy), Some(px));
                }
            }
        }
    }
    let same = img.scaled(1).unwrap();
    assert_eq!(same, img);
    assert!(img.scaled(0).is_none());
    assert!(img.scaled(u32::MAX).is_none());
}

#[test]
fn scaled_layer_replicates_pixels_and_moves_position() {
    let mut src = Layer::new(2, 2).unwrap();
    let values = [0x00112233u32, 0x00445566, 0x00778899, 0x00AABBCC];
    src.pixels_mut().copy_from_slice(&values);
    src.set_position(3, 5);
    src.set_opacity(180);
    src.set_visible(false);
    let s = Scale::new(2).unwrap();
    let dst = s.layer(&src).unwrap();
    assert_eq!((dst.width(), dst.height()), (4, 4));
    assert_eq!(dst.position(), (6, 10));
    assert_eq!(dst.opacity(), 180);
    assert!(!dst.is_visible());
    for y in 0..4 {
        for x in 0..4 {
            let expect = values[(y / 2) * 2 + x / 2];
            assert_eq!(dst.pixels()[y * 4 + x], expect);
        }
    }
}
