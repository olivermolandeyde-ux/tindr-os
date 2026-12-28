// SPDX-License-Identifier: Apache-2.0
//! The values of a style sheet: lengths with their sums, colours, and names a page has
//! given values itself.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::reckon;
use super::sheet::split_top;

/// To the nearest whole pixel.
/// So many parts to a pixel are boxes laid out in.
pub const PARTS: i32 = 64;

/// This many pixels in the parts boxes are laid out in.
pub fn in_parts(px: f32) -> i32 {
    (px * PARTS as f32) as i32
}

/// The nearest whole pixel to so many parts.
pub fn nearest(parts: i32) -> i32 {
    parts.saturating_add(PARTS / 2).div_euclid(PARTS)
}

pub fn round(v: f32) -> i32 {
    // The bounds keep sums of them far from the end of the numbers.
    let v = v.clamp(-1.0e6, 1.0e6);
    (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32
}

/// The whole number at or under it.
pub fn floor(v: f32) -> i32 {
    let v = v.clamp(-1.0e9, 1.0e9);
    let whole = v as i32;
    whole - i32::from(whole as f32 > v)
}

/// To the nearest whole number, however large it is.
pub fn whole(v: f32) -> i32 {
    let v = v.clamp(-1.0e9, 1.0e9);
    (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32
}

/// What the units of a length stand for.
#[derive(Debug, Clone, Copy)]
pub struct Units {
    pub em: f32,
    pub rem: f32,
    pub wide: f32,
    pub high: f32,
    /// The width that `cqw` counts by.
    pub held: f32,
    /// How wide a zero is and how high a line, where that has been asked.
    pub zero: f32,
    pub line: f32,
}

/// A length: pixels and hundredths of what it is measured against, or the least or the
/// most of several.
#[derive(Debug, Clone, PartialEq)]
pub enum Len {
    Auto,
    Sum(f32, f32),
    Least(Box<[Len]>),
    Most(Box<[Len]>),
    /// As wide as its content wants, or as narrow as it can be.
    MaxContent,
    MinContent,
}

/// The most one length is, in parts of a pixel.
const MOST: i32 = 1 << 26;

impl Len {
    pub const ZERO: Len = Len::Sum(0.0, 0.0);

    pub fn px(v: f32) -> Len {
        Len::Sum(v, 0.0)
    }

    pub fn is_auto(&self) -> bool {
        *self == Len::Auto
    }

    /// Whether it depends on what it is measured against.
    pub fn is_share(&self) -> bool {
        match self {
            Len::Sum(_, share) => *share != 0.0,
            Len::Least(all) | Len::Most(all) => all.iter().any(Len::is_share),
            _ => false,
        }
    }

    pub fn exact(&self, whole: f32) -> f32 {
        match self {
            Len::Sum(px, share) => px + share * whole / 100.0,
            Len::Least(all) => all.iter().map(|l| l.exact(whole)).fold(f32::MAX, f32::min),
            Len::Most(all) => all.iter().map(|l| l.exact(whole)).fold(f32::MIN, f32::max),
            _ => 0.0,
        }
    }

    /// In pixels, measured against `whole`. What is `auto` is 0.
    pub fn of(&self, whole: i32) -> i32 {
        round(self.exact(whole as f32))
    }

    /// As [`Self::of`]; `None` for what has no size of its own, also a share of nothing.
    pub fn size(&self, whole: Option<i32>) -> Option<i32> {
        if matches!(self, Len::Auto | Len::MaxContent | Len::MinContent) {
            return None;
        }
        match whole {
            Some(whole) => Some(self.of(whole)),
            None => (!self.is_share()).then(|| self.of(0)),
        }
    }

    /// As [`Self::of`], but both in the parts of a pixel boxes are laid out in.
    pub fn part(&self, whole: i32) -> i32 {
        let all = |all: &[Len]| all.iter().map(|l| l.part(whole)).collect::<Vec<_>>();
        match self {
            // Never more than the shares together: what is left of a part is left out.
            Len::Sum(px, share) => {
                let own = f64::from(*px) * f64::from(PARTS);
                let share = f64::from(*share) * f64::from(whole) / 100.0;
                // So much nearer than a number of 32 bits says it.
                let sum = own + share;
                let near = if sum < 0.0 { -0.002 } else { 0.002 };
                // Nothing is further away than sums of it can be told.
                ((sum + near) as i32).clamp(-MOST, MOST)
            }
            Len::Least(of) => all(of).into_iter().min().unwrap_or(0),
            Len::Most(of) => all(of).into_iter().max().unwrap_or(0),
            _ => 0,
        }
    }

    /// As [`Self::size`], in parts of a pixel.
    pub fn parts(&self, whole: Option<i32>) -> Option<i32> {
        if matches!(self, Len::Auto | Len::MaxContent | Len::MinContent) {
            return None;
        }
        match whole {
            Some(whole) => Some(self.part(whole)),
            None => (!self.is_share()).then(|| self.part(0)),
        }
    }

    fn times(self, by: f32) -> Len {
        match self {
            Len::Sum(px, share) => Len::Sum(px * by, share * by),
            Len::Least(all) if by >= 0.0 => Len::Least(scaled(all, by)),
            Len::Most(all) if by >= 0.0 => Len::Most(scaled(all, by)),
            Len::Least(all) => Len::Most(scaled(all, by)),
            Len::Most(all) => Len::Least(scaled(all, by)),
            other => other,
        }
    }

    fn plus(self, other: Len) -> Len {
        match (self, other) {
            (Len::Sum(a, b), Len::Sum(c, d)) => Len::Sum(a + c, b + d),
            // Added to each of them.
            (Len::Least(all), one @ Len::Sum(..)) | (one @ Len::Sum(..), Len::Least(all)) => {
                Len::Least(added(all, &one))
            }
            (Len::Most(all), one @ Len::Sum(..)) | (one @ Len::Sum(..), Len::Most(all)) => {
                Len::Most(added(all, &one))
            }
            (a, _) => a,
        }
    }
}

fn scaled(all: Box<[Len]>, by: f32) -> Box<[Len]> {
    all.into_vec().into_iter().map(|l| l.times(by)).collect()
}

fn added(all: Box<[Len]>, one: &Len) -> Box<[Len]> {
    all.into_vec()
        .into_iter()
        .map(|l| l.plus(one.clone()))
        .collect()
}

/// A number and what stands after it.
pub fn number(text: &str) -> Option<(f32, &str)> {
    let bytes = text.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let mut digits = false;
    let mut dot = false;
    while let Some(&b) = bytes.get(end) {
        match b {
            b'0'..=b'9' => digits = true,
            b'.' if !dot => dot = true,
            // `1e3`, but not `1em`.
            b'e' | b'E'
                if digits
                    && bytes.get(end + 1).is_some_and(|n| {
                        n.is_ascii_digit()
                            || (*n == b'-' && bytes.get(end + 2).is_some_and(u8::is_ascii_digit))
                    }) =>
            {
                end += 1;
            }
            _ => break,
        }
        end += 1;
    }
    if !digits {
        return None;
    }
    let value: f32 = text[..end].parse().ok()?;
    value.is_finite().then_some((value, &text[end..]))
}

/// A length, or a number without a unit where `bare` lets it be one of pixels.
pub fn length(text: &str, units: &Units) -> Option<Len> {
    let text = text.trim();
    if text.len() > 512 {
        return None;
    }
    match text {
        "auto" => return Some(Len::Auto),
        "max-content" => return Some(Len::MaxContent),
        "min-content" => return Some(Len::MinContent),
        _ => {}
    }
    match sum(text, units, 0)? {
        Value::Length(len) => Some(len),
        Value::Number(v) => (v == 0.0).then_some(Len::ZERO),
        Value::Angle(_) | Value::Time(_) => None,
    }
}

#[derive(Debug, Clone)]
enum Value {
    Number(f32),
    Length(Len),
    /// In degrees, and in seconds.
    Angle(f32),
    Time(f32),
}

/// The value with every calculation in it that waits for no size done, so that those who
/// read it meet plain numbers. `None` when there is none.
pub(super) fn reckoned(text: &str, units: &Units) -> Option<String> {
    const SOME: [&str; 24] = [
        "calc",
        "min",
        "max",
        "clamp",
        "round",
        "mod",
        "rem",
        "abs",
        "sign",
        "sin",
        "cos",
        "tan",
        "asin",
        "acos",
        "atan",
        "atan2",
        "sqrt",
        "pow",
        "exp",
        "log",
        "hypot",
        "-webkit-calc",
        "-moz-calc",
        "progress",
    ];
    let bytes = text.as_bytes();
    let mut out = String::new();
    let (mut told, mut at) = (0, 0);
    while let Some(open) = text[at..].find('(').map(|n| n + at) {
        let part = |b: &u8| b.is_ascii_alphanumeric() || *b == b'-';
        let name = open - bytes[..open].iter().rev().take_while(|b| part(b)).count();
        at = open + 1;
        if text[name..open].eq_ignore_ascii_case("url") {
            at = text[open..].find(')').map_or(text.len(), |n| open + n);
            continue;
        }
        if !SOME
            .iter()
            .any(|s| s.eq_ignore_ascii_case(&text[name..open]))
        {
            continue;
        }
        let Some((value, rest)) = single(&text[name..], units, 0) else {
            continue;
        };
        let short = |v: f32, unit: &str| Some(format!("{v}{unit}"));
        let made = match value {
            Value::Number(v) => short(v, ""),
            Value::Angle(v) => short(v, "deg"),
            Value::Time(v) => short(v, "s"),
            Value::Length(Len::Sum(px, 0.0)) => short(px, "px"),
            Value::Length(Len::Sum(0.0, share)) => short(share, "%"),
            Value::Length(_) => None,
        };
        at = text.len() - rest.len();
        if let Some(made) = made {
            out.push_str(&text[told..name]);
            out.push_str(&made);
            told = at;
        }
    }
    (told > 0).then(|| out + &text[told..])
}

/// What a sum, a product or a function of lengths comes to.
fn sum(text: &str, units: &Units, depth: usize) -> Option<Value> {
    if depth > 16 {
        return None;
    }
    let mut rest = text.trim();
    let mut total: Option<Value> = None;
    let mut minus = false;
    loop {
        let (value, after) = product(rest, units, depth)?;
        total = Some(match (total, value) {
            (None, v) => v,
            (Some(Value::Number(a)), Value::Number(b)) => {
                Value::Number(if minus { a - b } else { a + b })
            }
            (Some(Value::Angle(a)), Value::Angle(b)) => {
                Value::Angle(if minus { a - b } else { a + b })
            }
            (Some(Value::Time(a)), Value::Time(b)) => {
                Value::Time(if minus { a - b } else { a + b })
            }
            (Some(Value::Angle(_) | Value::Time(_)), _) | (_, Value::Angle(_) | Value::Time(_)) => {
                return None;
            }
            (Some(a), b) => {
                let len = |v: Value| match v {
                    Value::Length(l) => l,
                    Value::Number(n) | Value::Angle(n) | Value::Time(n) => Len::px(n),
                };
                let b = len(b);
                Value::Length(len(a).plus(if minus { b.times(-1.0) } else { b }))
            }
        });
        rest = after.trim_start();
        match rest.as_bytes().first() {
            None => return total,
            Some(b'+') => minus = false,
            Some(b'-') => minus = true,
            _ => return None,
        }
        rest = rest[1..].trim_start();
    }
}

fn product<'a>(text: &'a str, units: &Units, depth: usize) -> Option<(Value, &'a str)> {
    let (mut value, mut rest) = single(text.trim_start(), units, depth)?;
    loop {
        let after = rest.trim_start();
        let sign = match after.as_bytes().first() {
            Some(b @ (b'*' | b'/')) => *b,
            _ => return Some((value, rest)),
        };
        let (next, after) = single(after[1..].trim_start(), units, depth)?;
        rest = after;
        value = match (value, next, sign) {
            (Value::Number(a), Value::Number(b), b'*') => Value::Number(a * b),
            (Value::Length(l), Value::Number(n), b'*')
            | (Value::Number(n), Value::Length(l), b'*') => Value::Length(l.times(n)),
            (Value::Number(a), Value::Number(b), _) if b != 0.0 => Value::Number(a / b),
            (Value::Length(l), Value::Number(n), _) if n != 0.0 => Value::Length(l.times(1.0 / n)),
            (Value::Angle(a), Value::Number(n), b'*')
            | (Value::Number(n), Value::Angle(a), b'*') => Value::Angle(a * n),
            (Value::Angle(a), Value::Number(n), _) if n != 0.0 => Value::Angle(a / n),
            (Value::Time(a), Value::Number(n), b'*') | (Value::Number(n), Value::Time(a), b'*') => {
                Value::Time(a * n)
            }
            (Value::Time(a), Value::Number(n), _) if n != 0.0 => Value::Time(a / n),
            // How many times one goes in the other.
            (Value::Angle(a), Value::Angle(b), b'/') | (Value::Time(a), Value::Time(b), b'/')
                if b != 0.0 =>
            {
                Value::Number(a / b)
            }
            (Value::Length(a), Value::Length(b), b'/')
                if !a.is_share() && !b.is_share() && b.exact(0.0) != 0.0 =>
            {
                Value::Number(a.exact(0.0) / b.exact(0.0))
            }
            _ => return None,
        };
    }
}

fn single<'a>(text: &'a str, units: &Units, depth: usize) -> Option<(Value, &'a str)> {
    if let Some((v, rest)) = number(text) {
        let end = rest
            .find(|c: char| !c.is_ascii_alphabetic() && c != '%')
            .unwrap_or(rest.len());
        let unit = &rest[..end];
        let px = |v: f32| Value::Length(Len::px(v));
        let (small, large) = match units.wide < units.high {
            true => (units.wide, units.high),
            false => (units.high, units.wide),
        };
        let mut lower = [0u8; 8];
        let lower = lower.get_mut(..unit.len())?;
        lower.copy_from_slice(unit.as_bytes());
        lower.make_ascii_lowercase();
        let value = match &*lower {
            b"" => Value::Number(v),
            b"px" => px(v),
            b"%" => Value::Length(Len::Sum(0.0, v)),
            b"em" => px(v * units.em),
            b"rem" => px(v * units.rem),
            b"vw" | b"svw" | b"lvw" | b"dvw" | b"vi" => px(v * units.wide / 100.0),
            b"cqw" | b"cqi" => px(v * units.held / 100.0),
            b"vh" | b"svh" | b"lvh" | b"dvh" | b"cqh" | b"cqb" | b"vb" => {
                px(v * units.high / 100.0)
            }
            b"vmin" | b"cqmin" => px(v * small / 100.0),
            b"vmax" | b"cqmax" => px(v * large / 100.0),
            // As wide as a zero in the letters of the system.
            b"ch" => px(v * units.zero),
            b"ex" => px(v * units.em / 2.0),
            b"lh" => px(v * units.line),
            b"rlh" => px(v * units.rem * 1.4),
            b"pt" => px(v * 4.0 / 3.0),
            b"pc" => px(v * 16.0),
            b"in" => px(v * 96.0),
            b"cm" => px(v * 96.0 / 2.54),
            b"mm" => px(v * 9.6 / 2.54),
            b"q" => px(v * 2.4 / 2.54),
            b"cap" => px(v * units.em * 0.72),
            b"ic" => px(v * units.em),
            b"deg" => Value::Angle(v),
            b"turn" => Value::Angle(v * 360.0),
            b"grad" => Value::Angle(v * 0.9),
            b"rad" => Value::Angle(v * 180.0 / core::f32::consts::PI),
            b"s" => Value::Time(v),
            b"ms" => Value::Time(v / 1000.0),
            _ => return None,
        };
        return Some((value, &rest[end..]));
    }
    // A number that goes by a name.
    let word = text.strip_prefix('-').unwrap_or(text);
    let end = word
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(word.len());
    if !word[end..].starts_with('(') {
        let v = match word[..end].to_ascii_lowercase().as_str() {
            "pi" => core::f32::consts::PI,
            "e" => core::f32::consts::E,
            "infinity" => super::reckon::ENDLESS,
            "nan" => 0.0,
            _ => return single_group(text, units, depth),
        };
        let v = if word.len() < text.len() { -v } else { v };
        return Some((Value::Number(v), &word[end..]));
    }
    single_group(text, units, depth)
}

