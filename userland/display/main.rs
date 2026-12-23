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

use alloc::vec;
use alloc::vec::Vec;
use zelqa_desktop::caret::{BLINK_MS, Caret};
use zelqa_desktop::look::wallpaper_pixels;
use zelqa_desktop::{Desktop, Key, draw_pointer, pointer_rect};
use zelqa_gfx::{Canvas, Format, Rect, present_regions};
use zelqa_input::event::{Input, LEN, Pointer};
use zelqa_input::{EventKind, KeyOut, Keyboard, Layout};
use zelqa_rt::{
    DisplayInfo, ERR_BUSY, ERR_DENIED, alarm, clock, display_map, exit_now, gate_create, pending, recv, reg_register_inbox, say, yield_now,
};

const FB_VA: u64 = 0x40_0000_0000 + 0x600_0000;
/// The largest screen the back buffer and the mapping window allow.
const MAX_PIXELS: usize = 4096 * 2304;
/// Largest screen for which the picture behind the search field is kept.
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
    /// The desktop as it is behind the search field, while that is open.
    behind_search: Option<Vec<u32>>,
    /// Where the pointer was last drawn.
    pointer: Option<(i32, i32)>,
    /// The caret that was last drawn.
    caret: Option<Caret>,
}

impl Screen {
    fn render(&mut self, desktop: &Desktop) {
        if self.wallpaper_choice != desktop.wallpaper() {
            self.wallpaper_choice = desktop.wallpaper();
            // Freed first: two of them do not fit next to the rest on a large screen.
            self.wallpaper = Vec::new();
            self.wallpaper = wallpaper_pixels(self.wallpaper_choice, self.width, self.height);
        }
        let Some(mut canvas) = Canvas::new(&mut self.scene, self.width, self.height) else {
            return;
        };
        if !desktop.search_open {
            self.behind_search = None;
        }
        if let Some(behind) = &self.behind_search {
            canvas.copy_from(behind);
        } else {
            canvas.copy_from(&self.wallpaper);
            desktop.render_behind_search(&mut canvas);
            // One more buffer than the heap has room for on the very largest screens.
            if desktop.search_open && self.wallpaper.len() <= MAX_KEPT {
                self.behind_search = Some(canvas.pixels().to_vec());
            }
        }
        desktop.render_search(&mut canvas);
    }

    /// Copies the scene into the back buffer (all of it, or only what the old
    /// pointer covered), draws the pointer and presents the changed rectangles.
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

    fn show(&mut self, pointer: Option<(i32, i32)>, caret: Option<Caret>, whole: bool) {
        let (w, h) = (self.width as i32, self.height as i32);
        let mut dirty = Vec::new();
        if whole {
            changed_areas(&self.back, &self.scene, self.width, &mut dirty);
            self.back.copy_from_slice(&self.scene);
        }
        let old = self.pointer.map(|(x, y)| pointer_rect(w, h, x, y));
        for r in old.into_iter().chain(self.caret.map(|c| c.rect)) {
            if !whole {
                self.uncover(r);
            }
            dirty.push(r);
        }
        let Some(mut canvas) = Canvas::new(&mut self.back, self.width, self.height) else {
            return;
        };
        if let Some(caret) = caret {
            caret.draw(&mut canvas);
            dirty.push(caret.rect);
        }
        if let Some((x, y)) = pointer {
            draw_pointer(&mut canvas, x, y);
            dirty.push(pointer_rect(w, h, x, y));
        }
        self.caret = caret;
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

/// Wakes this Task when the minute on the wall clock changes, or before that when the caret
/// is to blink. Without either, the machine is left to sleep.
fn set_alarm(gate: u64, blinks: bool) {
    let minute = clock().map(|now| (60 - now % 60) * 1_000_000_000);
    let blink = blinks.then_some(BLINK_MS * 1_000_000);
    if let Some(delay) = minute.into_iter().chain(blink).min() {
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
        behind_search: None,
        pointer: None,
        caret: None,
    };

    let mut desktop = Desktop::new();
    desktop.set_viewport(width as i32, height as i32);
    if let Some(now) = clock() {
        desktop.set_wall_seconds(now);
    }
    screen.render(&desktop);
    // No pointer until a pointing device says something.
    screen.show(None, desktop.caret(), true);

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

    let mut pointer = Pointer::new(width as i32, height as i32);
    let mut keys = Keyboard::new(Layout::Norwegian);
    let mut shown_pointer = None;
    let mut event = [0u8; 32];
    let mut changed = false;
    let mut taken = 0;
    let mut minute = clock().map(|now| now / 60);
    // Whether the caret is in the shown half of its blinking.
    let mut lit = true;
    let mut rang = false;
    set_alarm(input, desktop.caret().is_some());
    loop {
        let n = recv(input, &mut event);
        if n == 1 {
            // The alarm: a new minute, or time for the caret to blink.
            if let Some(now) = clock().filter(|now| Some(now / 60) != minute) {
                minute = Some(now / 60);
                desktop.set_wall_seconds(now);
                screen.behind_search = None;
                changed = true;
            }
            lit = !lit;
            rang = true;
        }
        match (n == LEN as u64).then(|| Input::decode(&event[..LEN])).flatten() {
            Some(Input::Pointer { dx, dy, buttons }) => {
                if pointer.apply(dx, dy, buttons) {
                    changed |= desktop.handle_pointer(pointer.x, pointer.y);
                }
                shown_pointer = Some((pointer.x, pointer.y));
            }
            Some(Input::Position { x, y, buttons }) => {
                if pointer.place(x, y, buttons) {
                    changed |= desktop.handle_pointer(pointer.x, pointer.y);
                }
                shown_pointer = Some((pointer.x, pointer.y));
            }
            Some(Input::Key { code, kind }) => {
                let key = keys.handle(code, kind).filter(|key| kind != EventKind::Repeat || key.repeats());
                if let Some(key) = key.and_then(desktop_key) {
                    changed |= desktop.handle(key);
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
        if changed {
            screen.render(&desktop);
            // Never hidden right after a key or a click.
            lit = true;
        }
        screen.show(shown_pointer, desktop.caret().filter(|_| lit), changed);
        if changed || rang {
            set_alarm(input, desktop.caret().is_some());
        }
        changed = false;
        rang = false;
    }
}
