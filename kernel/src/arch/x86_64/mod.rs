// SPDX-License-Identifier: Apache-2.0
//! x86-64: entry point, port I/O, time stamp counter, idle.

use core::arch::{asm, global_asm};

pub mod apic;
mod exceptions;

pub const NAME: &str = "x86_64";
/// The line at the bottom of the boot screen.
pub const CAPTION: &str = concat!("Tindr ", env!("CARGO_PKG_VERSION"), " · x86-64");

// Entry from tindr-boot: `rdi` = &BootInfo (System V ABI). Interrupts off, our own stack,
// a zero frame pointer so backtraces end here, then into Rust.
global_asm!(
    ".globl _start",
    "_start:",
    "cli",
    "lea rsp, [rip + {stack} + {size}]",
    "xor ebp, ebp",
    "call {main}",
    "2: cli",
    "hlt",
    "jmp 2b",
    stack = sym crate::BOOT_STACK,
    size = const crate::BOOT_STACK_SIZE,
    main = sym crate::kernel_main,
);

/// x86-64 has a separate I/O port space (used by the legacy 16550 UART).
pub const HAS_IO_PORTS: bool = true;

/// Writes a byte to an I/O port.
///
/// # Safety
/// `port` must belong to a device this code owns, and the write must be valid for it.
pub unsafe fn outb(port: u16, value: u8) {
    // SAFETY: per the function contract.
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
    };
}

/// Reads a byte from an I/O port.
///
/// # Safety
/// `port` must belong to a device this code owns, and the read must be side-effect safe.
pub unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    // SAFETY: per the function contract.
    unsafe {
        asm!("in al, dx", out("al") v, in("dx") port, options(nomem, nostack, preserves_flags))
    };
    v
}

/// Reads a 32-bit value from an I/O port.
///
/// # Safety
/// `port` must belong to a device this code owns, and the read must be side-effect safe.
pub unsafe fn inl(port: u16) -> u32 {
    let v: u32;
    // SAFETY: per the function contract.
    unsafe {
        asm!("in eax, dx", out("eax") v, in("dx") port, options(nomem, nostack, preserves_flags))
    };
    v
}

/// Free-running counter (TSC). Frequency is not architecturally known; 0 means unknown.
pub fn ticks() -> u64 {
    // SAFETY: RDTSC has no side effects; it is allowed at CPL 0.
    unsafe { core::arch::x86_64::_rdtsc() }
}

pub fn ticks_per_second() -> u64 {
    0
}

/// Stops this CPU for good.
pub fn halt_forever() -> ! {
    loop {
        // SAFETY: interrupts are disabled at entry; cli+hlt parks the CPU.
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) };
    }
}

/// Enables maskable interrupts on this CPU.
pub fn enable_interrupts() {
    // SAFETY: the IDT and the local APIC have been programmed; we are ready for IRQs.
    unsafe { asm!("sti", options(nomem, nostack, preserves_flags)) };
}

/// Parks the CPU until the next interrupt (then returns with interrupts enabled).
pub fn wait_for_interrupt() {
    // SAFETY: sti;hlt is the documented idle; the timer IRQ wakes us.
    unsafe { asm!("sti", "hlt", options(nomem, nostack)) };
}

/// x86-64 firmware already identity-maps conventional RAM (D27); nothing to install in M2.
///
/// # Safety
/// Always safe; `unsafe` to match the AArch64 signature.
pub unsafe fn switch_to_identity_map() -> Result<(), &'static str> {
    Ok(())
}

/// Installs our GDT, TSS and IDT (D30).
///
/// # Safety
/// See [`exceptions::init_exceptions`].
pub unsafe fn init_exceptions() {
    // SAFETY: forwarded.
    unsafe { exceptions::init_exceptions() }
}

/// Switches CR3 to the kernel's own tables, with NXE and CR0.WP.
///
/// # Safety
/// See [`exceptions::activate_own_tables`].
pub unsafe fn activate_own_tables(root: u64) -> Result<(), &'static str> {
    // SAFETY: forwarded to `exceptions::activate_own_tables`, which documents the contract.
    unsafe { exceptions::activate_own_tables(root) }
}

pub use exceptions::{probe_exec, probe_write, raise_exception_screen_test};

/// Flushes the TLB for one page.
pub fn invalidate_page(va: u64) {
    // SAFETY: invlpg on an identity-mapped address only drops a translation.
    unsafe { core::arch::asm!("invlpg [{0}]", in(reg) va, options(nostack, preserves_flags)) };
}
