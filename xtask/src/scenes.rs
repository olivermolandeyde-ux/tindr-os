// SPDX-License-Identifier: Apache-2.0
//! Host renders of the kernel's screens, compared with the same golden images the QEMU tests
//! use. So a golden is only valid if the host renderer and the kernel in QEMU produce the
//! very same pixels (integer-only drawing, D21).

use crate::arch::Arch;
use crate::ppm::Image;
use crate::qemu::Golden;
use tindr_design::Appearance;
use tindr_gfx::{Canvas, scenes};

/// The screen mode tindr-boot picks under our QEMU machines (D19): x86-64 offers 1280x800,
/// the AArch64 ramfb tops out at 1024x768.
pub fn screen_size(a: Arch) -> (u32, u32) {
    match a {
        Arch::X86_64 => (1280, 800),
        Arch::Aarch64 => (1024, 768),
    }
}

/// The caption the kernel puts on its boot screen (see `kernel/src/arch/*/mod.rs`).
pub fn caption(a: Arch) -> String {
    let label = match a {
        Arch::X86_64 => "x86-64",
        Arch::Aarch64 => "AArch64",
    };
    format!("Tindr {} · {label}", env!("CARGO_PKG_VERSION"))
}

/// What `test=panic` shows: the message and location of `kernel/src/selftest.rs`.
pub const PANIC_MESSAGE: &str = "deliberate panic requested by test=panic";
pub const PANIC_LOCATION: &str = "kernel/src/selftest.rs:7:5";
/// Boot progress the kernel shows once it is up (`BOOT_BAR_DONE` in kernel/src/main.rs).
pub const BOOT_PROGRESS: u32 = 1000;

/// Caption of the console header (`CONSOLE_TITLE` in kernel/src/screen.rs).
pub const CONSOLE_TITLE: &str = "logg";

/// The screens with golden images, by test name.
pub const SCENES: &[&str] = &[
    "boot-screen",
    "panic",
    "panic-no-uart",
    "exception-screen",
    "screen-console",
    "screen-log",
];

/// The kernel's log on a machine without a console UART (`test=screen-log`), line for line as
/// `kernel_main` writes it. This is the expected output of that test: if the kernel's boot log
/// changes, this changes with it (and the golden is re-blessed through `check`).
pub fn screen_log_lines(a: Arch, out: &mut impl core::fmt::Write) -> core::fmt::Result {
    let (w, h) = screen_size(a);
    writeln!(out)?;
    writeln!(
        out,
        "Tindr kernel {} ({})",
        env!("CARGO_PKG_VERSION"),
        a.name()
    )?;
    writeln!(
        out,
        "console: no UART described by ACPI or the device tree; log on screen"
    )?;
    let extra = match a {
        Arch::Aarch64 => " console=none",
        Arch::X86_64 => "",
    };
    writeln!(out, "cmdline: \"test=screen-log{extra}\"")?;
    writeln!(out, "memory: heap online")?;
    writeln!(out, "screen: {w}x{h}, boot screen drawn")?;
    writeln!(out, "paging: own tables, W^X, higher half")?;
    match a {
        Arch::X86_64 => {
            writeln!(out, "interrupt: local APIC at 0xfee00000, 8259 masked")?;
            writeln!(
                out,
                "timer: LAPIC periodic 1 kHz, reference HPET 100000000 Hz"
            )?;
        }
        Arch::Aarch64 => {
            writeln!(
                out,
                "interrupt: GICv2 GICD 0x8000000 iface 0x8010000 (device tree)"
            )?;
            writeln!(
                out,
                "timer: generic timer GSIV 27, 1 kHz (CNTFRQ 62500000 Hz)"
            )?;
        }
    }
    writeln!(out, "TINDR-TEST: PASS screen-log")
}

