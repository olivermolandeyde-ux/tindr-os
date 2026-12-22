// SPDX-License-Identifier: Apache-2.0
//! Early identity map for AArch64, installed before the heap touches "free" RAM.
//!
//! AAVMF's page tables do not cover every conventional-memory descriptor in the UEFI map
//! (the first huge DRAM range starting at 0x4030_0000 is typically unmapped). Writing a
//! frame the allocator hands out from that range then raises a synchronous exception.
//! Until T4's full W^X tables, we identity-map 0–2 GiB with 2 MiB blocks: RAM as normal
//! write-back, the console UART's 2 MiB window as device memory (decision D27). Above
//! that, every GiB holding RAM is one block, because the firmware may load the kernel and
//! its stack anywhere in memory.

use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};

const PAGE: u64 = 4096;
const BLOCK: u64 = 2 << 20;
const GIB: u64 = 1 << 30;
const ENTRIES: usize = 512;

/// MAIR attribute 0: Normal, inner/outer write-back, write-allocate (0xFF).
const MAIR_NORMAL: u64 = 0xFF;
/// MAIR attribute 2: Normal, non-cacheable, for a framebuffer outside RAM.
const MAIR_UNCACHED: u64 = 0x44;
const ATTR_UNCACHED: u64 = 2;
/// MAIR attribute 1: Device-nGnRnE (0x00).
const MAIR_DEVICE: u64 = 0x00;
const ATTR_NORMAL: u64 = 0;
const ATTR_DEVICE: u64 = 1;

/// Descriptor bits shared by table and block entries.
const VALID: u64 = 1;
const TABLE: u64 = 1 << 1; // table at this level (not a block)
const AF: u64 = 1 << 10;
const SH_INNER: u64 = 3 << 8;
const AP_EL1_RW: u64 = 0;

#[repr(C, align(4096))]
struct Table([u64; ENTRIES]);

impl Table {
    const ZERO: Self = Self([0; ENTRIES]);
}

static mut L0: Table = Table::ZERO;
static mut L1: Table = Table::ZERO;
static mut L2_LO: Table = Table::ZERO; // 0–1 GiB
static mut L2_HI: Table = Table::ZERO; // 1–2 GiB

static SWITCHED: AtomicBool = AtomicBool::new(false);

/// Identity-maps 0–2 GiB, each higher GiB holding a `ram` range (start, end) and the
/// `framebuffer` (base, size), then switches TTBR0 at the current exception level.
///
/// # Safety
/// Called once, on the boot CPU, with exceptions masked, while the firmware's identity
/// map of the kernel image is still active. The new tables also identity-map the kernel.
pub unsafe fn switch_to_identity_map(
    uart_mmio: Option<u64>,
    ram: impl Iterator<Item = (u64, u64)>,
    framebuffer: (u64, u64),
) -> Result<(), &'static str> {
    if SWITCHED.swap(true, Ordering::SeqCst) {
        return Ok(());
    }

    // SAFETY: exclusive access; this is the only writer, and it runs once.
    let (l0, l1, l2_lo, l2_hi) = unsafe {
        (
            &mut *core::ptr::addr_of_mut!(L0),
            &mut *core::ptr::addr_of_mut!(L1),
            &mut *core::ptr::addr_of_mut!(L2_LO),
            &mut *core::ptr::addr_of_mut!(L2_HI),
        )
    };

    // The only device these early tables must reach is the console UART that the
    // firmware described (ACPI SPCR or the device tree); its 2 MiB block is device
    // memory. Everything else is mapped later from firmware tables (D37).
    let uart_block = uart_mmio.map(|base| base & !(BLOCK - 1));
    fill_l2(l2_lo, 0, uart_block);
    fill_l2(l2_hi, 1 << 30, uart_block);

    let l2_lo_pa = l2_lo as *mut Table as u64;
    let l2_hi_pa = l2_hi as *mut Table as u64;
    let l1_pa = l1 as *mut Table as u64;
    let l0_pa = l0 as *mut Table as u64;
    if !l2_lo_pa.is_multiple_of(PAGE)
        || !l2_hi_pa.is_multiple_of(PAGE)
        || !l1_pa.is_multiple_of(PAGE)
        || !l0_pa.is_multiple_of(PAGE)
    {
        return Err("early page tables are not aligned");
    }

    l1.0[0] = l2_lo_pa | VALID | TABLE;
    l1.0[1] = l2_hi_pa | VALID | TABLE;
    for (start, end) in ram {
        map_gib(l1, start, end, ATTR_NORMAL);
    }
    let (base, size) = framebuffer;
    map_gib(l1, base, base.saturating_add(size), ATTR_UNCACHED);
    l0.0[0] = l1_pa | VALID | TABLE;

    let el = current_el();
    match el {
        // SAFETY: tables identity-map the kernel; see `activate_el1` / `activate_el2`.
        1 => unsafe { activate_el1(l0_pa) },
        // SAFETY: tables identity-map the kernel; see `activate_el1` / `activate_el2`.
        2 => unsafe { activate_el2(l0_pa) },
        _ => return Err("cannot install page tables at this exception level"),
    }
    Ok(())
}

