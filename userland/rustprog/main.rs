// SPDX-License-Identifier: Apache-2.0
//! M6 Rust program: uses the Rust runtime and the allocator through `alloc`.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

#[unsafe(no_mangle)]
pub extern "C" fn tindr_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let mut v: Vec<u64> = Vec::new();
    for i in 0..2000u64 {
        v.push(i.wrapping_mul(3).wrapping_add(1));
    }
    if v.len() != 2000 || v[1234] != 1234 * 3 + 1 {
        tindr_rt::say("rust-bad");
        return 1;
    }
    let boxed: Box<[u8; 64]> = Box::new([0x5A; 64]);
    if boxed.iter().any(|&b| b != 0x5A) {
        tindr_rt::say("rust-bad");
        return 1;
    }
    let name = String::from("Tindr");
    if name.len() != 5 || !name.starts_with("Tin") {
        tindr_rt::say("rust-bad");
        return 1;
    }
    drop(v);
    drop(boxed);
    // A large allocation forces the heap to grow through SYS_HEAP_GROW.
    let mut big: Vec<u8> = Vec::with_capacity(200_000);
    big.resize(200_000, 0x3C);
    if big[0] != 0x3C || big[199_999] != 0x3C {
        tindr_rt::say("rust-bad");
        return 1;
    }
    drop(big);
    tindr_rt::say("rust-ok");
    0
}
