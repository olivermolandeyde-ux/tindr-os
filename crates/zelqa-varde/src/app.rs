// SPDX-License-Identifier: Apache-2.0
//! One running app: the module, its views, and what the user is doing with them.

use crate::canvas::{self, Picture};
use crate::edit::{Edit, Move, closest, row_of, rows};
use crate::host::{HostState, System};
use crate::layout::{Arrange, Layout, inside, style_of};
use crate::menu::{Menu, Tip};
use crate::package;
use crate::paint::{self, CHOICE_H, FIELD_PAD, Scene, bar_of, list_of, range};
use crate::tree::{Kind, Look, event, prop};
use crate::web::{Did, Stop, Wished};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use varde_wasm::{Instance, Trap, Value};
use zelqa_design::Palette;
use zelqa_gfx::{Canvas, Rect};

/// The least time between the changes scripts make to a page being shown.
const RENEW_NS: i64 = 120_000_000;
/// The least between two pictures of what moves by itself on a page.
const FRAME_NS: i64 = 16_000_000;
/// What one call into the module can do before it is stopped: about a second of work.
const FUEL: u64 = 200_000_000;
/// Answers handed to the app in one go before the user gets a turn.
const MAX_ANSWERS: usize = 64;
/// Space around an app that has not asked for any itself.
const MARGIN: i32 = 16;
/// How far the pointer goes before something is dragged and not pressed.
const DRAG_AFTER: i32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerKind {
    Move,
    Down,
    Up,
    /// The other button went down.
    Right,
    /// The pointer went out of the window.
    Leave,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A letter, as the keyboard layout made it. Space is one too.
    Char(char),
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Pointer {
        kind: PointerKind,
        x: i32,
        y: i32,
    },
    /// The wheel, in pixels; down is positive.
    Scroll {
        x: i32,
        y: i32,
        dy: i32,
    },
    Key(Key, Mods),
}

/// What the button that is held down is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grab {
    Press(i32),
    /// A page with scripts, and where on it.
    Page(i32, i32, i32),
    Slide(i32),
    Mark(i32),
    /// A scroll bar: where the pointer and the area were when it began.
    Bar {
        id: i32,
        y: i32,
        gone: i32,
    },
    /// The bar of a part of a page, likewise: which, and where the pointer and it were.
    PageBar {
        id: i32,
        bar: (usize, usize),
        at: (i32, i32),
        gone: i32,
    },
    /// The slider at this place of a page.
    PageSlide(i32, usize),
    /// Something that can be dragged; not yet far enough away to be.
    Lift {
        id: i32,
        x: i32,
        y: i32,
        away: bool,
    },
    Canvas(i32),
    /// A link of a web page, by its number.
    Link(i32, usize),
}

type OnPage = (alloc::rc::Rc<crate::web::Page>, i32, (i32, i32));

pub struct App {
    pub name: String,
    pub(crate) module: Instance<'static>,
    pub(crate) host: HostState,
    /// Why it no longer runs.
    stopped: Option<String>,
    pub(crate) size: (i32, i32, i32),
    pub(crate) layout: Layout,
    /// How far the window itself can scroll, when the views are higher than it.
    pub(crate) whole: i32,
    order: Vec<usize>,
    /// The link of a web page the keyboard is on: the node and the link's number.
    link: Option<(i32, usize)>,
    /// Something has changed since it was last drawn.
    stale: bool,
    hover: Option<i32>,
    /// The web page the pointer is over.
    pointed: Option<i32>,
    grab: Option<Grab>,
    pointer: (i32, i32),
    pub(crate) focus: Option<i32>,
    /// What each control was when it was last laid out, by its number.
    was: Vec<(i32, Kind, String, String)>,
    by_keys: bool,
    caret: bool,
    pub(crate) edits: Vec<Edit>,
    pub(crate) scrolled: Vec<(i32, i32)>,
    /// The address each web page node shows.
    shown: Vec<(i32, String)>,
    /// How far down the pages that have been left were.
    left: Vec<(String, i32)>,
    /// The browser was asked to go back or forward, so the next page is one seen before.
    returning: bool,
    /// The title last told of a page.
    titled: Option<(i32, String)>,
    pictures: Vec<(i32, String, Picture)>,
    open: Option<(i32, usize)>,
    /// The list of a choice on a web page, while it is open.
    pub(crate) menu: Option<Menu>,
    /// What the reader is told about a field.
    pub(crate) tip: Option<Tip>,
    /// What was last cut or copied here.
    clipboard: String,
    /// The size each canvas that asks for it was last told.
    told: Vec<(i32, i32, i32)>,
}

impl core::fmt::Debug for App {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "App({})", self.name)
    }
}

impl App {
    /// Loads a `.zel`. `homes` is the folder where every app has one of its own.
    pub fn load(bytes: &[u8], homes: &str, system: Box<dyn System>) -> Result<Self, String> {
        let package = package::read(bytes).map_err(|e| format!("{e:?}"))?;
        let module =
            Instance::from_owned(package.module.into(), FUEL).map_err(|e| format!("{e:?}"))?;
        // The name is the app's own words, so it is not trusted as a path.
        let folder: String = package
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        let home = format!("{homes}/{folder}");
        Ok(Self {
            host: HostState::new(&package.uses, &home, system),
            name: package.name,
            module,
            stopped: None,
            size: (1, 1, 1),
            layout: Layout::default(),
            whole: 0,
            order: Vec::new(),
            link: None,
            stale: true,
            hover: None,
            pointed: None,
            grab: None,
            pointer: (-1, -1),
            focus: None,
            was: Vec::new(),
            by_keys: false,
            caret: true,
            edits: Vec::new(),
            scrolled: Vec::new(),
            shown: Vec::new(),
            left: Vec::new(),
            returning: false,
            titled: None,
            pictures: Vec::new(),
            open: None,
            menu: None,
            tip: None,
            clipboard: String::new(),
            told: Vec::new(),
        })
    }

    /// Runs the app's own start, which describes the first picture.
    pub fn start(&mut self) {
        self.call("start", &[]);
        self.settle();
    }

    /// Why the app stopped, if it has.
    pub fn stopped(&self) -> Option<&str> {
        self.stopped.as_deref()
    }

    /// Whether it must be drawn again.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// Whether a caret is blinking, so that somebody must keep time.
    pub fn is_writing(&self) -> bool {
        self.focused()
            .is_some_and(|i| self.host.tree.nodes[i].is_text())
    }

    pub fn show_caret(&mut self, on: bool) {
        if self.caret != on {
            self.caret = on;
            self.stale |= self.is_writing();
        }
    }

    /// `k` screen pixels to each of the app's.
    pub fn resize(&mut self, w: i32, h: i32, k: i32) {
        let size = (w.max(1), h.max(1), k.max(1));
        if self.size != size {
            // Canvases drawn for another scale are drawn anew.
            if self.size.2 != size.2 {
                self.pictures.clear();
            }
            self.size = size;
            (self.menu, self.tip) = (None, None);
            self.arrange();
            self.settle();
        }
    }

    /// Says which appearance the system has, so that what the app draws can follow it.
    pub fn set_appearance(&mut self, dark: bool) {
        if self.host.light == dark {
            self.host.light = !dark;
            self.host.resettled = true;
            self.settle();
        }
    }

    /// Has the picture drawn again, as when the colours it is drawn in have changed.
    pub fn redraw(&mut self) {
        self.stale = true;
    }

    /// How high the views want to be at this width.
    pub fn natural_height(&self) -> i32 {
        let (w, _, k) = self.size;
        let margin = self.margin();
        let arrange = Arrange::new(&self.host.tree, k, &[]);
        let roots = self.host.tree.roots.iter();
        let high: i32 = roots.map(|&r| arrange.measure(r, w - 2 * margin).1).sum();
        high + 2 * margin
    }

    /// Nanoseconds until something the app waits for is due.
    pub fn next_due(&self) -> Option<i64> {
        match self.stopped {
            Some(_) => None,
            None => self.host.next_due(),
        }
    }

    /// Something the app shows was changed by others: it describes its picture again.
    pub fn refresh(&mut self) {
        self.call("render", &[]);
        self.settle();
    }

    /// Hands the app the answers that are due.
    pub fn tick(&mut self) {
        for _ in 0..MAX_ANSWERS {
            if self.stopped.is_some() {
                return;
            }
            let Some(answer) = self.host.take_due() else {
                break;
            };
            self.call("resume", &answer);
        }
        self.settle();
        // The line that shows how far a page has come is drawn anew as it grows.
        self.stale |= self.host.measure_loading();
    }

    fn call(&mut self, name: &str, args: &[Value]) -> Option<Value> {
        if self.stopped.is_some() {
            return None;
        }
        self.module.set_fuel(FUEL);
        match self.module.invoke(&mut self.host, name, args) {
            Ok(values) => values.first().copied(),
            Err(trap) => {
                let why = match trap {
                    Trap::Unreachable => "appen stoppet på en feil den selv fant".to_string(),
                    Trap::OutOfFuel => "appen svarte ikke".to_string(),
                    other => format!("{other}"),
                };
                self.host.system.log(&format!("stoppet: {why}"));
                self.stopped = Some(why);
                self.stale = true;
                None
            }
        }
    }

    /// Tells the app about an event, with a number or a text.
    fn tell(&mut self, id: i32, what: i32, number: i32) -> bool {
        let Some(callback) = self.callback(id, what) else {
            return false;
        };
        let generation = Value::i32(self.host.tree.generation);
        let args = [
            Value::i32(callback),
            generation,
            Value::i32(0),
            Value::i32(number),
        ];
        self.call("ui_event", &args);
        true
    }

    fn tell_text(&mut self, id: i32, what: i32, text: &str) -> bool {
        if what == event::LINK {
            // Where one comes from decides what goes along to where one is led.
            let node = self.host.tree.find(id).map(|i| &self.host.tree.nodes[i]);
            let from = node.map(|n| n.address.clone()).unwrap_or_default();
            self.host.led = Some((text.to_string(), from));
        }
        let Some(callback) = self.callback(id, what) else {
            return false;
        };
        let generation = Value::i32(self.host.tree.generation);
        let len = Value::i32(text.len() as i32);
        let Some(at) = self.call("alloc", &[len]).and_then(|v| v.as_i32()) else {
            return false;
        };
        let memory = self.module.memory_mut();
        if memory.write(at as u32 as usize, text.as_bytes()).is_err() {
            return false;
        }
        let args = [Value::i32(callback), generation, Value::i32(at), len];
        self.call("ui_event", &args);
        true
    }

