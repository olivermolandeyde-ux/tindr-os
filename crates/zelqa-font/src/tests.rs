// SPDX-License-Identifier: Apache-2.0
//! Host tests for ZELQA Sans: coverage of the character set, metrics and the rasteriser.

use super::*;
use std::collections::BTreeMap;
use std::vec::Vec;

fn render(c: char, size: u32, weight: u32) -> BTreeMap<(i32, i32), u8> {
    let mut m = BTreeMap::new();
    let style = Style {
        size,
        weight,
        tracking: 0,
    };
    draw_glyph(c, 0, size as i32 * FP, &style, &mut |x, y, a| {
        assert!(
            m.insert((x, y), a).is_none(),
            "pixel ({x},{y}) plotted twice"
        );
    });
    m
}

#[test]
fn every_required_character_exists() {
    let required = "ABCDEFGHIJKLMNOPQRSTUVWXYZÆØÅabcdefghijklmnopqrstuvwxyzæøå0123456789\
                    .,:;!?'\"-_()[]{}/\\|+=<>*#%^~$&@` ÄÖÜäöüÉé–—°·×→…";
    let missing: Vec<char> = required.chars().filter(|&c| lookup(c).is_none()).collect();
    assert!(missing.is_empty(), "missing glyphs: {missing:?}");
    // Unknown characters fall back to the replacement glyph, never to nothing.
    assert_eq!(glyph('\u{1F600}').ch, '\u{FFFD}');
    assert!(
        GLYPHS.windows(2).all(|w| w[0].ch < w[1].ch),
        "table must be sorted"
    );
}

#[test]
fn norwegian_letters_differ_from_their_base_letters() {
    for (a, b) in [
        ('æ', 'a'),
        ('ø', 'o'),
        ('å', 'a'),
        ('Æ', 'A'),
        ('Ø', 'O'),
        ('Å', 'A'),
    ] {
        let (ra, rb) = (render(a, 32, 80), render(b, 32, 80));
        let diff = ra
            .keys()
            .chain(rb.keys())
            .filter(|k| ra.get(k) != rb.get(k))
            .count();
        assert!(diff > 40, "{a} and {b} differ in only {diff} pixels");
    }
}

#[test]
fn coverage_is_solid_inside_and_soft_at_edges() {
    // 'l' at 30 px with weight 100: a 3 px wide bar centred on x = 125 units = 3.75 px,
    // so it covers 2.25..5.25 px: columns 3 and 4 fully, 2 by 3/4 and 5 by 1/4.
    let m = render('l', 30, 100);
    assert_eq!(m.get(&(3, 15)), Some(&255));
    assert_eq!(m.get(&(4, 15)), Some(&255));
    assert_eq!(m.get(&(2, 15)), Some(&191));
    assert_eq!(m.get(&(5, 15)), Some(&63));
    assert_eq!(m.get(&(1, 15)), None);
    assert_eq!(m.get(&(6, 15)), None);
    // The stem runs from the ascender (740 units = 22.2 px above the baseline at y = 30 px)
    // down to the baseline, cut flat at both ends.
    assert_eq!(m.get(&(3, 29)), Some(&255));
    assert_eq!(m.get(&(3, 30)), None);
    assert_eq!(m.get(&(3, 8)), Some(&255));
    assert_eq!(m.get(&(3, 7)), Some(&50)); // 0.2 px covered (rounded down)
    assert_eq!(m.get(&(3, 6)), None);
}

#[test]
fn rendering_is_deterministic_and_scales() {
    assert_eq!(render('g', 24, 80), render('g', 24, 80));
    let small: u32 = render('O', 16, 80).values().map(|&a| u32::from(a)).sum();
    let big: u32 = render('O', 64, 80).values().map(|&a| u32::from(a)).sum();
    // Ink grows with the square of the size (4x size, about 16x ink).
    let ratio = big as f64 / small as f64;
    assert!((12.0..20.0).contains(&ratio), "ink ratio {ratio}");
}

#[test]
fn heavier_weight_means_more_ink() {
    let ink = |w| {
        render('H', 40, w)
            .values()
            .map(|&a| u32::from(a))
            .sum::<u32>()
    };
    assert!(ink(112) > ink(78) && ink(78) > ink(50));
}

#[test]
fn measure_matches_advances() {
    let s = Style {
        size: 20,
        weight: 80,
        tracking: 0,
    };
    // 'H' is 690 units: 690 * 20 / 1000 = 13.8 px.
    assert_eq!(measure("H", &s), 13 * FP + FP * 8 / 10);
    let t = Style { tracking: 50, ..s };
    // Tracking adds 1 px (50/1000 of 20 px) between glyphs, not after the last one.
    assert_eq!(measure("HH", &t), measure("HH", &s) + FP);
    assert_eq!(measure("", &s), 0);
}

