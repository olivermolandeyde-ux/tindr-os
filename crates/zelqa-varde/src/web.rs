// SPDX-License-Identifier: Apache-2.0
//! `Nettside` (node kind 18): a page drawn by ZELQA's own engine, with its scripts run by
//! `zelqa-page`.
//! The style sheets it names are fetched by the host and given to it; a link that is
//! followed, and a form that is sent, is only told to the app.

use alloc::collections::BTreeMap;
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
use zelqa_browser::web::fields::{self, Control, Fields, Known, Sending};
use zelqa_browser::web::letters::{Fonts, Name, SYSTEM};
use zelqa_browser::web::moves::Moves;
use zelqa_browser::web::out::{Shown, show_filled};
use zelqa_browser::web::pictures::{self, FROM, Pictures, Pix, source};
use zelqa_browser::web::sheet::{Beside, HOST, Import, Put, SHADE, Sheets, Shelf, imports};
use zelqa_browser::web::style::{Styled, Which, looked_at, styled};
use zelqa_design::{Appearance, Color, Palette, type_scale::TRACKING_BODY};
use zelqa_gfx::TextFace;
use zelqa_page::{Answer, Ask, Keeper, Scripts, Stands, Wish};

mod frames;
pub mod probe;

pub(crate) use frames::lets;

use crate::app::Key;

/// The most style text of a page that is read, and the most sheets it may name.
const MAX_STYLE: usize = 8 * 1024 * 1024;
const MOST_SHEETS: usize = 400;
const MAX_TITLE: usize = 70;
/// What a page says whose scripts have run and left it empty.
const BARE: &str = "Siden er tom: skriptene på den viste ingenting.";
const CUT: &str = "Siden er lengre enn det ZELQA viser.";

/// How much of what goes wrong in the scripts of one page is put in the log.
const MOST_WRONG: u32 = 30;

/// The most choices a list shows.
const MOST_CHOICES: usize = 10_000;

/// Some of what a page says of its style, in the order it counts.
#[derive(Debug, Clone)]
struct Said {
    /// Which it is, however the others change.
    id: usize,
    /// Where it is, when it is not in the page itself.
    address: Option<String>,
    /// What it says, once that is known; nothing when it did not come.
    text: Option<Rc<str>>,
    asked: bool,
    /// What casts the shadows it stands in; nothing for one of the page itself.
    hosts: Vec<u32>,
    /// What it counts under: what its element says of `media`, or what the sheet that asked
    /// for it says, the outermost first.
    within: Vec<String>,
    /// The address of the sheet that asked for it, which it counts right before.
    by: Option<String>,
}

/// All of the sheets that have come, in the order they count: those a page names, each
/// after what it asks for itself.
fn in_order<'a>(named: &'a [Said], asked_for: &'a [Said]) -> Vec<Put<'a>> {
    fn put<'a>(
        one: &'a Said,
        hosts: &'a [u32],
        within: &[&'a str],
        asked_for: &'a [Said],
        around: &mut Vec<&'a str>,
        out: &mut Vec<Put<'a>>,
    ) {
        let (Some(text), from) = (&one.text, one.address.as_deref().unwrap_or("")) else {
            return;
        };
        // One that asks for itself in the end, or a page that never ends, goes no further.
        if around.contains(&from) || out.len() > 2000 {
            return;
        }
        let mut within = within.to_vec();
        within.extend(one.within.iter().map(String::as_str));
        around.push(from);
        for other in asked_for.iter().filter(|o| o.by.as_deref() == Some(from)) {
            put(other, hosts, &within, asked_for, around, out);
        }
        around.pop();
        out.push(Put {
            text,
            from,
            hosts,
            within,
        });
    }
    let mut out = Vec::new();
    for one in named {
        put(one, &one.hosts, &[], asked_for, &mut Vec::new(), &mut out);
    }
    out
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
    /// The reader is to be told something about the field at this place of the page.
    Tell(usize, String),
    /// A form was sent: where to, and what goes along when it is not in the address.
    Sent {
        url: String,
        body: Option<String>,
    },
}

/// What the scripts of a page want of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wished {
    Go(String),
    /// A `#` link on the page itself.
    Place(String),
    /// Down to so many CSS pixels.
    Scroll(i32),
    Did(Did),
}

/// How many elements a script may ask of before all are looked at.
const ASKS_ONE_BY_ONE: usize = 4;

/// How the page looks for its scripts, with the style there was when this was made.
struct Measured {
    /// The sheets the page had then, how many of them it names itself, and what it is read
    /// from: scripts put more on it, and ask at once how that looks.
    said: Vec<Said>,
    named: usize,
    base: String,
    /// The sheets of the page as it was last asked about, and what they were made of.
    fresh: RefCell<(Vec<Said>, Rc<Sheets>)>,
    shelf: Rc<RefCell<Shelf>>,
    fonts: Rc<Fonts>,
    size: (i32, i32),
    /// How far what is scrolled by itself has gone, by its element.
    rolled: BTreeMap<u32, (i32, i32)>,
    moves: Rc<Moves>,
    known: Rc<RefCell<Known>>,
    pictures: Rc<Pictures>,
    /// What has been asked about lately, for one version of the page.
    styles: RefCell<Styles>,
}

/// The version, how the elements asked about look, by their key and the part beside them,
/// and the page.
type Styles = (
    u64,
    BTreeMap<(u32, String), Option<Rc<Styled>>>,
    Option<Element>,
);

fn stands_in(layout: &Layout) -> Stands {
    let place = |r: &PxRect| [r.x as f32, r.y as f32, r.w as f32, r.h as f32];
    let places = layout.places.iter().map(|(key, r)| (*key, place(r)));
    Stands {
        places: places.collect(),
        inside: layout.inside.clone(),
        sizes: layout.sizes.clone(),
        tracks: layout.tracks.clone(),
        rolled: gone_in(layout),
    }
}

/// How far what is scrolled by itself has gone, by its element.
fn gone_in(layout: &Layout) -> Vec<(u32, (i32, i32))> {
    layout.areas.iter().map(|a| (a.key, a.gone)).collect()
}

impl Measured {
    fn sheets(&self) -> Rc<Sheets> {
        self.fresh.borrow().1.clone()
    }

    /// Takes in the sheets there are on the page of `root` now.
    fn look_for_sheets(&self, root: &Element) {
        let mut new = Vec::new();
        take_styles(root, &self.base, 0, &mut new);
        for one in new.iter_mut().filter(|n| n.text.is_none()) {
            let old = self.said.iter().find(|s| s.address == one.address);
            one.text = old.and_then(|s| s.text.clone());
        }
        let mut fresh = self.fresh.borrow_mut();
        let same = |(a, b): (&Said, &Said)| {
            a.address == b.address && a.hosts == b.hosts && a.text == b.text && a.within == b.within
        };
        if new.len() != fresh.0.len() || !new.iter().zip(&fresh.0).all(same) {
            let all = in_order(&new, &self.said[self.named..]);
            let sheets = self.shelf.borrow_mut().together(all);
            *fresh = (new, Rc::new(sheets));
        }
    }
}

impl zelqa_page::Measure for Measured {
    fn fonts(&self) -> Option<(Rc<Fonts>, Rc<Sheets>)> {
        Some((self.fonts.clone(), self.sheets()))
    }

    fn places(&self, root: &Element) -> Stands {
        self.look_for_sheets(root);
        self.part_places(root)
    }

    fn part_places(&self, root: &Element) -> Stands {
        let mut fields = Fields::of_page(&Dom::new(root));
        fields.moves = self.moves.clone();
        fields.known = self.known.clone();
        if !self.rolled.is_empty() {
            let dom = Dom::new(root);
            let each = dom.nodes.iter().enumerate();
            fields.rolled = each
                .filter_map(|(at, n)| Some((at, *self.rolled.get(&n.el.key)?)))
                .collect();
        }
        let with = (&self.fonts, &*self.pictures, &fields);
        let shown = show_filled(root, &self.sheets(), with, self.size.0, self.size.1);
        stands_in(&shown.layout)
    }

