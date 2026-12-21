// SPDX-License-Identifier: Apache-2.0
//! Module structures shared by decoding, validation and execution.

use alloc::string::String;
use alloc::vec::Vec;

use crate::error::Error;
use crate::instr::Instr;
use crate::types::{FuncType, Limits, ValType};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalKind {
    Func,
    Table,
    Memory,
    Global,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableType {
    pub limits: Limits,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalType {
    pub ty: ValType,
    pub mutable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportDesc {
    Func(u32),
    Table(TableType),
    Memory(Limits),
    Global(GlobalType),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub module: String,
    pub name: String,
    pub desc: ImportDesc,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub kind: ExternalKind,
    pub index: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstExpr {
    I32(i32),
    I64(i64),
    F32(u32),
    F64(u64),
    GlobalGet(u32),
    /// A syntactically valid initializer that is not a constant expression.
    Invalid,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ElemSegment {
    pub table: u32,
    pub offset: ConstExpr,
    pub funcs: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub locals: Vec<(u32, ValType)>,
    pub body: Vec<Instr>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DataSegment {
    pub memory: u32,
    pub offset: ConstExpr,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Module {
    pub types: Vec<FuncType>,
    pub imports: Vec<Import>,
    pub func_types: Vec<u32>,
    pub tables: Vec<TableType>,
    pub memories: Vec<Limits>,
    pub globals: Vec<GlobalType>,
    pub global_inits: Vec<ConstExpr>,
    pub exports: Vec<Export>,
    pub start: Option<u32>,
    pub elems: Vec<ElemSegment>,
    pub codes: Vec<Code>,
    pub data: Vec<DataSegment>,
}

impl Module {
    /// Decodes and validates a binary module.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let module = crate::decode::decode(bytes)?;
        crate::validate::validate(&module)?;
        Ok(module)
    }
}
