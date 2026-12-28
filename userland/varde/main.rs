// SPDX-License-Identifier: Apache-2.0
//! One Varde app in a process of its own. The display service starts it, invites it to a
//! Gate and tells it what the user does; the app's pictures go back in shared memory the
//! display made. `arg0` says which app.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use core::cell::RefCell;
use alloc::vec::Vec;
use zelqa_design::Appearance;
use zelqa_gfx::Canvas;
use zelqa_rt::{
    SYS_INITRD_READ, syscall,
    alarm, clock, exit_now, gate_create, host, mem_map, mem_unmap, pending, recv_handle,
    say, send, send_handle, share, uptime_ns, yield_now,
};
use zelqa_varde::{
    App, Entry, Input, Key, Mods, PointerKind, Status, System, WebAnswer, WebRequest,
};
use zelqa_window::{FromApp, MOST_SAID, Pointer, ToApp, field, key, said, setting};

/// The apps this program carries, by number, and how wide and high each would like the
/// inside of its window to be. A height of 0 means as high as its views are.
const APPS: [(&[u8], i32, i32); 8] = [
    (
        include_bytes!("../../apps/kalkulator/kalkulator.zel"),
        320,
        0,
    ),
    (include_bytes!("../../apps/filer/filer.zel"), 860, 560),
    (
        include_bytes!("../../apps/innstillinger/innstillinger.zel"),
        760,
        520,
    ),
    (include_bytes!("../../apps/editor/editor.zel"), 640, 420),
    (include_bytes!("../../apps/bilder/bilder.zel"), 720, 480),
    (include_bytes!("../../apps/terminal/terminal.zel"), 640, 460),
    (include_bytes!("../../apps/system/system.zel"), 720, 520),
    (include_bytes!("../../apps/nett/nett.zel"), 880, 620),
];
/// The browser's number among the apps.
const BROWSER: u64 = 7;
/// Where the picture is mapped, clear of the program and its heap.
const PICTURE_VA: u64 = 0x40_0000_0000 + 0x1800_0000;

mod files;
mod machine;
mod web;

/// The desktop's settings as last heard, by their keys.
type Settings = Rc<RefCell<[u32; setting::NAMES.len()]>>;

/// The texts the settings app has been told, by their names.
type Texts = Rc<RefCell<Vec<(String, String)>>>;

/// What the machine does for the app.
struct Machine {
    web: web::Web,
    display: u64,
    settings: Settings,
    texts: Texts,
}

impl System for Machine {
    fn font(&mut self, name: &str) -> Option<Vec<u8>> {
        // The largest of them is well under this.
        let mut data = alloc::vec![0u8; 1 << 20];
        let path = format!("skrifter/{name}");
        let size = syscall(
            SYS_INITRD_READ,
            path.as_ptr() as u64,
            path.len() as u64,
            data.as_mut_ptr() as u64,
            data.len() as u64,
        );
        if failed(size) {
            say(&format!("app: no font {name}\n"));
            return None;
        }
        data.truncate(size as usize);
        Some(data)
    }
    fn setting(&mut self, name: &str) -> String {
        // What runs is asked for by name; only the system app is answered.
        match name {
            "maskin.tid" => return format!("{}", uptime_ns()),
            "maskin.kjerner" => return format!("{}", zelqa_rt::online_cpus()),
            "maskin.prosesser" => return machine::processes(),
            _ => {}
        }
        match setting::key(name) {
            Some(key) => self
                .settings
                .borrow()
                .get(usize::from(key))
                .map(|v| format!("{v}"))
                .unwrap_or_default(),
            None => {
                let texts = self.texts.borrow();
                let known = texts.iter().find(|(known, _)| known == name);
                known.map(|(_, text)| text.clone()).unwrap_or_default()
            }
        }
    }
    fn set_setting(&mut self, name: &str, value: &str) -> bool {
        // A name or a password goes over as it is, in pieces.
        let text = match name {
            "konto.navn" => Some(field::NAME),
            "konto.passord" => Some(field::PASSWORD),
            "konto.epost" => Some(field::EMAIL),
            "konto.kode" => Some(field::CODE),
            "konto.gammelt" => Some(field::OLD),
            "nett.navn" => Some(field::NETWORK),
            "nett.passord" => Some(field::NETWORK_PASSWORD),
            _ => None,
        };
        if let Some(field) = text {
            return value.len() <= MOST_SAID
                && said(field, value.as_bytes())
                    .all(|m| !failed(send(self.display, &m.encode())));
        }
        let (Some(key), Ok(value)) = (setting::key(name), value.parse()) else {
            return false;
        };
        if failed(send(self.display, &FromApp::Set { key, value }.encode())) {
            return false;
        }
        if let Some(known) = self.settings.borrow_mut().get_mut(usize::from(key)) {
            *known = value;
        }
        true
    }
    fn wall_ms(&self) -> i64 {
        clock().map_or(0, |s| (s * 1000) as i64)
    }
    fn monotonic_ns(&self) -> i64 {
        uptime_ns() as i64
    }
    fn log(&mut self, line: &str) {
        say("app: ");
        say(line);
        say("\n");
    }
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        files::read(path)
    }
    fn fetch(&mut self, request: WebRequest) -> Option<u32> {
        self.web.fetch(request)
    }
    fn progress(&mut self, number: u32) -> u8 {
        self.web.progress(number)
    }
    fn fetched(&mut self, number: u32) -> Option<Result<WebAnswer, ()>> {
        self.web.fetched(number)
    }
    fn cancel(&mut self, number: u32) {
        self.web.cancel(number);
    }
    fn usage(&mut self, what: i32) -> i64 {
        machine::usage(what)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), Status> {
        files::write(path, data)
    }
    fn remove(&mut self, path: &str) -> Result<(), Status> {
        files::remove(path)
    }
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, Status> {
        files::list(path)
    }
    fn make_folder(&mut self, path: &str) -> Result<(), Status> {
        files::make_folder(path)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status> {
        files::rename(from, to)
    }
}

