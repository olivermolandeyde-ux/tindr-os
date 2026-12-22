// SPDX-License-Identifier: Apache-2.0
//! M17 T2: the kernel's ACPI namespace (DSDT and SSDTs through `zelqa-aml`).
//!
//! Loading happens once in `dispatch`, before PCI discovery. The namespace answers device
//! status (`_STA`), hardware ids (`_HID`), resources (`_CRS`) and interrupt routing (`_PRT`).
//! Operation Regions read RAM through the memory map, the HPET registers through the mapped
//! HPET window, PCI configuration space through ECAM, and I/O ports on x86-64. Writes go to
//! I/O ports and PCI configuration space only.

use crate::phys::Identity;
use zelqa_acpi::{Acpi, PhysMem};
use zelqa_aml::{Error, Namespace, Path, RegionIo};
use zelqa_pci::McfgEntry;

/// HPET register window mapped by `paging::firmware_devices`.
const HPET_WINDOW: u64 = 0x1000;

/// The ECAM window the kernel maps: the first MCFG entry and its first 16 buses.
#[derive(Debug, Clone, Copy)]
struct Ecam {
    entry: McfgEntry,
    mapped_buses: u8,
}

/// Byte access for Operation Regions.
#[derive(Debug, Clone, Copy)]
pub struct KernelIo<'a> {
    mem: Identity<'a>,
    ecam: Option<Ecam>,
    hpet: Option<u64>,
}

impl RegionIo for KernelIo<'_> {
    fn read(&self, space: u8, offset: u64) -> Option<u8> {
        match space {
            0 => {
                // SystemMemory: the mapped HPET window first (the firmware memory map can
                // describe it as reserved RAM), then RAM through the UEFI memory map.
                if let Some(base) = self.hpet
                    && offset >= base
                    && offset < base.saturating_add(HPET_WINDOW)
                {
                    // HPET registers only answer 32-bit or wider accesses. Read the aligned
                    // dword that holds this byte and select the byte.
                    let reg = offset & !3;
                    // SAFETY: the HPET window was mapped 1:1 for the kernel by
                    // `paging::firmware_devices`; `reg` is an aligned dword inside it.
                    let word = unsafe { (reg as *const u32).read_volatile() };
                    return Some(((word >> ((offset & 3) * 8)) & 0xFF) as u8);
                }
                self.mem.read(offset, 1).map(|b| b[0])
            }
            1 if crate::arch::HAS_IO_PORTS => {
                let port = u16::try_from(offset).ok()?;
                // SAFETY: the port comes from an ACPI SystemIO Operation Region in firmware
                // tables; this reads one byte from it.
                Some(unsafe { crate::arch::inb(port) })
            }
            _ => None,
        }
    }

    fn write(&self, space: u8, offset: u64, value: u8) -> bool {
        if space == 1 && crate::arch::HAS_IO_PORTS {
            let Ok(port) = u16::try_from(offset) else {
                return false;
            };
            // SAFETY: the port comes from an ACPI SystemIO Operation Region in firmware
            // tables; this writes one byte to it.
            unsafe { crate::arch::outb(port, value) };
            true
        } else {
            false
        }
    }

    fn read_pci(&self, bus: u8, device: u8, function: u8, register: u16) -> Option<u8> {
        let ecam = self.ecam?;
        if bus.checked_sub(ecam.entry.start_bus)? >= ecam.mapped_buses {
            return None;
        }
        let aligned = register & !3;
        let addr = zelqa_pci::ecam_address(&ecam.entry, bus, device, function, aligned).ok()?;
        // SAFETY: the ECAM window is identity-mapped for the mapped buses by
        // `paging::firmware_devices`, and the address is inside one aligned config dword.
        Some(unsafe { ((addr + u64::from(register & 3)) as *const u8).read_volatile() })
    }

    fn write_pci(&self, bus: u8, device: u8, function: u8, register: u16, value: u8) -> bool {
        let Some(ecam) = self.ecam else {
            return false;
        };
        let Some(rel) = bus.checked_sub(ecam.entry.start_bus) else {
            return false;
        };
        if rel >= ecam.mapped_buses {
            return false;
        }
        let aligned = register & !3;
        let Ok(addr) = zelqa_pci::ecam_address(&ecam.entry, bus, device, function, aligned) else {
            return false;
        };
        // SAFETY: as in `read_pci`; the address is inside one aligned config dword.
        unsafe { ((addr + u64::from(register & 3)) as *mut u8).write_volatile(value) };
        true
    }
}

/// A loaded ACPI namespace and its Operation Region access.
#[derive(Debug)]
pub struct Aml<'a> {
    ns: Namespace,
    io: KernelIo<'a>,
    load_error: Option<Error>,
}

impl<'a> Aml<'a> {
    pub fn namespace(&self) -> &Namespace {
        &self.ns
    }

