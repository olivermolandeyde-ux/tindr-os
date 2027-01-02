// SPDX-License-Identifier: Apache-2.0
//! Style sheets as they are found out in the world: selectors, `@media`, `@layer`, nested
//! rules. Nothing here gives up: a rule that cannot be read is passed over, and the rest
//! of the sheet counts. Values are kept as text; [`super::look`] reads them.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::Cell;
use core::cmp::Reverse;

use super::dom::{Dom, Marks, mark};
use super::faults::{OVER, UNDER};
use super::letters;

/// The most rules kept of all of a page's sheets.
const MOST_RULES: usize = 30_000;
/// How deep rules, and selectors inside selectors, are followed.
const DEEPEST: usize = 12;
/// The most steps one selector may take to find out whether it fits an element.
const MOST_STEPS: u32 = 4_000;
/// The most steps for all selectors and elements of a page. Past them only selectors that
/// speak of the element alone are looked at: the page is plainer, but it comes.
const MOST_IN_ALL: u32 = 6_000_000;

/// Attributes no page can write. Told of an element that casts a shadow, and of one that is part of another shadow than
/// what it stands in: the key of what casts it.
pub const HOST: &str = "\u{1}host";
pub const SHADE: &str = "\u{1}shade";
/// Told of an element of the page's own that no script has said what is.
pub const UNKNOWN: &str = "\u{1}unknown";
/// Told of a dialog that keeps from all else.
pub const MODAL: &str = "\u{1}modal";
/// And of a popover that is shown.
pub const POPPED: &str = "\u{1}popped";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

/// What a rule draws beside the element itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Beside {
    Before,
    After,
    /// The first letter of what is in it.
    Letter,
    /// The mark before an item.
    Marker,
    /// The words a field shows while nothing is written in it.
    Placeholder,
    /// The button of a field for files.
    Button,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Compare {
    Is,
    Has,
    /// One of the words of the value, a language, its start, its end, anywhere in it.
    Word,
    Dash,
    Starts,
    Ends,
    Within,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Simple {
    Tag(String),
    Id(String),
    Class(String),
    Attr(String, Compare, String, bool),
    Root,
    Empty,
    /// Every `a`th from `b`, counted from the end, among those of its own kind.
    Nth(i32, i32, bool, bool),
    Not(Vec<Selector>),
    /// With its weight or, as `:where`, with none.
    Any(Vec<Selector>, bool),
    Has(Vec<Selector>),
    Link,
    Checked,
    /// `:placeholder-shown`.
    Unwritten,
    /// `:focus`, or with all inside, `:focus-within`.
    Focus(bool),
    Disabled,
    /// Every `a`th from `b` of those that fit any of these, counted from the end or not.
    NthOf(i32, i32, bool, Vec<Selector>),
    /// What a field is, or what has been put in it.
    Field(Asks),
    /// `:lang()`, and `:dir()` with whether it is from right to left.
    Lang(Vec<String>),
    Dir(bool),
    /// `:open` and `:target`.
    Open,
    Target,
    /// `:hover`, `:modal` and `:popover-open`.
    Hover,
    Modal,
    Popped,
    /// `:scope`.
    Scope,
    /// `:host`, with what is asked of it, and `:host-context()`.
    Host(Vec<Selector>),
    HostIn(Vec<Selector>),
    /// `:defined`.
    Defined,
    Always,
    Never,
}

/// What can be asked of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    Required,
    Optional,
    Written,
    ReadOnly,
    Enabled,
    Valid,
    Invalid,
    /// What is written is between the ends the page sets, or is not.
    Within,
    Outside,
    Unsettled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Join {
    Inside,
    Child,
    Next,
    Later,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    /// From the element itself and outwards; each with how it stands to the one before.
    parts: Vec<(Join, Vec<Simple>)>,
    beside: Option<Beside>,
    through: Option<Box<Through>>,
}

/// What lies on the other side of the edge of a shadow from the rest of a selector.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Through {
    /// `::slotted()`: what is put in the place the rest speaks of.
    Slotted(Vec<Selector>),
    /// `::part()`: the names it must have in the shadow of what the rest speaks of, and
    /// what else is asked of it.
    Part(Vec<String>, Vec<Simple>),
}

/// The weight of a selector: names, then classes, then tags.
type Weight = (u16, u16, u16);

/// One condition of `@media`, by CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asked {
    WidthFrom(f32),
    WidthTo(f32),
    HeightFrom(f32),
    HeightTo(f32),
    Known(bool),
}

/// Any of these groups, each with all of its conditions, and whether it is turned round.
type Query = Vec<(bool, Vec<Asked>)>;

#[derive(Debug, Clone)]
struct Rule {
    selectors: Rc<[(Selector, Weight)]>,
    /// For each selector, the names that must be found around the element.
    needs: Rc<[Marks]>,
    decls: Rc<[Decl]>,
    /// Those of them that are `!important`, when there are any.
    heavy: Option<Rc<[Decl]>>,
    media: Vec<u16>,
    layer: u16,
    /// Which shadows it counts in.
    group: u16,
}

/// Sheets that have been read, each by itself: a page that puts in one more has not all of
/// them read anew.
#[derive(Debug, Default)]
pub struct Shelf {
    /// By what they say and where they are from, with which round they were last asked for in.
    read: BTreeMap<(Rc<str>, String), (u32, Rc<Sheets>)>,
    round: u32,
}

/// A sheet as it stands on a page.
#[derive(Debug, Clone)]
pub struct Put<'a> {
    pub text: &'a Rc<str>,
    pub from: &'a str,
    /// What casts the shadows it stands in; nothing for one of the page itself.
    pub hosts: &'a [u32],
    /// What it counts under, as an `@import` says it, the outermost first.
    pub within: Vec<&'a str>,
}

/// How much text the shelf may hold that the page no longer has.
const MOST_IDLE: usize = 512 << 10;

impl Shelf {
    /// All of these together, in this order.
    pub fn together<'a>(&mut self, all: impl IntoIterator<Item = Put<'a>>) -> Sheets {
        self.round += 1;
        let mut sheets = Sheets::default();
        for Put {
            text,
            from,
            hosts,
            within,
        } in all
        {
            let held = self.read.entry((text.clone(), from.to_string()));
            let held = held.or_insert_with(|| {
                let mut one = Sheets::default();
                one.add_from(text, from);
                one.answers = Default::default();
                (0, Rc::new(one))
            });
            held.0 = self.round;
            sheets.join(&held.1, hosts, &within);
        }
        // Of what the page no longer has a little is kept, the last of it first: it may
        // come back.
        let mut idle: Vec<(u32, usize)> = self
            .read
            .iter()
            .filter(|(_, held)| held.0 != self.round)
            .map(|((text, _), held)| (held.0, text.len() + 1024))
            .collect();
        idle.sort_unstable_by(|a, b| b.cmp(a));
        let mut room = MOST_IDLE;
        let over = idle.into_iter().find(|(_, size)| {
            let fits = *size <= room;
            room = room.saturating_sub(*size);
            !fits
        });
        if let Some((round, _)) = over {
            self.read.retain(|_, held| held.0 > round);
        }
        sheets
    }

    /// How much text it holds.
    pub fn held(&self) -> usize {
        self.read.keys().map(|(text, _)| text.len()).sum()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Sheets {
    /// The fonts the sheets bring along.
    pub faces: Vec<letters::Rule>,
    from: String,
    /// Names that are handed down or not, and what they are where nobody has said.
    pub registered: Rc<Registered>,
    /// It is the browser's own sheet, which is known to be right.
    own: bool,
    /// Which declarations were found to be valid.
    answers: super::grammar::Answers,
    /// The steps of what moves, by name.
    steps: BTreeMap<String, Rc<Vec<super::moves::Step>>>,
    /// Those of them that were named the older way, which count less.
    older: BTreeSet<String>,
    rules: Vec<Rule>,
    queries: Vec<Query>,
    /// Those that ask how wide a box is and not the window, and what its name is.
    boxed: BTreeMap<u16, String>,
    /// Whether any rule makes a box one to measure by.
    measured: bool,
    /// The layers by their whole names, `outer.inner`, as they were first spoken of, and
    /// how much each counts: what is in an inner one counts less than what stands beside it.
    layers: Vec<String>,
    ranks: Vec<u16>,
    /// Rules by what their last part must have, so that few are tried for each element.
    by_id: BTreeMap<Rc<str>, Vec<(u32, u16)>>,
    by_class: BTreeMap<Rc<str>, Vec<(u32, u16)>>,
    by_tag: BTreeMap<Rc<str>, Vec<(u32, u16)>>,
    other: Vec<(u32, u16)>,
    /// Those that speak of what casts the shadow, of what is put in it, and of its parts.
    of_hosts: Vec<(u32, u16)>,
    of_slotted: Vec<(u32, u16)>,
    of_parts: Vec<(u32, u16)>,
    /// The group rules are added to, how many there are, and those that count in the
    /// shadow of each element. Group 0 is that of the page itself.
    group: u16,
    groups: u16,
    by_host: BTreeMap<u32, Vec<u16>>,
    /// What else is asked of an element where it is asked whether the pointer is over it.
    hovering: Vec<Rc<[Simple]>>,
}

/// What `@property` says of a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Registration {
    pub inherits: bool,
    pub first: Option<String>,
}

pub type Registered = BTreeMap<String, Registration>;

/// What stands in a sheet outside the rules.
#[derive(Debug, Clone, Default)]
struct Place {
    media: Vec<u16>,
    layer: u16,
    /// What `&` stands for.
    parent: Option<String>,
}

/// Rules in no layer win over those in one.
const NO_LAYER: u16 = u16::MAX;
/// What the name of a layer begins with that has none.
const NAMELESS: char = '\u{1}';

/// Which queries hold for a window of this size.
#[derive(Debug, Clone, Default)]
pub struct Holding(Vec<bool>, Cell<u32>, Option<Boxes>);

/// How wide the boxes that may be asked of are, and their names, by their place.
pub type Boxes = BTreeMap<usize, (f32, Rc<str>)>;

