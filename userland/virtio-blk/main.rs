// SPDX-License-Identifier: Apache-2.0
//! Virtio-blk driver (M7 T6/T7).
//!
//! A user-space driver: it finds a small virtio-blk PCI function through the
//! kernel device list, opens it, maps its virtio BARs, negotiates modern
//! features, writes and reads a sector through a split virtqueue DMA ring and
//! verifies the bytes. On the first attempt it then exits with status 3 so
//! Hearth restarts it (restart test); the restarted instance repeats the I/O
//! and reports `driver-restart-ok`.
#![no_std]
#![no_main]

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use zelqa_virtio::{Buffer, FEATURE_VERSION_1, SplitQueue, negotiate_features};

const CAP_VENDOR: u8 = 0x09;
const CFG_COMMON: u8 = 1;
const CFG_NOTIFY: u8 = 2;
const CFG_DEVICE: u8 = 4;
const SECTOR: usize = 512;
const TEST_MAX_SECTORS: u64 = 4096;

#[derive(Clone, Copy)]
struct Cap {
    bar: u8,
    offset: u64,
    length: u64,
    multiplier: u32,
}

const NONE_CAP: Cap = Cap {
    bar: 0,
    offset: 0,
    length: 0,
    multiplier: 0,
};

fn rd8(a: u64) -> u8 {
    // SAFETY: `a` is inside a mapped device BAR window.
    unsafe { read_volatile(a as *const u8) }
}

fn rd16(a: u64) -> u16 {
    // SAFETY: same as `rd8`; register is 16-bit aligned.
    unsafe { read_volatile(a as *const u16) }
}

fn rd32(a: u64) -> u32 {
    // SAFETY: same as `rd8`; register is 32-bit aligned.
    unsafe { read_volatile(a as *const u32) }
}

fn rd64(a: u64) -> u64 {
    // SAFETY: same as `rd8`; two 32-bit reads because the cap is 64-bit.
    u64::from(rd32(a)) | (u64::from(rd32(a + 4)) << 32)
}

fn wr8(a: u64, v: u8) {
    // SAFETY: same as `rd8`.
    unsafe { write_volatile(a as *mut u8, v) }
}

fn wr16(a: u64, v: u16) {
    // SAFETY: same as `rd16`.
    unsafe { write_volatile(a as *mut u16, v) }
}

fn wr32(a: u64, v: u32) {
    // SAFETY: same as `rd32`.
    unsafe { write_volatile(a as *mut u32, v) }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn parse_caps(cfg: &[u8; 256]) -> Result<(Cap, Cap, Cap), &'static str> {
    if cfg[6] & 0x10 == 0 {
        return Err("no PCI capability list");
    }
    let mut common = NONE_CAP;
    let mut notify = NONE_CAP;
    let mut device = NONE_CAP;
    let mut ptr = usize::from(cfg[0x34]);
    let mut seen = 0usize;
    while ptr != 0 {
        if ptr < 0x40 || ptr + 16 > cfg.len() || seen > 48 {
            return Err("broken capability list");
        }
        seen += 1;
        let id = cfg[ptr];
        let next = usize::from(cfg[ptr + 1]);
        let len = usize::from(cfg[ptr + 2]);
        if id == CAP_VENDOR && len >= 16 {
            let kind = cfg[ptr + 3];
            let bar = cfg[ptr + 4];
            if bar >= 6 {
                return Err("virtio capability names a bad BAR");
            }
            let offset = u64::from(u32_at(cfg, ptr + 8));
            let length = u64::from(u32_at(cfg, ptr + 12));
            let multiplier = if kind == CFG_NOTIFY && len >= 20 && ptr + 20 <= cfg.len() {
                u32_at(cfg, ptr + 16)
            } else {
                0
            };
            let cap = Cap {
                bar,
                offset,
                length,
                multiplier,
            };
            match kind {
                CFG_COMMON => common = cap,
                CFG_NOTIFY => notify = cap,
                CFG_DEVICE => device = cap,
                _ => {}
            }
        }
        ptr = next;
    }
    if common.length == 0 || notify.length == 0 || device.length == 0 {
        return Err("missing virtio PCI capability");
    }
    Ok((common, notify, device))
}

/// Maps BAR `bar` once and returns its user address, or 0 on failure.
fn bar_map(handle: u64, bars: &mut [u64; 6], bar: u8) -> u64 {
    let b = usize::from(bar);
    if bars[b] == 0 {
        let va = zelqa_rt::dev_mmio(handle, u64::from(bar));
        if va >= u64::MAX - 64 {
            return 0;
        }
        bars[b] = va;
    }
    bars[b]
}

struct Device {
    handle: u64,
    bars: [u64; 6],
    common: u64,
    notify: u64,
    device: u64,
    multiplier: u64,
}

impl Device {
    fn map(&mut self, cap: Cap) -> Result<u64, &'static str> {
        let base = bar_map(self.handle, &mut self.bars, cap.bar);
        if base == 0 {
            return Err("could not map a virtio BAR");
        }
        Ok(base + cap.offset)
    }
}

