// SPDX-License-Identifier: Apache-2.0
//! Host tests: hand-built AML, a fake address space for Operation Regions, limit tests and
//! a mutation fuzz over both loading and evaluation.

use super::*;
use std::cell::RefCell;
use std::format;
use std::string::{String, ToString};
use std::vec;
use std::vec::Vec;

// ---------------------------------------------------------------------------------------
// A small AML assembler, so the tests read like the ASL they encode.
// ---------------------------------------------------------------------------------------

/// Encodes a raw PkgLength value (ACPI 6.5, 20.2.4). The value counts its own bytes when
/// used as a package length.
fn encode_pkg_value(value: usize) -> Vec<u8> {
    if value < 0x40 {
        return vec![value as u8];
    }
    for follow in 1..=3usize {
        let limit = 1usize << (4 + 8 * follow);
        if value < limit {
            let mut out = vec![((follow as u8) << 6) | ((value & 0x0F) as u8)];
            let mut rest = value >> 4;
            for _ in 0..follow {
                out.push((rest & 0xFF) as u8);
                rest >>= 8;
            }
            return out;
        }
    }
    unreachable!("test package too large");
}

/// PkgLength bytes for a package whose body is `body_len` bytes.
fn pkglen(body_len: usize) -> Vec<u8> {
    for size in 1..=4usize {
        let enc = encode_pkg_value(body_len + size);
        if enc.len() == size {
            return enc;
        }
    }
    unreachable!("test package too large");
}

fn seg_bytes(s: &str) -> [u8; 4] {
    let b = s.as_bytes();
    assert!((1..=4).contains(&b.len()), "bad test name segment {s}");
    let mut out = *b"____";
    out[..b.len()].copy_from_slice(b);
    out
}

fn name_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = s;
    if let Some(r) = rest.strip_prefix('\\') {
        out.push(0x5C);
        rest = r;
    } else {
        while let Some(r) = rest.strip_prefix('^') {
            out.push(0x5E);
            rest = r;
        }
    }
    if rest.is_empty() {
        out.push(0x00);
        return out;
    }
    let parts: Vec<&str> = rest.split('.').collect();
    match parts.len() {
        1 => {}
        2 => out.push(0x2E),
        n => {
            out.push(0x2F);
            out.push(n as u8);
        }
    }
    for p in parts {
        out.extend_from_slice(&seg_bytes(p));
    }
    out
}

fn int_bytes(v: u64) -> Vec<u8> {
    if v == 0 {
        vec![0x00]
    } else if v == 1 {
        vec![0x01]
    } else if v == u64::MAX {
        vec![0xFF]
    } else if v <= 0xFF {
        vec![0x0A, v as u8]
    } else if v <= 0xFFFF {
        let mut out = vec![0x0B];
        out.extend_from_slice(&(v as u16).to_le_bytes());
        out
    } else if v <= 0xFFFF_FFFF {
        let mut out = vec![0x0C];
        out.extend_from_slice(&(v as u32).to_le_bytes());
        out
    } else {
        let mut out = vec![0x0E];
        out.extend_from_slice(&v.to_le_bytes());
        out
    }
}

#[derive(Default)]
struct Builder(Vec<u8>);

impl Builder {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn op(&mut self, b: u8) -> &mut Self {
        self.0.push(b);
        self
    }

    fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }

    fn name(&mut self, s: &str) -> &mut Self {
        self.raw(&name_bytes(s))
    }

    fn int(&mut self, v: u64) -> &mut Self {
        self.raw(&int_bytes(v))
    }

    fn string(&mut self, s: &str) -> &mut Self {
        self.op(0x0D).raw(s.as_bytes()).op(0x00)
    }

    fn local(&mut self, i: u8) -> &mut Self {
        self.op(0x60 + i)
    }

    fn arg(&mut self, i: u8) -> &mut Self {
        self.op(0x68 + i)
    }

    fn package_op(&mut self, prefix: &[u8], body: &[u8]) -> &mut Self {
        self.raw(prefix).raw(&pkglen(body.len())).raw(body)
    }

    fn buffer(&mut self, size: u64, data: &[u8]) -> &mut Self {
        let mut body = int_bytes(size);
        body.extend_from_slice(data);
        self.package_op(&[0x11], &body)
    }

    fn package(&mut self, count: u8, elems: &[Vec<u8>]) -> &mut Self {
        let mut body = vec![count];
        for e in elems {
            body.extend_from_slice(e);
        }
        self.package_op(&[0x12], &body)
    }

    fn scope(&mut self, name: &str, f: impl FnOnce(&mut Builder)) -> &mut Self {
        let mut body = name_bytes(name);
        let mut inner = Builder::new();
        f(&mut inner);
        body.extend_from_slice(&inner.0);
        self.package_op(&[0x10], &body)
    }

    fn device(&mut self, name: &str, f: impl FnOnce(&mut Builder)) -> &mut Self {
        let mut body = name_bytes(name);
        let mut inner = Builder::new();
        f(&mut inner);
        body.extend_from_slice(&inner.0);
        self.package_op(&[0x5B, 0x82], &body)
    }

    fn method(&mut self, name: &str, argc: u8, f: impl FnOnce(&mut Builder)) -> &mut Self {
        let mut body = name_bytes(name);
        body.push(argc);
        let mut inner = Builder::new();
        f(&mut inner);
        body.extend_from_slice(&inner.0);
        self.package_op(&[0x14], &body)
    }

    fn name_op(&mut self, name: &str, value: &[u8]) -> &mut Self {
        self.op(0x08).name(name).raw(value)
    }

    fn alias(&mut self, source: &str, alias: &str) -> &mut Self {
        self.op(0x06).name(source).name(alias)
    }

    fn return_(&mut self, expr: &[u8]) -> &mut Self {
        self.op(0xA4).raw(expr)
    }

    fn ret_int(&mut self, v: u64) -> &mut Self {
        self.op(0xA4).int(v)
    }

    fn if_(&mut self, cond: &[u8], f: impl FnOnce(&mut Builder)) -> &mut Self {
        let mut body = cond.to_vec();
        let mut inner = Builder::new();
        f(&mut inner);
        body.extend_from_slice(&inner.0);
        self.package_op(&[0xA0], &body)
    }

    fn else_(&mut self, f: impl FnOnce(&mut Builder)) -> &mut Self {
        let mut inner = Builder::new();
        f(&mut inner);
        self.package_op(&[0xA1], &inner.0)
    }

    fn while_(&mut self, cond: &[u8], f: impl FnOnce(&mut Builder)) -> &mut Self {
        let mut body = cond.to_vec();
        let mut inner = Builder::new();
        f(&mut inner);
        body.extend_from_slice(&inner.0);
        self.package_op(&[0xA2], &body)
    }

    /// A binary operator with a Null target: `op (a, b, NullName)`.
    fn op2(&mut self, opcode: u8, a: u64, b: u64) -> &mut Self {
        self.op(opcode).int(a).int(b).op(0x00)
    }

    fn done(self) -> Vec<u8> {
        self.0
    }
}

