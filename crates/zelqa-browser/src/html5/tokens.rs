// SPDX-License-Identifier: Apache-2.0
//! Tags, words and comments, one after the other (HTML § 13.2.5).

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use super::names::NAMES;

pub type Attrs = Vec<(String, String)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Words(String),
    Start {
        name: String,
        attrs: Attrs,
        closed: bool,
    },
    End(String),
    Comment(String),
    Doctype {
        name: String,
        public: Option<String>,
        system: Option<String>,
        /// It is not written as one must be.
        broken: bool,
    },
    Over,
}

/// How what comes next is to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Data,
    /// Words that may name letters, until the end tag of what they stand in.
    Named,
    /// Words as they are, until the end tag of what they stand in.
    Raw,
    Script,
    /// All that is left is words.
    Plain,
}

#[derive(Debug)]
pub struct Tokens<'t> {
    text: &'t str,
    at: usize,
    pub kind: Kind,
    /// The element whose end tag ends words that are read in another way.
    pub ends: &'static str,
    /// What stands in drawings and formulas may hold `<![CDATA[`.
    pub foreign: bool,
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// What no name may hold is shown as a letter that is not known.
fn whole(text: &str) -> Cow<'_, str> {
    match text.contains('\0') {
        true => Cow::Owned(text.replace('\0', "\u{fffd}")),
        false => Cow::Borrowed(text),
    }
}

impl<'t> Tokens<'t> {
    pub fn new(text: &'t str) -> Self {
        Tokens {
            text,
            at: 0,
            kind: Kind::Data,
            ends: "",
            foreign: false,
        }
    }

