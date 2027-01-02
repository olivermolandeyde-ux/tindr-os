// SPDX-License-Identifier: Apache-2.0
//! `Date`. The clock is that of Norway, with summer time as the European Union has it.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::base::maker;
use super::math::{floor, trunc};
use super::names::n;
use super::value::{Args, Kind, Native, Res, Value};
use super::vm::{Err, Vm, sym};

const DAY: f64 = 86_400_000.0;
const HOUR: f64 = 3_600_000.0;

/// Year, month from 0, day, hour, minute, second, thousandth, and the day of the week.
type Parts = [f64; 8];

/// Days from 1970 to the first of a month, which may be any number of months on.
fn days_to(year: f64, month: f64) -> f64 {
    let year = year + floor(month / 12.0);
    let month = month - floor(month / 12.0) * 12.0;
    let (y, m) = if month < 2.0 {
        (year - 1.0, month + 10.0)
    } else {
        (year, month - 2.0)
    };
    let era = floor(y / 400.0);
    let in_era = y - era * 400.0;
    let in_year = floor((153.0 * m + 2.0) / 5.0);
    let days = in_era * 365.0 + floor(in_era / 4.0) - floor(in_era / 100.0) + in_year;
    era * 146_097.0 + days - 719_468.0
}

fn parts(t: f64) -> Parts {
    let days = floor(t / DAY);
    let left = t - days * DAY;
    let z = days + 719_468.0;
    let era = floor(z / 146_097.0);
    let in_era = z - era * 146_097.0;
    let y = floor(
        (in_era - floor(in_era / 1460.0) + floor(in_era / 36_524.0) - floor(in_era / 146_096.0))
            / 365.0,
    );
    let in_year = in_era - (365.0 * y + floor(y / 4.0) - floor(y / 100.0));
    let m = floor((5.0 * in_year + 2.0) / 153.0);
    let day = in_year - floor((153.0 * m + 2.0) / 5.0) + 1.0;
    let month = if m < 10.0 { m + 2.0 } else { m - 10.0 };
    let year = y + era * 400.0 + if month < 2.0 { 1.0 } else { 0.0 };
    let week = days + 4.0;
    [
        year,
        month,
        day,
        floor(left / HOUR),
        floor(left / 60_000.0) % 60.0,
        floor(left / 1000.0) % 60.0,
        left % 1000.0,
        week - floor(week / 7.0) * 7.0,
    ]
}

fn whole(p: &Parts) -> f64 {
    let days = days_to(p[0], p[1]) + p[2] - 1.0;
    days * DAY + p[3] * HOUR + p[4] * 60_000.0 + p[5] * 1000.0 + p[6]
}

fn in_range(t: f64) -> f64 {
    if t.abs() <= 8.64e15 {
        trunc(t) + 0.0
    } else {
        f64::NAN
    }
}

/// What the clock on the wall is ahead by, at a time: an hour, and two in summer.
pub fn ahead(t: f64) -> f64 {
    let year = parts(t)[0];
    let last_sunday = |month: f64| {
        let end = days_to(year, month + 1.0) - 1.0;
        let week = end + 4.0;
        (end - (week - floor(week / 7.0) * 7.0)) * DAY + HOUR
    };
    if t >= last_sunday(2.0) && t < last_sunday(9.0) {
        2.0 * HOUR
    } else {
        HOUR
    }
}

