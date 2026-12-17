// SPDX-License-Identifier: Apache-2.0
//! Virtio 1.x split virtqueues, feature negotiation and device status (M7).
//!
//! The crate is pure `no_std` logic. A transport driver allocates one contiguous
//! DMA region for a queue and hands it to `SplitQueue`. The queue places the
//! descriptor table, the available ring and the used ring inside that region
//! at the offsets reported by `QueueLayout`. The driver supplies device MMIO
//! access, DMA fences and notifications; the queue validates every index,
//! descriptor chain and buffer length it touches.
//!
//! Only the split ring layout is supported. Packed rings, indirect descriptors
//! and event-index notifications are refused during feature negotiation.
#![no_std]

#[cfg(test)]
extern crate std;

use core::ptr::read_volatile;
use core::sync::atomic::{Ordering, fence};

/// Largest split virtqueue the 16-bit ring indices can describe.
pub const QUEUE_MAX_SIZE: u16 = 32768;
/// One descriptor: address (8), length (4), flags (2), next (2).
pub const DESC_SIZE: usize = 16;

/// Descriptor flag: the next field points to the next descriptor in the chain.
pub const DESC_NEXT: u16 = 1 << 0;
/// Descriptor flag: the device writes into this buffer (otherwise it reads it).
pub const DESC_WRITE: u16 = 1 << 1;
/// Descriptor flag: indirect descriptor table (not supported).
pub const DESC_INDIRECT: u16 = 1 << 2;

/// Available ring flag: the driver suppresses interrupts for used entries.
pub const AVAIL_F_NO_INTERRUPT: u16 = 1 << 0;
/// Used ring flag: the device asks the driver not to notify it.
pub const USED_F_NO_NOTIFY: u16 = 1 << 0;

/// Common virtio feature bits used by this crate.
pub const FEATURE_ANY_LAYOUT: u64 = 1 << 27;
pub const FEATURE_INDIRECT_DESC: u64 = 1 << 28;
pub const FEATURE_EVENT_IDX: u64 = 1 << 29;
pub const FEATURE_VERSION_1: u64 = 1 << 32;
pub const FEATURE_ACCESS_PLATFORM: u64 = 1 << 33;
pub const FEATURE_RING_PACKED: u64 = 1 << 34;
pub const FEATURE_IN_ORDER: u64 = 1 << 35;
pub const FEATURE_ORDER_PLATFORM: u64 = 1 << 36;
pub const FEATURE_SR_IOV: u64 = 1 << 37;
pub const FEATURE_NOTIFICATION_DATA: u64 = 1 << 38;
pub const FEATURE_RING_RESET: u64 = 1 << 40;

/// Features whose semantics this split-ring implementation does not provide.
/// Negotiation fails if the driver asks for any of them.
pub const UNSUPPORTED_FEATURES: u64 = FEATURE_INDIRECT_DESC
    | FEATURE_EVENT_IDX
    | FEATURE_RING_PACKED
    | FEATURE_IN_ORDER
    | FEATURE_SR_IOV
    | FEATURE_NOTIFICATION_DATA
    | FEATURE_RING_RESET;

/// Device status bits.
pub const STATUS_ACKNOWLEDGE: u8 = 1 << 0;
pub const STATUS_DRIVER: u8 = 1 << 1;
pub const STATUS_DRIVER_OK: u8 = 1 << 2;
pub const STATUS_FEATURES_OK: u8 = 1 << 3;
pub const STATUS_DEVICE_NEEDS_RESET: u8 = 1 << 6;
pub const STATUS_FAILED: u8 = 1 << 7;
const STATUS_VALID: u8 = STATUS_ACKNOWLEDGE
    | STATUS_DRIVER
    | STATUS_DRIVER_OK
    | STATUS_FEATURES_OK
    | STATUS_DEVICE_NEEDS_RESET
    | STATUS_FAILED;

/// Why a virtio structure, buffer or state transition was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BadQueueSize,
    MemoryTooSmall,
    EmptyBuffers,
    TooManyBuffers,
    QueueFull,
    BadBuffer,
    BadDescriptor,
    BadUsed,
    FeatureNotOffered,
    FeatureRequired,
    NotModern,
    UnsupportedFeature,
    BadStatus,
    BadStatusOrder,
    FeaturesRejected,
}

/// Offsets of the three rings inside one contiguous queue region.
///
/// The descriptor table starts at `desc_offset` (16-byte aligned), the
/// available ring at `avail_offset` (2-byte aligned) and the used ring at
/// `used_offset` (4-byte aligned). `total_size` covers all three rings and is
/// rounded up to a multiple of four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueLayout {
    pub size: u16,
    pub desc_offset: usize,
    pub avail_offset: usize,
    pub used_offset: usize,
    pub total_size: usize,
}

impl QueueLayout {
    /// Computes the ring layout for `size` descriptors.
    pub fn new(size: u16) -> Result<Self, Error> {
        if size == 0 || size > QUEUE_MAX_SIZE {
            return Err(Error::BadQueueSize);
        }
        let n = usize::from(size);
        let desc_offset = 0;
        let avail_offset = desc_offset + n * DESC_SIZE;
        let avail_bytes = 4 + 2 * n + 2;
        let used_offset = (avail_offset + avail_bytes + 3) & !3;
        let used_bytes = 4 + 8 * n + 2;
        let total_size = (used_offset + used_bytes + 3) & !3;
        Ok(Self {
            size,
            desc_offset,
            avail_offset,
            used_offset,
            total_size,
        })
    }
}

/// One decoded split-queue descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub addr: u64,
    pub len: u32,
    pub flags: u16,
    pub next: u16,
}

/// One buffer in a descriptor chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buffer {
    pub addr: u64,
    pub len: u32,
    pub writable: bool,
}