    fn rest(&self) -> &'t str {
        &self.text[self.at..]
    }

    fn peek(&self, on: usize) -> Option<u8> {
        self.text.as_bytes().get(self.at + on).copied()
    }

    pub fn next(&mut self) -> Token {
        match self.kind {
            Kind::Data => self.data(),
            Kind::Plain => {
                let rest = self.rest();
                self.at = self.text.len();
                match rest {
                    "" => Token::Over,
                    _ => Token::Words(whole(rest).into_owned()),
                }
            }
            kind => self.within(kind),
        }
    }

    /// The words of a title, a style sheet or a script, and then its end.
    fn within(&mut self, kind: Kind) -> Token {
        let rest = self.rest();
        let end = match kind {
            Kind::Script => end_of_script(rest),
            _ => end_of(rest, self.ends, 0),
        };
        let end = end.unwrap_or(rest.len());
        if end == 0 {
            if rest.is_empty() {
                return Token::Over;
            }
            self.kind = Kind::Data;
            return self.data();
        }
        self.at += end;
        let words = whole(&rest[..end]);
        Token::Words(match kind {
            Kind::Named => read_references(&words, false),
            _ => words.into_owned(),
        })
    }

    fn data(&mut self) -> Token {
        let mut words = String::new();
        loop {
            let rest = self.rest();
            let end = rest.find('<').unwrap_or(rest.len());
            if end > 0 {
                words.push_str(&read_references(&rest[..end], false));
                self.at += end;
            }
            if self.at >= self.text.len() {
                return match words.is_empty() {
                    true => Token::Over,
                    false => Token::Words(words),
                };
            }
            // A `<` that begins nothing is a letter like any other.
            let begins = match self.peek(1) {
                Some(b'!' | b'?') => true,
                Some(b'/') => self.peek(2).is_some(),
                Some(b) => b.is_ascii_alphabetic(),
                None => false,
            };
            if self.foreign && self.rest().starts_with("<![CDATA[") {
                let inner = &self.rest()[9..];
                let end = inner.find("]]>");
                words.push_str(&inner[..end.unwrap_or(inner.len())]);
                self.at += 9 + end.map_or(inner.len(), |e| e + 3);
                continue;
            }
            if !begins {
                words.push('<');
                self.at += 1;
                continue;
            }
            // `</>` is nothing at all.
            if self.rest().starts_with("</>") {
                self.at += 3;
                continue;
            }
            if !words.is_empty() {
                return Token::Words(words);
            }
            return self.tag();
        }
    }

    fn tag(&mut self) -> Token {
        match (self.peek(1), self.peek(2)) {
            (Some(b'!'), _) => self.declared(),
            (Some(b'?'), _) => self.strange(1),
            (Some(b'/'), Some(b)) if b.is_ascii_alphabetic() => {
                self.at += 2;
                let name = self.name();
                match self.attrs() {
                    Some(_) => Token::End(name),
                    None => Token::Over,
                }
            }
            (Some(b'/'), _) => self.strange(2),
            _ => {
                self.at += 1;
                let name = self.name();
                match self.attrs() {
                    Some((attrs, closed)) => Token::Start {
                        name,
                        attrs,
                        closed,
                    },
                    None => Token::Over,
                }
            }
        }
    }

    /// Something that is no tag, up to the next `>`: it is kept as a comment.
    fn strange(&mut self, skip: usize) -> Token {
        let rest = &self.rest()[skip..];
        let end = rest.find('>');
        self.at += skip + end.map_or(rest.len(), |e| e + 1);
        Token::Comment(whole(&rest[..end.unwrap_or(rest.len())]).into_owned())
    }

    fn declared(&mut self) -> Token {
        let rest = self.rest();
        if let Some(inner) = rest.strip_prefix("<!--") {
            return self.comment(inner);
        }
        let is = rest.get(2..9);
        if is.is_some_and(|w| w.eq_ignore_ascii_case("doctype")) {
            self.at += 9;
            return self.doctype();
        }
        self.strange(2)
    }

    fn comment(&mut self, inner: &str) -> Token {
        let start = self.at + 4;
        for (short, length) in [(">", 1), ("->", 2)] {
            if inner.starts_with(short) {
                self.at = start + length;
                return Token::Comment(String::new());
            }
        }
        let mut from = 0;
        while let Some(found) = inner[from..].find("--") {
            let at = from + found;
            let after = &inner[at + 2..];
            if after.starts_with('>') {
                self.at = start + at + 3;
                return Token::Comment(whole(&inner[..at]).into_owned());
            }
            if after.starts_with("!>") {
                self.at = start + at + 4;
                return Token::Comment(whole(&inner[..at]).into_owned());
            }
            from = at + 1;
        }
        self.at = self.text.len();
        // What would have begun the end is not a part of it.
        let ends = ["--!", "--", "-"];
        let said = ends.iter().find_map(|e| inner.strip_suffix(e));
        Token::Comment(whole(said.unwrap_or(inner)).into_owned())
    }

    fn doctype(&mut self) -> Token {
        let rest = self.rest();
        let end = rest.find('>');
        let said = &rest[..end.unwrap_or(rest.len())];
        let is_over = end.is_none();
        let mut left = said.trim_start_matches(|c: char| c.is_ascii() && is_space(c as u8));
        let split = left.bytes().position(is_space).unwrap_or(left.len());
        let name = whole(&left[..split]).to_ascii_lowercase();
        left = &left[split..];
        let trimmed =
            |t: &'t str| t.trim_start_matches(|c: char| c.is_ascii() && is_space(c as u8));
        left = trimmed(left);
        let mut broken = is_over || name.is_empty();
        let (mut public, mut system) = (None, None);
        let quoted = |text: &mut &'t str, broken: &mut bool| -> Option<String> {
            let text_now = trimmed(text);
            let quote = text_now
                .chars()
                .next()
                .filter(|c| matches!(c, '"' | '\''))?;
            let inner = &text_now[1..];
            let (own, after) = match inner.find(quote) {
                Some(end) => (&inner[..end], &inner[end + 1..]),
                None => {
                    // The `>` that ends it is within its quotes.
                    *broken = true;
                    (inner, "")
                }
            };
            *text = after;
            Some(whole(own).into_owned())
        };
        let word = left.get(..6).map(str::to_ascii_lowercase);
        match word.as_deref() {
            Some("public") => {
                left = &left[6..];
                public = quoted(&mut left, &mut broken);
                match public {
                    None => broken = true,
                    Some(_) => {
                        let more = trimmed(left);
                        if !more.is_empty() {
                            system = quoted(&mut left, &mut broken);
                            broken |= system.is_none();
                        }
                    }
                }
            }
            Some("system") => {
                left = &left[6..];
                system = quoted(&mut left, &mut broken);
                broken |= system.is_none();
            }
            _ => broken |= !left.is_empty(),
        }
        self.at += said.len() + usize::from(!is_over);
        Token::Doctype {
            name,
            public,
            system,
            broken,
        }
    }

    fn name(&mut self) -> String {
        let rest = self.rest();
        let ends = |b: u8| is_space(b) || matches!(b, b'/' | b'>');
        let end = rest.bytes().position(ends).unwrap_or(rest.len());
        self.at += end;
        let mut name = whole(&rest[..end]).into_owned();
        name.make_ascii_lowercase();
        name
    }

    /// The rest of a tag, and whether it ends in `/>`. `None` when the page ends in it.
    fn attrs(&mut self) -> Option<(Attrs, bool)> {
        let bytes = self.text.as_bytes();
        let mut attrs: Attrs = Vec::new();
        loop {
            while is_space(*bytes.get(self.at)?) {
                self.at += 1;
            }
            match bytes[self.at] {
                b'>' => {
                    self.at += 1;
                    return Some((attrs, false));
                }
                b'/' => {
                    self.at += 1;
                    if bytes.get(self.at) == Some(&b'>') {
                        self.at += 1;
                        return Some((attrs, true));
                    }
                    continue;
                }
                _ => {}
            }
            let start = self.at;
            // A name may begin with a `=`, but not hold one.
            self.at += 1;
            let ends = |b: u8| is_space(b) || matches!(b, b'/' | b'>' | b'=');
            while !ends(*bytes.get(self.at)?) {
                self.at += 1;
            }
            let mut name = whole(&self.text[start..self.at]).into_owned();
            name.make_ascii_lowercase();
            while is_space(*bytes.get(self.at)?) {
                self.at += 1;
            }
            let mut value = String::new();
            if bytes[self.at] == b'=' {
                self.at += 1;
                while is_space(*bytes.get(self.at)?) {
                    self.at += 1;
                }
                let quote = bytes[self.at];
                let start = self.at;
                if matches!(quote, b'"' | b'\'') {
                    let inner = &self.text[start + 1..];
                    let end = inner.find(quote as char)?;
                    self.at = start + 1 + end + 1;
                    value = read_references(&whole(&inner[..end]), true);
                } else {
                    let ends = |b: u8| is_space(b) || b == b'>';
                    while !ends(*bytes.get(self.at)?) {
                        self.at += 1;
                    }
                    value = read_references(&whole(&self.text[start..self.at]), true);
                }
            }
            // The first of a name counts.
            if attrs.len() < 1024 && !attrs.iter().any(|(own, _)| *own == name) {
                attrs.push((name, value));
            }
        }
    }
}

