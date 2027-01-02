// SPDX-License-Identifier: Apache-2.0
//! `Array`, and the iterators of the language.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::base::{each, gather, item, maker, show, species, tag};
use super::names::n;
use super::text::Text;
use super::value::{Args, Gives, HIDDEN, Id, Iter, IterKind, Key, Kind, Native, Res, Value};
use super::vm::{Err, Vm, sym};

fn this_len(vm: &mut Vm, a: Args) -> Res<(Value, usize)> {
    let this = vm.this(a);
    let this = Value::Obj(vm.to_obj(&this)?);
    vm.keep(&this);
    let len = vm.length_of(&this)?;
    Ok((this, len))
}

/// Whether there is something at `at`, and what.
fn at_if(vm: &mut Vm, of: &Value, at: usize) -> Res<Option<Value>> {
    let Value::Obj(id) = *of else {
        return Ok(None);
    };
    if let Kind::List(all) = &vm.heap.obj(id).kind
        && let Some(v) = all.get(at)
        && !matches!(v, Value::Hole)
    {
        return Ok(Some(v.clone()));
    }
    vm.spend()?;
    let key = vm.to_key(&Value::Num(at as f64))?;
    match vm.has(id, key)? {
        true => vm.get_on(id, key, of).map(Some),
        false => Ok(None),
    }
}

fn need_function(vm: &mut Vm, a: Args, at: usize) -> Res {
    let f = vm.arg(a, at);
    if !vm.is_callable(&f) {
        let f = show(vm, &f);
        return vm.type_error(&alloc::format!("{f} is not a function"));
    }
    Ok(f)
}

/// The items of a list that may be worked on straight.
fn own_items<'a>(vm: &'a mut Vm, of: &Value) -> Option<&'a mut Vec<Value>> {
    let Value::Obj(id) = *of else {
        return None;
    };
    let obj = vm.heap.obj_mut(id);
    if !obj.open || !obj.props.slots.is_empty() {
        return None;
    }
    match &mut obj.kind {
        Kind::List(all) => Some(all),
        _ => None,
    }
}

fn whole_items(vm: &mut Vm, of: &Value) -> Option<Vec<Value>> {
    let all = own_items(vm, of)?;
    let whole = !all.iter().any(|v| matches!(v, Value::Hole));
    whole.then(|| all.clone())
}

fn set_at(vm: &mut Vm, of: &Value, at: usize, v: &Value) -> Res<()> {
    vm.spend()?;
    let key = vm.to_key(&Value::Num(at as f64))?;
    vm.set(of, key, v, true)
}

fn drop_at(vm: &mut Vm, of: &Value, at: usize) -> Res<()> {
    let key = vm.to_key(&Value::Num(at as f64))?;
    if let Value::Obj(id) = of
        && !vm.delete(*id, key)?
    {
        return vm.type_error("Cannot delete property of object");
    }
    Ok(())
}

fn set_len(vm: &mut Vm, of: &Value, len: usize) -> Res<()> {
    vm.set(of, Key::Name(n::length), &Value::Num(len as f64), true)
}

/// A list of the same class as `this`, when that is one of the script's own.
fn made_like(vm: &mut Vm, this: &Value, all: Vec<Value>) -> Res {
    if let Value::Obj(id) = this
        && vm.heap.obj(*id).proto != vm.p.list
        && vm.is_list(this)
    {
        let by = vm.get_name(this, n::constructor)?;
        if let Value::Obj(_) = by {
            let by = vm.get(&by, Key::Sym(sym::SPECIES))?;
            if vm.is_maker(&by) {
                let list = vm.construct(&by, &[Value::Num(0.0)], &by)?;
                for (at, v) in all.iter().enumerate() {
                    set_at(vm, &list, at, v)?;
                }
                return Ok(list);
            }
        }
    }
    Ok(vm.list(all))
}

fn array(vm: &mut Vm, a: Args) -> Res {
    let all = match (a.len, vm.arg(a, 0)) {
        (1, Value::Num(len)) => {
            if len < 0.0 || len > 4_294_967_295.0 || super::math::trunc(len) != len {
                return vm.fail(Err::Range, "Invalid array length");
            }
            vm.need((len as usize).saturating_mul(16))?;
            alloc::vec![Value::Hole; len as usize]
        }
        _ => vm.args(a, 0),
    };
    let proto = vm.new_proto(vm.p.list)?;
    Ok(Value::Obj(vm.make(proto, Kind::List(all))))
}

