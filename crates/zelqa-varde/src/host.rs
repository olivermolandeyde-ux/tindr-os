// SPDX-License-Identifier: Apache-2.0
//! The functions a module can call. Every one takes a handle, and a handle the module was
//! not given stops it: a module cannot be trusted to ask only for what is its own.

use crate::canvas::Picture;
use crate::image;
use crate::keep::Kept;
use crate::shell::Shell;
use crate::tree::prop;
use crate::tree::{Kind, Tree};
use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use varde_wasm::{Host, Memory, Trap, Value};
use zelqa_browser::web::letters::SYSTEM;
use zelqa_fetch::Url;
use zelqa_fetch::cookies::{Asker, Cookies, With};
use zelqa_page::Answer as WebCame;
use zelqa_page::Known;

/// The answer of a host function that can fail, as the contract numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    NotFound = 1,
    Denied = 2,
    BadArgument = 3,
    Io = 4,
    Closed = 5,
}

/// One name in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    /// When it was last written, in milliseconds since 1970; 0 when nobody knows.
    pub changed: i64,
}

/// What an app asks of the web.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// What goes along of what sites have had remembered, and where new such goes.
    pub cookies: Option<Cookies>,
}

/// What came back, after any redirects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAnswer {
    pub status: u16,
    /// The address it came from.
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl WebAnswer {
    fn header(&self, name: &str) -> &str {
        let found = self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name));
        found.map_or("", |h| h.1.as_str())
    }

    /// The body as text: UTF-8, or the older Western letters when the answer or the page
    /// says so, or when it is no UTF-8 and nobody said it was.
    pub(crate) fn text(&self) -> String {
        let kind = self.header("content-type").to_ascii_lowercase();
        let start = &self.body[..self.body.len().min(2048)];
        let start = String::from_utf8_lossy(start).to_ascii_lowercase();
        // In the page it counts only where it names its letters, not in a form's list.
        let says = |name: &str| {
            let meta = [format!("charset={name}"), format!("charset=\"{name}")];
            let in_page = !start.contains("accept-charset")
                && meta.iter().any(|said| start.contains(said.as_str()));
            kind.contains(name) || (!kind.contains("charset") && in_page)
        };
        let old = says("iso-8859-1") || says("windows-1252");
        match core::str::from_utf8(&self.body) {
            Ok(text) if !old => String::from(text),
            Err(_) if old || !says("utf-8") => self
                .body
                .iter()
                .map(|&b| {
                    let letter = zelqa_browser::html::windows_1252(u32::from(b));
                    letter.unwrap_or_else(|| char::from(b))
                })
                .collect(),
            Ok(_) => self.body.iter().map(|&b| char::from(b)).collect(),
            Err(_) => String::from_utf8_lossy(&self.body).into_owned(),
        }
    }
}

/// How long the scripts of a page run before the app gets its turn.
const SCRIPT_NS: i64 = 12_000_000;

/// The pages that are shown, and those that stand in them.
fn pages_of(tree: &Tree) -> Vec<Rc<crate::web::Page>> {
    let mut out = Vec::new();
    for page in tree.nodes.iter().filter_map(|n| n.page.as_ref()) {
        out.push(page.clone());
        out.extend(page.all_inside());
    }
    out
}

/// What a page names that is fetched beside it.
enum Brought {
    Sheet(usize),
    Font(zelqa_browser::web::letters::Name),
    /// As the page writes it.
    Picture(String),
    /// What its scripts asked for, by their number.
    Answer(u32),
    /// A page that is to stand in it, by the number of its element.
    Frame(u32),
}

/// The most style sheets fetched at once, and how long a page waits to be shown for
/// want of them.
const MAX_SHEETS: usize = 6;
/// How many pages that have been left are held as they were, and how much their pictures
/// may take together, in pixels.
const MOST_ASLEEP: usize = 8;
const MOST_ASLEEP_PIXELS: usize = 12 << 20;
/// Why a fetch the reader stopped brought nothing.
const STOPPED: &str = "stoppet";
const STYLE_NS: i64 = 4_000_000_000;
/// How long what has come waits for the rest, so that a page does not jump too often.
const PUT_ON_NS: i64 = 700_000_000;
const INLINE_AT_ONCE: usize = 4;
/// An address of the machine's own: it answers with why the last fetch brought nothing.
/// The fetch itself fails as before, so no app takes the reason for a page.
const WHY: &str = "zelqa:feil";
/// The most pages in a row that may only send on to another.
const MOST_SENT_ON: u8 = 5;
/// The most answers from the web an app can be waiting for.
const MAX_FETCHES: usize = 8;

/// What the machine does for an app. Paths are absolute and come from here, never from the
/// app: it only names things below a folder it was given.
pub trait System {
    /// Milliseconds since 1970.
    fn wall_ms(&self) -> i64;
    /// Nanoseconds from a clock that never goes backwards.
    fn monotonic_ns(&self) -> i64;
    fn log(&mut self, line: &str);
    /// One of the contract's numbers about the machine, for an app that was given them.
    fn usage(&mut self, _what: i32) -> i64 {
        0
    }
    /// One of the system's fonts for other languages, by the name of its file.
    fn font(&mut self, _name: &str) -> Option<Vec<u8>> {
        None
    }
    /// Begins to fetch from the web, for an app that may; a number to ask after it.
    fn fetch(&mut self, _request: WebRequest) -> Option<u32> {
        None
    }
    /// How far a fetch under way has come, in hundredths. Every machine says, so that
    /// none leaves the line that shows it standing by oversight.
    fn progress(&mut self, number: u32) -> u8;
    /// The answer to a fetch, once it has come; `Err` when there will be none.
    #[allow(clippy::result_unit_err)]
    fn fetched(&mut self, _number: u32) -> Option<Result<WebAnswer, ()>> {
        None
    }
    /// Gives up a fetch nobody waits for any more.
    fn cancel(&mut self, _number: u32) {}
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Status>;
    /// Replaces the file, or makes it.
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), Status>;
    fn remove(&mut self, path: &str) -> Result<(), Status>;
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, Status>;
    fn make_folder(&mut self, path: &str) -> Result<(), Status>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status>;
    /// The text of a setting of the system; empty when there is none by that name.
    fn setting(&mut self, _name: &str) -> String {
        String::new()
    }
    /// Asks for a setting to be changed. False when it may not be.
    fn set_setting(&mut self, _name: &str, _value: &str) -> bool {
        false
    }
}

/// A right an app can ask for with `uses`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    Clock,
    /// A storage area of its own.
    Files,
    /// The user's whole home folder, which is what `Host::new` is given as the folder
    /// above the app's own.
    Home,
    /// Reading the system's settings and asking for them to be changed.
    Settings,
    /// Running the shell's commands on the home folder.
    Shell,
    /// How much of the machine is in use.
    System,
    /// Asking about the window, which every app has anyway.
    Window,
    /// Fetching from the web.
    Net,
}

impl Grant {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Clock" => Grant::Clock,
            "Files" => Grant::Files,
            "Home" => Grant::Home,
            "Settings" | "Innstillinger" => Grant::Settings,
            "Shell" | "Skall" => Grant::Shell,
            "System" => Grant::System,
            "Ui" => Grant::Window,
            "Net" | "Nett" => Grant::Net,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Handle {
    System,
    Shell,
    Log,
    Ui,
    Clock,
    Settings,
    /// The app's own storage area, below this path.
    Files(String),
    Dir(String),
    File(String),
    Home(String),
    Net,
    /// An answer from the web: what came, as text.
    Response(Rc<(WebAnswer, String)>),
}

/// An operation that is not answered yet.
#[derive(Debug, Clone, Copy)]
struct Pending {
    op: i32,
    /// `monotonic_ns` when it is to be answered.
    due: i64,
    status: i32,
    value: i64,
}

/// The largest file an app can read or write here.
/// The small pictures kept: more than a page of a grid.
const MAX_THUMBS: usize = 48;
/// The most files whose content is remembered by their handle.
const MAX_PRINTS: usize = 64;
const MAX_FILE: usize = 16 << 20;
/// Handles one app can have at a time.
const MAX_HANDLES: usize = 1024;
/// How often a fetch is moved along.
const FETCH_EVERY_NS: i64 = 4_000_000;

pub(crate) struct HostState {
    pub system: Box<dyn System>,
    handles: Vec<(i32, Handle)>,
    next_handle: i32,
    next_op: i32,
    /// The fetches an app waits for: its operation, the fetch, and how many times a
    /// page has sent it on.
    fetching: Vec<(i32, u32, u8)>,
    /// How far what is waited for has come, in hundredths; 0 when nothing is.
    loading: u8,
    /// Something was asked of the web and is not yet all taken in.
    arriving: bool,
    /// Why the last fetch brought nothing, for one who asks at [`WHY`].
    last_failure: String,
    /// How far each answer has been read: its handle and the byte.
    read_to: Vec<(i32, usize)>,
    pending: Vec<Pending>,
    /// The terminal's shell, and the read that waits for it to say something.
    shell: Option<Shell>,
    reading: Option<(i32, usize, usize)>,
    /// Files that have been cut to nothing but not yet written to the machine: the app
    /// writes their new content next, and both happen in one go, so that a write that
    /// fails leaves the old content there.
    emptied: Vec<i32>,
    /// The picture being described.
    drawing: Option<Tree>,
    /// Whether the system has its light appearance.
    pub(crate) light: bool,
    /// The pictures of the screen being drawn: node, the number of the file, its path.
    pictures: Vec<(i32, i32, String)>,
    /// What was in the file of a handle when its picture was last read.
    prints: Vec<(i32, u64)>,
    /// Pictures unpacked lately, by what was in the file, the oldest first.
    unpacked: Vec<(u64, Option<Rc<Picture>>)>,
    /// The small pictures, likewise.
    thumbs: Vec<(u64, Option<Rc<Picture>>)>,
    /// What the app was told is in a folder, by handle, while it reads on in it.
    listings: Vec<(i32, Vec<Entry>)>,
    pub tree: Tree,
    /// A new picture has come since somebody last looked.
    pub changed: bool,
    /// The app changed a setting, so what it shows of them may no longer be true.
    pub resettled: bool,
    /// Web pages that are new in the last picture, with their titles.
    pub new_pages: Vec<(i32, String)>,
    /// Pages left lately, with all that is on them as it was, the last one left at the
    /// end; and whether the reader is on the way back to one of them.
    asleep: Vec<Rc<crate::web::Page>>,
    pub(crate) waking: bool,
    /// Web pages that wait for style sheets, until when at the most.
    styling: Vec<(Rc<crate::web::Page>, i64)>,
    /// The sheets under way: whose, which of them, and the number of the fetch.
    sheets: Vec<(Rc<crate::web::Page>, Brought, u32)>,
    /// The form that was just sent: its address and what goes along.
    pub(crate) sending: Option<(String, String)>,
    /// Pages that have got letters and are put on again when no more are under way.
    lettered: Vec<(Rc<crate::web::Page>, i64)>,
    /// A page has got its style and is to be laid out again.
    pub restyled: bool,
    /// What the scripts of pages want of the app, and pages with a new title.
    pub(crate) wished: Vec<(i32, crate::web::Wished)>,
    pub(crate) titles: Vec<(i32, String)>,
    /// Scripts have changed a page, and when the next change is to be shown.
    pub(crate) renewed: bool,
    pub(crate) renew_at: i64,
    /// It was only put together anew since something on it is on its way.
    pub(crate) moving: bool,
    clock_from: core::cell::Cell<Option<f64>>,
    /// What sites have remembered here.
    kept: Kept,
    /// Where a page has just led its reader, and which page that was.
    pub(crate) led: Option<(String, String)>,
}

impl core::fmt::Debug for HostState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "HostState({} handles)", self.handles.len())
    }
}

