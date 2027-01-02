// SPDX-License-Identifier: Apache-2.0
//! The machine: what is common to all it does. Reading and writing properties, making
//! one sort of value of another, calling functions, and errors.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::ast::Kind as FuncKind;
use super::big::Big;
use super::code::Script;
use super::names::{Name, Names, n};
use super::number;
use super::run::Frame;
use super::text::Text;
use super::value::{
    ALL, Args, Fault, HIDDEN, Heap, Id, Key, Kind, LIST, Marker, NONE, Native, Num, Own, Reaction,
    Res, State, Typed, Value, WRITE, as_index, see_reaction,
};

/// Symbols the language knows by itself.
pub mod sym {
    pub const ITERATOR: u32 = 0;
    pub const ASYNC_ITERATOR: u32 = 1;
    pub const HAS_INSTANCE: u32 = 2;
    pub const TO_PRIMITIVE: u32 = 3;
    pub const TO_STRING_TAG: u32 = 4;
    pub const SPECIES: u32 = 5;
    pub const MATCH: u32 = 6;
    pub const MATCH_ALL: u32 = 7;
    pub const REPLACE: u32 = 8;
    pub const SEARCH: u32 = 9;
    pub const SPLIT: u32 = 10;
    pub const UNSCOPABLES: u32 = 11;
    pub const IS_SPREADABLE: u32 = 12;
    pub const NAMES: [&str; 13] = [
        "iterator",
        "asyncIterator",
        "hasInstance",
        "toPrimitive",
        "toStringTag",
        "species",
        "match",
        "matchAll",
        "replace",
        "search",
        "split",
        "unscopables",
        "isConcatSpreadable",
    ];
}

/// Calls inside calls, and functions of the machine that call back inside each other.
pub const DEEPEST: usize = 6000;
/// The most calls, of the machine's own functions and back into scripts, inside each other.
const DEEPEST_OWN: u32 = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Err {
    Error,
    Type,
    Range,
    Syntax,
    Reference,
    Eval,
    Uri,
    Aggregate,
}

pub const ERRORS: [(Err, &str); 8] = [
    (Err::Error, "Error"),
    (Err::Type, "TypeError"),
    (Err::Range, "RangeError"),
    (Err::Syntax, "SyntaxError"),
    (Err::Reference, "ReferenceError"),
    (Err::Eval, "EvalError"),
    (Err::Uri, "URIError"),
    (Err::Aggregate, "AggregateError"),
];

/// What things of the language are made after.
#[derive(Debug, Default, Clone, Copy)]
pub struct Protos {
    pub object: Id,
    pub function: Id,
    pub list: Id,
    pub text: Id,
    pub num: Id,
    pub bool: Id,
    pub sym: Id,
    pub big: Id,
    pub errors: [Id; 8],
    pub regex: Id,
    pub date: Id,
    pub map: Id,
    pub set: Id,
    pub weak_map: Id,
    pub weak_set: Id,
    pub weak_ref: Id,
    pub promise: Id,
    pub iterator: Id,
    pub async_iterator: Id,
    pub iters: [Id; 5],
    pub generator: Id,
    pub async_generator: Id,
    pub generator_function: Id,
    pub async_function: Id,
    pub async_generator_function: Id,
    pub buffer: Id,
    pub view: Id,
    pub typed: [Id; 11],
    /// The usual answer to `instanceof`, and what a list is gone through by.
    pub has_instance: Id,
    pub list_values: Id,
    pub list_next: Id,
    /// `Promise` itself.
    pub promise_maker: Id,
    pub regex_exec: Id,
}

#[derive(Debug)]
pub struct Symbol {
    pub text: Option<Text>,
    pub private: bool,
}

/// Something to be done when what is being done is over.
#[derive(Debug)]
pub enum Job {
    React(Reaction, bool, Value),
    /// A promise was kept with something that has a `then` of its own.
    Follow(Id, Value, Value),
    Call(Value, Vec<Value>),
}

/// What the machine asks of the one that runs it.
/// A list is not made longer than this by what is put far out in it, or by its length.
const MOST_GAPS: usize = 1 << 22;

pub trait Host: core::any::Any {
    /// Milliseconds since 1970.
    fn now(&mut self) -> f64;
    /// `console`: the level and what is said.
    fn say(&mut self, level: &str, text: &str);
}

pub struct Vm {
    pub heap: Heap,
    pub names: Names,
    pub stack: Vec<Value>,
    pub frames: Vec<Frame>,
    pub global: Id,
    /// `let` and `const` of whole scripts: their box, and whether it is not to change.
    pub lex: BTreeMap<Name, (u32, bool)>,
    pub syms: Vec<Symbol>,
    pub shared_syms: Vec<(Text, u32)>,
    pub p: Protos,
    pub jobs: VecDeque<Job>,
    /// What functions of the machine's own hold while they work.
    pub kept: Vec<Value>,
    pub own_depth: u32,
    run_depth: u32,
    pub new_target: Value,
    /// Steps that are left before it is told to stop.
    pub fuel: u64,
    /// What `intl.js` gave, when a page has asked for any of it.
    pub intl: Option<u32>,
    /// The `import.meta` of each module that has asked for it, by its address.
    pub metas: Vec<(Text, u32)>,
    pub templates: BTreeMap<u32, Id>,
    pub template_count: u32,
    pub modules: Vec<super::module::Module>,
    /// What `import()` has asked for that the page has not seen to.
    /// The modules whose own are being run now, the innermost last.
    pub(crate) starting: Vec<usize>,
    pub wanted: Vec<super::module::Wanted>,
    /// Values the page holds, by number.
    pub held: Vec<Value>,
    pub held_free: Vec<u32>,
    pub random: u64,
    pub host: Box<dyn Host>,
    /// Promises that broke with nobody to hear it.
    pub unheard: Vec<Id>,
    /// Lists that are being made text of, so that one inside itself ends.
    pub joining: Vec<Id>,
    /// Text put together since the memory was last looked over.
    pub bytes_made: usize,
    /// The most bytes that may be held at once.
    pub room: usize,
}

impl core::fmt::Debug for Vm {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Vm({} objects)", self.heap.live())
    }
}

/// A property as it stands on an object.
#[derive(Debug, Clone)]
pub struct Prop {
    pub value: Value,
    pub flags: u8,
}

fn data(value: Value, flags: u8) -> Option<Prop> {
    Some(Prop { value, flags })
}

