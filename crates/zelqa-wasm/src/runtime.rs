// SPDX-License-Identifier: Apache-2.0
//! WebAssembly instance state and interpreter.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::error::{Error, Trap};
use crate::instr::{Instr, MemArg, NumOp};
use crate::module::{ConstExpr, ExternalKind, ImportDesc, Module};
use crate::types::{FuncType, Value};

/// A host function bound to an import name.
#[derive(Clone, Copy, Debug)]
pub struct HostFunc {
    pub module: &'static str,
    pub name: &'static str,
    pub index: usize,
}

/// Host callbacks invoked for imported functions.
pub trait Host {
    fn call(&mut self, func: usize, args: &[Value], memory: &mut [u8]) -> Result<Vec<Value>, Trap>;
}

/// A host that traps on every imported call.
#[derive(Clone, Copy, Debug)]
pub struct NoHost;

impl Host for NoHost {
    fn call(&mut self, _: usize, _: &[Value], _: &mut [u8]) -> Result<Vec<Value>, Trap> {
        Err(Trap::Unreachable)
    }
}

const PAGE_SIZE: usize = 65_536;
const MAX_PAGES: u32 = 65_536;
const MAX_DEPTH: u32 = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelKind {
    Func,
    Block,
    Loop,
    If,
}

#[derive(Clone, Copy)]
struct Label {
    kind: LabelKind,
    start: usize,
    end: usize,
    height: usize,
    arity: usize,
}

/// An instantiated module: linear memory, table, globals and its code.
pub struct Instance {
    module: Module,
    func_types: Vec<u32>,
    imports: Vec<usize>,
    memory: Vec<u8>,
    mem_pages: u32,
    mem_max: Option<u32>,
    table: Vec<Option<u32>>,
    globals: Vec<Value>,
    start: Option<u32>,
}

impl core::fmt::Debug for Instance {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Instance")
            .field("memory_pages", &self.mem_pages)
            .field("table_len", &self.table.len())
            .field("globals", &self.globals.len())
            .finish()
    }
}

impl Instance {
    pub fn instantiate(
        module: Module,
        host_funcs: &[HostFunc],
        host: &mut dyn Host,
    ) -> Result<Self, Error> {
        let mut func_types = Vec::new();
        let mut imports = Vec::new();
        let mut globals = Vec::new();
        let mut imported_memory: Option<crate::types::Limits> = None;
        let mut imported_table: Option<crate::types::Limits> = None;
        for import in &module.imports {
            match &import.desc {
                ImportDesc::Func(idx) => {
                    let found = host_funcs
                        .iter()
                        .find(|h| h.module == import.module && h.name == import.name)
                        .ok_or(Error::Invalid("missing host import"))?;
                    func_types.push(*idx);
                    imports.push(found.index);
                }
                ImportDesc::Memory(limits) => {
                    if imported_memory.is_some() {
                        return Err(Error::Invalid("multiple memories"));
                    }
                    // The standard test host provides `spectest.memory` with
                    // one initial page and a maximum of two pages.
                    imported_memory =
                        Some(if import.module == "spectest" && import.name == "memory" {
                            crate::types::Limits {
                                min: 1,
                                max: Some(2),
                            }
                        } else {
                            *limits
                        });
                }
                ImportDesc::Table(t) => {
                    if imported_table.is_some() {
                        return Err(Error::Invalid("multiple tables"));
                    }
                    imported_table = Some(t.limits);
                }
                ImportDesc::Global(g) => {
                    globals.push(Value::default_for(g.ty));
                }
            }
        }
        func_types.extend_from_slice(&module.func_types);

        for init in &module.global_inits {
            let value = eval_const(init, &globals)?;
            globals.push(value);
        }
        let mut memory = Vec::new();
        let mut mem_pages = 0u32;
        let memory_limits = imported_memory.or_else(|| module.memories.first().copied());
        let mem_max = memory_limits.and_then(|m| m.max);
        if let Some(mem) = memory_limits {
            let bytes = (mem.min as usize)
                .checked_mul(PAGE_SIZE)
                .ok_or(Error::Invalid("memory too large"))?;
            memory
                .try_reserve_exact(bytes)
                .map_err(|_| Error::Trap(Trap::MemoryOutOfBounds))?;
            memory.resize(bytes, 0);
            mem_pages = mem.min;
        }
        let mut table = Vec::new();
        let table_limits = imported_table.or_else(|| module.tables.first().map(|t| t.limits));
        if let Some(t) = table_limits {
            table
                .try_reserve_exact(t.min as usize)
                .map_err(|_| Error::Trap(Trap::TableOutOfBounds))?;
            table.resize(t.min as usize, None);
        }
        for elem in &module.elems {
            let offset = eval_const(&elem.offset, &globals)?.as_i32()? as usize;
            let end = offset
                .checked_add(elem.funcs.len())
                .ok_or(Error::Trap(Trap::TableOutOfBounds))?;
            if elem.table != 0 || end > table.len() {
                return Err(Error::Trap(Trap::TableOutOfBounds));
            }
            for (i, f) in elem.funcs.iter().enumerate() {
                table[offset + i] = Some(*f);
            }
        }
        for data in &module.data {
            let offset = eval_const(&data.offset, &globals)?.as_i32()? as usize;
            let end = offset
                .checked_add(data.bytes.len())
                .ok_or(Error::Trap(Trap::MemoryOutOfBounds))?;
            if data.memory != 0 || end > memory.len() {
                return Err(Error::Trap(Trap::MemoryOutOfBounds));
            }
            memory[offset..end].copy_from_slice(&data.bytes);
        }
        let mut inst = Instance {
            module,
            func_types,
            imports,
            memory,
            mem_pages,
            mem_max,
            table,
            globals,
            start: None,
        };
        inst.start = inst.module.start;
        if let Some(start) = inst.start {
            inst.call_func(start, &[], host, 0)?;
        }
        Ok(inst)
    }

    pub fn memory(&self) -> &[u8] {
        &self.memory
    }

    pub fn memory_mut(&mut self) -> &mut [u8] {
        &mut self.memory
    }

    pub fn memory_pages(&self) -> u32 {
        self.mem_pages
    }

    pub fn globals(&self) -> &[Value] {
        &self.globals
    }

    pub fn export_func(&self, name: &str) -> Option<u32> {
        self.module
            .exports
            .iter()
            .find(|e| e.kind == ExternalKind::Func && e.name == name)
            .map(|e| e.index)
    }

