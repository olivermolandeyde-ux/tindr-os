// SPDX-License-Identifier: Apache-2.0
//! Raw UART output through `EFI_SERIAL_IO_PROTOCOL`.
//!
//! Unlike `ConOut`, this never touches the screen, so a test that owns the display can still
//! report over serial.

use core::fmt;
use zelqa_efi::raw::SerialIo;

/// Byte sink on the first serial port. `\n` is sent as `\r\n`.
#[derive(Debug)]
pub struct SerialPort {
    pub(crate) io: *mut SerialIo,
}

impl SerialPort {
    fn write_bytes(&mut self, bytes: &[u8]) -> fmt::Result {
        let mut rest = bytes;
        let mut stalls = 0;
        while !rest.is_empty() {
            let mut n = rest.len();
            // SAFETY: `io` came from LocateProtocol and stays valid while boot services run;
            // `n` and the buffer describe a live slice.
            let status = unsafe { ((*self.io).write)(self.io, &mut n, rest.as_ptr().cast()) };
            if status.is_error() && n == 0 {
                return Err(fmt::Error);
            }
            if n == 0 {
                stalls += 1;
                if stalls > 1000 {
                    return Err(fmt::Error);
                }
            }
            rest = &rest[n.min(rest.len())..];
        }
        Ok(())
    }
}

impl fmt::Write for SerialPort {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for (i, part) in s.split('\n').enumerate() {
            if i > 0 {
                self.write_bytes(b"\r\n")?;
            }
            self.write_bytes(part.as_bytes())?;
        }
        Ok(())
    }
}
