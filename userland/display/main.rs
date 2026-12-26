// SPDX-License-Identifier: Apache-2.0
//! The display service: the desktop, drawn and driven by a user Task (UI plan
//! steps A3 and B1).
//!
//! Hearth starts it with a granted display handle. It renders the desktop into
//! a scene buffer, puts the pointer on top in a back buffer and copies what
//! changed to the framebuffer. Input drivers send events to its `input` Gate.
#![no_std]
#![no_main]

extern crate alloc;

mod apps;
mod sound;
mod wifi;

use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_desktop::caret::{BLINK_MS, Caret};
use zelqa_desktop::fade::{FRAME_NS, Fade};
use zelqa_desktop::clock::norwegian_time;
use zelqa_desktop::layers::{Layers, Light};
use zelqa_desktop::look::wallpaper_pixels;
use zelqa_desktop::{AppId, Desktop, SystemStats, Key, draw_pointer_as, pointer_rect, hosted::scaled_motion};
use zelqa_gfx::{Canvas, Format, Rect, present_regions};
use zelqa_input::event::{Input, LEN, Pointer};
use zelqa_input::{EventKind, KeyOut, Keyboard, Layout};
use zelqa_rt::{
    DisplayInfo, ERR_BUSY, ERR_DENIED, alarm, clock, display_map, exit_now, gate_create, pending, recv, reg_register_inbox, say, uptime_ns, usage, yield_now,
};

const FB_VA: u64 = 0x40_0000_0000 + 0x600_0000;
/// The largest screen the back buffer and the mapping window allow.
const MAX_PIXELS: usize = 4096 * 2304;
/// The largest window that is faded in.
const MAX_FADED: usize = 2048 * 1280;
/// Largest screen for which a picture from the way to the scene is kept.
const MAX_KEPT: usize = 2880 * 1864;

/// Says why there will be no desktop and sleeps: exiting would only make
/// Hearth start the same Task against the same screen again.
fn give_up(why: &str) -> ! {
    say("display: ");
    say(why);
    say("\n");
    let gate = gate_create();
    let mut buf = [0u8; 32];
    loop {
        let _ = recv(gate, &mut buf);
    }
}

/// Waits for Hearth's grant and for any earlier display Task to end.
fn map_screen() -> DisplayInfo {
    let mut info = DisplayInfo::default();
    // Hearth grants the screen right after starting this Task.
    for _ in 0..1_000_000u32 {
        match display_map(FB_VA, &mut info) {
            0 => return info,
            ERR_DENIED | ERR_BUSY => yield_now(),
            _ => give_up("no usable screen"),
        }
    }
    give_up("was not given the screen")
}

/// The parts of `new` that differ from `old`, one rectangle for each band of rows: writing
/// to the screen is slow, so what has not changed is left alone.
fn changed_areas(old: &[u32], new: &[u32], width: u32, out: &mut Vec<Rect>) {
    const BAND: usize = 32;
    let w = width as usize;
    for (band, (a, b)) in old.chunks(BAND * w).zip(new.chunks(BAND * w)).enumerate() {
        let (mut left, mut right, mut top, mut bottom) = (w, 0, BAND, 0);
        for (y, (a, b)) in a.chunks(w).zip(b.chunks(w)).enumerate() {
            if a == b {
                continue;
            }
            let differs = |(a, b): (&u32, &u32)| a != b;
            left = left.min(a.iter().zip(b).position(differs).unwrap_or(w));
            right = right.max(a.iter().zip(b).rposition(differs).map_or(0, |x| x + 1));
            top = top.min(y);
            bottom = y + 1;
        }
        if left < right {
            out.push(Rect::new(
                left as i32,
                (band * BAND + top) as i32,
                (right - left) as i32,
                (bottom - top) as i32,
            ));
        }
    }
}

