// SPDX-License-Identifier: Apache-2.0
//! User programs for the M4 tests, loaded as a real ELF by the kernel.
//!
//! The kernel enters `_start` with the operation in r12/x19, the first argument in
//! r13/x20 and the second in r14/x21. Operation numbers match `tindr_sched::OP_*`.
//! Syscall numbers match `tindr_sched::SYS_*`.
#![no_std]
#![no_main]

const SYS_WRITE: u64 = 0;
const SYS_YIELD: u64 = 1;
const SYS_EXIT: u64 = 2;
const SYS_SEND: u64 = 4;
const SYS_RECV: u64 = 5;
const SYS_CALL: u64 = 6;
const SYS_REPLY: u64 = 7;
const SYS_MEM_MAP: u64 = 9;
const SYS_REG_LOOKUP: u64 = 11;

const ERR_DENIED: u64 = u64::MAX - 2;
const ERR_BAD_HANDLE: u64 = u64::MAX - 3;
const ERR_NOT_FOUND: u64 = u64::MAX - 6;

const OP_ELF: u64 = 1;
const OP_AS: u64 = 2;
const OP_PING: u64 = 3;
const OP_PONG: u64 = 4;
const OP_DENIED: u64 = 5;
const OP_FP: u64 = 6;
const OP_GUARD: u64 = 7;
const OP_BENCH: u64 = 8;
const OP_BENCH_PONG: u64 = 9;
const OP_MEMW: u64 = 10;
const OP_MEMR: u64 = 11;
const OP_MAPDENY: u64 = 12;
const OP_XFER_A: u64 = 13;
const OP_XFER_B: u64 = 14;
const OP_BLOCK: u64 = 15;
const OP_WAKE: u64 = 16;

/// Private byte the address-space test stores. Same VA in every Task.
const AS_VA: u64 = 0x0000_0040_0010_0000;
/// Where a shared-memory object is mapped.
const MEM_VA: u64 = 0x0000_0040_0020_0000;

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".global _start",
    "_start:",
    "mov rdi, r12",
    "mov rsi, r13",
    "mov rdx, r14",
    "and rsp, -16",
    "call {main}",
    "mov eax, 2",
    "syscall",
    "ud2",
    ".global fp_probe",
    "fp_probe:",
    "push rbx",
    "movq xmm0, rdi",
    "mov ebx, 6",
    "1:",
    "mov eax, 1",
    "syscall",
    "dec ebx",
    "jnz 1b",
    "mov ecx, 8000000",
    "2:",
    "dec ecx",
    "jnz 2b",
    "movq rax, xmm0",
    "cmp rax, rdi",
    "sete al",
    "movzx eax, al",
    "pop rbx",
    "ret",
    main = sym rust_main,
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".global _start",
    "_start:",
    "mov x0, x19",
    "mov x1, x20",
    "mov x2, x21",
    "bl {main}",
    "mov x8, #2",
    "svc #0",
    ".global fp_probe",
    "fp_probe:",
    "stp x19, x20, [sp, #-16]!",
    "mov x20, x0",
    "fmov d0, x0",
    "mov w19, #6",
    "1:",
    "mov x8, #1",
    "svc #0",
    "sub w19, w19, #1",
    "cbnz w19, 1b",
    "movz w2, #0x1200",
    "movk w2, #0x7A, lsl #16",
    "2:",
    "sub w2, w2, #1",
    "cbnz w2, 2b",
    "fmov x1, d0",
    "cmp x1, x20",
    "cset w0, eq",
    "ldp x19, x20, [sp], #16",
    "ret",
    main = sym rust_main,
);

unsafe extern "C" {
    fn fp_probe(expected: u64) -> u64;
}

#[cfg(target_arch = "x86_64")]
fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
    let ret: u64;
    // SAFETY: the Tindr syscall ABI. rcx and r11 are clobbered by `syscall`.
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            in("r10") d,
            out("rcx") _,
            out("r11") _,
        );
    }
    ret
}

#[cfg(target_arch = "aarch64")]
fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
    let ret: u64;
    // SAFETY: the Tindr syscall ABI. The number is in x8; the result comes back in x0.
    unsafe {
        core::arch::asm!(
            "svc #0",
            in("x8") n,
            inlateout("x0") a => ret,
            in("x1") b,
            in("x2") c,
            in("x3") d,
        );
    }
    ret
}

