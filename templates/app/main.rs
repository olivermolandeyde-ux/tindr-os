// SPDX-License-Identifier: Apache-2.0
//! ZELQA app template: Rust source built with the SDK.
#![no_std]
#![no_main]

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    zelqa_rt::say("sdk-app-ok\n");
    0
}
