// SPDX-License-Identifier: Apache-2.0
//! `RegExp`.

use alloc::rc::Rc;
use alloc::vec::Vec;

use super::base::{maker, species};
use super::names::n;
use super::regex::{Program, program};
use super::text::Text;
use super::value::{ALL, Args, Id, Key, Kind, NONE, Native, Res, Value, WRITE};
use super::vm::{Err, Vm, sym};

pub fn make(vm: &mut Vm, source: &Text, flags: &Text) -> Res {
    let p = match program(source, flags) {
        Ok(p) => p,
        Err(why) => return vm.fail(Err::Syntax, &why),
    };
    let id = vm.make(vm.p.regex, Kind::Regex(Rc::new(p)));
    let props = &mut vm.heap.obj_mut(id).props;
    props.add(Key::Name(n::last_index), Value::Num(0.0), WRITE);
    Ok(Value::Obj(id))
}

pub fn is_regex(vm: &mut Vm, v: &Value) -> Res<bool> {
    let Value::Obj(id) = v else {
        return Ok(false);
    };
    match vm.get(v, Key::Sym(sym::MATCH))? {
        Value::Undef => Ok(matches!(vm.heap.obj(*id).kind, Kind::Regex(_))),
        v => Ok(vm.truthy(&v)),
    }
}

fn this_regex(vm: &mut Vm, a: Args) -> Res<(Value, Id, Rc<Program>)> {
    let this = vm.this(a);
    if let Value::Obj(id) = this
        && let Kind::Regex(p) = &vm.heap.obj(id).kind
    {
        let p = p.clone();
        return Ok((this, id, p));
    }
    vm.type_error("Receiver is not a RegExp")
}

fn last_index(vm: &mut Vm, this: &Value) -> Res<usize> {
    match vm.get_name(this, n::last_index)? {
        Value::Num(v) if v >= 0.0 => Ok(v as usize),
        v => vm.to_length(&v),
    }
}

fn set_last(vm: &mut Vm, this: &Value, at: usize) -> Res<()> {
    let at = Value::Num(at as f64);
    vm.set(this, Key::Name(n::last_index), &at, true)
}

type Found = Vec<Option<(usize, usize)>>;

/// Looks once, from where it stopped last when it is one that goes on.
fn search(vm: &mut Vm, this: &Value, p: &Program, text: &Text) -> Res<Option<Found>> {
    let goes_on = p.global || p.sticky;
    let from = if goes_on { last_index(vm, this)? } else { 0 };
    let got = match from > text.len() {
        true => Some(None),
        false => p.find(text, from, p.sticky),
    };
    let Some(got) = got else {
        return vm.fail(Err::Error, "Regular expression took too long");
    };
    if goes_on {
        let end = got.as_ref().and_then(|f| f[0]).map_or(0, |f| f.1);
        set_last(vm, this, end)?;
    }
    Ok(got)
}

fn part(text: &Text, at: Option<(usize, usize)>) -> Value {
    at.map_or(Value::Undef, |(a, b)| Value::Str(text.part(a, b)))
}

/// What `exec` gives: the match and its groups, and where it was.
fn told(vm: &mut Vm, p: &Program, text: &Text, found: &Found) -> Value {
    let all = found.iter().map(|f| part(text, *f)).collect();
    let list = vm.list(all);
    let Value::Obj(id) = list else {
        return list;
    };
    let at = found[0].map_or(0, |f| f.0);
    vm.put(id, n::index, Value::Num(at as f64));
    vm.put(id, n::input, Value::Str(text.clone()));
    let groups = named(vm, p, |_, group| part(text, found[group]));
    vm.put(id, n::groups, groups);
    if p.indices {
        let place = |vm: &mut Vm, at: Option<(usize, usize)>| match at {
            None => Value::Undef,
            Some((a, b)) => vm.list(Vec::from([Value::Num(a as f64), Value::Num(b as f64)])),
        };
        let mut all = Vec::new();
        for f in found {
            all.push(place(vm, *f));
        }
        let places = vm.list(all);
        let groups = named(vm, p, |vm, group| place(vm, found[group]));
        if let Value::Obj(places) = places {
            vm.put(places, n::groups, groups);
        }
        vm.put(id, n::indices, places);
    }
    list
}

fn named(vm: &mut Vm, p: &Program, of: impl Fn(&mut Vm, usize) -> Value) -> Value {
    if p.names.is_empty() {
        return Value::Undef;
    }
    let groups = vm.make(NONE, Kind::Plain);
    for (name, group) in &p.names {
        let v = of(vm, *group);
        let key = vm.text_key(&Text::from(name.as_str()));
        vm.define(groups, key, v, ALL);
    }
    Value::Obj(groups)
}