/// Gives every GiB from 2 GiB up that `start..end` touches a block of its own, unless it
/// already has one. One L1 table reaches 512 GiB.
fn map_gib(l1: &mut Table, start: u64, end: u64, attr: u64) {
    if end <= start {
        return;
    }
    let first = (start / GIB).max(2);
    let last = ((end - 1) / GIB).min(ENTRIES as u64 - 1);
    for i in first..=last {
        if l1.0[i as usize] == 0 {
            l1.0[i as usize] = (i * GIB) | VALID | (attr << 2) | AP_EL1_RW | SH_INNER | AF;
        }
    }
}

fn fill_l2(l2: &mut Table, base: u64, device_block: Option<u64>) {
    for i in 0..ENTRIES {
        let pa = base + i as u64 * BLOCK;
        let device = device_block == Some(pa);
        l2.0[i] = block(pa, device);
    }
}

fn block(pa: u64, device: bool) -> u64 {
    let attr = if device { ATTR_DEVICE } else { ATTR_NORMAL };
    let sh = if device { 0 } else { SH_INNER };
    pa | VALID | (attr << 2) | AP_EL1_RW | sh | AF
}

pub fn current_el() -> u64 {
    let v: u64;
    // SAFETY: reading CurrentEL has no side effects.
    unsafe { asm!("mrs {0}, CurrentEL", out(reg) v, options(nomem, nostack, preserves_flags)) };
    (v >> 2) & 3
}

/// TCR_EL1: 48-bit VA (T0SZ=16), 4 KiB granule, Inner/Outer WB WA, 32-bit IPA (IPS=0 is 32,
/// 1 is 36; 4 GiB of IPA is enough for this map). IPS=1 (36-bit) leaves headroom.
fn tcr_value() -> u64 {
    const T0SZ: u64 = 16;
    const TG0_4K: u64 = 0;
    const IRGN_WB_WA: u64 = 1;
    const ORGN_WB_WA: u64 = 1;
    const SH_INNER: u64 = 3;
    const IPS_36: u64 = 1;
    T0SZ | (IRGN_WB_WA << 8)
        | (ORGN_WB_WA << 10)
        | (SH_INNER << 12)
        | (TG0_4K << 14)
        | (IPS_36 << 32)
}

fn mair_value() -> u64 {
    MAIR_NORMAL | (MAIR_DEVICE << 8) | (MAIR_UNCACHED << 16)
}

unsafe fn activate_el1(ttbr: u64) {
    let mair = mair_value();
    let tcr = tcr_value();
    // SAFETY: the tables identity-map the kernel and this stack; we replace the firmware's
    // TTBR0 with our own, invalidate the TLB, and keep the MMU on.
    unsafe {
        asm!(
            "dsb ishst",
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "isb",
            "msr ttbr0_el1, {ttbr}",
            "isb",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            mair = in(reg) mair,
            tcr = in(reg) tcr,
            ttbr = in(reg) ttbr,
            options(nostack),
        );
        // Ensure the MMU and caches are on (they already are under UEFI; this is a belt).
        let mut sctlr: u64;
        asm!("mrs {0}, sctlr_el1", out(reg) sctlr, options(nomem, nostack));
        sctlr |= 1 << 0; // M
        sctlr |= 1 << 2; // C
        sctlr |= 1 << 12; // I
        sctlr &= !(1 << 1); // clear A (alignment faults); our stores are aligned anyway
        asm!("msr sctlr_el1, {0}", "isb", in(reg) sctlr, options(nostack));
    }
}

unsafe fn activate_el2(ttbr: u64) {
    let mair = mair_value();
    let tcr = tcr_value();
    // SAFETY: same as `activate_el1`, at EL2 (TTBR0_EL2 / TCR_EL2 / SCTLR_EL2).
    unsafe {
        asm!(
            "dsb ishst",
            "msr mair_el2, {mair}",
            "msr tcr_el2, {tcr}",
            "isb",
            "msr ttbr0_el2, {ttbr}",
            "isb",
            "tlbi alle2",
            "dsb ish",
            "isb",
            mair = in(reg) mair,
            tcr = in(reg) tcr,
            ttbr = in(reg) ttbr,
            options(nostack),
        );
        let mut sctlr: u64;
        asm!("mrs {0}, sctlr_el2", out(reg) sctlr, options(nomem, nostack));
        sctlr |= 1 << 0;
        sctlr |= 1 << 2;
        sctlr |= 1 << 12;
        sctlr &= !(1 << 1);
        asm!("msr sctlr_el2, {0}", "isb", in(reg) sctlr, options(nostack));
    }
}

