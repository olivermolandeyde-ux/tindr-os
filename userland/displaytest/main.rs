// SPDX-License-Identifier: Apache-2.0
//! The screen as a capability (`test=display`).
//!
//! The first Task is born with the display handle, keeps it and grants copies:
//! one child paints and exits, a second one paints over it (a restarted display
//! service), and an intruder without a grant is refused. The test runner then
//! compares the screen pixel for pixel with what the second painter drew.
#![no_std]
#![no_main]

use zelqa_rt::{
    DisplayInfo, ERR_BUSY, ERR_DENIED, display_grant, display_map, exit_now, gate_create, recv,
    reg_lookup, reg_register, say, send, spawn, yield_now,
};

const FB_VA: u64 = 0x40_0000_0000 + 0x600_0000;
const INTRUDER: u64 = 1;
/// A grandchild of the screen's holder: it only waits to be refused.
const GRANDCHILD: u64 = 2;
/// Painter arguments are also the blue channel of their pattern.
const FIRST: u64 = 0x40;
const SECOND: u64 = 0xc0;

fn failed(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

fn must(ok: bool) {
    if !ok {
        say("display-bad\n");
        exit_now(1)
    }
}

fn lookup(name: &str) -> u64 {
    loop {
        let gate = reg_lookup(name);
        if !failed(gate) {
            return gate;
        }
        yield_now();
    }
}

fn tell(gate: u64, message: &[u8]) {
    while failed(send(gate, message)) {
        yield_now();
    }
}

fn expect(gate: u64, message: &[u8]) {
    let mut buf = [0u8; 8];
    let n = recv(gate, &mut buf);
    must(n == message.len() as u64 && &buf[..message.len()] == message);
}

/// Waits for the grant, then maps the screen.
fn map_screen(info: &mut DisplayInfo) {
    loop {
        match display_map(FB_VA, info) {
            0 => return,
            ERR_DENIED | ERR_BUSY => yield_now(),
            _ => must(false),
        }
    }
}

fn paint(info: &DisplayInfo, blue: u32) {
    for y in 0..info.height {
        for x in 0..info.width {
            let red = x * 255 / info.width;
            let green = y * 255 / info.height;
            // Format 1 is R,G,B,X in memory; format 2 is B,G,R,X.
            let pixel = if info.format == 1 {
                red | green << 8 | blue << 16
            } else {
                blue | green << 8 | red << 16
            };
            let at = u64::from(y) * u64::from(info.stride) + u64::from(x);
            // SAFETY: the kernel mapped `stride * height` pixels at `FB_VA`.
            unsafe { (FB_VA as *mut u32).add(at as usize).write_volatile(pixel) };
        }
    }
}

fn parent() {
    let mut info = DisplayInfo::default();
    let report = gate_create();
    must(!failed(report) && reg_register("display-report", report) == 0);

    must(!failed(spawn("system/displaytest.elf", 0, INTRUDER)));
    let mut buf = [0u8; 8];
    must(recv(report, &mut buf) == 4 && &buf[..3] == b"kid");
    // Only its own children can be given the screen.
    must(display_grant(u64::from(buf[3])) == ERR_DENIED);
    lookup("display-kid-done");
    expect(report, b"refused");

    let first = spawn("system/displaytest.elf", 0, FIRST);
    must(!failed(first) && display_grant(first) == 0);
    expect(report, b"painted");
    // Only one Task has the screen at a time.
    must(display_map(FB_VA, &mut info) == ERR_BUSY);
    let release = lookup("display-release");
    tell(release, b"go");

    // The screen is free again once the first painter has ended.
    let second = spawn("system/displaytest.elf", 0, SECOND);
    must(!failed(second) && display_grant(second) == 0);
    expect(report, b"painted");
    // The kernel now tries to draw its console; the lent screen must not change.
    say("display-probe\n");
    tell(lookup("display-finish"), b"go");
    say("display-ok\n");
}

fn painter(blue: u64) {
    let mut info = DisplayInfo::default();
    map_screen(&mut info);
    must(info.width >= 640 && info.height >= 480 && info.stride >= info.width);
    paint(&info, blue as u32);
    // A painter cannot pass the screen on: it was granted without that right.
    must(display_grant(0) == ERR_DENIED);
    // Having the screen is not leave to list what runs, nor to let a stranger look.
    let mut records = [0u8; zelqa_rt::TASK_RECORD];
    must(zelqa_rt::task_list(&mut records) == ERR_DENIED);
    must(zelqa_rt::inspect_grant(0) == ERR_DENIED);
    let name = if blue == FIRST {
        "display-release"
    } else {
        "display-finish"
    };
    let hold = gate_create();
    must(!failed(hold) && reg_register(name, hold) == 0);
    tell(lookup("display-report"), b"painted");
    expect(hold, b"go");
}

fn intruder() {
    // Nor may it know what others do on the machine.
    must(zelqa_rt::usage().is_none());
    let mut records = [0u8; zelqa_rt::TASK_RECORD];
    must(zelqa_rt::task_list(&mut records) == ERR_DENIED);
    let mut info = DisplayInfo::default();
    must(display_map(FB_VA, &mut info) == ERR_DENIED);
    must(display_grant(0) == ERR_DENIED);
    let kid = spawn("system/displaytest.elf", 0, GRANDCHILD);
    must(!failed(kid) && kid < 256);
    // Without the screen it cannot let even its own child look.
    must(zelqa_rt::inspect_grant(kid) == ERR_DENIED);
    let report = lookup("display-report");
    tell(report, &[b'k', b'i', b'd', kid as u8]);
    // Stay until the holder has tried to grant the grandchild.
    let done = gate_create();
    must(!failed(done) && reg_register("display-kid-done", done) == 0);
    tell(report, b"refused");
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(arg: u64, _a1: u64, _a2: u64) -> i32 {
    match arg {
        0 => parent(),
        INTRUDER => intruder(),
        GRANDCHILD => {
            lookup("display-kid-done");
        }
        blue => painter(blue),
    }
    exit_now(0)
}