impl Vm {
    pub fn new(host: Box<dyn Host>) -> Self {
        let mut vm = Vm {
            heap: Heap::new(),
            names: Names::default(),
            stack: Vec::with_capacity(1024),
            frames: Vec::new(),
            global: 0,
            lex: BTreeMap::new(),
            syms: Vec::new(),
            shared_syms: Vec::new(),
            p: Protos::default(),
            jobs: VecDeque::new(),
            kept: Vec::new(),
            own_depth: 0,
            run_depth: 0,
            new_target: Value::Undef,
            fuel: u64::MAX,
            intl: None,
            metas: Vec::new(),
            templates: BTreeMap::new(),
            template_count: 0,
            modules: Vec::new(),
            starting: Vec::new(),
            wanted: Vec::new(),
            held: Vec::new(),
            held_free: Vec::new(),
            random: 0x9e37_79b9_7f4a_7c15,
            host,
            unheard: Vec::new(),
            joining: Vec::new(),
            bytes_made: 0,
            room: 256 << 20,
        };
        for name in sym::NAMES {
            vm.syms.push(Symbol {
                text: Some(Text::from(format!("Symbol.{name}"))),
                private: false,
            });
        }
        super::base::set_up(&mut vm);
        vm
    }

    // ----- making things -----

    /// A new object; held on to while a function of the machine's own works.
    pub fn make(&mut self, proto: Id, kind: Kind) -> Id {
        let id = self.heap.make(proto, kind);
        if self.own_depth > 0 {
            self.kept.push(Value::Obj(id));
        }
        id
    }

    pub fn keep(&mut self, v: &Value) {
        if let Value::Obj(_) = v {
            self.kept.push(v.clone());
        }
    }

    pub fn object(&mut self) -> Id {
        self.make(self.p.object, Kind::Plain)
    }

    pub fn list(&mut self, all: Vec<Value>) -> Value {
        Value::Obj(self.make(self.p.list, Kind::List(all)))
    }

    pub fn text(&mut self, text: &str) -> Value {
        Value::Str(Text::from(text))
    }

    /// A function of the machine's own.
    pub fn own(&mut self, name: &str, length: u32, run: Native) -> Id {
        let name = Text::from(name);
        self.own_with(name, length, run, false, Vec::new())
    }

    pub fn own_with(
        &mut self,
        name: Text,
        length: u32,
        run: Native,
        makes: bool,
        kept: Vec<Value>,
    ) -> Id {
        let own = Box::new(Own { run, makes, kept });
        let id = self.make(self.p.function, Kind::Own(own));
        let props = &mut self.heap.obj_mut(id).props;
        props.add(
            Key::Name(n::length),
            Value::Num(f64::from(length)),
            super::value::CHANGE,
        );
        props.add(Key::Name(n::name), Value::Str(name), super::value::CHANGE);
        id
    }

    /// Puts a method on an object, not seen when its properties are listed.
    pub fn method(&mut self, on: Id, name: &str, length: u32, run: Native) -> Id {
        let f = self.own(name, length, run);
        let key = Key::Name(self.names.of(name));
        self.define(on, key, Value::Obj(f), HIDDEN);
        f
    }

    pub fn method_sym(&mut self, on: Id, symbol: u32, name: &str, length: u32, run: Native) -> Id {
        let f = self.own(name, length, run);
        self.define(on, Key::Sym(symbol), Value::Obj(f), HIDDEN);
        f
    }

    pub fn getter(&mut self, on: Id, key: Key, name: &str, run: Native) {
        let f = self.own(&format!("get {name}"), 0, run);
        let pair = Value::Pair(Rc::new((Value::Obj(f), Value::Undef)));
        self.define(on, key, pair, super::value::CHANGE);
    }

    pub fn key(&mut self, name: &str) -> Key {
        Key::Name(self.names.of(name))
    }

    /// Sets a property as it is, whatever was there.
    pub fn define(&mut self, id: Id, key: Key, value: Value, flags: u8) {
        self.ripen(id, key);
        if let Key::Index(at) = key
            && flags == ALL
            && let Kind::List(all) | Kind::Arguments(all) = &mut self.heap.obj_mut(id).kind
        {
            let at = at as usize;
            if at < all.len() {
                all[at] = value;
                self.heap.obj_mut(id).props.remove(key);
                return;
            }
            if at < all.len() + 1024 {
                all.resize(at, Value::Hole);
                all.push(value);
                return;
            }
        }
        if let (Key::Index(at), Kind::List(all)) = (key, &mut self.heap.obj_mut(id).kind) {
            // Kept beside the list, which is as long as if it were in it.
            let at = at as usize;
            if at < all.len() {
                all[at] = Value::Hole;
            } else if at < MOST_GAPS {
                self.bytes_made += (at - all.len()) * 16;
                all.resize(at + 1, Value::Hole);
            }
        }
        self.heap.obj_mut(id).props.set(key, value, flags);
    }

    /// The same by name, seen by all.
    pub fn put(&mut self, id: Id, name: Name, value: Value) {
        self.heap.obj_mut(id).props.set(Key::Name(name), value, ALL);
    }

    pub fn put_text(&mut self, id: Id, name: &str, value: Value) {
        let name = self.names.of(name);
        self.put(id, name, value);
    }

    /// `{value, done}`
    pub fn step(&mut self, value: Value, done: bool) -> Value {
        let id = self.object();
        self.put(id, n::value, value);
        self.put(id, n::done, Value::Bool(done));
        Value::Obj(id)
    }

    /// Gives a function its `length`, `name` and `prototype`, when one of them is asked
    /// for: most functions never are.
    pub fn ripen(&mut self, id: Id, key: Key) {
        if !self.heap.obj(id).unripe
            || !matches!(
                key,
                Key::Name(n::length | n::name | n::prototype) | Key::Gone
            )
        {
            return;
        }
        self.heap.obj_mut(id).unripe = false;
        let Kind::Closure(c) = &self.heap.obj(id).kind else {
            return;
        };
        let code = c.code.clone();
        let only = super::value::CHANGE;
        let name = match code.name {
            n::star_default => n::kw_default,
            name => name,
        };
        let name = Value::Str(self.names.text(name).clone());
        let length = Value::Num(f64::from(code.length));
        let props = &mut self.heap.obj_mut(id).props;
        // One that was given a name of its own keeps it.
        let named = props.find(Key::Name(n::name)).is_some();
        props.add(Key::Name(n::length), length, only);
        if !named {
            props.add(Key::Name(n::name), name, only);
        }
        if code.is_generator {
            let proto = match code.is_async {
                true => self.p.async_generator,
                false => self.p.generator,
            };
            let proto = Value::Obj(self.heap.make(proto, Kind::Plain));
            let props = &mut self.heap.obj_mut(id).props;
            props.add(Key::Name(n::prototype), proto, WRITE);
        } else if code.kind == FuncKind::Plain && !code.is_async {
            let proto = self.heap.make(self.p.object, Kind::Plain);
            let props = &mut self.heap.obj_mut(proto).props;
            props.add(Key::Name(n::constructor), Value::Obj(id), HIDDEN);
            let props = &mut self.heap.obj_mut(id).props;
            props.add(Key::Name(n::prototype), Value::Obj(proto), WRITE);
        }
    }

