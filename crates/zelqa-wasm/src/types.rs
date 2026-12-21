// SPDX-License-Identifier: Apache-2.0
//! WebAssembly value and function types.

use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
}

impl ValType {
    pub(crate) fn from_byte(b: u8) -> Option<Self> {
        match b {
            0x7f => Some(ValType::I32),
            0x7e => Some(ValType::I64),
            0x7d => Some(ValType::F32),
            0x7c => Some(ValType::F64),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ValType::I32 => "i32",
            ValType::I64 => "i64",
            ValType::F32 => "f32",
            ValType::F64 => "f64",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuncType {
    pub params: Vec<ValType>,
    pub results: Vec<ValType>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub min: u32,
    pub max: Option<u32>,
}

/// A runtime value. Floating-point values are stored as raw bits so NaNs
/// survive round trips without host-dependent payload changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    I32(u32),
    I64(u64),
    F32(u32),
    F64(u64),
}

impl Value {
    pub fn ty(self) -> ValType {
        match self {
            Value::I32(_) => ValType::I32,
            Value::I64(_) => ValType::I64,
            Value::F32(_) => ValType::F32,
            Value::F64(_) => ValType::F64,
        }
    }

    pub fn default_for(ty: ValType) -> Self {
        match ty {
            ValType::I32 => Value::I32(0),
            ValType::I64 => Value::I64(0),
            ValType::F32 => Value::F32(0),
            ValType::F64 => Value::F64(0),
        }
    }

    pub fn i32(v: u32) -> Self {
        Value::I32(v)
    }

    pub fn i64(v: u64) -> Self {
        Value::I64(v)
    }

    pub fn f32(v: f32) -> Self {
        Value::F32(v.to_bits())
    }

    pub fn f64(v: f64) -> Self {
        Value::F64(v.to_bits())
    }

    pub fn as_i32(self) -> Result<u32, crate::error::Trap> {
        match self {
            Value::I32(v) => Ok(v),
            _ => Err(crate::error::Trap::Unreachable),
        }
    }

    pub fn as_u64(self) -> Result<u64, crate::error::Trap> {
        match self {
            Value::I64(v) => Ok(v),
            Value::I32(v) => Ok(v as u64),
            _ => Err(crate::error::Trap::Unreachable),
        }
    }
}

/// A type or value from a spec-test expectation string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expect {
    Exact(Value),
    F32CanonicalNan,
    F32ArithmeticNan,
    F64CanonicalNan,
    F64ArithmeticNan,
}

impl Expect {
    pub fn matches(&self, got: Value) -> bool {
        match self {
            Expect::Exact(v) => *v == got,
            Expect::F32CanonicalNan => {
                matches!(got, Value::F32(b) if (b & 0x7fff_ffff) == 0x7fc0_0000)
            }
            Expect::F32ArithmeticNan => {
                matches!(got, Value::F32(b) if (b & 0x7f80_0000) == 0x7f80_0000 && (b & 0x0040_0000) != 0)
            }
            Expect::F64CanonicalNan => {
                matches!(got, Value::F64(b) if (b & 0x7fff_ffff_ffff_ffff) == 0x7ff8_0000_0000_0000)
            }
            Expect::F64ArithmeticNan => matches!(
                got,
                Value::F64(b)
                    if (b & 0x7ff0_0000_0000_0000) == 0x7ff0_0000_0000_0000
                        && (b & 0x0008_0000_0000_0000) != 0
            ),
        }
    }
}
