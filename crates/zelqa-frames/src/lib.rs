// SPDX-License-Identifier: Apache-2.0
//! Physical frame allocator for ZELQA.
//!
//! Built from a UEFI memory map: every usable range (conventional, loader and boot-services
//! memory) is kept, reservations (kernel image, BootInfo, back buffer, still-live loader data)
//! are punched out, and each remaining run of 4 KiB frames gets its own bitmap. Allocation is
//! next-fit; a free is O(1) after a binary search over the (few) regions. Double frees and
//! frees of addresses the allocator does not own are reported, never silently accepted.
//!
//! The crate is `no_std` and allocates no memory of its own: the caller provides the region
//! table and the bitmap (see [`layout`] and [`init`]). Host tests and a fuzzer live in this
//! file; the kernel wires the allocator in once it can reserve those buffers (M2 T2).
//!
//! Decision D25.
#![no_std]

#[cfg(test)]
extern crate std;

use zelqa_efi::memmap::{MemoryMap, kind};

/// Size of one physical frame, matching a UEFI page.
pub const FRAME_SIZE: u64 = zelqa_efi::memmap::PAGE_SIZE;
/// `log2(FRAME_SIZE)`.
pub const FRAME_SHIFT: u32 = 12;

const fn frames_in_addr_space() -> u64 {
    (u64::MAX >> FRAME_SHIFT) + 1
}

/// A physical address range (`[base, base + size)`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysRange {
    pub base: u64,
    pub size: u64,
}

impl PhysRange {
    pub const EMPTY: Self = Self { base: 0, size: 0 };

    pub fn from_frames(first: u64, frames: u64) -> Option<Self> {
        let base = first.checked_mul(FRAME_SIZE)?;
        let size = frames.checked_mul(FRAME_SIZE)?;
        Some(Self { base, size })
    }

    /// Exclusive end, or `None` if `base + size` overflows.
    pub fn end(&self) -> Option<u64> {
        self.base.checked_add(self.size)
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }
}

/// One allocatable run of frames. Callers allocate a slice of these as storage for [`init`];
/// the fields are filled by the allocator.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Region {
    base: u64,
    frames: u64,
    /// Byte offset of this region's bitmap in the shared bitmap buffer.
    bits_at: u64,
}

impl Region {
    pub fn base(&self) -> u64 {
        self.base
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn bytes(&self) -> Option<u64> {
        self.frames.checked_mul(FRAME_SIZE)
    }

    fn end(&self) -> Option<u64> {
        self.bytes().and_then(|b| self.base.checked_add(b))
    }

    fn bitmap_len(&self) -> usize {
        bitmap_bytes(self.frames)
    }

    fn bits<'a>(&self, bitmap: &'a [u8]) -> &'a [u8] {
        let at = self.bits_at as usize;
        &bitmap[at..at + self.bitmap_len()]
    }

    fn bits_mut<'a>(&self, bitmap: &'a mut [u8]) -> &'a mut [u8] {
        let at = self.bits_at as usize;
        let len = self.bitmap_len();
        &mut bitmap[at..at + len]
    }
}

/// How much storage [`init`] needs for a given map and reservation list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// Region slots to reserve (unmerged fragment count; after merge [`init`] uses fewer).
    pub regions: usize,
    /// Bitmap bytes to reserve (safe upper bound; packed after merge it may shrink slightly).
    pub bitmap_bytes: usize,
    /// Frames that will be managed (after reservations, before carving metadata).
    pub total_frames: u64,
}

impl Layout {
    /// Bytes of metadata ([`Region`] table + bitmap) this layout needs, rounded up to a frame.
    pub fn metadata_bytes(&self) -> Option<u64> {
        let table = self.regions.checked_mul(core::mem::size_of::<Region>())?;
        let total = table.checked_add(self.bitmap_bytes)?;
        let total = u64::try_from(total).ok()?;
        align_up(total, FRAME_SIZE)
    }

    /// Frames occupied by [`Self::metadata_bytes`].
    pub fn metadata_frames(&self) -> Option<u64> {
        Some(self.metadata_bytes()? / FRAME_SIZE)
    }
}

/// Why building an allocator failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    /// Two usable descriptors overlap: the map is corrupt.
    OverlappingMap,
    /// The provided region slice is shorter than [`Layout::regions`].
    RegionBufferTooSmall { need: usize, have: usize },
    /// The provided bitmap slice is shorter than [`Layout::bitmap_bytes`].
    BitmapBufferTooSmall { need: usize, have: usize },
}

/// Why an allocation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocError {
    /// No run of that many contiguous free frames exists.
    OutOfMemory,
    /// `alloc_run(0)` is not a request.
    ZeroCount,
}

/// Why a free failed. Nothing is modified when this is returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeError {
    /// The address is not a multiple of [`FRAME_SIZE`].
    Unaligned,
    /// The address (or part of a run) is not in any managed region.
    NeverAllocated,
    /// This frame is already free (a second `free`, or a `free` of a frame never handed out).
    DoubleFree,
    /// `free_run(0)` is not a request.
    ZeroCount,
}

/// Bitmap-backed physical frame allocator.
#[derive(Debug)]
pub struct FrameAllocator<'a> {
    regions: &'a mut [Region],
    used: usize,
    bitmap: &'a mut [u8],
    cursor_region: usize,
    cursor_frame: u64,
    total: u64,
    free: u64,
}

