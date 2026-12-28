// SPDX-License-Identifier: Apache-2.0
//! The pages that stand in a page (`<iframe>`): each is a page of its own, with its own
//! scripts, drawn in the box the element has. They say things to each other only by
//! messages, whichever sites they are of.

use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::Cell;

use zelqa_browser::html::Element;
use zelqa_browser::layout::PxRect;
use zelqa_browser::web::fields::{Control, control};
use zelqa_fetch::Url;
use zelqa_page::Keeper;

use super::{Did, Page, Stop, Wished};
use crate::app::Key;

/// The most pages in one, and how deep they may stand in each other.
const MOST: usize = 24;
const DEEPEST: u8 = 3;

/// A page in a page.
#[derive(Debug)]
pub(crate) struct Frame {
    /// The number of the element.
    key: u32,
    /// What the element says is to be shown.
    said: String,
    /// The address that is still to be fetched, and one that is on its way.
    wanted: Option<String>,
    waits: bool,
    page: Option<Rc<Page>>,
    /// The element has been told that what is in it has been loaded.
    told: Cell<bool>,
    /// How wide and high it was shown last.
    size: Cell<(i32, i32)>,
}

/// An address up to where its path begins, as scripts know a site by.
fn origin_of(url: &Url) -> String {
    let text = url.text();
    let from = text.find("://").map_or(0, |at| at + 3);
    let end = text[from..].find(['/', '?', '#']);
    text[..end.map_or(text.len(), |at| from + at)].to_string()
}

/// All `<iframe>`s in `el`: their numbers, and what they show.
fn gather(el: &Element, out: &mut Vec<(u32, String)>) {
    if el.tag == "iframe" && el.key != 0 {
        let said = match el.attr("srcdoc") {
            Some(text) => alloc::format!("\u{1}{text}"),
            None => el.attr("src").unwrap_or("").trim().to_string(),
        };
        out.push((el.key, said));
        return;
    }
    for child in &el.children {
        if let zelqa_browser::html::Node::Element(inner) = child {
            gather(inner, out);
        }
    }
}

/// Whether a server lets its page be shown in one at `around`.
pub(crate) fn lets(headers: &[(String, String)], own: &str, around: &str) -> bool {
    let of = |name: &str| {
        let found = headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name));
        found.map(|h| h.1.to_ascii_lowercase()).collect::<Vec<_>>()
    };
    let (own, around) = (Url::parse(own), Url::parse(around));
    let same = match (&own, &around) {
        (Some(a), Some(b)) => zelqa_fetch::cookies::same_origin(a, b),
        _ => false,
    };
    // The newer way to say it counts where both are there.
    let mut named = false;
    for policy in of("content-security-policy") {
        for part in policy.split([';', ',']) {
            let Some(list) = part.trim().strip_prefix("frame-ancestors") else {
                continue;
            };
            named = true;
            let host = around.as_ref().map_or("", |u| u.host.as_str());
            let fits = |word: &str| match word {
                "*" | "https:" => true,
                "'self'" => same,
                "'none'" => false,
                word => {
                    let word = word.split("://").last().unwrap_or(word);
                    let word = word.split(['/', ':']).next().unwrap_or(word);
                    match word.strip_prefix("*.") {
                        Some(end) => host.strip_suffix(end).is_some_and(|h| h.ends_with('.')),
                        None => word == host,
                    }
                }
            };
            if !list.split_ascii_whitespace().any(fits) {
                return false;
            }
        }
    }
    named
        || of("x-frame-options").iter().all(|v| match v.trim() {
            "deny" => false,
            "sameorigin" => same,
            _ => true,
        })
}

impl Page {
    /// Notes the pages that stand in this one, now that it is as `root`.
    pub(super) fn find_frames(&self, root: &Element) {
        let mut found = Vec::new();
        if self.depth.get() < DEEPEST {
            gather(root, &mut found);
        }
        let mut frames = self.frames.borrow_mut();
        if found.is_empty() && frames.is_empty() {
            return;
        }
        frames.retain(|f| found.iter().any(|n| n.0 == f.key));
        for (key, said) in found.into_iter().take(MOST) {
            let at = frames.iter().position(|f| f.key == key);
            if at.is_some_and(|at| frames[at].said == said) {
                continue;
            }
            let base = self.base.borrow().clone();
            let to = Url::parse(&base).and_then(|u| u.join(&said));
            let to = to.map(|u| u.text()).filter(|u| u.starts_with("http"));
            let own = said.strip_prefix('\u{1}').map(String::from);
            // One that would hold itself for ever is not opened.
            let to = to.filter(|to| *to != self.address);
            let frame = Frame {
                key,
                wanted: to.filter(|_| own.is_none() && !said.is_empty()),
                said,
                waits: false,
                page: own.map(|text| self.inner(&text, &self.address, None)),
                told: Cell::new(false),
                size: Cell::new((300, 150)),
            };
            match at {
                Some(at) => frames[at] = frame,
                None => frames.push(frame),
            }
        }
    }