#[test]
fn glyph_file_parses_and_rejects_errors() {
    let src = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../design/font/zelqa-sans.glyphs"
    ))
    .unwrap();
    let font = glyphs_parser::parse(&src).unwrap();
    assert_eq!(font.glyphs.len(), GLYPHS.len());
    for (bad, needle) in [
        (
            "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph U+FFFD 500\nL 1 2",
            "`L` before `M`",
        ),
        (
            "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph U+FFFD 500\nglyph U+FFFD 500",
            "defined twice",
        ),
        (
            "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph a 500\nM 0 0\nL 1 1",
            "U+FFFD is missing",
        ),
        ("glyph U+FFFD 500\nM 0 0\nL 1 1", "metric units is missing"),
        (
            "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph U+FFFD 500\nA 0 0 0 5 0 90",
            "bad arc",
        ),
        (
            "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph ab 500",
            "one character",
        ),
        (
            "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph U+FFFD 500\nM 0 x",
            "not a number",
        ),
        (
            "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph U+FFFD 500\nQ 1 2",
            "unknown command",
        ),
    ] {
        let e = glyphs_parser::parse(bad).unwrap_err();
        assert!(e.contains(needle), "{bad:?}: {e}");
    }
}

#[test]
fn sharp_corners_are_square_and_curves_round() {
    let src = "metrics units=1000 cap=700 x=510 ascender=740 descender=-200\nglyph U+FFFD 500\nM 0 0\nL 0 700\nL 400 700\nglyph o 500\nO 250 250 200 200\n";
    let f = glyphs_parser::parse(src).unwrap();
    let corner = &f.glyphs.iter().find(|g| g.ch == '\u{FFFD}').unwrap().segs;
    // Open ends are butt (1), the 90-degree corner square (2) on both sides.
    assert_eq!(corner[0].flags, 1 | (2 << 2));
    assert_eq!(corner[1].flags, 2 | (1 << 2));
    let o = &f.glyphs.iter().find(|g| g.ch == 'o').unwrap().segs;
    assert!(
        o.iter().all(|s| s.flags == 0),
        "a smooth closed curve has only round joins"
    );
}

/// Mutation fuzz: random byte edits of the real glyph file must give `Ok` or a readable `Err`
/// from the parser (and the generator on success), never a panic.
#[test]
fn fuzz_glyph_parser_never_panics() {
    let base = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../design/font/zelqa-sans.glyphs"
    ))
    .unwrap();
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    const PIECES: &[&[u8]] = &[
        b" ",
        b"\n",
        b"-",
        b"9999999999",
        b"(",
        b")",
        b",",
        b"U+",
        b":",
    ];
    let (mut ok, mut err) = (0, 0);
    for _ in 0..5_000 {
        let mut d = base.clone();
        for _ in 0..1 + next() % 4 {
            let at = (next() % (d.len() as u64 + 1)) as usize;
            match next() % 4 {
                0 if at < d.len() => d[at] = next() as u8,
                1 if at < d.len() => {
                    d.remove(at);
                }
                2 => {
                    let p = PIECES[(next() % PIECES.len() as u64) as usize];
                    d.splice(at..at, p.iter().copied());
                }
                _ => d.truncate(at),
            }
        }
        let src = std::string::String::from_utf8_lossy(&d);
        match glyphs_parser::parse(&src) {
            Ok(f) => {
                let _ = glyphs_parser::generate(&f);
                ok += 1;
            }
            Err(e) => {
                assert!(!e.is_empty(), "empty error message");
                err += 1;
            }
        }
    }
    assert!(ok > 0 && err > 0, "ok {ok}, err {err}");
}

/// A stub face that only has 'A', used to prove the fallback chain.
struct OnlyA;

impl Typeface for OnlyA {
    fn has_glyph(&self, c: char) -> bool {
        c == 'A'
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        if c == 'A' {
            (style.size as i32) * FP
        } else {
            0
        }
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        _style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        if c == 'A' {
            plot(x / FP, baseline / FP, 255);
        }
    }
}

#[test]
fn font_stack_uses_primary_then_falls_back() {
    let fallbacks: &[&dyn Typeface] = &[&ZELQA_SANS];
    let stack = FontStack::new(&OnlyA, fallbacks);
    assert!(stack.has_glyph('A'));
    assert!(stack.has_glyph('B'));
    assert!(stack.has_glyph('æ'));
    assert!(!stack.has_glyph('\u{1F600}'));
    assert!(core::ptr::addr_eq(
        stack.face_for('A') as *const dyn Typeface,
        &OnlyA as *const dyn Typeface
    ));
    assert!(core::ptr::addr_eq(
        stack.face_for('B') as *const dyn Typeface,
        &ZELQA_SANS as *const dyn Typeface
    ));

    let style = Style {
        size: 16,
        weight: 80,
        tracking: 0,
    };
    // 'A' comes from OnlyA (advance = size * FP); 'B' from ZELQA Sans.
    let mixed = stack.measure("AB", &style);
    let just_b = ZELQA_SANS.measure("B", &style);
    assert_eq!(mixed, 16 * FP + just_b);

    // With no fallbacks, missing characters go to the primary (which may draw
    // nothing). The system stack is Fjord Sans with ZELQA Sans as fallback, so
    // characters Fjord does not have (such as '#') still measure and draw.
    let primary_only = FontStack::new(&OnlyA, &[]);
    assert!(!primary_only.has_glyph('B'));
    assert_eq!(primary_only.measure("A", &style), 16 * FP);
    let fonts = system_fonts();
    assert!(fonts.has_glyph('T'));
    assert!(fonts.has_glyph('#'));
    assert!(core::ptr::addr_eq(
        fonts.face_for('T') as *const dyn Typeface,
        &FJORD_SANS as *const dyn Typeface
    ));
    assert!(core::ptr::addr_eq(
        fonts.face_for('#') as *const dyn Typeface,
        &ZELQA_SANS as *const dyn Typeface
    ));
    assert_ne!(
        system_fonts().measure("ZELQA", &style),
        ZELQA_SANS.measure("ZELQA", &style)
    );
}

