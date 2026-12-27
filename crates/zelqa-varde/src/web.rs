// SPDX-License-Identifier: Apache-2.0
//! `Nettside` (node kind 18): a page drawn by ZELQA's own engine. It runs no script.
//! The style sheets it names are fetched by the host and given to it; a link that is
//! followed, and a form that is sent, is only told to the app.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use zelqa_browser::html::{Document, Element, MAX_PAGE_NODES, Node, parse_page};
use zelqa_browser::layout::{
    Action, Layout, MAX_INTERACTIVE, MAX_ITEMS, Paint, PxRect, text_width,
};
use zelqa_browser::web::dom::Dom;
use zelqa_browser::web::fields::{self, Control, Fields, Sending};
use zelqa_browser::web::letters::{Fonts, Name};
use zelqa_browser::web::out::{Shown, show_filled};
use zelqa_browser::web::pictures::{Pictures, Pix};
use zelqa_browser::web::sheet::Sheets;
use zelqa_design::{Appearance, Color, Palette, type_scale::TRACKING_BODY};
use zelqa_gfx::TextFace;

use crate::app::Key;

/// The most style text of a page that is read, and the most sheets it may name.
const MAX_STYLE: usize = 4 * 1024 * 1024;
const MOST_SHEETS: usize = 40;
const MAX_TITLE: usize = 70;
const CUT: &str = "Siden er lengre enn det ZELQA viser.";

/// The most choices a list shows.
const MOST_CHOICES: usize = 10_000;

/// Some of what a page says of its style, in the order it counts.
#[derive(Debug)]
struct Said {
    /// Where it is, when it is not in the page itself.
    address: Option<String>,
    /// What it says, once that is known; nothing when it did not come.
    text: Option<String>,
    asked: bool,
}

/// A page laid out: the width and height it was for, its parts, and its paper.
type Laid = ((i32, i32), Rc<Layout>, Option<Color>);

/// What can be pressed on a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stop {
    Link(String),
    /// A field, by its place in the page.
    Field(usize),
    /// The words that name a field: a press on them is one on it.
    Label(usize),
}

/// What came of something done to a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Did {
    Nothing,
    /// The page looks otherwise.
    Changed,
    /// A form was sent: where to, and what goes along when it is not in the address.
    Sent {
        url: String,
        body: Option<String>,
    },
}

/// One page, as long as the app shows the same content from the same address.
#[derive(Debug)]
pub struct Page {
    content: String,
    address: String,
    /// What the links are read from: the page's `<base>`, or its address.
    base: String,
    pub(crate) title: String,
    doc: Document,
    said: RefCell<Vec<Said>>,
    /// How many of those the page itself named.
    named: usize,
    sheets: RefCell<Option<Rc<Sheets>>>,
    /// The letters it brings along, as far as they have come.
    fonts: Rc<Fonts>,
    /// Its pictures, likewise.
    pictures: Pictures,
    /// What has been written and chosen in its fields.
    fields: RefCell<Fields>,
    /// The page waits for its style before it is shown, so that it does not jump.
    waits: Cell<bool>,
    /// How high the part of it that is seen is, in CSS pixels.
    pub(crate) view: Cell<i32>,
    laid: RefCell<Option<Laid>>,
    /// Whether it was too high for a window of this width and height.
    too_high: Cell<Option<((i32, i32), bool)>>,
}

/// Pages are white paper, also when the system is dark: that is what they are made for.
pub(crate) fn paper() -> &'static Palette {
    Appearance::Light.palette()
}

