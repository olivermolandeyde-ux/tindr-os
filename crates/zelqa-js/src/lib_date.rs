// SPDX-License-Identifier: Apache-2.0
//! `Date`, and `Intl` for numbers and dates in the ways of writing that are known here:
//! Norwegian, and English for all others. The clock is that of Norway, with summer time
//! as the European Union has it.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::base::maker;
use super::math::{floor, trunc};
use super::names::n;
use super::value::{Args, HIDDEN, Id, Kind, Native, Res, Value};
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
fn ahead(t: f64) -> f64 {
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
const MAANEDER: [&str; 12] = [
    "januar",
    "februar",
    "mars",
    "april",
    "mai",
    "juni",
    "juli",
    "august",
    "september",
    "oktober",
    "november",
    "desember",
];
const DAGER: [&str; 7] = [
    "søndag", "mandag", "tirsdag", "onsdag", "torsdag", "fredag", "lørdag",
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
        locale_date(vm, a, true, true)
    });
    vm.method(proto, "toLocaleDateString", 0, |vm, a| {
        locale_date(vm, a, true, false)
    });
    vm.method(proto, "toLocaleTimeString", 0, |vm, a| {
        locale_date(vm, a, false, true)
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

// ----- numbers and dates as people write them -----

fn locale_of(vm: &mut Vm, v: &Value) -> Res<String> {
    Ok(match v {
        Value::Undef => "nb-NO".to_string(),
        v if vm.is_list(v) => match super::base::item(vm, v, 0)? {
            Value::Undef => "nb-NO".to_string(),
            v => vm.to_string(&v)?,
        },
        v => vm.to_string(v)?,
    })
}

fn option(vm: &mut Vm, of: &Value, name: &str) -> Res<Option<String>> {
    if let Value::Undef | Value::Null = of {
        return Ok(None);
    }
    let key = vm.key(name);
    match vm.get(of, key)? {
        Value::Undef => Ok(None),
        v => vm.to_string(&v).map(Some),
    }
}

fn is_norwegian(locale: &str) -> bool {
    matches!(locale.get(..2), Some("nb" | "no" | "nn"))
}

/// How a date is to be written, as `Intl.DateTimeFormat` is told.
fn date_as(
    vm: &mut Vm,
    t: f64,
    locale: &str,
    how: &Value,
    (date, time): (bool, bool),
) -> Res<String> {
    if t.is_nan() {
        return Ok("Invalid Date".to_string());
    }
    let utc = option(vm, how, "timeZone")?.is_some_and(|z| z == "UTC" || z == "GMT");
    let p = parts(if utc { t } else { t + ahead(t) });
    let no = is_norwegian(locale);
    let mut get = |name: &str| option(vm, how, name);
    let (mut week, mut year, mut month, mut day) =
        (get("weekday")?, get("year")?, get("month")?, get("day")?);
    let (mut hour, mut minute, mut second) = (get("hour")?, get("minute")?, get("second")?);
    let (date_style, time_style) = (get("dateStyle")?, get("timeStyle")?);
    let twelve = match get("hour12")? {
        Some(v) => v == "true",
        None => locale.starts_with("en-US") || locale == "en",
    };
    let some = |s: &str| Some(s.to_string());
    if let Some(style) = &date_style {
        year = some("numeric");
        day = some("numeric");
        month = some(match style.as_str() {
            "short" => "2-digit",
            "medium" => "short",
            _ => "long",
        });
        if style == "full" {
            week = some("long");
        }
        if style == "short" {
            day = some("2-digit");
            year = some("numeric");
        }
    }
    if let Some(style) = &time_style {
        hour = some("2-digit");
        minute = some("2-digit");
        if style != "short" {
            second = some("2-digit");
        }
    }
    let nothing = [&week, &year, &month, &day, &hour, &minute, &second]
        .iter()
        .all(|p| p.is_none());
    if nothing && date {
        (year, month, day) = (some("numeric"), some("numeric"), some("numeric"));
    }
    if nothing && time {
        (hour, minute, second) = (some("2-digit"), some("2-digit"), some("2-digit"));
    }
    let two = |v: f64, how: &str| match how {
        "2-digit" => format!("{:02}", v as i64),
        _ => format!("{}", v as i64),
    };
    let at = p[1] as usize;
    let year_text = year.as_ref().map(|y| match y.as_str() {
        "2-digit" => format!("{:02}", p[0] as i64 % 100),
        _ => format!("{}", p[0] as i64),
    });
    let month_name = month.as_deref().and_then(|m| match (m, no) {
        ("long", true) => Some(MAANEDER[at].to_string()),
        ("short", true) => Some(match MAANEDER[at] {
            m @ ("mars" | "mai" | "juni" | "juli") => m.to_string(),
            m => format!("{}.", &m[..3]),
        }),
        ("long", false) => Some(MONTHS[at].to_string()),
        ("short", false) => Some(MONTHS[at][..3].to_string()),
        ("narrow", _) => Some(MONTHS[at][..1].to_string()),
        _ => None,
    });
    let week_name = week.as_deref().map(|w| {
        let at = p[7] as usize;
        match (w, no) {
            ("long", true) => DAGER[at].to_string(),
            (_, true) => format!("{}.", DAGER[at].chars().take(3).collect::<String>()),
            ("long", false) => DAYS[at].to_string(),
            _ => DAYS[at][..3].to_string(),
        }
    });
    let mut out = String::new();
    if let Some(name) = month_name {
        let d = day.as_ref().map(|d| two(p[2], d));
        let part = match (no || locale.starts_with("en-GB"), d) {
            (true, Some(d)) => format!("{d}{} {name}", if no { "." } else { "" }),
            (false, Some(d)) => format!("{name} {d}"),
            (_, None) => name,
        };
        out = part;
        if let Some(y) = &year_text {
            let comma = !no && !locale.starts_with("en-GB") && day.is_some();
            out.push_str(if comma { ", " } else { " " });
            out.push_str(y);
        }
    } else {
        let d = day.as_ref().map(|d| two(p[2], d));
        let m = month.as_ref().map(|m| two(p[1] + 1.0, m));
        let british = locale.starts_with("en-GB");
        let order = match (no, british) {
            (true, _) => [d, m, year_text],
            (_, true) => [
                d.map(|d| format!("{d:0>2}")),
                m.map(|m| format!("{m:0>2}")),
                year_text,
            ],
            _ => [m, d, year_text],
        };
        let all: Vec<String> = order.into_iter().flatten().collect();
        out.push_str(&all.join(if no { "." } else { "/" }));
        if no && all.len() == 1 && day.is_some() {
            out.push('.');
        }
    }
    if let Some(name) = week_name {
        out = match out.is_empty() {
            true => name,
            false if no => format!("{name} {out}"),
            false => format!("{name}, {out}"),
        };
    }
    if hour.is_some() || minute.is_some() || second.is_some() {
        let mut all = Vec::new();
        let mut half = "";
        if let Some(h) = &hour {
            let mut v = p[3];
            if twelve {
                half = if v < 12.0 { " AM" } else { " PM" };
                v = if v % 12.0 == 0.0 { 12.0 } else { v % 12.0 };
                let short = time_style.is_none() && !nothing;
                all.push(two(v, if short { h } else { "numeric" }));
            } else {
                all.push(format!("{:02}", v as i64));
            }
        }
        if minute.is_some() {
            all.push(format!("{:02}", p[4] as i64));
        }
        if second.is_some() {
            all.push(format!("{:02}", p[5] as i64));
        }
        if !out.is_empty() {
            let words = date_style
                .as_deref()
                .is_some_and(|s| s == "full" || s == "long");
            out.push_str(match (no, words) {
                (true, true) => " kl. ",
                (true, _) => ", ",
                (false, true) => " at ",
                _ => ", ",
            });
        }
        out.push_str(&all.join(":"));
        out.push_str(half);
    }
    Ok(out)
}

/// What `toLocaleString` of a number is told: `(locale, how)`.
pub fn number_words(vm: &mut Vm, v: f64, a: Args) -> Res {
    let (locale, how) = (vm.arg(a, 0), vm.arg(a, 1));
    let locale = locale_of(vm, &locale)?;
    let text = number_as(vm, v, &locale, &how)?;
    Ok(vm.text(&text))
}

fn number_as(vm: &mut Vm, v: f64, locale: &str, how: &Value) -> Res<String> {
    let style = option(vm, how, "style")?.unwrap_or_default();
    let currency = option(vm, how, "currency")?.unwrap_or_default();
    let short = option(vm, how, "notation")?.is_some_and(|n| n == "compact");
    let groups = option(vm, how, "useGrouping")?.is_none_or(|g| g != "false");
    let digits = |v: Option<String>| -> Option<usize> {
        v.and_then(|v| v.parse::<usize>().ok()).map(|v| v.min(20))
    };
    let least = digits(option(vm, how, "minimumFractionDigits")?);
    let most = digits(option(vm, how, "maximumFractionDigits")?);
    let whole = digits(option(vm, how, "minimumIntegerDigits")?).unwrap_or(1);
    let usual = match style.as_str() {
        "currency" if matches!(currency.as_str(), "JPY" | "KRW" | "ISK") => (0, 0),
        "currency" => (2, 2),
        "percent" => (0, 0),
        _ => (0, 3),
    };
    let least = least.unwrap_or(usual.0.min(most.unwrap_or(usual.0)));
    let most = most.unwrap_or(usual.1.max(least)).max(least);
    let no = is_norwegian(locale);
    let mut v = if style == "percent" { v * 100.0 } else { v };
    let mut after = "";
    let mut most = most;
    if short {
        let steps = match no {
            true => [
                (1e12, " bill."),
                (1e9, " mrd."),
                (1e6, " mill."),
                (1e3, " k"),
            ],
            false => [(1e12, "T"), (1e9, "B"), (1e6, "M"), (1e3, "K")],
        };
        if let Some((step, name)) = steps.into_iter().find(|s| v.abs() >= s.0) {
            v /= step;
            after = name;
        }
        most = usize::from(v.abs() < 10.0);
    }
    let mut out = super::lib_text::in_words_of(v, locale, least, most, groups);
    let count = out.chars().take_while(char::is_ascii_digit).count();
    if count > 0 && count < whole {
        out.insert_str(0, &"0".repeat(whole - count));
    }
    out.push_str(after);
    Ok(match style.as_str() {
        "percent" if no => out + "\u{a0}%",
        "percent" => out + "%",
        "currency" => {
            let sign = match currency.as_str() {
                "NOK" if no => "kr",
                "USD" => "$",
                "EUR" => "€",
                "GBP" => "£",
                other => other,
            };
            match (no, out.strip_prefix('-')) {
                (true, _) => format!("{out}\u{a0}{sign}"),
                (false, minus) => {
                    let space = if sign.len() == 3 && sign.is_ascii() {
                        "\u{a0}"
                    } else {
                        ""
                    };
                    let lead = if minus.is_some() { "-" } else { "" };
                    format!("{lead}{sign}{space}{}", minus.unwrap_or(&out))
                }
            }
        }
        "unit" => match option(vm, how, "unit")? {
            Some(unit) => format!("{out} {}", short_unit(&unit)),
            None => out,
        },
        _ => out,
    })
}

fn short_unit(unit: &str) -> &str {
    match unit {
        "kilometer" => "km",
        "meter" => "m",
        "centimeter" => "cm",
        "kilogram" => "kg",
        "gram" => "g",
        "liter" => "l",
        "celsius" => "°C",
        "percent" => "%",
        "byte" => "byte",
        "kilobyte" => "kB",
        "megabyte" => "MB",
        "gigabyte" => "GB",
        "hour" => "t",
        "minute" => "min",
        "second" => "sek",
        other => other,
    }
}

fn locale_date(vm: &mut Vm, a: Args, date: bool, time: bool) -> Res {
    let t = this_date(vm, a)?;
    let (locale, how) = (vm.arg(a, 0), vm.arg(a, 1));
    let locale = locale_of(vm, &locale)?;
    let text = date_as(vm, t, &locale, &how, (date, time))?;
    Ok(vm.text(&text))
}

/// What a maker of `Intl` was told, kept on what it made.
fn kept(vm: &mut Vm, a: Args) -> Res<(String, Value)> {
    let this = vm.this(a);
    let (locale, how) = (vm.key("#locale"), vm.key("#how"));
    let locale = vm.get(&this, locale)?;
    let how = vm.get(&this, how)?;
    Ok((locale_of(vm, &locale)?, how))
}

fn intl_maker(vm: &mut Vm, on: Id, name: &str, methods: &[(&str, u32, Native)]) {
    let proto = vm.object();
    let make: Native = |vm, a| {
        // Asked without `new` there is no other to take it from than the function itself.
        if let Value::Undef = vm.new_target {
            vm.new_target = vm.stack[a.base - 2].clone();
        }
        let above = vm.new_proto(vm.p.object)?;
        let id = vm.make(above, Kind::Plain);
        let (locale, how) = (vm.arg(a, 0), vm.arg(a, 1));
        let locale = locale_of(vm, &locale)?;
        let locale = vm.text(&locale);
        for (name, v) in [("#locale", locale), ("#how", how)] {
            let key = vm.key(name);
            vm.define(id, key, v, 0);
        }
        Ok(Value::Obj(id))
    };
    let f = maker(vm, name, 0, make, proto);
    // Not a name of its own, but one of `Intl`.
    let key = vm.key(name);
    vm.delete(vm.global, key).ok();
    vm.define(on, key, Value::Obj(f), HIDDEN);
    vm.method(f, "supportedLocalesOf", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let locale = locale_of(vm, &v)?;
        let locale = vm.text(&locale);
        Ok(vm.list(Vec::from([locale])))
    });
    for (name, length, run) in methods {
        vm.method(proto, name, *length, *run);
    }
    vm.method(proto, "resolvedOptions", 0, |vm, a| {
        let (locale, _) = kept(vm, a)?;
        let id = vm.object();
        for (name, v) in [
            ("locale", locale.as_str()),
            ("timeZone", "Europe/Oslo"),
            ("calendar", "gregory"),
            ("numberingSystem", "latn"),
        ] {
            let (key, v) = (vm.key(name), vm.text(v));
            vm.define(id, key, v, super::value::ALL);
        }
        Ok(Value::Obj(id))
    });
}

fn part_list(vm: &mut Vm, text: &str) -> Value {
    let id = vm.object();
    for (name, v) in [("type", "literal"), ("value", text)] {
        let (key, v) = (vm.key(name), vm.text(v));
        vm.define(id, key, v, super::value::ALL);
    }
    vm.list(Vec::from([Value::Obj(id)]))
}

fn date_arg(vm: &mut Vm, a: Args) -> Res<f64> {
    Ok(match vm.arg(a, 0) {
        Value::Undef => vm.host.now(),
        Value::Obj(id) if matches!(vm.heap.obj(id).kind, Kind::Date(_)) => {
            match vm.heap.obj(id).kind {
                Kind::Date(t) => t,
                _ => f64::NAN,
            }
        }
        v => vm.to_num(&v)?,
    })
}

fn set_up_intl(vm: &mut Vm) {
    let intl = vm.object();
    let key = vm.key("Intl");
    vm.define(vm.global, key, Value::Obj(intl), HIDDEN);
    fn date(vm: &mut Vm, a: Args) -> Res<String> {
        let (locale, how) = kept(vm, a)?;
        let t = date_arg(vm, a)?;
        date_as(vm, t, &locale, &how, (true, false))
    }
    // `format` is a getter that gives a function bound to its own, as many hand it on.
    let bound: Native = |vm, a| {
        let this = vm.this(a);
        let key = vm.key("#format");
        let f = vm.get(&this, key)?;
        let bind = vm.key("bind");
        let bind = vm.get(&f, bind)?;
        vm.call(&bind, &f, &[this])
    };
    intl_maker(
        vm,
        intl,
        "DateTimeFormat",
        &[
            ("#format", 1, |vm, a| date(vm, a).map(|t| vm.text(&t))),
            ("formatToParts", 1, |vm, a| {
                let text = date(vm, a)?;
                Ok(part_list(vm, &text))
            }),
            ("formatRange", 2, |vm, a| {
                let (locale, how) = kept(vm, a)?;
                let mut all = Vec::new();
                for at in 0..2 {
                    let v = vm.arg(a, at);
                    let t = vm.to_num(&v)?;
                    all.push(date_as(vm, t, &locale, &how, (true, false))?);
                }
                Ok(vm.text(&all.join(" – ")))
            }),
        ],
    );
    intl_maker(
        vm,
        intl,
        "NumberFormat",
        &[
            ("#format", 1, |vm, a| {
                let (locale, how) = kept(vm, a)?;
                let v = vm.arg(a, 0);
                let v = match vm.to_numeric(&v)? {
                    Value::Big(b) => *b as f64,
                    Value::Num(v) => v,
                    _ => f64::NAN,
                };
                let text = number_as(vm, v, &locale, &how)?;
                Ok(vm.text(&text))
            }),
            ("formatToParts", 1, |vm, a| {
                let (locale, how) = kept(vm, a)?;
                let v = vm.arg(a, 0);
                let v = vm.to_num(&v)?;
                let text = number_as(vm, v, &locale, &how)?;
                Ok(part_list(vm, &text))
            }),
        ],
    );
    intl_maker(
        vm,
        intl,
        "Collator",
        &[("#format", 2, |vm, a| {
            let (x, y) = (vm.arg(a, 0), vm.arg(a, 1));
            let (x, y) = (vm.to_string(&x)?, vm.to_string(&y)?);
            Ok(Value::Num(super::lib_text::compare(&x, &y)))
        })],
    );
    for (name, method) in [
        ("DateTimeFormat", "format"),
        ("NumberFormat", "format"),
        ("Collator", "compare"),
    ] {
        let key = vm.key(name);
        let of = Value::Obj(intl);
        if let Ok(f) = vm.get(&of, key)
            && let Ok(Value::Obj(proto)) = vm.get_name(&f, n::prototype)
        {
            let key = vm.key(method);
            vm.getter(proto, key, method, bound);
        }
    }
    intl_maker(
        vm,
        intl,
        "PluralRules",
        &[("select", 1, |vm, a| {
            let v = vm.arg(a, 0);
            let one = vm.to_num(&v)? == 1.0;
            Ok(vm.text(if one { "one" } else { "other" }))
        })],
    );
    intl_maker(
        vm,
        intl,
        "ListFormat",
        &[("format", 1, |vm, a| {
            let (locale, how) = kept(vm, a)?;
            let or = option(vm, &how, "type")?.is_some_and(|t| t == "disjunction");
            let of = vm.arg(a, 0);
            let mut all = Vec::new();
            for v in super::base::gather(vm, &of)? {
                all.push(vm.to_string(&v)?);
            }
            let word = match (is_norwegian(&locale), or) {
                (true, true) => " eller ",
                (true, false) => " og ",
                (false, true) => " or ",
                (false, false) => " and ",
            };
            let last = all.pop().unwrap_or_default();
            Ok(vm.text(&match all.is_empty() {
                true => last,
                false => all.join(", ") + word + &last,
            }))
        })],
    );
    intl_maker(vm, intl, "RelativeTimeFormat", &[("format", 2, relative)]);
}

/// `for 3 timer siden`, `om 2 dager`.
fn relative(vm: &mut Vm, a: Args) -> Res {
    let (locale, how) = kept(vm, a)?;
    let (v, unit) = (vm.arg(a, 0), vm.arg(a, 1));
    let v = vm.to_num(&v)?;
    let unit = vm.to_string(&unit)?;
    let unit = unit.trim_end_matches('s');
    let auto = option(vm, &how, "numeric")?.is_some_and(|n| n == "auto");
    let no = is_norwegian(&locale);
    if auto && unit == "day" && v.abs() <= 1.0 {
        let words = match no {
            true => ["i går", "i dag", "i morgen"],
            false => ["yesterday", "today", "tomorrow"],
        };
        return Ok(vm.text(words[(v + 1.0) as usize]));
    }
    let count = v.abs();
    let one = count == 1.0;
    let name = match (no, unit) {
        (true, "second") => {
            if one {
                "sekund"
            } else {
                "sekunder"
            }
        }
        (true, "minute") => {
            if one {
                "minutt"
            } else {
                "minutter"
            }
        }
        (true, "hour") => {
            if one {
                "time"
            } else {
                "timer"
            }
        }
        (true, "day") => "døgn",
        (true, "week") => {
            if one {
                "uke"
            } else {
                "uker"
            }
        }
        (true, "month") => {
            if one {
                "måned"
            } else {
                "måneder"
            }
        }
        (true, "year") => "år",
        _ => unit,
    };
    let count = super::lib_text::in_words_of(count, &locale, 0, 3, true);
    let more = if no || one { "" } else { "s" };
    let past = v < 0.0 || (v == 0.0 && v.is_sign_negative());
    Ok(vm.text(&match (no, past) {
        (true, true) => format!("for {count} {name} siden"),
        (true, false) => format!("om {count} {name}"),
        (false, true) => format!("{count} {name}{more} ago"),
        (false, false) => format!("in {count} {name}{more}"),
    }))
}

pub fn set_up(vm: &mut Vm) {
    set_up_dates(vm);
    set_up_intl(vm);
}
