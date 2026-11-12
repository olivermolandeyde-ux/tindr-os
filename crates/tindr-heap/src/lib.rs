// SPDX-License-Identifier: Apache-2.0
//! Kernel heap for Tindr: size-class slabs for small objects, frame runs for large ones.
//!
//! The heap sits on a [`tindr_frames::FrameAllocator`] and a [`Memory`] backend that can
//! read and write the physical addresses the allocator hands out. On the host the backend is
//! a byte slice; in the kernel it is the firmware's identity map (until page tables take over).
//! Empty slabs are returned to the frame allocator, so a complete free brings the counters
//! back to their start values.
//!
//! Decision D26.
#![no_std]

#[cfg(test)]
extern crate std;

use core::alloc::Layout;
use tindr_frames::{AllocError as FrameAllocError, FRAME_SIZE, FrameAllocator};

/// Size classes, in bytes. A request uses the smallest class that is at least
/// `max(size, align)`.
pub const CLASSES: [u16; 8] = [16, 32, 64, 128, 256, 512, 1024, 2048];

const SLAB_MAGIC: u32 = 0x534C_4142; // "SLAB"
const LARGE_MAGIC: u32 = 0x4C52_4745; // "LRGE"
const SLAB_HEADER: usize = 16;
const LARGE_HEADER: usize = 32;
const FREE_END: u16 = 0xFFFF;

/// First slot starts at an offset that is a multiple of the class, so payloads keep that alignment.
fn slab_start(class_bytes: usize) -> usize {
    let rem = SLAB_HEADER % class_bytes;
    if rem == 0 {
        SLAB_HEADER
    } else {
        SLAB_HEADER + (class_bytes - rem)
    }
}

fn slab_slots(class_bytes: usize) -> usize {
    (FRAME_SIZE as usize - slab_start(class_bytes)) / class_bytes
}

/// Access to physical memory at addresses returned by the frame allocator.
pub trait Memory {
    fn with_mut<T>(&mut self, addr: u64, len: usize, f: impl FnOnce(&mut [u8]) -> T) -> Option<T>;
    fn with<T>(&self, addr: u64, len: usize, f: impl FnOnce(&[u8]) -> T) -> Option<T>;
}

/// A contiguous host buffer treated as physical memory starting at `base`.
#[derive(Debug)]
pub struct SliceMem<'a> {
    pub base: u64,
    pub bytes: &'a mut [u8],
}

impl Memory for SliceMem<'_> {
    fn with_mut<T>(&mut self, addr: u64, len: usize, f: impl FnOnce(&mut [u8]) -> T) -> Option<T> {
        region(self.bytes, self.base, addr, len).map(f)
    }

    fn with<T>(&self, addr: u64, len: usize, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
        let off = addr.checked_sub(self.base)?;
        let off = usize::try_from(off).ok()?;
        let end = off.checked_add(len)?;
        self.bytes.get(off..end).map(f)
    }
}

fn region(bytes: &mut [u8], base: u64, addr: u64, len: usize) -> Option<&mut [u8]> {
    let off = addr.checked_sub(base)?;
    let off = usize::try_from(off).ok()?;
    let end = off.checked_add(len)?;
    bytes.get_mut(off..end)
}

/// Running totals, exposed for the memory promise (part 7.2) and leak checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Payload bytes currently handed out (the `Layout::size` of each live allocation).
    pub user_bytes: u64,
    pub user_objects: u64,
    pub peak_user_bytes: u64,
    pub slab_frames: u64,
    pub large_frames: u64,
    pub failed_allocs: u64,
}

impl Stats {
    /// Frames currently held by the heap for slabs and large runs.
    pub fn held_frames(&self) -> u64 {
        self.slab_frames + self.large_frames
    }
}

/// Why a heap allocation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocError {
    OutOfMemory,
    /// Alignment larger than we can honour (must be a power of two, and a large run must fit).
    UnsupportedAlign,
    BadLayout,
}

/// Why a deallocation failed. The heap is left unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeError {
    Unaligned,
    NeverAllocated,
    DoubleFree,
    WrongLayout,
    Corrupt,
}

