// SPDX-License-Identifier: Apache-2.0
//! The apps that run in processes of their own: started when their window opens, told what
//! happens in it, and asked for nothing. This Task never waits for one of them.

use alloc::string::String;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use zelqa_desktop::hosted::{AppEvent, AppPointer};
use zelqa_desktop::{AppId, Desktop, Key};
use zelqa_rt::{
    app_stop, bell, close, gate_create, inspect_grant, invite, net_grant, mem_create, mem_map, mem_unmap,
    pending, recv_handle, say, spawn_confined, try_send, try_send_handle, uptime_ns, usage,
};
use zelqa_window::{FromApp, Pointer, ToApp, key, place, setting};

/// The apps there are processes for: the number each has in `varde.elf`, and what it is
/// started as, the program and the folder that is all it may touch (none here).
pub const HOSTED: [(AppId, u64, &str); 8] = [
    (AppId::Calculator, 0, "varde.elf\0"),
    (AppId::Settings, 2, "varde.elf\0"),
    (AppId::Files, 1, "varde.elf\0/home"),
    (AppId::Editor, 3, "varde.elf\0/home"),
    (AppId::Images, 4, "varde.elf\0/home"),
    (AppId::Terminal, 5, "varde.elf\0/home"),
    (AppId::Monitor, 6, "varde.elf\0"),
    // A folder of its own for what it remembers; it sees nothing else of the user's.
    (AppId::Browser, 7, "varde.elf\0/home/.nett"),
];

/// Where the pictures of the apps are mapped: above the largest the heap can grow to
/// (324 MB from the start) and below the end of what a Task can map (512 MB). Each takes
/// what its window needs.
const PICTURES: (u64, u64) = (0x40_0000_0000 + 0x1480_0000, 0x40_0000_0000 + 0x2000_0000);
/// The largest picture, a window of 3840 by 2400.
const LARGEST: u64 = 36 << 20;
/// Every hosted app at once, and one to spare.
const MAX_CLIENTS: usize = 8;

struct Client {
    app: AppId,
    task: u64,
    /// What the app says comes here.
    from: u64,
    /// Where the kernel says that the app has ended. The app cannot send here.
    ended: u64,
    /// The app is told things here, once it has said hello.
    to: Option<u64>,
    /// Width, height and place of the picture that is mapped.
    picture: Option<(i32, i32, u64)>,
    /// It has a field that is being written in.
    writing: bool,
    /// What it shows, in words, on its way in.
    told: zelqa_window::Told,
    /// A name or a password on its way in, from the settings app.
    typed: zelqa_window::Typed,
    /// What it has not taken yet, with the handle that goes along.
    queue: VecDeque<(ToApp, u64)>,
    /// Since when it has not taken the next message.
    stuck: Option<u64>,
    /// When it was last told how long the machine has run and what memory is used.
    measured: u64,
    /// What it has been told of the settings.
    settings: [Option<u32>; setting::NAMES.len()],
    /// And of the texts, by [`TEXTS`].
    texts: [String; TEXTS.len()],
}

#[derive(Default)]
pub struct Apps {
    clients: Vec<Option<Client>>,
    /// The screen reader, while it runs.
    reader: Option<Reader>,
    /// The one carrying a question to the account service, while it does.
    carrier: Option<Carrier>,
    /// The networks around, as the Wi-Fi driver listed them.
    pub networks: String,
    /// How it stands with the one joined.
    pub standing: String,
    pub wifi_log: String,
}

/// The texts the settings app is told: the e-mail address registered and the networks.
const TEXTS: [&str; 4] = ["epostadresse", "nettverk", "nettstatus", "nettlogg"];

/// The one program that is told what is on the screen. That it may is that this service
/// started it: the report goes to its Gate alone, and no other program can ask.
struct Reader {
    task: u64,
    from: u64,
    ended: u64,
    to: Option<u64>,
    /// The apps whose words the report waits for, and since when.
    waiting: Option<(Vec<AppId>, u64)>,
    queue: VecDeque<ToApp>,
}

