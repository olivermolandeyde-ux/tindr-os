// SPDX-License-Identifier: Apache-2.0
//! Runs apps written in Varde, ZELQA's language for apps (host contract 0.8, see
//! `docs/tindr-api.md` in the Varde repository).
//!
//! An app is a WebAssembly module that describes its views as a tree of nodes. This crate
//! is the other side: it owns the handles the module was given, keeps the tree, lays it
//! out, draws it and sends back what the user does. Nothing here knows about processes or
//! system calls; those come in through [`System`], so everything is tested on the host.
#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod a11y;
mod app;
pub mod canvas;
mod edit;
mod host;
mod image;
mod keep;
mod layout;
mod material;
mod math;
mod menu;
pub mod package;
mod paint;
mod raster;
mod shell;
#[cfg(test)]
mod tests;
pub mod tree;
mod web;

pub use app::{App, Input, Key, Mods, PointerKind};
pub use host::{Entry, Grant, Status, System, WebAnswer, WebRequest};
#[doc(hidden)]
pub use web::probe::{Fetched, Probe};
