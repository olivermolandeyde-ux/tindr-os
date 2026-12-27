// SPDX-License-Identifier: Apache-2.0
//! Makes a tree of a script (ECMAScript 2023).

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::ToString;
use alloc::vec::Vec;

use super::ast::{
    Class, ClassMember, Decl, Expr, ForHead, Func, Item, Key, Kind, Member, Part, Pat, Stmt,
};
use super::lex::{Lexer, Read, Sign, Tok, Wrong};
use super::names::{Name, Names, n};
use super::text::Text;

/// How deep things may stand inside each other.
const DEEPEST: u32 = 400;

/// What is known of the function being read.
#[derive(Debug, Default)]
struct Here {
    is_async: bool,
    is_generator: bool,
    strict: bool,
    is_arrow: bool,
    /// Names spoken of in the function itself, and in those inside it.
    own: Vec<Name>,
    inner: Vec<Name>,
    /// Labels, and how many loops and switches this stands in.
    labels: Vec<Name>,
    loops: u32,
    switches: u32,
}

struct Parser<'s, 'n> {
    lex: Lexer<'s>,
    names: &'n mut Names,
    tok: Tok,
    /// Where `tok` begins, where the one before it ended, and whether a line did between.
    from: u32,
    ended: u32,
    after_line: bool,
    here: Here,
    depth: u32,
    module: bool,
    /// Whether `in` is a sign now: not in the head of a `for`.
    no_in: bool,
}

/// Names that belong to a function that is no arrow, and are not looked for outside it.
fn is_own(name: Name) -> bool {
    matches!(name, n::this_ | n::arguments | n::new_target | n::home)
}

/// Reads a whole script or module: a function without parameters.
pub fn parse(src: &str, names: &mut Names, module: bool) -> Read<Func> {
    let mut p = Parser {
        lex: Lexer::new(src),
        names,
        tok: Tok::End,
        from: 0,
        ended: 0,
        after_line: false,
        here: Here {
            strict: module,
            is_async: module,
            ..Here::default()
        },
        depth: 0,
        module,
        no_in: false,
    };
    p.go()?;
    let mut body = Vec::new();
    p.directives(&mut body)?;
    while p.tok != Tok::End {
        let one = p.statement(true)?;
        body.push(one);
    }
    Ok(p.finished(
        n::empty,
        Vec::new(),
        None,
        body,
        Kind::Plain,
        (0, src.len() as u32),
    ))
}

fn power_of(sign: Sign) -> u8 {
    match sign {
        Sign::Else => 1,
        Sign::Or => 2,
        Sign::And => 3,
        Sign::BitOr => 4,
        Sign::Xor => 5,
        Sign::BitAnd => 6,
        Sign::Eq | Sign::NotEq | Sign::Same | Sign::NotSame => 7,
        Sign::Less | Sign::More | Sign::LessEq | Sign::MoreEq => 8,
        Sign::Shl | Sign::Shr | Sign::ShrU => 9,
        Sign::Add | Sign::Sub => 10,
        Sign::Mul | Sign::Div | Sign::Mod => 11,
        Sign::Pow => 12,
        _ => 0,
    }
}

fn set_with(sign: Sign) -> Option<Sign> {
    Some(match sign {
        Sign::AddSet => Sign::Add,
        Sign::SubSet => Sign::Sub,
        Sign::MulSet => Sign::Mul,
        Sign::DivSet => Sign::Div,
        Sign::ModSet => Sign::Mod,
        Sign::PowSet => Sign::Pow,
        Sign::ShlSet => Sign::Shl,
        Sign::ShrSet => Sign::Shr,
        Sign::ShrUSet => Sign::ShrU,
        Sign::BitAndSet => Sign::BitAnd,
        Sign::BitOrSet => Sign::BitOr,
        Sign::XorSet => Sign::Xor,
        Sign::AndSet => Sign::And,
        Sign::OrSet => Sign::Or,
        Sign::ElseSet => Sign::Else,
        _ => return None,
    })
}

impl Parser<'_, '_> {
    fn go(&mut self) -> Read<()> {
        self.ended = self.lex.at as u32;
        self.tok = self.lex.next(self.names)?;
        self.from = self.lex.from as u32;
        self.after_line = self.lex.after_line;
        Ok(())
    }

    fn wrong<T>(&self, what: &str) -> Read<T> {
        Err(Wrong {
            what: what.to_string(),
            at: self.from,
        })
    }

    fn unexpected<T>(&self) -> Read<T> {
        let what = match &self.tok {
            Tok::End => "Unexpected end of input".to_string(),
            Tok::Word(name, _) if *name < n::kw_last => {
                format!("Unexpected token '{}'", self.names.text(*name).read())
            }
            Tok::Word(name, _) | Tok::Private(name) => {
                format!("Unexpected identifier '{}'", self.names.text(*name).read())
            }
            Tok::Sign(sign) => format!("Unexpected token '{}'", sign.text()),
            Tok::Num(_) | Tok::Big(_) => "Unexpected number".to_string(),
            Tok::Str(_) => "Unexpected string".to_string(),
            Tok::Piece(..) => "Unexpected template string".to_string(),
        };
        self.wrong(&what)
    }

    fn is(&self, sign: Sign) -> bool {
        self.tok == Tok::Sign(sign)
    }

    fn eat(&mut self, sign: Sign) -> Read<bool> {
        let is = self.is(sign);
        if is {
            self.go()?;
        }
        Ok(is)
    }

    fn need(&mut self, sign: Sign) -> Read<()> {
        match self.eat(sign)? {
            true => Ok(()),
            false => self.unexpected(),
        }
    }

    fn is_word(&self, name: Name) -> bool {
        self.tok == Tok::Word(name, false)
    }

    fn eat_word(&mut self, name: Name) -> Read<bool> {
        let is = self.is_word(name);
        if is {
            self.go()?;
        }
        Ok(is)
    }

    fn need_word(&mut self, name: Name) -> Read<()> {
        match self.eat_word(name)? {
            true => Ok(()),
            false => self.unexpected(),
        }
    }

    /// The end of a statement, which a line's end may stand for.
    fn end(&mut self) -> Read<()> {
        if self.eat(Sign::Semi)? || self.is(Sign::Close) || self.tok == Tok::End || self.after_line
        {
            return Ok(());
        }
        self.unexpected()
    }

