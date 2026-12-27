// SPDX-License-Identifier: Apache-2.0
//! The pictures a page shows: which of them its boxes wait for, and those that have come.
//! Unpacking them is the host's business.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use crate::html::Element;

/// The most pictures of one page, and the most pixels of them all together: 24 MiB.
pub const MOST: usize = 64;
pub const MOST_PIXELS: usize = 6 * 1024 * 1024;

/// A picture that has been unpacked: its pixels from the top left, `0xAARRGGBB`, the
/// colours multiplied by how opaque they are.
#[derive(Debug, PartialEq, Eq)]
pub struct Pix {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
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

/// The width a picture is taken at, where there is a choice: as wide as the column
/// of most pages, and no more to unpack than it need be.
const TAKEN_AT: u32 = 640;

/// From a set that says how wide each is: the narrowest that is wide enough, and else
/// the widest. `None` for a set that does not say.
fn wide_enough(set: &str) -> Option<&str> {
    let mut words = set.split_ascii_whitespace();
    let mut best: Option<(u32, &str)> = None;
    let mut address = None;
    for word in &mut words {
        let said = word.trim_end_matches(',');
        match said.strip_suffix('w').and_then(|n| n.parse::<u32>().ok()) {
            Some(width) if address.is_some() => {
                let here = (width, address.take().unwrap_or_default());
                best = Some(match best {
                    Some(was) if was.0 >= TAKEN_AT && (width < TAKEN_AT || width >= was.0) => was,
                    Some(was) if was.0 < TAKEN_AT && width <= was.0 => was,
                    _ => here,
                });
            }
            _ => address = Some(word.trim_start_matches(',')),
        }
    }
    best.map(|b| b.1).filter(|a| !a.is_empty())
}

/// Where the picture of `<img>` is. Pages that put it in later by script keep it in
/// `data-src`, and some name only a set to choose from.
pub fn source(el: &Element) -> Option<&str> {
    let said = |name: &str| {
        let value = el.attr(name)?.trim();
        (!value.is_empty()).then_some(value)
    };
    // A set by widths holds the real pictures; `src` beside it is often a tiny one to
    // show while the right one is on its way.
    if let Some(chosen) = said("srcset").and_then(wide_enough) {
        return Some(chosen);
    }
    let own = said("src");
    let later = said("data-src").filter(|_| own.is_none_or(|s| s.starts_with("data:")));
    later.or(own).or_else(|| {
        // An address may hold commas; a candidate ends where a space or the comma after
        // it is.
        let first = said("srcset")?.split_ascii_whitespace().next()?;
        Some(first.trim_end_matches(','))
    })
}
