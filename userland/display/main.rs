// SPDX-License-Identifier: Apache-2.0
//! The display service: the desktop, drawn by a user Task (UI plan step A3).
//!
//! Hearth starts it with a granted display handle. It renders the desktop into
//! a back buffer of its own and copies it to the framebuffer. It then waits on
//! the `input` Gate, where input drivers will deliver events.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use zelqa_desktop::Desktop;
use zelqa_gfx::{Canvas, Format, Rect, present_regions};
use zelqa_rt::{
    DisplayInfo, ERR_BUSY, ERR_DENIED, display_map, exit_now, gate_create, recv, reg_register, say,
    yield_now,
};

const FB_VA: u64 = 0x40_0000_0000 + 0x600_0000;
/// The largest screen the back buffer and the mapping window allow.
const MAX_PIXELS: usize = 2560 * 1600;

fn fail(why: &str) -> ! {
    say("display: ");
    say(why);
    say("\n");
    exit_now(1)
}

/// Waits for Hearth's grant and for any earlier display Task to end.
fn map_screen() -> DisplayInfo {
    let mut info = DisplayInfo::default();
    loop {
        match display_map(FB_VA, &mut info) {
            0 => return info,
            ERR_DENIED | ERR_BUSY => yield_now(),
            _ => fail("no usable screen"),
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let info = map_screen();
    let (width, height, stride) = (info.width, info.height, info.stride);
    let format = if info.format == 1 {
        Format::Rgbx
    } else {
        Format::Bgrx
    };
    let pixels = width as usize * height as usize;
    if pixels == 0 || pixels > MAX_PIXELS || stride < width {
        fail("unsupported screen size");
    }
    let fb_len = stride as usize * (height as usize - 1) + width as usize;
    // SAFETY: the kernel mapped `stride * height` pixels at `FB_VA` for this
    // Task, and nothing else in it refers to that window.
    let fb = unsafe { core::slice::from_raw_parts_mut(FB_VA as *mut u32, fb_len) };
    let mut back = vec![0u32; pixels];

    let mut desktop = Desktop::new();
    desktop.set_viewport(width as i32, height as i32);
    {
        let Some(mut canvas) = Canvas::new(&mut back, width, height) else {
            fail("no canvas");
        };
        desktop.render(&mut canvas);
        let whole = Rect::new(0, 0, width as i32, height as i32);
        present_regions(&canvas, fb, width, height, stride, format, &[whole]);
    }
    say("display: desktop ready\n");

    let input = gate_create();
    if reg_register("input", input) != 0 {
        fail("could not publish the input gate");
    }
    let mut event = [0u8; 32];
    loop {
        // No driver sends yet (step B1); the Task sleeps here.
        let _ = recv(input, &mut event);
    }
}
