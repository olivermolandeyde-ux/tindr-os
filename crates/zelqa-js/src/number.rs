// SPDX-License-Identifier: Apache-2.0
//! Numbers as text and back, as JavaScript writes them.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::big::Big;
use super::math;
use super::text::Text;

/// What digits to a base stand for, however many there are.
pub fn from_digits(digits: &str, base: u32) -> f64 {
    let mut whole: u64 = 0;
    let mut small = true;
    for d in digits.chars().filter_map(|c| c.to_digit(base)) {
        match whole
            .checked_mul(u64::from(base))
            .and_then(|w| w.checked_add(u64::from(d)))
        {
            Some(w) => whole = w,
            None => {
                small = false;
                break;
            }
        }
    }
    if small {
        return whole as f64;
    }
    if base == 10 {
        return digits.parse().unwrap_or(f64::NAN);
    }
    let digit =
        |sum: f64, c: char| sum * f64::from(base) + f64::from(c.to_digit(base).unwrap_or(0));
    digits.chars().fold(0.0, digit)
}

/// The digits of a finite number above 0, and where its point is: `0.d…` times ten to
/// that power.
fn digits_of(v: f64) -> (String, i32) {
    let text = format!("{v:e}");
    let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = digits.chars().filter(|c| *c != '.').collect();
    (digits, power.parse::<i32>().unwrap_or(0) + 1)
}

pub fn write(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_string();
    }
    if v == 0.0 {
        return "0".to_string();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let whole = v as i64;
    if whole as f64 == v && whole.unsigned_abs() < 1 << 53 {
        return whole.to_string();
    }
    let sign = if v < 0.0 { "-" } else { "" };
    let (digits, point) = digits_of(v.abs());
    let count = digits.len() as i32;
    if count <= point && point <= 21 {
        return format!("{sign}{digits}{}", "0".repeat((point - count) as usize));
    }
    if 0 < point && point <= 21 {
        let (a, b) = digits.split_at(point as usize);
        return format!("{sign}{a}.{b}");
    }
    if -6 < point && point <= 0 {
        return format!("{sign}0.{}{digits}", "0".repeat(-point as usize));
    }
    let power = point - 1;
    let mark = if power < 0 { '-' } else { '+' };
    let (first, more) = digits.split_at(1);
    let dot = if more.is_empty() { "" } else { "." };
    format!("{sign}{first}{dot}{more}e{mark}{}", power.abs())
}

/// To a base from 2 to 36.
pub fn write_base(v: f64, base: u32) -> String {
    if base == 10 || !v.is_finite() {
        return write(v);
    }
    let digit = |d: u32| char::from_digit(d, base).unwrap_or('0');
    let sign = if v < 0.0 { "-" } else { "" };
    let v = v.abs();
    let mut whole = math::floor(v);
    let mut part = v - whole;
    let mut before = Vec::new();
    let b = f64::from(base);
    while whole >= 1.0 {
        let next = math::floor(whole / b);
        before.push(digit((whole - next * b) as u32));
        whole = next;
    }
    if before.is_empty() {
        before.push('0');
    }
    let mut out: String = before.iter().rev().collect();
    if part > 0.0 {
        out.push('.');
        // As many as tell it from its neighbours.
        let mut near = 0.5 * (f64::from_bits(v.to_bits() + 1) - v);
        near = near.max(f64::from_bits(1));
        loop {
            part *= b;
            near *= b;
            let d = part as u32;
            out.push(digit(d));
            part -= f64::from(d);
            if (part > 0.5 || (part == 0.5 && d & 1 == 1)) && part + near > 1.0 {
                // Rounded up, and what that carries over.
                let mut all: Vec<char> = out.chars().collect();
                while let Some(last) = all.pop() {
                    if last == '.' {
                        // Too rare to be exact about: the whole part has one more.
                        let more = write_base(math::floor(v) + 1.0, base);
                        return format!("{sign}{more}");
                    }
                    let up = last.to_digit(base).unwrap_or(0) + 1;
                    if up < base {
                        all.push(digit(up));
                        break;
                    }
                }
                out = all.into_iter().collect();
                break;
            }
            if part < near {
                break;
            }
        }
    }
    format!("{sign}{out}")
}

/// `v`, which is not below 0, with `places` after the point; halves go up.
fn fixed(v: f64, places: usize) -> String {
    let long = format!("{v:.*}", places + 30);
    let cut = long.len() - 30;
    let up = long.as_bytes()[cut] >= b'5';
    let mut kept: Vec<u8> = long.as_bytes()[..cut].to_vec();
    if kept.last() == Some(&b'.') {
        kept.pop();
    }
    if up {
        let mut at = kept.len();
        loop {
            if at == 0 {
                kept.insert(0, b'1');
                break;
            }
            at -= 1;
            match kept[at] {
                b'.' => {}
                b'9' => kept[at] = b'0',
                _ => {
                    kept[at] += 1;
                    break;
                }
            }
        }
    }
    String::from_utf8(kept).unwrap_or_default()
}

pub fn to_fixed(v: f64, places: usize) -> String {
    if !v.is_finite() || v.abs() >= 1e21 {
        return write(v);
    }
    let text = fixed(v.abs(), places);
    let zero = text.bytes().all(|b| matches!(b, b'0' | b'.'));
    match v < 0.0 && !(zero && v == 0.0) {
        true => format!("-{text}"),
        false => text,
    }
}

