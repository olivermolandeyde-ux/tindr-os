// SPDX-License-Identifier: Apache-2.0
//! Values, objects and the memory they lie in. Objects are spoken of by number, and
//! those nobody speaks of any more are found and let go now and then.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::vec::Vec;

use super::code::Code;
use super::names::Name;
use super::regex::Program;
use super::table::{Table, mix};
use super::text::Text;
use super::vm::Vm;

/// The number of an object.
pub type Id = u32;
pub const NONE: Id = u32::MAX;

#[derive(Clone, Debug)]
pub enum Value {
    /// A gap in a list, or a variable that has no value yet. Scripts never see it.
    Hole,
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Text),
    Sym(u32),
    Big(Rc<super::big::Big>),
    Obj(Id),
    /// A box that a variable is in, and the two functions of a property that has them.
    /// Scripts never see these either.
    Cell(u32),
    Pair(Rc<(Value, Value)>),
}

/// What a thing did, or what it threw.
pub type Res<T = Value> = Result<T, Fault>;

#[derive(Debug, Clone)]
pub enum Fault {
    Throw(Value),
    /// A generator is told to return, which each `finally` in it sees.
    Return(Value),
    /// It has taken too long, or too much, and is not to go on.
    Stop(&'static str),
}

/// The key of a property.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Index(u32),
    Name(Name),
    Sym(u32),
    Gone,
}

impl Key {
    fn hash(self) -> u32 {
        match self {
            Key::Index(n) => mix(n ^ 0x5bd1_e995),
            Key::Name(n) => mix(n),
            Key::Sym(n) => mix(n ^ 0x1656_67b1),
            Key::Gone => 0,
        }
    }
}

pub const WRITE: u8 = 1;
pub const LIST: u8 = 2;
pub const CHANGE: u8 = 4;
pub const ALL: u8 = WRITE | LIST | CHANGE;
/// As methods of the language are: not seen when properties are listed.
pub const HIDDEN: u8 = WRITE | CHANGE;

#[derive(Debug, Clone)]
pub struct Slot {
    pub key: Key,
    pub flags: u8,
    pub value: Value,
}

/// The properties of an object, in the order they came.
#[derive(Debug, Default)]
pub struct Props {
    pub slots: Vec<Slot>,
    table: Option<Box<Table>>,
    gone: u32,
}

/// With more than this many a table is kept.
const FEW: usize = 8;

impl Props {
    pub fn find(&self, key: Key) -> Option<usize> {
        match &self.table {
            None => self.slots.iter().position(|s| s.key == key),
            Some(table) => table
                .find(key.hash(), |at| self.slots[at as usize].key == key)
                .map(|at| at as usize),
        }
    }

    pub fn get(&self, key: Key) -> Option<&Slot> {
        self.find(key).map(|at| &self.slots[at])
    }

    /// Puts in one that is not there.
    pub fn add(&mut self, key: Key, value: Value, flags: u8) {
        let at = self.slots.len();
        self.slots.push(Slot { key, flags, value });
        if let Some(table) = &mut self.table {
            let slots = &self.slots;
            table.insert(key.hash(), at as u32, |at| slots[at as usize].key.hash());
        } else if at >= FEW {
            self.spread();
        }
    }

    fn spread(&mut self) {
        let mut table = Table::default();
        for (at, slot) in self.slots.iter().enumerate() {
            let slots = &self.slots;
            table.insert(slot.key.hash(), at as u32, |at| {
                slots[at as usize].key.hash()
            });
        }
        self.table = Some(Box::new(table));
    }

    pub fn set(&mut self, key: Key, value: Value, flags: u8) {
        match self.find(key) {
            Some(at) => {
                self.slots[at].value = value;
                self.slots[at].flags = flags;
            }
            None => self.add(key, value, flags),
        }
    }

    pub fn remove(&mut self, key: Key) {
        let Some(at) = self.find(key) else {
            return;
        };
        if self.table.is_none() {
            self.slots.remove(at);
            return;
        }
        if let Some(table) = &mut self.table {
            table.remove(key.hash(), at as u32);
        }
        self.slots[at] = Slot {
            key: Key::Gone,
            flags: 0,
            value: Value::Undef,
        };
        self.gone += 1;
        if self.gone as usize * 2 > self.slots.len() {
            self.slots.retain(|s| s.key != Key::Gone);
            self.gone = 0;
            self.table = None;
            if self.slots.len() > FEW {
                self.spread();
            }
        }
    }
}