fn exec(vm: &mut Vm, a: Args) -> Res {
    let (this, _, p) = this_regex(vm, a)?;
    let text = vm.arg(a, 0);
    let text = vm.to_text(&text)?;
    Ok(match search(vm, &this, &p, &text)? {
        Some(found) => told(vm, &p, &text, &found),
        None => Value::Null,
    })
}

/// Whether `exec` is still what it was, so that it need not be asked.
fn is_plain(vm: &Vm, id: Id) -> bool {
    let key = Key::Name(n::exec);
    vm.heap.obj(id).proto == vm.p.regex
        && vm.heap.obj(id).props.find(key).is_none()
        && vm.has_still(vm.p.regex, key, vm.p.regex_exec)
}

/// `exec` as the script may have made it.
fn exec_any(vm: &mut Vm, this: &Value, text: &Text) -> Res {
    let f = vm.get_name(this, n::exec)?;
    vm.call(&f, this, &[Value::Str(text.clone())])
}

fn on(text: &Text, at: usize, whole: bool) -> usize {
    match whole && at < text.len() {
        true => at + text.point_at(at).1,
        false => at + 1,
    }
}

fn match_all_texts(vm: &mut Vm, a: Args) -> Res {
    let (this, id, p) = this_regex(vm, a)?;
    let text = vm.arg(a, 0);
    let text = vm.to_text(&text)?;
    if !p.global {
        return exec_any(vm, &this, &text);
    }
    set_last(vm, &this, 0)?;
    let mut all = Vec::new();
    if !is_plain(vm, id) {
        loop {
            let got = exec_any(vm, &this, &text)?;
            if let Value::Null = got {
                break;
            }
            let v = vm.get(&got, Key::Index(0))?;
            let v = vm.to_text(&v)?;
            if v.is_empty() {
                let at = last_index(vm, &this)?;
                set_last(vm, &this, on(&text, at, p.unicode))?;
            }
            all.push(Value::Str(v));
        }
    } else {
        for found in every(vm, &p, &text)? {
            all.push(part(&text, found[0]));
        }
    }
    Ok(if all.is_empty() {
        Value::Null
    } else {
        vm.list(all)
    })
}

/// Every match, one after the other.
fn every(vm: &mut Vm, p: &Program, text: &Text) -> Res<Vec<Found>> {
    let mut all = Vec::new();
    let mut from = 0;
    while from <= text.len() {
        let Some(got) = p.find(text, from, p.sticky) else {
            return vm.fail(Err::Error, "Regular expression took too long");
        };
        let Some(found) = got else {
            break;
        };
        let (a, b) = found[0].unwrap_or((from, from));
        from = if a == b { on(text, b, p.unicode) } else { b };
        all.push(found);
    }
    Ok(all)
}

fn replace(vm: &mut Vm, a: Args) -> Res {
    let (this, id, p) = this_regex(vm, a)?;
    let (text, with) = (vm.arg(a, 0), vm.arg(a, 1));
    let text = vm.to_text(&text)?;
    let calls = vm.is_callable(&with);
    let fill = if calls {
        Text::empty()
    } else {
        vm.to_text(&with)?
    };
    let simple = !calls && fill.find(&Text::from("$"), 0).is_none();
    let fill_units = fill.units();
    // Each match: its groups, its place, and the names of groups.
    let mut found: Vec<(Vec<Option<Text>>, usize, Value)> = Vec::new();
    if is_plain(vm, id) {
        let all = match p.global {
            true => {
                set_last(vm, &this, 0)?;
                every(vm, &p, &text)?
            }
            false => search(vm, &this, &p, &text)?.into_iter().collect(),
        };
        for f in all {
            let groups = named(vm, &p, |_, group| part(&text, f[group]));
            let at = f[0].map_or(0, |f| f.0);
            let parts = f.iter().map(|f| f.map(|(a, b)| text.part(a, b))).collect();
            found.push((parts, at, groups));
        }
    } else {
        if p.global {
            set_last(vm, &this, 0)?;
        }
        loop {
            let got = exec_any(vm, &this, &text)?;
            if let Value::Null = got {
                break;
            }
            let mut parts = Vec::new();
            for v in super::base::items(vm, &got)? {
                parts.push(match v {
                    Value::Undef => None,
                    v => Some(vm.to_text(&v)?),
                });
            }
            let at = vm.get_name(&got, n::index)?;
            let at = vm.to_length(&at)?.min(text.len());
            let groups = vm.get_name(&got, n::groups)?;
            let empty = parts
                .first()
                .is_some_and(|p| p.as_ref().is_none_or(Text::is_empty));
            found.push((parts, at, groups));
            if !p.global {
                break;
            }
            if empty {
                let at = last_index(vm, &this)?;
                set_last(vm, &this, on(&text, at, p.unicode))?;
            }
        }
    }
    if found.is_empty() {
        return Ok(Value::Str(text));
    }
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let mut from = 0;
    for (parts, at, groups) in found {
        if at < from {
            continue;
        }
        let len = parts.first().and_then(|p| p.as_ref()).map_or(0, Text::len);
        out.extend(text.part(from, at).units());
        from = at + len;
        if simple {
            out.extend_from_slice(&fill_units);
        } else if calls {
            let mut args: Vec<Value> = parts
                .into_iter()
                .map(|p| p.map_or(Value::Undef, Value::Str))
                .collect();
            args.push(Value::Num(at as f64));
            args.push(Value::Str(text.clone()));
            if !matches!(groups, Value::Undef) {
                args.push(groups);
            }
            let got = vm.call(&with, &Value::Undef, &args)?;
            out.extend(vm.to_text(&got)?.units());
        } else {
            super::lib_text::fill_in(vm, &text, at, &parts, &groups, &fill, &mut out)?;
        }
    }
    out.extend(text.part(from, text.len()).units());
    vm.bytes_made += out.len();
    Ok(Value::Str(Text::from_units(out)))
}

