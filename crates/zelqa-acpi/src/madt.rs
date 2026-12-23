// SPDX-License-Identifier: Apache-2.0
//! Multiple APIC Description Table (ACPI 6.5, 5.2.12).

use crate::{Error, Sdt};

/// MADT entry types we decode (ACPI 6.5, Table 5.19).
pub const LOCAL_APIC: u8 = 0;
pub const IO_APIC: u8 = 1;
pub const SOURCE_OVERRIDE: u8 = 2;
pub const LOCAL_APIC_OVERRIDE: u8 = 5;
pub const GICC: u8 = 0x0B;
pub const GICD: u8 = 0x0C;
pub const GICR: u8 = 0x0E;
pub const GIC_MSI_FRAME: u8 = 0x0F;
pub const GIC_ITS: u8 = 0x10;

/// A checksum-verified MADT, with a 32-bit local APIC address that a type-5 entry may override.
#[derive(Debug, Clone, Copy)]
pub struct Madt<'a> {
    /// Flags at offset 40 (`PCAT_COMPAT` is bit 0: the 8259 must be masked).
    pub flags: u32,
    raw_apic: u32,
    override_apic: Option<u64>,
    rest: &'a [u8],
}

impl<'a> Madt<'a> {
    /// Decodes a validated table if it is a MADT long enough for the header fields.
    pub fn parse(t: &Sdt<'a>) -> Result<Self, Error> {
        if &t.signature() != b"APIC" {
            return Err(Error::WrongSignature);
        }
        // Local APIC address (36) + flags (40); entries follow at 44.
        let raw_apic = t.u32_at(36).ok_or(Error::BadLength)?;
        let flags = t.u32_at(40).ok_or(Error::BadLength)?;
        let rest = t.bytes.get(44..).ok_or(Error::BadLength)?;
        let mut m = Madt {
            flags,
            raw_apic,
            override_apic: None,
            rest,
        };
        for e in m.entries() {
            if let MadtEntry::LocalApicOverride { address } = e {
                m.override_apic = Some(address);
                break;
            }
        }
        Ok(m)
    }

    /// The 64-bit local APIC address, after applying a type-5 override if one is present.
    pub fn local_apic(&self) -> u64 {
        self.override_apic.unwrap_or(u64::from(self.raw_apic))
    }

    /// True when the machine also has a dual-8259 that must be masked (flag bit 0).
    pub fn pcat_compat(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn entries(&self) -> MadtEntries<'a> {
        MadtEntries { rest: self.rest }
    }
}

/// One typed MADT entry. Unknown or truncated kinds are skipped by the iterator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MadtEntry {
    LocalApic {
        acpi_id: u8,
        apic_id: u8,
        flags: u32,
    },
    IoApic {
        id: u8,
        address: u32,
        gsi_base: u32,
    },
    LocalApicOverride {
        address: u64,
    },
    /// An old PC interrupt that arrives on another input, or with another signal.
    SourceOverride {
        irq: u8,
        gsi: u32,
        flags: u16,
    },
    Gicc {
        cpu_interface: u32,
        uid: u32,
        flags: u32,
        base: u64,
        gicr: u64,
        mpidr: u64,
    },
    Gicd {
        id: u32,
        base: u64,
        version: u8,
    },
    Gicr {
        base: u64,
        length: u32,
    },
    GicMsiFrame {
        id: u32,
        base: u64,
    },
    GicIts {
        id: u32,
        base: u64,
    },
}

impl MadtEntry {
    fn parse(typ: u8, raw: &[u8]) -> Option<Self> {
        let u8_at = |o: usize| raw.get(o).copied();
        let u32_at = |o: usize| Some(u32::from_le_bytes(raw.get(o..o + 4)?.try_into().ok()?));
        let u64_at = |o: usize| Some(u64::from_le_bytes(raw.get(o..o + 8)?.try_into().ok()?));
        Some(match typ {
            LOCAL_APIC if raw.len() >= 8 => Self::LocalApic {
                acpi_id: u8_at(2)?,
                apic_id: u8_at(3)?,
                flags: u32_at(4)?,
            },
            IO_APIC if raw.len() >= 12 => Self::IoApic {
                id: u8_at(2)?,
                address: u32_at(4)?,
                gsi_base: u32_at(8)?,
            },
            SOURCE_OVERRIDE if raw.len() >= 10 => Self::SourceOverride {
                irq: u8_at(3)?,
                gsi: u32_at(4)?,
                flags: u16::from_le_bytes([u8_at(8)?, u8_at(9)?]),
            },
            LOCAL_APIC_OVERRIDE if raw.len() >= 12 => Self::LocalApicOverride {
                address: u64_at(4)?,
            },
            // ACPI 6.5 GICC (type 0x0B): type/length at 0, reserved at 2,
            // CPU interface 4, UID 8, flags 12, base 32, GICR 60, MPIDR 68.
            GICC if raw.len() >= 40 => Self::Gicc {
                cpu_interface: u32_at(4)?,
                uid: u32_at(8)?,
                flags: u32_at(12)?,
                base: u64_at(32)?,
                gicr: if raw.len() >= 68 { u64_at(60)? } else { 0 },
                mpidr: if raw.len() >= 76 { u64_at(68)? } else { 0 },
            },
            GICD if raw.len() >= 24 => Self::Gicd {
                id: u32_at(4)?,
                base: u64_at(8)?,
                version: u8_at(20).unwrap_or(0),
            },
            GICR if raw.len() >= 16 => Self::Gicr {
                base: u64_at(4)?,
                length: u32_at(12)?,
            },
            GIC_MSI_FRAME if raw.len() >= 16 => Self::GicMsiFrame {
                id: u32_at(4)?,
                base: u64_at(8)?,
            },
            GIC_ITS if raw.len() >= 16 => Self::GicIts {
                id: u32_at(4)?,
                base: u64_at(8)?,
            },
            _ => return None,
        })
    }

    /// Local APIC / GICC Enabled flag (bit 0).
    pub fn enabled(self) -> bool {
        match self {
            Self::LocalApic { flags, .. } | Self::Gicc { flags, .. } => flags & 1 != 0,
            _ => true,
        }
    }
}

/// Iterator over well-formed MADT entries. A bad length stops the walk (no panic).
#[derive(Debug, Clone, Copy)]
pub struct MadtEntries<'a> {
    rest: &'a [u8],
}

impl<'a> Iterator for MadtEntries<'a> {
    type Item = MadtEntry;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let typ = *self.rest.first()?;
            let len = *self.rest.get(1)? as usize;
            if len < 2 || len > self.rest.len() {
                self.rest = &[];
                return None;
            }
            let raw = &self.rest[..len];
            self.rest = &self.rest[len..];
            if let Some(e) = MadtEntry::parse(typ, raw) {
                return Some(e);
            }
        }
    }
}
