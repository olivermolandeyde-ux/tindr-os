// SPDX-License-Identifier: Apache-2.0
//! A small `no_std` heap allocator for user programs (D84).
//!
//! The heap is one contiguous virtual range that grows through a [`Grow`]
//! callback (in user space, `SYS_HEAP_GROW`; on the host, a test buffer). Blocks
//! carry a 32-byte header with a boundary-tag `prev_size` in every following
//! block, so freeing coalesces with both neighbours. Payloads are 16-byte
//! aligned; larger alignments are refused (the Rust programs and the C library
//! need at most 16). The allocator itself is not thread-safe; callers wrap it
//! in a lock.
//!
//! Host tests include a deterministic random-operation fuzz against an oracle
//! that checks alignment, non-overlap, contents and that freeing everything
//! returns the heap to one free block.
#![no_std]

#[cfg(test)]
extern crate std;

/// Header bytes in front of every payload.
pub const HEADER: usize = 32;
/// Smallest block (header plus 16-byte payload).
pub const MIN_BLOCK: usize = 48;
/// Alignment of every payload and block size.
pub const ALIGN: usize = 16;
/// Marker in every header, to catch a corrupt pointer.
const MAGIC: u64 = 0x5449_4e44_5241_4c4c;
/// Page size assumed for grow requests.
const PAGE: usize = 4096;

/// Grows the heap by `pages` zeroed pages and returns the start address of the
/// new area. The area must start exactly at the current heap end (the first
/// call may start anywhere).
pub trait Grow {
    fn grow(&mut self, pages: usize) -> Option<u64>;
}

#[repr(C)]
struct Header {
    size: u64,
    prev_size: u64,
    free: u64,
    magic: u64,
}

impl Header {
    const fn new(size: usize, prev_size: usize, free: bool) -> Self {
        Self {
            size: size as u64,
            prev_size: prev_size as u64,
            free: if free { 1 } else { 0 },
            magic: MAGIC,
        }
    }
}

/// A growable heap. `G` supplies pages; `Heap` writes the block headers.
pub struct Heap<G: Grow> {
    grower: G,
    base: u64,
    end: u64,
}

impl<G: Grow> core::fmt::Debug for Heap<G> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Heap")
            .field("base", &self.base)
            .field("end", &self.end)
            .finish()
    }
}

impl<G: Grow> Heap<G> {
    pub const fn new(grower: G) -> Self {
        Self {
            grower,
            base: 0,
            end: 0,
        }
    }

    pub const fn base(&self) -> u64 {
        self.base
    }

    pub const fn end(&self) -> u64 {
        self.end
    }

    /// Total bytes in all grown regions.
    pub fn total_bytes(&self) -> usize {
        (self.end - self.base) as usize
    }

    /// Bytes inside live (allocated) blocks.
    pub fn used_bytes(&self) -> usize {
        let mut used = 0usize;
        let mut at = self.base;
        while at < self.end {
            let Some(h) = self.header(at) else {
                break;
            };
            if h.free == 0 {
                used += h.size as usize;
            }
            at += h.size;
        }
        used
    }

    fn header(&self, at: u64) -> Option<Header> {
        if at < self.base || at + HEADER as u64 > self.end || !at.is_multiple_of(ALIGN as u64) {
            return None;
        }
        // SAFETY: `at` is inside the grown heap, 16-byte aligned and has room for
        // a header. The heap owns this memory; blocks are written only by this type.
        let h = unsafe { core::ptr::read(at as *const Header) };
        let size = h.size as usize;
        if h.magic != MAGIC
            || size < MIN_BLOCK
            || !size.is_multiple_of(ALIGN)
            || h.size > self.end.saturating_sub(at)
        {
            return None;
        }
        Some(h)
    }

    fn write_header(&mut self, at: u64, h: Header) {
        // SAFETY: callers pass an aligned header slot inside the grown heap.
        unsafe { core::ptr::write(at as *mut Header, h) };
    }

