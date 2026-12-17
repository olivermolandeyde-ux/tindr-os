// SPDX-License-Identifier: Apache-2.0
//! Virtio-net driver (M7 T8).
//!
//! The driver opens the virtio-net PCI function, reads its MAC from the device
//! configuration, sets up the receive and transmit queues, sends an ARP request
//! for the QEMU user-network gateway and verifies the ARP reply it receives.
#![no_std]
#![no_main]

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};
use zelqa_virtio::{Buffer, FEATURE_VERSION_1, SplitQueue, negotiate_features};

const CAP_VENDOR: u8 = 0x09;
const CFG_COMMON: u8 = 1;
const CFG_NOTIFY: u8 = 2;
const CFG_DEVICE: u8 = 4;
const NET_FEATURE_MAC: u64 = 1 << 5;
const RX_BUFFER: u32 = 2048;
const FRAME_AT: usize = 12;
const TX_FRAME: usize = 14 + 28;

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

struct Queue {
    split: SplitQueue<'static>,
    notify: u64,
}

/// Sets up one virtqueue: selects it, allocates a DMA ring in one page, writes
/// its addresses and enables it. `dev.common` must point at the common config.
fn setup_queue(dev: &mut Device, index: u16) -> Result<Queue, &'static str> {
    wr16(dev.common + 0x16, index);
    let qmax = rd16(dev.common + 0x18);
    if qmax == 0 {
        return Err("virtio-net queue is not available");
    }
    let size = if qmax >= 8 { 8 } else { qmax };
    let layout = zelqa_virtio::QueueLayout::new(size).map_err(|_| "bad queue size")?;
    let pages = (layout.total_size as u64).div_ceil(4096);
    let mut pa = 0u64;
    let va = zelqa_rt::dma_alloc(pages, &mut pa);
    if va >= u64::MAX - 64 {
        return Err("queue DMA allocation failed");
    }
    if va & 0xfff != 0 || pa & 0xfff != 0 {
        return Err("DMA is not page aligned");
    }
    // SAFETY: the DMA region is mapped into this Task and owned by the driver.
    let slice = unsafe { core::slice::from_raw_parts_mut(va as *mut u8, (pages * 4096) as usize) };
    let split = SplitQueue::new(size, slice).map_err(|_| "could not create the split queue")?;
    wr16(dev.common + 0x18, size);
    wr32(dev.common + 0x20, (pa + layout.desc_offset as u64) as u32);
    wr32(dev.common + 0x24, ((pa + layout.desc_offset as u64) >> 32) as u32);
    wr32(dev.common + 0x28, (pa + layout.avail_offset as u64) as u32);
    wr32(dev.common + 0x2c, ((pa + layout.avail_offset as u64) >> 32) as u32);
    wr32(dev.common + 0x30, (pa + layout.used_offset as u64) as u32);
    wr32(dev.common + 0x34, ((pa + layout.used_offset as u64) >> 32) as u32);
    let notify_off = u64::from(rd16(dev.common + 0x1e));
    wr16(dev.common + 0x1c, 1);
    let notify = dev.notify + notify_off * dev.multiplier;
    Ok(Queue { split, notify })
}

