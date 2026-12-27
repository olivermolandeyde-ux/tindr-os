// SPDX-License-Identifier: Apache-2.0
//! `String`, `Number` and `BigInt`.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::base::{maker, show, tag};
use super::lib_list::iter;
use super::names::n;
use super::number;
use super::text::Text;
use super::value::{Args, Gives, HIDDEN, IterKind, Key, Kind, Native, Res, Value};
use super::vm::{Err, Vm, sym};

fn this_text(vm: &mut Vm, a: Args) -> Res<Text> {
    match vm.this(a) {
        Value::Str(text) => Ok(text),
        Value::Undef | Value::Null => {
            vm.type_error("String.prototype method called on null or undefined")
        }
        v => vm.to_text(&v),
    }
}

fn text_arg(vm: &mut Vm, a: Args, at: usize) -> Res<Text> {
    let v = vm.arg(a, at);
    vm.to_text(&v)
}

/// A text to look for, which must not be a pattern.
fn plain_arg(vm: &mut Vm, a: Args, name: &str) -> Res<Text> {
    let v = vm.arg(a, 0);
    if super::lib_regex::is_regex(vm, &v)? {
        return vm.type_error(&format!(
            "First argument to String.prototype.{name} must not be a regular expression"
        ));
    }
    vm.to_text(&v)
}

fn string(vm: &mut Vm, a: Args) -> Res {
    let text = match (a.len, vm.arg(a, 0)) {
        (0, _) => Text::empty(),
        (_, Value::Sym(s)) if matches!(vm.new_target, Value::Undef) => Text::from(vm.show_sym(s)),
        (_, v) => vm.to_text(&v)?,
    };
    if let Value::Undef = vm.new_target {
        return Ok(Value::Str(text));
    }
    let proto = vm.new_proto(vm.p.text)?;
    Ok(Value::Obj(vm.make(proto, Kind::Text(text))))
}

/// The places two arguments point at, as `slice` has it.
fn cut(vm: &mut Vm, a: Args, len: usize) -> Res<(usize, usize)> {
    let (from, to) = (vm.arg(a, 0), vm.arg(a, 1));
    Ok((vm.to_place(&from, len, 0)?, vm.to_place(&to, len, len)?))
}

fn changed(text: &Text, f: impl Fn(char, &mut String), ascii: impl Fn(u8) -> u8) -> Text {
    if let super::text::Flat::Bytes(b) = text.flat()
        && b.is_ascii()
    {
        return Text::from_bytes(b.iter().map(|&b| ascii(b)).collect());
    }
    let mut out = String::new();
    let all = text.read();
    all.chars().for_each(|c| f(c, &mut out));
    Text::from(out)
}

pub fn lower(text: &Text) -> Text {
    let ascii = |b: u8| b.to_ascii_lowercase();
    if text.ascii().is_some() {
        return changed(text, |_, _| {}, ascii);
    }
    Text::from(text.read().to_lowercase())
}

pub fn upper(text: &Text) -> Text {
    changed(
        text,
        |c, out| out.extend(c.to_uppercase()),
        |b| b.to_ascii_uppercase(),
    )
}

fn pad(vm: &mut Vm, a: Args, before: bool) -> Res {
    let text = this_text(vm, a)?;
    let len = vm.arg(a, 0);
    let len = vm.to_length(&len)?;
    let with = match vm.arg(a, 1) {
        Value::Undef => Text::from(" "),
        v => vm.to_text(&v)?,
    };
    if len <= text.len() || with.is_empty() {
        return Ok(Value::Str(text));
    }
    if len > super::text::LONGEST {
        return vm.fail(Err::Range, "Invalid string length");
    }
    let more = len - text.len();
    let units = with.units();
    let fill: Vec<u16> = units.iter().copied().cycle().take(more).collect();
    let fill = Text::from_units(fill);
    Ok(Value::Str(match before {
        true => fill.join(&text),
        false => text.join(&fill),
    }))
}

fn repeat(vm: &mut Vm, a: Args) -> Res {
    let text = this_text(vm, a)?;
    let v = vm.arg(a, 0);
    let count = vm.to_whole(&v)?;
    if count < 0.0 || count.is_infinite() {
        return vm.fail(
            Err::Range,
            &format!("Invalid count value: {}", number::write(count)),
        );
    }
    if count * text.len() as f64 > super::text::LONGEST as f64 {
        return vm.fail(Err::Range, "Invalid string length");
    }
    vm.need(text.len() * count as usize)?;
    Ok(Value::Str(match text.flat() {
        super::text::Flat::Bytes(b) => Text::from_bytes(b.repeat(count as usize)),
        super::text::Flat::Units(u) => Text::from_units(u.repeat(count as usize)),
    }))
}