fn style(size: u32, weight: u32) -> Style {
    Style {
        size,
        weight,
        tracking: 0,
    }
}

fn ink_of(face: &dyn Typeface, c: char, size: u32, weight: u32) -> u32 {
    let mut ink = 0u32;
    face.draw_glyph(
        c,
        0,
        (size as i32) * FP,
        &style(size, weight),
        &mut |_, _, a| {
            ink += u32::from(a);
        },
    );
    ink
}

#[test]
fn fjord_is_the_primary_and_zelqa_sans_covers_missing_glyphs() {
    let fonts = system_fonts();
    assert!(fonts.has_glyph('æ'));
    assert!(fonts.has_glyph('Å'));
    assert!(fonts.has_glyph('«'));
    assert!(!FJORD_SANS.has_glyph('#'));
    assert!(!FJORD_SANS.has_glyph('&'));
    assert!(!FJORD_SANS.has_glyph('@'));
    assert!(ZELQA_SANS.has_glyph('#'));

    // A string mixing a Fjord letter and a fallback glyph is drawn from both
    // faces, and the plot callback receives coverage for each.
    let mut saw_letter = false;
    fonts.draw_text(
        "T#",
        0,
        32 * FP,
        &style(32, WEIGHT_REGULAR),
        &mut |_, _, a| {
            if a > 0 {
                saw_letter = true;
            }
        },
    );
    // Isolate the hash so we know the fallback rasteriser ran.
    let mut hash_ink = 0u32;
    fonts.draw_glyph(
        '#',
        0,
        32 * FP,
        &style(32, WEIGHT_REGULAR),
        &mut |_, _, a| {
            hash_ink += u32::from(a);
        },
    );
    assert!(saw_letter, "Fjord 'T' produced no coverage");
    assert!(hash_ink > 0, "fallback '#' produced no coverage");
}

#[test]
fn fjord_honours_gpos_kerning() {
    let s = style(40, WEIGHT_REGULAR);
    let ot = FJORD_SANS.measure("oT", &s);
    let o = FJORD_SANS.measure("o", &s);
    let t = FJORD_SANS.measure("T", &s);
    // o+T is −70 font units: 70 * 40 / 1000 = 2.8 px.
    let expected = o + t + (-70 * 40 * FP / 1000);
    assert_eq!(ot, expected);
    assert!(ot < o + t, "kerning should tighten oT");
}

#[test]
fn fjord_weights_are_distinct_and_ordered_by_ink() {
    let thin = ink_of(&FJORD_SANS, 'H', 44, WEIGHT_THIN);
    let regular = ink_of(&FJORD_SANS, 'H', 44, WEIGHT_REGULAR);
    let bold = ink_of(&FJORD_SANS, 'H', 44, WEIGHT_BOLD);
    assert!(
        bold > regular && regular > thin,
        "ink thin={thin} regular={regular} bold={bold}"
    );
}

#[test]
fn style_scaled_multiplies_size_and_measure() {
    let base = style(24, WEIGHT_REGULAR);
    let doubled = base.scaled(2);
    assert_eq!(doubled.size, 48);
    assert_eq!(doubled.weight, base.weight);
    assert_eq!(doubled.tracking, base.tracking);
    let w0 = FJORD_SANS.measure("ZELQA", &base);
    let w1 = FJORD_SANS.measure("ZELQA", &doubled);
    assert!(w1 >= w0 * 2 && w1 <= w0 * 2 + 5 * FP, "{w0} -> {w1}");
    let ink0 = ink_of(&FJORD_SANS, 'H', 44, WEIGHT_REGULAR);
    let ink1_style = style(88, WEIGHT_REGULAR);
    let mut ink1 = 0u32;
    FJORD_SANS.draw_glyph('H', 0, 88 * FP, &ink1_style, &mut |_, _, a| {
        ink1 += u32::from(a);
    });
    assert!(ink1 > ink0 * 2, "ink {ink0} -> {ink1}");
}

