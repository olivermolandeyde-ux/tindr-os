// SPDX-License-Identifier: Apache-2.0
//! AArch64: entry point, generic timer counter, idle.

use core::arch::{asm, global_asm};

pub mod ap;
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

/// Jumps to the high alias and continues on a fresh stack. The old frames are abandoned,
/// so no boot-stack word is rewritten (D65).
///
/// # Safety
/// Both aliases of the kernel and the boot stack are mapped. Interrupts are masked.
/// `stack_end` is the low address one past the boot stack.
pub unsafe fn enter_higher_half(stack_end: u64) -> ! {
    let off = tindr_paging::DIRECT_OFFSET;
    let top = (stack_end + off) & !0xF;
    // SAFETY: the high alias of the next instruction is mapped. SP becomes the high
    // top of the boot stack; `boot_high` does not return here.
    unsafe {
        core::arch::asm!(
            "adr x9, 2f",
            "add x9, x9, x10",
            "mov sp, x11",
            "br x9",
            "2:",
            "bl {cont}",
            "udf #0",
            in("x10") off,
            in("x11") top,
            cont = sym crate::boot_high,
            options(noreturn),
        );
    }
}

/// Loads `root` into TTBR0_EL1 and invalidates the TLB. TTBR1 (the kernel) stays.
///
/// User translations are not global, but the kernel's low identity map is, so a full
/// EL1 invalidation is required. The direct map in TTBR1 is refilled on the next access.
pub fn switch_address_space(root: u64) {
    // SAFETY: `root` is a TTBR0 the caller built. We are at EL1 after the boot drop.
    unsafe {
        core::arch::asm!(
            "msr ttbr0_el1, {root}",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            root = in(reg) root,
            options(nostack),
        );
    }
}

pub use exceptions::{
    BootCtx, build_kernel_frame, build_user_frame, capture_boot_and_enter, frame_user_df,
    init_user_mode, kernel_df_clear, load_vectors, probe_exec, probe_write,
    raise_exception_fault_test, raise_exception_screen_test, read_user_sp, resume_boot,
    set_kernel_stack, set_syscall_result, set_user_sp, syscall_arg3, syscall_args, user_copy,
    vectors_are_distinct,
};

/// Saved SIMD state. The kernel is soft-float and only touches these registers here (D61).
#[repr(C, align(16))]
pub struct FpState {
    bytes: [u8; 544],
}

impl FpState {
    pub const fn zero() -> Self {
        Self { bytes: [0; 544] }
    }

    pub fn fresh() -> Self {
        Self::zero()
    }

    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.bytes.as_mut_ptr()
    }
}

/// Allows FP/SIMD at EL0 and EL1 so user code and the switch path do not trap.
pub fn fp_enable() {
    // SAFETY: CPACR_EL1.FPEN = 0b11. We are at EL1 after the boot drop.
    unsafe {
        core::arch::asm!(
            "mrs {t}, cpacr_el1",
            "orr {t}, {t}, {fpen}",
            "msr cpacr_el1, {t}",
            "isb",
            fpen = const 3u64 << 20,
            t = out(reg) _,
            options(nostack),
        );
    }
}

/// Saves q0–q31, FPSR and FPCR.
///
/// The encodings are raw `.inst` words because this kernel is built soft-float, so the
/// assembler rejects `q` registers. The words are `stp qN, qN+1, [x10, #off]` and the
/// FPSR/FPCR stores, with the pointer in x10.
pub fn fp_save(area: *mut u8) {
    // SAFETY: `area` is 544 bytes and 16-aligned. The compiler does not allocate SIMD
    // registers (soft-float). x10 holds `area`; x11 and x12 are scratch.
    unsafe {
        core::arch::asm!(
            ".inst 0xad000540",
            ".inst 0xad010d42",
            ".inst 0xad021544",
            ".inst 0xad031d46",
            ".inst 0xad042548",
            ".inst 0xad052d4a",
            ".inst 0xad06354c",
            ".inst 0xad073d4e",
            ".inst 0xad084550",
            ".inst 0xad094d52",
            ".inst 0xad0a5554",
            ".inst 0xad0b5d56",
            ".inst 0xad0c6558",
            ".inst 0xad0d6d5a",
            ".inst 0xad0e755c",
            ".inst 0xad0f7d5e",
            ".inst 0xd53b442b",
            ".inst 0xd53b440c",
            ".inst 0xf901014b",
            ".inst 0xf901054c",
            in("x10") area,
            out("x11") _,
            out("x12") _,
            options(nostack),
        );
    }
}

/// Restores q0–q31, FPSR and FPCR. See [`fp_save`] for why the words are raw.
pub fn fp_restore(area: *const u8) {
    // SAFETY: `area` was written by [`fp_save`] or is zero. x10 is the pointer.
    unsafe {
        core::arch::asm!(
            ".inst 0xad400540",
            ".inst 0xad410d42",
            ".inst 0xad421544",
            ".inst 0xad431d46",
            ".inst 0xad442548",
            ".inst 0xad452d4a",
            ".inst 0xad46354c",
            ".inst 0xad473d4e",
            ".inst 0xad484550",
            ".inst 0xad494d52",
            ".inst 0xad4a5554",
            ".inst 0xad4b5d56",
            ".inst 0xad4c6558",
            ".inst 0xad4d6d5a",
            ".inst 0xad4e755c",
            ".inst 0xad4f7d5e",
            ".inst 0xf941014b",
            ".inst 0xf941054c",
            ".inst 0xd51b442b",
            ".inst 0xd51b440c",
            in("x10") area,
            out("x11") _,
            out("x12") _,
            options(nostack),
        );
    }
}

/// The current kernel stack pointer (SP_EL1 while a user Weave is current).
pub fn kernel_sp() -> u64 {
    let sp: u64;
    // SAFETY: reading SP has no side effects. In the exception handler this is SP_EL1.
    unsafe {
        core::arch::asm!("mov {sp}, sp", sp = out(reg) sp, options(nomem, nostack, preserves_flags));
    }
    sp
}

/// Flushes one page from every EL1 TLB that can see it.
pub fn invalidate_page(va: u64) {
    let el = mmu::current_el();
    // SAFETY: `vae1is` drops that VA for all ASIDs at EL1. EL2 still has no
    // per-page form we use, so it keeps the full flush.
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
                "tlbi vae1is, {va}",
                "dsb ish",
                "isb",
                va = in(reg) va >> 12,
                options(nostack),
            );
        }
    }
}

/// Drops every EL1 TLB entry, global ones included.
pub fn flush_tlb() {
    // SAFETY: a full EL1 invalidation. Used when a shootdown timed out.
    unsafe {
        core::arch::asm!(
            "dsb ishst",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            options(nostack),
        );
    }
}
