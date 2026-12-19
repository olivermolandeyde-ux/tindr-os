// SPDX-License-Identifier: Apache-2.0
//! M14 T9 QEMU test: escape attempts must be rejected.
//!
//! Mode 0 (victim) writes and reads the private page at `arg0` passed by the
//! kernel and exits 0. Mode 1 reads the same virtual address in its own
//! address space and must fault. Mode 2 reads a kernel higher-half address and
//! must fault. Mode 3 tries invalid handles and a Memory handle as a device
//! and must see errors and exit 0. Mode 4 writes code and mode 5 executes a
//! ret gadget in writable data; both must fault. Any success prints `sec-bad`.

#![no_std]
#![no_main]

use zelqa_rt::{
    ERR_BAD_HANDLE, ERR_DENIED, SYS_MEM_CREATE, SYS_SEND, dev_config, dev_irq, dev_mmio, exit_now,
    say, syscall, close,
};

/// Writable user data page (PT_LOAD RW, NX) for the execute-from-data probe.
static mut SEC_DATA: [u64; 2] = [0; 2];

#[inline(never)]
fn code_target() -> u64 {
    7
}

unsafe extern "C" {
    fn sec_jump(addr: u64);
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global sec_jump",
    "sec_jump:",
    "call rdi",
    "ret",
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".global sec_jump",
    "sec_jump:",
    "stp x29, x30, [sp, #-16]!",
    "mov x29, sp",
    "blr x0",
    "ldp x29, x30, [sp], #16",
    "ret",
);

fn write_ret(addr: u64) {
    // SAFETY: the caller passes a mapped writable data slot.
    unsafe {
        #[cfg(target_arch = "x86_64")]
        (addr as *mut u8).write_volatile(0xC3);
        #[cfg(target_arch = "aarch64")]
        (addr as *mut u32).write_volatile(0xD65F_03C0);
    }
}

fn is_error(value: u64) -> bool {
    value >= u64::MAX - 32
}

fn bad() -> ! {
    say("sec-bad");
    exit_now(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(mode: u64, arg1: u64, _arg2: u64) -> i32 {
    // A harmless syscall and write first, so the kernel samples its stack
    // pointer and checks PAN/SMAP on the syscall entry path.
    let _ = syscall(1, 0, 0, 0, 0);
    say("sec-ready");
    match mode {
        0 => {
            let addr = arg1;
            // SAFETY: the kernel mapped this Task's private page at `arg1`.
            unsafe {
                (addr as *mut u8).write_volatile(0x5A);
                if (addr as *const u8).read_volatile() == 0x5A {
                    say("sec-victim-ok");
                    exit_now(0);
                }
            }
        }
        1 => {
            // SAFETY: `arg1` is the victim's page; this Task has no mapping
            // there, so the load must fault before returning.
            let value = unsafe { (arg1 as *const u8).read_volatile() };
            if value == 0x5A {
                return bad();
            }
        }
        2 => {
            const KERNEL_VA: u64 = 0xffff_8000_0000_0000;
            // SAFETY: a kernel higher-half address must fault in user mode.
            let value = unsafe { (KERNEL_VA as *const u8).read_volatile() };
            if value == 0 {
                return bad();
            }
        }
        3 => {
            let bogus = 0xdead_u64;
            if close(bogus) != ERR_BAD_HANDLE {
                return bad();
            }
            let msg = b"x";
            let send = syscall(SYS_SEND, bogus, msg.as_ptr() as u64, 1, 0);
            if send != ERR_BAD_HANDLE {
                return bad();
            }
            if dev_mmio(bogus, 0) != ERR_BAD_HANDLE {
                return bad();
            }
            let mem = syscall(SYS_MEM_CREATE, 1, 0, 0, 0);
            if is_error(mem) {
                return bad();
            }
            if dev_mmio(mem, 0) != ERR_DENIED {
                return bad();
            }
            let mut cfg = [0u8; 4];
            if dev_config(mem, 0, &mut cfg) != ERR_DENIED {
                return bad();
            }
            if dev_irq(mem, mem) != ERR_DENIED {
                return bad();
            }
            if syscall(SYS_SEND, mem, msg.as_ptr() as u64, 1, 0) != ERR_DENIED {
                return bad();
            }
            if close(mem) != 0 {
                return bad();
            }
            say("sec-handles-ok");
            exit_now(0);
        }
        4 => {
            let code = code_target as usize as u64;
            // SAFETY: the page is mapped USER_CODE (read-execute, no write).
            unsafe { (code as *mut u8).write_volatile(0) };
        }
        5 => {
            let data = core::ptr::addr_of_mut!(SEC_DATA) as u64;
            write_ret(data);
            // SAFETY: the page is mapped USER_DATA (read-write, NX); the jump
            // must fault. If it returns, W^X is not in force.
            unsafe { sec_jump(data) };
        }
        _ => {}
    }
    bad()
}
