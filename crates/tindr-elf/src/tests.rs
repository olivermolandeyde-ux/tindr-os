// SPDX-License-Identifier: Apache-2.0
//! Host tests for the ELF loader, with a small builder for synthetic files and a mutation fuzzer.

use super::*;
use std::vec;
use std::vec::Vec;

const TEXT_VADDR: u64 = 0x1000;
const DATA_VADDR: u64 = 0x3000;

/// Builds a minimal PIE: text (R+X), data (R+W, with .bss tail) holding the RELA table and the
/// dynamic section, and a PT_DYNAMIC header.
struct Builder {
    machine: u16,
    e_type: u16,
    entry: u64,
    text_flags: u32,
    relocs: Vec<(u64, u64, u64)>, // offset, info, addend
    extra_dyn: Vec<(u64, u64)>,
    bss: u64,
}

impl Builder {
    fn new(m: Machine) -> Self {
        Builder {
            machine: m.code(),
            e_type: 3,
            entry: TEXT_VADDR + 0x10,
            text_flags: pt::FLAG_R | pt::FLAG_X,
            relocs: vec![
                (DATA_VADDR, u64::from(m.relative_reloc()), TEXT_VADDR + 0x20),
                (
                    DATA_VADDR + 8,
                    u64::from(m.relative_reloc()),
                    DATA_VADDR + 0x100,
                ),
                (0, 0, 0), // R_*_NONE is skipped
            ],
            extra_dyn: vec![],
            bss: 0x2000,
        }
    }

    fn build(&self) -> Vec<u8> {
        let phnum = 3u16;
        let text_off = 0x1000usize;
        let data_off = 0x2000usize;
        let mut f = vec![0u8; 0x3000];
        f[0..4].copy_from_slice(b"\x7fELF");
        f[4] = 2;
        f[5] = 1;
        f[6] = 1;
        f[16..18].copy_from_slice(&self.e_type.to_le_bytes());
        f[18..20].copy_from_slice(&self.machine.to_le_bytes());
        f[20..24].copy_from_slice(&1u32.to_le_bytes());
        f[24..32].copy_from_slice(&self.entry.to_le_bytes());
        f[32..40].copy_from_slice(&64u64.to_le_bytes());
        f[52..54].copy_from_slice(&64u16.to_le_bytes());
        f[54..56].copy_from_slice(&56u16.to_le_bytes());
        f[56..58].copy_from_slice(&phnum.to_le_bytes());
        // text: 0x100 bytes of a recognisable pattern
        for i in 0..0x100 {
            f[text_off + i] = i as u8;
        }
        // data: 16 bytes of relocation targets, RELA table at +0x40, dynamic at +0x200
        let rela_off = 0x40;
        for (i, (o, info, a)) in self.relocs.iter().enumerate() {
            let p = data_off + rela_off + i * 24;
            f[p..p + 8].copy_from_slice(&o.to_le_bytes());
            f[p + 8..p + 16].copy_from_slice(&info.to_le_bytes());
            f[p + 16..p + 24].copy_from_slice(&a.to_le_bytes());
        }
        let mut dyns = vec![
            (dt::RELA, DATA_VADDR + rela_off as u64),
            (dt::RELASZ, (self.relocs.len() * 24) as u64),
            (dt::RELAENT, 24),
        ];
        dyns.extend_from_slice(&self.extra_dyn);
        dyns.push((dt::NULL, 0));
        let dyn_off = 0x200;
        for (i, (t, v)) in dyns.iter().enumerate() {
            let p = data_off + dyn_off + i * 16;
            f[p..p + 8].copy_from_slice(&t.to_le_bytes());
            f[p + 8..p + 16].copy_from_slice(&v.to_le_bytes());
        }
        let data_filesz = 0x400u64;
        let phs = [
            (
                pt::LOAD,
                self.text_flags,
                text_off as u64,
                TEXT_VADDR,
                0x100,
                0x100,
            ),
            (
                pt::LOAD,
                pt::FLAG_R | pt::FLAG_W,
                data_off as u64,
                DATA_VADDR,
                data_filesz,
                data_filesz + self.bss,
            ),
            (
                pt::DYNAMIC,
                pt::FLAG_R | pt::FLAG_W,
                (data_off + dyn_off) as u64,
                DATA_VADDR + dyn_off as u64,
                (dyns.len() * 16) as u64,
                (dyns.len() * 16) as u64,
            ),
        ];
        for (i, (k, fl, off, va, fs, ms)) in phs.iter().enumerate() {
            let p = 64 + i * 56;
            f[p..p + 4].copy_from_slice(&k.to_le_bytes());
            f[p + 4..p + 8].copy_from_slice(&fl.to_le_bytes());
            f[p + 8..p + 16].copy_from_slice(&off.to_le_bytes());
            f[p + 16..p + 24].copy_from_slice(&va.to_le_bytes());
            f[p + 24..p + 32].copy_from_slice(&va.to_le_bytes());
            f[p + 32..p + 40].copy_from_slice(&fs.to_le_bytes());
            f[p + 40..p + 48].copy_from_slice(&ms.to_le_bytes());
            f[p + 48..p + 56].copy_from_slice(&0x1000u64.to_le_bytes());
        }
        f
    }
}