/// `count` digits of a number above 0, halves up, and its power of ten.
fn rounded(v: f64, count: usize) -> (String, i32) {
    let long = format!("{v:.*e}", count + 30);
    let (digits, power) = long.split_once('e').unwrap_or((&long, "0"));
    let mut power: i32 = power.parse().unwrap_or(0);
    let mut all: Vec<u8> = digits.bytes().filter(|b| *b != b'.').collect();
    let up = all[count] >= b'5';
    all.truncate(count);
    if up {
        let mut at = count;
        loop {
            if at == 0 {
                all.insert(0, b'1');
                all.pop();
                power += 1;
                break;
            }
            at -= 1;
            if all[at] == b'9' {
                all[at] = b'0';
            } else {
                all[at] += 1;
                break;
            }
        }
    }
    (String::from_utf8(all).unwrap_or_default(), power)
}

fn with_power(sign: &str, digits: &str, power: i32) -> String {
    let (first, more) = digits.split_at(1);
    let dot = if more.is_empty() { "" } else { "." };
    let mark = if power < 0 { '-' } else { '+' };
    format!("{sign}{first}{dot}{more}e{mark}{}", power.abs())
}

pub fn to_exponential(v: f64, places: Option<usize>) -> String {
    if !v.is_finite() {
        return write(v);
    }
    let sign = if v < 0.0 { "-" } else { "" };
    if v == 0.0 {
        return with_power(sign, &"0".repeat(places.unwrap_or(0) + 1), 0);
    }
    match places {
        Some(places) => {
            let (digits, power) = rounded(v.abs(), places + 1);
            with_power(sign, &digits, power)
        }
        None => {
            let (digits, point) = digits_of(v.abs());
            with_power(sign, &digits, point - 1)
        }
    }
}

pub fn to_precision(v: f64, count: usize) -> String {
    if !v.is_finite() {
        return write(v);
    }
    let sign = if v < 0.0 { "-" } else { "" };
    let (digits, power) = match v == 0.0 {
        true => ("0".repeat(count), 0),
        false => rounded(v.abs(), count),
    };
    if power < -6 || power >= count as i32 {
        return with_power(sign, &digits, power);
    }
    if power == count as i32 - 1 {
        return format!("{sign}{digits}");
    }
    if power >= 0 {
        let (a, b) = digits.split_at(power as usize + 1);
        return format!("{sign}{a}.{b}");
    }
    format!("{sign}0.{}{digits}", "0".repeat((-power - 1) as usize))
}

fn is_blank(u: u16) -> bool {
    char::from_u32(u32::from(u))
        .is_some_and(|c| super::lex::is_space(c) || super::lex::is_line_end(c))
}

/// Without the blanks around it.
pub fn trim(text: &Text, start: bool, end: bool) -> Text {
    let (mut from, mut to) = (0, text.len());
    while start && from < to && is_blank(text.at(from)) {
        from += 1;
    }
    while end && from < to && is_blank(text.at(to - 1)) {
        to -= 1;
    }
    text.part(from, to)
}

/// What a text is as a number.
pub fn read(text: &Text) -> f64 {
    let text = trim(text, true, true);
    let Some(text) = text.ascii() else {
        return f64::NAN;
    };
    if text.is_empty() {
        return 0.0;
    }
    if let Some(base) = base_of(text) {
        let digits = &text[2..];
        if digits.is_empty() || !digits.chars().all(|c| c.is_digit(base)) {
            return f64::NAN;
        }
        return from_digits(digits, base);
    }
    match text.trim_start_matches(['+', '-']) {
        "Infinity" if text.len() <= 9 => {
            return if text.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        _ => {}
    }
    // Rust knows words for numbers that JavaScript does not.
    if !text
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'))
    {
        return f64::NAN;
    }
    text.parse().unwrap_or(f64::NAN)
}

fn base_of(text: &str) -> Option<u32> {
    match text.as_bytes() {
        [b'0', b'x' | b'X', ..] => Some(16),
        [b'0', b'o' | b'O', ..] => Some(8),
        [b'0', b'b' | b'B', ..] => Some(2),
        _ => None,
    }
}

/// `parseFloat`
pub fn read_start(text: &Text) -> f64 {
    let text = trim(text, true, false).read();
    let bytes = text.as_bytes();
    let signed = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    if text[signed..].starts_with("Infinity") {
        return if text.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let run = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let whole = run(signed);
    let mut end = whole;
    let mut any = whole > signed;
    if bytes.get(whole) == Some(&b'.') {
        let after = run(whole + 1);
        if after > whole + 1 || any {
            any |= after > whole + 1;
            end = after;
        }
    }
    if !any {
        return f64::NAN;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let after = run(from);
        if after > from {
            end = after;
        }
    }
    text[..end].parse().unwrap_or(f64::NAN)
}

/// `parseInt`
pub fn read_whole(text: &Text, base: i32) -> f64 {
    let text = trim(text, true, false).read();
    let mut rest = text.as_str();
    let mut sign = 1.0;
    if let Some(r) = rest.strip_prefix('-') {
        (sign, rest) = (-1.0, r);
    } else if let Some(r) = rest.strip_prefix('+') {
        rest = r;
    }
    let mut base = base;
    if (base == 0 || base == 16) && base_of(rest) == Some(16) {
        rest = &rest[2..];
        base = 16;
    }
    if base == 0 {
        base = 10;
    }
    if !(2..=36).contains(&base) {
        return f64::NAN;
    }
    let base = base as u32;
    let end = rest.find(|c: char| !c.is_digit(base)).unwrap_or(rest.len());
    if end == 0 {
        return f64::NAN;
    }
    sign * from_digits(&rest[..end], base)
}

pub fn big_from(text: &str) -> Option<Rc<Big>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Rc::new(Big::default()));
    }
    let big = match base_of(text) {
        // No sign stands after `0x`.
        Some(_) if text[2..].starts_with(['-', '+']) => None,
        Some(base) => Big::read(&text[2..], base),
        None => Big::read(text, 10),
    };
    big.map(Rc::new)
}
