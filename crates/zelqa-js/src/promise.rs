// SPDX-License-Identifier: Apache-2.0
//! Promises, what waits for them, and the jobs that come of it.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;

use super::names::n;
use super::run::Wake;
use super::text::Text;
use super::value::{
    Args, Fault, HIDDEN, Id, Key, Kind, NONE, Native, Promise, Reaction, Res, State, Value,
};
use super::vm::{Err, Job, Vm};

pub fn new(vm: &mut Vm) -> Id {
    let made = Kind::Promise(Box::new(Promise {
        state: State::Waiting,
        value: Value::Undef,
        then: Vec::new(),
        heard: false,
    }));
    vm.make(vm.p.promise, made)
}

fn part(vm: &mut Vm, id: Id) -> Option<&mut Promise> {
    match &mut vm.heap.obj_mut(id).kind {
        Kind::Promise(p) => Some(p),
        _ => None,
    }
}

fn settle(vm: &mut Vm, id: Id, state: State, value: Value) {
    let Some(p) = part(vm, id) else {
        return;
    };
    if p.state != State::Waiting {
        return;
    }
    p.state = state;
    p.value = value.clone();
    let then = core::mem::take(&mut p.then);
    if state == State::Broken && !p.heard {
        vm.unheard.push(id);
    }
    for reaction in then {
        let job = Job::React(reaction, state == State::Kept, value.clone());
        vm.jobs.push_back(job);
    }
}

pub fn reject(vm: &mut Vm, id: Id, why: Value) {
    settle(vm, id, State::Broken, why);
}

/// Keeps a promise with `v`, or with what `v` comes to when it is a promise itself.
pub fn resolve(vm: &mut Vm, id: Id, v: Value) -> Res<()> {
    let Value::Obj(other) = v else {
        settle(vm, id, State::Kept, v);
        return Ok(());
    };
    if other == id {
        let why = vm.error(Err::Type, "Chaining cycle detected for promise #<Promise>");
        reject(vm, id, Value::Obj(why));
        return Ok(());
    }
    match vm.get_name(&v, n::then) {
        Ok(then) if vm.is_callable(&then) => vm.jobs.push_back(Job::Follow(id, v, then)),
        Ok(_) => settle(vm, id, State::Kept, v),
        Err(Fault::Throw(why)) => reject(vm, id, why),
        Err(f) => return Err(f),
    }
    Ok(())
}

pub fn hear(vm: &mut Vm, id: Id, reaction: Reaction) {
    let Some(p) = part(vm, id) else {
        return;
    };
    p.heard = true;
    match p.state {
        State::Waiting => p.then.push(reaction),
        state => {
            let v = p.value.clone();
            vm.jobs
                .push_back(Job::React(reaction, state == State::Kept, v));
        }
    }
}

/// `v` as a promise.
pub fn of(vm: &mut Vm, v: &Value) -> Res<Id> {
    if let Value::Obj(id) = v
        && matches!(vm.heap.obj(*id).kind, Kind::Promise(_))
        && vm.heap.obj(*id).proto == vm.p.promise
    {
        return Ok(*id);
    }
    let id = new(vm);
    vm.stack.push(Value::Obj(id));
    let done = resolve(vm, id, v.clone());
    vm.stack.pop();
    done.map(|()| id)
}

/// The call that `gen_id` stands for goes on when `v` has come to something.
pub fn wait(vm: &mut Vm, gen_id: Id, v: &Value) -> Res<()> {
    let id = of(vm, v)?;
    hear(vm, id, Reaction::Wake(gen_id));
    Ok(())
}

/// A generator or `async` call is over: what its caller gets.
pub fn ended(vm: &mut Vm, id: Id, how: Result<Value, Value>) -> Res {
    let Kind::Generator(g) = &mut vm.heap.obj_mut(id).kind else {
        return Ok(Value::Undef);
    };
    g.running = false;
    let (is_async, yields, started, promise) = (g.is_async, g.yields, g.started, g.promise);
    if !is_async {
        return Ok(match how {
            Ok(v) => vm.step(v, true),
            Err(_) => Value::Undef,
        });
    }
    if yields {
        answer(vm, id, how, true)?;
        drain(vm, id)?;
        return Ok(Value::Undef);
    }
    match how {
        Ok(v) => resolve(vm, promise, v)?,
        Err(why) => reject(vm, promise, why),
    }
    Ok(match started {
        true => Value::Undef,
        false => Value::Obj(promise),
    })
}