impl Page {
    pub(crate) fn new(content: &str, address: &str) -> Self {
        let mut doc = parse_page(content);
        drop_what_is_not_shown(&mut doc.root);
        let scripted = doc.root.find_tag("script").is_some();
        if scripted {
            empty_waiting_boxes(&mut doc.root, &mut false);
        }
        let base = doc.root.find_tag("base").and_then(|b| b.attr("href"));
        let base = base.and_then(|href| zelqa_fetch::Url::parse(address)?.join(href));
        let base = base.map_or_else(|| address.to_string(), |url| url.text());
        let title = doc.root.find_tag("title").map(|t| {
            let all = words(&t.text());
            // It has one line or two above the page, not the whole window.
            match all.char_indices().nth(MAX_TITLE) {
                Some((end, _)) => format!("{}…", &all[..end]),
                None => all,
            }
        });
        let mut said = Vec::new();
        take_styles(&doc.root, &base, &mut said);
        arrange(&mut doc.root);
        let count = nodes_of(&doc.root);
        let onward = sent_on(&doc.root);
        give_a_body(&mut doc.root);
        if let Some(body) = doc.root.find_tag_mut("body") {
            if count >= MAX_PAGE_NODES - 1 {
                body.children.push(paragraph(CUT));
            } else if let Some(to) = onward.filter(|_| words(&body.text_shown()).is_empty()) {
                body.children.push(Node::Element(Element {
                    tag: "a".to_string(),
                    attrs: alloc::vec![("href".to_string(), to)],
                    children: alloc::vec![Node::Text("Siden sender deg videre hit".to_string())],
                }));
            } else if scripted && words(&body.text_shown()).is_empty() {
                body.children.push(paragraph(
                    "Denne siden viser ingenting uten skript, og ZELQA kjører ikke skript.",
                ));
            }
        }
        let waits = said.iter().any(|s: &Said| s.text.is_none());
        Self {
            content: content.to_string(),
            address: address.to_string(),
            base,
            title: title.unwrap_or_default(),
            doc,
            named: said.len(),
            said: RefCell::new(said),
            sheets: RefCell::new(None),
            fonts: Rc::default(),
            pictures: Pictures::default(),
            fields: RefCell::default(),
            waits: Cell::new(waits),
            view: Cell::new(700),
            laid: RefCell::new(None),
            too_high: Cell::new(None),
        }
    }

    /// The next style sheet to be fetched: its number and address.
    pub(crate) fn wants(&self) -> Option<(usize, String)> {
        let mut said = self.said.borrow_mut();
        let at = said.iter().position(|s| !s.asked && s.text.is_none())?;
        said[at].asked = true;
        let address = said[at].address.clone()?;
        Some((at, address))
    }

    /// Takes in a sheet that has come; `None` when it did not.
    pub(crate) fn take_style(&self, at: usize, text: Option<String>) {
        let mut said = self.said.borrow_mut();
        let read: usize = said
            .iter()
            .filter_map(|s| s.text.as_ref())
            .map(String::len)
            .sum();
        let text = text
            .filter(|t| t.len() + read <= MAX_STYLE)
            .unwrap_or_default();
        // What it names in turn counts before it.
        let from = said[at].address.clone().unwrap_or_default();
        let imports = Sheets::default().add(&text);
        said[at].text = Some(text);
        for name in imports.into_iter().rev() {
            let address = zelqa_fetch::Url::parse(&from).and_then(|u| u.join(&name));
            let Some(address) = address.map(|u| u.text()) else {
                continue;
            };
            let known = said.iter().any(|s| s.address.as_ref() == Some(&address));
            if !known && said.len() < MOST_SHEETS {
                // The numbers of those under way must stay, so it stands last in the list
                // and says itself where it belongs.
                said.push(Said {
                    address: Some(address),
                    text: None,
                    asked: false,
                });
            }
        }
        if said.iter().all(|s| s.text.is_some()) {
            drop(said);
            self.show_now();
        }
    }

    /// The next font its words need: its name and address.
    pub(crate) fn wants_font(&self) -> Option<(Name, String)> {
        loop {
            let name = self.fonts.wants()?;
            let address = zelqa_fetch::Url::parse(&name.from).and_then(|u| u.join(&name.source));
            match address {
                Some(address) => return Some((name, address.text())),
                None => self.fonts.take(&name, None),
            };
        }
    }

    /// Whether there is one to be asked for.
    pub(crate) fn is_wanting_fonts(&self) -> bool {
        self.fonts.is_wanting()
    }

    /// Takes in a font that has come; `None` when it did not. Whether the page may now look
    /// otherwise.
    pub(crate) fn take_font(&self, name: &Name, file: Option<&[u8]>) -> bool {
        self.fonts.take(name, file)
    }

    /// The next picture its boxes need: as the page writes it, and its address. One
    /// that is written out in the page itself has none.
    pub(crate) fn wants_picture(&self) -> Option<(String, Option<String>)> {
        loop {
            let source = self.pictures.wants()?;
            if source.starts_with("data:") {
                return Some((source, None));
            }
            let address = zelqa_fetch::Url::parse(&self.base).and_then(|u| u.join(&source));
            match address {
                Some(address) => return Some((source, Some(address.text()))),
                None => self.pictures.take(&source, None),
            };
        }
    }

    pub(crate) fn is_wanting_pictures(&self) -> bool {
        self.pictures.is_wanting()
    }

    #[cfg(test)]
    pub(crate) fn picture_room(&self) -> usize {
        self.pictures.room()
    }

