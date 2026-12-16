// SPDX-License-Identifier: Apache-2.0
//! The only architecture-specific parts of the loader: the counter and the jump to the kernel.

use zelqa_bootinfo::BootInfo;

#[cfg(target_arch = "x86_64")]
pub const MACHINE: zelqa_elf::Machine = zelqa_elf::Machine::X86_64;
#[cfg(target_arch = "aarch64")]
pub const MACHINE: zelqa_elf::Machine = zelqa_elf::Machine::Aarch64;

/// Free-running counter: TSC on x86-64, CNTVCT_EL0 on AArch64.
pub fn ticks() -> u64 {
    #[cfg(target_arch = "x86_64")]
    // SAFETY: RDTSC has no side effects.
    let t = unsafe { core::arch::x86_64::_rdtsc() };
    #[cfg(target_arch = "aarch64")]
    let t = {
        let v: u64;
        // SAFETY: reading the virtual counter has no side effects.
        unsafe {
            core::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nomem, nostack))
        };
        v
    };
    t
}

/// Counter frequency in Hz; 0 when the architecture does not define it (x86 TSC).
pub fn ticks_per_second() -> u64 {
    #[cfg(target_arch = "x86_64")]
    let f = 0;
    #[cfg(target_arch = "aarch64")]
    let f = {
        let v: u64;
        // SAFETY: reading CNTFRQ_EL0 has no side effects.
        unsafe { core::arch::asm!("mrs {}, cntfrq_el0", out(reg) v, options(nomem, nostack)) };
        v
    };
    f
}

/// Jumps to the kernel entry point with `info` as the first argument (the kernel's ABI is
/// System V on x86-64 and AAPCS64 on AArch64, while UEFI code uses the Microsoft ABI on x86-64).
///
/// # Safety
/// `entry` must be the relocated entry point of a validated kernel image in executable memory,
/// boot services must have been exited, and `info` must stay valid forever.
pub unsafe fn enter_kernel(entry: u64, info: *const BootInfo) -> ! {
    #[cfg(target_arch = "x86_64")]
    type Entry = extern "sysv64" fn(*const BootInfo) -> !;
    #[cfg(target_arch = "aarch64")]
    type Entry = extern "C" fn(*const BootInfo) -> !;
    // SAFETY: per the function contract, `entry` is a function with this signature.
    let f: Entry = unsafe { core::mem::transmute::<usize, Entry>(entry as usize) };
    f(info)
}
