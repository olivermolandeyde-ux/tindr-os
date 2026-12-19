// SPDX-License-Identifier: Apache-2.0
//! System installer for a fresh A/B disk (M15 T5).
//!
//! Opens the virtio-blk device, formats the raw A/B disk layout, installs the
//! first ZELSYS1 image into slot A, then writes an update into the inactive
//! slot B through `zelqa_update` metadata and verifies both slot images.
#![no_std]
#![no_main]

extern crate alloc;

#[path = "../virtio-blk/ab.rs"]
mod ab;
#[path = "../virtio-blk/disk.rs"]
mod disk;

use alloc::vec;
use disk::{Ready, setup};
use zelqa_rt::{
    DevInfo, SYS_FS_LIST, SYS_FS_READPATH, SYS_FS_RENAME, SYS_FS_WRITEPATH, dev_list, dev_open,
    exit_now, say, syscall, write,
};
use zelqa_update::Version;
use zelqa_update::ab::{MAX_BOOT_TRIES, Slot, SlotState};

fn open_block_device() -> Result<Ready, &'static str> {
    let mut index = 0u64;
    loop {
        let mut info = DevInfo::default();
        let rc = dev_list(index, &mut info);
        if rc == zelqa_rt::ERR_NOT_FOUND {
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

fn fs_readpath(path: &str) -> Result<alloc::vec::Vec<u8>, u64> {
    let mut buf = vec![0u8; 4096];
    let rc = syscall(
        SYS_FS_READPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if rc >= u64::MAX - 64 {
        return Err(rc);
    }
    buf.truncate(rc as usize);
    Ok(buf)
}

fn fs_writepath(path: &str, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    )
}

fn fs_list(path: &str) -> Result<alloc::vec::Vec<u8>, u64> {
    let mut buf = vec![0u8; 4096];
    let rc = syscall(
        SYS_FS_LIST,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if rc >= u64::MAX - 64 {
        return Err(rc);
    }
    buf.truncate(rc as usize);
    Ok(buf)
}

fn fs_rename(old: &str, new: &str) -> u64 {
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

fn check_separate_userdata() -> Result<(), &'static str> {
    // The installer initialises and verifies the separate `/home` userdata
    // volume through syscalls; `/home` is not a directory in the root volume.
    fs_writepath("/home/install-marker.txt", b"userdata volume ready\n");
    if fs_readpath("/home/install-marker.txt").map_err(|_| "userdata marker read failed")?
        != b"userdata volume ready\n"
    {
        return Err("userdata volume did not read back");
    }
    let root = fs_list("/").map_err(|_| "could not list root volume")?;
    if root_has_home(&root) {
        return Err("/home is a directory in the root volume");
    }
    if fs_rename("/home/install-marker.txt", "/moved.txt") != u64::MAX - 2 {
        return Err("cross-volume rename was not denied");
    }
    let home = fs_list("/home").map_err(|_| "could not list userdata volume")?;
    if !home
        .split(|b| *b == b'\n')
        .any(|line| line == b"install-marker.txt")
    {
        return Err("userdata volume does not contain the installer marker");
    }
    let denied = fs_writepath("/system/evil.txt", b"x");
    if denied != u64::MAX - 2 {
        return Err("writing to /system was not denied");
    }
    say("install-userdata-ok\n");
    Ok(())
}

fn run() -> Result<(), &'static str> {
    let mut ready = open_block_device()?;
    let v1 = Version {
        major: 1,
        minor: 0,
        patch: 0,
    };
    let image1 = ab::sample_image(v1, 0x1001)?;
    let meta = ab::install_first(&mut ready, v1, 0x1001, &image1)?;
    let b = meta.slot(Slot::B);
    if meta.active() != Slot::A
        || meta.slot(Slot::A).state() != SlotState::Good
        || meta.slot(Slot::A).version() != v1
        || b.state() != SlotState::Empty
        || meta.recovery()
    {
        return Err("first install metadata is wrong");
    }
    say("install-format-ok\n");

    let loaded = ab::load_meta(&mut ready)?;
    if loaded.generation() != meta.generation() || loaded.active() != Slot::A {
        return Err("formatted metadata did not read back");
    }
    if ab::verify_slot(&mut ready, &loaded, Slot::A)? != v1 {
        return Err("installed slot A image did not verify");
    }
    say("install-first-ok\n");

    let v2 = Version {
        major: 2,
        minor: 0,
        patch: 0,
    };
    let image2 = ab::sample_image(v2, 0x1002)?;
    let target = ab::install_update(&mut ready, v2, 0x1002, &image2)?;
    if target != Slot::B {
        return Err("update did not target the inactive slot B");
    }
    let loaded = ab::load_meta(&mut ready)?;
    let pending = loaded.slot(Slot::B);
    let old = loaded.slot(Slot::A);
    if loaded.active() != Slot::B
        || pending.state() != SlotState::Pending
        || pending.version() != v2
        || pending.tries_left() != MAX_BOOT_TRIES
        || old.state() != SlotState::Good
        || old.version() != v1
        || loaded.recovery()
    {
        return Err("update metadata is wrong");
    }
    if ab::verify_slot(&mut ready, &loaded, Slot::B)? != v2 {
        return Err("updated slot B image did not verify");
    }
    if ab::verify_slot(&mut ready, &loaded, Slot::A)? != v1 {
        return Err("old slot A image did not verify after update");
    }
    say("install-update-ok\n");
    check_separate_userdata()?;
    say("install-ok\n");
    Ok(())
}

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"install-bad: ";
    buf[..prefix.len()].copy_from_slice(prefix);
    let bytes = why.as_bytes();
    let n = bytes.len().min(buf.len() - prefix.len() - 1);
    buf[prefix.len()..prefix.len() + n].copy_from_slice(&bytes[..n]);
    buf[prefix.len() + n] = b'\n';
    let _ = write(&buf[..prefix.len() + n + 1]);
    exit_now(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    match run() {
        Ok(()) => 0,
        Err(why) => report_bad(why),
    }
}