    /// Maps at least `bytes` more (or a first region) and appends it to the heap.
    /// Called only when `try_alloc` could not satisfy a request from existing space.
    fn ensure(&mut self, bytes: usize) -> bool {
        let need = bytes.max(4 * PAGE);
        let pages = need.div_ceil(PAGE);
        let Some(start) = self.grower.grow(pages) else {
            return false;
        };
        let new_size = pages * PAGE;
        if self.base == 0 {
            self.base = start;
            self.end = start + new_size as u64;
            self.write_header(start, Header::new(new_size, 0, true));
            return true;
        }
        if start != self.end {
            return false;
        }
        let old_end = self.end;
        let last = self.last_block();
        let Some(last_h) = last.and_then(|at| self.header(at).map(|h| (at, h))) else {
            return false;
        };
        self.end = old_end + new_size as u64;
        if last_h.1.free != 0 {
            self.write_header(
                last_h.0,
                Header::new(
                    last_h.1.size as usize + new_size,
                    last_h.1.prev_size as usize,
                    true,
                ),
            );
        } else {
            self.write_header(old_end, Header::new(new_size, last_h.1.size as usize, true));
        }
        true
    }

    fn last_block(&self) -> Option<u64> {
        let mut at = self.base;
        let mut last = None;
        while at < self.end {
            let h = self.header(at)?;
            last = Some(at);
            at += h.size;
        }
        if at == self.end { last } else { None }
    }

    /// Allocates `size` bytes aligned to `align` (1..=16). Returns null on failure.
    ///
    /// # Safety
    /// The returned pointer is valid until it is passed to [`Self::dealloc`].
    pub unsafe fn alloc(&mut self, size: usize, align: usize) -> *mut u8 {
        if align == 0 || align > ALIGN || !align.is_power_of_two() {
            return core::ptr::null_mut();
        }
        let payload = size.max(1);
        let total = (HEADER + payload).div_ceil(ALIGN) * ALIGN;
        let total = total.max(MIN_BLOCK);
        if self.base != 0
            && total <= (self.end - self.base) as usize
            && let Some(ptr) = self.try_alloc(total)
        {
            return ptr;
        }
        if !self.ensure(total.max(4 * PAGE)) {
            return core::ptr::null_mut();
        }
        self.try_alloc(total).unwrap_or(core::ptr::null_mut())
    }

    fn try_alloc(&mut self, total: usize) -> Option<*mut u8> {
        let mut at = self.base;
        while at < self.end {
            let h = self.header(at)?;
            let block_size = h.size as usize;
            if h.free != 0 && block_size >= total {
                let rest = block_size - total;
                let take = if rest >= MIN_BLOCK { total } else { block_size };
                if rest >= MIN_BLOCK {
                    let next_at = at + take as u64;
                    self.write_header(next_at, Header::new(rest, take, true));
                    if next_at + (rest as u64) < self.end
                        && let Some(mut after) = self.header(next_at + rest as u64)
                    {
                        after.prev_size = rest as u64;
                        self.write_header(next_at + rest as u64, after);
                    }
                }
                self.write_header(at, Header::new(take, h.prev_size as usize, false));
                let ptr = (at + HEADER as u64) as *mut u8;
                // SAFETY: `ptr` is inside the grown heap and the block is live.
                unsafe { core::ptr::write_bytes(ptr, 0, take - HEADER) };
                return Some(ptr);
            }
            at += block_size as u64;
        }
        None
    }

    /// [`Self::alloc`] for alignments above [`ALIGN`], as some libraries ask for. What
    /// it gives is freed with [`Self::dealloc_wide`] and nothing else.
    ///
    /// # Safety
    /// As for [`Self::alloc`].
    pub unsafe fn alloc_wide(&mut self, size: usize, align: usize) -> *mut u8 {
        if align <= ALIGN || !align.is_power_of_two() {
            return core::ptr::null_mut();
        }
        let Some(room) = size.checked_add(align) else {
            return core::ptr::null_mut();
        };
        // SAFETY: the same request, only larger and ordinarily aligned.
        let raw = unsafe { self.alloc(room, ALIGN) };
        if raw.is_null() {
            return raw;
        }
        // The next boundary above the start: at least `ALIGN` above it, both being
        // multiples of it, so that where the block starts can be kept just below.
        let step = align - (raw as usize & (align - 1));
        // SAFETY: `step` is at most `align`, so `size` bytes from there are inside the
        // block, and the pointer kept below lies between the start and there.
        unsafe {
            let wide = raw.add(step);
            wide.sub(core::mem::size_of::<*mut u8>())
                .cast::<*mut u8>()
                .write(raw);
            wide
        }
    }

