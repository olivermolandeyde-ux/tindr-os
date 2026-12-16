// SPDX-License-Identifier: Apache-2.0
//! Tiny user-mode programs for the M3 Weave tests.
//!
//! They are assembled with the kernel into `.rodata` and copied into the user text
//! page; every program is position independent (relative branches and PC-relative
//! string addresses only). The syscall number is in rax (x86-64) or x8 (AArch64).
//!
//! - **loop**: entered with a string pointer and length in r12/r13 (x19/x20). It
//!   pushes both to its user stack once, zeroes the registers, and from then on reads
//!   them from the stack for every `write`, spinning in user mode in between so the
//!   10 ms tick can preempt. The name lives only on the stack, so a wrong stack faults
//!   and a stack shared with another Weave makes it write that Weave's name. On x86-64
//!   it spins with the direction flag set, so the timer interrupt enters the kernel
//!   with DF = 1.
//! - On x86-64 the crash and fault programs also set the direction flag first.
//! - **crash**: one undefined instruction.
//! - **probe**: calls `write` with an unmapped pointer and with a kernel pointer and
//!   checks for `ERR_FAULT` both times, makes an unknown syscall and checks for the
//!   error value, reports
//!   [`PROBE_OK`], then exits. Anything after the `exit` (or a wrong error value)
//!   reports [`PROBE_BAD`] forever.
//! - **fault**: one store to address 0, which is never mapped.
//! - **yield**: writes [`YIELD_MSG`], calls `yield`, and repeats without spinning.

#[cfg(target_arch = "x86_64")]
use zelqa_sched::ERR_FAULT;
use zelqa_sched::{SYS_EXIT, SYS_WAIT, SYS_WAKE, SYS_WRITE, SYS_YIELD};

// The AArch64 probe spells these two out as immediates.
const _: () = assert!(zelqa_sched::ERR_FAULT == u64::MAX - 1);
const _: () = assert!(zelqa_paging::DIRECT_OFFSET == 0xFFFF_8000_0000_0000);

/// Recognised names written by the four looping Weaves (`qemu:weaves`).
pub const NAMES: [&str; 4] = ["alfa", "brav", "char", "delta"];

/// Name of the Weave that is expected to die in `qemu:weave-crash`.
pub const CRASH_NAME: &str = "crash";

/// Name of the Weave that is killed for a page fault in `qemu:weave-crash`.
pub const FAULT_NAME: &str = "fault";

/// Name of the Weave that yields in `qemu:syscalls`, and what it writes each round.
pub const YIELD_NAME: &str = "yielder";
pub const YIELD_MSG: &str = "yield";

/// Futex test programs and lines (M5 T8).
pub const FUTEX_WAIT_NAME: &str = "fwait";
pub const FUTEX_WAKE_NAME: &str = "fwake";
pub const FUTEX_OK: &str = "futex-ok";
pub const FUTEX_BAD: &str = "futex-bad";
pub const FUTEX_WAKE_MSG: &str = "futex-wake";

