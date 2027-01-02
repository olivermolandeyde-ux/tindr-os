// SPDX-License-Identifier: Apache-2.0
//! Real apps, built with Varde's own compiler from `testdata/`, run against a machine that
//! is all in memory. What the user does goes in as input; what the app says comes back as
//! views and as pixels.

use crate::tree::{Kind, Look, Node};
use crate::{App, Entry, Input, Key, Mods, PointerKind, Status, System, WebAnswer, WebRequest};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use zelqa_browser::layout::Paint;
use zelqa_design::{Appearance, Color, Palette};
use zelqa_gfx::Canvas;
use zelqa_gfx::Rect;

const BRETT: &[u8] = include_bytes!("../testdata/brett.zel");
const KALKULATOR: &[u8] = include_bytes!("../../../apps/kalkulator/kalkulator.zel");
const NOTAT: &[u8] = include_bytes!("../testdata/notat.zel");
const LAGER: &[u8] = include_bytes!("../testdata/lager.zel");

#[derive(Default)]
struct Disk {
    settings: Vec<(String, String)>,
    /// Every change the app asked for, in order.
    asked: Vec<(String, String)>,
    files: BTreeMap<String, Vec<u8>>,
    folders: Vec<String>,
    log: Vec<String>,
    now_ns: i64,
    /// No room: every write fails.
    full: bool,
    /// Folders cannot be listed.
    unreadable: bool,
    /// Writes to this one path fail.
    refused: String,
    /// Every file written to, in order.
    writes: Vec<String>,
    usage: [i64; 4],
    /// What the net holds: an address, and what its server says.
    pages: BTreeMap<String, (u16, String)>,
    /// What servers want remembered, by address, and what they were told of it.
    wants: BTreeMap<String, String>,
    told: Vec<(String, String)>,
    /// Every address asked for, in order.
    fetches: Vec<String>,
    /// What was sent along with a request: its method, address, headers and body.
    sent: Vec<WebRequest>,
    /// What the servers say the kind of their answers is; nothing when empty.
    kind: String,
    /// The one address that never answers.
    slow: String,
    /// How far the fetches say they have come.
    far: u8,
    /// The fetches that have been given up.
    cancelled: Vec<u32>,
    /// No more fetches are taken on.
    refuses: bool,
}

#[derive(Clone, Default)]
struct Machine(Rc<RefCell<Disk>>);

/// A font with an `A` as wide as 0.5 of its size, in weights from 100 to 900.
/// Forty pixels of red and blue, side by side, twenty high.
const BILDE: &[u8] = include_bytes!("../testdata/bilde.png");

const SKRIFT: &[u8] = include_bytes!("../../zelqa-woff/testdata/glider.woff2");

impl System for Machine {
    fn fetch(&mut self, request: WebRequest) -> Option<u32> {
        let mut disk = self.0.borrow_mut();
        if disk.refuses {
            return None;
        }
        if request.method != "GET" || !request.body.is_empty() {
            disk.sent.push(request.clone());
        }
        // As the real one does, when it has an answer.
        if let (Some(cookies), Some(url)) =
            (&request.cookies, zelqa_fetch::Url::parse(&request.url))
        {
            let now = 1_766_450_000;
            let said = cookies.header(&url, &request.method, now);
            disk.told
                .push((request.url.clone(), said.unwrap_or_default()));
            if let Some(wants) = disk.wants.get(&request.url) {
                let headers = [("Set-Cookie".to_string(), wants.clone())];
                cookies.take(&url, &headers, now);
            }
        }
        disk.fetches.push(request.url);
        u32::try_from(disk.fetches.len() - 1).ok()
    }
    fn progress(&mut self, _number: u32) -> u8 {
        self.0.borrow().far
    }
    fn cancel(&mut self, number: u32) {
        self.0.borrow_mut().cancelled.push(number);
    }
    fn fetched(&mut self, number: u32) -> Option<Result<WebAnswer, ()>> {
        let disk = self.0.borrow();
        let url = disk.fetches.get(number as usize)?.clone();
        if url == disk.slow {
            return None;
        }
        Some(match disk.pages.get(&url) {
            Some((status, body)) => Ok(WebAnswer {
                status: *status,
                url,
                headers: match disk.kind.as_str() {
                    "" => Vec::new(),
                    kind => Vec::from([("content-type".to_string(), kind.to_string())]),
                },
                // A file of another kind than words is named here.
                body: match body.as_str() {
                    "skrift" => SKRIFT.to_vec(),
                    "bilde" => BILDE.to_vec(),
                    body => body.as_bytes().to_vec(),
                },
            }),
            None => Err(()),
        })
    }
    fn setting(&mut self, name: &str) -> String {
        let disk = self.0.borrow();
        let found = disk.settings.iter().find(|s| s.0 == name);
        found.map(|s| s.1.clone()).unwrap_or_default()
    }
    fn set_setting(&mut self, name: &str, value: &str) -> bool {
        let mut disk = self.0.borrow_mut();
        disk.asked.push((name.into(), value.into()));
        match disk.settings.iter_mut().find(|s| s.0 == name) {
            Some(setting) => setting.1 = value.into(),
            None => disk.settings.push((name.into(), value.into())),
        }
        true
    }
    fn wall_ms(&self) -> i64 {
        1_766_450_000_000
    }
    fn monotonic_ns(&self) -> i64 {
        self.0.borrow().now_ns
    }
    fn log(&mut self, line: &str) {
        self.0.borrow_mut().log.push(line.into());
    }
    fn usage(&mut self, what: i32) -> i64 {
        let disk = self.0.borrow();
        usize::try_from(what).map_or(0, |i| *disk.usage.get(i).unwrap_or(&0))
    }
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        let disk = self.0.borrow();
        disk.files.get(path).cloned().ok_or(Status::NotFound)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), Status> {
        let folder = &path[..path.rfind('/').unwrap_or(0)];
        let mut disk = self.0.borrow_mut();
        if disk.full || (disk.refused == path && !data.is_empty()) {
            return Err(Status::Io);
        }
        if !disk.folders.iter().any(|f| f == folder) {
            return Err(Status::NotFound);
        }
        disk.writes.push(path.into());
        disk.files.insert(path.into(), data.to_vec());
        Ok(())
    }
    fn remove(&mut self, path: &str) -> Result<(), Status> {
        let mut disk = self.0.borrow_mut();
        let below = format!("{path}/");
        if disk.folders.iter().any(|f| f == path) {
            // As the machine does it: only an empty folder may go.
            let files = disk.files.keys().chain(disk.folders.iter());
            if files.into_iter().any(|n| n.starts_with(&below)) {
                return Err(Status::Denied);
            }
            disk.folders.retain(|f| f != path);
            Ok(())
        } else if disk.files.remove(path).is_some() {
            Ok(())
        } else {
            Err(Status::NotFound)
        }
    }
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, Status> {
        let disk = self.0.borrow();
        if disk.unreadable {
            return Err(Status::Io);
        }
        if !disk.folders.iter().any(|f| f == path) {
            return Err(Status::NotFound);
        }
        let below = |name: &str| {
            let rest = name.strip_prefix(path)?.strip_prefix('/')?;
            (!rest.contains('/')).then(|| String::from(rest))
        };
        let files = disk.files.iter().filter_map(|(name, data)| {
            Some(Entry {
                name: below(name)?,
                folder: false,
                size: data.len() as u64,
                changed: 5,
            })
        });
        let folders = disk.folders.iter().filter_map(|name| {
            Some(Entry {
                name: below(name)?,
                folder: true,
                size: 0,
                changed: 0,
            })
        });
        Ok(folders.chain(files).collect())
    }
    fn make_folder(&mut self, path: &str) -> Result<(), Status> {
        let mut disk = self.0.borrow_mut();
        if disk.folders.iter().any(|f| f == path) {
            return Err(Status::Denied);
        }
        disk.folders.push(path.into());
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        let mut disk = self.0.borrow_mut();
        if let Some(at) = disk.folders.iter().position(|f| f == from) {
            // A folder takes what is in it along.
            disk.folders[at] = to.into();
            let below = format!("{from}/");
            let moved = |name: &str| name.strip_prefix(&below).map(|rest| format!("{to}/{rest}"));
            for folder in &mut disk.folders {
                if let Some(new) = moved(folder) {
                    *folder = new;
                }
            }
            let files = core::mem::take(&mut disk.files);
            disk.files = files
                .into_iter()
                .map(|(name, data)| (moved(&name).unwrap_or(name), data))
                .collect();
            return Ok(());
        }
        let data = disk.files.remove(from).ok_or(Status::NotFound)?;
        disk.files.insert(to.into(), data);
        Ok(())
    }
}

const W: i32 = 640;

struct Bench {
    app: App,
    machine: Machine,
    h: i32,
    k: i32,
}

impl Bench {
    fn open(package: &[u8], h: i32, k: i32) -> Self {
        let machine = Machine::default();
        let mut app = App::load(package, "/home", Box::new(machine.clone())).expect("loads");
        app.resize(W * k, h * k, k);
        app.start();
        assert_eq!(app.stopped(), None);
        Self { app, machine, h, k }
    }

    fn nodes(&self) -> &[Node] {
        &self.app.host.tree.nodes
    }

    /// The node of `kind` with this text.
    /// The field the user names things in: the last one.
    fn last_field(&self) -> usize {
        let fields = self.nodes().iter().rposition(|n| n.kind == Kind::Field);
        fields.expect("a field")
    }

    fn find(&self, kind: Kind, text: &str) -> usize {
        let all = self.nodes().iter();
        let mut hits = all
            .enumerate()
            .filter(|(_, n)| n.kind == kind && n.text == text);
        // The last one: a side bar that names the same folder comes first.
        let hit = hits.next_back();
        hit.unwrap_or_else(|| panic!("no {kind:?} {text:?} in {:?}", self.texts()))
            .0
    }

    fn first(&self, kind: Kind) -> usize {
        let at = self.nodes().iter().position(|n| n.kind == kind);
        at.unwrap_or_else(|| panic!("no {kind:?}"))
    }

    fn texts(&self) -> Vec<String> {
        let nodes = self.nodes().iter().filter(|n| n.kind == Kind::Text);
        nodes.map(|n| n.text.clone()).collect()
    }

    #[track_caller]
    fn shows(&self, text: &str) {
        assert!(
            self.texts().iter().any(|t| t == text),
            "{text:?} is not in {:?}",
            self.texts()
        );
    }

    fn centre(&self, i: usize) -> (i32, i32) {
        let r = self.app.layout.rects[i];
        (r.x + r.w / 2, r.y + r.h / 2)
    }

    fn pointer(&mut self, kind: PointerKind, (x, y): (i32, i32)) {
        self.app.input(Input::Pointer { kind, x, y });
        assert_eq!(self.app.stopped(), None);
    }

    fn click_at(&mut self, at: (i32, i32)) {
        self.pointer(PointerKind::Down, at);
        self.pointer(PointerKind::Up, at);
    }

    #[track_caller]
    fn click(&mut self, text: &str) {
        let at = self.centre(self.find(Kind::Button, text));
        self.click_at(at);
    }

    fn key(&mut self, key: Key) {
        self.app.input(Input::Key(key, Mods::default()));
    }

    fn ctrl(&mut self, c: char) {
        let mods = Mods {
            ctrl: true,
            ..Mods::default()
        };
        self.app.input(Input::Key(Key::Char(c), mods));
    }

    fn write(&mut self, text: &str) {
        for c in text.chars() {
            self.key(Key::Char(c));
        }
    }

    fn wait(&mut self, ms: i64) {
        self.machine.0.borrow_mut().now_ns += ms * 1_000_000;
        self.app.tick();
    }

    fn picture(&mut self, p: &Palette) -> Vec<u32> {
        let (w, h) = ((W * self.k) as u32, (self.h * self.k) as u32);
        let mut px = vec![0x0020_242a_u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w, h).expect("a canvas");
        self.app.draw(&mut c, p);
        px
    }

    fn field_text(&self) -> String {
        self.nodes()[self.first(Kind::Field)].text.clone()
    }
}

fn dark() -> &'static Palette {
    Appearance::Dark.palette()
}

#[test]
fn a_click_reaches_the_app_and_it_draws_again() {
    let mut b = Bench::open(BRETT, 900, 1);
    b.shows("Trykket 0 ganger");
    let before = b.picture(dark());
    b.click("Øk");
    b.click("Øk");
    b.shows("Trykket 2 ganger");
    assert!(b.app.is_stale());
    assert_ne!(b.picture(dark()), before);
    b.click("5");
    b.shows("Trykket 5 ganger");
    // Pressing and letting go somewhere else is not a press.
    let button = b.centre(b.find(Kind::Button, "Øk"));
    b.pointer(PointerKind::Down, button);
    b.pointer(PointerKind::Up, (button.0, button.1 + 300));
    b.shows("Trykket 5 ganger");
}

#[test]
fn writing_in_a_field_goes_to_the_app() {
    let mut b = Bench::open(BRETT, 900, 1);
    let field = b.centre(b.last_field());
    b.click_at(field);
    assert!(b.app.is_writing());
    b.write("Åse Ørn");
    b.shows("Hei Åse Ørn");
    b.key(Key::Backspace);
    b.shows("Hei Åse Ør");
    b.ctrl('z');
    b.shows("Hei Åse Ørn");
    b.ctrl('a');
    b.ctrl('c');
    b.key(Key::End);
    b.ctrl('v');
    b.shows("Hei Åse ØrnÅse Ørn");
    assert_eq!(b.field_text(), "Åse ØrnÅse Ørn");
    // With the keyboard in a field, a letter is not a shortcut.
    b.key(Key::Char('k'));
    b.shows("Trykket 0 ganger");
}

#[test]
fn keys_press_tab_moves_and_shortcuts_work() {
    let mut b = Bench::open(BRETT, 900, 1);
    b.key(Key::Char('k'));
    b.key(Key::Enter);
    b.shows("Trykket 11 ganger");
    b.ctrl('K');
    b.shows("Trykket 12 ganger");
    b.key(Key::Tab);
    b.key(Key::Char(' '));
    b.shows("Trykket 13 ganger");
    b.key(Key::Tab);
    b.key(Key::Enter);
    b.shows("Trykket 23 ganger");
}

#[test]
fn switches_sliders_and_pickers_answer() {
    let mut b = Bench::open(BRETT, 900, 1);
    let at = b.centre(b.first(Kind::Switch));
    b.click_at(at);
    let at = b.centre(b.first(Kind::Checkbox));
    b.click_at(at);
    b.shows("Lyd true, sett true, volum 30, farge Rød");
    // The far end of the slider, and dragged past it.
    let r = b.app.layout.rects[b.first(Kind::Slider)];
    b.pointer(PointerKind::Down, (r.x + r.w / 2, r.y + r.h / 2));
    b.pointer(PointerKind::Move, (r.x + r.w + 90, r.y + 200));
    b.pointer(PointerKind::Up, (r.x + r.w + 90, r.y + 200));
    b.shows("Lyd true, sett true, volum 50, farge Rød");
    b.key(Key::Left);
    b.shows("Lyd true, sett true, volum 49, farge Rød");
    let at = b.centre(b.first(Kind::Picker));
    b.click_at(at);
    let (w, h) = (b.app.layout.rects[b.first(Kind::Picker)], b.h);
    let list = crate::paint::list_of(w, 3, h, 1);
    b.click_at((list.x + 20, list.y + 4 + 32 * 2 + 16));
    b.shows("Lyd true, sett true, volum 49, farge Blå");
    b.key(Key::Enter);
    b.key(Key::Up);
    b.key(Key::Enter);
    b.shows("Lyd true, sett true, volum 49, farge Grønn");
}

#[test]
fn hover_right_click_and_drop_reach_their_node() {
    let mut b = Bench::open(BRETT, 900, 1);
    let basket = b.centre(b.find(Kind::Button, "Kurv 0"));
    b.pointer(PointerKind::Move, basket);
    b.shows("Meny 0, over true");
    b.pointer(PointerKind::Right, basket);
    b.shows("Meny 1, over true");
    b.pointer(PointerKind::Leave, (0, 0));
    b.shows("Meny 1, over false");
    let apple = b.centre(b.find(Kind::Button, "Eple"));
    b.pointer(PointerKind::Down, apple);
    b.pointer(PointerKind::Move, basket);
    b.pointer(PointerKind::Up, basket);
    b.find(Kind::Button, "Kurv 7");
}

#[test]
fn a_long_list_scrolls_and_the_window_too() {
    let mut b = Bench::open(BRETT, 900, 1);
    let scroll = b.first(Kind::Scroll);
    let r = b.app.layout.rects[scroll];
    assert!(r.h >= 40, "{r:?}");
    assert!(
        b.app
            .layout
            .reach
            .iter()
            .any(|a| a.0 == scroll && a.1 > 500)
    );
    let row = b.find(Kind::Button, "Rad 30");
    let before = b.app.layout.rects[row];
    b.app.input(Input::Scroll {
        x: r.x + 10,
        y: r.y + 10,
        dy: 100,
    });
    assert_eq!(b.app.layout.rects[row].y, before.y - 100);
    // What has gone out of the area cannot be clicked: the click lands on what is seen
    // there instead.
    let first = b.centre(b.find(Kind::Button, "Rad 1"));
    assert!(first.1 < r.y);
    b.click_at(first);
    assert!(
        !b.texts().contains(&"Trykket 101 ganger".into()),
        "{:?}",
        b.texts()
    );
    // A small window scrolls as a whole.
    let mut b = Bench::open(BRETT, 300, 1);
    assert!(b.app.whole > 100);
    let button = b.find(Kind::Button, "Øk");
    let before = b.app.layout.rects[button].y;
    b.app.input(Input::Scroll { x: 5, y: 5, dy: 40 });
    assert_eq!(b.app.layout.rects[button].y, before - 40);
}

#[test]
fn the_bar_beside_a_list_can_be_dragged() {
    let mut b = Bench::open(BRETT, 900, 1);
    let scroll = b.first(Kind::Scroll);
    let r = b.app.layout.rects[scroll];
    let id = b.nodes()[scroll].id;
    let x = r.x + r.w - 6;
    b.pointer(PointerKind::Down, (x, r.y + 6));
    b.pointer(PointerKind::Move, (x, r.y + r.h + 500));
    b.pointer(PointerKind::Up, (x, r.y + r.h + 500));
    let reach = b.app.layout.reach.iter().find(|a| a.0 == scroll);
    let gone = b.app.scrolled.iter().find(|s| s.0 == id);
    assert_eq!(gone.map(|s| s.1), reach.map(|a| a.1));
}

#[test]
fn files_are_really_written_read_and_removed() {
    let mut b = Bench::open(LAGER, 400, 1);
    let at = b.centre(b.last_field());
    b.click_at(at);
    b.write("blåbær i skogen");
    b.click("Lagre");
    b.wait(0);
    b.shows("Lagret");
    assert_eq!(b.field_text(), "");
    let stored = b.machine.0.borrow().files.clone();
    assert_eq!(
        stored
            .get("/home/Lager/notater/idag.txt")
            .map(Vec::as_slice),
        Some("blåbær i skogen".as_bytes()),
        "{:?}",
        stored.keys().collect::<Vec<_>>()
    );
    b.click("Last");
    b.wait(0);
    b.shows("Lastet");
    assert_eq!(b.field_text(), "blåbær i skogen");
    b.click("Slett");
    b.wait(0);
    b.shows("Slettet");
    assert!(b.machine.0.borrow().files.is_empty());
    b.click("Last");
    b.wait(0);
    assert!(b.texts()[0].starts_with("Feil:"), "{:?}", b.texts());
}

#[test]
fn an_app_waits_without_stopping_anything() {
    let mut b = Bench::open(LAGER, 400, 1);
    b.click("Vent");
    b.wait(0);
    b.shows("Venter");
    assert_eq!(b.app.next_due(), Some(500_000_000));
    b.wait(499);
    b.shows("Venter");
    b.wait(1);
    b.shows("Ferdig");
    assert_eq!(b.app.next_due(), None);
}

#[test]
fn a_bigger_screen_gives_the_same_views_twice_as_large() {
    let one = Bench::open(BRETT, 900, 1);
    let two = Bench::open(BRETT, 900, 2);
    let (a, b) = (&one.app.layout.rects, &two.app.layout.rects);
    assert_eq!(a.len(), b.len());
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        let off = |one: i32, two: i32| (two - 2 * one).abs();
        assert!(
            off(a.x, b.x) <= 8 && off(a.w, b.w) <= 12 && off(a.y, b.y) <= 16,
            "node {i} {:?}: {a:?} and {b:?}",
            one.nodes()[i].kind
        );
    }
}

#[test]
fn a_module_that_is_not_one_is_turned_away() {
    let machine = Box::new(Machine::default());
    assert!(App::load(b"hei", "/home", machine).is_err());
    let mut broken = BRETT.to_vec();
    broken.truncate(broken.len() - 100);
    assert!(App::load(&broken, "/home", Box::new(Machine::default())).is_err());
}

/// Written out as pictures to look at, when `ZELQA_SHOW` names a folder.
#[test]
fn pictures() {
    let Ok(folder) = std::env::var("ZELQA_SHOW") else {
        return;
    };
    for (name, look) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        let mut b = Bench::open(BRETT, 900, 2);
        let at = b.centre(b.last_field());
        b.click_at(at);
        b.write("Åse");
        let p = look.palette();
        let mut px = vec![0u32; (W * 2 * b.h * 2) as usize];
        let mut c = Canvas::new(&mut px, W as u32 * 2, b.h as u32 * 2).expect("a canvas");
        c.fill(p.surface);
        b.app.draw(&mut c, p);
        let mut out = format!("P6 {} {} 255\n", W * 2, b.h * 2).into_bytes();
        for v in px {
            out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]);
        }
        std::fs::create_dir_all(&folder).expect("a folder");
        std::fs::write(format!("{folder}/brett-{name}.ppm"), out).expect("written");
        let mut b = Bench::open(KALKULATOR, 440, 2);
        for c in "240*10=".chars() {
            b.key(Key::Char(c));
        }
        b.app.resize(640, 1200, 2);
        b.app.resize(640, b.app.natural_height(), 2);
        let h = b.app.natural_height();
        let mut px = vec![0u32; (640 * h) as usize];
        let mut c = Canvas::new(&mut px, 640, h as u32).expect("a canvas");
        c.fill(p.surface);
        b.app.draw(&mut c, p);
        let mut out = format!("P6 640 {h} 255\n").into_bytes();
        for v in px {
            out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]);
        }
        std::fs::write(format!("{folder}/kalk-{name}.ppm"), out).expect("written");
        let mut b = filer();
        settle(&mut b);
        b.click("notat.txt");
        settle(&mut b);
        let (w, h) = (1720u32, 1120u32);
        b.app.resize(w as i32, h as i32, 2);
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w, h).expect("a canvas");
        c.fill(p.surface);
        b.app.draw(&mut c, p);
        let mut out = format!("P6 {w} {h} 255\n").into_bytes();
        for v in px {
            out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]);
        }
        std::fs::write(format!("{folder}/filer-{name}.ppm"), out).expect("written");
    }
}

/// What the calculator's two lines say.
fn lines(b: &Bench) -> (String, String) {
    let t = b.texts();
    (t[0].clone(), t[1].clone())
}

/// Types a sum on a fresh calculator and gives the answer.
fn sum(keys: &str) -> String {
    let mut b = Bench::open(KALKULATOR, 440, 1);
    for c in keys.chars() {
        match c {
            '\n' => b.key(Key::Enter),
            '<' => b.key(Key::Backspace),
            c => b.key(Key::Char(c)),
        }
    }
    lines(&b).1
}

#[test]
fn the_calculator_works_with_exact_numbers() {
    for (keys, answer) in [
        ("0,1+0,2=", "0,3"),
        ("2+3*4\n", "14"),
        ("(2+3)*4=", "20"),
        ("1/3=", "ca. 0,333333"),
        ("1/3=*3=", "1"),
        ("2+2=*5=", "20"),
        ("2+2=7=", "7"),
        ("200*10%=", "20"),
        ("-5+2=", "-3"),
        ("1/0=", "Går ikke"),
        ("2+=", "Går ikke"),
        ("999999999999=", "999999999999"),
        ("100000*100000=", "10000000000"),
        ("5000000000=", "5000000000"),
        ("9999999999*9999999999=", "Går ikke"),
        ("999999999999999999999=", "Går ikke"),
        ("1.5+1=", "2,5"),
        ("1,5+1=", "2,5"),
        ("1/7+1/11+1/13=", "ca. 0,310689"),
        ("9999999/10000000=", "ca. 1"),
        ("-1/3+1/3=", "0"),
        ("12<3+1=", "14"),
        ("1/8=", "0,125"),
        ("c=", "0"),
    ] {
        assert_eq!(sum(keys), answer, "{keys}");
    }
}

#[test]
fn the_calculator_is_clicked_and_fits_its_window() {
    let mut b = Bench::open(KALKULATOR, 700, 1);
    for key in ["7", "×", "6", "="] {
        b.click(key);
    }
    assert_eq!(lines(&b), ("7×6".into(), "42".into()));
    b.click("⌫");
    // While a sum is written it stands large, with nothing above it.
    assert_eq!(lines(&b), (" ".into(), "7×".into()));
    b.click("C");
    assert_eq!(lines(&b), (" ".into(), "0".into()));
    // Everything is inside the window, at the height the app asks for.
    b.app.resize(300, 900, 1);
    b.app.resize(300, b.app.natural_height(), 1);
    let h = b.app.natural_height();
    // Low enough for a screen of 768 lines with the bar and the dock.
    assert!((300..=520).contains(&h), "{h}");
    for r in &b.app.layout.rects {
        assert!(
            r.x >= 0 && r.y >= 0 && r.x + r.w <= 300 && r.y + r.h <= h,
            "{r:?}"
        );
    }
    assert_eq!(b.app.whole, 0);
}

/// The text of the app's field of many lines, as the app last said it is.
fn said(b: &Bench) -> String {
    let t = b.texts();
    t[1].strip_prefix("Innhold: ").unwrap_or("").into()
}

#[test]
fn many_lines_are_written_marked_and_taken_back() {
    let mut b = Bench::open(NOTAT, 500, 1);
    let area = b.first(Kind::TextArea);
    let r = b.app.layout.rects[area];
    // It takes the height that is left, above the line that shows what it holds.
    assert!(r.h > 250, "{r:?}");
    // A click under the last line puts the caret at its end.
    b.click_at((r.x + r.w - 20, r.y + 14 + 22 + 8));
    assert!(b.app.is_writing());
    b.key(Key::Enter);
    b.write("tre");
    assert_eq!(said(&b), "en\nto\ntre");
    b.key(Key::Up);
    b.key(Key::Home);
    b.write("-");
    assert_eq!(said(&b), "en\n-to\ntre");
    b.ctrl('z');
    assert_eq!(said(&b), "en\nto\ntre");
    // Marked with the pointer from the start to the end of the first line.
    b.pointer(PointerKind::Down, (r.x + 15, r.y + 20));
    b.pointer(PointerKind::Move, (r.x + 300, r.y + 20));
    b.pointer(PointerKind::Up, (r.x + 300, r.y + 20));
    b.write("x");
    assert_eq!(said(&b), "x\nto\ntre");
}

#[test]
fn a_long_text_scrolls_to_where_the_caret_is() {
    let mut b = Bench::open(NOTAT, 300, 1);
    let area = b.first(Kind::TextArea);
    let id = b.nodes()[area].id;
    let at = b.centre(area);
    b.click_at(at);
    b.ctrl('a');
    b.key(Key::Delete);
    for i in 0..40 {
        b.write(&format!("linje {i}"));
        b.key(Key::Enter);
    }
    let gone = |b: &Bench| b.app.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
    assert!(gone(&b) > 500, "{}", gone(&b));
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    b.app.input(Input::Key(Key::Home, mods));
    assert_eq!(gone(&b), 0);
}

#[test]
fn escape_and_c_clear_the_calculator() {
    for clear in [Key::Escape, Key::Char('c'), Key::Char('C')] {
        let mut b = Bench::open(KALKULATOR, 440, 1);
        b.write("12+3=");
        b.key(clear);
        assert_eq!(lines(&b), (" ".into(), "0".into()), "{clear:?}");
    }
}

/// The built apps that ship are built from the sources beside them: the lock file that
/// Varde's compiler writes holds a hash of the source it saw.
#[test]
fn the_shipped_app_is_built_from_its_source() {
    macro_rules! app {
        ($name:literal) => {
            (
                include_bytes!(concat!("../../../apps/", $name, "/", $name, ".varde")).as_slice(),
                include_str!(concat!("../../../apps/", $name, "/varde.lock")),
            )
        };
    }
    for (source, lock) in [
        app!("bilder"),
        app!("editor"),
        app!("filer"),
        app!("innstillinger"),
        app!("kalkulator"),
        app!("nett"),
        app!("system"),
        app!("terminal"),
    ] {
        let hash = source.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
        let line = format!("source_fingerprint = \"fnv1a64:{hash:016x}\"");
        assert!(lock.contains(&line), "build the app again: {line}");
    }
}

const FILER: &[u8] = include_bytes!("../../../apps/filer/filer.zel");

/// A file manager on a machine with a few files already there.
fn filer() -> Bench {
    let machine = Machine::default();
    {
        let mut m = machine.clone();
        m.make_folder("/home").unwrap();
        // A home that has been set up: the standard folders are not made again.
        m.write("/home/.oppsett", b"").unwrap();
        m.make_folder("/home/bilder").unwrap();
        m.write("/home/notat.txt", "blåbær\n".as_bytes()).unwrap();
        m.write("/home/aa.txt", b"x").unwrap();
    }
    let mut app = App::load(FILER, "/home", Box::new(machine.clone())).expect("loads");
    // The size its window has.
    app.resize(860, 560, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 580,
        k: 1,
    };
    b.wait(0);
    assert_eq!(b.app.stopped(), None);
    b
}

fn settle(b: &mut Bench) {
    for _ in 0..8 {
        b.wait(0);
    }
}

fn buttons(b: &Bench) -> Vec<String> {
    let all = b.nodes().iter().filter(|n| n.kind == Kind::Button);
    all.map(|n| n.text.clone()).collect()
}

#[test]
fn the_file_manager_shows_what_is_really_there() {
    let mut b = filer();
    settle(&mut b);
    let names = buttons(&b);
    let at = |n: &str| names.iter().position(|x| x == n).expect(n);
    // Folders first, then files by name.
    assert!(
        at("bilder") < at("aa.txt") && at("aa.txt") < at("notat.txt"),
        "{names:?}"
    );
    b.shows("9 byte");
    b.shows("1 byte");
    b.click("notat.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær\n");
    b.click("Slett");
    settle(&mut b);
    // Asked twice.
    assert!(b.machine.0.borrow().files.contains_key("/home/notat.txt"));
    // The button that was pressed is now the way out, so a double click removes nothing.
    b.click("Avbryt");
    settle(&mut b);
    b.click("Slett");
    settle(&mut b);
    b.click("Til papirkurven");
    settle(&mut b);
    assert!(!b.machine.0.borrow().files.contains_key("/home/notat.txt"));
    assert!(!buttons(&b).contains(&"notat.txt".into()));
}

#[test]
fn folders_and_files_are_made_renamed_and_entered() {
    let mut b = filer();
    settle(&mut b);
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("dok");
    b.click("Ny mappe");
    settle(&mut b);
    assert!(
        b.machine
            .0
            .borrow()
            .folders
            .iter()
            .any(|f| f == "/home/dok")
    );
    b.click("dok");
    settle(&mut b);
    b.click("dok");
    settle(&mut b);
    b.shows("Hjem › dok");
    b.shows("Mappa er tom");
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.ctrl('a');
    b.write("a.txt");
    b.click("Ny fil");
    settle(&mut b);
    assert!(b.machine.0.borrow().files.contains_key("/home/dok/a.txt"));
    b.click("a.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("hei");
    settle(&mut b);
    assert_eq!(
        b.machine
            .0
            .borrow()
            .files
            .get("/home/dok/a.txt")
            .map(Vec::as_slice),
        Some(&b"hei"[..])
    );
    // A name with a slash in it goes nowhere.
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.ctrl('a');
    b.write("../x");
    b.click("Ny fil");
    settle(&mut b);
    b.shows("Et navn kan ikke begynne med punktum");
    assert!(!b.machine.0.borrow().files.keys().any(|k| k.contains("..")));
    b.click("‹");
    settle(&mut b);
    b.shows("Hjem");
}

#[test]
fn going_elsewhere_loses_nothing_that_was_written() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("mer ");
    settle(&mut b);
    let saved = b.machine.0.borrow().files["/home/notat.txt"].clone();
    assert!(String::from_utf8_lossy(&saved).contains("mer"), "{saved:?}");
    b.click("aa.txt");
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    assert!(b.nodes()[b.first(Kind::TextArea)].text.contains("mer"));
}

#[test]
fn a_new_file_never_takes_the_place_of_one_that_appeared_meanwhile() {
    let mut b = filer();
    settle(&mut b);
    b.machine
        .clone()
        .write("/home/rapport.txt", b"viktig")
        .unwrap();
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("rapport.txt");
    b.click("Ny fil");
    settle(&mut b);
    b.shows("Navnet er tatt");
    assert_eq!(b.machine.0.borrow().files["/home/rapport.txt"], b"viktig");
}

#[test]
fn a_save_that_fails_leaves_what_was_there() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    b.machine.0.borrow_mut().full = true;
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("x");
    settle(&mut b);
    assert!(
        b.texts().iter().any(|t| t.starts_with("Ikke lagret")),
        "{:?}",
        b.texts()
    );
    assert_eq!(
        b.machine.0.borrow().files["/home/notat.txt"],
        "blåbær\n".as_bytes()
    );
}

#[test]
fn the_shipped_file_manager_is_built_from_its_source() {
    let source = include_bytes!("../../../apps/filer/filer.varde");
    let lock = include_str!("../../../apps/filer/varde.lock");
    let hash = source.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let line = format!("source_fingerprint = \"fnv1a64:{hash:016x}\"");
    assert!(lock.contains(&line), "build the app again: {line}");
}

#[test]
fn two_clicks_in_the_same_place_delete_nothing() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    let at = b.centre(b.find(Kind::Button, "Slett"));
    for _ in 0..3 {
        b.click_at(at);
        settle(&mut b);
    }
    assert!(b.machine.0.borrow().files.contains_key("/home/notat.txt"));
    b.shows("Legge notat.txt i papirkurven?");
}

#[test]
fn the_name_field_is_empty_in_a_folder_just_entered() {
    let mut b = filer();
    settle(&mut b);
    b.click("bilder");
    settle(&mut b);
    b.click("bilder");
    settle(&mut b);
    b.shows("Hjem › bilder");
    assert_eq!(b.field_text(), "");
    b.click("Ny mappe");
    settle(&mut b);
    b.shows("Skriv et navn først");
    assert!(
        !b.machine
            .0
            .borrow()
            .folders
            .iter()
            .any(|f| f == "/home/bilder/bilder")
    );
}

#[test]
fn a_long_list_leaves_the_right_column_clear_and_a_file_keeps_room() {
    let mut b = filer();
    for i in 0..30 {
        b.machine
            .clone()
            .write(&format!("/home/fil{i:02}.txt"), b"x")
            .unwrap();
    }
    // The listing is read again when something is made.
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("ny");
    b.click("Ny mappe");
    settle(&mut b);
    // The list: the side bar scrolls too, and stands before it.
    let scroll = b.nodes().iter().rposition(|n| n.kind == Kind::Scroll);
    let scroll = scroll.expect("a list");
    let area = b.app.layout.rects[scroll];
    assert!(b.app.layout.reach.iter().any(|a| a.0 == scroll && a.1 > 0));
    let bar = area.x + area.w - crate::paint::BAR_W;
    for (i, n) in b.nodes().iter().enumerate() {
        let inside = b.app.layout.clips[i] != Rect::new(0, 0, 0, 0);
        let r = b.app.layout.rects[i];
        if inside && n.kind == Kind::Text && r.x > area.x && r.x < area.x + area.w {
            assert!(
                r.x + r.w <= bar || r.y < area.y || r.y > area.y + area.h,
                "{:?} {r:?} under the bar at {bar}",
                n.text
            );
        }
    }
    b.click("fil00.txt");
    settle(&mut b);
    let text = b.app.layout.rects[b.first(Kind::TextArea)];
    let list = b.nodes().iter().rposition(|n| n.kind == Kind::Scroll);
    let list = b.app.layout.rects[list.expect("a list")];
    // Side by side, both as high as there is room.
    assert!(
        list.w <= 240 && text.x >= list.x + list.w,
        "{list:?} {text:?}"
    );
    assert!(list.h > 250 && text.h == list.h, "{list:?} {text:?}");
    assert_eq!(b.app.whole, 0);
}

#[test]
fn a_file_is_never_written_over_with_another_ones_text() {
    let mut b = filer();
    b.machine
        .clone()
        .write("/home/stor.bin", &vec![b'a'; 20_000])
        .unwrap();
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("ny");
    b.click("Ny mappe");
    settle(&mut b);
    // Both clicked before the app has had the first answer.
    let note = b.centre(b.find(Kind::Button, "notat.txt"));
    b.click_at(note);
    let big = b.centre(b.find(Kind::Button, "stor.bin"));
    b.click_at(big);
    settle(&mut b);
    // The text that was on its way is not shown for the file chosen after it.
    b.shows("For stor til å vises her");
    assert!(!b.nodes().iter().any(|n| n.kind == Kind::TextArea));
    assert_eq!(b.machine.0.borrow().files["/home/stor.bin"].len(), 20_000);
}

#[test]
fn a_long_sum_stays_on_one_line_and_in_the_window() {
    let mut b = Bench::open(KALKULATOR, 440, 1);
    // As high as the window is made: what the app is with nothing typed.
    let high = b.app.natural_height();
    b.app.resize(W, high, 1);
    for c in "999999999999+999999999999+999999".chars() {
        b.key(Key::Char(c));
    }
    let shown = lines(&b).1;
    assert!(
        shown.starts_with("...") && shown.ends_with("999999"),
        "{shown}"
    );
    assert_eq!(b.app.whole, 0, "the keys no longer fit");
    b.key(Key::Escape);
    for c in "1×2×3×4×5×6×7×8×9".chars() {
        b.key(Key::Char(if c == '×' { '*' } else { c }));
    }
    assert!(lines(&b).1.contains('×'));
}

#[test]
fn a_read_for_another_folder_is_dropped() {
    let mut b = filer();
    b.machine
        .clone()
        .write("/home/bilder/notat.txt", b"OTHER")
        .unwrap();
    // Four clicks before the app has had its first answer.
    let click = |b: &mut Bench, name: &str| {
        let at = b.centre(b.find(Kind::Button, name));
        b.click_at(at);
    };
    settle(&mut b);
    click(&mut b, "notat.txt");
    click(&mut b, "bilder");
    click(&mut b, "bilder");
    click(&mut b, "notat.txt");
    settle(&mut b);
    if let Some(at) = b.nodes().iter().position(|n| n.kind == Kind::TextArea) {
        assert_eq!(b.nodes()[at].text, "OTHER");
        let at = b.centre(at);
        b.click_at(at);
        b.write("z");
        settle(&mut b);
    }
    let kept = b.machine.0.borrow().files["/home/bilder/notat.txt"].clone();
    assert!(String::from_utf8_lossy(&kept).contains("OTHER"), "{kept:?}");
}