    pub fn export_global(&self, name: &str) -> Option<Value> {
        let idx = self
            .module
            .exports
            .iter()
            .find(|e| e.kind == ExternalKind::Global && e.name == name)?
            .index as usize;
        self.globals.get(idx).copied()
    }

    pub fn export_names(&self) -> Vec<String> {
        self.module.exports.iter().map(|e| e.name.clone()).collect()
    }

    pub fn invoke_export(
        &mut self,
        name: &str,
        args: &[Value],
        host: &mut dyn Host,
    ) -> Result<Vec<Value>, Error> {
        let Some(idx) = self.export_func(name) else {
            return Err(Error::Invalid("unknown export"));
        };
        self.call_func(idx, args, host, 0)
    }

    pub fn invoke_func(
        &mut self,
        func: u32,
        args: &[Value],
        host: &mut dyn Host,
    ) -> Result<Vec<Value>, Error> {
        self.call_func(func, args, host, 0)
    }

    fn type_of(&self, func: u32) -> Result<FuncType, Trap> {
        let type_idx = self
            .func_types
            .get(func as usize)
            .copied()
            .ok_or(Trap::Unreachable)?;
        self.module
            .types
            .get(type_idx as usize)
            .cloned()
            .ok_or(Trap::Unreachable)
    }

