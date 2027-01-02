// SPDX-License-Identifier: Apache-2.0
//! What scripts find when they begin: objects, functions, errors, symbols, `Math`,
//! `JSON`, `Reflect` and the functions that belong to nothing. The rest is in files of
//! its own.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::code::Script;
use super::math;
use super::names::{Name, n};
use super::number;
use super::text::Text;
use super::value::{
    ALL, Args, CHANGE, Fault, HIDDEN, Id, Key, Kind, LIST, NONE, Native, Res, Value, WRITE,
};
use super::vm::{ERRORS, Err, Prop, Symbol, Vm, sym};

// ----- what the rest is made with -----

/// Something made with `new`, known to all by its name.
pub fn maker(vm: &mut Vm, name: &str, length: u32, run: Native, proto: Id) -> Id {
    let f = vm.own_with(Text::from(name), length, run, true, Vec::new());
    if proto != NONE {
        vm.define(f, Key::Name(n::prototype), Value::Obj(proto), 0);
        vm.define(proto, Key::Name(n::constructor), Value::Obj(f), HIDDEN);
    }
    let key = vm.key(name);
    vm.define(vm.global, key, Value::Obj(f), HIDDEN);
    f
}

pub fn species(vm: &mut Vm, f: Id) {
    vm.getter(f, Key::Sym(sym::SPECIES), "[Symbol.species]", |vm, a| {
        Ok(vm.this(a))
    });
}

pub fn tag(vm: &mut Vm, proto: Id, name: &str) {
    let name = vm.text(name);
    vm.define(proto, Key::Sym(sym::TO_STRING_TAG), name, CHANGE);
}

/// All that something gives when it is gone through.
pub fn gather(vm: &mut Vm, of: &Value) -> Res<Vec<Value>> {
    let mut all = Vec::new();
    each(vm, of, |vm, v| {
        vm.keep(&v);
        all.push(v);
        Ok(true)
    })?;
    Ok(all)
}

/// Does something with each, until it says `false`.
pub fn each(vm: &mut Vm, of: &Value, mut f: impl FnMut(&mut Vm, Value) -> Res<bool>) -> Res<()> {
    if vm.is_plain_list(of) {
        let mut at = 0;
        while at < vm.length_of(of)? {
            let v = item(vm, of, at)?;
            if !f(vm, v)? {
                return Ok(());
            }
            at += 1;
        }
        return Ok(());
    }
    let found = match of {
        Value::Undef | Value::Null => None,
        of => vm.get_method(of, Key::Sym(sym::ITERATOR))?,
    };
    let Some(begin) = found else {
        let of = show(vm, of);
        return vm.type_error(&format!("{of} is not iterable"));
    };
    let walk = vm.call(&begin, of, &[])?;
    let next = vm.get_name(&walk, n::next)?;
    loop {
        vm.spend()?;
        let step = vm.call(&next, &walk, &[])?;
        if !matches!(step, Value::Obj(_)) {
            let step = show(vm, &step);
            return vm.type_error(&format!("Iterator result {step} is not an object"));
        }
        let done = vm.get_name(&step, n::done)?;
        if vm.truthy(&done) {
            return Ok(());
        }
        let v = vm.get_name(&step, n::value)?;
        let got = f(vm, v);
        if !matches!(got, Ok(true)) {
            if let Ok(Some(end)) = vm.get_method(&walk, Key::Name(n::kw_return)) {
                let ended = vm.call(&end, &walk, &[]);
                if got.is_ok() {
                    ended?;
                }
            }
            return got.map(|_| ());
        }
    }
}

/// One of what is like a list.
pub fn item(vm: &mut Vm, of: &Value, at: usize) -> Res {
    if let Value::Obj(id) = of
        && let Kind::List(all) = &vm.heap.obj(*id).kind
        && let Some(v) = all.get(at)
        && !matches!(v, Value::Hole)
    {
        return Ok(v.clone());
    }
    let key = vm.to_key(&Value::Num(at as f64))?;
    vm.get(of, key)
}

/// All of what is like a list.
/// More than this in one list is not for a page to have.
const MOST_ITEMS: usize = 1 << 26;

pub fn items(vm: &mut Vm, of: &Value) -> Res<Vec<Value>> {
    if !matches!(of, Value::Obj(_)) {
        return vm.type_error("CreateListFromArrayLike called on non-object");
    }
    let len = vm.length_of(of)?;
    if len > MOST_ITEMS {
        return vm.fail(Err::Range, "Invalid array length");
    }
    (0..len).map(|at| item(vm, of, at)).collect()
}

/// A value in a few words, as errors speak of it.
pub fn show(vm: &mut Vm, v: &Value) -> String {
    match v {
        Value::Str(text) => format!("\"{}\"", text.read()),
        Value::Sym(s) => vm.show_sym(*s),
        Value::Obj(_) => kind_words(vm, v),
        v => vm.to_string(v).unwrap_or_default(),
    }
}

/// `#<Name>` for an object, by what made it; nothing of the script's is run.
pub fn kind_words(vm: &mut Vm, v: &Value) -> String {
    let Value::Obj(id) = v else {
        return show_plain(vm, v);
    };
    match &vm.heap.obj(*id).kind {
        Kind::List(_) => return "[object Array]".to_string(),
        Kind::Closure(c) => {
            let (from, to) = c.code.src;
            let text = &c.code.script.text;
            let text = text.get(from as usize..to as usize).unwrap_or("function");
            return text.chars().take(80).collect();
        }
        Kind::Error => return vm.name_error(*id),
        _ => {}
    }
    format!("#<{}>", made_name(vm, *id))
}

fn show_plain(vm: &mut Vm, v: &Value) -> String {
    match v {
        Value::Str(text) => format!("\"{}\"", text.read()),
        v => vm.to_string(v).unwrap_or_default(),
    }
}

/// The name of what made an object, or `Object`.
fn made_name(vm: &Vm, id: Id) -> String {
    let mut at = id;
    while at != NONE {
        let props = &vm.heap.obj(at).props;
        if let Some(slot) = props.get(Key::Name(n::constructor))
            && let Value::Obj(f) = slot.value
        {
            let f = vm.heap.obj(f);
            if let Some(slot) = f.props.get(Key::Name(n::name))
                && let Value::Str(name) = &slot.value
                && !name.is_empty()
            {
                return name.read();
            }
            if let Kind::Closure(c) = &f.kind {
                return vm.names.text(c.code.name).read();
            }
        }
        at = vm.heap.obj(at).proto;
    }
    "Object".to_string()
}

/// A value as `console` shows it.
pub fn inspect(vm: &mut Vm, v: &Value, depth: u32) -> String {
    let Value::Obj(id) = v else {
        return match v {
            Value::Str(text) if depth > 0 => format!("'{}'", text.read()),
            Value::Str(text) => text.read(),
            Value::Sym(s) => vm.show_sym(*s),
            Value::Num(v) if *v == 0.0 && v.is_sign_negative() => "-0".to_string(),
            Value::Big(b) => format!("{b}n"),
            v => vm.to_string(v).unwrap_or_default(),
        };
    };
    let id = *id;
    let name = made_name(vm, id);
    let mut parts: Vec<String> = Vec::new();
    let mut ends = ("{ ", " }");
    let mut before = String::new();
    match &vm.heap.obj(id).kind {
        Kind::Error => return vm.words(v),
        Kind::Closure(_) | Kind::Own(_) | Kind::Bound(_) => {
            let name = vm.get_name(v, n::name).and_then(|v| vm.to_string(&v));
            return match name.unwrap_or_default().as_str() {
                "" => "[Function (anonymous)]".to_string(),
                name => format!("[Function: {name}]"),
            };
        }
        Kind::Regex(p) => return format!("/{}/{}", p.source.read(), p.flags.read()),
        Kind::Date(_) => {
            return super::lib_date::iso(vm, v).unwrap_or_else(|| "Invalid Date".to_string());
        }
        _ if depth > 2 => return format!("[{name}]"),
        Kind::List(all) => {
            ends = ("[ ", " ]");
            let all: Vec<Value> = all.iter().take(100).cloned().collect();
            for v in &all {
                parts.push(match v {
                    Value::Hole => "<empty>".to_string(),
                    v => inspect(vm, v, depth + 1),
                });
            }
        }
        Kind::Map(e) => {
            before = format!("Map({}) ", e.live);
            let all: Vec<(Value, Value)> = e.all.iter().flatten().take(100).cloned().collect();
            for (k, v) in all {
                let k = inspect(vm, &k, depth + 1);
                parts.push(format!("{k} => {}", inspect(vm, &v, depth + 1)));
            }
        }
        Kind::Set(e) => {
            before = format!("Set({}) ", e.live);
            let all: Vec<(Value, Value)> = e.all.iter().flatten().take(100).cloned().collect();
            for (k, _) in all {
                parts.push(inspect(vm, &k, depth + 1));
            }
        }
        _ if name != "Object" => before = format!("{name} "),
        _ => {}
    }
    let keys = vm.seen_keys(id).unwrap_or_default();
    let listed = matches!(vm.heap.obj(id).kind, Kind::List(_));
    for key in keys.into_iter().take(100) {
        if listed && matches!(key, Key::Index(_)) {
            continue;
        }
        let value = match vm.own_prop(id, key) {
            Ok(Some(prop)) => match prop.value {
                Value::Pair(_) => "[Getter/Setter]".to_string(),
                v => inspect(vm, &v, depth + 1),
            },
            _ => continue,
        };
        parts.push(format!("{}: {value}", vm.show_key(key)));
    }
    if parts.is_empty() {
        return format!("{before}{}{}", ends.0.trim(), ends.1.trim());
    }
    format!("{before}{}{}{}", ends.0, parts.join(", "), ends.1)
}

