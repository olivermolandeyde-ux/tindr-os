// SPDX-License-Identifier: Apache-2.0
//! Builds the kernel's own identity map and switches to it (D29).
//!
//! RAM is mapped read-write no-execute; kernel PT_LOAD segments are remapped with W^X
//! (and GNU_RELRO as read-only, since the loader already applied relocations); the
//! framebuffer, UART and interrupt-controller windows are device memory.

use crate::kprintln;
use crate::memory;
use crate::trap;
use core::ptr;
use tindr_bootinfo::BootInfo;
use tindr_efi::memmap::{MemoryMap, kind};
use tindr_elf::{Elf, Machine, pt};
use tindr_frames::{FRAME_SIZE, PhysRange};
use tindr_paging::{Flags, MapError, Mapper, PAGE_4K, Pages};

#[cfg(target_arch = "x86_64")]
type Format = tindr_paging::X86_64;
#[cfg(target_arch = "aarch64")]
type Format = tindr_paging::AArch64;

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

/// Holds the live mapper so the tables are not forgotten in an un-tracked way.
static OWN_TABLES: crate::sync::SpinLock<Option<Mapper<Format, KernelPages>>> =
    crate::sync::SpinLock::new(None);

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
        // SAFETY: `pa` is a PTE slot in a table frame we allocated and identity-mapped.
        Some(unsafe { ptr::read_volatile(pa as *const u64) })
    }

    fn write_u64(&mut self, pa: u64, value: u64) -> bool {
        if pa == 0 {
            return false;
        }
        // SAFETY: same as `read_u64`.
        unsafe { ptr::write_volatile(pa as *mut u64, value) };
        true
    }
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
    let mut mapper = Mapper::<Format, KernelPages>::new(KernelPages)
        .map_err(|_| "could not allocate a page-table root")?;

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
            map_with_holes(&mut mapper, base, size, flags, &holes[..nh])?;
        } else {
            map_ok(&mut mapper, base, size, flags)?;
        }
    }

    map_kernel_segments(&mut mapper, bi)?;

    if !bi.framebuffer.memory.is_empty() {
        map_device(
            &mut mapper,
            bi.framebuffer.memory.base,
            align_up(bi.framebuffer.memory.size, PAGE_4K),
        )?;
    }
    for &(base, size) in devices {
        map_device(&mut mapper, base, size)?;
    }

    let root = mapper.root();
    *OWN_TABLES.lock() = Some(mapper);
    // SAFETY: the new tables identity-map the kernel, this stack, the UART and the
    // framebuffer; the previous tables (firmware or D27) are still active until this call.
    unsafe { crate::arch::activate_own_tables(root)? };
    Ok(())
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
    acpi: Option<&tindr_acpi::Acpi<'_, crate::phys::Identity<'_>>>,
    mem: &crate::phys::Identity<'_>,
    uart_mmio: Option<u64>,
) -> Result<FirmwareDevices, &'static str> {
    use tindr_acpi::{Gas, MadtEntry, PhysMem as _};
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
    }
    if bi.device_tree != 0
        && let Some(header) = mem.read(bi.device_tree, 40)
        && let Some(size) = tindr_fdt::total_size(header)
        && let Some(bytes) = mem.read(bi.device_tree, size)
        && let Ok(fdt) = tindr_fdt::Fdt::new(bytes)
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

fn map_ok(
    mapper: &mut Mapper<Format, KernelPages>,
    va: u64,
    len: u64,
    flags: Flags,
) -> Result<(), &'static str> {
    if len == 0 {
        return Ok(());
    }
    let va = va & !0xfff;
    let end = align_up(va.checked_add(len).ok_or("map range overflow")?, PAGE_4K);
    let len = end - va;
    match mapper.map_range(va, va, len, flags) {
        Ok(()) | Err(MapError::AlreadyMapped) => Ok(()),
        Err(MapError::OutOfMemory) => Err("out of frames for page tables"),
        Err(MapError::Unaligned) => Err("page-table range is not aligned"),
        Err(MapError::InvalidVa) => Err("page-table range is not a valid virtual address"),
        Err(_) => Err("page-table map failed"),
    }
}

fn map_device(
    mapper: &mut Mapper<Format, KernelPages>,
    va: u64,
    len: u64,
) -> Result<(), &'static str> {
    if len == 0 {
        return Ok(());
    }
    let va = va & !0xfff;
    let end = align_up(va.checked_add(len).ok_or("map range overflow")?, PAGE_4K);
    let mut cur = va;
    while cur < end {
        if let Some(t) = mapper.translate(cur) {
            let _ = mapper.unmap(t.va_base);
            cur = t.va_base; // retry this window after the large leaf is gone
            continue;
        }
        cur = (cur + PAGE_4K).min(end);
    }
    map_ok(mapper, va, end - va, Flags::DEVICE)
}

fn map_with_holes(
    mapper: &mut Mapper<Format, KernelPages>,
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
            map_ok(mapper, cur, next_hole - cur, flags)?;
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

fn map_kernel_segments(
    mapper: &mut Mapper<Format, KernelPages>,
    bi: &BootInfo,
) -> Result<(), &'static str> {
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
                        map_ok(mapper, cur, rs - cur, flags)?;
                    }
                    let mut ro = Flags::KERNEL_RO;
                    if flags.execute {
                        ro = Flags::KERNEL_CODE; // should not happen; keep X if the load was X
                    }
                    map_ok(mapper, rs, re - rs, ro)?;
                    cur = re;
                } else {
                    map_ok(mapper, cur, end - cur, flags)?;
                    cur = end;
                }
            }
        } else {
            if flags.execute {
                flags = Flags::KERNEL_CODE;
            } else {
                flags = Flags::KERNEL_RO;
            }
            map_ok(mapper, base, size, flags)?;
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
    Ok(())
}

/// Identity-maps `size` bytes of device MMIO at `base`, once the kernel's tables are live.
pub fn map_mmio(base: u64, size: u64) -> Result<(), &'static str> {
    let mut guard = OWN_TABLES.lock();
    let mapper = guard.as_mut().ok_or("page tables are not online")?;
    map_device(mapper, base, size)?;
    let mut a = base & !0xfff;
    let end = a.saturating_add((size + 0xfff) & !0xfff);
    while a < end {
        crate::arch::invalidate_page(a);
        a = a.saturating_add(PAGE_4K);
    }
    Ok(())
}

/// A deliberate access to an unmapped address is caught, reports that address, and resumes.
pub fn test_page_fault() -> Result<(), &'static str> {
    let mut guard = OWN_TABLES.lock();
    let mapper = guard.as_mut().ok_or("page tables are not online")?;
    // Walk a range that is neither RAM nor the documented MMIO windows.
    let mut va = 0x10_0000u64;
    let hole = loop {
        if va >= 0xF000_0000 {
            return Err("could not find an unmapped page");
        }
        if mapper.translate(va).is_none() {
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

/// Logs a one-line summary used by `test=kernel-boot` and the paging test.
pub fn describe() {
    kprintln!("paging: own tables, W^X");
}