type Answer = Result<Vec<Value>, Trap>;

fn wrong(why: impl Into<String>) -> Trap {
    Trap::Host(why.into())
}

fn int(args: &[Value], i: usize) -> Result<i32, Trap> {
    args.get(i)
        .and_then(|v| v.as_i32())
        .ok_or(Trap::TypeMismatch)
}

fn long(args: &[Value], i: usize) -> Result<i64, Trap> {
    args.get(i)
        .and_then(|v| v.as_i64())
        .ok_or(Trap::TypeMismatch)
}

fn bytes(memory: &Memory, args: &[Value], i: usize) -> Result<Vec<u8>, Trap> {
    let (at, len) = (int(args, i)? as u32, int(args, i + 1)?);
    let len = usize::try_from(len).map_err(|_| wrong("a length is negative"))?;
    memory
        .read(at as usize, len)
        .map(<[u8]>::to_vec)
        .map_err(|_| wrong("data is outside the app's memory"))
}

fn text(memory: &Memory, args: &[Value], i: usize) -> Result<String, Trap> {
    String::from_utf8(bytes(memory, args, i)?).map_err(|_| wrong("text is not UTF-8"))
}

/// The request `net_send` is given: the method and address on the first line, a header on
/// each line after it, an empty line and the body.
fn web_request(text: &str) -> Option<WebRequest> {
    let (head, body) = text.split_once("\n\n")?;
    let mut lines = head.lines();
    let (method, url) = lines.next()?.split_once(' ')?;
    if method.is_empty() || url.is_empty() {
        return None;
    }
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().into(), v.trim().into()))
        .collect();
    Some(WebRequest {
        method: method.into(),
        url: url.into(),
        headers,
        body: body.as_bytes().to_vec(),
        cookies: None,
    })
}