#[test]
fn choosing_something_else_or_going_up_takes_the_question_with_it() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    b.click("Slett");
    b.shows("Legge notat.txt i papirkurven?");
    b.click("aa.txt");
    settle(&mut b);
    assert!(!buttons(&b).contains(&"Til papirkurven".into()));
    b.click("bilder");
    settle(&mut b);
    b.click("bilder");
    settle(&mut b);
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("inni");
    b.click("Ny mappe");
    settle(&mut b);
    b.click("inni");
    settle(&mut b);
    b.click("‹");
    settle(&mut b);
    // Nothing is chosen there, so there is nothing to ask about.
    b.click("Slett");
    settle(&mut b);
    assert!(
        !buttons(&b).contains(&"Til papirkurven".into()),
        "{:?}",
        buttons(&b)
    );
}

#[test]
fn a_long_name_ends_in_dots_and_keeps_its_line() {
    let name = "aaa Årsrapport for styret og revisor, endelig utgave versjon to.txt";
    let mut b = filer();
    b.machine
        .clone()
        .write(&format!("/home/{name}"), b"x")
        .unwrap();
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("ny");
    b.click("Ny mappe");
    settle(&mut b);
    let button = b.app.layout.rects[b.find(Kind::Button, name)];
    let size = b
        .nodes()
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == Kind::Text && n.text == "1 byte")
        .map(|(i, _)| b.app.layout.rects[i])
        .find(|r| r.y < button.y + button.h && button.y < r.y + r.h);
    let size = size.expect("the size is on the same line as the name");
    assert!(button.x + button.w <= size.x, "{button:?} {size:?}");
    let style = crate::layout::label_style(1);
    let shown = crate::paint::fit(name, &style, button.w - 16);
    assert!(shown.ends_with("..."), "{shown}");
    assert!(crate::layout::width_of(&shown, &style) <= button.w - 16);
}

#[test]
fn an_answer_is_never_shown_without_its_first_digits() {
    let answer = sum("123456789012345/7=");
    // Longer than a line of large text holds, and still all there.
    assert!(answer.starts_with("ca. 17636684144620"), "{answer}");
    assert!(answer.len() > 20, "{answer}");
}

#[test]
fn a_cut_sum_never_starts_in_the_middle_of_a_times_sign() {
    for n in 8..15 {
        for lead in ["", "1"] {
            let mut b = Bench::open(KALKULATOR, 400, 1);
            for c in lead.chars().chain("*1".repeat(n).chars()) {
                b.key(Key::Char(c));
            }
            let shown = lines(&b).1;
            let long = lead.len() + n * 2 > 20;
            assert_eq!(shown.starts_with("..."), long, "{n} {lead}: {shown}");
            assert!(shown.chars().count() <= 23, "{n} {lead}: {shown}");
        }
    }
}

#[test]
fn a_file_someone_else_has_changed_is_left_alone() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    b.machine
        .clone()
        .write("/home/notat.txt", b"from the terminal")
        .unwrap();
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    for c in ["z", "y"] {
        b.write(c);
        settle(&mut b);
    }
    assert_eq!(
        b.machine.0.borrow().files["/home/notat.txt"],
        b"from the terminal"
    );
    b.shows("Ikke lagret: notat.txt er endret et annet sted. Velg den på nytt.");
    // Chosen again, it is theirs that is shown, and writing works.
    b.click("aa.txt");
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "from the terminal");
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("!");
    settle(&mut b);
    b.shows("Lagret");
}

#[test]
fn typing_on_before_the_disk_has_answered_is_no_change_from_outside() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("abcdefghij");
    settle(&mut b);
    b.shows("Lagret");
    let kept = b.machine.0.borrow().files["/home/notat.txt"].clone();
    assert_eq!(kept, b.nodes()[b.first(Kind::TextArea)].text.as_bytes());
}

#[test]
fn what_cannot_be_done_is_said_in_words() {
    let mut b = filer();
    settle(&mut b);
    b.machine
        .clone()
        .write("/home/bilder/inni.txt", b"x")
        .unwrap();
    b.click("bilder");
    b.click("Slett");
    b.click("Til papirkurven");
    settle(&mut b);
    b.shows("Mappa er ikke tom");
    b.click("aa.txt");
    settle(&mut b);
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.ctrl('a');
    b.write(&"å".repeat(24));
    b.click("Ny fil");
    settle(&mut b);
    b.shows("Navnet er for langt");
    // Nothing new, the app's own files aside.
    let files = b
        .machine
        .0
        .borrow()
        .files
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let own = files.iter().filter(|f| !f.contains("/.")).count();
    assert_eq!(own, 3, "{files:?}");
    b.machine.0.borrow_mut().full = true;
    b.click_at(field);
    b.ctrl('a');
    b.write("ny");
    b.click("Ny fil");
    settle(&mut b);
    b.shows("Kunne ikke lage fila. Disken kan være full.");
}

#[test]
fn a_folder_that_cannot_be_read_is_not_called_empty() {
    let machine = Machine::default();
    machine.0.borrow_mut().unreadable = true;
    let mut app = App::load(FILER, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(560, 580, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 580,
        k: 1,
    };
    settle(&mut b);
    b.shows("Kan ikke lese mappa");
    assert!(!b.texts().iter().any(|t| t == "Mappa er tom"));
}

#[test]
fn undo_never_brings_one_files_text_into_another() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("z");
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.ctrl('z');
    settle(&mut b);
    assert_eq!(b.machine.0.borrow().files["/home/aa.txt"], b"x");
}

#[test]
fn rubbing_out_in_the_name_field_does_not_go_up() {
    let mut b = filer();
    settle(&mut b);
    b.click("bilder");
    b.click("bilder");
    settle(&mut b);
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("ab");
    b.key(Key::Backspace);
    settle(&mut b);
    b.shows("Hjem › bilder");
    assert_eq!(b.nodes()[b.last_field()].text, "a");
}

#[test]
fn tab_brings_what_it_goes_to_into_view() {
    let mut b = filer();
    for n in 0..30 {
        let name = format!("/home/fil-{n:02}");
        b.machine.clone().write(&name, b"x").unwrap();
    }
    b.click("bilder");
    b.click("bilder");
    settle(&mut b);
    b.click("‹");
    settle(&mut b);
    for press in 0..25 {
        b.key(Key::Tab);
        let id = b.app.focus.expect("something has the keyboard");
        let i = b.app.host.tree.find(id).expect("there");
        let (r, clip) = (b.app.layout.rects[i], b.app.layout.clips[i]);
        assert!(
            r.y >= clip.y && r.y + r.h <= clip.y + clip.h,
            "{press}: {r:?} is outside {clip:?}"
        );
    }
}

#[test]
fn each_thing_an_app_does_gets_its_own_time() {
    let mut b = Bench::open(KALKULATOR, 440, 1);
    // What one thing left unused, or used up, says nothing about the next.
    b.app.module.set_fuel(1);
    b.key(Key::Char('7'));
    assert_eq!(b.app.stopped(), None);
    assert_eq!(lines(&b).1, "7");
}

#[test]
fn a_letter_typed_into_a_field_is_no_shortcut() {
    let mut b = Bench::open(BRETT, 900, 1);
    b.key(Key::Char('k'));
    b.shows("Trykket 1 ganger");
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.key(Key::Char('k'));
    assert_eq!(b.nodes()[b.last_field()].text, "k");
    b.shows("Trykket 1 ganger");
}

#[test]
fn a_key_the_field_leaves_alone_is_still_no_shortcut_while_writing() {
    let mut b = Bench::open(LAGER, 400, 1);
    let at = b.centre(b.last_field());
    b.click_at(at);
    b.write("ord");
    b.key(Key::Escape);
    assert_eq!(b.nodes()[b.last_field()].text, "ord");
}

/// Answers until the app has nothing more to wait for.
fn catch_up(b: &mut Bench) {
    for _ in 0..200 {
        b.wait(0);
    }
}

fn kept(b: &Bench, path: &str) -> String {
    String::from_utf8_lossy(&b.machine.0.borrow().files[path]).into()
}

#[test]
fn a_burst_of_keys_the_disk_has_not_answered_yet_is_all_saved() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("0123456789012345678901234567890123456789");
    catch_up(&mut b);
    let shown = b.nodes()[b.first(Kind::TextArea)].text.clone();
    assert_eq!(shown.len(), 41);
    assert_eq!(kept(&b, "/home/aa.txt"), shown);
    b.shows("Lagret");
}

#[test]
fn text_on_its_way_is_not_lost_by_going_to_another_file() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("first");
    // Away and back before the disk has answered anything.
    b.click("notat.txt");
    b.click("aa.txt");
    catch_up(&mut b);
    let shown = b.nodes()[b.first(Kind::TextArea)].text.clone();
    assert!(shown.contains("first"), "{shown}");
    assert_eq!(kept(&b, "/home/aa.txt"), shown);
    assert_eq!(kept(&b, "/home/notat.txt"), "blåbær\n");
}

#[test]
fn a_file_is_not_renamed_under_a_save() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("b");
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("tekst");
    b.click("Gi nytt navn");
    b.shows("Lagrer ennå. Prøv igjen.");
    catch_up(&mut b);
    assert!(kept(&b, "/home/aa.txt").contains("tekst"));
}

#[test]
fn the_list_has_the_size_the_file_now_has() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("2345678901234567890");
    catch_up(&mut b);
    // The sizes show when no file does.
    b.click("bilder");
    settle(&mut b);
    b.shows("20 byte");
}

#[test]
fn a_file_is_never_saved_larger_than_it_can_be_opened() {
    let mut b = filer();
    let full = "x".repeat(16384);
    b.machine
        .clone()
        .write("/home/aa.txt", full.as_bytes())
        .unwrap();
    settle(&mut b);
    // The list was read before the file grew, and is read again.
    b.click("bilder");
    b.click("bilder");
    settle(&mut b);
    b.click("‹");
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("y");
    catch_up(&mut b);
    assert_eq!(kept(&b, "/home/aa.txt"), full);
    b.shows("Ikke lagret: fila kan ikke være over 16 kB her");
}

#[test]
fn going_on_from_an_answer() {
    let shown = |keys: &str| {
        let mut b = Bench::open(KALKULATOR, 440, 1);
        for c in keys.chars() {
            match c {
                '\n' => b.key(Key::Enter),
                '<' => b.key(Key::Backspace),
                c => b.key(Key::Char(c)),
            }
        }
        lines(&b)
    };
    let of = |a: &str, b: &str| (String::from(a), String::from(b));
    assert_eq!(shown("1+1=+3="), of("2+3", "5"));
    assert_eq!(shown("1+1=+3=="), of("2+3", "5"));
    assert_eq!(shown("1+1=+<3"), of(" ", "3"));
    assert_eq!(shown("1+1=+<3="), of("3", "3"));
    assert_eq!(shown("1+1=*3=<"), of(" ", "2×"));
    assert_eq!(shown("1+1=+3=+1="), of("5+1", "6"));
    // The answer it goes on from is exact, also after rubbing out.
    assert_eq!(shown("1/3=*3=<3="), of("ca. 0,333333×3", "1"));
}

#[test]
fn what_had_the_keyboard_and_is_gone_has_it_no_more() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    b.click("Slett");
    let cancel = b.find(Kind::Button, "Avbryt");
    for _ in 0..20 {
        if b.app.focus == Some(b.nodes()[cancel].id) {
            break;
        }
        b.key(Key::Tab);
    }
    assert_eq!(b.app.focus, Some(b.nodes()[cancel].id));
    b.key(Key::Enter);
    settle(&mut b);
    assert!(!buttons(&b).contains(&"Avbryt".into()));
    assert_eq!(b.app.focus, None);
}

#[test]
fn two_files_waiting_at_once_each_get_their_own_text() {
    for pause in 0..6 {
        let mut b = filer();
        settle(&mut b);
        b.click("aa.txt");
        settle(&mut b);
        let area = b.centre(b.first(Kind::TextArea));
        b.click_at(area);
        b.write("first");
        b.click("notat.txt");
        for _ in 0..pause {
            b.wait(0);
        }
        if let Some(at) = b.nodes().iter().position(|n| n.kind == Kind::TextArea) {
            let at = b.centre(at);
            b.click_at(at);
            b.write("second");
        }
        catch_up(&mut b);
        let aa = kept(&b, "/home/aa.txt");
        assert!(aa.contains("first") && aa.len() == 6, "{pause}: {aa}");
        let notat = kept(&b, "/home/notat.txt");
        if let Some(at) = b.nodes().iter().position(|n| n.kind == Kind::TextArea) {
            assert_eq!(notat, b.nodes()[at].text, "{pause}");
        }
    }
}

#[test]
fn text_over_the_limit_is_not_called_saved_by_the_save_before_it() {
    let mut b = filer();
    let nearly = "x".repeat(16383);
    b.machine
        .clone()
        .write("/home/aa.txt", nearly.as_bytes())
        .unwrap();
    settle(&mut b);
    b.click("bilder");
    b.click("bilder");
    settle(&mut b);
    b.click("‹");
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("yz");
    catch_up(&mut b);
    assert_eq!(kept(&b, "/home/aa.txt").len(), 16384);
    b.shows("Ikke lagret: fila kan ikke være over 16 kB her");
}

#[test]
fn a_folder_and_a_file_have_their_own_signs_and_the_name_fills_the_line() {
    let mut b = filer();
    settle(&mut b);
    let icons: Vec<usize> = (0..b.nodes().len())
        .filter(|&i| b.nodes()[i].kind == Kind::Icon)
        .collect();
    let names: Vec<&str> = icons.iter().map(|&i| b.nodes()[i].text.as_str()).collect();
    // The side bar has the home folder and the folders in it; then the list.
    let listed = ["fil-mappe", "fil-tekst", "fil-tekst"];
    assert_eq!(names[..4], ["hjem", "klokke", "mappe", "kurv"]);
    assert_eq!(names[4..], listed);
    let icons = icons[4..].to_vec();
    // Each sign stands before its name, and the name has the rest of the line.
    let name = b.app.layout.rects[b.find(Kind::Button, "aa.txt")];
    let sign = b.app.layout.rects[icons[1]];
    assert!(sign.x + sign.w <= name.x, "{sign:?} {name:?}");
    assert!(sign.y < name.y + name.h && name.y < sign.y + sign.h);
    assert!(name.w > 300, "{name:?}");
    // It is drawn: the two signs are not the same, and not nothing.
    let p = Appearance::Dark.palette();
    let mut px = vec![0u32; (W * b.h) as usize];
    let mut c = Canvas::new(&mut px, W as u32, b.h as u32).expect("a canvas");
    c.fill(p.surface);
    b.app.draw(&mut c, p);
    let cut = |r: Rect| -> Vec<bool> {
        // The corner of a sign's square is bare.
        let ground = c.get(r.x, r.y).unwrap();
        let all = (r.y..r.y + r.h).flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y)));
        all.map(|(x, y)| c.get(x, y).unwrap() != ground).collect()
    };
    let folder = cut(b.app.layout.rects[icons[0]]);
    let file = cut(sign);
    assert!(file.iter().filter(|p| **p).count() > 20);
    assert_ne!(folder, file);
    // They are the owner's pictures, in their own amber, not lines in the ink of the text.
    for &i in &icons[..2] {
        let r = b.app.layout.rects[i];
        let amber = (r.y..r.y + r.h)
            .flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let v = c.get(x, y).unwrap();
                (v >> 16) & 255 > 150 && (v >> 8) & 255 > 90 && v & 255 < 110
            })
            .count();
        assert!(amber > 100, "{amber}");
    }
}

/// The pictures beside the names of the list, in the order of the list.
fn pictures_shown(b: &Bench) -> Vec<(String, Rect)> {
    let signs = b.nodes().iter().enumerate();
    signs
        .filter(|(_, n)| n.kind == Kind::Icon && n.text.starts_with("fil-"))
        .map(|(i, n)| (n.text.clone(), b.app.layout.rects[i]))
        .collect()
}

/// The places on the owner's sheet, in its order.
const SLOTS: [&str; 13] = [
    "fil-mappe",
    "fil-tekst",
    "fil-bilde",
    "fil-musikk",
    "fil-video",
    "fil-zip",
    "fil-app",
    "fil-mappe-ned",
    "fil-mappe-apper",
    "fil-mappe-bilder",
    "fil-mappe-foto",
    "fil-kurv",
    "fil-kurv-full",
];

/// Asserts that what is drawn beside each name is the picture of that name on the
/// sheet, and no other.
fn drawn_from_its_own_place(b: &mut Bench) {
    const SHEET: &[u8] = include_bytes!("../../../assets/icons/zelqa-files.rgba");
    let shown = pictures_shown(b);
    let p = Appearance::Dark.palette();
    let mut px = vec![0u32; (W * b.h) as usize];
    let mut c = Canvas::new(&mut px, W as u32, b.h as u32).expect("a canvas");
    c.fill(p.surface);
    b.app.draw(&mut c, p);
    for (name, r) in shown {
        let (side, x, y) = (26, r.x - 3, r.y - 3);
        let ground = c.get(x - 2, r.y + r.h / 2).unwrap();
        let apart: Vec<u64> = (0..SLOTS.len())
            .map(|slot| {
                let mut own = vec![ground; (side * side) as usize];
                let mut canvas = Canvas::new(&mut own, side as u32, side as u32).expect("square");
                let data = &SHEET[slot * 64 * 4..];
                zelqa_gfx::sprite(&mut canvas, data, 13 * 64 * 4, 64, (0, 0, side));
                let places = (0..side).flat_map(|dy| (0..side).map(move |dx| (dx, dy)));
                places
                    .map(|(dx, dy)| {
                        let a = canvas.get(dx, dy).unwrap();
                        let b = c.get(x + dx, y + dy).unwrap();
                        u64::from(((a >> 8) & 255).abs_diff((b >> 8) & 255))
                    })
                    .sum()
            })
            .collect();
        let best = (0..SLOTS.len()).min_by_key(|&i| apart[i]).unwrap();
        assert_eq!(SLOTS[best], name, "{apart:?}");
    }
}

fn names_of_pictures(b: &Bench) -> Vec<String> {
    pictures_shown(b).into_iter().map(|(n, _)| n).collect()
}

/// A tall window on `machine`, with room for a long list.
fn tall_filer(machine: Machine) -> Bench {
    let mut b = filer();
    let mut app = App::load(FILER, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(860, 900, 1);
    app.start();
    b.app = app;
    b.machine = machine;
    b.h = 920;
    settle(&mut b);
    b
}

#[test]
fn every_kind_of_file_has_a_picture_of_its_own() {
    let machine = Machine::default();
    {
        let mut m = machine.clone();
        m.make_folder("/home").unwrap();
        m.write("/home/.oppsett", b"").unwrap();
        // Folders that only have the names of the home folders.
        m.make_folder("/home/a").unwrap();
        for name in ["Apper", "Bilder", "Foto", "Nedlastinger"] {
            m.make_folder(&format!("/home/a/{name}")).unwrap();
        }
        for name in [
            "b.JPEG",
            "c.mp3",
            "d.mp4",
            "e.zip",
            "f.zel",
            "g.txt",
            "h.png",
            "i.jpg",
            "j.wav",
            "k.md",
            "l",
            "m.zel.zip",
        ] {
            m.write(&format!("/home/{name}"), b"x").unwrap();
        }
    }
    let mut b = tall_filer(machine);
    assert_eq!(
        names_of_pictures(&b),
        [
            "fil-mappe",
            "fil-bilde",
            "fil-musikk",
            "fil-video",
            "fil-zip",
            "fil-app",
            "fil-tekst",
            "fil-bilde",
            "fil-bilde",
            "fil-musikk",
            "fil-tekst",
            "fil-tekst",
            "fil-zip",
        ]
    );
    drawn_from_its_own_place(&mut b);
    // The type beside each says the same.
    let count = |text: &str| b.nodes().iter().filter(|n| n.text == text).count();
    for (kind, times) in [
        ("Mappe", 1),
        ("Bilde", 3),
        ("Lyd", 2),
        ("Film", 1),
        ("Arkiv", 2),
        ("App", 1),
        ("Tekst", 1),
        ("Markdown", 1),
        ("Fil", 1),
    ] {
        assert_eq!(count(kind), times, "{kind}");
    }
    // Away from home, a folder is a plain folder whatever it is called.
    b.click("a");
    b.click("a");
    settle(&mut b);
    assert_eq!(names_of_pictures(&b), ["fil-mappe"; 4]);
    // The recent files carry the same pictures, the newest first.
    b.click("‹");
    settle(&mut b);
    b.click("e.zip");
    settle(&mut b);
    b.click("c.mp3");
    settle(&mut b);
    b.click("Nylige");
    settle(&mut b);
    assert_eq!(names_of_pictures(&b), ["fil-musikk", "fil-zip"]);
    drawn_from_its_own_place(&mut b);
}

#[test]
fn a_short_answer_is_large_and_the_keys_are_of_three_kinds() {
    let mut b = Bench::open(KALKULATOR, 700, 1);
    for c in "7*6=".chars() {
        b.key(Key::Char(c));
    }
    assert_eq!(b.nodes()[b.find(Kind::Text, "42")].look(), Look::Large);
    let look = |name: &str| b.nodes()[b.find(Kind::Button, name)].look();
    assert_eq!(look("7"), Look::Normal);
    for op in ["÷", "×", "−", "+", "="] {
        assert_eq!(look(op), Look::Strong, "{op}");
    }
    for function in ["⌫", "C", "%"] {
        assert_eq!(look(function), Look::Muted, "{function}");
    }
    // The keys are round: as high as wide, in a window of the size the app gets.
    b.app.resize(320, b.app.natural_height(), 1);
    let key = b.app.layout.rects[b.find(Kind::Button, "7")];
    assert!(key.h >= 56 && (key.w - key.h).abs() <= 8, "{key:?}");
    let large = b.app.layout.rects[b.find(Kind::Text, "42")];
    let small = b.app.layout.rects[b.find(Kind::Text, "7×6")];
    assert!(large.h >= small.h * 2, "{large:?} {small:?}");
}

#[test]
fn an_answer_stays_on_one_line_and_the_keys_stay_in_the_window() {
    for keys in [
        "7*6=",
        "1/3+2=",
        "123456789*9=",
        "1/7=",
        "999999999999999*9=",
    ] {
        let mut b = Bench::open(KALKULATOR, 400, 1);
        let high = b.app.natural_height();
        b.app.resize(320, high, 1);
        for c in keys.chars() {
            b.key(Key::Char(c));
        }
        assert!(b.app.natural_height() <= high, "{keys}");
    }
}

#[test]
fn one_key_writes_both_parentheses() {
    let mut b = Bench::open(KALKULATOR, 700, 1);
    for name in ["2", "×", "( )", "3", "+", "( )", "4", "( )", "( )", "="] {
        b.click(name);
    }
    assert_eq!(lines(&b), ("2×(3+(4))".into(), "14".into()));
}

/// A home nobody has used.
fn new_home() -> Bench {
    let machine = Machine::default();
    machine.clone().make_folder("/home").unwrap();
    let mut app = App::load(FILER, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(860, 560, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 560,
        k: 1,
    };
    settle(&mut b);
    b
}

#[test]
fn a_new_home_gets_its_folders_and_two_of_them_stay() {
    let mut b = new_home();
    let folders = b.machine.0.borrow().folders.clone();
    for name in ["Nedlastinger", "Apper", "Bilder", "Foto"] {
        assert!(folders.contains(&format!("/home/{name}")), "{folders:?}");
    }
    // The app's own file is not listed.
    b.shows("4 elementer");
    // Each of them has a picture with its own sign.
    let pictures: Vec<&str> = b
        .nodes()
        .iter()
        .filter(|n| n.kind == Kind::Icon && n.text.starts_with("fil-"))
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(
        pictures,
        [
            "fil-mappe-apper",
            "fil-mappe-bilder",
            "fil-mappe-foto",
            "fil-mappe-ned"
        ]
    );
    drawn_from_its_own_place(&mut b);
    // The side bar has them in their own order, before any of the user's.
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("aaa");
    b.click("Ny mappe");
    settle(&mut b);
    let names = buttons(&b);
    assert_eq!(
        names[..7],
        [
            "Hjem",
            "Nylige",
            "Nedlastinger",
            "Apper",
            "Bilder",
            "Foto",
            "aaa"
        ],
        "{names:?}"
    );
    for fixed in ["Nedlastinger", "Apper"] {
        b.click(fixed);
        settle(&mut b);
        b.click("Slett");
        settle(&mut b);
        assert!(!buttons(&b).contains(&"Til papirkurven".into()), "{fixed}");
        assert!(
            b.machine
                .0
                .borrow()
                .folders
                .contains(&format!("/home/{fixed}")),
            "{fixed}"
        );
    }
    // Pictures may go, and do not come back.
    b.click("Bilder");
    settle(&mut b);
    // Chosen a second time it would be entered, so the question is asked once.
    b.click("Slett");
    settle(&mut b);
    b.click("Til papirkurven");
    settle(&mut b);
    assert!(
        !b.machine
            .0
            .borrow()
            .folders
            .contains(&"/home/Bilder".into())
    );
    // Opened again, by a new process on the same disk, it is still gone.
    let machine = b.machine.clone();
    let mut app = App::load(FILER, "/home", Box::new(machine)).expect("loads");
    app.resize(860, 560, 1);
    app.start();
    b.app = app;
    settle(&mut b);
    assert!(buttons(&b).contains(&"Foto".into()));
    assert!(
        !b.machine
            .0
            .borrow()
            .folders
            .contains(&"/home/Bilder".into())
    );
}

#[test]
fn a_file_opened_is_found_again_among_the_recent() {
    let mut b = filer();
    settle(&mut b);
    b.click("Nylige");
    settle(&mut b);
    b.shows("Ingen filer er åpnet ennå");
    b.click("Hjem");
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    b.click("Nylige");
    settle(&mut b);
    let names = buttons(&b);
    let at = |n: &str| names.iter().rposition(|x| x == n).expect(n);
    assert!(at("aa.txt") < at("notat.txt"), "{names:?}");
    assert_eq!(kept(&b, "/home/.nylige"), "aa.txt\nnotat.txt");
    b.click("notat.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær\n");
    // One that is gone is not offered.
    b.machine.0.borrow_mut().files.remove("/home/aa.txt");
    b.click("Nylige");
    settle(&mut b);
    assert!(!buttons(&b).contains(&"aa.txt".into()));
}

fn names(b: &Bench) -> Vec<String> {
    let lists = b.nodes().iter().rposition(|n| n.kind == Kind::Scroll);
    let list = lists.expect("a list");
    let mut out = Vec::new();
    let mut at = vec![list];
    while let Some(i) = at.pop() {
        let n = &b.nodes()[i];
        if n.kind == Kind::Button {
            out.push(n.text.clone());
        }
        at.extend(n.children.iter().rev());
    }
    out
}

/// Chooses a folder and goes into it.
fn enter(b: &mut Bench, name: &str) {
    b.click(name);
    settle(b);
    b.click(name);
    settle(b);
}

#[test]
fn a_folder_that_was_removed_stays_removed() {
    let mut b = filer();
    b.machine.clone().write("/home/bilder/a.txt", b"a").unwrap();
    settle(&mut b);
    enter(&mut b, "bilder");
    b.click("a.txt");
    settle(&mut b);
    b.click("‹");
    settle(&mut b);
    // Emptied and removed behind the app's back, as another program would.
    b.machine.0.borrow_mut().files.remove("/home/bilder/a.txt");
    b.machine
        .0
        .borrow_mut()
        .folders
        .retain(|f| f != "/home/bilder");
    for step in ["›", "Nylige"] {
        b.click(step);
        settle(&mut b);
        let folders = b.machine.0.borrow().folders.clone();
        assert!(!folders.contains(&"/home/bilder".into()), "{step}");
    }
}

#[test]
fn the_recent_files_outlive_the_app_each_once_and_ten_of_them() {
    let mut b = filer();
    // High enough for all the lines to be seen.
    b.app.resize(860, 900, 1);
    for i in 0..12 {
        let name = format!("/home/z{i:02}");
        b.machine.clone().write(&name, b"x").unwrap();
    }
    settle(&mut b);
    b.click("bilder");
    settle(&mut b);
    b.click("Hjem");
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    catch_up(&mut b);
    // A new process on the same disk goes on with the same list.
    let mut app = App::load(FILER, "/home", Box::new(b.machine.clone())).expect("loads");
    app.resize(860, 900, 1);
    app.start();
    b.app = app;
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    assert_eq!(kept(&b, "/home/.nylige"), "aa.txt\nnotat.txt");
    b.click("notat.txt");
    settle(&mut b);
    assert_eq!(kept(&b, "/home/.nylige"), "notat.txt\naa.txt");
    for i in 0..10 {
        b.click(&format!("z{i:02}"));
        settle(&mut b);
    }
    let kept = kept(&b, "/home/.nylige");
    assert_eq!(kept.lines().count(), 10, "{kept}");
    assert!(!kept.contains("notat.txt"), "{kept}");
}

#[test]
fn searching_shows_what_matches_and_only_that_is_chosen() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    let search = b.nodes().iter().position(|n| n.hint == "Søk").unwrap();
    let at = b.centre(search);
    b.click_at(at);
    b.write("AA");
    settle(&mut b);
    assert_eq!(names(&b), ["aa.txt"]);
    // The file that was chosen is not shown, and not chosen.
    b.click("Slett");
    settle(&mut b);
    assert!(!buttons(&b).contains(&"Til papirkurven".into()));
    let at = b.centre(search);
    b.click_at(at);
    b.ctrl('a');
    b.write("zz");
    settle(&mut b);
    b.shows("Ingen treff");
    // Going elsewhere forgets what was looked for.
    enter_from_side(&mut b, "bilder");
    b.click("Hjem");
    settle(&mut b);
    assert_eq!(names(&b), ["bilder", "aa.txt", "notat.txt"]);
}

/// The button of the side bar with this name: the first one.
fn enter_from_side(b: &mut Bench, name: &str) {
    let at = b
        .nodes()
        .iter()
        .position(|n| n.kind == Kind::Button && n.text == name)
        .expect(name);
    let at = b.centre(at);
    b.click_at(at);
    settle(b);
}

#[test]
fn back_and_forward_walk_where_one_has_been() {
    let mut b = filer();
    b.machine.clone().make_folder("/home/bilder/inni").unwrap();
    settle(&mut b);
    enter(&mut b, "bilder");
    enter(&mut b, "inni");
    b.shows("Hjem › bilder › inni");
    for (step, place) in [
        ("‹", "Hjem › bilder"),
        ("‹", "Hjem"),
        ("›", "Hjem › bilder"),
        ("›", "Hjem › bilder › inni"),
        ("‹", "Hjem › bilder"),
    ] {
        b.click(step);
        settle(&mut b);
        b.shows(place);
    }
    // Somewhere new: there is nothing to go forward to any more.
    enter_from_side(&mut b, "Hjem");
    assert!(b.nodes()[b.find(Kind::Button, "›")].is_off());
    assert!(!b.nodes()[b.find(Kind::Button, "‹")].is_off());
}

#[test]
fn choosing_the_folder_one_is_in_reads_it_again() {
    let mut b = filer();
    settle(&mut b);
    b.machine.clone().write("/home/ny.md", b"x").unwrap();
    enter_from_side(&mut b, "Hjem");
    b.shows("Markdown");
    assert!(names(&b).contains(&"ny.md".into()));
}

#[test]
fn a_folder_of_the_systems_own_keeps_its_name() {
    let mut b = new_home();
    b.click("Apper");
    settle(&mut b);
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.ctrl('a');
    b.write("annet");
    for press in ["Gi nytt navn", "Slett"] {
        assert!(b.nodes()[b.find(Kind::Button, press)].is_off(), "{press}");
    }
    b.click("Gi nytt navn");
    settle(&mut b);
    let folders = b.machine.0.borrow().folders.clone();
    assert!(folders.contains(&"/home/Apper".into()), "{folders:?}");
    assert!(!folders.contains(&"/home/annet".into()), "{folders:?}");
}

#[test]
fn a_long_folder_name_stays_beside_its_sign_in_the_side_bar() {
    let name = "Prosjektoppgaver og regninger 2026";
    let mut b = filer();
    b.machine
        .clone()
        .make_folder(&format!("/home/{name}"))
        .unwrap();
    enter_from_side(&mut b, "Hjem");
    let at = b
        .nodes()
        .iter()
        .position(|n| n.kind == Kind::Button && n.text == name)
        .unwrap();
    let button = b.app.layout.rects[at];
    let signs = b.nodes().iter().enumerate();
    let beside = signs.filter(|(_, n)| n.kind == Kind::Icon).any(|(i, _)| {
        let r = b.app.layout.rects[i];
        r.x + r.w <= button.x && r.y >= button.y && r.y + r.h <= button.y + button.h
    });
    assert!(beside, "{button:?}");
}

#[test]
fn a_parenthesis_typed_is_the_one_that_was_typed() {
    for keys in ["(", ")", "2)", "(2+3))"] {
        let mut b = Bench::open(KALKULATOR, 700, 1);
        for c in keys.chars() {
            b.key(Key::Char(c));
        }
        assert_eq!(lines(&b).1, keys);
    }
}

/// Whether the line at the bottom has its warning sign.
fn warns(b: &Bench) -> bool {
    b.nodes()
        .iter()
        .any(|n| n.kind == Kind::Icon && n.text == "varsel")
}

fn name_it(b: &mut Bench, name: &str) {
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.ctrl('a');
    b.write(name);
}

#[test]
fn what_went_well_has_no_warning_and_what_did_not_has_one() {
    let mut b = filer();
    settle(&mut b);
    b.click("bilder");
    settle(&mut b);
    name_it(&mut b, "album");
    b.click("Gi nytt navn");
    settle(&mut b);
    b.shows("bilder heter nå album");
    assert!(!warns(&b));
    assert!(b.machine.0.borrow().folders.contains(&"/home/album".into()));
    b.click("aa.txt");
    settle(&mut b);
    b.click("Slett");
    b.click("Til papirkurven");
    settle(&mut b);
    b.shows("Slettet aa.txt");
    assert!(!warns(&b));
    for (name, said) in [
        ("", "Skriv et navn først"),
        (".gjemt", "Et navn kan ikke begynne med punktum"),
        ("a/b", "Et navn kan ikke ha «/» i seg"),
    ] {
        name_it(&mut b, name);
        if name.is_empty() {
            b.key(Key::Backspace);
        }
        b.click("Ny fil");
        settle(&mut b);
        b.shows(said);
        assert!(warns(&b), "{name}");
    }
}

#[test]
fn sizes_are_told_in_thousands_of_1024() {
    let mut b = filer();
    b.machine.clone().write("/home/to.bin", &[0; 2047]).unwrap();
    enter_from_side(&mut b, "Hjem");
    b.shows("1 kB");
}

#[test]
fn typing_faster_than_the_disk_writes_only_the_newest() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    b.machine.0.borrow_mut().writes.clear();
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("abcdefghijklmnopqrst");
    catch_up(&mut b);
    let writes = b.machine.0.borrow().writes.clone();
    let of_it = writes.iter().filter(|w| *w == "/home/aa.txt").count();
    assert!((1..=3).contains(&of_it), "{of_it}");
}

#[test]
fn nothing_is_removed_under_a_save_or_made_among_the_recent() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    b.click("Slett");
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.write("tekst");
    b.click("Til papirkurven");
    b.shows("Lagrer ennå. Prøv igjen.");
    catch_up(&mut b);
    assert!(kept(&b, "/home/aa.txt").contains("tekst"));
    b.click("Nylige");
    settle(&mut b);
    name_it(&mut b, "ny");
    for press in ["Ny mappe", "Ny fil"] {
        b.click(press);
        settle(&mut b);
        b.shows("Gå til en mappe først");
    }
    let folders = b.machine.0.borrow().folders.clone();
    assert!(!folders.contains(&"/home/ny".into()), "{folders:?}");
}

#[test]
fn a_recent_file_tells_where_it_is_and_is_searched_among() {
    let mut b = filer();
    b.machine
        .clone()
        .write("/home/bilder/dypt.txt", b"x")
        .unwrap();
    settle(&mut b);
    enter(&mut b, "bilder");
    b.click("dypt.txt");
    settle(&mut b);
    b.click("Nylige");
    settle(&mut b);
    b.shows("Hjem › bilder");
    let search = b.nodes().iter().position(|n| n.hint == "Søk").unwrap();
    let at = b.centre(search);
    b.click_at(at);
    b.write("zzzz");
    settle(&mut b);
    assert!(!buttons(&b).contains(&"dypt.txt".into()));
    b.shows("Ingen treff");
    b.shows("0 elementer");
    // The home folder, chosen while it is the folder shown, is shown whole.
    enter_from_side(&mut b, "Hjem");
    enter_from_side(&mut b, "Nylige");
    let at = b.centre(search);
    b.click_at(at);
    b.write("zzzz");
    enter_from_side(&mut b, "Hjem");
    assert!(
        !b.texts().iter().any(|t| t == "Ingen treff"),
        "{:?}",
        b.texts()
    );
}

#[test]
fn the_whole_line_of_a_list_chooses_it() {
    for part in ["sign", "size", "type"] {
        let mut b = filer();
        settle(&mut b);
        let line = b.app.layout.rects[b.find(Kind::Button, "aa.txt")];
        let level = |r: Rect| r.y < line.y + line.h && line.y < r.y + r.h;
        let at = b
            .nodes()
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                let r = b.app.layout.rects[*i];
                level(r)
                    && match part {
                        "sign" => n.kind == Kind::Icon && r.x > 190,
                        "size" => n.text == "1 byte",
                        _ => n.text == "Tekst",
                    }
            })
            .map(|(i, _)| b.centre(i))
            .next()
            .expect(part);
        b.click_at(at);
        settle(&mut b);
        assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "x", "{part}");
    }
}

#[test]
fn keys_without_a_face_have_no_keyboard_stop() {
    let mut b = Bench::open(KALKULATOR, 700, 1);
    for _ in 0..25 {
        b.key(Key::Tab);
        let id = b.app.focus.expect("a key has the keyboard");
        let i = b.app.host.tree.find(id).expect("there");
        assert!(!b.nodes()[i].text.is_empty());
    }
}

#[test]
fn the_calculator_at_its_edges() {
    for (keys, answer) in [
        // Closed where it was left open, and a parenthesis multiplies.
        ("(2+3=", "5"),
        ("2(3)=", "6"),
        ("2*(1+(2=", "6"),
        // Too much, and not a sum.
        ("8000000000000000000=+8000000000000000000=", "Går ikke"),
        ("2)=", "Går ikke"),
        // Nothing goes on from no answer.
        ("1/0=+2=", "Går ikke"),
        ("-0,0000001=", "ca. 0"),
        ("1/-3=", "ca. -0,333333"),
        // Rubbing out and clearing take the earlier answer with them.
        ("1+1=+c", "0"),
        ("1+1=+<<", "0"),
        // Finer than can be kept.
        ("1/1000000/10000000=", "Går ikke"),
    ] {
        assert_eq!(sum(keys), answer, "{keys}");
    }
    let mut b = Bench::open(KALKULATOR, 700, 1);
    for name in ["( )", "5", "0", "%", "( )", "="] {
        b.click(name);
    }
    assert_eq!(lines(&b), ("(50%)".into(), "0,5".into()));
}

