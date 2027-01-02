// SPDX-License-Identifier: Apache-2.0
//! `Intl`, and what is written as a country writes it. The work is done by `intl.js`, which
//! is read the first time a page asks for any of it; `intl.bin` has what the Unicode locale
//! data says of each language, and the clocks of the world.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

use zelqa_woff::brotli::unpack;

use super::value::{Args, HIDDEN, Res, Value};
use super::vm::Vm;

const SOURCE: &str = include_str!("intl.js");
const PACKED: &[u8] = include_bytes!("intl.bin");
/// More than any one thing in there is, unpacked.
const MOST: usize = 1024 * 1024;

/// What is packed by this name.
fn packed(name: &str) -> Option<String> {
    let end = PACKED.windows(2).position(|w| w == b"\n\n")?;
    let index = core::str::from_utf8(&PACKED[..end]).ok()?;
    let mut at = end + 2;
    for line in index.lines() {
        let mut words = line.rsplitn(3, ' ');
        let size: usize = words.next()?.parse().ok()?;
        words.next()?;
        if words.next()? == name {
            let text = unpack(PACKED.get(at..at + size)?, MOST).ok()?;
            return String::from_utf8(text).ok();
        }
        at += size;
    }
    None
}

// What an order is asked to heed, as `intl.js` says it.
const NORTH: u32 = 1;
const EAST: u32 = 2;
const COUNTS: u32 = 4;
const SKIPS: u32 = 32;
const UPPER: u32 = 64;

/// The signs that are neither letters nor numbers, in their order.
const SIGNS: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// The marks on letters, in their order.
const MARKS: [u32; 14] = [
    0x301, 0x300, 0x306, 0x302, 0x30c, 0x30a, 0x308, 0x30b, 0x303, 0x307, 0x338, 0x327, 0x328,
    0x304,
];

fn rank(mark: u32) -> u32 {
    let at = MARKS.iter().position(|m| *m == mark);
    at.map_or(0x100 + (mark & 0xff), |at| at as u32 + 1)
}

/// Where a letter stands: its place, the mark on it, and whether it is a large one.
type Place = (u32, u32, bool);

/// The small letter that stands at a place, if it is a plain one with no mark.
fn at_least(place: Place) -> char {
    let letter = place.0.checked_sub(3000).and_then(char::from_u32);
    letter.filter(|_| place.1 == 0).unwrap_or(' ')
}

fn put(c: char, flags: u32, out: &mut Vec<Place>) {
    let low = c.to_lowercase().next().unwrap_or(c);
    let upper = c != low;
    let last = 3000 + 'z' as u32;
    let at = match (flags & 3, low) {
        (NORTH, 'æ') | (EAST, 'ä') => Some((1, 0)),
        (NORTH, 'ä') => Some((1, 1)),
        (NORTH, 'ø') => Some((2, 0)),
        (NORTH, 'ö') => Some((2, 1)),
        (NORTH, 'å') => Some((3, 0)),
        (EAST, 'å') => Some((0, 1)),
        (EAST, 'æ') => Some((1, 1)),
        (EAST, 'ö') => Some((2, 0)),
        (EAST, 'ø') => Some((2, 1)),
        _ => None,
    };
    if let Some((after, mark)) = at {
        // Between `z` and the rest, which are far over them.
        return out.push((last + after * 2 + u32::from(after == 0), mark, upper));
    }
    let letters: &[char] = match low {
        'æ' => &['a', 'e'],
        'œ' => &['o', 'e'],
        'ß' => &['s', 's'],
        'þ' => &['t', 'h'],
        _ => &[],
    };
    if !letters.is_empty() {
        return out.extend(letters.iter().map(|l| (3000 + *l as u32, 0x202, upper)));
    }
    let (base, mark) = match low {
        'ø' => ('o', rank(0x338)),
        'đ' => ('d', 0x200),
        'ł' => ('l', 0x200),
        'ð' => ('d', 0x201),
        'ı' => ('i', 1),
        _ => {
            let (mut base, mut marks) = (low, 0);
            while let Some((letter, mark)) = super::lib_text::parted(base) {
                // The one nearest the letter is the last that is found, and counts first.
                marks += rank(mark) << (if marks == 0 { 0 } else { 10 });
                base = letter;
            }
            (base, marks)
        }
    };
    if (0x300..0x370).contains(&(base as u32)) {
        // A mark by itself belongs to the letter before it.
        match out.last_mut() {
            // `a` and a ring are the letter with one.
            Some(last) => match super::lib_text::joined(at_least(*last), base) {
                Some(whole) => {
                    let large = last.2;
                    out.pop();
                    put(whole, flags, out);
                    if let Some(last) = out.last_mut() {
                        last.2 = large;
                    }
                }
                None => last.1 = last.1 * 0x400 + rank(base as u32),
            },
            None => out.push((0, rank(base as u32), false)),
        }
        return;
    }
    let sign = SIGNS.find(base);
    let class = match base {
        c if c.is_whitespace() => 0,
        _ if sign.is_some() => 500 + sign.unwrap_or(0) as u32,
        c if c.is_ascii_digit() => 2000 + c as u32,
        c if c.is_ascii_alphabetic() => 3000 + c as u32,
        c if c.is_alphabetic() => 10_000 + c as u32,
        c => (1000 + c as u32).min(1999),
    };
    if flags & SKIPS == 0 || class >= 2000 {
        out.push((class, mark, upper));
    }
}

