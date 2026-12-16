// SPDX-License-Identifier: Apache-2.0
//! M6 demo service for Hearth.
//!
//! Attempt 0 writes `svc-start` and takes a page fault at an unmapped address
//! in the user window. Hearth receives the crash event and starts attempt 1,
//! which writes `svc-restarted` and stays alive (yielding forever).
#![no_std]
#![no_main]

const UNMAPPED_VA: u64 = 0x0000_0040_00E0_0000;

#[unsafe(no_mangle)]
pub extern "C" fn tindr_main(attempt: u64, _a1: u64, _a2: u64) -> i32 {
    if attempt == 0 {
        tindr_rt::say("svc-start");
        // SAFETY: this user address is inside the 16 MiB user window but is
        // never mapped for this Task. The store must fault and kill the Task.
        unsafe { (UNMAPPED_VA as *mut u8).write_volatile(1) };
        tindr_rt::say("svc-bad");
        return 2;
    }
    tindr_rt::say("svc-restarted");
    loop {
        tindr_rt::yield_now();
    }
}