    fn call_func(
        &mut self,
        func: u32,
        args: &[Value],
        host: &mut dyn Host,
        depth: u32,
    ) -> Result<Vec<Value>, Error> {
        if depth >= MAX_DEPTH {
            return Err(Error::Trap(Trap::CallStackExhausted));
        }
        let imported = self.imports.len() as u32;
        if func < imported {
            let host_index = self.imports[func as usize];
            let ty = self.type_of(func)?;
            if args.len() != ty.params.len() {
                return Err(Error::Trap(Trap::Unreachable));
            }
            let results = host.call(host_index, args, &mut self.memory)?;
            return Ok(results);
        }
        let defined = (func - imported) as usize;
        let code = self
            .module
            .codes
            .get(defined)
            .cloned()
            .ok_or(Error::Trap(Trap::Unreachable))?;
        let ty = self.type_of(func)?;
        let result_arity = ty.results.len();
        let mut locals = Vec::new();
        locals.extend_from_slice(args);
        for (count, lty) in &code.locals {
            for _ in 0..*count {
                locals.push(Value::default_for(*lty));
            }
        }
        let mut stack: Vec<Value> = Vec::new();
        let end = code.body.len().saturating_sub(1);
        let mut ctrl = vec![Label {
            kind: LabelKind::Func,
            start: 0,
            end,
            height: 0,
            arity: result_arity,
        }];
        let mut pc = 0usize;
        while pc < code.body.len() {
            let instr = &code.body[pc];
            match instr {
                Instr::Unreachable => return Err(Error::Trap(Trap::Unreachable)),
                Instr::Nop => pc += 1,
                Instr::Block { ty, end } => {
                    ctrl.push(Label {
                        kind: LabelKind::Block,
                        start: pc + 1,
                        end: *end as usize,
                        height: stack.len(),
                        arity: ty.arity(),
                    });
                    pc += 1;
                }
                Instr::Loop { ty, end } => {
                    ctrl.push(Label {
                        kind: LabelKind::Loop,
                        start: pc + 1,
                        end: *end as usize,
                        height: stack.len(),
                        arity: 0,
                    });
                    let _ = ty;
                    pc += 1;
                }
                Instr::If { ty, else_pc, end } => {
                    let cond = pop_i32(&mut stack)?;
                    if cond != 0 {
                        ctrl.push(Label {
                            kind: LabelKind::If,
                            start: pc + 1,
                            end: *end as usize,
                            height: stack.len(),
                            arity: ty.arity(),
                        });
                        pc += 1;
                    } else if let Some(e) = else_pc {
                        ctrl.push(Label {
                            kind: LabelKind::If,
                            start: *e as usize + 1,
                            end: *end as usize,
                            height: stack.len(),
                            arity: ty.arity(),
                        });
                        pc = *e as usize + 1;
                    } else {
                        ctrl.push(Label {
                            kind: LabelKind::If,
                            start: pc + 1,
                            end: *end as usize,
                            height: stack.len(),
                            arity: 0,
                        });
                        pc = *end as usize;
                    }
                }
                Instr::Else => {
                    let label = ctrl.last().ok_or(Error::Trap(Trap::Unreachable))?;
                    pc = label.end;
                }
                Instr::End => {
                    let Some(label) = ctrl.pop() else {
                        return Err(Error::Trap(Trap::Unreachable));
                    };
                    if label.kind == LabelKind::Func {
                        let mut out = Vec::with_capacity(label.arity);
                        for _ in 0..label.arity {
                            out.push(stack.pop().ok_or(Error::Trap(Trap::Unreachable))?);
                        }
                        out.reverse();
                        return Ok(out);
                    }
                    pc += 1;
                }
                Instr::Br(depth) => {
                    if branch(&mut ctrl, &mut stack, &mut pc, *depth, result_arity)? {
                        return take_result(&mut stack, result_arity);
                    }
                }
                Instr::BrIf(depth) => {
                    let cond = pop_i32(&mut stack)?;
                    if cond != 0 {
                        if branch(&mut ctrl, &mut stack, &mut pc, *depth, result_arity)? {
                            return take_result(&mut stack, result_arity);
                        }
                    } else {
                        pc += 1;
                    }
                }
                Instr::BrTable { targets, default } => {
                    let idx = pop_i32(&mut stack)? as usize;
                    let depth = targets.get(idx).copied().unwrap_or(*default);
                    if branch(&mut ctrl, &mut stack, &mut pc, depth, result_arity)? {
                        return take_result(&mut stack, result_arity);
                    }
                }
                Instr::Return => return take_result(&mut stack, result_arity),
                Instr::Call(inner) => {
                    let callee_ty = self.type_of(*inner)?;
                    let mut call_args = Vec::with_capacity(callee_ty.params.len());
                    for _ in 0..callee_ty.params.len() {
                        call_args.push(stack.pop().ok_or(Error::Trap(Trap::Unreachable))?);
                    }
                    call_args.reverse();
                    let results = self.call_func(*inner, &call_args, host, depth + 1)?;
                    for (i, r) in results.into_iter().enumerate() {
                        if callee_ty.results.get(i) != Some(&r.ty()) {
                            return Err(Error::Trap(Trap::Unreachable));
                        }
                        stack.push(r);
                    }
                    pc += 1;
                }
                Instr::CallIndirect(type_idx) => {
                    let table_idx = pop_i32(&mut stack)? as usize;
                    if table_idx >= self.table.len() {
                        return Err(Error::Trap(Trap::UndefinedElement));
                    }
                    let Some(func_idx) = self.table[table_idx] else {
                        return Err(Error::Trap(Trap::UninitializedElement));
                    };
                    let expected = self
                        .module
                        .types
                        .get(*type_idx as usize)
                        .cloned()
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    let actual_idx = *self
                        .func_types
                        .get(func_idx as usize)
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    let actual = self
                        .module
                        .types
                        .get(actual_idx as usize)
                        .cloned()
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    if actual != expected {
                        return Err(Error::Trap(Trap::IndirectCallTypeMismatch));
                    }
                    let mut call_args = Vec::with_capacity(expected.params.len());
                    for _ in 0..expected.params.len() {
                        call_args.push(stack.pop().ok_or(Error::Trap(Trap::Unreachable))?);
                    }
                    call_args.reverse();
                    let results = self.call_func(func_idx, &call_args, host, depth + 1)?;
                    stack.extend(results);
                    pc += 1;
                }
                Instr::Drop => {
                    stack.pop().ok_or(Error::Trap(Trap::Unreachable))?;
                    pc += 1;
                }
                Instr::Select => {
                    let cond = pop_i32(&mut stack)?;
                    let b = stack.pop().ok_or(Error::Trap(Trap::Unreachable))?;
                    let a = stack.pop().ok_or(Error::Trap(Trap::Unreachable))?;
                    stack.push(if cond != 0 { a } else { b });
                    pc += 1;
                }
                Instr::LocalGet(idx) => {
                    let v = *locals
                        .get(*idx as usize)
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    stack.push(v);
                    pc += 1;
                }
                Instr::LocalSet(idx) => {
                    let v = stack.pop().ok_or(Error::Trap(Trap::Unreachable))?;
                    let slot = locals
                        .get_mut(*idx as usize)
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    *slot = v;
                    pc += 1;
                }
                Instr::LocalTee(idx) => {
                    let v = *stack.last().ok_or(Error::Trap(Trap::Unreachable))?;
                    let slot = locals
                        .get_mut(*idx as usize)
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    *slot = v;
                    pc += 1;
                }
                Instr::GlobalGet(idx) => {
                    let v = *self
                        .globals
                        .get(*idx as usize)
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    stack.push(v);
                    pc += 1;
                }
                Instr::GlobalSet(idx) => {
                    let v = stack.pop().ok_or(Error::Trap(Trap::Unreachable))?;
                    let slot = self
                        .globals
                        .get_mut(*idx as usize)
                        .ok_or(Error::Trap(Trap::Unreachable))?;
                    *slot = v;
                    pc += 1;
                }
                Instr::I32Load(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 4)?;
                    stack.push(Value::I32(v));
                    pc += 1;
                }
                Instr::I64Load(m) => {
                    let v = load_u64(&self.memory, &mut stack, m)?;
                    stack.push(Value::I64(v));
                    pc += 1;
                }
                Instr::F32Load(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 4)?;
                    stack.push(Value::F32(v));
                    pc += 1;
                }
                Instr::F64Load(m) => {
                    let v = load_u64(&self.memory, &mut stack, m)?;
                    stack.push(Value::F64(v));
                    pc += 1;
                }
                Instr::I32Load8S(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 1)? as u8 as i8 as i32 as u32;
                    stack.push(Value::I32(v));
                    pc += 1;
                }
                Instr::I32Load8U(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 1)?;
                    stack.push(Value::I32(v & 0xff));
                    pc += 1;
                }
                Instr::I32Load16S(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 2)? as u16 as i16 as i32 as u32;
                    stack.push(Value::I32(v));
                    pc += 1;
                }
                Instr::I32Load16U(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 2)?;
                    stack.push(Value::I32(v & 0xffff));
                    pc += 1;
                }
                Instr::I64Load8S(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 1)? & 0xff;
                    stack.push(Value::I64(v as u8 as i8 as i64 as u64));
                    pc += 1;
                }
                Instr::I64Load8U(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 1)? & 0xff;
                    stack.push(Value::I64(v as u64));
                    pc += 1;
                }
                Instr::I64Load16S(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 2)? & 0xffff;
                    stack.push(Value::I64(v as u16 as i16 as i64 as u64));
                    pc += 1;
                }
                Instr::I64Load16U(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 2)? & 0xffff;
                    stack.push(Value::I64(v as u64));
                    pc += 1;
                }
                Instr::I64Load32S(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 4)?;
                    stack.push(Value::I64(v as i32 as i64 as u64));
                    pc += 1;
                }
                Instr::I64Load32U(m) => {
                    let v = load_u32(&self.memory, &mut stack, m, 4)?;
                    stack.push(Value::I64(v as u64));
                    pc += 1;
                }
                Instr::I32Store(m) => {
                    let v = pop_i32(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &v.to_le_bytes())?;
                    pc += 1;
                }
                Instr::I64Store(m) => {
                    let v = pop_i64(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &v.to_le_bytes())?;
                    pc += 1;
                }
                Instr::F32Store(m) => {
                    let v = pop_f32(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &v.to_le_bytes())?;
                    pc += 1;
                }
                Instr::F64Store(m) => {
                    let v = pop_f64(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &v.to_le_bytes())?;
                    pc += 1;
                }
                Instr::I32Store8(m) => {
                    let v = pop_i32(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &[v as u8])?;
                    pc += 1;
                }
                Instr::I32Store16(m) => {
                    let v = pop_i32(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &(v as u16).to_le_bytes())?;
                    pc += 1;
                }
                Instr::I64Store8(m) => {
                    let v = pop_i64(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &[v as u8])?;
                    pc += 1;
                }
                Instr::I64Store16(m) => {
                    let v = pop_i64(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &(v as u16).to_le_bytes())?;
                    pc += 1;
                }
                Instr::I64Store32(m) => {
                    let v = pop_i64(&mut stack)?;
                    store_bytes(&mut self.memory, &mut stack, m, &(v as u32).to_le_bytes())?;
                    pc += 1;
                }
                Instr::MemorySize => {
                    stack.push(Value::I32(self.mem_pages));
                    pc += 1;
                }
                Instr::MemoryGrow => {
                    let delta = pop_i32(&mut stack)?;
                    let max = self.mem_max.unwrap_or(MAX_PAGES).min(MAX_PAGES);
                    let new_pages = self.mem_pages.saturating_add(delta);
                    if delta > MAX_PAGES || new_pages > max {
                        stack.push(Value::I32(u32::MAX));
                    } else {
                        let extra = (delta as usize) * PAGE_SIZE;
                        let ok = if extra == 0 {
                            true
                        } else {
                            let old = self.memory.len();
                            self.memory
                                .try_reserve_exact(extra)
                                .map(|_| {
                                    self.memory.resize(old + extra, 0);
                                })
                                .is_ok()
                        };
                        if ok {
                            let old = self.mem_pages;
                            self.mem_pages = new_pages;
                            stack.push(Value::I32(old));
                        } else {
                            stack.push(Value::I32(u32::MAX));
                        }
                    }
                    pc += 1;
                }
                Instr::I32Const(v) => {
                    stack.push(Value::I32(*v as u32));
                    pc += 1;
                }
                Instr::I64Const(v) => {
                    stack.push(Value::I64(*v as u64));
                    pc += 1;
                }
                Instr::F32Const(v) => {
                    stack.push(Value::F32(*v));
                    pc += 1;
                }
                Instr::F64Const(v) => {
                    stack.push(Value::F64(*v));
                    pc += 1;
                }
                Instr::Num(op) => {
                    exec_num(*op, &mut stack)?;
                    pc += 1;
                }
            }
        }
        Err(Error::Trap(Trap::Unreachable))
    }
}

