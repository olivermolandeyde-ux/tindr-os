// SPDX-License-Identifier: Apache-2.0
//! M17 T2: the AML namespace of a machine (DSDT and SSDTs) built with `zelqa-aml`, and
//! helpers that read device status, hardware ids and resource descriptors from it
//! (ACPI 6.5, 6.3 and 6.4).

use alloc::vec::Vec;

use zelqa_aml::{Error, NameSeg, Namespace, Object, Path, Reference, RegionIo, Value};

use crate::{Acpi, PhysMem};

const STA: NameSeg = NameSeg::new(*b"_STA");
const HID: NameSeg = NameSeg::new(*b"_HID");
const CRS: NameSeg = NameSeg::new(*b"_CRS");
const PRT: NameSeg = NameSeg::new(*b"_PRT");

/// Loads the DSDT (through the FADT) and every SSDT into `ns`, reading the machine
/// through `io` where a table's own code asks. Returns how many Definition Blocks loaded
/// whole. One that stops part way does not stop the ones after it: the first error is
/// returned, and what was parsed stays in `ns`.
pub fn load_namespace<M: PhysMem + ?Sized>(
    acpi: &Acpi<'_, M>,
    ns: &mut Namespace,
    io: &dyn RegionIo,
) -> Result<usize, Error> {
    let mut blocks = 0usize;
    let mut first = None;
    let dsdt = acpi.dsdt();
    let ssdts = acpi.tables().filter(|t| &t.signature() == b"SSDT");
    for table in dsdt.into_iter().chain(ssdts) {
        match ns.load_with(table.body(), io) {
            Ok(()) => blocks += 1,
            Err(e) => first = first.or(Some(e)),
        }
    }
    match first {
        None => Ok(blocks),
        Some(e) => Err(e),
    }
}

/// The hardware id of an evaluated `_HID` value: an EISA id integer decoded to its seven
/// characters (for example `PNP0A08`) or a string id such as `ACPI0007`.
pub fn hardware_id(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::Integer(v) => {
            let id = zelqa_aml::eisa_id(u32::try_from(*v).ok()?);
            let plausible = id
                .iter()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
            plausible.then(|| id.to_vec())
        }
        Value::String(s) | Value::Buffer(s) if s.len() == 7 || s.len() == 8 => Some(s.clone()),
        _ => None,
    }
}

/// True when a device is present and enabled: its `_STA` reports bits 0 and 1. A device
/// without `_STA` is present and enabled (ACPI 6.5, 6.3.7).
pub fn device_present(ns: &Namespace, device: &Path, io: &dyn RegionIo) -> Result<bool, Error> {
    let sta = device.child(STA);
    if ns.lookup(&sta).is_none() {
        return Ok(true);
    }
    let v = ns.evaluate(&sta, io)?.as_integer().ok_or(Error::Type)?;
    Ok(v & 0x03 == 0x03)
}

/// Evaluates `device._HID`, if the device has one.
pub fn device_hardware_id(
    ns: &Namespace,
    device: &Path,
    io: &dyn RegionIo,
) -> Result<Option<Vec<u8>>, Error> {
    let hid = device.child(HID);
    if ns.lookup(&hid).is_none() {
        return Ok(None);
    }
    let value = ns.evaluate(&hid, io)?;
    Ok(hardware_id(&value))
}

/// Evaluates `device._CRS`, if the device has one, and returns its resource template bytes.
pub fn device_resources(
    ns: &Namespace,
    device: &Path,
    io: &dyn RegionIo,
) -> Result<Option<Vec<u8>>, Error> {
    let crs = device.child(CRS);
    if ns.lookup(&crs).is_none() {
        return Ok(None);
    }
    match ns.evaluate(&crs, io)? {
        Value::Buffer(b) => Ok(Some(b)),
        _ => Err(Error::Type),
    }
}

/// The first interrupt number in an ACPI resource template: the first entry of an
/// Extended Interrupt descriptor (tag 0x89).
pub fn first_interrupt(res: &[u8]) -> Option<u32> {
    let mut i = 0usize;
    while i < res.len() {
        let tag = *res.get(i)?;
        if tag == 0x79 {
            break;
        }
        if tag & 0x80 != 0 {
            let len = usize::from(u16::from_le_bytes([*res.get(i + 1)?, *res.get(i + 2)?]));
            let body = res.get(i + 3..i + 3 + len)?;
            if tag & 0x7F == 0x09 && body.len() >= 6 {
                let count = usize::from(body[1]);
                if count > 0 {
                    let b = &body[2..6];
                    return Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                }
            }
            i += 3 + len;
        } else {
            i += 1 + usize::from(tag & 0x07);
        }
    }
    None
}