/// Size-class + large-run heap.
#[derive(Debug)]
pub struct Heap<'a, M> {
    frames: FrameAllocator<'a>,
    mem: M,
    /// Physical address of the first slab of each class, or 0.
    slabs: [u64; CLASSES.len()],
    stats: Stats,
}

impl<'a, M: Memory> Heap<'a, M> {
    pub fn new(frames: FrameAllocator<'a>, mem: M) -> Self {
        Self {
            frames,
            mem,
            slabs: [0; CLASSES.len()],
            stats: Stats::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn frames(&self) -> &FrameAllocator<'a> {
        &self.frames
    }

    pub fn frames_mut(&mut self) -> &mut FrameAllocator<'a> {
        &mut self.frames
    }

    pub fn memory(&mut self) -> &mut M {
        &mut self.mem
    }

    /// Allocates `layout` bytes and returns the physical address of the payload.
    /// A zero-size layout returns a dangling address (`align`) and does not touch the heap.
    pub fn allocate(&mut self, layout: Layout) -> Result<u64, AllocError> {
        if layout.size() == 0 {
            return Ok(layout.align() as u64);
        }
        if !layout.align().is_power_of_two() {
            self.stats.failed_allocs += 1;
            return Err(AllocError::BadLayout);
        }
        let result = if let Some(i) = class_for(layout) {
            self.alloc_slab(i)
        } else {
            self.alloc_large(layout)
        };
        match result {
            Ok(addr) => {
                self.note_alloc(layout.size() as u64);
                Ok(addr)
            }
            Err(e) => {
                self.stats.failed_allocs += 1;
                Err(e)
            }
        }
    }

    /// Returns memory obtained from [`allocate`]. Zero-size dangling addresses are ignored.
    pub fn deallocate(&mut self, addr: u64, layout: Layout) -> Result<(), FreeError> {
        if layout.size() == 0 {
            return Ok(());
        }
        if !layout.align().is_power_of_two() {
            return Err(FreeError::WrongLayout);
        }
        if let Some(i) = class_for(layout) {
            self.free_slab(addr, i, layout)
        } else {
            self.free_large(addr, layout)
        }
    }

    fn alloc_slab(&mut self, class: usize) -> Result<u64, AllocError> {
        if self.slabs[class] == 0 {
            self.new_slab(class)?;
        }
        let mut slab = self.slabs[class];
        loop {
            if let Some(p) = self.slab_pop(slab, class)? {
                return Ok(p);
            }
            let next = self.slab_next(slab).map_err(|_| AllocError::OutOfMemory)?;
            if next == 0 {
                slab = self.new_slab(class)?;
                continue;
            }
            slab = next;
        }
    }

    fn new_slab(&mut self, class: usize) -> Result<u64, AllocError> {
        let bytes = CLASSES[class] as usize;
        let nslots = slab_slots(bytes);
        if nslots == 0 || nslots > u16::MAX as usize {
            return Err(AllocError::OutOfMemory);
        }
        let addr = self.frames.alloc().map_err(|e| match e {
            FrameAllocError::OutOfMemory | FrameAllocError::ZeroCount => AllocError::OutOfMemory,
        })?;
        if !self.write_new_slab(addr, class, nslots as u16) {
            let _ = self.frames.free(addr);
            return Err(AllocError::OutOfMemory);
        }
        let prev = self.slabs[class];
        if !self.set_slab_next(addr, prev) {
            let _ = self.frames.free(addr);
            return Err(AllocError::OutOfMemory);
        }
        self.slabs[class] = addr;
        self.stats.slab_frames += 1;
        Ok(addr)
    }

    fn write_new_slab(&mut self, addr: u64, class: usize, nslots: u16) -> bool {
        let bytes = CLASSES[class] as usize;
        self.mem
            .with_mut(addr, FRAME_SIZE as usize, |page| {
                page.fill(0);
                write_u32(page, 0, SLAB_MAGIC);
                write_u16(page, 4, CLASSES[class]);
                write_u16(page, 6, 0);
                write_u16(page, 8, 0);
                write_u32(page, 10, 0); // next frame number, 0 = end
                let start = slab_start(bytes);
                for i in 0..nslots {
                    let next = if i + 1 == nslots { FREE_END } else { i + 1 };
                    let off = start + i as usize * bytes;
                    write_u16(page, off, next);
                }
            })
            .is_some()
    }

