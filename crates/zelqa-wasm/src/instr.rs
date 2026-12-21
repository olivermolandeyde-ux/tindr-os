// SPDX-License-Identifier: Apache-2.0
//! Decoded WebAssembly instructions and block types.

use alloc::vec::Vec;

use crate::types::ValType;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockType {
    Empty,
    Result(ValType),
}

impl BlockType {
    pub fn result(self) -> Option<ValType> {
        match self {
            BlockType::Empty => None,
            BlockType::Result(t) => Some(t),
        }
    }

    pub fn arity(self) -> usize {
        match self {
            BlockType::Empty => 0,
            BlockType::Result(_) => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemArg {
    pub align: u32,
    pub offset: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumOp {
    I32Eqz,
    I32Eq,
    I32Ne,
    I32LtS,
    I32LtU,
    I32GtS,
    I32GtU,
    I32LeS,
    I32LeU,
    I32GeS,
    I32GeU,
    I64Eqz,
    I64Eq,
    I64Ne,
    I64LtS,
    I64LtU,
    I64GtS,
    I64GtU,
    I64LeS,
    I64LeU,
    I64GeS,
    I64GeU,
    F32Eq,
    F32Ne,
    F32Lt,
    F32Gt,
    F32Le,
    F32Ge,
    F64Eq,
    F64Ne,
    F64Lt,
    F64Gt,
    F64Le,
    F64Ge,
    I32Clz,
    I32Ctz,
    I32Popcnt,
    I32Add,
    I32Sub,
    I32Mul,
    I32DivS,
    I32DivU,
    I32RemS,
    I32RemU,
    I32And,
    I32Or,
    I32Xor,
    I32Shl,
    I32ShrS,
    I32ShrU,
    I32Rotl,
    I32Rotr,
    I64Clz,
    I64Ctz,
    I64Popcnt,
    I64Add,
    I64Sub,
    I64Mul,
    I64DivS,
    I64DivU,
    I64RemS,
    I64RemU,
    I64And,
    I64Or,
    I64Xor,
    I64Shl,
    I64ShrS,
    I64ShrU,
    I64Rotl,
    I64Rotr,
    F32Abs,
    F32Neg,
    F32Ceil,
    F32Floor,
    F32Trunc,
    F32Nearest,
    F32Sqrt,
    F32Add,
    F32Sub,
    F32Mul,
    F32Div,
    F32Min,
    F32Max,
    F32Copysign,
    F64Abs,
    F64Neg,
    F64Ceil,
    F64Floor,
    F64Trunc,
    F64Nearest,
    F64Sqrt,
    F64Add,
    F64Sub,
    F64Mul,
    F64Div,
    F64Min,
    F64Max,
    F64Copysign,
    I32WrapI64,
    I32TruncF32S,
    I32TruncF32U,
    I32TruncF64S,
    I32TruncF64U,
    I64ExtendI32S,
    I64ExtendI32U,
    I64TruncF32S,
    I64TruncF32U,
    I64TruncF64S,
    I64TruncF64U,
    F32ConvertI32S,
    F32ConvertI32U,
    F32ConvertI64S,
    F32ConvertI64U,
    F32DemoteF64,
    F64ConvertI32S,
    F64ConvertI32U,
    F64ConvertI64S,
    F64ConvertI64U,
    F64PromoteF32,
    I32ReinterpretF32,
    I64ReinterpretF64,
    F32ReinterpretI32,
    F64ReinterpretI64,
    I32Extend8S,
    I32Extend16S,
    I64Extend8S,
    I64Extend16S,
    I64Extend32S,
}

impl NumOp {
    /// `(input types consumed, output type produced)` in stack order.
    pub fn signature(self) -> (&'static [ValType], ValType) {
        use NumOp::*;
        use ValType::*;
        const I_I: &[ValType] = &[I32];
        const I_I_I: &[ValType] = &[I32, I32];
        const L_L: &[ValType] = &[I64];
        const L_L_L: &[ValType] = &[I64, I64];
        const F_F: &[ValType] = &[F32];
        const F_F_F: &[ValType] = &[F32, F32];
        const D_D: &[ValType] = &[F64];
        const D_D_D: &[ValType] = &[F64, F64];
        match self {
            I32Eqz => (I_I, I32),
            I32Eq | I32Ne | I32LtS | I32LtU | I32GtS | I32GtU | I32LeS | I32LeU | I32GeS
            | I32GeU => (I_I_I, I32),
            I64Eqz => (L_L, I32),
            I64Eq | I64Ne | I64LtS | I64LtU | I64GtS | I64GtU | I64LeS | I64LeU | I64GeS
            | I64GeU => (L_L_L, I32),
            F32Eq | F32Ne | F32Lt | F32Gt | F32Le | F32Ge => (F_F_F, I32),
            F64Eq | F64Ne | F64Lt | F64Gt | F64Le | F64Ge => (D_D_D, I32),
            I32Clz | I32Ctz | I32Popcnt | I32Extend8S | I32Extend16S => (I_I, I32),
            I32Add | I32Sub | I32Mul | I32DivS | I32DivU | I32RemS | I32RemU | I32And | I32Or
            | I32Xor | I32Shl | I32ShrS | I32ShrU | I32Rotl | I32Rotr => (I_I_I, I32),
            I64Clz | I64Ctz | I64Popcnt | I64Extend8S | I64Extend16S | I64Extend32S => (L_L, I64),
            I64Add | I64Sub | I64Mul | I64DivS | I64DivU | I64RemS | I64RemU | I64And | I64Or
            | I64Xor | I64Shl | I64ShrS | I64ShrU | I64Rotl | I64Rotr => (L_L_L, I64),
            F32Abs | F32Neg | F32Ceil | F32Floor | F32Trunc | F32Nearest | F32Sqrt => (F_F, F32),
            F32Add | F32Sub | F32Mul | F32Div | F32Min | F32Max | F32Copysign => (F_F_F, F32),
            F64Abs | F64Neg | F64Ceil | F64Floor | F64Trunc | F64Nearest | F64Sqrt => (D_D, F64),
            F64Add | F64Sub | F64Mul | F64Div | F64Min | F64Max | F64Copysign => (D_D_D, F64),
            I32WrapI64 => (L_L, I32),
            I32TruncF32S | I32TruncF32U => (F_F, I32),
            I32TruncF64S | I32TruncF64U => (D_D, I32),
            I64ExtendI32S | I64ExtendI32U => (I_I, I64),
            I64TruncF32S | I64TruncF32U => (F_F, I64),
            I64TruncF64S | I64TruncF64U => (D_D, I64),
            F32ConvertI32S | F32ConvertI32U | F32ReinterpretI32 => (I_I, F32),
            F32ConvertI64S | F32ConvertI64U => (L_L, F32),
            F32DemoteF64 => (D_D, F32),
            F64ConvertI32S | F64ConvertI32U => (I_I, F64),
            F64ConvertI64S | F64ConvertI64U | F64ReinterpretI64 => (L_L, F64),
            F64PromoteF32 => (F_F, F64),
            I32ReinterpretF32 => (F_F, I32),
            I64ReinterpretF64 => (D_D, I64),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Instr {
    Unreachable,
    Nop,
    Block {
        ty: BlockType,
        end: u32,
    },
    Loop {
        ty: BlockType,
        end: u32,
    },
    If {
        ty: BlockType,
        else_pc: Option<u32>,
        end: u32,
    },
    Else,
    End,
    Br(u32),
    BrIf(u32),
    BrTable {
        targets: Vec<u32>,
        default: u32,
    },
    Return,
    Call(u32),
    CallIndirect(u32),
    Drop,
    Select,
    LocalGet(u32),
    LocalSet(u32),
    LocalTee(u32),
    GlobalGet(u32),
    GlobalSet(u32),
    I32Load(MemArg),
    I64Load(MemArg),
    F32Load(MemArg),
    F64Load(MemArg),
    I32Load8S(MemArg),
    I32Load8U(MemArg),
    I32Load16S(MemArg),
    I32Load16U(MemArg),
    I64Load8S(MemArg),
    I64Load8U(MemArg),
    I64Load16S(MemArg),
    I64Load16U(MemArg),
    I64Load32S(MemArg),
    I64Load32U(MemArg),
    I32Store(MemArg),
    I64Store(MemArg),
    F32Store(MemArg),
    F64Store(MemArg),
    I32Store8(MemArg),
    I32Store16(MemArg),
    I64Store8(MemArg),
    I64Store16(MemArg),
    I64Store32(MemArg),
    MemorySize,
    MemoryGrow,
    I32Const(i32),
    I64Const(i64),
    F32Const(u32),
    F64Const(u64),
    Num(NumOp),
}
