// SPDX-License-Identifier: Apache-2.0
//! Shared user-space virtio-pci driver framework (M7 T5).
//!
//! One crate owns the transport bring-up that every virtio driver needs: MMIO
//! accessors, PCI vendor-capability discovery through `zelqa_pci::Config`, BAR
//! mapping, modern feature negotiation, split virtqueue setup, DMA helpers,
//! IRQ gate binding and used-ring waiting.
#![no_std]

extern crate alloc;

use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{Ordering, fence};
use zelqa_pci::{Capability, Config};
use zelqa_virtio::{
    Buffer, FEATURE_VERSION_1, QueueLayout, SplitQueue, Status, Used, negotiate_features,
};

const CAP_VENDOR: u8 = 0x09;
pub const CFG_COMMON: u8 = 1;
pub const CFG_NOTIFY: u8 = 2;
pub const CFG_ISR: u8 = 3;
pub const CFG_DEVICE: u8 = 4;

pub fn rd8(a: u64) -> u8 {
    // SAFETY: `a` is inside a mapped device BAR window owned by this driver.
    unsafe { read_volatile(a as *const u8) }
}

pub fn rd16(a: u64) -> u16 {
    // SAFETY: same as `rd8`; the register is 16-bit aligned.
    unsafe { read_volatile(a as *const u16) }
}

pub fn rd32(a: u64) -> u32 {
    // SAFETY: same as `rd8`; the register is 32-bit aligned.
    unsafe { read_volatile(a as *const u32) }
}

pub fn rd64(a: u64) -> u64 {
    // SAFETY: same as `rd8`; two 32-bit reads make a 64-bit value.
    u64::from(rd32(a)) | (u64::from(rd32(a + 4)) << 32)
}

pub fn wr8(a: u64, v: u8) {
    // SAFETY: same as `rd8`.
    unsafe { write_volatile(a as *mut u8, v) }
}

pub fn wr16(a: u64, v: u16) {
    // SAFETY: same as `rd16`.
    unsafe { write_volatile(a as *mut u16, v) }
}

pub fn wr32(a: u64, v: u32) {
    // SAFETY: same as `rd32`.
    unsafe { write_volatile(a as *mut u32, v) }
}

/// One virtio vendor capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciCap {
    pub kind: u8,
    pub bar: u8,
    pub offset: u64,
    pub length: u64,
    pub multiplier: u32,
}

const NONE_CAP: PciCap = PciCap {
    kind: 0,
    bar: 0,
    offset: 0,
    length: 0,
    multiplier: 0,
};

/// Parsed set of virtio transport capabilities.
#[derive(Clone, Copy, Debug)]
pub struct Caps {
    pub common: PciCap,
    pub notify: PciCap,
    pub isr: Option<PciCap>,
    pub device: PciCap,
}

fn config_from_bytes(cfg: &[u8; 256]) -> Result<alloc::boxed::Box<Config>, &'static str> {
    // `Config` holds the full 4 KiB config space; keep it on the heap so a
    // driver's small user stack never has to hold it.
    let mut config = alloc::boxed::Box::new(Config::new());
    for i in 0..64u16 {
        let at = usize::from(i * 4);
        let word = u32::from_le_bytes([cfg[at], cfg[at + 1], cfg[at + 2], cfg[at + 3]]);
        config
            .write32(i * 4, word)
            .map_err(|_| "could not decode the PCI config space")?;
    }
    if config
        .header_type()
        .map_err(|_| "could not decode the PCI header type")?
        != 0
    {
        return Err("not a standard PCI endpoint");
    }
    Ok(config)
}

fn read_cap(config: &Config, cap: Capability) -> Result<PciCap, &'static str> {
    let base = u16::from(cap.offset);
    let word0 = config
        .read32(base)
        .map_err(|_| "broken virtio capability")?;
    let len = u32::from((word0 >> 16) & 0xff);
    let word1 = config
        .read32(base + 4)
        .map_err(|_| "broken virtio capability")?;
    let offset = config
        .read32(base + 8)
        .map_err(|_| "broken virtio capability")?;
    let length = config
        .read32(base + 12)
        .map_err(|_| "broken virtio capability")?;
    if len < 16 {
        return Err("virtio capability is too short");
    }
    let bar = (word1 & 0xff) as u8;
    if bar >= 6 {
        return Err("virtio capability names a bad BAR");
    }
    // The capability id byte is the low byte of word0; this branch only runs
    // for vendor capabilities, so word0's fourth byte is the config type.
    let cap_kind = ((word0 >> 24) & 0xff) as u8;
    let multiplier = if cap_kind == CFG_NOTIFY && len >= 20 {
        config
            .read32(base + 16)
            .map_err(|_| "broken notify capability")?
    } else {
        0
    };
    Ok(PciCap {
        kind: cap_kind,
        bar,
        offset: u64::from(offset),
        length: u64::from(length),
        multiplier,
    })
}