    fn set_slab_next(&mut self, slab: u64, next: u64) -> bool {
        let frame = if next == 0 {
            0
        } else {
            (next / FRAME_SIZE) as u32
        };
        self.mem
            .with_mut(slab, SLAB_HEADER, |h| write_u32(h, 10, frame))
            .is_some()
    }

    fn slab_next(&self, slab: u64) -> Result<u64, FreeError> {
        self.mem
            .with(slab, SLAB_HEADER, |h| {
                if read_u32(h, 0) != SLAB_MAGIC {
                    return Err(FreeError::Corrupt);
                }
                let f = read_u32(h, 10) as u64;
                Ok(if f == 0 { 0 } else { f * FRAME_SIZE })
            })
            .unwrap_or(Err(FreeError::Corrupt))
    }

    fn slab_pop(&mut self, slab: u64, class: usize) -> Result<Option<u64>, AllocError> {
        let bytes = CLASSES[class] as u64;
        let mut out = None;
        let seen = self.mem.with_mut(slab, FRAME_SIZE as usize, |page| {
            if read_u32(page, 0) != SLAB_MAGIC {
                return false;
            }
            if read_u16(page, 4) != CLASSES[class] {
                return false;
            }
            let head = read_u16(page, 8);
            if head == FREE_END {
                out = Some(None);
                return true;
            }
            let off = slab_start(bytes as usize) as u64 + u64::from(head) * bytes;
            if off + bytes > FRAME_SIZE {
                return false;
            }
            let next = read_u16(page, off as usize);
            write_u16(page, 8, next);
            let used = read_u16(page, 6).saturating_add(1);
            write_u16(page, 6, used);
            out = Some(Some(slab + off));
            true
        });
        if seen != Some(true) {
            return Err(AllocError::OutOfMemory);
        }
        Ok(out.unwrap_or(None))
    }

    fn free_slab(&mut self, addr: u64, class: usize, layout: Layout) -> Result<(), FreeError> {
        let bytes = CLASSES[class] as u64;
        let slab = addr & !(FRAME_SIZE - 1);
        let Some(off) = addr.checked_sub(slab) else {
            return Err(FreeError::NeverAllocated);
        };
        let start = slab_start(bytes as usize) as u64;
        // Confirm this is actually a slab of this class before judging the slot.
        self.mem
            .with(slab, SLAB_HEADER, |h| {
                if read_u32(h, 0) != SLAB_MAGIC {
                    return Err(FreeError::NeverAllocated);
                }
                if read_u16(h, 4) != CLASSES[class] {
                    return Err(FreeError::WrongLayout);
                }
                Ok(())
            })
            .unwrap_or(Err(FreeError::NeverAllocated))?;
        if off < start || !(off - start).is_multiple_of(bytes) {
            return Err(FreeError::NeverAllocated);
        }
        if layout.size() as u64 > bytes || layout.align() as u64 > bytes {
            return Err(FreeError::WrongLayout);
        }
        let slot = ((off - start) / bytes) as u16;
        let mut empty = false;
        self.mem
            .with_mut(slab, FRAME_SIZE as usize, |page| {
                if read_u32(page, 0) != SLAB_MAGIC {
                    return Err(FreeError::NeverAllocated);
                }
                if read_u16(page, 4) != CLASSES[class] {
                    return Err(FreeError::WrongLayout);
                }
                let nslots = slab_slots(bytes as usize) as u16;
                if slot >= nslots {
                    return Err(FreeError::NeverAllocated);
                }
                let used = read_u16(page, 6);
                if used == 0 {
                    return Err(FreeError::DoubleFree);
                }
                let mut h = read_u16(page, 8);
                let mut guard = 0;
                while h != FREE_END && guard <= nslots {
                    if h == slot {
                        return Err(FreeError::DoubleFree);
                    }
                    let so = start as usize + h as usize * bytes as usize;
                    h = read_u16(page, so);
                    guard += 1;
                }
                write_u16(page, off as usize, read_u16(page, 8));
                write_u16(page, 8, slot);
                write_u16(page, 6, used - 1);
                empty = used == 1;
                Ok(())
            })
            .unwrap_or(Err(FreeError::Corrupt))?;
        self.note_free(layout.size() as u64);
        if empty {
            self.release_slab(slab, class)?;
        }
        Ok(())
    }