    /// Does `f` a step further in.
    fn deeper<T>(&mut self, f: impl FnOnce(&mut Self) -> Read<T>) -> Read<T> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return self.wrong("Too deeply nested");
        }
        let got = f(self);
        self.depth -= 1;
        got
    }

    /// A name that may stand for a variable.
    fn name(&mut self) -> Read<Name> {
        let Tok::Word(name, _) = self.tok else {
            return self.unexpected();
        };
        if !self.may_be_name(name) {
            return self.unexpected();
        }
        self.go()?;
        Ok(name)
    }

    fn may_be_name(&self, name: Name) -> bool {
        !(name < n::kw_last
            || (name == n::yield_ && (self.here.is_generator || self.here.strict))
            || (name == n::await_ && (self.here.is_async || self.module))
            || (matches!(name, n::let_ | n::static_) && self.here.strict))
    }

    /// Any word, as after a `.`.
    fn any_word(&mut self) -> Read<Name> {
        let Tok::Word(name, _) = self.tok else {
            return self.unexpected();
        };
        self.go()?;
        Ok(name)
    }

    fn speak(&mut self, name: Name) {
        self.here.own.push(name);
    }

    // ----- functions -----

    /// Leaves the function being read, whose names those around it then hear of.
    #[allow(clippy::too_many_arguments)]
    fn finished(
        &mut self,
        name: Name,
        params: Vec<(Pat, Option<Expr>)>,
        rest: Option<Pat>,
        body: Vec<Stmt>,
        kind: Kind,
        src: (u32, u32),
    ) -> Func {
        let here = &mut self.here;
        let mut inner = core::mem::take(&mut here.inner);
        inner.sort_unstable();
        inner.dedup();
        inner.shrink_to_fit();
        let arguments =
            here.own.contains(&n::arguments) || inner.binary_search(&n::arguments).is_ok();
        Func {
            name,
            params,
            rest,
            body,
            kind,
            is_async: here.is_async,
            is_generator: here.is_generator,
            strict: here.strict,
            own_name: false,
            src,
            inner,
            arguments,
        }
    }

    /// Goes back to the function around, which hears of the names in the one that ended.
    fn leave(&mut self, mut outer: Here, f: &Func) {
        core::mem::swap(&mut self.here, &mut outer);
        let ended = outer;
        let arrow = ended.is_arrow;
        let mut all = ended.own;
        all.sort_unstable();
        all.dedup();
        all.extend_from_slice(&f.inner);
        if !arrow {
            all.retain(|&name| !is_own(name));
        }
        self.here.inner.extend(all);
    }

    fn enter(&mut self, is_async: bool, is_generator: bool, is_arrow: bool) -> Here {
        let strict = self.here.strict;
        core::mem::replace(
            &mut self.here,
            Here {
                is_async,
                is_generator,
                strict,
                is_arrow,
                ..Here::default()
            },
        )
    }

    /// From its `(`.
    fn function(
        &mut self,
        name: Name,
        kind: Kind,
        is_async: bool,
        is_generator: bool,
        from: u32,
    ) -> Read<Rc<Func>> {
        self.deeper(|p| {
            let no_in = core::mem::replace(&mut p.no_in, false);
            let outer = p.enter(is_async, is_generator, false);
            p.need(Sign::ParOpen)?;
            let (params, rest) = p.params()?;
            p.need(Sign::Open)?;
            let body = p.body()?;
            let to = p.from + 1;
            let f = p.finished(name, params, rest, body, kind, (from, to));
            p.leave(outer, &f);
            p.no_in = no_in;
            p.need(Sign::Close)?;
            Ok(Rc::new(f))
        })
    }

    /// Statements up to the `}`, which is left.
    fn body(&mut self) -> Read<Vec<Stmt>> {
        let mut body = Vec::new();
        self.directives(&mut body)?;
        while !self.is(Sign::Close) {
            if self.tok == Tok::End {
                return self.unexpected();
            }
            let one = self.statement(true)?;
            body.push(one);
        }
        Ok(body)
    }

    fn directives(&mut self, body: &mut Vec<Stmt>) -> Read<()> {
        while let Tok::Str(text) = &self.tok {
            if text.ascii() == Some("use strict") {
                self.here.strict = true;
            }
            let one = self.statement(true)?;
            let plain = matches!(one, Stmt::Expr(Expr::Str(_)));
            body.push(one);
            if !plain {
                break;
            }
        }
        Ok(())
    }

    /// Up to and with the `)`.
    #[allow(clippy::type_complexity)]
    fn params(&mut self) -> Read<(Vec<(Pat, Option<Expr>)>, Option<Pat>)> {
        let mut params = Vec::new();
        let mut rest = None;
        while !self.is(Sign::ParClose) {
            if self.eat(Sign::Dots)? {
                rest = Some(self.binding()?);
                break;
            }
            let pat = self.binding()?;
            let or = self.default()?;
            params.push((pat, or));
            if !self.eat(Sign::Comma)? {
                break;
            }
        }
        self.need(Sign::ParClose)?;
        Ok((params, rest))
    }

    fn default(&mut self) -> Read<Option<Expr>> {
        Ok(match self.eat(Sign::Set)? {
            true => Some(self.assign()?),
            false => None,
        })
    }

    /// The body of an arrow, whose parameters have been read; `mark` tells how many
    /// names the function around had spoken of before them.
    fn arrow(
        &mut self,
        params: Vec<(Pat, Option<Expr>)>,
        rest: Option<Pat>,
        is_async: bool,
        mark: (usize, usize),
        from: u32,
    ) -> Read<Expr> {
        if self.after_line {
            return self.unexpected();
        }
        self.need(Sign::Arrow)?;
        self.deeper(|p| {
            // What was said among the parameters was said inside.
            let own: Vec<Name> = p.here.own[mark.0..].to_vec();
            let inner: Vec<Name> = p.here.inner[mark.1..].to_vec();
            let outer = p.enter(is_async, false, true);
            p.here.own = own;
            p.here.inner = inner;
            let body;
            if p.is(Sign::Open) {
                let no_in = core::mem::replace(&mut p.no_in, false);
                p.go()?;
                body = p.body()?;
                p.no_in = no_in;
                let to = p.from + 1;
                let f = p.finished(n::empty, params, rest, body, Kind::Arrow, (from, to));
                p.leave(outer, &f);
                p.need(Sign::Close)?;
                return Ok(Expr::Func(Rc::new(f)));
            }
            let value = p.assign()?;
            body = Vec::from([Stmt::Return(Some(value))]);
            let to = p.ended;
            let f = p.finished(n::empty, params, rest, body, Kind::Arrow, (from, to));
            p.leave(outer, &f);
            Ok(Expr::Func(Rc::new(f)))
        })
    }

    fn mark(&self) -> (usize, usize) {
        (self.here.own.len(), self.here.inner.len())
    }

    // ----- patterns -----

    fn binding(&mut self) -> Read<Pat> {
        let at = self.from;
        if self.is(Sign::SqOpen) || self.is(Sign::Open) {
            return self.deeper(|p| p.binding_parts());
        }
        Ok(Pat::Name(self.name()?, at))
    }

    fn binding_parts(&mut self) -> Read<Pat> {
        if self.eat(Sign::SqOpen)? {
            let mut items = Vec::new();
            let mut rest = None;
            while !self.is(Sign::SqClose) {
                if self.eat(Sign::Comma)? {
                    items.push(None);
                    continue;
                }
                if self.eat(Sign::Dots)? {
                    rest = Some(Box::new(self.binding()?));
                    break;
                }
                let pat = self.binding()?;
                let or = self.default()?;
                items.push(Some((pat, or)));
                if !self.is(Sign::SqClose) {
                    self.need(Sign::Comma)?;
                }
            }
            self.need(Sign::SqClose)?;
            return Ok(Pat::Array(items, rest));
        }
        self.need(Sign::Open)?;
        let mut props = Vec::new();
        let mut rest = None;
        while !self.is(Sign::Close) {
            if self.eat(Sign::Dots)? {
                rest = Some(Box::new(self.binding()?));
                break;
            }
            let at = self.from;
            let short = match self.tok {
                Tok::Word(name, _) if self.may_be_name(name) => Some(name),
                _ => None,
            };
            let key = self.key()?;
            let pat = if self.eat(Sign::Colon)? {
                self.binding()?
            } else if let Some(name) = short {
                Pat::Name(name, at)
            } else {
                return self.unexpected();
            };
            let or = self.default()?;
            props.push((key, pat, or));
            if !self.is(Sign::Close) {
                self.need(Sign::Comma)?;
            }
        }
        self.need(Sign::Close)?;
        Ok(Pat::Object(props, rest))
    }

    /// Reads what was taken for a value as something to assign to.
    fn as_pattern(&self, e: Expr, binds: bool) -> Read<Pat> {
        let bad = || self.wrong("Invalid destructuring assignment target");
        Ok(match e {
            Expr::Name(name, at) => Pat::Name(name, at),
            Expr::Dot(_, _, false, _)
            | Expr::At(_, _, false, _)
            | Expr::Private(_, _, false, _)
                if !binds =>
            {
                Pat::To(e)
            }
            Expr::Paren(inner)
                if !binds
                    && matches!(
                        *inner,
                        Expr::Name(..)
                            | Expr::Dot(..)
                            | Expr::At(..)
                            | Expr::Private(..)
                            | Expr::Paren(_)
                    ) =>
            {
                self.as_pattern(*inner, binds)?
            }
            Expr::Array(items) => {
                let mut out = Vec::new();
                let mut rest = None;
                let last = items.len();
                for (at, item) in items.into_iter().enumerate() {
                    match item {
                        Item::Gap => out.push(None),
                        Item::One(e) => out.push(Some(self.with_default(e, binds)?)),
                        Item::Spread(e) if at + 1 == last => {
                            rest = Some(Box::new(self.as_pattern(e, binds)?));
                        }
                        Item::Spread(_) => return self.wrong("Rest element must be last element"),
                    }
                }
                Pat::Array(out, rest)
            }
            Expr::Object(members) => {
                let mut out = Vec::new();
                let mut rest = None;
                for member in members {
                    match member {
                        Member::Value(key, e) => {
                            let (pat, or) = self.with_default(e, binds)?;
                            out.push((key, pat, or));
                        }
                        Member::Short(name, or, at) => {
                            out.push((Key::Name(name), Pat::Name(name, at), or));
                        }
                        Member::Spread(e) => rest = Some(Box::new(self.as_pattern(e, binds)?)),
                        _ => return bad(),
                    }
                }
                Pat::Object(out, rest)
            }
            _ => return bad(),
        })
    }

    fn with_default(&self, e: Expr, binds: bool) -> Read<(Pat, Option<Expr>)> {
        Ok(match e {
            Expr::Assign(pat, or) => {
                if binds && !only_binds(&pat) {
                    return self.wrong("Invalid destructuring assignment target");
                }
                (*pat, Some(*or))
            }
            e => (self.as_pattern(e, binds)?, None),
        })
    }

    // ----- statements -----

    /// `lone`: whether it may be a declaration, as in a list of statements.
    fn statement(&mut self, lone: bool) -> Read<Stmt> {
        self.deeper(|p| p.statement_here(lone))
    }

    fn statement_here(&mut self, lone: bool) -> Read<Stmt> {
        match self.tok {
            Tok::Sign(Sign::Open) => {
                self.go()?;
                Ok(Stmt::Block(self.block()?))
            }
            Tok::Sign(Sign::Semi) => {
                self.go()?;
                Ok(Stmt::Empty)
            }
            Tok::Word(word, false) => self.worded(word, lone),
            _ => self.expression_statement(),
        }
    }

    fn expression_statement(&mut self) -> Read<Stmt> {
        let e = self.expr()?;
        self.end()?;
        Ok(Stmt::Expr(e))
    }

    /// Statements up to and with the `}`.
    fn block(&mut self) -> Read<Vec<Stmt>> {
        let mut all = Vec::new();
        while !self.eat(Sign::Close)? {
            if self.tok == Tok::End {
                return self.unexpected();
            }
            all.push(self.statement(true)?);
        }
        Ok(all)
    }

    fn ahead(&mut self) -> Read<(Tok, bool)> {
        let mut lex = self.lex.clone();
        let tok = lex.next(self.names)?;
        Ok((tok, lex.after_line))
    }

    fn worded(&mut self, word: Name, lone: bool) -> Read<Stmt> {
        let from = self.from;
        match word {
            n::kw_var => {
                let decl = self.declaration(Decl::Var)?;
                self.end()?;
                Ok(decl)
            }
            n::kw_const if lone => {
                let decl = self.declaration(Decl::Const)?;
                self.end()?;
                Ok(decl)
            }
            n::let_ if self.is_let(lone)? => {
                let decl = self.declaration(Decl::Let)?;
                self.end()?;
                Ok(decl)
            }
            n::kw_function => {
                let f = self.function_declaration(false, from)?;
                Ok(Stmt::Func(f))
            }
            n::async_ => {
                if let (Tok::Word(n::kw_function, false), false) = self.ahead()? {
                    self.go()?;
                    return Ok(Stmt::Func(self.function_declaration(true, from)?));
                }
                self.labelled()
            }
            n::kw_class if lone => {
                let class = self.class(true)?;
                Ok(Stmt::Class(Box::new(class)))
            }
            n::kw_return => {
                self.go()?;
                let value = match self.is(Sign::Semi)
                    || self.is(Sign::Close)
                    || self.after_line
                    || self.tok == Tok::End
                {
                    true => None,
                    false => Some(self.expr()?),
                };
                self.end()?;
                Ok(Stmt::Return(value))
            }
            n::kw_if => {
                self.go()?;
                let test = self.in_brackets()?;
                let then = self.statement(false)?;
                let other = match self.eat_word(n::kw_else)? {
                    true => Some(Box::new(self.statement(false)?)),
                    false => None,
                };
                Ok(Stmt::If(test, Box::new(then), other))
            }
            n::kw_for => self.for_loop(),
            n::kw_with => {
                if self.here.strict {
                    return self.wrong("Strict mode code may not include a with statement");
                }
                let name = self.names.of(&alloc::format!("%with{}", self.from));
                self.go()?;
                let of = self.in_brackets()?;
                Ok(Stmt::With(of, self.looped()?, name))
            }
            n::kw_while => {
                self.go()?;
                let test = self.in_brackets()?;
                let body = self.looped()?;
                Ok(Stmt::While(test, body))
            }
            n::kw_do => {
                self.go()?;
                let body = self.looped()?;
                self.need_word(n::kw_while)?;
                let test = self.in_brackets()?;
                self.eat(Sign::Semi)?;
                Ok(Stmt::DoWhile(body, test))
            }
            n::kw_break | n::kw_continue => {
                self.go()?;
                let label = match self.tok {
                    Tok::Word(name, _) if name >= n::kw_last && !self.after_line => {
                        if !self.here.labels.contains(&name) {
                            return self.wrong(&format!(
                                "Undefined label '{}'",
                                self.names.text(name).read()
                            ));
                        }
                        self.go()?;
                        Some(name)
                    }
                    _ => None,
                };
                let inside = match word {
                    n::kw_break => self.here.loops + self.here.switches > 0 || label.is_some(),
                    _ => self.here.loops > 0,
                };
                if !inside {
                    return self.wrong(match word {
                        n::kw_break => "Illegal break statement",
                        _ => "Illegal continue statement: no surrounding iteration statement",
                    });
                }
                self.end()?;
                Ok(match word {
                    n::kw_break => Stmt::Break(label, from),
                    _ => Stmt::Continue(label, from),
                })
            }
            n::kw_throw => {
                self.go()?;
                if self.after_line {
                    return self.wrong("Illegal newline after throw");
                }
                let value = self.expr()?;
                self.end()?;
                Ok(Stmt::Throw(value, from))
            }
            n::kw_try => {
                self.go()?;
                self.need(Sign::Open)?;
                let body = self.block()?;
                let mut catch = None;
                if self.eat_word(n::kw_catch)? {
                    let mut pat = None;
                    if self.eat(Sign::ParOpen)? {
                        pat = Some(self.binding()?);
                        self.need(Sign::ParClose)?;
                    }
                    self.need(Sign::Open)?;
                    catch = Some((pat, self.block()?));
                }
                let mut last = None;
                if self.eat_word(n::kw_finally)? {
                    self.need(Sign::Open)?;
                    last = Some(self.block()?);
                }
                if catch.is_none() && last.is_none() {
                    return self.wrong("Missing catch or finally after try");
                }
                Ok(Stmt::Try(body, catch, last))
            }
            n::kw_switch => self.switch(),
            n::kw_debugger => {
                self.go()?;
                self.end()?;
                Ok(Stmt::Empty)
            }
            n::kw_import => {
                if let (Tok::Sign(Sign::ParOpen | Sign::Dot), _) = self.ahead()? {
                    return self.expression_statement();
                }
                if !self.module {
                    return self.wrong("Cannot use import statement outside a module");
                }
                self.import()
            }
            n::kw_export => {
                if !self.module {
                    return self.unexpected();
                }
                self.export()
            }
            _ => self.labelled(),
        }
    }

    fn labelled(&mut self) -> Read<Stmt> {
        if let Tok::Word(name, _) = self.tok
            && self.may_be_name(name)
            && let (Tok::Sign(Sign::Colon), _) = self.ahead()?
        {
            self.go()?;
            self.go()?;
            self.here.labels.push(name);
            let body = self.statement(false)?;
            self.here.labels.pop();
            return Ok(Stmt::Label(name, Box::new(body)));
        }
        self.expression_statement()
    }

    /// Whether `let` begins a declaration here.
    fn is_let(&mut self, lone: bool) -> Read<bool> {
        let (tok, after_line) = self.ahead()?;
        Ok(match tok {
            Tok::Word(name, _) => {
                (name > n::kw_last || matches!(name, n::kw_import)) && (lone || !after_line)
            }
            Tok::Sign(Sign::SqOpen) => true,
            Tok::Sign(Sign::Open) => lone || !after_line,
            _ => false,
        })
    }

    fn declaration(&mut self, how: Decl) -> Read<Stmt> {
        self.go()?;
        let mut all = Vec::new();
        loop {
            let pat = self.binding()?;
            let value = self.default()?;
            let named = matches!(pat, Pat::Name(..));
            if value.is_none() && !self.no_in && (how == Decl::Const || !named) {
                return self.wrong("Missing initializer in declaration");
            }
            all.push((pat, value));
            if !self.eat(Sign::Comma)? {
                break;
            }
        }
        Ok(Stmt::Decl(how, all))
    }

    fn function_declaration(&mut self, is_async: bool, from: u32) -> Read<Rc<Func>> {
        self.go()?;
        let is_generator = self.eat(Sign::Mul)?;
        let name = self.name()?;
        self.function(name, Kind::Plain, is_async, is_generator, from)
    }

    fn in_brackets(&mut self) -> Read<Expr> {
        self.need(Sign::ParOpen)?;
        let e = self.expr()?;
        self.need(Sign::ParClose)?;
        Ok(e)
    }

    fn looped(&mut self) -> Read<Box<Stmt>> {
        self.here.loops += 1;
        let body = self.statement(false)?;
        self.here.loops -= 1;
        Ok(Box::new(body))
    }

    fn for_loop(&mut self) -> Read<Stmt> {
        self.go()?;
        let waits = self.eat_word(n::await_)?;
        self.need(Sign::ParOpen)?;
        let mut first = None;
        if !self.is(Sign::Semi) {
            let is_let = self.is_word(n::let_) && self.is_let(true)?;
            let how = match self.tok {
                Tok::Word(n::kw_var, false) => Some(Decl::Var),
                Tok::Word(n::kw_const, false) => Some(Decl::Const),
                Tok::Word(n::let_, false) if is_let => Some(Decl::Let),
                _ => None,
            };
            let no_in = core::mem::replace(&mut self.no_in, true);
            if let Some(how) = how {
                let decl = self.declaration(how)?;
                self.no_in = no_in;
                if let Stmt::Decl(_, all) = &decl
                    && all.len() == 1
                    && (self.is_word(n::kw_in) || self.is_word(n::of))
                    && let Stmt::Decl(_, all) = decl
                {
                    let Some((pat, _)) = all.into_iter().next() else {
                        return self.unexpected();
                    };
                    return self.for_each(ForHead::Decl(how, pat), waits);
                }
                first = Some(Box::new(decl));
            } else {
                let starts_async = self.is_word(n::async_);
                let e = self.expr()?;
                self.no_in = no_in;
                let of =
                    self.is_word(n::of) && !(starts_async && matches!(e, Expr::Name(..)) && !waits);
                if self.is_word(n::kw_in) || of {
                    let pat = self.as_pattern(e, false)?;
                    return self.for_each(ForHead::Pat(pat), waits);
                }
                first = Some(Box::new(Stmt::Expr(e)));
            }
        }
        self.need(Sign::Semi)?;
        let test = match self.is(Sign::Semi) {
            true => None,
            false => Some(self.expr()?),
        };
        self.need(Sign::Semi)?;
        let step = match self.is(Sign::ParClose) {
            true => None,
            false => Some(self.expr()?),
        };
        self.need(Sign::ParClose)?;
        let body = self.looped()?;
        Ok(Stmt::For(first, test, step, body))
    }

    fn for_each(&mut self, head: ForHead, waits: bool) -> Read<Stmt> {
        if self.eat_word(n::kw_in)? {
            let of = self.expr()?;
            self.need(Sign::ParClose)?;
            return Ok(Stmt::ForIn(head, of, self.looped()?));
        }
        self.need_word(n::of)?;
        let of = self.assign()?;
        self.need(Sign::ParClose)?;
        Ok(Stmt::ForOf(head, of, self.looped()?, waits))
    }

    fn switch(&mut self) -> Read<Stmt> {
        self.go()?;
        let on = self.in_brackets()?;
        self.need(Sign::Open)?;
        self.here.switches += 1;
        let mut cases = Vec::new();
        while !self.eat(Sign::Close)? {
            let test = if self.eat_word(n::kw_default)? {
                None
            } else {
                self.need_word(n::kw_case)?;
                Some(self.expr()?)
            };
            self.need(Sign::Colon)?;
            let mut body = Vec::new();
            while !(self.is(Sign::Close) || self.is_word(n::kw_case) || self.is_word(n::kw_default))
            {
                if self.tok == Tok::End {
                    return self.unexpected();
                }
                body.push(self.statement(true)?);
            }
            cases.push((test, body));
        }
        self.here.switches -= 1;
        Ok(Stmt::Switch(on, cases))
    }

    // ----- modules -----

    fn module_name(&mut self) -> Read<Text> {
        let Tok::Str(text) = &self.tok else {
            return self.unexpected();
        };
        let text = text.clone();
        self.go()?;
        // `with { type: "json" }` says nothing that is needed.
        if self.eat_word(n::kw_with)? {
            self.need(Sign::Open)?;
            while !self.eat(Sign::Close)? {
                if self.tok == Tok::End {
                    return self.unexpected();
                }
                self.go()?;
            }
        }
        Ok(text)
    }

    /// A name a module gives something, which may be a string.
    fn export_name(&mut self) -> Read<Name> {
        if let Tok::Str(text) = &self.tok {
            let name = self.names.add(&text.clone());
            self.go()?;
            return Ok(name);
        }
        self.any_word()
    }

    fn import(&mut self) -> Read<Stmt> {
        self.go()?;
        let mut all = Vec::new();
        if let Tok::Str(_) = self.tok {
            let from = self.module_name()?;
            self.end()?;
            return Ok(Stmt::Import(from, all));
        }
        let mut more = true;
        if !self.is(Sign::Mul) && !self.is(Sign::Open) {
            all.push((Some(n::kw_default), self.name()?));
            more = self.eat(Sign::Comma)?;
        }
        if more && self.eat(Sign::Mul)? {
            self.need_word(n::as_)?;
            all.push((None, self.name()?));
        } else if more {
            self.need(Sign::Open)?;
            while !self.eat(Sign::Close)? {
                let theirs = self.export_name()?;
                let ours = match self.eat_word(n::as_)? {
                    true => self.name()?,
                    false => theirs,
                };
                all.push((Some(theirs), ours));
                if !self.is(Sign::Close) {
                    self.need(Sign::Comma)?;
                }
            }
        }
        self.need_word(n::from)?;
        let from = self.module_name()?;
        self.end()?;
        Ok(Stmt::Import(from, all))
    }

    fn export(&mut self) -> Read<Stmt> {
        let begin = self.from;
        self.go()?;
        if self.eat(Sign::Mul)? {
            let name = match self.eat_word(n::as_)? {
                true => Some(self.export_name()?),
                false => None,
            };
            self.need_word(n::from)?;
            let from = self.module_name()?;
            self.end()?;
            return Ok(Stmt::ExportAll(from, name));
        }
        if self.eat(Sign::Open)? {
            let mut all = Vec::new();
            while !self.eat(Sign::Close)? {
                let ours = self.export_name()?;
                let theirs = match self.eat_word(n::as_)? {
                    true => self.export_name()?,
                    false => ours,
                };
                all.push((ours, theirs));
                if !self.is(Sign::Close) {
                    self.need(Sign::Comma)?;
                }
            }
            let from = match self.eat_word(n::from)? {
                true => Some(self.module_name()?),
                false => None,
            };
            self.end()?;
            return Ok(Stmt::Export(from, all));
        }
        if self.eat_word(n::kw_default)? {
            let from = self.from;
            let is_async = self.is_word(n::async_)
                && matches!(self.ahead()?, (Tok::Word(n::kw_function, false), false));
            if is_async {
                self.go()?;
            }
            if self.is_word(n::kw_function) {
                self.go()?;
                let is_generator = self.eat(Sign::Mul)?;
                let name = match self.is(Sign::ParOpen) {
                    true => n::star_default,
                    false => self.name()?,
                };
                let f = self.function(name, Kind::Plain, is_async, is_generator, from)?;
                return Ok(Stmt::Block(Vec::from([
                    Stmt::Func(f),
                    Stmt::Export(None, Vec::from([(name, n::kw_default)])),
                ])));
            }
            if self.is_word(n::kw_class) {
                let mut class = self.class(false)?;
                if class.name == n::empty {
                    class.name = n::star_default;
                }
                let name = class.name;
                return Ok(Stmt::Block(Vec::from([
                    Stmt::Class(Box::new(class)),
                    Stmt::Export(None, Vec::from([(name, n::kw_default)])),
                ])));
            }
            let e = self.assign()?;
            self.end()?;
            return Ok(Stmt::ExportDefault(e));
        }
        let what = self.statement(true)?;
        let mut names = Vec::new();
        match &what {
            Stmt::Decl(_, all) => all.iter().for_each(|(pat, _)| names_in(pat, &mut names)),
            Stmt::Func(f) => names.push(f.name),
            Stmt::Class(c) => names.push(c.name),
            _ => {
                return Err(Wrong {
                    what: "Unexpected token 'export'".to_string(),
                    at: begin,
                });
            }
        }
        let all = names.into_iter().map(|name| (name, name)).collect();
        Ok(Stmt::Block(Vec::from([what, Stmt::Export(None, all)])))
    }

    // ----- classes -----

    fn class(&mut self, named: bool) -> Read<Class> {
        let from = self.from;
        self.go()?;
        let strict = core::mem::replace(&mut self.here.strict, true);
        let mut name = n::empty;
        if !self.is(Sign::Open) && !self.is_word(n::kw_extends) {
            name = self.name()?;
        } else if named {
            return self.unexpected();
        }
        let parent = match self.eat_word(n::kw_extends)? {
            true => Some(self.left_side()?),
            false => None,
        };
        self.need(Sign::Open)?;
        let mut class = Class {
            name,
            parent,
            maker: None,
            members: Vec::new(),
            src: (from, 0),
        };
        while !self.is(Sign::Close) {
            if self.eat(Sign::Semi)? {
                continue;
            }
            self.class_member(&mut class)?;
        }
        class.src.1 = self.from + 1;
        self.here.strict = strict;
        self.go()?;
        Ok(class)
    }

    /// Whether the word at hand is only a name of a member, by what follows it.
    fn is_member_name(&mut self) -> Read<bool> {
        Ok(matches!(
            self.ahead()?.0,
            Tok::Sign(
                Sign::ParOpen | Sign::Set | Sign::Semi | Sign::Close | Sign::Comma | Sign::Colon
            )
        ))
    }

    fn class_member(&mut self, class: &mut Class) -> Read<()> {
        let from = self.from;
        let mut is_static = false;
        if self.is_word(n::static_) && !self.is_member_name()? {
            self.go()?;
            is_static = true;
            if self.is(Sign::Open) {
                let outer = self.enter(false, false, false);
                self.go()?;
                let body = self.body()?;
                let src = (from, self.from + 1);
                let f = self.finished(n::empty, Vec::new(), None, body, Kind::Fields, src);
                self.leave(outer, &f);
                self.need(Sign::Close)?;
                class.members.push(ClassMember {
                    is_static,
                    what: Part::Block(Rc::new(f)),
                });
                return Ok(());
            }
        }
        let how = self.modifiers()?;
        let key = self.class_key()?;
        let name = match key {
            Key::Name(name) | Key::Private(name) => name,
            Key::Computed(_) => n::empty,
        };
        let what = if self.is(Sign::ParOpen) {
            let is_maker = !is_static && matches!(key, Key::Name(n::constructor));
            if is_maker {
                let kind = match class.parent {
                    Some(_) => Kind::DerivedMaker,
                    None => Kind::Maker,
                };
                class.maker = Some(self.function(class.name, kind, false, false, from)?);
                return Ok(());
            }
            let f = self.function(name, Kind::Method, how.is_async, how.is_generator, from)?;
            match how.accessor {
                None => Part::Method(key, f),
                Some(true) => Part::Get(key, f),
                Some(false) => Part::Set(key, f),
            }
        } else {
            let mut value = None;
            if self.is(Sign::Set) {
                let outer = self.enter(false, false, false);
                self.go()?;
                let no_in = core::mem::replace(&mut self.no_in, false);
                let e = self.assign()?;
                self.no_in = no_in;
                let body = Vec::from([Stmt::Return(Some(e))]);
                let src = (from, self.ended);
                let f = self.finished(name, Vec::new(), None, body, Kind::Fields, src);
                self.leave(outer, &f);
                value = Some(Rc::new(f));
            }
            self.end()?;
            Part::Field(key, value)
        };
        class.members.push(ClassMember { is_static, what });
        Ok(())
    }

    fn class_key(&mut self) -> Read<Key> {
        if let Tok::Private(name) = self.tok {
            self.go()?;
            return Ok(Key::Private(name));
        }
        self.key()
    }

    fn modifiers(&mut self) -> Read<Modifiers> {
        let mut how = Modifiers::default();
        if self.is_word(n::async_) && !self.is_member_name()? && !self.ahead()?.1 {
            self.go()?;
            how.is_async = true;
        }
        if self.eat(Sign::Mul)? {
            how.is_generator = true;
        }
        for (word, get) in [(n::get, true), (n::set, false)] {
            if !how.is_async
                && !how.is_generator
                && how.accessor.is_none()
                && self.is_word(word)
                && !self.is_member_name()?
            {
                self.go()?;
                how.accessor = Some(get);
            }
        }
        Ok(how)
    }

    /// The name of a property.
    fn key(&mut self) -> Read<Key> {
        let key = match &self.tok {
            Tok::Word(name, _) => Key::Name(*name),
            Tok::Str(text) => {
                let text = text.clone();
                match super::value::as_index(&text) {
                    Some(at) => Key::Computed(Expr::Num(f64::from(at))),
                    None => Key::Name(self.names.add(&text)),
                }
            }
            Tok::Num(v) => Key::Computed(Expr::Num(*v)),
            Tok::Big(text) => Key::Computed(Expr::Str(text.clone())),
            Tok::Sign(Sign::SqOpen) => {
                self.go()?;
                let no_in = core::mem::replace(&mut self.no_in, false);
                let e = self.assign()?;
                self.no_in = no_in;
                self.need(Sign::SqClose)?;
                return Ok(Key::Computed(e));
            }
            _ => return self.unexpected(),
        };
        self.go()?;
        Ok(key)
    }

    // ----- expressions -----

    fn expr(&mut self) -> Read<Expr> {
        let first = self.assign()?;
        if !self.is(Sign::Comma) {
            return Ok(first);
        }
        let mut all = Vec::from([first]);
        while self.eat(Sign::Comma)? {
            all.push(self.assign()?);
        }
        Ok(Expr::Seq(all))
    }

    fn assign(&mut self) -> Read<Expr> {
        self.deeper(Self::assign_here)
    }

    fn assign_here(&mut self) -> Read<Expr> {
        let (from, mark) = (self.from, self.mark());
        if let Tok::Word(word, _) = self.tok {
            if word == n::yield_ && self.here.is_generator {
                return self.yielding();
            }
            if word == n::async_ && self.is_word(n::async_) {
                match self.ahead()? {
                    // `async x => …`
                    (Tok::Word(name, _), false) if name > n::kw_last => {
                        self.go()?;
                        let at = self.from;
                        let name = self.name()?;
                        if self.is(Sign::Arrow) {
                            let params = Vec::from([(Pat::Name(name, at), None)]);
                            return self.arrow(params, None, true, mark, from);
                        }
                        return self.unexpected();
                    }
                    _ => {}
                }
            }
        }
        let left = self.conditional()?;
        if self.is(Sign::Arrow) {
            match left {
                Expr::Name(name, at) => {
                    return self.arrow(
                        Vec::from([(Pat::Name(name, at), None)]),
                        None,
                        false,
                        mark,
                        from,
                    );
                }
                Expr::Cover(items) => {
                    let (params, rest) = self.as_params(items)?;
                    return self.arrow(params, rest, false, mark, from);
                }
                // `async (…) => …`, which looked like a call.
                Expr::Call(callee, items, false, _)
                    if matches!(*callee, Expr::Name(n::async_, _)) =>
                {
                    let (params, rest) = self.as_params(items)?;
                    return self.arrow(params, rest, true, mark, from);
                }
                Expr::Paren(e) => {
                    let items = match *e {
                        Expr::Seq(all) => all.into_iter().map(Item::One).collect(),
                        e => Vec::from([Item::One(e)]),
                    };
                    let (params, rest) = self.as_params(items)?;
                    return self.arrow(params, rest, false, mark, from);
                }
                _ => return self.unexpected(),
            }
        }
        if let Expr::Cover(..) = left {
            return self.unexpected();
        }
        let Tok::Sign(sign) = self.tok else {
            return Ok(left);
        };
        if sign == Sign::Set {
            let pat = match left {
                Expr::Array(_) | Expr::Object(_) => self.as_pattern(left, false)?,
                Expr::Name(..)
                | Expr::Dot(..)
                | Expr::At(..)
                | Expr::Private(..)
                | Expr::Paren(_) => match self.as_pattern(left, false) {
                    Ok(pat) if !matches!(pat, Pat::Array(..) | Pat::Object(..)) => pat,
                    _ => return self.wrong("Invalid left-hand side in assignment"),
                },
                _ => return self.wrong("Invalid left-hand side in assignment"),
            };
            self.go()?;
            let value = self.assign()?;
            return Ok(Expr::Assign(Box::new(pat), Box::new(value)));
        }
        if let Some(op) = set_with(sign) {
            let left = self.target(left, "Invalid left-hand side in assignment")?;
            self.go()?;
            let value = self.assign()?;
            return Ok(Expr::AssignOp(op, Box::new(left), Box::new(value)));
        }
        Ok(left)
    }

    /// `e`, which must be something that can be given a value.
    fn target(&self, e: Expr, or: &str) -> Read<Expr> {
        match e {
            Expr::Name(..)
            | Expr::Dot(_, _, false, _)
            | Expr::At(_, _, false, _)
            | Expr::Private(_, _, false, _) => Ok(e),
            Expr::Paren(inner) => self.target(*inner, or),
            _ => self.wrong(or),
        }
    }

    #[allow(clippy::type_complexity)]
    fn as_params(&self, items: Vec<Item>) -> Read<(Vec<(Pat, Option<Expr>)>, Option<Pat>)> {
        let mut params = Vec::new();
        let last = items.len();
        for (at, item) in items.into_iter().enumerate() {
            match item {
                Item::One(e) => params.push(self.with_default(e, true)?),
                Item::Spread(e) if at + 1 == last => {
                    return Ok((params, Some(self.as_pattern(e, true)?)));
                }
                _ => return self.wrong("Invalid destructuring assignment target"),
            }
        }
        Ok((params, None))
    }

    fn yielding(&mut self) -> Read<Expr> {
        self.go()?;
        if self.after_line
            || matches!(
                self.tok,
                Tok::End
                    | Tok::Sign(
                        Sign::Semi
                            | Sign::Close
                            | Sign::ParClose
                            | Sign::SqClose
                            | Sign::Comma
                            | Sign::Colon
                    )
                    | Tok::Word(n::kw_in | n::of, false)
            )
        {
            return Ok(Expr::Yield(None));
        }
        if self.eat(Sign::Mul)? {
            return Ok(Expr::YieldAll(Box::new(self.assign()?)));
        }
        Ok(Expr::Yield(Some(Box::new(self.assign()?))))
    }

    fn conditional(&mut self) -> Read<Expr> {
        let test = self.binary(0)?;
        if !self.is(Sign::Ask) {
            return Ok(test);
        }
        self.go()?;
        let no_in = core::mem::replace(&mut self.no_in, false);
        let then = self.assign()?;
        self.no_in = no_in;
        self.need(Sign::Colon)?;
        let other = self.assign()?;
        Ok(Expr::Cond(Box::new(test), Box::new(then), Box::new(other)))
    }

    /// Signs between two that bind harder than `least`.
    fn binary(&mut self, least: u8) -> Read<Expr> {
        let mut left = if let Tok::Private(name) = self.tok {
            self.go()?;
            if !self.is_word(n::kw_in) || least >= 8 {
                return self.unexpected();
            }
            self.go()?;
            self.speak(name);
            let of = self.binary(8)?;
            Expr::PrivateIn(name, Box::new(of))
        } else {
            self.unary()?
        };
        loop {
            let at = self.from;
            match self.tok {
                Tok::Sign(sign) => {
                    let power = power_of(sign);
                    if power == 0 || power <= least {
                        return Ok(left);
                    }
                    if sign == Sign::Pow
                        && matches!(
                            left,
                            Expr::Unary(..)
                                | Expr::Typeof(_)
                                | Expr::Void(_)
                                | Expr::Delete(_)
                                | Expr::Await(_)
                        )
                    {
                        return self.wrong("Unary operator used immediately before exponentiation expression. Parenthesis must be used to disambiguate operator precedence");
                    }
                    self.go()?;
                    // `**` binds to the right.
                    let right = self
                        .deeper(|p| p.binary(if sign == Sign::Pow { power - 1 } else { power }))?;
                    let (l, r) = (Box::new(left), Box::new(right));
                    left = match sign {
                        Sign::And | Sign::Or | Sign::Else => {
                            let mixed = |e: &Expr| match (sign, e) {
                                (Sign::Else, Expr::Logic(s, ..)) => *s != Sign::Else,
                                (_, Expr::Logic(s, ..)) => *s == Sign::Else,
                                _ => false,
                            };
                            if mixed(&l) || mixed(&r) {
                                return self.wrong("Unexpected token '??'");
                            }
                            Expr::Logic(sign, l, r)
                        }
                        _ => Expr::Binary(sign, l, r),
                    };
                }
                Tok::Word(word @ (n::kw_in | n::kw_instanceof), false) if least < 8 => {
                    if word == n::kw_in && self.no_in {
                        return Ok(left);
                    }
                    self.go()?;
                    let right = Box::new(self.deeper(|p| p.binary(8))?);
                    left = match word {
                        n::kw_in => Expr::In(Box::new(left), right),
                        _ => Expr::InstanceOf(Box::new(left), right, at),
                    };
                }
                _ => return Ok(left),
            }
        }
    }

    fn unary(&mut self) -> Read<Expr> {
        self.deeper(Self::unary_here)
    }

    fn unary_here(&mut self) -> Read<Expr> {
        match self.tok {
            Tok::Sign(sign @ (Sign::Add | Sign::Sub | Sign::Not | Sign::BitNot)) => {
                self.go()?;
                let e = self.unary()?;
                if let (Sign::Sub, Expr::Num(v)) = (sign, &e) {
                    // Still not to stand before `**`, which then sees no sign; rare enough.
                    return Ok(Expr::Num(-v));
                }
                return Ok(Expr::Unary(sign, Box::new(e)));
            }
            Tok::Sign(sign @ (Sign::Inc | Sign::Dec)) => {
                self.go()?;
                let e = self.unary()?;
                let e = self.target(e, "Invalid left-hand side expression in prefix operation")?;
                return Ok(Expr::Step(sign == Sign::Inc, true, Box::new(e)));
            }
            Tok::Word(word @ (n::kw_typeof | n::kw_void | n::kw_delete), false) => {
                self.go()?;
                let e = Box::new(self.unary()?);
                return Ok(match word {
                    n::kw_typeof => Expr::Typeof(e),
                    n::kw_void => Expr::Void(e),
                    _ => Expr::Delete(e),
                });
            }
            Tok::Word(n::await_, false) if self.here.is_async => {
                self.go()?;
                return Ok(Expr::Await(Box::new(self.unary()?)));
            }
            _ => {}
        }
        let e = self.left_side()?;
        if let Tok::Sign(sign @ (Sign::Inc | Sign::Dec)) = self.tok
            && !self.after_line
        {
            let e = self.target(e, "Invalid left-hand side expression in postfix operation")?;
            self.go()?;
            return Ok(Expr::Step(sign == Sign::Inc, false, Box::new(e)));
        }
        Ok(e)
    }

    fn args(&mut self) -> Read<Vec<Item>> {
        self.need(Sign::ParOpen)?;
        let no_in = core::mem::replace(&mut self.no_in, false);
        let mut all = Vec::new();
        while !self.is(Sign::ParClose) {
            all.push(match self.eat(Sign::Dots)? {
                true => Item::Spread(self.assign()?),
                false => Item::One(self.assign()?),
            });
            if !self.is(Sign::ParClose) {
                self.need(Sign::Comma)?;
            }
        }
        self.no_in = no_in;
        self.go()?;
        Ok(all)
    }

    fn new_expr(&mut self) -> Read<Expr> {
        let at = self.from;
        self.go()?;
        if self.eat(Sign::Dot)? {
            self.need_word(n::target)?;
            self.speak(n::new_target);
            return Ok(Expr::NewTarget);
        }
        let callee = match self.is_word(n::kw_new) {
            true => self.deeper(Self::new_expr)?,
            false => self.primary()?,
        };
        let callee = self.trail(callee, false)?;
        let args = match self.is(Sign::ParOpen) {
            true => self.args()?,
            false => Vec::new(),
        };
        Ok(Expr::New(Box::new(callee), args, at))
    }

    fn left_side(&mut self) -> Read<Expr> {
        let e = match self.is_word(n::kw_new) {
            true => self.new_expr()?,
            false => self.primary()?,
        };
        if let Expr::Cover(..) = e {
            return Ok(e);
        }
        self.trail(e, true)
    }

    /// What follows a value: members, calls, templates.
    fn trail(&mut self, mut e: Expr, calls: bool) -> Read<Expr> {
        let mut maybe = false;
        loop {
            let at = self.from;
            match &self.tok {
                Tok::Sign(Sign::Dot) => {
                    self.go()?;
                    if let Tok::Private(name) = self.tok {
                        self.go()?;
                        self.speak(name);
                        e = Expr::Private(Box::new(e), name, false, at);
                    } else {
                        let at = self.from;
                        e = Expr::Dot(Box::new(e), self.any_word()?, false, at);
                    }
                }
                Tok::Sign(Sign::Maybe) if calls => {
                    self.go()?;
                    maybe = true;
                    e = match self.tok {
                        Tok::Sign(Sign::ParOpen) => {
                            let args = self.args()?;
                            Expr::Call(Box::new(e), args, true, at)
                        }
                        Tok::Sign(Sign::SqOpen) => {
                            let index = self.index()?;
                            Expr::At(Box::new(e), Box::new(index), true, at)
                        }
                        Tok::Private(name) => {
                            self.go()?;
                            self.speak(name);
                            Expr::Private(Box::new(e), name, true, at)
                        }
                        _ => Expr::Dot(Box::new(e), self.any_word()?, true, at),
                    };
                }
                Tok::Sign(Sign::SqOpen) => {
                    let index = self.index()?;
                    e = Expr::At(Box::new(e), Box::new(index), false, at);
                }
                Tok::Sign(Sign::ParOpen) if calls => {
                    let args = self.args()?;
                    e = Expr::Call(Box::new(e), args, false, at);
                }
                Tok::Piece(..) => {
                    let (pieces, between) = self.template()?;
                    e = Expr::Tagged(Box::new(e), pieces, between, at);
                }
                _ => break,
            }
        }
        Ok(match maybe {
            true => Expr::Chain(Box::new(e)),
            false => e,
        })
    }

    fn index(&mut self) -> Read<Expr> {
        self.go()?;
        let no_in = core::mem::replace(&mut self.no_in, false);
        let e = self.expr()?;
        self.no_in = no_in;
        self.need(Sign::SqClose)?;
        Ok(e)
    }

    #[allow(clippy::type_complexity)]
    fn template(&mut self) -> Read<(Vec<(Option<Text>, Text)>, Vec<Expr>)> {
        let mut pieces = Vec::new();
        let mut between = Vec::new();
        let no_in = core::mem::replace(&mut self.no_in, false);
        loop {
            let Tok::Piece(meant, written, last) = self.tok.clone() else {
                return self.unexpected();
            };
            pieces.push((meant, written));
            self.go()?;
            if last {
                break;
            }
            between.push(self.expr()?);
            if !self.is(Sign::Close) {
                return self.unexpected();
            }
            self.tok = self.lex.piece()?;
        }
        self.no_in = no_in;
        Ok((pieces, between))
    }

    fn primary(&mut self) -> Read<Expr> {
        let at = self.from;
        match self.tok.clone() {
            Tok::Num(v) => {
                self.go()?;
                Ok(Expr::Num(v))
            }
            Tok::Str(text) => {
                self.go()?;
                Ok(Expr::Str(text))
            }
            Tok::Big(text) => {
                self.go()?;
                Ok(Expr::Big(text))
            }
            Tok::Piece(..) => {
                let (pieces, between) = self.template()?;
                let mut all = Vec::new();
                for (meant, _) in pieces {
                    match meant {
                        Some(text) => all.push(text),
                        None => return self.wrong("Invalid escape sequence in template"),
                    }
                }
                Ok(Expr::Template(all, between))
            }
            Tok::Sign(Sign::ParOpen) => self.brackets(),
            Tok::Sign(Sign::SqOpen) => self.array(),
            Tok::Sign(Sign::Open) => self.object(),
            Tok::Sign(Sign::Div | Sign::DivSet) => {
                self.lex.at = self.from as usize + 1;
                let (body, flags) = self.lex.regex()?;
                self.go()?;
                Ok(Expr::Regex(body, flags))
            }
            Tok::Word(word, escaped) => self.word(word, escaped, at),
            _ => self.unexpected(),
        }
    }

    fn word(&mut self, word: Name, escaped: bool, at: u32) -> Read<Expr> {
        if escaped || word > n::kw_last {
            if word == n::async_
                && !escaped
                && let (Tok::Word(n::kw_function, false), false) = self.ahead()?
            {
                self.go()?;
                return self.function_expression(true, at);
            }
            let name = self.name()?;
            self.speak(name);
            return Ok(Expr::Name(name, at));
        }
        match word {
            n::kw_function => self.function_expression(false, at),
            n::kw_class => Ok(Expr::Class(Box::new(self.class(false)?))),
            n::kw_this => {
                self.go()?;
                self.speak(n::this_);
                Ok(Expr::This(at))
            }
            n::kw_null => {
                self.go()?;
                Ok(Expr::Null)
            }
            n::kw_true | n::kw_false => {
                self.go()?;
                Ok(Expr::Bool(word == n::kw_true))
            }
            n::kw_super => {
                self.go()?;
                self.speak(n::this_);
                self.speak(n::home);
                if self.is(Sign::ParOpen) {
                    self.speak(n::new_target);
                    let args = self.args()?;
                    return Ok(Expr::SuperCall(args, at));
                }
                if !self.is(Sign::Dot) && !self.is(Sign::SqOpen) {
                    return self.wrong("'super' keyword unexpected here");
                }
                Ok(Expr::Super)
            }
            n::kw_import => {
                self.go()?;
                if self.eat(Sign::Dot)? {
                    self.need_word(n::meta)?;
                    return Ok(Expr::ImportMeta);
                }
                self.need(Sign::ParOpen)?;
                let e = self.assign()?;
                if self.eat(Sign::Comma)? && !self.is(Sign::ParClose) {
                    self.assign()?;
                    self.eat(Sign::Comma)?;
                }
                self.need(Sign::ParClose)?;
                Ok(Expr::Import(Box::new(e)))
            }
            n::kw_new => self.new_expr(),
            _ => self.unexpected(),
        }
    }

    fn function_expression(&mut self, is_async: bool, from: u32) -> Read<Expr> {
        self.go()?;
        let is_generator = self.eat(Sign::Mul)?;
        let mut name = n::empty;
        if let Tok::Word(word, _) = self.tok
            && word > n::kw_last
        {
            name = word;
            self.go()?;
        }
        let f = self.function(name, Kind::Plain, is_async, is_generator, from)?;
        if name == n::empty {
            return Ok(Expr::Func(f));
        }
        match Rc::try_unwrap(f) {
            Ok(mut f) => {
                f.own_name = true;
                Ok(Expr::Func(Rc::new(f)))
            }
            Err(f) => Ok(Expr::Func(f)),
        }
    }

    /// From `(`: a value, or what may turn out to be parameters.
    fn brackets(&mut self) -> Read<Expr> {
        self.go()?;
        let no_in = core::mem::replace(&mut self.no_in, false);
        let mut items = Vec::new();
        let mut only_params = false;
        loop {
            if self.is(Sign::ParClose) {
                // `()` and `(a,)`
                only_params = true;
                break;
            }
            if self.eat(Sign::Dots)? {
                let pat_from = self.assign()?;
                items.push(Item::Spread(pat_from));
                only_params = true;
                break;
            }
            items.push(Item::One(self.assign()?));
            if !self.eat(Sign::Comma)? {
                break;
            }
        }
        self.no_in = no_in;
        self.need(Sign::ParClose)?;
        if only_params {
            if !self.is(Sign::Arrow) {
                return self.unexpected();
            }
            return Ok(Expr::Cover(items));
        }
        if items.len() > 1 {
            let all = items
                .into_iter()
                .filter_map(|i| match i {
                    Item::One(e) => Some(e),
                    _ => None,
                })
                .collect();
            return Ok(Expr::Paren(Box::new(Expr::Seq(all))));
        }
        match items.pop() {
            Some(Item::One(e)) => Ok(Expr::Paren(Box::new(e))),
            _ => self.unexpected(),
        }
    }

    fn array(&mut self) -> Read<Expr> {
        self.go()?;
        let no_in = core::mem::replace(&mut self.no_in, false);
        let mut items = Vec::new();
        while !self.is(Sign::SqClose) {
            if self.eat(Sign::Comma)? {
                items.push(Item::Gap);
                continue;
            }
            items.push(match self.eat(Sign::Dots)? {
                true => Item::Spread(self.assign()?),
                false => Item::One(self.assign()?),
            });
            if !self.is(Sign::SqClose) {
                self.need(Sign::Comma)?;
            }
        }
        self.no_in = no_in;
        self.go()?;
        Ok(Expr::Array(items))
    }

    fn object(&mut self) -> Read<Expr> {
        self.go()?;
        let no_in = core::mem::replace(&mut self.no_in, false);
        let mut members = Vec::new();
        while !self.is(Sign::Close) {
            let from = self.from;
            if self.eat(Sign::Dots)? {
                members.push(Member::Spread(self.assign()?));
            } else {
                members.push(self.member(from)?);
            }
            if !self.is(Sign::Close) {
                self.need(Sign::Comma)?;
            }
        }
        self.no_in = no_in;
        self.go()?;
        Ok(Expr::Object(members))
    }

    fn member(&mut self, from: u32) -> Read<Member> {
        let how = self.modifiers()?;
        let short = match self.tok {
            Tok::Word(name, _) if self.may_be_name(name) => Some(name),
            _ => None,
        };
        let key = self.key()?;
        let name = match key {
            Key::Name(name) => name,
            _ => n::empty,
        };
        if self.is(Sign::ParOpen) {
            let f = self.function(name, Kind::Method, how.is_async, how.is_generator, from)?;
            return Ok(match how.accessor {
                None => Member::Method(key, f),
                Some(true) => Member::Get(key, f),
                Some(false) => Member::Set(key, f),
            });
        }
        if self.eat(Sign::Colon)? {
            return Ok(Member::Value(key, self.assign()?));
        }
        let Some(name) = short else {
            return self.unexpected();
        };
        self.speak(name);
        let or = self.default()?;
        Ok(Member::Short(name, or, from))
    }
}

#[derive(Debug, Default)]
struct Modifiers {
    is_async: bool,
    is_generator: bool,
    accessor: Option<bool>,
}

fn only_binds(pat: &Pat) -> bool {
    match pat {
        Pat::Name(..) => true,
        Pat::To(_) => false,
        Pat::Array(items, rest) => {
            items.iter().flatten().all(|(p, _)| only_binds(p))
                && rest.as_ref().is_none_or(|p| only_binds(p))
        }
        Pat::Object(props, rest) => {
            props.iter().all(|(_, p, _)| only_binds(p))
                && rest.as_ref().is_none_or(|p| only_binds(p))
        }
    }
}

/// The names a pattern binds.
pub fn names_in(pat: &Pat, out: &mut Vec<Name>) {
    match pat {
        Pat::Name(name, _) => out.push(*name),
        Pat::To(_) => {}
        Pat::Array(items, rest) => {
            for (p, _) in items.iter().flatten() {
                names_in(p, out);
            }
            if let Some(p) = rest {
                names_in(p, out);
            }
        }
        Pat::Object(props, rest) => {
            for (_, p, _) in props {
                names_in(p, out);
            }
            if let Some(p) = rest {
                names_in(p, out);
            }
        }
    }
}
