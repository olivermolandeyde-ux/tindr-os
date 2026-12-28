// SPDX-License-Identifier: Apache-2.0
//! The values of a style sheet: lengths with their sums, colours, and names a page has
//! given values itself.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use super::sheet::split_top;

/// To the nearest whole pixel.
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
    }
}

#[derive(Debug, Clone)]
enum Value {
    Number(f32),
    Length(Len),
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
            (Some(a), b) => {
                let len = |v: Value| match v {
                    Value::Length(l) => l,
                    Value::Number(n) => Len::px(n),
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
            b"ch" => px(v * units.em * 0.62),
            b"ex" => px(v * units.em / 2.0),
            b"lh" => px(v * units.em * 1.4),
            b"rlh" => px(v * units.rem * 1.4),
            b"pt" => px(v * 4.0 / 3.0),
            b"pc" => px(v * 16.0),
            b"in" => px(v * 96.0),
            b"cm" => px(v * 96.0 / 2.54),
            b"mm" => px(v * 9.6 / 2.54),
            _ => return None,
        };
        return Some((value, &rest[end..]));
    }
    // A function, or only parentheses.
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
            Value::Number(n) => Len::px(n),
        });
        each.collect()
    };
    let name = text[..open].trim().to_ascii_lowercase();
    let value = match name.as_str() {
        "" | "calc" | "-webkit-calc" => sum(inner, units, depth + 1)?,
        "min" | "max" | "clamp" => {
            let parts = parts()?;
            let all_numbers = parts.iter().all(|p| matches!(p, Value::Number(_)));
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
                len => Value::Length(len),
            }
        }
        // Room for the edges of a telephone: there are none here.
        "env" => Value::Length(match split_top(inner, ',').get(1) {
            Some(or) => return Some((sum(or, units, depth + 1)?, rest)),
            None => Len::ZERO,
        }),
        "fit-content" => Value::Length(lens(parts()?).pop()?),
        _ => return None,
    };
    Some((value, rest))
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

/// Reads a colour. `current` is the one of the words.
pub fn ink(text: &str, current: Ink) -> Option<Ink> {
    let text = text.trim();
    if text.len() > 256 {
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
    let inner = inner.strip_suffix(')')?;
    if name == "color-mix" {
        let parts = split_top(inner, ',');
        let one = |part: &str| -> Option<(Ink, Option<f32>)> {
            let words = split_top(part, ' ');
            let share = words.iter().find_map(|w| number(w).filter(|n| n.1 == "%"));
            let name = words.iter().find(|w| number(w).is_none())?;
            Some((ink(name, current)?, share.map(|s| s.0 / 100.0)))
        };
        let ((a, first), (b, second)) = (one(parts.get(1)?)?, one(parts.get(2)?)?);
        let part = second.or(first.map(|f| 1.0 - f)).unwrap_or(0.5);
        // What has no colour lends none.
        return Some(match (a.a, b.a) {
            (_, 0) => a.faded(1.0 - part),
            (0, _) => b.faded(part),
            _ => a.toward(b, part),
        });
    }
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
