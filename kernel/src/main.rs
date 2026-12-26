// SPDX-License-Identifier: Apache-2.0
//! The ZELQA kernel.
//!
//! M1: entered from `zelqa-boot` with a `BootInfo`; finds its console UART through ACPI,
//! validates the hand-off, and (in test mode) reports over serial and powers off.
#![no_std]
#![no_main]

extern crate alloc;

mod acpi_aml;
mod apps;
mod arch;
mod checks;
mod devices;
mod files;
mod ipc;
mod log;
mod media;
mod memory;
mod net;
mod paging;
mod phys;
mod power;
mod rng;
mod screen;
mod selftest;
mod smp;
mod sync;
mod time;
mod trap;
mod uart;
mod unix;
mod userprog;
mod weave;

use core::sync::atomic::{AtomicU64, Ordering};

use core::fmt::Write as _;
use sync::SpinLock;
use zelqa_bootinfo::{BootInfo, cmdline};
use zelqa_efi::memmap::MemoryMap;

/// How far the boot is when the kernel has taken over, in thousandths (the boot screen's bar),
/// before the timer eases the bar to [`BOOT_BAR_DONE`].
pub const BOOT_PROGRESS: u32 = 400;
/// The bar once memory, paging and the timer are up (eased there by the motion-token spring).
pub const BOOT_BAR_DONE: u32 = 1000;

/// Last log line of a normal boot (no `test=`); `just test image-boot` waits for it.
pub const SYSTEM_UP: &str = "ZELQA is up; memory is online; starting Hearth.";

/// Size of the boot stack every CPU path starts on (only the boot CPU in M1).
/// M16 T8: 128 KiB leaves room for the in-kernel filesystem self-test, whose
/// worst-case frame is about 42 KiB on the call chain from `kernel_main`.
pub const BOOT_STACK_SIZE: usize = 128 * 1024;

#[repr(C, align(16))]
pub struct Stack([u8; BOOT_STACK_SIZE]);

impl core::fmt::Debug for Stack {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Stack({BOOT_STACK_SIZE} bytes)")
    }
}

/// The boot stack. Only the entry assembly touches it (through `sym`), to set the stack pointer.
pub static mut BOOT_STACK: Stack = Stack([0; BOOT_STACK_SIZE]);

/// TSC/counter at kernel entry, read again from the high stack (D65).
static EARLY_TICK: AtomicU64 = AtomicU64::new(0);

/// What the panic handler needs to know about the boot.
#[derive(Debug, Clone, Copy)]
pub struct BootState {
    pub runtime_services: u64,
    pub cmdline: &'static str,
}

pub static BOOT: SpinLock<Option<BootState>> = SpinLock::new(None);

/// The test this boot runs (`test=<name>` on the command line), if any.
pub fn diag_mode() -> bool {
    let boot = BOOT.try_lock().and_then(|b| *b);
    boot.is_some_and(|b| cmdline::value(b.cmdline, "diag").is_some())
}

/// The `test=` of the command line, when there is one.
pub fn test_mode() -> Option<&'static str> {
    BOOT.try_lock()
        .and_then(|b| *b)
        .and_then(|b| cmdline::value(b.cmdline, "test"))
}