// ----- objects -----

/// A property as `getOwnPropertyDescriptor` tells of it.
pub fn describe(vm: &mut Vm, prop: &Prop) -> Value {
    let id = vm.object();
    match &prop.value {
        Value::Pair(pair) => {
            vm.put(id, n::get, pair.0.clone());
            vm.put(id, n::set, pair.1.clone());
        }
        v => {
            vm.put(id, n::value, v.clone());
            vm.put(id, n::writable, Value::Bool(prop.flags & WRITE != 0));
        }
    }
    vm.put(id, n::enumerable, Value::Bool(prop.flags & LIST != 0));
    vm.put(id, n::configurable, Value::Bool(prop.flags & CHANGE != 0));
    Value::Obj(id)
}

/// Reads what a property is to be, on top of what it was.
pub fn read_descriptor(vm: &mut Vm, of: &Value, was: Option<Prop>) -> Res<Prop> {
    let Value::Obj(id) = *of else {
        let of = show(vm, of);
        return vm.type_error(&format!("Property description must be an object: {of}"));
    };
    let mut prop = was.unwrap_or(Prop {
        value: Value::Undef,
        flags: 0,
    });
    for (name, flag) in [
        (n::enumerable, LIST),
        (n::configurable, CHANGE),
        (n::writable, WRITE),
    ] {
        if vm.has(id, Key::Name(name))? {
            let v = vm.get_name(of, name)?;
            match vm.truthy(&v) {
                true => prop.flags |= flag,
                false => prop.flags &= !flag,
            }
        }
    }
    let (get, set) = (
        vm.has(id, Key::Name(n::get))?,
        vm.has(id, Key::Name(n::set))?,
    );
    if get || set {
        if vm.has(id, Key::Name(n::value))? || vm.has(id, Key::Name(n::writable))? {
            return vm.type_error(
                "Invalid property descriptor. Cannot both specify accessors and a value or writable attribute",
            );
        }
        let (mut a, mut b) = match &prop.value {
            Value::Pair(p) => (p.0.clone(), p.1.clone()),
            _ => (Value::Undef, Value::Undef),
        };
        for (has, name, to) in [(get, n::get, &mut a), (set, n::set, &mut b)] {
            if has {
                *to = vm.get_name(of, name)?;
                if !matches!(to, Value::Undef) && !vm.is_callable(to) {
                    let to = show(vm, to);
                    return vm.type_error(&format!("Getter must be a function: {to}"));
                }
            }
        }
        prop.value = Value::Pair(Rc::new((a, b)));
        prop.flags &= !WRITE;
    } else if vm.has(id, Key::Name(n::value))? {
        prop.value = vm.get_name(of, n::value)?;
    } else if vm.has(id, Key::Name(n::writable))? && matches!(prop.value, Value::Pair(_)) {
        prop.value = Value::Undef;
    }
    Ok(prop)
}

/// Whether the property could be made so.
fn define_by(vm: &mut Vm, id: Id, key: Key, what: &Value) -> Res<bool> {
    if let Kind::Proxy(..) = vm.heap.obj(id).kind {
        let prop = read_descriptor(vm, what, None)?;
        return super::proxy::define_prop(vm, id, key, &prop);
    }
    let was = vm.own_prop(id, key)?;
    let prop = read_descriptor(vm, what, was.clone())?;
    match was {
        None if !vm.heap.obj(id).open => return Ok(false),
        Some(was) if was.flags & CHANGE == 0 => {
            let same = match (&was.value, &prop.value) {
                (Value::Pair(a), Value::Pair(b)) => {
                    vm.same_value(&a.0, &b.0) && vm.same_value(&a.1, &b.1)
                }
                (a, b) => vm.same_value(a, b),
            };
            let grows = prop.flags & !was.flags != 0 || (prop.flags ^ was.flags) & LIST != 0;
            if grows || (!same && was.flags & WRITE == 0) {
                return Ok(false);
            }
        }
        _ => {}
    }
    if let (Kind::List(_), Key::Name(n::length)) = (&vm.heap.obj(id).kind, key) {
        let len = vm.to_length_of_list(&prop.value)?;
        vm.set_length(id, len);
        return Ok(true);
    }
    vm.define(id, key, prop.value, prop.flags);
    Ok(true)
}

fn define_or_throw(vm: &mut Vm, id: Id, key: Key, what: &Value) -> Res<()> {
    if define_by(vm, id, key, what)? {
        return Ok(());
    }
    let name = vm.show_key(key);
    match vm.own_prop(id, key)? {
        Some(_) => vm.type_error(&format!("Cannot redefine property: {name}")),
        None => vm.type_error(&format!(
            "Cannot define property {name}, object is not extensible"
        )),
    }
}

fn object_maker(vm: &mut Vm, a: Args) -> Res {
    let own = matches!(vm.new_target, Value::Undef);
    if !own {
        let proto = vm.new_proto(vm.p.object)?;
        if proto != vm.p.object {
            return Ok(Value::Obj(vm.make(proto, Kind::Plain)));
        }
    }
    match vm.arg(a, 0) {
        Value::Undef | Value::Null => Ok(Value::Obj(vm.object())),
        v => vm.to_obj(&v).map(Value::Obj),
    }
}

fn need_obj(vm: &mut Vm, a: Args, what: &str) -> Res<Id> {
    match vm.arg(a, 0) {
        Value::Obj(id) => Ok(id),
        _ => vm.type_error(&format!("{what} called on non-object")),
    }
}

fn keys(vm: &mut Vm, a: Args) -> Res {
    let v = vm.arg(a, 0);
    let id = vm.to_obj(&v)?;
    let keys = vm.seen_keys(id)?;
    let keys = keys.into_iter().map(|k| vm.key_value(k)).collect();
    Ok(vm.list(keys))
}

fn values(vm: &mut Vm, a: Args) -> Res {
    let v = vm.arg(a, 0);
    let id = vm.to_obj(&v)?;
    let mut all = Vec::new();
    for key in vm.seen_keys(id)? {
        let v = vm.get_on(id, key, &v)?;
        vm.keep(&v);
        all.push(v);
    }
    Ok(vm.list(all))
}

fn entries(vm: &mut Vm, a: Args) -> Res {
    let v = vm.arg(a, 0);
    let id = vm.to_obj(&v)?;
    let mut all = Vec::new();
    for key in vm.seen_keys(id)? {
        let v = vm.get_on(id, key, &v)?;
        let key = vm.key_value(key);
        all.push(vm.list(Vec::from([key, v])));
    }
    Ok(vm.list(all))
}

fn assign(vm: &mut Vm, a: Args) -> Res {
    let to = vm.arg(a, 0);
    let to = Value::Obj(vm.to_obj(&to)?);
    for from in vm.args(a, 1) {
        if let Value::Undef | Value::Null = from {
            continue;
        }
        let id = vm.to_obj(&from)?;
        for key in vm.own_keys(id)? {
            if vm.own_prop(id, key)?.is_some_and(|p| p.flags & LIST != 0) {
                let v = vm.get(&from, key)?;
                vm.set(&to, key, &v, true)?;
            }
        }
    }
    Ok(to)
}

/// 0: no more properties; 1: none is taken away; 2: none is changed.
fn lock(vm: &mut Vm, id: Id, how: u8) -> Res<()> {
    if let Kind::Proxy(to, _) = vm.heap.obj(id).kind {
        return match to {
            NONE => Ok(()),
            to => lock(vm, to, how),
        };
    }
    vm.ripen(id, Key::Gone);
    let obj = vm.heap.obj_mut(id);
    obj.open = false;
    if how == 0 {
        return Ok(());
    }
    for slot in &mut obj.props.slots {
        slot.flags &= !CHANGE;
        if how == 2 && !matches!(slot.value, Value::Pair(_)) {
            slot.flags &= !WRITE;
        }
    }
    if how == 2 && matches!(obj.kind, Kind::List(_)) {
        // A mark that its items are not to be changed either.
        obj.props.set(Key::Name(n::kw_last), Value::Undef, 0);
    }
    Ok(())
}

