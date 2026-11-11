// SPDX-License-Identifier: Apache-2.0
//! Parser for the memory map returned by `EFI_BOOT_SERVICES.GetMemoryMap()`.
//!
//! The firmware reports a `DescriptorSize` that may be larger than the structure in the
//! specification, so descriptors are read with that stride and never cast in place.

/// Size of `EFI_MEMORY_DESCRIPTOR` as defined in UEFI 2.10 (type, pad, 4 x u64).
pub const MIN_DESCRIPTOR_SIZE: usize = 40;
/// Size of one UEFI page.
pub const PAGE_SIZE: u64 = 4096;

/// `EFI_MEMORY_TYPE` values used by Tindr.
pub mod kind {
    pub const RESERVED: u32 = 0;
    pub const LOADER_CODE: u32 = 1;
    pub const LOADER_DATA: u32 = 2;
    pub const BOOT_SERVICES_CODE: u32 = 3;
    pub const BOOT_SERVICES_DATA: u32 = 4;
    pub const RUNTIME_SERVICES_CODE: u32 = 5;
    pub const RUNTIME_SERVICES_DATA: u32 = 6;
    pub const CONVENTIONAL: u32 = 7;
    pub const UNUSABLE: u32 = 8;
    pub const ACPI_RECLAIM: u32 = 9;
    pub const ACPI_NVS: u32 = 10;
    pub const MMIO: u32 = 11;
    pub const MMIO_PORT_SPACE: u32 = 12;
    pub const PAL_CODE: u32 = 13;
    pub const PERSISTENT: u32 = 14;
    pub const UNACCEPTED: u32 = 15;
}

/// One decoded memory descriptor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Descriptor {
    pub kind: u32,
    pub phys_start: u64,
    pub virt_start: u64,
    pub pages: u64,
    pub attribute: u64,
}

impl Descriptor {
    /// End address (exclusive), or `None` on overflow.
    pub fn phys_end(&self) -> Option<u64> {
        self.pages
            .checked_mul(PAGE_SIZE)
            .and_then(|len| self.phys_start.checked_add(len))
    }
}

/// Why a memory map buffer was rejected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MapError {
    /// `DescriptorSize` is smaller than the spec structure.
    DescriptorTooSmall,
    /// `DescriptorSize` is not a multiple of 8 (the spec requires 8-byte alignment).
    DescriptorMisaligned,
    /// `MemoryMapSize` is larger than the buffer that holds it.
    SizeExceedsBuffer,
    /// A descriptor's range overflows the 64-bit address space.
    RangeOverflow,
}

/// A validated view over raw memory map bytes.
#[derive(Clone, Copy, Debug)]
pub struct MemoryMap<'a> {
    bytes: &'a [u8],
    desc_size: usize,
}

impl<'a> MemoryMap<'a> {
    /// Validates `buf[..map_size]` as a list of descriptors of `desc_size` bytes.
    /// Trailing bytes that do not form a full descriptor are ignored.
    pub fn parse(buf: &'a [u8], map_size: usize, desc_size: usize) -> Result<Self, MapError> {
        if desc_size < MIN_DESCRIPTOR_SIZE {
            return Err(MapError::DescriptorTooSmall);
        }
        if !desc_size.is_multiple_of(8) {
            return Err(MapError::DescriptorMisaligned);
        }
        if map_size > buf.len() {
            return Err(MapError::SizeExceedsBuffer);
        }
        let map = Self {
            bytes: &buf[..map_size - map_size % desc_size],
            desc_size,
        };
        if map.iter().any(|d| d.phys_end().is_none()) {
            return Err(MapError::RangeOverflow);
        }
        Ok(map)
    }

    pub fn len(&self) -> usize {
        self.bytes.len() / self.desc_size
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn iter(&self) -> impl Iterator<Item = Descriptor> + 'a {
        self.bytes.chunks_exact(self.desc_size).map(decode)
    }

    /// Total pages of memory of type `kind`.
    pub fn pages_of(&self, kind: u32) -> u64 {
        self.iter()
            .filter(|d| d.kind == kind)
            .map(|d| d.pages)
            .fold(0, u64::saturating_add)
    }

    /// Bytes usable by an OS after `ExitBootServices` (conventional + loader + boot services).
    pub fn usable_bytes(&self) -> u64 {
        [
            kind::CONVENTIONAL,
            kind::LOADER_CODE,
            kind::LOADER_DATA,
            kind::BOOT_SERVICES_CODE,
            kind::BOOT_SERVICES_DATA,
        ]
        .iter()
        .map(|&k| self.pages_of(k))
        .fold(0, u64::saturating_add)
        .saturating_mul(PAGE_SIZE)
    }

