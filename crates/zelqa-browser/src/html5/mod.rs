// SPDX-License-Identifier: Apache-2.0
//! Reads HTML as its standard says every page is to be read, however it is written:
//! first into tags and words, and from those into a tree.

#[rustfmt::skip]
mod names;
mod tokens;
mod tree;
mod xml;

pub use tokens::read_references;
pub use tree::{Doctype, Limits, Of, Quirks, Read, Way, read, read_inside};
pub use xml::{as_html, read as read_xml};

#[cfg(test)]
mod tests;
