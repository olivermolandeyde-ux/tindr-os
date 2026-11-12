// SPDX-License-Identifier: Apache-2.0
//! Tiny user-mode programs for the M3 Weave tests, as raw instruction bytes.
//!
//! Each looping Weave is entered with two registers already set (x86-64: r12 is the
//! pointer and r13 the length; AArch64: x19 and x20) and then writes, spins in user
//! mode so the 10 ms tick can preempt, and loops. The crash program is one undefined
//! instruction.

/// Recognised names written by the four looping Weaves (`qemu:weaves`).
pub const NAMES: [&str; 4] = ["alfa", "brav", "char", "delta"];

/// Name of the Weave that is expected to die in `qemu:weave-crash`.
pub const CRASH_NAME: &str = "crash";

/// User-mode write / spin / loop. The syscall number lives in rax (x86-64) or x8 (AArch64).
#[cfg(target_arch = "x86_64")]
pub const LOOP_CODE: &[u8] = &[
    0x48, 0xC7, 0xC0, 0x00, 0x00, 0x00, 0x00, // mov rax, 0 (SYS_WRITE)
    0x4C, 0x89, 0xE7, // mov rdi, r12
    0x4C, 0x89, 0xEE, // mov rsi, r13
    0x0F, 0x05, // syscall
    0x48, 0xC7, 0xC1, 0x00, 0x09, 0x3D, 0x00, // mov rcx, 4_000_000
    0x48, 0xFF, 0xC9, // dec rcx
    0x75, 0xFB, // jnz $-5
    0xEB, 0xE3, // jmp start
];

/// `ud2`.
#[cfg(target_arch = "x86_64")]
pub const CRASH_CODE: &[u8] = &[0x0F, 0x0B];

/// `udf #0`.
#[cfg(target_arch = "aarch64")]
pub const CRASH_CODE: &[u8] = &[0x00, 0x00, 0x00, 0x00];

#[cfg(target_arch = "aarch64")]
pub const LOOP_CODE: &[u8] = &[
    0x08, 0x00, 0x80, 0xD2, // mov x8, #0
    0xE0, 0x03, 0x13, 0xAA, // mov x0, x19
    0xE1, 0x03, 0x14, 0xAA, // mov x1, x20
    0x01, 0x00, 0x00, 0xD4, // svc #0
    0x02, 0x20, 0x81, 0xD2, // movz x2, #0x0900
    0xA2, 0x07, 0xA0, 0xF2, // movk x2, #0x3D, lsl #16
    0x42, 0x04, 0x00, 0xF1, // subs x2, x2, #1
    0xE1, 0xFF, 0xFF, 0x54, // b.ne $-4
    0xF8, 0xFF, 0xFF, 0x17, // b start
];
