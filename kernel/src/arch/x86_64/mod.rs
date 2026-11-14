// SPDX-License-Identifier: Apache-2.0
//! x86-64: entry point, port I/O, time stamp counter, idle.

use core::arch::{asm, global_asm};

pub mod apic;
mod exceptions;

pub const NAME: &str = "x86-64";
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

/// Masks maskable interrupts on this CPU and returns whether they were enabled before.
pub fn irq_save() -> bool {
    let flags: u64;
    // SAFETY: reading RFLAGS and clearing IF only delays interrupts.
    unsafe { asm!("pushfq", "pop {0}", "cli", out(reg) flags) };
    flags & (1 << 9) != 0
}

/// Undoes [`irq_save`]: sets IF only if it was set before.
pub fn irq_restore(was_enabled: bool) {
    if was_enabled {
        enable_interrupts();
    }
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
pub unsafe fn switch_to_identity_map(_uart_mmio: Option<u64>) -> Result<(), &'static str> {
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
pub unsafe fn activate_own_tables(root: u64, high_root: u64) -> Result<(), &'static str> {
    // SAFETY: forwarded to `exceptions::activate_own_tables`, which documents the contract.
    unsafe { exceptions::activate_own_tables(root, high_root) }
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
        core::arch::asm!("mov {}, rbp", out(reg) fp, options(nomem, nostack, preserves_flags))
    };
    while fp >= stack_base && fp.saturating_add(16) <= stack_end && fp & 7 == 0 {
        let frame = fp as *mut u64;
        // SAFETY: `fp` is a 16-byte frame on the boot stack.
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
        core::arch::asm!("mov {}, rsp", out(reg) sp, options(nomem, nostack, preserves_flags))
    };
    let mut p = sp.saturating_sub(128).max(stack_base) & !7;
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

    // SAFETY: the high alias of this function is mapped; we only change RIP, RSP and RBP.
    unsafe {
        core::arch::asm!(
            "lea {tmp}, [rip + 2f]",
            "add {tmp}, {off}",
            "jmp {tmp}",
            "2:",
            "add rsp, {off}",
            "cmp rbp, {lo}",
            "jb 3f",
            "cmp rbp, {hi}",
            "jae 3f",
            "add rbp, {off}",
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
pub fn invalidate_page(va: u64) {
    // SAFETY: invlpg on an identity-mapped address only drops a translation.
    unsafe { core::arch::asm!("invlpg [{0}]", in(reg) va, options(nostack, preserves_flags)) };
}

/// Drops every TLB entry, global ones included. Reloading CR3 keeps entries of
/// pages mapped with the global bit, so CR4.PGE is toggled instead: clearing it
/// flushes the whole TLB.
pub fn flush_tlb() {
    // SAFETY: toggling CR4.PGE only invalidates translations; the tables are unchanged.
    unsafe {
        core::arch::asm!(
            "mov {cr4}, cr4",
            "mov {tmp}, {cr4}",
            "and {tmp}, {pge_off}",
            "mov cr4, {tmp}",
            "mov cr4, {cr4}",
            cr4 = out(reg) _,
            tmp = out(reg) _,
            pge_off = const !(1u64 << 7),
            options(nostack),
        );
    }
}
