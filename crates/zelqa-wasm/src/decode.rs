// SPDX-License-Identifier: Apache-2.0
//! Binary module decoder for WebAssembly 1.0.

use alloc::string::String;
use alloc::vec::Vec;

use crate::error::Error;
use crate::instr::{BlockType, Instr, MemArg, NumOp};
use crate::module::{
    Code, ConstExpr, DataSegment, ElemSegment, Export, ExternalKind, GlobalType, Import,
    ImportDesc, Module, TableType,
};
use crate::types::{FuncType, Limits, ValType};

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

fn malformed<T>(why: &'static str) -> Result<T, Error> {
    Err(Error::Malformed(why))
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn at_end(&self) -> bool {
        self.pos == self.data.len()
    }

    fn u8(&mut self) -> Result<u8, Error> {
        if self.pos >= self.data.len() {
            return malformed("unexpected end");
        }
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.remaining() < n {
            return malformed("unexpected end");
        }
        let out = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let mut result: u32 = 0;
        for i in 0..5 {
            let b = self.u8()?;
            if i == 4 && (b & 0xf0) != 0 {
                return malformed("integer too large");
            }
            result |= ((b & 0x7f) as u32) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(result);
            }
        }
        malformed("integer representation too long")
    }

    fn i32(&mut self) -> Result<i32, Error> {
        Ok(self.signed(32)? as i32)
    }

    fn i64(&mut self) -> Result<i64, Error> {
        self.signed(64)
    }

    fn signed(&mut self, bits: u32) -> Result<i64, Error> {
        let max_bytes = if bits == 32 { 5 } else { 10 };
        let mut result: i64 = 0;
        let mut shift = 0u32;
        for i in 0..max_bytes {
            let b = self.u8()?;
            if i == max_bytes - 1 {
                let sign_mask: u8 = if bits == 32 { 0x08 } else { 0x01 };
                let upper_mask: u8 = if bits == 32 { 0x70 } else { 0x7e };
                let upper = b & upper_mask;
                let expected = if b & sign_mask != 0 { upper_mask } else { 0 };
                if upper != expected {
                    return malformed("integer too large");
                }
            }
            result |= ((b & 0x7f) as i64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && (b & 0x40) != 0 {
                    result |= -1i64 << shift;
                }
                return Ok(result);
            }
        }
        malformed("integer representation too long")
    }

    fn f32_bits(&mut self) -> Result<u32, Error> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f64_bits(&mut self) -> Result<u64, Error> {
        let b = self.bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn name(&mut self) -> Result<String, Error> {
        let len = self.u32()? as usize;
        let bytes = self.bytes(len)?;
        if core::str::from_utf8(bytes).is_err() {
            return malformed("invalid UTF-8 encoding");
        }
        Ok(String::from(core::str::from_utf8(bytes).unwrap_or("")))
    }

    fn valtype(&mut self) -> Result<ValType, Error> {
        let b = self.u8()?;
        match ValType::from_byte(b) {
            Some(t) => Ok(t),
            None => malformed("invalid value type"),
        }
    }

    fn limits(&mut self) -> Result<Limits, Error> {
        let flags = self.u8()?;
        let min = self.u32()?;
        let max = match flags {
            0 => None,
            1 => Some(self.u32()?),
            _ => return malformed("invalid limits flags"),
        };
        Ok(Limits { min, max })
    }

    fn table_type(&mut self) -> Result<TableType, Error> {
        let elem = self.u8()?;
        if elem != 0x70 {
            return malformed("invalid element type");
        }
        Ok(TableType {
            limits: self.limits()?,
        })
    }

    fn global_type(&mut self) -> Result<GlobalType, Error> {
        let ty = self.valtype()?;
        let mutable = match self.u8()? {
            0 => false,
            1 => true,
            _ => return malformed("invalid mutability"),
        };
        Ok(GlobalType { ty, mutable })
    }

    fn const_expr(&mut self) -> Result<ConstExpr, Error> {
        let start = self.pos;
        let mut decoder = BodyDecoder {
            r: Reader::new(&self.data[start..]),
        };
        let instrs = decoder.body()?;
        self.pos = start + decoder.r.pos;
        if let [instr, Instr::End] = instrs.as_slice() {
            match instr {
                Instr::I32Const(v) => return Ok(ConstExpr::I32(*v)),
                Instr::I64Const(v) => return Ok(ConstExpr::I64(*v)),
                Instr::F32Const(v) => return Ok(ConstExpr::F32(*v)),
                Instr::F64Const(v) => return Ok(ConstExpr::F64(*v)),
                Instr::GlobalGet(v) => return Ok(ConstExpr::GlobalGet(*v)),
                _ => {}
            }
        }
        Ok(ConstExpr::Invalid)
    }
}

