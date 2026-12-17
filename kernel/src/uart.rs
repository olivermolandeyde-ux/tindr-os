// SPDX-License-Identifier: Apache-2.0
//! Polled UART output for the kernel log. The device comes from ACPI (or, later, the device
//! tree); nothing here knows an address by heart.

use core::fmt;
use core::ptr;
use zelqa_acpi::Uart;

/// Upper bound on polling a busy transmitter, so a dead UART can never hang the kernel.
const SPIN_LIMIT: u32 = 1_000_000;

#[derive(Debug)]
pub struct Port {
    uart: Uart,
}

impl Port {
    /// Takes over a UART the firmware left configured (baud rate and framing are kept).
    ///
    /// # Safety
    /// `uart` must describe a real UART that nothing else drives, mapped 1:1 if memory mapped.
    pub unsafe fn new(uart: Uart) -> Self {
        Port { uart }
    }

    /// The MMIO base, if this UART is memory mapped.
    pub fn mmio_base(&self) -> Option<u64> {
        match self.uart {
            Uart::Pl011 { base } | Uart::Ns16550Mmio { base, .. } => Some(base),
            _ => None,
        }
    }

    /// Reads one byte if the receiver has data ready.
    pub fn get(&mut self) -> Option<u8> {
        match self.uart {
            Uart::Ns16550Io { port } if crate::arch::HAS_IO_PORTS => {
                // SAFETY: `port` is the UART handed to `new`, which this Port owns.
                if unsafe { crate::arch::inb(port + 5) } & 0x01 != 0 {
                    // SAFETY: as above; RBR is at offset 0.
                    Some(unsafe { crate::arch::inb(port) })
                } else {
                    None
                }
            }
            Uart::Ns16550Io { .. } => None,
            Uart::Ns16550Mmio { base, reg_shift } => {
                let reg = |i: u64| crate::paging::kpa(base + (i << reg_shift)) as *const u32;
                // SAFETY: MMIO register of the UART owned by this Port (identity mapped).
                if unsafe { ptr::read_volatile(reg(5)) } & 0x01 != 0 {
                    // SAFETY: as above.
                    Some((unsafe { ptr::read_volatile(reg(0)) } & 0xff) as u8)
                } else {
                    None
                }
            }
            Uart::Pl011 { base } => {
                // PL011: FR bit 4 = receive FIFO empty; DR at 0x00.
                // SAFETY: MMIO register of the UART owned by this Port (identity mapped).
                let fr =
                    unsafe { ptr::read_volatile(crate::paging::kpa(base + 0x18) as *const u32) };
                if fr & 0x10 == 0 {
                    // SAFETY: as above.
                    Some(
                        (unsafe { ptr::read_volatile(crate::paging::kpa(base) as *const u32) }
                            & 0xff) as u8,
                    )
                } else {
                    None
                }
            }
        }
    }

    fn put(&mut self, b: u8) {
        match self.uart {
            Uart::Ns16550Io { port } if crate::arch::HAS_IO_PORTS => {
                // 16550: LSR (base+5) bit 5 = transmit holding register empty.
                for _ in 0..SPIN_LIMIT {
                    // SAFETY: `port` is the UART handed to `new`, which this Port owns.
                    if unsafe { crate::arch::inb(port + 5) } & 0x20 != 0 {
                        break;
                    }
                }
                // SAFETY: as above; THR is at offset 0.
                unsafe { crate::arch::outb(port, b) };
            }
            // No I/O port space on this architecture: nothing to write to.
            Uart::Ns16550Io { .. } => {}
            Uart::Ns16550Mmio { base, reg_shift } => {
                let reg = |i: u64| crate::paging::kpa(base + (i << reg_shift)) as *mut u32;
                for _ in 0..SPIN_LIMIT {
                    // SAFETY: MMIO register of the UART owned by this Port (identity mapped).
                    if unsafe { ptr::read_volatile(reg(5)) } & 0x20 != 0 {
                        break;
                    }
                }
                // SAFETY: as above.
                unsafe { ptr::write_volatile(reg(0), u32::from(b)) };
            }
            Uart::Pl011 { base } => {
                // PL011: FR (0x18) bit 5 = transmit FIFO full; DR at 0x00.
                for _ in 0..SPIN_LIMIT {
                    // SAFETY: MMIO register of the UART owned by this Port (identity mapped).
                    if unsafe { ptr::read_volatile(crate::paging::kpa(base + 0x18) as *const u32) }
                        & 0x20
                        == 0
                    {
                        break;
                    }
                }
                // SAFETY: as above.
                unsafe { ptr::write_volatile(crate::paging::kpa(base) as *mut u32, u32::from(b)) };
            }
        }
    }
}

impl fmt::Write for Port {
    /// UTF-8 bytes as they are; `\n` becomes `\r\n`.
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' {
                self.put(b'\r');
            }
            self.put(b);
        }
        Ok(())
    }
}