    fn callback(&self, id: i32, what: i32) -> Option<i32> {
        let i = self.host.tree.find(id)?;
        self.host.tree.nodes[i].callback(what)
    }

    /// Takes in a new picture from the app, if one has come.
    fn settle(&mut self) {
        // A field on a page loses the keyboard when something else gets it.
        for n in &self.host.tree.nodes {
            if let Some(page) = &n.page
                && self.focus != Some(n.id)
                && page.has_focus()
            {
                page.blur();
                self.stale = true;
            }
        }
        self.hear_pages();
        // A page that has got its style has another shape.
        if core::mem::take(&mut self.host.restyled) && !self.host.changed {
            let begun = self.host.now_ns();
            self.arrange();
            if core::mem::take(&mut self.host.renewed) {
                // One that is slow to lay out is given time to do something else too.
                let now = self.host.now_ns();
                let least = if self.host.moving { FRAME_NS } else { RENEW_NS };
                self.host.renew_at = now + (3 * (now - begun)).clamp(least, 40 * RENEW_NS);
            }
            // The field may stand elsewhere now than its list was made for.
            self.follow_menu();
            let nodes = self.host.tree.nodes.iter();
            let pages: Vec<i32> = nodes
                .filter(|n| n.kind == Kind::Web)
                .map(|n| n.id)
                .collect();
            for id in pages {
                if !self.scrolled.iter().any(|s| s.0 == id && s.1 > 0) {
                    self.go_to_named_place(id);
                }
            }
            self.stale = true;
        }
        // A canvas that is told its size draws again; one that never settles is let be.
        for _ in 0..4 {
            // The values are the system's, so the app is asked to look at them again.
            if core::mem::take(&mut self.host.resettled) {
                self.call("render", &[]);
            }
            if !self.host.changed {
                return;
            }
            self.host.changed = false;
            (self.menu, self.tip) = (None, None);
            let new = core::mem::take(&mut self.host.new_pages);
            // A new page is read from its top.
            for (id, _) in &new {
                self.leave_page(*id);
                self.scrolled.retain(|s| s.0 != *id);
                self.link = self.link.filter(|l| l.0 != *id);
            }
            self.arrange();
            for (id, title) in new {
                self.hand_to_page(id);
                self.go_to_named_place(id);
                self.go_to_where_one_was(id);
                // Its scripts may have given it another already.
                let page = self.host.tree.find(id).and_then(|i| self.page_at(i));
                let title = page.map_or(title, |(page, _)| page.title());
                self.titled = None;
                self.host.titles.push((id, title));
            }
            self.tell_titles();
        }
    }

    /// Tells the app what pages are called, when that is new.
    fn tell_titles(&mut self) {
        for (id, title) in core::mem::take(&mut self.host.titles) {
            if !title.is_empty() && self.titled.as_ref() != Some(&(id, title.clone())) {
                self.tell_text(id, event::TITLE, &title);
                self.titled = Some((id, title));
            }
        }
    }

    /// Does what the scripts of pages want of the app.
    fn hear_pages(&mut self) {
        self.tell_titles();
        for (id, wish) in core::mem::take(&mut self.host.wished) {
            let k = self.size.2;
            match wish {
                Wished::Go(url) => {
                    self.returning = false;
                    self.tell_text(id, event::LINK, &url);
                }
                Wished::Place(name) => {
                    let page = self.host.tree.find(id).and_then(|i| self.page_at(i));
                    if let Some(y) = page.and_then(|(page, width)| page.place(&name, width)) {
                        self.scroll_to(id, y * k);
                        self.stale = true;
                    }
                }
                Wished::Scroll(y) => {
                    self.scroll_to(id, y * k);
                    self.stale = true;
                }
                Wished::Did(did) => self.did(id, did),
            }
        }
        // They ask in turn how far down one is.
        let k = self.size.2;
        for n in &self.host.tree.nodes {
            if let Some(page) = &n.page {
                let gone = self
                    .scrolled
                    .iter()
                    .find(|s| s.0 == n.id)
                    .map_or(0, |s| s.1);
                page.set_down(gone / k);
            }
        }
    }

