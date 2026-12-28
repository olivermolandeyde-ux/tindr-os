// SPDX-License-Identifier: Apache-2.0
//! What moves by itself: `animation`, with the steps its `@keyframes` name, and
//! `transition`, where a value goes over into a new one (CSS Animations 1, Transitions 1).
//!
//! Between two steps a value is written anew as text, with every number and colour in it
//! part of the way, and then read as if the page had said so.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use super::look::{Display, Look};
use super::sheet::{Beside, Decl, split_top};
use super::style::{colour, first_of, number as told};
use super::value::{Ink, filled, ink, number};

/// How long there is between two pictures of what moves, in milliseconds.
const FRAME: f64 = 16.0;
/// The most elements that are followed.
const MOST: usize = 20_000;

/// How far something has come when so much of its time has gone.
#[derive(Debug, Clone, PartialEq)]
pub enum Ease {
    Curve([f32; 4]),
    /// So many steps, and whether one is taken at the start and at the end.
    Steps(f32, bool, bool),
    /// Straight between these: when, and how far.
    Points(Vec<(f32, f32)>),
}

const EASE: Ease = Ease::Curve([0.25, 0.1, 0.25, 1.0]);

impl Ease {
    fn read(text: &str) -> Option<Ease> {
        Some(match text {
            "ease" => EASE,
            "linear" => Ease::Points(Vec::new()),
            "ease-in" => Ease::Curve([0.42, 0.0, 1.0, 1.0]),
            "ease-out" => Ease::Curve([0.0, 0.0, 0.58, 1.0]),
            "ease-in-out" => Ease::Curve([0.42, 0.0, 0.58, 1.0]),
            "step-start" => Ease::Steps(1.0, true, false),
            "step-end" => Ease::Steps(1.0, false, true),
            _ => {
                let (kind, inner) = text.split_once('(')?;
                let parts = split_top(inner.strip_suffix(')')?, ',');
                let one = |n: usize| parts.get(n)?.trim().parse::<f32>().ok();
                match kind {
                    "cubic-bezier" => Ease::Curve([one(0)?, one(1)?, one(2)?, one(3)?]),
                    "steps" => {
                        let how = parts.get(1).map_or("end", |p| p.trim());
                        let start = matches!(how, "start" | "jump-start" | "jump-both");
                        let end = !matches!(how, "start" | "jump-start" | "jump-none");
                        Ease::Steps(one(0)?.max(1.0), start, end || how == "jump-both")
                    }
                    "linear" => Ease::Points(points(&parts)?),
                    _ => return None,
                }
            }
        })
    }

    fn at(&self, t: f32) -> f32 {
        match self {
            Ease::Curve([x1, y1, x2, y2]) => {
                if t <= 0.0 || t >= 1.0 {
                    return t.clamp(0.0, 1.0);
                }
                let of = |a: f32, b: f32, s: f32| {
                    let r = 1.0 - s;
                    3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
                };
                let (mut low, mut high) = (0.0, 1.0);
                for _ in 0..20 {
                    let s = (low + high) / 2.0;
                    match of(x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0), s) < t {
                        true => low = s,
                        false => high = s,
                    }
                }
                of(*y1, *y2, (low + high) / 2.0)
            }
            Ease::Steps(n, start, end) => {
                // A hair under a step is on it.
                let taken = super::value::floor((t * n + 1e-4).clamp(0.0, *n)) as f32;
                let taken = if t >= 1.0 { *n } else { taken };
                // With a step at both ends there is one more; with none, one less.
                let all = n + f32::from(i8::from(*start) + i8::from(*end)) - 1.0;
                let gone = taken + f32::from(u8::from(*start));
                (gone / all.max(1.0)).clamp(0.0, 1.0)
            }
            Ease::Points(all) if all.is_empty() => t,
            Ease::Points(all) => {
                let next = all.iter().position(|p| p.0 >= t);
                match next {
                    Some(0) => all[0].1,
                    Some(n) => {
                        let (a, b) = (all[n - 1], all[n]);
                        let part = (t - a.0) / (b.0 - a.0).max(1e-6);
                        a.1 + (b.1 - a.1) * part
                    }
                    None => all[all.len() - 1].1,
                }
            }
        }
    }
}