/// What a function of the machine's own is given: where on the stack it stands.
#[derive(Clone, Copy, Debug)]
pub struct Args {
    pub base: usize,
    pub len: usize,
}

pub type Native = fn(&mut Vm, Args) -> Res;

#[derive(Debug, Clone)]
pub struct Field {
    pub key: Value,
    /// A function that gives the value, or for a private method the method itself.
    pub value: Value,
    pub how: FieldKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Value,
    Method,
    Get,
    Set,
}

#[derive(Debug)]
pub struct Closure {
    pub code: Rc<Code>,
    pub ups: Rc<[u32]>,
    pub home: Id,
    pub fields: Vec<Field>,
}

/// A function of the machine's own, and what it keeps.
#[derive(Debug)]
pub struct Own {
    pub run: Native,
    pub makes: bool,
    pub kept: Vec<Value>,
}

/// The things of a `Map` or `Set`. Those taken out leave a gap, for one may be walking.
#[derive(Debug, Default)]
pub struct Entries {
    pub all: Vec<Option<(Value, Value)>>,
    pub table: Table,
    pub live: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    Kept,
    Broken,
}

#[derive(Debug)]
pub struct Promise {
    pub state: State,
    pub value: Value,
    pub then: Vec<Reaction>,
    pub heard: bool,
}

#[derive(Debug, Clone)]
pub enum Reaction {
    /// What `then` was given, and the promise it gave with its two functions.
    Then {
        kept: Value,
        broken: Value,
        to: Id,
        settle: Option<Rc<(Value, Value)>>,
    },
    /// A function that waits.
    Wake(Id),
}

/// A call that has been set aside, with what it had on the stack.
#[derive(Debug)]
pub struct Aside {
    pub frame: super::run::Frame,
    pub stack: Vec<Value>,
}

#[derive(Debug)]
pub struct Generator {
    pub aside: Option<Box<Aside>>,
    pub running: bool,
    pub started: bool,
    /// Of an `async` function: the promise it gave.
    pub promise: Id,
    /// Of an `async` generator: what has been asked of it and not answered.
    pub asked: VecDeque<(super::run::Wake, Id)>,
    pub is_async: bool,
    pub yields: bool,
}

