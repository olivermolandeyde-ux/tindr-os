// SPDX-License-Identifier: Apache-2.0
//! ZELQA's Rust runtime for user programs (D84).
//!
//! The kernel enters `_start` with three argument registers (r12/r13/r14 on
//! x86-64, x19/x20/x21 on AArch64). `_start` calls the program's
//! `extern "C" fn zelqa_main(a0, a1, a2) -> i32`, passes its return value to
//! `exit`, and never returns. Programs get syscall wrappers, a `#[global_allocator]`
//! backed by `zelqa-alloc` and `SYS_HEAP_GROW`, and a panic handler that writes
//! `panic: ...` and exits with status 101.
#![no_std]

extern crate alloc;

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use zelqa_alloc::{Grow, Heap};

pub const SYS_WRITE: u64 = 0;
pub const SYS_YIELD: u64 = 1;
pub const SYS_EXIT: u64 = 2;
pub const SYS_GATE_CREATE: u64 = 3;
pub const SYS_RECV: u64 = 5;
pub const SYS_HEAP_GROW: u64 = 16;
pub const SYS_INITRD_LIST: u64 = 17;
pub const SYS_INITRD_READ: u64 = 18;
pub const SYS_SPAWN: u64 = 19;
pub const ERR_NOMEM: u64 = u64::MAX - 4;
pub const ERR_TOO_BIG: u64 = u64::MAX - 8;

#[cfg(target_arch = "x86_64")]
pub fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
    let ret: u64;
    // SAFETY: the ZELQA syscall ABI; rcx and r11 are clobbered by `syscall`.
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
pub fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
    let ret: u64;
    // SAFETY: the ZELQA syscall ABI; x8 carries the number and x0 the result.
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

pub fn write(bytes: &[u8]) -> u64 {
    syscall(
        SYS_WRITE,
        bytes.as_ptr() as u64,
        bytes.len() as u64,
        0,
        0,
    )
}

/// Writes a string to the serial console (through the kernel's `write`).
pub fn say(s: &str) {
    let _ = write(s.as_bytes());
}

pub fn yield_now() {
    syscall(SYS_YIELD, 0, 0, 0, 0);
}

/// Exits the Task with `code` (the kernel records it in the Task event).
pub fn exit_now(code: i32) -> ! {
    syscall(SYS_EXIT, code as u64, 0, 0, 0);
    loop {
        yield_now();
    }
}

/// Creates a Gate handle with all rights.
pub fn gate_create() -> u64 {
    syscall(SYS_GATE_CREATE, 0, 0, 0, 0)
}

/// Receives one message on `gate` into `buf`; returns the byte count or an error.
pub fn recv(gate: u64, buf: &mut [u8]) -> u64 {
    syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}

/// Copies the name of initrd entry `index` into `buf`; returns its length or an error.
pub fn initrd_list(index: u64, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_INITRD_LIST,
        index,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        0,
    )
}

/// Copies initrd file `name` into `buf`; returns its length or an error.
pub fn initrd_read(name: &str, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_INITRD_READ,
        name.as_ptr() as u64,
        name.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

/// Starts a Task from initrd `name`, supervised through `supervisor` (0 for none).
pub fn spawn(name: &str, supervisor: u64, arg0: u64) -> u64 {
    syscall(
        SYS_SPAWN,
        name.as_ptr() as u64,
        name.len() as u64,
        supervisor,
        arg0,
    )
}

struct SysGrow;

impl Grow for SysGrow {
    fn grow(&mut self, pages: usize) -> Option<u64> {
        let rc = syscall(SYS_HEAP_GROW, pages as u64, 0, 0, 0);
        if rc == ERR_NOMEM || rc >= u64::MAX - 64 {
            None
        } else {
            Some(rc)
        }
    }
}

struct LockedAlloc {
    lock: AtomicBool,
    heap: UnsafeCell<Heap<SysGrow>>,
}

// SAFETY: every access to `heap` goes through `lock`, which makes the calls
// mutually exclusive. A Task's heap is private to its address space.
unsafe impl Sync for LockedAlloc {}

impl LockedAlloc {
    const fn new() -> Self {
        Self {
            lock: AtomicBool::new(false),
            heap: UnsafeCell::new(Heap::new(SysGrow)),
        }
    }

    fn lock(&self) {
        while self.lock.swap(true, Ordering::Acquire) {
            core::hint::spin_loop();
        }
    }

    fn unlock(&self) {
        self.lock.store(false, Ordering::Release);
    }
}

// SAFETY: the spin lock makes every call to the heap exclusive, and the heap
// only hands out non-overlapping live blocks inside pages the kernel mapped.
unsafe impl GlobalAlloc for LockedAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > zelqa_alloc::ALIGN {
            return core::ptr::null_mut();
        }
        self.lock();
        // SAFETY: the lock is held, so this is the only access to the heap, and
        // the layout is valid for GlobalAlloc.
        let p = unsafe { (&mut *self.heap.get()).alloc(layout.size(), layout.align()) };
        self.unlock();
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
        self.lock();
        // SAFETY: the lock is held, and the caller passes a pointer from this
        // allocator, per GlobalAlloc.
        unsafe { (&mut *self.heap.get()).dealloc(ptr) };
        self.unlock();
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if layout.align() > zelqa_alloc::ALIGN {
            return core::ptr::null_mut();
        }
        self.lock();
        // SAFETY: the lock is held, and the caller passes a live pointer from
        // this allocator.
        let p = unsafe {
            (&mut *self.heap.get()).realloc(ptr, new_size, layout.align())
        };
        self.unlock();
        p
    }
}

#[global_allocator]
static ALLOCATOR: LockedAlloc = LockedAlloc::new();

struct PanicOut;

impl core::fmt::Write for PanicOut {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        say(s);
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write as _;
    let _ = write!(PanicOut, "panic: {}\n", info.message());
    if let Some(loc) = info.location() {
        let _ = write!(PanicOut, "panic at {}:{}:{}\n", loc.file(), loc.line(), loc.column());
    }
    exit_now(101)
}

/// Called by `_start` with the program's return value.
#[unsafe(no_mangle)]
pub extern "C" fn zelqa_rt_exit(code: i32) -> ! {
    exit_now(code)
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "mov rdi, r12",
    "mov rsi, r13",
    "mov rdx, r14",
    "and rsp, -16",
    "call zelqa_main",
    "mov edi, eax",
    "call zelqa_rt_exit",
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "mov x0, x19",
    "mov x1, x20",
    "mov x2, x21",
    "bl zelqa_main",
    "bl zelqa_rt_exit",
);