    // ----- errors -----

    pub fn error(&mut self, kind: Err, message: &str) -> Id {
        let id = self.make(self.p.errors[kind as usize], Kind::Error);
        let text = Value::Str(Text::from(message));
        let key = Key::Name(n::message);
        self.heap.obj_mut(id).props.add(key, text, HIDDEN);
        self.add_stack(id);
        id
    }

    pub fn fail<T>(&mut self, kind: Err, message: &str) -> Res<T> {
        let id = self.error(kind, message);
        Err(Fault::Throw(Value::Obj(id)))
    }

    pub fn type_error<T>(&mut self, message: &str) -> Res<T> {
        self.fail(Err::Type, message)
    }

    /// Where it was made, in words.
    pub fn add_stack(&mut self, id: Id) {
        let mut text = self.name_error(id);
        let from = self.frames.len().saturating_sub(10);
        for at in (from..self.frames.len()).rev() {
            let frame = &self.frames[at];
            let code = frame.code.clone();
            let place = code.place(frame.pc.saturating_sub(1));
            let (line, column) = line_of(&code.script, place);
            let name = self.names.text(code.name).read();
            let url = code.script.url.read();
            text.push_str(&match name.is_empty() || name.starts_with('\0') {
                true => format!("\n    at {url}:{line}:{column}"),
                false => format!("\n    at {name} ({url}:{line}:{column})"),
            });
        }
        let text = Value::Str(Text::from(text));
        let props = &mut self.heap.obj_mut(id).props;
        props.set(Key::Name(n::stack), text, HIDDEN);
    }

    /// `TypeError: …`, without running anything of the script's.
    pub fn name_error(&self, id: Id) -> String {
        let find = |name: Name| {
            let mut at = id;
            while at != NONE {
                if let Some(slot) = self.heap.obj(at).props.get(Key::Name(name))
                    && let Value::Str(text) = &slot.value
                {
                    return text.read();
                }
                at = self.heap.obj(at).proto;
            }
            String::new()
        };
        let (name, message) = (find(n::name), find(n::message));
        match (name.is_empty(), message.is_empty()) {
            (true, _) => message,
            (_, true) => name,
            _ => format!("{name}: {message}"),
        }
    }

    /// A value in words for one who looks into what went wrong.
    pub fn words(&mut self, v: &Value) -> String {
        match v {
            Value::Str(text) => text.read(),
            Value::Obj(id) if matches!(self.heap.obj(*id).kind, Kind::Error) => {
                let stack = self.heap.obj(*id).props.get(Key::Name(n::stack));
                match stack.map(|s| s.value.clone()) {
                    Some(Value::Str(text)) => text.read(),
                    _ => self.name_error(*id),
                }
            }
            v => super::base::show(self, v),
        }
    }

    // ----- properties -----

    /// The property `key` of the object itself.
    pub fn own_prop(&mut self, id: Id, key: Key) -> Res<Option<Prop>> {
        self.ripen(id, key);
        let obj = self.heap.obj(id);
        match (&obj.kind, key) {
            (Kind::List(all) | Kind::Arguments(all), Key::Index(at)) => {
                if let Some(v) = all.get(at as usize)
                    && !matches!(v, Value::Hole)
                {
                    let v = v.clone();
                    return Ok(data(v, self.list_flags(id)));
                }
            }
            (Kind::List(all), Key::Name(n::length)) => {
                let flags = if self.is_fixed(id) { 0 } else { WRITE };
                return Ok(data(Value::Num(all.len() as f64), flags));
            }
            (Kind::Arguments(all), Key::Name(n::length)) if obj.props.find(key).is_none() => {
                return Ok(data(Value::Num(all.len() as f64), HIDDEN));
            }
            (Kind::Text(text), Key::Index(at)) => {
                if let Some(unit) = text.get(at as usize) {
                    return Ok(data(Value::Str(Text::from_unit(unit)), LIST));
                }
            }
            (Kind::Text(text), Key::Name(n::length)) => {
                return Ok(data(Value::Num(text.len() as f64), 0));
            }
            (Kind::Typed(t), Key::Index(at)) => {
                let t = *t;
                return Ok(self.typed_get(t, at as usize).and_then(|v| data(v, ALL)));
            }
            (Kind::Proxy(..), _) => return super::proxy::own_prop(self, id, key),
            _ => {}
        }
        Ok(self.heap.obj(id).props.get(key).map(|s| Prop {
            value: s.value.clone(),
            flags: s.flags,
        }))
    }

    /// A list that is frozen has a mark among its properties: rare, and so not in the way.
    pub fn is_fixed(&self, id: Id) -> bool {
        let obj = self.heap.obj(id);
        !obj.open && obj.props.find(Key::Name(n::kw_last)).is_some()
    }

    fn list_flags(&self, id: Id) -> u8 {
        if self.is_fixed(id) { LIST } else { ALL }
    }

    pub fn typed_get(&self, t: Typed, at: usize) -> Option<Value> {
        if at >= t.len {
            return None;
        }
        let Kind::Buffer(bytes) = &self.heap.obj(t.buffer).kind else {
            return None;
        };
        let from = t.from + at * t.num.size();
        let bytes = bytes.get(from..from + t.num.size())?;
        Some(read_num(t.num, bytes, true))
    }

    pub fn typed_set(&mut self, t: Typed, at: usize, v: &Value) -> Res<()> {
        let bytes = self.num_bytes(t.num, v)?;
        if at < t.len
            && let Kind::Buffer(all) = &mut self.heap.obj_mut(t.buffer).kind
        {
            let from = t.from + at * t.num.size();
            if let Some(to) = all.get_mut(from..from + t.num.size()) {
                to.copy_from_slice(&bytes[..t.num.size()]);
            }
        }
        Ok(())
    }

