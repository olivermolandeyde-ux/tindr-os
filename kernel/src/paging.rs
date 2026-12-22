// SPDX-License-Identifier: Apache-2.0
//! Builds the kernel's own tables, jumps to the higher half, and drops the low
//! identity of the kernel image (D29, D38, D41).
//!
//! RAM is mapped read-write no-execute at the identity and again at
//! [`zelqa_paging::DIRECT_OFFSET`]; kernel PT_LOAD segments are remapped with W^X
//! (and GNU_RELRO as read-only, since the loader already applied relocations); the
//! framebuffer, UART and interrupt-controller windows are device memory at their
//! physical addresses and at the high alias. After the jump to the high alias,
//! every ELF `RELATIVE` relocation is lifted by `DIRECT_OFFSET` (D41) so absolute
//! pointers in `.data` / RELRO refer to the high alias. The low identity of the
//! kernel image is then unmapped.

use crate::kprintln;
use crate::memory;
use crate::trap;
use core::ptr;
use zelqa_bootinfo::BootInfo;
use zelqa_efi::memmap::{MemoryMap, kind};
use zelqa_elf::{Elf, Machine, pt};
use zelqa_frames::{FRAME_SIZE, PhysRange};
use zelqa_paging::{DIRECT_OFFSET, Flags, MapError, Mapper, PAGE_4K, Pages, virt_from_phys};

#[cfg(target_arch = "x86_64")]
type Format = zelqa_paging::X86_64;
#[cfg(target_arch = "aarch64")]
type Format = zelqa_paging::AArch64;

const GNU_RELRO: u32 = 0x6474e552;
const MAX_HOLES: usize = 16;
const MAX_SEGMENTS: usize = 16;

/// Device MMIO windows discovered from firmware tables (MADT, HPET, DT, UART).
const MAX_DEVICES: usize = 16;
/// A conservative map size when a table names a base but not a length (4 KiB).
const DEVICE_PAGE: u64 = PAGE_4K;
const LAPIC_SIZE: u64 = 0x1000;
const IOAPIC_SIZE: u64 = 0x1000;
const HPET_SIZE: u64 = 0x1000;
const GICD_SIZE: u64 = 0x1_0000;
const GICC_SIZE: u64 = 0x2000;

#[derive(Debug)]
struct KernelPages;

/// The live page tables. On x86-64 `high` is `None` and the direct map lives in
/// `low` (one CR3). On AArch64 `high` is the TTBR1 root.
struct Tables {
    low: Mapper<Format, KernelPages>,
    high: Option<Mapper<Format, KernelPages>>,
}

/// Holds the live mapper so the tables are not forgotten in an un-tracked way.
static OWN_TABLES: crate::sync::SpinLock<Option<Tables>> = crate::sync::SpinLock::new(None);

impl Pages for KernelPages {
    fn alloc_frame(&mut self) -> Result<u64, MapError> {
        memory::alloc_raw_frame().ok_or(MapError::OutOfMemory)
    }

    fn free_frame(&mut self, pa: u64) {
        memory::free_raw_frame(pa);
    }

    fn read_u64(&self, pa: u64) -> Option<u64> {
        if pa == 0 {
            return None;
        }
        // SAFETY: `kpa` is the identity map before the higher-half jump and the direct
        // map after it. Both cover page-table frames.
        Some(unsafe { ptr::read_volatile(kpa(pa) as *const u64) })
    }

    fn write_u64(&mut self, pa: u64, value: u64) -> bool {
        if pa == 0 {
            return false;
        }
        // SAFETY: same as `read_u64`.
        unsafe { ptr::write_volatile(kpa(pa) as *mut u64, value) };
        true
    }
}

/// Set once the kernel runs from the higher half, so physical pointers use the direct map.
static HIGHER_HALF: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static EARLY_BI: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static KERNEL_ROOT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static KERNEL_HIGH_ROOT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Virtual address the kernel uses to touch physical frame `pa`.
pub fn kpa(pa: u64) -> u64 {
    if HIGHER_HALF.load(core::sync::atomic::Ordering::Acquire) {
        virt_from_phys(pa).unwrap_or(pa)
    } else {
        pa
    }
}

/// From here on, [`kpa`] returns the direct-map alias.
pub fn mark_higher_half() {
    HIGHER_HALF.store(true, core::sync::atomic::Ordering::Release);
}

/// Physical address of the `BootInfo` the higher-half continuation reads.
pub fn early_bi() -> u64 {
    EARLY_BI.load(core::sync::atomic::Ordering::Acquire)
}

/// Identity-maps RAM, the kernel (W^X) and device MMIO, then switches CR3 / TTBR0.
pub fn switch(
    bi: &BootInfo,
    map: &MemoryMap<'_>,
    devices: &[(u64, u64)],
) -> Result<(), &'static str> {
    if !memory::is_online() {
        return Err("heap is not online");
    }
    let low = Mapper::<Format, KernelPages>::new(KernelPages)
        .map_err(|_| "could not allocate a page-table root")?;
    let high = if cfg!(target_arch = "aarch64") {
        Some(
            Mapper::<Format, KernelPages>::new(KernelPages)
                .map_err(|_| "could not allocate a TTBR1 root")?,
        )
    } else {
        None
    };
    let mut tables = Tables { low, high };

    let (mut holes, mut nh) = kernel_holes(bi)?;
    let mut push_hole = |base: u64, size: u64| -> Result<(), &'static str> {
        if size == 0 || nh >= MAX_HOLES {
            return Ok(());
        }
        holes[nh] = PhysRange {
            base: page_down(base),
            size: align_up(size + (base & 0xfff), PAGE_4K),
        };
        nh += 1;
        Ok(())
    };
    if !bi.framebuffer.memory.is_empty() {
        push_hole(bi.framebuffer.memory.base, bi.framebuffer.memory.size)?;
    }
    for &(base, size) in devices {
        push_hole(base, size)?;
    }

    for d in map.iter() {
        let typ = d.kind;
        let base = d.phys_start;
        let pages = d.pages;
        let size = pages.saturating_mul(FRAME_SIZE);
        if size == 0 {
            continue;
        }
        let flags = match typ {
            kind::MMIO | kind::MMIO_PORT_SPACE => Flags::DEVICE,
            // Firmware runtime often keeps writable data in "Runtime Code" descriptors.
            // The kernel's W^X policy does not apply to firmware; ResetSystem must work.
            kind::RUNTIME_SERVICES_CODE | kind::PAL_CODE => Flags {
                write: true,
                execute: true,
                user: false,
                device: false,
            },
            kind::CONVENTIONAL
            | kind::LOADER_CODE
            | kind::LOADER_DATA
            | kind::BOOT_SERVICES_CODE
            | kind::BOOT_SERVICES_DATA
            | kind::RUNTIME_SERVICES_DATA
            | kind::ACPI_RECLAIM
            | kind::ACPI_NVS
            | kind::PERSISTENT => Flags::KERNEL_DATA,
            _ => continue,
        };
        if flags == Flags::KERNEL_DATA {
            map_with_holes(&mut tables, base, size, flags, &holes[..nh])?;
        } else {
            if flags.device {
                declare(base, size);
            }
            map_ok(&mut tables, base, size, flags)?;
        }
    }

    map_kernel_segments(&mut tables, bi)?;
    // The x86-64 AP startup trampoline runs from low physical memory before paging is on.
    // Drop any large identity leaf that covers it so the page can be executable.
    #[cfg(target_arch = "x86_64")]
    {
        unmap_window(
            &mut tables.low,
            crate::smp::TRAMPOLINE_PA,
            crate::smp::TRAMPOLINE_PA + PAGE_4K,
        );
        map_ok(
            &mut tables,
            crate::smp::TRAMPOLINE_PA,
            PAGE_4K,
            Flags {
                write: true,
                execute: true,
                user: false,
                device: false,
            },
        )?;
    }

    if !bi.framebuffer.memory.is_empty() {
        declare(bi.framebuffer.memory.base, bi.framebuffer.memory.size);
        map_device(
            &mut tables,
            bi.framebuffer.memory.base,
            align_up(bi.framebuffer.memory.size, PAGE_4K),
        )?;
    }
    for &(base, size) in devices {
        declare(base, size);
        map_device(&mut tables, base, size)?;
    }

    let low_root = tables.low.root();
    let high_root = tables.high.as_ref().map(|m| m.root()).unwrap_or(low_root);
    *OWN_TABLES.lock() = Some(tables);
    // SAFETY: the new tables identity-map the kernel, this stack, the UART and the
    // framebuffer, and also map them at DIRECT_OFFSET; the previous tables are still
    // active until this call.
    unsafe { crate::arch::activate_own_tables(low_root, high_root)? };
    KERNEL_ROOT.store(low_root, core::sync::atomic::Ordering::Release);
    KERNEL_HIGH_ROOT.store(high_root, core::sync::atomic::Ordering::Release);
    EARLY_BI.store(
        bi as *const BootInfo as u64,
        core::sync::atomic::Ordering::Release,
    );

    let stack = core::ptr::addr_of!(crate::BOOT_STACK) as u64;
    let stack_end = stack + crate::BOOT_STACK_SIZE as u64;
    // Does not return. The continuation runs on a fresh high stack and calls
    // [`finish_high`]; nothing on this stack is rewritten (D65).
    // SAFETY: both aliases of the kernel and this stack are mapped; interrupts are masked.
    unsafe { crate::arch::enter_higher_half(stack_end) }
}