fn is_locked(vm: &mut Vm, id: Id, how: u8) -> Res<bool> {
    if vm.heap.obj(id).open {
        return Ok(false);
    }
    for key in vm.own_keys(id)? {
        if let Some(prop) = vm.own_prop(id, key)? {
            let list_length =
                matches!(vm.heap.obj(id).kind, Kind::List(_)) && key == Key::Name(n::length);
            if (prop.flags & CHANGE != 0 && !list_length)
                || (how == 2 && prop.flags & WRITE != 0 && !matches!(prop.value, Value::Pair(_)))
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn locked(vm: &mut Vm, a: Args, how: u8) -> Res {
    let v = vm.arg(a, 0);
    if let Value::Obj(id) = v {
        lock(vm, id, how)?;
    }
    Ok(v)
}

fn ask_locked(vm: &mut Vm, a: Args, how: u8) -> Res {
    match vm.arg(a, 0) {
        Value::Obj(id) => Ok(Value::Bool(is_locked(vm, id, how)?)),
        _ => Ok(Value::Bool(true)),
    }
}

fn proto_value(id: Id) -> Value {
    match id {
        NONE => Value::Null,
        id => Value::Obj(id),
    }
}

fn set_proto(vm: &mut Vm, id: Id, proto: &Value) -> Res<bool> {
    if let Kind::Proxy(to, _) = vm.heap.obj(id).kind {
        return set_proto(vm, to, proto);
    }
    let proto = match proto {
        Value::Obj(p) => *p,
        Value::Null => NONE,
        _ => return vm.type_error("Object prototype may only be an Object or null"),
    };
    if vm.heap.obj(id).proto == proto {
        return Ok(true);
    }
    if !vm.heap.obj(id).open {
        return Ok(false);
    }
    let mut at = proto;
    while at != NONE {
        if at == id {
            return vm.type_error("Cyclic __proto__ value");
        }
        at = vm.heap.obj(at).proto;
    }
    vm.heap.obj_mut(id).proto = proto;
    Ok(true)
}

fn define_all(vm: &mut Vm, id: Id, all: &Value) -> Res<()> {
    let from = vm.to_obj(all)?;
    for key in vm.own_keys(from)? {
        if vm.own_prop(from, key)?.is_some_and(|p| p.flags & LIST != 0) {
            let what = vm.get(all, key)?;
            define_or_throw(vm, id, key, &what)?;
        }
    }
    Ok(())
}

fn object_text(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let mut name = match &this {
        Value::Undef => return Ok(vm.text("[object Undefined]")),
        Value::Null => return Ok(vm.text("[object Null]")),
        v if vm.is_list(v) => "Array",
        v if vm.is_callable(v) => "Function",
        Value::Obj(id) => match &vm.heap.obj(*id).kind {
            Kind::Error => "Error",
            Kind::Bool(_) => "Boolean",
            Kind::Num(_) => "Number",
            Kind::Text(_) => "String",
            Kind::Date(_) => "Date",
            Kind::Regex(_) => "RegExp",
            Kind::Arguments(_) => "Arguments",
            _ => "Object",
        },
        Value::Str(_) => "String",
        Value::Num(_) => "Number",
        Value::Bool(_) => "Boolean",
        _ => "Object",
    }
    .to_string();
    if let Value::Str(tag) = vm.get(&this, Key::Sym(sym::TO_STRING_TAG))? {
        name = tag.read();
    }
    Ok(vm.text(&format!("[object {name}]")))
}

fn group(vm: &mut Vm, a: Args) -> Res {
    let (of, f) = (vm.arg(a, 0), vm.arg(a, 1));
    let to = vm.make(NONE, Kind::Plain);
    let mut at = 0.0;
    each(vm, &of, |vm, v| {
        let key = vm.call(&f, &Value::Undef, &[v.clone(), Value::Num(at)])?;
        at += 1.0;
        let key = vm.to_key(&key)?;
        let list = match vm.own_prop(to, key)? {
            Some(prop) => prop.value,
            None => {
                let list = vm.list(Vec::new());
                vm.define(to, key, list.clone(), ALL);
                list
            }
        };
        if let Value::Obj(id) = list
            && let Kind::List(all) = &mut vm.heap.obj_mut(id).kind
        {
            all.push(v);
        }
        Ok(true)
    })?;
    Ok(Value::Obj(to))
}

fn set_up_objects(vm: &mut Vm) {
    let proto = vm.p.object;
    let f = maker(vm, "Object", 1, object_maker, proto);
    vm.method(f, "keys", 1, keys);
    vm.method(f, "values", 1, values);
    vm.method(f, "entries", 1, entries);
    vm.method(f, "assign", 2, assign);
    vm.method(f, "groupBy", 2, group);
    vm.method(f, "fromEntries", 1, |vm, a| {
        let to = vm.object();
        let of = vm.arg(a, 0);
        each(vm, &of, |vm, pair| {
            if !matches!(pair, Value::Obj(_)) {
                let pair = show(vm, &pair);
                return vm.type_error(&format!("Iterator value {pair} is not an entry object"));
            }
            let key = item(vm, &pair, 0)?;
            let v = item(vm, &pair, 1)?;
            let key = vm.to_key(&key)?;
            vm.define(to, key, v, ALL);
            Ok(true)
        })?;
        Ok(Value::Obj(to))
    });
    vm.method(f, "create", 2, |vm, a| {
        let proto = match vm.arg(a, 0) {
            Value::Obj(id) => id,
            Value::Null => NONE,
            v => {
                let v = show(vm, &v);
                return vm.type_error(&format!(
                    "Object prototype may only be an Object or null: {v}"
                ));
            }
        };
        let id = vm.make(proto, Kind::Plain);
        match vm.arg(a, 1) {
            Value::Undef => {}
            all => define_all(vm, id, &all)?,
        }
        Ok(Value::Obj(id))
    });
    vm.method(f, "defineProperty", 3, |vm, a| {
        let id = need_obj(vm, a, "Object.defineProperty")?;
        let (key, what) = (vm.arg(a, 1), vm.arg(a, 2));
        let key = vm.to_key(&key)?;
        define_or_throw(vm, id, key, &what)?;
        Ok(Value::Obj(id))
    });
    vm.method(f, "defineProperties", 2, |vm, a| {
        let id = need_obj(vm, a, "Object.defineProperties")?;
        let all = vm.arg(a, 1);
        define_all(vm, id, &all)?;
        Ok(Value::Obj(id))
    });
    vm.method(f, "getOwnPropertyDescriptor", 2, |vm, a| {
        let (v, key) = (vm.arg(a, 0), vm.arg(a, 1));
        let id = vm.to_obj(&v)?;
        let key = vm.to_key(&key)?;
        Ok(match vm.own_prop(id, key)? {
            Some(prop) => describe(vm, &prop),
            None => Value::Undef,
        })
    });
    vm.method(f, "getOwnPropertyDescriptors", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let id = vm.to_obj(&v)?;
        let to = vm.object();
        for key in vm.own_keys(id)? {
            if let Some(prop) = vm.own_prop(id, key)? {
                let what = describe(vm, &prop);
                vm.define(to, key, what, ALL);
            }
        }
        Ok(Value::Obj(to))
    });
    vm.method(f, "getOwnPropertyNames", 1, |vm, a| own_names(vm, a, false));
    vm.method(f, "getOwnPropertySymbols", 1, |vm, a| {
        own_names(vm, a, true)
    });
    vm.method(f, "getPrototypeOf", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let id = vm.to_obj(&v)?;
        vm.proto(id).map(proto_value)
    });
    vm.method(f, "setPrototypeOf", 2, |vm, a| {
        let (v, proto) = (vm.arg(a, 0), vm.arg(a, 1));
        if let Value::Obj(id) = v
            && !set_proto(vm, id, &proto)?
        {
            return vm.type_error("#<Object> is not extensible");
        }
        Ok(v)
    });
    vm.method(f, "is", 2, |vm, a| {
        Ok(Value::Bool(vm.same_value(&vm.arg(a, 0), &vm.arg(a, 1))))
    });
    vm.method(f, "hasOwn", 2, |vm, a| {
        let (v, key) = (vm.arg(a, 0), vm.arg(a, 1));
        let id = vm.to_obj(&v)?;
        let key = vm.to_key(&key)?;
        Ok(Value::Bool(vm.own_prop(id, key)?.is_some()))
    });
    vm.method(f, "preventExtensions", 1, |vm, a| locked(vm, a, 0));
    vm.method(f, "seal", 1, |vm, a| locked(vm, a, 1));
    vm.method(f, "freeze", 1, |vm, a| locked(vm, a, 2));
    vm.method(f, "isSealed", 1, |vm, a| ask_locked(vm, a, 1));
    vm.method(f, "isFrozen", 1, |vm, a| ask_locked(vm, a, 2));
    vm.method(f, "isExtensible", 1, |vm, a| {
        Ok(Value::Bool(match vm.arg(a, 0) {
            Value::Obj(id) => vm.heap.obj(id).open,
            _ => false,
        }))
    });

    vm.method(proto, "toString", 0, object_text);
    vm.method(proto, "toLocaleString", 0, |vm, a| {
        let this = vm.this(a);
        let f = vm.get_name(&this, n::to_string)?;
        vm.call(&f, &this, &[])
    });
    vm.method(proto, "valueOf", 0, |vm, a| {
        let this = vm.this(a);
        vm.to_obj(&this).map(Value::Obj)
    });
    vm.method(proto, "hasOwnProperty", 1, |vm, a| {
        let (this, key) = (vm.this(a), vm.arg(a, 0));
        let key = vm.to_key(&key)?;
        let id = vm.to_obj(&this)?;
        Ok(Value::Bool(vm.own_prop(id, key)?.is_some()))
    });
    vm.method(proto, "propertyIsEnumerable", 1, |vm, a| {
        let (this, key) = (vm.this(a), vm.arg(a, 0));
        let key = vm.to_key(&key)?;
        let id = vm.to_obj(&this)?;
        Ok(Value::Bool(
            vm.own_prop(id, key)?.is_some_and(|p| p.flags & LIST != 0),
        ))
    });
    vm.method(proto, "isPrototypeOf", 1, |vm, a| {
        let (Value::Obj(this), Value::Obj(mut at)) = (vm.this(a), vm.arg(a, 0)) else {
            return Ok(Value::Bool(false));
        };
        loop {
            at = vm.proto(at)?;
            if at == NONE || at == this {
                return Ok(Value::Bool(at == this));
            }
        }
    });
    for (name, get) in [("__defineGetter__", true), ("__defineSetter__", false)] {
        let run: Native = match get {
            true => |vm, a| half(vm, a, true),
            false => |vm, a| half(vm, a, false),
        };
        vm.method(proto, name, 2, run);
    }
    for (name, get) in [("__lookupGetter__", true), ("__lookupSetter__", false)] {
        let run: Native = match get {
            true => |vm, a| look_up(vm, a, true),
            false => |vm, a| look_up(vm, a, false),
        };
        vm.method(proto, name, 1, run);
    }
    let get = vm.own("get __proto__", 0, |vm, a| {
        let this = vm.this(a);
        let id = vm.to_obj(&this)?;
        vm.proto(id).map(proto_value)
    });
    let set = vm.own("set __proto__", 1, |vm, a| {
        let (this, proto) = (vm.this(a), vm.arg(a, 0));
        if let (Value::Obj(id), Value::Obj(_) | Value::Null) = (this, &proto) {
            set_proto(vm, id, &proto)?;
        }
        Ok(Value::Undef)
    });
    let pair = Value::Pair(Rc::new((Value::Obj(get), Value::Obj(set))));
    vm.define(proto, Key::Name(n::proto), pair, CHANGE);
}

fn look_up(vm: &mut Vm, a: Args, get: bool) -> Res {
    let (this, key) = (vm.this(a), vm.arg(a, 0));
    let (mut at, key) = (vm.to_obj(&this)?, vm.to_key(&key)?);
    while at != NONE {
        if let Some(prop) = vm.own_prop(at, key)? {
            return Ok(match prop.value {
                Value::Pair(p) if get => p.0.clone(),
                Value::Pair(p) => p.1.clone(),
                _ => Value::Undef,
            });
        }
        at = vm.proto(at)?;
    }
    Ok(Value::Undef)
}

fn half(vm: &mut Vm, a: Args, get: bool) -> Res {
    let (this, key, f) = (vm.this(a), vm.arg(a, 0), vm.arg(a, 1));
    let (id, key) = (vm.to_obj(&this)?, vm.to_key(&key)?);
    let (x, y) = match vm.own_prop(id, key)?.map(|p| p.value) {
        Some(Value::Pair(p)) => (p.0.clone(), p.1.clone()),
        _ => (Value::Undef, Value::Undef),
    };
    let pair = if get { (f, y) } else { (x, f) };
    vm.define(id, key, Value::Pair(Rc::new(pair)), LIST | CHANGE);
    Ok(Value::Undef)
}

fn own_names(vm: &mut Vm, a: Args, syms: bool) -> Res {
    let v = vm.arg(a, 0);
    let id = vm.to_obj(&v)?;
    let keys = vm.own_keys(id)?;
    let wanted = keys
        .into_iter()
        .filter(|k| matches!(k, Key::Sym(_)) == syms);
    let all = wanted.map(|k| vm.key_value(k)).collect();
    Ok(vm.list(all))
}

// ----- functions -----

/// Makes a script ready and gives it as a function.
pub fn function_of(vm: &mut Vm, src: &str, name: Name) -> Res {
    let script = Rc::new(Script {
        text: src.to_string(),
        url: Text::from("anonymous"),
    });
    let made = super::parse::parse(src, &mut vm.names, false).and_then(|f| {
        super::compile::compile(&f, &mut vm.names, script.clone(), &mut vm.template_count)
    });
    let code = match made {
        Ok(code) => code,
        Err(wrong) => return vm.syntax(&script, &wrong),
    };
    let f = vm.whole(code, Rc::from([]));
    let got = vm.call(&f, &Value::Undef, &[])?;
    vm.name_by(&got, Key::Name(name), "");
    Ok(got)
}

fn function_from(vm: &mut Vm, a: Args, kind: &str) -> Res {
    let args = vm.args(a, 0);
    let mut texts = Vec::new();
    for v in &args {
        texts.push(vm.to_string(v)?);
    }
    let body = texts.pop().unwrap_or_default();
    let src = format!("({kind} anonymous({}\n) {{\n{body}\n}})", texts.join(","));
    function_of(vm, &src, n::anonymous)
}

fn function_text(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let Value::Obj(id) = this else {
        return vm.type_error("Function.prototype.toString requires that 'this' be a Function");
    };
    let text = match &vm.heap.obj(id).kind {
        Kind::Closure(c) => {
            let (from, to) = c.code.src;
            c.code
                .script
                .text
                .get(from as usize..to as usize)
                .unwrap_or("")
                .to_string()
        }
        Kind::Own(_) | Kind::Bound(_) | Kind::Proxy(..) => {
            let name = match vm.own_prop(id, Key::Name(n::name))? {
                Some(Prop {
                    value: Value::Str(name),
                    ..
                }) => name.read(),
                _ => String::new(),
            };
            format!("function {name}() {{ [native code] }}")
        }
        _ => {
            return vm.type_error("Function.prototype.toString requires that 'this' be a Function");
        }
    };
    Ok(vm.text(&text))
}

fn bind(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    if !vm.is_callable(&this) {
        return vm.type_error("Bind must be called on a function");
    }
    let (to, first) = (vm.arg(a, 0), vm.args(a, 1));
    let name = vm.get_name(&this, n::name)?;
    let name = match name {
        Value::Str(name) => name.read(),
        _ => String::new(),
    };
    let length = vm.get_name(&this, n::length)?;
    let length = vm.to_num(&length)? - first.len() as f64;
    let proto = match &this {
        Value::Obj(id) => vm.heap.obj(*id).proto,
        _ => vm.p.function,
    };
    let id = vm.make(
        proto,
        Kind::Bound(alloc::boxed::Box::new((this, to, first))),
    );
    let name = vm.text(&format!("bound {name}"));
    let props = &mut vm.heap.obj_mut(id).props;
    props.add(Key::Name(n::length), Value::Num(length.max(0.0)), CHANGE);
    props.add(Key::Name(n::name), name, CHANGE);
    Ok(Value::Obj(id))
}

fn set_up_functions(vm: &mut Vm) {
    let proto = vm.p.function;
    maker(
        vm,
        "Function",
        1,
        |vm, a| function_from(vm, a, "function"),
        proto,
    );
    vm.method(proto, "call", 1, |vm, a| {
        let (this, to, args) = (vm.this(a), vm.arg(a, 0), vm.args(a, 1));
        vm.call(&this, &to, &args)
    });
    vm.method(proto, "apply", 2, |vm, a| {
        let (this, to) = (vm.this(a), vm.arg(a, 0));
        let args = match vm.arg(a, 1) {
            Value::Undef | Value::Null => Vec::new(),
            v => items(vm, &v)?,
        };
        vm.call(&this, &to, &args)
    });
    vm.method(proto, "bind", 1, bind);
    vm.method(proto, "toString", 0, function_text);
    let f = vm.method_sym(
        proto,
        sym::HAS_INSTANCE,
        "[Symbol.hasInstance]",
        1,
        |vm, a| {
            let (this, v) = (vm.this(a), vm.arg(a, 0));
            match this {
                Value::Obj(f) if vm.is_callable(&this) => Ok(Value::Bool(vm.is_made_by(&v, f)?)),
                _ => Ok(Value::Bool(false)),
            }
        },
    );
    vm.p.has_instance = f;
    // The sorts that have no name of their own to be found by.
    for (which, name, kind) in [
        (vm.p.async_function, "AsyncFunction", 0),
        (vm.p.generator_function, "GeneratorFunction", 1),
        (vm.p.async_generator_function, "AsyncGeneratorFunction", 2),
    ] {
        let run: Native = match kind {
            0 => |vm, a| function_from(vm, a, "async function"),
            1 => |vm, a| function_from(vm, a, "function*"),
            _ => |vm, a| function_from(vm, a, "async function*"),
        };
        let f = vm.own_with(Text::from(name), 1, run, true, Vec::new());
        vm.define(f, Key::Name(n::prototype), Value::Obj(which), 0);
        vm.define(which, Key::Name(n::constructor), Value::Obj(f), CHANGE);
        tag(vm, which, name);
    }
}

// ----- errors, symbols, true and false -----

fn error_of(vm: &mut Vm, a: Args, which: Err) -> Res {
    let proto = vm.new_proto(vm.p.errors[which as usize])?;
    let id = vm.make(proto, Kind::Error);
    let at = usize::from(which == Err::Aggregate);
    match vm.arg(a, at) {
        Value::Undef => {}
        v => {
            let text = vm.to_text(&v)?;
            vm.define(id, Key::Name(n::message), Value::Str(text), HIDDEN);
        }
    }
    if let Value::Obj(more) = vm.arg(a, at + 1)
        && vm.has(more, Key::Name(n::cause))?
    {
        let cause = vm.get_name(&Value::Obj(more), n::cause)?;
        vm.define(id, Key::Name(n::cause), cause, HIDDEN);
    }
    if which == Err::Aggregate {
        let of = vm.arg(a, 0);
        let all = gather(vm, &of)?;
        let all = vm.list(all);
        vm.define(id, Key::Name(n::errors), all, HIDDEN);
    }
    vm.add_stack(id);
    // A class of the script's has its own name in what is said.
    if let Value::Obj(f) = vm.new_target
        && let Kind::Closure(c) = &vm.heap.obj(f).kind
    {
        let name = vm.names.text(c.code.name).read();
        let stack = vm.heap.obj(id).props.get(Key::Name(n::stack));
        if let Some(Value::Str(stack)) = stack.map(|s| s.value.clone())
            && let Some((_, rest)) = stack.read().split_once(':')
            && vm.name_error(id).starts_with("Error")
            && !name.is_empty()
        {
            let text = vm.text(&format!("{name}:{rest}"));
            vm.define(id, Key::Name(n::stack), text, HIDDEN);
        }
    }
    Ok(Value::Obj(id))
}

fn error_text(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let name = match vm.get_name(&this, n::name)? {
        Value::Undef => "Error".to_string(),
        v => vm.to_string(&v)?,
    };
    let message = match vm.get_name(&this, n::message)? {
        Value::Undef => String::new(),
        v => vm.to_string(&v)?,
    };
    Ok(vm.text(&match (name.is_empty(), message.is_empty()) {
        (true, _) => message,
        (_, true) => name,
        _ => format!("{name}: {message}"),
    }))
}

fn set_up_errors(vm: &mut Vm) {
    let runs: [Native; 8] = [
        |vm, a| error_of(vm, a, Err::Error),
        |vm, a| error_of(vm, a, Err::Type),
        |vm, a| error_of(vm, a, Err::Range),
        |vm, a| error_of(vm, a, Err::Syntax),
        |vm, a| error_of(vm, a, Err::Reference),
        |vm, a| error_of(vm, a, Err::Eval),
        |vm, a| error_of(vm, a, Err::Uri),
        |vm, a| error_of(vm, a, Err::Aggregate),
    ];
    let mut first = NONE;
    for ((which, name), run) in ERRORS.into_iter().zip(runs) {
        let proto = vm.p.errors[which as usize];
        let length = if which == Err::Aggregate { 2 } else { 1 };
        let f = maker(vm, name, length, run, proto);
        let text = vm.text(name);
        vm.define(proto, Key::Name(n::name), text, HIDDEN);
        let empty = vm.text("");
        vm.define(proto, Key::Name(n::message), empty, HIDDEN);
        if which == Err::Error {
            first = f;
            vm.method(proto, "toString", 0, error_text);
            vm.method(f, "captureStackTrace", 1, |vm, a| {
                if let Value::Obj(id) = vm.arg(a, 0) {
                    vm.add_stack(id);
                }
                Ok(Value::Undef)
            });
        } else {
            vm.heap.obj_mut(f).proto = first;
        }
    }
}

fn this_sym(vm: &mut Vm, a: Args) -> Res<u32> {
    match vm.this(a) {
        Value::Sym(s) => return Ok(s),
        Value::Obj(id) => {
            if let Kind::Sym(s) = vm.heap.obj(id).kind {
                return Ok(s);
            }
        }
        _ => {}
    }
    vm.type_error("not a symbol")
}

fn set_up_symbols(vm: &mut Vm) {
    let proto = vm.p.sym;
    let f = maker(
        vm,
        "Symbol",
        0,
        |vm, a| {
            if !matches!(vm.new_target, Value::Undef) {
                return vm.type_error("Symbol is not a constructor");
            }
            let text = match vm.arg(a, 0) {
                Value::Undef => None,
                v => Some(vm.to_text(&v)?),
            };
            vm.syms.push(Symbol {
                text,
                private: false,
            });
            Ok(Value::Sym(vm.syms.len() as u32 - 1))
        },
        proto,
    );
    for (at, name) in sym::NAMES.into_iter().enumerate() {
        let key = vm.key(name);
        vm.define(f, key, Value::Sym(at as u32), 0);
    }
    vm.method(f, "for", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let text = vm.to_text(&v)?;
        if let Some(s) = vm.shared_syms.iter().find(|s| s.0 == text) {
            return Ok(Value::Sym(s.1));
        }
        vm.syms.push(Symbol {
            text: Some(text.clone()),
            private: false,
        });
        let s = vm.syms.len() as u32 - 1;
        vm.shared_syms.push((text, s));
        Ok(Value::Sym(s))
    });
    vm.method(f, "keyFor", 1, |vm, a| {
        let Value::Sym(s) = vm.arg(a, 0) else {
            return vm.type_error("not a symbol");
        };
        let found = vm.shared_syms.iter().find(|x| x.1 == s);
        Ok(found.map_or(Value::Undef, |x| Value::Str(x.0.clone())))
    });
    vm.method(proto, "toString", 0, |vm, a| {
        let s = this_sym(vm, a)?;
        let text = vm.show_sym(s);
        Ok(vm.text(&text))
    });
    vm.method(proto, "valueOf", 0, |vm, a| this_sym(vm, a).map(Value::Sym));
    vm.method_sym(
        proto,
        sym::TO_PRIMITIVE,
        "[Symbol.toPrimitive]",
        1,
        |vm, a| this_sym(vm, a).map(Value::Sym),
    );
    vm.getter(proto, Key::Sym(sym::SPECIES), "species", |_, _| {
        Ok(Value::Undef)
    });
    let key = vm.key("description");
    vm.getter(proto, key, "description", |vm, a| {
        let s = this_sym(vm, a)?;
        let text = vm.syms[s as usize].text.clone();
        Ok(text.map_or(Value::Undef, Value::Str))
    });
    tag(vm, proto, "Symbol");
}

