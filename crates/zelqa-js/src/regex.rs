// SPDX-License-Identifier: Apache-2.0
//! Regular expressions, by trying one way after another as the language asks for.

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::text::Text;

/// The most steps of a pattern made ready, and of one search.
const MOST_OPS: usize = 60_000;
const MOST_STEPS: u64 = 60_000_000;
const DEEPEST: u32 = 200;

#[derive(Debug, Clone, PartialEq, Default)]
struct Set {
    ranges: Vec<(u32, u32)>,
    not: bool,
}

#[derive(Debug, Clone)]
enum Node {
    Empty,
    Char(u32),
    Any,
    Set(Set),
    Start,
    End,
    Word(bool),
    Back(usize),
    BackName(String),
    Group(Option<usize>, Box<Node>),
    /// Ahead, and whether it must not be there.
    Look(bool, bool, Box<Node>),
    All(Vec<Node>),
    Either(Vec<Node>),
    /// Least, most, whether as many as can be, and the groups inside.
    Repeat(Box<Node>, u32, u32, bool, (usize, usize)),
}

#[derive(Debug, Clone)]
enum Op {
    Char(u32),
    CharBack(u32),
    Any(bool),
    Set(u32, bool),
    Start,
    End,
    Word(bool),
    Back(u32, bool),
    /// The first is tried before the second.
    Fork(u32, u32),
    Jump(u32),
    Save(u32),
    Forget(u32, u32),
    /// Marks where a round of a loop begins, and leaves it if the round took nothing.
    Mark(u32),
    Moved(u32),
    /// What follows up to the step given, and whether it must not match.
    Look(u32, bool),
    /// As many of one set as there are, without marks: `[a-z]*` and the like.
    Many(u32, u32),
    Done,
}

#[derive(Debug)]
pub struct Program {
    pub source: Text,
    pub flags: Text,
    ops: Vec<Op>,
    sets: Vec<Set>,
    marks: usize,
    /// Groups, with the whole as the first, and their names.
    pub groups: usize,
    pub names: Vec<(String, usize)>,
    pub global: bool,
    pub sticky: bool,
    pub indices: bool,
    pub unicode: bool,
    ignore: bool,
    lines: bool,
    dots: bool,
    /// What every match begins with, where that is known.
    first: Option<u16>,
}

struct Reader {
    text: Vec<u32>,
    at: usize,
    groups: usize,
    names: Vec<(String, usize)>,
    unicode: bool,
    named: bool,
    depth: u32,
}

type Read<T> = Result<T, String>;

fn is_word(c: u32) -> bool {
    char::from_u32(c).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_line_end(c: u32) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}

const DIGITS: &[(u32, u32)] = &[(48, 57)];
const WORDS: &[(u32, u32)] = &[(48, 57), (65, 90), (95, 95), (97, 122)];
const SPACES: &[(u32, u32)] = &[
    (9, 13),
    (32, 32),
    (0xa0, 0xa0),
    (0x1680, 0x1680),
    (0x2000, 0x200a),
    (0x2028, 0x2029),
    (0x202f, 0x202f),
    (0x205f, 0x205f),
    (0x3000, 0x3000),
    (0xfeff, 0xfeff),
];

fn all_but(ranges: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut out = Vec::new();
    let mut from = 0;
    for (a, b) in sorted {
        if a > from {
            out.push((from, a - 1));
        }
        from = from.max(b + 1);
    }
    out.push((from, 0x10_ffff));
    out
}