fn eval_const(expr: &ConstExpr, globals: &[Value]) -> Result<Value, Error> {
    match expr {
        ConstExpr::I32(v) => Ok(Value::I32(*v as u32)),
        ConstExpr::I64(v) => Ok(Value::I64(*v as u64)),
        ConstExpr::F32(v) => Ok(Value::F32(*v)),
        ConstExpr::F64(v) => Ok(Value::F64(*v)),
        ConstExpr::GlobalGet(idx) => globals
            .get(*idx as usize)
            .copied()
            .ok_or(Error::Invalid("unknown global")),
        ConstExpr::Invalid => Err(Error::Invalid("constant expression required")),
    }
}

fn take_result(stack: &mut Vec<Value>, arity: usize) -> Result<Vec<Value>, Error> {
    let mut out = Vec::with_capacity(arity);
    for _ in 0..arity {
        out.push(stack.pop().ok_or(Error::Trap(Trap::Unreachable))?);
    }
    out.reverse();
    Ok(out)
}

/// Branches to `depth`; returns true when the target is the function label.
fn branch(
    ctrl: &mut Vec<Label>,
    stack: &mut Vec<Value>,
    pc: &mut usize,
    depth: u32,
    func_arity: usize,
) -> Result<bool, Error> {
    if depth as usize >= ctrl.len() {
        return Err(Error::Trap(Trap::Unreachable));
    }
    let idx = ctrl.len() - 1 - depth as usize;
    let label = ctrl[idx];
    ctrl.truncate(idx + 1);
    if label.kind == LabelKind::Func {
        return Ok(true);
    }
    if label.kind == LabelKind::Loop {
        stack.truncate(label.height);
        *pc = label.start;
        return Ok(false);
    }
    let mut values = Vec::with_capacity(label.arity);
    for _ in 0..label.arity {
        values.push(stack.pop().ok_or(Error::Trap(Trap::Unreachable))?);
    }
    values.reverse();
    stack.truncate(label.height);
    stack.extend(values);
    *pc = label.end;
    let _ = func_arity;
    Ok(false)
}

fn pop_i32(stack: &mut Vec<Value>) -> Result<u32, Trap> {
    match stack.pop() {
        Some(Value::I32(v)) => Ok(v),
        _ => Err(Trap::Unreachable),
    }
}

fn pop_i64(stack: &mut Vec<Value>) -> Result<u64, Trap> {
    match stack.pop() {
        Some(Value::I64(v)) => Ok(v),
        _ => Err(Trap::Unreachable),
    }
}

fn pop_f32(stack: &mut Vec<Value>) -> Result<u32, Trap> {
    match stack.pop() {
        Some(Value::F32(v)) => Ok(v),
        _ => Err(Trap::Unreachable),
    }
}

fn pop_f64(stack: &mut Vec<Value>) -> Result<u64, Trap> {
    match stack.pop() {
        Some(Value::F64(v)) => Ok(v),
        _ => Err(Trap::Unreachable),
    }
}

fn mem_address(
    memory: &[u8],
    stack: &mut Vec<Value>,
    m: &MemArg,
    len: usize,
) -> Result<usize, Trap> {
    let addr = pop_i32(stack)? as u64 + m.offset as u64;
    let start = usize::try_from(addr).map_err(|_| Trap::MemoryOutOfBounds)?;
    let end = start.checked_add(len).ok_or(Trap::MemoryOutOfBounds)?;
    if end > memory.len() {
        return Err(Trap::MemoryOutOfBounds);
    }
    Ok(start)
}

fn load_u32(memory: &[u8], stack: &mut Vec<Value>, m: &MemArg, len: usize) -> Result<u32, Trap> {
    let start = mem_address(memory, stack, m, len)?;
    let mut b = [0u8; 4];
    b[..len].copy_from_slice(&memory[start..start + len]);
    Ok(u32::from_le_bytes(b))
}

fn load_u64(memory: &[u8], stack: &mut Vec<Value>, m: &MemArg) -> Result<u64, Trap> {
    let start = mem_address(memory, stack, m, 8)?;
    let mut b = [0u8; 8];
    b.copy_from_slice(&memory[start..start + 8]);
    Ok(u64::from_le_bytes(b))
}

fn store_bytes(
    memory: &mut [u8],
    stack: &mut Vec<Value>,
    m: &MemArg,
    bytes: &[u8],
) -> Result<(), Trap> {
    let start = mem_address(memory, stack, m, bytes.len())?;
    memory[start..start + bytes.len()].copy_from_slice(bytes);
    Ok(())
}

