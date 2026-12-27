// SPDX-License-Identifier: Apache-2.0
//! `Proxy`: an object that asks a script how it is to behave.

use alloc::vec::Vec;

use super::names::{Name, n};
use super::value::{ALL, Args, Id, Key, Kind, NONE, Res, Value, WRITE};
use super::vm::{Prop, Vm};

/// What it stands before, and the function of its handler for this, when there is one.
fn parts(vm: &mut Vm, id: Id, name: Name) -> Res<(Id, Value, Option<Value>)> {
    let Kind::Proxy(to, by) = vm.heap.obj(id).kind else {
        return Ok((NONE, Value::Undef, None));
    };
    if to == NONE {
        let name = vm.names.text(name).read();
        return vm.type_error(&alloc::format!(
            "Cannot perform '{name}' on a proxy that has been revoked"
        ));
    }
    let by = Value::Obj(by);
    let f = vm.get_method(&by, Key::Name(name))?;
    Ok((to, by, f))
}

pub fn get(vm: &mut Vm, id: Id, key: Key, me: &Value) -> Res {
    if let Key::Sym(s) = key
        && vm.syms[s as usize].private
    {
        return Ok(Value::Undef);
    }
    let (to, by, f) = parts(vm, id, n::get)?;
    match f {
        Some(f) => {
            let key = vm.key_value(key);
            vm.call(&f, &by, &[Value::Obj(to), key, me.clone()])
        }
        None => vm.get_on(to, key, me),
    }
}

pub fn set(vm: &mut Vm, id: Id, key: Key, v: &Value, me: &Value) -> Res<bool> {
    let (to, by, f) = parts(vm, id, n::set)?;
    match f {
        Some(f) => {
            let key = vm.key_value(key);
            let got = vm.call(&f, &by, &[Value::Obj(to), key, v.clone(), me.clone()])?;
            Ok(vm.truthy(&got))
        }
        None => vm.set_on(to, key, v, me),
    }
}

/// A plain property is set on a proxy that is what it is set for.
pub fn define(vm: &mut Vm, id: Id, key: Key, v: &Value) -> Res<bool> {
    let flags = match own_prop(vm, id, key)? {
        Some(prop) if prop.flags & WRITE == 0 => return Ok(false),
        Some(prop) => prop.flags,
        None => ALL,
    };
    let prop = Prop {
        value: v.clone(),
        flags,
    };
    define_prop(vm, id, key, &prop)
}

pub fn define_prop(vm: &mut Vm, id: Id, key: Key, prop: &Prop) -> Res<bool> {
    let (to, by, f) = parts(vm, id, n::define_property)?;
    match f {
        Some(f) => {
            let key = vm.key_value(key);
            let what = super::base::describe(vm, prop);
            let got = vm.call(&f, &by, &[Value::Obj(to), key, what])?;
            Ok(vm.truthy(&got))
        }
        None if matches!(vm.heap.obj(to).kind, Kind::Proxy(..)) => define_prop(vm, to, key, prop),
        None => {
            if vm.own_prop(to, key)?.is_none() && !vm.heap.obj(to).open {
                return Ok(false);
            }
            vm.define(to, key, prop.value.clone(), prop.flags);
            Ok(true)
        }
    }
}

pub fn has(vm: &mut Vm, id: Id, key: Key) -> Res<bool> {
    let (to, by, f) = parts(vm, id, n::has)?;
    match f {
        Some(f) => {
            let key = vm.key_value(key);
            let got = vm.call(&f, &by, &[Value::Obj(to), key])?;
            Ok(vm.truthy(&got))
        }
        None => vm.has(to, key),
    }
}

pub fn delete(vm: &mut Vm, id: Id, key: Key) -> Res<bool> {
    let (to, by, f) = parts(vm, id, n::delete_property)?;
    match f {
        Some(f) => {
            let key = vm.key_value(key);
            let got = vm.call(&f, &by, &[Value::Obj(to), key])?;
            Ok(vm.truthy(&got))
        }
        None => vm.delete(to, key),
    }
}

