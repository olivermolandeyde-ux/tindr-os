// SPDX-License-Identifier: Apache-2.0
//! Page-table mapper for Tindr.
//!
//! One architecture-neutral API ([`Mapper`]) walks either x86-64 4-level tables or
//! AArch64 4 KiB-granule 4-level tables. Leaves may be 4 KiB, 2 MiB or 1 GiB. The
//! crate is `no_std` and never touches physical memory itself: a [`Pages`] backend
//! allocates table frames and reads or writes PTE slots. Host tests use a simulated
//! backend; the kernel uses the frame allocator. A direct map of physical memory
//! lives at [`DIRECT_OFFSET`] (M3 T4).
//!
//! W^X is a kernel policy, not a mapper rule: the mapper will install any combination
//! of [`Flags`] so a test can prove that a write to a read-only page and an execute
//! from a data page both fault.
//!
//! Decision D28.
#![no_std]

#[cfg(test)]
extern crate std;

pub mod arch;

use core::marker::PhantomData;

pub use arch::{AArch64, X86_64};

/// 4 KiB, the smallest leaf and the size of every table frame.
pub const PAGE_4K: u64 = 0x1000;
/// 2 MiB block / large page.
pub const PAGE_2M: u64 = 0x20_0000;
/// 1 GiB block / huge page.
pub const PAGE_1G: u64 = 0x4000_0000;
/// Entries in one table (4 KiB / 8 bytes).
pub const ENTRIES: usize = 512;

/// Virtual offset of the direct map of physical memory (D38). This is the start
/// of the x86-64 canonical higher half; AArch64 uses the same number so a
/// physical address has one high virtual alias on both machines (TTBR1, T1SZ=16).
pub const DIRECT_OFFSET: u64 = 0xFFFF_8000_0000_0000;

/// Largest physical address that still has a high virtual alias. One past this
/// would overflow the 48-bit high half (`DIRECT_OFFSET + pa` wraps).
pub const DIRECT_PA_MAX: u64 = 0x0000_7FFF_FFFF_FFFF;

/// High virtual address of `pa` in the direct map, if `pa` fits.
pub fn virt_from_phys(pa: u64) -> Option<u64> {
    if pa > DIRECT_PA_MAX {
        None
    } else {
        Some(DIRECT_OFFSET + pa)
    }
}

/// Physical address that `va` aliases, if `va` is in the direct map.
pub fn phys_from_virt(va: u64) -> Option<u64> {
    va.checked_sub(DIRECT_OFFSET)
}

/// Leaf size that can be installed at one walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PageSize {
    Size4K,
    Size2M,
    Size1G,
}

impl PageSize {
    /// Size in bytes.
    pub const fn bytes(self) -> u64 {
        match self {
            Self::Size4K => PAGE_4K,
            Self::Size2M => PAGE_2M,
            Self::Size1G => PAGE_1G,
        }
    }

    /// Table level that holds this leaf (0 is the root, 3 is the 4 KiB table).
    pub const fn level(self) -> u32 {
        match self {
            Self::Size4K => 3,
            Self::Size2M => 2,
            Self::Size1G => 1,
        }
    }

    /// Recognised leaf sizes only.
    pub const fn from_bytes(n: u64) -> Option<Self> {
        match n {
            PAGE_4K => Some(Self::Size4K),
            PAGE_2M => Some(Self::Size2M),
            PAGE_1G => Some(Self::Size1G),
            _ => None,
        }
    }
}

/// Access and memory type for a leaf. A present mapping is always readable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub write: bool,
    pub execute: bool,
    pub user: bool,
    /// Uncacheable / device-nGnRnE (attribute index 1 on AArch64, PWT+PCD on x86).
    pub device: bool,
}

impl Flags {
    /// Kernel data: read-write, no execute, normal memory.
    pub const KERNEL_DATA: Self = Self {
        write: true,
        execute: false,
        user: false,
        device: false,
    };
    /// Kernel code: read-execute, no write, normal memory.
    pub const KERNEL_CODE: Self = Self {
        write: false,
        execute: true,
        user: false,
        device: false,
    };
    /// Kernel read-only data: no write, no execute, normal memory.
    pub const KERNEL_RO: Self = Self {
        write: false,
        execute: false,
        user: false,
        device: false,
    };
    /// MMIO (framebuffer, UART, interrupt controller).
    pub const DEVICE: Self = Self {
        write: true,
        execute: false,
        user: false,
        device: true,
    };
    /// User code: read-execute, no write, unprivileged.
    pub const USER_CODE: Self = Self {
        write: false,
        execute: true,
        user: true,
        device: false,
    };
    /// User data / stack: read-write, no execute, unprivileged.
    pub const USER_DATA: Self = Self {
        write: true,
        execute: false,
        user: true,
        device: false,
    };
    /// User read-only data (string table).
    pub const USER_RO: Self = Self {
        write: false,
        execute: false,
        user: true,
        device: false,
    };
}

/// A decoded slot in a page table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Empty,
    Table {
        pa: u64,
    },
    Leaf {
        pa: u64,
        size: PageSize,
        flags: Flags,
    },
    /// Present but not a well-formed table or leaf for this level.
    Invalid,
}

/// Encoding of one page-table format.
pub trait Format: Copy + core::fmt::Debug + Eq {
    const NAME: &'static str;
    /// Virtual-address bits in the translated region (48 for both machines).
    const VA_BITS: u32;

    fn va_ok(va: u64) -> bool;
    fn encode_table(next_pa: u64) -> u64;
    fn encode_leaf(pa: u64, size: PageSize, flags: Flags) -> u64;
    fn decode(pte: u64, level: u32) -> Entry;
}

/// Physical memory used for page *tables* (not for the pages being mapped).
pub trait Pages {
    fn alloc_frame(&mut self) -> Result<u64, MapError>;
    fn free_frame(&mut self, pa: u64);
    fn read_u64(&self, pa: u64) -> Option<u64>;
    fn write_u64(&mut self, pa: u64, value: u64) -> bool;
}