/// Name of the Weave that probes the syscall table in `qemu:syscalls`.
pub const PROBE_NAME: &str = "probe";
/// Written by the probe when the unknown syscall returned the error value.
pub const PROBE_OK: &str = "unknown-ok";
/// Written by the probe if the error value was wrong or `exit` returned.
pub const PROBE_BAD: &str = "probe-bad";
/// A syscall number that is not in the table.
pub const UNKNOWN_SYSCALL: u64 = 99;

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".pushsection .rodata.userprog, \"a\"",
    ".globl USER_LOOP_START, USER_LOOP_END, USER_CRASH_START, USER_CRASH_END",
    ".globl USER_PROBE_START, USER_PROBE_END, USER_FAULT_START, USER_FAULT_END",
    ".globl USER_YIELD_START, USER_YIELD_END",
    ".globl USER_FWAIT_START, USER_FWAIT_END, USER_FWAKE_START, USER_FWAKE_END",
    "USER_LOOP_START:",
    "push r13",
    "push r12",
    "xor r12d, r12d",
    "xor r13d, r13d",
    "user_loop_again:",
    "mov eax, {write}",
    "mov rdi, [rsp]",
    "mov rsi, [rsp + 8]",
    "syscall",
    "std",
    "mov ecx, 4000000",
    "user_loop_spin:",
    "dec rcx",
    "jnz user_loop_spin",
    "cld",
    "jmp user_loop_again",
    "USER_LOOP_END:",
    "USER_CRASH_START:",
    "std",
    "ud2",
    "USER_CRASH_END:",
    "USER_PROBE_START:",
    "mov eax, {write}",
    "xor edi, edi", // address 0: not mapped
    "mov esi, 4",
    "syscall",
    "cmp rax, {fault}",
    "jne user_probe_bad",
    "mov eax, {write}",
    "mov rdi, {kernel_va}", // readable by the kernel, not by user mode
    "mov esi, 4",
    "syscall",
    "cmp rax, {fault}",
    "jne user_probe_bad",
    "mov eax, {unknown}",
    "syscall",
    "cmp rax, -1",
    "jne user_probe_bad",
    "mov eax, {write}",
    "lea rdi, [rip + user_probe_ok_msg]",
    "mov esi, {ok_len}",
    "syscall",
    "mov eax, {exit}",
    "syscall",
    "user_probe_bad:",
    "mov eax, {write}",
    "lea rdi, [rip + user_probe_bad_msg]",
    "mov esi, {bad_len}",
    "syscall",
    "jmp user_probe_bad",
    "user_probe_ok_msg:",
    ".ascii \"unknown-ok\"",
    "user_probe_bad_msg:",
    ".ascii \"probe-bad\"",
    "USER_PROBE_END:",
    "USER_FAULT_START:",
    "std",
    "xor eax, eax",
    "mov byte ptr [rax], al",
    "USER_FAULT_END:",
    "USER_YIELD_START:",
    "mov eax, {write}",
    "lea rdi, [rip + user_yield_msg]",
    "mov esi, {yield_len}",
    "syscall",
    "mov eax, {yield_}",
    "syscall",
    "jmp USER_YIELD_START",
    "user_yield_msg:",
    ".ascii \"yield\"",
    "USER_YIELD_END:",
    "USER_FWAIT_START:",
    "xor r15d, r15d",
    "user_fwait_round:",
    "cmp r15, r14",
    "jae user_fwait_done",
    "lea rdi, [r12 + r13]",
    "mov eax, r15d",
    "inc eax",
    "mov dword ptr [rdi], eax",
    "mov eax, {wait}",
    "mov rdi, r12",
    "mov rsi, r15",
    "syscall",
    "test eax, eax",
    "jnz user_fwait_bad",
    "user_fwait_sync:",
    "mov eax, dword ptr [r12]",
    "cmp eax, r15d",
    "je user_fwait_sync",
    "mov ecx, r15d",
    "inc ecx",
    "cmp eax, ecx",
    "jne user_fwait_bad",
    "inc r15",
    "jmp user_fwait_round",
    "user_fwait_done:",
    "mov eax, {write}",
    "lea rdi, [rip + user_fwait_ok]",
    "mov esi, {fok_len}",
    "syscall",
    "mov eax, {exit}",
    "syscall",
    "user_fwait_bad:",
    "mov eax, {write}",
    "lea rdi, [rip + user_fwait_bad_msg]",
    "mov esi, {fbad_len}",
    "syscall",
    "jmp user_fwait_bad",
    "user_fwait_ok:",
    ".ascii \"futex-ok\"",
    "user_fwait_bad_msg:",
    ".ascii \"futex-bad\"",
    "USER_FWAIT_END:",
    "USER_FWAKE_START:",
    "xor r15d, r15d",
    "user_fwake_round:",
    "cmp r15, r14",
    "jae user_fwake_done",
    "xor ebx, ebx",
    "mov r8d, r15d",
    "inc r8d",
    "user_fwake_wait_ready:",
    "cmp rbx, r13",
    "jae user_fwake_ready_all",
    "mov eax, dword ptr [r12 + rbx*4 + 4]",
    "cmp eax, r8d",
    "jne user_fwake_wait_ready",
    "inc rbx",
    "jmp user_fwake_wait_ready",
    "user_fwake_ready_all:",
    "mov ecx, 20000",
    "cmp r14, 1",
    "jne user_fwake_delay_start",
    "mov ecx, 5000000",
    "user_fwake_delay_start:",
    "dec ecx",
    "jnz user_fwake_delay_start",
    "mov r8d, r15d",
    "inc r8d",
    "mov dword ptr [r12], r8d",
    "mov eax, {wake}",
    "mov rdi, r12",
    "mov rsi, r13",
    "syscall",
    "inc r15",
    "jmp user_fwake_round",
    "user_fwake_done:",
    "mov eax, {write}",
    "lea rdi, [rip + user_fwake_msg]",
    "mov esi, {wake_len}",
    "syscall",
    "mov eax, {exit}",
    "syscall",
    "user_fwake_msg:",
    ".ascii \"futex-wake\"",
    "USER_FWAKE_END:",
    ".popsection",
    write = const SYS_WRITE,
    exit = const SYS_EXIT,
    yield_ = const SYS_YIELD,
    yield_len = const YIELD_MSG.len(),
    unknown = const UNKNOWN_SYSCALL,
    ok_len = const PROBE_OK.len(),
    bad_len = const PROBE_BAD.len(),
    fault = const ERR_FAULT as i64,
    kernel_va = const zelqa_paging::DIRECT_OFFSET,
    wait = const SYS_WAIT,
    wake = const SYS_WAKE,
    fok_len = const FUTEX_OK.len(),
    fbad_len = const FUTEX_BAD.len(),
    wake_len = const FUTEX_WAKE_MSG.len(),
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".pushsection .rodata.userprog, \"a\"",
    ".balign 4",
    ".globl USER_LOOP_START, USER_LOOP_END, USER_CRASH_START, USER_CRASH_END",
    ".globl USER_PROBE_START, USER_PROBE_END, USER_FAULT_START, USER_FAULT_END",
    ".globl USER_YIELD_START, USER_YIELD_END",
    ".globl USER_FWAIT_START, USER_FWAIT_END, USER_FWAKE_START, USER_FWAKE_END",
    "USER_LOOP_START:",
    "stp x19, x20, [sp, #-16]!",
    "mov x19, #0",
    "mov x20, #0",
    "user_loop_again:",
    "mov x8, #{write}",
    "ldp x0, x1, [sp]",
    "svc #0",
    "movz x2, #0x0900",
    "movk x2, #0x3D, lsl #16", // 4_000_000
    "user_loop_spin:",
    "subs x2, x2, #1",
    "b.ne user_loop_spin",
    "b user_loop_again",
    "USER_LOOP_END:",
    "USER_CRASH_START:",
    "udf #0",
    "USER_CRASH_END:",
    "USER_PROBE_START:",
    "mov x8, #{write}",
    "mov x0, #0", // address 0: not mapped
    "mov x1, #4",
    "svc #0",
    "cmn x0, #2", // ERR_FAULT
    "b.ne user_probe_bad",
    "mov x8, #{write}",
    "movz x0, #0x8000, lsl #32", // DIRECT_OFFSET: readable by the kernel, not by EL0
    "movk x0, #0xffff, lsl #48",
    "mov x1, #4",
    "svc #0",
    "cmn x0, #2",
    "b.ne user_probe_bad",
    "mov x8, #{unknown}",
    "svc #0",
    "cmn x0, #1",
    "b.ne user_probe_bad",
    "mov x8, #{write}",
    "adr x0, user_probe_ok_msg",
    "mov x1, #{ok_len}",
    "svc #0",
    "mov x8, #{exit}",
    "svc #0",
    "user_probe_bad:",
    "mov x8, #{write}",
    "adr x0, user_probe_bad_msg",
    "mov x1, #{bad_len}",
    "svc #0",
    "b user_probe_bad",
    "user_probe_ok_msg:",
    ".ascii \"unknown-ok\"",
    "user_probe_bad_msg:",
    ".ascii \"probe-bad\"",
    ".balign 4",
    "USER_PROBE_END:",
    "USER_FAULT_START:",
    "mov x0, #0",
    "strb w0, [x0]",
    "USER_FAULT_END:",
    "USER_YIELD_START:",
    "mov x8, #{write}",
    "adr x0, user_yield_msg",
    "mov x1, #{yield_len}",
    "svc #0",
    "mov x8, #{yield_}",
    "svc #0",
    "b USER_YIELD_START",
    "user_yield_msg:",
    ".ascii \"yield\"",
    ".balign 4",
    "USER_YIELD_END:",
    "USER_FWAIT_START:",
    "mov x22, #0",
    "user_fwait_round:",
    "cmp x22, x21",
    "b.hs user_fwait_done",
    "add x24, x19, x20",
    "add w23, w22, #1",
    "str w23, [x24]",
    "mov x8, #{wait}",
    "mov x0, x19",
    "mov x1, x22",
    "svc #0",
    "cbnz x0, user_fwait_bad",
    "user_fwait_sync:",
    "ldr w23, [x19]",
    "cmp w23, w22",
    "b.eq user_fwait_sync",
    "add w24, w22, #1",
    "cmp w23, w24",
    "b.ne user_fwait_bad",
    "add x22, x22, #1",
    "b user_fwait_round",
    "user_fwait_done:",
    "mov x8, #{write}",
    "adr x0, user_fwait_ok",
    "mov x1, #{fok_len}",
    "svc #0",
    "mov x8, #{exit}",
    "svc #0",
    "user_fwait_bad:",
    "mov x8, #{write}",
    "adr x0, user_fwait_bad_msg",
    "mov x1, #{fbad_len}",
    "svc #0",
    "b user_fwait_bad",
    "user_fwait_ok:",
    ".ascii \"futex-ok\"",
    "user_fwait_bad_msg:",
    ".ascii \"futex-bad\"",
    ".balign 4",
    "USER_FWAIT_END:",
    "USER_FWAKE_START:",
    "mov x22, #0",
    "user_fwake_round:",
    "cmp x22, x21",
    "b.hs user_fwake_done",
    "mov x23, #0",
    "add w24, w22, #1",
    "user_fwake_wait_ready:",
    "cmp x23, x20",
    "b.hs user_fwake_ready_all",
    "add x25, x19, #4",
    "add x25, x25, x23, lsl #2",
    "ldr w26, [x25]",
    "cmp w26, w24",
    "b.ne user_fwake_wait_ready",
    "add x23, x23, #1",
    "b user_fwake_wait_ready",
    "user_fwake_ready_all:",
    "movz x27, #20000",
    "cmp x21, #1",
    "b.ne user_fwake_delay_start",
    "movz x27, #0x4C4B",
    "movk x27, #0x4B, lsl #16",
    "user_fwake_delay_start:",
    "subs x27, x27, #1",
    "b.ne user_fwake_delay_start",
    "add w24, w22, #1",
    "str w24, [x19]",
    "mov x8, #{wake}",
    "mov x0, x19",
    "mov x1, x20",
    "svc #0",
    "add x22, x22, #1",
    "b user_fwake_round",
    "user_fwake_done:",
    "mov x8, #{write}",
    "adr x0, user_fwake_msg",
    "mov x1, #{wake_len}",
    "svc #0",
    "mov x8, #{exit}",
    "svc #0",
    "user_fwake_msg:",
    ".ascii \"futex-wake\"",
    ".balign 4",
    "USER_FWAKE_END:",
    ".popsection",
    write = const SYS_WRITE,
    exit = const SYS_EXIT,
    yield_ = const SYS_YIELD,
    yield_len = const YIELD_MSG.len(),
    unknown = const UNKNOWN_SYSCALL,
    ok_len = const PROBE_OK.len(),
    bad_len = const PROBE_BAD.len(),
    wait = const SYS_WAIT,
    wake = const SYS_WAKE,
    fok_len = const FUTEX_OK.len(),
    fbad_len = const FUTEX_BAD.len(),
    wake_len = const FUTEX_WAKE_MSG.len(),
);