fn split(vm: &mut Vm, a: Args) -> Res {
    let (_, _, p) = this_regex(vm, a)?;
    let (text, most) = (vm.arg(a, 0), vm.arg(a, 1));
    let text = vm.to_text(&text)?;
    let most = match most {
        Value::Undef => u32::MAX,
        v => vm.to_i32(&v)? as u32,
    } as usize;
    let mut all: Vec<Value> = Vec::new();
    let (mut from, mut look) = (0, 0);
    let end = text.len();
    loop {
        if all.len() >= most {
            break;
        }
        let got = match look <= end {
            true => p.find(&text, look, false),
            false => Some(None),
        };
        let Some(got) = got else {
            return vm.fail(Err::Error, "Regular expression took too long");
        };
        match got {
            Some(found) if found[0].is_some_and(|f| f.0 < end || (end == 0 && f.1 == 0)) => {
                let (a, b) = found[0].unwrap_or_default();
                if end == 0 {
                    return Ok(vm.list(all));
                }
                if b == from {
                    look = on(&text, a, p.unicode);
                    continue;
                }
                all.push(Value::Str(text.part(from, a)));
                all.extend(found[1..].iter().map(|f| part(&text, *f)));
                from = b;
                look = if a == b { on(&text, b, p.unicode) } else { b };
            }
            _ => {
                all.push(Value::Str(text.part(from, end)));
                break;
            }
        }
    }
    all.truncate(most);
    Ok(vm.list(all))
}

fn regexp(vm: &mut Vm, a: Args) -> Res {
    let (of, flags) = (vm.arg(a, 0), vm.arg(a, 1));
    let mut known = None;
    if let Value::Obj(id) = of
        && let Kind::Regex(p) = &vm.heap.obj(id).kind
    {
        if matches!(vm.new_target, Value::Undef) && matches!(flags, Value::Undef) {
            return Ok(of);
        }
        known = Some((p.source.clone(), p.flags.clone()));
    }
    let source = match (&known, &of) {
        (Some((source, _)), _) => source.clone(),
        (_, Value::Undef) => Text::from("(?:)"),
        (_, v) => {
            let text = vm.to_text(v)?;
            if text.is_empty() {
                Text::from("(?:)")
            } else {
                text
            }
        }
    };
    let flags = match (known, flags) {
        (Some((_, flags)), Value::Undef) => flags,
        (_, Value::Undef) => Text::empty(),
        (_, v) => vm.to_text(&v)?,
    };
    let made = make(vm, &source, &flags)?;
    let proto = vm.new_proto(vm.p.regex)?;
    if let Value::Obj(id) = made {
        vm.heap.obj_mut(id).proto = proto;
    }
    Ok(made)
}

