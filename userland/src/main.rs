// SPDX-License-Identifier: Apache-2.0
//! User programs for the M4 tests, loaded as a real ELF by the kernel.
//!
//! The kernel enters `_start` with the operation in r12/x19, the first argument in
//! r13/x20 and the second in r14/x21. Operation numbers match `zelqa_sched::OP_*`.
//! Syscall numbers match `zelqa_sched::SYS_*`.
#![no_std]
#![no_main]

const SYS_WRITE: u64 = 0;
const SYS_YIELD: u64 = 1;
const SYS_EXIT: u64 = 2;
const SYS_GATE_CREATE: u64 = 3;
const SYS_SEND: u64 = 4;
const SYS_RECV: u64 = 5;
const SYS_CALL: u64 = 6;
const SYS_REPLY: u64 = 7;
const SYS_MEM_CREATE: u64 = 8;
const SYS_MEM_MAP: u64 = 9;
const SYS_REG_REGISTER: u64 = 10;
const SYS_REG_LOOKUP: u64 = 11;
const SYS_CLOSE: u64 = 12;

const ERR_FAULT: u64 = u64::MAX - 1;
const ERR_DENIED: u64 = u64::MAX - 2;
const ERR_BAD_HANDLE: u64 = u64::MAX - 3;
const ERR_NOMEM: u64 = u64::MAX - 4;
const ERR_BUSY: u64 = u64::MAX - 5;
const ERR_NOT_FOUND: u64 = u64::MAX - 6;
const ERR_TOO_BIG: u64 = u64::MAX - 8;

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
const OP_COPY: u64 = 17;
const OP_COPY_B: u64 = 18;
const OP_KEEP_RECV: u64 = 19;
const OP_KEEP_BUSY: u64 = 20;
const OP_KEEP_DENY: u64 = 21;
const OP_CALL_A: u64 = 22;
const OP_CALL_B: u64 = 23;
const OP_LIFE: u64 = 24;
const OP_DROP_A: u64 = 25;
const OP_DROP_B: u64 = 26;
const OP_DROP_C: u64 = 27;
const OP_MLIFE_A: u64 = 28;
const OP_MLIFE_B: u64 = 29;

/// Immutable bytes. A receive into this page must fault instead of killing the kernel.
static RO_SINK: [u8; 4] = *b"sink";
/// A name in read-only memory. Registering it is a read and must succeed.
static RO_NAME: [u8; 4] = *b"copy";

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
    // SAFETY: the ZELQA syscall ABI. rcx and r11 are clobbered by `syscall`.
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
    // SAFETY: the ZELQA syscall ABI. The number is in x8; the result comes back in x0.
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
        OP_DENIED => op_denied(a, b),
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
        OP_COPY => op_copy(a, b),
        OP_COPY_B => op_copy_b(a),
        OP_KEEP_RECV => op_keep_recv(a),
        OP_KEEP_BUSY => op_keep_busy(a, b),
        OP_KEEP_DENY => op_keep_deny(a),
        OP_CALL_A => op_call_a(a),
        OP_CALL_B => op_call_b(a),
        OP_LIFE => op_life(),
        OP_DROP_A => op_drop_a(a),
        OP_DROP_B => op_drop_b(a),
        OP_DROP_C => op_drop_c(a),
        OP_MLIFE_A => op_mlife_a(a),
        OP_MLIFE_B => op_mlife_b(a),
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