fn exec_num(op: NumOp, stack: &mut Vec<Value>) -> Result<(), Trap> {
    use NumOp::*;
    macro_rules! bin_i32 {
        ($f:expr) => {{
            let b = pop_i32(stack)?;
            let a = pop_i32(stack)?;
            stack.push(Value::I32($f(a, b)));
        }};
    }
    macro_rules! bin_i64 {
        ($f:expr) => {{
            let b = pop_i64(stack)?;
            let a = pop_i64(stack)?;
            stack.push(Value::I64($f(a, b)));
        }};
    }
    macro_rules! cmp_i32 {
        ($f:expr) => {{
            let b = pop_i32(stack)?;
            let a = pop_i32(stack)?;
            stack.push(Value::I32(($f(a, b)) as u32));
        }};
    }
    macro_rules! cmp_i64 {
        ($f:expr) => {{
            let b = pop_i64(stack)?;
            let a = pop_i64(stack)?;
            stack.push(Value::I32(($f(a, b)) as u32));
        }};
    }
    macro_rules! cmp_f32 {
        ($f:expr) => {{
            let b = pop_f32(stack)?;
            let a = pop_f32(stack)?;
            stack.push(Value::I32(($f(a, b)) as u32));
        }};
    }
    macro_rules! cmp_f64 {
        ($f:expr) => {{
            let b = pop_f64(stack)?;
            let a = pop_f64(stack)?;
            stack.push(Value::I32(($f(a, b)) as u32));
        }};
    }
    macro_rules! un_f32 {
        ($f:expr) => {{
            let a = pop_f32(stack)?;
            stack.push(Value::F32($f(a)));
        }};
    }
    macro_rules! bin_f32 {
        ($f:expr) => {{
            let b = pop_f32(stack)?;
            let a = pop_f32(stack)?;
            stack.push(Value::F32($f(a, b)));
        }};
    }
    macro_rules! un_f64 {
        ($f:expr) => {{
            let a = pop_f64(stack)?;
            stack.push(Value::F64($f(a)));
        }};
    }
    macro_rules! bin_f64 {
        ($f:expr) => {{
            let b = pop_f64(stack)?;
            let a = pop_f64(stack)?;
            stack.push(Value::F64($f(a, b)));
        }};
    }
    match op {
        I32Eqz => {
            let a = pop_i32(stack)?;
            stack.push(Value::I32((a == 0) as u32));
        }
        I32Eq => cmp_i32!(|a, b| a == b),
        I32Ne => cmp_i32!(|a, b| a != b),
        I32LtS => cmp_i32!(|a, b| (a as i32) < (b as i32)),
        I32LtU => cmp_i32!(|a: u32, b: u32| a < b),
        I32GtS => cmp_i32!(|a, b| (a as i32) > (b as i32)),
        I32GtU => cmp_i32!(|a: u32, b: u32| a > b),
        I32LeS => cmp_i32!(|a, b| (a as i32) <= (b as i32)),
        I32LeU => cmp_i32!(|a: u32, b: u32| a <= b),
        I32GeS => cmp_i32!(|a, b| (a as i32) >= (b as i32)),
        I32GeU => cmp_i32!(|a: u32, b: u32| a >= b),
        I64Eqz => {
            let a = pop_i64(stack)?;
            stack.push(Value::I32((a == 0) as u32));
        }
        I64Eq => cmp_i64!(|a, b| a == b),
        I64Ne => cmp_i64!(|a, b| a != b),
        I64LtS => cmp_i64!(|a, b| (a as i64) < (b as i64)),
        I64LtU => cmp_i64!(|a: u64, b: u64| a < b),
        I64GtS => cmp_i64!(|a, b| (a as i64) > (b as i64)),
        I64GtU => cmp_i64!(|a: u64, b: u64| a > b),
        I64LeS => cmp_i64!(|a, b| (a as i64) <= (b as i64)),
        I64LeU => cmp_i64!(|a: u64, b: u64| a <= b),
        I64GeS => cmp_i64!(|a, b| (a as i64) >= (b as i64)),
        I64GeU => cmp_i64!(|a: u64, b: u64| a >= b),
        F32Eq => cmp_f32!(|a, b| f32::from_bits(a) == f32::from_bits(b)),
        F32Ne => cmp_f32!(|a, b| f32::from_bits(a) != f32::from_bits(b)),
        F32Lt => cmp_f32!(|a, b| f32::from_bits(a) < f32::from_bits(b)),
        F32Gt => cmp_f32!(|a, b| f32::from_bits(a) > f32::from_bits(b)),
        F32Le => cmp_f32!(|a, b| f32::from_bits(a) <= f32::from_bits(b)),
        F32Ge => cmp_f32!(|a, b| f32::from_bits(a) >= f32::from_bits(b)),
        F64Eq => cmp_f64!(|a, b| f64::from_bits(a) == f64::from_bits(b)),
        F64Ne => cmp_f64!(|a, b| f64::from_bits(a) != f64::from_bits(b)),
        F64Lt => cmp_f64!(|a, b| f64::from_bits(a) < f64::from_bits(b)),
        F64Gt => cmp_f64!(|a, b| f64::from_bits(a) > f64::from_bits(b)),
        F64Le => cmp_f64!(|a, b| f64::from_bits(a) <= f64::from_bits(b)),
        F64Ge => cmp_f64!(|a, b| f64::from_bits(a) >= f64::from_bits(b)),
        I32Clz => {
            let a = pop_i32(stack)?;
            stack.push(Value::I32(a.leading_zeros()));
        }
        I32Ctz => {
            let a = pop_i32(stack)?;
            stack.push(Value::I32(a.trailing_zeros()));
        }
        I32Popcnt => {
            let a = pop_i32(stack)?;
            stack.push(Value::I32(a.count_ones()));
        }
        I32Add => bin_i32!(|a: u32, b: u32| a.wrapping_add(b)),
        I32Sub => bin_i32!(|a: u32, b: u32| a.wrapping_sub(b)),
        I32Mul => bin_i32!(|a: u32, b: u32| a.wrapping_mul(b)),
        I32DivS => {
            let b = pop_i32(stack)? as i32;
            let a = pop_i32(stack)? as i32;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            if a == i32::MIN && b == -1 {
                return Err(Trap::IntegerOverflow);
            }
            stack.push(Value::I32((a / b) as u32));
        }
        I32DivU => {
            let b = pop_i32(stack)?;
            let a = pop_i32(stack)?;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            stack.push(Value::I32(a / b));
        }
        I32RemS => {
            let b = pop_i32(stack)? as i32;
            let a = pop_i32(stack)? as i32;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            let r = if a == i32::MIN && b == -1 { 0 } else { a % b };
            stack.push(Value::I32(r as u32));
        }
        I32RemU => {
            let b = pop_i32(stack)?;
            let a = pop_i32(stack)?;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            stack.push(Value::I32(a % b));
        }
        I32And => bin_i32!(|a: u32, b: u32| a & b),
        I32Or => bin_i32!(|a: u32, b: u32| a | b),
        I32Xor => bin_i32!(|a: u32, b: u32| a ^ b),
        I32Shl => bin_i32!(|a: u32, b: u32| a.wrapping_shl(b & 31)),
        I32ShrS => bin_i32!(|a: u32, b: u32| ((a as i32).wrapping_shr(b & 31)) as u32),
        I32ShrU => bin_i32!(|a: u32, b: u32| a.wrapping_shr(b & 31)),
        I32Rotl => bin_i32!(|a: u32, b: u32| a.rotate_left(b & 31)),
        I32Rotr => bin_i32!(|a: u32, b: u32| a.rotate_right(b & 31)),
        I64Clz => {
            let a = pop_i64(stack)?;
            stack.push(Value::I64(a.leading_zeros() as u64));
        }
        I64Ctz => {
            let a = pop_i64(stack)?;
            stack.push(Value::I64(a.trailing_zeros() as u64));
        }
        I64Popcnt => {
            let a = pop_i64(stack)?;
            stack.push(Value::I64(a.count_ones() as u64));
        }
        I64Add => bin_i64!(|a: u64, b: u64| a.wrapping_add(b)),
        I64Sub => bin_i64!(|a: u64, b: u64| a.wrapping_sub(b)),
        I64Mul => bin_i64!(|a: u64, b: u64| a.wrapping_mul(b)),
        I64DivS => {
            let b = pop_i64(stack)? as i64;
            let a = pop_i64(stack)? as i64;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            if a == i64::MIN && b == -1 {
                return Err(Trap::IntegerOverflow);
            }
            stack.push(Value::I64((a / b) as u64));
        }
        I64DivU => {
            let b = pop_i64(stack)?;
            let a = pop_i64(stack)?;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            stack.push(Value::I64(a / b));
        }
        I64RemS => {
            let b = pop_i64(stack)? as i64;
            let a = pop_i64(stack)? as i64;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            let r = if a == i64::MIN && b == -1 { 0 } else { a % b };
            stack.push(Value::I64(r as u64));
        }
        I64RemU => {
            let b = pop_i64(stack)?;
            let a = pop_i64(stack)?;
            if b == 0 {
                return Err(Trap::IntegerDivideByZero);
            }
            stack.push(Value::I64(a % b));
        }
        I64And => bin_i64!(|a, b| a & b),
        I64Or => bin_i64!(|a, b| a | b),
        I64Xor => bin_i64!(|a, b| a ^ b),
        I64Shl => bin_i64!(|a: u64, b: u64| a.wrapping_shl((b & 63) as u32)),
        I64ShrS => bin_i64!(|a: u64, b: u64| ((a as i64).wrapping_shr((b & 63) as u32)) as u64),
        I64ShrU => bin_i64!(|a: u64, b: u64| a.wrapping_shr((b & 63) as u32)),
        I64Rotl => bin_i64!(|a: u64, b: u64| a.rotate_left((b & 63) as u32)),
        I64Rotr => bin_i64!(|a: u64, b: u64| a.rotate_right((b & 63) as u32)),
        F32Abs => un_f32!(|a: u32| a & 0x7fff_ffff),
        F32Neg => un_f32!(|a: u32| a ^ 0x8000_0000),
        F32Ceil => un_f32!(f32_ceil),
        F32Floor => un_f32!(f32_floor),
        F32Trunc => un_f32!(f32_trunc),
        F32Nearest => un_f32!(f32_nearest),
        F32Sqrt => un_f32!(f32_sqrt),
        F32Add => bin_f32!(|a: u32, b: u32| (f32::from_bits(a) + f32::from_bits(b)).to_bits()),
        F32Sub => bin_f32!(|a: u32, b: u32| (f32::from_bits(a) - f32::from_bits(b)).to_bits()),
        F32Mul => bin_f32!(|a: u32, b: u32| (f32::from_bits(a) * f32::from_bits(b)).to_bits()),
        F32Div => bin_f32!(|a: u32, b: u32| (f32::from_bits(a) / f32::from_bits(b)).to_bits()),
        F32Min => bin_f32!(f32_min),
        F32Max => bin_f32!(f32_max),
        F32Copysign => {
            bin_f32!(|a: u32, b: u32| (a & 0x7fff_ffff) | (b & 0x8000_0000))
        }
        F64Abs => un_f64!(|a: u64| a & 0x7fff_ffff_ffff_ffff),
        F64Neg => un_f64!(|a: u64| a ^ 0x8000_0000_0000_0000),
        F64Ceil => un_f64!(f64_ceil),
        F64Floor => un_f64!(f64_floor),
        F64Trunc => un_f64!(f64_trunc),
        F64Nearest => un_f64!(f64_nearest),
        F64Sqrt => un_f64!(f64_sqrt),
        F64Add => bin_f64!(|a: u64, b: u64| (f64::from_bits(a) + f64::from_bits(b)).to_bits()),
        F64Sub => bin_f64!(|a: u64, b: u64| (f64::from_bits(a) - f64::from_bits(b)).to_bits()),
        F64Mul => bin_f64!(|a: u64, b: u64| (f64::from_bits(a) * f64::from_bits(b)).to_bits()),
        F64Div => bin_f64!(|a: u64, b: u64| (f64::from_bits(a) / f64::from_bits(b)).to_bits()),
        F64Min => bin_f64!(f64_min),
        F64Max => bin_f64!(f64_max),
        F64Copysign => {
            bin_f64!(|a: u64, b: u64| (a & 0x7fff_ffff_ffff_ffff) | (b & 0x8000_0000_0000_0000))
        }
        I32WrapI64 => {
            let a = pop_i64(stack)?;
            stack.push(Value::I32(a as u32));
        }
        I32TruncF32S => {
            let a = f32::from_bits(pop_f32(stack)?);
            let v = trunc_to_i32_s(a as f64)?;
            stack.push(Value::I32(v as u32));
        }
        I32TruncF32U => {
            let a = f32::from_bits(pop_f32(stack)?);
            let v = trunc_to_i32_u(a as f64)?;
            stack.push(Value::I32(v));
        }
        I32TruncF64S => {
            let a = f64::from_bits(pop_f64(stack)?);
            stack.push(Value::I32(trunc_to_i32_s(a)? as u32));
        }
        I32TruncF64U => {
            let a = f64::from_bits(pop_f64(stack)?);
            stack.push(Value::I32(trunc_to_i32_u(a)?));
        }
        I64ExtendI32S => {
            let a = pop_i32(stack)? as i32 as i64 as u64;
            stack.push(Value::I64(a));
        }
        I64ExtendI32U => {
            let a = pop_i32(stack)? as u64;
            stack.push(Value::I64(a));
        }
        I64TruncF32S => {
            let a = f32::from_bits(pop_f32(stack)?) as f64;
            stack.push(Value::I64(trunc_to_i64_s(a)? as u64));
        }
        I64TruncF32U => {
            let a = f32::from_bits(pop_f32(stack)?) as f64;
            stack.push(Value::I64(trunc_to_i64_u(a)?));
        }
        I64TruncF64S => {
            let a = f64::from_bits(pop_f64(stack)?);
            stack.push(Value::I64(trunc_to_i64_s(a)? as u64));
        }
        I64TruncF64U => {
            let a = f64::from_bits(pop_f64(stack)?);
            stack.push(Value::I64(trunc_to_i64_u(a)?));
        }
        F32ConvertI32S => {
            let a = pop_i32(stack)? as i32 as f32;
            stack.push(Value::F32(a.to_bits()));
        }
        F32ConvertI32U => {
            let a = pop_i32(stack)? as f32;
            stack.push(Value::F32(a.to_bits()));
        }
        F32ConvertI64S => {
            let a = pop_i64(stack)? as i64 as f32;
            stack.push(Value::F32(a.to_bits()));
        }
        F32ConvertI64U => {
            let a = pop_i64(stack)? as f32;
            stack.push(Value::F32(a.to_bits()));
        }
        F32DemoteF64 => {
            let a = f64::from_bits(pop_f64(stack)?) as f32;
            stack.push(Value::F32(a.to_bits()));
        }
        F64ConvertI32S => {
            let a = pop_i32(stack)? as i32 as f64;
            stack.push(Value::F64(a.to_bits()));
        }
        F64ConvertI32U => {
            let a = pop_i32(stack)? as f64;
            stack.push(Value::F64(a.to_bits()));
        }
        F64ConvertI64S => {
            let a = pop_i64(stack)? as i64 as f64;
            stack.push(Value::F64(a.to_bits()));
        }
        F64ConvertI64U => {
            let a = pop_i64(stack)? as f64;
            stack.push(Value::F64(a.to_bits()));
        }
        F64PromoteF32 => {
            let a = f32::from_bits(pop_f32(stack)?) as f64;
            stack.push(Value::F64(a.to_bits()));
        }
        I32ReinterpretF32 => {
            let a = pop_f32(stack)?;
            stack.push(Value::I32(a));
        }
        I64ReinterpretF64 => {
            let a = pop_f64(stack)?;
            stack.push(Value::I64(a));
        }
        F32ReinterpretI32 => {
            let a = pop_i32(stack)?;
            stack.push(Value::F32(a));
        }
        F64ReinterpretI64 => {
            let a = pop_i64(stack)?;
            stack.push(Value::F64(a));
        }
        I32Extend8S => {
            let a = pop_i32(stack)? as u8 as i8 as i32 as u32;
            stack.push(Value::I32(a));
        }
        I32Extend16S => {
            let a = pop_i32(stack)? as u16 as i16 as i32 as u32;
            stack.push(Value::I32(a));
        }
        I64Extend8S => {
            let a = pop_i64(stack)? as u8 as i8 as i64 as u64;
            stack.push(Value::I64(a));
        }
        I64Extend16S => {
            let a = pop_i64(stack)? as u16 as i16 as i64 as u64;
            stack.push(Value::I64(a));
        }
        I64Extend32S => {
            let a = pop_i64(stack)? as u32 as i32 as i64 as u64;
            stack.push(Value::I64(a));
        }
    }
    Ok(())
}