/// Characters by a property of Unicode, as far as they are known here.
fn property(name: &str) -> Option<Vec<(u32, u32)>> {
    let name = match name.split_once('=') {
        Some(("Script" | "sc" | "Script_Extensions" | "scx", script)) => {
            return Some(match script {
                "Latin" | "Latn" => Vec::from([
                    (65, 90),
                    (97, 122),
                    (0xaa, 0xaa),
                    (0xba, 0xba),
                    (0xc0, 0xd6),
                    (0xd8, 0xf6),
                    (0xf8, 0x2b8),
                    (0x1e00, 0x1eff),
                ]),
                "Greek" | "Grek" => Vec::from([(0x370, 0x3ff), (0x1f00, 0x1fff)]),
                "Cyrillic" | "Cyrl" => Vec::from([(0x400, 0x52f), (0x1c80, 0x1c88)]),
                "Han" | "Hani" => Vec::from([
                    (0x2e80, 0x2fd5),
                    (0x3400, 0x4dbf),
                    (0x4e00, 0x9fff),
                    (0x2_0000, 0x3_134f),
                ]),
                "Hiragana" | "Hira" => Vec::from([(0x3041, 0x309f)]),
                "Katakana" | "Kana" => Vec::from([(0x30a1, 0x30ff)]),
                "Hangul" | "Hang" => Vec::from([(0x1100, 0x11ff), (0xac00, 0xd7a3)]),
                "Arabic" | "Arab" => Vec::from([(0x600, 0x6ff), (0x750, 0x77f)]),
                "Hebrew" | "Hebr" => Vec::from([(0x591, 0x5f4)]),
                "Thai" => Vec::from([(0xe01, 0xe5b)]),
                _ => return None,
            });
        }
        Some(("General_Category" | "gc", name)) => name,
        Some(_) => return None,
        None => name,
    };
    let test: fn(char) -> bool = match name {
        "L" | "Letter" | "Alphabetic" | "Alpha" | "ID_Start" | "IDS" | "XID_Start" => {
            char::is_alphabetic
        }
        "Lu" | "Uppercase_Letter" | "Uppercase" | "Upper" => char::is_uppercase,
        "Ll" | "Lowercase_Letter" | "Lowercase" | "Lower" => char::is_lowercase,
        "N" | "Number" => char::is_numeric,
        "Nd" | "Decimal_Number" => |c| {
            c.is_numeric()
                && (c.is_ascii_digit()
                    || matches!(c as u32, 0x660..=0x669 | 0x6f0..=0x6f9 | 0x966..=0x96f | 0xff10..=0xff19))
        },
        "ID_Continue" | "IDC" | "XID_Continue" => |c| c.is_alphanumeric() || c == '_',
        "White_Space" | "space" | "Z" | "Zs" | "Separator" => char::is_whitespace,
        "Cc" | "Control" => char::is_control,
        "Any" => |_| true,
        "ASCII" => |c| c.is_ascii(),
        "P" | "Punctuation" => |c| {
            (c.is_ascii_punctuation()
                && !matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~'))
                || matches!(c as u32, 0xa1 | 0xa7 | 0xab | 0xb6 | 0xb7 | 0xbb | 0xbf | 0x2010..=0x2027 | 0x2030..=0x205e | 0x3001..=0x3003 | 0x3008..=0x3011)
        },
        "S" | "Symbol" => |c| {
            matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~')
                || matches!(c as u32, 0xa2..=0xa6 | 0xa8 | 0xa9 | 0xac | 0xae..=0xb1 | 0xb4 | 0xd7 | 0xf7 | 0x20a0..=0x20c0 | 0x2100..=0x214f | 0x2190..=0x2bff | 0x1f000..=0x1faff)
        },
        "M" | "Mark" | "Mn" | "Combining_Mark" | "Nonspacing_Mark" => {
            |c| matches!(c as u32, 0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f)
        }
        "Emoji" | "Emoji_Presentation" | "Extended_Pictographic" | "RGI_Emoji" => {
            |c| matches!(c as u32, 0xa9 | 0xae | 0x203c | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21aa | 0x231a..=0x23ff | 0x25aa..=0x27bf | 0x2934..=0x2935 | 0x2b05..=0x2b55 | 0x3030 | 0x303d | 0x3297 | 0x3299 | 0x1f000..=0x1faff)
        }
        "Emoji_Modifier" => |c| matches!(c as u32, 0x1f3fb..=0x1f3ff),
        "Regional_Indicator" => |c| matches!(c as u32, 0x1f1e6..=0x1f1ff),
        _ => return None,
    };
    let mut out: Vec<(u32, u32)> = Vec::new();
    for c in (0..0x3_2000)
        .filter_map(char::from_u32)
        .filter(|c| test(*c))
    {
        let c = c as u32;
        match out.last_mut() {
            Some(last) if last.1 + 1 == c => last.1 = c,
            _ => out.push((c, c)),
        }
    }
    if name == "Any" {
        out = Vec::from([(0, 0x10_ffff)]);
    }
    Some(out)
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.text
            .get(self.at)
            .map(|&c| char::from_u32(c).unwrap_or('\u{fffd}'))
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.peek() == Some(c);
        self.at += usize::from(is);
        is
    }

    fn starts(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(i, c)| self.text.get(self.at + i) == Some(&(c as u32)))
    }

    fn eat_all(&mut self, text: &str) -> bool {
        let is = self.starts(text);
        if is {
            self.at += text.chars().count();
        }
        is
    }

    fn either(&mut self) -> Read<Node> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err("Regular expression too large".to_string());
        }
        let mut ways = Vec::new();
        loop {
            let mut all = Vec::new();
            while let Some(c) = self.peek() {
                if c == '|' || c == ')' {
                    break;
                }
                all.push(self.term()?);
            }
            ways.push(match all.len() {
                0 => Node::Empty,
                1 => all.remove(0),
                _ => Node::All(all),
            });
            if !self.eat('|') {
                break;
            }
        }
        self.depth -= 1;
        Ok(match ways.len() {
            1 => ways.remove(0),
            _ => Node::Either(ways),
        })
    }

    fn term(&mut self) -> Read<Node> {
        let before = self.groups;
        let c = self.text[self.at];
        self.at += 1;
        let node = match char::from_u32(c).unwrap_or('\u{fffd}') {
            '^' => return Ok(Node::Start),
            '$' => return Ok(Node::End),
            '.' => Node::Any,
            '(' => self.group()?,
            '[' => self.set()?,
            '\\' => self.escape()?,
            '*' | '+' | '?' => return Err("Nothing to repeat".to_string()),
            '{' if self.unicode => return Err("Nothing to repeat".to_string()),
            '{' => {
                self.at -= 1;
                if self.count().is_some() {
                    return Err("Nothing to repeat".to_string());
                }
                self.at += 1;
                Node::Char(c)
            }
            ']' | '}' if self.unicode => return Err("Lone quantifier brackets".to_string()),
            _ => Node::Char(c),
        };
        let (least, most) = match self.peek() {
            Some('*') => (0, u32::MAX),
            Some('+') => (1, u32::MAX),
            Some('?') => (0, 1),
            Some('{') => match self.count() {
                Some(found) => {
                    self.at -= 1;
                    found
                }
                None if self.unicode => return Err("Incomplete quantifier".to_string()),
                None => return Ok(node),
            },
            _ => return Ok(node),
        };
        self.at += 1;
        if least > most {
            return Err("numbers out of order in {} quantifier".to_string());
        }
        if matches!(node, Node::Word(_)) || matches!(node, Node::Look(false, ..)) {
            return Err("Nothing to repeat".to_string());
        }
        let greedy = !self.eat('?');
        Ok(Node::Repeat(
            Box::new(node),
            least,
            most,
            greedy,
            (before, self.groups),
        ))
    }

    /// `{2}`, `{2,}` or `{2,3}`; goes nowhere when it is not one.
    fn count(&mut self) -> Option<(u32, u32)> {
        let from = self.at;
        let got = (|| {
            self.at += 1;
            let least = self.whole()?;
            if self.eat('}') {
                return Some((least, least));
            }
            if !self.eat(',') {
                return None;
            }
            if self.eat('}') {
                return Some((least, u32::MAX));
            }
            let most = self.whole()?;
            self.eat('}').then_some((least, most))
        })();
        if got.is_none() {
            self.at = from;
        }
        got
    }

    fn whole(&mut self) -> Option<u32> {
        let from = self.at;
        let mut n: u32 = 0;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(d);
            self.at += 1;
        }
        (self.at > from).then_some(n)
    }

    fn group(&mut self) -> Read<Node> {
        let node = if self.eat_all("?:") {
            Node::Group(None, Box::new(self.either()?))
        } else if self.eat_all("?=") {
            Node::Look(true, false, Box::new(self.either()?))
        } else if self.eat_all("?!") {
            Node::Look(true, true, Box::new(self.either()?))
        } else if self.eat_all("?<=") {
            Node::Look(false, false, Box::new(self.either()?))
        } else if self.eat_all("?<!") {
            Node::Look(false, true, Box::new(self.either()?))
        } else {
            let mut name = None;
            if self.eat_all("?<") {
                name = Some(self.name()?);
            } else if self.peek() == Some('?') {
                return Err("Invalid group".to_string());
            }
            self.groups += 1;
            let group = self.groups;
            if let Some(name) = name {
                self.names.push((name, group));
            }
            Node::Group(Some(group), Box::new(self.either()?))
        };
        match self.eat(')') {
            true => Ok(node),
            false => Err("Unterminated group".to_string()),
        }
    }

    fn name(&mut self) -> Read<String> {
        let mut name = String::new();
        while let Some(c) = self.peek() {
            self.at += 1;
            if c == '>' && !name.is_empty() {
                return Ok(name);
            }
            if !(c.is_alphanumeric() || c == '_' || c == '$') {
                break;
            }
            name.push(c);
        }
        Err("Invalid capture group name".to_string())
    }

    fn hex(&mut self, digits: usize) -> Option<u32> {
        let mut n = 0;
        for i in 0..digits {
            let c = char::from_u32(*self.text.get(self.at + i)?)?;
            n = n * 16 + c.to_digit(16)?;
        }
        self.at += digits;
        Some(n)
    }

    fn class(&mut self, c: char) -> Read<Option<Vec<(u32, u32)>>> {
        Ok(Some(match c {
            'd' => DIGITS.to_vec(),
            'D' => all_but(DIGITS),
            'w' => WORDS.to_vec(),
            'W' => all_but(WORDS),
            's' => SPACES.to_vec(),
            'S' => all_but(SPACES),
            'p' | 'P' if self.unicode => {
                if !self.eat('{') {
                    return Err("Invalid property name".to_string());
                }
                let mut name = String::new();
                loop {
                    match self.peek() {
                        Some('}') => break,
                        Some(c) => name.push(c),
                        None => return Err("Invalid property name".to_string()),
                    }
                    self.at += 1;
                }
                self.at += 1;
                let Some(ranges) = property(&name) else {
                    return Err("Invalid property name".to_string());
                };
                if c == 'P' { all_but(&ranges) } else { ranges }
            }
            _ => return Ok(None),
        }))
    }

    fn escape(&mut self) -> Read<Node> {
        let Some(c) = self.peek() else {
            return Err("\\ at end of pattern".to_string());
        };
        self.at += 1;
        if let Some(ranges) = self.class(c)? {
            return Ok(Node::Set(Set { ranges, not: false }));
        }
        match c {
            'b' => return Ok(Node::Word(true)),
            'B' => return Ok(Node::Word(false)),
            '1'..='9' => {
                self.at -= 1;
                let from = self.at;
                let n = self.whole().unwrap_or(0) as usize;
                // One there is no group for is an old way to write a character.
                if self.unicode || n <= self.count_groups() {
                    return Ok(Node::Back(n));
                }
                self.at = from;
                return Ok(Node::Char(self.octal()));
            }
            'k' if self.named || self.unicode => {
                if !self.eat('<') {
                    return Err("Invalid named reference".to_string());
                }
                return Ok(Node::BackName(self.name()?));
            }
            _ => {}
        }
        self.at -= 1;
        Ok(Node::Char(self.char_escape()?))
    }

    fn octal(&mut self) -> u32 {
        let mut n = 0;
        let mut any = false;
        for _ in 0..3 {
            match self.peek().and_then(|c| c.to_digit(8)) {
                Some(d) if n * 8 + d < 256 => {
                    n = n * 8 + d;
                    self.at += 1;
                    any = true;
                }
                _ => break,
            }
        }
        if !any {
            n = self.text[self.at];
            self.at += 1;
        }
        n
    }

    fn count_groups(&self) -> usize {
        let mut count = 0;
        let mut in_set = false;
        let mut at = 0;
        while at < self.text.len() {
            match char::from_u32(self.text[at]) {
                Some('\\') => at += 1,
                Some('[') => in_set = true,
                Some(']') => in_set = false,
                Some('(') if !in_set => {
                    let next = |i: usize| self.text.get(at + i).copied().and_then(char::from_u32);
                    if next(1) != Some('?')
                        || (next(2) == Some('<') && !matches!(next(3), Some('=' | '!')))
                    {
                        count += 1;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        count
    }

    /// What one character after a `\` stands for.
    fn char_escape(&mut self) -> Read<u32> {
        let raw = self.text[self.at];
        let c = char::from_u32(raw).unwrap_or('\u{fffd}');
        self.at += 1;
        Ok(match c {
            'n' => 10,
            'r' => 13,
            't' => 9,
            'v' => 11,
            'f' => 12,
            '0' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => 0,
            '0'..='7' if !self.unicode => {
                self.at -= 1;
                self.octal()
            }
            'c' => match self.peek() {
                Some(l) if l.is_ascii_alphabetic() => {
                    self.at += 1;
                    l as u32 % 32
                }
                _ => {
                    self.at -= 1;
                    92
                }
            },
            'x' => match self.hex(2) {
                Some(n) => n,
                None if self.unicode => return Err("Invalid escape".to_string()),
                None => raw,
            },
            'u' => {
                if self.unicode && self.eat('{') {
                    let mut n = 0u32;
                    while let Some(d) = self.peek().and_then(|c| c.to_digit(16)) {
                        n = n * 16 + d;
                        self.at += 1;
                        if n > 0x10_ffff {
                            return Err("Invalid Unicode escape".to_string());
                        }
                    }
                    if !self.eat('}') {
                        return Err("Invalid Unicode escape".to_string());
                    }
                    return Ok(n);
                }
                match self.hex(4) {
                    Some(high) if self.unicode && (0xd800..0xdc00).contains(&high) => {
                        let from = self.at;
                        if self.eat_all("\\u")
                            && let Some(low) = self.hex(4)
                            && (0xdc00..0xe000).contains(&low)
                        {
                            return Ok(0x1_0000 + ((high - 0xd800) << 10) + (low - 0xdc00));
                        }
                        self.at = from;
                        high
                    }
                    Some(n) => n,
                    None if self.unicode => return Err("Invalid Unicode escape".to_string()),
                    None => raw,
                }
            }
            c if self.unicode && c.is_ascii_alphanumeric() => {
                return Err("Invalid escape".to_string());
            }
            _ => raw,
        })
    }

    fn set(&mut self) -> Read<Node> {
        let not = self.eat('^');
        let mut ranges = Vec::new();
        loop {
            let Some(c) = self.peek() else {
                return Err("Unterminated character class".to_string());
            };
            if c == ']' {
                self.at += 1;
                break;
            }
            let from = self.one_of_set(&mut ranges)?;
            if self.peek() == Some('-') && self.text.get(self.at + 1).is_some_and(|&c| c != 93) {
                self.at += 1;
                let to = self.one_of_set(&mut ranges)?;
                match (from, to) {
                    (Some(a), Some(b)) if a <= b => ranges.push((a, b)),
                    (Some(_), Some(_)) => {
                        return Err("Range out of order in character class".to_string());
                    }
                    (a, b) => {
                        if self.unicode {
                            return Err("Invalid character class".to_string());
                        }
                        for c in [a, b, Some(45)].into_iter().flatten() {
                            ranges.push((c, c));
                        }
                    }
                }
            } else if let Some(c) = from {
                ranges.push((c, c));
            }
        }
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::new();
        for (a, b) in ranges {
            match merged.last_mut() {
                Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        Ok(Node::Set(Set {
            ranges: merged,
            not,
        }))
    }

    /// One character of a set, or `None` when it was a class, which is added.
    fn one_of_set(&mut self, ranges: &mut Vec<(u32, u32)>) -> Read<Option<u32>> {
        let c = self.text[self.at];
        self.at += 1;
        if c != 92 {
            return Ok(Some(c));
        }
        let Some(c) = self.peek() else {
            return Err("\\ at end of pattern".to_string());
        };
        self.at += 1;
        if let Some(class) = self.class(c)? {
            ranges.extend(class);
            return Ok(None);
        }
        match c {
            'b' => return Ok(Some(8)),
            '-' => return Ok(Some(45)),
            _ => {}
        }
        self.at -= 1;
        Ok(Some(self.char_escape()?))
    }
}

struct Maker {
    ops: Vec<Op>,
    sets: Vec<Set>,
    marks: usize,
    names: Vec<(String, usize)>,
    groups: usize,
}

impl Maker {
    fn put(&mut self, op: Op) -> Read<usize> {
        if self.ops.len() >= MOST_OPS {
            return Err("Regular expression too large".to_string());
        }
        self.ops.push(op);
        Ok(self.ops.len() - 1)
    }

    fn set(&mut self, set: &Set) -> u32 {
        let known = self.sets.iter().position(|s| s == set);
        known.unwrap_or_else(|| {
            self.sets.push(set.clone());
            self.sets.len() - 1
        }) as u32
    }

    /// `back`: read towards the start, as what must stand before a place is.
    fn make(&mut self, node: &Node, back: bool) -> Read<()> {
        match node {
            Node::Empty => {}
            Node::Char(c) => {
                self.put(match back {
                    true => Op::CharBack(*c),
                    false => Op::Char(*c),
                })?;
            }
            Node::Any => {
                self.put(Op::Any(back))?;
            }
            Node::Set(set) => {
                let at = self.set(set);
                self.put(Op::Set(at, back))?;
            }
            Node::Start => {
                self.put(Op::Start)?;
            }
            Node::End => {
                self.put(Op::End)?;
            }
            Node::Word(is) => {
                self.put(Op::Word(*is))?;
            }
            Node::Back(n) => {
                if *n > self.groups {
                    return Err("Invalid escape".to_string());
                }
                self.put(Op::Back(*n as u32, back))?;
            }
            Node::BackName(name) => {
                let Some(group) = self.names.iter().find(|n| n.0 == *name).map(|n| n.1) else {
                    return Err("Invalid named capture referenced".to_string());
                };
                self.put(Op::Back(group as u32, back))?;
            }
            Node::Group(None, inner) => self.make(inner, back)?,
            Node::Group(Some(n), inner) => {
                let n = *n as u32;
                self.put(Op::Save(2 * n + u32::from(back)))?;
                self.make(inner, back)?;
                self.put(Op::Save(2 * n + u32::from(!back)))?;
            }
            Node::Look(ahead, not, inner) => {
                let at = self.put(Op::Look(0, *not))?;
                self.make(inner, !ahead)?;
                self.put(Op::Done)?;
                self.ops[at] = Op::Look(self.ops.len() as u32, *not);
            }
            Node::All(all) => {
                if back {
                    all.iter().rev().try_for_each(|n| self.make(n, back))?;
                } else {
                    all.iter().try_for_each(|n| self.make(n, back))?;
                }
            }
            Node::Either(ways) => {
                let mut ends = Vec::new();
                for (i, way) in ways.iter().enumerate() {
                    if i + 1 == ways.len() {
                        self.make(way, back)?;
                        break;
                    }
                    let fork = self.put(Op::Fork(0, 0))?;
                    self.make(way, back)?;
                    ends.push(self.put(Op::Jump(0))?);
                    self.ops[fork] = Op::Fork(fork as u32 + 1, self.ops.len() as u32);
                }
                let end = self.ops.len() as u32;
                for at in ends {
                    self.ops[at] = Op::Jump(end);
                }
            }
            Node::Repeat(inner, least, most, greedy, groups) => {
                self.repeat(inner, (*least, *most, *greedy), *groups, back)?;
            }
        }
        Ok(())
    }

    fn repeat(
        &mut self,
        inner: &Node,
        (least, most, greedy): (u32, u32, bool),
        groups: (usize, usize),
        back: bool,
    ) -> Read<()> {
        if let (Node::Set(_) | Node::Any | Node::Char(_), true, false) = (inner, greedy, back) {
            // Its one step is put after, to be asked of.
            self.put(Op::Many(least, most))?;
            return self.make(inner, back);
        }
        let once = |m: &mut Self| -> Read<()> {
            if groups.1 > groups.0 {
                m.put(Op::Forget(groups.0 as u32 + 1, groups.1 as u32 + 1))?;
            }
            m.make(inner, back)
        };
        for _ in 0..least {
            once(self)?;
        }
        let fork = |at: usize, end: u32| match greedy {
            true => Op::Fork(at as u32 + 1, end),
            false => Op::Fork(end, at as u32 + 1),
        };
        if most == u32::MAX {
            let mark = self.marks as u32;
            self.marks += 1;
            let at = self.put(Op::Fork(0, 0))?;
            self.put(Op::Mark(mark))?;
            once(self)?;
            self.put(Op::Moved(mark))?;
            self.put(Op::Jump(at as u32))?;
            self.ops[at] = fork(at, self.ops.len() as u32);
        } else {
            let mut forks = Vec::new();
            for _ in least..most {
                forks.push(self.put(Op::Fork(0, 0))?);
                let mark = self.marks as u32;
                self.marks += 1;
                self.put(Op::Mark(mark))?;
                once(self)?;
                self.put(Op::Moved(mark))?;
            }
            let end = self.ops.len() as u32;
            for at in forks {
                self.ops[at] = fork(at, end);
            }
        }
        Ok(())
    }
}

/// Makes a pattern ready.
pub fn program(source: &Text, flags: &Text) -> Result<Program, String> {
    let said = flags.read();
    let mut seen = String::new();
    for c in said.chars() {
        if !"dgimsuvy".contains(c) || seen.contains(c) {
            return Err(alloc::format!(
                "Invalid flags supplied to RegExp constructor '{said}'"
            ));
        }
        seen.push(c);
    }
    let bad = |why: String| {
        alloc::format!(
            "Invalid regular expression: /{}/{said}: {why}",
            source.read()
        )
    };
    let has = |c: char| said.contains(c);
    let unicode = has('u') || has('v');
    let mut text = Vec::new();
    let mut at = 0;
    while at < source.len() {
        if unicode {
            let (c, len) = source.point_at(at);
            text.push(c);
            at += len;
        } else {
            text.push(u32::from(source.at(at)));
            at += 1;
        }
    }
    let mut reader = Reader {
        text,
        at: 0,
        groups: 0,
        names: Vec::new(),
        unicode,
        named: source.find(&Text::from("(?<"), 0).is_some(),
        depth: 0,
    };
    let node = reader.either().map_err(bad)?;
    if reader.at < reader.text.len() {
        return Err(bad("Unmatched ')'".to_string()));
    }
    let mut maker = Maker {
        ops: Vec::new(),
        sets: Vec::new(),
        marks: 0,
        names: reader.names.clone(),
        groups: reader.groups,
    };
    maker.make(&node, false).map_err(bad)?;
    maker.put(Op::Done).map_err(bad)?;
    let ignore = has('i');
    let first = match maker.ops.iter().find(|o| !matches!(o, Op::Save(_))) {
        Some(Op::Char(c)) if !ignore => u16::try_from(*c).ok(),
        _ => None,
    };
    Ok(Program {
        source: source.clone(),
        flags: flags.clone(),
        ops: maker.ops,
        sets: maker.sets,
        marks: maker.marks,
        groups: reader.groups + 1,
        names: reader.names,
        global: has('g'),
        sticky: has('y'),
        indices: has('d'),
        unicode,
        ignore,
        lines: has('m'),
        dots: has('s'),
        first,
    })
}

/// Characters that differ only in case are made one.
fn fold(c: u32) -> u32 {
    if c < 128 {
        return if (97..=122).contains(&c) { c - 32 } else { c };
    }
    let Some(ch) = char::from_u32(c) else {
        return c;
    };
    let mut up = ch.to_uppercase();
    match (up.next(), up.next()) {
        (Some(one), None) if one as u32 >= 128 => one as u32,
        _ => c,
    }
}

const NOWHERE: usize = usize::MAX;

enum Undo {
    Way(u32, usize),
    /// Ways on from each place from the first up to the last, the last first.
    Span(u32, usize, usize),
    Cap(u32, usize),
    Mark(u32, usize),
}

struct Search<'p> {
    p: &'p Program,
    text: &'p Text,
    caps: Vec<usize>,
    marks: Vec<usize>,
    undo: Vec<Undo>,
    steps: u64,
}

/// Where a match and its groups are; `None` in the outer when it took too long.
pub type Match = Option<Vec<Option<(usize, usize)>>>;

impl Program {
    /// Looks for a match that begins at `from` or, unless `sticky`, after it.
    pub fn find(&self, text: &Text, from: usize, sticky: bool) -> Option<Match> {
        let mut s = Search {
            p: self,
            text,
            caps: alloc::vec![NOWHERE; self.groups * 2],
            marks: alloc::vec![NOWHERE; self.marks],
            undo: Vec::new(),
            steps: 0,
        };
        let mut at = from;
        while at <= text.len() {
            if let (Some(first), false) = (self.first, sticky) {
                while at < text.len() && text.at(at) != first {
                    at += 1;
                }
                if at == text.len() {
                    return Some(None);
                }
            }
            match s.go(0, at)? {
                Some(end) => {
                    s.caps[0] = at;
                    s.caps[1] = end;
                    let pair =
                        |c: &[usize]| (c[0] != NOWHERE && c[1] != NOWHERE).then_some((c[0], c[1]));
                    return Some(Some(s.caps.chunks(2).map(pair).collect()));
                }
                None if sticky => return Some(None),
                None => {}
            }
            s.caps.fill(NOWHERE);
            at += match self.unicode && at < text.len() {
                true => text.point_at(at).1,
                false => 1,
            };
        }
        Some(None)
    }
}

impl Search<'_> {
    fn ahead(&self, at: usize) -> Option<(u32, usize)> {
        if at >= self.text.len() {
            return None;
        }
        if self.p.unicode {
            let (c, len) = self.text.point_at(at);
            return Some((c, at + len));
        }
        Some((u32::from(self.text.at(at)), at + 1))
    }

    fn behind(&self, at: usize) -> Option<(u32, usize)> {
        let last = at.checked_sub(1)?;
        if self.p.unicode && last > 0 {
            let (c, len) = self.text.point_at(last - 1);
            if len == 2 {
                return Some((c, last - 1));
            }
        }
        Some((u32::from(self.text.at(last)), last))
    }

    fn step(&self, at: usize, back: bool) -> Option<(u32, usize)> {
        if back {
            self.behind(at)
        } else {
            self.ahead(at)
        }
    }

    fn in_set(&self, set: u32, c: u32) -> bool {
        let set = &self.p.sets[set as usize];
        let has = |c: u32| {
            let after = set.ranges.partition_point(|r| r.0 <= c);
            after > 0 && set.ranges[after - 1].1 >= c
        };
        let mut is = has(c);
        if !is && self.p.ignore {
            let up = fold(c);
            is = has(up) || {
                let low = char::from_u32(up).and_then(|c| c.to_lowercase().next());
                low.is_some_and(|l| has(l as u32))
            };
        }
        is != set.not
    }

    fn same(&self, a: u32, b: u32) -> bool {
        a == b || (self.p.ignore && fold(a) == fold(b))
    }

    /// Whether the one step at `op` takes the character `c`.
    fn takes(&self, op: &Op, c: u32) -> bool {
        match op {
            Op::Char(want) => self.same(*want, c),
            Op::Any(_) => self.p.dots || !is_line_end(c),
            Op::Set(set, _) => self.in_set(*set, c),
            _ => false,
        }
    }

    fn word_at(&self, at: usize) -> bool {
        let is = |c: Option<(u32, usize)>| c.is_some_and(|c| is_word(c.0));
        is(self.behind(at)) != is(self.ahead(at))
    }

    fn save(&mut self, n: u32, at: usize) {
        self.undo.push(Undo::Cap(n, self.caps[n as usize]));
        self.caps[n as usize] = at;
    }

    /// Where a match from `at` ends; the outer `None` when it took too long.
    fn go(&mut self, pc: u32, at: usize) -> Option<Option<usize>> {
        let floor = self.undo.len();
        let (mut pc, mut at) = (pc, at);
        loop {
            self.steps += 1;
            if self.steps > MOST_STEPS {
                return None;
            }
            let fine = match self.p.ops[pc as usize] {
                Op::Char(want) => match self.ahead(at) {
                    Some((c, next)) if self.same(want, c) => {
                        at = next;
                        true
                    }
                    _ => false,
                },
                Op::CharBack(want) => match self.behind(at) {
                    Some((c, next)) if self.same(want, c) => {
                        at = next;
                        true
                    }
                    _ => false,
                },
                Op::Any(back) => match self.step(at, back) {
                    Some((c, next)) if self.p.dots || !is_line_end(c) => {
                        at = next;
                        true
                    }
                    _ => false,
                },
                Op::Set(set, back) => match self.step(at, back) {
                    Some((c, next)) if self.in_set(set, c) => {
                        at = next;
                        true
                    }
                    _ => false,
                },
                Op::Start => {
                    at == 0 || (self.p.lines && is_line_end(u32::from(self.text.at(at - 1))))
                }
                Op::End => {
                    at == self.text.len()
                        || (self.p.lines && is_line_end(u32::from(self.text.at(at))))
                }
                Op::Word(is) => self.word_at(at) == is,
                Op::Back(n, back) => {
                    let (a, b) = (self.caps[n as usize * 2], self.caps[n as usize * 2 + 1]);
                    if a == NOWHERE || b == NOWHERE {
                        true
                    } else {
                        let len = b - a;
                        let from = if back {
                            at.checked_sub(len)
                        } else {
                            (at + len <= self.text.len()).then_some(at)
                        };
                        match from {
                            Some(from)
                                if (0..len).all(|i| {
                                    let (x, y) = (self.text.at(a + i), self.text.at(from + i));
                                    self.same(u32::from(x), u32::from(y))
                                }) =>
                            {
                                at = if back { from } else { at + len };
                                true
                            }
                            _ => false,
                        }
                    }
                }
                Op::Fork(a, b) => {
                    self.undo.push(Undo::Way(b, at));
                    pc = a;
                    continue;
                }
                Op::Jump(to) => {
                    pc = to;
                    continue;
                }
                Op::Save(n) => {
                    self.save(n, at);
                    true
                }
                Op::Forget(a, b) => {
                    for n in a * 2..b * 2 {
                        if self.caps[n as usize] != NOWHERE {
                            self.save(n, NOWHERE);
                        }
                    }
                    true
                }
                Op::Mark(m) => {
                    self.undo.push(Undo::Mark(m, self.marks[m as usize]));
                    self.marks[m as usize] = at;
                    true
                }
                Op::Moved(m) => self.marks[m as usize] != at,
                Op::Many(least, most) => {
                    let op = &self.p.ops[pc as usize + 1];
                    let mut count = 0;
                    let mut end = at;
                    let from = self.undo.len();
                    let mut spans = false;
                    while count < most {
                        let Some((c, next)) = self.ahead(end) else {
                            break;
                        };
                        if !self.takes(op, c) {
                            break;
                        }
                        if count >= least {
                            // Each shorter way is kept, the longest to be tried first.
                            match self.undo.last_mut() {
                                Some(Undo::Span(_, _, last)) if spans && next == end + 1 => {
                                    *last = end
                                }
                                _ => {
                                    self.undo.push(Undo::Span(pc + 2, end, end));
                                    spans = true;
                                }
                            }
                        }
                        end = next;
                        count += 1;
                    }
                    self.steps += u64::from(count);
                    if count < least {
                        self.undo.truncate(from);
                        false
                    } else {
                        at = end;
                        pc += 2;
                        continue;
                    }
                }
                Op::Look(end, not) => {
                    let mark = self.undo.len();
                    let found = self.go(pc + 1, at)?;
                    if not {
                        self.back_to(mark);
                    } else if found.is_some() {
                        // What it found stays, but not other ways to find it.
                        let mut kept = mark;
                        for i in mark..self.undo.len() {
                            if !matches!(self.undo[i], Undo::Way(..) | Undo::Span(..)) {
                                self.undo.swap(kept, i);
                                kept += 1;
                            }
                        }
                        self.undo.truncate(kept);
                    }
                    if found.is_some() == not {
                        false
                    } else {
                        pc = end;
                        continue;
                    }
                }
                Op::Done => return Some(Some(at)),
            };
            if fine {
                pc += 1;
                continue;
            }
            // Back to the last place where there was another way.
            loop {
                if self.undo.len() <= floor {
                    return Some(None);
                }
                match self.undo.pop() {
                    Some(Undo::Way(way, from)) => {
                        pc = way;
                        at = from;
                        break;
                    }
                    Some(Undo::Span(way, first, last)) => {
                        pc = way;
                        at = last;
                        if last > first {
                            self.undo.push(Undo::Span(way, first, last - 1));
                        }
                        break;
                    }
                    Some(Undo::Cap(n, was)) => self.caps[n as usize] = was,
                    Some(Undo::Mark(m, was)) => self.marks[m as usize] = was,
                    None => return Some(None),
                }
            }
        }
    }

    fn back_to(&mut self, mark: usize) {
        while self.undo.len() > mark {
            match self.undo.pop() {
                Some(Undo::Cap(n, was)) => self.caps[n as usize] = was,
                Some(Undo::Mark(m, was)) => self.marks[m as usize] = was,
                _ => {}
            }
        }
    }
}