/// Relocates the kernel and drops its low identity. Runs on the high stack (D65).
pub fn finish_high(bi: &BootInfo) -> Result<(), &'static str> {
    // Reload GDT/IDT/TSS or VBAR at the high addresses of the same tables.
    // SAFETY: still on the boot CPU, interrupts still masked, higher half is live.
    unsafe { crate::arch::init_exceptions() };
    {
        let mut guard = OWN_TABLES.lock();
        let tables = guard.as_mut().ok_or("page tables are not online")?;
        remap_relro(tables, bi, Flags::KERNEL_DATA)?;
    }
    crate::arch::flush_tlb();
    let _lifted = lift_kernel_relocs(bi)?;
    kprintln!("paging: lifted relocations to the higher half");
    {
        let mut guard = OWN_TABLES.lock();
        let tables = guard.as_mut().ok_or("page tables are not online")?;
        remap_relro(tables, bi, Flags::KERNEL_RO)?;
    }
    crate::arch::flush_tlb();
    // `image_range` reads BootInfo again. The boot stack was not scanned, so a
    // spilled copy of the physical image bound cannot have been rewritten (D48, D65).
    let (image_lo, image_hi) = image_range(bi);
    drop_low_kernel(image_lo, image_hi)?;
    Ok(())
}

/// The page-rounded physical range of the loaded kernel image.
///
/// The read is volatile on purpose: the compiler must not reuse a value it computed
/// (and spilled to the boot stack) before `enter_higher_half` rewrote that stack.
#[inline(never)]
fn image_range(bi: &BootInfo) -> (u64, u64) {
    // SAFETY: `bi` is a valid reference; a volatile read of a `Copy` field is a read.
    let image = unsafe { ptr::read_volatile(ptr::addr_of!(bi.kernel_image)) };
    let lo = page_down(image.base);
    let hi = lo + align_up(image.size + (image.base & 0xfff), PAGE_4K);
    (lo, hi)
}

/// Every physical window that may be mapped as device memory: the firmware-described
/// devices, the framebuffer, and the memory map's MMIO descriptors. `test=paging` checks
/// that no device mapping lies outside them.
static DECLARED: crate::sync::SpinLock<Declared> = crate::sync::SpinLock::new(Declared {
    windows: [(0, 0); MAX_DECLARED],
    n: 0,
    overflow: false,
});
const MAX_DECLARED: usize = 48;

struct Declared {
    windows: [(u64, u64); MAX_DECLARED],
    n: usize,
    overflow: bool,
}

/// Records `base..base+size` (page-rounded) as described by firmware.
fn declare(base: u64, size: u64) {
    let mut d = DECLARED.lock();
    if d.n >= MAX_DECLARED {
        d.overflow = true;
        return;
    }
    let start = page_down(base);
    let end = align_up(base.saturating_add(size), PAGE_4K);
    let n = d.n;
    d.windows[n] = (start, end);
    d.n = n + 1;
}

fn declared(start: u64, end: u64) -> bool {
    let d = DECLARED.lock();
    // Windows may touch (GICD next to GICC), so walk the range through them.
    let mut cur = start;
    while cur < end {
        match d.windows[..d.n].iter().find(|&&(s, e)| s <= cur && cur < e) {
            Some(&(_, e)) => cur = e,
            None => return false,
        }
    }
    true
}

/// Device MMIO bases and sizes discovered from firmware tables, never from a QEMU default.
pub struct FirmwareDevices {
    windows: [(u64, u64); MAX_DEVICES],
    n: usize,
}

impl FirmwareDevices {
    const fn new() -> Self {
        FirmwareDevices {
            windows: [(0, 0); MAX_DEVICES],
            n: 0,
        }
    }

    fn push(&mut self, base: u64, size: u64) -> Result<(), &'static str> {
        if base == 0 || size == 0 {
            return Ok(());
        }
        if self.n >= MAX_DEVICES {
            return Err("too many device MMIO windows");
        }
        // Skip a window we already have (same base).
        if self.windows[..self.n]
            .iter()
            .any(|&(b, _)| b == (base & !0xfff))
        {
            return Ok(());
        }
        self.windows[self.n] = (base & !0xfff, align_up(size + (base & 0xfff), PAGE_4K));
        self.n += 1;
        Ok(())
    }

    pub fn as_slice(&self) -> &[(u64, u64)] {
        &self.windows[..self.n]
    }
}

/// Collects device MMIO windows from the MADT, the HPET table, the device tree, and a
/// discovered UART. The framebuffer is mapped separately from BootInfo.
pub fn firmware_devices(
    bi: &BootInfo,
    acpi: Option<&zelqa_acpi::Acpi<'_, crate::phys::Identity<'_>>>,
    mem: &crate::phys::Identity<'_>,
    uart_mmio: Option<u64>,
) -> Result<FirmwareDevices, &'static str> {
    use zelqa_acpi::{Gas, MadtEntry, PhysMem as _};
    let mut dev = FirmwareDevices::new();
    if let Some(base) = uart_mmio {
        dev.push(base, DEVICE_PAGE)?;
    }
    if let Some(acpi) = acpi {
        if let Some(madt) = acpi.madt() {
            let lapic = madt.local_apic();
            if lapic != 0 {
                dev.push(lapic, LAPIC_SIZE)?;
            }
            for e in madt.entries() {
                match e {
                    MadtEntry::IoApic { address, .. } if address != 0 => {
                        dev.push(u64::from(address), IOAPIC_SIZE)?;
                    }
                    MadtEntry::Gicd { base, .. } if base != 0 => {
                        dev.push(base, GICD_SIZE)?;
                    }
                    MadtEntry::Gicc { base, gicr, .. } => {
                        if base != 0 {
                            dev.push(base, GICC_SIZE)?;
                        }
                        if gicr != 0 {
                            dev.push(gicr, 0x2_0000)?;
                        }
                    }
                    MadtEntry::Gicr { base, length, .. } if base != 0 => {
                        dev.push(base, u64::from(length).max(DEVICE_PAGE))?;
                    }
                    _ => {}
                }
            }
        }
        if let Some(h) = acpi.hpet()
            && h.address.space == Gas::SYSTEM_MEMORY
            && h.address.address != 0
        {
            dev.push(h.address.address, HPET_SIZE)?;
        }
        // PCIe ECAM: map the first buses of every MCFG entry so the kernel can
        // read config space for device discovery (M7 T3).
        if let Some(mcfg) = acpi.mcfg() {
            for e in mcfg.entries() {
                let buses = (u64::from(e.end_bus) - u64::from(e.start_bus) + 1).min(16);
                dev.push(e.base, buses << 20)?;
            }
        }
    }
    if bi.device_tree != 0
        && let Some(header) = mem.read(bi.device_tree, 40)
        && let Some(size) = zelqa_fdt::total_size(header)
        && let Some(bytes) = mem.read(bi.device_tree, size)
        && let Ok(fdt) = zelqa_fdt::Fdt::new(bytes)
        && let Ok(Some(ic)) = fdt.interrupt_controller()
    {
        let gicd_size = if ic.gicd_size == 0 {
            GICD_SIZE
        } else {
            ic.gicd_size
        };
        dev.push(ic.gicd, gicd_size)?;
        if let Some((base, size)) = ic.cpu_or_redist {
            dev.push(base, if size == 0 { GICC_SIZE } else { size })?;
        }
    }
    Ok(dev)
}