/// A function, or only parentheses.
fn single_group<'a>(text: &'a str, units: &Units, depth: usize) -> Option<(Value, &'a str)> {
    let open = text.find('(')?;
    let mut nested = 0;
    let close = text.bytes().enumerate().skip(open).find_map(|(i, b)| {
        nested += i32::from(b == b'(') - i32::from(b == b')');
        (nested == 0).then_some(i)
    })?;
    let (inner, rest) = (&text[open + 1..close], &text[close + 1..]);
    let parts = || -> Option<Vec<Value>> {
        let parts = split_top(inner, ',');
        parts
            .into_iter()
            .map(|p| sum(p, units, depth + 1))
            .collect()
    };
    let lens = |parts: Vec<Value>| -> Vec<Len> {
        let each = parts.into_iter().map(|v| match v {
            Value::Length(l) => l,
            Value::Number(n) | Value::Angle(n) | Value::Time(n) => Len::px(n),
        });
        each.collect()
    };
    let name = text[..open].trim().to_ascii_lowercase();
    let value = match name.as_str() {
        "" | "calc" | "-webkit-calc" => sum(inner, units, depth + 1)?,
        "min" | "max" | "clamp" => {
            let parts = parts()?;
            let all_numbers = parts.iter().all(|p| matches!(p, Value::Number(_)));
            let all_angles = parts.iter().all(|p| matches!(p, Value::Angle(_)));
            let all_times = parts.iter().all(|p| matches!(p, Value::Time(_)));
            let made = match (name.as_str(), lens(parts)) {
                (_, all) if all.is_empty() => return None,
                ("min", all) => simple(Len::Least(all.into())),
                ("max", all) => simple(Len::Most(all.into())),
                (_, all) => {
                    let [low, middle, high]: [Len; 3] = all.try_into().ok()?;
                    let upper = simple(Len::Least(Box::new([middle, high])));
                    simple(Len::Most(Box::new([low, upper])))
                }
            };
            match made {
                Len::Sum(v, _) if all_numbers => Value::Number(v),
                Len::Sum(v, _) if all_angles => Value::Angle(v),
                Len::Sum(v, _) if all_times => Value::Time(v),
                len => Value::Length(len),
            }
        }
        // Room for the edges of a telephone: there are none here.
        "env" => Value::Length(match split_top(inner, ',').get(1) {
            Some(or) => return Some((sum(or, units, depth + 1)?, rest)),
            None => Len::ZERO,
        }),
        "fit-content" => Value::Length(lens(parts()?).pop()?),
        "round" => {
            let mut all = split_top(inner, ',');
            let how = all[0].trim().to_ascii_lowercase();
            let named = matches!(how.as_str(), "nearest" | "up" | "down" | "to-zero");
            if named {
                all.remove(0);
            }
            let one = |at: usize| sum(all.get(at)?, units, depth + 1);
            let step = one(1).unwrap_or(Value::Number(1.0));
            alike(one(0)?, step, |a, b| reckon::rounded(&how, a, b))?
        }
        "mod" | "rem" | "atan2" | "hypot" | "pow" | "log" => {
            let mut all = parts()?.into_iter();
            let (a, b) = (all.next()?, all.next());
            match (name.as_str(), b) {
                ("mod", Some(b)) => alike(a, b, |a, b| a - b * reckon::floor(a / b))?,
                ("rem", Some(b)) => alike(a, b, |a, b| a % b)?,
                ("atan2", Some(b)) => match alike(a, b, reckon::angle_of)? {
                    Value::Number(v) | Value::Angle(v) | Value::Time(v) => Value::Angle(v),
                    Value::Length(l) => Value::Angle(l.exact(0.0)),
                },
                ("hypot", Some(b)) => {
                    let first = alike(a, b, |a, b| reckon::root(a * a + b * b))?;
                    all.try_fold(first, |a, b| {
                        alike(a, b, |a, b| reckon::root(a * a + b * b))
                    })?
                }
                ("hypot", None) => a,
                ("pow", Some(b)) => alike(a, b, reckon::power)?,
                ("log", None) => alike(a, Value::Number(1.0), |a, _| reckon::log(a))?,
                ("log", Some(b)) => alike(a, b, |a, b| reckon::log(a) / reckon::log(b))?,
                _ => return None,
            }
        }
        "abs" | "sign" | "sqrt" | "exp" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" => {
            let value = sum(inner, units, depth + 1)?;
            let v = match &value {
                Value::Number(v) | Value::Angle(v) | Value::Time(v) => *v,
                Value::Length(l) if !l.is_share() => l.exact(0.0),
                Value::Length(_) => return None,
            };
            // A plain number is one of radians.
            let turned = || match value {
                Value::Angle(v) => sin_cos(degrees((v, "deg"))),
                _ => sin_cos(degrees((v, "rad"))),
            };
            let side = || reckon::root(1.0 - v * v);
            match name.as_str() {
                "abs" => alike(value, Value::Number(0.0), |a, _| a.abs())?,
                "sign" if v == 0.0 => Value::Number(0.0),
                "sign" => Value::Number(v.signum()),
                "sqrt" => Value::Number(reckon::root(v)),
                "exp" => Value::Number(reckon::exp(v)),
                "sin" => Value::Number(turned().0),
                "cos" => Value::Number(turned().1),
                "tan" => {
                    let (sin, cos) = turned();
                    Value::Number(if cos == 0.0 {
                        reckon::ENDLESS
                    } else {
                        sin / cos
                    })
                }
                "asin" => Value::Angle(reckon::angle_of(v, side())),
                "acos" => Value::Angle(reckon::angle_of(side(), v)),
                _ => Value::Angle(reckon::angle_of(v, 1.0)),
            }
        }
        _ => return None,
    };
    Some((value, rest))
}

