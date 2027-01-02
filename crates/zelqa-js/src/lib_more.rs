// SPDX-License-Identifier: Apache-2.0
//! `Map`, `Set` and their weak kin, generators, and rows of numbers in bytes.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::vec::Vec;

use super::base::{each, gather, item, maker, show, species, tag};
use super::lib_list::{iter, sorted};
use super::names::n;
use super::run::Wake;
use super::table::mix;
use super::value::{
    Args, Entries, Gives, HIDDEN, Heap, Id, IterKind, Key, Kind, NONE, Native, Num, Res, Typed,
    Value,
};
use super::vm::{Err, Vm, read_num, sym};

// ----- Map and Set -----

fn hash(v: &Value) -> u32 {
    match v {
        Value::Str(text) => text.hash(),
        Value::Num(v) => {
            let v = if *v == 0.0 { 0.0 } else { *v };
            let bits = if v.is_nan() { 1 } else { v.to_bits() };
            mix(bits as u32 ^ mix((bits >> 32) as u32))
        }
        Value::Obj(id) => mix(*id ^ 0x3c6e_f372),
        Value::Sym(s) => mix(*s ^ 0x1b56_c4e9),
        Value::Bool(b) => 7 + u32::from(*b),
        Value::Big(b) => mix(b.low64() as u32),
        Value::Null => 5,
        _ => 3,
    }
}

fn parts(vm: &Vm, id: Id) -> Option<&Entries> {
    match &vm.heap.obj(id).kind {
        Kind::Map(e) | Kind::Set(e) => Some(e),
        _ => None,
    }
}

fn place(vm: &Vm, id: Id, key: &Value) -> Option<usize> {
    let e = parts(vm, id)?;
    let same = |at: u32| matches!(&e.all[at as usize], Some((k, _)) if vm.same_key(k, key));
    e.table.find(hash(key), same).map(|at| at as usize)
}

fn put(vm: &mut Vm, id: Id, key: Value, v: Value) {
    let found = place(vm, id, &key);
    let (Kind::Map(e) | Kind::Set(e)) = &mut vm.heap.obj_mut(id).kind else {
        return;
    };
    if let Some(at) = found {
        if let Some(entry) = &mut e.all[at] {
            entry.1 = v;
        }
        return;
    }
    // `-0` is kept as `0`: with nothing added to it, it is that.
    let key = if let Value::Num(v) = key {
        Value::Num(v + 0.0)
    } else {
        key
    };
    let at = e.all.len() as u32;
    // So that one that is filled and emptied again and again is looked after.
    vm.bytes_made += if e.live * 2 < e.all.len() { 64 } else { 0 };
    let (Kind::Map(e) | Kind::Set(e)) = &mut vm.heap.obj_mut(id).kind else {
        return;
    };
    let h = hash(&key);
    e.all.push(Some((key, v)));
    e.live += 1;
    let all = &e.all;
    e.table.insert(h, at, |at| {
        all[at as usize].as_ref().map_or(0, |x| hash(&x.0))
    });
}

fn take_out(vm: &mut Vm, id: Id, key: &Value) -> bool {
    let Some(at) = place(vm, id, key) else {
        return false;
    };
    let (Kind::Map(e) | Kind::Set(e)) = &mut vm.heap.obj_mut(id).kind else {
        return false;
    };
    e.all[at] = None;
    e.table.remove(hash(key), at as u32);
    e.live -= 1;
    true
}

/// Takes away the gaps of those that are mostly gaps, and moves what walks in them.
/// Only when nothing runs that knows a place: when memory is gone through.
pub fn close_gaps(heap: &mut Heap) {
    let mut moved: BTreeMap<Id, Vec<u32>> = BTreeMap::new();
    for id in 0..heap.count as Id {
        let (Kind::Map(e) | Kind::Set(e)) = &mut heap.obj_mut(id).kind else {
            continue;
        };
        if e.all.len() < 64 || e.live * 2 > e.all.len() {
            continue;
        }
        let mut at = 0;
        let mut to = Vec::with_capacity(e.all.len() + 1);
        for entry in &e.all {
            to.push(at);
            at += u32::from(entry.is_some());
        }
        to.push(at);
        e.all.retain(Option::is_some);
        e.table.clear();
        for at in 0..e.all.len() {
            let h = |at: u32| e.all[at as usize].as_ref().map_or(0, |x| hash(&x.0));
            e.table.insert(h(at as u32), at as u32, h);
        }
        moved.insert(id, to);
    }
    if moved.is_empty() {
        return;
    }
    for id in 0..heap.count as Id {
        if let Kind::Iter(i) = &mut heap.obj_mut(id).kind
            && let Value::Obj(of) = i.of
            && let Some(to) = moved.get(&of)
        {
            i.at = to.get(i.at).map_or(i.at, |&at| at as usize);
        }
    }
}

fn this_of(vm: &mut Vm, a: Args, map: bool) -> Res<Id> {
    if let Value::Obj(id) = vm.this(a) {
        let is = match &vm.heap.obj(id).kind {
            Kind::Map(_) => map,
            Kind::Set(_) => !map,
            _ => false,
        };
        if is {
            return Ok(id);
        }
    }
    vm.type_error(&format!(
        "Method {}.prototype called on incompatible receiver",
        if map { "Map" } else { "Set" }
    ))
}

fn pair_of(vm: &mut Vm, pair: &Value) -> Res<(Value, Value)> {
    if !matches!(pair, Value::Obj(_)) {
        let pair = show(vm, pair);
        return vm.type_error(&format!("Iterator value {pair} is not an entry object"));
    }
    Ok((item(vm, pair, 0)?, item(vm, pair, 1)?))
}

