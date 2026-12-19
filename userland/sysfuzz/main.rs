// SPDX-License-Identifier: Apache-2.0
//! M14 T10 syscall fuzzer: deterministic streams of arbitrary syscall numbers
//! and arguments from several Tasks.
//!
//! `arg0` is the Task's fixed seed and `arg1` is the number of iterations.
//! Arguments mix invalid and kernel addresses, negative and huge lengths, small
//! handle guesses, and a valid ASCII buffer so parsers and copy paths are hit
//! with both bad and well-formed values. `SYS_EXIT` is replaced with an unknown
//! number so the Task always reaches its completion marker; `SYS_WRITE` never
//! gets the valid buffer so random bytes do not flood the console. Kernel
//! Phase::SysFuzz refuses blocking waits and destructive setup calls.

#![no_std]
#![no_main]

use zelqa_rt::{SYS_EXIT, SYS_YIELD, exit_now, say, syscall};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn pick_arg(rng: &mut Rng, buf: u64) -> u64 {
    let r = rng.next();
    if r % 5 == 0 {
        return match (r >> 8) % 4 {
            0 => buf,
            1 => buf.wrapping_add(8),
            2 => buf.wrapping_add(64),
            _ => buf.wrapping_sub(8),
        };
    }
    match (r >> 8) % 14 {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        4 => 4,
        5 => 8,
        6 => 16,
        7 => 64,
        8 => 0xdead,
        9 => 0x4000_0000,
        10 => 0xffff_8000_0000_0000,
        11 => u64::MAX,
        12 => u64::MAX - 0x1000,
        _ => rng.next(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(seed: u64, iterations: u64, _arg2: u64) -> i32 {
    let mut rng = Rng(seed ^ 0xA5A5_5A5A_C3C3_3C3C);
    let mut buf = [b'a'; 256];
    for b in &mut buf {
        // Printable ASCII letters and digits only, so a random path is valid
        // UTF-8 but cannot name an existing file or initrd entry.
        let r = rng.next() % 36;
        *b = if r < 26 { b'a' + r as u8 } else { b'0' + (r - 26) as u8 };
    }
    let buf_ptr = buf.as_mut_ptr() as u64;
    let iterations = if iterations == 0 { 1000 } else { iterations };

    // The first syscall makes the kernel check its stack pointer.
    let _ = syscall(SYS_YIELD, 0, 0, 0, 0);
    for _ in 0..iterations {
        let r = rng.next();
        let mut num = r % 68;
        if r & 0x1f == 0 {
            num = rng.next();
        }
        if num == SYS_EXIT {
            num = 63;
        }
        let mut a0 = pick_arg(&mut rng, buf_ptr);
        let a1 = pick_arg(&mut rng, buf_ptr);
        let a2 = pick_arg(&mut rng, buf_ptr);
        let a3 = pick_arg(&mut rng, buf_ptr);
        if num == zelqa_rt::SYS_WRITE {
            // Never pass the valid buffer to write: keep the serial log clean.
            a0 = match rng.next() % 4 {
                0 => 0,
                1 => 0xdead,
                2 => 0x4000_0000,
                _ => 0xffff_8000_0000_0000,
            };
        }
        let _ = syscall(num, a0, a1, a2, a3);
    }
    say("sysfuzz-done");
    exit_now(0)
}
