// SPDX-License-Identifier: Apache-2.0
//! Page-table encodings for the two machines ZELQA boots on.

pub mod aarch64;
pub mod x86_64;

pub use aarch64::AArch64;
pub use x86_64::X86_64;
