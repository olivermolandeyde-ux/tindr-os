// SPDX-License-Identifier: Apache-2.0
//! Shared exception dispatch: a test can catch one expected fault and resume; anything
//! else draws the exception screen, prints a register dump, and stops (D30, D40).

use crate::sync::SpinLock;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_arch = "x86_64")]
use zelqa_gfx::scenes::{
    EXCEPTION_CS, EXCEPTION_FAULT_GPRS_X86, EXCEPTION_FAULT_KIND_X86, EXCEPTION_FAULT_VECTOR_X86,
    EXCEPTION_SS, EXCEPTION_TEST_GPRS_X86, EXCEPTION_TEST_KIND_X86, EXCEPTION_TEST_VECTOR_X86,
};
#[cfg(target_arch = "aarch64")]
use zelqa_gfx::scenes::{
    EXCEPTION_FAULT_GPRS_A64, EXCEPTION_FAULT_KIND_A64, EXCEPTION_FAULT_VECTOR_A64,
    EXCEPTION_TEST_ESR_A64, EXCEPTION_TEST_GPRS_A64, EXCEPTION_TEST_KIND_A64,
    EXCEPTION_TEST_VECTOR_A64,
};
use zelqa_gfx::scenes::{EXCEPTION_FAULT_VA, ExceptionInfo, reg_value, variable_reg};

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

/// A kernel fault on a stack guard page. The test `kguard` ends here; any other
/// context still stops, but the reason is the guard and not a generic fault (D72).
pub fn kernel_stack_guard(addr: u64) -> ! {
    crate::log::write_fmt_panicking(format_args!(
        "exception: kernel stack guard addr={addr:#x}\n"
    ));
    struct P;
    impl Write for P {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            crate::log::write_fmt_panicking(format_args!("{s}"));
            Ok(())
        }
    }
    let rt = crate::BOOT
        .try_lock()
        .and_then(|b| *b)
        .map_or(0, |s| s.runtime_services);
    match crate::test_mode() {
        Some("kguard") => {
            let _ = writeln!(P, "ZELQA-TEST: PASS kguard");
            crate::power::off(rt, true);
        }
        Some(name) => {
            let _ = writeln!(P, "ZELQA-TEST: FAIL {name} (kernel stack guard)");
            crate::power::off(rt, false);
        }
        None => crate::arch::halt_forever(),
    }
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
    if let Some(esr) = real.esr {
        crate::log::write_fmt_panicking(format_args!("  esr={esr:#018x}\n"));
    }
    for r in real.regs {
        crate::log::write_fmt_panicking(format_args!(
            "  {name}={value:#018x}\n",
            name = r.name,
            value = r.value
        ));
    }

    crate::screen::exception(real);

    struct P;
    impl Write for P {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            crate::log::write_fmt_panicking(format_args!("{s}"));
            Ok(())
        }
    }
    match crate::test_mode() {
        Some("exception-screen") => {
            if let Err(why) = check_exception_screen(real) {
                let _ = writeln!(P, "ZELQA-TEST: FAIL exception-screen ({why})");
            } else {
                let _ = writeln!(P, "ZELQA-TEST: PASS exception-screen");
            }
            crate::arch::halt_forever();
        }
        Some("exception-fault") => {
            if let Err(why) = check_exception_fault(real) {
                let _ = writeln!(P, "ZELQA-TEST: FAIL exception-fault ({why})");
            } else {
                let _ = writeln!(P, "ZELQA-TEST: PASS exception-fault");
            }
            crate::arch::halt_forever();
        }
        Some(name) => {
            let _ = writeln!(P, "ZELQA-TEST: FAIL {name} (unexpected exception)");
            let state = crate::BOOT.try_lock().and_then(|b| *b);
            crate::power::off(state.map_or(0, |s| s.runtime_services), false);
        }
        None => crate::arch::halt_forever(),
    }
}

fn check_exception_screen(real: &ExceptionInfo<'_>) -> Result<(), &'static str> {
    #[cfg(target_arch = "x86_64")]
    let (kind, vector, gprs) = (
        EXCEPTION_TEST_KIND_X86,
        EXCEPTION_TEST_VECTOR_X86,
        EXCEPTION_TEST_GPRS_X86,
    );
    #[cfg(target_arch = "aarch64")]
    let (kind, vector, gprs) = (
        EXCEPTION_TEST_KIND_A64,
        EXCEPTION_TEST_VECTOR_A64,
        EXCEPTION_TEST_GPRS_A64,
    );
    if real.kind != kind {
        return Err("wrong kind");
    }
    if real.vector != vector {
        return Err("wrong vector");
    }
    if real.pc == 0 {
        return Err("pc is 0");
    }
    if real.addr != 0 {
        return Err("unexpected fault address");
    }
    #[cfg(target_arch = "aarch64")]
    {
        if real.esr != Some(EXCEPTION_TEST_ESR_A64) {
            return Err("wrong ESR");
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if real.esr.is_some() {
            return Err("unexpected ESR");
        }
        if reg_value(real.regs, "cs") != Some(EXCEPTION_CS) {
            return Err("wrong cs");
        }
        if reg_value(real.regs, "ss") != Some(EXCEPTION_SS) {
            return Err("wrong ss");
        }
        if reg_value(real.regs, "cr2") != Some(0) {
            return Err("wrong cr2");
        }
    }
    check_gprs(real, gprs)
}

fn check_exception_fault(real: &ExceptionInfo<'_>) -> Result<(), &'static str> {
    #[cfg(target_arch = "x86_64")]
    let (kind, vector, gprs) = (
        EXCEPTION_FAULT_KIND_X86,
        EXCEPTION_FAULT_VECTOR_X86,
        EXCEPTION_FAULT_GPRS_X86,
    );
    #[cfg(target_arch = "aarch64")]
    let (kind, vector, gprs) = (
        EXCEPTION_FAULT_KIND_A64,
        EXCEPTION_FAULT_VECTOR_A64,
        EXCEPTION_FAULT_GPRS_A64,
    );
    if real.kind != kind {
        return Err("wrong kind");
    }
    if real.vector != vector {
        return Err("wrong vector");
    }
    if real.pc == 0 {
        return Err("pc is 0");
    }
    if real.addr != EXCEPTION_FAULT_VA {
        return Err("wrong fault address");
    }
    #[cfg(target_arch = "aarch64")]
    {
        let Some(esr) = real.esr else {
            return Err("missing ESR");
        };
        // Data abort from the same EL (EC 0x25). ISS is asserted on serial but
        // may vary by translation level, so the golden masks those glyphs (D40).
        if zelqa_gfx::scenes::esr_ec(esr) != 0x25 {
            return Err("ESR is not a same-EL data abort");
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if reg_value(real.regs, "cr2") != Some(EXCEPTION_FAULT_VA) {
            return Err("wrong cr2");
        }
        if reg_value(real.regs, "cs") != Some(EXCEPTION_CS) {
            return Err("wrong cs");
        }
        if reg_value(real.regs, "ss") != Some(EXCEPTION_SS) {
            return Err("wrong ss");
        }
    }
    check_gprs(real, gprs)
}

fn check_gprs(
    real: &ExceptionInfo<'_>,
    expected: &[zelqa_gfx::scenes::Reg<'_>],
) -> Result<(), &'static str> {
    for exp in expected {
        if variable_reg(exp.name) {
            continue;
        }
        match reg_value(real.regs, exp.name) {
            Some(v) if v == exp.value => {}
            Some(_) => return Err("wrong preloaded register"),
            None => return Err("missing preloaded register"),
        }
    }
    Ok(())
}
