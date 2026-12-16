// SPDX-License-Identifier: Apache-2.0
//! `screen-pattern`: the M0 golden-image test application.
//!
//! Selects 800x600 through GOP, draws `zelqa_efi::pattern` over the whole screen (replacing all
//! firmware text and logos), reads every row back through GOP and compares it, then reports
//! `ZELQA-TEST: PASS screen` over the raw serial port only, so nothing is drawn on top of the
//! picture. The test runner then captures the screen over QMP and compares it with the committed
//! golden PNG.
#![no_std]
#![no_main]

use core::fmt::Write;
use zelqa_efi::Status;
use zelqa_efi::pattern::{self, HEIGHT, WIDTH};
use zelqa_efi::raw::{BltPixel, Handle, SystemTable};
use zelqa_uefi_app::Firmware;
use zelqa_uefi_app::serial::SerialPort;

const TEST_NAME: &str = "screen";

fn pattern_row(y: u32, row: &mut [BltPixel]) {
    for (x, p) in row.iter_mut().enumerate() {
        let [r, g, b] = pattern::pixel(x as u32, y, WIDTH, HEIGHT);
        *p = BltPixel {
            blue: b,
            green: g,
            red: r,
            reserved: 0,
        };
    }
}

fn run(fw: &Firmware, serial: &mut SerialPort) -> Result<(), &'static str> {
    let mut gop = fw.gop().ok_or("no Graphics Output Protocol")?;
    let _ = writeln!(serial, "gop: {} modes", gop.mode_count());
    gop.set_resolution(WIDTH, HEIGHT)?;
    let _ = writeln!(serial, "gop: mode set to {WIDTH}x{HEIGHT}");

    let mut row = [BltPixel::default(); WIDTH as usize];
    for y in 0..HEIGHT {
        pattern_row(y, &mut row);
        gop.write_row(y, &mut row)
            .map_err(|_| "Blt BufferToVideo failed")?;
    }
    // Read back every row and compare with what we meant to draw.
    let mut expect = [BltPixel::default(); WIDTH as usize];
    let mut bad = 0u32;
    for y in 0..HEIGHT {
        pattern_row(y, &mut expect);
        row.fill(BltPixel::default());
        gop.read_row(y, &mut row)
            .map_err(|_| "Blt VideoToBltBuffer failed")?;
        bad += row
            .iter()
            .zip(expect.iter())
            .filter(|(a, e)| (a.red, a.green, a.blue) != (e.red, e.green, e.blue))
            .count() as u32;
    }
    let _ = writeln!(
        serial,
        "gop: read back {} pixels, {bad} differ",
        WIDTH * HEIGHT
    );
    if bad != 0 {
        return Err("screen read-back differs from the drawn pattern");
    }
    Ok(())
}

/// UEFI entry point.
#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(_image: Handle, st: *mut SystemTable) -> Status {
    // SAFETY: the firmware passes a valid system table pointer; boot services are never exited.
    let Some(fw) = (unsafe { Firmware::install(st) }) else {
        return Status::LOAD_ERROR;
    };
    fw.disable_watchdog();
    let Some(mut serial) = fw.serial() else {
        let _ = writeln!(
            fw.console(),
            "ZELQA-TEST: FAIL {TEST_NAME} (no serial port)"
        );
        fw.shutdown(Status::UNSUPPORTED)
    };
    let _ = writeln!(
        serial,
        "\nZELQA screen-pattern ({})",
        core::env!("CARGO_PKG_VERSION")
    );
    let status = match run(&fw, &mut serial) {
        Ok(()) => {
            let _ = writeln!(serial, "ZELQA-TEST: PASS {TEST_NAME}");
            Status::SUCCESS
        }
        Err(reason) => {
            let _ = writeln!(serial, "ZELQA-TEST: FAIL {TEST_NAME} ({reason})");
            Status::ABORTED
        }
    };
    fw.shutdown(status)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    if let Some(fw) = Firmware::installed() {
        if let Some(mut s) = fw.serial() {
            let _ = writeln!(
                s,
                "ZELQA-TEST: FAIL {TEST_NAME} (panic: {})",
                info.message()
            );
        }
        fw.shutdown(Status::ABORTED)
    }
    loop {
        core::hint::spin_loop();
    }
}