/// Every family has the Norwegian letters, the signs code needs and real shapes for them.
#[test]
fn every_family_can_write_norwegian_and_code() {
    use crate::{Family, TextFace, Typeface, WEIGHT_BOLD, WEIGHT_REGULAR};
    for family in [Family::Sans, Family::Serif, Family::Mono] {
        for italic in [false, true] {
            let fonts = TextFace::new(family, italic).stack();
            for weight in [WEIGHT_REGULAR, WEIGHT_BOLD] {
                let style = Style {
                    size: 20,
                    weight,
                    tracking: 0,
                };
                for c in "Blåbærsyltetøy ÆØÅ {}[]()<>#@&$%=+-*/\\|~^`\"'".chars() {
                    let mut ink = 0u32;
                    fonts.draw_glyph(c, 0, 0, &style, &mut |_, _, a| ink += u32::from(a));
                    assert!(c == ' ' || ink > 0, "{family:?} {italic} {weight} {c:?}");
                    assert!(fonts.advance(c, &style) > 0, "{family:?} {c:?}");
                }
            }
        }
    }
    // In the mono family every letter takes the same room, bold and italic too.
    let mono = |c, weight, italic| {
        let style = Style {
            size: 20,
            weight,
            tracking: 0,
        };
        TextFace::new(Family::Mono, italic)
            .stack()
            .advance(c, &style)
    };
    let one = mono('i', WEIGHT_REGULAR, false);
    for c in "WMil.æå─".chars().filter(|&c| c != '─') {
        for weight in [WEIGHT_REGULAR, WEIGHT_BOLD] {
            assert_eq!(mono(c, weight, true), one, "{c}");
        }
    }
    // The three do not look alike.
    let drawn = |family, italic| {
        let mut px = alloc::vec::Vec::new();
        let style = Style {
            size: 40,
            weight: WEIGHT_REGULAR,
            tracking: 0,
        };
        TextFace::new(family, italic)
            .stack()
            .draw_glyph('a', 0, 0, &style, &mut |x, y, a| px.push((x, y, a)));
        px
    };
    let all = [
        drawn(Family::Sans, false),
        drawn(Family::Serif, false),
        drawn(Family::Mono, false),
        drawn(Family::Sans, true),
        drawn(Family::Serif, true),
        drawn(Family::Mono, true),
    ];
    for (i, a) in all.iter().enumerate() {
        assert!(all[i + 1..].iter().all(|b| a != b), "{i}");
    }
}

#[test]
fn quotes_and_currency_of_web_text_are_drawn_in_every_family() {
    use crate::fjord::{Family, TextFace};
    let want = "\u{2018}\u{2019}\u{201a}\u{201c}\u{201d}\u{201e}\u{2022}\u{2020}\u{2030}\u{20ac}\u{00a3}\u{00a5}\u{00a9}\u{00ae}\u{00b1}\u{00bd}";
    for family in [Family::Sans, Family::Serif, Family::Mono, Family::Ui] {
        for italic in [false, true] {
            let stack = TextFace::new(family, italic).stack();
            for c in want.chars() {
                assert!(stack.has_glyph(c), "{family:?} {italic} has no {c}");
            }
        }
    }
}

#[test]
fn symbols_web_pages_use_are_drawn_and_not_as_the_box() {
    let fonts = system_fonts();
    let style = Style {
        size: 20,
        tracking: 0,
        weight: WEIGHT_REGULAR,
    };
    for c in "✓✔✗✕✖★☆♥♡▲△▼▶◀►◄▴▾▸◂‣●○◦■□▪▫☐☑↗↘↙↖↔⇒⇔☰⋮⋯⚠ℹ✉".chars()
    {
        assert!(fonts.has_glyph(c), "no {c}");
        let mut ink = 0u32;
        let mut s = std::string::String::new();
        s.push(c);
        Typeface::draw_text(&fonts, &s, 0, 30, &style, &mut |_, _, a| {
            ink += u32::from(a)
        });
        assert!(ink > 0, "{c} draws nothing");
    }
}

/// The pixels a sign inks at `size`: left, right, top, bottom, and how much of that
/// box is covered, in percent.
fn inked(c: char, size: u32, weight: u32) -> (i32, i32, i32, i32, u64) {
    let style = Style {
        size,
        tracking: 0,
        weight,
    };
    let mut pixels = std::collections::BTreeMap::new();
    let mut s = std::string::String::new();
    s.push(c);
    Typeface::draw_text(
        &system_fonts(),
        &s,
        0,
        2 * size as i32 * FP,
        &style,
        &mut |x, y, a| {
            let pixel = pixels.entry((x, y)).or_insert(0u8);
            *pixel = (*pixel).max(a);
        },
    );
    pixels.retain(|_, a| *a > 40);
    let (x0, x1) = (
        pixels.keys().map(|p| p.0).min().expect("ink"),
        pixels.keys().map(|p| p.0).max().expect("ink"),
    );
    let (y0, y1) = (
        pixels.keys().map(|p| p.1).min().expect("ink"),
        pixels.keys().map(|p| p.1).max().expect("ink"),
    );
    let area = u64::from((x1 - x0 + 1) as u32) * u64::from((y1 - y0 + 1) as u32);
    let all: u64 = pixels.values().map(|&a| u64::from(a)).sum();
    (x0, x1, y0, y1, all * 100 / (area * 255))
}

