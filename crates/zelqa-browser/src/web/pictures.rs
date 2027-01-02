// SPDX-License-Identifier: Apache-2.0
//! The pictures a page shows: which of them its boxes wait for, and those that have come.
//! Unpacking them is the host's business.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use super::dom::{Child, Dom};
use super::sheet::{split_top, window_is};
use super::value::{Units, length};
use crate::html::Element;

/// The most pictures of one page, and the most pixels of them all together: 96 MiB.
pub const MOST: usize = 1000;
pub const MOST_PIXELS: usize = 24 * 1024 * 1024;

/// A picture that has been unpacked: its pixels from the top left, `0xAARRGGBB`, the
/// colours multiplied by how opaque they are.
#[derive(Debug, PartialEq, Eq)]
pub struct Pix {
    pub w: i32,
    pub h: i32,
    /// How wide it says it is: a drawing has more pixels than that, to stand being
    /// shown larger.
    pub wide: i32,
    pub px: Vec<u32>,
}

impl Pix {
    /// The same form, all of one colour.
    pub fn tinted(&self, ink: zelqa_design::Color) -> Pix {
        let one = |p: &u32| {
            let a = p >> 24;
            let part = |v: u8| (u32::from(v) * a + 127) / 255;
            a << 24 | part(ink.r) << 16 | part(ink.g) << 8 | part(ink.b)
        };
        Pix {
            px: self.px.iter().map(one).collect(),
            ..*self
        }
    }
}

#[derive(Debug)]
enum State {
    Asked,
    Here(Rc<Pix>),
    /// It did not come, is no picture that can be shown, or there was no room for it.
    Not,
}

#[derive(Debug, Default)]
pub struct Pictures {
    held: RefCell<BTreeMap<String, State>>,
    wanted: RefCell<Vec<String>>,
    pixels: Cell<usize>,
}

impl Pictures {
    /// The next picture that a box waits for, as the page writes its address.
    pub fn wants(&self) -> Option<String> {
        let mut wanted = self.wanted.borrow_mut();
        // In the order they stand on the page.
        (!wanted.is_empty()).then(|| wanted.remove(0))
    }

    /// How many more pixels may be held.
    pub fn room(&self) -> usize {
        MOST_PIXELS - self.pixels.get()
    }

    /// One that was asked for will not come after all, and is still wanted.
    pub fn give_up(&self, source: &str) {
        if let Some(State::Asked) = self.held.borrow().get(source) {
            self.wanted.borrow_mut().push(source.to_string());
        }
    }

    /// How many pixels are held.
    pub fn held(&self) -> usize {
        self.pixels.get()
    }

    pub fn is_wanting(&self) -> bool {
        !self.wanted.borrow().is_empty()
    }

    /// Takes in a picture that has come; `None` when it did not. Whether it may now be
    /// shown.
    pub fn take(&self, source: &str, pix: Option<Pix>) -> bool {
        let pix = pix.filter(|p| {
            let size = p.px.len();
            p.w > 0
                && p.h > 0
                && size == p.w as usize * p.h as usize
                && self.pixels.get() + size <= MOST_PIXELS
        });
        let came = pix.is_some();
        let state = pix.map_or(State::Not, |p| {
            self.pixels.set(self.pixels.get() + p.px.len());
            State::Here(Rc::new(p))
        });
        self.held.borrow_mut().insert(source.to_string(), state);
        came
    }

    /// The picture at `source` if it is here, without its being asked for.
    pub fn have(&self, source: &str) -> Option<Rc<Pix>> {
        self.is_here(source).flatten()
    }

    /// Puts one that is made here in its place, or anew: the one that was there.
    pub fn put(&self, source: &str, pix: Rc<Pix>) -> Option<Rc<Pix>> {
        let state = State::Here(pix);
        match self.held.borrow_mut().insert(source.to_string(), state) {
            Some(State::Here(old)) => Some(old),
            _ => None,
        }
    }

