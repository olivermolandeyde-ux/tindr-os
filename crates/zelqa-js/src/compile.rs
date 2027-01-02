// SPDX-License-Identifier: Apache-2.0
//! Makes steps for the machine of the tree of a script.

use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::string::ToString;
use alloc::vec::Vec;
use core::cell::Cell;

use super::ast::{Class, Decl, Expr, ForHead, Func, Item, Key, Kind, Member, Part, Pat, Stmt};
use super::code::{Code, Links, Op, Script};
use super::lex::{Read, Sign, Wrong};
use super::names::{Name, Names, n};
use super::parse::names_in;
use super::text::Text;
use super::value::Value;

/// Why a `finally` is run; from 3 on, a jump out of what it stands around.
const ON: i32 = 0;
const THROWN: i32 = 1;
const RETURNED: i32 = 2;

#[derive(Debug, Clone, Copy)]
struct Var {
    name: Name,
    slot: u32,
    boxed: bool,
    constant: bool,
    /// Whether its value has been given where the reading has come to.
    ready: bool,
    /// The name of a function in itself: what is assigned to it is lost.
    deaf: bool,
}

#[derive(Debug, Default)]
struct Scope {
    vars: Vec<Var>,
    /// Places taken when it began.
    from: u32,
}

#[derive(Debug)]
enum Around {
    /// A loop: its labels, and the jumps to its end and to its next round.
    Loop(Vec<Name>, Vec<usize>, Vec<usize>),
    /// A `switch`, or a statement with a label.
    Block(Vec<Name>, Vec<usize>, bool),
    /// Inside a `try` whose `catch` waits.
    Try,
    /// Inside something with a `finally`: its two variables, the jumps to it, and the
    /// ways out that go through it.
    Last(u32, Vec<usize>, Vec<Out>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Out {
    Break(Option<Name>),
    Continue(Option<Name>),
}

struct State {
    code: Code,
    /// The last place that something leads to.
    led: usize,
    scopes: Vec<Scope>,
    next: u32,
    around: Vec<Around>,
    ups: Vec<(Name, bool)>,
    /// Names functions inside speak of.
    inner: Vec<Name>,
    labels: Vec<Name>,
    /// Ends of the chains with `?.` being made.
    chains: Vec<Vec<usize>>,
}

/// Makes a script or a module ready to run.
pub struct Compiler<'n> {
    names: &'n mut Names,
    states: Vec<State>,
    script: Rc<Script>,
    templates: &'n mut u32,
    /// Whether variables of the outermost function are those of the page.
    whole: bool,
    links: Option<Links>,
    /// The `with` around what is being made: its name, and the function and scope it is in.
    withs: Vec<(Name, usize, usize)>,
}

type Done = Read<()>;
/// What a class does once it is made: the slot or the name of the key, the value, and
/// whether it is a field.
type Later<'a> = (Option<u32>, Option<Name>, Option<&'a Func>, bool);

pub fn compile(
    func: &Func,
    names: &mut Names,
    script: Rc<Script>,
    templates: &mut u32,
) -> Read<Rc<Code>> {
    let mut c = Compiler {
        names,
        states: Vec::new(),
        script,
        templates,
        whole: true,
        links: None,
        withs: Vec::new(),
    };
    let code = c.function(func, func.name)?;
    Ok(Rc::new(code))
}

/// As [`compile`], for a module: its variables are boxes made before it runs, first those
/// that are other modules', then its own.
pub fn compile_module(
    func: &Func,
    names: &mut Names,
    script: Rc<Script>,
    templates: &mut u32,
) -> Read<(Rc<Code>, Links)> {
    let mut links = Links::default();
    gather(&func.body, &mut links);
    let mut own = Vec::new();
    declared(&func.body, &mut own, true);
    vars_in(&func.body, &mut own);
    for name in own {
        if !links.vars.contains(&name) {
            links.vars.push(name);
        }
    }
    let mut c = Compiler {
        names,
        states: Vec::new(),
        script,
        templates,
        whole: false,
        links: Some(links),
        withs: Vec::new(),
    };
    let code = c.function(func, func.name)?;
    let links = c.links.take().unwrap_or_default();
    Ok((Rc::new(code), links))
}

fn ask(links: &mut Links, module: &Text) -> u32 {
    let at = links.asks.iter().position(|a| a == module);
    at.unwrap_or_else(|| {
        links.asks.push(module.clone());
        links.asks.len() - 1
    }) as u32
}

fn gather(body: &[Stmt], links: &mut Links) {
    for one in body {
        match one {
            Stmt::Import(from, all) => {
                let from = ask(links, from);
                for (theirs, ours) in all {
                    links.imports.push((*ours, from, *theirs));
                }
            }
            Stmt::Export(None, all) => {
                for (ours, theirs) in all {
                    links.exports.push((*theirs, *ours));
                }
            }
            Stmt::Export(Some(from), all) => {
                let from = ask(links, from);
                for (ours, theirs) in all {
                    links.passed.push((*theirs, from, Some(*ours)));
                }
            }
            Stmt::ExportAll(from, name) => {
                let from = ask(links, from);
                match name {
                    Some(name) => links.passed.push((*name, from, None)),
                    None => links.passed_all.push(from),
                }
            }
            Stmt::ExportDefault(_) => {
                links.exports.push((n::kw_default, n::star_default));
                links.vars.push(n::star_default);
            }
            Stmt::Block(inner) => {
                if let [_, Stmt::Export(None, all)] = inner.as_slice() {
                    for (ours, theirs) in all {
                        links.exports.push((*theirs, *ours));
                    }
                }
            }
            _ => {}
        }
    }
}

/// `export` with a declaration is a block of the two, which has no scope of its own.
fn exported(one: &Stmt) -> Option<&Stmt> {
    match one {
        Stmt::Block(inner) => match inner.as_slice() {
            [what, Stmt::Export(None, _)] => Some(what),
            _ => None,
        },
        _ => None,
    }
}

/// The names `let`, `const` and `class` give straight in `body`, and functions when
/// `functions`.
fn declared(body: &[Stmt], out: &mut Vec<Name>, functions: bool) {
    for one in body {
        match exported(one).unwrap_or(one) {
            Stmt::Decl(Decl::Let | Decl::Const, all) => {
                all.iter().for_each(|(pat, _)| names_in(pat, out));
            }
            Stmt::Class(class) => out.push(class.name),
            Stmt::Func(f) if functions => out.push(f.name),
            _ => {}
        }
    }
}

/// The names `var` gives anywhere in `body`, functions inside it aside.
fn vars_in(body: &[Stmt], out: &mut Vec<Name>) {
    for one in body {
        vars_of(one, out);
    }
}

fn vars_of(one: &Stmt, out: &mut Vec<Name>) {
    match one {
        Stmt::Decl(Decl::Var, all) => all.iter().for_each(|(pat, _)| names_in(pat, out)),
        Stmt::If(_, a, b) => {
            vars_of(a, out);
            if let Some(b) = b {
                vars_of(b, out);
            }
        }
        Stmt::For(first, _, _, body) => {
            if let Some(first) = first {
                vars_of(first, out);
            }
            vars_of(body, out);
        }
        Stmt::ForIn(head, _, body) | Stmt::ForOf(head, _, body, _) => {
            if let ForHead::Decl(Decl::Var, pat) = head {
                names_in(pat, out);
            }
            vars_of(body, out);
        }
        Stmt::While(_, body)
        | Stmt::DoWhile(body, _)
        | Stmt::Label(_, body)
        | Stmt::With(_, body, _) => vars_of(body, out),
        Stmt::Try(body, catch, last) => {
            vars_in(body, out);
            if let Some((_, body)) = catch {
                vars_in(body, out);
            }
            if let Some(body) = last {
                vars_in(body, out);
            }
        }
        Stmt::Switch(_, cases) => cases.iter().for_each(|(_, body)| vars_in(body, out)),
        Stmt::Block(body) => vars_in(body, out),
        _ => {}
    }
}

/// Functions declared in blocks of `body`, but not straight in it: old scripts speak of
/// them from outside the block.
fn functions_in_blocks(body: &[Stmt], inside: bool, out: &mut Vec<Name>) {
    let one = |s: &Stmt, out: &mut Vec<Name>| match s {
        Stmt::Block(body) => functions_in_blocks(body, true, out),
        other => functions_in_blocks(core::slice::from_ref(other), true, out),
    };
    for s in body {
        match s {
            Stmt::Func(f) if inside => out.push(f.name),
            Stmt::If(_, a, b) => {
                one(a, out);
                if let Some(b) = b {
                    one(b, out);
                }
            }
            Stmt::For(_, _, _, body)
            | Stmt::ForIn(_, _, body)
            | Stmt::ForOf(_, _, body, _)
            | Stmt::While(_, body)
            | Stmt::DoWhile(body, _)
            | Stmt::With(_, body, _)
            | Stmt::Label(_, body) => one(body, out),
            Stmt::Try(body, catch, last) => {
                functions_in_blocks(body, true, out);
                if let Some((_, body)) = catch {
                    functions_in_blocks(body, true, out);
                }
                if let Some(body) = last {
                    functions_in_blocks(body, true, out);
                }
            }
            Stmt::Switch(_, cases) => cases
                .iter()
                .for_each(|(_, body)| functions_in_blocks(body, true, out)),
            Stmt::Block(body) => functions_in_blocks(body, true, out),
            _ => {}
        }
    }
}

enum Found {
    Local(Var),
    Up(u32, bool),
    Global,
}

