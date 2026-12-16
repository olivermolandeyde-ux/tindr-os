// SPDX-License-Identifier: Apache-2.0
//! Secondary-CPU entry. The bytes are copied to a physical frame and PSCI
//! starts the CPU there with the MMU off.

core::arch::global_asm!(
    ".globl ap_entry",
    ".globl ap_data",
    ".globl ap_entry_end",
    "ap_entry:",
    "mrs x9, CurrentEL",
    "ubfx x9, x9, #2, #2",
    "cmp x9, #2",
    "b.ne 1f",
    "adr x10, ap_data",
    "ldr x11, [x10, #0]",
    "msr ttbr0_el1, x11",
    "ldr x11, [x10, #8]",
    "msr ttbr1_el1, x11",
    "ldr x11, [x10, #16]",
    "msr mair_el1, x11",
    "ldr x11, [x10, #24]",
    "msr tcr_el1, x11",
    "ldr x11, [x10, #32]",
    "msr sctlr_el1, x11",
    "mov x11, #1",
    "lsl x11, x11, #31",
    "msr hcr_el2, x11",
    "mov x11, #0x3c5",
    "msr spsr_el2, x11",
    "adr x11, 1f",
    "msr elr_el2, x11",
    "isb",
    "eret",
    "1:",
    "adr x10, ap_data",
    "ldr x11, [x10, #0]",
    "msr ttbr0_el1, x11",
    "ldr x11, [x10, #8]",
    "msr ttbr1_el1, x11",
    "ldr x11, [x10, #16]",
    "msr mair_el1, x11",
    "ldr x11, [x10, #24]",
    "msr tcr_el1, x11",
    "dsb ish",
    "tlbi vmalle1",
    "dsb ish",
    "isb",
    "ldr x11, [x10, #32]",
    "msr sctlr_el1, x11",
    "isb",
    "ldr x11, [x10, #40]",
    "mov sp, x11",
    "ldr x0, [x10, #56]",
    "ldr x11, [x10, #48]",
    "br x11",
    ".align 3",
    "ap_data:",
    ".quad 0",
    ".quad 0",
    ".quad 0",
    ".quad 0",
    ".quad 0",
    ".quad 0",
    ".quad 0",
    ".quad 0",
    "ap_entry_end:",
);

unsafe extern "C" {
    static ap_entry: u8;
    static ap_data: u8;
    static ap_entry_end: u8;
}

/// The startup blob and the byte offset of its seven quadwords.
pub fn image() -> (&'static [u8], usize) {
    let start = core::ptr::addr_of!(ap_entry) as usize;
    let data = core::ptr::addr_of!(ap_data) as usize;
    let end = core::ptr::addr_of!(ap_entry_end) as usize;
    // SAFETY: `ap_entry` .. `ap_entry_end` is the contiguous startup blob above.
    let bytes = unsafe { core::slice::from_raw_parts(core::ptr::addr_of!(ap_entry), end - start) };
    (bytes, data - start)
}

/// Asks the firmware to start one CPU. `0` is success.
///
/// QEMU's `virt` machine has no EL3 unless TrustZone is on, so `SMC` is
/// undefined. PSCI is reached with `HVC` (D76).
pub fn cpu_on(mpidr: u64, entry: u64, context: u64) -> u64 {
    let mut result: u64;
    // SAFETY: HVC is the PSCI conduit on this machine. x0 is the function id
    // on both sides of the call.
    unsafe {
        core::arch::asm!(
            "hvc #0",
            inlateout("x0") 0xC400_0003u64 => result,
            in("x1") mpidr,
            in("x2") entry,
            in("x3") context,
            options(nostack),
        );
    }
    result
}

pub fn mpidr() -> u64 {
    let id: u64;
    // SAFETY: reading MPIDR_EL1 has no side effects.
    unsafe {
        core::arch::asm!("mrs {0}, mpidr_el1", out(reg) id, options(nomem, nostack, preserves_flags));
    }
    id & 0x0000_00FF_00FF_FFFF
}

pub fn ttbr0() -> u64 {
    let v: u64;
    // SAFETY: reading TTBR0_EL1 has no side effects.
    unsafe {
        core::arch::asm!("mrs {0}, ttbr0_el1", out(reg) v, options(nomem, nostack, preserves_flags))
    };
    v
}

pub fn ttbr1() -> u64 {
    let v: u64;
    // SAFETY: reading TTBR1_EL1 has no side effects.
    unsafe {
        core::arch::asm!("mrs {0}, ttbr1_el1", out(reg) v, options(nomem, nostack, preserves_flags))
    };
    v
}

pub fn mair() -> u64 {
    let v: u64;
    // SAFETY: reading MAIR_EL1 has no side effects.
    unsafe {
        core::arch::asm!("mrs {0}, mair_el1", out(reg) v, options(nomem, nostack, preserves_flags))
    };
    v
}

pub fn tcr() -> u64 {
    let v: u64;
    // SAFETY: reading TCR_EL1 has no side effects.
    unsafe {
        core::arch::asm!("mrs {0}, tcr_el1", out(reg) v, options(nomem, nostack, preserves_flags))
    };
    v
}

pub fn sctlr() -> u64 {
    let v: u64;
    // SAFETY: reading SCTLR_EL1 has no side effects.
    unsafe {
        core::arch::asm!("mrs {0}, sctlr_el1", out(reg) v, options(nomem, nostack, preserves_flags))
    };
    v
}
