// SPDX-License-Identifier: Apache-2.0
//! Module and function-body validation for WebAssembly 1.0.

use alloc::vec;
use alloc::vec::Vec;

use crate::error::Error;
use crate::instr::{BlockType, Instr};
use crate::module::{ConstExpr, ExternalKind, ImportDesc, Module};
use crate::types::{FuncType, ValType};

fn invalid<T>(why: &'static str) -> Result<T, Error> {
    Err(Error::Invalid(why))
}

struct Context<'a> {
    module: &'a Module,
    func_types: Vec<u32>,
    global_types: Vec<(ValType, bool)>,
    tables: u32,
    memories: u32,
}

pub fn validate(module: &Module) -> Result<(), Error> {
    for ty in &module.types {
        if ty.results.len() > 1 {
            return invalid("invalid result arity");
        }
    }
    let mut func_types = Vec::new();
    let mut global_types = Vec::new();
    let mut imported_tables = 0u32;
    let mut imported_memories = 0u32;
    let mut imported_globals = 0u32;
    for import in &module.imports {
        match &import.desc {
            ImportDesc::Func(idx) => {
                if *idx as usize >= module.types.len() {
                    return invalid("unknown type");
                }
                func_types.push(*idx);
            }
            ImportDesc::Table(t) => {
                check_limits(&t.limits, false)?;
                imported_tables += 1;
            }
            ImportDesc::Memory(l) => {
                check_limits(l, true)?;
                imported_memories += 1;
            }
            ImportDesc::Global(g) => {
                global_types.push((g.ty, g.mutable));
                imported_globals += 1;
            }
        }
    }
    let imported_funcs = func_types.len() as u32;
    for idx in &module.func_types {
        if *idx as usize >= module.types.len() {
            return invalid("unknown type");
        }
        func_types.push(*idx);
    }
    for table in &module.tables {
        check_limits(&table.limits, false)?;
    }
    for memory in &module.memories {
        check_limits(memory, true)?;
    }
    for global in &module.globals {
        global_types.push((global.ty, global.mutable));
    }
    let tables = imported_tables + module.tables.len() as u32;
    let memories = imported_memories + module.memories.len() as u32;
    let funcs = func_types.len() as u32;
    if tables > 1 {
        return invalid("multiple tables");
    }
    if memories > 1 {
        return invalid("multiple memories");
    }
    if module.global_inits.len() != module.globals.len() {
        return invalid("global initializer count");
    }
    for (i, init) in module.global_inits.iter().enumerate() {
        let ty = const_expr_type(init, module, imported_globals, &global_types)?;
        if ty != module.globals[i].ty {
            return invalid("type mismatch in global initializer");
        }
    }
    for export in &module.exports {
        let ok = match export.kind {
            ExternalKind::Func => export.index < funcs,
            ExternalKind::Table => export.index < tables,
            ExternalKind::Memory => export.index < memories,
            ExternalKind::Global => (export.index as usize) < global_types.len(),
        };
        if !ok {
            return invalid("unknown export index");
        }
        if export.name.as_bytes().contains(&0) {
            return invalid("export name contains NUL");
        }
        for other in module.exports.iter() {
            if !core::ptr::eq(other, export) && other.name == export.name {
                return invalid("duplicate export name");
            }
        }
    }
    if let Some(start) = module.start {
        if start >= funcs {
            return invalid("unknown start function");
        }
        let ty = &module.types[func_types[start as usize] as usize];
        if !ty.params.is_empty() || !ty.results.is_empty() {
            return invalid("start function must have type [] -> []");
        }
    }
    for elem in &module.elems {
        if elem.table >= tables {
            return invalid("unknown table");
        }
        let ty = const_expr_type(&elem.offset, module, imported_globals, &global_types)?;
        if ty != ValType::I32 {
            return invalid("type mismatch in element offset");
        }
        for f in &elem.funcs {
            if *f >= funcs {
                return invalid("unknown function");
            }
        }
    }
    for data in &module.data {
        if data.memory >= memories {
            return invalid("unknown memory");
        }
        let ty = const_expr_type(&data.offset, module, imported_globals, &global_types)?;
        if ty != ValType::I32 {
            return invalid("type mismatch in data offset");
        }
    }
    if module.codes.len() != module.func_types.len() {
        return invalid("function and code section have inconsistent lengths");
    }
    let ctx = Context {
        module,
        func_types,
        global_types,
        tables,
        memories,
    };
    for (i, code) in module.codes.iter().enumerate() {
        let ty_index = module.func_types[i] as usize;
        let func_ty = &module.types[ty_index];
        let mut locals: Vec<ValType> = func_ty.params.clone();
        for (count, ty) in &code.locals {
            if locals.len() + *count as usize > 50_000 {
                return invalid("too many locals");
            }
            for _ in 0..*count {
                locals.push(*ty);
            }
        }
        validate_body(
            &ctx,
            func_ty,
            &locals,
            &code.body,
            i as u32 + imported_funcs,
        )?;
    }
    Ok(())
}