fn split(vm: &mut Vm, a: Args) -> Res {
    let (this, by, most) = (vm.this(a), vm.arg(a, 0), vm.arg(a, 1));
    if let Value::Obj(_) = by
        && let Some(f) = vm.get_method(&by, Key::Sym(sym::SPLIT))?
    {
        return vm.call(&f, &by, &[this, most]);
    }
    let text = this_text(vm, a)?;
    let most = match most {
        Value::Undef => u32::MAX,
        v => vm.to_i32(&v)? as u32,
    } as usize;
    if most == 0 {
        return Ok(vm.list(Vec::new()));
    }
    if let Value::Undef = by {
        return Ok(vm.list(Vec::from([Value::Str(text)])));
    }
    let by = vm.to_text(&by)?;
    let mut all = Vec::new();
    if by.is_empty() {
        for at in 0..text.len().min(most) {
            all.push(Value::Str(Text::from_unit(text.at(at))));
        }
        return Ok(vm.list(all));
    }
    let mut from = 0;
    while let Some(at) = text.find(&by, from) {
        if all.len() >= most {
            break;
        }
        all.push(Value::Str(text.part(from, at)));
        from = at + by.len();
    }
    if all.len() < most {
        all.push(Value::Str(text.part(from, text.len())));
    }
    Ok(vm.list(all))
}

/// What `$1` and its like in `with` stand for. `found` is the match and its groups.
#[allow(clippy::too_many_arguments)]
pub fn fill_in(
    vm: &mut Vm,
    text: &Text,
    at: usize,
    found: &[Option<Text>],
    names: &Value,
    with: &Text,
    out: &mut Vec<u16>,
) -> Res<()> {
    let len = found.first().and_then(|f| f.as_ref()).map_or(0, Text::len);
    let mut i = 0;
    while i < with.len() {
        let u = with.at(i);
        if u != 36 || i + 1 >= with.len() {
            out.push(u);
            i += 1;
            continue;
        }
        let next = with.at(i + 1);
        i += 2;
        match next {
            36 => out.push(36),
            38 => out.extend(text.part(at, at + len).units()),
            96 => out.extend(text.part(0, at).units()),
            39 => out.extend(text.part((at + len).min(text.len()), text.len()).units()),
            48..=57 => {
                let mut group = usize::from(next - 48);
                let mut took = 0;
                if let Some(second @ 48..=57) = with.get(i) {
                    let both = group * 10 + usize::from(second - 48);
                    if both > 0 && both < found.len() {
                        group = both;
                        took = 1;
                    }
                }
                if group == 0 || group >= found.len() {
                    out.extend([36, next]);
                } else {
                    i += took;
                    if let Some(part) = &found[group] {
                        out.extend(part.units());
                    }
                }
            }
            60 if !matches!(names, Value::Undef) => {
                let mut end = i;
                while end < with.len() && with.at(end) != 62 {
                    end += 1;
                }
                if end == with.len() {
                    out.extend([36, 60]);
                    continue;
                }
                let key = vm.text_key(&with.part(i, end));
                match vm.get(names, key)? {
                    Value::Undef => {}
                    v => out.extend(vm.to_text(&v)?.units()),
                }
                i = end + 1;
            }
            other => out.extend([36, other]),
        }
    }
    Ok(())
}

fn replace(vm: &mut Vm, a: Args, all: bool) -> Res {
    let (this, what, with) = (vm.this(a), vm.arg(a, 0), vm.arg(a, 1));
    if let Value::Obj(_) = what {
        if all && super::lib_regex::is_regex(vm, &what)? {
            let flags = vm.get_name(&what, n::flags)?;
            if !vm.to_string(&flags)?.contains('g') {
                return vm.type_error("replaceAll must be called with a global RegExp");
            }
        }
        if let Some(f) = vm.get_method(&what, Key::Sym(sym::REPLACE))? {
            return vm.call(&f, &what, &[this, with]);
        }
    }
    let text = this_text(vm, a)?;
    let what = vm.to_text(&what)?;
    let calls = vm.is_callable(&with);
    let fill = if calls {
        Text::empty()
    } else {
        vm.to_text(&with)?
    };
    let mut out: Vec<u16> = Vec::new();
    let mut from = 0;
    let mut look = 0;
    while let Some(at) = text.find(&what, look) {
        out.extend(text.part(from, at).units());
        if calls {
            let args = [
                Value::Str(what.clone()),
                Value::Num(at as f64),
                Value::Str(text.clone()),
            ];
            let got = vm.call(&with, &Value::Undef, &args)?;
            out.extend(vm.to_text(&got)?.units());
        } else {
            fill_in(
                vm,
                &text,
                at,
                &[Some(what.clone())],
                &Value::Undef,
                &fill,
                &mut out,
            )?;
        }
        from = at + what.len();
        look = from + usize::from(what.is_empty());
        if !all || look > text.len() {
            break;
        }
    }
    if from == 0 && out.is_empty() {
        return Ok(Value::Str(text));
    }
    out.extend(text.part(from, text.len()).units());
    Ok(Value::Str(Text::from_units(out)))
}

