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
    /// One more round of what is to come a number of times, or on past it.
    Turn(u32),
    /// Counts a round, and leaves it if it took nothing and was not needed.
    Turned(u32),
    /// Counts the rounds of it from none.
    Afresh(u32),
    /// What follows up to the step given, and whether it must not match.
    Look(u32, bool),
    /// As many of one set as there are, without marks: `[a-z]*` and the like.
    Many(u32, u32),
    Done,
}

/// What comes a number of times, when that is too much to be written out.
#[derive(Debug, Clone, Copy)]
struct Turns {
    least: u32,
    most: u32,
    greedy: bool,
    /// Where the count is, with where the round began after it.
    mark: u32,
    end: u32,
}

/// So many steps a pattern may be written out in for being there several times.
const MOST_WRITTEN: usize = 64;

#[derive(Debug)]
pub struct Program {
    pub source: Text,
    pub flags: Text,
    ops: Vec<Op>,
    sets: Vec<Set>,
    turns: Vec<Turns>,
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
    /// The flag `v`: sets may hold sets, and words.
    mixed: bool,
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

/// Which letters have each property; `assets/unicode/build.cjs` says how it is laid out.
static PROPS: &[u8] = include_bytes!("../../../assets/unicode/props.bin");

/// The next number in a row of them, which is then shorter.
fn next_number(rest: &mut &[u8]) -> Option<u32> {
    let (mut n, mut by) = (0u32, 0);
    loop {
        let (&first, more) = rest.split_first()?;
        *rest = more;
        n |= u32::from(first & 127).checked_shl(by)?;
        by += 7;
        if first < 128 {
            return Some(n);
        }
    }
}

/// Characters by a property of Unicode.
fn property(name: &str) -> Option<Vec<(u32, u32)>> {
    let wanted = match name.split_once('=') {
        Some(("Script" | "sc", script)) => alloc::format!("s:{script}"),
        Some(("Script_Extensions" | "scx", script)) => alloc::format!("x:{script}"),
        Some(("General_Category" | "gc", name)) => alloc::format!("g:{name}"),
        Some(_) => return None,
        None if name.contains(':') => return None,
        None => name.to_string(),
    };
    let category = alloc::format!("g:{wanted}");
    let mut rest = PROPS;
    while !rest.is_empty() {
        let long = next_number(&mut rest)? as usize;
        let (names, more) = rest.split_at_checked(long)?;
        rest = more;
        let names = core::str::from_utf8(names).ok()?;
        // A category may be called by its name alone.
        let is = names.split('|').any(|n| n == wanted || n == category);
        let count = next_number(&mut rest)?;
        let mut out = Vec::with_capacity(if is { count as usize } else { 0 });
        let mut end = 0;
        for _ in 0..count {
            let from = end + next_number(&mut rest)?;
            let to = from + next_number(&mut rest)?;
            end = to + 1;
            if is {
                out.push((from, to));
            }
        }
        if is {
            return Some(out);
        }
    }
    None
}

/// What stands for more than one letter at a time, by the names such properties have:
/// built up as emoji are, so that some which are not in common use are taken too.
fn property_of_words(name: &str) -> Option<Node> {
    let set = |name: &str| {
        Node::Set(Set {
            ranges: property(name).unwrap_or_default(),
            not: false,
        })
    };
    let one = |c: char| Node::Char(c as u32);
    let maybe = |node: Node| Node::Repeat(Box::new(node), 0, 1, true, (0, 0));
    let many = |node: Node, least: u32| Node::Repeat(Box::new(node), least, u32::MAX, true, (0, 0));
    let keycap = || {
        let ranges = Vec::from([(35, 35), (42, 42), (48, 57)]);
        let first = Node::Set(Set { ranges, not: false });
        Node::All(Vec::from([first, one('\u{fe0f}'), one('\u{20e3}')]))
    };
    let flag = || {
        Node::All(Vec::from([
            set("Regional_Indicator"),
            set("Regional_Indicator"),
        ]))
    };
    let toned = || {
        Node::All(Vec::from([
            set("Emoji_Modifier_Base"),
            set("Emoji_Modifier"),
        ]))
    };
    let shown = || {
        let plain = Node::All(Vec::from([set("Extended_Pictographic"), one('\u{fe0f}')]));
        Node::Either(Vec::from([toned(), plain, set("Emoji_Presentation")]))
    };
    let tagged = || {
        let tags = Node::Set(Set {
            ranges: Vec::from([(0xe0020, 0xe007e)]),
            not: false,
        });
        Node::All(Vec::from([
            one('\u{1f3f4}'),
            many(tags, 1),
            one('\u{e007f}'),
        ]))
    };
    let joined = |least: u32| {
        let part = || {
            let more = Node::Either(Vec::from([set("Emoji_Modifier"), one('\u{fe0f}')]));
            Node::All(Vec::from([set("Extended_Pictographic"), maybe(more)]))
        };
        let next = Node::All(Vec::from([one('\u{200d}'), part()]));
        Node::All(Vec::from([part(), many(next, least)]))
    };
    Some(match name {
        "Basic_Emoji" => shown(),
        "Emoji_Keycap_Sequence" => keycap(),
        "RGI_Modifier_Sequence" | "RGI_Emoji_Modifier_Sequence" => toned(),
        "RGI_Flag_Sequence" | "RGI_Emoji_Flag_Sequence" => flag(),
        "RGI_Emoji_Tag_Sequence" => tagged(),
        "RGI_Emoji_ZWJ_Sequence" => joined(1),
        "RGI_Emoji" => Node::Either(Vec::from([keycap(), flag(), tagged(), joined(1), shown()])),
        _ => return None,
    })
}

/// Two sets in one, in order and without gaps that are none.
fn tidy(mut ranges: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (a, b) in ranges {
        match merged.last_mut() {
            Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

/// What is in both.
fn in_both(a: &[(u32, u32)], b: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    while let (Some(x), Some(y)) = (a.get(i), b.get(j)) {
        let (from, to) = (x.0.max(y.0), x.1.min(y.1));
        if from <= to {
            out.push((from, to));
        }
        if x.1 < y.1 { i += 1 } else { j += 1 }
    }
    out
}

/// A set that may hold whole words beside single letters, as those of the flag `v` do.
#[derive(Default)]
struct Mixed {
    ranges: Vec<(u32, u32)>,
    words: Vec<Vec<u32>>,
    /// Ones too many to be written out.
    more: Vec<Node>,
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
        if c == 'p' && self.mixed && self.starts("{") {
            let name = self.text[self.at + 1..].iter();
            let name = name.map_while(|&c| char::from_u32(c).filter(|c| *c != '}'));
            let name: String = name.collect();
            if let Some(node) = property_of_words(&name) {
                self.at += name.chars().count() + 2;
                return Ok(Node::Group(None, Box::new(node)));
            }
        }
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

    /// What is between `[` and `]` with the flag `v`.
    fn mixed_set(&mut self) -> Read<Node> {
        let not = self.eat('^');
        let all = self.mixed_inside()?;
        let ranges = tidy(all.ranges);
        if not {
            if !all.words.is_empty() || !all.more.is_empty() {
                return Err("Negated character class may contain strings".to_string());
            }
            return Ok(Node::Set(Set { ranges, not: true }));
        }
        let single = Node::Set(Set { ranges, not: false });
        if all.words.is_empty() && all.more.is_empty() {
            return Ok(single);
        }
        // The longest first.
        let mut words = all.words;
        words.sort_by_key(|w| core::cmp::Reverse(w.len()));
        words.dedup();
        let (long, none): (Vec<_>, Vec<_>) = words.into_iter().partition(|w| !w.is_empty());
        let mut ways: Vec<Node> = all.more;
        ways.extend(
            long.into_iter()
                .map(|w| Node::All(w.into_iter().map(Node::Char).collect())),
        );
        ways.push(single);
        ways.extend(none.first().map(|_| Node::Empty));
        Ok(Node::Group(None, Box::new(Node::Either(ways))))
    }

    /// One after the other of what is in such a set, up to its end.
    fn mixed_inside(&mut self) -> Read<Mixed> {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err("Regular expression too large".to_string());
        }
        let mut all = Mixed::default();
        let mut first = true;
        loop {
            if self.peek().is_none() {
                return Err("Unterminated character class".to_string());
            }
            if self.eat(']') {
                break;
            }
            let less = !first && self.starts("--");
            if less || (!first && self.starts("&&")) {
                self.at += 2;
                let other = self.mixed_one()?.0;
                let ranges = tidy(core::mem::take(&mut all.ranges));
                let theirs = tidy(other.ranges);
                if less {
                    all.ranges = in_both(&ranges, &all_but(&theirs));
                    all.words.retain(|w| !other.words.contains(w));
                } else {
                    all.ranges = in_both(&ranges, &theirs);
                    all.words.retain(|w| other.words.contains(w));
                }
                continue;
            }
            first = false;
            let (one, single) = self.mixed_one()?;
            if let Some(from) = single
                && self.peek() == Some('-')
                && !self.starts("--")
            {
                self.at += 1;
                let Some(to) = self.mixed_one()?.1 else {
                    return Err("Invalid character class".to_string());
                };
                if to < from {
                    return Err("Range out of order in character class".to_string());
                }
                all.ranges.push((from, to));
                continue;
            }
            all.ranges.extend(one.ranges);
            all.words.extend(one.words);
            all.more.extend(one.more);
        }
        self.depth -= 1;
        Ok(all)
    }

    /// One thing in such a set, and the letter it is when it is one.
    fn mixed_one(&mut self) -> Read<(Mixed, Option<u32>)> {
        let bad = || "Invalid character in character class".to_string();
        let mut out = Mixed::default();
        let c = *self.text.get(self.at).ok_or_else(bad)?;
        self.at += 1;
        match char::from_u32(c) {
            Some('[') => {
                let not = self.eat('^');
                out = self.mixed_inside()?;
                if not {
                    if !out.words.is_empty() || !out.more.is_empty() {
                        return Err("Negated character class may contain strings".to_string());
                    }
                    out.ranges = all_but(&out.ranges);
                }
                return Ok((out, None));
            }
            Some('(' | ')' | '{' | '}' | '/' | '-' | '|') => return Err(bad()),
            Some('\\') => {}
            _ => {
                out.ranges.push((c, c));
                return Ok((out, Some(c)));
            }
        }
        let c = self.peek().ok_or_else(bad)?;
        self.at += 1;
        if c == 'q' && self.eat('{') {
            let mut word = Vec::new();
            loop {
                let c = self.peek().ok_or_else(bad)?;
                if c == '|' || c == '}' {
                    self.at += 1;
                    let word = core::mem::take(&mut word);
                    match word[..] {
                        [one] => out.ranges.push((one, one)),
                        _ => out.words.push(word),
                    }
                    if c == '}' {
                        return Ok((out, None));
                    }
                } else if c == '\\' {
                    self.at += 1;
                    word.push(self.char_escape()?);
                } else {
                    word.push(self.text[self.at]);
                    self.at += 1;
                }
            }
        }
        if c == 'p' && self.starts("{") {
            let name: String = self.text[self.at + 1..]
                .iter()
                .map_while(|&c| char::from_u32(c).filter(|c| *c != '}'))
                .collect();
            if let Some(node) = property_of_words(&name) {
                self.at += name.chars().count() + 2;
                out.more.push(node);
                return Ok((out, None));
            }
        }
        if let Some(class) = self.class(c)? {
            out.ranges = class;
            return Ok((out, None));
        }
        let one = match c {
            'b' => 8,
            // Signs that mean something in such a set, and may be written so.
            '&' | '-' | '!' | '#' | '%' | ',' | ':' | ';' | '<' | '=' | '>' | '@' | '`' | '~' => {
                c as u32
            }
            _ => {
                self.at -= 1;
                self.char_escape()?
            }
        };
        out.ranges.push((one, one));
        Ok((out, Some(one)))
    }

    fn set(&mut self) -> Read<Node> {
        if self.mixed {
            return self.mixed_set();
        }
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
        let ranges = tidy(ranges);
        Ok(Node::Set(Set { ranges, not }))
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
    turns: Vec<Turns>,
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
        // One round is made first, to see how long it is.
        let count = if most == u32::MAX { least } else { most };
        if count > 1 {
            let (from, marks, turns) = (self.ops.len(), self.marks, self.turns.len());
            let at = turns as u32;
            self.turns.push(Turns {
                least,
                most,
                greedy,
                mark: marks as u32,
                end: 0,
            });
            self.marks += 2;
            self.put(Op::Afresh(at))?;
            let top = self.put(Op::Turn(at))? as u32;
            self.put(Op::Mark(marks as u32 + 1))?;
            once(self)?;
            if (self.ops.len() - from).saturating_mul(count as usize) > MOST_WRITTEN {
                self.put(Op::Turned(at))?;
                self.put(Op::Jump(top))?;
                self.turns[turns].end = self.ops.len() as u32;
                return Ok(());
            }
            self.ops.truncate(from);
            self.turns.truncate(turns);
            self.marks = marks;
        }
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
        mixed: has('v'),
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
        turns: Vec::new(),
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
        turns: maker.turns,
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
                Op::Afresh(n) => {
                    let m = self.p.turns[n as usize].mark;
                    self.undo.push(Undo::Mark(m, self.marks[m as usize]));
                    self.marks[m as usize] = 0;
                    true
                }
                Op::Turn(n) => {
                    let turns = self.p.turns[n as usize];
                    let count = self.marks[turns.mark as usize] as u32;
                    if count >= turns.most {
                        pc = turns.end;
                        continue;
                    }
                    if count >= turns.least {
                        let (now, then) = match turns.greedy {
                            true => (pc + 1, turns.end),
                            false => (turns.end, pc + 1),
                        };
                        self.undo.push(Undo::Way(then, at));
                        pc = now;
                        continue;
                    }
                    true
                }
                Op::Turned(n) => {
                    let turns = self.p.turns[n as usize];
                    let m = turns.mark;
                    let count = self.marks[m as usize];
                    self.undo.push(Undo::Mark(m, count));
                    self.marks[m as usize] = count + 1;
                    count < turns.least as usize || self.marks[m as usize + 1] != at
                }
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

/// Whether all of `text` is as `pattern` says, as a field of a form asks; so is all when the
/// pattern cannot be read.
pub fn is_all(text: &str, pattern: &str) -> bool {
    let whole = Text::from(alloc::format!("^(?:{pattern})$"));
    match program(&whole, &Text::from("v")) {
        // One that takes too long to find out is let through.
        Ok(program) => program
            .find(&Text::from(text), 0, false)
            .is_none_or(|found| found.is_some()),
        Err(_) => true,
    }
}