#[test]
fn filled_signs_are_filled_through_and_shaped_as_they_should_be() {
    // How much of its box each shape covers: a square all, a disc pi/4, a triangle half.
    for (c, least, most) in [
        ('\u{25a0}', 93, 100),
        ('\u{25cf}', 74, 82),
        ('\u{25b2}', 46, 56),
        ('\u{25b6}', 46, 56),
        ('\u{2605}', 30, 45),
        ('\u{2665}', 55, 75),
    ] {
        let (x0, x1, y0, y1, covered) = inked(c, 100, WEIGHT_REGULAR);
        assert!(covered >= least && covered <= most, "{c} covers {covered}");
        assert!(
            x1 - x0 > 40 && y1 - y0 > 40,
            "{c} is {} by {}",
            x1 - x0,
            y1 - y0
        );
    }
    // No stripes in small letters: every pixel well inside a square is fully inked.
    let style = Style {
        size: 14,
        tracking: 0,
        weight: WEIGHT_REGULAR,
    };
    let mut full = std::vec::Vec::new();
    Typeface::draw_text(
        &system_fonts(),
        "\u{25a0}",
        0,
        28 * FP,
        &style,
        &mut |x, y, a| {
            if a == 255 {
                full.push((x, y));
            }
        },
    );
    assert!(full.len() >= 36, "{}", full.len());
}

#[test]
fn signs_stand_on_the_line_with_even_room_beside_them() {
    let style = Style {
        size: 100,
        tracking: 0,
        weight: WEIGHT_REGULAR,
    };
    for c in "✓✔✗✕✖★☆♥♡▲△▼▶◀►◄▴▾▸◂‣●○◦■□▪▫☐☑↗↘↙↖→←↑↓↔⇒⇔☰⋮⋯⚠ℹ✉".chars()
    {
        let (x0, x1, y0, y1, _) = inked(c, 100, WEIGHT_REGULAR);
        let mut s = std::string::String::new();
        s.push(c);
        let advance = Typeface::measure(&system_fonts(), &s, &style) / FP;
        let (left, right) = (x0, advance - 1 - x1);
        assert!(
            left >= 2 && (left - right).abs() <= 4,
            "{c}: {left} {right}"
        );
        // The line is at 200.
        assert!(y0 >= 200 - 76 && y1 <= 200 + 6, "{c}: {y0} {y1}");
    }
}

#[test]
fn what_no_face_has_is_drawn_as_the_box() {
    let (x0, x1, y0, y1, covered) = inked('\u{e000}', 100, WEIGHT_REGULAR);
    assert!(x1 - x0 > 30 && y1 - y0 > 55 && covered < 60);
}

/// How `c` is inked at 100: coverage by pixel, from the left of its pen and down.
fn shape(c: char) -> std::collections::BTreeMap<(i32, i32), u8> {
    let style = Style {
        size: 100,
        tracking: 0,
        weight: WEIGHT_REGULAR,
    };
    let mut pixels = std::collections::BTreeMap::new();
    let mut s = std::string::String::new();
    s.push(c);
    Typeface::draw_text(&system_fonts(), &s, 0, 200 * FP, &style, &mut |x, y, a| {
        let pixel = pixels.entry((x, y)).or_insert(0u8);
        *pixel = (*pixel).max(a);
    });
    pixels.retain(|_, a| *a > 40);
    pixels
}

/// Where the weight of the ink is, in percent of its box, across and down.
fn weight_at(c: char) -> (i64, i64) {
    let pixels = shape(c);
    let span = |of: fn(&(i32, i32)) -> i32| {
        let low = pixels.keys().map(of).min().expect("ink");
        let high = pixels.keys().map(of).max().expect("ink");
        let all: i64 = pixels.values().map(|&a| i64::from(a)).sum();
        let sum: i64 = pixels
            .iter()
            .map(|(p, &a)| i64::from(of(p) - low) * i64::from(a))
            .sum();
        sum * 100 / all / i64::from(high - low)
    };
    (span(|p| p.0), span(|p| p.1))
}

#[test]
fn pointed_signs_point_the_way_they_say() {
    // The weight of a triangle lies on the far side from its point.
    for c in ['▲', '△', '▴'] {
        assert!(weight_at(c).1 > 58, "{c} {:?}", weight_at(c));
    }
    for c in ['▼', '▽', '▾'] {
        assert!(weight_at(c).1 < 42, "{c} {:?}", weight_at(c));
    }
    for c in ['▶', '▷', '▸', '►', '‣'] {
        assert!(weight_at(c).0 < 42, "{c} {:?}", weight_at(c));
    }
    for c in ['◀', '◁', '◂', '◄'] {
        assert!(weight_at(c).0 > 58, "{c} {:?}", weight_at(c));
    }
    // An arrow's head is where most of its ink is.
    assert!(weight_at('→').0 > 54 && weight_at('←').0 < 46);
    assert!(weight_at('↓').1 > 54 && weight_at('↑').1 < 46);
    assert!(weight_at('⇒').0 > 50 && weight_at('⇐').0 < 50);
}