impl Holding {
    /// How wide the boxes are, once they have been asked of.
    pub fn boxes(&self) -> Option<&Boxes> {
        self.2.as_ref()
    }

    /// From now on boxes are asked of by themselves. Whether that is new.
    pub fn ask(&mut self, boxes: Boxes) -> bool {
        let boxes = Some(boxes);
        let new = self.2 != boxes;
        self.2 = boxes;
        self.1.set(0);
        new
    }
}

/// Whether a media query holds for a window of this size.
pub fn window_is(asked: &str, width: f32, height: f32) -> bool {
    holds(&query(asked), width, height)
}

fn holds(q: &Query, width: f32, height: f32) -> bool {
    let holds = |asked: &Asked| match *asked {
        Asked::WidthFrom(from) => width >= from,
        Asked::WidthTo(to) => width <= to,
        Asked::HeightFrom(from) => height >= from,
        Asked::HeightTo(to) => height <= to,
        Asked::Known(known) => known,
    };
    q.iter()
        .any(|(turned, all)| all.iter().all(holds) != *turned)
}

impl super::moves::Named for Sheets {
    fn steps(&self, name: &str) -> Option<Rc<Vec<super::moves::Step>>> {
        self.steps.get(name).cloned()
    }
}

impl Sheets {
    pub fn count(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The browser's own, which is read each time a page is laid out.
    pub fn of_browser(text: &str) -> Self {
        let mut sheets = Sheets {
            own: true,
            ..Sheets::default()
        };
        sheets.add(text);
        sheets
    }

    /// Takes in one more sheet, after those before it.
    pub fn add(&mut self, text: &str) {
        self.add_from(text, "");
    }

    /// As [`Self::add`], for a sheet at the address `from`, which its fonts are named by.
    pub fn add_from(&mut self, text: &str, from: &str) {
        self.from = from.to_string();
        let place = Place {
            layer: NO_LAYER,
            ..Place::default()
        };
        let mut text = without_comments(text);
        // What once hid a sheet from older browsers is no part of it.
        for mark in ["<!--", "-->", "<![CDATA[", "]]>"] {
            if text.contains(mark) {
                text = text.replace(mark, " ");
            }
        }
        self.block(&text, &place, 0);
    }

    /// What a sheet stands under that was put in with these words; `None` when it does not
    /// count at all.
    fn under(&mut self, within: &[&str]) -> Option<Place> {
        let mut place = Place {
            layer: NO_LAYER,
            ..Place::default()
        };
        for when in within {
            let mut rest = when.trim();
            if let Some(after) = strip_word(rest, "layer")
                && !after.starts_with(|c: char| c.is_alphanumeric() || c == '-')
            {
                let named = after.strip_prefix('(').and_then(to_close);
                let (name, after) = named.unwrap_or(("", after));
                place.layer = self.layer(name.trim(), &place);
                rest = after.trim();
            }
            if let Some((asked, after)) = strip_word(rest, "supports(").and_then(to_close) {
                let bare = alloc::format!("({asked})");
                if !super::grammar::holds(asked) && !super::grammar::holds(&bare) {
                    return None;
                }
                rest = after.trim();
            }
            if !rest.is_empty() {
                if self.queries.len() >= usize::from(u16::MAX) {
                    return None;
                }
                place.media.push(self.queries.len() as u16);
                self.queries.push(query(rest));
            }
        }
        Some(place)
    }

    /// Puts a sheet that has been read by itself after those that are here, as if its text
    /// had been read now: in the shadows of `hosts`, if there are any, and under what
    /// `within` asks.
    pub fn join(&mut self, one: &Self, hosts: &[u32], within: &[&str]) {
        let Some(place) = self.under(within) else {
            return;
        };
        if !hosts.is_empty() {
            if self.groups == u16::MAX {
                return;
            }
            self.groups += 1;
            for host in hosts {
                self.by_host.entry(*host).or_default().push(self.groups);
            }
        }
        let group = if hosts.is_empty() { 0 } else { self.groups };
        let room = 400 - self.faces.len().min(400);
        self.faces.extend(one.faces.iter().take(room).cloned());
        if !one.registered.is_empty() {
            let names = Rc::make_mut(&mut self.registered);
            for (name, known) in one.registered.iter() {
                names.insert(name.clone(), known.clone());
            }
        }
        for (name, steps) in &one.steps {
            let older = one.older.contains(name);
            if older && self.steps.contains_key(name) || self.steps.len() >= 2000 {
                continue;
            }
            match older {
                true => self.older.insert(name.clone()),
                false => self.older.remove(name),
            };
            self.steps.insert(name.clone(), steps.clone());
        }
        // Those with no name of their own are not those of another sheet.
        let own = alloc::format!("{NAMELESS}{}_", self.layers.len());
        let names = one.layers.iter().map(|name| name.replace(NAMELESS, &own));
        let layers: Vec<u16> = names.map(|name| self.layer(&name, &place)).collect();
        let (queries, rules) = (self.queries.len(), self.rules.len());
        if queries + one.queries.len() > usize::from(u16::MAX) {
            return;
        }
        // Of more than there is room for the first count.
        let room = MOST_RULES.saturating_sub(rules);
        self.queries.extend(one.queries.iter().cloned());
        let boxed = one.boxed.iter();
        self.boxed
            .extend(boxed.map(|(at, name)| (at + queries as u16, name.clone())));
        self.measured |= one.measured;
        self.rules.extend(one.rules.iter().take(room).map(|r| {
            Rule {
                media: place
                    .media
                    .iter()
                    .copied()
                    .chain(r.media.iter().map(|m| m + queries as u16))
                    .collect(),
                layer: layers
                    .get(usize::from(r.layer))
                    .copied()
                    .unwrap_or(place.layer),
                group,
                ..r.clone()
            }
        }));
        let moved = |list: &[(u32, u16)], to: &mut Vec<(u32, u16)>| {
            let fits = list.iter().filter(|e| (e.0 as usize) < room);
            to.extend(fits.map(|e| (e.0 + rules as u32, e.1)));
        };
        for (from, to) in [
            (&one.by_id, &mut self.by_id),
            (&one.by_class, &mut self.by_class),
            (&one.by_tag, &mut self.by_tag),
        ] {
            for (name, list) in from {
                match to.get_mut(name) {
                    Some(to) => moved(list, to),
                    None => moved(list, to.entry(name.clone()).or_default()),
                }
            }
        }
        for (from, to) in [
            (&one.other, &mut self.other),
            (&one.of_hosts, &mut self.of_hosts),
            (&one.of_slotted, &mut self.of_slotted),
            (&one.of_parts, &mut self.of_parts),
        ] {
            moved(from, to);
        }
        self.hovering.extend(one.hovering.iter().cloned());
    }

    fn block(&mut self, text: &str, place: &Place, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        let mut own = Vec::new();
        let mut rest = text;
        while let Some((head, body, after)) = next_item(rest) {
            rest = after;
            let head = head.trim();
            let Some(body) = body else {
                if head.starts_with('@') {
                    self.statement(head, place);
                } else if place.parent.is_some() {
                    own.extend(declaration(head));
                }
                continue;
            };
            if head.eq_ignore_ascii_case("@font-face") {
                if self.faces.len() < 400 {
                    self.faces
                        .extend(letters::Rule::read(&declarations(body), &self.from));
                }
                continue;
            }
            // A property whose value is in braces is no rule.
            if head.starts_with("--") {
                continue;
            }
            // What is said before a rule inside this one comes before it.
            self.own(core::mem::take(&mut own), place);
            if let Some(at) = head.strip_prefix('@') {
                self.at_block(at, body, place, depth);
                continue;
            }
            let selector = match &place.parent {
                None => head.to_string(),
                Some(parent) => nested(head, parent),
            };
            let inner = Place {
                parent: Some(selector),
                ..place.clone()
            };
            self.block(body, &inner, depth + 1);
        }
        self.own(own, place);
    }

    /// What a rule says itself, up to the next one inside it.
    fn own(&mut self, mut own: Vec<Decl>, place: &Place) {
        if !self.from.is_empty() {
            for d in own
                .iter_mut()
                .filter(|d: &&mut Decl| d.value.contains("url("))
            {
                d.value = super::pictures::told(&d.value, &self.from);
            }
        }
        if let Some(selector) = &place.parent
            && !own.is_empty()
        {
            self.rule(selector, own, place);
        }
    }

    fn statement(&mut self, head: &str, place: &Place) {
        if let Some(rest) = strip_word(head, "@layer") {
            for name in rest.split(',') {
                self.layer(name.trim(), place);
            }
        }
    }

    /// The layer `name`, which may be one inside others, in that of `place`.
    fn layer(&mut self, name: &str, place: &Place) -> u16 {
        let mut whole = match self.layers.get(usize::from(place.layer)) {
            Some(around) => alloc::format!("{around}."),
            None => String::new(),
        };
        match name {
            "" => whole += &alloc::format!("{NAMELESS}{}", self.layers.len()),
            name => whole += name,
        }
        let mut found = NO_LAYER;
        let ends = whole.match_indices('.').map(|m| m.0);
        let ends: Vec<usize> = ends.chain([whole.len()]).collect();
        for end in ends {
            let at = self.layers.iter().position(|l| *l == whole[..end]);
            let at = at.unwrap_or_else(|| {
                self.layers.push(whole[..end].to_string());
                self.layers.len() - 1
            });
            found = at.min(usize::from(NO_LAYER) - 1) as u16;
        }
        if self.ranks.len() < self.layers.len() {
            self.rank();
        }
        found
    }

    /// Finds how much each layer counts: after all that are in it, and after those that came
    /// before it in the same one.
    fn rank(&mut self) {
        let place = |name: &str| self.layers.iter().position(|l| l == name);
        let key = |name: &String| -> Vec<usize> {
            let ends = name.match_indices('.').map(|m| m.0).chain([name.len()]);
            let each = ends.map(|end| place(&name[..end]).unwrap_or(0));
            each.chain([usize::MAX]).collect()
        };
        let mut order: Vec<(Vec<usize>, usize)> = Vec::new();
        for (at, name) in self.layers.iter().enumerate() {
            order.push((key(name), at));
        }
        order.sort();
        self.ranks = alloc::vec![0; self.layers.len()];
        for (rank, (_, at)) in order.into_iter().enumerate() {
            self.ranks[at] = rank.min(usize::from(NO_LAYER) - 1) as u16;
        }
    }

    fn at_block(&mut self, head: &str, body: &str, place: &Place, depth: usize) {
        let end = head
            .find(|c: char| !c.is_ascii_alphabetic() && c != '-')
            .unwrap_or(head.len());
        let (kind, rest) = (head[..end].to_ascii_lowercase(), head[end..].trim());
        if kind.ends_with("keyframes") {
            let name = rest.trim_matches(['"', '\'']).to_string();
            // The older name for it counts only where there is no other.
            let older = kind.starts_with('-') && self.steps.contains_key(&name);
            if !older && self.steps.len() < 2000 {
                let mut all = Vec::new();
                let mut left = body;
                while let Some((head, body, after)) = next_item(left) {
                    left = after;
                    all.extend(body.map(|b| (head.trim().to_string(), declarations(b))));
                }
                if kind.starts_with('-') {
                    self.older.insert(name.clone());
                } else {
                    self.older.remove(&name);
                }
                self.steps.insert(name, Rc::new(super::moves::steps(all)));
            }
            return;
        }
        if kind == "property" && rest.starts_with("--") {
            let all = declarations(body);
            let said = |name: &str| {
                let all = all.iter().filter(|d| d.name == name);
                all.map(|d| d.value.trim()).next_back()
            };
            // One that does not say all it has to is none.
            let any = said("syntax").map(|s| s.trim_matches(['"', '\'']).trim() == "*");
            let first = said("initial-value").is_some();
            if said("inherits").is_none() || !any.is_some_and(|any| any || first) {
                return;
            }
            let known = Registration {
                inherits: said("inherits") != Some("false"),
                first: said("initial-value").map(String::from),
            };
            let names = Rc::make_mut(&mut self.registered);
            if names.len() < 2000 {
                names.insert(rest.trim().to_string(), known);
            }
            return;
        }
        let mut inner = place.clone();
        match kind.as_str() {
            "media" | "container" => {
                let from = rest.find('(').filter(|_| kind == "container").unwrap_or(0);
                if self.queries.len() >= usize::from(u16::MAX) {
                    return;
                }
                if kind == "container" {
                    let name = rest[..from].trim().trim_end_matches("not").trim();
                    self.boxed
                        .insert(self.queries.len() as u16, name.to_string());
                }
                inner.media.push(self.queries.len() as u16);
                self.queries.push(query(&rest[from..]));
            }
            "supports" => {
                if !super::grammar::holds(rest) {
                    return;
                }
            }
            "layer" => inner.layer = self.layer(rest, place),
            "scope" | "document" | "starting-style" => return,
            _ => return,
        }
        // Inside a rule the declarations are that rule's own.
        self.block(body, &inner, depth + 1);
    }

    fn rule(&mut self, head: &str, mut decls: Vec<Decl>, place: &Place) {
        if self.rules.len() >= MOST_RULES {
            return;
        }
        if !self.own {
            decls.retain(|d| self.answers.is_valid(&d.name, &d.value));
        }
        // A box that others may measure themselves by has to be measured.
        self.measured |= decls.iter().any(|d| d.name.starts_with("container"));
        // One that cannot be read takes the others with it.
        let Some(all) = read_selectors(head) else {
            return;
        };
        let selectors: Vec<(Selector, Weight)> = all
            .into_iter()
            .map(|s| {
                let weight = weight(&s);
                (s, weight)
            })
            .take(usize::from(u16::MAX))
            .collect();
        for (selector, _) in &selectors {
            let own = selector.parts.iter().map(|p| p.1.clone());
            for own in own.chain(selector.asked_through()) {
                if own.iter().any(asks_of_pointer) && self.hovering.len() < 20_000 {
                    let rest = own.iter().filter(|s| !asks_of_pointer(s)).cloned();
                    let rest: Vec<Simple> = rest.collect();
                    if !self.hovering.iter().any(|h| **h == *rest) {
                        self.hovering.push(rest.into());
                    }
                }
            }
        }
        let number = self.rules.len() as u32;
        for (at, (selector, _)) in selectors.iter().enumerate() {
            let entry = (number, at as u16);
            let last = &selector.parts[0].1;
            match selector.through.as_deref() {
                Some(Through::Slotted(_)) => {
                    self.of_slotted.push(entry);
                    continue;
                }
                Some(Through::Part(..)) => {
                    self.of_parts.push(entry);
                    continue;
                }
                None => {}
            }
            if last.iter().any(asks_of_host) {
                self.of_hosts.push(entry);
                continue;
            }
            let id = last.iter().find_map(|s| match s {
                Simple::Id(id) => Some(id),
                _ => None,
            });
            let class = last.iter().find_map(|s| match s {
                Simple::Class(class) => Some(class),
                _ => None,
            });
            let tag = last.iter().find_map(|s| match s {
                Simple::Tag(tag) => Some(tag),
                _ => None,
            });
            match (id, class, tag) {
                (Some(id), ..) => self
                    .by_id
                    .entry(id.as_str().into())
                    .or_default()
                    .push(entry),
                (_, Some(c), _) => self
                    .by_class
                    .entry(c.as_str().into())
                    .or_default()
                    .push(entry),
                (.., Some(tag)) => self
                    .by_tag
                    .entry(tag.as_str().into())
                    .or_default()
                    .push(entry),
                _ => self.other.push(entry),
            }
        }
        let needs = selectors.iter().map(|s| needed(&s.0)).collect();
        self.rules.push(Rule {
            needs,
            selectors: selectors.into(),
            heavy: decls
                .iter()
                .any(|d| d.important)
                .then(|| decls.iter().filter(|d| d.important).cloned().collect()),
            decls: decls.into(),
            media: place.media.clone(),
            layer: place.layer,
            group: self.group,
        });
    }

    /// Which queries hold in a window this wide and high.
    pub fn holding(&self, width: f32, height: f32) -> Holding {
        let all = self.queries.iter().map(|q| holds(q, width, height));
        Holding(all.collect(), Cell::new(0), None)
    }

    /// Whether any rule asks how wide a box is.
    pub fn asks_of_boxes(&self) -> bool {
        !self.boxed.is_empty() || self.measured
    }

    /// Whether query `m` holds for element `at`, or a part beside it.
    fn holds(&self, m: u16, dom: &Dom<'_>, at: usize, inside: bool, holding: &Holding) -> bool {
        let (Some(boxes), Some(name)) = (&holding.2, self.boxed.get(&m)) else {
            return holding.0[usize::from(m)];
        };
        let mut around = if inside {
            Some(at)
        } else {
            dom.nodes[at].parent
        };
        while let Some(here) = around {
            if let Some((width, names)) = boxes.get(&here)
                && (name.is_empty() || names.split_ascii_whitespace().any(|n| n == name))
            {
                return holds(&self.queries[usize::from(m)], *width, 0.0);
            }
            around = dom.nodes[here].parent;
        }
        false
    }

    /// Whether anything may look otherwise when the pointer goes on to element `at`, or
    /// leaves it.
    pub fn minds_pointer(&self, dom: &Dom<'_>, at: usize) -> bool {
        let fits = |all: &Rc<[Simple]>| all.iter().all(|s| simply(s, dom, at, &mut 0));
        // What casts a shadow may be spoken of from in there.
        dom.now.set(at + 1);
        let minds = self.hovering.iter().any(fits);
        dom.now.set(0);
        minds
    }

    /// Whether any rule speaks of this part of elements.
    pub fn speaks_of(&self, part: Beside) -> bool {
        let mut all = self.rules.iter().flat_map(|r| r.selectors.iter());
        all.any(|(s, _)| s.beside == Some(part))
    }

    /// Finds those of `entries` that `whole` says fit across the edge of a shadow.
    fn through(
        &self,
        entries: &[(u32, u16)],
        mine: &[u16],
        (beside, rank): (Option<Beside>, u8),
        window: &dyn Fn(u16) -> bool,
        whole: &dyn Fn(&Selector) -> bool,
        found: &mut Vec<(u8, u16, Weight, u32)>,
    ) {
        for &(rule, which) in entries {
            let r = &self.rules[rule as usize];
            let (selector, weight) = &r.selectors[usize::from(which)];
            if selector.beside == beside
                && mine.contains(&r.group)
                && r.media.iter().all(|&m| window(m))
                && whole(selector)
            {
                found.push((rank, r.layer, *weight, rule));
            }
        }
    }

    /// The declarations for element `at`, the ones that count most last.
    pub fn matching<'a>(
        &'a self,
        dom: &Dom<'_>,
        at: usize,
        holding: &Holding,
        beside: Option<Beside>,
    ) -> Vec<&'a [Decl]> {
        let el = dom.nodes[at].el;
        let none: &[(u32, u16)] = &[];
        let list = |found: Option<&'a Vec<(u32, u16)>>| found.map_or(none, Vec::as_slice);
        // By how far out the rule stands: the page counts over the shadows in it.
        let mut found: Vec<(u8, u16, Weight, u32)> = Vec::new();
        let scope = dom.nodes[at].scope;
        const HERE: &[u16] = &[0];
        let groups = |scope: usize| match scope {
            0 => HERE,
            _ => {
                let found = self.by_host.get(&dom.key_of(scope));
                found.map_or(&[][..], Vec::as_slice)
            }
        };
        let mine = groups(scope);
        let mut look = |entries: &'a [(u32, u16)], mine: &[u16], rank: u8| {
            for &(rule, which) in entries {
                let r = &self.rules[rule as usize];
                let (selector, weight) = &r.selectors[usize::from(which)];
                if selector.beside == beside
                    && (self.own || mine.contains(&r.group))
                    && r.media
                        .iter()
                        .all(|&m| self.holds(m, dom, at, beside.is_some(), holding))
                    && among(&r.needs[usize::from(which)], &dom.nodes[at].above)
                    && fits_yet(selector, dom, at, &holding.1)
                {
                    found.push((rank, r.layer, *weight, rule));
                }
            }
        };
        dom.now.set(scope);
        const OWN: u8 = 100;
        if let Some(id) = el.attr("id") {
            look(list(self.by_id.get(id)), mine, OWN);
        }
        for class in el.attr("class").unwrap_or("").split_ascii_whitespace() {
            look(list(self.by_class.get(class)), mine, OWN);
        }
        look(list(self.by_tag.get(el.tag.as_str())), mine, OWN);
        look(&self.other, mine, OWN);
        if dom.shaded && !self.own {
            let window = |m: u16| self.holds(m, dom, at, beside.is_some(), holding);
            if el.attr(HOST).is_some() && !self.of_hosts.is_empty() {
                dom.now.set(at + 1);
                look(&self.of_hosts, groups(at + 1), 0);
            }
            let mut rank = OWN - 1;
            let mut slot = dom.slot_of(at).filter(|_| !self.of_slotted.is_empty());
            while let Some(place) = slot {
                let scope = dom.nodes[place].scope;
                dom.now.set(scope);
                let whole = |s: &Selector| match s.through.as_deref() {
                    Some(Through::Slotted(all)) => {
                        all.iter().any(|s| fits(s, dom, at, &mut 0))
                            && fits_yet(s, dom, place, &holding.1)
                    }
                    _ => false,
                };
                self.through(
                    &self.of_slotted,
                    groups(scope),
                    (beside, rank),
                    &window,
                    &whole,
                    &mut found,
                );
                rank = rank.saturating_sub(1).max(1);
                slot = dom.slot_of(place);
            }
            let names = el.attr("part").filter(|_| !self.of_parts.is_empty());
            let split = |all: &str| -> Vec<String> {
                all.split_ascii_whitespace().map(String::from).collect()
            };
            let mut names = names.map(split).unwrap_or_default();
            let (mut rank, mut inner) = (OWN + 1, scope);
            while inner != 0 && !names.is_empty() {
                let host = inner - 1;
                let outer = dom.nodes[host].scope;
                dom.now.set(outer);
                let whole = |s: &Selector| match s.through.as_deref() {
                    Some(Through::Part(asked, more)) => {
                        asked.iter().all(|a| names.contains(a))
                            && more.iter().all(|m| simply(m, dom, at, &mut 0))
                            && fits_yet(s, dom, host, &holding.1)
                    }
                    _ => false,
                };
                self.through(
                    &self.of_parts,
                    groups(outer),
                    (beside, rank),
                    &window,
                    &whole,
                    &mut found,
                );
                // What it hands on further out, perhaps by another name.
                let on = dom.nodes[host].el.attr("exportparts").unwrap_or("");
                names = on
                    .split(',')
                    .filter_map(|one| {
                        let (from, to) = one.split_once(':').unwrap_or((one, one));
                        let held = names.iter().any(|n| n == from.trim());
                        held.then(|| to.trim().to_string())
                    })
                    .collect();
                (rank, inner) = (rank.saturating_add(1), outer);
            }
        }
        dom.now.set(0);
        for one in &mut found {
            one.1 = self
                .ranks
                .get(usize::from(one.1))
                .copied()
                .unwrap_or(NO_LAYER);
        }
        found.sort_unstable();
        // The same rule by its lighter selectors is only said again.
        let mut all: Vec<&[Decl]> = found
            .iter()
            .map(|f| self.rules[f.3 as usize].decls.as_ref())
            .collect();
        // Of what is `!important` the first layer, and the innermost shadow, count most. All
        // of it is said once more in that order, where the order is another.
        found.retain(|f| self.rules[f.3 as usize].heavy.is_some());
        if found.iter().any(|f| (f.0, f.1) != (found[0].0, found[0].1)) {
            found.sort_by_key(|f| (Reverse((f.0, f.1)), f.2, f.3));
            let heavy = found.iter().map(|f| &self.rules[f.3 as usize].heavy);
            all.extend(heavy.flatten().map(|h| h.as_ref()));
        }
        all
    }
}