impl Buffer {
    /// A buffer the device only reads from.
    pub const fn device_reads(addr: u64, len: u32) -> Self {
        Self {
            addr,
            len,
            writable: false,
        }
    }

    /// A buffer the device writes into.
    pub const fn device_writes(addr: u64, len: u32) -> Self {
        Self {
            addr,
            len,
            writable: true,
        }
    }
}

/// Descriptor chain for one virtio-blk request: a 16-byte header the device
/// reads, a 512-byte data sector (device reads on write, writes on read) and a
/// one-byte status the device writes. Shared by the driver and the host test.
pub fn blk_request_buffers(dma_pa: u64, write: bool) -> [Buffer; 3] {
    [
        Buffer::device_reads(dma_pa, 16),
        if write {
            Buffer::device_reads(dma_pa + 512, 512)
        } else {
            Buffer::device_writes(dma_pa + 512, 512)
        },
        Buffer::device_writes(dma_pa + 1024, 1),
    ]
}

/// One completed request popped from the used ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Used {
    /// Head descriptor index of the completed chain.
    pub id: u16,
    /// Bytes the device wrote into the chain's writable buffers.
    pub written: u32,
}

fn load_u16(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([buf[at], buf[at + 1]])
}

fn load_u32(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

fn load_u64(buf: &[u8], at: usize) -> u64 {
    u64::from_le_bytes([
        buf[at],
        buf[at + 1],
        buf[at + 2],
        buf[at + 3],
        buf[at + 4],
        buf[at + 5],
        buf[at + 6],
        buf[at + 7],
    ])
}

fn store_u16(buf: &mut [u8], at: usize, value: u16) {
    buf[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn store_u32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn store_u64(buf: &mut [u8], at: usize, value: u64) {
    buf[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// Reads one byte that a DMA device may have updated concurrently.
fn load_u8_volatile(buf: &[u8], at: usize) -> u8 {
    assert!(at < buf.len(), "virtqueue read out of bounds");
    // SAFETY: `at < buf.len()` was checked above, so the pointer is inside the
    // slice and valid for one byte. Device-written ring memory is loaded with a
    // volatile read so the compiler cannot keep a stale used index.
    unsafe { read_volatile(buf.as_ptr().add(at)) }
}

fn load_u16_volatile(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([load_u8_volatile(buf, at), load_u8_volatile(buf, at + 1)])
}

fn load_u32_volatile(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([
        load_u8_volatile(buf, at),
        load_u8_volatile(buf, at + 1),
        load_u8_volatile(buf, at + 2),
        load_u8_volatile(buf, at + 3),
    ])
}

/// Negotiates common features between a device and a driver.
///
/// `wanted` is the full set the driver asks for and `required` is the subset
/// the device must offer. The driver must include `FEATURE_VERSION_1` and must
/// not ask for any bit in `UNSUPPORTED_FEATURES`. Device-specific low bits are
/// accepted as long as the device offers them.
pub fn negotiate_features(device: u64, wanted: u64, required: u64) -> Result<u64, Error> {
    if wanted & !device != 0 {
        return Err(Error::FeatureNotOffered);
    }
    if required & !wanted != 0 || required & !device != 0 {
        return Err(Error::FeatureRequired);
    }
    if wanted & FEATURE_VERSION_1 == 0 {
        return Err(Error::NotModern);
    }
    if wanted & UNSUPPORTED_FEATURES != 0 {
        return Err(Error::UnsupportedFeature);
    }
    Ok(wanted)
}

/// Validated device status register value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status(u8);

impl Status {
    /// Reset status: no bits set.
    pub const fn new() -> Self {
        Self(0)
    }

    /// Raw status bits for the transport's status register.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Validates raw status bits read back from the device.
    pub fn from_bits(bits: u8) -> Result<Self, Error> {
        if bits & !STATUS_VALID != 0 {
            return Err(Error::BadStatus);
        }
        let status = Self(bits);
        if status.has_driver() && !status.has_acknowledge() {
            return Err(Error::BadStatus);
        }
        if status.has_features_ok() && !status.has_driver() {
            return Err(Error::BadStatus);
        }
        if status.has_driver_ok() && !status.has_features_ok() {
            return Err(Error::BadStatus);
        }
        Ok(status)
    }

    fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }

    pub fn has_acknowledge(self) -> bool {
        self.has(STATUS_ACKNOWLEDGE)
    }

    pub fn has_driver(self) -> bool {
        self.has(STATUS_DRIVER)
    }

    pub fn has_features_ok(self) -> bool {
        self.has(STATUS_FEATURES_OK)
    }

    pub fn has_driver_ok(self) -> bool {
        self.has(STATUS_DRIVER_OK)
    }

    pub fn failed(self) -> bool {
        self.has(STATUS_FAILED)
    }

    pub fn needs_reset(self) -> bool {
        self.has(STATUS_DEVICE_NEEDS_RESET)
    }

    /// Step 1: acknowledge that the driver has found the device.
    pub fn acknowledge(&mut self) -> Result<(), Error> {
        if self.0 != 0 {
            return Err(Error::BadStatusOrder);
        }
        self.0 = STATUS_ACKNOWLEDGE;
        Ok(())
    }

    /// Step 2: the driver knows how to drive the device.
    pub fn set_driver(&mut self) -> Result<(), Error> {
        if self.0 != STATUS_ACKNOWLEDGE {
            return Err(Error::BadStatusOrder);
        }
        self.0 |= STATUS_DRIVER;
        Ok(())
    }

    /// Step 3: the driver has written its accepted feature set.
    pub fn set_features_ok(&mut self) -> Result<(), Error> {
        if self.0 != STATUS_ACKNOWLEDGE | STATUS_DRIVER {
            return Err(Error::BadStatusOrder);
        }
        self.0 |= STATUS_FEATURES_OK;
        Ok(())
    }

    /// Step 4: queues are set up and the device may be used.
    pub fn set_driver_ok(&mut self) -> Result<(), Error> {
        if self.0 != STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK {
            return Err(Error::BadStatusOrder);
        }
        self.0 |= STATUS_DRIVER_OK;
        Ok(())
    }

    /// Marks the device as failed so the transport can reset it.
    pub fn fail(&mut self) {
        self.0 |= STATUS_FAILED;
    }

    /// Verifies the status read back after writing `FEATURES_OK`. The device
    /// clears the bit when it rejects the feature set.
    pub fn read_features_ok(raw: u8) -> Result<Self, Error> {
        let status = Self::from_bits(raw)?;
        if !status.has_features_ok() || status.failed() || status.needs_reset() {
            return Err(Error::FeaturesRejected);
        }
        Ok(status)
    }
}

/// Driver-side view of one split virtqueue inside a DMA region.
#[derive(Debug)]
pub struct SplitQueue<'a> {
    layout: QueueLayout,
    mem: &'a mut [u8],
    free_head: u16,
    num_free: u16,
    last_used: u16,
}

impl<'a> SplitQueue<'a> {
    /// Creates a queue of `size` descriptors in `memory` and resets the rings.
    pub fn new(size: u16, memory: &'a mut [u8]) -> Result<Self, Error> {
        let layout = QueueLayout::new(size)?;
        if memory.len() < layout.total_size {
            return Err(Error::MemoryTooSmall);
        }
        let mut queue = Self {
            layout,
            mem: memory,
            free_head: 0,
            num_free: 0,
            last_used: 0,
        };
        queue.reset();
        Ok(queue)
    }

    /// Clears all rings and rebuilds the free descriptor list.
    pub fn reset(&mut self) {
        self.mem[..self.layout.total_size].fill(0);
        let size = self.layout.size;
        for i in 0..size {
            let next = if i + 1 < size { i + 1 } else { 0 };
            let at = self.desc_at(i) + 14;
            store_u16(self.mem, at, next);
        }
        self.free_head = 0;
        self.num_free = size;
        self.last_used = 0;
    }

    pub fn layout(&self) -> QueueLayout {
        self.layout
    }

    pub fn size(&self) -> u16 {
        self.layout.size
    }

    /// Number of descriptors that are not part of an outstanding chain.
    pub fn free_count(&self) -> u16 {
        self.num_free
    }

    /// Next available-ring index the driver will publish.
    pub fn avail_idx(&self) -> u16 {
        load_u16(self.mem, self.layout.avail_offset + 2)
    }

    /// Last used-ring index the driver has consumed.
    pub fn last_used_idx(&self) -> u16 {
        self.last_used
    }

    /// Used-ring index currently visible from the device (volatile read).
    pub fn device_used_idx(&self) -> u16 {
        load_u16_volatile(self.mem, self.layout.used_offset + 2)
    }

    /// Reads one descriptor back, for diagnostics and verification.
    pub fn descriptor(&self, index: u16) -> Result<Descriptor, Error> {
        if index >= self.layout.size {
            return Err(Error::BadDescriptor);
        }
        let at = self.desc_at(index);
        Ok(Descriptor {
            addr: load_u64(self.mem, at),
            len: load_u32(self.mem, at + 8),
            flags: load_u16(self.mem, at + 12),
            next: load_u16(self.mem, at + 14),
        })
    }

    /// Suppresses or enables used-buffer interrupts in the available ring.
    pub fn set_no_interrupt(&mut self, on: bool) {
        let at = self.layout.avail_offset;
        let mut flags = load_u16(self.mem, at);
        if on {
            flags |= AVAIL_F_NO_INTERRUPT;
        } else {
            flags &= !AVAIL_F_NO_INTERRUPT;
        }
        store_u16(self.mem, at, flags);
    }

    /// Whether the device asked the driver to skip notifications.
    pub fn device_wants_no_notify(&self) -> bool {
        load_u16_volatile(self.mem, self.layout.used_offset) & USED_F_NO_NOTIFY != 0
    }

    /// Builds a descriptor chain for `buffers` and publishes its head in the
    /// available ring. Returns the head descriptor index. The caller must
    /// notify the device after this call.
    pub fn submit(&mut self, buffers: &[Buffer]) -> Result<u16, Error> {
        if buffers.is_empty() {
            return Err(Error::EmptyBuffers);
        }
        if buffers.len() > usize::from(self.layout.size) {
            return Err(Error::TooManyBuffers);
        }
        if buffers.len() > usize::from(self.num_free) {
            return Err(Error::QueueFull);
        }
        for buffer in buffers {
            if buffer.addr.checked_add(u64::from(buffer.len)).is_none() {
                return Err(Error::BadBuffer);
            }
        }
        let mut head = 0u16;
        let mut prev: Option<u16> = None;
        for buffer in buffers {
            let index = self.take_free(prev.is_some(), head)?;
            if let Some(p) = prev {
                let p_at = self.desc_at(p);
                let flags = load_u16(self.mem, p_at + 12) | DESC_NEXT;
                store_u16(self.mem, p_at + 12, flags);
                store_u16(self.mem, p_at + 14, index);
            } else {
                head = index;
            }
            let at = self.desc_at(index);
            store_u64(self.mem, at, buffer.addr);
            store_u32(self.mem, at + 8, buffer.len);
            let flags = if buffer.writable { DESC_WRITE } else { 0 };
            store_u16(self.mem, at + 12, flags);
            store_u16(self.mem, at + 14, 0);
            prev = Some(index);
        }
        let avail_idx = self.avail_idx();
        let slot = avail_idx % self.layout.size;
        let slot_at = self.avail_slot(slot);
        store_u16(self.mem, slot_at, head);
        fence(Ordering::SeqCst);
        store_u16(
            self.mem,
            self.layout.avail_offset + 2,
            avail_idx.wrapping_add(1),
        );
        fence(Ordering::SeqCst);
        Ok(head)
    }

    /// Pops the next completed chain from the used ring, freeing its
    /// descriptors. Returns `None` when the device has not posted a new entry.
    pub fn poll_used(&mut self) -> Result<Option<Used>, Error> {
        let used_idx = load_u16_volatile(self.mem, self.layout.used_offset + 2);
        let pending = used_idx.wrapping_sub(self.last_used);
        if pending == 0 {
            return Ok(None);
        }
        if pending > self.layout.size {
            return Err(Error::BadUsed);
        }
        fence(Ordering::SeqCst);
        let slot = self.last_used % self.layout.size;
        let at = self.used_slot(slot);
        let raw_id = load_u32_volatile(self.mem, at);
        let written = load_u32_volatile(self.mem, at + 4);
        if raw_id >= u32::from(self.layout.size) {
            return Err(Error::BadUsed);
        }
        let head = raw_id as u16;
        let writable = self.chain_writable_total(head)?;
        if u64::from(written) > writable {
            return Err(Error::BadUsed);
        }
        self.release_chain(head)?;
        self.last_used = self.last_used.wrapping_add(1);
        Ok(Some(Used { id: head, written }))
    }

    fn desc_at(&self, index: u16) -> usize {
        self.layout.desc_offset + usize::from(index) * DESC_SIZE
    }

    fn avail_slot(&self, slot: u16) -> usize {
        self.layout.avail_offset + 4 + usize::from(slot) * 2
    }

    fn used_slot(&self, slot: u16) -> usize {
        self.layout.used_offset + 4 + usize::from(slot) * 8
    }

    /// Pops one descriptor from the free list. `has_head` tells whether `head`
    /// is a valid partial chain that must be released if this fails.
    fn take_free(&mut self, has_head: bool, head: u16) -> Result<u16, Error> {
        if self.num_free == 0 {
            return Err(Error::QueueFull);
        }
        let index = self.free_head;
        if index >= self.layout.size {
            if has_head {
                let _ = self.release_chain(head);
            }
            return Err(Error::BadDescriptor);
        }
        let next_at = self.desc_at(index) + 14;
        let next = load_u16(self.mem, next_at);
        if self.num_free > 1 && next >= self.layout.size {
            if has_head {
                let _ = self.release_chain(head);
            }
            return Err(Error::BadDescriptor);
        }
        self.free_head = next;
        self.num_free -= 1;
        Ok(index)
    }

    /// Validates a descriptor chain and returns the sum of its writable
    /// buffer lengths. Loops, out-of-range links and unsupported flags fail.
    fn chain_writable_total(&self, head: u16) -> Result<u64, Error> {
        if head >= self.layout.size {
            return Err(Error::BadDescriptor);
        }
        let mut index = head;
        let mut steps = 0usize;
        let mut total = 0u64;
        loop {
            if index >= self.layout.size {
                return Err(Error::BadDescriptor);
            }
            steps += 1;
            if steps > usize::from(self.layout.size) {
                return Err(Error::BadDescriptor);
            }
            let at = self.desc_at(index);
            let flags = load_u16(self.mem, at + 12);
            if flags & !(DESC_NEXT | DESC_WRITE) != 0 {
                return Err(Error::BadDescriptor);
            }
            if flags & DESC_WRITE != 0 {
                total += u64::from(load_u32(self.mem, at + 8));
            }
            if flags & DESC_NEXT == 0 {
                break;
            }
            index = load_u16(self.mem, at + 14);
        }
        Ok(total)
    }

    /// Returns a validated chain to the free list.
    fn release_chain(&mut self, head: u16) -> Result<u16, Error> {
        let mut index = head;
        let mut freed = 0u16;
        let mut steps = 0usize;
        loop {
            if index >= self.layout.size {
                return Err(Error::BadDescriptor);
            }
            steps += 1;
            if steps > usize::from(self.layout.size) {
                return Err(Error::BadDescriptor);
            }
            let at = self.desc_at(index);
            let flags = load_u16(self.mem, at + 12);
            let next = load_u16(self.mem, at + 14);
            store_u64(self.mem, at, 0);
            store_u32(self.mem, at + 8, 0);
            store_u16(self.mem, at + 12, 0);
            let old_free = if self.num_free == 0 {
                0
            } else {
                self.free_head
            };
            store_u16(self.mem, at + 14, old_free);
            self.free_head = index;
            self.num_free += 1;
            freed += 1;
            if flags & DESC_NEXT == 0 {
                break;
            }
            index = next;
        }
        Ok(freed)
    }
}

#[cfg(test)]
impl SplitQueue<'_> {
    fn raw_memory(&mut self) -> &mut [u8] {
        self.mem
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;
    use std::vec::Vec;

    fn queue_memory(size: u16) -> Vec<u8> {
        let layout = QueueLayout::new(size).unwrap();
        vec![0u8; layout.total_size]
    }

    /// Simulates the device posting one completion in the used ring.
    fn device_complete(queue: &mut SplitQueue<'_>, head: u16, written: u32) {
        let layout = queue.layout();
        let mem = queue.raw_memory();
        let idx_at = layout.used_offset + 2;
        let idx = u16::from_le_bytes([mem[idx_at], mem[idx_at + 1]]);
        let slot = usize::from(idx % layout.size);
        let at = layout.used_offset + 4 + slot * 8;
        mem[at..at + 4].copy_from_slice(&u32::from(head).to_le_bytes());
        mem[at + 4..at + 8].copy_from_slice(&written.to_le_bytes());
        mem[idx_at..idx_at + 2].copy_from_slice(&idx.wrapping_add(1).to_le_bytes());
    }

    #[test]
    fn layout_aligns_rings_and_bounds_sizes() {
        assert_eq!(QueueLayout::new(0), Err(Error::BadQueueSize));
        assert_eq!(
            QueueLayout::new(QUEUE_MAX_SIZE + 1),
            Err(Error::BadQueueSize)
        );
        for size in [1u16, 2, 3, 16, 256, QUEUE_MAX_SIZE] {
            let layout = QueueLayout::new(size).unwrap();
            assert_eq!(layout.desc_offset % 16, 0);
            assert_eq!(layout.avail_offset % 2, 0);
            assert_eq!(layout.used_offset % 4, 0);
            assert_eq!(layout.total_size % 4, 0);
            let n = usize::from(size);
            assert!(layout.avail_offset >= n * DESC_SIZE);
            assert!(layout.used_offset >= layout.avail_offset + 6 + 2 * n);
            assert!(layout.total_size >= layout.used_offset + 6 + 8 * n);
        }
        let small = QueueLayout::new(4).unwrap();
        assert_eq!(small.desc_offset, 0);
        assert_eq!(small.avail_offset, 64);
        assert_eq!(small.used_offset, 80);
        assert_eq!(small.total_size, 120);
        let mut short = vec![0u8; small.total_size - 1];
        assert_eq!(
            SplitQueue::new(4, &mut short).err(),
            Some(Error::MemoryTooSmall)
        );
        let mut zero = [];
        assert_eq!(
            SplitQueue::new(0, &mut zero).err(),
            Some(Error::BadQueueSize)
        );
    }

    #[test]
    fn features_negotiate_modern_split_only() {
        let device = FEATURE_VERSION_1
            | FEATURE_ACCESS_PLATFORM
            | FEATURE_RING_PACKED
            | FEATURE_INDIRECT_DESC
            | FEATURE_ORDER_PLATFORM
            | (1 << 5)
            | (1 << 1);
        let wanted = FEATURE_VERSION_1 | (1 << 5);
        assert_eq!(
            negotiate_features(device, wanted, FEATURE_VERSION_1),
            Ok(FEATURE_VERSION_1 | (1 << 5))
        );
        assert_eq!(
            negotiate_features(device, wanted | FEATURE_ACCESS_PLATFORM, FEATURE_VERSION_1),
            Ok(wanted | FEATURE_ACCESS_PLATFORM)
        );
        assert_eq!(
            negotiate_features(device, wanted | (1 << 9), FEATURE_VERSION_1),
            Err(Error::FeatureNotOffered)
        );
        let no_modern = (1 << 5) | FEATURE_ACCESS_PLATFORM;
        assert_eq!(
            negotiate_features(no_modern, 1 << 5, FEATURE_VERSION_1),
            Err(Error::FeatureRequired)
        );
        assert_eq!(
            negotiate_features(no_modern, 1 << 5, 0),
            Err(Error::NotModern)
        );
        assert_eq!(
            negotiate_features(device, wanted & !FEATURE_VERSION_1, 0),
            Err(Error::NotModern)
        );
        assert_eq!(
            negotiate_features(device, wanted, 1 << 6),
            Err(Error::FeatureRequired)
        );
        for bad in [
            FEATURE_INDIRECT_DESC,
            FEATURE_EVENT_IDX,
            FEATURE_RING_PACKED,
            FEATURE_IN_ORDER,
            FEATURE_SR_IOV,
            FEATURE_NOTIFICATION_DATA,
            FEATURE_RING_RESET,
        ] {
            assert_eq!(
                negotiate_features(device | bad, wanted | bad, FEATURE_VERSION_1),
                Err(Error::UnsupportedFeature)
            );
        }
    }

    #[test]
    fn status_enforces_the_driver_sequence() {
        let mut status = Status::new();
        assert_eq!(status.bits(), 0);
        assert_eq!(status.acknowledge(), Ok(()));
        assert_eq!(status.bits(), STATUS_ACKNOWLEDGE);
        assert_eq!(status.acknowledge(), Err(Error::BadStatusOrder));
        assert_eq!(status.set_driver(), Ok(()));
        assert_eq!(status.bits(), STATUS_ACKNOWLEDGE | STATUS_DRIVER);
        assert_eq!(status.set_driver(), Err(Error::BadStatusOrder));
        assert_eq!(status.set_features_ok(), Ok(()));
        assert_eq!(
            status.bits(),
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK
        );
        assert!(status.has_features_ok());
        assert_eq!(status.set_driver_ok(), Ok(()));
        assert!(status.has_driver_ok());
        assert_eq!(status.set_driver_ok(), Err(Error::BadStatusOrder));
        status.fail();
        assert!(status.failed());
        assert_eq!(Status::from_bits(0).unwrap(), Status::new());
        assert_eq!(Status::default(), Status::new());
        assert_eq!(Status::from_bits(0x20), Err(Error::BadStatus));
        assert_eq!(
            Status::from_bits(STATUS_ACKNOWLEDGE | 0x20),
            Err(Error::BadStatus)
        );
        assert_eq!(Status::from_bits(STATUS_DRIVER), Err(Error::BadStatus));
        assert_eq!(
            Status::from_bits(STATUS_ACKNOWLEDGE | STATUS_DRIVER_OK),
            Err(Error::BadStatus)
        );
        let reset_needed = Status::from_bits(
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_DEVICE_NEEDS_RESET,
        )
        .unwrap();
        assert!(reset_needed.needs_reset());
        assert!(reset_needed.has_driver());
        assert_eq!(
            Status::read_features_ok(STATUS_ACKNOWLEDGE | STATUS_DRIVER),
            Err(Error::FeaturesRejected)
        );
        assert_eq!(
            Status::read_features_ok(
                STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK | STATUS_FAILED
            ),
            Err(Error::FeaturesRejected)
        );
        assert_eq!(
            Status::read_features_ok(STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK)
                .unwrap()
                .bits(),
            STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES_OK
        );
        let mut early = Status::new();
        assert_eq!(early.set_driver_ok(), Err(Error::BadStatusOrder));
        assert_eq!(early.set_features_ok(), Err(Error::BadStatusOrder));
        early.acknowledge().unwrap();
        assert_eq!(early.set_driver_ok(), Err(Error::BadStatusOrder));
    }

    #[test]
    fn submit_and_poll_chained_buffers() {
        let mut mem = queue_memory(8);
        let mut queue = SplitQueue::new(8, &mut mem).unwrap();
        assert_eq!(queue.size(), 8);
        assert_eq!(queue.free_count(), 8);
        assert_eq!(queue.avail_idx(), 0);
        assert_eq!(queue.last_used_idx(), 0);
        assert_eq!(queue.device_used_idx(), 0);
        assert_eq!(queue.poll_used().unwrap(), None);
        assert_eq!(queue.submit(&[]), Err(Error::EmptyBuffers));

        let head = queue
            .submit(&[
                Buffer::device_reads(0x1000, 16),
                Buffer::device_reads(0x2000, 512),
                Buffer::device_writes(0x3000, 1),
            ])
            .unwrap();
        assert_eq!(head, 0);
        assert_eq!(queue.free_count(), 5);
        assert_eq!(queue.avail_idx(), 1);
        assert_eq!(
            queue.descriptor(0).unwrap(),
            Descriptor {
                addr: 0x1000,
                len: 16,
                flags: DESC_NEXT,
                next: 1
            }
        );
        assert_eq!(
            queue.descriptor(1).unwrap(),
            Descriptor {
                addr: 0x2000,
                len: 512,
                flags: DESC_NEXT,
                next: 2
            }
        );
        assert_eq!(
            queue.descriptor(2).unwrap(),
            Descriptor {
                addr: 0x3000,
                len: 1,
                flags: DESC_WRITE,
                next: 0
            }
        );
        assert_eq!(queue.descriptor(8), Err(Error::BadDescriptor));
        let layout = queue.layout();
        {
            let mem = queue.raw_memory();
            let ring_at = layout.avail_offset + 4;
            assert_eq!(u16::from_le_bytes([mem[ring_at], mem[ring_at + 1]]), 0);
        }

        device_complete(&mut queue, head, 1);
        assert_eq!(queue.device_used_idx(), 1);
        assert_eq!(queue.poll_used().unwrap(), Some(Used { id: 0, written: 1 }));
        assert_eq!(queue.poll_used().unwrap(), None);
        assert_eq!(queue.last_used_idx(), 1);
        assert_eq!(queue.free_count(), 8);
        let freed = queue.descriptor(0).unwrap();
        assert_eq!(freed.addr, 0);
        assert_eq!(freed.len, 0);
        assert_eq!(freed.flags, 0);
    }

    #[test]
    fn submit_validates_buffers_and_queue_capacity() {
        let mut mem = queue_memory(4);
        let mut queue = SplitQueue::new(4, &mut mem).unwrap();
        assert_eq!(
            queue.submit(&[Buffer::device_reads(u64::MAX, 2)]),
            Err(Error::BadBuffer)
        );
        let too_many = vec![Buffer::device_reads(0x1000, 8); 5];
        assert_eq!(queue.submit(&too_many), Err(Error::TooManyBuffers));
        assert_eq!(queue.free_count(), 4);

        let pair = [
            Buffer::device_reads(0x1000, 8),
            Buffer::device_reads(0x2000, 8),
        ];
        let head = queue.submit(&pair).unwrap();
        assert_eq!(head, 0);
        assert_eq!(queue.free_count(), 2);
        let triple = [
            Buffer::device_reads(0x3000, 8),
            Buffer::device_reads(0x4000, 8),
            Buffer::device_reads(0x5000, 8),
        ];
        assert_eq!(queue.submit(&triple), Err(Error::QueueFull));
        assert_eq!(queue.free_count(), 2);
        device_complete(&mut queue, head, 0);
        assert_eq!(
            queue.poll_used().unwrap(),
            Some(Used {
                id: head,
                written: 0
            })
        );
        assert_eq!(queue.free_count(), 4);

        // Zero-length buffers are legal and a chain may fill the queue exactly.
        let full = vec![Buffer::device_writes(0x7000, 0); 4];
        let head = queue.submit(&full).unwrap();
        assert_eq!(queue.free_count(), 0);
        assert_eq!(
            queue.submit(&[Buffer::device_reads(0x1000, 8)]),
            Err(Error::QueueFull)
        );
        device_complete(&mut queue, head, 0);
        assert_eq!(
            queue.poll_used().unwrap(),
            Some(Used {
                id: head,
                written: 0
            })
        );
        assert_eq!(queue.free_count(), 4);
    }

    #[test]
    fn completions_are_returned_in_posted_order() {
        let mut mem = queue_memory(8);
        let mut queue = SplitQueue::new(8, &mut mem).unwrap();
        let a = queue.submit(&[Buffer::device_reads(0x1000, 4)]).unwrap();
        let b = queue
            .submit(&[
                Buffer::device_reads(0x2000, 4),
                Buffer::device_writes(0x3000, 2),
            ])
            .unwrap();
        let c = queue.submit(&[Buffer::device_writes(0x4000, 1)]).unwrap();
        assert_eq!(queue.free_count(), 4);
        device_complete(&mut queue, a, 0);
        device_complete(&mut queue, b, 2);
        device_complete(&mut queue, c, 1);
        assert_eq!(queue.poll_used().unwrap(), Some(Used { id: a, written: 0 }));
        assert_eq!(queue.poll_used().unwrap(), Some(Used { id: b, written: 2 }));
        assert_eq!(queue.poll_used().unwrap(), Some(Used { id: c, written: 1 }));
        assert_eq!(queue.poll_used().unwrap(), None);
        assert_eq!(queue.free_count(), 8);
    }

    #[test]
    fn poll_rejects_bad_used_entries_without_freeing() {
        let mut mem = queue_memory(4);
        let mut queue = SplitQueue::new(4, &mut mem).unwrap();

        // Written length larger than the chain's writable buffers.
        let head = queue
            .submit(&[
                Buffer::device_reads(0x1000, 8),
                Buffer::device_writes(0x2000, 4),
            ])
            .unwrap();
        assert_eq!(queue.free_count(), 2);
        device_complete(&mut queue, head, 5);
        assert_eq!(queue.poll_used(), Err(Error::BadUsed));
        assert_eq!(queue.free_count(), 2);
        assert_eq!(queue.last_used_idx(), 0);
        let layout = queue.layout();
        {
            let mem = queue.raw_memory();
            let at = layout.used_offset + 4;
            mem[at + 4..at + 8].copy_from_slice(&4u32.to_le_bytes());
        }
        assert_eq!(
            queue.poll_used().unwrap(),
            Some(Used {
                id: head,
                written: 4
            })
        );
        assert_eq!(queue.free_count(), 4);

        // Writable length on a chain with no writable buffers.
        queue.reset();
        assert_eq!(queue.avail_idx(), 0);
        assert_eq!(queue.free_count(), 4);
        let head = queue.submit(&[Buffer::device_reads(0x1000, 4)]).unwrap();
        device_complete(&mut queue, head, 1);
        assert_eq!(queue.poll_used(), Err(Error::BadUsed));
        assert_eq!(queue.free_count(), 3);

        // Descriptor id outside the queue.
        queue.reset();
        let _ = queue.submit(&[Buffer::device_writes(0x1000, 4)]).unwrap();
        device_complete(&mut queue, 7, 0);
        assert_eq!(queue.poll_used(), Err(Error::BadUsed));
        assert_eq!(queue.last_used_idx(), 0);

        // Device jumps further ahead than the queue size.
        queue.reset();
        let _ = queue.submit(&[Buffer::device_reads(0x1000, 4)]).unwrap();
        {
            let layout = queue.layout();
            let mem = queue.raw_memory();
            let at = layout.used_offset + 2;
            mem[at..at + 2].copy_from_slice(&5u16.to_le_bytes());
        }
        assert_eq!(queue.poll_used(), Err(Error::BadUsed));

        // Descriptor chain loop.
        queue.reset();
        let head = queue
            .submit(&[
                Buffer::device_writes(0x1000, 4),
                Buffer::device_writes(0x2000, 4),
            ])
            .unwrap();
        {
            let layout = queue.layout();
            let mem = queue.raw_memory();
            let at = layout.desc_offset + 16;
            mem[at + 12] |= DESC_NEXT as u8;
            mem[at + 14] = 0;
        }
        device_complete(&mut queue, head, 0);
        assert_eq!(queue.poll_used(), Err(Error::BadDescriptor));
        assert_eq!(queue.free_count(), 2);

        // Link outside the descriptor table.
        queue.reset();
        let head = queue
            .submit(&[
                Buffer::device_writes(0x1000, 4),
                Buffer::device_writes(0x2000, 4),
            ])
            .unwrap();
        {
            let layout = queue.layout();
            let mem = queue.raw_memory();
            let at = layout.desc_offset;
            mem[at + 14..at + 16].copy_from_slice(&9u16.to_le_bytes());
        }
        device_complete(&mut queue, head, 0);
        assert_eq!(queue.poll_used(), Err(Error::BadDescriptor));

        // Indirect descriptor flag is refused.
        queue.reset();
        let head = queue.submit(&[Buffer::device_writes(0x1000, 4)]).unwrap();
        {
            let layout = queue.layout();
            let mem = queue.raw_memory();
            let at = layout.desc_offset;
            mem[at + 12] |= DESC_INDIRECT as u8;
        }
        device_complete(&mut queue, head, 0);
        assert_eq!(queue.poll_used(), Err(Error::BadDescriptor));
    }

    #[test]
    fn interrupt_and_notify_flags_are_respected() {
        let mut mem = queue_memory(4);
        let mut queue = SplitQueue::new(4, &mut mem).unwrap();
        let layout = queue.layout();
        assert!(!queue.device_wants_no_notify());
        {
            let mem = queue.raw_memory();
            mem[layout.used_offset..layout.used_offset + 2]
                .copy_from_slice(&USED_F_NO_NOTIFY.to_le_bytes());
        }
        assert!(queue.device_wants_no_notify());
        queue.set_no_interrupt(true);
        {
            let mem = queue.raw_memory();
            let at = layout.avail_offset;
            assert_eq!(
                u16::from_le_bytes([mem[at], mem[at + 1]]),
                AVAIL_F_NO_INTERRUPT
            );
        }
        queue.set_no_interrupt(false);
        {
            let mem = queue.raw_memory();
            let at = layout.avail_offset;
            assert_eq!(u16::from_le_bytes([mem[at], mem[at + 1]]), 0);
        }
    }

    #[test]
    fn indices_wrap_and_descriptors_are_reused() {
        let mut mem = queue_memory(4);
        let mut queue = SplitQueue::new(4, &mut mem).unwrap();
        for i in 0..70_000u32 {
            let addr = 0x1000 + u64::from(i % 64) * 8;
            let head = queue.submit(&[Buffer::device_writes(addr, 8)]).unwrap();
            assert_eq!(queue.free_count(), 3);
            device_complete(&mut queue, head, 4);
            assert_eq!(
                queue.poll_used().unwrap(),
                Some(Used {
                    id: head,
                    written: 4
                })
            );
            assert_eq!(queue.free_count(), 4);
        }
        let wrapped = (70_000u32 & 0xffff) as u16;
        assert_eq!(queue.avail_idx(), wrapped);
        assert_eq!(queue.last_used_idx(), wrapped);
    }

    #[test]
    fn fuzz_queues_and_device_memory_never_panic() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..3000 {
            let _ = QueueLayout::new(next() as u16);
            let _ = negotiate_features(next(), next(), next());
            let _ = Status::from_bits(next() as u8);
            let _ = Status::read_features_ok(next() as u8);
        }
        for _ in 0..400 {
            let size = (next() % 16 + 1) as u16;
            let layout = QueueLayout::new(size).unwrap();
            let len = if next() % 8 == 0 {
                layout.total_size - 1
            } else {
                layout.total_size
            };
            let mut mem = vec![0u8; len];
            let Ok(mut queue) = SplitQueue::new(size, &mut mem) else {
                continue;
            };
            for _ in 0..25 {
                match next() % 5 {
                    0 => {
                        let count = (next() % 5) as usize;
                        let mut buffers = Vec::new();
                        for _ in 0..count {
                            let addr = next() & 0xffff_fff0;
                            let len = (next() % 64) as u32;
                            buffers.push(if next() & 1 == 0 {
                                Buffer::device_reads(addr, len)
                            } else {
                                Buffer::device_writes(addr, len)
                            });
                        }
                        let _ = queue.submit(&buffers);
                    }
                    1 => {
                        let _ = queue.poll_used();
                    }
                    2 => {
                        let layout = queue.layout();
                        let slot = usize::from((next() as u16) % size);
                        let head = (next() as u16) % size;
                        let written = next() as u32;
                        let at = layout.used_offset + 4 + slot * 8;
                        let current = queue.device_used_idx();
                        let target = current.wrapping_add(1 + (next() as u16 % 2));
                        let mem = queue.raw_memory();
                        mem[at..at + 4].copy_from_slice(&u32::from(head).to_le_bytes());
                        mem[at + 4..at + 8].copy_from_slice(&written.to_le_bytes());
                        mem[layout.used_offset + 2..layout.used_offset + 4]
                            .copy_from_slice(&target.to_le_bytes());
                    }
                    3 => {
                        let layout = queue.layout();
                        let at = (next() as usize) % layout.total_size;
                        let value = next() as u8;
                        let mem = queue.raw_memory();
                        mem[at] = value;
                    }
                    _ => {
                        let layout = queue.layout();
                        let index = usize::from((next() as u16) % size);
                        let field = [8usize, 12, 14][(next() % 3) as usize];
                        let value = next() as u8;
                        let mem = queue.raw_memory();
                        mem[layout.desc_offset + index * 16 + field] = value;
                    }
                }
            }
        }
    }

    #[test]
    fn block_request_chain_has_expected_directions_and_lengths() {
        let write = blk_request_buffers(0x10_0000, true);
        assert_eq!(write[0], Buffer::device_reads(0x10_0000, 16));
        assert_eq!(write[1], Buffer::device_reads(0x10_0200, 512));
        assert_eq!(write[2], Buffer::device_writes(0x10_0400, 1));
        let read = blk_request_buffers(0x10_0000, false);
        assert_eq!(read[0], Buffer::device_reads(0x10_0000, 16));
        assert_eq!(read[1], Buffer::device_writes(0x10_0200, 512));
        assert_eq!(read[2], Buffer::device_writes(0x10_0400, 1));
    }

    #[test]
    fn block_request_chain_lands_in_the_split_queue() {
        let size = 8u16;
        let layout = QueueLayout::new(size).unwrap();
        let mut mem = std::vec![0u8; layout.total_size];
        let mut queue = SplitQueue::new(size, &mut mem).unwrap();
        let buffers = blk_request_buffers(0x20_0000, true);
        let head = queue.submit(&buffers).unwrap();
        assert_eq!(head, 0);
        assert_eq!(queue.avail_idx(), 1);
        let desc0 = layout.desc_offset;
        let read = |slot: usize| -> (u64, u32, u16, u16) {
            let at = desc0 + slot * 16;
            let addr = u64::from_le_bytes(mem[at..at + 8].try_into().unwrap());
            let len = u32::from_le_bytes(mem[at + 8..at + 12].try_into().unwrap());
            let flags = u16::from_le_bytes(mem[at + 12..at + 14].try_into().unwrap());
            let next = u16::from_le_bytes(mem[at + 14..at + 16].try_into().unwrap());
            (addr, len, flags, next)
        };
        let d0 = read(0);
        let d1 = read(1);
        let d2 = read(2);
        assert_eq!((d0.0, d0.1, d0.3), (0x20_0000, 16, 1));
        assert_eq!((d1.0, d1.1, d1.3), (0x20_0200, 512, 2));
        assert_eq!((d2.0, d2.1), (0x20_0400, 1));
        assert_eq!(d0.2 & 2, 0); // device reads header
        assert_eq!(d0.2 & 1, 1); // header chains to the data buffer
        assert_eq!(d1.2 & 2, 0); // write request: device reads data
        assert_eq!(d1.2 & 1, 1); // data chains to the status byte
        assert_eq!(d2.2 & 2, 2); // device writes status
        assert_eq!(d2.2 & 1, 0); // end of chain
    }
}
