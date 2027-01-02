// SPDX-License-Identifier: Apache-2.0
//! The fields of a page's forms: what has been written and chosen in them, and what is
//! sent when one is submitted. Elements are known by their place in the [`Dom`].

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use super::dom::Dom;
use super::faults::{Held, WRONG, faults, told};
use super::sheet::Boxes;
use crate::html::{Element, windows_1252};

/// Attributes no page can write: what is written in a field, and whether it is ticked, when
/// that is not as the page says.
pub const VALUE: &str = "\u{1}value";
pub const ON: &str = "\u{1}on";

/// The longest text a field takes, and the most that is sent, in bytes.
pub const MOST_WRITTEN: usize = 256 * 1024;
const MOST_SENT: usize = 2 * 1024 * 1024;

/// What a control is, as far as the user is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// A knob on a line, and a colour.
    Slide,
    Colour,
    /// A line to write in; `true` when its letters are hidden.
    Line(bool),
    Area,
    Tick,
    Radio,
    Choice,
    Submit,
    Reset,
    /// A button that does nothing without script.
    Plain,
    Hidden,
}

fn image(el: &Element) -> bool {
    el.tag == "input"
        && el
            .attr("type")
            .is_some_and(|t| t.eq_ignore_ascii_case("image"))
}

/// The most letters the line or area at `el` takes, counted as scripts count them.
pub fn most_letters(el: &Element) -> Option<usize> {
    el.attr("maxlength").and_then(|v| v.trim().parse().ok())
}

/// As much of `new` as there is room for in `el`, which holds `held`.
pub fn fitting<'a>(el: &Element, held: &str, new: &'a str) -> &'a str {
    let Some(most) = most_letters(el) else {
        return new;
    };
    let mut left = most.saturating_sub(held.encode_utf16().count());
    let end = new.char_indices().find(|(_, c)| {
        let fits = c.len_utf16() <= left;
        left = left.saturating_sub(c.len_utf16());
        !fits
    });
    end.map_or(new, |(i, _)| &new[..i])
}

pub fn kind_of(el: &Element) -> String {
    el.attr("type").unwrap_or("").to_ascii_lowercase()
}

/// Which control `el` is, if it is one.
pub fn control(el: &Element) -> Option<Control> {
    let kind = el.attr("type").unwrap_or("").to_ascii_lowercase();
    Some(match el.tag.as_str() {
        "textarea" => Control::Area,
        "select" => Control::Choice,
        "button" => match kind.as_str() {
            "button" => Control::Plain,
            "reset" => Control::Reset,
            _ => Control::Submit,
        },
        "input" => match kind.as_str() {
            "hidden" => Control::Hidden,
            "checkbox" => Control::Tick,
            "radio" => Control::Radio,
            // That one is a picture, and is made as others are.
            "image" if el.attr("src").is_some() => return None,
            "submit" | "image" => Control::Submit,
            "reset" => Control::Reset,
            "button" | "file" => Control::Plain,
            "password" => Control::Line(true),
            "range" => Control::Slide,
            "color" => Control::Colour,
            _ => Control::Line(false),
        },
        _ => return None,
    })
}

/// What the user has done to the fields. What is not here is as the page says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fields {
    written: BTreeMap<usize, String>,
    ticked: BTreeMap<usize, bool>,
    chosen: BTreeMap<usize, usize>,
    /// The field that has the keyboard, and the byte of its text the caret is before.
    pub focus: Option<(usize, usize)>,
    /// How far each area is scrolled and can be, in CSS pixels, as it was last laid out.
    pub scroll: RefCell<BTreeMap<usize, (i32, i32)>>,
    /// How far boxes that are scrolled by themselves have gone, across and down.
    pub rolled: BTreeMap<usize, (i32, i32)>,
    /// Whether the area written in is to be scrolled so that the caret is seen.
    pub follow: bool,
    /// A field or button the keyboard has gone to, which is not written in.
    pub ringed: Option<usize>,
    /// The number of the innermost element the pointer is over; 0 for none.
    pub hovered: u32,
    /// The name of the place in the page that was gone to last.
    pub target: String,
    /// What moves by itself on the page, which goes on from one layout to the next.
    pub moves: Rc<super::moves::Moves>,
    /// What of the page is known from when it was laid out last.
    pub known: Rc<RefCell<Known>>,
}