    /// True if no two descriptors overlap in physical address space.
    pub fn is_non_overlapping(&self) -> bool {
        // O(n^2) is fine: firmware maps have tens to a few hundred entries, and this needs no heap.
        for (i, a) in self.iter().enumerate() {
            for b in self.iter().skip(i + 1) {
                let (a_end, b_end) = (
                    a.phys_end().unwrap_or(u64::MAX),
                    b.phys_end().unwrap_or(u64::MAX),
                );
                if a.pages > 0 && b.pages > 0 && a.phys_start < b_end && b.phys_start < a_end {
                    return false;
                }
            }
        }
        true
    }
}

fn read_u64(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(a)
}

fn decode(b: &[u8]) -> Descriptor {
    let mut k = [0u8; 4];
    k.copy_from_slice(&b[0..4]);
    Descriptor {
        kind: u32::from_le_bytes(k),
        phys_start: read_u64(b, 8),
        virt_start: read_u64(b, 16),
        pages: read_u64(b, 24),
        attribute: read_u64(b, 32),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    /// Small deterministic PRNG for randomised tests (no external crates).
    pub(crate) struct XorShift(pub u64);
    impl XorShift {
        pub(crate) fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
    }

    fn push(buf: &mut Vec<u8>, desc_size: usize, d: Descriptor) {
        let start = buf.len();
        buf.extend_from_slice(&d.kind.to_le_bytes());
        buf.extend_from_slice(&[0; 4]);
        for v in [d.phys_start, d.virt_start, d.pages, d.attribute] {
            buf.extend_from_slice(&v.to_le_bytes());
        }
        buf.resize(start + desc_size, 0xEE);
    }

    fn d(kind: u32, start: u64, pages: u64) -> Descriptor {
        Descriptor {
            kind,
            phys_start: start,
            virt_start: 0,
            pages,
            attribute: 0xF,
        }
    }

    #[test]
    fn parses_with_firmware_stride() {
        for desc_size in [40, 48, 56] {
            let mut buf = Vec::new();
            push(&mut buf, desc_size, d(kind::CONVENTIONAL, 0x10_0000, 256));
            push(
                &mut buf,
                desc_size,
                d(kind::BOOT_SERVICES_DATA, 0x20_0000, 16),
            );
            push(&mut buf, desc_size, d(kind::MMIO, 0xFEC0_0000, 1));
            buf.extend_from_slice(&[1, 2, 3]); // partial trailing garbage
            let map = MemoryMap::parse(&buf, buf.len(), desc_size).unwrap();
            assert_eq!(map.len(), 3);
            assert_eq!(
                map.iter().nth(1).unwrap(),
                d(kind::BOOT_SERVICES_DATA, 0x20_0000, 16)
            );
            assert_eq!(map.pages_of(kind::CONVENTIONAL), 256);
            assert_eq!(map.usable_bytes(), (256 + 16) * PAGE_SIZE);
            assert!(map.is_non_overlapping());
        }
    }

    #[test]
    fn rejects_bad_input() {
        let buf = [0u8; 80];
        assert_eq!(
            MemoryMap::parse(&buf, 80, 32).unwrap_err(),
            MapError::DescriptorTooSmall
        );
        assert_eq!(
            MemoryMap::parse(&buf, 80, 44).unwrap_err(),
            MapError::DescriptorMisaligned
        );
        assert_eq!(
            MemoryMap::parse(&buf, 81, 40).unwrap_err(),
            MapError::SizeExceedsBuffer
        );
        let mut ovf = Vec::new();
        push(&mut ovf, 40, d(kind::CONVENTIONAL, u64::MAX - 4095, 2));
        assert_eq!(
            MemoryMap::parse(&ovf, 40, 40).unwrap_err(),
            MapError::RangeOverflow
        );
    }

    #[test]
    fn detects_overlap() {
        let mut buf = Vec::new();
        push(&mut buf, 40, d(kind::CONVENTIONAL, 0x1000, 4));
        push(&mut buf, 40, d(kind::LOADER_DATA, 0x4000, 1));
        assert!(
            !MemoryMap::parse(&buf, buf.len(), 40)
                .unwrap()
                .is_non_overlapping()
        );
    }

    /// Random bytes and sizes must never panic, and accepted maps must be self-consistent.
    #[test]
    fn fuzz_parse_never_panics() {
        let mut rng = XorShift(0xdead_beef_cafe_f00d);
        for _ in 0..5000 {
            let len = (rng.next() % 400) as usize;
            let buf: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            let map_size = (rng.next() % 450) as usize;
            let desc_size = (rng.next() % 72) as usize;
            if let Ok(map) = MemoryMap::parse(&buf, map_size, desc_size) {
                assert_eq!(map.iter().count(), map.len());
                assert!(map.len() * desc_size <= map_size);
                let _ = map.usable_bytes();
                let _ = map.is_non_overlapping();
            }
        }
    }
}