#[test]
fn a_hollow_sign_is_the_filled_one_with_its_middle_out() {
    let box_of = |c| {
        let (x0, x1, y0, y1, covered) = inked(c, 100, WEIGHT_REGULAR);
        ((x0, x1, y0, y1), covered)
    };
    for (full, hollow) in [
        ('■', '□'),
        ('▪', '▫'),
        ('●', '○'),
        ('★', '☆'),
        ('♥', '♡'),
        ('◆', '◇'),
        ('▲', '△'),
        ('▼', '▽'),
        ('▶', '▷'),
        ('◀', '◁'),
    ] {
        let ((a, much), (b, little)) = (box_of(full), box_of(hollow));
        let near = |p: i32, q: i32| (p - q).abs() <= 1;
        assert!(
            near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2) && near(a.3, b.3),
            "{full} {a:?} {hollow} {b:?}"
        );
        assert!(little + 5 < much, "{hollow} {little} {much}");
        let style = Style {
            size: 100,
            tracking: 0,
            weight: WEIGHT_REGULAR,
        };
        let width = |c: char| {
            let mut s = std::string::String::new();
            s.push(c);
            Typeface::measure(&system_fonts(), &s, &style)
        };
        assert_eq!(width(full), width(hollow), "{full} {hollow}");
    }
    // Up and down stand at one height, so a sign that turns over does not jump.
    assert!((box_of('▲').0.2 - box_of('▼').0.2).abs() <= 1);
    assert!((box_of('▴').0.3 - box_of('▾').0.3).abs() <= 1);
}

#[test]
fn ticks_and_crosses_are_in_their_boxes() {
    let count = |c| shape(c).len();
    assert!(count('☑') > count('☐') + 200 && count('☒') > count('☑'));
    // A cross is inked in the middle and toward all four corners.
    for c in ['✕', '✗', '✖', '✘'] {
        let pixels = shape(c);
        let (x0, x1, y0, y1, _) = inked(c, 100, WEIGHT_REGULAR);
        let (w, h) = (x1 - x0, y1 - y0);
        for (fx, fy) in [(50, 50), (20, 20), (80, 20), (20, 80), (80, 80)] {
            let (x, y) = (x0 + w * fx / 100, y0 + h * fy / 100);
            assert!(pixels.contains_key(&(x, y)), "{c} at {fx} {fy}");
        }
        assert!(!pixels.contains_key(&(x0 + w / 2, y0 + h / 10)), "{c}");
    }
}

const SIGNS: &str = "✓✔✗✕✖✘★☆⭐♥♡❤◆◇▲△▼▽▶▷◀◁►◄➤▴▾▸◂‣●○◦■□▪▫☐☑✅☒❌↗↘↙↖→←↑↓↔⇐⇒⇔↕➜➔➡❯❮↩↵☰⋮⋯⚠ℹ✉─│┌┐└┘╭╮╰╯├┤┬┴┼═║╔╗╚╝█▀▄━┃┄╌▌▐░▒▓⠋⠙⠹⣿┏┓┗┛┣┫┳┻╋╠╣╦╩╬▁▂▃▅▆▇▏▎▍▋▊▉⬅⬆⬇⚫⚪◉♦♠♣▹◃⇕";

#[test]
fn signs_look_alike_in_every_family_of_letters() {
    use crate::fjord::{Family, TextFace};
    let style = Style {
        size: 100,
        tracking: 0,
        weight: WEIGHT_REGULAR,
    };
    let drawn = |family, c: char| {
        let mut ink = std::vec::Vec::new();
        let mut s = std::string::String::new();
        s.push(c);
        let stack = TextFace::new(family, false).stack();
        Typeface::draw_text(&stack, &s, 0, 200 * FP, &style, &mut |x, y, a| {
            ink.push((x, y, a));
        });
        (Typeface::measure(&stack, &s, &style), ink)
    };
    // Also where the face has letters of its own for them: they are not the ones used,
    // or a filled circle would not match the empty one, nor one arrow the next.
    // Named here, not asked of the code under test.
    for c in "✓✔✗✕✖✘★☆♥♡◆◇▲△▼▽▶▷◀◁●○◦■□▪▫☐☑☒←↑→↓↔↕↖↗↘↙⇐⇒⇔⚠ℹ✉".chars()
    {
        let sans = drawn(Family::Sans, c);
        assert!(!sans.1.is_empty(), "{c}");
        for family in [Family::Ui, Family::Serif] {
            assert_eq!(drawn(family, c), sans, "{c} in {family:?}");
        }
    }
    // A terminal keeps its own, which are a cell wide.
    let cell = drawn(Family::Mono, 'a').0;
    // Every other sign is held to one cell too, inside it.
    for c in SIGNS.chars().chain("━┃┄╌▌▐░▒▓⠋⣿↕".chars()) {
        let (width, ink) = drawn(Family::Mono, c);
        assert_eq!(width, cell, "{c}");
        assert!(!ink.is_empty(), "{c}");
        let right = cell / FP;
        assert!(ink.iter().all(|p| p.0 >= -1 && p.0 <= right + 1), "{c}");
    }
}