/// Parses the virtio vendor capabilities from a 256-byte PCI config snapshot.
pub fn parse_virtio_caps(cfg: &[u8; 256]) -> Result<Caps, &'static str> {
    let config = config_from_bytes(cfg)?;
    let mut common = NONE_CAP;
    let mut notify = NONE_CAP;
    let mut device = NONE_CAP;
    let mut isr = NONE_CAP;
    let caps = config
        .capabilities()
        .map_err(|_| "broken PCI capability list")?;
    let mut seen = 0usize;
    for cap in caps {
        let cap = cap.map_err(|_| "broken PCI capability list")?;
        if cap.id != CAP_VENDOR {
            continue;
        }
        seen += 1;
        if seen > 8 {
            return Err("too many virtio capabilities");
        }
        let decoded = read_cap(&config, cap)?;
        match decoded.kind {
            CFG_COMMON => common = decoded,
            CFG_NOTIFY => notify = decoded,
            CFG_ISR => isr = decoded,
            CFG_DEVICE => device = decoded,
            _ => {}
        }
    }
    if common.length == 0 || notify.length == 0 || device.length == 0 {
        return Err("missing a virtio PCI capability");
    }
    let isr = if isr.length == 0 { None } else { Some(isr) };
    Ok(Caps {
        common,
        notify,
        isr,
        device,
    })
}

/// A single configured virtqueue.
pub struct Queue {
    pub queue: SplitQueue<'static>,
    pub size: u16,
    pub notify: u64,
}

/// One opened virtio-pci function with mapped transport BARs.
pub struct VirtioPci {
    pub handle: u64,
    bars: [u64; 6],
    common: u64,
    notify: u64,
    device: u64,
    isr: Option<u64>,
    multiplier: u64,
    status: u8,
}

fn map_cap(handle: u64, bars: &mut [u64; 6], cap: PciCap) -> Result<u64, &'static str> {
    let b = usize::from(cap.bar);
    if bars[b] == 0 {
        let va = zelqa_rt::dev_mmio(handle, u64::from(cap.bar));
        if va >= u64::MAX - 64 {
            return Err("could not map a virtio BAR");
        }
        bars[b] = va;
    }
    Ok(bars[b] + cap.offset)
}