fn this_bool(vm: &mut Vm, a: Args) -> Res<bool> {
    match vm.this(a) {
        Value::Bool(b) => return Ok(b),
        Value::Obj(id) => {
            if let Kind::Bool(b) = vm.heap.obj(id).kind {
                return Ok(b);
            }
        }
        _ => {}
    }
    vm.type_error("not a boolean")
}

fn set_up_bools(vm: &mut Vm) {
    let proto = vm.p.bool;
    maker(
        vm,
        "Boolean",
        1,
        |vm, a| {
            let v = vm.truthy(&vm.arg(a, 0));
            if let Value::Undef = vm.new_target {
                return Ok(Value::Bool(v));
            }
            let proto = vm.new_proto(vm.p.bool)?;
            Ok(Value::Obj(vm.make(proto, Kind::Bool(v))))
        },
        proto,
    );
    vm.method(proto, "valueOf", 0, |vm, a| {
        this_bool(vm, a).map(Value::Bool)
    });
    vm.method(proto, "toString", 0, |vm, a| {
        let v = this_bool(vm, a)?;
        Ok(vm.text(if v { "true" } else { "false" }))
    });
}

// ----- Math -----

fn random(vm: &mut Vm) -> f64 {
    vm.random ^= vm.random << 13;
    vm.random ^= vm.random >> 7;
    vm.random ^= vm.random << 17;
    (vm.random >> 11) as f64 / 9_007_199_254_740_992.0
}

