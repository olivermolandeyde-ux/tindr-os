// SPDX-License-Identifier: Apache-2.0
//! Hearth: ZELQA's first user process and service supervisor (M6, D85).
//!
//! Hearth lists the initrd, reads every `*.manifest`, creates one supervisor
//! Gate, starts each service with `SYS_SPAWN`, and receives Task events on the
//! Gate. A service with `restart = always` is started again after it exits or
//! is killed; a crash is logged with its reason, PC and fault address.
#![no_std]
#![no_main]

extern crate alloc;

#[path = "../virtio-blk/disk.rs"]
mod disk;
#[path = "../virtio-blk/ab.rs"]
mod ab;
mod update;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};
use zelqa_manifest::{Kind, Manifest, PciMatch, Restart};

static FS_TEST_MODE: AtomicBool = AtomicBool::new(false);
static AUDIO_TEST_MODE: AtomicBool = AtomicBool::new(false);
/// Set when the kernel handed Hearth the display handle.
static HAS_SCREEN: AtomicBool = AtomicBool::new(false);
/// Set on a normal boot, so programs do not run their self-tests.
static NORMAL_BOOT: AtomicBool = AtomicBool::new(false);
/// `diag` on the command line: programs say more, and the screen keeps the log.
static DIAG: AtomicBool = AtomicBool::new(false);
/// `test=display-restart`: the first display Task must exit once.
static DISPLAY_CRASH_TEST: AtomicBool = AtomicBool::new(false);
/// `test=reader`: the display Task lets a key start the screen reader.
static READER_TEST: AtomicBool = AtomicBool::new(false);
/// `test=wifi-page`: the Wi-Fi driver is started without a card, and pretends.
static WIFI_TEST: AtomicBool = AtomicBool::new(false);
/// `test=usage`: the display Task checks what it measures.
static USAGE_TEST: AtomicBool = AtomicBool::new(false);
/// A program that keeps dying is left alone after this many restarts, so it
/// cannot eat the machine.
const MAX_RESTARTS: u32 = 8;
use zelqa_sched::{
    EVENT_EXIT, EVENT_KILL, KILL_PAGE_FAULT, KILL_UNDEFINED, TaskEvent, TASK_EVENT_BYTES,
};

const MAX_SERVICES: usize = 32;

struct Service {
    name: String,
    program: String,
    restart: Restart,
    /// `Service` or `Driver` (M7). Drivers are supervised like services.
    kind: Kind,
    /// PCI ids a driver claims, for logs.
    pci: Option<PciMatch>,
    /// `match = class:...`, when the driver takes any vendor's function.
    pci_class: Option<u32>,
    /// `grant = screen` in the manifest.
    screen: bool,
    /// `boot = normal` in the manifest.
    normal_boot: bool,
    attempt: u32,
    task: Option<u64>,
}

fn reason_name(reason: u32) -> &'static str {
    match reason {
        KILL_PAGE_FAULT => "page-fault",
        KILL_UNDEFINED => "undefined-instruction",
        zelqa_sched::KILL_OTHER => "exception",
        _ => "unknown",
    }
}

fn start_service(svc: &mut Service, gate: u64) -> bool {
    let mut arg = u64::from(svc.attempt);
    if FS_TEST_MODE.load(Ordering::Relaxed) && svc.name == "virtio-blk" {
        // Mark the first move of the block driver as the M8 filesystem test run.
        arg |= 1u64 << 32;
    }
    if AUDIO_TEST_MODE.load(Ordering::Relaxed) && svc.name == "audio" {
        // Tell the audio service to spawn its test client (M18 T5).
        arg |= 1u64 << 33;
    }
    if NORMAL_BOOT.load(Ordering::Relaxed) {
        arg |= 1u64 << 34;
    }
    if DISPLAY_CRASH_TEST.load(Ordering::Relaxed) && svc.name == "display" && svc.attempt == 0 {
        arg |= 1u64 << 35;
    }
    if USAGE_TEST.load(Ordering::Relaxed) && svc.name == "display" {
        arg |= 1u64 << 36;
    }
    if DIAG.load(Ordering::Relaxed) {
        arg |= 1u64 << 37;
    }
    if READER_TEST.load(Ordering::Relaxed) && svc.name == "display" {
        arg |= 1u64 << 38;
    }
    if WIFI_TEST.load(Ordering::Relaxed) && svc.name == "iwlwifi" {
        arg |= 1u64 << 39;
    }
    let id = zelqa_rt::spawn(&svc.program, gate, arg);
    if id >= u64::MAX - 64 {
        zelqa_rt::say(&format!(
            "hearth: could not start {} (error {:#x})\n",
            svc.name, id
        ));
        return false;
    }
    if svc.screen && zelqa_rt::display_grant(id) != 0 {
        zelqa_rt::say(&format!("hearth: could not give {} the screen\n", svc.name));
    }
    svc.task = Some(id);
    true
}

