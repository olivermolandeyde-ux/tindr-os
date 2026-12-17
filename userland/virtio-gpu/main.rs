// SPDX-License-Identifier: Apache-2.0
//! Virtio-gpu driver (M7 T9).
//!
//! The driver opens the virtio-gpu PCI function, questions the display
//! resolution (and EDID when the device offers it), creates a small 2D
//! resource, attaches a DMA backing and flushes it through the control queue.
#![no_std]
#![no_main]

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use zelqa_virtio::{Buffer, FEATURE_VERSION_1, SplitQueue, negotiate_features};

const CAP_VENDOR: u8 = 0x09;
const CFG_COMMON: u8 = 1;
const CFG_NOTIFY: u8 = 2;
const CFG_DEVICE: u8 = 4;
const GPU_FEATURE_EDID: u64 = 1 << 1;
const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;
const RESP_OK_EDID: u32 = 0x1104;
const REQ_AT: usize = 0;
const RESP_AT: u64 = 1024;
const RESP_LEN: usize = 2048;
const RESOURCE_ID: u32 = 1;
const WIDTH: u32 = 64;
const HEIGHT: u32 = 64;
const BPP: u32 = 4;
const BACKING_PAGES: u64 = 4;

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

struct Gpu {
    queue: SplitQueue<'static>,
    notify: u64,
    req_va: u64,
    req_pa: u64,
}

impl Gpu {
    /// Copies a command into the request slot, submits it with a response
    /// buffer, rings the control queue and returns the response type.
    fn command(&mut self, request: &[u8], resp_len: usize) -> Result<u32, &'static str> {
        if request.len() > RESP_AT as usize || resp_len > RESP_LEN {
            return Err("virtio-gpu request too large");
        }
        // SAFETY: the request DMA page is mapped into this Task and writable.
        unsafe {
            core::ptr::copy_nonoverlapping(
                request.as_ptr(),
                (self.req_va as *mut u8).add(REQ_AT),
                request.len(),
            );
            for i in 0..resp_len {
                write_volatile((self.req_va as *mut u8).add(RESP_AT as usize + i), 0);
            }
        }
        fence(Ordering::SeqCst);
        self.queue
            .submit(&[
                Buffer::device_reads(self.req_pa + REQ_AT as u64, request.len() as u32),
                Buffer::device_writes(self.req_pa + RESP_AT, resp_len as u32),
            ])
            .map_err(|_| "could not submit the virtio-gpu command")?;
        fence(Ordering::SeqCst);
        // SAFETY: the notify register is in the mapped notify BAR window.
        unsafe { write_volatile(self.notify as *mut u16, 0u16) };
        let mut spins = 0u64;
        loop {
            match self.queue.poll_used() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    spins += 1;
                    if spins % 4096 == 0 {
                        zelqa_rt::yield_now();
                    }
                    if spins > 20_000_000 {
                        return Err("virtio-gpu command timed out");
                    }
                }
                Err(_) => return Err("virtqueue used ring was corrupt"),
            }
        }
        fence(Ordering::SeqCst);
        // SAFETY: the response lives in the mapped request DMA page.
        let resp = unsafe {
            core::slice::from_raw_parts((self.req_va as *const u8).add(RESP_AT as usize), resp_len)
        };
        Ok(u32_at(resp, 0))
    }

    fn read_resp(&self, out: &mut [u8]) {
        // SAFETY: the response lives in the mapped request DMA page.
        unsafe {
            core::ptr::copy_nonoverlapping(
                (self.req_va as *const u8).add(RESP_AT as usize),
                out.as_mut_ptr(),
                out.len(),
            )
        };
    }
}

fn header(kind: u32) -> [u8; 24] {
    let mut h = [0u8; 24];
    h[0..4].copy_from_slice(&kind.to_le_bytes());
    h
}