/// The shared memory the pictures go into.
struct Picture {
    w: u32,
    h: u32,
    scale: i32,
    dark: bool,
    contrast: bool,
}

impl Picture {
    fn pixels(&self) -> &'static mut [u32] {
        let len = self.w as usize * self.h as usize;
        // SAFETY: the display made the memory for `w` by `h` pixels and it is mapped
        // here until the next one comes; this Task has one Weave and draws from it only.
        unsafe { core::slice::from_raw_parts_mut(PICTURE_VA as *mut u32, len) }
    }
}

fn key_of(code: u32) -> Option<Key> {
    Some(match code {
        key::ENTER => Key::Enter,
        key::TAB => Key::Tab,
        key::ESCAPE => Key::Escape,
        key::BACKSPACE => Key::Backspace,
        key::DELETE => Key::Delete,
        key::LEFT => Key::Left,
        key::RIGHT => Key::Right,
        key::UP => Key::Up,
        key::DOWN => Key::Down,
        key::HOME => Key::Home,
        key::END => Key::End,
        key::PAGE_UP => Key::PageUp,
        key::PAGE_DOWN => Key::PageDown,
        other => Key::Char(char::from_u32(other)?),
    })
}

fn must(ok: bool, what: &str) {
    if !ok {
        say("app: ");
        say(what);
        say("\n");
        exit_now(1)
    }
}

