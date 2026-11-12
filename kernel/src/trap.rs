// SPDX-License-Identifier: Apache-2.0
//! Shared exception dispatch: a test can catch one expected fault and resume; anything
//! else prints a register dump and panics (the exception screen in T7 will use the same path).

use crate::sync::SpinLock;
use core::sync::atomic::{AtomicBool, Ordering};

/// A memory fault the test hooks are willing to catch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fault {
    pub vector: u64,
    pub addr: u64,
    pub write: bool,
    pub exec: bool,
}

#[derive(Clone, Copy, Debug)]
struct Hook {
    resume: u64,
    caught: Option<Fault>,
}

static HOOK: SpinLock<Option<Hook>> = SpinLock::new(None);

/// Arms the hook: the next memory fault resumes at `resume` instead of panicking.
pub fn arm(resume: u64) {
    *HOOK.lock() = Some(Hook {
        resume,
        caught: None,
    });
}

/// Disarms the hook and returns the fault that was caught, if any.
pub fn take() -> Option<Fault> {
    HOOK.lock().take().and_then(|h| h.caught)
}

/// Called from the architecture stub. Returns `Some(resume)` when a hook swallowed the fault.
pub fn catch_memory_fault(fault: Fault) -> Option<u64> {
    let mut hook = HOOK.lock();
    if let Some(h) = hook.as_mut() {
        h.caught = Some(fault);
        return Some(h.resume);
    }
    None
}

/// Unexpected exception: print what we know and panic so it is never silent.
static IN_UNEXPECTED: AtomicBool = AtomicBool::new(false);

pub fn unexpected(vector: u64, addr: u64, pc: u64, error: u64) -> ! {
    if IN_UNEXPECTED.swap(true, Ordering::SeqCst) {
        crate::arch::halt_forever();
    }
    crate::log::write_fmt_panicking(format_args!(
        "exception: vector {vector:#x} addr {addr:#x} pc {pc:#x} error {error:#x}
"
    ));
    panic!("unexpected exception vector={vector:#x} addr={addr:#x}");
}