    /// Whether the picture at `source` is still to come: `None`; or it, if it did.
    pub fn is_here(&self, source: &str) -> Option<Option<Rc<Pix>>> {
        match self.held.borrow().get(source)? {
            State::Here(pix) => Some(Some(pix.clone())),
            State::Not => Some(None),
            State::Asked => None,
        }
    }

    /// The picture at `source`, which is asked for the first time it is wanted.
    pub fn get(&self, source: &str) -> Option<Rc<Pix>> {
        let mut held = self.held.borrow_mut();
        if let Some(state) = held.get(source) {
            return match state {
                State::Here(pix) => Some(pix.clone()),
                State::Asked | State::Not => None,
            };
        }
        if held.len() < MOST {
            held.insert(source.to_string(), State::Asked);
            self.wanted.borrow_mut().push(source.to_string());
        }
        None
    }
}

/// Where a string in a sheet that begins at `text` ends: at its quote, unless there is a
/// `\\` before that, or with none at what closes `url(`.
fn end_of(text: &str, quote: Option<char>) -> usize {
    let mut past = false;
    for (at, c) in text.char_indices() {
        if core::mem::take(&mut past) {
            continue;
        }
        match (c, quote) {
            ('\\', _) => past = true,
            (')', None) => return at,
            (c, Some(quote)) if c == quote => return at,
            _ => {}
        }
    }
    text.len()
}

/// The address in `url(…)`, the first there is in a value.
pub fn address(value: &str) -> Option<String> {
    let at = value.find("url(").or_else(|| value.find("URL("))?;
    let inner = value[at + 4..].trim_start();
    let quote = inner.chars().next().filter(|c| matches!(c, '"' | '\''));
    let inner = &inner[quote.map_or(0, char::len_utf8)..];
    let found = &inner[..end_of(inner, quote)];
    let found = if quote.is_none() { found.trim() } else { found };
    // `\"` is a quote, a line that goes on after `\` is one, and `\3c ` is a letter by its
    // number.
    let mut out = String::with_capacity(found.len());
    let mut rest = found;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let digits = rest
            .bytes()
            .take(6)
            .take_while(u8::is_ascii_hexdigit)
            .count();
        if digits > 0 {
            let number = u32::from_str_radix(&rest[..digits], 16).unwrap_or(0);
            out.extend(char::from_u32(number));
            rest = &rest[digits..];
            rest = rest
                .strip_prefix(|c: char| c.is_ascii_whitespace())
                .unwrap_or(rest);
        } else if let Some(c) = rest.chars().next() {
            out.extend(Some(c).filter(|c| *c != '\n'));
            rest = &rest[c.len_utf8()..];
        }
    }
    out.push_str(rest);
    (!out.is_empty()).then_some(out)
}

/// Parts an address in a sheet from that of the sheet, which it is read from.
pub const FROM: char = '\u{1}';