/// The points of `linear(…)`: those that do not say when are spread between the others.
fn points(parts: &[&str]) -> Option<Vec<(f32, f32)>> {
    let mut all: Vec<(Option<f32>, f32)> = Vec::new();
    for part in parts.iter().take(256) {
        let mut far = None;
        let mut when = Vec::new();
        for word in split_top(part, ' ') {
            match number(word)? {
                (v, "%") => when.push(v / 100.0),
                (v, "") => far = Some(v),
                _ => return None,
            }
        }
        let far = far?;
        match when.is_empty() {
            true => all.push((None, far)),
            false => all.extend(when.iter().map(|w| (Some(*w), far))),
        }
    }
    let last = all.len().checked_sub(1)?;
    all[0].0 = all[0].0.or(Some(0.0));
    all[last].0 = all[last].0.or(Some(1.0));
    let mut out: Vec<(f32, f32)> = Vec::new();
    for n in 0..all.len() {
        let when = all[n].0.unwrap_or_else(|| {
            let next = (n..all.len()).find(|&m| all[m].0.is_some()).unwrap_or(last);
            let (before, to) = (out[n - 1].0, all[next].0.unwrap_or(1.0));
            before + (to - before) / (next - n + 1) as f32
        });
        let least = out.last().map_or(when, |o| o.0);
        out.push((when.max(least), all[n].1));
    }
    Some(out)
}

/// What an element says of how it moves: lists, where the first of each go together.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Moving {
    names: Vec<Rc<str>>,
    lasts: Vec<f64>,
    waits: Vec<f64>,
    eases: Vec<Ease>,
    times: Vec<f64>,
    /// Whether every other time, and the first, goes backwards.
    ways: Vec<(bool, bool)>,
    /// Whether it holds before it has begun and after it has ended.
    holds: Vec<(bool, bool)>,
    stands: Vec<bool>,
    /// It goes with how far something is scrolled, which is not followed: it has ended.
    ended: bool,
    turns: Vec<String>,
    turn_lasts: Vec<f64>,
    turn_waits: Vec<f64>,
    turn_eases: Vec<Ease>,
}

fn of<T: Clone>(all: &[T], n: usize, or: T) -> T {
    match all.len() {
        0 => or,
        len => all[n % len].clone(),
    }
}

fn time(text: &str) -> Option<f64> {
    let (v, unit) = number(text)?;
    // To the nearest thousandth of a millisecond, as it was written.
    let exact = |v: f64| (v * 1000.0 + if v < 0.0 { -0.5 } else { 0.5 }) as i64 as f64 / 1000.0;
    match unit {
        "s" => Some(exact(f64::from(v) * 1000.0)),
        "ms" => Some(exact(f64::from(v))),
        _ => None,
    }
}

fn way(text: &str) -> Option<(bool, bool)> {
    Some(match text {
        "normal" => (false, false),
        "reverse" => (false, true),
        "alternate" => (true, false),
        "alternate-reverse" => (true, true),
        _ => return None,
    })
}

fn hold(text: &str) -> Option<(bool, bool)> {
    Some(match text {
        "none" => (false, false),
        "forwards" => (false, true),
        "backwards" => (true, false),
        "both" => (true, true),
        _ => return None,
    })
}