    fn inner(&self, text: &str, address: &str, keeper: Option<Rc<dyn Keeper>>) -> Rc<Page> {
        let now = self.moves().now();
        let page = Page::live_in(text, address, now, keeper, true);
        page.depth.set(self.depth.get() + 1);
        let same = Url::parse(address)
            .zip(Url::parse(&self.address))
            .is_some_and(|(a, b)| zelqa_fetch::cookies::same_site(&a, &b));
        page.foreign.set(self.foreign.get() || !same);
        page.probed.set(true);
        Rc::new(page)
    }

    /// The next page that is to be fetched for one of its frames.
    pub(crate) fn wants_frame(&self) -> Option<(u32, String)> {
        let mut frames = self.frames.borrow_mut();
        let frame = frames.iter_mut().find(|f| f.wanted.is_some())?;
        frame.waits = true;
        Some((frame.key, frame.wanted.take()?))
    }

    /// Takes in a page for a frame: its address and text, or nothing when it did not come.
    /// Gives the page when there is one.
    pub(crate) fn take_frame(
        &self,
        key: u32,
        came: Option<(&str, &str)>,
        keeper: Option<Rc<dyn Keeper>>,
    ) -> Option<Rc<Page>> {
        let page = came.map(|(address, text)| self.inner(text, address, keeper));
        let mut frames = self.frames.borrow_mut();
        let frame = frames.iter_mut().find(|f| f.key == key)?;
        frame.waits = false;
        frame.told.set(false);
        frame.page.clone_from(&page);
        page
    }

    /// Whether it stands in a page of another site, which it is not to know its reader by.
    pub(crate) fn is_foreign(&self) -> bool {
        self.foreign.get()
    }

    /// The pages in it, and those in them.
    pub(crate) fn all_inside(&self) -> Vec<Rc<Page>> {
        let mut out = Vec::new();
        for frame in self.frames.borrow().iter() {
            if let Some(page) = &frame.page {
                out.push(page.clone());
                out.extend(page.all_inside());
            }
        }
        out
    }

    /// Does what the pages in it have asked for, and hands on what is said between them.
    /// Whether anything of it looks otherwise.
    pub(crate) fn tend_frames(&self, now: f64) -> bool {
        // Said by this page to those in it.
        let own = match &mut *self.scripts.borrow_mut() {
            Some(scripts) => scripts.letters(),
            None => Vec::new(),
        };
        let mut changed = false;
        let origin = |address: &str| Url::parse(address).map_or(String::new(), |u| origin_of(&u));
        for (to, text, only) in own {
            if to < 2 {
                // For the one around it, which takes it from here.
                self.up.borrow_mut().push((to, text, only));
                continue;
            }
            let page = self.framed(to);
            if let Some(page) = page.filter(|p| only == "*" || only == origin(&p.address)) {
                page.hear(0, &text, &origin(&self.address), now);
                changed = true;
            }
        }
        let frames: Vec<(u32, Option<Rc<Page>>)> = {
            let frames = self.frames.borrow();
            frames.iter().map(|f| (f.key, f.page.clone())).collect()
        };
        for (key, page) in frames {
            let Some(page) = page else {
                self.tell_loaded(key, now);
                continue;
            };
            changed |= page.tend_frames(now);
            for (to, text, only) in core::mem::take(&mut *page.up.borrow_mut()) {
                let mine = self.depth.get() == 0 || to == 0;
                match mine {
                    true if only == "*" || only == origin(&self.address) => {
                        self.hear(key, &text, &origin(&page.address), now);
                        changed = true;
                    }
                    true => {}
                    // On its way to the outermost.
                    false => self.up.borrow_mut().push((to, text, only)),
                }
            }
            for wish in page.wishes() {
                changed |= self.does(key, &page, wish);
            }
            if page.scripts.borrow().is_none() || !page.is_loading() {
                self.tell_loaded(key, now);
            }
        }
        changed
    }

    fn framed(&self, key: u32) -> Option<Rc<Page>> {
        let frames = self.frames.borrow();
        frames.iter().find(|f| f.key == key)?.page.clone()
    }

