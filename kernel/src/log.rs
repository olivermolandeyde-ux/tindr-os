// SPDX-License-Identifier: Apache-2.0
//! The kernel log: the discovered UART, a ring of recent lines, and (when there is no UART)
//! the screen console that shows that ring.

use crate::sync::SpinLock;
use crate::uart::Port;
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicBool, Ordering};
use zelqa_gfx::scenes::ConsoleLines;

static SERIAL: SpinLock<Option<Port>> = SpinLock::new(None);
/// The most recent log lines (always kept; shown by the screen console).
pub static LINES: SpinLock<ConsoleLines> = SpinLock::new(ConsoleLines::new());
static SCREEN_LOG: AtomicBool = AtomicBool::new(false);

/// Shows the log on the screen from now on (used when no UART was found).
pub fn enable_screen() {
    SCREEN_LOG.store(true, Ordering::Release);
    crate::screen::console();
}

/// True when the log owns the framebuffer (no serial console).
pub fn uses_screen() -> bool {
    SCREEN_LOG.load(Ordering::Acquire)
}

pub fn set_serial(p: Port) {
    *SERIAL.lock() = Some(p);
}

/// Echoes typed console bytes exactly, without adding a line break.
pub fn echo_bytes(bytes: &[u8]) {
    if let Some(p) = SERIAL.lock().as_mut() {
        for &b in bytes {
            if b >= 0x20 || b == b'\n' || b == b'\r' {
                let _ = p.write_fmt(format_args!("{}", b as char));
            }
        }
    }
}

/// One typed console byte, if the console UART has one waiting.
pub fn read_char() -> Option<u8> {
    SERIAL.lock().as_mut().and_then(Port::get)
}

pub fn has_serial() -> bool {
    SERIAL.lock().is_some()
}

/// The MMIO base of the discovered console UART, if it is memory mapped.
pub fn serial_mmio_base() -> Option<u64> {
    SERIAL.lock().as_ref().and_then(Port::mmio_base)
}

/// Like `has_serial`, for the panic path: never waits for the lock (assumes a UART if the
/// lock is held, since only a UART write holds it for long).
pub fn has_serial_nonblocking() -> bool {
    SERIAL.try_lock().is_none_or(|g| g.is_some())
}

pub fn write_fmt(args: fmt::Arguments<'_>) {
    if let Some(p) = SERIAL.lock().as_mut() {
        let _ = p.write_fmt(args);
    }
    let _ = LINES.lock().write_fmt(args);
}

/// One line for the serial log only. For values that differ from host to host (the
/// GIC version, addresses, counter frequency): they are worth having on a serial
/// console, but must not be in the on-screen log, which the goldens compare exactly.
#[cfg_attr(target_arch = "x86_64", allow(dead_code))]
pub fn serial_line(args: fmt::Arguments<'_>) {
    if let Some(p) = SERIAL.lock().as_mut() {
        let _ = p.write_fmt(args);
        let _ = p.write_str("\n");
    }
}

/// Ends a log line; the screen console (if on) redraws once per line.
pub fn end_line() {
    write_fmt(format_args!("\n"));
    if SCREEN_LOG.load(Ordering::Acquire) {
        crate::screen::console();
    }
}

/// Logging from the panic path: never waits for a lock that the panicking code may hold.
pub fn write_fmt_panicking(args: fmt::Arguments<'_>) {
    if let Some(mut g) = SERIAL.try_lock()
        && let Some(p) = g.as_mut()
    {
        let _ = p.write_fmt(args);
    }
}

#[macro_export]
macro_rules! kprintln {
    () => {
        $crate::log::end_line()
    };
    ($($t:tt)*) => {{
        $crate::log::write_fmt(format_args!($($t)*));
        $crate::log::end_line();
    }};
}
