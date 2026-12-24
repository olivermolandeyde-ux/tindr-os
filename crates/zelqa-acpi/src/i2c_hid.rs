// SPDX-License-Identifier: Apache-2.0
//! Finds what hangs on an I2C bus and speaks HID, which is what the touchpad of most
//! laptops of today does (ACPI 6.5, chapter 6; HID over I2C Protocol Specification 1.0).
//! Nothing about such a part can be asked of the part itself: the ACPI namespace says
//! which controller it hangs on, at what address, and in which register it describes
//! itself.

use alloc::vec;
use alloc::vec::Vec;
use zelqa_aml::{Namespace, Path, Reading, RegionIo, Value};

/// One HID part on an I2C bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct I2cHid {
    /// Device and function of the controller it hangs on, on PCI bus 0.
    pub controller: (u8, u8),
    /// Its address on the bus.
    pub address: u16,
    /// The register its HID descriptor is read from.
    pub hid_register: u16,
    /// Bits a second.
    pub speed: u32,
    /// The clock's high and low counts and the data hold time the board was made with,
    /// for the controller to use; `None` when the tables say nothing.
    pub timing: Option<(u16, u16, u16)>,
}

/// The id every HID-over-I2C part answers to.
const PROTOCOL: &[u8] = b"PNP0C50";
/// 3CDFF6F7-4267-4555-AD05-B30A3D8938DE, the `_DSM` that gives the descriptor register.
const DSM: [u8; 16] = [
    0xf7, 0xf6, 0xdf, 0x3c, 0x67, 0x42, 0x55, 0x45, 0xad, 0x05, 0xb3, 0x0a, 0x3d, 0x89, 0x38, 0xde,
];
/// What firmware is told the system is. Tables that do not hear of a recent one describe
/// their hardware the old way, without the bus address. (`\OSYS`, as PC firmware names
/// it; the value stands for Windows 8 and later.)
const SYSTEM_YEAR: u64 = 2015;

/// Every HID-over-I2C part the namespace describes as present. A part whose description
/// cannot be read is left out: that costs the machine one input device, never more.
pub fn i2c_hid_devices(ns: &Namespace, io: &dyn RegionIo) -> Vec<I2cHid> {
    // Methods that ready a part may also reach for pins and power: they see the machine
    // and change nothing of it.
    let io = Reading(io);
    ns.devices()
        .iter()
        .filter(|device| speaks_hid(ns, device, &io))
        .filter_map(|device| describe(ns, device, &io))
        .collect()
}

fn child(device: &Path, name: &str) -> Option<Path> {
    Path::parse(&alloc::format!("{device}.{name}"))
}

fn speaks_hid(ns: &Namespace, device: &Path, io: &dyn RegionIo) -> bool {
    let is = |value: &Value| crate::aml::hardware_id(value).is_some_and(|id| id == PROTOCOL);
    ["_CID", "_HID"].iter().any(|name| {
        child(device, name)
            .filter(|path| ns.lookup(path).is_some())
            .and_then(|path| ns.evaluate(&path, io).ok())
            .is_some_and(|value| match &value {
                Value::Package(ids) => ids.iter().any(is),
                one => is(one),
            })
    })
}

fn describe(ns: &Namespace, device: &Path, io: &dyn RegionIo) -> Option<I2cHid> {
    let calls = [
        (child(device, "_INI")?, vec![]),
        (child(device, "_STA")?, vec![]),
        (child(device, "_CRS")?, vec![]),
        (
            child(device, "_DSM")?,
            vec![
                Value::Buffer(DSM.to_vec()),
                Value::Integer(1),
                Value::Integer(1),
                Value::Package(vec![]),
            ],
        ),
    ];
    let known: Vec<(Path, Value)> = Path::parse("\\OSYS")
        .map(|path| (path, Value::Integer(SYSTEM_YEAR)))
        .into_iter()
        .collect();
    let mut answers = ns.evaluate_in_turn(&known, &calls, io).into_iter();
    // `_INI` may stop half way on what the interpreter does not know; what it stored
    // until then stays.
    let _ = answers.next()?;
    let status = answers.next()?;
    let resources = answers.next()?.ok()?;
    let register = answers.next()?.ok()?.as_integer()?;
    // A device without `_STA` is present.
    if status
        .ok()
        .and_then(|v| v.as_integer())
        .is_some_and(|s| s & 1 == 0)
    {
        return None;
    }
    let Value::Buffer(resources) = resources else {
        return None;
    };
    let bus = serial_bus(&resources)?;
    let controller = Path::parse(core::str::from_utf8(bus.source).ok()?)?;
    let at = ns
        .evaluate(&child(&controller, "_ADR")?, io)
        .ok()?
        .as_integer()?;
    // Fast mode and standard mode have their timing in two methods.
    let method = if bus.speed > 100_000 { "FMCN" } else { "SSCN" };
    let timing = child(&controller, method)
        .and_then(|path| {
            let calls = [(path, vec![])];
            ns.evaluate_in_turn(&[], &calls, io).pop()?.ok()
        })
        .and_then(|value| {
            let Value::Package(counts) = value else {
                return None;
            };
            let count = |i: usize| u16::try_from(counts.get(i)?.as_integer()?).ok();
            Some((count(0)?, count(1)?, count(2)?)).filter(|t| t.0 != 0 && t.1 != 0)
        });
    Some(I2cHid {
        controller: (
            u8::try_from(at >> 16).ok().filter(|d| *d < 32)?,
            u8::try_from(at & 0xffff).ok().filter(|f| *f < 8)?,
        ),
        address: bus.address,
        hid_register: u16::try_from(register).ok()?,
        speed: bus.speed,
        timing,
    })
}

