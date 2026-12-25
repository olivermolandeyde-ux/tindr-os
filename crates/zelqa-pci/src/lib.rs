// SPDX-License-Identifier: Apache-2.0
//! PCIe ECAM addressing, config-space access and capability parsing (M7).
//!
//! The crate is pure `no_std` logic: the kernel and user-space drivers supply
//! the MMIO reads and writes. `Mcfg` parses the ACPI MCFG table, `ecam_address`
//! turns a bus/device/function/register into the ECAM offset, and `Config`
//! walks a snapshot of one function's 256-byte (or 4 KiB) config space.
#![no_std]

#[cfg(test)]
extern crate std;

/// Size of one function's ECAM config space in bytes.
pub const CONFIG_SIZE: usize = 4096;
/// Number of 32-bit words in one config space.
pub const CONFIG_WORDS: usize = CONFIG_SIZE / 4;
/// ACPI MCFG header length: SDT header (36) plus reserved (8).
pub const MCFG_HEADER_LEN: usize = 44;
/// One MCFG allocation entry: base, segment, start bus, end bus, reserved.
pub const MCFG_ENTRY_LEN: usize = 16;
/// Largest number of MCFG entries this parser keeps.
pub const MAX_MCFG_ENTRIES: usize = 32;

/// Standard config-space offsets.
pub const VENDOR_DEVICE: u16 = 0x00;
pub const COMMAND_STATUS: u16 = 0x04;
pub const CLASS_REVISION: u16 = 0x08;
pub const HEADER_TYPE: u16 = 0x0c;
pub const BAR0: u16 = 0x10;
pub const CAPABILITY_POINTER: u16 = 0x34;
pub const SUBSYSTEM_IDS: u16 = 0x2c;
/// Status bit 4: the capability list is valid.
pub const STATUS_CAP_LIST: u32 = 1 << 20;
/// Command bits.
pub const COMMAND_IO: u32 = 1 << 0;
pub const COMMAND_MEMORY: u32 = 1 << 1;
pub const COMMAND_BUS_MASTER: u32 = 1 << 2;
/// First byte offset a capability list pointer may hold.
pub const FIRST_CAPABILITY: u8 = 0x40;
/// Most capabilities walked before the list is treated as broken.
pub const MAX_CAPABILITIES: usize = 48;

/// Why a PCIe structure or access was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    TooShort,
    BadMagic,
    BadLength,
    BadBase,
    BadBusRange,
    TooManyEntries,
    BadDevice,
    BadFunction,
    BadOffset,
    BadBar,
    BadCapability,
}

/// One MCFG allocation entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct McfgEntry {
    pub base: u64,
    pub segment: u16,
    pub start_bus: u8,
    pub end_bus: u8,
}

/// Iterator over the validated MCFG entries.
#[derive(Debug)]
pub struct McfgIter<'a> {
    entries: &'a [u8],
    index: usize,
}

impl Iterator for McfgIter<'_> {
    type Item = McfgEntry;

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.index * MCFG_ENTRY_LEN;
        let raw = self.entries.get(start..start + MCFG_ENTRY_LEN)?;
        self.index += 1;
        Some(decode_entry(raw))
    }
}

fn decode_entry(raw: &[u8]) -> McfgEntry {
    McfgEntry {
        base: u64::from_le_bytes([
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ]),
        segment: u16::from_le_bytes([raw[8], raw[9]]),
        start_bus: raw[10],
        end_bus: raw[11],
    }
}

/// A parsed, validated ACPI MCFG table.
#[derive(Clone, Copy, Debug)]
pub struct Mcfg<'a> {
    entries: &'a [u8],
}

