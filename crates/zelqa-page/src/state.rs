// SPDX-License-Identifier: Apache-2.0
//! What a page with scripts has beside its elements: what it asks of the web, what has
//! been written in its fields, and where its elements stand.

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use zelqa_browser::html::{Doctype, Element};
use zelqa_browser::web::canvas::Board;
use zelqa_browser::web::letters::Fonts;
use zelqa_browser::web::pictures::Pix;
use zelqa_browser::web::sheet::{Selector, Sheets};
use zelqa_js::{Host, Id, NONE, Vm};

use crate::nodes::{ELEMENT, Node, TEXT};

/// What a script asks of the web.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub number: u32,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub known: Known,
}

/// Where the server that is asked may be told who asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Known {
    Nowhere,
    /// Where the page itself is from.
    #[default]
    Here,
    /// On all of the page's site.
    Site,
}

/// What is remembered for a page from one visit to the next.
pub trait Keeper {
    /// The cookies its scripts may see at `now`, in milliseconds since 1970.
    fn cookies(&self, now: f64) -> String;
    fn take_cookie(&self, said: &str, now: f64);
    /// What scripts have stored: what `lasts`, or what ends with the program.
    fn stored(&self, lasts: bool) -> Vec<(String, String)>;
    /// Stores something, or takes it away; whether there was room.
    fn store(&self, lasts: bool, key: &str, value: Option<&str>) -> bool;
}

/// Where a box stands on the page, in CSS pixels.
pub type Place = [f32; 4];

/// Where all stands when a page has been laid out, by the numbers of its elements.
#[derive(Debug, Clone, Default)]
pub struct Stands {
    pub places: Vec<(u32, Place)>,
    /// How large all is that is in a box that cuts off some of it.
    pub inside: Vec<(u32, (i32, i32))>,
    /// How large what is turned is by itself.
    pub sizes: Vec<(u32, (i32, i32))>,
    /// What the tracks of each grid came to.
    pub tracks: Vec<zelqa_browser::layout::Tracks>,
    /// How far what is scrolled by itself has gone.
    pub rolled: Vec<(u32, (i32, i32))>,
}

/// How the page looks, for scripts that ask before the app has laid it out anew.
pub trait Measure {
    /// Lays out the elements it is given for the window as it is.
    fn places(&self, root: &Element) -> Stands;
    /// The same for one element by itself, inside those around it. The page still has the
    /// sheets it had.
    fn part_places(&self, root: &Element) -> Stands {
        self.places(root)
    }
    /// One property of how an element, or a part beside it, looks on this version of the
    /// page, as the standard writes it. `root` makes the page.
    fn style(
        &self,
        root: &dyn Fn() -> Option<Element>,
        version: u64,
        of: (u32, &str),
        name: &str,
    ) -> Option<String>;
    /// The letters there are to write with on a canvas, and the sheets that name them.
    fn fonts(&self) -> Option<(Rc<Fonts>, Rc<Sheets>)> {
        None
    }
}

/// Something one page says to another: to whom (0 the one around it, 1 the outermost, or the
/// number of a frame), what, and the only origin that is to hear it, or `*`.
pub type Letter = (u32, String, String);

/// What scripts have asked the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    /// To go to another address, and whether instead of this one.
    Go(String, bool),
    /// To show this place, in CSS pixels from the top.
    Scroll(i32),
    /// To scroll what is in an element so far, across and down.
    Roll(Id, (i32, i32)),
    /// To send a form: where to, whether it goes in the body, and what.
    Send(String, bool, String),
    /// A field that is to have the keyboard, or none.
    Focus(Id),
    /// Where in the text of a field the next letter is to come, in units.
    Caret(Id, u32),
    /// Something the reader is to be told about a field.
    Tell(Id, String),
}