fn map_range(
    mapper: &mut Mapper<Format, KernelPages>,
    va: u64,
    pa: u64,
    len: u64,
    flags: Flags,
) -> Result<(), &'static str> {
    if len == 0 {
        return Ok(());
    }
    match mapper.map_range(va, pa, len, flags) {
        Ok(()) | Err(MapError::AlreadyMapped) => Ok(()),
        Err(MapError::OutOfMemory) => Err("out of frames for page tables"),
        Err(MapError::Unaligned) => Err("page-table range is not aligned"),
        Err(MapError::InvalidVa) => Err("page-table range is not a valid virtual address"),
        Err(_) => Err("page-table map failed"),
    }
}

fn map_ok(tables: &mut Tables, pa: u64, len: u64, flags: Flags) -> Result<(), &'static str> {
    if len == 0 {
        return Ok(());
    }
    let pa = pa & !0xfff;
    let end = align_up(pa.checked_add(len).ok_or("map range overflow")?, PAGE_4K);
    let len = end - pa;
    let hva = virt_from_phys(pa).ok_or("physical range is outside the direct map")?;
    map_range(&mut tables.low, pa, pa, len, flags)?;
    if let Some(high) = tables.high.as_mut() {
        map_range(high, hva, pa, len, flags)
    } else {
        map_range(&mut tables.low, hva, pa, len, flags)
    }
}

fn unmap_window(mapper: &mut Mapper<Format, KernelPages>, va: u64, end: u64) {
    let mut cur = va;
    while cur < end {
        if let Some(t) = mapper.translate(cur) {
            let _ = mapper.unmap(t.va_base);
            cur = t.va_base;
            continue;
        }
        cur = (cur + PAGE_4K).min(end);
    }
}

fn map_device(tables: &mut Tables, pa: u64, len: u64) -> Result<(), &'static str> {
    if len == 0 {
        return Ok(());
    }
    let pa = pa & !0xfff;
    let end = align_up(pa.checked_add(len).ok_or("map range overflow")?, PAGE_4K);
    unmap_window(&mut tables.low, pa, end);
    if let Some(hva) = virt_from_phys(pa) {
        let hend = hva + (end - pa);
        if let Some(high) = tables.high.as_mut() {
            unmap_window(high, hva, hend);
        } else {
            unmap_window(&mut tables.low, hva, hend);
        }
    }
    map_ok(tables, pa, end - pa, Flags::DEVICE)
}

fn map_with_holes(
    tables: &mut Tables,
    base: u64,
    size: u64,
    flags: Flags,
    holes: &[PhysRange],
) -> Result<(), &'static str> {
    let end = base.checked_add(size).ok_or("map range overflow")?;
    let mut cur = base;
    // Holes are not necessarily sorted; walk by repeatedly taking the next overlap.
    while cur < end {
        let mut next_hole = end;
        let mut hole_end = end;
        let mut found = false;
        for h in holes {
            let Some(he) = h.end() else { continue };
            if he <= cur || h.base >= end || h.size == 0 {
                continue;
            }
            let hs = h.base.max(cur);
            if !found || hs < next_hole {
                next_hole = hs;
                hole_end = he.min(end);
                found = true;
            }
        }
        if cur < next_hole {
            map_ok(tables, cur, next_hole - cur, flags)?;
        }
        cur = if found {
            hole_end.max(cur + PAGE_4K)
        } else {
            end
        };
    }
    Ok(())
}

fn kernel_holes(bi: &BootInfo) -> Result<([PhysRange; MAX_HOLES], usize), &'static str> {
    let mut holes = [PhysRange::EMPTY; MAX_HOLES];
    let mut n = 0;
    let mut push = |r: PhysRange| -> Result<(), &'static str> {
        if r.is_empty() {
            return Ok(());
        }
        if n >= MAX_HOLES {
            return Err("too many kernel segments");
        }
        holes[n] = r;
        n += 1;
        Ok(())
    };
    // The whole image (covers tails between PT_LOAD alignments, e.g. 64 KiB on AArch64).
    push(PhysRange {
        base: bi.kernel_image.base & !0xfff,
        size: align_up(
            bi.kernel_image.size + (bi.kernel_image.base & 0xfff),
            PAGE_4K,
        ),
    })?;
    Ok((holes, n))
}

fn map_kernel_segments(tables: &mut Tables, bi: &BootInfo) -> Result<(), &'static str> {
    let (loads, nloads, relro, nrelro, _bias) = parse_kernel(bi)?;
    for &(base, size, mut flags) in loads.iter().take(nloads) {
        if flags.write {
            // Trim GNU_RELRO pages out of a writable load and map them read-only.
            let mut cur = base;
            let end = base + size;
            while cur < end {
                if let Some((rs, re)) = relro[..nrelro]
                    .iter()
                    .filter_map(|r| overlap(cur, end, r.base, r.end().unwrap_or(r.base)))
                    .min_by_key(|(s, _)| *s)
                {
                    if cur < rs {
                        map_ok(tables, cur, rs - cur, flags)?;
                    }
                    let mut ro = Flags::KERNEL_RO;
                    if flags.execute {
                        ro = Flags::KERNEL_CODE; // should not happen; keep X if the load was X
                    }
                    map_ok(tables, rs, re - rs, ro)?;
                    cur = re;
                } else {
                    map_ok(tables, cur, end - cur, flags)?;
                    cur = end;
                }
            }
        } else {
            if flags.execute {
                flags = Flags::KERNEL_CODE;
            } else {
                flags = Flags::KERNEL_RO;
            }
            map_ok(tables, base, size, flags)?;
        }
    }
    Ok(())
}

fn overlap(a: u64, ae: u64, b: u64, be: u64) -> Option<(u64, u64)> {
    let s = a.max(b);
    let e = ae.min(be);
    (s < e).then_some((s, e))
}

type KernelLayout = (
    [(u64, u64, Flags); MAX_SEGMENTS],
    usize,
    [PhysRange; MAX_SEGMENTS],
    usize,
    u64,
);