    /// Takes in a picture file that has come; `None` when it did not. Whether the page
    /// now looks otherwise.
    pub(crate) fn take_picture(&self, source: &str, file: Option<&[u8]>) -> bool {
        // One there is no room for is not unpacked at all.
        let room = self.pictures.room();
        let fits = |file: &&[u8]| {
            crate::image::held(file).is_some_and(|(w, h)| w as usize * h as usize <= room)
        };
        // A drawing says its size in words, and is made no larger than it may be.
        let picture = file.and_then(|file| match crate::image::size(file) {
            Some(_) => Some(file).filter(fits).and_then(unpacked),
            None => zelqa_browser::web::out::drawn_file(file),
        });
        self.pictures.take(source, picture)
    }

    /// Whether it still waits for its style.
    pub(crate) fn is_waiting(&self) -> bool {
        self.waits.get()
    }

    /// Shows the page with the style there is.
    pub(crate) fn show_now(&self) {
        self.waits.set(false);
        *self.sheets.borrow_mut() = None;
        *self.laid.borrow_mut() = None;
        self.too_high.set(None);
    }

    fn sheets(&self) -> Rc<Sheets> {
        let mut held = self.sheets.borrow_mut();
        let made = held.get_or_insert_with(|| {
            let mut sheets = Sheets::default();
            let said = self.said.borrow();
            let named = self.named;
            // Those that other sheets named come before all that names them.
            for one in said[named..].iter().chain(&said[..named]) {
                if let Some(text) = &one.text {
                    sheets.add_from(text, one.address.as_deref().unwrap_or(""));
                }
            }
            Rc::new(sheets)
        });
        made.clone()
    }

    pub(crate) fn is(&self, content: &str, address: &str) -> bool {
        self.content == content && self.address == address
    }

    /// The `#name` the page's address ends in.
    pub(crate) fn name(&self) -> Option<&str> {
        self.address.find('#').map(|at| &self.address[at..])
    }

    /// How wide it is laid out in a window `width` wide: there is a scroll bar of `bar`
    /// beside it when it is higher than the window.
    pub(crate) fn width_in(&self, width: i32, bar: i32) -> i32 {
        let size = (width, self.view.get());
        let too_high = match self.too_high.get() {
            Some((held, too_high)) if held == size => too_high,
            _ => {
                let too_high = self.laid(width).height > size.1;
                self.too_high.set(Some((size, too_high)));
                too_high
            }
        };
        if too_high {
            (width - bar).max(1)
        } else {
            width
        }
    }

    /// The page laid out `width` CSS pixels wide.
    pub(crate) fn laid(&self, width: i32) -> Rc<Layout> {
        self.laid_on(width).0
    }

    /// What the page wants behind its words, if it says.
    pub(crate) fn behind(&self, width: i32) -> Option<Color> {
        self.laid_on(width).1
    }

    fn laid_on(&self, width: i32) -> (Rc<Layout>, Option<Color>) {
        let size = (width, self.view.get());
        if let Some((held, layout, behind)) = &*self.laid.borrow()
            && *held == size
        {
            return (layout.clone(), *behind);
        }
        if self.waits.get() {
            return (Rc::new(Layout::default()), None);
        }
        let shown = show_filled(
            &self.doc.root,
            &self.sheets(),
            (&self.fonts, &self.pictures, &self.fields.borrow()),
            width,
            size.1,
        );
        let Shown { mut layout, behind } = shown;
        // The engine stops one short of the most.
        let cut = if layout.paints.len() >= MAX_ITEMS - 1 {
            // Said at the end of what is there, in the place of the last words.
            layout.paints.pop();
            Some(CUT)
        } else {
            let full = layout.interactive.len() >= MAX_INTERACTIVE;
            full.then_some("Siden har flere lenker enn ZELQA kan følge.")
        };
        if let Some(said) = cut {
            let px = 14;
            layout.paints.push(Paint::Text {
                x: 12,
                baseline: layout.height + 20,
                text: said.to_string(),
                px,
                bold: true,
                face: TextFace::default(),
                own: None,
                color: paper().text,
                underline: false,
                width: text_width(said, px, true, TextFace::default()),
                tracking: TRACKING_BODY,
                fine: 0,
            });
            layout.height += 32;
        }
        let layout = Rc::new(layout);
        *self.laid.borrow_mut() = Some((size, layout.clone(), behind));
        (layout, behind)
    }

    /// The links of the page laid out `width` wide, in the order they are read.
    #[cfg(test)]
    pub(crate) fn links(&self, width: i32) -> Vec<(PxRect, String)> {
        let laid = self.laid(width);
        let links = laid.interactive.iter().filter_map(|i| match &i.action {
            Action::Link { href } => Some((i.rect, href.clone())),
            _ => None,
        });
        links.collect()
    }