/// What `make` makes of two that are alike, as one of the same kind. A plain number goes
/// with all of them.
fn alike(a: Value, b: Value, make: impl Fn(f32, f32) -> f32) -> Option<Value> {
    let plain = |v: &Value| match v {
        Value::Number(v) | Value::Angle(v) | Value::Time(v) => Some(*v),
        Value::Length(l) => (!l.is_share()).then(|| l.exact(0.0)),
    };
    let made = make(plain(&a)?, plain(&b)?);
    if !made.is_finite() {
        return None;
    }
    Some(match (a, b) {
        (Value::Length(_), _) | (_, Value::Length(_)) => Value::Length(Len::px(made)),
        (Value::Angle(_), _) | (_, Value::Angle(_)) => Value::Angle(made),
        (Value::Time(_), _) | (_, Value::Time(_)) => Value::Time(made),
        _ => Value::Number(made),
    })
}

/// One number where nothing in it waits for a size.
fn simple(len: Len) -> Len {
    match len.is_share() {
        true => len,
        false => Len::px(len.exact(0.0)),
    }
}

/// A colour and how much of it covers what is behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ink {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Ink {
    pub const NONE: Ink = Ink::rgba(0, 0, 0, 0);
    pub const BLACK: Ink = Ink::rgba(0, 0, 0, 255);

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Ink { r, g, b, a }
    }

    /// Mixed `part` of the way, of 1, to `other`.
    pub fn toward(self, other: Ink, part: f32) -> Ink {
        let mix = |a: u8, b: u8| round(f32::from(a) + (f32::from(b) - f32::from(a)) * part) as u8;
        Ink::rgba(
            mix(self.r, other.r),
            mix(self.g, other.g),
            mix(self.b, other.b),
            mix(self.a, other.a),
        )
    }

    /// On top of `behind`, which covers all.
    pub fn over(self, behind: Ink) -> Ink {
        let solid = Ink { a: 255, ..self };
        Ink { a: 255, ..behind }.toward(solid, f32::from(self.a) / 255.0)
    }

    pub fn faded(self, by: f32) -> Ink {
        let a = round(f32::from(self.a) * by.clamp(0.0, 1.0)) as u8;
        Ink { a, ..self }
    }
}