#[test]
fn a_sum_too_long_to_take_says_so() {
    let mut b = Bench::open(KALKULATOR, 700, 1);
    for c in "12+34+56+78+90+12+34+56+78+90+12345=".chars() {
        b.key(Key::Char(c));
    }
    assert_eq!(lines(&b).1, "12885");
    b.key(Key::Char('c'));
    for _ in 0..100 {
        b.key(Key::Char('1'));
        b.key(Key::Char('+'));
    }
    assert!(!b.texts().iter().any(|t| t == "Regnestykket er fullt"));
    b.key(Key::Char('1'));
    b.shows("Regnestykket er fullt");
    b.key(Key::Backspace);
    assert!(!b.texts().iter().any(|t| t == "Regnestykket er fullt"));
}

fn search_for(b: &mut Bench, what: &str) {
    let search = b.nodes().iter().position(|n| n.hint == "Søk").unwrap();
    let at = b.centre(search);
    b.click_at(at);
    b.ctrl('a');
    b.write(what);
    settle(b);
}

fn search_text(b: &Bench) -> String {
    let search = b.nodes().iter().find(|n| n.hint == "Søk").unwrap();
    search.text.clone()
}

#[test]
fn back_from_the_recent_files_is_the_folder_one_was_in() {
    let mut b = filer();
    settle(&mut b);
    // Also right after the start, with nowhere else to go back to.
    b.click("Nylige");
    settle(&mut b);
    b.click("‹");
    settle(&mut b);
    assert!(names(&b).contains(&"notat.txt".into()));
    enter(&mut b, "bilder");
    b.click("Nylige");
    settle(&mut b);
    b.click("‹");
    settle(&mut b);
    b.shows("Hjem › bilder");
}

#[test]
fn what_was_just_made_or_named_is_not_hidden_by_a_search() {
    for (press, name) in [
        ("Ny fil", "brev"),
        ("Ny mappe", "brev"),
        ("Gi nytt navn", "brev"),
    ] {
        let mut b = filer();
        settle(&mut b);
        search_for(&mut b, "notat");
        b.click("notat.txt");
        settle(&mut b);
        name_it(&mut b, name);
        b.click(press);
        settle(&mut b);
        assert!(names(&b).contains(&name.into()), "{press}: {:?}", names(&b));
        assert_eq!(search_text(&b), "", "{press}");
    }
}

#[test]
fn the_recent_files_are_searched_without_minding_capitals() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    search_for(&mut b, "aa");
    b.click("Nylige");
    settle(&mut b);
    assert_eq!(search_text(&b), "");
    search_for(&mut b, "NOTAT");
    b.shows("1 element");
    assert!(buttons(&b).contains(&"notat.txt".into()));
}

#[test]
fn names_are_in_order_whatever_their_capitals() {
    let mut b = filer();
    b.machine.clone().write("/home/Zulu", b"x").unwrap();
    b.machine.clone().write("/home/Bravo", b"x").unwrap();
    enter_from_side(&mut b, "Hjem");
    assert_eq!(
        names(&b),
        ["bilder", "aa.txt", "Bravo", "notat.txt", "Zulu"]
    );
}

#[test]
fn a_taken_name_and_a_full_folder_are_told_apart_from_a_full_disk() {
    let mut b = filer();
    b.machine.clone().write("/home/bilder/inni", b"x").unwrap();
    settle(&mut b);
    name_it(&mut b, "bilder");
    b.click("Ny mappe");
    settle(&mut b);
    b.shows("Navnet er tatt");
    b.click("bilder");
    settle(&mut b);
    b.click("Slett");
    b.click("Til papirkurven");
    settle(&mut b);
    b.shows("Mappa er ikke tom");
    assert!(!buttons(&b).contains(&"Til papirkurven".into()));
}

#[test]
fn after_a_save_that_failed_the_next_one_is_tried_as_before() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    let area = b.centre(b.first(Kind::TextArea));
    b.click_at(area);
    b.machine.0.borrow_mut().full = true;
    b.write("ab");
    catch_up(&mut b);
    b.shows("Ikke lagret. Disken kan være full.");
    b.machine.0.borrow_mut().full = false;
    b.write("c");
    catch_up(&mut b);
    b.shows("Lagret");
    assert_eq!(
        kept(&b, "/home/aa.txt"),
        b.nodes()[b.first(Kind::TextArea)].text
    );
}

#[test]
fn a_folder_that_took_a_recent_files_name_is_not_offered_as_a_file() {
    let mut b = filer();
    settle(&mut b);
    b.click("aa.txt");
    settle(&mut b);
    {
        let mut disk = b.machine.0.borrow_mut();
        disk.files.remove("/home/aa.txt");
        disk.folders.push("/home/aa.txt".into());
    }
    b.click("Nylige");
    settle(&mut b);
    b.shows("Ingen filer er åpnet ennå");
}

#[test]
fn ae_oe_and_aa_come_after_z_in_that_order() {
    let mut b = filer();
    for name in ["å.txt", "ø.txt", "æ.txt", "Ås.txt", "Æsel.txt", "z.txt"] {
        let path = format!("/home/{name}");
        b.machine.clone().write(&path, b"x").unwrap();
    }
    enter_from_side(&mut b, "Hjem");
    assert_eq!(
        names(&b),
        [
            "bilder",
            "aa.txt",
            "notat.txt",
            "z.txt",
            "æ.txt",
            "Æsel.txt",
            "ø.txt",
            "å.txt",
            "Ås.txt"
        ]
    );
}

#[test]
fn only_the_home_folders_apper_is_the_systems() {
    let mut b = filer();
    b.machine.clone().make_folder("/home/bilder/Apper").unwrap();
    settle(&mut b);
    enter(&mut b, "bilder");
    b.click("Apper");
    settle(&mut b);
    assert!(!b.nodes()[b.find(Kind::Button, "Slett")].is_off());
    name_it(&mut b, "mine");
    b.click("Gi nytt navn");
    settle(&mut b);
    let folders = b.machine.0.borrow().folders.clone();
    assert!(folders.contains(&"/home/bilder/mine".into()), "{folders:?}");
}

const INNSTILLINGER: &[u8] = include_bytes!("../../../apps/innstillinger/innstillinger.zel");

fn settings_app() -> Bench {
    let machine = Machine::default();
    for (name, value) in [
        ("mørk", "1"),
        ("animasjoner", "1"),
        ("fliser", "0"),
        ("varsler", "1"),
        ("bakgrunn", "2"),
        ("minne", "77"),
        ("minne-totalt", "505"),
        ("prosessorer", "1"),
        ("side", "2"),
        ("klokke", "1"),
        ("ikoner", "1"),
        ("dato", "1"),
        ("fart", "1"),
        ("bredde", "1280"),
        ("høyde", "800"),
        ("kontrast", "0"),
    ] {
        let mut disk = machine.0.borrow_mut();
        disk.settings.push((name.into(), value.into()));
    }
    let mut app = App::load(INNSTILLINGER, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(760, 520, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 540,
        k: 1,
    };
    b.wait(0);
    assert_eq!(b.app.stopped(), None);
    b
}

/// The changes the app has asked for, but for which page it is on.
fn asked(b: &Bench) -> Vec<(String, String)> {
    let all = b.machine.0.borrow().asked.clone();
    all.into_iter().filter(|a| a.0 != "side").collect()
}

fn switches(b: &Bench) -> Vec<(i32, i32)> {
    let all = b.nodes().iter().enumerate();
    all.filter(|(_, n)| n.kind == Kind::Switch)
        .map(|(i, _)| b.centre(i))
        .collect()
}

#[test]
fn the_switches_of_settings_show_and_change_the_real_values() {
    let mut b = settings_app();
    b.shows("Mørkt");
    b.shows("Lyst");
    // The theme is chosen by its picture.
    b.click("tema:0");
    settle(&mut b);
    let places = switches(&b);
    assert_eq!(places.len(), 3);
    for place in places {
        b.click_at(place);
        settle(&mut b);
    }
    assert_eq!(
        asked(&b),
        [
            ("mørk".into(), "0".into()),
            ("fliser".into(), "1".into()),
            ("kontrast".into(), "1".into()),
            ("animasjoner".into(), "0".into()),
        ]
    );
    // What is changed elsewhere is shown when the app is told to look again.
    let again = switches(&b)[0];
    b.click_at(again);
    settle(&mut b);
    assert_eq!(asked(&b).last().unwrap().1, "0");
    b.machine.0.borrow_mut().settings[2].1 = "1".into();
    b.app.refresh();
    let again = switches(&b)[0];
    b.click_at(again);
    settle(&mut b);
    assert_eq!(asked(&b).last().unwrap(), &("fliser".into(), "0".into()));
}

#[test]
fn a_wallpaper_is_chosen_by_its_picture_and_named() {
    let mut b = settings_app();
    // Tall enough for all four lines of pictures.
    b.app.resize(760, 760, 1);
    b.h = 780;
    b.click("Bakgrunn");
    settle(&mut b);
    b.shows("Honning");
    let pictures: Vec<usize> = (0..b.nodes().len())
        .filter(|&i| b.nodes()[i].text.starts_with("bakgrunn:"))
        .collect();
    assert_eq!(pictures.len(), 12);
    let nine = b.centre(pictures[9]);
    b.click_at(nine);
    settle(&mut b);
    assert_eq!(asked(&b), [("bakgrunn".into(), "9".into())]);
    b.shows("Bjørk");
    // Four to a line, all of one shape, and none over another.
    let rects: Vec<Rect> = pictures.iter().map(|&i| b.app.layout.rects[i]).collect();
    assert_eq!(rects[0].y, rects[3].y);
    assert!(rects[4].y >= rects[0].y + rects[0].h);
    for r in &rects {
        assert!(r.w > 80 && (r.h - r.w * 5 / 8).abs() <= 1, "{r:?}");
    }
}

#[test]
fn settings_pages_search_and_the_panels_of_the_desktop() {
    let mut b = settings_app();
    b.click("Om ZELQA");
    settle(&mut b);
    b.shows("77 MB av 505 MB");
    b.click("Sikkerhet");
    settle(&mut b);
    b.click("Tilganger");
    settle(&mut b);
    b.click("Sikkerhetskopi");
    settle(&mut b);
    b.click("Historikk");
    settle(&mut b);
    b.click("Angre og gjør om");
    settle(&mut b);
    b.click("Lagre og hente økt");
    settle(&mut b);
    let values: Vec<String> = asked(&b).into_iter().map(|a| a.1).collect();
    assert_eq!(values, ["2", "1", "3", "4"]);
    // The search leaves only the pages that hold what is written.
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("minne");
    settle(&mut b);
    let pages = buttons(&b);
    assert!(pages.contains(&"Om ZELQA".into()), "{pages:?}");
    assert!(!pages.contains(&"Bakgrunn".into()), "{pages:?}");
}

#[test]
fn settings_open_on_the_page_the_desktop_asks_for() {
    let mut b = settings_app();
    let mut disk = b.machine.0.borrow_mut();
    disk.settings.iter_mut().find(|s| s.0 == "side").unwrap().1 = "4".into();
    drop(disk);
    b.app.refresh();
    b.shows("Vis varsler");
}

/// Writes pictures of the settings pages when `ZELQA_SHOW` names a folder.
#[test]
fn pictures_of_settings() {
    let Ok(folder) = std::env::var("ZELQA_SHOW") else {
        return;
    };
    for (name, look) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        for page in ["Utseende", "Bruker", "Mus", "Om ZELQA"] {
            let mut b = settings_app();
            b.click(page);
            settle(&mut b);
            let (w, h) = (1520u32, 1040u32);
            b.app.resize(w as i32, h as i32, 2);
            let p = look.palette();
            let mut px = vec![0u32; (w * h) as usize];
            let mut c = Canvas::new(&mut px, w, h).expect("a canvas");
            c.fill(p.surface);
            b.app.draw(&mut c, p);
            let mut out = format!("P6 {w} {h} 255\n").into_bytes();
            for v in px {
                out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]);
            }
            std::fs::create_dir_all(&folder).expect("a folder");
            std::fs::write(format!("{folder}/{page}-{name}.ppm"), out).expect("written");
        }
    }
}

#[test]
fn the_smaller_choices_are_made_on_their_own_pages() {
    let mut b = settings_app();
    b.app.resize(760, 640, 1);
    b.h = 660;
    for (page, count) in [("Skrivebord", 2), ("Klokke", 2), ("Mus", 1)] {
        b.click(page);
        settle(&mut b);
        assert_eq!(switches(&b).len(), count, "{page}");
        for place in switches(&b) {
            b.click_at(place);
            settle(&mut b);
        }
    }
    let names: Vec<String> = asked(&b).into_iter().map(|a| a.0).collect();
    assert_eq!(names, ["klokke", "ikoner", "tid12", "dato", "naturlig"]);
    b.click("Rask");
    settle(&mut b);
    assert_eq!(asked(&b).last().unwrap(), &("fart".into(), "2".into()));
    b.click("Bruker");
    settle(&mut b);
    b.click("bruker:2");
    settle(&mut b);
    assert_eq!(asked(&b).last().unwrap(), &("bruker".into(), "3".into()));
    // Who it is stands in the side bar.
    b.shows("Isbjørn");
}

#[test]
fn what_is_not_supported_says_so_and_offers_nothing() {
    let mut b = settings_app();
    b.app.resize(760, 640, 1);
    b.h = 660;
    for page in ["Wi-Fi", "Bluetooth", "Lyd"] {
        b.click(page);
        settle(&mut b);
        b.shows("Ikke støttet ennå");
        assert!(switches(&b).is_empty(), "{page}");
    }
    assert!(asked(&b).is_empty());
    b.click("Mus");
    settle(&mut b);
    // The pointers are chosen by their pictures.
    b.click("peker:1");
    settle(&mut b);
    b.click("pekerstr:1:2");
    settle(&mut b);
    assert_eq!(
        asked(&b),
        [
            ("peker".into(), "1".into()),
            ("pekerstørrelse".into(), "2".into())
        ]
    );
}

/// The page is the desktop's to say, so that a search can move an app that is open.
#[test]
fn settings_tell_their_page_and_follow_the_desktops() {
    let mut b = settings_app();
    b.click("Mus");
    settle(&mut b);
    let last = b.machine.0.borrow().asked.last().cloned();
    assert_eq!(last, Some(("side".into(), "7".into())));
    b.shows("Pekerfart");
    // A search for the wallpaper asks for its page.
    let mut disk = b.machine.0.borrow_mut();
    disk.settings.iter_mut().find(|s| s.0 == "side").unwrap().1 = "3".into();
    drop(disk);
    b.app.refresh();
    b.shows("Honning");
}

#[test]
fn what_is_deleted_lies_in_the_bin_until_it_is_emptied_or_put_back() {
    let mut b = filer();
    settle(&mut b);
    for name in ["notat.txt", "aa.txt"] {
        b.click(name);
        settle(&mut b);
        b.click("Slett");
        b.click("Til papirkurven");
        settle(&mut b);
    }
    // Gone from the folder, but not from the disk.
    let has = |b: &Bench, path: &str| b.machine.0.borrow().files.contains_key(path);
    assert!(!has(&b, "/home/notat.txt"));
    assert_eq!(kept(&b, "/home/.papirkurv/notat.txt"), "blåbær\n");
    b.click("Papirkurv");
    settle(&mut b);
    b.shows("2 elementer");
    // One goes back to where it was, with what it held.
    b.click("notat.txt");
    settle(&mut b);
    b.click("Legg tilbake");
    settle(&mut b);
    b.shows("La tilbake notat.txt");
    assert_eq!(kept(&b, "/home/notat.txt"), "blåbær\n");
    b.shows("1 element");
    // Emptying is asked about twice, and then it is gone.
    b.click("Tøm papirkurven");
    settle(&mut b);
    assert!(has(&b, "/home/.papirkurv/aa.txt"));
    b.click("Tøm for godt");
    settle(&mut b);
    b.shows("Papirkurven er tom");
    let signs = b.nodes().iter().filter(|n| n.kind == Kind::Icon);
    let bins: Vec<&str> = signs
        .map(|n| n.text.as_str())
        .filter(|t| t.ends_with("kurv") || t.ends_with("kurv-full"))
        .collect();
    assert_eq!(bins, ["kurv", "fil-kurv"]);
    drawn_from_its_own_place(&mut b);

    assert!(!has(&b, "/home/.papirkurv/aa.txt"));
    assert!(has(&b, "/home/notat.txt"));
}

#[test]
fn two_of_one_name_live_beside_each_other_in_the_bin() {
    let mut b = filer();
    settle(&mut b);
    for text in ["en", "to"] {
        b.machine
            .clone()
            .write("/home/x.txt", text.as_bytes())
            .unwrap();
        b.click("Hjem");
        settle(&mut b);
        b.click("x.txt");
        settle(&mut b);
        b.click("Slett");
        b.click("Til papirkurven");
        settle(&mut b);
    }
    assert_eq!(kept(&b, "/home/.papirkurv/x.txt"), "en");
    assert_eq!(kept(&b, "/home/.papirkurv/2 x.txt"), "to");
    // The second goes back under its own name, not the one it had in the bin.
    b.click("Papirkurv");
    settle(&mut b);
    b.click("2 x.txt");
    settle(&mut b);
    b.click("Legg tilbake");
    settle(&mut b);
    assert_eq!(kept(&b, "/home/x.txt"), "to");
    // The first cannot take its place while that one lies there.
    b.click("x.txt");
    settle(&mut b);
    b.click("Legg tilbake");
    settle(&mut b);
    b.shows("Det ligger noe med navnet x.txt der fra før");
    assert_eq!(kept(&b, "/home/x.txt"), "to");
    assert_eq!(kept(&b, "/home/.papirkurv/x.txt"), "en");
}

/// The light under the pointer on a line of the side bar covers the sign before the
/// name, as the mark of the chosen line does.
#[test]
fn a_line_is_lit_with_its_sign() {
    let mut b = settings_app();
    b.click("Mus");
    settle(&mut b);
    let row = b.find(Kind::Button, "Klokke");
    let name = b.app.layout.rects[row];
    let sign = b
        .nodes()
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == Kind::Icon)
        .map(|(i, _)| b.app.layout.rects[i])
        .find(|r| r.y < name.y + name.h && name.y < r.y + r.h)
        .expect("its sign");
    let p = Appearance::Dark.palette();
    let drawn = |b: &mut Bench| {
        let mut px = vec![0u32; (W * b.h) as usize];
        let mut c = Canvas::new(&mut px, W as u32, b.h as u32).expect("a canvas");
        c.fill(p.surface);
        b.app.draw(&mut c, p);
        px
    };
    let before = drawn(&mut b);
    let at = b.centre(row);
    b.app.input(Input::Pointer {
        kind: PointerKind::Move,
        x: at.0,
        y: at.1,
    });
    let after = drawn(&mut b);
    // Beside the sign, and in the middle of the name.
    for x in [sign.x - 2, sign.x + sign.w + 2, name.x + name.w / 2] {
        let i = (at.1 * W + x) as usize;
        assert_ne!(before[i], after[i], "{x}");
    }
}

#[test]
fn the_screen_page_shows_the_resolution_and_sets_the_size() {
    let mut b = settings_app();
    b.app.resize(760, 700, 1);
    b.h = 720;
    b.click("Skjerm");
    settle(&mut b);
    b.shows("1280 × 800");
    // Doubling a screen this small would do nothing, so it is not offered.
    assert!(!buttons(&b).contains(&"200 %".into()));
    for (name, value) in [("bredde", "1920"), ("høyde", "1080")] {
        b.machine.clone().set_setting(name, value);
    }
    b.machine.0.borrow_mut().asked.clear();
    b.app.refresh();
    b.click("200 %");
    settle(&mut b);
    assert_eq!(asked(&b), [("skala".into(), "2".into())]);
    assert!(switches(&b).is_empty());
}

/// Puts `name` of the home folder in the bin.
fn throw_away(b: &mut Bench, name: &str) {
    b.click(name);
    settle(b);
    b.click("Slett");
    b.click("Til papirkurven");
    settle(b);
}

#[test]
fn a_thing_whose_folder_is_gone_is_put_back_at_home() {
    let mut b = filer();
    settle(&mut b);
    throw_away(&mut b, "notat.txt");
    b.machine
        .clone()
        .write(
            "/home/.papirkurv/.liste",
            b"notat.txt\tvekk/borte/notat.txt",
        )
        .unwrap();
    b.click("Papirkurv");
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    b.click("Legg tilbake");
    settle(&mut b);
    b.shows("La tilbake notat.txt i Hjem, for mappa er borte");
    assert_eq!(kept(&b, "/home/notat.txt"), "blåbær\n");
}

#[test]
fn a_name_too_long_for_a_second_copy_is_still_thrown_away() {
    let mut b = filer();
    settle(&mut b);
    let name = "abcdefghijklmnopqrstuvwxyz-abcdefghijklmno.txt";
    for text in ["en", "to"] {
        let path = format!("/home/{name}");
        b.machine.clone().write(&path, text.as_bytes()).unwrap();
        b.click("Hjem");
        settle(&mut b);
        throw_away(&mut b, name);
    }
    assert_eq!(kept(&b, "/home/.papirkurv/kastet 1"), "to");
    // It goes back under the name it had.
    b.click("Papirkurv");
    settle(&mut b);
    b.click("kastet 1");
    settle(&mut b);
    b.click("Legg tilbake");
    settle(&mut b);
    assert_eq!(kept(&b, &format!("/home/{name}")), "to");
}

#[test]
fn a_thing_is_deleted_also_when_its_place_cannot_be_noted() {
    let mut b = filer();
    settle(&mut b);
    throw_away(&mut b, "notat.txt");
    let list = kept(&b, "/home/.papirkurv/.liste");
    assert!(list.contains("notat.txt\t"));
    b.machine.0.borrow_mut().refused = "/home/.papirkurv/.liste".into();
    throw_away(&mut b, "aa.txt");
    b.shows("Slettet aa.txt. Stedet ble ikke husket");
    // The list that was there is as it was.
    assert_eq!(kept(&b, "/home/.papirkurv/.liste"), list);
}

#[test]
fn the_keyboard_is_chosen_from_a_list() {
    let mut b = settings_app();
    b.app.resize(760, 700, 1);
    b.h = 720;
    b.click("Språk og tastatur");
    settle(&mut b);
    assert_eq!(ticked(&b), ["Norsk"]);
    b.click("Svensk");
    settle(&mut b);
    b.click("Engelsk (USA)");
    settle(&mut b);
    let chosen: Vec<String> = asked(&b).into_iter().map(|a| a.1).collect();
    assert_eq!(chosen, ["1", "3"]);
    assert_eq!(ticked(&b), ["Engelsk (USA)"]);
}

/// The buttons that have the tick on their own line.
fn ticked(b: &Bench) -> Vec<String> {
    let nodes = b.nodes();
    let ticks: Vec<i32> = (0..nodes.len())
        .filter(|&i| nodes[i].kind == Kind::Icon && nodes[i].text == "valgt")
        .map(|i| b.centre(i).1)
        .collect();
    (0..nodes.len())
        .filter(|&i| nodes[i].kind == Kind::Button && b.centre(i).0 > 220)
        .filter(|&i| ticks.iter().any(|y| (y - b.centre(i).1).abs() <= 2))
        .map(|i| nodes[i].text.clone())
        .collect()
}

#[test]
fn the_list_of_origins_keeps_what_it_had() {
    let mut b = filer();
    settle(&mut b);
    throw_away(&mut b, "notat.txt");
    throw_away(&mut b, "aa.txt");
    let list = kept(&b, "/home/.papirkurv/.liste");
    for name in ["notat.txt\t", "aa.txt\t"] {
        assert!(list.contains(name), "{list:?}");
    }
}

const EDITOR: &[u8] = include_bytes!("../../../apps/editor/editor.zel");

/// The editor on a machine with notes and one other text file.
fn editor() -> Bench {
    let machine = Machine::default();
    {
        let mut m = machine.clone();
        m.make_folder("/home").unwrap();
        m.write("/home/notater.txt", "blåbær".as_bytes()).unwrap();
        m.write("/home/aa.txt", b"x").unwrap();
        m.write("/home/bilde.png", b"x").unwrap();
    }
    let mut app = App::load(EDITOR, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(640, 420, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 440,
        k: 1,
    };
    settle(&mut b);
    assert_eq!(b.app.stopped(), None);
    b
}

fn held(b: &Bench, path: &str) -> String {
    let disk = b.machine.0.borrow();
    let bytes = disk.files.get(path).cloned().unwrap_or_default();
    String::from_utf8(bytes).expect("text")
}

/// Types at the end of the text.
fn add(b: &mut Bench, text: &str) {
    let at = b.centre(b.first(Kind::TextArea));
    b.click_at(at);
    b.ctrl('a');
    b.key(Key::Right);
    for c in text.chars() {
        b.key(Key::Char(c));
        settle(b);
    }
}

#[test]
fn the_editor_opens_the_notes_and_writes_what_is_typed_to_the_file() {
    let mut b = editor();
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær");
    // Only the text files are offered.
    assert_eq!(
        buttons(&b),
        ["aa.txt", "notater.txt", "Ny fil", "Versjoner"]
    );
    add(&mut b, " og æøå");
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær og æøå");
    assert!(b.texts().iter().any(|t| t == "Lagret"), "{:?}", b.texts());
    b.click("aa.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "x");
    add(&mut b, "y");
    assert_eq!(held(&b, "/home/aa.txt"), "xy");
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær og æøå");
}

#[test]
fn a_new_file_is_made_with_the_ending_and_never_over_another() {
    let mut b = editor();
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("  liste ");
    b.click("Ny fil");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "");
    add(&mut b, "melk");
    assert_eq!(held(&b, "/home/liste.txt"), "melk");
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("aa");
    b.click("Ny fil");
    settle(&mut b);
    assert!(
        b.texts().iter().any(|t| t == "Navnet er tatt"),
        "{:?}",
        b.texts()
    );
    assert_eq!(held(&b, "/home/aa.txt"), "x");
}

#[test]
fn a_file_changed_elsewhere_is_left_alone_and_a_full_disk_is_said() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/notater.txt", b"av en annen")
        .unwrap();
    add(&mut b, "!");
    assert_eq!(held(&b, "/home/notater.txt"), "av en annen");
    let said = b.texts().join(" | ");
    assert!(said.contains("endret et annet sted"), "{said}");
    // Given up by the user's choice, it is read anew and can be written.
    b.click("Forkast");
    settle(&mut b);
    add(&mut b, "?");
    assert_eq!(held(&b, "/home/notater.txt"), "av en annen?");
    b.machine.0.borrow_mut().full = true;
    add(&mut b, "#");
    let said = b.texts().join(" | ");
    assert!(said.contains("Disken kan være full"), "{said}");
    assert_eq!(held(&b, "/home/notater.txt"), "av en annen?");
}

/// The names of the kept versions, as they lie on the disk.
fn kept_versions(b: &Bench) -> Vec<String> {
    let disk = b.machine.0.borrow();
    let names = disk.files.keys();
    let under = names.filter_map(|n| n.strip_prefix("/home/.versjoner/"));
    under.map(String::from).collect()
}

#[test]
fn what_was_there_before_a_change_is_kept_and_can_be_brought_back() {
    let mut b = editor();
    assert!(kept_versions(&b).is_empty());
    add(&mut b, " og mer");
    // Once for this reading of the file, not once for each letter.
    assert_eq!(kept_versions(&b), ["1~notater.txt"]);
    assert_eq!(held(&b, "/home/.versjoner/1~notater.txt"), "blåbær");
    b.click("Versjoner");
    settle(&mut b);
    b.click("1 (8 byte): blåbær");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær");
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær");
    // What it replaced is a version too.
    assert_eq!(held(&b, "/home/.versjoner/2~notater.txt"), "blåbær og mer");
}

#[test]
fn old_versions_go_when_there_are_too_many_or_they_take_too_much() {
    let mut b = editor();
    {
        let mut m = b.machine.clone();
        m.make_folder("/home/.versjoner").unwrap();
        for n in 1..=20 {
            m.write(&format!("/home/.versjoner/{n}~aa.txt"), b"gammel")
                .unwrap();
        }
    }
    add(&mut b, "!");
    let kept = kept_versions(&b);
    assert_eq!(kept.len(), 20, "{kept:?}");
    assert!(!kept.iter().any(|n| n == "1~aa.txt"), "{kept:?}");
    assert!(kept.iter().any(|n| n == "21~notater.txt"), "{kept:?}");
    // Ten large ones fill the room long before there are twenty.
    let mut b = editor();
    {
        let mut m = b.machine.clone();
        m.make_folder("/home/.versjoner").unwrap();
        for n in 1..=10 {
            m.write(&format!("/home/.versjoner/{n}~aa.txt"), &[b'a'; 16000])
                .unwrap();
        }
    }
    add(&mut b, "!");
    let disk = b.machine.0.borrow();
    let taken: usize = disk
        .files
        .iter()
        .filter(|(n, _)| n.starts_with("/home/.versjoner/"))
        .map(|(_, data)| data.len())
        .sum();
    assert!(taken <= 131072, "{taken}");
    assert!(disk.files.contains_key("/home/.versjoner/10~aa.txt"));
}

#[test]
fn one_can_write_as_soon_as_the_editor_is_there_and_after_choosing_a_file() {
    let mut b = editor();
    // Nothing has been clicked.
    b.write("!");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær!");
    b.click("aa.txt");
    settle(&mut b);
    b.write("yz");
    settle(&mut b);
    assert_eq!(held(&b, "/home/aa.txt"), "xyz");
    // The field for a new name is chosen by clicking it, and keeps what is typed there.
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("ny");
    settle(&mut b);
    assert_eq!(held(&b, "/home/aa.txt"), "xyz");
}

#[test]
fn the_notes_are_offered_before_the_file_exists() {
    let machine = Machine::default();
    machine.clone().make_folder("/home").unwrap();
    let mut app = App::load(EDITOR, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(640, 420, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 440,
        k: 1,
    };
    settle(&mut b);
    assert_eq!(buttons(&b), ["notater.txt", "Ny fil", "Versjoner"]);
    b.write("hei");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "hei");
}

fn said_so(b: &Bench, what: &str) -> bool {
    b.texts().iter().any(|t| t.contains(what))
}

#[test]
fn text_that_could_not_be_saved_is_not_dropped_by_looking_elsewhere() {
    let mut b = editor();
    b.machine.0.borrow_mut().full = true;
    add(&mut b, " viktig");
    b.click("aa.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær viktig");
    assert!(said_so(&b, "lagre eller forkast"), "{:?}", b.texts());
    // With room again it is saved as it stands.
    b.machine.0.borrow_mut().full = false;
    b.click("Prøv igjen");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær viktig");
    b.click("aa.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "x");
}

#[test]
fn after_a_change_elsewhere_the_text_can_become_a_new_file_or_be_given_up() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/notater.txt", b"av en annen")
        .unwrap();
    add(&mut b, "!");
    b.click("Lagre som ny fil");
    settle(&mut b);
    assert_eq!(held(&b, "/home/kopi 2.txt"), "blåbær!");
    assert_eq!(held(&b, "/home/notater.txt"), "av en annen");
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær!");
    b.click("notater.txt");
    settle(&mut b);
    b.machine
        .clone()
        .write("/home/notater.txt", b"igjen")
        .unwrap();
    add(&mut b, "?");
    b.click("Forkast");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "igjen");
    assert_eq!(held(&b, "/home/notater.txt"), "igjen");
}

#[test]
fn nothing_is_written_over_before_what_was_there_is_put_away() {
    let mut b = editor();
    b.machine.0.borrow_mut().refused = "/home/.versjoner/1~notater.txt".into();
    add(&mut b, "!");
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær");
    assert!(said_so(&b, "forrige versjon"), "{:?}", b.texts());
    // No empty version is left to be brought back by mistake.
    assert!(kept_versions(&b).is_empty(), "{:?}", kept_versions(&b));
    b.machine.0.borrow_mut().refused = String::new();
    b.click("Prøv igjen");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær!");
    assert_eq!(held(&b, "/home/.versjoner/1~notater.txt"), "blåbær");
}

#[test]
fn too_much_text_and_too_long_a_name_are_said_and_nothing_is_lost() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/aa.txt", &[b'a'; 16384])
        .unwrap();
    b.click("aa.txt");
    settle(&mut b);
    add(&mut b, "b");
    assert!(said_so(&b, "16 kB"), "{:?}", b.texts());
    assert_eq!(held(&b, "/home/aa.txt").len(), 16384);
    b.click("notater.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text.len(), 16385);
    b.click("Forkast");
    settle(&mut b);
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write(&"n".repeat(35));
    b.click("Ny fil");
    settle(&mut b);
    assert!(said_so(&b, "for langt"), "{:?}", b.texts());
}

#[test]
fn one_files_many_versions_go_before_another_files_only_one() {
    let mut b = editor();
    {
        let mut m = b.machine.clone();
        m.make_folder("/home/.versjoner").unwrap();
        m.write("/home/.versjoner/1~aa.txt", b"den eneste").unwrap();
        for n in 2..=20 {
            m.write(&format!("/home/.versjoner/{n}~bb.txt"), b"en av mange")
                .unwrap();
        }
    }
    add(&mut b, "!");
    let kept = kept_versions(&b);
    assert_eq!(kept.len(), 20, "{kept:?}");
    assert!(kept.iter().any(|n| n == "1~aa.txt"), "{kept:?}");
    assert!(!kept.iter().any(|n| n == "2~bb.txt"), "{kept:?}");
}

#[test]
fn files_are_in_norwegian_order() {
    let mut b = editor();
    for name in ["Ål.txt", "Ørret.txt", "Ære.txt", "zebra.txt"] {
        b.machine
            .clone()
            .write(&format!("/home/{name}"), b"")
            .unwrap();
    }
    b.click("Ny fil");
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("mm");
    b.click("Ny fil");
    settle(&mut b);
    let names: Vec<String> = buttons(&b)
        .into_iter()
        .filter(|n| n.ends_with(".txt"))
        .collect();
    assert_eq!(
        names,
        [
            "aa.txt",
            "mm.txt",
            "notater.txt",
            "zebra.txt",
            "Ære.txt",
            "Ørret.txt",
            "Ål.txt"
        ]
    );
}

#[test]
fn enter_and_the_arrows_work_before_anything_is_chosen() {
    let mut b = editor();
    b.key(Key::Enter);
    b.write("to");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær\nto");
    let mut b = editor();
    b.key(Key::Left);
    b.key(Key::Backspace);
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbr");
}

#[test]
fn the_shipped_editor_is_built_from_its_source() {
    let source = include_bytes!("../../../apps/editor/editor.varde");
    let lock = include_str!("../../../apps/editor/varde.lock");
    let hash = source.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let line = format!("source_fingerprint = \"fnv1a64:{hash:016x}\"");
    assert!(lock.contains(&line), "build the app again: {line}");
}

fn new_file(b: &mut Bench, name: &str) {
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write(name);
    b.click("Ny fil");
    settle(b);
}

/// Closes the editor's window and opens it again, on the same machine.
fn reopened(b: Bench) -> Bench {
    let machine = b.machine;
    let mut app = App::load(EDITOR, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(640, 420, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 440,
        k: 1,
    };
    settle(&mut b);
    b
}

#[test]
fn a_file_made_elsewhere_is_never_emptied_or_written_over() {
    let mut b = editor();
    let mut m = b.machine.clone();
    // Made after the editor read what is there.
    m.write("/home/viktig.txt", b"ANDRES").unwrap();
    new_file(&mut b, "viktig");
    assert_eq!(held(&b, "/home/viktig.txt"), "ANDRES");
    assert!(said_so(&b, "Navnet er tatt"), "{:?}", b.texts());
    m.write("/home/kopi 2.txt", b"ANDRES KOPI").unwrap();
    m.write("/home/notater.txt", b"av en annen").unwrap();
    add(&mut b, "!");
    b.click("Lagre som ny fil");
    settle(&mut b);
    assert_eq!(held(&b, "/home/kopi 2.txt"), "ANDRES KOPI");
    assert_eq!(held(&b, "/home/kopi 3.txt"), "blåbær!");
}

#[test]
fn text_that_did_not_reach_its_file_is_there_when_the_window_is_opened_again() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/notater.txt", b"av en annen")
        .unwrap();
    add(&mut b, "!");
    let mut b = reopened(b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær!");
    assert!(said_so(&b, "Ulagret utkast"), "{:?}", b.texts());
    assert_eq!(held(&b, "/home/notater.txt"), "av en annen");
    // Chosen, it goes into the file, and what was there is kept.
    b.click("Legg i fila");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær!");
    let kept = kept_versions(&b);
    assert!(
        kept.iter()
            .any(|n| held(&b, &format!("/home/.versjoner/{n}")) == "av en annen"),
        "{kept:?}"
    );
    let b = reopened(b);
    assert!(!said_so(&b, "Ulagret utkast"), "{:?}", b.texts());
}

#[test]
fn a_full_disk_says_that_closing_would_lose_the_text() {
    let mut b = editor();
    b.machine.0.borrow_mut().full = true;
    add(&mut b, "!");
    assert!(said_so(&b, "går teksten tapt"), "{:?}", b.texts());
}

#[test]
fn a_file_taken_away_is_not_made_again_unasked() {
    let mut b = editor();
    b.machine.0.borrow_mut().files.remove("/home/notater.txt");
    add(&mut b, "!");
    assert!(!b.machine.0.borrow().files.contains_key("/home/notater.txt"));
    assert!(said_so(&b, "slettet eller flyttet"), "{:?}", b.texts());
    b.click("Prøv igjen");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær!");
}

#[test]
fn what_a_large_deletion_takes_is_kept_as_a_version() {
    let mut b = editor();
    add(&mut b, " og mer tekst");
    let at = b.centre(b.first(Kind::TextArea));
    b.click_at(at);
    b.ctrl('a');
    b.key(Key::Delete);
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "");
    let kept = kept_versions(&b);
    assert!(
        kept.iter()
            .any(|n| held(&b, &format!("/home/.versjoner/{n}")) == "blåbær og mer tekst"),
        "{kept:?}"
    );
}

#[test]
fn a_file_that_is_not_text_is_refused_and_left_alone() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/latin.txt", &[b'b', 0xe5, b't'])
        .unwrap();
    b.click("notater.txt");
    settle(&mut b);
    b.click("latin.txt");
    settle(&mut b);
    assert_eq!(b.app.stopped(), None);
    assert!(said_so(&b, "Kan ikke lese"), "{:?}", b.texts());
    b.write("x");
    b.key(Key::Enter);
    settle(&mut b);
    let disk = b.machine.0.borrow();
    assert_eq!(disk.files["/home/latin.txt"], [b'b', 0xe5, b't']);
}

#[test]
fn keys_in_the_name_field_stay_there_and_enter_makes_the_file() {
    let mut b = editor();
    let field = b.centre(b.last_field());
    b.click_at(field);
    b.write("liste");
    b.key(Key::Down);
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær");
    assert!(b.machine.0.borrow().files.contains_key("/home/liste.txt"));
    b.write("melk");
    settle(&mut b);
    assert_eq!(held(&b, "/home/liste.txt"), "melk");
    // In the text, Enter is a new line.
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(held(&b, "/home/liste.txt"), "melk\n");
}

#[test]
fn a_draft_is_not_written_into_the_file_until_that_is_chosen() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/notater.txt", b"av en annen")
        .unwrap();
    add(&mut b, "!");
    let mut b = reopened(b);
    add(&mut b, "?");
    assert_eq!(held(&b, "/home/notater.txt"), "av en annen");
    // Another file can be looked at; the draft stays where it is.
    b.click("aa.txt");
    settle(&mut b);
    b.click("notater.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær!?");
    b.click("Legg i fila");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær!?");
}

