// SPDX-License-Identifier: Apache-2.0
//! Modules: `import` and `export`. The one that runs the machine fetches them; here they
//! are tied together and run, each after those it takes from.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::ToString;
use alloc::vec::Vec;

use super::code::{Code, Links, Script};
use super::names::{Name, n};
use super::text::Text;
use super::value::{
    Args, Fault, Id, Key, Kind, LIST, Marker, NONE, Native, Res, State, Value, WRITE,
};
use super::vm::{Err, Vm, sym};

#[derive(Debug)]
pub struct Module {
    pub url: Text,
    code: Rc<Code>,
    links: Links,
    /// Which modules those it asks for are, once that is known.
    asks: Vec<usize>,
    cells: Rc<[u32]>,
    /// The promise of its having run, and the object of all it gives out.
    promise: Id,
    space: Id,
    ready: bool,
    /// Those it waits for.
    left: usize,
}

impl Module {
    pub fn see(&self, m: &mut Marker) {
        self.cells.iter().for_each(|&c| m.cell(c));
        m.id(self.promise);
        m.id(self.space);
    }
}

/// `import()` that waits for the page to fetch what it names.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub name: Text,
    pub from: Text,
    pub promise: u32,
}

impl Vm {
    pub fn find_module(&self, url: &Text) -> Option<usize> {
        self.modules.iter().position(|m| m.url == *url)
    }

    /// Takes in a module; what it asks for, as it names it.
    pub fn add_module(&mut self, url: &Text, src: &str) -> Res<Vec<Text>> {
        let script = Rc::new(Script {
            text: src.to_string(),
            url: url.clone(),
        });
        let made = super::parse::parse(src, &mut self.names, true).and_then(|f| {
            super::compile::compile_module(
                &f,
                &mut self.names,
                script.clone(),
                &mut self.template_count,
            )
        });
        let (code, links) = match made {
            Ok(made) => made,
            Err(wrong) => return self.syntax(&script, &wrong),
        };
        let asks = links.asks.clone();
        self.modules.push(Module {
            url: url.clone(),
            code,
            links,
            asks: Vec::new(),
            cells: Rc::from([]),
            promise: NONE,
            space: NONE,
            ready: false,
            left: 0,
        });
        Ok(asks)
    }

    /// Runs a module and all it asks for, which must have been taken in; `resolve` tells
    /// the address of what is named in a module. Gives a promise.
    pub fn run_module(&mut self, at: usize, resolve: &dyn Fn(&Text, &Text) -> Text) -> Res<Id> {
        let mut all = Vec::new();
        self.tie(at, resolve, &mut all)?;
        for &m in &all {
            self.bind(m)?;
        }
        self.start(at)
    }

    /// Finds the modules this one asks for, and makes room for what is its own.
    fn tie(
        &mut self,
        at: usize,
        resolve: &dyn Fn(&Text, &Text) -> Text,
        all: &mut Vec<usize>,
    ) -> Res<()> {
        let mut left = Vec::from([at]);
        while let Some(at) = left.pop() {
            if self.modules[at].ready || all.contains(&at) {
                continue;
            }
            all.push(at);
            let (names, url) = (
                self.modules[at].links.asks.clone(),
                self.modules[at].url.clone(),
            );
            let mut asks = Vec::new();
            for name in names {
                let to = resolve(&url, &name);
                let Some(found) = self.find_module(&to) else {
                    let to = to.read();
                    return self.type_error(&format!("Failed to resolve module specifier '{to}'"));
                };
                asks.push(found);
                left.push(found);
            }
            self.modules[at].asks = asks;
            let imports = self.modules[at].links.imports.len();
            let vars = self.modules[at].links.vars.len();
            let cells: Vec<u32> = (0..imports + vars)
                .map(|_| self.heap.cell(Value::Hole))
                .collect();
            self.modules[at].cells = cells.into();
        }
        Ok(())
    }

    /// Puts the boxes of what it takes from others in their places.
    fn bind(&mut self, at: usize) -> Res<()> {
        let imports = self.modules[at].links.imports.clone();
        let mut cells = self.modules[at].cells.to_vec();
        for (place, (_, from, name)) in imports.into_iter().enumerate() {
            let from = self.modules[at].asks[from as usize];
            cells[place] = match name {
                None => {
                    let space = self.space(from)?;
                    self.heap.cell(Value::Obj(space))
                }
                Some(name) => match self.given(from, name, &mut Vec::new())? {
                    Some(cell) => cell,
                    None => {
                        let (url, name) =
                            (self.modules[from].url.read(), self.names.text(name).read());
                        return self.fail(
                            Err::Syntax,
                            &format!("The requested module '{url}' does not provide an export named '{name}'"),
                        );
                    }
                },
            };
        }
        self.modules[at].cells = cells.into();
        self.modules[at].ready = true;
        Ok(())
    }

