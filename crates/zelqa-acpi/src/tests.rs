// SPDX-License-Identifier: Apache-2.0
//! Host tests: a fake physical memory holding hand-built tables.

use super::*;
use crate::aml;
use std::vec;
use std::vec::Vec;
use zelqa_aml::{Namespace, Path, RegionIo};

/// Flat fake memory starting at physical address `BASE`.
#[derive(Debug)]
struct Mem(Vec<u8>);
const BASE: u64 = 0x7000_0000;

impl PhysMem for Mem {
    fn read(&self, addr: u64, len: usize) -> Option<&[u8]> {
        let off = usize::try_from(addr.checked_sub(BASE)?).ok()?;
        self.0.get(off..off.checked_add(len)?)
    }
}

fn fix_checksum(t: &mut [u8], at: usize) {
    t[at] = 0;
    let s = t.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    t[at] = 0u8.wrapping_sub(s);
}

fn table(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut t = vec![0u8; HEADER_LEN];
    t[0..4].copy_from_slice(sig);
    t[8] = 2;
    t[10..16].copy_from_slice(b"ZELQA ");
    t.extend_from_slice(body);
    let len = t.len() as u32;
    t[4..8].copy_from_slice(&len.to_le_bytes());
    fix_checksum(&mut t, 9);
    t
}

fn spcr(kind: u8, space: u8, access: u8, addr: u64) -> Vec<u8> {
    let mut body = vec![0u8; 80 - HEADER_LEN];
    body[0] = kind; // offset 36
    let gas = 40 - HEADER_LEN;
    body[gas] = space;
    body[gas + 1] = 8;
    body[gas + 3] = access;
    body[gas + 4..gas + 12].copy_from_slice(&addr.to_le_bytes());
    table(b"SPCR", &body)
}

/// AML for `Device (COM1) { Name (_HID, EisaId ("PNP0501")) Name (_UID, One)
/// Name (_CRS, ResourceTemplate () { IO (Decode16, port, port, 0, 8) IRQNoFlags () {4} }) }`,
/// preceded by an unrelated device with another _HID.
fn dsdt_aml(port: u16) -> Vec<u8> {
    let mut a = Vec::new();
    // Unrelated device: Name (_HID, EisaId ("PNP0303")) (keyboard) with its own _CRS.
    a.extend_from_slice(&[0x5B, 0x82, 0x20, b'P', b'S', b'2', b'K']);
    a.extend_from_slice(&[0x08, b'_', b'H', b'I', b'D', 0x0C, 0x41, 0xD0, 0x03, 0x03]);
    a.extend_from_slice(&[0x08, b'_', b'C', b'R', b'S', 0x11, 0x0D, 0x0A, 0x0A]);
    a.extend_from_slice(&[0x47, 0x01, 0x60, 0x00, 0x60, 0x00, 0x00, 0x01, 0x79, 0x00]);
    // COM1
    a.extend_from_slice(&[0x5B, 0x82, 0x30, b'C', b'O', b'M', b'1']);
    a.extend_from_slice(&HID_BYTES);
    a.extend_from_slice(&[0x08, b'_', b'U', b'I', b'D', 0x01]);
    let p = port.to_le_bytes();
    let res = [
        0x47, 0x01, p[0], p[1], p[0], p[1], 0x00, 0x08, // IO
        0x22, 0x10, 0x00, // IRQNoFlags {4}
        0x79, 0x00, // End tag
    ];
    a.extend_from_slice(&[0x08, b'_', b'C', b'R', b'S', 0x11]);
    a.push((1 + 2 + res.len()) as u8); // PkgLength (1 byte form) covers itself + size + bytes
    a.extend_from_slice(&[0x0A, res.len() as u8]);
    a.extend_from_slice(&res);
    a
}
const HID_BYTES: [u8; 10] = [0x08, b'_', b'H', b'I', b'D', 0x0C, 0x41, 0xD0, 0x05, 0x01];