#[test]
fn a_draft_of_a_file_that_is_gone_is_still_offered() {
    let mut b = editor();
    b.click("aa.txt");
    settle(&mut b);
    b.machine.0.borrow_mut().files.remove("/home/aa.txt");
    add(&mut b, "y");
    let mut b = reopened(b);
    b.click("aa.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "xy");
}

#[test]
fn undo_works_right_after_a_button() {
    let mut b = editor();
    add(&mut b, "!");
    // A button that leaves the text on the screen: with no name it only says so.
    b.click("Ny fil");
    settle(&mut b);
    b.ctrl('z');
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær");
}

#[test]
fn a_draft_that_cannot_be_written_keeps_the_user_on_it() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/notater.txt", b"av en annen")
        .unwrap();
    add(&mut b, "!");
    let mut b = reopened(b);
    b.machine.0.borrow_mut().full = true;
    add(&mut b, "?");
    b.click("aa.txt");
    settle(&mut b);
    assert_eq!(b.nodes()[b.first(Kind::TextArea)].text, "blåbær!?");
    assert!(said_so(&b, "lagre eller forkast"), "{:?}", b.texts());
}

#[test]
fn saved_is_not_said_of_a_file_that_holds_something_else() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/notater.txt", b"av en annen")
        .unwrap();
    add(&mut b, "!");
    b.key(Key::Backspace);
    settle(&mut b);
    assert!(said_so(&b, "endret et annet sted"), "{:?}", b.texts());
    assert!(!b.texts().iter().any(|t| t == "Lagret"), "{:?}", b.texts());
    // Written over by choice, and what was there is kept.
    b.click("Skriv over");
    settle(&mut b);
    assert_eq!(held(&b, "/home/notater.txt"), "blåbær");
    let kept = kept_versions(&b);
    assert!(
        kept.iter()
            .any(|n| held(&b, &format!("/home/.versjoner/{n}")) == "av en annen"),
        "{kept:?}"
    );
}

#[test]
fn what_is_given_up_can_be_found_among_the_versions() {
    let mut b = editor();
    b.machine
        .clone()
        .write("/home/notater.txt", b"av en annen")
        .unwrap();
    add(&mut b, "!");
    b.click("Forkast");
    settle(&mut b);
    let kept = kept_versions(&b);
    assert!(
        kept.iter()
            .any(|n| held(&b, &format!("/home/.versjoner/{n}")) == "blåbær!"),
        "{kept:?}"
    );
}

const BILDER: &[u8] = include_bytes!("../../../apps/bilder/bilder.zel");
/// 40 by 20: the left half red, the right half blue.
const RED_BLUE: &[u8] = include_bytes!("../testdata/rodblaa.png");
const GREEN: &[u8] = include_bytes!("../testdata/gronn.jpg");

fn viewer(files: &[(&str, &[u8])]) -> Bench {
    let machine = Machine::default();
    {
        let mut m = machine.clone();
        m.make_folder("/home").unwrap();
        m.make_folder("/home/Bilder").unwrap();
        for (path, data) in files {
            // The folders on the way, as far down as the file lies.
            for (end, _) in path.match_indices('/').skip(2) {
                let folder = &path[..end];
                if m.list(folder).is_err() {
                    m.make_folder(folder).unwrap();
                }
            }
            m.write(path, data).unwrap();
        }
    }
    let mut app = App::load(BILDER, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(640, 420, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 440,
        k: 1,
    };
    settle(&mut b);
    assert_eq!(b.app.stopped(), None);
    b
}

/// How many pixels of the window are close to this colour.
fn coloured(b: &mut Bench, r: u8, g: u8, bl: u8) -> usize {
    let mut px = vec![0u32; 640 * 420];
    let mut c = Canvas::new(&mut px, 640, 420).expect("a canvas");
    let palette = Appearance::Dark.palette();
    c.fill(palette.surface);
    b.app.draw(&mut c, palette);
    let near = |v: u32, want: u8| v.abs_diff(u32::from(want)) < 24;
    px.iter()
        .filter(|&&p| near(p >> 16 & 255, r) && near(p >> 8 & 255, g) && near(p & 255, bl))
        .count()
}

/// The names of the small pictures on the page, as a screen reader hears them.
fn thumbs(b: &Bench) -> Vec<String> {
    let all = b.nodes().iter().filter(|n| n.kind == Kind::Image);
    all.map(|n| n.hint.clone())
        .filter(|h| !h.is_empty())
        .collect()
}

/// Clicks the small picture of `name`.
fn open(b: &mut Bench, name: &str) {
    let at = b
        .nodes()
        .iter()
        .position(|n| n.kind == Kind::Image && n.hint == name)
        .unwrap_or_else(|| panic!("no {name:?} among {:?}", thumbs(b)));
    let at = b.centre(at);
    b.click_at(at);
    settle(b);
}

#[test]
fn pictures_are_a_grid_and_one_opens_large_and_is_leafed_from() {
    let mut b = viewer(&[
        ("/home/Bilder/b.jpg", GREEN),
        ("/home/a.png", RED_BLUE),
        ("/home/notat.txt", b"ikke et bilde"),
    ]);
    assert_eq!(thumbs(&b), ["a.png", "b.jpg"]);
    assert!(said_so(&b, "2 bilder"), "{:?}", b.texts());
    // Both in their colours, at once.
    assert!(coloured(&mut b, 255, 0, 0) > 2000);
    assert!(coloured(&mut b, 0, 0, 255) > 2000);
    assert!(coloured(&mut b, 0, 200, 0) > 4000);
    open(&mut b, "a.png");
    // Large: at its own size, 40 by 20, and nothing of the other.
    assert!(said_so(&b, "1 av 2"), "{:?}", b.texts());
    let red = coloured(&mut b, 255, 0, 0);
    assert!((380..=420).contains(&red), "{red}");
    assert_eq!(coloured(&mut b, 0, 200, 0), 0);
    b.key(Key::Right);
    settle(&mut b);
    assert!(said_so(&b, "Bilder/b.jpg"), "{:?}", b.texts());
    assert!(coloured(&mut b, 0, 200, 0) > 200);
    b.key(Key::Right);
    settle(&mut b);
    assert!(said_so(&b, "1 av 2"), "round to the first: {:?}", b.texts());
    b.key(Key::Escape);
    settle(&mut b);
    assert_eq!(thumbs(&b), ["a.png", "b.jpg"]);
}

#[test]
fn each_folder_is_an_album() {
    let mut b = viewer(&[("/home/a.png", RED_BLUE), ("/home/Bilder/b.jpg", GREEN)]);
    b.click("Bilder");
    settle(&mut b);
    assert_eq!(thumbs(&b), ["b.jpg"]);
    assert!(said_so(&b, "1 bilde"), "{:?}", b.texts());
    b.click("Hjem");
    settle(&mut b);
    assert_eq!(thumbs(&b), ["a.png"]);
    b.click("Alle");
    settle(&mut b);
    assert_eq!(thumbs(&b), ["a.png", "b.jpg"]);
    // A folder without pictures has no button.
    assert!(
        !buttons(&b).iter().any(|n| n == "Foto"),
        "{:?}",
        buttons(&b)
    );
}

#[test]
fn many_pictures_are_in_pages_and_back_leads_to_the_one_looked_at() {
    let names: Vec<String> = (100..220).map(|n| format!("/home/{n}.png")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), RED_BLUE)).collect();
    let mut b = viewer(&files);
    let page =
        |from: u32, to: u32| -> Vec<String> { (from..to).map(|n| format!("{n}.png")).collect() };
    assert_eq!(thumbs(&b), page(100, 140));
    assert!(said_so(&b, "1 av 3"), "{:?}", b.texts());
    b.key(Key::Right);
    settle(&mut b);
    assert_eq!(thumbs(&b), page(140, 180));
    // Another album begins at its first page.
    b.click("Hjem");
    settle(&mut b);
    assert_eq!(thumbs(&b), page(100, 140));
    b.key(Key::Left);
    settle(&mut b);
    assert_eq!(thumbs(&b), page(180, 220));
    open(&mut b, "180.png");
    b.key(Key::Left);
    settle(&mut b);
    assert!(said_so(&b, "80 av 120"), "{:?}", b.texts());
    b.click("‹ Alle bilder");
    settle(&mut b);
    assert_eq!(thumbs(&b), page(140, 180));
}

#[test]
fn a_picture_is_opened_with_the_keyboard() {
    let mut b = viewer(&[("/home/a.png", RED_BLUE), ("/home/b.jpg", GREEN)]);
    // Tab goes on until the large view is open with Enter.
    for tabs in 1..8 {
        for _ in 0..tabs {
            b.key(Key::Tab);
        }
        b.key(Key::Enter);
        settle(&mut b);
        if said_so(&b, "2 av 2") {
            return;
        }
        b.key(Key::Escape);
        settle(&mut b);
    }
    panic!("never opened: {:?}", b.texts());
}

#[test]
fn what_is_no_picture_or_too_large_stops_nothing() {
    // A PNG whose head says it is far larger than memory.
    let mut huge = RED_BLUE.to_vec();
    huge[16..24].copy_from_slice(&[0, 0, 0x75, 0x30, 0, 0, 0x75, 0x30]);
    let big = vec![0u8; 300_000];
    let mut b = viewer(&[
        ("/home/a.png", &huge),
        ("/home/b.png", b"bare tekst"),
        ("/home/c.jpg", &GREEN[..40]),
        ("/home/d.jpg", &big),
        ("/home/e.png", RED_BLUE),
    ]);
    // What cannot be shown has its place in the grid all the same.
    assert_eq!(thumbs(&b), ["a.png", "b.png", "c.jpg", "d.jpg", "e.png"]);
    open(&mut b, "a.png");
    for _ in 0..3 {
        assert_eq!(b.app.stopped(), None);
        assert_eq!(coloured(&mut b, 255, 0, 0), 0);
        b.key(Key::Right);
        settle(&mut b);
    }
    assert!(said_so(&b, "for stor"), "{:?}", b.texts());
    let next = b.centre(b.find(Kind::Button, "Neste"));
    b.key(Key::Right);
    settle(&mut b);
    assert!(coloured(&mut b, 255, 0, 0) > 300);
    // The buttons stand where they stood.
    assert_eq!(b.centre(b.find(Kind::Button, "Neste")), next);
}

#[test]
fn with_no_pictures_the_viewer_says_where_to_put_them() {
    let b = viewer(&[]);
    assert!(said_so(&b, "Ingen bilder ennå"), "{:?}", b.texts());
    assert_eq!(buttons(&b), ["Les på nytt"]);
}

#[test]
fn what_is_transparent_shows_what_is_behind_it_in_squares() {
    let clear = include_bytes!("../testdata/gjennomsiktig.png");
    let mut b = viewer(&[("/home/a.png", clear)]);
    open(&mut b, "a.png");
    assert!(coloured(&mut b, 150, 150, 150) > 500);
    assert!(coloured(&mut b, 190, 190, 190) > 500);
    // Pure red, half opaque, over the squares.
    let half = include_bytes!("../testdata/halvgjennomsiktig.png");
    let mut b = viewer(&[("/home/a.png", half)]);
    open(&mut b, "a.png");
    assert_eq!(coloured(&mut b, 255, 0, 0), 0);
    let dark = coloured(&mut b, 203, 75, 75);
    let light = coloured(&mut b, 223, 95, 95);
    assert!(dark > 200 && light > 200, "{dark} {light}");
}

#[test]
fn a_thousand_pictures_are_listed_up_to_the_limit_and_nothing_stops() {
    let names: Vec<String> = (1000..2000)
        .map(|n| format!("/home/bilde-{n}.png"))
        .collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), RED_BLUE)).collect();
    let b = viewer(&files);
    assert!(said_so(&b, "500 bilder"), "{:?}", b.texts());
    assert!(said_so(&b, "de første 500"), "{:?}", b.texts());
}

#[test]
fn reading_again_keeps_the_open_picture_and_sees_what_has_changed() {
    let mut b = viewer(&[("/home/c.png", RED_BLUE)]);
    assert_eq!(thumbs(&b), ["c.png"]);
    b.machine.clone().write("/home/a.png", RED_BLUE).unwrap();
    b.machine.clone().write("/home/c.png", GREEN).unwrap();
    b.click("Les på nytt");
    settle(&mut b);
    assert_eq!(thumbs(&b), ["a.png", "c.png"]);
    // The file that changed under its name is shown anew.
    assert!(coloured(&mut b, 0, 200, 0) > 4000);
}

#[test]
fn pictures_are_in_norwegian_order() {
    let b = viewer(&[
        ("/home/Ål.png", RED_BLUE),
        ("/home/Ørn.png", RED_BLUE),
        ("/home/zebra.png", RED_BLUE),
        ("/home/Ære.png", RED_BLUE),
    ]);
    assert_eq!(thumbs(&b), ["zebra.png", "Ære.png", "Ørn.png", "Ål.png"]);
}

#[test]
fn the_shipped_viewer_is_built_from_its_source() {
    let source = include_bytes!("../../../apps/bilder/bilder.varde");
    let lock = include_str!("../../../apps/bilder/varde.lock");
    let hash = source.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let line = format!("source_fingerprint = \"fnv1a64:{hash:016x}\"");
    assert!(lock.contains(&line), "build the app again: {line}");
}

const TERMINAL: &[u8] = include_bytes!("../../../apps/terminal/terminal.zel");

fn terminal() -> Bench {
    let machine = Machine::default();
    {
        let mut m = machine.clone();
        m.make_folder("/home").unwrap();
        m.make_folder("/home/bilder").unwrap();
        m.write("/home/notat.txt", "blåbær\n".as_bytes()).unwrap();
    }
    let mut app = App::load(TERMINAL, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(640, 420, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 440,
        k: 1,
    };
    settle(&mut b);
    assert_eq!(b.app.stopped(), None);
    b
}

/// The rows on the terminal's screen, read back from its drawing commands, and where
/// the block is as (column, row).
fn screen(b: &Bench) -> (Vec<String>, (usize, usize)) {
    let commands = &b.nodes()[b.first(Kind::Canvas)].text;
    let mut rows: Vec<Vec<char>> = Vec::new();
    let mut block = (0, 0);
    let column = |x: &str| ((x.parse::<i32>().unwrap() - 8) * 5 + 21) as usize / 42;
    for command in commands.split(';') {
        let words: Vec<&str> = command.split_whitespace().collect();
        match words.first() {
            Some(&"text") => {
                let y: i32 = words[2].parse().unwrap();
                // The dot of a semicolon stands a little above its row.
                let (row, dot) = (((y - 22 + 7) / 20) as usize, (y - 22).rem_euclid(20) != 0);
                if rows.len() <= row {
                    rows.resize(row + 1, Vec::new());
                }
                for (i, c) in words[4].chars().enumerate() {
                    let at = column(words[1]) + i;
                    if rows[row].len() <= at {
                        rows[row].resize(at + 1, ' ');
                    }
                    rows[row][at] = if dot { ';' } else { c };
                }
            }
            // The block is the small one; the screen itself is a rectangle too.
            Some(&"rect") if words[3] == "8" => {
                let y: i32 = words[2].parse().unwrap();
                block = (column(words[1]), ((y - 9) / 20) as usize);
            }
            _ => {}
        }
    }
    let rows = rows.into_iter().map(|r| r.into_iter().collect()).collect();
    (rows, block)
}

fn command(b: &mut Bench, line: &str) {
    b.write(line);
    b.key(Key::Enter);
    settle(b);
}

fn on_screen(b: &Bench, what: &str) -> bool {
    screen(b).0.iter().any(|row| row.contains(what))
}

#[test]
fn one_writes_after_the_prompt_at_the_block() {
    let mut b = terminal();
    let (rows, block) = screen(&b);
    assert_eq!(rows, ["bruker@zelqa:~$"]);
    assert_eq!(block, (16, 0));
    // Nothing has been clicked, and there is no field to click.
    assert!(!b.nodes().iter().any(|n| n.kind == Kind::Field));
    b.write("echo a  b");
    let (rows, block) = screen(&b);
    assert_eq!(rows, ["bruker@zelqa:~$ echo a  b"]);
    assert_eq!(block, (25, 0));
    b.key(Key::Backspace);
    assert_eq!(screen(&b).0, ["bruker@zelqa:~$ echo a"]);
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(
        screen(&b).0,
        ["bruker@zelqa:~$ echo a", "a", "bruker@zelqa:~$"]
    );
}

#[test]
fn the_terminal_runs_commands_on_the_real_files_and_shows_what_they_say() {
    let mut b = terminal();
    command(&mut b, "ls");
    assert!(
        on_screen(&b, "notat.txt") && on_screen(&b, "bilder/"),
        "{:?}",
        screen(&b)
    );
    command(&mut b, "cat notat.txt");
    assert!(on_screen(&b, "blåbær"), "{:?}", screen(&b));
    command(&mut b, "cd bilder");
    command(&mut b, "echo 'hei; du' > en.txt");
    assert_eq!(held(&b, "/home/bilder/en.txt"), "hei; du\n");
    assert!(on_screen(&b, "bruker@zelqa:~/bilder$ "), "{:?}", screen(&b));
    // A semicolon separates the commands of a canvas and is drawn all the same.
    assert!(on_screen(&b, "'hei; du'"), "{:?}", screen(&b));
    command(&mut b, "tull");
    assert!(on_screen(&b, "ukjent kommando: tull"), "{:?}", screen(&b));
    b.ctrl('l');
    assert_eq!(screen(&b).0, ["bruker@zelqa:~/bilder$"]);
    assert_eq!(b.app.stopped(), None);
}

#[test]
fn the_arrows_bring_back_commands_and_old_rows_can_be_looked_at() {
    let mut b = terminal();
    command(&mut b, "echo en");
    command(&mut b, "echo to");
    let last = |b: &Bench| screen(b).0.last().cloned().unwrap_or_default();
    b.key(Key::Up);
    b.key(Key::Up);
    assert_eq!(last(&b), "bruker@zelqa:~$ echo en");
    b.key(Key::Down);
    assert_eq!(last(&b), "bruker@zelqa:~$ echo to");
    b.ctrl('u');
    assert_eq!(last(&b), "bruker@zelqa:~$");
    command(&mut b, "seq 1 60");
    let shown = |b: &Bench, what: &str| screen(b).0.iter().any(|r| r == what);
    // A window of 420 points holds 20 rows.
    assert_eq!(screen(&b).0.len(), 20);
    assert!(shown(&b, "60") && !shown(&b, "30"));
    b.key(Key::PageUp);
    b.key(Key::PageUp);
    b.key(Key::PageUp);
    assert!(shown(&b, "30") && !shown(&b, "60"), "{:?}", screen(&b));
    // What is typed goes to the end again.
    b.write("x");
    assert_eq!(last(&b), "bruker@zelqa:~$ x");
}

#[test]
fn a_line_longer_than_the_window_goes_on_in_the_next_row() {
    let mut b = terminal();
    b.write(&"a".repeat(100));
    let (rows, block) = screen(&b);
    // 74 letters fit in a window of 640 points.
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].len(), 74);
    assert_eq!(block, (116 - 74, 1));
}

#[test]
fn the_line_can_be_changed_where_the_block_stands() {
    let mut b = terminal();
    let last = |b: &Bench| screen(b).0.last().cloned().unwrap_or_default();
    b.write("cho abc");
    b.key(Key::Home);
    b.write("e");
    b.key(Key::Right);
    b.key(Key::End);
    b.key(Key::Left);
    b.key(Key::Left);
    b.key(Key::Delete);
    b.write("X");
    assert_eq!(last(&b), "bruker@zelqa:~$ echo aXc");
    // The block stands on the letter after what was written.
    assert_eq!(screen(&b).1, (23, 0));
    b.ctrl('a');
    assert_eq!(screen(&b).1, (16, 0));
    b.ctrl('e');
    b.write(" to");
    b.ctrl('w');
    assert_eq!(last(&b), "bruker@zelqa:~$ echo aXc");
    b.key(Key::Enter);
    settle(&mut b);
    assert!(on_screen(&b, "aXc"), "{:?}", screen(&b));
}

#[test]
fn a_long_answer_can_be_read_from_its_start() {
    let mut b = terminal();
    let text = format!("start{}slutt\n", "x".repeat(3000));
    b.machine
        .clone()
        .write("/home/lang.txt", text.as_bytes())
        .unwrap();
    command(&mut b, "cat lang.txt");
    let shows = |b: &Bench, what: &str| screen(b).0.iter().any(|r| r.contains(what));
    assert!(
        shows(&b, "slutt") && !shows(&b, "start"),
        "{:?}",
        screen(&b)
    );
    for _ in 0..20 {
        b.key(Key::PageUp);
    }
    // All the way up is a full screen from the first row, and it says how far it is.
    assert!(shows(&b, "start") && shows(&b, "↑"), "{:?}", screen(&b));
    assert!(screen(&b).0.len() >= 17, "{:?}", screen(&b));
    assert_eq!(b.app.stopped(), None);
}

#[test]
fn tab_completes_and_clear_is_a_command_like_another() {
    let mut b = terminal();
    let last = |b: &Bench| screen(b).0.last().cloned().unwrap_or_default();
    b.write("cat not");
    b.key(Key::Tab);
    settle(&mut b);
    assert_eq!(last(&b), "bruker@zelqa:~$ cat notat.txt");
    b.key(Key::Enter);
    settle(&mut b);
    command(&mut b, "touch nummer");
    b.write("cat n");
    b.key(Key::Tab);
    settle(&mut b);
    assert!(on_screen(&b, "notat.txt  nummer"), "{:?}", screen(&b));
    assert_eq!(last(&b), "bruker@zelqa:~$ cat n");
    b.ctrl('u');
    command(&mut b, "clear; echo x");
    assert_eq!(screen(&b).0, ["x", "bruker@zelqa:~$"]);
}

#[test]
fn the_shipped_terminal_is_built_from_its_source() {
    let source = include_bytes!("../../../apps/terminal/terminal.varde");
    let lock = include_str!("../../../apps/terminal/varde.lock");
    let hash = source.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let line = format!("source_fingerprint = \"fnv1a64:{hash:016x}\"");
    assert!(lock.contains(&line), "build the app again: {line}");
}

const SYSTEM: &[u8] = include_bytes!("../../../apps/system/system.zel");

fn told(machine: &Machine, name: &str, value: &str) {
    let mut disk = machine.0.borrow_mut();
    match disk.settings.iter_mut().find(|s| s.0 == name) {
        Some(setting) => setting.1 = value.into(),
        None => disk.settings.push((name.into(), value.into())),
    }
}

/// The machine a second after its start, with two apps and the display running.
fn oppgaver() -> Bench {
    let machine = Machine::default();
    machine.0.borrow_mut().usage = [0, 2, 64 << 20, 512 << 20];
    told(&machine, "maskin.tid", "1000000000");
    told(
        &machine,
        "maskin.prosesser",
        "1;services/display;0;31457280;0\n2;varde.elf;6;4194304;0\n3;varde.elf;3;8388608;0\n",
    );
    let mut app = App::load(SYSTEM, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(720, 520, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 520,
        k: 1,
    };
    settle(&mut b);
    b
}

/// What a screen reader says for the two cards.
fn cards(b: &Bench) -> String {
    b.nodes()[b.first(Kind::Canvas)].hint.clone()
}

/// The names in the list, in the order they stand.
fn listed(b: &Bench) -> Vec<String> {
    let names = ["Skjerm og vinduer", "System", "Editor", "Terminal"];
    let texts = b.texts();
    texts
        .into_iter()
        .filter(|t| names.contains(&t.as_str()))
        .collect()
}

#[test]
fn what_runs_is_listed_with_what_it_uses() {
    let mut b = oppgaver();
    assert!(
        cards(&b).contains("Minne 64,0 MB av 512 MB"),
        "{}",
        cards(&b)
    );
    assert!(said_so(&b, "3 prosesser"));
    // What no process has is shown too: 64 MB less the 42 the three have.
    let drawn = &b.nodes()[b.first(Kind::Canvas)].text;
    assert!(drawn.contains("Annet"), "{drawn}");
    assert!(drawn.contains(" 22,0 MB;"), "{drawn}");
    // The largest first.
    assert_eq!(listed(&b), ["Skjerm og vinduer", "Editor", "System"]);
    assert!(said_so(&b, "30,0 MB"), "{:?}", b.texts());
    // Only another app can be ended.
    assert_eq!(
        buttons(&b)
            .iter()
            .filter(|n| n.as_str() == "Avslutt")
            .count(),
        1
    );
    // A look later the editor has had half of one of the two processors.
    b.machine.0.borrow_mut().usage[0] = 500_000_000;
    told(&b.machine, "maskin.tid", "2000000000");
    told(
        &b.machine,
        "maskin.prosesser",
        "1;services/display;0;31457280;0\n2;varde.elf;6;4194304;0\n3;varde.elf;3;8388608;500000000\n",
    );
    b.wait(2_000);
    settle(&mut b);
    assert!(cards(&b).contains("Prosessor 25 %"), "{}", cards(&b));
    assert!(said_so(&b, "25 %"));
    b.click("Prosessorbruk");
    settle(&mut b);
    assert_eq!(listed(&b), ["Editor", "Skjerm og vinduer", "System"]);
    b.click("Navn");
    settle(&mut b);
    assert_eq!(listed(&b), ["Editor", "Skjerm og vinduer", "System"]);
    // The first press asks, and only the second ends.
    b.click("Avslutt");
    settle(&mut b);
    assert!(b.machine.0.borrow().asked.is_empty());
    told(&b.machine, "maskin.tid", "3000000000");
    b.click("Sikker?");
    settle(&mut b);
    let asked = b.machine.0.borrow().asked.clone();
    assert!(asked.contains(&("avslutt".into(), "3".into())), "{asked:?}");
    assert_eq!(b.app.stopped(), None);
}

#[test]
fn the_shipped_system_app_is_built_from_its_source() {
    let source = include_bytes!("../../../apps/system/system.varde");
    let lock = include_str!("../../../apps/system/varde.lock");
    let hash = source.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let line = format!("source_fingerprint = \"fnv1a64:{hash:016x}\"");
    assert!(lock.contains(&line), "build the app again: {line}");
}

#[test]
fn a_folder_in_bilder_is_an_album_and_a_wide_window_has_more_columns() {
    let names: Vec<String> = (10..30)
        .map(|n| format!("/home/Bilder/Ferie/{n}.png"))
        .collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), RED_BLUE)).collect();
    let mut b = viewer(&files);
    b.click("Ferie");
    settle(&mut b);
    assert!(said_so(&b, "20 bilder"), "{:?}", b.texts());
    let columns = |b: &mut Bench| {
        let first = b.centre(b.first(Kind::Image)).1;
        let images = 0..b.nodes().len();
        images
            .filter(|&i| b.nodes()[i].kind == Kind::Image && b.centre(i).1 == first)
            .count()
    };
    let narrow = columns(&mut b);
    b.app.resize(1200, 700, 1);
    settle(&mut b);
    assert!(narrow >= 3 && columns(&mut b) > narrow, "{narrow}");
}

#[test]
fn the_button_to_end_an_app_stands_on_the_line_of_its_name() {
    for width in [600, 660, 704, 720, 900] {
        let mut b = oppgaver();
        b.app.resize(width, 520, 1);
        settle(&mut b);
        let name = b.centre(b.find(Kind::Text, "Editor")).1;
        let button = b.centre(b.find(Kind::Button, "Avslutt")).1;
        assert!(name.abs_diff(button) <= 6, "{width}: {name} {button}");
    }
}

#[test]
fn a_question_left_unanswered_is_taken_back() {
    let mut b = oppgaver();
    b.click("Avslutt");
    b.wait(2_000);
    settle(&mut b);
    assert!(
        buttons(&b).iter().any(|n| n == "Sikker?"),
        "it stays a while"
    );
    for _ in 0..5 {
        b.wait(2_000);
        settle(&mut b);
    }
    assert!(!buttons(&b).iter().any(|n| n == "Sikker?"));
    assert!(b.machine.0.borrow().asked.is_empty());
}

#[test]
fn a_double_click_ends_nothing() {
    let mut b = oppgaver();
    b.click("Avslutt");
    settle(&mut b);
    b.click("Sikker?");
    settle(&mut b);
    assert!(b.machine.0.borrow().asked.is_empty());
}

#[test]
fn the_cards_follow_the_appearance_and_a_narrow_window_has_room_for_the_legend() {
    let mut b = oppgaver();
    let drawn = |b: &Bench| b.nodes()[b.first(Kind::Canvas)].text.clone();
    assert!(drawn(&b).contains("#1b2027"));
    b.app.set_appearance(false);
    settle(&mut b);
    assert!(drawn(&b).contains("#eef2f4") && !drawn(&b).contains("#1b2027"));
    b.app.resize(420, 520, 1);
    settle(&mut b);
    // Each of the four has a line of its own.
    let text = drawn(&b);
    let line = |word: &str| {
        let before = text.split(&format!(" 12 {word};")).next().unwrap();
        String::from(before.rsplit(' ').next().unwrap())
    };
    let lines = ["Skjerm", "Apper", "Tjenester", "Annet"].map(line);
    assert!(lines.windows(2).all(|w| w[0] != w[1]), "{lines:?}");
}

#[test]
fn the_rows_of_the_process_list_are_evenly_spaced() {
    let b = oppgaver();
    let at = |name: &str| b.centre(b.find(Kind::Text, name)).1;
    let (a, c, d) = (at("Skjerm og vinduer"), at("Editor"), at("System"));
    assert_eq!(c - a, d - c, "{a} {c} {d}");
}

#[test]
fn the_keyboard_stays_with_the_app_it_stood_on() {
    let mut b = oppgaver();
    for _ in 0..4 {
        b.key(Key::Tab);
    }
    b.key(Key::Enter);
    settle(&mut b);
    // The button now asks, and Enter once more, a moment later, means it.
    told(&b.machine, "maskin.tid", "3000000000");
    b.key(Key::Enter);
    settle(&mut b);
    let asked = b.machine.0.borrow().asked.clone();
    assert!(asked.contains(&("avslutt".into(), "3".into())), "{asked:?}");
}

#[test]
fn a_button_that_moves_takes_the_keyboard_with_it_and_no_other() {
    let mut b = oppgaver();
    let rows = |second: &str, third: &str| {
        format!("2;varde.elf;6;4194304;0\n3;varde.elf;3;{second};0\n4;varde.elf;5;{third};0\n")
    };
    told(&b.machine, "maskin.prosesser", &rows("9000000", "8000000"));
    b.wait(2_000);
    settle(&mut b);
    // The first button is the editor's, the larger of the two.
    for _ in 0..4 {
        b.key(Key::Tab);
    }
    // They change places.
    told(&b.machine, "maskin.prosesser", &rows("8000000", "9000000"));
    b.wait(2_000);
    settle(&mut b);
    b.key(Key::Enter);
    settle(&mut b);
    told(&b.machine, "maskin.tid", "9000000000");
    b.key(Key::Enter);
    settle(&mut b);
    let asked = b.machine.0.borrow().asked.clone();
    assert!(asked.contains(&("avslutt".into(), "3".into())), "{asked:?}");
}

#[test]
fn large_numbers_and_narrow_windows_keep_each_row_on_one_line() {
    let mut b = oppgaver();
    told(
        &b.machine,
        "maskin.prosesser",
        "1;services/display;0;268435456;754000000000\n3;varde.elf;3;2147483648;3723000000000\n",
    );
    b.wait(2_000);
    settle(&mut b);
    for width in [420, 660, 720] {
        b.app.resize(width, 520, 1);
        settle(&mut b);
        let name = b.centre(b.find(Kind::Text, "Editor")).1;
        let button = b.centre(b.find(Kind::Button, "Avslutt")).1;
        assert!(name.abs_diff(button) <= 6, "{width}: {name} {button}");
        for text in ["2,0 GB", "256 MB"] {
            assert!(said_so(&b, text), "{width}: {:?}", b.texts());
        }
    }
    assert!(
        said_so(&b, "1:02:03") && said_so(&b, "12:34"),
        "{:?}",
        b.texts()
    );
}

const NETT: &[u8] = include_bytes!("../../../apps/nett/nett.zel");
const FORSIDE: &str = "http://fjell.no/turer/index.html";

