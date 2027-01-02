// SPDX-License-Identifier: Apache-2.0
//! What the machine runs: steps that work on a stack.

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::Cell;

use super::names::Name;
use super::text::Text;
use super::value::Value;

/// One step. In what is said of the stack, its top is to the right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Const(u32),
    Int(i32),
    Undef,
    Null,
    True,
    False,
    Hole,
    Pop,
    Dup,
    /// `a b` → `a b a b`
    Dup2,
    Swap,
    /// Variables of this call; those functions inside speak of are in boxes.
    LdLoc(u32),
    /// Two of them, and one with a small number after it.
    LdLoc2(u16, u16),
    LdLocInt(u16, i32),
    /// Adds one to a variable that is a number most likely.
    IncLoc(u32),
    LdLocT(u32),
    StLoc(u32),
    /// As the one above, and the value stays.
    TeeLoc(u32),
    LdBox(u32),
    StBox(u32),
    /// Gives a box its first value.
    InitBox(u32),
    /// Puts a variable in a box: with what it holds, or with nothing yet.
    Box(u32),
    NewBox(u32),
    /// Another box with the same in it, for the next round of a loop.
    Rebox(u32),
    LdUp(u32),
    StUp(u32),
    InitUp(u32),
    LdGlobal(u32),
    TypeofGlobal(u32),
    StGlobal(u32),
    /// As the one above, but there must be such a variable.
    StGlobalStrict(u32),
    DeclVar(u32),
    /// `let` and `const` of a whole script, and their first value.
    DeclLex(u32),
    DeclConst(u32),
    InitLex(u32),
    /// A function of a whole script.
    InitVar(u32),
    ThrowConst(u32),
    ThrowEarly(u32),
    LdThis,
    LdFunc,
    LdHome,
    LdNewTarget,
    ImportMeta,
    /// `[o]` → `[o.name]`
    Get(u32),
    /// `[o k]` → `[o[k]]`
    GetAt,
    /// `[o]` → `[o.name o]`
    Method(u32),
    MethodAt,
    /// `[o v]` → `[v]`
    Set(u32),
    /// `[o k v]` → `[v]`
    SetAt,
    SetStrict(u32),
    SetAtStrict,
    /// `[this home k]` → `[v]`
    GetSuper,
    /// `[this home k v]` → `[v]`
    SetSuper,
    /// `[o s]`
    GetPrivate,
    SetPrivate,
    HasPrivate,
    Delete(u32),
    DeleteAt,
    DeleteStrict(u32),
    DeleteAtStrict,
    /// `[o]` → `[o k]`: makes a key of the value on top.
    ToKey,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    BitAnd,
    BitOr,
    Xor,
    Shl,
    Shr,
    ShrU,
    Eq,
    NotEq,
    Same,
    NotSame,
    Less,
    LessEq,
    More,
    MoreEq,
    In,
    InstanceOf,
    Not,
    BitNot,
    Neg,
    Plus,
    Typeof,
    Inc,
    Dec,
    ToNumeric,
    ToText,
    Jump(u32),
    /// The first makes one of what is on top. The others: `[object]`, and past the next step when it has nothing of that name: what it has,
    /// what it has with the object as `this`, and `[value object]` to give it one.
    ToObject,
    WithGet(u32),
    WithCall(u32),
    WithSet(u32),
    /// Off if the one is less than the other, or if it is not.
    JumpLess(u32),
    JumpNotLess(u32),
    JumpFalse(u32),
    JumpTrue(u32),
    /// Jump and keep the value, or drop it and go on.
    FalseKeep(u32),
    TrueKeep(u32),
    ThereKeep(u32),
    /// Jumps unless the value is `undefined`, which is dropped.
    DefinedKeep(u32),
    /// Drops the value and jumps when there is none, for `?.`.
    Maybe(u32),
    /// The same for `[f this]`.
    MaybeCall(u32),
    /// `[f this a…]` → `[result]`
    Call(u32),
    New(u32),
    /// The same with all that is given in one list.
    CallList,
    NewList,
    /// `[newtarget home list]`
    SuperCall,
    /// Gives an object made by its parent its own fields: `[this home]` → `[this]`
    Fields,
    Return,
    Throw,
    Closure(u32),
    List(u32),
    ListAdd,
    ListAddAll,
    Object,
    /// `[o v]` → `[o]`
    Init(u32),
    InitAt,
    InitProto,
    /// `[o k f]` → `[o]`
    Def,
    DefGet,
    DefSet,
    /// The same, not seen when properties are listed, as in classes.
    DefHidden,
    DefGetHidden,
    DefSetHidden,
    CopyAll,
    /// `[k f]` → `[k f]`: names a function by its key, with this word before it.
    NameBy(&'static str),
    /// `[v k…]` → `[v rest]`
    Rest(u32),
    NeedObject,
    /// `[parent]` → `[class prototype]`
    Class(u32),
    /// `[class prototype k f]` → `[class prototype]`
    AddField,
    AddPrivate,
    AddPrivateGet,
    AddPrivateSet,
    /// `[class k f]` → `[class]`
    StaticField,
    StaticBlock,
    PrivateKey(u32),
    Regex(u32),
    Template(u32),
    /// Begins to walk through the value, in a variable of this call.
    Walk(u32),
    WalkAsync(u32),
    WalkKeys(u32),
    /// Gives the next value, or jumps by the step after when there are no more.
    WalkNext(u32),
    /// `[result]` → `[value]`, as above, for what has been waited for.
    WalkTake(u32),
    WalkCall(u32),
    /// The next value, or `undefined`.
    WalkOr(u32),
    WalkRest(u32),
    /// Ends a walk before its end; the variable after it tells why it ends.
    WalkEnd(u32),
    WalkEndAsync(u32),
    /// Where to go on when something is thrown, and whether also when a generator is
    /// told to return: with `[value reason]`.
    Try(u32),
    TryLast(u32),
    EndTry,
    /// Ends a `finally` begun by something thrown or returned: `[value reason]`.
    Resume,
    Start,
    Yield,
    YieldAll(u32),
    /// The same in steps, for one that waits: `[value how]` becomes `[how answer]`; that
    /// becomes the value, past the next step unless it was the last; and that is given.
    WalkPass(u32),
    WalkPassed(u32),
    YieldPass,
    Await,
    Import,
    Nothing,
}