    /// A value as the bytes of such a number, the lowest first.
    pub fn num_bytes(&mut self, num: Num, v: &Value) -> Res<[u8; 8]> {
        let mut out = [0; 8];
        if matches!(num, Num::I64 | Num::U64) {
            return Ok(self.to_big(v)?.low64().to_le_bytes());
        }
        let v = self.to_num(v)?;
        match num {
            Num::F32 => out[..4].copy_from_slice(&(v as f32).to_le_bytes()),
            Num::F64 => out = v.to_le_bytes(),
            Num::Clamped => {
                let floor = super::math::floor(v);
                let half = v - floor == 0.5;
                let near = if half && floor % 2.0 == 0.0 {
                    floor
                } else {
                    super::math::floor(v + 0.5)
                };
                out[0] = near.clamp(0.0, 255.0) as u8;
            }
            _ => out[..4].copy_from_slice(&to_i32(v).to_le_bytes()),
        }
        Ok(out)
    }

    /// `key` on `id` or on what it is made after, for `me`, whose it is taken to be.
    pub fn get_on(&mut self, id: Id, key: Key, me: &Value) -> Res {
        let mut at = id;
        loop {
            if let Kind::Proxy(..) = self.heap.obj(at).kind {
                return super::proxy::get(self, at, key, me);
            }
            if let Some(prop) = self.own_prop(at, key)? {
                return match prop.value {
                    Value::Pair(pair) => match &pair.0 {
                        Value::Undef => Ok(Value::Undef),
                        f => self.call(f, me, &[]),
                    },
                    v => Ok(v),
                };
            }
            let obj = self.heap.obj(at);
            if let (Kind::Typed(_), Key::Index(_)) = (&obj.kind, key) {
                return Ok(Value::Undef);
            }
            at = obj.proto;
            if at == NONE {
                return Ok(Value::Undef);
            }
        }
    }

    /// What the methods of a value that is no object are found on.
    pub fn proto_of_plain(&self, v: &Value) -> Id {
        match v {
            Value::Str(_) => self.p.text,
            Value::Num(_) => self.p.num,
            Value::Bool(_) => self.p.bool,
            Value::Sym(_) => self.p.sym,
            Value::Big(_) => self.p.big,
            _ => NONE,
        }
    }

    pub fn get(&mut self, of: &Value, key: Key) -> Res {
        match of {
            Value::Obj(id) => self.get_on(*id, key, of),
            Value::Str(text) => {
                match key {
                    Key::Name(n::length) => return Ok(Value::Num(text.len() as f64)),
                    Key::Index(at) => {
                        if let Some(unit) = text.get(at as usize) {
                            return Ok(Value::Str(Text::from_unit(unit)));
                        }
                    }
                    _ => {}
                }
                self.get_on(self.p.text, key, of)
            }
            Value::Undef | Value::Null | Value::Hole => {
                let what = self.show_key(key);
                let of = if let Value::Null = of {
                    "null"
                } else {
                    "undefined"
                };
                self.type_error(&format!(
                    "Cannot read properties of {of} (reading '{what}')"
                ))
            }
            v => self.get_on(self.proto_of_plain(v), key, v),
        }
    }

    pub fn get_name(&mut self, of: &Value, name: Name) -> Res {
        self.get(of, Key::Name(name))
    }

    /// A method that need not be there.
    pub fn get_method(&mut self, of: &Value, key: Key) -> Res<Option<Value>> {
        match self.get(of, key)? {
            Value::Undef | Value::Null => Ok(None),
            f if self.is_callable(&f) => Ok(Some(f)),
            f => {
                let (what, key) = (super::base::show(self, &f), self.show_key(key));
                self.type_error(&format!(
                    "{what} returned for property '{key}' is not a function"
                ))
            }
        }
    }

    pub fn show_key(&self, key: Key) -> String {
        match key {
            Key::Index(at) => at.to_string(),
            Key::Name(name) => self.names.text(name).read(),
            Key::Sym(s) => self.show_sym(s),
            Key::Gone => String::new(),
        }
    }

    pub fn show_sym(&self, s: u32) -> String {
        let text = self.syms[s as usize].text.as_ref();
        format!("Symbol({})", text.map(Text::read).unwrap_or_default())
    }

    pub fn has(&mut self, id: Id, key: Key) -> Res<bool> {
        let mut at = id;
        while at != NONE {
            if let Kind::Proxy(..) = self.heap.obj(at).kind {
                return super::proxy::has(self, at, key);
            }
            if self.own_prop(at, key)?.is_some() {
                return Ok(true);
            }
            at = self.heap.obj(at).proto;
        }
        Ok(false)
    }

    /// Sets `key` on `id` for `me`; whether it could be.
    pub fn set_on(&mut self, id: Id, key: Key, v: &Value, me: &Value) -> Res<bool> {
        let mut at = id;
        loop {
            if let Kind::Proxy(..) = self.heap.obj(at).kind {
                return super::proxy::set(self, at, key, v, me);
            }
            if let (Kind::Typed(t), Key::Index(i)) = (&self.heap.obj(at).kind, key) {
                let t = *t;
                self.typed_set(t, i as usize, v)?;
                return Ok(true);
            }
            if let Some(prop) = self.own_prop(at, key)? {
                if let Value::Pair(pair) = &prop.value {
                    if let Value::Undef = pair.1 {
                        return Ok(false);
                    }
                    self.call(&pair.1, me, core::slice::from_ref(v))?;
                    return Ok(true);
                }
                if prop.flags & WRITE == 0 {
                    return Ok(false);
                }
                if let Value::Obj(mine) = me
                    && *mine == at
                {
                    return self.write_own(at, key, v, prop.flags);
                }
                break;
            }
            at = self.heap.obj(at).proto;
            if at == NONE {
                break;
            }
        }
        let Value::Obj(mine) = me else {
            return Ok(false);
        };
        if *mine != id {
            if let Kind::Proxy(..) = self.heap.obj(*mine).kind {
                return super::proxy::define(self, *mine, key, v);
            }
            if let Some(prop) = self.own_prop(*mine, key)? {
                if matches!(prop.value, Value::Pair(_)) || prop.flags & WRITE == 0 {
                    return Ok(false);
                }
                return self.write_own(*mine, key, v, prop.flags);
            }
        }
        if !self.heap.obj(*mine).open {
            return Ok(false);
        }
        self.define(*mine, key, v.clone(), ALL);
        Ok(true)
    }

    /// Writes over a property of the object itself that may be written.
    fn write_own(&mut self, id: Id, key: Key, v: &Value, flags: u8) -> Res<bool> {
        match (&mut self.heap.obj_mut(id).kind, key) {
            (Kind::List(all) | Kind::Arguments(all), Key::Index(at)) => {
                if let Some(slot) = all.get_mut(at as usize)
                    && !matches!(slot, Value::Hole)
                {
                    *slot = v.clone();
                    return Ok(true);
                }
            }
            (Kind::List(_), Key::Name(n::length)) => {
                let len = self.to_length_of_list(v)?;
                self.set_length(id, len);
                return Ok(true);
            }
            _ => {}
        }
        self.heap.obj_mut(id).props.set(key, v.clone(), flags);
        Ok(true)
    }