fn op_denied(recv_only: u64, send_only: u64) {
    let buf = *b"nope";
    let n = syscall(SYS_SEND, recv_only, buf.as_ptr() as u64, 4, 0);
    if n != ERR_DENIED {
        write_str("denied-bad");
        return;
    }
    write_str("denied-ok");
    let mut inbox = [0u8; 4];
    let n = syscall(SYS_RECV, send_only, inbox.as_mut_ptr() as u64, 4, 0);
    if n != ERR_DENIED {
        write_str("rights-bad");
        return;
    }
    write_str("denied-recv-ok");
    let n = syscall(SYS_REPLY, send_only, buf.as_ptr() as u64, 4, 0);
    if n != ERR_DENIED {
        write_str("rights-bad");
        return;
    }
    write_str("denied-reply-ok");
    // SAFETY: the kernel wrote the memory handle, which has no Grant, at AS_VA.
    let mem = unsafe { (AS_VA as *const u64).read_volatile() };
    let n = syscall(SYS_SEND, send_only, buf.as_ptr() as u64, 4, mem);
    if n != ERR_DENIED {
        write_str("rights-bad");
        return;
    }
    write_str("denied-grant-ok");
    let rc = syscall(SYS_MEM_MAP, mem, MEM_VA, 0, 0);
    if rc != 0 {
        write_str("rights-bad");
        return;
    }
    write_str("grant-kept-ok");
    let rc = syscall(SYS_CLOSE, 0, 0, 0, 0);
    if rc != ERR_BAD_HANDLE {
        write_str("rights-bad");
        return;
    }
    let rc = syscall(SYS_CLOSE, recv_only, 0, 0, 0);
    if rc != 0 {
        write_str("rights-bad");
        return;
    }
    let n = syscall(SYS_SEND, recv_only, buf.as_ptr() as u64, 4, 0);
    if n != ERR_BAD_HANDLE {
        write_str("rights-bad");
        return;
    }
    write_str("denied-close-ok");
    let gate = syscall(SYS_GATE_CREATE, 0, 0, 0, 0);
    if gate >= err_too_big_floor() {
        write_str("rights-bad");
        return;
    }
    let n = syscall(SYS_REG_REGISTER, RO_NAME.as_ptr() as u64, 4, gate, 0);
    if n != 0 {
        write_str("rights-bad");
        return;
    }
    let looked = syscall(SYS_REG_LOOKUP, RO_NAME.as_ptr() as u64, 4, 0, 0);
    if looked >= err_too_big_floor() {
        write_str("rights-bad");
        return;
    }
    let n = syscall(
        SYS_REG_REGISTER,
        RO_NAME.as_ptr() as u64,
        4,
        looked,
        0,
    );
    if n != ERR_DENIED {
        write_str("rights-bad");
        return;
    }
    write_str("denied-reg-ok");
    let name = *b"noread";
    let mapped = syscall(SYS_REG_LOOKUP, name.as_ptr() as u64, 6, 0, 0);
    if mapped >= err_too_big_floor() {
        write_str("rights-bad");
        return;
    }
    let rc = syscall(SYS_MEM_MAP, mapped, MEM_VA + 0x1000, 0, 0);
    if rc != ERR_DENIED {
        write_str("rights-bad");
        return;
    }
    write_str("noread-ok");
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
    // The handle moved. The mapping that was already installed stays (D71).
    let still = unsafe { (MEM_VA as *const u8).read_volatile() };
    if still != 0x5A {
        write_str("xfer-a-bad");
        return;
    }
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

fn code_addr() -> u64 {
    code_addr as fn() -> u64 as usize as u64
}

fn op_copy(ping_gate: u64, call_gate: u64) {
    let code = code_addr();
    let n = syscall(SYS_RECV, ping_gate, code, 4, 0);
    if n != ERR_FAULT {
        write_str("copy-bad");
        return;
    }
    let n = syscall(SYS_RECV, ping_gate, RO_SINK.as_ptr() as u64, 4, 0);
    if n != ERR_FAULT {
        write_str("copy-bad");
        return;
    }
    let mut buf = [0u8; 4];
    let n = syscall(SYS_RECV, ping_gate, buf.as_mut_ptr() as u64, 4, 0);
    if n != 4 || &buf != b"ping" {
        write_str("copy-bad");
        return;
    }
    let created = syscall(SYS_GATE_CREATE, 0, 0, 0, 0);
    if created >= err_too_big_floor() {
        write_str("copy-bad");
        return;
    }
    let n = syscall(SYS_REG_REGISTER, RO_NAME.as_ptr() as u64, 4, created, 0);
    if n != 0 {
        write_str("copy-bad");
        return;
    }
    // Reading the program text as a name must not halt the kernel.
    let _ = syscall(SYS_REG_REGISTER, code, 4, created, 0);
    let n = syscall(SYS_CALL, call_gate, code, 4, 0);
    if n != ERR_FAULT {
        write_str("copy-bad");
        return;
    }
    // The reply must still be there: a good buffer on the retry receives it.
    let mut reply = [0u8; 4];
    let n = syscall(SYS_CALL, call_gate, reply.as_mut_ptr() as u64, 4, 0);
    if n != 4 || &reply != b"pong" {
        write_str("copy-bad");
        return;
    }
    write_str("copy-ok");
}

fn op_copy_b(gate: u64) {
    let mut buf = [0u8; 8];
    let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 8, 0);
    if n == 0 || n >= err_too_big_floor() {
        write_str("copy-bad");
        return;
    }
    let reply = *b"pong";
    let n = syscall(SYS_REPLY, gate, reply.as_ptr() as u64, 4, 0);
    if n != 4 {
        write_str("copy-bad");
        return;
    }
    write_str("copy-b-ok");
}

