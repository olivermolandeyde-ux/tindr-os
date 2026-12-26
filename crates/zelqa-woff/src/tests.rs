// SPDX-License-Identifier: Apache-2.0
//! The fonts are made by `testdata/build.py`.

use alloc::rc::Rc;
use alloc::vec::Vec;

use zelqa_font::{FP, Style, Typeface};

use crate::{Face, Font, brotli};

const POINTS: [&[u8]; 3] = [
    include_bytes!("../testdata/points.ttf"),
    include_bytes!("../testdata/points.woff"),
    include_bytes!("../testdata/points.woff2"),
];
const STRINGS: &[u8] = include_bytes!("../testdata/strings.woff2");
const GLIDER: &[u8] = include_bytes!("../testdata/glider.woff2");

const STYLE: Style = Style {
    size: 100,
    weight: 400,
    tracking: 0,
};

/// The box round all of an outline, in font units.
fn around(font: &Font, c: char, weight: u16) -> (i32, i32, i32, i32) {
    let glyph = font.glyph(c).expect("a letter");
    let all: Vec<(i32, i32)> = font.outline(glyph, weight).0.concat();
    let x = all.iter().map(|p| p.0);
    let y = all.iter().map(|p| p.1);
    let min = (x.clone().min().unwrap(), y.clone().min().unwrap());
    let max = (x.max().unwrap(), y.max().unwrap());
    (min.0 / 16, min.1 / 16, max.0 / 16, max.1 / 16)
}

#[test]
fn packed_words_are_unpacked() {
    let packed = include_bytes!("../testdata/words.br");
    let words = "Blåbærsyltetøy, the time of the people and the government. The World is ";
    assert_eq!(
        brotli::unpack(packed, 10_000).unwrap(),
        words.repeat(9).as_bytes()
    );
    assert_eq!(brotli::unpack(packed, 600), Err(brotli::Broken));
    // Nothing, and a stretch that is not packed at all.
    assert_eq!(brotli::unpack(&[0x3b], 10).unwrap(), b"");
    assert!(brotli::unpack(&[], 10).is_err());
}

#[test]
fn a_font_is_the_same_in_every_wrapping() {
    for file in POINTS {
        let font = Font::read(file).unwrap();
        assert_eq!((font.units(), font.weights()), (1000, None));
        assert_eq!(around(&font, 'A', 400), (50, 0, 450, 700));
        // Half as wide as the accent is, and put where it is said.
        assert_eq!(around(&font, 'Á', 400), (50, 0, 450, 780));
        assert_eq!(font.outline(font.glyph('Á').unwrap(), 400).0.len(), 2);
        // The bends come halfway between the points they go towards.
        assert_eq!(around(&font, 'O', 400), (50, 100, 550, 600));
        assert!(font.glyph('B').is_none() && font.glyph('😀') == font.glyph('O'));
        let (a, v) = (font.glyph('A').unwrap(), font.glyph('V').unwrap());
        assert_eq!(
            (font.pair(a, v), font.pair(v, a), font.pair(a, a)),
            (-80, -60, 0)
        );
        let accented = font.glyph('Á').unwrap();
        assert_eq!(font.pair(v, accented), -60);
    }
}

#[test]
fn outlines_that_are_programs_are_followed() {
    let font = Font::read(STRINGS).unwrap();
    assert_eq!(around(&font, 'A', 400), (50, 0, 450, 700));
    assert_eq!(around(&font, 'O', 400), (50, 100, 550, 600));
    // On a round line: as far from the middle everywhere.
    let ring = font.outline(font.glyph('O').unwrap(), 400).0;
    assert!(ring[0].len() > 20);
    for &(x, y) in &ring[0] {
        let (x, y) = (f64::from(x) / 16.0 - 300.0, f64::from(y) / 16.0 - 350.0);
        assert!((x.hypot(y) - 250.0).abs() < 3.0, "{x} {y}");
    }
}