fn parse_kernel(bi: &BootInfo) -> Result<KernelLayout, &'static str> {
    let size = usize::try_from(bi.kernel_image.size).map_err(|_| "kernel image is too large")?;
    if size == 0 {
        return Err("kernel image is empty");
    }
    // SAFETY: the loader placed the image at this range and it is still identity-mapped.
    let bytes = unsafe { core::slice::from_raw_parts(bi.kernel_image.base as *const u8, size) };
    let machine = if cfg!(target_arch = "x86_64") {
        Machine::X86_64
    } else {
        Machine::Aarch64
    };
    let elf = Elf::parse(bytes, machine).map_err(|_| "could not parse the loaded kernel ELF")?;
    let bias = bi.kernel_image.base.wrapping_sub(elf.image_base());
    let mut loads = [(0, 0, Flags::KERNEL_DATA); MAX_SEGMENTS];
    let mut nloads = 0usize;
    let mut relro = [PhysRange::EMPTY; MAX_SEGMENTS];
    let mut nrelro = 0usize;
    for s in elf.segments() {
        let base = page_down(bias.wrapping_add(s.vaddr));
        let end = align_up(bias.wrapping_add(s.vaddr).saturating_add(s.memsz), PAGE_4K);
        if end <= base {
            continue;
        }
        if s.kind == pt::LOAD {
            if nloads >= MAX_SEGMENTS {
                return Err("too many PT_LOAD segments");
            }
            let flags = if s.flags & pt::FLAG_X != 0 {
                Flags::KERNEL_CODE
            } else if s.flags & pt::FLAG_W != 0 {
                Flags::KERNEL_DATA
            } else {
                Flags::KERNEL_RO
            };
            loads[nloads] = (base, end - base, flags);
            nloads += 1;
        } else if s.kind == GNU_RELRO {
            if nrelro >= MAX_SEGMENTS {
                return Err("too many GNU_RELRO segments");
            }
            relro[nrelro] = PhysRange {
                base,
                size: end - base,
            };
            nrelro += 1;
        }
    }
    if nloads == 0 {
        return Err("kernel ELF has no PT_LOAD segments");
    }
    Ok((loads, nloads, relro, nrelro, bias))
}

fn page_down(a: u64) -> u64 {
    a & !0xfff
}

fn align_up(a: u64, align: u64) -> u64 {
    a.div_ceil(align) * align
}

/// A tiny function in the executable segment; `test=paging` writes to it.
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn paging_code_target() {
    // SAFETY: a single nop, for a known instruction byte in .text.
    unsafe { core::arch::asm!("nop", options(nomem, nostack, preserves_flags)) };
}

/// Storage in a non-executable data page; filled with a `ret` gadget for `test=paging`.
#[repr(align(16))]
struct Gadget([u8; 16]);

static mut PAGING_DATA_GADGET: Gadget = Gadget([0; 16]);

/// Proves we are on our own tables: a write to a code page and an execute from a data page
/// both fault, then the test resumes and passes.
pub fn test_paging() -> Result<(), &'static str> {
    let code = paging_code_target as *const () as usize as *mut u8;
    let write = crate::arch::probe_write(code);
    let w = write.ok_or("write to a code page did not fault (W^X is not in force)")?;
    if !w.write || w.exec {
        return Err("the code-page fault was not a data write");
    }
    if w.addr != code as u64 {
        return Err("the code-page fault reported the wrong address");
    }

    // Aarch64 `ret` is 0xD65F03C0; x86 is a one-byte RET. Either is ignored if NX holds.
    let gadget = {
        // SAFETY: exclusive use by this test, before any execute is attempted.
        let g = unsafe { &mut *ptr::addr_of_mut!(PAGING_DATA_GADGET) };
        if cfg!(target_arch = "x86_64") {
            g.0[0] = 0xC3;
        } else {
            g.0[..4].copy_from_slice(&0xD65F_03C0u32.to_le_bytes());
        }
        g.0.as_ptr()
    };
    crate::arch::invalidate_page(gadget as u64);
    let exec = crate::arch::probe_exec(gadget);
    let e = exec.ok_or("execute from a data page did not fault (W^X is not in force)")?;
    if !e.exec || e.write {
        return Err("the data-page fault was not an instruction fetch");
    }
    // Instruction-fetch faults may report the gadget address (page-aligned or exact).
    let gpa = gadget as u64;
    if e.addr < (gpa & !0xfff) || e.addr >= gpa + 16 {
        return Err("the execute fault reported the wrong address");
    }
    let _ = trap::take();
    low_kernel_is_gone()?;
    device_maps_are_declared()
}

/// T5: the kernel's own data is writable through the high alias and faults at the low
/// (physical) address it was loaded at.
fn low_kernel_is_gone() -> Result<(), &'static str> {
    let high = ptr::addr_of_mut!(PAGING_DATA_GADGET) as u64;
    let low = zelqa_paging::phys_from_virt(high).ok_or("the kernel is not running high")?;
    if crate::arch::probe_write(high as *mut u8).is_some() {
        let _ = trap::take();
        return Err("a write to kernel data through the high alias faulted");
    }
    let f = crate::arch::probe_write(low as *mut u8)
        .ok_or("the low address of kernel data is still mapped")?;
    let _ = trap::take();
    if f.addr != low || f.exec {
        return Err("the low kernel fault reported the wrong access");
    }
    kprintln!("paging: kernel data at low {low:#x} faults; the high alias works");
    Ok(())
}

/// T2: every device mapping in the low half lies inside a window the firmware described,
/// and an address just outside every window is not mapped (so it cannot be touched).
fn device_maps_are_declared() -> Result<(), &'static str> {
    if DECLARED.lock().overflow {
        return Err("too many firmware windows to track");
    }
    let guard = OWN_TABLES.lock();
    let tables = guard.as_ref().ok_or("page tables are not online")?;
    let mut from = 0u64;
    let mut devices = 0u32;
    let mut probe = None;
    while let Some(t) = tables.low.next_leaf(from, USER_BASE) {
        let end = t.va_base.saturating_add(t.size.bytes());
        if t.flags.device {
            devices += 1;
            if !declared(t.va_base, end) {
                return Err("a device mapping lies outside every firmware-described window");
            }
            if probe.is_none() && tables.low.translate(end).is_none() && !declared(end, end + 1) {
                probe = Some(end);
            }
        }
        from = end;
    }
    drop(guard);
    if devices == 0 {
        return Err("no device mapping was found to check");
    }
    let hole = probe.ok_or("no undescribed page next to a device window")?;
    let f = crate::arch::probe_write(hole as *mut u8)
        .ok_or("an MMIO address the firmware never described is mapped")?;
    let _ = trap::take();
    if f.addr != hole {
        return Err("the undescribed-MMIO fault reported the wrong address");
    }
    if map_mmio(hole, PAGE_4K).is_ok() {
        return Err("map_mmio accepted a window the firmware never described");
    }
    kprintln!("paging: {devices} device mappings, all firmware-described; {hole:#x} is unmapped");
    Ok(())
}

/// Identity-maps `size` bytes of device MMIO at `base`, once the kernel's tables are live.
pub fn map_mmio(base: u64, size: u64) -> Result<(), &'static str> {
    if !declared(
        page_down(base),
        align_up(base.saturating_add(size), PAGE_4K),
    ) {
        return Err("this MMIO window was not described by firmware");
    }
    let mut guard = OWN_TABLES.lock();
    let tables = guard.as_mut().ok_or("page tables are not online")?;
    let start = base & !0xfff;
    if let Some(tr) = tables.low.translate(start)
        && tr.flags.device
        && tr.va_base <= start
    {
        let end = start.saturating_add((size + 0xfff) & !0xfff);
        if tr.va_base.saturating_add(tr.size.bytes()) >= end {
            return Ok(());
        }
    }
    map_device(tables, base, size)?;
    let mut a = base & !0xfff;
    let end = a.saturating_add((size + 0xfff) & !0xfff);
    while a < end {
        crate::arch::invalidate_page(a);
        if let Some(h) = virt_from_phys(a) {
            crate::arch::invalidate_page(h);
        }
        a = a.saturating_add(PAGE_4K);
    }
    Ok(())
}

