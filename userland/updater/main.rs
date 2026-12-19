// SPDX-License-Identifier: Apache-2.0
//! A/B update stages and boot-probe program for M15 T6/T7 QEMU tests.
//!
//! Modes (arg0):
//! 1. install a fresh A/B disk with version 1.0.0 in slot A (`update-install-ok`)
//! 2. apply a healthy 2.0.0 update to slot B (`update-applied-ok`)
//! 3. write a broken 3.0.0 update into slot A (`update-broken-ok`)
//! 4. probe `/system` after a pending boot (`update-confirm-ok`)
//! 5. probe `/system` after an automatic rollback (`update-rollback-ok`)
#![no_std]
#![no_main]

extern crate alloc;

#[path = "../virtio-blk/ab.rs"]
mod ab;
#[path = "../virtio-blk/disk.rs"]
mod disk;

use alloc::vec;
use alloc::vec::Vec;
use disk::{Ready, block_request, setup};
use zelqa_rt::{
    DevInfo, ERR_NOT_FOUND, SYS_FS_LIST, SYS_FS_READPATH, SYS_FS_RENAME, SYS_FS_WRITEPATH,
    dev_list, dev_open, exit_now, say, syscall, yield_now,
};
use zelqa_update::Version;
use zelqa_update::ab::{MAX_BOOT_TRIES, Slot, SlotState};
use zelqa_update::disk::slot_block;

const V1: Version = Version {
    major: 1,
    minor: 0,
    patch: 0,
};
const V2: Version = Version {
    major: 2,
    minor: 0,
    patch: 0,
};
const V3: Version = Version {
    major: 3,
    minor: 0,
    patch: 0,
};

fn open_block_device() -> Result<Ready, &'static str> {
    let mut index = 0u64;
    loop {
        let mut info = DevInfo::default();
        let rc = dev_list(index, &mut info);
        if rc == ERR_NOT_FOUND {
            return Err("no virtio-blk device found");
        }
        if rc != 0 {
            return Err("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || (info.device != 0x1001 && info.device != 0x1042) {
            continue;
        }
        let handle = dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match setup(handle) {
            Ok(Some(ready)) => return Ok(ready),
            Ok(None) => {
                zelqa_rt::close(handle);
            }
            Err(why) => {
                zelqa_rt::close(handle);
                return Err(why);
            }
        }
    }
}

fn install_fresh() -> Result<(), &'static str> {
    let mut ready = open_block_device()?;
    let image = ab::sample_image(V1, 0x1001)?;
    let meta = ab::install_first(&mut ready, V1, 0x1001, &image)?;
    if meta.active() != Slot::A
        || meta.slot(Slot::A).state() != SlotState::Good
        || meta.slot(Slot::A).version() != V1
        || meta.slot(Slot::B).state() != SlotState::Empty
        || meta.recovery()
    {
        return Err("fresh install metadata is wrong");
    }
    let loaded = ab::load_meta(&mut ready)?;
    if loaded.generation() != meta.generation() || loaded.active() != Slot::A {
        return Err("fresh install metadata did not read back");
    }
    if ab::verify_slot(&mut ready, &loaded, Slot::A)? != V1 {
        return Err("installed slot A image did not verify");
    }
    say("update-install-ok\n");
    Ok(())
}

fn apply_healthy() -> Result<(), &'static str> {
    let mut ready = open_block_device()?;
    let loaded = ab::load_meta(&mut ready)?;
    if loaded.active() != Slot::A
        || loaded.slot(Slot::A).state() != SlotState::Good
        || loaded.slot(Slot::A).version() != V1
    {
        return Err("expected slot A Good 1.0.0 before the update");
    }
    let image = ab::sample_image(V2, 0x1002)?;
    let target = ab::install_update(&mut ready, V2, 0x1002, &image)?;
    if target != Slot::B {
        return Err("healthy update did not target slot B");
    }
    let loaded = ab::load_meta(&mut ready)?;
    let pending = loaded.slot(Slot::B);
    if loaded.active() != Slot::B
        || pending.state() != SlotState::Pending
        || pending.version() != V2
        || pending.tries_left() != MAX_BOOT_TRIES
        || loaded.slot(Slot::A).state() != SlotState::Good
        || loaded.recovery()
    {
        return Err("healthy update metadata is wrong");
    }
    if ab::verify_slot(&mut ready, &loaded, Slot::B)? != V2
        || ab::verify_slot(&mut ready, &loaded, Slot::A)? != V1
    {
        return Err("healthy update images did not verify");
    }
    say("update-applied-ok\n");
    Ok(())
}