/// `op (a, b)` bytes for a comparison or logical operator.
fn cmp(op: u8, a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut v = vec![op];
    v.extend_from_slice(a);
    v.extend_from_slice(b);
    v
}

fn one() -> Vec<u8> {
    vec![0x01]
}

fn method_with(name: &str, argc: u8, f: impl FnOnce(&mut Builder)) -> Vec<u8> {
    let mut b = Builder::new();
    b.method(name, argc, f);
    b.done()
}

fn load_one(aml: &[u8]) -> Namespace {
    let mut ns = Namespace::new();
    ns.load(aml).unwrap();
    ns
}

// ---------------------------------------------------------------------------------------
// Fake Operation Region memory.
// ---------------------------------------------------------------------------------------

struct MemIo {
    space: u8,
    bytes: RefCell<Vec<u8>>,
}

impl MemIo {
    fn new(space: u8, size: usize) -> Self {
        Self {
            space,
            bytes: RefCell::new(vec![0u8; size]),
        }
    }
}

impl RegionIo for MemIo {
    fn read(&self, space: u8, offset: u64) -> Option<u8> {
        if space != self.space {
            return None;
        }
        let i = usize::try_from(offset).ok()?;
        self.bytes.borrow().get(i).copied()
    }

    fn write(&self, space: u8, offset: u64, value: u8) -> bool {
        if space != self.space {
            return false;
        }
        let Ok(i) = usize::try_from(offset) else {
            return false;
        };
        if let Some(b) = self.bytes.borrow_mut().get_mut(i) {
            *b = value;
            true
        } else {
            false
        }
    }
}

// ---------------------------------------------------------------------------------------
// Byte code and paths.
// ---------------------------------------------------------------------------------------

#[test]
fn codec_decodes_package_lengths_and_names() {
    // One-byte PkgLength: 0x20 includes itself, so the body is 31 bytes.
    let mut data = vec![0u8; 0x20];
    data[0] = 0x20;
    let mut cur = Cursor::new(&data);
    let pkg = cur.package().unwrap();
    assert_eq!(pkg.rest().len(), 31);
    assert!(cur.is_empty());

    // Two-byte PkgLength: 0x123 = 291.
    let enc = encode_pkg_value(0x123);
    assert_eq!(enc, vec![0x43, 0x12]);
    let mut cur = Cursor::new(&enc);
    assert_eq!(cur.pkglength().unwrap(), 0x123);

    // 4-byte PkgLength: 0x0FFF_FFFF.
    let enc = encode_pkg_value(0x0FFF_FFFF);
    assert_eq!(enc.len(), 4);
    let mut cur = Cursor::new(&enc);
    assert_eq!(cur.pkglength().unwrap(), 0x0FFF_FFFF);

    // A package shorter than its own length bytes, or past the slice, is rejected.
    assert_eq!(
        Cursor::new(&[0x40, 0x00]).package().err(),
        Some(Error::BadPkgLength)
    );
    assert_eq!(
        Cursor::new(&[0x20, 0x00]).package().err(),
        Some(Error::Truncated)
    );
    assert_eq!(
        Cursor::new(&[0x40]).pkglength().err(),
        Some(Error::Truncated)
    );

    // Name strings.
    let bytes = name_bytes("\\_SB.PCI0");
    let mut cur = Cursor::new(&bytes);
    let name = cur.name_string().unwrap();
    assert!(name.root);
    let path = name.resolve_decl(&Path::root()).unwrap();
    assert_eq!(path.to_string(), "\\_SB.PCI0");
    assert_eq!(
        path.segs()
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .collect::<Vec<_>>(),
        vec![b"_SB_".to_vec(), b"PCI0".to_vec()]
    );

    let up = name_bytes("^^PCI0");
    let mut cur = Cursor::new(&up);
    let name = cur.name_string().unwrap();
    assert_eq!(name.parents, 2);
    let scope = Path::parse("\\_SB.PCI0.LPCB").unwrap();
    assert_eq!(name.resolve_decl(&scope).unwrap().to_string(), "\\_SB.PCI0");
    assert_eq!(
        name.resolve_decl(&Path::parse("\\_SB").unwrap()),
        Err(Error::BadName)
    );

    // A bad segment and an empty multi-name are rejected.
    assert_eq!(
        Cursor::new(b"abc0").name_string().err(),
        Some(Error::BadName)
    );
    assert_eq!(
        Cursor::new(&[0x2F, 0x00]).name_string().err(),
        Some(Error::BadName)
    );

    // Path strings and EISA ids.
    assert_eq!(Path::parse("\\").unwrap().to_string(), "\\");
    assert_eq!(Path::parse("PCI0._HID").unwrap().to_string(), "\\PCI0._HID");
    assert!(Path::parse("PCI0.._HID").is_none());
    assert!(Path::parse("").is_none());
    assert!(Path::parse("^PCI0").is_none());
    assert_eq!(eisa_id(0x080A_D041), *b"PNP0A08");
    assert_eq!(eisa_id(0x0105_D041), *b"PNP0501");
    assert_eq!(eisa_id(0x0303_D041), *b"PNP0303");
}

// ---------------------------------------------------------------------------------------
// Loading and namespace queries.
// ---------------------------------------------------------------------------------------

fn sample_dsdt() -> Vec<u8> {
    let mut b = Builder::new();
    b.scope("\\_SB", |b| {
        b.device("PCI0", |b| {
            b.name_op("_HID", &int_bytes(0x080A_D041)); // EisaId ("PNP0A08")
            b.name_op("_UID", &int_bytes(0));
            b.method("_STA", 0, |b| {
                b.ret_int(0x0F);
            });
            b.device("LPCB", |b| {
                b.name_op("_ADR", &int_bytes(0));
                b.device("COM1", |b| {
                    b.name_op("_HID", &int_bytes(0x0501_D041));
                });
            });
        });
    });
    b.alias("\\_SB.PCI0._HID", "\\HID0");
    b.done()
}