struct SerialBus<'a> {
    address: u16,
    speed: u32,
    /// The namespace path of the controller.
    source: &'a [u8],
}

/// The I2C connection in a resource template.
fn serial_bus(mut resources: &[u8]) -> Option<SerialBus<'_>> {
    loop {
        let &tag = resources.first()?;
        let length = if tag & 0x80 != 0 {
            3 + usize::from(u16::from_le_bytes([*resources.get(1)?, *resources.get(2)?]))
        } else {
            1 + usize::from(tag & 7)
        };
        let item = resources.get(..length)?;
        // The end tag.
        if tag & 0xf8 == 0x78 {
            return None;
        }
        // Serial bus connection (0x8E) of kind 1, I2C.
        if tag == 0x8e && item.get(5) == Some(&1) {
            let data = usize::from(u16::from_le_bytes([*item.get(10)?, *item.get(11)?]));
            let speed = u32::from_le_bytes(item.get(12..16)?.try_into().ok()?);
            let address = u16::from_le_bytes([*item.get(16)?, *item.get(17)?]);
            let source = item.get(12 + data..)?.split(|b| *b == 0).next()?;
            return Some(SerialBus {
                address,
                speed,
                source,
            });
        }
        resources = &resources[length..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zelqa_aml::NoIo;

    fn length(body: usize) -> Vec<u8> {
        // Two bytes of length hold all the tables below need.
        let total = body + 2;
        vec![0x40 | (total & 0x0f) as u8, (total >> 4) as u8]
    }

    fn block(op: &[u8], body: &[u8]) -> Vec<u8> {
        [op, &length(body.len()), body].concat()
    }

    fn string(text: &str) -> Vec<u8> {
        [&[0x0d], text.as_bytes(), &[0]].concat()
    }

    fn dword(value: u32) -> Vec<u8> {
        [&[0x0c][..], &value.to_le_bytes()].concat()
    }

    fn name(name: &str, value: &[u8]) -> Vec<u8> {
        [&[0x08], name.as_bytes(), value].concat()
    }

    fn method(name: &str, args: u8, body: &[u8]) -> Vec<u8> {
        block(&[0x14], &[name.as_bytes(), &[args], body].concat())
    }

    fn buffer(bytes: &[u8]) -> Vec<u8> {
        block(&[0x11], &[&dword(bytes.len() as u32)[..], bytes].concat())
    }

    /// An I2C serial bus descriptor and the end tag.
    fn connection(address: u16, speed: u32, controller: &str) -> Vec<u8> {
        let mut data = vec![2, 0, 1, 2, 0, 0, 1, 6, 0];
        data.extend_from_slice(&speed.to_le_bytes());
        data.extend_from_slice(&address.to_le_bytes());
        data.extend_from_slice(controller.as_bytes());
        data.push(0);
        let mut out = vec![0x8e];
        out.extend_from_slice(&(data.len() as u16).to_le_bytes());
        out.extend(data);
        out.extend([0x79, 0]);
        out
    }

    /// A controller at device 0x15, with a touchpad that answers only a system it knows
    /// to be recent, as PC tables do.
    fn tables(status: u32) -> Namespace {
        // Return (Package () { 0x65, 0xCA, 0 })
        let counts = [
            &[0xa4][..],
            &block(&[0x12], &[3, 0x0a, 0x65, 0x0a, 0xca, 0x00]),
        ]
        .concat();
        let old = [&[0xa4][..], &buffer(&[0x79, 0])].concat();
        let new = [&[0xa4][..], &buffer(&connection(0x2c, 400_000, "\\I2C0"))].concat();
        // If (LLess (OSYS, 2012)) { old }
        let crs = [
            block(
                &[0xa0],
                &[&[0x95][..], b"OSYS", &dword(2012), &old].concat(),
            ),
            new,
        ]
        .concat();
        let pad = [
            name("_CID", &string("PNP0C50")),
            name("_STA", &dword(status)),
            method("_CRS", 0, &crs),
            method("_DSM", 4, &[0xa4, 0x0a, 0x20]),
        ]
        .concat();
        let controller = [
            name("_ADR", &dword(0x0015_0000)),
            method("FMCN", 0, &counts),
            block(&[0x5b, 0x82], &[&b"TPD0"[..], &pad].concat()),
        ]
        .concat();
        let aml = [
            name("OSYS", &dword(0)),
            block(&[0x5b, 0x82], &[&b"I2C0"[..], &controller].concat()),
        ]
        .concat();
        let mut ns = Namespace::new();
        ns.load_with(&aml, &NoIo).expect("the test tables load");
        ns
    }

    #[test]
    fn a_touchpad_is_found_with_all_a_driver_needs() {
        assert_eq!(
            i2c_hid_devices(&tables(0x0f), &NoIo),
            [I2cHid {
                controller: (0x15, 0),
                address: 0x2c,
                hid_register: 0x20,
                speed: 400_000,
                timing: Some((0x65, 0xca, 0)),
            }]
        );
    }

    #[test]
    fn a_part_that_says_it_is_absent_is_left_out() {
        assert_eq!(i2c_hid_devices(&tables(0), &NoIo), []);
    }

    #[test]
    fn a_resource_template_cut_short_gives_nothing() {
        let whole = connection(0x2c, 400_000, "\\I2C0");
        for end in 0..whole.len() - 3 {
            // Never a panic, whatever is missing.
            let _ = serial_bus(&whole[..end]);
        }
        assert!(serial_bus(&whole[..10]).is_none());
        assert_eq!(serial_bus(&whole).map(|b| b.address), Some(0x2c));
    }
}
