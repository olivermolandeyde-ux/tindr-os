// SPDX-License-Identifier: Apache-2.0
//! Virtio-blk driver (M7 T6/T7).
//!
//! Uses the shared `zelqa_virtio_pci` framework. On the first attempt it
//! writes and verifies sector 1, reports `driver-block-ok`, submits one more
//! request and then takes a real page fault in flight so the kernel kills it
//! mid-I/O and Hearth restarts it. The restarted instance verifies the disk
//! again and reports `driver-restart-ok`.
#![no_std]
#![no_main]

extern crate alloc;

use core::ptr::write_volatile;
use core::sync::atomic::{Ordering, fence};
use zelqa_fs::{BLOCK_SIZE, BlockDevice, FileSystem, Vfs};
use zelqa_virtio::Buffer;
use zelqa_virtio_pci::{VirtioPci, copy_in, copy_out, rd64, wr8};

const SECTOR: usize = 512;
const FIXED_FEATURES: u64 = zelqa_virtio::FEATURE_VERSION_1;

struct Ready {
    dev: VirtioPci,
    queue: zelqa_virtio_pci::Queue,
    gate: Option<u64>,
    dma_va: u64,
    dma_pa: u64,
    /// Last sector of the disk: untouched by the boot filesystem.
    sector: u64,
}

fn request(
    ready: &mut Ready,
    write: bool,
    sector: u64,
    data: &mut [u8; SECTOR],
    wait: bool,
) -> Result<(), &'static str> {
    let mut header = [0u8; 16];
    header[0..4].copy_from_slice(&(if write { 1u32 } else { 0u32 }).to_le_bytes());
    header[8..16].copy_from_slice(&sector.to_le_bytes());
    copy_out(ready.dma_va, &header);
    if write {
        copy_out(ready.dma_va + 512, data);
    }
    // SAFETY: the status byte lives in the DMA page mapped into this Task.
    unsafe { write_volatile((ready.dma_va + 1024) as *mut u8, 0xff) };
    fence(Ordering::SeqCst);
    let buffers = zelqa_virtio::blk_request_buffers(ready.dma_pa, write);
    ready
        .queue
        .queue
        .submit(&buffers)
        .map_err(|_| "virtqueue submit failed")?;
    ready.dev.notify_queue(0, &ready.queue);
    if !wait {
        return Ok(());
    }
    ready
        .dev
        .wait_used(&mut ready.queue, ready.gate, 200_000_000)?;
    // SAFETY: the status byte lives in the DMA page.
    let status = unsafe { core::ptr::read_volatile((ready.dma_va + 1024) as *const u8) };
    if status != 0 {
        return Err("virtio-blk returned a device error");
    }
    if !write {
        copy_in(ready.dma_va + 512, data);
    }
    Ok(())
}

fn setup(handle: u64) -> Result<Option<Ready>, &'static str> {
    let mut dev = VirtioPci::open(handle)?;
    let capacity = rd64(dev.device());
    if capacity < 2 {
        wr8(dev.common() + 0x14, 0);
        return Ok(None);
    }
    dev.begin()?;
    dev.negotiate(FIXED_FEATURES)?;
    let queue = dev.setup_queue(0, 8)?;
    dev.driver_ok()?;
    let gate = dev.irq_gate();
    let (dma_va, dma_pa) = zelqa_virtio_pci::alloc_dma(2)?;
    Ok(Some(Ready {
        dev,
        queue,
        gate,
        dma_va,
        dma_pa,
        sector: capacity - 1,
    }))
}

/// One 4096-byte virtio-blk request in a single descriptor chain: header at
/// offset 0, data at 512..4608, status at 4608 (two DMA pages).
fn block_request(
    ready: &mut Ready,
    block: u64,
    write: bool,
    data: &mut [u8; BLOCK_SIZE],
) -> Result<(), &'static str> {
    let mut header = [0u8; 16];
    header[0..4].copy_from_slice(&(if write { 1u32 } else { 0u32 }).to_le_bytes());
    header[8..16].copy_from_slice(&(block * (BLOCK_SIZE / SECTOR) as u64).to_le_bytes());
    copy_out(ready.dma_va, &header);
    if write {
        copy_out(ready.dma_va + 512, data);
    }
    // SAFETY: status byte lives in the second mapped DMA page.
    unsafe { write_volatile((ready.dma_va + 4608) as *mut u8, 0xff) };
    fence(Ordering::SeqCst);
    let buffers = [
        Buffer {
            addr: ready.dma_pa,
            len: 16,
            writable: false,
        },
        Buffer {
            addr: ready.dma_pa + 512,
            len: BLOCK_SIZE as u32,
            writable: !write,
        },
        Buffer {
            addr: ready.dma_pa + 4608,
            len: 1,
            writable: true,
        },
    ];
    ready
        .queue
        .queue
        .submit(&buffers)
        .map_err(|_| "virtqueue submit failed")?;
    ready.dev.notify_queue(0, &ready.queue);
    ready
        .dev
        .wait_used(&mut ready.queue, ready.gate, 200_000_000)?;
    // SAFETY: status byte lives in the mapped DMA page.
    let status = unsafe { core::ptr::read_volatile((ready.dma_va + 4608) as *const u8) };
    if status != 0 {
        return Err("virtio-blk returned a device error");
    }
    if !write {
        copy_in(ready.dma_va + 512, data);
    }
    Ok(())
}

struct Disk<'a> {
    ready: &'a mut Ready,
}

impl BlockDevice for Disk<'_> {
    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), zelqa_fs::Error> {
        block_request(self.ready, block, false, out).map_err(|_| zelqa_fs::Error::Io)
    }
    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), zelqa_fs::Error> {
        let mut copy = *data;
        block_request(self.ready, block, true, &mut copy).map_err(|_| zelqa_fs::Error::Io)
    }
    fn flush(&mut self) -> Result<(), zelqa_fs::Error> {
        Ok(())
    }
}

/// Format the test disk as ZelqaFS and prove COW files, UTF-8, snapshot and
/// rollback on the real virtio-blk device.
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
    vfs.rename("/docs/hilsen.txt", "/docs/hilsen2.txt").map_err(bad)?;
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

fn run_test(attempt: u64, fs_mode: bool) -> Result<bool, &'static str> {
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
    match run_test(attempt, fs_mode) {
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
