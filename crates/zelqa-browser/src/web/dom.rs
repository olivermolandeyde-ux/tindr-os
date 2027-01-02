// SPDX-License-Identifier: Apache-2.0
//! The page's elements in one list, each knowing its neighbours, so that selectors can
//! look up and sideways.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::cell::{Cell, OnceCell};

use super::sheet::{HOST, SHADE};
use crate::html::{Element, Node};

/// Which names elements go by, roughly: a few bits for each tag, `id` and class. What
/// lacks a bit of a name does not go by it.
pub type Marks = [u64; 4];

/// Adds the name of one `kind` (tag, `id` or class) to `marks`.
pub fn mark(marks: &mut Marks, kind: u8, name: &str) {
    let each = core::iter::once(kind).chain(name.bytes());
    let hash = each.fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    for bit in [hash & 255, hash >> 8 & 255] {
        marks[bit as usize / 64] |= 1 << (bit % 64);
    }
}

#[derive(Debug)]
pub enum Child<'a> {
    Element(usize),
    Text(&'a str),
}

#[derive(Debug)]
pub struct Place<'a> {
    pub el: &'a Element,
    pub parent: Option<usize>,
    /// The names of all the elements around it.
    pub above: Marks,
    /// The element right before it under the same parent.
    pub before: Option<usize>,
    pub children: Vec<Child<'a>>,
    /// One past the last element inside it: they all follow it in the list.
    pub end: usize,
    /// Whose shadow it is part of: one past the place of that element, or 0 for the page.
    pub scope: usize,
    /// Its place among the elements there and among those of its tag, from 1, and how
    /// many there are of each.
    place: [u32; 2],
    of: [u32; 2],
}

#[derive(Debug)]
pub struct Dom<'a> {
    pub nodes: Vec<Place<'a>>,
    /// The first element of each `id`.
    pub ids: BTreeMap<&'a str, usize>,
    /// The radio buttons the page ticks that count, found out when first asked.
    pub(super) winners: OnceCell<BTreeSet<usize>>,
    /// What the user has done to the fields, as selectors ask of it: what is ticked or
    /// chosen, and what shows its placeholder. Unset, the page's own words count.
    pub(super) ticked: Option<BTreeSet<usize>>,
    pub(super) unwritten: BTreeSet<usize>,
    /// What is wrong with what is written in its fields.
    pub(super) faults: BTreeMap<usize, u16>,
    /// The name of the place in the page that was gone to.
    pub(super) target: alloc::string::String,
    /// Whether anything on the page casts a shadow, and whose shadow the rule that is now
    /// tried stands in, as in [`Place::scope`].
    pub(super) shaded: bool,
    pub(super) now: Cell<usize>,
    /// The element that has the keyboard.
    pub(super) focused: Option<usize>,
    /// The innermost element the pointer is over.
    pub(super) hovered: Option<usize>,
}

impl<'a> Dom<'a> {
    /// From `root` and inwards. `root` is the first in the list.
    pub fn new(root: &'a Element) -> Self {
        let mut dom = Dom {
            nodes: Vec::new(),
            ids: BTreeMap::new(),
            winners: OnceCell::new(),
            ticked: None,
            unwritten: BTreeSet::new(),
            faults: BTreeMap::new(),
            target: alloc::string::String::new(),
            shaded: false,
            now: Cell::new(0),
            focused: None,
            hovered: None,
        };
        dom.take(root, None, None);
        dom
    }