/// A name below a folder, never above or beside it.
fn is_safe(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\0', '\n', '\t'])
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

impl HostState {
    /// `home` is where the storage area of the app lies.
    pub fn new(uses: &[Grant], home: &str, system: Box<dyn System>) -> Self {
        let mut state = Self {
            system,
            handles: vec![(varde_rt::LOG_HANDLE, Handle::Log), (2, Handle::Ui)],
            next_handle: 3,
            next_op: 0,
            pending: Vec::new(),
            fetching: Vec::new(),
            loading: 0,
            arriving: false,
            last_failure: String::new(),
            read_to: Vec::new(),
            shell: None,
            reading: None,
            drawing: None,
            light: false,
            pictures: Vec::new(),
            prints: Vec::new(),
            unpacked: Vec::new(),
            thumbs: Vec::new(),
            listings: Vec::new(),
            emptied: Vec::new(),
            tree: Tree::default(),
            changed: false,
            resettled: false,
            new_pages: Vec::new(),
            asleep: Vec::new(),
            waking: false,
            styling: Vec::new(),
            sheets: Vec::new(),
            sending: None,
            lettered: Vec::new(),
            restyled: false,
            wished: Vec::new(),
            titles: Vec::new(),
            renewed: false,
            renew_at: 0,
            moving: false,
            clock_from: core::cell::Cell::new(None),
            kept: Kept::new(home),
            led: None,
        };
        for right in uses {
            let handle = match right {
                Grant::Clock => Handle::Clock,
                Grant::Settings => Handle::Settings,
                Grant::System => Handle::System,
                Grant::Window => Handle::Ui,
                Grant::Net => Handle::Net,
                Grant::Shell => {
                    let above = home.rsplit_once('/').map_or(home, |h| h.0);
                    state.shell = Some(Shell::new(above, state.system.as_mut()));
                    Handle::Shell
                }
                Grant::Files => Handle::Files(home.into()),
                Grant::Home => {
                    let above = home.rsplit_once('/').map_or(home, |h| h.0);
                    Handle::Home(above.into())
                }
            };
            // Few enough to always have room.
            let _ = state.give(handle);
        }
        state
    }

    /// A new handle, or 0 when the app has too many.
    fn give(&mut self, handle: Handle) -> i32 {
        if self.handles.len() >= MAX_HANDLES {
            return 0;
        }
        let number = self.next_handle;
        self.next_handle += 1;
        self.handles.push((number, handle));
        number
    }

    fn handle(&self, args: &[Value]) -> Result<Handle, Trap> {
        let number = int(args, 0)?;
        self.handles
            .iter()
            .find(|h| h.0 == number)
            .map(|h| h.1.clone())
            .ok_or_else(|| wrong(format!("there is no handle {number}")))
    }

    fn close(&mut self, args: &[Value]) -> Answer {
        let number = int(args, 0)?;
        // Cut to nothing and never written: it is empty.
        if self.emptied.contains(&number) {
            let handle = self.handles.iter().find(|h| h.0 == number);
            if let Some((_, Handle::File(path))) = handle {
                let path = path.clone();
                let _ = self.system.write(&path, b"");
                self.kept.touched(&path, self.system.as_mut());
            }
        }
        self.emptied.retain(|&e| e != number);
        self.handles.retain(|h| h.0 != number);
        self.listings.retain(|l| l.0 != number);
        Ok(Vec::new())
    }

    /// Starts an operation whose answer is known already.
    fn answer(&mut self, answer: Result<i64, Status>) -> Answer {
        self.later(0, answer)
    }

    fn later(&mut self, due: i64, answer: Result<i64, Status>) -> Answer {
        self.next_op += 1;
        let (status, value) = match answer {
            Ok(value) => (0, value),
            Err(status) => (status as i32, 0),
        };
        self.pending.push(Pending {
            op: self.next_op,
            due,
            status,
            value,
        });
        Ok(vec![Value::i32(self.next_op)])
    }

    /// The next operation that is due, as the arguments of `resume`.
    pub fn take_due(&mut self) -> Option<[Value; 3]> {
        self.hear_from_the_web();
        let now = self.system.monotonic_ns();
        let due = self.pending.iter().enumerate().filter(|p| p.1.due <= now);
        // The one that has waited longest first.
        let at = due.min_by_key(|p| (p.1.due, p.1.op))?.0;
        let done = self.pending.remove(at);
        Some([
            Value::i32(done.op),
            Value::i32(done.status),
            Value::i64(done.value),
        ])
    }

    /// How long until something is due, in nanoseconds.
    pub fn next_due(&self) -> Option<i64> {
        let now = self.system.monotonic_ns();
        let answers = self.pending.iter().map(|p| p.due);
        let next = answers
            .chain(self.kept.due(now))
            .map(|due| (due - now).max(0));
        let next = next.min();
        // What is being fetched is moved along by asking after it, so ask often.
        let all = pages_of(&self.tree);
        let mut pages = all.iter();
        let quiet = !pages.any(|p| p.is_wanting_fonts() || p.is_wanting_pictures());
        let quiet = quiet && self.fetching.is_empty() && self.sheets.is_empty();
        // What scripts have to do next, and a page they have changed.
        let wall = self.now_ms();
        let mut next = next;
        for page in &all {
            let mut due = page.work_due();
            if page.is_changed() {
                due = due.min(wall + ((self.renew_at - now).max(0) / 1_000_000) as f64);
            }
            if due.is_finite() {
                let left = ((due - wall).clamp(0.0, 60_000.0) * 1e6) as i64;
                next = Some(next.map_or(left, |n: i64| n.min(left)));
            }
        }
        match quiet && self.styling.is_empty() {
            true => next,
            false => Some(next.map_or(FETCH_EVERY_NS, |n| n.min(FETCH_EVERY_NS))),
        }
    }

    /// Whether the page is on the screen, or is one that can be woken.
    fn is_held(&self, page: &Rc<crate::web::Page>) -> bool {
        let inside = |held: &Rc<crate::web::Page>| {
            Rc::ptr_eq(held, page) || held.all_inside().iter().any(|p| Rc::ptr_eq(p, page))
        };
        self.asleep.iter().any(inside) || pages_of(&self.tree).iter().any(|p| Rc::ptr_eq(p, page))
    }

    /// Whether one more may be fetched for the pages on the screen. What those asleep
    /// still wait for takes nobody's turn.
    fn is_room(&self) -> bool {
        let pages = pages_of(&self.tree);
        let shown = |p: &Rc<crate::web::Page>| pages.iter().any(|s| Rc::ptr_eq(s, p));
        self.sheets.iter().filter(|s| shown(&s.0)).count() < MAX_SHEETS
    }

    /// The reader does not want to wait any longer: what is fetched for the app is given
    /// up, and a page that waits for its style is shown as it is.
    pub(crate) fn stop_loading(&mut self) {
        for (op, number, _) in core::mem::take(&mut self.fetching) {
            self.system.cancel(number);
            self.last_failure = STOPPED.into();
            self.pending.push(Pending {
                op,
                due: 0,
                status: Status::Io as i32,
                value: 0,
            });
        }
        for (page, _) in core::mem::take(&mut self.styling) {
            page.show_now();
            self.restyled = true;
        }
    }

    /// Notes that letters or a picture have come for `page`; those that come together
    /// are put on together, when no more of them are under way.
    fn put_on(
        &mut self,
        page: Rc<crate::web::Page>,
        came: bool,
        shown: &dyn Fn(&Rc<crate::web::Page>, &Tree) -> bool,
    ) {
        if came && !self.lettered.iter().any(|l| Rc::ptr_eq(&l.0, &page)) {
            self.lettered
                .push((page.clone(), self.system.monotonic_ns()));
        }
        let more = |s: &(Rc<crate::web::Page>, Brought, u32)| {
            Rc::ptr_eq(&s.0, &page) && matches!(s.1, Brought::Font(_) | Brought::Picture(_))
        };
        if !self.sheets.iter().any(more) && !page.is_wanting_fonts() && !page.is_wanting_pictures()
        {
            let before = self.lettered.len();
            self.lettered.retain(|p| !Rc::ptr_eq(&p.0, &page));
            if self.lettered.len() < before && !page.is_waiting() {
                page.show_now();
                self.restyled |= shown(&page, &self.tree);
            }
        }
    }

    /// Fetches the style sheets the pages name, some at a time, and gives them to them.
    fn style_pages(&mut self) {
        // Of a page nobody shows any more nothing is wanted.
        let shown = |page: &Rc<crate::web::Page>, tree: &Tree| {
            pages_of(tree).iter().any(|p| Rc::ptr_eq(p, page))
        };
        let styling = core::mem::take(&mut self.styling);
        let styling = styling.into_iter().filter(|(page, _)| self.is_held(page));
        self.styling = styling.collect();
        // What was being fetched for pages that are gone is given up, so that others get
        // their turn.
        let mut at = 0;
        while at < self.sheets.len() {
            let (page, what, _) = &self.sheets[at];
            // A page that sleeps can wait for its pictures until it is woken.
            let heavy = matches!(what, Brought::Picture(_)) && !shown(page, &self.tree);
            if self.is_held(page) && !heavy {
                at += 1;
            } else {
                let (page, what, number) = self.sheets.remove(at);
                self.system.cancel(number);
                if let Brought::Picture(source) = what {
                    page.give_up_picture(&source);
                }
            }
        }
        let lettered = core::mem::take(&mut self.lettered);
        let lettered = lettered.into_iter().filter(|(page, _)| self.is_held(page));
        self.lettered = lettered.collect();
        // Letters and pictures that have waited long enough for the rest are put on.
        let now = self.system.monotonic_ns();
        let mut at = 0;
        while at < self.lettered.len() {
            let (page, since) = &self.lettered[at];
            if now - since >= PUT_ON_NS && !page.is_waiting() {
                page.show_now();
                self.lettered.remove(at);
                self.restyled = true;
            } else {
                at += 1;
            }
        }
        let styling: Vec<_> = self.styling.iter().map(|s| s.0.clone()).collect();
        for page in &styling {
            while self.is_room()
                && let Some((which, url)) = page.wants()
            {
                let cookies = self.known(page, Known::Site);
                let request = WebRequest {
                    method: "GET".into(),
                    url,
                    headers: vec![("Accept".into(), "text/css,*/*;q=0.1".into())],
                    body: Vec::new(),
                    cookies,
                };
                match self.system.fetch(request) {
                    Some(number) => {
                        self.sheets
                            .push((page.clone(), Brought::Sheet(which), number));
                    }
                    None => page.take_style(which, None),
                }
            }
        }
        // Letters are asked for by the pages that are shown, once their words are laid out.
        let pages = pages_of(&self.tree);
        for page in &pages {
            while self.is_room()
                && let Some((key, url)) = page.wants_frame()
            {
                let request = WebRequest {
                    method: "GET".into(),
                    url,
                    headers: Vec::new(),
                    body: Vec::new(),
                    cookies: self.known(page, Known::Site),
                };
                match self.system.fetch(request) {
                    Some(number) => {
                        self.sheets
                            .push((page.clone(), Brought::Frame(key), number));
                    }
                    None => {
                        page.take_frame(key, None, None);
                    }
                }
            }
        }
        for page in &pages {
            while self.is_room()
                && let Some((name, url)) = page.wants_font()
            {
                if let Some(file) = url.strip_prefix(SYSTEM) {
                    let file = self.system.font(file);
                    let came = page.take_font(&name, file.as_deref());
                    self.put_on(page.clone(), came, &shown);
                    continue;
                }
                let cookies = self.known(page, Known::Site);
                let request = WebRequest {
                    method: "GET".into(),
                    url,
                    headers: vec![("Accept".into(), "font/woff2,font/*;q=0.9,*/*;q=0.1".into())],
                    body: Vec::new(),
                    cookies,
                };
                match self.system.fetch(request) {
                    Some(number) => {
                        self.sheets
                            .push((page.clone(), Brought::Font(name), number));
                    }
                    None => {
                        page.take_font(&name, None);
                    }
                }
            }
        }
        // What scripts ask for goes before pictures: they may change which are wanted.
        for page in &pages {
            while self.is_room()
                && let Some(ask) = page.wants_answer()
            {
                let cookies = self.known(page, ask.known);
                let request = WebRequest {
                    method: ask.method,
                    url: ask.url,
                    headers: ask.headers,
                    body: ask.body,
                    cookies,
                };
                match self.system.fetch(request) {
                    Some(number) => {
                        let what = Brought::Answer(ask.number);
                        self.sheets.push((page.clone(), what, number));
                    }
                    None => page.take_answer(ask.number, None, self.now_ms()),
                }
            }
        }
        // Those written out in pages are unpacked a few at a time, to answer in between.
        let mut unpacked = 0;
        for page in &pages {
            while self.is_room()
                && unpacked < INLINE_AT_ONCE
                && let Some((source, url)) = page.wants_picture()
            {
                let Some(url) = url else {
                    let file = zelqa_browser::web::letters::inside(&source);
                    let came = page.take_picture(&source, file.as_deref());
                    unpacked += 1;
                    self.put_on(page.clone(), came, &shown);
                    continue;
                };
                let cookies = self.known(page, Known::Site);
                let request = WebRequest {
                    method: "GET".into(),
                    url,
                    headers: vec![(
                        "Accept".into(),
                        "image/webp,image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5".into(),
                    )],
                    body: Vec::new(),
                    cookies,
                };
                match self.system.fetch(request) {
                    Some(number) => {
                        self.sheets
                            .push((page.clone(), Brought::Picture(source), number));
                    }
                    None => {
                        page.take_picture(&source, None);
                    }
                }
            }
        }
        let mut at = 0;
        while at < self.sheets.len() {
            let Some(came) = self.system.fetched(self.sheets[at].2) else {
                at += 1;
                continue;
            };
            let (page, which, _) = self.sheets.remove(at);
            let which = match which {
                Brought::Sheet(which) => which,
                Brought::Answer(number) => {
                    let answer = came.ok().filter(|a| a.status != 0).map(|a| WebCame {
                        status: a.status,
                        url: a.url,
                        // What the server wants remembered is not for scripts to see.
                        headers: (a.headers.into_iter())
                            .filter(|h| !h.0.eq_ignore_ascii_case("set-cookie"))
                            .collect(),
                        body: a.body,
                    });
                    let now = self.now_ms();
                    page.take_answer(number, answer, now);
                    continue;
                }
                Brought::Frame(key) => {
                    let came = came.ok().filter(|a| {
                        let kind = a.header("content-type").to_ascii_lowercase();
                        a.status != 0
                            && (kind.is_empty() || kind.contains("html") || kind.contains("xml"))
                            && crate::web::lets(&a.headers, &a.url, page.address())
                    });
                    let text = came.map(|a| (a.text(), a.url));
                    let own = text.as_ref().and_then(|t| Url::parse(&t.1));
                    let near = own.zip(Url::parse(page.address())).is_some_and(|(a, b)| {
                        zelqa_fetch::cookies::same_site(&a, &b) && !page.is_foreign()
                    });
                    // One of another site is not to know its reader again.
                    let keeper = match &text {
                        Some((_, url)) if near => self.kept.keeper(url, self.system.as_mut()),
                        _ => None,
                    };
                    let text = text
                        .as_ref()
                        .map(|(text, url)| (url.as_str(), text.as_str()));
                    if let Some(inner) = page.take_frame(key, text, keeper)
                        && inner.is_waiting()
                    {
                        let until = self.system.monotonic_ns() + STYLE_NS;
                        self.styling.push((inner, until));
                    }
                    self.restyled = true;
                    continue;
                }
                Brought::Font(name) => {
                    let file = came.ok().filter(|a| a.status == 200).map(|a| a.body);
                    let came = page.take_font(&name, file.as_deref());
                    self.put_on(page, came, &shown);
                    continue;
                }
                Brought::Picture(source) => {
                    let file = came.ok().filter(|a| a.status == 200).map(|a| a.body);
                    let came = page.take_picture(&source, file.as_deref());
                    self.put_on(page, came, &shown);
                    continue;
                }
            };
            // A page that says there is no such thing is no style sheet.
            let style = came.ok().filter(|a| {
                let kind = a.header("content-type").to_ascii_lowercase();
                a.status == 200 && !kind.contains("html")
            });
            let waited = page.is_waiting();
            page.take_style(which, style.map(|a| a.text()));
            if !waited {
                // It came after the page was shown: it is put on all the same.
                page.show_now();
            }
            self.restyled |= !page.is_waiting() && shown(&page, &self.tree);
        }
        let now = self.system.monotonic_ns();
        for (page, until) in &self.styling {
            if page.is_waiting() && *until <= now {
                page.show_now();
                self.restyled = true;
            }
        }
        let busy = &self.sheets;
        let under_way = |page: &Rc<crate::web::Page>| busy.iter().any(|s| Rc::ptr_eq(&s.0, page));
        self.styling
            .retain(|(page, _)| page.is_waiting() || under_way(page));
    }

    pub(crate) fn now_ns(&self) -> i64 {
        self.system.monotonic_ns()
    }

    pub(crate) fn now_ms(&self) -> f64 {
        // Told by the clock that never goes back, from what the other said at first.
        let now = self.system.monotonic_ns() as f64 / 1e6;
        let from = self.clock_from.get().unwrap_or_else(|| {
            let from = self.system.wall_ms() as f64 - now;
            self.clock_from.set(Some(from));
            from
        });
        from + now
    }

    /// Runs the scripts of the pages that are shown, for a while at a time, so that the app
    /// answers in between, and puts the pages together anew when they have changed.
    fn run_scripts(&mut self) {
        let nodes = self.tree.nodes.iter();
        let pages: Vec<_> = nodes
            .filter_map(|n| Some((n.id, n.page.clone()?)))
            .collect();
        for (id, page) in pages {
            let begun = self.system.monotonic_ns();
            let mut busy = true;
            while busy && self.system.monotonic_ns() - begun < SCRIPT_NS {
                busy = page.work(self.now_ms());
            }
            let inside = page.all_inside();
            for inner in &inside {
                let begun = self.system.monotonic_ns();
                let mut busy = true;
                while busy && self.system.monotonic_ns() - begun < SCRIPT_NS / 2 {
                    busy = inner.work(self.now_ms());
                }
                for line in inner.said() {
                    self.system.log(&line);
                }
            }
            if page.tend_frames(self.now_ms()) {
                self.restyled = true;
            }
            for inner in inside {
                let now = self.system.monotonic_ns();
                if inner.is_changed() && !inner.is_waiting() && now >= self.renew_at {
                    inner.renew();
                    (self.renewed, self.restyled, self.moving) = (true, true, false);
                    if inner.is_waiting() {
                        self.styling.push((inner, now + STYLE_NS));
                    }
                }
            }
            for line in page.said() {
                self.system.log(&line);
            }
            for wish in page.wishes() {
                self.wished.push((id, wish));
            }
            let now = self.system.monotonic_ns();
            // A page that takes long to lay out is laid out less often.
            if page.is_changed() && !page.is_waiting() && now >= self.renew_at {
                self.moving = page.is_only_moved();
                page.renew();
                self.renewed = true;
                self.restyled = true;
                if page.is_waiting() {
                    self.styling.push((page.clone(), now + STYLE_NS));
                }
                self.titles.push((id, page.title()));
            }
        }
    }

    /// What goes along when a page brings in a part of itself.
    fn known(&mut self, page: &crate::web::Page, how: Known) -> Option<Cookies> {
        let from = Url::parse(page.address())?;
        let how = match how {
            Known::Nowhere => With::None,
            Known::Here => With::Own,
            Known::Site => With::Site,
        };
        let how = if page.is_foreign() { With::None } else { how };
        let system = self.system.as_mut();
        Some(self.kept.cookies(Asker::Page(from, how), system))
    }

    /// What goes along when the reader goes to a page, led there by another or not.
    fn led_by(&mut self, from: Option<Url>) -> Option<Cookies> {
        let system = self.system.as_mut();
        Some(self.kept.cookies(Asker::Reader(from), system))
    }

    /// Answers the operations whose fetches have ended.
    fn hear_from_the_web(&mut self) {
        self.kept.save(self.system.as_mut());
        self.style_pages();
        self.run_scripts();
        let mut at = 0;
        while at < self.fetching.len() {
            let (op, number, sent_on) = self.fetching[at];
            let Some(came) = self.system.fetched(number) else {
                at += 1;
                continue;
            };
            self.fetching.remove(at);
            let (status, value) = match came {
                // No status a server can give: nothing came, and the body says why.
                Ok(answer) if answer.status == 0 => {
                    self.last_failure = answer.text();
                    (Status::Io as i32, 0)
                }
                Ok(answer) => {
                    let text = answer.text();
                    // A page that is nothing but the way to another is followed, as
                    // the server's own sending on is.
                    if sent_on < MOST_SENT_ON
                        && answer.status == 200
                        && answer.header("content-type").contains("html")
                        && let Some(url) = crate::web::sends_on(&text, &answer.url)
                        && let cookies = self.led_by(Url::parse(&answer.url))
                        && let Some(next) = self.system.fetch(WebRequest {
                            method: "GET".into(),
                            url,
                            headers: Vec::new(),
                            body: Vec::new(),
                            cookies,
                        })
                    {
                        self.fetching.insert(at, (op, next, sent_on + 1));
                        at += 1;
                        continue;
                    }
                    let handle = self.give(Handle::Response(Rc::new((answer, text))));
                    match handle {
                        0 => (Status::Io as i32, 0),
                        handle => (0, i64::from(handle)),
                    }
                }
                Err(()) => (Status::Io as i32, 0),
            };
            self.pending.push(Pending {
                op,
                due: 0,
                status,
                value,
            });
        }
    }

    /// How far the pages an app waits for have come, in hundredths; 0 when it waits
    /// for none.
    pub(crate) fn loading(&self) -> u8 {
        self.loading
    }

    /// Looks how far what was asked of the web has come: fetched, then its styles. It never goes back while something is waited for. `true`
    /// when the line to show has changed.
    pub(crate) fn measure_loading(&mut self) -> bool {
        let before = self.loading;
        let mut most = None;
        for &(_, number, _) in &self.fetching {
            most = most.max(Some(self.system.progress(number)));
        }
        let dressing = self.styling.iter().any(|(page, _)| page.is_waiting());
        self.loading = match most {
            _ if !self.arriving => 0,
            Some(said) => said.max(before).clamp(1, 99),
            None if dressing => before.max(90),
            None => 0,
        };
        self.arriving &= self.loading > 0;
        self.loading != before
    }

    /// `net_get` and `net_send`: the operation is answered when the web has answered.
    fn net(&mut self, mut request: Option<WebRequest>) -> Answer {
        // A form that was sent goes with the app's next request, when that is for its
        // address: the app only knows where to, as for a link.
        if let Some((url, body)) = self.sending.take()
            && let Some(request) = request.as_mut()
            && request.method == "GET"
            && request.url == url
        {
            request.method = "POST".into();
            request.headers.push((
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ));
            request.body = body.into_bytes();
        }
        if request.as_ref().is_some_and(|r| r.url == WHY) {
            let why = WebAnswer {
                status: 200,
                url: WHY.into(),
                headers: Vec::new(),
                body: self.last_failure.clone().into_bytes(),
            };
            let text = self.last_failure.clone();
            let handle = self.give(Handle::Response(Rc::new((why, text))));
            return self.answer(Ok(i64::from(handle)));
        }
        let Some(request) = request else {
            return self.answer(Err(Status::BadArgument));
        };
        // Only a page that leads to it is told of: what the reader writes comes from none.
        let led = self.led.take().filter(|l| l.0 == request.url);
        let cookies = self.led_by(led.and_then(|l| Url::parse(&l.1)));
        let request = WebRequest { cookies, ..request };
        let number = match self.fetching.len() < MAX_FETCHES {
            true => self.system.fetch(request),
            false => None,
        };
        // What went wrong before is not what goes wrong now.
        self.last_failure.clear();
        let Some(number) = number else {
            self.last_failure = "adressen er ikke gyldig".into();
            return self.answer(Err(Status::Io));
        };
        // A new wait has a line of its own, from the start.
        if self.fetching.is_empty() {
            self.loading = 0;
        }
        self.next_op += 1;
        self.fetching.push((self.next_op, number, 0));
        self.arriving = true;
        Ok(vec![Value::i32(self.next_op)])
    }

    /// What an answer is asked for.
    fn response(
        &mut self,
        name: &str,
        came: &(WebAnswer, String),
        args: &[Value],
        memory: &mut Memory,
    ) -> Answer {
        let (answer, text) = came;
        match name {
            "response_status" => Ok(vec![Value::i32(i32::from(answer.status))]),
            "response_header" => {
                let wanted = self::text(memory, args, 1)?;
                let value = match wanted.as_str() {
                    ":url" => answer.url.as_str(),
                    wanted => answer.header(wanted),
                };
                let (at, room) = (int(args, 3)? as u32 as usize, int(args, 4)?);
                if usize::try_from(room).is_ok_and(|room| room >= value.len()) {
                    memory
                        .write(at, value.as_bytes())
                        .map_err(|_| wrong("response_header: the buffer is not in memory"))?;
                }
                Ok(vec![Value::i32(value.len() as i32)])
            }
            _ => {
                let number = int(args, 0)?;
                let (at, room) = (int(args, 1)? as u32 as usize, int(args, 2)?.max(0) as usize);
                let from = self
                    .read_to
                    .iter()
                    .find(|r| r.0 == number)
                    .map_or(0, |r| r.1);
                // Whole letters only: what is read is made into text piece by piece.
                let mut to = text.len().min(from.saturating_add(room));
                while !text.is_char_boundary(to) {
                    to -= 1;
                }
                let part = &text.as_bytes()[from..to.max(from)];
                if memory.write(at, part).is_err() {
                    return self.answer(Err(Status::BadArgument));
                }
                self.read_to.retain(|r| r.0 != number);
                self.read_to.push((number, to.max(from)));
                self.answer(Ok(part.len() as i64))
            }
        }
    }

    fn ui(&mut self, name: &str, args: &[Value], memory: &Memory) -> Answer {
        if name == "ui_begin" {
            self.drawing = Some(Tree::new(int(args, 1)?));
            return Ok(Vec::new());
        }
        if name == "ui_image" && self.drawing.is_some() {
            return self.ui_image(args);
        }
        let Some(tree) = &mut self.drawing else {
            return Err(wrong(format!("{name} outside a picture")));
        };
        if name == "ui_commit" {
            let old = core::mem::replace(&mut self.tree, self.drawing.take().unwrap_or_default());
            self.open_pages(&old);
            self.put_to_sleep(old);
            self.unpack();
            self.changed = true;
            return Ok(Vec::new());
        }
        let id = int(args, 1)?;
        let known = match name {
            "ui_node" => {
                tree.add(id, int(args, 2)?, int(args, 3)?).map_err(wrong)?;
                true
            }
            "ui_prop" => tree.set_prop(id, int(args, 2)?, int(args, 3)?),
            "ui_on" => tree.set_callback(id, int(args, 2)?, int(args, 3)?),
            "ui_address" => tree.set_address(id, text(memory, args, 2)?),
            _ => tree.set_text(id, text(memory, args, 2)?, name == "ui_hint"),
        };
        if known {
            Ok(Vec::new())
        } else {
            Err(wrong(format!("{name} for a node that is not there")))
        }
    }

    /// `ui_image(ui, node, file)`: the node shows the picture in the file. The same file
    /// is not unpacked again while what is in it is the same.
    fn ui_image(&mut self, args: &[Value]) -> Answer {
        let id = int(args, 1)?;
        let number = int(args, 2)?;
        let file = self.handles.iter().find(|h| h.0 == number);
        let Some((_, Handle::File(path))) = file else {
            return Err(wrong("ui_image needs a file"));
        };
        let path = path.clone();
        // How wide the node may be is said after its picture, so what is unpacked is
        // chosen when the whole screen has been drawn.
        let tree = self.drawing.as_ref();
        if tree.and_then(|t| t.find(id)).is_none() {
            return Err(wrong("ui_image for a node that is not there"));
        }
        self.pictures.push((id, number, path));
        Ok(Vec::new())
    }

    /// Holds on to the pages that are no longer on the screen, those left last.
    fn put_to_sleep(&mut self, old: Tree) {
        let shown = |p: &Rc<crate::web::Page>| {
            let mut pages = self.tree.nodes.iter().filter_map(|n| n.page.as_ref());
            pages.any(|s| Rc::ptr_eq(s, p))
        };
        let left = old.nodes.into_iter().filter_map(|n| n.page);
        let left: Vec<_> = left.filter(|p| !shown(p)).collect();
        self.asleep.extend(left);
        let mut pixels = 0;
        let mut from = self.asleep.len();
        for page in self.asleep.iter().rev().take(MOST_ASLEEP) {
            pixels += page.pixels();
            if pixels > MOST_ASLEEP_PIXELS {
                break;
            }
            from -= 1;
        }
        self.asleep.drain(..from);
    }

    /// Reads the web pages of the new picture, keeping those that are still the same.
    fn open_pages(&mut self, old: &Tree) {
        let now = self.now_ms();
        for node in &mut self.tree.nodes {
            if node.kind != Kind::Web {
                continue;
            }
            let before = old.find(node.id).and_then(|i| old.nodes[i].page.clone());
            let page = before.filter(|p| p.is(&node.text, &node.address));
            let mut woken = || {
                let asleep = &mut self.asleep;
                let at = asleep
                    .iter()
                    .position(|p| p.is(&node.text, &node.address))?;
                // One gone to anew is made anew.
                let page = asleep.remove(at);
                self.waking.then_some(page)
            };
            let page = match page {
                Some(page) => page,
                None if let Some(page) = woken() => {
                    self.new_pages.push((node.id, page.title()));
                    page
                }
                None => {
                    let keeper = self.kept.keeper(&node.address, self.system.as_mut());
                    let page = crate::web::Page::live(&node.text, &node.address, now, keeper);
                    let page = Rc::new(page);
                    self.new_pages.push((node.id, page.title()));
                    if page.is_waiting() {
                        let until = self.system.monotonic_ns() + STYLE_NS;
                        self.styling.push((page.clone(), until));
                    }
                    page
                }
            };
            node.page = Some(page);
        }
    }

    /// Unpacks the pictures of the screen that has been drawn: a node with a width of
    /// its own is a small picture in a row or a grid. A file is read once for each time
    /// the app opens it, not every time the screen is drawn.
    fn unpack(&mut self) {
        for (id, number, path) in core::mem::take(&mut self.pictures) {
            let Some(at) = self.tree.find(id) else {
                continue;
            };
            let small = self.tree.nodes[at].number(prop::MAX_WIDTH, 0) > 0;
            let known = self.prints.iter().find(|p| p.0 == number).map(|p| p.1);
            let kept = known.and_then(|print| {
                let from = if small { &self.thumbs } else { &self.unpacked };
                from.iter().find(|u| u.0 == print).map(|u| u.1.clone())
            });
            let picture = match kept {
                Some(picture) => picture,
                None => {
                    // A file that cannot be read shows nothing, as one that is no
                    // picture does.
                    let data = self.system.read(&path).unwrap_or_default();
                    let print = data.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
                        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
                    });
                    self.prints.retain(|p| p.0 != number);
                    if self.prints.len() >= MAX_PRINTS {
                        self.prints.remove(0);
                    }
                    self.prints.push((number, print));
                    if small {
                        self.thumbnail(print, &data)
                    } else {
                        self.whole(print, &data)
                    }
                }
            };
            self.tree.nodes[at].image = picture;
        }
    }

    /// The whole picture of a file, one at a time.
    fn whole(&mut self, print: u64, data: &[u8]) -> Option<Rc<Picture>> {
        if let Some((_, picture)) = self.unpacked.iter().find(|u| u.0 == print) {
            return picture.clone();
        }
        // The large pictures on the screen are let go before the next is unpacked:
        // there is not room for both.
        self.unpacked.clear();
        for node in &mut self.tree.nodes {
            if node.number(prop::MAX_WIDTH, 0) == 0 {
                node.image = None;
            }
        }
        let picture = image::decode(data).map(Rc::new);
        self.unpacked.push((print, picture.clone()));
        picture
    }

    /// The middle of the picture of a file as a small square, kept for the next time.
    fn thumbnail(&mut self, print: u64, data: &[u8]) -> Option<Rc<Picture>> {
        if let Some((_, picture)) = self.thumbs.iter().find(|u| u.0 == print) {
            return picture.clone();
        }
        let picture = image::decode(data).map(|whole| {
            let side = image::THUMB;
            let mut px = alloc::vec![0u32; (side * side) as usize];
            // A small file is made larger too, so that every place is filled.
            image::scaled(&whole, (side, side), true, side, |x, y, p| {
                px[(y * side + x) as usize] = p;
            });
            Rc::new(Picture {
                w: side,
                h: side,
                px,
            })
        });
        if self.thumbs.len() >= MAX_THUMBS {
            self.thumbs.remove(0);
        }
        self.thumbs.push((print, picture.clone()));
        picture
    }

    pub(crate) fn has_shell(&self) -> bool {
        self.shell.is_some()
    }

    /// Gives the waiting read what the shell has written, if it has written anything.
    fn answer_read(&mut self, memory: &mut Memory) -> Result<(), Trap> {
        let (Some(shell), Some((op, at, room))) = (&mut self.shell, self.reading) else {
            return Ok(());
        };
        if !shell.has_output() {
            return Ok(());
        }
        let part = shell.take(room);
        let status = match memory.write(at, part.as_bytes()) {
            Ok(()) => 0,
            Err(_) => Status::BadArgument as i32,
        };
        self.reading = None;
        self.pending.push(Pending {
            op,
            due: 0,
            status,
            value: part.len() as i64,
        });
        Ok(())
    }

    fn folder(&mut self, name: &str, base: &str, args: &[Value], memory: &Memory) -> Answer {
        let wanted = text(memory, args, 1)?;
        let safe = is_safe(&wanted);
        let path = format!("{base}/{wanted}");
        match name {
            "files_dir" | "dir_subdir" => {
                if !safe {
                    return Err(wrong(format!("{name}: a name that is not allowed")));
                }
                Ok(vec![Value::i32(self.give(Handle::Dir(path)))])
            }
            _ if !safe => self.answer(Err(Status::BadArgument)),
            "dir_open" => {
                let found = self.system.read(&path).map(|_| ());
                self.opened(found, path)
            }
            "dir_make" => {
                let made = match self.exists(&path) {
                    true => Err(Status::Denied),
                    false => self
                        .ready(base)
                        .and_then(|()| self.system.make_folder(&path)),
                };
                self.answer(made.map(|()| 0))
            }
            "dir_create" => {
                let made = self
                    .ready(base)
                    .and_then(|()| self.system.write(&path, b""));
                self.opened(made, path)
            }
            _ => {
                let gone = self.system.remove(&path).map(|()| 0);
                self.kept.touched(&path, self.system.as_mut());
                self.answer(gone)
            }
        }
    }

    fn exists(&mut self, path: &str) -> bool {
        // By name in the folder above: a file too large to read is there too.
        let Some((above, name)) = path.rsplit_once('/') else {
            return false;
        };
        let listed = self.system.list(above);
        listed.is_ok_and(|all| all.iter().any(|e| e.name == name))
    }

    /// Whole entries from number `from`, each ended by a NUL. The list is made when the app
    /// asks from the start, so that all of it is from the same moment.
    fn list(&mut self, base: &str, args: &[Value], memory: &mut Memory) -> Answer {
        let (handle, from) = (int(args, 0)?, int(args, 1)?);
        let (at, room) = (int(args, 2)? as u32 as usize, int(args, 3)?);
        let (Ok(from), Ok(room)) = (usize::try_from(from), usize::try_from(room)) else {
            return self.answer(Err(Status::BadArgument));
        };
        if from == 0 {
            // A folder of the app's own that nobody has written in yet is empty. One of
            // the user's that is gone stays gone.
            if self.makes(base) {
                let _ = self.make_way(base);
            }
            self.listings.retain(|l| l.0 != handle);
            match self.system.list(base) {
                Ok(entries) => self.listings.push((handle, entries)),
                Err(status) => return self.answer(Err(status)),
            }
        }
        let known = self.listings.iter().find(|l| l.0 == handle);
        let rest = known.and_then(|l| l.1.get(from..)).unwrap_or(&[]);
        let mut out = String::new();
        for entry in rest {
            let kind = if entry.folder { 'm' } else { 'f' };
            let (size, changed) = (entry.size, entry.changed);
            let line = format!("{kind}\t{size}\t{changed}\t{}\0", entry.name);
            if out.len() + line.len() > room {
                break;
            }
            out.push_str(&line);
        }
        if out.is_empty() && !rest.is_empty() {
            return self.answer(Err(Status::BadArgument));
        }
        let written = memory.write(at, out.as_bytes());
        self.answer(match written {
            Ok(()) => Ok(out.len() as i64),
            Err(_) => Err(Status::BadArgument),
        })
    }

    fn rename(&mut self, base: &str, args: &[Value], memory: &Memory) -> Answer {
        let names = text(memory, args, 1)?;
        let cut = usize::try_from(int(args, 3)?).ok();
        let Some((old, new)) = cut.and_then(|cut| names.split_at_checked(cut)) else {
            return self.answer(Err(Status::BadArgument));
        };
        let Handle::Dir(to) = self.handle(&args[4..])? else {
            return Err(wrong("dir_rename: that is not a folder"));
        };
        if !is_safe(old) || !is_safe(new) {
            return self.answer(Err(Status::BadArgument));
        }
        let (old, new) = (format!("{base}/{old}"), format!("{to}/{new}"));
        let done = if !self.exists(&old) {
            Err(Status::NotFound)
        } else if self.exists(&new) || new.starts_with(&format!("{old}/")) {
            Err(Status::Denied)
        } else {
            self.system.rename(&old, &new)
        };
        self.answer(done.map(|()| 0))
    }

    /// Whether a folder that is not there is made when it is used: the app's own
    /// storage and what is below it, and the home folder itself.
    fn makes(&self, folder: &str) -> bool {
        self.handles.iter().any(|h| match &h.1 {
            Handle::Files(own) => folder
                .strip_prefix(own.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/')),
            Handle::Home(home) => folder == home,
            _ => false,
        })
    }

    /// The folder something is to be made in.
    fn ready(&mut self, folder: &str) -> Result<(), Status> {
        match self.makes(folder) {
            true => self.make_way(folder),
            false => self.system.list(folder).map(|_| ()),
        }
    }

    /// Makes the folder and all above it. That it is there already is as good.
    fn make_way(&mut self, folder: &str) -> Result<(), Status> {
        let ends = folder.match_indices('/').map(|m| m.0).skip(1);
        for end in ends.chain([folder.len()]) {
            let _ = self.system.make_folder(&folder[..end]);
        }
        self.system.list(folder).map(|_| ())
    }

    fn opened(&mut self, result: Result<(), Status>, path: String) -> Answer {
        let answer = result.and_then(|()| match self.give(Handle::File(path)) {
            0 => Err(Status::Io),
            handle => Ok(i64::from(handle)),
        });
        self.answer(answer)
    }

    /// What the file holds as far as this handle knows.
    fn content(&mut self, handle: i32, path: &str) -> Result<Vec<u8>, Status> {
        if self.emptied.contains(&handle) {
            Ok(Vec::new())
        } else {
            self.system.read(path)
        }
    }

    fn file(&mut self, name: &str, path: &str, args: &[Value], memory: &mut Memory) -> Answer {
        let handle = int(args, 0)?;
        match name {
            "file_size" => {
                let size = self.content(handle, path).map(|d| d.len() as i64);
                self.answer(size)
            }
            "file_read" => {
                let (at, len) = (int(args, 1)? as u32 as usize, int(args, 2)?);
                let (Ok(len), Ok(from)) = (usize::try_from(len), usize::try_from(long(args, 3)?))
                else {
                    return self.answer(Err(Status::BadArgument));
                };
                let read = self.content(handle, path).and_then(|data| {
                    // Apps read files as text. One that is not fails here, where the
                    // app can catch it, and not when its bytes come back to be shown.
                    if from == 0 && core::str::from_utf8(&data).is_err() {
                        return Err(Status::BadArgument);
                    }
                    let rest = data.get(from..).unwrap_or(&[]);
                    let part = &rest[..rest.len().min(len)];
                    memory
                        .write(at, part)
                        .map(|()| part.len() as i64)
                        .map_err(|_| Status::BadArgument)
                });
                self.answer(read)
            }
            "file_truncate" => {
                let Ok(len) = usize::try_from(long(args, 1)?) else {
                    return self.answer(Err(Status::BadArgument));
                };
                if len > MAX_FILE {
                    return self.answer(Err(Status::Io));
                }
                if len == 0 {
                    if !self.emptied.contains(&handle) {
                        self.emptied.push(handle);
                    }
                    return self.answer(Ok(0));
                }
                let cut = self.content(handle, path).and_then(|mut data| {
                    data.resize(len, 0);
                    self.system.write(path, &data)
                });
                self.emptied.retain(|&e| e != handle);
                self.answer(cut.map(|()| 0))
            }
            _ => {
                let new = bytes(memory, args, 1)?;
                let Ok(from) = usize::try_from(long(args, 3)?) else {
                    return self.answer(Err(Status::BadArgument));
                };
                let end = from.saturating_add(new.len());
                if end > MAX_FILE {
                    self.emptied.retain(|&e| e != handle);
                    return self.answer(Err(Status::Io));
                }
                let written = self.content(handle, path).and_then(|mut data| {
                    data.resize(data.len().max(end), 0);
                    data[from..end].copy_from_slice(&new);
                    self.system.write(path, &data)
                });
                self.kept.touched(path, self.system.as_mut());
                // Written or not, what is on the machine now is what the file holds.
                self.emptied.retain(|&e| e != handle);
                self.answer(written.map(|()| new.len() as i64))
            }
        }
    }
}