fn failed(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

/// The number the display gives the program that is to be the screen reader.
const READER: u64 = 100;
/// The number this program takes to carry one question to the account service and its
/// answer back. What it is asked and what it is told are the desktop's to judge.
const ACCOUNT: u64 = 101;
/// The longest answer that is handed back.
const MOST_ANSWERED: usize = 4096;

fn ask_the_service(display: u64) -> ! {
    let events = gate_create();
    let theirs = share(events);
    must(!failed(events) && !failed(theirs), "no gate");
    let hello = FromApp::Hello {
        width: 0,
        height: 0,
    };
    let sent = send_handle(display, &hello.encode(), theirs);
    must(!failed(sent), "the display is gone");
    // The question: the address on the first line, then the body.
    let mut told = zelqa_window::Told::default();
    let mut message = [0u8; 32];
    let question = loop {
        let mut handle = 0;
        let n = recv_handle(events, &mut message, &mut handle);
        must(!failed(n), "the gate is gone");
        let Some(ToApp::Report { last, len, data }) = ToApp::decode(&message[..n as usize]) else {
            continue;
        };
        if let Some(text) = told.take(last, &data[..usize::from(len)]) {
            break text;
        }
    };
    let (url, body) = question.split_once('\n').unwrap_or((&question, ""));
    let mut web = web::Web::default();
    let number = web.fetch(zelqa_varde::WebRequest {
        method: "POST".into(),
        url: url.into(),
        headers: alloc::vec![("Content-Type".into(), "application/json".into())],
        body: body.as_bytes().to_vec(),
        cookies: None,
    });
    let answer = number.and_then(|number| {
        loop {
            // The fetch gives up by itself after a while.
            if let Some(done) = web.fetched(number) {
                break done.ok().filter(|answer| answer.status != 0);
            }
            must(alarm(events, 20_000_000) == 0, "no alarm");
            recv_handle(events, &mut message, &mut 0);
        }
    });
    // "0" when nothing came; else the status, and what was said.
    let mut reply = alloc::vec::Vec::new();
    match answer {
        Some(answer) => {
            reply.extend_from_slice(alloc::format!("{}\n", answer.status).as_bytes());
            let said = &answer.body[..answer.body.len().min(MOST_ANSWERED)];
            reply.extend_from_slice(said);
        }
        None => reply.extend_from_slice(b"0\n"),
    }
    for piece in zelqa_window::described(&reply) {
        must(
            !failed(send(display, &piece.encode())),
            "the display is gone",
        );
    }
    exit_now(0)
}

/// Asks the display for what is on the screen and says it, line by line. There is no
/// voice yet: the lines go to the log, where the test of the reader finds them. Only the
/// program the display started as its reader is answered.
fn read_the_screen(display: u64) -> ! {
    let events = gate_create();
    let theirs = share(events);
    must(!failed(events) && !failed(theirs), "no gate");
    let hello = FromApp::Hello {
        width: 0,
        height: 0,
    };
    let sent = send_handle(display, &hello.encode(), theirs);
    must(!failed(sent), "the display is gone");
    must(
        !failed(send(display, &FromApp::Read.encode())),
        "the display is gone",
    );
    let mut told = zelqa_window::Told::default();
    let mut message = [0u8; 32];
    loop {
        let mut handle = 0;
        let n = recv_handle(events, &mut message, &mut handle);
        must(!failed(n), "the gate is gone");
        let Some(ToApp::Report { last, len, data }) = ToApp::decode(&message[..n as usize]) else {
            continue;
        };
        if let Some(text) = told.take(last, &data[..usize::from(len)]) {
            for line in text.lines() {
                say(&alloc::format!("reader: {line}\n"));
            }
            say("reader: done\n");
            exit_now(0)
        }
    }
}

/// How long a new app waits to be invited.
const INVITE_NS: u64 = 10_000_000_000;

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    // An app runs confined. If it can start a program it is not, and it does not go on.
    must(
        zelqa_rt::spawn("varde.elf", 0, 0) == zelqa_rt::ERR_DENIED,
        "not confined",
    );
    // The parent invites this Task right after starting it, but on a busy machine it may
    // be a while before the parent runs again: wait by the clock, not by a count of tries.
    let deadline = uptime_ns().saturating_add(INVITE_NS);
    let mut display = host();
    while failed(display) && uptime_ns() < deadline {
        yield_now();
        display = host();
    }
    must(!failed(display), "nobody invited it");

    if a0 == READER {
        read_the_screen(display);
    }
    if a0 == ACCOUNT {
        ask_the_service(display);
    }

    let settings = Settings::new(RefCell::new([0; setting::NAMES.len()]));
    let texts = Texts::default();
    let mut told = zelqa_window::Told::default();
    let (package, width, wanted) = APPS.get(a0 as usize).copied().unwrap_or((&[], 320, 0));
    // The browser is confined to a folder of its own, made the first time.
    let home = if a0 == BROWSER {
        // Varde puts the app's name in the path to its own files.
        for folder in ["", "/Nettleser", "/Nettleser/data"] {
            let _ = files::make_folder(&alloc::format!("/home/.nett{folder}"));
        }
        "/home/.nett"
    } else {
        "/home"
    };
    let mut app = match App::load(
        package,
        home,
        Box::new(Machine {
            web: web::Web::default(),
            display,
            settings: settings.clone(),
            texts: texts.clone(),
        }),
    ) {
        Ok(app) => app,
        Err(why) => {
            say(&why);
            exit_now(1)
        }
    };
    app.start();
    let height = if wanted > 0 {
        wanted
    } else {
        app.resize(width, 4000, 1);
        app.natural_height().clamp(80, 4000)
    };

    let events = gate_create();
    let theirs = share(events);
    must(!failed(events) && !failed(theirs), "no gate");
    let hello = FromApp::Hello {
        width: width as u16,
        height: height as u16,
    };
    must(!failed(send_handle(display, &hello.encode(), theirs)), "the display is gone");

    let mut picture: Option<Picture> = None;
    // The display has the last picture and has not said it is done with it.
    let mut showing = false;
    // What the display was last told about a field being written in.
    let mut writing = false;
    let mut message = [0u8; 32];
    loop {
        if let Some(ns) = app.next_due()
            && alarm(events, ns.max(1) as u64) != 0
        {
            say("app: no alarm\n");
        }
        let mut handle = 0;
        let n = recv_handle(events, &mut message, &mut handle);
        must(!failed(n), "the gate is gone");
        match ToApp::decode(&message[..n as usize]) {
            Some(ToApp::Size {
                w,
                h,
                scale,
                dark,
                contrast,
            }) => {
                app.set_appearance(dark);
                // Other colours for the same views: they are only drawn again.
                if picture.as_ref().is_some_and(|p| p.contrast != contrast) {
                    app.redraw();
                    showing = false;
                }
                if handle != 0 {
                    if picture.is_some() {
                        let _ = mem_unmap(PICTURE_VA);
                    }
                    must(mem_map(handle, PICTURE_VA) == 0, "the picture cannot be mapped");
                    let _ = zelqa_rt::close(handle);
                    showing = false;
                }
                let (w, h) = (u32::from(w), u32::from(h));
                let scale = i32::from(scale.clamp(1, 8));
                picture = Some(Picture {
                    w,
                    h,
                    scale,
                    dark,
                    contrast,
                });
                app.resize(w as i32, h as i32, scale);
            }
            Some(ToApp::Pointer { kind, x, y }) => {
                let kind = match kind {
                    Pointer::Move => PointerKind::Move,
                    Pointer::Down => PointerKind::Down,
                    Pointer::Up => PointerKind::Up,
                    Pointer::Right => PointerKind::Right,
                    Pointer::Leave => PointerKind::Leave,
                };
                app.input(Input::Pointer {
                    kind,
                    x: i32::from(x),
                    y: i32::from(y),
                });
            }
            Some(ToApp::Key { code, shift, ctrl }) => {
                if let Some(key) = key_of(code) {
                    let mods = Mods {
                        shift,
                        ctrl,
                        alt: false,
                    };
                    app.input(Input::Key(key, mods));
                }
            }
            Some(ToApp::Caret { on }) => app.show_caret(on),
            Some(ToApp::Wheel { x, y, dy }) => app.input(Input::Scroll {
                x: x.into(),
                y: y.into(),
                dy: dy.into(),
            }),
            Some(ToApp::Shown) => showing = false,
            // A text for the settings app. Only the screen reader is sent the report itself.
            Some(ToApp::Report { last, len, data }) => {
                let whole = told.take(last, &data[..usize::from(len).min(data.len())]);
                if let Some((name, text)) = whole.as_deref().and_then(|w| w.split_once('\n')) {
                    let mut texts = texts.borrow_mut();
                    texts.retain(|(known, _)| known != name);
                    texts.push((name.into(), text.into()));
                    drop(texts);
                    app.refresh();
                }
            }
            Some(ToApp::Describe) => {
                let text = zelqa_varde::a11y::lines(&app.describe());
                for piece in zelqa_window::described(text.as_bytes()) {
                    must(
                        !failed(send(display, &piece.encode())),
                        "the display is gone",
                    );
                }
            }
            Some(ToApp::Setting { key, value }) => {
                if let Some(known) = settings.borrow_mut().get_mut(usize::from(key)) {
                    *known = value;
                }
                app.refresh();
            }
            // The alarm, or nothing that is known.
            None => app.tick(),
        }
        if app.is_writing() != writing {
            writing = app.is_writing();
            must(
                !failed(send(display, &FromApp::Writing { on: writing }.encode())),
                "the display is gone",
            );
        }
        // All that has happened is taken in before it is drawn.
        if pending(events) > 0 {
            continue;
        }
        let Some(p) = &picture else {
            continue;
        };
        if showing || !app.is_stale() {
            continue;
        }
        let base = if p.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        let palette = base.with_contrast(p.contrast).palette();
        if let Some(mut canvas) = Canvas::new(p.pixels(), p.w, p.h) {
            canvas.fill(palette.surface);
            app.draw(&mut canvas, palette);
            must(!failed(send(display, &FromApp::Frame.encode())), "the display is gone");
            showing = true;
        }
    }
}