/// How wide the boxes are that rules ask about, with their names, and the fields that are
/// written in, by the numbers of their elements.
#[derive(Debug, Default)]
pub struct Known {
    boxes: BTreeMap<u32, (f32, Rc<str>)>,
    widths: BTreeMap<u32, i32>,
    /// How its elements looked, and how elements look before the page says anything.
    pub(super) looks: super::looks::Looks,
    plain: Option<Rc<super::sheet::Sheets>>,
}

/// What is known changes nothing of how the page comes out, only how soon.
impl PartialEq for Known {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Known {}

impl Known {
    /// The browser's own sheet, read once.
    pub fn plain(&mut self) -> Rc<super::sheet::Sheets> {
        let read = || Rc::new(super::sheet::Sheets::of_browser(super::boxes::PLAIN));
        self.plain.get_or_insert_with(read).clone()
    }

    /// Takes in what was found as the page was laid out.
    pub fn learn(&mut self, dom: &Dom<'_>, boxes: Option<&Boxes>, widths: &BTreeMap<usize, i32>) {
        // An element of a page without scripts has no number, and is not remembered.
        let key = |at: &usize| Some(dom.nodes[*at].el.key).filter(|key| *key != 0);
        let boxes = boxes.into_iter().flatten();
        let boxes = boxes.filter_map(|(at, known)| Some((key(at)?, known.clone())));
        self.boxes = boxes.collect();
        let widths = widths
            .iter()
            .filter_map(|(at, known)| Some((key(at)?, *known)));
        self.widths = widths.collect();
    }

    /// The same by where they stand on the page now.
    pub fn on(&self, dom: &Dom<'_>) -> (Boxes, BTreeMap<usize, i32>) {
        let (mut boxes, mut widths) = (BTreeMap::new(), BTreeMap::new());
        if !self.boxes.is_empty() || !self.widths.is_empty() {
            for (at, place) in dom.nodes.iter().enumerate() {
                let key = &place.el.key;
                boxes.extend(self.boxes.get(key).map(|known| (at, known.clone())));
                widths.extend(self.widths.get(key).map(|known| (at, *known)));
            }
        }
        (boxes, widths)
    }
}

/// Where a form goes when it is submitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sending {
    /// As the page writes it; empty is the page's own address.
    pub action: String,
    pub post: bool,
    /// The fields, as `application/x-www-form-urlencoded`.
    pub body: String,
}

impl Fields {
    /// Those of a page gone to at the place `target` in it.
    pub fn aimed_at(target: &str) -> Self {
        Fields {
            target: target.to_string(),
            ..Fields::default()
        }
    }

    /// The page has been put together anew: what was the field at one place is now at the
    /// place `to` gives, or gone.
    pub fn moved(&mut self, to: &dyn Fn(usize) -> Option<usize>) {
        fn each<T>(all: &mut BTreeMap<usize, T>, to: &dyn Fn(usize) -> Option<usize>) {
            let old = core::mem::take(all);
            all.extend(old.into_iter().filter_map(|(at, v)| Some((to(at)?, v))));
        }
        each(&mut self.written, to);
        each(&mut self.ticked, to);
        each(&mut self.chosen, to);
        each(&mut self.scroll.borrow_mut(), to);
        each(&mut self.rolled, to);
        self.focus = self.focus.and_then(|(at, caret)| Some((to(at)?, caret)));
        self.ringed = self.ringed.and_then(to);
    }

    /// What a script has put in the field at `at`, or `None` for what the page says.
    pub fn put(&mut self, dom: &Dom<'_>, at: usize, value: Option<String>, ticked: Option<bool>) {
        let choice = control(dom.nodes[at].el) == Some(Control::Choice);
        if choice {
            match value.and_then(|v| v.parse().ok()) {
                Some(n) => self.chosen.insert(at, n),
                None => self.chosen.remove(&at),
            };
        } else {
            match value {
                Some(v) => self.written.insert(at, v),
                None => self.written.remove(&at),
            };
        }
        match ticked {
            Some(on) => self.ticked.insert(at, on),
            None => self.ticked.remove(&at),
        };
    }