    pub fn to_length_of_list(&mut self, v: &Value) -> Res<usize> {
        let len = self.to_num(v)?;
        if len < 0.0 || len > 4_294_967_295.0 || super::math::trunc(len) != len {
            return self.fail(Err::Range, "Invalid array length");
        }
        Ok(len as usize)
    }

    /// Longer lists than fit are not made: what is beyond is not there anyway.
    pub fn set_length(&mut self, id: Id, len: usize) {
        if let Kind::List(all) = &mut self.heap.obj_mut(id).kind {
            let len = len.min(MOST_GAPS.max(all.len()));
            self.bytes_made += len.saturating_sub(all.len()) * 16;
            all.resize(len, Value::Hole);
        }
    }

    pub fn set(&mut self, of: &Value, key: Key, v: &Value, strict: bool) -> Res<()> {
        let id = match of {
            Value::Obj(id) => *id,
            Value::Undef | Value::Null | Value::Hole => {
                let what = self.show_key(key);
                let of = if let Value::Null = of {
                    "null"
                } else {
                    "undefined"
                };
                return self
                    .type_error(&format!("Cannot set properties of {of} (setting '{what}')"));
            }
            v => self.proto_of_plain(v),
        };
        if !self.set_on(id, key, v, of)? && strict {
            let what = self.show_key(key);
            let of = super::base::kind_words(self, of);
            let why = match self.own_prop(id, key)? {
                Some(Prop {
                    value: Value::Pair(_),
                    ..
                }) => {
                    format!("Cannot set property {what} of {of} which has only a getter")
                }
                Some(_) => format!("Cannot assign to read only property '{what}' of object '{of}'"),
                None => format!("Cannot add property {what}, object is not extensible"),
            };
            return self.type_error(&why);
        }
        Ok(())
    }

    pub fn delete(&mut self, id: Id, key: Key) -> Res<bool> {
        if let Kind::Proxy(..) = self.heap.obj(id).kind {
            return super::proxy::delete(self, id, key);
        }
        let Some(prop) = self.own_prop(id, key)? else {
            return Ok(true);
        };
        if prop.flags & super::value::CHANGE == 0 {
            return Ok(false);
        }
        if let (Kind::List(all) | Kind::Arguments(all), Key::Index(at)) =
            (&mut self.heap.obj_mut(id).kind, key)
            && let Some(slot) = all.get_mut(at as usize)
        {
            *slot = Value::Hole;
        }
        self.heap.obj_mut(id).props.remove(key);
        Ok(true)
    }

    /// The keys of the object itself: numbers first, then names, then symbols.
    pub fn own_keys(&mut self, id: Id) -> Res<Vec<Key>> {
        if let Kind::Proxy(..) = self.heap.obj(id).kind {
            return super::proxy::own_keys(self, id);
        }
        self.ripen(id, Key::Gone);
        let obj = self.heap.obj(id);
        let mut out = Vec::new();
        let count = match &obj.kind {
            Kind::List(all) | Kind::Arguments(all) => {
                out.extend(
                    (0..all.len() as u32)
                        .filter(|&i| !matches!(all[i as usize], Value::Hole))
                        .map(Key::Index),
                );
                0
            }
            Kind::Text(text) => text.len(),
            Kind::Typed(t) => t.len,
            _ => 0,
        };
        out.extend((0..count as u32).map(Key::Index));
        let numbers = out.len();
        out.extend(
            obj.props
                .slots
                .iter()
                .map(|s| s.key)
                .filter(|k| matches!(k, Key::Index(_))),
        );
        if out.len() > numbers {
            out.sort_unstable();
        }
        if let Kind::List(_) | Kind::Text(_) | Kind::Arguments(_) = obj.kind {
            out.push(Key::Name(n::length));
        }
        let names = obj.props.slots.iter().map(|s| s.key);
        out.extend(names.filter(|k| matches!(k, Key::Name(name) if *name != n::kw_last)));
        let private = |s: u32| self.syms[s as usize].private;
        let syms = obj.props.slots.iter().map(|s| s.key);
        out.extend(syms.filter(|k| matches!(k, Key::Sym(s) if !private(*s))));
        Ok(out)
    }

