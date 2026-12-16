// SPDX-License-Identifier: Apache-2.0
//! C entry points for the shared `zelqa-alloc` heap (D83/D84).
//!
//! The C library calls these from `malloc`/`free`/`realloc`; the heap grows
//! with `SYS_HEAP_GROW`. A small spin lock makes the static heap safe if a C
//! program later uses more than one Weave.
#![no_std]

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use zelqa_alloc::{Grow, Heap};

const SYS_HEAP_GROW: u64 = 16;
const ERR_NOMEM: u64 = u64::MAX - 4;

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

struct LockedHeap {
    lock: AtomicBool,
    heap: UnsafeCell<Heap<SysGrow>>,
}

// SAFETY: every access to `heap` goes through `lock`, which makes the calls
// mutually exclusive. A Task's heap is private to its address space.
unsafe impl Sync for LockedHeap {}

impl LockedHeap {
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

static HEAP: LockedHeap = LockedHeap::new();

#[cfg(target_arch = "x86_64")]
fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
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
fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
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

/// Allocates `size` bytes, 16-byte aligned. Null when the heap cannot grow.
///
/// # Safety
/// The caller must not use the pointer after passing it to `zelqa_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zelqa_malloc(size: usize) -> *mut u8 {
    HEAP.lock();
    // SAFETY: the lock makes the heap exclusive for this call; `size` is the
    // caller's requested size and alignment 16 is what the C library promises.
    let p = unsafe { (&mut *HEAP.heap.get()).alloc(size, 16) };
    HEAP.unlock();
    p
}

/// Frees a pointer from `zelqa_malloc`.
///
/// # Safety
/// `ptr` must be null or a live pointer from `zelqa_malloc`, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zelqa_free(ptr: *mut u8) {
    HEAP.lock();
    // SAFETY: forwarded caller contract; the heap checks the pointer range.
    unsafe { (&mut *HEAP.heap.get()).dealloc(ptr) };
    HEAP.unlock();
}

/// Changes the size of an allocation, keeping its bytes up to the smaller size.
///
/// # Safety
/// `ptr` must be null or a live pointer from `zelqa_malloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zelqa_realloc(ptr: *mut u8, size: usize) -> *mut u8 {
    HEAP.lock();
    // SAFETY: forwarded caller contract; the lock makes the heap exclusive.
    let p = unsafe { (&mut *HEAP.heap.get()).realloc(ptr, size, 16) };
    HEAP.unlock();
    p
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