    /// All that can be pressed, in the order it is read: links and fields.
    pub(crate) fn stops(&self, width: i32) -> Vec<(PxRect, Stop)> {
        let laid = self.laid(width);
        let mut all: Vec<(PxRect, Stop)> = Vec::new();
        for i in &laid.interactive {
            let stop = match &i.action {
                Action::Link { href } => Stop::Link(href.clone()),
                Action::TextInput { id } | Action::Checkbox { id } | Action::Button { id } => {
                    let (kind, at): (fn(usize) -> Stop, &str) = match id.strip_prefix("label:") {
                        Some(at) => (Stop::Label, at),
                        None => (Stop::Field, id),
                    };
                    let Ok(at) = at.parse() else {
                        continue;
                    };
                    kind(at)
                }
            };
            all.push((i.rect, stop));
        }
        all
    }

    fn changed(&self) -> Did {
        *self.laid.borrow_mut() = None;
        Did::Changed
    }

    /// The field that is written in, if any.
    pub(crate) fn writing(&self) -> Option<usize> {
        self.fields.borrow().focus.map(|f| f.0)
    }

    /// No field has the keyboard any more.
    pub(crate) fn blur(&self) {
        let mut held = self.fields.borrow_mut();
        let had = held.focus.take().is_some() | held.ringed.take().is_some();
        drop(held);
        if had {
            self.changed();
        }
    }

    /// Whether some field or button on the page has the keyboard.
    pub(crate) fn has_focus(&self) -> bool {
        let held = self.fields.borrow();
        held.focus.is_some() || held.ringed.is_some()
    }

    /// The choices of the `<select>` at `at`, with whether each can be taken, and the
    /// one taken. None when no list is to be opened for it.
    pub(crate) fn choices(&self, at: usize) -> Option<(Vec<(String, bool)>, usize)> {
        let dom = Dom::new(&self.doc.root);
        let el = dom.nodes.get(at)?.el;
        let one = fields::control(el) == Some(Control::Choice) && el.attr("multiple").is_none();
        if !one || fields::disabled(&dom, at) {
            return None;
        }
        let all = fields::options(&dom, at);
        let named: Vec<(String, bool)> = all
            .into_iter()
            .take(MOST_CHOICES)
            .map(|o| (fields::label_of(&dom, o), fields::usable(&dom, o)))
            .collect();
        let on = self.fields.borrow().choice(&dom, at).unwrap_or(0);
        // One whose taken choice is past the end of the list is not opened: a press
        // in it would change what is sent without showing from what.
        (on < named.len()).then_some((named, on))
    }

    /// Takes choice `n` of the `<select>` at `at`.
    pub(crate) fn choose(&self, at: usize, n: usize) -> Did {
        let dom = Dom::new(&self.doc.root);
        self.fields.borrow_mut().choose(&dom, at, n);
        self.changed()
    }

    /// Enter on a field or button the keyboard is on. A box or a choice is not changed
    /// by it: it sends the form, as in a line.
    pub(crate) fn enter_on(&self, at: usize) -> Did {
        let dom = Dom::new(&self.doc.root);
        let kind = dom.nodes.get(at).and_then(|n| fields::control(n.el));
        if matches!(kind, Some(Control::Tick | Control::Radio | Control::Choice))
            && !fields::disabled(&dom, at)
        {
            let sending = self.fields.borrow().send(&dom, at);
            return sending.map_or(Did::Nothing, |s| self.sent(s));
        }
        self.press(at)
    }

    /// A press on the words of a label. A choice is only gone to: taking the next
    /// one would change what is sent.
    pub(crate) fn press_label(&self, at: usize) -> Did {
        let dom = Dom::new(&self.doc.root);
        let kind = dom.nodes.get(at).and_then(|n| fields::control(n.el));
        if kind == Some(Control::Choice) {
            return self.enter(at);
        }
        self.press(at)
    }

    /// Gives the field at `at` the keyboard, when it is one to write in.
    pub(crate) fn enter(&self, at: usize) -> Did {
        let dom = Dom::new(&self.doc.root);
        let kind = dom.nodes.get(at).and_then(|n| fields::control(n.el));
        if !matches!(kind, Some(Control::Line(_) | Control::Area)) {
            self.blur();
            self.fields.borrow_mut().ringed = Some(at);
            return self.changed();
        }
        let mut held = self.fields.borrow_mut();
        let end = held.text(&dom, at).len();
        held.focus = Some((at, end));
        held.follow = true;
        held.ringed = None;
        drop(held);
        self.changed()
    }