impl Compiler<'_> {
    fn s(&mut self) -> &mut State {
        // There is always the one being made.
        let last = self.states.len() - 1;
        &mut self.states[last]
    }

    fn emit(&mut self, op: Op) -> usize {
        let state = self.s();
        let ops = &mut state.code.ops;
        // Steps that often follow each other are one, unless something leads in between.
        let len = ops.len();
        let last = (len > state.led).then(|| ops[len - 1]);
        let one = match (last, op) {
            (Some(Op::LdLoc(a)), Op::LdLoc(b)) if a.max(b) < 65536 => {
                Some(Op::LdLoc2(a as u16, b as u16))
            }
            (Some(Op::LdLoc(a)), Op::Int(v)) if a < 65536 => Some(Op::LdLocInt(a as u16, v)),
            (Some(Op::Less), Op::JumpTrue(to)) => Some(Op::JumpLess(to)),
            (Some(Op::Less), Op::JumpFalse(to)) => Some(Op::JumpNotLess(to)),
            _ => None,
        };
        if let Some(one) = one {
            ops[len - 1] = one;
            return len - 1;
        }
        if let Op::Pop = op
            && len >= state.led + 2
            && let [.., Op::Dup, Op::StLoc(at)] = ops[..]
        {
            ops.truncate(len - 2);
            if let [.., Op::LdLoc(from), Op::Inc] = ops[state.led.min(len - 2)..]
                && from == at
            {
                ops.truncate(len - 4);
                ops.push(Op::IncLoc(at));
            } else {
                ops.push(Op::StLoc(at));
            }
            return ops.len() - 1;
        }
        ops.push(op);
        ops.len() - 1
    }

    /// The place of the next step, which something may lead to.
    fn here(&mut self) -> u32 {
        let state = self.s();
        state.led = state.code.ops.len();
        state.led as u32
    }

    /// Makes the jump at `at` lead to `to`.
    fn lead(&mut self, at: usize, to: u32) {
        let op = &mut self.s().code.ops[at];
        *op = match *op {
            Op::Jump(_) => Op::Jump(to),
            Op::JumpFalse(_) => Op::JumpFalse(to),
            Op::JumpTrue(_) => Op::JumpTrue(to),
            Op::JumpLess(_) => Op::JumpLess(to),
            Op::JumpNotLess(_) => Op::JumpNotLess(to),
            Op::FalseKeep(_) => Op::FalseKeep(to),
            Op::TrueKeep(_) => Op::TrueKeep(to),
            Op::ThereKeep(_) => Op::ThereKeep(to),
            Op::DefinedKeep(_) => Op::DefinedKeep(to),
            Op::Maybe(_) => Op::Maybe(to),
            Op::MaybeCall(_) => Op::MaybeCall(to),
            Op::Try(_) => Op::Try(to),
            Op::TryLast(_) => Op::TryLast(to),
            other => other,
        };
    }

    fn lead_here(&mut self, at: usize) {
        let here = self.here();
        self.lead(at, here);
    }

    fn lead_all(&mut self, all: Vec<usize>, to: u32) {
        for at in all {
            self.lead(at, to);
        }
    }

    fn place(&mut self, at: u32) {
        let here = self.s().code.ops.len() as u32;
        self.s().code.places.push((here, at));
    }

    fn constant(&mut self, value: Value) -> u32 {
        let consts = &mut self.s().code.consts;
        consts.push(value);
        consts.len() as u32 - 1
    }

    fn string(&mut self, text: Text) {
        let at = self.constant(Value::Str(text));
        self.emit(Op::Const(at));
    }

    fn name_text(&mut self, name: Name) {
        let text = self.names.text(name).clone();
        self.string(text);
    }

    fn number(&mut self, v: f64) {
        let whole = v as i32;
        if f64::from(whole) == v && !(v == 0.0 && v.is_sign_negative()) {
            self.emit(Op::Int(whole));
        } else {
            let at = self.constant(Value::Num(v));
            self.emit(Op::Const(at));
        }
    }

    // ----- variables -----

    fn slot(&mut self) -> u32 {
        let s = self.s();
        let slot = s.next;
        s.next += 1;
        s.code.locals = s.code.locals.max(s.next);
        slot
    }

    fn open(&mut self) {
        let s = self.s();
        let from = s.next;
        s.scopes.push(Scope {
            vars: Vec::new(),
            from,
        });
    }

    fn shut(&mut self) {
        let s = self.s();
        if let Some(scope) = s.scopes.pop() {
            s.next = scope.from;
        }
    }

    fn known_here(&mut self, name: Name) -> bool {
        self.s()
            .scopes
            .last()
            .is_some_and(|s| s.vars.iter().any(|v| v.name == name))
    }

    fn add_var(&mut self, name: Name, slot: u32, constant: bool, ready: bool) -> Var {
        let s = self.s();
        let var = Var {
            name,
            slot,
            boxed: s.inner.binary_search(&name).is_ok(),
            constant,
            ready,
            deaf: false,
        };
        if let Some(scope) = s.scopes.last_mut() {
            scope.vars.push(var);
        }
        var
    }

    /// `let`, `const` or `class`: there, but not to be read yet.
    fn declare(&mut self, name: Name, constant: bool) {
        let slot = self.slot();
        let var = self.add_var(name, slot, constant, false);
        if var.boxed {
            self.emit(Op::NewBox(slot));
        }
    }

    /// Whether variables declared here are those of the whole page.
    fn is_whole(&self) -> bool {
        self.whole && self.states.len() == 1 && self.states[0].scopes.len() == 1
    }

    /// Whether the innermost scope has a variable of its own by this name.
    fn is_here(&self, name: Name) -> bool {
        let scope = self.states.last().and_then(|s| s.scopes.last());
        scope.is_some_and(|scope| scope.vars.iter().any(|v| v.name == name))
    }

    fn is_module(&self) -> bool {
        self.links.is_some() && self.states.len() == 1 && self.states[0].scopes.len() == 1
    }

    fn look_in(&self, state: usize, name: Name) -> Option<Var> {
        let scopes = &self.states[state].scopes;
        let find = |s: &Scope| s.vars.iter().rev().find(|v| v.name == name).copied();
        scopes.iter().rev().find_map(find)
    }

    fn up_in(&mut self, state: usize, name: Name) -> Option<(u32, bool)> {
        if let Some(at) = self.states[state].ups.iter().position(|u| u.0 == name) {
            return Some((at as u32, self.states[state].ups[at].1));
        }
        if state == 0 {
            // The variables of a module are boxes made before it runs.
            let links = self.links.as_ref()?;
            let theirs = links.imports.iter().position(|i| i.0 == name);
            let ours = || {
                let at = links.vars.iter().position(|v| *v == name)?;
                Some(links.imports.len() + at)
            };
            return Some((theirs.or_else(ours)? as u32, theirs.is_some()));
        }
        let (is_local, index, constant) = match self.look_in(state - 1, name) {
            Some(var) => (true, var.slot, var.constant),
            None => {
                let (at, constant) = self.up_in(state - 1, name)?;
                (false, at, constant)
            }
        };
        let s = &mut self.states[state];
        s.code.ups.push((is_local, index));
        s.ups.push((name, constant));
        Some((s.ups.len() as u32 - 1, constant))
    }

    fn find(&mut self, name: Name) -> Found {
        let state = self.states.len() - 1;
        if let Some(var) = self.look_in(state, name) {
            return Found::Local(var);
        }
        match self.up_in(state, name) {
            Some((at, constant)) => Found::Up(at, constant),
            None => Found::Global,
        }
    }

    /// Asks each `with` that comes before the variable itself, soonest the innermost. What
    /// is there does what `op` says and goes to where these lead.
    fn ask_withs(&mut self, name: Name, op: Op) -> Vec<usize> {
        if self.withs.is_empty() || self.names.text(name).get(0) == Some(37) {
            return Vec::new();
        }
        let mut place = None;
        for (at, state) in self.states.iter().enumerate().rev() {
            let in_scope = |s: &Scope| s.vars.iter().any(|v| v.name == name);
            if let Some(scope) = state.scopes.iter().rposition(in_scope) {
                place = Some((at, scope + 1));
                break;
            }
        }
        let before = |w: &(Name, usize, usize)| place.is_none_or(|p| p <= (w.1, w.2));
        let all: Vec<Name> = self
            .withs
            .iter()
            .rev()
            .filter(|w| before(w))
            .map(|w| w.0)
            .collect();
        let mut jumps = Vec::new();
        for with in all {
            self.load(with);
            self.emit(op);
            jumps.push(self.emit(Op::Jump(0)));
            self.here();
        }
        jumps
    }

    fn past(&mut self, jumps: Vec<usize>) {
        if !jumps.is_empty() {
            let here = self.here();
            self.lead_all(jumps, here);
        }
    }

    fn load(&mut self, name: Name) {
        let found = self.ask_withs(name, Op::WithGet(name));
        self.load_own(name);
        self.past(found);
    }

    fn load_own(&mut self, name: Name) {
        let op = match self.find(name) {
            Found::Local(v) if v.boxed => Op::LdBox(v.slot),
            Found::Local(v) if !v.ready => Op::ThrowEarly(name),
            Found::Local(v) => Op::LdLoc(v.slot),
            Found::Up(at, _) => Op::LdUp(at),
            Found::Global => Op::LdGlobal(name),
        };
        self.emit(op);
        if let Op::ThrowEarly(_) = op {
            self.emit(Op::Undef);
        }
    }

    /// Gives a variable that is there the value on top, which is dropped.
    fn store(&mut self, name: Name) {
        let found = self.ask_withs(name, Op::WithSet(name));
        self.store_own(name);
        self.past(found);
    }

    /// Whether it is the name of a function in itself.
    fn is_deaf(&self, name: Name) -> bool {
        let mut all = (0..self.states.len()).rev();
        all.find_map(|at| self.look_in(at, name))
            .is_some_and(|v| v.deaf)
    }

    fn store_own(&mut self, name: Name) {
        let strict = self.s().code.strict;
        let op = match self.find(name) {
            Found::Local(_) | Found::Up(..) if self.is_deaf(name) => match strict {
                true => Op::ThrowConst(name),
                false => Op::Pop,
            },
            Found::Local(v) if v.constant && (v.ready || v.boxed) => Op::ThrowConst(name),
            Found::Local(v) if v.boxed => Op::StBox(v.slot),
            Found::Local(v) if !v.ready => Op::ThrowEarly(name),
            Found::Local(v) => Op::StLoc(v.slot),
            Found::Up(_, true) => Op::ThrowConst(name),
            Found::Up(at, false) => Op::StUp(at),
            Found::Global if strict => Op::StGlobalStrict(name),
            Found::Global => Op::StGlobal(name),
        };
        self.emit(op);
    }

    /// Gives a variable declared here its first value.
    fn init(&mut self, name: Name, how: Decl) {
        if how == Decl::Var {
            return self.store(name);
        }
        if self.is_whole() {
            self.emit(Op::InitLex(name));
            return;
        }
        if self.is_module()
            && let Some((at, _)) = self.up_in(0, name)
        {
            self.emit(Op::InitUp(at));
            return;
        }
        let s = self.s();
        let found = s
            .scopes
            .last_mut()
            .and_then(|scope| scope.vars.iter_mut().rev().find(|v| v.name == name));
        let op = match found {
            Some(var) => {
                var.ready = true;
                match var.boxed {
                    true => Op::InitBox(var.slot),
                    false => Op::StLoc(var.slot),
                }
            }
            None => Op::Pop,
        };
        self.emit(op);
    }

    // ----- functions -----

    fn state(&mut self, f: &Func, name: Name) -> State {
        State {
            led: 0,
            code: Code {
                ops: Vec::new(),
                consts: Vec::new(),
                funcs: Vec::new(),
                name,
                length: f.params.iter().take_while(|p| p.1.is_none()).count() as u32,
                params: f.params.len() as u32,
                locals: 0,
                rest: None,
                arguments: None,
                kind: f.kind,
                is_async: f.is_async,
                is_generator: f.is_generator,
                strict: f.strict,
                ups: Vec::new(),
                places: Vec::new(),
                src: f.src,
                script: self.script.clone(),
                hints: Vec::new(),
            },
            scopes: Vec::new(),
            next: 0,
            around: Vec::new(),
            ups: Vec::new(),
            inner: f.inner.clone(),
            labels: Vec::new(),
            chains: Vec::new(),
        }
    }

    fn function(&mut self, f: &Func, name: Name) -> Read<Code> {
        let state = self.state(f, name);
        self.states.push(state);
        self.open();
        if self.is_whole() {
            // The value of the last statement, for one who runs a script to know.
            self.slot();
        }
        let arrow = f.kind == Kind::Arrow;
        // The places of the parameters come first.
        for (pat, _) in &f.params {
            let slot = self.slot();
            if let Pat::Name(name, _) = pat {
                let var = self.add_var(*name, slot, false, true);
                if var.boxed {
                    self.emit(Op::Box(slot));
                }
            }
        }
        if f.rest.is_some() {
            let slot = self.slot();
            self.s().code.rest = Some(slot);
        }
        if !arrow {
            self.own_words(f);
        }
        for (at, (pat, or)) in f.params.iter().enumerate() {
            if let (Pat::Name(..), None) = (pat, or) {
                continue;
            }
            let at = at as u32;
            match pat {
                Pat::Name(name, _) => {
                    self.load(*name);
                    if let Some(or) = or {
                        self.or_else(or, *name)?;
                    }
                    self.store(*name);
                }
                pat => {
                    self.emit(Op::LdLoc(at));
                    if let Some(or) = or {
                        self.or_else(or, n::empty)?;
                    }
                    self.declare_pattern(pat);
                    self.bind(pat, Some(Decl::Let))?;
                }
            }
        }
        if let (Some(pat), Some(slot)) = (&f.rest, self.s().code.rest) {
            self.emit(Op::LdLoc(slot));
            self.declare_pattern(pat);
            self.bind(pat, Some(Decl::Let))?;
        }
        if f.own_name && !self.known_here(f.name) {
            let mut vars = Vec::new();
            vars_in(&f.body, &mut vars);
            declared(&f.body, &mut vars, true);
            if !vars.contains(&f.name) {
                let slot = self.slot();
                let var = self.add_var(f.name, slot, false, true);
                self.emit(Op::LdFunc);
                self.emit(Op::StLoc(slot));
                if var.boxed {
                    self.emit(Op::Box(slot));
                }
                if let Some(var) = self.s().scopes[0].vars.last_mut() {
                    var.deaf = true;
                }
            }
        }
        if f.is_generator {
            self.emit(Op::Start);
        }
        self.body(f)?;
        match (f.kind, self.is_whole()) {
            (Kind::DerivedMaker, _) => self.this(),
            (_, true) => {
                self.emit(Op::LdLoc(0));
            }
            _ => {
                self.emit(Op::Undef);
            }
        }
        self.emit(Op::Return);
        self.shut();
        let Some(state) = self.states.pop() else {
            return Err(Wrong {
                what: "no function".to_string(),
                at: 0,
            });
        };
        let mut code = state.code;
        code.hints = code.ops.iter().map(|_| Cell::new(0)).collect();
        code.ops.shrink_to_fit();
        code.consts.shrink_to_fit();
        code.places.shrink_to_fit();
        Ok(code)
    }

    /// `this`, `arguments` and their like, where they are spoken of from arrows.
    fn own_words(&mut self, f: &Func) {
        let derived = f.kind == Kind::DerivedMaker;
        let inner = |name: Name| f.inner.binary_search(&name).is_ok();
        if derived {
            let slot = self.slot();
            self.add_var(n::this_, slot, false, true);
            if inner(n::this_) {
                self.emit(Op::NewBox(slot));
            } else {
                self.emit(Op::Hole);
                self.emit(Op::StLoc(slot));
            }
        }
        for (name, op) in [
            (n::this_, Op::LdThis),
            (n::home, Op::LdHome),
            (n::new_target, Op::LdNewTarget),
        ] {
            if inner(name) && !(derived && name == n::this_) {
                let slot = self.slot();
                self.add_var(name, slot, false, true);
                self.emit(op);
                self.emit(Op::StLoc(slot));
                self.emit(Op::Box(slot));
            }
        }
        if f.arguments && !self.known_here(n::arguments) && !(self.states.len() == 1) {
            let slot = self.slot();
            self.s().code.arguments = Some(slot);
            let var = self.add_var(n::arguments, slot, false, true);
            if var.boxed {
                self.emit(Op::Box(slot));
            }
        }
    }

    fn body(&mut self, f: &Func) -> Done {
        let mut vars = Vec::new();
        vars_in(&f.body, &mut vars);
        if !f.strict {
            let mut taken = Vec::new();
            declared(&f.body, &mut taken, false);
            let mut more = Vec::new();
            functions_in_blocks(&f.body, false, &mut more);
            more.retain(|name| !taken.contains(name));
            vars.extend(more);
        }
        if self.is_whole() {
            for name in vars {
                self.emit(Op::DeclVar(name));
            }
            for one in &f.body {
                let mut names = Vec::new();
                declared(core::slice::from_ref(one), &mut names, false);
                let constant = matches!(one, Stmt::Decl(Decl::Const, _));
                for name in names {
                    self.emit(match constant {
                        true => Op::DeclConst(name),
                        false => Op::DeclLex(name),
                    });
                }
            }
        } else if self.is_module() {
            // Those of `var` can be read from the start.
            for name in vars {
                if let Some((at, _)) = self.up_in(0, name) {
                    self.emit(Op::Undef);
                    self.emit(Op::InitUp(at));
                }
            }
        } else {
            let mut functions = Vec::new();
            for one in &f.body {
                if let Stmt::Func(f) = one {
                    functions.push(f.name);
                }
            }
            for name in vars.into_iter().chain(functions) {
                if !self.known_here(name) {
                    let slot = self.slot();
                    let var = self.add_var(name, slot, false, true);
                    // A place may have been used before, by a pattern of the parameters.
                    if var.boxed {
                        self.emit(Op::Undef);
                        self.emit(Op::StLoc(slot));
                        self.emit(Op::Box(slot));
                    }
                }
            }
            self.declare_all(&f.body)?;
        }
        self.hoist(&f.body)?;
        self.statements(&f.body)
    }

    /// `let`, `const` and `class` straight in `body`. Each has its name to itself there.
    fn declare_all(&mut self, body: &[Stmt]) -> Done {
        let mut own = Vec::new();
        declared(body, &mut own, false);
        if own.len() > 1 || (!own.is_empty() && body.len() > 1) {
            let mut others = Vec::new();
            vars_in(body, &mut others);
            others.extend(
                body.iter()
                    .filter_map(|one| match exported(one).unwrap_or(one) {
                        Stmt::Func(f) => Some(f.name),
                        _ => None,
                    }),
            );
            let mut seen: BTreeSet<Name> = others.into_iter().collect();
            if let Some(twice) = own.into_iter().find(|name| !seen.insert(*name)) {
                let name = self.names.text(twice).read();
                return Err(Wrong {
                    what: alloc::format!("Identifier '{name}' has already been declared"),
                    at: 0,
                });
            }
        }
        for one in body {
            match exported(one).unwrap_or(one) {
                Stmt::Decl(how @ (Decl::Let | Decl::Const), all) => {
                    let mut names = Vec::new();
                    all.iter().for_each(|(pat, _)| names_in(pat, &mut names));
                    for name in names {
                        self.declare(name, *how == Decl::Const);
                    }
                }
                Stmt::Class(class) => self.declare(class.name, false),
                _ => {}
            }
        }
        Ok(())
    }

    /// Functions are there from the start of what they stand in.
    fn hoist(&mut self, body: &[Stmt]) -> Done {
        for one in body {
            if let Stmt::Func(f) = exported(one).unwrap_or(one) {
                let name = match f.name {
                    n::star_default => n::kw_default,
                    name => name,
                };
                self.closure(f, name)?;
                if self.is_whole() {
                    self.emit(Op::InitVar(f.name));
                } else if self.is_module() || self.is_here(f.name) {
                    // Nothing was in it before, which is no fault.
                    self.init(f.name, Decl::Let);
                } else {
                    self.store(f.name);
                }
            }
        }
        Ok(())
    }

    fn closure(&mut self, f: &Func, name: Name) -> Done {
        let code = self.function(f, name)?;
        let funcs = &mut self.s().code.funcs;
        funcs.push(Rc::new(code));
        let at = funcs.len() as u32 - 1;
        self.emit(Op::Closure(at));
        Ok(())
    }

    // ----- patterns -----

    fn declare_pattern(&mut self, pat: &Pat) {
        let mut names = Vec::new();
        names_in(pat, &mut names);
        for name in names {
            self.declare(name, false);
        }
    }

    /// Takes `or` instead when the value on top is `undefined`.
    fn or_else(&mut self, or: &Expr, name: Name) -> Done {
        let there = self.emit(Op::DefinedKeep(0));
        self.named(or, name)?;
        self.lead_here(there);
        Ok(())
    }

    /// Gives what `pat` names the value on top, which is dropped.
    fn bind(&mut self, pat: &Pat, how: Option<Decl>) -> Done {
        match pat {
            Pat::Name(name, at) => {
                self.place(*at);
                match how {
                    Some(how) => self.init(*name, how),
                    None => self.store(*name),
                }
            }
            Pat::To(e) => {
                self.emit_target(e)?;
            }
            Pat::Array(items, rest) => {
                let walk = self.slot();
                let why = self.slot();
                self.emit(Op::Walk(walk));
                self.emit(Op::Int(ON));
                self.emit(Op::StLoc(why));
                for item in items {
                    self.emit(Op::WalkOr(walk));
                    match item {
                        None => {
                            self.emit(Op::Pop);
                        }
                        Some((pat, or)) => {
                            if let Some(or) = or {
                                self.or_else(or, name_of(pat))?;
                            }
                            self.bind(pat, how)?;
                        }
                    }
                }
                if let Some(rest) = rest {
                    self.emit(Op::WalkRest(walk));
                    self.bind(rest, how)?;
                }
                self.emit(Op::WalkEnd(walk));
            }
            Pat::Object(props, rest) => {
                self.emit(Op::NeedObject);
                let mut keys = Vec::new();
                for (key, pat, or) in props {
                    self.emit(Op::Dup);
                    match key {
                        Key::Name(name) => {
                            keys.push(Err(*name));
                            self.emit(Op::Get(*name));
                        }
                        Key::Computed(e) => {
                            self.expr(e)?;
                            if rest.is_some() {
                                let slot = self.slot();
                                self.emit(Op::ToKey);
                                self.emit(Op::TeeLoc(slot));
                                keys.push(Ok(slot));
                            }
                            self.emit(Op::GetAt);
                        }
                        Key::Private(_) => return self.wrong("Unexpected identifier"),
                    }
                    if let Some(or) = or {
                        self.or_else(or, name_of(pat))?;
                    }
                    self.bind(pat, how)?;
                }
                if let Some(rest) = rest {
                    let count = keys.len() as u32;
                    for key in keys {
                        match key {
                            Ok(slot) => {
                                self.emit(Op::LdLoc(slot));
                            }
                            Err(name) => self.name_text(name),
                        }
                    }
                    self.emit(Op::Rest(count));
                    self.bind(rest, how)?;
                }
                self.emit(Op::Pop);
            }
        }
        Ok(())
    }

    /// Assigns the value on top to a member of something, and drops it.
    fn emit_target(&mut self, e: &Expr) -> Done {
        match e {
            Expr::Dot(o, name, _, at) => {
                self.expr(o)?;
                self.emit(Op::Swap);
                self.place(*at);
                self.set(*name);
            }
            Expr::At(o, k, _, at) => {
                // The value waits in a place of its own.
                let slot = self.slot();
                self.emit(Op::StLoc(slot));
                self.expr(o)?;
                self.expr(k)?;
                self.emit(Op::LdLoc(slot));
                self.place(*at);
                self.set_at();
            }
            Expr::Private(o, name, _, at) => {
                let slot = self.slot();
                self.emit(Op::StLoc(slot));
                self.expr(o)?;
                self.private(*name)?;
                self.emit(Op::LdLoc(slot));
                self.place(*at);
                self.emit(Op::SetPrivate);
            }
            _ => return self.wrong("Invalid destructuring assignment target"),
        }
        self.emit(Op::Pop);
        Ok(())
    }

    fn set(&mut self, name: Name) {
        let op = match self.s().code.strict {
            true => Op::SetStrict(name),
            false => Op::Set(name),
        };
        self.emit(op);
    }

    fn set_at(&mut self) {
        let op = match self.s().code.strict {
            true => Op::SetAtStrict,
            false => Op::SetAt,
        };
        self.emit(op);
    }

    fn wrong<T>(&mut self, what: &str) -> Read<T> {
        let at = self.s().code.places.last().map_or(0, |p| p.1);
        Err(Wrong {
            what: what.to_string(),
            at,
        })
    }

    // ----- statements -----

    fn statements(&mut self, body: &[Stmt]) -> Done {
        body.iter().try_for_each(|one| self.statement(one))
    }

    /// A block with a scope of its own.
    fn block(&mut self, body: &[Stmt]) -> Done {
        let plain = |s: &Stmt| {
            !matches!(
                s,
                Stmt::Decl(Decl::Let | Decl::Const, _) | Stmt::Class(_) | Stmt::Func(_)
            )
        };
        if body.iter().all(plain) {
            return self.statements(body);
        }
        self.open();
        self.declare_all(body)?;
        if self.s().code.strict {
            for one in body {
                if let Stmt::Func(f) = one {
                    let slot = self.slot();
                    let var = self.add_var(f.name, slot, false, true);
                    if var.boxed {
                        self.emit(Op::NewBox(slot));
                    }
                }
            }
        }
        // Not those of the whole page, whatever scope this is.
        self.hoist(body)?;
        self.statements(body)?;
        self.shut();
        Ok(())
    }

    fn statement(&mut self, one: &Stmt) -> Done {
        match one {
            Stmt::Empty
            | Stmt::Func(_)
            | Stmt::Import(..)
            | Stmt::Export(..)
            | Stmt::ExportAll(..) => {}
            Stmt::Expr(e) => {
                if self.whole && self.states.len() == 1 {
                    self.expr(e)?;
                    self.emit(Op::StLoc(0));
                } else {
                    self.effect(e)?;
                }
            }
            Stmt::Decl(how, all) => {
                for (pat, value) in all {
                    match value {
                        Some(value) => self.named(value, name_of(pat))?,
                        None if *how == Decl::Var => continue,
                        None => {
                            self.emit(Op::Undef);
                        }
                    }
                    self.bind(pat, Some(*how))?;
                }
            }
            Stmt::Class(class) => {
                self.class(class, class.name)?;
                self.init(class.name, Decl::Let);
            }
            Stmt::ExportDefault(e) => {
                self.named(e, n::kw_default)?;
                self.init(n::star_default, Decl::Let);
            }
            Stmt::Return(value) => self.give_back(value.as_ref())?,
            Stmt::If(test, then, other) => {
                let no = self.test(test, false)?;
                self.lone(then)?;
                if let Some(other) = other {
                    let end = self.emit(Op::Jump(0));
                    let here = self.here();
                    self.lead_all(no, here);
                    self.lone(other)?;
                    self.lead_here(end);
                } else {
                    let here = self.here();
                    self.lead_all(no, here);
                }
            }
            Stmt::For(first, test, step, body) => {
                self.for_loop(first.as_deref(), test.as_ref(), step.as_ref(), body)?
            }
            Stmt::ForIn(head, of, body) => self.for_in(head, of, body)?,
            Stmt::ForOf(head, of, body, waits) => self.for_of(head, of, body, *waits)?,
            Stmt::With(of, body, name) => {
                self.expr(of)?;
                self.emit(Op::ToObject);
                self.open();
                let slot = self.slot();
                self.emit(Op::NewBox(slot));
                self.emit(Op::InitBox(slot));
                self.add_var(*name, slot, true, true);
                if let Some(var) = self.s().scopes.last_mut().and_then(|s| s.vars.last_mut()) {
                    var.boxed = true;
                }
                let place = (*name, self.states.len() - 1, self.s().scopes.len());
                self.withs.push(place);
                self.lone(body)?;
                self.withs.pop();
                self.shut();
            }
            Stmt::While(test, body) => {
                self.enter_loop();
                let top = self.here();
                let no = self.test(test, false)?;
                self.lone(body)?;
                self.leave_loop(top, Some(top), no);
            }
            Stmt::DoWhile(body, test) => {
                self.enter_loop();
                let top = self.here();
                self.lone(body)?;
                let again = self.here();
                let yes = self.test(test, true)?;
                self.lead_all(yes, top);
                self.leave_loop(again, None, Vec::new());
            }
            Stmt::Break(label, at) => {
                self.place(*at);
                self.go_out(Out::Break(*label))?;
            }
            Stmt::Continue(label, at) => {
                self.place(*at);
                self.go_out(Out::Continue(*label))?;
            }
            Stmt::Throw(e, at) => {
                self.expr(e)?;
                self.place(*at);
                self.emit(Op::Throw);
            }
            Stmt::Try(body, catch, last) => match last {
                None => self.try_catch(body, catch.as_ref())?,
                Some(last) => {
                    let why = self.enter_last();
                    match catch {
                        Some(_) => self.try_catch(body, catch.as_ref())?,
                        None => self.block(body)?,
                    }
                    self.leave_last(why, |c| c.block(last))?;
                }
            },
            Stmt::Switch(on, cases) => self.switch(on, cases)?,
            Stmt::Label(name, body) => {
                self.s().labels.push(*name);
                let looped = matches!(
                    **body,
                    Stmt::For(..)
                        | Stmt::ForIn(..)
                        | Stmt::ForOf(..)
                        | Stmt::While(..)
                        | Stmt::DoWhile(..)
                        | Stmt::Label(..)
                );
                if looped {
                    return self.statement(body);
                }
                let labels = core::mem::take(&mut self.s().labels);
                self.s()
                    .around
                    .push(Around::Block(labels, Vec::new(), false));
                self.lone(body)?;
                self.leave_block();
            }
            Stmt::Block(body) => match exported(one) {
                Some(what) => self.statement(what)?,
                None => self.block(body)?,
            },
        }
        Ok(())
    }

    /// One that stands alone after an `if` or a loop, where a function is as in a block.
    fn lone(&mut self, one: &Stmt) -> Done {
        match one {
            Stmt::Func(_) => self.block(core::slice::from_ref(one)),
            one => self.statement(one),
        }
    }

    fn enter_loop(&mut self) {
        let labels = core::mem::take(&mut self.s().labels);
        self.s()
            .around
            .push(Around::Loop(labels, Vec::new(), Vec::new()));
    }

    /// `next`: where `continue` goes. `back`: where the loop begins again.
    fn leave_loop(&mut self, next: u32, back: Option<u32>, no: Vec<usize>) {
        if let Some(back) = back {
            self.emit(Op::Jump(back));
        }
        if let Some(Around::Loop(_, breaks, nexts)) = self.s().around.pop() {
            self.lead_all(nexts, next);
            let here = self.here();
            self.lead_all(breaks, here);
            self.lead_all(no, here);
        }
    }

    fn leave_block(&mut self) {
        if let Some(Around::Block(_, breaks, _)) = self.s().around.pop() {
            let here = self.here();
            self.lead_all(breaks, here);
        }
    }

    fn for_loop(
        &mut self,
        first: Option<&Stmt>,
        test: Option<&Expr>,
        step: Option<&Expr>,
        body: &Stmt,
    ) -> Done {
        self.open();
        // Labels are for the loop, not for what comes before it.
        let labels = core::mem::take(&mut self.s().labels);
        let mut boxed = Vec::new();
        if let Some(first) = first {
            self.declare_all(core::slice::from_ref(first))?;
            self.statement(first)?;
            if let Some(scope) = self.s().scopes.last() {
                boxed = scope
                    .vars
                    .iter()
                    .filter(|v| v.boxed && !v.constant)
                    .map(|v| v.slot)
                    .collect();
            }
        }
        self.s().labels = labels;
        self.enter_loop();
        let no = match test {
            Some(test) => self.test(test, false)?,
            None => Vec::new(),
        };
        let top = self.here();
        self.lone(body)?;
        let next = self.here();
        for slot in boxed {
            self.emit(Op::Rebox(slot));
        }
        if let Some(step) = step {
            self.effect(step)?;
        }
        // The test stands at the end as well, for one jump less in each round.
        let mut again = Some(top);
        if let Some(test) = test {
            let yes = self.test(test, true)?;
            self.lead_all(yes, top);
            again = None;
        }
        self.leave_loop(next, again, no);
        self.shut();
        Ok(())
    }

    /// Gives the variable at the head of a loop the value on top.
    fn head(&mut self, head: &ForHead) -> Done {
        match head {
            ForHead::Pat(pat) => self.bind(pat, None),
            ForHead::Decl(Decl::Var, pat) => self.bind(pat, Some(Decl::Var)),
            ForHead::Decl(how, pat) => {
                let mut names = Vec::new();
                names_in(pat, &mut names);
                for name in names {
                    self.declare(name, *how == Decl::Const);
                }
                self.bind(pat, Some(*how))
            }
        }
    }

    fn for_in(&mut self, head: &ForHead, of: &Expr, body: &Stmt) -> Done {
        self.open();
        let labels = core::mem::take(&mut self.s().labels);
        let walk = self.slot();
        self.expr(of)?;
        self.emit(Op::WalkKeys(walk));
        self.s().labels = labels;
        self.enter_loop();
        let top = self.here();
        self.emit(Op::WalkNext(walk));
        let no = Vec::from([self.emit(Op::Jump(0))]);
        self.open();
        self.head(head)?;
        self.lone(body)?;
        self.shut();
        self.leave_loop(top, Some(top), no);
        self.shut();
        Ok(())
    }

    fn for_of(&mut self, head: &ForHead, of: &Expr, body: &Stmt, waits: bool) -> Done {
        self.open();
        let labels = core::mem::take(&mut self.s().labels);
        let walk = self.slot();
        self.expr(of)?;
        self.emit(match waits {
            true => Op::WalkAsync(walk),
            false => Op::Walk(walk),
        });
        // Left before its end, the walk is told so; the variable after it says why.
        let why = self.enter_last();
        self.s().labels = labels;
        self.enter_loop();
        let top = self.here();
        if waits {
            self.emit(Op::WalkCall(walk));
            self.emit(Op::Await);
            self.emit(Op::WalkTake(walk));
        } else {
            self.emit(Op::WalkNext(walk));
        }
        let no = Vec::from([self.emit(Op::Jump(0))]);
        self.open();
        self.head(head)?;
        self.lone(body)?;
        self.shut();
        self.leave_loop(top, Some(top), no);
        self.leave_last(why, |c| {
            if waits {
                c.emit(Op::WalkEndAsync(walk));
                c.emit(Op::Await);
                c.emit(Op::Pop);
            } else {
                c.emit(Op::WalkEnd(walk));
            }
            Ok(())
        })?;
        self.shut();
        Ok(())
    }

    fn switch(&mut self, on: &Expr, cases: &[(Option<Expr>, Vec<Stmt>)]) -> Done {
        self.open();
        let labels = core::mem::take(&mut self.s().labels);
        let value = self.slot();
        self.expr(on)?;
        self.emit(Op::StLoc(value));
        self.open();
        for (_, body) in cases {
            self.declare_all(body)?;
        }
        // One case may be come to without what another declares.
        if let Some(scope) = self.s().scopes.last_mut() {
            let unboxed: Vec<u32> = scope
                .vars
                .iter()
                .filter(|v| !v.boxed)
                .map(|v| v.slot)
                .collect();
            for slot in unboxed {
                self.emit(Op::Undef);
                self.emit(Op::StLoc(slot));
            }
        }
        for (_, body) in cases {
            if self.s().code.strict {
                for one in body {
                    if let Stmt::Func(f) = one {
                        let slot = self.slot();
                        let var = self.add_var(f.name, slot, false, true);
                        if var.boxed {
                            self.emit(Op::NewBox(slot));
                        }
                    }
                }
            }
            self.hoist(body)?;
        }
        self.s()
            .around
            .push(Around::Block(labels, Vec::new(), true));
        let mut jumps = Vec::new();
        for (test, _) in cases {
            if let Some(test) = test {
                self.emit(Op::LdLoc(value));
                self.expr(test)?;
                self.emit(Op::Same);
                jumps.push(Some(self.emit(Op::JumpTrue(0))));
            } else {
                jumps.push(None);
            }
        }
        let none = self.emit(Op::Jump(0));
        let mut or = None;
        for ((_, body), jump) in cases.iter().zip(jumps) {
            let here = self.here();
            match jump {
                Some(jump) => self.lead(jump, here),
                None => or = Some(here),
            }
            self.statements(body)?;
        }
        let end = self.here();
        self.lead(none, or.unwrap_or(end));
        self.leave_block();
        self.shut();
        self.shut();
        Ok(())
    }

    fn try_catch(&mut self, body: &[Stmt], catch: Option<&(Option<Pat>, Vec<Stmt>)>) -> Done {
        let begin = self.emit(Op::Try(0));
        self.s().around.push(Around::Try);
        self.block(body)?;
        self.s().around.pop();
        self.emit(Op::EndTry);
        let end = self.emit(Op::Jump(0));
        self.lead_here(begin);
        if let Some((pat, body)) = catch {
            self.open();
            match pat {
                Some(pat) => {
                    self.declare_pattern(pat);
                    self.bind(pat, Some(Decl::Let))?;
                }
                None => {
                    self.emit(Op::Pop);
                }
            }
            self.block(body)?;
            self.shut();
        }
        self.lead_here(end);
        Ok(())
    }

    /// Begins something with a `finally`. Its two variables: what it was left with, and why.
    fn enter_last(&mut self) -> (usize, u32) {
        self.open();
        let why = self.slot();
        self.slot();
        let begin = self.emit(Op::TryLast(0));
        self.s()
            .around
            .push(Around::Last(why, Vec::new(), Vec::new()));
        (begin, why)
    }

    fn leave_last(
        &mut self,
        (begin, why): (usize, u32),
        last: impl FnOnce(&mut Self) -> Done,
    ) -> Done {
        let Some(Around::Last(_, jumps, outs)) = self.s().around.pop() else {
            return Ok(());
        };
        self.emit(Op::EndTry);
        self.emit(Op::Undef);
        self.emit(Op::Int(ON));
        // From here `[value reason]`, however it was come to.
        let here = self.here();
        self.lead(begin, here);
        self.emit(Op::StLoc(why));
        self.emit(Op::StLoc(why + 1));
        let here = self.here();
        self.lead_all(jumps, here);
        last(self)?;
        let mut on = Vec::new();
        self.emit(Op::LdLoc(why));
        self.emit(Op::Int(ON));
        self.emit(Op::Same);
        on.push(self.emit(Op::JumpTrue(0)));
        for (at, out) in outs.into_iter().enumerate() {
            self.emit(Op::LdLoc(why));
            self.emit(Op::Int(3 + at as i32));
            self.emit(Op::Same);
            let other = self.emit(Op::JumpFalse(0));
            self.go_out(out)?;
            self.lead_here(other);
        }
        // Returned: through what else has a `finally`.
        self.emit(Op::LdLoc(why));
        self.emit(Op::Int(RETURNED));
        self.emit(Op::Same);
        let thrown = self.emit(Op::JumpFalse(0));
        self.emit(Op::LdLoc(why + 1));
        self.return_top();
        self.lead_here(thrown);
        self.emit(Op::LdLoc(why + 1));
        self.emit(Op::Int(THROWN));
        self.emit(Op::Resume);
        let here = self.here();
        self.lead_all(on, here);
        self.shut();
        Ok(())
    }

    /// Goes out of what stands around, through each `finally` on the way.
    fn go_out(&mut self, out: Out) -> Done {
        let mut at = self.s().around.len();
        while at > 0 {
            at -= 1;
            enum Step {
                On,
                EndTry,
                Last(u32),
                Here(bool),
            }
            let step = match (&self.s().around[at], out) {
                (Around::Try, _) => Step::EndTry,
                (Around::Last(why, ..), _) => Step::Last(*why),
                (Around::Loop(..), Out::Break(None)) => Step::Here(true),
                (Around::Loop(..), Out::Continue(None)) => Step::Here(false),
                (Around::Loop(labels, ..), Out::Break(Some(l))) if labels.contains(&l) => {
                    Step::Here(true)
                }
                (Around::Loop(labels, ..), Out::Continue(Some(l))) if labels.contains(&l) => {
                    Step::Here(false)
                }
                (Around::Block(_, _, true), Out::Break(None)) => Step::Here(true),
                (Around::Block(labels, ..), Out::Break(Some(l))) if labels.contains(&l) => {
                    Step::Here(true)
                }
                _ => Step::On,
            };
            match step {
                Step::On => {}
                Step::EndTry => {
                    self.emit(Op::EndTry);
                }
                Step::Last(why) => {
                    self.emit(Op::EndTry);
                    let Around::Last(_, _, outs) = &mut self.s().around[at] else {
                        return Ok(());
                    };
                    let known = outs.iter().position(|o| *o == out);
                    let which = known.unwrap_or_else(|| {
                        outs.push(out);
                        outs.len() - 1
                    });
                    self.emit(Op::Int(3 + which as i32));
                    self.emit(Op::StLoc(why));
                    let jump = self.emit(Op::Jump(0));
                    if let Around::Last(_, jumps, _) = &mut self.s().around[at] {
                        jumps.push(jump);
                    }
                    return Ok(());
                }
                Step::Here(is_break) => {
                    let jump = self.emit(Op::Jump(0));
                    match &mut self.s().around[at] {
                        Around::Loop(_, breaks, nexts) => match is_break {
                            true => breaks.push(jump),
                            false => nexts.push(jump),
                        },
                        Around::Block(_, breaks, _) => breaks.push(jump),
                        _ => {}
                    }
                    return Ok(());
                }
            }
        }
        self.wrong("Illegal continue statement")
    }

    fn give_back(&mut self, value: Option<&Expr>) -> Done {
        match value {
            Some(e) => self.expr(e)?,
            None if self.s().code.kind == Kind::DerivedMaker => self.this(),
            None => {
                self.emit(Op::Undef);
            }
        }
        if value.is_some() && self.s().code.is_async && self.s().code.is_generator {
            self.emit(Op::Await);
        }
        self.return_top();
        Ok(())
    }

    /// Returns the value on top, through each `finally` on the way.
    fn return_top(&mut self) {
        let mut at = self.s().around.len();
        while at > 0 {
            at -= 1;
            match self.s().around[at] {
                Around::Try => {
                    self.emit(Op::EndTry);
                }
                Around::Last(why, ..) => {
                    self.emit(Op::EndTry);
                    self.emit(Op::StLoc(why + 1));
                    self.emit(Op::Int(RETURNED));
                    self.emit(Op::StLoc(why));
                    let jump = self.emit(Op::Jump(0));
                    if let Around::Last(_, jumps, _) = &mut self.s().around[at] {
                        jumps.push(jump);
                    }
                    return;
                }
                _ => {}
            }
        }
        if self.s().code.kind == Kind::DerivedMaker {
            // Only an object may stand in for `this`.
            let slot = self.slot();
            self.emit(Op::TeeLoc(slot));
            self.emit(Op::DefinedKeep(0));
            let at = self.here() as usize - 1;
            self.this();
            self.lead_here(at);
        }
        self.emit(Op::Return);
    }

    // ----- values -----

    /// Jumps when `e` is as `when` says, and drops it.
    fn test(&mut self, e: &Expr, when: bool) -> Read<Vec<usize>> {
        match e {
            Expr::Paren(inner) => return self.test(inner, when),
            Expr::Unary(Sign::Not, inner) => return self.test(inner, !when),
            Expr::Logic(sign @ (Sign::And | Sign::Or), a, b) => {
                let short = *sign == Sign::Or;
                if short == when {
                    let mut all = self.test(a, when)?;
                    all.extend(self.test(b, when)?);
                    return Ok(all);
                }
                let past = self.test(a, short)?;
                let all = self.test(b, when)?;
                if !past.is_empty() {
                    let here = self.here();
                    self.lead_all(past, here);
                }
                return Ok(all);
            }
            _ => {}
        }
        self.expr(e)?;
        Ok(Vec::from([self.emit(match when {
            true => Op::JumpTrue(0),
            false => Op::JumpFalse(0),
        })]))
    }

    /// `e`, which gives a function without a name this one.
    fn named(&mut self, e: &Expr, name: Name) -> Done {
        match e {
            Expr::Func(f) if f.name == n::empty => self.closure(f, name),
            Expr::Class(c) if c.name == n::empty => self.class(c, name),
            Expr::Paren(inner) => self.named(inner, name),
            e => self.expr(e),
        }
    }

    /// `e` for what it does, not for its value.
    fn effect(&mut self, e: &Expr) -> Done {
        match e {
            Expr::Step(up, false, of) => {
                self.step(*up, true, of)?;
                self.emit(Op::Pop);
            }
            Expr::Paren(inner) => return self.effect(inner),
            Expr::Seq(all) => return all.iter().try_for_each(|e| self.effect(e)),
            Expr::Assign(pat, value) => {
                if let Pat::Name(name, at) = &**pat {
                    self.named(value, *name)?;
                    self.place(*at);
                    self.store(*name);
                } else {
                    self.expr(e)?;
                    self.emit(Op::Pop);
                }
            }
            e => {
                self.expr(e)?;
                self.emit(Op::Pop);
            }
        }
        Ok(())
    }

    fn this(&mut self) {
        let state = self.states.len() - 1;
        let kind = self.states[state].code.kind;
        if kind != Kind::Arrow && kind != Kind::DerivedMaker {
            self.emit(Op::LdThis);
            return;
        }
        match self.find(n::this_) {
            Found::Local(v) if !v.boxed => {
                self.emit(Op::LdLocT(v.slot));
            }
            Found::Global => {
                self.emit(Op::LdThis);
            }
            _ => self.load(n::this_),
        }
    }

    fn own(&mut self, name: Name, op: Op) {
        match self.states[self.states.len() - 1].code.kind {
            Kind::Arrow => self.load(name),
            _ => {
                self.emit(op);
            }
        }
    }

    fn private(&mut self, name: Name) -> Done {
        if let Found::Global = self.find(name) {
            let text = self.names.text(name).read();
            return self.wrong(&alloc::format!(
                "Private field '{text}' must be declared in an enclosing class"
            ));
        }
        self.load(name);
        Ok(())
    }

    fn expr(&mut self, e: &Expr) -> Done {
        match e {
            Expr::Num(v) => self.number(*v),
            Expr::Str(text) => self.string(text.clone()),
            Expr::Big(text) => {
                let Some(big) = super::number::big_from(&text.read()) else {
                    return self.wrong("Maximum BigInt size exceeded");
                };
                let at = self.constant(Value::Big(big));
                self.emit(Op::Const(at));
            }
            Expr::Bool(true) => {
                self.emit(Op::True);
            }
            Expr::Bool(false) => {
                self.emit(Op::False);
            }
            Expr::Null => {
                self.emit(Op::Null);
            }
            Expr::Name(n::undefined, _) if matches!(self.find(n::undefined), Found::Global) => {
                self.emit(Op::Undef);
            }
            Expr::Name(name, at) => {
                self.place(*at);
                self.load(*name);
            }
            Expr::This(at) => {
                self.place(*at);
                self.this();
            }
            Expr::NewTarget => self.own(n::new_target, Op::LdNewTarget),
            Expr::ImportMeta => {
                self.emit(Op::ImportMeta);
            }
            Expr::Regex(body, flags) => {
                let at = self.constant(Value::Str(body.clone()));
                self.constant(Value::Str(flags.clone()));
                self.emit(Op::Regex(at));
            }
            Expr::Template(pieces, between) => {
                let mut pieces = pieces.iter();
                if let Some(first) = pieces.next() {
                    self.string(first.clone());
                }
                for (piece, e) in pieces.zip(between) {
                    self.expr(e)?;
                    self.emit(Op::ToText);
                    self.emit(Op::Add);
                    if !piece.is_empty() {
                        self.string(piece.clone());
                        self.emit(Op::Add);
                    }
                }
            }
            Expr::Tagged(f, pieces, between, at) => {
                self.callee(f)?;
                // A mark of its own, and then the pieces, twice.
                let mark = self.constant(Value::Num(f64::from(*self.templates)));
                *self.templates += 1;
                self.constant(Value::Num(pieces.len() as f64));
                for (meant, _) in pieces {
                    let meant = meant.clone().map_or(Value::Undef, Value::Str);
                    self.constant(meant);
                }
                for (_, written) in pieces {
                    self.constant(Value::Str(written.clone()));
                }
                self.emit(Op::Template(mark));
                for e in between {
                    self.expr(e)?;
                }
                self.place(*at);
                self.emit(Op::Call(between.len() as u32 + 1));
            }
            Expr::Array(items) => self.list(items)?,
            Expr::Object(members) => self.object(members)?,
            Expr::Func(f) => self.closure(f, f.name)?,
            Expr::Class(class) => self.class(class, class.name)?,
            Expr::Unary(sign, e) => {
                self.expr(e)?;
                self.emit(match sign {
                    Sign::Add => Op::Plus,
                    Sign::Sub => Op::Neg,
                    Sign::Not => Op::Not,
                    _ => Op::BitNot,
                });
            }
            Expr::Typeof(e) => {
                if let Expr::Name(name, _) = &**e
                    && let Found::Global = self.find(*name)
                {
                    self.emit(Op::TypeofGlobal(*name));
                } else {
                    self.expr(e)?;
                    self.emit(Op::Typeof);
                }
            }
            Expr::Void(e) => {
                self.effect(e)?;
                self.emit(Op::Undef);
            }
            Expr::Delete(e) => self.delete(e)?,
            Expr::Step(up, before, of) => self.step(*up, *before, of)?,
            Expr::Binary(sign, a, b) => {
                self.expr(a)?;
                self.expr(b)?;
                self.emit(op_of(*sign));
            }
            Expr::In(a, b) => {
                self.expr(a)?;
                self.expr(b)?;
                self.emit(Op::In);
            }
            Expr::PrivateIn(name, of) => {
                self.expr(of)?;
                self.private(*name)?;
                self.emit(Op::HasPrivate);
            }
            Expr::InstanceOf(a, b, at) => {
                self.expr(a)?;
                self.expr(b)?;
                self.place(*at);
                self.emit(Op::InstanceOf);
            }
            Expr::Logic(sign, a, b) => {
                self.expr(a)?;
                let end = self.emit(short_of(*sign));
                self.expr(b)?;
                self.lead_here(end);
            }
            Expr::Assign(pat, value) => self.assign(pat, value)?,
            Expr::AssignOp(sign, to, value) => self.assign_op(*sign, to, value)?,
            Expr::Cond(test, a, b) => {
                let no = self.test(test, false)?;
                self.expr(a)?;
                let end = self.emit(Op::Jump(0));
                let here = self.here();
                self.lead_all(no, here);
                self.expr(b)?;
                self.lead_here(end);
            }
            Expr::Call(f, args, maybe, at) => {
                self.callee(f)?;
                if *maybe {
                    let jump = self.emit(Op::MaybeCall(0));
                    self.chain_end(jump);
                }
                let spread = self.args(args)?;
                self.place(*at);
                self.emit(match spread {
                    true => Op::CallList,
                    false => Op::Call(args.len() as u32),
                });
            }
            Expr::New(f, args, at) => {
                self.expr(f)?;
                let spread = self.args(args)?;
                self.place(*at);
                self.emit(match spread {
                    true => Op::NewList,
                    false => Op::New(args.len() as u32),
                });
            }
            Expr::SuperCall(args, at) => {
                self.own(n::new_target, Op::LdNewTarget);
                self.own(n::home, Op::LdHome);
                self.list(args)?;
                self.place(*at);
                self.emit(Op::SuperCall);
                // Now there is a `this`, which gets the fields of the class.
                self.emit(Op::Dup);
                match self.find(n::this_) {
                    Found::Local(v) if !v.boxed => {
                        self.emit(Op::StLoc(v.slot));
                    }
                    Found::Local(v) => {
                        self.emit(Op::InitBox(v.slot));
                    }
                    Found::Up(at, _) => {
                        self.emit(Op::InitUp(at));
                    }
                    Found::Global => return self.wrong("'super' keyword unexpected here"),
                }
                self.own(n::home, Op::LdHome);
                self.emit(Op::Fields);
            }
            Expr::Super => return self.wrong("'super' keyword unexpected here"),
            Expr::Dot(o, name, maybe, at) => {
                if let Expr::Super = **o {
                    self.this();
                    self.own(n::home, Op::LdHome);
                    self.name_text(*name);
                    self.emit(Op::GetSuper);
                    return Ok(());
                }
                self.expr(o)?;
                self.maybe(*maybe);
                self.place(*at);
                self.emit(Op::Get(*name));
            }
            Expr::At(o, k, maybe, at) => {
                if let Expr::Super = **o {
                    self.this();
                    self.own(n::home, Op::LdHome);
                    self.expr(k)?;
                    self.emit(Op::GetSuper);
                    return Ok(());
                }
                self.expr(o)?;
                self.maybe(*maybe);
                self.expr(k)?;
                self.place(*at);
                self.emit(Op::GetAt);
            }
            Expr::Private(o, name, maybe, at) => {
                self.expr(o)?;
                self.maybe(*maybe);
                self.private(*name)?;
                self.place(*at);
                self.emit(Op::GetPrivate);
            }
            Expr::Chain(e) => {
                self.s().chains.push(Vec::new());
                self.expr(e)?;
                self.end_chain(&[Op::Undef]);
            }
            Expr::Seq(all) => {
                if let Some((last, first)) = all.split_last() {
                    first.iter().try_for_each(|e| self.effect(e))?;
                    self.expr(last)?;
                }
            }
            Expr::Yield(e) => {
                match e {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                if self.s().code.is_async {
                    self.emit(Op::Await);
                }
                self.emit(Op::Yield);
            }
            Expr::YieldAll(e) if self.s().code.is_async => {
                let walk = self.slot();
                self.expr(e)?;
                self.emit(Op::WalkAsync(walk));
                self.emit(Op::Undef);
                self.emit(Op::Int(0));
                let top = self.here();
                self.emit(Op::WalkPass(walk));
                self.emit(Op::Await);
                self.emit(Op::WalkPassed(walk));
                let end = self.emit(Op::Jump(0));
                self.emit(Op::YieldPass);
                self.emit(Op::Jump(top));
                self.lead_here(end);
            }
            Expr::YieldAll(e) => {
                let walk = self.slot();
                self.expr(e)?;
                self.emit(Op::Walk(walk));
                self.emit(Op::Undef);
                self.emit(Op::Int(0));
                self.emit(Op::YieldAll(walk));
            }
            Expr::Await(e) => {
                self.expr(e)?;
                self.emit(Op::Await);
            }
            Expr::Import(e) => {
                self.expr(e)?;
                self.emit(Op::Import);
            }
            Expr::Paren(e) => self.expr(e)?,
            Expr::Cover(..) => return self.wrong("Unexpected token ')'"),
        }
        Ok(())
    }

    fn maybe(&mut self, maybe: bool) {
        if maybe {
            let jump = self.emit(Op::Maybe(0));
            self.chain_end(jump);
        }
    }

    fn chain_end(&mut self, jump: usize) {
        if let Some(chain) = self.s().chains.last_mut() {
            chain.push(jump);
        }
    }

    fn end_chain(&mut self, or: &[Op]) {
        let ends = self.s().chains.pop().unwrap_or_default();
        let past = self.emit(Op::Jump(0));
        let here = self.here();
        self.lead_all(ends, here);
        for op in or {
            self.emit(*op);
        }
        self.lead_here(past);
    }

    /// What is called and its `this`.
    fn callee(&mut self, f: &Expr) -> Done {
        match f {
            Expr::Dot(o, name, maybe, at) if !matches!(**o, Expr::Super) => {
                self.expr(o)?;
                self.maybe(*maybe);
                self.place(*at);
                self.emit(Op::Method(*name));
            }
            Expr::At(o, k, maybe, at) if !matches!(**o, Expr::Super) => {
                self.expr(o)?;
                self.maybe(*maybe);
                self.expr(k)?;
                self.place(*at);
                self.emit(Op::MethodAt);
            }
            Expr::Private(o, name, maybe, at) => {
                self.expr(o)?;
                self.maybe(*maybe);
                self.emit(Op::Dup);
                self.private(*name)?;
                self.place(*at);
                self.emit(Op::GetPrivate);
                self.emit(Op::Swap);
            }
            Expr::Dot(..) | Expr::At(..) => {
                self.expr(f)?;
                self.this();
            }
            Expr::Paren(inner)
                if matches!(**inner, Expr::Dot(..) | Expr::At(..) | Expr::Private(..)) =>
            {
                return self.callee(inner);
            }
            // `(a?.b)()`: what it is asked of is kept, and where there is none of it the
            // function that is called is nothing, on nothing.
            Expr::Paren(inner) if matches!(**inner, Expr::Chain(_)) => {
                let Expr::Chain(e) = &**inner else {
                    return Ok(());
                };
                self.s().chains.push(Vec::new());
                self.callee(e)?;
                self.end_chain(&[Op::Undef, Op::Undef]);
            }
            Expr::Name(name, at) if !self.withs.is_empty() => {
                let found = self.ask_withs(*name, Op::WithCall(*name));
                self.place(*at);
                self.load_own(*name);
                self.emit(Op::Undef);
                self.past(found);
            }
            f => {
                self.expr(f)?;
                self.emit(Op::Undef);
            }
        }
        Ok(())
    }

    /// What is given to a function; whether it is all in one list.
    fn args(&mut self, args: &[Item]) -> Read<bool> {
        if args.iter().any(|a| matches!(a, Item::Spread(_))) {
            self.list(args)?;
            return Ok(true);
        }
        for arg in args {
            if let Item::One(e) = arg {
                self.expr(e)?;
            }
        }
        Ok(false)
    }

    fn list(&mut self, items: &[Item]) -> Done {
        // As many as can be put in at once.
        let plain = items
            .iter()
            .take(64)
            .take_while(|i| !matches!(i, Item::Spread(_)))
            .count();
        let (first, more) = items.split_at(plain);
        for item in first {
            match item {
                Item::One(e) => self.expr(e)?,
                _ => {
                    self.emit(Op::Hole);
                }
            }
        }
        self.emit(Op::List(plain as u32));
        for item in more {
            match item {
                Item::One(e) => {
                    self.expr(e)?;
                    self.emit(Op::ListAdd);
                }
                Item::Gap => {
                    self.emit(Op::Hole);
                    self.emit(Op::ListAdd);
                }
                Item::Spread(e) => {
                    self.expr(e)?;
                    self.emit(Op::ListAddAll);
                }
            }
        }
        Ok(())
    }

    /// The key of a member, on top; `None` for a name that is known.
    fn key(&mut self, key: &Key) -> Read<Option<Name>> {
        match key {
            Key::Name(name) => Ok(Some(*name)),
            Key::Computed(e) => {
                self.expr(e)?;
                self.emit(Op::ToKey);
                Ok(None)
            }
            Key::Private(name) => {
                self.private(*name)?;
                Ok(None)
            }
        }
    }

    fn method(&mut self, key: &Key, f: &Func, op: Op) -> Done {
        let known = self.key(key)?;
        if let Some(name) = known {
            self.name_text(name);
        }
        let mut named = match key {
            Key::Private(name) => *name,
            _ => known.unwrap_or(n::empty),
        };
        let word = match op {
            Op::DefGet | Op::DefGetHidden | Op::AddPrivateGet => "get ",
            Op::DefSet | Op::DefSetHidden | Op::AddPrivateSet => "set ",
            _ => "",
        };
        if named != n::empty && !word.is_empty() {
            let whole = Text::from(word).join(self.names.text(named));
            named = self.names.add(&whole);
        }
        self.closure(f, named)?;
        if matches!(key, Key::Computed(_)) {
            self.emit(Op::NameBy(word));
        }
        self.emit(op);
        Ok(())
    }

    fn object(&mut self, members: &[Member]) -> Done {
        self.emit(Op::Object);
        for member in members {
            match member {
                Member::Value(Key::Name(n::proto), e) => {
                    self.expr(e)?;
                    self.emit(Op::InitProto);
                }
                Member::Value(Key::Name(name), e) => {
                    self.named(e, *name)?;
                    self.emit(Op::Init(*name));
                }
                Member::Value(key, e) => {
                    self.key(key)?;
                    self.expr(e)?;
                    if matches!(e, Expr::Func(f) if f.name == n::empty)
                        || matches!(e, Expr::Class(c) if c.name == n::empty)
                    {
                        self.emit(Op::NameBy(""));
                    }
                    self.emit(Op::InitAt);
                }
                Member::Short(name, None, at) => {
                    self.expr(&Expr::Name(*name, *at))?;
                    self.emit(Op::Init(*name));
                }
                Member::Short(_, Some(_), at) => {
                    return Err(Wrong {
                        what: "Invalid shorthand property initializer".to_string(),
                        at: *at,
                    });
                }
                Member::Method(key, f) => self.method(key, f, Op::Def)?,
                Member::Get(key, f) => self.method(key, f, Op::DefGet)?,
                Member::Set(key, f) => self.method(key, f, Op::DefSet)?,
                Member::Spread(e) => {
                    self.expr(e)?;
                    self.emit(Op::CopyAll);
                }
            }
        }
        Ok(())
    }

    fn delete(&mut self, e: &Expr) -> Done {
        let strict = self.s().code.strict;
        match e {
            Expr::Paren(e) => return self.delete(e),
            Expr::Dot(o, name, maybe, at) => {
                self.expr(o)?;
                self.maybe(*maybe);
                self.place(*at);
                self.emit(match strict {
                    true => Op::DeleteStrict(*name),
                    false => Op::Delete(*name),
                });
            }
            Expr::At(o, k, maybe, at) => {
                self.expr(o)?;
                self.maybe(*maybe);
                self.expr(k)?;
                self.place(*at);
                self.emit(match strict {
                    true => Op::DeleteAtStrict,
                    false => Op::DeleteAt,
                });
            }
            Expr::Chain(e) => {
                self.s().chains.push(Vec::new());
                self.delete(e)?;
                self.end_chain(&[Op::True]);
            }
            Expr::Name(name, _) if matches!(self.find(*name), Found::Global) => {
                self.emit(Op::LdGlobal(n::global_this));
                self.emit(Op::Delete(*name));
            }
            Expr::Name(..) => {
                self.emit(Op::False);
            }
            e => {
                self.effect(e)?;
                self.emit(Op::True);
            }
        }
        Ok(())
    }

    /// Something that is read and then given another value.
    fn change(&mut self, to: &Expr, new: impl FnOnce(&mut Self) -> Read<Vec<usize>>) -> Done {
        match to {
            Expr::Paren(inner) => return self.change(inner, new),
            Expr::Name(name, at) => {
                self.place(*at);
                self.load(*name);
                let past = new(self)?;
                self.emit(Op::Dup);
                self.place(*at);
                self.store(*name);
                if !past.is_empty() {
                    let here = self.here();
                    self.lead_all(past, here);
                }
            }
            Expr::Dot(o, name, _, at) if !matches!(**o, Expr::Super) => {
                self.expr(o)?;
                self.emit(Op::Dup);
                self.place(*at);
                self.emit(Op::Get(*name));
                let past = new(self)?;
                self.place(*at);
                self.set(*name);
                self.unstack(past, 1);
            }
            Expr::At(o, k, _, at) if !matches!(**o, Expr::Super) => {
                self.expr(o)?;
                self.expr(k)?;
                self.emit(Op::Dup2);
                self.place(*at);
                self.emit(Op::GetAt);
                let past = new(self)?;
                self.place(*at);
                self.set_at();
                self.unstack(past, 2);
            }
            Expr::Private(o, name, _, at) => {
                self.expr(o)?;
                self.private(*name)?;
                self.emit(Op::Dup2);
                self.place(*at);
                self.emit(Op::GetPrivate);
                let past = new(self)?;
                self.place(*at);
                self.emit(Op::SetPrivate);
                self.unstack(past, 2);
            }
            Expr::Dot(..) | Expr::At(..) => {
                self.super_key(to)?;
                let slot = self.slot();
                self.emit(Op::StLoc(slot));
                for _ in 0..2 {
                    self.this();
                    self.own(n::home, Op::LdHome);
                    self.emit(Op::LdLoc(slot));
                }
                self.emit(Op::GetSuper);
                let past = new(self)?;
                self.emit(Op::SetSuper);
                self.unstack(past, 3);
            }
            _ => return self.wrong("Invalid left-hand side in assignment"),
        }
        Ok(())
    }

    fn super_key(&mut self, e: &Expr) -> Done {
        match e {
            Expr::Dot(_, name, ..) => self.name_text(*name),
            Expr::At(_, k, ..) => self.expr(k)?,
            _ => {}
        }
        Ok(())
    }

    /// Where jumps come with `under` values below the one that is wanted.
    fn unstack(&mut self, past: Vec<usize>, under: u32) {
        if past.is_empty() {
            return;
        }
        let end = self.emit(Op::Jump(0));
        let here = self.here();
        self.lead_all(past, here);
        for _ in 0..under {
            self.emit(Op::Swap);
            self.emit(Op::Pop);
        }
        self.lead_here(end);
    }

    fn step(&mut self, up: bool, before: bool, of: &Expr) -> Done {
        let op = if up { Op::Inc } else { Op::Dec };
        if before {
            return self.change(of, |c| {
                c.emit(op);
                Ok(Vec::new())
            });
        }
        let old = self.slot();
        self.change(of, |c| {
            c.emit(Op::ToNumeric);
            c.emit(Op::TeeLoc(old));
            c.emit(op);
            Ok(Vec::new())
        })?;
        self.emit(Op::Pop);
        self.emit(Op::LdLoc(old));
        Ok(())
    }

    fn assign_op(&mut self, sign: Sign, to: &Expr, value: &Expr) -> Done {
        let name = match to {
            Expr::Name(name, _) => *name,
            _ => n::empty,
        };
        self.change(to, |c| {
            if matches!(sign, Sign::And | Sign::Or | Sign::Else) {
                let end = c.emit(short_of(sign));
                c.named(value, name)?;
                return Ok(Vec::from([end]));
            }
            c.expr(value)?;
            c.emit(op_of(sign));
            Ok(Vec::new())
        })
    }

    fn assign(&mut self, pat: &Pat, value: &Expr) -> Done {
        match pat {
            Pat::Name(name, at) => {
                self.named(value, *name)?;
                self.emit(Op::Dup);
                self.place(*at);
                self.store(*name);
            }
            Pat::To(Expr::Dot(o, name, _, at)) if !matches!(**o, Expr::Super) => {
                self.expr(o)?;
                self.expr(value)?;
                self.place(*at);
                self.set(*name);
            }
            Pat::To(Expr::At(o, k, _, at)) if !matches!(**o, Expr::Super) => {
                self.expr(o)?;
                self.expr(k)?;
                self.expr(value)?;
                self.place(*at);
                self.set_at();
            }
            Pat::To(Expr::Private(o, name, _, at)) => {
                self.expr(o)?;
                self.private(*name)?;
                self.expr(value)?;
                self.place(*at);
                self.emit(Op::SetPrivate);
            }
            Pat::To(e) => {
                self.this();
                self.own(n::home, Op::LdHome);
                self.super_key(e)?;
                self.expr(value)?;
                self.emit(Op::SetSuper);
            }
            pat => {
                self.expr(value)?;
                self.emit(Op::Dup);
                self.bind(pat, None)?;
            }
        }
        Ok(())
    }

    fn class(&mut self, class: &Class, name: Name) -> Done {
        self.open();
        let named = class.name != n::empty && class.name != n::star_default;
        if named {
            self.declare(class.name, true);
        }
        let mut privates: Vec<Name> = Vec::new();
        for member in &class.members {
            if let Part::Method(Key::Private(name), _)
            | Part::Get(Key::Private(name), _)
            | Part::Set(Key::Private(name), _)
            | Part::Field(Key::Private(name), _) = &member.what
                && !privates.contains(name)
            {
                privates.push(*name);
            }
        }
        for name in privates {
            self.declare(name, false);
            self.emit(Op::PrivateKey(name));
            self.init_here(name);
        }
        match &class.parent {
            Some(parent) => self.expr(parent)?,
            None => {
                self.emit(Op::Hole);
            }
        }
        let made;
        let maker = match &class.maker {
            Some(maker) => maker,
            None => {
                made = default_maker(class);
                &made
            }
        };
        let mut code = self.function(maker, name)?;
        code.src = class.src;
        let funcs = &mut self.s().code.funcs;
        funcs.push(Rc::new(code));
        let at = funcs.len() as u32 - 1;
        self.place(class.src.0);
        self.emit(Op::Class(at));
        // Kept for after the methods: static fields, whose keys come in turn.
        let mut later: Vec<Later> = Vec::new();
        for member in &class.members {
            let on_class = member.is_static;
            match &member.what {
                Part::Method(key @ Key::Private(_), f) if !on_class => {
                    self.method(key, f, Op::AddPrivate)?
                }
                Part::Get(key @ Key::Private(_), f) if !on_class => {
                    self.method(key, f, Op::AddPrivateGet)?
                }
                Part::Set(key @ Key::Private(_), f) if !on_class => {
                    self.method(key, f, Op::AddPrivateSet)?
                }
                Part::Method(key, f) => self.on(on_class, |c| c.method(key, f, Op::DefHidden))?,
                Part::Get(key, f) => self.on(on_class, |c| c.method(key, f, Op::DefGetHidden))?,
                Part::Set(key, f) => self.on(on_class, |c| c.method(key, f, Op::DefSetHidden))?,
                Part::Field(key, value) if on_class => {
                    let known = self.key(key)?;
                    let slot = match known {
                        Some(_) => None,
                        None => {
                            let slot = self.slot();
                            self.emit(Op::StLoc(slot));
                            Some(slot)
                        }
                    };
                    later.push((slot, known, value.as_deref(), true));
                }
                Part::Field(key, value) => {
                    if let Some(name) = self.key(key)? {
                        self.name_text(name);
                    }
                    self.field_value(value.as_deref())?;
                    self.emit(Op::AddField);
                }
                Part::Block(f) => later.push((None, None, Some(f), false)),
            }
        }
        self.emit(Op::Pop);
        if named {
            self.emit(Op::Dup);
            self.init_here(class.name);
        }
        for (slot, name, value, is_field) in later {
            if !is_field {
                self.field_value(value)?;
                self.emit(Op::StaticBlock);
                continue;
            }
            match (slot, name) {
                (Some(slot), _) => {
                    self.emit(Op::LdLoc(slot));
                }
                (_, Some(name)) => self.name_text(name),
                _ => {}
            }
            self.field_value(value)?;
            self.emit(Op::StaticField);
        }
        self.shut();
        Ok(())
    }

    /// As [`Self::init`] for what was declared in the innermost scope.
    fn init_here(&mut self, name: Name) {
        self.init(name, Decl::Let);
    }

    fn field_value(&mut self, value: Option<&Func>) -> Done {
        match value {
            Some(f) => {
                // What the field is called is what a function in it is called.
                if let [Stmt::Return(Some(Expr::Func(inner)))] = f.body.as_slice()
                    && inner.name == n::empty
                {
                    return self.named_field(f, inner);
                }
                self.closure(f, f.name)
            }
            None => {
                self.emit(Op::Undef);
                Ok(())
            }
        }
    }

    fn named_field(&mut self, f: &Func, inner: &Func) -> Done {
        let state = self.state(f, f.name);
        self.states.push(state);
        self.open();
        self.own_words(f);
        self.closure(inner, f.name)?;
        self.emit(Op::Return);
        self.shut();
        if let Some(state) = self.states.pop() {
            let mut code = state.code;
            code.hints = code.ops.iter().map(|_| Cell::new(0)).collect();
            let funcs = &mut self.s().code.funcs;
            funcs.push(Rc::new(code));
            let at = funcs.len() as u32 - 1;
            self.emit(Op::Closure(at));
        }
        Ok(())
    }

    /// With the class itself on top instead of what its objects are made after.
    fn on(&mut self, class: bool, f: impl FnOnce(&mut Self) -> Done) -> Done {
        if class {
            self.emit(Op::Swap);
        }
        f(self)?;
        if class {
            self.emit(Op::Swap);
        }
        Ok(())
    }
}