fn run_driver(handle: u64) -> Result<(), &'static str> {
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
        multiplier: u64::from(notify_cap.multiplier),
    };
    dev.common = dev.map(common_cap)?;
    dev.notify = dev.map(notify_cap)?;
    let _ = dev.map(device_cap)?;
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
    let wanted = if device_features & GPU_FEATURE_EDID != 0 {
        FEATURE_VERSION_1 | GPU_FEATURE_EDID
    } else {
        FEATURE_VERSION_1
    };
    let features = negotiate_features(device_features, wanted, FEATURE_VERSION_1)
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
    wr16(dev.common + 0x16, 0);
    let qmax = rd16(dev.common + 0x18);
    if qmax == 0 {
        return Err("control queue is not available");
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
    // SAFETY: the DMA region is mapped into this Task and owned by the driver.
    let slice = unsafe { core::slice::from_raw_parts_mut(qva as *mut u8, (pages * 4096) as usize) };
    let queue = SplitQueue::new(size, slice).map_err(|_| "could not create the split queue")?;
    wr16(dev.common + 0x18, size);
    wr32(dev.common + 0x20, qpa as u32);
    wr32(dev.common + 0x24, (qpa >> 32) as u32);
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
    let mut rpa = 0u64;
    let rva = zelqa_rt::dma_alloc(1, &mut rpa);
    if rva >= u64::MAX - 64 {
        return Err("request DMA allocation failed");
    }
    let mut gpu = Gpu {
        queue,
        notify: dev.notify + notify_off * dev.multiplier,
        req_va: rva,
        req_pa: rpa,
    };

    let resp_type = gpu.command(&header(0x0100), 24 + 16 * 24)?;
    if resp_type != RESP_OK_DISPLAY_INFO {
        return Err("GET_DISPLAY_INFO failed");
    }
    let mut info = [0u8; 24 + 16 * 24];
    gpu.read_resp(&mut info);
    let mut found = false;
    for mode in 0..16usize {
        let at = 24 + mode * 24;
        let w = u32_at(&info, at + 8);
        let h = u32_at(&info, at + 12);
        let enabled = u32_at(&info, at + 16);
        if enabled != 0 && w > 0 && h > 0 {
            found = true;
        }
    }
    if !found {
        return Err("virtio-gpu reports no enabled display mode");
    }
    if features & GPU_FEATURE_EDID != 0 {
        let mut req = [0u8; 32];
        req[0..4].copy_from_slice(&0x010au32.to_le_bytes());
        let resp_type = gpu.command(&req, 24 + 8 + 1024)?;
        if resp_type != RESP_OK_EDID {
            return Err("GET_EDID failed");
        }
        let mut edid = [0u8; 24 + 8 + 1024];
        gpu.read_resp(&mut edid);
        let size = u32_at(&edid, 24);
        if size == 0 || size > 1024 || edid[32] != 0x00 {
            return Err("virtio-gpu returned a bad EDID");
        }
    }

    let mut create = [0u8; 40];
    create[0..4].copy_from_slice(&0x0101u32.to_le_bytes());
    create[24..28].copy_from_slice(&RESOURCE_ID.to_le_bytes());
    create[28..32].copy_from_slice(&1u32.to_le_bytes());
    create[32..36].copy_from_slice(&WIDTH.to_le_bytes());
    create[36..40].copy_from_slice(&HEIGHT.to_le_bytes());
    if gpu.command(&create, 24)? != RESP_OK_NODATA {
        return Err("RESOURCE_CREATE_2D failed");
    }
    let mut backing_pa = 0u64;
    let backing_va = zelqa_rt::dma_alloc(BACKING_PAGES, &mut backing_pa);
    if backing_va >= u64::MAX - 64 || backing_pa & 0xfff != 0 {
        return Err("backing DMA allocation failed");
    }
    let len = WIDTH * HEIGHT * BPP;
    let mut attach = [0u8; 48];
    attach[0..4].copy_from_slice(&0x0106u32.to_le_bytes());
    attach[24..28].copy_from_slice(&RESOURCE_ID.to_le_bytes());
    attach[28..32].copy_from_slice(&1u32.to_le_bytes());
    attach[32..40].copy_from_slice(&backing_pa.to_le_bytes());
    attach[40..44].copy_from_slice(&len.to_le_bytes());
    if gpu.command(&attach, 24)? != RESP_OK_NODATA {
        return Err("RESOURCE_ATTACH_BACKING failed");
    }
    let mut flush = [0u8; 48];
    flush[0..4].copy_from_slice(&0x0104u32.to_le_bytes());
    flush[32..36].copy_from_slice(&WIDTH.to_le_bytes());
    flush[36..40].copy_from_slice(&HEIGHT.to_le_bytes());
    flush[40..44].copy_from_slice(&RESOURCE_ID.to_le_bytes());
    if gpu.command(&flush, 24)? != RESP_OK_NODATA {
        return Err("RESOURCE_FLUSH failed");
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        let rc = zelqa_rt::dev_list(index, &mut info);
        if rc == zelqa_rt::ERR_NOT_FOUND {
            loop {
                zelqa_rt::yield_now();
            }
        }
        if rc != 0 {
            break;
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || info.device != 0x1050 {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match run_driver(handle) {
            Ok(()) => {
                zelqa_rt::say("driver-gpu-ok\n");
                loop {
                    zelqa_rt::yield_now();
                }
            }
            Err(why) => {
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
    zelqa_rt::exit_now(1)
}