pub fn own_prop(vm: &mut Vm, id: Id, key: Key) -> Res<Option<Prop>> {
    let (to, by, f) = parts(vm, id, n::get_own_property_descriptor)?;
    let Some(f) = f else {
        return vm.own_prop(to, key);
    };
    let key = vm.key_value(key);
    match vm.call(&f, &by, &[Value::Obj(to), key])? {
        Value::Undef => Ok(None),
        what => super::base::read_descriptor(vm, &what, None).map(Some),
    }
}

pub fn own_keys(vm: &mut Vm, id: Id) -> Res<Vec<Key>> {
    let (to, by, f) = parts(vm, id, n::own_keys)?;
    let Some(f) = f else {
        return vm.own_keys(to);
    };
    let got = vm.call(&f, &by, &[Value::Obj(to)])?;
    let mut keys = Vec::new();
    for v in super::base::items(vm, &got)? {
        keys.push(vm.to_key(&v)?);
    }
    Ok(keys)
}

pub fn proto(vm: &mut Vm, id: Id) -> Res<Id> {
    let (to, by, f) = parts(vm, id, n::get_prototype_of)?;
    let Some(f) = f else {
        return vm.proto(to);
    };
    match vm.call(&f, &by, &[Value::Obj(to)])? {
        Value::Obj(id) => Ok(id),
        _ => Ok(NONE),
    }
}

pub fn call(vm: &mut Vm, id: Id, this: &Value, args: Vec<Value>) -> Res {
    let (to, by, f) = parts(vm, id, n::apply)?;
    match f {
        Some(f) => {
            let args = vm.list(args);
            vm.call(&f, &by, &[Value::Obj(to), this.clone(), args])
        }
        None => vm.call(&Value::Obj(to), this, &args),
    }
}

pub fn construct(vm: &mut Vm, id: Id, args: Vec<Value>, new_target: &Value) -> Res {
    let (to, by, f) = parts(vm, id, n::construct)?;
    match f {
        Some(f) => {
            let args = vm.list(args);
            let got = vm.call(&f, &by, &[Value::Obj(to), args, new_target.clone()])?;
            match got {
                Value::Obj(_) => Ok(got),
                _ => vm.type_error("proxy [[Construct]] must return an object"),
            }
        }
        None => {
            let to = Value::Obj(to);
            let target = match new_target {
                Value::Obj(t) if *t == id => to.clone(),
                t => t.clone(),
            };
            vm.construct(&to, &args, &target)
        }
    }
}

fn maker(vm: &mut Vm, a: Args) -> Res {
    if let Value::Undef = vm.new_target {
        return vm.type_error("Constructor Proxy requires 'new'");
    }
    make(vm, a)
}

fn make(vm: &mut Vm, a: Args) -> Res {
    let (Value::Obj(to), Value::Obj(by)) = (vm.arg(a, 0), vm.arg(a, 1)) else {
        return vm.type_error("Cannot create proxy with a non-object as target or handler");
    };
    Ok(Value::Obj(vm.make(NONE, Kind::Proxy(to, by))))
}

fn revocable(vm: &mut Vm, a: Args) -> Res {
    let proxy = make(vm, a)?;
    let kept = Vec::from([proxy.clone()]);
    let f = vm.own_with(super::text::Text::empty(), 0, revoke, false, kept);
    let id = vm.object();
    vm.put(id, n::proxy, proxy);
    vm.put(id, n::revoke, Value::Obj(f));
    Ok(Value::Obj(id))
}

fn revoke(vm: &mut Vm, a: Args) -> Res {
    if let Value::Obj(id) = vm.kept_of(a, 0) {
        vm.heap.obj_mut(id).kind = Kind::Proxy(NONE, NONE);
    }
    Ok(Value::Undef)
}

pub fn set_up(vm: &mut Vm) {
    let f = super::base::maker(vm, "Proxy", 2, maker, NONE);
    vm.method(f, "revocable", 2, revocable);
}