/// Answers the first that asked an `async` generator.
fn answer(vm: &mut Vm, id: Id, how: Result<Value, Value>, done: bool) -> Res<()> {
    let Kind::Generator(g) = &mut vm.heap.obj_mut(id).kind else {
        return Ok(());
    };
    let Some((_, promise)) = g.asked.pop_front() else {
        return Ok(());
    };
    vm.stack.push(Value::Obj(promise));
    let got = match how {
        Ok(v) => {
            let step = vm.step(v, done);
            resolve(vm, promise, step)
        }
        Err(why) => {
            reject(vm, promise, why);
            Ok(())
        }
    };
    vm.stack.pop();
    got
}

/// One that is over answers all that still ask.
fn drain(vm: &mut Vm, id: Id) -> Res<()> {
    loop {
        let Kind::Generator(g) = &vm.heap.obj(id).kind else {
            return Ok(());
        };
        let Some((wake, _)) = g.asked.front() else {
            return Ok(());
        };
        let how = match wake.clone() {
            Wake::Next(_) => Ok(Value::Undef),
            Wake::Return(v) => Ok(v),
            Wake::Throw(v) => Err(v),
        };
        answer(vm, id, how, true)?;
    }
}

/// An `async` generator has a value; what it is told when another waits already.
pub fn yielded(vm: &mut Vm, id: Id, v: Value) -> Res<Option<Wake>> {
    answer(vm, id, Ok(v), false)?;
    let Kind::Generator(g) = &vm.heap.obj(id).kind else {
        return Ok(None);
    };
    Ok(g.asked.front().map(|a| a.0.clone()))
}

/// An iterator that does not wait, as one that does: each value is waited for.
pub fn waiting_walk(vm: &mut Vm, of: Value, next: Value) -> (Value, Value) {
    let walk = vm.object();
    vm.stack.push(Value::Obj(walk));
    let made: [(&str, Native, Vec<Value>); 2] = [
        (
            "next",
            |vm, a| step_then(vm, a, false),
            Vec::from([of.clone(), next]),
        ),
        ("return", |vm, a| step_then(vm, a, true), Vec::from([of])),
    ];
    let mut run = Value::Undef;
    for (name, f, kept) in made {
        let id = vm.own_with(Text::from(name), 1, f, false, kept);
        let key = vm.key(name);
        vm.define(walk, key, Value::Obj(id), HIDDEN);
        if name == "next" {
            run = Value::Obj(id);
        }
    }
    vm.stack.pop();
    (Value::Obj(walk), run)
}

fn step_then(vm: &mut Vm, a: Args, over: bool) -> Res {
    let of = vm.kept_of(a, 0);
    let f = match over {
        true => vm.get_method(&of, Key::Name(n::kw_return))?,
        false => Some(vm.kept_of(a, 1)),
    };
    let promise = new(vm);
    vm.keep(&Value::Obj(promise));
    let got = match f {
        Some(f) => vm.call(&f, &of, &[]).and_then(|step| {
            let done = vm.get_name(&step, n::done)?;
            Ok((vm.get_name(&step, n::value)?, vm.truthy(&done)))
        }),
        None => Ok((Value::Undef, true)),
    };
    match got {
        Ok((v, done)) => {
            let first = self::of(vm, &v)?;
            let kept = |vm: &mut Vm, run: Native, kept| {
                let id = vm.own_with(Text::empty(), 1, run, false, kept);
                vm.keep(&Value::Obj(id));
                Value::Obj(id)
            };
            let good = kept(
                vm,
                |vm, a| {
                    let v = vm.arg(a, 0);
                    let done = vm.kept_of(a, 0);
                    let done = vm.truthy(&done);
                    Ok(vm.step(v, done))
                },
                Vec::from([Value::Bool(done)]),
            );
            hear(
                vm,
                first,
                Reaction::Then {
                    kept: good,
                    broken: Value::Undef,
                    to: promise,
                    settle: None,
                },
            );
        }
        Err(Fault::Throw(why)) => reject(vm, promise, why),
        Err(f) => return Err(f),
    }
    Ok(Value::Obj(promise))
}