fn trunc_to_i32_s(x: f64) -> Result<i32, Trap> {
    if x.is_nan() {
        return Err(Trap::InvalidConversionToInteger);
    }
    let t = f64_trunc_bits(x.to_bits());
    let tv = f64::from_bits(t);
    if tv < -2147483648.0 || tv >= 2147483648.0 {
        return Err(Trap::IntegerOverflow);
    }
    Ok(tv as i32)
}

fn trunc_to_i32_u(x: f64) -> Result<u32, Trap> {
    if x.is_nan() {
        return Err(Trap::InvalidConversionToInteger);
    }
    let tv = f64::from_bits(f64_trunc_bits(x.to_bits()));
    if tv < 0.0 || tv >= 4294967296.0 {
        return Err(Trap::IntegerOverflow);
    }
    Ok(tv as u32)
}

fn trunc_to_i64_s(x: f64) -> Result<i64, Trap> {
    if x.is_nan() {
        return Err(Trap::InvalidConversionToInteger);
    }
    let tv = f64::from_bits(f64_trunc_bits(x.to_bits()));
    if tv < -9223372036854775808.0 || tv >= 9223372036854775808.0 {
        return Err(Trap::IntegerOverflow);
    }
    Ok(tv as i64)
}

fn trunc_to_i64_u(x: f64) -> Result<u64, Trap> {
    if x.is_nan() {
        return Err(Trap::InvalidConversionToInteger);
    }
    let tv = f64::from_bits(f64_trunc_bits(x.to_bits()));
    if tv < 0.0 || tv >= 18446744073709551616.0 {
        return Err(Trap::IntegerOverflow);
    }
    Ok(tv as u64)
}