/// True when the kernel device list has a PCI function matching `pci`. Virtio
/// functions may report either the transitional ids (1000/1001) or the
/// modern-only ids (1041/1042); both name the same device type.
fn device_present(pci: PciMatch) -> bool {
    let same_family = |a: u16, b: u16| {
        a == b
            || (pci.vendor == 0x1af4
                && ((a == 0x1000 && b == 0x1041) || (a == 0x1041 && b == 0x1000))
                || ((a == 0x1001 && b == 0x1042) || (a == 0x1042 && b == 0x1001)))
    };
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        if zelqa_rt::dev_list(index, &mut info) != 0 {
            return false;
        }
        if info.vendor == pci.vendor && same_family(info.device, pci.device) {
            return true;
        }
        index += 1;
    }
}

/// True when some PCI function has this class, subclass and interface.
fn class_present(class: u32) -> bool {
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        if zelqa_rt::dev_list(index, &mut info) != 0 {
            return false;
        }
        let found = u32::from(info.class) << 16
            | u32::from(info.subclass) << 8
            | u32::from(info.prog_if);
        if found == class {
            return true;
        }
        index += 1;
    }
}

fn read_manifest(path: &str, services: &mut Vec<Service>) -> bool {
    let mut buf = [0u8; zelqa_manifest::MAX_BYTES];
    let n = zelqa_rt::initrd_read(path, &mut buf);
    if n >= u64::MAX - 64 {
        zelqa_rt::say(&format!("hearth: cannot read {path} (error {:#x})\n", n));
        return false;
    }
    let Ok(manifest) = zelqa_manifest::parse(&buf[..n as usize]) else {
        zelqa_rt::say(&format!("hearth: bad manifest {path}\n"));
        return false;
    };
    let Manifest {
        name,
        program,
        restart,
        kind,
        pci,
        pci_class,
        screen,
        normal_boot,
    } = manifest;
    if services.iter().any(|s| s.name == name) {
        zelqa_rt::say(&format!("hearth: duplicate service {name}\n"));
        return false;
    }
    if services.len() >= MAX_SERVICES {
        zelqa_rt::say("hearth: too many services\n");
        return false;
    }
    services.push(Service {
        name: String::from(name),
        program: String::from(program),
        restart,
        kind,
        pci,
        pci_class,
        screen,
        normal_boot,
        attempt: 0,
        task: None,
    });
    true
}

