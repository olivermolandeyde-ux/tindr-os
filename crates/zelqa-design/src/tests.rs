// SPDX-License-Identifier: Apache-2.0
//! Tests for the token parser, the schema checks and the generated constants.

use super::tokens_parser::*;
use super::{Appearance, DARK, LIGHT};
use std::string::{String, ToString};

fn real() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../design/tokens.toml"
    ))
    .unwrap()
}

#[test]
fn committed_tokens_are_valid_and_generated() {
    let doc = parse(&real()).unwrap();
    let code = generate(&doc).unwrap();
    assert!(code.contains("pub const DARK: Palette"));
    assert!(code.contains("pub const LIGHT: Palette"));
    // The compiled constants are the file's values.
    let bg = hex_color(match &doc["color.dark.background"] {
        Value::Str(s) => s,
        _ => panic!(),
    })
    .unwrap();
    assert_eq!(
        [DARK.background.r, DARK.background.g, DARK.background.b],
        bg
    );
    assert_ne!(DARK, LIGHT);
    assert_eq!(Appearance::Dark.palette(), &DARK);
    assert!(super::SPACE.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn contrast_matches_wcag_reference_values() {
    // Black on white is 21:1, identical colours 1:1, #777 on white is about 4.48:1.
    assert!((contrast([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 1e-9);
    assert!((contrast([9, 9, 9], [9, 9, 9]) - 1.0).abs() < 1e-9);
    let grey = contrast([0x77, 0x77, 0x77], [255, 255, 255]);
    assert!((grey - 4.48).abs() < 0.01, "{grey}");
}

#[test]
fn low_contrast_is_refused() {
    let src = real().replacen(
        "text_muted        = \"#9BA6B1\"",
        "text_muted        = \"#2A3A42\"",
        1,
    );
    assert_ne!(src, real(), "test edit did not apply");
    let e = generate(&parse(&src).unwrap()).unwrap_err();
    assert!(e.contains("text_muted on background"), "{e}");
}

#[test]
fn schema_errors_are_clear() {
    let typo = real().replacen("[radius]\nsmall", "[radius]\nsmal", 1);
    assert_ne!(typo, real());
    assert!(
        generate(&parse(&typo).unwrap())
            .unwrap_err()
            .contains("unknown token radius.smal")
    );
    let missing = real().replacen("hero    = 64\n", "", 1);
    assert_ne!(missing, real());
    assert!(
        generate(&parse(&missing).unwrap())
            .unwrap_err()
            .contains("type.hero is missing")
    );
    let bad = real().replacen("\"#0B1216\"", "\"#0B121\"", 1);
    assert!(
        generate(&parse(&bad).unwrap())
            .unwrap_err()
            .contains("not a #RRGGBB")
    );
    let order = real().replacen("[0, 2, 4,", "[0, 4, 2,", 1);
    assert!(
        generate(&parse(&order).unwrap())
            .unwrap_err()
            .contains("strictly increasing")
    );
}

#[test]
fn parser_rejects_malformed_lines() {
    for (src, needle) in [
        ("key = 1", "outside any [section]"),
        ("[a\nk = 1", "must end with ]"),
        ("[a]\nk = \"x", "unterminated"),
        ("[a]\nk = 1\nk = 2", "defined twice"),
        ("[a]\nk = 1.5", "not a value"),
        ("[a]\nk = [1, x]", "not an integer"),
        ("[a]\nk == 1", "not a value"),
        ("[a]\nk-x = 1", "bad key"),
    ] {
        let e = parse(src).unwrap_err();
        assert!(e.contains(needle), "{src:?}: {e}");
    }
    let ok = parse("# c\n[a.b] # c\nk = \"#12 \" # comment\nn = -3\nl = [1, 2]\n").unwrap();
    assert_eq!(ok["a.b.k"], Value::Str("#12 ".to_string()));
    assert_eq!(ok["a.b.n"], Value::Int(-3));
    assert_eq!(ok["a.b.l"], Value::List(std::vec![1, 2]));
}

/// Mutation fuzz: random byte edits of the real token file must give `Ok` or a readable `Err`
/// from both the parser and the generator (with its schema and contrast checks), never a panic.
#[test]
fn fuzz_parse_and_generate_never_panic() {
    let base = real().into_bytes();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    const PIECES: &[&[u8]] = &[
        b"=",
        b"\"",
        b"#",
        b"[",
        b"]",
        b"\n",
        b".",
        b"-",
        b"0x",
        b"999999999999",
    ];
    let (mut ok, mut err) = (0, 0);
    for _ in 0..20_000 {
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
        let src = String::from_utf8_lossy(&d);
        match parse(&src).and_then(|doc| generate(&doc)) {
            Ok(_) => ok += 1,
            Err(e) => {
                assert!(!e.is_empty(), "empty error message");
                err += 1;
            }
        }
    }
    // Both outcomes must actually occur, or the mutations are not exercising the parser.
    assert!(ok > 0 && err > 0, "ok {ok}, err {err}");
}

#[test]
fn high_contrast_asks_more_than_the_ordinary_palettes() {
    // A grey that would do in the ordinary dark palette.
    let src = real().replacen(
        "text_muted        = \"#E2E8EE\"",
        "text_muted        = \"#9BA6B1\"",
        1,
    );
    assert_ne!(src, real(), "test edit did not apply");
    let e = generate(&parse(&src).unwrap()).unwrap_err();
    assert!(
        e.contains("dark_contrast: text_muted on") && e.contains("at least 10"),
        "{e}"
    );
}