fn copy_out(va: u64, bytes: &[u8]) {
    // SAFETY: `va` points into a DMA page mapped into this Task.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), va as *mut u8, bytes.len()) };
}

fn copy_in(va: u64, out: &mut [u8]) {
    // SAFETY: same as `copy_out`.
    unsafe { core::ptr::copy_nonoverlapping(va as *const u8, out.as_mut_ptr(), out.len()) };
}

fn request(
    queue: &mut SplitQueue<'_>,
    notify: u64,
    dma_va: u64,
    dma_pa: u64,
    write: bool,
    sector: u64,
    data: &mut [u8; SECTOR],
) -> Result<(), &'static str> {
    let mut header = [0u8; 16];
    header[0..4].copy_from_slice(&(if write { 1u32 } else { 0u32 }).to_le_bytes());
    header[8..16].copy_from_slice(&sector.to_le_bytes());
    copy_out(dma_va, &header);
    if write {
        copy_out(dma_va + 512, data);
    }
    // SAFETY: status byte lives in the DMA page mapped into this Task.
    unsafe { write_volatile((dma_va + 1024) as *mut u8, 0xff) };
    fence(Ordering::SeqCst);
    let head = if write {
        queue.submit(&[
            Buffer::device_reads(dma_pa, 16),
            Buffer::device_reads(dma_pa + 512, SECTOR as u32),
            Buffer::device_writes(dma_pa + 1024, 1),
        ])
    } else {
        queue.submit(&[
            Buffer::device_reads(dma_pa, 16),
            Buffer::device_writes(dma_pa + 512, SECTOR as u32),
            Buffer::device_writes(dma_pa + 1024, 1),
        ])
    };
    let _head = head.map_err(|_| "virtqueue submit failed")?;
    fence(Ordering::SeqCst);
    // SAFETY: the notify register is in the mapped notify BAR window.
    unsafe { write_volatile(notify as *mut u16, 0u16) };
    let mut spins = 0u64;
    loop {
        match queue.poll_used() {
            Ok(Some(_used)) => break,
            Ok(None) => {
                spins += 1;
                if spins % 1024 == 0 {
                    zelqa_rt::yield_now();
                }
                if spins > 200_000_000 {
                    return Err("virtio-blk request timed out");
                }
            }
            Err(_) => return Err("virtqueue used ring was corrupt"),
        }
    }
    fence(Ordering::SeqCst);
    // SAFETY: status byte lives in the DMA page.
    let status = unsafe { read_volatile((dma_va + 1024) as *const u8) };
    if status != 0 {
        return Err("virtio-blk returned a device error");
    }
    if !write {
        copy_in(dma_va + 512, data);
    }
    Ok(())
}

struct Ready {
    queue: SplitQueue<'static>,
    notify: u64,
    dma_va: u64,
    dma_pa: u64,
}