impl Moving {
    /// Takes in one property; `raw` is as written, which names are.
    pub fn say(&mut self, name: &str, raw: &str, value: &str) {
        fn each<T>(value: &str, read: impl Fn(&str) -> Option<T>) -> Vec<T> {
            let all = split_top(value, ',').into_iter().take(64);
            all.filter_map(|v| read(v.trim())).collect()
        }
        let count = |v: &str| match v {
            "infinite" => Some(f64::INFINITY),
            _ => v.parse::<f64>().ok().filter(|v| *v >= 0.0),
        };
        match name {
            "animation-name" => {
                self.names = each(raw, |v| Some(Rc::from(v.trim_matches(['"', '\'']))));
            }
            "animation-duration" => self.lasts = each(value, |v| Some(time(v).unwrap_or(0.0))),
            "animation-delay" => self.waits = each(value, time),
            "animation-timing-function" => self.eases = each(value, Ease::read),
            "animation-iteration-count" => self.times = each(value, count),
            "animation-direction" => self.ways = each(value, way),
            "animation-fill-mode" => self.holds = each(value, hold),
            "animation-play-state" => self.stands = each(value, |v| Some(v == "paused")),
            "animation-timeline" => self.ended = !matches!(value, "auto" | "none"),
            "animation" => {
                *self = Moving {
                    turns: core::mem::take(&mut self.turns),
                    turn_lasts: core::mem::take(&mut self.turn_lasts),
                    turn_waits: core::mem::take(&mut self.turn_waits),
                    turn_eases: core::mem::take(&mut self.turn_eases),
                    ..Moving::default()
                };
                for one in split_top(raw, ',').into_iter().take(64) {
                    let (mut last, mut wait, mut called) = (None, None, None);
                    let (mut ease, mut often, mut goes) = (None, None, None);
                    let (mut holds, mut stands) = (None, false);
                    for word in split_top(one, ' ') {
                        let low = word.to_ascii_lowercase();
                        if let Some(t) = time(&low) {
                            match last {
                                None => last = Some(t),
                                Some(_) => wait = Some(t),
                            }
                        } else if let Some(e) = Ease::read(&low).filter(|_| ease.is_none()) {
                            ease = Some(e);
                        } else if let Some(n) = count(&low).filter(|_| often.is_none()) {
                            often = Some(n);
                        } else if let Some(w) = way(&low).filter(|_| goes.is_none()) {
                            goes = Some(w);
                        } else if let Some(h) = hold(&low).filter(|_| holds.is_none()) {
                            holds = Some(h);
                        } else if low == "paused" || low == "running" {
                            stands = low == "paused";
                        } else {
                            called = Some(word.trim_matches(['"', '\'']));
                        }
                    }
                    self.names.push(Rc::from(called.unwrap_or("none")));
                    self.lasts.push(last.unwrap_or(0.0));
                    self.waits.push(wait.unwrap_or(0.0));
                    self.eases.push(ease.unwrap_or(EASE));
                    self.times.push(often.unwrap_or(1.0));
                    self.ways.push(goes.unwrap_or_default());
                    self.holds.push(holds.unwrap_or_default());
                    self.stands.push(stands);
                }
            }
            "transition-property" => self.turns = each(value, |v| Some(v.to_string())),
            "transition-duration" => self.turn_lasts = each(value, time),
            "transition-delay" => self.turn_waits = each(value, time),
            "transition-timing-function" => self.turn_eases = each(value, Ease::read),
            "transition" => {
                self.turns.clear();
                self.turn_lasts.clear();
                self.turn_waits.clear();
                self.turn_eases.clear();
                for one in split_top(value, ',').into_iter().take(64) {
                    let (mut last, mut wait, mut ease, mut named) = (None, None, None, "all");
                    for word in split_top(one, ' ') {
                        if let Some(t) = time(word) {
                            match last {
                                None => last = Some(t),
                                Some(_) => wait = Some(t),
                            }
                        } else if let Some(e) = Ease::read(word) {
                            ease = Some(e);
                        } else if word != "allow-discrete" && word != "normal" {
                            named = word;
                        }
                    }
                    self.turns.push(named.to_string());
                    self.turn_lasts.push(last.unwrap_or(0.0));
                    self.turn_waits.push(wait.unwrap_or(0.0));
                    self.turn_eases.push(ease.unwrap_or(EASE));
                }
            }
            _ => {}
        }
    }

    /// Whether anything is to go over from one value to another.
    fn turns(&self) -> bool {
        let any = |all: &[f64]| all.iter().any(|v| *v > 0.0);
        any(&self.turn_lasts) || any(&self.turn_waits)
    }

    /// How long, how late and by which curve property `name` goes over.
    fn turn_of(&self, name: &str) -> Option<(f64, f64, Ease)> {
        let covers = |p: &str| {
            p == "all"
                || p == name
                || name
                    .strip_prefix(p)
                    .is_some_and(|rest| rest.starts_with('-'))
                || (name == "background" && p == "background-color")
                || (name == "border" && p == "border-color")
        };
        let at = match self.turns.is_empty() {
            true => 0,
            false => self.turns.iter().rposition(|p| covers(p))?,
        };
        let last = of(&self.turn_lasts, at, 0.0);
        let wait = of(&self.turn_waits, at, 0.0);
        (last.max(0.0) + wait > 0.0).then(|| (last, wait, of(&self.turn_eases, at, EASE)))
    }
}

/// One step of `@keyframes`: where in it, and what is said there.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    at: f32,
    ease: Option<Ease>,
    decls: Vec<Decl>,
}

