// SPDX-License-Identifier: Apache-2.0
//! A page whose scripts are run. The page is given as text, and answers with its elements
//! each time they have changed; what it needs of the web, of time and of the window it
//! asks for and is given, so nothing here waits. The language itself is `zelqa-js`, and
//! most of what scripts find around them is written in that language, in `web/`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod draw;
mod helpers;
mod load;
mod nodes;
mod state;

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use zelqa_browser::html::{Element, Node as Read, Quirks, parse_whole};
use zelqa_browser::web::pictures::Pix;
pub use zelqa_js::Value;
use zelqa_js::{Fault, Id, NONE, Res, Text, Vm};

pub use load::Answer;
use load::Loader;
use nodes::Node;
pub use state::{Ask, Keeper, Known, Letter, Measure, Place, Stands, Wish};
use state::{Page, page, page_of};

const WEB: &str = concat!(
    include_str!("web/1_nodes.js"),
    include_str!("web/2_elements.js"),
    include_str!("web/3_page.js"),
    include_str!("web/4_net.js"),
    include_str!("web/5_window.js"),
    include_str!("web/7_canvas.js"),
    include_str!("web/8_database.js"),
    include_str!("web/9_paths.js"),
    include_str!("web/6_rest.js"),
);

/// The most steps of one piece of work, about as many as take two seconds; and the most
/// memory that all the scripts of a page may have.
const MOST_STEPS: u64 = 60_000_000;
const MOST_ROOM: usize = 160 << 20;

/// A field as a script has left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub key: u32,
    pub value: Option<String>,
    pub ticked: Option<bool>,
}

#[derive(Debug)]
pub struct Scripts {
    vm: Vm,
    loader: Loader,
    /// Told last: the version of the page, and the window.
    told: u64,
}

impl Scripts {
    /// Reads the page; `None` when even that cannot be done. `now` is in milliseconds since
    /// 1970, and `window` how wide and high it is.
    pub fn new(markup: &str, address: &str, now: f64, window: (f32, f32)) -> Option<Self> {
        Self::remembering(markup, address, now, window, None, false)
    }

    /// As [`new`](Self::new), with what is remembered from earlier visits, and whether it
    /// stands `inside` another page.
    pub fn remembering(
        markup: &str,
        address: &str,
        now: f64,
        window: (f32, f32),
        keeper: Option<Rc<dyn Keeper>>,
        inside: bool,
    ) -> Option<Self> {
        let mut state = Page::new(now);
        state.window = window;
        state.address = address.to_string();
        state.keeper = keeper;
        let mut vm = Vm::new(Box::new(state));
        vm.room = MOST_ROOM;
        let mut scripts = match set_up(&mut vm) {
            Ok(()) => Scripts {
                vm,
                loader: Loader::new(),
                told: 0,
            },
            Err(_) => return None,
        };
        let vm = &mut scripts.vm;
        let doc = page(vm).doc;
        let read = parse_whole(markup);
        page(vm).old_ways = read.quirks == Quirks::Yes;
        page(vm).doctype = read.doctype;
        page(vm).shades = true;
        nodes::plant(vm, doc, read.root.children, false);
        page(vm).shades = false;
        complete(vm, doc);
        if inside {
            hook(vm, "framed", &[]).ok()?;
        }
        let to = vm.text(address);
        let shaded = Value::Bool(markup.contains("shadowrootmode"));
        hook(vm, "begin", &[to, shaded]).ok()?;
        scripts.loader.gather(vm);
        Some(scripts)
    }

    /// The next thing it asks of the web.
    pub fn ask(&mut self) -> Option<Ask> {
        page(&mut self.vm).asks.pop_front()
    }

    /// What came of that; `None` when nothing did.
    pub fn take(&mut self, number: u32, answer: Option<Answer>, now: f64) {
        self.begin(now);
        self.loader.take(&mut self.vm, number, answer);
        self.end();
    }

    /// Does one piece of work, if any is due; whether it did.
    pub fn step(&mut self, now: f64) -> bool {
        self.begin(now);
        let did = self.loader.step(&mut self.vm);
        self.end();
        did
    }

    /// When there is something to do next, in milliseconds since 1970.
    pub fn due(&self) -> f64 {
        page_of(&self.vm).wake
    }