/// Asks an `async` generator for more.
pub fn ask(vm: &mut Vm, id: Id, wake: Wake) -> Res {
    let promise = new(vm);
    let Kind::Generator(g) = &mut vm.heap.obj_mut(id).kind else {
        return vm.type_error("next method called on incompatible receiver");
    };
    g.asked.push_back((wake.clone(), promise));
    if g.running {
        return Ok(Value::Obj(promise));
    }
    let over = g.aside.is_none() || (!g.started && !matches!(wake, Wake::Next(_)));
    if over {
        g.aside = None;
        drain(vm, id)?;
    } else {
        vm.resume(id, wake)?;
    }
    Ok(Value::Obj(promise))
}

impl Vm {
    /// Does what has been left to be done, until nothing is. What goes wrong is told of.
    pub fn run_jobs(&mut self) -> Res<()> {
        while let Some(job) = self.jobs.pop_front() {
            let mark = self.kept.len();
            let got = self.run_job(job);
            self.kept.truncate(mark);
            match got {
                Ok(()) => {}
                Err(Fault::Stop(why)) => {
                    self.jobs.clear();
                    return Err(Fault::Stop(why));
                }
                Err(Fault::Throw(v) | Fault::Return(v)) => self.tell(&v),
            }
        }
        let unheard = core::mem::take(&mut self.unheard);
        for id in unheard {
            if let Kind::Promise(p) = &self.heap.obj(id).kind
                && !p.heard
            {
                let why = p.value.clone();
                let text = self.words(&why);
                self.host
                    .say("error", &alloc::format!("Uncaught (in promise) {text}"));
            }
        }
        Ok(())
    }

    /// Tells of something thrown that nothing caught.
    pub fn tell(&mut self, v: &Value) {
        let text = self.words(v);
        self.host.say("error", &alloc::format!("Uncaught {text}"));
    }

    fn run_job(&mut self, job: Job) -> Res<()> {
        match job {
            Job::Call(f, args) => self.call(&f, &Value::Undef, &args).map(|_| ()),
            Job::Follow(id, v, then) => {
                self.kept.extend([Value::Obj(id), v.clone(), then.clone()]);
                let (yes, no) = self.as_own(|vm| settlers(vm, id));
                self.kept.extend([yes.clone(), no.clone()]);
                match self.call(&then, &v, &[yes, no.clone()]) {
                    Err(Fault::Throw(why)) => self.call(&no, &Value::Undef, &[why]).map(|_| ()),
                    got => got.map(|_| ()),
                }
            }
            Job::React(Reaction::Wake(id), kept, v) => {
                self.kept.push(Value::Obj(id));
                let wake = match kept {
                    true => Wake::Next(v),
                    false => Wake::Throw(v),
                };
                self.resume(id, wake).map(|_| ())
            }
            Job::React(
                Reaction::Then {
                    kept,
                    broken,
                    to,
                    settle,
                },
                fine,
                v,
            ) => {
                if to != NONE {
                    self.kept.push(Value::Obj(to));
                }
                if let Some(s) = &settle {
                    self.kept.extend([s.0.clone(), s.1.clone()]);
                }
                let f = if fine { &kept } else { &broken };
                let got = match f {
                    Value::Undef if fine => Ok(v),
                    Value::Undef => Err(Fault::Throw(v)),
                    f => self.call(f, &Value::Undef, &[v]),
                };
                let got = match got {
                    Ok(v) => Ok(v),
                    Err(Fault::Throw(v)) => Err(v),
                    Err(f) => return Err(f),
                };
                match (got, settle) {
                    (Ok(v), None) if to != NONE => resolve(self, to, v),
                    (Err(v), None) if to != NONE => {
                        reject(self, to, v);
                        Ok(())
                    }
                    (Ok(v), Some(s)) => self.call(&s.0, &Value::Undef, &[v]).map(|_| ()),
                    (Err(v), Some(s)) => self.call(&s.1, &Value::Undef, &[v]).map(|_| ()),
                    _ => Ok(()),
                }
            }
        }
    }
}

/// The two functions that settle a promise, of which only the first call counts.
pub fn settlers(vm: &mut Vm, id: Id) -> (Value, Value) {
    let once = vm.object();
    let kept = Vec::from([Value::Obj(id), Value::Obj(once)]);
    let yes = vm.own_with(Text::empty(), 1, settle_yes, false, kept.clone());
    let no = vm.own_with(Text::empty(), 1, settle_no, false, kept);
    (Value::Obj(yes), Value::Obj(no))
}