pub struct Page {
    pub doc: Id,
    /// What it says it is, and whether it is to be shown as in the old days.
    pub doctype: Option<Doctype>,
    pub old_ways: bool,
    /// The functions of the machine's own scripts that it is to call.
    pub hooks: Id,
    /// What nodes are made after, by tag; and the rest.
    pub protos: BTreeMap<Rc<str>, Id>,
    pub list_proto: Id,
    names: BTreeSet<Rc<str>>,
    /// Goes up each time the page is changed.
    pub version: u64,
    /// Some script wants to know of all that changes, or there are elements of its own.
    pub observed: bool,
    pub customs: bool,
    /// The names of those elements.
    pub defined: BTreeSet<Rc<str>>,
    pub quiet: bool,
    /// Shadows that are written out in what is now read are cast.
    pub shades: bool,
    pub asked: BTreeMap<String, Rc<[Selector]>>,
    pub asks: VecDeque<Ask>,
    pub last_ask: u32,
    /// Fields that a script has written in since the app looked.
    pub written: BTreeSet<Id>,
    pub focus: Id,
    /// What the pointer is over; 0 for nothing.
    pub hovered: Id,
    pub places: BTreeMap<Id, Place>,
    /// What is scrolled by itself: how far it had gone when the places were taken, and now.
    pub rolled: BTreeMap<Id, [(i32, i32); 2]>,
    /// How large those are by themselves that are turned or made larger.
    pub sizes: BTreeMap<Id, (i32, i32)>,
    pub tracks: BTreeMap<Id, Rc<[Vec<i32>; 2]>>,
    /// How large all is that is in those that cut off some of it: as the page was laid out
    /// last, and as it was for a script that asked.
    pub inside: BTreeMap<Id, (i32, i32)>,
    pub full_inside: BTreeMap<Id, (i32, i32)>,
    /// The window: how wide and high it is, and how far down.
    pub window: (f32, f32),
    pub scrolled: f32,
    pub height: f32,
    pub now: f64,
    pub begun: f64,
    /// When the timers want to be looked at.
    pub wake: f64,
    pub wishes: Vec<Wish>,
    pub said: VecDeque<(String, String)>,
    /// Lays out a page, or a part of one, at once: where all in it stands.
    pub measure: Option<Rc<dyn Measure>>,
    pub keeper: Option<Rc<dyn Keeper>>,
    /// Where all stood when the page was laid out for a script that asked, for which
    /// version, and how often that has been done since the app did it.
    pub full: BTreeMap<Id, Place>,
    pub full_at: u64,
    pub fulls: u32,
    /// The page as it was when it was laid out last, and what has been measured since.
    pub laid_at: u64,
    /// The last version in which something in the document itself was changed.
    pub stirred: u64,
    pub measured: BTreeMap<Id, Option<Place>>,
    pub measured_at: u64,
    /// The page has been laid out, so that what has no place is not seen.
    pub laid: bool,
    /// Those who watch are to be told of what is seen.
    pub look: bool,
    /// Colours and sizes that the sheets name, and how large pictures are.
    pub variables: BTreeMap<String, String>,
    pub pictures: BTreeMap<Id, (u32, u32)>,
    /// Scripts that have been put on the page: each, and whether it waits its turn.
    pub scripts: Vec<(Id, bool)>,
    pub address: String,
    pub random: u64,
    /// The canvases that are drawn on, and whether any has been since the app looked.
    pub boards: BTreeMap<Id, Board>,
    pub painted: bool,
    /// Pictures that have come, by the element they are of; and those to be fetched.
    pub images: BTreeMap<Id, Rc<Pix>>,
    pub wants: Vec<Id>,
    /// How many pictures the page has to have before all of it is there.
    pub held_by: i32,
    /// What it has said to other pages.
    pub letters: Vec<Letter>,
    /// What `blob:` addresses stand for.
    pub blobs: BTreeMap<String, Rc<[u8]>>,
}

impl core::fmt::Debug for Page {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Page(version {})", self.version)
    }
}