/// Rust entry point, called by `_start` in `arch/` with the loader's `BootInfo` pointer.
///
/// # Safety
/// Only `_start` calls this, once, with the pointer zelqa-boot passed: either null/garbage
/// (then the kernel halts) or a `BootInfo` in loader-data memory that lives forever.
pub unsafe extern "C" fn kernel_main(info: *const BootInfo) -> ! {
    let entered = arch::ticks();
    if info.is_null() || !info.is_aligned() {
        arch::halt_forever();
    }
    // SAFETY: zelqa-boot passes a pointer to a BootInfo in loader-data memory that nothing else
    // uses; the header is checked before any other field is trusted.
    let bi: &'static BootInfo = unsafe { &*info };
    if bi.check_header().is_err() {
        arch::halt_forever();
    }
    screen::early_mark(&bi.framebuffer, 0);

    // The memory map gates every physical read below.
    let mm = &bi.memory_map;
    let map_bytes: &'static [u8] = if mm.buffer.is_empty() {
        &[]
    } else {
        // SAFETY: the loader allocated this buffer (loader data) and ExitBootServices filled it;
        // its size is part of the checked BootInfo.
        unsafe { core::slice::from_raw_parts(mm.buffer.base as *const u8, mm.buffer.size as usize) }
    };
    let Ok(map) = MemoryMap::parse(map_bytes, mm.map_size as usize, mm.desc_size as usize) else {
        arch::halt_forever();
    };
    let mem = phys::Identity { map };
    screen::early_mark(&bi.framebuffer, 1);

    let cmdline = read_cmdline(bi, &mem);
    *BOOT.lock() = Some(BootState {
        runtime_services: bi.uefi_runtime_services,
        cmdline,
    });

    let acpi = if bi.acpi_rsdp != 0 {
        zelqa_acpi::Acpi::new(&mem, bi.acpi_rsdp).ok()
    } else {
        None
    };
    let console = acpi
        .as_ref()
        .and_then(|a| a.console_uart())
        .or_else(|| dt_console(bi, &mem));
    if let Some((u, _)) = console {
        // SAFETY: ACPI describes this UART as the console; nothing else in the kernel drives it.
        log::set_serial(unsafe { uart::Port::new(u) });
    }

    kprintln!();
    kprintln!(
        "ZELQA kernel {} ({})",
        env!("CARGO_PKG_VERSION"),
        arch::NAME
    );
    match console {
        Some((u, from)) => kprintln!("console: {u} (from {})", from.name()),
        None => kprintln!("console: no UART described by ACPI or the device tree; log on screen"),
    }
    kprintln!("cmdline: \"{cmdline}\"");

    screen::early_mark(&bi.framebuffer, 2);
    let dt = memory::device_tree_range(bi, &mem);
    let (reserved, nres) = memory::boot_reservations(bi, dt);
    let back = match screen::back_buffer_bytes(bi) {
        Ok(need) => match screen::choose_back_buffer(&map, need, &reserved[..nres]) {
            Ok(b) => Some(b),
            Err(why) => {
                kprintln!("screen: none ({why})");
                None
            }
        },
        Err(why) => {
            kprintln!("screen: none ({why})");
            None
        }
    };
    screen::early_mark(&bi.framebuffer, 3);
    if let Err(why) = memory::init(bi, &map, back, dt) {
        kprintln!("memory: failed ({why})");
    }
    screen::early_mark(&bi.framebuffer, 4);
    if let Some(b) = back {
        match screen::init(bi, b) {
            Ok((w, h)) => {
                screen::boot(BOOT_PROGRESS);
                kprintln!("screen: {w}x{h}, boot screen drawn");
            }
            Err(why) => kprintln!("screen: none ({why})"),
        }
    }
    if !log::has_serial() {
        // No UART: the log goes to the screen instead of the boot screen.
        log::enable_screen();
    }

    // SAFETY: boot CPU, exceptions still masked, firmware/D27 identity map still active.
    unsafe { arch::init_exceptions() };
    let uart_mmio = match console {
        Some((zelqa_acpi::Uart::Pl011 { base }, _))
        | Some((zelqa_acpi::Uart::Ns16550Mmio { base, .. }, _)) => Some(base),
        _ => None,
    };
    EARLY_TICK.store(entered, Ordering::Release);
    if let Err(why) = paging::firmware_devices(bi, acpi.as_ref(), &mem, uart_mmio)
        .and_then(|d| paging::switch(bi, &map, d.as_slice()))
    {
        kprintln!("paging: failed ({why})");
        dispatch(bi);
    }
    // `switch` jumps to [`boot_high`] on success and does not return.
    arch::halt_forever();
}