#[test]
fn loads_devices_names_methods_and_aliases() {
    let ns = load_one(&sample_dsdt());
    let devices: Vec<String> = ns.devices().iter().map(|p| p.to_string()).collect();
    assert_eq!(
        devices,
        ["\\_SB.PCI0", "\\_SB.PCI0.LPCB", "\\_SB.PCI0.LPCB.COM1"]
    );
    let pci0 = Path::parse("\\_SB.PCI0").unwrap();
    assert_eq!(ns.lookup(&pci0), Some(&Object::Device));
    assert_eq!(
        ns.lookup(&Path::parse("\\_SB.PCI0._HID").unwrap()),
        Some(&Object::Name(Value::Integer(0x080A_D041)))
    );
    assert_eq!(
        ns.evaluate_path("\\_SB.PCI0._UID", &NoIo).unwrap(),
        Value::Integer(0)
    );
    assert_eq!(
        ns.evaluate_path("\\_SB.PCI0._STA", &NoIo).unwrap(),
        Value::Integer(0x0F)
    );
    // The alias resolves to the same value as its source.
    assert_eq!(
        ns.evaluate_path("\\HID0", &NoIo).unwrap(),
        Value::Integer(0x080A_D041)
    );
    assert_eq!(
        ns.lookup(&Path::parse("\\HID0").unwrap()),
        Some(&Object::Alias(Path::parse("\\_SB.PCI0._HID").unwrap()))
    );
    let children: Vec<String> = ns.children(&pci0).iter().map(|p| p.to_string()).collect();
    assert_eq!(
        children,
        [
            "\\_SB.PCI0.LPCB",
            "\\_SB.PCI0._HID",
            "\\_SB.PCI0._STA",
            "\\_SB.PCI0._UID"
        ]
    );
    // A forward Scope reference creates an implicit scope.
    let mut b = Builder::new();
    b.scope("\\_SB.PCI0", |b| {
        b.name_op("FNDD", &one());
    });
    let aml = b.done();
    let ns = load_one(&aml);
    assert_eq!(
        ns.evaluate_path("\\_SB.PCI0.FNDD", &NoIo).unwrap(),
        Value::Integer(1)
    );
    assert!(ns.lookup(&Path::parse("\\_SB").unwrap()).is_some());
    assert!(ns.lookup(&pci0).is_some());
    assert_eq!(ns.devices(), Vec::<Path>::new());

    // External, Mutex, Event, Processor, PowerResource and ThermalZone are recorded.
    let mut b = Builder::new();
    b.op(0x15).name("\\EXT0").op(0x06).op(0x00); // External
    b.op(0x5B).op(0x01).name("MUT0").op(0x01); // Mutex, sync level 1
    b.op(0x5B).op(0x02).name("EVT0"); // Event
    let mut proc_body = name_bytes("\\CPU0");
    proc_body.extend_from_slice(&[0x00, 0x10, 0x00, 0x00, 0x00, 0x06]);
    b.package_op(&[0x5B, 0x83], &proc_body);
    b.package_op(&[0x5B, 0x85], &name_bytes("\\TZ00"));
    let mut pw = name_bytes("\\PWR0");
    pw.extend_from_slice(&[0x00, 0x00, 0x00]);
    b.package_op(&[0x5B, 0x84], &pw);
    let mut ns = Namespace::new();
    ns.load(&b.done()).unwrap();
    assert_eq!(
        ns.lookup(&Path::parse("\\MUT0").unwrap()),
        Some(&Object::Mutex { sync_level: 1 })
    );
    assert_eq!(
        ns.lookup(&Path::parse("\\EVT0").unwrap()),
        Some(&Object::Event)
    );
    assert_eq!(
        ns.lookup(&Path::parse("\\CPU0").unwrap()),
        Some(&Object::Processor { id: 0 })
    );
    assert_eq!(
        ns.lookup(&Path::parse("\\TZ00").unwrap()),
        Some(&Object::ThermalZone)
    );
    assert_eq!(
        ns.lookup(&Path::parse("\\PWR0").unwrap()),
        Some(&Object::PowerResource { level: 0, order: 0 })
    );
    assert_eq!(ns.object_count(), 6);
}

// ---------------------------------------------------------------------------------------
// Method evaluation: arithmetic, logic, control flow and calls.
// ---------------------------------------------------------------------------------------

#[test]
fn evaluates_arithmetic_bitwise_and_bcd() {
    let mut b = Builder::new();
    // Return (op (a, b, NullName)).
    let cases: &[(&str, u8, u64, u64)] = &[
        ("ADD", 0x72, 2, 3),
        ("SUB", 0x74, 2, 3),
        ("MUL", 0x77, 6, 7),
        ("SHL", 0x79, 1, 4),
        ("SHR", 0x7A, 0x80, 3),
        ("AND", 0x7B, 0x0F, 0x3C),
        ("NAND", 0x7C, 0x0F, 0xFF),
        ("OR", 0x7D, 0x30, 0x0F),
        ("NOR", 0x7E, 0x30, 0x0F),
        ("XOR", 0x7F, 0x0F, 0x3C),
        ("MOD", 0x85, 20, 3),
    ];
    for (name, op, a, c) in cases {
        b.method(name, 0, |b| {
            b.op(0xA4).op2(*op, *a, *c);
        });
    }
    b.method("NOT", 0, |b| {
        b.op(0xA4).op(0x80).int(0).op(0x00);
    });
    b.method("FSL", 0, |b| {
        b.op(0xA4).op(0x81).int(8).op(0x00);
    });
    b.method("FSR", 0, |b| {
        b.op(0xA4).op(0x82).int(8).op(0x00);
    });
    b.method("FSL0", 0, |b| {
        b.op(0xA4).op(0x81).int(0).op(0x00);
    });
    b.method("DIV", 0, |b| {
        // Divide (20, 3, Local1, Local2); Remainder = 2, Quotient = 6.
        b.op(0x78).int(20).int(3).local(1).local(2);
        // Return (Add (Multiply (Local2, 0x100, NullName), Local1, NullName)) = 0x602.
        let mut mul = vec![0x77, 0x62];
        mul.extend(int_bytes(0x100));
        mul.push(0x00);
        let mut add = vec![0x72];
        add.extend(mul);
        add.push(0x61);
        add.push(0x00);
        b.return_(&add);
    });
    b.method("BCD", 0, |b| {
        // ToBCD (19, Local0) = 0x19; FromBCD (0x19, Local1) = 19 (0x13).
        b.op(0x5B).op(0x29).int(19).local(0);
        b.op(0x5B).op(0x28).int(0x19).local(1);
        // Return (Add (ShiftLeft (Local0, 8, NullName), Local1, NullName)) = 0x1913.
        let mut shl = vec![0x79, 0x60];
        shl.extend(int_bytes(8));
        shl.push(0x00);
        let mut ret = vec![0x72];
        ret.extend(shl);
        ret.push(0x61);
        ret.push(0x00);
        b.return_(&ret);
    });
    let ns = load_one(&b.done());
    let expected: &[(&str, u64)] = &[
        ("ADD", 5),
        ("SUB", u64::MAX),
        ("MUL", 42),
        ("SHL", 16),
        ("SHR", 16),
        ("AND", 0x0C),
        ("NAND", !0x0F),
        ("OR", 0x3F),
        ("NOR", !0x3F),
        ("XOR", 0x33),
        ("MOD", 2),
        ("NOT", u64::MAX),
        ("FSL", 4),
        ("FSR", 4),
        ("FSL0", 0),
        ("DIV", 0x602),
        ("BCD", 0x1913),
    ];
    for (name, value) in expected {
        let got = ns
            .evaluate(&Path::parse(&format!("\\{name}")).unwrap(), &NoIo)
            .unwrap();
        assert_eq!(got, Value::Integer(*value), "{name}");
    }
}

