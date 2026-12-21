// SPDX-License-Identifier: Apache-2.0
//! ZELQA's own WebAssembly 1.0 interpreter and WASI preview1 host.
//!
//! The crate is `no_std` + `alloc` for guests and uses host `std` float
//! operations when the default `std` feature is active (host tests).

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod decode;
pub mod error;
pub mod instr;
pub mod module;
pub mod runtime;
pub mod types;
pub mod validate;
pub mod wasi;

pub use error::{Error, Trap};
pub use module::Module;
pub use runtime::{Host, HostFunc, Instance, NoHost};
pub use types::{Expect, FuncType, Limits, ValType, Value};
pub use wasi::{CaptureIo, Wasi, WasiFunc, WasiIo, host_funcs as wasi_host_funcs};

#[cfg(all(test, feature = "std"))]
mod tests;
