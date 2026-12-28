// SPDX-License-Identifier: Apache-2.0
//! Drawings of lines and curves, as web pages hold them (SVG 2): what an outline says, how
//! it is stroked, and how both become pixels with soft edges.
//!
//! Only sums, products and divisions of `f32` are used, so that a drawing is the same to
//! the bit on every machine.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod paint;
mod path;
mod stroke;
#[cfg(test)]
mod tests;

pub use paint::{Fill, Ink, Sheet, Stop, between, cover};
pub use path::{Matrix, Outline, Step, sin_cos, sqrt};
pub use stroke::{Cap, Join, Pen};

/// A place, right and down.
pub type Spot = (f32, f32);
/// Places after each other, and whether the last leads back to the first.
pub type Chain = (alloc::vec::Vec<Spot>, bool);

/// The most places of one outline: a drawing is a small part of a page.
pub const MOST_SPOTS: usize = 200_000;