    fn style(
        &self,
        root: &dyn Fn() -> Option<Element>,
        version: u64,
        (key, part): (u32, &str),
        name: &str,
    ) -> Option<String> {
        let beside = match part.trim_start_matches(':') {
            "" => None,
            "before" => Some(Beside::Before),
            "after" => Some(Beside::After),
            "first-letter" => Some(Beside::Letter),
            "marker" => Some(Beside::Marker),
            "placeholder" => Some(Beside::Placeholder),
            _ => return None,
        };
        let mut held = self.styles.borrow_mut();
        let (of, styles, page) = &mut *held;
        if *of != version {
            (*of, *styles, *page) = (version, BTreeMap::new(), root());
            if let Some(page) = page {
                self.look_for_sheets(page);
            }
        }
        let sheets = self.sheets();
        let page = page.as_ref()?;
        // One that asks of many is told of all: each by itself takes a look at the page.
        if styles.len() == ASKS_ONE_BY_ONE && beside.is_none() {
            let all = looked_at(
                page,
                &sheets,
                &self.fonts,
                self.size,
                Which::All,
                &self.moves,
            );
            for (key, one) in all {
                styles.insert((key, String::new()), Some(Rc::new(one)));
            }
        }
        let one = styles
            .entry((key, part.to_string()))
            .or_insert_with(|| {
                let of = (key, beside);
                styled(page, &sheets, &self.fonts, self.size, of, &self.moves).map(Rc::new)
            })
            .clone()?;
        drop(held);
        one.get(name)
    }
}

/// One page, as long as the app shows the same content from the same address.
#[derive(Debug)]
pub struct Page {
    content: String,
    address: String,
    /// What the links are read from: the page's `<base>`, or its address.
    base: RefCell<String>,
    title: RefCell<String>,
    doc: RefCell<Rc<Document>>,
    /// Its scripts, when it has any: they may change all the rest.
    scripts: RefCell<Option<Scripts>>,
    /// How wide it was laid out last, and how far down in it one is.
    wide: Cell<i32>,
    down: Cell<i32>,
    /// It is looked at by itself, and is to say nothing of its own.
    probed: Cell<bool>,
    /// What has been written since the field got the keyboard.
    wrote: Cell<bool>,
    /// Where it would send its reader, and whether there is nothing to see on it yet.
    onward: Option<String>,
    bare: Cell<bool>,
    /// Its scripts have been told how to have a part of it laid out.
    measures: Cell<bool>,
    told_wrong: Cell<u32>,
    said: RefCell<Vec<Said>>,
    /// How many of those the page itself named.
    named: Cell<usize>,
    last_id: Cell<usize>,
    sheets: RefCell<Option<Rc<Sheets>>>,
    /// The sheets by themselves, as they have been read.
    shelf: Rc<RefCell<Shelf>>,
    /// The letters it brings along, as far as they have come.
    fonts: Rc<Fonts>,
    /// Its pictures, likewise.
    pictures: Rc<Pictures>,
    /// What has been written and chosen in its fields.
    fields: RefCell<Fields>,
    /// The page waits for its style before it is shown, so that it does not jump.
    waits: Cell<bool>,
    /// How high the part of it that is seen is, in CSS pixels.
    pub(crate) view: Cell<i32>,
    laid: RefCell<Option<Laid>>,
    /// Something that moves by itself has come further than it was when it was laid out.
    moved: Cell<bool>,
    /// Pictures that scripts wait for: the element, and what the page calls it.
    awaited: RefCell<Vec<(u32, String, f32)>>,
    /// Pictures have come since they were told.
    came: Cell<bool>,
    /// The pages in it; how deep in others it stands itself, and whether one around it is
    /// of another site.
    frames: RefCell<Vec<frames::Frame>>,
    depth: Cell<u8>,
    foreign: Cell<bool>,
    /// The frames a field has the keyboard in, and the pointer is over.
    typing: Cell<u32>,
    pointed: Cell<u32>,
    /// What is on its way to the pages around it, and what it wants of them.
    up: RefCell<Vec<zelqa_page::Letter>>,
    asked: RefCell<Vec<Wished>>,
    /// Whether it was too high for a window of this width and height.
    too_high: Cell<Option<((i32, i32), bool)>>,
}

/// Pages are white paper, also when the system is dark: that is what they are made for.
pub(crate) fn paper() -> &'static Palette {
    Appearance::Light.palette()
}

/// What stands before an address that is to be opened in a tab of its own, and before one
/// that is to be opened by the page around a frame and not in the frame.
pub(crate) const NEW_TAB: &str = "ny-fane:";
pub(crate) const AROUND: &str = "rundt:";

/// Marks the links that ask for a tab of their own.
fn mark_new_tabs(el: &mut Element, base: &str) {
    let blank = |t: &str| t.trim().eq_ignore_ascii_case("_blank");
    if matches!(el.tag.as_str(), "a" | "area") && el.attr("target").is_some_and(blank) {
        let base = zelqa_fetch::Url::parse(base);
        for (name, value) in &mut el.attrs {
            if name == "href"
                && let Some(url) = base.as_ref().and_then(|b| b.join(value.trim()))
            {
                *value = format!("{NEW_TAB}{}", url.text());
            }
        }
    }
    for child in &mut el.children {
        if let Node::Element(inner) = child {
            mark_new_tabs(inner, base);
        }
    }
}

/// Gives the elements of a page without scripts numbers, which it is told by what is where.
fn number(el: &mut Element, last: &mut u32) {
    *last += 1;
    el.key = *last;
    for child in &mut el.children {
        if let Node::Element(inner) = child {
            number(inner, last);
        }
    }
}

