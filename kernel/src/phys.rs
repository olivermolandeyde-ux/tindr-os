// SPDX-License-Identifier: Apache-2.0
//! Reading physical memory while the firmware's identity mapping is still active (M1).
//!
//! A read is allowed only inside a single memory-map descriptor that describes memory (not
//! MMIO, not unusable), so a bad pointer in a firmware table cannot make the kernel touch
//! device registers or unmapped space.

use tindr_efi::memmap::{MemoryMap, kind};

#[derive(Debug, Clone, Copy)]
pub struct Identity<'a> {
    pub map: MemoryMap<'a>,
}

impl<'a> Identity<'a> {
    fn readable(&self, addr: u64, len: usize) -> bool {
        let Some(end) = addr.checked_add(len as u64) else {
            return false;
        };
        addr != 0
            && self.map.iter().any(|d| {
                !matches!(
                    d.kind,
                    kind::MMIO | kind::MMIO_PORT_SPACE | kind::UNUSABLE | kind::UNACCEPTED
                ) && d.phys_start <= addr
                    && d.phys_end().is_some_and(|e| end <= e)
            })
    }
}

impl tindr_acpi::PhysMem for Identity<'_> {
    fn read(&self, addr: u64, len: usize) -> Option<&[u8]> {
        if !self.readable(addr, len) {
            return None;
        }
        // SAFETY: the range lies inside one memory-map descriptor of RAM-like memory, which the
        // UEFI identity mapping (still active in M1) covers; firmware tables there are not
        // modified while the kernel reads them.
        Some(unsafe { core::slice::from_raw_parts(addr as *const u8, len) })
    }
}
