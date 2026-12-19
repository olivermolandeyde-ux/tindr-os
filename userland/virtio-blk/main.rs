// SPDX-License-Identifier: Apache-2.0
//! Virtio-blk driver (M7 T6/T7, extended for A/B disk checks in M15 T5).
//!
//! Uses the shared `zelqa_virtio_pci` framework. On the first attempt it
//! writes and verifies sector 1, reports `driver-block-ok`, submits one more
//! request and then takes a real page fault in flight so the kernel kills it
//! mid-I/O and Hearth restarts it. The restarted instance verifies the disk
//! again and reports `driver-restart-ok`. The low-level device code lives in
//! `disk.rs` and the `zelqa_update` A/B operations in `ab.rs`, shared with
//! `userland/installer`.
#![no_std]
#![no_main]

extern crate alloc;

mod ab;
mod disk;

use core::ptr::write_volatile;
use disk::{Disk, Ready, request, setup};
use zelqa_fs::{FileSystem, Vfs};

const SECTOR: usize = 512;

fn fs_smoke(ready: &mut Ready) -> Result<(), &'static str> {
    let bad = |_| "zelqa-fs operation failed";
    let fs = FileSystem::format(Disk { ready }).map_err(bad)?;
    let mut vfs = Vfs::new();
    vfs.mount("/", alloc::boxed::Box::new(fs)).map_err(bad)?;
    vfs.create_dir("/docs").map_err(bad)?;
    vfs.write_file("/docs/hilsen.txt", "Blåbærsyltetøy æøå".as_bytes())
        .map_err(bad)?;
    if vfs.read_file("/docs/hilsen.txt").map_err(bad)? != "Blåbærsyltetøy æøå".as_bytes() {
        return Err("ZelqaFS read did not match the written UTF-8 data");
    }
    vfs.rename("/docs/hilsen.txt", "/docs/hilsen2.txt")
        .map_err(bad)?;
    if vfs.read_file("/docs/hilsen.txt").is_ok() {
        return Err("ZelqaFS rename kept the old name");
    }
    vfs.snapshot("/").map_err(bad)?;
    vfs.write_file("/docs/hilsen2.txt", b"endret").map_err(bad)?;
    vfs.rollback("/").map_err(bad)?;
    if vfs.read_file("/docs/hilsen2.txt").map_err(bad)? != "Blåbærsyltetøy æøå".as_bytes() {
        return Err("ZelqaFS rollback did not restore the snapshot");
    }
    let entries = vfs.list("/docs").map_err(bad)?;
    if entries.len() != 1 || entries[0].name != "hilsen2.txt" {
        return Err("ZelqaFS directory listing is wrong");
    }
    vfs.remove("/docs/hilsen2.txt").map_err(bad)?;
    vfs.remove("/docs").map_err(bad)?;
    for i in 0..10_000u32 {
        let path = alloc::format!("/f-{}", i);
        vfs.write_file(&path, b"").map_err(bad)?;
    }
    if vfs.list("/").map_err(bad)?.len() != 10_000 {
        return Err("ZelqaFS did not keep all 10 000 files");
    }
    if !vfs.read_file("/f-9999").map_err(bad)?.is_empty() {
        return Err("ZelqaFS wrong content for a 10 000-file entry");
    }
    vfs.remove("/f-0").map_err(bad)?;
    if vfs.list("/").map_err(bad)?.len() != 9_999 {
        return Err("ZelqaFS remove failed among 10 000 files");
    }
    zelqa_fs::selftest_quick().map_err(|_| "zelqa-fs quick selftest failed")?;
    zelqa_rt::say("fs-ok\n");
    Ok(())
}

fn verify_disk(ready: &mut Ready, attempt: u64) -> Result<(), &'static str> {
    let mut pattern = [0u8; SECTOR];
    let tag = (attempt as u8).wrapping_mul(37).wrapping_add(0x41);
    for (i, byte) in pattern.iter_mut().enumerate() {
        *byte = tag.wrapping_add(i as u8);
    }
    let sector = ready.sector;
    request(ready, true, sector, &mut pattern, true)?;
    let mut got = [0u8; SECTOR];
    request(ready, false, sector, &mut got, true)?;
    if got != pattern {
        return Err("the sector read back did not match what was written");
    }
    Ok(())
}

fn run_test(attempt: u64, fs_mode: bool, ab_mode: bool) -> Result<bool, &'static str> {
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        let rc = zelqa_rt::dev_list(index, &mut info);
        if rc == zelqa_rt::ERR_NOT_FOUND {
            return Ok(false);
        }
        if rc != 0 {
            return Err("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || (info.device != 0x1001 && info.device != 0x1042) {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match setup(handle) {
            Ok(Some(mut ready)) => {
                if !ab_mode && !fs_mode && ab::load_meta(&mut ready).is_ok() {
                    return Ok(true);
                }
                if ab_mode {
                    if attempt == 0 {
                        ab::smoke(&mut ready)?;
                        zelqa_rt::say("driver-ab-ok\n");
                    }
                    return Ok(true);
                }
                if attempt == 0 && fs_mode {
                    fs_smoke(&mut ready)?;
                }
                verify_disk(&mut ready, attempt)?;
                if attempt == 0 {
                    zelqa_rt::say("driver-block-ok\n");
                    // Leave a second request in flight, then die for real: the
                    // kernel kills this Task on the page fault and Hearth gets
                    // a crash report while the device request was outstanding.
                    let mut extra = [0u8; SECTOR];
                    extra.fill(0x5a);
                    let sector = ready.sector;
                    request(&mut ready, true, sector, &mut extra, false)?;
                    // SAFETY: this address is deliberately unmapped in every
                    // Task address space, so the write raises a user page fault.
                    unsafe { write_volatile(0x40_00e0_0000u64 as *mut u64, 0) };
                }
                return Ok(true);
            }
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

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"driver-bad: ";
    buf[..prefix.len()].copy_from_slice(prefix);
    let bytes = why.as_bytes();
    let n = bytes.len().min(buf.len() - prefix.len() - 1);
    buf[prefix.len()..prefix.len() + n].copy_from_slice(&bytes[..n]);
    buf[prefix.len() + n] = b'\n';
    let _ = zelqa_rt::write(&buf[..prefix.len() + n + 1]);
    zelqa_rt::exit_now(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let attempt = a0 & 0xffff_ffff;
    let fs_mode = a0 >> 32 != 0;
    let ab_mode = (a0 >> 33) & 1 != 0;
    match run_test(attempt, fs_mode, ab_mode) {
        Ok(true) => {
            if attempt > 0 {
                zelqa_rt::say("driver-restart-ok\n");
            }
            loop {
                zelqa_rt::yield_now();
            }
        }
        Ok(false) => loop {
            zelqa_rt::yield_now();
        },
        Err(why) => report_bad(why),
    }
}
