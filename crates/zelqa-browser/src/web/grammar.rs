// SPDX-License-Identifier: Apache-2.0
//! Whether a declaration is one CSS has: a page may say the same thing twice, first in a
//! way everyone understands, and it is the last one that is *valid* that counts. The same
//! answer goes to `@supports` and to scripts that ask.
//!
//! What each property may say is written in [`properties`](super::properties) as the
//! specifications write it, and read from there each time.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::properties::{KINDS, PREFIXED, PROPERTIES};
use super::sheet::{read_selectors, split_top};
use super::value::is_named;

#[derive(Debug, Clone, PartialEq)]
enum Tok<'a> {
    Word(&'a str),
    Number(f32, &'a str, bool),
    Text,
    /// After a `#`.
    Hash(&'a str),
    /// `url(…)` with nothing to read inside.
    Url,
    /// A name and the place of the parenthesis that ends it.
    Call(&'a str, usize),
    Close,
    /// Names in square brackets, as a grid has them.
    Square,
    /// Another sign, and whether there is room on both sides of it.
    Sign(char, bool),
}

/// The most that is read of one value, and how deep in each other its parts may be.
const MOST: usize = 4000;
const DEEP: usize = 48;

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_') || c as u32 >= 0x80
}

fn tokens(text: &str) -> Option<Vec<Tok<'_>>> {
    let bytes = text.as_bytes();
    let mut out: Vec<Tok<'_>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if out.len() > MOST {
            return None;
        }
        let rest = &text[at..];
        let c = rest.chars().next()?;
        match c {
            _ if c.is_whitespace() => at += c.len_utf8(),
            '/' if rest.starts_with("/*") => at += rest.find("*/").map_or(rest.len(), |n| n + 2),
            '"' | '\'' => {
                let mut end = 1;
                let inner = rest.as_bytes();
                while end < inner.len() && inner[end] != c as u8 {
                    if inner[end] == b'\n' {
                        return None;
                    }
                    end += if inner[end] == b'\\' { 2 } else { 1 };
                }
                out.push(Tok::Text);
                at += (end + 1).min(rest.len());
                while !text.is_char_boundary(at) {
                    at += 1;
                }
            }
            '#' => {
                let end = rest[1..]
                    .find(|c| !is_name(c))
                    .map_or(rest.len(), |n| n + 1);
                out.push(Tok::Hash(&rest[1..end]));
                at += end;
            }
            '[' => {
                let end = rest.find(']')?;
                let fine = |w: &str| w.chars().all(|c| is_name(c) || c == '\\');
                if !rest[1..end].split_whitespace().all(fine) {
                    return None;
                }
                out.push(Tok::Square);
                at += end + 1;
            }
            ')' => {
                let from = open.pop()?;
                let here = out.len();
                if let Tok::Call(_, end) = &mut out[from] {
                    *end = here;
                }
                out.push(Tok::Close);
                at += 1;
            }
            '(' => {
                open.push(out.len());
                out.push(Tok::Call("", 0));
                at += 1;
            }
            _ if starts_number(rest) => {
                let (number, left) = read_number(rest);
                let end = left.find(|c| !is_name(c)).unwrap_or(left.len());
                let whole = !rest[..rest.len() - left.len()].contains(['.', 'e', 'E']);
                let (unit, more) = match left.starts_with('%') {
                    true => ("%", 1),
                    false => (&left[..end], end),
                };
                out.push(Tok::Number(number, unit, whole));
                at += rest.len() - left.len() + more;
            }
            _ if c == '\\' || (is_name(c) && !is_minus(rest)) => {
                let mut end = 0;
                let mut escaped = false;
                for (n, c) in rest.char_indices() {
                    if !escaped && !is_name(c) && c != '\\' {
                        break;
                    }
                    escaped = c == '\\' && !escaped;
                    end = n + c.len_utf8();
                }
                let name = &rest[..end];
                at += end;
                if !text[at..].starts_with('(') {
                    out.push(Tok::Word(name));
                    continue;
                }
                at += 1;
                let inside = text[at..].trim_start();
                if name.eq_ignore_ascii_case("url") && !inside.starts_with(['"', '\'']) {
                    at += text[at..].find(')').map_or(text.len() - at, |n| n + 1);
                    out.push(Tok::Url);
                    continue;
                }
                open.push(out.len());
                out.push(Tok::Call(name, 0));
            }
            _ => {
                let end = at + c.len_utf8();
                let room = |c: Option<char>| c.is_some_and(char::is_whitespace);
                let spaced =
                    room(text[..at].chars().next_back()) && room(text[end..].chars().next());
                out.push(Tok::Sign(c, spaced));
                at = end;
            }
        }
    }
    // What is not closed is closed by the end.
    while let Some(from) = open.pop() {
        let here = out.len();
        if let Tok::Call(_, end) = &mut out[from] {
            *end = here;
        }
        out.push(Tok::Close);
    }
    Some(out)
}