    /// Whether the page is still being put together.
    pub fn is_loading(&self) -> bool {
        self.loader.is_loading()
    }

    /// The page as it is now, when it has changed since last asked.
    pub fn changed(&mut self) -> Option<Element> {
        let version = page(&mut self.vm).version;
        if version == self.told {
            return None;
        }
        self.told = version;
        self.now()
    }

    /// The page as it is now.
    pub fn now(&self) -> Option<Element> {
        let doc = page_of(&self.vm).doc;
        match nodes::picture_of(&self.vm, doc, 0) {
            Some(Read::Element(el)) => Some(el),
            _ => None,
        }
    }

    /// Whether [`changed`](Self::changed) has something new to tell.
    pub fn is_changed(&self) -> bool {
        page_of(&self.vm).version != self.told
    }

    /// Something the user has done to the element with this key: `click`, `keydown`,
    /// `input`, … Whether the page is to do what it does by itself then.
    pub fn user(&mut self, key: u32, kind: &str, how: &[(&str, Value)], now: f64) -> bool {
        if nodes::node(&self.vm, key).is_none() {
            return true;
        }
        self.begin(now);
        let vm = &mut self.vm;
        let all = vm.object();
        for (name, v) in how {
            vm.put_text(all, name, v.clone());
        }
        let kind = vm.text(kind);
        let got = hook(vm, "user", &[Value::Obj(key), kind, Value::Obj(all)]);
        self.end();
        !matches!(got, Ok(Value::Bool(false)))
    }

    /// The user has written in a field, or ticked it.
    pub fn write(&mut self, key: u32, value: Option<&str>, ticked: Option<bool>) {
        if let Some(n) = nodes::node_mut(&mut self.vm, key) {
            if let Some(v) = value {
                n.value = Some(Text::from(v));
                n.typed = true;
            }
            if ticked.is_some() {
                n.on = ticked;
            }
        }
    }

    /// Where the caret of a field is now, in units of its text.
    pub fn caret_is(&mut self, key: u32, at: u32) {
        if let Some(n) = nodes::node_mut(&mut self.vm, key) {
            n.caret = Some((at, at));
        }
    }

    /// Fields that scripts have written in or ticked since last asked.
    pub fn written(&mut self) -> Vec<Written> {
        let all = core::mem::take(&mut page(&mut self.vm).written);
        let of = |key: Id| {
            let n = nodes::node(&self.vm, key)?;
            Some(Written {
                key,
                value: n.value.as_ref().map(Text::read),
                ticked: n.on,
            })
        };
        all.into_iter().filter_map(of).collect()
    }

    /// The element that has the keyboard, as the user has put it. 0 for none.
    pub fn focus(&mut self, key: u32) {
        page(&mut self.vm).focus = if key == 0 { NONE } else { key };
    }

    /// What scripts have asked the app to do.
    pub fn wishes(&mut self) -> Vec<Wish> {
        core::mem::take(&mut page(&mut self.vm).wishes)
    }

    /// What has been said to `console`: how serious, and the words.
    pub fn said(&mut self) -> Vec<(String, String)> {
        page(&mut self.vm).said.drain(..).collect()
    }

    /// The address, which scripts may change without going anywhere.
    pub fn address(&self) -> &str {
        &page_of(&self.vm).address
    }

    /// Where the elements stand, now that the page has been laid out, and how high it is.
    /// It is also told when the user has scrolled something by itself.
    pub fn set_places(&mut self, all: Stands, height: f32) {
        let page = page(&mut self.vm);
        page.places = nodes::join(all.places);
        page.height = height;
        page.laid = true;
        page.laid_at = self.told;
        page.fulls = 0;
        page.look = true;
        page.wake = 0.0;
        page.tracks = all.tracks.into_iter().collect();
        page.sizes = all.sizes.into_iter().collect();
        page.inside = all.inside.into_iter().collect();
        page.full_at = 0;
        page.measured.clear();
        let before = core::mem::take(&mut page.rolled);
        // Those that scripts have scrolled themselves know it already.
        let gone = |id: &u32| before.get(id).map_or((0, 0), |b| b[1]);
        let moved: Vec<u32> = (all.rolled.iter().filter(|(id, to)| gone(id) != *to))
            .map(|a| a.0)
            .collect();
        page.rolled = (all.rolled.iter())
            .map(|&(id, to)| (id, [to, to]))
            .collect();
        if moved.is_empty() {
            return;
        }
        self.begin(0.0);
        for id in moved {
            if nodes::is_connected(&mut self.vm, id) {
                hook(&mut self.vm, "rolled", &[Value::Obj(id)]).ok();
            }
        }
        self.end();
    }

