// SPDX-License-Identifier: Apache-2.0
//! Pages as they are found out in the world: their style sheets, and where everything on
//! them is. The older [`crate::css`] and [`crate::layout`] are for ZELQA's own test pages.

pub mod blend;
pub mod boxes;
pub mod canvas;
mod columns;
pub mod dom;
mod drawing;
pub mod faults;
pub mod fields;
pub mod finish;
pub mod flow;
pub mod grammar;
mod grid;
mod joined;
pub mod letters;
mod lines;
pub mod look;
mod looks;
pub mod moves;
pub mod out;
pub mod pictures;
#[rustfmt::skip]
mod properties;
mod reckon;
pub mod sheet;
pub mod signs;
pub mod style;
mod table;
pub mod value;
pub mod ways;
#[rustfmt::skip]
pub mod world;

#[cfg(test)]
mod tests;
