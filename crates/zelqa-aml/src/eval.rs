// SPDX-License-Identifier: Apache-2.0
//! AML method evaluation: an interpreter for the part of AML needed to answer namespace
//! queries such as `_STA`, `_HID`, `_UID`, `_CRS` and `_PRT` (ACPI 6.5, chapter 20).
//!
//! Every evaluation runs with hard limits on steps, call depth, loop iterations and data
//! sizes ([`Limits`]), so broken or hostile AML returns an [`Error`] instead of looping or
//! exhausting memory. Operation Region field units read and write bytes through
//! [`RegionIo`]; the kernel implements it with port and memory accesses, the host tests with
//! a byte vector.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

use crate::Error;
use crate::codec::{Cursor, starts_name};
use crate::namespace::{FieldLocation, Method, NameSeg, Namespace, Object, ParsedName, Path};
use crate::value::{Reference, Value};

/// Byte access to Operation Region address spaces (ACPI 6.5, 5.2.3.2).
pub trait RegionIo {
    /// Reads one byte from `(space, offset)`; `None` when it is not accessible.
    fn read(&self, space: u8, offset: u64) -> Option<u8>;
    /// Writes one byte to `(space, offset)`; `false` when it is not writable.
    fn write(&self, space: u8, offset: u64, value: u8) -> bool;
    /// Reads one byte of PCI configuration space (space 2, `PCI_Config`) from the device
    /// at `(bus, device, function)`, register `register` (0..0xFFF). The evaluator resolves
    /// the bus from `_BBN` and device and function from `_ADR` before calling this.
    fn read_pci(&self, _bus: u8, _device: u8, _function: u8, _register: u16) -> Option<u8> {
        None
    }
    /// Writes one byte of PCI configuration space; the default has no PCI access.
    fn write_pci(&self, _bus: u8, _device: u8, _function: u8, _register: u16, _value: u8) -> bool {
        false
    }
}

/// A [`RegionIo`] that has no accessible address space.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoIo;

impl RegionIo for NoIo {
    fn read(&self, _space: u8, _offset: u64) -> Option<u8> {
        None
    }

    fn write(&self, _space: u8, _offset: u64, _value: u8) -> bool {
        false
    }
}

/// Limits for one evaluation. The defaults are generous for firmware tables and small
/// enough that a runaway method stops quickly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Executed statements and expressions.
    pub max_steps: u32,
    /// Nested method calls (including recursion).
    pub max_call_depth: u8,
    /// Iterations of one `While` loop.
    pub max_loop_iterations: u32,
    /// Bytes in one buffer value.
    pub max_buffer: usize,
    /// Bytes in one string value.
    pub max_string: usize,
    /// Elements in one package value.
    pub max_package: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_steps: 100_000,
            max_call_depth: 16,
            max_loop_iterations: 10_000,
            max_buffer: 64 * 1024,
            max_string: 64 * 1024,
            max_package: 4096,
        }
    }
}

/// Limits used while loading a Definition Block (constant data and module-level code).
fn load_limits() -> Limits {
    Limits {
        max_steps: 20_000,
        max_call_depth: 4,
        max_loop_iterations: 0,
        max_buffer: 128 * 1024,
        max_string: 64 * 1024,
        max_package: 4096,
    }
}

/// Longest chain of `Alias` objects followed.
const MAX_ALIAS_CHAIN: u8 = 16;

/// Evaluates a constant term at load time (no I/O, no locals or arguments).
/// The machine as code that runs while the tables load may see it: it reads, and what
/// it writes goes nowhere.
pub struct Reading<'a>(pub &'a dyn RegionIo);

impl core::fmt::Debug for Reading<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Reading")
    }
}

impl RegionIo for Reading<'_> {
    fn read(&self, space: u8, offset: u64) -> Option<u8> {
        self.0.read(space, offset)
    }

    fn write(&self, _space: u8, _offset: u64, _value: u8) -> bool {
        true
    }

    fn read_pci(&self, bus: u8, device: u8, function: u8, register: u16) -> Option<u8> {
        self.0.read_pci(bus, device, function, register)
    }

    fn write_pci(&self, _bus: u8, _device: u8, _function: u8, _register: u16, _value: u8) -> bool {
        true
    }
}

pub(crate) fn eval_constant(
    ns: &Namespace,
    cur: &mut Cursor<'_>,
    scope: &Path,
    io: &Reading<'_>,
) -> Result<Value, Error> {
    let mut machine = Machine {
        ns,
        io,
        limits: load_limits(),
        steps: 0,
        call_depth: 0,
        globals: BTreeMap::new(),
    };
    let mut frame = Frame::new(scope.clone(), &[]);
    machine.eval_arg(&mut frame, cur)
}

#[derive(Debug, Clone)]
enum Base {
    Path(Path),
    Local(u8),
    Arg(u8),
}

#[derive(Debug, Clone)]
enum Slot {
    Value(Value),
    BufferField {
        base: Base,
        bit_offset: usize,
        bits: usize,
    },
}

struct Frame {
    scope: Path,
    locals: [Value; 8],
    args: [Value; 7],
    slots: BTreeMap<Path, Slot>,
}

impl Frame {
    fn new(scope: Path, args: &[Value]) -> Self {
        let mut frame = Self {
            scope,
            locals: core::array::from_fn(|_| Value::Uninitialized),
            args: core::array::from_fn(|_| Value::Uninitialized),
            slots: BTreeMap::new(),
        };
        for (slot, arg) in frame.args.iter_mut().zip(args) {
            *slot = arg.clone();
        }
        frame
    }
}

enum Flow {
    Normal,
    Return(Value),
    Break,
    Continue,
}

enum Located {
    Slot(Path),
    Global(Path),
    Namespace(Path),
}

fn located_path(located: Located) -> Path {
    match located {
        Located::Slot(p) | Located::Global(p) | Located::Namespace(p) => p,
    }
}

#[derive(Debug, Clone)]
enum Target {
    Local(u8),
    Arg(u8),
    Path(Path),
}

struct Machine<'a> {
    ns: &'a Namespace,
    io: &'a dyn RegionIo,
    limits: Limits,
    steps: usize,
    call_depth: usize,
    globals: BTreeMap<Path, Value>,
}

fn truthy(value: &Value) -> bool {
    matches!(value, Value::Integer(v) if *v != 0)
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Integer(x), Value::Integer(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Buffer(x), Value::Buffer(y)) => x == y,
        _ => false,
    }
}

/// Evaluates a comparison opcode: 0x93 equal, 0x94 greater, 0x95 less.
fn compare(op: u8, a: &Value, b: &Value) -> bool {
    match op {
        0x93 => values_equal(a, b),
        0x94 => match (a, b) {
            (Value::Integer(x), Value::Integer(y)) => x > y,
            (Value::String(x), Value::String(y)) | (Value::Buffer(x), Value::Buffer(y)) => x > y,
            _ => false,
        },
        0x95 => match (a, b) {
            (Value::Integer(x), Value::Integer(y)) => x < y,
            (Value::String(x), Value::String(y)) | (Value::Buffer(x), Value::Buffer(y)) => x < y,
            _ => false,
        },
        _ => false,
    }
}

fn match_operand(op: u8, element: &Value, value: &Value) -> bool {
    let (Some(e), Some(v)) = (element.as_integer(), value.as_integer()) else {
        return op == 0;
    };
    match op {
        0 => true,
        1 => e == v,
        2 => e <= v,
        3 => e < v,
        4 => e >= v,
        5 => e > v,
        _ => false,
    }
}

