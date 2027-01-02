// SPDX-License-Identifier: Apache-2.0
//! What is wrong with what is written in a field, by what the page asks of it: that it is
//! written at all, that it is an address, no less and no more than so much. Rules ask by
//! `:invalid`, scripts by `validity`, and a form is not sent before nothing is.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::sheet::Live;

/// The attribute, which no page can write, of a field that a script has found a fault with,
/// or whose text is not of the `pattern` it asks for, or that the user has written in and
/// no script since: `c`, `p`, `t`, or some of them.
pub const WRONG: &str = "\u{1}wrong";

pub const MISSING: u16 = 1;
pub const KIND: u16 = 2;
pub const PATTERN: u16 = 4;
pub const SHORT: u16 = 16;
pub const UNDER: u16 = 32;
pub const OVER: u16 = 64;
pub const STEP: u16 = 128;
pub const BAD: u16 = 256;
pub const CUSTOM: u16 = 512;

/// A field as it is now.
#[derive(Clone, Copy)]
pub struct Held<'a> {
    pub live: &'a dyn Live,
    pub at: u32,
    /// What is written in it, or the value of what is chosen.
    pub text: &'a str,
    /// Whether the user has written in it, and no script since.
    pub changed: bool,
    pub custom: bool,
    /// What is written is not of its `pattern`.
    pub odd: bool,
}

impl core::fmt::Debug for Held<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Held({}, {:?})", self.at, self.text)
    }
}

/// One that is left alone: `None`. Else all that is wrong with it, which may be nothing.
pub fn faults(held: &Held<'_>) -> Option<u16> {
    let (live, at) = (held.live, held.at);
    let attr = |name: &str| live.attr(at, name);
    let has = |name: &str| attr(name).is_some();
    let tag = live.tag(at).to_ascii_lowercase();
    let kind = kind_of(live, at);
    if !matches!(tag.as_str(), "input" | "select" | "textarea" | "button")
        || matches!(kind.as_str(), "hidden" | "reset" | "button") && tag != "select"
        || has("readonly") && matches!(tag.as_str(), "input" | "textarea")
        || is_off(live, at)
    {
        return None;
    }
    let mut out = if held.custom { CUSTOM } else { 0 };
    if matches!(kind.as_str(), "submit" | "image") || tag == "button" {
        return Some(out);
    }
    if (has("required") || kind == "radio") && is_missing(held, &kind) {
        out |= MISSING;
    }
    if tag == "select" || held.text.is_empty() {
        return Some(out);
    }
    let text = held.text;
    let plain = ["", "text", "search", "tel", "url", "email", "password"];
    if held.odd && plain.contains(&kind.as_str()) {
        out |= PATTERN;
    }
    let least = attr("minlength").and_then(|v| v.trim().parse::<usize>().ok());
    if held.changed && least.is_some_and(|least| text.encode_utf16().count() < least) {
        out |= SHORT;
    }
    match kind.as_str() {
        "email" => {
            let many = has("multiple");
            let mut all = text.split(',').map(|one| one.trim_matches(' '));
            let fits = if many {
                all.all(is_mail)
            } else {
                is_mail(text)
            };
            out |= if fits { 0 } else { KIND };
        }
        "url" => out |= if is_address(text) { 0 } else { KIND },
        _ => {}
    }
    if let Some((of, usual)) = measured(&kind) {
        let Some(now) = of(text) else {
            return Some(out | BAD);
        };
        let end = |name: &str| attr(name).and_then(|v| of(v.trim()));
        let (from, to) = match kind.as_str() {
            "range" => (end("min").or(Some(0.0)), end("max").or(Some(100.0))),
            _ => (end("min"), end("max")),
        };
        if kind == "time" && from.zip(to).is_some_and(|(a, b)| b < a) {
            // Over midnight.
            if from.is_some_and(|a| now < a) && to.is_some_and(|b| now > b) {
                out |= UNDER | OVER;
            }
        } else {
            out |= if from.is_some_and(|a| now < a) {
                UNDER
            } else {
                0
            };
            out |= if to.is_some_and(|b| now > b) { OVER } else { 0 };
        }
        if step(live, at, &kind, usual).is_some_and(|step| {
            let from = end("min")
                .or_else(|| attr("value").and_then(of))
                // Weeks begin on a Monday, as the first of them did in 1969.
                .unwrap_or(if kind == "week" { -3.0 * DAY } else { 0.0 });
            let steps = (now - from) / step;
            let off = steps - rounded(steps);
            off.abs() > 1e-7 * steps.abs().max(1.0)
        }) {
            out |= STEP;
        }
    }
    Some(out)
}

const DAY: f64 = 86_400_000.0;