impl Page {
    pub(crate) fn new(content: &str, address: &str) -> Self {
        let mut doc = parse_page(content);
        drop_what_is_not_shown(&mut doc.root);
        let scripted = doc.root.find_tag("script").is_some();
        let mut waiting = 0;
        if scripted {
            empty_waiting_boxes(&mut doc.root, &mut waiting);
        }
        let base = doc.root.find_tag("base").and_then(|b| b.attr("href"));
        let base = base.and_then(|href| zelqa_fetch::Url::parse(address)?.join(href));
        let base = base.map_or_else(|| address.to_string(), |url| url.text());
        let title = title_of(&doc.root);
        let mut said = Vec::new();
        take_styles(&doc.root, &base, 0, &mut said);
        let count = nodes_of(&doc.root);
        let onward = sent_on(&doc.root);
        give_a_body(&mut doc.root);
        number(&mut doc.root, &mut 0);
        mark_new_tabs(&mut doc.root, &base);
        if let Some(body) = doc.root.find_tag_mut("body") {
            if count >= MAX_PAGE_NODES - 1 {
                body.children.push(paragraph(CUT));
            } else if waiting >= MANY_WAITING {
                body.children.push(paragraph(NOT_BROUGHT));
            } else if let Some(to) = onward.filter(|_| words(&body.text_shown()).is_empty()) {
                body.children.push(Node::Element(Element {
                    key: 0,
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
            base: RefCell::new(base),
            title: RefCell::new(title.unwrap_or_default()),
            doc: RefCell::new(Rc::new(doc)),
            scripts: RefCell::new(None),
            wide: Cell::new(1000),
            down: Cell::new(0),
            probed: Cell::new(false),
            wrote: Cell::new(false),
            onward: None,
            bare: Cell::new(false),
            measures: Cell::new(false),
            told_wrong: Cell::new(0),
            named: Cell::new(said.len()),
            last_id: Cell::new(said.len()),
            said: RefCell::new(said),
            sheets: RefCell::new(None),
            shelf: Rc::default(),
            fonts: Rc::default(),
            pictures: Rc::default(),
            fields: RefCell::new(Fields::aimed_at(
                address.split_once('#').map_or("", |a| a.1),
            )),
            waits: Cell::new(waits),
            view: Cell::new(700),
            laid: RefCell::new(None),
            moved: Cell::new(false),
            awaited: RefCell::default(),
            came: Cell::new(false),
            frames: RefCell::default(),
            depth: Cell::new(0),
            foreign: Cell::new(false),
            typing: Cell::new(0),
            pointed: Cell::new(0),
            up: RefCell::default(),
            asked: RefCell::default(),
            too_high: Cell::new(None),
        }
    }

    /// One without scripts, with the pages that stand in it.
    fn still(content: &str, address: &str) -> Self {
        let page = Self::new(content, address);
        page.find_frames(&page.doc().root);
        page
    }

    /// As [`new`](Self::new), with the page's scripts run: `now` is in milliseconds since
    /// 1970. One without any is as it would be.
    pub(crate) fn live(
        content: &str,
        address: &str,
        now: f64,
        keeper: Option<Rc<dyn Keeper>>,
    ) -> Self {
        Self::live_in(content, address, now, keeper, false)
    }

    /// As [`live`](Self::live), and whether it stands `inside` another page.
    fn live_in(
        content: &str,
        address: &str,
        now: f64,
        keeper: Option<Rc<dyn Keeper>>,
        inside: bool,
    ) -> Self {
        let has = |tag: &str| {
            let mut left = content;
            while let Some(at) = left.find('<') {
                left = &left[at + 1..];
                if left
                    .as_bytes()
                    .get(..tag.len())
                    .is_some_and(|b| b.eq_ignore_ascii_case(tag.as_bytes()))
                {
                    return true;
                }
            }
            false
        };
        if !address.starts_with("http") || !has("script") {
            return Self::still(content, address);
        }
        let Some(mut scripts) =
            Scripts::remembering(content, address, now, (1000.0, 700.0), keeper, inside)
        else {
            return Self::still(content, address);
        };
        let mut page = Self::new("", address);
        if content.contains("http-equiv") {
            page.onward = sent_on(&parse_page(content).root);
        }
        if let Some(root) = scripts.changed() {
            page.take_page(root);
        }
        page.waits
            .set(page.said.borrow().iter().any(|s| s.text.is_none()));
        *page.scripts.borrow_mut() = Some(scripts);
        page.moves().scripted.set(true);
        page.moves().set_now(now);
        Self {
            content: content.to_string(),
            ..page
        }
    }

    /// Whether it is told where it was pressed, and not only what was.
    pub(crate) fn is_pressed_by_point(&self) -> bool {
        self.is_live() || !self.frames.borrow().is_empty()
    }

    fn new_id(&self) -> usize {
        self.last_id.set(self.last_id.get() + 1);
        self.last_id.get()
    }

    fn doc(&self) -> Rc<Document> {
        self.doc.borrow().clone()
    }

    pub(crate) fn title(&self) -> String {
        self.title.borrow().clone()
    }

    /// Whether it has scripts that are run.
    pub(crate) fn is_live(&self) -> bool {
        self.scripts.borrow().is_some()
    }

    /// Takes in the page as its scripts have left it. What has been written in its fields,
    /// and the sheets that have come, stay.
    fn take_page(&self, mut root: Element) {
        let base = root.find_tag("base").and_then(|b| b.attr("href"));
        let base = base.and_then(|href| zelqa_fetch::Url::parse(&self.address)?.join(href));
        let base = base.map_or_else(|| self.address.clone(), |url| url.text());
        *self.title.borrow_mut() = title_of(&root).unwrap_or_default();
        let mut new = Vec::new();
        take_styles(&root, &base, 0, &mut new);
        *self.base.borrow_mut() = base;
        self.find_frames(&root);
        drop_what_is_not_shown(&mut root);
        self.say_when_bare(&mut root);
        self.take_sheets(new);
        let old = self.doc();
        let doc = Rc::new(Document::of(root));
        {
            let (before, now) = (Dom::new(&old.root), Dom::new(&doc.root));
            let places = now.nodes.iter().enumerate();
            let places: BTreeMap<u32, usize> = places.map(|(at, n)| (n.el.key, at)).collect();
            self.fields.borrow_mut().moved(&|at| {
                let key = before.nodes.get(at)?.el.key;
                places.get(&key).copied().filter(|_| key != 0)
            });
        }
        *self.doc.borrow_mut() = doc;
        *self.laid.borrow_mut() = None;
        self.too_high.set(None);
    }

    /// A page with nothing to see says why, when its scripts have had their turn, or leads
    /// to where it would send its reader.
    fn say_when_bare(&self, root: &mut Element) {
        const SEEN: [&str; 9] = [
            "img", "svg", "input", "button", "textarea", "select", "video", "canvas", "a",
        ];
        let done = self
            .scripts
            .borrow()
            .as_ref()
            .is_some_and(|s| !s.is_loading());
        let onward = self.onward.clone();
        let Some(body) = root.find_tag_mut("body") else {
            return;
        };
        let bare = words(&body.text_shown()).is_empty()
            && !SEEN.iter().any(|tag| body.find_tag(tag).is_some());
        self.bare.set(bare && !done);
        if !bare || self.probed.get() {
            return;
        }
        if let Some(to) = onward {
            body.children.push(Node::Element(Element {
                key: 0,
                tag: "a".to_string(),
                attrs: alloc::vec![("href".to_string(), to)],
                children: alloc::vec![Node::Text("Siden sender deg videre hit".to_string())],
            }));
        } else if done {
            body.children.push(paragraph(BARE));
        }
    }

    /// The sheets the page names now, with what has come of them.
    fn take_sheets(&self, mut new: Vec<Said>) {
        let mut said = self.said.borrow_mut();
        let named = self.named.get();
        let same = new.len() == named
            && new.iter().zip(&said[..named]).all(|(new, old)| {
                new.address == old.address
                    && new.hosts == old.hosts
                    && new.within == old.within
                    && (new.text.is_none() || new.text == old.text)
            });
        if same {
            return;
        }
        for one in &mut new {
            let old = said
                .iter()
                .find(|s| one.text.is_none() && s.address == one.address);
            match old {
                // Also one that is under way.
                Some(old) => {
                    one.id = old.id;
                    one.text.clone_from(&old.text);
                    one.asked = old.asked;
                }
                None => one.id = self.new_id(),
            }
        }
        // What other sheets named is still wanted.
        let rest: Vec<Said> = said.drain(..).skip(named).collect();
        self.named.set(new.len());
        new.extend(rest);
        *said = new;
        drop(said);
        *self.sheets.borrow_mut() = None;
    }

    /// The next thing its scripts ask of the web.
    pub(crate) fn wants_answer(&self) -> Option<Ask> {
        self.scripts.borrow_mut().as_mut()?.ask()
    }

    pub(crate) fn take_answer(&self, number: u32, answer: Option<Answer>, now: f64) {
        if let Some(scripts) = &mut *self.scripts.borrow_mut() {
            scripts.take(number, answer, now);
        }
    }

    /// How its scripts have a part of it laid out, with the style there is now.
    fn measure(&self) -> Rc<dyn zelqa_page::Measure> {
        Rc::new(Measured {
            said: self.said.borrow().clone(),
            named: self.named.get(),
            base: self.base.borrow().clone(),
            fresh: RefCell::new((
                self.said.borrow()[..self.named.get()].to_vec(),
                self.sheets(),
            )),
            shelf: self.shelf.clone(),
            fonts: self.fonts.clone(),
            moves: self.fields.borrow().moves.clone(),
            known: self.fields.borrow().known.clone(),
            pictures: self.pictures.clone(),
            size: (self.wide.get(), self.view.get()),
            rolled: match &*self.laid.borrow() {
                Some((_, layout, _)) => gone_in(layout).into_iter().collect(),
                None => BTreeMap::new(),
            },
            styles: RefCell::default(),
        })
    }

    /// Has the pictures fetched that scripts wait for, and tells of those that have come.
    fn hear_pictures(&self, now: f64) -> bool {
        let mut held = self.scripts.borrow_mut();
        let Some(scripts) = &mut *held else {
            return false;
        };
        let mut awaited = self.awaited.borrow_mut();
        let window = (self.wide.get() as f32, self.view.get() as f32);
        for el in scripts.wants() {
            awaited.retain(|a| a.0 != el.key);
            match source(&el, window) {
                Some(source) => {
                    // Asked for, if it is not already.
                    if !pictures::waits(&el) {
                        self.pictures.get(source);
                    }
                    let sharp = pictures::sharpness(&el, window).unwrap_or(1.0);
                    awaited.push((el.key, source.to_string(), sharp));
                    self.came.set(true);
                }
                None => scripts.pictured(el.key, None, 1.0, now),
            }
        }
        if !self.came.take() {
            return false;
        }
        let mut told = false;
        let mut n = 0;
        while let Some((key, source, sharp)) = awaited.get(n) {
            match self.pictures.is_here(source) {
                Some(pix) => {
                    scripts.pictured(*key, pix, *sharp, now);
                    awaited.remove(n);
                    told = true;
                }
                None => n += 1,
            }
        }
        told
    }

    /// Takes in what has been drawn on the canvases of the page. Whether it can be shown
    /// without the page being laid out anew.
    fn take_boards(&self) -> bool {
        let all = match &mut *self.scripts.borrow_mut() {
            Some(scripts) => scripts.boards(),
            None => return true,
        };
        let mut laid = self.laid.borrow_mut();
        let mut shown = true;
        for (key, pix) in all {
            let pix = Rc::new(pix);
            let old = self.pictures.put(&pictures::board(key), pix.clone());
            let place = laid.as_ref().zip(old).and_then(|((_, layout, _), old)| {
                let same = |p: &Rc<Pix>| Rc::ptr_eq(p, &old);
                let at = layout.pictures.iter().position(same)?;
                (old.w == pix.w && old.h == pix.h).then_some(at)
            });
            match (place, &mut *laid) {
                (Some(at), Some((_, layout, _))) => Rc::make_mut(layout).pictures[at] = pix,
                _ => shown = false,
            }
        }
        shown
    }

    fn is_loading(&self) -> bool {
        let held = self.scripts.borrow();
        held.as_ref().is_some_and(Scripts::is_loading)
    }

    fn moves(&self) -> Rc<Moves> {
        self.fields.borrow().moves.clone()
    }

    /// When something that moves by itself is to be shown further on its way.
    fn moves_due(&self) -> f64 {
        let held = self.laid.borrow();
        let Some(((_, high), layout, _)) = &*held else {
            return f64::INFINITY;
        };
        let (from, to) = (self.down.get() - 100, self.down.get() + high + 100);
        self.moves().due(|key| {
            let at = layout.places.iter().find(|p| p.0 == key);
            at.is_none_or(|(_, r)| r.y < to && r.y + r.h > from)
        })
    }

    /// Does one piece of the work of its scripts; whether there was any.
    pub(crate) fn work(&self, now: f64) -> bool {
        let moves = self.moves();
        moves.set_now(now);
        if !self.moved.get() && self.moves_due() <= now {
            self.moved.set(true);
        }
        // Those who listen come with the page.
        let told = if self.is_loading() {
            Vec::new()
        } else {
            moves.told()
        };
        for told in told {
            let name = zelqa_page::Value::Str(told.name.as_str().into());
            let how = [
                ("elapsedTime", zelqa_page::Value::Num(told.gone)),
                (
                    match told.kind.starts_with('a') {
                        true => "animationName",
                        false => "propertyName",
                    },
                    name,
                ),
                ("pseudoElement", zelqa_page::Value::Str(told.part.into())),
            ];
            self.told(told.key, told.kind, &how, now);
        }
        // What they ask of the page they ask of it as it is with its style.
        if self.waits.get() {
            return false;
        }
        let heard = self.hear_pictures(now);
        let begins = !self.measures.replace(true);
        let measure = (begins && self.is_live()).then(|| self.measure());
        let mut held = self.scripts.borrow_mut();
        let Some(scripts) = &mut *held else {
            return false;
        };
        if let Some(measure) = measure {
            scripts.set_measure(measure);
        }
        let high = self.view.get().max(1) as f32;
        scripts.set_window((self.wide.get() as f32, high), now);
        scripts.set_scrolled(self.down.get() as f32, now);
        heard | (scripts.due() <= now && scripts.step(now))
    }

    /// What has gone wrong in its scripts, for the log: the first of it.
    pub(crate) fn said(&self) -> Vec<String> {
        let Some(scripts) = &mut *self.scripts.borrow_mut() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (level, text) in scripts.said() {
            if level == "error" && self.told_wrong.get() < MOST_WRONG {
                self.told_wrong.set(self.told_wrong.get() + 1);
                let text: String = text.chars().take(300).collect();
                out.push(format!("skript: {}", text.replace('\n', " ")));
            }
        }
        out
    }

    /// When its scripts have something to do next, in milliseconds since 1970.
    pub(crate) fn work_due(&self) -> f64 {
        let held = self.scripts.borrow();
        let due = held.as_ref().map(Scripts::due);
        let due = due.filter(|_| !self.waits.get()).unwrap_or(f64::INFINITY);
        if self.came.get() && !self.waits.get() {
            return 0.0;
        }
        if self.moved.get() {
            return due;
        }
        let telling = self.moves().is_telling() && !self.is_loading();
        due.min(if telling { 0.0 } else { self.moves_due() })
    }

    /// How far down in the page one is, in CSS pixels.
    pub(crate) fn set_down(&self, down: i32) {
        self.down.set(down);
        if let Some((_, layout, _)) = &*self.laid.borrow() {
            self.ask_for_near(layout);
        }
    }

    /// Asks for the pictures that wait and are no further off than a window or two.
    fn ask_for_near(&self, layout: &Layout) {
        let high = self.view.get();
        let near = self.down.get() + high + (2 * high).max(1200);
        for (_, source) in layout.waiting.iter().filter(|w| w.0 < near) {
            self.pictures.get(source);
        }
    }

    /// Whether its scripts have changed it since it was last put together.
    pub(crate) fn is_changed(&self) -> bool {
        let held = self.scripts.borrow();
        self.moved.get()
            || held.as_ref().is_some_and(|s| {
                s.is_changed() || s.is_painted() || (self.bare.get() && !s.is_loading())
            })
    }

    /// Whether nothing has changed but that something has come further on its way.
    pub(crate) fn is_only_moved(&self) -> bool {
        let held = self.scripts.borrow();
        let painted = held.as_ref().is_some_and(Scripts::is_painted);
        (painted || self.moved.get()) && !held.as_ref().is_some_and(Scripts::is_changed)
    }

    /// Puts it together as its scripts have left it.
    pub(crate) fn renew(&self) {
        let only = self.is_only_moved();
        let shown = self.take_boards();
        if self.moved.take() || !shown {
            *self.laid.borrow_mut() = None;
        }
        if only {
            return;
        }
        let mut held = self.scripts.borrow_mut();
        let Some(scripts) = &mut *held else {
            return;
        };
        let root = scripts
            .changed()
            .or_else(|| scripts.now().filter(|_| self.bare.get()));
        let written = scripts.written();
        drop(held);
        if let Some(root) = root {
            self.take_page(root);
        }
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let mut fields = self.fields.borrow_mut();
        for one in written {
            if let Some(at) = dom.nodes.iter().position(|n| n.el.key == one.key) {
                fields.put(&dom, at, one.value, one.ticked);
            }
        }
        *self.laid.borrow_mut() = None;
    }

    /// How many pixels its pictures hold.
    pub(crate) fn pixels(&self) -> usize {
        let inside = self.all_inside();
        self.pictures.held() + inside.iter().map(|p| p.pictures.held()).sum::<usize>()
    }

    /// What its scripts want of the app: where to go, what to send, how far to scroll.
    pub(crate) fn wishes(&self) -> Vec<Wished> {
        let mut out = core::mem::take(&mut *self.asked.borrow_mut());
        let all = match &mut *self.scripts.borrow_mut() {
            Some(scripts) => scripts.wishes(),
            None => return out,
        };
        let mut rolls = Vec::new();
        for wish in all {
            match wish {
                Wish::Go(to, _) => match to.strip_prefix('#') {
                    Some(_) => {
                        self.aim_at(&to);
                        out.push(Wished::Place(to));
                    }
                    None => out.extend(self.lead(&to).map(Wished::Go)),
                },
                Wish::Scroll(to) => out.push(Wished::Scroll(to)),
                Wish::Roll(key, to) => rolls.push((key, to)),
                Wish::Send(action, post, body) => {
                    let did = self.sent(Sending { action, post, body });
                    out.push(Wished::Did(did));
                }
                Wish::Tell(key, words) => {
                    let doc = self.doc();
                    let dom = Dom::new(&doc.root);
                    let at = dom.nodes.iter().position(|n| n.el.key == key);
                    out.extend(at.map(|at| Wished::Did(Did::Tell(at, words))));
                }
                Wish::Caret(key, to) => {
                    let doc = self.doc();
                    let dom = Dom::new(&doc.root);
                    let mut fields = self.fields.borrow_mut();
                    if let Some((at, _)) = fields.focus
                        && dom.nodes.get(at).is_some_and(|n| n.el.key == key)
                    {
                        let text = fields.text(&dom, at);
                        let mut units = 0;
                        let past = text.char_indices().find(|(_, c)| {
                            units += c.len_utf16();
                            units > to as usize
                        });
                        fields.focus = Some((at, past.map_or(text.len(), |p| p.0)));
                        fields.follow = true;
                        drop(fields);
                        out.push(Wished::Did(self.changed()));
                    }
                }
                Wish::Focus(key) => {
                    let doc = self.doc();
                    let dom = Dom::new(&doc.root);
                    let at = dom.nodes.iter().position(|n| n.el.key == key && key != 0);
                    let mut fields = self.fields.borrow_mut();
                    fields.focus = None;
                    if let Some(at) = at
                        && matches!(
                            fields::control(dom.nodes[at].el),
                            Some(Control::Line(_) | Control::Area)
                        )
                    {
                        fields.focus = Some((at, fields.text(&dom, at).len()));
                        fields.follow = true;
                    }
                    drop(fields);
                    out.push(Wished::Did(self.changed()));
                }
            }
        }
        if !rolls.is_empty() && self.roll_as_wished(rolls) {
            out.push(Wished::Did(Did::Changed));
        }
        out
    }

    /// The number of the element at `at`, for its scripts.
    fn key_at(&self, at: usize) -> u32 {
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        dom.nodes.get(at).map_or(0, |n| n.el.key)
    }

    /// Tells its scripts of something the user has done; whether the page is still to do
    /// what it does by itself.
    fn told(&self, key: u32, kind: &str, how: &[(&str, zelqa_page::Value)], now: f64) -> bool {
        match &mut *self.scripts.borrow_mut() {
            Some(scripts) if key != 0 => scripts.user(key, kind, how, now),
            _ => true,
        }
    }

    /// The element under a point of the page laid out `width` wide: the innermost.
    fn under(&self, width: i32, (x, y): (i32, i32)) -> u32 {
        let laid = self.laid(width);
        let mut best = (0, i64::MAX);
        let (from, to) = laid.over(x, y).map_or((0, usize::MAX), |s| s.places);
        for (key, r) in laid.places.iter().take(to).skip(from) {
            let size = i64::from(r.w) * i64::from(r.h);
            if r.contains(x, y) && size <= best.1 {
                best = (*key, size);
            }
        }
        best.0
    }

    /// A press on a point of a page with scripts. What the page itself does then has been
    /// done, but for the fields that are written in or chosen from.
    pub(crate) fn click(&self, width: i32, at: (i32, i32), now: f64) {
        let key = self.under(width, at);
        let num = |v: i32| zelqa_page::Value::Num(f64::from(v));
        let (x, y) = (num(at.0), num(at.1 - self.down.get()));
        let how = [
            ("clientX", x.clone()),
            ("clientY", y.clone()),
            ("pageX", x),
            ("pageY", num(at.1)),
        ];
        self.told(key, "click", &how, now);
    }

    /// Whether the field at `at` is one to write in or to choose from, which the app
    /// itself sees to.
    pub(crate) fn is_written_in(&self, at: usize) -> bool {
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let kind = dom.nodes.get(at).and_then(|n| fields::control(n.el));
        matches!(
            kind,
            Some(Control::Line(_) | Control::Area | Control::Choice)
        )
    }

    /// As a press on the field at `at`, from the keyboard.
    pub(crate) fn click_on(&self, at: usize, now: f64) {
        self.told(self.key_at(at), "click", &[], now);
    }

    /// A key on a page with scripts, before the page itself has it: whether they took it.
    pub(crate) fn key_told(&self, key: Key, now: f64) -> bool {
        let at = self.writing();
        let on = match at {
            Some(at) => self.key_at(at),
            None => {
                let doc = self.doc();
                doc.root.find_tag("body").map_or(0, |b| b.key)
            }
        };
        let name = match key {
            Key::Char(c) => c.to_string(),
            Key::Enter => "Enter".into(),
            Key::Backspace => "Backspace".into(),
            Key::Delete => "Delete".into(),
            Key::Left => "ArrowLeft".into(),
            Key::Right => "ArrowRight".into(),
            Key::Up => "ArrowUp".into(),
            Key::Down => "ArrowDown".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PageUp".into(),
            Key::PageDown => "PageDown".into(),
            Key::Tab => "Tab".into(),
            Key::Escape => "Escape".into(),
        };
        let code: u32 = match key {
            Key::Enter => 13,
            Key::Backspace => 8,
            Key::Tab => 9,
            Key::Escape => 27,
            Key::Left => 37,
            Key::Up => 38,
            Key::Right => 39,
            Key::Down => 40,
            Key::Char(c) if c.is_ascii() => u32::from(c.to_ascii_uppercase()),
            _ => 0,
        };
        let code = zelqa_page::Value::Num(f64::from(code));
        let name = zelqa_page::Value::Str(name.as_str().into());
        let how = [("key", name), ("keyCode", code.clone()), ("which", code)];
        let goes = self.told(on, "keydown", &how, now);
        if goes
            && key == Key::Enter
            && let Some(at) = at
        {
            let doc = self.doc();
            let dom = Dom::new(&doc.root);
            if dom.nodes[at].el.tag != "textarea" {
                self.told(on, "submit", &[], now);
                return true;
            }
        }
        !goes
    }

    /// Tells its scripts what the field at `at` holds now.
    pub(crate) fn wrote(&self, at: usize, now: f64) {
        if !self.is_live() {
            return;
        }
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let Some(n) = dom.nodes.get(at) else {
            return;
        };
        let held = self.fields.borrow();
        let choice = fields::control(n.el) == Some(Control::Choice);
        let text = match choice {
            true => held.choice(&dom, at).map(|n| n.to_string()),
            false => Some(held.text(&dom, at)),
        };
        drop(held);
        if let Some(scripts) = &mut *self.scripts.borrow_mut() {
            scripts.write(n.el.key, text.as_deref(), None);
        }
        self.tell_caret();
        self.told(n.el.key, "input", &[], now);
        if choice {
            self.told(n.el.key, "change", &[], now);
        } else {
            self.wrote.set(true);
        }
    }

    /// The field at `at` has got the keyboard, or lost it.
    pub(crate) fn turned(&self, at: usize, to: bool, now: f64) {
        let key = self.key_at(at);
        if let Some(scripts) = &mut *self.scripts.borrow_mut() {
            scripts.focus(if to { key } else { 0 });
        }
        if !to && self.wrote.take() {
            self.told(key, "change", &[], now);
        }
        self.told(key, if to { "focus" } else { "blur" }, &[], now);
    }

    /// The next style sheet to be fetched: its number and address.
    pub(crate) fn wants(&self) -> Option<(usize, String)> {
        let mut said = self.said.borrow_mut();
        let at = said.iter().position(|s| !s.asked && s.text.is_none())?;
        let address = said[at].address.clone()?;
        // All that are of this address come with it.
        let same = said
            .iter_mut()
            .filter(|s| s.address.as_ref() == Some(&address));
        same.for_each(|s| s.asked = true);
        Some((said[at].id, address))
    }

    /// Takes in a sheet that has come; `None` when it did not.
    pub(crate) fn take_style(&self, at: usize, text: Option<String>) {
        let mut said = self.said.borrow_mut();
        let read: usize = said
            .iter()
            .filter_map(|s| s.text.as_ref())
            .map(|t| t.len())
            .sum();
        let text = text
            .filter(|t| t.len() + read <= MAX_STYLE)
            .unwrap_or_default();
        // One the page no longer names is of no use.
        let Some(at) = said.iter().position(|s| s.id == at) else {
            return;
        };
        let from = said[at].address.clone().unwrap_or_default();
        let imports = imports(&text);
        let text: Rc<str> = Rc::from(text);
        for one in said.iter_mut() {
            if one.text.is_none() && one.address.as_ref() == Some(&from) {
                one.text = Some(text.clone());
            }
        }
        for Import { address, when } in imports {
            let address = zelqa_fetch::Url::parse(&from).and_then(|u| u.join(&address));
            let Some(address) = address.map(|u| u.text()) else {
                continue;
            };
            let known = said
                .iter()
                .position(|s| s.address.as_ref() == Some(&address));
            if said.len() < MOST_SHEETS {
                let text = known.and_then(|at| said[at].text.clone());
                // It stands last in the list, and says itself where it belongs.
                said.push(Said {
                    id: self.new_id(),
                    address: Some(address),
                    text,
                    asked: known.is_some(),
                    hosts: Vec::new(),
                    within: Vec::from([when]),
                    by: Some(from.clone()),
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
            // Those of the system are not on the web.
            if name.from == SYSTEM {
                let address = format!("{SYSTEM}{}", name.source);
                return Some((name, address));
            }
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
            if source.starts_with("blob:") {
                let file = self.blob(&source);
                self.take_picture(&source, file.as_deref());
                self.moved.set(true);
                continue;
            }
            if source.starts_with("data:") {
                return Some((source, None));
            }
            // One a sheet has named is read from the address of that.
            let base = self.base.borrow();
            let (from, own) = source.split_once(FROM).unwrap_or((&base, &source));
            let address = zelqa_fetch::Url::parse(from).and_then(|u| u.join(own));
            match address {
                Some(address) => return Some((source, Some(address.text()))),
                None => self.take_picture(&source, None),
            };
        }
    }

    pub(crate) fn give_up_picture(&self, source: &str) {
        self.pictures.give_up(source);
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
        // One there is less room for is made smaller; with too little it is not unpacked.
        let room = (self.pictures.room() as u64).min(crate::image::MAX_PIXELS);
        // A drawing says its size in words, and is made no larger than it may be.
        let picture = file.and_then(|file| match crate::image::size(file) {
            Some(_) => unpacked(file, room),
            None => zelqa_browser::web::out::drawn_file(file),
        });
        self.came.set(true);
        // One that did not come changes the page too: its name is shown.
        self.pictures.take(source, picture);
        true
    }

    /// The file a `blob:` address of its scripts stands for.
    fn blob(&self, source: &str) -> Option<Rc<[u8]>> {
        let held = self.scripts.borrow();
        held.as_ref()?.blob(source)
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
            let said = self.said.borrow();
            let named = self.named.get();
            let all = in_order(&said[..named], &said[named..]);
            Rc::new(self.shelf.borrow_mut().together(all))
        });
        made.clone()
    }

    pub(crate) fn address(&self) -> &str {
        &self.address
    }

    pub(crate) fn is(&self, content: &str, address: &str) -> bool {
        self.content == content && self.address == address
    }

    /// The place `name` of the page, with its `#`, is the one gone to now: a sheet may
    /// speak of it.
    pub(crate) fn aim_at(&self, name: &str) {
        let name = name.split_once('#').map_or("", |n| n.1);
        let mut fields = self.fields.borrow_mut();
        if fields.target != name {
            fields.target = name.to_string();
            drop(fields);
            *self.laid.borrow_mut() = None;
        }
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
                // Most pages are, so the width with the bar is tried first: laying a page out
                // twice for every change is what a big page has no time for. Only when it is
                // nearly as high as the window does the other width have to say.
                let with_bar = self.laid((width - bar).max(1)).height;
                let too_high = with_bar > size.1
                    && (with_bar / 2 > size.1 || self.laid(width).height > size.1);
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
        if let Some((held, layout, behind)) = &mut *self.laid.borrow_mut()
            && *held == size
        {
            // What stays in the window goes along as the page is moved.
            let down = self.down.get();
            if layout.is_unstuck(down, size.1) {
                Rc::make_mut(layout).stick(down, size.1);
            }
            if !layout.frames.is_empty() && self.frames_differ(layout) {
                self.fill_frames(Rc::make_mut(layout));
            }
            return (layout.clone(), *behind);
        }
        if self.waits.get() {
            return (Rc::new(Layout::default()), None);
        }
        let doc = self.doc();
        let shown = show_filled(
            &doc.root,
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
        self.wide.set(width);
        if let Some(scripts) = &mut *self.scripts.borrow_mut() {
            scripts.set_places(stands_in(&layout), layout.height as f32);
        }
        self.ask_for_near(&layout);
        self.rolled(&layout);
        layout.stick(self.down.get(), size.1);
        self.fill_frames(&mut layout);
        let layout = Rc::new(layout);
        *self.laid.borrow_mut() = Some((size, layout.clone(), behind));
        let measure = self.is_live().then(|| self.measure());
        if let Some(measure) = measure
            && let Some(scripts) = &mut *self.scripts.borrow_mut()
        {
            scripts.set_measure(measure);
        }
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

    /// Whether something that stays in the window lies over the page here, and stop `on`
    /// is not in it.
    pub(crate) fn is_covered(&self, width: i32, (x, y): (i32, i32), on: usize) -> bool {
        let laid = self.laid(width);
        laid.over(x, y).is_some_and(|s| !s.presses.contains(&on))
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
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let el = dom.nodes.get(at)?.el;
        let one = fields::control(el) == Some(Control::Choice) && !fields::is_list(el);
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
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        self.fields.borrow_mut().choose(&dom, at, n);
        self.changed()
    }

    /// Enter on a field or button the keyboard is on. A box or a choice is not changed
    /// by it: it sends the form, as in a line.
    pub(crate) fn enter_on(&self, at: usize) -> Did {
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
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
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let kind = dom.nodes.get(at).and_then(|n| fields::control(n.el));
        if kind == Some(Control::Choice) {
            return self.enter(at);
        }
        self.press(at)
    }

    /// The pointer is over this point of the page, or not over it at all. Whether the page
    /// may look otherwise for it.
    pub(crate) fn point(&self, width: i32, at: Option<(i32, i32)>, now: f64) -> bool {
        let inside = self.point_in_frame(width, at, now);
        let key = at.map_or(0, |at| self.under(width, at));
        let before = self.fields.borrow().hovered;
        if self.is_live() && (key != 0 || before != 0) {
            let num = |v: i32| zelqa_page::Value::Num(f64::from(v));
            let (x, y) = at.unwrap_or_default();
            let how = [
                ("clientX", num(x)),
                ("clientY", num(y - self.down.get())),
                ("pageX", num(x)),
                ("pageY", num(y)),
            ];
            match key {
                0 => self.told(before, "unhover", &how, now),
                _ => self.told(key, "hover", &how, now),
            };
        }
        if key == before {
            return inside;
        }
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let place = |key: u32| match key {
            0 => None,
            _ => dom.nodes.iter().position(|n| n.el.key == key),
        };
        let line = |key: u32| core::iter::successors(place(key), |at| dom.nodes[*at].parent);
        let (old, new): (Vec<usize>, Vec<usize>) = (line(before).collect(), line(key).collect());
        self.fields.borrow_mut().hovered = key;
        let sheets = self.sheets();
        let minds = |at: &usize| sheets.minds_pointer(&dom, *at);
        let changes = old.iter().filter(|at| !new.contains(at)).any(minds)
            || new.iter().filter(|at| !old.contains(at)).any(minds);
        if changes {
            self.changed();
        }
        changes || inside
    }

    /// The slider under a point of the page, which can be drawn along.
    pub(crate) fn slider_at(&self, width: i32, (x, y): (i32, i32)) -> Option<usize> {
        let stops = self.stops(width);
        let under = stops.iter().find(|s| s.0.contains(x, y))?;
        let Stop::Field(at) = under.1 else {
            return None;
        };
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let slides = fields::control(dom.nodes.get(at)?.el) == Some(Control::Slide);
        (slides && !fields::disabled(&dom, at)).then_some(at)
    }

    /// Draws the slider at `at` to `x` across the page.
    pub(crate) fn slide(&self, width: i32, at: usize, x: i32, now: f64) {
        let stops = self.stops(width);
        let Some((rect, _)) = stops.iter().find(|s| s.1 == Stop::Field(at)) else {
            return;
        };
        let knob = 16.min(rect.h).min(rect.w);
        let part = (x - rect.x - knob / 2) as f32 / (rect.w - knob).max(1) as f32;
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let mut held = self.fields.borrow_mut();
        let before = held.text(&dom, at);
        held.slide(&dom, at, Ok(part.clamp(0.0, 1.0)));
        let same = held.text(&dom, at) == before;
        held.ringed = Some(at);
        drop(held);
        self.changed();
        if !same {
            self.wrote(at, now);
        }
    }

    /// It is let go of.
    pub(crate) fn slid(&self, at: usize, now: f64) {
        if self.wrote.take() {
            self.told(self.key_at(at), "change", &[], now);
        }
    }

    /// Gives the field at `at` the keyboard, when it is one to write in.
    pub(crate) fn enter(&self, at: usize) -> Did {
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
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
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        if at >= dom.nodes.len() || fields::disabled(&dom, at) {
            return Did::Nothing;
        }
        if fields::list_of(&dom, at).is_some() {
            self.fields.borrow_mut().press_option(&dom, at);
            return self.changed();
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
                if let Some(did) = self.in_the_way(&mut held, &dom, at) {
                    drop(held);
                    self.changed();
                    return did;
                }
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
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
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
                if let Some(did) = self.in_the_way(&mut held, &dom, at) {
                    drop(held);
                    self.changed();
                    return Some(did);
                }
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
        self.tell_caret();
        Some(self.changed())
    }

    /// Tells its scripts where the caret is now.
    fn tell_caret(&self) {
        let held = self.fields.borrow();
        let (Some((at, caret)), Some(scripts)) = (held.focus, &mut *self.scripts.borrow_mut())
        else {
            return;
        };
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        if let Some(n) = dom.nodes.get(at) {
            let text = held.text(&dom, at);
            let before = text.get(..caret.min(text.len())).unwrap_or(&text);
            scripts.caret_is(n.el.key, before.encode_utf16().count() as u32);
        }
    }

    /// What keeps the form of `by` from being sent, as it is told the reader.
    fn in_the_way(&self, held: &mut Fields, dom: &Dom<'_>, by: usize) -> Option<Did> {
        let (at, words) = held.in_the_way(dom, by)?;
        if matches!(
            fields::control(dom.nodes[at].el),
            Some(Control::Line(_) | Control::Area)
        ) {
            held.focus = Some((at, held.text(dom, at).len()));
            held.follow = true;
        }
        Some(Did::Tell(at, words))
    }

    /// Puts `new` where the caret is, as when it is pasted.
    pub(crate) fn paste(&self, new: &str) -> Option<Did> {
        let at = self.writing()?;
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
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
        if self.wheel_in_frame(width, (x, y), by) {
            return true;
        }
        let laid = self.laid(width);
        let under = laid.interactive.iter().find_map(|i| match &i.action {
            Action::TextInput { id } if i.rect.contains(x, y) => id.parse::<usize>().ok(),
            _ => None,
        });
        let held = self.fields.borrow();
        let now = under.and_then(|at| Some((at, *held.scroll.borrow().get(&at)?)));
        drop(held);
        let Some((at, (now, most))) = now else {
            return self.wheel_in_area(width, (x, y), by);
        };
        let to = (now + by).clamp(0, most);
        if to == now {
            return self.wheel_in_area(width, (x, y), by);
        }
        let mut held = self.fields.borrow_mut();
        held.scroll.borrow_mut().insert(at, (to, most));
        held.follow = false;
        drop(held);
        self.changed();
        true
    }

    /// Scrolls what scripts want scrolled, by the numbers of its elements, all at once.
    fn roll_as_wished(&self, rolls: Vec<(u32, (i32, i32))>) -> bool {
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let at = |key: u32| dom.nodes.iter().position(|n| n.el.key == key && key != 0);
        let rolls: BTreeMap<usize, (i32, i32)> = (rolls.into_iter())
            .filter_map(|(key, to)| Some((at(key)?, to)))
            .collect();
        self.fields.borrow_mut().rolled.extend(&rolls);
        self.roll(|laid| {
            rolls.iter().try_for_each(|(&at, &to)| {
                let area = laid.areas.iter().position(|a| a.at == at)?;
                laid.roll(area, to);
                Some(())
            })
        });
        !rolls.is_empty()
    }

    /// Has the page as it is laid out scroll what is in it; laid out anew when `how` does
    /// not find what it is to scroll.
    fn roll<T>(&self, how: impl FnOnce(&mut Layout) -> Option<T>) -> Option<T> {
        let mut held = self.laid.borrow_mut();
        let done = held.as_mut().and_then(|l| how(Rc::make_mut(&mut l.1)));
        if done.is_none() {
            *held = None;
        } else if let Some((_, layout, _)) = &*held {
            self.rolled(layout);
            self.tell_places(layout);
        }
        done
    }

    /// Keeps how far all has gone.
    fn rolled(&self, layout: &Layout) {
        let mut fields = self.fields.borrow_mut();
        for a in &layout.areas {
            fields.rolled.insert(a.at, a.gone);
        }
    }

    /// Tells the scripts of the page where all stands now.
    fn tell_places(&self, layout: &Layout) {
        if let Ok(mut held) = self.scripts.try_borrow_mut()
            && let Some(scripts) = &mut *held
        {
            scripts.set_places(stands_in(layout), layout.height as f32);
        }
    }

    /// Turns the wheel over what is scrolled by itself.
    fn wheel_in_area(&self, width: i32, at: (i32, i32), by: i32) -> bool {
        if self.laid(width).areas.is_empty() {
            return false;
        }
        self.roll(|laid| Some(laid.wheel(at, by).is_some())) == Some(true)
    }

    /// The bar of something scrolled by itself at a point: what it is, and how far that has
    /// gone.
    pub(crate) fn bar_at(&self, width: i32, (x, y): (i32, i32)) -> Option<((usize, usize), i32)> {
        let laid = self.laid(width);
        let bar = laid.bar_at(x, y)?;
        let gone = laid.areas[bar.0].gone;
        Some((bar, if bar.1 == 0 { gone.0 } else { gone.1 }))
    }

    /// Draws such a bar `by` pixels from where it was when it was at `from`.
    pub(crate) fn draw_bar(&self, width: i32, bar: (usize, usize), from: i32, by: i32) {
        self.laid(width);
        self.roll(|laid| Some(laid.draw_bar(bar, from, by)));
    }

    /// The largest part of the page that is scrolled by itself goes `by` further: for the
    /// keys, on a page that is no higher than its window.
    pub(crate) fn turn(&self, width: i32, by: i32) -> bool {
        let laid = self.laid(width);
        let each = laid.areas.iter().enumerate().filter(|(_, a)| a.turns[1]);
        let size = |a: &zelqa_browser::layout::Area| i64::from(a.rect.w) * i64::from(a.rect.h);
        let Some(area) = each.max_by_key(|(_, a)| size(a)).map(|a| a.0) else {
            return false;
        };
        self.roll(|laid| {
            let (x, y) = laid.areas[area].gone;
            Some(laid.roll(area, (x, y.saturating_add(by))))
        }) == Some(true)
    }

    /// Scrolls what is around something that can be pressed so that it is seen.
    pub(crate) fn bring(&self, width: i32, press: usize) {
        if !self.laid(width).areas.is_empty() {
            self.roll(|laid| Some(laid.bring_press(press)));
        }
    }

    /// Takes the choice of the field at `at` further on or back.
    pub(crate) fn step(&self, at: usize, steps: isize) -> Option<Did> {
        let doc = self.doc();
        let dom = Dom::new(&doc.root);
        let el = dom.nodes.get(at)?.el;
        if fields::control(el) == Some(Control::Slide) && !fields::disabled(&dom, at) {
            // Down is on in a list, and back on a line.
            let mut held = self.fields.borrow_mut();
            held.slide(&dom, at, Err(-(steps as i32)));
            drop(held);
            return Some(self.changed());
        }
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
                let base = zelqa_fetch::Url::parse(&self.base.borrow());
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
            let url = zelqa_fetch::Url::parse(&self.base.borrow()).and_then(|base| base.join(to));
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
        if laid.areas.is_empty() {
            return laid.anchors.iter().find(|a| a.0 == name).map(|a| a.1);
        }
        drop(laid);
        self.roll(|laid| laid.bring_anchor(name)).map(|a| a.0)
    }
}

fn title_of(root: &Element) -> Option<String> {
    let all = words(&root.find_tag("title")?.text());
    // It has one line or two above the page, not the whole window.
    Some(match all.char_indices().nth(MAX_TITLE) {
        Some((end, _)) => format!("{}…", &all[..end]),
        None => all,
    })
}

/// Where the line that byte `at` of `text` is in begins and ends.
fn line_of(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let end = text[at..].find('\n').map_or(text.len(), |n| at + n);
    (start, end)
}

/// The pixels of a picture file, no more than `most` of them. It is as wide on the page as
/// the file says, however many of them there are.
fn unpacked(file: &[u8], most: u64) -> Option<Pix> {
    let picture = crate::image::decode_within(file, most)?;
    let (w, h) = crate::image::size(file)?;
    // One the camera has laid on its side has been turned.
    let turned = (w > h) != (picture.w > picture.h) && w != h;
    Some(Pix {
        w: picture.w,
        h: picture.h,
        wide: if turned { h } else { w } as i32,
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
///
/// `host` is what casts the shadow it is in, or 0. A sheet that stands in many shadows, as
/// that of an element of the page's own does, is held once.
fn take_styles(el: &Element, base: &str, host: u32, out: &mut Vec<Said>) {
    let host = el.attr(SHADE).and_then(|k| k.parse().ok()).unwrap_or(host);
    let hosts = || -> Vec<u32> { (host != 0).then_some(host).into_iter().collect() };
    let held = |out: &mut Vec<Said>, address: &str, text: Option<&str>, within: &[String]| {
        let same = |s: &&mut Said| {
            !s.hosts.is_empty()
                && s.address.as_deref() == Some(address)
                && s.text.as_deref() == text
                && s.within == within
        };
        let old = out.iter_mut().find(same).filter(|_| host != 0);
        if let Some(old) = old {
            if old.hosts.last() != Some(&host) {
                old.hosts.push(host);
            }
            return true;
        }
        false
    };
    let kind = el.attr("type").unwrap_or("").to_ascii_lowercase();
    let css = kind.is_empty() || kind == "text/css";
    // Said for paper, or for something else that is not this screen.
    let media = el.attr("media").unwrap_or("").to_ascii_lowercase();
    let within: Vec<String> = match media.trim() {
        "" | "all" | "screen" => Vec::new(),
        media => Vec::from([media.to_string()]),
    };
    if el.tag == "style" && css {
        let read: usize = out
            .iter()
            .filter_map(|s| s.text.as_ref())
            .map(|t| t.len())
            .sum();
        // What it names in turn counts before it.
        let own = el.text();
        for Import { address, when } in imports(&own) {
            let address = zelqa_fetch::Url::parse(base).and_then(|u| u.join(&address));
            let Some(address) = address.map(|a| a.text()) else {
                continue;
            };
            let mut within = within.clone();
            within.extend((!when.is_empty()).then_some(when));
            if out.len() < MOST_SHEETS && !held(out, &address, None, &within) {
                out.push(Said {
                    id: out.len(),
                    address: Some(address),
                    text: None,
                    asked: false,
                    hosts: hosts(),
                    within,
                    by: None,
                });
            }
        }
        let text = own;
        if !held(out, base, Some(&text), &within) && read + text.len() <= MAX_STYLE {
            out.push(Said {
                id: out.len(),
                address: Some(base.to_string()),
                text: Some(Rc::from(text)),
                asked: true,
                hosts: hosts(),
                within,
                by: None,
            });
        }
        return;
    }
    let is_on = media.trim() != "print" && el.attr("disabled").is_none();
    if el.tag == "link" && css && out.len() < MOST_SHEETS && is_on {
        let rel = el.attr("rel").unwrap_or("").to_ascii_lowercase();
        let mut rel = rel.split_ascii_whitespace();
        let sheet = rel.clone().any(|r| r == "stylesheet") && !rel.any(|r| r == "alternate");
        let href = el.attr("href").filter(|h| sheet && !h.trim().is_empty());
        let address = href.and_then(|h| zelqa_fetch::Url::parse(base)?.join(h.trim()));
        let address = address.map(|a| a.text());
        if let Some(address) = address.filter(|a| !held(out, a, None, &within)) {
            out.push(Said {
                id: out.len(),
                address: Some(address),
                text: None,
                asked: false,
                hosts: hosts(),
                within,
                by: None,
            });
        }
        return;
    }
    let inside = if el.attr(HOST).is_some() {
        el.key
    } else {
        host
    };
    for child in &el.children {
        if let Node::Element(child) = child {
            take_styles(child, base, inside, out);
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

/// What is said last on a page that holds room open for much its scripts were to bring,
/// and how much that is: a few may be for show, or hidden by the page's style.
const NOT_BROUGHT: &str = "Mer av siden kommer med skript, som ZELQA ikke kjører ennå.";
const MANY_WAITING: usize = 6;

/// Empties the grey boxes a page shows while its scripts fetch what goes in them.
/// They are never filled here, and there may be screen after screen of them. Each keeps
/// its tag and its names, so that one the page's style hides stays hidden.
fn empty_waiting_boxes(el: &mut Element, count: &mut usize) {
    for child in &mut el.children {
        let Node::Element(inner) = child else {
            continue;
        };
        if !is_waiting_box(inner) {
            empty_waiting_boxes(inner, count);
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
        *count += 1;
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
        let hidden =
            inner.tag == "template" || (inner.attr("hidden").is_some() && !holds_fields(inner));
        if !hidden {
            drop_what_is_not_shown(inner);
        }
        !hidden
    });
}

fn element(tag: &str, children: Vec<Node>) -> Node {
    Node::Element(Element {
        key: 0,
        tag: tag.to_string(),
        attrs: Vec::new(),
        children,
    })
}

fn paragraph(text: &str) -> Node {
    element("p", alloc::vec![Node::Text(text.to_string())])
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