impl<'a> FrameAllocator<'a> {
    /// Number of managed frames.
    pub fn total_frames(&self) -> u64 {
        self.total
    }

    /// Frames currently free.
    pub fn free_frames(&self) -> u64 {
        self.free
    }

    /// Frames currently handed out.
    pub fn used_frames(&self) -> u64 {
        self.total - self.free
    }

    /// Regions after adjacent fragments have been merged.
    pub fn region_count(&self) -> usize {
        self.used
    }

    /// The managed regions, in address order.
    pub fn regions(&self) -> &[Region] {
        &self.regions[..self.used]
    }

    /// One free frame, or [`AllocError::OutOfMemory`].
    pub fn alloc(&mut self) -> Result<u64, AllocError> {
        self.alloc_run(1)
    }

    /// Makes the next search start at the frame that holds `addr`. Allocation is
    /// next-fit, so tests use this to force a freed frame to be handed out again
    /// right away. Returns `false` if the address is not managed.
    pub fn seek(&mut self, addr: u64) -> bool {
        let Some((region, frame)) = self.locate(addr) else {
            return false;
        };
        self.cursor_region = region;
        self.cursor_frame = frame;
        true
    }

    /// `count` physically contiguous frames. The run lies inside a single region.
    pub fn alloc_run(&mut self, count: u64) -> Result<u64, AllocError> {
        if count == 0 {
            return Err(AllocError::ZeroCount);
        }
        if count > self.free || self.used == 0 {
            return Err(AllocError::OutOfMemory);
        }
        let Some((ri, bit)) = self.find_run(count) else {
            return Err(AllocError::OutOfMemory);
        };
        let base = self.regions[ri].base;
        mark_run(self.regions[ri].bits_mut(self.bitmap), bit, count, true);
        self.free -= count;
        let next = bit + count;
        if next >= self.regions[ri].frames {
            self.cursor_region = (ri + 1) % self.used;
            self.cursor_frame = 0;
        } else {
            self.cursor_region = ri;
            self.cursor_frame = next;
        }
        Ok(base + bit * FRAME_SIZE)
    }

    /// Like [`alloc_run`](Self::alloc_run), but the whole run ends at or below `limit`:
    /// for devices that cannot address all of memory.
    pub fn alloc_run_below(&mut self, count: u64, limit: u64) -> Result<u64, AllocError> {
        let size = count
            .checked_mul(FRAME_SIZE)
            .ok_or(AllocError::OutOfMemory)?;
        let fits = |base: u64| base.checked_add(size).is_some_and(|end| end <= limit);
        let base = self.alloc_run(count)?;
        if fits(base) {
            return Ok(base);
        }
        // Next-fit had moved past the limit: start again from the lowest address.
        let _ = self.free_run(base, count);
        (self.cursor_region, self.cursor_frame) = (0, 0);
        let base = self.alloc_run(count)?;
        if fits(base) {
            return Ok(base);
        }
        let _ = self.free_run(base, count);
        Err(AllocError::OutOfMemory)
    }

    /// Returns a frame obtained from [`alloc`] or [`alloc_run`] (`count == 1`).
    pub fn free(&mut self, addr: u64) -> Result<(), FreeError> {
        self.free_run(addr, 1)
    }

    /// Returns a run obtained from [`alloc_run`]. Fails without changing any bit if any
    /// frame of the run is already free or is not in the same region.
    pub fn free_run(&mut self, addr: u64, count: u64) -> Result<(), FreeError> {
        if count == 0 {
            return Err(FreeError::ZeroCount);
        }
        if !addr.is_multiple_of(FRAME_SIZE) {
            return Err(FreeError::Unaligned);
        }
        let (ri, bit) = self.locate(addr).ok_or(FreeError::NeverAllocated)?;
        let frames = self.regions[ri].frames;
        let Some(end) = bit.checked_add(count) else {
            return Err(FreeError::NeverAllocated);
        };
        if end > frames {
            return Err(FreeError::NeverAllocated);
        }
        let bits = self.regions[ri].bits(self.bitmap);
        for i in bit..end {
            if !is_used(bits, i) {
                return Err(FreeError::DoubleFree);
            }
        }
        mark_run(self.regions[ri].bits_mut(self.bitmap), bit, count, false);
        self.free += count;
        Ok(())
    }

    /// `Some((region, frame-index))` if `addr` is a managed frame address.
    pub fn locate_addr(&self, addr: u64) -> Option<(usize, u64)> {
        if !addr.is_multiple_of(FRAME_SIZE) {
            return None;
        }
        self.locate(addr)
    }

    fn locate(&self, addr: u64) -> Option<(usize, u64)> {
        let regions = &self.regions[..self.used];
        let i = regions.partition_point(|r| r.base <= addr);
        let i = i.checked_sub(1)?;
        let r = &regions[i];
        let off = addr.checked_sub(r.base)?;
        if !off.is_multiple_of(FRAME_SIZE) {
            return None;
        }
        let bit = off / FRAME_SIZE;
        (bit < r.frames).then_some((i, bit))
    }