/// A function made ready to run.
#[derive(Debug)]
pub struct Code {
    pub ops: Vec<Op>,
    pub consts: Vec<Value>,
    pub funcs: Vec<Rc<Code>>,
    pub name: Name,
    /// How many parameters it says it has, and how many places they take.
    pub length: u32,
    pub params: u32,
    pub locals: u32,
    /// Where the rest of what it is given goes, and all of it.
    pub rest: Option<u32>,
    pub arguments: Option<u32>,
    pub kind: super::ast::Kind,
    pub is_async: bool,
    pub is_generator: bool,
    pub strict: bool,
    /// Boxes from the function around: its variable, or one it has from further out.
    pub ups: Vec<(bool, u32)>,
    /// Where in the source steps come from, in the order of the steps.
    pub places: Vec<(u32, u32)>,
    pub src: (u32, u32),
    pub script: Rc<Script>,
    /// Where each step last found what it looks for.
    pub hints: Vec<Cell<u32>>,
}

/// The text functions come from.
#[derive(Debug)]
pub struct Script {
    pub text: alloc::string::String,
    pub url: Text,
}

impl Code {
    /// Where in the source step `at` comes from.
    pub fn place(&self, at: u32) -> u32 {
        let after = self.places.partition_point(|p| p.0 <= at);
        match after {
            0 => self.src.0,
            n => self.places[n - 1].1,
        }
    }
}

/// What a module takes from and gives to others.
#[derive(Debug, Default)]
pub struct Links {
    /// The modules it names, each once.
    pub asks: Vec<Text>,
    /// Variables that are another's: which module's, by what name (`None`: all of it).
    pub imports: Vec<(Name, u32, Option<Name>)>,
    /// Its own variables, after those.
    pub vars: Vec<Name>,
    /// Names given out, and the variable each is.
    pub exports: Vec<(Name, Name)>,
    /// Names passed on from another module.
    pub passed: Vec<(Name, u32, Option<Name>)>,
    pub passed_all: Vec<u32>,
}