unsafe extern "C" {
    static USER_LOOP_START: u8;
    static USER_LOOP_END: u8;
    static USER_CRASH_START: u8;
    static USER_CRASH_END: u8;
    static USER_PROBE_START: u8;
    static USER_PROBE_END: u8;
    static USER_FAULT_START: u8;
    static USER_FAULT_END: u8;
    static USER_YIELD_START: u8;
    static USER_YIELD_END: u8;
    static USER_FWAIT_START: u8;
    static USER_FWAIT_END: u8;
    static USER_FWAKE_START: u8;
    static USER_FWAKE_END: u8;
}

fn blob(start: &'static u8, end: &'static u8) -> &'static [u8] {
    let (s, e) = (start as *const u8, end as *const u8);
    // SAFETY: both labels are in the same `.rodata.userprog` block above, `end` after
    // `start`, so the bytes between them are initialised, immutable kernel data.
    unsafe { core::slice::from_raw_parts(s, e as usize - s as usize) }
}

/// The looping program.
pub fn loop_code() -> &'static [u8] {
    // SAFETY: the labels are defined by the `global_asm!` block in this file.
    unsafe { blob(&USER_LOOP_START, &USER_LOOP_END) }
}

/// The crashing program.
pub fn crash_code() -> &'static [u8] {
    // SAFETY: the labels are defined by the `global_asm!` block in this file.
    unsafe { blob(&USER_CRASH_START, &USER_CRASH_END) }
}