/// Lays out RSDP, XSDT and the given tables in fake memory; FACP points at the DSDT if given.
fn build(tables: Vec<Vec<u8>>, dsdt: Option<Vec<u8>>) -> Mem {
    let mut m = vec![0u8; 0x10000];
    let mut next = 0x1000usize;
    let mut place = |m: &mut Vec<u8>, t: &[u8]| -> u64 {
        let at = next;
        m[at..at + t.len()].copy_from_slice(t);
        next = (at + t.len() + 0xF) & !0xF;
        BASE + at as u64
    };
    let mut ptrs = Vec::new();
    let dsdt_addr = dsdt.map(|d| place(&mut m, &d));
    if let Some(d) = dsdt_addr {
        let mut body = vec![0u8; 244 - HEADER_LEN];
        body[40 - HEADER_LEN..44 - HEADER_LEN].copy_from_slice(&(d as u32).to_le_bytes());
        body[140 - HEADER_LEN..148 - HEADER_LEN].copy_from_slice(&d.to_le_bytes());
        ptrs.push(place(&mut m, &table(b"FACP", &body)));
    }
    for t in &tables {
        ptrs.push(place(&mut m, t));
    }
    let xsdt_body: Vec<u8> = ptrs.iter().flat_map(|p| p.to_le_bytes()).collect();
    let xsdt = place(&mut m, &table(b"XSDT", &xsdt_body));
    let mut r = vec![0u8; 36];
    r[0..8].copy_from_slice(b"RSD PTR ");
    r[9..15].copy_from_slice(b"ZELQA ");
    r[15] = 2;
    r[20..24].copy_from_slice(&36u32.to_le_bytes());
    r[24..32].copy_from_slice(&xsdt.to_le_bytes());
    fix_checksum(&mut r[..20], 8);
    fix_checksum(&mut r, 32);
    m[0..36].copy_from_slice(&r);
    Mem(m)
}

#[test]
fn spcr_pl011_wins() {
    let mem = build(
        vec![spcr(3, 0, 3, 0x0900_0000)],
        Some(table(b"DSDT", &dsdt_aml(0x3F8))),
    );
    let acpi = Acpi::new(&mem, BASE).unwrap();
    assert_eq!(acpi.entry_count(), 2);
    assert_eq!(
        acpi.console_uart(),
        Some((Uart::Pl011 { base: 0x0900_0000 }, UartSource::Spcr))
    );
}

#[test]
fn uart_display() {
    use std::format;
    assert_eq!(
        format!("{}", Uart::Ns16550Io { port: 0x3F8 }),
        "16550 at I/O port 0x3f8"
    );
    assert_eq!(
        format!("{}", Uart::Pl011 { base: 0x900_0000 }),
        "PL011 at 0x9000000"
    );
    assert_eq!(UartSource::Spcr.name(), "ACPI SPCR");
}

#[test]
fn spcr_variants() {
    let t = spcr(0, 1, 1, 0x2F8);
    let s = Sdt::from_bytes(&t).unwrap();
    assert_eq!(spcr_uart(&s), Some(Uart::Ns16550Io { port: 0x2F8 }));
    let t = spcr(0x12, 0, 3, 0xFE03_0000);
    assert_eq!(
        spcr_uart(&Sdt::from_bytes(&t).unwrap()),
        Some(Uart::Ns16550Mmio {
            base: 0xFE03_0000,
            reg_shift: 2
        })
    );
    let t = spcr(0x0E, 0, 3, 0x1000);
    assert_eq!(
        spcr_uart(&Sdt::from_bytes(&t).unwrap()),
        Some(Uart::Pl011 { base: 0x1000 })
    );
    // Unknown interface type and zero address are refused.
    assert_eq!(
        spcr_uart(&Sdt::from_bytes(&spcr(0x20, 0, 3, 0x1000)).unwrap()),
        None
    );
    assert_eq!(
        spcr_uart(&Sdt::from_bytes(&spcr(3, 0, 3, 0)).unwrap()),
        None
    );
    // An I/O port above 0xFFFF cannot exist.
    assert_eq!(
        spcr_uart(&Sdt::from_bytes(&spcr(0, 1, 1, 0x1_0000)).unwrap()),
        None
    );
}

#[test]
fn falls_back_to_dsdt_com_port() {
    for port in [0x3F8u16, 0x2E8] {
        let mem = build(
            vec![table(b"APIC", &[0; 8])],
            Some(table(b"DSDT", &dsdt_aml(port))),
        );
        let acpi = Acpi::new(&mem, BASE).unwrap();
        assert_eq!(&acpi.dsdt().unwrap().signature(), b"DSDT");
        assert_eq!(
            acpi.console_uart(),
            Some((Uart::Ns16550Io { port }, UartSource::Dsdt))
        );
    }
    // No SPCR and no COM device: nothing (kernel logs to screen).
    let mem = build(
        vec![],
        Some(table(b"DSDT", &[0x10, 0x05, b'_', b'S', b'B', b'_'])),
    );
    assert_eq!(Acpi::new(&mem, BASE).unwrap().console_uart(), None);
}