fn made(vm: &mut Vm, a: Args, map: bool) -> Res {
    let name = if map { "Map" } else { "Set" };
    if let Value::Undef = vm.new_target {
        return vm.type_error(&format!("Constructor {name} requires 'new'"));
    }
    let proto = vm.new_proto(if map { vm.p.map } else { vm.p.set })?;
    let entries = Box::new(Entries::default());
    let id = vm.make(
        proto,
        if map {
            Kind::Map(entries)
        } else {
            Kind::Set(entries)
        },
    );
    let of = vm.arg(a, 0);
    if !matches!(of, Value::Undef | Value::Null) {
        // A class that has an `add` of its own is given each through that.
        let own = (vm.heap.obj(id).proto != if map { vm.p.map } else { vm.p.set })
            .then(|| vm.get_name(&Value::Obj(id), if map { n::set } else { n::add }))
            .transpose()?;
        each(vm, &of, |vm, v| {
            let args = match map {
                true => {
                    let (k, v) = pair_of(vm, &v)?;
                    Vec::from([k, v])
                }
                false => Vec::from([v]),
            };
            match &own {
                Some(f) => {
                    vm.call(f, &Value::Obj(id), &args)?;
                }
                None => {
                    let v = args[args.len() - 1].clone();
                    put(vm, id, args[0].clone(), v);
                }
            }
            Ok(true)
        })?;
    }
    Ok(Value::Obj(id))
}

fn for_each(vm: &mut Vm, a: Args, map: bool) -> Res {
    let id = this_of(vm, a, map)?;
    let (f, me) = (vm.arg(a, 0), vm.arg(a, 1));
    if !vm.is_callable(&f) {
        let f = show(vm, &f);
        return vm.type_error(&format!("{f} is not a function"));
    }
    let kind = if map { IterKind::Map } else { IterKind::Set };
    let walk = iter(vm, Value::Obj(id), kind, Gives::Both);
    vm.keep(&walk);
    while let Value::Obj(walk) = walk
        && let Some((k, v)) = super::lib_list::iter_step(vm, walk)?
    {
        vm.call(&f, &me, &[v, k, Value::Obj(id)])?;
    }
    Ok(Value::Undef)
}

fn clear(vm: &mut Vm, a: Args, map: bool) -> Res {
    let id = this_of(vm, a, map)?;
    if let Kind::Map(e) | Kind::Set(e) = &mut vm.heap.obj_mut(id).kind {
        **e = Entries::default();
    }
    Ok(Value::Undef)
}

fn set_up_maps(vm: &mut Vm) {
    let proto = vm.p.map;
    let f = maker(vm, "Map", 0, |vm, a| made(vm, a, true), proto);
    species(vm, f);
    vm.method(f, "groupBy", 2, |vm, a| {
        let (of, f) = (vm.arg(a, 0), vm.arg(a, 1));
        let id = vm.make(vm.p.map, Kind::Map(Box::default()));
        let mut at = 0.0;
        each(vm, &of, |vm, v| {
            let key = vm.call(&f, &Value::Undef, &[v.clone(), Value::Num(at)])?;
            at += 1.0;
            let list = match place(vm, id, &key).and_then(|at| parts(vm, id)?.all[at].clone()) {
                Some((_, list)) => list,
                None => {
                    let list = vm.list(Vec::new());
                    put(vm, id, key, list.clone());
                    list
                }
            };
            if let Value::Obj(list) = list
                && let Kind::List(all) = &mut vm.heap.obj_mut(list).kind
            {
                all.push(v);
            }
            Ok(true)
        })?;
        Ok(Value::Obj(id))
    });
    vm.method(proto, "get", 1, |vm, a| {
        let id = this_of(vm, a, true)?;
        let found = place(vm, id, &vm.arg(a, 0));
        let entry = found.and_then(|at| parts(vm, id)?.all[at].as_ref());
        Ok(entry.map_or(Value::Undef, |e| e.1.clone()))
    });
    vm.method(proto, "set", 2, |vm, a| {
        let id = this_of(vm, a, true)?;
        let (key, v) = (vm.arg(a, 0), vm.arg(a, 1));
        put(vm, id, key, v);
        Ok(Value::Obj(id))
    });
    vm.method(proto, "forEach", 1, |vm, a| for_each(vm, a, true));
    vm.method(proto, "clear", 0, |vm, a| clear(vm, a, true));
    vm.method(proto, "has", 1, |vm, a| {
        let id = this_of(vm, a, true)?;
        Ok(Value::Bool(place(vm, id, &vm.arg(a, 0)).is_some()))
    });
    vm.method(proto, "delete", 1, |vm, a| {
        let id = this_of(vm, a, true)?;
        let key = vm.arg(a, 0);
        Ok(Value::Bool(take_out(vm, id, &key)))
    });
    vm.getter(proto, Key::Name(n::size), "size", |vm, a| {
        let id = this_of(vm, a, true)?;
        Ok(Value::Num(parts(vm, id).map_or(0, |e| e.live) as f64))
    });
    vm.method(proto, "keys", 0, |vm, a| walked(vm, a, true, Gives::Keys));
    vm.method(proto, "values", 0, |vm, a| {
        walked(vm, a, true, Gives::Values)
    });
    let all = vm.method(proto, "entries", 0, |vm, a| {
        walked(vm, a, true, Gives::Both)
    });
    vm.define(proto, Key::Sym(sym::ITERATOR), Value::Obj(all), HIDDEN);
    tag(vm, proto, "Map");

    let proto = vm.p.set;
    let f = maker(vm, "Set", 0, |vm, a| made(vm, a, false), proto);
    species(vm, f);
    vm.method(proto, "add", 1, |vm, a| {
        let id = this_of(vm, a, false)?;
        let v = vm.arg(a, 0);
        put(vm, id, v.clone(), v);
        Ok(Value::Obj(id))
    });
    vm.method(proto, "forEach", 1, |vm, a| for_each(vm, a, false));
    vm.method(proto, "clear", 0, |vm, a| clear(vm, a, false));
    vm.method(proto, "has", 1, |vm, a| {
        let id = this_of(vm, a, false)?;
        Ok(Value::Bool(place(vm, id, &vm.arg(a, 0)).is_some()))
    });
    vm.method(proto, "delete", 1, |vm, a| {
        let id = this_of(vm, a, false)?;
        let key = vm.arg(a, 0);
        Ok(Value::Bool(take_out(vm, id, &key)))
    });
    vm.getter(proto, Key::Name(n::size), "size", |vm, a| {
        let id = this_of(vm, a, false)?;
        Ok(Value::Num(parts(vm, id).map_or(0, |e| e.live) as f64))
    });
    vm.method(proto, "entries", 0, |vm, a| {
        walked(vm, a, false, Gives::Both)
    });
    let all = vm.method(proto, "values", 0, |vm, a| {
        walked(vm, a, false, Gives::Values)
    });
    let key = vm.key("keys");
    vm.define(proto, key, Value::Obj(all), HIDDEN);
    vm.define(proto, Key::Sym(sym::ITERATOR), Value::Obj(all), HIDDEN);
    let both: [(&str, Native); 7] = [
        ("union", |vm, a| sets(vm, a, 0)),
        ("intersection", |vm, a| sets(vm, a, 1)),
        ("difference", |vm, a| sets(vm, a, 2)),
        ("symmetricDifference", |vm, a| sets(vm, a, 3)),
        ("isSubsetOf", |vm, a| sets(vm, a, 4)),
        ("isSupersetOf", |vm, a| sets(vm, a, 5)),
        ("isDisjointFrom", |vm, a| sets(vm, a, 6)),
    ];
    for (name, run) in both {
        vm.method(proto, name, 1, run);
    }
    tag(vm, proto, "Set");
}

