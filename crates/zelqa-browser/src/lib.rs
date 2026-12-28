// SPDX-License-Identifier: Apache-2.0
//! ZELQA browser engine (M21): an HTML tree builder, a CSS subset parser and
//! cascade, block/inline layout, integer rendering on `zelqa-gfx` and a small
//! bounded JavaScript interpreter.
//!
//! Everything is `no_std` + `alloc` and free of `unsafe`. Parsers and the
//! interpreter are defensive: arbitrary input yields a result or an error and
//! all loops are bounded.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod css;
#[rustfmt::skip]
pub mod encodings;
pub mod html;
pub mod html5;
pub mod js;
pub mod layout;
pub mod pages;
pub mod render;
pub mod web;

#[cfg(test)]
mod tests;