/// TCR_EL1 for both halves: 48-bit VA (T0SZ=T1SZ=16), 4 KiB granules, 48-bit IPA.
fn tcr_both() -> u64 {
    const T0SZ: u64 = 16;
    const T1SZ: u64 = 16;
    const TG0_4K: u64 = 0;
    const TG1_4K: u64 = 2;
    const IRGN_WB_WA: u64 = 1;
    const ORGN_WB_WA: u64 = 1;
    const SH_INNER: u64 = 3;
    const IPS_48: u64 = 5;
    T0SZ | (T1SZ << 16)
        | (IRGN_WB_WA << 8)
        | (ORGN_WB_WA << 10)
        | (SH_INNER << 12)
        | (TG0_4K << 14)
        | (IRGN_WB_WA << 24)
        | (ORGN_WB_WA << 26)
        | (SH_INNER << 28)
        | (TG1_4K << 30)
        | (IPS_48 << 32)
}

/// If the firmware left us at EL2, drop to EL1h so TTBR1 and later EL0 work.
///
/// # Safety
/// Called with exceptions masked, while an identity map of the kernel and this
/// stack is still active (the early D27 tables or the firmware's).
pub unsafe fn drop_to_el1_if_needed() -> Result<(), &'static str> {
    if current_el() != 2 {
        return Ok(());
    }
    let mut ttbr: u64;
    // SAFETY: reading the live EL2 translation registers.
    unsafe {
        asm!("mrs {0}, ttbr0_el2", out(reg) ttbr, options(nomem, nostack, preserves_flags));
    }
    let mair = mair_value();
    let tcr = tcr_value();
    let mut sctlr: u64 = 0;
    sctlr |= 1 << 0; // M
    sctlr |= 1 << 2; // C
    sctlr |= 1 << 12; // I
    // SAFETY: programme an EL1 translation regime that matches the current
    // identity map, allow EL1 to use the timers, and `eret` to EL1h.
    unsafe {
        asm!(
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "msr ttbr0_el1, {ttbr}",
            "msr sctlr_el1, {sctlr}",
            // EL1 may use the physical and virtual counters.
            "mrs {tmp}, cnthctl_el2",
            "orr {tmp}, {tmp}, #3",
            "msr cnthctl_el2, {tmp}",
            // Don't trap FP/SIMD or other EL1 features.
            "msr cptr_el2, xzr",
            // HCR_EL2.RW = 1 (EL1 is AArch64); IRQs/FIQs/SError go to EL1.
            "mrs {tmp}, hcr_el2",
            "orr {tmp}, {tmp}, {rw}",
            "and {tmp}, {tmp}, {route}",
            "msr hcr_el2, {tmp}",
            "mov {tmp}, {spsr}",
            "msr spsr_el2, {tmp}",
            "adr {tmp}, 1f",
            "msr elr_el2, {tmp}",
            "dsb ish",
            "isb",
            "eret",
            "1:",
            mair = in(reg) mair,
            tcr = in(reg) tcr,
            ttbr = in(reg) ttbr,
            sctlr = in(reg) sctlr,
            tmp = out(reg) _,
            rw = const 1u64 << 31,
            // Clear AMO, IMO, FMO (bits 5, 4, 3).
            route = const !((1u64 << 5) | (1u64 << 4) | (1u64 << 3)),
            spsr = const 0x3C5u64,
            options(nostack),
        );
    }
    if current_el() != 1 {
        return Err("did not enter EL1");
    }
    Ok(())
}

/// Programmes MAIR/TCR_EL1, TTBR0, TTBR1 and a TLB invalidate at EL1.
///
/// # Safety
/// `low` identity-maps the kernel and this stack; `high` maps the same ranges
/// at the direct-map offset. Must run at EL1.
pub unsafe fn activate_own(low: u64, high: u64) -> Result<(), &'static str> {
    if current_el() != 1 {
        return Err("higher-half tables need EL1");
    }
    let mair = mair_value();
    let tcr = tcr_both();
    // SAFETY: both roots cover the kernel and this stack; we replace TTBR0/TTBR1,
    // invalidate the TLB, and keep the MMU on.
    unsafe {
        asm!(
            "dsb ishst",
            "msr mair_el1, {mair}",
            "msr tcr_el1, {tcr}",
            "isb",
            "msr ttbr0_el1, {low}",
            "msr ttbr1_el1, {high}",
            "isb",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            mair = in(reg) mair,
            tcr = in(reg) tcr,
            low = in(reg) low,
            high = in(reg) high,
            options(nostack),
        );
        let mut sctlr: u64;
        asm!("mrs {0}, sctlr_el1", out(reg) sctlr, options(nomem, nostack));
        sctlr |= 1 << 0; // M
        sctlr |= 1 << 2; // C
        sctlr |= 1 << 12; // I
        sctlr &= !(1 << 1); // clear A
        asm!("msr sctlr_el1, {0}", "isb", in(reg) sctlr, options(nostack));
    }
    Ok(())
}
