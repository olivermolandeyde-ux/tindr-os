// SPDX-License-Identifier: Apache-2.0
//! ACPI table discovery for the ZELQA kernel (ACPI 6.5, chapter 5; SPCR from the Microsoft
//! "Serial Port Console Redirection Table" specification).
//!
//! The kernel reads physical memory through [`PhysMem`]; host tests implement it over a byte
//! vector, so every parser here runs (and is fuzzed) on the host. Every table is length- and
//! checksum-verified before any field is read.
#![no_std]

#[cfg(test)]
extern crate std;

extern crate alloc;

pub mod aml;
pub mod aml_scan;
pub mod i2c_hid;
pub mod madt;
pub mod timers;

use zelqa_efi::rsdp;
use zelqa_pci::Mcfg;

pub use madt::{Madt, MadtEntries, MadtEntry};
pub use timers::{Gtdt, GtdtTimer, Hpet, PmTimer};

/// Read access to physical memory. `read` returns `None` for ranges that are not readable.
pub trait PhysMem {
    fn read(&self, addr: u64, len: usize) -> Option<&[u8]>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Unreadable,
    BadRsdp(rsdp::RsdpError),
    NoXsdt,
    BadLength,
    BadChecksum,
    WrongSignature,
}

/// Standard table header size.
pub const HEADER_LEN: usize = 36;
/// Largest table accepted (the DSDT of a big machine is a few hundred KiB).
pub const MAX_TABLE_LEN: usize = 4 << 20;

/// A checksum-verified System Description Table.
#[derive(Debug, Clone, Copy)]
pub struct Sdt<'a> {
    pub bytes: &'a [u8],
}

impl<'a> Sdt<'a> {
    /// Validates a table whose first byte is at `addr`.
    pub fn at<M: PhysMem + ?Sized>(mem: &'a M, addr: u64) -> Result<Self, Error> {
        let head = mem.read(addr, HEADER_LEN).ok_or(Error::Unreadable)?;
        let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if !(HEADER_LEN..=MAX_TABLE_LEN).contains(&len) {
            return Err(Error::BadLength);
        }
        let bytes = mem.read(addr, len).ok_or(Error::Unreadable)?;
        Self::from_bytes(bytes)
    }

    /// Validates a table held in `bytes` (exactly its declared length or longer).
    pub fn from_bytes(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::BadLength);
        }
        let len = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        if !(HEADER_LEN..=MAX_TABLE_LEN).contains(&len) || len > bytes.len() {
            return Err(Error::BadLength);
        }
        let bytes = &bytes[..len];
        if bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b)) != 0 {
            return Err(Error::BadChecksum);
        }
        Ok(Sdt { bytes })
    }

    pub fn signature(&self) -> [u8; 4] {
        [self.bytes[0], self.bytes[1], self.bytes[2], self.bytes[3]]
    }

    pub fn revision(&self) -> u8 {
        self.bytes[8]
    }

    /// The table contents after the 36-byte header.
    pub fn body(&self) -> &'a [u8] {
        &self.bytes[HEADER_LEN..]
    }

    pub fn u64_at(&self, off: usize) -> Option<u64> {
        Some(u64::from_le_bytes(
            self.bytes.get(off..off + 8)?.try_into().ok()?,
        ))
    }

    pub fn u32_at(&self, off: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            self.bytes.get(off..off + 4)?.try_into().ok()?,
        ))
    }
}

/// The root of the ACPI tables: a validated XSDT.
#[derive(Debug, Clone, Copy)]
pub struct Acpi<'a, M: PhysMem + ?Sized> {
    mem: &'a M,
    xsdt: Sdt<'a>,
}

impl<'a, M: PhysMem + ?Sized> Acpi<'a, M> {
    /// Starts from the RSDP at `rsdp_addr` (revision 2+, XSDT required).
    pub fn new(mem: &'a M, rsdp_addr: u64) -> Result<Self, Error> {
        let head = mem
            .read(rsdp_addr, rsdp::V1_LEN + 4)
            .ok_or(Error::Unreadable)?;
        let len = rsdp::declared_len(head).ok_or(Error::BadRsdp(rsdp::RsdpError::BadLength))?;
        let bytes = mem.read(rsdp_addr, len).ok_or(Error::Unreadable)?;
        let r = rsdp::parse(bytes).map_err(Error::BadRsdp)?;
        let xsdt_addr = r.xsdt_address.filter(|&a| a != 0).ok_or(Error::NoXsdt)?;
        let xsdt = Sdt::at(mem, xsdt_addr)?;
        if &xsdt.signature() != b"XSDT" {
            return Err(Error::WrongSignature);
        }
        Ok(Acpi { mem, xsdt })
    }

    /// Every table the XSDT points at that validates (broken entries are skipped).
    pub fn tables(&self) -> impl Iterator<Item = Sdt<'a>> + '_ {
        self.xsdt
            .body()
            .as_chunks::<8>()
            .0
            .iter()
            .filter_map(|c| Sdt::at(self.mem, u64::from_le_bytes(*c)).ok())
    }

    /// Number of entries in the XSDT (valid or not).
    pub fn entry_count(&self) -> usize {
        self.xsdt.body().len() / 8
    }