struct BodyDecoder<'a> {
    r: Reader<'a>,
}

#[derive(Clone, Copy)]
enum CtrlKind {
    Block,
    Loop,
    If { has_else: bool },
}

impl<'a> BodyDecoder<'a> {
    fn block_type(&mut self) -> Result<BlockType, Error> {
        let b = self.r.u8()?;
        if b == 0x40 {
            return Ok(BlockType::Empty);
        }
        match ValType::from_byte(b) {
            Some(t) => Ok(BlockType::Result(t)),
            None => Err(Error::Invalid("unsupported block type")),
        }
    }

    fn memarg(&mut self) -> Result<MemArg, Error> {
        let align = self.r.u32()?;
        let offset = self.r.u32()?;
        Ok(MemArg { align, offset })
    }

    fn body(&mut self) -> Result<Vec<Instr>, Error> {
        let mut out: Vec<Instr> = Vec::new();
        let mut ctrl: Vec<(usize, CtrlKind)> = Vec::new();
        loop {
            let op = self.r.u8()?;
            let idx = out.len() as u32;
            match op {
                0x00 => out.push(Instr::Unreachable),
                0x01 => out.push(Instr::Nop),
                0x02 => {
                    let ty = self.block_type()?;
                    ctrl.push((idx as usize, CtrlKind::Block));
                    out.push(Instr::Block { ty, end: 0 });
                }
                0x03 => {
                    let ty = self.block_type()?;
                    ctrl.push((idx as usize, CtrlKind::Loop));
                    out.push(Instr::Loop { ty, end: 0 });
                }
                0x04 => {
                    let ty = self.block_type()?;
                    ctrl.push((idx as usize, CtrlKind::If { has_else: false }));
                    out.push(Instr::If {
                        ty,
                        else_pc: None,
                        end: 0,
                    });
                }
                0x05 => {
                    let Some((start, kind)) = ctrl.last_mut() else {
                        return malformed("else without if");
                    };
                    match kind {
                        CtrlKind::If { has_else } => {
                            if *has_else {
                                return malformed("duplicate else");
                            }
                            *has_else = true;
                            if let Instr::If { else_pc, .. } = &mut out[*start] {
                                *else_pc = Some(idx);
                            }
                        }
                        _ => return malformed("else without if"),
                    }
                    out.push(Instr::Else);
                }
                0x0b => {
                    out.push(Instr::End);
                    match ctrl.pop() {
                        None => break,
                        Some((start, _)) => match &mut out[start] {
                            Instr::Block { end, .. }
                            | Instr::Loop { end, .. }
                            | Instr::If { end, .. } => *end = idx,
                            _ => return malformed("bad control stack"),
                        },
                    }
                }
                0x0c => out.push(Instr::Br(self.r.u32()?)),
                0x0d => out.push(Instr::BrIf(self.r.u32()?)),
                0x0e => {
                    let count = self.r.u32()? as usize;
                    let mut targets = Vec::new();
                    for _ in 0..count {
                        targets.push(self.r.u32()?);
                    }
                    let default = self.r.u32()?;
                    out.push(Instr::BrTable { targets, default });
                }
                0x0f => out.push(Instr::Return),
                0x10 => out.push(Instr::Call(self.r.u32()?)),
                0x11 => {
                    let ty = self.r.u32()?;
                    let table = self.r.u32()?;
                    if table != 0 {
                        return malformed("zero byte expected");
                    }
                    out.push(Instr::CallIndirect(ty));
                }
                0x1a => out.push(Instr::Drop),
                0x1b => out.push(Instr::Select),
                0x20 => out.push(Instr::LocalGet(self.r.u32()?)),
                0x21 => out.push(Instr::LocalSet(self.r.u32()?)),
                0x22 => out.push(Instr::LocalTee(self.r.u32()?)),
                0x23 => out.push(Instr::GlobalGet(self.r.u32()?)),
                0x24 => out.push(Instr::GlobalSet(self.r.u32()?)),
                0x28 => out.push(Instr::I32Load(self.memarg()?)),
                0x29 => out.push(Instr::I64Load(self.memarg()?)),
                0x2a => out.push(Instr::F32Load(self.memarg()?)),
                0x2b => out.push(Instr::F64Load(self.memarg()?)),
                0x2c => out.push(Instr::I32Load8S(self.memarg()?)),
                0x2d => out.push(Instr::I32Load8U(self.memarg()?)),
                0x2e => out.push(Instr::I32Load16S(self.memarg()?)),
                0x2f => out.push(Instr::I32Load16U(self.memarg()?)),
                0x30 => out.push(Instr::I64Load8S(self.memarg()?)),
                0x31 => out.push(Instr::I64Load8U(self.memarg()?)),
                0x32 => out.push(Instr::I64Load16S(self.memarg()?)),
                0x33 => out.push(Instr::I64Load16U(self.memarg()?)),
                0x34 => out.push(Instr::I64Load32S(self.memarg()?)),
                0x35 => out.push(Instr::I64Load32U(self.memarg()?)),
                0x36 => out.push(Instr::I32Store(self.memarg()?)),
                0x37 => out.push(Instr::I64Store(self.memarg()?)),
                0x38 => out.push(Instr::F32Store(self.memarg()?)),
                0x39 => out.push(Instr::F64Store(self.memarg()?)),
                0x3a => out.push(Instr::I32Store8(self.memarg()?)),
                0x3b => out.push(Instr::I32Store16(self.memarg()?)),
                0x3c => out.push(Instr::I64Store8(self.memarg()?)),
                0x3d => out.push(Instr::I64Store16(self.memarg()?)),
                0x3e => out.push(Instr::I64Store32(self.memarg()?)),
                0x3f => {
                    if self.r.u8()? != 0 {
                        return malformed("zero byte expected");
                    }
                    out.push(Instr::MemorySize);
                }
                0x40 => {
                    if self.r.u8()? != 0 {
                        return malformed("zero byte expected");
                    }
                    out.push(Instr::MemoryGrow);
                }
                0x41 => out.push(Instr::I32Const(self.r.i32()?)),
                0x42 => out.push(Instr::I64Const(self.r.i64()?)),
                0x43 => out.push(Instr::F32Const(self.r.f32_bits()?)),
                0x44 => out.push(Instr::F64Const(self.r.f64_bits()?)),
                0x45..=0xbf => {
                    let op = num_op(op).ok_or(Error::Malformed("illegal opcode"))?;
                    out.push(Instr::Num(op));
                }
                0xc0 => out.push(Instr::Num(NumOp::I32Extend8S)),
                0xc1 => out.push(Instr::Num(NumOp::I32Extend16S)),
                0xc2 => out.push(Instr::Num(NumOp::I64Extend8S)),
                0xc3 => out.push(Instr::Num(NumOp::I64Extend16S)),
                0xc4 => out.push(Instr::Num(NumOp::I64Extend32S)),
                _ => return malformed("illegal opcode"),
            }
        }
        Ok(out)
    }
}