fn walked(vm: &mut Vm, a: Args, map: bool, gives: Gives) -> Res {
    let id = this_of(vm, a, map)?;
    let kind = if map { IterKind::Map } else { IterKind::Set };
    Ok(iter(vm, Value::Obj(id), kind, gives))
}

/// What two sets come to together.
fn sets(vm: &mut Vm, a: Args, how: u32) -> Res {
    let id = this_of(vm, a, false)?;
    let other = vm.arg(a, 0);
    let keys = vm.get_name(&other, n::keys)?;
    if !vm.is_callable(&keys) {
        return vm.type_error("The \"keys\" property must be a function");
    }
    let walk = vm.call(&keys, &other, &[])?;
    let theirs = vm.make(vm.p.set, Kind::Set(Box::default()));
    each(vm, &walk, |vm, v| {
        put(vm, theirs, v.clone(), v);
        Ok(true)
    })?;
    let list = |vm: &Vm, id: Id| -> Vec<Value> {
        let all = parts(vm, id).map(|e| e.all.iter().flatten().map(|e| e.0.clone()).collect());
        all.unwrap_or_default()
    };
    let (mine, other) = (list(vm, id), list(vm, theirs));
    let has = |vm: &Vm, of: Id, v: &Value| place(vm, of, v).is_some();
    match how {
        4 => return Ok(Value::Bool(mine.iter().all(|v| has(vm, theirs, v)))),
        5 => return Ok(Value::Bool(other.iter().all(|v| has(vm, id, v)))),
        6 => return Ok(Value::Bool(!mine.iter().any(|v| has(vm, theirs, v)))),
        _ => {}
    }
    let new = vm.make(vm.p.set, Kind::Set(Box::default()));
    for v in mine {
        let both = has(vm, theirs, &v);
        if how == 0 || (how == 1) == both {
            put(vm, new, v.clone(), v);
        }
    }
    if how == 0 || how == 3 {
        for v in other {
            if how == 0 || !has(vm, id, &v) {
                put(vm, new, v.clone(), v);
            }
        }
    }
    Ok(Value::Obj(new))
}

fn weak(vm: &mut Vm, a: Args) -> Res<Id> {
    if let Value::Obj(id) = vm.this(a)
        && let Kind::WeakMap(_) = vm.heap.obj(id).kind
    {
        return Ok(id);
    }
    vm.type_error("Method called on incompatible receiver")
}

fn weak_put(vm: &mut Vm, a: Args, v: Value) -> Res {
    let id = weak(vm, a)?;
    let Value::Obj(key) = vm.arg(a, 0) else {
        let key = vm.arg(a, 0);
        let key = show(vm, &key);
        return vm.type_error(&format!("Invalid value used as weak map key: {key}"));
    };
    if let Kind::WeakMap(all) = &mut vm.heap.obj_mut(id).kind {
        all.insert(key, v);
    }
    Ok(Value::Obj(id))
}

fn weak_get(vm: &mut Vm, a: Args) -> Res<Option<Value>> {
    let id = weak(vm, a)?;
    let Value::Obj(key) = vm.arg(a, 0) else {
        return Ok(None);
    };
    Ok(match &vm.heap.obj(id).kind {
        Kind::WeakMap(all) => all.get(&key).cloned(),
        _ => None,
    })
}