    fn release_slab(&mut self, slab: u64, class: usize) -> Result<(), FreeError> {
        let next = self.slab_next(slab)?;
        if self.slabs[class] == slab {
            self.slabs[class] = next;
        } else {
            let mut prev = self.slabs[class];
            let mut guard = 0;
            loop {
                if prev == 0 || guard > 1_000_000 {
                    return Err(FreeError::Corrupt);
                }
                let n = self.slab_next(prev)?;
                if n == slab {
                    if !self.set_slab_next(prev, next) {
                        return Err(FreeError::Corrupt);
                    }
                    break;
                }
                prev = n;
                guard += 1;
            }
        }
        self.frames.free(slab).map_err(|_| FreeError::Corrupt)?;
        self.stats.slab_frames = self.stats.slab_frames.saturating_sub(1);
        Ok(())
    }

    fn alloc_large(&mut self, layout: Layout) -> Result<u64, AllocError> {
        let off = align_u64(LARGE_HEADER as u64, layout.align() as u64)
            .ok_or(AllocError::UnsupportedAlign)?;
        let total = off
            .checked_add(layout.size() as u64)
            .ok_or(AllocError::BadLayout)?;
        let frames = total.div_ceil(FRAME_SIZE).max(1);
        let base = self.frames.alloc_run(frames).map_err(|e| match e {
            FrameAllocError::OutOfMemory | FrameAllocError::ZeroCount => AllocError::OutOfMemory,
        })?;
        let written = self.mem.with_mut(base, LARGE_HEADER, |h| {
            h.fill(0);
            write_u32(h, 0, LARGE_MAGIC);
            write_u32(h, 4, layout.align() as u32);
            write_u64(h, 8, layout.size() as u64);
            write_u64(h, 16, frames);
            write_u64(h, 24, off);
        });
        if written.is_none() {
            let _ = self.frames.free_run(base, frames);
            return Err(AllocError::OutOfMemory);
        }
        self.stats.large_frames += frames;
        Ok(base + off)
    }

    fn free_large(&mut self, addr: u64, layout: Layout) -> Result<(), FreeError> {
        let off =
            align_u64(LARGE_HEADER as u64, layout.align() as u64).ok_or(FreeError::WrongLayout)?;
        let base = addr.checked_sub(off).ok_or(FreeError::NeverAllocated)?;
        if !base.is_multiple_of(FRAME_SIZE) {
            return Err(FreeError::Unaligned);
        }
        let header = self
            .mem
            .with(base, LARGE_HEADER, |h| {
                if read_u32(h, 0) != LARGE_MAGIC {
                    return Err(FreeError::NeverAllocated);
                }
                if read_u32(h, 4) != layout.align() as u32 || read_u64(h, 8) != layout.size() as u64
                {
                    return Err(FreeError::WrongLayout);
                }
                if read_u64(h, 24) != off {
                    return Err(FreeError::Corrupt);
                }
                Ok(read_u64(h, 16))
            })
            .unwrap_or(Err(FreeError::NeverAllocated))?;
        // Clear magic first so a second free sees NeverAllocated, not a stale header.
        let cleared = self.mem.with_mut(base, LARGE_HEADER, |h| {
            write_u32(h, 0, 0);
        });
        if cleared.is_none() {
            return Err(FreeError::Corrupt);
        }
        self.frames
            .free_run(base, header)
            .map_err(|_| FreeError::DoubleFree)?;
        self.stats.large_frames = self.stats.large_frames.saturating_sub(header);
        self.note_free(layout.size() as u64);
        Ok(())
    }

