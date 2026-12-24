// SPDX-License-Identifier: Apache-2.0
//! A typed line split into words and operators, keeping for each letter whether it was
//! written bare. Only a bare `*`, `?`, `~`, `>` or `;` means something of its own; the
//! same between quotes, after a backslash or out of a variable is just a letter.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// One word: its letters, each with whether it was written bare.
#[derive(Debug, Default, Clone)]
pub(super) struct Word {
    pub letters: Vec<(char, bool)>,
    /// Some of it stood between quotes, so it is a word also when it is empty.
    quoted: bool,
    /// A variable that was not set stands in it.
    pub missing: bool,
}

impl Word {
    pub fn text(&self) -> String {
        self.letters.iter().map(|l| l.0).collect()
    }

    /// `NAME=` written bare at its start: the name and where the value begins.
    pub fn assigns(&self) -> Option<(String, usize)> {
        let at = self.letters.iter().position(|&l| l == ('=', true))?;
        let name: String = self.letters[..at].iter().map(|l| l.0).collect();
        let bare = self.letters[..at].iter().all(|l| l.1);
        (bare && crate::valid_var_name(&name)).then_some((name, at + 1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Then,
    And,
    Or,
    Pipe,
    From,
    To,
    Append,
}

#[derive(Debug)]
pub(super) enum Token {
    Word(Word),
    Op(Op),
}

const OPEN_QUOTE: &str = "syntaksfeil: et anførselstegn lukkes ikke";

fn not_yet(what: &str) -> String {
    format!("{what} støttes ikke ennå")
}

struct Lexer<'a> {
    vars: &'a [(String, String)],
    last: i32,
    out: Vec<Token>,
    word: Word,
}

impl Lexer<'_> {
    fn push(&mut self, c: char, bare: bool) {
        self.word.letters.push((c, bare));
    }

    fn end(&mut self) {
        let word = core::mem::take(&mut self.word);
        // A word that is all unset variable is gone, but is remembered as having been.
        if !word.letters.is_empty() || word.quoted || word.missing {
            self.out.push(Token::Word(word));
        }
    }

    fn op(&mut self, op: Op) {
        self.end();
        self.out.push(Token::Op(op));
    }

    /// Whether the word being read is the value of `NAME=value` at a command's start,
    /// which a variable does not split.
    fn assigning(&self) -> bool {
        let first = match self.out.last() {
            None => true,
            Some(Token::Op(op)) => matches!(op, Op::Then | Op::And | Op::Or | Op::Pipe),
            Some(Token::Word(_)) => false,
        };
        first && self.word.assigns().is_some()
    }
}

/// The tokens of `line`, or what is wrong with it.
pub(super) fn lex(line: &str, vars: &[(String, String)], last: i32) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = line.chars().collect();
    let mut lexer = Lexer {
        vars,
        last,
        out: Vec::new(),
        word: Word::default(),
    };
    let mut quote = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if quote == Some('\'') {
            match c {
                '\'' => quote = None,
                _ => lexer.push(c, false),
            }
            i += 1;
            continue;
        }
        if c == '`' {
            return Err(not_yet("`"));
        }
        if c == '$' {
            if next == Some('(') {
                return Err(not_yet("$("));
            }
            // `${NAME}` and nothing more: the forms with `:-`, `%` and `#` would be
            // taken for a name, and leave nothing.
            if next == Some('{') {
                let name: String = chars[i + 2..].iter().take_while(|&&c| c != '}').collect();
                if !chars[i + 2..].contains(&'}') || !crate::valid_var_name(&name) {
                    return Err(not_yet("${…} med annet enn et navn"));
                }
            }
            let (value, end) = crate::expand_at(&chars, i, lexer.vars, lexer.last);
            let name: String = chars[i + 1..end]
                .iter()
                .filter(|&&c| c != '{' && c != '}')
                .collect();
            if crate::valid_var_name(&name) && !lexer.vars.iter().any(|v| v.0 == name) {
                lexer.word.missing = true;
            }
            // Bare, a value is split into words; it is never a pattern or an operator.
            let split = quote.is_none() && !lexer.assigning();
            for letter in value.chars() {
                if split && letter.is_whitespace() {
                    lexer.end();
                } else {
                    lexer.push(letter, false);
                }
            }
            i = end;
            continue;
        }
        if quote == Some('"') {
            match (c, next) {
                ('"', _) => quote = None,
                ('\\', Some(n @ ('"' | '\\' | '$' | '`'))) => {
                    lexer.push(n, false);
                    i += 1;
                }
                _ => lexer.push(c, false),
            }
            i += 1;
            continue;
        }
        match c {
            '\\' => {
                if let Some(n) = next {
                    lexer.push(n, false);
                    i += 1;
                }
            }
            '\'' | '"' => {
                quote = Some(c);
                lexer.word.quoted = true;
            }
            ' ' | '\t' | '\r' => lexer.end(),
            '#' if lexer.word.letters.is_empty() && !lexer.word.quoted => break,
            ';' => lexer.op(Op::Then),
            '&' if next == Some('&') => {
                lexer.op(Op::And);
                i += 1;
            }
            '&' => return Err(not_yet("&")),
            '|' if next == Some('|') => {
                lexer.op(Op::Or);
                i += 1;
            }
            '|' => lexer.op(Op::Pipe),
            '<' => lexer.op(Op::From),
            '>' => {
                let letters = &lexer.word.letters;
                if !letters.is_empty() && letters.iter().all(|l| l.1 && l.0.is_ascii_digit()) {
                    return Err(not_yet(&format!("{}>", lexer.word.text())));
                }
                match next {
                    Some('>') => {
                        lexer.op(Op::Append);
                        i += 1;
                    }
                    Some('&') => return Err(not_yet(">&")),
                    _ => lexer.op(Op::To),
                }
            }
            '(' | ')' => return Err(not_yet(&c.to_string())),
            '{' => {
                let inside = chars[i + 1..].iter().take_while(|&&c| c != '}' && c != ' ');
                let inside: String = inside.collect();
                if (inside.contains(',') || inside.contains("..")) && chars[i..].contains(&'}') {
                    return Err(not_yet("{a,b}"));
                }
                lexer.push(c, true);
            }
            _ => lexer.push(c, true),
        }
        i += 1;
    }
    if quote.is_some() {
        return Err(OPEN_QUOTE.to_string());
    }
    lexer.end();
    Ok(lexer.out)
}