    /// The text of the line or area at `at`.
    pub fn text(&self, dom: &Dom<'_>, at: usize) -> String {
        if let Some(written) = self.written.get(&at) {
            return written.clone();
        }
        let el = dom.nodes[at].el;
        if el.tag == "textarea" {
            el.text()
        } else {
            // One the page gives no value has that a browser would start it with.
            let start = match kind_of(el).as_str() {
                "color" => "#000000".to_string(),
                "range" => {
                    let said = |name: &str, or: f32| {
                        let v = el.attr(name).and_then(|v| v.trim().parse::<f32>().ok());
                        v.filter(|v| v.is_finite()).unwrap_or(or)
                    };
                    let (least, most) = (said("min", 0.0), said("max", 100.0));
                    format!("{}", least + (most.max(least) - least) / 2.0)
                }
                _ => String::new(),
            };
            el.attr("value")
                .map_or(start, |v| v.replace(['\r', '\n'], ""))
        }
    }

    /// The least and the most a slider goes to, and how far each step is.
    fn span(dom: &Dom<'_>, at: usize) -> (f32, f32, f32) {
        let said = |name: &str, or: f32| {
            let v = dom.nodes[at].el.attr(name);
            let v = v.and_then(|v| v.trim().parse::<f32>().ok());
            v.filter(|v| v.is_finite()).unwrap_or(or)
        };
        let least = said("min", 0.0);
        let step = said("step", 1.0);
        (
            least,
            said("max", 100.0).max(least),
            if step > 0.0 { step } else { 1.0 },
        )
    }

    /// How far along its way the slider at `at` is: from none of it to all.
    pub fn slid(&self, dom: &Dom<'_>, at: usize) -> f32 {
        let (least, most, _) = Self::span(dom, at);
        let v = self.text(dom, at).trim().parse::<f32>();
        let v = v.unwrap_or(least + (most - least) / 2.0);
        ((v - least) / (most - least).max(1e-6)).clamp(0.0, 1.0)
    }

    /// Puts the slider at `at` so far along its way, or so many steps on from where it is.
    pub fn slide(&mut self, dom: &Dom<'_>, at: usize, to: Result<f32, i32>) {
        let (least, most, step) = Self::span(dom, at);
        let part = to.unwrap_or_else(|_| self.slid(dom, at));
        let mut n = super::value::round((most - least) * part / step);
        n += to.err().unwrap_or(0);
        let last = super::value::floor((most - least) / step + 0.001);
        let v = least + n.clamp(0, last) as f32 * step;
        // Without what is only there since numbers are kept in halves.
        self.written.insert(at, super::style::number(v));
    }

    /// Writes `text` at `at`; `false` when it is too long. One that the page made longer
    /// than that may still be made shorter.
    pub fn write(&mut self, dom: &Dom<'_>, at: usize, text: String) -> bool {
        if text.len() > MOST_WRITTEN && text.len() >= self.text(dom, at).len() {
            return false;
        }
        if self.written.len() >= 256 && !self.written.contains_key(&at) {
            return false;
        }
        self.written.insert(at, text);
        true
    }

    pub fn is_ticked(&self, dom: &Dom<'_>, at: usize) -> bool {
        if let Some(&ticked) = self.ticked.get(&at) {
            return ticked;
        }
        let el = dom.nodes[at].el;
        if el.attr("checked").is_none() {
            return false;
        }
        if el.attr("name").is_none() {
            return true;
        }
        if control(el) != Some(Control::Radio) {
            return true;
        }
        // Where the page ticks several of a group, the last of them counts.
        winners(dom).contains(&at)
    }

    /// A press on the box or radio button at `at`.
    pub fn press(&mut self, dom: &Dom<'_>, at: usize) {
        match control(dom.nodes[at].el) {
            Some(Control::Tick) => {
                let now = self.is_ticked(dom, at);
                self.ticked.insert(at, !now);
            }
            Some(Control::Radio) => {
                // Only one of those of a name in a form is chosen.
                let name = dom.nodes[at].el.attr("name");
                let form = form_of(dom, at);
                for other in 0..dom.nodes.len() {
                    let el = dom.nodes[other].el;
                    if control(el) == Some(Control::Radio)
                        && name.is_some()
                        && el.attr("name") == name
                        && form_of(dom, other) == form
                    {
                        self.ticked.insert(other, false);
                    }
                }
                self.ticked.insert(at, true);
            }
            _ => {}
        }
    }

    /// Which of the choices of the `<select>` at `at` is taken.
    pub fn choice(&self, dom: &Dom<'_>, at: usize) -> Option<usize> {
        let all = options(dom, at);
        if let Some(&chosen) = self.chosen.get(&at) {
            return (chosen < all.len()).then_some(chosen);
        }
        let said = all
            .iter()
            .rposition(|&o| dom.nodes[o].el.attr("selected").is_some());
        // Where several may be taken, none is until one is.
        let many = dom.nodes[at].el.attr("multiple").is_some();
        said.or_else(|| all.iter().position(|&o| !many && usable(dom, o)))
    }