    /// Frees a pointer returned by [`Self::alloc_wide`].
    ///
    /// # Safety
    /// `ptr` must be null or have been returned by this heap's [`Self::alloc_wide`] and
    /// not freed yet.
    pub unsafe fn dealloc_wide(&mut self, ptr: *mut u8) {
        if ptr.is_null() {
            return;
        }
        // SAFETY: `alloc_wide` wrote the block's start just below what it gave.
        unsafe {
            let raw = ptr
                .sub(core::mem::size_of::<*mut u8>())
                .cast::<*mut u8>()
                .read();
            self.dealloc(raw);
        }
    }

    /// Frees a pointer returned by [`Self::alloc`].
    ///
    /// # Safety
    /// `ptr` must have been returned by this heap's [`Self::alloc`] and not freed yet.
    pub unsafe fn dealloc(&mut self, ptr: *mut u8) {
        let p = ptr as usize as u64;
        if ptr.is_null() || p < self.base + HEADER as u64 || p >= self.end {
            return;
        }
        let at = p - HEADER as u64;
        let Some(h) = self.header(at) else {
            return;
        };
        if h.free != 0 {
            return;
        }
        let mut cur_at = at;
        let mut cur = h;
        cur.free = 1;
        // Merge with the next block if it is free.
        let next_at = cur_at + cur.size;
        if next_at < self.end
            && let Some(next) = self.header(next_at)
            && next.free != 0
        {
            cur.size += next.size;
            self.write_header(
                cur_at,
                Header::new(cur.size as usize, cur.prev_size as usize, true),
            );
            let after = next_at + next.size;
            if after < self.end
                && let Some(mut h_after) = self.header(after)
            {
                h_after.prev_size = cur.size;
                self.write_header(after, h_after);
            }
        }
        // Merge with the previous block if it is free.
        let prev_size = cur.prev_size as usize;
        if prev_size >= MIN_BLOCK && cur_at >= self.base + prev_size as u64 {
            let prev_at = cur_at - prev_size as u64;
            if let Some(prev) = self.header(prev_at)
                && prev.free != 0
                && prev.size as usize == prev_size
            {
                let merged = prev.size + cur.size;
                self.write_header(
                    prev_at,
                    Header::new(merged as usize, prev.prev_size as usize, true),
                );
                let after = prev_at + merged;
                if after < self.end
                    && let Some(mut h_after) = self.header(after)
                {
                    h_after.prev_size = merged;
                    self.write_header(after, h_after);
                }
                cur_at = prev_at;
                cur = Header::new(merged as usize, prev.prev_size as usize, true);
            }
        }
        self.write_header(
            cur_at,
            Header::new(cur.size as usize, cur.prev_size as usize, true),
        );
    }