/// `match`, `matchAll` and `search`, which a pattern does.
fn by_regex(vm: &mut Vm, a: Args, symbol: u32, flags: &str) -> Res {
    let (this, what) = (vm.this(a), vm.arg(a, 0));
    if let Value::Obj(_) = what
        && let Some(f) = vm.get_method(&what, Key::Sym(symbol))?
    {
        return vm.call(&f, &what, &[this]);
    }
    let text = this_text(vm, a)?;
    let source = match what {
        Value::Undef => Text::from("(?:)"),
        v => vm.to_text(&v)?,
    };
    let regex = super::lib_regex::make(vm, &source, &Text::from(flags))?;
    let f = vm.get(&regex, Key::Sym(symbol))?;
    vm.call(&f, &regex, &[Value::Str(text)])
}

/// Letters with a mark over them as one character or as two, for those that Europe uses.
fn composed(vm: &mut Vm, a: Args) -> Res {
    let text = this_text(vm, a)?;
    let form = match vm.arg(a, 0) {
        Value::Undef => "NFC".to_string(),
        v => vm.to_string(&v)?,
    };
    if !["NFC", "NFD", "NFKC", "NFKD"].contains(&form.as_str()) {
        return vm.fail(
            Err::Range,
            "The normalization form should be one of NFC, NFD, NFKC, NFKD.",
        );
    }
    if text.ascii().is_some() {
        return Ok(Value::Str(text));
    }
    let apart = form.ends_with('D');
    let mut out = String::new();
    for c in text.read().chars() {
        if apart {
            match PAIRS.iter().find(|p| p.0 == c) {
                Some((_, letter, mark)) => out.extend([*letter, *mark]),
                None => out.push(c),
            }
            continue;
        }
        if ('\u{300}'..='\u{36f}').contains(&c)
            && let Some(last) = out.chars().next_back()
            && let Some((whole, ..)) = PAIRS.iter().find(|p| p.1 == last && p.2 == c)
        {
            out.pop();
            out.push(*whole);
            continue;
        }
        out.push(c);
    }
    Ok(vm.text(&out))
}

const PAIRS: &[(char, char, char)] = &[
    ('À', 'A', '\u{300}'),
    ('Á', 'A', '\u{301}'),
    ('Â', 'A', '\u{302}'),
    ('Ã', 'A', '\u{303}'),
    ('Ä', 'A', '\u{308}'),
    ('Å', 'A', '\u{30a}'),
    ('Ç', 'C', '\u{327}'),
    ('È', 'E', '\u{300}'),
    ('É', 'E', '\u{301}'),
    ('Ê', 'E', '\u{302}'),
    ('Ë', 'E', '\u{308}'),
    ('Ì', 'I', '\u{300}'),
    ('Í', 'I', '\u{301}'),
    ('Î', 'I', '\u{302}'),
    ('Ï', 'I', '\u{308}'),
    ('Ñ', 'N', '\u{303}'),
    ('Ò', 'O', '\u{300}'),
    ('Ó', 'O', '\u{301}'),
    ('Ô', 'O', '\u{302}'),
    ('Õ', 'O', '\u{303}'),
    ('Ö', 'O', '\u{308}'),
    ('Ù', 'U', '\u{300}'),
    ('Ú', 'U', '\u{301}'),
    ('Û', 'U', '\u{302}'),
    ('Ü', 'U', '\u{308}'),
    ('Ý', 'Y', '\u{301}'),
    ('à', 'a', '\u{300}'),
    ('á', 'a', '\u{301}'),
    ('â', 'a', '\u{302}'),
    ('ã', 'a', '\u{303}'),
    ('ä', 'a', '\u{308}'),
    ('å', 'a', '\u{30a}'),
    ('ç', 'c', '\u{327}'),
    ('è', 'e', '\u{300}'),
    ('é', 'e', '\u{301}'),
    ('ê', 'e', '\u{302}'),
    ('ë', 'e', '\u{308}'),
    ('ì', 'i', '\u{300}'),
    ('í', 'i', '\u{301}'),
    ('î', 'i', '\u{302}'),
    ('ï', 'i', '\u{308}'),
    ('ñ', 'n', '\u{303}'),
    ('ò', 'o', '\u{300}'),
    ('ó', 'o', '\u{301}'),
    ('ô', 'o', '\u{302}'),
    ('õ', 'o', '\u{303}'),
    ('ö', 'o', '\u{308}'),
    ('ù', 'u', '\u{300}'),
    ('ú', 'u', '\u{301}'),
    ('û', 'u', '\u{302}'),
    ('ü', 'u', '\u{308}'),
    ('ý', 'y', '\u{301}'),
    ('ÿ', 'y', '\u{308}'),
    ('Š', 'S', '\u{30c}'),
    ('š', 's', '\u{30c}'),
    ('Ž', 'Z', '\u{30c}'),
    ('ž', 'z', '\u{30c}'),
    ('Č', 'C', '\u{30c}'),
    ('č', 'c', '\u{30c}'),
    ('ř', 'r', '\u{30c}'),
    ('ě', 'e', '\u{30c}'),
    ('ń', 'n', '\u{301}'),
    ('ś', 's', '\u{301}'),
    ('ź', 'z', '\u{301}'),
    ('ż', 'z', '\u{307}'),
    ('ć', 'c', '\u{301}'),
    ('ą', 'a', '\u{328}'),
    ('ę', 'e', '\u{328}'),
];

