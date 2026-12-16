// SPDX-License-Identifier: Apache-2.0
//! A small, defensive reader for flattened device trees (the DTB format of the Devicetree
//! Specification v0.4, chapter 5). It finds nodes by path, reads properties, works out the
//! console UART from `/chosen/stdout-path`, and locates an ARM GIC and the generic timer. Every offset is bounds checked; hostile input gives
//! an error, never a panic (fuzzed in the tests).
#![no_std]

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests;

const MAGIC: u32 = 0xD00D_FEED;
const HEADER_SIZE: usize = 40;
const BEGIN_NODE: u32 = 1;
const END_NODE: u32 = 2;
const PROP: u32 = 3;
const NOP: u32 = 4;
const END: u32 = 9;
/// Deepest node nesting we follow (real trees use fewer than 8 levels).
const MAX_DEPTH: usize = 16;
/// Largest DTB we accept.
pub const MAX_SIZE: usize = 2 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    BadMagic,
    BadHeader,
    Truncated,
    BadToken,
    TooDeep,
    /// `hide_console` was asked to hide a console the tree does not name.
    NoConsole,
    /// The rename left a console property the parser still recognises.
    ConsoleRemains,
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Total size from the first 40 bytes (to know how much to read), if the magic is right.
pub fn total_size(header: &[u8]) -> Option<usize> {
    (be32(header, 0)? == MAGIC).then_some(())?;
    let n = be32(header, 4)? as usize;
    (HEADER_SIZE..=MAX_SIZE).contains(&n).then_some(n)
}

/// A parsed device tree.
#[derive(Debug, Clone, Copy)]
pub struct Fdt<'a> {
    structs: &'a [u8],
    strings: &'a [u8],
}

/// A node: where its properties start in the structure block, and the cell sizes its parent
/// declares (which give the format of this node's `reg`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    props: usize,
    pub address_cells: u32,
    pub size_cells: u32,
}

/// The kinds of console UART Tindr can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UartKind {
    Pl011,
    Ns16550 { reg_shift: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UartNode {
    pub kind: UartKind,
    pub base: u64,
}

/// One `reg` tuple of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reg {
    pub base: u64,
    pub size: u64,
}

/// ARM GIC generation described by a device-tree interrupt-controller node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GicKind {
    V2,
    V3,
}

/// An ARM GIC found through an `interrupt-controller` node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterruptController {
    pub kind: GicKind,
    pub gicd: u64,
    pub gicd_size: u64,
    /// GICC (v2) or GICR discovery range (v3), if the node has a second `reg` tuple.
    pub cpu_or_redist: Option<(u64, u64)>,
    pub interrupt_cells: u32,
}

/// The conduit PSCI calls use on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PsciMethod {
    Hvc,
    Smc,
}

/// The ARM generic timer, with GSIVs in DT order (secure, non-secure, virtual, hypervisor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArmTimer {
    pub secure_el1: Option<u32>,
    pub non_secure_el1: Option<u32>,
    pub virtual_timer: Option<u32>,
    pub hypervisor: Option<u32>,
    pub clock_frequency: Option<u32>,
    pub always_on: bool,
}

fn align4(v: usize) -> Option<usize> {
    v.checked_add(3).map(|v| v & !3)
}