    /// Reallocates `ptr` to `new_size`. Copies the old payload bytes up to the
    /// smaller of the old and new sizes.
    ///
    /// # Safety
    /// `ptr` must be null or a live pointer from this heap.
    pub unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize, align: usize) -> *mut u8 {
        if ptr.is_null() {
            // SAFETY: forwarded contract: allocating fresh memory is safe.
            return unsafe { self.alloc(new_size, align) };
        }
        // `ptr` is live per the caller contract; its header is readable.
        let old_block = self.header(ptr as usize as u64 - HEADER as u64);
        let Some(old_block) = old_block else {
            return core::ptr::null_mut();
        };
        let old_payload = old_block.size as usize - HEADER;
        if new_size <= old_payload && old_payload < new_size + MIN_BLOCK {
            return ptr;
        }
        // SAFETY: allocating a fresh block and copying from the live old block.
        let fresh = unsafe { self.alloc(new_size, align) };
        if fresh.is_null() {
            return core::ptr::null_mut();
        }
        let copy = old_payload.min(new_size);
        // SAFETY: both blocks are live and distinct, and `copy` fits in each.
        unsafe { core::ptr::copy_nonoverlapping(ptr, fresh, copy) };
        // SAFETY: `ptr` is live and is not used after this call.
        unsafe { self.dealloc(ptr) };
        fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{Layout, alloc as host_alloc, dealloc as host_dealloc};
    use std::vec::Vec;

    struct HostGrow {
        start: u64,
        next: usize,
        cap: usize,
    }

    impl Grow for HostGrow {
        fn grow(&mut self, pages: usize) -> Option<u64> {
            let bytes = pages * PAGE;
            if self.next + bytes > self.cap {
                return None;
            }
            let at = self.start + self.next as u64;
            self.next += bytes;
            Some(at)
        }
    }

    const CAP: usize = 1 << 20;

    struct Fixture {
        ptr: *mut u8,
        heap: Heap<HostGrow>,
    }

    impl Fixture {
        fn new() -> Self {
            let layout = Layout::from_size_align(CAP, 4096).unwrap();
            // SAFETY: the layout is valid and the allocation is freed in Drop.
            let ptr = unsafe { host_alloc(layout) };
            assert!(!ptr.is_null());
            // SAFETY: the allocation is zeroed once; the heap writes headers itself.
            unsafe { core::ptr::write_bytes(ptr, 0, CAP) };
            Self {
                ptr,
                heap: Heap::new(HostGrow {
                    start: ptr as usize as u64,
                    next: 0,
                    cap: CAP,
                }),
            }
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let layout = Layout::from_size_align(CAP, 4096).unwrap();
            // SAFETY: matches the allocation in `new`.
            unsafe { host_dealloc(self.ptr, layout) };
        }
    }

    #[test]
    fn alloc_align_and_free() {
        let mut f = Fixture::new();
        // SAFETY: pointers come from the heap and are freed once.
        unsafe {
            let a = f.heap.alloc(10, 8);
            let b = f.heap.alloc(100, 16);
            let c = f.heap.alloc(1000, 16);
            assert!(!a.is_null() && !b.is_null() && !c.is_null());
            assert_eq!(a as usize % 8, 0);
            assert_eq!(b as usize % 16, 0);
            assert_eq!(c as usize % 16, 0);
            assert!(f.heap.used_bytes() > 0);
            core::ptr::write_bytes(a, 0xA1, 10);
            core::ptr::write_bytes(b, 0xB2, 100);
            core::ptr::write_bytes(c, 0xC3, 1000);
            f.heap.dealloc(b);
            let d = f.heap.alloc(80, 8);
            assert!(!d.is_null());
            assert_eq!(core::ptr::read(d), 0);
            f.heap.dealloc(a);
            f.heap.dealloc(c);
            f.heap.dealloc(d);
            assert_eq!(f.heap.used_bytes(), 0);
            // Everything is coalesced back into one free block.
            let h = f.heap.header(f.heap.base()).unwrap();
            assert_eq!(h.free, 1);
            assert_eq!(h.size as usize, f.heap.total_bytes());
        }
    }

    #[test]
    fn wide_alignments_are_kept_and_given_back_whole() {
        let mut f = Fixture::new();
        // SAFETY: pointers come from the heap and are freed once, each as it was got.
        unsafe {
            let small = f.heap.alloc(24, 16);
            let mut wide = Vec::new();
            for align in [32usize, 64, 256, 4096] {
                for size in [0usize, 1, 100, 5000] {
                    let p = f.heap.alloc_wide(size, align);
                    assert!(!p.is_null(), "{size} at {align}");
                    assert_eq!(p as usize % align, 0, "{size} at {align}");
                    core::ptr::write_bytes(p, 0xa5, size);
                    wide.push((p, size));
                }
            }
            // None lies over another: each still holds what was written to it.
            for &(p, size) in &wide {
                for i in 0..size {
                    assert_eq!(*p.add(i), 0xa5);
                }
                core::ptr::write_bytes(p, 0, size);
            }
            // What argon2 asks for on a machine with little room: refused, not a crash.
            assert!(f.heap.alloc_wide(CAP * 2, 64).is_null());
            assert!(f.heap.alloc_wide(usize::MAX, 64).is_null());
            assert!(f.heap.alloc_wide(8, 48).is_null());
            for (p, _) in wide {
                f.heap.dealloc_wide(p);
            }
            f.heap.dealloc(small);
            assert_eq!(f.heap.used_bytes(), 0);
        }
    }

    #[test]
    fn grows_and_splits() {
        let mut f = Fixture::new();
        // SAFETY: pointers come from the heap and are freed once.
        unsafe {
            let big = f.heap.alloc(200_000, 16);
            assert!(!big.is_null());
            let base_before = f.heap.base();
            let end_after_grow = f.heap.end();
            let before = f.heap.used_bytes();
            let a = f.heap.alloc(16, 16);
            assert!(!a.is_null());
            assert_eq!(f.heap.base(), base_before);
            assert!(f.heap.end() >= end_after_grow);
            assert!(f.heap.used_bytes() > before);
            f.heap.dealloc(big);
            f.heap.dealloc(a);
            assert_eq!(f.heap.used_bytes(), 0);
            // One free block again, spanning all grown pages.
            let first = f.heap.header(f.heap.base()).unwrap();
            assert_eq!(first.free, 1);
            assert_eq!(first.size as usize, f.heap.total_bytes());
        }
    }

    #[test]
    fn realloc_keeps_bytes() {
        let mut f = Fixture::new();
        // SAFETY: pointers come from the heap.
        unsafe {
            let a = f.heap.alloc(32, 16);
            assert!(!a.is_null());
            for i in 0..32u8 {
                core::ptr::write(a.add(i as usize), i ^ 0x5A);
            }
            let b = f.heap.realloc(a, 4000, 16);
            assert!(!b.is_null());
            for i in 0..32u8 {
                assert_eq!(core::ptr::read(b.add(i as usize)), i ^ 0x5A);
            }
            f.heap.dealloc(b);
            assert_eq!(f.heap.used_bytes(), 0);
            assert!(f.heap.alloc(64, 32).is_null());
        }
    }

    /// A deterministic random walk over allocations and frees, checked against
    /// a per-slot oracle.
    #[test]
    fn fuzz_allocator_against_oracle() {
        const SLOTS: usize = 64;
        let mut f = Fixture::new();
        let mut live: Vec<Option<(*mut u8, usize, u8)>> = std::vec![None; SLOTS];
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as usize
        };
        for step in 0..20_000usize {
            let slot = next() % SLOTS;
            let size = (next() % 2048) + 1;
            let tag = (step as u8) | 1;
            // SAFETY: every pointer is live and checked against the oracle before freeing.
            unsafe {
                if let Some((ptr, old_size, old_tag)) = live[slot].take() {
                    for i in 0..old_size {
                        assert_eq!(
                            core::ptr::read(ptr.add(i)),
                            old_tag,
                            "corrupt block at step {step}"
                        );
                    }
                    f.heap.dealloc(ptr);
                }
                let align = if next() % 3 == 0 { 16 } else { 8 };
                let ptr = f.heap.alloc(size, align);
                if !ptr.is_null() {
                    assert_eq!(ptr as usize % align, 0, "bad alignment at step {step}");
                    core::ptr::write_bytes(ptr, tag, size);
                    live[slot] = Some((ptr, size, tag));
                }
            }
            for i in 0..SLOTS {
                let Some((p, sz, t)) = live[i] else {
                    continue;
                };
                let ps = p as usize;
                for other in live.iter().skip(i + 1).flatten() {
                    let qs = other.0 as usize;
                    assert!(
                        ps + sz <= qs || qs + other.1 <= ps,
                        "overlap at step {step}"
                    );
                }
                // SAFETY: the block is live and the loop reads only its bytes.
                unsafe {
                    for k in 0..sz {
                        assert_eq!(
                            core::ptr::read(p.add(k)),
                            t,
                            "overwritten byte at step {step}"
                        );
                    }
                }
            }
        }
        // SAFETY: free every live block exactly once.
        unsafe {
            for slot in live.iter_mut() {
                if let Some((ptr, size, tag)) = slot.take() {
                    for i in 0..size {
                        assert_eq!(core::ptr::read(ptr.add(i)), tag);
                    }
                    f.heap.dealloc(ptr);
                }
            }
        }
        assert_eq!(f.heap.used_bytes(), 0);
        let first = f.heap.header(f.heap.base()).unwrap();
        assert_eq!(first.free, 1);
        assert_eq!(first.size as usize, f.heap.total_bytes());
    }
}