fn write_str(s: &str) {
    let _ = syscall(SYS_WRITE, s.as_ptr() as u64, s.len() as u64, 0, 0);
}

fn yield_times(n: u64) {
    for _ in 0..n {
        let _ = syscall(SYS_YIELD, 0, 0, 0, 0);
    }
}

fn rust_main(op: u64, a: u64, b: u64) {
    match op {
        OP_ELF => write_str("elf-ok"),
        OP_AS => op_as(a),
        OP_PING => op_ping(a, b),
        OP_PONG => op_pong(),
        OP_DENIED => op_denied(a),
        OP_FP => op_fp(a),
        OP_GUARD => op_guard(a),
        OP_BENCH => op_bench(a),
        OP_BENCH_PONG => op_bench_pong(a),
        OP_MEMW => op_memw(a),
        OP_MEMR => op_memr(a),
        OP_MAPDENY => op_mapdeny(a),
        OP_XFER_A => op_xfer_a(a, b),
        OP_XFER_B => op_xfer_b(a),
        OP_BLOCK => op_block(a),
        OP_WAKE => op_wake(a),
        _ => write_str("bad-op"),
    }
    let _ = b;
    let _ = syscall(SYS_EXIT, 0, 0, 0, 0);
}

fn op_as(marker: u64) {
    // SAFETY: the kernel mapped a private page at AS_VA in this Task.
    unsafe { (AS_VA as *mut u8).write_volatile(marker as u8) };
    yield_times(30);
    let got = unsafe { (AS_VA as *const u8).read_volatile() };
    if u64::from(got) == marker {
        write_str("as-ok");
    } else {
        write_str("as-bad");
    }
}

fn op_ping(send_gate: u64, recv_gate: u64) {
    let mut buf = *b"pingxxxx";
    for _ in 0..4 {
        buf[..4].copy_from_slice(b"ping");
        let n = syscall(SYS_SEND, send_gate, buf.as_ptr() as u64, 4, 0);
        if n != 4 {
            write_str("ipc-bad");
            return;
        }
        let n = syscall(SYS_RECV, recv_gate, buf.as_mut_ptr() as u64, 8, 0);
        if n != 4 || &buf[..4] != b"pong" {
            write_str("ipc-bad");
            return;
        }
    }
    write_str("ipc-ok");
}

fn op_pong() {
    let missing = syscall(SYS_REG_LOOKUP, b"missing".as_ptr() as u64, 7, 0, 0);
    if missing != ERR_NOT_FOUND {
        write_str("reg-bad");
        return;
    }
    let recv_gate = syscall(SYS_REG_LOOKUP, b"echo".as_ptr() as u64, 4, 0, 0);
    if recv_gate > err_too_big_floor() {
        write_str("reg-bad");
        return;
    }
    let send_gate = syscall(SYS_REG_LOOKUP, b"back".as_ptr() as u64, 4, 0, 0);
    if send_gate > err_too_big_floor() {
        write_str("reg-bad");
        return;
    }
    write_str("reg-ok");
    let mut buf = [0u8; 8];
    for _ in 0..4 {
        let n = syscall(SYS_RECV, recv_gate, buf.as_mut_ptr() as u64, 8, 0);
        if n != 4 || &buf[..4] != b"ping" {
            write_str("ipc-bad");
            return;
        }
        buf[..4].copy_from_slice(b"pong");
        let n = syscall(SYS_SEND, send_gate, buf.as_ptr() as u64, 4, 0);
        if n != 4 {
            write_str("ipc-bad");
            return;
        }
    }
}

/// Error values are near `u64::MAX`. A handle is a small index plus a generation
/// and never sits in that range.
fn err_too_big_floor() -> u64 {
    u64::MAX - 64
}

fn op_denied(handle: u64) {
    let buf = *b"nope";
    let n = syscall(SYS_SEND, handle, buf.as_ptr() as u64, 4, 0);
    if n == ERR_DENIED {
        write_str("denied-ok");
    } else {
        write_str("denied-bad");
    }
}