    /// Takes the choice `steps` further on, round to the first after the last, past
    /// those that cannot be taken.
    pub fn step(&mut self, dom: &Dom<'_>, at: usize, steps: isize) {
        // Stepping would lose all but one of several.
        if dom.nodes[at].el.attr("multiple").is_some() {
            return;
        }
        let all = options(dom, at);
        let count = all.len() as isize;
        let mut now = self.choice(dom, at).unwrap_or(0) as isize;
        for _ in 0..count {
            now += steps;
            if now < 0 || now >= count {
                return;
            }
            if usable(dom, all[now as usize]) {
                self.chosen.insert(at, now as usize);
                return;
            }
        }
    }

    /// Whether the choice at `option` of the `<select>` at `at` is taken.
    pub fn is_taken(&self, dom: &Dom<'_>, at: usize, option: usize) -> bool {
        let n = || options(dom, at).iter().position(|&o| o == option);
        if dom.nodes[at].el.attr("multiple").is_none() {
            return self.choice(dom, at) == n();
        }
        if let Some(&on) = self.ticked.get(&option) {
            return on;
        }
        match self.chosen.get(&at) {
            Some(&chosen) => Some(chosen) == n(),
            None => dom.nodes[option].el.attr("selected").is_some(),
        }
    }

    /// A press on the choice at `option` of a list: where several may be taken it is taken
    /// with the others, or let go of.
    pub fn press_option(&mut self, dom: &Dom<'_>, option: usize) {
        let Some(at) = list_of(dom, option).filter(|_| usable(dom, option)) else {
            return;
        };
        if dom.nodes[at].el.attr("multiple").is_some() {
            let on = self.is_taken(dom, at, option);
            self.ticked.insert(option, !on);
        } else if let Some(n) = options(dom, at).iter().position(|&o| o == option) {
            self.chosen.insert(at, n);
        }
    }

    /// The values the `<select>` at `at` sends.
    fn taken(&self, dom: &Dom<'_>, at: usize) -> Vec<String> {
        let all = options(dom, at);
        let many = dom.nodes[at].el.attr("multiple").is_some();
        let taken: Vec<usize> = match many {
            true => {
                let is = |o: &usize| self.is_taken(dom, at, *o);
                all.into_iter().filter(is).collect()
            }
            false => self.choice(dom, at).map(|n| all[n]).into_iter().collect(),
        };
        let taken = taken.into_iter().filter(|&o| usable(dom, o));
        taken.map(|o| value_of(dom, o)).collect()
    }

    /// Takes choice `n` of the `<select>` at `at`, if it can be taken.
    pub fn choose(&mut self, dom: &Dom<'_>, at: usize, n: usize) {
        if options(dom, at).get(n).is_some_and(|&o| usable(dom, o)) {
            self.chosen.insert(at, n);
        }
    }

    /// As scripts left the fields of a page, told in its elements.
    pub fn of_page(dom: &Dom<'_>) -> Self {
        let mut fields = Self::default();
        for (at, n) in dom.nodes.iter().enumerate() {
            if let Some(text) = n.el.attr(VALUE) {
                match control(n.el) {
                    Some(Control::Choice) => {
                        let chosen = text.parse().unwrap_or(usize::MAX);
                        fields.chosen.insert(at, chosen);
                    }
                    _ => {
                        fields.written.insert(at, text.to_string());
                    }
                }
            }
            if let Some(on) = n.el.attr(ON) {
                fields.ticked.insert(at, on == "1");
            }
        }
        fields
    }