/// Why a mapping could not be installed. The tables are left unchanged, except that
/// intermediate tables allocated for this call may stay (they are empty and reusable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    OutOfMemory,
    Unaligned,
    InvalidVa,
    AlreadyMapped,
    NotMapped,
    Corrupt,
    Backend,
}

/// Why an unmap or translate through an existing tree failed.
pub type UnmapError = MapError;

/// A resolved virtual address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Translation {
    pub va_base: u64,
    pub pa_base: u64,
    pub offset: u64,
    pub size: PageSize,
    pub flags: Flags,
}

impl Translation {
    /// Physical address that corresponds to the queried virtual address.
    pub fn pa(self) -> u64 {
        self.pa_base + self.offset
    }
}

/// Architecture-neutral mapper over a [`Pages`] backend.
#[derive(Debug)]
pub struct Mapper<F, P> {
    root: u64,
    pages: P,
    _format: PhantomData<F>,
}

impl<F: Format, P: Pages> Mapper<F, P> {
    /// Allocates a zeroed root table.
    pub fn new(mut pages: P) -> Result<Self, MapError> {
        let root = pages.alloc_frame()?;
        Ok(Self {
            root,
            pages,
            _format: PhantomData,
        })
    }

    /// Physical address of the root table (CR3 / TTBR0, without control bits).
    pub fn root(&self) -> u64 {
        self.root
    }

    /// One 8-byte slot of the root table. `index` is 0..512.
    pub fn read_root_slot(&self, index: usize) -> Result<u64, MapError> {
        self.read_table_slot(self.root, index)
    }

    /// Overwrites one root slot. Used to share kernel page tables with a Task.
    pub fn write_root_slot(&mut self, index: usize, value: u64) -> Result<(), MapError> {
        self.write_table_slot(self.root, index, value)
    }

    /// One 8-byte slot of any table frame this backend can read.
    pub fn read_table_slot(&self, table: u64, index: usize) -> Result<u64, MapError> {
        if index >= ENTRIES || table == 0 {
            return Err(MapError::InvalidVa);
        }
        self.pages
            .read_u64(table + (index as u64) * 8)
            .ok_or(MapError::Backend)
    }

    /// Overwrites one slot of a table frame.
    pub fn write_table_slot(
        &mut self,
        table: u64,
        index: usize,
        value: u64,
    ) -> Result<(), MapError> {
        if index >= ENTRIES || table == 0 {
            return Err(MapError::InvalidVa);
        }
        if self.pages.write_u64(table + (index as u64) * 8, value) {
            Ok(())
        } else {
            Err(MapError::Backend)
        }
    }

    /// Copies root slots `[start, end)` from `src` into `self`.
    ///
    /// The copied slots share `src`'s child tables. `self` must not free those
    /// frames. Both mappers must read and write the same physical memory for the
    /// shared tables to be walked from `self`.
    pub fn copy_root_slots(
        &mut self,
        src: &Self,
        start: usize,
        end: usize,
    ) -> Result<(), MapError> {
        if start > end || end > ENTRIES {
            return Err(MapError::InvalidVa);
        }
        for i in start..end {
            let value = src.read_root_slot(i)?;
            self.write_root_slot(i, value)?;
        }
        Ok(())
    }

    pub fn pages(&self) -> &P {
        &self.pages
    }

    pub fn pages_mut(&mut self) -> &mut P {
        &mut self.pages
    }

    /// Installs one leaf. `va` and `pa` must be aligned to `size`.
    pub fn map(&mut self, va: u64, pa: u64, size: PageSize, flags: Flags) -> Result<(), MapError> {
        check_align(va, pa, size)?;
        if !F::va_ok(va) || !F::va_ok(va.saturating_add(size.bytes().saturating_sub(1))) {
            return Err(MapError::InvalidVa);
        }
        self.walk_install(va, pa, size, flags)
    }

    /// Maps `[va, va+len)` with the largest leaves that fit, starting at `pa`.
    pub fn map_range(&mut self, va: u64, pa: u64, len: u64, flags: Flags) -> Result<(), MapError> {
        if !va.is_multiple_of(PAGE_4K)
            || !pa.is_multiple_of(PAGE_4K)
            || !len.is_multiple_of(PAGE_4K)
        {
            return Err(MapError::Unaligned);
        }
        if len == 0 {
            return Ok(());
        }
        let mut off = 0u64;
        let mut done: u64 = 0;
        while off < len {
            let cur_va = va + off;
            let cur_pa = pa + off;
            let left = len - off;
            let size = if cur_va.is_multiple_of(PAGE_1G)
                && cur_pa.is_multiple_of(PAGE_1G)
                && left >= PAGE_1G
            {
                PageSize::Size1G
            } else if cur_va.is_multiple_of(PAGE_2M)
                && cur_pa.is_multiple_of(PAGE_2M)
                && left >= PAGE_2M
            {
                PageSize::Size2M
            } else {
                PageSize::Size4K
            };
            if let Err(e) = self.map(cur_va, cur_pa, size, flags) {
                let _ = self.unmap_span(va, done);
                return Err(e);
            }
            off += size.bytes();
            done += size.bytes();
        }
        Ok(())
    }

    /// Replaces a 2 MiB or 1 GiB leaf that covers `va` with 4 KiB leaves of the
    /// same physical pages and flags, so one page can change protection without
    /// the rest of the block.
    pub fn split_to_4k(&mut self, va: u64) -> Result<(), MapError> {
        let found = self.translate(va).ok_or(MapError::NotMapped)?;
        match found.size {
            PageSize::Size4K => Ok(()),
            PageSize::Size2M => self.replace_with_smaller(found, PageSize::Size4K),
            PageSize::Size1G => {
                self.replace_with_smaller(found, PageSize::Size2M)?;
                self.split_to_4k(va)
            }
        }
    }

