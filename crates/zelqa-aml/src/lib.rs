// SPDX-License-Identifier: Apache-2.0
//! ACPI Machine Language: parser, namespace and method evaluator (ACPI 6.5, chapters 19
//! and 20).
//!
//! [`Namespace::load`] parses the AML of a Definition Block (the DSDT or an SSDT, the bytes
//! after the 36-byte SDT header) into a tree of named objects: devices, scopes, names,
//! methods, operation regions and fields. [`Namespace::evaluate`] reads a named value or runs
//! a control method and returns its [`Value`].
//!
//! Every byte read is bounds checked, and each evaluation runs with hard limits on steps,
//! call depth, loop iterations, nesting and data size ([`Limits`]), so broken or hostile AML
//! returns an [`Error`] and never panics, loops forever or allocates without bound. The host
//! tests fuzz both loading and evaluation.
#![no_std]

extern crate alloc;

#[cfg(test)]
extern crate std;

mod codec;
mod eval;
mod namespace;
mod value;

#[cfg(test)]
mod tests;

pub use codec::Cursor;
pub use eval::{Limits, NoIo, Reading, RegionIo};
pub use namespace::{
    FieldLocation, Method, NameSeg, Namespace, Node, Object, OperationRegion, ParsedName, Path,
};
pub use value::{Reference, Value};

/// Why an AML stream or an evaluation was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The stream ended in the middle of an object.
    Truncated,
    /// A package length is smaller than its own encoding or past the end of the stream.
    BadPkgLength,
    /// A name string or name segment is not valid AML.
    BadName,
    /// An opcode is not valid in this position or is not supported.
    BadOpcode(u8),
    /// A target is not a writable object.
    BadTarget,
    /// An operation got a value of the wrong type.
    Type,
    /// A referenced object does not exist.
    NotFound,
    /// An index, field or shift is outside the object.
    OutOfRange,
    /// Division or modulo by zero.
    DivideByZero,
    /// A buffer, string or package would grow beyond its limit.
    TooLarge,
    /// The step limit was reached (a runaway method or loop).
    StepLimit,
    /// The call depth limit was reached (recursion).
    CallDepth,
    /// The loop iteration limit was reached.
    LoopLimit,
    /// The package nesting limit was reached.
    TooDeep,
    /// A construct that is recognised but not evaluated here.
    Unsupported(u16),
    /// The method executed `Fatal`.
    Fatal,
}

/// Decodes an EISA id stored as a 32-bit integer (ACPI 6.5, 19.6.38) to its seven-character
/// compressed form, for example `PNP0A08`.
pub fn eisa_id(value: u32) -> [u8; 7] {
    let b = value.to_le_bytes();
    let c0 = ((b[0] >> 2) & 0x1f) + b'@';
    let c1 = (((b[0] & 0x03) << 3) | (b[1] >> 5)) + b'@';
    let c2 = (b[1] & 0x1f) + b'@';
    let hex = b"0123456789ABCDEF";
    [
        c0,
        c1,
        c2,
        hex[usize::from(b[2] >> 4)],
        hex[usize::from(b[2] & 0x0f)],
        hex[usize::from(b[3] >> 4)],
        hex[usize::from(b[3] & 0x0f)],
    ]
}
