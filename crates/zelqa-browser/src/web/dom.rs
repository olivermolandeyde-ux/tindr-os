// SPDX-License-Identifier: Apache-2.0
//! The page's elements in one list, each knowing its neighbours, so that selectors can
//! look up and sideways.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::cell::OnceCell;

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
    /// The fields nothing is written in.
    pub(super) empty: BTreeSet<usize>,
    /// The name of the place in the page that was gone to.
    pub(super) target: alloc::string::String,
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
            empty: BTreeSet::new(),
            target: alloc::string::String::new(),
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
        self.nodes.push(Place {
            el,
            parent,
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
        for (n, child) in el.children.iter().enumerate() {
            let child = match child {
                // The line break right after `<pre>` is not part of the text.
                Node::Text(text) if n == 0 && el.tag == "pre" => {
                    Child::Text(text.strip_prefix('\n').unwrap_or(text))
                }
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