    /// The box of what a module gives out by `name`.
    fn given(&mut self, at: usize, name: Name, seen: &mut Vec<usize>) -> Res<Option<u32>> {
        if seen.contains(&at) {
            return Ok(None);
        }
        seen.push(at);
        let links = &self.modules[at].links;
        if let Some((_, ours)) = links.exports.iter().find(|e| e.0 == name) {
            let ours = *ours;
            if let Some(place) = links.imports.iter().position(|i| i.0 == ours) {
                // Something it took from another itself.
                let (_, from, theirs) = links.imports[place];
                let from = self.modules[at].asks[from as usize];
                return match theirs {
                    Some(theirs) => self.given(from, theirs, seen),
                    None => {
                        let space = self.space(from)?;
                        Ok(Some(self.heap.cell(Value::Obj(space))))
                    }
                };
            }
            let place = links.vars.iter().position(|v| *v == ours);
            return Ok(place.map(|p| self.modules[at].cells[links.imports.len() + p]));
        }
        if let Some((_, from, theirs)) = links.passed.iter().find(|p| p.0 == name).copied() {
            let from = self.modules[at].asks[from as usize];
            return match theirs {
                Some(theirs) => self.given(from, theirs, seen),
                None => {
                    let space = self.space(from)?;
                    Ok(Some(self.heap.cell(Value::Obj(space))))
                }
            };
        }
        if name == n::kw_default {
            return Ok(None);
        }
        for from in links.passed_all.clone() {
            let from = self.modules[at].asks[from as usize];
            if let Some(cell) = self.given(from, name, seen)? {
                return Ok(Some(cell));
            }
        }
        Ok(None)
    }

    fn names_given(&self, at: usize, out: &mut Vec<Name>, seen: &mut Vec<usize>) {
        if seen.contains(&at) {
            return;
        }
        seen.push(at);
        let m = &self.modules[at];
        let own = m.links.exports.iter().map(|e| e.0);
        out.extend(own.chain(m.links.passed.iter().map(|p| p.0)));
        for &from in &m.links.passed_all {
            let mut more = Vec::new();
            self.names_given(m.asks[from as usize], &mut more, seen);
            out.extend(more.into_iter().filter(|name| *name != n::kw_default));
        }
    }

    /// The object of all a module gives out, which shows what each is at any time.
    pub fn space(&mut self, at: usize) -> Res<Id> {
        if self.modules[at].space != NONE {
            return Ok(self.modules[at].space);
        }
        let id = self.make(NONE, Kind::Plain);
        self.modules[at].space = id;
        let mut names = Vec::new();
        self.names_given(at, &mut names, &mut Vec::new());
        names.sort_by(|a, b| self.names.text(*a).cmp(self.names.text(*b)));
        names.dedup();
        for name in names {
            if let Some(cell) = self.given(at, name, &mut Vec::new())? {
                let kept = Vec::from([Value::Cell(cell)]);
                let get = self.own_with(Text::empty(), 0, read_cell, false, kept);
                let pair = Value::Pair(Rc::new((Value::Obj(get), Value::Undef)));
                self.define(id, Key::Name(name), pair, LIST | WRITE);
            }
        }
        let tag = self.text("Module");
        self.define(id, Key::Sym(sym::TO_STRING_TAG), tag, 0);
        self.heap.obj_mut(id).open = false;
        Ok(id)
    }

    /// Runs a module after those it asks for; gives the promise of its having run.
    fn start(&mut self, at: usize) -> Res<Id> {
        if self.modules[at].promise != NONE {
            return Ok(self.modules[at].promise);
        }
        let promise = super::promise::new(self);
        self.modules[at].promise = promise;
        for from in self.modules[at].asks.clone() {
            // One that asks for this one in turn does not hold it up. One that another
            // has begun, and that still waits for something, does.
            let begun = from == at || self.starting.contains(&from);
            self.starting.push(at);
            let first = self.start(from);
            self.starting.pop();
            let first = first?;
            match self.is_settled(first) {
                Some((State::Broken, why)) => {
                    if let Kind::Promise(p) = &mut self.heap.obj_mut(first).kind {
                        p.heard = true;
                    }
                    super::promise::reject(self, promise, why);
                    return Ok(promise);
                }
                Some((State::Waiting, _)) if !begun => {
                    self.modules[at].left += 1;
                    let kept = Vec::from([Value::Num(at as f64)]);
                    let yes = self.own_with(Text::empty(), 0, one_ran, false, kept.clone());
                    let no = self.own_with(Text::empty(), 1, one_broke, false, kept);
                    let reaction = super::value::Reaction::Then {
                        kept: Value::Obj(yes),
                        broken: Value::Obj(no),
                        to: NONE,
                        settle: None,
                    };
                    super::promise::hear(self, first, reaction);
                }
                _ => {}
            }
        }
        if self.modules[at].left == 0 {
            self.run_body(at)?;
        }
        Ok(promise)
    }

