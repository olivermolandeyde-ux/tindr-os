// SPDX-License-Identifier: Apache-2.0
//! Physical frames and the kernel heap.
//!
//! Built from the UEFI memory map once the kernel has the hand-off record. The allocator's
//! own metadata and the screen back buffer are reserved so they are never handed out.
//! `GlobalAlloc` sits on this heap, so `alloc::vec::Vec` works once `init` has returned.

use crate::kprintln;
use crate::paging;
use crate::phys;
use crate::sync::SpinLock;
use core::alloc::{GlobalAlloc, Layout};
use zelqa_bootinfo::BootInfo;
use zelqa_efi::memmap::MemoryMap;
use zelqa_frames::{FRAME_SIZE, PhysRange, Region, layout as frame_layout, place_metadata};
use zelqa_heap::{Heap, Memory, Stats};

/// Identity-mapped physical memory, valid until the kernel installs its own page tables (T4).
#[derive(Debug)]
pub struct IdentityMem;

impl Memory for IdentityMem {
    fn with_mut<T>(&mut self, addr: u64, len: usize, f: impl FnOnce(&mut [u8]) -> T) -> Option<T> {
        if len == 0 {
            return Some(f(&mut []));
        }
        if addr == 0 {
            return None;
        }
        // SAFETY: `init` only hands the heap frames it reserved from the usable memory map,
        // which the firmware still identity-maps. The heap lock serialises these accesses.
        Some(f(unsafe {
            core::slice::from_raw_parts_mut(crate::paging::kpa(addr) as *mut u8, len)
        }))
    }

    fn with<T>(&self, addr: u64, len: usize, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
        if len == 0 {
            return Some(f(&[]));
        }
        if addr == 0 {
            return None;
        }
        // SAFETY: same as `with_mut`.
        Some(f(unsafe {
            core::slice::from_raw_parts(crate::paging::kpa(addr) as *const u8, len)
        }))
    }
}

struct MemorySystem {
    heap: Heap<'static, IdentityMem>,
}

static MEMORY: SpinLock<Option<MemorySystem>> = SpinLock::new(None);
/// Memory outside the frame allocator's counting: the kernel image and the
/// screen back buffer (both reserved before the allocator is built).
static BASE_BYTES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The kernel's global allocator. Returns null until [`init`] succeeds.
struct KernelAlloc;

#[global_allocator]
static ALLOCATOR: KernelAlloc = KernelAlloc;

// SAFETY: allocations are serialised by `MEMORY`; the heap only returns addresses it owns.
unsafe impl GlobalAlloc for KernelAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        with_heap(|h| match h.allocate(layout) {
            Ok(addr) => addr as *mut u8,
            Err(_) => core::ptr::null_mut(),
        })
        .unwrap_or(core::ptr::null_mut())
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ptr.is_null() {
            return;
        }
        let _ = with_heap(|h| h.deallocate(ptr as u64, layout));
    }
}

