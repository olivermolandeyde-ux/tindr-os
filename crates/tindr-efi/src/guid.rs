// SPDX-License-Identifier: Apache-2.0
//! `EFI_GUID` and the configuration table GUIDs Tindr cares about.

/// A UEFI GUID in its in-memory (mixed-endian) layout.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl Guid {
    pub const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

/// `EFI_ACPI_20_TABLE_GUID` (UEFI spec 4.6): points at an ACPI 2.0+ RSDP.
pub const ACPI_20_TABLE: Guid = Guid::new(
    0x8868_e871,
    0xe4f1,
    0x11d3,
    [0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81],
);

/// `EFI_DTB_TABLE_GUID`: points at a flattened Device Tree blob.
pub const DTB_TABLE: Guid = Guid::new(
    0xb1b6_21d5,
    0xf19c,
    0x41a5,
    [0x83, 0x0b, 0xd9, 0x15, 0x2c, 0x69, 0xaa, 0xe0],
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_16_bytes() {
        assert_eq!(core::mem::size_of::<Guid>(), 16);
        assert_ne!(ACPI_20_TABLE, DTB_TABLE);
    }
}