/// The buffers between the desktop and the screen.
struct Screen {
    width: u32,
    height: u32,
    stride: u32,
    format: Format,
    fb: &'static mut [u32],
    /// The chosen wallpaper at screen size, decoded when the choice changes.
    wallpaper: Vec<u32>,
    wallpaper_choice: usize,
    /// The desktop without the pointer.
    scene: Vec<u32>,
    /// What is shown: the scene with the pointer on it.
    back: Vec<u32>,
    /// What was drawn on the way to the scene, for the next one to start from.
    layers: Layers,
    /// The part of the scene the last drawing changed; `None` when it may be all of it.
    drawn: Option<Rect>,
    /// Where the pointer was last drawn.
    pointer: Option<(i32, i32)>,
    /// The caret that was last drawn.
    caret: Option<Caret>,
    /// What was last lit up under the pointer.
    lit: Option<Light>,
    /// How the pointer looks, as the settings say.
    arrow: u32,
    /// The window that is coming in.
    fade: Option<Fade>,
    /// The newest window that has been drawn.
    seen: u32,
}

impl Screen {
    fn render(&mut self, desktop: &Desktop) {
        if self.wallpaper_choice != desktop.wallpaper() {
            self.wallpaper_choice = desktop.wallpaper();
            // Freed first: two of them do not fit next to the rest on a large screen.
            self.wallpaper = Vec::new();
            self.wallpaper = wallpaper_pixels(self.wallpaper_choice, self.width, self.height);
        }
        // Kept from the scene before the new window is drawn into it.
        // A very large window is shown at once: the heap has no room for a copy of it.
        let fits = |r: &Rect| r.w as usize * r.h as usize <= MAX_FADED;
        if let Some(rect) = desktop.window_to_fade(self.seen).filter(fits) {
            let now = uptime_ns();
            self.fade = Some(Fade::new(&self.scene, self.width as usize, rect, now));
        }
        self.seen = desktop.newest_window();
        let Some(mut canvas) = Canvas::new(&mut self.scene, self.width, self.height) else {
            return;
        };
        // One more buffer than the heap has room for on the very largest screens.
        let keep = self.wallpaper.len() <= MAX_KEPT;
        self.arrow = desktop.pointer_look();
        self.drawn = desktop.render_layers(&mut canvas, &self.wallpaper, &mut self.layers, keep);
    }

    /// Puts the scene back where something was drawn on it.
    fn uncover(&mut self, r: Rect) {
        let width = self.width as usize;
        let from = r.x.clamp(0, self.width as i32) as usize;
        let to = (r.x + r.w).clamp(0, self.width as i32) as usize;
        for row in r.y.max(0)..(r.y + r.h).min(self.height as i32) {
            let base = row as usize * width;
            self.back[base + from..base + to].copy_from_slice(&self.scene[base + from..base + to]);
        }
    }

    /// Shows the scene with what is on top of it: the light on what the pointer is over, the
    /// caret and the pointer. `whole` when the scene has been drawn again.
    fn show(
        &mut self,
        pointer: Option<(i32, i32)>,
        light: Option<Light>,
        caret: Option<Caret>,
        whole: bool,
    ) {
        let (w, h) = (self.width as i32, self.height as i32);
        let mut dirty = Vec::new();
        if whole {
            match self.drawn {
                Some(r) => {
                    self.uncover(r);
                    dirty.push(r);
                }
                None => {
                    changed_areas(&self.back, &self.scene, self.width, &mut dirty);
                    self.back.copy_from_slice(&self.scene);
                }
            }
        }
        let old = self.pointer.map(|(x, y)| pointer_rect(w, h, x, y));
        let lit = self.lit.map(|light| light.rect);
        for r in old.into_iter().chain(self.caret.map(|c| c.rect)).chain(lit) {
            self.uncover(r);
            dirty.push(r);
        }
        if let Some(fade) = &self.fade {
            let done = fade.draw(&mut self.back, &self.scene, self.width as usize, uptime_ns());
            dirty.push(fade.rect);
            if done {
                self.fade = None;
            }
        }
        let Some(mut canvas) = Canvas::new(&mut self.back, self.width, self.height) else {
            return;
        };
        if let Some(light) = light {
            light.draw(&mut canvas);
            dirty.push(light.rect);
        }
        if let Some(caret) = caret {
            caret.draw(&mut canvas);
            dirty.push(caret.rect);
        }
        if let Some((x, y)) = pointer {
            draw_pointer_as(&mut canvas, x, y, self.arrow);
            dirty.push(pointer_rect(w, h, x, y));
        }
        self.caret = caret;
        self.lit = light;
        self.pointer = pointer;
        present_regions(
            &canvas,
            self.fb,
            self.width,
            self.height,
            self.stride,
            self.format,
            &dirty,
        );
    }
}