/// The colours that have names, as every browser knows them.
const NAMED: &str = "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff \
beige f5f5dc bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a \
burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 cornflowerblue 6495ed \
cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b darkgray a9a9a9 \
darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 \
darkorchid 9932cc darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f \
darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff dimgray 696969 \
dimgrey 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22 fuchsia ff00ff \
gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f \
grey 808080 honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c \
lavender e6e6fa lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 \
lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightgrey d3d3d3 lightpink ffb6c1 \
lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa lightslategray 778899 lightslategrey 778899 \
lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 \
mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db mediumseagreen 3cb371 \
mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585 midnightblue 191970 \
mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 \
olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 \
paleturquoise afeeee palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd \
powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 \
salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb \
slateblue 6a5acd slategray 708090 slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c \
teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white ffffff whitesmoke f5f5f5 \
yellow ffff00 yellowgreen 9acd32 canvas ffffff canvastext 000000 linktext 0000ee buttonface efefef \
buttontext 000000 field ffffff fieldtext 000000 graytext 808080 highlight 3b82f6 highlighttext ffffff";

/// Whether a colour goes by this name.
pub(super) fn is_named(word: &str) -> bool {
    let mut names = NAMED.split_ascii_whitespace().step_by(2);
    let others = [
        "transparent",
        "currentcolor",
        "accentcolor",
        "accentcolortext",
        "activetext",
        "buttonborder",
        "mark",
        "marktext",
        "selecteditem",
        "selecteditemtext",
        "visitedtext",
        "-webkit-link",
        "-webkit-activelink",
        "-webkit-focus-ring-color",
        "activeborder",
        "activecaption",
        "appworkspace",
        "background",
        "buttonhighlight",
        "buttonshadow",
        "captiontext",
        "inactiveborder",
        "inactivecaption",
        "inactivecaptiontext",
        "infobackground",
        "infotext",
        "menu",
        "menutext",
        "scrollbar",
        "threeddarkshadow",
        "threedface",
        "threedhighlight",
        "threedlightshadow",
        "threedshadow",
        "window",
        "windowframe",
        "windowtext",
    ];
    names.any(|n| n.eq_ignore_ascii_case(word))
        || others.iter().any(|n| n.eq_ignore_ascii_case(word))
}