/// Where a letter comes when words are put in order, as in Norwegian: signs, digits and
/// letters by themselves; then what marks it has, and then whether it is large.
fn order_of(c: char) -> (u32, u32, bool) {
    let low = c.to_lowercase().next().unwrap_or(c);
    let upper = c != low;
    let last = 3000 + 'z' as u32;
    let (base, mark) = match low {
        'æ' => return (last + 1, 0, upper),
        'ä' => return (last + 1, 1, upper),
        'ø' => return (last + 2, 0, upper),
        'ö' => return (last + 2, 1, upper),
        'å' => return (last + 3, 0, upper),
        c => match PAIRS.iter().find(|p| p.0 == c) {
            Some((_, letter, mark)) => (*letter, *mark as u32),
            None => (c, 0),
        },
    };
    let class = match base {
        c if c.is_whitespace() => 0,
        c if c.is_ascii_digit() => 2000,
        c if c.is_ascii_alphabetic() => 3000,
        c if c.is_alphabetic() => 10_000,
        _ => 1000,
    };
    (class + base as u32, mark, upper)
}

pub fn compare(a: &str, b: &str) -> f64 {
    let key = |s: &str| -> Vec<(u32, u32, bool)> { s.chars().map(order_of).collect() };
    let (a, b) = (key(a), key(b));
    let by = |f: fn(&(u32, u32, bool)) -> u32| a.iter().map(f).cmp(b.iter().map(f));
    let order = by(|k| k.0)
        .then_with(|| by(|k| k.1))
        .then_with(|| by(|k| u32::from(k.2)));
    f64::from(order as i8)
}