/// The desktop key a translated key press means, if any.
fn desktop_key(out: KeyOut) -> Option<Key> {
    Some(match out {
        KeyOut::Char(' ') => Key::Space,
        KeyOut::Char(c) => Key::Char(c),
        KeyOut::Enter => Key::Enter,
        KeyOut::Backspace => Key::Backspace,
        KeyOut::Delete => Key::Delete,
        KeyOut::Home => Key::Home,
        KeyOut::End => Key::End,
        KeyOut::PageUp => Key::PageUp,
        KeyOut::PageDown => Key::PageDown,
        KeyOut::Tab => Key::Tab,
        KeyOut::Backtab => Key::Backtab,
        KeyOut::Find => Key::Find,
        KeyOut::Escape => Key::Escape,
        KeyOut::Up => Key::Up,
        KeyOut::Down => Key::Down,
        KeyOut::Left => Key::Left,
        KeyOut::Right => Key::Right,
        _ => return None,
    })
}

/// Measures how busy the machine is between one look and the next.
#[derive(Default)]
struct Meter {
    /// When it last looked, and how much had been done by then.
    last: Option<(u64, u64)>,
}

impl Meter {
    /// A new measure, at most once a second.
    fn measure(&mut self) -> Option<SystemStats> {
        let now = uptime_ns();
        if self.last.is_some_and(|(at, _)| now - at < 950_000_000) {
            return None;
        }
        let usage = usage()?;
        let before = self.last.replace((now, usage.busy_ns));
        // The first look has nothing to compare with: since the start, then.
        let (at, busy) = before.unwrap_or((0, 0));
        let room = (now - at).max(1) * usage.cpus;
        let percent = (usage.busy_ns.saturating_sub(busy)) * 100 / room;
        Some(SystemStats::new(
            percent.min(100) as u32,
            (usage.memory >> 20) as u32,
            (usage.memory_total >> 20) as u32,
        ))
    }
}

/// `test=usage`: hardly any work while this Task waits, a lot while it does not, and more
/// memory in use after it has taken some.
fn measures_right(gate: u64) -> bool {
    let second = 1_000_000_000;
    let mut meter = Meter::default();
    let Some(first) = meter.measure() else {
        return false;
    };
    let mut buf = [0u8; 32];
    // Nothing else runs now but the drivers, which wait.
    let _ = alarm(gate, second);
    let _ = recv(gate, &mut buf);
    let rest = meter.measure();
    let until = uptime_ns() + second;
    while uptime_ns() < until {
        core::hint::spin_loop();
    }
    let work = meter.measure();
    let block = vec![1u8; 24 << 20];
    let until = uptime_ns() + second;
    while uptime_ns() < until {
        core::hint::spin_loop();
    }
    let full = meter.measure();
    let taken = core::hint::black_box(&block).len() as u32 >> 20;
    let (Some(rest), Some(work), Some(full)) = (rest, work, full) else {
        return false;
    };
    for (name, stats) in [("start", first), ("rest", rest), ("work", work), ("full", full)] {
        let line = format!(
            "display: {name} {} % {} of {} MB\n",
            stats.cpu_pct, stats.ram_mb, stats.ram_total_mb
        );
        say(&line);
    }
    rest.cpu_pct < 40
        && work.cpu_pct > 80
        && full.ram_mb + 1 >= work.ram_mb + taken
        && full.ram_mb < full.ram_total_mb
}

/// Tells the desktop what the pointer did: a press, a move with the button down, or neither.
fn point(desktop: &mut Desktop, pointer: &Pointer, pressed: bool) -> bool {
    if pressed {
        desktop.handle_pointer(pointer.x, pointer.y)
    } else if pointer.held() {
        let moved = desktop.drag(pointer.x, pointer.y);
        desktop.move_over_apps(pointer.x, pointer.y);
        moved
    } else {
        desktop.drop_window();
        desktop.app_release((pointer.x, pointer.y));
        desktop.move_over_apps(pointer.x, pointer.y);
        false
    }
}