/// `value` with what its addresses are read from put before each: that of the sheet it
/// stands in, which is not that of the page.
pub fn told(value: &str, from: &str) -> String {
    let mut out = String::with_capacity(value.len() + from.len() + 8);
    let mut rest = value;
    while let Some(at) = rest.find("url(") {
        let inner = rest[at + 4..].trim_start();
        let quote = inner.chars().next().filter(|c| matches!(c, '"' | '\''));
        out.push_str(&rest[..at + 4]);
        out.extend(quote);
        rest = &inner[quote.map_or(0, char::len_utf8)..];
        let own = rest
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:"));
        if !own && !rest.starts_with(['#', FROM]) {
            out.push_str(from);
            out.push(FROM);
        }
        // Past what is in it, which may name another.
        let end = end_of(rest, quote);
        out.push_str(&rest[..end]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The width a picture is taken at, where there is a choice: as wide as the column
/// of most pages, and no more to unpack than it need be.
const TAKEN_AT: u32 = 640;

/// The addresses in a set, and what each is said to be: `900w`, `2x` or nothing.
fn in_set(set: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = set;
    core::iter::from_fn(move || {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            return None;
        }
        // An address may hold commas and no space; what it is said to be ends at one.
        let end = rest.find(|c: char| c.is_ascii_whitespace());
        let (address, after) = rest.split_at(end.unwrap_or(rest.len()));
        if address.ends_with(',') {
            rest = after;
            return Some((address.trim_end_matches(','), ""));
        }
        let (said, after) = after.split_once(',').unwrap_or((after, ""));
        rest = after;
        Some((address, said.trim()))
    })
}

/// From a set that says how wide each is: the narrowest that is as wide as `wanted`,
/// and else the widest. `None` for a set that does not say.
fn wide_enough(set: &str, wanted: u32) -> Option<&str> {
    let mut best: Option<(u32, &str)> = None;
    for (address, said) in in_set(set) {
        let width = said.strip_suffix('w').and_then(|n| n.parse::<u32>().ok());
        // What is written into the address itself stands for a picture to come.
        let Some(width) = width.filter(|_| !address.starts_with("data:")) else {
            continue;
        };
        let here = (width, address);
        best = Some(match best {
            Some(was) if was.0 >= wanted && (width < wanted || width >= was.0) => was,
            Some(was) if was.0 < wanted && width <= was.0 => was,
            _ => here,
        });
    }
    best.map(|b| b.1)
}

/// From a set that says how sharp each is: the least sharp that is no less so than the
/// screen, which has one pixel to each, and else the sharpest.
fn sharp_enough(set: &str) -> Option<(f32, &str)> {
    let mut best: Option<(f32, &str)> = None;
    for (address, said) in in_set(set) {
        let sharp = match said.strip_suffix('x') {
            Some(sharp) => sharp.parse::<f32>().ok(),
            None => said.is_empty().then_some(1.0),
        };
        let Some(sharp) = sharp.filter(|s| *s > 0.0 && !address.starts_with("data:")) else {
            continue;
        };
        best = Some(match best {
            Some(was) if was.0 >= 1.0 && (sharp < 1.0 || sharp >= was.0) => was,
            Some(was) if was.0 < 1.0 && sharp <= was.0 => was,
            _ => (sharp, address),
        });
    }
    best
}

/// How many pixels of the file go to one of the page, for a picture from a set that says so.
pub fn sharpness(el: &Element, window: (f32, f32)) -> Option<f32> {
    let set = el.attr("srcset")?;
    let (sharp, address) = sharp_enough(set)?;
    let taken = sharp != 1.0 && wide_enough(set, 1).is_none();
    (taken && source(el, window) == Some(address)).then_some(sharp)
}

/// How wide a picture from a set by widths is, by its `sizes`: that, and not the pixels
/// of the file that was taken, is its own width.
pub fn said_wide(el: &Element, (wide, high): (f32, f32)) -> Option<f32> {
    wide_enough(el.attr("srcset")?, 1)?;
    let units = Units {
        em: 16.0,
        rem: 16.0,
        wide,
        high,
        held: wide,
        zero: 8.0,
        line: 20.0,
    };
    for one in split_top(el.attr("sizes").unwrap_or(""), ',') {
        let one = one.trim();
        // The last word is the length; what stands before it, what it is on condition of.
        let words = split_top(one, ' ');
        let Some(last) = words.last() else {
            continue;
        };
        let asked = one[..one.len() - last.len()].trim();
        let Some(length) = length(last, &units).and_then(|l| l.size(Some(wide as i32))) else {
            continue;
        };
        if asked.is_empty() || window_is(asked, wide, high) {
            return Some(length.max(1) as f32);
        }
    }
    Some(wide)
}

/// The attribute, which no page can write, of a canvas that is drawn on: what its pixels
/// go by here.
pub const BOARD: &str = "\u{1}board";

/// What the pixels of the canvas with this number go by.
pub fn board(key: u32) -> String {
    alloc::format!("\u{1}canvas:{key}")
}

/// Whether the page lets the picture of this element wait until it is nearly seen.
pub fn waits(el: &Element) -> bool {
    el.attr("loading")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("lazy"))
}

/// Whether what is brought in by an `<object>` or `<embed>` is a picture.
pub fn is_pictured(el: &Element) -> bool {
    let from = match el.tag.as_str() {
        "object" => el.attr("data"),
        "embed" => el.attr("src"),
        _ => return false,
    };
    let from = from.unwrap_or("").trim().to_ascii_lowercase();
    let end = from.split(['?', '#']).next().unwrap_or("");
    const ENDS: [&str; 7] = [".svg", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp"];
    let said = el
        .attr("type")
        .is_some_and(|t| t.trim().starts_with("image/"));
    !from.is_empty()
        && (said || from.starts_with("data:image/") || ENDS.iter().any(|e| end.ends_with(e)))
}

/// Whether a `<source>` before an `<img>` in a `<picture>` is for this window, and of a kind
/// that can be read here.
pub fn is_taken(el: &Element, (wide, high): (f32, f32)) -> bool {
    const KNOWN: [&str; 9] = [
        "png",
        "jpeg",
        "jpg",
        "gif",
        "webp",
        "svg+xml",
        "bmp",
        "x-icon",
        "vnd.microsoft.icon",
    ];
    let set = el.attr("srcset").unwrap_or("").trim();
    if el.tag != "source" || set.is_empty() {
        return false;
    }
    let kind = el.attr("type").unwrap_or("").trim().to_ascii_lowercase();
    let kind = kind.split(';').next().unwrap_or("").trim_end();
    let known = match kind.strip_prefix("image/") {
        Some(kind) => KNOWN.contains(&kind),
        None => kind.is_empty() && !set.to_ascii_lowercase().contains(".avif"),
    };
    let media = el.attr("media").unwrap_or("").trim();
    known && (media.is_empty() || window_is(media, wide, high))
}

/// The element that says which file the picture of `<img>` is: itself, or the first
/// `<source>` before it that fits.
pub fn chosen<'a>(dom: &Dom<'a>, at: usize, window: (f32, f32)) -> &'a Element {
    let own = dom.nodes[at].el;
    let around = dom.nodes[at].parent.map(|up| &dom.nodes[up]);
    let Some(around) = around.filter(|up| own.tag == "img" && up.el.tag == "picture") else {
        return own;
    };
    let before = around.children.iter().filter_map(|c| match c {
        Child::Element(one) => Some(*one),
        Child::Text(_) => None,
    });
    let mut before = before
        .take_while(|one| *one != at)
        .map(|one| dom.nodes[one].el);
    before.find(|el| is_taken(el, window)).unwrap_or(own)
}

