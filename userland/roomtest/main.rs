// SPDX-License-Identifier: Apache-2.0
//! Room for a desktop (`test=room`): a program larger than 512 KiB, a heap
//! above 8 MiB, a 1920×1080 surface shared with another Task and more Tasks
//! alive at once than the old table of eight held.
//!
//! The parent (argument 0) fills the surface, moves it to the first child, which
//! checks every pixel, and only lets the children exit after all of them have
//! reported in. It writes `room-ok` when everything held.
#![no_std]
#![no_main]

use zelqa_rt::{
    close, exit_now, gate_create, mem_create, mem_map, recv, recv_handle, reg_lookup, reg_register,
    say, send, send_handle, spawn, syscall, yield_now,
};

const SYS_HEAP_GROW: u64 = 16;
const PAGE: u64 = 4096;
const WIDTH: usize = 1920;
const HEIGHT: usize = 1080;
const PIXELS: usize = WIDTH * HEIGHT;
const SURFACE_PAGES: u64 = (PIXELS as u64 * 4).div_ceil(PAGE);
/// Where both sides map the surface.
const SURFACE_VA: u64 = 0x40_0000_0000 + 0x600_0000;
const CHILDREN: u64 = 12;
/// Zero-initialised data that makes the program image larger than 512 KiB.
const PAD_BYTES: usize = 1 << 20;
static mut PAD: [u8; PAD_BYTES] = [0; PAD_BYTES];

fn pixel(index: usize) -> u32 {
    (index as u32).wrapping_mul(0x9e37_79b1) ^ 0x5a5a_a5a5
}

fn failed(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

fn fail() -> ! {
    say("room-bad\n");
    exit_now(1)
}

fn must(ok: bool) {
    if !ok {
        fail();
    }
}

/// The image is writable and zeroed over its whole size.
fn check_pad() {
    for at in (0..PAD_BYTES).step_by(PAGE as usize) {
        // SAFETY: `at` is inside `PAD`, and only this Weave touches it.
        unsafe {
            let p = (&raw mut PAD).cast::<u8>().add(at);
            must(p.read_volatile() == 0);
            p.write_volatile(1);
            must(p.read_volatile() == 1);
        }
    }
}

/// Grows the heap past the old 8 MiB limit and uses both ends.
fn check_heap() {
    let first = syscall(SYS_HEAP_GROW, 2048, 0, 0, 0);
    let second = syscall(SYS_HEAP_GROW, 512, 0, 0, 0);
    must(!failed(first) && second == first + 2048 * PAGE);
    for va in [first, second + 512 * PAGE - 8] {
        // SAFETY: both addresses are inside the heap just grown.
        unsafe {
            (va as *mut u64).write_volatile(va);
            must((va as *const u64).read_volatile() == va);
        }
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

/// Sends, retrying while the gate is busy.
fn tell(gate: u64, message: &[u8]) {
    loop {
        let rc = send(gate, message);
        if !failed(rc) {
            return;
        }
        yield_now();
    }
}

fn child(index: u64) -> ! {
    let room = lookup("room");
    if index == 1 {
        let inbox = gate_create();
        must(!failed(inbox) && reg_register("room-verify", inbox) == 0);
        let mut buf = [0u8; 8];
        let mut surface = 0u64;
        must(recv_handle(inbox, &mut buf, &mut surface) == 4 && surface != 0);
        must(mem_map(surface, SURFACE_VA) == 0 && close(surface) == 0);
        for i in 0..PIXELS {
            // SAFETY: the surface mapped above holds `PIXELS` words.
            let got = unsafe { (SURFACE_VA as *const u32).add(i).read_volatile() };
            must(got == pixel(i));
        }
        tell(room, b"seen");
    } else {
        tell(room, b"here");
    }
    // Stay alive until every child has reported.
    let _ = lookup("room-go");
    exit_now(0)
}

fn parent() -> ! {
    check_pad();
    check_heap();
    let room = gate_create();
    must(!failed(room) && reg_register("room", room) == 0);
    let surface = mem_create(SURFACE_PAGES);
    must(!failed(surface) && mem_map(surface, SURFACE_VA) == 0);
    for i in 0..PIXELS {
        // SAFETY: the surface mapped above holds `PIXELS` words.
        unsafe { (SURFACE_VA as *mut u32).add(i).write_volatile(pixel(i)) };
    }
    for index in 1..=CHILDREN {
        must(!failed(spawn("system/roomtest.elf", 0, index)));
    }
    let verify = lookup("room-verify");
    must(send_handle(verify, b"surf", surface) == 4);
    let (mut here, mut seen) = (0, false);
    while here < CHILDREN - 1 || !seen {
        let mut buf = [0u8; 8];
        must(recv(room, &mut buf) == 4);
        match &buf[..4] {
            b"here" => here += 1,
            b"seen" => seen = true,
            _ => fail(),
        }
    }
    let go = gate_create();
    must(!failed(go) && reg_register("room-go", go) == 0);
    say("room-ok\n");
    exit_now(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(arg: u64, _a1: u64, _a2: u64) -> i32 {
    if arg == 0 {
        parent()
    } else {
        child(arg)
    }
}