fn set_up_weak(vm: &mut Vm) {
    let runs: [Native; 2] = [
        |vm, a| weak_made(vm, a, true),
        |vm, a| weak_made(vm, a, false),
    ];
    for (map, name, proto) in [
        (true, "WeakMap", vm.p.weak_map),
        (false, "WeakSet", vm.p.weak_set),
    ] {
        maker(vm, name, 0, runs[usize::from(!map)], proto);
        vm.method(proto, "has", 1, |vm, a| {
            Ok(Value::Bool(weak_get(vm, a)?.is_some()))
        });
        vm.method(proto, "delete", 1, |vm, a| {
            let id = weak(vm, a)?;
            if let (Value::Obj(key), Kind::WeakMap(all)) =
                (vm.arg(a, 0), &mut vm.heap.obj_mut(id).kind)
            {
                return Ok(Value::Bool(all.remove(&key).is_some()));
            }
            Ok(Value::Bool(false))
        });
        if map {
            vm.method(proto, "get", 1, |vm, a| {
                Ok(weak_get(vm, a)?.unwrap_or(Value::Undef))
            });
            vm.method(proto, "set", 2, |vm, a| {
                let v = vm.arg(a, 1);
                weak_put(vm, a, v)
            });
        } else {
            vm.method(proto, "add", 1, |vm, a| weak_put(vm, a, Value::Bool(true)));
        }
        tag(vm, proto, name);
    }
    let proto = vm.p.weak_ref;
    maker(
        vm,
        "WeakRef",
        1,
        |vm, a| {
            let Value::Obj(to) = vm.arg(a, 0) else {
                return vm.type_error("WeakRef: target must be an object");
            };
            Ok(Value::Obj(vm.make(vm.p.weak_ref, Kind::WeakRef(to))))
        },
        proto,
    );
    vm.method(proto, "deref", 0, |vm, a| {
        if let Value::Obj(id) = vm.this(a)
            && let Kind::WeakRef(to) = vm.heap.obj(id).kind
            && to != NONE
        {
            return Ok(Value::Obj(to));
        }
        Ok(Value::Undef)
    });
    tag(vm, proto, "WeakRef");
    // Nothing tells when something is let go: that need never happen.
    let proto = vm.object();
    maker(
        vm,
        "FinalizationRegistry",
        1,
        |vm, _| {
            let proto = vm.new_proto(vm.p.object)?;
            Ok(Value::Obj(vm.make(proto, Kind::Plain)))
        },
        proto,
    );
    vm.method(proto, "register", 2, |_, _| Ok(Value::Undef));
    vm.method(proto, "unregister", 1, |_, _| Ok(Value::Bool(false)));
}

fn weak_made(vm: &mut Vm, a: Args, map: bool) -> Res {
    if let Value::Undef = vm.new_target {
        return vm.type_error("Constructor WeakMap requires 'new'");
    }
    let proto = vm.new_proto(if map { vm.p.weak_map } else { vm.p.weak_set })?;
    let mut all = BTreeMap::new();
    let of = vm.arg(a, 0);
    if !matches!(of, Value::Undef | Value::Null) {
        for v in gather(vm, &of)? {
            let (key, v) = match map {
                true => pair_of(vm, &v)?,
                false => (v, Value::Bool(true)),
            };
            let Value::Obj(key) = key else {
                return vm.type_error("Invalid value used as weak map key");
            };
            vm.keep(&v);
            all.insert(key, v);
        }
    }
    Ok(Value::Obj(vm.make(proto, Kind::WeakMap(Box::new(all)))))
}

// ----- generators -----

fn ask(vm: &mut Vm, a: Args, how: fn(Value) -> Wake) -> Res {
    let wake = how(vm.arg(a, 0));
    let this = vm.this(a);
    let Value::Obj(id) = this else {
        return vm.type_error("next method called on incompatible receiver");
    };
    let Kind::Generator(g) = &mut vm.heap.obj_mut(id).kind else {
        return vm.type_error("next method called on incompatible receiver");
    };
    if g.running {
        return vm.type_error("Generator is already running");
    }
    let begun = g.started;
    if g.aside.is_none() || (!begun && !matches!(wake, Wake::Next(_))) {
        g.aside = None;
        return match wake {
            Wake::Next(_) => Ok(vm.step(Value::Undef, true)),
            Wake::Return(v) => Ok(vm.step(v, true)),
            Wake::Throw(v) => Err(super::value::Fault::Throw(v)),
        };
    }
    vm.resume(id, wake)
}

fn ask_async(vm: &mut Vm, a: Args, how: fn(Value) -> Wake) -> Res {
    let wake = how(vm.arg(a, 0));
    match vm.this(a) {
        Value::Obj(id) => super::promise::ask(vm, id, wake),
        _ => vm.type_error("next method called on incompatible receiver"),
    }
}

fn set_up_generators(vm: &mut Vm) {
    let proto = vm.p.generator;
    vm.method(proto, "next", 1, |vm, a| ask(vm, a, Wake::Next));
    vm.method(proto, "return", 1, |vm, a| ask(vm, a, Wake::Return));
    vm.method(proto, "throw", 1, |vm, a| ask(vm, a, Wake::Throw));
    tag(vm, proto, "Generator");
    let above = vm.p.generator_function;
    vm.define(above, Key::Name(n::prototype), Value::Obj(proto), 0);
    let proto = vm.p.async_generator;
    vm.method(proto, "next", 1, |vm, a| ask_async(vm, a, Wake::Next));
    vm.method(proto, "return", 1, |vm, a| ask_async(vm, a, Wake::Return));
    vm.method(proto, "throw", 1, |vm, a| ask_async(vm, a, Wake::Throw));
    tag(vm, proto, "AsyncGenerator");
    let above = vm.p.async_generator_function;
    vm.define(above, Key::Name(n::prototype), Value::Obj(proto), 0);
}

// ----- rows of numbers -----

const NUMS: [(Num, &str); 11] = [
    (Num::I8, "Int8Array"),
    (Num::U8, "Uint8Array"),
    (Num::Clamped, "Uint8ClampedArray"),
    (Num::I16, "Int16Array"),
    (Num::U16, "Uint16Array"),
    (Num::I32, "Int32Array"),
    (Num::U32, "Uint32Array"),
    (Num::F32, "Float32Array"),
    (Num::F64, "Float64Array"),
    (Num::I64, "BigInt64Array"),
    (Num::U64, "BigUint64Array"),
];
/// The most bytes of one buffer.
const MOST_BYTES: f64 = 64.0 * 1024.0 * 1024.0;

pub fn buffer(vm: &mut Vm, bytes: Vec<u8>) -> Id {
    vm.make(vm.p.buffer, Kind::Buffer(bytes))
}

fn new_typed(vm: &mut Vm, num: Num, len: usize) -> Res<(Id, Typed)> {
    if (len * num.size()) as f64 > MOST_BYTES {
        return vm.fail(Err::Range, &format!("Invalid typed array length: {len}"));
    }
    vm.need(len * num.size())?;
    let buffer = buffer(vm, alloc::vec![0; len * num.size()]);
    let t = Typed {
        buffer,
        num,
        from: 0,
        len,
    };
    Ok((vm.make(vm.p.typed[num as usize], Kind::Typed(t)), t))
}