struct Carrier {
    task: u64,
    from: u64,
    ended: u64,
    to: Option<u64>,
    queue: VecDeque<ToApp>,
    told: zelqa_window::Told,
    since: u64,
}

/// The number `varde.elf` takes to be the screen reader.
const READER: u64 = 100;
/// The number it takes to carry a question to the account service.
const ACCOUNT: u64 = 101;
/// How long that may take in all; the fetch itself gives up before this.
const ACCOUNT_WAIT_NS: u64 = 45_000_000_000;
/// An app that has not said what it shows within this is left out of the report.
const DESCRIBE_WAIT_NS: u64 = 2_000_000_000;

fn failed(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

fn code_of(k: Key) -> Option<(u32, bool)> {
    let code = match k {
        Key::Char(c) => c as u32,
        Key::Space => ' ' as u32,
        Key::Enter => key::ENTER,
        Key::Tab | Key::Backtab => key::TAB,
        Key::Escape => key::ESCAPE,
        Key::Backspace => key::BACKSPACE,
        Key::Delete => key::DELETE,
        Key::Left => key::LEFT,
        Key::Right => key::RIGHT,
        Key::Up => key::UP,
        Key::Down => key::DOWN,
        Key::Home => key::HOME,
        Key::End => key::END,
        Key::PageUp => key::PAGE_UP,
        Key::PageDown => key::PAGE_DOWN,
        _ => return None,
    };
    Some((code, k == Key::Backtab))
}

/// The pages a picture of `w` by `h` pixels takes.
fn pages(w: i32, h: i32) -> u64 {
    (w.max(0) as u64 * h.max(0) as u64 * 4).div_ceil(4096)
}

impl Client {
    fn tell(&mut self, message: ToApp, handle: u64) {
        match (&message, self.queue.back_mut()) {
            // Only where the pointer is now is of use.
            (
                ToApp::Pointer {
                    kind: Pointer::Move,
                    ..
                },
                Some(last),
            ) if matches!(
                last.0,
                ToApp::Pointer {
                    kind: Pointer::Move,
                    ..
                }
            ) =>
            {
                last.0 = message;
            }
            _ => self.queue.push_back((message, handle)),
        }
        // One that never listens is not kept up with.
        zelqa_window::trim(&mut self.queue);
    }

    fn flush(&mut self) {
        let Some(to) = self.to else {
            return;
        };
        while let Some(&(message, handle)) = self.queue.front() {
            let bytes = message.encode();
            let sent = if handle == 0 {
                try_send(to, &bytes)
            } else {
                try_send_handle(to, &bytes, handle)
            };
            if failed(sent) {
                self.stuck.get_or_insert_with(uptime_ns);
                return;
            }
            self.stuck = None;
            self.queue.pop_front();
        }
    }
}

impl Apps {
    fn find(&mut self, app: AppId) -> Option<(usize, &mut Client)> {
        let mut all = self.clients.iter_mut().enumerate();
        all.find_map(|(i, c)| c.as_mut().filter(|c| c.app == app).map(|c| (i, c)))
    }

    /// The app in front, when it has a field that is being written in.
    pub fn writer(&self, desktop: &Desktop) -> Option<AppId> {
        let workspace = desktop.workspace();
        let front = workspace.active?;
        let window = workspace.windows.iter().find(|w| w.id == front && !w.minimized)?;
        let mut all = self.clients.iter().flatten();
        all.find(|c| c.app == window.app && c.writing).map(|c| c.app)
    }

    /// Tells `app` to show or hide its caret.
    pub fn caret(&mut self, app: AppId, on: bool) {
        if let Some((_, client)) = self.find(app) {
            client.tell(ToApp::Caret { on }, 0);
            client.flush();
        }
    }

    /// Whether something is waiting to be taken, so that somebody should try again soon.
    pub fn waiting(&self) -> bool {
        // The screen reader has more to take, or waits for an app that may never answer.
        let reader = self
            .reader
            .as_ref()
            .is_some_and(|r| r.waiting.is_some() || (r.to.is_some() && !r.queue.is_empty()));
        let carried = self
            .carrier
            .as_ref()
            .is_some_and(|c| c.to.is_some() && !c.queue.is_empty());
        reader || carried || self.clients
            .iter()
            .flatten()
            // One that has not listened for two seconds is not woken for: the next thing
            // that happens offers it again.
            .any(|c| {
                c.to.is_some()
                    && !c.queue.is_empty()
                    && c.stuck.is_none_or(|since| uptime_ns() - since < 2_000_000_000)
            })
    }

    fn start(&mut self, app: AppId, input: u64) -> bool {
        let Some(&(_, number, what)) = HOSTED.iter().find(|h| h.0 == app) else {
            return false;
        };
        if self.clients.iter().flatten().count() >= MAX_CLIENTS {
            return false;
        }
        let (from, ended) = (gate_create(), gate_create());
        if failed(from) || failed(ended) || bell(from, input) != 0 || bell(ended, input) != 0 {
            let _ = (close(from), close(ended));
            return false;
        }
        let task = spawn_confined(what, ended, number);
        if failed(task) || invite(task, from) != 0 {
            if !failed(task) {
                let _ = app_stop(task);
            }
            let _ = (close(from), close(ended));
            return false;
        }
        // The browser is the one that reaches the network.
        if app == AppId::Browser && net_grant(task) != 0 {
            say("display: the browser may not reach the network\n");
        }
        // The system app is the one that shows what runs.
        if app == AppId::Monitor && inspect_grant(task) != 0 {
            say("display: the system app may not look\n");
        }
        let client = Client {
            app,
            task,
            from,
            ended,
            to: None,
            picture: None,
            writing: false,
            told: Default::default(),
            typed: Default::default(),
            queue: VecDeque::new(),
            stuck: None,
            settings: [None; setting::NAMES.len()],
            texts: Default::default(),
            measured: 0,
        };
        match self.clients.iter_mut().find(|c| c.is_none()) {
            Some(free) => *free = Some(client),
            None => self.clients.push(Some(client)),
        }
        true
    }

    /// Lets go of everything that was the app's here.
    fn forget(&mut self, app: AppId) {
        let Some((slot, client)) = self.find(app) else {
            return;
        };
        for (_, handle) in client.queue.drain(..) {
            if handle != 0 {
                let _ = close(handle);
            }
        }
        if let Some(to) = client.to {
            let _ = close(to);
        }
        if let Some((_, _, at)) = client.picture {
            let _ = mem_unmap(at);
        }
        let _ = (close(client.from), close(client.ended));
        self.clients[slot] = None;
    }

    /// A picture of a new size: the memory is made here, so that its size is known.
    fn resize(&mut self, app: AppId, (w, h, k, dark, contrast): (i32, i32, i32, bool, bool)) {
        let others: Vec<(u64, u64)> = self
            .clients
            .iter()
            .flatten()
            .filter(|c| c.app != app)
            .filter_map(|c| c.picture)
            .map(|(w, h, at)| (at, pages(w, h) * 4096))
            .collect();
        let Some((_, client)) = self.find(app) else {
            return;
        };
        let mut handle = 0;
        // A window larger than the largest picture gets one as high as fits; the rest of
        // it stays plain.
        let h = h.min((LARGEST / (w.max(1) as u64 * 4)) as i32);
        if client.picture.map(|p| (p.0, p.1)) != Some((w, h)) {
            if let Some((_, _, at)) = client.picture.take() {
                let _ = mem_unmap(at);
            }
            let size = pages(w, h);
            let Some(at) = place(&others, size * 4096, PICTURES) else {
                say("display: no room for a window\n");
                return;
            };
            handle = mem_create(size);
            if failed(handle) || mem_map(handle, at) != 0 {
                say("display: no memory for a window\n");
                return;
            }
            client.picture = Some((w, h, at));
        }
        // An older size that has not left yet is of no use any more.
        client.queue.retain(|(m, old)| {
            let stale = matches!(m, ToApp::Size { .. });
            if stale && *old != 0 && handle != 0 {
                let _ = close(*old);
            }
            !stale || (handle == 0 && *old != 0)
        });
        client.tell(
            ToApp::Size {
                w: w as u16,
                h: h as u16,
                scale: k as u8,
                dark,
                contrast,
            },
            handle,
        );
    }

    /// Starts the screen reader, unless one is running.
    pub fn start_reader(&mut self, input: u64) -> bool {
        if self.reader.is_some() {
            return false;
        }
        let (from, ended) = (gate_create(), gate_create());
        if failed(from) || failed(ended) || bell(from, input) != 0 || bell(ended, input) != 0 {
            let _ = (close(from), close(ended));
            return false;
        }
        let task = spawn_confined("varde.elf\0", ended, READER);
        if failed(task) || invite(task, from) != 0 {
            if !failed(task) {
                let _ = app_stop(task);
            }
            let _ = (close(from), close(ended));
            return false;
        }
        self.reader = Some(Reader {
            task,
            from,
            ended,
            to: None,
            waiting: None,
            queue: VecDeque::new(),
        });
        true
    }

    /// Hears the screen reader, and sends it the report once the apps have spoken.
    pub fn serve_reader(&mut self, desktop: &mut Desktop) {
        let Some(reader) = &mut self.reader else {
            return;
        };
        if pending(reader.ended) > 0 {
            let _ = (close(reader.from), close(reader.ended));
            if let Some(to) = reader.to {
                let _ = close(to);
            }
            self.reader = None;
            return;
        }
        let mut asked = false;
        for _ in 0..4 {
            if pending(reader.from) == 0 {
                break;
            }
            let mut message = [0u8; 32];
            let mut handle = 0;
            let n = recv_handle(reader.from, &mut message, &mut handle);
            if failed(n) {
                break;
            }
            match FromApp::decode(&message[..n as usize]) {
                Some(FromApp::Hello { .. }) if reader.to.is_none() => {
                    reader.to = (handle != 0).then_some(handle);
                }
                Some(FromApp::Read) => asked = true,
                _ => {}
            }
        }
        if asked {
            let open: Vec<AppId> = self
                .clients
                .iter()
                .flatten()
                .filter(|c| c.to.is_some())
                .map(|c| c.app)
                .collect();
            for &app in &open {
                desktop.ask_description(app);
            }
            if let Some(reader) = &mut self.reader {
                reader.waiting = Some((open, uptime_ns()));
            }
        }
        let Some(reader) = &mut self.reader else {
            return;
        };
        let clients = &self.clients;
        if let Some((apps, since)) = &mut reader.waiting {
            // One that has ended has nothing more to say.
            apps.retain(|app| clients.iter().flatten().any(|c| c.app == *app));
            if apps.is_empty() || uptime_ns().saturating_sub(*since) > DESCRIBE_WAIT_NS {
                let mut text = alloc::string::String::new();
                for line in desktop.a11y() {
                    text.push_str(&line);
                    text.push('\n');
                }
                reader.queue.extend(zelqa_window::report(text.as_bytes()));
                reader.waiting = None;
            }
        }
        if let Some(to) = reader.to {
            while let Some(message) = reader.queue.front() {
                if failed(try_send(to, &message.encode())) {
                    break;
                }
                reader.queue.pop_front();
            }
        }
    }

    /// Sends the desktop's next question to the account service by a confined process
    /// of its own, and hands the answer back. `true` when the desktop heard something.
    pub fn serve_account(&mut self, desktop: &mut Desktop, input: u64) -> bool {
        if self.carrier.is_none() {
            let Some((url, body)) = desktop.account_request() else {
                return false;
            };
            let (from, ended) = (gate_create(), gate_create());
            let belled = !failed(from) && !failed(ended) && bell(from, input) == 0;
            let task = match belled && bell(ended, input) == 0 {
                true => spawn_confined("varde.elf\0", ended, ACCOUNT),
                false => u64::MAX,
            };
            if failed(task) || invite(task, from) != 0 || net_grant(task) != 0 {
                if !failed(task) {
                    let _ = app_stop(task);
                }
                let _ = (close(from), close(ended));
                desktop.account_reply(0, b"");
                return true;
            }
            let question = alloc::format!("{url}\n{body}");
            self.carrier = Some(Carrier {
                task,
                from,
                ended,
                to: None,
                queue: zelqa_window::report(question.as_bytes()).collect(),
                told: Default::default(),
                since: uptime_ns(),
            });
            return false;
        }
        let Some(carrier) = &mut self.carrier else {
            return false;
        };
        let mut answer = None;
        for _ in 0..256 {
            if answer.is_some() || pending(carrier.from) == 0 {
                break;
            }
            let mut message = [0u8; 32];
            let mut handle = 0;
            let n = recv_handle(carrier.from, &mut message, &mut handle);
            if failed(n) {
                break;
            }
            match FromApp::decode(&message[..n as usize]) {
                Some(FromApp::Hello { .. }) if carrier.to.is_none() => {
                    carrier.to = (handle != 0).then_some(handle);
                }
                Some(FromApp::Described { last, len, data }) => {
                    answer = carrier.told.take(last, &data[..usize::from(len)]);
                }
                _ => {}
            }
        }
        if let Some(to) = carrier.to {
            while let Some(message) = carrier.queue.front() {
                if failed(try_send(to, &message.encode())) {
                    break;
                }
                carrier.queue.pop_front();
            }
        }
        // Over: with an answer, or with none that can come any more.
        let gone = pending(carrier.ended) > 0 && pending(carrier.from) == 0;
        let late = uptime_ns().saturating_sub(carrier.since) > ACCOUNT_WAIT_NS;
        if answer.is_none() && !gone && !late {
            return false;
        }
        let answer = answer.unwrap_or_default();
        let (status, body) = answer.split_once('\n').unwrap_or(("0", ""));
        desktop.account_reply(status.parse().unwrap_or(0), body.as_bytes());
        let _ = app_stop(carrier.task);
        let _ = (close(carrier.from), close(carrier.ended));
        if let Some(to) = carrier.to {
            let _ = close(to);
        }
        self.carrier = None;
        true
    }

    /// Takes what the desktop has for the apps.
    pub fn pass_on(&mut self, desktop: &mut Desktop, input: u64) {
        for event in desktop.app_events() {
            match event {
                AppEvent::Open(app) => {
                    if !self.start(app, input) {
                        say("display: an app could not be started\n");
                        desktop.app_ended(app);
                    }
                }
                AppEvent::Close(app) => {
                    if let Some((_, c)) = self.find(app) {
                        let _ = app_stop(c.task);
                    }
                    self.forget(app);
                }
                // Not forgotten here: the end is heard of as any other end.
                AppEvent::ForceQuit(app) => {
                    if let Some((_, c)) = self.find(app) {
                        let _ = app_stop(c.task);
                    }
                }
                AppEvent::Describe(app) => {
                    if let Some((_, c)) = self.find(app) {
                        c.tell(ToApp::Describe, 0);
                    }
                }
                AppEvent::Size {
                    app,
                    w,
                    h,
                    k,
                    dark,
                    contrast,
                } => self.resize(app, (w, h, k, dark, contrast)),
                AppEvent::Wheel { app, x, y, dy } => {
                    let near = |v: i32| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
                    if let Some((_, c)) = self.find(app) {
                        c.tell(
                            ToApp::Wheel {
                                x: near(x),
                                y: near(y),
                                dy: near(dy),
                            },
                            0,
                        );
                    }
                }
                AppEvent::Pointer { app, what, x, y } => {
                    let kind = match what {
                        AppPointer::Move => Pointer::Move,
                        AppPointer::Down => Pointer::Down,
                        AppPointer::Up => Pointer::Up,
                        AppPointer::Leave => Pointer::Leave,
                    };
                    let (x, y) = (x as i16, y as i16);
                    if let Some((_, c)) = self.find(app) {
                        c.tell(ToApp::Pointer { kind, x, y }, 0);
                    }
                }
                AppEvent::Key {
                    app,
                    key,
                    shift,
                    ctrl,
                } => {
                    if let Some((code, back)) = code_of(key)
                        && let Some((_, c)) = self.find(app)
                    {
                        let message = ToApp::Key {
                            code,
                            shift: shift || back,
                            ctrl,
                        };
                        c.tell(message, 0);
                    }
                }
            }
        }
        self.tell_settings(desktop);
        self.clients.iter_mut().flatten().for_each(Client::flush);
    }

    /// Whether the page about Wi-Fi is looked at, and Wi-Fi is on.
    pub fn shows_wifi(&mut self, desktop: &Desktop) -> bool {
        const PAGE: u32 = 0;
        let settings = desktop.app_settings();
        settings[usize::from(setting::PAGE)] == PAGE
            && settings[usize::from(setting::WIFI_ON)] == 1
            && self.find(AppId::Settings).is_some()
    }

    /// Tells the settings app what has changed since it was last told.
    fn tell_settings(&mut self, desktop: &Desktop) {
        let (networks, standing) = (self.networks.clone(), self.standing.clone());
        let wifi_log = self.wifi_log.clone();
        let Some((_, client)) = self.find(AppId::Settings) else {
            return;
        };
        if client.to.is_none() {
            return;
        }
        let mut values = desktop.app_settings();
        if let Some(usage) = usage() {
            let mb = |bytes: u64| (bytes >> 20) as u32;
            values[usize::from(setting::MEMORY)] = mb(usage.memory);
            values[usize::from(setting::MEMORY_TOTAL)] = mb(usage.memory_total);
            values[usize::from(setting::PROCESSORS)] = usage.cpus as u32;
        }
        values[usize::from(setting::UPTIME)] = (uptime_ns() / 60_000_000_000) as u32;
        let (wifi, revision, radio) = zelqa_rt::radio();
        values[usize::from(setting::WIFI)] = wifi;
        values[usize::from(setting::WIFI_REVISION)] = revision;
        values[usize::from(setting::WIFI_RADIO)] = radio;
        let texts = [desktop.mail_address().unwrap_or_default(), &networks, &standing, &wifi_log];
        for ((name, now), known) in TEXTS.into_iter().zip(texts).zip(0..) {
            if client.texts[known] != now {
                client.texts[known] = now.into();
                for piece in zelqa_window::text(name, now) {
                    client.tell(piece, 0);
                }
            }
        }
        // Memory in use and the time it has run change all the time: told at most every
        // other second, else the app would be drawn for every megabyte.
        let soon = uptime_ns().saturating_sub(client.measured) < 2_000_000_000;
        for (key, &value) in values.iter().enumerate() {
            let known = client.settings[key];
            let often = [setting::MEMORY, setting::UPTIME].map(usize::from);
            let passing = often.contains(&key) && known.is_some() && soon;
            if often.contains(&key) && known != Some(value) && !passing {
                client.measured = uptime_ns();
            }
            if known != Some(value) && !passing {
                client.settings[key] = Some(value);
                client.tell(
                    ToApp::Setting {
                        key: key as u8,
                        value,
                    },
                    0,
                );
            }
        }
    }

    /// Hears what the apps have said. `true` when the picture of the desktop changed.
    pub fn listen(&mut self, desktop: &mut Desktop) -> bool {
        let mut changed = false;
        for slot in 0..self.clients.len() {
            // Not for ever: an app that never stops talking must not hold the desktop.
            for _ in 0..8 {
                let Some(client) = &mut self.clients[slot] else {
                    break;
                };
                let app = client.app;
                if pending(client.ended) > 0 {
                    // With what is in use, for the long run that looks for leaks.
                    let used = usage().map_or(0, |u| u.memory >> 20);
                    say(&alloc::format!("display: an app ended, {used} MB in use\n"));
                    self.forget(app);
                    desktop.app_ended(app);
                    changed = true;
                    break;
                }
                if pending(client.from) == 0 {
                    break;
                }
                let mut message = [0u8; 32];
                let mut handle = 0;
                let n = recv_handle(client.from, &mut message, &mut handle);
                if failed(n) {
                    break;
                }
                match FromApp::decode(&message[..n as usize]) {
                    Some(FromApp::Hello { width, height }) if client.to.is_none() => {
                        client.to = (handle != 0).then_some(handle);
                        desktop.set_app_size(app, width.into(), height.into());
                        continue;
                    }
                    // Not before the last one was taken: a flood costs nothing.
                    Some(FromApp::Frame)
                        if !client.queue.iter().any(|q| q.0 == ToApp::Shown) =>
                    {
                        if let Some((w, h, at)) = client.picture {
                            // SAFETY: this Task made the memory for `w` by `h` pixels
                            // and has it mapped here. The app has finished writing and
                            // waits for `Shown`; if it writes all the same, only its
                            // own window looks wrong.
                            let px = unsafe {
                                core::slice::from_raw_parts(
                                    at as *const u32,
                                    w as usize * h as usize,
                                )
                            };
                            changed |= desktop.set_app_picture(app, w, h, px);
                        }
                        client.tell(ToApp::Shown, 0);
                    }
                    Some(FromApp::Described { last, len, data }) => {
                        if let Some(text) = client.told.take(last, &data[..usize::from(len)]) {
                            desktop.set_app_description(app, text);
                            if let Some((apps, _)) =
                                self.reader.as_mut().and_then(|r| r.waiting.as_mut())
                            {
                                apps.retain(|a| *a != app);
                            }
                        }
                    }
                    Some(FromApp::Writing { on }) => {
                        client.writing = on;
                        changed = true;
                    }
                    // The system app may end another app, and is heard in nothing else.
                    Some(FromApp::Set {
                        key: setting::END,
                        value,
                    }) if app == AppId::Monitor => {
                        let number = u64::from(value);
                        let gone = HOSTED.iter().find(|h| h.1 == number).map(|h| h.0);
                        if let Some((_, other)) = gone.and_then(|g| self.find(g)) {
                            let _ = app_stop(other.task);
                        }
                    }
                    // A name or a password, from the settings app only.
                    Some(FromApp::Said {
                        field,
                        last,
                        len,
                        data,
                    }) if app == AppId::Settings => {
                        let piece = &data[..usize::from(len)];
                        client.typed.take(last, piece, |whole| {
                            desktop.said(field, whole.unwrap_or_default());
                        });
                    }
                    // The desktop listens to the settings app only.
                    Some(FromApp::Set { key, value }) => {
                        changed |= desktop.set_app_setting_from(app, key, value);
                        // It has it as it asked; if not, it is told what is so.
                        if let Some(known) = client.settings.get_mut(usize::from(key)) {
                            *known = Some(value);
                        }
                    }
                    _ => {}
                }
                // A handle nobody asked for is not kept.
                if handle != 0 {
                    let _ = close(handle);
                }
            }
        }
        self.clients.iter_mut().flatten().for_each(Client::flush);
        changed
    }
}
