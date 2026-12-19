// SPDX-License-Identifier: Apache-2.0
//! M14 T7 QEMU test: a forbidden write or instruction fetch faults in user mode.
//!
//! Mode 0 writes to a code page, mode 1 executes a ret gadget in writable data,
//! and mode 2 executes a ret gadget on the stack. Each must be killed with a
//! page fault before it can print `wx-bad`.

#![no_std]
#![no_main]

use zelqa_rt::{SYS_YIELD, exit_now, say, syscall};

/// Writable user data page (PT_LOAD RW, NX).
static mut WX_DATA: [u64; 2] = [0; 2];

#[inline(never)]
fn code_target() -> u64 {
    7
}

unsafe extern "C" {
    fn wx_jump(addr: u64);
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global wx_jump",
    "wx_jump:",
    "call rdi",
    "ret",
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".global wx_jump",
    "wx_jump:",
    "stp x29, x30, [sp, #-16]!",
    "mov x29, sp",
    "blr x0",
    "ldp x29, x30, [sp], #16",
    "ret",
);

fn write_ret(addr: u64) {
    // SAFETY: the caller passes a mapped writable data or stack slot.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        (addr as *mut u8).write_volatile(0xC3);
        #[cfg(target_arch = "aarch64")]
        (addr as *mut u32).write_volatile(0xD65F_03C0);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(mode: u64, _a1: u64, _a2: u64) -> i32 {
    // A harmless syscall first, so the kernel samples its stack pointer.
    let _ = syscall(SYS_YIELD, 0, 0, 0, 0);
    say("wx-ready");
    match mode {
        0 => {
            let code = code_target as usize as u64;
            // SAFETY: the page is mapped USER_CODE (read-execute, no write).
            unsafe { (code as *mut u8).write_volatile(0) };
        }
        1 => {
            let data = core::ptr::addr_of_mut!(WX_DATA) as u64;
            write_ret(data);
            // SAFETY: the page is mapped USER_DATA (read-write, NX); the jump
            // must fault. If it returns, W^X is not in force.
            unsafe { wx_jump(data) };
        }
        2 => {
            let mut slot = [0u64; 2];
            let stack = slot.as_mut_ptr() as u64;
            write_ret(stack);
            // SAFETY: the stack is mapped USER_DATA (read-write, NX); the jump
            // must fault. If it returns, W^X is not in force.
            unsafe { wx_jump(stack) };
        }
        _ => {}
    }
    say("wx-bad");
    exit_now(1)
}