/// Reads a colour. `current` is the one of the words.
pub fn ink(text: &str, current: Ink) -> Option<Ink> {
    let text = text.trim();
    if text.len() > 1024 {
        return None;
    }
    if let Some(hex) = text.strip_prefix('#') {
        return from_hex(hex);
    }
    let lower = text.to_ascii_lowercase();
    match lower.as_str() {
        "transparent" => return Some(Ink::NONE),
        "currentcolor" => return Some(current),
        _ => {}
    }
    let Some((name, inner)) = lower.split_once('(') else {
        let mut words = NAMED.split_ascii_whitespace();
        while let (Some(name), Some(hex)) = (words.next(), words.next()) {
            if name == lower {
                return from_hex(hex);
            }
        }
        return None;
    };
    let inner = inner.strip_suffix(')')?.trim();
    match name {
        "color-mix" => return mixed(inner, current),
        // The page is shown on light paper.
        "light-dark" => return ink(split_top(inner, ',').first()?, current),
        "contrast-color" => {
            let on = ink(inner, current)?;
            let bright = 3 * u32::from(on.r) + 6 * u32::from(on.g) + u32::from(on.b);
            return Some(if bright > 1500 {
                Ink::BLACK
            } else {
                Ink::rgba(255, 255, 255, 255)
            });
        }
        _ => {}
    }
    let made;
    let inner = match inner.strip_prefix("from ") {
        Some(rest) => {
            made = made_from(name, rest, current)?;
            made.as_str()
        }
        None => inner,
    };
    let spaced = inner.replace([',', '/'], " ");
    let mut parts: Vec<(f32, &str)> = Vec::new();
    for word in split_top(&spaced, ' ') {
        parts.push(match word {
            "none" => (0.0, ""),
            // A space of colours, as in `color(srgb 1 0 0)`.
            _ if name == "color" && parts.is_empty() && number(word).is_none() => continue,
            _ => number(word)?,
        });
    }
    let of = |at: usize, whole: f32| {
        let (v, unit): (f32, &str) = parts.get(at).copied()?;
        Some(if unit == "%" { v * whole / 100.0 } else { v })
    };
    let alpha = of(3, 1.0).unwrap_or(1.0).clamp(0.0, 1.0);
    let byte = |v: f32| round(v.clamp(0.0, 255.0)) as u8;
    let (r, g, b) = match name {
        "rgb" | "rgba" => (of(0, 255.0)?, of(1, 255.0)?, of(2, 255.0)?),
        "color" => (
            of(0, 1.0)? * 255.0,
            of(1, 1.0)? * 255.0,
            of(2, 1.0)? * 255.0,
        ),
        "hsl" | "hsla" => {
            let (s, l) = (of(1, 100.0)? / 100.0, of(2, 100.0)? / 100.0);
            hsl(degrees(parts[0]), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
        }
        "hwb" => {
            let (w, b) = (of(1, 100.0)? / 100.0, of(2, 100.0)? / 100.0);
            let over = (w + b).max(1.0);
            let (w, b) = (w / over, b / over);
            let pure = hsl(degrees(*parts.first()?), 1.0, 0.5);
            let one = |v: f32| v * (1.0 - w - b) + w * 255.0;
            (one(pure.0), one(pure.1), one(pure.2))
        }
        "oklch" => {
            let (l, c) = (of(0, 1.0)?, of(1, 0.4)?);
            let (sin, cos) = sin_cos(degrees(*parts.get(2)?));
            oklab(l, c * cos, c * sin)
        }
        "oklab" => (|| Some(oklab(of(0, 1.0)?, of(1, 0.4)?, of(2, 0.4)?)))()?,
        "lab" => (|| Some(cie_lab(of(0, 100.0)?, of(1, 125.0)?, of(2, 125.0)?)))()?,
        "lch" => {
            let (l, c) = (of(0, 100.0)?, of(1, 150.0)?);
            let (sin, cos) = sin_cos(degrees(*parts.get(2)?));
            cie_lab(l, c * cos, c * sin)
        }
        _ => return None,
    };
    Some(Ink::rgba(byte(r), byte(g), byte(b), byte(alpha * 255.0)))
}

/// `color-mix(in oklab, red 20%, blue)`.
fn mixed(inner: &str, current: Ink) -> Option<Ink> {
    let parts = split_top(inner, ',');
    let one = |part: &str| -> Option<(Ink, Option<f32>)> {
        let words = split_top(part, ' ');
        let share = words.iter().find_map(|w| number(w).filter(|n| n.1 == "%"));
        let name = words.iter().find(|w| number(w).is_none())?;
        Some((ink(name, current)?, share.map(|s| s.0 / 100.0)))
    };
    // Where nothing is said of how, it is in Oklab.
    let has_space = parts.first()?.trim_start().starts_with("in ");
    let space = if has_space {
        parts[0].trim()
    } else {
        "in oklab"
    };
    let from = usize::from(has_space);
    let ((a, first), (b, second)) = (one(parts.get(from)?)?, one(parts.get(from + 1)?)?);
    let (first, second) = match (first, second) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        (None, None) => (0.5, 0.5),
    };
    let all = first + second;
    if all <= 0.0 {
        return None;
    }
    // Shares that do not make a whole leave the rest of it clear.
    let fade = |ink: Ink| if all < 1.0 { ink.faded(all) } else { ink };
    let part = second / all;
    // What has no colour lends none.
    Some(fade(match (a.a, b.a) {
        (_, 0) => a.faded(1.0 - part),
        (0, _) => b.faded(part),
        _ if space.contains("lab") || space.contains("lch") => {
            let ((l1, a1, b1), (l2, a2, b2)) = (to_oklab(a), to_oklab(b));
            // Each counts by how much there is of it.
            let (w1, w2) = (f32::from(a.a) * (1.0 - part), f32::from(b.a) * part);
            let whole = w1 + w2;
            let mix = |x: f32, y: f32| (x * w1 + y * w2) / whole;
            let (r, g, b) = oklab(mix(l1, l2), mix(a1, a2), mix(b1, b2));
            let byte = |v: f32| round(v.clamp(0.0, 255.0)) as u8;
            Ink::rgba(byte(r), byte(g), byte(b), byte(whole))
        }
        _ => a.toward(b, part),
    }))
}

