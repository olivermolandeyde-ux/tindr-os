// SPDX-License-Identifier: Apache-2.0
//! The kernel log: the discovered UART for now; the screen console joins in later in M1.

use crate::sync::SpinLock;
use crate::uart::Port;
use core::fmt::{self, Write};

static SERIAL: SpinLock<Option<Port>> = SpinLock::new(None);

pub fn set_serial(p: Port) {
    *SERIAL.lock() = Some(p);
}

pub fn has_serial() -> bool {
    SERIAL.lock().is_some()
}

pub fn write_fmt(args: fmt::Arguments<'_>) {
    if let Some(p) = SERIAL.lock().as_mut() {
        let _ = p.write_fmt(args);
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
        $crate::log::write_fmt(format_args!("\n"))
    };
    ($($t:tt)*) => {{
        $crate::log::write_fmt(format_args!($($t)*));
        $crate::log::write_fmt(format_args!("\n"));
    }};
}
