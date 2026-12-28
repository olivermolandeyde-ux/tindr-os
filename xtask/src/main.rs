// SPDX-License-Identifier: Apache-2.0
//! `cargo xtask`: ZELQA's host-side build, image and test runner.
//!
//! Commands: check, build, image, test, run, bench, ci. See `justfile` and docs/toolchain.md.

mod arch;
mod endurance;
mod image;
mod netserver;
mod png;
mod ppm;
mod qemu;
mod qmp;
mod repro;
mod scenes;
mod serial;
mod storage;
mod util;

use arch::{ALL, Arch};
use std::io::Write;
use std::process::ExitCode;
use std::time::{Duration, Instant};
use util::{cmd, repo_root, run};

/// An automated QEMU test: a UEFI test application and the marker name it must report.
#[derive(Debug, Clone, Copy)]
struct QemuTest {
    name: &'static str,
    payload: Payload,
    /// Timeout with hardware acceleration; scaled up for emulation (see `arch::timeout_scale`).
    base_timeout_secs: u64,
    /// Capture and verify the screen over QMP after PASS (saved as build/<arch>/<name>/screen.png).
    screen: bool,
    /// Compare the captured screen with docs/golden/<arch>/<name>.png (needs `screen`).
    golden: bool,
    /// Run only on this architecture.
    only: Option<Arch>,
    /// What kind of machine the test boots on.
    machine: Machine,
}

/// The QEMU machine a test boots on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Machine {
    /// ACPI tables and a serial console (the runner reads the result from serial).
    Standard,
    /// Device tree only, no ACPI (AArch64), serial console.
    DeviceTreeOnly,
    /// Firmware describes no console UART: x86-64 has no serial port at all; AArch64 boots
    /// without ACPI on QEMU's device tree with the console properties hidden (D22). The
    /// runner judges the test by the screen alone (`qemu::run_screen_test`).
    NoConsole,
    /// Standard ACPI machine, but AArch64 TCG uses QEMU's `max` CPU so FEAT_PAN is
    /// available for the security test (M14 T8).
    ArmMax,
}