    /// A press on the field at `at`.
    pub(crate) fn press(&self, at: usize) -> Did {
        let dom = Dom::new(&self.doc.root);
        if at >= dom.nodes.len() || fields::disabled(&dom, at) {
            return Did::Nothing;
        }
        let kind = fields::control(dom.nodes[at].el);
        if matches!(kind, Some(Control::Line(_) | Control::Area)) {
            return self.enter(at);
        }
        self.blur();
        let mut held = self.fields.borrow_mut();
        match kind {
            Some(Control::Tick | Control::Radio) => held.press(&dom, at),
            Some(Control::Choice) => held.step(&dom, at, 1),
            Some(Control::Reset) => held.reset(&dom, at),
            Some(Control::Submit) => {
                let sending = held.send(&dom, at);
                return sending.map_or(Did::Nothing, |s| self.sent(s));
            }
            _ => return Did::Nothing,
        }
        drop(held);
        self.changed()
    }

    /// A key for the field that is written in; `None` when it is not for the field.
    pub(crate) fn key(&self, key: Key) -> Option<Did> {
        let at = self.writing()?;
        let dom = Dom::new(&self.doc.root);
        let el = dom.nodes[at].el;
        let area = el.tag == "textarea";
        let fixed = el.attr("readonly").is_some();
        let mut held = self.fields.borrow_mut();
        held.follow = true;
        let mut text = held.text(&dom, at);
        let mut caret = held.focus.map_or(0, |f| f.1).min(text.len());
        while !text.is_char_boundary(caret) {
            caret -= 1;
        }
        let before = text[..caret].chars().next_back().map_or(0, char::len_utf8);
        let after = text[caret..].chars().next().map_or(0, char::len_utf8);
        let mut put = None;
        match key {
            // Read only, it is walked in but not changed.
            Key::Backspace | Key::Delete | Key::Char(_) if fixed => {}
            Key::Enter if fixed && area => {}
            Key::Char(c) if !c.is_control() => put = Some(c),
            Key::Enter if area => put = Some('\n'),
            Key::Enter => {
                let sending = held.send(&dom, at);
                drop(held);
                return Some(sending.map_or(Did::Nothing, |s| self.sent(s)));
            }
            Key::Backspace => {
                text.drain(caret - before..caret);
                caret -= before;
            }
            Key::Delete => {
                text.drain(caret..caret + after);
            }
            Key::Left => caret -= before,
            Key::Right => caret += after,
            Key::Home => caret = line_of(&text, caret).0,
            Key::End => caret = line_of(&text, caret).1,
            Key::Up | Key::Down if area => {
                let (start, end) = line_of(&text, caret);
                let column = text[start..caret].chars().count();
                let other = match key {
                    Key::Up if start > 0 => Some(line_of(&text, start - 1)),
                    Key::Down if end < text.len() => Some(line_of(&text, end + 1)),
                    _ => None,
                };
                if let Some((start, end)) = other {
                    let at = text[start..end].char_indices().nth(column);
                    caret = at.map_or(end, |(i, _)| start + i);
                }
            }
            _ => return None,
        }
        if let Some(c) = put
            && !fields::fitting(el, &text, c.encode_utf8(&mut [0; 4])).is_empty()
        {
            text.insert(caret, c);
            caret += c.len_utf8();
        }
        if held.write(&dom, at, text) {
            held.focus = Some((at, caret));
        }
        drop(held);
        Some(self.changed())
    }

    /// Puts `new` where the caret is, as when it is pasted.
    pub(crate) fn paste(&self, new: &str) -> Option<Did> {
        let at = self.writing()?;
        let dom = Dom::new(&self.doc.root);
        let el = dom.nodes[at].el;
        if el.attr("readonly").is_some() {
            return Some(Did::Nothing);
        }
        let mut held = self.fields.borrow_mut();
        held.follow = true;
        let mut text = held.text(&dom, at);
        let mut caret = held.focus.map_or(0, |f| f.1).min(text.len());
        while !text.is_char_boundary(caret) {
            caret -= 1;
        }
        // A line has no line breaks, so those of what is pasted are dropped.
        let new = match el.tag == "textarea" {
            true => new.replace("\r\n", "\n"),
            false => new.replace(['\r', '\n'], ""),
        };
        let new = fields::fitting(el, &text, &new);
        text.insert_str(caret, new);
        if held.write(&dom, at, text) {
            held.focus = Some((at, caret + new.len()));
        }
        drop(held);
        Some(self.changed())
    }

