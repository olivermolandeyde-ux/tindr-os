// SPDX-License-Identifier: Apache-2.0
//! Writing that goes from the right to the left, as Hebrew and Arabic do, also in the middle
//! of writing that goes the other way (after UAX #9, for one paragraph and one line at a
//! time), and Arabic letters, which look otherwise by what stands beside them.

use alloc::string::String;
use alloc::vec::Vec;

/// Which way a letter is written, when it says so itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Right,
    Left,
}

/// The way of one letter; `None` for signs that go with what is around them. Digits go to
/// the right by themselves, but do not decide for others.
pub fn way(c: char) -> Option<Way> {
    match c as u32 {
        0x590..=0x5ff | 0x600..=0x65f | 0x66d..=0x6ef | 0x6fa..=0x8ff => match c {
            '\u{60c}' | '\u{600}'..='\u{605}' => None,
            _ => Some(Way::Left),
        },
        0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x1_0800..=0x1_0fff | 0x1_e800..=0x1_efff => {
            Some(Way::Left)
        }
        _ if c.is_alphabetic() => Some(Way::Right),
        _ => None,
    }
}

pub fn goes_left(text: &str) -> bool {
    !text.is_ascii() && text.chars().any(|c| way(c) == Some(Way::Left))
}

/// The way of the first letter that has one.
pub fn first_way(text: &str) -> Option<Way> {
    text.chars().find_map(way)
}

pub fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '\u{660}'..='\u{669}' | '\u{6f0}'..='\u{6f9}')
}

/// A mark that stands over or under the letter before it.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36f | 0x591..=0x5bd | 0x5bf | 0x5c1 | 0x5c2 | 0x5c4 | 0x5c5 | 0x5c7
        | 0x610..=0x61a | 0x64b..=0x65f | 0x670 | 0x6d6..=0x6dc | 0x6df..=0x6e4 | 0x6e7 | 0x6e8
        | 0x6ea..=0x6ed)
}

fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// A word that goes to the left, with its letters in the order they stand from the left:
/// its digits, and letters of other languages in it, still go to the right.
pub fn from_the_left(text: &str) -> String {
    let all: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut end = all.len();
    while end > 0 {
        let last = all[end - 1];
        if is_digit(last) || way(last) == Some(Way::Right) {
            // All of the number or the word, with the signs inside it.
            let mut from = end - 1;
            for at in (0..end - 1).rev() {
                if is_digit(all[at]) || way(all[at]) == Some(Way::Right) {
                    from = at;
                } else if !matches!(all[at], '.' | ',' | ':' | '/' | '-' | '\'' | '’' | '%')
                    && !is_mark(all[at])
                {
                    break;
                }
            }
            out.extend(&all[from..end]);
            end = from;
            continue;
        }
        // The marks of a letter come after it all the same.
        let mut from = end - 1;
        while from > 0 && is_mark(all[from]) {
            from -= 1;
        }
        out.push(mirrored(all[from]));
        out.extend(&all[from + 1..end]);
        end = from;
    }
    out
}

/// The Arabic letters that have forms: the letter, the first of its forms, and whether it
/// has all four (by itself, last, first and between) or only the first two.
const FORMS: [(char, u32, bool); 48] = [
    ('\u{622}', 0xfe81, false),
    ('\u{623}', 0xfe83, false),
    ('\u{624}', 0xfe85, false),
    ('\u{625}', 0xfe87, false),
    ('\u{626}', 0xfe89, true),
    ('\u{627}', 0xfe8d, false),
    ('\u{628}', 0xfe8f, true),
    ('\u{629}', 0xfe93, false),
    ('\u{62a}', 0xfe95, true),
    ('\u{62b}', 0xfe99, true),
    ('\u{62c}', 0xfe9d, true),
    ('\u{62d}', 0xfea1, true),
    ('\u{62e}', 0xfea5, true),
    ('\u{62f}', 0xfea9, false),
    ('\u{630}', 0xfeab, false),
    ('\u{631}', 0xfead, false),
    ('\u{632}', 0xfeaf, false),
    ('\u{633}', 0xfeb1, true),
    ('\u{634}', 0xfeb5, true),
    ('\u{635}', 0xfeb9, true),
    ('\u{636}', 0xfebd, true),
    ('\u{637}', 0xfec1, true),
    ('\u{638}', 0xfec5, true),
    ('\u{639}', 0xfec9, true),
    ('\u{63a}', 0xfecd, true),
    ('\u{641}', 0xfed1, true),
    ('\u{642}', 0xfed5, true),
    ('\u{643}', 0xfed9, true),
    ('\u{644}', 0xfedd, true),
    ('\u{645}', 0xfee1, true),
    ('\u{646}', 0xfee5, true),
    ('\u{647}', 0xfee9, true),
    ('\u{648}', 0xfeed, false),
    ('\u{649}', 0xfeef, false),
    ('\u{64a}', 0xfef1, true),
    ('\u{679}', 0xfb66, true),
    ('\u{67e}', 0xfb56, true),
    ('\u{686}', 0xfb7a, true),
    ('\u{688}', 0xfb88, false),
    ('\u{691}', 0xfb8c, false),
    ('\u{698}', 0xfb8a, false),
    ('\u{6a9}', 0xfb8e, true),
    ('\u{6af}', 0xfb92, true),
    ('\u{6ba}', 0xfb9e, false),
    ('\u{6be}', 0xfbaa, true),
    ('\u{6c1}', 0xfba6, true),
    ('\u{6cc}', 0xfbfc, true),
    ('\u{6d2}', 0xfbae, false),
];

