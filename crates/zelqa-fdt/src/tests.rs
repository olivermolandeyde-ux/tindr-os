// SPDX-License-Identifier: Apache-2.0
//! Tests with device trees built here (our own builder), plus a mutation fuzz.

use super::*;
use std::vec::Vec;

/// Builds a DTB. `nodes` is written in order: Begin(name), Prop(name, value), End.
enum Item<'a> {
    Begin(&'a str),
    Prop(&'a str, Vec<u8>),
    End,
}
use Item::*;

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

fn s(v: &str) -> Vec<u8> {
    let mut b = v.as_bytes().to_vec();
    b.push(0);
    b
}

fn build(items: &[Item<'_>]) -> Vec<u8> {
    let mut st = Vec::new();
    let mut strings: Vec<u8> = Vec::new();
    let pad = |v: &mut Vec<u8>| {
        while !v.len().is_multiple_of(4) {
            v.push(0)
        }
    };
    for it in items {
        match it {
            Begin(n) => {
                st.extend(BEGIN_NODE.to_be_bytes());
                st.extend(n.as_bytes());
                st.push(0);
                pad(&mut st);
            }
            Prop(n, v) => {
                let off = strings.len() as u32;
                strings.extend(n.as_bytes());
                strings.push(0);
                st.extend(PROP.to_be_bytes());
                st.extend((v.len() as u32).to_be_bytes());
                st.extend(off.to_be_bytes());
                st.extend(v);
                pad(&mut st);
            }
            End => st.extend(END_NODE.to_be_bytes()),
        }
    }
    st.extend(END.to_be_bytes());
    let off_rsv = 40u32;
    let off_struct = off_rsv + 16;
    let off_strings = off_struct + st.len() as u32;
    let total = off_strings + strings.len() as u32;
    let mut out = u32s(&[
        MAGIC,
        total,
        off_struct,
        off_strings,
        off_rsv,
        17,
        16,
        0,
        strings.len() as u32,
        st.len() as u32,
    ]);
    out.extend([0u8; 16]);
    out.extend(st);
    out.extend(strings);
    out
}

fn virt_like(stdout: &str) -> Vec<u8> {
    build(&[
        Begin(""),
        Prop("#address-cells", u32s(&[2])),
        Prop("#size-cells", u32s(&[2])),
        Prop("compatible", s("linux,dummy-virt")),
        Begin("memory@40000000"),
        Prop("reg", u32s(&[0, 0x4000_0000, 0, 0x2000_0000])),
        End,
        Begin("pl011@9000000"),
        Prop("compatible", [s("arm,pl011"), s("arm,primecell")].concat()),
        Prop("reg", u32s(&[0, 0x0900_0000, 0, 0x1000])),
        End,
        Begin("soc"),
        Prop("#address-cells", u32s(&[1])),
        Prop("#size-cells", u32s(&[1])),
        Begin("serial@10000000"),
        Prop("compatible", s("ns16550a")),
        Prop("reg", u32s(&[0x1000_0000, 0x100])),
        Prop("reg-shift", u32s(&[2])),
        End,
        Begin("serial@20000000"),
        Prop("compatible", s("ns16550a")),
        Prop("reg", u32s(&[0x2000_0000, 0x100])),
        Prop("status", s("disabled")),
        End,
        End,
        Begin("aliases"),
        Prop("serial0", s("/pl011@9000000")),
        Prop("serial1", s("/soc/serial@10000000")),
        End,
        Begin("chosen"),
        Prop("stdout-path", s(stdout)),
        End,
        End,
    ])
}

#[test]
fn finds_nodes_and_props() {
    let d = virt_like("/pl011@9000000");
    let f = Fdt::new(&d).unwrap();
    let mem = f.find("/memory").unwrap().unwrap();
    assert_eq!((mem.address_cells, mem.size_cells), (2, 2));
    assert_eq!(f.prop(mem, "reg").unwrap().unwrap().len(), 16);
    assert!(f.find("/nothing").unwrap().is_none());
    let soc_uart = f.find("/soc/serial@10000000").unwrap().unwrap();
    assert_eq!((soc_uart.address_cells, soc_uart.size_cells), (1, 1));
    assert!(f.prop(soc_uart, "missing").unwrap().is_none());
    assert!(f.find("/").unwrap().is_some());
}

#[test]
fn stdout_uart_by_path_alias_and_options() {
    let d = virt_like("/pl011@9000000");
    let (u, p) = Fdt::new(&d).unwrap().stdout_uart().unwrap().unwrap();
    assert_eq!(
        u,
        UartNode {
            kind: UartKind::Pl011,
            base: 0x0900_0000
        }
    );
    assert_eq!(p, "/pl011@9000000");
    let d = virt_like("serial1:115200n8");
    let (u, p) = Fdt::new(&d).unwrap().stdout_uart().unwrap().unwrap();
    assert_eq!(
        u,
        UartNode {
            kind: UartKind::Ns16550 { reg_shift: 2 },
            base: 0x1000_0000
        }
    );
    assert_eq!(p, "/soc/serial@10000000");
    // Disabled, unknown alias, and missing node give no console.
    for sp in ["/soc/serial@20000000", "serial7", "/pl011@1234"] {
        assert!(
            Fdt::new(&virt_like(sp))
                .unwrap()
                .stdout_uart()
                .unwrap()
                .is_none(),
            "{sp}"
        );
    }
}

#[test]
fn header_errors() {
    let mut d = virt_like("/pl011@9000000");
    assert_eq!(total_size(&d), Some(d.len()));
    assert_eq!(Fdt::new(&d[..d.len() - 1]).unwrap_err(), Error::Truncated);
    d[0] = 0;
    assert_eq!(Fdt::new(&d).unwrap_err(), Error::BadMagic);
    let mut v = virt_like("/x");
    v[23] = 15; // version 15
    assert_eq!(Fdt::new(&v).unwrap_err(), Error::BadHeader);
}

#[test]
fn fuzz_never_panics() {
    let base = virt_like("serial1:115200n8");
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..20_000 {
        let mut d = base.clone();
        for _ in 0..(next() % 6 + 1) {
            let i = (next() as usize) % d.len();
            d[i] = next() as u8;
        }
        if next() % 8 == 0 {
            d.truncate((next() as usize) % d.len());
        }
        if let Ok(f) = Fdt::new(&d) {
            let _ = f.stdout_uart();
            let _ = f.find("/soc/serial@10000000");
            let _ = f.interrupt_controller();
            let _ = f.arm_timer();
        }
    }
}

/// QEMU 10.0's own device tree for `-machine virt,acpi=off` (made with `dumpdtb`, trimmed to
/// its blocks; see docs/third-party.md): the console is the PL011 at 0x9000000.
#[test]
fn real_qemu_virt_tree() {
    let d = include_bytes!("../testdata/qemu-virt-acpi-off.dtb");
    let f = Fdt::new(d).unwrap();
    let (u, path) = f.stdout_uart().unwrap().unwrap();
    assert_eq!(path, "/pl011@9000000");
    assert_eq!(u.kind, UartKind::Pl011);
    assert_eq!(u.base, 0x0900_0000);
    let mem = f.find("/memory@40000000").unwrap().unwrap();
    assert_eq!(f.prop(mem, "reg").unwrap().unwrap().len(), 16);
    let gic = f.interrupt_controller().unwrap().unwrap();
    assert_eq!(gic.kind, GicKind::V2);
    assert_eq!(gic.gicd, 0x0800_0000);
    assert_eq!(gic.gicd_size, 0x1_0000);
    assert_eq!(gic.cpu_or_redist, Some((0x0801_0000, 0x1_0000)));
    assert_eq!(gic.interrupt_cells, 3);
    let timer = f.arm_timer().unwrap().unwrap();
    assert_eq!(timer.secure_el1, Some(29));
    assert_eq!(timer.non_secure_el1, Some(30));
    assert_eq!(timer.virtual_timer, Some(27));
    assert_eq!(timer.hypervisor, Some(26));
    assert!(timer.always_on);
    assert_eq!(timer.clock_frequency, None);
    assert_eq!(f.psci_method().unwrap(), Some(PsciMethod::Hvc));
    let mut cpus = [0u64; 8];
    let n = f.cpu_mpidrs(&mut cpus).unwrap();
    assert_eq!(n, 2);
    assert_eq!(cpus[..n], [0, 1]);
}

fn gic_v3_and_timer() -> Vec<u8> {
    build(&[
        Begin(""),
        Prop("#address-cells", u32s(&[2])),
        Prop("#size-cells", u32s(&[2])),
        Begin("intc@8000000"),
        Prop("compatible", s("arm,gic-v3")),
        Prop("interrupt-controller", Vec::new()),
        Prop("#interrupt-cells", u32s(&[3])),
        Prop(
            "reg",
            u32s(&[
                0,
                0x0800_0000,
                0,
                0x1_0000, // GICD
                0,
                0x080A_0000,
                0,
                0x00F6_0000, // GICR
            ]),
        ),
        Begin("v2m@8020000"),
        Prop("compatible", s("arm,gic-v2m-frame")),
        Prop("reg", u32s(&[0, 0x0802_0000, 0, 0x1000])),
        End,
        End,
        Begin("timer"),
        Prop(
            "compatible",
            [s("arm,armv8-timer"), s("arm,armv7-timer")].concat(),
        ),
        Prop("always-on", Vec::new()),
        Prop(
            "interrupts",
            u32s(&[1, 13, 0x304, 1, 14, 0x304, 1, 11, 0x304, 1, 10, 0x304]),
        ),
        Prop("clock-frequency", u32s(&[62_500_000])),
        End,
        End,
    ])
}

#[test]
fn finds_gic_v3_and_generic_timer() {
    let dt = gic_v3_and_timer();
    let f = Fdt::new(&dt).unwrap();
    let gic = f.interrupt_controller().unwrap().unwrap();
    assert_eq!(gic.kind, GicKind::V3);
    assert_eq!(gic.gicd, 0x0800_0000);
    assert_eq!(gic.cpu_or_redist, Some((0x080A_0000, 0x00F6_0000)));
    let timer = f.arm_timer().unwrap().unwrap();
    assert_eq!(timer.non_secure_el1, Some(30));
    assert_eq!(timer.virtual_timer, Some(27));
    assert_eq!(timer.clock_frequency, Some(62_500_000));
    assert!(timer.always_on);
}

#[test]
fn skips_msi_frame_that_is_not_an_interrupt_controller() {
    // The v2m frame must not be picked as the GIC even if it appears first in a walk.
    let dt = gic_v3_and_timer();
    let f = Fdt::new(&dt).unwrap();
    let gic = f.interrupt_controller().unwrap().unwrap();
    assert_eq!(gic.kind, GicKind::V3);
    assert_eq!(gic.gicd, 0x0800_0000);
}

fn tree_with_console(props: &[&str]) -> Vec<u8> {
    let mut items = std::vec![
        Begin(""),
        Prop("#address-cells", u32s(&[2])),
        Prop("#size-cells", u32s(&[2])),
        Begin("pl011@9000000"),
        Prop("compatible", s("arm,pl011")),
        Prop("reg", u32s(&[0, 0x0900_0000, 0, 0x1000])),
        End,
        Begin("chosen"),
    ];
    for p in props {
        items.push(Prop(p, s("/pl011@9000000")));
    }
    items.push(End);
    items.push(End);
    build(&items)
}

#[test]
fn hide_console_renames_properties_and_keeps_the_uart() {
    for props in [
        &["stdout-path"][..],
        &["linux,stdout-path"],
        &["stdout-path", "linux,stdout-path"],
    ] {
        let mut d = tree_with_console(props);
        assert!(
            Fdt::new(&d).unwrap().stdout_uart().unwrap().is_some(),
            "{props:?}"
        );
        let before = d.len();
        hide_console(&mut d).unwrap();
        assert_eq!(d.len(), before);
        assert!(Fdt::new(&d).unwrap().stdout_uart().unwrap().is_none());
        assert!(
            Fdt::new(&d)
                .unwrap()
                .find("/pl011@9000000")
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn hide_console_on_qemus_real_tree() {
    let mut d = include_bytes!("../testdata/qemu-virt-acpi-off.dtb").to_vec();
    let uart = Fdt::new(&d).unwrap().stdout_uart().unwrap();
    assert!(uart.is_some());
    hide_console(&mut d).unwrap();
    let f = Fdt::new(&d).unwrap();
    assert!(f.stdout_uart().unwrap().is_none());
    // The interrupt controller and timer must still be there.
    let gic = f.interrupt_controller().unwrap().unwrap();
    assert_eq!(gic.kind, GicKind::V2);
    assert!(f.arm_timer().unwrap().is_some());
}

#[test]
fn hide_console_refuses_trees_without_a_console_and_garbage() {
    let mut d = tree_with_console(&[]);
    assert_eq!(hide_console(&mut d).unwrap_err(), Error::NoConsole);
    let mut bad = std::vec![0u8; 64];
    assert_eq!(hide_console(&mut bad).unwrap_err(), Error::BadMagic);
    let mut short = std::vec![0xd0, 0x0d];
    assert!(hide_console(&mut short).is_err());
}