fn set_up_strings(vm: &mut Vm) {
    let proto = vm.p.text;
    let f = maker(vm, "String", 1, string, proto);
    vm.method(f, "fromCharCode", 1, |vm, a| {
        let mut units = Vec::with_capacity(a.len);
        for v in vm.args(a, 0) {
            units.push(vm.to_i32(&v)? as u16);
        }
        Ok(Value::Str(Text::from_units(units)))
    });
    vm.method(f, "fromCodePoint", 1, |vm, a| {
        let mut units = Vec::new();
        for v in vm.args(a, 0) {
            let c = vm.to_num(&v)?;
            if !(0.0..=1_114_111.0).contains(&c) || super::math::trunc(c) != c {
                let v = show(vm, &v);
                return vm.fail(Err::Range, &format!("Invalid code point {v}"));
            }
            match char::from_u32(c as u32) {
                Some(c) => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
                None => units.push(c as u16),
            }
        }
        Ok(Value::Str(Text::from_units(units)))
    });
    vm.method(f, "raw", 1, |vm, a| {
        let of = vm.arg(a, 0);
        let raw = vm.get_name(&of, n::raw)?;
        let mut out = Text::empty();
        for at in 0..vm.length_of(&raw)? {
            if at > 0 && at < a.len {
                let more = text_arg(vm, a, at)?;
                out = out.join(&more);
            }
            let part = super::base::item(vm, &raw, at)?;
            out = out.join(&vm.to_text(&part)?);
        }
        Ok(Value::Str(out))
    });
    let methods: &[(&str, u32, Native)] = &[
        ("toString", 0, this_string),
        ("valueOf", 0, this_string),
        ("charAt", 1, |vm, a| {
            let text = this_text(vm, a)?;
            let at = vm.arg(a, 0);
            let at = vm.to_whole(&at)?;
            Ok(Value::Str(match at >= 0.0 && at < text.len() as f64 {
                true => Text::from_unit(text.at(at as usize)),
                false => Text::empty(),
            }))
        }),
        ("charCodeAt", 1, |vm, a| {
            let text = this_text(vm, a)?;
            let at = match vm.arg(a, 0) {
                Value::Num(v) => super::math::trunc(v),
                v => vm.to_whole(&v)?,
            };
            Ok(Value::Num(match at >= 0.0 && at < text.len() as f64 {
                true => f64::from(text.at(at as usize)),
                false if at.is_nan() && !text.is_empty() => f64::from(text.at(0)),
                false => f64::NAN,
            }))
        }),
        ("codePointAt", 1, |vm, a| {
            let text = this_text(vm, a)?;
            let at = vm.arg(a, 0);
            let at = vm.to_whole(&at)?;
            Ok(match at >= 0.0 && at < text.len() as f64 {
                true => Value::Num(f64::from(text.point_at(at as usize).0)),
                false => Value::Undef,
            })
        }),
        ("at", 1, |vm, a| {
            let text = this_text(vm, a)?;
            let at = vm.arg(a, 0);
            let at = vm.to_whole(&at)?;
            let at = if at < 0.0 { at + text.len() as f64 } else { at };
            Ok(match at >= 0.0 && at < text.len() as f64 {
                true => Value::Str(Text::from_unit(text.at(at as usize))),
                false => Value::Undef,
            })
        }),
        ("indexOf", 1, |vm, a| {
            let (text, what) = (this_text(vm, a)?, text_arg(vm, a, 0)?);
            let from = vm.arg(a, 1);
            let from = vm.to_whole(&from)?.clamp(0.0, text.len() as f64) as usize;
            Ok(Value::Num(
                text.find(&what, from).map_or(-1.0, |at| at as f64),
            ))
        }),
        ("lastIndexOf", 1, |vm, a| {
            let (text, what) = (this_text(vm, a)?, text_arg(vm, a, 0)?);
            let from = vm.arg(a, 1);
            let from = vm.to_num(&from)?;
            let from = if from.is_nan() {
                usize::MAX
            } else {
                from.max(0.0) as usize
            };
            Ok(Value::Num(
                text.rfind(&what, from).map_or(-1.0, |at| at as f64),
            ))
        }),
        ("includes", 1, |vm, a| {
            let (text, what) = (this_text(vm, a)?, plain_arg(vm, a, "includes")?);
            let from = vm.arg(a, 1);
            let from = vm.to_whole(&from)?.clamp(0.0, text.len() as f64) as usize;
            Ok(Value::Bool(text.find(&what, from).is_some()))
        }),
        ("startsWith", 1, |vm, a| {
            let (text, what) = (this_text(vm, a)?, plain_arg(vm, a, "startsWith")?);
            let from = vm.arg(a, 1);
            let from = vm.to_whole(&from)?.clamp(0.0, text.len() as f64) as usize;
            let end = from + what.len();
            Ok(Value::Bool(
                end <= text.len() && text.part(from, end) == what,
            ))
        }),
        ("endsWith", 1, |vm, a| {
            let (text, what) = (this_text(vm, a)?, plain_arg(vm, a, "endsWith")?);
            let end = match vm.arg(a, 1) {
                Value::Undef => text.len(),
                v => vm.to_whole(&v)?.clamp(0.0, text.len() as f64) as usize,
            };
            Ok(Value::Bool(
                what.len() <= end && text.part(end - what.len(), end) == what,
            ))
        }),
        ("slice", 2, |vm, a| {
            let text = this_text(vm, a)?;
            let (from, to) = cut(vm, a, text.len())?;
            Ok(Value::Str(text.part(from, to)))
        }),
        ("substring", 2, |vm, a| {
            let text = this_text(vm, a)?;
            let len = text.len() as f64;
            let (from, to) = (vm.arg(a, 0), vm.arg(a, 1));
            let from = vm.to_whole(&from)?.clamp(0.0, len) as usize;
            let to = match to {
                Value::Undef => text.len(),
                v => vm.to_whole(&v)?.clamp(0.0, len) as usize,
            };
            Ok(Value::Str(text.part(from.min(to), from.max(to))))
        }),
        ("substr", 2, |vm, a| {
            let text = this_text(vm, a)?;
            let (from, count) = (vm.arg(a, 0), vm.arg(a, 1));
            let from = vm.to_place(&from, text.len(), 0)?;
            let left = (text.len() - from) as f64;
            let count = match count {
                Value::Undef => left,
                v => vm.to_whole(&v)?.clamp(0.0, left),
            };
            Ok(Value::Str(text.part(from, from + count as usize)))
        }),
        ("toLowerCase", 0, |vm, a| {
            Ok(Value::Str(lower(&this_text(vm, a)?)))
        }),
        ("toUpperCase", 0, |vm, a| {
            Ok(Value::Str(upper(&this_text(vm, a)?)))
        }),
        ("toLocaleLowerCase", 0, |vm, a| {
            Ok(Value::Str(lower(&this_text(vm, a)?)))
        }),
        ("toLocaleUpperCase", 0, |vm, a| {
            Ok(Value::Str(upper(&this_text(vm, a)?)))
        }),
        ("trim", 0, |vm, a| {
            Ok(Value::Str(number::trim(&this_text(vm, a)?, true, true)))
        }),
        ("trimStart", 0, |vm, a| {
            Ok(Value::Str(number::trim(&this_text(vm, a)?, true, false)))
        }),
        ("trimEnd", 0, |vm, a| {
            Ok(Value::Str(number::trim(&this_text(vm, a)?, false, true)))
        }),
        ("padStart", 2, |vm, a| pad(vm, a, true)),
        ("padEnd", 2, |vm, a| pad(vm, a, false)),
        ("repeat", 1, repeat),
        ("concat", 1, |vm, a| {
            let mut text = this_text(vm, a)?;
            for at in 0..a.len {
                let more = text_arg(vm, a, at)?;
                if let Value::Str(all) = vm.join_texts(&text, &more)? {
                    text = all;
                }
            }
            Ok(Value::Str(text))
        }),
        ("split", 2, split),
        ("replace", 2, |vm, a| replace(vm, a, false)),
        ("replaceAll", 2, |vm, a| replace(vm, a, true)),
        ("match", 1, |vm, a| by_regex(vm, a, sym::MATCH, "")),
        ("matchAll", 1, |vm, a| by_regex(vm, a, sym::MATCH_ALL, "g")),
        ("search", 1, |vm, a| by_regex(vm, a, sym::SEARCH, "")),
        ("localeCompare", 1, |vm, a| {
            let (text, other) = (this_text(vm, a)?, text_arg(vm, a, 0)?);
            Ok(Value::Num(compare(&text.read(), &other.read())))
        }),
        ("normalize", 0, composed),
        ("isWellFormed", 0, |vm, a| {
            let text = this_text(vm, a)?;
            let fine = char::decode_utf16(text.units()).all(|c| c.is_ok());
            Ok(Value::Bool(fine))
        }),
        ("toWellFormed", 0, |vm, a| {
            let text = this_text(vm, a)?;
            Ok(vm.text(&text.read()))
        }),
    ];
    for (name, length, run) in methods {
        vm.method(proto, name, *length, *run);
    }
    for (old, new) in [("trimLeft", "trimStart"), ("trimRight", "trimEnd")] {
        let (old, new) = (vm.key(old), vm.key(new));
        if let Some(slot) = vm.heap.obj(proto).props.get(new) {
            let f = slot.value.clone();
            vm.define(proto, old, f, HIDDEN);
        }
    }
    vm.method_sym(proto, sym::ITERATOR, "[Symbol.iterator]", 0, |vm, a| {
        let text = this_text(vm, a)?;
        Ok(iter(vm, Value::Str(text), IterKind::Text, Gives::Values))
    });
}

