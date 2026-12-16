// SPDX-License-Identifier: Apache-2.0
//! Safe wrappers over UEFI boot services for ZELQA's UEFI applications.
//!
//! All `unsafe` for talking to firmware lives in this crate, each block with a `SAFETY:` note.
#![no_std]

pub mod firmware;
pub mod gop;
pub mod loader;
pub mod serial;

pub use firmware::{Console, Firmware};