/// Runs `f` with exclusive access to the heap, if it is online.
pub fn with_heap<T>(f: impl FnOnce(&mut Heap<'static, IdentityMem>) -> T) -> Option<T> {
    MEMORY.lock().as_mut().map(|m| f(&mut m.heap))
}

pub fn stats() -> Option<Stats> {
    with_heap(|h| h.stats())
}

pub fn is_online() -> bool {
    MEMORY.lock().is_some()
}

/// Physical memory ZELQA uses: the kernel image, the screen back buffer and
/// every frame the allocator has handed out (kernel heap, Tasks, drivers).
/// Used by `mem-bench` (M16 T4) and the memory profiling view.
pub fn footprint_bytes() -> u64 {
    let frames = with_heap(|h| h.frames().used_frames()).unwrap_or(0);
    BASE_BYTES.load(core::sync::atomic::Ordering::Acquire) + frames * FRAME_SIZE
}

/// All the memory [`footprint_bytes`] is a part of.
pub fn total_bytes() -> u64 {
    let frames = with_heap(|h| h.frames().total_frames()).unwrap_or(0);
    BASE_BYTES.load(core::sync::atomic::Ordering::Acquire) + frames * FRAME_SIZE
}

/// Test hook: the next frame search starts at `pa`.
pub fn seek_frames(pa: u64) -> bool {
    with_heap(|h| h.frames_mut().seek(pa)).unwrap_or(false)
}

/// Frames handed out directly (user pages, page tables, DMA), not counting the
/// ones the kernel heap holds. Lets a test prove that nothing leaked.
pub fn raw_frames() -> u64 {
    with_heap(|h| h.frames().used_frames() - h.stats().held_frames()).unwrap_or(0)
}

/// Allocates one zeroed physical frame from the kernel's frame allocator.
pub fn alloc_raw_frame() -> Option<u64> {
    let pa = with_heap(|h| h.frames_mut().alloc().ok())??;
    // SAFETY: the frame is unused. `kpa` is the identity map, or the direct map once
    // the higher half is live, and both cover this frame.
    unsafe { core::ptr::write_bytes(crate::paging::kpa(pa) as *mut u8, 0, FRAME_SIZE as usize) };
    Some(pa)
}

/// Returns a frame obtained from [`alloc_raw_frame`] to the allocator.
pub fn free_raw_frame(pa: u64) {
    let _ = with_heap(|h| h.frames_mut().free(pa));
}

/// Allocates `count` physically contiguous, zeroed frames for DMA (M7), below 4 GiB
/// so that a device with 32-bit addresses reaches them (VirtualBox's xHCI is one).
pub fn alloc_contiguous(count: usize) -> Option<u64> {
    if count == 0 {
        return None;
    }
    let pa = with_heap(|h| h.frames_mut().alloc_run_below(count as u64, 1 << 32).ok())??;
    // SAFETY: the run is unused and covered by `kpa` in the active kernel map.
    unsafe { core::ptr::write_bytes(paging::kpa(pa) as *mut u8, 0, count * FRAME_SIZE as usize) };
    Some(pa)
}

/// Returns a contiguous run from [`alloc_contiguous`] to the allocator.
pub fn free_contiguous(pa: u64, count: usize) {
    if count > 0 {
        let _ = with_heap(|h| h.frames_mut().free_run(pa, count as u64));
    }
}

/// The flattened device tree, if the loader passed a readable blob.
pub fn device_tree_range(bi: &BootInfo, mem: &phys::Identity<'_>) -> Option<PhysRange> {
    use zelqa_acpi::PhysMem;
    if bi.device_tree == 0 {
        return None;
    }
    let size = zelqa_fdt::total_size(mem.read(bi.device_tree, 40)?)?;
    Some(PhysRange {
        base: bi.device_tree,
        size: size as u64,
    })
}

/// Reservations known before the back buffer and allocator metadata are chosen.
pub fn boot_reservations(bi: &BootInfo, dt: Option<PhysRange>) -> ([PhysRange; 12], usize) {
    let mut r = [PhysRange::EMPTY; 12];
    let mut n = 0usize;
    let mut push = |p: PhysRange| {
        if !p.is_empty() && n < r.len() {
            r[n] = p;
            n += 1;
        }
    };
    // Frame 0 is never handed out: a null pointer must not be a valid physical address,
    // and on x86 the first page is conventional memory the firmware leaves free.
    push(PhysRange {
        base: 0,
        size: FRAME_SIZE,
    });
    // The x86-64 AP startup trampoline and mailbox live in one low page (M5).
    #[cfg(target_arch = "x86_64")]
    push(PhysRange {
        base: crate::smp::TRAMPOLINE_PA,
        size: FRAME_SIZE,
    });
    push(PhysRange {
        base: bi.kernel_image.base,
        size: bi.kernel_image.size,
    });
    let info_base = core::ptr::from_ref(bi) as u64;
    if let Some(end) = bi.memory_map.buffer.end()
        && end > info_base
    {
        push(PhysRange {
            base: info_base,
            size: end - info_base,
        });
    }
    if !bi.framebuffer.memory.is_empty() {
        push(PhysRange {
            base: bi.framebuffer.memory.base,
            size: bi.framebuffer.memory.size,
        });
    }
    if let Some(dt) = dt {
        push(dt);
    }
    // The memory map buffer, in case it is not covered by the BootInfo block above.
    push(PhysRange {
        base: bi.memory_map.buffer.base,
        size: bi.memory_map.buffer.size,
    });
    (r, n)
}

/// Builds the frame allocator and the heap. `back` is the screen back buffer (already chosen);
/// `dt` is the device-tree blob if the loader passed one.
pub fn init(
    bi: &BootInfo,
    map: &MemoryMap<'_>,
    back: Option<PhysRange>,
    dt: Option<PhysRange>,
) -> Result<(), &'static str> {
    let (mut res, mut n) = boot_reservations(bi, dt);
    if let Some(back) = back
        && n < res.len()
    {
        res[n] = back;
        n += 1;
    }

    let plan0 = frame_layout(map, &res[..n]).map_err(|_| "frame layout failed")?;
    let mut generous = plan0;
    generous.regions = plan0.regions.saturating_add(1);
    let meta = place_metadata(map, &res[..n], &generous)
        .map_err(|_| "frame layout failed")?
        .ok_or("no memory for frame metadata")?;
    if n >= res.len() {
        return Err("too many memory reservations");
    }
    res[n] = meta;
    n += 1;

    let plan = frame_layout(map, &res[..n]).map_err(|_| "frame layout failed")?;
    let table_bytes = plan
        .regions
        .checked_mul(core::mem::size_of::<Region>())
        .ok_or("frame metadata size overflows")?;
    if table_bytes
        .checked_add(plan.bitmap_bytes)
        .ok_or("frame metadata size overflows")? as u64
        > meta.size
    {
        return Err("frame metadata does not fit in its reserved frames");
    }

    // SAFETY: `meta` is a reserved run of usable RAM, identity-mapped, and nothing else
    // refers to it. The slices live for the rest of the kernel's life (`'static`).
    let region_buf: &'static mut [Region] =
        unsafe { core::slice::from_raw_parts_mut(meta.base as *mut Region, plan.regions) };
    region_buf.fill(Region::default());
    // SAFETY: the bitmap immediately follows the region table inside the same reserved run.
    let bitmap: &'static mut [u8] = unsafe {
        core::slice::from_raw_parts_mut(
            (meta.base + table_bytes as u64) as *mut u8,
            plan.bitmap_bytes,
        )
    };
    bitmap.fill(0);

    // Never place metadata on top of the live memory map or the kernel image.
    let map_range = PhysRange {
        base: bi.memory_map.buffer.base,
        size: bi.memory_map.buffer.size,
    };
    if ranges_overlap(&meta, &map_range) || reservations_overlap(&meta, &res[..n.saturating_sub(1)])
    {
        kprintln!(
            "memory: metadata at {:#x}..{:#x} overlaps a reservation",
            meta.base,
            meta.end().unwrap_or(meta.base)
        );
        return Err("frame metadata overlaps a reserved range");
    }
    let frames = match zelqa_frames::init(map, &res[..n], region_buf, bitmap) {
        Ok(f) => f,
        Err(e) => {
            kprintln!("memory: frame init error: {e:?}");
            return Err("frame allocator init failed");
        }
    };
    // Map every conventional frame before the heap or a test writes to one (D27).
    // SAFETY: boot CPU, exceptions masked, firmware still identity-maps the kernel image.
    unsafe {
        crate::arch::switch_to_identity_map(
            crate::log::serial_mmio_base(),
            // Every kind that is real memory: loader, boot and runtime services,
            // conventional, ACPI reclaim and NVS. Not reserved or MMIO.
            map.iter()
                .filter(|d| matches!(d.kind, 1..=7 | 9 | 10))
                .filter_map(|d| Some((d.phys_start, d.phys_end()?))),
            (bi.framebuffer.memory.base, bi.framebuffer.memory.size),
        )?
    };

    let heap = Heap::new(frames, IdentityMem);
    let base = bi.kernel_image.size + back.map_or(0, |b| b.size);
    BASE_BYTES.store(base, core::sync::atomic::Ordering::Release);
    *MEMORY.lock() = Some(MemorySystem { heap });
    // Keep this line stable: exact MiB counts belong in tests, not in the boot log
    // (the screen-log golden must not depend on the firmware's memory map).
    kprintln!("memory: heap online");
    Ok(())
}

