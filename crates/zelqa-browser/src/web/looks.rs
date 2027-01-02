// SPDX-License-Identifier: Apache-2.0
//! How elements came to look, kept from one time a page is laid out to the next: most of a
//! page is then as it was, and much of it is many of the same.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use super::letters;
use super::look::{Look, Window};
use super::sheet::{Beside, Decl};
use crate::html::Element;

/// The most that are kept.
const MOST: usize = 12_000;

/// All that decides how an element looks.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    /// What is said of it, by rules and by itself. They are held, so that none other can
    /// come to stand at the same place.
    said: Vec<Rc<[Decl]>>,
    own: Vec<Decl>,
    /// Its name, and what it says that no rule is needed for.
    hints: String,
    window: [u32; 4],
    beside: Option<Beside>,
}

#[derive(Debug)]
struct Kept {
    asked: Asked,
    parent: Rc<Look>,
    look: Rc<Look>,
    /// The last time it was of use.
    round: u32,
}

#[derive(Debug, Default)]
pub struct Looks {
    kept: BTreeMap<u64, Vec<Kept>>,
    count: usize,
    round: u32,
    /// What they were found with.
    faces: Vec<letters::Rule>,
    fonts: u32,
    /// The last that was held as somebody's parent: children come after each other.
    parent: Option<Rc<Look>>,
}

/// What of an element's own words says nothing of how it looks, but by rules.
fn is_mute(name: &str) -> bool {
    matches!(
        name,
        "class"
            | "id"
            | "style"
            | "href"
            | "title"
            | "role"
            | "rel"
            | "target"
            | "tabindex"
            | "name"
            | "src"
            | "alt"
            | "srcset"
            | "sizes"
            | "for"
            | "value"
            | "loading"
            | "decoding"
            | "slot"
            | "part"
            | "d"
            | "viewbox"
            | "xmlns"
            | "action"
            | "method"
            | "placeholder"
            | "datetime"
            | "itemprop"
            | "itemscope"
            | "itemtype"
    ) || name.starts_with("data-")
        || name.starts_with("aria-")
        || name.starts_with("on")
}

impl Asked {
    /// Nothing for one that looks by something else as well.
    pub fn of(
        el: &Element,
        said: &[&Rc<[Decl]>],
        own: &[Decl],
        window: &Window,
        beside: Option<Beside>,
    ) -> Option<Self> {
        let mut hints = el.tag.clone();
        for (name, value) in el.attrs.iter().filter(|a| !is_mute(&a.0)) {
            // Which way its words go is found by reading them.
            if name == "dir" && value.eq_ignore_ascii_case("auto") || value.len() > 200 {
                return None;
            }
            for part in ["\0", name, "\0", value] {
                hints.push_str(part);
            }
        }
        Some(Asked {
            said: said.iter().map(|s| (*s).clone()).collect(),
            own: own.to_vec(),
            hints,
            window: [window.wide, window.high, window.rem, window.held].map(f32::to_bits),
            beside,
        })
    }

    fn mark(&self) -> u64 {
        let mut mark = 0xcbf2_9ce4_8422_2325u64;
        let mut add = |v: u64| mark = (mark ^ v).wrapping_mul(0x0100_0000_01b3).rotate_left(23);
        for one in &self.said {
            add(one.as_ptr() as usize as u64);
        }
        self.hints.bytes().for_each(|b| add(u64::from(b)));
        add(self.own.len() as u64);
        for d in &self.own {
            d.value.bytes().for_each(|b| add(u64::from(b)));
        }
        self.window.iter().for_each(|w| add(u64::from(*w)));
        mark
    }

    fn is(&self, other: &Self) -> bool {
        self.window == other.window
            && self.beside == other.beside
            && self.said.len() == other.said.len()
            && self
                .said
                .iter()
                .zip(&other.said)
                .all(|(a, b)| Rc::ptr_eq(a, b))
            && self.hints == other.hints
            && self.own == other.own
    }
}

impl Looks {
    /// A page is to be laid out with these letters.
    pub fn begin(&mut self, faces: &[letters::Rule], fonts: u32) {
        if self.fonts != fonts || self.faces != faces {
            (self.kept, self.count) = (BTreeMap::new(), 0);
            self.fonts = fonts;
            self.faces = faces.to_vec();
        }
        self.round += 1;
        // Now and then what the page no longer has is let go.
        if self.round.is_multiple_of(16) || self.count > MOST / 2 {
            let round = self.round;
            self.kept.retain(|_, all| {
                all.retain(|k| round - k.round < 8);
                !all.is_empty()
            });
            self.count = self.kept.values().map(Vec::len).sum();
        }
    }

    pub fn find(&mut self, asked: &Asked, parent: &Look) -> Option<Rc<Look>> {
        let round = self.round;
        let all = self.kept.get_mut(&asked.mark())?;
        let found = all
            .iter_mut()
            .find(|k| k.asked.is(asked) && *k.parent == *parent)?;
        found.round = round;
        Some(found.look.clone())
    }

    pub fn keep(&mut self, asked: Asked, parent: &Look, look: &Rc<Look>) {
        if self.count >= MOST {
            return;
        }
        let held = self.parent.take().filter(|p| **p == *parent);
        let parent = held.unwrap_or_else(|| Rc::new(parent.clone()));
        self.parent = Some(parent.clone());
        self.count += 1;
        let kept = Kept {
            parent,
            look: look.clone(),
            round: self.round,
            asked: asked.clone(),
        };
        self.kept.entry(asked.mark()).or_default().push(kept);
    }
}