// Floating-point helpers. Host builds use the standard library's correctly
// rounded operations; no_std builds use bit-level/plain-operator equivalents.

fn canon_f32() -> u32 {
    0x7fc0_0000
}

fn canon_f64() -> u64 {
    0x7ff8_0000_0000_0000
}

fn f32_min(a: u32, b: u32) -> u32 {
    let fa = f32::from_bits(a);
    let fb = f32::from_bits(b);
    if fa.is_nan() || fb.is_nan() {
        return canon_f32();
    }
    if fa == 0.0 && fb == 0.0 {
        return if (a | b) & 0x8000_0000 != 0 {
            0x8000_0000
        } else {
            0
        };
    }
    if fa < fb { a } else { b }
}

fn f32_max(a: u32, b: u32) -> u32 {
    let fa = f32::from_bits(a);
    let fb = f32::from_bits(b);
    if fa.is_nan() || fb.is_nan() {
        return canon_f32();
    }
    if fa == 0.0 && fb == 0.0 {
        return if (a & b) & 0x8000_0000 != 0 {
            0x8000_0000
        } else {
            0
        };
    }
    if fa > fb { a } else { b }
}

fn f64_min(a: u64, b: u64) -> u64 {
    let fa = f64::from_bits(a);
    let fb = f64::from_bits(b);
    if fa.is_nan() || fb.is_nan() {
        return canon_f64();
    }
    if fa == 0.0 && fb == 0.0 {
        return if (a | b) & 0x8000_0000_0000_0000 != 0 {
            0x8000_0000_0000_0000
        } else {
            0
        };
    }
    if fa < fb { a } else { b }
}

