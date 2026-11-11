// SPDX-License-Identifier: Apache-2.0
//! Host tests: a fake physical memory holding hand-built tables.

use super::*;
use std::vec;
use std::vec::Vec;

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
    t[10..16].copy_from_slice(b"TINDR ");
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
    r[9..15].copy_from_slice(b"TINDR ");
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