/// `head` inside the rule of `parent`.
fn nested(head: &str, parent: &str) -> String {
    let mut out = String::new();
    for part in split_top(head, ',') {
        if !out.is_empty() {
            out.push(',');
        }
        let part = part.trim();
        let whole = alloc::format!(":is({parent})");
        if part.contains('&') {
            out.push_str(&part.replace('&', &whole));
        } else {
            out.push_str(&whole);
            out.push(' ');
            out.push_str(part);
        }
        if out.len() > 4096 {
            break;
        }
    }
    out
}

fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let head = text.get(..word.len())?;
    head.eq_ignore_ascii_case(word).then(|| &text[word.len()..])
}

/// The sheet with its comments taken out. One that never ends takes the rest with it.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let (mut from, mut i, mut quote) = (0, 0, 0u8);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'\n' => quote = 0,
            b if quote != 0 => {
                if b == quote {
                    quote = 0;
                }
            }
            b @ (b'"' | b'\'') => quote = b,
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                out.push_str(&text[from..i]);
                out.push(' ');
                let Some(end) = text[i + 2..].find("*/") else {
                    return out;
                };
                i += 2 + end + 2;
                from = i;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out.push_str(&text[from..]);
    out
}

/// A sheet that another asks for by `@import`, and what it is to count under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub address: String,
    pub when: String,
}