/// Higher-half continuation. The boot stack below this frame was not rewritten (D65).
///
/// # Safety
/// Only [`crate::arch::enter_higher_half`] calls this, on the high alias of the boot
/// stack, with the kernel's page tables already active.
pub unsafe extern "C" fn boot_high() -> ! {
    paging::mark_higher_half();
    let bi_ptr = paging::early_bi();
    if bi_ptr == 0 {
        arch::halt_forever();
    }
    // SAFETY: `bi_ptr` is the BootInfo pointer stored before the jump. Loader memory
    // stays identity-mapped; the pointer is a physical address, not a lifted one.
    let bi = unsafe { &*(bi_ptr as *const BootInfo) };
    match paging::finish_high(bi) {
        Ok(()) => paging::describe(),
        Err(why) => kprintln!("paging: failed ({why})"),
    }
    dispatch(bi)
}

fn dispatch(bi: &BootInfo) -> ! {
    let entered = EARLY_TICK.load(Ordering::Acquire);
    let mm = &bi.memory_map;
    let map_bytes: &'static [u8] = if mm.buffer.is_empty() {
        &[]
    } else {
        // SAFETY: the loader's memory-map buffer is still identity-mapped RAM.
        unsafe { core::slice::from_raw_parts(mm.buffer.base as *const u8, mm.buffer.size as usize) }
    };
    let Ok(map) = MemoryMap::parse(map_bytes, mm.map_size as usize, mm.desc_size as usize) else {
        arch::halt_forever();
    };
    let mem = phys::Identity { map };
    let acpi = if bi.acpi_rsdp != 0 {
        zelqa_acpi::Acpi::new(&mem, bi.acpi_rsdp).ok()
    } else {
        None
    };
    let console = acpi
        .as_ref()
        .and_then(|a| a.console_uart())
        .or_else(|| dt_console(bi, &mem));

    // M17 T2: load the ACPI namespace (DSDT and SSDTs) with the AML interpreter.
    let aml = acpi_aml::load(acpi.as_ref(), mem);

    // M7 T3: build the PCI device table from the ACPI MCFG table and ECAM.
    let found = devices::init(acpi.as_ref(), aml.as_ref());
    devices::add_platform();
    devices::add_i2c_hid(aml.as_ref());
    if acpi.is_some() {
        kprintln!("pci: {found} device functions from MCFG/ECAM");
    }
    let test = test_mode();
    // Device discovery and the ACPI test are the only users of the namespace.
    // Free it before the rest of boot so the normal boot path keeps no ACPI
    // heap allocations (the kernel-boot test checks that the heap is empty).
    let aml = if test == Some("acpi") {
        aml
    } else {
        drop(aml);
        None
    };

    let timer = time::init(bi, acpi.as_ref(), &mem);
    time::set_wall(bi.wall_seconds);
    {
        // M14 T5: mix boot facts, cycle counter, nanosecond clock and a stack
        // address into the first RNG seed before interrupts are enabled.
        let anchor = 0u8;
        let mut entropy = [0u8; 40];
        entropy[0..8].copy_from_slice(&entered.to_le_bytes());
        entropy[8..16].copy_from_slice(&bi.acpi_rsdp.to_le_bytes());
        entropy[16..24].copy_from_slice(&(bi as *const BootInfo as u64).to_le_bytes());
        entropy[24..32].copy_from_slice(&(&anchor as *const u8 as u64).to_le_bytes());
        entropy[32..40].copy_from_slice(&arch::ticks().to_le_bytes());
        rng::init(&entropy);
    }
    if timer.is_ok()
        && let Err(why) = smp::init(bi, acpi.as_ref(), &mem)
    {
        log::serial_line(format_args!("smp: {why}"));
    }
    match &timer {
        Ok(_) => arch::enable_interrupts(),
        Err(why) => kprintln!("timer: failed ({why})"),
    }
    if shows_boot_bar() {
        let to = if timer.is_ok() {
            BOOT_BAR_DONE
        } else {
            BOOT_PROGRESS
        };
        if timer.is_ok() {
            time::animate_boot_progress(BOOT_PROGRESS, BOOT_BAR_DONE);
        } else {
            screen::boot(to);
        }
    }

    match test {
        Some("kernel-boot") => {
            let r = checks::kernel_boot(bi, &map, &mem, acpi.as_ref(), entered);
            report("kernel-boot", r)
        }
        Some("acpi") => report("acpi", acpi_aml::test(acpi.as_ref(), aml.as_ref())),
        Some("alloc") => report("alloc", memory::test_alloc()),
        Some("paging") => report("paging", paging::test_paging()),
        Some("page-fault") => report("page-fault", paging::test_page_fault()),
        Some("timer") => report("timer", time::test_timer()),
        Some("tickless") => report("tickless", time::test_tickless()),
        Some("no-dt-gic") => report("no-dt-gic", time::test_no_dt_gic()),
        Some("weaves") => report("weaves", weave::test_weaves()),
        Some("weave-crash") => report("weave-crash", weave::test_weave_crash()),
        Some("crash-storm") => report("crash-storm", weave::test_crash_storm()),
        Some("fs-crash") => report("fs-crash", checks::fs_crash()),
        Some("syscalls") => report("syscalls", weave::test_syscalls()),
        Some("sched-lock") => report("sched-lock", weave::test_sched_lock()),
        Some("prio") => report("prio", weave::test_prio()),
        Some("smp") => report("smp", weave::test_smp()),
        Some("smp-stress") => report("smp-stress", weave::test_smp_stress()),
        Some("tlb") => report("tlb", weave::test_tlb()),
        Some("futex") => report("futex", weave::test_futex()),
        Some("elf") => report("elf", weave::test_elf()),
        Some("tasks") => report("tasks", weave::test_tasks()),
        Some("ipc") => report("ipc", weave::test_ipc()),
        Some("rights") => report("rights", weave::test_rights()),
        Some("copy") => report("copy", weave::test_copy()),
        Some("keep") => report("keep", weave::test_keep()),
        Some("call") => report("call", weave::test_call()),
        Some("drop") => report("drop", weave::test_drop()),
        Some("life") => report("life", weave::test_life()),
        Some("kguard") => report("kguard", weave::test_kguard()),
        Some("ipc-bench") => report("ipc-bench", weave::test_ipc_bench()),
        Some("mem") => report("mem", weave::test_mem()),
        Some("mem-life") => report("mem-life", weave::test_mem_life()),
        Some("room") => report("room", weave::test_room()),
        Some("usage") => report("usage", weave::test_usage()),
        Some("display-restart") => report("display-restart", weave::test_display_restart()),
        Some("reader") => report("reader", weave::test_reader()),
        Some("wifi-page") => report("wifi-page", weave::test_wifi_page()),
        Some("display") => match weave::test_display() {
            Ok(()) => {
                kprintln!("ZELQA-TEST: PASS display");
                arch::halt_forever()
            }
            Err(why) => report("display", Err(why)),
        },
        Some("xfer") => report("xfer", weave::test_xfer()),
        Some("posix") => report("posix", weave::test_posix()),
        Some("sdk-app") => report("sdk-app", weave::test_sdk_app()),
        Some("wasm") => report("wasm", weave::test_wasm()),
        Some("ports") => report("ports", weave::test_ports()),
        Some("c-program") => report("c-program", weave::test_c()),
        Some("rust-program") => report("rust-program", weave::test_rust()),
        Some("hearth") => report("hearth", weave::test_hearth()),
        Some("devices") => report("devices", ipc::test_devices()),
        Some("driver-block") => report("driver-block", weave::test_driver_block()),
        Some("driver-restart") => report("driver-restart", weave::test_driver_restart()),
        Some("driver-net") => report("driver-net", weave::test_driver_net()),
        Some("driver-gpu") => report("driver-gpu", weave::test_driver_gpu()),
        Some("driver-input") => report("driver-input", weave::test_driver_input()),
        Some("xhci") => report("xhci", weave::test_xhci()),
        Some("xhci-hid") => report("xhci-hid", weave::test_xhci_hid()),
        Some("xhci-storage") => report("xhci-storage", weave::test_xhci_storage()),
        Some("nvme") => report("nvme", weave::test_nvme()),
        Some("ahci") => report("ahci", weave::test_ahci()),
        Some("e1000e") => report("e1000e", weave::test_e1000e()),
        Some("hda") => report("hda", weave::test_hda()),
        Some("audio") => report("audio", weave::test_audio()),
        Some("media") => report("media", media::test_media()),
        Some("fs-test") => report("fs-test", weave::test_fs()),
        Some("unix") => report("unix", weave::test_unix()),
        Some("system-test") => report("system-test", weave::test_system()),
        Some("install-test") => report("install-test", weave::test_install()),
        Some("update-install") => {
            report("update-install", weave::test_update_stage("update-install"))
        }
        Some("update-apply") => report("update-apply", weave::test_update_stage("update-apply")),
        Some("update-break") => report("update-break", weave::test_update_stage("update-break")),
        Some("update-confirm") => {
            report("update-confirm", weave::test_update_probe("update-confirm"))
        }
        Some("update-boot") => report("update-boot", weave::test_update_probe("update-boot")),
        Some("recovery-prepare") => report(
            "recovery-prepare",
            weave::test_update_stage("recovery-prepare"),
        ),
        Some("recovery-test") => report("recovery-test", weave::test_update_probe("recovery-test")),
        Some("recovery-flag-prepare") => report(
            "recovery-flag-prepare",
            weave::test_update_stage("recovery-flag-prepare"),
        ),
        Some("recovery-flag-test") => report(
            "recovery-flag-test",
            weave::test_update_probe("recovery-flag-test"),
        ),
        Some("install-boot") => report("install-boot", weave::test_update_probe("install-boot")),
        Some("ab-boot") => report("ab-boot", weave::test_update_probe("ab-boot")),
        Some("app-test") => report("app-test", weave::test_app()),
        Some("uninstall") => report("uninstall", weave::test_uninstall()),
        Some("rng") => report("rng", weave::test_rng()),
        Some("aslr") => report("aslr", weave::test_aslr()),
        Some("wx") => report("wx", weave::test_wx()),
        Some("security") => report("security", weave::test_security()),
        Some("syscall-fuzz") => report("syscall-fuzz", weave::test_syscall_fuzz()),
        Some("net-dhcp") => report("net-dhcp", weave::test_net_dhcp()),
        Some("net-dns") => report("net-dns", weave::test_net_dns()),
        Some("net-http") => report("net-http", weave::test_net_http()),
        Some("net-tls") => report("net-tls", weave::test_net_tls()),
        Some("net-stress") => report("net-stress", weave::test_net_stress()),
        Some("fp") => report("fp", weave::test_fp()),
        Some("guard") => report("guard", weave::test_guard()),
        Some("idle") => report("idle", weave::test_idle()),
        Some("vectors") => report("vectors", weave::test_vectors()),
        Some("panic") => selftest::deliberate_panic(),
        Some("exception-screen") => arch::raise_exception_screen_test(),
        Some("exception-fault") => arch::raise_exception_fault_test(),
        Some("screen-console") => {
            {
                let mut lines = log::LINES.lock();
                lines.clear();
                let _ = zelqa_gfx::scenes::write_console_test(&mut *lines);
            }
            screen::console();
            kprintln!("ZELQA-TEST: PASS screen-console");
            arch::halt_forever()
        }
        Some("dt-console") => {
            // Run on a machine without ACPI: the console must come from the device tree.
            let r = match (acpi.is_some(), console) {
                (true, _) => Err("machine has ACPI; this test needs a device-tree-only machine"),
                (false, Some((_, zelqa_acpi::UartSource::DeviceTree))) => Ok(()),
                (false, _) => Err("no console UART from the device tree"),
            };
            report("dt-console", r)
        }
        Some("gfx") => {
            // Draw the vector showcase; the runner compares the captured screen with
            // the golden rendered by the same function on the host.
            screen::showcase();
            kprintln!("ZELQA-TEST: PASS gfx");
            arch::halt_forever()
        }
        Some("desktop") => {
            screen::desktop();
            for line in zelqa_desktop::desktop_a11y() {
                kprintln!("desktop-a11y: {line}");
            }
            for line in zelqa_desktop::script_report() {
                kprintln!("desktop-script: {line}");
            }
            kprintln!("ZELQA-TEST: PASS desktop");
            arch::halt_forever()
        }
        Some("ui") => {
            screen::ui();
            for line in zelqa_ui::a11y_dump() {
                kprintln!("ui-a11y: {line}");
            }
            for line in zelqa_ui::key_dump() {
                kprintln!("ui-key-a11y: {line}");
            }
            kprintln!("ZELQA-TEST: PASS ui");
            arch::halt_forever()
        }
        Some("gfx-bench") => match screen::showcase_bench() {
            Ok(()) => {
                kprintln!("ZELQA-TEST: PASS gfx-bench");
                arch::halt_forever()
            }
            Err(why) => report("gfx-bench", Err(why)),
        },
        Some("boot-bench") => {
            // M16 T3: cold boot to a usable desktop. The runner measures QEMU
            // start to PASS and the screen must match the desktop golden.
            screen::desktop();
            kprintln!("ZELQA-TEST: PASS boot-bench");
            arch::halt_forever()
        }
        Some("mem-bench") => report("mem-bench", screen::empty_desktop_bench().map(|_| ())),
        Some("app-frame-bench") => match screen::app_frame_bench() {
            Ok(()) => {
                kprintln!("ZELQA-TEST: PASS app-frame-bench");
                arch::halt_forever()
            }
            Err(why) => report("app-frame-bench", Err(why)),
        },
        Some("search-bench") => report("search-bench", checks::search_bench()),
        Some("experience") => match checks::experience() {
            Ok(()) => {
                screen::experience();
                for line in zelqa_desktop::experience_a11y() {
                    kprintln!("experience-a11y: {line}");
                }
                for line in zelqa_desktop::script_report() {
                    kprintln!("experience-script: {line}");
                }
                for line in zelqa_desktop::experience_features() {
                    kprintln!("{line}");
                }
                kprintln!("experience-ok");
                kprintln!("ZELQA-TEST: PASS experience");
                arch::halt_forever()
            }
            Err(why) => report("experience", Err(why)),
        },
        Some(test @ ("browser" | "browser-article" | "browser-form")) => {
            let (page, scene): (&str, fn()) = match test {
                "browser" => ("hjem", screen::browser),
                "browser-article" => ("artikkel", screen::browser_article),
                _ => ("skjema", screen::browser_form),
            };
            scene();
            kprintln!("browser-page: {page}");
            for line in zelqa_desktop::browser_scene_a11y(page) {
                kprintln!("browser-a11y: {line}");
            }
            for line in zelqa_desktop::browser_script_report() {
                kprintln!("browser-script: {line}");
            }
            kprintln!("browser-ok");
            kprintln!("ZELQA-TEST: PASS {test}");
            arch::halt_forever()
        }
        Some("screen-log") => {
            // Run on a machine whose firmware describes no console UART (QEMU without a serial
            // port; on AArch64 a device tree without a console). The runner has no serial line
            // to read: it watches the screen until it equals the golden, which shows this log.
            if log::has_serial() {
                report(
                    "screen-log",
                    Err("a console UART was found; this test needs a machine without one"),
                )
            }
            kprintln!("ZELQA-TEST: PASS screen-log");
            arch::halt_forever()
        }
        Some("boot-screen") => {
            // The runner captures the screen after PASS and compares it with the golden image,
            // so stay on this screen instead of powering off.
            kprintln!("ZELQA-TEST: PASS boot-screen");
            arch::halt_forever()
        }
        Some(other) => {
            kprintln!("ZELQA-TEST: FAIL {other} (unknown test)");
            power::off(bi.uefi_runtime_services, false)
        }
        None => {
            kprintln!("{SYSTEM_UP}");
            if let Err(why) = weave::run_hearth() {
                kprintln!("hearth: failed to start ({why})");
            }
            arch::halt_forever()
        }
    }
}