fn forms(c: char) -> Option<(u32, bool)> {
    let at = FORMS.binary_search_by_key(&c, |f| f.0).ok()?;
    Some((FORMS[at].1, FORMS[at].2))
}

/// Whether a letter reaches out to the one after it, and to the one before it.
fn reaches(c: char) -> (bool, bool) {
    match c {
        '\u{640}' | '\u{200d}' => (true, true),
        _ => forms(c).map_or((false, false), |f| (f.1, true)),
    }
}

/// `text` with its Arabic letters in the forms they have there; `None` when it has none.
pub fn joined(text: &str) -> Option<String> {
    if text.is_ascii() || !text.chars().any(|c| matches!(c as u32, 0x600..=0x6ff)) {
        return None;
    }
    let all: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut before = false;
    let mut at = 0;
    while at < all.len() {
        let c = all[at];
        at += 1;
        if is_mark(c) {
            out.push(c);
            continue;
        }
        // It only keeps two letters apart.
        if matches!(c, '\u{200c}' | '\u{200d}') {
            before = c == '\u{200d}';
            continue;
        }
        let Some((first, all_four)) = forms(c) else {
            before = reaches(c).0;
            out.push(c);
            continue;
        };
        let both = match (c, all.get(at)) {
            ('\u{644}', Some('\u{622}')) => 0xfef5,
            ('\u{644}', Some('\u{623}')) => 0xfef7,
            ('\u{644}', Some('\u{625}')) => 0xfef9,
            ('\u{644}', Some('\u{627}')) => 0xfefb,
            _ => 0,
        };
        if both > 0 {
            out.extend(char::from_u32(both + u32::from(before)));
            (at, before) = (at + 1, false);
            continue;
        }
        let next = all[at..].iter().find(|c| !is_mark(**c));
        let after = all_four && next.is_some_and(|n| reaches(*n).1);
        let form = u32::from(before) + 2 * u32::from(after);
        out.extend(char::from_u32(first + form));
        before = after;
    }
    Some(out)
}

/// What stands on a line, by the way each goes, in the order it stands from the left.
/// `left` is the way of the whole paragraph. Also the way each comes to go.
pub fn order(ways: &[Option<Way>], left: bool) -> (Vec<usize>, Vec<Way>) {
    let whole = if left { Way::Left } else { Way::Right };
    let mut own = Vec::with_capacity(ways.len());
    let mut last = whole;
    for (n, w) in ways.iter().enumerate() {
        // Between two that go one way it goes that way too, or else as all of it does.
        own.push(match w {
            Some(w) => *w,
            None => {
                let next = ways[n..].iter().find_map(|w| *w).unwrap_or(whole);
                if next == last { next } else { whole }
            }
        });
        if let Some(w) = w {
            last = *w;
        }
    }
    let mut out: Vec<usize> = (0..ways.len()).collect();
    // Those that go against the others are turned by themselves, and then all if need be.
    let mut from = 0;
    while from < own.len() {
        let end = own[from..].iter().position(|w| *w != own[from]);
        let end = end.map_or(own.len(), |n| from + n);
        if own[from] != whole {
            out[from..end].reverse();
        }
        from = end;
    }
    if left {
        out.reverse();
    }
    (out, own)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_words_that_go_to_the_left_are_turned() {
        for (said, seen) in [
            ("שלום", "םולש"),
            ("(אב)", "(בא)"),
            ("א12.5ב", "ב12.5א"),
            ("אabcב", "בabcא"),
            // A mark stays with its letter.
            ("בָּא", "אבָּ"),
        ] {
            assert_eq!(from_the_left(said), seen);
        }
        use Way::{Left, Right};
        let (l, r) = (Some(Left), Some(Right));
        assert_eq!(
            order(&[r, None, l, None, l, None, r], false).0,
            [0, 1, 4, 3, 2, 5, 6]
        );
        assert_eq!(
            order(&[l, None, r, None, r, None, l], true).0,
            [6, 5, 2, 3, 4, 1, 0]
        );
        assert_eq!(order(&[l, None], false).0, [0, 1]);
        assert_eq!(order(&[l, None], true).0, [1, 0]);
        assert_eq!(order(&[], true).0, [0usize; 0]);
    }

    #[test]
    fn arabic_letters_reach_out_to_each_other() {
        // First, between, last; one that does not reach on; and two that are one.
        for (said, seen) in [
            ("ببب", "\u{fe91}\u{fe92}\u{fe90}"),
            ("ب", "\u{fe8f}"),
            ("دب", "\u{fea9}\u{fe8f}"),
            ("سلام", "\u{feb3}\u{fefc}\u{fee1}"),
            ("لا", "\u{fefb}"),
            ("بَب", "\u{fe91}\u{64e}\u{fe90}"),
            ("ب\u{200c}ب", "\u{fe8f}\u{fe8f}"),
            ("بـ", "\u{fe91}\u{640}"),
        ] {
            assert_eq!(joined(said).as_deref(), Some(seen), "{said}");
        }
        assert_eq!(joined("blåbær"), None);
        assert!(FORMS.is_sorted_by_key(|f| f.0));
    }
}