/// Where the picture of `<img>` is. Pages that put it in later by script keep it in
/// `data-src`, and some name only a set to choose from.
pub fn source(el: &Element, window: (f32, f32)) -> Option<&str> {
    if el.tag == "canvas" {
        return el.attr(BOARD);
    }
    // Of a film, the picture that stands there until it is played.
    if el.tag == "video" {
        return el.attr("poster").map(str::trim).filter(|p| !p.is_empty());
    }
    if el.tag == "object" {
        return el.attr("data").map(str::trim);
    }
    let said = |name: &str| {
        let value = el.attr(name)?.trim();
        (!value.is_empty()).then_some(value)
    };
    // A set by widths holds the real pictures; `src` beside it is often a tiny one to
    // show while the right one is on its way.
    // No wider than it is shown.
    let wanted = said_wide(el, window).map_or(TAKEN_AT, |w| (w as u32).clamp(1, TAKEN_AT));
    if let Some(chosen) = said("srcset").and_then(|set| wide_enough(set, wanted)) {
        return Some(chosen);
    }
    let own = said("src");
    // `src` is as one that is as sharp as the screen.
    let sharp = said("srcset").and_then(sharp_enough);
    if let Some((_, chosen)) = sharp.filter(|s| own.is_none() || s.0 <= 1.0) {
        return Some(chosen);
    }
    let later = said("data-src").filter(|_| own.is_none_or(|s| s.starts_with("data:")));
    later.or(own)
}