/// Physical roots of the kernel's own page tables: (low/TTBR0, high/TTBR1).
#[cfg(target_arch = "aarch64")]
pub fn kernel_roots() -> (u64, u64) {
    (
        KERNEL_ROOT.load(core::sync::atomic::Ordering::Acquire),
        KERNEL_HIGH_ROOT.load(core::sync::atomic::Ordering::Acquire),
    )
}

/// Physical root of the low half (CR3 on x86-64, TTBR0 on AArch64).
pub fn kernel_root() -> u64 {
    KERNEL_ROOT.load(core::sync::atomic::Ordering::Acquire)
}

/// The start of the user half used in M3 (well above the identity map of RAM,
/// still a canonical low / TTBR0 address).
pub const USER_BASE: u64 = 0x0000_0040_0000_0000;
/// Bytes reserved for user text, strings, stacks and shared mappings.
/// 16 MiB, still inside one x86 PDPT slot above the identity map of RAM (D55).
pub const USER_SPAN: u64 = 512 << 20;

/// Maps `len` bytes of user memory at `va` to `pa` in the kernel address space (Task 0).
pub fn map_user(va: u64, pa: u64, len: u64, flags: Flags) -> Result<(), &'static str> {
    map_user_space(0, va, pa, len, flags)
}

/// Maps user memory into address space `space` (0 is the kernel's own tables).
pub fn map_user_space(
    space: usize,
    va: u64,
    pa: u64,
    len: u64,
    flags: Flags,
) -> Result<(), &'static str> {
    if !flags.user {
        return Err("map_user requires user flags");
    }
    if va < USER_BASE || va.saturating_add(len) > USER_BASE + USER_SPAN {
        return Err("user mapping is outside the user region");
    }
    let va = va & !0xfff;
    let pa = pa & !0xfff;
    let len = align_up(len, PAGE_4K);
    if space == 0 {
        let mut guard = OWN_TABLES.lock();
        let tables = guard.as_mut().ok_or("page tables are not online")?;
        map_user_in(&mut tables.low, va, pa, len, flags)?;
    } else {
        let mut spaces = SPACES.lock();
        let mapper = spaces
            .slots
            .get_mut(space - 1)
            .and_then(|s| s.as_mut())
            .ok_or("address space is not live")?;
        map_user_in(mapper, va, pa, len, flags)?;
    }
    if current_space() == space {
        let mut a = va;
        let end = va + len;
        while a < end {
            crate::arch::invalidate_page(a);
            a = a.saturating_add(PAGE_4K);
        }
    }
    Ok(())
}

/// Removes one user page. The physical frame is left allocated.
pub fn unmap_user_page(space: usize, va: u64) -> Result<(), &'static str> {
    let va = va & !0xfff;
    if space == 0 {
        let mut guard = OWN_TABLES.lock();
        let tables = guard.as_mut().ok_or("page tables are not online")?;
        tables
            .low
            .unmap(va)
            .map_err(|_| "could not unmap a user page")?;
    } else {
        let mut spaces = SPACES.lock();
        let mapper = spaces
            .slots
            .get_mut(space - 1)
            .and_then(|s| s.as_mut())
            .ok_or("address space is not live")?;
        mapper
            .unmap(va)
            .map_err(|_| "could not unmap a user page")?;
    }
    // The translation may be cached on another CPU that uses this space.
    shootdown_tlb();
    Ok(())
}

/// Removes `pages` user pages from `va` with one TLB shootdown at the end.
/// The frames are left allocated, so they must not be freed before this returns.
pub fn unmap_user_range(space: usize, va: u64, pages: u64) {
    if pages == 0 || space == 0 {
        for i in 0..pages {
            let _ = unmap_user_page(space, va + i * PAGE_4K);
        }
        return;
    }
    {
        let mut spaces = SPACES.lock();
        let Some(mapper) = spaces.slots.get_mut(space - 1).and_then(|s| s.as_mut()) else {
            return;
        };
        for i in 0..pages {
            let _ = mapper.unmap((va + i * PAGE_4K) & !0xfff);
        }
    }
    shootdown_tlb();
}

/// The current CPU's user address-space index (0 is the kernel's own tables).
pub fn current_space_id() -> u32 {
    current_space() as u32
}

static SHOOT_LOCK: crate::sync::IrqSpinLock<()> = crate::sync::IrqSpinLock::new(());
static TLB_GEN: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static TLB_ACK: [core::sync::atomic::AtomicU64; crate::smp::MAX_CPUS] =
    [const { core::sync::atomic::AtomicU64::new(0) }; crate::smp::MAX_CPUS];

/// Flushes this CPU's TLB and waits until every other online CPU has done the same.
pub fn shootdown_tlb() {
    let _g = SHOOT_LOCK.lock();
    let generation = TLB_GEN.fetch_add(1, core::sync::atomic::Ordering::AcqRel) + 1;
    let me = crate::smp::current_cpu();
    crate::arch::flush_tlb();
    TLB_ACK[me].store(generation, core::sync::atomic::Ordering::Release);
    crate::smp::send_ipi_all_others(crate::smp::TLB_VECTOR);
    let mask = crate::smp::online_mask() & !(1u32 << me);
    for (cpu, ack) in TLB_ACK.iter().enumerate() {
        if mask & (1u32 << cpu) == 0 {
            continue;
        }
        while ack.load(core::sync::atomic::Ordering::Acquire) < generation {
            core::hint::spin_loop();
        }
    }
}

/// Flushes this CPU and records that it has seen the latest shootdown, if it has
/// not already. Safe to call from an IPI handler and from a lock spin loop.
pub fn service_pending_tlb() {
    let generation = TLB_GEN.load(core::sync::atomic::Ordering::Acquire);
    if generation == 0 {
        return;
    }
    let cpu = crate::smp::current_cpu();
    if TLB_ACK[cpu].load(core::sync::atomic::Ordering::Acquire) < generation {
        crate::arch::flush_tlb();
        TLB_ACK[cpu].store(generation, core::sync::atomic::Ordering::Release);
    }
}

/// Called from the IPI handler on a target CPU.
pub fn on_tlb_ipi() {
    service_pending_tlb();
}

static TLB_PROBE_PHASE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static TLB_PROBE_VA: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static TLB_PROBE_ACK: [core::sync::atomic::AtomicU32; 2] =
    [const { core::sync::atomic::AtomicU32::new(0) }; 2];
static TLB_PROBE_VAL: [core::sync::atomic::AtomicU32; 2 * crate::smp::MAX_CPUS] =
    [const { core::sync::atomic::AtomicU32::new(0) }; 2 * crate::smp::MAX_CPUS];
/// Stage of the concurrent-shootdown check: 0 idle, 1 CPU 1 started, 2 finished.
static TLB_CONC_STAGE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Application CPUs sample the probe page when the TLB test asks them to.
pub fn ap_tlb_probe() {
    let phase = TLB_PROBE_PHASE.load(core::sync::atomic::Ordering::Acquire);
    if phase == 0 || phase > 3 {
        return;
    }
    let cpu = crate::smp::current_cpu();
    if phase == 3 {
        if cpu == 1
            && TLB_CONC_STAGE
                .compare_exchange(
                    0,
                    1,
                    core::sync::atomic::Ordering::AcqRel,
                    core::sync::atomic::Ordering::Acquire,
                )
                .is_ok()
        {
            shootdown_tlb();
            TLB_CONC_STAGE.store(2, core::sync::atomic::Ordering::Release);
        }
        return;
    }
    let round = (phase - 1) as usize;
    if cpu == 0 {
        return;
    }
    let bit = 1u32 << cpu;
    if TLB_PROBE_ACK[round].load(core::sync::atomic::Ordering::Acquire) & bit != 0 {
        return;
    }
    let va = TLB_PROBE_VA.load(core::sync::atomic::Ordering::Acquire);
    // The test maps `va` as a readable user page in space 0. Read it through
    // `user_copy` so SMAP/PAN does not fault the kernel-side probe.
    let mut bytes = [0u8; 4];
    if !crate::arch::user_copy(bytes.as_mut_ptr(), va as *const u8, 4) {
        return;
    }
    let val = u32::from_ne_bytes(bytes);
    TLB_PROBE_VAL[round * crate::smp::MAX_CPUS + cpu]
        .store(val, core::sync::atomic::Ordering::Release);
    TLB_PROBE_ACK[round].fetch_or(bit, core::sync::atomic::Ordering::AcqRel);
}