    /// Those of its own keys that are seen when it is gone through, as text.
    pub fn seen_keys(&mut self, id: Id) -> Res<Vec<Key>> {
        let keys = self.own_keys(id)?;
        let plain = !matches!(self.heap.obj(id).kind, Kind::Proxy(..));
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            match key {
                Key::Sym(_) => continue,
                Key::Index(_) if plain && !matches!(self.heap.obj(id).kind, Kind::Plain) => {
                    out.push(key);
                    continue;
                }
                _ => {}
            }
            if self.own_prop(id, key)?.is_some_and(|p| p.flags & LIST != 0) {
                out.push(key);
            }
        }
        Ok(out)
    }

    pub fn proto(&mut self, id: Id) -> Res<Id> {
        match self.heap.obj(id).kind {
            Kind::Proxy(..) => super::proxy::proto(self, id),
            _ => Ok(self.heap.obj(id).proto),
        }
    }

    pub fn key_value(&self, key: Key) -> Value {
        match key {
            Key::Index(at) => Value::Str(Text::from(at.to_string())),
            Key::Name(name) => Value::Str(self.names.text(name).clone()),
            Key::Sym(s) => Value::Sym(s),
            Key::Gone => Value::Undef,
        }
    }

    pub fn text_key(&mut self, text: &Text) -> Key {
        match as_index(text) {
            Some(at) => Key::Index(at),
            None => Key::Name(self.names.add(text)),
        }
    }

    pub fn to_key(&mut self, v: &Value) -> Res<Key> {
        match v {
            Value::Num(v) => {
                let at = *v as u32;
                if f64::from(at) == *v && at != u32::MAX {
                    return Ok(Key::Index(at));
                }
                let text = Text::from(number::write(*v));
                Ok(self.text_key(&text))
            }
            Value::Str(text) => Ok(self.text_key(text)),
            Value::Sym(s) => Ok(Key::Sym(*s)),
            Value::Obj(_) => {
                let v = self.to_prim(v, "string")?;
                self.to_key(&v)
            }
            v => {
                let text = self.to_text(v)?;
                Ok(self.text_key(&text))
            }
        }
    }

    // ----- one sort of value from another -----

    pub fn truthy(&self, v: &Value) -> bool {
        match v {
            Value::Hole | Value::Undef | Value::Null => false,
            Value::Bool(b) => *b,
            Value::Num(v) => *v != 0.0 && !v.is_nan(),
            Value::Str(text) => !text.is_empty(),
            Value::Big(b) => !b.is_zero(),
            _ => true,
        }
    }

    /// `hint`: `default`, `number` or `string`.
    pub fn to_prim(&mut self, v: &Value, hint: &str) -> Res {
        let Value::Obj(id) = v else {
            return Ok(v.clone());
        };
        if let Some(f) = self.get_method(v, Key::Sym(sym::TO_PRIMITIVE))? {
            let hint = self.text(hint);
            let got = self.call(&f, v, &[hint])?;
            return match got {
                Value::Obj(_) => self.type_error("Cannot convert object to primitive value"),
                v => Ok(v),
            };
        }
        let texts = hint == "string"
            || (hint == "default" && matches!(self.heap.obj(*id).kind, Kind::Date(_)));
        let order = match texts {
            true => [n::to_string, n::value_of],
            false => [n::value_of, n::to_string],
        };
        for name in order {
            let f = self.get_name(v, name)?;
            if self.is_callable(&f) {
                match self.call(&f, v, &[])? {
                    Value::Obj(_) => {}
                    v => return Ok(v),
                }
            }
        }
        self.type_error("Cannot convert object to primitive value")
    }

    pub fn to_num(&mut self, v: &Value) -> Res<f64> {
        Ok(match v {
            Value::Num(v) => *v,
            Value::Hole | Value::Undef => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Str(text) => number::read(text),
            Value::Sym(_) => {
                return self.type_error("Cannot convert a Symbol value to a number");
            }
            Value::Big(_) => {
                return self.type_error("Cannot convert a BigInt value to a number");
            }
            Value::Obj(_) => {
                let v = self.to_prim(v, "number")?;
                return self.to_num(&v);
            }
            _ => f64::NAN,
        })
    }

    /// A number or a large whole one.
    pub fn to_numeric(&mut self, v: &Value) -> Res {
        match v {
            Value::Num(_) | Value::Big(_) => Ok(v.clone()),
            Value::Obj(_) => {
                let v = self.to_prim(v, "number")?;
                self.to_numeric(&v)
            }
            v => Ok(Value::Num(self.to_num(v)?)),
        }
    }

    pub fn to_i32(&mut self, v: &Value) -> Res<i32> {
        Ok(to_i32(self.to_num(v)?))
    }

    /// A whole number, with none for what is none.
    pub fn to_whole(&mut self, v: &Value) -> Res<f64> {
        let v = self.to_num(v)?;
        Ok(if v.is_nan() {
            0.0
        } else {
            super::math::trunc(v) + 0.0
        })
    }

    pub fn to_length(&mut self, v: &Value) -> Res<usize> {
        Ok(self.to_whole(v)?.clamp(0.0, 9_007_199_254_740_991.0) as usize)
    }

    pub fn length_of(&mut self, v: &Value) -> Res<usize> {
        if let Value::Obj(id) = v
            && let Kind::List(all) = &self.heap.obj(*id).kind
        {
            return Ok(all.len());
        }
        if let Value::Obj(id) = v
            && let Kind::Typed(t) = &self.heap.obj(*id).kind
        {
            return Ok(t.len);
        }
        let len = self.get_name(v, n::length)?;
        self.to_length(&len)
    }

    /// Where an argument that counts from the end when below 0 points, in `len`.
    pub fn to_place(&mut self, v: &Value, len: usize, or: usize) -> Res<usize> {
        if let Value::Undef = v {
            return Ok(or);
        }
        let at = self.to_whole(v)?;
        Ok(match at < 0.0 {
            true => (len as f64 + at).max(0.0) as usize,
            false => at.min(len as f64) as usize,
        })
    }

    pub fn to_text(&mut self, v: &Value) -> Res<Text> {
        Ok(match v {
            Value::Str(text) => text.clone(),
            Value::Num(v) => {
                if *v >= 0.0 && *v < 10.0 && super::math::trunc(*v) == *v {
                    return Ok(Text::from_unit(48 + *v as u16));
                }
                Text::from(number::write(*v))
            }
            Value::Hole | Value::Undef => Text::from("undefined"),
            Value::Null => Text::from("null"),
            Value::Bool(true) => Text::from("true"),
            Value::Bool(false) => Text::from("false"),
            Value::Big(b) => Text::from(b.to_string()),
            Value::Sym(_) => {
                return self.type_error("Cannot convert a Symbol value to a string");
            }
            Value::Obj(_) => {
                let v = self.to_prim(v, "string")?;
                return self.to_text(&v);
            }
            _ => Text::empty(),
        })
    }

    pub fn to_string(&mut self, v: &Value) -> Res<String> {
        Ok(self.to_text(v)?.read())
    }

    pub fn to_obj(&mut self, v: &Value) -> Res<Id> {
        let kind = match v {
            Value::Obj(id) => return Ok(*id),
            Value::Str(text) => Kind::Text(text.clone()),
            Value::Num(v) => Kind::Num(*v),
            Value::Bool(b) => Kind::Bool(*b),
            Value::Sym(s) => Kind::Sym(*s),
            Value::Big(b) => Kind::Big(b.clone()),
            _ => return self.type_error("Cannot convert undefined or null to object"),
        };
        Ok(self.make(self.proto_of_plain(v), kind))
    }

    pub fn join_texts(&mut self, a: &Text, b: &Text) -> Res {
        if a.len() + b.len() > super::text::LONGEST {
            return self.fail(Err::Range, "Invalid string length");
        }
        let all = a.join(b);
        // What lies in halves is counted when it is made one, near enough.
        self.bytes_made += 48 + a.len().min(b.len());
        Ok(Value::Str(all))
    }

    // ----- telling values apart -----

    pub fn same(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Undef | Value::Hole, Value::Undef | Value::Hole) => true,
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Obj(a), Value::Obj(b)) => a == b,
            (Value::Sym(a), Value::Sym(b)) => a == b,
            (Value::Big(a), Value::Big(b)) => a == b,
            _ => false,
        }
    }

    /// As `Map` has it: something that is no number is itself.
    pub fn same_key(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Num(a), Value::Num(b)) => a == b || (a.is_nan() && b.is_nan()),
            _ => self.same(a, b),
        }
    }

    pub fn same_value(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Num(a), Value::Num(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            _ => self.same(a, b),
        }
    }

    pub fn alike(&mut self, a: &Value, b: &Value) -> Res<bool> {
        let none = |v: &Value| matches!(v, Value::Undef | Value::Null | Value::Hole);
        Ok(match (a, b) {
            _ if none(a) || none(b) => none(a) && none(b),
            (Value::Num(_), Value::Num(_))
            | (Value::Str(_), Value::Str(_))
            | (Value::Bool(_), Value::Bool(_))
            | (Value::Obj(_), Value::Obj(_))
            | (Value::Sym(_), Value::Sym(_))
            | (Value::Big(_), Value::Big(_)) => self.same(a, b),
            (Value::Obj(_), b) => {
                let a = self.to_prim(a, "default")?;
                self.alike(&a, b)?
            }
            (a, Value::Obj(_)) => {
                let b = self.to_prim(b, "default")?;
                self.alike(a, &b)?
            }
            (Value::Sym(_), _) | (_, Value::Sym(_)) => false,
            (Value::Big(a), Value::Str(b)) | (Value::Str(b), Value::Big(a)) => {
                number::big_from(&b.read()).is_some_and(|b| b == *a)
            }
            (Value::Big(a), b) | (b, Value::Big(a)) => {
                let b = self.to_num(b)?;
                a.against(b) == Some(core::cmp::Ordering::Equal)
            }
            (a, b) => self.to_num(a)? == self.to_num(b)?,
        })
    }

    pub fn is_callable(&self, v: &Value) -> bool {
        let Value::Obj(id) = v else {
            return false;
        };
        match &self.heap.obj(*id).kind {
            Kind::Closure(_) | Kind::Own(_) | Kind::Bound(_) => true,
            Kind::Proxy(to, _) => *to != NONE && self.is_callable(&Value::Obj(*to)),
            _ => false,
        }
    }

    pub fn is_maker(&self, v: &Value) -> bool {
        let Value::Obj(id) = v else {
            return false;
        };
        match &self.heap.obj(*id).kind {
            Kind::Closure(c) => {
                matches!(
                    c.code.kind,
                    FuncKind::Plain | FuncKind::Maker | FuncKind::DerivedMaker
                ) && !c.code.is_async
                    && !c.code.is_generator
            }
            Kind::Own(own) => own.makes,
            Kind::Bound(b) => self.is_maker(&b.0),
            Kind::Proxy(to, _) => *to != NONE && self.is_maker(&Value::Obj(*to)),
            _ => false,
        }
    }

    pub fn is_list(&self, v: &Value) -> bool {
        let Value::Obj(id) = v else {
            return false;
        };
        match &self.heap.obj(*id).kind {
            Kind::List(_) => true,
            Kind::Proxy(to, _) => *to != NONE && self.is_list(&Value::Obj(*to)),
            _ => false,
        }
    }

    pub fn instance_of(&mut self, v: &Value, of: &Value) -> Res<bool> {
        let Value::Obj(f) = of else {
            return self.type_error("Right-hand side of 'instanceof' is not callable");
        };
        if let Some(test) = self.get_method(of, Key::Sym(sym::HAS_INSTANCE))? {
            let own = matches!(&test, Value::Obj(t) if *t == self.p.has_instance);
            if !own {
                let is = self.call(&test, of, core::slice::from_ref(v))?;
                return Ok(self.truthy(&is));
            }
        }
        if !self.is_callable(of) {
            return self.type_error("Right-hand side of 'instanceof' is not callable");
        }
        self.is_made_by(v, *f)
    }

    pub fn is_made_by(&mut self, v: &Value, f: Id) -> Res<bool> {
        if let Kind::Bound(b) = &self.heap.obj(f).kind {
            let to = b.0.clone();
            return self.instance_of(v, &to);
        }
        let &Value::Obj(mut at) = v else {
            return Ok(false);
        };
        let Value::Obj(proto) = self.get_name(&Value::Obj(f), n::prototype)? else {
            return self.type_error("Function has non-object prototype in instanceof check");
        };
        loop {
            at = self.proto(at)?;
            if at == NONE {
                return Ok(false);
            }
            if at == proto {
                return Ok(true);
            }
        }
    }

    // ----- calls -----

    /// Calls a function from outside the steps of a script.
    pub fn call(&mut self, f: &Value, this: &Value, args: &[Value]) -> Res {
        let mark = self.stack.len();
        self.stack.push(f.clone());
        self.stack.push(this.clone());
        self.stack.extend_from_slice(args);
        let stop = self.frames.len();
        let got = match self.enter(args.len()) {
            Ok(Some(v)) => Ok(v),
            Ok(None) => self.go(stop, None),
            Err(f) => Err(f),
        };
        self.called(mark, got)
    }

    /// The stack is as it was before the call, and what it gave is held on to.
    fn called(&mut self, mark: usize, got: Res) -> Res {
        self.stack.truncate(mark);
        if self.own_depth > 0 {
            match &got {
                Ok(v) | Err(Fault::Throw(v)) => self.keep(&v.clone()),
                _ => {}
            }
        }
        got
    }

    pub fn construct(&mut self, f: &Value, args: &[Value], new_target: &Value) -> Res {
        let mark = self.stack.len();
        self.stack.push(f.clone());
        self.stack.push(Value::Hole);
        self.stack.extend_from_slice(args);
        let stop = self.frames.len();
        let got = match self.enter_new(args.len(), new_target.clone()) {
            Ok(Some(v)) => Ok(v),
            Ok(None) => self.go(stop, None),
            Err(f) => Err(f),
        };
        self.called(mark, got)
    }

    /// Runs the steps of what was entered last, until it is back at `stop` calls.
    pub fn go(&mut self, stop: usize, first: Option<Fault>) -> Res {
        self.run_depth += 1;
        if self.run_depth > DEEPEST_OWN {
            self.run_depth -= 1;
            let base = self.frames.get(stop).map(|f| f.base.saturating_sub(2));
            self.frames.truncate(stop);
            if let Some(base) = base {
                self.stack.truncate(base);
            }
            return self.fail(Err::Range, "Maximum call stack size exceeded");
        }
        let own = core::mem::replace(&mut self.own_depth, 0);
        let got = self.run(stop, first);
        self.own_depth = own;
        self.run_depth -= 1;
        got
    }

    /// Runs a function of the machine's own; its arguments are on top of the stack.
    pub fn run_own(&mut self, run: Native, count: usize, new_target: Value) -> Res {
        let base = self.stack.len() - count;
        let mark = self.kept.len();
        let was = core::mem::replace(&mut self.new_target, new_target);
        self.own_depth += 1;
        self.run_depth += 1;
        let got = match self.run_depth > DEEPEST_OWN {
            true => self.fail(Err::Range, "Maximum call stack size exceeded"),
            false => run(self, Args { base, len: count }),
        };
        self.run_depth -= 1;
        self.own_depth -= 1;
        self.new_target = was;
        self.kept.truncate(mark);
        self.stack.truncate(base - 2);
        got
    }

    pub fn arg(&self, a: Args, at: usize) -> Value {
        match at < a.len {
            true => self.stack[a.base + at].clone(),
            false => Value::Undef,
        }
    }

    pub fn this(&self, a: Args) -> Value {
        self.stack[a.base - 1].clone()
    }

    /// The function itself, for what it keeps.
    pub fn kept_of(&self, a: Args, at: usize) -> Value {
        if let Value::Obj(id) = &self.stack[a.base - 2]
            && let Kind::Own(own) = &self.heap.obj(*id).kind
        {
            return own.kept.get(at).cloned().unwrap_or(Value::Undef);
        }
        Value::Undef
    }

    pub fn args(&self, a: Args, from: usize) -> Vec<Value> {
        match from < a.len {
            true => self.stack[a.base + from..a.base + a.len].to_vec(),
            false => Vec::new(),
        }
    }

    /// What an object made by `new` is made after, `or` when it is not said.
    pub fn new_proto(&mut self, or: Id) -> Res<Id> {
        let target = self.new_target.clone();
        if let Value::Obj(_) = target
            && let Value::Obj(proto) = self.get_name(&target, n::prototype)?
        {
            return Ok(proto);
        }
        Ok(or)
    }

    // ----- memory -----

    pub fn hold(&mut self, v: Value) -> u32 {
        if let Some(at) = self.held_free.pop() {
            self.held[at as usize] = v;
            return at;
        }
        self.held.push(v);
        self.held.len() as u32 - 1
    }

    pub fn let_go(&mut self, at: u32) {
        self.held[at as usize] = Value::Undef;
        self.held_free.push(at);
    }

    /// One step of something long that is not of the script's own steps.
    pub fn spend(&mut self) -> Res<()> {
        if self.fuel == 0 {
            return Err(Fault::Stop("script took too long"));
        }
        self.fuel -= 1;
        self.need(16)
    }

    /// Whether there is room for so many bytes more; asked before they are taken.
    pub fn need(&mut self, bytes: usize) -> Res<()> {
        self.bytes_made = self.bytes_made.saturating_add(bytes);
        if self.bytes_made.saturating_add(self.heap.bytes) > self.room {
            return Err(Fault::Stop("script used too much memory"));
        }
        Ok(())
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        self.heap.made >= self.heap.patience || self.bytes_made > self.room / 4
    }

    /// Lets go of what nobody speaks of. Only to be done between steps.
    pub fn collect(&mut self) {
        let mut m = Marker::default();
        m.all(&self.stack);
        m.all(&self.kept);
        m.all(&self.held);
        m.id(self.global);
        m.see(&self.new_target);
        self.lex.values().for_each(|l| m.cell(l.0));
        self.frames.iter().for_each(|f| f.see(&mut m));
        self.templates.values().for_each(|&t| m.id(t));
        self.unheard.iter().for_each(|&p| m.id(p));
        for module in &self.modules {
            module.see(&mut m);
        }
        for job in &self.jobs {
            match job {
                Job::React(r, _, v) => {
                    see_reaction(&mut m, r);
                    m.see(v);
                }
                Job::Follow(id, a, b) => {
                    m.id(*id);
                    m.see(a);
                    m.see(b);
                }
                Job::Call(f, args) => {
                    m.see(f);
                    m.all(args);
                }
            }
        }
        let p = &self.p;
        for id in [
            p.object,
            p.function,
            p.list,
            p.text,
            p.num,
            p.bool,
            p.sym,
            p.big,
            p.regex,
            p.date,
            p.map,
            p.set,
            p.weak_map,
            p.weak_set,
            p.weak_ref,
            p.promise,
            p.iterator,
            p.async_iterator,
            p.generator,
            p.async_generator,
            p.generator_function,
            p.async_function,
            p.async_generator_function,
            p.buffer,
            p.view,
            p.has_instance,
            p.list_values,
            p.list_next,
            p.promise_maker,
            p.regex_exec,
        ] {
            m.id(id);
        }
        p.errors
            .iter()
            .chain(&p.iters)
            .chain(&p.typed)
            .for_each(|&id| m.id(id));
        self.heap.sweep(m);
        super::lib_more::close_gaps(&mut self.heap);
        self.bytes_made = 0;
    }

    pub fn is_settled(&self, id: Id) -> Option<(State, Value)> {
        match &self.heap.obj(id).kind {
            Kind::Promise(p) => Some((p.state, p.value.clone())),
            _ => None,
        }
    }
}

