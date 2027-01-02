// SPDX-License-Identifier: Apache-2.0
//! Runs the steps of functions. Calls between functions of a script do not call anything
//! here inside itself, so that they may be deep, and be set aside and taken up again.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::ToString;
use alloc::vec::Vec;

use super::ast::Kind as FuncKind;
use super::code::{Code, Op};
use super::math;
use super::names::n;
use super::text::Text;
use super::value::{
    ALL, Aside, CHANGE, Closure, Fault, Field, FieldKind, Generator, HIDDEN, Id, Key, Kind, Marker,
    NONE, Res, Value, WRITE, Walk, WalkKind,
};
use super::vm::{DEEPEST, Err, Vm, sym, to_i32};

#[derive(Debug, Clone, Copy)]
struct Try {
    to: u32,
    height: u32,
    /// Whether it is a `finally`, which is told why it is come to.
    last: bool,
}

/// A call that is under way.
#[derive(Debug, Clone)]
pub struct Frame {
    pub code: Rc<Code>,
    pub ups: Rc<[u32]>,
    pub func: Id,
    pub home: Id,
    pub this: Value,
    pub new_target: Value,
    /// Where on the stack its variables begin.
    pub base: usize,
    pub pc: u32,
    tries: Vec<Try>,
    /// The generator, or what stands for an `async` call.
    pub gen_id: Id,
    /// Whether it makes an object with `new`.
    pub makes: bool,
}

impl Frame {
    pub fn see(&self, m: &mut Marker) {
        self.ups.iter().for_each(|&u| m.cell(u));
        m.id(self.func);
        m.id(self.home);
        m.id(self.gen_id);
        m.see(&self.this);
        m.see(&self.new_target);
        see_code(&self.code, m);
    }
}

fn see_code(_: &Code, _: &mut Marker) {
    // The constants of a function are texts and numbers, which nobody need speak of.
}

/// How something set aside is taken up again.
#[derive(Debug, Clone)]
pub enum Wake {
    Next(Value),
    Throw(Value),
    Return(Value),
}

impl Wake {
    pub fn see(&self, m: &mut Marker) {
        match self {
            Wake::Next(v) | Wake::Throw(v) | Wake::Return(v) => m.see(v),
        }
    }
}

const REASON_THROWN: f64 = 1.0;
const REASON_RETURNED: f64 = 2.0;

/// A copy, soonest of what is a number or an object, as most are.
#[inline(always)]
fn copy(v: &Value) -> Value {
    match v {
        Value::Num(v) => Value::Num(*v),
        Value::Obj(id) => Value::Obj(*id),
        v => v.clone(),
    }
}

impl Vm {
    /// Begins a call of what lies on the stack: `[f this a…]`. Gives the answer when it
    /// is there at once, and else a frame has been put up.
    pub fn enter(&mut self, count: usize) -> Res<Option<Value>> {
        let at = self.stack.len() - count - 2;
        let Value::Obj(id) = self.stack[at] else {
            return self.not_a_function(at, "is not a function");
        };
        match &self.heap.obj(id).kind {
            Kind::Closure(c) => {
                if matches!(c.code.kind, FuncKind::Maker | FuncKind::DerivedMaker) {
                    let name = self.names.text(c.code.name).read();
                    self.stack.truncate(at);
                    return self.type_error(&format!(
                        "Class constructor {name} cannot be invoked without 'new'"
                    ));
                }
                let (code, ups, home) = (c.code.clone(), c.ups.clone(), c.home);
                let mut this = self.stack[at + 1].clone();
                if !code.strict {
                    match this {
                        Value::Obj(_) => {}
                        Value::Undef | Value::Null | Value::Hole => this = Value::Obj(self.global),
                        v => this = Value::Obj(self.to_obj(&v)?),
                    }
                }
                self.put_up(code, ups, (id, home), this, Value::Undef, count)
            }
            Kind::Own(own) => {
                let run = own.run;
                self.run_own(run, count, Value::Undef).map(Some)
            }
            Kind::Bound(b) => {
                let (f, this, first) = (b.0.clone(), b.1.clone(), b.2.clone());
                self.stack[at] = f;
                self.stack[at + 1] = this;
                let more = first.len();
                self.stack.splice(at + 2..at + 2, first);
                self.enter(count + more)
            }
            Kind::Proxy(..) => {
                let args = self.stack.split_off(at + 2);
                let this = self.stack[at + 1].clone();
                let got = self.as_own(|vm| super::proxy::call(vm, id, &this, args));
                self.stack.truncate(at);
                got.map(Some)
            }
            _ => self.not_a_function(at, "is not a function"),
        }
    }

    /// Does something as a function of the machine's own does: what it makes is held on to.
    pub fn as_own<T>(&mut self, f: impl FnOnce(&mut Vm) -> T) -> T {
        let mark = self.kept.len();
        self.own_depth += 1;
        let got = f(self);
        self.own_depth -= 1;
        self.kept.truncate(mark);
        got
    }

    /// The same for `new`: `[f _ a…]`.
    pub fn enter_new(&mut self, count: usize, new_target: Value) -> Res<Option<Value>> {
        let at = self.stack.len() - count - 2;
        let f = self.stack[at].clone();
        let Value::Obj(id) = f else {
            return self.not_a_function(at, "is not a constructor");
        };
        if !self.is_maker(&f) {
            return self.not_a_function(at, "is not a constructor");
        }
        match &self.heap.obj(id).kind {
            Kind::Closure(c) => {
                let (code, ups, home) = (c.code.clone(), c.ups.clone(), c.home);
                let mut this = Value::Hole;
                if code.kind != FuncKind::DerivedMaker {
                    let proto = match self.get_name(&new_target, n::prototype)? {
                        Value::Obj(proto) => proto,
                        _ => self.p.object,
                    };
                    let made = Value::Obj(self.make(proto, Kind::Plain));
                    // Held here while its fields are given their values.
                    self.stack[at + 1] = made.clone();
                    if code.kind == FuncKind::Maker {
                        self.give_fields(id, &made)?;
                    }
                    this = made;
                }
                let got = self.put_up(code, ups, (id, home), this, new_target, count)?;
                if let Some(frame) = self.frames.last_mut() {
                    frame.makes = true;
                }
                Ok(got)
            }
            Kind::Own(own) => {
                let run = own.run;
                self.run_own(run, count, new_target).map(Some)
            }
            Kind::Bound(b) => {
                let (to, first) = (b.0.clone(), b.2.clone());
                let target = if self.same(&new_target, &f) {
                    to.clone()
                } else {
                    new_target
                };
                self.stack[at] = to;
                let more = first.len();
                self.stack.splice(at + 2..at + 2, first);
                self.enter_new(count + more, target)
            }
            Kind::Proxy(..) => {
                let args = self.stack.split_off(at + 2);
                let got = self.as_own(|vm| super::proxy::construct(vm, id, args, &new_target));
                self.stack.truncate(at);
                got.map(Some)
            }
            _ => self.not_a_function(at, "is not a constructor"),
        }
    }

    fn not_a_function<T>(&mut self, at: usize, what: &str) -> Res<T> {
        let f = self.stack[at].clone();
        self.stack.truncate(at);
        let said = self
            .what_is_called()
            .unwrap_or_else(|| super::base::show(self, &f));
        self.type_error(&format!("{said} {what}"))
    }