fn this_string(vm: &mut Vm, a: Args) -> Res {
    match vm.this(a) {
        v @ Value::Str(_) => return Ok(v),
        Value::Obj(id) => {
            if let Kind::Text(text) = &vm.heap.obj(id).kind {
                return Ok(Value::Str(text.clone()));
            }
        }
        _ => {}
    }
    vm.type_error("String.prototype.toString requires that 'this' be a String")
}

// ----- numbers -----

fn this_num(vm: &mut Vm, a: Args) -> Res<f64> {
    match vm.this(a) {
        Value::Num(v) => return Ok(v),
        Value::Obj(id) => {
            if let Kind::Num(v) = vm.heap.obj(id).kind {
                return Ok(v);
            }
        }
        _ => {}
    }
    vm.type_error("Number.prototype.valueOf requires that 'this' be a Number")
}

fn num(vm: &mut Vm, a: Args) -> Res {
    let v = match (a.len, vm.arg(a, 0)) {
        (0, _) => 0.0,
        (_, v) => match vm.to_numeric(&v)? {
            Value::Big(b) => *b as f64,
            Value::Num(v) => v,
            _ => f64::NAN,
        },
    };
    if let Value::Undef = vm.new_target {
        return Ok(Value::Num(v));
    }
    let proto = vm.new_proto(vm.p.num)?;
    Ok(Value::Obj(vm.make(proto, Kind::Num(v))))
}

