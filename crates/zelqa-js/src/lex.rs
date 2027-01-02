// SPDX-License-Identifier: Apache-2.0
//! Reads a script word by word.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::names::{Name, Names};
use super::text::Text;

/// What is wrong with a script, and where in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrong {
    pub what: String,
    pub at: u32,
}

pub type Read<T> = Result<T, Wrong>;

macro_rules! signs {
    ($($id:ident = $text:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Sign { $($id),* }
        impl Sign {
            pub fn text(self) -> &'static str {
                match self { $(Sign::$id => $text),* }
            }
        }
        /// Longest first among those that begin alike.
        const SIGNS: &[(&str, Sign)] = &[$(($text, Sign::$id)),*];
    };
}

signs! {
    ShrUSet = ">>>=", Dots = "...", ShlSet = "<<=", ShrSet = ">>=", ShrU = ">>>",
    Same = "===", NotSame = "!==", PowSet = "**=", AndSet = "&&=", OrSet = "||=",
    ElseSet = "??=", Arrow = "=>", Eq = "==", NotEq = "!=", LessEq = "<=", MoreEq = ">=",
    And = "&&", Or = "||", Else = "??", Maybe = "?.", Inc = "++", Dec = "--",
    AddSet = "+=", SubSet = "-=", MulSet = "*=", DivSet = "/=", ModSet = "%=",
    BitAndSet = "&=", BitOrSet = "|=", XorSet = "^=", Shl = "<<", Shr = ">>", Pow = "**",
    Open = "{", Close = "}", ParOpen = "(", ParClose = ")", SqOpen = "[", SqClose = "]",
    Dot = ".", Semi = ";", Comma = ",", Less = "<", More = ">", Add = "+", Sub = "-",
    Mul = "*", Div = "/", Mod = "%", BitAnd = "&", BitOr = "|", Xor = "^", Not = "!",
    BitNot = "~", Ask = "?", Colon = ":", Set = "=",
}

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    End,
    /// A name or a word of the language; whether it was written with escapes.
    Word(Name, bool),
    /// `#name`
    Private(Name),
    Sign(Sign),
    Num(f64),
    Big(Text),
    Str(Text),
    /// A piece of a template: as meant (`None` when it has a faulty escape), as
    /// written, and whether the template ends with it.
    Piece(Option<Text>, Text, bool),
}

/// Reads on from a place in the source.
#[derive(Debug, Clone)]
pub struct Lexer<'s> {
    src: &'s str,
    pub at: usize,
    /// Where the last token began, and whether a line ended before it.
    pub from: usize,
    pub after_line: bool,
}

fn starts_name(c: char) -> bool {
    c.is_ascii_alphabetic()
        || c == '$'
        || c == '_'
        || (!c.is_ascii() && c.is_alphabetic())
        || matches!(
            c,
            '\u{1885}' | '\u{1886}' | '\u{2118}' | '\u{212e}' | '\u{309b}' | '\u{309c}'
        )
}

fn goes_on_name(c: char) -> bool {
    // Marks that go with letters cannot be told from signs here: what is known to be a sign
    // is kept out, and the rest let in.
    starts_name(c)
        || c.is_ascii_digit()
        || matches!(
            c,
            '\u{200c}' | '\u{200d}' | '\u{203f}' | '\u{2040}' | '\u{2054}' | '\u{b7}'
        )
        || (c >= '\u{300}'
            && !c.is_control()
            && !is_space(c)
            && !matches!(c, '\u{2000}'..='\u{20cf}' | '\u{2100}'..='\u{2bff}' | '\u{3000}'..='\u{3004}'))
}