    /// Tells `dom` what is ticked, chosen and not yet written, for the page's style.
    pub fn show_in(&self, dom: &mut Dom<'_>) {
        let mut ticked = BTreeSet::new();
        let mut unwritten = BTreeSet::new();
        for at in 0..dom.nodes.len() {
            let el = dom.nodes[at].el;
            match control(el) {
                Some(Control::Tick | Control::Radio) if self.is_ticked(dom, at) => {
                    ticked.insert(at);
                }
                Some(Control::Choice) => {
                    let all = options(dom, at);
                    if el.attr("multiple").is_some() {
                        let is = |o: &usize| self.is_taken(dom, at, *o);
                        ticked.extend(all.into_iter().filter(is));
                    } else if let Some(n) = self.choice(dom, at) {
                        ticked.insert(all[n]);
                    }
                }
                Some(Control::Line(_) | Control::Area)
                    if el.attr("placeholder").is_some() && self.text(dom, at).is_empty() =>
                {
                    unwritten.insert(at);
                }
                _ => {}
            }
        }
        dom.focused = self.focus.map(|f| f.0).or(self.ringed);
        let over = |n: &super::dom::Place<'_>| n.el.key == self.hovered;
        dom.hovered = match self.hovered {
            0 => None,
            _ => dom.nodes.iter().position(over),
        };
        dom.ticked = Some(ticked);
        dom.unwritten = unwritten;
        dom.target.clone_from(&self.target);
        for at in 0..dom.nodes.len() {
            if let Some(found) = self.faults(dom, at) {
                dom.faults.insert(at, found);
            }
        }
    }

    /// The field at `at` as it is now, for what is asked of it.
    fn held<T>(&self, dom: &Dom<'_>, at: usize, ask: impl Fn(&Held<'_>) -> T) -> Option<T> {
        let el = dom.nodes[at].el;
        let text = match control(el)? {
            Control::Choice => {
                let chosen = self.choice(dom, at).map(|n| options(dom, at)[n]);
                chosen.map_or_else(String::new, |o| value_of(dom, o))
            }
            _ => self.text(dom, at),
        };
        let wrong = el.attr(WRONG).unwrap_or("");
        Some(ask(&Held {
            live: dom,
            at: at as u32,
            text: &text,
            changed: match el.attr(VALUE) {
                Some(_) => wrong.contains('t'),
                None => self.written.contains_key(&at),
            },
            custom: wrong.contains('c'),
            odd: wrong.contains('p'),
        }))
    }

    /// What is wrong with what is written in the field at `at`; nothing for one that is
    /// left alone.
    pub fn faults(&self, dom: &Dom<'_>, at: usize) -> Option<u16> {
        self.held(dom, at, faults)?
    }

    /// The first field that keeps the form of `by` from being sent, and why.
    pub fn in_the_way(&self, dom: &Dom<'_>, by: usize) -> Option<(usize, String)> {
        let form = form_of(dom, by)?;
        let lets = |at: usize, name: &str| dom.nodes[at].el.attr(name).is_some();
        if lets(form, "novalidate") || lets(by, "formnovalidate") {
            return None;
        }
        (0..dom.nodes.len()).find_map(|at| {
            control(dom.nodes[at].el)?;
            let wrong = self.faults(dom, at).filter(|f| *f != 0)?;
            let why = self.held(dom, at, |held| told(held, wrong));
            (form_of(dom, at) == Some(form)).then_some((at, why?))
        })
    }

    /// Puts all in the form of `at` back to what the page says.
    pub fn reset(&mut self, dom: &Dom<'_>, at: usize) {
        let Some(form) = form_of(dom, at) else {
            return;
        };
        for at in 0..dom.nodes.len() {
            if form_of(dom, at) == Some(form) {
                self.written.remove(&at);
                self.ticked.remove(&at);
                self.chosen.remove(&at);
            }
        }
    }

    /// What goes off when the control at `by` submits its form; nothing when it is in
    /// none, or the form closes a dialog only.
    pub fn send(&self, dom: &Dom<'_>, by: usize) -> Option<Sending> {
        let form = form_of(dom, by)?;
        let presser = dom.nodes[by].el;
        let pressed = control(presser) == Some(Control::Submit);
        // One button that submits is what Enter in a line presses.
        let button = match pressed {
            true => Some(by),
            false => (0..dom.nodes.len()).find(|&at| {
                control(dom.nodes[at].el) == Some(Control::Submit) && form_of(dom, at) == Some(form)
            }),
        };
        // Where the first button cannot be used, Enter sends nothing.
        if button.is_some_and(|at| disabled(dom, at)) {
            return None;
        }
        // Without a button, Enter sends a form of one line only.
        if button.is_none() && !pressed {
            let lines = (0..dom.nodes.len()).filter(|&at| {
                matches!(control(dom.nodes[at].el), Some(Control::Line(_)))
                    && form_of(dom, at) == Some(form)
            });
            if lines.count() > 1 {
                return None;
            }
        }
        let of_form = dom.nodes[form].el;
        let said = |name: &str, own: &str| {
            let button = button.and_then(|at| dom.nodes[at].el.attr(own));
            button.or_else(|| of_form.attr(name)).unwrap_or("")
        };
        let method = said("method", "formmethod").to_ascii_lowercase();
        if method == "dialog" {
            return None;
        }
        let old = old_letters(dom, of_form);
        let mut body = String::new();
        for at in 0..dom.nodes.len() {
            let el = dom.nodes[at].el;
            let (Some(kind), Some(name)) = (control(el), el.attr("name")) else {
                continue;
            };
            // What a list of suggestions holds is no field of the form.
            if name.is_empty()
                || disabled(dom, at)
                || in_a(dom, at, "datalist")
                || form_of(dom, at) != Some(form)
            {
                continue;
            }
            let values = match kind {
                Control::Line(_) if matches!(kind_of(el).as_str(), "email" | "url") => {
                    Vec::from([self.text(dom, at).trim().to_string()])
                }
                Control::Line(_) | Control::Area | Control::Slide | Control::Colour => {
                    Vec::from([self.text(dom, at)])
                }
                Control::Hidden => Vec::from([el.attr("value").unwrap_or("").to_string()]),
                Control::Tick | Control::Radio if self.is_ticked(dom, at) => {
                    Vec::from([el.attr("value").unwrap_or("on").to_string()])
                }
                Control::Choice => self.taken(dom, at),
                Control::Submit if button == Some(at) && image(el) => {
                    // Where in the picture it was pressed; by a key, its corner.
                    for axis in ["x", "y"] {
                        if !body.is_empty() {
                            body.push('&');
                        }
                        encode(name, old, &mut body);
                        body.push('.');
                        body.push_str(axis);
                        body.push_str("=0");
                    }
                    continue;
                }
                Control::Submit if button == Some(at) => {
                    Vec::from([el.attr("value").unwrap_or("").to_string()])
                }
                _ => continue,
            };
            for value in values {
                if body.len() + name.len() + value.len() > MOST_SENT {
                    return None;
                }
                if !body.is_empty() {
                    body.push('&');
                }
                encode(name, old, &mut body);
                body.push('=');
                encode(&value, old, &mut body);
            }
        }
        Some(Sending {
            action: said("action", "formaction").trim().to_string(),
            post: method == "post",
            body,
        })
    }
}

