// SPDX-License-Identifier: Apache-2.0
//! AArch64: entry point, generic timer counter, idle.

use core::arch::{asm, global_asm};

mod exceptions;
pub mod gic;
mod mmu;

pub const NAME: &str = "AArch64";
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

/// Masks IRQs on this CPU and returns whether they were enabled before.
pub fn irq_save() -> bool {
    let daif: u64;
    // SAFETY: reading DAIF and setting the I bit only delays interrupts.
    unsafe {
        asm!("mrs {0}, daif", "msr daifset, #2", out(reg) daif, options(nomem, nostack, preserves_flags))
    };
    daif & (1 << 7) == 0
}

/// Undoes [`irq_save`]: unmasks IRQs only if they were enabled before.
pub fn irq_restore(was_enabled: bool) {
    if was_enabled {
        enable_interrupts();
    }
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
pub unsafe fn switch_to_identity_map(uart_mmio: Option<u64>) -> Result<(), &'static str> {
    // SAFETY: forwarded to `mmu::switch_to_identity_map`, which documents the contract.
    unsafe { mmu::switch_to_identity_map(uart_mmio) }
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
pub unsafe fn activate_own_tables(low: u64, high: u64) -> Result<(), &'static str> {
    // SAFETY: forwarded to `exceptions::activate_own_tables`, which documents the contract.
    unsafe { exceptions::activate_own_tables(low, high) }
}

/// Jumps to the high alias of the next instruction and rebases the boot stack so
/// return addresses and spilled kernel pointers follow.
///
/// # Safety
/// Both the identity and the high alias of the kernel and this stack are mapped.
/// Interrupts are masked. `stack_base..stack_end` and `image_lo..image_hi` are
/// the low (physical) addresses of the boot stack and the kernel image.
pub unsafe fn enter_higher_half(stack_base: u64, stack_end: u64, image_lo: u64, image_hi: u64) {
    let off = tindr_paging::DIRECT_OFFSET;
    let mut fp: u64;
    // SAFETY: reading the frame pointer to walk the boot stack.
    unsafe {
        core::arch::asm!("mov {}, x29", out(reg) fp, options(nomem, nostack, preserves_flags))
    };
    while fp >= stack_base && fp.saturating_add(16) <= stack_end && fp & 7 == 0 {
        let frame = fp as *mut u64;
        // SAFETY: `fp` is a 16-byte frame on the boot stack (x29, x30).
        let (prev, ret) = unsafe { (frame.read(), frame.add(1).read()) };
        if ret >= image_lo && ret < image_hi {
            // SAFETY: same frame, the saved return address slot.
            unsafe { frame.add(1).write(ret + off) };
        }
        if prev >= stack_base && prev < stack_end && prev & 7 == 0 {
            // SAFETY: same frame, the saved frame-pointer slot.
            unsafe { frame.write(prev + off) };
            fp = prev;
        } else {
            break;
        }
    }

    // Lift interior pointers to boot-stack locals (e.g. &mem stored in acpi).
    let mut sp: u64;
    // SAFETY: reading the stack pointer to walk the boot stack.
    unsafe {
        core::arch::asm!("mov {}, sp", out(reg) sp, options(nomem, nostack, preserves_flags))
    };
    let mut p = sp.max(stack_base) & !7;
    while p + 8 <= stack_end {
        let slot = p as *mut u64;
        // SAFETY: `p` is an 8-byte-aligned word on the boot stack.
        let v = unsafe { slot.read() };
        if (v >= stack_base && v < stack_end) || (v >= image_lo && v < image_hi) {
            // SAFETY: same slot; the word is a pointer into the boot stack or
            // the kernel image (a spilled &'static, a return address, or similar).
            unsafe { slot.write(v + off) };
        }
        p += 8;
    }

    // SAFETY: the high alias of this function is mapped; we only change PC, SP and x29.
    unsafe {
        core::arch::asm!(
            "adr {tmp}, 2f",
            "add {tmp}, {tmp}, {off}",
            "br {tmp}",
            "2:",
            "add sp, sp, {off}",
            "cmp x29, {lo}",
            "b.lo 3f",
            "cmp x29, {hi}",
            "b.hs 3f",
            "add x29, x29, {off}",
            "3:",
            off = in(reg) off,
            lo = in(reg) stack_base,
            hi = in(reg) stack_end,
            tmp = out(reg) _,
        );
    }
}

pub use exceptions::{
    BootCtx, build_user_frame, capture_boot_and_enter, frame_user_df, init_user_mode,
    kernel_df_clear, probe_exec, probe_write, raise_exception_fault_test,
    raise_exception_screen_test, read_user_sp, resume_boot, set_kernel_stack, set_syscall_result,
    set_user_sp, syscall_args,
};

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

/// Drops every TLB entry at the current exception level.
pub fn flush_tlb() {
    invalidate_page(0);
}