    pub fn find(&self, sig: &[u8; 4]) -> Option<Sdt<'a>> {
        self.tables().find(|t| &t.signature() == sig)
    }

    /// The DSDT, found through the FADT (`X_DSDT` preferred over the 32-bit `DSDT`).
    pub fn dsdt(&self) -> Option<Sdt<'a>> {
        let fadt = self.find(b"FACP")?;
        let x = fadt.u64_at(140).filter(|&a| a != 0);
        let addr = x.or_else(|| fadt.u32_at(40).map(u64::from).filter(|&a| a != 0))?;
        let t = Sdt::at(self.mem, addr).ok()?;
        (&t.signature() == b"DSDT").then_some(t)
    }

    /// The MADT, if the XSDT has a valid one.
    pub fn madt(&self) -> Option<Madt<'a>> {
        Madt::parse(&self.find(b"APIC")?).ok()
    }

    /// The HPET table, if present and well-formed.
    pub fn hpet(&self) -> Option<Hpet> {
        Hpet::parse(&self.find(b"HPET")?).ok()
    }

    /// The Generic Timer Description Table, if present and well-formed.
    pub fn gtdt(&self) -> Option<Gtdt> {
        Gtdt::parse(&self.find(b"GTDT")?).ok()
    }

    /// The ACPI PM timer described by the FADT, if any.
    pub fn pm_timer(&self) -> Option<PmTimer> {
        PmTimer::from_fadt(&self.find(b"FACP")?).ok()
    }

    /// The PCIe ECAM layout described by the MCFG table, if present and valid.
    pub fn mcfg(&self) -> Option<Mcfg<'a>> {
        Mcfg::parse(self.find(b"MCFG")?.bytes).ok()
    }

    /// The console UART: SPCR first, then a COM port described statically in the DSDT.
    pub fn console_uart(&self) -> Option<(Uart, UartSource)> {
        if let Some(u) = self.find(b"SPCR").and_then(|t| spcr_uart(&t)) {
            return Some((u, UartSource::Spcr));
        }
        let dsdt = self.dsdt()?;
        // VirtualBox on Arm describes its PL011 here and has no SPCR.
        if let Some(base) = aml_scan::pl011(dsdt.body()) {
            return Some((Uart::Pl011 { base }, UartSource::Dsdt));
        }
        aml_scan::com_port(dsdt.body()).map(|port| (Uart::Ns16550Io { port }, UartSource::Dsdt))
    }
}

/// A UART the kernel knows how to drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Uart {
    /// 16550-compatible in x86 I/O port space.
    Ns16550Io { port: u16 },
    /// 16550-compatible, memory mapped, registers `1 << reg_shift` bytes apart.
    Ns16550Mmio { base: u64, reg_shift: u8 },
    /// Arm PL011 (or SBSA generic UART, a PL011 subset), memory mapped.
    Pl011 { base: u64 },
}

impl core::fmt::Display for Uart {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match *self {
            Uart::Ns16550Io { port } => write!(f, "16550 at I/O port {port:#x}"),
            Uart::Ns16550Mmio { base, reg_shift } => {
                write!(f, "16550 at {base:#x} (stride {})", 1u32 << reg_shift)
            }
            Uart::Pl011 { base } => write!(f, "PL011 at {base:#x}"),
        }
    }
}

/// Where the UART description came from (logged by the kernel).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UartSource {
    Spcr,
    Dsdt,
    DeviceTree,
}

impl UartSource {
    pub fn name(self) -> &'static str {
        match self {
            UartSource::Spcr => "ACPI SPCR",
            UartSource::Dsdt => "ACPI DSDT",
            UartSource::DeviceTree => "device tree",
        }
    }
}

/// Generic Address Structure (ACPI 6.5, 5.2.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gas {
    pub space: u8,
    pub bit_width: u8,
    pub bit_offset: u8,
    pub access_size: u8,
    pub address: u64,
}

impl Gas {
    pub const SYSTEM_MEMORY: u8 = 0;
    pub const SYSTEM_IO: u8 = 1;

    pub fn parse(b: &[u8]) -> Option<Gas> {
        let b = b.get(..12)?;
        Some(Gas {
            space: b[0],
            bit_width: b[1],
            bit_offset: b[2],
            access_size: b[3],
            address: u64::from_le_bytes(b[4..12].try_into().ok()?),
        })
    }
}

/// Decodes the console UART from a validated SPCR table.
pub fn spcr_uart(t: &Sdt<'_>) -> Option<Uart> {
    if &t.signature() != b"SPCR" {
        return None;
    }
    let kind = *t.bytes.get(36)?;
    let gas = Gas::parse(t.bytes.get(40..52)?)?;
    if gas.address == 0 {
        return None;
    }
    match (kind, gas.space) {
        // 0: full 16550, 1: 16450 subset, 0x12: 16550-compatible with GAS-described layout.
        (0 | 1 | 0x12, Gas::SYSTEM_IO) => u16::try_from(gas.address)
            .ok()
            .map(|port| Uart::Ns16550Io { port }),
        (0 | 1 | 0x12, Gas::SYSTEM_MEMORY) => Some(Uart::Ns16550Mmio {
            base: gas.address,
            // Access size 3 (dword) means 32-bit registers, 4 bytes apart.
            reg_shift: if gas.access_size == 3 || gas.bit_width == 32 {
                2
            } else {
                0
            },
        }),
        // 3: Arm PL011, 0x0E: Arm SBSA generic UART (PL011 register subset).
        (3 | 0x0E, Gas::SYSTEM_MEMORY) => Some(Uart::Pl011 { base: gas.address }),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