fn index_into(container: &Value, index: usize) -> Result<Value, Error> {
    match container {
        Value::Buffer(b) | Value::String(b) => b
            .get(index)
            .map(|&byte| Value::Integer(u64::from(byte)))
            .ok_or(Error::OutOfRange),
        Value::Package(p) => p.get(index).cloned().ok_or(Error::OutOfRange),
        _ => Err(Error::Type),
    }
}

fn read_bits(bytes: &[u8], bit_offset: usize, bits: usize) -> Option<u64> {
    if bits == 0 || bits > 64 {
        return None;
    }
    let mut out = 0u64;
    for i in 0..bits {
        let bit = bit_offset.checked_add(i)?;
        let byte = *bytes.get(bit / 8)?;
        let b = (byte >> (bit % 8)) & 1;
        out |= u64::from(b) << i;
    }
    Some(out)
}

fn write_bits(bytes: &mut [u8], bit_offset: usize, bits: usize, value: u64) -> bool {
    if bits == 0 || bits > 64 {
        return false;
    }
    for i in 0..bits {
        let Some(bit) = bit_offset.checked_add(i) else {
            return false;
        };
        let Some(byte) = bytes.get_mut(bit / 8) else {
            return false;
        };
        let mask = 1u8 << (bit % 8);
        if (value >> i) & 1 != 0 {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }
    true
}

/// Parses decimal or `0x`-prefixed hexadecimal ASCII digits; 0 when there are none.
fn parse_int_text(bytes: &[u8]) -> u64 {
    let mut b = bytes;
    while let Some((&first, rest)) = b.split_first() {
        if first == 0 || first == b' ' || first == b'\t' {
            b = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = b.split_last() {
        if last == 0 || last == b' ' {
            b = rest;
        } else {
            break;
        }
    }
    let (radix, digits) = if b.len() > 2 && b[0] == b'0' && (b[1] == b'x' || b[1] == b'X') {
        (16u64, &b[2..])
    } else {
        (10u64, b)
    };
    let mut out = 0u64;
    for &c in digits {
        let d = match c {
            b'0'..=b'9' => u64::from(c - b'0'),
            b'a'..=b'f' => u64::from(c - b'a' + 10),
            b'A'..=b'F' => u64::from(c - b'A' + 10),
            _ => return out,
        };
        if d >= radix {
            return out;
        }
        out = out.wrapping_mul(radix).wrapping_add(d);
    }
    out
}

fn decimal_string(v: u64) -> Vec<u8> {
    let mut s = String::new();
    let _ = write!(&mut s, "{v}");
    s.into_bytes()
}

fn hex_string(v: u64) -> Vec<u8> {
    let mut s = String::new();
    let _ = write!(&mut s, "0x{v:X}");
    s.into_bytes()
}

fn slice_bytes(bytes: &[u8], index: usize, length: u64) -> Vec<u8> {
    let start = index.min(bytes.len());
    let end = if length == u64::MAX {
        bytes.len()
    } else {
        usize::try_from(length)
            .unwrap_or(usize::MAX)
            .saturating_add(start)
            .min(bytes.len())
    };
    bytes[start..end].to_vec()
}

/// Integer to a little-endian buffer of the smallest of 1, 2, 4 or 8 bytes.
fn integer_to_minimal_bytes(v: u64) -> Vec<u8> {
    if v <= u64::from(u8::MAX) {
        Vec::from([v as u8])
    } else if v <= u64::from(u16::MAX) {
        (v as u16).to_le_bytes().to_vec()
    } else if v <= u64::from(u32::MAX) {
        (v as u32).to_le_bytes().to_vec()
    } else {
        v.to_le_bytes().to_vec()
    }
}

impl Namespace {
    /// Evaluates the object at `path` with no arguments. A `Method` is called; a `Name` is
    /// read; a `Field` is read through `io`; an `Alias` is followed.
    pub fn evaluate(&self, path: &Path, io: &dyn RegionIo) -> Result<Value, Error> {
        self.evaluate_with(path, &[], io, &Limits::default())
    }

    /// Like [`Namespace::evaluate`], with explicit arguments and limits.
    pub fn evaluate_with(
        &self,
        path: &Path,
        args: &[Value],
        io: &dyn RegionIo,
        limits: &Limits,
    ) -> Result<Value, Error> {
        let mut machine = Machine {
            ns: self,
            io,
            limits: *limits,
            steps: 0,
            call_depth: 0,
            globals: BTreeMap::new(),
        };
        let object = self.lookup(path).cloned().ok_or(Error::NotFound)?;
        match object {
            Object::Method(method) => machine.invoke(path, &method, args),
            Object::Name(v) => Ok(v),
            Object::Alias(target) => {
                let frame = Frame::new(path.clone(), &[]);
                machine.read_path(&frame, &target, 0)
            }
            Object::Field(field) => machine.read_field(&field),
            _ => Err(Error::Type),
        }
    }

    /// Calls methods one after another, so that what one writes into a named buffer the
    /// next one sees: a device's `_INI` fills in what its `_CRS` then says. `known` are
    /// values that stand for what the machine holds, such as the year of the operating
    /// system the tables ask about. Each call gives its own result, and one that fails
    /// does not stop the rest.
    pub fn evaluate_in_turn(
        &self,
        known: &[(Path, Value)],
        calls: &[(Path, Vec<Value>)],
        io: &dyn RegionIo,
    ) -> Vec<Result<Value, Error>> {
        let limits = Limits::default();
        let mut machine = Machine {
            ns: self,
            io,
            limits,
            steps: 0,
            call_depth: 0,
            globals: known.iter().cloned().collect(),
        };
        let call = |machine: &mut Machine<'_>, path: &Path, args: &[Value]| {
            machine.steps = 0;
            machine.call_depth = 0;
            match self.lookup(path).cloned().ok_or(Error::NotFound)? {
                Object::Method(method) => machine.invoke(path, &method, args),
                Object::Name(v) => Ok(machine.globals.get(path).cloned().unwrap_or(v)),
                _ => Err(Error::Type),
            }
        };
        let results = calls.iter();
        results
            .map(|(path, args)| call(&mut machine, path, args))
            .collect()
    }

    /// Parses an absolute path string such as `\_SB.PCI0._STA` and evaluates it.
    pub fn evaluate_path(&self, path: &str, io: &dyn RegionIo) -> Result<Value, Error> {
        let p = Path::parse(path).ok_or(Error::BadName)?;
        self.evaluate(&p, io)
    }
}

impl<'a> Machine<'a> {
    fn step(&mut self) -> Result<(), Error> {
        self.steps += 1;
        if self.steps > self.limits.max_steps as usize {
            Err(Error::StepLimit)
        } else {
            Ok(())
        }
    }

    fn invoke(&mut self, path: &Path, method: &Method, args: &[Value]) -> Result<Value, Error> {
        if self.call_depth >= usize::from(self.limits.max_call_depth) {
            return Err(Error::CallDepth);
        }
        self.call_depth += 1;
        let mut frame = Frame::new(path.clone(), args);
        let flow = self.exec(&mut frame, method.body());
        self.call_depth -= 1;
        match flow? {
            Flow::Return(v) => Ok(v),
            Flow::Normal | Flow::Break | Flow::Continue => Ok(Value::Uninitialized),
        }
    }

    /// Resolves a NameString to a slot, a global override or a namespace object.
    fn locate(&self, frame: &Frame, name: &ParsedName) -> Option<Located> {
        if name.root || name.parents > 0 || name.segs.len() != 1 {
            let p = name.resolve_decl(&frame.scope).ok()?;
            return self.location_at(frame, &p);
        }
        let seg = name.segs[0];
        let mut cur = frame.scope.clone();
        loop {
            let p = cur.child(seg);
            if let Some(located) = self.location_at(frame, &p) {
                return Some(located);
            }
            cur = cur.parent()?;
        }
    }

    fn location_at(&self, frame: &Frame, path: &Path) -> Option<Located> {
        if frame.slots.contains_key(path) {
            Some(Located::Slot(path.clone()))
        } else if self.globals.contains_key(path) {
            Some(Located::Global(path.clone()))
        } else if self.ns.lookup(path).is_some() {
            Some(Located::Namespace(path.clone()))
        } else {
            None
        }
    }

    fn read_path(&self, frame: &Frame, path: &Path, depth: u8) -> Result<Value, Error> {
        if depth > MAX_ALIAS_CHAIN {
            return Err(Error::CallDepth);
        }
        if let Some(slot) = frame.slots.get(path) {
            return match slot {
                Slot::Value(v) => Ok(v.clone()),
                Slot::BufferField {
                    base,
                    bit_offset,
                    bits,
                } => self.read_buffer_field(frame, base, *bit_offset, *bits),
            };
        }
        if let Some(v) = self.globals.get(path) {
            return Ok(v.clone());
        }
        match self.ns.lookup(path).cloned().ok_or(Error::NotFound)? {
            Object::Name(v) => Ok(v),
            Object::Alias(target) => self.read_path(frame, &target, depth + 1),
            Object::Field(field) => self.read_field(&field),
            Object::BufferField {
                buffer,
                bit_offset,
                bits,
            } => self.read_buffer_field(frame, &Base::Path(buffer), bit_offset, bits),
            _ => Err(Error::Type),
        }
    }

    fn write_path(&mut self, frame: &mut Frame, path: &Path, value: Value) -> Result<(), Error> {
        if let Some(slot) = frame.slots.get(path).cloned() {
            return match slot {
                Slot::Value(_) => {
                    frame.slots.insert(path.clone(), Slot::Value(value));
                    Ok(())
                }
                Slot::BufferField {
                    base,
                    bit_offset,
                    bits,
                } => self.write_buffer_field(frame, &base, bit_offset, bits, &value),
            };
        }
        if self.globals.contains_key(path) {
            self.globals.insert(path.clone(), value);
            return Ok(());
        }
        match self.ns.lookup(path).cloned().ok_or(Error::NotFound)? {
            Object::Name(_) => {
                self.globals.insert(path.clone(), value);
                Ok(())
            }
            Object::Field(field) => self.write_field(&field, &value),
            Object::Alias(target) => self.write_path(frame, &target, value),
            Object::BufferField {
                buffer,
                bit_offset,
                bits,
            } => self.write_buffer_field(frame, &Base::Path(buffer), bit_offset, bits, &value),
            _ => Err(Error::Type),
        }
    }

    fn base_buffer(&self, frame: &Frame, base: &Base) -> Option<Vec<u8>> {
        let from_value = |v: &Value| match v {
            Value::Buffer(b) | Value::String(b) => Some(b.clone()),
            _ => None,
        };
        match base {
            Base::Path(p) => {
                if let Some(slot) = frame.slots.get(p) {
                    return match slot {
                        Slot::Value(v) => from_value(v),
                        Slot::BufferField { .. } => None,
                    };
                }
                if let Some(v) = self.globals.get(p) {
                    return from_value(v);
                }
                match self.ns.lookup(p)? {
                    Object::Name(v) => from_value(v),
                    _ => None,
                }
            }
            Base::Local(i) => frame.locals.get(usize::from(*i)).and_then(from_value),
            Base::Arg(i) => frame.args.get(usize::from(*i)).and_then(from_value),
        }
    }

    fn set_base_buffer(
        &mut self,
        frame: &mut Frame,
        base: &Base,
        buf: Vec<u8>,
    ) -> Result<(), Error> {
        match base {
            Base::Path(p) => {
                if let Some(Slot::Value(_)) = frame.slots.get(p) {
                    frame
                        .slots
                        .insert(p.clone(), Slot::Value(Value::Buffer(buf)));
                } else {
                    self.globals.insert(p.clone(), Value::Buffer(buf));
                }
                Ok(())
            }
            Base::Local(i) => {
                let slot = frame
                    .locals
                    .get_mut(usize::from(*i))
                    .ok_or(Error::BadTarget)?;
                *slot = Value::Buffer(buf);
                Ok(())
            }
            Base::Arg(i) => {
                let slot = frame
                    .args
                    .get_mut(usize::from(*i))
                    .ok_or(Error::BadTarget)?;
                *slot = Value::Buffer(buf);
                Ok(())
            }
        }
    }

    fn read_buffer_field(
        &self,
        frame: &Frame,
        base: &Base,
        bit_offset: usize,
        bits: usize,
    ) -> Result<Value, Error> {
        let buf = self.base_buffer(frame, base).ok_or(Error::NotFound)?;
        let v = read_bits(&buf, bit_offset, bits).ok_or(Error::OutOfRange)?;
        Ok(Value::Integer(v))
    }

    fn write_buffer_field(
        &mut self,
        frame: &mut Frame,
        base: &Base,
        bit_offset: usize,
        bits: usize,
        value: &Value,
    ) -> Result<(), Error> {
        let v = value.as_integer().ok_or(Error::Type)?;
        let mut buf = self.base_buffer(frame, base).ok_or(Error::NotFound)?;
        if !write_bits(&mut buf, bit_offset, bits, v) {
            return Err(Error::OutOfRange);
        }
        self.set_base_buffer(frame, base, buf)
    }

    fn read_field(&self, field: &FieldLocation) -> Result<Value, Error> {
        let FieldLocation::Region {
            region,
            bit_offset,
            bits,
        } = field
        else {
            return Err(Error::Unsupported(0x5B81));
        };
        let Some(Object::OperationRegion(op)) = self.ns.lookup(region) else {
            return Err(Error::NotFound);
        };
        let bits = *bits as usize;
        let shift = (*bit_offset % 8) as usize;
        let byte_start = *bit_offset / 8;
        let nbytes = (bits + shift).div_ceil(8);
        if bits == 0 || bits > 64 || nbytes == 0 || nbytes > 8 {
            return Err(Error::Unsupported(0x5B81));
        }
        let pci = if op.space == 2 {
            Some(self.pci_target(region)?)
        } else {
            None
        };
        let mut raw = 0u64;
        for i in 0..nbytes {
            let addr = op
                .offset
                .checked_add(byte_start)
                .and_then(|a| a.checked_add(i as u64))
                .ok_or(Error::OutOfRange)?;
            let b = if let Some((bus, dev, func)) = pci {
                let reg = u16::try_from(addr).map_err(|_| Error::OutOfRange)?;
                self.io
                    .read_pci(bus, dev, func, reg)
                    .ok_or(Error::Unsupported(0x5F))?
            } else {
                self.io
                    .read(op.space, addr)
                    .ok_or(Error::Unsupported(0x5F))?
            };
            raw |= u64::from(b) << (8 * i);
        }
        let mask = if bits == 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        };
        Ok(Value::Integer((raw >> shift) & mask))
    }

    fn write_field(&self, field: &FieldLocation, value: &Value) -> Result<(), Error> {
        let FieldLocation::Region {
            region,
            bit_offset,
            bits,
        } = field
        else {
            return Err(Error::Unsupported(0x5B81));
        };
        let Some(Object::OperationRegion(op)) = self.ns.lookup(region) else {
            return Err(Error::NotFound);
        };
        let v = value.as_integer().ok_or(Error::Type)?;
        let bits = *bits as usize;
        let shift = (*bit_offset % 8) as usize;
        let byte_start = *bit_offset / 8;
        let nbytes = (bits + shift).div_ceil(8);
        if bits == 0 || bits > 64 || nbytes == 0 || nbytes > 8 {
            return Err(Error::Unsupported(0x5B81));
        }
        let mask = if bits == 64 {
            u64::MAX
        } else {
            (1u64 << bits) - 1
        };
        let value_bits = (v & mask) << shift;
        let field_mask = mask << shift;
        let pci = if op.space == 2 {
            Some(self.pci_target(region)?)
        } else {
            None
        };
        for i in 0..nbytes {
            let addr = op
                .offset
                .checked_add(byte_start)
                .and_then(|a| a.checked_add(i as u64))
                .ok_or(Error::OutOfRange)?;
            let byte_mask = ((field_mask >> (8 * i)) & 0xFF) as u8;
            let insert = ((value_bits >> (8 * i)) & 0xFF) as u8;
            if let Some((bus, dev, func)) = pci {
                let reg = u16::try_from(addr).map_err(|_| Error::OutOfRange)?;
                let old = self
                    .io
                    .read_pci(bus, dev, func, reg)
                    .ok_or(Error::Unsupported(0x5F))?;
                let new = (old & !byte_mask) | (insert & byte_mask);
                if !self.io.write_pci(bus, dev, func, reg, new) {
                    return Err(Error::Unsupported(0x5F));
                }
            } else {
                let old = self
                    .io
                    .read(op.space, addr)
                    .ok_or(Error::Unsupported(0x5F))?;
                let new = (old & !byte_mask) | (insert & byte_mask);
                if !self.io.write(op.space, addr, new) {
                    return Err(Error::Unsupported(0x5F));
                }
            }
        }
        Ok(())
    }

    /// Resolves a PCI_Config Operation Region to `(bus, device, function)`: the enclosing
    /// device's `_ADR` gives device and function, the nearest ancestor's `_BBN` the bus
    /// (ACPI 6.5, 5.2.3.2).
    fn pci_target(&self, region: &Path) -> Result<(u8, u8, u8), Error> {
        let device = region.parent().ok_or(Error::NotFound)?;
        let adr_path = device.child(NameSeg::new(*b"_ADR"));
        let adr = match self.ns.lookup(&adr_path) {
            Some(Object::Name(Value::Integer(v))) => *v,
            Some(_) => self
                .ns
                .evaluate(&adr_path, &NoIo)?
                .as_integer()
                .ok_or(Error::Type)?,
            None => 0,
        };
        let function = (adr & 0x07) as u8;
        let device_no = ((adr >> 16) & 0x1F) as u8;
        let mut bus = 0u8;
        let mut cur = device.parent();
        while let Some(parent) = cur {
            let bbn_path = parent.child(NameSeg::new(*b"_BBN"));
            match self.ns.lookup(&bbn_path) {
                Some(Object::Name(Value::Integer(v))) => {
                    bus = (*v & 0xFF) as u8;
                    break;
                }
                Some(_) => {
                    if let Ok(v) = self.ns.evaluate(&bbn_path, &NoIo)
                        && let Some(n) = v.as_integer()
                    {
                        bus = (n & 0xFF) as u8;
                        break;
                    }
                }
                None => {}
            }
            cur = parent.parent();
        }
        Ok((bus, device_no, function))
    }

    fn exec(&mut self, frame: &mut Frame, code: &[u8]) -> Result<Flow, Error> {
        let mut cur = Cursor::new(code);
        while !cur.is_empty() {
            self.step()?;
            let op = cur.peek().ok_or(Error::Truncated)?;
            match op {
                0xA0 => {
                    // If (Predicate) { TermList } [Else { TermList }]
                    cur.next_u8()?;
                    let mut pkg = cur.package()?;
                    let pred = self.eval_arg(frame, &mut pkg)?;
                    let taken = truthy(&pred);
                    let body = pkg.rest();
                    let else_body = if cur.peek() == Some(0xA1) {
                        cur.next_u8()?;
                        let epkg = cur.package()?;
                        Some(epkg.rest())
                    } else {
                        None
                    };
                    let chosen = if taken { Some(body) } else { else_body };
                    if let Some(code) = chosen {
                        let flow = self.exec(frame, code)?;
                        if !matches!(flow, Flow::Normal) {
                            return Ok(flow);
                        }
                    }
                }
                0xA2 => {
                    // While (Predicate) { TermList }
                    cur.next_u8()?;
                    let pkg = cur.package()?;
                    let body = pkg.rest();
                    let mut iterations = 0u32;
                    loop {
                        self.step()?;
                        let mut iter = Cursor::new(body);
                        let pred = self.eval_arg(frame, &mut iter)?;
                        if !truthy(&pred) {
                            break;
                        }
                        iterations += 1;
                        if iterations > self.limits.max_loop_iterations {
                            return Err(Error::LoopLimit);
                        }
                        match self.exec(frame, iter.rest())? {
                            Flow::Break => break,
                            Flow::Return(v) => return Ok(Flow::Return(v)),
                            Flow::Normal | Flow::Continue => {}
                        }
                    }
                }
                0xA4 => {
                    // Return (ArgObject)
                    cur.next_u8()?;
                    let v = self.eval_arg(frame, &mut cur)?;
                    return Ok(Flow::Return(v));
                }
                0xA5 => {
                    // Break
                    cur.next_u8()?;
                    return Ok(Flow::Break);
                }
                0x9F => {
                    // Continue
                    cur.next_u8()?;
                    return Ok(Flow::Continue);
                }
                0xA3 | 0xCC => {
                    // Noop, BreakPoint
                    cur.next_u8()?;
                }
                0xA1 => {
                    // Stray Else: skip its package.
                    cur.next_u8()?;
                    let _ = cur.package()?;
                }
                0x08 => {
                    // Name declaration inside a method.
                    cur.next_u8()?;
                    let name = cur.name_string()?;
                    let path = name.resolve_decl(&frame.scope)?;
                    let v = self.eval_arg(frame, &mut cur)?;
                    frame.slots.insert(path, Slot::Value(v));
                }
                _ => {
                    // Expression statement (including Create*Field and Notify).
                    let _ = self.eval_arg(frame, &mut cur)?;
                }
            }
        }
        Ok(Flow::Normal)
    }

    fn eval_arg(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        self.step()?;
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            0x00 => {
                cur.next_u8()?;
                Ok(Value::Integer(0))
            }
            0x01 => {
                cur.next_u8()?;
                Ok(Value::Integer(1))
            }
            0xFF => {
                cur.next_u8()?;
                Ok(Value::Integer(u64::MAX))
            }
            0x0A => {
                cur.next_u8()?;
                Ok(Value::Integer(u64::from(cur.next_u8()?)))
            }
            0x0B => {
                cur.next_u8()?;
                Ok(Value::Integer(u64::from(cur.u16()?)))
            }
            0x0C => {
                cur.next_u8()?;
                Ok(Value::Integer(u64::from(cur.u32()?)))
            }
            0x0D => {
                cur.next_u8()?;
                self.eval_string(cur)
            }
            0x0E => {
                cur.next_u8()?;
                Ok(Value::Integer(cur.u64()?))
            }
            0x11 => {
                cur.next_u8()?;
                self.eval_buffer(frame, cur)
            }
            0x12 => {
                cur.next_u8()?;
                self.eval_package(frame, cur, false)
            }
            0x13 => {
                cur.next_u8()?;
                self.eval_package(frame, cur, true)
            }
            0x60..=0x67 => {
                cur.next_u8()?;
                Ok(frame.locals[usize::from(op - 0x60)].clone())
            }
            0x68..=0x6E => {
                cur.next_u8()?;
                Ok(frame.args[usize::from(op - 0x68)].clone())
            }
            0x5B => self.eval_ext(frame, cur),
            0x70..=0x9E => {
                cur.next_u8()?;
                self.eval_op(frame, cur, op)
            }
            _ if starts_name(op) => self.eval_name_value(frame, cur),
            _ => Err(Error::BadOpcode(op)),
        }
    }

    fn eval_string(&mut self, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let mut out = Vec::new();
        loop {
            let b = cur.next_u8()?;
            if b == 0 {
                break;
            }
            if out.len() >= self.limits.max_string {
                return Err(Error::TooLarge);
            }
            out.push(b);
        }
        Ok(Value::String(out))
    }

    fn eval_buffer(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let mut pkg = cur.package()?;
        let size = self.eval_arg(frame, &mut pkg)?;
        let size = size.as_integer().ok_or(Error::Type)?;
        let size = usize::try_from(size).map_err(|_| Error::TooLarge)?;
        if size > self.limits.max_buffer {
            return Err(Error::TooLarge);
        }
        let init = pkg.rest();
        let mut buf = alloc::vec![0u8; size];
        let n = size.min(init.len());
        buf[..n].copy_from_slice(&init[..n]);
        Ok(Value::Buffer(buf))
    }

    fn eval_package(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
        var: bool,
    ) -> Result<Value, Error> {
        let mut pkg = cur.package()?;
        let count = if var {
            self.eval_arg(frame, &mut pkg)?
                .as_integer()
                .ok_or(Error::Type)?
        } else {
            u64::from(pkg.next_u8()?)
        };
        if count > self.limits.max_package as u64 {
            return Err(Error::TooLarge);
        }
        let count = count as usize;
        let mut elems = Vec::new();
        let mut parsed = 0usize;
        while !pkg.is_empty() && parsed < count {
            self.step()?;
            elems.push(self.eval_package_element(frame, &mut pkg)?);
            parsed += 1;
        }
        while elems.len() < count {
            elems.push(Value::Uninitialized);
        }
        Ok(Value::Package(elems))
    }

    fn eval_package_element(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
    ) -> Result<Value, Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        if !starts_name(op) {
            return self.eval_arg(frame, cur);
        }
        let name = cur.name_string()?;
        let Some(located) = self.locate(frame, &name) else {
            return Ok(Value::Reference(Reference::Unresolved {
                scope: frame.scope.clone(),
                name,
            }));
        };
        let path = located_path(located);
        match self.read_path(frame, &path, 0) {
            Ok(v) => Ok(v),
            Err(_) => Ok(Value::Reference(Reference::Name(path))),
        }
    }

    fn eval_name_value(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let name = cur.name_string()?;
        if name.segs.is_empty() && !name.root && name.parents == 0 {
            return Err(Error::BadName);
        }
        let located = self.locate(frame, &name).ok_or(Error::NotFound)?;
        match located {
            Located::Slot(path) => {
                let slot = frame.slots.get(&path).cloned().ok_or(Error::NotFound)?;
                match slot {
                    Slot::Value(v) => Ok(v),
                    Slot::BufferField {
                        base,
                        bit_offset,
                        bits,
                    } => self.read_buffer_field(frame, &base, bit_offset, bits),
                }
            }
            Located::Global(path) => self.globals.get(&path).cloned().ok_or(Error::NotFound),
            Located::Namespace(path) => {
                let object = self.ns.lookup(&path).cloned().ok_or(Error::NotFound)?;
                match object {
                    Object::Method(method) => {
                        let argc = usize::from(method.arg_count).min(7);
                        let mut args = Vec::new();
                        for _ in 0..argc {
                            args.push(self.eval_arg(frame, cur)?);
                        }
                        self.invoke(&path, &method, &args)
                    }
                    // Through `read_path`, which also sees what an earlier
                    // method stored and reads pieces of named buffers.
                    Object::Name(_)
                    | Object::Alias(_)
                    | Object::Field(_)
                    | Object::BufferField { .. } => self.read_path(frame, &path, 0),
                    _ => Err(Error::Type),
                }
            }
        }
    }

    fn int_arg(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<u64, Error> {
        self.eval_arg(frame, cur)?.as_integer().ok_or(Error::Type)
    }

    fn binary_int(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
        f: impl FnOnce(u64, u64) -> Result<u64, Error>,
    ) -> Result<Value, Error> {
        let a = self.int_arg(frame, cur)?;
        let b = self.int_arg(frame, cur)?;
        let r = f(a, b)?;
        self.store_target(frame, cur, Value::Integer(r))
    }

    fn eval_op(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>, op: u8) -> Result<Value, Error> {
        match op {
            0x70 => {
                // Store (TermArg, SuperName)
                let v = self.eval_arg(frame, cur)?;
                self.store_target(frame, cur, v)
            }
            0x71 => self.ref_of(frame, cur),
            0x72 => self.binary_int(frame, cur, |a, b| Ok(a.wrapping_add(b))),
            0x73 => {
                // Concatenate (Data, Data, Target)
                let a = self.eval_arg(frame, cur)?;
                let b = self.eval_arg(frame, cur)?;
                let v = self.concat(a, b)?;
                self.store_target(frame, cur, v)
            }
            0x74 => self.binary_int(frame, cur, |a, b| Ok(a.wrapping_sub(b))),
            0x75 => self.inc_dec(frame, cur, true),
            0x76 => self.inc_dec(frame, cur, false),
            0x77 => self.binary_int(frame, cur, |a, b| Ok(a.wrapping_mul(b))),
            0x78 => {
                // Divide (Dividend, Divisor, Remainder, Quotient)
                let a = self.int_arg(frame, cur)?;
                let b = self.int_arg(frame, cur)?;
                if b == 0 {
                    return Err(Error::DivideByZero);
                }
                self.store_target(frame, cur, Value::Integer(a % b))?;
                self.store_target(frame, cur, Value::Integer(a / b))
            }
            0x79 => self.binary_int(frame, cur, |a, b| Ok(a.wrapping_shl((b & 63) as u32))),
            0x7A => self.binary_int(frame, cur, |a, b| Ok(a.wrapping_shr((b & 63) as u32))),
            0x7B => self.binary_int(frame, cur, |a, b| Ok(a & b)),
            0x7C => self.binary_int(frame, cur, |a, b| Ok(!(a & b))),
            0x7D => self.binary_int(frame, cur, |a, b| Ok(a | b)),
            0x7E => self.binary_int(frame, cur, |a, b| Ok(!(a | b))),
            0x7F => self.binary_int(frame, cur, |a, b| Ok(a ^ b)),
            0x80 => {
                // Not (Operand, Target)
                let a = self.int_arg(frame, cur)?;
                self.store_target(frame, cur, Value::Integer(!a))
            }
            0x81 => {
                // FindSetLeftBit
                let a = self.int_arg(frame, cur)?;
                let r = if a == 0 {
                    0
                } else {
                    64 - u64::from(a.leading_zeros())
                };
                self.store_target(frame, cur, Value::Integer(r))
            }
            0x82 => {
                // FindSetRightBit
                let a = self.int_arg(frame, cur)?;
                let r = if a == 0 {
                    0
                } else {
                    u64::from(a.trailing_zeros()) + 1
                };
                self.store_target(frame, cur, Value::Integer(r))
            }
            0x83 => {
                // DerefOf (ObjReference)
                let v = self.eval_arg(frame, cur)?;
                self.deref(frame, v)
            }
            0x84 => {
                // ConcatenateResTemplate (BufData, BufData, Target)
                let a = self.eval_arg(frame, cur)?;
                let b = self.eval_arg(frame, cur)?;
                let Value::Buffer(mut out) = a else {
                    return Err(Error::Type);
                };
                let Value::Buffer(more) = b else {
                    return Err(Error::Type);
                };
                if out.len() >= 2 && out[out.len() - 2] == 0x79 && out[out.len() - 1] == 0x00 {
                    out.truncate(out.len() - 2);
                }
                if out.len() + more.len() > self.limits.max_buffer {
                    return Err(Error::TooLarge);
                }
                out.extend_from_slice(&more);
                self.store_target(frame, cur, Value::Buffer(out))
            }
            0x85 => {
                // Mod (Dividend, Divisor, Target)
                let a = self.int_arg(frame, cur)?;
                let b = self.int_arg(frame, cur)?;
                if b == 0 {
                    return Err(Error::DivideByZero);
                }
                self.store_target(frame, cur, Value::Integer(a % b))
            }
            0x86 => {
                // Notify (NotifyObject, NotifyValue)
                self.consume_supername_token(frame, cur)?;
                let _ = self.eval_arg(frame, cur)?;
                Ok(Value::Integer(0))
            }
            0x87 => self.size_of(frame, cur),
            0x88 => self.index(frame, cur),
            0x89 => self.match_op(frame, cur),
            0x8A | 0x8B | 0x8C | 0x8D | 0x8F => self.create_field(frame, cur, op),
            0x8E => self.object_type(frame, cur),
            0x90 | 0x91 => {
                // LAnd, LOr
                let a = self.eval_arg(frame, cur)?;
                let b = self.eval_arg(frame, cur)?;
                let r = if op == 0x90 {
                    truthy(&a) && truthy(&b)
                } else {
                    truthy(&a) || truthy(&b)
                };
                Ok(Value::Integer(u64::from(r)))
            }
            0x92 => {
                // LNot; LNotEqual, LLessEqual and LGreaterEqual are LNot of a comparison.
                if matches!(cur.peek(), Some(0x93..=0x95)) {
                    let cmp = cur.next_u8()?;
                    let a = self.eval_arg(frame, cur)?;
                    let b = self.eval_arg(frame, cur)?;
                    let r = compare(cmp, &a, &b);
                    Ok(Value::Integer(u64::from(!r)))
                } else {
                    let a = self.eval_arg(frame, cur)?;
                    Ok(Value::Integer(u64::from(!truthy(&a))))
                }
            }
            0x93..=0x95 => {
                // LEqual, LGreater, LLess
                let a = self.eval_arg(frame, cur)?;
                let b = self.eval_arg(frame, cur)?;
                Ok(Value::Integer(u64::from(compare(op, &a, &b))))
            }
            0x96..=0x99 => self.conversion_op(frame, cur, op),
            0x9C => self.string_op(frame, cur),
            0x9D => {
                // CopyObject (TermArg, SimpleName)
                let v = self.eval_arg(frame, cur)?;
                self.store_target(frame, cur, v)
            }
            0x9E => self.mid(frame, cur),
            _ => Err(Error::BadOpcode(op)),
        }
    }

    fn eval_ext(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        cur.next_u8()?;
        let ext = cur.next_u8()?;
        match ext {
            0x12 => self.cond_ref_of(frame, cur),
            0x13 => {
                // CreateField (SourceBuff, BitIndex, NumBits, NameString)
                let (source, base) = self.eval_create_base(frame, cur)?;
                let bit = self.int_arg(frame, cur)?;
                let bits = self.int_arg(frame, cur)?;
                let name = cur.name_string()?;
                let path = name.resolve_decl(&frame.scope)?;
                self.insert_buffer_field(frame, &source, base, bit, bits, path)
            }
            0x1F => {
                // LoadTable: six TermArgs, not supported.
                for _ in 0..6 {
                    let _ = self.eval_arg(frame, cur)?;
                }
                Err(Error::Unsupported(0x5B1F))
            }
            0x20 => {
                // Load (NameString, SuperName): not supported.
                let _ = cur.name_string()?;
                self.consume_supername_token(frame, cur)?;
                Err(Error::Unsupported(0x5B20))
            }
            0x21 | 0x22 => {
                // Stall, Sleep: no timing here, consume the argument.
                let _ = self.eval_arg(frame, cur)?;
                Ok(Value::Integer(0))
            }
            0x23 => {
                // Acquire (MutexObject, Timeout): single-threaded, always acquired.
                self.consume_supername_token(frame, cur)?;
                cur.u16()?;
                Ok(Value::Integer(0))
            }
            0x24 | 0x26 | 0x27 | 0x2A => {
                // Signal, Reset, Release, Unload.
                self.consume_supername_token(frame, cur)?;
                Ok(Value::Integer(0))
            }
            0x25 => {
                // Wait (EventObject, Timeout): events never block here.
                self.consume_supername_token(frame, cur)?;
                let _ = self.eval_arg(frame, cur)?;
                Ok(Value::Integer(0))
            }
            0x28 => {
                // FromBCD
                let v = self.int_arg(frame, cur)?;
                let mut out = 0u64;
                let mut mul = 1u64;
                let mut x = v;
                for _ in 0..16 {
                    if x == 0 {
                        break;
                    }
                    out = out.wrapping_add((x & 0x0f).wrapping_mul(mul));
                    mul = mul.wrapping_mul(10);
                    x >>= 4;
                }
                self.store_target(frame, cur, Value::Integer(out))
            }
            0x29 => {
                // ToBCD
                let v = self.int_arg(frame, cur)?;
                let mut out = 0u64;
                let mut shift = 0u32;
                let mut x = v;
                while x != 0 && shift < 16 {
                    out |= (x % 10) << (4 * shift);
                    x /= 10;
                    shift += 1;
                }
                self.store_target(frame, cur, Value::Integer(out))
            }
            0x30 => Ok(Value::Integer(2)),    // Revision
            0x31 => Ok(Value::Uninitialized), // Debug
            0x32 => Err(Error::Fatal),
            0x33 => Ok(Value::Integer(0)), // Timer
            _ => Err(Error::Unsupported(0x5B00 | u16::from(ext))),
        }
    }

    fn cond_ref_of(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        let found = match op {
            0x60..=0x67 => {
                cur.next_u8()?;
                Some(Reference::Local(op - 0x60))
            }
            0x68..=0x6E => {
                cur.next_u8()?;
                Some(Reference::Arg(op - 0x68))
            }
            0x5B => {
                cur.next_u8()?;
                let ext = cur.next_u8()?;
                if ext == 0x31 {
                    None
                } else {
                    return Err(Error::Unsupported(0x5B00 | u16::from(ext)));
                }
            }
            _ if starts_name(op) => {
                let name = cur.name_string()?;
                self.locate(frame, &name)
                    .map(|located| Reference::Name(located_path(located)))
            }
            _ => return Err(Error::BadTarget),
        };
        if let Some(r) = found {
            self.store_target(frame, cur, Value::Reference(r))?;
            Ok(Value::Integer(1))
        } else {
            self.consume_target(frame, cur)?;
            Ok(Value::Integer(0))
        }
    }

    fn ref_of(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            0x60..=0x67 => {
                cur.next_u8()?;
                Ok(Value::Reference(Reference::Local(op - 0x60)))
            }
            0x68..=0x6E => {
                cur.next_u8()?;
                Ok(Value::Reference(Reference::Arg(op - 0x68)))
            }
            0x5B => {
                cur.next_u8()?;
                let ext = cur.next_u8()?;
                if ext == 0x31 {
                    Ok(Value::Reference(Reference::Value(Box::new(
                        Value::Uninitialized,
                    ))))
                } else {
                    Err(Error::Unsupported(0x5B00 | u16::from(ext)))
                }
            }
            _ if starts_name(op) => {
                let name = cur.name_string()?;
                let located = self.locate(frame, &name).ok_or(Error::NotFound)?;
                Ok(Value::Reference(Reference::Name(located_path(located))))
            }
            _ => {
                let v = self.eval_arg(frame, cur)?;
                Ok(Value::Reference(Reference::Value(Box::new(v))))
            }
        }
    }

    fn deref(&mut self, frame: &mut Frame, value: Value) -> Result<Value, Error> {
        match value {
            Value::Reference(Reference::Name(p)) => self.read_path(frame, &p, 0),
            Value::Reference(Reference::Local(i)) => frame
                .locals
                .get(usize::from(i))
                .cloned()
                .ok_or(Error::BadTarget),
            Value::Reference(Reference::Arg(i)) => frame
                .args
                .get(usize::from(i))
                .cloned()
                .ok_or(Error::BadTarget),
            Value::Reference(Reference::Index(container, index)) => index_into(&container, index),
            Value::Reference(Reference::Value(v)) => Ok(*v),
            Value::Reference(Reference::Unresolved { scope, name }) => {
                let p = self.ns.resolve(&scope, &name).ok_or(Error::NotFound)?;
                self.read_path(frame, &p, 0)
            }
            other => Ok(other),
        }
    }

    fn parse_target_supername(&self, frame: &Frame, cur: &mut Cursor<'_>) -> Result<Target, Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            0x60..=0x67 => {
                cur.next_u8()?;
                Ok(Target::Local(op - 0x60))
            }
            0x68..=0x6E => {
                cur.next_u8()?;
                Ok(Target::Arg(op - 0x68))
            }
            _ if starts_name(op) => {
                let name = cur.name_string()?;
                let located = self.locate(frame, &name).ok_or(Error::NotFound)?;
                Ok(Target::Path(located_path(located)))
            }
            _ => Err(Error::BadTarget),
        }
    }

    fn read_target(&self, frame: &Frame, target: &Target) -> Result<Value, Error> {
        match target {
            Target::Local(i) => frame
                .locals
                .get(usize::from(*i))
                .cloned()
                .ok_or(Error::BadTarget),
            Target::Arg(i) => frame
                .args
                .get(usize::from(*i))
                .cloned()
                .ok_or(Error::BadTarget),
            Target::Path(p) => self.read_path(frame, p, 0),
        }
    }

    fn write_target(
        &mut self,
        frame: &mut Frame,
        target: &Target,
        value: Value,
    ) -> Result<Value, Error> {
        match target {
            Target::Local(i) => {
                let slot = frame
                    .locals
                    .get_mut(usize::from(*i))
                    .ok_or(Error::BadTarget)?;
                *slot = value.clone();
                Ok(value)
            }
            Target::Arg(i) => {
                let slot = frame
                    .args
                    .get_mut(usize::from(*i))
                    .ok_or(Error::BadTarget)?;
                *slot = value.clone();
                Ok(value)
            }
            Target::Path(p) => {
                self.write_path(frame, p, value.clone())?;
                Ok(value)
            }
        }
    }

    fn inc_dec(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
        inc: bool,
    ) -> Result<Value, Error> {
        let target = self.parse_target_supername(frame, cur)?;
        let v = self.read_target(frame, &target)?;
        let n = v.as_integer().ok_or(Error::Type)?;
        let r = if inc {
            n.wrapping_add(1)
        } else {
            n.wrapping_sub(1)
        };
        self.write_target(frame, &target, Value::Integer(r))
    }

    fn store_target(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
        value: Value,
    ) -> Result<Value, Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            // `Store (x, Index (PKG, n))`: the element is put into the container itself.
            0x88 => {
                cur.next_u8()?;
                let container = self.parse_target_supername(frame, cur)?;
                let index = self.int_arg(frame, cur)?;
                let index = usize::try_from(index).map_err(|_| Error::OutOfRange)?;
                self.consume_target(frame, cur)?;
                let mut held = self.read_target(frame, &container)?;
                match &mut held {
                    Value::Package(elements) => {
                        *elements.get_mut(index).ok_or(Error::OutOfRange)? = value.clone();
                    }
                    Value::Buffer(bytes) => {
                        let byte = value.as_integer().ok_or(Error::Type)?;
                        *bytes.get_mut(index).ok_or(Error::OutOfRange)? = byte as u8;
                    }
                    _ => return Err(Error::Type),
                }
                self.write_target(frame, &container, held)?;
                Ok(value)
            }
            0x00 => {
                cur.next_u8()?;
                Ok(value)
            }
            0x60..=0x67 => {
                cur.next_u8()?;
                frame.locals[usize::from(op - 0x60)] = value.clone();
                Ok(value)
            }
            0x68..=0x6E => {
                cur.next_u8()?;
                frame.args[usize::from(op - 0x68)] = value.clone();
                Ok(value)
            }
            0x5B => {
                cur.next_u8()?;
                let ext = cur.next_u8()?;
                if ext == 0x31 {
                    Ok(value)
                } else {
                    Err(Error::BadTarget)
                }
            }
            _ if starts_name(op) => {
                let name = cur.name_string()?;
                let path = {
                    let located = self.locate(frame, &name).ok_or(Error::NotFound)?;
                    located_path(located)
                };
                self.write_path(frame, &path, value.clone())?;
                Ok(value)
            }
            _ => Err(Error::BadTarget),
        }
    }

    fn consume_target(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<(), Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            0x00 | 0x60..=0x6E => {
                cur.next_u8()?;
            }
            0x5B | 0x71 | 0x83 | 0x88 => {
                let _ = self.eval_arg(frame, cur)?;
            }
            _ if starts_name(op) => {
                let _ = cur.name_string()?;
            }
            _ => return Err(Error::BadTarget),
        }
        Ok(())
    }

    fn consume_supername_token(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
    ) -> Result<(), Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            0x60..=0x6E => {
                cur.next_u8()?;
            }
            0x5B => {
                cur.next_u8()?;
                let ext = cur.next_u8()?;
                if ext != 0x31 {
                    return Err(Error::Unsupported(0x5B00 | u16::from(ext)));
                }
            }
            0x71 | 0x83 | 0x88 => {
                let _ = self.eval_arg(frame, cur)?;
            }
            _ if starts_name(op) => {
                let _ = cur.name_string()?;
            }
            _ => return Err(Error::BadTarget),
        }
        Ok(())
    }

    fn size_of(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        let value = if starts_name(op) {
            let name = cur.name_string()?;
            let located = self.locate(frame, &name).ok_or(Error::NotFound)?;
            let path = located_path(located);
            if let Some(Object::Field(FieldLocation::Region { bits, .. })) = self.ns.lookup(&path) {
                return Ok(Value::Integer(u64::from(*bits)));
            }
            self.read_path(frame, &path, 0)?
        } else {
            self.eval_arg(frame, cur)?
        };
        match value {
            Value::String(b) | Value::Buffer(b) => Ok(Value::Integer(b.len() as u64)),
            Value::Package(p) => Ok(Value::Integer(p.len() as u64)),
            _ => Err(Error::Type),
        }
    }

    fn index(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let container = self.eval_arg(frame, cur)?;
        let index = self.int_arg(frame, cur)?;
        let index = usize::try_from(index).map_err(|_| Error::OutOfRange)?;
        let len = match &container {
            Value::Buffer(b) | Value::String(b) => b.len(),
            Value::Package(p) => p.len(),
            _ => return Err(Error::Type),
        };
        if index >= len {
            return Err(Error::OutOfRange);
        }
        let reference = Value::Reference(Reference::Index(Box::new(container), index));
        self.store_target(frame, cur, reference)
    }

    fn match_op(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let package = self.eval_arg(frame, cur)?;
        let Value::Package(elems) = package else {
            return Err(Error::Type);
        };
        let op1 = cur.next_u8()?;
        let v1 = self.eval_arg(frame, cur)?;
        let op2 = cur.next_u8()?;
        let v2 = self.eval_arg(frame, cur)?;
        let start = usize::try_from(self.int_arg(frame, cur)?).unwrap_or(usize::MAX);
        for (i, element) in elems.iter().enumerate().skip(start) {
            if match_operand(op1, element, &v1) && match_operand(op2, element, &v2) {
                return Ok(Value::Integer(i as u64));
            }
        }
        Ok(Value::Integer(u64::MAX))
    }

    fn eval_create_base(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
    ) -> Result<(Value, Base), Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        match op {
            0x60..=0x67 => {
                let i = op - 0x60;
                cur.next_u8()?;
                let v = frame.locals[usize::from(i)].clone();
                Ok((v, Base::Local(i)))
            }
            0x68..=0x6E => {
                let i = op - 0x68;
                cur.next_u8()?;
                let v = frame.args[usize::from(i)].clone();
                Ok((v, Base::Arg(i)))
            }
            _ if starts_name(op) => {
                let name = cur.name_string()?;
                let local = frame;
                let located = self.locate(local, &name).ok_or(Error::NotFound)?;
                let path = located_path(located);
                let v = self.read_path(local, &path, 0)?;
                Ok((v, Base::Path(path)))
            }
            _ => Err(Error::Type),
        }
    }

    fn insert_buffer_field(
        &mut self,
        frame: &mut Frame,
        source: &Value,
        base: Base,
        bit: u64,
        bits: u64,
        path: Path,
    ) -> Result<Value, Error> {
        let Value::Buffer(bytes) = source else {
            return Err(Error::Type);
        };
        let bit = usize::try_from(bit).map_err(|_| Error::OutOfRange)?;
        let bits = usize::try_from(bits).map_err(|_| Error::OutOfRange)?;
        if bits == 0 || bits > 64 {
            return Err(Error::OutOfRange);
        }
        let total = bytes.len().checked_mul(8).ok_or(Error::OutOfRange)?;
        if bit.checked_add(bits).is_none_or(|end| end > total) {
            return Err(Error::OutOfRange);
        }
        frame.slots.insert(
            path,
            Slot::BufferField {
                base,
                bit_offset: bit,
                bits,
            },
        );
        Ok(Value::Integer(0))
    }

    fn create_field(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
        op: u8,
    ) -> Result<Value, Error> {
        let (bits, bit_index) = match op {
            0x8A => (32u64, false),
            0x8B => (16, false),
            0x8C => (8, false),
            0x8D => (1, true),
            0x8F => (64, false),
            _ => return Err(Error::BadOpcode(op)),
        };
        let (source, base) = self.eval_create_base(frame, cur)?;
        let index = self.int_arg(frame, cur)?;
        let name = cur.name_string()?;
        let path = name.resolve_decl(&frame.scope)?;
        let bit = if bit_index {
            index
        } else {
            index.checked_mul(8).ok_or(Error::OutOfRange)?
        };
        self.insert_buffer_field(frame, &source, base, bit, bits, path)
    }

    fn object_type(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let op = cur.peek().ok_or(Error::Truncated)?;
        let code = match op {
            0x60..=0x67 => {
                cur.next_u8()?;
                frame.locals[usize::from(op - 0x60)].type_code()
            }
            0x68..=0x6E => {
                cur.next_u8()?;
                frame.args[usize::from(op - 0x68)].type_code()
            }
            0x5B => {
                cur.next_u8()?;
                let ext = cur.next_u8()?;
                if ext != 0x31 {
                    return Err(Error::Unsupported(0x5B00 | u16::from(ext)));
                }
                16
            }
            0x71 | 0x83 | 0x88 => self.eval_arg(frame, cur)?.type_code(),
            _ if starts_name(op) => {
                let name = cur.name_string()?;
                let Some(located) = self.locate(frame, &name) else {
                    return Ok(Value::Integer(0));
                };
                match located {
                    Located::Slot(path) => match frame.slots.get(&path) {
                        Some(Slot::Value(v)) => v.type_code(),
                        Some(Slot::BufferField { .. }) => 14,
                        None => 0,
                    },
                    Located::Global(path) => self.globals.get(&path).map_or(0, |v| v.type_code()),
                    Located::Namespace(path) => self.ns.lookup(&path).map_or(0, |o| o.type_code()),
                }
            }
            _ => return Err(Error::BadTarget),
        };
        Ok(Value::Integer(u64::from(code)))
    }

    fn concat(&self, a: Value, b: Value) -> Result<Value, Error> {
        let both_string = matches!((&a, &b), (Value::String(_), Value::String(_)));
        let mut out = Vec::new();
        for v in [a, b] {
            let bytes = match v {
                Value::String(s) | Value::Buffer(s) => s,
                Value::Integer(i) => integer_to_minimal_bytes(i),
                _ => return Err(Error::Type),
            };
            if out.len() + bytes.len() > self.limits.max_buffer {
                return Err(Error::TooLarge);
            }
            out.extend_from_slice(&bytes);
        }
        Ok(if both_string {
            Value::String(out)
        } else {
            Value::Buffer(out)
        })
    }

    fn to_integer_value(&self, value: &Value) -> Result<u64, Error> {
        match value {
            Value::Integer(v) => Ok(*v),
            Value::String(b) | Value::Buffer(b) => Ok(parse_int_text(b)),
            _ => Err(Error::Type),
        }
    }

    fn to_buffer_value(&self, value: &Value) -> Result<Vec<u8>, Error> {
        match value {
            Value::Integer(v) => Ok(v.to_le_bytes().to_vec()),
            Value::Buffer(b) | Value::String(b) => Ok(b.clone()),
            _ => Err(Error::Type),
        }
    }

    fn conversion_op(
        &mut self,
        frame: &mut Frame,
        cur: &mut Cursor<'_>,
        op: u8,
    ) -> Result<Value, Error> {
        let operand = self.eval_arg(frame, cur)?;
        let result = match op {
            0x96 => Value::Buffer(self.to_buffer_value(&operand)?),
            0x97 => Value::String(match &operand {
                Value::Integer(v) => decimal_string(*v),
                Value::String(b) | Value::Buffer(b) => b.clone(),
                _ => return Err(Error::Type),
            }),
            0x98 => Value::String(match &operand {
                Value::Integer(v) => hex_string(*v),
                Value::String(b) | Value::Buffer(b) => b.clone(),
                _ => return Err(Error::Type),
            }),
            0x99 => Value::Integer(self.to_integer_value(&operand)?),
            _ => return Err(Error::BadOpcode(op)),
        };
        self.store_target(frame, cur, result)
    }

    fn string_op(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let operand = self.eval_arg(frame, cur)?;
        let length = self.int_arg(frame, cur)?;
        let bytes = match operand {
            Value::Buffer(b) | Value::String(b) => slice_bytes(&b, 0, length),
            Value::Integer(v) => slice_bytes(&decimal_string(v), 0, length),
            _ => return Err(Error::Type),
        };
        self.store_target(frame, cur, Value::String(bytes))
    }

    fn mid(&mut self, frame: &mut Frame, cur: &mut Cursor<'_>) -> Result<Value, Error> {
        let source = self.eval_arg(frame, cur)?;
        let index = usize::try_from(self.int_arg(frame, cur)?).unwrap_or(usize::MAX);
        let length = self.int_arg(frame, cur)?;
        let result = match source {
            Value::Buffer(b) => Value::Buffer(slice_bytes(&b, index, length)),
            Value::String(s) => Value::String(slice_bytes(&s, index, length)),
            _ => return Err(Error::Type),
        };
        self.store_target(frame, cur, result)
    }
}