#[test]
fn evaluates_calls_locals_and_control_flow() {
    let mut b = Builder::new();
    b.method("SUM", 2, |b| {
        b.op(0x72).arg(0).arg(1).local(0);
        b.op(0xA4).local(0);
    });
    b.method("CALL", 0, |b| {
        // Return (SUM (0x10, 0x22))
        b.op(0xA4).name("SUM").int(0x10).int(0x22);
    });
    b.method("LOOP", 0, |b| {
        b.name_op("I", &int_bytes(0));
        b.name_op("S", &int_bytes(0));
        let cond = cmp(0x95, &name_bytes("I"), &int_bytes(10)); // LLess
        b.while_(&cond, |b| {
            b.op(0x75).name("I"); // Increment (I)
            let eq3 = cmp(0x93, &name_bytes("I"), &int_bytes(3));
            b.if_(&eq3, |b| {
                b.op(0x9F); // Continue
            });
            let eq6 = cmp(0x93, &name_bytes("I"), &int_bytes(6));
            b.if_(&eq6, |b| {
                b.op(0xA5); // Break
            });
            b.op(0x72).name("S").name("I").name("S"); // Add (S, I, S)
        });
        b.op(0xA4).name("S");
    });
    b.method("COND", 1, |b| {
        let eq = cmp(0x93, &[0x68], &int_bytes(0x0A));
        b.if_(&eq, |b| {
            b.op(0xA4).string("ten");
        });
        b.else_(|b| {
            b.op(0xA4).string("other");
        });
    });
    b.method("CMP", 0, |b| {
        // Return (LGreaterEqual (5, 5)) = LNot (LLess (5, 5)).
        let mut e = vec![0x92];
        e.extend(cmp(0x95, &int_bytes(5), &int_bytes(5)));
        b.return_(&e);
    });
    b.method("NEQ", 0, |b| {
        // Return (LNotEqual (5, 6)) = LNot (LEqual (5, 6)).
        let mut e = vec![0x92];
        e.extend(cmp(0x93, &int_bytes(5), &int_bytes(6)));
        b.return_(&e);
    });
    let ns = load_one(&b.done());

    assert_eq!(
        ns.evaluate_path("\\CALL", &NoIo).unwrap(),
        Value::Integer(0x32)
    );
    assert_eq!(
        ns.evaluate_with(
            &Path::parse("\\SUM").unwrap(),
            &[Value::Integer(5), Value::Integer(7)],
            &NoIo,
            &Limits::default()
        )
        .unwrap(),
        Value::Integer(12)
    );
    assert_eq!(
        ns.evaluate_path("\\LOOP", &NoIo).unwrap(),
        Value::Integer(12)
    );
    assert_eq!(
        ns.evaluate_with(
            &Path::parse("\\COND").unwrap(),
            &[Value::Integer(10)],
            &NoIo,
            &Limits::default()
        )
        .unwrap(),
        Value::String(b"ten".to_vec())
    );
    assert_eq!(
        ns.evaluate_with(
            &Path::parse("\\COND").unwrap(),
            &[Value::Integer(9)],
            &NoIo,
            &Limits::default()
        )
        .unwrap(),
        Value::String(b"other".to_vec())
    );
    assert_eq!(ns.evaluate_path("\\CMP", &NoIo).unwrap(), Value::Integer(1));
    assert_eq!(ns.evaluate_path("\\NEQ", &NoIo).unwrap(), Value::Integer(1));
}

// ---------------------------------------------------------------------------------------
// Packages, buffers, references and conversions.
// ---------------------------------------------------------------------------------------