/// What a sheet asks for before its first rule.
pub fn imports(text: &str) -> Vec<Import> {
    let mut out = Vec::new();
    if !text.to_ascii_lowercase().contains("@import") {
        return out;
    }
    let text = without_comments(text);
    let mut rest = &text[..];
    while let Some((head, None, after)) = next_item(rest) {
        rest = after;
        let head = head.trim();
        let Some(said) = strip_word(head, "@import").map(str::trim) else {
            // Only these may stand before one.
            let passes = ["@layer", "@charset"];
            match passes.iter().any(|w| strip_word(head, w).is_some()) {
                true => continue,
                false => break,
            }
        };
        let (address, when) = match strip_word(said, "url(").and_then(to_close) {
            Some((inner, when)) => (inner.trim().trim_matches(['"', '\'']), when),
            None => match said.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    said[1..].split_once(quote).unwrap_or((&said[1..], ""))
                }
                _ => continue,
            },
        };
        if !address.is_empty() && out.len() < 64 {
            out.push(Import {
                address: address.to_string(),
                when: when.trim().to_string(),
            });
        }
    }
    out
}

/// The rules and the statements a sheet, or the inside of one of its rules, is made of.
pub fn split_rules(text: &str) -> Vec<String> {
    let text = without_comments(text);
    let (mut rest, mut out) = (&text[..], Vec::new());
    while let Some((head, body, after)) = next_item(rest) {
        rest = after;
        let head = head.trim();
        match body {
            Some(body) => out.push(alloc::format!("{head}{{{body}}}")),
            None if head.is_empty() => {}
            None => out.push(head.to_string()),
        }
    }
    out
}

/// The next statement or block: what stands before its braces, what is in them, and what
/// comes after. A block that never ends is as long as the sheet.
fn next_item(text: &str) -> Option<(&str, Option<&str>, &str)> {
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || c == ';' || c == '}');
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let (mut round, mut quote, mut i) = (0i32, 0u8, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b if quote != 0 => {
                if b == quote || b == b'\n' {
                    quote = 0;
                }
            }
            b @ (b'"' | b'\'') => quote = b,
            b'(' | b'[' => round += 1,
            b')' | b']' => round -= 1,
            b';' if round <= 0 => return Some((&text[..i], None, &text[i + 1..])),
            b'}' if round <= 0 => return Some((&text[..i], None, &text[i + 1..])),
            b'{' => {
                let end = end_of_block(bytes, i);
                let after = &text[(end + 1).min(text.len())..];
                return Some((&text[..i], Some(&text[i + 1..end]), after));
            }
            _ => {}
        }
        i += 1;
    }
    Some((text, None, ""))
}