fn setup(handle: u64, _attempt: u64) -> Result<Option<Ready>, &'static str> {
    let mut cfg = [0u8; 256];
    let rc = zelqa_rt::dev_config(handle, 0, &mut cfg);
    if rc != cfg.len() as u64 {
        return Err("could not read the PCI config space");
    }
    let (common_cap, notify_cap, device_cap) = parse_caps(&cfg)?;
    let mut dev = Device {
        handle,
        bars: [0; 6],
        common: 0,
        notify: 0,
        device: 0,
        multiplier: u64::from(notify_cap.multiplier),
    };
    dev.common = dev.map(common_cap)?;
    dev.notify = dev.map(notify_cap)?;
    dev.device = dev.map(device_cap)?;
    let capacity = rd64(dev.device);
    if capacity == 0 || capacity > TEST_MAX_SECTORS {
        // Not the small test disk (the ESP disk is much larger): reset and skip.
        wr8(dev.common + 0x14, 0);
        return Ok(None);
    }
    let status = dev.common + 0x14;
    wr8(status, 0);
    wr8(status, zelqa_virtio::STATUS_ACKNOWLEDGE);
    wr8(
        status,
        zelqa_virtio::STATUS_ACKNOWLEDGE | zelqa_virtio::STATUS_DRIVER,
    );
    wr32(dev.common, 0);
    let f0 = rd32(dev.common + 0x04);
    wr32(dev.common, 1);
    let f1 = rd32(dev.common + 0x04);
    let device_features = u64::from(f0) | (u64::from(f1) << 32);
    let features = negotiate_features(device_features, FEATURE_VERSION_1, FEATURE_VERSION_1)
        .map_err(|_| "virtio feature negotiation failed")?;
    wr32(dev.common + 0x08, 0);
    wr32(dev.common + 0x0c, features as u32);
    wr32(dev.common + 0x08, 1);
    wr32(dev.common + 0x0c, (features >> 32) as u32);
    wr8(
        status,
        zelqa_virtio::STATUS_ACKNOWLEDGE
            | zelqa_virtio::STATUS_DRIVER
            | zelqa_virtio::STATUS_FEATURES_OK,
    );
    if rd8(status) & zelqa_virtio::STATUS_FEATURES_OK == 0 {
        return Err("the device refused FEATURES_OK");
    }
    // Queue 0 inside one contiguous DMA allocation.
    wr16(dev.common + 0x16, 0);
    let qmax = rd16(dev.common + 0x18);
    if qmax == 0 {
        return Err("queue 0 is not available");
    }
    let size = if qmax >= 8 { 8 } else { qmax };
    let layout = zelqa_virtio::QueueLayout::new(size).map_err(|_| "bad queue size")?;
    let pages = (layout.total_size as u64).div_ceil(4096);
    let mut qpa = 0u64;
    let qva = zelqa_rt::dma_alloc(pages, &mut qpa);
    if qva >= u64::MAX - 64 {
        return Err("queue DMA allocation failed");
    }
    if qva & 0xfff != 0 || qpa & 0xfff != 0 {
        return Err("DMA is not page aligned");
    }
    // SAFETY: the DMA region is mapped into this Task and owned by this driver.
    let slice = unsafe { core::slice::from_raw_parts_mut(qva as *mut u8, (pages * 4096) as usize) };
    let queue = SplitQueue::new(size, slice).map_err(|_| "could not create the split queue")?;
    wr16(dev.common + 0x18, size);
    wr32(dev.common + 0x20, (qpa + layout.desc_offset as u64) as u32);
    wr32(dev.common + 0x24, ((qpa + layout.desc_offset as u64) >> 32) as u32);
    wr32(dev.common + 0x28, (qpa + layout.avail_offset as u64) as u32);
    wr32(dev.common + 0x2c, ((qpa + layout.avail_offset as u64) >> 32) as u32);
    wr32(dev.common + 0x30, (qpa + layout.used_offset as u64) as u32);
    wr32(dev.common + 0x34, ((qpa + layout.used_offset as u64) >> 32) as u32);
    let notify_off = u64::from(rd16(dev.common + 0x1e));
    wr16(dev.common + 0x1c, 1);
    wr8(
        status,
        zelqa_virtio::STATUS_ACKNOWLEDGE
            | zelqa_virtio::STATUS_DRIVER
            | zelqa_virtio::STATUS_FEATURES_OK
            | zelqa_virtio::STATUS_DRIVER_OK,
    );
    let notify = dev.notify + notify_off * dev.multiplier;
    let mut rpa = 0u64;
    let rva = zelqa_rt::dma_alloc(1, &mut rpa);
    if rva >= u64::MAX - 64 {
        return Err("request DMA allocation failed");
    }
    Ok(Some(Ready {
        queue,
        notify,
        dma_va: rva,
        dma_pa: rpa,
    }))
}

fn run_test(attempt: u64) -> Result<bool, &'static str> {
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
        match setup(handle, attempt) {
            Ok(Some(mut ready)) => {
                let mut pattern = [0u8; SECTOR];
                let tag = (attempt as u8).wrapping_mul(37).wrapping_add(0x41);
                for (i, byte) in pattern.iter_mut().enumerate() {
                    *byte = tag.wrapping_add(i as u8);
                }
                let sector = 1u64;
                request(
                    &mut ready.queue,
                    ready.notify,
                    ready.dma_va,
                    ready.dma_pa,
                    true,
                    sector,
                    &mut pattern,
                )?;
                let mut got = [0u8; SECTOR];
                request(
                    &mut ready.queue,
                    ready.notify,
                    ready.dma_va,
                    ready.dma_pa,
                    false,
                    sector,
                    &mut got,
                )?;
                if got != pattern {
                    return Err("the sector read back did not match what was written");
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

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let attempt = a0;
    match run_test(attempt) {
        Ok(true) => {
            if attempt == 0 {
                zelqa_rt::say("driver-block-ok\n");
                // Planned failure after verified I/O: Hearth must restart us (T7).
                zelqa_rt::exit_now(3);
            } else {
                zelqa_rt::say("driver-restart-ok\n");
                loop {
                    zelqa_rt::yield_now();
                }
            }
        }
        Ok(false) => {
            // No small test disk on this machine: stay alive and idle.
            loop {
                zelqa_rt::yield_now();
            }
        }
        Err(why) => {
            // One write so the kernel logs the whole reason before it sees the marker.
            let mut buf = [0u8; 160];
            let prefix = b"driver-bad: ";
            buf[..prefix.len()].copy_from_slice(prefix);
            let bytes = why.as_bytes();
            let n = bytes.len().min(buf.len() - prefix.len() - 1);
            buf[prefix.len()..prefix.len() + n].copy_from_slice(&bytes[..n]);
            buf[prefix.len() + n] = b'\n';
            let _ = zelqa_rt::write(&buf[..prefix.len() + n + 1]);
            zelqa_rt::exit_now(1);
        }
    }
}