/// Changes a user page while every online CPU samples it, and checks that all of
/// them see the old value, then the new value after the shootdown.
pub fn test_tlb() -> Result<(), &'static str> {
    let n = crate::smp::cpu_count();
    if n < 4 {
        return Err("the TLB test needs four CPUs");
    }
    let old = crate::memory::alloc_raw_frame().ok_or("no frame for the old page")?;
    let new = crate::memory::alloc_raw_frame().ok_or("no frame for the new page")?;
    // SAFETY: both frames are freshly allocated and mapped in the direct map.
    unsafe {
        (kpa(old) as *mut u32).write_volatile(1);
        (kpa(new) as *mut u32).write_volatile(2);
    }
    let va = USER_BASE + 0x11_0000;
    map_user(va, old, PAGE_4K, Flags::USER_DATA)?;
    TLB_PROBE_VA.store(va, core::sync::atomic::Ordering::Release);

    for round in 0..2usize {
        TLB_PROBE_PHASE.store(round as u32 + 1, core::sync::atomic::Ordering::Release);
        crate::smp::send_ipi_all_others(crate::smp::IPI_VECTOR);
        let want_mask = crate::smp::online_mask() & !1u32;
        let start = crate::time::now();
        while TLB_PROBE_ACK[round].load(core::sync::atomic::Ordering::Acquire) & want_mask
            != want_mask
        {
            if crate::time::now().saturating_sub(start) > 1_000_000_000 {
                TLB_PROBE_PHASE.store(0, core::sync::atomic::Ordering::Release);
                return Err("an application CPU did not sample the TLB probe page");
            }
            core::hint::spin_loop();
        }
        let expected = if round == 0 { 1 } else { 2 };
        for cpu in 0..n {
            let slot = &TLB_PROBE_VAL[round * crate::smp::MAX_CPUS + cpu];
            let got = slot.load(core::sync::atomic::Ordering::Acquire);
            if cpu != 0 && got != expected {
                crate::log::serial_line(format_args!(
                    "tlb: round {round} cpu {cpu} got {got}, want {expected}"
                ));
                TLB_PROBE_PHASE.store(0, core::sync::atomic::Ordering::Release);
                return Err("a CPU kept a stale translation after the TLB shootdown");
            }
        }
        if round == 0 {
            TLB_PROBE_PHASE.store(0, core::sync::atomic::Ordering::Release);
            unmap_user_page(0, va)?;
            map_user(va, new, PAGE_4K, Flags::USER_DATA)?;
        }
    }
    TLB_PROBE_PHASE.store(0, core::sync::atomic::Ordering::Release);
    // Two CPUs shoot down at the same time while the boot CPU has interrupts
    // masked. A waiting CPU must answer the holder's shootdown (D80).
    let irq = crate::arch::irq_save();
    TLB_PROBE_PHASE.store(3, core::sync::atomic::Ordering::Release);
    crate::smp::send_ipi_all_others(crate::smp::IPI_VECTOR);
    let start = crate::time::now();
    while TLB_CONC_STAGE.load(core::sync::atomic::Ordering::Acquire) == 0 {
        if crate::time::now().saturating_sub(start) > 1_000_000_000 {
            crate::arch::irq_restore(irq);
            TLB_PROBE_PHASE.store(0, core::sync::atomic::Ordering::Release);
            return Err("CPU 1 did not start its shootdown");
        }
        core::hint::spin_loop();
    }
    shootdown_tlb();
    crate::arch::irq_restore(irq);
    let start = crate::time::now();
    while TLB_CONC_STAGE.load(core::sync::atomic::Ordering::Acquire) != 2 {
        if crate::time::now().saturating_sub(start) > 1_000_000_000 {
            TLB_PROBE_PHASE.store(0, core::sync::atomic::Ordering::Release);
            return Err("CPU 1 did not finish its shootdown");
        }
        core::hint::spin_loop();
    }
    TLB_PROBE_PHASE.store(0, core::sync::atomic::Ordering::Release);
    crate::log::serial_line(format_args!("tlb: concurrent shootdowns completed"));
    unmap_user_page(0, va)?;
    for cpu in 1..n {
        crate::log::serial_line(format_args!("tlb: cpu {cpu} saw 1 then 2"));
    }
    Ok(())
}

fn map_user_in<P: zelqa_paging::Pages>(
    mapper: &mut Mapper<Format, P>,
    va: u64,
    pa: u64,
    len: u64,
    flags: Flags,
) -> Result<(), &'static str> {
    mapper.map_range(va, pa, len, flags).map_err(|e| match e {
        MapError::AlreadyMapped => "user page is already mapped",
        MapError::OutOfMemory => "out of frames for page tables",
        _ => "user page-table map failed",
    })
}

const MAX_SPACES: usize = 32;
/// Index of the first PDPT/L1 slot reserved for user addresses (256 GiB). Below that
/// the identity map of RAM is shared and supervisor-only: the user bit is clear, so
/// user mode can neither read nor write it (D55).
const USER_L1: usize = 256;

struct SpaceTable {
    slots: [Option<Mapper<Format, KernelPages>>; MAX_SPACES],
}

static SPACES: crate::sync::SpinLock<SpaceTable> = crate::sync::SpinLock::new(SpaceTable {
    slots: [const { None }; MAX_SPACES],
});
static CURRENT: [core::sync::atomic::AtomicUsize; crate::smp::MAX_CPUS] =
    [const { core::sync::atomic::AtomicUsize::new(0) }; crate::smp::MAX_CPUS];

/// The root each CPU last loaded; 0 before the first switch.
static CURRENT_ROOT: [core::sync::atomic::AtomicU64; crate::smp::MAX_CPUS] =
    [const { core::sync::atomic::AtomicU64::new(0) }; crate::smp::MAX_CPUS];

fn current_space() -> usize {
    CURRENT[crate::smp::current_cpu()].load(core::sync::atomic::Ordering::Acquire)
}

/// A new user address space. Kernel mappings are shared; the user half is private (D55).
pub fn fork_space() -> Result<usize, &'static str> {
    let kernel = OWN_TABLES.lock();
    let tables = kernel.as_ref().ok_or("page tables are not online")?;
    let mut spaces = SPACES.lock();
    let index = spaces
        .slots
        .iter()
        .position(|s| s.is_none())
        .ok_or("no free address space")?;
    let mut child = Mapper::<Format, KernelPages>::new(KernelPages)
        .map_err(|_| "could not allocate a page-table root")?;
    child
        .copy_root_slots(&tables.low, 0, zelqa_paging::ENTRIES)
        .map_err(|_| "could not share the kernel page tables")?;
    let pdpt = child
        .pages_mut()
        .alloc_frame()
        .map_err(|_| "no frame for a user page table")?;
    for i in 0..zelqa_paging::ENTRIES {
        child
            .write_table_slot(pdpt, i, 0)
            .map_err(|_| "could not clear a page table")?;
    }
    let root0 = tables
        .low
        .read_root_slot(0)
        .map_err(|_| "could not read the kernel page table")?;
    let old = root0 & 0x0000_ffff_ffff_f000;
    if old != 0 {
        for i in 0..USER_L1 {
            let entry = tables
                .low
                .read_table_slot(old, i)
                .map_err(|_| "could not read a kernel page-table entry")?;
            child
                .write_table_slot(pdpt, i, entry)
                .map_err(|_| "could not share a kernel page-table entry")?;
        }
    }
    child
        .write_root_slot(0, encode_table(pdpt))
        .map_err(|_| "could not install a user page table")?;
    spaces.slots[index] = Some(child);
    Ok(index + 1)
}

