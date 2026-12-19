// SPDX-License-Identifier: Apache-2.0
//! Shared virtio-blk setup and low-level sector/block requests (M15 T5).
//!
//! Compiled into both the virtio-blk driver and `userland/installer` via
//! `#[path = "../virtio-blk/disk.rs"]`.

use core::ptr::write_volatile;
use core::sync::atomic::{Ordering, fence};
use zelqa_fs::{BLOCK_SIZE, BlockDevice};
use zelqa_virtio::Buffer;
use zelqa_virtio_pci::{VirtioPci, copy_in, copy_out, rd64, wr8};

pub const SECTOR: usize = 512;
const FIXED_FEATURES: u64 = zelqa_virtio::FEATURE_VERSION_1;

pub struct Ready {
    dev: VirtioPci,
    queue: zelqa_virtio_pci::Queue,
    gate: Option<u64>,
    dma_va: u64,
    dma_pa: u64,
    /// Last sector of the disk: untouched by the boot filesystem.
    pub sector: u64,
}

pub fn request(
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

pub fn setup(handle: u64) -> Result<Option<Ready>, &'static str> {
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
pub fn block_request(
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

pub struct Disk<'a> {
    pub ready: &'a mut Ready,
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