/// How much of what scripts say is kept.
const MOST_SAID: usize = 1000;

impl Host for Page {
    fn now(&mut self) -> f64 {
        self.now
    }
    fn say(&mut self, level: &str, text: &str) {
        if self.said.len() >= MOST_SAID {
            self.said.pop_front();
        }
        let text: String = text.chars().take(4000).collect();
        self.said.push_back((String::from(level), text));
    }
}

impl Page {
    pub fn new(now: f64) -> Self {
        Page {
            doc: NONE,
            doctype: None,
            old_ways: false,
            hooks: NONE,
            protos: BTreeMap::new(),
            list_proto: NONE,
            names: BTreeSet::new(),
            version: 1,
            observed: false,
            customs: false,
            defined: BTreeSet::new(),
            quiet: false,
            shades: false,
            asked: BTreeMap::new(),
            asks: VecDeque::new(),
            last_ask: 0,
            written: BTreeSet::new(),
            focus: NONE,
            hovered: 0,
            places: BTreeMap::new(),
            rolled: BTreeMap::new(),
            sizes: BTreeMap::new(),
            tracks: BTreeMap::new(),
            inside: BTreeMap::new(),
            full_inside: BTreeMap::new(),
            window: (1280.0, 720.0),
            scrolled: 0.0,
            height: 0.0,
            now,
            begun: now,
            wake: f64::INFINITY,
            wishes: Vec::new(),
            said: VecDeque::new(),
            measure: None,
            keeper: None,
            full: BTreeMap::new(),
            full_at: 0,
            fulls: 0,
            laid_at: 0,
            stirred: 0,
            measured: BTreeMap::new(),
            measured_at: 0,
            laid: false,
            look: false,
            variables: BTreeMap::new(),
            pictures: BTreeMap::new(),
            scripts: Vec::new(),
            address: String::new(),
            random: now.to_bits() ^ 0x5851_f42d_4c95_7f2d,
            boards: BTreeMap::new(),
            painted: false,
            images: BTreeMap::new(),
            wants: Vec::new(),
            held_by: 0,
            letters: Vec::new(),
            blobs: BTreeMap::new(),
        }
    }

    pub fn changed(&mut self) {
        self.version += 1;
    }

    /// Names are few and used by many, so each is kept once.
    pub fn name(&mut self, name: &str) -> Rc<str> {
        if let Some(known) = self.names.get(name) {
            return known.clone();
        }
        let new: Rc<str> = Rc::from(name);
        if self.names.len() < 20_000 {
            self.names.insert(new.clone());
        }
        new
    }

    /// What a new node is made after.
    pub fn proto_of(&self, node: &Node) -> Id {
        let known = |name: &str| self.protos.get(name).copied();
        let found = match node.kind {
            ELEMENT
                if node.ns.as_ref().is_some_and(|ns| {
                    !matches!(&**ns, crate::nodes::SVG | crate::nodes::XHTML)
                }) =>
            {
                known("#other")
            }
            ELEMENT if node.drawn => {
                known(&alloc::format!("svg:{}", node.tag)).or_else(|| known("#drawn"))
            }
            ELEMENT => known(&node.tag).or_else(|| known("#element")),
            TEXT => known("#text"),
            crate::nodes::NOTE => known("#comment"),
            crate::nodes::DOCUMENT => known("#document"),
            _ => known("#fragment"),
        };
        found.unwrap_or(NONE)
    }
}

/// The page that `vm` runs the scripts of. There is always one.
pub fn page(vm: &mut Vm) -> &mut Page {
    let any: &mut dyn core::any::Any = &mut *vm.host;
    any.downcast_mut().expect("the scripts are those of a page")
}

pub fn page_of(vm: &Vm) -> &Page {
    let any: &dyn core::any::Any = &*vm.host;
    any.downcast_ref().expect("the scripts are those of a page")
}
