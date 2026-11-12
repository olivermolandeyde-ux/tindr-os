// SPDX-License-Identifier: Apache-2.0
//! Early identity map for AArch64, installed before the heap touches "free" RAM.
//!
//! AAVMF's page tables do not cover every conventional-memory descriptor in the UEFI map
//! (the first huge DRAM range starting at 0x4030_0000 is typically unmapped). Writing a
//! frame the allocator hands out from that range then raises a synchronous exception.
//! Until T4's full W^X tables, we identity-map 0–2 GiB with 2 MiB blocks: RAM as normal
//! write-back, the console UART's 2 MiB window as device memory (decision D27).

use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};

const PAGE: u64 = 4096;
const BLOCK: u64 = 2 << 20;
const ENTRIES: usize = 512;

/// MAIR attribute 0: Normal, inner/outer write-back, write-allocate (0xFF).
const MAIR_NORMAL: u64 = 0xFF;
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

/// Identity-maps 0–2 GiB and switches TTBR0 at the current exception level.
///
/// # Safety
/// Called once, on the boot CPU, with exceptions masked, while the firmware's identity
/// map of the kernel image is still active. The new tables also identity-map the kernel.
pub unsafe fn switch_to_identity_map() -> Result<(), &'static str> {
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

    fill_l2(l2_lo, 0, uart_device_block());
    fill_l2(l2_hi, 1 << 30, None);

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

/// 2 MiB-aligned block containing the QEMU `virt` PL011 (0x900_0000), mapped as device memory.
fn uart_device_block() -> Option<u64> {
    Some(0x0900_0000)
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
    MAIR_NORMAL | (MAIR_DEVICE << 8)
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

/// Programmes MAIR/TCR and switches TTBR0 to `ttbr` at the current exception level.
///
/// # Safety
/// `ttbr` is a 4 KiB-aligned L0 table that identity-maps the kernel and this stack.
pub unsafe fn activate(ttbr: u64) -> Result<(), &'static str> {
    match current_el() {
        // SAFETY: tables identity-map the kernel; see `activate_el1` / `activate_el2`.
        1 => unsafe { activate_el1(ttbr) },
        // SAFETY: tables identity-map the kernel; see `activate_el1` / `activate_el2`.
        2 => unsafe { activate_el2(ttbr) },
        _ => return Err("cannot install page tables at this exception level"),
    }
    Ok(())
}