/// How many places are asked for, within what may be.
fn places(vm: &mut Vm, a: Args, least: f64, what: &str) -> Res<Option<usize>> {
    let v = vm.arg(a, 0);
    if let Value::Undef = v {
        return Ok(None);
    }
    let count = vm.to_whole(&v)?;
    if !(least..=100.0).contains(&count) {
        return vm.fail(
            Err::Range,
            &format!("{what} argument must be between {least} and 100"),
        );
    }
    Ok(Some(count as usize))
}

/// A number as people of a country write it: `1 234,5` or `1,234.5`.
pub fn in_words_of(v: f64, locale: &str, least: usize, most: usize, groups: bool) -> String {
    if !v.is_finite() {
        return if v.is_nan() {
            "NaN"
        } else if v > 0.0 {
            "∞"
        } else {
            "-∞"
        }
        .to_string();
    }
    let (thousand, point) = match locale.split(['-', '_']).next().unwrap_or("en") {
        "nb" | "no" | "nn" | "sv" | "fi" | "fr" | "ru" | "pl" | "cs" | "uk" => ("\u{a0}", ","),
        "da" | "de" | "es" | "it" | "nl" | "pt" | "tr" | "id" => (".", ","),
        _ => (",", "."),
    };
    let text = number::to_fixed(v.abs(), most);
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let mut part = part.to_string();
    while part.len() > least && part.ends_with('0') {
        part.pop();
    }
    let mut out = String::new();
    let zero = whole == "0" && part.bytes().all(|b| b == b'0');
    if v < 0.0 && !zero {
        out.push_str(if thousand == "\u{a0}" {
            "\u{2212}"
        } else {
            "-"
        });
    }
    let count = whole.len();
    // Spanish and Polish leave four digits as they are.
    let groups = groups && !(count == 4 && matches!(locale.get(..2), Some("es" | "pl" | "pt")));
    for (at, c) in whole.chars().enumerate() {
        if groups && at > 0 && (count - at) % 3 == 0 {
            out.push_str(thousand);
        }
        out.push(c);
    }
    if !part.is_empty() {
        out.push_str(point);
        out.push_str(&part);
    }
    out
}

fn set_up_numbers(vm: &mut Vm) {
    let proto = vm.p.num;
    let f = maker(vm, "Number", 1, num, proto);
    for (name, v) in [
        ("MAX_SAFE_INTEGER", 9_007_199_254_740_991.0),
        ("MIN_SAFE_INTEGER", -9_007_199_254_740_991.0),
        ("MAX_VALUE", f64::MAX),
        ("MIN_VALUE", 5e-324),
        ("EPSILON", f64::EPSILON),
        ("POSITIVE_INFINITY", f64::INFINITY),
        ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ("NaN", f64::NAN),
    ] {
        let key = vm.key(name);
        vm.define(f, key, Value::Num(v), 0);
    }
    fn is(vm: &mut Vm, a: Args, test: fn(f64) -> bool) -> Res {
        Ok(Value::Bool(
            matches!(vm.arg(a, 0), Value::Num(v) if test(v)),
        ))
    }
    vm.method(f, "isNaN", 1, |vm, a| is(vm, a, f64::is_nan));
    vm.method(f, "isFinite", 1, |vm, a| is(vm, a, f64::is_finite));
    vm.method(f, "isInteger", 1, |vm, a| {
        is(vm, a, |v| v.is_finite() && super::math::trunc(v) == v)
    });
    vm.method(f, "isSafeInteger", 1, |vm, a| {
        is(vm, a, |v| {
            super::math::trunc(v) == v && v.abs() <= 9_007_199_254_740_991.0
        })
    });
    let read = vm.own("parseFloat", 1, |vm, a| {
        let text = text_arg(vm, a, 0)?;
        Ok(Value::Num(number::read_start(&text)))
    });
    let whole = vm.own("parseInt", 2, |vm, a| {
        if let (Value::Num(v), 1) = (vm.arg(a, 0), a.len)
            && v.abs() < 1e15
            && super::math::trunc(v) == v
        {
            return Ok(Value::Num(v + 0.0));
        }
        let (text, base) = (text_arg(vm, a, 0)?, vm.arg(a, 1));
        let base = vm.to_i32(&base)?;
        Ok(Value::Num(number::read_whole(&text, base)))
    });
    for (name, id) in [("parseFloat", read), ("parseInt", whole)] {
        let key = vm.key(name);
        vm.define(f, key, Value::Obj(id), HIDDEN);
        vm.define(vm.global, key, Value::Obj(id), HIDDEN);
    }
    vm.method(proto, "toString", 1, |vm, a| {
        let v = this_num(vm, a)?;
        let base = match vm.arg(a, 0) {
            Value::Undef => 10.0,
            b => vm.to_whole(&b)?,
        };
        if !(2.0..=36.0).contains(&base) {
            return vm.fail(Err::Range, "toString() radix must be between 2 and 36");
        }
        Ok(vm.text(&number::write_base(v, base as u32)))
    });
    vm.method(proto, "toLocaleString", 0, |vm, a| {
        let v = this_num(vm, a)?;
        super::lib_date::number_words(vm, v, a)
    });
    vm.method(proto, "valueOf", 0, |vm, a| this_num(vm, a).map(Value::Num));
    vm.method(proto, "toFixed", 1, |vm, a| {
        let v = this_num(vm, a)?;
        let places = places(vm, a, 0.0, "toFixed() digits")?.unwrap_or(0);
        Ok(vm.text(&number::to_fixed(v, places)))
    });
    vm.method(proto, "toPrecision", 1, |vm, a| {
        let v = this_num(vm, a)?;
        let text = match places(vm, a, 1.0, "toPrecision()")? {
            Some(count) => number::to_precision(v, count),
            None => number::write(v),
        };
        Ok(vm.text(&text))
    });
    vm.method(proto, "toExponential", 1, |vm, a| {
        let v = this_num(vm, a)?;
        let places = places(vm, a, 0.0, "toExponential()")?;
        Ok(vm.text(&number::to_exponential(v, places)))
    });
}