/// Where the end tag of `name` begins, from `from` on.
fn end_of(text: &str, name: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = from;
    while let Some(found) = text.get(at..)?.find("</") {
        at += found;
        let end = at + 2 + name.len();
        let own = bytes.get(at + 2..end);
        let after = bytes
            .get(end)
            .is_some_and(|&b| is_space(b) || matches!(b, b'/' | b'>'));
        if after && own.is_some_and(|o| o.eq_ignore_ascii_case(name.as_bytes())) {
            return Some(at);
        }
        at += 2;
    }
    None
}

/// Where a script ends. One that writes a comment may hold whole scripts in it.
fn end_of_script(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let word = |at: usize, begin: &str| {
        let end = at + begin.len();
        let own = bytes.get(at..end)?;
        let after = *bytes.get(end)?;
        let ends = is_space(after) || matches!(after, b'/' | b'>');
        Some(ends && own.eq_ignore_ascii_case(begin.as_bytes()))
    };
    let is = |at: usize, begin: &str| word(at, begin).unwrap_or(false);
    // Within a comment, and within a script in that.
    let (mut held, mut twice) = (false, false);
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'<' if !held && text[at..].starts_with("<!--") => {
                held = true;
                // `<!-->` is a whole one.
                at += 2;
                continue;
            }
            b'<' if held && !twice && is(at, "<script") => twice = true,
            b'<' if is(at, "</script") => {
                if !twice {
                    return Some(at);
                }
                twice = false;
            }
            b'-' if held && text[at..].starts_with("-->") => {
                (held, twice) = (false, false);
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// `text` with the letters its `&name;` and `&#number;` stand for.
pub fn read_references(text: &str, in_value: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let used = match after.strip_prefix('#') {
            Some(number) => numbered(number, &mut out).map(|n| n + 1),
            None => named(after, in_value, &mut out),
        };
        match used {
            Some(used) => rest = &after[used..],
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn numbered(text: &str, out: &mut String) -> Option<usize> {
    let hex = text.starts_with(['x', 'X']);
    let digits = &text[usize::from(hex)..];
    let is = |b: u8| match hex {
        true => b.is_ascii_hexdigit(),
        false => b.is_ascii_digit(),
    };
    let count = digits.bytes().position(|b| !is(b)).unwrap_or(digits.len());
    if count == 0 {
        return None;
    }
    let base = if hex { 16 } else { 10 };
    let code = digits[..count].bytes().fold(0u32, |sum, b| {
        let digit = (b as char).to_digit(base).unwrap_or(0);
        sum.saturating_mul(base).saturating_add(digit)
    });
    let letter = match code {
        0 => None,
        0x80..=0x9f => crate::html::windows_1252(code),
        _ => char::from_u32(code),
    };
    out.push(letter.unwrap_or('\u{fffd}'));
    let ended = digits.as_bytes().get(count) == Some(&b';');
    Some(usize::from(hex) + count + usize::from(ended))
}

fn named(text: &str, in_value: bool, out: &mut String) -> Option<usize> {
    let count = text
        .bytes()
        .position(|b| !b.is_ascii_alphanumeric())
        .unwrap_or(text.len());
    let ended = text.as_bytes().get(count) == Some(&b';');
    let find = |name: &str| {
        let at = NAMES.binary_search_by(|n| n.0.cmp(name)).ok()?;
        Some(NAMES[at].1)
    };
    // The longest name there is a letter for.
    let most = (count + usize::from(ended)).min(40);
    for length in (1..=most).rev() {
        let Some(letters) = find(&text[..length]) else {
            continue;
        };
        let ends = text.as_bytes()[length - 1] == b';';
        let after = text.as_bytes().get(length);
        let goes_on = after.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'=');
        if in_value && !ends && goes_on {
            return None;
        }
        out.push_str(letters);
        return Some(length);
    }
    None
}