    /// Turns the wheel over a point of the page: `true` when an area there took it.
    pub(crate) fn wheel(&self, width: i32, (x, y): (i32, i32), by: i32) -> bool {
        let laid = self.laid(width);
        let under = laid.interactive.iter().find_map(|i| match &i.action {
            Action::TextInput { id } if i.rect.contains(x, y) => id.parse::<usize>().ok(),
            _ => None,
        });
        let Some(at) = under else {
            return false;
        };
        let mut held = self.fields.borrow_mut();
        let Some(&(now, most)) = held.scroll.borrow().get(&at) else {
            return false;
        };
        let to = (now + by).clamp(0, most);
        if to == now {
            return false;
        }
        held.scroll.borrow_mut().insert(at, (to, most));
        held.follow = false;
        drop(held);
        self.changed();
        true
    }

    /// Takes the choice of the field at `at` further on or back.
    pub(crate) fn step(&self, at: usize, steps: isize) -> Option<Did> {
        let dom = Dom::new(&self.doc.root);
        let el = dom.nodes.get(at)?.el;
        if fields::control(el) != Some(Control::Choice) || fields::disabled(&dom, at) {
            return None;
        }
        self.fields.borrow_mut().step(&dom, at, steps);
        Some(self.changed())
    }

    /// Where what a form sends goes. Only to the web.
    fn sent(&self, sending: Sending) -> Did {
        let Sending { action, post, body } = sending;
        let to = match action.is_empty() {
            true => Some(self.address.clone()),
            false => {
                let base = zelqa_fetch::Url::parse(&self.base);
                base.and_then(|base| base.join(&action)).map(|u| u.text())
            }
        };
        let Some(mut url) = to.filter(|u| u.starts_with("https://") || u.starts_with("http://"))
        else {
            return Did::Nothing;
        };
        url.truncate(url.find('#').unwrap_or(url.len()));
        // What is written on a secure page is not sent on in the open.
        if self.address.starts_with("https://")
            && let Some(rest) = url.strip_prefix("http://")
        {
            url = format!("https://{rest}");
        }
        if post {
            return Did::Sent {
                url,
                body: Some(body),
            };
        }
        url.truncate(url.find('?').unwrap_or(url.len()));
        url.push('?');
        url.push_str(&body);
        Did::Sent { url, body: None }
    }

    /// The full address a link of this page leads to. A link of another kind, as
    /// `mailto:`, is given as it is, for the app to say that it cannot be opened.
    pub(crate) fn lead(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        // An address with a name of its own before the path is no page.
        let head = href.split(['/', '?', '#']).next().unwrap_or("");
        // One that cannot be made out is given as it is, for the app to say so.
        let joined = |to: &str| {
            let url = zelqa_fetch::Url::parse(&self.base).and_then(|base| base.join(to));
            Some(url.map_or_else(|| to.to_string(), |url| url.text()))
        };
        let Some((scheme, rest)) = href.split_once(':').filter(|_| head.contains(':')) else {
            return joined(href);
        };
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Some(format!("{scheme}:{rest}"));
        }
        joined(&format!("{scheme}:{rest}"))
    }

    /// How far down the place a `#` link names is, laid out `width` wide.
    pub(crate) fn place(&self, href: &str, width: i32) -> Option<i32> {
        let name = href.trim().strip_prefix('#')?;
        if name.is_empty() || name == "top" {
            return Some(0);
        }
        let laid = self.laid(width);
        laid.anchors.iter().find(|a| a.0 == name).map(|a| a.1)
    }
}

/// Where the line that byte `at` of `text` is in begins and ends.
fn line_of(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    (start, end)
}

/// The pixels of a picture file.
fn unpacked(file: &[u8]) -> Option<Pix> {
    let picture = crate::image::decode(file)?;
    Some(Pix {
        w: picture.w,
        h: picture.h,
        px: picture.px,
    })
}

