// SPDX-License-Identifier: Apache-2.0
//! Errors: malformed binaries, validation failures and runtime traps.

use core::fmt;

/// WebAssembly runtime traps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    Unreachable,
    MemoryOutOfBounds,
    TableOutOfBounds,
    IntegerDivideByZero,
    IntegerOverflow,
    InvalidConversionToInteger,
    IndirectCallTypeMismatch,
    UndefinedElement,
    UninitializedElement,
    CallStackExhausted,
    /// WASI `proc_exit`; not an error when a host catches it.
    Exit(u32),
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trap::Unreachable => f.write_str("unreachable"),
            Trap::MemoryOutOfBounds => f.write_str("out of bounds memory access"),
            Trap::TableOutOfBounds => f.write_str("out of bounds table access"),
            Trap::IntegerDivideByZero => f.write_str("integer divide by zero"),
            Trap::IntegerOverflow => f.write_str("integer overflow"),
            Trap::InvalidConversionToInteger => f.write_str("invalid conversion to integer"),
            Trap::IndirectCallTypeMismatch => f.write_str("indirect call type mismatch"),
            Trap::UndefinedElement => f.write_str("undefined element"),
            Trap::UninitializedElement => f.write_str("uninitialized element"),
            Trap::CallStackExhausted => f.write_str("call stack exhausted"),
            Trap::Exit(code) => write!(f, "exit {code}"),
        }
    }
}

/// A module, validation or execution error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Malformed(&'static str),
    Invalid(&'static str),
    Trap(Trap),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Malformed(why) => write!(f, "malformed module: {why}"),
            Error::Invalid(why) => write!(f, "invalid module: {why}"),
            Error::Trap(t) => write!(f, "trap: {t}"),
        }
    }
}

impl From<Trap> for Error {
    fn from(t: Trap) -> Self {
        Error::Trap(t)
    }
}