    /// Something has been said to its scripts, by the page in `from` or by the one around.
    fn hear(&self, from: u32, text: &str, origin: &str, now: f64) {
        if let Some(scripts) = &mut *self.scripts.borrow_mut() {
            scripts.message(from, text, origin, now);
        }
    }

    fn tell_loaded(&self, key: u32, now: f64) {
        let frames = self.frames.borrow();
        let Some(frame) = frames.iter().find(|f| f.key == key) else {
            return;
        };
        if frame.waits || frame.wanted.is_some() || frame.told.replace(true) {
            return;
        }
        drop(frames);
        self.told(key, "framed", &[], now);
    }

    /// Does what the page in frame `key` wants.
    fn does(&self, key: u32, page: &Rc<Page>, wish: Wished) -> bool {
        match wish {
            Wished::Go(url) => {
                match url.strip_prefix(super::AROUND) {
                    Some(url) => self.asked.borrow_mut().push(Wished::Go(url.into())),
                    None if url.starts_with(super::NEW_TAB) => {
                        self.asked.borrow_mut().push(Wished::Go(url));
                    }
                    None => self.lead_frame(key, url),
                }
                false
            }
            // What is sent goes as an address: a frame has no way to send more.
            Wished::Did(Did::Sent { url, body: None }) => {
                self.lead_frame(key, url);
                false
            }
            Wished::Did(did) => did != Did::Nothing,
            Wished::Scroll(to) => page.move_to(to),
            Wished::Place(name) => {
                let wide = page.wide.get();
                page.place(&name, wide).is_some_and(|y| page.move_to(y))
            }
        }
    }

    fn lead_frame(&self, key: u32, url: String) {
        let mut frames = self.frames.borrow_mut();
        if let Some(frame) = frames.iter_mut().find(|f| f.key == key) {
            frame.wanted = Some(url);
        }
    }

    /// Moves a page in a frame down to so many pixels; whether it went anywhere.
    fn move_to(&self, to: i32) -> bool {
        let most = (self.laid(self.wide.get()).height - self.view.get()).max(0);
        let to = to.clamp(0, most);
        let before = self.down.get();
        self.set_down(to);
        to != before
    }

    /// The frame under a point of the page, and where in its page that is.
    fn frame_at(&self, width: i32, (x, y): (i32, i32)) -> Option<(u32, Rc<Page>, (i32, i32))> {
        if self.frames.borrow().is_empty() {
            return None;
        }
        let laid = self.laid(width);
        let key = self.under(width, (x, y));
        let shown = laid.frames.iter().find(|f| f.key == key)?;
        let r = shown.place;
        let inside = PxRect::new(r.x, r.y, r.w, r.h).contains(x, y);
        let page = self.framed(key).filter(|_| inside)?;
        let at = (x - r.x, y - r.y + page.down.get());
        Some((key, page, at))
    }

    /// Lays out the pages in it for the boxes they have, and puts them in `layout`.
    /// Whether any was another than before.
    pub(super) fn fill_frames(&self, layout: &mut zelqa_browser::layout::Layout) -> bool {
        let mut new = false;
        let frames = self.frames.borrow();
        for shown in &mut layout.frames {
            let Some(frame) = frames.iter().find(|f| f.key == shown.key) else {
                continue;
            };
            let Some(page) = &frame.page else {
                continue;
            };
            let size = (shown.place.w.max(1), shown.place.h.max(1));
            frame.size.set(size);
            page.view.set(size.1);
            page.wide.set(size.0);
            let laid = page.laid(size.0);
            let behind = page.behind(size.0);
            let same = shown.layout.as_ref().is_some_and(|l| Rc::ptr_eq(l, &laid));
            if !same || shown.down != page.down.get() || shown.behind != behind {
                shown.layout = Some(laid);
                (shown.down, shown.behind) = (page.down.get(), behind);
                new = true;
            }
        }
        new
    }

    /// Whether what its frames show is not as it was laid out last.
    pub(super) fn frames_differ(&self, layout: &zelqa_browser::layout::Layout) -> bool {
        layout.frames.iter().any(|shown| {
            self.framed(shown.key).is_some_and(|page| {
                let laid = page.laid(shown.place.w.max(1));
                let same = shown.layout.as_ref().is_some_and(|l| Rc::ptr_eq(l, &laid));
                !same || shown.down != page.down.get()
            })
        })
    }