/// Where the block that opens at `open` is closed.
fn end_of_block(bytes: &[u8], open: usize) -> usize {
    let (mut depth, mut quote, mut i) = (0i32, 0u8, open);
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b if quote != 0 => {
                if b == quote || b == b'\n' {
                    quote = 0;
                }
            }
            b @ (b'"' | b'\'') => quote = b,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

/// `name: value`, with its `!important` read.
fn declaration(text: &str) -> Option<Decl> {
    let (name, value) = text.split_once(':')?;
    let name = name.trim();
    let mut value = value.trim();
    let mut important = false;
    if let Some(at) = value.rfind('!')
        && value[at + 1..].trim().eq_ignore_ascii_case("important")
    {
        important = true;
        value = value[..at].trim_end();
    }
    // Pictures may be written out in full.
    let most = if value.contains("url(") {
        512 * 1024
    } else {
        8192
    };
    if name.is_empty() || name.contains(char::is_whitespace) || value.len() > most {
        return None;
    }
    // Names a page makes itself keep their letters as they are.
    let name = match name.starts_with("--") {
        true => name.to_string(),
        false => name.to_ascii_lowercase(),
    };
    Some(Decl {
        name,
        value: value.to_string(),
        important,
    })
}

/// The names and values in a block, whether they are CSS or not.
pub fn declarations_raw(text: &str) -> Vec<(String, String)> {
    let all = split_top(text, ';').into_iter().filter_map(declaration);
    all.map(|d| (d.name, d.value)).collect()
}

/// The declarations of a `style` attribute that can be made out.
pub fn valid_declarations(text: &str) -> Vec<Decl> {
    let mut all = declarations(text);
    all.retain(|d| super::grammar::is_valid(&d.name, &d.value));
    all
}

/// The declarations of a block.
pub fn declarations(text: &str) -> Vec<Decl> {
    split_top(text, ';')
        .into_iter()
        .filter_map(declaration)
        .collect()
}

/// `text` divided at each `at` that is in no parenthesis and no quotes.
pub fn split_top(text: &str, at: char) -> Vec<&str> {
    let (mut out, mut from, mut depth, mut quote) = (Vec::new(), 0, 0i32, None);
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if core::mem::take(&mut escaped) {
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth -= 1,
            (None, c) if depth <= 0 && (c == at || (at == ' ' && c.is_whitespace())) => {
                out.push(&text[from..i]);
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    if at == ' ' {
        out.retain(|part| !part.is_empty());
    }
    out
}

fn query(text: &str) -> Query {
    let mut out = Vec::new();
    for one in split_top(text, ',') {
        let one = one.trim().to_ascii_lowercase();
        let (mut turned, mut all) = (false, Vec::new());
        for word in split_top(&one, ' ') {
            match word {
                "not" => turned = true,
                "only" | "and" | "screen" | "all" => {}
                "print" | "speech" | "tty" | "tv" => all.push(Asked::Known(false)),
                // Rare enough: the whole group then holds when either would.
                "or" => {
                    out.push((turned, core::mem::take(&mut all)));
                }
                _ => match word.strip_prefix('(').and_then(|w| w.strip_suffix(')')) {
                    Some(inner) => feature(inner.trim(), &mut all),
                    None => all.push(Asked::Known(false)),
                },
            }
        }
        out.push((turned, all));
    }
    out
}

/// A length of a query: pixels, or as many letters of the usual size.
fn query_length(text: &str) -> Option<f32> {
    let text = text.trim();
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(text.len());
    let number: f32 = text[..end].parse().ok()?;
    match text[end..].trim() {
        "px" => Some(number),
        "em" | "rem" => Some(number * 16.0),
        "" if number == 0.0 => Some(0.0),
        _ => None,
    }
}

fn feature(text: &str, out: &mut Vec<Asked>) {
    // Conditions in parentheses of their own.
    if text.starts_with('(') {
        for part in split_top(text, ' ') {
            if let Some(inner) = part.strip_prefix('(').and_then(|p| p.strip_suffix(')')) {
                feature(inner.trim(), out);
            }
        }
        return;
    }
    if let Some((name, value)) = text.split_once(':') {
        let (name, value) = (name.trim(), value.trim());
        let size = query_length(value);
        out.push(match (name, size) {
            ("min-width" | "min-device-width" | "min-inline-size", Some(v)) => Asked::WidthFrom(v),
            ("max-width" | "max-device-width" | "max-inline-size", Some(v)) => Asked::WidthTo(v),
            ("min-height" | "min-device-height", Some(v)) => Asked::HeightFrom(v),
            ("max-height" | "max-device-height", Some(v)) => Asked::HeightTo(v),
            _ => Asked::Known(matches!(
                (name, value),
                ("prefers-color-scheme", "light")
                    | ("prefers-reduced-motion", "reduce")
                    | ("prefers-contrast", "no-preference")
                    | ("hover" | "any-hover", "hover")
                    | ("pointer" | "any-pointer", "fine")
                    | ("orientation", "landscape")
                    | ("scripting", "enabled")
                    | ("display-mode", "browser")
                    | ("forced-colors", "none")
            )),
        });
        return;
    }
    // `width >= 600px`, `400px <= width < 900px`.
    if text.contains(['<', '>', '=']) {
        let spaced = text
            .replace("<=", " ≤ ")
            .replace(">=", " ≥ ")
            .replace('<', " < ")
            .replace('>', " > ");
        let words: Vec<&str> = spaced.split_whitespace().collect();
        let mut one = |a: &str, sign: &str, b: &str| {
            let (name, size, up) = match (query_length(a), query_length(b)) {
                (None, Some(size)) => (a, size, matches!(sign, "≥" | ">")),
                (Some(size), None) => (b, size, matches!(sign, "≤" | "<")),
                _ => return out.push(Asked::Known(false)),
            };
            // Under and over, not at: a hundredth is less than any screen shows.
            let size = match (sign, up) {
                ("<" | ">", true) => size + 0.01,
                ("<" | ">", false) => size - 0.01,
                _ => size,
            };
            out.push(match (name, up) {
                ("width" | "inline-size", true) => Asked::WidthFrom(size),
                ("width" | "inline-size", false) => Asked::WidthTo(size),
                ("height", true) => Asked::HeightFrom(size),
                ("height", false) => Asked::HeightTo(size),
                _ => Asked::Known(false),
            });
        };
        match words.as_slice() {
            [a, sign, b] => one(a, sign, b),
            [a, first, b, second, c] => {
                one(a, first, b);
                one(b, second, c);
            }
            _ => out.push(Asked::Known(false)),
        }
        return;
    }
    out.push(Asked::Known(matches!(
        text,
        "color" | "hover" | "pointer" | "width"
    )));
}

/// A letter of a name in a selector; `\` takes the next one as it is.
fn name(text: &str) -> (String, &str) {
    let mut out = String::new();
    let mut chars = text.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            let rest = &text[i + 1..];
            let digits = rest
                .bytes()
                .take(6)
                .take_while(u8::is_ascii_hexdigit)
                .count();
            if digits > 0 {
                let code = u32::from_str_radix(&rest[..digits], 16).unwrap_or(0xfffd);
                out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                for _ in 0..digits {
                    chars.next();
                }
                if rest[digits..].starts_with(' ') {
                    chars.next();
                }
            } else if let Some((_, next)) = chars.next() {
                out.push(next);
            }
        } else if c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() {
            out.push(c);
        } else {
            return (out, &text[i..]);
        }
    }
    (out, "")
}

/// The part of `text` up to the parenthesis that closes it, and what comes after.
fn to_close(text: &str) -> Option<(&str, &str)> {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some((&text[..i], &text[i + 1..])),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

fn selector(text: &str, depth: usize) -> Option<Selector> {
    if depth > DEEPEST || text.len() > 4096 {
        return None;
    }
    let mut parts: Vec<(Join, Vec<Simple>)> = Vec::new();
    let mut join = Join::Inside;
    let mut beside = None;
    let mut through = None;
    let mut rest = text.trim();
    // Inside `:has()` one may begin with how it stands to the element.
    while !rest.is_empty() {
        let (sign, after) = match rest.as_bytes()[0] {
            b'>' => (Join::Child, &rest[1..]),
            b'+' => (Join::Next, &rest[1..]),
            b'~' => (Join::Later, &rest[1..]),
            _ => (join, rest),
        };
        join = sign;
        rest = after.trim_start();
        let (compound, drawn, over, after) = compound(rest, depth)?;
        if after.len() == rest.len() {
            return None;
        }
        beside = drawn;
        through = over;
        parts.push((join, compound));
        join = Join::Inside;
        if (beside.is_some() || through.is_some()) && !after.trim().is_empty() {
            return None;
        }
        rest = after.trim_start();
    }
    if parts.is_empty() || parts.len() > 32 {
        return None;
    }
    // Turned round: each part is followed by how the one outside it leads to it.
    let joins: Vec<Join> = parts.iter().map(|p| p.0).collect();
    let mut out = Vec::with_capacity(parts.len());
    for (at, (_, compound)) in parts.into_iter().enumerate().rev() {
        out.push((joins[at], compound));
    }
    Some(Selector {
        parts: out,
        beside,
        through: through.map(Box::new),
    })
}

type Compound<'a> = (Vec<Simple>, Option<Beside>, Option<Through>, &'a str);

fn compound(text: &str, depth: usize) -> Option<Compound<'_>> {
    let mut out = Vec::new();
    let mut beside = None;
    let mut through = None;
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        match first {
            '*' => {
                out.push(Simple::Always);
                rest = &rest[1..];
            }
            '.' | '#' => {
                let (found, after) = name(&rest[1..]);
                if found.is_empty() {
                    return None;
                }
                out.push(match first {
                    '.' => Simple::Class(found),
                    _ => Simple::Id(found),
                });
                rest = after;
            }
            '[' => {
                let end = rest.find(']')?;
                out.push(attribute(&rest[1..end])?);
                rest = &rest[end + 1..];
            }
            ':' => {
                let double = rest.starts_with("::");
                let (found, after) = name(&rest[1 + usize::from(double)..]);
                let found = found.to_ascii_lowercase();
                let (inside, after) = match after.strip_prefix('(') {
                    Some(inner) => {
                        let (inside, after) = to_close(inner)?;
                        (Some(inside), after)
                    }
                    None => (None, after),
                };
                rest = after;
                match found.as_str() {
                    "before" => beside = Some(Beside::Before),
                    "after" => beside = Some(Beside::After),
                    "first-letter" => beside = Some(Beside::Letter),
                    "marker" => beside = Some(Beside::Marker),
                    "file-selector-button" | "-webkit-file-upload-button" => {
                        beside = Some(Beside::Button);
                    }
                    "placeholder" | "-webkit-input-placeholder" => {
                        beside = Some(Beside::Placeholder);
                    }
                    "slotted" if double && through.is_none() => {
                        through = Some(Through::Slotted(all_of(inside?, depth)?));
                    }
                    "part" if double && through.is_none() => {
                        let names = inside?.split_ascii_whitespace();
                        through =
                            Some(Through::Part(names.map(String::from).collect(), Vec::new()));
                    }
                    _ if double => {
                        if !found.starts_with("-webkit-") && !DRAWN_ELSEWHERE.contains(&&*found) {
                            return None;
                        }
                        out.push(Simple::Never);
                    }
                    _ => {
                        let asked = pseudo(&found, inside, depth)?;
                        match &mut through {
                            None => out.push(asked),
                            Some(Through::Part(_, more)) => more.push(asked),
                            Some(Through::Slotted(_)) => return None,
                        }
                    }
                }
            }
            c if c.is_whitespace() || matches!(c, '>' | '+' | '~') => break,
            _ => {
                let (found, after) = name(rest);
                if found.is_empty() {
                    return None;
                }
                out.push(Simple::Tag(found.to_ascii_lowercase()));
                rest = after;
            }
        }
    }
    if out.is_empty() && (beside.is_some() || through.is_some()) {
        out.push(Simple::Always);
    }
    Some((out, beside, through, rest))
}