#[test]
fn corrupt_tables_are_skipped_or_refused() {
    let mut bad = spcr(3, 0, 3, 0x0900_0000);
    bad[50] ^= 0xFF; // checksum now wrong
    let mem = build(vec![bad], None);
    let acpi = Acpi::new(&mem, BASE).unwrap();
    assert_eq!(acpi.tables().count(), 0);
    assert_eq!(acpi.console_uart(), None);
    let mut mem = build(vec![], None);
    mem.0[8] ^= 1; // RSDP checksum
    assert!(matches!(Acpi::new(&mem, BASE), Err(Error::BadRsdp(_))));
    assert_eq!(Acpi::new(&mem, 0).unwrap_err(), Error::Unreadable);
}

#[test]
fn pkg_length_forms() {
    assert_eq!(aml_scan::pkg_length(&[0x3F]), Some((0x3F, 1)));
    assert_eq!(aml_scan::pkg_length(&[0x4A, 0x12]), Some((0x12A, 2)));
    assert_eq!(
        aml_scan::pkg_length(&[0x81, 0x34, 0x12]),
        Some((0x12341, 3))
    );
    assert_eq!(aml_scan::pkg_length(&[0x81, 0x34]), None);
}

#[test]
fn io_descriptor_rules() {
    // Range (min != max) is not a fixed port.
    assert_eq!(
        aml_scan::first_io_port(&[0x47, 1, 0xF8, 3, 0xF8, 4, 0, 8, 0x79, 0]),
        None
    );
    // Fixed-location IO descriptor.
    assert_eq!(
        aml_scan::first_io_port(&[0x4B, 0xF8, 0x02, 8, 0x79, 0]),
        Some(0x2F8)
    );
    // A large descriptor before the IO one is skipped.
    assert_eq!(
        aml_scan::first_io_port(&[
            0x86, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x47, 1, 0xF8, 3, 0xF8, 3, 0, 8
        ]),
        Some(0x3F8)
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

/// Mutated tables and random AML must never panic.
#[test]
fn fuzz_never_panics() {
    let mut rng = XorShift(0xACD1_5EED_1234_5678);
    let good = build(
        vec![spcr(3, 0, 3, 0x0900_0000)],
        Some(table(b"DSDT", &dsdt_aml(0x3F8))),
    );
    let aml = dsdt_aml(0x3F8);
    for _ in 0..20_000 {
        let mut m = Mem(good.0.clone());
        for _ in 0..1 + rng.next() % 4 {
            let i = (rng.next() as usize) % 0x1400;
            m.0[i] = rng.next() as u8;
        }
        if let Ok(acpi) = Acpi::new(&m, BASE) {
            let _ = acpi.tables().count();
            let _ = acpi.console_uart();
            let _ = acpi.madt();
            let _ = acpi.hpet();
            let _ = acpi.gtdt();
            let _ = acpi.pm_timer();
            let _ = acpi.mcfg();
        }
        let mut a = aml.clone();
        let n = a.len();
        a[(rng.next() as usize) % n] = rng.next() as u8;
        a.truncate((rng.next() as usize) % (n + 1));
        let _ = aml_scan::com_port(&a);
        let junk: Vec<u8> = (0..rng.next() % 64).map(|_| rng.next() as u8).collect();
        let _ = aml_scan::com_port(&junk);
        let _ = aml_scan::first_io_port(&junk);
    }
}

fn le32(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}
fn le64(v: u64) -> [u8; 8] {
    v.to_le_bytes()
}

fn madt_body(apic: u32, flags: u32, entries: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(le32(apic));
    b.extend(le32(flags));
    b.extend(entries);
    b
}

fn entry(typ: u8, payload: &[u8]) -> Vec<u8> {
    let mut e = vec![typ, 2 + payload.len() as u8];
    e.extend(payload);
    e
}

fn x86_madt() -> Vec<u8> {
    let mut ents = Vec::new();
    // Local APIC: ACPI id 0, APIC id 0, enabled.
    ents.extend(entry(0, &[0, 0, 1, 0, 0, 0]));
    // Local APIC: ACPI id 1, APIC id 1, enabled.
    ents.extend(entry(0, &[1, 1, 1, 0, 0, 0]));
    // I/O APIC at 0xFEC00000, GSI 0.
    let mut io = vec![0, 0]; // id 0, reserved
    io.extend(le32(0xFEC0_0000));
    io.extend(le32(0));
    ents.extend(entry(1, &io));
    // Type-5 override to a 64-bit address.
    let mut ov = vec![0, 0];
    ov.extend(le64(0x0000_0000_FEE0_0000));
    ents.extend(entry(5, &ov));
    table(b"APIC", &madt_body(0xFEE0_0000, 1, &ents))
}

fn arm_madt() -> Vec<u8> {
    let mut ents = Vec::new();
    // GICD v3 at 0x0800_0000, id 0, version 3. Payload starts at entry offset 2.
    let mut d = vec![0, 0]; // reserved
    d.extend(le32(0)); // id
    d.extend(le64(0x0800_0000));
    d.extend(le32(0)); // system vector base
    d.extend([3, 0, 0, 0]);
    ents.extend(entry(0x0C, &d));
    // GICR discovery 0x080A_0000 / 0x00F6_0000.
    let mut r = vec![0, 0];
    r.extend(le64(0x080A_0000));
    r.extend(le32(0x00F6_0000));
    ents.extend(entry(0x0E, &r));
    // GICC for CPU 0, enabled, GICC base, GICR, MPIDR 0.
    let mut c = vec![0u8; 80 - 2];
    c[4 - 2..8 - 2].copy_from_slice(&le32(0)); // cpu interface
    c[8 - 2..12 - 2].copy_from_slice(&le32(0)); // uid
    c[12 - 2..16 - 2].copy_from_slice(&le32(1)); // enabled
    c[32 - 2..40 - 2].copy_from_slice(&le64(0x0801_0000));
    c[60 - 2..68 - 2].copy_from_slice(&le64(0x080A_0000));
    c[68 - 2..76 - 2].copy_from_slice(&le64(0));
    ents.extend(entry(0x0B, &c));
    table(b"APIC", &madt_body(0, 0, &ents))
}

fn hpet_table(addr: u64) -> Vec<u8> {
    let mut body = vec![0u8; 56 - HEADER_LEN];
    body[0..4].copy_from_slice(&le32(0x8086_A201)); // block id
    body[40 - HEADER_LEN] = Gas::SYSTEM_MEMORY;
    body[40 - HEADER_LEN + 1] = 64;
    body[40 - HEADER_LEN + 3] = 4; // qword
    body[40 - HEADER_LEN + 4..40 - HEADER_LEN + 12].copy_from_slice(&le64(addr));
    body[52 - HEADER_LEN] = 0;
    body[53 - HEADER_LEN..55 - HEADER_LEN].copy_from_slice(&0x80u16.to_le_bytes());
    table(b"HPET", &body)
}

fn gtdt_table() -> Vec<u8> {
    let mut body = vec![0u8; 104 - HEADER_LEN];
    // CntControlBase = 0 (memory-mapped CNTCTL often unimplemented on virt)
    let put32 = |b: &mut [u8], off: usize, v: u32| {
        b[off - HEADER_LEN..off - HEADER_LEN + 4].copy_from_slice(&le32(v));
    };
    put32(&mut body, 48, 29); // secure EL1
    put32(&mut body, 52, 5); // level + always-on
    put32(&mut body, 56, 30);
    put32(&mut body, 60, 5);
    put32(&mut body, 64, 27);
    put32(&mut body, 68, 5);
    put32(&mut body, 72, 26);
    put32(&mut body, 76, 5);
    put32(&mut body, 96, 20); // virtual EL2, just present
    table(b"GTDT", &body)
}

#[test]
fn madt_x86_entries_and_override() {
    let mem = build(vec![x86_madt()], None);
    let acpi = Acpi::new(&mem, BASE).unwrap();
    let madt = acpi.madt().unwrap();
    assert!(madt.pcat_compat());
    assert_eq!(madt.local_apic(), 0xFEE0_0000);
    let ents: Vec<_> = madt.entries().collect();
    assert_eq!(
        ents[0],
        MadtEntry::LocalApic {
            acpi_id: 0,
            apic_id: 0,
            flags: 1
        }
    );
    assert_eq!(
        ents[2],
        MadtEntry::IoApic {
            id: 0,
            address: 0xFEC0_0000,
            gsi_base: 0
        }
    );
    assert!(matches!(
        ents[3],
        MadtEntry::LocalApicOverride {
            address: 0xFEE0_0000
        }
    ));
    assert!(ents[0].enabled());
}

#[test]
fn madt_gic_v3_entries() {
    let mem = build(vec![arm_madt()], None);
    let madt = Acpi::new(&mem, BASE).unwrap().madt().unwrap();
    let ents: Vec<_> = madt.entries().collect();
    assert_eq!(
        ents[0],
        MadtEntry::Gicd {
            id: 0,
            base: 0x0800_0000,
            version: 3
        }
    );
    assert_eq!(
        ents[1],
        MadtEntry::Gicr {
            base: 0x080A_0000,
            length: 0x00F6_0000
        }
    );
    match ents[2] {
        MadtEntry::Gicc {
            flags,
            base,
            gicr,
            mpidr,
            ..
        } => {
            assert_eq!(flags, 1);
            assert_eq!(base, 0x0801_0000);
            assert_eq!(gicr, 0x080A_0000);
            assert_eq!(mpidr, 0);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn madt_skips_unknown_and_stops_on_bad_length() {
    let mut ents = entry(0, &[0, 0, 1, 0, 0, 0]); // local APIC
    ents.extend(entry(0x7F, &[1, 2, 3, 4])); // unknown, skipped
    ents.extend(entry(0, &[9, 9, 1, 0, 0, 0]));
    ents.extend([0x01, 0x01]); // length 1: stop
    ents.extend(entry(0, &[3, 3, 1, 0, 0, 0])); // must not be reached
    let mem = build(
        vec![table(b"APIC", &madt_body(0xFEE0_0000, 0, &ents))],
        None,
    );
    let madt = Acpi::new(&mem, BASE).unwrap().madt().unwrap();
    let ents: Vec<_> = madt.entries().collect();
    assert_eq!(ents.len(), 2);
    assert_eq!(
        ents[1],
        MadtEntry::LocalApic {
            acpi_id: 9,
            apic_id: 9,
            flags: 1
        }
    );
}

#[test]
fn hpet_and_gtdt_and_pm_timer() {
    let hpet = hpet_table(0xFED0_0000);
    let gtdt = gtdt_table();
    // FADT with a PM timer at I/O 0x608, 32-bit, and an X_ GAS at the same port.
    let mut fadt = vec![0u8; 244];
    fadt[0..4].copy_from_slice(b"FACP");
    fadt[8] = 3;
    fadt[10..16].copy_from_slice(b"ZELQA ");
    fadt[76..80].copy_from_slice(&0x0408u32.to_le_bytes());
    fadt[91] = 4;
    fadt[208] = Gas::SYSTEM_IO;
    fadt[209] = 32;
    fadt[211] = 3;
    fadt[212..220].copy_from_slice(&0x0608u64.to_le_bytes());
    let len = fadt.len() as u32;
    fadt[4..8].copy_from_slice(&len.to_le_bytes());
    // checksum
    fadt[9] = 0;
    let s = fadt.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    fadt[9] = 0u8.wrapping_sub(s);

    let mem = build(vec![hpet, gtdt, fadt], None);
    let acpi = Acpi::new(&mem, BASE).unwrap();
    let h = acpi.hpet().unwrap();
    assert_eq!(h.address.address, 0xFED0_0000);
    assert_eq!(h.address.space, Gas::SYSTEM_MEMORY);
    assert_eq!(h.min_tick, 0x80);
    let g = acpi.gtdt().unwrap();
    assert_eq!(g.non_secure_el1.gsiv, 30);
    assert_eq!(g.virtual_timer.gsiv, 27);
    assert!(g.virtual_timer.level() && g.virtual_timer.always_on());
    assert_eq!(g.virtual_el2.unwrap().gsiv, 20);
    let pm = acpi.pm_timer().unwrap();
    assert_eq!(pm.address.address, 0x0608);
    assert_eq!(pm.address.space, Gas::SYSTEM_IO);
    assert!(pm.bits32);
}

#[test]
fn hpet_rejects_zero_address() {
    assert!(Hpet::parse(&Sdt::from_bytes(&hpet_table(0)).unwrap()).is_err());
}

fn mcfg_table(entries: &[(u64, u16, u8, u8)]) -> Vec<u8> {
    let mut body = vec![0u8; 8];
    for &(base, segment, start, end) in entries {
        body.extend_from_slice(&base.to_le_bytes());
        body.extend_from_slice(&segment.to_le_bytes());
        body.push(start);
        body.push(end);
        body.extend_from_slice(&[0, 0, 0, 0]);
    }
    table(b"MCFG", &body)
}

#[test]
fn mcfg_is_parsed_and_validated() {
    let mem = build(
        vec![mcfg_table(&[
            (0xb000_0000, 0, 0, 0xff),
            (0x40_1000_0000, 1, 0x80, 0x8f),
        ])],
        None,
    );
    let acpi = Acpi::new(&mem, BASE).unwrap();
    let mcfg = acpi.mcfg().unwrap();
    assert_eq!(mcfg.len(), 2);
    assert_eq!(mcfg.find(0, 0).unwrap().base, 0xb000_0000);
    assert_eq!(mcfg.find(1, 0x85).unwrap().start_bus, 0x80);
    assert!(mcfg.find(1, 0x90).is_none());
    // A table with a misaligned ECAM base is rejected.
    let mem = build(vec![mcfg_table(&[(0xb000_0100, 0, 0, 0xff)])], None);
    assert!(Acpi::new(&mem, BASE).unwrap().mcfg().is_none());
    // A table whose body is not a whole number of entries is rejected.
    let mut body = vec![0u8; 8 + 17];
    body[8..16].copy_from_slice(&0xb000_0000u64.to_le_bytes());
    body[18] = 0xff;
    let mem = build(vec![table(b"MCFG", &body)], None);
    assert!(Acpi::new(&mem, BASE).unwrap().mcfg().is_none());
    // No MCFG table at all.
    let mem = build(vec![], None);
    assert!(Acpi::new(&mem, BASE).unwrap().mcfg().is_none());
}

// ---------------------------------------------------------------------------------------
// M17 T2: the AML namespace and device/resource helpers.
// ---------------------------------------------------------------------------------------

struct NoIo;

impl RegionIo for NoIo {
    fn read(&self, _space: u8, _offset: u64) -> Option<u8> {
        None
    }

    fn write(&self, _space: u8, _offset: u64, _value: u8) -> bool {
        false
    }
}

fn ap_enc(value: usize) -> Vec<u8> {
    if value <= 0x3F {
        vec![value as u8]
    } else if value <= 0xFFF {
        vec![0x40 | ((value & 0x0F) as u8), (value >> 4) as u8]
    } else if value <= 0xFFFFF {
        vec![
            0x80 | ((value & 0x0F) as u8),
            ((value >> 4) & 0xFF) as u8,
            ((value >> 12) & 0xFF) as u8,
        ]
    } else {
        vec![
            0xC0 | ((value & 0x0F) as u8),
            ((value >> 4) & 0xFF) as u8,
            ((value >> 12) & 0xFF) as u8,
            ((value >> 20) & 0xFF) as u8,
        ]
    }
}

fn ap_pkglen(body_len: usize) -> Vec<u8> {
    for size in 1..=4usize {
        let enc = ap_enc(body_len + size);
        if enc.len() == size {
            return enc;
        }
    }
    unreachable!("test package too large")
}

fn ap_int(value: u64) -> Vec<u8> {
    if value == 0 {
        vec![0x00]
    } else if value == 1 {
        vec![0x01]
    } else if value <= 0xFF {
        vec![0x0A, value as u8]
    } else if value <= 0xFFFF {
        let mut out = vec![0x0B];
        out.extend_from_slice(&(value as u16).to_le_bytes());
        out
    } else if value <= 0xFFFF_FFFF {
        let mut out = vec![0x0C];
        out.extend_from_slice(&(value as u32).to_le_bytes());
        out
    } else {
        let mut out = vec![0x0E];
        out.extend_from_slice(&value.to_le_bytes());
        out
    }
}

fn ap_name(name: &str) -> Vec<u8> {
    let (root, rest) = match name.strip_prefix('\\') {
        Some(r) => (true, r),
        None => (false, name),
    };
    let parts: Vec<&[u8]> = rest.split('.').map(|p| p.as_bytes()).collect();
    let mut out = Vec::new();
    if root {
        out.push(0x5C);
    }
    match parts.len() {
        1 => {}
        2 => out.push(0x2E),
        n => {
            out.push(0x2F);
            out.push(n as u8);
        }
    }
    for p in parts {
        let mut seg = *b"____";
        seg[..p.len()].copy_from_slice(p);
        out.extend_from_slice(&seg);
    }
    out
}

fn ap_pkg(prefix: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = prefix.to_vec();
    out.extend_from_slice(&ap_pkglen(body.len()));
    out.extend_from_slice(body);
    out
}

fn ap_name_op(name: &str, value: &[u8]) -> Vec<u8> {
    let mut out = vec![0x08];
    out.extend_from_slice(&ap_name(name));
    out.extend_from_slice(value);
    out
}

fn ap_buffer(data: &[u8]) -> Vec<u8> {
    let mut body = ap_int(data.len() as u64);
    body.extend_from_slice(data);
    ap_pkg(&[0x11], &body)
}

fn ap_package(elements: &[Vec<u8>]) -> Vec<u8> {
    let mut body = vec![elements.len() as u8];
    for e in elements {
        body.extend_from_slice(e);
    }
    ap_pkg(&[0x12], &body)
}

fn ap_device(name: &str, body: &[u8]) -> Vec<u8> {
    let mut b = ap_name(name);
    b.extend_from_slice(body);
    ap_pkg(&[0x5B, 0x82], &b)
}

fn ap_scope(name: &str, body: &[u8]) -> Vec<u8> {
    let mut b = ap_name(name);
    b.extend_from_slice(body);
    ap_pkg(&[0x10], &b)
}

/// DSDT and SSDT exercising `_STA`, `_HID`, `_CRS` and a `_PRT` whose link device is
/// declared later in the namespace.
fn aml_pair() -> (Vec<u8>, Vec<u8>) {
    let io_crs = ap_buffer(&[0x47, 0x01, 0x00, 0x0C, 0x00, 0x0C, 0x00, 0x08, 0x79, 0x00]);

    let mut pci0 = ap_name_op("_HID", &ap_int(0x080A_D041));
    pci0.extend_from_slice(&ap_name_op("_CRS", &io_crs));
    // Method (_STA) { Return (0x0F) }
    let mut sta = vec![0x14];
    let mut st = ap_name("_STA");
    st.extend_from_slice(&[0x00, 0xA4]);
    st.extend_from_slice(&ap_int(0x0F));
    sta.extend_from_slice(&ap_pkglen(st.len()));
    sta.extend_from_slice(&st);
    pci0.extend_from_slice(&sta);
    // _PRT = Package { Package { 0xFFFF, 0, GSI0, 0 } }, where GSI0 comes later.
    let entry = ap_package(&[ap_int(0xFFFF), ap_int(0), ap_name("GSI0"), ap_int(0)]);
    let prt = ap_package(&[entry]);
    pci0.extend_from_slice(&ap_name_op("_PRT", &prt));

    let mut gsi0 = ap_name_op("_HID", &ap_int(0x080D_D041));
    let irq = ap_buffer(&[
        0x89, 0x06, 0x00, 0x01, 0x01, 0x23, 0x00, 0x00, 0x00, 0x79, 0x00,
    ]);
    gsi0.extend_from_slice(&ap_name_op("_CRS", &irq));

    // COM1 without _STA: absent _STA means present.
    let mut com1 = ap_name_op("_HID", &ap_int(0x0105_D041));
    com1.extend_from_slice(&ap_name_op("_CRS", &io_crs));

    // A disabled keyboard (PNP0303) with _STA = 0.
    let mut kbd = ap_name_op("_HID", &ap_int(0x0303_D041));
    kbd.extend_from_slice(&ap_name_op("_STA", &ap_int(0)));

    let mut sb = Vec::new();
    sb.extend_from_slice(&ap_device("PCI0", &pci0));
    sb.extend_from_slice(&ap_device("GSI0", &gsi0));
    sb.extend_from_slice(&ap_device("COM1", &com1));
    sb.extend_from_slice(&ap_device("KBD0", &kbd));
    let dsdt = ap_scope("\\_SB", &sb);

    // SSDT adds a CPU device with a string _HID.
    let mut cpu = ap_name_op("_HID", &{
        let mut v = vec![0x0D];
        v.extend_from_slice(b"ACPI0007");
        v.push(0x00);
        v
    });
    cpu.extend_from_slice(&ap_name_op("_UID", &ap_int(1)));
    let ssdt = ap_scope("\\_SB", &ap_device("CPU0", &cpu));
    (dsdt, ssdt)
}

#[test]
fn namespace_loads_devices_and_resources() {
    let (dsdt_aml, ssdt_aml) = aml_pair();
    let mem = build(
        vec![table(b"SSDT", &ssdt_aml)],
        Some(table(b"DSDT", &dsdt_aml)),
    );
    let acpi = Acpi::new(&mem, BASE).unwrap();
    let mut ns = Namespace::new();
    assert_eq!(
        aml::load_namespace(&acpi, &mut ns, &zelqa_aml::NoIo).unwrap(),
        2
    );

    let pci0 = Path::parse("\\_SB.PCI0").unwrap();
    let gsi0 = Path::parse("\\_SB.GSI0").unwrap();
    let com1 = Path::parse("\\_SB.COM1").unwrap();
    let kbd0 = Path::parse("\\_SB.KBD0").unwrap();
    let cpu0 = Path::parse("\\_SB.CPU0").unwrap();
    assert!(aml::device_present(&ns, &pci0, &NoIo).unwrap());
    assert!(aml::device_present(&ns, &com1, &NoIo).unwrap());
    assert!(!aml::device_present(&ns, &kbd0, &NoIo).unwrap());
    assert!(aml::device_present(&ns, &cpu0, &NoIo).unwrap());

    assert_eq!(
        aml::device_hardware_id(&ns, &pci0, &NoIo)
            .unwrap()
            .as_deref(),
        Some(&b"PNP0A08"[..])
    );
    assert_eq!(
        aml::device_hardware_id(&ns, &com1, &NoIo)
            .unwrap()
            .as_deref(),
        Some(&b"PNP0501"[..])
    );
    assert_eq!(
        aml::device_hardware_id(&ns, &cpu0, &NoIo)
            .unwrap()
            .as_deref(),
        Some(&b"ACPI0007"[..])
    );
    assert_eq!(
        aml::device_hardware_id(&ns, &kbd0, &NoIo)
            .unwrap()
            .as_deref(),
        Some(&b"PNP0303"[..])
    );

    let res = aml::device_resources(&ns, &com1, &NoIo).unwrap().unwrap();
    assert_eq!(aml::first_io_port(&res), Some(0x0C00));
    let res = aml::device_resources(&ns, &pci0, &NoIo).unwrap().unwrap();
    assert_eq!(aml::first_io_port(&res), Some(0x0C00));
    assert!(aml::has_resources(&ns, &pci0));
    assert!(aml::has_status(&ns, &kbd0));
    assert!(!aml::has_status(&ns, &com1));

    // The _PRT names GSI0 before it exists; the reference resolves after load.
    assert_eq!(aml::prt_first_gsi(&ns, &pci0, &NoIo).unwrap(), Some(0x23));
    assert_eq!(aml::prt_first_gsi(&ns, &gsi0, &NoIo).unwrap(), None);
    // The entry is for slot 0, pin INTA, and nothing else.
    assert_eq!(aml::prt_gsi(&ns, &pci0, &NoIo, 0, 0).unwrap(), Some(0x23));
    assert_eq!(aml::prt_gsi(&ns, &pci0, &NoIo, 0, 1).unwrap(), None);
    assert_eq!(aml::prt_gsi(&ns, &pci0, &NoIo, 6, 0).unwrap(), None);
    let res = aml::device_resources(&ns, &gsi0, &NoIo).unwrap().unwrap();
    assert_eq!(aml::first_interrupt(&res), Some(0x23));
    assert_eq!(aml::first_memory(&res), None);

    // Resource descriptor decoders.
    let fixed_mem = [
        0x86, 0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0x00, 0x10, 0x00, 0x00, 0x79, 0x00,
    ];
    assert_eq!(aml::first_memory(&fixed_mem), Some((0x0900_0000, 0x1000)));
    assert_eq!(aml::first_memory(&[0x79, 0x00]), None);
    assert_eq!(aml::first_interrupt(&[0x22, 0x00, 0x00, 0x79, 0x00]), None);
    assert_eq!(aml::first_interrupt(&[0x79, 0x00]), None);
    assert_eq!(aml::hardware_id(&zelqa_aml::Value::Integer(0)), None);
    assert_eq!(aml::device_id_text(b"PNP0A08"), "PNP0A08");
}

#[test]
fn finds_a_pl011_that_only_the_dsdt_describes() {
    let mut body = b"\x5b\x82\x2a\x55ART0\x08_HID\x0dARMH0011\x00\x08_CRS\x11\x11\x0a\x0e".to_vec();
    body.extend_from_slice(&[
        0x86, 9, 0, 1, 0x00, 0xf0, 0xdd, 0xff, 0x00, 0x10, 0, 0, 0x79, 0,
    ]);
    let mem = build(vec![], Some(table(b"DSDT", &body)));
    assert_eq!(
        Acpi::new(&mem, BASE).unwrap().console_uart(),
        Some((Uart::Pl011 { base: 0xffdd_f000 }, UartSource::Dsdt))
    );
    for end in 0..body.len() {
        let _ = aml_scan::pl011(&body[..end]);
    }
}