fn most(vm: &mut Vm, a: Args, high: bool) -> Res {
    let mut best = if high {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    for at in 0..a.len {
        let v = match &vm.stack[a.base + at] {
            Value::Num(v) => *v,
            v => {
                let v = v.clone();
                vm.to_num(&v)?
            }
        };
        let better = match high {
            true => v > best || (v == best && best.is_sign_negative()),
            false => v < best || (v == best && v.is_sign_negative()),
        };
        if v.is_nan() || (better && !best.is_nan()) {
            best = v;
        }
    }
    Ok(Value::Num(best))
}

fn set_up_math(vm: &mut Vm) {
    let m = vm.object();
    let key = vm.key("Math");
    vm.define(vm.global, key, Value::Obj(m), HIDDEN);
    tag(vm, m, "Math");
    use core::f64::consts as c;
    for (name, v) in [
        ("PI", c::PI),
        ("E", c::E),
        ("LN2", c::LN_2),
        ("LN10", c::LN_10),
        ("LOG2E", c::LOG2_E),
        ("LOG10E", c::LOG10_E),
        ("SQRT2", c::SQRT_2),
        ("SQRT1_2", c::FRAC_1_SQRT_2),
    ] {
        let key = vm.key(name);
        vm.define(m, key, Value::Num(v), 0);
    }
    macro_rules! one {
        ($($name:literal = $f:expr),* $(,)?) => {
            $(vm.method(m, $name, 1, |vm, a| {
                let v = vm.arg(a, 0);
                let v = vm.to_num(&v)?;
                let f: fn(f64) -> f64 = $f;
                Ok(Value::Num(f(v)))
            });)*
        };
    }
    one! {
        "abs" = f64::abs, "floor" = math::floor, "ceil" = math::ceil, "round" = math::round,
        "trunc" = math::trunc, "sqrt" = math::sqrt, "cbrt" = math::cbrt, "exp" = math::exp,
        "expm1" = math::expm1, "log" = math::ln, "log1p" = math::ln_1p, "log2" = math::log2,
        "log10" = math::log10, "sin" = math::sin, "cos" = math::cos, "tan" = math::tan,
        "asin" = math::asin, "acos" = math::acos, "atan" = math::atan, "sinh" = math::sinh,
        "cosh" = math::cosh, "tanh" = math::tanh, "asinh" = math::asinh,
        "acosh" = math::acosh, "atanh" = math::atanh,
        "sign" = |v| if v == 0.0 || v.is_nan() { v } else { 1.0_f64.copysign(v) },
        "fround" = |v| f64::from(v as f32),
        "clz32" = |v| f64::from((super::vm::to_i32(v) as u32).leading_zeros()),
    }
    vm.method(m, "atan2", 2, |vm, a| two(vm, a, math::atan2));
    vm.method(m, "pow", 2, |vm, a| two(vm, a, math::pow));
    vm.method(m, "imul", 2, |vm, a| {
        two(vm, a, |a, b| {
            f64::from(super::vm::to_i32(a).wrapping_mul(super::vm::to_i32(b)))
        })
    });
    vm.method(m, "max", 2, |vm, a| most(vm, a, true));
    vm.method(m, "min", 2, |vm, a| most(vm, a, false));
    vm.method(m, "random", 0, |vm, _| Ok(Value::Num(random(vm))));
    vm.method(m, "hypot", 2, |vm, a| {
        let mut all = Vec::new();
        for v in vm.args(a, 0) {
            all.push(vm.to_num(&v)?);
        }
        Ok(Value::Num(math::hypot(&all)))
    });
}

fn two(vm: &mut Vm, a: Args, f: fn(f64, f64) -> f64) -> Res {
    let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
    let (x, y) = (vm.to_num(&x)?, vm.to_num(&y)?);
    Ok(Value::Num(f(x, y)))
}

// ----- JSON -----

struct JsonReader {
    text: Text,
    at: usize,
}

impl JsonReader {
    fn blank(&mut self) {
        while let Some(9 | 10 | 13 | 32) = self.text.get(self.at) {
            self.at += 1;
        }
    }

    fn wrong<T>(&self, vm: &mut Vm) -> Res<T> {
        let what = match self.text.get(self.at) {
            Some(_) => {
                let (c, _) = self.text.point_at(self.at);
                let c = char::from_u32(c).unwrap_or('\u{fffd}');
                let all = self.text.read();
                let all = match all.chars().count() > 40 {
                    true => {
                        let from = self.at.saturating_sub(10);
                        let part = self.text.part(from, (self.at + 10).min(self.text.len()));
                        let (a, b) = (
                            if from > 0 { "..." } else { "" },
                            if self.at + 10 < self.text.len() {
                                "..."
                            } else {
                                ""
                            },
                        );
                        format!("{a}\"{}\"{b}", part.read())
                    }
                    false => format!("\"{all}\""),
                };
                format!("Unexpected token '{c}', {all} is not valid JSON")
            }
            None => "Unexpected end of JSON input".to_string(),
        };
        vm.fail(Err::Syntax, &what)
    }

    fn value(&mut self, vm: &mut Vm, depth: u32) -> Res {
        if depth > 1000 {
            return vm.fail(Err::Range, "Maximum call stack size exceeded");
        }
        self.blank();
        let Some(c) = self.text.get(self.at) else {
            return self.wrong(vm);
        };
        match c {
            0x7b => {
                self.at += 1;
                let id = vm.object();
                self.blank();
                if self.text.get(self.at) == Some(0x7d) {
                    self.at += 1;
                    return Ok(Value::Obj(id));
                }
                loop {
                    self.blank();
                    if self.text.get(self.at) != Some(0x22) {
                        return self.wrong(vm);
                    }
                    let key = self.string(vm)?;
                    self.blank();
                    if self.text.get(self.at) != Some(0x3a) {
                        return self.wrong(vm);
                    }
                    self.at += 1;
                    let v = self.value(vm, depth + 1)?;
                    let key = vm.text_key(&key);
                    vm.define(id, key, v, ALL);
                    self.blank();
                    match self.text.get(self.at) {
                        Some(0x2c) => self.at += 1,
                        Some(0x7d) => break,
                        _ => return self.wrong(vm),
                    }
                }
                self.at += 1;
                Ok(Value::Obj(id))
            }
            0x5b => {
                self.at += 1;
                let mut all = Vec::new();
                self.blank();
                if self.text.get(self.at) == Some(0x5d) {
                    self.at += 1;
                    return Ok(vm.list(all));
                }
                loop {
                    all.push(self.value(vm, depth + 1)?);
                    self.blank();
                    match self.text.get(self.at) {
                        Some(0x2c) => self.at += 1,
                        Some(0x5d) => break,
                        _ => return self.wrong(vm),
                    }
                }
                self.at += 1;
                Ok(vm.list(all))
            }
            0x22 => self.string(vm).map(Value::Str),
            0x2d | 0x30..=0x39 => self.number(vm),
            _ => {
                for (word, v) in [
                    ("true", Value::Bool(true)),
                    ("false", Value::Bool(false)),
                    ("null", Value::Null),
                ] {
                    let same = word
                        .bytes()
                        .enumerate()
                        .all(|(i, b)| self.text.get(self.at + i) == Some(u16::from(b)));
                    if same {
                        self.at += word.len();
                        return Ok(v);
                    }
                }
                self.wrong(vm)
            }
        }
    }

    fn string(&mut self, vm: &mut Vm) -> Res<Text> {
        self.at += 1;
        let from = self.at;
        loop {
            match self.text.get(self.at) {
                Some(0x22) => {
                    let text = self.text.part(from, self.at);
                    self.at += 1;
                    return Ok(text);
                }
                Some(0x5c) => break,
                Some(c) if c >= 32 => self.at += 1,
                Some(_) => {
                    let at = self.at;
                    return vm.fail(
                        Err::Syntax,
                        &format!(
                            "Bad control character in string literal in JSON at position {at}"
                        ),
                    );
                }
                None => return vm.fail(Err::Syntax, "Unterminated string in JSON"),
            }
        }
        let mut units = self.text.part(from, self.at).units();
        loop {
            let Some(c) = self.text.get(self.at) else {
                return vm.fail(Err::Syntax, "Unterminated string in JSON");
            };
            self.at += 1;
            match c {
                0x22 => return Ok(Text::from_units(units)),
                0x5c => {
                    let c = self.text.get(self.at);
                    self.at += 1;
                    units.push(match c.and_then(|c| char::from_u32(u32::from(c))) {
                        Some('n') => 10,
                        Some('t') => 9,
                        Some('r') => 13,
                        Some('b') => 8,
                        Some('f') => 12,
                        Some(c @ ('"' | '\\' | '/')) => c as u16,
                        Some('u') => {
                            let mut n = 0u32;
                            for _ in 0..4 {
                                let c = self.text.get(self.at).map(u32::from);
                                let d = c.and_then(char::from_u32).and_then(|c| c.to_digit(16));
                                let Some(d) = d else {
                                    return vm.fail(Err::Syntax, "Bad Unicode escape in JSON");
                                };
                                n = n * 16 + d;
                                self.at += 1;
                            }
                            n as u16
                        }
                        _ => return vm.fail(Err::Syntax, "Bad escaped character in JSON"),
                    });
                }
                c if c >= 32 => units.push(c),
                _ => {
                    return vm.fail(
                        Err::Syntax,
                        "Bad control character in string literal in JSON",
                    );
                }
            }
        }
    }

    fn number(&mut self, vm: &mut Vm) -> Res {
        let from = self.at;
        let digit = |c: Option<u16>| matches!(c, Some(0x30..=0x39));
        if self.text.get(self.at) == Some(0x2d) {
            self.at += 1;
        }
        let zero = self.text.get(self.at) == Some(0x30);
        if !digit(self.text.get(self.at)) {
            return self.wrong(vm);
        }
        self.at += 1;
        while !zero && digit(self.text.get(self.at)) {
            self.at += 1;
        }
        if self.text.get(self.at) == Some(0x2e) {
            self.at += 1;
            if !digit(self.text.get(self.at)) {
                return self.wrong(vm);
            }
            while digit(self.text.get(self.at)) {
                self.at += 1;
            }
        }
        if let Some(0x65 | 0x45) = self.text.get(self.at) {
            self.at += 1;
            if let Some(0x2b | 0x2d) = self.text.get(self.at) {
                self.at += 1;
            }
            if !digit(self.text.get(self.at)) {
                return self.wrong(vm);
            }
            while digit(self.text.get(self.at)) {
                self.at += 1;
            }
        }
        let text = self.text.part(from, self.at).read();
        Ok(Value::Num(text.parse().unwrap_or(f64::NAN)))
    }
}

pub fn json_parse(vm: &mut Vm, text: Text) -> Res {
    let mut reader = JsonReader { text, at: 0 };
    let v = reader.value(vm, 0)?;
    reader.blank();
    if reader.at < reader.text.len() {
        return reader.wrong(vm);
    }
    Ok(v)
}

/// Lets a function see each value and give another, those inside first.
fn revive(vm: &mut Vm, on: &Value, key: Key, f: &Value) -> Res {
    let v = vm.get(on, key)?;
    if let Value::Obj(id) = v {
        for key in vm.seen_keys(id)? {
            match revive(vm, &v, key, f)? {
                Value::Undef => {
                    vm.delete(id, key)?;
                }
                new => vm.define(id, key, new, ALL),
            }
        }
    }
    let key = vm.key_value(key);
    vm.call(f, on, &[key, v])
}

struct Writer {
    out: Vec<u16>,
    gap: String,
    inside: String,
    f: Value,
    only: Option<Vec<Key>>,
    path: Vec<Id>,
}

fn quote(text: &Text, out: &mut Vec<u16>) {
    out.push(34);
    for at in 0..text.len() {
        let u = text.at(at);
        let short = match u {
            34 => Some('"'),
            92 => Some('\\'),
            8 => Some('b'),
            9 => Some('t'),
            10 => Some('n'),
            12 => Some('f'),
            13 => Some('r'),
            _ => None,
        };
        let lone = (0xd800..0xe000).contains(&u) && {
            let high = u < 0xdc00;
            let other = if high {
                text.get(at + 1)
            } else {
                at.checked_sub(1).and_then(|p| text.get(p))
            };
            let wanted = if high { 0xdc00..0xe000 } else { 0xd800..0xdc00 };
            !other.is_some_and(|o| wanted.contains(&o))
        };
        if let Some(c) = short {
            out.extend([92, c as u16]);
        } else if u < 32 || lone {
            out.extend(format!("\\u{u:04x}").encode_utf16());
        } else {
            out.push(u);
        }
    }
    out.push(34);
}

impl Writer {
    fn put(&mut self, text: &str) {
        self.out.extend(text.encode_utf16());
    }

    /// Whether anything was written: a function has no JSON.
    fn value(&mut self, vm: &mut Vm, on: &Value, key: Key) -> Res<bool> {
        let mut v = vm.get(on, key)?;
        if let Value::Obj(_) | Value::Big(_) = v {
            let f = vm.get_name(&v, n::to_json)?;
            if vm.is_callable(&f) {
                let key = vm.key_value(key);
                v = vm.call(&f, &v, &[key])?;
            }
        }
        if !matches!(self.f, Value::Undef) {
            let key = vm.key_value(key);
            let f = self.f.clone();
            v = vm.call(&f, on, &[key, v])?;
        }
        if let Value::Obj(id) = v {
            match &vm.heap.obj(id).kind {
                Kind::Num(_) => v = Value::Num(vm.to_num(&v)?),
                Kind::Text(_) => v = Value::Str(vm.to_text(&v)?),
                Kind::Bool(b) => v = Value::Bool(*b),
                Kind::Big(b) => v = Value::Big(b.clone()),
                _ => {}
            }
        }
        match &v {
            Value::Null => self.put("null"),
            Value::Bool(b) => self.put(if *b { "true" } else { "false" }),
            Value::Str(text) => quote(text, &mut self.out),
            Value::Num(v) => {
                let text = if v.is_finite() {
                    number::write(*v)
                } else {
                    "null".to_string()
                };
                self.put(&text);
            }
            Value::Big(_) => return vm.type_error("Do not know how to serialize a BigInt"),
            Value::Obj(id) if !vm.is_callable(&v) => {
                self.object(vm, &v, *id)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn line(&mut self) {
        if !self.gap.is_empty() {
            let text = format!("\n{}", self.inside);
            self.put(&text);
        }
    }

    fn object(&mut self, vm: &mut Vm, v: &Value, id: Id) -> Res<()> {
        if self.path.contains(&id) {
            return vm.type_error("Converting circular structure to JSON");
        }
        if self.path.len() > 1000 {
            return vm.fail(Err::Range, "Maximum call stack size exceeded");
        }
        self.path.push(id);
        let before = self.inside.clone();
        self.inside.push_str(&self.gap.clone());
        let mut any = false;
        if vm.is_list(v) {
            self.put("[");
            for at in 0..vm.length_of(v)? {
                if any {
                    self.put(",");
                }
                any = true;
                self.line();
                if !self.value(vm, v, Key::Index(at as u32))? {
                    self.put("null");
                }
            }
            self.inside = before;
            if any {
                self.line();
            }
            self.put("]");
        } else {
            self.put("{");
            let keys = match &self.only {
                Some(only) => only.clone(),
                None => vm.seen_keys(id)?,
            };
            for key in keys {
                let mark = self.out.len();
                if any {
                    self.put(",");
                }
                self.line();
                if let Value::Str(text) = vm.key_value(key) {
                    quote(&text, &mut self.out);
                }
                self.put(if self.gap.is_empty() { ":" } else { ": " });
                if self.value(vm, v, key)? {
                    any = true;
                } else {
                    self.out.truncate(mark);
                }
            }
            self.inside = before;
            if any {
                self.line();
            }
            self.put("}");
        }
        self.path.pop();
        Ok(())
    }
}

fn json_write(vm: &mut Vm, a: Args) -> Res {
    let (v, f, gap) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let mut writer = Writer {
        out: Vec::new(),
        gap: String::new(),
        inside: String::new(),
        f: Value::Undef,
        only: None,
        path: Vec::new(),
    };
    if vm.is_callable(&f) {
        writer.f = f;
    } else if vm.is_list(&f) {
        let mut only = Vec::new();
        for v in items(vm, &f)? {
            if let Value::Str(_) | Value::Num(_) = v {
                let key = vm.to_key(&v)?;
                if !only.contains(&key) {
                    only.push(key);
                }
            }
        }
        writer.only = Some(only);
    }
    writer.gap = match gap {
        Value::Num(v) => " ".repeat(v.clamp(0.0, 10.0) as usize),
        Value::Str(text) => text.part(0, text.len().min(10)).read(),
        _ => String::new(),
    };
    let on = vm.object();
    vm.put(on, n::empty, v);
    match writer.value(vm, &Value::Obj(on), Key::Name(n::empty))? {
        true => Ok(Value::Str(Text::from_units(writer.out))),
        false => Ok(Value::Undef),
    }
}

fn set_up_json(vm: &mut Vm) {
    let json = vm.object();
    let key = vm.key("JSON");
    vm.define(vm.global, key, Value::Obj(json), HIDDEN);
    tag(vm, json, "JSON");
    vm.method(json, "parse", 2, |vm, a| {
        let (text, f) = (vm.arg(a, 0), vm.arg(a, 1));
        let text = vm.to_text(&text)?;
        let v = json_parse(vm, text)?;
        if vm.is_callable(&f) {
            let on = vm.object();
            vm.put(on, n::empty, v);
            return revive(vm, &Value::Obj(on), Key::Name(n::empty), &f);
        }
        Ok(v)
    });
    vm.method(json, "stringify", 3, json_write);
}

// ----- Reflect -----

fn set_up_reflect(vm: &mut Vm) {
    let r = vm.object();
    let key = vm.key("Reflect");
    vm.define(vm.global, key, Value::Obj(r), HIDDEN);
    tag(vm, r, "Reflect");
    vm.method(r, "get", 2, |vm, a| {
        let id = need_obj(vm, a, "Reflect.get")?;
        let key = vm.arg(a, 1);
        let key = vm.to_key(&key)?;
        let me = if a.len > 2 {
            vm.arg(a, 2)
        } else {
            Value::Obj(id)
        };
        vm.get_on(id, key, &me)
    });
    vm.method(r, "set", 3, |vm, a| {
        let id = need_obj(vm, a, "Reflect.set")?;
        let (key, v) = (vm.arg(a, 1), vm.arg(a, 2));
        let key = vm.to_key(&key)?;
        let me = if a.len > 3 {
            vm.arg(a, 3)
        } else {
            Value::Obj(id)
        };
        vm.set_on(id, key, &v, &me).map(Value::Bool)
    });
    vm.method(r, "has", 2, |vm, a| {
        let id = need_obj(vm, a, "Reflect.has")?;
        let key = vm.arg(a, 1);
        let key = vm.to_key(&key)?;
        vm.has(id, key).map(Value::Bool)
    });
    vm.method(r, "deleteProperty", 2, |vm, a| {
        let id = need_obj(vm, a, "Reflect.deleteProperty")?;
        let key = vm.arg(a, 1);
        let key = vm.to_key(&key)?;
        vm.delete(id, key).map(Value::Bool)
    });
    vm.method(r, "ownKeys", 1, |vm, a| {
        let id = need_obj(vm, a, "Reflect.ownKeys")?;
        let keys = vm.own_keys(id)?;
        let keys = keys.into_iter().map(|k| vm.key_value(k)).collect();
        Ok(vm.list(keys))
    });
    vm.method(r, "getPrototypeOf", 1, |vm, a| {
        let id = need_obj(vm, a, "Reflect.getPrototypeOf")?;
        vm.proto(id).map(proto_value)
    });
    vm.method(r, "setPrototypeOf", 2, |vm, a| {
        let id = need_obj(vm, a, "Reflect.setPrototypeOf")?;
        let proto = vm.arg(a, 1);
        set_proto(vm, id, &proto).map(Value::Bool)
    });
    vm.method(r, "defineProperty", 3, |vm, a| {
        let id = need_obj(vm, a, "Reflect.defineProperty")?;
        let (key, what) = (vm.arg(a, 1), vm.arg(a, 2));
        let key = vm.to_key(&key)?;
        define_by(vm, id, key, &what).map(Value::Bool)
    });
    vm.method(r, "getOwnPropertyDescriptor", 2, |vm, a| {
        let id = need_obj(vm, a, "Reflect.getOwnPropertyDescriptor")?;
        let key = vm.arg(a, 1);
        let key = vm.to_key(&key)?;
        Ok(match vm.own_prop(id, key)? {
            Some(prop) => describe(vm, &prop),
            None => Value::Undef,
        })
    });
    vm.method(r, "isExtensible", 1, |vm, a| {
        let id = need_obj(vm, a, "Reflect.isExtensible")?;
        Ok(Value::Bool(vm.heap.obj(id).open))
    });
    vm.method(r, "preventExtensions", 1, |vm, a| {
        let id = need_obj(vm, a, "Reflect.preventExtensions")?;
        lock(vm, id, 0)?;
        Ok(Value::Bool(true))
    });
    vm.method(r, "apply", 3, |vm, a| {
        let (f, this, args) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
        let args = items(vm, &args)?;
        vm.call(&f, &this, &args)
    });
    vm.method(r, "construct", 2, |vm, a| {
        let (f, args) = (vm.arg(a, 0), vm.arg(a, 1));
        let args = items(vm, &args)?;
        let target = if a.len > 2 { vm.arg(a, 2) } else { f.clone() };
        if !vm.is_maker(&target) {
            let target = show(vm, &target);
            return vm.type_error(&format!("{target} is not a constructor"));
        }
        vm.construct(&f, &args, &target)
    });
}

// ----- functions that belong to nothing -----

fn escape_text(text: &Text, keep: &str) -> Option<String> {
    let mut out = String::new();
    let mut at = 0;
    while at < text.len() {
        let (c, len) = text.point_at(at);
        let c = char::from_u32(c)?;
        at += len;
        if c.is_ascii_alphanumeric() || keep.contains(c) {
            out.push(c);
        } else {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    Some(out)
}

fn unescape_text(text: &str, keep: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'%' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let hex = text.get(at + 1..at + 3)?;
        let b = u8::from_str_radix(hex, 16).ok()?;
        if b < 128 && keep.contains(char::from(b)) {
            out.extend_from_slice(&bytes[at..at + 3]);
        } else {
            out.push(b);
        }
        at += 3;
    }
    String::from_utf8(out).ok()
}

const URI_KEEP: &str = "-_.!~*'();/?:@&=+$,#";

fn uri(vm: &mut Vm, a: Args, read: bool, keep: &str) -> Res {
    let v = vm.arg(a, 0);
    let text = vm.to_text(&v)?;
    let got = match read {
        true => unescape_text(&text.read(), keep),
        false => escape_text(&text, keep),
    };
    match got {
        Some(text) => Ok(vm.text(&text)),
        None => vm.fail(Err::Uri, "URI malformed"),
    }
}

fn set_up_globals(vm: &mut Vm) {
    let g = vm.global;
    vm.define(g, Key::Name(n::global_this), Value::Obj(g), HIDDEN);
    vm.define(g, Key::Name(n::undefined), Value::Undef, 0);
    for (name, v) in [("NaN", f64::NAN), ("Infinity", f64::INFINITY)] {
        let key = vm.key(name);
        vm.define(g, key, Value::Num(v), 0);
    }
    vm.method(g, "eval", 1, |vm, a| {
        // In the whole page's own variables, wherever it is called from.
        match vm.arg(a, 0) {
            Value::Str(src) => vm.run_script(&src.read(), "eval"),
            v => Ok(v),
        }
    });
    vm.method(g, "isNaN", 1, |vm, a| {
        let v = vm.arg(a, 0);
        Ok(Value::Bool(vm.to_num(&v)?.is_nan()))
    });
    vm.method(g, "isFinite", 1, |vm, a| {
        let v = vm.arg(a, 0);
        Ok(Value::Bool(vm.to_num(&v)?.is_finite()))
    });
    vm.method(g, "encodeURIComponent", 1, |vm, a| {
        uri(vm, a, false, "-_.!~*'()")
    });
    vm.method(g, "encodeURI", 1, |vm, a| uri(vm, a, false, URI_KEEP));
    vm.method(g, "decodeURIComponent", 1, |vm, a| uri(vm, a, true, ""));
    vm.method(g, "decodeURI", 1, |vm, a| uri(vm, a, true, ";/?:@&=+$,#"));
    vm.method(g, "queueMicrotask", 1, |vm, a| {
        let f = vm.arg(a, 0);
        if !vm.is_callable(&f) {
            return vm.type_error("parameter 1 is not of type 'Function'");
        }
        vm.jobs.push_back(super::vm::Job::Call(f, Vec::new()));
        Ok(Value::Undef)
    });
    vm.method(g, "escape", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let text = vm.to_text(&v)?;
        let mut out = String::new();
        for u in text.units() {
            match char::from_u32(u32::from(u)) {
                Some(c) if c.is_ascii_alphanumeric() || "@*_+-./".contains(c) => out.push(c),
                _ if u < 256 => out.push_str(&format!("%{u:02X}")),
                _ => out.push_str(&format!("%u{u:04X}")),
            }
        }
        Ok(vm.text(&out))
    });
    vm.method(g, "unescape", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let text = vm.to_text(&v)?;
        let mut out = Vec::new();
        let mut at = 0;
        let hex = |from: usize, count: usize| {
            (from + count <= text.len())
                .then(|| u16::from_str_radix(&text.part(from, from + count).read(), 16).ok())
                .flatten()
        };
        while at < text.len() {
            let u = text.at(at);
            if u == 37 {
                if text.get(at + 1) == Some(117)
                    && let Some(n) = hex(at + 2, 4)
                {
                    out.push(n);
                    at += 6;
                    continue;
                }
                if let Some(n) = hex(at + 1, 2) {
                    out.push(n);
                    at += 3;
                    continue;
                }
            }
            out.push(u);
            at += 1;
        }
        Ok(Value::Str(Text::from_units(out)))
    });
    let console = vm.object();
    let key = vm.key("console");
    vm.define(g, key, Value::Obj(console), HIDDEN);
    let levels: [(&str, Native); 6] = [
        ("log", |vm, a| say(vm, a, "log")),
        ("info", |vm, a| say(vm, a, "info")),
        ("debug", |vm, a| say(vm, a, "debug")),
        ("warn", |vm, a| say(vm, a, "warn")),
        ("error", |vm, a| say(vm, a, "error")),
        ("trace", |vm, a| say(vm, a, "debug")),
    ];
    for (name, run) in levels {
        vm.method(console, name, 0, run);
    }
    for name in [
        "group",
        "groupCollapsed",
        "groupEnd",
        "table",
        "dir",
        "time",
        "timeEnd",
        "timeLog",
        "count",
        "clear",
        "assert",
        "profile",
        "profileEnd",
    ] {
        vm.method(console, name, 0, |_, _| Ok(Value::Undef));
    }
}

fn say(vm: &mut Vm, a: Args, level: &str) -> Res {
    let mut parts = Vec::new();
    for v in vm.args(a, 0) {
        parts.push(inspect(vm, &v, 0));
    }
    vm.host.say(level, &parts.join(" "));
    Ok(Value::Undef)
}

/// Makes all that is there from the start.
pub fn set_up(vm: &mut Vm) {
    vm.p.object = vm.heap.make(NONE, Kind::Plain);
    let nothing: Native = |_, _| Ok(Value::Undef);
    let own = super::value::Own {
        run: nothing,
        makes: false,
        kept: Vec::new(),
    };
    vm.p.function = vm
        .heap
        .make(vm.p.object, Kind::Own(alloc::boxed::Box::new(own)));
    let empty = vm.text("");
    let f = vm.p.function;
    vm.define(f, Key::Name(n::length), Value::Num(0.0), CHANGE);
    vm.define(f, Key::Name(n::name), empty, CHANGE);
    let object = vm.p.object;
    let plain = |vm: &mut Vm, of: Id| vm.heap.make(of, Kind::Plain);
    vm.global = plain(vm, object);
    vm.p.list = vm.heap.make(object, Kind::List(Vec::new()));
    vm.p.text = vm.heap.make(object, Kind::Text(Text::empty()));
    vm.p.num = vm.heap.make(object, Kind::Num(0.0));
    vm.p.bool = vm.heap.make(object, Kind::Bool(false));
    vm.p.sym = plain(vm, object);
    vm.p.big = plain(vm, object);
    for at in 0..8 {
        let above = if at == 0 { object } else { vm.p.errors[0] };
        vm.p.errors[at] = plain(vm, above);
    }
    vm.p.regex = plain(vm, object);
    vm.p.date = plain(vm, object);
    vm.p.map = plain(vm, object);
    vm.p.set = plain(vm, object);
    vm.p.weak_map = plain(vm, object);
    vm.p.weak_set = plain(vm, object);
    vm.p.weak_ref = plain(vm, object);
    vm.p.promise = plain(vm, object);
    vm.p.iterator = plain(vm, object);
    vm.p.async_iterator = plain(vm, object);
    let iterator = vm.p.iterator;
    for at in 0..5 {
        vm.p.iters[at] = plain(vm, iterator);
    }
    vm.p.generator = plain(vm, iterator);
    let above = vm.p.async_iterator;
    vm.p.async_generator = plain(vm, above);
    vm.p.async_function = plain(vm, f);
    vm.p.generator_function = plain(vm, f);
    vm.p.async_generator_function = plain(vm, f);
    vm.p.buffer = plain(vm, object);
    vm.p.view = plain(vm, object);
    set_up_objects(vm);
    set_up_functions(vm);
    set_up_errors(vm);
    set_up_symbols(vm);
    set_up_bools(vm);
    set_up_math(vm);
    set_up_json(vm);
    set_up_reflect(vm);
    set_up_globals(vm);
    super::lib_list::set_up(vm);
    super::lib_text::set_up(vm);
    super::lib_regex::set_up(vm);
    super::lib_more::set_up(vm);
    super::lib_date::set_up(vm);
    super::lib_intl::set_up(vm);
    super::promise::set_up(vm);
    super::proxy::set_up(vm);
}

impl Vm {
    pub fn syntax<T>(&mut self, script: &Rc<Script>, wrong: &super::lex::Wrong) -> Res<T> {
        let (line, column) = super::vm::line_of(script, wrong.at);
        let id = self.error(Err::Syntax, &wrong.what);
        let url = script.url.read();
        let text = self.text(&format!(
            "SyntaxError: {}\n    at {url}:{line}:{column}",
            wrong.what
        ));
        self.define(id, Key::Name(n::stack), text, HIDDEN);
        Err(Fault::Throw(Value::Obj(id)))
    }

    /// Runs a whole script in the page, and gives the value of its last statement.
    pub fn run_script(&mut self, src: &str, url: &str) -> Res {
        let script = Rc::new(Script {
            text: src.to_string(),
            url: Text::from(url),
        });
        let made = super::parse::parse(src, &mut self.names, false).and_then(|f| {
            super::compile::compile(
                &f,
                &mut self.names,
                script.clone(),
                &mut self.template_count,
            )
        });
        let code = match made {
            Ok(code) => code,
            Err(wrong) => return self.syntax(&script, &wrong),
        };
        let f = self.whole(code, Rc::from([]));
        let global = Value::Obj(self.global);
        self.call(&f, &global, &[])
    }
}