/// Screens that stay on the boot artwork after init (not the panic, log or console tests).
fn shows_boot_bar() -> bool {
    if log::uses_screen() {
        return false;
    }
    !matches!(
        test_mode(),
        Some("panic")
            | Some("exception-screen")
            | Some("exception-fault")
            | Some("screen-console")
            | Some("screen-log")
            | Some("gfx")
            | Some("ui")
            | Some("desktop")
            | Some("experience")
            | Some("browser")
            | Some("browser-article")
            | Some("browser-form")
    )
}

/// The console UART named by the device tree's `/chosen/stdout-path`, if the loader passed a
/// device tree (machines without ACPI).
fn dt_console(
    bi: &BootInfo,
    mem: &phys::Identity<'_>,
) -> Option<(zelqa_acpi::Uart, zelqa_acpi::UartSource)> {
    use zelqa_acpi::PhysMem;
    if bi.device_tree == 0 {
        return None;
    }
    let size = zelqa_fdt::total_size(mem.read(bi.device_tree, 40)?)?;
    let fdt = zelqa_fdt::Fdt::new(mem.read(bi.device_tree, size)?).ok()?;
    let (u, _) = fdt.stdout_uart().ok()??;
    let uart = match u.kind {
        zelqa_fdt::UartKind::Pl011 => zelqa_acpi::Uart::Pl011 { base: u.base },
        zelqa_fdt::UartKind::Ns16550 { reg_shift } => zelqa_acpi::Uart::Ns16550Mmio {
            base: u.base,
            reg_shift,
        },
    };
    Some((uart, zelqa_acpi::UartSource::DeviceTree))
}