/// The address a page sends its reader on to, when that is all it does: it says where
/// with `refresh` and shows nothing of its own. Never from a sealed page to an open one.
pub(crate) fn sends_on(content: &str, address: &str) -> Option<String> {
    // Most pages say nothing of the kind, and need not be read twice.
    let said = |w: &[u8]| w.eq_ignore_ascii_case(b"refresh");
    if !content.as_bytes().windows(7).any(said) {
        return None;
    }
    let mut doc = parse_page(content);
    drop_what_is_not_shown(&mut doc.root);
    let to = sent_on(&doc.root)?;
    // One that waits long means to be read, and so does one with something to see or
    // to press, though it has no words.
    const SEEN: [&str; 11] = [
        "img", "form", "input", "button", "select", "textarea", "iframe", "video", "svg", "canvas",
        "object",
    ];
    if waits_long(&doc.root) || SEEN.iter().any(|tag| doc.root.find_tag(tag).is_some()) {
        return None;
    }
    arrange(&mut doc.root);
    give_a_body(&mut doc.root);
    let body = doc.root.find_tag("body");
    if body.is_some_and(|b| !words(&b.text_shown()).is_empty()) {
        return None;
    }
    let from = zelqa_fetch::Url::parse(address)?;
    let to = from.join(&to)?;
    (to.secure || !from.secure)
        .then(|| to.text())
        .filter(|t| *t != from.text())
}

/// Whether the page asks to be left up for more than a few seconds first.
fn waits_long(root: &Element) -> bool {
    let mut all = Vec::new();
    root.walk(&mut all);
    all.iter().any(|e| {
        let kind = e.attr("http-equiv").unwrap_or("");
        let said = e.attr("content").unwrap_or("");
        let seconds = said.split([';', ',']).next().unwrap_or("").trim();
        e.tag == "meta"
            && kind.eq_ignore_ascii_case("refresh")
            && seconds.parse::<f32>().is_ok_and(|s| s > 5.0)
    })
}

/// Where a page that only sends its reader on wants them.
fn sent_on(root: &Element) -> Option<String> {
    let mut all = Vec::new();
    root.walk(&mut all);
    let refresh = all.into_iter().find(|e| {
        let kind = e.attr("http-equiv").unwrap_or("");
        e.tag == "meta" && kind.eq_ignore_ascii_case("refresh")
    })?;
    let said = refresh.attr("content")?;
    // As in `5; url='/new'`.
    let at = said.to_ascii_lowercase().find("url=")?;
    let to = said[at + 4..].trim().trim_matches(['\'', '"']);
    (!to.is_empty()).then(|| to.to_string())
}

