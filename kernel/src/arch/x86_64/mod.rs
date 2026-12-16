// SPDX-License-Identifier: Apache-2.0
//! x86-64: entry point, port I/O, time stamp counter, idle.

use core::arch::{asm, global_asm};

pub mod apic;
mod exceptions;
pub mod trampoline;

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

/// Jumps to the high alias and continues on a fresh stack. The old frames are abandoned,
/// so no boot-stack word is rewritten (D65).
///
/// # Safety
/// Both aliases of the kernel and the boot stack are mapped. Interrupts are masked.
/// `stack_end` is the low address one past the boot stack.
pub unsafe fn enter_higher_half(stack_end: u64) -> ! {
    let off = tindr_paging::DIRECT_OFFSET;
    let top = (stack_end + off) & !0xF;
    // SAFETY: the high alias of the next instruction is mapped. RSP becomes the high
    // top of the boot stack, which is empty; `boot_high` does not return here.
    unsafe {
        core::arch::asm!(
            "lea rax, [rip + 2f]",
            "add rax, rcx",
            "mov rsp, rdx",
            "jmp rax",
            "2:",
            "call {cont}",
            "ud2",
            in("rcx") off,
            in("rdx") top,
            cont = sym crate::boot_high,
            options(noreturn),
        );
    }
}

/// Loads `root` into CR3. Kernel mappings live in the high half, which every Task shares.
pub fn switch_address_space(root: u64) {
    // SAFETY: `root` is a PML4 with the kernel half shared. `mov cr3` flushes the TLB.
    unsafe {
        core::arch::asm!("mov cr3, {root}", root = in(reg) root, options(nostack));
    }
}

pub use exceptions::{
    BootCtx, build_kernel_frame, build_user_frame, capture_boot_and_enter, frame_user_df,
    init_cpu_gs, init_user_mode, kernel_df_clear, load_idt, probe_exec, probe_write,
    raise_exception_fault_test, raise_exception_screen_test, read_user_sp, resume_boot,
    set_kernel_stack, set_syscall_result, set_user_sp, syscall_arg3, syscall_args, user_copy,
};

/// FXSAVE image. The kernel is soft-float and does not use these registers except here (D61).
#[repr(C, align(16))]
pub struct FpState {
    bytes: [u8; 512],
}

impl FpState {
    pub const fn zero() -> Self {
        Self { bytes: [0; 512] }
    }

    /// A header `fxrstor` accepts: default FCW and MXCSR.
    pub fn fresh() -> Self {
        let mut state = Self::zero();
        state.bytes[0] = 0x7F;
        state.bytes[1] = 0x03;
        state.bytes[24] = 0x80;
        state.bytes[25] = 0x1F;
        state
    }

    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.bytes.as_mut_ptr()
    }
}

/// Enables FXSAVE and user SSE. CR0.TS stays clear; the kernel does not lazy-switch.
pub fn fp_enable() {
    // SAFETY: CR4.OSFXSR/OSXMMEXCPT and a clear CR0.EM are required before fxsave.
    unsafe {
        core::arch::asm!(
            "mov {c}, cr4",
            "or {c}, {bits}",
            "mov cr4, {c}",
            "mov {c}, cr0",
            "and {c}, {not_em}",
            "or {c}, {mp}",
            "mov cr0, {c}",
            bits = const (1u64 << 9) | (1u64 << 10),
            not_em = const !(1u64 << 2),
            mp = const 1u64 << 1,
            c = out(reg) _,
            options(nostack),
        );
    }
}

/// Writes the current FXSAVE image to `area` (16-byte aligned).
pub fn fp_save(area: *mut u8) {
    // SAFETY: `area` is a 512-byte 16-aligned buffer. The kernel is soft-float, so the
    // compiler holds no live values in the XMM registers this reads.
    unsafe {
        core::arch::asm!("fxsave64 [{area}]", area = in(reg) area, options(nostack));
    }
}

/// Restores an FXSAVE image.
pub fn fp_restore(area: *const u8) {
    // SAFETY: `area` was produced by [`FpState::fresh`] or [`fp_save`].
    unsafe {
        core::arch::asm!("fxrstor64 [{area}]", area = in(reg) area, options(nostack));
    }
}

/// The current kernel stack pointer.
pub fn kernel_sp() -> u64 {
    let sp: u64;
    // SAFETY: reading RSP has no side effects.
    unsafe {
        core::arch::asm!("mov {sp}, rsp", sp = out(reg) sp, options(nomem, nostack, preserves_flags));
    }
    sp
}

/// Delivers an NMI to this CPU and checks that the handler ran on the IST stack.
pub fn prove_nmi_stack() -> Result<(), &'static str> {
    let before = exceptions::nmi_hits();
    apic::send_self_nmi();
    for _ in 0..1_000_000 {
        if exceptions::nmi_hits() != before {
            return exceptions::nmi_used_ist();
        }
        core::hint::spin_loop();
    }
    Err("the self-NMI was not delivered")
}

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