    fn note_alloc(&mut self, size: u64) {
        self.stats.user_bytes += size;
        self.stats.user_objects += 1;
        if self.stats.user_bytes > self.stats.peak_user_bytes {
            self.stats.peak_user_bytes = self.stats.user_bytes;
        }
    }

    fn note_free(&mut self, size: u64) {
        self.stats.user_bytes = self.stats.user_bytes.saturating_sub(size);
        self.stats.user_objects = self.stats.user_objects.saturating_sub(1);
    }
}

fn class_for(layout: Layout) -> Option<usize> {
    let need = layout.size().max(layout.align());
    CLASSES.iter().position(|&c| c as usize >= need)
}

fn align_u64(x: u64, align: u64) -> Option<u64> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let rem = x % align;
    if rem == 0 {
        Some(x)
    } else {
        x.checked_add(align - rem)
    }
}

fn write_u16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}
fn write_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn write_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}
fn read_u16(b: &[u8], at: usize) -> u16 {
    let mut a = [0u8; 2];
    a.copy_from_slice(&b[at..at + 2]);
    u16::from_le_bytes(a)
}
fn read_u32(b: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(a)
}
fn read_u64(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;
    use std::collections::BTreeMap;
    use tindr_efi::memmap::{Descriptor, MemoryMap, kind};
    use tindr_frames::{FRAME_SIZE, Region, init, layout};

    struct XorShift(u64);
    impl XorShift {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
    }

    fn push(buf: &mut Vec<u8>, d: Descriptor) {
        let start = buf.len();
        buf.extend_from_slice(&d.kind.to_le_bytes());
        buf.extend_from_slice(&[0; 4]);
        for v in [d.phys_start, d.virt_start, d.pages, d.attribute] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.resize(start + 40, 0);
    }

    fn desc(start: u64, pages: u64) -> Descriptor {
        Descriptor {
            kind: kind::CONVENTIONAL,
            phys_start: start,
            virt_start: 0,
            pages,
            attribute: 0xF,
        }
    }

    struct Env {
        map_buf: Vec<u8>,
        phys: Vec<u8>,
        regions: Vec<Region>,
        bitmap: Vec<u8>,
        base: u64,
    }

    impl Env {
        fn new(pages: u64) -> Self {
            let base = FRAME_SIZE; // leave address 0 unused
            let mut map_buf = Vec::new();
            push(&mut map_buf, desc(base, pages));
            Self {
                map_buf,
                phys: vec![0u8; (pages * FRAME_SIZE) as usize],
                regions: vec![],
                bitmap: vec![],
                base,
            }
        }

        fn heap(&mut self) -> Heap<'_, SliceMem<'_>> {
            let map = MemoryMap::parse(&self.map_buf, self.map_buf.len(), 40).unwrap();
            let plan = layout(&map, &[]).unwrap();
            self.regions = vec![Region::default(); plan.regions.max(1)];
            self.bitmap = vec![0u8; plan.bitmap_bytes.max(1)];
            let frames = init(&map, &[], &mut self.regions, &mut self.bitmap).unwrap();
            let mem = SliceMem {
                base: self.base,
                bytes: &mut self.phys,
            };
            Heap::new(frames, mem)
        }
    }

    fn ly(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    #[test]
    fn size_classes_pack_and_align() {
        let mut env = Env::new(32);
        let mut h = env.heap();
        let a = h.allocate(ly(1, 1)).unwrap();
        let b = h.allocate(ly(16, 8)).unwrap();
        assert_eq!(b, a + 16, "16-byte class should pack tightly");
        assert!(a.is_multiple_of(16));
        let c = h.allocate(ly(17, 8)).unwrap();
        assert!(c.is_multiple_of(32), "{c:#x} should be 32-class");
        // 64-aligned 8-byte request must go to the 64 class, not 16.
        let d = h.allocate(ly(8, 64)).unwrap();
        assert!(d.is_multiple_of(64));
        let st = h.stats();
        assert_eq!(st.user_objects, 4);
        assert_eq!(st.user_bytes, 1 + 16 + 17 + 8);
        assert!(st.slab_frames >= 1);
        h.deallocate(a, ly(1, 1)).unwrap();
        h.deallocate(b, ly(16, 8)).unwrap();
        h.deallocate(c, ly(17, 8)).unwrap();
        h.deallocate(d, ly(8, 64)).unwrap();
        assert_eq!(h.stats().user_objects, 0);
        assert_eq!(h.stats().user_bytes, 0);
        assert_eq!(h.stats().slab_frames, 0);
        assert_eq!(h.frames().free_frames(), h.frames().total_frames());
    }

    #[test]
    fn large_allocations_use_frame_runs() {
        let mut env = Env::new(64);
        let mut h = env.heap();
        let start_free = h.frames().free_frames();
        let p = h.allocate(ly(3000, 16)).unwrap();
        assert!(p.is_multiple_of(16));
        // Pattern in the payload, including past the first frame if the payload is long enough.
        h.memory()
            .with_mut(p, 3000, |b| {
                for (i, x) in b.iter_mut().enumerate() {
                    *x = (i % 251) as u8;
                }
            })
            .unwrap();
        h.memory()
            .with(p, 3000, |b| {
                for (i, x) in b.iter().enumerate() {
                    assert_eq!(*x, (i % 251) as u8);
                }
            })
            .unwrap();
        assert!(h.stats().large_frames >= 1);
        h.deallocate(p, ly(3000, 16)).unwrap();
        assert_eq!(h.stats().large_frames, 0);
        assert_eq!(h.frames().free_frames(), start_free);

        let q = h.allocate(ly(100, 4096)).unwrap();
        assert!(q.is_multiple_of(4096));
        h.deallocate(q, ly(100, 4096)).unwrap();
        assert_eq!(h.frames().free_frames(), start_free);
    }

    #[test]
    fn empty_slabs_are_released_and_stats_return() {
        let mut env = Env::new(32);
        let mut h = env.heap();
        let start_free = h.frames().free_frames();
        let mut ptrs = Vec::new();
        // Fill several 16-byte slabs.
        for _ in 0..400 {
            ptrs.push(h.allocate(ly(16, 16)).unwrap());
        }
        assert!(h.stats().slab_frames >= 2);
        assert_eq!(h.stats().user_objects, 400);
        assert_eq!(h.stats().peak_user_bytes, 400 * 16);
        for p in ptrs {
            h.deallocate(p, ly(16, 16)).unwrap();
        }
        assert_eq!(
            h.stats(),
            Stats {
                user_bytes: 0,
                user_objects: 0,
                peak_user_bytes: 400 * 16,
                slab_frames: 0,
                large_frames: 0,
                failed_allocs: 0,
            }
        );
        assert_eq!(h.frames().free_frames(), start_free);
        // After release, a large run can use those frames (no permanent fragmentation).
        let big = h.allocate(ly(16 * 4096, 16)).unwrap();
        h.deallocate(big, ly(16 * 4096, 16)).unwrap();
        assert_eq!(h.frames().free_frames(), start_free);
    }

    #[test]
    fn fragmentation_holes_do_not_satisfy_a_larger_class() {
        let mut env = Env::new(8);
        let mut h = env.heap();
        // One 16-byte slab: (4096-16)/16 = 255 slots.
        let mut ptrs = Vec::new();
        for _ in 0..16 {
            ptrs.push(h.allocate(ly(16, 16)).unwrap());
        }
        // Free every other 16-byte object: holes of 16 bytes, not 32.
        for (i, p) in ptrs.iter().enumerate() {
            if i % 2 == 0 {
                h.deallocate(*p, ly(16, 16)).unwrap();
            }
        }
        let a32 = h.allocate(ly(32, 32)).unwrap();
        // Must not land inside a 16-byte hole of the first slab... it should be a new 32-class slab.
        let slab16 = ptrs[1] & !(FRAME_SIZE - 1);
        assert_ne!(a32 & !(FRAME_SIZE - 1), slab16);
        h.deallocate(a32, ly(32, 32)).unwrap();
        for (i, p) in ptrs.iter().enumerate() {
            if i % 2 == 1 {
                h.deallocate(*p, ly(16, 16)).unwrap();
            }
        }
        assert_eq!(h.stats().user_objects, 0);
        assert_eq!(h.stats().slab_frames, 0);
    }

    #[test]
    fn double_free_and_wild_pointers_are_reported() {
        let mut env = Env::new(16);
        let mut h = env.heap();
        let p = h.allocate(ly(32, 16)).unwrap();
        h.deallocate(p, ly(32, 16)).unwrap();
        assert_eq!(h.deallocate(p, ly(32, 16)), Err(FreeError::DoubleFree));
        assert_eq!(
            h.deallocate(0xF000_0000, ly(32, 16)),
            Err(FreeError::NeverAllocated)
        );
        let q = h.allocate(ly(64, 16)).unwrap();
        assert_eq!(h.deallocate(q, ly(32, 16)), Err(FreeError::WrongLayout));
        h.deallocate(q, ly(64, 16)).unwrap();
        let z = h.allocate(ly(0, 8)).unwrap();
        assert_eq!(z, 8);
        h.deallocate(z, ly(0, 8)).unwrap();
        assert_eq!(h.stats().user_objects, 0);
    }

    #[test]
    fn exhaust_and_recover() {
        let mut env = Env::new(4);
        let mut h = env.heap();
        let mut ptrs = Vec::new();
        loop {
            match h.allocate(ly(2048, 16)) {
                Ok(p) => ptrs.push(p),
                Err(AllocError::OutOfMemory) => break,
                Err(e) => panic!("unexpected {e:?}"),
            }
        }
        assert!(!ptrs.is_empty());
        assert!(h.stats().failed_allocs >= 1);
        for p in ptrs {
            h.deallocate(p, ly(2048, 16)).unwrap();
        }
        assert_eq!(h.stats().user_objects, 0);
        assert_eq!(h.frames().free_frames(), h.frames().total_frames());
        // Recovers.
        let p = h.allocate(ly(2048, 16)).unwrap();
        h.deallocate(p, ly(2048, 16)).unwrap();
    }

    #[test]
    fn fuzz_matches_oracle() {
        let mut rng = XorShift(0x1111_2222_3333_4444);
        for _trial in 0..80 {
            let mut env = Env::new(48);
            let mut h = env.heap();
            let start_free = h.frames().free_frames();
            let mut live: BTreeMap<u64, Layout> = BTreeMap::new();
            for _ in 0..120 {
                match rng.next() % 3 {
                    0 | 1 => {
                        let sizes = [1, 8, 16, 24, 48, 100, 200, 512, 1000, 3000, 8000];
                        let aligns = [1, 2, 4, 8, 16, 32];
                        let size = sizes[rng.next() as usize % sizes.len()];
                        let align = aligns[rng.next() as usize % aligns.len()];
                        let layout = ly(size, align);
                        match h.allocate(layout) {
                            Ok(p) => {
                                if size == 0 {
                                    continue;
                                }
                                assert!(p.is_multiple_of(align as u64), "{p:#x} align {align}");
                                assert!(live.insert(p, layout).is_none(), "duplicate {p:#x}");
                                h.memory()
                                    .with_mut(p, size, |b| {
                                        for x in b.iter_mut() {
                                            *x = 0xA5;
                                        }
                                    })
                                    .unwrap();
                            }
                            Err(AllocError::OutOfMemory) => {}
                            Err(e) => panic!("unexpected {e:?}"),
                        }
                    }
                    _ => {
                        if live.is_empty() {
                            continue;
                        }
                        let idx = rng.next() as usize % live.len();
                        let addr = *live.keys().nth(idx).unwrap();
                        let layout = live.remove(&addr).unwrap();
                        h.deallocate(addr, layout).unwrap();
                    }
                }
                assert_eq!(h.stats().user_objects, live.len() as u64);
            }
            for (addr, layout) in live {
                h.deallocate(addr, layout).unwrap();
            }
            assert_eq!(h.stats().user_bytes, 0);
            assert_eq!(h.stats().user_objects, 0);
            assert_eq!(h.stats().held_frames(), 0);
            assert_eq!(h.frames().free_frames(), start_free);
        }
    }
}