/// The browser with a small net of two pages and one that is not there.
fn nett() -> Bench {
    let machine = Machine::default();
    {
        let mut disk = machine.0.borrow_mut();
        let mut page = |url: &str, status, body: &str| {
            disk.pages.insert(url.into(), (status, body.into()));
        };
        page(
            FORSIDE,
            200,
            "<html><head><title>Turer</title><style>p { color: red }</style></head><body>\
             <h1>Bl&aring;b&aelig;rturen</h1><p>Opp &amp;\n  ned.</p><script>skjult()</script>\
             <a href=\"../kart/./topp.html?lag=1\">Kartet</a> <a href=\"?uke=2\">Uke 2</a> \
             <a href=\"/borte\">Borte</a></body></html>",
        );
        page(
            "http://fjell.no/kart/topp.html?lag=1",
            200,
            "<title>Kart</title><p>Toppen</p>",
        );
        page(
            "http://fjell.no/turer/index.html?uke=2",
            404,
            "<p>Ingen uke to.</p>",
        );
    }
    {
        let mut m = machine.clone();
        for folder in ["/home", "/home/Nettleser", "/home/Nettleser/data"] {
            m.make_folder(folder).unwrap();
        }
    }
    let mut app = App::load(NETT, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(880, 620, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 620,
        k: 1,
    };
    settle(&mut b);
    assert_eq!(b.app.stopped(), None);
    b
}

/// The browser closed and started again on the same machine.
fn started_again(b: Bench) -> Bench {
    let machine = b.machine.clone();
    drop(b);
    let mut app = App::load(NETT, "/home", Box::new(machine.clone())).expect("loads");
    app.resize(880, 620, 1);
    app.start();
    let mut b = Bench {
        app,
        machine,
        h: 620,
        k: 1,
    };
    settle(&mut b);
    b
}

fn visit(b: &mut Bench, address: &str) {
    let field = b.centre(b.first(Kind::Field));
    b.click_at(field);
    b.ctrl('a');
    b.write(address);
    b.key(Key::Enter);
    settle(b);
    assert_eq!(b.app.stopped(), None);
}

fn press(b: &mut Bench, text: &str) {
    b.click(text);
    settle(b);
    assert_eq!(b.app.stopped(), None);
}

/// How wide the web page at node `i` is laid out.
fn page_wide(b: &Bench, i: usize) -> i32 {
    let page = b.nodes()[i].page.as_ref().expect("a page");
    crate::paint::page_width(page, b.app.layout.rects[i], 1)
}

/// The words painted on the web page, or nothing when there is no page.
fn page_text(b: &Bench) -> String {
    let Some(i) = b.nodes().iter().position(|n| n.kind == Kind::Web) else {
        return String::new();
    };
    let width = page_wide(b, i);
    let laid = b.nodes()[i].page.as_ref().expect("a page").laid(width);
    let words = laid.paints.iter().filter_map(|p| match p {
        Paint::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    let all = words.collect::<Vec<_>>().join(" ");
    all.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The web page's place, and where in the window its link to `href` is.
fn link_at(b: &Bench, href: &str) -> (i32, i32) {
    let i = b.first(Kind::Web);
    let r = b.app.layout.rects[i];
    let page = b.nodes()[i].page.as_ref().expect("a page");
    let links = page.links(page_wide(b, i));
    let link = links.iter().find(|l| l.1 == href);
    let at = link.unwrap_or_else(|| panic!("no {href} in {links:?}")).0;
    (r.x + at.x + at.w / 2, r.y + at.y + at.h / 2)
}

fn follow(b: &mut Bench, href: &str) {
    let at = link_at(b, href);
    b.click_at(at);
    settle(b);
    assert_eq!(b.app.stopped(), None);
}

#[test]
fn the_browser_shows_a_page_with_its_title_and_none_of_its_code() {
    let mut b = nett();
    visit(&mut b, FORSIDE);
    assert!(
        remembered(&b, "sist").ends_with("\tTurer\n"),
        "its title is taken"
    );
    assert!(b.nodes()[b.first(Kind::Field)].hint.starts_with("usikker:"));
    let all = page_text(&b);
    assert!(all.contains("Blåbærturen Opp & ned."), "{all}");
    assert!(
        !all.contains("skjult") && !all.contains("color") && !all.contains('<'),
        "{all}"
    );
    // The page is drawn: white paper with ink on it, also when the system is dark.
    let r = b.app.layout.rects[b.first(Kind::Web)];
    let px = b.picture(dark());
    let at = |x: i32, y: i32| px[(y * W + x) as usize] & 0x00ff_ffff;
    let across = || (r.y..r.y + 120).flat_map(|y| (r.x..r.x + 300).map(move |x| (x, y)));
    let light = across().filter(|&(x, y)| at(x, y) & 0xf0f0f0 == 0xf0f0f0);
    let ink = across().filter(|&(x, y)| (at(x, y) & 0xff) < 0x60);
    assert!(light.count() > 20_000 && ink.count() > 100);
}

#[test]
fn links_lead_where_they_say_and_back_and_forth_again() {
    let mut b = nett();
    visit(&mut b, FORSIDE);
    follow(&mut b, "../kart/./topp.html?lag=1");
    assert!(page_text(&b).contains("Toppen"));
    assert!(remembered(&b, "sist").contains("\tKart\n"));
    assert_eq!(b.field_text(), "http://fjell.no/kart/topp.html?lag=1");
    press(&mut b, "tegn:tilbake");
    assert!(page_text(&b).contains("Blåbærturen"));
    press(&mut b, "tegn:frem");
    assert!(page_text(&b).contains("Toppen"));
    press(&mut b, "tegn:tilbake");
    follow(&mut b, "?uke=2");
    assert!(page_text(&b).contains("Ingen uke to."));
    b.shows("Tjeneren svarte 404.");
}

#[test]
fn a_page_that_does_not_come_is_said_and_takes_nothing_from_the_history() {
    let mut b = nett();
    visit(&mut b, FORSIDE);
    follow(&mut b, "/borte");
    b.shows("Fikk ikke hentet http://fjell.no/borte. Adressen kan være feil, nettet borte, sertifikatet ugyldig eller siden større enn 24 MB.");
    assert!(page_text(&b).contains("Blåbærturen"));
    follow(&mut b, "../kart/./topp.html?lag=1");
    // The page gone from can no longer be fetched, but it is still here.
    b.machine.0.borrow_mut().pages.remove(FORSIDE);
    press(&mut b, "tegn:tilbake");
    assert!(page_text(&b).contains("Blåbærturen"));
    press(&mut b, "tegn:frem");
    // Those furthest back are not, and are fetched again.
    let kart = "http://fjell.no/kart/topp.html?lag=1";
    for n in 0..5 {
        let page = (200, format!("<p>Side {n}</p>"));
        let address = format!("http://fjell.no/{n}");
        b.machine.0.borrow_mut().pages.insert(address.clone(), page);
        visit(&mut b, &address);
    }
    for _ in 0..5 {
        press(&mut b, "tegn:tilbake");
    }
    assert_eq!(b.field_text(), kart);
    press(&mut b, "tegn:tilbake");
    assert_eq!(b.field_text(), kart, "the page did not come");
    assert!(page_text(&b).contains("Toppen"));
    let again = (200, "<p>Tilbake igjen</p>".into());
    b.machine.0.borrow_mut().pages.insert(FORSIDE.into(), again);
    press(&mut b, "tegn:tilbake");
    assert!(page_text(&b).contains("Tilbake igjen"));
}

#[test]
fn a_long_page_scrolls_and_the_keyboard_goes_through_its_links() {
    let mut b = nett();
    let filler = "<p>rad</p>".repeat(80);
    let body = format!(
        "<p><a href='/a'>A</a></p>{filler}<p><a href='/b'>B</a></p><img alt='Et fjell' src=x.png>"
    );
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("http://fjell.no/lang".into(), (200, body));
    visit(&mut b, "http://fjell.no/lang");
    settle(&mut b);
    assert!(page_text(&b).contains("Et fjell"));
    let r = b.app.layout.rects[b.first(Kind::Web)];
    // Only the page: the rest of the window shows where the keyboard is.
    let paper = |b: &mut Bench| {
        let px = b.picture(dark());
        px[(r.y * W) as usize..((r.y + r.h) * W) as usize].to_vec()
    };
    let top = paper(&mut b);
    b.app.input(Input::Scroll {
        x: r.x + 40,
        y: r.y + 40,
        dy: 400,
    });
    assert!(paper(&mut b) != top, "the wheel moves the page");
    // A click on the page gives it the keyboard.
    b.click_at((r.x + r.w - 40, r.y + 40));
    b.key(Key::Home);
    assert!(paper(&mut b) == top, "Home goes to the top");
    b.key(Key::Tab);
    b.key(Key::Tab);
    b.key(Key::Enter);
    settle(&mut b);
    let asked = b.machine.0.borrow().fetches.last().cloned();
    assert_eq!(asked.as_deref(), Some("http://fjell.no/b"));
}

/// The browser showing `body` from an address of its own.
fn shown(body: &str) -> Bench {
    let mut b = nett();
    let page = (200, body.to_string());
    let address = "https://fjell.no/rot/side".to_string();
    b.machine.0.borrow_mut().pages.insert(address.clone(), page);
    visit(&mut b, &address);
    b
}

#[test]
fn untidy_pages_lose_no_words_and_no_links() {
    let many = |one: &str| (0..100).map(|n| format!("{one}{n}")).collect::<String>();
    for body in [
        format!("{}<p>SLUTT", many("<p>avsnitt ")),
        format!("<table>{}<tr><td>SLUTT", many("<tr><td>rad ")),
        format!("{}<p>SLUTT</p>", "<div>".repeat(70)),
        format!("{}<p>SLUTT", "<p>ord ord ord ord ord</p>".repeat(3000)),
        format!("<p>{}SLUTT</p>", "lang ".repeat(8000)),
        "<!--><p>SLUTT</p><!-- x -->".to_string(),
    ] {
        let b = shown(&body);
        let all = page_text(&b);
        assert!(all.contains("SLUTT"), "{}: …", &body[..60.min(body.len())]);
    }
    let mut b = shown("<a href=/b>en</a> <a href=HTTP://annet.no/x>to</a>");
    follow(&mut b, "/b");
    assert_eq!(
        b.machine.0.borrow().fetches.last().map(String::as_str),
        Some("https://fjell.no/b")
    );
}

#[test]
fn tables_preformatted_text_and_signs_are_readable() {
    let b = shown(
        "<table><tr><th>Navn<th>Pris</tr><tr><td>Kaffe<td>30</table>\
         <pre>a  b\n  c</pre><p>5 &times; 5 &rarr; &euro; &copy 2026</p>\
         <template>skjult1</template><div hidden>skjult2</div>\
         <svg><title>feil tittel</title></svg>",
    );
    let i = b.first(Kind::Web);
    let width = page_wide(&b, i);
    let laid = b.nodes()[i].page.as_ref().expect("a page").laid(width);
    let lines: Vec<(&str, i32)> = laid
        .paints
        .iter()
        .filter_map(|p| match p {
            Paint::Text { text, baseline, .. } => Some((text.as_str(), *baseline)),
            _ => None,
        })
        .collect();
    let all = page_text(&b);
    assert!(all.contains("Navn Pris Kaffe 30"), "{all}");
    // What is in one column begins in one place, and the next column after it.
    let left = |t: &str| {
        laid.paints.iter().find_map(|p| match p {
            Paint::Text { text, x, .. } if text.trim() == t => Some(*x),
            _ => None,
        })
    };
    assert_eq!(left("Navn"), left("Kaffe"));
    assert_eq!(left("Pris"), left("30"));
    assert!(left("Pris") > left("Navn"));
    assert!(all.contains("5 × 5 → € © 2026"), "{all}");
    assert!(!all.contains("skjult") && !all.contains("feil"), "{all}");
    let line_of = |t: &str| lines.iter().find(|l| l.0.trim() == t).map(|l| l.1);
    let two = lines.iter().find(|l| l.0.contains("a  b")).map(|l| l.1);
    assert!(two.is_some() && line_of("c") > two, "{lines:?}");
    assert!(!b.texts().iter().any(|t| t == "feil tittel"));
}

#[test]
fn links_that_lead_nowhere_here_say_so_and_names_on_the_page_are_found() {
    let filler = "<p>rad</p>".repeat(80);
    let mut b = shown(&format!(
        "<base href='/annen/'><a href='#ned'>ned</a> <a href='mailto:a@b.no'>post</a> \
         <a href='javascript:x()'>skript</a> <a href='neste'><img src=l.png></a>{filler}\
         <h2 id=ned>Her nede</h2>{filler}"
    ));
    assert!(
        page_text(&b).contains("bilde"),
        "a picture link can be clicked"
    );
    follow(&mut b, "mailto:a@b.no");
    b.shows("ZELQA kan ikke åpne denne slags lenke ennå: mailto:a@b.no");
    follow(&mut b, "javascript:x()");
    b.shows("Lenken gjør noe med skript som siden ikke har.");
    let before = b.picture(dark());
    let asked = b.machine.0.borrow().fetches.len();
    follow(&mut b, "#ned");
    assert!(b.picture(dark()) != before, "the page moved to the name");
    assert_eq!(b.machine.0.borrow().fetches.len(), asked);
    let b2 = &mut shown("<base href='/annen/'><a href='neste'>n</a>");
    follow(b2, "neste");
    assert_eq!(
        b2.machine.0.borrow().fetches.last().map(String::as_str),
        Some("https://fjell.no/annen/neste")
    );
}

#[test]
fn a_page_that_is_only_script_says_why_it_is_empty() {
    let b = shown("<body><div id=app></div><script src=a.js></script></body>");
    assert!(page_text(&b).contains("skriptene på den viste ingenting"));
    assert!(b.nodes()[b.first(Kind::Field)].hint.starts_with("lås:"));
}

/// The addresses the links of the shown page lead to.
fn hrefs(b: &Bench) -> Vec<String> {
    let i = b.first(Kind::Web);
    let page = b.nodes()[i].page.as_ref().expect("a page");
    let width = page_wide(b, i);
    page.links(width).into_iter().map(|l| l.1).collect()
}

#[test]
fn links_around_boxes_in_preformatted_text_and_deep_down_are_links() {
    let deep = format!(
        "{}<a href=/dyp>dyp</a><span hidden>H1</span><p style=display:none>H2</p>",
        "<div>".repeat(60)
    );
    let mut b = shown(&format!(
        "<style>nav a {{ display: block }}</style><nav><a href=/meny>Meny</a></nav>\
         <a href=/kort><div><div>Kort</div></div></a><a href=/sak><h3>Sak</h3></a>\
         <pre>\n<a href=a.txt>a.txt</a>  5  kB\nneste</pre>{deep}"
    ));
    assert_eq!(hrefs(&b), ["/meny", "/kort", "/sak", "a.txt", "/dyp"]);
    let all = page_text(&b);
    assert!(
        all.contains("dyp") && !all.contains("H1") && !all.contains("H2"),
        "{all}"
    );
    follow(&mut b, "/kort");
    assert_eq!(
        b.machine.0.borrow().fetches.last().map(String::as_str),
        Some("https://fjell.no/kort")
    );
}

/// The place of the words `text` on the page, and their colour.
fn place_of(b: &Bench, text: &str) -> Option<(i32, i32, Color)> {
    let i = b.first(Kind::Web);
    let width = page_wide(b, i);
    let laid = b.nodes()[i].page.as_ref().expect("a page").laid(width);
    laid.paints.iter().find_map(|p| match p {
        Paint::Text {
            text: t,
            x,
            baseline,
            color,
            ..
        } if t.trim() == text => Some((*x, *baseline, *color)),
        _ => None,
    })
}

#[test]
fn style_sheets_in_files_of_their_own_are_fetched_and_put_on() {
    let mut b = nett();
    let put = |b: &Bench, url: &str, text: &str| {
        let page = (200, text.to_string());
        b.machine.0.borrow_mut().pages.insert(url.into(), page);
    };
    put(
        &b,
        "https://fjell.no/rot/side",
        "<link rel=stylesheet href='/stil.css'><link rel=stylesheet href=borte.css>\
         <link rel=stylesheet media=print href=papir.css><link rel=icon href=i.png>\
         <style>i { color: #0000fe }</style><p>en</p><p>to</p><i>tre</i>",
    );
    put(
        &b,
        "https://fjell.no/stil.css",
        "@import 'felles.css'; body { display: flex } p { color: #fe0000 }",
    );
    // What is named by another sheet counts less than that sheet.
    put(
        &b,
        "https://fjell.no/felles.css",
        "p { color: #00fe00; font-weight: bold } i { color: #00fe00 }",
    );
    visit(&mut b, "https://fjell.no/rot/side");
    let (en, to) = (place_of(&b, "en"), place_of(&b, "to"));
    let (en, to) = (en.expect("a word"), to.expect("a word"));
    assert!(en.1 == to.1 && en.0 < to.0, "side by side: {en:?} {to:?}");
    assert_eq!(en.2, Color::rgb(0xfe, 0, 0));
    assert_eq!(
        place_of(&b, "tre").map(|p| p.2),
        Some(Color::rgb(0, 0, 0xfe))
    );
    let asked = b.machine.0.borrow().fetches.clone();
    let has = |url: &str| asked.iter().any(|a| a == url);
    assert!(has("https://fjell.no/rot/borte.css") && has("https://fjell.no/felles.css"));
    assert!(
        !asked
            .iter()
            .any(|a| a.contains("papir") || a.contains("i.png"))
    );
}

#[test]
fn a_page_does_not_wait_for_its_style_for_ever() {
    let mut b = nett();
    let page = "<link rel=stylesheet href='/treg.css'><p>innhold</p>";
    let url = "https://fjell.no/rot/side";
    let page = (200, page.to_string());
    b.machine.0.borrow_mut().pages.insert(url.into(), page);
    b.machine.0.borrow_mut().slow = "https://fjell.no/treg.css".into();
    visit(&mut b, url);
    assert_eq!(page_text(&b), "", "it would jump when the style came");
    b.wait(5000);
    assert_eq!(page_text(&b), "innhold");
    // It is put on when it comes after all.
    let sheet = (200, "p { color: #fe0000 }".to_string());
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("https://fjell.no/treg.css".into(), sheet);
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    assert_eq!(
        place_of(&b, "innhold").map(|p| p.2),
        Some(Color::rgb(0xfe, 0, 0))
    );
}

#[test]
fn the_letters_a_page_brings_along_are_fetched_when_its_words_need_them() {
    let mut b = nett();
    let put = |b: &Bench, url: &str, text: &str| {
        let page = (200, text.to_string());
        b.machine.0.borrow_mut().pages.insert(url.into(), page);
    };
    let page = "<link rel=stylesheet href='/css/stil.css'><p>AAAAAAAAAA</p>";
    put(&b, "https://fjell.no/rot/side", page);
    let css = "@font-face { font-family: Min; src: url(../f/min.woff2) format('woff2'); font-weight: 100 900 }\
               @font-face { font-family: Min; src: url(../f/annen.woff2); unicode-range: U+4?? }\
               p { font: 900 100px Min, sans-serif; margin: 0 }";
    put(&b, "https://fjell.no/css/stil.css", css);
    put(&b, "https://fjell.no/f/min.woff2", "skrift");
    let wide = |b: &Bench| {
        let i = b.first(Kind::Web);
        let laid = b.nodes()[i]
            .page
            .as_ref()
            .expect("a page")
            .laid(page_wide(b, i));
        let each = laid.paints.iter().filter_map(|p| match p {
            Paint::Text { width, text, .. } if text.contains('A') => Some(*width),
            _ => None,
        });
        each.sum::<i32>()
    };
    b.machine.0.borrow_mut().slow = "https://fjell.no/f/min.woff2".into();
    visit(&mut b, "https://fjell.no/rot/side");
    // Until they come the words are seen in the system's letters.
    assert!(
        page_text(&b).contains("AAAA") && wide(&b) < 850,
        "{}",
        wide(&b)
    );
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    // At its heaviest an `A` is 0.9 of its size wide.
    assert_eq!(wide(&b), 900);
    let asked = b.machine.0.borrow().fetches.clone();
    assert!(!asked.iter().any(|u| u.contains("annen")), "{asked:?}");
}

#[test]
fn a_page_goes_to_the_edge_unless_there_is_a_scroll_bar_beside_it() {
    let web = |b: &Bench| b.first(Kind::Web);
    let b = shown("<p>kort</p>");
    let whole = b.app.layout.rects[web(&b)].w;
    assert_eq!(page_wide(&b, web(&b)), whole);
    let b = shown(&"<p>rad</p>".repeat(80));
    assert_eq!(page_wide(&b, web(&b)), whole - crate::paint::BAR_W);
}

#[test]
fn fields_are_drawn_and_hidden_ones_are_not() {
    let b = shown(
        "<input type=hidden name=a value=b><input type=password><select><option>Valg</select>\
         <button>Trykk</button><p>5 &hearts; &szlig;</p>",
    );
    let all = page_text(&b);
    assert!(!all.contains("ikke brukes"), "{all}");
    assert!(all.contains("Trykk") && all.contains("5 ♥ ß") && all.contains("Valg"));
    let only_hidden = shown("<input type=hidden><p>tekst</p>");
    assert_eq!(page_text(&only_hidden), "tekst");
}

#[test]
fn loading_the_same_page_again_keeps_its_title_and_a_name_is_gone_to() {
    let mut b = shown("<title>Tittelen</title><p>tekst</p>");
    press(&mut b, "tegn:oppdater");
    assert!(remembered(&b, "sist").contains("\tTittelen\n"));
    let filler = "<p>rad</p>".repeat(80);
    let long = format!("{filler}<h2 id=ned>Her nede</h2>{filler}");
    let address = "https://fjell.no/lang".to_string();
    b.machine.0.borrow_mut().pages.insert(address, (200, long));
    visit(&mut b, "https://fjell.no/lang");
    let top = b.picture(dark());
    let address = "https://fjell.no/lang#ned".to_string();
    let page = b.machine.0.borrow().pages["https://fjell.no/lang"].clone();
    b.machine.0.borrow_mut().pages.insert(address, page);
    visit(&mut b, "https://fjell.no/lang#ned");
    assert!(b.picture(dark()) != top, "the page opened at the name");
}

#[test]
fn a_dark_page_is_dark_to_its_edges_and_a_very_long_word_is_quick() {
    let mut b = shown("<style>body { background: #111111; color: #eeeeee }</style><p>mørk</p>");
    let r = b.app.layout.rects[b.first(Kind::Web)];
    let px = b.picture(dark());
    let corner = px[((r.y + 2) * W + r.x + 2) as usize] & 0x00ff_ffff;
    assert_eq!(corner, 0x0011_1111);
    let b = shown(&format!("<p>{}SLUTT</p>", "x".repeat(200_000)));
    assert!(page_text(&b).contains('x'));
}

#[test]
fn every_kind_of_box_has_a_line_of_its_own_and_lists_have_numbers() {
    let b = shown(
        "<head><title>T</title><h5>fem</h5><dl><dt>HTML<dd>språk</dl><hr><aside>Les</aside>\
         <ol><li>en<li>to</ol><ul style=list-style:none><li>meny</ul>\
         <table><caption>Priser</caption><tr><td><p>x</p></td><td><div>y</div></td></tr></table>\
         <p>a &frasl; b &#150; c</p>",
    );
    let i = b.first(Kind::Web);
    let width = page_wide(&b, i);
    let laid = b.nodes()[i].page.as_ref().expect("a page").laid(width);
    let mut lines: Vec<(i32, String)> = Vec::new();
    for paint in &laid.paints {
        if let Paint::Text { text, baseline, .. } = paint {
            match lines.iter_mut().find(|l| l.0.abs_diff(*baseline) < 6) {
                Some(line) => line.1 = format!("{} {}", line.1, text.trim()),
                None => lines.push((*baseline, text.trim().to_string())),
            }
        }
    }
    let lines: Vec<String> = lines
        .iter()
        .map(|l| l.1.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        lines,
        [
            "fem",
            "HTML",
            "språk",
            "Les",
            "1. en",
            "2. to",
            "meny",
            "Priser",
            "x y",
            "a ⁄ b – c"
        ]
    );
    let dots = laid
        .paints
        .iter()
        .filter(|p| matches!(p, Paint::Bullet { .. }));
    assert_eq!(dots.count(), 0);
}

#[test]
fn text_is_never_the_colour_of_its_paper_and_old_letters_are_read() {
    let mut b = shown("<style>html{background:#000000} body{color:#eeeeee}</style><p>les</p>");
    let r = b.app.layout.rects[b.first(Kind::Web)];
    let px = b.picture(dark());
    assert_eq!(px[((r.y + 2) * W + r.x + 2) as usize] & 0x00ff_ffff, 0);
    let answer = |kind: &str, body: &[u8]| {
        let answer = WebAnswer {
            status: 200,
            url: String::new(),
            headers: Vec::from([("content-type".to_string(), kind.to_string())]),
            body: body.to_vec(),
        };
        answer.text()
    };
    assert_eq!(answer("text/html", b"bl\xe5 \x96"), "blå –");
    assert_eq!(answer("text/html", "blå".as_bytes()), "blå");
    let meta = b"<meta charset=iso-8859-1>\xc3\xa5";
    assert!(answer("text/html", meta).ends_with("Ã¥"));
}

#[test]
fn hostile_sizes_neither_stop_the_app_nor_fill_the_window_with_a_title() {
    let boxes = "<div>".to_string() + &"x</div><div>".repeat(4000);
    let title = "lang tittel ".repeat(50);
    let mut b = shown(&format!(
        "<title>{title}</title><style>div{{margin:4096px 0}} p{{font-size:999999999em}}</style>\
         <p>stor</p>{boxes}"
    ));
    let r = b.app.layout.rects[b.first(Kind::Web)];
    b.click_at((r.x + 40, r.y + 40));
    b.key(Key::End);
    b.picture(dark());
    let bar = (r.x + r.w - 6, r.y + r.h / 2);
    b.pointer(PointerKind::Down, bar);
    b.pointer(PointerKind::Move, (bar.0, r.y + 4));
    b.pointer(PointerKind::Up, (bar.0, r.y + 4));
    b.picture(dark());
    assert_eq!(b.app.stopped(), None);
    let title = remembered(&b, "sist");
    assert!(title.lines().all(|l| l.chars().count() <= 110), "{title}");
}

#[test]
fn norwegian_letters_in_a_style_do_no_harm() {
    let b = shown(
        "<style>.rød{color:red} p{font-family: Blåbær, serif} a /* hør */ {color:green}</style>\
         <p class=rød>hei på deg</p>",
    );
    assert_eq!(page_text(&b), "hei på deg");
}

#[test]
fn a_long_line_of_plain_text_is_broken_between_words() {
    let line = "lesestoff utenfor ".repeat(20);
    let b = shown(&format!("<pre>    {line}\nkort  linje</pre>"));
    let all = page_text(&b);
    assert_eq!(all.matches("lesestoff").count(), 20, "{all}");
    assert_eq!(all.matches("utenfor").count(), 20, "{all}");
}

#[test]
fn a_page_that_only_sends_on_gives_a_link_and_a_picture_file_is_refused() {
    let mut b = shown("<meta http-equiv=Refresh content=\"0; URL='/nytt'\">");
    assert!(page_text(&b).contains("sender deg videre"));
    follow(&mut b, "/nytt");
    let asked = b.machine.0.borrow().fetches.last().cloned();
    assert_eq!(asked.as_deref(), Some("https://fjell.no/nytt"));
    let mut b = nett();
    visit(&mut b, FORSIDE);
    b.machine.0.borrow_mut().kind = "image/png".into();
    visit(&mut b, "http://fjell.no/kart/topp.html?lag=1");
    b.shows("ZELQA kan ikke vise denne filtypen ennå: image/png");
    assert!(
        page_text(&b).contains("Blåbærturen"),
        "the page before stays"
    );
}

/// What the browser has written of `name`, or nothing.
fn remembered(b: &Bench, name: &str) -> String {
    let disk = b.machine.0.borrow();
    let data = disk.files.get(&format!("/home/Nettleser/data/{name}"));
    data.map_or_else(String::new, |d| String::from_utf8_lossy(d).into_owned())
}

#[test]
fn the_start_page_has_shortcuts_and_remembers_what_was_visited() {
    let mut b = nett();
    b.shows("Surfy");
    b.shows("Søketreffene kommer fra DuckDuckGo");
    assert!(page_text(&b).is_empty(), "no page is shown at the start");
    for name in ["Konfidensiell", "NRK", "VG", "Wikipedia"] {
        b.find(Kind::Button, &format!("side:{name}"));
    }
    visit(&mut b, FORSIDE);
    assert_eq!(remembered(&b, "sist"), format!("{FORSIDE}\tTurer\n"));
    press(&mut b, "tegn:stjerne");
    assert!(remembered(&b, "merker").ends_with(&format!("{FORSIDE}\tTurer\n")));
    press(&mut b, "tegn:hjem");
    b.shows("Nylig besøkt");
    b.find(Kind::Button, "rad:Turer\tfjell.no");
    b.find(Kind::Button, "side:Turer");
    // Back from the start page is the page left.
    press(&mut b, "tegn:tilbake");
    assert!(page_text(&b).contains("Blåbærturen"));
    press(&mut b, "tegn:stjerne-full");
    assert!(!remembered(&b, "merker").contains(FORSIDE));
    press(&mut b, "tegn:hjem");
    press(&mut b, "Tøm");
    assert_eq!(remembered(&b, "sist"), "");
    // A browser started again reads what was kept.
    b.machine.0.borrow_mut().files.insert(
        "/home/Nettleser/data/merker".into(),
        b"https://eget.no\tMitt eget\n".to_vec(),
    );
    let mut app = App::load(NETT, "/home", Box::new(b.machine.clone())).expect("loads");
    app.resize(880, 620, 1);
    app.start();
    let mut again = Bench {
        app,
        machine: b.machine.clone(),
        h: 620,
        k: 1,
    };
    settle(&mut again);
    again.find(Kind::Button, "side:Mitt eget");
    assert!(!buttons(&again).iter().any(|n| n == "side:VG"));
}

#[test]
fn what_is_no_address_is_searched_for_and_a_name_becomes_one() {
    let mut b = nett();
    let asked = |b: &Bench| b.machine.0.borrow().fetches.last().cloned();
    visit(&mut b, "fjell.no");
    assert_eq!(asked(&b).as_deref(), Some("https://fjell.no"));
    visit(&mut b, "blåbær & fløte");
    assert_eq!(
        asked(&b).as_deref(),
        Some("https://html.duckduckgo.com/html/?q=blåbær+%26+fløte")
    );
}

#[test]
fn a_large_text_file_and_an_address_inside_an_address_are_no_trouble() {
    let mut b = nett();
    let text = "<a>1</a> & <b>\n".repeat(60_000);
    let address = "http://fjell.no/stor.xml".to_string();
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert(address.clone(), (200, text));
    b.machine.0.borrow_mut().kind = "application/xml".into();
    visit(&mut b, &address);
    assert!(
        page_text(&b).starts_with("<a>1</a> & <b>"),
        "as it is written"
    );
    let mut b = shown("<a href='/inn?next=https://annet.no/x'>inn</a>");
    follow(&mut b, "/inn?next=https://annet.no/x");
    let asked = b.machine.0.borrow().fetches.last().cloned();
    let expected = "https://fjell.no/inn?next=https://annet.no/x";
    assert_eq!(asked.as_deref(), Some(expected));
    let b = shown(&"<p>a</p>".repeat(5000));
    assert!(!page_text(&b).contains("lengre enn"), "nothing was cut");
}

/// The words of the page as they stand, with no space but what is drawn.
fn drawn_text(b: &Bench) -> String {
    let i = b.first(Kind::Web);
    let width = page_wide(b, i);
    let laid = b.nodes()[i].page.as_ref().expect("a page").laid(width);
    let words = laid.paints.iter().filter_map(|p| match p {
        Paint::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    words.collect()
}

#[test]
fn spaces_between_links_and_words_of_different_kinds_stay() {
    let b = shown("<p><a href=/a>lenke 0</a> <a href=/b>lenke 1</a>\n<b>Ett</b> <i>to</i></p>");
    assert_eq!(drawn_text(&b), "lenke 0 lenke 1 Ett to");
}

#[test]
fn the_sign_in_the_field_is_only_for_the_page_it_is_about() {
    let mut b = shown("<p>x</p>");
    let hint = |b: &Bench| b.nodes()[b.first(Kind::Field)].hint.clone();
    assert!(hint(&b).starts_with("lås:"));
    visit(&mut b, "http://fjell.no/finnes-ikke");
    assert!(!hint(&b).starts_with("lås:"), "{}", hint(&b));
}

#[test]
fn writing_on_the_start_page_goes_to_the_search_field_and_the_keys_of_a_browser_work() {
    let mut b = nett();
    b.write("fjell.no");
    b.key(Key::Enter);
    settle(&mut b);
    let asked = |b: &Bench| b.machine.0.borrow().fetches.last().cloned();
    assert_eq!(asked(&b).as_deref(), Some("https://fjell.no"));
    visit(&mut b, FORSIDE);
    visit(&mut b, "http://fjell.no/kart/topp.html?lag=1");
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    b.app.input(Input::Key(Key::Left, alt));
    settle(&mut b);
    assert_eq!(b.field_text(), FORSIDE);
    let before = b.machine.0.borrow().fetches.len();
    b.ctrl('r');
    settle(&mut b);
    assert_eq!(b.machine.0.borrow().fetches.len(), before + 1);
    b.ctrl('l');
    b.write("fjell.no/ny");
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(asked(&b).as_deref(), Some("https://fjell.no/ny"));
}

#[test]
fn a_shortcut_can_be_taken_away_without_going_there() {
    let mut b = nett();
    press(&mut b, "Rediger snarveier");
    press(&mut b, "side:×VG");
    assert!(!remembered(&b, "merker").contains("vg.no"));
    assert!(remembered(&b, "merker").contains("nrk.no"));
    assert!(b.machine.0.borrow().fetches.is_empty());
    press(&mut b, "Ferdig");
    b.find(Kind::Button, "side:NRK");
}

#[test]
fn after_going_to_a_page_the_keyboard_is_the_pages() {
    let mut b = nett();
    let long = format!("<p>topp</p>{}", "<p>rad</p>".repeat(100));
    let address = "https://fjell.no/lang".to_string();
    b.machine.0.borrow_mut().pages.insert(address, (200, long));
    // From the start page, written and sent with the keyboard alone.
    b.write("fjell.no/lang");
    b.key(Key::Enter);
    settle(&mut b);
    let asked = b.machine.0.borrow().fetches.len();
    let paper = |b: &mut Bench| {
        let r = b.app.layout.rects[b.first(Kind::Web)];
        let px = b.picture(dark());
        px[(r.y * W) as usize..((r.y + r.h) * W) as usize].to_vec()
    };
    let top = paper(&mut b);
    b.key(Key::PageDown);
    assert!(paper(&mut b) != top, "the page is scrolled at once");
    // A space scrolls too, and changes no address.
    b.key(Key::Char(' '));
    assert_eq!(b.field_text(), "https://fjell.no/lang");
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(b.machine.0.borrow().fetches.len(), asked);
}

#[test]
fn a_click_in_the_address_marks_it_so_that_writing_replaces_it() {
    let mut b = shown("<p>x</p>");
    let field = b.centre(b.first(Kind::Field));
    b.click_at(field);
    b.write("vg.no");
    b.key(Key::Enter);
    settle(&mut b);
    let asked = b.machine.0.borrow().fetches.last().cloned();
    assert_eq!(asked.as_deref(), Some("https://vg.no"));
}

#[test]
fn keys_scroll_after_a_button_and_a_very_large_page_is_shown() {
    let filler = "<div><a href=/x>lenke</a> <b>ord</b> og mer tekst her</div>\n".repeat(60_000);
    assert!(filler.len() > 3_000_000);
    let mut b = shown(&format!("<p>TOPP</p>{filler}"));
    let mut ticks = 0;
    // The page is read into the app a piece at a time.
    while !page_text(&b).starts_with("TOPP") && ticks < 20_000 {
        b.wait(5);
        ticks += 1;
    }
    assert!(page_text(&b).starts_with("TOPP"));
    let paper = |b: &mut Bench| {
        let r = b.app.layout.rects[b.first(Kind::Web)];
        let px = b.picture(dark());
        px[(r.y * W) as usize..((r.y + r.h) * W) as usize].to_vec()
    };
    press(&mut b, "tegn:oppdater");
    let top = paper(&mut b);
    b.key(Key::PageDown);
    assert!(paper(&mut b) != top, "after a button the keys still scroll");
    b.key(Key::Home);
    assert!(paper(&mut b) == top);
}

#[test]
fn a_shortcut_called_surfy_is_where_searches_go() {
    let mut b = nett();
    let address = "http://min.server:8088/".to_string();
    let page = (200, "<title>Surfy</title><h1>Surfy</h1>".to_string());
    b.machine.0.borrow_mut().pages.insert(address.clone(), page);
    visit(&mut b, &address);
    press(&mut b, "tegn:stjerne");
    press(&mut b, "tegn:hjem");
    b.shows("Søketreffene kommer fra din egen Surfy");
    b.write("to ord");
    b.key(Key::Enter);
    settle(&mut b);
    let asked = b.machine.0.borrow().fetches.last().cloned();
    assert_eq!(asked.as_deref(), Some("http://min.server:8088/?q=to+ord"));
}

#[test]
fn the_shipped_browser_is_built_from_its_source() {
    let source = include_bytes!("../../../apps/nett/nett.varde");
    let lock = include_str!("../../../apps/nett/varde.lock");
    let hash = source.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let line = format!("source_fingerprint = \"fnv1a64:{hash:016x}\"");
    assert!(lock.contains(&line), "build the app again: {line}");
}

#[test]
fn back_and_forward_return_to_the_place_one_had_read_to() {
    let mut b = nett();
    let filler = "<p>rad</p>".repeat(80);
    let long = format!("{filler}<p><a href='/annen'>Videre</a></p>");
    let other = format!("<p><a href='/lang'>Igjen</a></p>{filler}");
    for (url, body) in [
        ("http://fjell.no/lang", long),
        ("http://fjell.no/annen", other),
    ] {
        b.machine
            .0
            .borrow_mut()
            .pages
            .insert(url.into(), (200, body));
    }
    visit(&mut b, "http://fjell.no/lang");
    let gone = |b: &Bench| {
        let id = b.nodes()[b.first(Kind::Web)].id;
        b.app.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1)
    };
    b.key(Key::End);
    let foot = gone(&b);
    assert!(foot > 500, "{foot}");
    let (x, y) = link_at(&b, "/annen");
    b.click_at((x, y - foot));
    settle(&mut b);
    assert_eq!(gone(&b), 0, "a new page is read from its top");
    press(&mut b, "tegn:tilbake");
    assert_eq!(gone(&b), foot);
    press(&mut b, "tegn:frem");
    assert_eq!(gone(&b), 0);
    b.key(Key::PageDown);
    let down = gone(&b);
    assert!(down > 0);
    press(&mut b, "tegn:tilbake");
    press(&mut b, "tegn:frem");
    assert_eq!(gone(&b), down);
    // Followed by a link, the same page starts at the top again.
    b.key(Key::Home);
    follow(&mut b, "/lang");
    assert_eq!(gone(&b), 0);
}

#[test]
fn high_contrast_draws_an_edge_around_buttons_and_the_chosen_line() {
    let mut b = filer();
    settle(&mut b);
    b.click("notat.txt");
    settle(&mut b);
    for (look, on) in [
        (Appearance::Dark, Appearance::DarkContrast),
        (Appearance::Light, Appearance::LightContrast),
    ] {
        for name in ["Ny mappe", "Slett"] {
            let r = b.app.layout.rects[b.find(Kind::Button, name)];
            // How far the strongest dot along the top edge stands out from the middle
            // of the space just above it.
            let mut stands = |p: Appearance| {
                // Drawn on the window's own colour, as the app's process does it.
                let p = p.palette();
                let mut px = vec![0u32; (W * b.h) as usize];
                let mut c = Canvas::new(&mut px, W as u32, b.h as u32).expect("a canvas");
                c.fill(p.surface);
                b.app.draw(&mut c, p);
                let at = |x: i32, y: i32| luminance(px[(y * W + x) as usize]);
                let above = at(r.x + r.w / 2, r.y - 2);
                let ratio = |a: f64| (a.max(above) + 0.05) / (a.min(above) + 0.05);
                ratio(at(r.x + r.w / 2, r.y))
            };
            assert!(stands(on) >= 3.0, "{name} {on:?}: {}", stands(on));
            assert!(stands(look) < 3.0, "{name} {look:?}: {}", stands(look));
        }
        // The chosen line has an edge in the signal colour.
        let line = b.app.layout.rects[b.find(Kind::Button, "notat.txt")];
        let p = on.palette();
        let px = high_picture(&mut b, p);
        let signal =
            u32::from(p.signal.r) << 16 | u32::from(p.signal.g) << 8 | u32::from(p.signal.b);
        let top = |y: i32| px[(y * W + line.x + line.w / 2) as usize] & 0x00ff_ffff;
        assert!((line.y..line.y + 3).any(|y| top(y) == signal), "{on:?}");
    }
}

/// WCAG relative luminance of a pixel.
fn luminance(pixel: u32) -> f64 {
    let part = |shift: u32| {
        let s = f64::from((pixel >> shift) & 0xff) / 255.0;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
}

/// The window's picture in the colours of `p`, on its own surface.
fn high_picture(b: &mut Bench, p: &Palette) -> Vec<u32> {
    let mut px = vec![0u32; (W * b.h) as usize];
    let mut c = Canvas::new(&mut px, W as u32, b.h as u32).expect("a canvas");
    c.fill(p.surface);
    b.app.draw(&mut c, p);
    px
}

#[test]
fn in_high_contrast_a_button_that_cannot_be_used_has_a_broken_edge() {
    let mut b = filer();
    settle(&mut b);
    let px = high_picture(&mut b, Appearance::DarkContrast.palette());
    // How many dots of its top edge are drawn, of those away from the corners.
    let drawn = |name: &str| {
        let r = b.app.layout.rects[b.find(Kind::Button, name)];
        let lit = |x: &i32| luminance(px[(r.y * W + x) as usize]) > 0.2;
        (
            (r.x + 12..r.x + r.w - 12).filter(lit).count(),
            (r.w - 24) as usize,
        )
    };
    assert!(b.nodes()[b.find(Kind::Button, "Slett")].is_off());
    let (off, all) = drawn("Slett");
    assert!(off * 4 > all && off * 4 < all * 3, "{off} of {all}");
    let (on, all) = drawn("Ny mappe");
    assert_eq!(on, all);
}

#[test]
fn in_high_contrast_icon_buttons_and_slider_tracks_have_edges() {
    let p = Appearance::DarkContrast.palette();
    let bright = |px: &[u32], x: i32, y: i32| luminance(px[(y * W + x) as usize]) > 0.2;
    // The working button has a whole edge, the dead one a broken edge.
    let mut b = nett();
    visit(&mut b, FORSIDE);
    let px = high_picture(&mut b, p);
    for (name, whole) in [("tegn:oppdater", true), ("tegn:frem", false)] {
        let r = b.app.layout.rects[b.find(Kind::Button, name)];
        assert_eq!(!b.nodes()[b.find(Kind::Button, name)].is_off(), whole);
        let middle = r.x + r.w / 2;
        let lit = (middle - 4..middle + 4).filter(|&x| bright(&px, x, r.y));
        assert_eq!(lit.count() == 8, whole, "{name}");
    }
    // The part of a slider not yet reached can be seen.
    let mut b = Bench::open(BRETT, 900, 1);
    let px = high_picture(&mut b, p);
    let r = b.app.layout.rects[b.first(Kind::Slider)];
    let top = r.y + r.h / 2 - 3;
    assert!(bright(&px, r.x + r.w - 20, top), "{r:?}");
}

#[test]
fn settings_shows_what_the_wifi_driver_has_read() {
    let mut b = settings_app();
    b.click("Wi-Fi");
    settle(&mut b);
    b.shows("Ikke støttet ennå");
    for (name, value) in [
        ("wifi", "1"),
        ("wifi-utgave", "4588608"),
        ("wifi-radio", "2882343476"),
    ] {
        let mut disk = b.machine.0.borrow_mut();
        disk.settings.push((name.into(), value.into()));
    }
    b.app.refresh();
    settle(&mut b);
    b.shows("Kortet er funnet og vekket (Intel 8086:7740).");
    b.shows("Utgave 00460440  ·  radio abcd1234");
    assert!(!b.texts().iter().any(|t| t == "Ikke støttet ennå"));
    for (state, words) in [
        ("6", "Trådløst nett"),
        (
            "7",
            "Wi-Fi-kortet startet ikke. Nett over Wi-Fi virker ikke ennå.",
        ),
    ] {
        for setting in &mut b.machine.0.borrow_mut().settings {
            if setting.0 == "wifi" {
                setting.1 = state.into();
            }
        }
        b.app.refresh();
        settle(&mut b);
        b.shows(words);
        if state == "6" {
            b.shows("Av");
            // Turned on with its switch: it is asked for, and it looks.
            let at = switches(&b)[0];
            b.click_at(at);
            settle(&mut b);
            let last = asked(&b).pop().unwrap();
            assert_eq!(last, ("wifi-på".into(), "1".into()));
            b.shows("Leter etter nettverk …");
            let list = "48\t3\t100\tBlåbær 5G\n83\t0\t6\tGjest\ntull\nx\t1\t2\t3\n";
            let mut disk = b.machine.0.borrow_mut();
            disk.settings.push(("nettverk".into(), list.into()));
            drop(disk);
            b.app.refresh();
            settle(&mut b);
            for words in [
                "Blåbær 5G",
                "WPA2  ·  5 GHz",
                "Fant 2 nettverk",
                "Gjest",
                "Åpent  ·  2,4 GHz",
            ] {
                b.shows(words);
            }
            // The locked one alone has a lock, and what is no network is not shown.
            let nodes = b.nodes();
            let locks = nodes
                .iter()
                .filter(|n| n.kind == Kind::Icon && n.text == "svak:lås");
            assert_eq!(locks.count(), 1);
            let signals = nodes.iter().filter(|n| n.text.starts_with("signal:"));
            let signals: Vec<&str> = signals.map(|n| n.text.as_str()).collect();
            assert_eq!(signals, ["signal:4", "signal:1"]);
            assert!(!b.texts().iter().any(|t| t == "tull" || t == "3"));
            // The locked one asks for its password, hands both over and keeps neither.
            let before = asked(&b).len();
            b.click("Koble til");
            settle(&mut b);
            let at = b.nodes().iter().position(|n| n.is_secret()).unwrap();
            let at = b.centre(at);
            b.click_at(at);
            for c in "hemmelig1".chars() {
                b.key(Key::Char(c));
            }
            b.key(Key::Enter);
            settle(&mut b);
            let pair = |a: &str, b: &str| (String::from(a), String::from(b));
            assert_eq!(
                asked(&b)[before..],
                [
                    pair("nett.navn", "Blåbær 5G"),
                    pair("nett.passord", "hemmelig1"),
                    pair("koble til nett", "1")
                ]
            );
            assert!(!b.nodes().iter().any(|n| n.is_secret()));
            for (standing, words) in [
                ("1\nBlåbær 5G", "Kobler til Blåbær 5G …"),
                ("3\nBlåbær 5G", "Feil passord til Blåbær 5G."),
                ("2\nBlåbær 5G", "Koblet til Blåbær 5G"),
            ] {
                let mut disk = b.machine.0.borrow_mut();
                disk.settings.retain(|s| s.0 != "nettstatus");
                disk.settings.push(("nettstatus".into(), standing.into()));
                drop(disk);
                b.app.refresh();
                settle(&mut b);
                b.shows(words);
            }
            // What the driver did is there to be read when it is asked for.
            let log = ("nettlogg".into(), "joined 1\nstands 2".into());
            b.machine.0.borrow_mut().settings.push(log);
            b.app.refresh();
            settle(&mut b);
            assert!(!b.texts().iter().any(|t| t == "stands 2"));
            b.click("Vis detaljer");
            settle(&mut b);
            b.shows("stands 2");
            b.click("Koble fra");
            settle(&mut b);
            assert_eq!(asked(&b).pop(), Some(pair("koble fra nett", "1")));
            // Of many the strongest five are shown until all are asked for.
            let many: String = (0..9).map(|n| format!("5{n}\t3\t6\tNett {n}\n")).collect();
            for setting in &mut b.machine.0.borrow_mut().settings {
                if setting.0 == "nettverk" {
                    setting.1.clone_from(&many);
                }
            }
            b.app.refresh();
            settle(&mut b);
            b.shows("Nett 4");
            assert!(!b.texts().iter().any(|t| t == "Nett 5"));
            // The key is below what the window shows.
            b.h = 900;
            b.app.resize(760, 900, 1);
            b.click("Vis alle");
            settle(&mut b);
            b.shows("Nett 8");
        }
    }
}

#[test]
fn the_sound_page_has_a_slider_and_each_sound_to_hear_and_turn_off() {
    let mut b = settings_app();
    {
        let mut disk = b.machine.0.borrow_mut();
        for (name, value) in [
            ("lydkort", "1"),
            ("volum", "64"),
            ("lyd-oppstart", "1"),
            ("lyd-varsel", "1"),
        ] {
            disk.settings.push((name.into(), value.into()));
        }
    }
    b.app.refresh();
    b.click("Lyd");
    settle(&mut b);
    b.shows("64 %");
    // Each sound is heard from its own key and turned off with its own switch.
    b.click("spill:0");
    settle(&mut b);
    b.click("spill:1");
    settle(&mut b);
    for place in switches(&b) {
        b.click_at(place);
        settle(&mut b);
    }
    let expected: Vec<(String, String)> = [
        ("spill", "0"),
        ("spill", "1"),
        ("lyd-oppstart", "0"),
        ("lyd-varsel", "0"),
    ]
    .iter()
    .map(|&(name, value)| (name.into(), value.into()))
    .collect();
    assert_eq!(asked(&b), expected);
    // Dragged to the middle of the way the slider asks for about half.
    let slider = b.first(Kind::Slider);
    let at = b.centre(slider);
    b.click_at(at);
    settle(&mut b);
    let (name, value) = asked(&b).last().unwrap().clone();
    assert_eq!(name, "volum");
    let value: u32 = value.parse().unwrap();
    assert!((45..=55).contains(&value), "{value}");
    // Nothing moves when the sound is turned right down, and the keys are dead.
    let keys = |b: &Bench| {
        ["spill:0", "spill:1"].map(|text| {
            let key = b.find(Kind::Button, text);
            (b.centre(key), b.nodes()[key].is_off())
        })
    };
    let loud = keys(&b);
    assert!(loud.iter().all(|key| !key.1), "{loud:?}");
    for entry in &mut b.machine.0.borrow_mut().settings {
        if entry.0 == "volum" {
            entry.1 = "0".into();
        }
    }
    b.app.refresh();
    settle(&mut b);
    b.shows("Av");
    let silent = keys(&b);
    assert!(silent.iter().all(|key| key.1), "{silent:?}");
    assert_eq!(silent.map(|key| key.0), loud.map(|key| key.0));
}

#[test]
fn a_screen_reader_is_told_every_control_of_a_page_with_a_name() {
    use crate::a11y::Role;
    let mut b = settings_app();
    let named = |b: &Bench, role: Role| -> Vec<(String, String)> {
        let all = b.app.describe().into_iter();
        all.filter(|e| e.role == role)
            .map(|e| (e.name, e.state))
            .collect()
    };
    let pair = |name: &str, state: &str| (String::from(name), String::from(state));
    // The switches have no words of their own: theirs are those on their line.
    assert_eq!(
        named(&b, Role::Switch),
        [
            pair("Vinduer side om side", "av"),
            pair("Høy kontrast", "av"),
            pair("Animasjoner", "på"),
        ]
    );
    let buttons = named(&b, Role::Button);
    assert!(buttons.contains(&pair("Mørkt", "")), "{buttons:?}");
    assert!(
        buttons
            .iter()
            .all(|b| !b.0.is_empty() && !b.0.contains(':'))
    );
    assert_eq!(named(&b, Role::Field), [pair("Søk", "")]);
    // The sound page, silent: the slider says where it is, the dead keys that they are.
    for (name, value) in [("lydkort", "1"), ("volum", "0")] {
        b.machine
            .0
            .borrow_mut()
            .settings
            .push((name.into(), value.into()));
    }
    b.app.refresh();
    b.click("Lyd");
    settle(&mut b);
    assert_eq!(named(&b, Role::Slider), [pair("Volum", "0 av 100")]);
    let buttons = named(&b, Role::Button);
    assert!(
        buttons.contains(&pair("Hør oppstartslyden", "avslått")),
        "{buttons:?}"
    );
    let switches = named(&b, Role::Switch);
    assert_eq!(switches.len(), 2);
    assert!(
        switches[0].0 == "Oppstart" && switches[1].0 == "Varsel",
        "{switches:?}"
    );
}

/// The settings app with its welcome at the first step, on a machine with sound.
fn welcomed() -> Bench {
    let mut b = settings_app();
    {
        let mut disk = b.machine.0.borrow_mut();
        for (name, value) in [
            ("lydkort", "1"),
            ("volum", "64"),
            ("lyd-oppstart", "1"),
            ("lyd-varsel", "1"),
        ] {
            disk.settings.push((name.into(), value.into()));
        }
    }
    b.app.refresh();
    b.click("Om ZELQA");
    settle(&mut b);
    b.click("Vis velkomsten");
    settle(&mut b);
    b
}

fn step_to(b: &mut Bench, step: usize) {
    for _ in 1..step {
        b.click("Neste");
        settle(b);
    }
}

const HEADINGS: [&str; 10] = [
    "Velkommen til ZELQA",
    "Hvilket språk vil du bruke?",
    "Hvilket tastatur har du?",
    "Lyst eller mørkt?",
    "Skrivebordet",
    "Mus og styreplate",
    "Skjerm og lyd",
    "Lag din bruker",
    "Velg et bilde av deg selv",
    "ZELQA-konto",
];

#[test]
fn the_welcome_leads_through_every_step_and_each_choice_is_asked_for() {
    let mut b = welcomed();
    // What is pressed on each step, after the heading that says which it is.
    let presses: [&[&str]; 10] = [
        &[],
        &[],
        &["Svensk"],
        &["tema:0", "bakgrunn:3"],
        &[],
        &["peker:1", "Størst", "Rask"],
        &["100 %"],
        &[],
        &["bruker:2"],
        &[],
    ];
    for (step, (heading, press)) in HEADINGS.iter().zip(presses).enumerate() {
        b.shows(heading);
        if step > 0 {
            b.shows(&format!("Steg {step} av 9"));
        }
        for text in press {
            b.click(text);
            settle(&mut b);
        }
        for place in switches(&b) {
            b.click_at(place);
            settle(&mut b);
        }
        if step == 6 {
            let slider = b.first(Kind::Slider);
            let at = b.centre(slider);
            b.click_at((at.0 + 40, at.1));
            settle(&mut b);
        }
        if step < 9 {
            b.click("Neste");
            settle(&mut b);
        }
    }
    b.click("Ferdig");
    settle(&mut b);
    b.shows("Om ZELQA");
    // Each choice with the value it was given: a switch asks for the other of what
    // it shows.
    let asked = asked(&b);
    let chosen: Vec<(&str, &str)> = asked
        .iter()
        .filter(|a| a.0 != "velkommen")
        .map(|a| (a.0.as_str(), a.1.as_str()))
        .collect();
    let (volume, rest): (Vec<_>, Vec<_>) = chosen.into_iter().partition(|a| a.0 == "volum");
    assert_eq!(
        rest,
        [
            ("tastatur", "1"),
            ("mørk", "0"),
            ("bakgrunn", "3"),
            ("kontrast", "1"),
            ("klokke", "0"),
            ("ikoner", "0"),
            ("fliser", "1"),
            ("animasjoner", "0"),
            ("varsler", "0"),
            ("dato", "0"),
            ("tid12", "1"),
            ("peker", "1"),
            ("pekerstørrelse", "2"),
            ("fart", "2"),
            ("naturlig", "1"),
            ("skala", "1"),
            ("lyd-oppstart", "0"),
            ("lyd-varsel", "0"),
            ("bruker", "3"),
        ]
    );
    // The slider was pressed to the right of its middle.
    let volume: u32 = volume.last().expect("a volume").1.parse().unwrap();
    assert!((51..=75).contains(&volume), "{volume}");
    assert_eq!(asked.last().unwrap(), &("velkommen".into(), "0".into()));
}

#[test]
fn the_welcome_can_be_left_from_the_keyboard_and_its_buttons_stay_put() {
    let at = |b: &Bench, text: &str| b.centre(b.find(Kind::Button, text));
    let mut b = welcomed();
    let next = at(&b, "Neste");
    for _ in 0..8 {
        b.click("Neste");
        settle(&mut b);
        assert_eq!(at(&b, "Neste"), next);
    }
    b.click("Neste");
    settle(&mut b);
    // A wider word, against the same right edge.
    let done = at(&b, "Ferdig");
    assert!(
        done.1 == next.1 && (done.0 - next.0).abs() <= 3,
        "{done:?} {next:?}"
    );
    for press in ["Hopp over", ""] {
        let mut b = welcomed();
        match press {
            "" => b.key(Key::Escape),
            press => b.click(press),
        }
        settle(&mut b);
        assert_eq!(
            asked(&b).last().unwrap(),
            &("velkommen".into(), "0".into()),
            "{press}"
        );
        b.shows("Om ZELQA");
    }
    let mut b = welcomed();
    b.key(Key::Enter);
    settle(&mut b);
    b.shows("Hvilket språk vil du bruke?");
    // Back goes one step back, from every step that has it.
    let mut b = welcomed();
    step_to(&mut b, 10);
    for step in (1..10).rev() {
        b.click("‹");
        settle(&mut b);
        b.shows(HEADINGS[step - 1]);
    }
}

#[test]
fn the_greeting_stands_in_the_middle_of_the_window() {
    let b = welcomed();
    let mut found = b
        .nodes()
        .iter()
        .enumerate()
        .filter(|(_, n)| n.text == "Velkommen til ZELQA");
    // The window is 520 high: not at its top, as it once was.
    let middle = b.centre(found.next().expect("the greeting").0).1;
    assert!((180..=320).contains(&middle), "{middle}");
}

#[test]
fn every_step_fits_a_narrow_window_with_its_buttons_on_one_row() {
    for step in 1..=10 {
        let mut b = welcomed();
        step_to(&mut b, step);
        b.app.resize(280, 520, 1);
        settle(&mut b);
        // Choices that belong together stay on one line.
        for set in [["Sakte", "Vanlig", "Rask"], ["Normal", "Stor", "Størst"]] {
            if step == 6 {
                let at = set.map(|t| b.centre(b.find(Kind::Button, t)).1);
                assert!(
                    at.iter().all(|&y| y == at[0]),
                    "step {step}: {set:?} {at:?}"
                );
            }
        }
        let last = if step == 10 { "Ferdig" } else { "Neste" };
        let mut row = vec![last];
        if step > 1 {
            row.push("‹");
        }
        if step < 10 {
            row.push("Hopp over");
        }
        let at: Vec<i32> = row
            .iter()
            .map(|t| b.centre(b.find(Kind::Button, t)).1)
            .collect();
        assert!(
            at.iter().all(|&y| y == at[0]),
            "step {step}: {row:?} {at:?}"
        );
    }
}

#[test]
fn what_does_not_work_yet_is_shown_off_and_asks_for_nothing() {
    let dead = |b: &mut Bench, texts: &[&str]| {
        for text in texts {
            let at = b.find(Kind::Button, text);
            assert!(b.nodes()[at].is_off(), "{text}");
            assert!(b.nodes()[at].is_coming(), "{text}");
            let before = asked(b);
            b.click(text);
            settle(b);
            assert_eq!(asked(b), before, "{text}");
        }
    };
    let steps: [(usize, &[&str]); 3] = [
        (2, &["Norsk nynorsk", "English"]),
        (9, &["Ta bilde", "Hent fra Bilder"]),
        (
            10,
            &[
                "felt:E-post",
                "felt:Passord til kontoen",
                "Logg inn",
                "Lag konto",
                "Hent sikkerhetskopi",
            ],
        ),
    ];
    for (step, texts) in steps {
        let mut b = welcomed();
        step_to(&mut b, step);
        dead(&mut b, texts);
    }
    let mut b = settings_app();
    b.click("Bruker");
    settle(&mut b);
    dead(&mut b, &["Ta bilde", "Hent fra Bilder"]);
    // Further down the page than the window is high.
    b.h = 900;
    b.app.resize(760, 900, 1);
    b.click("Se innloggingsskjermen");
    settle(&mut b);
    // The desktop draws that screen itself: the app only asks for it.
    assert_eq!(
        asked(&b).last().unwrap(),
        &("velkommen".into(), "11".into())
    );
}

#[test]
fn a_secret_field_shows_dots_and_gives_nothing_away() {
    use crate::a11y::Role;
    let mut b = Bench::open(BRETT, 900, 1);
    let draw = |b: &mut Bench| {
        let p = Appearance::Dark.palette();
        let mut px = vec![0u32; (W * b.h) as usize];
        let mut c = Canvas::new(&mut px, W as u32, b.h as u32).expect("a canvas");
        c.fill(p.surface);
        b.app.draw(&mut c, p);
        px
    };
    let at = b.centre(b.first(Kind::Field));
    b.click_at(at);
    for c in "blå9".chars() {
        b.key(Key::Char(c));
    }
    let id = b.nodes()[b.first(Kind::Field)].id;
    // As the app would have said it: the property stays until the tree is made anew.
    let secret = |b: &mut Bench, text: &str| {
        b.app.host.tree.set_prop(id, crate::tree::prop::SECRET, 1);
        b.app.host.tree.set_text(id, text.into(), false);
        draw(b)
    };
    let one = secret(&mut b, "blå9");
    let other = secret(&mut b, "wxyz");
    let clear = {
        b.app.host.tree.set_prop(id, crate::tree::prop::SECRET, 0);
        draw(&mut b)
    };
    assert!(one == other, "what is written can be told from the picture");
    assert!(one != clear);
    b.app.host.tree.set_prop(id, crate::tree::prop::SECRET, 1);
    let said = b.app.describe();
    let field = said.iter().find(|e| e.role == Role::Field).expect("field");
    assert_eq!(field.state, "skjult");
    assert!(said.iter().all(|e| !e.name.contains("wxyz")));
}

/// The broken edge is what says that a key is there at all: it must be seen against the
/// surface, at the 3 to 1 asked of what is not text, and no corner darker than the rest.
#[test]
fn the_edge_of_what_is_not_built_yet_can_be_seen() {
    let light = |v: u32| -> f64 {
        let part = |shift: u32| {
            let c = f64::from((v >> shift) as u8) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    };
    let looks = [
        Appearance::Light,
        Appearance::Dark,
        Appearance::LightContrast,
        Appearance::DarkContrast,
    ];
    // Keys of the Bruker page and of the step about an account, among them empty fields.
    for (look, account) in looks.into_iter().flat_map(|l| [(l, false), (l, true)]) {
        let p = look.palette();
        let mut b = if account {
            let mut b = welcomed();
            step_to(&mut b, 10);
            b
        } else {
            let mut b = settings_app();
            b.click("Bruker");
            settle(&mut b);
            b
        };
        let (w, h) = ((W * b.k) as u32, (b.h * b.k) as u32);
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w, h).expect("a canvas");
        c.fill(p.surface);
        b.app.draw(&mut c, p);
        let texts: &[&str] = if account {
            &["felt:E-post", "Logg inn"]
        } else {
            &["Ta bilde", "Hent fra Bilder"]
        };
        for text in texts {
            let r = b.app.layout.rects[b.find(Kind::Button, text)];
            let at = |x: i32, y: i32| px[(y * w as i32 + x) as usize];
            let k = b.k;
            let edge = at(r.x, r.y);
            // Every corner: the point itself, and an arm of it each way.
            for (x, dx) in [(r.x, 1), (r.x + r.w - 1, -1)] {
                for (y, dy) in [(r.y, 1), (r.y + r.h - 1, -1)] {
                    for (i, j) in [(0, 0), (3 * k, 0), (0, 3 * k)] {
                        let here = at(x + dx * i, y + dy * j);
                        assert_eq!(here, edge, "{look:?} {text} {x},{y} +{i},{j}");
                    }
                }
            }
            // The gap after the first dash shows what is under the edge.
            let ground = at(r.x + 5 * k, r.y);
            let (a, z) = (light(edge), light(ground));
            let ratio = (a.max(z) + 0.05) / (a.min(z) + 0.05);
            assert!(ratio >= 3.0, "{look:?} {text}: {ratio:.2}");
        }
    }
}

fn field_at(b: &Bench, nth: usize) -> (i32, i32) {
    let fields = b.nodes().iter().enumerate();
    let mut fields = fields.filter(|(_, n)| n.kind == Kind::Field);
    b.centre(fields.nth(nth).expect("a field").0)
}

#[test]
fn the_welcome_hands_over_the_name_and_password_of_the_new_user() {
    let mut b = welcomed();
    step_to(&mut b, 8);
    b.shows("Lag din bruker");
    assert!(b.nodes().iter().filter(|n| n.is_secret()).count() == 2);
    let before = asked(&b).len();
    let write = |b: &mut Bench, nth: usize, text: &str| {
        let at = field_at(b, nth);
        b.click_at(at);
        for c in text.chars() {
            b.key(Key::Char(c));
        }
        settle(b);
    };
    write(&mut b, 0, "Åse");
    write(&mut b, 1, "blåbær");
    write(&mut b, 2, "blåbæ");
    b.click("Lag bruker");
    settle(&mut b);
    b.shows("De to passordene er ikke like.");
    assert_eq!(asked(&b).len(), before, "something was asked for");
    write(&mut b, 2, "r");
    b.click("Lag bruker");
    settle(&mut b);
    let sent = asked(&b)[before..].to_vec();
    let pair = |a: &str, b: &str| (String::from(a), String::from(b));
    assert_eq!(
        sent,
        [
            pair("konto.navn", "Åse"),
            pair("konto.passord", "blåbær"),
            pair("lag konto", "1"),
        ]
    );
    // The passwords are not kept in the app.
    let kept = b.nodes().iter().filter(|n| n.is_secret());
    assert!(kept.into_iter().all(|n| n.text.is_empty()));
}

#[test]
fn enter_where_the_user_is_made_makes_the_user_and_does_not_go_on() {
    let mut b = welcomed();
    step_to(&mut b, 8);
    let before = asked(&b).len();
    for (nth, text) in [(0, "Ola"), (1, "hemmelig"), (2, "hemmelig")] {
        let at = field_at(&b, nth);
        b.click_at(at);
        for c in text.chars() {
            b.key(Key::Char(c));
        }
        settle(&mut b);
    }
    b.key(Key::Enter);
    settle(&mut b);
    let sent: Vec<String> = asked(&b)[before..].iter().map(|a| a.0.clone()).collect();
    assert_eq!(sent, ["konto.navn", "konto.passord", "lag konto"]);
    b.shows("Lag din bruker");
    b.shows("Husk passordet. Registrer en e-post etterpå, så kan du få en kode om du glemmer det.");
}

#[test]
fn enter_goes_past_the_user_step_when_nothing_is_written_there() {
    let mut b = welcomed();
    step_to(&mut b, 8);
    b.key(Key::Enter);
    settle(&mut b);
    b.shows("Velg et bilde av deg selv");
    assert!(asked(&b).iter().all(|a| a.0 != "lag konto"));
}

#[test]
fn the_user_page_hands_over_the_address_the_code_and_a_new_password() {
    let mut b = settings_app();
    b.machine
        .0
        .borrow_mut()
        .settings
        .push(("konto".into(), "1".into()));
    b.click("Bruker");
    settle(&mut b);
    b.h = 1400;
    b.app.resize(760, 1400, 1);
    b.app.refresh();
    let write = |b: &mut Bench, hint: &str, text: &str| {
        let at = b.nodes().iter().position(|n| n.hint == hint);
        let at = b.centre(at.unwrap_or_else(|| panic!("no field {hint}")));
        b.click_at(at);
        for c in text.chars() {
            b.key(Key::Char(c));
        }
        settle(b);
    };
    let before = asked(&b).len();
    let pair = |a: &str, b: &str| (String::from(a), String::from(b));
    write(&mut b, "E-postadresse", "ola@x.no");
    write(&mut b, "Passordet ditt", "hemmelig");
    b.click("Send kode");
    settle(&mut b);
    assert_eq!(
        asked(&b)[before..],
        [
            pair("konto.gammelt", "hemmelig"),
            pair("konto.epost", "ola@x.no"),
            pair("send epostkode", "1")
        ]
    );
    // The field for the code comes when one has been sent for.
    b.machine
        .0
        .borrow_mut()
        .settings
        .push(("epostsvar".into(), "2".into()));
    b.app.refresh();
    settle(&mut b);
    b.shows("Hvis adressen er riktig, kommer koden på e-post.");
    let before = asked(&b).len();
    write(&mut b, "Koden du fikk, åtte sifre", "12345678");
    b.click("Bekreft koden");
    settle(&mut b);
    assert_eq!(
        asked(&b)[before..],
        [pair("konto.kode", "12345678"), pair("bekreft epost", "1")]
    );
    // A new password: two that differ ask for nothing.
    let before = asked(&b).len();
    write(&mut b, "Passordet du har nå", "gammelt");
    write(&mut b, "Nytt passord, minst fire tegn", "nytt ord");
    write(&mut b, "Nytt passord en gang til", "nytt or");
    b.click("Bytt passord");
    settle(&mut b);
    assert_eq!(asked(&b).len(), before);
    b.shows("De to passordene er ikke like.");
    write(&mut b, "Nytt passord en gang til", "d");
    b.click("Bytt passord");
    settle(&mut b);
    assert_eq!(
        asked(&b)[before..],
        [
            pair("konto.gammelt", "gammelt"),
            pair("konto.passord", "nytt ord"),
            pair("nytt passord", "1")
        ]
    );
    assert!(
        b.nodes()
            .iter()
            .filter(|n| n.is_secret())
            .all(|n| n.text.is_empty())
    );
}

#[test]
fn a_page_that_is_cut_says_so() {
    let said = |body: &str| {
        let content = format!("<style>p {{ background: #eee; margin: 0 }}</style>{body}");
        let page = crate::web::Page::new(&content, "https://a.no/");
        let laid = page.laid(800);
        laid.paints
            .iter()
            .any(|p| matches!(p, Paint::Text { text, .. } if text.starts_with("Siden er lengre")))
    };
    // More than is painted, and more than is read.
    assert!(said(&"<p>a</p>".repeat(22_000)));
    assert!(said(
        &"<p>a</p>".repeat(zelqa_browser::html::MAX_PAGE_NODES)
    ));
    assert!(!said(&"<p>a</p>".repeat(100)));
}

#[test]
fn a_page_fetches_its_pictures_and_shows_them() {
    let mut b = nett();
    let put = |b: &Bench, url: &str, body: &str| {
        let answer = (200, body.to_string());
        b.machine
            .0
            .borrow_mut()
            .pages
            .insert(url.to_string(), answer);
    };
    let page = "<p><img src=r.png alt='rodt'><img src='../borte.png' alt='borte'>\
                <img src='data:image/png;base64,ikkenoe' alt=skrot></p>";
    put(&b, "https://fjell.no/rot/side", page);
    put(&b, "https://fjell.no/rot/r.png", "bilde");
    let shown = |b: &Bench| {
        let i = b.first(Kind::Web);
        let page = b.nodes()[i].page.as_ref().expect("a page");
        let laid = page.laid(page_wide(b, i));
        let sizes = laid.paints.iter().filter_map(|p| match p {
            Paint::Picture { rect, which, .. } => {
                let pix = &laid.pictures[*which];
                Some((rect.w, rect.h, pix.w, pix.h, pix.px[0]))
            }
            _ => None,
        });
        sizes.collect::<Vec<_>>()
    };
    b.machine.0.borrow_mut().slow = "https://fjell.no/rot/r.png".into();
    visit(&mut b, "https://fjell.no/rot/side");
    // Until it is known not to come, nothing stands in its place.
    assert!(!page_text(&b).contains("rodt"));
    assert!(shown(&b).is_empty());
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    assert_eq!(shown(&b), [(40, 20, 40, 20, 0xffff_0000)]);
    let text = page_text(&b);
    assert!(
        !text.contains("rodt") && text.contains("borte") && text.contains("skrot"),
        "{text}"
    );
    let asked = b.machine.0.borrow().fetches.clone();
    assert_eq!(
        asked.iter().filter(|u| u.ends_with("r.png")).count(),
        1,
        "{asked:?}"
    );
    assert!(
        asked.iter().any(|u| u == "https://fjell.no/borte.png"),
        "{asked:?}"
    );
    assert!(!asked.iter().any(|u| u.starts_with("data:")), "{asked:?}");
}

/// Lets time pass as the machine does: a new picture of the screen only when the app
/// says the old one no longer is true. Whether the last of them has the red of `BILDE`.
fn run_and_look_for_red(b: &mut Bench) -> bool {
    let mut seen = b.picture(dark());
    for _ in 0..30 {
        b.wait(100);
        if b.app.is_stale() {
            seen = b.picture(dark());
        }
    }
    seen.iter().any(|p| p & 0x00ff_ffff == 0x00ff_0000)
}

fn page_of_pictures(body: &str) -> Bench {
    let b = nett();
    let put = |url: &str, body: &str| {
        let answer = (200, body.to_string());
        b.machine
            .0
            .borrow_mut()
            .pages
            .insert(url.to_string(), answer);
    };
    put("https://fjell.no/s", body);
    put("https://fjell.no/r.png", "bilde");
    put("https://fjell.no/annen", "<p>Borte vekk</p><img src=r.png>");
    b
}

#[test]
fn a_picture_that_comes_late_is_drawn_also_beside_one_that_never_does() {
    let mut b = page_of_pictures("<img src=r.png><img src=treg.png>");
    b.machine.0.borrow_mut().slow = "https://fjell.no/treg.png".into();
    visit(&mut b, "https://fjell.no/s");
    assert!(run_and_look_for_red(&mut b));
}

#[test]
fn pictures_written_in_the_page_are_drawn_by_themselves() {
    let png = BILDE;
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut packed = String::new();
    for three in png.chunks(3) {
        let v = three.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for n in 0..=three.len() {
            packed.push(char::from(SET[(v >> (18 - 6 * n) & 63) as usize]));
        }
    }
    let mut b = page_of_pictures(&format!("<img src='data:image/png;base64,{packed}'>"));
    b.machine.0.borrow_mut().slow = "https://fjell.no/s".into();
    visit(&mut b, "https://fjell.no/s");
    b.picture(dark());
    b.machine.0.borrow_mut().slow.clear();
    assert!(run_and_look_for_red(&mut b));
}

#[test]
fn what_a_left_page_waited_for_is_given_up() {
    let mut b = page_of_pictures("<img src=treg.png>");
    b.machine.0.borrow_mut().slow = "https://fjell.no/treg.png".into();
    visit(&mut b, "https://fjell.no/s");
    run_and_look_for_red(&mut b);
    assert!(b.machine.0.borrow().cancelled.is_empty());
    visit(&mut b, "https://fjell.no/annen");
    assert!(run_and_look_for_red(&mut b));
    let disk = b.machine.0.borrow();
    let given = disk
        .cancelled
        .iter()
        .map(|&n| disk.fetches[n as usize].as_str());
    assert_eq!(given.collect::<Vec<_>>(), ["https://fjell.no/treg.png"]);
}

#[test]
fn pictures_there_is_no_room_for_are_not_unpacked_and_those_in_the_page_come_a_few_at_a_time() {
    let png = BILDE;
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut packed = String::new();
    for three in png.chunks(3) {
        let v = three.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for n in 0..=three.len() {
            packed.push(char::from(SET[(v >> (18 - 6 * n) & 63) as usize]));
        }
    }
    let many: String = (0..10)
        .map(|n| format!("<img src='data:image/png;base64,{packed}#{n}'>"))
        .collect();
    let mut b = page_of_pictures(&many);
    b.machine.0.borrow_mut().slow = "https://fjell.no/s".into();
    visit(&mut b, "https://fjell.no/s");
    b.machine.0.borrow_mut().slow.clear();
    // Some of them are unpacked while others still wait, and in the end all of them.
    let mut halfway = false;
    for _ in 0..60 {
        b.wait(100);
        if b.app.is_stale() {
            b.picture(dark());
        }
        let i = b.first(Kind::Web);
        if let Some(page) = b.nodes()[i].page.as_ref() {
            let started = page.picture_room() < zelqa_browser::web::pictures::MOST_PIXELS;
            halfway |= started && page.is_wanting_pictures();
        }
    }
    let i = b.first(Kind::Web);
    let laid = b.nodes()[i]
        .page
        .as_ref()
        .expect("a page")
        .laid(page_wide(&b, i));
    let places = laid
        .paints
        .iter()
        .filter(|p| matches!(p, Paint::Picture { .. }));
    assert_eq!(places.count(), 10);
    assert!(halfway, "all unpacked in one go");
}

const SKJEMA: &str = "http://fjell.no/skjema";

const FELTER: &str = "<title>Skjema</title><form action='/sok'>\
    <input name=q placeholder='Hva leter du etter'><input type=hidden name=h value=1>\
    <p><input type=checkbox name=c> <input type=radio name=r value=a checked> \
    <input type=radio name=r value=b></p>\
    <p><select name=s><option value=x>Ekte</option><option>Annet valg</option></select></p>\
    <textarea name=t></textarea><p><input type=password name=p></p>\
    <input type=submit value='Finn det'> <input type=reset></form>\
    <form action='inn#topp' method=post><input name=bruker><button>Logg inn</button></form>";

fn skjema() -> Bench {
    let mut b = nett();
    {
        let mut disk = b.machine.0.borrow_mut();
        disk.pages.insert(SKJEMA.into(), (200, FELTER.into()));
        disk.pages
            .insert("http://fjell.no/inn".into(), (200, "<p>Inne</p>".into()));
    }
    visit(&mut b, SKJEMA);
    b
}

/// Presses the `n`th thing that can be pressed on the page.
fn tap(b: &mut Bench, n: usize) {
    let i = b.first(Kind::Web);
    let r = b.app.layout.rects[i];
    let page = b.nodes()[i].page.as_ref().expect("a page");
    let at = page.stops(page_wide(b, i))[n].0;
    let gone = b.app.scrolled.iter().find(|s| s.0 == b.nodes()[i].id);
    let gone = gone.map_or(0, |s| s.1);
    b.click_at((r.x + at.x + at.w / 2, r.y + at.y + at.h / 2 - gone));
    settle(b);
    assert_eq!(b.app.stopped(), None);
}

fn last_fetch(b: &Bench) -> String {
    let disk = b.machine.0.borrow();
    disk.fetches.last().cloned().unwrap_or_default()
}

#[test]
fn a_search_form_is_written_in_and_sent_by_enter() {
    let mut b = skjema();
    let all = page_text(&b);
    for seen in [
        "Hva leter du etter",
        "Ekte",
        "Finn det",
        "Nullstill",
        "Logg inn",
    ] {
        assert!(all.contains(seen), "{seen}: {all}");
    }
    assert!(!all.contains("ikke brukes"), "{all}");
    tap(&mut b, 0);
    assert!(!page_text(&b).contains("Hva leter du etter"));
    b.write("blå bær & co");
    b.key(Key::Left);
    b.key(Key::Left);
    b.key(Key::Backspace);
    b.write("+");
    b.key(Key::End);
    b.write("!x");
    b.key(Key::Backspace);
    settle(&mut b);
    let all = page_text(&b).replace('\u{a0}', " ");
    assert!(all.contains("blå bær &+co!"), "{all}");
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(
        last_fetch(&b),
        "http://fjell.no/sok?q=bl%C3%A5+b%C3%A6r+%26%2Bco%21&h=1&r=a&s=x&t=&p="
    );
    assert!(b.machine.0.borrow().sent.is_empty());
}

#[test]
fn ticks_choices_areas_and_hidden_letters_go_along_and_reset_takes_them_back() {
    let mut b = skjema();
    // The box, the second radio button, the choice.
    tap(&mut b, 1);
    tap(&mut b, 3);
    tap(&mut b, 4);
    b.key(Key::Down);
    b.key(Key::Enter);
    settle(&mut b);
    assert!(page_text(&b).replace('\u{a0}', " ").contains("Annet valg"));
    tap(&mut b, 5);
    b.write("en");
    b.key(Key::Enter);
    b.write("to");
    tap(&mut b, 6);
    b.write("hemmelig");
    let all = page_text(&b);
    assert!(
        !all.contains("hemmelig") && all.contains("••••••••"),
        "{all}"
    );
    tap(&mut b, 7);
    assert_eq!(
        last_fetch(&b),
        "http://fjell.no/sok?q=&h=1&c=on&r=b&s=Annet+valg&t=en%0D%0Ato&p=hemmelig"
    );
    let mut b = skjema();
    tap(&mut b, 0);
    b.write("borte");
    tap(&mut b, 1);
    tap(&mut b, 3);
    tap(&mut b, 4);
    b.key(Key::Down);
    b.key(Key::Enter);
    settle(&mut b);
    tap(&mut b, 8);
    tap(&mut b, 7);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?q=&h=1&r=a&s=x&t=&p=");
}

#[test]
fn a_form_that_posts_sends_its_fields_apart_from_the_address_and_only_once() {
    let mut b = skjema();
    tap(&mut b, 9);
    b.write("kari nordmann");
    tap(&mut b, 10);
    assert!(page_text(&b).contains("Inne"), "{}", page_text(&b));
    {
        let disk = b.machine.0.borrow();
        let [sent] = disk.sent.as_slice() else {
            panic!("{:?}", disk.sent);
        };
        assert_eq!(
            (sent.method.as_str(), sent.url.as_str()),
            ("POST", "http://fjell.no/inn")
        );
        assert_eq!(sent.body, b"bruker=kari+nordmann");
        let form = "application/x-www-form-urlencoded".to_string();
        assert!(sent.headers.contains(&("Content-Type".to_string(), form)));
    }
    // Fetched again it is only asked for.
    press(&mut b, "tegn:oppdater");
    assert_eq!(b.machine.0.borrow().sent.len(), 1);
}

#[test]
fn the_keyboard_alone_reaches_the_fields_and_leaves_them() {
    let mut b = skjema();
    b.key(Key::Tab);
    b.write("vei");
    b.key(Key::Tab);
    // On the box now: a space ticks it, and writes in no field.
    b.write(" ");
    b.key(Key::Tab);
    b.key(Key::Tab);
    b.key(Key::Tab);
    // The choice: a space opens its list.
    b.write(" ");
    b.key(Key::Down);
    b.key(Key::Enter);
    b.key(Key::Tab);
    b.write("x");
    b.key(Key::Tab);
    b.key(Key::Tab);
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(
        last_fetch(&b),
        "http://fjell.no/sok?q=vei&h=1&c=on&r=a&s=Annet+valg&t=x&p="
    );
    // A press beside the fields lets go of them.
    let mut b = skjema();
    tap(&mut b, 0);
    b.write("a");
    let field = b.centre(b.first(Kind::Field));
    b.click_at(field);
    b.ctrl('a');
    b.write("fjell.no/annen");
    assert_eq!(b.field_text(), "fjell.no/annen");
    let i = b.first(Kind::Web);
    assert_eq!(b.nodes()[i].page.as_ref().unwrap().writing(), None);
}

#[test]
fn a_press_on_the_words_of_a_label_is_one_on_its_field() {
    let mut b = nett();
    let page = "<form action='/sok'><p><label><input type=checkbox name=c> Husk meg</label></p>\
        <p><label for=n>Navnet ditt</label> <input id=n name=n></p>\
        <label for=borte>Ingenting</label> <input type=submit></form>";
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert(SKJEMA.into(), (200, page.into()));
    visit(&mut b, SKJEMA);
    let stops = {
        let i = b.first(Kind::Web);
        let page = b.nodes()[i].page.as_ref().expect("a page");
        page.stops(page_wide(&b, i))
    };
    let labels: Vec<usize> = (0..stops.len())
        .filter(|&n| matches!(stops[n].1, crate::web::Stop::Label(_)))
        .collect();
    assert_eq!(labels.len(), 2, "{stops:?}");
    tap(&mut b, labels[0]);
    tap(&mut b, labels[1]);
    b.write("Ola");
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?c=on&n=Ola");
    // Tab goes from field to field and past their names.
    let mut b = nett();
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert(SKJEMA.into(), (200, page.into()));
    visit(&mut b, SKJEMA);
    b.key(Key::Tab);
    b.write(" ");
    b.key(Key::Tab);
    b.write("Kai");
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?c=on&n=Kai");
}

#[test]
fn what_a_form_posts_never_goes_with_an_address_one_types() {
    // The app waits for a slow page when the form is sent, and no longer wants that one.
    let mut b = skjema();
    tap(&mut b, 9);
    b.write("kari");
    b.machine.0.borrow_mut().slow = "http://fjell.no/treg".into();
    let field = b.centre(b.first(Kind::Field));
    b.click_at(field);
    b.ctrl('a');
    b.write("fjell.no/treg");
    b.key(Key::Enter);
    tap(&mut b, 10);
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    assert_eq!(b.machine.0.borrow().sent.len(), 1, "it is sent once");
    visit(&mut b, "http://fjell.no/inn");
    visit(&mut b, "http://fjell.no/treg");
    assert_eq!(b.machine.0.borrow().sent.len(), 1);
    assert_eq!(b.machine.0.borrow().sent[0].url, "http://fjell.no/inn");
}

#[test]
fn forms_go_only_to_the_web_without_the_place_on_the_page_and_stay_secure() {
    let mut b = nett();
    let page = "<form action='javascript:alert(1)'><input type=submit value=a></form>\
        <form action='data:text/html,x'><input type=submit value=b></form>\
        <form action='/sok?old=1#topp'><input type=submit value=c></form>\
        <form action='http://fjell.no/inn#x' method=post><input type=submit value=d></form>";
    let secure = "https://fjell.no/s";
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert(secure.into(), (200, page.into()));
    visit(&mut b, secure);
    let before = b.machine.0.borrow().fetches.len();
    tap(&mut b, 0);
    tap(&mut b, 1);
    assert_eq!(b.machine.0.borrow().fetches.len(), before);
    tap(&mut b, 2);
    assert_eq!(last_fetch(&b), "https://fjell.no/sok?");
    visit(&mut b, "https://fjell.no/s");
    tap(&mut b, 3);
    assert_eq!(b.machine.0.borrow().sent[0].url, "https://fjell.no/inn");
}

#[test]
fn a_growing_area_is_scrolled_after_and_text_is_pasted_and_walked_in_lines() {
    let mut b = nett();
    let page = "<form action='/sok'><p>x</p><textarea name=t></textarea><br><input name=n>\
        <input type=submit></form>";
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert(SKJEMA.into(), (200, page.into()));
    visit(&mut b, SKJEMA);
    tap(&mut b, 0);
    for _ in 0..60 {
        b.key(Key::Enter);
    }
    b.write("nede");
    settle(&mut b);
    let i = b.first(Kind::Web);
    let id = b.nodes()[i].id;
    let gone = b.app.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
    assert!(gone < 60, "the area scrolls, not the page: {gone}");
    assert!(page_text(&b).contains("nede"), "{}", page_text(&b));
    // Up to the line over, Home and End within one line.
    let mut b = nett();
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert(SKJEMA.into(), (200, page.into()));
    visit(&mut b, SKJEMA);
    tap(&mut b, 0);
    b.write("abc");
    b.key(Key::Enter);
    b.write("de");
    b.key(Key::Up);
    b.write("X");
    b.key(Key::Home);
    b.write("H");
    b.key(Key::Down);
    b.key(Key::End);
    b.write("!");
    // What is copied in the address field is pasted in the page.
    let field = b.centre(b.first(Kind::Field));
    b.click_at(field);
    b.ctrl('a');
    b.write("limt inn");
    b.ctrl('a');
    b.ctrl('c');
    tap(&mut b, 1);
    b.ctrl('v');
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(
        last_fetch(&b),
        "http://fjell.no/sok?t=HabXc%0D%0Ade%21&n=limt+inn"
    );
}

#[test]
fn arrows_go_through_the_choices_when_the_keyboard_is_on_one() {
    let mut b = nett();
    let page = "<form action='/sok'><select name=s><option>a</option><option>b</option>\
        <option>c</option></select><input type=submit></form>";
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert(SKJEMA.into(), (200, page.into()));
    visit(&mut b, SKJEMA);
    b.key(Key::Tab);
    b.key(Key::Down);
    b.key(Key::Down);
    b.key(Key::Up);
    b.key(Key::Tab);
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?s=b");
}

/// A page at `SKJEMA` with `body`.
fn with_page(body: &str) -> Bench {
    let mut b = nett();
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert(SKJEMA.into(), (200, body.into()));
    visit(&mut b, SKJEMA);
    b
}

#[test]
fn an_area_is_as_high_as_its_rows_and_the_wheel_turns_it() {
    let lines: String = (0..200).map(|n| format!("linje{n}\n")).collect();
    let mut b = with_page(&format!("<textarea rows=5>{lines}</textarea><p>under</p>"));
    let all = page_text(&b);
    assert!(all.contains("linje4") && !all.contains("linje9"), "{all}");
    assert!(all.contains("under"));
    let i = b.first(Kind::Web);
    let r = b.app.layout.rects[i];
    let turn = |b: &mut Bench, dy: i32| {
        b.app.input(Input::Scroll {
            x: r.x + 30,
            y: r.y + 30,
            dy,
        });
        settle(b);
    };
    turn(&mut b, 400);
    let all = page_text(&b);
    assert!(all.contains("linje25") && !all.contains("linje4 "), "{all}");
    turn(&mut b, -4000);
    assert!(page_text(&b).contains("linje0"));
    // Written in, the caret is seen; turned away from, it may go out of sight.
    tap(&mut b, 0);
    let all = page_text(&b);
    assert!(all.contains("linje199"), "{all}");
    turn(&mut b, -4000);
    assert!(page_text(&b).contains("linje0"));
    b.write("z");
    assert!(page_text(&b).contains("linje199"));
}

#[test]
fn read_only_fields_stay_and_long_enough_ones_take_no_more() {
    let mut b = with_page(
        "<form action='/sok'><input name=a value=fast readonly><input name=b maxlength=3>\
         <textarea name=c readonly>x</textarea><input name=d maxlength=4><input type=submit></form>",
    );
    tap(&mut b, 0);
    b.write("X");
    b.key(Key::Backspace);
    b.key(Key::Delete);
    tap(&mut b, 1);
    b.write("abcdefgh");
    tap(&mut b, 2);
    b.write("y");
    b.key(Key::Enter);
    let field = b.centre(b.first(Kind::Field));
    b.click_at(field);
    b.ctrl('a');
    b.write("limtlimt");
    b.ctrl('a');
    b.ctrl('c');
    tap(&mut b, 3);
    b.ctrl('v');
    tap(&mut b, 0);
    b.ctrl('v');
    tap(&mut b, 4);
    assert_eq!(
        last_fetch(&b),
        "http://fjell.no/sok?a=fast&b=abc&c=x&d=limt"
    );
}

#[test]
fn letters_of_several_bytes_are_taken_away_whole_and_pasted_lines_are_joined() {
    let mut b = with_page("<form action='/sok'><input name=a><input type=submit></form>");
    tap(&mut b, 0);
    b.write("blåø");
    b.key(Key::Backspace);
    b.key(Key::Left);
    b.key(Key::Delete);
    b.write("æ");
    settle(&mut b);
    let i = b.first(Kind::Web);
    let page = b.nodes()[i].page.clone().expect("a page");
    page.paste("én\r\nto\n");
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?a=bl%C3%A6%C3%A9nto");
}

#[test]
fn radios_and_reset_keep_to_their_own_form() {
    let form = |n: u8| {
        format!(
            "<form action='/s{n}'><input type=radio name=r value=a checked>\
             <input type=radio name=r value=b><input name=t><input type=submit>\
             <input type=reset></form>"
        )
    };
    let mut b = with_page(&format!("{}{}", form(1), form(2)));
    // The second of the second form, then the second of the first.
    tap(&mut b, 6);
    tap(&mut b, 2);
    b.write("en");
    tap(&mut b, 1);
    tap(&mut b, 7);
    b.write("to");
    // Reset in the first leaves the second as it is.
    tap(&mut b, 4);
    tap(&mut b, 8);
    assert_eq!(last_fetch(&b), "http://fjell.no/s2?r=b&t=to");
}

#[test]
fn a_posted_body_goes_only_with_a_fetch_of_its_own_address() {
    let mut b = skjema();
    b.app.host.sending = Some(("http://fjell.no/inn".into(), "hemmelig=1".into()));
    visit(&mut b, SKJEMA);
    assert!(b.machine.0.borrow().sent.is_empty());
}

#[test]
fn hidden_fields_are_sent_and_not_shown() {
    let mut b = with_page(
        "<form action='/sok'><input name=a value=1 hidden><div hidden>skjult<input name=b value=2>\
         </div><p hidden>ikke her</p><input type=submit></form><textarea>\r\n\r\nx</textarea>",
    );
    let all = page_text(&b);
    assert!(
        !all.contains("skjult") && !all.contains("ikke her"),
        "{all}"
    );
    tap(&mut b, 0);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?a=1&b=2");
}

#[test]
fn tab_goes_from_field_to_field_as_the_page_has_them() {
    let mut b = with_page(
        "<form action='/sok'><div style='position:relative'><input name=user></div>\
         <div><input name=pw type=password></div><button>Go</button></form>",
    );
    tap(&mut b, 0);
    b.write("kari");
    b.key(Key::Tab);
    b.write("hemmelig");
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?user=kari&pw=hemmelig");
}

#[test]
fn after_a_press_on_a_label_tab_goes_on_from_its_field() {
    let page = "<form action='/sok'><p><label for=e>E-post</label> <input id=e name=e></p>\
        <p><label for=p>Passord</label> <input id=p name=p type=password></p>\
        <p><input name=n> <button>Go</button></p></form>";
    for (nth, then) in [(0, "e=en&p=to&n="), (1, "e=&p=en&n=to")] {
        let mut b = with_page(page);
        let labels: Vec<usize> = {
            let i = b.first(Kind::Web);
            let stops = b.nodes()[i].page.as_ref().unwrap().stops(page_wide(&b, i));
            (0..stops.len())
                .filter(|&n| matches!(stops[n].1, crate::web::Stop::Label(_)))
                .collect()
        };
        tap(&mut b, labels[nth]);
        b.write("en");
        b.key(Key::Tab);
        b.write("to");
        b.key(Key::Enter);
        settle(&mut b);
        assert_eq!(last_fetch(&b), format!("http://fjell.no/sok?{then}"));
    }
}

#[test]
fn a_link_inside_a_label_is_a_link_and_arrows_change_a_choice_that_was_pressed() {
    let page = "<style>label{display:block}</style><form action='/sok'>\
        <label><input type=checkbox name=c> Jeg godtar <a href='/vilkar'>vilkårene</a></label>\
        <select name=s><option>a</option><option>b</option><option>c</option></select>\
        <button>Go</button></form>";
    let mut b = with_page(page);
    follow(&mut b, "/vilkar");
    assert_eq!(last_fetch(&b), "http://fjell.no/vilkar");
    let mut b = with_page(page);
    let i = b.first(Kind::Web);
    let stops = b.nodes()[i].page.as_ref().unwrap().stops(page_wide(&b, i));
    let select = stops
        .iter()
        .position(|s| {
            s.0.w > 25 && s.0.w < 60 && s.0.h < 24 && matches!(s.1, crate::web::Stop::Field(_))
        })
        .expect("the choice");
    tap(&mut b, select);
    b.key(Key::Down);
    b.key(Key::Down);
    b.key(Key::Enter);
    settle(&mut b);
    tap(&mut b, select + 1);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?s=c");
}

#[test]
fn a_secure_page_sends_nothing_in_the_open_by_get_either() {
    let mut b = nett();
    let disk = b.machine.0.clone();
    let page = "<form action='http://fjell.no/s'><input name=q value=1><button>g</button></form>";
    disk.borrow_mut()
        .pages
        .insert("https://fjell.no/s".into(), (200, page.into()));
    visit(&mut b, "https://fjell.no/s");
    tap(&mut b, 1);
    assert_eq!(last_fetch(&b), "https://fjell.no/s?q=1");
}

#[test]
fn a_field_out_of_sight_is_scrolled_to_when_it_is_written_in() {
    let filler = "<p>rad</p>".repeat(60);
    let mut b = with_page(&format!("<input name=a>{filler}"));
    tap(&mut b, 0);
    let i = b.first(Kind::Web);
    let id = b.nodes()[i].id;
    let r = b.app.layout.rects[i];
    b.app.input(Input::Scroll {
        x: r.x + 200,
        y: r.y + 200,
        dy: 900,
    });
    settle(&mut b);
    let gone = |b: &Bench| b.app.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
    assert!(gone(&b) > 500);
    b.write("x");
    settle(&mut b);
    assert!(gone(&b) < 20, "{}", gone(&b));
}

#[test]
fn a_press_beside_the_fields_takes_the_keyboard_from_them() {
    let mut b = with_page(
        "<form action='/sok'><input name=a><p style='margin-top:200px'><button>Go</button></p></form>",
    );
    tap(&mut b, 0);
    b.write("a");
    let i = b.first(Kind::Web);
    let r = b.app.layout.rects[i];
    b.click_at((r.x + 300, r.y + 100));
    b.write("b");
    settle(&mut b);
    assert_eq!(b.nodes()[i].page.as_ref().unwrap().writing(), None);
    tap(&mut b, 1);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?a=a");
}

#[test]
fn a_press_on_the_name_of_a_choice_leaves_the_choice_as_it_is() {
    let mut b = with_page(
        "<form action='/sok'><label for=s>Land</label> <select id=s name=s><option>Norge</option>\
         <option>Sverige</option></select> <button>Go</button></form>",
    );
    tap(&mut b, 0);
    tap(&mut b, 2);
    assert_eq!(last_fetch(&b), "http://fjell.no/sok?s=Norge");
}

#[test]
fn tab_shows_where_it_is_on_a_box_and_a_button() {
    let mut b = with_page(
        "<form action='/sok'><input type=checkbox name=c> <button>En</button> <button>To</button></form>",
    );
    let blue = |b: &mut Bench| {
        let px = b.picture(dark());
        px.iter().filter(|&&p| p & 0x00ff_ffff == 0x0b57d0).count()
    };
    assert_eq!(blue(&mut b), 0);
    b.key(Key::Tab);
    let at_box = blue(&mut b);
    b.key(Key::Tab);
    let at_button = blue(&mut b);
    assert!(at_box > 40 && at_button > at_box, "{at_box} {at_button}");
}

#[test]
fn enter_in_a_field_that_is_partly_or_not_at_all_in_view_sends_and_stops_nothing() {
    let filler = "<p>rad</p>".repeat(60);
    for over in [0, 500, 520, 535, 545, 700] {
        for method in ["get", "post"] {
            let page = format!(
                "<div style='height:{over}px'></div><form action='/s' method={method}>\
                 <input name=q></form>{filler}"
            );
            let mut b = with_page(&page);
            let i = b.first(Kind::Web);
            let r = b.app.layout.rects[i];
            let id = b.nodes()[i].id;
            // Gone to by the keyboard, and then turned away from.
            b.key(Key::Tab);
            b.write("hei");
            b.app.input(Input::Scroll {
                x: r.x + 300,
                y: r.y + 100,
                dy: if over < 100 { 900 } else { -900 },
            });
            settle(&mut b);
            b.key(Key::Enter);
            settle(&mut b);
            assert_eq!(b.app.stopped(), None, "{over} {method}");
            let disk = b.machine.0.borrow();
            let asked = disk.fetches.last().cloned().unwrap_or_default();
            let want = match method {
                "get" => "http://fjell.no/s?q=hei",
                _ => "http://fjell.no/s",
            };
            assert_eq!(asked, want, "{over} {method} {id}");
        }
    }
}

#[test]
fn an_area_turned_to_its_end_lets_the_page_turn_on() {
    let lines: String = (0..40).map(|n| format!("linje{n}\n")).collect();
    let filler = "<p>rad</p>".repeat(60);
    let mut b = with_page(&format!("<textarea rows=4>{lines}</textarea>{filler}"));
    let i = b.first(Kind::Web);
    let (r, id) = (b.app.layout.rects[i], b.nodes()[i].id);
    for _ in 0..4 {
        b.app.input(Input::Scroll {
            x: r.x + 40,
            y: r.y + 30,
            dy: 400,
        });
        settle(&mut b);
    }
    let gone = b.app.scrolled.iter().find(|s| s.0 == id).map_or(0, |s| s.1);
    assert!(gone > 300, "{gone}");
}

#[test]
fn enter_on_a_box_or_a_choice_sends_and_leaves_them_as_they_are() {
    let page = "<form action='/s'><input type=checkbox name=c><select name=v><option>a</option>\
        <option>b</option></select><input type=radio name=r value=1><input name=t value='x&#10;y'>\
        <button>Go</button></form>";
    for tabs in [1, 2, 3] {
        let mut b = with_page(page);
        for _ in 0..tabs {
            b.key(Key::Tab);
        }
        if tabs == 2 {
            b.key(Key::Down);
        }
        b.key(Key::Enter);
        settle(&mut b);
        let choice = if tabs == 2 { "b" } else { "a" };
        assert_eq!(
            last_fetch(&b),
            format!("http://fjell.no/s?v={choice}&t=xy"),
            "{tabs}"
        );
    }
}

/// The open list's frame and its marked and first seen rows.
fn list(b: &Bench) -> Option<(zelqa_gfx::Rect, usize, usize)> {
    let (w, h, k) = b.app.size;
    let menu = b.app.menu.as_ref()?;
    Some((menu.frame(w, h, k), menu.on, menu.first))
}

/// The middle of row `n` of those seen in the open list.
fn row(b: &Bench, n: i32) -> (i32, i32) {
    let (r, ..) = list(b).expect("an open list");
    (r.x + r.w / 2, r.y + 4 + 16 + 32 * n)
}

fn land() -> String {
    let many: String = (0..60)
        .map(|n| format!("<option>Land{n}</option>"))
        .collect();
    format!(
        "<form action='/s'><select name=l><option>Velg</option><option disabled>ikke</option>\
         <option>Åland</option>{many}</select> <button>Go</button></form>"
    )
}

#[test]
fn a_press_on_a_choice_opens_its_list_and_a_press_takes_from_it() {
    let mut b = with_page(&land());
    assert!(list(&b).is_none());
    tap(&mut b, 0);
    let (r, on, first) = list(&b).expect("the list");
    assert_eq!((on, first), (0, 0));
    assert!(r.y >= 0 && r.y + r.h <= b.app.size.1, "{r:?}");
    // What cannot be taken is not taken; the list stays open.
    let off = row(&b, 1);
    b.click_at(off);
    assert!(list(&b).is_some());
    b.key(Key::Escape);
    assert!(list(&b).is_none());
    tap(&mut b, 0);
    let third = row(&b, 2);
    b.click_at(third);
    settle(&mut b);
    assert!(list(&b).is_none());
    assert!(page_text(&b).contains("Åland"), "{}", page_text(&b));
    // A press beside an open list only closes it.
    tap(&mut b, 0);
    b.click_at((5, 5));
    assert!(list(&b).is_none());
    tap(&mut b, 1);
    assert_eq!(last_fetch(&b), "http://fjell.no/s?l=%C3%85land");
}

#[test]
fn a_long_list_is_turned_by_the_wheel_and_gone_through_by_keys() {
    let mut b = with_page(&land());
    b.key(Key::Tab);
    b.write(" ");
    let (r, ..) = list(&b).expect("the list");
    let turn = |b: &mut Bench, dy: i32| {
        b.app.input(Input::Scroll {
            x: r.x + 20,
            y: r.y + 20,
            dy,
        });
    };
    turn(&mut b, 320);
    assert_eq!(list(&b).expect("still open").2, 10);
    turn(&mut b, -9999);
    assert_eq!(list(&b).expect("still open").2, 0);
    b.key(Key::Down);
    assert_eq!(list(&b).unwrap().1, 2, "past the one that cannot be taken");
    b.key(Key::Up);
    assert_eq!(list(&b).unwrap().1, 0);
    b.key(Key::End);
    let (_, on, first) = list(&b).unwrap();
    assert!(on == 62 && first > 30, "{on} {first}");
    b.key(Key::Home);
    assert_eq!(list(&b).unwrap().1, 0);
    b.key(Key::Char('å'));
    assert_eq!(list(&b).unwrap().1, 2);
    b.key(Key::Escape);
    assert!(list(&b).is_none());
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/s?l=Velg");
    // Turned outside it, the list is closed.
    let mut b = with_page(&land());
    tap(&mut b, 0);
    b.app.input(Input::Scroll { x: 1, y: 1, dy: 40 });
    assert!(list(&b).is_none());
}

#[test]
fn the_list_takes_what_is_seen_under_the_pointer_also_when_turned() {
    let mut b = with_page(&land());
    tap(&mut b, 0);
    let (r, ..) = list(&b).expect("the list");
    b.app.input(Input::Scroll {
        x: r.x + 20,
        y: r.y + 20,
        dy: 320,
    });
    let third = row(&b, 2);
    b.pointer(PointerKind::Move, third);
    assert_eq!(list(&b).expect("open").1, 12, "marked under the pointer");
    // A press on the bar turns the list and takes nothing.
    b.click_at((r.x + r.w - 4, r.y + r.h - 6));
    let (_, _, first) = list(&b).expect("still open");
    assert!(first > 10, "{first}");
    b.click_at((r.x + r.w - 4, r.y + 6));
    assert_eq!(list(&b).expect("still open").2, 10);
    let third = row(&b, 2);
    b.click_at(third);
    settle(&mut b);
    tap(&mut b, 1);
    assert_eq!(last_fetch(&b), "http://fjell.no/s?l=Land9");
    // Opened again, it stands at what is taken.
    let mut b = with_page(&land());
    b.key(Key::Tab);
    b.write(" ");
    b.key(Key::End);
    b.key(Key::Enter);
    b.write(" ");
    let (_, on, first) = list(&b).expect("open");
    assert!(on == 62 && first > 30, "{on} {first}");
    // Turned away from the marked one, Enter first shows it.
    b.key(Key::PageUp);
    assert!(list(&b).unwrap().1 < 55);
    b.key(Key::End);
    let (r, ..) = list(&b).unwrap();
    b.app.input(Input::Scroll {
        x: r.x + 20,
        y: r.y + 20,
        dy: -9999,
    });
    b.key(Key::Enter);
    assert!(list(&b).expect("still open").2 > 30);
    b.key(Key::Char('l'));
    assert_eq!(
        list(&b).unwrap().1,
        3,
        "on from the last, round to the first"
    );
    b.key(Key::Char('l'));
    assert_eq!(list(&b).unwrap().1, 4, "and then the next");
}

#[test]
fn the_list_stays_in_the_window_wherever_the_field_is() {
    let filler = "<p>rad</p>".repeat(60);
    for over in [0, 300, 480, 900] {
        let page = format!(
            "<div style='height:{over}px'></div><select name=s>{}</select>{filler}",
            "<option>en</option>".repeat(40)
        );
        for away in [0, 2000] {
            let mut b = with_page(&page);
            b.key(Key::Tab);
            let i = b.first(Kind::Web);
            let r = b.app.layout.rects[i];
            b.app.input(Input::Scroll {
                x: r.x + 500,
                y: r.y + 100,
                dy: away,
            });
            settle(&mut b);
            b.write(" ");
            let (list, ..) = list(&b).expect("the list");
            let (w, h, _) = b.app.size;
            assert!(
                list.x >= 0 && list.y >= 0 && list.x + list.w <= w && list.y + list.h <= h,
                "{over} {away}: {list:?} in {w}x{h}"
            );
        }
    }
    // Near the foot it opens over its field.
    let page = "<div style='height:420px'></div><select><option>a</option><option>b</option>\
        <option>c</option><option>d</option><option>e</option></select>";
    let mut b = with_page(page);
    tap(&mut b, 0);
    let menu = b.app.menu.as_ref().expect("the list").field;
    let (list, ..) = list(&b).unwrap();
    assert!(list.y + list.h <= menu.y, "{list:?} over {menu:?}");
}

#[test]
fn the_list_is_closed_by_what_moves_the_page_and_not_opened_for_what_has_none() {
    let mut b = with_page(&land());
    tap(&mut b, 0);
    b.app.resize(900, 500, 1);
    assert!(list(&b).is_none(), "another size");
    let mut b = with_page(&land());
    tap(&mut b, 0);
    b.ctrl('r');
    settle(&mut b);
    assert!(list(&b).is_none(), "a command");
    for said in ["disabled", "multiple"] {
        let mut b = with_page(&format!("<select {said}><option>a</option></select>"));
        b.key(Key::Tab);
        b.write(" ");
        assert!(list(&b).is_none(), "{said}");
    }
    let mut b = with_page("<select multiple><option>a</option></select>");
    tap(&mut b, 0);
    assert!(list(&b).is_none());
    // A long name is cut with dots and the list stays in the window.
    let long = "veldig ".repeat(60);
    let mut b = with_page(&format!(
        "<select style='width:80px;margin-left:700px'><option>{long}</option></select>"
    ));
    tap(&mut b, 0);
    let (r, ..) = list(&b).expect("the list");
    assert!(r.x >= 0 && r.x + r.w <= b.app.size.0, "{r:?}");
}

#[test]
fn the_list_stands_at_its_field_on_a_turned_page_and_goes_with_the_page() {
    let filler = "<p>rad</p>".repeat(60);
    let page = format!(
        "<div style='height:300px'></div><select><option>a</option><option>b</option></select>\
         <p><a href='/annen'>annen</a></p>{filler}"
    );
    let mut b = with_page(&page);
    let i = b.first(Kind::Web);
    let r = b.app.layout.rects[i];
    b.app.input(Input::Scroll {
        x: r.x + 500,
        y: r.y + 100,
        dy: 200,
    });
    settle(&mut b);
    b.key(Key::Tab);
    b.write(" ");
    let place = {
        let page = b.nodes()[i].page.as_ref().expect("a page");
        page.stops(page_wide(&b, i))[0].0
    };
    let field = b.app.menu.as_ref().expect("the list").field;
    assert_eq!((field.y, field.h), (r.y + place.y - 200, place.h));
    assert_eq!(list(&b).unwrap().0.y, field.y + field.h + 4);
    // A page on its way comes while the list is open.
    let mut b = with_page(&page);
    {
        let mut disk = b.machine.0.borrow_mut();
        disk.slow = "http://fjell.no/annen".into();
        disk.pages
            .insert("http://fjell.no/annen".into(), (200, "<p>Annen</p>".into()));
    }
    follow(&mut b, "/annen");
    b.key(Key::Tab);
    b.key(Key::Tab);
    tap(&mut b, 0);
    assert!(list(&b).is_some(), "open while the other is on its way");
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    assert!(page_text(&b).contains("Annen"), "{}", page_text(&b));
    assert!(list(&b).is_none(), "the list went with its page");
}

#[test]
fn no_name_is_cut_in_a_list_the_window_has_room_for_and_it_is_painted() {
    let mut b = with_page(
        "<style>html { background: #246 }</style>\
         <select style='width:60px'><option>Valg nummer 0</option><option>Valg nummer 1</option>\
         <option>Svalbard og Jan Mayen</option></select>",
    );
    let before = b.picture(dark());
    tap(&mut b, 0);
    let (r, ..) = list(&b).expect("the list");
    let menu = b.app.menu.as_ref().expect("the list");
    let (style, _) = crate::layout::style_of(crate::tree::Look::Normal, 1);
    let room = crate::menu::room_for_name(r.w, 1);
    for (name, _) in &menu.choices {
        assert_eq!(crate::paint::fit(name, &style, room), *name, "in {r:?}");
    }
    let after = b.picture(dark());
    let changed = (r.y..r.y + r.h)
        .flat_map(|y| (r.x..r.x + r.w).map(move |x| (y * W + x) as usize))
        .filter(|&n| before[n] != after[n])
        .count();
    assert!(changed > (r.w * r.h / 2) as usize, "{changed}");
    // The other button only closes it.
    b.pointer(PointerKind::Right, (5, 5));
    assert!(list(&b).is_none());
}

#[test]
fn a_press_takes_the_row_under_it_also_where_every_point_is_two() {
    let mut b = with_page(&land());
    b.app.resize(2 * W, 2 * b.app.size.1, 2);
    settle(&mut b);
    b.key(Key::Tab);
    b.write(" ");
    let (r, ..) = list(&b).expect("the list");
    // The third row, each thirty-two pixels of two.
    b.click_at((r.x + r.w / 2, r.y + 2 * (4 + 2 * 32 + 16)));
    settle(&mut b);
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/s?l=%C3%85land");
}

#[test]
fn a_choice_past_the_end_of_the_list_is_not_opened_and_stays_as_it_is() {
    let many: String = (0..10_001)
        .map(|n| format!("<option>n{n}</option>"))
        .collect();
    let last = many.replace("<option>n10000<", "<option selected>n10000<");
    let mut b = with_page(&format!(
        "<form action='/s'><select name=s>{last}</select></form>"
    ));
    b.key(Key::Tab);
    b.write(" ");
    assert!(list(&b).is_none());
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/s?s=n10000");
}

#[test]
fn a_press_beside_the_list_does_only_that_and_one_on_a_dead_row_nothing() {
    let mut b = with_page(
        "<form action='/s'><select name=s><option>a</option><option disabled>b</option>\
         <option>c</option></select> <button>Go</button></form><p style='margin-top:200px'>\
         <a href='/borte'>borte</a></p>",
    );
    tap(&mut b, 0);
    let fetched = b.machine.0.borrow().fetches.len();
    let link = link_at(&b, "/borte");
    b.click_at(link);
    settle(&mut b);
    assert!(list(&b).is_none());
    assert_eq!(b.machine.0.borrow().fetches.len(), fetched);
    tap(&mut b, 0);
    let dead = row(&b, 1);
    b.click_at(dead);
    assert!(list(&b).is_some(), "a dead row");
    let (r, ..) = list(&b).unwrap();
    b.click_at((r.x + r.w / 2, r.y + 1));
    assert!(list(&b).is_some(), "the edge");
    // Tab takes the marked one; the arrows of a closed choice stop at its ends.
    b.key(Key::Down);
    b.key(Key::Tab);
    settle(&mut b);
    tap(&mut b, 1);
    assert_eq!(last_fetch(&b), "http://fjell.no/s?s=c");
    let mut b = with_page(
        "<form action='/s'><select name=s><option>a</option><option>c</option></select>\
         <button>Go</button></form>",
    );
    b.key(Key::Tab);
    b.key(Key::Down);
    b.key(Key::Down);
    b.key(Key::Enter);
    settle(&mut b);
    assert_eq!(last_fetch(&b), "http://fjell.no/s?s=c");
}

#[test]
fn a_list_over_its_field_touches_it_and_a_field_turned_away_comes_back() {
    let page = "<div style='height:420px'></div><select><option>a</option><option>b</option>\
        <option>c</option><option>d</option><option>e</option></select>";
    let mut b = with_page(page);
    tap(&mut b, 0);
    let field = b.app.menu.as_ref().expect("the list").field;
    let (r, ..) = list(&b).unwrap();
    assert_eq!(r.y + r.h, field.y - 4);
    let filler = "<p>rad</p>".repeat(60);
    for (over, turn) in [(300, 2000), (900, 0)] {
        let page = format!(
            "<div style='height:{over}px'></div><select><option>a</option></select>{filler}"
        );
        let mut b = with_page(&page);
        b.key(Key::Tab);
        let i = b.first(Kind::Web);
        let view = b.app.layout.rects[i];
        b.app.input(Input::Scroll {
            x: view.x + 500,
            y: view.y + 100,
            dy: if turn == 0 { -5000 } else { turn },
        });
        settle(&mut b);
        b.write(" ");
        let field = b.app.menu.as_ref().expect("the list").field;
        assert!(
            field.y >= view.y && field.y + field.h <= view.y + view.h,
            "{over} {turn}: {field:?} in {view:?}"
        );
    }
}

#[test]
fn the_mark_is_painted_on_its_row_also_when_the_list_is_turned() {
    let mut b = with_page(&land());
    tap(&mut b, 0);
    let (r, ..) = list(&b).expect("the list");
    b.app.input(Input::Scroll {
        x: r.x + 20,
        y: r.y + 20,
        dy: 320,
    });
    let third = row(&b, 2);
    b.pointer(PointerKind::Move, third);
    let px = b.picture(dark());
    let at = |n: i32| px[((r.y + 4 + 32 * n + 3) * W + r.x + 40) as usize];
    assert!(at(2) != at(1) && at(1) == at(3), "{:x} {:x}", at(1), at(2));
}

#[test]
fn a_list_stays_at_its_field_when_the_page_is_laid_out_again_under_it() {
    // A field that is higher while it has the keyboard moves those after it.
    let css = "<style>input{height:20px}input:focus{height:80px}</style>";
    let mut b = with_page(&format!(
        "{css}<input><br><select><option>a</option></select>"
    ));
    tap(&mut b, 0);
    tap(&mut b, 1);
    let field = b.app.menu.as_ref().expect("the list").field;
    let i = b.first(Kind::Web);
    let stops = b.nodes()[i].page.as_ref().unwrap().stops(page_wide(&b, i));
    assert_eq!(field.y, b.app.layout.rects[i].y + stops[1].0.y);
    // A picture that comes late leaves the list open, and at its field.
    let mut b = nett();
    {
        let mut disk = b.machine.0.borrow_mut();
        let page = "<!doctype html><img src='r.png'><br><select><option>a</option></select>";
        disk.pages.insert(SKJEMA.into(), (200, page.into()));
        disk.pages
            .insert("http://fjell.no/r.png".into(), (200, "bilde".into()));
        disk.slow = "http://fjell.no/r.png".into();
    }
    visit(&mut b, SKJEMA);
    let stops = {
        let i = b.first(Kind::Web);
        b.nodes()[i].page.as_ref().unwrap().stops(page_wide(&b, i))
    };
    tap(&mut b, stops.len() - 1);
    let before = b.app.menu.as_ref().expect("the list").field;
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    settle(&mut b);
    let after = b.app.menu.as_ref().expect("still open").field;
    let i = b.first(Kind::Web);
    let stops = b.nodes()[i].page.as_ref().unwrap().stops(page_wide(&b, i));
    let place = stops[stops.len() - 1].0;
    assert_eq!(after.x, b.app.layout.rects[i].x + place.x);
    assert_eq!(after.y, b.app.layout.rects[i].y + place.y);
    assert!(after != before, "the picture moved it: {before:?}");
}

#[test]
fn a_page_that_only_sends_on_is_followed_without_a_click() {
    let mut b = nett();
    let put = |address: &str, body: &str| {
        let page = (200, body.to_string());
        b.machine.0.borrow_mut().pages.insert(address.into(), page);
    };
    // As the search engine sends on to what was chosen.
    let on = |to: &str| {
        format!(
            "<script>x()</script><noscript><meta http-equiv=refresh content='0;URL={to}'></noscript>"
        )
    };
    put("https://s.no/l", &on("https://s.no/m"));
    put("https://s.no/m", &on("/mal"));
    put("https://s.no/mal", "<p>Fremme</p>");
    // One that shows something of its own is left to be read, and so is one that
    // would take the reader from a sealed page to an open one.
    put(
        "https://s.no/les",
        "<meta http-equiv=refresh content='30;url=/mal'><p>Les dette</p>",
    );
    put("https://s.no/ned", &on("http://s.no/mal"));
    put("https://s.no/rund", &on("https://s.no/rund2"));
    put("https://s.no/rund2", &on("https://s.no/rund"));
    b.machine.0.borrow_mut().kind = "text/html".into();
    visit(&mut b, "s.no/l");
    assert_eq!(page_text(&b), "Fremme");
    assert_eq!(b.field_text(), "https://s.no/mal");
    for (address, text) in [
        ("s.no/les", "Les dette"),
        ("s.no/ned", "Siden sender deg videre hit"),
    ] {
        visit(&mut b, address);
        assert_eq!(page_text(&b), text, "{address}");
    }
    // Two that send to each other are not followed for ever.
    let before = b.machine.0.borrow().fetches.len();
    visit(&mut b, "s.no/rund");
    assert_eq!(b.machine.0.borrow().fetches.len() - before, 6);
    assert_eq!(page_text(&b), "Siden sender deg videre hit");
}

#[test]
fn a_line_grows_across_the_page_while_it_is_on_its_way() {
    let mut b = shown("<p>x</p>");
    assert_eq!(b.app.loading(), 0);
    b.machine.0.borrow_mut().slow = "https://fjell.no/treg".into();
    visit(&mut b, "fjell.no/treg");
    b.app.tick();
    let first = b.app.loading();
    assert!(first > 0 && b.texts().iter().all(|t| !t.starts_with("Henter")));
    b.machine.0.borrow_mut().far = 70;
    b.app.tick();
    assert_eq!(b.app.loading(), 70);
    assert!(b.app.is_stale(), "the longer line is drawn");
    // It does not go back, and it is gone when the page has come.
    b.machine.0.borrow_mut().far = 20;
    let signal = dark().signal;
    let px = b.picture(dark());
    let top = b.app.layout.rects[b.first(Kind::Web)];
    // The window the test draws may be narrower than the app's: count what of the
    // line falls inside it.
    let line = &px[(top.y * W) as usize..][..W as usize];
    let want = u32::from_be_bytes([0, signal.r, signal.g, signal.b]);
    let lit = line.iter().filter(|&&c| c & 0x00ff_ffff == want).count() as i32;
    let long = (top.w * 70 / 100).min(W);
    assert!((lit - long).abs() <= 1, "{lit} of {long}");
    assert_eq!(b.app.loading(), 70);
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    assert_eq!(b.app.loading(), 0);
}

#[test]
fn why_a_page_did_not_come_is_said() {
    let mut b = nett();
    // What the machine gives when nothing came: no status, and the reason.
    let why = (0, "tjeneren avslo den sikre forbindelsen (TLS)".to_string());
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("https://lukket.no".into(), why);
    visit(&mut b, "lukket.no");
    b.shows("Fikk ikke hentet https://lukket.no: tjeneren avslo den sikre forbindelsen (TLS).");
    assert!(page_text(&b).is_empty(), "the reason is no page");
}

#[test]
fn a_page_with_something_to_see_or_that_waits_is_not_jumped_past() {
    let mut b = nett();
    let on = "<meta http-equiv=refresh content='0;url=/mal'>";
    let pages = [
        ("bilde", format!("{on}<img src=/a.png alt=''>")),
        (
            "skjema",
            format!("{on}<form action=/x><input type=submit></form>"),
        ),
        (
            "lenge",
            "<meta http-equiv=refresh content='600;url=/mal'>".to_string(),
        ),
        ("ord", format!("{on}<p>Les dette f&oslash;rst</p>")),
    ];
    for (name, body) in &pages {
        let page = (200, body.clone());
        b.machine
            .0
            .borrow_mut()
            .pages
            .insert(format!("https://s.no/{name}"), page);
    }
    b.machine.0.borrow_mut().kind = "text/html".into();
    for (name, _) in &pages {
        visit(&mut b, &format!("s.no/{name}"));
        assert_eq!(b.field_text(), format!("https://s.no/{name}"), "{name}");
    }
    assert!(
        !b.machine
            .0
            .borrow()
            .fetches
            .iter()
            .any(|f| f == "https://s.no/mal")
    );
}

#[test]
fn the_line_stays_until_the_page_has_its_style() {
    let mut b = shown("<p>x</p>");
    b.machine.0.borrow_mut().slow = "https://fjell.no/treg.css".into();
    let page = (
        200,
        "<link rel=stylesheet href=/treg.css><p>Fremme</p>".to_string(),
    );
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("https://fjell.no/s".into(), page);
    visit(&mut b, "fjell.no/s");
    b.app.tick();
    assert!(b.app.loading() >= 90, "{}", b.app.loading());
    b.machine.0.borrow_mut().slow.clear();
    settle(&mut b);
    assert_eq!(b.app.loading(), 0);
}

#[test]
fn an_error_page_and_a_page_that_names_itself_are_not_followed() {
    let mut b = nett();
    let pages = [
        (
            "borte",
            404,
            "<meta http-equiv=refresh content='0;url=/mal'>",
        ),
        (
            "selv",
            200,
            "<meta http-equiv=refresh content='0;url=/selv'>",
        ),
    ];
    for (name, status, body) in pages {
        let page = (status, body.to_string());
        let mut disk = b.machine.0.borrow_mut();
        disk.pages.insert(format!("https://s.no/{name}"), page);
        disk.kind = "text/html".into();
    }
    for (name, _, _) in pages {
        visit(&mut b, &format!("s.no/{name}"));
    }
    let disk = b.machine.0.borrow();
    let times = |url: &str| disk.fetches.iter().filter(|f| *f == url).count();
    assert_eq!(times("https://s.no/mal"), 0);
    assert_eq!(times("https://s.no/selv"), 1);
}

#[test]
fn an_address_that_cannot_be_fetched_is_not_given_an_old_reason() {
    let mut b = nett();
    let page = (0, "tjeneren avslo (TLS)".to_string());
    let address = "https://lukket.no/".to_string();
    b.machine.0.borrow_mut().pages.insert(address.clone(), page);
    visit(&mut b, &address);
    assert!(b.texts().iter().any(|t| t.contains("avslo")));
    b.machine.0.borrow_mut().refuses = true;
    visit(&mut b, "https://nekt.no/");
    assert!(
        !b.texts().iter().any(|t| t.contains("avslo")),
        "{:?}",
        b.texts()
    );
    assert!(
        b.texts().iter().any(|t| t.contains("ikke gyldig")),
        "{:?}",
        b.texts()
    );
}

#[test]
fn a_new_page_has_a_line_from_the_start() {
    let mut b = shown("<p>x</p>");
    b.machine.0.borrow_mut().slow = "https://fjell.no/treg.css".into();
    let page = (
        200,
        "<link rel=stylesheet href=/treg.css><p>Fremme</p>".to_string(),
    );
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("https://fjell.no/s".into(), page);
    visit(&mut b, "fjell.no/s");
    assert!(b.app.loading() >= 90, "{}", b.app.loading());
    {
        let mut disk = b.machine.0.borrow_mut();
        disk.slow = "https://fjell.no/neste".into();
        disk.far = 12;
    }
    visit(&mut b, "fjell.no/neste");
    b.app.tick();
    assert_eq!(b.app.loading(), 12);
}

#[test]
fn empty_stand_ins_for_what_scripts_would_bring_are_said_once() {
    let boxes = "<div class='_skeleton_1a_1'><div class=t></div></div>\
        <skeleton-loader><div></div></skeleton-loader>"
        .repeat(30);
    let words = |script: &str| {
        let body = std::format!(
            "<!doctype html><style>div{{height:100px}}</style>{script}<p>Øverst</p>{boxes}\
             <div class=skeleton>Har ord</div><p>Nederst</p>"
        );
        let page = crate::web::Page::new(&body, "https://s.no/");
        let layout = page.laid(800);
        let said = layout.paints.iter().filter_map(|p| match p {
            zelqa_browser::layout::Paint::Text { text, .. } => Some(text.as_str()),
            _ => None,
        });
        (said.collect::<Vec<_>>().join(" "), layout.height)
    };
    let (said, high) = words("<script></script>");
    assert_eq!(said.matches("skript").count(), 1, "{said}");
    for kept in ["Øverst", "Har ord", "Nederst"] {
        assert!(said.contains(kept), "{said}");
    }
    assert!(high < 600, "{high}");
    // A page without scripts keeps what it has, whatever it calls it.
    let (said, high) = words("");
    assert!(!said.contains("skript"), "{said}");
    assert!(high > 3000, "{high}");
}

#[test]
fn what_only_sounds_like_a_stand_in_is_left_and_a_hidden_one_says_nothing() {
    let painted = |body: &str| {
        let body = std::format!(
            "<!doctype html><style>.skeleton{{display:none}}.tall{{height:400px}}\
             div{{background:#123456}}</style><script></script>{body}"
        );
        let page = crate::web::Page::new(&body, "https://s.no/");
        let layout = page.laid(800);
        let said = layout.paints.iter().filter_map(|p| match p {
            zelqa_browser::layout::Paint::Text { text, .. } => Some(text.as_str()),
            _ => None,
        });
        (
            said.collect::<Vec<_>>().join(" "),
            layout.height,
            layout.paints.len(),
        )
    };
    // A page that is whole, with its stand-ins hidden, says nothing of scripts.
    for hidden in [
        "<div class=skeleton></div>",
        "<div class='chart-skeleton d-none'></div>",
        "<div class=shimmer style='display:none'></div>",
    ] {
        let (said, _, _) = painted(&std::format!("<p>Alt</p>{hidden}"));
        assert_eq!(said, "Alt", "{hidden}");
    }
    // What holds something to see or press, or only sounds like one, is let be.
    for kept in [
        "<a href=/ class='logo shimmer'><svg width=20 height=20><rect width=20 height=20/></svg></a>",
        "<div class='hero has-shimmer tall'></div>",
        "<div class='no-skeleton tall'></div>",
        "<div class='skeleton-loaded tall'></div>",
        "<div class='shimmer tall'><video></video></div>",
    ] {
        // Words of its own, or the page is said to show nothing without scripts.
        let (said, _, painted) = painted(&std::format!("<p>Alt</p>{kept}"));
        assert_eq!(said, "Alt", "{kept}");
        assert!(painted > 0, "{kept}");
    }
    // An effect inside what is to be pressed, and a few stand-ins, are not spoken of.
    let (said, _, _) = painted("<button><span class=shimmer></span>Kjøp</button>");
    assert_eq!(said, "Kjøp");
    // One the style made tall takes no room.
    let (said, high, _) = painted("<p>Alt</p><div class='a-skeleton tall'></div>");
    assert_eq!(said, "Alt");
    assert!(high < 100, "{high}");
}

/// Where in the window the words that begin so are painted on the page.
fn words_at(b: &Bench, begin: &str) -> (i32, i32) {
    let i = b.first(Kind::Web);
    let page = b.nodes()[i].page.as_ref().expect("a page");
    let laid = page.laid(page_wide(b, i));
    let found = laid.paints.iter().find_map(|p| match p {
        Paint::Text {
            text, x, baseline, ..
        } if text.starts_with(begin) => Some((*x, *baseline)),
        _ => None,
    });
    let (x, y) = found.expect(begin);
    let r = b.app.layout.rects[i];
    (r.x + x + 3, r.y + y - 3)
}

/// A page with scripts, after they have run for `ms` milliseconds.
fn waited(b: &mut Bench, ms: i64) {
    for _ in 0..ms / 10 {
        b.wait(10);
    }
}

#[test]
fn scripts_of_a_page_make_it_fetch_and_answer_a_press() {
    let mut b = nett();
    let put = |url: &str, body: &str| {
        let page = (200, body.to_string());
        b.machine.0.borrow_mut().pages.insert(url.into(), page);
    };
    put("https://s.no/data.json", r#"{"navn":["Kari","Ola"]}"#);
    put(
        "https://s.no/del.js",
        "export const hils = n => `Hei ${n}`;",
    );
    put(
        "https://s.no/side.js",
        "document.querySelector('h1').textContent = 'Fra fil';",
    );
    put(
        "https://s.no/start",
        "<title>Før</title><h1>Uten</h1><ul id=l></ul><button id=k>Tell 0</button>\
         <p id=t></p><script src=side.js></script><script type=module>\
         import { hils } from './del.js'; document.title = 'Etter';\
         const { navn } = await (await fetch('data.json')).json();\
         l.append(...navn.map(n => Object.assign(document.createElement('li'), { textContent: hils(n) })));\
         let n = 0; k.onclick = () => { k.textContent = `Tell ${++n}`; };\
         setTimeout(() => { t.textContent = 'Senere'; }, 300);</script>",
    );
    visit(&mut b, "s.no/start");
    waited(&mut b, 200);

    let said = page_text(&b);
    for want in ["Fra fil", "Hei Kari", "Hei Ola", "Tell 0"] {
        assert!(said.contains(want), "{want}: {said}");
    }
    assert!(!said.contains("Senere"), "{said}");
    let title = b.nodes()[b.first(Kind::Web)]
        .page
        .as_ref()
        .map(|p| p.title());
    assert!(
        remembered(&b, "sist").contains("\tEtter"),
        "{:?} {title:?}",
        remembered(&b, "sist")
    );
    waited(&mut b, 400);
    assert!(page_text(&b).contains("Senere"));
    for _ in 0..2 {
        let at = words_at(&b, "Tell");
        b.click_at(at);
        waited(&mut b, 200);
    }
    assert!(page_text(&b).contains("Tell 2"), "{}", page_text(&b));
}

#[test]
fn what_a_script_changes_elsewhere_moves_all_it_measures_at_once() {
    let page = "<style>body { margin: 0 } .b p { width: 70px }</style><div id=a></div><p id=p>x</p>\
                <div style='display: flex; width: 300px'><i id=i style='width: 100px'></i><b id=b style='flex: 1'></b></div><u></u>\
                <script>addEventListener('load', () => { const at = id => document.getElementById(id).getBoundingClientRect();\
                const said = [at('b').width], st = document.createElement('style');\
                st.textContent = '#p { width: 50px; margin: 0 }'; document.head.append(st); said.push(at('p').width, at('p').top);\
                document.getElementById('a').style.height = '100px'; said.push(at('p').top);\
                document.getElementById('i').style.width = '40px'; said.push(at('b').width);\
                st.sheet.insertRule('#p { width: 60px }', 1); said.push(at('p').width);\
                const own = new CSSStyleSheet(); own.replaceSync('#p { width: 65px }'); document.adoptedStyleSheets = [own]; said.push(at('p').width);\
                document.adoptedStyleSheets = []; st.remove(); document.body.className = 'b'; said.push(at('p').width);\
                document.querySelector('u').textContent = said.join(' '); });</script>";
    let mut b = nett();
    let file = (200, page.to_string());
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("https://s.no/flytt".into(), file);
    visit(&mut b, "s.no/flytt");
    waited(&mut b, 200);
    let said = page_text(&b);
    assert!(said.contains("200 50 0 100 260 60 65 70"), "{said}");
}

#[test]
fn scripts_are_told_what_the_tracks_of_a_grid_came_to() {
    let page = "<style>body { margin: 0 } div { display: grid } b { height: 20px }</style>\
                <div id=a style='width: 500px; gap: 10px; grid-template-columns: repeat(auto-fill, minmax(100px, 1fr))'><b></b><b></b><b></b><b></b><b></b></div>\
                <div id=e style='width: 300px; grid-template-columns: 50px 50px'><div id=f style='grid-column: span 2; grid-template-columns: subgrid'><b></b></div></div>\
                <div id=g style='display: none; grid-template-columns: 1fr 2fr'></div><p></p>\
                <script>const is = id => { const c = getComputedStyle(document.getElementById(id)); return c.gridTemplateColumns + ' / ' + c.gridTemplateRows; };\
                const said = [is('a'), is('f'), is('g')]; document.getElementById('a').style.width = '250px'; said.push(is('a'));\
                document.querySelector('p').textContent = said.join('; ');</script>";
    let mut b = nett();
    let file = (200, page.to_string());
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("https://s.no/spor".into(), file);
    visit(&mut b, "s.no/spor");
    waited(&mut b, 200);
    let said = page_text(&b);
    let want = "117.5px 117.5px 117.5px 117.5px / 20px 20px; subgrid [] [] [] / 20px; \
                1fr 2fr / none; 120px 120px / 20px 20px 20px";
    assert!(said.contains(want), "{said}");
}

#[test]
fn scripts_are_told_how_things_look_and_how_large_they_are() {
    let page = "<style>body { margin: 0 } b { color: rgb(1, 2, 3) } i { padding: 0 3px }\
                .s { position: relative; margin: 10px; border: 2px solid; width: 50%; height: 40px }\
                .s p { position: absolute; left: 5px; top: 6px; width: 200px; height: 90px; margin: 0 }</style>\
                <div><b>ord</b> <i>to</i></div><div class=s><p>x</p></div><u></u>\
                <script>const all = document.querySelectorAll('div, b, i, p, u'), one = e => getComputedStyle(e).color + getComputedStyle(e).display;\
                const [d, b, i, s, p] = all, each = [...all].map(one), again = [...all].map(one);\
                const r = b.getBoundingClientRect(), q = i.getBoundingClientRect();\
                const said = [each[1], each[2], each.join() === again.join(), r.width > 10 && r.width < 60, q.left > r.right, r.height > 10,\
                  s.clientWidth - s.offsetWidth, s.clientLeft, s.scrollHeight, p.offsetLeft, p.offsetTop, p.offsetParent === s, getComputedStyle(s).height, getComputedStyle(p).left];\
                b.style.width = '9px'; b.style.display = 'block'; said.push(b.offsetWidth);\
                document.querySelector('u').textContent = said.join(' ');</script>";
    let mut b = nett();
    let file = (200, page.to_string());
    b.machine
        .0
        .borrow_mut()
        .pages
        .insert("https://s.no/mal".into(), file);
    visit(&mut b, "s.no/mal");
    waited(&mut b, 200);
    let said = page_text(&b);
    let want =
        "rgb(1, 2, 3)inline rgb(0, 0, 0)inline true true true true -4 2 96 5 6 true 40px 5px 9";
    assert!(said.contains(want), "{said}");
}

#[test]
fn scripts_scroll_what_is_in_a_box_as_they_do_elsewhere() {
    // The answer is that of Chromium for the same page.
    let want = "278 108 308 208 0 | 50 -50 184 | 170 | 0 | 10 20 | 10 30 | 140 240 20 | 0 | 140 | 166 | \
                170 | 0 | 30 10 60 20 | 368 | 260 | rullet 260 true false | 260 140 -260";
    let mut b = nett();
    let file = (200, include_str!("../testdata/roll.html").to_string());
    let machine = &b.machine.0;
    machine
        .borrow_mut()
        .pages
        .insert("https://s.no/roll".into(), file);
    visit(&mut b, "s.no/roll");
    waited(&mut b, 400);
    let said = page_text(&b);
    let bare = |text: &str| text.split_whitespace().collect::<String>();
    assert!(bare(&said).contains(&bare(want)), "{said}");
}

#[test]
fn a_part_of_a_page_is_scrolled_by_the_wheel_the_keys_and_what_is_gone_to() {
    let rows = |of: &str| {
        (1..60).fold(String::new(), |all, n| {
            std::format!("{all}<p><a href='/{of}{n}' id={of}{n}>{of} {n}</a></p>")
        })
    };
    let page = std::format!(
        "<style>html, body {{ height: 100%; margin: 0 }} #app {{ display: flex; height: 100% }}\
         aside {{ width: 150px; overflow-y: auto }} main {{ flex: 1; overflow-y: auto }}</style>\
         <div id=app><aside>{}</aside><main><a href='#rad40'>ned</a>{}</main></div>\
         <script>let n = 0; document.querySelector('aside').onscroll = e => {{ document.title = 'rullet ' + ++n + ' ' + e.target.scrollTop; }};</script>",
        rows("side"),
        rows("rad")
    );
    let mut b = nett();
    let machine = &b.machine.0;
    machine
        .borrow_mut()
        .pages
        .insert("https://s.no/app".into(), (200, page));
    visit(&mut b, "s.no/app");
    waited(&mut b, 200);
    let i = b.first(Kind::Web);
    let r = b.app.layout.rects[i];
    let gone = |b: &Bench| {
        let i = b.first(Kind::Web);
        let page = b.nodes()[i].page.as_ref().expect("a page");
        let laid = page.laid(page_wide(b, i));
        (laid.areas[0].gone.1, laid.areas[1].gone.1, laid.height)
    };
    let high = r.h;
    assert_eq!(gone(&b), (0, 0, high), "the page is as high as its window");
    let wheel = |b: &mut Bench, x: i32, dy: i32| {
        let (x, y) = (r.x + x, r.y + 100);
        b.app.input(Input::Scroll { x, y, dy });
        waited(b, 60);
    };
    // Each by itself, and the scripts hear of it once.
    wheel(&mut b, 50, 120);
    assert_eq!(gone(&b), (120, 0, high));
    let title = |b: &Bench| b.nodes()[i].page.as_ref().map(|p| p.title());
    assert_eq!(title(&b).as_deref(), Some("rullet 1 120"));
    wheel(&mut b, 400, 90);
    assert_eq!(gone(&b), (120, 90, high));
    // The keys go to the largest.
    b.click_at((r.x + r.w - 40, r.y + 40));
    b.key(Key::Down);
    assert_eq!(gone(&b).1, 130);
    b.key(Key::End);
    let most = gone(&b).1;
    assert!(most > 1000, "{most}");
    b.key(Key::Home);
    assert_eq!(gone(&b).1, 0);
    // The bar beside it is drawn with the pointer.
    let bar = (r.x + r.w - 5, r.y + 6);
    b.pointer(PointerKind::Down, bar);
    b.pointer(PointerKind::Move, (bar.0 - 30, bar.1 + 100));
    let drawn = gone(&b).1;
    assert!((most / 6..most / 3).contains(&drawn), "{drawn} of {most}");
    b.pointer(PointerKind::Up, (bar.0 - 30, bar.1 + 100));
    b.pointer(PointerKind::Move, (bar.0 - 30, bar.1 + 200));
    assert_eq!(gone(&b).1, drawn);
    b.key(Key::Home);
    // A press is on what is seen there, not on what was.
    let under = |b: &Bench, x: i32, y: i32| {
        let page = b.nodes()[i].page.as_ref().expect("a page");
        let mut stops = page.stops(page_wide(b, i)).into_iter();
        let found = stops.find(|s| s.0.contains(x, y));
        found.map(|s| std::format!("{:?}", s.1))
    };
    let seen: Vec<_> = (100..160).filter_map(|y| under(&b, 20, y)).collect();
    assert!(!seen.is_empty() && !seen[0].contains("side1\""), "{seen:?}");
    // A link to a place in it goes there, and Tab brings along what it goes to.
    follow(&mut b, "#rad40");
    assert!(gone(&b).1 > 500, "{:?}", gone(&b));
    b.click_at((r.x + r.w - 40, r.y + 40));
    for _ in 0..58 {
        b.key(Key::Tab);
    }
    assert!(gone(&b).0 > 500, "{:?}", gone(&b));
}

#[test]
fn a_site_remembers_its_reader_also_when_the_browser_is_started_again() {
    let mut b = nett();
    {
        let mut disk = b.machine.0.borrow_mut();
        let mut put = |url: &str, body: &str| {
            disk.pages.insert(url.into(), (200, body.into()));
        };
        put(
            "https://klubb.no/inn",
            "<p id=p></p><script>localStorage.setItem('farge', 'blå\\nog\\tgrå'); localStorage.vekk = 1; delete localStorage.vekk;\
             sessionStorage.setItem('kurv', '3'); document.cookie = 'lys=mork; max-age=1000';\
             fetch('/data').then(r => { p.textContent = `kun:${document.cookie}:${r.headers.get('set-cookie')}`; });</script>",
        );
        put("https://klubb.no/data", "ok");
        put(
            "https://klubb.no/hjem",
            "<p id=p></p><a href=https://annen.no/>ut</a><script>p.textContent = [document.cookie, localStorage.getItem('farge') === 'blå\\nog\\tgrå',\
             localStorage.length, sessionStorage.getItem('kurv')].join('|');</script><img src=https://sporer.no/x.png>",
        );
        put(
            "https://annen.no/",
            "<p id=p></p><a href=https://klubb.no/hjem>hjem</a><script>p.textContent = `annen:${document.cookie}:${localStorage.length}`;\
             fetch('https://klubb.no/data', { credentials: 'include' });</script>",
        );
        let mut wants = |url: &str, said: &str| {
            disk.wants.insert(url.into(), said.into());
        };
        wants(
            "https://klubb.no/inn",
            "okt=hemmelig; HttpOnly; Secure; Max-Age=5000; SameSite=Lax",
        );
        wants(
            "https://klubb.no/data",
            "streng=1; SameSite=Strict; Max-Age=5000",
        );
        wants(
            "https://sporer.no/x.png",
            "sporing=1; Max-Age=5000; Secure; SameSite=None",
        );
    }
    let told = |b: &Bench, url: &str| -> Vec<String> {
        let disk = b.machine.0.borrow();
        let own = disk.told.iter().filter(|t| t.0 == url);
        own.map(|t| t.1.clone()).collect()
    };
    visit(&mut b, "https://klubb.no/inn");
    waited(&mut b, 1500);
    // Scripts see neither what is hidden from them nor the server's own words.
    let said = page_text(&b);
    assert!(said.contains("kun:lys=mork; streng=1:null"), "{said}");
    assert_eq!(
        told(&b, "https://klubb.no/data"),
        ["okt=hemmelig; lys=mork"]
    );
    visit(&mut b, "https://klubb.no/hjem");
    waited(&mut b, 200);
    let said = page_text(&b);
    assert!(said.contains("lys=mork; streng=1|true|1|3"), "{said}");

    let mut b = started_again(b);
    b.machine.0.borrow_mut().told.clear();
    visit(&mut b, "https://klubb.no/hjem");
    waited(&mut b, 200);
    let said = page_text(&b);
    assert!(said.contains("lys=mork; streng=1|true|1|"), "{said}");
    assert!(
        !said.contains("|3"),
        "what is for one sitting ends with it: {said}"
    );
    let all = "okt=hemmelig; lys=mork; streng=1";
    assert_eq!(told(&b, "https://klubb.no/hjem"), [all]);
    // One who only has a picture on the page is told nothing, however often.
    assert!(
        told(&b, "https://sporer.no/x.png")
            .iter()
            .all(String::is_empty)
    );

    // Another site sees nothing of it, may not ask in the reader's name, and one led back
    // by it is known, but for what is only for the site itself.
    follow(&mut b, "https://annen.no/");
    waited(&mut b, 200);
    assert!(page_text(&b).contains("annen::0"), "{}", page_text(&b));
    assert_eq!(told(&b, "https://klubb.no/data"), [""]);
    b.machine.0.borrow_mut().told.clear();
    follow(&mut b, "https://klubb.no/hjem");
    waited(&mut b, 200);
    assert_eq!(
        told(&b, "https://klubb.no/hjem"),
        ["okt=hemmelig; lys=mork"]
    );

    // And all is forgotten when the reader wants it so.
    let mut b = started_again(b);
    // It is at the foot of the start page.
    let (x, y, dy) = (400, 400, 400);
    b.app.input(Input::Scroll { x, y, dy });
    b.click("Logg ut av alle nettsider …");
    waited(&mut b, 50);
    // Not before one has said yes to it.
    b.click("Avbryt");
    waited(&mut b, 50);
    let has = b
        .machine
        .0
        .borrow()
        .files
        .keys()
        .any(|f| f.contains("lager-"));
    assert!(has, "nothing is forgotten yet");
    b.click("Logg ut av alle nettsider …");
    waited(&mut b, 50);
    b.click("Logg ut");
    waited(&mut b, 50);
    b.find(Kind::Button, "Logget ut overalt");
    let left = |b: &Bench| {
        let disk = b.machine.0.borrow();
        let names = disk.files.iter().filter(|f| !f.1.is_empty());
        names
            .filter(|f| f.0.contains("lager-") || f.0.contains("kapsler"))
            .count()
    };
    assert_eq!(left(&b), 0);
    b.machine.0.borrow_mut().told.clear();
    visit(&mut b, "https://klubb.no/hjem");
    waited(&mut b, 200);
    assert_eq!(told(&b, "https://klubb.no/hjem"), [""]);
    assert!(page_text(&b).contains("|false|0|"), "{}", page_text(&b));
}

/// What sites keep, over a disk of its own: a change is given to `keep`, and written when
/// it is due.
fn kept_on(machine: &Machine) -> crate::keep::Kept {
    let mut disk = machine.0.borrow_mut();
    for folder in ["/n", "/n/data"] {
        if !disk.folders.iter().any(|f| f == folder) {
            disk.folders.push(folder.into());
        }
    }
    crate::keep::Kept::new("/n")
}

fn keeps(machine: &Machine, kept: &mut crate::keep::Kept, site: &str, value: &str) {
    let mut system = machine.clone();
    let address = format!("https://{site}/");
    let keeper = kept.keeper(&address, &mut system).expect("a site");
    assert!(keeper.store(true, "n", Some(value)));
}

fn passes(machine: &Machine, kept: &mut crate::keep::Kept, ms: i64) {
    let mut system = machine.clone();
    kept.save(&mut system);
    machine.0.borrow_mut().now_ns += ms * 1_000_000;
    kept.save(&mut system);
}

#[test]
fn what_could_not_be_written_is_written_later() {
    let machine = Machine::default();
    let mut kept = kept_on(&machine);
    keeps(&machine, &mut kept, "a.no", "1");
    machine.0.borrow_mut().full = true;
    passes(&machine, &mut kept, 400);
    assert!(machine.0.borrow().files.is_empty());
    let now = machine.0.borrow().now_ns;
    assert!(
        kept.due(now).is_some_and(|due| due > now),
        "it is tried again"
    );
    machine.0.borrow_mut().full = false;
    passes(&machine, &mut kept, 10_100);
    let file = machine
        .0
        .borrow()
        .files
        .get("/n/data/lager-https-a.no-443")
        .cloned();
    assert_eq!(file.as_deref(), Some(&b"n\t1\n"[..]));
    assert_eq!(kept.due(now), None, "and then it is done");
}

#[test]
fn sites_long_away_make_room_and_the_readers_files_keep_theirs() {
    let machine = Machine::default();
    let mut kept = kept_on(&machine);
    let much = "x".repeat(600_000);
    // By name the first is not the oldest.
    for site in ["m.no", "b.no", "c.no"] {
        keeps(&machine, &mut kept, site, &much);
        passes(&machine, &mut kept, 400);
    }
    let sites = |machine: &Machine| -> Vec<String> {
        let disk = machine.0.borrow();
        let names = disk
            .files
            .keys()
            .filter_map(|n| n.split("lager-https-").nth(1));
        names.map(|n| n.trim_end_matches("-443").into()).collect()
    };
    assert_eq!(sites(&machine), ["b.no", "c.no"]);
    // One with more than its part does not push the others out, and is not left as it was.
    keeps(&machine, &mut kept, "b.no", &much.repeat(3));
    passes(&machine, &mut kept, 400);
    assert_eq!(sites(&machine), ["c.no"]);
}

/// What the tabs say, from the left; nothing when there is only one.
fn tabs(b: &Bench) -> Vec<String> {
    let buttons = b.nodes().iter().filter(|n| n.kind == Kind::Button);
    let names = buttons.filter_map(|n| n.text.strip_prefix("fane:"));
    names.map(String::from).collect()
}

#[test]
fn each_tab_has_its_own_page_as_it_was_left() {
    let mut b = nett();
    let form = "<title>Skjema</title><input name=n><p id=p>0</p>\
        <script>let n = 0; document.querySelector('input').oninput = () => { p.textContent = ++n; };</script>";
    let (one, two) = ("https://a.no/en", "https://b.no/to");
    for (url, page) in [(one, form), (two, "<title>To</title><p>Den andre</p>")] {
        let page = (200, page.to_string());
        b.machine.0.borrow_mut().pages.insert(url.into(), page);
    }
    visit(&mut b, one);
    waited(&mut b, 200);
    assert!(tabs(&b).is_empty(), "one page needs no tabs");
    b.key(Key::Tab);
    b.write("hei");
    waited(&mut b, 200);
    assert!(page_text(&b).contains('3'), "{}", page_text(&b));
    b.ctrl('t');
    settle(&mut b);
    assert_eq!(tabs(&b), ["Skjema", "*Ny fane"]);
    visit(&mut b, two);
    assert_eq!(tabs(&b), ["Skjema", "*To"]);
    assert!(page_text(&b).contains("Den andre"));
    let before = b.machine.0.borrow().fetches.len();
    press(&mut b, "fane:Skjema");
    waited(&mut b, 200);
    assert_eq!(tabs(&b), ["*Skjema", "To"]);
    assert_eq!(b.field_text(), one);
    let text = page_text(&b);
    assert!(text.contains("hei") && text.contains('3'), "{text}");
    assert_eq!(
        b.machine.0.borrow().fetches.len(),
        before,
        "nothing is fetched"
    );
    // The history is that of the tab: the other one was opened empty.
    b.app.input(Input::Key(
        Key::Tab,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    ));
    settle(&mut b);
    assert_eq!(tabs(&b), ["Skjema", "*To"]);
    // The one beside it is shown when it is closed, and the last one is made empty.
    b.ctrl('w');
    settle(&mut b);
    assert!(tabs(&b).is_empty());
    assert_eq!(b.field_text(), one);
}

#[test]
fn a_link_may_ask_for_a_tab_of_its_own() {
    for (at, script) in [
        ("https://a.no/s", ""),
        ("https://a.no/t", "<script>1</script>"),
    ] {
        let mut b = nett();
        let page = format!("<title>A</title><a href=b target=_blank>Videre</a>{script}");
        for (url, page) in [
            (at, page.as_str()),
            ("https://a.no/b", "<title>B</title><p>Der"),
        ] {
            let page = (200, page.to_string());
            b.machine.0.borrow_mut().pages.insert(url.into(), page);
        }
        visit(&mut b, at);
        waited(&mut b, 100);
        b.key(Key::Tab);
        b.key(Key::Enter);
        settle(&mut b);
        waited(&mut b, 100);
        assert_eq!(tabs(&b), ["A", "*B"]);
        assert_eq!(b.field_text(), "https://a.no/b");
        assert!(
            b.nodes()
                .iter()
                .any(|n| n.text == "tegn:tilbake" && n.is_off())
        );
    }
}

#[test]
fn one_need_not_wait_for_a_page_that_does_not_come() {
    let mut b = nett();
    visit(&mut b, FORSIDE);
    b.machine.0.borrow_mut().slow = "http://fjell.no/treg".into();
    visit(&mut b, "http://fjell.no/treg");
    assert!(b.nodes().iter().all(|n| n.text != "tegn:oppdater"));
    press(&mut b, "tegn:stopp");
    let last = b.machine.0.borrow().fetches.len() as u32 - 1;
    assert_eq!(b.machine.0.borrow().cancelled, [last]);
    assert!(b.nodes().iter().all(|n| n.text != "tegn:stopp"));
    let said = b
        .nodes()
        .iter()
        .any(|n| n.text.contains("Fikk ikke hentet"));
    assert!(!said, "one knows why it did not come");
    assert!(page_text(&b).contains("Blåbærturen"));
    // Nor when something else is asked for: what comes late takes no one's place.
    visit(&mut b, "http://fjell.no/treg");
    let kart = "http://fjell.no/kart/topp.html?lag=1";
    visit(&mut b, kart);
    let late = (200, "<p>For sent</p>".to_string());
    let disk = b.machine.0.clone();
    disk.borrow_mut()
        .pages
        .insert("http://fjell.no/treg".into(), late);
    disk.borrow_mut().slow.clear();
    settle(&mut b);
    assert!(page_text(&b).contains("Toppen"));
    assert_eq!(b.field_text(), kart);
}

#[test]
fn what_is_written_on_the_start_page_is_an_address() {
    let mut b = nett();
    b.write(FORSIDE);
    b.key(Key::Enter);
    settle(&mut b);
    assert!(page_text(&b).contains("Blåbærturen"));
}

/// Small pages with what Chromium says of them beside them: where each element is, to a
/// pixel. The files are made with the letters of `assets/fonts/inter`, so that words are as
/// wide in both.
#[test]
fn elements_stand_where_other_browsers_have_them() {
    const LOOK: &str = "<style>@font-face{font-family:T;src:url(/T.otf)}*{font-family:T!important}</style>\
        <script>addEventListener('load',()=>setTimeout(()=>{const go=(e,p)=>{const r=e.getBoundingClientRect();\
        console.log([p,e.localName,r.x+scrollX,r.y+scrollY,r.width,r.height].join(' '));\
        if(e.localName=='svg'||e.localName=='select')return;let n=0;for(const k of e.children)go(k,p+'.'+n++)};\
        go(document.body,'b');console.log('OVER')},700))</script>";
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/places");
    let font = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/fonts/inter/Inter-Regular.otf"
    );
    let font = std::fs::read(font).unwrap();
    let mut wrong = Vec::new();
    let mut seen = 0;
    for name in [
        "fields", "tables", "lines", "lists", "items", "marks", "ruby", "shade",
    ] {
        let page = std::fs::read_to_string(std::format!("{folder}/{name}.html")).unwrap();
        let said = std::fs::read_to_string(std::format!("{folder}/{name}.txt")).unwrap();
        let page = std::format!("{page}{LOOK}");
        let mut lines: Vec<String> = Vec::new();
        let mut probe = crate::Probe::new(&page, "http://x.test/side", (1280, 800));
        probe.run(
            6000.0,
            &mut |ask| {
                if let Some(name) = ask.url.strip_prefix("skrift:") {
                    let world = concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../assets/fonts/noto-world/"
                    );
                    let file = std::fs::read(std::format!("{world}{name}")).ok()?;
                    return Some((200, Vec::new(), file));
                }
                match ask.url.ends_with("/T.otf") {
                    true => Some((200, Vec::new(), font.clone())),
                    false => Some((404, Vec::new(), Vec::new())),
                }
            },
            &mut |_, line| {
                lines.push(line.to_string());
                line == "OVER"
            },
        );
        for row in said.lines().filter(|r| !r.starts_with('#')) {
            let parts = |row: &str| -> Vec<f32> {
                let all = row.split(' ').skip(2);
                all.filter_map(|v| v.parse().ok()).collect()
            };
            let path = row.split(' ').next().unwrap();
            let own = lines.iter().find(|l| l.split(' ').next() == Some(path));
            let own = own.map_or(Vec::new(), |l| parts(l));
            let near = |(a, b): (&f32, &f32)| (a - b).abs() <= 1.1;
            seen += 1;
            if own.len() != 4 || !parts(row).iter().zip(&own).all(near) {
                wrong.push(std::format!("{name}: {row} | {own:?}"));
            }
        }
    }
    assert!(seen > 250, "{seen}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Lines round boxes, between the cells of tables and between columns are painted as in
/// Chromium, pixel by pixel. The pages have no words in them.
#[test]
fn lines_are_painted_as_in_other_browsers() {
    const SIDE: usize = 420;
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/painted");
    // Where two lines meet at a slant the corner is softened there, and not here.
    for (name, most) in [("lines", 56)] {
        let page = std::fs::read_to_string(std::format!("{folder}/{name}.html")).unwrap();
        let said = std::fs::read_to_string(std::format!("{folder}/{name}.txt")).unwrap();
        let mut want: Vec<Vec<u32>> = Vec::new();
        for row in said.lines() {
            if let Some(n) = row.strip_prefix('=') {
                let last = want.last().unwrap().clone();
                want.extend((0..n.parse::<usize>().unwrap()).map(|_| last.clone()));
                continue;
            }
            let runs = row.split(' ').flat_map(|run| {
                let (ink, count) = run.split_once('*').unwrap();
                let ink = u32::from_str_radix(ink, 16).unwrap();
                (0..count.parse::<usize>().unwrap()).map(move |_| ink)
            });
            want.push(runs.collect());
        }
        assert_eq!((want.len(), want[0].len()), (SIDE, SIDE));
        let size = (SIDE as i32, SIDE as i32);
        let mut probe = crate::Probe::new(&page, "http://x.test/side", size);
        probe.run(1000.0, &mut |_| None, &mut |_, _| false);
        let mut px = std::vec![0u32; SIDE * SIDE];
        let mut c = Canvas::new(&mut px, SIDE as u32, SIDE as u32).unwrap();
        probe.draw(&mut c);
        if let Ok(to) = std::env::var("DUMP") {
            let head = std::format!("P6 {SIDE} {SIDE} 255\n").into_bytes();
            let all = px.iter().flat_map(|p| p.to_be_bytes().into_iter().skip(1));
            std::fs::write(to, head.into_iter().chain(all).collect::<Vec<u8>>()).unwrap();
        }
        let far = |a: u32, b: u32| {
            let part = |v: u32, n: u32| (v >> (8 * n) & 255) as i32;
            (0..3).any(|n| (part(a, n) - part(b, n)).abs() > 40)
        };
        let mut wrong = Vec::new();
        for (y, row) in want.iter().enumerate() {
            for (x, &ink) in row.iter().enumerate() {
                let own = px[y * SIDE + x] & 0xff_ffff;
                if far(own, ink) {
                    wrong.push((x, y, std::format!("{own:06x} {ink:06x}")));
                }
            }
        }
        assert!(
            wrong.len() <= most,
            "{name}: {} {:?}",
            wrong.len(),
            wrong
                .iter()
                .step_by(wrong.len() / 60 + 1)
                .collect::<Vec<_>>()
        );
    }
}

/// Many small layouts, most of them made up at random, where Chromium has them: tables,
/// grids, what floats, lines and columns. See the note in the folder.
#[test]
fn small_layouts_are_as_in_other_browsers() {
    const HEAD: &str = "<!doctype html><meta charset=utf-8><style>@font-face{font-family:TT;src:url(/T.otf)}\
        body{margin:0;font:16px/20px TT}b{display:inline-block;background:#ccc}\
        .c{width:400px;display:flow-root;position:relative;margin-bottom:20px}</style><body>";
    const TAIL: &str = "<script>addEventListener('load',()=>setTimeout(()=>{\
        for(const c of document.querySelectorAll('.c')){const o=c.getBoundingClientRect();\
        const a=[...c.querySelectorAll('*')].filter(e=>!/^(COL|COLGROUP|BR|WBR|SPAN)$/.test(e.tagName)).map(e=>{\
        const q=e.getBoundingClientRect();return e.tagName+':'+[q.x-o.x,q.y-o.y,q.width,q.height].map(v=>Math.round(v*10)/10).join(',')});\
        console.log(c.id+' '+o.height+' '+a.join(' '))}console.log('OVER')},300))</script>";
    let root = env!("CARGO_MANIFEST_DIR");
    let font = std::format!("{root}/../../assets/fonts/inter/Inter-Regular.otf");
    let font = std::fs::read(font).unwrap();
    let numbers = |said: &str| -> Vec<f32> {
        let all = said.split([' ', ',', ':']);
        all.filter_map(|v| v.parse().ok()).collect()
    };
    let (mut wrong, mut seen, mut known) = (Vec::new(), 0, 0);
    for name in ["hand", "table", "grid", "flow", "lines"] {
        let all = std::fs::read_to_string(std::format!("{root}/testdata/cases/{name}.txt"));
        let all = all.unwrap();
        let cases: Vec<(&str, &str)> = all
            .split("\n\n")
            .filter_map(|c| c.split_once('\n'))
            .collect();
        let mut page = String::from(HEAD);
        for (n, (case, _)) in cases.iter().enumerate() {
            let case = case.trim_start_matches("# ");
            page += &std::format!("<div class=c id=c{n}>{case}</div>\n");
        }
        page += TAIL;
        let mut lines: Vec<String> = Vec::new();
        let mut probe = crate::Probe::new(&page, "http://x.test/side", (1280, 800));
        probe.run(
            6000.0,
            &mut |ask| match ask.url.ends_with("/T.otf") {
                true => Some((200, Vec::new(), font.clone())),
                false => Some((404, Vec::new(), Vec::new())),
            },
            &mut |_, line| {
                lines.push(line.to_string());
                line == "OVER"
            },
        );
        for (n, (case, said)) in cases.iter().enumerate() {
            let id = std::format!("c{n} ");
            let own = lines.iter().find_map(|l| l.strip_prefix(&id));
            let (own, said) = (numbers(own.unwrap_or("")), numbers(said));
            seen += 1;
            let near = |(a, b): (&f32, &f32)| (a - b).abs() <= 1.6;
            let right = own.len() == said.len() && own.iter().zip(&said).all(near);
            if case.starts_with('#') {
                known += 1;
                if right {
                    wrong.push(std::format!("{name}: right by now, so not `#`: {case}"));
                }
            } else if !right {
                wrong.push(std::format!("{name}: {case}\n  {said:?}\n  {own:?}"));
            }
        }
    }
    // What is known to be wrong is said, and may only grow fewer.
    assert!(known <= 28, "{known}");
    assert!(seen > 550, "{seen}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