pub fn set_up(vm: &mut Vm) {
    let proto = vm.p.regex;
    let f = maker(vm, "RegExp", 2, regexp, proto);
    species(vm, f);
    let run = vm.method(proto, "exec", 1, exec);
    vm.p.regex_exec = run;
    vm.method(proto, "test", 1, |vm, a| {
        let (this, id, p) = this_regex(vm, a)?;
        let text = vm.arg(a, 0);
        let text = vm.to_text(&text)?;
        if is_plain(vm, id) {
            return Ok(Value::Bool(search(vm, &this, &p, &text)?.is_some()));
        }
        let got = exec_any(vm, &this, &text)?;
        Ok(Value::Bool(!matches!(got, Value::Null)))
    });
    vm.method(proto, "toString", 0, |vm, a| {
        let this = vm.this(a);
        let (source, flags) = (
            vm.get_name(&this, n::source)?,
            vm.get_name(&this, n::flags)?,
        );
        let (source, flags) = (vm.to_string(&source)?, vm.to_string(&flags)?);
        Ok(vm.text(&alloc::format!("/{source}/{flags}")))
    });
    vm.method(proto, "compile", 2, |vm, a| Ok(vm.this(a)));
    let syms: [(u32, &str, u32, Native); 5] = [
        (sym::MATCH, "[Symbol.match]", 1, match_all_texts),
        (sym::REPLACE, "[Symbol.replace]", 2, replace),
        (sym::SPLIT, "[Symbol.split]", 2, split),
        (sym::SEARCH, "[Symbol.search]", 1, |vm, a| {
            let (_, _, p) = this_regex(vm, a)?;
            let text = vm.arg(a, 0);
            let text = vm.to_text(&text)?;
            let got = p.find(&text, 0, p.sticky).flatten();
            let at = got.and_then(|f| f[0]).map_or(-1.0, |f| f.0 as f64);
            Ok(Value::Num(at))
        }),
        (sym::MATCH_ALL, "[Symbol.matchAll]", 1, |vm, a| {
            let (_, _, p) = this_regex(vm, a)?;
            let text = vm.arg(a, 0);
            let text = vm.to_text(&text)?;
            if !p.global {
                return vm.type_error(
                    "String.prototype.matchAll called with a non-global RegExp argument",
                );
            }
            // All at once: a script cannot tell, but by changing the pattern on the way.
            let mut all = Vec::new();
            for found in every(vm, &p, &text)? {
                all.push(told(vm, &p, &text, &found));
            }
            let list = vm.list(all);
            Ok(super::lib_list::iter(
                vm,
                list,
                super::value::IterKind::List,
                super::value::Gives::Values,
            ))
        }),
    ];
    for (symbol, name, length, run) in syms {
        vm.method_sym(proto, symbol, name, length, run);
    }
    let getters: [(&str, Native); 10] = [
        ("source", |vm, a| {
            let this = vm.this(a);
            if matches!(this, Value::Obj(id) if id == vm.p.regex) {
                return Ok(vm.text("(?:)"));
            }
            let source = this_regex(vm, a)?.2.source.read();
            // As it could stand between two `/`.
            let mut out = alloc::string::String::new();
            let (mut escaped, mut in_set) = (false, false);
            for c in source.chars() {
                match c {
                    '/' if !escaped && !in_set => out.push_str("\\/"),
                    '\n' => out.push_str("\\n"),
                    c => out.push(c),
                }
                match c {
                    '[' if !escaped => in_set = true,
                    ']' if !escaped => in_set = false,
                    _ => {}
                }
                escaped = c == '\\' && !escaped;
            }
            Ok(vm.text(&out))
        }),
        ("flags", |vm, a| {
            let flags = this_regex(vm, a)?.2.flags.read();
            let mut flags: Vec<char> = flags.chars().collect();
            flags.sort_unstable();
            let flags: alloc::string::String = flags.into_iter().collect();
            Ok(vm.text(&flags))
        }),
        ("global", |vm, a| flag(vm, a, 'g')),
        ("ignoreCase", |vm, a| flag(vm, a, 'i')),
        ("multiline", |vm, a| flag(vm, a, 'm')),
        ("dotAll", |vm, a| flag(vm, a, 's')),
        ("unicode", |vm, a| flag(vm, a, 'u')),
        ("unicodeSets", |vm, a| flag(vm, a, 'v')),
        ("sticky", |vm, a| flag(vm, a, 'y')),
        ("hasIndices", |vm, a| flag(vm, a, 'd')),
    ];
    for (name, run) in getters {
        let key = vm.key(name);
        vm.getter(proto, key, name, run);
    }
}

fn flag(vm: &mut Vm, a: Args, c: char) -> Res {
    if matches!(vm.this(a), Value::Obj(id) if id == vm.p.regex) {
        return Ok(Value::Undef);
    }
    let has = this_regex(vm, a)?.2.flags.read().contains(c);
    Ok(Value::Bool(has))
}