/// Something being walked through.
#[derive(Debug)]
pub struct Walk {
    pub of: Value,
    pub next: Value,
    pub at: usize,
    pub kind: WalkKind,
    pub done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkKind {
    /// By its `next`.
    Any,
    /// A plain list, gone through by itself.
    List,
    /// The keys of an object, listed in `of`.
    Keys,
}

/// An iterator of the language: of a list, text, map or set.
#[derive(Debug)]
pub struct Iter {
    pub of: Value,
    pub at: usize,
    pub gives: Gives,
    pub kind: IterKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gives {
    Keys,
    Values,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IterKind {
    List,
    Text,
    Map,
    Set,
    Matches,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Num {
    I8,
    U8,
    Clamped,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
    I64,
    U64,
}

impl Num {
    pub fn size(self) -> usize {
        match self {
            Num::I8 | Num::U8 | Num::Clamped => 1,
            Num::I16 | Num::U16 => 2,
            Num::I32 | Num::U32 | Num::F32 => 4,
            Num::F64 | Num::I64 | Num::U64 => 8,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Typed {
    pub buffer: Id,
    pub num: Num,
    pub from: usize,
    pub len: usize,
}

/// Something of the page's own that is an object of the scripts.
pub trait Thing: core::any::Any + core::fmt::Debug {
    /// Tells of all the objects it holds.
    fn see(&self, m: &mut Marker);
}

#[derive(Debug)]
pub enum Kind {
    Plain,
    List(Vec<Value>),
    Arguments(Vec<Value>),
    Closure(Box<Closure>),
    Own(Box<Own>),
    Bound(Box<(Value, Value, Vec<Value>)>),
    Error,
    Bool(bool),
    Num(f64),
    Text(Text),
    Sym(u32),
    Big(Rc<super::big::Big>),
    Date(f64),
    Regex(Rc<Program>),
    Map(Box<Entries>),
    Set(Box<Entries>),
    /// Keys by number of the object, so that they do not keep it.
    WeakMap(Box<alloc::collections::BTreeMap<u32, Value>>),
    WeakRef(u32),
    Promise(Box<Promise>),
    Generator(Box<Generator>),
    Proxy(u32, u32),
    Walk(Box<Walk>),
    Iter(Box<Iter>),
    Buffer(Vec<u8>),
    Typed(Typed),
    View(Typed),
    /// Something of the page.
    Host(Box<dyn Thing>),
    /// Let go; the number may be given to another.
    Free,
}

#[derive(Debug)]
pub struct Obj {
    pub proto: Id,
    pub kind: Kind,
    pub props: Props,
    /// Whether it may get more properties.
    pub open: bool,
    /// A function whose `name`, `length` and `prototype` have not been asked for.
    pub unripe: bool,
}

const CHUNK: usize = 512;

/// The memory of objects and boxes.
#[derive(Debug, Default)]
pub struct Heap {
    chunks: Vec<Vec<Obj>>,
    marks: Vec<bool>,
    free: Vec<Id>,
    pub count: usize,
    pub cells: Vec<Value>,
    cell_marks: Vec<bool>,
    cell_free: Vec<u32>,
    /// Made since things were last let go, and how many before it is done again.
    pub made: usize,
    pub patience: usize,
    /// What was held when things were last let go.
    pub bytes: usize,
}

/// What is found to be spoken of, whose own words are yet to be heard.
#[derive(Debug, Default)]
pub struct Marker {
    objs: Vec<Id>,
    cells: Vec<u32>,
    /// What texts and lists take, about.
    bytes: usize,
}

impl Marker {
    pub fn see(&mut self, v: &Value) {
        match v {
            Value::Obj(id) => self.objs.push(*id),
            Value::Cell(c) => self.cells.push(*c),
            Value::Str(text) => self.bytes += text.weight(),
            Value::Pair(p) => {
                self.see(&p.0);
                self.see(&p.1);
            }
            _ => {}
        }
    }
    pub fn id(&mut self, id: Id) {
        if id != NONE {
            self.objs.push(id);
        }
    }
    pub fn all<'v>(&mut self, all: impl IntoIterator<Item = &'v Value>) {
        for v in all {
            self.see(v);
        }
    }
    pub fn cell(&mut self, c: u32) {
        self.cells.push(c);
    }
}

impl Heap {
    pub fn new() -> Self {
        Heap {
            patience: 120_000,
            ..Heap::default()
        }
    }

    pub fn obj(&self, id: Id) -> &Obj {
        &self.chunks[id as usize / CHUNK][id as usize % CHUNK]
    }

    pub fn obj_mut(&mut self, id: Id) -> &mut Obj {
        &mut self.chunks[id as usize / CHUNK][id as usize % CHUNK]
    }

    pub fn make(&mut self, proto: Id, kind: Kind) -> Id {
        self.made += 1;
        let obj = Obj {
            proto,
            kind,
            props: Props::default(),
            open: true,
            unripe: false,
        };
        if let Some(id) = self.free.pop() {
            *self.obj_mut(id) = obj;
            return id;
        }
        let id = self.count;
        if id / CHUNK == self.chunks.len() {
            self.chunks.push(Vec::with_capacity(CHUNK));
        }
        self.chunks[id / CHUNK].push(obj);
        self.count += 1;
        id as Id
    }

    pub fn cell(&mut self, value: Value) -> u32 {
        self.made += 1;
        if let Some(at) = self.cell_free.pop() {
            self.cells[at as usize] = value;
            return at;
        }
        self.cells.push(value);
        self.cells.len() as u32 - 1
    }

    pub fn live(&self) -> usize {
        self.count - self.free.len()
    }

    /// Lets go of all that is not spoken of by what `m` has seen.
    pub fn sweep(&mut self, mut m: Marker) {
        self.marks.clear();
        self.marks.resize(self.count, false);
        self.cell_marks.clear();
        self.cell_marks.resize(self.cells.len(), false);
        loop {
            self.spread(&mut m);
            // What a weak map holds is held as long as its key is.
            for id in 0..self.count {
                if self.marks[id]
                    && let Kind::WeakMap(all) = &self.obj(id as Id).kind
                {
                    for (key, value) in all.iter() {
                        if self.marks[*key as usize] {
                            match value {
                                Value::Obj(v) if self.marks[*v as usize] => {}
                                v => m.see(v),
                            }
                        }
                    }
                }
            }
            if m.objs.is_empty() && m.cells.is_empty() {
                break;
            }
        }
        for id in 0..self.count {
            if self.marks[id] {
                let marks = &self.marks;
                match &mut self.chunks[id / CHUNK][id % CHUNK].kind {
                    Kind::WeakMap(all) => all.retain(|key, _| marks[*key as usize]),
                    Kind::WeakRef(to) if *to != NONE && !marks[*to as usize] => *to = NONE,
                    _ => {}
                }
            } else if !matches!(self.obj(id as Id).kind, Kind::Free) {
                *self.obj_mut(id as Id) = Obj {
                    proto: NONE,
                    kind: Kind::Free,
                    props: Props::default(),
                    open: false,
                    unripe: false,
                };
                self.free.push(id as Id);
            }
        }
        self.cell_free.clear();
        for at in 0..self.cells.len() {
            if !self.cell_marks[at] {
                self.cells[at] = Value::Undef;
                self.cell_free.push(at as u32);
            }
        }
        self.bytes = m.bytes;
        self.made = 0;
        // As much again as there is: looking through all of it takes its time.
        self.patience = self.live().max(120_000);
    }

    fn spread(&mut self, m: &mut Marker) {
        loop {
            if let Some(id) = m.objs.pop() {
                if id == NONE || core::mem::replace(&mut self.marks[id as usize], true) {
                    continue;
                }
                let obj = &self.chunks[id as usize / CHUNK][id as usize % CHUNK];
                m.id(obj.proto);
                for slot in &obj.props.slots {
                    m.see(&slot.value);
                }
                match &obj.kind {
                    Kind::List(all) | Kind::Arguments(all) => {
                        m.bytes += all.capacity() * 16;
                        m.all(all);
                    }
                    Kind::Buffer(b) => m.bytes += b.len(),
                    Kind::Closure(c) => {
                        c.ups.iter().for_each(|&u| m.cell(u));
                        m.id(c.home);
                        for f in &c.fields {
                            m.see(&f.key);
                            m.see(&f.value);
                        }
                    }
                    Kind::Own(own) => m.all(&own.kept),
                    Kind::Bound(b) => {
                        m.see(&b.0);
                        m.see(&b.1);
                        m.all(&b.2);
                    }
                    Kind::Map(e) | Kind::Set(e) => {
                        m.bytes += e.all.capacity() * 48;
                        for (k, v) in e.all.iter().flatten() {
                            m.see(k);
                            m.see(v);
                        }
                    }
                    Kind::Promise(p) => {
                        m.see(&p.value);
                        p.then.iter().for_each(|r| see_reaction(m, r));
                    }
                    Kind::Generator(g) => {
                        m.id(g.promise);
                        for (wake, id) in &g.asked {
                            wake.see(m);
                            m.id(*id);
                        }
                        if let Some(aside) = &g.aside {
                            m.all(&aside.stack);
                            aside.frame.see(m);
                        }
                    }
                    Kind::Proxy(a, b) => {
                        m.id(*a);
                        m.id(*b);
                    }
                    Kind::Walk(w) => {
                        m.see(&w.of);
                        m.see(&w.next);
                    }
                    Kind::Iter(i) => m.see(&i.of),
                    Kind::Host(thing) => thing.see(m),
                    Kind::Typed(t) | Kind::View(t) => m.id(t.buffer),
                    _ => {}
                }
            } else if let Some(at) = m.cells.pop() {
                if !core::mem::replace(&mut self.cell_marks[at as usize], true) {
                    m.see(&self.cells[at as usize]);
                }
            } else {
                return;
            }
        }
    }
}

pub fn see_reaction(m: &mut Marker, r: &Reaction) {
    match r {
        Reaction::Then {
            kept,
            broken,
            to,
            settle,
        } => {
            m.see(kept);
            m.see(broken);
            m.id(*to);
            if let Some(s) = settle {
                m.see(&s.0);
                m.see(&s.1);
            }
        }
        Reaction::Wake(id) => m.id(*id),
    }
}

/// A text that is a whole number from 0 up, written as numbers are.
pub fn as_index(text: &Text) -> Option<u32> {
    let len = text.len();
    if len == 0 || len > 10 {
        return None;
    }
    let bytes = text.ascii()?.as_bytes();
    if !bytes[0].is_ascii_digit() || (bytes[0] == b'0' && len > 1) {
        return None;
    }
    let mut n: u64 = 0;
    for b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        n = n * 10 + u64::from(b - b'0');
    }
    (n < u64::from(u32::MAX)).then_some(n as u32)
}