fn op_fp(expected: u64) {
    // SAFETY: `fp_probe` only touches xmm0/d0 and caller-saved registers.
    let ok = unsafe { fp_probe(expected) };
    if ok == 1 {
        write_str("fp-ok");
    } else {
        write_str("fp-bad");
    }
}

fn op_guard(addr: u64) {
    // SAFETY: the address is the unmapped guard page under this stack. The store
    // must fault; reaching the write means the guard was mapped.
    unsafe { (addr as *mut u8).write_volatile(1) };
    write_str("guard-bad");
}

fn op_bench(gate: u64) {
    let mut buf = *b"pingxxxx";
    for _ in 0..100 {
        let n = syscall(SYS_CALL, gate, buf.as_mut_ptr() as u64, 4, 0);
        if n != 4 || &buf[..4] != b"pong" {
            write_str("bench-bad");
            return;
        }
    }
    write_str("bench-ok");
}

fn op_bench_pong(gate: u64) {
    let mut buf = [0u8; 8];
    loop {
        let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 8, 0);
        if n != 4 {
            write_str("bench-bad");
            return;
        }
        buf[..4].copy_from_slice(b"pong");
        let n = syscall(SYS_REPLY, gate, buf.as_ptr() as u64, 4, 0);
        if n != 4 {
            write_str("bench-bad");
            return;
        }
    }
}

fn op_memw(handle: u64) {
    let rc = syscall(SYS_MEM_MAP, handle, MEM_VA, 0, 0);
    if rc != 0 {
        write_str("mem-bad");
        return;
    }
    // SAFETY: mem_map installed a writable page at MEM_VA.
    unsafe { (MEM_VA as *mut u8).write_volatile(0x71) };
    yield_times(40);
}

fn op_memr(handle: u64) {
    let rc = syscall(SYS_MEM_MAP, handle, MEM_VA, 0, 0);
    if rc != 0 {
        write_str("mem-bad");
        return;
    }
    for _ in 0..50 {
        let got = unsafe { (MEM_VA as *const u8).read_volatile() };
        if got == 0x71 {
            write_str("mem-ok");
            return;
        }
        yield_times(1);
    }
    write_str("mem-bad");
}

fn op_mapdeny(handle: u64) {
    let rc = syscall(SYS_MEM_MAP, handle, MEM_VA, 0, 0);
    if rc == ERR_DENIED {
        write_str("map-denied-ok");
    } else {
        write_str("map-denied-bad");
    }
}

fn op_xfer_a(gate: u64, mem: u64) {
    let rc = syscall(SYS_MEM_MAP, mem, MEM_VA, 0, 0);
    if rc != 0 {
        write_str("xfer-a-bad");
        return;
    }
    unsafe { (MEM_VA as *mut u8).write_volatile(0x5A) };
    let msg = *b"move";
    let n = syscall(SYS_SEND, gate, msg.as_ptr() as u64, 4, mem);
    if n != 4 {
        write_str("xfer-a-bad");
        return;
    }
    let rc = syscall(SYS_MEM_MAP, mem, MEM_VA, 0, 0);
    if rc == ERR_BAD_HANDLE {
        write_str("xfer-a-ok");
    } else {
        write_str("xfer-a-bad");
    }
}

fn op_xfer_b(gate: u64) {
    let mut buf = [0u8; 8];
    let mut got = 0u64;
    let n = syscall(
        SYS_RECV,
        gate,
        buf.as_mut_ptr() as u64,
        4,
        &mut got as *mut u64 as u64,
    );
    if n != 4 {
        write_str("xfer-b-bad");
        return;
    }
    let rc = syscall(SYS_MEM_MAP, got, MEM_VA, 0, 0);
    if rc != 0 {
        write_str("xfer-b-bad");
        return;
    }
    let byte = unsafe { (MEM_VA as *const u8).read_volatile() };
    if byte == 0x5A {
        write_str("xfer-b-ok");
    } else {
        write_str("xfer-b-bad");
    }
}

fn op_block(gate: u64) {
    let mut buf = [0u8; 4];
    let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 4, 0);
    if n == 4 && &buf == b"wake" {
        write_str("woke-ok");
    } else {
        write_str("woke-bad");
    }
}

fn op_wake(gate: u64) {
    let msg = *b"wake";
    let _ = syscall(SYS_SEND, gate, msg.as_ptr() as u64, 4, 0);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