fn apply_broken() -> Result<(), &'static str> {
    let mut ready = open_block_device()?;
    let loaded = ab::load_meta(&mut ready)?;
    if loaded.active() != Slot::B
        || loaded.slot(Slot::B).state() != SlotState::Good
        || loaded.slot(Slot::B).version() != V2
    {
        return Err("expected slot B Good 2.0.0 before the broken update");
    }
    let image = ab::sample_image(V3, 0x1003)?;
    let target = ab::install_update(&mut ready, V3, 0x1003, &image)?;
    if target != Slot::A {
        return Err("broken update did not target slot A");
    }
    // Swap in a valid ZELSYS1 image of the same length and version while the
    // metadata still holds the hash of the original image. Parsing succeeds,
    // so only the SHA-256 hash check can reject the tampered slot and trigger
    // the automatic rollback on the next boot.
    let mut swapped = zelqa_update::SystemBuilder::new(V3, 0x1003)
        .map_err(|_| "swapped builder failed")?;
    swapped
        .add("etc/version", b"3.0.0")
        .map_err(|_| "swapped add failed")?;
    swapped
        .add("hello.txt", b"hello from swappy\n")
        .map_err(|_| "swapped add failed")?;
    let swapped = swapped.build().map_err(|_| "swapped build failed")?;
    if swapped.len() != image.len() {
        return Err("swapped image has a different length");
    }
    if zelqa_update::SystemImage::parse(&swapped).is_err() {
        return Err("swapped image is not valid ZELSYS1");
    }
    ab::write_slot(&mut ready, Slot::A, &swapped)?;
    let loaded = ab::load_meta(&mut ready)?;
    if loaded.active() != Slot::A
        || loaded.slot(Slot::A).state() != SlotState::Pending
        || loaded.slot(Slot::A).version() != V3
    {
        return Err("broken update metadata is wrong");
    }
    if loaded.slot(Slot::A).image_sha256() == zelqa_update::sha256(&swapped) {
        return Err("swapped image unexpectedly matches metadata hash");
    }
    if ab::verify_slot(&mut ready, &loaded, Slot::A).is_ok() {
        return Err("swapped slot A still verified");
    }
    say("update-broken-ok\n");
    Ok(())
}

fn read_system(path: &str) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 128];
    let rc = syscall(
        SYS_FS_READPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if rc >= u64::MAX - 64 {
        return None;
    }
    buf.truncate(rc as usize);
    Some(buf)
}

fn list_path(path: &str) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 4096];
    let rc = syscall(
        SYS_FS_LIST,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if rc >= u64::MAX - 64 {
        return None;
    }
    buf.truncate(rc as usize);
    Some(buf)
}

fn wait_system() -> Option<(Vec<u8>, Vec<u8>)> {
    for _ in 0..20_000u32 {
        let version = read_system("/system/version");
        let slot = read_system("/system/slot");
        if let (Some(version), Some(slot)) = (version, slot)
            && !version.is_empty()
            && !slot.is_empty()
        {
            return Some((version, slot));
        }
        yield_now();
    }
    None
}

fn probe_slot(expected_version: &[u8], expected_slot: &[u8], ok_marker: &str) -> ! {
    let Some((version, slot)) = wait_system() else {
        say("update-bad\n");
        exit_now(1);
    };
    if version == expected_version && slot == expected_slot {
        say(ok_marker);
        exit_now(0);
    }
    say("update-bad\n");
    exit_now(1)
}

fn writepath(path: &str, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    )
}

fn prepare_recovery() -> Result<(), &'static str> {
    let mut ready = open_block_device()?;
    let loaded = ab::load_meta(&mut ready)?;
    if loaded.active() != Slot::A
        || loaded.slot(Slot::A).state() != SlotState::Good
        || loaded.slot(Slot::A).version() != V1
    {
        return Err("expected slot A Good 1.0.0 before recovery setup");
    }
    let image2 = ab::sample_image(V2, 0x1002)?;
    let target = ab::install_update(&mut ready, V2, 0x1002, &image2)?;
    if target != Slot::B {
        return Err("recovery setup update did not target slot B");
    }
    // Corrupt both slot images and mark both Bad with the recovery flag set.
    for slot in [Slot::A, Slot::B] {
        let base = slot_block(slot);
        let mut block = [0u8; zelqa_update::disk::BLOCK_SIZE];
        block_request(&mut ready, base, false, &mut block)?;
        block[0] ^= 0xff;
        block_request(&mut ready, base, true, &mut block)?;
    }
    let mut meta = ab::load_meta(&mut ready)?;
    for slot in [Slot::A, Slot::B] {
        let info = meta.slot(slot);
        meta.set_slot(slot, info.changed_state(SlotState::Bad, 0))
            .map_err(|_| "recovery metadata update failed")?;
    }
    meta.set_active(Slot::A);
    meta.set_recovery(true);
    ab::commit_meta(&mut ready, &mut meta)?;
    let check = ab::load_meta(&mut ready)?;
    if !check.recovery()
        || check.slot(Slot::A).state() != SlotState::Bad
        || check.slot(Slot::B).state() != SlotState::Bad
    {
        return Err("recovery setup metadata is wrong");
    }
    say("recovery-prepared-ok\n");
    Ok(())
}