/// The text with runs of white space made one space.
fn words(text: &str) -> String {
    let text = text.replace('\u{ad}', "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the page says of its style, and which sheets it names.
fn take_styles(el: &Element, base: &str, out: &mut Vec<Said>) {
    let kind = el.attr("type").unwrap_or("").to_ascii_lowercase();
    let css = kind.is_empty() || kind == "text/css";
    // Said for paper, or for something else that is not this screen.
    let media = el.attr("media").unwrap_or("").to_ascii_lowercase();
    let wrapped = |text: String| match media.trim() {
        "" | "all" | "screen" => text,
        media => format!("@media {media} {{{text}}}"),
    };
    if el.tag == "style" && css {
        let read: usize = out
            .iter()
            .filter_map(|s| s.text.as_ref())
            .map(String::len)
            .sum();
        let text = el.text();
        if read + text.len() <= MAX_STYLE {
            out.push(Said {
                address: Some(base.to_string()),
                text: Some(wrapped(text)),
                asked: true,
            });
        }
        return;
    }
    if el.tag == "link" && css && out.len() < MOST_SHEETS && media.trim() != "print" {
        let rel = el.attr("rel").unwrap_or("").to_ascii_lowercase();
        let mut rel = rel.split_ascii_whitespace();
        let sheet = rel.clone().any(|r| r == "stylesheet") && !rel.any(|r| r == "alternate");
        let href = el.attr("href").filter(|h| sheet && !h.trim().is_empty());
        let address = href.and_then(|h| zelqa_fetch::Url::parse(base)?.join(h.trim()));
        if let Some(address) = address {
            out.push(Said {
                address: Some(address.text()),
                text: None,
                asked: false,
            });
        }
        return;
    }
    for child in &el.children {
        if let Node::Element(child) = child {
            take_styles(child, base, out);
        }
    }
}

fn holds_fields(el: &Element) -> bool {
    matches!(
        el.tag.as_str(),
        "input" | "select" | "textarea" | "button" | "form"
    ) || el
        .children
        .iter()
        .any(|c| matches!(c, Node::Element(inner) if holds_fields(inner)))
}

/// What is said once where a page holds room open for what its scripts were to bring.
const NOT_BROUGHT: &str = "Her kommer innholdet med skript, som ZELQA ikke kjører ennå.";

/// Empties the grey boxes a page shows while its scripts fetch what goes in them.
/// They are never filled here, and there may be screen after screen of them. Each keeps
/// its tag and its names, so that one the page's style hides stays hidden.
fn empty_waiting_boxes(el: &mut Element, said: &mut bool) {
    for child in &mut el.children {
        let Node::Element(inner) = child else {
            continue;
        };
        if !is_waiting_box(inner) {
            empty_waiting_boxes(inner, said);
            continue;
        }
        inner.children.clear();
        // As low as what is left in it, whatever room the style held open.
        let height = "height:auto;min-height:0;aspect-ratio:auto;padding-top:0;padding-bottom:0";
        match inner.attrs.iter_mut().find(|a| a.0 == "style") {
            Some(style) => {
                style.1.push(';');
                style.1.push_str(height);
            }
            None => inner.attrs.push(("style".into(), height.into())),
        }
        // Said once, and not in one that says itself it is not shown.
        let hidden = inner
            .attr("style")
            .is_some_and(|s| s.contains("display:none"))
            || inner.attr("class").is_some_and(|c| {
                c.split_ascii_whitespace()
                    .any(|c| matches!(c, "d-none" | "hidden" | "is-hidden"))
            });
        if !*said && !hidden {
            inner.children.push(paragraph(NOT_BROUGHT));
            *said = true;
        }
    }
}

/// Named as a stand-in, and holding nothing: no words, nothing to see and nothing to
/// press.
fn is_waiting_box(el: &Element) -> bool {
    let named = |name: &str| {
        let name = name.to_ascii_lowercase();
        // `no-skeleton`, `has-shimmer` and `skeleton-loaded` say something else.
        (name.contains("skeleton") || name.contains("shimmer"))
            && !name.starts_with("no-")
            && !name.starts_with("has-")
            && !name.ends_with("loaded")
    };
    const SEEN: [&str; 11] = [
        "a", "img", "svg", "video", "picture", "canvas", "iframe", "object", "input", "button",
        "form",
    ];
    let class = el.attr("class").unwrap_or("");
    (named(&el.tag) || class.split_ascii_whitespace().any(named))
        && !matches!(el.tag.as_str(), "html" | "body")
        && words(&el.text_shown()).is_empty()
        && !SEEN.iter().any(|tag| el.find_tag(tag).is_some())
        && !el.attr("style").is_some_and(|s| s.contains("url("))
}

/// What a page says to nobody: what it hides, and drawings that are not drawn here.
fn drop_what_is_not_shown(el: &mut Element) {
    el.children.retain_mut(|child| {
        let Node::Element(inner) = child else {
            return true;
        };
        // What is hidden but holds fields is kept, for those are sent; the style hides it.
        let hidden = matches!(inner.tag.as_str(), "template" | "iframe" | "object")
            || (inner.attr("hidden").is_some() && !holds_fields(inner));
        if !hidden {
            drop_what_is_not_shown(inner);
        }
        !hidden
    });
}

fn element(tag: &str, children: Vec<Node>) -> Node {
    Node::Element(Element {
        tag: tag.to_string(),
        attrs: Vec::new(),
        children,
    })
}

fn paragraph(text: &str) -> Node {
    element("p", alloc::vec![Node::Text(text.to_string())])
}

/// The line break right after `<pre>` is not part of the text. That of a `<textarea>`
/// is left to what reads its value.
fn arrange(el: &mut Element) {
    if el.tag == "pre"
        && let Some(Node::Text(first)) = el.children.first_mut()
        && let Some(rest) = first.strip_prefix('\n').map(str::to_string)
    {
        *first = rest;
    }
    for child in &mut el.children {
        if let Node::Element(inner) = child {
            arrange(inner);
        }
    }
}

fn nodes_of(el: &Element) -> usize {
    let below = el.children.iter().map(|child| match child {
        Node::Element(inner) => nodes_of(inner),
        Node::Text(_) => 1,
    });
    1 + below.sum::<usize>()
}

/// Every page has an `<html>` and a `<body>`, said or not, so that rules for them reach
/// it and it has a margin like every other.
fn give_a_body(root: &mut Element) {
    if root.find_tag("html").is_none() {
        let all = core::mem::take(&mut root.children);
        root.children.push(element("html", all));
    }
    if root.find_tag("body").is_some() {
        return;
    }
    let holder = match root.children.iter_mut().find_map(|c| match c {
        Node::Element(e) if e.tag == "html" => Some(e),
        _ => None,
    }) {
        Some(html) => html,
        None => root,
    };
    let all = core::mem::take(&mut holder.children);
    let (head, rest): (Vec<Node>, Vec<Node>) = all.into_iter().partition(|c| {
        matches!(c, Node::Element(e) if matches!(e.tag.as_str(), "head" | "title" | "style" | "meta"))
    });
    holder.children = head;
    holder.children.push(element("body", rest));
}