fn u64le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

#[test]
fn loads_and_relocates_on_both_machines() {
    for m in [Machine::X86_64, Machine::Aarch64] {
        let file = Builder::new(m).build();
        let elf = Elf::parse(&file, m).unwrap();
        assert_eq!(elf.image_base(), TEXT_VADDR);
        // text 0x1000..0x1100, data 0x3000..0x3400+0x2000 bss -> span 0x1000..0x6000
        assert_eq!(elf.image_size(), 0x5000);
        let mut buf = vec![0xAAu8; 0x5000];
        let base = 0x4780_0000u64;
        let img = elf.load_into(&mut buf, base).unwrap();
        assert_eq!(img.relocations, 2);
        assert_eq!(img.entry, base + 0x10);
        // text copied
        assert_eq!(&buf[0..4], &[0, 1, 2, 3]);
        // gap between segments and the whole .bss are zero (no 0xAA left anywhere)
        assert!(buf[0x100..0x2000].iter().all(|&b| b == 0));
        assert!(buf[0x2400..0x5000].iter().all(|&b| b == 0));
        // relocated pointers: load_base + addend - link base
        assert_eq!(u64le(&buf[0x2000..]), base + 0x20);
        assert_eq!(u64le(&buf[0x2008..]), base + 0x2100);
    }
}

#[test]
fn bias_below_link_address_wraps_correctly() {
    let file = Builder::new(Machine::X86_64).build();
    let elf = Elf::parse(&file, Machine::X86_64).unwrap();
    let mut buf = vec![0u8; 0x5000];
    // Image linked at 0x1000 but loaded at 0 -> negative bias.
    let img = elf.load_into(&mut buf, 0).unwrap();
    assert_eq!(img.entry, 0x10);
    assert_eq!(u64le(&buf[0x2000..]), 0x20);
}

#[test]
fn refuses_what_it_must() {
    let m = Machine::X86_64;
    let ok = Builder::new(m).build();
    assert_eq!(
        Elf::parse(&ok, Machine::Aarch64).unwrap_err(),
        Error::WrongMachine { found: 62 }
    );
    assert_eq!(Elf::parse(&ok[..63], m).unwrap_err(), Error::TooShort);
    let mut b = ok.clone();
    b[0] = 0;
    assert_eq!(Elf::parse(&b, m).unwrap_err(), Error::BadMagic);
    let mut b = ok.clone();
    b[4] = 1;
    assert_eq!(Elf::parse(&b, m).unwrap_err(), Error::Not64Bit);
    let mut b = ok.clone();
    b[5] = 2;
    assert_eq!(Elf::parse(&b, m).unwrap_err(), Error::NotLittleEndian);

    let mut exec = Builder::new(m);
    exec.e_type = 2;
    assert_eq!(
        Elf::parse(&exec.build(), m).unwrap_err(),
        Error::NotPositionIndependent
    );
    let mut wx = Builder::new(m);
    wx.text_flags |= pt::FLAG_W;
    assert_eq!(
        Elf::parse(&wx.build(), m).unwrap_err(),
        Error::WritableAndExecutable
    );
    let mut entry = Builder::new(m);
    entry.entry = DATA_VADDR;
    assert_eq!(
        Elf::parse(&entry.build(), m).unwrap_err(),
        Error::EntryOutsideCode
    );
    let mut huge = Builder::new(m);
    huge.bss = MAX_IMAGE_BYTES;
    assert_eq!(
        Elf::parse(&huge.build(), m).unwrap_err(),
        Error::ImageTooLarge
    );
}