fn typed(vm: &mut Vm, a: Args, num: Num) -> Res {
    if let Value::Undef = vm.new_target {
        return vm.type_error("Constructor requires 'new'");
    }
    let proto = vm.new_proto(vm.p.typed[num as usize])?;
    let of = vm.arg(a, 0);
    let made = match &of {
        Value::Obj(id) if matches!(vm.heap.obj(*id).kind, Kind::Buffer(_)) => {
            let (from, len) = (vm.arg(a, 1), vm.arg(a, 2));
            const WRONG: &str = "Invalid typed array length or offset";
            let from = to_index(vm, &from, WRONG)?;
            let size = match &vm.heap.obj(*id).kind {
                Kind::Buffer(b) => b.len(),
                _ => 0,
            };
            let whole = matches!(len, Value::Undef);
            let len = match whole {
                true => size.saturating_sub(from) / num.size(),
                false => to_index(vm, &len, WRONG)?,
            };
            if !from.is_multiple_of(num.size())
                || len.saturating_mul(num.size()).saturating_add(from) > size
                || (whole && !(size - from).is_multiple_of(num.size()))
            {
                return vm.fail(Err::Range, WRONG);
            }
            let t = Typed {
                buffer: *id,
                num,
                from,
                len,
            };
            vm.make(proto, Kind::Typed(t))
        }
        Value::Obj(id) if matches!(vm.heap.obj(*id).kind, Kind::Typed(_)) => {
            let Kind::Typed(from) = vm.heap.obj(*id).kind else {
                return Ok(of);
            };
            let big = |num| matches!(num, Num::I64 | Num::U64);
            if big(from.num) != big(num) {
                return vm
                    .type_error("Cannot mix BigInt and other types, use explicit conversions");
            }
            let (id, t) = new_typed(vm, num, from.len)?;
            if !copy_row(vm, from, t, 0) {
                for (at, v) in row(vm, from).iter().enumerate() {
                    vm.typed_set(t, at, v)?;
                }
            }
            id
        }
        Value::Obj(_) => {
            let goes = vm.get_method(&of, Key::Sym(sym::ITERATOR))?.is_some();
            let all = match goes {
                true => gather(vm, &of)?,
                false => super::base::items(vm, &of)?,
            };
            let (id, t) = new_typed(vm, num, all.len())?;
            for (at, v) in all.iter().enumerate() {
                vm.typed_set(t, at, v)?;
            }
            id
        }
        v => {
            let len = vm.to_whole(v)?;
            if !(0.0..=MOST_BYTES).contains(&len) {
                return vm.fail(Err::Range, "Invalid typed array length");
            }
            new_typed(vm, num, len as usize)?.0
        }
    };
    vm.heap.obj_mut(made).proto = proto;
    Ok(Value::Obj(made))
}

fn this_typed(vm: &mut Vm, a: Args) -> Res<(Value, Typed)> {
    let this = vm.this(a);
    if let Value::Obj(id) = this
        && let Kind::Typed(t) = vm.heap.obj(id).kind
    {
        return Ok((this, t));
    }
    vm.type_error("this is not a typed array.")
}

/// What makes more of the same kind as `this`, when that is not what all others are made by.
fn own_maker(vm: &mut Vm, this: &Value, t: Typed) -> Res<Option<Value>> {
    let usual = vm.p.typed[t.num as usize];
    if matches!(this, Value::Obj(id) if vm.heap.obj(*id).proto == usual) {
        return Ok(None);
    }
    let by = vm.get_name(this, n::constructor)?;
    if let Value::Undef = by {
        return Ok(None);
    }
    let by = vm.get(&by, Key::Sym(sym::SPECIES))?;
    if let Value::Undef | Value::Null = by {
        return Ok(None);
    }
    match vm.is_maker(&by) {
        true => Ok(Some(by)),
        false => vm.type_error("object.constructor[Symbol.species] is not a constructor"),
    }
}

/// A row of these, of the same kind as `this`.
fn typed_like(vm: &mut Vm, this: &Value, t: Typed, all: &[Value]) -> Res {
    let Some(by) = own_maker(vm, this, t)? else {
        return typed_from(vm, t.num, all);
    };
    let made = vm.construct(&by, &[Value::Num(all.len() as f64)], &by)?;
    let Value::Obj(id) = made else {
        return Ok(made);
    };
    let Kind::Typed(to) = vm.heap.obj(id).kind else {
        return vm.type_error("this is not a typed array.");
    };
    if to.len < all.len() {
        return vm
            .type_error("Derived TypedArray constructor created an array which was too small");
    }
    for (at, v) in all.iter().enumerate() {
        vm.typed_set(to, at, v)?;
    }
    Ok(made)
}

/// Where something in a buffer begins: a whole number that is no less than nought.
fn to_index(vm: &mut Vm, v: &Value, what: &str) -> Res<usize> {
    let at = vm.to_whole(v)?;
    if !(0.0..=9_007_199_254_740_991.0).contains(&at) {
        return vm.fail(Err::Range, what);
    }
    Ok(at as usize)
}

fn row(vm: &Vm, t: Typed) -> Vec<Value> {
    (0..t.len).filter_map(|at| vm.typed_get(t, at)).collect()
}

fn typed_from(vm: &mut Vm, num: Num, all: &[Value]) -> Res {
    let (id, t) = new_typed(vm, num, all.len())?;
    for (at, v) in all.iter().enumerate() {
        vm.typed_set(t, at, v)?;
    }
    Ok(Value::Obj(id))
}