fn op_keep_recv(gate: u64) {
    let mut buf = [0u8; 8];
    let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 1, 0);
    if n != ERR_TOO_BIG {
        write_str("keep-bad");
        return;
    }
    let n = syscall(SYS_RECV, gate, code_addr(), 8, 0);
    if n != ERR_FAULT {
        write_str("keep-bad");
        return;
    }
    // A null capability pointer must not consume the handle.
    let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 8, 0);
    if n != ERR_FAULT {
        write_str("keep-bad");
        return;
    }
    let mut got = 0u64;
    let n = syscall(
        SYS_RECV,
        gate,
        buf.as_mut_ptr() as u64,
        8,
        &mut got as *mut u64 as u64,
    );
    if n != 4 || got == 0 {
        write_str("keep-bad");
        return;
    }
    let rc = syscall(SYS_MEM_MAP, got, MEM_VA, 0, 0);
    if rc != 0 {
        write_str("keep-bad");
        return;
    }
    let byte = unsafe { (MEM_VA as *const u8).read_volatile() };
    if byte == 0x5A {
        write_str("keep-recv-ok");
    } else {
        write_str("keep-bad");
    }
}

fn op_keep_busy(gate: u64, mem: u64) {
    let msg = *b"wait";
    let n = syscall(SYS_SEND, gate, msg.as_ptr() as u64, 4, mem);
    if n != 4 {
        write_str("keep-bad");
    }
}

fn op_keep_deny(gate: u64) {
    // Let the other Weave block on the full gate first.
    yield_times(2);
    // SAFETY: the kernel stored this Task's memory handle at AS_VA.
    let mem = unsafe { (AS_VA as *const u64).read_volatile() };
    let msg = *b"nope";
    let n = syscall(SYS_SEND, gate, msg.as_ptr() as u64, 4, mem);
    if n != ERR_BUSY {
        write_str("keep-bad");
        return;
    }
    let rc = syscall(SYS_MEM_MAP, mem, MEM_VA, 0, 0);
    if rc != 0 {
        write_str("keep-bad");
        return;
    }
    write_str("keep-busy-ok");
}

fn op_call_a(gate: u64) {
    let mut buf = *b"ping";
    let n = syscall(SYS_CALL, gate, buf.as_mut_ptr() as u64, 4, 0);
    if n == 4 && &buf[..4] == b"pong" {
        write_str("call-ok");
    } else {
        write_str("call-bad");
    }
}

fn op_call_b(gate: u64) {
    let mut buf = [0u8; 8];
    let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 8, 0);
    if n != 4 {
        write_str("call-bad");
        return;
    }
    let msg = *b"x";
    let n = syscall(SYS_CALL, gate, msg.as_ptr() as u64, 1, 0);
    if n != ERR_BUSY {
        write_str("call-bad");
        return;
    }
    write_str("call-busy-ok");
    let reply = *b"pong";
    let n = syscall(SYS_REPLY, gate, reply.as_ptr() as u64, 4, 0);
    if n != 4 {
        write_str("call-bad");
    }
}

/// The reply copy fails. This caller exits without retrying.
fn op_drop_a(gate: u64) {
    let n = syscall(SYS_CALL, gate, code_addr(), 4, 0);
    if n != ERR_FAULT {
        write_str("drop-bad");
    }
}

fn op_drop_b(gate: u64) {
    let mut buf = [0u8; 8];
    let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 8, 0);
    if n == 0 || n >= err_too_big_floor() {
        write_str("drop-bad");
        return;
    }
    let reply = *b"pong";
    let n = syscall(SYS_REPLY, gate, reply.as_ptr() as u64, 4, 0);
    if n != 4 {
        write_str("drop-bad");
        return;
    }
    let n = syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, 8, 0);
    if n == 0 || n >= err_too_big_floor() {
        write_str("drop-bad");
        return;
    }
    let n = syscall(SYS_REPLY, gate, reply.as_ptr() as u64, 4, 0);
    if n != 4 {
        write_str("drop-bad");
        return;
    }
    write_str("drop-b-ok");
}

fn op_drop_c(gate: u64) {
    let mut buf = [0u8; 4];
    for _ in 0..40 {
        yield_times(1);
        let n = syscall(SYS_CALL, gate, buf.as_mut_ptr() as u64, 4, 0);
        if n == ERR_BUSY {
            continue;
        }
        if n == 4 && &buf == b"pong" {
            write_str("drop-ok");
            return;
        }
        write_str("drop-bad");
        return;
    }
    write_str("drop-bad");
}