fn wait_used(queue: &mut SplitQueue<'_>) -> Result<zelqa_virtio::Used, &'static str> {
    let mut spins = 0u64;
    loop {
        match queue.poll_used() {
            Ok(Some(used)) => return Ok(used),
            Ok(None) => {
                spins += 1;
                if spins % 4096 == 0 {
                    zelqa_rt::yield_now();
                }
                if spins > 20_000_000 {
                    return Err("virtio-net request timed out");
                }
            }
            Err(_) => return Err("virtqueue used ring was corrupt"),
        }
    }
}

fn read_mac(dev_cfg: u64) -> [u8; 6] {
    let mut mac = [0u8; 6];
    for (i, byte) in mac.iter_mut().enumerate() {
        *byte = rd8(dev_cfg + i as u64);
    }
    mac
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
        device: 0,
        multiplier: u64::from(notify_cap.multiplier),
    };
    dev.common = dev.map(common_cap)?;
    dev.notify = dev.map(notify_cap)?;
    dev.device = dev.map(device_cap)?;
    let mac = read_mac(dev.device);
    if mac == [0u8; 6] {
        return Err("virtio-net has no MAC address");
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
    let wanted = if device_features & NET_FEATURE_MAC != 0 {
        FEATURE_VERSION_1 | NET_FEATURE_MAC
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
    let num_queues = rd16(dev.common + 0x12);
    if num_queues < 2 {
        return Err("virtio-net needs a receive and a transmit queue");
    }
    let mut rx = setup_queue(&mut dev, 0)?;
    let mut tx = setup_queue(&mut dev, 1)?;
    wr8(
        status,
        zelqa_virtio::STATUS_ACKNOWLEDGE
            | zelqa_virtio::STATUS_DRIVER
            | zelqa_virtio::STATUS_FEATURES_OK
            | zelqa_virtio::STATUS_DRIVER_OK,
    );

    let mut rx_pa = 0u64;
    let rx_va = zelqa_rt::dma_alloc(1, &mut rx_pa);
    let mut tx_pa = 0u64;
    let tx_va = zelqa_rt::dma_alloc(1, &mut tx_pa);
    if rx_va >= u64::MAX - 64 || tx_va >= u64::MAX - 64 {
        return Err("network buffer DMA allocation failed");
    }
    if rx_pa & 0xfff != 0 || tx_pa & 0xfff != 0 {
        return Err("DMA is not page aligned");
    }
    // Post the receive buffer before sending anything.
    rx.split
        .submit(&[Buffer::device_writes(rx_pa, RX_BUFFER)])
        .map_err(|_| "could not post the receive buffer")?;

    let frame = [
        // Ethernet header: broadcast destination, our MAC, ARP ethertype.
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], 0x08,
        0x06, // ARP: Ethernet/IPv4 request.
        0x00, 0x01, 0x08, 0x00, 0x06, 0x04, 0x00, 0x01, // Sender hardware address.
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], // Sender protocol address 10.0.2.15.
        10, 0, 2, 15, // Target hardware address (unknown).
        0, 0, 0, 0, 0, 0, // Target protocol address 10.0.2.2 (the QEMU user network gateway).
        10, 0, 2, 2,
    ];
    debug_assert_eq!(frame.len(), TX_FRAME);
    // SAFETY: the transmit DMA page is mapped into this Task and writable.
    unsafe {
        for i in 0..FRAME_AT {
            write_volatile((tx_va as *mut u8).add(i), 0);
        }
        core::ptr::copy_nonoverlapping(frame.as_ptr(), (tx_va as *mut u8).add(FRAME_AT), frame.len());
    }
    fence(Ordering::SeqCst);
    tx.split
        .submit(&[Buffer::device_reads(tx_pa, (FRAME_AT + frame.len()) as u32)])
        .map_err(|_| "could not submit the ARP request")?;
    fence(Ordering::SeqCst);
    // SAFETY: the notify register is in the mapped notify BAR window.
    unsafe { write_volatile(tx.notify as *mut u16, 1u16) };
    wait_used(&mut tx.split)?;
    let used = wait_used(&mut rx.split)?;
    if used.written < (FRAME_AT + TX_FRAME) as u32 {
        return Err("virtio-net reply was too short");
    }
    // SAFETY: the receive buffer is mapped into this Task and written by the device.
    let at = |off: usize| -> u8 { unsafe { read_volatile((rx_va as *const u8).add(off)) } };
    let mut ethertype = [0u8; 2];
    for (i, b) in ethertype.iter_mut().enumerate() {
        *b = at(FRAME_AT + 12 + i);
    }
    if ethertype != [0x08, 0x06] || at(FRAME_AT + 14 + 6) != 0 || at(FRAME_AT + 14 + 7) != 2 {
        return Err("the reply was not an ARP answer");
    }
    let mut sender_ip = [0u8; 4];
    for (i, b) in sender_ip.iter_mut().enumerate() {
        *b = at(FRAME_AT + 14 + 14 + i);
    }
    if sender_ip != [10, 0, 2, 2] {
        return Err("the ARP reply came from the wrong address");
    }
    let mut target_mac = [0u8; 6];
    for (i, b) in target_mac.iter_mut().enumerate() {
        *b = at(FRAME_AT + 14 + 18 + i);
    }
    if target_mac != mac {
        return Err("the ARP reply was not addressed to our MAC");
    }
    let mut target_ip = [0u8; 4];
    for (i, b) in target_ip.iter_mut().enumerate() {
        *b = at(FRAME_AT + 14 + 24 + i);
    }
    if target_ip != [10, 0, 2, 15] {
        return Err("the ARP reply was for another address");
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
        if info.vendor != 0x1af4 || (info.device != 0x1000 && info.device != 0x1041) {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        match run_driver(handle) {
            Ok(()) => {
                zelqa_rt::say("driver-net-ok\n");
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