    /// How a part of the page is laid out when a script asks how large something is that
    /// it has just put there.
    pub fn set_measure(&mut self, measure: Rc<dyn Measure>) {
        let page = page(&mut self.vm);
        page.measure = Some(measure);
        page.measured.clear();
        page.full_at = 0;
    }

    /// Pictures that scripts wait for: each element, without what is in it.
    pub fn wants(&mut self) -> Vec<Element> {
        let all = core::mem::take(&mut page(&mut self.vm).wants);
        let each = all
            .into_iter()
            .filter_map(|id| nodes::pictured(&self.vm, id));
        each.collect()
    }

    /// The picture of an element has come, or did not. So many of its pixels go to one of
    /// the page.
    pub fn pictured(&mut self, key: u32, pix: Option<Rc<Pix>>, sharp: f32, now: f64) {
        if nodes::node(&self.vm, key).is_none() {
            return;
        }
        let good = pix.is_some();
        if let Some(pix) = pix {
            let wide = pix.wide.max(1) as u32;
            let high = (pix.h as u32 * wide).div_ceil(pix.w.max(1) as u32);
            let p = page(&mut self.vm);
            let on_page = |v: u32| ((v as f32 / sharp + 0.5) as u32).max(1);
            p.pictures.insert(key, (on_page(wide), on_page(high)));
            p.images.insert(key, pix);
        }
        self.begin(now);
        let args = [Value::Obj(key), Value::Bool(good)];
        hook(&mut self.vm, "pictured", &args).ok();
        self.end();
    }

    /// What it has said to other pages since last asked.
    pub fn letters(&mut self) -> Vec<Letter> {
        core::mem::take(&mut page(&mut self.vm).letters)
    }

    /// Another page has said something: which frame it is in, or 0 for the one around.
    pub fn message(&mut self, from: u32, text: &str, origin: &str, now: f64) {
        self.begin(now);
        let vm = &mut self.vm;
        let from = match from {
            0 => Value::Null,
            key if nodes::node(vm, key).is_some() => Value::Obj(key),
            _ => return,
        };
        let (text, origin) = (vm.text(text), vm.text(origin));
        hook(vm, "message", &[from, text, origin]).ok();
        self.end();
    }

    /// What a `blob:` address stands for.
    pub fn blob(&self, name: &str) -> Option<Rc<[u8]>> {
        page_of(&self.vm).blobs.get(name).cloned()
    }

    /// Whether any canvas has been drawn on since [`boards`](Self::boards) was asked.
    pub fn is_painted(&self) -> bool {
        page_of(&self.vm).painted
    }

    /// The canvases that have been drawn on since last asked, as they are now.
    pub fn boards(&mut self) -> Vec<(u32, Pix)> {
        let page = page(&mut self.vm);
        page.painted = false;
        let fresh = page.boards.iter_mut().filter(|b| b.1.fresh);
        let each = fresh.map(|(id, b)| {
            b.fresh = false;
            (*id, b.picture())
        });
        each.collect()
    }

    /// How large pictures are that have come, by the element they are of.
    pub fn set_pictures(&mut self, all: BTreeMap<u32, (u32, u32)>) {
        page(&mut self.vm).pictures = all;
    }

    /// What `:root` calls colours and sizes.
    pub fn set_variables(&mut self, all: BTreeMap<String, String>) {
        page(&mut self.vm).variables = all;
    }

    pub fn set_window(&mut self, window: (f32, f32), now: f64) {
        if page(&mut self.vm).window == window {
            return;
        }
        page(&mut self.vm).window = window;
        self.begin(now);
        hook(&mut self.vm, "resized", &[]).ok();
        self.end();
    }