/// Of the radio buttons the page ticks, the last of each name in each form.
fn winners<'d>(dom: &'d Dom<'_>) -> &'d BTreeSet<usize> {
    dom.winners.get_or_init(|| {
        let mut last = BTreeMap::new();
        for at in 0..dom.nodes.len() {
            let el = dom.nodes[at].el;
            if control(el) == Some(Control::Radio)
                && el.attr("checked").is_some()
                && let Some(name) = el.attr("name")
            {
                last.insert((form_of(dom, at), name), at);
            }
        }
        last.into_values().collect()
    })
}

/// The field the `<label>` at `at` names: by `for`, or the first one inside it.
pub fn labelled(dom: &Dom<'_>, at: usize) -> Option<usize> {
    let can = |n: usize| !matches!(control(dom.nodes[n].el), None | Some(Control::Hidden));
    let found = match dom.nodes[at].el.attr("for") {
        Some(id) => dom.ids.get(id).copied(),
        None => dom.within(at).find(|&n| can(n)),
    };
    found.filter(|&n| can(n) && !disabled(dom, n))
}

/// The form the element at `at` belongs to.
pub fn form_of(dom: &Dom<'_>, at: usize) -> Option<usize> {
    if let Some(named) = dom.nodes[at].el.attr("form") {
        let form = dom.ids.get(named).copied();
        return form.filter(|&f| dom.nodes[f].el.tag == "form");
    }
    let mut up = dom.nodes[at].parent;
    while let Some(p) = up {
        if dom.nodes[p].el.tag == "form" {
            return Some(p);
        }
        up = dom.nodes[p].parent;
    }
    None
}

/// Whether it may not be used, by itself or by the set of fields it is in.
pub fn disabled(dom: &Dom<'_>, at: usize) -> bool {
    if dom.nodes[at].el.attr("disabled").is_some() {
        return true;
    }
    let mut up = dom.nodes[at].parent;
    while let Some(p) = up {
        let el = dom.nodes[p].el;
        if el.tag == "fieldset" && el.attr("disabled").is_some() {
            return true;
        }
        up = dom.nodes[p].parent;
    }
    false
}