impl VirtioPci {
    /// Reads the config space, parses the capabilities and maps each needed BAR.
    pub fn open(handle: u64) -> Result<Self, &'static str> {
        let mut cfg = [0u8; 256];
        let rc = zelqa_rt::dev_config(handle, 0, &mut cfg);
        if rc != cfg.len() as u64 {
            return Err("could not read the PCI config space");
        }
        let caps = parse_virtio_caps(&cfg)?;
        let mut bars = [0u64; 6];
        let common = map_cap(handle, &mut bars, caps.common)?;
        let notify = map_cap(handle, &mut bars, caps.notify)?;
        let device = map_cap(handle, &mut bars, caps.device)?;
        let isr = match caps.isr {
            Some(c) => Some(map_cap(handle, &mut bars, c)?),
            None => None,
        };
        Ok(Self {
            handle,
            bars,
            common,
            notify,
            device,
            isr,
            multiplier: u64::from(caps.notify.multiplier),
            status: 0,
        })
    }

    pub fn common(&self) -> u64 {
        self.common
    }

    pub fn device(&self) -> u64 {
        self.device
    }

    fn status_addr(&self) -> u64 {
        self.common + 0x14
    }

    pub fn status(&self) -> u8 {
        rd8(self.status_addr())
    }

    /// Resets the device, acknowledges it and enters the DRIVER state.
    pub fn begin(&mut self) -> Result<(), &'static str> {
        wr8(self.status_addr(), 0);
        let mut status = Status::new();
        status.acknowledge().map_err(|_| "bad status order")?;
        wr8(self.status_addr(), status.bits());
        status.set_driver().map_err(|_| "bad status order")?;
        wr8(self.status_addr(), status.bits());
        self.status = status.bits();
        Ok(())
    }

    /// Resets the device status to zero.
    pub fn reset(&mut self) {
        wr8(self.status_addr(), 0);
        self.status = 0;
    }

    pub fn num_queues(&self) -> u16 {
        rd16(self.common + 0x12)
    }

    /// Reads the device feature words offered by the device.
    pub fn device_features(&self) -> u64 {
        wr32(self.common, 0);
        let f0 = rd32(self.common + 0x04);
        wr32(self.common, 1);
        let f1 = rd32(self.common + 0x04);
        u64::from(f0) | (u64::from(f1) << 32)
    }

    /// Negotiates modern split-ring features and verifies FEATURES_OK.
    pub fn negotiate(&mut self, wanted: u64) -> Result<u64, &'static str> {
        let offered = self.device_features();
        let features = negotiate_features(offered, wanted, FEATURE_VERSION_1)
            .map_err(|_| "virtio feature negotiation failed")?;
        wr32(self.common + 0x08, 0);
        wr32(self.common + 0x0c, features as u32);
        wr32(self.common + 0x08, 1);
        wr32(self.common + 0x0c, (features >> 32) as u32);
        let next = self.status | zelqa_virtio::STATUS_FEATURES_OK;
        wr8(self.status_addr(), next);
        if rd8(self.status_addr()) & zelqa_virtio::STATUS_FEATURES_OK == 0 {
            return Err("the device refused FEATURES_OK");
        }
        self.status = next;
        Ok(features)
    }

    /// Selects queue `index`, allocates its DMA ring and enables it.
    pub fn setup_queue(&mut self, index: u16, want: u16) -> Result<Queue, &'static str> {
        wr16(self.common + 0x16, index);
        let qmax = rd16(self.common + 0x18);
        if qmax == 0 {
            return Err("virtqueue is not available");
        }
        let size = if qmax >= want { want } else { qmax };
        if size == 0 {
            return Err("bad queue size");
        }
        let layout = QueueLayout::new(size).map_err(|_| "bad queue size")?;
        let pages = (layout.total_size as u64).div_ceil(4096);
        let mut pa = 0u64;
        let va = zelqa_rt::dma_alloc(pages, &mut pa);
        if va >= u64::MAX - 64 || pa & 0xfff != 0 {
            return Err("queue DMA allocation failed");
        }
        // SAFETY: the DMA pages are mapped into this Task and owned by this
        // driver for the whole life of the Task; the mapping is never removed.
        let slice = unsafe {
            core::slice::from_raw_parts_mut(va as *mut u8, (pages * 4096) as usize)
        };
        let queue = SplitQueue::new(size, slice).map_err(|_| "could not create the split queue")?;
        wr16(self.common + 0x18, size);
        wr32(self.common + 0x20, (pa + layout.desc_offset as u64) as u32);
        wr32(
            self.common + 0x24,
            ((pa + layout.desc_offset as u64) >> 32) as u32,
        );
        wr32(self.common + 0x28, (pa + layout.avail_offset as u64) as u32);
        wr32(
            self.common + 0x2c,
            ((pa + layout.avail_offset as u64) >> 32) as u32,
        );
        wr32(self.common + 0x30, (pa + layout.used_offset as u64) as u32);
        wr32(
            self.common + 0x34,
            ((pa + layout.used_offset as u64) >> 32) as u32,
        );
        let notify_off = u64::from(rd16(self.common + 0x1e));
        wr16(self.common + 0x1c, 1);
        let notify = self.notify + notify_off * self.multiplier;
        Ok(Queue {
            queue,
            size,
            notify,
        })
    }

    /// Moves the device from FEATURES_OK to DRIVER_OK after its queues exist.
    pub fn driver_ok(&mut self) -> Result<(), &'static str> {
        let next = self.status | zelqa_virtio::STATUS_DRIVER_OK;
        wr8(self.status_addr(), next);
        if rd8(self.status_addr()) & zelqa_virtio::STATUS_DRIVER_OK == 0 {
            return Err("the device refused DRIVER_OK");
        }
        self.status = next;
        Ok(())
    }

    /// Rings the notify register of `queue` with queue index `index`.
    pub fn notify_queue(&self, index: u16, queue: &Queue) {
        fence(Ordering::SeqCst);
        // SAFETY: the notify register is in the mapped notify BAR window.
        unsafe { write_volatile(queue.notify as *mut u16, index) };
    }

    /// Acknowledges a pending device interrupt by reading the ISR byte.
    pub fn ack_irq(&self) {
        if let Some(isr) = self.isr {
            let _ = rd8(isr);
        }
    }

    /// Creates a gate and binds the device interrupt to it. On x86-64 the
    /// kernel routes the PCI INTx line to an IOAPIC vector and returns the
    /// gate so `wait_used` can block. On AArch64 PCI INTx routing is not wired
    /// yet, so the gate is closed and the driver polls.
    pub fn irq_gate(&self) -> Option<u64> {
        #[cfg(target_arch = "x86_64")]
        {
            let gate = zelqa_rt::gate_create();
            if gate >= u64::MAX - 64 {
                return None;
            }
            if zelqa_rt::dev_irq(self.handle, gate) != 0 {
                let _ = zelqa_rt::close(gate);
                return None;
            }
            Some(gate)
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            let _ = self.handle;
            None
        }
    }

    /// Waits for the next used-ring completion. On x86-64 with a bound gate it
    /// blocks in `recv` until the real device interrupt wakes the driver;
    /// elsewhere it polls and yields with a bounded spin count.
    pub fn wait_used(
        &self,
        queue: &mut Queue,
        gate: Option<u64>,
        spins_max: u64,
    ) -> Result<Used, &'static str> {
        let mut spins = 0u64;
        #[cfg(target_arch = "x86_64")]
        if let Some(gate) = gate {
            let mut buf = [0u8; 16];
            loop {
                match queue.queue.poll_used() {
                    Ok(Some(used)) => {
                        self.ack_irq();
                        return Ok(used);
                    }
                    Ok(None) => {
                        spins += 1;
                        if spins > spins_max {
                            return Err("virtio request timed out");
                        }
                        // Block until the kernel delivers a device IRQ message.
                        let n = zelqa_rt::recv(gate, &mut buf);
                        if n >= u64::MAX - 64 {
                            // No message path: fall back to polling without
                            // blocking the whole driver.
                            zelqa_rt::yield_now();
                        }
                        self.ack_irq();
                    }
                    Err(_) => return Err("virtqueue used ring was corrupt"),
                }
            }
        }
        let _ = gate;
        loop {
            match queue.queue.poll_used() {
                Ok(Some(used)) => {
                    self.ack_irq();
                    return Ok(used);
                }
                Ok(None) => {
                    spins += 1;
                    self.ack_irq();
                    if spins % 1024 == 0 {
                        zelqa_rt::yield_now();
                    }
                    if spins > spins_max {
                        return Err("virtio request timed out");
                    }
                }
                Err(_) => return Err("virtqueue used ring was corrupt"),
            }
        }
    }
}