impl<'a> Mcfg<'a> {
    /// Validates the SDT header, length, entry count and every entry.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < MCFG_HEADER_LEN {
            return Err(Error::TooShort);
        }
        if &bytes[0..4] != b"MCFG" {
            return Err(Error::BadMagic);
        }
        let length = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        if length < MCFG_HEADER_LEN
            || length > bytes.len()
            || !(length - MCFG_HEADER_LEN).is_multiple_of(MCFG_ENTRY_LEN)
        {
            return Err(Error::BadLength);
        }
        let count = (length - MCFG_HEADER_LEN) / MCFG_ENTRY_LEN;
        if count > MAX_MCFG_ENTRIES {
            return Err(Error::TooManyEntries);
        }
        let entries = &bytes[MCFG_HEADER_LEN..length];
        for i in 0..count {
            let raw = &entries[i * MCFG_ENTRY_LEN..(i + 1) * MCFG_ENTRY_LEN];
            let e = decode_entry(raw);
            if e.base == 0 || e.base & 0xfff != 0 {
                return Err(Error::BadBase);
            }
            if e.start_bus > e.end_bus {
                return Err(Error::BadBusRange);
            }
        }
        Ok(Self { entries })
    }

    /// Number of allocation entries.
    pub fn len(&self) -> usize {
        self.entries.len() / MCFG_ENTRY_LEN
    }

    /// Whether the table has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates over the allocation entries in table order.
    pub fn entries(&self) -> McfgIter<'a> {
        McfgIter {
            entries: self.entries,
            index: 0,
        }
    }

    /// Returns the entry of `segment` that covers `bus`.
    pub fn find(&self, segment: u16, bus: u8) -> Option<McfgEntry> {
        self.entries()
            .find(|e| e.segment == segment && bus >= e.start_bus && bus <= e.end_bus)
    }
}

fn bar_kind(lo: u32) -> Result<(bool, u8), Error> {
    if lo & 1 != 0 {
        return Ok((true, 0));
    }
    let kind = (lo >> 1) & 3;
    if kind == 1 || kind == 3 {
        return Err(Error::BadBar);
    }
    Ok((false, kind as u8))
}

/// Decoded BAR location, before sizing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarBase {
    pub io: bool,
    pub is_64: bool,
    pub prefetchable: bool,
    pub base: u64,
}

/// Decodes a BAR value into its address and type bits.
pub fn bar_base(lo: u32, hi: Option<u32>) -> Result<Option<BarBase>, Error> {
    if lo == 0 {
        return Ok(None);
    }
    let (io, kind) = bar_kind(lo)?;
    if io {
        return Ok(Some(BarBase {
            io: true,
            is_64: false,
            prefetchable: false,
            base: u64::from(lo & !0x3),
        }));
    }
    let is_64 = kind == 2;
    let base = if is_64 {
        let upper = hi.ok_or(Error::BadBar)?;
        (u64::from(upper) << 32) | u64::from(lo & !0xf)
    } else {
        u64::from(lo & !0xf)
    };
    Ok(Some(BarBase {
        io: false,
        is_64,
        prefetchable: lo & 0x8 != 0,
        base,
    }))
}

/// Computes a BAR's size from the mask read after writing all ones.
pub fn bar_size(lo_mask: u32, hi_mask: Option<u32>) -> Result<u64, Error> {
    let (io, kind) = bar_kind(lo_mask)?;
    let mask = if io {
        u64::from(lo_mask & !0x3)
    } else if kind == 2 {
        let upper = hi_mask.ok_or(Error::BadBar)?;
        (u64::from(upper) << 32) | u64::from(lo_mask & !0xf)
    } else {
        u64::from(lo_mask & !0xf)
    };
    let size = if io {
        (!(mask & 0xffff_ffff)).wrapping_add(1) & 0xffff_ffff
    } else if kind == 2 {
        (!mask).wrapping_add(1)
    } else {
        (!(mask & 0xffff_ffff)).wrapping_add(1) & 0xffff_ffff
    };
    if mask == 0 || size == 0 || size & (size - 1) != 0 {
        return Err(Error::BadBar);
    }
    Ok(size)
}

/// Snapshot of one function's config space, with helpers for IDs, command
/// bits, BAR bases and a loop-safe capability walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    words: [u32; CONFIG_WORDS],
}

impl Default for Config {
    fn default() -> Self {
        Self::new()
    }
}

/// One capability list entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capability {
    pub id: u8,
    pub offset: u8,
}

impl Config {
    /// All-zero config space.
    pub const fn new() -> Self {
        Self {
            words: [0; CONFIG_WORDS],
        }
    }

    fn word_index(offset: u16) -> Result<usize, Error> {
        if !offset.is_multiple_of(4) || usize::from(offset) + 4 > CONFIG_SIZE {
            return Err(Error::BadOffset);
        }
        Ok(usize::from(offset) / 4)
    }

    /// Reads one aligned 32-bit config word.
    pub fn read32(&self, offset: u16) -> Result<u32, Error> {
        Ok(self.words[Self::word_index(offset)?])
    }

    /// Writes one aligned 32-bit config word.
    pub fn write32(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        let i = Self::word_index(offset)?;
        self.words[i] = value;
        Ok(())
    }