fn f64_max(a: u64, b: u64) -> u64 {
    let fa = f64::from_bits(a);
    let fb = f64::from_bits(b);
    if fa.is_nan() || fb.is_nan() {
        return canon_f64();
    }
    if fa == 0.0 && fb == 0.0 {
        return if (a & b) & 0x8000_0000_0000_0000 != 0 {
            0x8000_0000_0000_0000
        } else {
            0
        };
    }
    if fa > fb { a } else { b }
}

fn f64_trunc_bits(bits: u64) -> u64 {
    let x = f64::from_bits(bits);
    if x.is_nan() || x.is_infinite() || x == 0.0 {
        return bits;
    }
    let exp = ((bits >> 52) & 0x7ff) as i32 - 1023;
    if exp >= 52 {
        return bits;
    }
    if exp < 0 {
        return bits & 0x8000_0000_0000_0000;
    }
    let shift = (52 - exp) as u32;
    let mask = (1u64 << shift) - 1;
    bits & !mask
}

#[cfg(feature = "std")]
fn f64_ceil(x: u64) -> u64 {
    quiet_f64(f64::from_bits(x).ceil().to_bits())
}
#[cfg(not(feature = "std"))]
fn f64_ceil(x: u64) -> u64 {
    let v = f64::from_bits(x);
    let t = f64_trunc_bits(x);
    let tv = f64::from_bits(t);
    if tv < v { (tv + 1.0).to_bits() } else { t }
}

#[cfg(feature = "std")]
fn f64_floor(x: u64) -> u64 {
    quiet_f64(f64::from_bits(x).floor().to_bits())
}
#[cfg(not(feature = "std"))]
fn f64_floor(x: u64) -> u64 {
    let v = f64::from_bits(x);
    let t = f64_trunc_bits(x);
    let tv = f64::from_bits(t);
    if tv > v { (tv - 1.0).to_bits() } else { t }
}

fn f64_trunc(x: u64) -> u64 {
    quiet_f64(f64_trunc_bits(x))
}

#[cfg(feature = "std")]
fn f64_nearest(x: u64) -> u64 {
    quiet_f64(f64::from_bits(x).round_ties_even().to_bits())
}
#[cfg(not(feature = "std"))]
fn f64_nearest(x: u64) -> u64 {
    let v = f64::from_bits(x);
    let t = f64::from_bits(f64_trunc_bits(x));
    let frac = v - t;
    let abs = if frac < 0.0 { -frac } else { frac };
    if abs > 0.5 {
        if v < 0.0 {
            (t - 1.0).to_bits()
        } else {
            (t + 1.0).to_bits()
        }
    } else if abs == 0.5 {
        let odd = (t as i64) & 1 != 0;
        if odd {
            if v < 0.0 {
                (t - 1.0).to_bits()
            } else {
                (t + 1.0).to_bits()
            }
        } else {
            t.to_bits()
        }
    } else {
        t.to_bits()
    }
}

#[cfg(feature = "std")]
fn f64_sqrt(x: u64) -> u64 {
    quiet_f64(f64::from_bits(x).sqrt().to_bits())
}
#[cfg(not(feature = "std"))]
fn f64_sqrt(x: u64) -> u64 {
    let v = f64::from_bits(x);
    if v.is_nan() || v < 0.0 {
        return canon_f64();
    }
    if v == 0.0 || v.is_infinite() {
        return x;
    }
    let mut g = if v > 1.0 { v / 2.0 } else { 1.0 };
    for _ in 0..64 {
        let next = 0.5 * (g + v / g);
        if next == g {
            break;
        }
        g = next;
    }
    g.to_bits()
}

fn quiet_f32(x: u32) -> u32 {
    let exp = x & 0x7f80_0000;
    let mant = x & 0x007f_ffff;
    if exp == 0x7f80_0000 && mant != 0 {
        x | 0x0040_0000
    } else {
        x
    }
}

fn quiet_f64(x: u64) -> u64 {
    let exp = x & 0x7ff0_0000_0000_0000;
    let mant = x & 0x000f_ffff_ffff_ffff;
    if exp == 0x7ff0_0000_0000_0000 && mant != 0 {
        x | 0x0008_0000_0000_0000
    } else {
        x
    }
}

fn f32_ceil(x: u32) -> u32 {
    #[cfg(feature = "std")]
    {
        quiet_f32(f32::from_bits(x).ceil().to_bits())
    }
    #[cfg(not(feature = "std"))]
    {
        let v = f64::from_bits(f64_ceil((f32::from_bits(x) as f64).to_bits()));
        (v as f32).to_bits()
    }
}

fn f32_floor(x: u32) -> u32 {
    #[cfg(feature = "std")]
    {
        quiet_f32(f32::from_bits(x).floor().to_bits())
    }
    #[cfg(not(feature = "std"))]
    {
        let v = f64::from_bits(f64_floor((f32::from_bits(x) as f64).to_bits()));
        (v as f32).to_bits()
    }
}

fn f32_trunc(x: u32) -> u32 {
    #[cfg(feature = "std")]
    {
        quiet_f32(f32::from_bits(x).trunc().to_bits())
    }
    #[cfg(not(feature = "std"))]
    {
        let v = f64::from_bits(f64_trunc_bits((f32::from_bits(x) as f64).to_bits()));
        (v as f32).to_bits()
    }
}

fn f32_nearest(x: u32) -> u32 {
    #[cfg(feature = "std")]
    {
        quiet_f32(f32::from_bits(x).round_ties_even().to_bits())
    }
    #[cfg(not(feature = "std"))]
    {
        let v = f64::from_bits(f64_nearest((f32::from_bits(x) as f64).to_bits()));
        (v as f32).to_bits()
    }
}

fn f32_sqrt(x: u32) -> u32 {
    #[cfg(feature = "std")]
    {
        quiet_f32(f32::from_bits(x).sqrt().to_bits())
    }
    #[cfg(not(feature = "std"))]
    {
        if f32::from_bits(x).is_nan() || f32::from_bits(x) < 0.0 {
            return canon_f32();
        }
        let v = f64::from_bits(f64_sqrt((f32::from_bits(x) as f64).to_bits()));
        (v as f32).to_bits()
    }
}

/// Used by the WASI host and tests to format a value for diagnostics.
pub fn describe_value(v: Value) -> String {
    match v {
        Value::I32(x) => format!("i32:{x}"),
        Value::I64(x) => format!("i64:{x}"),
        Value::F32(b) => format!("f32:{b:#010x}"),
        Value::F64(b) => format!("f64:{b:#018x}"),
    }
}