fn places(text: &str, flags: u32) -> Vec<Place> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if flags & COUNTS != 0 && c.is_ascii_digit() {
            // A number as one thing: the longer is the greater.
            let end = rest.find(|c: char| !c.is_ascii_digit());
            let (number, after) = rest.split_at(end.unwrap_or(rest.len()));
            let digits = number.trim_start_matches('0');
            out.push((2100 + digits.len().min(800) as u32, 0, false));
            out.extend(digits.bytes().map(|d| (2000 + u32::from(d), 0, false)));
            rest = after;
            continue;
        }
        put(c, flags, &mut out);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Which of two texts stands first in a list.
pub fn order(a: &str, b: &str, flags: u32) -> f64 {
    let (x, y) = (places(a, flags), places(b, flags));
    let by = |f: fn(&Place) -> u32| x.iter().map(f).cmp(y.iter().map(f));
    let level = flags >> 3 & 3;
    let mut found = by(|p| p.0);
    if found == Ordering::Equal && matches!(level, 0 | 2) {
        found = by(|p| p.1);
    }
    if found == Ordering::Equal && matches!(level, 0 | 3) {
        found = by(|p| u32::from(p.2));
        if flags & UPPER != 0 {
            found = found.reverse();
        }
    }
    f64::from(found as i8)
}

/// What `intl.js` gives back: `Intl`, and the functions that write numbers and dates.
fn made(vm: &mut Vm) -> Res {
    if let Some(at) = vm.intl {
        return Ok(vm.held[at as usize].clone());
    }
    let all = [
        vm.own("words", 1, |vm, a| {
            let name = vm.arg(a, 0);
            let name = vm.to_string(&name)?;
            Ok(match packed(&name) {
                Some(text) => vm.text(&text),
                None => Value::Undef,
            })
        }),
        vm.own("zones", 0, |vm, _| {
            let text = packed("#").unwrap_or_default();
            Ok(vm.text(&text))
        }),
        vm.own("now", 0, |vm, _| {
            Ok(Value::Num(super::math::trunc(vm.host.now())))
        }),
        vm.own("ahead", 1, |vm, a| {
            let t = vm.arg(a, 0);
            Ok(Value::Num(super::lib_date::ahead(vm.to_num(&t)?)))
        }),
        vm.own("order", 3, |vm, a| {
            let (x, y, how) = (vm.arg(a, 0), vm.arg(a, 1), vm.arg(a, 2));
            let (x, y) = (vm.to_string(&x)?, vm.to_string(&y)?);
            let how = vm.to_i32(&how)? as u32;
            Ok(Value::Num(order(&x, &y, how)))
        }),
    ]
    .map(Value::Obj);
    for v in &all {
        vm.keep(v);
    }
    let maker = vm.run_script(SOURCE, "zelqa:intl")?;
    let made = vm.call(&maker, &Value::Undef, &all)?;
    vm.intl = Some(vm.hold(made.clone()));
    Ok(made)
}

/// Asks one of the functions of `intl.js`.
fn ask(vm: &mut Vm, what: &str, args: &[Value]) -> Res {
    let all = made(vm)?;
    let key = vm.key(what);
    let f = vm.get(&all, key)?;
    vm.call(&f, &Value::Undef, args)
}

/// A number as it is written by what `toLocaleString` is told: `(locale, how)`.
pub fn number(vm: &mut Vm, v: Value, a: Args) -> Res {
    let (locale, how) = (vm.arg(a, 0), vm.arg(a, 1));
    ask(vm, "number", &[v, locale, how])
}

/// The same for a date, where `kind` is what must be in it: `any`, `date` or `time`.
pub fn date(vm: &mut Vm, t: f64, a: Args, kind: &str) -> Res {
    let (locale, how) = (vm.arg(a, 0), vm.arg(a, 1));
    let usual = vm.text(if kind == "any" { "all" } else { kind });
    let kind = vm.text(kind);
    ask(vm, "date", &[Value::Num(t), locale, how, kind, usual])
}

/// Which text stands first, by what `localeCompare` is told after the other one.
pub fn compare(vm: &mut Vm, x: &str, y: &str, a: Args) -> Res {
    let (locale, how) = (vm.arg(a, 1), vm.arg(a, 2));
    if let (Value::Undef, Value::Undef) = (&locale, &how) {
        return Ok(Value::Num(order(x, y, NORTH)));
    }
    let (x, y) = (vm.text(x), vm.text(y));
    ask(vm, "compare", &[x, y, locale, how])
}

pub fn set_up(vm: &mut Vm) {
    let key = vm.key("Intl");
    let get = vm.own("get Intl", 0, |vm, _| {
        let all = made(vm)?;
        let key = vm.key("Intl");
        let intl = vm.get(&all, key)?;
        vm.define(vm.global, key, intl.clone(), HIDDEN);
        Ok(intl)
    });
    let set = vm.own("set Intl", 1, |vm, a| {
        let (key, v) = (vm.key("Intl"), vm.arg(a, 0));
        vm.define(vm.global, key, v, HIDDEN);
        Ok(Value::Undef)
    });
    let pair = Value::Pair(Rc::new((Value::Obj(get), Value::Obj(set))));
    vm.define(vm.global, key, pair, HIDDEN);
}