fn ranges_overlap(a: &PhysRange, b: &PhysRange) -> bool {
    match (a.end(), b.end()) {
        (Some(ae), Some(be)) => a.size != 0 && b.size != 0 && a.base < be && b.base < ae,
        _ => false,
    }
}

fn reservations_overlap(meta: &PhysRange, res: &[PhysRange]) -> bool {
    res.iter().any(|r| ranges_overlap(meta, r))
}

/// `test=alloc`: mixed heap allocations plus a 90 % sweep of free frames, with pattern checks
/// and counters that must return to their start values.
pub fn test_alloc() -> Result<(), &'static str> {
    if !is_online() {
        return Err("heap is not online");
    }
    // Prove `GlobalAlloc` without holding the heap lock across the Vec operations.
    {
        extern crate alloc;
        use alloc::vec::Vec;
        let mut v: Vec<u64> = Vec::new();
        v.push(0x1111_2222);
        v.push(0x3333_4444);
        if v.as_slice() != [0x1111_2222, 0x3333_4444] {
            return Err("GlobalAlloc Vec failed");
        }
        v.resize(1024, 7);
        if v.iter().skip(2).any(|&x| x != 7) {
            return Err("GlobalAlloc resize failed");
        }
    }

    with_heap(run_alloc_checks).ok_or("heap is not online")?
}

