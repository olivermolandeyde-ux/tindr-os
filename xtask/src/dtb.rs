// SPDX-License-Identifier: Apache-2.0
//! Device tree edits for tests: a machine whose firmware describes no console UART.
//!
//! QEMU's AArch64 `virt` always has a PL011 and names it in `/chosen/stdout-path`; real boards
//! and VMs may not. To prove the kernel then logs to the screen, the test boots with QEMU's own
//! generated device tree in which the console properties are renamed (`stdout-path` becomes
//! `hidden-path`, same length, so no offsets move). The UART node itself stays, as on a board
//! whose firmware simply does not say which UART is the console (D22).

/// Device tree header magic.
const MAGIC: u32 = 0xd00d_feed;
/// Properties that name the console, and what they are renamed to.
const CONSOLE_PROPS: &[(&[u8], &[u8])] = &[
    (b"stdout-path", b"hidden-path"),
    (b"linux,stdout-path", b"linux,hidden-path"),
];

fn be32(d: &[u8], at: usize) -> Result<usize, String> {
    d.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
        .ok_or_else(|| "device tree header truncated".to_string())
}

/// The console UART the kernel would find in `dtb` (as text, for messages), if any.
fn console(dtb: &[u8]) -> Result<Option<String>, String> {
    let fdt = tindr_fdt::Fdt::new(dtb).map_err(|e| format!("device tree: {e:?}"))?;
    Ok(fdt
        .stdout_uart()
        .map_err(|e| format!("device tree: {e:?}"))?
        .map(|(u, path)| format!("{path} at {:#x}", u.base)))
}

/// Renames the console properties in `dtb` so that no console UART is described. Fails if the
/// tree did not name a console to begin with (the test would prove nothing) or still does after.
pub fn hide_console(dtb: &mut [u8]) -> Result<(), String> {
    if be32(dtb, 0)? as u32 != MAGIC {
        return Err("not a device tree (bad magic)".into());
    }
    if console(dtb)?.is_none() {
        return Err("device tree names no console UART; nothing to hide".into());
    }
    let off = be32(dtb, 12)?;
    let size = be32(dtb, 32)?;
    let strings = dtb
        .get_mut(off..off.checked_add(size).ok_or("strings block overflows")?)
        .ok_or("strings block out of range")?;
    let mut start = 0;
    while start < strings.len() {
        let end = strings[start..]
            .iter()
            .position(|&b| b == 0)
            .map_or(strings.len(), |p| start + p);
        for (from, to) in CONSOLE_PROPS {
            if &strings[start..end] == *from {
                strings[start..end].copy_from_slice(to);
            }
        }
        start = end + 1;
    }
    match console(dtb)? {
        None => Ok(()),
        Some(c) => Err(format!("console still described after the edit: {c}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEGIN_NODE: u32 = 1;
    const END_NODE: u32 = 2;
    const PROP: u32 = 3;
    const END: u32 = 9;

    /// A small tree: root (2/2 cells), a PL011, and /chosen with the given console properties.
    fn tree(console_props: &[&str]) -> Vec<u8> {
        let mut st: Vec<u8> = Vec::new();
        let mut strings: Vec<u8> = Vec::new();
        let pad = |v: &mut Vec<u8>| {
            while !v.len().is_multiple_of(4) {
                v.push(0)
            }
        };
        let begin = |st: &mut Vec<u8>, name: &str| {
            st.extend(BEGIN_NODE.to_be_bytes());
            st.extend(name.as_bytes());
            st.push(0);
            pad(st);
        };
        let prop = |st: &mut Vec<u8>, strings: &mut Vec<u8>, name: &str, v: &[u8]| {
            let off = strings.len() as u32;
            strings.extend(name.as_bytes());
            strings.push(0);
            st.extend(PROP.to_be_bytes());
            st.extend((v.len() as u32).to_be_bytes());
            st.extend(off.to_be_bytes());
            st.extend(v);
            while !st.len().is_multiple_of(4) {
                st.push(0)
            }
        };
        let cells = |v: &[u32]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
        begin(&mut st, "");
        prop(&mut st, &mut strings, "#address-cells", &cells(&[2]));
        prop(&mut st, &mut strings, "#size-cells", &cells(&[2]));
        begin(&mut st, "pl011@9000000");
        prop(&mut st, &mut strings, "compatible", b"arm,pl011\0");
        prop(
            &mut st,
            &mut strings,
            "reg",
            &cells(&[0, 0x0900_0000, 0, 0x1000]),
        );
        st.extend(END_NODE.to_be_bytes());
        begin(&mut st, "chosen");
        for p in console_props {
            prop(&mut st, &mut strings, p, b"/pl011@9000000\0");
        }
        st.extend(END_NODE.to_be_bytes());
        st.extend(END_NODE.to_be_bytes());
        st.extend(END.to_be_bytes());
        let off_struct = 40 + 16;
        let off_strings = off_struct + st.len();
        let total = off_strings + strings.len();
        let header = [
            MAGIC,
            total as u32,
            off_struct as u32,
            off_strings as u32,
            40,
            17,
            16,
            0,
            strings.len() as u32,
            st.len() as u32,
        ];
        let mut out: Vec<u8> = header.iter().flat_map(|x| x.to_be_bytes()).collect();
        out.extend([0u8; 16]);
        out.extend(st);
        out.extend(strings);
        out
    }

    #[test]
    fn hides_both_console_properties() {
        for props in [
            &["stdout-path"][..],
            &["linux,stdout-path"],
            &["stdout-path", "linux,stdout-path"],
        ] {
            let mut d = tree(props);
            assert!(console(&d).unwrap().is_some(), "{props:?}");
            let before = d.len();
            hide_console(&mut d).unwrap();
            assert_eq!(d.len(), before);
            assert_eq!(console(&d).unwrap(), None);
            // The UART node itself is still there.
            let f = tindr_fdt::Fdt::new(&d).unwrap();
            assert!(f.find("/pl011@9000000").unwrap().is_some());
        }
    }

    /// The tree QEMU really generates for `virt,acpi=off` (the one the screen-log test edits).
    #[test]
    fn hides_the_console_of_qemus_real_tree() {
        let mut d =
            include_bytes!("../../crates/tindr-fdt/testdata/qemu-virt-acpi-off.dtb").to_vec();
        assert_eq!(
            console(&d).unwrap().as_deref(),
            Some("/pl011@9000000 at 0x9000000")
        );
        hide_console(&mut d).unwrap();
        assert_eq!(console(&d).unwrap(), None);
    }

    #[test]
    fn refuses_trees_without_console_and_garbage() {
        let mut d = tree(&[]);
        assert!(
            hide_console(&mut d)
                .unwrap_err()
                .contains("nothing to hide")
        );
        let mut bad = vec![0u8; 64];
        assert!(hide_console(&mut bad).unwrap_err().contains("magic"));
        let mut short = vec![0xd0, 0x0d];
        assert!(hide_console(&mut short).is_err());
    }
}