fn check_limits(limits: &crate::types::Limits, memory: bool) -> Result<(), Error> {
    if let Some(max) = limits.max
        && limits.min > max
    {
        return invalid("size minimum must not be greater than maximum");
    }
    if memory {
        const MAX_PAGES: u32 = 65536;
        if limits.min > MAX_PAGES || limits.max.is_some_and(|m| m > MAX_PAGES) {
            return invalid("memory size must be at most 65536 pages");
        }
    }
    Ok(())
}

fn const_expr_type(
    expr: &ConstExpr,
    module: &Module,
    imported_globals: u32,
    global_types: &[(ValType, bool)],
) -> Result<ValType, Error> {
    let _ = module;
    match expr {
        ConstExpr::I32(_) => Ok(ValType::I32),
        ConstExpr::I64(_) => Ok(ValType::I64),
        ConstExpr::F32(_) => Ok(ValType::F32),
        ConstExpr::F64(_) => Ok(ValType::F64),
        ConstExpr::GlobalGet(idx) => {
            if *idx >= imported_globals {
                return invalid("unknown global");
            }
            let (ty, mutable) = global_types[*idx as usize];
            if mutable {
                return invalid("constant expression required");
            }
            Ok(ty)
        }
        ConstExpr::Invalid => invalid("constant expression required"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrameKind {
    Func,
    Block,
    Loop,
    If,
}

struct Frame {
    kind: FrameKind,
    result: Option<ValType>,
    height: usize,
    unreachable: bool,
    has_else: bool,
}

struct BodyValidator<'a> {
    ctx: &'a Context<'a>,
    func_result: Option<ValType>,
    locals: &'a [ValType],
    frames: Vec<Frame>,
    stack: Vec<Option<ValType>>,
    finished: bool,
}

impl<'a> BodyValidator<'a> {
    fn pop(&mut self, expect: Option<ValType>) -> Result<Option<ValType>, Error> {
        let frame = self.frames.last().ok_or(Error::Invalid("control stack"))?;
        if self.stack.len() == frame.height {
            if frame.unreachable {
                return Ok(expect);
            }
            return invalid("type mismatch");
        }
        if self.stack.len() < frame.height {
            return invalid("type mismatch");
        }
        let got = self.stack.pop().unwrap_or(None);
        match (expect, got) {
            (Some(e), Some(g)) if e != g => invalid("type mismatch"),
            _ => Ok(got.or(expect)),
        }
    }

    fn pop_expect(&mut self, ty: ValType) -> Result<(), Error> {
        self.pop(Some(ty)).map(|_| ())
    }

    fn push(&mut self, ty: Option<ValType>) {
        self.stack.push(ty);
    }

    fn mark_unreachable(&mut self) {
        if let Some(frame) = self.frames.last_mut() {
            self.stack.truncate(frame.height);
            frame.unreachable = true;
        }
    }

    fn label_at(&self, depth: u32) -> Result<&Frame, Error> {
        let len = self.frames.len();
        if depth as usize >= len {
            return invalid("unknown label");
        }
        Ok(&self.frames[len - 1 - depth as usize])
    }

    fn label_type(&self, depth: u32) -> Result<Option<ValType>, Error> {
        let frame = self.label_at(depth)?;
        if frame.kind == FrameKind::Loop {
            Ok(None)
        } else {
            Ok(frame.result)
        }
    }

    fn check_frame_result(&mut self) -> Result<(), Error> {
        let result = self
            .frames
            .last()
            .ok_or(Error::Invalid("control stack"))?
            .result;
        let height = self.frames.last().map(|f| f.height).unwrap_or(0);
        if let Some(t) = result {
            self.pop_expect(t)?;
        }
        if self.stack.len() != height {
            return invalid("type mismatch");
        }
        self.stack.truncate(height);
        Ok(())
    }

    fn check_memarg(&self, align: u32, max: u32) -> Result<(), Error> {
        if self.ctx.memories == 0 {
            return invalid("unknown memory");
        }
        if align > max {
            return invalid("alignment must not be larger than natural");
        }
        Ok(())
    }

    fn run(&mut self, body: &[Instr]) -> Result<(), Error> {
        for (pc, instr) in body.iter().enumerate() {
            if self.finished {
                return invalid("instructions after function end");
            }
            match instr {
                Instr::Unreachable => self.mark_unreachable(),
                Instr::Nop => {}
                Instr::Block { ty, .. } => self.enter(FrameKind::Block, *ty),
                Instr::Loop { ty, .. } => self.enter(FrameKind::Loop, *ty),
                Instr::If { ty, .. } => {
                    self.pop_expect(ValType::I32)?;
                    self.enter(FrameKind::If, *ty);
                }
                Instr::Else => {
                    let top = self.frames.last().ok_or(Error::Invalid("control stack"))?;
                    if top.kind != FrameKind::If || top.has_else {
                        return invalid("else without matching if");
                    }
                    self.check_frame_result()?;
                    let top = self.frames.last_mut().unwrap();
                    top.unreachable = false;
                    top.has_else = true;
                }
                Instr::End => {
                    let kind = self.frames.last().map(|f| f.kind);
                    let result = self.frames.last().and_then(|f| f.result);
                    let has_else = self.frames.last().map(|f| f.has_else).unwrap_or(false);
                    if kind == Some(FrameKind::If) && !has_else && result.is_some() {
                        return invalid("if without else cannot have a result");
                    }
                    self.check_frame_result()?;
                    let frame = self.frames.pop().unwrap();
                    if frame.height == 0 && frame.kind == FrameKind::Func && self.frames.is_empty()
                    {
                        if !frame.unreachable {
                            // Stack was checked against the function result above.
                        }
                        self.finished = true;
                    } else if let Some(t) = frame.result {
                        self.push(Some(t));
                    }
                    let _ = (pc, frame);
                }
                Instr::Br(depth) => {
                    let ty = self.label_type(*depth)?;
                    if let Some(t) = ty {
                        self.pop_expect(t)?;
                    }
                    self.mark_unreachable();
                }
                Instr::BrIf(depth) => {
                    self.pop_expect(ValType::I32)?;
                    let ty = self.label_type(*depth)?;
                    if let Some(t) = ty {
                        self.pop_expect(t)?;
                        self.push(Some(t));
                    }
                }
                Instr::BrTable { targets, default } => {
                    self.pop_expect(ValType::I32)?;
                    let def_ty = self.label_type(*default)?;
                    for target in targets {
                        let ty = self.label_type(*target)?;
                        if ty != def_ty {
                            return invalid("type mismatch in br_table");
                        }
                    }
                    if let Some(t) = def_ty {
                        self.pop_expect(t)?;
                    }
                    self.mark_unreachable();
                }
                Instr::Return => {
                    if let Some(t) = self.func_result {
                        self.pop_expect(t)?;
                    }
                    self.mark_unreachable();
                }
                Instr::Call(idx) => {
                    let Some(ty_idx) = self.ctx.func_types.get(*idx as usize) else {
                        return invalid("unknown function");
                    };
                    let ty = &self.ctx.module.types[*ty_idx as usize];
                    self.apply_type(ty)?;
                }
                Instr::CallIndirect(type_idx) => {
                    if self.ctx.tables == 0 {
                        return invalid("unknown table");
                    }
                    let Some(ty) = self.ctx.module.types.get(*type_idx as usize) else {
                        return invalid("unknown type");
                    };
                    self.pop_expect(ValType::I32)?;
                    self.apply_type(ty)?;
                }
                Instr::Drop => {
                    self.pop(None)?;
                }
                Instr::Select => {
                    self.pop_expect(ValType::I32)?;
                    let a = self.pop(None)?;
                    let b = self.pop(None)?;
                    if let (Some(x), Some(y)) = (a, b)
                        && x != y
                    {
                        return invalid("type mismatch");
                    }
                    self.push(a.or(b));
                }
                Instr::LocalGet(idx) => {
                    let Some(ty) = self.locals.get(*idx as usize) else {
                        return invalid("unknown local");
                    };
                    self.push(Some(*ty));
                }
                Instr::LocalSet(idx) => {
                    let Some(ty) = self.locals.get(*idx as usize) else {
                        return invalid("unknown local");
                    };
                    self.pop_expect(*ty)?;
                }
                Instr::LocalTee(idx) => {
                    let Some(ty) = self.locals.get(*idx as usize) else {
                        return invalid("unknown local");
                    };
                    self.pop_expect(*ty)?;
                    self.push(Some(*ty));
                }
                Instr::GlobalGet(idx) => {
                    let Some((ty, _)) = self.ctx.global_types.get(*idx as usize) else {
                        return invalid("unknown global");
                    };
                    self.push(Some(*ty));
                }
                Instr::GlobalSet(idx) => {
                    let Some((ty, mutable)) = self.ctx.global_types.get(*idx as usize) else {
                        return invalid("unknown global");
                    };
                    if !*mutable {
                        return invalid("global is immutable");
                    }
                    self.pop_expect(*ty)?;
                }
                Instr::I32Load(m) => {
                    self.check_memarg(m.align, 2)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I32));
                }
                Instr::I64Load(m) => {
                    self.check_memarg(m.align, 3)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I64));
                }
                Instr::F32Load(m) => {
                    self.check_memarg(m.align, 2)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::F32));
                }
                Instr::F64Load(m) => {
                    self.check_memarg(m.align, 3)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::F64));
                }
                Instr::I32Load8S(m) | Instr::I32Load8U(m) => {
                    self.check_memarg(m.align, 0)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I32));
                }
                Instr::I32Load16S(m) | Instr::I32Load16U(m) => {
                    self.check_memarg(m.align, 1)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I32));
                }
                Instr::I64Load8S(m) | Instr::I64Load8U(m) => {
                    self.check_memarg(m.align, 0)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I64));
                }
                Instr::I64Load16S(m) | Instr::I64Load16U(m) => {
                    self.check_memarg(m.align, 1)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I64));
                }
                Instr::I64Load32S(m) | Instr::I64Load32U(m) => {
                    self.check_memarg(m.align, 2)?;
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I64));
                }
                Instr::I32Store(m) => self.store(m.align, 2, ValType::I32)?,
                Instr::I64Store(m) => self.store(m.align, 3, ValType::I64)?,
                Instr::F32Store(m) => self.store(m.align, 2, ValType::F32)?,
                Instr::F64Store(m) => self.store(m.align, 3, ValType::F64)?,
                Instr::I32Store8(m) => self.store(m.align, 0, ValType::I32)?,
                Instr::I32Store16(m) => self.store(m.align, 1, ValType::I32)?,
                Instr::I64Store8(m) => self.store(m.align, 0, ValType::I64)?,
                Instr::I64Store16(m) => self.store(m.align, 1, ValType::I64)?,
                Instr::I64Store32(m) => self.store(m.align, 2, ValType::I64)?,
                Instr::MemorySize => {
                    if self.ctx.memories == 0 {
                        return invalid("unknown memory");
                    }
                    self.push(Some(ValType::I32));
                }
                Instr::MemoryGrow => {
                    if self.ctx.memories == 0 {
                        return invalid("unknown memory");
                    }
                    self.pop_expect(ValType::I32)?;
                    self.push(Some(ValType::I32));
                }
                Instr::I32Const(_) => self.push(Some(ValType::I32)),
                Instr::I64Const(_) => self.push(Some(ValType::I64)),
                Instr::F32Const(_) => self.push(Some(ValType::F32)),
                Instr::F64Const(_) => self.push(Some(ValType::F64)),
                Instr::Num(op) => {
                    let (inputs, result) = op.signature();
                    for ty in inputs.iter().rev() {
                        self.pop_expect(*ty)?;
                    }
                    self.push(Some(result));
                }
            }
        }
        if !self.finished {
            return invalid("function body must end with end");
        }
        Ok(())
    }

    fn enter(&mut self, kind: FrameKind, ty: BlockType) {
        let height = self.stack.len();
        self.frames.push(Frame {
            kind,
            result: ty.result(),
            height,
            unreachable: false,
            has_else: false,
        });
    }

    fn apply_type(&mut self, ty: &FuncType) -> Result<(), Error> {
        for p in ty.params.iter().rev() {
            self.pop_expect(*p)?;
        }
        for r in &ty.results {
            self.push(Some(*r));
        }
        Ok(())
    }

    fn store(&mut self, align: u32, max: u32, ty: ValType) -> Result<(), Error> {
        self.check_memarg(align, max)?;
        self.pop_expect(ty)?;
        self.pop_expect(ValType::I32)?;
        Ok(())
    }
}

fn validate_body(
    ctx: &Context<'_>,
    func_ty: &FuncType,
    locals: &[ValType],
    body: &[Instr],
    _func_index: u32,
) -> Result<(), Error> {
    let result = func_ty.results.first().copied();
    let mut v = BodyValidator {
        ctx,
        func_result: result,
        locals,
        frames: vec![Frame {
            kind: FrameKind::Func,
            result,
            height: 0,
            unreachable: false,
            has_else: false,
        }],
        stack: Vec::new(),
        finished: false,
    };
    v.run(body)?;
    Ok(())
}