#[cfg(target_arch = "x86_64")]
fn encode_table(pa: u64) -> u64 {
    <zelqa_paging::X86_64 as zelqa_paging::Format>::encode_table(pa)
}
#[cfg(target_arch = "aarch64")]
fn encode_table(pa: u64) -> u64 {
    <zelqa_paging::AArch64 as zelqa_paging::Format>::encode_table(pa)
}

/// Loads the address space. Space 0 is the kernel tables installed at boot.
pub fn activate(space: usize) {
    let cpu = crate::smp::current_cpu();
    let root = if space == 0 {
        KERNEL_ROOT.load(core::sync::atomic::Ordering::Acquire)
    } else {
        let spaces = SPACES.lock();
        match spaces.slots.get(space - 1).and_then(|s| s.as_ref()) {
            Some(m) => m.root(),
            None => return,
        }
    };
    if root == 0 {
        return;
    }
    // A space number is reused after its Task ends, so the root decides too.
    if CURRENT[cpu].load(core::sync::atomic::Ordering::Acquire) == space
        && CURRENT_ROOT[cpu].load(core::sync::atomic::Ordering::Acquire) == root
    {
        return;
    }
    crate::arch::switch_address_space(root);
    CURRENT[cpu].store(space, core::sync::atomic::Ordering::Release);
    CURRENT_ROOT[cpu].store(root, core::sync::atomic::Ordering::Release);
}

/// Flags of the leaf that maps `va` in `space`, by a software walk.
pub fn space_flags(space: usize, va: u64) -> Option<Flags> {
    if space == 0 {
        let guard = OWN_TABLES.lock();
        return guard
            .as_ref()
            .and_then(|t| t.low.translate(va))
            .map(|t| t.flags);
    }
    let spaces = SPACES.lock();
    spaces
        .slots
        .get(space - 1)
        .and_then(|s| s.as_ref())
        .and_then(|m| m.translate(va))
        .map(|t| t.flags)
}

/// Whether `va` is a leaf in `space` (software walk, not the hardware TLB).
pub fn space_phys(space: usize, va: u64) -> Option<u64> {
    if space == 0 {
        let guard = OWN_TABLES.lock();
        return guard.as_ref()?.low.translate(va).map(|t| t.pa_base);
    }
    let spaces = SPACES.lock();
    let mapper = spaces.slots.get(space - 1)?.as_ref()?;
    mapper.translate(va).map(|t| t.pa_base)
}

pub fn space_mapped(space: usize, va: u64) -> bool {
    if space == 0 {
        let guard = OWN_TABLES.lock();
        return guard.as_ref().and_then(|t| t.low.translate(va)).is_some();
    }
    let spaces = SPACES.lock();
    spaces
        .slots
        .get(space - 1)
        .and_then(|s| s.as_ref())
        .and_then(|m| m.translate(va))
        .is_some()
}

/// Base of per-Weave kernel stacks in the higher half, each with an unmapped guard page.
pub const KSTACK_BASE: u64 = 0xFFFF_8080_0000_0000;
const KSTACK_BYTES: u64 = 64 * 1024;
const KSTACK_STRIDE: u64 = KSTACK_BYTES + PAGE_4K;

/// Maps a kernel stack for Weave `index` and returns its top. The page below is unmapped.
pub fn map_kernel_stack(index: usize) -> Result<u64, &'static str> {
    let guard = KSTACK_BASE + index as u64 * KSTACK_STRIDE;
    let base = guard + PAGE_4K;
    for page in 0..(KSTACK_BYTES / PAGE_4K) {
        let pa = crate::memory::alloc_raw_frame().ok_or("no frame for a kernel stack")?;
        map_kernel(base + page * PAGE_4K, pa, PAGE_4K)?;
    }
    if kernel_mapped(guard) {
        return Err("kernel stack guard page is mapped");
    }
    if !kernel_mapped(base) {
        return Err("kernel stack page is not mapped");
    }
    Ok(base + KSTACK_BYTES)
}

/// AArch64: after an AP trampoline ran on its own tiny identity map, switch
/// TTBR0 back to the kernel's low root.
#[cfg(target_arch = "aarch64")]
pub fn switch_to_kernel_low() {
    crate::arch::switch_address_space(kernel_root());
}

fn map_kernel(va: u64, pa: u64, len: u64) -> Result<(), &'static str> {
    let mut guard = OWN_TABLES.lock();
    let tables = guard.as_mut().ok_or("page tables are not online")?;
    if let Some(high) = tables.high.as_mut() {
        map_range(high, va, pa, len, Flags::KERNEL_DATA)
    } else {
        map_range(&mut tables.low, va, pa, len, Flags::KERNEL_DATA)
    }
}

fn kernel_mapped(va: u64) -> bool {
    let guard = OWN_TABLES.lock();
    let Some(tables) = guard.as_ref() else {
        return false;
    };
    if let Some(high) = tables.high.as_ref() {
        high.translate(va).is_some()
    } else {
        tables.low.translate(va).is_some()
    }
}

/// True when every page of `va..va+len` is a user mapping in the current address space.
pub fn user_range_ok(va: u64, len: u64) -> bool {
    user_access(va, len, false)
}

/// True when every page of `va..va+len` is a user mapping the kernel may store to.
/// A user code or read-only page is not writable from kernel mode either
/// (`CR0.WP`, AArch64 `AP[2]`), so a store there would fault (D68).
pub fn user_writable(va: u64, len: u64) -> bool {
    user_access(va, len, true)
}

fn user_access(va: u64, len: u64, write: bool) -> bool {
    if len == 0 || va < USER_BASE {
        return false;
    }
    let end = match va.checked_add(len) {
        Some(e) if e <= USER_BASE + USER_SPAN => e,
        _ => return false,
    };
    let space = current_space();
    let mut a = va & !0xfff;
    while a < end {
        let translated = if space == 0 {
            let guard = OWN_TABLES.lock();
            guard.as_ref().and_then(|t| t.low.translate(a))
        } else {
            let spaces = SPACES.lock();
            spaces
                .slots
                .get(space - 1)
                .and_then(|s| s.as_ref())
                .and_then(|m| m.translate(a))
        };
        let ok = translated.is_some_and(|t| t.flags.user && (!write || t.flags.write));
        if !ok {
            return false;
        }
        a = a.saturating_add(PAGE_4K);
    }
    true
}

/// Virtual address of the unmapped page under kernel stack `index`.
pub fn kernel_stack_guard_va(index: usize) -> u64 {
    KSTACK_BASE + index as u64 * KSTACK_STRIDE
}

/// True when `va` falls in the unmapped page under a Weave stack or the idle stack.
/// The page-fault path uses this; mapping time is not the only check (D72).
pub fn is_kernel_stack_guard(va: u64) -> bool {
    if va < KSTACK_BASE {
        return false;
    }
    let off = va - KSTACK_BASE;
    let index = off / KSTACK_STRIDE;
    let within = off % KSTACK_STRIDE;
    // Weave stacks are `0..MAX_WEAVES`; each CPU has an idle stack after them.
    index <= (zelqa_sched::MAX_WEAVES + crate::smp::MAX_CPUS - 1) as u64 && within < PAGE_4K
}

/// Copies `bytes` into a physical frame through the identity (RAM stays identity-mapped).
pub fn write_phys(pa: u64, bytes: &[u8]) -> Result<(), &'static str> {
    if bytes.is_empty() {
        return Ok(());
    }
    // SAFETY: `pa` is a frame we allocated. `kpa` covers it in the active kernel map.
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), kpa(pa) as *mut u8, bytes.len());
    }
    // Programs are loaded through here.
    crate::arch::sync_code(kpa(pa), bytes.len());
    Ok(())
}