    fn replace_with_smaller(
        &mut self,
        found: Translation,
        child: PageSize,
    ) -> Result<(), MapError> {
        let count = (found.size.bytes() / child.bytes()) as usize;
        let table = self.pages.alloc_frame()?;
        for i in 0..count {
            let pa = found.pa_base + i as u64 * child.bytes();
            let slot = table + (i as u64) * 8;
            if !self
                .pages
                .write_u64(slot, F::encode_leaf(pa, child, found.flags))
            {
                self.pages.free_frame(table);
                return Err(MapError::Backend);
            }
        }
        if self
            .install_table_over_leaf(found.va_base, found.size, table)
            .is_err()
        {
            self.pages.free_frame(table);
            return Err(MapError::Backend);
        }
        Ok(())
    }

    fn install_table_over_leaf(
        &mut self,
        va_base: u64,
        size: PageSize,
        table_pa: u64,
    ) -> Result<(), MapError> {
        let leaf_level = size.level();
        let mut parent = self.root;
        for level in 0..leaf_level {
            let idx = index(va_base, level);
            let slot = parent + (idx as u64) * 8;
            let pte = self.pages.read_u64(slot).ok_or(MapError::Backend)?;
            match F::decode(pte, level) {
                Entry::Table { pa } => parent = pa,
                _ => return Err(MapError::Corrupt),
            }
        }
        let idx = index(va_base, leaf_level);
        let slot = parent + (idx as u64) * 8;
        let pte = self.pages.read_u64(slot).ok_or(MapError::Backend)?;
        match F::decode(pte, leaf_level) {
            Entry::Leaf { size: got, .. } if got == size => {
                if self.pages.write_u64(slot, F::encode_table(table_pa)) {
                    Ok(())
                } else {
                    Err(MapError::Backend)
                }
            }
            _ => Err(MapError::Corrupt),
        }
    }

    /// Removes the leaf that covers `va` (any address inside the leaf is accepted).
    /// Empty tables under the root are freed. The mapped physical page is not freed.
    pub fn unmap(&mut self, va: u64) -> Result<Translation, MapError> {
        if !F::va_ok(va) {
            return Err(MapError::InvalidVa);
        }
        let found = self.translate(va).ok_or(MapError::NotMapped)?;
        self.clear_leaf(found.va_base, found.size)?;
        self.reclaim_towards_root(found.va_base, found.size);
        Ok(found)
    }

    /// Changes the access flags of the leaf that covers `va`, in place: the slot goes
    /// from one valid entry to another in a single write, with the same physical page
    /// and size, so the address is never unmapped. This is the only safe way to change
    /// the protection of memory the caller itself may be using (unmap-then-map leaves a
    /// window where a TLB miss faults). The caller invalidates the TLB afterwards.
    pub fn protect(&mut self, va: u64, flags: Flags) -> Result<Translation, MapError> {
        if !F::va_ok(va) {
            return Err(MapError::InvalidVa);
        }
        let found = self.translate(va).ok_or(MapError::NotMapped)?;
        let mut table = self.root;
        let leaf_level = found.size.level();
        for level in 0..=leaf_level {
            let slot = table + (index(found.va_base, level) as u64) * 8;
            let pte = self.pages.read_u64(slot).ok_or(MapError::Backend)?;
            match F::decode(pte, level) {
                Entry::Table { pa } if level < leaf_level => table = pa,
                Entry::Leaf { pa, size, .. } if level == leaf_level && size == found.size => {
                    if !self.pages.write_u64(slot, F::encode_leaf(pa, size, flags)) {
                        return Err(MapError::Backend);
                    }
                    return Ok(Translation { flags, ..found });
                }
                _ => return Err(MapError::Corrupt),
            }
        }
        Err(MapError::Corrupt)
    }

    /// Resolves `va` if a leaf covers it.
    pub fn translate(&self, va: u64) -> Option<Translation> {
        if !F::va_ok(va) {
            return None;
        }
        let mut table = self.root;
        for level in 0..=3 {
            let idx = index(va, level);
            let slot = table + (idx as u64) * 8;
            let pte = self.pages.read_u64(slot)?;
            match F::decode(pte, level) {
                Entry::Empty => return None,
                Entry::Invalid => return None,
                Entry::Table { pa } => {
                    if level == 3 {
                        return None;
                    }
                    table = pa;
                }
                Entry::Leaf { pa, size, flags } => {
                    if size.level() != level {
                        return None;
                    }
                    let va_base = va & !(size.bytes() - 1);
                    return Some(Translation {
                        va_base,
                        pa_base: pa,
                        offset: va - va_base,
                        size,
                        flags,
                    });
                }
            }
        }
        None
    }

    /// The first leaf whose base is at or after `from` and below `limit`, in address
    /// order. Both bounds are low-half addresses (below 2^47). Empty table slots are
    /// skipped whole, so walking a sparse address space is cheap.
    pub fn next_leaf(&self, from: u64, limit: u64) -> Option<Translation> {
        self.next_leaf_in(self.root, 0, 0, from, limit.min(1 << 47))
    }

    fn next_leaf_in(
        &self,
        table: u64,
        level: u32,
        base: u64,
        from: u64,
        limit: u64,
    ) -> Option<Translation> {
        let shift = 12 + 9 * (3 - level);
        // Slots wholly below `from` cannot hold a leaf based at or after it, except the
        // one that contains `from`, whose sub-table is searched with the same bound.
        let first = from.saturating_sub(base) >> shift;
        for idx in first..ENTRIES as u64 {
            let entry_base = base + (idx << shift);
            if entry_base >= limit {
                return None;
            }
            let pte = self.pages.read_u64(table + idx * 8)?;
            match F::decode(pte, level) {
                Entry::Table { pa } if level < 3 => {
                    if let Some(t) = self.next_leaf_in(pa, level + 1, entry_base, from, limit) {
                        return Some(t);
                    }
                }
                Entry::Leaf { pa, size, flags } if size.level() == level && entry_base >= from => {
                    return Some(Translation {
                        va_base: entry_base,
                        pa_base: pa,
                        offset: 0,
                        size,
                        flags,
                    });
                }
                _ => {}
            }
        }
        None
    }