    pub fn set_scrolled(&mut self, down: f32, now: f64) {
        if page(&mut self.vm).scrolled == down {
            return;
        }
        let page = page(&mut self.vm);
        page.scrolled = down;
        page.look = true;
        page.wake = 0.0;
        self.begin(now);
        hook(&mut self.vm, "scrolled", &[]).ok();
        self.end();
    }

    fn begin(&mut self, now: f64) {
        let page = page(&mut self.vm);
        page.now = page.now.max(now);
        self.vm.fuel = MOST_STEPS;
    }

    /// After every piece of work: what it left to be done, and what it asked for.
    fn end(&mut self) {
        let vm = &mut self.vm;
        load::jobs(vm);
        self.loader.look_after(vm);
        let due = match hook(vm, "due", &[]) {
            Ok(Value::Num(due)) => due,
            _ => f64::INFINITY,
        };
        let busy = page(vm).look || self.loader.has_work();
        page(vm).wake = if busy { 0.0 } else { due };
    }
}

/// Calls what the page's own scripts have left for the machine.
fn hook(vm: &mut Vm, name: &str, args: &[Value]) -> Res {
    let hooks = Value::Obj(page(vm).hooks);
    let key = vm.key(name);
    let f = vm.get(&hooks, key)?;
    vm.call(&f, &hooks, args)
}

fn set_up(vm: &mut Vm) -> Result<(), Fault> {
    let (helper, hooks) = (vm.object(), vm.object());
    // Held for as long as the page is.
    vm.hold(Value::Obj(helper));
    vm.hold(Value::Obj(hooks));
    page(vm).hooks = hooks;
    let doc = nodes::make(vm, Node::new(nodes::DOCUMENT, Rc::from("#document")));
    vm.hold(Value::Obj(doc));
    page(vm).doc = doc;
    nodes::set_up(vm, helper);
    helpers::set_up(vm, helper);
    let f = vm.run_script(WEB, "zelqa:web")?;
    vm.call(&f, &Value::Undef, &[Value::Obj(helper), Value::Obj(hooks)])?;
    Ok(())
}

/// A page has an `<html>` with a `<head>` and a `<body>`, also when it does not say so.
fn complete(vm: &mut Vm, doc: Id) {
    let is = |vm: &Vm, id: Id, tag: &str| nodes::node(vm, id).is_some_and(|n| &*n.tag == tag);
    let top = nodes::children(vm, doc);
    let html = match top.iter().find(|&&id| is(vm, id, "html")) {
        Some(&html) => html,
        None => {
            let name = page(vm).name("html");
            let html = nodes::make(vm, Node::new(nodes::ELEMENT, name));
            for id in top {
                nodes::move_to(vm, html, id, NONE);
            }
            nodes::move_to(vm, doc, html, NONE);
            html
        }
    };
    let inside = nodes::children(vm, html);
    let find = |vm: &Vm, tag: &str| inside.iter().copied().find(|&id| is(vm, id, tag));
    let (head, body) = (
        find(vm, "head"),
        find(vm, "body").or_else(|| find(vm, "frameset")),
    );
    let new = |vm: &mut Vm, tag: &str| {
        let name = page(vm).name(tag);
        nodes::make(vm, Node::new(nodes::ELEMENT, name))
    };
    let head = head.unwrap_or_else(|| {
        let head = new(vm, "head");
        let first = nodes::children(vm, html).first().copied().unwrap_or(NONE);
        nodes::move_to(vm, html, head, first);
        head
    });
    let known = body.is_some();
    let body = body.unwrap_or_else(|| {
        let body = new(vm, "body");
        nodes::move_to(vm, html, body, NONE);
        body
    });
    // What stands beside them belongs in one of them.
    let loose: BTreeSet<&str> = ["title", "meta", "link", "base", "style", "script"].into();
    let mut words = false;
    for id in inside {
        if id == head || id == body {
            continue;
        }
        let Some(n) = nodes::node(vm, id) else {
            continue;
        };
        let bare = n.kind != nodes::ELEMENT && n.text.read().trim().is_empty();
        let in_head = bare || (!words && loose.contains(&*n.tag));
        words |= !in_head;
        if in_head && !bare {
            nodes::move_to(vm, head, id, NONE);
        } else if !known || !bare {
            nodes::move_to(vm, body, id, NONE);
        }
    }
}

#[cfg(test)]
mod tests;