fn first_time(vm: &mut Vm, a: Args) -> Option<Id> {
    let (Value::Obj(id), Value::Obj(once)) = (vm.kept_of(a, 0), vm.kept_of(a, 1)) else {
        return None;
    };
    let first = vm.heap.obj(once).open;
    vm.heap.obj_mut(once).open = false;
    first.then_some(id)
}

fn settle_yes(vm: &mut Vm, a: Args) -> Res {
    if let Some(id) = first_time(vm, a) {
        let v = vm.arg(a, 0);
        resolve(vm, id, v)?;
    }
    Ok(Value::Undef)
}

fn settle_no(vm: &mut Vm, a: Args) -> Res {
    if let Some(id) = first_time(vm, a) {
        let v = vm.arg(a, 0);
        reject(vm, id, v);
    }
    Ok(Value::Undef)
}

/// A promise made by `maker`, which may be a class of the script's, and what settles it.
struct Made {
    promise: Value,
    yes: Value,
    no: Value,
}

fn made_by(vm: &mut Vm, maker: &Value) -> Res<Made> {
    if matches!(maker, Value::Obj(id) if *id == vm.p.promise_maker) {
        let id = new(vm);
        let (yes, no) = settlers(vm, id);
        return Ok(Made {
            promise: Value::Obj(id),
            yes,
            no,
        });
    }
    if !vm.is_maker(maker) {
        return vm.type_error("Promise resolve or reject function is not callable");
    }
    let Value::Obj(two) = vm.list(Vec::new()) else {
        return Ok(Made {
            promise: Value::Undef,
            yes: Value::Undef,
            no: Value::Undef,
        });
    };
    let kept = Vec::from([Value::Obj(two)]);
    let f = vm.own_with(Text::empty(), 2, take_two, false, kept);
    let promise = vm.construct(maker, &[Value::Obj(f)], maker)?;
    let two = Value::Obj(two);
    let yes = vm.get(&two, Key::Index(0))?;
    let no = vm.get(&two, Key::Index(1))?;
    if !vm.is_callable(&yes) || !vm.is_callable(&no) {
        return vm.type_error("Promise resolve or reject function is not callable");
    }
    Ok(Made { promise, yes, no })
}

fn take_two(vm: &mut Vm, a: Args) -> Res {
    if let Value::Obj(two) = vm.kept_of(a, 0) {
        for at in 0..2 {
            let v = vm.arg(a, at);
            vm.define(two, Key::Index(at as u32), v, super::value::ALL);
        }
    }
    Ok(Value::Undef)
}

fn maker(vm: &mut Vm, a: Args) -> Res {
    if let Value::Undef = vm.new_target {
        return vm.type_error("Promise constructor cannot be invoked without 'new'");
    }
    let run = vm.arg(a, 0);
    if !vm.is_callable(&run) {
        let run = super::base::show(vm, &run);
        return vm.type_error(&alloc::format!("Promise resolver {run} is not a function"));
    }
    let proto = vm.new_proto(vm.p.promise)?;
    let id = new(vm);
    vm.heap.obj_mut(id).proto = proto;
    let (yes, no) = settlers(vm, id);
    match vm.call(&run, &Value::Undef, &[yes, no.clone()]) {
        Err(Fault::Throw(why)) => {
            vm.call(&no, &Value::Undef, &[why])?;
        }
        got => {
            got?;
        }
    }
    Ok(Value::Obj(id))
}

fn then(vm: &mut Vm, a: Args) -> Res {
    let (this, kept, broken) = (vm.this(a), vm.arg(a, 0), vm.arg(a, 1));
    then_on(vm, &this, kept, broken)
}