    /// Frees every table frame, including the root. Mapped physical pages are left alone.
    pub fn dismantle(mut self) -> P {
        let root = self.root;
        self.free_table_tree(root, 0);
        self.pages
    }

    fn walk_install(
        &mut self,
        va: u64,
        pa: u64,
        size: PageSize,
        flags: Flags,
    ) -> Result<(), MapError> {
        let leaf_level = size.level();
        let mut table = self.root;
        for level in 0..=leaf_level {
            let idx = index(va, level);
            let slot = table + (idx as u64) * 8;
            let pte = self.pages.read_u64(slot).ok_or(MapError::Backend)?;
            if level == leaf_level {
                return match F::decode(pte, level) {
                    Entry::Empty => {
                        let leaf = F::encode_leaf(pa, size, flags);
                        if self.pages.write_u64(slot, leaf) {
                            Ok(())
                        } else {
                            Err(MapError::Backend)
                        }
                    }
                    Entry::Invalid => Err(MapError::Corrupt),
                    _ => Err(MapError::AlreadyMapped),
                };
            }
            match F::decode(pte, level) {
                Entry::Empty => {
                    let next = self.pages.alloc_frame()?;
                    let encoded = F::encode_table(next);
                    if !self.pages.write_u64(slot, encoded) {
                        self.pages.free_frame(next);
                        return Err(MapError::Backend);
                    }
                    table = next;
                }
                Entry::Table { pa: next } => table = next,
                Entry::Leaf { .. } => return Err(MapError::AlreadyMapped),
                Entry::Invalid => return Err(MapError::Corrupt),
            }
        }
        Err(MapError::Corrupt)
    }

    fn clear_leaf(&mut self, va_base: u64, size: PageSize) -> Result<(), MapError> {
        let mut table = self.root;
        let leaf_level = size.level();
        for level in 0..=leaf_level {
            let idx = index(va_base, level);
            let slot = table + (idx as u64) * 8;
            let pte = self.pages.read_u64(slot).ok_or(MapError::Backend)?;
            match F::decode(pte, level) {
                Entry::Table { pa } if level < leaf_level => table = pa,
                Entry::Leaf { size: got, .. } if level == leaf_level && got == size => {
                    if self.pages.write_u64(slot, 0) {
                        return Ok(());
                    }
                    return Err(MapError::Backend);
                }
                Entry::Empty => return Err(MapError::NotMapped),
                Entry::Invalid => return Err(MapError::Corrupt),
                _ => return Err(MapError::Corrupt),
            }
        }
        Err(MapError::Corrupt)
    }

    fn reclaim_towards_root(&mut self, va: u64, size: PageSize) {
        // Collect the path of tables, then free from the leaf's parent up if empty.
        let leaf_level = size.level();
        let mut path: [u64; 4] = [0; 4];
        let mut depth = 0u32;
        let mut table = self.root;
        path[0] = table;
        for level in 0..leaf_level {
            let idx = index(va, level);
            let slot = table + (idx as u64) * 8;
            let Some(pte) = self.pages.read_u64(slot) else {
                return;
            };
            match F::decode(pte, level) {
                Entry::Table { pa } => {
                    depth = level + 1;
                    path[depth as usize] = pa;
                    table = pa;
                }
                _ => return,
            }
        }
        for level in (1..=depth).rev() {
            let table = path[level as usize];
            if !table_is_empty(&self.pages, table) {
                return;
            }
            let parent = path[(level - 1) as usize];
            let idx = index(va, level - 1);
            let slot = parent + (idx as u64) * 8;
            if !self.pages.write_u64(slot, 0) {
                return;
            }
            self.pages.free_frame(table);
        }
    }

    fn unmap_span(&mut self, va: u64, len: u64) -> Result<(), MapError> {
        let mut off = 0;
        while off < len {
            let t = self.unmap(va + off)?;
            off += t.size.bytes() - t.offset;
        }
        Ok(())
    }

    fn free_table_tree(&mut self, table: u64, level: u32) {
        if level < 3 {
            for i in 0..ENTRIES {
                let slot = table + (i as u64) * 8;
                let Some(pte) = self.pages.read_u64(slot) else {
                    continue;
                };
                if let Entry::Table { pa } = F::decode(pte, level) {
                    self.free_table_tree(pa, level + 1);
                }
            }
        }
        self.pages.free_frame(table);
    }
}

fn check_align(va: u64, pa: u64, size: PageSize) -> Result<(), MapError> {
    let n = size.bytes();
    if va.is_multiple_of(n) && pa.is_multiple_of(n) {
        Ok(())
    } else {
        Err(MapError::Unaligned)
    }
}

fn index(va: u64, level: u32) -> usize {
    let shift = 12 + 9 * (3 - level);
    ((va >> shift) & 0x1ff) as usize
}