    /// What is called just now, as it is written in the script.
    fn what_is_called(&self) -> Option<alloc::string::String> {
        let frame = self.frames.last()?;
        let at = frame.code.place(frame.pc.saturating_sub(1)) as usize;
        let src = &frame.code.script.text;
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '#');
        if src.get(at..)?.starts_with("new ") {
            let rest = &src[at + 4..];
            let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
            return (end > 0).then(|| rest[..end].to_string());
        }
        let before = src.get(..at)?;
        let before = before.strip_suffix("?.").unwrap_or(before);
        let mut from = before.len();
        for c in before.chars().rev() {
            if !word(c) {
                break;
            }
            from -= c.len_utf8();
        }
        let said = before[from..].trim_start_matches('.');
        if said.is_empty() || said.len() == before[from..].len() - 1 {
            return (!said.is_empty()).then(|| format!("(intermediate value).{said}"));
        }
        Some(said.to_string())
    }

    fn put_up(
        &mut self,
        code: Rc<Code>,
        ups: Rc<[u32]>,
        (func, home): (Id, Id),
        this: Value,
        new_target: Value,
        count: usize,
    ) -> Res<Option<Value>> {
        let base = self.stack.len() - count;
        if self.frames.len() >= DEEPEST {
            self.stack.truncate(base - 2);
            return self.fail(Err::Range, "Maximum call stack size exceeded");
        }
        let params = code.params as usize;
        let mut rest = None;
        let mut arguments = None;
        if code.rest.is_some() {
            let all = self.stack[(base + params).min(self.stack.len())..].to_vec();
            rest = Some(self.list(all));
        }
        if code.arguments.is_some() {
            let all = self.stack[base..].to_vec();
            let id = self.make(self.p.object, Kind::Arguments(all));
            let walk = Value::Obj(self.p.list_values);
            let props = &mut self.heap.obj_mut(id).props;
            props.add(Key::Sym(sym::ITERATOR), walk, HIDDEN);
            arguments = Some(Value::Obj(id));
        }
        self.stack.truncate(base + params);
        self.stack.resize(base + code.locals as usize, Value::Undef);
        if let (Some(slot), Some(v)) = (code.rest, rest) {
            self.stack[base + slot as usize] = v;
        }
        if let (Some(slot), Some(v)) = (code.arguments, arguments) {
            self.stack[base + slot as usize] = v;
        }
        let mut gen_id = NONE;
        if code.is_async && !code.is_generator {
            let promise = super::promise::new(self);
            gen_id = self
                .heap
                .make(NONE, Kind::Generator(Box::new(generator(&code, promise))));
        }
        self.frames.push(Frame {
            code,
            ups,
            func,
            home,
            this,
            new_target,
            base,
            pc: 0,
            tries: Vec::new(),
            gen_id,
            makes: false,
        });
        Ok(None)
    }

    /// Gives a new object the fields of the class `class`.
    fn give_fields(&mut self, class: Id, this: &Value) -> Res<()> {
        let Kind::Closure(c) = &self.heap.obj(class).kind else {
            return Ok(());
        };
        if c.fields.is_empty() {
            return Ok(());
        }
        let Value::Obj(id) = *this else {
            return Ok(());
        };
        let fields = c.fields.clone();
        for field in fields.iter().filter(|f| f.how != FieldKind::Value) {
            let key = self.to_key(&field.key)?;
            let v = self.accessor(id, key, &field.value, field.how);
            self.define(id, key, v, 0);
        }
        for field in fields.iter().filter(|f| f.how == FieldKind::Value) {
            let v = match &field.value {
                Value::Undef => Value::Undef,
                f => self.call(f, this, &[])?,
            };
            let key = self.to_key(&field.key)?;
            self.define(id, key, v, ALL);
        }
        Ok(())
    }

    /// `f` as one half of a property that has two functions, beside the other.
    fn accessor(&self, id: Id, key: Key, f: &Value, how: FieldKind) -> Value {
        if matches!(how, FieldKind::Method | FieldKind::Value) {
            return f.clone();
        }
        let was = self.heap.obj(id).props.get(key).map(|s| s.value.clone());
        let (mut get, mut set) = match was {
            Some(Value::Pair(p)) => (p.0.clone(), p.1.clone()),
            _ => (Value::Undef, Value::Undef),
        };
        match how {
            FieldKind::Get => get = f.clone(),
            _ => set = f.clone(),
        }
        Value::Pair(Rc::new((get, set)))
    }

    /// Takes up again what was set aside.
    pub fn resume(&mut self, id: Id, wake: Wake) -> Res {
        let Kind::Generator(g) = &mut self.heap.obj_mut(id).kind else {
            return self.type_error("next method called on incompatible receiver");
        };
        let Some(aside) = g.aside.take() else {
            return Ok(Value::Undef);
        };
        let started = core::mem::replace(&mut g.started, true);
        g.running = true;
        let stop = self.frames.len();
        self.stack.push(Value::Undef);
        self.stack.push(Value::Undef);
        let Aside { mut frame, stack } = *aside;
        frame.base = self.stack.len();
        self.stack.extend(stack);
        let pc = frame.pc as usize;
        let passes = matches!(frame.code.ops.get(pc), Some(Op::YieldAll(_)))
            || (pc > 0 && matches!(frame.code.ops[pc - 1], Op::YieldPass));
        self.frames.push(frame);
        if started && passes {
            self.pass_on(wake);
            return self.go(stop, None);
        }
        let fault = match wake {
            Wake::Next(v) => {
                if started {
                    self.stack.push(v);
                }
                None
            }
            Wake::Throw(v) => Some(Fault::Throw(v)),
            Wake::Return(v) => Some(Fault::Return(v)),
        };
        self.go(stop, fault)
    }

    /// Sets the call on top aside, in its generator.
    /// `waits`: for something of its own, and not to be asked for more.
    fn set_aside(&mut self, waits: bool) {
        let Some(mut frame) = self.frames.pop() else {
            return;
        };
        let stack = self.stack.split_off(frame.base);
        self.stack.truncate(frame.base - 2);
        let id = frame.gen_id;
        frame.base = 0;
        if let Kind::Generator(g) = &mut self.heap.obj_mut(id).kind {
            g.running = waits;
            g.aside = Some(Box::new(Aside { frame, stack }));
        }
    }

    /// The call on top is over with `v`, which is made what its caller is to see.
    fn leave(&mut self, v: Value) -> Res {
        let Some(frame) = self.frames.pop() else {
            return Ok(v);
        };
        self.stack.truncate(frame.base - 2);
        if frame.gen_id != NONE {
            // On the stack while it is seen to: what is called may let go of it else.
            self.stack.push(v.clone());
            self.stack.push(Value::Obj(frame.gen_id));
            let got = super::promise::ended(self, frame.gen_id, Ok(v));
            let len = self.stack.len();
            self.stack.truncate(len - 2);
            return got;
        }
        if frame.makes && !matches!(v, Value::Obj(_)) {
            return Ok(frame.this);
        }
        Ok(v)
    }

    /// Goes to where `fault` is caught. `Ok(Some)` when what `stop` waits for is over
    /// all the same.
    fn unwind(&mut self, fault: Fault, stop: usize) -> Res<Option<Value>> {
        loop {
            let Some(frame) = self.frames.last_mut() else {
                return Err(fault);
            };
            let mut found = None;
            while let Some(t) = frame.tries.pop() {
                let fits = match &fault {
                    Fault::Throw(_) => true,
                    Fault::Return(_) => t.last,
                    Fault::Stop(_) => false,
                };
                if fits {
                    found = Some(t);
                    break;
                }
            }
            if let Some(t) = found {
                frame.pc = t.to;
                let height = frame.base + t.height as usize;
                self.stack.truncate(height);
                let (v, reason) = match fault {
                    Fault::Return(v) => (v, REASON_RETURNED),
                    Fault::Throw(v) => (v, REASON_THROWN),
                    Fault::Stop(_) => (Value::Undef, REASON_THROWN),
                };
                self.stack.push(v);
                if t.last {
                    self.stack.push(Value::Num(reason));
                }
                return Ok(None);
            }
            let v = match (&fault, frame.gen_id != NONE) {
                (Fault::Return(v), _) => {
                    let v = v.clone();
                    self.leave(v)?
                }
                (Fault::Throw(v), true) if frame.code.is_async => {
                    let (id, base, v) = (frame.gen_id, frame.base, v.clone());
                    self.frames.pop();
                    self.stack.truncate(base - 2);
                    self.stack.push(v.clone());
                    self.stack.push(Value::Obj(id));
                    let got = super::promise::ended(self, id, Err(v));
                    let len = self.stack.len();
                    self.stack.truncate(len - 2);
                    got?
                }
                _ => {
                    let (id, base) = (frame.gen_id, frame.base);
                    self.frames.pop();
                    self.stack.truncate(base - 2);
                    if id != NONE
                        && let Kind::Generator(g) = &mut self.heap.obj_mut(id).kind
                    {
                        g.running = false;
                    }
                    if self.frames.len() <= stop {
                        return Err(fault);
                    }
                    continue;
                }
            };
            if self.frames.len() <= stop {
                return Ok(Some(v));
            }
            self.stack.push(v);
            return Ok(None);
        }
    }

    /// Runs until `stop` calls are left, and gives what the one above them gave.
    pub fn run(&mut self, stop: usize, first: Option<Fault>) -> Res {
        let mut fault = first;
        loop {
            if let Some(f) = fault.take()
                && let Some(v) = self.unwind(f, stop)?
            {
                return Ok(v);
            }
            match self.steps(stop) {
                Ok(v) => return Ok(v),
                Err(f) => fault = Some(f),
            }
        }
    }

    fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or(Value::Undef)
    }

    /// The value `down` places below the top.
    fn top(&self, down: usize) -> &Value {
        &self.stack[self.stack.len() - 1 - down]
    }

    #[inline]
    /// Drops the `count` values on top and puts `v` in their place.
    fn give(&mut self, count: usize, v: Value) {
        for _ in 1..count {
            self.stack.pop();
        }
        if let Some(last) = self.stack.last_mut() {
            *last = v;
        }
    }

    #[allow(clippy::too_many_lines)]
    fn steps(&mut self, stop: usize) -> Res {
        'frame: loop {
            let Some(frame) = self.frames.last() else {
                return Ok(Value::Undef);
            };
            let code = frame.code.clone();
            let ups = frame.ups.clone();
            let base = frame.base;
            let here = self.frames.len() - 1;
            let mut pc = frame.pc as usize;

            macro_rules! save {
                () => {
                    self.frames[here].pc = pc as u32
                };
            }
            // What may go wrong, or run something else, leaves word of where it was.
            macro_rules! tri {
                ($e:expr) => {{
                    save!();
                    match $e {
                        Ok(v) => v,
                        Err(f) => return Err(f),
                    }
                }};
            }
            macro_rules! count {
                () => {
                    if self.fuel == 0 {
                        return Err(Fault::Stop("script took too long"));
                    }
                    self.fuel -= 1;
                    if self.is_full() {
                        save!();
                        self.collect();
                        if self.heap.live() > super::MOST_OBJECTS || self.heap.bytes > self.room {
                            return Err(Fault::Stop("script used too much memory"));
                        }
                    }
                };
            }
            macro_rules! jump {
                ($to:expr) => {{
                    let to = $to as usize;
                    if to < pc {
                        count!();
                    }
                    pc = to;
                }};
            }
            macro_rules! numbers {
                ($f:expr, $slow:expr) => {{
                    if let [.., Value::Num(a), Value::Num(b)] = self.stack[..] {
                        let v = $f(a, b);
                        self.stack.pop();
                        if let Some(last) = self.stack.last_mut() {
                            *last = Value::Num(v);
                        }
                    } else {
                        let v = tri!(self.slow_math($slow));
                        self.give(2, v);
                    }
                }};
            }
            macro_rules! wholes {
                ($f:expr, $slow:expr) => {
                    numbers!(|a: f64, b: f64| f64::from($f(to_i32(a), to_i32(b))), $slow)
                };
            }
            macro_rules! compare {
                ($f:expr, $slow:expr) => {{
                    let v = if let [.., Value::Num(a), Value::Num(b)] = self.stack[..] {
                        $f(a, b)
                    } else {
                        tri!(self.slow_compare($slow))
                    };
                    self.give(2, Value::Bool(v));
                }};
            }

            loop {
                let op = code.ops[pc];
                pc += 1;
                match op {
                    Op::Const(at) => self.stack.push(code.consts[at as usize].clone()),
                    Op::Int(v) => self.stack.push(Value::Num(f64::from(v))),
                    Op::Undef => self.stack.push(Value::Undef),
                    Op::Null => self.stack.push(Value::Null),
                    Op::True => self.stack.push(Value::Bool(true)),
                    Op::False => self.stack.push(Value::Bool(false)),
                    Op::Hole => self.stack.push(Value::Hole),
                    Op::Nothing => {}
                    Op::Pop => {
                        self.stack.pop();
                    }
                    Op::Dup => {
                        let v = self.top(0).clone();
                        self.stack.push(v);
                    }
                    Op::Dup2 => {
                        let (a, b) = (self.top(1).clone(), self.top(0).clone());
                        self.stack.push(a);
                        self.stack.push(b);
                    }
                    Op::Swap => {
                        let len = self.stack.len();
                        self.stack.swap(len - 1, len - 2);
                    }
                    Op::LdLoc(at) => {
                        let v = copy(&self.stack[base + at as usize]);
                        self.stack.push(v);
                    }
                    Op::LdLoc2(a, b) => {
                        let v = copy(&self.stack[base + usize::from(a)]);
                        self.stack.push(v);
                        let v = copy(&self.stack[base + usize::from(b)]);
                        self.stack.push(v);
                    }
                    Op::LdLocInt(at, v) => {
                        let of = copy(&self.stack[base + usize::from(at)]);
                        self.stack.push(of);
                        self.stack.push(Value::Num(f64::from(v)));
                    }
                    Op::IncLoc(at) => {
                        if let Value::Num(v) = &mut self.stack[base + at as usize] {
                            *v += 1.0;
                        } else {
                            let v = self.stack[base + at as usize].clone();
                            let v = match tri!(self.to_numeric(&v)) {
                                Value::Big(b) => Value::Big(Rc::new(*b + 1)),
                                Value::Num(v) => Value::Num(v + 1.0),
                                v => v,
                            };
                            self.stack[base + at as usize] = v;
                        }
                    }
                    Op::LdLocT(at) => {
                        let v = self.stack[base + at as usize].clone();
                        if let Value::Hole = v {
                            return tri!(self.no_this());
                        }
                        self.stack.push(v);
                    }
                    Op::StLoc(at) => {
                        let v = self.pop();
                        self.stack[base + at as usize] = v;
                    }
                    Op::TeeLoc(at) => {
                        let v = self.top(0).clone();
                        self.stack[base + at as usize] = v;
                    }
                    Op::LdBox(at) => {
                        let Value::Cell(cell) = self.stack[base + at as usize] else {
                            return Err(Fault::Stop("no box"));
                        };
                        let v = self.heap.cells[cell as usize].clone();
                        if let Value::Hole = v {
                            return tri!(self.too_early(&code, pc));
                        }
                        self.stack.push(v);
                    }
                    Op::StBox(at) => {
                        let Value::Cell(cell) = self.stack[base + at as usize] else {
                            return Err(Fault::Stop("no box"));
                        };
                        if let Value::Hole = self.heap.cells[cell as usize] {
                            return tri!(self.too_early(&code, pc));
                        }
                        let v = self.pop();
                        self.heap.cells[cell as usize] = v;
                    }
                    Op::InitBox(at) => {
                        let v = self.pop();
                        if let Value::Cell(cell) = self.stack[base + at as usize] {
                            self.heap.cells[cell as usize] = v;
                        }
                    }
                    Op::Box(at) => {
                        let at = base + at as usize;
                        let v = core::mem::replace(&mut self.stack[at], Value::Undef);
                        self.stack[at] = Value::Cell(self.heap.cell(v));
                    }
                    Op::NewBox(at) => {
                        self.stack[base + at as usize] = Value::Cell(self.heap.cell(Value::Hole));
                    }
                    Op::Rebox(at) => {
                        let at = base + at as usize;
                        if let Value::Cell(cell) = self.stack[at] {
                            let v = self.heap.cells[cell as usize].clone();
                            self.stack[at] = Value::Cell(self.heap.cell(v));
                        }
                    }
                    Op::LdUp(at) => {
                        let v = self.heap.cells[ups[at as usize] as usize].clone();
                        if let Value::Hole = v {
                            return tri!(self.too_early(&code, pc));
                        }
                        self.stack.push(v);
                    }
                    Op::StUp(at) => {
                        let cell = ups[at as usize] as usize;
                        if let Value::Hole = self.heap.cells[cell] {
                            return tri!(self.too_early(&code, pc));
                        }
                        self.heap.cells[cell] = self.pop();
                    }
                    Op::InitUp(at) => {
                        self.heap.cells[ups[at as usize] as usize] = self.pop();
                    }
                    Op::LdGlobal(name) => {
                        let hint = &code.hints[pc - 1];
                        let slot = self
                            .heap
                            .obj(self.global)
                            .props
                            .slots
                            .get(hint.get() as usize);
                        let v =
                            match slot {
                                Some(s)
                                    if s.key == Key::Name(name)
                                        && !matches!(s.value, Value::Pair(_)) =>
                                {
                                    s.value.clone()
                                }
                                _ => match tri!(self.global_get(name, hint)) {
                                    Some(v) => v,
                                    None => {
                                        let name = self.names.text(name).read();
                                        return tri!(self.fail(
                                            Err::Reference,
                                            &format!("{name} is not defined")
                                        ));
                                    }
                                },
                            };
                        self.stack.push(v);
                    }
                    Op::ToObject => {
                        let v = self.top(0).clone();
                        let id = tri!(self.to_obj(&v));
                        self.give(1, Value::Obj(id));
                    }
                    Op::WithGet(name) | Op::WithCall(name) | Op::WithSet(name) => {
                        let of = self.top(0).clone();
                        if !tri!(self.with_has(&of, name)) {
                            self.stack.pop();
                            pc += 1;
                        } else if matches!(op, Op::WithSet(_)) {
                            let v = self.top(1).clone();
                            tri!(self.set(&of, Key::Name(name), &v, false));
                            self.stack.pop();
                            self.stack.pop();
                        } else {
                            let v = tri!(self.get_name(&of, name));
                            self.give(1, v);
                            if matches!(op, Op::WithCall(_)) {
                                self.stack.push(of);
                            }
                        }
                    }
                    Op::TypeofGlobal(name) => {
                        let v = tri!(self.global_get(name, &code.hints[pc - 1]));
                        let text = self.type_of(&v.unwrap_or(Value::Undef));
                        self.stack.push(Value::Str(Text::from(text)));
                    }
                    Op::StGlobal(name) | Op::StGlobalStrict(name) => {
                        let strict = matches!(op, Op::StGlobalStrict(_));
                        tri!(self.global_set(name, strict));
                        self.stack.pop();
                    }
                    Op::DeclVar(name) => {
                        let global = self.global;
                        if self.heap.obj(global).props.find(Key::Name(name)).is_none() {
                            self.heap.obj_mut(global).props.add(
                                Key::Name(name),
                                Value::Undef,
                                WRITE | super::value::LIST,
                            );
                        }
                    }
                    Op::InitVar(name) => {
                        let v = self.pop();
                        self.put(self.global, name, v);
                    }
                    Op::DeclLex(name) | Op::DeclConst(name) => {
                        if self.lex.contains_key(&name) {
                            let name = self.names.text(name).read();
                            return tri!(self.fail(
                                Err::Syntax,
                                &format!("Identifier '{name}' has already been declared")
                            ));
                        }
                        let cell = self.heap.cell(Value::Hole);
                        self.lex
                            .insert(name, (cell, matches!(op, Op::DeclConst(_))));
                    }
                    Op::InitLex(name) => {
                        let v = self.pop();
                        if let Some((cell, _)) = self.lex.get(&name) {
                            self.heap.cells[*cell as usize] = v;
                        }
                    }
                    Op::ThrowConst(_) => {
                        return tri!(self.type_error("Assignment to constant variable."));
                    }
                    Op::ThrowEarly(name) => {
                        let name = self.names.text(name).read();
                        return tri!(self.fail(
                            Err::Reference,
                            &format!("Cannot access '{name}' before initialization")
                        ));
                    }
                    Op::LdThis => {
                        let v = self.frames[here].this.clone();
                        self.stack.push(v);
                    }
                    Op::LdFunc => {
                        let v = Value::Obj(self.frames[here].func);
                        self.stack.push(v);
                    }
                    Op::LdHome => {
                        let v = match self.frames[here].home {
                            NONE => Value::Undef,
                            id => Value::Obj(id),
                        };
                        self.stack.push(v);
                    }
                    Op::LdNewTarget => {
                        let v = self.frames[here].new_target.clone();
                        self.stack.push(v);
                    }
                    Op::ImportMeta => {
                        let v = tri!(super::module::meta(self, &code.script.url));
                        self.stack.push(v);
                    }

                    // ----- properties -----
                    Op::Get(name) => {
                        let len = self.stack.len();
                        let hint = &code.hints[pc - 1];
                        if let Value::Obj(id) = self.stack[len - 1]
                            && let Some(v) = self.quick(id, name, hint)
                        {
                            self.stack[len - 1] = v;
                            continue;
                        }
                        let of = self.stack[len - 1].clone();
                        let v = tri!(self.get(&of, Key::Name(name)));
                        self.stack[len - 1] = v;
                    }
                    Op::Method(name) => {
                        let len = self.stack.len();
                        let hint = &code.hints[pc - 1];
                        let of = self.stack[len - 1].clone();
                        let holder = match &of {
                            Value::Obj(id) => *id,
                            v => self.proto_of_plain(v),
                        };
                        let quick = match holder {
                            NONE => None,
                            id => self.quick(id, name, hint),
                        };
                        let f = match quick {
                            Some(f) => f,
                            None => tri!(self.get(&of, Key::Name(name))),
                        };
                        self.stack[len - 1] = f;
                        self.stack.push(of);
                    }
                    Op::GetAt => {
                        let v = tri!(self.get_at());
                        self.give(2, v);
                    }
                    Op::MethodAt => {
                        let f = tri!(self.get_at());
                        let len = self.stack.len();
                        self.stack.swap(len - 1, len - 2);
                        self.stack[len - 2] = f;
                    }
                    Op::Set(name) | Op::SetStrict(name) => {
                        let len = self.stack.len();
                        let hint = &code.hints[pc - 1];
                        if let Value::Obj(id) = self.stack[len - 2] {
                            let obj = self.heap.obj(id);
                            let at = hint.get() as usize;
                            if let Some(slot) = obj.props.slots.get(at)
                                && slot.key == Key::Name(name)
                                && slot.flags & WRITE != 0
                                && !matches!(slot.value, Value::Pair(_))
                                && !matches!(obj.kind, Kind::Proxy(..))
                            {
                                let v = self.pop();
                                self.heap.obj_mut(id).props.slots[at].value = v.clone();
                                self.stack[len - 2] = v;
                                continue;
                            }
                        }
                        let (of, v) = (self.top(1).clone(), self.top(0).clone());
                        let strict = matches!(op, Op::SetStrict(_));
                        tri!(self.set(&of, Key::Name(name), &v, strict));
                        if let Value::Obj(id) = of
                            && let Some(at) = self.heap.obj(id).props.find(Key::Name(name))
                        {
                            hint.set(at as u32);
                        }
                        self.give(2, v);
                    }
                    Op::SetAt | Op::SetAtStrict => {
                        tri!(self.set_at(op == Op::SetAtStrict));
                        let v = self.pop();
                        self.give(2, v);
                    }
                    Op::GetSuper => {
                        let (this, home, key) = (
                            self.top(2).clone(),
                            self.top(1).clone(),
                            self.top(0).clone(),
                        );
                        let key = tri!(self.to_key(&key));
                        let v = match tri!(self.above(&home)) {
                            NONE => Value::Undef,
                            id => tri!(self.get_on(id, key, &this)),
                        };
                        self.give(3, v);
                    }
                    Op::SetSuper => {
                        let (this, home, key) = (
                            self.top(3).clone(),
                            self.top(2).clone(),
                            self.top(1).clone(),
                        );
                        let v = self.top(0).clone();
                        let key = tri!(self.to_key(&key));
                        let id = tri!(self.above(&home));
                        if id != NONE {
                            tri!(self.set_on(id, key, &v, &this));
                        }
                        self.give(4, v);
                    }
                    Op::GetPrivate => {
                        let v = tri!(self.get_private());
                        self.give(2, v);
                    }
                    Op::SetPrivate => {
                        tri!(self.set_private());
                        let v = self.pop();
                        self.give(2, v);
                    }
                    Op::HasPrivate => {
                        let has = match (self.top(1), self.top(0)) {
                            (Value::Obj(id), Value::Sym(s)) => {
                                self.heap.obj(*id).props.find(Key::Sym(*s)).is_some()
                            }
                            _ => false,
                        };
                        self.give(2, Value::Bool(has));
                    }
                    Op::Delete(name) | Op::DeleteStrict(name) => {
                        let of = self.top(0).clone();
                        let done = tri!(self.drop_prop(
                            &of,
                            Key::Name(name),
                            matches!(op, Op::DeleteStrict(_))
                        ));
                        self.give(1, Value::Bool(done));
                    }
                    Op::DeleteAt | Op::DeleteAtStrict => {
                        let (of, key) = (self.top(1).clone(), self.top(0).clone());
                        let key = tri!(self.to_key(&key));
                        let done = tri!(self.drop_prop(&of, key, op == Op::DeleteAtStrict));
                        self.give(2, Value::Bool(done));
                    }
                    Op::ToKey => {
                        if !matches!(self.top(0), Value::Str(_) | Value::Num(_) | Value::Sym(_)) {
                            let v = self.top(0).clone();
                            let key = tri!(self.to_key(&v));
                            let v = self.key_value(key);
                            self.give(1, v);
                        }
                    }

                    // ----- sums -----
                    Op::Add => {
                        let len = self.stack.len();
                        match (&self.stack[len - 2], &self.stack[len - 1]) {
                            (Value::Num(a), Value::Num(b)) => {
                                let v = a + b;
                                self.stack.truncate(len - 1);
                                self.stack[len - 2] = Value::Num(v);
                            }
                            (Value::Str(a), Value::Str(b)) => {
                                let (a, b) = (a.clone(), b.clone());
                                let v = tri!(self.join_texts(&a, &b));
                                self.give(2, v);
                            }
                            _ => {
                                let v = tri!(self.slow_add());
                                self.give(2, v);
                            }
                        }
                    }
                    Op::Sub => numbers!(|a, b| a - b, op),
                    Op::Mul => numbers!(|a, b| a * b, op),
                    Op::Div => numbers!(|a, b| a / b, op),
                    Op::Mod => numbers!(rest_of, op),
                    Op::Pow => numbers!(math::pow, op),
                    Op::BitAnd => wholes!(|a, b| a & b, op),
                    Op::BitOr => wholes!(|a, b| a | b, op),
                    Op::Xor => wholes!(|a, b| a ^ b, op),
                    Op::Shl => wholes!(|a: i32, b: i32| a.wrapping_shl(b as u32 & 31), op),
                    Op::Shr => wholes!(|a: i32, b: i32| a.wrapping_shr(b as u32 & 31), op),
                    Op::ShrU => numbers!(
                        |a: f64, b: f64| f64::from((to_i32(a) as u32) >> (to_i32(b) as u32 & 31)),
                        op
                    ),
                    Op::Less => compare!(|a, b| a < b, op),
                    Op::LessEq => compare!(|a, b| a <= b, op),
                    Op::More => compare!(|a, b| a > b, op),
                    Op::MoreEq => compare!(|a, b| a >= b, op),
                    Op::Same => {
                        let v = self.same(self.top(1), self.top(0));
                        self.give(2, Value::Bool(v));
                    }
                    Op::NotSame => {
                        let v = self.same(self.top(1), self.top(0));
                        self.give(2, Value::Bool(!v));
                    }
                    Op::Eq | Op::NotEq => {
                        let (a, b) = (self.top(1).clone(), self.top(0).clone());
                        let v = tri!(self.alike(&a, &b));
                        self.give(2, Value::Bool(v == (op == Op::Eq)));
                    }
                    Op::In => {
                        let (key, of) = (self.top(1).clone(), self.top(0).clone());
                        let Value::Obj(id) = of else {
                            let (key, of) =
                                (super::base::show(self, &key), super::base::show(self, &of));
                            return tri!(self.type_error(&format!(
                                "Cannot use 'in' operator to search for '{key}' in {of}"
                            )));
                        };
                        let key = tri!(self.to_key(&key));
                        let has = tri!(self.has(id, key));
                        self.give(2, Value::Bool(has));
                    }
                    Op::InstanceOf => {
                        let (v, of) = (self.top(1).clone(), self.top(0).clone());
                        let is = tri!(self.instance_of(&v, &of));
                        self.give(2, Value::Bool(is));
                    }
                    Op::Not => {
                        let v = !self.truthy(self.top(0));
                        self.give(1, Value::Bool(v));
                    }
                    Op::Neg => {
                        let v = self.top(0).clone();
                        let v = match tri!(self.to_numeric(&v)) {
                            Value::Big(b) => Value::Big(Rc::new(-*b)),
                            Value::Num(v) => Value::Num(-v),
                            v => v,
                        };
                        self.give(1, v);
                    }
                    Op::BitNot => {
                        let v = self.top(0).clone();
                        let v = match tri!(self.to_numeric(&v)) {
                            Value::Big(b) => Value::Big(Rc::new(!*b)),
                            Value::Num(v) => Value::Num(f64::from(!to_i32(v))),
                            v => v,
                        };
                        self.give(1, v);
                    }
                    Op::Plus => {
                        if !matches!(self.top(0), Value::Num(_)) {
                            let v = self.top(0).clone();
                            let v = tri!(self.to_num(&v));
                            self.give(1, Value::Num(v));
                        }
                    }
                    Op::Typeof => {
                        let text = self.type_of(self.top(0));
                        self.give(1, Value::Str(Text::from(text)));
                    }
                    Op::Inc | Op::Dec => {
                        let by = if matches!(op, Op::Inc) { 1.0 } else { -1.0 };
                        let len = self.stack.len();
                        if let Value::Num(v) = &mut self.stack[len - 1] {
                            *v += by;
                        } else {
                            let v = self.top(0).clone();
                            let v = match tri!(self.to_numeric(&v)) {
                                Value::Big(b) => Value::Big(Rc::new(*b + by as i128)),
                                Value::Num(v) => Value::Num(v + by),
                                v => v,
                            };
                            self.give(1, v);
                        }
                    }
                    Op::ToNumeric => {
                        if !matches!(self.top(0), Value::Num(_)) {
                            let v = self.top(0).clone();
                            let v = tri!(self.to_numeric(&v));
                            self.give(1, v);
                        }
                    }
                    Op::ToText => {
                        if !matches!(self.top(0), Value::Str(_)) {
                            let v = self.top(0).clone();
                            let v = tri!(self.to_text(&v));
                            self.give(1, Value::Str(v));
                        }
                    }

                    // ----- ways -----
                    Op::Jump(to) => jump!(to),
                    Op::JumpFalse(to) => {
                        let v = self.pop();
                        if !self.truthy(&v) {
                            jump!(to);
                        }
                    }
                    Op::JumpLess(to) | Op::JumpNotLess(to) => {
                        let less = if let [.., Value::Num(a), Value::Num(b)] = self.stack[..] {
                            a < b
                        } else {
                            tri!(self.slow_compare(Op::Less))
                        };
                        self.stack.pop();
                        self.stack.pop();
                        if less == matches!(op, Op::JumpLess(_)) {
                            jump!(to);
                        }
                    }
                    Op::JumpTrue(to) => {
                        let v = self.pop();
                        if self.truthy(&v) {
                            jump!(to);
                        }
                    }
                    Op::FalseKeep(to) => match self.truthy(self.top(0)) {
                        false => pc = to as usize,
                        true => {
                            self.stack.pop();
                        }
                    },
                    Op::TrueKeep(to) => match self.truthy(self.top(0)) {
                        true => pc = to as usize,
                        false => {
                            self.stack.pop();
                        }
                    },
                    Op::ThereKeep(to) => match self.top(0) {
                        Value::Undef | Value::Null => {
                            self.stack.pop();
                        }
                        _ => pc = to as usize,
                    },
                    Op::DefinedKeep(to) => match self.top(0) {
                        Value::Undef | Value::Hole => {
                            self.stack.pop();
                        }
                        _ => pc = to as usize,
                    },
                    Op::Maybe(to) => {
                        if let Value::Undef | Value::Null = self.top(0) {
                            self.stack.pop();
                            pc = to as usize;
                        }
                    }
                    Op::MaybeCall(to) => {
                        if let Value::Undef | Value::Null = self.top(1) {
                            self.stack.pop();
                            self.stack.pop();
                            pc = to as usize;
                        }
                    }

                    // ----- calls -----
                    Op::Call(count) => {
                        count!();
                        match tri!(self.enter(count as usize)) {
                            Some(v) => self.stack.push(v),
                            None => continue 'frame,
                        }
                    }
                    Op::CallList => {
                        count!();
                        let count = self.spread_top();
                        match tri!(self.enter(count)) {
                            Some(v) => self.stack.push(v),
                            None => continue 'frame,
                        }
                    }
                    Op::New(count) => {
                        count!();
                        let at = self.stack.len() - count as usize;
                        self.stack.insert(at, Value::Hole);
                        let f = self.stack[at - 1].clone();
                        match tri!(self.enter_new(count as usize, f)) {
                            Some(v) => self.stack.push(v),
                            None => continue 'frame,
                        }
                    }
                    Op::NewList => {
                        count!();
                        let list = self.pop();
                        let f = self.top(0).clone();
                        self.stack.push(Value::Hole);
                        self.stack.push(list);
                        let count = self.spread_top();
                        match tri!(self.enter_new(count, f)) {
                            Some(v) => self.stack.push(v),
                            None => continue 'frame,
                        }
                    }
                    Op::SuperCall => {
                        count!();
                        let (target, home) = (self.top(2).clone(), self.top(1).clone());
                        let class = tri!(self.get_name(&home, n::constructor));
                        let parent = tri!(self.above(&class));
                        let len = self.stack.len();
                        self.stack[len - 3] = if parent == NONE {
                            Value::Null
                        } else {
                            Value::Obj(parent)
                        };
                        self.stack[len - 2] = Value::Hole;
                        let count = self.spread_top();
                        match tri!(self.enter_new(count, target)) {
                            Some(v) => self.stack.push(v),
                            None => continue 'frame,
                        }
                    }
                    Op::Fields => {
                        let (this, home) = (self.top(1).clone(), self.top(0).clone());
                        if let Value::Obj(class) = tri!(self.get_name(&home, n::constructor)) {
                            tri!(self.give_fields(class, &this));
                        }
                        self.stack.pop();
                    }
                    Op::Return => {
                        let v = self.pop();
                        save!();
                        let v = self.leave(v)?;
                        if self.frames.len() <= stop {
                            return Ok(v);
                        }
                        self.stack.push(v);
                        continue 'frame;
                    }
                    Op::Throw => {
                        save!();
                        let v = self.pop();
                        return Err(Fault::Throw(v));
                    }
                    Op::Closure(at) => {
                        let v = self.closure(&code.funcs[at as usize], base, &ups);
                        self.stack.push(v);
                    }

                    // ----- lists and objects -----
                    Op::List(count) => {
                        let all = self.stack.split_off(self.stack.len() - count as usize);
                        let v = self.list(all);
                        self.stack.push(v);
                    }
                    Op::ListAdd => {
                        let v = self.pop();
                        if let Value::Obj(id) = *self.top(0)
                            && let Kind::List(all) = &mut self.heap.obj_mut(id).kind
                        {
                            all.push(v);
                        }
                    }
                    Op::ListAddAll => {
                        let of = self.top(0).clone();
                        let all = tri!(self.as_own(|vm| super::base::gather(vm, &of)));
                        self.stack.pop();
                        if let Value::Obj(id) = *self.top(0)
                            && let Kind::List(list) = &mut self.heap.obj_mut(id).kind
                        {
                            list.extend(all);
                        }
                    }
                    Op::Object => {
                        let id = self.object();
                        self.stack.push(Value::Obj(id));
                    }
                    Op::Init(name) => {
                        let v = self.pop();
                        if let Value::Obj(id) = *self.top(0) {
                            self.put(id, name, v);
                        }
                    }
                    Op::InitAt => {
                        let key = self.top(1).clone();
                        let key = tri!(self.to_key(&key));
                        let v = self.pop();
                        self.stack.pop();
                        if let Value::Obj(id) = *self.top(0) {
                            self.define(id, key, v, ALL);
                        }
                    }
                    Op::InitProto => {
                        let v = self.pop();
                        if let Value::Obj(id) = *self.top(0) {
                            match v {
                                Value::Obj(proto) => self.heap.obj_mut(id).proto = proto,
                                Value::Null => self.heap.obj_mut(id).proto = NONE,
                                _ => {}
                            }
                        }
                    }
                    Op::Def
                    | Op::DefGet
                    | Op::DefSet
                    | Op::DefHidden
                    | Op::DefGetHidden
                    | Op::DefSetHidden => {
                        let key = self.top(1).clone();
                        let key = tri!(self.to_key(&key));
                        let f = self.pop();
                        self.stack.pop();
                        let (how, flags) = match op {
                            Op::Def => (FieldKind::Method, ALL),
                            Op::DefGet => (FieldKind::Get, ALL),
                            Op::DefSet => (FieldKind::Set, ALL),
                            Op::DefHidden => (FieldKind::Method, HIDDEN),
                            Op::DefGetHidden => (FieldKind::Get, HIDDEN),
                            _ => (FieldKind::Set, HIDDEN),
                        };
                        if let Value::Obj(id) = *self.top(0) {
                            self.set_home(&f, id);
                            self.ripen(id, key);
                            let v = self.accessor(id, key, &f, how);
                            self.define(id, key, v, flags);
                        }
                    }
                    Op::NameBy(word) => {
                        let (key, f) = (self.top(1).clone(), self.top(0).clone());
                        let key = tri!(self.to_key(&key));
                        self.name_by(&f, key, word);
                    }
                    Op::CopyAll => {
                        let (to, from) = (self.top(1).clone(), self.top(0).clone());
                        if let Value::Obj(to) = to {
                            tri!(self.copy_all(to, &from, &[]));
                        }
                        self.stack.pop();
                    }
                    Op::Rest(count) => {
                        let count = count as usize;
                        let mut keys = Vec::with_capacity(count);
                        for down in 0..count {
                            let key = self.top(down).clone();
                            keys.push(tri!(self.to_key(&key)));
                        }
                        let from = self.top(count).clone();
                        let to = self.object();
                        self.stack.push(Value::Obj(to));
                        tri!(self.copy_all(to, &from, &keys));
                        let to = self.pop();
                        let len = self.stack.len();
                        self.stack.truncate(len - count);
                        self.stack.push(to);
                    }
                    Op::NeedObject => {
                        if let Value::Undef | Value::Null = self.top(0) {
                            let v = self.top(0).clone();
                            let v = super::base::show(self, &v);
                            return tri!(
                                self.type_error(&format!("Cannot destructure '{v}' as it is {v}."))
                            );
                        }
                    }

                    // ----- classes -----
                    Op::Class(at) => {
                        tri!(self.class(&code.funcs[at as usize], base, &ups));
                    }
                    Op::AddField | Op::AddPrivate | Op::AddPrivateGet | Op::AddPrivateSet => {
                        let value = self.pop();
                        let key = self.pop();
                        let how = match op {
                            Op::AddField => FieldKind::Value,
                            Op::AddPrivate => FieldKind::Method,
                            Op::AddPrivateGet => FieldKind::Get,
                            _ => FieldKind::Set,
                        };
                        if let (&Value::Obj(class), &Value::Obj(proto)) = (self.top(1), self.top(0))
                        {
                            self.set_home(&value, proto);
                            if let Kind::Closure(c) = &mut self.heap.obj_mut(class).kind {
                                c.fields.push(Field { key, value, how });
                            }
                        }
                    }
                    Op::StaticField | Op::StaticBlock => {
                        let down = if op == Op::StaticField { 2 } else { 1 };
                        let (class, f) = (self.top(down).clone(), self.top(0).clone());
                        let Value::Obj(id) = class else {
                            return Err(Fault::Stop("no class"));
                        };
                        self.set_home(&f, id);
                        let v = match &f {
                            Value::Undef => Value::Undef,
                            f => tri!(self.call(f, &class, &[])),
                        };
                        if op == Op::StaticField {
                            let key = self.top(1).clone();
                            let key = tri!(self.to_key(&key));
                            self.define(id, key, v, ALL);
                        }
                        let len = self.stack.len();
                        self.stack.truncate(len - down);
                    }
                    Op::PrivateKey(name) => {
                        let text = self.names.text(name).clone();
                        self.syms.push(super::vm::Symbol {
                            text: Some(text),
                            private: true,
                        });
                        self.stack.push(Value::Sym(self.syms.len() as u32 - 1));
                    }
                    Op::Regex(at) => {
                        let (Value::Str(body), Value::Str(flags)) =
                            (&code.consts[at as usize], &code.consts[at as usize + 1])
                        else {
                            return Err(Fault::Stop("no pattern"));
                        };
                        let v = tri!(super::lib_regex::make(self, body, flags));
                        self.stack.push(v);
                    }
                    Op::Template(at) => {
                        let v = self.template(&code, at as usize);
                        self.stack.push(v);
                    }

                    // ----- walks -----
                    Op::Walk(at) => {
                        let of = self.top(0).clone();
                        let walk = tri!(self.walk(&of, false));
                        self.stack.pop();
                        self.stack[base + at as usize] = walk;
                    }
                    Op::WalkAsync(at) => {
                        let of = self.top(0).clone();
                        let walk = tri!(self.walk(&of, true));
                        self.stack.pop();
                        self.stack[base + at as usize] = walk;
                    }
                    Op::WalkKeys(at) => {
                        let of = self.top(0).clone();
                        let walk = tri!(self.walk_keys(&of));
                        self.stack.pop();
                        self.stack[base + at as usize] = walk;
                    }
                    Op::WalkNext(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        if let Some(v) = tri!(self.walk_next(&walk)) {
                            self.stack.push(v);
                            pc += 1;
                        }
                    }
                    Op::WalkOr(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        let v = tri!(self.walk_next(&walk)).unwrap_or(Value::Undef);
                        self.stack.push(v);
                    }
                    Op::WalkRest(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        let list = self.list(Vec::new());
                        self.stack.push(list.clone());
                        while let Some(v) = tri!(self.walk_next(&walk)) {
                            if let Value::Obj(id) = list
                                && let Kind::List(all) = &mut self.heap.obj_mut(id).kind
                            {
                                all.push(v);
                            }
                        }
                    }
                    Op::WalkCall(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        let v = tri!(self.walk_call(&walk));
                        self.stack.push(v);
                    }
                    Op::WalkTake(at) => {
                        let v = self.top(0).clone();
                        let walk = self.stack[base + at as usize].clone();
                        let done = tri!(self.is_done(&v));
                        if done {
                            self.walk_over(&walk);
                            self.stack.pop();
                        } else {
                            let v = tri!(self.get_name(&v, n::value));
                            self.give(1, v);
                            pc += 1;
                        }
                    }
                    Op::WalkEnd(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        let thrown = matches!(
                            self.stack[base + at as usize + 1],
                            Value::Num(REASON_THROWN)
                        );
                        save!();
                        let got = self.walk_end(&walk);
                        if let (Err(f), false) = (got, thrown) {
                            return Err(f);
                        }
                    }
                    Op::WalkEndAsync(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        let thrown = matches!(
                            self.stack[base + at as usize + 1],
                            Value::Num(REASON_THROWN)
                        );
                        save!();
                        match self.walk_end(&walk) {
                            Ok(v) if !thrown => self.stack.push(v),
                            Err(f) if !thrown => return Err(f),
                            _ => self.stack.push(Value::Undef),
                        }
                    }

                    // ----- what goes wrong -----
                    Op::Try(to) | Op::TryLast(to) => {
                        let height = (self.stack.len() - base) as u32;
                        self.frames[here].tries.push(Try {
                            to,
                            height,
                            last: matches!(op, Op::TryLast(_)),
                        });
                    }
                    Op::EndTry => {
                        self.frames[here].tries.pop();
                    }
                    Op::Resume => {
                        self.stack.pop();
                        let v = self.pop();
                        save!();
                        return Err(Fault::Throw(v));
                    }

                    // ----- what is set aside -----
                    Op::Start => {
                        save!();
                        let func = Value::Obj(self.frames[here].func);
                        let usual = match code.is_async {
                            true => self.p.async_generator,
                            false => self.p.generator,
                        };
                        let proto = match tri!(self.get_name(&func, n::prototype)) {
                            Value::Obj(proto) => proto,
                            _ => usual,
                        };
                        let made = Kind::Generator(Box::new(generator(&code, NONE)));
                        let id = self.heap.make(proto, made);
                        self.frames[here].gen_id = id;
                        self.set_aside(false);
                        if self.frames.len() <= stop {
                            return Ok(Value::Obj(id));
                        }
                        self.stack.push(Value::Obj(id));
                        continue 'frame;
                    }
                    Op::Yield => {
                        save!();
                        let v = self.pop();
                        if code.is_async {
                            // Answers the one that asked, and goes on when another waits.
                            let id = self.frames[here].gen_id;
                            match super::promise::yielded(self, id, v)? {
                                Some(Wake::Next(v)) => {
                                    self.stack.push(v);
                                    continue;
                                }
                                Some(Wake::Throw(v)) => return Err(Fault::Throw(v)),
                                Some(Wake::Return(v)) => return Err(Fault::Return(v)),
                                None => {}
                            }
                            self.set_aside(false);
                            if self.frames.len() <= stop {
                                return Ok(Value::Undef);
                            }
                            self.stack.push(Value::Undef);
                            continue 'frame;
                        }
                        self.set_aside(false);
                        let v = self.step(v, false);
                        if self.frames.len() <= stop {
                            return Ok(v);
                        }
                        self.stack.push(v);
                        continue 'frame;
                    }
                    Op::WalkPass(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        let got = tri!(self.walk_pass(&walk));
                        let how = self.pop();
                        self.stack.pop();
                        self.stack.push(how);
                        self.stack.push(got);
                    }
                    Op::WalkPassed(at) => {
                        let got = self.top(0).clone();
                        if !matches!(got, Value::Obj(_)) {
                            return tri!(self.type_error("Iterator result is not an object"));
                        }
                        let done = tri!(self.is_done(&got));
                        let v = tri!(self.get_name(&got, n::value));
                        let returns = matches!(self.top(1), Value::Num(2.0));
                        self.give(2, v);
                        if done {
                            let walk = self.stack[base + at as usize].clone();
                            self.walk_over(&walk);
                            if returns {
                                save!();
                                let v = self.pop();
                                return Err(Fault::Return(v));
                            }
                        } else {
                            pc += 1;
                        }
                    }
                    Op::YieldPass => {
                        save!();
                        let v = self.pop();
                        let id = self.frames[here].gen_id;
                        if let Some(wake) = super::promise::yielded(self, id, v)? {
                            self.pass_on(wake);
                            continue;
                        }
                        self.set_aside(false);
                        if self.frames.len() <= stop {
                            return Ok(Value::Undef);
                        }
                        self.stack.push(Value::Undef);
                        continue 'frame;
                    }
                    Op::YieldAll(at) => {
                        let walk = self.stack[base + at as usize].clone();
                        let got = tri!(self.walk_pass(&walk));
                        let returns = matches!(self.top(0), Value::Num(2.0));
                        if tri!(self.is_done(&got)) {
                            self.walk_over(&walk);
                            let v = tri!(self.get_name(&got, n::value));
                            if returns {
                                save!();
                                return Err(Fault::Return(v));
                            }
                            self.give(2, v);
                            continue;
                        }
                        self.stack.pop();
                        self.stack.pop();
                        // Told more, it comes to this step again.
                        pc -= 1;
                        save!();
                        self.set_aside(false);
                        if self.frames.len() <= stop {
                            return Ok(got);
                        }
                        self.stack.push(got);
                        continue 'frame;
                    }
                    Op::Await => {
                        save!();
                        let v = self.top(0).clone();
                        let id = self.frames[here].gen_id;
                        super::promise::wait(self, id, &v)?;
                        self.stack.pop();
                        let first = self.first_answer(id);
                        self.set_aside(true);
                        if self.frames.len() <= stop {
                            return Ok(first);
                        }
                        self.stack.push(first);
                        continue 'frame;
                    }
                    Op::Import => {
                        let v = self.top(0).clone();
                        let v = tri!(super::module::import(self, &v, &code.script.url));
                        self.give(1, v);
                    }
                }
            }
        }
    }

    /// What the caller of an `async` function gets: its promise, the first time it waits.
    fn first_answer(&mut self, id: Id) -> Value {
        if let Kind::Generator(g) = &mut self.heap.obj_mut(id).kind
            && !g.started
        {
            g.started = true;
            return Value::Obj(g.promise);
        }
        Value::Undef
    }

    /// A plain property found where it was last time, or on the way up.
    #[inline]
    fn quick(&self, id: Id, name: u32, hint: &core::cell::Cell<u32>) -> Option<Value> {
        let key = Key::Name(name);
        let mut at = id;
        loop {
            let obj = self.heap.obj(at);
            let props = &obj.props;
            if let Some(slot) = props.slots.get(hint.get() as usize)
                && slot.key == key
                && !matches!(obj.kind, Kind::Proxy(..))
            {
                return match slot.value {
                    Value::Pair(_) => None,
                    ref v => Some(v.clone()),
                };
            }
            match &obj.kind {
                Kind::Plain | Kind::Own(_) | Kind::Error | Kind::Host(..) | Kind::Promise(_) => {}
                Kind::Closure(_) if !obj.unripe => {}
                Kind::Closure(_) if !matches!(name, n::name | n::length | n::prototype) => {}
                Kind::List(all) => {
                    if name == n::length {
                        return Some(Value::Num(all.len() as f64));
                    }
                }
                Kind::Proxy(..) | Kind::Closure(_) => return None,
                _ if name == n::length => return None,
                _ => {}
            }
            if let Some(found) = props.find(key) {
                hint.set(found as u32);
                return match &props.slots[found].value {
                    Value::Pair(_) => None,
                    v => Some(v.clone()),
                };
            }
            at = obj.proto;
            if at == NONE {
                return Some(Value::Undef);
            }
        }
    }

    fn get_at(&mut self) -> Res {
        let len = self.stack.len();
        if let (Value::Obj(id), Value::Num(at)) = (&self.stack[len - 2], &self.stack[len - 1]) {
            let place = *at as usize;
            if place as f64 == *at {
                match &self.heap.obj(*id).kind {
                    Kind::List(all) | Kind::Arguments(all) => {
                        if let Some(v) = all.get(place)
                            && !matches!(v, Value::Hole)
                        {
                            return Ok(v.clone());
                        }
                    }
                    Kind::Typed(t) => {
                        return Ok(self.typed_get(*t, place).unwrap_or(Value::Undef));
                    }
                    _ => {}
                }
            }
        }
        let (of, key) = (self.stack[len - 2].clone(), self.stack[len - 1].clone());
        if let Value::Undef | Value::Null = of {
            let key = super::base::show(self, &key);
            let of = if let Value::Null = of {
                "null"
            } else {
                "undefined"
            };
            return self.type_error(&format!("Cannot read properties of {of} (reading '{key}')"));
        }
        let key = self.to_key(&key)?;
        self.get(&of, key)
    }

    fn set_at(&mut self, strict: bool) -> Res<()> {
        let len = self.stack.len();
        if let (&Value::Obj(id), &Value::Num(at)) = (&self.stack[len - 3], &self.stack[len - 2]) {
            let place = at as usize;
            if place as f64 == at {
                let v = self.stack[len - 1].clone();
                let obj = self.heap.obj_mut(id);
                match &mut obj.kind {
                    Kind::List(all) if obj.open => {
                        if place < all.len() {
                            if !matches!(all[place], Value::Hole) {
                                all[place] = v;
                                return Ok(());
                            }
                        } else if place == all.len() && obj.props.slots.is_empty() {
                            if all.len() == all.capacity() {
                                self.bytes_made += 16 * all.len();
                            }
                            all.push(v);
                            return Ok(());
                        }
                    }
                    Kind::Typed(t) => {
                        let t = *t;
                        return self.typed_set(t, place, &v);
                    }
                    _ => {}
                }
            }
        }
        let (of, key, v) = (
            self.stack[len - 3].clone(),
            self.stack[len - 2].clone(),
            self.stack[len - 1].clone(),
        );
        if let Value::Undef | Value::Null = of {
            let key = super::base::show(self, &key);
            let of = if let Value::Null = of {
                "null"
            } else {
                "undefined"
            };
            return self.type_error(&format!("Cannot set properties of {of} (setting '{key}')"));
        }
        let key = self.to_key(&key)?;
        self.set(&of, key, &v, strict)
    }

    fn get_private(&mut self) -> Res {
        let (of, key) = (self.top(1).clone(), self.top(0).clone());
        let Value::Sym(s) = key else {
            return Ok(Value::Undef);
        };
        let slot = match &of {
            Value::Obj(id) => self.heap.obj(*id).props.get(Key::Sym(s)),
            _ => None,
        };
        match slot.map(|s| s.value.clone()) {
            Some(Value::Pair(pair)) => match &pair.0 {
                Value::Undef => self.type_error("'#' was defined without a getter"),
                f => self.call(f, &of, &[]),
            },
            Some(v) => Ok(v),
            None => {
                let name = self.syms[s as usize]
                    .text
                    .as_ref()
                    .map(Text::read)
                    .unwrap_or_default();
                self.type_error(&format!(
                    "Cannot read private member {name} from an object whose class did not declare it"
                ))
            }
        }
    }

    fn set_private(&mut self) -> Res<()> {
        let (of, key, v) = (
            self.top(2).clone(),
            self.top(1).clone(),
            self.top(0).clone(),
        );
        let (Value::Obj(id), Value::Sym(s)) = (&of, key) else {
            return self.type_error(
                "Cannot write private member to an object whose class did not declare it",
            );
        };
        let slot = self.heap.obj(*id).props.get(Key::Sym(s));
        match slot.map(|s| (s.value.clone(), s.flags)) {
            Some((Value::Pair(pair), _)) => match &pair.1 {
                Value::Undef => self.type_error("'#' was defined without a setter"),
                f => self.call(f, &of, &[v]).map(|_| ()),
            },
            Some((_, 0)) => self.type_error("Private method is not writable"),
            Some((_, flags)) => {
                self.heap.obj_mut(*id).props.set(Key::Sym(s), v, flags);
                Ok(())
            }
            None => {
                let name = self.syms[s as usize]
                    .text
                    .as_ref()
                    .map(Text::read)
                    .unwrap_or_default();
                self.type_error(&format!(
                    "Cannot write private member {name} to an object whose class did not declare it"
                ))
            }
        }
    }

    fn drop_prop(&mut self, of: &Value, key: Key, strict: bool) -> Res<bool> {
        let id = self.to_obj(of)?;
        let done = self.delete(id, key)?;
        if !done && strict {
            let (key, of) = (self.show_key(key), super::base::kind_words(self, of));
            return self.type_error(&format!("Cannot delete property '{key}' of {of}"));
        }
        Ok(done)
    }

    fn global_get(&mut self, name: u32, hint: &core::cell::Cell<u32>) -> Res<Option<Value>> {
        if let Some((cell, _)) = self.lex.get(&name) {
            let v = self.heap.cells[*cell as usize].clone();
            if let Value::Hole = v {
                let name = self.names.text(name).read();
                return self.fail(
                    Err::Reference,
                    &format!("Cannot access '{name}' before initialization"),
                );
            }
            return Ok(Some(v));
        }
        let global = self.global;
        if let Some(at) = self.heap.obj(global).props.find(Key::Name(name)) {
            hint.set(at as u32);
            let v = self.heap.obj(global).props.slots[at].value.clone();
            return match v {
                Value::Pair(_) => self
                    .get_on(global, Key::Name(name), &Value::Obj(global))
                    .map(Some),
                v => Ok(Some(v)),
            };
        }
        match self.has(global, Key::Name(name))? {
            true => self
                .get_on(global, Key::Name(name), &Value::Obj(global))
                .map(Some),
            false => Ok(None),
        }
    }

    /// Gives a variable of the page the value on top, which stays.
    fn global_set(&mut self, name: u32, strict: bool) -> Res<()> {
        let v = self.top(0).clone();
        if let Some(&(cell, constant)) = self.lex.get(&name) {
            if constant {
                return self.type_error("Assignment to constant variable.");
            }
            if let Value::Hole = self.heap.cells[cell as usize] {
                let name = self.names.text(name).read();
                return self.fail(
                    Err::Reference,
                    &format!("Cannot access '{name}' before initialization"),
                );
            }
            self.heap.cells[cell as usize] = v;
            return Ok(());
        }
        let global = self.global;
        if strict && !self.has(global, Key::Name(name))? {
            let name = self.names.text(name).read();
            return self.fail(Err::Reference, &format!("{name} is not defined"));
        }
        self.set(&Value::Obj(global), Key::Name(name), &v, strict)
    }

    fn no_this<T>(&mut self) -> Res<T> {
        self.fail(
            Err::Reference,
            "Must call super constructor in derived class before accessing 'this' or returning from derived constructor",
        )
    }

    /// Says that a variable was read before it had a value. Which one is found in the
    /// script, where the step before `pc` comes from.
    fn too_early<T>(&mut self, code: &Code, pc: usize) -> Res<T> {
        let at = code.place(pc as u32 - 1) as usize;
        let rest = code.script.text.get(at..).unwrap_or("");
        let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$');
        let name = &rest[..rest.find(|c| !word(c)).unwrap_or(rest.len())];
        if name == "this" || name == "super" {
            return self.no_this();
        }
        let text = format!("Cannot access '{name}' before initialization");
        self.fail(Err::Reference, &text)
    }

    /// What stands above an object, as `super` means it.
    fn above(&mut self, home: &Value) -> Res<Id> {
        match home {
            Value::Obj(id) => self.proto(*id),
            _ => Ok(NONE),
        }
    }

    pub fn type_of(&self, v: &Value) -> &'static str {
        match v {
            Value::Hole | Value::Undef => "undefined",
            Value::Null => "object",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::Sym(_) => "symbol",
            Value::Big(_) => "bigint",
            v if self.is_callable(v) => "function",
            _ => "object",
        }
    }

    /// Puts what is in the list on top in its place; how many there are.
    fn spread_top(&mut self) -> usize {
        let list = self.pop();
        let Value::Obj(id) = list else {
            return 0;
        };
        let Kind::List(all) = &self.heap.obj(id).kind else {
            return 0;
        };
        self.stack.extend(all.iter().map(|v| match v {
            Value::Hole => Value::Undef,
            v => v.clone(),
        }));
        all.len()
    }

    fn slow_add(&mut self) -> Res {
        let (a, b) = (self.top(1).clone(), self.top(0).clone());
        // What is made of the first is kept on the stack while the other is seen to.
        let a = self.to_prim(&a, "default")?;
        let b = self.to_prim(&b, "default")?;
        if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
            let a = self.to_text(&a)?;
            let b = self.to_text(&b)?;
            return self.join_texts(&a, &b);
        }
        match (self.to_numeric(&a)?, self.to_numeric(&b)?) {
            (Value::Num(a), Value::Num(b)) => Ok(Value::Num(a + b)),
            (Value::Big(a), Value::Big(b)) => self.big(a.checked_add(*b)),
            _ => self.mixed(),
        }
    }

    fn mixed<T>(&mut self) -> Res<T> {
        self.type_error("Cannot mix BigInt and other types, use explicit conversions")
    }

    fn big(&mut self, v: Option<i128>) -> Res {
        match v {
            Some(v) => Ok(Value::Big(Rc::new(v))),
            None => self.fail(Err::Range, "Maximum BigInt size exceeded"),
        }
    }

    fn slow_math(&mut self, op: Op) -> Res {
        let (a, b) = (self.top(1).clone(), self.top(0).clone());
        let a = self.to_numeric(&a)?;
        let b = self.to_numeric(&b)?;
        let (a, b) = match (a, b) {
            (Value::Num(a), Value::Num(b)) => {
                let bits = |f: fn(i32, i32) -> i32| f64::from(f(to_i32(a), to_i32(b)));
                return Ok(Value::Num(match op {
                    Op::Sub => a - b,
                    Op::Mul => a * b,
                    Op::Div => a / b,
                    Op::Mod => rest_of(a, b),
                    Op::Pow => math::pow(a, b),
                    Op::BitAnd => bits(|a, b| a & b),
                    Op::BitOr => bits(|a, b| a | b),
                    Op::Xor => bits(|a, b| a ^ b),
                    Op::Shl => bits(|a, b| a.wrapping_shl(b as u32 & 31)),
                    Op::Shr => bits(|a, b| a.wrapping_shr(b as u32 & 31)),
                    _ => f64::from((to_i32(a) as u32) >> (to_i32(b) as u32 & 31)),
                }));
            }
            (Value::Big(a), Value::Big(b)) => (*a, *b),
            _ => return self.mixed(),
        };
        if b == 0 && matches!(op, Op::Div | Op::Mod) {
            return self.fail(Err::Range, "Division by zero");
        }
        let shift = |a: i128, by: i128| match by {
            0..=126 => a.checked_mul(1 << by),
            by if by > 0 && a != 0 => None,
            by if by > 0 => Some(0),
            by => Some(a >> (-by).min(127)),
        };
        let v = match op {
            Op::Sub => a.checked_sub(b),
            Op::Mul => a.checked_mul(b),
            Op::Div => a.checked_div(b),
            Op::Mod => a.checked_rem(b),
            Op::Pow => match u32::try_from(b) {
                Ok(b) => a.checked_pow(b),
                Err(_) if b < 0 => {
                    return self.fail(Err::Range, "Exponent must be non-negative");
                }
                Err(_) => None,
            },
            Op::BitAnd => Some(a & b),
            Op::BitOr => Some(a | b),
            Op::Xor => Some(a ^ b),
            Op::Shl => shift(a, b),
            Op::Shr => shift(a, -b),
            _ => return self.type_error("BigInts have no unsigned right shift, use >> instead"),
        };
        self.big(v)
    }

    fn with_has(&mut self, of: &Value, name: u32) -> Res<bool> {
        let Value::Obj(id) = *of else {
            return Ok(false);
        };
        if !self.has(id, Key::Name(name))? {
            return Ok(false);
        }
        let not = self.get(of, Key::Sym(super::vm::sym::UNSCOPABLES))?;
        if let Value::Obj(_) = not {
            let hidden = self.get_name(&not, name)?;
            return Ok(!self.truthy(&hidden));
        }
        Ok(true)
    }

    fn slow_compare(&mut self, op: Op) -> Res<bool> {
        let (a, b) = (self.top(1).clone(), self.top(0).clone());
        let a = self.to_prim(&a, "number")?;
        let b = self.to_prim(&b, "number")?;
        use core::cmp::Ordering;
        let order = match (&a, &b) {
            (Value::Str(a), Value::Str(b)) => Some(a.cmp(b)),
            (Value::Big(a), Value::Big(b)) => Some(a.cmp(b)),
            (Value::Big(a), Value::Str(b)) => {
                super::number::big_from(&b.read()).map(|b| (**a).cmp(&*b))
            }
            (Value::Str(a), Value::Big(b)) => {
                super::number::big_from(&a.read()).map(|a| (*a).cmp(&**b))
            }
            (Value::Big(a), b) => {
                let b = self.to_num(b)?;
                (**a as f64).partial_cmp(&b)
            }
            (a, Value::Big(b)) => {
                let a = self.to_num(a)?;
                a.partial_cmp(&(**b as f64))
            }
            (a, b) => {
                let a = self.to_num(a)?;
                let b = self.to_num(b)?;
                a.partial_cmp(&b)
            }
        };
        Ok(match op {
            Op::Less => order == Some(Ordering::Less),
            Op::More => order == Some(Ordering::Greater),
            Op::LessEq => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            _ => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        })
    }

    fn closure(&mut self, code: &Rc<Code>, base: usize, ups: &Rc<[u32]>) -> Value {
        let ups: Rc<[u32]> = code
            .ups
            .iter()
            .map(|&(local, at)| match local {
                true => match self.stack[base + at as usize] {
                    Value::Cell(cell) => cell,
                    _ => 0,
                },
                false => ups[at as usize],
            })
            .collect();
        let proto = match (code.is_async, code.is_generator) {
            (false, false) => self.p.function,
            (true, false) => self.p.async_function,
            (false, true) => self.p.generator_function,
            (true, true) => self.p.async_generator_function,
        };
        let made = Kind::Closure(Box::new(Closure {
            code: code.clone(),
            ups,
            home: NONE,
            fields: Vec::new(),
        }));
        let id = self.make(proto, made);
        self.heap.obj_mut(id).unripe = true;
        Value::Obj(id)
    }

    fn set_home(&mut self, f: &Value, home: Id) {
        if let Value::Obj(id) = f
            && let Kind::Closure(c) = &mut self.heap.obj_mut(*id).kind
        {
            c.home = home;
        }
    }

    /// Names a function after a key that was worked out.
    pub fn name_by(&mut self, f: &Value, key: Key, word: &str) {
        let Value::Obj(id) = f else {
            return;
        };
        if !matches!(self.heap.obj(*id).kind, Kind::Closure(_)) {
            return;
        }
        let name = match key {
            Key::Sym(s) => match &self.syms[s as usize].text {
                Some(text) => Text::from(format!("[{}]", text.read())),
                None => Text::empty(),
            },
            key => Text::from(self.show_key(key)),
        };
        let name = Text::from(word).join(&name);
        let props = &mut self.heap.obj_mut(*id).props;
        props.set(Key::Name(n::name), Value::Str(name), CHANGE);
    }

    /// `[parent]` → `[class prototype]`
    fn class(&mut self, code: &Rc<Code>, base: usize, ups: &Rc<[u32]>) -> Res<()> {
        let parent = self.top(0).clone();
        let (above, class_above) = match &parent {
            Value::Hole => (self.p.object, self.p.function),
            Value::Null => (NONE, self.p.function),
            v if !self.is_maker(v) => {
                let v = super::base::show(self, v);
                return self.type_error(&format!(
                    "Class extends value {v} is not a constructor or null"
                ));
            }
            v => {
                let proto =
                    match self.get_name(v, n::prototype)? {
                        Value::Obj(id) => id,
                        Value::Null => NONE,
                        _ => return self.type_error(
                            "Class extends value does not have valid prototype property undefined",
                        ),
                    };
                let Value::Obj(id) = *v else {
                    return Ok(());
                };
                (proto, id)
            }
        };
        let proto = self.make(above, Kind::Plain);
        self.give(1, Value::Obj(proto));
        let class = self.closure(code, base, ups);
        self.set_home(&class, proto);
        if let Value::Obj(id) = class {
            // A class has its properties at once: most are asked for.
            self.heap.obj_mut(id).unripe = false;
            self.heap.obj_mut(id).proto = class_above;
            let name = Value::Str(self.names.text(code.name).clone());
            let length = Value::Num(f64::from(code.length));
            let props = &mut self.heap.obj_mut(id).props;
            props.add(Key::Name(n::length), length, CHANGE);
            props.add(Key::Name(n::name), name, CHANGE);
            props.add(Key::Name(n::prototype), Value::Obj(proto), 0);
        }
        self.define(proto, Key::Name(n::constructor), class.clone(), HIDDEN);
        self.give(1, class);
        self.stack.push(Value::Obj(proto));
        Ok(())
    }

    fn template(&mut self, code: &Code, at: usize) -> Value {
        let number = |at: usize| match &code.consts[at] {
            Value::Num(v) => *v as u32,
            _ => 0,
        };
        let mark = number(at);
        if let Some(id) = self.templates.get(&mark) {
            return Value::Obj(*id);
        }
        let count = number(at + 1) as usize;
        let meant = code.consts[at + 2..at + 2 + count].to_vec();
        let written = code.consts[at + 2 + count..at + 2 + 2 * count].to_vec();
        let Value::Obj(list) = self.list(meant) else {
            return Value::Undef;
        };
        self.templates.insert(mark, list);
        let written = self.list(written);
        self.define(list, Key::Name(n::raw), written, 0);
        Value::Obj(list)
    }

    /// Puts all that is seen of `from` in `to`, but for some.
    pub fn copy_all(&mut self, to: Id, from: &Value, but: &[Key]) -> Res<()> {
        if let Value::Undef | Value::Null = from {
            return Ok(());
        }
        let id = self.to_obj(from)?;
        for key in self.own_keys(id)? {
            if but.contains(&key) {
                continue;
            }
            if let Some(prop) = self.own_prop(id, key)?
                && prop.flags & super::value::LIST != 0
            {
                let v = match prop.value {
                    Value::Pair(_) => self.get(from, key)?,
                    v => v,
                };
                self.define(to, key, v, ALL);
            }
        }
        Ok(())
    }

    // ----- walks -----

    /// Whether a list is gone through as usual, so that it can be done here.
    pub fn is_plain_list(&self, v: &Value) -> bool {
        let Value::Obj(id) = v else {
            return false;
        };
        let obj = self.heap.obj(*id);
        matches!(obj.kind, Kind::List(_))
            && obj.proto == self.p.list
            && obj.props.find(Key::Sym(sym::ITERATOR)).is_none()
            && self.has_still(self.p.list, Key::Sym(sym::ITERATOR), self.p.list_values)
            && self.has_still(self.p.iters[0], Key::Name(n::next), self.p.list_next)
    }

    /// Whether a method of the language is what it was from the start.
    pub fn has_still(&self, on: Id, key: Key, what: Id) -> bool {
        let slot = self.heap.obj(on).props.get(key);
        matches!(slot, Some(s) if matches!(s.value, Value::Obj(id) if id == what))
    }

    fn walk(&mut self, of: &Value, waits: bool) -> Res {
        let mut walk = Walk {
            of: of.clone(),
            next: Value::Undef,
            at: 0,
            kind: WalkKind::List,
            done: false,
        };
        if waits || !self.is_plain_list(of) {
            walk.kind = WalkKind::Any;
            let mut f = None;
            if waits {
                f = self.get_method(of, Key::Sym(sym::ASYNC_ITERATOR))?;
            }
            let own_async = f.is_some();
            if !own_async && !matches!(of, Value::Undef | Value::Null) {
                f = self.get_method(of, Key::Sym(sym::ITERATOR))?;
            }
            let Some(f) = f else {
                let said = super::base::show(self, of);
                return self.type_error(&format!("{said} is not iterable"));
            };
            let iterator = self.call(&f, of, &[])?;
            if !matches!(iterator, Value::Obj(_)) {
                return self.type_error("Result of the Symbol.iterator method is not an object");
            }
            self.stack.push(iterator.clone());
            walk.next = self.get_name(&iterator, n::next)?;
            self.stack.pop();
            walk.of = iterator;
            if waits && !own_async {
                (walk.of, walk.next) = super::promise::waiting_walk(self, walk.of, walk.next);
            }
        }
        Ok(Value::Obj(self.heap.make(NONE, Kind::Walk(Box::new(walk)))))
    }

    fn walk_keys(&mut self, of: &Value) -> Res {
        let mut all: Vec<Value> = Vec::new();
        if !matches!(of, Value::Undef | Value::Null) {
            let mut at = self.to_obj(of)?;
            let mut seen: Vec<Key> = Vec::new();
            let mut first = true;
            while at != NONE {
                let keys = self.own_keys(at)?;
                for key in keys {
                    if matches!(key, Key::Sym(_)) || (!first && seen.contains(&key)) {
                        continue;
                    }
                    if self
                        .own_prop(at, key)?
                        .is_some_and(|p| p.flags & super::value::LIST != 0)
                    {
                        all.push(self.key_value(key));
                    }
                    seen.push(key);
                }
                first = false;
                at = self.proto(at)?;
                // Those of the language itself have nothing that is seen.
                let seen = |s: &super::value::Slot| s.flags & super::value::LIST != 0;
                if at == self.p.object && !self.heap.obj(at).props.slots.iter().any(seen) {
                    break;
                }
            }
        }
        all.reverse();
        let list = self.heap.make(NONE, Kind::List(all));
        let walk = Walk {
            of: Value::Obj(list),
            next: of.clone(),
            at: 0,
            kind: WalkKind::Keys,
            done: false,
        };
        Ok(Value::Obj(self.heap.make(NONE, Kind::Walk(Box::new(walk)))))
    }

    fn walk_over(&mut self, walk: &Value) {
        if let Value::Obj(id) = walk
            && let Kind::Walk(w) = &mut self.heap.obj_mut(*id).kind
        {
            w.done = true;
        }
    }

    /// The next value of a walk, or `None` when it is over.
    pub fn walk_next(&mut self, walk: &Value) -> Res<Option<Value>> {
        let Value::Obj(id) = *walk else {
            return Ok(None);
        };
        let Kind::Walk(w) = &mut self.heap.obj_mut(id).kind else {
            return Ok(None);
        };
        if w.done {
            return Ok(None);
        }
        let (of, next, at) = (w.of.clone(), w.next.clone(), w.at);
        match w.kind {
            WalkKind::List => {
                w.at += 1;
                let Value::Obj(list) = of else {
                    return Ok(None);
                };
                if let Kind::List(all) = &self.heap.obj(list).kind
                    && let Some(v) = all.get(at)
                {
                    return match v {
                        Value::Hole => self.get(&of, Key::Index(at as u32)).map(Some),
                        v => Ok(Some(v.clone())),
                    };
                }
                self.walk_over(walk);
                Ok(None)
            }
            WalkKind::Keys => {
                let Value::Obj(list) = of else {
                    return Ok(None);
                };
                loop {
                    let Kind::List(all) = &mut self.heap.obj_mut(list).kind else {
                        return Ok(None);
                    };
                    let Some(key) = all.pop() else {
                        return Ok(None);
                    };
                    // One that has been taken away on the way is passed by.
                    if let Value::Obj(id) = next {
                        let known = self.to_key(&key)?;
                        if !self.has(id, known)? {
                            continue;
                        }
                    }
                    return Ok(Some(key));
                }
            }
            WalkKind::Any => {
                let got = match self.call(&next, &of, &[]) {
                    Ok(got) => got,
                    Err(f) => {
                        self.walk_over(walk);
                        return Err(f);
                    }
                };
                self.stack.push(got.clone());
                let done = match self.is_done(&got) {
                    Ok(true) => Ok(None),
                    Ok(false) => self.get_name(&got, n::value).map(Some),
                    Err(f) => Err(f),
                };
                self.stack.pop();
                if !matches!(done, Ok(Some(_))) {
                    self.walk_over(walk);
                }
                done
            }
        }
    }

    fn is_done(&mut self, got: &Value) -> Res<bool> {
        if !matches!(got, Value::Obj(_)) {
            let got = super::base::show(self, got);
            return self.type_error(&format!("Iterator result {got} is not an object"));
        }
        let done = self.get_name(got, n::done)?;
        Ok(self.truthy(&done))
    }

    fn walk_parts(&self, walk: &Value) -> Option<(Value, Value)> {
        if let Value::Obj(id) = walk
            && let Kind::Walk(w) = &self.heap.obj(*id).kind
            && !w.done
        {
            return Some((w.of.clone(), w.next.clone()));
        }
        None
    }

    fn walk_call(&mut self, walk: &Value) -> Res {
        match self.walk_parts(walk) {
            Some((of, next)) => self.call(&next, &of, &[]),
            None => Ok(Value::Undef),
        }
    }

    /// A step of `yield*`, with what the generator was told.
    /// What is asked of one that asks another: that, and how.
    fn pass_on(&mut self, wake: Wake) {
        let (v, how) = match wake {
            Wake::Next(v) => (v, 0),
            Wake::Throw(v) => (v, 1),
            Wake::Return(v) => (v, 2),
        };
        self.stack.push(v);
        self.stack.push(Value::Num(f64::from(how)));
    }

    /// Asks the one asked, as `[value how]` on the stack says, which stay there.
    fn walk_pass(&mut self, walk: &Value) -> Res {
        let (v, how) = (self.top(1).clone(), self.top(0).clone());
        let Value::Num(how) = how else {
            return Ok(Value::Undef);
        };
        if how == 0.0 {
            return self.walk_with(walk, v);
        }
        let name = if how == 1.0 {
            n::kw_throw
        } else {
            n::kw_return
        };
        let of = match self.walk_parts(walk) {
            Some((of, _)) => of,
            None => Value::Undef,
        };
        let f = match of {
            Value::Obj(_) => self.get_method(&of, Key::Name(name))?,
            _ => None,
        };
        match f {
            Some(f) => {
                let got = self.call(&f, &of, &[v])?;
                match got {
                    Value::Obj(_) => Ok(got),
                    _ => self.type_error("Iterator result is not an object"),
                }
            }
            None if how == 2.0 => Err(Fault::Return(v)),
            // A plain list has no `throw`, but is not one that says so.
            None if matches!(of, Value::Undef) => Err(Fault::Throw(v)),
            None => {
                self.walk_end(walk)?;
                self.type_error("The iterator does not provide a 'throw' method")
            }
        }
    }

    fn walk_with(&mut self, walk: &Value, v: Value) -> Res {
        let Value::Obj(id) = *walk else {
            return Ok(Value::Undef);
        };
        let Kind::Walk(w) = &mut self.heap.obj_mut(id).kind else {
            return Ok(Value::Undef);
        };
        if w.kind == WalkKind::List {
            return match self.walk_next(walk)? {
                Some(v) => Ok(self.step(v, false)),
                None => Ok(self.step(Value::Undef, true)),
            };
        }
        let (of, next) = (w.of.clone(), w.next.clone());
        self.call(&next, &of, &[v])
    }

    /// Tells what is walked through that no more is wanted, when it is not at its end.
    fn walk_end(&mut self, walk: &Value) -> Res {
        let Some((of, _)) = self.walk_parts(walk) else {
            return Ok(Value::Undef);
        };
        let kind = match walk {
            Value::Obj(id) => match &self.heap.obj(*id).kind {
                Kind::Walk(w) => w.kind,
                _ => return Ok(Value::Undef),
            },
            _ => return Ok(Value::Undef),
        };
        self.walk_over(walk);
        if kind != WalkKind::Any {
            return Ok(Value::Undef);
        }
        match self.get_method(&of, Key::Name(n::kw_return))? {
            Some(f) => self.call(&f, &of, &[]),
            None => Ok(Value::Undef),
        }
    }
}

fn generator(code: &Code, promise: Id) -> Generator {
    Generator {
        aside: None,
        running: true,
        started: false,
        promise,
        asked: VecDeque::new(),
        is_async: code.is_async,
        yields: code.is_generator,
    }
}

/// What is left when one number is taken from another as often as it can be.
pub fn rest_of(a: f64, b: f64) -> f64 {
    let (x, y) = (a as i32, b as i32);
    if y > 0 && x > 0 && f64::from(x) == a && f64::from(y) == b {
        return f64::from(x % y);
    }
    a % b
}