fn starts_number(text: &str) -> bool {
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    let text = text.strip_prefix('.').unwrap_or(text);
    text.starts_with(|c: char| c.is_ascii_digit())
}

fn read_number(text: &str) -> (f32, &str) {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let mut end = usize::from(text.starts_with(['+', '-']));
    end += digits(&text[end..]);
    if text[end..].starts_with('.') && digits(&text[end + 1..]) > 0 {
        end += 1 + digits(&text[end + 1..]);
    }
    if text[end..].starts_with(['e', 'E']) {
        let sign = usize::from(text[end + 1..].starts_with(['+', '-']));
        let more = digits(&text[end + 1 + sign..]);
        if more > 0 {
            end += 1 + sign + more;
        }
    }
    (text[..end].parse().unwrap_or(0.0), &text[end..])
}

/// What a number is a number of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Plain,
    Length,
    Share,
    /// A length and a share of something together.
    Both,
    Angle,
    Time,
    Resolution,
    Flex,
}

fn sort_of(unit: &str) -> Option<Sort> {
    let mut low = [0u8; 8];
    let low = low.get_mut(..unit.len())?;
    low.copy_from_slice(unit.as_bytes());
    low.make_ascii_lowercase();
    Some(match &*low {
        b"" => Sort::Plain,
        b"%" => Sort::Share,
        b"px" | b"em" | b"rem" | b"ex" | b"ch" | b"cap" | b"ic" | b"lh" | b"rlh" | b"rex"
        | b"rch" | b"rcap" | b"ric" | b"vw" | b"vh" | b"vi" | b"vb" | b"vmin" | b"vmax"
        | b"svw" | b"svh" | b"svi" | b"svb" | b"svmin" | b"svmax" | b"lvw" | b"lvh" | b"lvi"
        | b"lvb" | b"lvmin" | b"lvmax" | b"dvw" | b"dvh" | b"dvi" | b"dvb" | b"dvmin"
        | b"dvmax" | b"cqw" | b"cqh" | b"cqi" | b"cqb" | b"cqmin" | b"cqmax" | b"cm" | b"mm"
        | b"q" | b"in" | b"pt" | b"pc" => Sort::Length,
        b"deg" | b"grad" | b"rad" | b"turn" => Sort::Angle,
        b"s" | b"ms" => Sort::Time,
        b"dpi" | b"dpcm" | b"dppx" | b"x" => Sort::Resolution,
        b"fr" => Sort::Flex,
        _ => return None,
    })
}

fn together(a: Sort, b: Sort) -> Option<Sort> {
    use Sort::{Both, Length, Share};
    match (a, b) {
        _ if a == b => Some(a),
        (Both | Length | Share, Both | Length | Share) => Some(Both),
        _ => None,
    }
}

const WIDE: [&str; 6] = [
    "inherit",
    "initial",
    "unset",
    "revert",
    "revert-layer",
    "revert-rule",
];

fn is_wide(word: &str) -> bool {
    WIDE.iter().any(|w| word.eq_ignore_ascii_case(w))
}

/// A value that is being read. Places in it are given as numbers of its tokens.
struct Reading<'a> {
    all: Vec<Tok<'a>>,
}

type Places = Vec<usize>;