fn table_is_empty<P: Pages>(pages: &P, table: u64) -> bool {
    for i in 0..ENTRIES {
        match pages.read_u64(table + (i as u64) * 8) {
            Some(0) => {}
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::vec::Vec;

    /// Simulated physical memory: only table frames are stored.
    #[derive(Debug)]
    struct Sim {
        frames: BTreeMap<u64, [u8; PAGE_4K as usize]>,
        next: u64,
        live: usize,
        cap: usize,
    }

    impl Sim {
        fn new() -> Self {
            Self {
                frames: BTreeMap::new(),
                next: 0x1000_0000,
                live: 0,
                cap: 64,
            }
        }

        fn with_cap(cap: usize) -> Self {
            Self { cap, ..Self::new() }
        }
    }

    impl Pages for Sim {
        fn alloc_frame(&mut self) -> Result<u64, MapError> {
            if self.live >= self.cap {
                return Err(MapError::OutOfMemory);
            }
            let pa = self.next;
            self.next += PAGE_4K;
            self.frames.insert(pa, [0; PAGE_4K as usize]);
            self.live += 1;
            Ok(pa)
        }

        fn free_frame(&mut self, pa: u64) {
            assert!(self.frames.remove(&pa).is_some(), "double-free of {pa:#x}");
            self.live -= 1;
        }

        fn read_u64(&self, pa: u64) -> Option<u64> {
            let base = pa & !0xfff;
            let off = (pa & 0xfff) as usize;
            let frame = self.frames.get(&base)?;
            let bytes = frame.get(off..off + 8)?;
            Some(u64::from_le_bytes(bytes.try_into().ok()?))
        }

        fn write_u64(&mut self, pa: u64, value: u64) -> bool {
            let base = pa & !0xfff;
            let off = (pa & 0xfff) as usize;
            let Some(frame) = self.frames.get_mut(&base) else {
                return false;
            };
            let Some(slot) = frame.get_mut(off..off + 8) else {
                return false;
            };
            slot.copy_from_slice(&value.to_le_bytes());
            true
        }
    }

    fn mapper<F: Format>() -> Mapper<F, Sim> {
        Mapper::new(Sim::new()).expect("root")
    }

    fn all_flag_combos() -> Vec<Flags> {
        let mut out = Vec::new();
        for write in [false, true] {
            for execute in [false, true] {
                for user in [false, true] {
                    for device in [false, true] {
                        out.push(Flags {
                            write,
                            execute,
                            user,
                            device,
                        });
                    }
                }
            }
        }
        out
    }

    fn check_sizes<F: Format>() {
        let mut m = mapper::<F>();
        let cases = [
            (0x2000u64, 0x8000_2000u64, PageSize::Size4K),
            (0x20_0000, 0x8020_0000, PageSize::Size2M),
            (0x4000_0000, 0xC000_0000, PageSize::Size1G),
        ];
        for (va, pa, size) in cases {
            m.map(va, pa, size, Flags::KERNEL_DATA).expect("map");
            let t = m.translate(va).expect("translate base");
            assert_eq!(t.va_base, va);
            assert_eq!(t.pa_base, pa);
            assert_eq!(t.offset, 0);
            assert_eq!(t.size, size);
            assert_eq!(t.flags, Flags::KERNEL_DATA);
            let mid = va + size.bytes() / 2;
            let tm = m.translate(mid).expect("translate mid");
            assert_eq!(tm.va_base, va);
            assert_eq!(tm.pa(), pa + size.bytes() / 2);
            let un = m.unmap(mid).expect("unmap from mid");
            assert_eq!(un.va_base, va);
            assert!(m.translate(va).is_none());
            assert!(m.translate(mid).is_none());
        }
        let live = m.pages().live;
        let pages = m.dismantle();
        assert_eq!(pages.live, 0, "dismantle must free every table");
        assert!(live >= 1);
    }

    fn check_permissions<F: Format>() {
        let mut m = mapper::<F>();
        let mut va = PAGE_4K;
        for flags in all_flag_combos() {
            m.map(va, 0x8000_0000 + va, PageSize::Size4K, flags)
                .expect("map combo");
            let t = m.translate(va).expect("tr");
            assert_eq!(t.flags, flags, "{}", F::NAME);
            va += PAGE_4K;
        }
        // Named W^X policy flags encode as intended.
        m.map(
            0x1000_0000,
            0x9000_0000,
            PageSize::Size4K,
            Flags::KERNEL_CODE,
        )
        .unwrap();
        m.map(
            0x1000_1000,
            0x9000_1000,
            PageSize::Size4K,
            Flags::KERNEL_DATA,
        )
        .unwrap();
        let code = m.translate(0x1000_0000).unwrap();
        let data = m.translate(0x1000_1000).unwrap();
        assert!(!code.flags.write && code.flags.execute);
        assert!(data.flags.write && !data.flags.execute);
        let _ = m.dismantle();
    }

    fn check_conflicts<F: Format>() {
        let mut m = mapper::<F>();
        m.map(0x2000, 0x8000_2000, PageSize::Size4K, Flags::KERNEL_DATA)
            .unwrap();
        assert_eq!(
            m.map(0x2000, 0x8000_3000, PageSize::Size4K, Flags::KERNEL_DATA),
            Err(MapError::AlreadyMapped)
        );
        // A 2 MiB leaf must not hide a 4 KiB mapping already in that window.
        assert_eq!(
            m.map(0, 0x8000_0000, PageSize::Size2M, Flags::KERNEL_DATA),
            Err(MapError::AlreadyMapped)
        );
        m.unmap(0x2000).unwrap();
        m.map(0, 0x8000_0000, PageSize::Size2M, Flags::KERNEL_DATA)
            .unwrap();
        assert_eq!(
            m.map(0x2000, 0x8000_2000, PageSize::Size4K, Flags::KERNEL_DATA),
            Err(MapError::AlreadyMapped)
        );
        assert_eq!(m.unmap(0x10_0000_0000), Err(MapError::NotMapped));
        let _ = m.dismantle();
    }

    fn check_alignment_and_va<F: Format>() {
        let mut m = mapper::<F>();
        assert_eq!(
            m.map(0x100, 0x8000_0000, PageSize::Size4K, Flags::KERNEL_DATA),
            Err(MapError::Unaligned)
        );
        assert_eq!(
            m.map(0, 0x8000_0100, PageSize::Size4K, Flags::KERNEL_DATA),
            Err(MapError::Unaligned)
        );
        assert_eq!(
            m.map(0x1000, 0x8000_0000, PageSize::Size2M, Flags::KERNEL_DATA),
            Err(MapError::Unaligned)
        );
        // The 48-bit gap (non-canonical on x86, between TTBR0 and TTBR1 on AArch64).
        let bad = 0x0001_0000_0000_0000;
        assert!(!F::va_ok(bad), "{} should reject {bad:#x}", F::NAME);
        assert_eq!(
            m.map(bad, 0, PageSize::Size4K, Flags::KERNEL_DATA),
            Err(MapError::InvalidVa)
        );
        assert!(m.translate(bad).is_none());
        let _ = m.dismantle();
    }

    fn check_range_and_reclaim<F: Format>() {
        let mut m = mapper::<F>();
        // 2 MiB + 8 KiB, starting 8 KiB before a 2 MiB boundary, so the edges are 4 KiB.
        let va = PAGE_2M - 2 * PAGE_4K;
        let pa = 0xA000_0000 - 2 * PAGE_4K;
        let len = 2 * PAGE_4K + PAGE_2M + 2 * PAGE_4K;
        m.map_range(va, pa, len, Flags::KERNEL_RO).expect("range");
        // Two 4K, one 2M, two 4K.
        let sizes = [
            (va, PageSize::Size4K),
            (va + PAGE_4K, PageSize::Size4K),
            (PAGE_2M, PageSize::Size2M),
            (PAGE_2M + PAGE_2M, PageSize::Size4K),
            (PAGE_2M + PAGE_2M + PAGE_4K, PageSize::Size4K),
        ];
        for (v, size) in sizes {
            let t = m.translate(v).expect("leaf");
            assert_eq!(t.size, size, "va={v:#x} on {}", F::NAME);
            assert_eq!(t.pa_base, pa + (v - va));
            assert_eq!(t.flags, Flags::KERNEL_RO);
        }
        let live_after_map = m.pages().live;
        for (v, _) in sizes {
            m.unmap(v).unwrap();
        }
        // Only the root should remain once every leaf is gone.
        assert_eq!(
            m.pages().live,
            1,
            "empty tables must be freed on {} (live {live_after_map} -> {})",
            F::NAME,
            m.pages().live
        );
        assert!(m.translate(va).is_none());
        let _ = m.dismantle();
    }

    fn check_out_of_memory<F: Format>() {
        // Root plus a few tables; a deep 4K map needs root + L1 + L2 + L3 = 4 frames.
        let mut m: Mapper<F, Sim> = Mapper::new(Sim::with_cap(3)).expect("root");
        assert_eq!(
            m.map(0x2000, 0x8000_2000, PageSize::Size4K, Flags::KERNEL_DATA),
            Err(MapError::OutOfMemory)
        );
        // A 2 MiB leaf only needs root + L1 + L2 = 3, which fits.
        m.map(0, 0x8000_0000, PageSize::Size2M, Flags::KERNEL_DATA)
            .expect("2M should fit in 3 frames");
        let _ = m.dismantle();
    }

    fn check_range_rollback<F: Format>() {
        let mut m = mapper::<F>();
        m.map(0x2000, 0x8000_2000, PageSize::Size4K, Flags::KERNEL_DATA)
            .unwrap();
        // A range that would overwrite the existing leaf must fail and undo earlier leaves.
        let err = m.map_range(0, 0x9000_0000, 0x4000, Flags::KERNEL_RO);
        assert_eq!(err, Err(MapError::AlreadyMapped));
        assert!(m.translate(0).is_none(), "rolled back");
        assert!(m.translate(0x1000).is_none(), "rolled back");
        let t = m.translate(0x2000).unwrap();
        assert_eq!(t.pa_base, 0x8000_2000);
        assert_eq!(t.flags, Flags::KERNEL_DATA);
        let _ = m.dismantle();
    }

    fn check_next_leaf<F: Format>() {
        let mut m = mapper::<F>();
        assert!(m.next_leaf(0, u64::MAX).is_none(), "{}", F::NAME);
        // Sparse on purpose: three leaf sizes, far apart, mapped out of order.
        let leaves = [
            (0x4000_0000u64, PageSize::Size1G, Flags::KERNEL_DATA),
            (0x9000u64, PageSize::Size4K, Flags::DEVICE),
            (0x40_0000_0000u64, PageSize::Size4K, Flags::USER_CODE),
            (0x60_0000u64, PageSize::Size2M, Flags::KERNEL_RO),
        ];
        for (va, size, flags) in leaves {
            m.map(va, va, size, flags).expect("map");
        }
        let mut got = Vec::new();
        let mut from = 0;
        while let Some(t) = m.next_leaf(from, u64::MAX) {
            assert_eq!(m.translate(t.va_base), Some(t), "{}", F::NAME);
            got.push((t.va_base, t.size, t.flags));
            from = t.va_base + t.size.bytes();
        }
        let mut want = leaves.to_vec();
        want.sort_by_key(|l| l.0);
        assert_eq!(got, want, "{}", F::NAME);
        // A start inside a leaf skips it; the limit is exclusive.
        assert_eq!(m.next_leaf(0x9001, u64::MAX).unwrap().va_base, 0x60_0000);
        assert_eq!(
            m.next_leaf(0x4000_0001, u64::MAX).unwrap().va_base,
            0x40_0000_0000
        );
        assert!(m.next_leaf(0x4000_0001, 0x40_0000_0000).is_none());
        assert!(m.next_leaf(0x40_0000_1000, u64::MAX).is_none());
    }

    /// Records every write to a page-table slot, to prove `protect` never clears one.
    #[derive(Debug)]
    struct Spy {
        sim: Sim,
        writes: Vec<(u64, u64)>,
    }

    impl Pages for Spy {
        fn alloc_frame(&mut self) -> Result<u64, MapError> {
            self.sim.alloc_frame()
        }
        fn free_frame(&mut self, pa: u64) {
            self.sim.free_frame(pa)
        }
        fn read_u64(&self, pa: u64) -> Option<u64> {
            self.sim.read_u64(pa)
        }
        fn write_u64(&mut self, pa: u64, value: u64) -> bool {
            self.writes.push((pa, value));
            self.sim.write_u64(pa, value)
        }
    }

    fn check_protect<F: Format>() {
        let spy = Spy {
            sim: Sim::new(),
            writes: Vec::new(),
        };
        let mut m = Mapper::<F, Spy>::new(spy).expect("root");
        for (va, size) in [(0x5000u64, PageSize::Size4K), (0x40_0000, PageSize::Size2M)] {
            m.map(va, 0x8000_0000 + va, size, Flags::KERNEL_DATA)
                .unwrap();
            m.pages_mut().writes.clear();
            let t = m.protect(va + 8, Flags::KERNEL_RO).expect("protect");
            assert_eq!(t.flags, Flags::KERNEL_RO, "{}", F::NAME);
            let now = m.translate(va).unwrap();
            assert_eq!(
                (now.pa_base, now.size, now.flags),
                (0x8000_0000 + va, size, Flags::KERNEL_RO)
            );
            // One write, straight to the new valid entry: never a cleared slot in between.
            let writes = &m.pages().writes;
            assert_eq!(writes.len(), 1, "{}", F::NAME);
            assert!(matches!(
                F::decode(writes[0].1, size.level()),
                Entry::Leaf { .. }
            ));
        }
        assert_eq!(
            m.protect(0x9000, Flags::KERNEL_RO),
            Err(MapError::NotMapped)
        );
    }

    #[test]
    fn protect_changes_flags_without_unmapping_on_both_formats() {
        check_protect::<X86_64>();
        check_protect::<AArch64>();
    }

    #[test]
    fn next_leaf_walks_in_order_on_both_formats() {
        check_next_leaf::<X86_64>();
        check_next_leaf::<AArch64>();
    }

    #[test]
    fn sizes_on_both_formats() {
        check_sizes::<X86_64>();
        check_sizes::<AArch64>();
    }

    #[test]
    fn permissions_round_trip_on_both_formats() {
        check_permissions::<X86_64>();
        check_permissions::<AArch64>();
    }

    #[test]
    fn conflicts_on_both_formats() {
        check_conflicts::<X86_64>();
        check_conflicts::<AArch64>();
    }

    #[test]
    fn alignment_and_invalid_va_on_both_formats() {
        check_alignment_and_va::<X86_64>();
        check_alignment_and_va::<AArch64>();
    }

    #[test]
    fn range_and_table_reclaim_on_both_formats() {
        check_range_and_reclaim::<X86_64>();
        check_range_and_reclaim::<AArch64>();
    }

    #[test]
    fn out_of_memory_on_both_formats() {
        check_out_of_memory::<X86_64>();
        check_out_of_memory::<AArch64>();
    }

    #[test]
    fn range_rollback_on_both_formats() {
        check_range_rollback::<X86_64>();
        check_range_rollback::<AArch64>();
    }

    fn check_direct_map<F: Format>() {
        assert_eq!(virt_from_phys(0), Some(DIRECT_OFFSET));
        assert_eq!(phys_from_virt(DIRECT_OFFSET), Some(0));
        assert_eq!(phys_from_virt(DIRECT_OFFSET + 0x1000), Some(0x1000));
        assert_eq!(
            virt_from_phys(DIRECT_PA_MAX),
            Some(DIRECT_OFFSET + DIRECT_PA_MAX)
        );
        assert!(virt_from_phys(DIRECT_PA_MAX + 1).is_none());
        assert!(phys_from_virt(DIRECT_OFFSET - 1).is_none());
        assert!(
            F::va_ok(DIRECT_OFFSET),
            "{} must accept the direct map",
            F::NAME
        );
        assert!(F::va_ok(DIRECT_OFFSET + DIRECT_PA_MAX));

        let mut m = mapper::<F>();
        let pa = 0x4000_0000u64;
        let len = PAGE_2M + 2 * PAGE_4K;
        m.map_range(pa, pa, len, Flags::KERNEL_DATA).unwrap();
        let hi = virt_from_phys(pa).unwrap();
        m.map_range(hi, pa, len, Flags::KERNEL_DATA).unwrap();

        for off in [0, PAGE_4K, PAGE_2M, PAGE_2M + PAGE_4K] {
            let lo = m.translate(pa + off).expect("identity");
            let hv = m.translate(hi + off).expect("high alias");
            assert_eq!(lo.pa(), pa + off, "identity pa on {}", F::NAME);
            assert_eq!(hv.pa(), pa + off, "high pa on {}", F::NAME);
            assert_eq!(lo.flags, Flags::KERNEL_DATA);
            assert_eq!(hv.flags, Flags::KERNEL_DATA);
        }
        // A 2 MiB leaf at the 2 MiB-aligned start, 4 KiB leaves for the tail.
        assert_eq!(m.translate(pa).unwrap().size, PageSize::Size2M);
        assert_eq!(m.translate(hi + PAGE_2M).unwrap().size, PageSize::Size4K);

        m.unmap(pa).unwrap();
        assert!(
            m.translate(pa).is_none(),
            "unmapping identity leaves the high alias"
        );
        assert_eq!(m.translate(hi).unwrap().pa(), pa);
        m.unmap(hi).unwrap();
        assert!(m.translate(hi).is_none());

        let pa2 = 0x8000_0000u64;
        let hi2 = virt_from_phys(pa2).unwrap();
        m.map(pa2, pa2, PageSize::Size4K, Flags::KERNEL_CODE)
            .unwrap();
        m.map(hi2, pa2, PageSize::Size4K, Flags::KERNEL_CODE)
            .unwrap();
        assert!(m.translate(hi2).unwrap().flags.execute);
        assert!(!m.translate(hi2).unwrap().flags.write);
        let _ = m.dismantle();
    }

    #[test]
    fn direct_map_on_both_formats() {
        check_direct_map::<X86_64>();
        check_direct_map::<AArch64>();
    }

    #[test]
    fn copy_root_slots_copies_the_raw_entries() {
        let mut src = mapper::<X86_64>();
        src.map(0x1000, 0x8000_1000, PageSize::Size4K, Flags::USER_DATA)
            .unwrap();
        let slot = src.read_root_slot(0).unwrap();
        assert_ne!(slot, 0, "mapping a low address fills root slot 0");
        let mut dst = mapper::<X86_64>();
        assert_eq!(dst.read_root_slot(0).unwrap(), 0);
        dst.copy_root_slots(&src, 0, 1).unwrap();
        assert_eq!(dst.read_root_slot(0).unwrap(), slot);
        assert_eq!(dst.read_root_slot(1).unwrap(), 0);
        assert!(dst.copy_root_slots(&src, 3, 2).is_err());
    }

    #[test]
    fn fuzz_matches_oracle_on_both_formats() {
        fuzz::<X86_64>();
        fuzz::<AArch64>();
    }

    fn fuzz<F: Format>() {
        let mut m = mapper::<F>();
        let mut oracle: BTreeMap<u64, (u64, PageSize, Flags)> = BTreeMap::new();
        let mut rng = 0xC0FF_EE00_u64;
        let mut next = || {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            rng
        };
        for step in 0..400 {
            let op = (next() >> 8) % 5;
            match op {
                0 | 1 => {
                    // Prefer 4K; occasionally a 2M. Keep everything in the first 8 MiB.
                    let huge = (next() % 7) == 0;
                    let size = if huge {
                        PageSize::Size2M
                    } else {
                        PageSize::Size4K
                    };
                    let n = size.bytes();
                    let va = (next() % (8 * PAGE_2M)) & !(n - 1);
                    let pa = 0x8000_0000 + va;
                    let flags = Flags {
                        write: next() % 2 == 0,
                        execute: next() % 2 == 0,
                        user: false,
                        device: next() % 5 == 0,
                    };
                    let got = m.map(va, pa, size, flags);
                    let conflict = overlaps(&oracle, va, size);
                    match (got, conflict) {
                        (Ok(()), false) => {
                            oracle.insert(va, (pa, size, flags));
                        }
                        (Err(MapError::AlreadyMapped), true) => {}
                        (Ok(()), true) => panic!("{} step {step}: map hid an overlap", F::NAME),
                        (Err(e), false) => {
                            panic!(
                                "{} step {step}: map failed with {e:?} and no overlap",
                                F::NAME
                            )
                        }
                        (Err(e), true) => {
                            panic!("{} step {step}: expected AlreadyMapped, got {e:?}", F::NAME)
                        }
                    }
                }
                2 => {
                    let va = (next() % (8 * PAGE_2M)) & !0xfff;
                    let got = m.unmap(va);
                    if let Some((base, _)) = covering(&oracle, va) {
                        let t = got.expect("oracle had a leaf");
                        assert_eq!(t.va_base, base);
                        oracle.remove(&base);
                    } else {
                        assert_eq!(got, Err(MapError::NotMapped));
                    }
                }
                _ => {
                    let va = (next() % (8 * PAGE_2M)) & !0xfff;
                    let got = m.translate(va);
                    if let Some((base, (pa, size, flags))) = covering(&oracle, va) {
                        let t = got.expect("oracle had a leaf");
                        assert_eq!(t.va_base, base);
                        assert_eq!(t.pa_base, pa);
                        assert_eq!(t.size, size);
                        assert_eq!(t.flags, flags);
                        assert_eq!(t.pa(), pa + (va - base));
                    } else {
                        assert!(got.is_none(), "{} ghost translation at {va:#x}", F::NAME);
                    }
                }
            }
        }
        // Tear down whatever remains and demand no leaked tables.
        let keys: Vec<u64> = oracle.keys().copied().collect();
        for va in keys {
            m.unmap(va).expect("teardown");
        }
        assert_eq!(
            m.pages().live,
            1,
            "{} leaked tables after fuzz teardown",
            F::NAME
        );
        let _ = m.dismantle();
    }

    #[test]
    fn split_keeps_the_rest_of_a_2mb_leaf() {
        fn check<F: Format>() {
            let mut m = mapper::<F>();
            m.map(0, 0, PageSize::Size2M, Flags::KERNEL_DATA).unwrap();
            m.split_to_4k(0x8000).unwrap();
            let page = m.translate(0x8000).unwrap();
            assert_eq!(page.size, PageSize::Size4K);
            assert_eq!(page.pa_base, 0x8000);
            assert!(!page.flags.execute);
            m.protect(0x8000, Flags::KERNEL_CODE).unwrap();
            assert!(m.translate(0x8000).unwrap().flags.execute);
            let neighbor = m.translate(0).unwrap();
            assert_eq!(neighbor.size, PageSize::Size4K);
            assert!(!neighbor.flags.execute);
            assert_eq!(neighbor.pa_base, 0);
        }
        check::<X86_64>();
        check::<AArch64>();
    }

    fn overlaps(oracle: &BTreeMap<u64, (u64, PageSize, Flags)>, va: u64, size: PageSize) -> bool {
        let end = va + size.bytes();
        oracle.iter().any(|(ova, (_, os, _))| {
            let oend = *ova + os.bytes();
            va < oend && *ova < end
        })
    }

    fn covering(
        oracle: &BTreeMap<u64, (u64, PageSize, Flags)>,
        va: u64,
    ) -> Option<(u64, (u64, PageSize, Flags))> {
        oracle
            .iter()
            .find(|(ova, (_, os, _))| va >= **ova && va < **ova + os.bytes())
            .map(|(ova, v)| (*ova, *v))
    }
}