    fn run_body(&mut self, at: usize) -> Res<()> {
        let (code, ups) = (
            self.modules[at].code.clone(),
            self.modules[at].cells.clone(),
        );
        let promise = self.modules[at].promise;
        let f = self.whole(code, ups);
        let got = match self.call(&f, &Value::Undef, &[]) {
            Err(Fault::Throw(why)) => {
                super::promise::reject(self, promise, why);
                return Ok(());
            }
            got => got?,
        };
        // It gave a promise of its own, which most often is kept already.
        if let Value::Obj(id) = got {
            match self.is_settled(id) {
                Some((State::Kept, _)) => super::promise::resolve(self, promise, Value::Undef)?,
                Some((State::Broken, why)) => {
                    if let Kind::Promise(p) = &mut self.heap.obj_mut(id).kind {
                        p.heard = true;
                    }
                    super::promise::reject(self, promise, why);
                }
                _ => super::promise::resolve(self, promise, got)?,
            }
        }
        Ok(())
    }

    /// A whole script or module as a function.
    pub fn whole(&mut self, code: Rc<Code>, ups: Rc<[u32]>) -> Value {
        let made = Kind::Closure(alloc::boxed::Box::new(super::value::Closure {
            code,
            ups,
            home: NONE,
            fields: Vec::new(),
        }));
        Value::Obj(self.make(self.p.function, made))
    }

    /// What was asked for with `import()` is here, or cannot be had.
    pub fn import_done(&mut self, promise: u32, got: Result<usize, Value>) -> Res<()> {
        let Value::Obj(id) = self.held[promise as usize].clone() else {
            return Ok(());
        };
        match got {
            Ok(at) => {
                let ran = self.modules[at].promise;
                let space = self.space(at)?;
                let kept = Vec::from([Value::Obj(space)]);
                let yes =
                    self.own_with(Text::empty(), 0, |vm, a| Ok(vm.kept_of(a, 0)), false, kept);
                let reaction = super::value::Reaction::Then {
                    kept: Value::Obj(yes),
                    broken: Value::Undef,
                    to: id,
                    settle: None,
                };
                super::promise::hear(self, ran, reaction);
            }
            Err(why) => super::promise::reject(self, id, why),
        }
        self.let_go(promise);
        Ok(())
    }
}

fn read_cell(vm: &mut Vm, a: Args) -> Res {
    let Value::Cell(cell) = vm.kept_of(a, 0) else {
        return Ok(Value::Undef);
    };
    match vm.heap.cells[cell as usize].clone() {
        Value::Hole => vm.fail(
            Err::Reference,
            "Cannot access an export before initialization",
        ),
        v => Ok(v),
    }
}

fn one_ran(vm: &mut Vm, a: Args) -> Res {
    if let Value::Num(at) = vm.kept_of(a, 0) {
        let at = at as usize;
        vm.modules[at].left -= 1;
        if vm.modules[at].left == 0 {
            vm.run_body(at)?;
        }
    }
    Ok(Value::Undef)
}

fn one_broke(vm: &mut Vm, a: Args) -> Res {
    if let Value::Num(at) = vm.kept_of(a, 0) {
        let (promise, why) = (vm.modules[at as usize].promise, vm.arg(a, 0));
        super::promise::reject(vm, promise, why);
    }
    Ok(Value::Undef)
}

/// `import(name)`: a promise, which the page sees to.
pub fn import(vm: &mut Vm, name: &Value, from: &Text) -> Res {
    let promise = super::promise::new(vm);
    match vm.to_text(name) {
        Ok(name) => {
            let held = vm.hold(Value::Obj(promise));
            vm.wanted.push(Wanted {
                name,
                from: from.clone(),
                promise: held,
            });
        }
        Err(Fault::Throw(why)) => super::promise::reject(vm, promise, why),
        Err(f) => return Err(f),
    }
    Ok(Value::Obj(promise))
}

/// `import.meta`
pub fn meta(vm: &mut Vm, url: &Text) -> Res {
    if let Some(known) = vm.metas.iter().find(|m| m.0 == *url) {
        return Ok(vm.held[known.1 as usize].clone());
    }
    let id = vm.heap.make(NONE, Kind::Plain);
    let held = vm.hold(Value::Obj(id));
    vm.metas.push((url.clone(), held));
    // Those written in the page itself are told apart by a number after this.
    let url = url.read();
    let url = vm.text(url.split("#\u{1}").next().unwrap_or(""));
    vm.put(id, n::url, url.clone());
    // As `new URL` would read it from here.
    let run: Native = |vm, a| {
        let (to, from) = (vm.arg(a, 0), vm.kept_of(a, 0));
        let to = Value::Str(vm.to_text(&to)?);
        let key = vm.key("URL");
        let of = vm.get(&Value::Obj(vm.global), key)?;
        let made = vm.construct(&of, &[to, from], &of)?;
        let key = vm.key("href");
        vm.get(&made, key)
    };
    let f = vm.own_with(Text::from("resolve"), 1, run, false, Vec::from([url]));
    vm.put_text(id, "resolve", Value::Obj(f));
    Ok(Value::Obj(id))
}
