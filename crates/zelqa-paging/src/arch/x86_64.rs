// SPDX-License-Identifier: Apache-2.0
//! x86-64 4-level (48-bit) page tables, 4 KiB / 2 MiB / 1 GiB leaves.

use crate::{Entry, Flags, Format, PageSize};

const P: u64 = 1 << 0;
const RW: u64 = 1 << 1;
const US: u64 = 1 << 2;
const PWT: u64 = 1 << 3;
const PCD: u64 = 1 << 4;
const A: u64 = 1 << 5;
const D: u64 = 1 << 6;
const PS: u64 = 1 << 7; // page-size at PD/PDPT; PAT at a 4 KiB leaf
const NX: u64 = 1 << 63;

const ADDR_4K: u64 = 0x000f_ffff_ffff_f000;
const ADDR_2M: u64 = 0x000f_ffff_ffe0_0000;
const ADDR_1G: u64 = 0x000f_ffff_c000_0000;

/// x86-64 4-level, 48-bit canonical virtual addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X86_64;

impl Format for X86_64 {
    const NAME: &'static str = "x86_64";
    const VA_BITS: u32 = 48;

    fn va_ok(va: u64) -> bool {
        let sign = va as i64 >> 47;
        sign == 0 || sign == -1
    }

    fn encode_table(next_pa: u64) -> u64 {
        (next_pa & ADDR_4K) | P | RW | US | A
    }

    fn encode_leaf(pa: u64, size: PageSize, flags: Flags) -> u64 {
        let addr = pa & addr_mask(size);
        let mut e = addr | P | A;
        if flags.write {
            e |= RW | D;
        }
        if flags.user {
            e |= US;
        }
        if flags.device {
            e |= PWT | PCD;
        }
        if !flags.execute {
            e |= NX;
        }
        if size != PageSize::Size4K {
            e |= PS;
        }
        e
    }

    fn decode(pte: u64, level: u32) -> Entry {
        if pte & P == 0 {
            return Entry::Empty;
        }
        let is_leaf = match level {
            0 => false,
            1 => pte & PS != 0,
            2 => pte & PS != 0,
            3 => true,
            _ => return Entry::Invalid,
        };
        if !is_leaf {
            if level >= 3 {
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
        let flags = Flags {
            write: pte & RW != 0,
            execute: pte & NX == 0,
            user: pte & US != 0,
            device: pte & PCD != 0 || pte & PWT != 0,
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
    fn known_4k_kernel_rw_nx() {
        let flags = Flags {
            write: true,
            execute: false,
            user: false,
            device: false,
        };
        let pte = X86_64::encode_leaf(0x1234_5000, PageSize::Size4K, flags);
        // P|RW|A|D|NX + address
        assert_eq!(pte, 0x1234_5000 | P | RW | A | D | NX);
        match X86_64::decode(pte, 3) {
            Entry::Leaf { pa, size, flags: f } => {
                assert_eq!(pa, 0x1234_5000);
                assert_eq!(size, PageSize::Size4K);
                assert_eq!(f, flags);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn known_2m_device_and_1g_rx() {
        let dev = Flags {
            write: true,
            execute: false,
            user: false,
            device: true,
        };
        let pte = X86_64::encode_leaf(0x8000_0000, PageSize::Size2M, dev);
        assert_eq!(pte, 0x8000_0000 | P | RW | A | D | PWT | PCD | PS | NX);
        match X86_64::decode(pte, 2) {
            Entry::Leaf { pa, size, flags } => {
                assert_eq!(pa, 0x8000_0000);
                assert_eq!(size, PageSize::Size2M);
                assert_eq!(flags, dev);
            }
            other => panic!("unexpected {other:?}"),
        }

        let rx = Flags {
            write: false,
            execute: true,
            user: false,
            device: false,
        };
        let pte = X86_64::encode_leaf(0x4000_0000, PageSize::Size1G, rx);
        assert_eq!(pte, 0x4000_0000 | P | A | PS);
        assert_eq!(pte & NX, 0);
        match X86_64::decode(pte, 1) {
            Entry::Leaf { size, flags, .. } => {
                assert_eq!(size, PageSize::Size1G);
                assert_eq!(flags, rx);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn table_and_empty() {
        let t = X86_64::encode_table(0x2000);
        assert_eq!(t, 0x2000 | P | RW | US | A);
        assert!(matches!(X86_64::decode(t, 0), Entry::Table { pa: 0x2000 }));
        assert!(matches!(X86_64::decode(0, 3), Entry::Empty));
    }

    #[test]
    fn canonical_va() {
        assert!(X86_64::va_ok(0));
        assert!(X86_64::va_ok(0x0000_7fff_ffff_f000));
        assert!(X86_64::va_ok(0xffff_8000_0000_0000));
        assert!(!X86_64::va_ok(0x0000_8000_0000_0000));
        assert!(!X86_64::va_ok(0x0001_0000_0000_0000));
    }
}