    fn find_run(&self, count: u64) -> Option<(usize, u64)> {
        let n = self.used;
        let c_r = self.cursor_region.min(n - 1);
        let c_f = self.cursor_frame;
        if let Some(bit) = find_run_in(
            self.regions[c_r].bits(self.bitmap),
            c_f,
            self.regions[c_r].frames,
            count,
        ) {
            return Some((c_r, bit));
        }
        for ri in (c_r + 1)..n {
            if let Some(bit) = find_run_in(
                self.regions[ri].bits(self.bitmap),
                0,
                self.regions[ri].frames,
                count,
            ) {
                return Some((ri, bit));
            }
        }
        for ri in 0..c_r {
            if let Some(bit) = find_run_in(
                self.regions[ri].bits(self.bitmap),
                0,
                self.regions[ri].frames,
                count,
            ) {
                return Some((ri, bit));
            }
        }
        if c_f > 0
            && let Some(bit) = find_run_in(self.regions[c_r].bits(self.bitmap), 0, c_f, count)
        {
            return Some((c_r, bit));
        }
        None
    }
}

/// Storage needed for this map and these reservations.
pub fn layout(map: &MemoryMap<'_>, reservations: &[PhysRange]) -> Result<Layout, InitError> {
    if !map.is_non_overlapping() {
        return Err(InitError::OverlappingMap);
    }
    let mut regions = 0usize;
    let mut total_frames = 0u64;
    let mut bitmap_bytes_sum = 0usize;
    for_each_fragment(map, reservations, |base, frames| {
        let _ = base;
        regions = regions
            .checked_add(1)
            .ok_or(InitError::RegionBufferTooSmall {
                need: usize::MAX,
                have: 0,
            })?;
        total_frames = total_frames
            .checked_add(frames)
            .ok_or(InitError::RegionBufferTooSmall {
                need: usize::MAX,
                have: 0,
            })?;
        bitmap_bytes_sum = bitmap_bytes_sum.checked_add(bitmap_bytes(frames)).ok_or(
            InitError::BitmapBufferTooSmall {
                need: usize::MAX,
                have: 0,
            },
        )?;
        Ok(())
    })?;
    Ok(Layout {
        regions,
        bitmap_bytes: bitmap_bytes_sum,
        total_frames,
    })
}

/// Builds an allocator over `map` minus `reservations`.
///
/// `region_buf` and `bitmap` must be at least as large as [`layout`] reports. The bitmap is
/// cleared for the bytes the allocator uses; leftover bytes are left untouched.
pub fn init<'a>(
    map: &MemoryMap<'_>,
    reservations: &[PhysRange],
    region_buf: &'a mut [Region],
    bitmap: &'a mut [u8],
) -> Result<FrameAllocator<'a>, InitError> {
    let plan = layout(map, reservations)?;
    if region_buf.len() < plan.regions {
        return Err(InitError::RegionBufferTooSmall {
            need: plan.regions,
            have: region_buf.len(),
        });
    }
    if bitmap.len() < plan.bitmap_bytes {
        return Err(InitError::BitmapBufferTooSmall {
            need: plan.bitmap_bytes,
            have: bitmap.len(),
        });
    }

    let mut filled = 0usize;
    for_each_fragment(map, reservations, |base, frames| {
        region_buf[filled] = Region {
            base,
            frames,
            bits_at: 0,
        };
        filled += 1;
        Ok(())
    })?;
    debug_assert_eq!(filled, plan.regions);

    let slots = &mut region_buf[..filled];
    slots.sort_unstable_by_key(|r| r.base);
    for pair in slots.windows(2) {
        let end = pair[0].end().ok_or(InitError::OverlappingMap)?;
        if pair[1].base < end {
            return Err(InitError::OverlappingMap);
        }
    }

    let mut used = 0usize;
    for i in 0..filled {
        let r = slots[i];
        if used > 0 {
            let prev = slots[used - 1];
            if prev.end() == Some(r.base) {
                slots[used - 1].frames = prev
                    .frames
                    .checked_add(r.frames)
                    .ok_or(InitError::OverlappingMap)?;
                continue;
            }
        }
        slots[used] = r;
        used += 1;
    }

    let mut at = 0usize;
    let mut total = 0u64;
    for r in &mut slots[..used] {
        r.bits_at = at as u64;
        let bytes = r.bitmap_len();
        at = at
            .checked_add(bytes)
            .ok_or(InitError::BitmapBufferTooSmall {
                need: usize::MAX,
                have: bitmap.len(),
            })?;
        total = total
            .checked_add(r.frames)
            .ok_or(InitError::OverlappingMap)?;
    }
    if at > bitmap.len() {
        return Err(InitError::BitmapBufferTooSmall {
            need: at,
            have: bitmap.len(),
        });
    }
    bitmap[..at].fill(0);

    Ok(FrameAllocator {
        regions: region_buf,
        used,
        bitmap,
        cursor_region: 0,
        cursor_frame: 0,
        total,
        free: total,
    })
}

/// First physically contiguous run of free frames large enough for `layout.metadata_bytes()`,
/// intended to be appended to the reservation list before [`init`] so the allocator never
/// hands out its own metadata. The run is taken from the same map and reservations.
pub fn place_metadata(
    map: &MemoryMap<'_>,
    reservations: &[PhysRange],
    plan: &Layout,
) -> Result<Option<PhysRange>, InitError> {
    let Some(need) = plan.metadata_frames() else {
        return Ok(None);
    };
    if need == 0 {
        return Ok(None);
    }
    let mut found = None;
    for_each_fragment(map, reservations, |base, frames| {
        if found.is_none() && frames >= need {
            found = PhysRange::from_frames(base / FRAME_SIZE, need);
        }
        Ok(())
    })?;
    Ok(found)
}