    /// A press on a point of the page that falls in a frame; whether one did.
    pub(crate) fn press_in_frame(&self, width: i32, at: (i32, i32), now: f64) -> bool {
        let Some((key, page, at)) = self.frame_at(width, at) else {
            if let Some(page) = self.framed(self.typing.take()) {
                page.leave(now);
            }
            return false;
        };
        let before = self.typing.replace(key);
        if before != key
            && let Some(old) = self.framed(before)
        {
            old.leave(now);
        }
        page.press_point(at, now);
        true
    }

    /// No field in it has the keyboard any more.
    fn leave(&self, now: f64) {
        if let Some(page) = self.framed(self.typing.take()) {
            page.leave(now);
        }
        if let Some(at) = self.writing() {
            self.blur();
            self.turned(at, false, now);
        }
    }

    /// A press on a point of a page that stands in a frame.
    fn press_point(&self, at: (i32, i32), now: f64) {
        let width = self.wide.get();
        if self.press_in_frame(width, at, now) {
            return;
        }
        if let Some(slider) = self.slider_at(width, at) {
            self.slide(width, slider, at.0, now);
            return self.slid(slider, now);
        }
        let stops = self.stops(width);
        // What is in the words that name a field is pressed before those.
        let under = |label: bool| {
            let mut all = stops.iter().enumerate();
            let found = all.find(|(on, s)| {
                s.0.contains(at.0, at.1)
                    && matches!(s.1, Stop::Label(_)) == label
                    && !self.is_covered(width, at, *on)
            });
            found.map(|f| f.1.1.clone())
        };
        let stop = under(false).or_else(|| under(true));
        let was = self.writing();
        let field = match stop {
            Some(Stop::Field(field)) if self.is_written_in(field) => Some(field),
            _ => None,
        };
        if self.is_live() {
            self.click(width, at, now);
        } else {
            match stop {
                Some(Stop::Link(href)) => {
                    if let Some(y) = self.place(&href, width) {
                        self.move_to(y);
                    } else if let Some(url) = self.lead(&href) {
                        self.asked.borrow_mut().push(Wished::Go(url));
                    }
                }
                Some(Stop::Field(at) | Stop::Label(at)) if field.is_none() => {
                    let did = self.press(at);
                    self.asked.borrow_mut().push(Wished::Did(did));
                }
                _ => {}
            }
        }
        if was != field {
            if let Some(was) = was {
                self.blur();
                self.turned(was, false, now);
            }
            if let Some(field) = field {
                let choice = {
                    let doc = self.doc();
                    let dom = zelqa_browser::web::dom::Dom::new(&doc.root);
                    dom.nodes.get(field).and_then(|n| control(n.el)) == Some(Control::Choice)
                };
                // A list has no room to open in here: the next of its choices is taken.
                if choice {
                    self.press(field);
                    self.wrote(field, now);
                } else {
                    self.enter(field);
                    self.turned(field, true, now);
                }
            }
        }
    }

    /// A key while a field in one of its frames has the keyboard: whether it was taken.
    pub(crate) fn key_in_frame(&self, key: Key, now: f64) -> bool {
        let Some(page) = self.framed(self.typing.get()) else {
            return false;
        };
        if page.key_in_frame(key, now) {
            return true;
        }
        if page.writing().is_none() {
            return false;
        }
        if page.is_live() && page.key_told(key, now) {
            return true;
        }
        let Some(did) = page.key(key) else {
            return false;
        };
        if let Some(at) = page.writing() {
            page.wrote(at, now);
        }
        page.asked.borrow_mut().push(Wished::Did(did));
        true
    }

    /// Turns the wheel over a frame: whether anything in it moved.
    pub(super) fn wheel_in_frame(&self, width: i32, at: (i32, i32), by: i32) -> bool {
        let Some((_, page, at)) = self.frame_at(width, at) else {
            return false;
        };
        page.wheel(page.wide.get(), at, by) || page.move_to(page.down.get() + by)
    }

    /// The pointer is over a frame, or has left those it was over.
    pub(super) fn point_in_frame(&self, width: i32, at: Option<(i32, i32)>, now: f64) -> bool {
        let over = at.and_then(|at| self.frame_at(width, at));
        let key = over.as_ref().map_or(0, |o| o.0);
        let before = self.pointed.replace(key);
        let mut changed = false;
        if before != key
            && let Some(old) = self.framed(before)
        {
            changed |= old.point(old.wide.get(), None, now);
        }
        if let Some((_, page, at)) = over {
            changed |= page.point(page.wide.get(), Some(at), now);
        }
        changed
    }
}