#[test]
fn evaluates_packages_buffers_references_and_conversions() {
    let inner = {
        let mut b = Builder::new();
        b.package(
            4,
            &[
                int_bytes(0x0001_FFFF),
                int_bytes(0),
                int_bytes(0),
                int_bytes(16),
            ],
        );
        b.done()
    };

    let mut b = Builder::new();
    b.name_op("_PRT", &{
        let mut p = Builder::new();
        p.package(
            3,
            &[inner, int_bytes(0x11), {
                let mut s = Builder::new();
                s.string("hi");
                s.done()
            }],
        );
        p.done()
    });
    b.method("PKG0", 0, |b| {
        // Return (DerefOf (Index (_PRT, 0, NullName)))
        let mut index = vec![0x88];
        index.extend(name_bytes("_PRT"));
        index.extend(int_bytes(0));
        index.push(0x00);
        let mut deref = vec![0x83];
        deref.extend(index);
        b.return_(&deref);
    });
    b.method("PRTS", 0, |b| {
        let mut e = vec![0x87];
        e.extend(name_bytes("_PRT"));
        b.return_(&e);
    });
    b.method("PRTT", 0, |b| {
        let mut e = vec![0x8E];
        e.extend(name_bytes("_PRT"));
        b.return_(&e);
    });
    b.method("DEVT", 0, |b| {
        let mut e = vec![0x8E];
        e.extend(name_bytes("\\_SB.PCI0"));
        b.return_(&e);
    });
    b.method("MISS", 0, |b| {
        let mut e = vec![0x8E];
        e.extend(name_bytes("\\NOPE"));
        b.return_(&e);
    });
    b.method("BUFT", 0, |b| {
        let mut e = vec![0x8E];
        e.extend(name_bytes("BUF"));
        b.return_(&e);
    });
    b.name_op("BUF", &{
        let mut x = Builder::new();
        x.buffer(4, &[1, 2, 3, 4]);
        x.done()
    });
    b.method("BIDX", 0, |b| {
        // Return (DerefOf (Index (BUF, 2, NullName)))
        let mut index = vec![0x88];
        index.extend(name_bytes("BUF"));
        index.extend(int_bytes(2));
        index.push(0x00);
        let mut deref = vec![0x83];
        deref.extend(index);
        b.return_(&deref);
    });
    b.method("TINT", 0, |b| {
        b.op(0xA4).op(0x99).string("0x1A").op(0x00);
    });
    b.method("TIND", 0, |b| {
        b.op(0xA4).op(0x99).string("123").op(0x00);
    });
    b.method("THEX", 0, |b| {
        b.op(0xA4).op(0x98).int(26).op(0x00);
    });
    b.method("TDEC", 0, |b| {
        b.op(0xA4).op(0x97).int(123).op(0x00);
    });
    b.method("MID", 0, |b| {
        b.op(0xA4).op(0x9E).string("hello").int(1).int(3).op(0x00);
    });
    b.method("CAT", 0, |b| {
        b.op(0xA4).op(0x73).string("foo").string("bar").op(0x00);
    });
    b.method("CATB", 0, |b| {
        let mut buf = vec![0x11];
        let mut body = int_bytes(2);
        body.extend_from_slice(&[1, 2]);
        buf.extend(pkglen(body.len()));
        buf.extend(body);
        let mut expr = vec![0x73];
        expr.extend(buf);
        let mut b2 = Builder::new();
        b2.buffer(1, &[3]);
        expr.extend(b2.done());
        expr.push(0x00);
        b.return_(&expr);
    });
    b.method("REF", 0, |b| {
        b.name_op("X", &int_bytes(0x40));
        let mut e = vec![0x83, 0x71];
        e.extend(name_bytes("X"));
        b.return_(&e);
    });
    b.method("LREF", 0, |b| {
        b.op(0x70).int(7).local(0);
        let mut e = vec![0x83, 0x71];
        e.push(0x60);
        b.return_(&e);
    });
    b.method("CREF", 0, |b| {
        let mut e = vec![0x5B, 0x12];
        e.extend(name_bytes("\\_SB.PCI0"));
        e.push(0x60);
        b.return_(&e);
    });
    b.method("NCRF", 0, |b| {
        let mut e = vec![0x5B, 0x12];
        e.extend(name_bytes("\\NOPE"));
        e.push(0x60);
        b.return_(&e);
    });
    b.method("MTCH", 0, |b| {
        let mut p = Builder::new();
        p.package(3, &[int_bytes(10), int_bytes(20), int_bytes(30)]);
        let mut e = vec![0x89];
        e.extend(p.done());
        e.push(1); // MEQ
        e.extend(int_bytes(20));
        e.push(0); // MTR
        e.extend(int_bytes(0));
        e.extend(int_bytes(0));
        b.return_(&e);
    });
    b.scope("\\_SB", |b| {
        b.device("PCI0", |_| {});
    });
    let ns = load_one(&b.done());

    let prt = ns.evaluate_path("\\_PRT", &NoIo).unwrap();
    let Value::Package(elems) = &prt else {
        panic!("_PRT is not a package");
    };
    assert_eq!(elems.len(), 3);
    assert_eq!(
        elems[0],
        Value::Package(vec![
            Value::Integer(0x0001_FFFF),
            Value::Integer(0),
            Value::Integer(0),
            Value::Integer(16)
        ])
    );
    assert_eq!(elems[1], Value::Integer(0x11));
    assert_eq!(elems[2], Value::String(b"hi".to_vec()));
    assert_eq!(ns.evaluate_path("\\PKG0", &NoIo).unwrap(), elems[0].clone());
    assert_eq!(
        ns.evaluate_path("\\PRTS", &NoIo).unwrap(),
        Value::Integer(3)
    );
    assert_eq!(
        ns.evaluate_path("\\PRTT", &NoIo).unwrap(),
        Value::Integer(4)
    );
    assert_eq!(
        ns.evaluate_path("\\DEVT", &NoIo).unwrap(),
        Value::Integer(6)
    );
    assert_eq!(
        ns.evaluate_path("\\MISS", &NoIo).unwrap(),
        Value::Integer(0)
    );
    assert_eq!(
        ns.evaluate_path("\\BUFT", &NoIo).unwrap(),
        Value::Integer(3)
    );
    assert_eq!(
        ns.evaluate_path("\\BIDX", &NoIo).unwrap(),
        Value::Integer(3)
    );
    assert_eq!(
        ns.evaluate_path("\\TINT", &NoIo).unwrap(),
        Value::Integer(26)
    );
    assert_eq!(
        ns.evaluate_path("\\TIND", &NoIo).unwrap(),
        Value::Integer(123)
    );
    assert_eq!(
        ns.evaluate_path("\\THEX", &NoIo).unwrap(),
        Value::String(b"0x1A".to_vec())
    );
    assert_eq!(
        ns.evaluate_path("\\TDEC", &NoIo).unwrap(),
        Value::String(b"123".to_vec())
    );
    assert_eq!(
        ns.evaluate_path("\\MID", &NoIo).unwrap(),
        Value::String(b"ell".to_vec())
    );
    assert_eq!(
        ns.evaluate_path("\\CAT", &NoIo).unwrap(),
        Value::String(b"foobar".to_vec())
    );
    assert_eq!(
        ns.evaluate_path("\\CATB", &NoIo).unwrap(),
        Value::Buffer(vec![1, 2, 3])
    );
    assert_eq!(
        ns.evaluate_path("\\REF", &NoIo).unwrap(),
        Value::Integer(0x40)
    );
    assert_eq!(
        ns.evaluate_path("\\LREF", &NoIo).unwrap(),
        Value::Integer(7)
    );
    assert_eq!(
        ns.evaluate_path("\\CREF", &NoIo).unwrap(),
        Value::Integer(1)
    );
    assert_eq!(
        ns.evaluate_path("\\NCRF", &NoIo).unwrap(),
        Value::Integer(0)
    );
    assert_eq!(
        ns.evaluate_path("\\MTCH", &NoIo).unwrap(),
        Value::Integer(1)
    );
}

// ---------------------------------------------------------------------------------------
// Buffer fields created inside methods (`_CRS` pattern).
// ---------------------------------------------------------------------------------------

#[test]
fn evaluates_buffer_fields_created_in_a_method() {
    let mut b = Builder::new();
    b.scope("\\_SB", |b| {
        b.device("PCI0", |b| {
            b.method("_CRS", 0, |b| {
                let mut tmpl = Builder::new();
                tmpl.buffer(
                    0x10,
                    &[
                        0x47, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x79, 0x00, 0, 0, 0, 0, 0,
                        0,
                    ],
                );
                b.name_op("RBUF", &tmpl.done());
                b.op(0x8B).name("RBUF").int(2).name("BASE"); // CreateWordField (RBUF, 2, BASE)
                b.op(0x70).int(0x1234).name("BASE"); // Store (0x1234, BASE)
                b.op(0x8A).name("RBUF").int(4).name("LEN"); // CreateDWordField (RBUF, 4, LEN)
                b.op(0x70).int(0x100).name("LEN"); // Store (0x100, LEN)
                b.op(0x8D).name("RBUF").int(0).name("TAG"); // CreateBitField (RBUF, 0, TAG)
                b.op(0x70).int(0).name("TAG"); // clear bit 0
                b.op(0xA4).name("RBUF");
            });
        });
    });
    let ns = load_one(&b.done());
    let value = ns.evaluate_path("\\_SB.PCI0._CRS", &NoIo).unwrap();
    let Value::Buffer(buf) = value else {
        panic!("_CRS did not return a buffer");
    };
    assert_eq!(buf.len(), 0x10);
    assert_eq!(&buf[0..2], &[0x46, 0x01]);
    assert_eq!(&buf[2..4], &[0x34, 0x12]);
    assert_eq!(&buf[4..8], &[0x00, 0x01, 0x00, 0x00]);
    assert_eq!(&buf[8..10], &[0x79, 0x00]);

    // A field that extends past the buffer is rejected.
    let mut b = Builder::new();
    b.method("OVER", 0, |b| {
        let mut tmpl = Builder::new();
        tmpl.buffer(4, &[0; 4]);
        b.name_op("B", &tmpl.done());
        b.op(0x8A).name("B").int(3).name("X"); // bits 24..56 > 32
        b.op(0xA4).name("B");
    });
    let ns = load_one(&b.done());
    assert_eq!(
        ns.evaluate_path("\\OVER", &NoIo).err(),
        Some(Error::OutOfRange)
    );
}

// ---------------------------------------------------------------------------------------
// Operation Region fields.
// ---------------------------------------------------------------------------------------