impl<'a> Fdt<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self, Error> {
        if be32(data, 0) != Some(MAGIC) {
            return Err(Error::BadMagic);
        }
        let total = total_size(data).ok_or(Error::BadHeader)?;
        let data = data.get(..total).ok_or(Error::Truncated)?;
        let field = |i: usize| be32(data, i * 4).ok_or(Error::Truncated);
        let (off_struct, off_strings) = (field(2)? as usize, field(3)? as usize);
        let (version, last_comp) = (field(5)?, field(6)?);
        let (size_strings, size_struct) = (field(8)? as usize, field(9)? as usize);
        if version < 16 || last_comp > 17 {
            return Err(Error::BadHeader);
        }
        let slice = |off: usize, len: usize| {
            off.checked_add(len)
                .and_then(|end| data.get(off..end))
                .ok_or(Error::BadHeader)
        };
        Ok(Fdt {
            structs: slice(off_struct, size_struct)?,
            strings: slice(off_strings, size_strings)?,
        })
    }

    fn string(&self, off: usize) -> Option<&'a [u8]> {
        let s = self.strings.get(off..)?;
        let n = s.iter().position(|&b| b == 0)?;
        Some(&s[..n])
    }

    /// Reads the token at `pos`; returns (token, position after it and its payload, payload).
    fn token(&self, pos: usize) -> Result<(u32, usize, Tok<'a>), Error> {
        let t = be32(self.structs, pos).ok_or(Error::Truncated)?;
        let p = pos + 4;
        match t {
            BEGIN_NODE => {
                let rest = self.structs.get(p..).ok_or(Error::Truncated)?;
                let n = rest.iter().position(|&b| b == 0).ok_or(Error::Truncated)?;
                let next = align4(p + n + 1).ok_or(Error::Truncated)?;
                Ok((t, next, Tok::Begin(&rest[..n])))
            }
            PROP => {
                let len = be32(self.structs, p).ok_or(Error::Truncated)? as usize;
                let name_off = be32(self.structs, p + 4).ok_or(Error::Truncated)? as usize;
                let start = p + 8;
                let value = start
                    .checked_add(len)
                    .and_then(|e| self.structs.get(start..e))
                    .ok_or(Error::Truncated)?;
                let name = self.string(name_off).ok_or(Error::Truncated)?;
                let next = align4(start + len).ok_or(Error::Truncated)?;
                Ok((t, next, Tok::Prop(name, value)))
            }
            END_NODE | NOP | END => Ok((t, p, Tok::Other)),
            _ => Err(Error::BadToken),
        }
    }

    /// Finds a node by absolute path ("/", "/chosen", "/pl011@9000000"). A path component
    /// without a unit address also matches a node that has one ("/memory" finds "memory@0").
    pub fn find(&self, path: &str) -> Result<Option<Node>, Error> {
        let mut want: [&[u8]; MAX_DEPTH] = [&[]; MAX_DEPTH];
        for (n, c) in path.split('/').filter(|c| !c.is_empty()).enumerate() {
            *want.get_mut(n).ok_or(Error::TooDeep)? = c.as_bytes();
        }
        let want_len = want.iter().position(|c| c.is_empty()).unwrap_or(MAX_DEPTH);
        // Per depth: does the path so far match, and the cells this node declares.
        let mut matches = [false; MAX_DEPTH + 1];
        let mut cells = [(2u32, 1u32); MAX_DEPTH + 1];
        let mut depth: usize = 0; // number of open nodes
        let mut pos = 0;
        loop {
            let (t, next, tok) = self.token(pos)?;
            match tok {
                Tok::Begin(name) => {
                    if depth > MAX_DEPTH {
                        return Err(Error::TooDeep);
                    }
                    // depth 0 is the root node (empty name).
                    let level = depth; // path components above this node
                    let ok = if level == 0 {
                        true
                    } else {
                        matches[level - 1]
                            && level <= want_len
                            && component_matches(name, want[level - 1])
                    };
                    matches[level] = ok;
                    cells[level] = (2, 1);
                    depth += 1;
                    if ok && level == want_len {
                        let (address_cells, size_cells) =
                            if level == 0 { (2, 1) } else { cells[level - 1] };
                        return Ok(Some(Node {
                            props: next,
                            address_cells,
                            size_cells,
                        }));
                    }
                }
                Tok::Prop(name, value) if depth > 0 => {
                    let v = || be32(value, 0);
                    match name {
                        b"#address-cells" => cells[depth - 1].0 = v().ok_or(Error::Truncated)?,
                        b"#size-cells" => cells[depth - 1].1 = v().ok_or(Error::Truncated)?,
                        _ => {}
                    }
                }
                _ => {}
            }
            match t {
                END_NODE => depth = depth.checked_sub(1).ok_or(Error::BadToken)?,
                END => return Ok(None),
                _ => {}
            }
            pos = next;
        }
    }

    /// A property of `node` (properties come before child nodes in the structure block).
    pub fn prop(&self, node: Node, name: &str) -> Result<Option<&'a [u8]>, Error> {
        let mut pos = node.props;
        loop {
            let (t, next, tok) = self.token(pos)?;
            match tok {
                Tok::Prop(n, v) if n == name.as_bytes() => return Ok(Some(v)),
                Tok::Prop(..) => {}
                _ if t == NOP => {}
                _ => return Ok(None),
            }
            pos = next;
        }
    }

    /// The UART named by `/chosen/stdout-path` (directly or through `/aliases`), if any and
    /// if it is a kind Tindr can drive.
    pub fn stdout_uart(&self) -> Result<Option<(UartNode, &'a str)>, Error> {
        let Some(chosen) = self.find("/chosen")? else {
            return Ok(None);
        };
        let Some(sp) = self
            .prop(chosen, "stdout-path")?
            .or(self.prop(chosen, "linux,stdout-path")?)
        else {
            return Ok(None);
        };
        let Some(sp) = cstr(sp) else { return Ok(None) };
        // "serial0:115200n8" -> "serial0"
        let sp = sp.split(':').next().unwrap_or("");
        let path = if sp.starts_with('/') {
            sp
        } else {
            let Some(aliases) = self.find("/aliases")? else {
                return Ok(None);
            };
            match self.prop(aliases, sp)?.and_then(cstr) {
                Some(p) if p.starts_with('/') => p,
                _ => return Ok(None),
            }
        };
        let Some(node) = self.find(path)? else {
            return Ok(None);
        };
        if let Some(s) = self.prop(node, "status")?.and_then(cstr)
            && s != "okay"
            && s != "ok"
        {
            return Ok(None);
        }
        let Some(compat) = self.prop(node, "compatible")? else {
            return Ok(None);
        };
        let has = |c: &str| compat.split(|&b| b == 0).any(|s| s == c.as_bytes());
        let kind = if has("arm,pl011") || has("arm,sbsa-uart") {
            UartKind::Pl011
        } else if has("ns16550a") || has("ns16550") || has("ns8250") {
            let shift = self
                .prop(node, "reg-shift")?
                .and_then(|v| be32(v, 0))
                .unwrap_or(0);
            UartKind::Ns16550 {
                reg_shift: u8::try_from(shift)
                    .ok()
                    .filter(|&s| s <= 4)
                    .ok_or(Error::BadToken)?,
            }
        } else {
            return Ok(None);
        };
        let Some(reg) = self.prop(node, "reg")? else {
            return Ok(None);
        };
        let base = match node.address_cells {
            1 => u64::from(be32(reg, 0).ok_or(Error::Truncated)?),
            2 => {
                let hi = u64::from(be32(reg, 0).ok_or(Error::Truncated)?);
                let lo = u64::from(be32(reg, 4).ok_or(Error::Truncated)?);
                (hi << 32) | lo
            }
            _ => return Ok(None),
        };
        if base == 0 {
            return Ok(None);
        }
        Ok(Some((UartNode { kind, base }, path)))
    }

    /// Walks every node (root first) and calls `visit`.
    fn walk(&self, mut visit: impl FnMut(Node) -> Result<(), Error>) -> Result<(), Error> {
        let mut cells = [(2u32, 1u32); MAX_DEPTH + 1];
        let mut depth: usize = 0;
        let mut pos = 0;
        loop {
            let (t, next, tok) = self.token(pos)?;
            match tok {
                Tok::Begin(_) => {
                    if depth > MAX_DEPTH {
                        return Err(Error::TooDeep);
                    }
                    let (address_cells, size_cells) =
                        if depth == 0 { (2, 1) } else { cells[depth - 1] };
                    cells[depth] = (2, 1);
                    depth += 1;
                    visit(Node {
                        props: next,
                        address_cells,
                        size_cells,
                    })?;
                }
                Tok::Prop(name, value) if depth > 0 => {
                    let v = || be32(value, 0);
                    match name {
                        b"#address-cells" => cells[depth - 1].0 = v().ok_or(Error::Truncated)?,
                        b"#size-cells" => cells[depth - 1].1 = v().ok_or(Error::Truncated)?,
                        _ => {}
                    }
                }
                _ => {}
            }
            match t {
                END_NODE => depth = depth.checked_sub(1).ok_or(Error::BadToken)?,
                END => return Ok(()),
                _ => {}
            }
            pos = next;
        }
    }

    fn compatible_has(&self, node: Node, want: &str) -> Result<bool, Error> {
        let Some(c) = self.prop(node, "compatible")? else {
            return Ok(false);
        };
        Ok(c.split(|&b| b == 0).any(|s| s == want.as_bytes()))
    }

    /// One `reg` tuple (base, size) at `index`, using the parent cell sizes on `node`.
    pub fn reg_at(&self, node: Node, index: usize) -> Result<Option<Reg>, Error> {
        let Some(raw) = self.prop(node, "reg")? else {
            return Ok(None);
        };
        let step = (node.address_cells + node.size_cells) as usize * 4;
        if step == 0 {
            return Ok(None);
        }
        let off = index.checked_mul(step).ok_or(Error::Truncated)?;
        if off + step > raw.len() {
            return Ok(None);
        }
        let base = cells(raw, node.address_cells, off).ok_or(Error::Truncated)?;
        let size = cells(raw, node.size_cells, off + node.address_cells as usize * 4)
            .ok_or(Error::Truncated)?;
        Ok(Some(Reg { base, size }))
    }

    /// The first ARM GIC that is an interrupt controller (v2 or v3). MSI frames are skipped.
    pub fn interrupt_controller(&self) -> Result<Option<InterruptController>, Error> {
        let mut found = None;
        self.walk(|node| {
            if found.is_some() {
                return Ok(());
            }
            if self.prop(node, "interrupt-controller")?.is_none() {
                return Ok(());
            }
            let kind = if self.compatible_has(node, "arm,gic-v3")?
                || self.compatible_has(node, "arm,gic-v3-lite")?
            {
                GicKind::V3
            } else if self.compatible_has(node, "arm,cortex-a15-gic")?
                || self.compatible_has(node, "arm,cortex-a7-gic")?
                || self.compatible_has(node, "arm,cortex-a9-gic")?
                || self.compatible_has(node, "arm,gic-400")?
                || self.compatible_has(node, "arm,gic-v2")?
            {
                GicKind::V2
            } else {
                return Ok(());
            };
            let Some(gicd) = self.reg_at(node, 0)? else {
                return Ok(());
            };
            let second = self.reg_at(node, 1)?;
            let interrupt_cells = self
                .prop(node, "#interrupt-cells")?
                .and_then(|v| be32(v, 0))
                .unwrap_or(3);
            found = Some(InterruptController {
                kind,
                gicd: gicd.base,
                gicd_size: gicd.size,
                cpu_or_redist: second.map(|r| (r.base, r.size)),
                interrupt_cells,
            });
            Ok(())
        })?;
        Ok(found)
    }

    /// The PSCI conduit named by a `/psci` node (`method = "hvc"` or `"smc"`).
    pub fn psci_method(&self) -> Result<Option<PsciMethod>, Error> {
        let mut found = None;
        self.walk(|node| {
            if found.is_some() {
                return Ok(());
            }
            if !(self.compatible_has(node, "arm,psci-1.0")?
                || self.compatible_has(node, "arm,psci-0.2")?
                || self.compatible_has(node, "arm,psci")?)
            {
                return Ok(());
            }
            let method = self.prop(node, "method")?.and_then(cstr);
            found = match method {
                Some("hvc") => Some(PsciMethod::Hvc),
                Some("smc") => Some(PsciMethod::Smc),
                _ => None,
            };
            Ok(())
        })?;
        Ok(found)
    }

    /// The MPIDR of every enabled CPU node (`device_type = "cpu"`), in tree order.
    /// Returns how many were written to `out`; extra CPUs are ignored.
    pub fn cpu_mpidrs(&self, out: &mut [u64]) -> Result<usize, Error> {
        let mut n = 0usize;
        self.walk(|node| {
            if n >= out.len() {
                return Ok(());
            }
            let is_cpu = self
                .prop(node, "device_type")?
                .and_then(cstr)
                .is_some_and(|s| s == "cpu");
            if !is_cpu {
                return Ok(());
            }
            if let Some(status) = self.prop(node, "status")?.and_then(cstr)
                && status != "okay"
                && status != "ok"
            {
                return Ok(());
            }
            let Some(raw) = self.prop(node, "reg")? else {
                return Ok(());
            };
            let Some(mpidr) = cells(raw, node.address_cells, 0) else {
                return Ok(());
            };
            if !out[..n].contains(&mpidr) {
                out[n] = mpidr;
                n += 1;
            }
            Ok(())
        })?;
        Ok(n)
    }

    /// The ARM generic timer node (`arm,armv8-timer` / `arm,armv7-timer`), if any.
    pub fn arm_timer(&self) -> Result<Option<ArmTimer>, Error> {
        let mut found = None;
        self.walk(|node| {
            if found.is_some() {
                return Ok(());
            }
            if !(self.compatible_has(node, "arm,armv8-timer")?
                || self.compatible_has(node, "arm,armv7-timer")?)
            {
                return Ok(());
            }
            let cells = self
                .prop(node, "#interrupt-cells")?
                .and_then(|v| be32(v, 0))
                .unwrap_or(3)
                .max(1) as usize;
            let mut irqs = [None; 4];
            if let Some(raw) = self.prop(node, "interrupts")? {
                let n = raw.len() / (cells * 4);
                for (i, slot) in irqs.iter_mut().enumerate().take(n) {
                    let off = i * cells * 4;
                    let typ = be32(raw, off).unwrap_or(0);
                    let id = be32(raw, off + 4).unwrap_or(0);
                    // GIC: type 1 is a PPI (GSIV = 16 + id), type 0 is an SPI (GSIV = 32 + id).
                    *slot = Some(match typ {
                        1 => 16 + id,
                        0 => 32 + id,
                        _ => id,
                    });
                }
            }
            let clock_frequency = self
                .prop(node, "clock-frequency")?
                .and_then(|v| be32(v, 0))
                .filter(|&f| f != 0);
            let always_on = self.prop(node, "always-on")?.is_some();
            found = Some(ArmTimer {
                secure_el1: irqs[0],
                non_secure_el1: irqs[1],
                virtual_timer: irqs[2],
                hypervisor: irqs[3],
                clock_frequency,
                always_on,
            });
            Ok(())
        })?;
        Ok(found)
    }
}