/// Where the choices are kept, hidden from the file manager, and saved with `/home`.
const KEPT_PATH: &str = "/home/.innstillinger";
/// How long after start the file is waited for: the data disk is read meanwhile.
const KEPT_WAIT_NS: u64 = 30_000_000_000;
/// The keeper makes this when what was on the data disk is in `/home`: there is a disk,
/// and if no choices are there, nobody has been welcomed on it.
const RESTORED_PATH: &str = "/home/.klar";

/// The keeper makes this as soon as it has found a data disk, before it reads it.
const DISK_PATH: &str = "/home/.disk";

fn there(path: &str) -> bool {
    let mut stat = [0u8; 16];
    zelqa_rt::syscall(
        zelqa_rt::SYS_FS_STAT,
        path.as_ptr() as u64,
        path.len() as u64,
        stat.as_mut_ptr() as u64,
        0,
    ) == 0
}

/// Where the user is kept: a name, a salt and the hash of the password.
const USER_PATH: &str = "/home/.bruker";

fn read_user(buffer: &mut [u8]) -> Option<&str> {
    let n = zelqa_rt::syscall(
        zelqa_rt::SYS_FS_READPATH,
        USER_PATH.as_ptr() as u64,
        USER_PATH.len() as u64,
        buffer.as_mut_ptr() as u64,
        buffer.len() as u64,
    );
    core::str::from_utf8(buffer.get(..usize::try_from(n).ok()?)?).ok()
}

fn write_user(record: &str) -> bool {
    let n = zelqa_rt::syscall(
        zelqa_rt::SYS_FS_WRITEPATH,
        USER_PATH.as_ptr() as u64,
        USER_PATH.len() as u64,
        record.as_ptr() as u64,
        record.len() as u64,
    );
    if n != record.len() as u64 {
        say("display: the user could not be kept\n");
    }
    n == record.len() as u64
}

/// Fresh salt for the next user that is made.
fn offer_salt(desktop: &mut Desktop) {
    let mut salt = [0u8; 16];
    let at = salt.as_mut_ptr() as u64;
    let got = zelqa_rt::syscall(zelqa_rt::SYS_RANDOM, at, salt.len() as u64, 0, 0);
    if got == salt.len() as u64 {
        desktop.offer_salt(salt);
    }
}

/// The address the machine is bound to at the account service.
const MAIL_PATH: &str = "/home/.konto";

fn read_at<'a>(path: &str, buffer: &'a mut [u8]) -> Option<&'a str> {
    let n = zelqa_rt::syscall(
        zelqa_rt::SYS_FS_READPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        buffer.as_mut_ptr() as u64,
        buffer.len() as u64,
    );
    core::str::from_utf8(buffer.get(..usize::try_from(n).ok()?)?).ok()
}

fn write_mail(record: &str) {
    let n = zelqa_rt::syscall(
        zelqa_rt::SYS_FS_WRITEPATH,
        MAIL_PATH.as_ptr() as u64,
        MAIL_PATH.len() as u64,
        record.as_ptr() as u64,
        record.len() as u64,
    );
    if n != record.len() as u64 {
        say("display: the address could not be kept\n");
    }
}

/// Fresh random bytes for the machine's name or the next challenge, when wanted.
fn offer_random(desktop: &mut Desktop) {
    if !desktop.wants_random() {
        return;
    }
    let mut random = [0u8; 16];
    let at = random.as_mut_ptr() as u64;
    let got = zelqa_rt::syscall(zelqa_rt::SYS_RANDOM, at, random.len() as u64, 0, 0);
    if got == random.len() as u64 {
        desktop.offer_random(random);
    }
}

/// The kept choices, when there are any.
fn read_kept(buffer: &mut [u8]) -> Option<&str> {
    let n = zelqa_rt::syscall(
        zelqa_rt::SYS_FS_READPATH,
        KEPT_PATH.as_ptr() as u64,
        KEPT_PATH.len() as u64,
        buffer.as_mut_ptr() as u64,
        buffer.len() as u64,
    );
    core::str::from_utf8(buffer.get(..usize::try_from(n).ok()?)?).ok()
}

fn write_kept(text: &str) {
    let n = zelqa_rt::syscall(
        zelqa_rt::SYS_FS_WRITEPATH,
        KEPT_PATH.as_ptr() as u64,
        KEPT_PATH.len() as u64,
        text.as_ptr() as u64,
        text.len() as u64,
    );
    if n != text.len() as u64 {
        say("display: the settings could not be kept\n");
    }
}