fn from(vm: &mut Vm, a: Args) -> Res {
    let (this, of, f, me) = (vm.this(a), vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let maps = !matches!(f, Value::Undef);
    if maps && !vm.is_callable(&f) {
        let f = show(vm, &f);
        return vm.type_error(&alloc::format!("{f} is not a function"));
    }
    if let Value::Undef | Value::Null = of {
        let of = show(vm, &of);
        return vm.type_error(&alloc::format!("{of} is not iterable"));
    }
    let goes = vm.get_method(&of, Key::Sym(sym::ITERATOR))?.is_some();
    let mut all = Vec::new();
    let mut add = |vm: &mut Vm, v: Value| -> Res<bool> {
        let v = match maps {
            true => vm.call(&f, &me, &[v, Value::Num(all.len() as f64)])?,
            false => v,
        };
        vm.keep(&v);
        all.push(v);
        Ok(true)
    };
    if goes {
        each(vm, &of, add)?;
    } else {
        let of = Value::Obj(vm.to_obj(&of)?);
        for at in 0..vm.length_of(&of)? {
            let v = item(vm, &of, at)?;
            add(vm, v)?;
        }
    }
    own_class(vm, &this, all)
}

/// A list made by `this`, which is `Array` or a class that extends it.
fn own_class(vm: &mut Vm, this: &Value, all: Vec<Value>) -> Res {
    let list = vm.list(all);
    if let Value::Obj(_) = this
        && vm.is_maker(this)
        && let Value::Obj(proto) = vm.get_name(this, n::prototype)?
        && let Value::Obj(id) = list
    {
        vm.heap.obj_mut(id).proto = proto;
    }
    Ok(list)
}

fn push(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let args = vm.args(a, 0);
    if let Some(all) = own_items(vm, &this) {
        let had = all.capacity();
        all.extend(args);
        let (len, more) = (all.len(), all.capacity() - had);
        vm.need(more * 16)?;
        return Ok(Value::Num(len as f64));
    }
    let (this, len) = this_len(vm, a)?;
    for (at, v) in args.iter().enumerate() {
        set_at(vm, &this, len + at, v)?;
    }
    set_len(vm, &this, len + args.len())?;
    Ok(Value::Num((len + args.len()) as f64))
}

fn pop(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    if let Some(all) = own_items(vm, &this) {
        return Ok(match all.pop() {
            None | Some(Value::Hole) => Value::Undef,
            Some(v) => v,
        });
    }
    let (this, len) = this_len(vm, a)?;
    if len == 0 {
        set_len(vm, &this, 0)?;
        return Ok(Value::Undef);
    }
    let v = item(vm, &this, len - 1)?;
    drop_at(vm, &this, len - 1)?;
    set_len(vm, &this, len - 1)?;
    Ok(v)
}

fn shift(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    if let Some(all) = own_items(vm, &this) {
        if all.is_empty() {
            return Ok(Value::Undef);
        }
        return Ok(match all.remove(0) {
            Value::Hole => Value::Undef,
            v => v,
        });
    }
    let (this, len) = this_len(vm, a)?;
    if len == 0 {
        set_len(vm, &this, 0)?;
        return Ok(Value::Undef);
    }
    let first = item(vm, &this, 0)?;
    for at in 1..len {
        match at_if(vm, &this, at)? {
            Some(v) => set_at(vm, &this, at - 1, &v)?,
            None => drop_at(vm, &this, at - 1)?,
        }
    }
    drop_at(vm, &this, len - 1)?;
    set_len(vm, &this, len - 1)?;
    Ok(first)
}

fn unshift(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let args = vm.args(a, 0);
    if let Some(all) = own_items(vm, &this) {
        all.splice(0..0, args);
        return Ok(Value::Num(all.len() as f64));
    }
    let (this, len) = this_len(vm, a)?;
    let more = args.len();
    for at in (0..len).rev() {
        match at_if(vm, &this, at)? {
            Some(v) => set_at(vm, &this, at + more, &v)?,
            None => drop_at(vm, &this, at + more)?,
        }
    }
    for (at, v) in args.iter().enumerate() {
        set_at(vm, &this, at, v)?;
    }
    set_len(vm, &this, len + more)?;
    Ok(Value::Num((len + more) as f64))
}

fn slice(vm: &mut Vm, a: Args) -> Res {
    let (this, len) = this_len(vm, a)?;
    let (from, to) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = vm.to_place(&from, len, 0)?;
    let to = vm.to_place(&to, len, len)?.max(from);
    if let Some(all) = own_items(vm, &this) {
        let part = all[from.min(all.len())..to.min(all.len())].to_vec();
        return made_like(vm, &this, part);
    }
    let mut all = Vec::new();
    for at in from..to {
        all.push(at_if(vm, &this, at)?.unwrap_or(Value::Hole));
    }
    made_like(vm, &this, all)
}

fn splice(vm: &mut Vm, a: Args) -> Res {
    let (this, len) = this_len(vm, a)?;
    let from = vm.arg(a, 0);
    let from = vm.to_place(&from, len, 0)?;
    let count = match a.len {
        0 => 0,
        1 => len - from,
        _ => {
            let count = vm.arg(a, 1);
            vm.to_whole(&count)?.clamp(0.0, (len - from) as f64) as usize
        }
    };
    let new = vm.args(a, 2);
    if let Some(all) = own_items(vm, &this)
        && all.len() == len
    {
        let gone: Vec<Value> = all.splice(from..from + count, new).collect();
        return made_like(vm, &this, gone);
    }
    let mut all = Vec::new();
    for at in 0..len {
        all.push(at_if(vm, &this, at)?.unwrap_or(Value::Hole));
    }
    let gone: Vec<Value> = all.splice(from..from + count, new).collect();
    for (at, v) in all.iter().enumerate().skip(from) {
        match v {
            Value::Hole => drop_at(vm, &this, at)?,
            v => set_at(vm, &this, at, v)?,
        }
    }
    for at in all.len()..len {
        drop_at(vm, &this, at)?;
    }
    set_len(vm, &this, all.len())?;
    made_like(vm, &this, gone)
}

fn concat(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let this = Value::Obj(vm.to_obj(&this)?);
    let mut all = Vec::new();
    let mut parts = Vec::from([this.clone()]);
    parts.extend(vm.args(a, 0));
    for part in parts {
        let mut spreads = vm.is_list(&part);
        if let Value::Obj(_) = part {
            match vm.get(&part, Key::Sym(sym::IS_SPREADABLE))? {
                Value::Undef => {}
                v => spreads = vm.truthy(&v),
            }
        }
        if !spreads {
            all.push(part);
            continue;
        }
        if let Some(items) = own_items(vm, &part) {
            all.extend_from_slice(items);
            continue;
        }
        for at in 0..vm.length_of(&part)? {
            all.push(at_if(vm, &part, at)?.unwrap_or(Value::Hole));
        }
    }
    made_like(vm, &this, all)
}

fn join_with(vm: &mut Vm, this: &Value, len: usize, by: &Text) -> Res {
    if let Value::Obj(id) = this {
        // One that has itself in it says nothing the second time.
        if vm.joining.contains(id) {
            return Ok(vm.text(""));
        }
        vm.joining.push(*id);
    }
    let got = join_items(vm, this, len, by);
    vm.joining.pop();
    got
}

fn join_items(vm: &mut Vm, this: &Value, len: usize, by: &Text) -> Res {
    let mut parts: Vec<Text> = Vec::new();
    let mut size = 0;
    let mut wide = !matches!(by.flat(), super::text::Flat::Bytes(_));
    for at in 0..len {
        let v = item(vm, this, at)?;
        let text = match v {
            Value::Undef | Value::Null => Text::empty(),
            v => vm.to_text(&v)?,
        };
        size += text.len() + by.len();
        if size > super::text::LONGEST {
            return vm.fail(Err::Range, "Invalid string length");
        }
        wide |= !matches!(text.flat(), super::text::Flat::Bytes(_));
        parts.push(text);
    }
    vm.need(size * if wide { 2 } else { 1 })?;
    if !wide {
        let mut out: Vec<u8> = Vec::with_capacity(size);
        for (at, part) in parts.iter().enumerate() {
            for text in [(at > 0).then_some(by), Some(part)].into_iter().flatten() {
                if let super::text::Flat::Bytes(b) = text.flat() {
                    out.extend_from_slice(b);
                }
            }
        }
        return Ok(Value::Str(Text::from_bytes(out)));
    }
    let mut out: Vec<u16> = Vec::with_capacity(size);
    for (at, part) in parts.iter().enumerate() {
        if at > 0 {
            out.extend(by.units());
        }
        out.extend(part.units());
    }
    Ok(Value::Str(Text::from_units(out)))
}

fn join(vm: &mut Vm, a: Args) -> Res {
    let (this, len) = this_len(vm, a)?;
    let by = match vm.arg(a, 0) {
        Value::Undef => Text::from(","),
        v => vm.to_text(&v)?,
    };
    join_with(vm, &this, len, &by)
}

fn to_string(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let f = vm.get_name(&this, n::join)?;
    if vm.is_callable(&f) {
        return vm.call(&f, &this, &[]);
    }
    let text = show(vm, &this);
    Ok(vm.text(&text))
}

fn reverse(vm: &mut Vm, a: Args) -> Res {
    let (this, len) = this_len(vm, a)?;
    if let Some(all) = own_items(vm, &this) {
        all.reverse();
        return Ok(this);
    }
    for at in 0..len / 2 {
        let other = len - 1 - at;
        let (x, y) = (at_if(vm, &this, at)?, at_if(vm, &this, other)?);
        for (to, v) in [(at, y), (other, x)] {
            match v {
                Some(v) => set_at(vm, &this, to, &v)?,
                None => drop_at(vm, &this, to)?,
            }
        }
    }
    Ok(this)
}

/// `indexOf`, and with `nan` as `includes` has it.
fn index_of(vm: &mut Vm, a: Args, nan: bool) -> Res<Option<usize>> {
    let (this, len) = this_len(vm, a)?;
    let (v, from) = (vm.arg(a, 0), vm.arg(a, 1));
    let from = vm.to_place(&from, len, 0)?;
    if let Value::Obj(id) = this
        && let Kind::List(all) = &vm.heap.obj(id).kind
    {
        let same = |x: &Value| match (x, nan) {
            (Value::Hole, false) => false,
            (x, true) => vm.same_key(x, &v),
            (x, false) => vm.same(x, &v),
        };
        return Ok(all.iter().skip(from).position(same).map(|at| at + from));
    }
    for at in from..len {
        let x = match nan {
            true => Some(item(vm, &this, at)?),
            false => at_if(vm, &this, at)?,
        };
        if let Some(x) = x
            && (vm.same(&x, &v) || (nan && vm.same_key(&x, &v)))
        {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

fn place(at: Option<usize>) -> Value {
    Value::Num(at.map_or(-1.0, |at| at as f64))
}

fn last_index_of(vm: &mut Vm, a: Args) -> Res {
    let (this, len) = this_len(vm, a)?;
    let v = vm.arg(a, 0);
    let mut end = len as f64;
    if a.len > 1 {
        let from = vm.arg(a, 1);
        let from = vm.to_whole(&from)?;
        end = if from < 0.0 {
            len as f64 + from + 1.0
        } else {
            (from + 1.0).min(len as f64)
        };
    }
    for at in (0..end.max(0.0) as usize).rev() {
        if let Some(x) = at_if(vm, &this, at)?
            && vm.same(&x, &v)
        {
            return Ok(Value::Num(at as f64));
        }
    }
    Ok(Value::Num(-1.0))
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Each,
    Map,
    Filter,
    Some,
    Every,
}

/// What asks a function about each that is there.
fn ask_each(vm: &mut Vm, a: Args, way: Way) -> Res {
    let (this, len) = this_len(vm, a)?;
    let f = need_function(vm, a, 0)?;
    let me = vm.arg(a, 1);
    let mut out = Vec::new();
    for at in 0..len {
        let Some(v) = at_if(vm, &this, at)? else {
            if way == Way::Map {
                out.push(Value::Hole);
            }
            continue;
        };
        let got = vm.call(&f, &me, &[v.clone(), Value::Num(at as f64), this.clone()])?;
        match way {
            Way::Each => {}
            Way::Map => out.push(got),
            Way::Filter => {
                if vm.truthy(&got) {
                    vm.keep(&v);
                    out.push(v);
                }
            }
            Way::Some if vm.truthy(&got) => return Ok(Value::Bool(true)),
            Way::Every if !vm.truthy(&got) => return Ok(Value::Bool(false)),
            _ => {}
        }
    }
    match way {
        Way::Each => Ok(Value::Undef),
        Way::Map | Way::Filter => made_like(vm, &this, out),
        way => Ok(Value::Bool(way == Way::Every)),
    }
}

/// `find` and its like: the first, or the last, that the function says yes to.
fn find(vm: &mut Vm, a: Args, last: bool, place: bool) -> Res {
    let (this, len) = this_len(vm, a)?;
    let f = need_function(vm, a, 0)?;
    let me = vm.arg(a, 1);
    for step in 0..len {
        let at = if last { len - 1 - step } else { step };
        let v = item(vm, &this, at)?;
        let got = vm.call(&f, &me, &[v.clone(), Value::Num(at as f64), this.clone()])?;
        if vm.truthy(&got) {
            return Ok(if place { Value::Num(at as f64) } else { v });
        }
    }
    Ok(if place {
        Value::Num(-1.0)
    } else {
        Value::Undef
    })
}

fn reduce(vm: &mut Vm, a: Args, right: bool) -> Res {
    let (this, len) = this_len(vm, a)?;
    let f = need_function(vm, a, 0)?;
    let mut sum = (a.len > 1).then(|| vm.arg(a, 1));
    for step in 0..len {
        let at = if right { len - 1 - step } else { step };
        let Some(v) = at_if(vm, &this, at)? else {
            continue;
        };
        sum = Some(match sum {
            None => v,
            Some(sum) => vm.call(
                &f,
                &Value::Undef,
                &[sum, v, Value::Num(at as f64), this.clone()],
            )?,
        });
    }
    match sum {
        Some(sum) => Ok(sum),
        None => vm.type_error("Reduce of empty array with no initial value"),
    }
}

/// Sorts so that what is alike stays in order; the function may throw.
pub fn sorted(vm: &mut Vm, mut all: Vec<Value>, f: &Value) -> Res<Vec<Value>> {
    for v in &all {
        vm.keep(v);
    }
    let missing = all.iter().filter(|v| matches!(v, Value::Undef)).count();
    all.retain(|v| !matches!(v, Value::Undef));
    if let Value::Undef = f {
        let mut texts: Vec<(Text, Value)> = Vec::with_capacity(all.len());
        for v in all {
            texts.push((vm.to_text(&v)?, v));
        }
        texts.sort_by(|a, b| a.0.cmp(&b.0));
        all = texts.into_iter().map(|t| t.1).collect();
    } else {
        // Runs that grow twice as long each time are put together.
        let mut size = 1;
        let len = all.len();
        while size < len {
            let mut out = Vec::with_capacity(len);
            let mut from = 0;
            while from < len {
                let middle = (from + size).min(len);
                let end = (from + 2 * size).min(len);
                let (mut i, mut j) = (from, middle);
                while i < middle && j < end {
                    let got = vm.call(f, &Value::Undef, &[all[i].clone(), all[j].clone()])?;
                    let got = match got {
                        Value::Num(v) => v,
                        v => vm.to_num(&v)?,
                    };
                    let second = got.partial_cmp(&0.0) == Some(Ordering::Greater);
                    out.push(core::mem::replace(
                        &mut all[if second { j } else { i }],
                        Value::Undef,
                    ));
                    if second { j += 1 } else { i += 1 }
                }
                for at in (i..middle).chain(j..end) {
                    out.push(core::mem::replace(&mut all[at], Value::Undef));
                }
                from = end;
            }
            all = out;
            size *= 2;
        }
    }
    all.extend(core::iter::repeat_n(Value::Undef, missing));
    Ok(all)
}

fn check_order(vm: &mut Vm, a: Args) -> Res {
    let f = vm.arg(a, 0);
    if !matches!(f, Value::Undef) && !vm.is_callable(&f) {
        return vm.type_error("The comparison function must be either a function or undefined");
    }
    Ok(f)
}

fn sort(vm: &mut Vm, a: Args) -> Res {
    let f = check_order(vm, a)?;
    let (this, len) = this_len(vm, a)?;
    let all = match whole_items(vm, &this) {
        Some(all) => all,
        None => {
            let mut all = Vec::new();
            for at in 0..len {
                all.extend(at_if(vm, &this, at)?);
            }
            all
        }
    };
    let all = sorted(vm, all, &f)?;
    if let Some(items) = own_items(vm, &this)
        && items.len() == all.len()
    {
        *items = all;
        return Ok(this);
    }
    for (at, v) in all.iter().enumerate() {
        set_at(vm, &this, at, v)?;
    }
    for at in all.len()..len {
        drop_at(vm, &this, at)?;
    }
    Ok(this)
}

fn copied(vm: &mut Vm, a: Args) -> Res<Vec<Value>> {
    let (this, len) = this_len(vm, a)?;
    (0..len).map(|at| item(vm, &this, at)).collect()
}

fn flat_into(vm: &mut Vm, of: &Value, depth: f64, out: &mut Vec<Value>) -> Res<()> {
    for at in 0..vm.length_of(of)? {
        let Some(v) = at_if(vm, of, at)? else {
            continue;
        };
        if depth >= 1.0 && vm.is_list(&v) {
            if out.len() > 1 << 26 || depth < -200.0 {
                return vm.fail(Err::Range, "Invalid array length");
            }
            flat_into(vm, &v, depth - 1.0, out)?;
        } else {
            out.push(v);
        }
    }
    Ok(())
}

fn fill(vm: &mut Vm, a: Args) -> Res {
    let (this, len) = this_len(vm, a)?;
    let (v, from, to) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let from = vm.to_place(&from, len, 0)?;
    let to = vm.to_place(&to, len, len)?;
    if let Some(all) = own_items(vm, &this) {
        for slot in all.iter_mut().take(to).skip(from) {
            *slot = v.clone();
        }
        return Ok(this);
    }
    for at in from..to {
        set_at(vm, &this, at, &v)?;
    }
    Ok(this)
}

fn copy_within(vm: &mut Vm, a: Args) -> Res {
    let (this, len) = this_len(vm, a)?;
    let (to, from, end) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
    let to = vm.to_place(&to, len, 0)?;
    let from = vm.to_place(&from, len, 0)?;
    let end = vm.to_place(&end, len, len)?;
    let mut part = Vec::new();
    for at in from..end {
        part.push(at_if(vm, &this, at)?);
    }
    for (at, v) in part.into_iter().enumerate().take(len - to) {
        match v {
            Some(v) => set_at(vm, &this, to + at, &v)?,
            None => drop_at(vm, &this, to + at)?,
        }
    }
    Ok(this)
}

/// An iterator over a list, text, map or set.
pub fn iter(vm: &mut Vm, of: Value, kind: IterKind, gives: Gives) -> Value {
    let proto = vm.p.iters[kind as usize];
    let made = Kind::Iter(Box::new(Iter {
        of,
        at: 0,
        gives,
        kind,
    }));
    Value::Obj(vm.make(proto, made))
}

fn iter_list(vm: &mut Vm, a: Args, gives: Gives) -> Res {
    let this = vm.this(a);
    let this = Value::Obj(vm.to_obj(&this)?);
    Ok(iter(vm, this, IterKind::List, gives))
}

fn iter_next(vm: &mut Vm, a: Args) -> Res {
    let this = vm.this(a);
    let Value::Obj(id) = this else {
        return vm.type_error("next method called on incompatible receiver");
    };
    let Some((key, v)) = iter_step(vm, id)? else {
        return Ok(vm.step(Value::Undef, true));
    };
    let gives = match &vm.heap.obj(id).kind {
        Kind::Iter(i) => i.gives,
        _ => Gives::Values,
    };
    let v = match gives {
        Gives::Keys => key,
        Gives::Values => v,
        Gives::Both => vm.list(Vec::from([key, v])),
    };
    Ok(vm.step(v, false))
}

/// The next, as its key and value.
pub fn iter_step(vm: &mut Vm, id: Id) -> Res<Option<(Value, Value)>> {
    let Kind::Iter(i) = &vm.heap.obj(id).kind else {
        return vm.type_error("next method called on incompatible receiver");
    };
    let (of, mut at, gives, kind) = (i.of.clone(), i.at, i.gives, i.kind);
    let mut got: Option<(Value, Value)> = None;
    match (kind, &of) {
        (_, Value::Undef) => {}
        (IterKind::List, of) => {
            if at < vm.length_of(of)? {
                let v = match gives {
                    Gives::Keys => Value::Undef,
                    _ => item(vm, of, at)?,
                };
                got = Some((Value::Num(at as f64), v));
                at += 1;
            }
        }
        (IterKind::Text, Value::Str(text)) => {
            if at < text.len() {
                let len = text.point_at(at).1;
                got = Some((Value::Undef, Value::Str(text.part(at, at + len))));
                at += len;
            }
        }
        (IterKind::Map | IterKind::Set, Value::Obj(of)) => {
            if let Kind::Map(e) | Kind::Set(e) = &vm.heap.obj(*of).kind {
                while at < e.all.len() && got.is_none() {
                    got = e.all[at].clone();
                    at += 1;
                }
            }
        }
        _ => {}
    }
    if let Kind::Iter(i) = &mut vm.heap.obj_mut(id).kind {
        i.at = at;
        if got.is_none() {
            i.of = Value::Undef;
        }
    }
    Ok(got)
}

/// `Iterator.prototype` has what lists have, done as far as is asked for.
fn set_up_iterators(vm: &mut Vm) {
    let proto = vm.p.iterator;
    let me: Native = |vm, a| Ok(vm.this(a));
    vm.method_sym(proto, sym::ITERATOR, "[Symbol.iterator]", 0, me);
    let other = vm.p.async_iterator;
    vm.method_sym(other, sym::ASYNC_ITERATOR, "[Symbol.asyncIterator]", 0, me);
    for (at, name) in [
        "Array Iterator",
        "String Iterator",
        "Map Iterator",
        "Set Iterator",
        "RegExp String Iterator",
    ]
    .into_iter()
    .enumerate()
    {
        let proto = vm.p.iters[at];
        let next = vm.method(proto, "next", 0, iter_next);
        if at == 0 {
            vm.p.list_next = next;
        }
        tag(vm, proto, name);
    }
    maker(
        vm,
        "Iterator",
        0,
        |vm, _| {
            let proto = vm.new_proto(vm.p.iterator)?;
            Ok(Value::Obj(vm.make(proto, Kind::Plain)))
        },
        proto,
    );
    vm.method(proto, "toArray", 0, |vm, a| {
        let this = vm.this(a);
        let all = gather(vm, &this)?;
        Ok(vm.list(all))
    });
    vm.method(proto, "forEach", 1, |vm, a| {
        let (this, f) = (vm.this(a), need_function(vm, a, 0)?);
        let mut at = 0.0;
        each(vm, &this, |vm, v| {
            vm.call(&f, &Value::Undef, &[v, Value::Num(at)])?;
            at += 1.0;
            Ok(true)
        })?;
        Ok(Value::Undef)
    });
    vm.method(proto, "reduce", 1, |vm, a| {
        let (this, f) = (vm.this(a), need_function(vm, a, 0)?);
        let mut sum = (a.len > 1).then(|| vm.arg(a, 1));
        each(vm, &this, |vm, v| {
            sum = Some(match sum.take() {
                None => v,
                Some(sum) => vm.call(&f, &Value::Undef, &[sum, v])?,
            });
            Ok(true)
        })?;
        match sum {
            Some(sum) => Ok(sum),
            None => vm.type_error("Reduce of a done iterator with no initial value"),
        }
    });
    vm.method(proto, "some", 1, |vm, a| {
        iter_ask(vm, a, true).map(|v| Value::Bool(v.is_some()))
    });
    vm.method(proto, "every", 1, |vm, a| {
        iter_ask(vm, a, false).map(|v| Value::Bool(v.is_none()))
    });
    vm.method(proto, "find", 1, |vm, a| {
        Ok(iter_ask(vm, a, true)?.unwrap_or(Value::Undef))
    });
}

/// The first that the function says `wanted` to.
fn iter_ask(vm: &mut Vm, a: Args, wanted: bool) -> Res<Option<Value>> {
    let (this, f) = (vm.this(a), need_function(vm, a, 0)?);
    let mut found = None;
    each(vm, &this, |vm, v| {
        let got = vm.call(&f, &Value::Undef, core::slice::from_ref(&v))?;
        if vm.truthy(&got) == wanted {
            found = Some(v);
            return Ok(false);
        }
        Ok(true)
    })?;
    Ok(found)
}

pub fn set_up(vm: &mut Vm) {
    set_up_iterators(vm);
    let proto = vm.p.list;
    let f = maker(vm, "Array", 1, array, proto);
    species(vm, f);
    vm.method(f, "isArray", 1, |vm, a| {
        Ok(Value::Bool(vm.is_list(&vm.arg(a, 0))))
    });
    vm.method(f, "from", 1, from);
    vm.method(f, "of", 0, |vm, a| {
        let (this, all) = (vm.this(a), vm.args(a, 0));
        own_class(vm, &this, all)
    });
    let methods: &[(&str, u32, Native)] = &[
        ("push", 1, push),
        ("pop", 0, pop),
        ("shift", 0, shift),
        ("unshift", 1, unshift),
        ("slice", 2, slice),
        ("splice", 2, splice),
        ("concat", 1, concat),
        ("join", 1, join),
        ("toString", 0, to_string),
        ("toLocaleString", 0, |vm, a| {
            let mut all = Vec::new();
            let told = [vm.arg(a, 0), vm.arg(a, 1)];
            for v in copied(vm, a)? {
                all.push(match v {
                    Value::Undef | Value::Null => v,
                    v => {
                        let key = vm.key("toLocaleString");
                        let f = vm.get(&v, key)?;
                        vm.call(&f, &v, &told)?
                    }
                });
            }
            let len = all.len();
            let all = vm.list(all);
            join_with(vm, &all, len, &Text::from(","))
        }),
        ("reverse", 0, reverse),
        ("indexOf", 1, |vm, a| index_of(vm, a, false).map(place)),
        ("lastIndexOf", 1, last_index_of),
        ("includes", 1, |vm, a| {
            Ok(Value::Bool(index_of(vm, a, true)?.is_some()))
        }),
        ("forEach", 1, |vm, a| ask_each(vm, a, Way::Each)),
        ("map", 1, |vm, a| ask_each(vm, a, Way::Map)),
        ("filter", 1, |vm, a| ask_each(vm, a, Way::Filter)),
        ("some", 1, |vm, a| ask_each(vm, a, Way::Some)),
        ("every", 1, |vm, a| ask_each(vm, a, Way::Every)),
        ("find", 1, |vm, a| find(vm, a, false, false)),
        ("findIndex", 1, |vm, a| find(vm, a, false, true)),
        ("findLast", 1, |vm, a| find(vm, a, true, false)),
        ("findLastIndex", 1, |vm, a| find(vm, a, true, true)),
        ("reduce", 1, |vm, a| reduce(vm, a, false)),
        ("reduceRight", 1, |vm, a| reduce(vm, a, true)),
        ("sort", 1, sort),
        ("fill", 1, fill),
        ("copyWithin", 2, copy_within),
        ("flat", 0, |vm, a| {
            let (this, _) = this_len(vm, a)?;
            let depth = match vm.arg(a, 0) {
                Value::Undef => 1.0,
                v => vm.to_whole(&v)?,
            };
            let mut out = Vec::new();
            flat_into(vm, &this, depth, &mut out)?;
            Ok(vm.list(out))
        }),
        ("flatMap", 1, |vm, a| {
            let all = ask_each(vm, a, Way::Map)?;
            let mut out = Vec::new();
            flat_into(vm, &all, 1.0, &mut out)?;
            Ok(vm.list(out))
        }),
        ("at", 1, |vm, a| {
            let (this, len) = this_len(vm, a)?;
            let at = vm.arg(a, 0);
            let at = vm.to_whole(&at)?;
            let at = if at < 0.0 { at + len as f64 } else { at };
            match at >= 0.0 && at < len as f64 {
                true => item(vm, &this, at as usize),
                false => Ok(Value::Undef),
            }
        }),
        ("keys", 0, |vm, a| iter_list(vm, a, Gives::Keys)),
        ("entries", 0, |vm, a| iter_list(vm, a, Gives::Both)),
        ("toReversed", 0, |vm, a| {
            let mut all = copied(vm, a)?;
            all.reverse();
            Ok(vm.list(all))
        }),
        ("toSorted", 1, |vm, a| {
            let f = check_order(vm, a)?;
            let all = copied(vm, a)?;
            let all = sorted(vm, all, &f)?;
            Ok(vm.list(all))
        }),
        ("toSpliced", 2, |vm, a| {
            let mut all = copied(vm, a)?;
            let (from, count) = (vm.arg(a, 0), vm.arg(a, 1));
            let from = vm.to_place(&from, all.len(), 0)?;
            let count = match a.len {
                0 => 0,
                1 => all.len() - from,
                _ => vm.to_whole(&count)?.clamp(0.0, (all.len() - from) as f64) as usize,
            };
            all.splice(from..from + count, vm.args(a, 2));
            Ok(vm.list(all))
        }),
        ("with", 2, |vm, a| {
            let mut all = copied(vm, a)?;
            let at = vm.arg(a, 0);
            let at = vm.to_whole(&at)?;
            let at = if at < 0.0 { at + all.len() as f64 } else { at };
            if at < 0.0 || at >= all.len() as f64 {
                return vm.fail(Err::Range, "Invalid index");
            }
            all[at as usize] = vm.arg(a, 1);
            Ok(vm.list(all))
        }),
    ];
    for (name, length, run) in methods {
        vm.method(proto, name, *length, *run);
    }
    let values = vm.method(proto, "values", 0, |vm, a| iter_list(vm, a, Gives::Values));
    vm.p.list_values = values;
    vm.define(proto, Key::Sym(sym::ITERATOR), Value::Obj(values), HIDDEN);
}