fn then_on(vm: &mut Vm, this: &Value, kept: Value, broken: Value) -> Res {
    let id = match this {
        Value::Obj(id) if matches!(vm.heap.obj(*id).kind, Kind::Promise(_)) => *id,
        _ => return vm.type_error("Method Promise.prototype.then called on incompatible receiver"),
    };
    let only = |vm: &Vm, v: Value| if vm.is_callable(&v) { v } else { Value::Undef };
    let (kept, broken) = (only(vm, kept), only(vm, broken));
    let by = vm.get_name(this, n::constructor)?;
    if matches!(by, Value::Undef) || matches!(by, Value::Obj(f) if f == vm.p.promise_maker) {
        let to = new(vm);
        let reaction = Reaction::Then {
            kept,
            broken,
            to,
            settle: None,
        };
        hear(vm, id, reaction);
        return Ok(Value::Obj(to));
    }
    let made = made_by(vm, &by)?;
    let reaction = Reaction::Then {
        kept,
        broken,
        to: NONE,
        settle: Some(Rc::new((made.yes, made.no))),
    };
    hear(vm, id, reaction);
    Ok(made.promise)
}

fn catch(vm: &mut Vm, a: Args) -> Res {
    let (this, broken) = (vm.this(a), vm.arg(a, 0));
    let f = vm.get_name(&this, n::then)?;
    vm.call(&f, &this, &[Value::Undef, broken])
}

fn finally(vm: &mut Vm, a: Args) -> Res {
    let (this, f) = (vm.this(a), vm.arg(a, 0));
    let then = vm.get_name(&this, n::then)?;
    if !vm.is_callable(&f) {
        return vm.call(&then, &this, &[f.clone(), f]);
    }
    let kept = Vec::from([f]);
    let yes = vm.own_with(Text::empty(), 1, finally_yes, false, kept.clone());
    let no = vm.own_with(Text::empty(), 1, finally_no, false, kept);
    vm.call(&then, &this, &[Value::Obj(yes), Value::Obj(no)])
}

/// Runs what `finally` was given, waits for it, and goes on as it was before.
fn finally_run(vm: &mut Vm, a: Args, after: super::value::Native) -> Res {
    let (f, v) = (vm.kept_of(a, 0), vm.arg(a, 0));
    let got = vm.call(&f, &Value::Undef, &[])?;
    let promise = of(vm, &got)?;
    let back = vm.own_with(Text::empty(), 0, after, false, Vec::from([v]));
    then_on(vm, &Value::Obj(promise), Value::Obj(back), Value::Undef)
}

fn finally_yes(vm: &mut Vm, a: Args) -> Res {
    finally_run(vm, a, |vm, a| Ok(vm.kept_of(a, 0)))
}

fn finally_no(vm: &mut Vm, a: Args) -> Res {
    finally_run(vm, a, |vm, a| Err(Fault::Throw(vm.kept_of(a, 0))))
}

fn resolve_static(vm: &mut Vm, a: Args) -> Res {
    let (this, v) = (vm.this(a), vm.arg(a, 0));
    resolved_by(vm, &this, &v)
}

fn resolved_by(vm: &mut Vm, maker: &Value, v: &Value) -> Res {
    if let Value::Obj(id) = v
        && matches!(vm.heap.obj(*id).kind, Kind::Promise(_))
    {
        let by = vm.get_name(v, n::constructor)?;
        if vm.same(&by, maker) {
            return Ok(v.clone());
        }
    }
    let made = made_by(vm, maker)?;
    vm.call(&made.yes, &Value::Undef, core::slice::from_ref(v))?;
    Ok(made.promise)
}

fn reject_static(vm: &mut Vm, a: Args) -> Res {
    let (this, v) = (vm.this(a), vm.arg(a, 0));
    let made = made_by(vm, &this)?;
    vm.call(&made.no, &Value::Undef, &[v])?;
    Ok(made.promise)
}

fn with_resolvers(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let made = made_by(vm, &this)?;
    let id = vm.object();
    vm.put(id, n::promise, made.promise);
    vm.put(id, n::resolve, made.yes);
    vm.put(id, n::reject, made.no);
    Ok(Value::Obj(id))
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    All,
    Settled,
    Any,
    Race,
}

/// `all`, `allSettled`, `any` and `race`: each hears all it is given.
fn many(vm: &mut Vm, a: Args, way: Way) -> Res {
    let (this, of) = (vm.this(a), vm.arg(a, 0));
    let made = made_by(vm, &this)?;
    let got = many_inner(vm, &this, &of, &made, way);
    if let Err(Fault::Throw(why)) = got {
        vm.call(&made.no, &Value::Undef, &[why])?;
    } else {
        got?;
    }
    Ok(made.promise)
}