#[test]
fn lines_of_a_table_meet_from_cell_to_cell_and_row_to_row() {
    use crate::fjord::{Family, TextFace};
    let stack = TextFace::new(Family::Mono, false).stack();
    // The terminal's and editor's letters on their lines, and a page's code.
    for (size, line) in [(14, 21), (28, 42), (14, 18)] {
        let style = Style {
            size,
            tracking: 0,
            weight: WEIGHT_REGULAR,
        };
        let mut inked = std::collections::BTreeSet::new();
        let mut put = |x, y, a: u8| {
            if a > 60 {
                inked.insert((x, y));
            }
        };
        let base = 2 * line;
        Typeface::draw_text(&stack, "──", 0, base * FP, &style, &mut put);
        for row in 0..3 {
            Typeface::draw_text(&stack, "│", 0, (base + row * line) * FP, &style, &mut put);
        }
        let wide = Typeface::measure(&stack, "──", &style) / FP;
        let along = (0..wide).all(|x| inked.iter().any(|p| p.0 == x));
        assert!(along, "a gap along at {size}");
        let middle = 3 * size as i32 / 10;
        let bar = (middle - 2..=middle + 2)
            .find(|&x| inked.contains(&(x, base + line)))
            .expect("a bar");
        for y in base..base + 2 * line {
            assert!(
                inked.contains(&(bar, y)),
                "a gap down at {size}/{line}: {y}"
            );
        }
    }
}

#[test]
fn bold_closes_the_hollow_signs_a_little() {
    let much = |c, weight| inked(c, 40, weight).4;
    for c in ['□', '○', '☆', '◇'] {
        assert!(much(c, WEIGHT_BOLD) > much(c, WEIGHT_REGULAR) + 3, "{c}");
    }
}

/// Each sign as it was looked over and passed, so that no change to one goes unseen:
/// look at the new drawing before writing its number here.
#[test]
fn each_sign_is_drawn_as_it_was_passed() {
    use crate::fjord::{Family, TextFace};
    // Large, bold, and in a terminal's letters.
    let looks = [
        (system_fonts(), 100, WEIGHT_REGULAR),
        (system_fonts(), 40, WEIGHT_BOLD),
        (
            TextFace::new(Family::Mono, false).stack(),
            14,
            WEIGHT_REGULAR,
        ),
        (TextFace::new(Family::Mono, false).stack(), 28, WEIGHT_BOLD),
    ];
    let found: std::vec::Vec<(char, u32)> = SIGNS
        .chars()
        .map(|c| {
            let mut s = std::string::String::new();
            s.push(c);
            let mut hash = 0x811c_9dc5u32;
            let mut add = |n: i32| hash = (hash ^ n as u32).wrapping_mul(0x0100_0193);
            for (fonts, size, weight) in &looks {
                let style = Style {
                    size: *size,
                    tracking: 0,
                    weight: *weight,
                };
                let at = 2 * *size as i32 * FP;
                Typeface::draw_text(fonts, &s, 0, at, &style, &mut |x, y, a| {
                    [x, y, i32::from(a)].into_iter().for_each(&mut add);
                });
                add(Typeface::measure(fonts, &s, &style));
            }
            (c, hash)
        })
        .collect();
    let changed: std::vec::Vec<_> = found.iter().filter(|f| !PASSED.contains(f)).collect();
    assert!(changed.is_empty(), "{changed:x?}");
    assert_eq!(found.len(), PASSED.len());
}