/// A deliberate access to an unmapped address is caught, reports that address, and resumes.
pub fn test_page_fault() -> Result<(), &'static str> {
    let mut guard = OWN_TABLES.lock();
    let tables = guard.as_mut().ok_or("page tables are not online")?;
    // Walk a range that is neither RAM nor the documented MMIO windows.
    let mut va = 0x10_0000u64;
    let hole = loop {
        if va >= 0xF000_0000 {
            return Err("could not find an unmapped page");
        }
        if tables.low.translate(va).is_none() {
            break va;
        }
        va += PAGE_4K;
    };
    drop(guard);
    let write = crate::arch::probe_write(hole as *mut u8);
    let w = write.ok_or("an unmapped access did not fault")?;
    if w.addr != hole {
        return Err("the page fault reported the wrong address");
    }
    if w.exec {
        return Err("the unmapped access was reported as an instruction fetch");
    }
    let _ = crate::trap::take();
    crate::kprintln!("page-fault: caught write to unmapped {hole:#x} and resumed");
    Ok(())
}

/// Removes the low identity of the kernel image, leaving the high alias. Fails unless
/// every page of the image was mapped low before and none is afterwards.
fn drop_low_kernel(image_lo: u64, image_hi: u64) -> Result<(), &'static str> {
    if image_lo >= DIRECT_OFFSET || image_hi <= image_lo {
        return Err("the kernel image range is not a low physical range");
    }
    let mut guard = OWN_TABLES.lock();
    let tables = guard.as_mut().ok_or("page tables are not online")?;
    let mut va = image_lo;
    let mut dropped = 0u64;
    while va < image_hi {
        match tables.low.translate(va) {
            Some(t) => {
                let end = t.va_base.saturating_add(t.size.bytes());
                if t.va_base < image_lo || end > image_hi {
                    // The image is its own hole in the RAM map and is mapped per
                    // segment, so no leaf may straddle its edge. Leaving such a leaf
                    // would keep part of the kernel visible at a low address.
                    return Err("a low kernel mapping extends past the image");
                }
                tables
                    .low
                    .unmap(t.va_base)
                    .map_err(|_| "could not unmap the low kernel identity")?;
                dropped = dropped.saturating_add(end - t.va_base);
                va = end;
            }
            None => va += PAGE_4K,
        }
    }
    if dropped == 0 {
        return Err("the kernel image had no low identity to drop");
    }
    let mut va = image_lo;
    while va < image_hi {
        if tables.low.translate(va).is_some() {
            return Err("part of the kernel image is still mapped at its low address");
        }
        va += PAGE_4K;
    }
    drop(guard);
    crate::arch::flush_tlb();
    kprintln!("paging: dropped the low identity of the kernel image");
    Ok(())
}

/// Remaps GNU_RELRO pages of the kernel image (identity and high alias) to `flags`.
fn remap_relro(tables: &mut Tables, bi: &BootInfo, flags: Flags) -> Result<(), &'static str> {
    let (_, _, relro, nrelro, _) = parse_kernel(bi)?;
    for r in relro.iter().take(nrelro) {
        if r.size == 0 {
            continue;
        }
        let pa = r.base & !0xfff;
        let end = pa + align_up(r.size + (r.base & 0xfff), PAGE_4K);
        // In place, page by page (D50): RELRO holds the GOT and vtables this very
        // code may read, so the pages must never be unmapped, not even for a moment.
        let mut a = pa;
        while a < end {
            if tables.low.translate(a).is_some() {
                protect(&mut tables.low, a, flags)?;
            }
            let hva = virt_from_phys(a).ok_or("RELRO is outside the direct map")?;
            protect(tables.high.as_mut().unwrap_or(&mut tables.low), hva, flags)?;
            a += PAGE_4K;
        }
    }
    Ok(())
}

/// Changes the flags of the 4 KiB kernel page at `va` in place and drops its TLB entry.
fn protect(
    mapper: &mut Mapper<Format, KernelPages>,
    va: u64,
    flags: Flags,
) -> Result<(), &'static str> {
    let t = mapper
        .protect(va, flags)
        .map_err(|_| "could not change the protection of a RELRO page")?;
    if t.size.bytes() != PAGE_4K {
        return Err("a RELRO page is not a 4 KiB mapping");
    }
    crate::arch::invalidate_page(va);
    Ok(())
}

/// Rewrites every ELF `RELATIVE` slot in the loaded kernel from the physical load
/// address to the high alias (`load + DIRECT_OFFSET`). Both aliases must be
/// mapped, and RELRO must be briefly writable. Called after the higher-half jump.
fn lift_kernel_relocs(bi: &BootInfo) -> Result<u32, &'static str> {
    let size = usize::try_from(bi.kernel_image.size).map_err(|_| "kernel image is too large")?;
    if size == 0 {
        return Err("kernel image is empty");
    }
    let base = bi.kernel_image.base;
    // SAFETY: the loader placed the image at this range; it is still identity-mapped
    // and writable under the firmware tables.
    let bytes = unsafe { core::slice::from_raw_parts(base as *const u8, size) };
    let machine = if cfg!(target_arch = "x86_64") {
        Machine::X86_64
    } else {
        Machine::Aarch64
    };
    let elf = Elf::parse(bytes, machine).map_err(|_| "could not parse the loaded kernel ELF")?;
    let bias = base.wrapping_sub(elf.image_base());
    let relocs = elf
        .relocations_in_memory(bias)
        .map_err(|_| "could not read kernel relocations")?;
    let mut n = 0u32;
    for r in relocs {
        let at = bias.wrapping_add(r.offset);
        if at < base || at.saturating_add(8) > base.saturating_add(bi.kernel_image.size) {
            return Err("relocation target is outside the kernel image");
        }
        let slot = at as *mut u64;
        // SAFETY: `at` is an 8-byte RELATIVE slot inside the loaded image.
        let old = unsafe { slot.read() };
        let expected = bias.wrapping_add(r.addend);
        if old != expected {
            return Err("kernel relocation slot was not at the load address");
        }
        // SAFETY: same slot; we replace the low pointer with its high alias.
        unsafe { slot.write(expected.wrapping_add(DIRECT_OFFSET)) };
        n += 1;
    }
    if n == 0 {
        return Err("kernel image has no relative relocations");
    }
    Ok(n)
}

/// Logs a one-line summary used by `test=kernel-boot` and the paging test.
pub fn describe() {
    kprintln!("paging: own tables, W^X, higher half only");
}

/// Tears down a dead Task's address space: unmaps every tracked user page,
/// frees its frame (when the page owns one) and returns the space slot and
/// page-table root frame. Shared kernel page tables are left untouched.
/// The caller must have switched to another space first.
pub fn destroy_space(space: usize, mappings: &[(u64, u64)]) {
    if space == 0 {
        return;
    }
    let root = {
        let mut spaces = SPACES.lock();
        let Some(mut mapper) = spaces.slots.get_mut(space - 1).and_then(|s| s.take()) else {
            return;
        };
        let root = mapper.root();
        // M14 T10: the private user page-table root in slot 0 also stays alive
        // while it shares the low kernel entries, so `unmap` never frees it.
        let user_root = mapper
            .read_root_slot(0)
            .ok()
            .map(|entry| entry & 0x0000_ffff_ffff_f000)
            .unwrap_or(0);
        for &(va, pa) in mappings {
            if mapper.unmap(va).is_ok() && pa != 0 {
                memory::free_raw_frame(pa);
            }
        }
        (root, user_root)
    };
    memory::free_raw_frame(root.0);
    if root.1 != 0 && root.1 != root.0 {
        memory::free_raw_frame(root.1);
    }
    shootdown_tlb();
}