    pub fn io(&self) -> &dyn RegionIo {
        &self.io
    }

    /// The AML load error, when loading stopped early.
    pub fn load_error(&self) -> Option<Error> {
        self.load_error
    }

    /// The first present device with the hardware id of a PCI host bridge.
    pub fn pci_host(&self) -> Option<Path> {
        for dev in self.ns.devices() {
            let Ok(true) = zelqa_acpi::aml::device_present(&self.ns, &dev, &self.io) else {
                continue;
            };
            let Ok(Some(hid)) = zelqa_acpi::aml::device_hardware_id(&self.ns, &dev, &self.io)
            else {
                continue;
            };
            if hid == b"PNP0A08" || hid == b"PNP0A03" {
                return Some(dev);
            }
        }
        None
    }

    /// The GSI the host bridge's `_PRT` gives pin `pin` (0 for INTA) of `slot`.
    pub fn pci_gsi(&self, slot: u8, pin: u8) -> Option<u32> {
        let host = self.pci_host()?;
        zelqa_acpi::aml::prt_gsi(&self.ns, &host, &self.io, slot, pin)
            .ok()
            .flatten()
    }

    /// The GSI of the first PCI INTx routing entry in the host bridge's `_PRT`.
    pub fn intx_base(&self) -> Option<u32> {
        let host = self.pci_host()?;
        zelqa_acpi::aml::prt_first_gsi(&self.ns, &host, &self.io)
            .ok()
            .flatten()
    }
}

/// Loads the AML namespace from the DSDT and every SSDT. Returns `None` when there is no
/// ACPI, or when not even the root scope loaded.
pub fn load<'a>(acpi: Option<&Acpi<'_, Identity<'a>>>, mem: Identity<'a>) -> Option<Aml<'a>> {
    let acpi = acpi?;
    let mut ns = Namespace::new();
    let load_error = match zelqa_acpi::aml::load_namespace(acpi, &mut ns) {
        Ok(blocks) => {
            crate::kprintln!(
                "acpi-aml: {blocks} definition blocks, {} objects",
                ns.object_count()
            );
            None
        }
        Err(e) => {
            crate::kprintln!(
                "acpi-aml: load stopped ({e:?}) after {} objects",
                ns.object_count()
            );
            Some(e)
        }
    };
    let ecam = acpi
        .mcfg()
        .and_then(|m| m.entries().next())
        .map(|entry| Ecam {
            mapped_buses: (u64::from(entry.end_bus) - u64::from(entry.start_bus) + 1).min(16) as u8,
            entry,
        });
    let hpet = acpi
        .hpet()
        .filter(|h| h.address.space == 0 && h.address.address != 0)
        .map(|h| h.address.address);
    (ns.object_count() > 1).then_some(Aml {
        ns,
        io: KernelIo { mem, ecam, hpet },
        load_error,
    })
}