fn many_inner(vm: &mut Vm, this: &Value, of: &Value, made: &Made, way: Way) -> Res<()> {
    let resolve = vm.get_name(this, n::resolve)?;
    let items = super::base::gather(vm, of)?;
    for v in &items {
        vm.keep(v);
    }
    let results = vm.list(alloc::vec![Value::Undef; items.len()]);
    // How many are left, where all can come at it.
    let left = vm.object();
    vm.put(left, n::size, Value::Num(items.len() as f64));
    if items.is_empty() && way != Way::Race {
        return finish(vm, &results, &made.yes, &made.no, way);
    }
    for (at, item) in items.iter().enumerate() {
        let one = vm.call(&resolve, this, core::slice::from_ref(item))?;
        let part = |vm: &mut Vm, how: f64, run: super::value::Native| {
            let kept = Vec::from([
                results.clone(),
                Value::Obj(left),
                Value::Num(at as f64),
                Value::Num(how),
                made.yes.clone(),
                made.no.clone(),
            ]);
            Value::Obj(vm.own_with(Text::empty(), 1, run, false, kept))
        };
        let (yes, no) = match way {
            Way::Race => (made.yes.clone(), made.no.clone()),
            Way::All => (part(vm, 0.0, one_done), made.no.clone()),
            Way::Any => (made.yes.clone(), part(vm, 3.0, one_done)),
            Way::Settled => (part(vm, 1.0, one_done), part(vm, 2.0, one_done)),
        };
        let then = vm.get_name(&one, n::then)?;
        vm.call(&then, &one, &[yes, no])?;
    }
    Ok(())
}

fn finish(vm: &mut Vm, results: &Value, yes: &Value, no: &Value, way: Way) -> Res<()> {
    if way == Way::Any {
        let why = vm.error(Err::Aggregate, "All promises were rejected");
        vm.define(why, Key::Name(n::errors), results.clone(), HIDDEN);
        vm.call(no, &Value::Undef, &[Value::Obj(why)])?;
        return Ok(());
    }
    vm.call(yes, &Value::Undef, core::slice::from_ref(results))?;
    Ok(())
}

fn one_done(vm: &mut Vm, a: Args) -> Res {
    let v = vm.arg(a, 0);
    let (results, left) = (vm.kept_of(a, 0), vm.kept_of(a, 1));
    let (at, how) = (vm.kept_of(a, 2), vm.kept_of(a, 3));
    let (yes, no) = (vm.kept_of(a, 4), vm.kept_of(a, 5));
    let (Value::Num(at), Value::Num(how), Value::Obj(list), Value::Obj(left)) =
        (at, how, &results, left)
    else {
        return Ok(Value::Undef);
    };
    let v = if how == 1.0 || how == 2.0 {
        let id = vm.object();
        let fine = how == 1.0;
        let status = vm.text(if fine { "fulfilled" } else { "rejected" });
        vm.put(id, n::status, status);
        vm.put(id, if fine { n::value } else { n::reason }, v);
        Value::Obj(id)
    } else {
        v
    };
    vm.define(*list, Key::Index(at as u32), v, super::value::ALL);
    let count = match vm.get_name(&Value::Obj(left), n::size)? {
        Value::Num(count) => count - 1.0,
        _ => 0.0,
    };
    vm.put(left, n::size, Value::Num(count));
    if count == 0.0 {
        let way = if how == 3.0 { Way::Any } else { Way::All };
        finish(vm, &results, &yes, &no, way)?;
    }
    Ok(Value::Undef)
}

pub fn set_up(vm: &mut Vm) {
    let proto = vm.p.promise;
    vm.method(proto, "then", 2, then);
    vm.method(proto, "catch", 1, catch);
    vm.method(proto, "finally", 1, finally);
    let f = super::base::maker(vm, "Promise", 1, maker, proto);
    vm.p.promise_maker = f;
    vm.method(f, "resolve", 1, resolve_static);
    vm.method(f, "reject", 1, reject_static);
    vm.method(f, "withResolvers", 0, with_resolvers);
    vm.method(f, "all", 1, |vm, a| many(vm, a, Way::All));
    vm.method(f, "allSettled", 1, |vm, a| many(vm, a, Way::Settled));
    vm.method(f, "any", 1, |vm, a| many(vm, a, Way::Any));
    vm.method(f, "race", 1, |vm, a| many(vm, a, Way::Race));
    super::base::species(vm, f);
    super::base::tag(vm, proto, "Promise");
}