/// What a class does that does not say how it is made.
fn default_maker(class: &Class) -> Rc<Func> {
    let derived = class.parent.is_some();
    let all = n::value;
    let mut body = Vec::new();
    let mut rest = None;
    if derived {
        rest = Some(Pat::Name(all, 0));
        let args = Vec::from([Item::Spread(Expr::Name(all, 0))]);
        body.push(Stmt::Expr(Expr::SuperCall(args, class.src.0)));
    }
    Rc::new(Func {
        name: class.name,
        params: Vec::new(),
        rest,
        body,
        kind: match derived {
            true => Kind::DerivedMaker,
            false => Kind::Maker,
        },
        is_async: false,
        is_generator: false,
        strict: true,
        own_name: false,
        src: class.src,
        inner: Vec::new(),
        arguments: false,
    })
}

fn name_of(pat: &Pat) -> Name {
    match pat {
        Pat::Name(name, _) => *name,
        _ => n::empty,
    }
}

fn short_of(sign: Sign) -> Op {
    match sign {
        Sign::And => Op::FalseKeep(0),
        Sign::Or => Op::TrueKeep(0),
        _ => Op::ThereKeep(0),
    }
}

fn op_of(sign: Sign) -> Op {
    match sign {
        Sign::Add => Op::Add,
        Sign::Sub => Op::Sub,
        Sign::Mul => Op::Mul,
        Sign::Div => Op::Div,
        Sign::Mod => Op::Mod,
        Sign::Pow => Op::Pow,
        Sign::BitAnd => Op::BitAnd,
        Sign::BitOr => Op::BitOr,
        Sign::Xor => Op::Xor,
        Sign::Shl => Op::Shl,
        Sign::Shr => Op::Shr,
        Sign::ShrU => Op::ShrU,
        Sign::Eq => Op::Eq,
        Sign::NotEq => Op::NotEq,
        Sign::Same => Op::Same,
        Sign::NotSame => Op::NotSame,
        Sign::Less => Op::Less,
        Sign::LessEq => Op::LessEq,
        Sign::More => Op::More,
        Sign::MoreEq => Op::MoreEq,
        _ => Op::Nothing,
    }
}