#[test]
fn a_weight_glides_between_those_that_are_drawn() {
    let font = Font::read(GLIDER).unwrap();
    assert_eq!(font.weights(), Some((100, 900)));
    let wide = |weight| around(&font, 'V', weight).2 - 50;
    assert_eq!(
        (wide(100), wide(400), wide(900), wide(1000)),
        (100, 400, 800, 800)
    );
    assert_eq!(wide(250), 250);
    // 650 is to look as 500 would: a fifth of the way.
    assert_eq!(wide(650), 480);
    // How wide the letter is goes along, and so do letters made of others.
    let own = |c, weight| font.outline(font.glyph(c).unwrap(), weight).1 / 16;
    assert_eq!(
        (own('V', 100), own('V', 400), own('V', 900)),
        (200, 500, 900)
    );
    assert_eq!(around(&font, 'Á', 900).2, 850);
    // Another outline stands for `A` when it is heavy.
    let (a, font) = (font.glyph('A').unwrap(), Rc::new(font));
    assert!(font.swaps(600).is_empty());
    let heavy = font.swaps(800);
    assert_eq!(font.outline(heavy[&a], 900).1, font.outline(a, 900).1);
    assert_eq!(around_of(&font, heavy[&a]), 857);
    let style = Style {
        size: 1000,
        ..STYLE
    };
    let mut right = 0;
    Face::new(font, 900, false).draw_glyph('A', 0, 0, &style, &mut |x, _, _| right = right.max(x));
    assert_eq!(right, 856);
}

fn around_of(font: &Font, glyph: u16) -> i32 {
    let all = font.outline(glyph, 900).0.concat();
    all.iter().map(|p| p.0).max().unwrap() / 16
}

#[test]
fn words_are_set_in_the_font() {
    let face = Face::read(POINTS[2], 400).unwrap();
    assert!(face.has_glyph('A') && !face.has_glyph('b'));
    assert_eq!(face.advance('A', &STYLE), 50 * FP);
    let spaced = Style {
        tracking: 100,
        ..STYLE
    };
    assert_eq!(face.advance('A', &spaced), 60 * FP);
    assert_eq!(face.measure("AV", &STYLE), 92 * FP);
    let mut ink = Vec::new();
    face.draw_glyph('A', 0, 100 * FP, &STYLE, &mut |x, y, a| ink.push((x, y, a)));
    assert!(
        ink.iter()
            .all(|p| (5..45).contains(&p.0) && (30..100).contains(&p.1) && p.2 == 255)
    );
    assert_eq!(ink.len(), 40 * 70);
    // One that leans goes further to the right the higher it is.
    let font = Rc::new(Font::read(POINTS[0]).unwrap());
    let mut top = 0;
    Face::new(font, 400, true).draw_glyph('A', 0, 0, &STYLE, &mut |x, _, _| top = top.max(x));
    assert_eq!(top, 58);
}

#[test]
fn no_broken_font_stops_the_reading() {
    let mut state = 0x1234_5678u32;
    let mut next = |n: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize % n
    };
    let mut read = 0;
    for file in POINTS.into_iter().chain([STRINGS, GLIDER]) {
        for _ in 0..3000 {
            let mut bytes = file.to_vec();
            for _ in 0..1 + next(3) {
                let at = next(bytes.len());
                bytes[at] = match next(3) {
                    0 => 0xff,
                    1 => bytes[at] ^ (1 << next(8)),
                    _ => next(256) as u8,
                };
            }
            if next(4) == 0 {
                bytes.truncate(next(bytes.len()));
            }
            let Ok(font) = Font::read(&bytes) else {
                continue;
            };
            read += 1;
            let _ = font.swaps(700);
            for glyph in 0..10 {
                let _ = font.outline(glyph, 700);
                let _ = font.pair(glyph, 3);
            }
        }
    }
    assert!(read > 1000, "{read}");
    // The packed words, broken in the same way.
    let packed = include_bytes!("../testdata/words.br");
    for _ in 0..5000 {
        let mut bytes = packed.to_vec();
        let at = next(bytes.len());
        bytes[at] = next(256) as u8;
        let _ = brotli::unpack(&bytes, 100_000);
    }
}