#[test]
fn reads_and_writes_operation_region_fields() {
    // FLD0 (8 bits at 0), FLD1 (8 bits at 8), skip 64 bits, F16 (16 bits at 80),
    // NIB0 (4 bits at 96).
    let mut list = Vec::new();
    list.extend(seg_bytes("FLD0"));
    list.extend(encode_pkg_value(8));
    list.extend(seg_bytes("FLD1"));
    list.extend(encode_pkg_value(8));
    list.push(0x00);
    list.extend(encode_pkg_value(64));
    list.extend(seg_bytes("F16"));
    list.extend(encode_pkg_value(16));
    list.extend(seg_bytes("NIB0"));
    list.extend(encode_pkg_value(4));
    list.push(0x00);
    list.extend(encode_pkg_value(4));

    let mut body = name_bytes("REG0");
    body.push(0x01); // ByteAcc, NoLock, Preserve
    body.extend_from_slice(&list);

    let mut b = Builder::new();
    b.raw(&[0x5B, 0x80]);
    b.name("REG0").op(0x00).int(0x1000).int(0x20); // OperationRegion (REG0, SystemMemory, 0x1000, 0x20)
    b.package_op(&[0x5B, 0x81], &body);
    b.method("RD0", 0, |b| {
        b.op(0xA4).name("FLD0");
    });
    b.method("WR1", 0, |b| {
        b.op(0x70).int(0x5A).name("FLD1");
    });
    b.method("RD16", 0, |b| {
        b.op(0xA4).name("F16");
    });
    b.method("WRN", 0, |b| {
        b.op(0x70).int(0x0A).name("NIB0");
    });
    let ns = load_one(&b.done());

    let io = MemIo::new(0, 0x1100);
    {
        let mut bytes = io.bytes.borrow_mut();
        bytes[0x1000] = 0x77;
        bytes[0x100A] = 0x34;
        bytes[0x100B] = 0x12;
        bytes[0x100C] = 0x0F;
    }
    assert_eq!(
        ns.evaluate_path("\\RD0", &io).unwrap(),
        Value::Integer(0x77)
    );
    assert_eq!(
        ns.evaluate_path("\\WR1", &io).unwrap(),
        Value::Uninitialized
    );
    assert_eq!(io.bytes.borrow()[0x1001], 0x5A);
    // Unrelated bytes are untouched.
    assert_eq!(io.bytes.borrow()[0x1000], 0x77);
    assert_eq!(
        ns.evaluate_path("\\RD16", &io).unwrap(),
        Value::Integer(0x1234)
    );
    assert_eq!(
        ns.evaluate_path("\\WRN", &io).unwrap(),
        Value::Uninitialized
    );
    assert_eq!(io.bytes.borrow()[0x100C], 0x0A);
    // A wrong address space, or no I/O at all, is an error.
    let other = MemIo::new(1, 0x1100);
    assert_eq!(
        ns.evaluate_path("\\RD0", &other).err(),
        Some(Error::Unsupported(0x5F))
    );
    assert_eq!(
        ns.evaluate_path("\\RD0", &NoIo).err(),
        Some(Error::Unsupported(0x5F))
    );
    // The field is visible in the namespace with its bit width.
    assert_eq!(
        ns.lookup(&Path::parse("\\F16").unwrap()),
        Some(&Object::Field(FieldLocation::Region {
            region: Path::parse("\\REG0").unwrap(),
            bit_offset: 80,
            bits: 16
        }))
    );
}

// ---------------------------------------------------------------------------------------
// PCI_Config Operation Regions and forward references.
// ---------------------------------------------------------------------------------------

/// A fake PCI configuration space that records every access.
struct PciIo {
    calls: RefCell<Vec<(u8, u8, u8, u16)>>,
    bytes: RefCell<Vec<u8>>,
}

impl PciIo {
    fn new(regs: &[(u16, u8)]) -> Self {
        let mut bytes = vec![0u8; 0x1000];
        for &(reg, value) in regs {
            bytes[usize::from(reg)] = value;
        }
        Self {
            calls: RefCell::new(Vec::new()),
            bytes: RefCell::new(bytes),
        }
    }
}

impl RegionIo for PciIo {
    fn read(&self, _space: u8, _offset: u64) -> Option<u8> {
        None
    }

    fn write(&self, _space: u8, _offset: u64, _value: u8) -> bool {
        false
    }

    fn read_pci(&self, bus: u8, device: u8, function: u8, register: u16) -> Option<u8> {
        self.calls
            .borrow_mut()
            .push((bus, device, function, register));
        self.bytes.borrow().get(usize::from(register)).copied()
    }

    fn write_pci(&self, bus: u8, device: u8, function: u8, register: u16, value: u8) -> bool {
        self.calls
            .borrow_mut()
            .push((bus, device, function, register));
        if let Some(b) = self.bytes.borrow_mut().get_mut(usize::from(register)) {
            *b = value;
            true
        } else {
            false
        }
    }
}

#[test]
fn reads_and_writes_pci_config_fields() {
    // \_SB.PCI0 (_BBN = 2) -> SF8 (_ADR 0x001F0000) -> PIRQ, a PCI_Config region at 0x60.
    let mut field = name_bytes("PIRQ");
    field.push(0x01);
    field.extend(seg_bytes("PRQA"));
    field.extend(encode_pkg_value(8));
    field.extend(seg_bytes("PRQB"));
    field.extend(encode_pkg_value(8));

    let mut opregion = name_bytes("PIRQ");
    opregion.push(0x02);
    opregion.extend(int_bytes(0x60));
    opregion.extend(int_bytes(0x0C));

    let mut b = Builder::new();
    b.scope("\\_SB", |b| {
        b.device("PCI0", |b| {
            b.name_op("_BBN", &int_bytes(2));
            b.device("SF8", |b| {
                b.name_op("_ADR", &int_bytes(0x001F_0000));
                b.raw(&[0x5B, 0x80]);
                b.raw(&opregion);
                b.package_op(&[0x5B, 0x81], &field);
                b.method("RD0", 0, |b| {
                    b.op(0xA4).name("PRQA");
                });
                b.method("WRB", 0, |b| {
                    b.op(0x70).int(0xAB).name("PRQB");
                });
            });
        });
    });
    let ns = load_one(&b.done());
    let io = PciIo::new(&[(0x60, 0x42)]);
    assert_eq!(
        ns.evaluate_path("\\_SB.PCI0.SF8.RD0", &io).unwrap(),
        Value::Integer(0x42)
    );
    assert_eq!(*io.calls.borrow().last().unwrap(), (2, 0x1F, 0, 0x60));
    ns.evaluate_path("\\_SB.PCI0.SF8.WRB", &io).unwrap();
    assert_eq!(*io.calls.borrow().last().unwrap(), (2, 0x1F, 0, 0x61));
    assert_eq!(io.bytes.borrow()[0x61], 0xAB);
    assert_eq!(
        ns.evaluate_path("\\_SB.PCI0.SF8.PRQB", &io).unwrap(),
        Value::Integer(0xAB)
    );
    // Without PCI access the field read fails instead of returning zero.
    assert_eq!(
        ns.evaluate_path("\\_SB.PCI0.SF8.RD0", &NoIo).err(),
        Some(Error::Unsupported(0x5F))
    );
}