fn in_a(dom: &Dom<'_>, at: usize, tag: &str) -> bool {
    let mut up = dom.nodes[at].parent;
    while let Some(p) = up {
        if dom.nodes[p].el.tag == tag {
            return true;
        }
        up = dom.nodes[p].parent;
    }
    false
}

/// Whether it is a `<select>` that shows several of its choices at once.
pub fn is_list(el: &Element) -> bool {
    el.tag == "select" && (el.attr("multiple").is_some() || said_rows(el).is_some_and(|n| n > 1))
}

fn said_rows(el: &Element) -> Option<usize> {
    let said = el.attr("size")?.trim().parse::<usize>().ok()?;
    (said > 0).then_some(said.min(1000))
}

/// How many of its choices such a one shows.
pub fn rows(el: &Element) -> usize {
    said_rows(el).unwrap_or(4)
}

/// The `<select>` that shows the choice at `option` on a line of its own.
pub fn list_of(dom: &Dom<'_>, option: usize) -> Option<usize> {
    let node = dom.nodes.get(option).filter(|n| n.el.tag == "option")?;
    let mut up = node.parent;
    while let Some(at) = up {
        if dom.nodes[at].el.tag == "select" {
            return Some(at).filter(|&s| is_list(dom.nodes[s].el));
        }
        up = dom.nodes[at].parent;
    }
    None
}

/// The `<option>`s of the `<select>` at `at`.
pub fn options(dom: &Dom<'_>, at: usize) -> Vec<usize> {
    let all = dom.within(at);
    all.filter(|&o| dom.nodes[o].el.tag == "option").collect()
}

/// Whether an `<option>` can be taken.
pub fn usable(dom: &Dom<'_>, option: usize) -> bool {
    let off = |at: usize| dom.nodes[at].el.attr("disabled").is_some();
    let group = dom.nodes[option].parent;
    !off(option) && !group.is_some_and(|g| dom.nodes[g].el.tag == "optgroup" && off(g))
}

/// What an `<option>` is called.
pub fn label_of(dom: &Dom<'_>, at: usize) -> String {
    let el = dom.nodes[at].el;
    let text = el
        .attr("label")
        .map_or_else(|| el.text(), ToString::to_string);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn value_of(dom: &Dom<'_>, option: usize) -> String {
    let said = dom.nodes[option].el.attr("value");
    // Without one it is its text that is sent, whatever it is labelled.
    let words = || {
        let text = dom.nodes[option].el.text();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    said.map_or_else(words, ToString::to_string)
}

/// Whether the form is sent in the older Western letters: it asks for them, or asks
/// for nothing and the page says it is written in them.
fn old_letters(dom: &Dom<'_>, form: &Element) -> bool {
    let old = |said: &str| {
        let said = said.to_ascii_lowercase();
        said.contains("iso-8859-1") || said.contains("windows-1252")
    };
    if let Some(asked) = form.attr("accept-charset") {
        return old(asked) && !asked.to_ascii_lowercase().contains("utf-8");
    }
    dom.nodes.iter().any(|node| {
        let el = node.el;
        el.tag == "meta"
            && (el.attr("charset").is_some_and(old)
                || el
                    .attr("content")
                    .is_some_and(|c| c.contains("charset=") && old(c)))
    })
}

/// The bytes of `text` in the older letters; what has no place there goes as its number.
fn old_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let high = (128..160u32).find(|&n| windows_1252(n) == Some(c));
        match u8::try_from(u32::from(c)) {
            Ok(b) if !(128..160).contains(&b) => out.push(b),
            _ => match high {
                Some(n) => out.push(n as u8),
                None => out.extend_from_slice(format!("&#{};", u32::from(c)).as_bytes()),
            },
        }
    }
    out
}

fn encode(text: &str, old: bool, out: &mut String) {
    let mut before = 0;
    let bytes = match old {
        true => old_bytes(text),
        false => text.as_bytes().to_vec(),
    };
    for b in bytes {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(char::from(b));
            }
            b' ' => out.push('+'),
            // Lines end the same way whatever they were written with.
            b'\n' if before != b'\r' => out.push_str("%0D%0A"),
            _ => {
                let hex = |n: u8| char::from(b"0123456789ABCDEF"[usize::from(n)]);
                out.push('%');
                out.push(hex(b >> 4));
                out.push(hex(b & 15));
            }
        }
        before = b;
    }
}