/// Parts of elements that a page may speak of, and that are drawn as they are here.
const DRAWN_ELSEWHERE: &[&str] = &[
    "selection",
    "backdrop",
    "first-line",
    "details-content",
    "cue",
    "cue-region",
    "target-text",
    "search-text",
    "spelling-error",
    "grammar-error",
    "highlight",
    "scroll-marker",
    "scroll-marker-group",
    "scroll-button",
    "column",
    "checkmark",
    "picker",
    "picker-icon",
    "view-transition",
    "view-transition-group",
    "view-transition-image-pair",
    "view-transition-old",
    "view-transition-new",
    "view-transition-group-children",
];

/// What an element can be, that is never so here or not yet known.
const NOT_SO: &[&str] = &[
    "active",
    "visited",
    "target-within",
    "target-current",
    "target-before",
    "target-after",
    "fullscreen",
    "autofill",
    "user-valid",
    "user-invalid",
    "paused",
    "playing",
    "muted",
    "seeking",
    "stalled",
    "buffering",
    "volume-locked",
    "picture-in-picture",
    "past",
    "future",
    "current",
    "local-link",
    "state",
    "default",
    "in-range",
    "out-of-range",
    "active-view-transition",
    "active-view-transition-type",
    "interest-source",
    "interest-target",
    "has-slotted",
    "first",
    "left",
    "right",
    "blank",
    "xr-overlay",
];

fn attribute(text: &str) -> Option<Simple> {
    let text = text.trim();
    let end = text
        .find(['=', '~', '|', '^', '$', '*'])
        .unwrap_or(text.len());
    let key = text[..end].trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    let sign = &text[end..];
    if sign.is_empty() {
        return Some(Simple::Attr(key, Compare::Has, String::new(), false));
    }
    let (how, value) = match sign.as_bytes()[0] {
        b'=' => (Compare::Is, &sign[1..]),
        b'~' => (Compare::Word, sign.get(2..)?),
        b'|' => (Compare::Dash, sign.get(2..)?),
        b'^' => (Compare::Starts, sign.get(2..)?),
        b'$' => (Compare::Ends, sign.get(2..)?),
        _ => (Compare::Within, sign.get(2..)?),
    };
    let value = value.trim();
    let (value, any_case) = match value.strip_suffix(" i") {
        Some(value) => (value.trim(), true),
        None => (value, false),
    };
    let value = value.trim_matches(['"', '\'']).to_string();
    Some(Simple::Attr(key, how, value, any_case))
}

fn many(text: Option<&str>, depth: usize) -> Vec<Selector> {
    let parts = split_top(text.unwrap_or(""), ',');
    parts
        .into_iter()
        .filter_map(|s| selector(s, depth + 1))
        .collect()
}

fn pseudo(name: &str, inside: Option<&str>, depth: usize) -> Option<Simple> {
    Some(match name {
        "root" => Simple::Root,
        "host" => Simple::Host(match inside {
            Some(inside) => all_of(inside, depth)?,
            None => Vec::new(),
        }),
        "host-context" => Simple::HostIn(all_of(inside?, depth)?),
        "scope" => Simple::Scope,
        "first-child" => Simple::Nth(0, 1, false, false),
        "last-child" => Simple::Nth(0, 1, true, false),
        "first-of-type" => Simple::Nth(0, 1, false, true),
        "last-of-type" => Simple::Nth(0, 1, true, true),
        "only-child" | "only-of-type" => {
            let own = name == "only-of-type";
            let ends = [false, true].map(|last| Simple::Nth(0, 1, last, own));
            // Both the first and the last.
            Simple::Not(Vec::from([Selector {
                parts: Vec::from([(
                    Join::Inside,
                    Vec::from([Simple::Not(Vec::from([Selector {
                        parts: Vec::from([(Join::Inside, ends.to_vec())]),
                        beside: None,
                        through: None,
                    }]))]),
                )]),
                beside: None,
                through: None,
            }]))
        }
        "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
            let inside = inside?;
            let last = name.contains("last");
            let of = inside.to_ascii_lowercase().find(" of ");
            let of = of.filter(|_| !name.contains("type"));
            let (a, b) = every(&inside[..of.unwrap_or(inside.len())])?;
            match of {
                Some(at) => Simple::NthOf(a, b, last, all_of(&inside[at + 4..], depth)?),
                None => Simple::Nth(a, b, last, name.contains("type")),
            }
        }
        "empty" => Simple::Empty,
        "not" => Simple::Not(all_of(inside?, depth)?),
        "is" | "matches" | "-webkit-any" | "-moz-any" => Simple::Any(many(inside, depth), true),
        "where" => Simple::Any(many(inside, depth), false),
        "has" => Simple::Has(all_of(inside?, depth)?),
        "link" | "any-link" => Simple::Link,
        "checked" => Simple::Checked,
        "placeholder-shown" => Simple::Unwritten,
        "focus" | "focus-visible" => Simple::Focus(false),
        "focus-within" => Simple::Focus(true),
        "disabled" => Simple::Disabled,
        "enabled" => Simple::Field(Asks::Enabled),
        "required" => Simple::Field(Asks::Required),
        "optional" => Simple::Field(Asks::Optional),
        "read-write" => Simple::Field(Asks::Written),
        "read-only" => Simple::Field(Asks::ReadOnly),
        "valid" => Simple::Field(Asks::Valid),
        "invalid" => Simple::Field(Asks::Invalid),
        "in-range" => Simple::Field(Asks::Within),
        "out-of-range" => Simple::Field(Asks::Outside),
        "indeterminate" => Simple::Field(Asks::Unsettled),
        "defined" => Simple::Defined,
        "open" => Simple::Open,
        "target" => Simple::Target,
        "lang" => {
            let all = split_top(inside?, ',').into_iter();
            let all = all.map(|l| l.trim().trim_matches(['"', '\'']).to_ascii_lowercase());
            Simple::Lang(all.filter(|l| !l.is_empty()).collect())
        }
        "dir" => match inside?.trim().to_ascii_lowercase().as_str() {
            "rtl" => Simple::Dir(true),
            "ltr" => Simple::Dir(false),
            _ => Simple::Never,
        },
        // The pointer, the keyboard and the past are not known when a page is laid out.
        "hover" => Simple::Hover,
        "modal" => Simple::Modal,
        "popover-open" => Simple::Popped,
        _ if name.starts_with("-webkit-") || NOT_SO.contains(&name) => Simple::Never,
        _ => return None,
    })
}

/// A list of which all must be read.
fn all_of(text: &str, depth: usize) -> Option<Vec<Selector>> {
    let all = split_top(text, ',');
    let read = all.into_iter().map(|s| selector(s, depth + 1));
    read.collect()
}

/// `2n+1`, `odd`, `-n+3`, `4`.
fn every(text: &str) -> Option<(i32, i32)> {
    let text: String = text.to_ascii_lowercase();
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = text.split_once('n') else {
        return Some((0, text.parse().ok()?));
    };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        a => a.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.parse().ok()? };
    Some((a, b))
}

fn weight(selector: &Selector) -> Weight {
    let mut sum = (0u16, 0u16, u16::from(selector.beside.is_some()));
    let mut add = |w: Weight| {
        sum.0 = sum.0.saturating_add(w.0);
        sum.1 = sum.1.saturating_add(w.1);
        sum.2 = sum.2.saturating_add(w.2);
    };
    for (_, compound) in &selector.parts {
        for simple in compound {
            add(match simple {
                Simple::Id(_) => (1, 0, 0),
                Simple::Tag(_) => (0, 0, 1),
                Simple::Always | Simple::Any(_, false) => (0, 0, 0),
                Simple::Not(all) | Simple::Any(all, true) | Simple::Has(all) => {
                    all.iter().map(weight).max().unwrap_or_default()
                }
                Simple::NthOf(.., all) | Simple::Host(all) | Simple::HostIn(all) => {
                    let most = all.iter().map(weight).max().unwrap_or_default();
                    (most.0, most.1 + 1, most.2)
                }
                _ => (0, 1, 0),
            });
        }
    }
    match selector.through.as_deref() {
        None => {}
        Some(Through::Slotted(all)) => {
            add((0, 0, 1));
            add(all.iter().map(weight).max().unwrap_or_default());
        }
        Some(Through::Part(_, more)) => add((0, more.len() as u16, 1)),
    }
    sum
}

/// Whether it speaks of what casts the shadow the rule is in.
fn asks_of_host(simple: &Simple) -> bool {
    match simple {
        Simple::Host(_) | Simple::HostIn(_) => true,
        Simple::Any(all, _) => all.iter().any(|s| s.parts[0].1.iter().any(asks_of_host)),
        _ => false,
    }
}

impl Selector {
    /// What is asked of what lies across the edge of a shadow.
    fn asked_through(&self) -> Option<Vec<Simple>> {
        match self.through.as_deref()? {
            Through::Slotted(all) => Some(Vec::from([Simple::Any(all.clone(), true)])),
            Through::Part(names, more) => {
                let named = names.iter();
                let named =
                    named.map(|n| Simple::Attr("part".into(), Compare::Word, n.clone(), false));
                Some(named.chain(more.iter().cloned()).collect())
            }
        }
    }
}

/// As [`fits`], while there are steps left for the page.
/// Whether it, or something in it, asks where the pointer is.
fn asks_of_pointer(simple: &Simple) -> bool {
    match simple {
        Simple::Hover => true,
        Simple::Not(all)
        | Simple::Any(all, _)
        | Simple::Has(all)
        | Simple::Host(all)
        | Simple::NthOf(.., all) => all.iter().any(|s| {
            let mut own = s.parts.iter().flat_map(|p| &p.1);
            own.any(asks_of_pointer)
        }),
        _ => false,
    }
}

/// The names that are asked of the elements around the one a selector fits.
fn needed(selector: &Selector) -> Marks {
    let mut marks = [0; 4];
    for pair in selector.parts.windows(2) {
        // Sisters have the same around them, so only steps outwards count.
        if matches!(pair[0].0, Join::Child | Join::Inside) {
            for simple in &pair[1].1 {
                match simple {
                    Simple::Tag(tag) => mark(&mut marks, 0, tag),
                    Simple::Id(id) => mark(&mut marks, 1, id),
                    Simple::Class(class) => mark(&mut marks, 2, class),
                    _ => {}
                }
            }
        }
    }
    marks
}