/// What a QEMU test boots.
#[derive(Debug, Clone, Copy)]
enum Payload {
    /// A standalone UEFI test application (M0).
    App(&'static str),
    /// zelqa-boot + the kernel with this command line.
    Zelqa { cmdline: &'static str },
    /// The bootable image exactly as `just image` writes it (no command line: a normal boot).
    /// The test expects the kernel's normal-boot line and the normal boot screen.
    SystemImage { expect: &'static str },
    /// zelqa-boot with a broken kernel; the test expects the loader's exact error line.
    BrokenKernel {
        broken: image::BrokenKernel,
        expect: &'static str,
    },
}

const QEMU_TESTS: &[QemuTest] = &[
    QemuTest {
        name: "boot",
        payload: Payload::App("boot-smoke"),
        base_timeout_secs: 30,
        // This screen is firmware text and logo, not ours: nothing to verify there.
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "screen",
        payload: Payload::App("screen-pattern"),
        base_timeout_secs: 30,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "kernel-boot",
        payload: Payload::Zelqa {
            cmdline: "test=kernel-boot",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "acpi",
        payload: Payload::Zelqa {
            cmdline: "test=acpi",
        },
        base_timeout_secs: 40,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "xhci",
        payload: Payload::Zelqa {
            cmdline: "test=xhci",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "xhci-hid",
        payload: Payload::Zelqa {
            cmdline: "test=xhci-hid",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "xhci-storage",
        payload: Payload::Zelqa {
            cmdline: "test=xhci-storage",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "nvme",
        payload: Payload::Zelqa {
            cmdline: "test=nvme",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "ahci",
        payload: Payload::Zelqa {
            cmdline: "test=ahci",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "e1000e",
        payload: Payload::Zelqa {
            cmdline: "test=e1000e",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "hda",
        payload: Payload::Zelqa {
            cmdline: "test=hda",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "audio",
        payload: Payload::Zelqa {
            cmdline: "test=audio",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "media",
        payload: Payload::Zelqa {
            cmdline: "test=media",
        },
        base_timeout_secs: 45,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "posix",
        payload: Payload::Zelqa {
            cmdline: "test=posix",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "sdk-app",
        payload: Payload::Zelqa {
            cmdline: "test=sdk-app",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "wasm",
        payload: Payload::Zelqa {
            cmdline: "test=wasm",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "ports",
        payload: Payload::Zelqa {
            cmdline: "test=ports",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "boot-screen",
        payload: Payload::Zelqa {
            cmdline: "test=boot-screen",
        },
        base_timeout_secs: 30,
        // Same golden as the host render (`cargo xtask check`, xtask/src/scenes.rs).
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "screen-console",
        payload: Payload::Zelqa {
            cmdline: "test=screen-console",
        },
        base_timeout_secs: 30,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "gfx",
        payload: Payload::Zelqa {
            cmdline: "test=gfx",
        },
        base_timeout_secs: 30,
        // The vector showcase: paths, gradients, shadows and blur.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "desktop",
        payload: Payload::Zelqa {
            cmdline: "test=desktop",
        },
        base_timeout_secs: 40,
        // Desktop scene, app scripts and the accessibility report.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "experience",
        payload: Payload::Zelqa {
            cmdline: "test=experience",
        },
        base_timeout_secs: 40,
        // M20: VFS checks, feature UI scripts, a11y dump and the experience scene.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "browser",
        payload: Payload::Zelqa {
            cmdline: "test=browser",
        },
        base_timeout_secs: 40,
        // M21: browser home page scene, a11y dump and UI scripts.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "browser-article",
        payload: Payload::Zelqa {
            cmdline: "test=browser-article",
        },
        base_timeout_secs: 40,
        // M21: browser article scene.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "browser-form",
        payload: Payload::Zelqa {
            cmdline: "test=browser-form",
        },
        base_timeout_secs: 40,
        // M21: browser form scene with JavaScript state.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "ui",
        payload: Payload::Zelqa { cmdline: "test=ui" },
        base_timeout_secs: 30,
        // The M11 component gallery plus the accessibility-tree dump.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "gfx-bench",
        payload: Payload::Zelqa {
            cmdline: "test=gfx-bench",
        },
        base_timeout_secs: 30,
        // Frame-time benchmark; the screen must still match the gfx golden.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "boot-bench",
        payload: Payload::Zelqa {
            cmdline: "test=boot-bench",
        },
        base_timeout_secs: 40,
        // Cold boot to the desktop: the screen must match the desktop golden.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "mem-bench",
        payload: Payload::Zelqa {
            cmdline: "test=mem-bench",
        },
        base_timeout_secs: 40,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "app-frame-bench",
        payload: Payload::Zelqa {
            cmdline: "test=app-frame-bench",
        },
        base_timeout_secs: 40,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "search-bench",
        payload: Payload::Zelqa {
            cmdline: "test=search-bench",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "panic",
        payload: Payload::Zelqa {
            cmdline: "test=panic",
        },
        base_timeout_secs: 30,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "exception-screen",
        payload: Payload::Zelqa {
            cmdline: "test=exception-screen",
        },
        base_timeout_secs: 30,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "exception-fault",
        payload: Payload::Zelqa {
            cmdline: "test=exception-fault",
        },
        base_timeout_secs: 30,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "dt-console",
        payload: Payload::Zelqa {
            cmdline: "test=dt-console",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        // AArch64 machines may come with a device tree instead of ACPI; x86 always has ACPI.
        only: Some(Arch::Aarch64),
        machine: Machine::DeviceTreeOnly,
    },
    QemuTest {
        name: "screen-log",
        payload: Payload::Zelqa {
            cmdline: "test=screen-log",
        },
        base_timeout_secs: 30,
        // No serial: the PASS line is on the screen, which must equal the host render.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::NoConsole,
    },
    QemuTest {
        name: "panic-no-uart",
        payload: Payload::Zelqa {
            cmdline: "test=panic",
        },
        base_timeout_secs: 30,
        // The panic screen on a machine without a console UART: its help text must not point
        // to a serial console. Judged by the screen alone (D22).
        screen: true,
        golden: true,
        only: None,
        machine: Machine::NoConsole,
    },
    QemuTest {
        name: "alloc",
        payload: Payload::Zelqa {
            cmdline: "test=alloc",
        },
        // Sweeping ~90 % of 512 MiB is cheap on KVM; TCG gets the usual longer timeout.
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "paging",
        payload: Payload::Zelqa {
            cmdline: "test=paging",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "page-fault",
        payload: Payload::Zelqa {
            cmdline: "test=page-fault",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "timer",
        payload: Payload::Zelqa {
            cmdline: "test=timer",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "tickless",
        payload: Payload::Zelqa {
            cmdline: "test=tickless",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "no-dt-gic",
        payload: Payload::Zelqa {
            cmdline: "test=no-dt-gic",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: Some(Arch::Aarch64),
        machine: Machine::DeviceTreeOnly,
    },
    QemuTest {
        name: "weaves",
        payload: Payload::Zelqa {
            cmdline: "test=weaves",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "weave-crash",
        payload: Payload::Zelqa {
            cmdline: "test=weave-crash",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "crash-storm",
        payload: Payload::Zelqa {
            cmdline: "test=crash-storm",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "syscalls",
        payload: Payload::Zelqa {
            cmdline: "test=syscalls",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "sched-lock",
        payload: Payload::Zelqa {
            cmdline: "test=sched-lock",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "prio",
        payload: Payload::Zelqa {
            cmdline: "test=prio",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    // The interrupt controller of newer machines, VirtualBox among them.
    QemuTest {
        name: "smp-gic3",
        payload: Payload::Zelqa {
            cmdline: "test=smp",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: Some(Arch::Aarch64),
        machine: Machine::Standard,
    },
    QemuTest {
        name: "smp",
        payload: Payload::Zelqa {
            cmdline: "test=smp",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "smp-stress",
        payload: Payload::Zelqa {
            cmdline: "test=smp-stress",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "tlb",
        payload: Payload::Zelqa {
            cmdline: "test=tlb",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "futex",
        payload: Payload::Zelqa {
            cmdline: "test=futex",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "c-program",
        payload: Payload::Zelqa {
            cmdline: "test=c-program",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "rust-program",
        payload: Payload::Zelqa {
            cmdline: "test=rust-program",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "hearth",
        payload: Payload::Zelqa {
            cmdline: "test=hearth",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "devices",
        payload: Payload::Zelqa {
            cmdline: "test=devices",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "driver-block",
        payload: Payload::Zelqa {
            cmdline: "test=driver-block",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "fs-test",
        payload: Payload::Zelqa {
            cmdline: "test=fs-test",
        },
        base_timeout_secs: 300,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "fs-crash",
        payload: Payload::Zelqa {
            cmdline: "test=fs-crash",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "unix",
        payload: Payload::Zelqa {
            cmdline: "test=unix",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "system-test",
        payload: Payload::Zelqa {
            cmdline: "test=system-test",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "install-test",
        payload: Payload::Zelqa {
            cmdline: "test=install-test",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "update-install",
        payload: Payload::Zelqa {
            cmdline: "test=update-install",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "update-boot",
        payload: Payload::Zelqa {
            cmdline: "test=update-boot",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "recovery-test",
        payload: Payload::Zelqa {
            cmdline: "test=recovery-test",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "recovery-flag-test",
        payload: Payload::Zelqa {
            cmdline: "test=recovery-flag-test",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "ab-image-boot",
        payload: Payload::Zelqa {
            cmdline: "test=ab-boot",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "app-test",
        payload: Payload::Zelqa {
            cmdline: "test=app-test",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "uninstall",
        payload: Payload::Zelqa {
            cmdline: "test=uninstall",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "rng",
        payload: Payload::Zelqa {
            cmdline: "test=rng",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "aslr",
        payload: Payload::Zelqa {
            cmdline: "test=aslr",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "wx",
        payload: Payload::Zelqa { cmdline: "test=wx" },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "security",
        payload: Payload::Zelqa {
            cmdline: "test=security",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::ArmMax,
    },
    QemuTest {
        name: "syscall-fuzz",
        payload: Payload::Zelqa {
            cmdline: "test=syscall-fuzz",
        },
        base_timeout_secs: 20,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "driver-restart",
        payload: Payload::Zelqa {
            cmdline: "test=driver-restart",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "driver-net",
        payload: Payload::Zelqa {
            cmdline: "test=driver-net",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "net-dhcp",
        payload: Payload::Zelqa {
            cmdline: "test=net-dhcp",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "net-dns",
        payload: Payload::Zelqa {
            cmdline: "test=net-dns",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "net-http",
        payload: Payload::Zelqa {
            cmdline: "test=net-http",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "net-tls",
        payload: Payload::Zelqa {
            cmdline: "test=net-tls",
        },
        base_timeout_secs: 120,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "net-stress",
        payload: Payload::Zelqa {
            cmdline: "test=net-stress",
        },
        base_timeout_secs: 180,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "driver-gpu",
        payload: Payload::Zelqa {
            cmdline: "test=driver-gpu",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "driver-input",
        payload: Payload::Zelqa {
            cmdline: "test=driver-input",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "elf",
        payload: Payload::Zelqa {
            cmdline: "test=elf",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "tasks",
        payload: Payload::Zelqa {
            cmdline: "test=tasks",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "ipc",
        payload: Payload::Zelqa {
            cmdline: "test=ipc",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "rights",
        payload: Payload::Zelqa {
            cmdline: "test=rights",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "copy",
        payload: Payload::Zelqa {
            cmdline: "test=copy",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "keep",
        payload: Payload::Zelqa {
            cmdline: "test=keep",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "call",
        payload: Payload::Zelqa {
            cmdline: "test=call",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "drop",
        payload: Payload::Zelqa {
            cmdline: "test=drop",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "life",
        payload: Payload::Zelqa {
            cmdline: "test=life",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "kguard",
        payload: Payload::Zelqa {
            cmdline: "test=kguard",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "ipc-bench",
        payload: Payload::Zelqa {
            cmdline: "test=ipc-bench",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "mem",
        payload: Payload::Zelqa {
            cmdline: "test=mem",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "mem-life",
        payload: Payload::Zelqa {
            cmdline: "test=mem-life",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "room",
        payload: Payload::Zelqa {
            cmdline: "test=room",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "display",
        payload: Payload::Zelqa {
            cmdline: "test=display",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // A normal boot with real-looking disks attached must not write to them.
        name: "boot-keeps-disks",
        payload: Payload::SystemImage {
            expect: "display: desktop ready",
        },
        base_timeout_secs: 40,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // Mouse and keyboard reach the desktop on a normal boot.
        name: "desktop-input",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // A normal boot with a sound card: the desktop is heard when it is ready.
        name: "desktop-sound",
        payload: Payload::SystemImage {
            expect: "audio: chime played",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // Every app of the dock opened and ended, round after round: no panic, nothing
        // that falls, and no growth of the memory in use.
        name: "endurance",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The welcome from the page about ZELQA to its last step.
        name: "app-welcome",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 90,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The same with no USB controller: the keyboard and mouse built into a PC.
        name: "desktop-ps2",
        payload: Payload::SystemImage {
            expect: "ps2: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: Some(Arch::X86_64),
        machine: Machine::Standard,
    },
    QemuTest {
        // A Varde app in a process of its own, in a window on the desktop.
        name: "app-window",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The file manager, a Varde app, making a folder on the machine's file system.
        name: "app-files",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The picture viewer, a Varde app, opened from the dock.
        name: "app-images",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // A user made in the welcome of a new disk; the next start is locked.
        name: "new-user",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 90,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // A disk with a user: the machine is locked until the right password is typed.
        name: "login",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The terminal, a Varde app, running a command.
        name: "app-terminal",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The browser, a Varde app, fetching a page from the host.
        name: "app-nett",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The system app, a Varde app, listing what runs.
        name: "app-system",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // A normal boot with a network card gets an address.
        name: "net-normal",
        payload: Payload::SystemImage {
            expect: "net: this machine is 10.0.2.15",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // A normal boot with only an Intel card, as VMware gives, gets an address.
        name: "e1000e-normal",
        payload: Payload::SystemImage {
            expect: "net: this machine is 10.0.2.15",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // A normal boot with only a USB network card gets an address over it.
        name: "usb-net",
        payload: Payload::SystemImage {
            expect: "net: this machine is 10.0.2.15",
        },
        base_timeout_secs: 90,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // app-files with a data disk: what was made is on it, and is back after a restart.
        name: "storage",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The same with the absolute pointer VirtualBox offers instead of a mouse.
        name: "desktop-tablet",
        payload: Payload::SystemImage {
            expect: "xhci: input ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The machine's clock is on the desktop, and moves on by itself.
        name: "clock",
        payload: Payload::SystemImage {
            expect: "display: desktop ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The ISO for VirtualBox and VMware Fusion boots to the desktop.
        name: "iso-boot",
        payload: Payload::SystemImage {
            expect: "display: desktop ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The display service measures the machine at rest and at work.
        name: "usage",
        payload: Payload::Zelqa {
            cmdline: "test=usage",
        },
        base_timeout_secs: 60,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The display service exits once and must draw the desktop again.
        name: "display-restart",
        payload: Payload::Zelqa {
            cmdline: "test=display-restart",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The way from the Wi-Fi driver to the page in Settings and back: the list, and
        // a network joined with its password. The driver pretends to have a card.
        name: "wifi-page",
        payload: Payload::Zelqa {
            cmdline: "test=wifi-page",
        },
        base_timeout_secs: 90,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // The screen reader is started on an open app and says what is in it.
        name: "reader",
        payload: Payload::Zelqa {
            cmdline: "test=reader",
        },
        base_timeout_secs: 90,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "xfer",
        payload: Payload::Zelqa {
            cmdline: "test=xfer",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "fp",
        payload: Payload::Zelqa { cmdline: "test=fp" },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "guard",
        payload: Payload::Zelqa {
            cmdline: "test=guard",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "idle",
        payload: Payload::Zelqa {
            cmdline: "test=idle",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "vectors",
        payload: Payload::Zelqa {
            cmdline: "test=vectors",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "image-boot",
        payload: Payload::SystemImage {
            expect: "display: desktop ready",
        },
        base_timeout_secs: 30,
        // A normal boot must end on the desktop: compared with the host render.
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        // As much memory as a desktop virtual machine gets. The firmware puts
        // the kernel high, above what a small machine ever uses.
        name: "boot-4g",
        payload: Payload::SystemImage {
            expect: "display: desktop ready",
        },
        base_timeout_secs: 60,
        screen: true,
        golden: true,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "hp-pc-boot",
        payload: Payload::SystemImage {
            expect: "display: desktop ready",
        },
        base_timeout_secs: 40,
        // The GPT disk for the HP PC must boot through OVMF and show a desktop.
        // Golden tests run on both arches, and image-boot already compares the boot-screen
        // golden on both; here the serial boot line and the screen check are the verdict.
        screen: true,
        golden: false,
        only: Some(Arch::X86_64),
        machine: Machine::Standard,
    },
    QemuTest {
        name: "vmware-fusion-boot",
        payload: Payload::SystemImage {
            expect: "display: desktop ready",
        },
        base_timeout_secs: 40,
        // The ARM64 GPT disk is opened through its VMware VMDK descriptor and must boot
        // through AAVMF with a desktop (see hp-pc-boot for why golden is false).
        screen: true,
        golden: false,
        only: Some(Arch::Aarch64),
        machine: Machine::Standard,
    },
    QemuTest {
        name: "loader-missing",
        payload: Payload::BrokenKernel {
            broken: image::BrokenKernel::Missing,
            expect: "zelqa-boot: error: kernel not found at \\zelqa\\kernel.elf",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "loader-corrupt",
        payload: Payload::BrokenKernel {
            broken: image::BrokenKernel::Truncated,
            expect: "zelqa-boot: error: kernel.elf is malformed",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
    QemuTest {
        name: "loader-wrong-arch",
        payload: Payload::BrokenKernel {
            broken: image::BrokenKernel::OtherArch,
            expect: "zelqa-boot: error: kernel.elf is for another CPU architecture",
        },
        base_timeout_secs: 30,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    },
];

/// Golden comparison policy: our own pixels through GOP Blt, captured losslessly by QMP
/// screendump, so the match must be exact (decision D14).
pub const GOLDEN_CHANNEL_TOLERANCE: u8 = 0;
pub const GOLDEN_MAX_DIFF_PERMILLE: usize = 0;

/// Where a benchmark value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricSource {
    /// A guest line `ZELQA-METRIC <name> <value>`.
    Guest(&'static str),
    /// Wall time from QEMU start to the test's PASS line, in whole milliseconds.
    ElapsedMs,
}

/// One measured metric: its name in `build/bench.json`, the QEMU test that
/// produces it, its unit, its source and the limits (M16 T1/T9). Hardware
/// limits are the promises in `AGENTS.md` part 7; TCG limits are measured on
/// this host (D77) and the results are marked "estimert".
#[derive(Debug, Clone, Copy)]
pub struct MetricSpec {
    pub name: &'static str,
    pub test: &'static str,
    pub unit: &'static str,
    pub source: MetricSource,
    pub hw_limit: u64,
    pub tcg_x86_limit: u64,
    pub tcg_arm_limit: u64,
}

pub const BENCH_METRICS: &[MetricSpec] = &[
    MetricSpec {
        name: "boot_to_desktop_ms",
        test: "boot-bench",
        unit: "ms",
        source: MetricSource::ElapsedMs,
        hw_limit: 3_000,
        tcg_x86_limit: 30_000,
        tcg_arm_limit: 30_000,
    },
    MetricSpec {
        name: "mem_desktop_kib",
        test: "mem-bench",
        unit: "KiB",
        source: MetricSource::Guest("mem_desktop_kib"),
        hw_limit: 153_600,
        tcg_x86_limit: 153_600,
        tcg_arm_limit: 153_600,
    },
    MetricSpec {
        name: "app_first_frame_us",
        test: "app-frame-bench",
        unit: "us",
        source: MetricSource::Guest("app_first_frame_us"),
        hw_limit: 100_000,
        tcg_x86_limit: 5_000_000,
        tcg_arm_limit: 6_000_000,
    },
    MetricSpec {
        name: "gfx_frame_us",
        test: "gfx-bench",
        unit: "us",
        source: MetricSource::Guest("gfx_frame_us"),
        hw_limit: 16_600,
        tcg_x86_limit: 12_000_000,
        tcg_arm_limit: 8_000_000,
    },
    MetricSpec {
        name: "gfx_p99_us",
        test: "gfx-bench",
        unit: "us",
        source: MetricSource::Guest("gfx_p99_us"),
        hw_limit: 16_600,
        tcg_x86_limit: 15_000_000,
        tcg_arm_limit: 10_000_000,
    },
    MetricSpec {
        name: "search_query_us",
        test: "search-bench",
        unit: "us",
        source: MetricSource::Guest("search_query_us"),
        hw_limit: 50_000,
        tcg_x86_limit: 50_000,
        tcg_arm_limit: 50_000,
    },
    MetricSpec {
        name: "ipc_roundtrip_ns",
        test: "ipc-bench",
        unit: "ns",
        source: MetricSource::Guest("ipc_roundtrip_ns"),
        hw_limit: 200_000,
        tcg_x86_limit: 200_000,
        tcg_arm_limit: 200_000,
    },
    MetricSpec {
        name: "boot_to_pass",
        test: "boot",
        unit: "ms",
        source: MetricSource::ElapsedMs,
        hw_limit: 10_000,
        tcg_x86_limit: 15_000,
        tcg_arm_limit: 20_000,
    },
    MetricSpec {
        name: "kernel_boot_to_pass",
        test: "kernel-boot",
        unit: "ms",
        source: MetricSource::ElapsedMs,
        hw_limit: 8_000,
        tcg_x86_limit: 25_000,
        tcg_arm_limit: 30_000,
    },
];

/// The limit for a metric on one architecture and accelerator.
pub fn metric_limit(spec: &MetricSpec, a: Arch, accel: arch::Accel) -> u64 {
    if accel.is_hardware() {
        spec.hw_limit
    } else if a == Arch::X86_64 {
        spec.tcg_x86_limit
    } else {
        spec.tcg_arm_limit
    }
}

/// Extracts one `ZELQA-METRIC <name> <value>` value from a guest log.
fn metric_value(log: &[String], name: &str) -> Option<u64> {
    let prefix = format!("ZELQA-METRIC {name} ");
    log.iter().find_map(|line| {
        line.trim()
            .strip_prefix(&prefix)
            .and_then(|v| v.trim().parse().ok())
    })
}

/// True when `median` is more than 10 % above `baseline` (M16 T9).
pub fn is_regression(median: u64, baseline: u64) -> bool {
    if baseline == 0 {
        return median > 0;
    }
    median.saturating_mul(10) > baseline.saturating_mul(11)
}

/// One saved baseline value in `docs/bench-baseline.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineEntry {
    pub metric: String,
    pub unit: String,
    pub arch: String,
    pub accel: String,
    pub value: u64,
}

fn json_string_field(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\": \"");
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn json_number_field(line: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\": ");
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Parses `docs/bench-baseline.json`: one flat object per line inside the
/// `baseline` array. Any object line missing a field is an error.
fn parse_baseline(text: &str) -> Result<Vec<BaselineEntry>, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if !line.starts_with('{') || !line.contains("\"metric\":") {
            continue;
        }
        let field = |key: &str| {
            json_string_field(line, key)
                .ok_or_else(|| format!("baseline line {} has no {key}", i + 1))
        };
        out.push(BaselineEntry {
            metric: field("metric")?,
            unit: field("unit")?,
            arch: field("arch")?,
            accel: field("accel")?,
            value: json_number_field(line, "value")
                .ok_or_else(|| format!("baseline line {} has no numeric value", i + 1))?,
        });
    }
    Ok(out)
}

fn format_baseline(entries: &[BaselineEntry]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| (&a.metric, &a.arch, &a.accel).cmp(&(&b.metric, &b.arch, &b.accel)));
    let rows: Vec<String> = sorted
        .iter()
        .map(|e| {
            format!(
                "    {{\"metric\": \"{}\", \"unit\": \"{}\", \"arch\": \"{}\", \"accel\": \"{}\", \"value\": {}}}",
                e.metric, e.unit, e.arch, e.accel, e.value
            )
        })
        .collect();
    format!(
        "{{\n  \"schema\": 1,\n  \"baseline\": [\n{}\n  ]\n}}\n",
        rows.join(",\n")
    )
}

/// Replaces the entries measured in this run and keeps other architectures
/// and accelerators, so a TCG host never erases hardware numbers.
fn merge_baseline(existing: &[BaselineEntry], measured: &[BaselineEntry]) -> Vec<BaselineEntry> {
    let mut out: Vec<BaselineEntry> = existing
        .iter()
        .filter(|e| {
            !measured
                .iter()
                .any(|m| m.metric == e.metric && m.arch == e.arch && m.accel == e.accel)
        })
        .cloned()
        .collect();
    out.extend(measured.iter().cloned());
    out.sort_by(|a, b| (&a.metric, &a.arch, &a.accel).cmp(&(&b.metric, &b.arch, &b.accel)));
    out
}

/// Host packages: linted and unit-tested on the build machine.
const HOST_PACKAGES: &[&str] = &[
    "zelqa-efi",
    "zelqa-elf",
    "zelqa-bootinfo",
    "zelqa-acpi",
    "zelqa-aml",
    "zelqa-design",
    "zelqa-font",
    "zelqa-gfx",
    "zelqa-input",
    "zelqa-wifi",
    "zelqa-wpa",
    "zelqa-shell",
    "zelqa-fetch",
    "surfy",
    "zelqa-net",
    "zelqa-ui",
    "zelqa-look",
    "zelqa-varde",
    "zelqa-window",
    "zelqa-desktop",
    "zelqa-pictures",
    "zelqa-png",
    "zelqa-audio",
    "zelqa-jpeg",
    "zelqa-draw",
    "zelqa-woff",
    "zelqa-fdt",
    "zelqa-frames",
    "zelqa-heap",
    "zelqa-paging",
    "zelqa-sched",
    "zelqa-ledger",
    "zelqa-gate",
    "zelqa-registry",
    "zelqa-initrd",
    "zelqa-manifest",
    "zelqa-package",
    "zelqa-rng",
    "zelqa-user",
    "zelqa-konto",
    "zelqa-update",
    "zelqa-alloc",
    "zelqa-pci",
    "zelqa-virtio",
    "zelqa-search",
    "zelqa-fs",
    "zelqa-store",
    "zelqa-experience",
    "zelqa-browser",
    "zelqa-js",
    "zelqa-page",
    "zelqa-wasm",
    "varde-rt",
    "varde-wasm",
    "xtask",
];
/// Packages that only build for UEFI targets.
const UEFI_PACKAGES: &[&str] = &["boot-smoke", "screen-pattern", image::LOADER_PACKAGE];
/// Libraries that are linted for the UEFI targets (and built through the apps above).
const UEFI_LIBRARIES: &[&str] = &["zelqa-uefi-app"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("check") => check(),
        // Only the host renders of the screens, for a quick look while drawing.
        Some("scenes") => scenes::check(&ALL, bless_requested()),
        Some("build") => arch_arg(&args, 1).and_then(|a| build(&a)),
        Some("image") => arch_arg(&args, 1).and_then(|a| make_images(&a)),
        Some("repro") => arch_arg(&args, 1).and_then(|a| repro::repro(&a)),
        Some("test") => arch_arg(&args, 1).and_then(|a| test(&a, args.get(2).map(String::as_str))),
        Some("run") => {
            arch_arg(&args, 1).and_then(|a| run_qemu(&a, args.get(2).map(String::as_str)))
        }
        Some("stress") => arch_arg(&args, 1).and_then(|a| {
            let name = args.get(2).map(String::as_str).unwrap_or("boot");
            let runs = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(50);
            stress(&a, name, runs)
        }),
        Some("fuzz-soak") => {
            let minutes = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(30);
            fuzz_soak(minutes)
        }
        Some("endurance") => match args.get(1).and_then(|n| n.parse::<u64>().ok()) {
            Some(hours) if hours > 0 => {
                endurance::LIMIT_S.store(hours * 3600, std::sync::atomic::Ordering::Relaxed);
                arch_arg(&args, 2).and_then(|a| test(&a, Some("endurance")))
            }
            _ => Err("usage: cargo xtask endurance <hours> [x86|arm|all]".into()),
        },
        Some("bench") => {
            let update = match args.get(1).map(String::as_str) {
                None => Ok(false),
                Some("--update-baseline") => Ok(true),
                Some(other) => Err(format!(
                    "unknown bench option {other:?}; usage: cargo xtask bench [--update-baseline]"
                )),
            };
            update
                .and_then(|u| refuse_bless("bench").map(|_| u))
                .and_then(|u| strict_accel().map(|_| u))
                .and_then(bench)
        }
        Some("ci") => refuse_bless("ci")
            .and_then(|_| strict_accel())
            .and_then(|_| check())
            .and_then(|_| test(&ALL, None))
            .and_then(|_| bench(false)),
        _ => Err(usage()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `ci` and `bench` refuse to run without the hardware acceleration this host should provide,
/// and say so before doing any work.
fn strict_accel() -> Result<(), String> {
    STRICT_ACCEL.store(true, std::sync::atomic::Ordering::Relaxed);
    match ALL.iter().find_map(|a| a.accel_problem()) {
        Some(problem) => Err(problem),
        None => Ok(()),
    }
}

/// Value of `ZELQA_BLESS`, if set at all.
fn bless_env() -> Option<std::ffi::OsString> {
    std::env::var_os("ZELQA_BLESS")
}

/// True when golden images should be rewritten instead of compared (`ZELQA_BLESS=1`).
fn bless_requested() -> bool {
    bless_env().is_some_and(|v| v == "1")
}

/// `ci` and `bench` are proofs: they must compare against the committed goldens, never rewrite
/// them. Any `ZELQA_BLESS` value (even `0` or empty) is refused so there is no doubt (D15).
fn refuse_bless(command: &str) -> Result<(), String> {
    bless_refusal(command, bless_env().as_deref())
}

fn bless_refusal(command: &str, value: Option<&std::ffi::OsStr>) -> Result<(), String> {
    match value {
        None => Ok(()),
        Some(v) => Err(format!(
            "`{command}` refuses to run with ZELQA_BLESS set (value {v:?}): it would rewrite the golden \
             images it is meant to check. Unset it; bless with `ZELQA_BLESS=1 just test <arch> <name>`."
        )),
    }
}

fn usage() -> String {
    "usage: cargo xtask <check | build [arch] | image [arch] | repro [arch] | test [arch] [name] | run <arch> [name] | stress <arch> [name] [runs] | fuzz-soak [minutes] | bench | endurance <hours> [arch] | ci>\n       arch = x86 | arm | all".into()
}

fn arch_arg(args: &[String], i: usize) -> Result<Vec<Arch>, String> {
    Arch::parse(args.get(i).map(String::as_str).unwrap_or("all"))
}

/// Fast checks: formatting, SPDX headers, clippy without warnings, host tests, UEFI builds.
fn check() -> Result<(), String> {
    toolchain_check()?;
    run(cmd("cargo").args(["fmt", "--all", "--check"]))?;
    spdx_check()?;
    no_ignored_tests()?;
    let mut clippy = cmd("cargo");
    clippy.args(["clippy", "--all-targets"]);
    for p in HOST_PACKAGES {
        clippy.args(["--package", p]);
    }
    run(clippy.args(["--", "-D", "warnings"]))?;
    for a in ALL {
        let mut c = cmd("cargo");
        c.args(["clippy", "--release", "--target", a.uefi_target()]);
        for p in UEFI_PACKAGES.iter().chain(UEFI_LIBRARIES) {
            c.args(["--package", p]);
        }
        run(c.args(["--", "-D", "warnings"]))?;
        run(cmd("cargo").args([
            "clippy",
            "--release",
            "--target",
            a.kernel_target(),
            "--package",
            image::KERNEL_PACKAGE,
            "--",
            "-D",
            "warnings",
        ]))?;
    }
    let mut test = cmd("cargo");
    test.arg("test");
    for p in HOST_PACKAGES {
        test.args(["--package", p]);
    }
    run(&mut test)?;
    // Host renders of the kernel's screens must equal the goldens the QEMU tests use.
    scenes::check(&ALL, bless_requested())?;
    build(&ALL)?;
    eprintln!("check: OK");
    Ok(())
}

fn first_line_of(program: &str, args: &[&str]) -> Result<String, String> {
    let out = cmd(program)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string())
}

/// Extracts the first dotted version number (e.g. `10.0.13`) from a `--version` line.
fn version_in(line: &str) -> Option<&str> {
    line.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .find(|w| w.split('.').filter(|p| !p.is_empty()).count() >= 2)
}

/// Shows the tools actually in use. rustc must match `rust-toolchain.toml`. Firmware
/// must be a path named in `docs/toolchain.md` (or the check says how to record it).
/// just and QEMU versions are reported and do not fail the check (D73).
fn toolchain_check() -> Result<(), String> {
    let root = repo_root();
    let pinned =
        std::fs::read_to_string(root.join("rust-toolchain.toml")).map_err(|e| e.to_string())?;
    let channel = pinned
        .lines()
        .find_map(|l| l.trim().strip_prefix("channel = "))
        .map(|v| v.trim_matches('"').to_string())
        .ok_or("rust-toolchain.toml has no channel")?;
    let doc = std::fs::read_to_string(root.join("docs/toolchain.md")).map_err(|e| e.to_string())?;
    let mut problems = Vec::new();
    let rustc = first_line_of("rustc", &["--version"])?;
    println!("toolchain: {rustc}");
    if version_in(&rustc) != Some(channel.as_str()) {
        problems.push(format!(
            "rustc is '{rustc}' but rust-toolchain.toml pins {channel}"
        ));
    }
    let just = first_line_of("just", &["--version"])?;
    println!("toolchain: {just}");
    // just and QEMU versions are printed, not required to already be written down.
    // A stock Ubuntu image often has different package versions than the hosts
    // recorded in docs/toolchain.md, and that mismatch is not a broken toolchain.
    let just_ver = version_in(&just).unwrap_or("?");
    if !doc.contains(just_ver) {
        println!(
            "toolchain: just {just_ver} is not listed in docs/toolchain.md. \
             The tool ran. Add this version there if this machine should be a recorded host."
        );
    }
    for a in ALL {
        let q = first_line_of(a.qemu_binary(), &["--version"])?;
        println!("toolchain: {}: {q}", a.qemu_binary());
        let qver = version_in(&q).unwrap_or("?");
        if !doc.contains(qver) {
            println!(
                "toolchain: QEMU {qver} is not listed in docs/toolchain.md. \
                 The binary ran. Add this version there if this machine should be a recorded host."
            );
        }
        let fw = a.firmware()?;
        println!(
            "toolchain: {} firmware: {} + {}",
            a.name(),
            fw.code.display(),
            fw.vars.display()
        );
        let code = fw.code.to_string_lossy();
        let vars = fw.vars.to_string_lossy();
        if !doc.contains(code.as_ref()) {
            problems.push(format!(
                "firmware '{code}' is not listed in docs/toolchain.md. \
                 Install edk2 at a path that file already names, add this path to it, \
                 or set ZELQA_FW_CODE_{} to a listed file.",
                a.name().to_ascii_uppercase()
            ));
        }
        if !doc.contains(vars.as_ref()) {
            problems.push(format!(
                "firmware vars '{vars}' is not listed in docs/toolchain.md. \
                 Install edk2 at a path that file already names, add this path to it, \
                 or set ZELQA_FW_VARS_{} to a listed file.",
                a.name().to_ascii_uppercase()
            ));
        }
        let accel = a.accel();
        println!("toolchain: {} accelerator: {}", a.name(), accel.name());
        if let Some(p) = a.accel_problem() {
            eprintln!("{p}");
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "toolchain does not match its documentation:\n  {}",
            problems.join("\n  ")
        ))
    }
}

/// Every tracked source file must carry an SPDX line (AGENTS.md and LICENSE are verbatim texts).
fn spdx_check() -> Result<(), String> {
    let out = cmd("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    let listing = String::from_utf8_lossy(&out.stdout);
    let exempt = ["AGENTS.md", "LICENSE", "Cargo.lock"];
    let checked_ext = [".rs", ".toml", ".md", ".sh"];
    let mut missing = Vec::new();
    for f in listing.lines() {
        let is_checked =
            f == "justfile" || f == ".gitignore" || checked_ext.iter().any(|e| f.ends_with(e));
        if exempt.contains(&f) || !is_checked {
            continue;
        }
        let path = repo_root().join(f);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        // The Varde runtime is under Varde's own licence; everything else is Apache-2.0.
        let licence = if f.starts_with("third_party/varde/") {
            "SPDX-License-Identifier: LicenseRef-VTL-1.0"
        } else {
            "SPDX-License-Identifier: Apache-2.0"
        };
        if !text.lines().take(3).any(|l| l.contains(licence)) {
            missing.push(f.to_string());
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("missing SPDX header in: {}", missing.join(", ")))
    }
}

/// AGENTS.md part 2: tests are never skipped. `#[ignore]` anywhere in our Rust code fails
/// `check`, so a skipped test cannot slip in.
fn no_ignored_tests() -> Result<(), String> {
    let out = cmd("git")
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "*.rs",
        ])
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    let needle = ["#[", "ignore"].concat();
    let mut found = Vec::new();
    for f in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(text) = std::fs::read_to_string(repo_root().join(f)) else {
            continue;
        };
        for (i, l) in text.lines().enumerate() {
            if l.trim_start().starts_with(&needle) {
                found.push(format!("{f}:{}", i + 1));
            }
        }
    }
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "ignored tests are not allowed: {}",
            found.join(", ")
        ))
    }
}

fn build(arches: &[Arch]) -> Result<(), String> {
    for &a in arches {
        for p in UEFI_PACKAGES {
            image::build_efi(a, p)?;
        }
        image::build_kernel(a)?;
    }
    Ok(())
}

fn esp_for(a: Arch, t: &QemuTest) -> Result<std::path::PathBuf, String> {
    let esp = image::build_dir(a, t.name).join("esp.img");
    match t.payload {
        Payload::App(package) => {
            let efi = image::build_efi(a, package)?;
            image::make_esp(a, &efi, &esp)?;
        }
        Payload::Zelqa { cmdline } => {
            // aarch64 NoConsole: the loader hides the UART in a copy of the firmware
            // device tree (UEFI ignores QEMU `-dtb`). The GIC and timer stay.
            let line;
            let cmdline = if t.machine == Machine::NoConsole && a == Arch::Aarch64 {
                line = format!("{cmdline} console=none");
                line.as_str()
            } else {
                cmdline
            };
            image::make_zelqa_esp(a, Some(cmdline), &esp)?;
        }
        Payload::BrokenKernel { broken, .. } => image::make_broken_esp(a, broken, &esp)?,
        Payload::SystemImage { .. } => {
            // Boot a copy, so a running `just run` never shares the file with a test.
            let dir = image::build_dir(a, t.name);
            std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
            if t.name == "iso-boot" {
                // Boots the CD added in `launch_for`; the default drive is blank.
                let iso = repo_root().join(format!("build/zelqa-{}.iso", a.name()));
                image::make_zelqa_iso(a, &iso)?;
                std::fs::write(&esp, vec![0u8; 1024 * 1024])
                    .map_err(|e| format!("write {}: {e}", esp.display()))?;
            } else if t.name == "vmware-fusion-boot" {
                // The test boots the VMDK added in `launch_for`; the default
                // drive is a small blank disk that boot order skips.
                let _ = make_platform_image(a)?;
                std::fs::write(&esp, vec![0u8; 1024 * 1024])
                    .map_err(|e| format!("write {}: {e}", esp.display()))?;
            } else {
                let img = if t.name == "hp-pc-boot" {
                    make_platform_image(a)?.remove(0)
                } else {
                    make_image(a)?
                };
                std::fs::copy(&img, &esp)
                    .map_err(|e| format!("copy {} -> {}: {e}", img.display(), esp.display()))?;
            }
        }
    }
    Ok(esp)
}

/// `just image`: bootable ESP images for each architecture: zelqa-boot plus the kernel, with
/// no command line (normal boot).
fn make_images(arches: &[Arch]) -> Result<(), String> {
    let sys = make_system_image()?;
    let sys_size = std::fs::metadata(&sys).map(|m| m.len()).unwrap_or(0);
    println!("system image: {} ({sys_size} bytes)", sys.display());
    for &a in arches {
        let out = make_image(a)?;
        let esp_size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        println!("image: {} ({} MiB)", out.display(), esp_size >> 20);
        let ab = make_ab_disk_image(a)?;
        let ab_size = std::fs::metadata(&ab).map(|m| m.len()).unwrap_or(0);
        let mut total = sys_size
            .checked_add(esp_size)
            .and_then(|n| n.checked_add(ab_size))
            .ok_or("image size overflow")?;
        for platform in make_platform_image(a)? {
            let size = std::fs::metadata(&platform).map(|m| m.len()).unwrap_or(0);
            println!("platform image: {} ({} bytes)", platform.display(), size);
            total = total.checked_add(size).ok_or("image size overflow")?;
        }
        println!("system image set for {}: {total} bytes", a.name());
        println!(
            "ab disk: {} ({} MiB); total system image {} bytes",
            ab.display(),
            ab_size >> 20,
            total
        );
    }
    Ok(())
}

/// Writes `build/zelqa-<arch>.img` (zelqa-boot + kernel, no command line) and returns its path.
fn make_image(a: Arch) -> Result<std::path::PathBuf, String> {
    let out = repo_root()
        .join("build")
        .join(format!("zelqa-{}.img", a.name()));
    image::make_zelqa_esp(a, None, &out)?;
    Ok(out)
}

const HP_DISK_GUID: [u8; 16] = [
    0x5a, 0x45, 0x4c, 0x51, 0x41, 0x48, 0x50, 0x40, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
];
const HP_PART_GUID: [u8; 16] = [
    0x5a, 0x45, 0x4c, 0x51, 0x41, 0x48, 0x50, 0x40, 0x80, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02,
];
const FUSION_DISK_GUID: [u8; 16] = [
    0x5a, 0x45, 0x4c, 0x51, 0x41, 0x46, 0x55, 0x40, 0x80, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
];
const FUSION_PART_GUID: [u8; 16] = [
    0x5a, 0x45, 0x4c, 0x51, 0x41, 0x46, 0x55, 0x40, 0x80, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02,
];

/// M17 T10: a GPT disk image for the target machine. HP-PC gets a raw x86-64
/// GPT disk; VMware Fusion gets an ARM64 GPT disk plus a flat VMDK descriptor.
fn make_platform_image(a: Arch) -> Result<Vec<std::path::PathBuf>, String> {
    let iso = repo_root().join(format!("build/zelqa-{}.iso", a.name()));
    image::make_zelqa_iso(a, &iso)?;
    let mut images = make_disk_images(a)?;
    images.push(iso);
    Ok(images)
}

fn make_disk_images(a: Arch) -> Result<Vec<std::path::PathBuf>, String> {
    match a {
        Arch::X86_64 => {
            let out = repo_root().join("build/zelqa-hp-pc-x86_64.img");
            image::make_zelqa_gpt(a, &out, HP_DISK_GUID, HP_PART_GUID, None)?;
            // The same system, with the log left on the screen to be photographed.
            let diag = repo_root().join("build/zelqa-hp-diag-x86_64.img");
            image::make_zelqa_gpt(a, &diag, HP_DISK_GUID, HP_PART_GUID, Some("diag=1"))?;
            // Not one of the system images: it is for finding faults.
            println!("diagnostic image: {}", diag.display());
            Ok(vec![out])
        }
        Arch::Aarch64 => {
            let out = repo_root().join("build/zelqa-vmware-fusion-aarch64.img");
            image::make_zelqa_gpt(a, &out, FUSION_DISK_GUID, FUSION_PART_GUID, None)?;
            // Platform ESPs are 128 MiB (see image::make_zelqa_gpt); use the
            // same size computation as the image builder for the extent.
            let sectors = image::gpt_image_len(image::ESP_SECTORS * 512) / 512;
            if std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0) != sectors * 512 {
                return Err(format!("unexpected platform image size: {}", out.display()));
            }
            let flat = "zelqa-vmware-fusion-aarch64.img";
            let desc = image::vmdk_descriptor(flat, sectors, 0x5a4c_0001);
            let vmdk = out.with_extension("vmdk");
            std::fs::write(&vmdk, desc).map_err(|e| format!("write {}: {e}", vmdk.display()))?;
            Ok(vec![out, vmdk])
        }
    }
}

fn launch_for(
    a: Arch,
    t: &QemuTest,
    esp: std::path::PathBuf,
    headless: bool,
) -> Result<qemu::Launch, String> {
    let dir = image::build_dir(a, t.name);
    let mut extra_args = Vec::new();
    if t.name == "driver-block"
        || t.name == "driver-restart"
        || t.name == "fs-test"
        || t.name == "install-test"
        || t.name == "update-install"
        || t.name == "app-test"
    {
        // A raw disk for the virtio-blk driver or installer.
        let disk = dir.join("disk.img");
        let disk_bytes = if t.name == "fs-test" {
            160 * 1024 * 1024
        } else if t.name == "install-test" || t.name == "update-install" {
            zelqa_update::disk::DISK_BYTES as usize
        } else {
            1024 * 1024
        };
        std::fs::write(&disk, vec![0u8; disk_bytes])
            .map_err(|e| format!("write {}: {e}", disk.display()))?;
        extra_args.push("-drive".to_string());
        extra_args.push(format!(
            "if=none,id=zelqadb,format=raw,file.locking=off,file={}",
            disk.display()
        ));
        extra_args.push("-device".to_string());
        extra_args.push("virtio-blk-pci,drive=zelqadb".to_string());
    }
    if t.name == "driver-input" {
        extra_args.push("-device".to_string());
        extra_args.push("virtio-keyboard-pci".to_string());
        extra_args.push("-device".to_string());
        extra_args.push("virtio-mouse-pci".to_string());
    }
    if t.name == "driver-gpu" {
        extra_args.push("-device".to_string());
        extra_args.push("virtio-gpu-pci".to_string());
    }
    if t.name == "clock" {
        // Half a minute before the time the golden shows.
        extra_args.push("-rtc".to_string());
        extra_args.push("base=2026-11-14T23:12:30".to_string());
    }
    if matches!(
        t.name,
        "desktop-input"
            | "desktop-sound"
            | "app-welcome"
            | "endurance"
            | "desktop-tablet"
            | "display-restart"
            | "reader"
            | "wifi-page"
            | "app-window"
            | "app-files"
            | "app-images"
            | "login"
            | "new-user"
            | "app-terminal"
            | "app-nett"
            | "app-system"
            | "storage"
            | "usb-net"
    ) {
        // Full speed, as VirtualBox's devices are; QEMU's run at high speed.
        let [keyboard, pointer] = if t.name == "desktop-tablet" {
            [
                "usb-kbd,bus=xhci.0,usb_version=1",
                "usb-tablet,bus=xhci.0,usb_version=1",
            ]
        } else {
            ["usb-kbd,bus=xhci.0", "usb-mouse,bus=xhci.0"]
        };
        for device in ["qemu-xhci,id=xhci", keyboard, pointer] {
            extra_args.push("-device".to_string());
            extra_args.push(device.to_string());
        }
    }
    if ["storage", "app-images", "login", "new-user"].contains(&t.name) {
        let disk = dir.join("data.img");
        if t.name == "storage" || t.name == "new-user" {
            storage::new_disk(&disk)?;
        } else if t.name == "login" {
            storage::disk_with_user(&disk)?;
        } else {
            storage::disk_with_pictures(&disk)?;
        }
        extra_args.push("-drive".to_string());
        extra_args.push(format!(
            "if=none,id=zelqadata,format=raw,file.locking=off,file={}",
            disk.display()
        ));
        extra_args.push("-device".to_string());
        extra_args.push("virtio-blk-pci,drive=zelqadata".to_string());
    }
    if t.name == "xhci" || t.name == "xhci-hid" || t.name == "xhci-storage" {
        extra_args.push("-device".to_string());
        extra_args.push("qemu-xhci,id=xhci".to_string());
        if t.name == "xhci-storage" {
            let disk = dir.join("usb.img");
            std::fs::write(&disk, vec![0u8; 1024 * 1024])
                .map_err(|e| format!("write {}: {e}", disk.display()))?;
            extra_args.push("-drive".to_string());
            extra_args.push(format!(
                "if=none,id=usbstick,format=raw,file.locking=off,file={}",
                disk.display()
            ));
            extra_args.push("-device".to_string());
            extra_args.push("usb-storage,drive=usbstick,bus=xhci.0".to_string());
        } else {
            extra_args.push("-device".to_string());
            extra_args.push("usb-kbd,bus=xhci.0".to_string());
            if t.name == "xhci-hid" {
                extra_args.push("-device".to_string());
                extra_args.push("usb-mouse,bus=xhci.0".to_string());
            }
        }
    }
    if t.name == "boot-keeps-disks" {
        let buses = [
            ("keepvirtio", &["virtio-blk-pci,drive=keepvirtio"][..]),
            ("keepnvme", &["nvme,drive=keepnvme,serial=KEEP01"][..]),
            (
                "keepahci",
                &["ich9-ahci,id=ahci", "ide-hd,drive=keepahci,bus=ahci.0"][..],
            ),
            (
                "keepusb",
                &["qemu-xhci,id=xhci", "usb-storage,drive=keepusb,bus=xhci.0"][..],
            ),
        ];
        for (id, devices) in buses {
            let disk = dir.join(format!("{id}.img"));
            std::fs::write(&disk, vec![KEPT_BYTE; KEPT_DISK_BYTES])
                .map_err(|e| format!("write {}: {e}", disk.display()))?;
            extra_args.push("-drive".to_string());
            extra_args.push(format!(
                "if=none,id={id},format=raw,file.locking=off,file={}",
                disk.display()
            ));
            for device in devices {
                extra_args.push("-device".to_string());
                extra_args.push((*device).to_string());
            }
        }
    }
    if t.name == "nvme" {
        let disk = dir.join("nvme.img");
        std::fs::write(&disk, vec![0u8; 1024 * 1024])
            .map_err(|e| format!("write {}: {e}", disk.display()))?;
        extra_args.push("-drive".to_string());
        extra_args.push(format!(
            "if=none,id=nvmedisk,format=raw,file.locking=off,file={}",
            disk.display()
        ));
        extra_args.push("-device".to_string());
        extra_args.push("nvme,drive=nvmedisk,serial=ZELQA01".to_string());
    }
    if t.name == "ahci" {
        let disk = dir.join("ahci.img");
        std::fs::write(&disk, vec![0u8; 1024 * 1024])
            .map_err(|e| format!("write {}: {e}", disk.display()))?;
        extra_args.push("-drive".to_string());
        extra_args.push(format!(
            "if=none,id=ahcidisk,format=raw,file.locking=off,file={}",
            disk.display()
        ));
        extra_args.push("-device".to_string());
        extra_args.push("ich9-ahci,id=ahci".to_string());
        extra_args.push("-device".to_string());
        extra_args.push("ide-hd,drive=ahcidisk,bus=ahci.0,serial=ZELQAHD".to_string());
    }
    if t.name == "e1000e" || t.name == "e1000e-normal" {
        extra_args.push("-netdev".to_string());
        extra_args.push("user,id=zelqanet".to_string());
        extra_args.push("-device".to_string());
        extra_args.push("e1000e,netdev=zelqanet,mac=52:54:00:12:34:57,romfile=".to_string());
    }
    let recorded = t.name == "audio" || t.name == "desktop-sound";
    if t.name == "hda" || recorded {
        let audiodev = if recorded {
            let capture = dir.join("capture.wav");
            let _ = std::fs::remove_file(&capture);
            format!(
                "wav,id=zelqasnd,path={},out.frequency=48000,out.format=s16,out.channels=2",
                capture.display()
            )
        } else {
            "none,id=zelqasnd".to_string()
        };
        extra_args.push("-audiodev".to_string());
        extra_args.push(audiodev);
        extra_args.push("-device".to_string());
        extra_args.push("intel-hda".to_string());
        extra_args.push("-device".to_string());
        if recorded {
            // Output-only codec: the WAV backend records the DAC stream.
            extra_args.push("hda-output,audiodev=zelqasnd".to_string());
        } else {
            extra_args.push("hda-duplex,audiodev=zelqasnd".to_string());
        }
    }
    if t.name == "smp-gic3" {
        extra_args.push("-machine".to_string());
        extra_args.push("gic-version=3".to_string());
    }
    if t.name == "boot-4g" {
        // Given last, this replaces the usual memory size.
        extra_args.push("-m".to_string());
        extra_args.push("4G".to_string());
    }
    if t.name == "iso-boot" {
        let iso = repo_root().join(format!("build/zelqa-{}.iso", a.name()));
        extra_args.push("-drive".to_string());
        extra_args.push(format!(
            "if=none,id=zelqacd,media=cdrom,readonly=on,file.locking=off,file={}",
            iso.display()
        ));
        extra_args.push("-device".to_string());
        match a {
            // q35 has its SATA controller built in.
            Arch::X86_64 => extra_args.push("ide-cd,drive=zelqacd,bus=ide.0".to_string()),
            Arch::Aarch64 => {
                extra_args.push("virtio-scsi-pci,id=scsi".to_string());
                extra_args.push("-device".to_string());
                extra_args.push("scsi-cd,drive=zelqacd,bus=scsi.0".to_string());
            }
        }
    }
    if t.name == "vmware-fusion-boot" {
        let vmdk = repo_root().join("build/zelqa-vmware-fusion-aarch64.vmdk");
        extra_args.push("-drive".to_string());
        extra_args.push(format!(
            "if=none,id=fusiondisk,format=vmdk,file.locking=off,file={}",
            vmdk.display()
        ));
        extra_args.push("-device".to_string());
        extra_args.push("virtio-blk-pci,drive=fusiondisk".to_string());
    }
    if t.name == "driver-net" || t.name.starts_with("net-") || t.name == "app-nett" {
        // QEMU user-mode network with a fixed MAC: slirp answers our ARP request
        // and DHCPv4, and test servers on the host are reachable via 10.0.2.2.
        extra_args.push("-netdev".to_string());
        extra_args.push("user,id=zelqanet".to_string());
        extra_args.push("-device".to_string());
        extra_args
            .push("virtio-net-pci,netdev=zelqanet,mac=52:54:00:12:34:56,romfile=".to_string());
    }
    if t.name == "usb-net" {
        // The only network card is one on USB.
        extra_args.push("-netdev".to_string());
        extra_args.push("user,id=zelqausb".to_string());
        extra_args.push("-device".to_string());
        extra_args.push("usb-net,netdev=zelqausb,bus=xhci.0,mac=52:54:00:12:34:57".to_string());
    }
    let launch = qemu::Launch {
        arch: a,
        accel: a.accel(),
        esp,
        vars: dir.join("vars.fd"),
        qmp: Some(dir.join("qmp.sock")),
        headless,
        acpi: matches!(t.machine, Machine::Standard | Machine::ArmMax)
            || (t.machine == Machine::NoConsole && a == Arch::X86_64),
        serial: t.machine != Machine::NoConsole,
        extra_args,
        cpu: (t.machine == Machine::ArmMax && a == Arch::Aarch64).then(|| "max".to_string()),
    };
    Ok(launch)
}

/// Set by `ci` and `bench`: missing hardware acceleration is an error there, not a warning.
static STRICT_ACCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The golden image a test's screen is compared with: its own, except a normal boot, which
/// must show exactly the boot screen.
fn golden_scene(t: &QemuTest) -> &'static str {
    match t.payload {
        _ if ["desktop-input", "desktop-tablet", "desktop-ps2"].contains(&t.name) => {
            "desktop-contrast"
        }
        _ if t.name == "app-window" => "desktop-overview-chosen",
        _ if t.name == "app-files" || t.name == "storage" => "desktop-files",
        _ if t.name == "app-images" => "desktop-images",
        _ if t.name == "login" => "desktop-sign-in",
        _ if t.name == "new-user" => "desktop-first-start",
        _ if t.name == "app-welcome" => "desktop-welcome",
        _ if t.name == "app-terminal" => "desktop-terminal",
        _ if t.name == "app-nett" => "desktop-nett",
        _ if t.name == "display-restart" || t.name == "reader" => "desktop-empty",
        _ if t.name == "wifi-page" => "desktop-wifi-joined",
        _ if t.name == "clock" => "desktop-clock",
        // A normal boot ends on the desktop, drawn by the display service.
        Payload::SystemImage { .. } => "desktop-empty",
        _ if t.name == "gfx-bench" => "gfx",
        _ if t.name == "boot-bench" => "desktop",
        _ => t.name,
    }
}

/// Content of the disks `boot-keeps-disks` attaches.
const KEPT_BYTE: u8 = 0xa5;
const KEPT_DISK_BYTES: usize = 1024 * 1024;

/// Every pixel must be the gradient the second painter of `test=display` drew.
fn check_display_pattern(png: &std::path::Path) -> Result<(), String> {
    let ppm = png.with_extension("ppm");
    let data = std::fs::read(&ppm).map_err(|e| format!("read screendump: {e}"))?;
    let img = ppm::Image::parse_ppm(&data)?;
    let mut wrong = 0usize;
    for y in 0..img.height {
        for x in 0..img.width {
            let want = [
                (x * 255 / img.width) as u8,
                (y * 255 / img.height) as u8,
                0xc0,
            ];
            let at = (y * img.width + x) * 3;
            wrong += usize::from(img.rgb[at..at + 3] != want);
        }
    }
    if wrong != 0 {
        return Err(format!(
            "screen is not the painter's pattern: {wrong} of {} pixels differ",
            img.width * img.height
        ));
    }
    Ok(())
}

fn run_one(a: Arch, t: &QemuTest) -> Result<qemu::Outcome, String> {
    run_one_impl(a, t, true)
}

/// Runs one test; `enforce_gfx_limit` lets `bench` collect all runs before it
/// applies the regression limit to the median (D102).
fn run_one_impl(a: Arch, t: &QemuTest, enforce_gfx_limit: bool) -> Result<qemu::Outcome, String> {
    if let Some(problem) = a.accel_problem() {
        if STRICT_ACCEL.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(problem);
        }
        eprintln!("{problem}!!!! Continuing under TCG because this is not `ci`/`bench`.\n");
    }
    match t.name {
        "update-boot" => {
            return run_multiboot(
                a,
                t,
                &[
                    ("update-install", "test=update-install"),
                    ("update-apply", "test=update-apply"),
                    ("update-confirm", "test=update-confirm"),
                    ("update-break", "test=update-break"),
                    ("update-boot", "test=update-boot"),
                ],
                "5 boots on one A/B disk (install, update+confirm, broken update, rollback)",
            );
        }
        "recovery-test" => {
            return run_multiboot(
                a,
                t,
                &[
                    ("update-install", "test=update-install"),
                    ("recovery-prepare", "test=recovery-prepare"),
                    ("recovery-test", "test=recovery-test"),
                ],
                "3 boots on one A/B disk (install, corrupt both slots, recovery menu + reinstall)",
            );
        }
        "recovery-flag-test" => {
            return run_multiboot(
                a,
                t,
                &[
                    ("update-install", "test=update-install"),
                    ("recovery-flag-prepare", "test=recovery-flag-prepare"),
                    ("recovery-flag-test", "test=recovery-flag-test"),
                ],
                "3 boots on one A/B disk (install, set recovery flag only, recovery list + slot A + boot)",
            );
        }
        "install-test" => {
            return run_multiboot(
                a,
                t,
                &[
                    ("install-test", "test=install-test"),
                    ("install-boot", "test=install-boot"),
                ],
                "2 boots on one A/B disk (installer, boot installed system with separate /home)",
            );
        }
        "ab-image-boot" => return run_ab_image_boot(a, t),
        _ => {}
    }
    let esp = esp_for(a, t)?;
    let launch = launch_for(a, t, esp, true)?;
    let timeout =
        Duration::from_secs(t.base_timeout_secs * u64::from(arch::timeout_scale(launch.accel)));
    let dir = image::build_dir(a, t.name);
    let screen = dir.join("screen.png");
    let golden = t.golden.then(|| qemu::Golden {
        path: repo_root()
            .join("docs/golden")
            .join(a.name())
            .join(format!("{}.png", golden_scene(t))),
        channel_tolerance: GOLDEN_CHANNEL_TOLERANCE,
        max_diff_permille: GOLDEN_MAX_DIFF_PERMILLE,
        // Belt and braces: even if `refuse_bless` were bypassed, strict runs never bless.
        bless: bless_requested() && !STRICT_ACCEL.load(std::sync::atomic::Ordering::Relaxed),
        masks: scenes::golden_masks(a, golden_scene(t)),
    });
    if t.machine == Machine::NoConsole {
        let golden = golden
            .as_ref()
            .ok_or("a test without a console needs a golden screen")?;
        let golden = qemu::Golden {
            bless: false,
            ..golden.clone()
        };
        return qemu::run_screen_test(&launch, t.name, timeout, &screen, &golden);
    }
    let expect = match t.payload {
        Payload::BrokenKernel { expect, .. } | Payload::SystemImage { expect } => Some(expect),
        _ => None,
    };
    // Host test servers for the network tests stay up for the whole QEMU run.
    let _servers = netserver::start_for(t.name)?;
    if t.name == "storage" {
        // A first start that is turned off with the welcome on the screen: the start
        // that the test drives must be welcomed again.
        let log = dir.join("serial-first.log");
        let first = qemu::run_test(
            &launch,
            t.name,
            Some("keeper: saved"),
            timeout,
            &log,
            None,
            None,
        )?;
        let log = std::fs::read_to_string(log).unwrap_or_default();
        if !first.passed || !log.contains("display: welcome") {
            return Err(format!("storage, the first start: {}", first.summary));
        }
        if !storage::welcome_waits(&dir.join("data.img"))? {
            return Err("storage: the welcome is not marked as waiting on the disk".into());
        }
    }
    let mut outcome = qemu::run_test(
        &launch,
        // `smp-gic3` is the guest's `smp` test on a different machine.
        if t.name == "smp-gic3" { "smp" } else { t.name },
        expect,
        timeout,
        &dir.join("serial.log"),
        t.screen.then_some(screen.as_path()),
        golden.as_ref(),
    )?;
    if t.name == "storage" && outcome.passed {
        // The same disk, a new start of the machine: the files come back.
        let checked = storage::saved_files(&dir.join("data.img")).and_then(|files| {
            let again = qemu::run_test(
                &launch,
                t.name,
                Some("display: settings loaded"),
                timeout,
                &dir.join("serial-again.log"),
                None,
                None,
            )?;
            let log = std::fs::read_to_string(dir.join("serial-again.log")).unwrap_or_default();
            match again.passed {
                true if log.contains("display: welcome") => {
                    Err("after the restart the welcome came again".into())
                }
                true => Ok(files),
                false => Err(format!("after the restart: {}", again.summary)),
            }
        });
        match checked {
            Ok(files) => outcome.summary += &format!("; {files} entries kept over a restart"),
            Err(why) => {
                outcome.passed = false;
                outcome.summary = format!(
                    "FAIL storage [{}, {}]: {why}",
                    a.name(),
                    launch.accel.name()
                );
            }
        }
    }
    if t.name == "new-user" && outcome.passed {
        let empty = golden.as_ref().map(|g| qemu::Golden {
            path: g.path.with_file_name("desktop-empty.png"),
            masks: scenes::golden_masks(a, "desktop-empty"),
            ..g.clone()
        });
        let again = qemu::run_test(
            &launch,
            "new-user-again",
            Some("display: locked"),
            timeout,
            &dir.join("serial-again.log"),
            Some(screen.as_path()),
            empty.as_ref(),
        )?;
        if !again.passed {
            outcome.passed = false;
            outcome.summary = format!(
                "FAIL new-user [{}, {}]: after the restart: {}",
                a.name(),
                launch.accel.name(),
                again.summary
            );
        }
    }
    if t.name == "boot-keeps-disks" && outcome.passed {
        let touched: Vec<&str> = ["keepvirtio", "keepnvme", "keepahci", "keepusb"]
            .into_iter()
            .filter(|id| {
                std::fs::read(dir.join(format!("{id}.img")))
                    .map(|d| d.len() != KEPT_DISK_BYTES || d.iter().any(|&b| b != KEPT_BYTE))
                    .unwrap_or(true)
            })
            .collect();
        let drivers = outcome
            .log
            .iter()
            // The input driver is meant to run; the disks below prove it wrote
            // nothing to the USB stick on the same controller.
            .filter(|l| l.contains("hearth: started driver") && !l.contains("started driver xhci "))
            .count();
        if !touched.is_empty() || drivers != 0 {
            outcome.passed = false;
            outcome.summary = format!(
                "FAIL [{}, {}]: a normal boot started {drivers} self-testing drivers and wrote to {touched:?}",
                a.name(),
                launch.accel.name()
            );
        }
    }
    // Functions above 0 of a device are found: this machine has some at 00:1f.
    if t.name == "hp-pc-boot"
        && outcome.passed
        && !outcome
            .log
            .iter()
            .any(|l| l.contains("pci: 6 device functions"))
    {
        outcome.passed = false;
        outcome.summary = format!(
            "FAIL [{}, {}]: PCI functions above 0 were not listed",
            a.name(),
            launch.accel.name()
        );
    }
    // The guest only says it painted; the captured pixels are the proof.
    if t.name == "display"
        && outcome.passed
        && let Err(why) = check_display_pattern(&screen)
    {
        outcome.passed = false;
        outcome.summary = format!("FAIL [{}, {}]: {why}", a.name(), launch.accel.name());
    }
    if t.name == "ui" && outcome.passed {
        let expected: Vec<String> = zelqa_ui::a11y_dump()
            .into_iter()
            .map(|l| format!("ui-a11y: {l}"))
            .chain(
                zelqa_ui::key_dump()
                    .into_iter()
                    .map(|l| format!("ui-key-a11y: {l}")),
            )
            .collect();
        let got: Vec<String> = outcome
            .log
            .iter()
            .map(|l| l.trim().to_string())
            .filter(|l| l.starts_with("ui-a11y: ") || l.starts_with("ui-key-a11y: "))
            .collect();
        if got != expected {
            outcome.passed = false;
            outcome.summary = format!(
                "FAIL [{}, {}]: ui accessibility dump mismatch: got {} lines, expected {}",
                a.name(),
                launch.accel.name(),
                got.len(),
                expected.len()
            );
        }
    }
    if t.name == "desktop" && outcome.passed {
        let expected: Vec<String> = zelqa_desktop::desktop_a11y()
            .into_iter()
            .map(|l| format!("desktop-a11y: {l}"))
            .chain(
                zelqa_desktop::script_report()
                    .into_iter()
                    .map(|l| format!("desktop-script: {l}")),
            )
            .collect();
        let got: Vec<String> = outcome
            .log
            .iter()
            .map(|l| l.trim().to_string())
            .filter(|l| l.starts_with("desktop-a11y: ") || l.starts_with("desktop-script: "))
            .collect();
        if got != expected {
            outcome.passed = false;
            outcome.summary = format!(
                "FAIL [{}, {}]: desktop a11y/script mismatch: got {} lines, expected {}",
                a.name(),
                launch.accel.name(),
                got.len(),
                expected.len()
            );
        }
    }
    if t.name == "experience"
        && outcome.passed
        && let Err(why) = verify_experience_log(&outcome.log)
    {
        outcome.passed = false;
        outcome.summary = format!(
            "FAIL [{}, {}]: experience: {why}",
            a.name(),
            launch.accel.name()
        );
    }
    if let Some(page) = match t.name {
        "browser" => Some("hjem"),
        "browser-article" => Some("artikkel"),
        "browser-form" => Some("skjema"),
        _ => None,
    } && outcome.passed
        && let Err(why) = verify_browser_log(&outcome.log, page)
    {
        outcome.passed = false;
        outcome.summary = format!(
            "FAIL [{}, {}]: browser: {why}",
            a.name(),
            launch.accel.name()
        );
    }
    if (t.name == "audio" || t.name == "desktop-sound") && outcome.passed {
        let capture = dir.join("capture.wav");
        let heard = |path: &std::path::Path| {
            if t.name == "audio" {
                return verify_capture(path, &expected_mix()?);
            }
            use zelqa_audio::chime::{Chime, ORDINARY};
            // The start of the desktop, and on x86 the notice asked for in Settings,
            // both as loud as they come.
            verify_capture(path, &Chime::Start.samples(ORDINARY))?;
            if a == Arch::X86_64 {
                verify_capture(path, &Chime::Notice.samples(ORDINARY))?;
            }
            Ok(())
        };
        if let Err(first) = heard(&capture) {
            // QEMU's WAV backend runs on real time while TCG guest time jitters
            // on a loaded host, so one recording can have stalled slots. Retry
            // the same strict check once on a fresh recording.
            eprintln!("audio capture check failed ({first}); retrying once");
            let _ = std::fs::copy(&capture, dir.join("capture-retry1.wav"));
            let _ = std::fs::remove_file(&capture);
            outcome = qemu::run_test(
                &launch,
                t.name,
                expect,
                timeout,
                &dir.join("serial.log"),
                None,
                None,
            )?;
            if outcome.passed
                && let Err(why) = heard(&capture)
            {
                outcome.passed = false;
                outcome.summary = format!(
                    "FAIL [{}, {}]: audio capture: {why}",
                    a.name(),
                    launch.accel.name()
                );
            }
        }
    }
    if t.name == "media"
        && outcome.passed
        && let Err(why) = verify_media_log(&outcome.log)
    {
        outcome.passed = false;
        outcome.summary = format!("FAIL [{}, {}]: media: {why}", a.name(), launch.accel.name());
    }
    if t.name == "wasm"
        && outcome.passed
        && let Err(why) = verify_wasm_log(&outcome.log)
    {
        outcome.passed = false;
        outcome.summary = format!("FAIL [{}, {}]: wasm: {why}", a.name(), launch.accel.name());
    }
    if t.name == "ports"
        && outcome.passed
        && let Err(why) = verify_ports_log(&outcome.log)
    {
        outcome.passed = false;
        outcome.summary = format!("FAIL [{}, {}]: ports: {why}", a.name(), launch.accel.name());
    }
    if t.name == "gfx-bench" && outcome.passed && enforce_gfx_limit {
        // M16 T6: both the median and the p99 frame time must be under the limit.
        for name in ["gfx_frame_us", "gfx_p99_us"] {
            let spec = BENCH_METRICS
                .iter()
                .find(|s| s.name == name)
                .ok_or("gfx metric missing from the catalog")?;
            let limit = metric_limit(spec, a, launch.accel);
            match metric_value(&outcome.log, name) {
                Some(us) if us <= limit => {}
                Some(us) => {
                    outcome.passed = false;
                    outcome.summary = format!(
                        "FAIL [{}, {}]: {name} {us} us exceeds the {limit} us limit",
                        a.name(),
                        launch.accel.name()
                    );
                    break;
                }
                None => {
                    outcome.passed = false;
                    outcome.summary = format!(
                        "FAIL [{}, {}]: missing ZELQA-METRIC {name}",
                        a.name(),
                        launch.accel.name()
                    );
                    break;
                }
            }
        }
    }
    Ok(outcome)
}

/// M21: checks a browser QEMU test: the page marker, the accessibility dump
/// of the browser scene and the UI script output must equal the host values.
fn verify_browser_log(log: &[String], page: &str) -> Result<(), String> {
    let expected: Vec<String> = core::iter::once(format!("browser-page: {page}"))
        .chain(
            zelqa_desktop::browser_scene_a11y(page)
                .into_iter()
                .map(|l| format!("browser-a11y: {l}")),
        )
        .chain(
            zelqa_desktop::browser_script_report()
                .into_iter()
                .map(|l| format!("browser-script: {l}")),
        )
        .chain(core::iter::once(String::from("browser-ok")))
        .collect();
    let got: Vec<String> = log
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|l| {
            l.starts_with("browser-page: ")
                || l.starts_with("browser-a11y: ")
                || l.starts_with("browser-script: ")
                || l == "browser-ok"
        })
        .collect();
    if got != expected {
        return Err(format!(
            "browser a11y/script mismatch: got {} lines, expected {}",
            got.len(),
            expected.len()
        ));
    }
    Ok(())
}

/// M20 T9: checks the M20 experience test: the kernel-side VFS checks, the
/// accessibility dump and UI script of the experience scene, one `ok` line per
/// feature and the final `experience-ok`.
fn verify_experience_log(log: &[String]) -> Result<(), String> {
    let lines: Vec<&str> = log.iter().map(|l| l.trim()).collect();
    for required in [
        "experience-timetravel: ",
        "experience-session: ",
        "experience-permissions: ",
        "experience-backup: ",
    ] {
        if !lines.iter().any(|l| l.starts_with(required)) {
            return Err(format!("missing kernel check line: {required}"));
        }
    }
    let expected: Vec<String> = zelqa_desktop::experience_a11y()
        .into_iter()
        .map(|l| format!("experience-a11y: {l}"))
        .chain(
            zelqa_desktop::script_report()
                .into_iter()
                .map(|l| format!("experience-script: {l}")),
        )
        .chain(zelqa_desktop::experience_features())
        .chain(core::iter::once(String::from("experience-ok")))
        .collect();
    let got: Vec<String> = log
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|l| {
            l.starts_with("experience-a11y: ")
                || l.starts_with("experience-script: ")
                || (l.starts_with("experience-") && l.ends_with(": ok"))
                || l == "experience-ok"
        })
        .collect();
    if got != expected {
        return Err(format!(
            "experience a11y/script mismatch: got {} lines, expected {}",
            got.len(),
            expected.len()
        ));
    }
    Ok(())
}

/// M19 T5: checks the serial lines the guest WASI host prints for the demo module.
fn verify_wasm_log(log: &[String]) -> Result<(), String> {
    const REQUIRED: &[&str] = &[
        "wasm-output: hello from wasm",
        "wasm-clock: ok",
        "wasm-random: ok",
        "wasm-args: ok",
        "wasm-ok",
    ];
    for expected in REQUIRED {
        if !log.iter().any(|line| line.trim() == *expected) {
            return Err(format!("missing serial line: {expected}"));
        }
    }
    Ok(())
}

/// M19 T7: checks the port lines printed by the ported program driver.
fn verify_ports_log(log: &[String]) -> Result<(), String> {
    const REQUIRED: &[&str] = &[
        "ports-cat: ok",
        "ports-head: ok",
        "ports-uniq: ok",
        "ports-ok",
    ];
    for expected in REQUIRED {
        if !log.iter().any(|line| line.trim() == *expected) {
            return Err(format!("missing serial line: {expected}"));
        }
    }
    Ok(())
}

/// M18 T7: checks the kernel's JPEG decode log lines against the host decode
/// of the same first-party fixtures.
fn verify_media_log(log: &[String]) -> Result<(), String> {
    let fixtures: [(&str, &[u8]); 3] = [
        ("demo", include_bytes!("../../assets/jpeg/zelqa-demo.jpg")),
        ("gray", include_bytes!("../../assets/jpeg/zelqa-gray.jpg")),
        ("full", include_bytes!("../../assets/jpeg/zelqa-full.jpg")),
    ];
    for (name, bytes) in fixtures {
        let image = zelqa_jpeg::decode(bytes).map_err(|e| format!("decode {name}: {e}"))?;
        let w = image.width;
        let h = image.height;
        let pixel = |x: u32, y: u32| -> u32 {
            image.pixel(x, y).map_or(0, |p| {
                (u32::from(p.r) << 16) | (u32::from(p.g) << 8) | u32::from(p.b)
            })
        };
        let expected = format!(
            "media-jpeg: {name} {w}x{h} checksum={:08x} p00={:06x} pm={:06x} pz={:06x}",
            image.checksum(),
            pixel(0, 0),
            pixel(w / 2, h / 2),
            pixel(w - 1, h - 1)
        );
        let found = log.iter().any(|line| line.trim() == expected);
        if !found {
            return Err(format!("missing or different kernel log line: {expected}"));
        }
        eprintln!("media fixture {name}: {expected}");
    }
    Ok(())
}

/// The mix the `audio` test plays: the WAV fixture and two sine tones.
fn expected_mix() -> Result<Vec<i16>, String> {
    let fixture = zelqa_audio::wav::decode(include_bytes!("../../assets/wav/zelqa-demo.wav"))
        .map_err(|e| format!("decode fixture: {e}"))?;
    if fixture.samples.len() != 48_000 {
        return Err(format!(
            "fixture has {} samples, expected 48000",
            fixture.samples.len()
        ));
    }
    let mut expected = fixture.samples;
    for hz in [440u32, 660u32] {
        let mut tone = zelqa_audio::signal::Tone::new(hz, 48_000, 4_000);
        let mut buf = vec![0i16; 12_000 * 2];
        tone.fill_stereo(&mut buf);
        for (slot, sample) in expected.iter_mut().zip(buf.iter()) {
            *slot = zelqa_audio::saturate_i16(i32::from(*slot) + i32::from(*sample));
        }
    }
    Ok(expected)
}

/// M18 T6: checks a QEMU WAV capture for the `expected` stereo samples. What the
/// driver plays in its own self-test can precede them, so the check searches for
/// their aligned start.
fn verify_capture(path: &std::path::Path, expected: &[i16]) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let wav = zelqa_audio::wav::decode(&bytes).map_err(|e| format!("decode capture: {e}"))?;
    if wav.sample_rate != 48_000 || wav.channels != 2 {
        return Err(format!(
            "capture is {} Hz with {} channels, expected 48000 Hz stereo",
            wav.sample_rate, wav.channels
        ));
    }
    // Whole blocks of 64 frames are compared; the few frames past them are the
    // very end, as it dies away.
    let expected_frames = expected.len() / 2 / 64 * 64;
    let capture = &wav.samples;
    let capture_frames = capture.len() / 2;
    if capture_frames < expected_frames {
        return Err(format!(
            "capture has only {capture_frames} frames, expected at least {expected_frames}"
        ));
    }
    // Align on the first 64 frames with a small tolerance.
    let block = 64usize;
    let mut start = None;
    for frame in 0..=capture_frames - block {
        let fits = (0..block).all(|i| {
            let f = i * 2;
            (i32::from(capture[frame * 2 + f]) - i32::from(expected[f])).abs() <= 2
                && (i32::from(capture[frame * 2 + f + 1]) - i32::from(expected[f + 1])).abs() <= 2
        });
        if fits {
            start = Some(frame);
            break;
        }
    }
    let start = start.ok_or("no aligned start of the mixed signal in the capture")?;
    // Walk the expected signal in 64-frame blocks. The QEMU audio backend can
    // replay cyclic DMA slots when the guest is late under TCG, and the driver
    // follows the link position to keep new frames in order, so the capture may
    // contain duplicated frames between blocks. Every expected frame must
    // still appear in order and match sample for sample; only duplicated
    // frames from backend stalls are tolerated, within bounded limits.
    let tolerance = 2i32;
    let mut cursor = start;
    let mut matched_frames = 0usize;
    let mut repeats = 0usize;
    let mut repeated_frames = 0usize;
    let mut e = 0usize;
    while e + block <= expected_frames {
        if cursor + block > capture_frames {
            return Err(format!(
                "capture ends before the whole mix (at expected frame {e})"
            ));
        }
        let mut chosen = None;
        for f in cursor..=capture_frames - block {
            let mut worst = 0i32;
            for i in 0..block * 2 {
                let diff = (i32::from(capture[f * 2 + i]) - i32::from(expected[e * 2 + i])).abs();
                worst = worst.max(diff);
                if worst > tolerance {
                    break;
                }
            }
            if worst <= tolerance {
                chosen = Some(f);
                break;
            }
        }
        let Some(found) = chosen else {
            return Err(format!(
                "capture does not contain expected frame {e} after frame {cursor} (start {start}, capture {capture_frames} frames, repeats {repeats}/{repeated_frames})"
            ));
        };
        if found != cursor {
            repeats += 1;
            repeated_frames += found - cursor;
            if repeats > 64 || repeated_frames > 65_536 {
                return Err(format!(
                    "capture has too many audio backend stalls ({repeats} jumps, {repeated_frames} duplicated frames)"
                ));
            }
        }
        cursor = found + block;
        matched_frames += block;
        e += block;
    }
    if matched_frames != expected_frames {
        return Err(format!(
            "matched {matched_frames} of {expected_frames} expected frames"
        ));
    }
    eprintln!(
        "audio capture verified: start frame {start}, {expected_frames} frames match sample for sample, {repeats} backend stalls ({repeated_frames} duplicated frames), capture {capture_frames} frames"
    );
    Ok(())
}

/// M15 T6/T7/T9/T10: boots the same A/B raw disk across several QEMU runs,
/// keeping the disk file between stages.
fn run_multiboot(
    a: Arch,
    t: &QemuTest,
    stages: &[(&str, &str)],
    ok_summary: &str,
) -> Result<qemu::Outcome, String> {
    let dir = image::build_dir(a, t.name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let disk = dir.join("disk.img");
    std::fs::write(&disk, vec![0u8; zelqa_update::disk::DISK_BYTES as usize])
        .map_err(|e| format!("write {}: {e}", disk.display()))?;
    let start = Instant::now();
    let mut all_log = Vec::new();
    for &(stage, cmdline) in stages {
        let stage_dir = dir.join(stage);
        std::fs::create_dir_all(&stage_dir)
            .map_err(|e| format!("create {}: {e}", stage_dir.display()))?;
        let esp = stage_dir.join("esp.img");
        image::make_zelqa_esp(a, Some(cmdline), &esp)?;
        let extra_args = vec![
            "-drive".to_string(),
            format!(
                "if=none,id=zelqadb,format=raw,file.locking=off,file={}",
                disk.display()
            ),
            "-device".to_string(),
            "virtio-blk-pci,drive=zelqadb".to_string(),
        ];
        let launch = qemu::Launch {
            arch: a,
            accel: a.accel(),
            esp,
            vars: stage_dir.join("vars.fd"),
            qmp: Some(stage_dir.join("qmp.sock")),
            headless: true,
            acpi: true,
            serial: true,
            extra_args,
            cpu: None,
        };
        let timeout = Duration::from_secs(120) * arch::timeout_scale(launch.accel);
        let outcome = qemu::run_test(
            &launch,
            stage,
            None,
            timeout,
            &stage_dir.join("serial.log"),
            None,
            None,
        )?;
        all_log.extend(outcome.log.iter().cloned());
        all_log.push(format!("[stage {stage}] {}", outcome.summary));
        if !outcome.passed {
            return Ok(qemu::Outcome {
                passed: false,
                summary: format!(
                    "FAIL [{}, {}]: stage {} failed: {}",
                    t.name,
                    a.name(),
                    stage,
                    outcome.summary
                ),
                elapsed: start.elapsed(),
                log: all_log,
                pid: outcome.pid,
                accel: outcome.accel,
            });
        }
    }
    Ok(qemu::Outcome {
        passed: true,
        summary: format!("PASS [{}, {}]: {ok_summary}", t.name, a.name()),
        elapsed: start.elapsed(),
        log: all_log,
        pid: 0,
        accel: Some(a.accel()),
    })
}

/// Host-side 512-byte sector access to a raw A/B disk image.
struct RawMeta<'a> {
    bytes: &'a mut [u8],
}

impl zelqa_update::ab::MetaDevice for RawMeta<'_> {
    fn read_sector(
        &mut self,
        lba: u64,
        out: &mut [u8; zelqa_update::ab::META_SECTOR_SIZE],
    ) -> Result<(), zelqa_update::ab::AbError> {
        let off = (lba as usize) * 512;
        let end = off + 512;
        if end > self.bytes.len() {
            return Err(zelqa_update::ab::AbError::Io);
        }
        out.copy_from_slice(&self.bytes[off..end]);
        Ok(())
    }

    fn write_sector(
        &mut self,
        lba: u64,
        data: &[u8; zelqa_update::ab::META_SECTOR_SIZE],
    ) -> Result<(), zelqa_update::ab::AbError> {
        let off = (lba as usize) * 512;
        let end = off + 512;
        if end > self.bytes.len() {
            return Err(zelqa_update::ab::AbError::Io);
        }
        self.bytes[off..end].copy_from_slice(data);
        Ok(())
    }
}

/// Builds the ZELSYS1 system image shipped in `xtask image` (M15 T11).
fn system_image_bytes() -> Result<Vec<u8>, String> {
    let version = zelqa_update::Version {
        major: 1,
        minor: 0,
        patch: 0,
    };
    let mut builder = zelqa_update::SystemBuilder::new(version, 0x100)
        .map_err(|e| format!("system image builder: {e:?}"))?;
    builder
        .add("etc/version", b"1.0.0\n")
        .map_err(|e| format!("system image add: {e:?}"))?;
    builder
        .add("hello.txt", b"hello from zelsys\n")
        .map_err(|e| format!("system image add: {e:?}"))?;
    builder
        .build()
        .map_err(|e| format!("system image build: {e:?}"))
}

/// Builds a complete raw A/B disk image with the system image in slot A.
fn ab_disk_bytes() -> Result<Vec<u8>, String> {
    let image = system_image_bytes()?;
    if image.len() as u64 > zelqa_update::disk::SLOT_BYTES {
        return Err("system image does not fit in a slot".into());
    }
    let parsed = zelqa_update::SystemImage::parse(&image)
        .map_err(|e| format!("system image validation: {e:?}"))?;
    let mut bytes = vec![0u8; zelqa_update::disk::DISK_BYTES as usize];
    let off = zelqa_update::disk::slot_offset(zelqa_update::ab::Slot::A) as usize;
    bytes[off..off + image.len()].copy_from_slice(&image);
    let mut raw = RawMeta { bytes: &mut bytes };
    zelqa_update::ab::format(
        &mut raw,
        parsed.version(),
        parsed.build_id(),
        image.len() as u64,
        zelqa_update::sha256(&image),
    )
    .map_err(|e| format!("A/B format: {e:?}"))?;
    Ok(bytes)
}

fn make_system_image() -> Result<std::path::PathBuf, String> {
    let dir = repo_root().join("build");
    let out = dir.join("zelqa-system.zelsys");
    let bytes = system_image_bytes()?;
    // Nothing else may have made the folder yet, as in a fresh checkout.
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    std::fs::write(&out, bytes).map_err(|e| format!("write {}: {e}", out.display()))?;
    Ok(out)
}

fn make_ab_disk_image(a: Arch) -> Result<std::path::PathBuf, String> {
    let out = repo_root()
        .join("build")
        .join(format!("zelqa-ab-{}.img", a.name()));
    let bytes = ab_disk_bytes()?;
    std::fs::write(&out, bytes).map_err(|e| format!("write {}: {e}", out.display()))?;
    Ok(out)
}

/// M15 T11: boots the host-built ZELSYS1 + A/B disk image and proves the
/// kernel serves `/system` from slot A.
fn run_ab_image_boot(a: Arch, _t: &QemuTest) -> Result<qemu::Outcome, String> {
    let dir = image::build_dir(a, "ab-image-boot");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let sys = make_system_image()?;
    let disk = make_ab_disk_image(a)?;
    let sys_size = std::fs::metadata(&sys).map(|m| m.len()).unwrap_or(0);
    let disk_size = std::fs::metadata(&disk).map(|m| m.len()).unwrap_or(0);
    let esp = dir.join("esp.img");
    image::make_zelqa_esp(a, Some("test=ab-boot"), &esp)?;
    let esp_size = std::fs::metadata(&esp).map(|m| m.len()).unwrap_or(0);
    let total = sys_size
        .checked_add(disk_size)
        .and_then(|n| n.checked_add(esp_size))
        .ok_or("image size overflow")?;
    println!("system image set for {}: {total} bytes", a.name());
    let launch = qemu::Launch {
        arch: a,
        accel: a.accel(),
        esp,
        vars: dir.join("vars.fd"),
        qmp: Some(dir.join("qmp.sock")),
        headless: true,
        acpi: true,
        serial: true,
        extra_args: vec![
            "-drive".to_string(),
            format!(
                "if=none,id=zelqadb,format=raw,file.locking=off,file={}",
                disk.display()
            ),
            "-device".to_string(),
            "virtio-blk-pci,drive=zelqadb".to_string(),
        ],
        cpu: None,
    };
    let timeout = Duration::from_secs(120) * arch::timeout_scale(launch.accel);
    let mut out = qemu::run_test(
        &launch,
        "ab-boot",
        None,
        timeout,
        &dir.join("serial.log"),
        None,
        None,
    )?;
    if out.passed {
        out.summary = format!(
            "PASS [ab-image-boot, {}]: xtask image artifacts (total {} bytes) booted from {}",
            a.name(),
            total,
            disk.display()
        );
    } else {
        out.summary = format!("FAIL [ab-image-boot, {}]: {}", a.name(), out.summary);
        out.passed = false;
    }
    Ok(out)
}

/// `just test`: every QEMU test on each requested architecture.
/// Takes away the disks a test was started from: they are large, and made anew each time.
fn drop_images(dir: &std::path::Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            drop_images(&path);
        } else if entry.file_name() == "esp.img" || entry.file_name() == "vars.fd" {
            // One that cannot be taken away only takes up room.
            let _ = std::fs::remove_file(path);
        }
    }
}

fn test(arches: &[Arch], only: Option<&str>) -> Result<(), String> {
    let tests: Vec<&QemuTest> = QEMU_TESTS
        .iter()
        .filter(|t| only.is_none_or(|n| n == t.name))
        .collect();
    if tests.is_empty() {
        return Err(format!("no QEMU test named {:?}", only.unwrap_or("")));
    }
    let mut failures = 0;
    let mut summaries = Vec::new();
    for &a in arches {
        for t in tests.iter().filter(|t| t.only.is_none_or(|o| o == a)) {
            let o = run_one(a, t)?;
            println!("---- serial: {} [{}] ----", t.name, a.name());
            for l in o.log.iter().filter(|l| !l.trim().is_empty()) {
                println!("  | {l}");
            }
            println!("{}", o.summary);
            match o.passed {
                // What one that failed was started from may be needed to find out why.
                true => drop_images(&image::build_dir(a, t.name)),
                false => failures += 1,
            }
            summaries.push(o.summary);
        }
    }
    if summaries.is_empty() {
        return Err("none of the selected tests runs on the selected architecture".into());
    }
    println!("==== QEMU test summary ====");
    for s in &summaries {
        println!("{s}");
    }
    if failures == 0 {
        println!("all {} QEMU test runs passed", summaries.len());
        Ok(())
    } else {
        Err(format!(
            "{failures} of {} QEMU test runs failed",
            summaries.len()
        ))
    }
}

/// `xtask fuzz-soak [minutes]`: boots the short syscall-fuzz QEMU test repeatedly on both
/// architectures in parallel for the given number of minutes (default 30), summing the
/// reported syscalls and killed Tasks. Any failed run, missing leak-free marker, killed
/// Task, kernel panic or timeout stops the soak with an error. Per-architecture logs are written to
/// `build/fuzz-soak/<arch>.log` (M14 T11).
fn fuzz_soak(minutes: u64) -> Result<(), String> {
    let t = QEMU_TESTS
        .iter()
        .find(|t| t.name == "syscall-fuzz")
        .ok_or("the syscall-fuzz test is missing")?;
    let duration = Duration::from_secs(minutes.max(1) * 60);
    let dir = repo_root().join("build/fuzz-soak");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let run_arch = |a: Arch| -> Result<(usize, u64, u32), String> {
        let path = dir.join(format!("{}.log", a.name()));
        let mut file =
            std::fs::File::create(&path).map_err(|e| format!("create {}: {e}", path.display()))?;
        let start = Instant::now();
        let deadline = start + duration;
        let mut runs = 0usize;
        let mut calls = 0u64;
        let mut killed = 0u32;
        while Instant::now() + Duration::from_secs(5) < deadline {
            let o = run_one(a, t)?;
            if !o.passed {
                let line = format!("soak [{}] FAIL: {}", a.name(), o.summary);
                let _ = writeln!(file, "{line}");
                return Err(line);
            }
            let mut calls_run = None;
            let mut killed_run = None;
            let mut leak_free = false;
            for raw in &o.log {
                let line = raw.trim().trim_end_matches('\r');
                if let Some(rest) = line.strip_prefix("sysfuzz: calls=") {
                    let mut toks = rest.split_whitespace();
                    calls_run = toks.next().and_then(|v| v.parse::<u64>().ok());
                    for tok in toks {
                        if let Some(v) = tok.strip_prefix("killed=") {
                            killed_run = v.parse::<u32>().ok();
                        }
                    }
                }
                if line.starts_with("sysfuzz: no panic and no memory leak") {
                    leak_free = true;
                }
            }
            let (Some(c), Some(k)) = (calls_run, killed_run) else {
                let line = format!("soak [{}] FAIL: missing sysfuzz counts", a.name());
                let _ = writeln!(file, "{line}");
                return Err(line);
            };
            if !leak_free {
                let line = format!("soak [{}] FAIL: missing leak-free marker", a.name());
                let _ = writeln!(file, "{line}");
                return Err(line);
            }
            if k > 0 {
                let line = format!("soak [{}] FAIL: killed={k} Tasks", a.name());
                let _ = writeln!(file, "{line}");
                return Err(line);
            }
            runs += 1;
            calls += c;
            killed += k;
            let line = format!(
                "soak [{}] run {runs}: calls={c} killed={k} total_calls={calls} total_killed={killed} elapsed={:.1}s",
                a.name(),
                start.elapsed().as_secs_f64()
            );
            println!("{line}");
            writeln!(file, "{line}").map_err(|e| e.to_string())?;
            file.flush().map_err(|e| e.to_string())?;
        }
        let line = format!(
            "soak [{}] DONE runs={runs} calls={calls} killed={killed} elapsed={:.1}s with no panic and no memory leak",
            a.name(),
            start.elapsed().as_secs_f64()
        );
        println!("{line}");
        writeln!(file, "{line}").map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        Ok((runs, calls, killed))
    };
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = ALL
            .iter()
            .map(|&a| scope.spawn(move || run_arch(a)))
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("soak thread panicked".into()))
            })
            .collect::<Vec<Result<(usize, u64, u32), String>>>()
    });
    let mut summary = String::new();
    let mut total_runs = 0usize;
    let mut total_calls = 0u64;
    let mut total_killed = 0u32;
    let mut failure = None;
    for (a, r) in ALL.iter().zip(results) {
        match r {
            Ok((runs, calls, killed)) => {
                total_runs += runs;
                total_calls += calls;
                total_killed += killed;
                summary.push_str(&format!(
                    "soak [{}] FINAL runs={runs} calls={calls} killed={killed}\n",
                    a.name()
                ));
            }
            Err(e) => failure = Some(e),
        }
    }
    summary.push_str(&format!(
        "soak TOTAL runs={total_runs} calls={total_calls} killed={total_killed} elapsed_minutes={minutes}\n"
    ));
    let summary_path = dir.join("summary.log");
    let _ = std::fs::write(&summary_path, &summary);
    print!("{summary}");
    if let Some(e) = failure {
        return Err(e);
    }
    Ok(())
}

/// `just stress <arch> <test> <runs>`: runs one QEMU test many times and counts failures, to
/// catch rare hangs (D16). Not part of `ci` (it takes minutes under TCG).
fn stress(arches: &[Arch], name: &str, runs: usize) -> Result<(), String> {
    let t = QEMU_TESTS
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("no QEMU test named {name:?}"))?;
    let mut failed = Vec::new();
    for &a in arches {
        for i in 0..runs {
            let o = run_one(a, t)?;
            println!(
                "stress {} [{}] run {}/{runs}: {}",
                t.name,
                a.name(),
                i + 1,
                o.summary
            );
            if !o.passed {
                failed.push(o.summary);
            }
        }
    }
    let total = runs * arches.len();
    println!("stress: {} of {total} runs failed", failed.len());
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("{} of {total} stress runs failed", failed.len()))
    }
}

fn run_qemu(arches: &[Arch], name: Option<&str>) -> Result<(), String> {
    let [a] = arches else {
        return Err("`run` takes exactly one architecture: x86 or arm".into());
    };
    // Without a name: the normal system, booted from the very file `just image` writes.
    const SYSTEM: QemuTest = QemuTest {
        name: "run",
        payload: Payload::SystemImage { expect: "" },
        base_timeout_secs: 0,
        screen: false,
        golden: false,
        only: None,
        machine: Machine::Standard,
    };
    let t = match name {
        None => &SYSTEM,
        Some(n) => QEMU_TESTS
            .iter()
            .find(|t| t.name == n)
            .ok_or("unknown test name")?,
    };
    let esp = match name {
        None => make_image(*a)?,
        Some(_) => esp_for(*a, t)?,
    };
    let headless =
        std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none();
    let launch = launch_for(*a, t, esp, headless)?;
    let limit = std::env::var("ZELQA_RUN_TIMEOUT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1800);
    qemu::run_interactive(&launch, Duration::from_secs(limit))
}

/// `just bench` (M16 T1/T9): measures every metric in [`BENCH_METRICS`] on both
/// architectures (median of three runs), enforces its limit, compares with
/// `docs/bench-baseline.json` (more than 10 % worse fails) and writes
/// `build/bench.json`. With `update_baseline` the baseline is rewritten only
/// after every limit and regression check passed.
fn bench(update_baseline: bool) -> Result<(), String> {
    const RUNS: usize = 3;
    let mut measured: Vec<(usize, Arch, arch::Accel, u64, &'static str)> = Vec::new();
    for spec_i in 0..BENCH_METRICS.len() {
        let first = &BENCH_METRICS[spec_i];
        if BENCH_METRICS[..spec_i].iter().any(|s| s.test == first.test) {
            continue;
        }
        let t = QEMU_TESTS
            .iter()
            .find(|t| t.name == first.test)
            .ok_or_else(|| format!("bench test {} missing", first.test))?;
        let specs_for_test: Vec<usize> = (0..BENCH_METRICS.len())
            .filter(|&i| BENCH_METRICS[i].test == first.test)
            .collect();
        for a in ALL {
            let mut runs: Vec<(arch::Accel, u64, Vec<String>)> = Vec::new();
            for _ in 0..RUNS {
                let o = run_one_impl(a, t, false)?;
                if !o.passed {
                    return Err(format!("bench run failed: {}", o.summary));
                }
                let accel = o.accel.ok_or("bench run did not report its accelerator")?;
                runs.push((accel, o.elapsed.as_millis() as u64, o.log));
            }
            let used: Vec<arch::Accel> = runs.iter().map(|r| r.0).collect();
            let (accel, note) = bench_label(&used)?;
            if !accel.is_hardware() && a.expects_hardware_accel() {
                return Err(format!(
                    "bench for {} ran under TCG although this host should give it hardware acceleration.\n{}",
                    a.name(),
                    arch::KVM_HINT
                ));
            }
            for &si in &specs_for_test {
                let spec = &BENCH_METRICS[si];
                let mut values = Vec::new();
                for (_, ms, log) in &runs {
                    let v = match spec.source {
                        MetricSource::ElapsedMs => *ms,
                        MetricSource::Guest(name) => metric_value(log, name).ok_or_else(|| {
                            format!("{} reported no ZELQA-METRIC {name}", spec.test)
                        })?,
                    };
                    values.push(v);
                }
                values.sort_unstable();
                let median = values[RUNS / 2];
                let limit = metric_limit(spec, a, accel);
                if median > limit {
                    return Err(format!(
                        "{} for {} median {median} {} exceeds the {limit} {} limit",
                        spec.name,
                        a.name(),
                        spec.unit,
                        spec.unit
                    ));
                }
                println!(
                    "bench {:<22} {:<8} accel={:<4} median={median} {} limit={limit} {} runs={values:?} ({note})",
                    spec.name,
                    a.name(),
                    accel.name(),
                    spec.unit,
                    spec.unit
                );
                measured.push((si, a, accel, median, note));
            }
        }
    }
    let baseline_path = repo_root().join("docs/bench-baseline.json");
    let baseline = if baseline_path.is_file() {
        parse_baseline(
            &std::fs::read_to_string(&baseline_path)
                .map_err(|e| format!("read {}: {e}", baseline_path.display()))?,
        )?
    } else {
        Vec::new()
    };
    let mut rows = Vec::new();
    let mut regressions = Vec::new();
    let mut missing = Vec::new();
    let mut new_entries = Vec::new();
    for &(si, a, accel, median, note) in &measured {
        let spec = &BENCH_METRICS[si];
        let limit = metric_limit(spec, a, accel);
        let saved = baseline
            .iter()
            .find(|b| b.metric == spec.name && b.arch == a.name() && b.accel == accel.name());
        if let Some(b) = saved
            && is_regression(median, b.value)
        {
            regressions.push(format!(
                "{} [{} {}]: median {median} {} is more than 10 % above baseline {} {}",
                spec.name,
                a.name(),
                accel.name(),
                spec.unit,
                b.value,
                b.unit
            ));
        }
        if saved.is_none() {
            println!(
                "bench {} [{} {}]: no baseline entry yet",
                spec.name,
                a.name(),
                accel.name()
            );
            missing.push(format!("{} [{} {}]", spec.name, a.name(), accel.name()));
        }
        let (baseline_value, ratio) =
            bench_baseline_view(median, saved.map(|b| b.value), update_baseline);
        rows.push(format!(
            "    {{\"metric\": \"{}\", \"unit\": \"{}\", \"arch\": \"{}\", \"accel\": \"{}\", \"median\": {median}, \"limit\": {limit}, \"baseline\": {}, \"vs_baseline_permille\": {}, \"note\": \"{note}\"}}",
            spec.name,
            spec.unit,
            a.name(),
            accel.name(),
            baseline_value.map_or("null".to_string(), |v| v.to_string()),
            ratio.map_or("null".to_string(), |v| v.to_string()),
        ));
        new_entries.push(BaselineEntry {
            metric: spec.name.to_string(),
            unit: spec.unit.to_string(),
            arch: a.name().to_string(),
            accel: accel.name().to_string(),
            value: median,
        });
    }
    let report = format!(
        "{{\n  \"schema\": 1,\n  \"results\": [\n{}\n  ]\n}}\n",
        rows.join(",\n")
    );
    let out = repo_root().join("build").join("bench.json");
    std::fs::write(&out, report).map_err(|e| e.to_string())?;
    println!("bench: wrote {}", out.display());
    if !regressions.is_empty() {
        return Err(format!(
            "bench regression over 10 %:\n  {}",
            regressions.join("\n  ")
        ));
    }
    if !missing.is_empty() && !update_baseline {
        return Err(format!(
            "bench has no baseline entry for:\n  {}\nrun `cargo xtask bench --update-baseline` after a green run",
            missing.join("\n  ")
        ));
    }
    if update_baseline {
        let merged = merge_baseline(&baseline, &new_entries);
        std::fs::write(&baseline_path, format_baseline(&merged))
            .map_err(|e| format!("write {}: {e}", baseline_path.display()))?;
        println!("bench: updated {}", baseline_path.display());
    }
    Ok(())
}

/// Baseline value and ratio (median × 1000 / baseline) written to `bench.json`.
/// `--update-baseline` makes the measured median the new baseline, so those
/// rows are never written with null baseline columns.
fn bench_baseline_view(
    median: u64,
    saved: Option<u64>,
    update_baseline: bool,
) -> (Option<u64>, Option<u64>) {
    let baseline = if update_baseline { Some(median) } else { saved };
    let ratio = baseline.and_then(|b| median.saturating_mul(1000).checked_div(b));
    (baseline, ratio)
}

/// Label for a set of bench runs, from the accelerator each run actually used.
/// Mixed accelerators make the numbers meaningless, so that is an error.
fn bench_label(used: &[arch::Accel]) -> Result<(arch::Accel, &'static str), String> {
    let first = *used.first().ok_or("no bench runs")?;
    if let Some(other) = used.iter().find(|&&a| a != first) {
        return Err(format!(
            "accelerator changed between bench runs ({} then {}); numbers would be mixed",
            first.name(),
            other.name()
        ));
    }
    Ok((
        first,
        if first.is_hardware() {
            "measured"
        } else {
            "estimert"
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arch::Accel;

    #[test]
    fn bench_label_uses_actual_accelerator() {
        assert_eq!(
            bench_label(&[Accel::Kvm; 3]).unwrap(),
            (Accel::Kvm, "measured")
        );
        assert_eq!(
            bench_label(&[Accel::Hvf]).unwrap(),
            (Accel::Hvf, "measured")
        );
        assert_eq!(
            bench_label(&[Accel::Tcg; 3]).unwrap(),
            (Accel::Tcg, "estimert")
        );
    }

    /// The committed golden images must be exactly ZELQA's own test pattern, so a golden can
    /// never silently capture firmware output or a broken frame.
    #[test]
    fn golden_images_are_exactly_the_test_pattern() {
        use zelqa_efi::pattern::{HEIGHT, WIDTH, pixel};
        let expect: Vec<u8> = (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).flat_map(move |x| pixel(x, y, WIDTH, HEIGHT)))
            .collect();
        for a in ALL {
            let path = repo_root()
                .join("docs/golden")
                .join(a.name())
                .join("screen.png");
            let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let img = png::decode(&data).unwrap();
            assert_eq!((img.width, img.height), (WIDTH as usize, HEIGHT as usize));
            assert!(
                img.rgb == expect,
                "{} differs from zelqa_efi::pattern",
                path.display()
            );
        }
    }

    #[test]
    fn golden_tests_cover_both_arches_with_exact_policy() {
        assert_eq!(GOLDEN_CHANNEL_TOLERANCE, 0);
        assert_eq!(GOLDEN_MAX_DIFF_PERMILLE, 0);
        let mut golden_tests = 0usize;
        for t in QEMU_TESTS.iter().filter(|t| t.golden) {
            golden_tests += 1;
            // The one exception: the 8042 controller of `desktop-ps2` exists on PCs only.
            let pc_only = t.name == "desktop-ps2" && t.only == Some(Arch::X86_64);
            assert!(
                t.only.is_none() || pc_only,
                "{} is restricted to one arch",
                t.name
            );
            let scene = golden_scene(t);
            for a in ALL
                .into_iter()
                .filter(|&a| t.only.is_none_or(|only| only == a))
            {
                let path = repo_root()
                    .join("docs/golden")
                    .join(a.name())
                    .join(format!("{scene}.png"));
                assert!(path.is_file(), "missing golden {}", path.display());
            }
        }
        assert!(golden_tests >= 8, "only {golden_tests} golden tests");
    }

    #[test]
    fn metric_parser_reads_exact_names_and_ignores_garbage() {
        let log = vec![
            "gfx-bench: frames=12 median_us=1234 p99_us=1500".to_string(),
            "ZELQA-METRIC gfx_frame_us 1234".to_string(),
            "ZELQA-METRIC gfx_p99_us 1500".to_string(),
            "ZELQA-METRIC gfx_frame_us oops".to_string(),
        ];
        assert_eq!(metric_value(&log, "gfx_frame_us"), Some(1234));
        assert_eq!(metric_value(&log, "gfx_p99_us"), Some(1500));
        assert_eq!(metric_value(&log, "gfx_p99"), None);
        assert_eq!(
            metric_value(&["no metric".to_string()], "gfx_frame_us"),
            None
        );
    }

    #[test]
    fn metric_catalog_covers_the_promises_with_limits() {
        let names = [
            "boot_to_desktop_ms",
            "mem_desktop_kib",
            "app_first_frame_us",
            "gfx_frame_us",
            "gfx_p99_us",
            "search_query_us",
        ];
        for name in names {
            let spec = BENCH_METRICS
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("missing metric {name}"));
            assert!(!spec.unit.is_empty(), "{name} has no unit");
            assert!(spec.hw_limit > 0 && spec.tcg_x86_limit > 0 && spec.tcg_arm_limit > 0);
            assert!(
                QEMU_TESTS.iter().any(|t| t.name == spec.test),
                "{name} names missing test {}",
                spec.test
            );
        }
        for (i, a) in BENCH_METRICS.iter().enumerate() {
            assert!(
                !BENCH_METRICS[..i].iter().any(|b| b.name == a.name),
                "duplicate metric {}",
                a.name
            );
        }
        let spec = |n: &str| BENCH_METRICS.iter().find(|s| s.name == n).unwrap();
        assert_eq!(spec("boot_to_desktop_ms").hw_limit, 3_000);
        assert_eq!(spec("mem_desktop_kib").hw_limit, 150 * 1024);
        assert_eq!(spec("app_first_frame_us").hw_limit, 100_000);
        assert_eq!(spec("gfx_p99_us").hw_limit, 16_600);
        assert_eq!(spec("search_query_us").hw_limit, 50_000);
        for a in ALL {
            for accel in [Accel::Tcg, Accel::Kvm, Accel::Hvf] {
                let search = metric_limit(spec("search_query_us"), a, accel);
                assert_eq!(
                    search, 50_000,
                    "search must meet the promise even under {accel:?}"
                );
                let mem = metric_limit(spec("mem_desktop_kib"), a, accel);
                assert!(mem <= 153_600);
                let gfx = metric_limit(spec("gfx_frame_us"), a, accel);
                let p99 = metric_limit(spec("gfx_p99_us"), a, accel);
                assert!(gfx > 0 && p99 > 0);
                let app = metric_limit(spec("app_first_frame_us"), a, accel);
                if !accel.is_hardware() {
                    assert!(app > spec("app_first_frame_us").hw_limit);
                    assert!(gfx >= p99 / 2 && p99 > 0);
                }
            }
        }
    }

    #[test]
    fn bench_baseline_view_reports_update_and_saved_values() {
        assert_eq!(
            bench_baseline_view(120, None, true),
            (Some(120), Some(1000))
        );
        assert_eq!(
            bench_baseline_view(120, Some(120), true),
            (Some(120), Some(1000))
        );
        assert_eq!(
            bench_baseline_view(120, Some(100), false),
            (Some(100), Some(1200))
        );
        assert_eq!(bench_baseline_view(120, None, false), (None, None));
    }

    #[test]
    fn regression_threshold_is_ten_percent() {
        assert!(!is_regression(100, 100));
        assert!(!is_regression(110, 100));
        assert!(is_regression(111, 100));
        assert!(!is_regression(1001, 1000));
        assert!(is_regression(1101, 1000));
        assert!(is_regression(1, 0));
        assert!(!is_regression(0, 0));
    }

    #[test]
    fn baseline_roundtrips_parses_errors_and_merges() {
        let entries = vec![
            BaselineEntry {
                metric: "gfx_p99_us".into(),
                unit: "us".into(),
                arch: "aarch64".into(),
                accel: "tcg".into(),
                value: 3206951,
            },
            BaselineEntry {
                metric: "boot_to_desktop_ms".into(),
                unit: "ms".into(),
                arch: "x86_64".into(),
                accel: "tcg".into(),
                value: 16667,
            },
        ];
        let text = format_baseline(&entries);
        let parsed = parse_baseline(&text).unwrap();
        assert_eq!(parsed.len(), 2);
        assert!(parsed.contains(&entries[0]));
        assert!(parsed.contains(&entries[1]));
        assert_eq!(format_baseline(&parsed), text);
        let err = parse_baseline("{\"metric\": \"x\"}\n").unwrap_err();
        assert!(err.contains("no unit"), "{err}");
        let err = parse_baseline(
            "{\"metric\": \"x\", \"unit\": \"ms\", \"arch\": \"x86_64\", \"accel\": \"tcg\", \"value\": oops}\n",
        )
        .unwrap_err();
        assert!(err.contains("numeric value"), "{err}");
        // A hardware host updating its numbers keeps TCG entries, and vice versa.
        let measured = vec![BaselineEntry {
            metric: "gfx_p99_us".into(),
            unit: "us".into(),
            arch: "x86_64".into(),
            accel: "kvm".into(),
            value: 9000,
        }];
        let merged = merge_baseline(&entries, &measured);
        assert_eq!(merged.len(), 3);
        assert!(
            merged
                .iter()
                .any(|e| e.accel == "tcg" && e.arch == "aarch64")
        );
        assert!(
            merged
                .iter()
                .any(|e| e.accel == "tcg" && e.arch == "x86_64")
        );
        assert!(merged.iter().any(|e| e.accel == "kvm" && e.value == 9000));
        // Re-measuring an entry replaces it.
        let again = vec![BaselineEntry {
            metric: "boot_to_desktop_ms".into(),
            unit: "ms".into(),
            arch: "x86_64".into(),
            accel: "tcg".into(),
            value: 15000,
        }];
        let merged = merge_baseline(&merged, &again);
        assert_eq!(merged.len(), 3);
        assert_eq!(
            merged
                .iter()
                .find(|e| e.metric == "boot_to_desktop_ms")
                .unwrap()
                .value,
            15000
        );
    }

    #[test]
    fn version_extraction() {
        assert_eq!(
            version_in("rustc 1.99.1 (58cf8f9c3 2026-10-13)"),
            Some("1.99.1")
        );
        assert_eq!(
            version_in("QEMU emulator version 10.0.13 (Debian 1:10.0.13+ds-0+deb13u1)"),
            Some("10.0.13")
        );
        assert_eq!(version_in("just 1.40.0"), Some("1.40.0"));
        assert_eq!(version_in("no version"), None);
    }

    #[test]
    fn ci_and_bench_refuse_any_bless_value() {
        use std::ffi::OsStr;
        assert!(bless_refusal("ci", None).is_ok());
        for v in ["1", "0", "", "yes"] {
            let e = bless_refusal("ci", Some(OsStr::new(v))).unwrap_err();
            assert!(
                e.contains("`ci` refuses") && e.contains("ZELQA_BLESS"),
                "{e}"
            );
        }
        assert!(bless_refusal("bench", Some(OsStr::new("1"))).is_err());
    }

    #[test]
    fn bench_label_rejects_mixed_runs() {
        let e = bench_label(&[Accel::Kvm, Accel::Tcg, Accel::Kvm]).unwrap_err();
        assert!(e.contains("kvm then tcg"), "{e}");
        assert!(bench_label(&[]).is_err());
    }
}

#[cfg(test)]
mod ab_image_tests {
    use super::*;

    #[test]
    fn zelsys_image_and_ab_disk_fit_and_verify() {
        let image = system_image_bytes().unwrap();
        assert!(image.len() as u64 <= zelqa_update::disk::SLOT_BYTES);
        let parsed = zelqa_update::SystemImage::parse(&image).unwrap();
        let mut disk = ab_disk_bytes().unwrap();
        assert_eq!(disk.len() as u64, zelqa_update::disk::DISK_BYTES);
        let off = zelqa_update::disk::slot_offset(zelqa_update::ab::Slot::A) as usize;
        let stored = &disk[off..off + image.len()];
        let stored_hash = zelqa_update::sha256(stored);
        let stored_ok = zelqa_update::SystemImage::parse(stored).is_ok();
        let mut raw = RawMeta { bytes: &mut disk };
        let meta = zelqa_update::ab::load(&mut raw).unwrap();
        assert_eq!(meta.active(), zelqa_update::ab::Slot::A);
        let slot = meta.slot(zelqa_update::ab::Slot::A);
        assert_eq!(slot.state(), zelqa_update::ab::SlotState::Good);
        assert_eq!(slot.version(), parsed.version());
        assert_eq!(slot.image_sha256(), stored_hash);
        assert!(stored_ok);
    }
}