    /// A press on a point of a page with scripts: they are told first, and may do what is
    /// to be done themselves.
    fn press_page(&mut self, id: i32, x: i32, y: i32) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let Some((page, width)) = self.page_at(i) else {
            return;
        };
        let (r, k) = (self.layout.rects[i], self.size.2);
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let at = ((x - r.x).div_euclid(k), (y - r.y + gone).div_euclid(k));
        let field = self
            .link_at(i, x, y)
            .and_then(|on| match page.stops(width).get(on) {
                Some(&(_, Stop::Field(at))) => Some((on, at)),
                _ => None,
            });
        let now = self.host.now_ms();
        let was = page.writing();
        if page.press_in_frame(width, at, now) {
            if let Some(was) = was {
                page.blur();
                page.turned(was, false, now);
            }
            self.hear_script(id, &page);
            self.stale = true;
            return;
        }
        page.click(width, at, now);
        self.hear_script(id, &page);
        // One that is written in or chosen from is the app's own to open.
        if let Some((on, at)) = field
            && page.is_written_in(at)
        {
            self.link = Some((id, on));
            if was != Some(at) {
                if let Some(was) = was {
                    page.turned(was, false, now);
                }
                self.activate(id, at);
                page.turned(at, true, now);
            }
        } else if let Some(was) = was
            && page.writing() == Some(was)
        {
            page.blur();
            page.turned(was, false, now);
        }
        self.hear_script(id, &page);
        self.stale = true;
    }

    /// Takes at once what the scripts of `page` have asked for and changed.
    fn hear_script(&mut self, id: i32, page: &crate::web::Page) {
        for wish in page.wishes() {
            self.host.wished.push((id, wish));
        }
        if page.is_changed() {
            // Soon, whatever was thought of how often.
            self.host.renew_at = 0;
        }
        self.hear_pages();
    }

    fn margin(&self) -> i32 {
        let tree = &self.host.tree;
        let own = tree.roots.iter().any(|&r| {
            let n = &tree.nodes[r];
            n.has(prop::PADDING) || n.kind == Kind::Canvas
        });
        if own { 0 } else { MARGIN * self.size.2 }
    }

    /// Finds the place of everything again.
    fn arrange(&mut self) {
        let (w, h, k) = self.size;
        let margin = self.margin();
        let tree = &self.host.tree;
        for edit in &mut self.edits {
            if let Some(i) = tree.find(edit.id) {
                edit.fit(&tree.nodes[i].text);
            }
        }
        self.edits.retain(|e| tree.find(e.id).is_some());
        // The numbers of an app's views are not always its own for good: when a row
        // above goes away, or rows change places, a button can get the number of the
        // one that had the keyboard. It is not the same button. A button that says what
        // it is about (`.etikett`) is found again wherever it has gone; what stands
        // after a dash in that says how it is, not which it is.
        fn name(hint: &str) -> &str {
            hint.split(" – ").next().unwrap_or(hint)
        }
        if let Some(id) = self.focus
            && let Some((_, kind, text, hint)) = self.was.iter().find(|w| w.0 == id)
        {
            let same = |n: &crate::tree::Node| {
                n.kind == *kind
                    && match n.kind {
                        Kind::Button if !hint.is_empty() => name(&n.hint) == name(hint),
                        Kind::Button => n.text == *text && n.hint.is_empty(),
                        _ => true,
                    }
            };
            if tree.find(id).is_some_and(|i| !same(&tree.nodes[i])) {
                let moved = tree.nodes.iter().find(|n| !hint.is_empty() && same(n));
                self.focus = moved.map(|n| n.id);
            }
        }
        let takes = tree.nodes.iter().filter(|n| n.takes_focus());
        self.was = takes
            .map(|n| (n.id, n.kind, n.text.clone(), n.hint.clone()))
            .collect();
        self.scrolled
            .retain(|s| s.0 == 0 || tree.find(s.0).is_some());
        let screen = Rect::new(0, 0, w, h);
        let mut arrange = Arrange::new(tree, k, &self.scrolled);
        let room = w - 2 * margin;
        let sizes = tree.roots.iter().map(|&r| arrange.measure(r, room).1);
        let sizes: Vec<i32> = sizes.collect();
        let whole = sizes.iter().sum::<i32>() + 2 * margin;
        let gone = self.scrolled.iter().find(|s| s.0 == 0).map_or(0, |s| s.1);
        let mut y = margin - gone.clamp(0, (whole - h).max(0));
        for (n, (&root, high)) in tree.roots.iter().zip(sizes).enumerate() {
            // The last one takes what is left over.
            let last = n + 1 == tree.roots.len();
            let high = if last { high.max(h - margin - y) } else { high };
            arrange.place(root, Rect::new(margin, y, room, high), screen);
            y += high;
        }
        self.layout = arrange.out;
        for (i, n) in tree.nodes.iter().enumerate() {
            if n.kind == Kind::TextArea && self.layout.rects[i].w > 0 {
                let r = self.layout.rects[i];
                let inner = paint::area_room(r, k);
                let (style, line) = style_of(Look::Normal, k);
                let count = rows(&n.text, &style, Some(inner.w)).len() as i32;
                self.layout.reach.push((i, (count * line - inner.h).max(0)));
            }
        }
        self.whole = (whole - h).max(0);
        self.order = paint::order(tree);
        for (id, gone) in &mut self.scrolled {
            let reach = match *id {
                0 => self.whole,
                id => reach_of(&self.layout, tree.find(id)),
            };
            *gone = (*gone).clamp(0, reach);
        }
        let canvases = tree.nodes.iter().filter(|n| n.kind == Kind::Canvas);
        let mut pictures = Vec::new();
        for n in canvases {
            let old = self
                .pictures
                .iter()
                .position(|p| p.0 == n.id && p.1 == n.text);
            match old {
                Some(at) => pictures.push(self.pictures.swap_remove(at)),
                None => pictures.push((n.id, n.text.clone(), canvas::draw(&n.text, k))),
            }
        }
        self.pictures = pictures;
        if self
            .focus
            .is_some_and(|id| self.host.tree.find(id).is_none())
        {
            self.focus = None;
        }
        if self
            .open
            .is_some_and(|o| self.host.tree.find(o.0).is_none())
        {
            self.open = None;
        }
        self.stale = true;
        self.tell_sizes();
    }

    fn tell_sizes(&mut self) {
        let k = self.size.2;
        let wants = |i: &usize| {
            let n = &self.host.tree.nodes[*i];
            n.callback(event::SIZE).is_some()
        };
        let now: Vec<(i32, i32, i32)> = self
            .order
            .iter()
            .filter(|i| wants(i))
            .map(|&i| {
                let r = self.layout.rects[i];
                (self.host.tree.nodes[i].id, r.w / k, r.h / k)
            })
            .collect();
        let before = core::mem::replace(&mut self.told, now.clone());
        for size in now {
            if !before.contains(&size) {
                self.tell_text(size.0, event::SIZE, &format!("{} {}", size.1, size.2));
            }
        }
    }

    fn palette_scene<'a>(
        &'a self,
        p: &'a Palette,
        pictures: &'a [(i32, &'a Picture)],
    ) -> Scene<'a> {
        let dragged = match self.grab {
            Some(Grab::Lift { id, away: true, .. }) => Some((id, self.pointer.0, self.pointer.1)),
            _ => None,
        };
        let pressed = match self.grab {
            Some(Grab::Press(id) | Grab::Slide(id)) => Some(id),
            _ => None,
        };
        Scene {
            tree: &self.host.tree,
            layout: &self.layout,
            p,
            k: self.size.2,
            hover: self.hover,
            pressed,
            focus: self.focus,
            by_keys: self.by_keys,
            caret: self.caret,
            edits: &self.edits,
            scrolled: &self.scrolled,
            pictures,
            link: self.link,
            open: self.open,
            menu: self.menu.as_ref(),
            tip: self.tip.as_ref(),
            dragged,
        }
    }

    /// How far what the app waits for from the web has come, in hundredths; 0 when it
    /// waits for nothing.
    pub fn loading(&self) -> u8 {
        self.host.loading()
    }

    /// The line across the top of the page while it is on its way.
    fn draw_loading(&self, c: &mut Canvas<'_>, p: &Palette) {
        let done = i32::from(self.host.loading());
        if done == 0 {
            return;
        }
        let k = self.size.2;
        let page = self
            .host
            .tree
            .nodes
            .iter()
            .position(|n| n.kind == Kind::Web);
        let at = page.and_then(|i| self.layout.rects.get(i));
        let (x, y, w) = at.map_or((0, 0, c.width()), |r| (r.x, r.y, r.w));
        c.fill_rect(Rect::new(x, y, w * done / 100, 3 * k), p.signal);
    }

    /// Draws the whole window. What it stands on is there already.
    pub fn draw(&mut self, c: &mut Canvas<'_>, p: &Palette) {
        let pictures: Vec<(i32, &Picture)> = self.pictures.iter().map(|x| (x.0, &x.2)).collect();
        let scene = self.palette_scene(p, &pictures);
        scene.draw(c);
        let (w, h, k) = self.size;
        if self.whole > 0 {
            let gone = self.scrolled.iter().find(|s| s.0 == 0).map_or(0, |s| s.1);
            scene.bar(c, Rect::new(0, 0, w, h), self.whole, gone, p.text);
        }
        self.draw_loading(c, p);
        if let Some(why) = &self.stopped {
            self.draw_stopped(c, p, why, k);
        }
        self.stale = false;
    }

    /// The app is gone, and says so over its last picture.
    fn draw_stopped(&self, c: &mut Canvas<'_>, p: &Palette, why: &str, k: i32) {
        let (w, h) = (c.width(), c.height());
        c.fill_round_rect(Rect::new(0, 0, w, h), 0, p.surface, 215);
        let (title, line) = style_of(Look::Strong, k);
        let (body, _) = style_of(Look::Normal, k);
        let head = format!("{} har stoppet", self.name);
        for (text, style, y, ink) in [
            (head.as_str(), title, h / 2 - line / 2, p.text),
            (why, body, h / 2 + line / 2, p.text_muted),
        ] {
            let x = (w - crate::layout::width_of(text, &style)) / 2;
            crate::layout::write(c, text, (x.max(12 * k), y), &style, ink);
        }
    }

    /// The middle of the button with this text, for whoever drives the app from outside.
    /// What the app shows, in words.
    pub fn describe(&self) -> Vec<crate::a11y::Element> {
        crate::a11y::describe(&self.host.tree)
    }

    pub fn button_centre(&self, text: &str) -> Option<(i32, i32)> {
        let nodes = &self.host.tree.nodes;
        // The last one: a side bar that names the same folder comes first.
        let at = nodes
            .iter()
            .rposition(|n| n.kind == Kind::Button && n.text == text)?;
        let r = self.layout.rects.get(at)?;
        Some((r.x + r.w / 2, r.y + r.h / 2))
    }

    /// The middle of switch number `n`, counted from the first.
    pub fn switch_centre(&self, n: usize) -> Option<(i32, i32)> {
        let nodes = self.host.tree.nodes.iter().enumerate();
        let (at, _) = nodes.filter(|(_, n)| n.kind == Kind::Switch).nth(n)?;
        let r = self.layout.rects.get(at)?;
        Some((r.x + r.w / 2, r.y + r.h / 2))
    }

    /// The middle of the first area for text of several lines.
    pub fn area_centre(&self) -> Option<(i32, i32)> {
        let nodes = &self.host.tree.nodes;
        let at = nodes.iter().position(|n| n.kind == Kind::TextArea)?;
        let r = self.layout.rects.get(at)?;
        Some((r.x + r.w / 2, r.y + r.h / 2))
    }

    /// The middle of the last field of one line.
    pub fn field_centre(&self) -> Option<(i32, i32)> {
        let nodes = &self.host.tree.nodes;
        let at = nodes.iter().rposition(|n| n.kind == Kind::Field)?;
        let r = self.layout.rects.get(at)?;
        Some((r.x + r.w / 2, r.y + r.h / 2))
    }

    fn focused(&self) -> Option<usize> {
        self.host.tree.find(self.focus?)
    }

    /// The topmost node at a point for which `wanted` holds.
    fn at(&self, x: i32, y: i32, wanted: impl Fn(usize) -> bool) -> Option<usize> {
        let mut found = self.order.iter().rev().copied();
        found.find(|&i| {
            inside(self.layout.rects[i], x, y) && inside(self.layout.clips[i], x, y) && wanted(i)
        })
    }

    /// The button of a list line at a point anywhere along its row: the sign before
    /// the name and the cells after it are the same line.
    fn line_around(&self, x: i32, y: i32) -> Option<usize> {
        let nodes = &self.host.tree.nodes;
        self.order.iter().rev().find_map(|&i| {
            let here = inside(self.layout.rects[i], x, y) && inside(self.layout.clips[i], x, y);
            let mut children = nodes[i].children.iter();
            here.then(|| children.find(|&&c| self.layout.lines[c].is_some()))
                .flatten()
                .copied()
        })
    }

    fn id(&self, i: usize) -> i32 {
        self.host.tree.nodes[i].id
    }

    pub fn input(&mut self, input: Input) {
        if self.stopped.is_some() {
            return;
        }
        match input {
            Input::Pointer { kind, x, y } => self.pointer(kind, x, y),
            Input::Scroll { x, y, dy } => self.wheel(x, y, dy),
            Input::Key(key, mods) => self.key(key, mods),
        }
        self.settle();
    }

    fn pointer(&mut self, kind: PointerKind, x: i32, y: i32) {
        self.pointer = (x, y);
        match kind {
            PointerKind::Move => {
                self.look_at(x, y);
                self.drag(x, y);
            }
            PointerKind::Leave => self.look_at(-1, -1),
            PointerKind::Right => {
                if self.menu.take().is_some() {
                    self.stale = true;
                    return;
                }
                let wanted = |i: usize| {
                    self.host.tree.nodes[i]
                        .callback(event::RIGHT_CLICK)
                        .is_some()
                };
                if let Some(i) = self.at(x, y, wanted) {
                    self.tell(self.id(i), event::RIGHT_CLICK, 0);
                } else if let Some(i) = self.canvas_at(x, y) {
                    self.canvas_event(self.id(i), event::POINTER_DOWN, x, y, 2);
                }
            }
            PointerKind::Down => {
                self.look_at(x, y);
                self.down(x, y);
            }
            PointerKind::Up => self.up(x, y),
        }
    }

    /// Notes what the pointer is over.
    fn look_at(&mut self, x: i32, y: i32) {
        if let Some(menu) = &mut self.menu {
            if let Some(row) = menu.row_at((x, y), self.size)
                && menu.on != row
                && menu.choices[row].1
            {
                menu.on = row;
                self.stale = true;
            }
            return;
        }
        if self.open.is_some() {
            if let Some(row) = self.choice_at(x, y)
                && let Some(open) = &mut self.open
                && open.1 != row
            {
                open.1 = row;
                self.stale = true;
            }
            return;
        }
        let page = self.at(x, y, |i| self.host.tree.nodes[i].page.is_some());
        let over = page.and_then(|i| Some((self.id(i), self.on_page(i, x, y)?)));
        let id = over.as_ref().map(|o| o.0);
        if let Some(before) = self.pointed.filter(|before| Some(*before) != id) {
            let left = self.host.tree.find(before).and_then(|i| self.page_at(i));
            if let Some((page, width)) = left {
                self.stale |= page.point(width, None, self.host.now_ms());
                self.hear_script(before, &page);
            }
        }
        self.pointed = id;
        if let Some((id, (page, width, at))) = over {
            self.stale |= page.point(width, Some(at), self.host.now_ms());
            if page.is_live() {
                self.hear_script(id, &page);
            }
        }
        let interesting = |i: usize| {
            let n = &self.host.tree.nodes[i];
            n.takes_press() || n.is_choosable() || n.callback(event::HOVER).is_some()
        };
        let now = self.at(x, y, interesting);
        let now = now.or_else(|| self.line_around(x, y)).map(|i| self.id(i));
        if now != self.hover {
            let before = core::mem::replace(&mut self.hover, now);
            self.stale = true;
            if let Some(id) = before {
                self.tell(id, event::HOVER, 0);
                self.settle();
            }
            if let Some(id) = now {
                self.tell(id, event::HOVER, 1);
            }
        }
    }

    fn canvas_at(&self, x: i32, y: i32) -> Option<usize> {
        self.at(x, y, |i| {
            let n = &self.host.tree.nodes[i];
            let events = event::POINTER_DOWN..=event::SCROLL;
            // A picture hears the pointer as a canvas does: it is how one is chosen.
            matches!(n.kind, Kind::Canvas | Kind::Image)
                && events.into_iter().any(|e| n.callback(e).is_some())
        })
    }

    /// Where a point of the window is on a canvas, in its own units.
    fn canvas_event(&mut self, id: i32, what: i32, x: i32, y: i32, button: i32) {
        if let Some(i) = self.host.tree.find(id) {
            let (r, k) = (self.layout.rects[i], self.size.2);
            let (x, y) = ((x - r.x).div_euclid(k), (y - r.y).div_euclid(k));
            self.tell_text(id, what, &format!("{x} {y} {button}"));
        }
    }

    fn down(&mut self, x: i32, y: i32) {
        self.by_keys = false;
        self.stale = true;
        self.tip = None;
        if let Some(menu) = &mut self.menu
            && let Some(steps) = menu.bar_at((x, y), self.size)
        {
            // The bar turns the list, and takes nothing from it.
            menu.turn(steps, self.size.1, self.size.2);
            return;
        }
        if let Some(menu) = self.menu.take() {
            let (w, h, k) = self.size;
            let r = menu.frame(w, h, k);
            let over = x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h;
            match menu.row_at((x, y), self.size) {
                Some(row) if menu.choices[row].1 => self.take_choice(&menu, row),
                _ if over => self.menu = Some(menu),
                // A press beside it only closes it.
                _ => {}
            }
            return;
        }
        if let Some((id, _)) = self.open {
            let choice = self.choice_at(x, y);
            self.open = None;
            if let Some(row) = choice {
                self.choose(id, row);
            }
            return;
        }
        if let Some((id, reach, gone, r)) = self.bar_at(x, y) {
            let bar = bar_of(r, reach, gone, self.size.2);
            let mut start = gone;
            if y < bar.y || y >= bar.y + bar.h {
                // Beside it: the bar comes to the pointer.
                let track = (r.h - bar.h).max(1);
                let to = i64::from(y - r.y - bar.h / 2) * i64::from(reach) / i64::from(track);
                start = to.clamp(0, i64::from(reach)) as i32;
                self.scroll_to(id, start);
            }
            self.grab = Some(Grab::Bar { id, y, gone: start });
            return;
        }
        let takes = |i: usize| {
            let n = &self.host.tree.nodes[i];
            n.takes_press() || n.has(prop::DRAGS)
        };
        let found = self.at(x, y, takes);
        let Some(i) = found.or_else(|| self.line_around(x, y)) else {
            if let Some(i) = self.canvas_at(x, y) {
                let id = self.id(i);
                self.focus = Some(id);
                self.grab = Some(Grab::Canvas(id));
                self.canvas_event(id, event::POINTER_DOWN, x, y, 1);
            } else {
                self.focus = None;
            }
            return;
        };
        let n = &self.host.tree.nodes[i];
        if n.kind == Kind::Web {
            let id = n.id;
            self.focus = Some(id);
            let on = self.on_page(i, x, y);
            let bar = on.and_then(|(page, width, at)| page.bar_at(width, at));
            if let Some((bar, gone)) = bar {
                let at = (x, y);
                self.grab = Some(Grab::PageBar { id, bar, at, gone });
                return;
            }
            let slider = self.on_page(i, x, y).and_then(|(page, width, on)| {
                let at = page.slider_at(width, on)?;
                page.slide(width, at, on.0, self.host.now_ms());
                Some((page, at))
            });
            if let Some((page, at)) = slider {
                self.grab = Some(Grab::PageSlide(id, at));
                self.hear_script(id, &page);
                self.stale = true;
                return;
            }
            let n = &self.host.tree.nodes[i];
            if n.page.as_ref().is_some_and(|p| p.is_pressed_by_point()) {
                self.grab = Some(Grab::Page(id, x, y));
            } else if let Some(on) = self.link_at(i, x, y) {
                self.link = Some((id, on));
                self.grab = Some(Grab::Link(id, on));
            } else if let Some((page, _)) = self.page_at(i) {
                page.blur();
                self.link = None;
                self.stale = true;
            }
            return;
        }
        let id = n.id;
        let lifts = n.has(prop::DRAGS);
        let kind = n.kind;
        // The first press in an address or search field marks all of it, so that what is
        // then written takes its place.
        if kind == Kind::Field && self.focus != Some(id) && paint::field_lead(&n.hint).0 > 0 {
            let end = n.text.len();
            self.focus = Some(id);
            self.caret = true;
            let edit = self.edit(id);
            edit.put(0, false);
            edit.put(end, true);
            self.grab = None;
            self.show_edit(id);
            return;
        }
        self.focus = n.takes_focus().then_some(id);
        self.grab = Some(match kind {
            _ if lifts => Grab::Lift {
                id,
                x,
                y,
                away: false,
            },
            Kind::Slider => Grab::Slide(id),
            Kind::Field | Kind::TextArea => Grab::Mark(id),
            _ => Grab::Press(id),
        });
        match kind {
            Kind::Slider => self.slide(id, x),
            Kind::Field | Kind::TextArea => {
                let at = self.letter_at(i, x, y);
                self.edit(id).put(at, false);
                self.caret = true;
            }
            _ => {}
        }
    }

    fn drag(&mut self, x: i32, y: i32) {
        match self.grab {
            Some(Grab::Slide(id)) => self.slide(id, x),
            Some(Grab::Mark(id)) => {
                if let Some(i) = self.host.tree.find(id) {
                    let at = self.letter_at(i, x, y);
                    if self.edit(id).caret != at {
                        self.edit(id).put(at, true);
                        self.show_edit(id);
                        self.stale = true;
                    }
                }
            }
            Some(Grab::PageBar { id, bar, at, gone }) => {
                let page = self.host.tree.find(id).and_then(|i| self.page_at(i));
                if let Some((page, width)) = page {
                    let by = if bar.1 == 0 { x - at.0 } else { y - at.1 };
                    page.draw_bar(width, bar, gone, by / self.size.2);
                    self.hear_script(id, &page);
                    self.stale = true;
                }
            }
            Some(Grab::PageSlide(id, at)) => {
                let found = self.host.tree.find(id);
                if let Some((page, width, on)) = found.and_then(|i| self.on_page(i, x, y)) {
                    page.slide(width, at, on.0, self.host.now_ms());
                    self.hear_script(id, &page);
                    self.stale = true;
                }
            }
            Some(Grab::Bar { id, y: from, gone }) => {
                if let Some((reach, r)) = self.reach(id) {
                    let bar = bar_of(r, reach, gone, self.size.2);
                    let track = (r.h - 8 * self.size.2 - bar.h).max(1);
                    let by = i64::from(y - from) * i64::from(reach) / i64::from(track);
                    let to = (i64::from(gone) + by).clamp(0, i64::from(reach));
                    self.scroll_to(id, to as i32);
                }
            }
            Some(Grab::Lift {
                id,
                x: x0,
                y: y0,
                away,
            }) => {
                let far = (x - x0).abs().max((y - y0).abs()) >= DRAG_AFTER * self.size.2;
                if away || far {
                    let away = true;
                    self.grab = Some(Grab::Lift {
                        id,
                        x: x0,
                        y: y0,
                        away,
                    });
                    self.stale = true;
                }
            }
            Some(Grab::Canvas(id)) => self.canvas_event(id, event::POINTER_MOVE, x, y, 1),
            Some(Grab::Press(_) | Grab::Link(..) | Grab::Page(..)) => {}
            None => {
                if let Some(i) = self.canvas_at(x, y) {
                    self.canvas_event(self.id(i), event::POINTER_MOVE, x, y, 0);
                }
            }
        }
    }

    fn up(&mut self, x: i32, y: i32) {
        self.stale |= self.grab.is_some();
        match self.grab.take() {
            Some(
                Grab::Press(id)
                | Grab::Lift {
                    id, away: false, ..
                },
            ) => {
                let there = self.host.tree.find(id);
                if there.is_some_and(|i| {
                    inside(self.layout.rects[i], x, y) || self.line_around(x, y) == Some(i)
                }) {
                    self.press(id);
                }
            }
            Some(Grab::PageSlide(id, at)) => {
                let page = self.host.tree.find(id).and_then(|i| self.page_at(i));
                if let Some((page, _)) = page {
                    page.slid(at, self.host.now_ms());
                    self.hear_script(id, &page);
                }
            }
            Some(Grab::Page(id, from, at)) => {
                let near = 6 * self.size.2;
                if (x - from).abs() <= near && (y - at).abs() <= near {
                    self.press_page(id, x, y);
                }
            }
            Some(Grab::Link(id, on)) => {
                let there = self.host.tree.find(id);
                if there.and_then(|i| self.link_at(i, x, y)) == Some(on) {
                    self.follow(id, on);
                }
            }
            Some(Grab::Lift { id, .. }) => {
                let Some(from) = self.host.tree.find(id) else {
                    return;
                };
                let carried = self.host.tree.nodes[from].number(prop::DRAGS, 0);
                let takes = |i: usize| self.host.tree.nodes[i].callback(event::DROP).is_some();
                if let Some(i) = self.at(x, y, takes) {
                    self.tell(self.id(i), event::DROP, carried);
                }
            }
            Some(Grab::Canvas(id)) => self.canvas_event(id, event::POINTER_UP, x, y, 1),
            _ => {}
        }
    }

    fn press(&mut self, id: i32) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let n = &self.host.tree.nodes[i];
        if n.kind == Kind::Picker {
            let chosen = usize::try_from(n.number(prop::NUMBER, 0)).unwrap_or(0);
            self.open = Some((id, chosen));
            self.stale = true;
        } else {
            let back = matches!(n.text.as_str(), "tegn:tilbake" | "tegn:frem");
            // A tab, and what is under one that is closed, is as it was when left.
            let tab = n.text.starts_with("fane:") || n.text.starts_with("lukkfane:");
            self.returning = back || tab;
            self.host.waking = self.returning;
            if n.text == "tegn:stopp" {
                self.host.stop_loading();
            }
            self.tell(id, event::PRESS, 0);
        }
    }

    fn choose(&mut self, id: i32, row: usize) {
        self.stale = true;
        self.tell(id, event::NUMBER, row as i32);
    }

    /// Which choice of the open picker is at a point.
    fn choice_at(&self, x: i32, y: i32) -> Option<usize> {
        let i = self.host.tree.find(self.open?.0)?;
        let (_, h, k) = self.size;
        let count = self.host.tree.nodes[i].children.len();
        let r = list_of(self.layout.rects[i], count, h, k);
        if !inside(r, x, y) {
            return None;
        }
        let row = usize::try_from((y - r.y - 4 * k).div_euclid(CHOICE_H * k)).ok()?;
        (row < count).then_some(row)
    }

    fn slide(&mut self, id: i32, x: i32) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let (value, from, to) = range(&self.host.tree.nodes[i]);
        let (r, side) = (self.layout.rects[i], 20 * self.size.2);
        let room = i64::from((r.w - side).max(1));
        let gone = i64::from(x - r.x - side / 2).clamp(0, room);
        let span = i64::from(to) - i64::from(from);
        let new = (i64::from(from) + (gone * span + room / 2) / room) as i32;
        self.set_number(id, value, new);
    }

    /// Shows the new number at once; the app says what it became.
    fn set_number(&mut self, id: i32, before: i32, new: i32) {
        if new != before {
            self.host.tree.set_prop(id, prop::NUMBER, new);
            self.stale = true;
            self.tell(id, event::NUMBER, new);
        }
    }

    /// The scrolling area at a point and how far it can go; the window itself has id 0.
    fn area_at(&self, x: i32, y: i32) -> Option<(i32, i32, i32, Rect)> {
        let scrolls = |i: usize| reach_of(&self.layout, Some(i)) > 0;
        let id = match self.at(x, y, scrolls) {
            Some(i) => self.id(i),
            None => 0,
        };
        let (reach, r) = self.reach(id)?;
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        Some((id, reach, gone, r))
    }

    fn reach(&self, id: i32) -> Option<(i32, Rect)> {
        let (w, h, _) = self.size;
        let (reach, r) = match id {
            0 => (self.whole, Rect::new(0, 0, w, h)),
            id => {
                let i = self.host.tree.find(id)?;
                (reach_of(&self.layout, Some(i)), *self.layout.rects.get(i)?)
            }
        };
        (reach > 0).then_some((reach, r))
    }

    fn bar_at(&self, x: i32, y: i32) -> Option<(i32, i32, i32, Rect)> {
        let beside = |a: &(i32, i32, i32, Rect)| x >= a.3.x + a.3.w - paint::BAR_W * self.size.2;
        self.area_at(x, y).filter(beside)
    }

    fn scroll_to(&mut self, id: i32, to: i32) {
        let Some((reach, _)) = self.reach(id) else {
            return;
        };
        let to = to.clamp(0, reach);
        match self.scrolled.iter_mut().find(|s| s.0 == id) {
            Some(s) if s.1 == to => return,
            Some(s) => s.1 = to,
            None => self.scrolled.push((id, to)),
        }
        self.arrange();
    }

    fn wheel(&mut self, x: i32, y: i32, dy: i32) {
        if let Some(menu) = &mut self.menu {
            let (w, h, k) = self.size;
            let r = menu.frame(w, h, k);
            if x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h {
                let rows = dy / (paint::CHOICE_H * k);
                let steps = if rows == 0 { dy.signum() } else { rows };
                menu.turn(steps as isize, h, k);
            } else {
                // The page under it may not move away from under its list.
                self.menu = None;
            }
            self.stale = true;
            return;
        }
        if let Some(i) = self.canvas_at(x, y)
            && self.callback(self.id(i), event::SCROLL).is_some()
        {
            let line = format!("0 {}", dy / self.size.2);
            self.tell_text(self.id(i), event::SCROLL, &line);
        } else if self.wheel_in_page(x, y, dy) {
            self.stale = true;
        } else if let Some((id, _, gone, _)) = self.area_at(x, y) {
            self.scroll_to(id, gone + dy);
        }
    }

    /// Turns the wheel over an area of a web page, which scrolls before its page does.
    fn wheel_in_page(&mut self, x: i32, y: i32, dy: i32) -> bool {
        let mut pages = self.host.tree.nodes.iter();
        let Some(i) = pages.position(|n| n.kind == Kind::Web) else {
            return false;
        };
        let k = self.size.2;
        self.on_page(i, x, y)
            .is_some_and(|(page, width, at)| page.wheel(width, at, dy / k))
    }

    /// The page at a point of the window, how wide it is laid out, and where on it that is.
    fn on_page(&self, i: usize, x: i32, y: i32) -> Option<OnPage> {
        let (page, width) = self.page_at(i)?;
        let (r, k, id) = (self.layout.rects[i], self.size.2, self.id(i));
        if x < r.x || y < r.y || x >= r.x + r.w || y >= r.y + r.h {
            return None;
        }
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let at = ((x - r.x).div_euclid(k), (y - r.y + gone).div_euclid(k));
        Some((page, width, at))
    }

    /// Moves what scrolls around a node until the node is seen.
    fn reveal(&mut self, i: usize) {
        let r = self.layout.rects[i];
        let around = self.layout.reach.iter().filter(|a| a.1 > 0 && a.0 != i);
        let area = around
            .filter(|a| self.holds(a.0, i))
            .map(|a| a.0)
            .next_back();
        let id = area.map_or(0, |a| self.id(a));
        let Some((_, frame)) = self.reach(id) else {
            return;
        };
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let air = 8 * self.size.2;
        if r.y - air < frame.y {
            self.scroll_to(id, gone + r.y - air - frame.y);
        } else if r.y + r.h + air > frame.y + frame.h {
            self.scroll_to(id, gone + r.y + r.h + air - frame.y - frame.h);
        }
    }

    /// Whether `inner` is somewhere below `outer`.
    fn holds(&self, outer: usize, inner: usize) -> bool {
        let below = &self.host.tree.nodes[outer].children;
        below.iter().any(|&c| c == inner || self.holds(c, inner))
    }

    fn edit(&mut self, id: i32) -> &mut Edit {
        let at = match self.edits.iter().position(|e| e.id == id) {
            Some(at) => at,
            None => {
                self.edits.push(Edit::new(id));
                self.edits.len() - 1
            }
        };
        &mut self.edits[at]
    }

    /// The byte of the text in field `i` that is closest to a point.
    fn letter_at(&mut self, i: usize, x: i32, y: i32) -> usize {
        let id = self.id(i);
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let (r, k) = (self.layout.rects[i], self.size.2);
        let (style, line) = style_of(Look::Normal, k);
        let n = &self.host.tree.nodes[i];
        if n.kind == Kind::Field {
            let lead = paint::field_lead(&n.hint).0;
            let room = r.w - (2 * FIELD_PAD + lead) * k;
            let edit = self.edits.iter().find(|e| e.id == id);
            let edit = edit.filter(|_| self.focus == Some(id));
            if n.is_secret() {
                // Where it was pressed is found among the dots that are seen.
                let dots = crate::edit::veil(&n.text);
                let edit = edit.map(|e| e.veiled(&n.text));
                let pushed = paint::pushed(&dots, edit.as_ref(), &style, room);
                let from = r.x + (FIELD_PAD + lead) * k - pushed;
                let at = closest(&dots, (0, dots.len()), &style, x - from);
                return crate::edit::unveiled_at(&n.text, at);
            }
            let from = r.x + (FIELD_PAD + lead) * k - paint::pushed(&n.text, edit, &style, room);
            return closest(&n.text, (0, n.text.len()), &style, x - from);
        }
        let room = paint::area_room(r, k);
        let rows = rows(&n.text, &style, Some(room.w));
        let row = (y - room.y + gone).div_euclid(line).max(0) as usize;
        closest(&n.text, rows[row.min(rows.len() - 1)], &style, x - room.x)
    }

    /// Scrolls a text area so that the caret is seen.
    fn show_edit(&mut self, id: i32) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let n = &self.host.tree.nodes[i];
        if n.kind != Kind::TextArea {
            return;
        }
        let k = self.size.2;
        let room = paint::area_room(self.layout.rects[i], k);
        let (style, line) = style_of(Look::Normal, k);
        let rows = rows(&n.text, &style, Some(room.w));
        let caret = self
            .edits
            .iter()
            .find(|e| e.id == id)
            .map_or(0, |e| e.caret);
        let y = row_of(&rows, caret) as i32 * line;
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        if y < gone {
            self.scroll_to(id, y);
        } else if y + line > gone + room.h {
            self.scroll_to(id, y + line - room.h);
        }
    }

    fn key(&mut self, key: Key, mods: Mods) {
        self.caret = true;
        if self.tip.take().is_some() {
            self.stale = true;
        }
        if self.menu.is_some() {
            if !mods.ctrl && !mods.alt {
                self.key_in_menu(key);
                return;
            }
            // A command is for the browser, not for the list.
            self.menu = None;
        }
        if let Some((id, on)) = self.open {
            self.key_in_picker(id, on, key);
            return;
        }
        if self.browser_key(key, mods) || self.scroll_page(key, mods) {
            return;
        }
        // Writing with nothing chosen goes to the search field, where there is one.
        if self.focus.is_none()
            && matches!(key, Key::Char(_))
            && !mods.ctrl
            && !mods.alt
            && let Some(i) = self.signed_field()
            && self.host.tree.nodes[i].hint.starts_with("søk:")
        {
            self.focus = Some(self.id(i));
            self.stale = true;
        }
        let focused = self.focused();
        let kind = focused.map(|i| self.host.tree.nodes[i].kind);
        // Pasting into a field of a web page.
        if let Some(i) = focused.filter(|_| kind == Some(Kind::Web))
            && mods.ctrl
            && matches!(key, Key::Char('v' | 'V'))
            && let Some((page, width)) = self.page_at(i)
            && let Some(did) = page.paste(&self.clipboard)
        {
            let (id, r) = (self.id(i), self.layout.rects[i]);
            self.did(id, did);
            self.show_field(&page, width, id, r);
            return;
        }
        if let Some(i) = focused.filter(|_| kind == Some(Kind::Web))
            && !mods.ctrl
            && self.page_key(i, key, mods)
        {
            return;
        }
        // A terminal keeps Tab: it writes out a name there.
        if key == Key::Tab && self.terminal_canvas().is_none() {
            self.next_focus(mods.shift);
            return;
        }
        if let (Some(i), Some(Kind::Field | Kind::TextArea)) = (focused, kind) {
            if self.key_in_text(i, key, mods) {
                return;
            }
        } else if let (Some(i), Some(kind)) = (focused, kind) {
            let id = self.id(i);
            // After a click, Enter is for the shortcut again; a list is opened all the same.
            let pressing = matches!(key, Key::Enter | Key::Char(' '))
                && (self.by_keys || kind == Kind::Picker);
            match kind {
                Kind::Canvas => {
                    if self.canvas_key(id, key, mods) {
                        return;
                    }
                }
                Kind::Slider => {
                    let (value, from, to) = range(&self.host.tree.nodes[i]);
                    let step = ((i64::from(to) - i64::from(from)) / 100).max(1) as i32;
                    let new = match key {
                        Key::Left | Key::Down => value.saturating_sub(step),
                        Key::Right | Key::Up => value.saturating_add(step),
                        Key::Home => from,
                        Key::End => to,
                        _ => return self.shortcut(key, mods),
                    };
                    self.set_number(id, value, new.clamp(from, to));
                    return;
                }
                Kind::Image if pressing && self.host.tree.nodes[i].is_choosable() => {
                    let r = self.layout.rects[i];
                    let (x, y) = (r.x + r.w / 2, r.y + r.h / 2);
                    return self.canvas_event(id, event::POINTER_DOWN, x, y, 1);
                }
                _ if pressing => return self.press(id),
                _ => {}
            }
        }
        // A terminal drawn on a canvas has the keyboard from the start.
        if let Some(id) = self.terminal_canvas()
            && self.canvas_key(id, key, mods)
        {
            return;
        }
        if let Some(i) = self.page_for(key, mods) {
            // At the end of what is there, as after a click below the last line.
            self.focus = Some(self.id(i));
            self.by_keys = false;
            self.stale = true;
            let end = Mods {
                shift: false,
                ctrl: true,
                alt: false,
            };
            self.key_in_text(i, Key::End, end);
            self.key_in_text(i, key, mods);
            self.reveal(i);
            return;
        }
        self.shortcut(key, mods);
    }

    /// The one canvas of an app with a shell, which takes the keys when nothing else
    /// has been chosen.
    fn terminal_canvas(&self) -> Option<i32> {
        if !self.host.has_shell() || self.focus.is_some() {
            return None;
        }
        let nodes = &self.host.tree.nodes;
        let mut all = nodes.iter().filter(|n| n.kind == Kind::Canvas);
        let one = all.next().filter(|n| n.callback(event::KEY_DOWN).is_some());
        one.filter(|_| all.next().is_none()).map(|n| n.id)
    }

    /// The field of many lines a key of writing is meant for when none has been chosen: the only
    /// one there is, in an app that has no keys of its own. So a user can write as soon
    /// as the window is there, and after a button has been clicked.
    /// The keys a browser has: Ctrl+L to the address, Ctrl+R to load again, Alt and an
    /// arrow back and forth. An app has them when it has what they press.
    fn browser_key(&mut self, key: Key, mods: Mods) -> bool {
        let label = match key {
            Key::Left if mods.alt => "tegn:tilbake",
            Key::Right if mods.alt => "tegn:frem",
            Key::Char('r') if mods.ctrl => "tegn:oppdater",
            Key::Char('t') if mods.ctrl => "tegn:pluss",
            Key::Char('w') if mods.ctrl => return self.press_tab(|at, _| at, "lukkfane:"),
            Key::PageUp if mods.ctrl => {
                return self.press_tab(|at, all| (at + all - 1) % all, "fane:");
            }
            Key::PageDown if mods.ctrl => {
                return self.press_tab(|at, all| (at + 1) % all, "fane:");
            }
            Key::Tab if mods.ctrl && mods.shift => {
                return self.press_tab(|at, all| (at + all - 1) % all, "fane:");
            }
            Key::Tab if mods.ctrl => return self.press_tab(|at, all| (at + 1) % all, "fane:"),
            Key::Escape if self.host.loading() > 0 => "tegn:stopp",
            Key::Char('l') if mods.ctrl => {
                let Some(i) = self.signed_field() else {
                    return false;
                };
                let (id, end) = (self.id(i), self.host.tree.nodes[i].text.len());
                self.focus = Some(id);
                self.by_keys = false;
                self.stale = true;
                let edit = self.edit(id);
                edit.put(0, false);
                edit.put(end, true);
                return true;
            }
            _ => return false,
        };
        let button = self
            .host
            .tree
            .nodes
            .iter()
            .find(|n| n.kind == Kind::Button && n.text == label && !n.is_off());
        let Some(id) = button.map(|n| n.id) else {
            return false;
        };
        self.press(id);
        true
    }

    /// Presses the button that begins with `what` of the tab `which` finds from the one
    /// that is shown and how many there are.
    fn press_tab(&mut self, which: impl Fn(usize, usize) -> usize, what: &str) -> bool {
        let of = |what: &str| -> Vec<i32> {
            let nodes = self.host.tree.nodes.iter();
            let all = nodes.filter(|n| n.kind == Kind::Button && n.text.starts_with(what));
            all.map(|n| n.id).collect()
        };
        let tabs = self.host.tree.nodes.iter();
        let mut tabs = tabs.filter(|n| n.text.starts_with("fane:"));
        let Some(shown) = tabs.position(|n| n.text.starts_with("fane:*")) else {
            return false;
        };
        let all = of(what);
        match all.get(which(shown, all.len().max(1))) {
            Some(&id) => self.press(id),
            None => return false,
        }
        true
    }

    /// In a browser the keys that scroll do so also after a button has been pressed
    /// with the pointer, and on the start page.
    fn scroll_page(&mut self, key: Key, mods: Mods) -> bool {
        let scrolls = matches!(
            key,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End
        ) || key == Key::Char(' ');
        let nodes = &self.host.tree.nodes;
        let at_a_button = self
            .focused()
            .is_none_or(|i| nodes[i].kind == Kind::Button && !self.by_keys);
        if !scrolls || mods.ctrl || mods.alt || !at_a_button || self.signed_field().is_none() {
            return false;
        }
        if let Some(i) = nodes.iter().position(|n| n.kind == Kind::Web) {
            self.focus = Some(self.id(i));
            self.by_keys = false;
            return self.page_key(i, key, mods);
        }
        let area = nodes.iter().position(|n| n.kind == Kind::Scroll);
        let Some(id) = area.map(|i| self.id(i)) else {
            return false;
        };
        let Some((_, frame)) = self.reach(id) else {
            return false;
        };
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let (step, page) = (40 * self.size.2, frame.h - 40 * self.size.2);
        let to = match key {
            Key::Up => gone - step,
            Key::Down => gone + step,
            Key::PageUp => gone - page,
            Key::Home => 0,
            Key::End => i32::MAX,
            _ => gone + page,
        };
        self.scroll_to(id, to);
        self.stale = true;
        true
    }

    /// The field that has a sign in it: an address or a search.
    fn signed_field(&self) -> Option<usize> {
        let nodes = &self.host.tree.nodes;
        let signed =
            |i: &usize| nodes[*i].kind == Kind::Field && paint::field_lead(&nodes[*i].hint).0 > 0;
        self.order.iter().copied().find(signed)
    }

    fn page_for(&self, key: Key, mods: Mods) -> Option<usize> {
        let for_text = match key {
            // Select all and paste are about the text; other Ctrl keys are not.
            Key::Char(c) => !mods.ctrl || matches!(c, 'a' | 'v' | 'y' | 'z'),
            Key::Enter
            | Key::Backspace
            | Key::Delete
            | Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::Home
            | Key::End => true,
            _ => false,
        };
        if !for_text || mods.alt || self.by_keys {
            return None;
        }
        let nodes = &self.host.tree.nodes;
        // What a field of one line does not use is not meant for the text beside it.
        let in_field = self.focused().is_some_and(|i| nodes[i].kind == Kind::Field);
        // An app with letters of its own gets them. A button that Enter presses does
        // not count: in the text, Enter is a new line.
        let letters = nodes.iter().any(|n| {
            n.all(prop::SHORTCUT)
                .any(|code| code != 10 && !(8592..=8595).contains(&code))
        });
        if in_field || letters {
            return None;
        }
        let mut areas = self
            .order
            .iter()
            .copied()
            .filter(|&i| nodes[i].kind == Kind::TextArea);
        if let Some(area) = areas.next() {
            return areas.next().is_none().then_some(area);
        }
        // A browser that shows no page: what is written is an address or a search.
        if let Some(field) = self.signed_field()
            && matches!(key, Key::Char(_))
            && nodes.iter().all(|n| n.kind != Kind::Web)
        {
            return Some(field);
        }
        // A terminal: what is written goes to its line, also after a button. Only
        // letters; Enter is for the button that runs the line.
        if !self.host.has_shell() || !matches!(key, Key::Char(_)) {
            return None;
        }
        let mut fields = self
            .order
            .iter()
            .copied()
            .filter(|&i| nodes[i].kind == Kind::Field);
        fields.next().filter(|_| fields.next().is_none())
    }

    fn key_in_picker(&mut self, id: i32, on: usize, key: Key) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let last = self.host.tree.nodes[i].children.len().saturating_sub(1);
        self.stale = true;
        match key {
            Key::Up => self.open = Some((id, on.saturating_sub(1))),
            Key::Down => self.open = Some((id, (on + 1).min(last))),
            Key::Enter | Key::Char(' ') => {
                self.open = None;
                self.choose(id, on);
            }
            Key::Escape | Key::Tab => self.open = None,
            _ => {}
        }
    }

    /// `kode tegn modifikatorer`: the letter can be a space, or nothing.
    fn canvas_key(&mut self, id: i32, key: Key, mods: Mods) -> bool {
        let (code, letter) = code_of(key);
        let held = i32::from(mods.shift) + 2 * i32::from(mods.ctrl) + 4 * i32::from(mods.alt);
        let letter = letter.map(String::from).unwrap_or_default();
        let line = format!("{code} {letter} {held}");
        let down = self.tell_text(id, event::KEY_DOWN, &line);
        self.settle();
        // The keyboard only says when a key goes down.
        let up = self.tell_text(id, event::KEY_UP, &line);
        down || up
    }

    /// The first node with a shortcut for this key is pressed.
    fn shortcut(&mut self, key: Key, mods: Mods) {
        let (code, _) = code_of(key);
        // Enter, space and the arrows are for themselves; letters go with Ctrl. When the
        // user is not writing anywhere, a letter alone is enough.
        let free = matches!(code, 10 | 32 | 8592..=8595) || mods.ctrl || !self.is_writing();
        if code == 0 || !free {
            return;
        }
        let same = |n: i32| {
            let lower = |c: i32| {
                let c = u32::try_from(c).ok().and_then(char::from_u32)?;
                c.to_lowercase().next()
            };
            n == code || (n != 0 && lower(n) == lower(code))
        };
        let nodes = &self.host.tree.nodes;
        let find = |wanted: &dyn Fn(i32) -> bool| {
            let mut all = self.order.iter();
            all.find(|&&i| nodes[i].all(prop::SHORTCUT).any(wanted))
        };
        // Keys that mean the same on a keyboard, where nothing wants the key itself:
        // `=` as Enter, the point of the number pad as a comma, `c` as Escape.
        let like = match char::from_u32(code as u32) {
            Some('=') => 10,
            Some('.') => ',' as i32,
            Some('c' | 'C') => 27,
            _ => 0,
        };
        let hit = find(&same).or_else(|| find(&|n| like != 0 && n == like));
        if let Some(&i) = hit {
            // Enter in a field has done what the field was for: what is written next is
            // not meant for it.
            let field = self.focused().is_some_and(|f| nodes[f].kind == Kind::Field);
            // Where there is a text to go on in. A field that is all there is to
            // write in keeps what is typed next, as a terminal's line does.
            let page = nodes.iter().any(|n| n.kind == Kind::TextArea);
            if field && page && code == 10 {
                self.focus = None;
                self.by_keys = false;
                self.stale = true;
            }
            self.press(self.id(i));
        }
    }

    /// The width, links and height of the web page at node `i`.
    fn page_at(&self, i: usize) -> Option<(alloc::rc::Rc<crate::web::Page>, i32)> {
        let page = self.host.tree.nodes[i].page.clone()?;
        let width = paint::page_width(&page, self.layout.rects[i], self.size.2);
        Some((page, width))
    }

    /// When a new page has come the keyboard is its own, so that it can be scrolled at
    /// once and the address is not typed into by mistake. Not while something else than
    /// that page's address is being written.
    fn hand_to_page(&mut self, id: i32) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let address = &self.host.tree.nodes[i].address;
        let writing = self.focused().is_some_and(|f| {
            let n = &self.host.tree.nodes[f];
            n.kind == Kind::Field && !n.text.is_empty() && n.text != *address
        });
        if !writing {
            self.focus = Some(id);
            self.by_keys = false;
            self.stale = true;
        }
    }

    /// Remembers how far down the page in node `id` was before a new one takes its place.
    fn leave_page(&mut self, id: i32) {
        let Some(at) = self.shown.iter().position(|s| s.0 == id) else {
            return;
        };
        let address = self.shown.swap_remove(at).1;
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        self.left.retain(|l| l.0 != address);
        self.left.push((address, gone));
        if self.left.len() > PAGES_LEFT {
            self.left.remove(0);
        }
    }

    /// A page come back to with back or forward is read from where one was.
    fn go_to_where_one_was(&mut self, id: i32) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let address = self.host.tree.nodes[i].address.clone();
        if core::mem::take(&mut self.returning) {
            let gone = self.left.iter().find(|l| l.0 == address).map(|l| l.1);
            if let Some(gone) = gone {
                self.scroll_to(id, gone);
            }
        }
        self.shown.push((id, address));
    }

    /// A new page whose address ends in `#name` is read from that place.
    fn go_to_named_place(&mut self, id: i32) {
        let Some((page, width)) = self.host.tree.find(id).and_then(|i| self.page_at(i)) else {
            return;
        };
        if let Some(y) = page.name().and_then(|name| page.place(name, width)) {
            self.scroll_to(id, y * self.size.2);
        }
    }

    /// The link of a web page under a point of the window.
    fn link_at(&self, i: usize, x: i32, y: i32) -> Option<usize> {
        let (page, width) = self.page_at(i)?;
        let (r, k, id) = (self.layout.rects[i], self.size.2, self.id(i));
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let (x, y) = ((x - r.x).div_euclid(k), (y - r.y + gone).div_euclid(k));
        let stops = page.stops(width);
        // What is inside a label is pressed before the label itself.
        let under = |label: bool| {
            stops.iter().enumerate().position(|(on, l)| {
                l.0.contains(x, y)
                    && matches!(l.1, Stop::Label(_)) == label
                    && !page.is_covered(width, (x, y), on)
            })
        };
        under(false).or_else(|| under(true))
    }

    /// Tells the app that link `on` of the page in node `id` was followed.
    fn follow(&mut self, id: i32, on: usize) {
        let Some((page, width)) = self.host.tree.find(id).and_then(|i| self.page_at(i)) else {
            return;
        };
        let stops = page.stops(width);
        // A press on the name of a field is one on it: Tab goes on from the field.
        if let Some(&(_, Stop::Label(at))) = stops.get(on)
            && let Some(field) = stops.iter().position(|s| s.1 == Stop::Field(at))
        {
            self.link = Some((id, field));
        }
        if page.is_live()
            && let Some((rect, stop)) = stops.get(on)
            && !matches!(stop, Stop::Field(at) if page.is_written_in(*at))
        {
            // As a press in the middle of it.
            let at = (rect.x + rect.w / 2, rect.y + rect.h / 2);
            page.click(width, at, self.host.now_ms());
            return self.hear_script(id, &page);
        }
        let href = match stops.get(on) {
            Some((_, Stop::Link(href))) => href,
            Some(&(_, Stop::Field(at))) => return self.activate(id, at),
            Some(&(_, Stop::Label(at))) => {
                let did = page.press_label(at);
                return self.did(id, did);
            }
            None => return,
        };
        if href.starts_with('#') {
            page.aim_at(href);
        }
        if let Some(y) = page.place(href, width) {
            self.scroll_to(id, y * self.size.2);
            self.stale = true;
        } else if let Some(url) = page.lead(href) {
            self.returning = false;
            self.tell_text(id, event::LINK, &url);
        }
    }

    /// A press on the field at `at` of the page in node `id`: a choice opens its list,
    /// all else is done at once.
    fn activate(&mut self, id: i32, at: usize) {
        let Some(i) = self.host.tree.find(id) else {
            return;
        };
        let Some((page, _)) = self.page_at(i) else {
            return;
        };
        if page.is_live() && !page.is_written_in(at) {
            page.click_on(at, self.host.now_ms());
            return self.hear_script(id, &page);
        }
        let Some((choices, on)) = page.choices(at) else {
            // A choice with no list to show is left as it is.
            let did = page.press_label(at);
            return self.did(id, did);
        };
        let did = page.enter(at);
        self.did(id, did);
        // A field that has been turned away from is brought back before its list.
        let (_, h, k) = self.size;
        self.turn_to_field(id, at);
        let Some(field) = self.field_at(id, at) else {
            return;
        };
        let (style, _) = style_of(Look::Normal, k);
        let widths = choices
            .iter()
            .map(|c| crate::layout::width_of(&c.0, &style));
        let mut menu = Menu {
            node: id,
            at,
            field,
            widest: widths.max().unwrap_or(0),
            on,
            choices,
            first: 0,
        };
        menu.show_marked(h, k);
        self.menu = Some(menu);
        self.stale = true;
    }

    /// Turns the page in node `id` so that the field at `at` is seen.
    fn turn_to_field(&mut self, id: i32, at: usize) {
        let (Some(i), Some(field)) = (self.host.tree.find(id), self.field_at(id, at)) else {
            return;
        };
        let (r, k) = (self.layout.rects[i], self.size.2);
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let (top, foot) = (field.y - r.y, field.y - r.y + field.h);
        if top < 0 {
            self.scroll_to(id, gone + top - 8 * k);
        } else if foot > r.h {
            self.scroll_to(id, gone + foot - r.h + 8 * k);
        }
    }

    /// Where in the window the field at `at` of the page in node `id` stands.
    fn field_at(&self, id: i32, at: usize) -> Option<Rect> {
        let i = self.host.tree.find(id)?;
        let (page, width) = self.page_at(i)?;
        let stops = page.stops(width);
        let (place, _) = stops.iter().find(|s| s.1 == Stop::Field(at))?;
        let (r, k) = (self.layout.rects[i], self.size.2);
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let y = r.y - gone + place.y * k;
        Some(Rect::new(r.x + place.x * k, y, place.w * k, place.h * k))
    }

    /// Keeps an open list, and what is told of a field, at their fields when the page has
    /// been laid out anew.
    fn follow_menu(&mut self) {
        if let Some(mut tip) = self.tip.take()
            && let Some(field) = self.field_at(tip.node, tip.at)
        {
            tip.field = field;
            self.tip = Some(tip);
        }
        let Some((id, at)) = self.menu.as_ref().map(|m| (m.node, m.at)) else {
            return;
        };
        let field = self.field_at(id, at);
        let (_, h, k) = self.size;
        match (&mut self.menu, field) {
            (Some(menu), Some(field)) => {
                menu.field = field;
                menu.show_marked(h, k);
            }
            _ => self.menu = None,
        }
    }

    /// Takes the choice in `row` of a list that has been closed.
    fn take_choice(&mut self, menu: &Menu, row: usize) {
        let Some(i) = self.host.tree.find(menu.node) else {
            return;
        };
        if let Some((page, _)) = self.page_at(i) {
            let did = page.choose(menu.at, row);
            self.did(menu.node, did);
            page.wrote(menu.at, self.host.now_ms());
            self.hear_script(menu.node, &page);
        }
    }

    fn key_in_menu(&mut self, key: Key) {
        let (_, h, k) = self.size;
        let Some(menu) = &mut self.menu else {
            return;
        };
        self.stale = true;
        // Turned away from, the marked one is shown before anything is done with it.
        if matches!(key, Key::Enter | Key::Char(' ')) && !menu.is_marked_seen(h, k) {
            menu.show_marked(h, k);
            return;
        }
        let page = menu.rows(h, k).max(2) - 1;
        match key {
            Key::PageUp => (0..page).for_each(|_| menu.step(false)),
            Key::PageDown => (0..page).for_each(|_| menu.step(true)),
            Key::Up => menu.step(false),
            Key::Down => menu.step(true),
            Key::Home => {
                menu.on = 0;
                if !menu.choices[0].1 {
                    menu.step(true);
                }
            }
            Key::End => {
                menu.on = menu.choices.len() - 1;
                if !menu.choices[menu.on].1 {
                    menu.step(false);
                }
            }
            Key::Char(' ') | Key::Enter | Key::Tab => {
                if let Some(menu) = self.menu.take() {
                    self.take_choice(&menu, menu.on);
                }
                return;
            }
            Key::Char(c) => menu.seek(c),
            Key::Escape => {
                self.menu = None;
                return;
            }
            _ => {}
        }
        menu.show_marked(h, k);
    }

    /// Takes on what came of something done to a field of the page in node `id`.
    fn did(&mut self, id: i32, did: Did) {
        match did {
            Did::Nothing => {}
            Did::Changed => {
                // The page may be higher than before, and so scroll.
                self.arrange();
                self.stale = true;
            }
            Did::Tell(at, words) => {
                self.arrange();
                self.stale = true;
                self.turn_to_field(id, at);
                if let Some(field) = self.field_at(id, at) {
                    self.tip = Some(Tip {
                        node: id,
                        at,
                        field,
                        words,
                    });
                }
            }
            Did::Sent { url, body } => {
                self.returning = false;
                self.host.sending = body.map(|body| (url.clone(), body));
                self.tell_text(id, event::LINK, &url);
                // An app that did not ask for it at once never will: it must not go
                // with a later request.
                self.host.sending = None;
            }
        }
    }

    /// The keys of a web page that has the keyboard: scrolling, its links and Enter.
    fn page_key(&mut self, i: usize, key: Key, mods: Mods) -> bool {
        let Some((page, width)) = self.page_at(i) else {
            return false;
        };
        let (id, r, k) = (self.id(i), self.layout.rects[i], self.size.2);
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let on = self.link.filter(|l| l.0 == id).map(|l| l.1);
        let now = self.host.now_ms();
        if page.key_in_frame(key, now) {
            self.hear_script(id, &page);
            self.stale = true;
            return true;
        }
        if page.is_live() {
            let took = page.key_told(key, now);
            self.hear_script(id, &page);
            if took {
                return true;
            }
        }
        if let Some(did) = page.key(key) {
            if let Some(at) = page.writing() {
                page.wrote(at, now);
                self.hear_script(id, &page);
            }
            // A form that is sent leaves this page: there is nothing to scroll to.
            let stays = !matches!(did, Did::Sent { .. });
            self.did(id, did);
            if stays {
                self.show_field(&page, width, id, r);
            }
            return true;
        }
        let at_field = || {
            let stops = page.stops(width);
            match on.and_then(|on| stops.get(on)) {
                Some(&(_, Stop::Field(at))) => Some(at),
                _ => None,
            }
        };
        if key == Key::Char(' ')
            && self.by_keys
            && let Some(at) = at_field()
        {
            self.activate(id, at);
            return true;
        }
        if matches!(key, Key::Up | Key::Down)
            && let Some(at) = at_field()
            && let Some(did) = page.step(at, if key == Key::Up { -1 } else { 1 })
        {
            self.did(id, did);
            return true;
        }
        let to = match key {
            Key::Up => gone - 40 * k,
            Key::Down => gone + 40 * k,
            Key::PageUp => gone - (r.h - 40 * k),
            Key::PageDown | Key::Char(' ') => gone + (r.h - 40 * k),
            Key::Home => 0,
            Key::End => i32::MAX,
            // Also with no link chosen: it is not for the address field then.
            Key::Enter => {
                if let Some(at) = at_field() {
                    let did = page.enter_on(at);
                    self.did(id, did);
                } else if let Some(on) = on {
                    self.follow(id, on);
                }
                return true;
            }
            Key::Tab => {
                // Through the links, and past the last one on to what comes after.
                let links = page.stops(width);
                // The keyboard goes to the fields themselves, not to their names.
                let labels = links.iter().map(|l| matches!(l.1, Stop::Label(_)));
                let labels: Vec<bool> = labels.collect();
                let next = match (on, mods.shift) {
                    (None, false) => Some(0),
                    (None, true) => links.len().checked_sub(1),
                    (Some(on), false) => Some(on + 1),
                    (Some(on), true) => on.checked_sub(1),
                };
                let mut next = next;
                while next.is_some_and(|n| labels.get(n) == Some(&true)) {
                    next = match mods.shift {
                        false => next.map(|n| n + 1),
                        true => next.and_then(|n| n.checked_sub(1)),
                    };
                }
                let Some((next, link)) = next.and_then(|n| Some((n, links.get(n)?))) else {
                    page.blur();
                    self.link = None;
                    return false;
                };
                self.link = Some((id, next));
                self.by_keys = true;
                self.stale = true;
                match link.1 {
                    Stop::Field(at) => {
                        page.enter(at);
                    }
                    Stop::Link(_) | Stop::Label(_) => page.blur(),
                }
                // Out of sight in something scrolled by itself, it is brought there first.
                page.bring(width, next);
                let link = page.stops(width).get(next).map_or(link.0, |l| l.0);
                let (top, foot) = (link.y * k, (link.y + link.h) * k);
                if top < gone {
                    self.scroll_to(id, top - 8 * k);
                } else if foot > gone + r.h {
                    self.scroll_to(id, foot - r.h + 8 * k);
                }
                return true;
            }
            _ => return false,
        };
        // A page that is no higher than the window may have its words in a part that is.
        if page.laid(width).height * k <= r.h {
            let by = (i64::from(to) - i64::from(gone)) / i64::from(k);
            let by = by.clamp(-1_000_000, 1_000_000) as i32;
            page.turn(width, if key == Key::Home { -1_000_000 } else { by });
        }
        self.scroll_to(id, to);
        self.stale = true;
        true
    }

    /// Scrolls so that the field that is written in is seen.
    fn show_field(&mut self, page: &crate::web::Page, width: i32, id: i32, r: Rect) {
        let Some(at) = page.writing() else {
            return;
        };
        let stops = page.stops(width);
        let Some((rect, _)) = stops.iter().find(|s| s.1 == Stop::Field(at)) else {
            return;
        };
        let k = self.size.2;
        let gone = self.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
        let (top, foot) = (rect.y * k, (rect.y + rect.h) * k);
        if top < gone {
            self.scroll_to(id, top - 8 * k);
        } else if foot > gone + r.h {
            self.scroll_to(id, foot - r.h + 8 * k);
        }
    }

    fn next_focus(&mut self, back: bool) {
        let nodes = &self.host.tree.nodes;
        let mut stops: Vec<usize> = self
            .order
            .iter()
            .copied()
            .filter(|&i| nodes[i].takes_focus())
            .collect();
        // Those without a number come after those that have one, as they stand.
        stops.sort_by_key(|&i| nodes[i].number(prop::TAB_ORDER, i32::MAX));
        if stops.is_empty() {
            return;
        }
        let now = stops.iter().position(|&i| Some(nodes[i].id) == self.focus);
        let next = match (now, back) {
            (Some(at), false) => (at + 1) % stops.len(),
            (Some(at), true) => (at + stops.len() - 1) % stops.len(),
            (None, false) => 0,
            (None, true) => stops.len() - 1,
        };
        let i = stops[next];
        let id = nodes[i].id;
        let end = nodes[i].text.len();
        self.focus = Some(id);
        self.by_keys = true;
        self.stale = true;
        if self.host.tree.nodes[i].kind == Kind::Field {
            // All of it is marked, so that writing replaces it.
            let edit = self.edit(id);
            edit.put(0, false);
            edit.put(end, true);
        }
        self.reveal(i);
    }

    /// Whether the key was for the text.
    fn key_in_text(&mut self, i: usize, key: Key, mods: Mods) -> bool {
        let n = &self.host.tree.nodes[i];
        let (id, many, secret) = (n.id, n.kind == Kind::TextArea, n.is_secret());
        let mut text = n.text.clone();
        let k = self.size.2;
        let (style, line) = style_of(Look::Normal, k);
        let room = paint::area_room(self.layout.rects[i], k);
        let page = (room.h / line - 1).max(1);
        let mut clipboard = core::mem::take(&mut self.clipboard);
        let edit = self.edit(id);
        let go = |edit: &mut Edit, to, times| {
            let rows = rows(&text, &style, many.then_some(room.w));
            for _ in 0..times {
                edit.go(&text, &rows, &style, to, mods.shift);
            }
            true
        };
        let (from, to) = edit.marked();
        let used = match key {
            Key::Left => go(edit, Move::Left, 1),
            Key::Right => go(edit, Move::Right, 1),
            Key::Up if many => go(edit, Move::Up, 1),
            Key::Down if many => go(edit, Move::Down, 1),
            Key::PageUp if many => go(edit, Move::Up, page),
            Key::PageDown if many => go(edit, Move::Down, page),
            Key::Home if mods.ctrl => go(edit, Move::Top, 1),
            Key::End if mods.ctrl => go(edit, Move::Bottom, 1),
            Key::Home => go(edit, Move::Home, 1),
            Key::End => go(edit, Move::End, 1),
            Key::Backspace => {
                edit.delete(&mut text, false);
                true
            }
            Key::Delete => {
                edit.delete(&mut text, true);
                true
            }
            Key::Enter if many => {
                edit.write(&mut text, "\n");
                true
            }
            Key::Char(c) if mods.ctrl => match c.to_ascii_lowercase() {
                'a' => {
                    edit.put(0, false);
                    edit.put(text.len(), true);
                    true
                }
                // A secret does not leave its field.
                'c' | 'x' if secret => true,
                'c' | 'x' => {
                    if from < to {
                        clipboard = text[from..to].into();
                        if c.eq_ignore_ascii_case(&'x') {
                            edit.write(&mut text, "");
                        }
                    }
                    true
                }
                'v' => {
                    let new = match many {
                        true => clipboard.clone(),
                        false => clipboard.replace('\n', " "),
                    };
                    edit.write(&mut text, &new);
                    true
                }
                'z' => {
                    edit.undo(&mut text, mods.shift);
                    true
                }
                'y' => {
                    edit.undo(&mut text, true);
                    true
                }
                _ => false,
            },
            Key::Char(c) if !c.is_control() => {
                edit.write(&mut text, c.encode_utf8(&mut [0; 4]));
                true
            }
            _ => false,
        };
        self.clipboard = clipboard;
        if used {
            self.stale = true;
            let node = &mut self.host.tree.nodes[i];
            if node.text != text {
                // Shown at once; the app says what it became.
                node.text.clone_from(&text);
                if many {
                    self.arrange();
                }
                self.tell_text(id, event::CHANGED, &text);
                self.settle();
            }
            self.show_edit(id);
        }
        used
    }
}

/// How many pages that have been left have their place remembered.
const PAGES_LEFT: usize = 32;

/// How far the scrolling area `i` can go.
fn reach_of(layout: &Layout, i: Option<usize>) -> i32 {
    let area = layout.reach.iter().find(|a| Some(a.0) == i);
    area.map_or(0, |a| a.1)
}

/// The number the contract gives a key, and the letter it writes.
fn code_of(key: Key) -> (i32, Option<char>) {
    let code = match key {
        Key::Char(c) => return (c as i32, Some(c)),
        Key::Enter => 10,
        Key::Tab => 9,
        Key::Escape => 27,
        Key::Backspace => 8,
        Key::Delete => 127,
        Key::Left => 8592,
        Key::Up => 8593,
        Key::Right => 8594,
        Key::Down => 8595,
        Key::Home => 8598,
        Key::End => 8600,
        Key::PageUp => 8670,
        Key::PageDown => 8671,
    };
    (code, None)
}