impl Reading<'_> {
    /// Where the value may have been read to when `rule` has been read from `at`.
    fn read(&self, rule: &str, at: usize, end: usize, deep: usize) -> Places {
        let rule = rule.trim();
        if deep > DEEP {
            return Places::new();
        }
        let any = divided(rule, "|");
        if any.len() > 1 {
            let mut out = Places::new();
            for one in any {
                add(&mut out, self.read(one, at, end, deep + 1));
            }
            return out;
        }
        let some = divided(rule, "||");
        if some.len() > 1 {
            return self.in_any_order(&some, false, at, end, deep);
        }
        let all = divided(rule, "&&");
        if all.len() > 1 {
            return self.in_any_order(&all, true, at, end, deep);
        }
        let mut places = Places::from([at]);
        let mut left = rule;
        while let Some((term, times, rest)) = next_term(left) {
            left = rest;
            let mut next = Places::new();
            for &place in &places {
                add(&mut next, self.times(term, times, place, end, deep + 1));
            }
            places = next;
            if places.is_empty() {
                break;
            }
        }
        places
    }

    fn in_any_order(
        &self,
        parts: &[&str],
        every: bool,
        at: usize,
        end: usize,
        deep: usize,
    ) -> Places {
        let mut out = Places::new();
        let whole = (1u32 << parts.len().min(31)) - 1;
        let mut open = Vec::from([(0u32, at)]);
        let mut seen = open.clone();
        while let Some((used, place)) = open.pop() {
            if (every && used == whole) || (!every && used != 0) {
                add(&mut out, Places::from([place]));
            }
            for (n, part) in parts.iter().enumerate() {
                if used & (1 << n) != 0 {
                    continue;
                }
                for next in self.read(part, place, end, deep + 1) {
                    // One that reads nothing only counts where all are asked for.
                    if next == place && !every {
                        // A part that may be left out altogether.
                        add(&mut out, Places::from([place]));
                        continue;
                    }
                    let state = (used | 1 << n, next);
                    if !seen.contains(&state) {
                        seen.push(state);
                        open.push(state);
                    }
                }
            }
        }
        out
    }

    /// A term as many times as it may stand there.
    fn times(&self, term: &str, times: Times, at: usize, end: usize, deep: usize) -> Places {
        let mut out = Places::new();
        if times.least == 0 {
            out.push(at);
        }
        let mut places = Places::from([at]);
        for n in 1..=times.most.min(self.all.len() + 1) {
            let mut next = Places::new();
            for &place in &places {
                let from = match times.commas && n > 1 {
                    true if place < end && self.all[place] == Tok::Sign(',', self.room(place)) => {
                        place + 1
                    }
                    true => continue,
                    false => place,
                };
                let read = self.term(term, from, end, deep);
                add(&mut next, read.into_iter().filter(|&p| p > place).collect());
            }
            if next.is_empty() {
                break;
            }
            if n >= times.least {
                add(&mut out, next.clone());
            }
            places = next;
        }
        out
    }

    fn room(&self, at: usize) -> bool {
        matches!(self.all[at], Tok::Sign(_, true))
    }

    fn term(&self, term: &str, at: usize, end: usize, deep: usize) -> Places {
        if let Some(inner) = term.strip_prefix('[') {
            return self.read(&inner[..inner.len() - 1], at, end, deep);
        }
        if let Some(kind) = term.strip_prefix('<') {
            return self.kind(&kind[..kind.len() - 1], at, end, deep);
        }
        let Some(tok) = self.all.get(at).filter(|_| at < end) else {
            return Places::new();
        };
        let fits = match tok {
            Tok::Sign(c, _) => term.len() == 1 && term.starts_with(*c),
            Tok::Word(word) => word.eq_ignore_ascii_case(term),
            Tok::Call(name, close) => {
                let Some((want, rule)) = term.split_once('(') else {
                    return Places::new();
                };
                if !name.eq_ignore_ascii_case(want) {
                    return Places::new();
                }
                let rule = &rule[..rule.len() - 1];
                let read = self.read(rule, at + 1, *close, deep + 1);
                return match read.contains(close) || (rule.trim().is_empty() && *close == at + 1) {
                    true => Places::from([close + 1]),
                    false => Places::new(),
                };
            }
            _ => false,
        };
        if fits {
            Places::from([at + 1])
        } else {
            Places::new()
        }
    }

    /// One of the kinds with a name.
    fn kind(&self, kind: &str, at: usize, end: usize, deep: usize) -> Places {
        let one = |fits: bool| {
            if fits {
                Places::from([at + 1])
            } else {
                Places::new()
            }
        };
        match kind {
            "any" => return Places::from([end]),
            "never" => return Places::new(),
            _ => {}
        }
        let Some(tok) = self.all.get(at).filter(|_| at < end) else {
            // Some kinds can be nothing at all.
            return match KINDS.iter().find(|k| k.0 == kind) {
                Some((_, rule)) => self.read(rule, at, end, deep + 1),
                None => Places::new(),
            };
        };
        match kind {
            "string" => return one(*tok == Tok::Text),
            "square" => return one(*tok == Tok::Square),
            "url" => {
                return match tok {
                    Tok::Url => one(true),
                    Tok::Call(name, close) if is_one_of(name, &["url", "src"]) => {
                        Places::from([close + 1])
                    }
                    _ => Places::new(),
                };
            }
            "ident" => {
                return one(matches!(tok, Tok::Word(w) if !is_wide(w)
                    && !w.eq_ignore_ascii_case("default")));
            }
            // Names of the lines of a grid, which two words can not be.
            "line-name" => {
                return one(matches!(tok, Tok::Word(w) if !is_wide(w)
                    && !is_one_of(w, &["span", "auto", "default"])));
            }
            "not-zero" => {
                let fits = match tok {
                    Tok::Number(n, "", true) => *n != 0.0,
                    Tok::Call(..) => return self.kind("integer", at, end, deep + 1),
                    _ => false,
                };
                return one(fits);
            }
            "dashed" => return one(matches!(tok, Tok::Word(w) if w.starts_with("--"))),
            "property-name" => {
                return one(matches!(tok, Tok::Word(w) if !is_wide(w)
                    && !is_one_of(w, &["none", "default"])));
            }
            "zero" => return one(matches!(tok, Tok::Number(n, "", _) if *n == 0.0)),
            "color" => {
                return match tok {
                    Tok::Word(word) => one(is_named(word)),
                    Tok::Hash(hex) => one(matches!(hex.len(), 3 | 4 | 6 | 8)
                        && hex.bytes().all(|b| b.is_ascii_hexdigit())),
                    Tok::Call(..) => self.kind("color-function", at, end, deep + 1),
                    _ => Places::new(),
                };
            }
            _ => {}
        }
        let (name, least) = match kind.strip_suffix(['0', '1']) {
            Some(name) if kind.ends_with('0') => (name, 0.0),
            Some(name) => (name, 1.0),
            None => (kind, f32::NEG_INFINITY),
        };
        use Sort::{Angle, Both, Flex, Length, Plain, Resolution, Share, Time};
        let sorts: &[Sort] = match name {
            "number" | "integer" => &[Plain],
            "length" => &[Length],
            "percentage" => &[Share],
            "lp" => &[Length, Share, Both],
            "angle" => &[Angle],
            "angle-share" => &[Angle, Share],
            "time" => &[Time],
            "resolution" => &[Resolution],
            "flex" => &[Flex],
            _ => {
                let found = KINDS.iter().find(|k| k.0 == kind);
                return found.map_or(Places::new(), |k| self.read(k.1, at, end, deep + 1));
            }
        };
        match tok {
            Tok::Number(value, unit, whole) => {
                let Some(sort) = sort_of(unit) else {
                    return Places::new();
                };
                let zero = *value == 0.0
                    && unit.is_empty()
                    && (sorts.contains(&Length) || name == "angle-share");
                let fits = zero || sorts.contains(&sort);
                one(fits && *value >= least && (name != "integer" || *whole))
            }
            Tok::Call(_, close) => {
                let fits = self.sum_of(at, close + 1).is_some_and(|s| {
                    // A share beside a length is only for what takes both.
                    sorts.contains(&s)
                });
                if fits {
                    Places::from([close + 1])
                } else {
                    Places::new()
                }
            }
            _ => Places::new(),
        }
    }

    /// What the function at `at` gives, when it is one that counts; `end` is after it.
    fn sum_of(&self, at: usize, end: usize) -> Option<Sort> {
        let Tok::Call(name, close) = self.all.get(at)? else {
            return None;
        };
        if close + 1 != end {
            return None;
        }
        let mut low = String::from(*name);
        low.make_ascii_lowercase();
        let mut parts = self.parts(at + 1, *close);
        if low == "round"
            && let Some(&(from, to)) = parts.first()
            && to == from + 1
            && let Tok::Word(how) = self.all[from]
        {
            if !is_one_of(how, &["nearest", "up", "down", "to-zero"]) {
                return None;
            }
            parts.remove(0);
        }
        let many = parts.len();
        let same = |parts: &[(usize, usize)]| -> Option<Sort> {
            let mut all = parts.iter().map(|p| self.reckon(p.0, p.1));
            let first = all.next()??;
            all.try_fold(first, |a, b| together(a, b?))
        };
        let plain = |parts: &[(usize, usize)]| same(parts).filter(|s| *s == Sort::Plain);
        match (low.as_str(), many) {
            ("" | "calc" | "-webkit-calc" | "-moz-calc" | "abs", 1) => same(&parts),
            ("min" | "max" | "hypot", 1..) | ("mod" | "rem", 2) | ("round", 1 | 2) => same(&parts),
            ("clamp", 3) => {
                let is_none = |p: &&(usize, usize)| {
                    p.1 == p.0 + 1
                        && matches!(self.all[p.0], Tok::Word(w) if w.eq_ignore_ascii_case("none"))
                };
                let some: Vec<_> = parts.iter().filter(|p| !is_none(p)).copied().collect();
                same(&some).filter(|_| !is_none(&&parts[1]))
            }
            ("sign", 1) => same(&parts).map(|_| Sort::Plain),
            ("sin" | "cos" | "tan", 1) => same(&parts)
                .filter(|s| matches!(s, Sort::Plain | Sort::Angle))
                .map(|_| Sort::Plain),
            ("asin" | "acos" | "atan", 1) => plain(&parts).map(|_| Sort::Angle),
            ("atan2", 2) => same(&parts).map(|_| Sort::Angle),
            ("pow", 2) | ("sqrt" | "exp", 1) | ("log", 1 | 2) => plain(&parts),
            ("sibling-index" | "sibling-count", _) if *close == at + 1 => Some(Sort::Plain),
            ("anchor" | "anchor-size", _) => Some(Sort::Length),
            _ => None,
        }
    }

    /// What stands between commas, from `at` to `end`.
    fn parts(&self, at: usize, end: usize) -> Vec<(usize, usize)> {
        let (mut out, mut from, mut i) = (Vec::new(), at, at);
        while i < end {
            match &self.all[i] {
                Tok::Call(_, close) => i = *close,
                Tok::Sign(',', _) => {
                    out.push((from, i));
                    from = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        if at < end {
            out.push((from, end));
        }
        out
    }

    /// What a sum of products comes to.
    fn reckon(&self, at: usize, end: usize) -> Option<Sort> {
        let mut total: Option<Sort> = None;
        let mut product: Option<Sort> = None;
        let mut sign = '+';
        let mut i = at;
        loop {
            let next = match self.all.get(i).filter(|_| i < end)? {
                Tok::Number(_, unit, _) => sort_of(unit)?,
                Tok::Call(_, close) => {
                    let from = i;
                    i = *close;
                    self.sum_of(from, close + 1)?
                }
                Tok::Word(w) if is_one_of(w, &["e", "pi", "infinity", "-infinity", "nan"]) => {
                    Sort::Plain
                }
                // The size a `calc-size` is about, and the parts of a colour.
                Tok::Word(w) if w.len() == 1 || w.eq_ignore_ascii_case("alpha") => Sort::Plain,
                _ => return None,
            };
            product = Some(match (product, sign) {
                (Some(a), '*') if next == Sort::Plain => a,
                (Some(Sort::Plain), '*') => next,
                (Some(a), '/') if next == Sort::Plain => a,
                (Some(a), '/') if together(a, next).is_some() => Sort::Plain,
                (Some(_), '*' | '/') => return None,
                _ => next,
            });
            i += 1;
            let ended = i >= end;
            let after = if ended { None } else { Some(&self.all[i]) };
            match after {
                Some(Tok::Sign(c @ ('*' | '/'), _)) => sign = *c,
                None | Some(Tok::Sign('+' | '-', true)) => {
                    let made = product.take()?;
                    total = Some(match total {
                        Some(total) => together(total, made)?,
                        None => made,
                    });
                    sign = '+';
                }
                _ => return None,
            }
            if ended {
                return total;
            }
            i += 1;
        }
    }
}

fn is_one_of(word: &str, all: &[&str]) -> bool {
    all.iter().any(|a| word.eq_ignore_ascii_case(a))
}

fn add(out: &mut Places, more: Places) {
    for place in more {
        if !out.contains(&place) {
            out.push(place);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Times {
    least: usize,
    most: usize,
    commas: bool,
}

/// `rule` divided at each `sign` that stands by itself outside all brackets.
fn divided<'a>(rule: &'a str, sign: &str) -> Vec<&'a str> {
    let (mut out, mut from, mut depth) = (Vec::new(), 0, 0i32);
    let mut start = 0;
    for word in rule.split(' ') {
        let end = start + word.len();
        if depth == 0 && word == sign {
            out.push(rule[from..start].trim());
            from = end;
        }
        // Brackets stand at the ends of words: `[`, `]?`, `blur(`, `)`.
        if word.starts_with('[') || word.ends_with('(') {
            depth += 1;
        } else if word.starts_with([']', ')']) {
            depth -= 1;
        }
        start = end + 1;
    }
    out.push(rule[from..].trim());
    out
}

/// The first term of `rule`, how often it may stand, and the rest.
fn next_term(rule: &str) -> Option<(&str, Times, &str)> {
    let rule = rule.trim_start();
    if rule.is_empty() {
        return None;
    }
    let mut depth = 0i32;
    let mut end = 0;
    for word in rule.split(' ') {
        end += word.len();
        if word.starts_with('[') || word.ends_with('(') {
            depth += 1;
        } else if word.starts_with([']', ')']) {
            depth -= 1;
        }
        if depth == 0 {
            break;
        }
        end += 1;
    }
    let whole = &rule[..end];
    // What says how often comes after the bracket, the name or the word.
    let close = match whole.chars().next()? {
        '[' => whole.rfind(']').map(|n| n + 1),
        '<' => whole.find('>').map(|n| n + 1),
        _ if whole.contains('(') => whole.rfind(')').map(|n| n + 1),
        ',' | '/' => Some(1),
        _ => whole.find(['?', '*', '+', '#', '{']),
    };
    let close = close.unwrap_or(whole.len());
    let (term, mut how) = whole.split_at(close);
    let mut times = Times {
        least: 1,
        most: 1,
        commas: false,
    };
    while let Some(c) = how.chars().next() {
        how = &how[1..];
        match c {
            '?' => times.least = 0,
            '*' => (times.least, times.most) = (0, usize::MAX),
            '+' => times.most = usize::MAX,
            '#' => (times.most, times.commas) = (usize::MAX, true),
            '{' => {
                let (span, rest) = how.split_once('}').unwrap_or((how, ""));
                how = rest;
                let (least, most) = span.split_once(',').unwrap_or((span, span));
                times.least = least.parse().unwrap_or(1);
                times.most = most.parse().unwrap_or(usize::MAX);
            }
            _ => {}
        }
    }
    Some((term, times, &rule[end..]))
}

/// What the property `name` may say, by its own name or by an old one.
fn rule_of(name: &str) -> Option<&'static str> {
    let find = |name: &str| {
        let at = PROPERTIES.binary_search_by(|p| p.0.cmp(name)).ok()?;
        Some(PROPERTIES[at].1)
    };
    if let Some(rule) = find(name) {
        return Some(rule);
    }
    let own = name.strip_prefix("-webkit-")?;
    // The first names of the sides that follow the writing.
    let turned = [
        ("margin-start", "margin-inline-start"),
        ("margin-end", "margin-inline-end"),
        ("margin-before", "margin-block-start"),
        ("margin-after", "margin-block-end"),
        ("padding-start", "padding-inline-start"),
        ("padding-end", "padding-inline-end"),
        ("padding-before", "padding-block-start"),
        ("padding-after", "padding-block-end"),
        ("border-start", "border-inline-start"),
        ("border-end", "border-inline-end"),
        ("border-before", "border-block-start"),
        ("border-after", "border-block-end"),
        ("logical-width", "inline-size"),
        ("logical-height", "block-size"),
    ];
    if let Some((_, own)) = turned.iter().find(|t| t.0 == own) {
        return find(own);
    }
    let has = PREFIXED.iter().any(|p| own.starts_with(p));
    find(own).filter(|_| has)
}

/// What stands for something else, that is only known later.
fn waits(tok: &Tok<'_>) -> bool {
    matches!(tok, Tok::Call(name, _) if is_one_of(name, &["var", "env", "attr", "if", "inherit"]))
}

fn fits(rule: &str, value: &str) -> bool {
    let Some(all) = tokens(value) else {
        // What is not for this to read may still be right when all is known.
        return value.contains("var(") && value.len() < 8192;
    };
    // `attr()` in `content` has always been there and is read as it stands.
    if all.iter().any(waits) {
        return true;
    }
    match all[..] {
        [] => return false,
        [Tok::Word(word)] if is_wide(word) => return true,
        _ => {}
    }
    let end = all.len();
    let reading = Reading { all };
    reading.read(rule, 0, end, 0).contains(&end)
}

/// The answer for the most common of values, one word: whether it is one of those that
/// stand by themselves in the rule.
fn is_word_of(rule: &str, value: &str) -> bool {
    let mut depth = 0i32;
    let mut before = "|";
    let mut found = false;
    for word in rule.split(' ') {
        if depth == 0 && word == "|" && found {
            return true;
        }
        found = depth == 0 && before == "|" && word.eq_ignore_ascii_case(value);
        if word.starts_with('[') || word.ends_with('(') {
            depth += 1;
        } else if word.starts_with([']', ')']) {
            depth -= 1;
        }
        before = word;
    }
    found
}

/// Whether `value` is one the property `name` can have. One nobody has heard of can say
/// anything: nothing comes of it.
pub fn is_valid(name: &str, value: &str) -> bool {
    if name.starts_with("--") {
        return true;
    }
    match rule_of(name) {
        Some(rule) => {
            let rule = rule.trim_start_matches('!');
            is_word_of(rule, value) || fits(rule, value)
        }
        None => true,
    }
}

/// Answers that have been given before, for a page says the same things many times.
#[derive(Debug, Clone, Default)]
pub struct Answers(BTreeMap<String, bool>);

impl Answers {
    /// As [`is_valid`].
    pub fn is_valid(&mut self, name: &str, value: &str) -> bool {
        if name.starts_with("--") {
            return true;
        }
        if value.len() > 100 || self.0.len() > 20_000 {
            return is_valid(name, value);
        }
        let asked = [name, value].join(":");
        if let Some(&known) = self.0.get(&asked) {
            return known;
        }
        let answer = is_valid(name, value);
        self.0.insert(asked, answer);
        answer
    }
}

/// Whether there is such a property at all.
pub fn is_known(name: &str) -> bool {
    name.starts_with("--") || rule_of(name).is_some()
}

/// What a page is told when it asks whether `name: value` can be used here.
pub fn is_supported(name: &str, value: &str) -> bool {
    let mut name = String::from(name.trim());
    let value = value.trim();
    if name.starts_with("--") {
        return !value.is_empty();
    }
    name.make_ascii_lowercase();
    let Some(rule) = rule_of(&name).filter(|r| !r.starts_with('!')) else {
        return false;
    };
    // Grids that take their lines from the one around are not there yet.
    let mut low = String::from(value);
    low.make_ascii_lowercase();
    if name.starts_with("grid-template") && low.contains("subgrid") {
        return false;
    }
    let missing = [
        "calc-size(",
        "anchor(",
        "anchor-size(",
        "paint(",
        "element(",
        "math",
    ];
    !missing.iter().any(|m| low.contains(m)) && fits(rule, value)
}

/// Whether the condition of an `@supports` holds.
pub fn holds(condition: &str) -> bool {
    condition_holds(condition, 0).unwrap_or(false)
}

fn condition_holds(text: &str, deep: usize) -> Option<bool> {
    let text = text.trim();
    if deep > DEEP || text.is_empty() {
        return None;
    }
    let words = split_top(text, ' ');
    let word = |w: &&str, is: &str| w.eq_ignore_ascii_case(is);
    // Spaces are not needed after `not` and between a parenthesis and a word.
    if let Some(rest) = strip_not(text) {
        // It is about one thing in parentheses.
        if words[1..]
            .iter()
            .any(|w| ["and", "or", "not"].iter().any(|j| word(w, j)))
        {
            return None;
        }
        return condition_holds(rest, deep + 1).map(|h| !h);
    }
    for (join, all) in [("and", true), ("or", false)] {
        if !words.iter().any(|w| word(w, join)) {
            continue;
        }
        let parts = words.split(|w| word(w, join));
        let mut out = all;
        for part in parts {
            let part = part.join(" ");
            let holds = condition_holds(&part, deep + 1)?;
            out = if all { out && holds } else { out || holds };
        }
        return Some(out);
    }
    if let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        let inner = inner.trim();
        if !inner.starts_with('(')
            && strip_not(inner).is_none()
            && let Some((name, value)) = inner.split_once(':')
            && name.trim().chars().all(|c| is_name(c) || c == '\\')
        {
            let value = value.trim();
            let value = match value.rsplit_once('!') {
                Some((value, how)) if how.trim().eq_ignore_ascii_case("important") => value,
                _ => value,
            };
            return Some(is_supported(name, value));
        }
        return condition_holds(inner, deep + 1);
    }
    let (kind, inner) = text.split_once('(')?;
    let inner = inner.strip_suffix(')')?.trim();
    Some(match kind.trim().to_ascii_lowercase().as_str() {
        "selector" => is_selector_supported(inner),
        "font-tech" => {
            matches!(
                inner,
                "variations" | "features-opentype" | "color-colrv0" | "color-svg"
            )
        }
        "font-format" => matches!(
            inner.trim_matches(['"', '\'']),
            "woff" | "woff2" | "truetype" | "opentype"
        ),
        "at-rule" => [
            "@media",
            "@supports",
            "@layer",
            "@container",
            "@keyframes",
            "@import",
            "@font-face",
        ]
        .contains(&inner.to_ascii_lowercase().as_str()),
        _ => false,
    })
}

fn strip_not(text: &str) -> Option<&str> {
    let head = text.get(..3)?;
    let rest = &text[3..];
    (head.eq_ignore_ascii_case("not") && rest.starts_with([' ', '(', '\n', '\t'])).then_some(rest)
}

/// Whether a selector is understood, and what it speaks of is something that can be here.
pub fn is_selector_supported(text: &str) -> bool {
    !text.contains(',') && read_selectors(text).is_some_and(|all| all.len() == 1)
}

/// A minus that stands by itself, and does not begin a name.
fn is_minus(text: &str) -> bool {
    let next = text.strip_prefix('-').map(|rest| rest.chars().next());
    next.is_some_and(|next| !next.is_some_and(|c| is_name(c) || c == '\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_in_order_and_all_its_kinds_are_there() {
        assert!(PROPERTIES.windows(2).all(|w| w[0].0 < w[1].0));
        let own = [
            "any",
            "never",
            "string",
            "square",
            "url",
            "ident",
            "line-name",
            "not-zero",
            "dashed",
            "property-name",
            "zero",
            "color",
            "number",
            "integer",
            "length",
            "percentage",
            "lp",
            "angle",
            "angle-share",
            "time",
            "resolution",
            "flex",
        ];
        for (name, rule) in PROPERTIES.iter().chain(KINDS) {
            let rule = rule.trim_start_matches('!');
            for part in rule.split('<').skip(1) {
                let kind = part.split('>').next().unwrap();
                let bare = kind.trim_end_matches(['0', '1']);
                let there = own.contains(&bare) || KINDS.iter().any(|k| k.0 == kind);
                assert!(there, "{name}: <{kind}>");
            }
            let opened = rule
                .split(' ')
                .filter(|w| w.starts_with('[') || w.ends_with('('));
            let closed = rule.split(' ').filter(|w| w.starts_with([']', ')']));
            assert_eq!(opened.count(), closed.count(), "{name}");
        }
    }

    #[test]
    fn what_css_has_is_told_from_what_it_has_not() {
        let good = [
            ("width", "calc(100% - (2 * var(--x)))"),
            ("width", "calc(100% - (2 * 1rem))"),
            ("width", "min(50%, max(10px, 3vw))"),
            ("height", "100DVH"),
            ("margin", "0 auto -1px"),
            ("color", "rgb(1 2 3 / 50%)"),
            ("color", "oklch(from var(--a) l c h)"),
            ("color", "oklch(from red calc(l * .8) c h)"),
            ("background", "url(a.png) no-repeat center / cover, #fff"),
            (
                "background-image",
                "linear-gradient(to right in oklch, red 10% 20%, 30%, blue)",
            ),
            (
                "transition",
                "opacity .2s ease-in-out, transform 1s cubic-bezier(.1,.2,.3,1.4) 1s",
            ),
            (
                "grid-template-columns",
                "[a] repeat(auto-fill, minmax(min(10rem, 100%), 1fr)) [b]",
            ),
            ("font", "italic bold 12px/1.5 \"A b\", serif"),
            ("transform", "translate3d(0, 10px, 0) rotate(45deg)"),
            ("display", "inline-flex"),
            ("display", "-webkit-box"),
            ("-webkit-transition", "all 1s"),
            (
                "box-shadow",
                "inset 0 0 0 1px rgba(0,0,0,.1), 0 1px 2px #0003",
            ),
            ("content", "\"\\201C\" counter(a) / \"x\""),
            ("--anything", "{ at: all }"),
            ("color", "inherit"),
            ("ukjent", "hva som helst"),
        ];
        for (name, value) in good {
            assert!(is_valid(name, value), "{name}: {value}");
        }
        let bad = [
            ("width", "10"),
            ("width", "-1px"),
            ("width", "calc(1px+2px)"),
            ("width", "calc(1px * 2px)"),
            ("width", "calc(1px + 2)"),
            ("width", "10px 20px"),
            ("height", "100nvh"),
            ("color", "#12"),
            ("color", "bleu"),
            ("color", "rgb(1, 2)"),
            ("margin", "1px 2px 3px 4px 5px"),
            ("display", "boks"),
            ("background-image", "linear-gradient(red)x"),
            ("grid-template-columns", "repeat(auto-fill, 1fr)"),
            ("transition", "opacity 1"),
            ("opacity", ""),
            ("font", "bold serif"),
            ("z-index", "1.5"),
        ];
        for (name, value) in bad {
            assert!(!is_valid(name, value), "{name}: {value}");
        }
    }

    #[test]
    fn a_page_is_told_the_truth_when_it_asks() {
        for asked in [
            "(display: grid)",
            "(display: grid) and (not (display: boks))",
            "not (animation-timeline: scroll())",
            "((position: sticky) or (position: boks))",
            "(--a: b)",
            "selector(:has(a))",
            "not (grid-template-rows: subgrid)",
            "(width: 1px) and (color: red) and (top: 0)",
        ] {
            assert!(holds(asked), "{asked}");
        }
        for asked in [
            "(display: boks)",
            "not (display: grid)",
            "(anchor-name: --a)",
            "(ukjent: 1)",
            "(display)",
            "",
            "selector(:finnes-ikke)",
        ] {
            assert!(!holds(asked), "{asked}");
        }
    }

    #[test]
    fn nothing_that_is_written_stops_it() {
        let mut seed = 7u32;
        let signs: Vec<char> = "a1-+.,/()[]#%\"'\\ *!rgbcalæ\u{0}\n:url".chars().collect();
        for n in 0..4000 {
            let mut text = String::new();
            for _ in 0..n % 40 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                text.push(signs[(seed >> 16) as usize % signs.len()]);
            }
            for name in ["background", "color", "grid", "font", "width"] {
                is_valid(name, &text);
            }
            holds(&text);
        }
        let deep = "calc(".repeat(5000);
        assert!(!is_valid("width", &deep));
        holds(&"(".repeat(5000));
        holds(&"not ".repeat(5000));
    }
}