pub fn is_space(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\u{b}' | '\u{c}' | '\u{a0}' | '\u{feff}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

pub fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

impl<'s> Lexer<'s> {
    pub fn new(src: &'s str) -> Self {
        let at = match src.strip_prefix("#!") {
            Some(rest) => 2 + rest.find(is_line_end).unwrap_or(rest.len()),
            None => 0,
        };
        Lexer {
            src,
            at,
            from: 0,
            after_line: false,
        }
    }

    pub fn wrong<T>(&self, what: &str) -> Read<T> {
        Err(Wrong {
            what: what.to_string(),
            at: self.at as u32,
        })
    }

    fn peek(&self) -> Option<char> {
        let b = *self.src.as_bytes().get(self.at)?;
        if b < 128 {
            return Some(char::from(b));
        }
        self.src[self.at..].chars().next()
    }

    fn byte(&self, ahead: usize) -> u8 {
        self.src
            .as_bytes()
            .get(self.at + ahead)
            .copied()
            .unwrap_or(0)
    }

    fn take(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn skip(&mut self) -> Read<()> {
        self.after_line = false;
        while let Some(c) = self.peek() {
            if is_line_end(c) {
                self.after_line = true;
                self.at += c.len_utf8();
            } else if is_space(c) {
                self.at += c.len_utf8();
            } else if c == '/' && self.byte(1) == b'/' {
                self.skip_line();
            } else if c == '/' && self.byte(1) == b'*' {
                let rest = &self.src[self.at + 2..];
                let Some(end) = rest.find("*/") else {
                    return self.wrong("Invalid or unexpected token");
                };
                self.after_line |= rest[..end].contains(is_line_end);
                self.at += end + 4;
            } else if (c == '<' && self.src[self.at..].starts_with("<!--"))
                || (c == '-'
                    && (self.after_line || self.from == 0)
                    && self.src[self.at..].starts_with("-->"))
            {
                self.skip_line();
            } else {
                break;
            }
        }
        Ok(())
    }

    fn skip_line(&mut self) {
        let rest = &self.src[self.at..];
        self.at += rest.find(is_line_end).unwrap_or(rest.len());
    }

    /// The next token.
    pub fn next(&mut self, names: &mut Names) -> Read<Tok> {
        self.skip()?;
        self.from = self.at;
        let Some(c) = self.peek() else {
            return Ok(Tok::End);
        };
        if starts_name(c) || c == '\\' {
            let (name, escaped) = self.name(names)?;
            return Ok(Tok::Word(name, escaped));
        }
        if c.is_ascii_digit() || (c == '.' && self.byte(1).is_ascii_digit()) {
            return self.number();
        }
        match c {
            '"' | '\'' => return self.string(c),
            '`' => {
                self.at += 1;
                return self.piece();
            }
            '#' => {
                self.at += 1;
                let (name, _) = self.name(names)?;
                // The sign is part of its name, so that no other is the same.
                let whole = format!("#{}", names.text(name).read());
                return Ok(Tok::Private(names.of(&whole)));
            }
            _ => {}
        }
        // `a?.5:b` is no `?.`.
        if c == '?' && self.byte(1) == b'.' && self.byte(2).is_ascii_digit() {
            self.at += 1;
            return Ok(Tok::Sign(Sign::Ask));
        }
        let rest = &self.src.as_bytes()[self.at..];
        for (text, sign) in SIGNS {
            if rest.starts_with(text.as_bytes()) {
                self.at += text.len();
                return Ok(Tok::Sign(*sign));
            }
        }
        self.wrong("Invalid or unexpected token")
    }

    fn name(&mut self, names: &mut Names) -> Read<(Name, bool)> {
        let from = self.at;
        while self.peek().is_some_and(goes_on_name) {
            self.take();
        }
        if self.peek() != Some('\\') {
            if from == self.at {
                return self.wrong("Invalid or unexpected token");
            }
            return Ok((names.of(&self.src[from..self.at]), false));
        }
        let mut text = self.src[from..self.at].to_string();
        while let Some(c) = self.peek() {
            if c == '\\' {
                self.at += 1;
                if self.take() != Some('u') {
                    return self.wrong("Invalid Unicode escape sequence");
                }
                match self.unicode().and_then(char::from_u32) {
                    Some(c) if goes_on_name(c) => text.push(c),
                    _ => return self.wrong("Invalid Unicode escape sequence"),
                }
            } else if goes_on_name(c) {
                text.push(c);
                self.at += c.len_utf8();
            } else {
                break;
            }
        }
        Ok((names.of(&text), true))
    }

    /// What follows `\u`.
    fn unicode(&mut self) -> Option<u32> {
        if self.peek() == Some('{') {
            self.at += 1;
            let mut n = 0u32;
            let mut any = false;
            loop {
                match self.take()? {
                    '}' if any => return Some(n),
                    c => {
                        n = n * 16 + c.to_digit(16)?;
                        any = true;
                        if n > 0x10_ffff {
                            return None;
                        }
                    }
                }
            }
        }
        self.hex(4)
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let mut n = 0;
        for _ in 0..digits {
            let d = self.peek()?.to_digit(16)?;
            self.at += 1;
            n = n * 16 + d;
        }
        Some(n)
    }

    fn number(&mut self) -> Read<Tok> {
        let bytes = self.src.as_bytes();
        let from = self.at;
        let base = match (self.byte(0), self.byte(1) | 32) {
            (b'0', b'x') => 16,
            (b'0', b'o') => 8,
            (b'0', b'b') => 2,
            _ => 10,
        };
        let mut digits = String::new();
        let done = |s: &mut Self, tok| {
            if s.peek().is_some_and(goes_on_name) {
                return s.wrong("Invalid or unexpected token");
            }
            Ok(tok)
        };
        if base != 10 {
            self.at += 2;
            while let Some(c) = self.peek() {
                if c == '_' {
                    self.at += 1;
                } else if c.is_digit(base) {
                    digits.push(c);
                    self.at += 1;
                } else {
                    break;
                }
            }
            if digits.is_empty() {
                return self.wrong("Invalid or unexpected token");
            }
            if self.peek() == Some('n') {
                self.at += 1;
                let text = Text::from(format!("{}{digits}", &self.src[from..from + 2]));
                return done(self, Tok::Big(text));
            }
            let value = super::number::from_digits(&digits, base);
            return done(self, Tok::Num(value));
        }
        // As old scripts wrote numbers to the base 8.
        if self.byte(0) == b'0' && self.byte(1).is_ascii_digit() {
            let mut end = from;
            while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            let text = &self.src[from..end];
            if text.bytes().all(|b| b < b'8') {
                self.at = end;
                let value = super::number::from_digits(text, 8);
                return done(self, Tok::Num(value));
            }
        }
        let run = |s: &mut Self, digits: &mut String| {
            while let Some(c) = s.peek() {
                if c == '_' && s.byte(1).is_ascii_digit() {
                    s.at += 1;
                } else if c.is_ascii_digit() {
                    digits.push(c);
                    s.at += 1;
                } else {
                    break;
                }
            }
        };
        run(self, &mut digits);
        if self.peek() == Some('n') {
            self.at += 1;
            return done(self, Tok::Big(Text::from(digits)));
        }
        if self.peek() == Some('.') {
            self.at += 1;
            digits.push('.');
            run(self, &mut digits);
        }
        if self.byte(0) | 32 == b'e' {
            let signed = usize::from(matches!(self.byte(1), b'+' | b'-'));
            if !self.byte(1 + signed).is_ascii_digit() {
                return self.wrong("Invalid or unexpected token");
            }
            digits.push('e');
            digits.push_str(&self.src[self.at + 1..self.at + 1 + signed]);
            self.at += 1 + signed;
            run(self, &mut digits);
        }
        match digits.parse() {
            Ok(value) => done(self, Tok::Num(value)),
            Err(_) => self.wrong("Invalid or unexpected token"),
        }
    }

    fn string(&mut self, quote: char) -> Read<Tok> {
        self.at += 1;
        // Most have nothing in them that must be read more closely.
        let rest = &self.src.as_bytes()[self.at..];
        let plain = rest
            .iter()
            .position(|&b| b == quote as u8 || b == b'\\' || b == b'\n' || b == b'\r' || b >= 128);
        if let Some(end) = plain
            && rest[end] == quote as u8
        {
            let text = Text::from(&self.src[self.at..self.at + end]);
            self.at += end + 1;
            return Ok(Tok::Str(text));
        }
        let mut units: Vec<u16> = Vec::new();
        loop {
            match self.take() {
                Some(c) if c == quote => return Ok(Tok::Str(Text::from_units(units))),
                Some('\\') => {
                    if !self.escape(&mut units, true) {
                        return self.wrong("Invalid escape sequence");
                    }
                }
                None | Some('\n' | '\r') => {
                    return self.wrong("Invalid or unexpected token");
                }
                Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
            }
        }
    }

    /// What follows a `\`; whether it can be read.
    fn escape(&mut self, units: &mut Vec<u16>, old_octal: bool) -> bool {
        let Some(c) = self.take() else {
            return false;
        };
        let unit = match c {
            'n' => 10,
            't' => 9,
            'r' => 13,
            'b' => 8,
            'v' => 11,
            'f' => 12,
            '\r' => {
                if self.peek() == Some('\n') {
                    self.at += 1;
                }
                return true;
            }
            c if is_line_end(c) => return true,
            'x' => match self.hex(2) {
                Some(n) => n as u16,
                None => return false,
            },
            'u' => {
                let Some(n) = self.unicode() else {
                    return false;
                };
                match char::from_u32(n) {
                    Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
                    None => units.push(n as u16),
                }
                return true;
            }
            '0' if !self.byte(0).is_ascii_digit() => 0,
            '0'..='7' => {
                if !old_octal {
                    return false;
                }
                let mut n = c as u16 - 48;
                for _ in 0..2 {
                    let next = self.byte(0);
                    if !(b'0'..b'8').contains(&next) || n * 8 + u16::from(next - 48) > 255 {
                        break;
                    }
                    n = n * 8 + u16::from(next - 48);
                    self.at += 1;
                }
                n
            }
            '8' | '9' if !old_octal => return false,
            c => {
                units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                return true;
            }
        };
        units.push(unit);
        true
    }

    /// A piece of a template, from after its `` ` `` or `}`.
    pub fn piece(&mut self) -> Read<Tok> {
        let mut meant: Option<Vec<u16>> = Some(Vec::new());
        let mut written: Vec<u16> = Vec::new();
        loop {
            let from = self.at;
            let last = match self.take() {
                None => return self.wrong("Unterminated template literal"),
                Some('`') => true,
                Some('$') if self.peek() == Some('{') => {
                    self.at += 1;
                    false
                }
                Some('\\') => {
                    let mut units = Vec::new();
                    let fine = self.escape(&mut units, false);
                    if fine {
                        if let Some(meant) = &mut meant {
                            meant.extend(units);
                        }
                    } else {
                        // What stands after it is read as it is written.
                        meant = None;
                        self.at = from + 2;
                    }
                    let raw = self.src[from..self.at].replace("\r\n", "\n");
                    written.extend(raw.replace('\r', "\n").encode_utf16());
                    continue;
                }
                Some(c) => {
                    let c = match c {
                        '\r' => {
                            if self.peek() == Some('\n') {
                                self.at += 1;
                            }
                            '\n'
                        }
                        c => c,
                    };
                    let mut two = [0; 2];
                    let units = c.encode_utf16(&mut two);
                    written.extend_from_slice(units);
                    if let Some(meant) = &mut meant {
                        meant.extend_from_slice(units);
                    }
                    continue;
                }
            };
            return Ok(Tok::Piece(
                meant.map(Text::from_units),
                Text::from_units(written),
                last,
            ));
        }
    }

    /// A regular expression, from after its first `/`: what is in it, and its flags.
    pub fn regex(&mut self) -> Read<(Text, Text)> {
        let from = self.at;
        let mut in_set = false;
        loop {
            match self.take() {
                None => return self.wrong("Invalid regular expression: missing /"),
                Some(c) if is_line_end(c) => {
                    return self.wrong("Invalid regular expression: missing /");
                }
                Some('\\') => {
                    if self.take().is_none_or(is_line_end) {
                        return self.wrong("Invalid regular expression: missing /");
                    }
                }
                Some('[') => in_set = true,
                Some(']') => in_set = false,
                Some('/') if !in_set => break,
                Some(_) => {}
            }
        }
        let body = Text::from(&self.src[from..self.at - 1]);
        let from = self.at;
        while self.peek().is_some_and(goes_on_name) {
            self.take();
        }
        Ok((body, Text::from(&self.src[from..self.at])))
    }
}