#[test]
fn package_forward_references_resolve_later() {
    let mut p = Builder::new();
    p.package(1, &[name_bytes("LATE")]);

    let mut b = Builder::new();
    b.name_op("PKF", &p.done());
    b.name_op("LATE", &int_bytes(77));
    let ns = load_one(&b.done());

    let value = ns.evaluate_path("\\PKF", &NoIo).unwrap();
    let Value::Package(elems) = &value else {
        panic!("PKF is not a package");
    };
    let Value::Reference(Reference::Unresolved { scope, name }) = &elems[0] else {
        panic!("expected an unresolved reference, got {:?}", elems[0]);
    };
    assert_eq!(scope, &Path::root());
    let late = ns.resolve(scope, name).unwrap();
    assert_eq!(late, Path::parse("\\LATE").unwrap());
    assert_eq!(ns.evaluate(&late, &NoIo).unwrap(), Value::Integer(77));
}

#[test]
fn scope_after_device_keeps_device_kind() {
    let mut b = Builder::new();
    b.device("DEV0", |b| {
        b.name_op("A", &one());
    });
    b.scope("\\DEV0", |b| {
        b.name_op("B", &one());
    });
    let ns = load_one(&b.done());
    let dev = Path::parse("\\DEV0").unwrap();
    assert_eq!(ns.lookup(&dev), Some(&Object::Device));
    assert_eq!(ns.devices(), vec![dev]);
    assert_eq!(
        ns.evaluate_path("\\DEV0.B", &NoIo).unwrap(),
        Value::Integer(1)
    );
}

// ---------------------------------------------------------------------------------------
// Limits and error paths.
// ---------------------------------------------------------------------------------------

#[test]
fn limits_and_errors() {
    // Recursion stops at the call depth limit.
    let rec = method_with("REC", 0, |b| {
        let mut e = name_bytes("REC");
        e.truncate(e.len());
        b.op(0xA4).name("REC");
    });
    let ns = load_one(&rec);
    assert_eq!(
        ns.evaluate_path("\\REC", &NoIo).err(),
        Some(Error::CallDepth)
    );

    // A spin loop stops at the step limit, or at the loop limit when that is lower.
    let spin = method_with("SPIN", 0, |b| {
        b.while_(&one(), |_| {});
    });
    let ns = load_one(&spin);
    let quick = Limits {
        max_steps: 500,
        ..Limits::default()
    };
    assert_eq!(
        ns.evaluate_with(&Path::parse("\\SPIN").unwrap(), &[], &NoIo, &quick)
            .err(),
        Some(Error::StepLimit)
    );
    let few_loops = Limits {
        max_steps: 1_000_000,
        max_loop_iterations: 5,
        ..Limits::default()
    };
    assert_eq!(
        ns.evaluate_with(&Path::parse("\\SPIN").unwrap(), &[], &NoIo, &few_loops)
            .err(),
        Some(Error::LoopLimit)
    );

    // A buffer or package larger than its limit, at load time, is rejected.
    let mut b = Builder::new();
    b.name_op("HUGE", &{
        let mut x = Builder::new();
        let mut body = int_bytes(0x0010_0000);
        body.truncate(5);
        body[0] = 0x0C;
        body[1..5].copy_from_slice(&0x0010_0000u32.to_le_bytes());
        x.package_op(&[0x11], &body);
        x.done()
    });
    assert_eq!(load_one_err(&b.done()), Some(Error::TooLarge));

    let mut b = Builder::new();
    let mut var_body = Vec::new();
    var_body.extend(int_bytes(0xFFFF));
    b.name_op("BIGP", &{
        let mut x = Builder::new();
        x.package_op(&[0x13], &var_body);
        x.done()
    });
    assert_eq!(load_one_err(&b.done()), Some(Error::TooLarge));

    // Package nesting is capped.
    fn nest(depth: u32) -> Vec<u8> {
        let mut b = Builder::new();
        let mut inner = Builder::new();
        inner.int(1);
        let mut body = inner.done();
        for _ in 0..depth {
            let mut s = name_bytes("S");
            s.extend_from_slice(&body);
            let mut out = Builder::new();
            out.package_op(&[0x10], &s);
            body = out.done();
        }
        b.raw(&body);
        b.done()
    }
    assert!(load_one_err(&nest(40)).is_some());

    // A method that divides by zero, indexes out of range, stores to an undeclared name,
    // or runs an unknown opcode returns an error.
    let mut b = Builder::new();
    b.method("DIV0", 0, |b| {
        let mut e = vec![0x78];
        e.extend(int_bytes(1));
        e.extend(int_bytes(0));
        e.push(0x60);
        e.push(0x61);
        b.return_(&e);
    });
    b.method("IDX", 0, |b| {
        let mut buf = Builder::new();
        buf.buffer(2, &[0, 0]);
        let mut e = vec![0x88];
        e.extend(buf.done());
        e.extend(int_bytes(5));
        e.push(0x00);
        b.return_(&e);
    });
    b.method("STRN", 0, |b| {
        b.op(0x70).int(1).name("NOPE");
    });
    b.method("BAD0", 0, |b| {
        b.op(0xA4).op(0xEB);
    });
    b.method("FTAL", 0, |b| {
        b.op(0x5B).op(0x32).op(0x00).int(0).int(0);
    });
    b.method("UNKX", 0, |b| {
        b.op(0x5B).op(0x7F);
    });
    let ns = load_one(&b.done());
    assert_eq!(
        ns.evaluate_path("\\DIV0", &NoIo).err(),
        Some(Error::DivideByZero)
    );
    assert_eq!(
        ns.evaluate_path("\\IDX", &NoIo).err(),
        Some(Error::OutOfRange)
    );
    assert_eq!(
        ns.evaluate_path("\\STRN", &NoIo).err(),
        Some(Error::NotFound)
    );
    assert_eq!(
        ns.evaluate_path("\\BAD0", &NoIo).err(),
        Some(Error::BadOpcode(0xEB))
    );
    assert_eq!(ns.evaluate_path("\\FTAL", &NoIo).err(), Some(Error::Fatal));
    assert_eq!(
        ns.evaluate_path("\\UNKX", &NoIo).err(),
        Some(Error::Unsupported(0x5B7F))
    );
    // Missing objects and bad names.
    assert_eq!(
        ns.evaluate_path("\\NOPE", &NoIo).err(),
        Some(Error::NotFound)
    );
    assert_eq!(
        ns.evaluate_path("not a path", &NoIo).err(),
        Some(Error::BadName)
    );
}

fn load_one_err(aml: &[u8]) -> Option<Error> {
    let mut ns = Namespace::new();
    ns.load(aml).err()
}

// ---------------------------------------------------------------------------------------
// Fuzzing.
// ---------------------------------------------------------------------------------------

struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn fuzz_namespace(ns: &Namespace, io: &dyn RegionIo, limits: &Limits) {
    let names: Vec<Path> = ns.iter().map(|(p, _)| p.clone()).collect();
    for p in names {
        match ns.lookup(&p) {
            Some(Object::Method(_))
            | Some(Object::Name(_))
            | Some(Object::Field(_))
            | Some(Object::Alias(_)) => {
                let _ = ns.evaluate_with(&p, &[], io, limits);
            }
            _ => {}
        }
    }
}

#[test]
fn fuzz_load_and_eval_never_panic() {
    let mut rng = XorShift(0xA111_5EED_2026_1219);
    let valid = sample_dsdt();
    let limits = Limits {
        max_steps: 2_000,
        max_call_depth: 6,
        max_loop_iterations: 50,
        max_buffer: 1024,
        max_string: 256,
        max_package: 32,
    };
    let io = MemIo::new(0, 0x2000);
    for round in 0..3_000 {
        // Mutated and truncated copies of a valid Definition Block.
        let mut aml = valid.clone();
        let mutations = 1 + rng.next() % 6;
        for _ in 0..mutations {
            let i = (rng.next() as usize) % aml.len();
            aml[i] = rng.next() as u8;
        }
        if round % 3 == 0 {
            let n = (rng.next() as usize) % (aml.len() + 1);
            aml.truncate(n);
        }
        let mut ns = Namespace::new();
        if ns.load(&aml).is_ok() || ns.object_count() > 1 {
            fuzz_namespace(&ns, &io, &limits);
        }

        // A valid method wrapper around random body bytes.
        let body_len = (rng.next() % 24) as usize;
        let body: Vec<u8> = (0..body_len).map(|_| rng.next() as u8).collect();
        let method = method_with("FZ", 0, |b| {
            b.raw(&body);
        });
        let mut ns = Namespace::new();
        ns.load(&method).unwrap();
        let _ = ns.evaluate_with(&Path::parse("\\FZ").unwrap(), &[], &io, &limits);

        // Pure random bytes.
        let len = (rng.next() % 48) as usize;
        let junk: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        let mut ns = Namespace::new();
        let _ = ns.load(&junk);
        fuzz_namespace(&ns, &io, &limits);
    }
}

/// What the tables of an HP zBook do while they load: a test of a setting the firmware
/// keeps in memory decides what there is, and one block stores into a name that does not
/// exist.
#[test]
fn tables_that_read_the_machine_load_and_a_bad_block_does_not_stop_the_rest() {
    let mut list = seg_bytes("FLD0").to_vec();
    list.extend(encode_pkg_value(8));
    let mut field = name_bytes("REG0");
    field.push(0x01);
    field.extend(list);

    let mut b = Builder::new();
    b.raw(&[0x5B, 0x80]);
    b.name("REG0").op(0x00).int(0x10).int(0x4);
    b.package_op(&[0x5B, 0x81], &field);
    // If (FLD0) { Name (SEEN, One) }, and a write that must not reach the machine.
    b.op(0x70).int(0x77).name("FLD0");
    let mut body = name_bytes("FLD0");
    let mut inner = Builder::new();
    inner.name_op("SEEN", &one());
    body.extend_from_slice(&inner.0);
    b.package_op(&[0xA0], &body);
    // A device whose own code stores into nothing, and one declared after it.
    b.device("BAD_", |d| {
        d.op(0x70).name("NONE").name("GONE");
    });
    b.device("GOOD", |_| {});

    let io = MemIo {
        space: 0,
        bytes: RefCell::new(vec![1; 0x20]),
    };
    let mut ns = Namespace::new();
    ns.load_with(&b.0, &io).unwrap();
    let has = |name: &str| {
        ns.iter()
            .any(|(path, _)| format!("{path:?}").ends_with(&format!("{name}\"")))
    };
    assert!(has("SEEN"), "the branch the memory chose");
    assert!(has("BAD") && has("GOOD"), "what comes after the bad block");
    assert_eq!(
        io.bytes.borrow()[0x10],
        1,
        "nothing is written while loading"
    );
    // Without the machine to ask, the branch is not taken.
    let mut blind = Namespace::new();
    blind.load(&b.0).unwrap();
    assert!(
        !blind
            .iter()
            .any(|(p, _)| format!("{p:?}").ends_with("SEEN\""))
    );
}

/// What a touchpad's tables do: a name for two bytes of a resource buffer is declared
/// beside the methods, one of which writes the address there and another reads the buffer.
#[test]
fn a_named_piece_of_a_buffer_is_written_by_one_method_and_seen_by_the_next() {
    let mut b = Builder::new();
    let mut buffer = Builder::new();
    buffer.buffer(4, &[0, 0, 0, 0]);
    b.name_op("BUF0", &buffer.0);
    b.op(0x8B).name("BUF0").int(1).name("ADDR");
    b.method("SETA", 0, |b| {
        b.op(0x70).int(0x2C).name("ADDR");
    });
    b.method("GETB", 0, |b| {
        b.op(0xA4).name("BUF0");
    });
    // The name handed on to another method.
    b.method("ECHO", 1, |b| {
        b.op(0xA4).op(0x68);
    });
    b.method("GETA", 0, |b| {
        b.op(0xA4).name("ECHO").name("ADDR");
    });
    let ns = load_one(&b.0);
    let path = |p: &str| Path::parse(p).unwrap();
    let calls = [(path("\\SETA"), vec![]), (path("\\GETB"), vec![])];
    let results = ns.evaluate_in_turn(&[], &calls, &NoIo);
    assert_eq!(results[1], Ok(Value::Buffer(vec![0, 0x2C, 0, 0])));
    let calls = [(path("\\SETA"), vec![]), (path("\\GETA"), vec![])];
    assert_eq!(
        ns.evaluate_in_turn(&[], &calls, &NoIo)[1],
        Ok(Value::Integer(0x2C))
    );
    // Alone, the second sees the buffer as the tables declared it.
    assert_eq!(
        ns.evaluate(&path("\\GETB"), &NoIo),
        Ok(Value::Buffer(vec![0, 0, 0, 0]))
    );
}

/// The way a table builds a package of timing numbers before it hands it back.
#[test]
fn an_element_stored_by_index_stays_in_the_package() {
    let mut b = Builder::new();
    b.method("PAIR", 2, |b| {
        b.op(0x08)
            .name("PKG_")
            .package(2, &[int_bytes(0), int_bytes(0)]);
        b.op(0x70).op(0x68).op(0x88).name("PKG_").int(0).op(0);
        b.op(0x70).op(0x69).op(0x88).name("PKG_").int(1).op(0);
        b.op(0xA4).name("PKG_");
    });
    let ns = load_one(&b.0);
    let calls = [(
        Path::parse("\\PAIR").unwrap(),
        vec![Value::Integer(7), Value::Integer(9)],
    )];
    assert_eq!(
        ns.evaluate_in_turn(&[], &calls, &NoIo)[0],
        Ok(Value::Package(vec![Value::Integer(7), Value::Integer(9)]))
    );
}
