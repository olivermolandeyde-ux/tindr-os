// SPDX-License-Identifier: Apache-2.0
//! Virtio-input driver (M7 T10).
//!
//! The driver opens the virtio keyboard and mouse PCI functions, sets up one
//! event queue per device with eight 8-byte event buffers, announces that it is
//! ready and waits for a key event and a relative mouse movement.
#![no_std]
#![no_main]

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use zelqa_virtio::{Buffer, FEATURE_VERSION_1, SplitQueue, negotiate_features};

const CAP_VENDOR: u8 = 0x09;
const CFG_COMMON: u8 = 1;
const CFG_NOTIFY: u8 = 2;
const CFG_DEVICE: u8 = 4;
const EVENT_BYTES: u32 = 8;
const EVENT_BUFFERS: usize = 8;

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

struct Input {
    queue: SplitQueue<'static>,
    notify: u64,
    rx_va: u64,
    rx_pa: u64,
}

impl Input {
    fn poll_event(&mut self) -> Option<(u16, u16, u32)> {
        match self.queue.poll_used() {
            Ok(Some(used)) => {
                let offset = usize::from(used.id) * EVENT_BYTES as usize;
                if offset + EVENT_BYTES as usize > 4096 {
                    return None;
                }
                // SAFETY: the event buffer is mapped into this Task and written by the device.
                let p = (self.rx_va as *const u8).wrapping_add(offset);
                let mut raw = [0u8; EVENT_BYTES as usize];
                for (i, b) in raw.iter_mut().enumerate() {
                    *b = unsafe { read_volatile(p.add(i)) };
                }
                let kind = u16::from_le_bytes([raw[0], raw[1]]);
                let code = u16::from_le_bytes([raw[2], raw[3]]);
                let value = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
                Some((kind, code, value))
            }
            _ => None,
        }
    }
}

/// Queries the EV_BITS config for EV_REL: only the mouse has relative axes.
fn input_is_mouse(dev_cfg: u64) -> bool {
    wr8(dev_cfg, 0x11); // VIRTIO_INPUT_CFG_EV_BITS
    wr8(dev_cfg + 1, 2); // EV_REL
    let size = rd8(dev_cfg + 2);
    size > 0 && (rd8(dev_cfg + 8) & 0x03) != 0
}

fn setup_device(handle: u64) -> Result<(Input, bool), &'static str> {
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
    let dev_cfg = dev.map(device_cap)?;
    let mouse = input_is_mouse(dev_cfg);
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
    wr16(dev.common + 0x16, 0);
    let qmax = rd16(dev.common + 0x18);
    if qmax < EVENT_BUFFERS as u16 {
        return Err("virtio-input event queue is too small");
    }
    let size = EVENT_BUFFERS as u16;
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
    let mut queue = SplitQueue::new(size, slice).map_err(|_| "could not create the split queue")?;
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
    let mut rx_pa = 0u64;
    let rx_va = zelqa_rt::dma_alloc(1, &mut rx_pa);
    if rx_va >= u64::MAX - 64 || rx_pa & 0xfff != 0 {
        return Err("event buffer DMA allocation failed");
    }
    for i in 0..EVENT_BUFFERS {
        queue
            .submit(&[Buffer::device_writes(
                rx_pa + (i * EVENT_BYTES as usize) as u64,
                EVENT_BYTES,
            )])
            .map_err(|_| "could not post an event buffer")?;
    }
    fence(Ordering::SeqCst);
    Ok((
        Input {
            queue,
            notify: dev.notify + notify_off * dev.multiplier,
            rx_va,
            rx_pa,
        },
        mouse,
    ))
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let mut keyboard: Option<Input> = None;
    let mut mouse: Option<Input> = None;
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        let rc = zelqa_rt::dev_list(index, &mut info);
        if rc != 0 {
            break;
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || info.device != 0x1052 {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match setup_device(handle) {
            Ok((input, is_mouse)) => {
                if is_mouse && mouse.is_none() {
                    mouse = Some(input);
                } else if !is_mouse && keyboard.is_none() {
                    keyboard = Some(input);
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
    let (Some(mut keyboard), Some(mut mouse)) = (keyboard, mouse) else {
        loop {
            zelqa_rt::yield_now();
        }
    };
    // SAFETY: the notify registers are in mapped notify BAR windows.
    unsafe {
        write_volatile(keyboard.notify as *mut u16, 0u16);
        write_volatile(mouse.notify as *mut u16, 0u16);
    }
    let _ = (keyboard.rx_pa, mouse.rx_pa);
    zelqa_rt::say("driver-input-ready\n");
    let mut key_ok = false;
    let mut mouse_ok = false;
    loop {
        if let Some((kind, _code, value)) = keyboard.poll_event()
            && !key_ok
            && kind == 1
            && value == 1
        {
            key_ok = true;
        }
        if let Some((kind, _code, value)) = mouse.poll_event()
            && !mouse_ok
            && kind == 2
            && value != 0
        {
            mouse_ok = true;
        }
        if key_ok && mouse_ok {
            zelqa_rt::say("driver-input-ok\n");
            loop {
                zelqa_rt::yield_now();
            }
        }
        zelqa_rt::yield_now();
    }
}