/// The light that `v`, of 0 to 255, is on a screen.
fn from_screen(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    match v <= 0.040_45 {
        true => v / 12.92,
        false => reckon::power((v + 0.055) / 1.055, 2.4),
    }
}

fn to_oklab(ink: Ink) -> (f32, f32, f32) {
    let (r, g, b) = (from_screen(ink.r), from_screen(ink.g), from_screen(ink.b));
    let cube_root = |v: f32| {
        if v <= 0.0 {
            0.0
        } else {
            reckon::power(v, 1.0 / 3.0)
        }
    };
    let l = cube_root(0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b);
    let m = cube_root(0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b);
    let s = cube_root(0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b);
    (
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

fn to_cie_lab(ink: Ink) -> (f32, f32, f32) {
    let (r, g, b) = (from_screen(ink.r), from_screen(ink.g), from_screen(ink.b));
    let x = 0.436_074_7 * r + 0.385_064_9 * g + 0.143_080_4 * b;
    let y = 0.222_504_5 * r + 0.716_878_6 * g + 0.060_616_9 * b;
    let z = 0.013_932_2 * r + 0.097_104_5 * g + 0.714_173_3 * b;
    let f = |v: f32| match v > 0.008_856 {
        true => reckon::power(v, 1.0 / 3.0),
        false => (903.3 * v + 16.0) / 116.0,
    };
    let (x, y, z) = (f(x / 0.964_22), f(y), f(z / 0.825_21));
    (116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z))
}

/// Hue in degrees, and how full and how light it is, from 0 to 1.
fn to_hsl(ink: Ink) -> (f32, f32, f32) {
    let all = [ink.r, ink.g, ink.b].map(|v| f32::from(v) / 255.0);
    let (most, least) = (
        all[0].max(all[1]).max(all[2]),
        all[0].min(all[1]).min(all[2]),
    );
    let (light, span) = ((most + least) / 2.0, most - least);
    if span == 0.0 {
        return (0.0, 0.0, light);
    }
    let hue = match most {
        v if v == all[0] => (all[1] - all[2]) / span,
        v if v == all[1] => (all[2] - all[0]) / span + 2.0,
        _ => (all[0] - all[1]) / span + 4.0,
    };
    let full = span / (1.0 - (2.0 * light - 1.0).abs());
    (degrees((hue * 60.0, "deg")), full, light)
}

/// `red calc(l * 0.5) c h / 50%` after `from`, as the plain parts of the colour: each
/// letter stands for what the first colour has of it.
fn made_from(name: &str, rest: &str, current: Ink) -> Option<String> {
    let words = split_top(rest, ' ');
    let from = ink(words.first()?, current)?;
    let round_way = |(l, a, b): (f32, f32, f32)| {
        (
            l,
            reckon::root(a * a + b * b),
            degrees((reckon::angle_of(b, a), "deg")),
        )
    };
    let mut space = "";
    let mut wanted = &words[1..];
    if name == "color" {
        space = wanted.first()?;
        wanted = &wanted[1..];
    }
    let (names, all) = match name {
        "rgb" | "rgba" => (
            ["r", "g", "b"],
            (from.r.into(), from.g.into(), from.b.into()),
        ),
        "color" => {
            let one = |v: u8| f32::from(v) / 255.0;
            (["r", "g", "b"], (one(from.r), one(from.g), one(from.b)))
        }
        "hsl" | "hsla" => {
            let (h, s, l) = to_hsl(from);
            (["h", "s", "l"], (h, s * 100.0, l * 100.0))
        }
        "hwb" => {
            let all = [from.r, from.g, from.b].map(|v| f32::from(v) / 2.55);
            let white = all[0].min(all[1]).min(all[2]);
            let black = 100.0 - all[0].max(all[1]).max(all[2]);
            (["h", "w", "b"], (to_hsl(from).0, white, black))
        }
        "oklab" => (["l", "a", "b"], to_oklab(from)),
        "oklch" => (["l", "c", "h"], round_way(to_oklab(from))),
        "lab" => (["l", "a", "b"], to_cie_lab(from)),
        "lch" => (["l", "c", "h"], round_way(to_cie_lab(from))),
        _ => return None,
    };
    let known = [
        (names[0], all.0),
        (names[1], all.1),
        (names[2], all.2),
        ("alpha", f32::from(from.a) / 255.0),
    ];
    let mut out = String::from(space);
    let mut has_alpha = false;
    for word in wanted {
        if *word == "/" {
            has_alpha = true;
            continue;
        }
        out.push(' ');
        out.push_str(&with_letters(word, &known));
    }
    if !has_alpha {
        out.push_str(&format!(" {}", f32::from(from.a) / 255.0));
    }
    let units = Units {
        em: 16.0,
        rem: 16.0,
        wide: 0.0,
        high: 0.0,
        held: 0.0,
        zero: 8.0,
        line: 20.0,
    };
    Some(reckoned(&out, &units).unwrap_or(out))
}

/// `text` with each of the names in `known` that stands by itself made its number.
fn with_letters(text: &str, known: &[(&str, f32)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let letters = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '%' | '-');
        let end = match c.is_ascii_alphabetic() || c.is_ascii_digit() || c == '.' {
            true => rest.find(|c| !letters(c)).unwrap_or(rest.len()),
            false => c.len_utf8(),
        };
        let word = &rest[..end];
        match known.iter().find(|k| k.0 == word) {
            Some((_, v)) => out.push_str(&v.to_string()),
            None => out.push_str(word),
        }
        rest = &rest[end..];
    }
    out
}