fn num_op(op: u8) -> Option<NumOp> {
    use NumOp::*;
    Some(match op {
        0x45 => I32Eqz,
        0x46 => I32Eq,
        0x47 => I32Ne,
        0x48 => I32LtS,
        0x49 => I32LtU,
        0x4a => I32GtS,
        0x4b => I32GtU,
        0x4c => I32LeS,
        0x4d => I32LeU,
        0x4e => I32GeS,
        0x4f => I32GeU,
        0x50 => I64Eqz,
        0x51 => I64Eq,
        0x52 => I64Ne,
        0x53 => I64LtS,
        0x54 => I64LtU,
        0x55 => I64GtS,
        0x56 => I64GtU,
        0x57 => I64LeS,
        0x58 => I64LeU,
        0x59 => I64GeS,
        0x5a => I64GeU,
        0x5b => F32Eq,
        0x5c => F32Ne,
        0x5d => F32Lt,
        0x5e => F32Gt,
        0x5f => F32Le,
        0x60 => F32Ge,
        0x61 => F64Eq,
        0x62 => F64Ne,
        0x63 => F64Lt,
        0x64 => F64Gt,
        0x65 => F64Le,
        0x66 => F64Ge,
        0x67 => I32Clz,
        0x68 => I32Ctz,
        0x69 => I32Popcnt,
        0x6a => I32Add,
        0x6b => I32Sub,
        0x6c => I32Mul,
        0x6d => I32DivS,
        0x6e => I32DivU,
        0x6f => I32RemS,
        0x70 => I32RemU,
        0x71 => I32And,
        0x72 => I32Or,
        0x73 => I32Xor,
        0x74 => I32Shl,
        0x75 => I32ShrS,
        0x76 => I32ShrU,
        0x77 => I32Rotl,
        0x78 => I32Rotr,
        0x79 => I64Clz,
        0x7a => I64Ctz,
        0x7b => I64Popcnt,
        0x7c => I64Add,
        0x7d => I64Sub,
        0x7e => I64Mul,
        0x7f => I64DivS,
        0x80 => I64DivU,
        0x81 => I64RemS,
        0x82 => I64RemU,
        0x83 => I64And,
        0x84 => I64Or,
        0x85 => I64Xor,
        0x86 => I64Shl,
        0x87 => I64ShrS,
        0x88 => I64ShrU,
        0x89 => I64Rotl,
        0x8a => I64Rotr,
        0x8b => F32Abs,
        0x8c => F32Neg,
        0x8d => F32Ceil,
        0x8e => F32Floor,
        0x8f => F32Trunc,
        0x90 => F32Nearest,
        0x91 => F32Sqrt,
        0x92 => F32Add,
        0x93 => F32Sub,
        0x94 => F32Mul,
        0x95 => F32Div,
        0x96 => F32Min,
        0x97 => F32Max,
        0x98 => F32Copysign,
        0x99 => F64Abs,
        0x9a => F64Neg,
        0x9b => F64Ceil,
        0x9c => F64Floor,
        0x9d => F64Trunc,
        0x9e => F64Nearest,
        0x9f => F64Sqrt,
        0xa0 => F64Add,
        0xa1 => F64Sub,
        0xa2 => F64Mul,
        0xa3 => F64Div,
        0xa4 => F64Min,
        0xa5 => F64Max,
        0xa6 => F64Copysign,
        0xa7 => I32WrapI64,
        0xa8 => I32TruncF32S,
        0xa9 => I32TruncF32U,
        0xaa => I32TruncF64S,
        0xab => I32TruncF64U,
        0xac => I64ExtendI32S,
        0xad => I64ExtendI32U,
        0xae => I64TruncF32S,
        0xaf => I64TruncF32U,
        0xb0 => I64TruncF64S,
        0xb1 => I64TruncF64U,
        0xb2 => F32ConvertI32S,
        0xb3 => F32ConvertI32U,
        0xb4 => F32ConvertI64S,
        0xb5 => F32ConvertI64U,
        0xb6 => F32DemoteF64,
        0xb7 => F64ConvertI32S,
        0xb8 => F64ConvertI32U,
        0xb9 => F64ConvertI64S,
        0xba => F64ConvertI64U,
        0xbb => F64PromoteF32,
        0xbc => I32ReinterpretF32,
        0xbd => I64ReinterpretF64,
        0xbe => F32ReinterpretI32,
        0xbf => F64ReinterpretI64,
        _ => return None,
    })
}