/// The syscall-table probe.
pub fn probe_code() -> &'static [u8] {
    // SAFETY: the labels are defined by the `global_asm!` block in this file.
    unsafe { blob(&USER_PROBE_START, &USER_PROBE_END) }
}

/// The program that stores to an unmapped address.
pub fn fault_code() -> &'static [u8] {
    // SAFETY: the labels are defined by the `global_asm!` block in this file.
    unsafe { blob(&USER_FAULT_START, &USER_FAULT_END) }
}

/// The yielding program.
pub fn yield_code() -> &'static [u8] {
    // SAFETY: the labels are defined by the `global_asm!` block in this file.
    unsafe { blob(&USER_YIELD_START, &USER_YIELD_END) }
}

/// Waits on the shared word until the waker changes it.
pub fn futex_wait_code() -> &'static [u8] {
    // SAFETY: the labels are defined by the `global_asm!` block in this file.
    unsafe { blob(&USER_FWAIT_START, &USER_FWAIT_END) }
}

/// Spins on the ready flag, changes the shared word, and wakes the waiter.
pub fn futex_wake_code() -> &'static [u8] {
    // SAFETY: the labels are defined by the `global_asm!` block in this file.
    unsafe { blob(&USER_FWAKE_START, &USER_FWAKE_END) }
}
