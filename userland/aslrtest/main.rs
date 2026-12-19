// SPDX-License-Identifier: Apache-2.0
//! M14 T6 QEMU test: report the code, stack and heap addresses this Task got.
//!
//! The program uses no fixed address. It takes the address of `zelqa_main`,
//! reads the current stack pointer, and asks `SYS_HEAP_GROW` for its first
//! page. The kernel checks the line against the Task's windows and compares
//! four spawns of this ELF.

#![no_std]
#![no_main]

use zelqa_rt::{SYS_HEAP_GROW, exit_now, syscall, write};

fn fail() -> ! {
    zelqa_rt::say("aslr-bad");
    exit_now(1)
}

#[cfg(target_arch = "x86_64")]
fn stack_pointer() -> u64 {
    let sp: u64;
    // SAFETY: reading the stack pointer has no side effects.
    unsafe {
        core::arch::asm!(
            "mov {}, rsp",
            out(reg) sp,
            options(nomem, nostack, preserves_flags),
        );
    }
    sp
}

#[cfg(target_arch = "aarch64")]
fn stack_pointer() -> u64 {
    let sp: u64;
    // SAFETY: reading the stack pointer has no side effects.
    unsafe {
        core::arch::asm!(
            "mov {}, sp",
            out(reg) sp,
            options(nomem, nostack, preserves_flags),
        );
    }
    sp
}

fn put_hex(dst: &mut [u8], value: u64) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, slot) in dst.iter_mut().enumerate() {
        let shift = (15 - i) * 4;
        *slot = HEX[((value >> shift) & 0xf) as usize];
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(role: u64, _a1: u64, _a2: u64) -> i32 {
    if role >= 4 {
        fail();
    }
    let code = zelqa_main as usize as u64;
    let stack = stack_pointer();
    let heap = syscall(SYS_HEAP_GROW, 1, 0, 0, 0);
    if heap == 0 || heap > u64::MAX - 64 || heap & 0xfff != 0 {
        fail();
    }
    // The returned page must really be mapped in this Task.
    let marker = 0xA5A5_0000_u64 ^ role;
    // SAFETY: `SYS_HEAP_GROW` returned this writable page in our address space.
    unsafe {
        (heap as *mut u64).write_volatile(marker);
        if (heap as *const u64).read_volatile() != marker {
            fail();
        }
    }
    if code == 0 || stack == 0 || code == stack || code == heap || stack == heap {
        fail();
    }
    let mut buf = [b' '; 57];
    buf[..5].copy_from_slice(b"aslr ");
    buf[5] = b'0' + role as u8;
    put_hex(&mut buf[7..23], code);
    put_hex(&mut buf[24..40], stack);
    put_hex(&mut buf[41..57], heap);
    if write(&buf) != buf.len() as u64 {
        fail();
    }
    0
}