fn op_life() {
    for _ in 0..20 {
        let h = syscall(SYS_GATE_CREATE, 0, 0, 0, 0);
        if h >= err_too_big_floor() {
            write_str("life-bad");
            return;
        }
        let rc = syscall(SYS_CLOSE, h, 0, 0, 0);
        if rc != 0 {
            write_str("life-bad");
            return;
        }
    }
    for _ in 0..10 {
        let h = syscall(SYS_MEM_CREATE, 1, 0, 0, 0);
        if h >= err_too_big_floor() || h == ERR_NOMEM {
            write_str("life-bad");
            return;
        }
        let rc = syscall(SYS_CLOSE, h, 0, 0, 0);
        if rc != 0 {
            write_str("life-bad");
            return;
        }
    }
    write_str("life-ok");
}

fn peek(va: u64) -> u8 {
    // SAFETY: the caller mapped a shared page at `va`.
    unsafe { (va as *const u8).read_volatile() }
}

fn poke(va: u64, byte: u8) {
    // SAFETY: the caller mapped a writable shared page at `va`.
    unsafe { (va as *mut u8).write_volatile(byte) }
}

/// Creates an object of `pages` pages; `None` on failure.
fn mem_new(pages: u64) -> Option<u64> {
    let h = syscall(SYS_MEM_CREATE, pages, 0, 0, 0);
    (h < err_too_big_floor()).then_some(h)
}

fn map_at(handle: u64, va: u64) -> u64 {
    syscall(SYS_MEM_MAP, handle, va, 0, 0)
}

fn close_handle(handle: u64) -> u64 {
    syscall(SYS_CLOSE, handle, 0, 0, 0)
}

/// A new object mapped at `va` must be zeroed and must not be the page behind
/// `keep`, which still holds `marker`.
fn fresh_is_private(va: u64, keep: u64, marker: u8) -> bool {
    // Aim the allocator at the page behind `keep`.
    write_str("mlife-seek");
    let Some(h) = mem_new(1) else {
        return false;
    };
    if map_at(h, va) != 0 || peek(va) != 0 {
        return false;
    }
    poke(va, !marker);
    peek(keep) == marker
}

/// A mapping keeps the pages alive after the handle is closed (M22 memory
/// safety). Also: a second map at a used address fails without damage.
fn mlife_a(gate: u64) -> bool {
    let Some(one) = mem_new(1) else {
        return false;
    };
    if map_at(one, MEM_VA) != 0 {
        return false;
    }
    poke(MEM_VA, 0x5a);
    if map_at(one, MEM_VA) != ERR_FAULT || peek(MEM_VA) != 0x5a {
        return false;
    }
    // The second page of `two` collides with `one`: the first page must be
    // rolled back, so `one` can be mapped there afterwards.
    let below = MEM_VA - 0x1000;
    let Some(two) = mem_new(2) else {
        return false;
    };
    if map_at(two, below) != ERR_FAULT || close_handle(two) != 0 {
        return false;
    }
    if map_at(one, below) != 0 || peek(below) != 0x5a {
        return false;
    }
    if close_handle(one) != 0 || map_at(one, MEM_VA + 0x2000) != ERR_BAD_HANDLE {
        return false;
    }
    if !fresh_is_private(MEM_VA + 0x4000, MEM_VA, 0x5a) || peek(below) != 0x5a {
        return false;
    }
    // Hand an object to the other Task and exit while it still uses it.
    let Some(moved) = mem_new(1) else {
        return false;
    };
    if map_at(moved, MEM_VA + 0x8000) != 0 {
        return false;
    }
    poke(MEM_VA + 0x8000, 0x77);
    let msg = *b"move";
    syscall(SYS_SEND, gate, msg.as_ptr() as u64, 4, moved) == 4
}

fn mlife_b(gate: u64) -> bool {
    let mut buf = [0u8; 8];
    let mut got = 0u64;
    let n = syscall(
        SYS_RECV,
        gate,
        buf.as_mut_ptr() as u64,
        4,
        &mut got as *mut u64 as u64,
    );
    if n != 4 || map_at(got, MEM_VA) != 0 {
        return false;
    }
    // Let the sender exit; its handles and mappings are released.
    yield_times(200);
    if peek(MEM_VA) != 0x77 || !fresh_is_private(MEM_VA + 0x4000, MEM_VA, 0x77) {
        return false;
    }
    close_handle(got) == 0 && fresh_is_private(MEM_VA + 0x8000, MEM_VA, 0x77)
}

fn op_mlife_a(gate: u64) {
    write_str(if mlife_a(gate) {
        "mlife-a-ok"
    } else {
        "mlife-bad"
    });
}

fn op_mlife_b(gate: u64) {
    write_str(if mlife_b(gate) {
        "mlife-b-ok"
    } else {
        "mlife-bad"
    });
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