fn among(needs: &Marks, have: &Marks) -> bool {
    needs
        .iter()
        .zip(have)
        .all(|(need, has)| need & has == *need)
}

fn fits_yet(selector: &Selector, dom: &Dom<'_>, at: usize, taken: &Cell<u32>) -> bool {
    let alone = |simple: &Simple| {
        !matches!(
            simple,
            Simple::Has(_) | Simple::Not(_) | Simple::Any(..) | Simple::Nth(..) | Simple::NthOf(..)
        )
    };
    let (_, own) = &selector.parts[0];
    if taken.get() > MOST_IN_ALL && !(selector.parts.len() == 1 && own.iter().all(alone)) {
        return false;
    }
    let mut steps = 0;
    let found = from_part(selector, 0, dom, at, None, &mut steps);
    taken.set(taken.get().saturating_add(steps));
    found
}

fn fits(selector: &Selector, dom: &Dom<'_>, at: usize, steps: &mut u32) -> bool {
    selector.through.is_none() && from_part(selector, 0, dom, at, None, steps)
}

/// Whether element `at` fits part `n` and the rest of the selector fits around it. Inside
/// `:has()` the last part must stand to the `anchor` as is said.
fn from_part(
    s: &Selector,
    n: usize,
    dom: &Dom<'_>,
    at: usize,
    anchor: Option<u32>,
    steps: &mut u32,
) -> bool {
    *steps += 1;
    if *steps > MOST_STEPS {
        return false;
    }
    let (join, compound) = &s.parts[n];
    // What casts a shadow is known in there only by that.
    if dom.now.get() == at + 1 && !compound.iter().any(asks_of_host) {
        return false;
    }
    if !compound.iter().all(|simple| simply(simple, dom, at, steps)) {
        return false;
    }
    if n + 1 == s.parts.len() {
        return anchor.is_none_or(|anchor| leads(*join, dom, at as u32, anchor));
    }
    let node = &dom.nodes[at];
    match join {
        Join::Child => dom
            .around(at)
            .is_some_and(|p| from_part(s, n + 1, dom, p, anchor, steps)),
        Join::Next => node
            .before
            .is_some_and(|b| from_part(s, n + 1, dom, b, anchor, steps)),
        Join::Inside => {
            let mut up = dom.around(at);
            while let Some(p) = up {
                if from_part(s, n + 1, dom, p, anchor, steps) {
                    return true;
                }
                up = dom.around(p);
            }
            false
        }
        Join::Later => {
            let mut before = node.before;
            while let Some(b) = before {
                if from_part(s, n + 1, dom, b, anchor, steps) {
                    return true;
                }
                before = dom.nodes[b].before;
            }
            false
        }
    }
}

fn simply(simple: &Simple, dom: &Dom<'_>, at: usize, steps: &mut u32) -> bool {
    let node = &dom.nodes[at];
    let el = node.el;
    match simple {
        Simple::Tag(tag) => el.tag == *tag,
        Simple::Id(id) => el.attr("id") == Some(id),
        Simple::Class(class) => el.has_class(class),
        Simple::Attr(key, how, want, any_case) => {
            let Some(value) = el.attr(key) else {
                return false;
            };
            compared(value, *how, want, *any_case)
        }
        Simple::Root | Simple::Scope => el.tag == "html",
        Simple::Host(all) => {
            let scope = dom.now.get();
            if scope != at + 1 || el.attr(HOST).is_none() {
                return false;
            }
            // It is asked of as one of the page it stands in.
            dom.now.set(node.scope);
            let fit = all.is_empty() || all.iter().any(|s| fits(s, dom, at, steps));
            dom.now.set(scope);
            fit
        }
        Simple::HostIn(all) => {
            let scope = dom.now.get();
            if scope != at + 1 || el.attr(HOST).is_none() {
                return false;
            }
            let mut up = Some(at);
            let mut fit = false;
            while let Some(one) = up.filter(|_| !fit) {
                dom.now.set(dom.nodes[one].scope);
                fit = all.iter().any(|s| fits(s, dom, one, steps));
                up = dom.nodes[one].parent;
            }
            dom.now.set(scope);
            fit
        }
        Simple::Empty => el.children.is_empty(),
        Simple::Nth(a, b, last, own) => {
            let place = dom.place(at, *last, *own) as i32;
            let past = place - b;
            if *a == 0 {
                past == 0
            } else {
                past % a == 0 && past / a >= 0
            }
        }
        Simple::Not(all) => !all.iter().any(|s| fits(s, dom, at, steps)),
        Simple::Any(all, _) => all.iter().any(|s| fits(s, dom, at, steps)),
        Simple::Link => el.tag == "a" && el.attr("href").is_some(),
        Simple::Checked => match &dom.ticked {
            Some(ticked) => ticked.contains(&at),
            None => el.attr("checked").is_some() || el.attr("selected").is_some(),
        },
        Simple::Unwritten => dom.unwritten.contains(&at),
        Simple::Focus(within) => dom
            .focused
            .is_some_and(|f| f == at || *within && dom.within(at).contains(&f)),
        Simple::Disabled => el.attr("disabled").is_some(),
        Simple::Hover => dom
            .hovered
            .is_some_and(|h| at <= h && h < dom.nodes[at].end),
        Simple::Modal => el.attr(MODAL).is_some(),
        Simple::Popped => el.attr(POPPED).is_some(),
        Simple::Defined => el.attr(UNKNOWN).is_none(),
        Simple::Always => true,
        Simple::Never => false,
        // What is asked of a page that stands still and of one that moves alike.
        other => either(other, dom, at as u32, &mut |s, one, anchor| {
            *steps += 1;
            *steps <= MOST_STEPS && from_part(s, 0, dom, one as usize, anchor, steps)
        }),
    }
}

impl Live for Dom<'_> {
    fn tag(&self, at: u32) -> &str {
        &self.nodes[at as usize].el.tag
    }
    fn attr(&self, at: u32, name: &str) -> Option<&str> {
        self.nodes[at as usize].el.attr(name)
    }
    fn parent(&self, at: u32) -> Option<u32> {
        self.nodes[at as usize].parent.map(|p| p as u32)
    }
    fn beside(&self, at: u32, after: bool) -> Option<u32> {
        let node = &self.nodes[at as usize];
        if !after {
            return node.before.map(|b| b as u32);
        }
        let next = self.nodes.get(node.end)?;
        (next.parent == node.parent).then_some(node.end as u32)
    }
    fn first(&self, at: u32) -> Option<u32> {
        let inside = self.within(at as usize);
        (!inside.is_empty()).then_some(inside.start as u32)
    }
    fn is_bare(&self, at: u32) -> bool {
        self.nodes[at as usize].el.children.is_empty()
    }
    fn ticked(&self, at: u32) -> bool {
        self.ticked
            .as_ref()
            .is_some_and(|t| t.contains(&(at as usize)))
    }
    fn faults(&self, at: u32) -> Option<u16> {
        self.faults.get(&(at as usize)).copied()
    }
    fn focused(&self) -> Option<u32> {
        self.focused.map(|f| f as u32)
    }
    fn hovered(&self) -> Option<u32> {
        self.hovered.map(|h| h as u32)
    }
    fn over_all(&self, _: u32) -> u8 {
        0
    }
    fn scope(&self) -> Option<u32> {
        None
    }
    fn target(&self) -> &str {
        &self.target
    }
}

/// Whether `at` stands to `anchor` as `join` says.
fn leads(join: Join, live: &dyn Live, at: u32, anchor: u32) -> bool {
    let step = |at: u32| match join {
        Join::Child | Join::Inside => live.parent(at),
        Join::Next | Join::Later => live.beside(at, false),
    };
    let mut next = step(at);
    while let Some(one) = next {
        if one == anchor {
            return true;
        }
        if matches!(join, Join::Child | Join::Next) {
            return false;
        }
        next = step(one);
    }
    false
}

/// The element after `at` in a page, inside `top`; past what is in `at` when not `down`.
pub(super) fn onward(live: &dyn Live, top: u32, at: u32, down: bool) -> Option<u32> {
    if down && let Some(first) = live.first(at) {
        return Some(first);
    }
    let mut at = at;
    while at != top {
        if let Some(next) = live.beside(at, true) {
            return Some(next);
        }
        at = live.parent(at)?;
    }
    None
}

/// Whether a selector fits an element, with what it must lead to when that is asked.
type Fits<'a> = &'a mut dyn FnMut(&Selector, u32, Option<u32>) -> bool;

fn either(simple: &Simple, live: &dyn Live, at: u32, fits: Fits<'_>) -> bool {
    match simple {
        Simple::Has(all) => all.iter().any(|s| {
            let beside = matches!(s.parts.last().map(|p| p.0), Some(Join::Next | Join::Later));
            // What comes after it is looked through, with what is in that.
            let mut top = if beside {
                live.beside(at, true)
            } else {
                Some(at)
            };
            while let Some(one) = top {
                if beside && fits(s, one, Some(at)) {
                    return true;
                }
                let mut next = live.first(one);
                while let Some(inner) = next {
                    if fits(s, inner, Some(at)) {
                        return true;
                    }
                    next = onward(live, one, inner, true);
                }
                top = if beside { live.beside(one, true) } else { None };
            }
            false
        }),
        Simple::NthOf(a, b, last, all) => {
            if !all.iter().any(|s| fits(s, at, None)) {
                return false;
            }
            let mut place = 1;
            let mut next = live.beside(at, *last);
            while let Some(one) = next {
                place += i32::from(all.iter().any(|s| fits(s, one, None)));
                next = live.beside(one, *last);
            }
            is_nth(place, *a, *b)
        }
        Simple::Field(asks) => field_is(*asks, live, at),
        Simple::Lang(all) => {
            let mut up = Some(at);
            let said = loop {
                let Some(one) = up else {
                    return false;
                };
                match live
                    .attr(one, "lang")
                    .or_else(|| live.attr(one, "xml:lang"))
                {
                    Some(said) => break said.to_ascii_lowercase(),
                    None => up = live.parent(one),
                }
            };
            all.iter().any(|want| {
                let want = want.strip_prefix("*-").unwrap_or(want);
                want == "*" || compared(&said, Compare::Dash, want, false)
            })
        }
        Simple::Dir(back) => {
            let mut up = Some(at);
            while let Some(one) = up {
                match live
                    .attr(one, "dir")
                    .map(str::to_ascii_lowercase)
                    .as_deref()
                {
                    Some("rtl") => return *back,
                    Some("ltr") => return !*back,
                    _ => up = live.parent(one),
                }
            }
            !*back
        }
        Simple::Open => {
            matches!(live.tag(at), "details" | "dialog") && live.attr(at, "open").is_some()
        }
        Simple::Target => {
            let name = live.target();
            !name.is_empty() && live.attr(at, "id") == Some(name)
        }
        _ => false,
    }
}