pub fn decode(bytes: &[u8]) -> Result<Module, Error> {
    let mut r = Reader::new(bytes);
    if r.bytes(4)? != b"\0asm" {
        return malformed("magic header not detected");
    }
    if r.bytes(4)? != [1, 0, 0, 0] {
        return malformed("unknown binary version");
    }
    let mut m = Module {
        types: Vec::new(),
        imports: Vec::new(),
        func_types: Vec::new(),
        tables: Vec::new(),
        memories: Vec::new(),
        globals: Vec::new(),
        global_inits: Vec::new(),
        exports: Vec::new(),
        start: None,
        elems: Vec::new(),
        codes: Vec::new(),
        data: Vec::new(),
    };
    let mut last_id = 0u8;
    let mut seen_code = false;
    let mut seen_function = 0usize;
    while !r.at_end() {
        let id = r.u8()?;
        let size = r.u32()? as usize;
        if r.remaining() < size {
            return malformed("section extends past end");
        }
        let payload = r.bytes(size)?;
        if id == 0 {
            let mut custom = Reader::new(payload);
            let _name = custom.name()?;
            continue;
        }
        if id > 11 {
            return malformed("malformed section id");
        }
        if id <= last_id {
            return malformed("unexpected content after last section");
        }
        last_id = id;
        let mut s = Reader::new(payload);
        match id {
            1 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    if s.u8()? != 0x60 {
                        return malformed("integer representation too long");
                    }
                    let np = s.u32()? as usize;
                    let mut params = Vec::new();
                    for _ in 0..np {
                        params.push(s.valtype()?);
                    }
                    let nr = s.u32()? as usize;
                    let mut results = Vec::new();
                    for _ in 0..nr {
                        results.push(s.valtype()?);
                    }
                    m.types.push(FuncType { params, results });
                }
            }
            2 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    let module = s.name()?;
                    let name = s.name()?;
                    let kind = s.u8()?;
                    let desc = match kind {
                        0 => ImportDesc::Func(s.u32()?),
                        1 => ImportDesc::Table(s.table_type()?),
                        2 => ImportDesc::Memory(s.limits()?),
                        3 => ImportDesc::Global(s.global_type()?),
                        _ => return malformed("malformed import kind"),
                    };
                    m.imports.push(Import { module, name, desc });
                }
            }
            3 => {
                let count = s.u32()? as usize;
                seen_function = count;
                for _ in 0..count {
                    m.func_types.push(s.u32()?);
                }
            }
            4 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    m.tables.push(s.table_type()?);
                }
            }
            5 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    m.memories.push(s.limits()?);
                }
            }
            6 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    let global = s.global_type()?;
                    let init = s.const_expr()?;
                    m.globals.push(global);
                    m.global_inits.push(init);
                }
            }
            7 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    let name = s.name()?;
                    let kind = match s.u8()? {
                        0 => ExternalKind::Func,
                        1 => ExternalKind::Table,
                        2 => ExternalKind::Memory,
                        3 => ExternalKind::Global,
                        _ => return malformed("malformed export kind"),
                    };
                    let index = s.u32()?;
                    m.exports.push(Export { name, kind, index });
                }
            }
            8 => {
                m.start = Some(s.u32()?);
            }
            9 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    let table = s.u32()?;
                    if table != 0 {
                        return malformed("zero byte expected");
                    }
                    let offset = s.const_expr()?;
                    let n = s.u32()? as usize;
                    let mut funcs = Vec::new();
                    for _ in 0..n {
                        funcs.push(s.u32()?);
                    }
                    m.elems.push(ElemSegment {
                        table,
                        offset,
                        funcs,
                    });
                }
            }
            10 => {
                seen_code = true;
                let count = s.u32()? as usize;
                if count != seen_function {
                    return malformed("function and code section have inconsistent lengths");
                }
                for _ in 0..count {
                    let body_len = s.u32()? as usize;
                    let body_bytes = s.bytes(body_len)?;
                    let mut br = Reader::new(body_bytes);
                    let local_groups = br.u32()? as usize;
                    let mut locals = Vec::new();
                    let mut total: u32 = 0;
                    for _ in 0..local_groups {
                        let n = br.u32()?;
                        let ty = br.valtype()?;
                        total = total
                            .checked_add(n)
                            .ok_or(Error::Malformed("too many locals"))?;
                        if total > 1_000_000 {
                            return malformed("too many locals");
                        }
                        locals.push((n, ty));
                    }
                    let rest = &body_bytes[br.pos..];
                    let mut decoder = BodyDecoder {
                        r: Reader::new(rest),
                    };
                    let body = decoder.body()?;
                    if !decoder.r.at_end() {
                        return malformed("trailing bytes in function body");
                    }
                    m.codes.push(Code { locals, body });
                }
            }
            11 => {
                let count = s.u32()? as usize;
                for _ in 0..count {
                    let memory = s.u32()?;
                    if memory != 0 {
                        return malformed("zero byte expected");
                    }
                    let offset = s.const_expr()?;
                    let len = s.u32()? as usize;
                    let bytes = s.bytes(len)?.to_vec();
                    m.data.push(DataSegment {
                        memory,
                        offset,
                        bytes,
                    });
                }
            }
            _ => return malformed("malformed section id"),
        }
        if !s.at_end() {
            return malformed("section size mismatch");
        }
    }
    if !m.func_types.is_empty() && !seen_code {
        return malformed("function and code section have inconsistent lengths");
    }
    Ok(m)
}