const PASSED: &[(char, u32)] = &[
    ('✓', 0xe4566030),
    ('✔', 0x94d9ddea),
    ('✗', 0x517ebe77),
    ('✕', 0x517ebe77),
    ('✖', 0x7d661018),
    ('✘', 0xe76d6594),
    ('★', 0xf202c643),
    ('☆', 0x8437c6dd),
    ('⭐', 0x4b813957),
    ('♥', 0x1e367926),
    ('♡', 0xbc3af71e),
    ('❤', 0xd977c9cc),
    ('◆', 0x6492a36c),
    ('◇', 0x81ea0bff),
    ('▲', 0x46f9b016),
    ('△', 0x7a93401),
    ('▼', 0xa33aa548),
    ('▽', 0x797104ba),
    ('▶', 0xdcdcb85e),
    ('▷', 0xc6af862f),
    ('◀', 0x67f740e5),
    ('◁', 0xe6c6c419),
    ('►', 0xdcdcb85e),
    ('◄', 0x67f740e5),
    ('➤', 0xdcdcb85e),
    ('▴', 0x6f24d3ef),
    ('▾', 0x884d177d),
    ('▸', 0x7c38d395),
    ('◂', 0x96b4ad57),
    ('‣', 0x999c893e),
    ('●', 0xac4b4485),
    ('○', 0x9c2dbc68),
    ('◦', 0xfe5e0664),
    ('■', 0xcc8567ea),
    ('□', 0x9f06b57e),
    ('▪', 0xa56d60cb),
    ('▫', 0x3790cd26),
    ('☐', 0x2aa03ee9),
    ('☑', 0x629bba9),
    ('✅', 0x293854f5),
    ('☒', 0x440b72b),
    ('❌', 0x7d661018),
    ('↗', 0xa0c6bb11),
    ('↘', 0x19605945),
    ('↙', 0x59dd8e39),
    ('↖', 0x4dfd3562),
    ('→', 0xe83ff982),
    ('←', 0x6608bd1e),
    ('↑', 0x4dedfe34),
    ('↓', 0xff07499c),
    ('↔', 0x861a0260),
    ('⇐', 0x87063d63),
    ('⇒', 0xa81e18b5),
    ('⇔', 0xc55458b7),
    ('↕', 0x2dbc1333),
    ('➜', 0xe537f007),
    ('➔', 0xe537f007),
    ('➡', 0xe537f007),
    ('❯', 0x9091eb27),
    ('❮', 0x8465966b),
    ('↩', 0xa786e620),
    ('↵', 0xd2f7d2a5),
    ('☰', 0x68cc26f7),
    ('⋮', 0x519312b4),
    ('⋯', 0x23e62589),
    ('⚠', 0x6529fa0a),
    ('ℹ', 0xe6d67f7c),
    ('✉', 0x21216104),
    ('─', 0x1fd79427),
    ('│', 0x519b9354),
    ('┌', 0xbecd5958),
    ('┐', 0xc0baaeed),
    ('└', 0xe96a8285),
    ('┘', 0xf8348b4b),
    ('╭', 0xbecd5958),
    ('╮', 0xc0baaeed),
    ('╰', 0xe96a8285),
    ('╯', 0xf8348b4b),
    ('├', 0x4f798d7d),
    ('┤', 0xbb59a1d9),
    ('┬', 0x7e9ef9fc),
    ('┴', 0x8731d8c1),
    ('┼', 0xb43db264),
    ('═', 0xd02db816),
    ('║', 0x1d504843),
    ('╔', 0x26e489cc),
    ('╗', 0x86b4475d),
    ('╚', 0x113c45b7),
    ('╝', 0x5d5e4c87),
    ('█', 0xea8a13c6),
    ('▀', 0x49f96df3),
    ('▄', 0x72e0524f),
    ('━', 0x7d24e20b),
    ('┃', 0x15238dfe),
    ('┄', 0x1e4ca6ad),
    ('╌', 0xac14d346),
    ('▌', 0x4046af1f),
    ('▐', 0xf7fcd75d),
    ('░', 0xf2b649a9),
    ('▒', 0x1cb05877),
    ('▓', 0xc2770811),
    ('⠋', 0x7302f4d),
    ('⠙', 0xd39d76cc),
    ('⠹', 0x8df36bfc),
    ('⣿', 0xd1f1be9f),
    ('┏', 0xea4320b9),
    ('┓', 0xfcc261c6),
    ('┗', 0xac7c4d8e),
    ('┛', 0x748caeba),
    ('┣', 0xc517e1f5),
    ('┫', 0xf029b6d5),
    ('┳', 0x94a4ff32),
    ('┻', 0x50d1ff03),
    ('╋', 0xb3cb710a),
    ('╠', 0x596f081e),
    ('╣', 0x6ff89abb),
    ('╦', 0xb21f7607),
    ('╩', 0x8ad2c5d1),
    ('╬', 0x692314e2),
    ('▁', 0xa834d964),
    ('▂', 0xb6320b50),
    ('▃', 0xdb7a3dbf),
    ('▅', 0xbb27bc0f),
    ('▆', 0x63320354),
    ('▇', 0xb7e90e1d),
    ('▏', 0x5c560adb),
    ('▎', 0xc1098847),
    ('▍', 0xc5ffdf96),
    ('▋', 0xf444f515),
    ('▊', 0x79c7c57b),
    ('▉', 0xdd63f3e),
    ('⬅', 0x67747fa2),
    ('⬆', 0xe3d84598),
    ('⬇', 0x793e9b59),
    ('⚫', 0x2c76f45f),
    ('⚪', 0x9c2dbc68),
    ('◉', 0x1c191c5e),
    ('♦', 0x751dffcb),
    ('♠', 0xfebe6d7a),
    ('♣', 0xd41bf8a1),
    ('▹', 0x3521b02),
    ('◃', 0xfc8fffd3),
    ('⇕', 0x4162cee0),
];