/// Puts one row of numbers in another from `at` on, when they are of the same kind.
fn copy_row(vm: &mut Vm, from: Typed, to: Typed, at: usize) -> bool {
    if from.num != to.num {
        return false;
    }
    let size = to.num.size();
    let part = match &vm.heap.obj(from.buffer).kind {
        Kind::Buffer(b) => b[from.from..from.from + from.len * size].to_vec(),
        _ => Vec::new(),
    };
    if let Kind::Buffer(b) = &mut vm.heap.obj_mut(to.buffer).kind {
        let start = to.from + at * size;
        b[start..start + part.len()].copy_from_slice(&part);
    }
    true
}

fn typed_put(vm: &mut Vm, a: Args) -> Res {
    let (_, t) = this_typed(vm, a)?;
    let (of, at) = (vm.arg(a, 0), vm.arg(a, 1));
    let at = to_index(vm, &at, "offset is out of bounds")?;
    if let Value::Obj(id) = of
        && let Kind::Typed(from) = vm.heap.obj(id).kind
        && from.num == t.num
    {
        if from.len.saturating_add(at) > t.len {
            return vm.fail(Err::Range, "offset is out of bounds");
        }
        copy_row(vm, from, t, at);
        return Ok(Value::Undef);
    }
    let of = Value::Obj(vm.to_obj(&of)?);
    let all = super::base::items(vm, &of)?;
    if all.len().saturating_add(at) > t.len {
        return vm.fail(Err::Range, "offset is out of bounds");
    }
    for (i, v) in all.iter().enumerate() {
        vm.typed_set(t, at + i, v)?;
    }
    Ok(Value::Undef)
}

fn view(vm: &mut Vm, a: Args) -> Res {
    let (Value::Obj(id), from, len) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2)) else {
        return vm.type_error("First argument to DataView constructor must be an ArrayBuffer");
    };
    let Kind::Buffer(b) = &vm.heap.obj(id).kind else {
        return vm.type_error("First argument to DataView constructor must be an ArrayBuffer");
    };
    let size = b.len();
    const OUTSIDE: &str = "Start offset is outside the bounds of the buffer";
    if let Value::Undef = vm.new_target {
        return vm.type_error("Constructor DataView requires 'new'");
    }
    let from = to_index(vm, &from, OUTSIDE)?;
    let len = match len {
        Value::Undef => size.saturating_sub(from),
        v => to_index(vm, &v, "Invalid DataView length")?,
    };
    if from.saturating_add(len) > size {
        return vm.fail(Err::Range, OUTSIDE);
    }
    let proto = vm.new_proto(vm.p.view)?;
    let t = Typed {
        buffer: id,
        num: Num::U8,
        from,
        len,
    };
    Ok(Value::Obj(vm.make(proto, Kind::View(t))))
}

fn view_at(vm: &mut Vm, a: Args, num: Num, sets: bool) -> Res {
    let Value::Obj(id) = vm.this(a) else {
        return vm.type_error("not a DataView");
    };
    let Kind::View(t) = vm.heap.obj(id).kind else {
        return vm.type_error("not a DataView");
    };
    let at = vm.arg(a, 0);
    const OUTSIDE: &str = "Offset is outside the bounds of the DataView";
    let at = to_index(vm, &at, OUTSIDE)?;
    let size = num.size();
    let bytes = match sets {
        true => {
            let v = vm.arg(a, 1);
            vm.num_bytes(num, &v)?
        }
        false => [0; 8],
    };
    if at.saturating_add(size) > t.len {
        return vm.fail(Err::Range, OUTSIDE);
    }
    let little = vm.truthy(&vm.arg(a, if sets { 2 } else { 1 }));
    let Kind::Buffer(all) = &mut vm.heap.obj_mut(t.buffer).kind else {
        return Ok(Value::Undef);
    };
    let part = &mut all[t.from + at..t.from + at + size];
    if !sets {
        return Ok(read_num(num, part, little));
    }
    for (i, to) in part.iter_mut().enumerate() {
        *to = bytes[if little { i } else { size - 1 - i }];
    }
    Ok(Value::Undef)
}

