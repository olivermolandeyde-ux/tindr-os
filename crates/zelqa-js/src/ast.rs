// SPDX-License-Identifier: Apache-2.0
//! A script as a tree, as the parser leaves it.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;

use super::lex::Sign;
use super::names::Name;
use super::text::Text;

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Str(Text),
    Big(Text),
    Bool(bool),
    Null,
    Name(Name, u32),
    This(u32),
    NewTarget,
    ImportMeta,
    Regex(Text, Text),
    /// Pieces and what stands between them.
    Template(Vec<Text>, Vec<Expr>),
    /// The function, the pieces as meant and as written, and what stands between.
    Tagged(Box<Expr>, Vec<(Option<Text>, Text)>, Vec<Expr>, u32),
    Array(Vec<Item>),
    Object(Vec<Member>),
    Func(Rc<Func>),
    Class(Box<Class>),
    Unary(Sign, Box<Expr>),
    Typeof(Box<Expr>),
    Void(Box<Expr>),
    Delete(Box<Expr>),
    /// `++` and `--`: whether it is an increase, and whether it stands before.
    Step(bool, bool, Box<Expr>),
    Binary(Sign, Box<Expr>, Box<Expr>),
    In(Box<Expr>, Box<Expr>),
    PrivateIn(Name, Box<Expr>),
    InstanceOf(Box<Expr>, Box<Expr>, u32),
    /// `&&`, `||` and `??`
    Logic(Sign, Box<Expr>, Box<Expr>),
    /// `=` with a pattern.
    Assign(Box<Pat>, Box<Expr>),
    /// `+=` and the like, by the sign without its `=`.
    AssignOp(Sign, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Item>, bool, u32),
    New(Box<Expr>, Vec<Item>, u32),
    SuperCall(Vec<Item>, u32),
    Super,
    /// `a.b`; whether as `a?.b`.
    Dot(Box<Expr>, Name, bool, u32),
    Private(Box<Expr>, Name, bool, u32),
    At(Box<Expr>, Box<Expr>, bool, u32),
    /// All of a chain with `?.` in it, which ends where one gives nothing.
    Chain(Box<Expr>),
    Seq(Vec<Expr>),
    Yield(Option<Box<Expr>>),
    YieldAll(Box<Expr>),
    Await(Box<Expr>),
    Import(Box<Expr>),
    /// In brackets, which matters to what stands before `=>` and `=`.
    Paren(Box<Expr>),
    /// Only while it is not known whether these are the parameters of an arrow.
    Cover(Vec<Item>),
}

/// In a list: a gap, one, or `...` one. While it is not known whether an object is a
/// pattern, `a = 1` in it is an [`Expr::Assign`] as elsewhere.
#[derive(Debug, Clone)]
pub enum Item {
    Gap,
    One(Expr),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum Key {
    Name(Name),
    Computed(Expr),
    Private(Name),
}

#[derive(Debug, Clone)]
pub enum Member {
    Value(Key, Expr),
    /// `{a}`, and `{a = 1}` in what must turn out to be a pattern.
    Short(Name, Option<Expr>, u32),
    Method(Key, Rc<Func>),
    Get(Key, Rc<Func>),
    Set(Key, Rc<Func>),
    Spread(Expr),
}

#[derive(Debug, Clone)]
pub enum Pat {
    Name(Name, u32),
    /// Something else that can be assigned to.
    To(Expr),
    Array(Vec<Option<(Pat, Option<Expr>)>>, Option<Box<Pat>>),
    Object(Vec<(Key, Pat, Option<Expr>)>, Option<Box<Pat>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plain,
    Arrow,
    Method,
    /// Of a class with nothing above it, and of one that extends another.
    Maker,
    DerivedMaker,
    /// The values a class gives its fields.
    Fields,
}

#[derive(Debug)]
pub struct Func {
    pub name: Name,
    pub params: Vec<(Pat, Option<Expr>)>,
    pub rest: Option<Pat>,
    pub body: Vec<Stmt>,
    pub kind: Kind,
    pub is_async: bool,
    pub is_generator: bool,
    pub strict: bool,
    /// Whether it is named so that it can speak of itself.
    pub own_name: bool,
    /// Where it stands in the source.
    pub src: (u32, u32),
    /// The names functions inside it speak of, sorted.
    pub inner: Vec<Name>,
    /// Whether it, or an arrow in it, speaks of `arguments`.
    pub arguments: bool,
}

#[derive(Debug, Clone)]
pub struct Class {
    pub name: Name,
    pub parent: Option<Expr>,
    pub maker: Option<Rc<Func>>,
    pub members: Vec<ClassMember>,
    pub src: (u32, u32),
}

#[derive(Debug, Clone)]
pub struct ClassMember {
    pub is_static: bool,
    pub what: Part,
}

#[derive(Debug, Clone)]
pub enum Part {
    Method(Key, Rc<Func>),
    Get(Key, Rc<Func>),
    Set(Key, Rc<Func>),
    /// A field, and what gives its value: a function without parameters.
    Field(Key, Option<Rc<Func>>),
    Block(Rc<Func>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decl {
    Var,
    Let,
    Const,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Empty,
    Expr(Expr),
    Decl(Decl, Vec<(Pat, Option<Expr>)>),
    Func(Rc<Func>),
    Class(Box<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Box<Stmt>),
    ForIn(ForHead, Expr, Box<Stmt>),
    /// The last: whether it is `for await`.
    ForOf(ForHead, Expr, Box<Stmt>, bool),
    While(Expr, Box<Stmt>),
    /// `with`, and the name of what is spoken of inside, which no script can say.
    With(Expr, Box<Stmt>, Name),
    DoWhile(Box<Stmt>, Expr),
    Break(Option<Name>, u32),
    Continue(Option<Name>, u32),
    Throw(Expr, u32),
    Try(
        Vec<Stmt>,
        Option<(Option<Pat>, Vec<Stmt>)>,
        Option<Vec<Stmt>>,
    ),
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>),
    Label(Name, Box<Stmt>),
    Block(Vec<Stmt>),
    /// `import`: what from the module goes by what name here (`None`: all of it).
    Import(Text, Vec<(Option<Name>, Name)>),
    /// `export {a as b}`, and with a module the names are from there.
    Export(Option<Text>, Vec<(Name, Name)>),
    /// `export * from`, perhaps `as` a name.
    ExportAll(Text, Option<Name>),
    ExportDefault(Expr),
}

#[derive(Debug, Clone)]
pub enum ForHead {
    Decl(Decl, Pat),
    Pat(Pat),
}