fn from_wall(wall: f64) -> f64 {
    let t = wall - HOUR;
    let summer = wall - 2.0 * HOUR;
    if ahead(summer) == 2.0 * HOUR {
        summer
    } else {
        t
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

fn iso_text(t: f64) -> String {
    let p = parts(t);
    let year = match p[0] {
        y if (0.0..=9999.0).contains(&y) => format!("{:04}", y as i64),
        y => format!("{}{:06}", if y < 0.0 { '-' } else { '+' }, y.abs() as i64),
    };
    format!(
        "{year}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        p[1] as i64 + 1,
        p[2] as i64,
        p[3] as i64,
        p[4] as i64,
        p[5] as i64,
        p[6] as i64
    )
}

pub fn iso(vm: &mut Vm, v: &Value) -> Option<String> {
    match v {
        Value::Obj(id) => match vm.heap.obj(*id).kind {
            Kind::Date(t) if !t.is_nan() => Some(iso_text(t)),
            _ => None,
        },
        _ => None,
    }
}

fn date_words(t: f64) -> String {
    let p = parts(t + ahead(t));
    format!(
        "{} {} {:02} {:04}",
        &DAYS[p[7] as usize][..3],
        &MONTHS[p[1] as usize][..3],
        p[2] as i64,
        p[0] as i64
    )
}

fn time_words(t: f64) -> String {
    let p = parts(t + ahead(t));
    let hours = (ahead(t) / HOUR) as i64;
    let name = if hours == 2 {
        "Central European Summer Time"
    } else {
        "Central European Standard Time"
    };
    format!(
        "{:02}:{:02}:{:02} GMT+{hours:02}00 ({name})",
        p[3] as i64, p[4] as i64, p[5] as i64
    )
}

/// Reads a date as `Date.parse` does: `2026-12-27T19:40:00Z` and its like, and the ways
/// the language and mail write them.
fn read(text: &str) -> f64 {
    let text = text.trim();
    if let Some(t) = read_iso(text) {
        return in_range(t);
    }
    read_words(text).map_or(f64::NAN, in_range)
}

fn read_iso(text: &str) -> Option<f64> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'+' => (1.0, &text[1..]),
        b'-' => (-1.0, &text[1..]),
        _ => (0.0, text),
    };
    let digits = if sign == 0.0 { 4 } else { 6 };
    let mut p: Parts = [1970.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let number = |s: &str| -> Option<f64> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    p[0] = number(rest.get(..digits)?)? * if sign < 0.0 { -1.0 } else { 1.0 };
    let mut rest = &rest[digits..];
    for (place, less) in [(1, 1.0), (2, 0.0)] {
        if let Some(more) = rest.strip_prefix('-') {
            p[place] = number(more.get(..2)?)? - less;
            rest = &more[2..];
        } else {
            break;
        }
    }
    if p[1] > 11.0 || p[2] < 1.0 || p[2] > 31.0 {
        return None;
    }
    if rest.is_empty() {
        return Some(whole(&p));
    }
    let time = rest.strip_prefix(['T', 't', ' '])?;
    p[3] = number(time.get(..2)?)?;
    p[4] = number(time.get(2..)?.strip_prefix(':')?.get(..2)?)?;
    let mut rest = &time[5..];
    if let Some(more) = rest.strip_prefix(':') {
        p[5] = number(more.get(..2)?)?;
        rest = &more[2..];
        if let Some(more) = rest.strip_prefix(['.', ',']) {
            let end = more
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(more.len());
            p[6] = trunc(format!("0.{}", &more[..end]).parse::<f64>().ok()? * 1000.0 + 1e-6);
            rest = &more[end..];
        }
    }
    if p[3] > 24.0 || p[4] > 59.0 || p[5] > 59.0 {
        return None;
    }
    let wall = whole(&p);
    match rest {
        "" => Some(from_wall(wall)),
        "Z" | "z" => Some(wall),
        zone => {
            let sign = match zone.as_bytes()[0] {
                b'+' => 1.0,
                b'-' => -1.0,
                _ => return None,
            };
            let digits: String = zone[1..].chars().filter(|c| *c != ':').collect();
            let (h, m) = (
                number(digits.get(..2)?)?,
                digits.get(2..4).and_then(number).unwrap_or(0.0),
            );
            Some(wall - sign * (h * HOUR + m * 60_000.0))
        }
    }
}

fn read_words(text: &str) -> Option<f64> {
    let mut p: Parts = [f64::NAN, f64::NAN, f64::NAN, 0.0, 0.0, 0.0, 0.0, 0.0];
    let mut zone = None;
    let mut numbers = Vec::new();
    let clean = text.split('(').next()?.replace(',', " ");
    for word in clean.split_whitespace() {
        let low = word.to_lowercase();
        if word.contains(':') {
            for (at, part) in word.split(':').enumerate().take(3) {
                p[3 + at] = floor(part.parse::<f64>().ok()?);
            }
        } else if let Some(month) = MONTHS.iter().position(|m| {
            low.len() >= 3
                && m.to_lowercase().starts_with(&low[..3.min(low.len())])
                && low.is_ascii()
        }) {
            p[1] = month as f64;
        } else if low == "z"
            || low.starts_with("gmt")
            || low.starts_with("utc")
            || low.starts_with(['+', '-'])
        {
            let digits: String = low
                .trim_start_matches(|c: char| c.is_alphabetic())
                .to_string();
            zone = Some(0.0);
            if digits.len() >= 5 {
                let sign = if digits.starts_with('-') { -1.0 } else { 1.0 };
                let digits = digits[1..].replace(':', "");
                let v: f64 = digits.parse().ok()?;
                zone = Some(sign * (floor(v / 100.0) * HOUR + (v % 100.0) * 60_000.0));
            }
        } else if low == "pm" || low == "am" {
            if low == "pm" && p[3] < 12.0 {
                p[3] += 12.0;
            } else if low == "am" && p[3] == 12.0 {
                p[3] = 0.0;
            }
        } else if word.contains('/') {
            let all: Option<Vec<f64>> = word.split('/').map(|w| w.parse().ok()).collect();
            let all = all?;
            if all.len() != 3 {
                return None;
            }
            let order = if all[0] > 31.0 { [0, 1, 2] } else { [2, 0, 1] };
            p[0] = all[order[0]];
            p[1] = all[order[1]] - 1.0;
            p[2] = all[order[2]];
        } else if let Ok(v) = word.trim_end_matches('.').parse::<f64>() {
            numbers.push(v);
        } else if !DAYS.iter().any(|d| d.to_lowercase().starts_with(&low)) {
            return None;
        }
    }
    for v in numbers {
        if v > 31.0 || !p[2].is_nan() {
            p[0] = v;
        } else {
            p[2] = v;
        }
    }
    if p[2].is_nan() {
        p[2] = 1.0;
    }
    if p[0].is_nan() || p[1].is_nan() {
        return None;
    }
    let wall = whole(&p);
    Some(match zone {
        Some(zone) => wall - zone,
        None => from_wall(wall),
    })
}

/// The parts given as arguments, the rest as at the start of a year.
fn from_args(vm: &mut Vm, a: Args) -> Res<f64> {
    let mut p: Parts = [f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for (at, part) in p.iter_mut().enumerate().take(a.len.min(7)) {
        let v = vm.arg(a, at);
        *part = trunc(vm.to_num(&v)?);
    }
    if (0.0..=99.0).contains(&p[0]) {
        p[0] += 1900.0;
    }
    Ok(whole(&p))
}

fn date(vm: &mut Vm, a: Args) -> Res {
    if let Value::Undef = vm.new_target {
        let t = vm.host.now();
        return Ok(vm.text(&format!("{} {}", date_words(t), time_words(t))));
    }
    let t = match a.len {
        0 => trunc(vm.host.now()),
        1 => {
            let v = vm.arg(a, 0);
            match v {
                Value::Obj(id) if matches!(vm.heap.obj(id).kind, Kind::Date(_)) => {
                    match vm.heap.obj(id).kind {
                        Kind::Date(t) => t,
                        _ => f64::NAN,
                    }
                }
                v => match vm.to_prim(&v, "default")? {
                    Value::Str(text) => read(&text.read()),
                    v => in_range(vm.to_num(&v)?),
                },
            }
        }
        _ => in_range(from_wall(from_args(vm, a)?)),
    };
    let proto = vm.new_proto(vm.p.date)?;
    Ok(Value::Obj(vm.make(proto, Kind::Date(t))))
}

fn this_date(vm: &mut Vm, a: Args) -> Res<f64> {
    if let Value::Obj(id) = vm.this(a)
        && let Kind::Date(t) = vm.heap.obj(id).kind
    {
        return Ok(t);
    }
    vm.type_error("this is not a Date object.")
}

fn get(vm: &mut Vm, a: Args, which: usize, utc: bool) -> Res {
    let t = this_date(vm, a)?;
    if t.is_nan() {
        return Ok(Value::Num(t));
    }
    Ok(Value::Num(parts(if utc { t } else { t + ahead(t) })[which]))
}

/// Sets the parts from `which` on, as many as are given, but no more than `most`.
fn set(vm: &mut Vm, a: Args, which: usize, most: usize, utc: bool) -> Res {
    let t = this_date(vm, a)?;
    let t = if t.is_nan() { 0.0 } else { t };
    let mut p = parts(if utc { t } else { t + ahead(t) });
    if a.len == 0 {
        p[which] = f64::NAN;
    }
    for at in 0..a.len.min(most) {
        let v = vm.arg(a, at);
        p[which + at] = trunc(vm.to_num(&v)?);
    }
    let wall = whole(&p);
    let t = in_range(if utc { wall } else { from_wall(wall) });
    if let Value::Obj(id) = vm.this(a) {
        vm.heap.obj_mut(id).kind = Kind::Date(t);
    }
    Ok(Value::Num(t))
}

fn said(vm: &mut Vm, a: Args, f: impl Fn(f64) -> String) -> Res {
    let t = this_date(vm, a)?;
    Ok(vm.text(&if t.is_nan() {
        "Invalid Date".to_string()
    } else {
        f(t)
    }))
}

macro_rules! accessors {
    ($vm:ident, $proto:ident, $(($name:literal, $which:literal, $most:literal)),*) => {
        $(
            $vm.method($proto, concat!("get", $name), 0, |vm, a| get(vm, a, $which, false));
            $vm.method($proto, concat!("getUTC", $name), 0, |vm, a| get(vm, a, $which, true));
            if $most > 0 {
                $vm.method($proto, concat!("set", $name), $most, |vm, a| set(vm, a, $which, $most, false));
                $vm.method($proto, concat!("setUTC", $name), $most, |vm, a| set(vm, a, $which, $most, true));
            }
        )*
    };
}

fn set_up_dates(vm: &mut Vm) {
    let proto = vm.p.date;
    let f = maker(vm, "Date", 7, date, proto);
    vm.method(f, "now", 0, |vm, _| Ok(Value::Num(trunc(vm.host.now()))));
    vm.method(f, "parse", 1, |vm, a| {
        let v = vm.arg(a, 0);
        Ok(Value::Num(read(&vm.to_string(&v)?)))
    });
    vm.method(f, "UTC", 7, |vm, a| {
        Ok(Value::Num(in_range(from_args(vm, a)?)))
    });
    accessors!(
        vm,
        proto,
        ("FullYear", 0, 3),
        ("Month", 1, 2),
        ("Date", 2, 1),
        ("Hours", 3, 4),
        ("Minutes", 4, 3),
        ("Seconds", 5, 2),
        ("Milliseconds", 6, 1),
        ("Day", 7, 0)
    );
    vm.method(proto, "getTime", 0, |vm, a| {
        this_date(vm, a).map(Value::Num)
    });
    vm.method(proto, "valueOf", 0, |vm, a| {
        this_date(vm, a).map(Value::Num)
    });
    vm.method(proto, "getYear", 0, |vm, a| {
        let Value::Num(year) = get(vm, a, 0, false)? else {
            return Ok(Value::Undef);
        };
        Ok(Value::Num(year - 1900.0))
    });
    vm.method(proto, "setTime", 1, |vm, a| {
        this_date(vm, a)?;
        let v = vm.arg(a, 0);
        let t = in_range(vm.to_num(&v)?);
        if let Value::Obj(id) = vm.this(a) {
            vm.heap.obj_mut(id).kind = Kind::Date(t);
        }
        Ok(Value::Num(t))
    });
    vm.method(proto, "getTimezoneOffset", 0, |vm, a| {
        let t = this_date(vm, a)?;
        Ok(Value::Num(if t.is_nan() {
            t
        } else {
            -ahead(t) / 60_000.0
        }))
    });
    vm.method(proto, "toISOString", 0, |vm, a| {
        let t = this_date(vm, a)?;
        if t.is_nan() {
            return vm.fail(Err::Range, "Invalid time value");
        }
        Ok(vm.text(&iso_text(t)))
    });
    vm.method(proto, "toJSON", 1, |vm, a| {
        let t = this_date(vm, a)?;
        Ok(if t.is_nan() {
            Value::Null
        } else {
            vm.text(&iso_text(t))
        })
    });
    vm.method(proto, "toString", 0, |vm, a| {
        said(vm, a, |t| format!("{} {}", date_words(t), time_words(t)))
    });
    vm.method(proto, "toDateString", 0, |vm, a| said(vm, a, date_words));
    vm.method(proto, "toTimeString", 0, |vm, a| said(vm, a, time_words));
    let utc: Native = |vm, a| {
        said(vm, a, |t| {
            let p = parts(t);
            format!(
                "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
                &DAYS[p[7] as usize][..3],
                p[2] as i64,
                &MONTHS[p[1] as usize][..3],
                p[0] as i64,
                p[3] as i64,
                p[4] as i64,
                p[5] as i64
            )
        })
    };
    vm.method(proto, "toUTCString", 0, utc);
    vm.method(proto, "toGMTString", 0, utc);
    vm.method(proto, "toLocaleString", 0, |vm, a| {
        let t = this_date(vm, a)?;
        super::lib_intl::date(vm, t, a, "any")
    });
    vm.method(proto, "toLocaleDateString", 0, |vm, a| {
        let t = this_date(vm, a)?;
        super::lib_intl::date(vm, t, a, "date")
    });
    vm.method(proto, "toLocaleTimeString", 0, |vm, a| {
        let t = this_date(vm, a)?;
        super::lib_intl::date(vm, t, a, "time")
    });
    vm.method_sym(
        proto,
        sym::TO_PRIMITIVE,
        "[Symbol.toPrimitive]",
        1,
        |vm, a| {
            let (this, hint) = (vm.this(a), vm.arg(a, 0));
            let numbers = vm.to_string(&hint)? == "number";
            let order = if numbers {
                [n::value_of, n::to_string]
            } else {
                [n::to_string, n::value_of]
            };
            for name in order {
                let f = vm.get_name(&this, name)?;
                if vm.is_callable(&f) {
                    let v = vm.call(&f, &this, &[])?;
                    if !matches!(v, Value::Obj(_)) {
                        return Ok(v);
                    }
                }
            }
            vm.type_error("Cannot convert object to primitive value")
        },
    );
}

pub fn set_up(vm: &mut Vm) {
    set_up_dates(vm);
}