/// The steps of one `@keyframes`, each with its selector and declarations.
pub fn steps(all: Vec<(String, Vec<Decl>)>) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    for (places, decls) in all {
        let ease = decls.iter().rev();
        let ease = ease
            .filter(|d| d.name == "animation-timing-function")
            .find_map(|d| Ease::read(&d.value.to_ascii_lowercase()));
        let decls: Vec<Decl> = decls
            .into_iter()
            .filter(|d| !d.important && !d.name.starts_with("animation"))
            .collect();
        for place in places.split(',') {
            let at = match place.trim().to_ascii_lowercase().as_str() {
                "from" => 0.0,
                "to" => 1.0,
                other => match number(other) {
                    Some((v, "%")) if (0.0..=100.0).contains(&v) => v / 100.0,
                    _ => continue,
                },
            };
            if out.len() < 1000 {
                out.push(Step {
                    at,
                    ease: ease.clone(),
                    decls: decls.clone(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    out
}

/// Something the page's scripts may want to hear of.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub key: u32,
    /// `animationend`, `transitionend`, …
    pub kind: &'static str,
    /// The `@keyframes` or the property.
    pub name: String,
    /// `::before` or `::after`, or nothing.
    pub part: &'static str,
    /// How long it had gone on, in seconds.
    pub gone: f64,
}

/// One animation under way on one element.
#[derive(Debug, Clone)]
struct Run {
    name: Rc<str>,
    begun: f64,
    /// When it was made to stand still.
    stood: Option<f64>,
    /// How many times it has been told to have begun anew; the end is told last.
    told: Option<f64>,
    ended: bool,
}

/// One value on its way to another.
#[derive(Debug, Clone)]
struct Turning {
    name: &'static str,
    from: String,
    to: String,
    begun: f64,
    last: f64,
    wait: f64,
    ease: Ease,
    told: bool,
}

/// What is known of one element.
#[derive(Debug, Default)]
struct Own {
    seen: u32,
    runs: Vec<Run>,
    /// What was said of it before, where something may go over.
    was: Option<Vec<(&'static str, String)>>,
    ink: Option<Ink>,
    turning: Vec<Turning>,
}

/// Something that moves: whose, when it looks otherwise next, and when it ends or begins.
#[derive(Debug, Clone, Copy)]
struct Wait {
    key: u32,
    next: f64,
    rest: f64,
}

/// All that moves on a page.
#[derive(Debug, Default)]
pub struct Moves {
    now: Cell<f64>,
    pass: Cell<u32>,
    all: RefCell<BTreeMap<(u32, u8), Own>>,
    told: RefCell<Vec<Told>>,
    waits: RefCell<Vec<Wait>>,
    /// Whether scripts may show what is hidden at first.
    pub scripted: Cell<bool>,
}

/// The state of what moves has no part in whether two pages' fields are the same.
impl PartialEq for Moves {
    fn eq(&self, _: &Moves) -> bool {
        true
    }
}

impl Eq for Moves {}

/// What goes over from one value to another when `transition` says so.
const TURNED: &[&str] = &[
    "opacity",
    "transform",
    "translate",
    "rotate",
    "scale",
    "color",
    "background",
    "background-color",
    "background-position",
    "background-size",
    "border",
    "border-color",
    "border-top-color",
    "border-right-color",
    "border-bottom-color",
    "border-left-color",
    "border-width",
    "border-radius",
    "outline-color",
    "box-shadow",
    "text-shadow",
    "width",
    "height",
    "max-width",
    "max-height",
    "min-width",
    "min-height",
    "top",
    "right",
    "bottom",
    "left",
    "inset",
    "margin",
    "margin-top",
    "margin-right",
    "margin-bottom",
    "margin-left",
    "padding",
    "padding-top",
    "padding-right",
    "padding-bottom",
    "padding-left",
    "visibility",
    "font-size",
    "letter-spacing",
    "line-height",
    "gap",
    "flex-basis",
    "flex-grow",
    "grid-template-rows",
    "grid-template-columns",
    "fill",
    "stroke",
    "stroke-dashoffset",
    "stroke-dasharray",
    "stroke-width",
];

fn part_number(beside: Option<Beside>) -> (u8, &'static str) {
    match beside {
        Some(Beside::Before) => (1, "::before"),
        Some(Beside::After) => (2, "::after"),
        Some(Beside::Letter) => (3, "::first-letter"),
        Some(Beside::Marker) => (4, "::marker"),
        Some(Beside::Placeholder) => (5, "::placeholder"),
        Some(Beside::Button) => (6, "::file-selector-button"),
        None => (0, ""),
    }
}

/// Where the `@keyframes` of a page are found.
pub trait Named {
    fn steps(&self, name: &str) -> Option<Rc<Vec<Step>>>;
}

impl Moves {
    pub fn now(&self) -> f64 {
        self.now.get()
    }

    pub fn set_now(&self, now: f64) {
        if self.now.get() == 0.0 {
            // What was looked at before anyone said what time it is begins now.
            self.all.borrow_mut().clear();
            self.told.borrow_mut().clear();
        }
        self.now.set(now.max(self.now.get()));
    }

    /// The page is about to be laid out.
    pub fn begin(&self) {
        self.pass.set(self.pass.get().wrapping_add(1));
        self.waits.borrow_mut().clear();
    }

    /// It has been: what was not come across is not shown, and begins anew if it is again.
    pub fn end(&self) {
        let pass = self.pass.get();
        self.all.borrow_mut().retain(|_, own| own.seen == pass);
    }

    /// What there is to tell since last asked.
    pub fn told(&self) -> Vec<Told> {
        core::mem::take(&mut self.told.borrow_mut())
    }

    pub fn is_telling(&self) -> bool {
        !self.told.borrow().is_empty()
    }

    /// When the page looks otherwise next. What is not `seen` does so only when it is over.
    pub fn due(&self, seen: impl Fn(u32) -> bool) -> f64 {
        let waits = self.waits.borrow();
        let each = waits.iter().map(|w| match w.next < w.rest && !seen(w.key) {
            true => w.rest,
            false => w.next,
        });
        each.fold(f64::INFINITY, f64::min)
    }

    /// What is to be said of an element beyond what its rules say, since something of it is
    /// on its way. `look` is how the rules have it, and `said` all of them say.
    pub fn say(
        &self,
        (key, beside): (u32, Option<Beside>),
        look: &Look,
        said: &dyn Fn(&str) -> Option<String>,
        named: &dyn Named,
    ) -> Vec<Decl> {
        let Some(moving) = look.moving.as_deref() else {
            return Vec::new();
        };
        let (part, part_name) = part_number(beside);
        let mut all = self.all.borrow_mut();
        if look.display == Display::None {
            all.remove(&(key, part));
            return Vec::new();
        }
        let named_any = moving.names.iter().any(|n| &**n != "none");
        if (!named_any && !moving.turns()) || all.len() >= MOST {
            all.remove(&(key, part));
            return Vec::new();
        }
        let own = all.entry((key, part)).or_default();
        own.seen = self.pass.get();
        let mut out = Vec::new();
        let tell = |kind, name: &str, gone: f64| {
            let mut told = self.told.borrow_mut();
            if told.len() < 2000 {
                told.push(Told {
                    key,
                    kind,
                    name: name.to_string(),
                    part: part_name,
                    gone: gone / 1000.0,
                });
            }
        };
        self.turn(own, key, moving, look, said, &tell, &mut out);
        self.run(own, key, moving, look, said, named, &tell, &mut out);
        out
    }

    fn wait(&self, key: u32, next: f64, rest: f64) {
        self.waits.borrow_mut().push(Wait { key, next, rest });
    }

    /// `transition`.
    #[allow(clippy::too_many_arguments)]
    fn turn(
        &self,
        own: &mut Own,
        key: u32,
        moving: &Moving,
        look: &Look,
        said: &dyn Fn(&str) -> Option<String>,
        tell: &dyn Fn(&'static str, &str, f64),
        out: &mut Vec<Decl>,
    ) {
        let now = self.now.get();
        if !moving.turns() {
            (own.was, own.ink) = (None, None);
            own.turning.clear();
            return;
        }
        let is: Vec<(&'static str, String)> = TURNED
            .iter()
            .filter_map(|name| Some((*name, said(name)?)))
            .collect();
        if own.was.as_ref() != Some(&is) {
            let was = own.was.replace(is);
            let old_ink = own.ink.replace(look.ink);
            let is = own.was.as_ref().map_or(&[][..], |v| v);
            if let Some(was) = was {
                let find = |all: &[(&str, String)], name: &str, ink: Option<Ink>| {
                    let own = all.iter().find(|v| v.0 == name).map(|v| v.1.clone());
                    own.or_else(|| match name {
                        "color" => ink.map(colour),
                        _ => first_of(name).map(str::to_string),
                    })
                };
                for name in TURNED {
                    let has = |all: &[(&'static str, String)]| all.iter().any(|v| v.0 == *name);
                    if !has(&was) && !has(is) {
                        continue;
                    }
                    let (a, b) = (find(&was, name, old_ink), find(is, name, Some(look.ink)));
                    let (Some(a), Some(b)) = (a, b) else {
                        own.turning.retain(|t| t.name != *name);
                        continue;
                    };
                    if a == b {
                        continue;
                    }
                    let under_way = own.turning.iter().position(|t| t.name == *name);
                    let under_way = under_way.map(|n| own.turning.remove(n));
                    let Some((mut last, mut wait, ease)) = moving.turn_of(name) else {
                        continue;
                    };
                    let mut from = a;
                    if let Some(old) = under_way {
                        let part = old.part(now);
                        // Back where it came from it takes as long as it had gone on.
                        if old.from == b && last > 0.0 {
                            last *= f64::from(part.clamp(0.05, 1.0));
                            wait = wait.min(0.0);
                        }
                        from = between(name, &old.from, &old.to, part, look.ink).unwrap_or(from);
                    }
                    if between(name, &from, &b, 0.5, look.ink).is_none() {
                        continue;
                    }
                    tell("transitionrun", name, 0.0);
                    own.turning.push(Turning {
                        name,
                        from,
                        to: b,
                        begun: now,
                        last: last.max(0.0),
                        wait,
                        ease,
                        told: false,
                    });
                }
            }
        }
        own.turning.retain_mut(|t| {
            let gone = now - t.begun - t.wait;
            if gone >= 0.0 && !core::mem::replace(&mut t.told, true) {
                tell("transitionstart", t.name, 0.0);
            }
            if gone >= t.last {
                tell("transitionend", t.name, t.last);
                return false;
            }
            let end = t.begun + t.wait + t.last;
            match gone < 0.0 {
                true => self.wait(key, t.begun + t.wait, t.begun + t.wait),
                false => self.wait(key, (now + FRAME).min(end), end),
            }
            let value = between(t.name, &t.from, &t.to, t.part(now), look.ink);
            out.extend(value.map(|value| Decl {
                name: t.name.to_string(),
                value,
                important: true,
            }));
            true
        });
    }

    /// `animation`.
    #[allow(clippy::too_many_arguments)]
    fn run(
        &self,
        own: &mut Own,
        key: u32,
        moving: &Moving,
        look: &Look,
        said: &dyn Fn(&str) -> Option<String>,
        named: &dyn Named,
        tell: &dyn Fn(&'static str, &str, f64),
        out: &mut Vec<Decl>,
    ) {
        let now = self.now.get();
        let mut old = core::mem::take(&mut own.runs);
        for (n, name) in moving.names.iter().enumerate() {
            let Some(steps) = named.steps(name).filter(|s| !s.is_empty()) else {
                continue;
            };
            let stands = of(&moving.stands, n, false);
            let mut run = match old.iter().position(|r| r.name == *name) {
                Some(at) => old.remove(at),
                None => Run {
                    name: name.clone(),
                    begun: now,
                    stood: None,
                    told: None,
                    ended: false,
                },
            };
            match (stands, run.stood) {
                (true, None) => run.stood = Some(now),
                (false, Some(from)) => {
                    run.begun += now - from;
                    run.stood = None;
                }
                _ => {}
            }
            let last = of(&moving.lasts, n, 0.0).max(0.0);
            let wait = of(&moving.waits, n, 0.0);
            let times = of(&moving.times, n, 1.0);
            let (alternates, backwards) = of(&moving.ways, n, (false, false));
            let (before, after) = of(&moving.holds, n, (false, false));
            let gone = run.stood.unwrap_or(now) - run.begun - wait;
            let whole = match last > 0.0 {
                true => last * times,
                false => 0.0,
            };
            let over = gone >= whole || moving.ended;
            let begins = run.begun + wait;
            if gone < 0.0 && !moving.ended {
                if run.stood.is_none() {
                    self.wait(key, begins, begins);
                }
                own.runs.push(run);
                if !before {
                    continue;
                }
            } else {
                let turn = if last > 0.0 {
                    (gone / last).min(1e9)
                } else {
                    0.0
                };
                let turn = f64::from(turn.max(0.0) as u32);
                match run.told {
                    None => tell("animationstart", name, (-wait).clamp(0.0, whole.max(0.0))),
                    Some(t) if t < turn && !over => tell("animationiteration", name, turn * last),
                    _ => {}
                }
                run.told = Some(turn);
                if over && !core::mem::replace(&mut run.ended, true) {
                    tell("animationend", name, whole);
                }
                run.ended &= over;
                if !over && run.stood.is_none() {
                    self.wait(key, (now + FRAME).min(begins + whole), begins + whole);
                }
                own.runs.push(run);
                if over && !(after || moving.ended) {
                    continue;
                }
            }
            // How far into which of its times it is.
            let gone = gone.clamp(0.0, whole);
            let all = match last > 0.0 {
                true => gone / last,
                false if over => times,
                false => 0.0,
            };
            let all = if moving.ended { 1.0 } else { all.min(1e9) };
            let mut turn = all as u32;
            let mut part = all - f64::from(turn);
            if over && part == 0.0 && turn > 0 {
                (turn, part) = (turn - 1, 1.0);
            }
            if backwards != (alternates && turn % 2 == 1) {
                part = 1.0 - part;
            }
            let ease = of(&moving.eases, n, EASE);
            step_in(&steps, part as f32, &ease, look, said, out);
        }
    }
}

impl Turning {
    fn part(&self, now: f64) -> f32 {
        let gone = now - self.begun - self.wait;
        let part = if self.last > 0.0 {
            gone / self.last
        } else {
            1.0
        };
        self.ease.at(part.clamp(0.0, 1.0) as f32)
    }
}

/// What the steps say when so much of them has gone.
fn step_in(
    steps: &[Step],
    part: f32,
    ease: &Ease,
    look: &Look,
    said: &dyn Fn(&str) -> Option<String>,
    out: &mut Vec<Decl>,
) {
    let mut names: Vec<&str> = Vec::new();
    for step in steps {
        for d in &step.decls {
            if !names.contains(&d.name.as_str()) {
                names.push(&d.name);
            }
        }
    }
    for name in names {
        let value = |step: &Step| {
            let d = step.decls.iter().rfind(|d| d.name == name)?;
            match d.value.contains("var(") {
                true => filled(&d.value, &look.names),
                false => Some(d.value.clone()),
            }
        };
        let has = |step: &&Step| step.decls.iter().any(|d| d.name == name);
        let before = steps.iter().rfind(|s| s.at <= part && has(s));
        let after = steps.iter().find(|s| s.at > part && has(s));
        // Where a step says nothing of it, it is as it would be without.
        let own = || {
            said(name).or_else(|| match name {
                "color" => Some(colour(look.ink)),
                _ => first_of(name).map(str::to_string),
            })
        };
        let (from, a) = before.map_or_else(|| (0.0, own()), |s| (s.at, value(s)));
        let (to, b) = match after {
            Some(s) => (s.at, value(s)),
            None if from < 1.0 => (1.0, own()),
            None => (1.0, None),
        };
        let ease = before.and_then(|s| s.ease.as_ref()).unwrap_or(ease);
        let t = match to > from {
            true => ease.at((part - from) / (to - from)),
            false => 0.0,
        };
        let value = match (a, b) {
            (Some(a), Some(b)) => match between(name, &a, &b, t, look.ink) {
                Some(v) => v,
                None if t < 0.5 => a,
                None => b,
            },
            (Some(v), None) => v,
            (None, Some(v)) if t >= 0.5 => v,
            _ => continue,
        };
        out.push(Decl {
            name: name.to_string(),
            value,
            important: false,
        });
    }
}

/// A value taken apart.
#[derive(Debug, Clone, PartialEq)]
enum Item {
    Num(f32, String),
    Colour(Ink),
    Word(String),
    /// A function, with what it holds; its commas are words.
    Call(String, Vec<Item>),
}

fn items(text: &str, current: Ink) -> Vec<Item> {
    let mut out = Vec::new();
    for (n, part) in split_top(text, ',').into_iter().enumerate() {
        if n > 0 {
            out.push(Item::Word(",".to_string()));
        }
        for (m, half) in split_top(part, '/').into_iter().enumerate() {
            if m > 0 {
                out.push(Item::Word("/".to_string()));
            }
            out.extend(split_top(half, ' ').into_iter().map(|w| item(w, current)));
        }
    }
    out
}

fn item(word: &str, current: Ink) -> Item {
    if let Some((v, unit)) = number(word)
        && !unit.contains(['(', ' '])
    {
        return Item::Num(v, unit.to_ascii_lowercase());
    }
    if let Some(ink) = ink(word, current) {
        return Item::Colour(ink);
    }
    if let Some((name, inner)) = word.split_once('(')
        && let Some(inner) = inner.strip_suffix(')')
        && !matches!(
            name,
            "url" | "calc" | "min" | "max" | "clamp" | "var" | "env"
        )
    {
        return Item::Call(name.to_ascii_lowercase(), items(inner, current));
    }
    Item::Word(word.to_string())
}

fn write(all: &[Item]) -> String {
    let mut out = String::new();
    for one in all {
        if !out.is_empty() && *one != Item::Word(",".to_string()) {
            out.push(' ');
        }
        match one {
            Item::Num(v, unit) => {
                out += &told(*v);
                out += unit;
            }
            Item::Colour(ink) => out += &colour(*ink),
            Item::Word(word) => out += word,
            Item::Call(name, inner) => out += &format!("{name}({})", write(inner)),
        }
    }
    out
}

/// What does nothing, of the kind that `other` is: no move, no turn, as large as it is.
fn nothing(other: &[Item], one: f32) -> Vec<Item> {
    let each = other.iter().map(|item| match item {
        Item::Num(_, unit) => {
            let v = if unit == "%" { one * 100.0 } else { one };
            Item::Num(v, unit.clone())
        }
        Item::Colour(ink) => Item::Colour(Ink { a: 0, ..*ink }),
        Item::Word(word) => Item::Word(word.clone()),
        Item::Call(name, inner) if name.starts_with("matrix") => {
            let sides = if inner.len() > 12 { 4 } else { 2 };
            let mut n = 0;
            let inner = inner.iter().map(|i| match i {
                Item::Num(..) => {
                    // The numbers down the middle of it are one, the others zero.
                    let on = match sides {
                        4 => n % 5 == 0,
                        _ => n == 0 || n == 3,
                    };
                    n += 1;
                    Item::Num(f32::from(u8::from(on)), String::new())
                }
                other => other.clone(),
            });
            Item::Call(name.clone(), inner.collect())
        }
        Item::Call(name, inner) => {
            let shows = ["scale", "brightness", "contrast", "saturate", "opacity"];
            let one = shows.iter().any(|s| name.starts_with(s));
            Item::Call(name.clone(), nothing(inner, f32::from(u8::from(one))))
        }
    });
    each.collect()
}

fn mix(a: &[Item], b: &[Item], t: f32) -> Option<Vec<Item>> {
    if a.len() != b.len() {
        return None;
    }
    let each = a.iter().zip(b).map(|(a, b)| {
        Some(match (a, b) {
            (Item::Num(x, u), Item::Num(y, v)) => {
                let unit = match (u == v, *x == 0.0 && u.is_empty(), *y == 0.0 && v.is_empty()) {
                    (true, ..) | (_, _, true) => Some(u),
                    (_, true, _) => Some(v),
                    _ => None,
                };
                match unit {
                    Some(unit) => Item::Num(x + (y - x) * t, unit.clone()),
                    None => sum(
                        &write(core::slice::from_ref(a)),
                        &write(core::slice::from_ref(b)),
                        t,
                    ),
                }
            }
            (Item::Colour(a), Item::Colour(b)) => Item::Colour(blended(*a, *b, t)),
            (Item::Word(a), Item::Word(b)) if a == b => Item::Word(a.clone()),
            (Item::Call(n, a), Item::Call(m, b)) if n == m => Item::Call(n.clone(), mix(a, b, t)?),
            (Item::Word(w), Item::Num(..)) | (Item::Num(..), Item::Word(w))
                if w.contains("calc(") =>
            {
                sum(
                    &write(core::slice::from_ref(a)),
                    &write(core::slice::from_ref(b)),
                    t,
                )
            }
            _ => return None,
        })
    });
    each.collect()
}

/// Two lengths that are not counted the same way, each with its part.
fn sum(a: &str, b: &str, t: f32) -> Item {
    let zero = |v: &str| match v {
        "0" => "0px".to_string(),
        v => v.to_string(),
    };
    Item::Word(format!(
        "calc({} * {} + {} * {})",
        zero(a),
        told(1.0 - t),
        zero(b),
        told(t)
    ))
}

/// Between two colours, where one that is hardly seen has little to say.
fn blended(a: Ink, b: Ink, t: f32) -> Ink {
    let (x, y) = (f32::from(a.a) * (1.0 - t), f32::from(b.a) * t);
    let all = x + y;
    if all <= 0.0 {
        return Ink { a: 0, ..b };
    }
    let of = |a: u8, b: u8| super::value::round((f32::from(a) * x + f32::from(b) * y) / all);
    let of = |a: u8, b: u8| of(a, b).clamp(0, 255) as u8;
    Ink {
        r: of(a.r, b.r),
        g: of(a.g, b.g),
        b: of(a.b, b.b),
        a: super::value::round(all).clamp(0, 255) as u8,
    }
}

/// The value of property `name` when it is `t` of the way from `a` to `b`; `None` where
/// there is nothing between the two.
pub fn between(name: &str, a: &str, b: &str, t: f32, current: Ink) -> Option<String> {
    let (a, b) = (a.trim(), b.trim());
    if t == 0.0 {
        // Only whether there is a way is of interest then.
        between(name, a, b, 0.5, current)?;
        return Some(a.to_string());
    }
    if t == 1.0 {
        return Some(b.to_string());
    }
    if a.eq_ignore_ascii_case(b) {
        return Some(b.to_string());
    }
    if name == "visibility" {
        // Seen as long as either is.
        let seen = |v: &str| v.eq_ignore_ascii_case("visible");
        return (seen(a) || seen(b)).then(|| "visible".to_string());
    }
    let none = |v: &str| v.eq_ignore_ascii_case("none");
    let one = f32::from(u8::from(name == "scale"));
    let bare = matches!(
        name,
        "transform" | "translate" | "rotate" | "scale" | "box-shadow" | "text-shadow" | "filter"
    );
    let (mut x, mut y) = (items(a, current), items(b, current));
    if none(a) || none(b) {
        if !bare || (none(a) && none(b)) {
            return None;
        }
        match none(a) {
            true => x = nothing(&y, one),
            false => y = nothing(&x, one),
        }
    }
    if let Some(all) = mix(&x, &y, t) {
        return Some(write(&all));
    }
    if name != "transform" {
        return None;
    }
    // Where the steps are not the same the one is undone while the other is done.
    let calls = |all: &[Item]| all.iter().all(|i| matches!(i, Item::Call(..)));
    if !calls(&x) || !calls(&y) {
        return None;
    }
    let mut out = mix(&x, &nothing(&x, 0.0), t)?;
    out.extend(mix(&nothing(&y, 0.0), &y, t)?);
    Some(write(&out))
}