fn report(name: &str, r: Result<(), &'static str>) -> ! {
    let rt = BOOT.lock().map_or(0, |b| b.runtime_services);
    match r {
        Ok(()) => {
            kprintln!("ZELQA-TEST: PASS {name}");
            power::off(rt, true)
        }
        Err(why) => {
            kprintln!("ZELQA-TEST: FAIL {name} ({why})");
            power::off(rt, false)
        }
    }
}

/// The command line as UTF-8 (empty if missing, unreadable or not UTF-8).
fn read_cmdline(bi: &BootInfo, mem: &phys::Identity<'_>) -> &'static str {
    use zelqa_acpi::PhysMem;
    if bi.cmdline.is_empty() || bi.cmdline.size > 4096 {
        return "";
    }
    let Some(bytes) = mem.read(bi.cmdline.base, bi.cmdline.size as usize) else {
        return "";
    };
    // SAFETY: `read` checked the range is RAM; loader data is never reused in M1, so the bytes
    // live (unchanged) for the rest of the kernel's life.
    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(bytes.as_ptr(), bytes.len()) };
    core::str::from_utf8(bytes).unwrap_or("")
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    struct P;
    impl core::fmt::Write for P {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            log::write_fmt_panicking(format_args!("{s}"));
            Ok(())
        }
    }
    let _ = write!(P, "\n!!! KERNEL PANIC: {}", info.message());
    let mut location = screen::TextBuf::<160>::new();
    if let Some(l) = info.location() {
        let _ = write!(location, "{}:{}:{}", l.file(), l.line(), l.column());
        let _ = write!(P, "\n!!! at {}", location.as_str());
    }
    let _ = writeln!(P);
    let mut message = screen::TextBuf::<320>::new();
    let _ = write!(message, "{}", info.message());
    screen::panic(message.as_str(), location.as_str());
    let state = BOOT.try_lock().and_then(|b| *b);
    if test_mode() == Some("panic") {
        // Printed only from inside the panic path, so the test proves the handler ran.
        // The screen is captured and compared after PASS, so stay instead of powering off.
        let _ = writeln!(P, "ZELQA-TEST: PASS panic");
        arch::halt_forever()
    }
    if test_mode().is_some() {
        let _ = writeln!(
            P,
            "ZELQA-TEST: FAIL {} (kernel panic)",
            test_mode().unwrap_or("?")
        );
        power::off(state.map_or(0, |s| s.runtime_services), false)
    }
    arch::halt_forever()
}