    /// Writes an arbitrary 32-bit word directly, for tests and raw tables.
    pub fn with_word(mut self, offset: u16, value: u32) -> Result<Self, Error> {
        self.write32(offset, value)?;
        Ok(self)
    }

    pub fn vendor_id(&self) -> Result<u16, Error> {
        Ok((self.read32(VENDOR_DEVICE)? & 0xffff) as u16)
    }

    pub fn device_id(&self) -> Result<u16, Error> {
        Ok((self.read32(VENDOR_DEVICE)? >> 16) as u16)
    }

    /// Returns (base class, subclass, programming interface).
    pub fn class_code(&self) -> Result<(u8, u8, u8), Error> {
        let w = self.read32(CLASS_REVISION)?;
        Ok(((w >> 24) as u8, (w >> 16) as u8, (w >> 8) as u8))
    }

    /// Header type without the multifunction bit.
    pub fn header_type(&self) -> Result<u8, Error> {
        Ok((self.read32(HEADER_TYPE)? as u8) & 0x7f)
    }

    pub fn command(&self) -> Result<u32, Error> {
        Ok(self.read32(COMMAND_STATUS)? & 0xffff)
    }

    pub fn status(&self) -> Result<u32, Error> {
        Ok(self.read32(COMMAND_STATUS)? >> 16)
    }

    /// Reads BAR `index` (0..6), skipping the upper half of a 64-bit BAR.
    pub fn bar_base(&self, index: usize) -> Result<Option<BarBase>, Error> {
        if index >= 6 {
            return Err(Error::BadBar);
        }
        let lo = self.read32(BAR0 + (index as u16) * 4)?;
        if lo == 0 {
            return Ok(None);
        }
        let (io, kind) = bar_kind(lo)?;
        let hi = if !io && kind == 2 {
            if index + 1 >= 6 {
                return Err(Error::BadBar);
            }
            Some(self.read32(BAR0 + ((index + 1) as u16) * 4)?)
        } else {
            None
        };
        bar_base(lo, hi)
    }

    /// Whether the capability list bit is set in the status register.
    pub fn has_capability_list(&self) -> Result<bool, Error> {
        Ok(self.status()? & (STATUS_CAP_LIST >> 16) != 0)
    }

    /// Validates the capability pointer and returns an iterator. A device with
    /// no capability-list bit yields an empty iterator.
    pub fn capabilities(&self) -> Result<CapIter<'_>, Error> {
        if !self.has_capability_list()? {
            return Ok(CapIter {
                config: self,
                next: 0,
                seen: 0,
                count: 0,
            });
        }
        let ptr = (self.read32(CAPABILITY_POINTER)? & 0xff) as u8;
        if ptr == 0 {
            return Ok(CapIter {
                config: self,
                next: 0,
                seen: 0,
                count: 0,
            });
        }
        if ptr < FIRST_CAPABILITY || ptr & 3 != 0 {
            return Err(Error::BadCapability);
        }
        Ok(CapIter {
            config: self,
            next: ptr,
            seen: 0,
            count: 0,
        })
    }

    /// Finds the first capability with `id`.
    pub fn find_capability(&self, id: u8) -> Result<Option<u8>, Error> {
        for cap in self.capabilities()? {
            let cap = cap?;
            if cap.id == id {
                return Ok(Some(cap.offset));
            }
        }
        Ok(None)
    }
}

/// Loop-safe iterator over the capability list.
#[derive(Debug)]
pub struct CapIter<'a> {
    config: &'a Config,
    next: u8,
    seen: u64,
    count: usize,
}

impl Iterator for CapIter<'_> {
    type Item = Result<Capability, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next == 0 {
            return None;
        }
        if self.count >= MAX_CAPABILITIES {
            self.next = 0;
            return Some(Err(Error::BadCapability));
        }
        let offset = self.next;
        let word = match self.config.read32(u16::from(offset)) {
            Ok(w) => w,
            Err(_) => {
                self.next = 0;
                return Some(Err(Error::BadCapability));
            }
        };
        let bit = 1u64 << (offset / 4);
        if self.seen & bit != 0 {
            self.next = 0;
            return Some(Err(Error::BadCapability));
        }
        self.seen |= bit;
        self.count += 1;
        let id = word as u8;
        let next = (word >> 8) as u8;
        if next != 0 && (next < FIRST_CAPABILITY || next & 3 != 0) {
            self.next = 0;
            return Some(Err(Error::BadCapability));
        }
        self.next = next;
        Some(Ok(Capability { id, offset }))
    }
}

