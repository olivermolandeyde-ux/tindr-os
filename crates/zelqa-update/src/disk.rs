// SPDX-License-Identifier: Apache-2.0
//! A/B system disk layout shared by the installer, block driver and host tests
//! (M15 T5).
//!
//! The raw disk starts with one 4096-byte reserved header block. The two
//! CRC-protected 512-byte metadata sectors live at LBA 0 and 1 inside it.
//! Slot A starts at block 1 (byte 4096) and slot B directly after slot A.
//! Slots are 32 MiB and 4 KiB aligned, so the block driver can read and write
//! them with 4096-byte requests.

use crate::ab::Slot;

/// Block size used for system slot image transfers.
pub const BLOCK_SIZE: usize = 4096;
/// Reserved header bytes before the first slot.
pub const HEADER_BYTES: u64 = 4096;
/// Bytes reserved for one A/B system slot (32 MiB).
pub const SLOT_BYTES: u64 = 32 * 1024 * 1024;
/// Complete raw disk size: header plus both slots.
pub const DISK_BYTES: u64 = HEADER_BYTES + 2 * SLOT_BYTES;

/// Byte offset of `slot` from the start of the disk.
pub const fn slot_offset(slot: Slot) -> u64 {
    match slot {
        Slot::A => HEADER_BYTES,
        Slot::B => HEADER_BYTES + SLOT_BYTES,
    }
}

/// First 4096-byte block of `slot`.
pub const fn slot_block(slot: Slot) -> u64 {
    slot_offset(slot) / BLOCK_SIZE as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_layout_is_aligned_and_within_the_disk() {
        assert_eq!(HEADER_BYTES % BLOCK_SIZE as u64, 0);
        assert_eq!(SLOT_BYTES % BLOCK_SIZE as u64, 0);
        assert_eq!(SLOT_BYTES, 32 * 1024 * 1024);
        assert_eq!(slot_offset(Slot::A), 4096);
        assert_eq!(slot_block(Slot::A), 1);
        assert_eq!(slot_offset(Slot::B), 4096 + SLOT_BYTES);
        assert_eq!(slot_block(Slot::B), 1 + 32 * 1024 * 1024 / 4096);
        assert!(slot_offset(Slot::A) + SLOT_BYTES <= slot_offset(Slot::B));
        assert_eq!(slot_offset(Slot::B) + SLOT_BYTES, DISK_BYTES);
        let limit = 300 * 1024 * 1024u64;
        assert!(DISK_BYTES <= limit);
        let meta_end = crate::ab::META_LBAS[crate::ab::META_COPIES - 1] * 512 + 512;
        assert!(meta_end <= HEADER_BYTES);
    }
}