/// Allocates `pages` contiguous zeroed DMA pages mapped into this Task.
pub fn alloc_dma(pages: u64) -> Result<(u64, u64), &'static str> {
    let mut pa = 0u64;
    let va = zelqa_rt::dma_alloc(pages, &mut pa);
    if va >= u64::MAX - 64 || pa & 0xfff != 0 {
        return Err("DMA allocation failed");
    }
    Ok((va, pa))
}

/// Copies bytes into a DMA buffer.
pub fn copy_out(va: u64, bytes: &[u8]) {
    // SAFETY: `va` points into a DMA page mapped into this Task.
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), va as *mut u8, bytes.len()) };
}

/// Copies bytes out of a DMA buffer.
pub fn copy_in(va: u64, out: &mut [u8]) {
    // SAFETY: `va` points into a DMA buffer mapped into this Task.
    unsafe { core::ptr::copy_nonoverlapping(va as *const u8, out.as_mut_ptr(), out.len()) };
}

/// Submits one buffer with `submit` and waits for one completion.
pub fn submit_and_wait(
    dev: &VirtioPci,
    queue: &mut Queue,
    queue_index: u16,
    buffers: &[Buffer],
    gate: Option<u64>,
    spins_max: u64,
) -> Result<Used, &'static str> {
    queue
        .queue
        .submit(buffers)
        .map_err(|_| "could not submit a virtqueue request")?;
    dev.notify_queue(queue_index, queue);
    dev.wait_used(queue, gate, spins_max)
}
