// SPDX-License-Identifier: Apache-2.0
//! AArch64 4 KiB-granule 4-level page tables (48-bit VA, TTBR0 and TTBR1),
//! 4 KiB / 2 MiB / 1 GiB leaves.
//!
//! Attribute indexes match the kernel MAIR (D27): 0 = normal write-back, 1 = device-nGnRnE.

use crate::{Entry, Flags, Format, PageSize};

const VALID: u64 = 1;
const TABLE_OR_PAGE: u64 = 1 << 1;
const ATTR_SHIFT: u32 = 2;
const ATTR_DEVICE: u64 = 1;
const AP_SHIFT: u32 = 6;
const AP_UNPRIV: u64 = 1; // AP[1]: accessible from EL0
const AP_RO: u64 = 2; // AP[2]: read-only
const SH_INNER: u64 = 3 << 8;
const AF: u64 = 1 << 10;
/// nG: the leaf is not global. User pages are not global, so they do not survive
/// an address-space switch that invalidates only non-global entries.
const NG: u64 = 1 << 11;
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;

const ADDR_4K: u64 = 0x0000_ffff_ffff_f000;
const ADDR_2M: u64 = 0x0000_ffff_ffe0_0000;
const ADDR_1G: u64 = 0x0000_ffff_c000_0000;

/// AArch64 4-level, 4 KiB granule, 48-bit virtual addresses (TTBR0 and TTBR1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AArch64;

impl Format for AArch64 {
    const NAME: &'static str = "aarch64";
    const VA_BITS: u32 = 48;

    fn va_ok(va: u64) -> bool {
        // T0SZ=T1SZ=16: bits 63:48 are 0 (TTBR0) or 0xFFFF (TTBR1).
        let top = va >> 48;
        top == 0 || top == 0xFFFF
    }

    fn encode_table(next_pa: u64) -> u64 {
        (next_pa & ADDR_4K) | VALID | TABLE_OR_PAGE
    }

    fn encode_leaf(pa: u64, size: PageSize, flags: Flags) -> u64 {
        let addr = pa & addr_mask(size);
        let attr = if flags.device { ATTR_DEVICE } else { 0 };
        let mut ap = 0;
        if flags.user {
            ap |= AP_UNPRIV;
        }
        if !flags.write {
            ap |= AP_RO;
        }
        let sh = if flags.device { 0 } else { SH_INNER };
        let mut e = addr | VALID | (attr << ATTR_SHIFT) | (ap << AP_SHIFT) | sh | AF;
        if flags.user {
            e |= NG;
        }
        if size == PageSize::Size4K {
            e |= TABLE_OR_PAGE;
        }
        // PXN covers EL1 execute; UXN covers EL0. A user-executable page sets PXN so
        // the kernel cannot run it; a kernel-executable page sets UXN so EL0 cannot.
        if !(flags.execute && !flags.user) {
            e |= PXN;
        }
        if !(flags.execute && flags.user) {
            e |= UXN;
        }
        e
    }

    fn decode(pte: u64, level: u32) -> Entry {
        if pte & VALID == 0 {
            return Entry::Empty;
        }
        let is_table_or_page = pte & TABLE_OR_PAGE != 0;
        let is_leaf = match level {
            0 => false,
            1 | 2 => !is_table_or_page,
            3 => is_table_or_page,
            _ => return Entry::Invalid,
        };
        if !is_leaf {
            if level >= 3 || !is_table_or_page {
                return Entry::Invalid;
            }
            return Entry::Table { pa: pte & ADDR_4K };
        }
        let size = match level {
            3 => PageSize::Size4K,
            2 => PageSize::Size2M,
            1 => PageSize::Size1G,
            _ => return Entry::Invalid,
        };
        let pa = pte & addr_mask(size);
        let ap = (pte >> AP_SHIFT) & 3;
        let user = ap & AP_UNPRIV != 0;
        let write = ap & AP_RO == 0;
        let execute = if user { pte & UXN == 0 } else { pte & PXN == 0 };
        let flags = Flags {
            write,
            execute,
            user,
            device: ((pte >> ATTR_SHIFT) & 7) == ATTR_DEVICE,
        };
        Entry::Leaf { pa, size, flags }
    }
}

fn addr_mask(size: PageSize) -> u64 {
    match size {
        PageSize::Size4K => ADDR_4K,
        PageSize::Size2M => ADDR_2M,
        PageSize::Size1G => ADDR_1G,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_4k_kernel_rw_nx_matches_d27_attrs() {
        let flags = Flags {
            write: true,
            execute: false,
            user: false,
            device: false,
        };
        let pte = AArch64::encode_leaf(0x4030_5000, PageSize::Size4K, flags);
        // valid|page|normal|AP=00|inner shareable|AF|PXN|UXN
        let expected = 0x4030_5000 | VALID | TABLE_OR_PAGE | SH_INNER | AF | PXN | UXN;
        assert_eq!(pte, expected);
        assert_eq!(pte & NG, 0, "kernel leaves stay global");
        match AArch64::decode(pte, 3) {
            Entry::Leaf { pa, size, flags: f } => {
                assert_eq!(pa, 0x4030_5000);
                assert_eq!(size, PageSize::Size4K);
                assert_eq!(f, flags);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn known_2m_device_matches_d27_uart_block() {
        let flags = Flags {
            write: true,
            execute: false,
            user: false,
            device: true,
        };
        let pte = AArch64::encode_leaf(0x0900_0000, PageSize::Size2M, flags);
        let expected = 0x0900_0000 | VALID | (ATTR_DEVICE << ATTR_SHIFT) | AF | PXN | UXN;
        assert_eq!(pte, expected);
        assert_eq!(
            pte & TABLE_OR_PAGE,
            0,
            "a 2 MiB leaf is a block, not a table"
        );
        match AArch64::decode(pte, 2) {
            Entry::Leaf { pa, size, flags: f } => {
                assert_eq!(pa, 0x0900_0000);
                assert_eq!(size, PageSize::Size2M);
                assert_eq!(f, flags);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn user_rx_and_table() {
        let flags = Flags {
            write: false,
            execute: true,
            user: true,
            device: false,
        };
        let pte = AArch64::encode_leaf(0x2000, PageSize::Size4K, flags);
        assert_eq!(pte & PXN, PXN, "kernel must not execute a user page");
        assert_eq!(pte & UXN, 0);
        assert_eq!((pte >> AP_SHIFT) & 3, AP_UNPRIV | AP_RO);
        assert_eq!(pte & NG, NG, "a user leaf is not global");
        match AArch64::decode(pte, 3) {
            Entry::Leaf { flags: f, .. } => assert_eq!(f, flags),
            other => panic!("unexpected {other:?}"),
        }

        let t = AArch64::encode_table(0x1000);
        assert_eq!(t, 0x1000 | VALID | TABLE_OR_PAGE);
        assert!(matches!(AArch64::decode(t, 0), Entry::Table { pa: 0x1000 }));
        assert!(matches!(AArch64::decode(0, 3), Entry::Empty));
    }

    #[test]
    fn forty_eight_bit_va() {
        assert!(AArch64::va_ok(0));
        assert!(AArch64::va_ok(0x0000_ffff_ffff_f000));
        assert!(AArch64::va_ok(0xffff_0000_0000_0000));
        assert!(AArch64::va_ok(0xffff_8000_0000_0000));
        assert!(AArch64::va_ok(0xffff_ffff_ffff_f000));
        assert!(!AArch64::va_ok(0x0001_0000_0000_0000));
        assert!(!AArch64::va_ok(0xfffe_ffff_ffff_ffff));
    }
}