fn start_and_log(svc: &mut Service, gate: u64) {
    if svc.kind == Kind::Driver
        && let Some(pci) = svc.pci
        && !device_present(pci)
    {
        return;
    }
    if let Some(class) = svc.pci_class
        && !class_present(class)
    {
        return;
    }
    if start_service(svc, gate) {
        match (svc.kind, svc.pci) {
            (Kind::Driver, Some(pci)) => zelqa_rt::say(&format!(
                "hearth: started driver {} attempt {} match {:04x}:{:04x}\n",
                svc.name, svc.attempt, pci.vendor, pci.device
            )),
            (Kind::Driver, None) => zelqa_rt::say(&format!(
                "hearth: started driver {} attempt {}\n",
                svc.name, svc.attempt
            )),
            _ => zelqa_rt::say(&format!(
                "hearth: started {} attempt {}\n",
                svc.name, svc.attempt
            )),
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    FS_TEST_MODE.store(a0 & 1 != 0, Ordering::Relaxed);
    AUDIO_TEST_MODE.store(a0 & 2 != 0, Ordering::Relaxed);
    HAS_SCREEN.store(a0 & 4 != 0, Ordering::Relaxed);
    NORMAL_BOOT.store(a0 & 8 != 0, Ordering::Relaxed);
    DISPLAY_CRASH_TEST.store(a0 & 16 != 0, Ordering::Relaxed);
    USAGE_TEST.store(a0 & 32 != 0, Ordering::Relaxed);
    DIAG.store(a0 & 64 != 0, Ordering::Relaxed);
    READER_TEST.store(a0 & 128 != 0, Ordering::Relaxed);
    WIFI_TEST.store(a0 & 256 != 0, Ordering::Relaxed);
    let mut services: Vec<Service> = Vec::new();
    let mut name = [0u8; 128];
    let mut index = 0u64;
    let mut manifests = 0usize;
    loop {
        let n = zelqa_rt::initrd_list(index, &mut name);
        if n >= u64::MAX - 64 {
            if n == zelqa_sched::ERR_NOT_FOUND {
                break;
            }
            zelqa_rt::say(&format!("hearth: initrd listing failed at {index}\n"));
            zelqa_rt::exit_now(1);
        }
        index += 1;
        let Ok(entry) = core::str::from_utf8(&name[..n as usize]) else {
            continue;
        };
        if !entry.ends_with(".manifest") {
            continue;
        }
        manifests += 1;
        let _ = read_manifest(entry, &mut services);
    }
    if a0 & 8 != 0 {
        // A normal boot. The demo service and the drivers are still self-tests
        // that crash on purpose and write to whatever disk they find.
        services.retain(|s| s.normal_boot);
    } else {
        // In the self-test boots the block driver has the disks to itself, and the input
        // tests their devices.
        services.retain(|s| !["keeper", "ps2", "touchpad"].contains(&s.name.as_str()));
    }
    if a0 & 256 != 0 {
        let driver = services.iter_mut().find(|s| s.name == "iwlwifi");
        driver.into_iter().for_each(|s| s.pci = None);
    }
    if a0 & 64 != 0 {
        // The log stays on the screen, to be photographed: nothing draws over it.
        services.retain(|s| s.name != "display");
    }
    if !HAS_SCREEN.load(Ordering::Relaxed) {
        // Without a screen there is nothing to grant, so those services stay off.
        services.retain(|s| !s.screen);
    }
    if manifests == 0 {
        zelqa_rt::say("hearth: no manifests in initrd\n");
        zelqa_rt::exit_now(1);
    }
    // M15 T6: choose the A/B slot before starting services and install its
    // system image as the kernel's read-only `/system` view.
    let mut pending_update = None;
    match update::prepare() {
        Ok(update::BootSelection::Booted {
            slot,
            pending,
            fallback,
            update,
        }) => {
            let name = update::slot_name(slot);
            if pending {
                zelqa_rt::say(&format!("hearth: booting pending slot {name}\n"));
            } else if fallback {
                zelqa_rt::say(&format!("hearth: rolled back to slot {name}\n"));
            } else {
                zelqa_rt::say(&format!("hearth: booting slot {name}\n"));
            }
            pending_update = update;
        }
        Ok(update::BootSelection::Skipped) => {}
        Err(why) => {
            zelqa_rt::say(&format!("hearth: system update skipped: {why}\n"));
        }
    }
    let gate = zelqa_rt::gate_create();
    if gate >= u64::MAX - 64 {
        zelqa_rt::say(&format!("hearth: gate failed (error {:#x})\n", gate));
        zelqa_rt::exit_now(1);
    }
    let mut deferred = Vec::new();
    for (index, svc) in services.iter_mut().enumerate() {
        if pending_update.is_some() && svc.name == "virtio-blk" {
            // Confirm the pending slot before the block driver opens the disk.
            deferred.push(index);
            continue;
        }
        start_and_log(svc, gate);
    }
    if let Some(boot) = pending_update.take() {
        let name = update::slot_name(boot.slot());
        match boot.confirm() {
            Ok(()) => zelqa_rt::say(&format!("hearth: confirmed update slot {name}\n")),
            Err(why) => zelqa_rt::say(&format!("hearth: update confirm failed: {why}\n")),
        }
    }
    for index in deferred {
        start_and_log(&mut services[index], gate);
    }
    let mut evbuf = [0u8; TASK_EVENT_BYTES];
    loop {
        let n = zelqa_rt::recv(gate, &mut evbuf);
        if n != TASK_EVENT_BYTES as u64 {
            zelqa_rt::say(&format!("hearth: bad event ({n})\n"));
            continue;
        }
        let Some(ev) = TaskEvent::from_bytes(&evbuf) else {
            zelqa_rt::say("hearth: undecodable event\n");
            continue;
        };
        let Some(svc) = services.iter_mut().find(|s| s.task == Some(u64::from(ev.task))) else {
            // An event from an older attempt: log it and ignore it.
            zelqa_rt::say(&format!("hearth: event for unknown task {}\n", ev.task));
            continue;
        };
        match ev.kind {
            EVENT_KILL => {
                zelqa_rt::say(&format!(
                    "hearth: crash report name={} reason={} pc={:#x} addr={:#x}\n",
                    svc.name,
                    reason_name(ev.reason),
                    ev.pc,
                    ev.addr
                ));
            }
            EVENT_EXIT => {
                zelqa_rt::say(&format!(
                    "hearth: {} exited status {}\n",
                    svc.name, ev.status
                ));
            }
            _ => {}
        }
        if svc.restart == Restart::Always && svc.attempt >= MAX_RESTARTS {
            zelqa_rt::say(&format!("hearth: gave up on {}\n", svc.name));
            svc.task = None;
        } else if svc.restart == Restart::Always {
            svc.attempt += 1;
            if start_service(svc, gate) {
                zelqa_rt::say(&format!("hearth: restarted {}\n", svc.name));
            }
        } else {
            svc.task = None;
        }
    }
}