#[inline]
pub fn to_i32(v: f64) -> i32 {
    let whole = v as i32;
    if f64::from(whole) == v {
        return whole;
    }
    if !v.is_finite() {
        return 0;
    }
    let v = super::math::trunc(v) % 4_294_967_296.0;
    (v as i64) as u32 as i32
}

pub fn read_num(num: Num, bytes: &[u8], little: bool) -> Value {
    let mut b = [0u8; 8];
    b[..bytes.len()].copy_from_slice(bytes);
    if !little {
        b[..bytes.len()].reverse();
    }
    let four = [b[0], b[1], b[2], b[3]];
    Value::Num(match num {
        Num::I8 => f64::from(b[0] as i8),
        Num::U8 | Num::Clamped => f64::from(b[0]),
        Num::I16 => f64::from(i16::from_le_bytes([b[0], b[1]])),
        Num::U16 => f64::from(u16::from_le_bytes([b[0], b[1]])),
        Num::I32 => f64::from(i32::from_le_bytes(four)),
        Num::U32 => f64::from(u32::from_le_bytes(four)),
        Num::F32 => f64::from(f32::from_le_bytes(four)),
        Num::F64 => f64::from_le_bytes(b),
        Num::I64 => return Value::Big(Rc::new(Big::from(i64::from_le_bytes(b)))),
        Num::U64 => return Value::Big(Rc::new(Big::from(u64::from_le_bytes(b)))),
    })
}

/// The line and column of a place in a script, both from 1.
pub fn line_of(script: &Script, at: u32) -> (usize, usize) {
    let mut at = (at as usize).min(script.text.len());
    while !script.text.is_char_boundary(at) {
        at -= 1;
    }
    let before = &script.text[..at];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, str::len) + 1;
    (line, column)
}
