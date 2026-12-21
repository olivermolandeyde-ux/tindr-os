// SPDX-License-Identifier: Apache-2.0
//! A small, bounded JavaScript interpreter for the ZELQA browser (M21 stretch
//! goal): numbers, strings, booleans, `var`/`let`/`const`, functions, `if`,
//! `while`, `for`, `return`, arithmetic, comparison and a minimal DOM binding
//! (`document.getElementById`, `textContent`, `value`, `checked`).
//!
//! Source, token count, parser depth and execution steps are bounded; every
//! failure yields a [`JsError`], never a panic.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::html::{Document, Node};
use crate::layout::FormState;

/// Maximum script source length.
pub const MAX_SOURCE: usize = 8192;
/// Maximum tokens in one program.
pub const MAX_TOKENS: usize = 2048;
/// Maximum parser and call nesting.
pub const MAX_DEPTH: usize = 24;
/// Maximum evaluated steps per run.
pub const MAX_STEPS: usize = 20_000;
/// Maximum user functions.
pub const MAX_FUNCS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsError {
    TooLong,
    TooManyTokens,
    BadToken,
    BadNumber,
    UnterminatedString,
    BadSyntax,
    TooDeep,
    TooComplex,
    Steps,
    UnknownFunction,
    BadTarget,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Num(i64),
    Str(String),
    Ident(String),
    Sym(&'static str),
}

fn tokenize(src: &str) -> Result<Vec<Tok>, JsError> {
    if src.len() > MAX_SOURCE {
        return Err(JsError::TooLong);
    }
    let b = src.as_bytes();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if src[i..].starts_with("//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if src[i..].starts_with("/*") {
            let Some(end) = src[i + 2..].find("*/") else {
                return Err(JsError::BadToken);
            };
            i += 2 + end + 2;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            let text = &src[start..i];
            if text.contains('.') {
                // Only integers are supported; reject fractions clearly.
                return Err(JsError::BadNumber);
            }
            let v = text.parse::<i64>().map_err(|_| JsError::BadNumber)?;
            out.push(Tok::Num(v));
        } else if c == b'"' || c == b'\'' {
            let quote = c;
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < b.len() {
                let ch = b[i];
                if ch == quote {
                    i += 1;
                    closed = true;
                    break;
                }
                if ch == b'\\' {
                    i += 1;
                    let Some(&esc) = b.get(i) else {
                        return Err(JsError::UnterminatedString);
                    };
                    s.push(match esc {
                        b'n' => '\n',
                        b't' => '\t',
                        b'"' => '"',
                        b'\'' => '\'',
                        b'\\' => '\\',
                        other => char::from(other),
                    });
                    i += 1;
                    continue;
                }
                // Copy one UTF-8 character.
                let rest = &src[i..];
                let ch = rest.chars().next().ok_or(JsError::UnterminatedString)?;
                s.push(ch);
                i += ch.len_utf8();
            }
            if !closed {
                return Err(JsError::UnterminatedString);
            }
            out.push(Tok::Str(s));
        } else if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$') {
                i += 1;
            }
            let word = &src[start..i];
            let word = match word {
                "true" | "false" => word,
                _ => word,
            };
            out.push(Tok::Ident(word.to_string()));
        } else {
            let two = b.get(i + 1).copied();
            let sym: &'static str = match (c, two) {
                (b'=', Some(b'=')) => "==",
                (b'!', Some(b'=')) => "!=",
                (b'<', Some(b'=')) => "<=",
                (b'>', Some(b'=')) => ">=",
                (b'&', Some(b'&')) => "&&",
                (b'|', Some(b'|')) => "||",
                (b'+', Some(b'=')) => "+=",
                (b'-', Some(b'=')) => "-=",
                _ => "",
            };
            if !sym.is_empty() {
                i += 2;
                out.push(Tok::Sym(sym));
            } else {
                let one: &'static str = match c {
                    b'+' => "+",
                    b'-' => "-",
                    b'*' => "*",
                    b'/' => "/",
                    b'%' => "%",
                    b'=' => "=",
                    b'<' => "<",
                    b'>' => ">",
                    b'!' => "!",
                    b'(' => "(",
                    b')' => ")",
                    b'{' => "{",
                    b'}' => "}",
                    b';' => ";",
                    b',' => ",",
                    b'.' => ".",
                    _ => return Err(JsError::BadToken),
                };
                i += 1;
                out.push(Tok::Sym(one));
            }
        }
        if out.len() > MAX_TOKENS {
            return Err(JsError::TooManyTokens);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Expr {
    Num(i64),
    Str(String),
    Bool(bool),
    Ident(String),
    Member(Box<Expr>, String),
    Call(Box<Expr>, Vec<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Unary(&'static str, Box<Expr>),
    Assign(Box<Expr>, Box<Expr>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Stmt {
    Var(String, Option<Expr>),
    Expr(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
    While(Expr, Vec<Stmt>),
    For(Option<Box<Stmt>>, Option<Expr>, Option<Expr>, Vec<Stmt>),
    Return(Option<Expr>),
    FnDecl(String, Vec<String>, Vec<Stmt>),
    Block(Vec<Stmt>),
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn peek_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Tok::Sym(x)) if *x == s)
    }

    fn peek_ident(&self, s: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(x)) if x == s)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn expect_sym(&mut self, s: &str) -> Result<(), JsError> {
        if self.peek_sym(s) {
            self.pos += 1;
            Ok(())
        } else {
            Err(JsError::BadSyntax)
        }
    }

    fn enter(&mut self) -> Result<(), JsError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err(JsError::TooDeep)
        } else {
            Ok(())
        }
    }

    fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn program(&mut self) -> Result<Vec<Stmt>, JsError> {
        let mut out = Vec::new();
        while self.peek().is_some() {
            if self.peek_sym(";") {
                self.pos += 1;
                continue;
            }
            out.push(self.statement()?);
            if out.len() > 512 {
                return Err(JsError::TooComplex);
            }
        }
        Ok(out)
    }

    fn block(&mut self) -> Result<Vec<Stmt>, JsError> {
        self.enter()?;
        self.expect_sym("{")?;
        let mut out = Vec::new();
        while !self.peek_sym("}") {
            if self.peek().is_none() {
                self.leave();
                return Err(JsError::BadSyntax);
            }
            if self.peek_sym(";") {
                self.pos += 1;
                continue;
            }
            out.push(self.statement()?);
            if out.len() > 512 {
                self.leave();
                return Err(JsError::TooComplex);
            }
        }
        self.pos += 1;
        self.leave();
        Ok(out)
    }

    fn statement(&mut self) -> Result<Stmt, JsError> {
        if self.peek_ident("var") || self.peek_ident("let") || self.peek_ident("const") {
            self.pos += 1;
            let Some(Tok::Ident(name)) = self.next() else {
                return Err(JsError::BadSyntax);
            };
            let init = if self.peek_sym("=") {
                self.pos += 1;
                Some(self.expr()?)
            } else {
                None
            };
            if self.peek_sym(";") {
                self.pos += 1;
            }
            return Ok(Stmt::Var(name, init));
        }
        if self.peek_ident("function") {
            self.pos += 1;
            let Some(Tok::Ident(name)) = self.next() else {
                return Err(JsError::BadSyntax);
            };
            self.expect_sym("(")?;
            let mut params = Vec::new();
            while !self.peek_sym(")") {
                let Some(Tok::Ident(p)) = self.next() else {
                    return Err(JsError::BadSyntax);
                };
                params.push(p);
                if params.len() > 8 {
                    return Err(JsError::TooComplex);
                }
                if self.peek_sym(",") {
                    self.pos += 1;
                } else if !self.peek_sym(")") {
                    return Err(JsError::BadSyntax);
                }
            }
            self.pos += 1;
            let body = self.block()?;
            return Ok(Stmt::FnDecl(name, params, body));
        }
        if self.peek_ident("if") {
            self.pos += 1;
            self.expect_sym("(")?;
            let cond = self.expr()?;
            self.expect_sym(")")?;
            let then = if self.peek_sym("{") {
                self.block()?
            } else {
                vec![self.statement()?]
            };
            let els = if self.peek_ident("else") {
                self.pos += 1;
                if self.peek_sym("{") {
                    self.block()?
                } else {
                    vec![self.statement()?]
                }
            } else {
                Vec::new()
            };
            return Ok(Stmt::If(cond, then, els));
        }
        if self.peek_ident("while") {
            self.pos += 1;
            self.expect_sym("(")?;
            let cond = self.expr()?;
            self.expect_sym(")")?;
            let body = if self.peek_sym("{") {
                self.block()?
            } else {
                vec![self.statement()?]
            };
            return Ok(Stmt::While(cond, body));
        }
        if self.peek_ident("for") {
            self.pos += 1;
            self.expect_sym("(")?;
            let init = if self.peek_sym(";") {
                self.pos += 1;
                None
            } else {
                Some(Box::new(self.statement()?))
            };
            let cond = if self.peek_sym(";") {
                None
            } else {
                Some(self.expr()?)
            };
            self.expect_sym(";")?;
            let step = if self.peek_sym(")") {
                None
            } else {
                Some(self.expr()?)
            };
            self.expect_sym(")")?;
            let body = if self.peek_sym("{") {
                self.block()?
            } else {
                vec![self.statement()?]
            };
            return Ok(Stmt::For(init, cond, step, body));
        }
        if self.peek_ident("return") {
            self.pos += 1;
            let value = if self.peek_sym(";") || self.peek_sym("}") || self.peek().is_none() {
                None
            } else {
                Some(self.expr()?)
            };
            if self.peek_sym(";") {
                self.pos += 1;
            }
            return Ok(Stmt::Return(value));
        }
        if self.peek_sym("{") {
            return Ok(Stmt::Block(self.block()?));
        }
        let e = self.expr()?;
        if self.peek_sym(";") {
            self.pos += 1;
        }
        Ok(Stmt::Expr(e))
    }

    fn expr(&mut self) -> Result<Expr, JsError> {
        self.enter()?;
        let r = self.assign();
        self.leave();
        r
    }

    fn assign(&mut self) -> Result<Expr, JsError> {
        let lhs = self.binary(0)?;
        if self.peek_sym("=") {
            self.pos += 1;
            let rhs = self.assign()?;
            match &lhs {
                Expr::Ident(_) | Expr::Member(_, _) => {
                    Ok(Expr::Assign(Box::new(lhs), Box::new(rhs)))
                }
                _ => Err(JsError::BadTarget),
            }
        } else if self.peek_sym("+=") || self.peek_sym("-=") {
            let op = if self.peek_sym("+=") { "+" } else { "-" };
            self.pos += 1;
            let rhs = self.assign()?;
            let combined = Expr::Binary(op, Box::new(lhs.clone()), Box::new(rhs));
            match &lhs {
                Expr::Ident(_) | Expr::Member(_, _) => {
                    Ok(Expr::Assign(Box::new(lhs), Box::new(combined)))
                }
                _ => Err(JsError::BadTarget),
            }
        } else {
            Ok(lhs)
        }
    }

    fn binary(&mut self, min_prec: u8) -> Result<Expr, JsError> {
        let mut lhs = self.unary()?;
        while let Some((op, prec)) = self.binary_op() {
            if prec < min_prec {
                break;
            }
            self.pos += 1;
            let rhs = self.binary(prec + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn binary_op(&self) -> Option<(&'static str, u8)> {
        let Some(Tok::Sym(s)) = self.peek() else {
            return None;
        };
        let prec = match *s {
            "||" => 1,
            "&&" => 2,
            "==" | "!=" => 3,
            "<" | "<=" | ">" | ">=" => 4,
            "+" | "-" => 5,
            "*" | "/" | "%" => 6,
            _ => return None,
        };
        Some((*s, prec))
    }

    fn unary(&mut self) -> Result<Expr, JsError> {
        if self.peek_sym("-") || self.peek_sym("!") {
            let op = if self.peek_sym("-") { "-" } else { "!" };
            self.pos += 1;
            let e = self.unary()?;
            return Ok(Expr::Unary(op, Box::new(e)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr, JsError> {
        let Some(tok) = self.next() else {
            return Err(JsError::BadSyntax);
        };
        let mut e = match tok {
            Tok::Num(n) => Expr::Num(n),
            Tok::Str(s) => Expr::Str(s),
            Tok::Ident(name) => match name.as_str() {
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                _ => Expr::Ident(name),
            },
            Tok::Sym("(") => {
                let inner = self.expr()?;
                self.expect_sym(")")?;
                inner
            }
            _ => return Err(JsError::BadSyntax),
        };
        loop {
            if self.peek_sym("(") {
                self.pos += 1;
                let mut args = Vec::new();
                while !self.peek_sym(")") {
                    args.push(self.expr()?);
                    if args.len() > 8 {
                        return Err(JsError::TooComplex);
                    }
                    if self.peek_sym(",") {
                        self.pos += 1;
                    } else if !self.peek_sym(")") {
                        return Err(JsError::BadSyntax);
                    }
                }
                self.pos += 1;
                e = Expr::Call(Box::new(e), args);
            } else if self.peek_sym(".") {
                self.pos += 1;
                let Some(Tok::Ident(name)) = self.next() else {
                    return Err(JsError::BadSyntax);
                };
                e = Expr::Member(Box::new(e), name);
            } else {
                break;
            }
        }
        Ok(e)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Num(i64),
    Str(String),
    Bool(bool),
    Obj(String),
    Doc,
    Undefined,
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Value::Num(n) => *n != 0,
            Value::Str(s) => !s.is_empty(),
            Value::Bool(b) => *b,
            Value::Obj(_) | Value::Doc => true,
            Value::Undefined => false,
        }
    }

    fn string(&self) -> String {
        match self {
            Value::Num(n) => format!("{n}"),
            Value::Str(s) => s.clone(),
            Value::Bool(b) => String::from(if *b { "true" } else { "false" }),
            Value::Obj(id) => format!("[objekt {id}]"),
            Value::Doc => String::from("[document]"),
            Value::Undefined => String::from("undefined"),
        }
    }

    fn number(&self) -> i64 {
        match self {
            Value::Num(n) => *n,
            Value::Str(s) => s.trim().parse::<i64>().unwrap_or(0),
            Value::Bool(b) => i64::from(*b),
            _ => 0,
        }
    }
}

#[derive(Debug, Clone)]
struct Function {
    name: String,
    params: Vec<String>,
    body: Vec<Stmt>,
}

enum Flow {
    Normal,
    Return(Value),
}

/// A loaded page script: parsed functions and global variables persist across
/// event handlers.
#[derive(Debug, Clone)]
pub struct Js {
    globals: Vec<(String, Value)>,
    funcs: Vec<Function>,
    ids: Vec<(String, String)>,
    locals: Vec<Vec<(String, Value)>>,
    steps: usize,
    call_depth: usize,
}

impl Js {
    /// Loads all `<script>` texts from `doc`, runs top-level statements and
    /// keeps the resulting globals and functions.
    pub fn load(doc: &Document, form: &mut FormState) -> Result<Js, JsError> {
        let mut source = String::new();
        let mut els = Vec::new();
        doc.root.walk(&mut els);
        for el in &els {
            if el.tag == "script" {
                source.push_str(&el.text());
                source.push('\n');
            }
        }
        let mut ids = Vec::new();
        for el in &els {
            if let Some(id) = el.attr("id")
                && !id.is_empty()
            {
                ids.push((id.to_string(), el.text()));
            }
        }
        let program = Parser {
            toks: tokenize(&source)?,
            pos: 0,
            depth: 0,
        }
        .program()?;
        let mut js = Js {
            globals: Vec::new(),
            funcs: Vec::new(),
            ids,
            locals: Vec::new(),
            steps: 0,
            call_depth: 0,
        };
        js.run_block(&program, form)?;
        Ok(js)
    }

    /// Parses and runs handler source (e.g. an `onclick` attribute) with the
    /// current globals and functions.
    pub fn run_handler(&mut self, source: &str, form: &mut FormState) -> Result<Value, JsError> {
        if source.trim().is_empty() {
            return Ok(Value::Undefined);
        }
        let trimmed = source.trim();
        let program = Parser {
            toks: tokenize(trimmed)?,
            pos: 0,
            depth: 0,
        }
        .program()?;
        self.steps = 0;
        self.call_depth = 0;
        let mut last = Value::Undefined;
        for stmt in &program {
            if let Stmt::Expr(e) = stmt {
                last = self.eval(e, form)?;
                continue;
            }
            match self.exec(stmt, form)? {
                Flow::Normal => {}
                Flow::Return(v) => {
                    last = v;
                    break;
                }
            }
        }
        Ok(last)
    }

    /// Calls a user function by name (used by desktop scripts and tests).
    pub fn call(
        &mut self,
        name: &str,
        args: &[Value],
        form: &mut FormState,
    ) -> Result<Value, JsError> {
        self.steps = 0;
        self.call_depth = 0;
        self.call_function(name, args, form)
    }

    /// Value of a global variable, if any.
    pub fn global(&self, name: &str) -> Option<&Value> {
        self.globals
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }

    fn tick(&mut self) -> Result<(), JsError> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            Err(JsError::Steps)
        } else {
            Ok(())
        }
    }

    fn get_var(&self, name: &str) -> Option<Value> {
        for frame in self.locals.iter().rev() {
            if let Some((_, v)) = frame.iter().rev().find(|(k, _)| k == name) {
                return Some(v.clone());
            }
        }
        self.globals
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    }

    fn set_var(&mut self, name: &str, value: Value) {
        for frame in self.locals.iter_mut().rev() {
            if let Some(slot) = frame.iter_mut().rev().find(|(k, _)| k == name) {
                slot.1 = value;
                return;
            }
        }
        if let Some(slot) = self.globals.iter_mut().rev().find(|(k, _)| k == name) {
            slot.1 = value;
        } else if self.globals.len() < 128 {
            self.globals.push((name.to_string(), value));
        }
    }

    fn declare(&mut self, name: &str, value: Value) {
        if let Some(frame) = self.locals.last_mut() {
            if let Some(slot) = frame.iter_mut().find(|(k, _)| k == name) {
                slot.1 = value;
            } else if frame.len() < 32 {
                frame.push((name.to_string(), value));
            }
        } else {
            self.set_var(name, value);
        }
    }

    fn run_block(&mut self, stmts: &[Stmt], form: &mut FormState) -> Result<Flow, JsError> {
        for stmt in stmts {
            match self.exec(stmt, form)? {
                Flow::Normal => {}
                flow @ Flow::Return(_) => return Ok(flow),
            }
        }
        Ok(Flow::Normal)
    }

    fn exec(&mut self, stmt: &Stmt, form: &mut FormState) -> Result<Flow, JsError> {
        self.tick()?;
        match stmt {
            Stmt::Var(name, init) => {
                let value = match init {
                    Some(e) => self.eval(e, form)?,
                    None => Value::Undefined,
                };
                self.declare(name, value);
            }
            Stmt::Expr(e) => {
                self.eval(e, form)?;
            }
            Stmt::If(cond, then, els) => {
                if self.eval(cond, form)?.truthy() {
                    return self.run_block(then, form);
                }
                return self.run_block(els, form);
            }
            Stmt::While(cond, body) => {
                while self.eval(cond, form)?.truthy() {
                    self.tick()?;
                    if let Flow::Return(v) = self.run_block(body, form)? {
                        return Ok(Flow::Return(v));
                    }
                }
            }
            Stmt::For(init, cond, step, body) => {
                if let Some(init) = init {
                    self.exec(init, form)?;
                }
                loop {
                    if let Some(cond) = cond
                        && !self.eval(cond, form)?.truthy()
                    {
                        break;
                    }
                    self.tick()?;
                    if let Flow::Return(v) = self.run_block(body, form)? {
                        return Ok(Flow::Return(v));
                    }
                    if let Some(step) = step {
                        self.eval(step, form)?;
                    }
                }
            }
            Stmt::Return(value) => {
                let v = match value {
                    Some(e) => self.eval(e, form)?,
                    None => Value::Undefined,
                };
                return Ok(Flow::Return(v));
            }
            Stmt::FnDecl(name, params, body) => {
                if self.funcs.len() >= MAX_FUNCS {
                    return Err(JsError::TooComplex);
                }
                if let Some(existing) = self.funcs.iter_mut().find(|f| f.name == *name) {
                    existing.params = params.clone();
                    existing.body = body.clone();
                } else {
                    self.funcs.push(Function {
                        name: name.clone(),
                        params: params.clone(),
                        body: body.clone(),
                    });
                }
            }
            Stmt::Block(stmts) => return self.run_block(stmts, form),
        }
        Ok(Flow::Normal)
    }

    fn call_function(
        &mut self,
        name: &str,
        args: &[Value],
        form: &mut FormState,
    ) -> Result<Value, JsError> {
        self.call_depth += 1;
        if self.call_depth > MAX_DEPTH {
            self.call_depth -= 1;
            return Err(JsError::TooDeep);
        }
        let Some(func) = self.funcs.iter().find(|f| f.name == name).cloned() else {
            self.call_depth -= 1;
            return Err(JsError::UnknownFunction);
        };
        let mut frame = Vec::new();
        for (i, param) in func.params.iter().enumerate() {
            frame.push((
                param.clone(),
                args.get(i).cloned().unwrap_or(Value::Undefined),
            ));
        }
        self.locals.push(frame);
        let result = self.run_block(&func.body, form);
        self.locals.pop();
        self.call_depth -= 1;
        match result? {
            Flow::Return(v) => Ok(v),
            Flow::Normal => Ok(Value::Undefined),
        }
    }

    fn eval(&mut self, expr: &Expr, form: &mut FormState) -> Result<Value, JsError> {
        self.tick()?;
        match expr {
            Expr::Num(n) => Ok(Value::Num(*n)),
            Expr::Str(s) => Ok(Value::Str(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Ident(name) => {
                if name == "document" {
                    Ok(Value::Doc)
                } else {
                    Ok(self.get_var(name).unwrap_or(Value::Undefined))
                }
            }
            Expr::Member(obj, name) => {
                let base = self.eval(obj, form)?;
                self.read_member(&base, name, form)
            }
            Expr::Call(callee, args) => {
                // document.getElementById("id")
                if let Expr::Member(obj, method) = callee.as_ref()
                    && method == "getElementById"
                    && matches!(obj.as_ref(), Expr::Ident(n) if n == "document")
                {
                    let mut vals = Vec::new();
                    for a in args {
                        vals.push(self.eval(a, form)?);
                    }
                    let id = vals.first().map(Value::string).unwrap_or_default();
                    if self.ids.iter().any(|(known, _)| *known == id) {
                        return Ok(Value::Obj(id));
                    }
                    return Ok(Value::Undefined);
                }
                let args: Vec<Value> = {
                    let mut out = Vec::new();
                    for a in args {
                        out.push(self.eval(a, form)?);
                    }
                    out
                };
                match callee.as_ref() {
                    Expr::Ident(name) => self.call_function(name, &args, form),
                    _ => Err(JsError::UnknownFunction),
                }
            }
            Expr::Binary(op, l, r) => {
                if *op == "&&" {
                    let lv = self.eval(l, form)?;
                    if !lv.truthy() {
                        return Ok(lv);
                    }
                    return self.eval(r, form);
                }
                if *op == "||" {
                    let lv = self.eval(l, form)?;
                    if lv.truthy() {
                        return Ok(lv);
                    }
                    return self.eval(r, form);
                }
                let lv = self.eval(l, form)?;
                let rv = self.eval(r, form)?;
                Ok(match *op {
                    "+" => match (&lv, &rv) {
                        (Value::Num(a), Value::Num(b)) => Value::Num(a.wrapping_add(*b)),
                        _ => Value::Str(format!("{}{}", lv.string(), rv.string())),
                    },
                    "-" => Value::Num(lv.number().wrapping_sub(rv.number())),
                    "*" => Value::Num(lv.number().wrapping_mul(rv.number())),
                    "/" => {
                        let b = rv.number();
                        Value::Num(if b == 0 { 0 } else { lv.number() / b })
                    }
                    "%" => {
                        let b = rv.number();
                        Value::Num(if b == 0 { 0 } else { lv.number() % b })
                    }
                    "==" => Value::Bool(match (&lv, &rv) {
                        (Value::Num(a), Value::Num(b)) => a == b,
                        (Value::Str(a), Value::Str(b)) => a == b,
                        _ => lv.truthy() == rv.truthy(),
                    }),
                    "!=" => Value::Bool(match (&lv, &rv) {
                        (Value::Num(a), Value::Num(b)) => a != b,
                        (Value::Str(a), Value::Str(b)) => a != b,
                        _ => lv.truthy() != rv.truthy(),
                    }),
                    "<" => Value::Bool(lv.number() < rv.number()),
                    "<=" => Value::Bool(lv.number() <= rv.number()),
                    ">" => Value::Bool(lv.number() > rv.number()),
                    ">=" => Value::Bool(lv.number() >= rv.number()),
                    _ => Value::Undefined,
                })
            }
            Expr::Unary(op, e) => {
                let v = self.eval(e, form)?;
                Ok(match *op {
                    "-" => Value::Num(v.number().wrapping_neg()),
                    "!" => Value::Bool(!v.truthy()),
                    _ => Value::Undefined,
                })
            }
            Expr::Assign(target, value) => {
                let v = self.eval(value, form)?;
                match target.as_ref() {
                    Expr::Ident(name) => {
                        self.set_var(name, v.clone());
                    }
                    Expr::Member(obj, name) => {
                        let base = self.eval(obj, form)?;
                        if let Value::Obj(id) = base {
                            match name.as_str() {
                                "textContent" => form.set_text(&id, &v.string()),
                                "value" => form.set_value(&id, &v.string()),
                                "checked" => form.set_checked(&id, v.truthy()),
                                _ => return Err(JsError::BadTarget),
                            }
                        } else {
                            return Err(JsError::BadTarget);
                        }
                    }
                    _ => return Err(JsError::BadTarget),
                };
                Ok(v)
            }
        }
    }

    fn read_member(&self, base: &Value, name: &str, form: &FormState) -> Result<Value, JsError> {
        if let Value::Obj(id) = base {
            return Ok(match name {
                "textContent" => Value::Str(
                    form.text(id)
                        .map(str::to_string)
                        .or_else(|| {
                            self.ids
                                .iter()
                                .find(|(known, _)| known == id)
                                .map(|(_, text)| text.clone())
                        })
                        .unwrap_or_default(),
                ),
                "value" => Value::Str(form.value(id).to_string()),
                "checked" => Value::Bool(form.checked(id)),
                _ => Value::Undefined,
            });
        }
        if matches!(base, Value::Doc) {
            return Ok(Value::Undefined);
        }
        Ok(Value::Undefined)
    }
}

/// Collects the text of a `<script>` node (helper for callers that walk the DOM).
pub fn script_text(nodes: &[Node]) -> String {
    let mut out = String::new();
    for node in nodes {
        if let Node::Text(t) = node {
            out.push_str(t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;
    use crate::pages;

    fn run(src: &str) -> Result<Value, JsError> {
        let doc = html::parse(&format!("<body><script>{src}</script></body>")).unwrap();
        let mut form = FormState::new();
        let mut js = Js::load(&doc, &mut form)?;
        js.run_handler("main()", &mut form)
    }

    #[test]
    fn arithmetic_functions_loops_and_strings() {
        let v = run("function main() { var s = 0; for (var i = 1; i <= 5; i = i + 1) { s = s + i; } return \"sum=\" + s; }").unwrap();
        assert_eq!(v, Value::Str(String::from("sum=15")));
        let v =
            run("function add(a, b) { return a + b; } function main() { return add(2, 3) * 4; }")
                .unwrap();
        assert_eq!(v, Value::Num(20));
        let v = run("function main() { var x = 1; while (x < 10) { x = x * 2; } if (x == 16) { return true; } else { return false; } }").unwrap();
        assert_eq!(v, Value::Bool(true));
        let v = run("function main() { return -3 + 10 % 4 + 6 / 2; }").unwrap();
        assert_eq!(v, Value::Num(2));
    }

    #[test]
    fn script_mutates_the_dom_and_form_state() {
        let page = pages::page("skjema").unwrap();
        let doc = html::parse(page.html).unwrap();
        let mut form = FormState::new();
        let mut js = Js::load(&doc, &mut form).unwrap();
        js.run_handler("tell()", &mut form).unwrap();
        js.run_handler("tell()", &mut form).unwrap();
        assert_eq!(form.text("tall"), Some("Talt 2 ganger"));
        form.set_value("navn", "Åse");
        form.set_checked("abonner", true);
        js.run_handler("send()", &mut form).unwrap();
        assert_eq!(form.text("svar"), Some("Hei Åse (true)"));
        assert_eq!(js.global("count"), Some(&Value::Num(2)));
        // The unchanged page text is readable through textContent.
        js.call("send", &[], &mut form).unwrap();
        assert_eq!(form.text("svar"), Some("Hei Åse (true)"));
    }

    #[test]
    fn bounds_errors_and_unknown_names() {
        let doc = html::parse("<body><script>function main() { while (true) { } }</script></body>")
            .unwrap();
        let mut form = FormState::new();
        let mut js = Js::load(&doc, &mut form).unwrap();
        assert_eq!(js.run_handler("main()", &mut form), Err(JsError::Steps));
        let doc = html::parse("<body><script>function f(n) { return f(n + 1); } function main() { return f(0); }</script></body>").unwrap();
        let mut form = FormState::new();
        let mut js = Js::load(&doc, &mut form).unwrap();
        assert_eq!(js.run_handler("main()", &mut form), Err(JsError::TooDeep));
        let doc = html::parse("<body><script>function main() { return ukjent(); }</script></body>")
            .unwrap();
        let mut js = Js::load(&doc, &mut form).unwrap();
        assert_eq!(
            js.run_handler("main()", &mut form),
            Err(JsError::UnknownFunction)
        );
        assert_eq!(tokenize("\"aldri slutt"), Err(JsError::UnterminatedString));
        assert_eq!(tokenize("1.5"), Err(JsError::BadNumber));
        assert_eq!(
            tokenize("var = ;"),
            Ok(vec![
                Tok::Ident(String::from("var")),
                Tok::Sym("="),
                Tok::Sym(";")
            ])
        );
        assert!(
            Js::load(
                &html::parse("<body><script>function (</script></body>").unwrap(),
                &mut form
            )
            .is_err()
        );
    }

    #[test]
    fn parser_and_interpreter_fuzz_never_panic() {
        let alphabet = b"abc012+-*/=<>!&|(){};.,\"' \nvarletconstfunctionifelsewhilereturn";
        let mut state = 0x5eed_1234u32;
        let doc =
            html::parse("<body><script>function main() { return 1; }</script></body>").unwrap();
        let mut form = FormState::new();
        let mut js = Js::load(&doc, &mut form).unwrap();
        for _ in 0..500 {
            let mut s = String::new();
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = (state >> 16) as usize % 120;
            for _ in 0..len {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push(char::from(
                    alphabet[(state >> 16) as usize % alphabet.len()],
                ));
            }
            let _ = js.run_handler(&s, &mut form);
        }
    }

    #[test]
    fn script_text_helper_joins_nodes() {
        let nodes = vec![Node::Text(String::from("a")), Node::Text(String::from("b"))];
        assert_eq!(script_text(&nodes), "ab");
    }
}