fn run_alloc_checks(h: &mut Heap<'static, IdentityMem>) -> Result<(), &'static str> {
    if h.stats().user_objects != 0 {
        return Err("heap leaked after Vec drop");
    }
    let start_free = h.frames().free_frames();
    kprintln!(
        "alloc: {} MiB free at start",
        (start_free * FRAME_SIZE) >> 20
    );
    if start_free < (64 << 20) / FRAME_SIZE {
        return Err("too little free RAM for the alloc test");
    }

    mixed_heap_test(h, start_free)?;
    frame_sweep_test(h, start_free)?;
    kprintln!("alloc: counters returned to {start_free} free frames");
    Ok(())
}

fn mixed_heap_test(
    h: &mut Heap<'static, IdentityMem>,
    start_free: u64,
) -> Result<(), &'static str> {
    let layouts = [
        Layout::from_size_align(16, 16).map_err(|_| "layout")?,
        Layout::from_size_align(100, 8).map_err(|_| "layout")?,
        Layout::from_size_align(3000, 16).map_err(|_| "layout")?,
        Layout::from_size_align(64, 64).map_err(|_| "layout")?,
    ];
    let mut ptrs = [0u64; 32];
    let mut lays = [layouts[0]; 32];
    for i in 0..32 {
        let ly = layouts[i % layouts.len()];
        let p = h.allocate(ly).map_err(|_| "heap alloc failed")?;
        let want = (p ^ 0xA5A5_A5A5_5A5A_5A5A) as u8;
        h.memory()
            .with_mut(p, ly.size(), |b| {
                for x in b.iter_mut() {
                    *x = want;
                }
            })
            .ok_or("cannot write heap object")?;
        ptrs[i] = p;
        lays[i] = ly;
    }
    for i in 0..32 {
        let p = ptrs[i];
        let ly = lays[i];
        let want = (p ^ 0xA5A5_A5A5_5A5A_5A5A) as u8;
        h.memory()
            .with(p, ly.size(), |b| {
                if b.iter().any(|&x| x != want) {
                    Err("heap pattern mismatch")
                } else {
                    Ok(())
                }
            })
            .ok_or("cannot read heap object")??;
        h.deallocate(p, ly).map_err(|_| "heap free failed")?;
    }
    if h.stats().user_objects != 0 || h.stats().held_frames() != 0 {
        return Err("heap counters did not return to zero");
    }
    if h.frames().free_frames() != start_free {
        return Err("frame counters did not recover after the heap test");
    }
    Ok(())
}

fn frame_sweep_test(
    h: &mut Heap<'static, IdentityMem>,
    start_free: u64,
) -> Result<(), &'static str> {
    const MAGIC: u64 = 0x5449_4E44_5246_5231; // "ZELQAFR1"
    let want = start_free * 9 / 10;
    let mut head = 0u64;
    let mut count = 0u64;
    while count < want {
        let p = h
            .frames_mut()
            .alloc()
            .map_err(|_| "frame alloc failed during the 90% sweep")?;
        h.memory()
            .with_mut(p, FRAME_SIZE as usize, |page| {
                page[0..8].copy_from_slice(&head.to_le_bytes());
                page[8..16].copy_from_slice(&(p ^ MAGIC).to_le_bytes());
                let last = FRAME_SIZE as usize - 8;
                page[last..].copy_from_slice(&p.to_le_bytes());
            })
            .ok_or("cannot write frame pattern")?;
        head = p;
        count += 1;
    }
    kprintln!(
        "alloc: held {} frames (~{} MiB, 90% of free)",
        count,
        (count * FRAME_SIZE) >> 20
    );
    if h.frames().used_frames() < want {
        return Err("did not reach 90% of free RAM");
    }

    let mut seen = 0u64;
    let mut cur = head;
    while cur != 0 {
        let mut prev = 0u64;
        h.memory()
            .with(
                cur,
                FRAME_SIZE as usize,
                |page| -> Result<(), &'static str> {
                    let mut a = [0u8; 8];
                    a.copy_from_slice(&page[0..8]);
                    prev = u64::from_le_bytes(a);
                    a.copy_from_slice(&page[8..16]);
                    if u64::from_le_bytes(a) != cur ^ MAGIC {
                        return Err("frame pattern mismatch (header)");
                    }
                    a.copy_from_slice(&page[FRAME_SIZE as usize - 8..]);
                    if u64::from_le_bytes(a) != cur {
                        return Err("frame pattern mismatch (tail)");
                    }
                    Ok(())
                },
            )
            .ok_or("cannot read frame")??;
        h.frames_mut().free(cur).map_err(|_| "frame free failed")?;
        cur = prev;
        seen += 1;
    }
    if seen != count {
        return Err("frame list length mismatch");
    }
    if h.frames().free_frames() != start_free {
        return Err("frame counters did not return to start values");
    }
    Ok(())
}