fn this_big(vm: &mut Vm, a: Args) -> Res<Rc<i128>> {
    match vm.this(a) {
        Value::Big(b) => return Ok(b),
        Value::Obj(id) => {
            if let Kind::Big(b) = &vm.heap.obj(id).kind {
                return Ok(b.clone());
            }
        }
        _ => {}
    }
    vm.type_error("not a BigInt")
}

fn set_up_bigs(vm: &mut Vm) {
    let proto = vm.p.big;
    let f = maker(
        vm,
        "BigInt",
        1,
        |vm, a| {
            let v = vm.arg(a, 0);
            let v = vm.to_prim(&v, "number")?;
            let big = match &v {
                Value::Big(b) => Some(b.clone()),
                Value::Bool(b) => Some(Rc::new(i128::from(*b))),
                Value::Str(text) => match number::big_from(&text.read()) {
                    Some(b) => Some(b),
                    None => {
                        let text = text.read();
                        return vm.fail(Err::Syntax, &format!("Cannot convert {text} to a BigInt"));
                    }
                },
                Value::Num(v) => {
                    (v.is_finite() && super::math::trunc(*v) == *v).then(|| Rc::new(*v as i128))
                }
                _ => return vm.type_error("Cannot convert value to a BigInt"),
            };
            match big {
                Some(b) => Ok(Value::Big(b)),
                None => vm.fail(
                    Err::Range,
                    "The number cannot be converted to a BigInt because it is not an integer",
                ),
            }
        },
        proto,
    );
    vm.method(f, "asIntN", 2, |vm, a| wrap(vm, a, true));
    vm.method(f, "asUintN", 2, |vm, a| wrap(vm, a, false));
    vm.method(proto, "toString", 0, |vm, a| {
        let b = this_big(vm, a)?;
        let base = match vm.arg(a, 0) {
            Value::Undef => 10,
            v => vm.to_i32(&v)?.clamp(2, 36) as u128,
        };
        let mut left = b.unsigned_abs();
        let mut out: Vec<char> = Vec::new();
        while left > 0 || out.is_empty() {
            out.push(char::from_digit((left % base) as u32, base as u32).unwrap_or('0'));
            left /= base;
        }
        if *b < 0 {
            out.push('-');
        }
        let text: String = out.into_iter().rev().collect();
        Ok(vm.text(&text))
    });
    vm.method(proto, "toLocaleString", 0, |vm, a| {
        let b = this_big(vm, a)?;
        super::lib_date::number_words(vm, *b as f64, a)
    });
    vm.method(proto, "valueOf", 0, |vm, a| this_big(vm, a).map(Value::Big));
    tag(vm, proto, "BigInt");
}

fn wrap(vm: &mut Vm, a: Args, signed: bool) -> Res {
    let (bits, v) = (vm.arg(a, 0), vm.arg(a, 1));
    let bits = vm.to_whole(&bits)?.clamp(0.0, 127.0) as u32;
    let Value::Big(b) = v else {
        return vm.type_error("Cannot convert value to a BigInt");
    };
    if bits == 0 {
        return Ok(Value::Big(Rc::new(0)));
    }
    let size = 1i128 << bits.min(126);
    let mut v = b.rem_euclid(size);
    if signed && v >= size / 2 {
        v -= size;
    }
    Ok(Value::Big(Rc::new(v)))
}

pub fn set_up(vm: &mut Vm) {
    set_up_strings(vm);
    set_up_numbers(vm);
    set_up_bigs(vm);
}