/// Builds a valid MCFG table in a caller-provided buffer and returns its length.
/// Used by tests and firmware-style self-tests.
pub fn encode_mcfg(entries: &[McfgEntry], out: &mut [u8]) -> Result<usize, Error> {
    if entries.len() > MAX_MCFG_ENTRIES {
        return Err(Error::TooManyEntries);
    }
    let length = MCFG_HEADER_LEN + entries.len() * MCFG_ENTRY_LEN;
    if out.len() < length {
        return Err(Error::TooShort);
    }
    out[..length].fill(0);
    out[0..4].copy_from_slice(b"MCFG");
    out[4..8].copy_from_slice(&(length as u32).to_le_bytes());
    for (i, e) in entries.iter().enumerate() {
        if e.base == 0 || e.base & 0xfff != 0 {
            return Err(Error::BadBase);
        }
        if e.start_bus > e.end_bus {
            return Err(Error::BadBusRange);
        }
        let at = MCFG_HEADER_LEN + i * MCFG_ENTRY_LEN;
        out[at..at + 8].copy_from_slice(&e.base.to_le_bytes());
        out[at + 8..at + 10].copy_from_slice(&e.segment.to_le_bytes());
        out[at + 10] = e.start_bus;
        out[at + 11] = e.end_bus;
    }
    Ok(length)
}

/// ECAM address of one aligned config dword. The bus number is relative to the
/// entry's `start_bus`, as required by the PCI Firmware specification.
pub fn ecam_address(
    entry: &McfgEntry,
    bus: u8,
    dev: u8,
    function: u8,
    offset: u16,
) -> Result<u64, Error> {
    if bus < entry.start_bus || bus > entry.end_bus {
        return Err(Error::BadBusRange);
    }
    if dev >= 32 {
        return Err(Error::BadDevice);
    }
    if function >= 8 {
        return Err(Error::BadFunction);
    }
    if offset >= CONFIG_SIZE as u16 || !offset.is_multiple_of(4) {
        return Err(Error::BadOffset);
    }
    let delta = u64::from(bus - entry.start_bus) << 20;
    let addr = entry.base
        + delta
        + (u64::from(dev) << 15)
        + (u64::from(function) << 12)
        + u64::from(offset);
    Ok(addr)
}