impl Host for HostState {
    fn call(&mut self, module: &str, name: &str, args: &[Value], memory: &mut Memory) -> Answer {
        if module != "tindr" {
            return Err(Trap::UnsupportedImport);
        }
        let handle = self.handle(args)?;
        match (name, handle) {
            ("ui_dark", Handle::Ui) => Ok(vec![Value::i32(i32::from(!self.light))]),
            ("log_write", Handle::Log) => {
                let line = text(memory, args, 1)?;
                self.system.log(&line);
                Ok(Vec::new())
            }
            (
                "ui_begin" | "ui_node" | "ui_text" | "ui_hint" | "ui_prop" | "ui_on" | "ui_commit"
                | "ui_image" | "ui_address",
                Handle::Ui,
            ) => self.ui(name, args, memory),
            ("shell_write", Handle::Shell) => {
                let typed = text(memory, args, 1)?;
                if let Some(shell) = &mut self.shell {
                    shell.write(self.system.as_mut(), &typed);
                }
                self.answer_read(memory)?;
                Ok(Vec::new())
            }
            ("shell_read", Handle::Shell) => {
                let at = int(args, 1)? as u32 as usize;
                let room = int(args, 2)?;
                // One read waits at a time, and it must have room for a character.
                if room < 4 || self.reading.is_some() {
                    return self.answer(Err(Status::BadArgument));
                }
                self.next_op += 1;
                let op = self.next_op;
                self.reading = Some((op, at, room as usize));
                self.answer_read(memory)?;
                Ok(vec![Value::i32(op)])
            }
            ("shell_size", Handle::Shell) => Ok(Vec::new()),
            ("net_get", Handle::Net) => {
                let url = self::text(memory, args, 1)?;
                self.net((!url.is_empty()).then(|| WebRequest {
                    method: "GET".into(),
                    url,
                    headers: Vec::new(),
                    body: Vec::new(),
                    cookies: None,
                }))
            }
            ("net_send", Handle::Net) => {
                let request = self::text(memory, args, 1)?;
                self.net(web_request(&request))
            }
            ("response_status" | "response_header" | "response_read", Handle::Response(came)) => {
                self.response(name, &came, args, memory)
            }
            ("response_close", Handle::Response(_)) => {
                let number = int(args, 0)?;
                self.read_to.retain(|r| r.0 != number);
                self.close(args)
            }
            ("system_usage", Handle::System) => {
                Ok(vec![Value::i64(self.system.usage(int(args, 1)?))])
            }
            ("clock_now", Handle::Clock) => Ok(vec![Value::i64(self.system.wall_ms())]),
            ("clock_monotonic", Handle::Clock) => Ok(vec![Value::i64(self.system.monotonic_ns())]),
            ("clock_sleep", Handle::Clock) => {
                let ns = long(args, 1)?.max(0).saturating_mul(1_000_000);
                let due = self.system.monotonic_ns().saturating_add(ns);
                self.later(due, Ok(0))
            }
            ("files_dir", Handle::Files(base))
            | (
                "dir_subdir" | "dir_open" | "dir_create" | "dir_remove" | "dir_make",
                Handle::Dir(base),
            ) => self.folder(name, &base, args, memory),
            ("setting_get", Handle::Settings) => {
                let value = self.system.setting(&text(memory, args, 1)?);
                let (at, room) = (int(args, 3)? as u32 as usize, int(args, 4)?);
                // Written only when there is room for all of it.
                if usize::try_from(room).is_ok_and(|room| room >= value.len()) {
                    memory
                        .write(at, value.as_bytes())
                        .map_err(|_| wrong("setting_get: the buffer is not in memory"))?;
                }
                Ok(vec![Value::i32(value.len() as i32)])
            }
            ("setting_set", Handle::Settings) => {
                let (name, value) = (text(memory, args, 1)?, text(memory, args, 3)?);
                let status = if name.is_empty() || value.len() > 4096 {
                    Status::BadArgument as i32
                } else if self.system.set_setting(&name, &value) {
                    self.resettled = true;
                    0
                } else {
                    Status::Denied as i32
                };
                Ok(vec![Value::i32(status)])
            }
            ("home_dir", Handle::Home(base)) => Ok(vec![Value::i32(self.give(Handle::Dir(base)))]),
            ("dir_list", Handle::Dir(base)) => self.list(&base, args, memory),
            ("dir_rename", Handle::Dir(base)) => self.rename(&base, args, memory),
            ("file_read" | "file_write" | "file_size" | "file_truncate", Handle::File(path)) => {
                self.file(name, &path, args, memory)
            }
            ("dir_close", Handle::Dir(_)) | ("file_close", Handle::File(_)) => self.close(args),
            _ => Err(wrong(format!("{name} is not for that handle"))),
        }
    }
}