/// Wakes this Task when the minute on the wall clock changes, or before that when the caret
/// is to blink. Without either, the machine is left to sleep.
fn set_alarm(
    gate: u64,
    desktop: &Desktop,
    apps_write: bool,
    apps_wait: bool,
    fading: bool,
    looking: bool,
) {
    let minute = clock().map(|now| (60 - now % 60) * 1_000_000_000);
    let writes = apps_write || desktop.caret().is_some();
    let blink = writes.then_some(BLINK_MS * 1_000_000);
    // What an app has not taken yet is offered again soon.
    let again = apps_wait.then_some(20_000_000);
    // A notification is looked at every second until it goes away, and so is the machine
    // while System shows how busy it is.
    let looks = !desktop.notifications.is_empty() || desktop.wants_stats();
    let notice = looks.then_some(1_000_000_000);
    let frame = fading.then_some(FRAME_NS);
    let look = looking.then_some(500_000_000);
    let soon = blink.into_iter().chain(again).chain(frame).chain(look);
    if let Some(delay) = minute.into_iter().chain(soon).chain(notice).min() {
        if alarm(gate, delay) != 0 {
            say("display: the clock will not move: no alarm\n");
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let info = map_screen();
    let (width, height, stride) = (info.width, info.height, info.stride);
    let format = if info.format == 1 {
        Format::Rgbx
    } else {
        Format::Bgrx
    };
    let pixels = width as usize * height as usize;
    if pixels == 0 || pixels > MAX_PIXELS || stride < width {
        give_up("unsupported screen size");
    }
    let fb_len = stride as usize * (height as usize - 1) + width as usize;
    // SAFETY: the kernel mapped `stride * height` pixels at `FB_VA` for this
    // Task, and nothing else in it refers to that window.
    let fb = unsafe { core::slice::from_raw_parts_mut(FB_VA as *mut u32, fb_len) };
    let mut screen = Screen {
        width,
        height,
        stride,
        format,
        fb,
        wallpaper: wallpaper_pixels(0, width, height),
        wallpaper_choice: 0,
        scene: vec![0u32; pixels],
        back: vec![0u32; pixels],
        layers: Layers::default(),
        drawn: None,
        pointer: None,
        caret: None,
        lit: None,
        arrow: 0,
        fade: None,
        seen: 0,
    };

    let mut desktop = Desktop::new();
    desktop.set_viewport(width as i32, height as i32);
    if let Some(now) = clock() {
        desktop.set_wall_seconds(norwegian_time(now));
    }
    screen.seen = desktop.newest_window();
    screen.render(&desktop);
    // No pointer until a pointing device says something.
    screen.show(None, None, desktop.caret(), true);

    // What people type is for this service alone: others can only send to the Gate.
    let input = gate_create();
    if reg_register_inbox("input", input) != 0 {
        give_up("the name input is taken");
    }
    say("display: desktop ready\n");
    if (a0 >> 35) & 1 != 0 {
        // `test=display-restart`: die once, with the screen in hand.
        exit_now(1);
    }

    if (a0 >> 36) & 1 != 0 {
        // `test=usage`
        say(if measures_right(input) {
            "display: usage ok\n"
        } else {
            "display: usage bad\n"
        });
    }

    let mut meter = Meter::default();
    let mut pointer = Pointer::new(width as i32, height as i32);
    let mut keys = Keyboard::new(Layout::Norwegian);
    let mut shown_pointer = None;
    let mut event = [0u8; 32];
    let mut changed = false;
    let mut taken = 0;
    let mut minute = clock().map(|now| now / 60);
    // Whether the caret is in the shown half of its blinking.
    let mut lit = true;
    // When the caret last changed: other alarms ring more often than it blinks.
    let mut wheeled = false;
    // What a slow pointer has not yet moved.
    let mut left_over = (0i16, 0i16);
    let mut blinked = uptime_ns();
    // The app that has been told to hide its caret and not yet to show it.
    let mut hidden: Option<AppId> = None;
    let mut rang = false;
    let mut hosted = apps::Apps::default();
    for (app, _, _) in apps::HOSTED {
        desktop.host_app(app);
    }
    // The choices of last time come with `/home`, which may not be there yet.
    let mut kept = desktop.kept_settings();
    let mut looking = true;
    // True while there is a data disk whose files, and maybe a user, are not read yet.
    let mut unread = false;
    let started = uptime_ns();
    let mut kept_buffer = [0u8; 1024];
    offer_salt(&mut desktop);
    // The record of the user, as it is on the disk.
    let mut user = None;
    let mut mail = None;
    offer_random(&mut desktop);
    let mut sound = sound::Sound::default();
    let mut wifi = wifi::Wifi::default();
    set_alarm(input, &desktop, false, false, false, true);
    loop {
        let n = recv(input, &mut event);
        // The wait after wrong passwords is counted from here.
        desktop.set_uptime_seconds(uptime_ns() / 1_000_000_000);
        // One byte: an alarm (0), or the bell of an app (1).
        if n == 1 && event[0] == 0 {
            // The alarm: a new minute, or time for the caret to blink.
            if let Some(now) = clock().filter(|now| Some(now / 60) != minute) {
                minute = Some(now / 60);
                desktop.set_wall_seconds(norwegian_time(now));
                changed = true;
            }
            if uptime_ns() - blinked >= BLINK_MS * 900_000 {
                lit = !lit;
                blinked = uptime_ns();
            }
            rang = true;
        }
        unread = looking && (unread || there(DISK_PATH)) && !there(RESTORED_PATH);
        // Nothing is typed or clicked into a desktop whose lock may still be coming.
        match (n == LEN as u64 && !unread).then(|| Input::decode(&event[..LEN])).flatten() {
            Some(Input::Pointer { dx, dy, buttons }) => {
                let speed = desktop.pointer_speed();
                let (dx, dy) = (
                    scaled_motion(speed, dx, &mut left_over.0),
                    scaled_motion(speed, dy, &mut left_over.1),
                );
                let pressed = pointer.apply(dx, dy, buttons);
                changed |= point(&mut desktop, &pointer, pressed);
                shown_pointer = Some((pointer.x, pointer.y));
            }
            Some(Input::Position { x, y, buttons }) => {
                let pressed = pointer.place(x, y, buttons);
                changed |= point(&mut desktop, &pointer, pressed);
                shown_pointer = Some((pointer.x, pointer.y));
            }
            Some(Input::Wheel { steps }) => {
                if !wheeled {
                    wheeled = true;
                    say("display: wheel\n");
                }
                changed |= desktop.wheel(pointer.x, pointer.y, steps.into());
            }
            Some(Input::Key { code, kind }) => {
                keys.set_layout(Layout::from_number(desktop.keyboard_layout()));
                let key = keys.handle(code, kind).filter(|key| kind != EventKind::Repeat || key.repeats());
                if let Some(key) = key.and_then(desktop_key) {
                    let held = keys.modifiers();
                    desktop.set_held_keys(held.shift, held.ctrl);
                    desktop.set_held_alt(held.alt);
                    // Only with `test=reader` is there a key that starts the screen
                    // reader: there is no voice yet for a user to switch it on for.
                    if (a0 >> 38) & 1 != 0 && held.ctrl && held.alt && key == Key::Char('r') {
                        if !hosted.start_reader(input) {
                            say("display: the reader could not be started\n");
                        }
                    } else {
                        changed |= desktop.handle(key);
                    }
                }
                // What an accent no letter takes leaves behind it.
                if let Some(c) = keys.take_after() {
                    changed |= desktop.handle(Key::Char(c));
                }
            }
            None => {}
        }
        // Take everything that has happened before drawing it: a picture that is out of
        // date before it is shown only makes the keyboard feel slow.
        // But not forever: a hand that never rests must see the pointer move.
        taken += 1;
        if taken < 32 && pending(input) > 0 {
            continue;
        }
        taken = 0;
        if let Some(now) = clock().filter(|_| !desktop.notifications.is_empty()) {
            changed |= desktop.age_notifications(now);
        }
        if desktop.wants_stats()
            && let Some(stats) = meter.measure()
        {
            changed |= desktop.submit_system_stats(stats);
        }
        desktop.set_storage(there(DISK_PATH));
        if looking {
            // Asked first: once the mark is there, the choices are there if they ever are.
            let restored = there(RESTORED_PATH);
            let text = read_kept(&mut kept_buffer);
            if text.is_some() || restored {
                // The lock first, so that nothing opens in front of it.
                // The address before the lock, which offers a code to it.
                if let Some(record) = read_at(MAIL_PATH, &mut [0; 512]) {
                    desktop.load_mail(record);
                    mail = desktop.mail_record();
                }
                if let Some(record) = read_user(&mut [0; 512]) {
                    desktop.load_user(record);
                    user = desktop.user_record();
                    if desktop.locked() {
                        say("display: locked\n");
                    }
                }
                // Until now `kept` is what the desktop started with.
                let welcomed = desktop.start_with(text, &kept);
                // What is so now is written where it differs from what is kept.
                kept = text.unwrap_or_default().into();
                looking = false;
                changed = true;
                // In this order: a test that sees the second line has seen the first.
                if welcomed {
                    say("display: welcome\n");
                }
                if text.is_some() {
                    say("display: settings loaded\n");
                }
            } else if let Some(record) = read_user(&mut [0; 512]).filter(|_| !desktop.locked()) {
                // The user is back before the rest is: locked at once.
                if let Some(record) = read_at(MAIL_PATH, &mut [0; 512]) {
                    desktop.load_mail(record);
                    mail = desktop.mail_record();
                }
                desktop.load_user(record);
                user = desktop.user_record();
                changed = true;
            } else if uptime_ns() - started > KEPT_WAIT_NS && !there(DISK_PATH) {
                // There is no data disk, so nothing to wait for. With one, the wait is
                // for as long as it takes: a user may be on it.
                looking = false;
            }
        }
        hosted.pass_on(&mut desktop, input);
        // A new picture from an app does not start the blinking anew: hiding its caret
        // makes one.
        let drawn = hosted.listen(&mut desktop);
        // What the reader waits for is in; what it asked for goes on just below.
        hosted.serve_reader(&mut desktop);
        offer_random(&mut desktop);
        changed |= hosted.serve_account(&mut desktop, input);
        // Told the settings app with its other settings, just below.
        let networks_shown = hosted.shows_wifi(&desktop);
        if let Some(ask) = desktop.take_wifi_ask() {
            wifi.ask(&ask);
        }
        if wifi.go(networks_shown, input) {
            hosted.networks.clone_from(&wifi.list);
            hosted.standing.clone_from(&wifi.standing);
            hosted.wifi_log.clone_from(&wifi.log);
        }
        changed |= desktop.set_wifi_sign(wifi.sign());
        // After the apps have been heard: what one of them asks for is sent at once.
        changed |= sound.go(&mut desktop, started, pointer.held());
        hosted.pass_on(&mut desktop, input);
        if changed {
            // Never hidden right after a key or a click.
            lit = true;
            blinked = uptime_ns();
        }
        let writer = hosted.writer(&desktop);
        let hide = writer.filter(|_| !lit);
        if hide != hidden {
            if let Some(app) = hidden {
                hosted.caret(app, true);
            }
            if let Some(app) = hide {
                hosted.caret(app, false);
            }
            hidden = hide;
        }
        let changed_screen = changed || drawn;
        if changed_screen {
            screen.render(&desktop);
        }
        let light = shown_pointer.and_then(|(x, y)| desktop.hover(x, y));
        screen.show(shown_pointer, light, desktop.caret().filter(|_| lit), changed_screen);
        let fading = screen.fade.is_some();
        if !looking {
            let now = desktop.kept_settings();
            if now != kept {
                write_kept(&now);
                kept = now;
            }
            let now = desktop.user_record();
            if now != user {
                if now.as_deref().is_none_or(write_user) {
                    user = now;
                } else {
                    desktop.user_not_kept();
                    changed = true;
                }
                offer_salt(&mut desktop);
            }
            let now = desktop.mail_record();
            if now != mail {
                if let Some(record) = &now {
                    write_mail(record);
                }
                mail = now;
            }
        }
        if changed_screen || rang || hosted.waiting() || fading {
            let waiting = hosted.waiting();
            let seeking = looking || sound.seeking(started) || networks_shown || wifi.waiting() || wifi.seeking(false);
            set_alarm(input, &desktop, writer.is_some(), waiting, fading, seeking);
        }
        changed = false;
        rang = false;
    }
}
