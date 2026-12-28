// SPDX-License-Identifier: Apache-2.0
//! Signs with colours of their own, such as faces, hearts and flags. Several letters may
//! come to one of them. While a page is laid out each stands in its words as one letter
//! that no language uses, and it is painted as a picture.

use alloc::string::String;
use core::cell::RefCell;

use alloc::collections::BTreeMap;
use alloc::rc::Rc;

use zelqa_gfx::FP;
use zelqa_woff::Signs;

use super::pictures::Pix;

static FILE: &[u8] = include_bytes!("../../../../assets/fonts/noto-color-emoji/NotoColorEmoji.ttf");

/// The letter that stands for the first of them; the others follow.
const FIRST: u32 = 0x10_0000;
/// How wide each is, and how high it goes over and under its line, for letters of 1024.
const WIDE: i32 = 1275;
const OVER: i32 = 950;
const UNDER: i32 = 250;
/// The most that are held as they are drawn.
const HELD: usize = 400;

/// Those that are drawn, by which one it is and how large its letters are.
#[derive(Debug, Default)]
pub struct Held(RefCell<BTreeMap<(u16, u32), Rc<Pix>>>);

fn signs() -> Option<Signs<'static>> {
    Signs::read(FILE).ok()
}

/// Whether a letter stands for a sign.
pub fn is_sign(c: char) -> bool {
    c as u32 >= FIRST
}

/// Whether some letter of `text` may be a sign, or a part of one.
fn may_hold(text: &str) -> bool {
    let marks = |c: char| matches!(c as u32, 0x203c..=0x3299 | 0xfe0f | 0x1_f000..=0x1_ffff);
    !text.is_ascii() && text.chars().any(marks)
}

/// Letters that are signs with colours unless something else is said. All past 0x1f000
/// are too.
fn is_by_itself(c: char) -> bool {
    matches!(c as u32,
        0x231a | 0x231b | 0x23e9..=0x23ec | 0x23f0 | 0x23f3 | 0x25fd | 0x25fe | 0x2614 | 0x2615
        | 0x2648..=0x2653 | 0x267f | 0x2693 | 0x26a1 | 0x26aa | 0x26ab | 0x26bd | 0x26be
        | 0x26c4 | 0x26c5 | 0x26ce | 0x26d4 | 0x26ea | 0x26f2 | 0x26f3 | 0x26f5 | 0x26fa
        | 0x26fd | 0x2705 | 0x270a | 0x270b | 0x2728 | 0x274c | 0x274e | 0x2753..=0x2755
        | 0x2757 | 0x2795..=0x2797 | 0x27b0 | 0x27bf | 0x2b1b | 0x2b1c | 0x2b50 | 0x2b55
        | 0x1_f000..=0x1_ffff)
}

/// `text` with one letter for each sign in it; `None` when there is none. `has` tells
/// which letters the font of the words has.
pub fn mapped(text: &str, has: &dyn Fn(char) -> bool) -> Option<String> {
    if !may_hold(text) {
        return None;
    }
    let font = signs()?;
    let mut out = String::with_capacity(text.len());
    let mut found = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        match sign(&font, c, after, has) {
            Some((glyph, used)) => {
                out.extend(char::from_u32(FIRST + u32::from(glyph)));
                rest = &after[used..];
                found = true;
            }
            None => {
                // One of the page's own could be taken for a sign.
                out.push(if is_sign(c) { '\u{fffd}' } else { c });
                rest = after;
            }
        }
    }
    found.then_some(out)
}

/// The sign `c` begins, and how much of `after` is a part of it.
fn sign(
    font: &Signs<'_>,
    c: char,
    after: &str,
    has: &dyn Fn(char) -> bool,
) -> Option<(u16, usize)> {
    let first = font.glyph(c)?;
    if matches!(c, '\u{200d}' | '\u{20e3}' | '\u{e0030}'..='\u{e007f}') {
        return None;
    }
    // The marks that only say that it is a sign are no part of those put together.
    let mut glyphs = [0; 12];
    let mut ends = [0; 12];
    let mut count = 0;
    for (at, c) in after.char_indices() {
        let end = at + c.len_utf8();
        if c == '\u{fe0f}' {
            if count > 0 {
                ends[count - 1] = end;
            }
            continue;
        }
        let Some(glyph) = font.glyph(c).filter(|_| count < glyphs.len()) else {
            break;
        };
        (glyphs[count], ends[count]) = (glyph, end);
        count += 1;
    }
    if let Some((more, glyph)) = font.join(first, &glyphs[..count])
        && more > 0
    {
        return Some((glyph, ends[more - 1]));
    }
    let mark = after.chars().next();
    let as_sign = mark == Some('\u{fe0f}');
    if mark == Some('\u{fe0e}') || (c.is_ascii() && !as_sign) {
        return None;
    }
    let own = as_sign || is_by_itself(c) || !has(c);
    own.then_some((first, if as_sign { 3 } else { 0 }))
}

/// How wide a sign is among letters of this many 256ths of a pixel, in [`FP`]ths.
pub fn wide(size: u32) -> i32 {
    (i64::from(size) * i64::from(WIDE) * i64::from(FP) / (1024 * 256)) as i32
}

/// Where a sign with its line at 0 begins above that and how high it is, in pixels.
pub fn stands(px: u32) -> (i32, i32) {
    let of = |units: i32| (px as i32 * units + 512) / 1024;
    (of(OVER), of(OVER + UNDER).max(1))
}

impl Held {
    /// The picture of a sign among letters of `px` pixels, twice as fine as it is shown.
    pub fn get(&self, c: char, px: u32) -> Option<Rc<Pix>> {
        let glyph = u16::try_from((c as u32).checked_sub(FIRST)?).ok()?;
        let px = px.clamp(1, 400);
        let mut held = self.0.borrow_mut();
        if let Some(pix) = held.get(&(glyph, px)) {
            return Some(pix.clone());
        }
        let fine = 2;
        let (over, high) = stands(px);
        let wide = super::boxes::whole(wide(px * 256)).max(1);
        let size = (px * fine as u32) as f32;
        let sign = signs()?.draw(
            glyph,
            size,
            (wide * fine, high * fine),
            (over * fine) as f32,
        )?;
        let pix = Rc::new(Pix {
            w: sign.w,
            h: sign.h,
            wide,
            px: sign.px,
        });
        if held.len() >= HELD {
            held.clear();
        }
        held.insert((glyph, px), pix.clone());
        Some(pix)
    }
}
