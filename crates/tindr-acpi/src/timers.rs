// SPDX-License-Identifier: Apache-2.0
//! Timer description tables: HPET, GTDT, and the ACPI PM timer in the FADT
//! (ACPI 6.5, 5.2.9, 5.2.20 and 5.2.24).

use crate::{Error, Gas, Sdt};

/// The High Precision Event Timer block (HPET table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hpet {
    pub block_id: u32,
    pub address: Gas,
    pub number: u8,
    pub min_tick: u16,
    pub page_protection: u8,
}

impl Hpet {
    pub fn parse(t: &Sdt<'_>) -> Result<Self, Error> {
        if &t.signature() != b"HPET" {
            return Err(Error::WrongSignature);
        }
        // Event Timer Block ID (36), GAS (40), number (52), min tick (53), page prot (55).
        if t.bytes.len() < 56 {
            return Err(Error::BadLength);
        }
        let address =
            Gas::parse(t.bytes.get(40..52).ok_or(Error::BadLength)?).ok_or(Error::BadLength)?;
        if address.address == 0 {
            return Err(Error::BadLength);
        }
        Ok(Hpet {
            block_id: t.u32_at(36).ok_or(Error::BadLength)?,
            address,
            number: t.bytes[52],
            min_tick: u16::from_le_bytes([t.bytes[53], t.bytes[54]]),
            page_protection: t.bytes[55],
        })
    }
}

/// One ARM generic timer described by the GTDT (GSIV + flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GtdtTimer {
    pub gsiv: u32,
    pub flags: u32,
}

impl GtdtTimer {
    /// A GSIV of 0 means the timer is not implemented.
    pub fn implemented(self) -> bool {
        self.gsiv != 0
    }

    /// Flag bit 0: 1 = level-triggered, 0 = edge.
    pub fn level(self) -> bool {
        self.flags & 1 != 0
    }

    /// Flag bit 2: the timer is always-on.
    pub fn always_on(self) -> bool {
        self.flags & (1 << 2) != 0
    }
}

/// The Generic Timer Description Table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gtdt {
    pub cnt_control_base: u64,
    pub cnt_read_base: u64,
    pub secure_el1: GtdtTimer,
    pub non_secure_el1: GtdtTimer,
    pub virtual_timer: GtdtTimer,
    pub non_secure_el2: GtdtTimer,
    pub virtual_el2: Option<GtdtTimer>,
}

impl Gtdt {
    pub fn parse(t: &Sdt<'_>) -> Result<Self, Error> {
        if &t.signature() != b"GTDT" {
            return Err(Error::WrongSignature);
        }
        // Through CntReadBase (80) and platform-timer count (88); virtual EL2 is at 96 (rev 3+).
        if t.bytes.len() < 96 {
            return Err(Error::BadLength);
        }
        let timer = |off: usize| -> Result<GtdtTimer, Error> {
            Ok(GtdtTimer {
                gsiv: t.u32_at(off).ok_or(Error::BadLength)?,
                flags: t.u32_at(off + 4).ok_or(Error::BadLength)?,
            })
        };
        Ok(Gtdt {
            cnt_control_base: t.u64_at(36).ok_or(Error::BadLength)?,
            cnt_read_base: t.u64_at(80).ok_or(Error::BadLength)?,
            secure_el1: timer(48)?,
            non_secure_el1: timer(56)?,
            virtual_timer: timer(64)?,
            non_secure_el2: timer(72)?,
            virtual_el2: if t.bytes.len() >= 104 {
                Some(timer(96)?)
            } else {
                None
            },
        })
    }
}

/// The ACPI Power Management Timer (from the FADT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PmTimer {
    pub address: Gas,
    /// True when the counter is 32 bits wide; otherwise 24 bits.
    pub bits32: bool,
}

impl PmTimer {
    /// Prefers `X_PM_TMR_BLK` when the FADT is long enough; otherwise `PM_TMR_BLK`.
    pub fn from_fadt(t: &Sdt<'_>) -> Result<Self, Error> {
        if &t.signature() != b"FACP" {
            return Err(Error::WrongSignature);
        }
        if t.bytes.len() < 92 {
            return Err(Error::BadLength);
        }
        let bits32 = t.bytes[91] >= 4;
        let x = if t.bytes.len() >= 220 {
            Gas::parse(&t.bytes[208..220]).filter(|g| g.address != 0)
        } else {
            None
        };
        let address = if let Some(g) = x {
            g
        } else {
            let port = t.u32_at(76).ok_or(Error::BadLength)?;
            if port == 0 {
                return Err(Error::BadLength);
            }
            Gas {
                space: Gas::SYSTEM_IO,
                bit_width: if bits32 { 32 } else { 24 },
                bit_offset: 0,
                access_size: if bits32 { 3 } else { 2 },
                address: u64::from(port),
            }
        };
        Ok(PmTimer { address, bits32 })
    }
}
