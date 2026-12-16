// SPDX-License-Identifier: Apache-2.0
//! `boot-smoke`: the M0 acceptance test application.
//!
//! It checks the firmware hand-off with ZELQA's own code (table signatures, CRC-32 of the system
//! table, our CRC-32 against the firmware's, memory map sanity, ACPI/Device Tree discovery, UTF-8
//! console output) and prints `ZELQA-TEST: PASS boot` only if every check holds. Otherwise it
//! prints `ZELQA-TEST: FAIL boot` with the reason. It then asks the firmware to power off.
#![no_std]
#![no_main]

mod checks;

use core::fmt::Write;
use zelqa_efi::Status;
use zelqa_efi::raw::{Handle, SystemTable};
use zelqa_uefi_app::Firmware;

const TEST_NAME: &str = "boot";

/// UEFI entry point.
#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(_image: Handle, st: *mut SystemTable) -> Status {
    // SAFETY: the firmware passes a valid system table pointer that stays valid while boot
    // services are active; this application never calls ExitBootServices.
    let Some(fw) = (unsafe { Firmware::install(st) }) else {
        return Status::LOAD_ERROR;
    };
    fw.disable_watchdog();
    let mut con = fw.console();
    let _ = writeln!(
        con,
        "\nZELQA boot-smoke ({})",
        core::env!("CARGO_PKG_VERSION")
    );
    match checks::run(&fw, &mut con) {
        Ok(()) => {
            let _ = writeln!(con, "ZELQA-TEST: PASS {TEST_NAME}");
            fw.shutdown(Status::SUCCESS)
        }
        Err(reason) => {
            let _ = writeln!(con, "ZELQA-TEST: FAIL {TEST_NAME} ({reason})");
            fw.shutdown(Status::ABORTED)
        }
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    if let Some(fw) = Firmware::installed() {
        let mut con = fw.console();
        let _ = writeln!(
            con,
            "ZELQA-TEST: FAIL {TEST_NAME} (panic: {})",
            info.message()
        );
        fw.shutdown(Status::ABORTED)
    }
    loop {
        core::hint::spin_loop();
    }
}
