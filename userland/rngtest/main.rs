// SPDX-License-Identifier: Apache-2.0
//! M14 T5 QEMU test: `SYS_RANDOM` returns fresh, non-zero bytes within bounds.

#![no_std]
#![no_main]

use zelqa_rt::{ERR_FAULT, ERR_TOO_BIG, SYS_RANDOM, exit_now, say, syscall};

fn fail() -> ! {
    say("rng-bad");
    exit_now(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let mut a = [0u8; 32];
    let mut b = [0u8; 32];
    if syscall(SYS_RANDOM, a.as_mut_ptr() as u64, 32, 0, 0) != 32 {
        fail();
    }
    if syscall(SYS_RANDOM, b.as_mut_ptr() as u64, 32, 0, 0) != 32 {
        fail();
    }
    if a == b || a.iter().all(|&v| v == 0) || b.iter().all(|&v| v == 0) {
        fail();
    }
    let mut big = [0u8; 1024];
    if syscall(SYS_RANDOM, big.as_mut_ptr() as u64, 1024, 0, 0) != 1024 {
        fail();
    }
    let mut seen = [false; 256];
    let mut distinct = 0u32;
    for &v in &big {
        if !seen[v as usize] {
            seen[v as usize] = true;
            distinct += 1;
        }
    }
    if big.iter().all(|&v| v == 0) || distinct < 100 {
        fail();
    }
    if syscall(SYS_RANDOM, 0, 0, 0, 0) != 0 {
        fail();
    }
    if syscall(SYS_RANDOM, 8, 32, 0, 0) != ERR_FAULT {
        fail();
    }
    if syscall(SYS_RANDOM, big.as_mut_ptr() as u64, 4097, 0, 0) != ERR_TOO_BIG {
        fail();
    }
    say("rng-ok");
    0
}