/// Where a memory BAR of `size` bytes that the firmware left without an address may be
/// put: above the highest range `used` above 4 GiB, both ends given as start and first
/// byte after. `None` when nothing is up there to go by.
pub fn place(used: impl Iterator<Item = (u64, u64)>, size: u64) -> Option<u64> {
    let top = used
        .filter(|&(start, end)| start >= 1 << 32 && end > start)
        .map(|(_, end)| end)
        .max()?;
    let align = size.max(2 << 20).checked_next_power_of_two()?;
    top.checked_next_multiple_of(align)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_without_an_address_goes_above_what_is_used() {
        let used = [
            (0xc000_0000, 0xd000_0000),
            (0x40_1000_0000, 0x40_1001_0000),
            (0x40_0000_0000, 0x40_0200_0000),
        ];
        let at = place(used.into_iter(), 0x1000).unwrap();
        assert_eq!(at, 0x40_1020_0000);
        assert!(used.iter().all(|u| at >= u.1 || at + 0x1000 <= u.0));
        // Nothing above 4 GiB: there is nothing to go by.
        assert_eq!(
            place([(0xc000_0000, 0xd000_0000)].into_iter(), 0x1000),
            None
        );
    }

    #[test]
    fn mcfg_parses_and_addresses_devices() {
        let entries = [
            McfgEntry {
                base: 0xb000_0000,
                segment: 0,
                start_bus: 0,
                end_bus: 0xff,
            },
            McfgEntry {
                base: 0xc000_0000,
                segment: 1,
                start_bus: 0x80,
                end_bus: 0x8f,
            },
        ];
        let mut table = [0u8; 128];
        let len = encode_mcfg(&entries, &mut table).unwrap();
        let mcfg = Mcfg::parse(&table[..len]).unwrap();
        assert_eq!(mcfg.len(), 2);
        assert!(!mcfg.is_empty());
        assert_eq!(mcfg.find(0, 0).unwrap().base, 0xb000_0000);
        assert_eq!(mcfg.find(1, 0x85).unwrap().start_bus, 0x80);
        assert!(mcfg.find(1, 0x90).is_none());
        assert!(mcfg.find(0, 0xff).is_some());
        let e = mcfg.find(0, 0).unwrap();
        assert_eq!(ecam_address(&e, 0, 0, 0, 0).unwrap(), 0xb000_0000);
        assert_eq!(
            ecam_address(&e, 2, 31, 7, 0xffc).unwrap(),
            0xb000_0000 + (2 << 20) + (31 << 15) + (7 << 12) + 0xffc
        );
        let e2 = mcfg.find(1, 0x80).unwrap();
        assert_eq!(ecam_address(&e2, 0x80, 0, 0, 0).unwrap(), 0xc000_0000);
        assert_eq!(
            ecam_address(&e2, 0x85, 0, 0, 0).unwrap(),
            0xc000_0000 + (5 << 20)
        );
        assert_eq!(ecam_address(&e, 0, 32, 0, 0), Err(Error::BadDevice));
        assert_eq!(ecam_address(&e, 0, 0, 8, 0), Err(Error::BadFunction));
        assert_eq!(ecam_address(&e, 0, 0, 0, 2), Err(Error::BadOffset));
        assert_eq!(ecam_address(&e2, 0x7f, 0, 0, 0), Err(Error::BadBusRange));
    }

    #[test]
    fn mcfg_rejects_bad_tables() {
        assert!(matches!(Mcfg::parse(&[0; 8]), Err(Error::TooShort)));
        let mut table = [0u8; 64];
        assert!(matches!(Mcfg::parse(&table), Err(Error::BadMagic)));
        table[0..4].copy_from_slice(b"MCFG");
        table[4..8].copy_from_slice(&44u32.to_le_bytes());
        assert!(Mcfg::parse(&table).unwrap().is_empty());
        table[4..8].copy_from_slice(&50u32.to_le_bytes());
        assert!(matches!(Mcfg::parse(&table), Err(Error::BadLength)));
        let e = McfgEntry {
            base: 0xb000_0000,
            segment: 0,
            start_bus: 0,
            end_bus: 0,
        };
        let mut table = [0u8; 128];
        let len = encode_mcfg(&[e], &mut table).unwrap();
        table[MCFG_HEADER_LEN + 10] = 1; // start after end (end is still 0)
        assert!(matches!(
            Mcfg::parse(&table[..len]),
            Err(Error::BadBusRange)
        ));
        let mut table = [0u8; 128];
        encode_mcfg(&[e], &mut table).unwrap();
        table[MCFG_HEADER_LEN] = 1; // misaligned base
        assert!(matches!(Mcfg::parse(&table), Err(Error::BadBase)));
        let many = [e; MAX_MCFG_ENTRIES + 1];
        assert!(matches!(
            encode_mcfg(&many, &mut [0u8; 1024]),
            Err(Error::TooManyEntries)
        ));
    }

    #[test]
    fn config_capabilities_and_bars() {
        let mut c = Config::new();
        // virtio vendor 0x1af4, modern virtio-net device 0x1041
        c.write32(VENDOR_DEVICE, 0x1041_1af4).unwrap();
        // command memory+bus master, status capability-list bit
        c.write32(
            COMMAND_STATUS,
            (1 << 20) | COMMAND_MEMORY | COMMAND_BUS_MASTER,
        )
        .unwrap();
        c.write32(CLASS_REVISION, 0x0200_0100).unwrap(); // network / ethernet
        c.write32(HEADER_TYPE, 0).unwrap();
        // BAR0: 64-bit memory BAR at 0xfe00_0000, BAR2: I/O at 0x2000
        c.write32(BAR0, 0xfe00_0004).unwrap();
        c.write32(BAR0 + 4, 0x0000_0000).unwrap();
        c.write32(BAR0 + 8, 0x2001).unwrap();
        assert_eq!(c.vendor_id().unwrap(), 0x1af4);
        assert_eq!(c.device_id().unwrap(), 0x1041);
        assert_eq!(c.class_code().unwrap(), (2, 0, 1));
        assert_eq!(c.header_type().unwrap(), 0);
        assert_eq!(c.command().unwrap(), COMMAND_MEMORY | COMMAND_BUS_MASTER);
        assert_eq!(
            c.bar_base(0).unwrap(),
            Some(BarBase {
                io: false,
                is_64: true,
                prefetchable: false,
                base: 0xfe00_0000
            })
        );
        assert_eq!(c.bar_base(1).unwrap(), None); // upper half of the 64-bit BAR
        assert_eq!(
            c.bar_base(2).unwrap(),
            Some(BarBase {
                io: true,
                is_64: false,
                prefetchable: false,
                base: 0x2000
            })
        );
        // capability list: 0x40 -> vendor-specific 0x09 -> MSI-X 0x11
        c.write32(CAPABILITY_POINTER, 0x40).unwrap();
        c.write32(0x40, 0x0000_5009).unwrap();
        c.write32(0x50, 0x0000_0011).unwrap();
        assert!(c.has_capability_list().unwrap());
        let caps: std::vec::Vec<_> = c.capabilities().unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(
            caps,
            std::vec![
                Capability {
                    id: 0x09,
                    offset: 0x40
                },
                Capability {
                    id: 0x11,
                    offset: 0x50
                }
            ]
        );
        assert_eq!(c.find_capability(0x09).unwrap(), Some(0x40));
        assert_eq!(c.find_capability(0x11).unwrap(), Some(0x50));
        assert_eq!(c.find_capability(0x05).unwrap(), None);
        // A loop in the list is refused, not endless.
        c.write32(0x50, 0x0000_4011).unwrap();
        assert_eq!(c.find_capability(0x05), Err(Error::BadCapability));
        // Invalid start pointer.
        c.write32(CAPABILITY_POINTER, 0x20).unwrap();
        assert_eq!(c.find_capability(0x09), Err(Error::BadCapability));
        // No capability-list bit => empty list.
        c.write32(COMMAND_STATUS, 0).unwrap();
        assert_eq!(c.capabilities().unwrap().count(), 0);
    }

    #[test]
    fn bar_sizes_and_invalid_bars() {
        assert_eq!(bar_size(0xffff_c000, None).unwrap(), 0x4000); // 32-bit memory
        assert_eq!(bar_size(0xffff_fffd, None).unwrap(), 4); // I/O
        assert_eq!(bar_size(0xffff_fffc, None), Err(Error::BadBar)); // 64-bit needs upper word
        assert_eq!(bar_size(0xffff_c004, Some(0xffff_ffff)).unwrap(), 0x4000);
        assert_eq!(
            bar_size(0x0000_0004, Some(0xffff_fffe)).unwrap(),
            0x2_0000_0000
        );
        assert_eq!(bar_size(0xffff_000c, Some(0xffff_ffff)).unwrap(), 0x1_0000);
        assert!(bar_size(0, None).is_err()); // no writable bits
        assert!(bar_size(0xffff_fff2, None).is_err()); // reserved type bits
        assert!(bar_size(0xffff_fff0, None).is_ok());
        assert_eq!(
            bar_base(0x0000_0001, None).unwrap(),
            Some(BarBase {
                io: true,
                is_64: false,
                prefetchable: false,
                base: 0
            })
        );
        assert_eq!(bar_base(0, None).unwrap(), None);
        assert_eq!(bar_base(0xffff_fff6, None), Err(Error::BadBar));
        assert_eq!(bar_base(0x1000_0006, None), Err(Error::BadBar));
    }

    #[test]
    fn fuzz_tables_and_configs_never_panic() {
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut table = [0u8; 128];
        let valid_entry = McfgEntry {
            base: 0xb000_0000,
            segment: 0,
            start_bus: 0,
            end_bus: 0xff,
        };
        let len = encode_mcfg(&[valid_entry], &mut table).unwrap();
        for _ in 0..3000 {
            let mut bytes = table[..len].to_vec();
            let flips = (next() % 4 + 1) as usize;
            for _ in 0..flips {
                let at = (next() as usize) % bytes.len();
                bytes[at] ^= (next() as u8) | 1;
            }
            let _ = Mcfg::parse(&bytes);
        }
        for len in 0..table.len() {
            let _ = Mcfg::parse(&table[..len]);
        }
        for _ in 0..3000 {
            let mut c = Config::new();
            let n = (next() % 64 + 1) as usize;
            for _ in 0..n {
                let off = ((next() % (CONFIG_WORDS as u64)) * 4) as u16;
                let _ = c.write32(off, next() as u32);
            }
            let _ = c.vendor_id();
            let _ = c.class_code();
            let _ = c.bar_base(0);
            let _ = c.bar_base(5);
            if let Ok(caps) = c.capabilities() {
                for cap in caps.take(MAX_CAPABILITIES + 1) {
                    let _ = cap;
                }
            }
            let lo = next() as u32;
            let hi = next() as u32;
            let _ = bar_base(lo, Some(hi));
            let _ = bar_size(lo, Some(hi));
        }
    }
}