/// How far it is from one value to the next, when not all are good.
fn step(live: &dyn Live, at: u32, kind: &str, usual: f64) -> Option<f64> {
    let (one, usual) = match kind {
        "date" | "week" | "month" => (usual, usual),
        "time" | "datetime-local" => (1000.0, usual),
        _ => (1.0, usual),
    };
    match live.attr(at, "step").map(str::trim) {
        Some(any) if any.eq_ignore_ascii_case("any") => None,
        Some(said) => match said.parse::<f64>() {
            Ok(v) if v > 0.0 && v.is_finite() => Some(v * one),
            _ => Some(usual),
        },
        None => Some(usual),
    }
}

fn rounded(v: f64) -> f64 {
    let whole = (v.abs() + 0.5) as u64 as f64;
    if v < 0.0 { -whole } else { whole }
}

pub fn kind_of(live: &dyn Live, at: u32) -> String {
    live.attr(at, "type")
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn is_off(live: &dyn Live, at: u32) -> bool {
    let (mut up, mut from) = (Some(at), at);
    while let Some(one) = up {
        let tag = live.tag(one);
        if tag.eq_ignore_ascii_case("datalist") {
            return true;
        }
        if live.attr(one, "disabled").is_some() {
            if one == at {
                return true;
            }
            // What stands in the name of the group can still be used.
            let first = live.first(one) == Some(from);
            if tag.eq_ignore_ascii_case("fieldset")
                && !(first && live.tag(from).eq_ignore_ascii_case("legend"))
            {
                return true;
            }
        }
        (from, up) = (one, live.parent(one));
    }
    false
}

fn is_missing(held: &Held<'_>, kind: &str) -> bool {
    let (live, at) = (held.live, held.at);
    match kind {
        "checkbox" => !live.ticked(at),
        "radio" => {
            // One of those that go together is enough.
            let name = live.attr(at, "name").unwrap_or("");
            let mut asked = live.attr(at, "required").is_some();
            if name.is_empty() {
                return asked && !live.ticked(at);
            }
            let of = form_of(live, at);
            let mut top = at;
            while let Some(up) = live.parent(top) {
                top = up;
            }
            let mut next = Some(top);
            while let Some(one) = next {
                if live.attr(one, "name") == Some(name)
                    && live.tag(one).eq_ignore_ascii_case("input")
                    && kind_of(live, one) == "radio"
                    && form_of(live, one) == of
                {
                    if live.ticked(one) {
                        return false;
                    }
                    asked |= live.attr(one, "required").is_some();
                }
                next = super::sheet::onward(live, top, one, true);
            }
            asked
        }
        "range" | "color" => false,
        _ => held.text.is_empty(),
    }
}

fn form_of(live: &dyn Live, at: u32) -> Option<u32> {
    let mut up = live.parent(at);
    while let Some(one) = up {
        if live.tag(one).eq_ignore_ascii_case("form") {
            return Some(one);
        }
        up = live.parent(one);
    }
    None
}

fn is_mail(text: &str) -> bool {
    let Some((name, place)) = text.split_once('@') else {
        return false;
    };
    let letter = |c: char| c.is_ascii_alphanumeric() || ".!#$%&'*+/=?^_`{|}~-".contains(c);
    let part = |p: &str| {
        let inner = |c: char| c.is_ascii_alphanumeric() || c == '-';
        !p.is_empty()
            && p.len() < 64
            && p.chars().all(inner)
            && !p.starts_with('-')
            && !p.ends_with('-')
    };
    !name.is_empty() && name.chars().all(letter) && place.split('.').all(part)
}

fn is_address(text: &str) -> bool {
    let Some((scheme, rest)) = text.trim().split_once(':') else {
        return false;
    };
    let letter = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    if !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.chars().all(letter) {
        return false;
    }
    let known = ["http", "https", "ftp", "ws", "wss"];
    if !known.iter().any(|k| scheme.eq_ignore_ascii_case(k)) {
        return true;
    }
    let rest = rest.trim_start_matches(['/', '\\']);
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or("");
    !host.is_empty() && !host.starts_with(':') && !host.contains([' ', '<', '>', '^', '|', '%'])
}

/// How what is written in a field of this kind is measured, and how far it is from one to
/// the next when the page does not say.
type Measure = (fn(&str) -> Option<f64>, f64);

fn measured(kind: &str) -> Option<Measure> {
    Some(match kind {
        "number" | "range" => (number, 1.0),
        "date" => (|t| Some(day(t)? as f64 * DAY), DAY),
        "month" => (
            |t| {
                let (y, m) = t.split_once('-')?;
                let (y, m) = (y.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
                (1..=12)
                    .contains(&m)
                    .then_some(((y - 1970) * 12 + m - 1) as f64)
            },
            1.0,
        ),
        "week" => (
            |t| {
                let (y, w) = t.split_once("-W")?;
                let w = w.parse::<i64>().ok().filter(|w| (1..=53).contains(w))?;
                // The week with the fourth of January is the first.
                let fourth = day(&format!("{y}-01-04"))?;
                let monday = fourth - (fourth + 3).rem_euclid(7);
                Some((monday + 7 * (w - 1)) as f64 * DAY)
            },
            7.0 * DAY,
        ),
        "time" => (clock, 60_000.0),
        "datetime-local" => (
            |t| {
                let (d, c) = t.split_once(['T', ' '])?;
                Some(day(d)? as f64 * DAY + clock(c)?)
            },
            60_000.0,
        ),
        _ => return None,
    })
}

fn number(text: &str) -> Option<f64> {
    let digits = |c: char| c.is_ascii_digit() || "+-.eE".contains(c);
    let fits = text.chars().all(digits) && !text.starts_with('+') && !text.ends_with('.');
    text.parse().ok().filter(|v: &f64| fits && v.is_finite())
}

fn clock(text: &str) -> Option<f64> {
    let mut parts = text.split(':');
    let two = |p: Option<&str>, most: f64| {
        let v = p?.parse::<f64>().ok()?;
        (0.0..most).contains(&v).then_some(v)
    };
    let (h, m) = (two(parts.next(), 24.0)?, two(parts.next(), 60.0)?);
    let s = match parts.next() {
        Some(s) => two(Some(s), 60.0)?,
        None => 0.0,
    };
    Some(rounded(((h * 60.0 + m) * 60.0 + s) * 1000.0))
}

/// The days from the first of January 1970 to one written `2026-12-31`.
fn day(text: &str) -> Option<i64> {
    let all: Vec<&str> = text.split('-').collect();
    let [y, m, d] = all[..] else {
        return None;
    };
    if y.len() < 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d) = (
        y.parse::<i64>().ok()?,
        m.parse::<i64>().ok()?,
        d.parse::<i64>().ok()?,
    );
    let leaps = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let long = match m {
        2 => 28 + i64::from(leaps),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=long).contains(&d) || y < 1 {
        return None;
    }
    // Years begin in March, so that the day that is there some years is the last.
    let y = if m < 3 { y - 1 } else { y };
    let past = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    Some(y * 365 + y / 4 - y / 100 + y / 400 + past - 719_468)
}

/// What to tell the one who writes, about the first thing that is wrong.
pub fn told(held: &Held<'_>, faults: u16) -> String {
    let (live, at) = (held.live, held.at);
    let kind = kind_of(live, at);
    let attr = |name: &str| live.attr(at, name).unwrap_or("").trim();
    if faults & MISSING != 0 {
        return match (live.tag(at).to_ascii_lowercase().as_str(), kind.as_str()) {
            ("select", _) => "Velg noe i lista.",
            (_, "checkbox") => "Kryss av her for å gå videre.",
            (_, "radio") => "Velg ett av alternativene.",
            (_, "file") => "Velg en fil.",
            _ => "Fyll ut dette feltet.",
        }
        .to_string();
    }
    if faults & BAD != 0 {
        return match kind.as_str() {
            "number" => "Skriv et tall.",
            _ => "Skriv en gyldig verdi.",
        }
        .to_string();
    }
    if faults & KIND != 0 {
        return match kind.as_str() {
            "email" => "Skriv en hel e-postadresse, for eksempel navn@eksempel.no.",
            _ => "Skriv en hel nettadresse, for eksempel https://eksempel.no.",
        }
        .to_string();
    }
    if faults & PATTERN != 0 {
        return match attr("title") {
            "" => "Dette er ikke skrevet slik siden ber om.".to_string(),
            title => format!("Skriv det slik siden ber om: {title}"),
        };
    }
    if faults & SHORT != 0 {
        let count = held.text.encode_utf16().count();
        return format!("Skriv minst {} tegn. Nå er det {count}.", attr("minlength"));
    }
    if faults & UNDER != 0 {
        let least = if attr("min").is_empty() {
            "0"
        } else {
            attr("min")
        };
        return format!("Verdien kan ikke være mindre enn {least}.");
    }
    if faults & OVER != 0 {
        let most = if attr("max").is_empty() {
            "100"
        } else {
            attr("max")
        };
        return format!("Verdien kan ikke være større enn {most}.");
    }
    if faults & STEP != 0 {
        return "Denne verdien kan ikke brukes. Velg en av dem i nærheten.".to_string();
    }
    String::new()
}