    fn take(&mut self, el: &'a Element, parent: Option<usize>, before: Option<usize>) -> usize {
        let at = self.nodes.len();
        let above = parent.map_or([0; 4], |p| {
            let around: &Place<'_> = &self.nodes[p];
            let mut marks = around.above;
            mark(&mut marks, 0, &around.el.tag);
            if let Some(id) = around.el.attr("id") {
                mark(&mut marks, 1, id);
            }
            for class in around
                .el
                .attr("class")
                .unwrap_or("")
                .split_ascii_whitespace()
            {
                mark(&mut marks, 2, class);
            }
            marks
        });
        let scope = self.scope_of(el, parent);
        self.shaded |= el.attr(HOST).is_some();
        self.nodes.push(Place {
            el,
            parent,
            scope,
            above,
            before,
            children: Vec::with_capacity(el.children.len()),
            end: at + 1,
            place: [1; 2],
            of: [1; 2],
        });
        if let Some(id) = el.attr("id") {
            self.ids.entry(id).or_insert(at);
        }
        let mut last = None;
        let mut inside: Vec<usize> = Vec::new();
        for child in &el.children {
            let child = match child {
                Node::Text(text) => Child::Text(text),
                Node::Element(inner) => {
                    let inner = self.take(inner, Some(at), last);
                    last = Some(inner);
                    inside.push(inner);
                    Child::Element(inner)
                }
            };
            self.nodes[at].children.push(child);
        }
        // Counted by tag with the few different ones there are.
        let mut tags: Vec<(&str, u32)> = Vec::new();
        for (n, &inner) in inside.iter().enumerate() {
            let tag = self.nodes[inner].el.tag.as_str();
            let own = match tags.iter_mut().find(|t| t.0 == tag) {
                Some(t) => {
                    t.1 += 1;
                    t.1
                }
                None => {
                    tags.push((tag, 1));
                    1
                }
            };
            self.nodes[inner].place = [n as u32 + 1, own];
        }
        for &inner in &inside {
            let tag = self.nodes[inner].el.tag.as_str();
            let own = tags.iter().find(|t| t.0 == tag).map_or(1, |t| t.1);
            self.nodes[inner].of = [inside.len() as u32, own];
        }
        self.nodes[at].end = self.nodes.len();
        at
    }

    /// Whose shadow `el` is in, when it stands in `parent`: one put in a place of a shadow
    /// is still part of where it came from.
    fn scope_of(&self, el: &Element, parent: Option<usize>) -> usize {
        let Some(p) = parent else {
            return 0;
        };
        let around = match self.nodes[p].el.attr(HOST) {
            Some(_) => p + 1,
            None => self.nodes[p].scope,
        };
        let Some(key) = el.attr(SHADE).and_then(|k| k.parse::<u32>().ok()) else {
            return around;
        };
        let mut scope = around;
        while scope != 0 && self.nodes[scope - 1].el.key != key {
            scope = self.nodes[scope - 1].scope;
        }
        scope
    }

    /// The element around `at` as the rules of one page or shadow see it: what casts the
    /// shadow is around all of it, and what was put in a place there is still in that.
    pub fn around(&self, at: usize) -> Option<usize> {
        let node = &self.nodes[at];
        let parent = node.parent?;
        if !self.shaded {
            return Some(parent);
        }
        if at + 1 == self.now.get() {
            return None;
        }
        let there = self.nodes[parent].scope;
        if there == node.scope || parent + 1 == node.scope {
            Some(parent)
        } else {
            there.checked_sub(1)
        }
    }

    /// The place in a shadow that `at` was put in.
    pub fn slot_of(&self, at: usize) -> Option<usize> {
        let node = &self.nodes[at];
        let parent = node.parent.filter(|_| self.shaded)?;
        let slot = &self.nodes[parent];
        (slot.scope != node.scope && parent + 1 != node.scope && slot.el.tag == "slot")
            .then_some(parent)
    }

    /// The key of what casts the shadow `scope`.
    pub fn key_of(&self, scope: usize) -> u32 {
        scope.checked_sub(1).map_or(0, |h| self.nodes[h].el.key)
    }

    /// The place of `at` among its siblings, from 1: counted from the end with `last`,
    /// and only among those of its tag with `own`.
    pub fn place(&self, at: usize, last: bool, own: bool) -> u32 {
        let node = &self.nodes[at];
        let (place, of) = (node.place[usize::from(own)], node.of[usize::from(own)]);
        if last { of + 1 - place } else { place }
    }

    pub fn within(&self, at: usize) -> core::ops::Range<usize> {
        at + 1..self.nodes[at].end
    }
}