/// The base and length of the first memory range in an ACPI resource template: fixed
/// 32-bit memory (0x86), 32-bit memory range (0x85) or QWord memory range (0x8A).
pub fn first_memory(res: &[u8]) -> Option<(u64, u64)> {
    let mut i = 0usize;
    while i < res.len() {
        let tag = *res.get(i)?;
        if tag == 0x79 {
            break;
        }
        if tag & 0x80 != 0 {
            let len = usize::from(u16::from_le_bytes([*res.get(i + 1)?, *res.get(i + 2)?]));
            let body = res.get(i + 3..i + 3 + len)?;
            match tag & 0x7F {
                0x06 if body.len() == 9 => {
                    let base = u32::from_le_bytes([body[1], body[2], body[3], body[4]]);
                    let length = u32::from_le_bytes([body[5], body[6], body[7], body[8]]);
                    return Some((u64::from(base), u64::from(length)));
                }
                0x05 if body.len() == 17 => {
                    let base = u32::from_le_bytes([body[1], body[2], body[3], body[4]]);
                    let length = u32::from_le_bytes([body[13], body[14], body[15], body[16]]);
                    return Some((u64::from(base), u64::from(length)));
                }
                0x0A if body.len() == 33 => {
                    let base = u64::from_le_bytes(body[1..9].try_into().ok()?);
                    let length = u64::from_le_bytes(body[25..33].try_into().ok()?);
                    return Some((base, length));
                }
                _ => {}
            }
            i += 3 + len;
        } else {
            let len = usize::from(tag & 0x07);
            let _ = res.get(i + 1..i + 1 + len)?;
            i += 1 + len;
        }
    }
    None
}

/// The first I/O port of an ACPI resource template (Small I/O 0x47 or Fixed I/O 0x4B).
pub fn first_io_port(res: &[u8]) -> Option<u16> {
    crate::aml_scan::first_io_port(res)
}

/// Evaluates `device._PRT` and returns the GSI of the first routing entry: an entry is
/// `Package { address, pin, source, source index }` where `source` is either a GSI
/// number or a link device whose `_CRS` holds an Extended Interrupt descriptor.
pub fn prt_first_gsi(
    ns: &Namespace,
    device: &Path,
    io: &dyn RegionIo,
) -> Result<Option<u32>, Error> {
    prt_find(ns, device, io, None)
}

/// The GSI that `device._PRT` gives interrupt pin `pin` (0 for INTA) of the
/// function in PCI slot `slot`; `None` when no entry names them.
pub fn prt_gsi(
    ns: &Namespace,
    device: &Path,
    io: &dyn RegionIo,
    slot: u8,
    pin: u8,
) -> Result<Option<u32>, Error> {
    prt_find(ns, device, io, Some((slot, pin)))
}

fn prt_find(
    ns: &Namespace,
    device: &Path,
    io: &dyn RegionIo,
    wanted: Option<(u8, u8)>,
) -> Result<Option<u32>, Error> {
    let prt = device.child(PRT);
    if ns.lookup(&prt).is_none() {
        return Ok(None);
    }
    let Value::Package(entries) = ns.evaluate(&prt, io)? else {
        return Err(Error::Type);
    };
    for entry in &entries {
        let Value::Package(fields) = entry else {
            continue;
        };
        if let Some((slot, pin)) = wanted {
            let number = |i: usize| match fields.get(i) {
                Some(Value::Integer(v)) => Some(*v),
                _ => None,
            };
            if number(0).map(|a| a >> 16) != Some(u64::from(slot))
                || number(1) != Some(u64::from(pin))
            {
                continue;
            }
        }
        let Some(source) = fields.get(2) else {
            continue;
        };
        match source {
            Value::Integer(v) => {
                // Source 0 means the source index is the GSI itself.
                let v = match (*v, fields.get(3)) {
                    (0, Some(Value::Integer(index))) => *index,
                    (v, _) => v,
                };
                let g = u32::try_from(v).ok();
                if let Some(g) = g
                    && g != u32::MAX
                {
                    return Ok(Some(g));
                }
            }
            Value::Reference(reference) => {
                let link = match reference {
                    Reference::Name(path) => Some(path.clone()),
                    Reference::Unresolved { scope, name } => ns.resolve(scope, name),
                    _ => None,
                };
                let Some(link) = link else { continue };
                let crs = link.child(CRS);
                if ns.lookup(&crs).is_none() {
                    continue;
                }
                if let Ok(Value::Buffer(buf)) = ns.evaluate(&crs, io)
                    && let Some(g) = first_interrupt(&buf)
                {
                    return Ok(Some(g));
                }
            }
            _ => {}
        }
    }
    Ok(None)
}

/// Every `_HID` string on a present device, for logging.
pub fn device_id_text(id: &[u8]) -> &str {
    core::str::from_utf8(id).unwrap_or("?")
}

/// True when `ns` has a `_CRS` under `device`.
pub fn has_resources(ns: &Namespace, device: &Path) -> bool {
    ns.lookup(&device.child(CRS)).is_some()
}

/// True when `ns` has an `_STA` under `device`.
pub fn has_status(ns: &Namespace, device: &Path) -> bool {
    matches!(
        ns.lookup(&device.child(STA)),
        Some(Object::Name(_) | Object::Method(_))
    )
}