enum Tok<'a> {
    Begin(&'a [u8]),
    Prop(&'a [u8], &'a [u8]),
    Other,
}

fn component_matches(name: &[u8], want: &[u8]) -> bool {
    if name == want {
        return true;
    }
    // "memory" matches "memory@0" when the wanted component has no unit address.
    !want.contains(&b'@') && name.split(|&b| b == b'@').next() == Some(want)
}

fn cells(raw: &[u8], n: u32, off: usize) -> Option<u64> {
    match n {
        0 => Some(0),
        1 => Some(u64::from(be32(raw, off)?)),
        2 => {
            let hi = u64::from(be32(raw, off)?);
            let lo = u64::from(be32(raw, off + 4)?);
            Some((hi << 32) | lo)
        }
        _ => None,
    }
}

fn cstr(v: &[u8]) -> Option<&str> {
    let n = v.iter().position(|&b| b == 0).unwrap_or(v.len());
    core::str::from_utf8(&v[..n]).ok()
}

/// Properties that name the console, and equal-length names they are renamed to.
const CONSOLE_PROPS: &[(&[u8], &[u8])] = &[
    (b"stdout-path", b"hidden-path"),
    (b"linux,stdout-path", b"linux,hidden-path"),
];

/// Renames the console properties in `dtb` so no UART is described, without moving
/// any offset or removing the UART node itself. The GIC and timer nodes stay.
pub fn hide_console(dtb: &mut [u8]) -> Result<(), Error> {
    if be32(dtb, 0) != Some(MAGIC) {
        return Err(Error::BadMagic);
    }
    let size = total_size(dtb).ok_or(Error::BadHeader)?;
    if dtb.len() < size {
        return Err(Error::Truncated);
    }
    if Fdt::new(dtb)?.stdout_uart()?.is_none() {
        return Err(Error::NoConsole);
    }
    let off = be32(dtb, 12).ok_or(Error::BadHeader)? as usize;
    let str_size = be32(dtb, 32).ok_or(Error::BadHeader)? as usize;
    let end = off.checked_add(str_size).ok_or(Error::Truncated)?;
    let strings = dtb.get_mut(off..end).ok_or(Error::Truncated)?;
    let mut start = 0;
    while start < strings.len() {
        let rel = strings[start..]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(strings.len() - start);
        let end_s = start + rel;
        for (from, to) in CONSOLE_PROPS {
            if &strings[start..end_s] == *from {
                strings[start..end_s].copy_from_slice(to);
            }
        }
        start = end_s.saturating_add(1);
    }
    if Fdt::new(dtb)?.stdout_uart()?.is_some() {
        return Err(Error::ConsoleRemains);
    }
    Ok(())
}