fn prepare_recovery_flag() -> Result<(), &'static str> {
    let mut ready = open_block_device()?;
    let mut meta = ab::load_meta(&mut ready)?;
    if meta.active() != Slot::A
        || meta.slot(Slot::A).state() != SlotState::Good
        || meta.slot(Slot::A).version() != V1
        || meta.slot(Slot::B).state() != SlotState::Empty
        || meta.recovery()
    {
        return Err("expected fresh slot A Good before setting the recovery flag");
    }
    // Only the flag is set; slot A stays valid and Good.
    meta.set_recovery(true);
    ab::commit_meta(&mut ready, &mut meta)?;
    let check = ab::load_meta(&mut ready)?;
    if !check.recovery()
        || check.active() != Slot::A
        || check.slot(Slot::A).state() != SlotState::Good
        || ab::verify_slot(&mut ready, &check, Slot::A)? != V1
    {
        return Err("recovery flag metadata is wrong");
    }
    say("recovery-flag-prepared-ok\n");
    Ok(())
}

fn rename_path(old: &str, new: &str) -> u64 {
    syscall(
        SYS_FS_RENAME,
        old.as_ptr() as u64,
        old.len() as u64,
        new.as_ptr() as u64,
        new.len() as u64,
    )
}

fn root_has_home(entries: &[u8]) -> bool {
    entries.split(|b| *b == b'\n').any(|line| {
        let name = line.strip_suffix(b"/").unwrap_or(line);
        name == b"home"
    })
}

fn probe_install_boot() -> ! {
    let Some((version, slot)) = wait_system() else {
        say("update-bad\n");
        exit_now(1);
    };
    if version != b"2.0.0\n" || slot != b"B\n" {
        say("update-bad\n");
        exit_now(1);
    }
    if writepath("/home/note.txt", b"user data stays\n") != 16 {
        say("update-bad\n");
        exit_now(1);
    }
    if read_system("/home/note.txt").as_deref() != Some(b"user data stays\n".as_slice()) {
        say("update-bad\n");
        exit_now(1);
    }
    let Some(root) = list_path("/") else {
        say("update-bad\n");
        exit_now(1);
    };
    let Some(home) = list_path("/home") else {
        say("update-bad\n");
        exit_now(1);
    };
    if root_has_home(&root)
        || !home
            .split(|b| *b == b'\n')
            .any(|line| line == b"note.txt")
    {
        say("update-bad\n");
        exit_now(1);
    }
    if rename_path("/home/note.txt", "/stolen.txt") != u64::MAX - 2 {
        say("update-bad\n");
        exit_now(1);
    }
    if writepath("/system/evil.txt", b"x") < u64::MAX - 64 {
        say("update-bad\n");
        exit_now(1);
    }
    if read_system("/system/version").as_deref() != Some(b"2.0.0\n".as_slice())
        || read_system("/home/note.txt").as_deref() != Some(b"user data stays\n".as_slice())
    {
        say("update-bad\n");
        exit_now(1);
    }
    say("install-boot-ok\n");
    exit_now(0)
}

fn probe_ab_boot() -> ! {
    let Some((version, slot)) = wait_system() else {
        say("update-bad\n");
        exit_now(1);
    };
    if version == b"1.0.0\n"
        && slot == b"A\n"
        && read_system("/system/etc/version").as_deref() == Some(b"1.0.0\n".as_slice())
    {
        say("ab-boot-ok\n");
        exit_now(0);
    }
    say("update-bad\n");
    exit_now(1)
}

fn report_bad(why: &str) -> ! {
    say("update-bad: ");
    say(why);
    say("\n");
    exit_now(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let result = match a0 {
        1 => install_fresh(),
        2 => apply_healthy(),
        3 => apply_broken(),
        4 => probe_slot(b"2.0.0\n", b"B\n", "update-confirm-ok\n"),
        5 => probe_slot(b"2.0.0\n", b"B\n", "update-rollback-ok\n"),
        6 => prepare_recovery(),
        7 => probe_slot(b"1.0.0\n", b"B\n", "recovery-ok\n"),
        8 => probe_install_boot(),
        9 => probe_ab_boot(),
        10 => prepare_recovery_flag(),
        11 => probe_slot(b"1.0.0\n", b"A\n", "recovery-flag-ok\n"),
        _ => Err("unknown updater mode"),
    };
    match result {
        Ok(()) => 0,
        Err(why) => report_bad(why),
    }
}