fn for_each_fragment(
    map: &MemoryMap<'_>,
    reservations: &[PhysRange],
    mut emit: impl FnMut(u64, u64) -> Result<(), InitError>,
) -> Result<(), InitError> {
    for d in map.iter() {
        if !usable(d.kind) {
            continue;
        }
        let Some(phys_end) = d.phys_end() else {
            continue;
        };
        let Some(first) = first_frame(d.phys_start) else {
            continue;
        };
        let last_ex = phys_end / FRAME_SIZE;
        if first >= last_ex {
            continue;
        }
        emit_punched(first, last_ex, reservations, &mut emit)?;
    }
    Ok(())
}

fn emit_punched(
    first: u64,
    last_ex: u64,
    reservations: &[PhysRange],
    emit: &mut impl FnMut(u64, u64) -> Result<(), InitError>,
) -> Result<(), InitError> {
    let mut pos = first;
    while pos < last_ex {
        let mut skip_to: Option<u64> = None;
        let mut next_cut: Option<u64> = None;
        for r in reservations {
            let Some((rs, re)) = reserved_frames(r) else {
                continue;
            };
            if re <= pos || rs >= last_ex {
                continue;
            }
            if rs <= pos {
                skip_to = Some(skip_to.map_or(re, |e| e.max(re)));
            } else {
                next_cut = Some(next_cut.map_or(rs, |c| c.min(rs)));
            }
        }
        if let Some(s) = skip_to {
            if s <= pos {
                break;
            }
            pos = s.min(last_ex);
            continue;
        }
        let frag_end = next_cut.unwrap_or(last_ex).min(last_ex);
        if frag_end > pos {
            let base = pos * FRAME_SIZE;
            emit(base, frag_end - pos)?;
        }
        if frag_end <= pos {
            break;
        }
        pos = frag_end;
    }
    Ok(())
}

fn usable(k: u32) -> bool {
    matches!(
        k,
        kind::CONVENTIONAL
            | kind::LOADER_CODE
            | kind::LOADER_DATA
            | kind::BOOT_SERVICES_CODE
            | kind::BOOT_SERVICES_DATA
    )
}

/// Frame indices `[start, end)` covered by a reservation (any overlapping frame is reserved).
fn reserved_frames(r: &PhysRange) -> Option<(u64, u64)> {
    if r.size == 0 {
        return None;
    }
    let start = r.base / FRAME_SIZE;
    let end = match r.base.checked_add(r.size) {
        Some(e) => {
            if e.is_multiple_of(FRAME_SIZE) {
                e / FRAME_SIZE
            } else {
                e / FRAME_SIZE + 1
            }
        }
        None => frames_in_addr_space(),
    };
    (end > start).then_some((start, end))
}

fn first_frame(phys_start: u64) -> Option<u64> {
    let rem = phys_start % FRAME_SIZE;
    if rem == 0 {
        return Some(phys_start / FRAME_SIZE);
    }
    let aligned = phys_start.checked_add(FRAME_SIZE - rem)?;
    Some(aligned / FRAME_SIZE)
}

fn align_up(x: u64, align: u64) -> Option<u64> {
    let rem = x % align;
    if rem == 0 {
        Some(x)
    } else {
        x.checked_add(align - rem)
    }
}

fn bitmap_bytes(frames: u64) -> usize {
    let bytes = frames.div_ceil(8);
    usize::try_from(bytes).unwrap_or(usize::MAX)
}

fn is_used(bits: &[u8], i: u64) -> bool {
    let i = i as usize;
    bits[i / 8] & (1 << (i % 8)) != 0
}

fn set_used(bits: &mut [u8], i: u64, used: bool) {
    let i = i as usize;
    if used {
        bits[i / 8] |= 1 << (i % 8);
    } else {
        bits[i / 8] &= !(1 << (i % 8));
    }
}

fn mark_run(bits: &mut [u8], start: u64, count: u64, used: bool) {
    for i in start..start + count {
        set_used(bits, i, used);
    }
}