#[cfg(test)]
mod tests {
    //! The host called as a hostile module would call it.
    use super::*;
    use alloc::rc::Rc;
    use core::cell::RefCell;
    use varde_wasm::Memory;

    /// Every path that reaches the machine is written down.
    struct Watched(Rc<RefCell<Vec<String>>>);

    impl System for Watched {
        fn progress(&mut self, _number: u32) -> u8 {
            0
        }
        fn wall_ms(&self) -> i64 {
            0
        }
        fn monotonic_ns(&self) -> i64 {
            0
        }
        fn log(&mut self, line: &str) {
            self.0.borrow_mut().push(format!("log {line}"));
        }
        fn read(&mut self, path: &str) -> Result<Vec<u8>, Status> {
            self.0.borrow_mut().push(path.into());
            Ok(Vec::new())
        }
        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), Status> {
            self.0.borrow_mut().push(format!("{path} {}", data.len()));
            Ok(())
        }
        fn remove(&mut self, path: &str) -> Result<(), Status> {
            self.0.borrow_mut().push(path.into());
            Ok(())
        }
        fn list(&mut self, _: &str) -> Result<Vec<Entry>, Status> {
            Ok(Vec::new())
        }
        fn make_folder(&mut self, path: &str) -> Result<(), Status> {
            self.0.borrow_mut().push(path.into());
            Ok(())
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
            self.0.borrow_mut().push(format!("{from} {to}"));
            Ok(())
        }
    }

    struct App {
        host: HostState,
        memory: Memory,
        seen: Rc<RefCell<Vec<String>>>,
    }

    impl App {
        fn new() -> Self {
            let seen = Rc::new(RefCell::new(Vec::new()));
            let system = Box::new(Watched(seen.clone()));
            Self {
                host: HostState::new(&[Grant::Files, Grant::Clock], "/home/App", system),
                memory: Memory::new(1, None),
                seen,
            }
        }

        fn call(&mut self, name: &str, args: &[i32]) -> Answer {
            let args: Vec<Value> = args.iter().map(|&a| Value::i32(a)).collect();
            self.host.call("tindr", name, &args, &mut self.memory)
        }

        /// Puts `text` at `at` in the app's memory and gives (pointer, length).
        fn text(&mut self, at: usize, text: &str) -> (i32, i32) {
            self.memory.write(at, text.as_bytes()).expect("room");
            (at as i32, text.len() as i32)
        }

        fn number(&mut self, name: &str, args: &[i32]) -> i32 {
            let answer = self.call(name, args).expect("no trap");
            answer[0].as_i32().expect("a number")
        }
    }

    #[test]
    fn a_name_is_something_and_stays_below() {
        assert!(is_safe("a/b"));
        for bad in ["", ".", "..", "a/..", "/a", "a/", "a\0", "a\n", "a\t"] {
            assert!(!is_safe(bad), "{bad:?}");
        }
    }

    #[test]
    fn no_name_leads_out_of_the_folder() {
        let mut app = App::new();
        let (at, len) = app.text(0, "data");
        let folder = app.number("files_dir", &[3, at, len]);
        for bad in [
            "..",
            "../x",
            "a/../../x",
            "/etc",
            "",
            ".",
            "a//b",
            "a\0b",
            "a\nb",
        ] {
            let (at, len) = app.text(64, bad);
            app.seen.borrow_mut().clear();
            assert!(app.call("files_dir", &[3, at, len]).is_err(), "{bad:?}");
            assert!(
                app.call("dir_subdir", &[folder, at, len]).is_err(),
                "{bad:?}"
            );
            for op in ["dir_open", "dir_create", "dir_remove", "dir_make"] {
                app.number(op, &[folder, at, len]);
                let [_, status, _] = app.host.take_due().expect("an answer");
                assert_eq!(status.as_i32(), Some(3), "{op} {bad:?}");
            }
            assert!(
                app.seen.borrow().is_empty(),
                "{bad:?}: {:?}",
                app.seen.borrow()
            );
        }
    }

    #[test]
    fn a_handle_only_does_what_it_is_for() {
        let mut app = App::new();
        let (at, len) = app.text(0, "hei");
        assert!(app.call("log_write", &[1, at, len]).is_ok());
        // The window, the files and a number nobody gave out are not the log.
        for handle in [2, 3, 4, 99, 0, -1] {
            assert!(
                app.call("log_write", &[handle, at, len]).is_err(),
                "{handle}"
            );
        }
        assert!(app.call("clock_now", &[3]).is_err());
        assert!(app.call("files_dir", &[4, at, len]).is_err());
        assert!(app.call("file_size", &[3]).is_err());
        assert_eq!(app.seen.borrow().as_slice(), ["log hei"]);
        // Nothing outside `tindr`, and nothing outside the memory.
        let args = [Value::i32(1), Value::i32(65_530), Value::i32(100)];
        assert!(
            app.host
                .call("env", "log_write", &args, &mut app.memory)
                .is_err()
        );
        assert!(
            app.host
                .call("tindr", "log_write", &args, &mut app.memory)
                .is_err()
        );
    }

    #[test]
    fn an_app_cannot_have_endless_handles_or_files() {
        let mut app = App::new();
        let (at, len) = app.text(0, "d");
        let mut given = 0;
        while app.number("files_dir", &[3, at, len]) != 0 {
            given += 1;
            assert!(given <= MAX_HANDLES, "no end of handles");
        }
        // Log, window, files and clock were there from the start.
        assert_eq!(given, MAX_HANDLES - 4);
        let mut app = App::new();
        let (at, len) = app.text(0, "d");
        let folder = app.number("files_dir", &[3, at, len]);
        app.number("dir_create", &[folder, at, len]);
        let [_, _, file] = app.host.take_due().expect("an answer");
        let file = file.as_i64().expect("a handle") as i32;
        // One byte at the far end of the largest file, and one past it.
        for (from, status) in [(MAX_FILE as i64 - 1, 0), (MAX_FILE as i64, 4)] {
            let args = [
                Value::i32(file),
                Value::i32(at),
                Value::i32(1),
                Value::i64(from),
            ];
            app.host
                .call("tindr", "file_write", &args, &mut app.memory)
                .expect("no trap");
            let [_, got, _] = app.host.take_due().expect("an answer");
            assert_eq!(got.as_i32(), Some(status), "at {from}");
        }
    }

    /// A small machine of its own: files and folders in memory, writes that can be made to
    /// fail, and a rename that would write over anything, so that the host must stop it.
    #[derive(Clone, Default)]
    struct Mem(Rc<RefCell<Disk>>);

    #[derive(Default)]
    struct Disk {
        files: alloc::collections::BTreeMap<String, Vec<u8>>,
        folders: Vec<String>,
        full: bool,
    }

    impl System for Mem {
        fn progress(&mut self, _number: u32) -> u8 {
            0
        }
        fn wall_ms(&self) -> i64 {
            0
        }
        fn monotonic_ns(&self) -> i64 {
            0
        }
        fn log(&mut self, _: &str) {}
        fn read(&mut self, path: &str) -> Result<Vec<u8>, Status> {
            self.0
                .borrow()
                .files
                .get(path)
                .cloned()
                .ok_or(Status::NotFound)
        }
        fn write(&mut self, path: &str, data: &[u8]) -> Result<(), Status> {
            let mut d = self.0.borrow_mut();
            if d.full {
                return Err(Status::Io);
            }
            d.files.insert(path.into(), data.to_vec());
            Ok(())
        }
        fn remove(&mut self, path: &str) -> Result<(), Status> {
            let gone = self.0.borrow_mut().files.remove(path);
            gone.map(|_| ()).ok_or(Status::NotFound)
        }
        fn list(&mut self, path: &str) -> Result<Vec<Entry>, Status> {
            let d = self.0.borrow();
            if !d.folders.iter().any(|f| f == path) {
                return Err(Status::NotFound);
            }
            let names = d.files.keys().map(|n| (n, false));
            let names = names.chain(d.folders.iter().map(|n| (n, true)));
            Ok(names
                .filter_map(|(n, folder)| {
                    let name = n.strip_prefix(path)?.strip_prefix('/')?;
                    (!name.contains('/')).then(|| Entry {
                        name: name.into(),
                        folder,
                        size: 0,
                        changed: 0,
                    })
                })
                .collect())
        }
        fn make_folder(&mut self, path: &str) -> Result<(), Status> {
            let mut d = self.0.borrow_mut();
            if !d.folders.iter().any(|f| f == path) {
                d.folders.push(path.into());
            }
            Ok(())
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
            let mut d = self.0.borrow_mut();
            if let Some(at) = d.folders.iter().position(|f| f == from) {
                d.folders[at] = to.into();
                return Ok(());
            }
            let data = d.files.remove(from).ok_or(Status::NotFound)?;
            d.files.insert(to.into(), data);
            Ok(())
        }
    }

    struct On {
        host: HostState,
        memory: Memory,
        disk: Mem,
        folder: i32,
    }

    impl On {
        fn new() -> Self {
            let disk = Mem::default();
            disk.0.borrow_mut().folders.push("/home".into());
            disk.0.borrow_mut().folders.push("/home/A".into());
            let host = HostState::new(&[Grant::Home], "/home/A", Box::new(disk.clone()));
            let mut on = Self {
                host,
                memory: Memory::new(1, None),
                disk,
                folder: 0,
            };
            let folder = on
                .host
                .call("tindr", "home_dir", &[Value::i32(3)], &mut on.memory);
            on.folder = folder.expect("a folder")[0].as_i32().expect("a handle");
            on
        }

        fn put(&mut self, at: usize, text: &str) -> (i32, i32) {
            self.memory.write(at, text.as_bytes()).expect("room");
            (at as i32, text.len() as i32)
        }

        /// Calls, and gives the status and value of the answer.
        fn run(&mut self, name: &str, args: &[Value]) -> (i32, i64) {
            self.host
                .call("tindr", name, args, &mut self.memory)
                .expect("no trap");
            let [_, status, value] = self.host.take_due().expect("an answer");
            (status.as_i32().unwrap(), value.as_i64().unwrap())
        }

        fn open(&mut self, name: &str) -> i32 {
            let (at, len) = self.put(0, name);
            let args = [Value::i32(self.folder), Value::i32(at), Value::i32(len)];
            let (status, file) = self.run("dir_open", &args);
            assert_eq!(status, 0, "{name}");
            file as i32
        }

        fn write(&mut self, file: i32, from: i64, text: &str) -> i32 {
            let (at, len) = self.put(128, text);
            let args = [
                Value::i32(file),
                Value::i32(at),
                Value::i32(len),
                Value::i64(from),
            ];
            self.run("file_write", &args).0
        }

        fn cut(&mut self, file: i32, len: i64) {
            let args = [Value::i32(file), Value::i64(len)];
            assert_eq!(self.run("file_truncate", &args).0, 0);
        }

        fn close(&mut self, file: i32) {
            self.host
                .call("tindr", "file_close", &[Value::i32(file)], &mut self.memory)
                .expect("closed");
        }

        fn has(&self, name: &str) -> Option<Vec<u8>> {
            self.disk.0.borrow().files.get(name).cloned()
        }

        fn set(&mut self, name: &str, data: &[u8]) {
            self.disk
                .0
                .borrow_mut()
                .files
                .insert(name.into(), data.to_vec());
        }
    }

    #[test]
    fn writing_and_cutting_keeps_what_is_not_written_over() {
        let mut on = On::new();
        on.set("/home/f", b"abcdef");
        let f = on.open("f");
        assert_eq!(on.write(f, 1, "X"), 0);
        assert_eq!(on.has("/home/f").unwrap(), b"aXcdef");
        on.cut(f, 3);
        assert_eq!(on.has("/home/f").unwrap(), b"aXc");
        // Cut to nothing and closed is empty; cut and then written is what was written.
        on.cut(f, 0);
        assert_eq!(
            on.has("/home/f").unwrap(),
            b"aXc",
            "not before something follows"
        );
        assert_eq!(on.write(f, 0, "zz"), 0);
        assert_eq!(on.has("/home/f").unwrap(), b"zz");
        on.cut(f, 0);
        on.close(f);
        assert_eq!(on.has("/home/f").unwrap(), b"");
    }

    #[test]
    fn a_write_that_fails_is_told_and_changes_nothing() {
        let mut on = On::new();
        on.set("/home/f", b"precious");
        let f = on.open("f");
        on.disk.0.borrow_mut().full = true;
        on.cut(f, 0);
        assert_eq!(on.write(f, 0, "new"), Status::Io as i32);
        // There is room again when it is closed: it still does not empty the file.
        on.disk.0.borrow_mut().full = false;
        on.close(f);
        assert_eq!(on.has("/home/f").unwrap(), b"precious");
    }

    #[test]
    fn renaming_and_making_folders_never_writes_over_anything() {
        let mut on = On::new();
        on.set("/home/a", b"1");
        on.set("/home/b", b"2");
        let folder = on.folder;
        let rename = |on: &mut On, from: &str, to: &str| {
            let (at, len) = on.put(0, &format!("{from}{to}"));
            let args = [
                Value::i32(folder),
                Value::i32(at),
                Value::i32(len),
                Value::i32(from.len() as i32),
                Value::i32(folder),
            ];
            on.run("dir_rename", &args).0
        };
        let make = |on: &mut On, name: &str| {
            let (at, len) = on.put(0, name);
            let args = [Value::i32(folder), Value::i32(at), Value::i32(len)];
            on.run("dir_make", &args).0
        };
        assert_eq!(rename(&mut on, "a", "b"), Status::Denied as i32);
        assert_eq!(on.has("/home/b").unwrap(), b"2");
        assert_eq!(rename(&mut on, "none", "c"), Status::NotFound as i32);
        assert_eq!(make(&mut on, "d"), 0);
        assert_eq!(make(&mut on, "d"), Status::Denied as i32);
        assert_eq!(make(&mut on, "a"), Status::Denied as i32);
        assert_eq!(rename(&mut on, "d", "d/e"), Status::Denied as i32);
        assert_eq!(rename(&mut on, "a", "c"), 0);
        assert_eq!(on.has("/home/c").unwrap(), b"1");
    }

    #[test]
    fn a_list_from_the_start_is_of_now() {
        let mut on = On::new();
        on.set("/home/a", b"1");
        let list = |on: &mut On| {
            let args = [
                Value::i32(on.folder),
                Value::i32(0),
                Value::i32(1024),
                Value::i32(1024),
            ];
            let (status, len) = on.run("dir_list", &args);
            assert_eq!(status, 0);
            let bytes = on.memory.read(1024, len as usize).unwrap().to_vec();
            String::from_utf8(bytes).unwrap()
        };
        assert!(list(&mut on).contains("\ta\0"));
        on.set("/home/z", b"1");
        assert!(list(&mut on).contains("\tz\0"));
    }
}
