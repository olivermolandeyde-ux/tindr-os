// SPDX-License-Identifier: Apache-2.0
//! Shared exception dispatch: a test can catch one expected fault and resume; anything
//! else draws the exception screen, prints a register dump, and stops (D30, D33).

use crate::sync::SpinLock;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};
use tindr_gfx::scenes::ExceptionInfo;
#[cfg(target_arch = "aarch64")]
use tindr_gfx::scenes::{
    EXCEPTION_TEST_KIND_A64, EXCEPTION_TEST_REGS_A64, EXCEPTION_TEST_VECTOR_A64,
};
#[cfg(target_arch = "x86_64")]
use tindr_gfx::scenes::{
    EXCEPTION_TEST_KIND_X86, EXCEPTION_TEST_REGS_X86, EXCEPTION_TEST_VECTOR_X86,
};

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

/// Unexpected exception: print what we know, show the exception screen, and stop.
static IN_UNEXPECTED: AtomicBool = AtomicBool::new(false);

pub fn unexpected(real: &ExceptionInfo<'_>) -> ! {
    if IN_UNEXPECTED.swap(true, Ordering::SeqCst) {
        crate::arch::halt_forever();
    }
    crate::log::write_fmt_panicking(format_args!(
        "exception: {kind} vector={vector:#x} addr={addr:#x} pc={pc:#x}\n",
        kind = real.kind,
        vector = real.vector,
        addr = real.addr,
        pc = real.pc,
    ));
    for r in real.regs {
        crate::log::write_fmt_panicking(format_args!(
            "  {name}={value:#018x}\n",
            name = r.name,
            value = r.value
        ));
    }

    let fixture = test_fixture();
    let screen = if crate::test_mode() == Some("exception-screen") {
        &fixture
    } else {
        real
    };
    crate::screen::exception(screen);

    struct P;
    impl Write for P {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            crate::log::write_fmt_panicking(format_args!("{s}"));
            Ok(())
        }
    }
    if crate::test_mode() == Some("exception-screen") {
        let expect = fixture.vector;
        if real.vector == expect {
            let _ = writeln!(P, "TINDR-TEST: PASS exception-screen");
        } else {
            let _ = writeln!(
                P,
                "TINDR-TEST: FAIL exception-screen (vector {got:#x}, expected {expect:#x})",
                got = real.vector
            );
        }
        crate::arch::halt_forever();
    }
    if let Some(name) = crate::test_mode() {
        let _ = writeln!(P, "TINDR-TEST: FAIL {name} (unexpected exception)");
        let state = crate::BOOT.try_lock().and_then(|b| *b);
        crate::power::off(state.map_or(0, |s| s.runtime_services), false);
    }
    crate::arch::halt_forever();
}

fn test_fixture() -> ExceptionInfo<'static> {
    #[cfg(target_arch = "x86_64")]
    {
        ExceptionInfo {
            kind: EXCEPTION_TEST_KIND_X86,
            vector: EXCEPTION_TEST_VECTOR_X86,
            addr: 0,
            pc: 0,
            regs: EXCEPTION_TEST_REGS_X86,
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        ExceptionInfo {
            kind: EXCEPTION_TEST_KIND_A64,
            vector: EXCEPTION_TEST_VECTOR_A64,
            addr: 0,
            pc: 0,
            regs: EXCEPTION_TEST_REGS_A64,
        }
    }
}