fn find_run_in(bits: &[u8], from: u64, to: u64, count: u64) -> Option<u64> {
    if to.saturating_sub(from) < count {
        return None;
    }
    let mut run = 0u64;
    let mut run_start = from;
    for i in from..to {
        if is_used(bits, i) {
            run = 0;
            run_start = i + 1;
        } else {
            run += 1;
            if run >= count {
                return Some(run_start);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::vec;
    use std::vec::Vec;
    use zelqa_efi::memmap::{Descriptor, PAGE_SIZE};

    /// Small deterministic PRNG (no external crates).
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

    fn desc(kind: u32, start: u64, pages: u64) -> Descriptor {
        Descriptor {
            kind,
            phys_start: start,
            virt_start: 0,
            pages,
            attribute: 0xF,
        }
    }

    fn with_map<T>(descs: &[Descriptor], f: impl FnOnce(MemoryMap<'_>) -> T) -> T {
        let mut buf = Vec::new();
        for d in descs {
            push(&mut buf, *d);
        }
        let map = MemoryMap::parse(&buf, buf.len(), 40).unwrap();
        f(map)
    }

    struct Arena {
        regions: Vec<Region>,
        bitmap: Vec<u8>,
    }

    fn build<'a>(
        arena: &'a mut Arena,
        map: &MemoryMap<'_>,
        reservations: &[PhysRange],
    ) -> FrameAllocator<'a> {
        let plan = layout(map, reservations).unwrap();
        arena.regions = vec![Region::default(); plan.regions.max(1)];
        arena.bitmap = vec![0xAAu8; plan.bitmap_bytes.max(1)];
        init(map, reservations, &mut arena.regions, &mut arena.bitmap).unwrap()
    }

    fn range(base: u64, size: u64) -> PhysRange {
        PhysRange { base, size }
    }

    #[test]
    fn region_layout_is_pinned() {
        assert_eq!(core::mem::size_of::<Region>(), 24);
        assert_eq!(FRAME_SIZE, PAGE_SIZE);
        assert_eq!(FRAME_SIZE, 1 << FRAME_SHIFT);
    }

    #[test]
    fn a_run_below_a_limit_is_found_or_refused() {
        with_map(
            &[
                desc(kind::CONVENTIONAL, 0x1000, 4),
                desc(kind::CONVENTIONAL, 0x1_0000_0000, 4),
            ],
            |map| {
                let mut arena = Arena {
                    regions: vec![],
                    bitmap: vec![],
                };
                let mut a = build(&mut arena, &map, &[]);
                assert!(a.seek(0x1_0000_0000), "next-fit now points high");
                let low = a.alloc_run_below(4, 1 << 32).unwrap();
                assert_eq!(low, 0x1000);
                assert_eq!(a.alloc_run_below(1, 1 << 32), Err(AllocError::OutOfMemory));
                assert_eq!(a.free_frames(), 4, "a refused run is given back");
                assert!(a.alloc().unwrap() >= 1 << 32, "the rest is still there");
            },
        );
    }

    #[test]
    fn alloc_free_round_trip() {
        with_map(&[desc(kind::CONVENTIONAL, 0x1000, 8)], |map| {
            let mut arena = Arena {
                regions: vec![],
                bitmap: vec![],
            };
            let mut a = build(&mut arena, &map, &[]);
            assert_eq!(a.total_frames(), 8);
            assert_eq!(a.free_frames(), 8);
            assert_eq!(a.region_count(), 1);
            let mut got = BTreeSet::new();
            for _ in 0..8 {
                let p = a.alloc().unwrap();
                assert!(p.is_multiple_of(FRAME_SIZE), "{p:#x} unaligned");
                assert!(got.insert(p), "duplicate {p:#x}");
            }
            assert_eq!(a.alloc(), Err(AllocError::OutOfMemory));
            assert_eq!(a.free_frames(), 0);
            for p in &got {
                a.free(*p).unwrap();
            }
            assert_eq!(a.free_frames(), 8);
            assert_eq!(got.len(), 8);
        });
    }

    #[test]
    fn exhausts_and_recovers() {
        with_map(
            &[
                desc(kind::CONVENTIONAL, 0, 4),
                desc(kind::CONVENTIONAL, 0x8000, 4),
            ],
            |map| {
                let mut arena = Arena {
                    regions: vec![],
                    bitmap: vec![],
                };
                let mut a = build(&mut arena, &map, &[]);
                // Adjacent? 0..0x4000 and 0x8000..0xC000 are not adjacent; two regions.
                assert_eq!(a.region_count(), 2);
                assert_eq!(a.total_frames(), 8);
                let mut got = Vec::new();
                while let Ok(p) = a.alloc() {
                    got.push(p);
                }
                assert_eq!(got.len(), 8);
                assert_eq!(a.alloc(), Err(AllocError::OutOfMemory));
                for p in got {
                    a.free(p).unwrap();
                }
                assert_eq!(a.free_frames(), 8);
                let mut again = Vec::new();
                while let Ok(p) = a.alloc() {
                    again.push(p);
                }
                assert_eq!(again.len(), 8);
            },
        );
    }

    #[test]
    fn double_free_is_reported() {
        with_map(&[desc(kind::CONVENTIONAL, 0x1000, 4)], |map| {
            let mut arena = Arena {
                regions: vec![],
                bitmap: vec![],
            };
            let mut a = build(&mut arena, &map, &[]);
            let p = a.alloc().unwrap();
            a.free(p).unwrap();
            assert_eq!(a.free(p), Err(FreeError::DoubleFree));
            // Still consistent: the frame is free once, and can be allocated again.
            assert_eq!(a.free_frames(), 4);
            // Cursor sits after the first allocation, so next-fit does not immediately reuse p.
            let q = a.alloc().unwrap();
            assert_ne!(q, p);
            a.free(q).unwrap();
            // A frame that was never handed out (still free from init) is also DoubleFree.
            let other = 0x1000 + 2 * FRAME_SIZE;
            assert_eq!(a.free(other), Err(FreeError::DoubleFree));
        });
    }

    #[test]
    fn never_allocated_is_reported() {
        with_map(
            &[
                desc(kind::CONVENTIONAL, 0x2000, 4),
                desc(kind::RESERVED, 0, 2),
                desc(kind::MMIO, 0xFEC0_0000, 1),
            ],
            |map| {
                let mut arena = Arena {
                    regions: vec![],
                    bitmap: vec![],
                };
                let reserved = [range(0x3000, FRAME_SIZE)]; // punch a hole at the second frame
                let mut a = build(&mut arena, &map, &reserved);
                assert_eq!(a.free(0x1000), Err(FreeError::NeverAllocated)); // reserved kind
                assert_eq!(a.free(0xFEC0_0000), Err(FreeError::NeverAllocated)); // MMIO
                assert_eq!(a.free(0x3000), Err(FreeError::NeverAllocated)); // punched hole
                assert_eq!(a.free(0x2001), Err(FreeError::Unaligned));
                assert_eq!(a.free_run(0x2000, 0), Err(FreeError::ZeroCount));
                assert_eq!(a.alloc_run(0), Err(AllocError::ZeroCount));
                // A run that would leave the region (or cross the hole) is refused atomically.
                let first = a.alloc().unwrap();
                assert_eq!(first, 0x2000);
                assert_eq!(a.free_run(first, 3), Err(FreeError::NeverAllocated));
                assert_eq!(a.used_frames(), 1); // still allocated
                a.free(first).unwrap();
            },
        );
    }

    #[test]
    fn contiguous_alloc_and_free() {
        with_map(&[desc(kind::CONVENTIONAL, 0x1000, 16)], |map| {
            let mut arena = Arena {
                regions: vec![],
                bitmap: vec![],
            };
            let mut a = build(&mut arena, &map, &[]);
            let run = a.alloc_run(8).unwrap();
            assert_eq!(run, 0x1000);
            assert_eq!(a.used_frames(), 8);
            // Next-fit continues after the run.
            let one = a.alloc().unwrap();
            assert_eq!(one, 0x1000 + 8 * FRAME_SIZE);
            a.free(one).unwrap();
            a.free_run(run, 8).unwrap();
            assert_eq!(a.free_run(run, 8), Err(FreeError::DoubleFree));

            // Fragment into 1-frame holes: alloc all, free every other.
            let mut all = Vec::new();
            while let Ok(p) = a.alloc() {
                all.push(p);
            }
            assert_eq!(all.len(), 16);
            for (i, p) in all.iter().enumerate() {
                if i % 2 == 0 {
                    a.free(*p).unwrap();
                }
            }
            assert_eq!(a.alloc_run(2), Err(AllocError::OutOfMemory));
            // Free one allocated neighbour so two adjacent frames are free.
            a.free(all[1]).unwrap();
            let pair = a.alloc_run(2).unwrap();
            assert_eq!(pair, all[0]);
        });
    }

    #[test]
    fn next_fit_does_not_reuse_immediately() {
        with_map(&[desc(kind::CONVENTIONAL, 0, 4)], |map| {
            let mut arena = Arena {
                regions: vec![],
                bitmap: vec![],
            };
            let mut a = build(&mut arena, &map, &[]);
            let p0 = a.alloc().unwrap();
            let p1 = a.alloc().unwrap();
            let p2 = a.alloc().unwrap();
            assert_eq!([p0, p1, p2], [0, FRAME_SIZE, 2 * FRAME_SIZE]);
            a.free(p0).unwrap();
            let p3 = a.alloc().unwrap();
            // Cursor sits after p2, so next-fit hands out the last frame, not the freed first.
            assert_eq!(p3, 3 * FRAME_SIZE);
            let p4 = a.alloc().unwrap();
            assert_eq!(p4, p0);
        });
    }

    #[test]
    fn reservations_are_not_allocatable() {
        with_map(&[desc(kind::CONVENTIONAL, 0, 16)], |map| {
            // Reserve a mid-frame-overlapping range so both 0x5000..0x7000 is withheld.
            let reservations = [range(0x5800, 0x1000)]; // overlaps frames 5 and 6
            let mut arena = Arena {
                regions: vec![],
                bitmap: vec![],
            };
            let mut a = build(&mut arena, &map, &reservations);
            assert_eq!(a.total_frames(), 14);
            assert_eq!(a.region_count(), 2);
            let mut got = BTreeSet::new();
            while let Ok(p) = a.alloc() {
                assert!(!(0x5000..0x7000).contains(&p), "handed out reserved {p:#x}");
                got.insert(p);
            }
            assert_eq!(got.len(), 14);
            assert_eq!(a.locate_addr(0x5000), None);
            assert_eq!(a.locate_addr(0x6000), None);
            assert!(a.locate_addr(0x4000).is_some());
            assert!(a.locate_addr(0x7000).is_some());
        });
    }

    #[test]
    fn adjacent_fragments_merge_and_types_are_classified() {
        with_map(
            &[
                desc(kind::CONVENTIONAL, 0, 4),
                desc(kind::LOADER_DATA, 4 * FRAME_SIZE, 2),
                desc(kind::BOOT_SERVICES_DATA, 6 * FRAME_SIZE, 2),
                desc(kind::ACPI_NVS, 8 * FRAME_SIZE, 2),
                desc(kind::MMIO, 0xFEE0_0000, 1),
                desc(kind::RUNTIME_SERVICES_DATA, 0x10_0000, 4),
                desc(kind::ACPI_RECLAIM, 0x20_0000, 2),
            ],
            |map| {
                let mut arena = Arena {
                    regions: vec![],
                    bitmap: vec![],
                };
                let a = build(&mut arena, &map, &[]);
                // The first three usable descriptors are adjacent and must merge.
                assert_eq!(a.region_count(), 1);
                assert_eq!(a.total_frames(), 8);
                assert_eq!(a.regions()[0].base(), 0);
                assert_eq!(a.regions()[0].frames(), 8);
            },
        );
    }

    #[test]
    fn overlapping_map_is_refused() {
        with_map(
            &[
                desc(kind::CONVENTIONAL, 0x1000, 4),
                desc(kind::LOADER_DATA, 0x3000, 2),
            ],
            |map| {
                assert_eq!(layout(&map, &[]), Err(InitError::OverlappingMap));
            },
        );
    }

    #[test]
    fn empty_map_allocates_nothing() {
        with_map(&[desc(kind::MMIO, 0xF000_0000, 16)], |map| {
            let plan = layout(&map, &[]).unwrap();
            assert_eq!(
                plan,
                Layout {
                    regions: 0,
                    bitmap_bytes: 0,
                    total_frames: 0
                }
            );
            let mut regions = [Region::default(); 1];
            let mut bitmap = [0u8; 1];
            let mut a = init(&map, &[], &mut regions, &mut bitmap).unwrap();
            assert_eq!(a.alloc(), Err(AllocError::OutOfMemory));
            assert_eq!(a.total_frames(), 0);
        });
    }

    #[test]
    fn layout_matches_init_and_buffers_are_checked() {
        with_map(
            &[
                desc(kind::CONVENTIONAL, 0x1000, 10),
                desc(kind::CONVENTIONAL, 0x20_0000, 3),
            ],
            |map| {
                let plan = layout(&map, &[range(0x2000, FRAME_SIZE)]).unwrap();
                assert_eq!(plan.total_frames, 12);
                assert!(plan.regions >= 2);
                let mut too_small_r = vec![Region::default(); plan.regions - 1];
                let mut bitmap = vec![0u8; plan.bitmap_bytes];
                assert_eq!(
                    init(
                        &map,
                        &[range(0x2000, FRAME_SIZE)],
                        &mut too_small_r,
                        &mut bitmap
                    )
                    .unwrap_err(),
                    InitError::RegionBufferTooSmall {
                        need: plan.regions,
                        have: plan.regions - 1
                    }
                );
                let mut regions = vec![Region::default(); plan.regions];
                let mut too_small_b = vec![0u8; plan.bitmap_bytes.saturating_sub(1)];
                if plan.bitmap_bytes > 0 {
                    assert_eq!(
                        init(
                            &map,
                            &[range(0x2000, FRAME_SIZE)],
                            &mut regions,
                            &mut too_small_b
                        )
                        .unwrap_err(),
                        InitError::BitmapBufferTooSmall {
                            need: plan.bitmap_bytes,
                            have: plan.bitmap_bytes - 1
                        }
                    );
                }
                let mut bitmap = vec![0u8; plan.bitmap_bytes];
                let a = init(
                    &map,
                    &[range(0x2000, FRAME_SIZE)],
                    &mut regions,
                    &mut bitmap,
                )
                .unwrap();
                assert_eq!(a.total_frames(), plan.total_frames);
            },
        );
    }

    #[test]
    fn metadata_placement_is_reserved() {
        with_map(&[desc(kind::CONVENTIONAL, 0, 1024)], |map| {
            let plan = layout(&map, &[]).unwrap();
            let meta = place_metadata(&map, &[], &plan)
                .unwrap()
                .expect("room for metadata");
            assert!(meta.size.is_multiple_of(FRAME_SIZE));
            assert!(meta.size >= plan.metadata_bytes().unwrap());
            let reservations = [meta];
            let mut arena = Arena {
                regions: vec![],
                bitmap: vec![],
            };
            let mut a = build(&mut arena, &map, &reservations);
            assert_eq!(a.total_frames(), 1024 - meta.size / FRAME_SIZE);
            let mut got = BTreeSet::new();
            while let Ok(p) = a.alloc() {
                assert!(
                    p + FRAME_SIZE <= meta.base || p >= meta.end().unwrap(),
                    "metadata frame {p:#x} was handed out"
                );
                got.insert(p);
            }
            assert_eq!(got.len() as u64, a.total_frames());
        });
    }

    #[test]
    fn overlapping_reservations_and_unaligned_edges() {
        // Usable 1..9 frames at 0x1000, reservation that only covers part of two frames,
        // plus a second reservation that overlaps the first.
        with_map(&[desc(kind::CONVENTIONAL, 0x1000, 8)], |map| {
            let reservations = [range(0x2500, 0x800), range(0x2800, 0x1800)];
            // First: 0x2500..0x2D00 covers frames 0x2000 and 0x2000? 0x2500 is in frame 0x2000,
            // end 0x2D00 is in frame 0x2000 (0x2D00 < 0x3000). Only frame 0x2000?
            // 0x2500 / 4096 = 2 (base 0x2000), end 0x2D00 / 4096 = 2 rem, so end frame 3. Frames 2..3.
            // Second: 0x2800..0x4000 -> frames 2..4 (0x2000 and 0x3000).
            // Combined: frames 2 and 3 reserved (0x2000, 0x3000).
            let mut arena = Arena {
                regions: vec![],
                bitmap: vec![],
            };
            let mut a = build(&mut arena, &map, &reservations);
            assert_eq!(a.total_frames(), 6);
            let mut got = BTreeSet::new();
            while let Ok(p) = a.alloc() {
                got.insert(p);
            }
            assert!(!got.contains(&0x2000));
            assert!(!got.contains(&0x3000));
            assert_eq!(got.len(), 6);
        });
    }

    #[test]
    fn fuzz_init_never_panics() {
        let mut rng = XorShift(0xC0FF_EE00_D15E_A5E5);
        for _ in 0..3000 {
            let n = (rng.next() % 8) as usize;
            let mut buf = Vec::new();
            for _ in 0..n {
                let kind = (rng.next() % 16) as u32;
                // Keep addresses in a 16 MiB window so ranges sometimes overlap, sometimes not.
                let start = (rng.next() % 4096) * FRAME_SIZE;
                let pages = rng.next() % 64;
                push(&mut buf, desc(kind, start, pages));
            }
            let map_size = buf.len();
            // Also try a random parse of raw bytes sometimes.
            if rng.next().is_multiple_of(5) {
                buf = (0..(rng.next() % 400) as usize)
                    .map(|_| rng.next() as u8)
                    .collect();
            }
            let Ok(map) = MemoryMap::parse(&buf, buf.len().min(map_size.max(buf.len())), 40) else {
                continue;
            };
            let nres = (rng.next() % 5) as usize;
            let reservations: Vec<PhysRange> = (0..nres)
                .map(|_| {
                    range(
                        rng.next() % (32 * FRAME_SIZE),
                        rng.next() % (8 * FRAME_SIZE),
                    )
                })
                .collect();
            let Ok(plan) = layout(&map, &reservations) else {
                continue;
            };
            let mut regions = vec![Region::default(); plan.regions.max(1)];
            let mut bitmap = vec![0u8; plan.bitmap_bytes.max(1)];
            if let Ok(mut a) = init(&map, &reservations, &mut regions, &mut bitmap) {
                assert_eq!(a.total_frames(), plan.total_frames);
                assert_eq!(a.free_frames(), plan.total_frames);
                // A handful of operations must not panic.
                for _ in 0..16 {
                    match rng.next() % 3 {
                        0 => {
                            let _ = a.alloc();
                        }
                        1 => {
                            let n = (rng.next() % 8) + 1;
                            let _ = a.alloc_run(n);
                        }
                        _ => {
                            let addr = (rng.next() % 64) * FRAME_SIZE;
                            let _ = a.free(addr);
                        }
                    }
                }
                assert!(a.free_frames() <= a.total_frames());
                assert_eq!(a.used_frames() + a.free_frames(), a.total_frames());
            }
        }
    }

    #[test]
    fn fuzz_alloc_free_matches_oracle() {
        let mut rng = XorShift(0xA5A5_5A5A_1234_5678);
        for trial in 0..400 {
            let pages = 8 + (rng.next() % 56);
            with_map(&[desc(kind::CONVENTIONAL, FRAME_SIZE, pages)], |map| {
                let hole_at = (1 + rng.next() % pages.max(1)) * FRAME_SIZE;
                let hole = range(hole_at, FRAME_SIZE * (1 + rng.next() % 3));
                let reservations = if trial % 3 == 0 { vec![hole] } else { vec![] };
                let mut arena = Arena {
                    regions: vec![],
                    bitmap: vec![],
                };
                let Ok(plan) = layout(&map, &reservations) else {
                    return;
                };
                if plan.total_frames == 0 {
                    return;
                }
                let mut a = build(&mut arena, &map, &reservations);
                let mut live = BTreeSet::new();
                for _ in 0..200 {
                    match rng.next() % 5 {
                        0 | 1 => {
                            let n = 1 + rng.next() % 6;
                            match a.alloc_run(n) {
                                Ok(base) => {
                                    for i in 0..n {
                                        let p = base + i * FRAME_SIZE;
                                        assert!(
                                            live.insert(p),
                                            "allocator reused live frame {p:#x}"
                                        );
                                        assert!(
                                            a.locate_addr(p).is_some(),
                                            "handed out unmanaged {p:#x}"
                                        );
                                    }
                                }
                                Err(AllocError::OutOfMemory) => {
                                    // The oracle: no managed run of n free frames exists.
                                    if n == 1 {
                                        assert_eq!(live.len() as u64, a.total_frames());
                                    }
                                }
                                Err(AllocError::ZeroCount) => unreachable!(),
                            }
                        }
                        2 | 3 => {
                            if live.is_empty() {
                                // Well outside the 8..64-frame test map starting at 4 KiB.
                                assert_eq!(a.free(0xF000_0000), Err(FreeError::NeverAllocated));
                                continue;
                            }
                            let idx = (rng.next() as usize) % live.len();
                            let p = *live.iter().nth(idx).unwrap();
                            a.free(p).unwrap();
                            live.remove(&p);
                            assert_eq!(a.free(p), Err(FreeError::DoubleFree));
                        }
                        _ => {
                            // Wild free
                            let addr = rng.next() % (128 * FRAME_SIZE);
                            let result = a.free(addr);
                            if !addr.is_multiple_of(FRAME_SIZE) {
                                assert_eq!(result, Err(FreeError::Unaligned));
                            } else if live.contains(&addr) {
                                assert_eq!(result, Ok(()));
                                live.remove(&addr);
                            } else if a.locate_addr(addr).is_some() {
                                assert_eq!(result, Err(FreeError::DoubleFree));
                            } else {
                                assert_eq!(result, Err(FreeError::NeverAllocated));
                            }
                        }
                    }
                    assert_eq!(a.used_frames(), live.len() as u64);
                    assert_eq!(a.free_frames(), a.total_frames() - live.len() as u64);
                }
                // Return everything; the allocator must accept each once and then be full again.
                let rest: Vec<u64> = live.iter().copied().collect();
                for p in rest {
                    a.free(p).unwrap();
                }
                assert_eq!(a.free_frames(), a.total_frames());
            });
        }
    }
}