#[test]
fn refuses_bad_relocations() {
    let m = Machine::Aarch64;
    let check = |b: Builder| {
        let f = b.build();
        let elf = Elf::parse(&f, m).unwrap();
        let mut buf = vec![0u8; elf.image_size() as usize];
        elf.load_into(&mut buf, 0x10_0000).unwrap_err()
    };
    let mut b = Builder::new(m);
    b.relocs.push((DATA_VADDR, 257, 0)); // R_AARCH64_ABS64 needs symbols: refused
    assert_eq!(check(b), Error::UnsupportedRelocation { kind: 257 });
    let mut b = Builder::new(m);
    b.relocs.push((0x10_0000, u64::from(m.relative_reloc()), 0));
    assert_eq!(check(b), Error::RelocationOutOfImage);
    let mut b = Builder::new(m);
    b.relocs.push((0x5FFC, u64::from(m.relative_reloc()), 0)); // straddles the end
    assert_eq!(check(b), Error::RelocationOutOfImage);
    let mut b = Builder::new(m);
    b.extra_dyn.push((dt::RELR, DATA_VADDR));
    assert_eq!(check(b), Error::UnsupportedRelType);
    let mut b = Builder::new(m);
    b.extra_dyn.push((dt::RELAENT, 16));
    assert_eq!(check(b), Error::BadRelaEntrySize);

    let f = Builder::new(m).build();
    let elf = Elf::parse(&f, m).unwrap();
    let mut small = vec![0u8; 0x4FFF];
    assert_eq!(
        elf.load_into(&mut small, 0).unwrap_err(),
        Error::BufferTooSmall
    );
    let mut buf = vec![0u8; 0x5000];
    assert_eq!(
        elf.load_into(&mut buf, 0x123).unwrap_err(),
        Error::BufferMisaligned
    );
}

struct XorShift(u64);
impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Mutates valid files (bytes, header fields, truncation) and feeds random data: parsing and
/// loading must never panic, and anything accepted must load within its declared size.
#[test]
fn fuzz_parse_and_load_never_panic() {
    let mut rng = XorShift(0x7151_d2f0_0e1f_0001);
    let seeds = [
        Builder::new(Machine::X86_64).build(),
        Builder::new(Machine::Aarch64).build(),
    ];
    let mut accepted = 0;
    for round in 0..20_000 {
        let machine = if round % 2 == 0 {
            Machine::X86_64
        } else {
            Machine::Aarch64
        };
        let mut f = if round % 10 == 9 {
            let n = (rng.next() % 512) as usize;
            (0..n).map(|_| rng.next() as u8).collect()
        } else {
            seeds[round % 2].clone()
        };
        let flips = 1 + rng.next() % 6;
        for _ in 0..flips {
            if f.is_empty() {
                break;
            }
            // Bias mutations towards the headers and tables where the interesting fields live.
            let region = match rng.next() % 4 {
                0 => 64 + 3 * 56,
                1 => f.len(),
                _ => 0x2000 + 0x300,
            }
            .min(f.len());
            let i = (rng.next() as usize) % region.max(1);
            match rng.next() % 3 {
                0 => f[i] = rng.next() as u8,
                1 => f[i] ^= 1 << (rng.next() % 8),
                _ => f[i] = [0, 0xFF, 0x80, 0x7F][(rng.next() % 4) as usize],
            }
        }
        if rng.next().is_multiple_of(8) {
            let cut = (rng.next() as usize) % (f.len() + 1);
            f.truncate(cut);
        }
        if let Ok(elf) = Elf::parse(&f, machine) {
            let size = elf.image_size() as usize;
            if size > 1 << 20 {
                continue;
            }
            let mut buf = vec![0u8; size];
            if let Ok(img) = elf.load_into(&mut buf, 0x20_0000) {
                accepted += 1;
                assert_eq!(img.size, size as u64);
                assert!(img.entry >= 0x20_0000 && img.entry < 0x20_0000 + img.size);
            }
            let _ = elf.segments().count();
        }
    }
    // The fuzzer must also exercise the accepting paths, not only rejections.
    assert!(
        accepted > 500,
        "only {accepted} mutated files were accepted"
    );
}