fn is_nth(place: i32, a: i32, b: i32) -> bool {
    let past = place - b;
    match a {
        0 => past == 0,
        _ => past % a == 0 && past / a >= 0,
    }
}

fn field_is(asks: Asks, live: &dyn Live, at: u32) -> bool {
    let tag = live.tag(at).to_ascii_lowercase();
    let has = |name: &str| live.attr(at, name).is_some();
    let kind = live.attr(at, "type").unwrap_or("text").to_ascii_lowercase();
    let is_field = matches!(tag.as_str(), "input" | "select" | "textarea");
    let is_off = || {
        let mut up = Some(at);
        while let Some(one) = up {
            if live.attr(one, "disabled").is_some()
                && (one == at || live.tag(one).eq_ignore_ascii_case("fieldset"))
            {
                return true;
            }
            up = live.parent(one);
        }
        false
    };
    let pressed = matches!(
        kind.as_str(),
        "submit"
            | "button"
            | "reset"
            | "image"
            | "hidden"
            | "checkbox"
            | "radio"
            | "range"
            | "color"
            | "file"
    );
    let written = || match tag.as_str() {
        "textarea" => !has("readonly") && !is_off(),
        "input" => !pressed && !has("readonly") && !is_off(),
        _ => {
            let mut up = Some(at);
            while let Some(one) = up {
                match live.attr(one, "contenteditable") {
                    Some("false") => return false,
                    Some(_) => return true,
                    None => up = live.parent(one),
                }
            }
            false
        }
    };
    let wrong = |one: u32| live.faults(one).is_some_and(|f| f != 0);
    let any_wrong = || match tag.as_str() {
        "form" | "fieldset" => {
            let mut next = live.first(at);
            while let Some(one) = next {
                if wrong(one) {
                    return true;
                }
                next = onward(live, at, one, true);
            }
            false
        }
        _ => wrong(at),
    };
    let checked = is_field || matches!(tag.as_str(), "form" | "fieldset" | "button" | "output");
    match asks {
        Asks::Required => is_field && has("required"),
        Asks::Optional => is_field && !has("required"),
        Asks::Written => written(),
        Asks::ReadOnly => !written(),
        Asks::Enabled => {
            (is_field || matches!(tag.as_str(), "button" | "option" | "optgroup" | "fieldset"))
                && !is_off()
        }
        Asks::Valid => {
            checked
                && !any_wrong()
                && (tag == "form" || tag == "fieldset" || live.faults(at).is_some())
        }
        Asks::Invalid => checked && any_wrong(),
        Asks::Within | Asks::Outside => {
            let ends = match kind.as_str() {
                "range" => true,
                "number" | "date" | "month" | "week" | "time" | "datetime-local" => {
                    has("min") || has("max")
                }
                _ => false,
            };
            let out = live.faults(at).map(|f| f & (UNDER | OVER) != 0);
            tag == "input" && ends && out == Some(asks == Asks::Outside)
        }
        Asks::Unsettled => tag == "progress" && !has("value"),
    }
}

fn compared(value: &str, how: Compare, want: &str, any_case: bool) -> bool {
    let (lower, want_lower);
    let (value, want) = if any_case {
        lower = value.to_ascii_lowercase();
        want_lower = want.to_ascii_lowercase();
        (lower.as_str(), want_lower.as_str())
    } else {
        (value, want)
    };
    match how {
        Compare::Has => true,
        Compare::Is => value == want,
        Compare::Word => value.split_ascii_whitespace().any(|w| w == want),
        Compare::Dash => {
            let rest = value.strip_prefix(want);
            rest.is_some_and(|r| r.is_empty() || r.starts_with('-'))
        }
        Compare::Starts => !want.is_empty() && value.starts_with(want),
        Compare::Ends => !want.is_empty() && value.ends_with(want),
        Compare::Within => !want.is_empty() && value.contains(want),
    }
}

/// The elements of a page that scripts change as it is looked at: like [`Dom`], but asked
/// step by step.
pub trait Live {
    fn tag(&self, at: u32) -> &str;
    fn attr(&self, at: u32, name: &str) -> Option<&str>;
    fn parent(&self, at: u32) -> Option<u32>;
    /// What casts the shadow it stands outermost in.
    fn host(&self, _: u32) -> Option<u32> {
        None
    }
    /// The element before it, and the one after.
    fn beside(&self, at: u32, after: bool) -> Option<u32>;
    fn first(&self, at: u32) -> Option<u32>;
    /// Whether there is neither an element nor a letter in it.
    fn is_bare(&self, at: u32) -> bool;
    /// Whether it is ticked, or has the keyboard.
    fn ticked(&self, at: u32) -> bool;
    fn focused(&self) -> Option<u32>;
    /// What the pointer is over, and whether something stands over all else: 1 for a
    /// dialog that keeps from it, 2 for a popover.
    fn hovered(&self) -> Option<u32>;
    fn over_all(&self, at: u32) -> u8;
    /// What `:scope` is.
    fn scope(&self) -> Option<u32>;
    /// What is wrong with what is written in a field; nothing for one that is left alone.
    fn faults(&self, _: u32) -> Option<u16> {
        None
    }
    /// The name of the place in the page that was gone to.
    fn target(&self) -> &str {
        ""
    }
}

/// A list of selectors as a script writes it; `None` when some of it cannot be read.
pub fn read_selectors(text: &str) -> Option<Vec<Selector>> {
    let all: Vec<&str> = split_top(text, ',');
    let read: Vec<Selector> = all.iter().map_while(|s| selector(s, 0)).collect();
    (read.len() == all.len() && !read.is_empty()).then_some(read)
}

/// Whether any of `all` fits the element.
pub fn live_fits(all: &[Selector], live: &dyn Live, at: u32) -> bool {
    all.iter()
        .any(|s| s.beside.is_none() && s.through.is_none() && live_part(s, 0, live, at, None))
}

fn live_part(s: &Selector, n: usize, live: &dyn Live, at: u32, anchor: Option<u32>) -> bool {
    let (join, compound) = &s.parts[n];
    if !compound.iter().all(|simple| live_simple(simple, live, at)) {
        return false;
    }
    if n + 1 == s.parts.len() {
        return anchor.is_none_or(|anchor| leads(*join, live, at, anchor));
    }
    let step = |at: u32| match join {
        Join::Child | Join::Inside => live.parent(at),
        Join::Next | Join::Later => live.beside(at, false),
    };
    let mut next = step(at);
    while let Some(other) = next {
        if live_part(s, n + 1, live, other, anchor) {
            return true;
        }
        if matches!(join, Join::Child | Join::Next) {
            return false;
        }
        next = step(other);
    }
    false
}

fn live_simple(simple: &Simple, live: &dyn Live, at: u32) -> bool {
    match simple {
        Simple::Tag(tag) => live.tag(at).eq_ignore_ascii_case(tag),
        Simple::Id(id) => live.attr(at, "id") == Some(id),
        Simple::Class(class) => live
            .attr(at, "class")
            .is_some_and(|all| all.split_ascii_whitespace().any(|c| c == class)),
        Simple::Attr(key, how, want, any_case) => {
            let value = live.attr(at, key);
            value.is_some_and(|value| compared(value, *how, want, *any_case))
        }
        Simple::Root => live.tag(at) == "html",
        Simple::Empty => live.is_bare(at),
        Simple::Nth(a, b, last, own) => {
            let mut place = 1;
            let mut next = live.beside(at, *last);
            while let Some(other) = next {
                if !own || live.tag(other) == live.tag(at) {
                    place += 1;
                }
                next = live.beside(other, *last);
            }
            let past = place - b;
            if *a == 0 {
                past == 0
            } else {
                past % a == 0 && past / a >= 0
            }
        }
        Simple::Not(all) => !live_fits(all, live, at),
        Simple::Any(all, _) => live_fits(all, live, at),
        Simple::Link => live.tag(at) == "a" && live.attr(at, "href").is_some(),
        Simple::Checked => live.ticked(at),
        Simple::Unwritten | Simple::Never | Simple::Host(_) | Simple::HostIn(_) => false,
        Simple::Hover => {
            let mut up = live.hovered();
            while let Some(one) = up.filter(|one| *one != at) {
                up = live.parent(one).or_else(|| live.host(one));
            }
            up.is_some()
        }
        Simple::Defined => live.attr(at, UNKNOWN).is_none(),
        Simple::Modal => live.over_all(at) == 1,
        Simple::Popped => live.over_all(at) == 2,
        Simple::Focus(within) => live.focused().is_some_and(|f| {
            let mut up = Some(f);
            while let Some(one) = up {
                if one == at {
                    return true;
                }
                let out = live.parent(one).or_else(|| live.host(one));
                up = out.filter(|_| *within);
            }
            false
        }),
        Simple::Disabled => live.attr(at, "disabled").is_some(),
        Simple::Scope => match live.scope() {
            Some(scope) => scope == at,
            None => live.tag(at) == "html",
        },
        Simple::Always => true,
        other => either(other, live, at, &mut |s, one, anchor| {
            s.beside.is_none() && live_part(s, 0, live, one, anchor)
        }),
    }
}
