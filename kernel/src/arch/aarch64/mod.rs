// SPDX-License-Identifier: Apache-2.0
//! AArch64: entry point, generic timer counter, idle.

use core::arch::{asm, global_asm};

mod exceptions;
pub mod gic;
mod mmu;

pub const NAME: &str = "aarch64";
/// The line at the bottom of the boot screen.
pub const CAPTION: &str = concat!("Tindr ", env!("CARGO_PKG_VERSION"), " · AArch64");

// Entry from tindr-boot: `x0` = &BootInfo (AAPCS64). Mask all exceptions, our own stack,
// a zero frame record so backtraces end here, then into Rust.
global_asm!(
    ".globl _start",
    "_start:",
    "msr daifset, #0xf",
    "adrp x9, {stack}",
    "add x9, x9, :lo12:{stack}",
    "mov x10, #{size}",
    "add sp, x9, x10",
    "mov x29, xzr",
    "mov x30, xzr",
    "bl {main}",
    "2: wfi",
    "b 2b",
    stack = sym crate::BOOT_STACK,
    size = const crate::BOOT_STACK_SIZE,
    main = sym crate::kernel_main,
);

/// AArch64 has no I/O port space: every device is memory mapped.
pub const HAS_IO_PORTS: bool = false;

/// There are no I/O ports on AArch64; firmware never describes an I/O-port UART here, and if a
/// table did, its output is dropped instead of touching anything.
///
/// # Safety
/// Always safe; `unsafe` only to match the x86-64 signature.
pub unsafe fn outb(_port: u16, _value: u8) {}

/// See [`outb`]: reads as "transmitter empty" so a caller never spins.
///
/// # Safety
/// Always safe; `unsafe` only to match the x86-64 signature.
pub unsafe fn inb(_port: u16) -> u8 {
    0xff
}

/// Virtual counter (CNTVCT_EL0).
pub fn ticks() -> u64 {
    let v: u64;
    // SAFETY: reading the virtual counter has no side effects.
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack)) };
    v
}

/// Counter frequency (CNTFRQ_EL0), programmed by firmware.
pub fn ticks_per_second() -> u64 {
    let v: u64;
    // SAFETY: reading CNTFRQ_EL0 has no side effects.
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) v, options(nomem, nostack)) };
    v
}

/// Stops this CPU for good.
pub fn halt_forever() -> ! {
    loop {
        // SAFETY: exceptions are masked at entry; WFI parks the CPU.
        unsafe { asm!("msr daifset, #0xf", "wfi", options(nomem, nostack)) };
    }
}

/// Enables IRQs on this CPU (FIQ, SError and debug stay masked).
pub fn enable_interrupts() {
    // SAFETY: the GIC and the generic timer have been programmed; we are ready for IRQs.
    unsafe { asm!("msr daifclr, #2", options(nomem, nostack, preserves_flags)) };
}

/// Parks the CPU until the next interrupt (then returns with IRQs enabled).
pub fn wait_for_interrupt() {
    // SAFETY: WFI wakes on the timer PPI; IRQs must be unmasked.
    unsafe { asm!("msr daifclr, #2", "wfi", options(nomem, nostack)) };
}

/// Install an identity map of 0–2 GiB so every conventional RAM frame is writable (D27).
///
/// # Safety
/// See [`mmu::switch_to_identity_map`].
pub unsafe fn switch_to_identity_map() -> Result<(), &'static str> {
    // SAFETY: forwarded to `mmu::switch_to_identity_map`, which documents the contract.
    unsafe { mmu::switch_to_identity_map() }
}

/// Installs the exception vector table (D30).
///
/// # Safety
/// See [`exceptions::init_exceptions`].
pub unsafe fn init_exceptions() {
    // SAFETY: forwarded.
    unsafe { exceptions::init_exceptions() }
}

/// Switches TTBR0 to the kernel's own tables.
///
/// # Safety
/// See [`exceptions::activate_own_tables`].
pub unsafe fn activate_own_tables(root: u64) -> Result<(), &'static str> {
    // SAFETY: forwarded to `exceptions::activate_own_tables`, which documents the contract.
    unsafe { exceptions::activate_own_tables(root) }
}

pub use exceptions::{probe_exec, probe_write, raise_exception_screen_test};

/// Flushes the TLB for one page.
pub fn invalidate_page(_va: u64) {
    let el = mmu::current_el();
    // SAFETY: a full TLB invalidate at the current EL; the next access refills from our tables.
    unsafe {
        if el == 2 {
            core::arch::asm!(
                "dsb ishst",
                "tlbi alle2",
                "dsb ish",
                "isb",
                options(nostack),
            );
        } else {
            core::arch::asm!(
                "dsb ishst",
                "tlbi vmalle1",
                "dsb ish",
                "isb",
                options(nostack),
            );
        }
    }
}