/// `test=acpi`: proves the kernel loaded the machine's AML, reads device status, hardware
/// ids and resources, and routes PCI interrupts from `_PRT`.
pub fn test(
    acpi: Option<&Acpi<'_, Identity<'_>>>,
    aml: Option<&Aml<'_>>,
) -> Result<(), &'static str> {
    acpi.ok_or("no ACPI tables")?;
    let aml = aml.ok_or("no ACPI namespace")?;
    if let Some(e) = aml.load_error() {
        crate::kprintln!("acpi-aml: load error {e:?}");
        return Err("the DSDT or an SSDT did not load cleanly");
    }
    let ns = aml.namespace();
    let io = aml.io();
    let devices = ns.devices();
    if devices.len() < 2 {
        return Err("fewer than two ACPI devices in the namespace");
    }
    crate::kprintln!(
        "acpi-aml: {} objects, {} devices",
        ns.object_count(),
        devices.len()
    );

    let mut present = 0usize;
    let mut with_hid = 0usize;
    let mut host: Option<Path> = None;
    let mut uart: Option<Path> = None;
    let mut kbd = false;
    let mut mouse = false;
    let mut cpus = 0usize;
    for dev in &devices {
        let is_present = match zelqa_acpi::aml::device_present(ns, dev, io) {
            Ok(v) => v,
            Err(e) => {
                crate::kprintln!("acpi-aml: {dev} _STA failed: {e:?}");
                return Err("a device _STA did not evaluate");
            }
        };
        if !is_present {
            crate::kprintln!("acpi-aml: {dev} not present");
            continue;
        }
        present += 1;
        let hid = match zelqa_acpi::aml::device_hardware_id(ns, dev, io) {
            Ok(v) => v,
            Err(e) => {
                crate::kprintln!("acpi-aml: {dev} _HID failed: {e:?}");
                return Err("a device _HID did not evaluate");
            }
        };
        let Some(hid) = hid else {
            continue;
        };
        with_hid += 1;
        crate::kprintln!("acpi-aml: {dev} {}", zelqa_acpi::aml::device_id_text(&hid));
        if hid == b"PNP0A08" || hid == b"PNP0A03" {
            host = Some(dev.clone());
        }
        if cfg!(target_arch = "x86_64") {
            if hid == b"PNP0501" {
                uart = Some(dev.clone());
            }
            if hid == b"PNP0303" {
                kbd = true;
            }
            if hid == b"PNP0F13" {
                mouse = true;
            }
        } else {
            if hid == b"ARMH0011" {
                uart = Some(dev.clone());
            }
            if hid == b"ACPI0007" {
                cpus += 1;
            }
        }
    }
    if present < 2 {
        return Err("fewer than two present ACPI devices");
    }
    if with_hid == 0 {
        return Err("no present device has a _HID");
    }
    check_resources(ns, io)?;

    // PCI host bridge: present with a non-empty _CRS and a _PRT we can route from.
    let host = host.ok_or("no present PCI host bridge (PNP0A08/PNP0A03)")?;
    let res = zelqa_acpi::aml::device_resources(ns, &host, io)
        .map_err(|_| "the PCI host bridge _CRS did not evaluate")?
        .ok_or("the PCI host bridge has no _CRS")?;
    if res.is_empty() {
        return Err("the PCI host bridge _CRS is empty");
    }
    crate::kprintln!(
        "acpi-aml: {host} _CRS {} bytes, I/O {:x?}, memory {:x?}",
        res.len(),
        zelqa_acpi::aml::first_io_port(&res),
        zelqa_acpi::aml::first_memory(&res)
    );
    let gsi = match zelqa_acpi::aml::prt_first_gsi(ns, &host, io) {
        Ok(Some(g)) => g,
        Ok(None) => return Err("the PCI host bridge _PRT has no GSI"),
        Err(e) => {
            crate::kprintln!("acpi-aml: {host} _PRT failed: {e:?}");
            return Err("the PCI host bridge _PRT did not evaluate");
        }
    };
    let expected_gsi = if cfg!(target_arch = "x86_64") { 10 } else { 35 };
    crate::kprintln!("acpi-aml: {host} _PRT first GSI {gsi} (expected {expected_gsi})");
    if gsi != expected_gsi {
        return Err("the PCI _PRT GSI is not the machine's link routing");
    }
    if crate::devices::intx_base() != Some(gsi) {
        return Err("the PCI device table did not take the _PRT GSI");
    }

    // The console UART described by the namespace matches the machine's UART.
    let uart = uart.ok_or("no UART device in the ACPI namespace")?;
    let res = zelqa_acpi::aml::device_resources(ns, &uart, io)
        .map_err(|_| "the UART _CRS did not evaluate")?
        .ok_or("the UART has no _CRS")?;
    if cfg!(target_arch = "x86_64") {
        let port = zelqa_acpi::aml::first_io_port(&res).ok_or("COM _CRS has no I/O port")?;
        crate::kprintln!("acpi-aml: {uart} _CRS I/O port {port:#x}");
        if port != 0x3f8 {
            return Err("the 16550 COM port is not at I/O port 0x3F8");
        }
        if !kbd {
            return Err("no present PNP0303 keyboard device");
        }
        if !mouse {
            return Err("no present PNP0F13 mouse device");
        }
    } else {
        let (base, len) =
            zelqa_acpi::aml::first_memory(&res).ok_or("COM _CRS has no memory range")?;
        crate::kprintln!("acpi-aml: {uart} _CRS memory {base:#x} length {len:#x}");
        if base != 0x0900_0000 || len == 0 {
            return Err("the PL011 COM port is not at 0x0900_0000");
        }
        if cpus != 4 {
            return Err("expected four present ACPI0007 CPU devices");
        }
    }
    Ok(())
}

/// Evaluates `_CRS` of every device that has both `_STA` and `_CRS`, so a broken resource
/// method is caught even on devices the test does not inspect.
fn check_resources(ns: &Namespace, io: &dyn RegionIo) -> Result<(), &'static str> {
    let mut count = 0usize;
    for dev in ns.devices() {
        if !zelqa_acpi::aml::has_resources(ns, &dev) || !zelqa_acpi::aml::has_status(ns, &dev) {
            continue;
        }
        let res = zelqa_acpi::aml::device_resources(ns, &dev, io);
        match res {
            Ok(Some(_)) => count += 1,
            Ok(None) => {}
            Err(e) => {
                crate::kprintln!("acpi-aml: {dev} _CRS failed: {e:?}");
                return Err("a device _CRS did not evaluate");
            }
        }
    }
    crate::kprintln!("acpi-aml: {count} devices with _STA and _CRS");
    Ok(())
}