fn from_hex(hex: &str) -> Option<Ink> {
    let mut digits = [0u8; 8];
    if hex.len() > 8 {
        return None;
    }
    for (to, c) in digits.iter_mut().zip(hex.chars()) {
        *to = c.to_digit(16)? as u8;
    }
    let d = digits;
    Some(match hex.len() {
        3 => Ink::rgba(d[0] * 17, d[1] * 17, d[2] * 17, 255),
        4 => Ink::rgba(d[0] * 17, d[1] * 17, d[2] * 17, d[3] * 17),
        6 => Ink::rgba(d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], 255),
        8 => Ink::rgba(
            d[0] * 16 + d[1],
            d[2] * 16 + d[3],
            d[4] * 16 + d[5],
            d[6] * 16 + d[7],
        ),
        _ => return None,
    })
}

fn degrees((v, unit): (f32, &str)) -> f32 {
    let v = match unit {
        "turn" => v * 360.0,
        "rad" => v * 57.295_78,
        "grad" => v * 0.9,
        _ => v,
    };
    let v = v % 360.0;
    if v < 0.0 { v + 360.0 } else { v }
}

fn hsl(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let least = if l < 0.5 { l } else { 1.0 - l };
    let f = |n: f32| {
        let k = (n + h / 30.0) % 12.0;
        let edge = (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0);
        (l - s * least * edge) * 255.0
    };
    (f(0.0), f(8.0), f(4.0))
}

