// SPDX-License-Identifier: Apache-2.0
//! AML data values (ACPI 6.5, 20.2.3) and object references (ACPI 6.5, 19.6.5).

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::namespace::{ParsedName, Path};

/// A reference produced by `RefOf`, `Index` or `CondRefOf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference {
    /// A named object in the namespace or in a method's local name table.
    Name(Path),
    /// A control method local (`Local0`..`Local7`).
    Local(u8),
    /// A control method argument (`Arg0`..`Arg6`).
    Arg(u8),
    /// An element of a Buffer, String or Package value.
    Index(Box<Value>, usize),
    /// A value with no location behind it.
    Value(Box<Value>),
    /// A name written in a package before the object existed (a forward reference);
    /// `scope` is where the name was written and `name` is the NameString to resolve.
    Unresolved { scope: Path, name: ParsedName },
}

/// An evaluated AML value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// A declared object with no value yet.
    Uninitialized,
    Integer(u64),
    /// ASCII bytes without the terminating NUL.
    String(Vec<u8>),
    Buffer(Vec<u8>),
    Package(Vec<Value>),
    Reference(Reference),
}

impl Value {
    /// The integer value, when this is an `Integer`.
    pub fn as_integer(&self) -> Option<u64> {
        match self {
            Value::Integer(v) => Some(*v),
            _ => None,
        }
    }

    /// The bytes of a `Buffer` or `String`.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Value::Buffer(b) | Value::String(b) => Some(b),
            _ => None,
        }
    }

    /// The elements of a `Package`.
    pub fn as_package(&self) -> Option<&[Value]> {
        match self {
            Value::Package(p) => Some(p),
            _ => None,
        }
    }

    /// The ACPI object type code of this value (ACPI 6.5, 19.6.96).
    pub fn type_code(&self) -> u8 {
        match self {
            Value::Uninitialized => 0,
            Value::Integer(_) => 1,
            Value::String(_) => 2,
            Value::Buffer(_) => 3,
            Value::Package(_) => 4,
            Value::Reference(_) => 0,
        }
    }
}