fn set_up_rows(vm: &mut Vm) {
    let proto = vm.p.buffer;
    let f = maker(
        vm,
        "ArrayBuffer",
        1,
        |vm, a| {
            let len = vm.arg(a, 0);
            let len = vm.to_whole(&len)?;
            if !(0.0..=MOST_BYTES).contains(&len) {
                return vm.fail(Err::Range, "Array buffer allocation failed");
            }
            vm.need(len as usize)?;
            Ok(Value::Obj(buffer(vm, alloc::vec![0; len as usize])))
        },
        proto,
    );
    vm.method(f, "isView", 1, |vm, a| {
        Ok(Value::Bool(match vm.arg(a, 0) {
            Value::Obj(id) => matches!(vm.heap.obj(id).kind, Kind::Typed(_) | Kind::View(_)),
            _ => false,
        }))
    });
    fn bytes(vm: &mut Vm, a: Args) -> Res<Vec<u8>> {
        if let Value::Obj(id) = vm.this(a)
            && let Kind::Buffer(b) = &vm.heap.obj(id).kind
        {
            return Ok(b.clone());
        }
        vm.type_error("not an ArrayBuffer")
    }
    let key = vm.key("byteLength");
    vm.getter(proto, key, "byteLength", |vm, a| {
        Ok(Value::Num(bytes(vm, a)?.len() as f64))
    });
    vm.method(proto, "slice", 2, |vm, a| {
        let all = bytes(vm, a)?;
        let (from, to) = (vm.arg(a, 0), vm.arg(a, 1));
        let from = vm.to_place(&from, all.len(), 0)?;
        let to = vm.to_place(&to, all.len(), all.len())?.max(from);
        Ok(Value::Obj(buffer(vm, all[from..to].to_vec())))
    });
    tag(vm, proto, "ArrayBuffer");

    // What all the rows have in common. Most is what lists have, which works on
    // anything with a length.
    let object = vm.p.object;
    let common = vm.heap.make(object, Kind::Plain);
    let above = maker(
        vm,
        "TypedArray",
        0,
        |vm, _| vm.type_error("Abstract class TypedArray not directly constructable"),
        common,
    );
    let gone = vm.key("TypedArray");
    vm.delete(vm.global, gone).ok();
    for name in [
        "join",
        "indexOf",
        "lastIndexOf",
        "includes",
        "forEach",
        "some",
        "every",
        "find",
        "findIndex",
        "findLast",
        "findLastIndex",
        "reduce",
        "reduceRight",
        "fill",
        "reverse",
        "at",
        "keys",
        "entries",
        "values",
        "copyWithin",
        "toString",
        "toLocaleString",
    ] {
        let key = vm.key(name);
        if let Some(slot) = vm.heap.obj(vm.p.list).props.get(key) {
            let f = slot.value.clone();
            vm.define(common, key, f, HIDDEN);
        }
    }
    let values = Value::Obj(vm.p.list_values);
    vm.define(common, Key::Sym(sym::ITERATOR), values, HIDDEN);
    let getters: [(&str, Native); 4] = [
        ("length", |vm, a| {
            Ok(Value::Num(this_typed(vm, a)?.1.len as f64))
        }),
        ("byteLength", |vm, a| {
            let t = this_typed(vm, a)?.1;
            Ok(Value::Num((t.len * t.num.size()) as f64))
        }),
        ("byteOffset", |vm, a| {
            Ok(Value::Num(this_typed(vm, a)?.1.from as f64))
        }),
        ("buffer", |vm, a| {
            Ok(Value::Obj(this_typed(vm, a)?.1.buffer))
        }),
    ];
    for (name, run) in getters {
        let key = vm.key(name);
        vm.getter(common, key, name, run);
    }
    vm.getter(
        common,
        Key::Sym(sym::TO_STRING_TAG),
        "[Symbol.toStringTag]",
        |vm, a| {
            Ok(match this_typed(vm, a) {
                Ok((_, t)) => vm.text(NUMS[t.num as usize].1),
                Err(_) => Value::Undef,
            })
        },
    );
    vm.method(common, "set", 1, typed_put);
    vm.method(common, "subarray", 2, |vm, a| {
        let (this, t) = this_typed(vm, a)?;
        let (from, to) = (vm.arg(a, 0), vm.arg(a, 1));
        let from = vm.to_place(&from, t.len, 0)?;
        let to = vm.to_place(&to, t.len, t.len)?.max(from);
        let part = Typed {
            from: t.from + from * t.num.size(),
            len: to - from,
            ..t
        };
        if let Some(by) = own_maker(vm, &this, t)? {
            let told = [
                Value::Obj(part.buffer),
                Value::Num(part.from as f64),
                Value::Num(part.len as f64),
            ];
            return vm.construct(&by, &told, &by);
        }
        Ok(Value::Obj(
            vm.make(vm.p.typed[t.num as usize], Kind::Typed(part)),
        ))
    });
    vm.method(common, "slice", 2, |vm, a| {
        let (this, t) = this_typed(vm, a)?;
        let (from, to) = (vm.arg(a, 0), vm.arg(a, 1));
        let from = vm.to_place(&from, t.len, 0)?;
        let to = vm.to_place(&to, t.len, t.len)?.max(from);
        let all = row(vm, t);
        typed_like(vm, &this, t, &all[from..to])
    });
    vm.method(common, "map", 1, |vm, a| {
        let (this, t) = this_typed(vm, a)?;
        let (f, me) = (vm.arg(a, 0), vm.arg(a, 1));
        if own_maker(vm, &this, t)?.is_some() {
            let mut all = row(vm, t);
            for (at, v) in all.iter_mut().enumerate() {
                let given = [v.clone(), Value::Num(at as f64), this.clone()];
                *v = vm.call(&f, &me, &given)?;
            }
            return typed_like(vm, &this, t, &all);
        }
        let (id, to) = new_typed(vm, t.num, t.len)?;
        for (at, v) in row(vm, t).into_iter().enumerate() {
            let v = vm.call(&f, &me, &[v, Value::Num(at as f64), this.clone()])?;
            vm.typed_set(to, at, &v)?;
        }
        Ok(Value::Obj(id))
    });
    vm.method(common, "filter", 1, |vm, a| {
        let (this, t) = this_typed(vm, a)?;
        let (f, me) = (vm.arg(a, 0), vm.arg(a, 1));
        let mut all = Vec::new();
        for (at, v) in row(vm, t).into_iter().enumerate() {
            let got = vm.call(&f, &me, &[v.clone(), Value::Num(at as f64), this.clone()])?;
            if vm.truthy(&got) {
                all.push(v);
            }
        }
        typed_like(vm, &this, t, &all)
    });
    fn in_order(vm: &mut Vm, t: Typed, f: &Value) -> Res<Vec<Value>> {
        if !matches!(f, Value::Undef) && !vm.is_callable(f) {
            return vm.type_error("The comparison function must be either a function or undefined");
        }
        let mut all = row(vm, t);
        if !matches!(f, Value::Undef) {
            return sorted(vm, all, f);
        }
        all.sort_by(|a, b| match (a, b) {
            (Value::Num(a), Value::Num(b)) => a.total_cmp(b),
            (Value::Big(a), Value::Big(b)) => a.cmp(b),
            _ => core::cmp::Ordering::Equal,
        });
        Ok(all)
    }
    vm.method(common, "toSorted", 1, |vm, a| {
        let t = this_typed(vm, a)?.1;
        let all = in_order(vm, t, &vm.arg(a, 0))?;
        typed_from(vm, t.num, &all)
    });
    vm.method(common, "toReversed", 0, |vm, a| {
        let t = this_typed(vm, a)?.1;
        let mut all = row(vm, t);
        all.reverse();
        typed_from(vm, t.num, &all)
    });
    vm.method(common, "with", 2, |vm, a| {
        let t = this_typed(vm, a)?.1;
        let (at, v) = (vm.arg(a, 0), vm.arg(a, 1));
        let at = vm.to_whole(&at)?;
        let at = if at < 0.0 { at + t.len as f64 } else { at };
        let v = match t.num {
            Num::I64 | Num::U64 => Value::Big(vm.to_big(&v)?),
            _ => Value::Num(vm.to_num(&v)?),
        };
        if at < 0.0 || at >= t.len as f64 {
            return vm.fail(Err::Range, "Invalid typed array index");
        }
        let mut all = row(vm, t);
        all[at as usize] = v;
        typed_from(vm, t.num, &all)
    });
    vm.method(common, "sort", 1, |vm, a| {
        let (this, t) = this_typed(vm, a)?;
        let all = in_order(vm, t, &vm.arg(a, 0))?;
        for (at, v) in all.iter().enumerate() {
            vm.typed_set(t, at, v)?;
        }
        Ok(this)
    });
    let runs: [Native; 11] = [
        |vm, a| typed(vm, a, Num::I8),
        |vm, a| typed(vm, a, Num::U8),
        |vm, a| typed(vm, a, Num::Clamped),
        |vm, a| typed(vm, a, Num::I16),
        |vm, a| typed(vm, a, Num::U16),
        |vm, a| typed(vm, a, Num::I32),
        |vm, a| typed(vm, a, Num::U32),
        |vm, a| typed(vm, a, Num::F32),
        |vm, a| typed(vm, a, Num::F64),
        |vm, a| typed(vm, a, Num::I64),
        |vm, a| typed(vm, a, Num::U64),
    ];
    for ((num, name), run) in NUMS.into_iter().zip(runs) {
        let proto = vm.heap.make(common, Kind::Plain);
        vm.p.typed[num as usize] = proto;
        let f = maker(vm, name, 3, run, proto);
        vm.heap.obj_mut(f).proto = above;
        let key = vm.key("BYTES_PER_ELEMENT");
        let size = Value::Num(num.size() as f64);
        vm.define(f, key, size.clone(), 0);
        vm.define(proto, key, size, 0);
    }
    super::base::species(vm, above);
    vm.method(above, "from", 1, |vm, a| {
        let (this, of, f, me) = (vm.this(a), vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
        if !matches!(f, Value::Undef) && !vm.is_callable(&f) {
            let f = super::base::show(vm, &f);
            return vm.type_error(&format!("{f} is not a function"));
        }
        let goes = vm.get_method(&of, Key::Sym(sym::ITERATOR))?.is_some();
        let mut all = match goes {
            true => gather(vm, &of)?,
            false => super::base::items(vm, &of)?,
        };
        if vm.is_callable(&f) {
            for (at, v) in all.iter_mut().enumerate() {
                *v = vm.call(&f, &me, &[v.clone(), Value::Num(at as f64)])?;
            }
        }
        let all = vm.list(all);
        vm.construct(&this, &[all], &this)
    });
    vm.method(above, "of", 0, |vm, a| {
        let (this, all) = (vm.this(a), vm.args(a, 0));
        let all = vm.list(all);
        vm.construct(&this, &[all], &this)
    });

    let proto = vm.p.view;
    maker(vm, "DataView", 1, view, proto);
    let pairs: [(&str, Native, Native); 10] = [
        (
            "Int8",
            |vm, a| view_at(vm, a, Num::I8, false),
            |vm, a| view_at(vm, a, Num::I8, true),
        ),
        (
            "Uint8",
            |vm, a| view_at(vm, a, Num::U8, false),
            |vm, a| view_at(vm, a, Num::U8, true),
        ),
        (
            "Int16",
            |vm, a| view_at(vm, a, Num::I16, false),
            |vm, a| view_at(vm, a, Num::I16, true),
        ),
        (
            "Uint16",
            |vm, a| view_at(vm, a, Num::U16, false),
            |vm, a| view_at(vm, a, Num::U16, true),
        ),
        (
            "Int32",
            |vm, a| view_at(vm, a, Num::I32, false),
            |vm, a| view_at(vm, a, Num::I32, true),
        ),
        (
            "Uint32",
            |vm, a| view_at(vm, a, Num::U32, false),
            |vm, a| view_at(vm, a, Num::U32, true),
        ),
        (
            "Float32",
            |vm, a| view_at(vm, a, Num::F32, false),
            |vm, a| view_at(vm, a, Num::F32, true),
        ),
        (
            "Float64",
            |vm, a| view_at(vm, a, Num::F64, false),
            |vm, a| view_at(vm, a, Num::F64, true),
        ),
        (
            "BigInt64",
            |vm, a| view_at(vm, a, Num::I64, false),
            |vm, a| view_at(vm, a, Num::I64, true),
        ),
        (
            "BigUint64",
            |vm, a| view_at(vm, a, Num::U64, false),
            |vm, a| view_at(vm, a, Num::U64, true),
        ),
    ];
    for (name, get, set) in pairs {
        vm.method(proto, &format!("get{name}"), 1, get);
        vm.method(proto, &format!("set{name}"), 2, set);
    }
    let getters: [(&str, Native); 3] = [
        ("byteLength", |vm, a| {
            this_view(vm, a, |t| Value::Num(t.len as f64))
        }),
        ("byteOffset", |vm, a| {
            this_view(vm, a, |t| Value::Num(t.from as f64))
        }),
        ("buffer", |vm, a| this_view(vm, a, |t| Value::Obj(t.buffer))),
    ];
    for (name, run) in getters {
        let key = vm.key(name);
        vm.getter(proto, key, name, run);
    }
    tag(vm, proto, "DataView");
}

fn this_view(vm: &mut Vm, a: Args, f: fn(Typed) -> Value) -> Res {
    if let Value::Obj(id) = vm.this(a)
        && let Kind::View(t) = vm.heap.obj(id).kind
    {
        return Ok(f(t));
    }
    vm.type_error("not a DataView")
}

pub fn set_up(vm: &mut Vm) {
    set_up_maps(vm);
    set_up_weak(vm);
    set_up_generators(vm);
    set_up_rows(vm);
}