/// Of an angle in degrees from 0 to 360, by the series of the two.
fn sin_cos(degrees: f32) -> (f32, f32) {
    let sin = |d: f32| {
        // Into the quarter around 0, where few terms are enough.
        let d = d % 360.0;
        let d = if d > 180.0 { d - 360.0 } else { d };
        let d = if d > 90.0 {
            180.0 - d
        } else if d < -90.0 {
            -180.0 - d
        } else {
            d
        };
        let x = d / 57.295_78;
        let y = x * x;
        x * (1.0 - y / 6.0 * (1.0 - y / 20.0 * (1.0 - y / 42.0 * (1.0 - y / 72.0))))
    };
    (sin(degrees), sin(degrees + 90.0))
}

/// The number that `v`, of 0 to 1, is on the way to a screen: near its 2.4th root.
fn for_screen(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 {
        return v * 12.92 * 255.0;
    }
    // x = v^(5/12) is where x^12 = v^5; Newton's steps get there from above.
    let goal = v * v * v * v * v;
    let mut x = 1.0f32;
    for _ in 0..60 {
        let (p2, p4) = (x * x, x * x * x * x);
        let p11 = p4 * p4 * p2 * x;
        let next = x - (p11 * x - goal) / (12.0 * p11);
        if (x - next).abs() < 1.0e-6 {
            break;
        }
        x = next;
    }
    (1.055 * x - 0.055) * 255.0
}

/// Björn Ottosson's Oklab, by the numbers of CSS Color 4.
fn oklab(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let cube = |v: f32| v * v * v;
    let l1 = cube(l + 0.396_337_78 * a + 0.215_803_76 * b);
    let m1 = cube(l - 0.105_561_346 * a - 0.063_854_17 * b);
    let s1 = cube(l - 0.089_484_18 * a - 1.291_485_5 * b);
    (
        for_screen(4.076_741_7 * l1 - 3.307_711_6 * m1 + 0.230_969_94 * s1),
        for_screen(-1.268_438 * l1 + 2.609_757_4 * m1 - 0.341_319_4 * s1),
        for_screen(-0.004_196_086_3 * l1 - 0.703_418_6 * m1 + 1.707_614_7 * s1),
    )
}

/// CIE Lab as CSS has it, with the white of daylight at 5000 K, on a screen whose white
/// is that of 6500 K.
fn cie_lab(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l = l.clamp(0.0, 100.0);
    let fy = (l + 16.0) / 116.0;
    let back = |f: f32| {
        let cube = f * f * f;
        match cube > 0.008_856 {
            true => cube,
            false => (116.0 * f - 16.0) / 903.3,
        }
    };
    let x = 0.964_22 * back(fy + a / 500.0);
    let y = match l > 8.0 {
        true => fy * fy * fy,
        false => l / 903.3,
    };
    let z = 0.825_21 * back(fy - b / 200.0);
    (
        for_screen(3.133_856 * x - 1.616_867 * y - 0.490_615 * z),
        for_screen(-0.978_768 * x + 1.916_142 * y + 0.033_454 * z),
        for_screen(0.071_945 * x - 0.228_991 * y + 1.405_243 * z),
    )
}

/// The names a page has given values: `--name`.
pub type Names = BTreeMap<String, String>;

/// `value` with each `var(--name)` made what it stands for. `None` when one stands for
/// nothing and says nothing instead, or when they lead round in a ring.
pub fn filled(value: &str, names: &Names) -> Option<String> {
    let mut out = String::new();
    fill(value, names, 0, &mut 0, &mut out)?;
    Some(out)
}

fn fill(value: &str, names: &Names, depth: u32, steps: &mut u32, out: &mut String) -> Option<()> {
    let mut rest = value;
    while let Some(at) = rest.find("var(") {
        *steps += 1;
        if depth > 24 || *steps > 512 || out.len() > 16_384 {
            return None;
        }
        out.push_str(&rest[..at]);
        let inside = &rest[at + 4..];
        let mut open = 1;
        let close = inside.bytes().enumerate().find_map(|(i, b)| {
            open += i32::from(b == b'(') - i32::from(b == b')');
            (open == 0).then_some(i)
        })?;
        let (name, or) = match inside[..close].split_once(',') {
            Some((name, or)) => (name.trim(), Some(or.trim())),
            None => (inside[..close].trim(), None),
        };
        // What stood beside each other stays apart, as `4px` and `8px` in `var(--a)var(--b)`.
        let joins = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '%' | '.' | '#');
        if out.ends_with(joins) {
            out.push(' ');
        }
        let before = out.len();
        let held = names.get(name);
        if held.is_none_or(|v| fill(v, names, depth + 1, steps, out).is_none()) {
            out.truncate(before);
            fill(or?, names, depth + 1, steps, out)?;
        }
        rest = &inside[close + 1..];
    }
    out.push_str(rest);
    (out.len() <= 16_384).then_some(())
}