/// Renders scene `name` for `a` exactly as the kernel draws it.
pub fn render(a: Arch, name: &str) -> Result<Image, String> {
    let (w, h) = screen_size(a);
    let mut px = vec![0u32; w as usize * h as usize];
    let mut c = Canvas::new(&mut px, w, h).ok_or("bad canvas size")?;
    let cap = caption(a);
    match name {
        "boot-screen" => scenes::boot_screen(
            &mut c,
            &scenes::BootScreen {
                appearance: Appearance::Dark,
                caption: &cap,
                progress: BOOT_PROGRESS,
            },
        ),
        "panic" | "panic-no-uart" => scenes::panic_screen(
            &mut c,
            &scenes::PanicScreen {
                appearance: Appearance::Dark,
                message: PANIC_MESSAGE,
                location: PANIC_LOCATION,
                serial: name == "panic",
                exception: None,
            },
        ),
        "exception-screen" => {
            let (kind, vector, regs) = match a {
                Arch::X86_64 => (
                    scenes::EXCEPTION_TEST_KIND_X86,
                    scenes::EXCEPTION_TEST_VECTOR_X86,
                    scenes::EXCEPTION_TEST_REGS_X86,
                ),
                Arch::Aarch64 => (
                    scenes::EXCEPTION_TEST_KIND_A64,
                    scenes::EXCEPTION_TEST_VECTOR_A64,
                    scenes::EXCEPTION_TEST_REGS_A64,
                ),
            };
            scenes::panic_screen(
                &mut c,
                &scenes::PanicScreen {
                    appearance: Appearance::Dark,
                    message: kind,
                    location: "",
                    serial: true,
                    exception: Some(scenes::ExceptionInfo {
                        kind,
                        vector,
                        addr: 0,
                        pc: 0,
                        regs,
                    }),
                },
            )
        }
        "screen-console" => {
            let mut lines = scenes::ConsoleLines::new();
            scenes::write_console_test(&mut lines).map_err(|e| e.to_string())?;
            scenes::console_screen(
                &mut c,
                &scenes::ConsoleScreen {
                    appearance: Appearance::Dark,
                    title: CONSOLE_TITLE,
                    caption: &cap,
                },
                lines.lines(),
            )
        }
        "screen-log" => {
            let mut lines = scenes::ConsoleLines::new();
            screen_log_lines(a, &mut lines).map_err(|e| e.to_string())?;
            scenes::console_screen(
                &mut c,
                &scenes::ConsoleScreen {
                    appearance: Appearance::Dark,
                    title: CONSOLE_TITLE,
                    caption: &cap,
                },
                lines.lines(),
            )
        }
        other => return Err(format!("no scene named {other:?}")),
    }
    let rgb = px
        .iter()
        .flat_map(|&p| [(p >> 16) as u8, (p >> 8) as u8, p as u8])
        .collect();
    Ok(Image {
        width: w as usize,
        height: h as usize,
        rgb,
    })
}

/// Renders every scene for every architecture and compares (or, with `bless`, writes) the
/// goldens in `docs/golden/<arch>/<scene>.png`. Also saves the renders under `build/`.
pub fn check(arches: &[Arch], bless: bool) -> Result<(), String> {
    for &a in arches {
        for name in SCENES {
            let img = render(a, name)?;
            let out = crate::image::build_dir(a, name).join("host-render.png");
            if let Some(d) = out.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::write(&out, crate::png::encode(&img)).map_err(|e| e.to_string())?;
            Golden {
                path: crate::util::repo_root()
                    .join("docs/golden")
                    .join(a.name())
                    .join(format!("{name}.png")),
                channel_tolerance: crate::GOLDEN_CHANNEL_TOLERANCE,
                max_diff_permille: crate::GOLDEN_MAX_DIFF_PERMILLE,
                bless,
            }
            .check(&img)
            .map_err(|e| format!("host render of {name} [{}]: {e}", a.name()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_render_and_are_not_blank() {
        for a in crate::arch::ALL {
            for name in SCENES {
                let img = render(a, name).unwrap();
                crate::qemu::screen_content_check(&img).unwrap();
            }
        }
        assert!(render(Arch::X86_64, "nope").is_err());
    }
}
