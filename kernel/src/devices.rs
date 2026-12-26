// SPDX-License-Identifier: Apache-2.0
//! PCI device objects: one per PCI function, discovered from the ACPI MCFG
//! table and ECAM (M7 T3, D90).
//!
//! A Task opens a device through its ledger handle. The kernel maps one BAR
//! window into the Task on request, binds the device's interrupt to a Gate and
//! hands out physically contiguous, zeroed DMA pages. All state is tied to the
//! Task that owns the device: [`cleanup_task`] releases ownership, IRQ
//! bindings, MMIO mappings and DMA frames when the Task dies (T4).

use crate::memory;
use crate::paging;
use crate::sync::IrqSpinLock;
use core::ptr;
use zelqa_paging::{Flags, PAGE_4K};
use zelqa_sched::{
    ERR_BAD_HANDLE, ERR_BUSY, ERR_DENIED, ERR_FAULT, ERR_NOMEM, ERR_NOT_FOUND, ERR_TOO_BIG,
};

/// Most PCI functions the kernel tracks.
pub const MAX_DEVICES: usize = 96;
/// Bytes in one `SYS_DEV_LIST` record.
pub const DEV_RECORD_BYTES: usize = 64;
/// Standard PCI BARs per function.
pub const MAX_BARS: usize = 6;
/// Mappings (MMIO windows and DMA regions) one Task may hold.
pub const MAX_TASK_MAPS: usize = 64;
/// Largest single DMA allocation, in 4 KiB pages (1 MiB).
pub const MAX_DMA_PAGES: u64 = 256;
/// Matches the kernel Task table size.
const MAX_TASKS: usize = 32;
/// Only the first buses of an MCFG entry are scanned and mapped. Firmware
/// tables on the supported machines put every device on the root bus.
pub const MAX_ECAM_BUSES: u64 = 16;
/// User virtual window for device MMIO and DMA mappings: the free tail of the
/// user span above the per-Task heap.
pub const EXTRA_VA_BASE: u64 = paging::USER_BASE + 0xC0_0000;
const EXTRA_VA_LIMIT: u64 = paging::USER_BASE + 0x200_0000;

/// A decoded base address register.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bar {
    pub base: u64,
    pub size: u64,
    pub io: bool,
}

#[derive(Clone, Copy, Debug)]
struct Dev {
    live: bool,
    cfg: u64,
    segment: u16,
    bus: u8,
    dev: u8,
    func: u8,
    vendor: u16,
    device: u16,
    class: u8,
    subclass: u8,
    prog_if: u8,
    bars: [Bar; MAX_BARS],
    owner: Option<u32>,
    irq_gate: Option<u32>,
    irq_line: Option<u32>,
    /// The second interrupt of the keyboard controller, which has one for the pointer.
    irq_line2: Option<u32>,
    /// Its own interrupt has come at least once, so its routing is known to work.
    heard: bool,
    /// What the `_PRT` routes this function's interrupt pin to.
    prt_gsi: Option<u32>,
    /// What the kernel has to tell the driver of a device that has no BARs, in their place.
    note: [u64; 3],
}

const EMPTY_DEV: Dev = Dev {
    live: false,
    cfg: 0,
    segment: 0,
    bus: 0,
    dev: 0,
    func: 0,
    vendor: 0,
    device: 0,
    class: 0,
    subclass: 0,
    prog_if: 0,
    bars: [Bar {
        base: 0,
        size: 0,
        io: false,
    }; MAX_BARS],
    owner: None,
    irq_gate: None,
    irq_line: None,
    irq_line2: None,
    heard: false,
    prt_gsi: None,
    note: [0; 3],
};

#[derive(Clone, Copy, Debug)]
struct Map {
    live: bool,
    /// Device index of an MMIO window; unused for DMA.
    device: u32,
    va: u64,
    size: u64,
    /// Physical base of a DMA allocation, or 0 for an MMIO window.
    dma_pa: u64,
    dma_pages: u64,
}

const EMPTY_MAP: Map = Map {
    live: false,
    device: 0,
    va: 0,
    size: 0,
    dma_pa: 0,
    dma_pages: 0,
};

#[derive(Clone, Copy, Debug)]
struct TaskAllocs {
    next_va: u64,
    maps: [Map; MAX_TASK_MAPS],
}

const EMPTY_ALLOCS: TaskAllocs = TaskAllocs {
    next_va: EXTRA_VA_BASE,
    maps: [EMPTY_MAP; MAX_TASK_MAPS],
};

struct State {
    devs: [Dev; MAX_DEVICES],
    count: usize,
    allocs: [TaskAllocs; MAX_TASKS],
    /// First PCI INTx GSI from the ACPI _PRT link device GSI0 (``None`` when
    /// the firmware programmed PCI interrupt-line itself, as on x86-64).
    intx_base: Option<u32>,
}

impl State {
    const fn empty() -> Self {
        Self {
            devs: [EMPTY_DEV; MAX_DEVICES],
            count: 0,
            allocs: [EMPTY_ALLOCS; MAX_TASKS],
            intx_base: None,
        }
    }
}

static DEV: IrqSpinLock<State> = IrqSpinLock::new(State::empty());

fn cfg_read32(addr: u64) -> u32 {
    // SAFETY: `addr` is inside the firmware-described ECAM window, which paging
    // mapped as device memory at the identity and direct-map addresses.
    unsafe { ptr::read_volatile(paging::kpa(addr) as *const u32) }
}

fn cfg_write32(addr: u64, value: u32) {
    // SAFETY: same as `cfg_read32`; the write goes to one config dword.
    unsafe { ptr::write_volatile(paging::kpa(addr) as *mut u32, value) }
}

/// Reads the BARs of one function by writing all-ones masks and restoring the
/// original values. Memory and I/O decode are turned off while probing.
fn probe_bars(cfg: u64) -> [Bar; MAX_BARS] {
    let mut bars = [Bar::default(); MAX_BARS];
    let header = (cfg_read32(cfg + 0x0c) as u8) & 0x7f;
    if header != 0 {
        return bars;
    }
    let saved_cmd = cfg_read32(cfg + 0x04) & 0xffff;
    cfg_write32(cfg + 0x04, saved_cmd & !0x3);
    let mut i = 0usize;
    while i < MAX_BARS {
        let off = 0x10 + (i as u64) * 4;
        let lo = cfg_read32(cfg + off);
        if lo == 0 {
            i += 1;
            continue;
        }
        let io = lo & 1 != 0;
        let kind = (lo >> 1) & 3;
        if !io && (kind == 1 || kind == 3) {
            i += 1;
            continue;
        }
        let is_64 = !io && kind == 2;
        let hi = if is_64 && i + 1 < MAX_BARS {
            cfg_read32(cfg + off + 4)
        } else {
            0
        };
        cfg_write32(cfg + off, 0xffff_ffff);
        if is_64 && i + 1 < MAX_BARS {
            cfg_write32(cfg + off + 4, 0xffff_ffff);
        }
        let lo_mask = cfg_read32(cfg + off);
        let hi_mask = if is_64 && i + 1 < MAX_BARS {
            cfg_read32(cfg + off + 4)
        } else {
            0
        };
        if is_64 && i + 1 < MAX_BARS {
            cfg_write32(cfg + off + 4, hi);
        }
        cfg_write32(cfg + off, lo);
        let decoded = if is_64 {
            zelqa_pci::bar_base(lo, Some(hi))
                .ok()
                .flatten()
                .zip(zelqa_pci::bar_size(lo_mask, Some(hi_mask)).ok())
        } else {
            zelqa_pci::bar_base(lo, None)
                .ok()
                .flatten()
                .zip(zelqa_pci::bar_size(lo_mask, None).ok())
        };
        if let Some((base, size)) = decoded
            && size != 0
        {
            bars[i] = Bar {
                base: base.base,
                size,
                io: base.io,
            };
        }
        i += if is_64 { 2 } else { 1 };
    }
    cfg_write32(cfg + 0x04, saved_cmd);
    bars
}

/// Scans the MCFG-described ECAM space and builds the device table. Returns the
/// number of PCI functions found.
pub fn init(
    acpi: Option<&zelqa_acpi::Acpi<'_, crate::phys::Identity<'_>>>,
    aml: Option<&crate::acpi_aml::Aml<'_>>,
) -> usize {
    let mut st = DEV.lock();
    st.count = 0;
    let Some(acpi) = acpi else {
        return 0;
    };
    st.intx_base = aml.and_then(|a| a.intx_base());
    if let Some(base) = st.intx_base {
        crate::kprintln!("pci: INTx GSI base {base} from ACPI _PRT");
    }
    let Some(mcfg) = acpi.mcfg() else {
        crate::kprintln!("pci: ACPI has no valid MCFG table");
        return 0;
    };
    crate::kprintln!("pci: MCFG has {} entries", mcfg.len());
    for entry in mcfg.entries() {
        crate::kprintln!(
            "pci: ECAM base {:#x} segment {} buses {}..={}",
            entry.base,
            entry.segment,
            entry.start_bus,
            entry.end_bus
        );
        let span = (u64::from(entry.end_bus) - u64::from(entry.start_bus) + 1).min(MAX_ECAM_BUSES);
        for bus_off in 0..span {
            let bus = entry.start_bus + bus_off as u8;
            for dev in 0..32u8 {
                let mut multifunction = false;
                for func in 0..8u8 {
                    if func > 0 && !multifunction {
                        break;
                    }
                    let Ok(cfg) = zelqa_pci::ecam_address(&entry, bus, dev, func, 0) else {
                        continue;
                    };
                    let vd = cfg_read32(cfg);
                    if vd == 0xffff_ffff || vd & 0xffff == 0xffff {
                        continue;
                    }
                    // The header type is the third byte: the fourth is the self test.
                    let header = cfg_read32(cfg + 0x0c).to_le_bytes()[2];
                    if func == 0 {
                        multifunction = header & 0x80 != 0;
                    }
                    let at = st.count;
                    if at >= MAX_DEVICES {
                        return at;
                    }
                    let class = cfg_read32(cfg + 0x08);
                    st.devs[at] = Dev {
                        live: true,
                        cfg,
                        segment: entry.segment,
                        bus,
                        dev,
                        func,
                        vendor: (vd & 0xffff) as u16,
                        device: (vd >> 16) as u16,
                        class: (class >> 24) as u8,
                        subclass: (class >> 16) as u8,
                        prog_if: (class >> 8) as u8,
                        bars: probe_bars(cfg),
                        owner: None,
                        irq_gate: None,
                        irq_line: None,
                        irq_line2: None,
                        heard: false,
                        // Only the root bus is in the host bridge's own `_PRT`.
                        prt_gsi: match cfg_read32(cfg + 0x3c).to_le_bytes()[1] {
                            pin @ 1..=4 if bus == entry.start_bus => {
                                aml.and_then(|a| a.pci_gsi(dev, pin - 1))
                            }
                            _ => None,
                        },
                        note: [0; 3],
                    };
                    st.count = at + 1;
                }
            }
        }
    }
    // In a diagnostic start every function is named, so that a photograph of the screen
    // says what a machine has, also what no driver is for. Bus, device and function;
    // ids; class.
    let listed = if crate::diag_mode() { st.count } else { 0 };
    for four in st.devs[..listed].chunks(4) {
        crate::kprintln!("pci: {}", Named(four));
    }
    // Where the functions of the first bus were put, for the same photograph.
    for d in st.devs[..listed].iter().filter(|d| d.bus == 0) {
        if let Some(bar) = d.bars.iter().find(|b| b.size != 0 && !b.io) {
            crate::kprintln!(
                "pci: 00:{:02x}.{} at {:#x} size {:#x}",
                d.dev,
                d.func,
                bar.base,
                bar.size
            );
        }
    }
    st.count
}

struct Named<'a>(&'a [Dev]);

impl core::fmt::Display for Named<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for d in self.0 {
            write!(
                f,
                "{:02x}:{:02x}.{} {:04x}:{:04x} {:02x}{:02x}  ",
                d.bus, d.dev, d.func, d.vendor, d.device, d.class, d.subclass
            )?;
        }
        Ok(())
    }
}

/// The ids the keyboard controller of a PC is listed by. It is not a PCI function (it has
/// no configuration space, `cfg` 0), and is found by asking its status port.
pub const I8042: (u16, u16) = (0x5a51, 0x8042);

/// The ids a HID part on an I2C bus is listed by. It is not a PCI function either: bus,
/// device and function are those of the controller it hangs on, and in the place of the
/// BAR sizes stand its address on the bus with the register of its HID descriptor, the
/// bus speed, and the clock counts (0 when the firmware gives none).
pub const I2C_HID: (u16, u16) = (0x5a51, 0x0c50);

/// Lists the HID-over-I2C parts the ACPI namespace describes, after the PCI functions.
pub fn add_i2c_hid(aml: Option<&crate::acpi_aml::Aml<'_>>) {
    let Some(aml) = aml else {
        return;
    };
    let parts = zelqa_acpi::i2c_hid::i2c_hid_devices(aml.namespace(), aml.io());
    let mut st = DEV.lock();
    for part in parts {
        let at = st.count;
        if at >= MAX_DEVICES {
            return;
        }
        let (hcnt, lcnt, hold) = part.timing.unwrap_or_default();
        crate::kprintln!(
            "i2c-hid: a part at {:#04x} on controller 00:{:02x}.{}",
            part.address,
            part.controller.0,
            part.controller.1
        );
        st.devs[at] = Dev {
            live: true,
            vendor: I2C_HID.0,
            device: I2C_HID.1,
            dev: part.controller.0,
            func: part.controller.1,
            note: [
                u64::from(part.address) | u64::from(part.hid_register) << 16,
                u64::from(part.speed),
                u64::from(hcnt) | u64::from(lcnt) << 16 | u64::from(hold) << 32,
            ],
            ..EMPTY_DEV
        };
        st.count = at + 1;
    }
}

/// Lists the keyboard controller after the PCI functions, when the machine has one.
pub fn add_platform() {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: reading the status port of the 8042 has no effect; a machine without
        // one gives all ones.
        let status = unsafe { crate::arch::inb(0x64) };
        let mut st = DEV.lock();
        let at = st.count;
        if status != 0xff && at < MAX_DEVICES {
            st.devs[at] = Dev {
                live: true,
                vendor: I8042.0,
                device: I8042.1,
                ..EMPTY_DEV
            };
            st.count = at + 1;
        }
    }
}

/// Whether `task` holds the keyboard controller as device `index`.
pub fn holds_i8042(task: u32, index: usize) -> bool {
    let st = DEV.lock();
    let dev = st.devs.get(index).filter(|d| d.live);
    dev.is_some_and(|d| d.owner == Some(task) && d.cfg == 0 && (d.vendor, d.device) == I8042)
}

/// Number of discovered PCI functions.
pub fn count() -> usize {
    DEV.lock().count
}

/// First PCI INTx GSI from the ACPI `_PRT`, when the kernel found one.
pub fn intx_base() -> Option<u32> {
    DEV.lock().intx_base
}

/// Fills `out` with the description of device `index` (record layout: vendor
/// and device ids, address and class bytes, then the six BAR sizes).
pub fn describe(index: usize, out: &mut [u8; DEV_RECORD_BYTES]) -> bool {
    let st = DEV.lock();
    let Some(d) = st.devs.get(index).filter(|d| d.live) else {
        return false;
    };
    out.fill(0);
    out[0..2].copy_from_slice(&d.vendor.to_le_bytes());
    out[2..4].copy_from_slice(&d.device.to_le_bytes());
    out[4] = d.bus;
    out[5] = d.dev;
    out[6] = d.func;
    out[7] = d.class;
    out[8] = d.subclass;
    out[9] = d.prog_if;
    let nbars = d.bars.iter().filter(|b| b.size != 0).count() as u8;
    out[10] = nbars;
    out[11] = u8::from(d.owner.is_some());
    out[12..14].copy_from_slice(&d.segment.to_le_bytes());
    for (i, b) in d.bars.iter().enumerate() {
        let at = 16 + i * 8;
        out[at..at + 8].copy_from_slice(&b.size.to_le_bytes());
    }
    if d.cfg == 0 {
        for (i, word) in d.note.iter().enumerate() {
            let at = 16 + i * 8;
            out[at..at + 8].copy_from_slice(&word.to_le_bytes());
        }
    }
    true
}

/// Whether open device `index` is PCI function `vendor:device`.
pub fn is(index: usize, vendor: u16, device: u16) -> bool {
    let st = DEV.lock();
    st.devs
        .get(index)
        .is_some_and(|d| d.live && d.vendor == vendor && d.device == device)
}

/// Opens device `index` for `task` if the vendor/device ids match and nobody
/// else owns it. Enables memory decode and bus mastering.
pub fn open(task: u32, index: usize, vendor: u16, device: u16) -> Result<u32, u64> {
    let mut st = DEV.lock();
    let Some(d) = st.devs.get_mut(index).filter(|d| d.live) else {
        return Err(ERR_NOT_FOUND);
    };
    if d.vendor != vendor || d.device != device {
        return Err(ERR_NOT_FOUND);
    }
    if d.owner.is_some() {
        return Err(ERR_BUSY);
    }
    d.owner = Some(task);
    let cfg = d.cfg;
    // "Serial bus controller, other": the I2C controllers of PCs. They have no business
    // in memory, and firmware may have left them asleep.
    let serial = (d.class, d.subclass) == (0x0c, 0x80);
    // Intel's Wi-Fi may also have been left asleep, and then reads as all ones.
    let asleep = (d.vendor, d.device) == (0x8086, 0x7740);
    drop(st);
    if cfg == 0 {
        return Ok(index as u32);
    }
    if serial {
        wake(cfg);
        give_address(index);
        let cmd = cfg_read32(cfg + 0x04) & 0xffff;
        cfg_write32(cfg + 0x04, (cmd | (1 << 1) | (1 << 10)) & !(1 << 2));
        return Ok(index as u32);
    }
    if asleep {
        wake(cfg);
    }
    // Enable memory space and bus mastering so the driver can map BARs and do DMA.
    // Enable memory decode and bus mastering, and clear the legacy
    // interrupt-disable bit (bit 10) so INTx can reach the interrupt controller.
    let cmd = cfg_read32(cfg + 0x04) & 0xffff;
    cfg_write32(cfg + 0x04, (cmd & !(1 << 10)) | (1 << 1) | (1 << 2));
    Ok(index as u32)
}

/// The ranges above 4 GiB that functions and the windows of bridges already answer in.
fn used(devs: &[Dev]) -> impl Iterator<Item = (u64, u64)> + '_ {
    let bars = devs
        .iter()
        .flat_map(|d| d.bars.iter())
        .filter(|b| b.size != 0 && !b.io)
        .map(|b| (b.base, b.base.saturating_add(b.size)));
    let windows = devs.iter().filter(|d| d.cfg != 0).filter_map(|d| {
        // A bridge (header type 1) with a 64-bit prefetchable window.
        if (cfg_read32(d.cfg + 0x0c).to_le_bytes()[2] & 0x7f) != 1 {
            return None;
        }
        let window = cfg_read32(d.cfg + 0x24);
        if window & 0xf != 1 {
            return None;
        }
        let start = u64::from(cfg_read32(d.cfg + 0x28)) << 32 | u64::from(window & 0xfff0) << 16;
        let last =
            u64::from(cfg_read32(d.cfg + 0x2c)) << 32 | u64::from(window & 0xfff0_0000) | 0xf_ffff;
        (last >= start).then(|| (start, last.saturating_add(1)))
    });
    bars.chain(windows)
}

/// Gives the first memory BAR of an I2C controller a place when the firmware gave it
/// none: at address 0 it would be ordinary memory that its driver read and wrote.
fn give_address(index: usize) {
    let mut st = DEV.lock();
    let Some(d) = st.devs.get(index) else {
        return;
    };
    let (cfg, bar) = (d.cfg, d.bars[0]);
    if cfg == 0 || bar.size == 0 || bar.io || bar.base != 0 {
        return;
    }
    // Only a 64-bit BAR can be put above 4 GiB.
    let low = cfg_read32(cfg + 0x10);
    if low & 0x7 != 0x4 {
        return;
    }
    let Some(at) = zelqa_pci::place(used(&st.devs[..st.count]), bar.size) else {
        crate::kprintln!("pci: no place for a BAR without an address");
        return;
    };
    // The function does not answer while it is moved; the caller turns that on again.
    let command = cfg_read32(cfg + 0x04) & 0xffff;
    cfg_write32(cfg + 0x04, command & !0x3);
    cfg_write32(cfg + 0x10, at as u32 | low);
    cfg_write32(cfg + 0x14, (at >> 32) as u32);
    st.devs[index].bars[0].base = at;
    crate::kprintln!("pci: put the BAR without an address at {at:#x}");
}

/// Puts a PCI function into its working power state, D0, if it can be anywhere else
/// (PCI Power Management, capability 1: the state is in the low bits of PMCSR).
fn wake(cfg: u64) {
    // The capability list is there only when the status register says so.
    if cfg_read32(cfg + 0x04) & (1 << 20) == 0 {
        return;
    }
    let mut at = u64::from(cfg_read32(cfg + 0x34) & 0xfc);
    // A list in 192 bytes of four-byte entries is never longer than this.
    for _ in 0..48 {
        if at < 0x40 {
            return;
        }
        let header = cfg_read32(cfg + at);
        if header & 0xff == 0x01 {
            let state = cfg_read32(cfg + at + 4);
            crate::kprintln!(
                "pci: waking {:04x}:{:04x} from D{}, bar0 {:#x}",
                cfg_read32(cfg) & 0xffff,
                cfg_read32(cfg) >> 16,
                state & 3,
                cfg_read32(cfg + 0x10)
            );
            if state & 3 != 0 {
                // A function may forget where it was put on the way up.
                let mut bars = [0u32; 6];
                for (i, bar) in bars.iter_mut().enumerate() {
                    *bar = cfg_read32(cfg + 0x10 + 4 * i as u64);
                }
                // The status bit (15) clears when a one is written to it.
                cfg_write32(cfg + at + 4, state & !(3 | 1 << 15));
                // The time the specification gives a function to wake is 10 ms.
                // Spun and not slept: this runs inside a system call.
                let start = crate::time::now();
                while crate::time::now().saturating_sub(start) < 10_000_000 {
                    core::hint::spin_loop();
                }
                for (i, bar) in bars.iter().enumerate() {
                    cfg_write32(cfg + 0x10 + 4 * i as u64, *bar);
                }
            }
            return;
        }
        at = u64::from((header >> 8) & 0xfc);
    }
}

/// Where capability `id` of a function is in its configuration space.
fn capability(cfg: u64, id: u32) -> Option<u64> {
    if cfg == 0 || cfg_read32(cfg + 0x04) & (1 << 20) == 0 {
        return None;
    }
    let mut at = u64::from(cfg_read32(cfg + 0x34) & 0xfc);
    for _ in 0..48 {
        if at < 0x40 {
            return None;
        }
        let header = cfg_read32(cfg + at);
        if header & 0xff == id {
            return Some(at);
        }
        at = u64::from((header >> 8) & 0xfc);
    }
    None
}

/// What a function forgets when it is reset: its command, its places and its interrupt
/// line, and how it is set up on the bus (two words of the PCI Express capability).
#[derive(Clone, Copy)]
struct Kept {
    index: usize,
    header: [u32; 16],
    express: [u32; 2],
}

static KEPT: IrqSpinLock<Option<Kept>> = IrqSpinLock::new(None);

/// Offsets of the two words in the PCI Express capability: device and link control.
const EXPRESS: [u64; 2] = [0x08, 0x28];

/// Begins a reset of function `index`: the one made for it (function-level reset) when
/// it has that, else by putting it to sleep, from which it wakes as after a reset.
/// `false` when it has neither, or when another is being reset.
pub fn reset_begin(index: usize) -> bool {
    let Some(cfg) = DEV.lock().devs.get(index).filter(|d| d.live).map(|d| d.cfg) else {
        return false;
    };
    let express = capability(cfg, 0x10);
    let power = capability(cfg, 0x01);
    let own = express.filter(|at| cfg_read32(cfg + at + 0x04) & (1 << 28) != 0);
    // Bit 3 says that it does not forget anything when it wakes: then it is no reset.
    let sleeps = power.filter(|at| cfg_read32(cfg + at + 0x04) & (1 << 3) == 0);
    if own.is_none() && sleeps.is_none() {
        return false;
    }
    let mut kept = Kept {
        index,
        header: [0; 16],
        express: [0; 2],
    };
    for (word, at) in kept.header.iter_mut().zip((0u64..).step_by(4)) {
        *word = cfg_read32(cfg + at);
    }
    if let Some(at) = express {
        for (word, offset) in kept.express.iter_mut().zip(EXPRESS) {
            *word = cfg_read32(cfg + at + offset);
        }
    }
    {
        let mut slot = KEPT.lock();
        if slot.as_ref().is_some_and(|other| other.index != index) {
            return false;
        }
        *slot = Some(kept);
    }
    // It starts nothing on the bus any more, and what it has started may end.
    disable_bus_master(cfg);
    if let Some(at) = own {
        // The status half of the word is left as it is: it clears by being written.
        let control = cfg_read32(cfg + at + 0x08) & 0xffff;
        cfg_write32(cfg + at + 0x08, control | 1 << 15);
    } else if let Some(at) = sleeps {
        let state = cfg_read32(cfg + at + 0x04) & !(1 << 15);
        cfg_write32(cfg + at + 0x04, state | 3);
    }
    true
}

/// Ends it, 100 ms later: wakes the function and puts back what it has forgotten.
pub fn reset_end(index: usize) -> bool {
    let Some(kept) = KEPT.lock().take_if(|kept| kept.index == index) else {
        return false;
    };
    let Some(cfg) = DEV.lock().devs.get(index).filter(|d| d.live).map(|d| d.cfg) else {
        return false;
    };
    wake(cfg);
    // One that does not answer reads as all ones.
    if cfg_read32(cfg) != kept.header[0] {
        crate::kprintln!("pci: a function did not come back from its reset");
        return false;
    }
    if let Some(at) = capability(cfg, 0x10) {
        for (word, offset) in kept.express.iter().zip(EXPRESS) {
            cfg_write32(cfg + at + offset, word & 0xffff);
        }
    }
    // The places first and the command last, which lets it answer in them.
    for (word, at) in kept.header.iter().zip((0u64..).step_by(4)) {
        if (0x10..0x28).contains(&at) || at == 0x30 || at == 0x3c || at == 0x0c {
            cfg_write32(cfg + at, *word);
        }
    }
    cfg_write32(cfg + 0x04, kept.header[1] & 0xffff);
    true
}

/// The Task that owns device `index`, if any.
pub fn owner(index: usize) -> Option<u32> {
    DEV.lock().devs.get(index).filter(|d| d.live)?.owner
}

/// Stops the device from starting memory transactions of its own. Must happen
/// before the DMA frames its driver allocated can be reused.
fn disable_bus_master(cfg: u64) {
    if cfg == 0 {
        return;
    }
    let cmd = cfg_read32(cfg + 0x04) & 0xffff;
    cfg_write32(cfg + 0x04, cmd & !(1 << 2));
}

/// Whether device `index` may currently do DMA.
pub fn bus_master_enabled(index: usize) -> bool {
    let cfg = match DEV.lock().devs.get(index).filter(|d| d.live) {
        Some(d) => d.cfg,
        None => return false,
    };
    cfg_read32(cfg + 0x04) & (1 << 2) != 0
}

/// Removes the MMIO windows `task` has into device `index`, so a Task that
/// closed its handle cannot keep driving a device another Task may open next.
pub fn unmap_windows(task: u32, space: usize, index: usize) {
    let mut gone = [EMPTY_MAP; MAX_TASK_MAPS];
    {
        let mut st = DEV.lock();
        let Some(ta) = st.allocs.get_mut(task as usize) else {
            return;
        };
        for (slot, out) in ta.maps.iter_mut().zip(gone.iter_mut()) {
            if slot.live && slot.dma_pa == 0 && slot.device == index as u32 {
                *out = *slot;
                *slot = EMPTY_MAP;
            }
        }
    }
    for m in gone.iter().filter(|m| m.live) {
        for i in 0..(m.size / PAGE_4K) {
            let _ = paging::unmap_user_page(space, m.va + i * PAGE_4K);
        }
    }
}

/// Drops ownership and the IRQ binding of device `index` when its last handle
/// is closed. Returns the bound Gate object id so the caller can release it.
pub fn release_device(index: usize) -> Option<u32> {
    let mut st = DEV.lock();
    let d = st.devs.get_mut(index)?;
    if !d.live {
        return None;
    }
    d.owner = None;
    d.irq_line = None;
    d.irq_line2 = None;
    d.heard = false;
    let gate = d.irq_gate.take();
    let cfg = d.cfg;
    drop(st);
    disable_bus_master(cfg);
    gate
}

/// Maps BAR `bar` of device `index` into `space` for `task`. Returns the
/// user virtual address of the window.
pub fn map_bar(task: u32, space: usize, index: usize, bar: usize) -> Result<u64, u64> {
    if bar >= MAX_BARS {
        return Err(ERR_FAULT);
    }
    let mut st = DEV.lock();
    let Some(d) = st.devs.get(index).filter(|d| d.live) else {
        return Err(ERR_NOT_FOUND);
    };
    if d.owner != Some(task) {
        return Err(ERR_DENIED);
    }
    let b = d.bars[bar];
    // No device is at address 0: that is memory.
    if b.size == 0 || (b.base == 0 && !b.io) {
        return Err(ERR_FAULT);
    }
    if b.io {
        return Err(ERR_DENIED);
    }
    let size = b.size.div_ceil(PAGE_4K) * PAGE_4K;
    let ta = st.allocs.get_mut(task as usize).ok_or(ERR_BAD_HANDLE)?;
    let va = ta.next_va;
    let end = va.checked_add(size).ok_or(ERR_NOMEM)?;
    if va < EXTRA_VA_BASE || end > EXTRA_VA_LIMIT {
        return Err(ERR_NOMEM);
    }
    let slot = ta.maps.iter().position(|m| !m.live).ok_or(ERR_NOMEM)?;
    drop(st);
    let flags = Flags {
        write: true,
        execute: false,
        user: true,
        device: true,
    };
    let pages = size / PAGE_4K;
    for i in 0..pages {
        if paging::map_user_space(
            space,
            va + i * PAGE_4K,
            b.base + i * PAGE_4K,
            PAGE_4K,
            flags,
        )
        .is_err()
        {
            for j in 0..i {
                let _ = paging::unmap_user_page(space, va + j * PAGE_4K);
            }
            return Err(ERR_NOMEM);
        }
    }
    let mut st = DEV.lock();
    if let Some(ta) = st.allocs.get_mut(task as usize) {
        ta.maps[slot] = Map {
            live: true,
            device: index as u32,
            va,
            size,
            dma_pa: 0,
            dma_pages: 0,
        };
        ta.next_va = end;
    }
    Ok(va)
}

/// Allocates `pages` physically contiguous zeroed frames, maps them into
/// `space` and returns `(user_va, physical_address)`.
pub fn alloc_dma(task: u32, space: usize, pages: u64) -> Result<(u64, u64), u64> {
    if pages == 0 || pages > MAX_DMA_PAGES {
        return Err(ERR_TOO_BIG);
    }
    let bytes = pages * PAGE_4K;
    let mut st = DEV.lock();
    let ta = st.allocs.get_mut(task as usize).ok_or(ERR_BAD_HANDLE)?;
    let va = ta.next_va;
    let end = va.checked_add(bytes).ok_or(ERR_NOMEM)?;
    if va < EXTRA_VA_BASE || end > EXTRA_VA_LIMIT {
        return Err(ERR_NOMEM);
    }
    let slot = ta.maps.iter().position(|m| !m.live).ok_or(ERR_NOMEM)?;
    drop(st);
    let pa = memory::alloc_contiguous(pages as usize).ok_or(ERR_NOMEM)?;
    for i in 0..pages {
        if paging::map_user_space(
            space,
            va + i * PAGE_4K,
            pa + i * PAGE_4K,
            PAGE_4K,
            Flags::USER_DATA,
        )
        .is_err()
        {
            for j in 0..i {
                let _ = paging::unmap_user_page(space, va + j * PAGE_4K);
            }
            memory::free_contiguous(pa, pages as usize);
            return Err(ERR_NOMEM);
        }
    }
    let mut st = DEV.lock();
    if let Some(ta) = st.allocs.get_mut(task as usize) {
        ta.maps[slot] = Map {
            live: true,
            device: 0,
            va,
            size: bytes,
            dma_pa: pa,
            dma_pages: pages,
        };
        ta.next_va = end;
    }
    Ok((va, pa))
}

/// Reads `out.len()` bytes of device `index`'s PCI config space starting at
/// `offset` (both 4-byte aligned). Used by user-space drivers for capability
/// discovery (M7 T6).
pub fn read_config(index: usize, offset: u16, out: &mut [u8]) -> Result<(), u64> {
    if !offset.is_multiple_of(4) || !out.len().is_multiple_of(4) {
        return Err(ERR_FAULT);
    }
    let end = usize::from(offset)
        .checked_add(out.len())
        .ok_or(ERR_FAULT)?;
    if end > zelqa_pci::CONFIG_SIZE {
        return Err(ERR_TOO_BIG);
    }
    let cfg = {
        let st = DEV.lock();
        match st.devs.get(index).filter(|d| d.live) {
            Some(d) if d.cfg != 0 => d.cfg,
            _ => return Err(ERR_NOT_FOUND),
        }
    };
    let (chunks, _) = out.as_chunks_mut::<4>();
    for (i, chunk) in chunks.iter_mut().enumerate() {
        let word = cfg_read32(cfg + u64::from(offset) + (i as u64) * 4);
        *chunk = word.to_le_bytes();
    }
    Ok(())
}

/// Unmaps one mapping of `task` by its user address and frees its DMA frames,
/// used when a later syscall step fails after the mapping was installed.
pub fn free_map(task: u32, space: usize, va: u64) {
    let mut m = EMPTY_MAP;
    {
        let mut st = DEV.lock();
        let Some(ta) = st.allocs.get_mut(task as usize) else {
            return;
        };
        if let Some(slot) = ta.maps.iter_mut().find(|m| m.live && m.va == va) {
            m = *slot;
            *slot = EMPTY_MAP;
        }
    }
    if !m.live {
        return;
    }
    for i in 0..(m.size / PAGE_4K) {
        let _ = paging::unmap_user_page(space, m.va + i * PAGE_4K);
    }
    if m.dma_pa != 0 && m.dma_pages != 0 {
        memory::free_contiguous(m.dma_pa, m.dma_pages as usize);
    }
}

/// Binds device `index`'s interrupt to Gate object `gate`. Returns the previous
/// binding, if any (the caller refuses a second binding).
pub fn bind_irq(task: u32, index: usize, gate: u32) -> Result<(), u64> {
    let mut st = DEV.lock();
    let intx_base = st.intx_base;
    let Some(d) = st.devs.get_mut(index).filter(|d| d.live) else {
        return Err(ERR_NOT_FOUND);
    };
    if d.owner != Some(task) {
        return Err(ERR_DENIED);
    }
    if d.irq_gate.is_some() {
        return Err(ERR_BUSY);
    }
    d.irq_gate = Some(gate);
    if d.cfg == 0 {
        // The keyboard's interrupt, and the pointer's.
        d.irq_line = crate::arch::route_isa_irq(1);
        d.irq_line2 = crate::arch::route_isa_irq(12);
        return Ok(());
    }
    if (d.class, d.subclass, d.prog_if) == (0x0c, 3, 0x30) {
        USB_BOUND.store(true, core::sync::atomic::Ordering::Release);
    }
    let cfg = d.cfg;
    let slot = d.dev;
    let routed_by_prt = d.prt_gsi;
    let reg = cfg_read32(cfg + 0x3c);
    let line = reg & 0xff;
    let pin = (reg >> 8) & 0xff;
    let mut gsi = line;
    if gsi == 0xff {
        // Firmware left interrupt-line unset (AArch64 ACPI): use the _PRT
        // entry for this pin, or else the usual swizzle (pin A=0 + slot) mod 4.
        if let Some(found) = routed_by_prt {
            gsi = found;
        } else if let Some(base) = intx_base
            && (1..=4).contains(&pin)
        {
            gsi = base + ((u32::from(slot) + pin - 1) % 4);
        }
    }
    let routed = gsi != 0xff && crate::arch::route_pci_irq(gsi);
    if routed {
        d.irq_line = Some(gsi);
    }
    Ok(())
}

/// Delivers a hardware PCI interrupt to every device bound to `gsi`.
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub fn fire_irq_line(gsi: u32) -> bool {
    let mut hit = false;
    let n = count();
    // On a line two bound devices share, an interrupt does not say whose it was, and so
    // is proof of neither's routing.
    let alone = DEV
        .lock()
        .devs
        .iter()
        .filter(|d| d.live && d.irq_gate.is_some())
        .filter(|d| d.irq_line == Some(gsi) || d.irq_line2 == Some(gsi))
        .count()
        == 1;
    for i in 0..n {
        let bound = {
            let mut st = DEV.lock();
            let found = st.devs.get_mut(i).filter(|d| {
                d.live
                    && (d.irq_line == Some(gsi) || d.irq_line2 == Some(gsi))
                    && d.irq_gate.is_some()
            });
            found.map(|d| d.heard |= alone).is_some()
        };
        if bound && fire_irq(i) {
            hit = true;
        }
    }
    hit
}

/// True once a USB controller's interrupt has a Gate: from then on the boot CPU
/// keeps its tick, to run [`poll_usb`].
pub fn usb_bound() -> bool {
    USB_BOUND.load(core::sync::atomic::Ordering::Acquire)
}

static USB_BOUND: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// How often the USB controllers are asked while the machine is otherwise asleep: as
/// often as a mouse reports while an interrupt is still to be seen from one of them, and
/// seldom, in case one is lost, when each has shown that its own arrives.
pub fn usb_poll_ns() -> u64 {
    let st = DEV.lock();
    let mut bound = st.devs.iter().filter(|d| {
        d.live && d.irq_gate.is_some() && (d.class, d.subclass, d.prog_if) == (0x0c, 3, 0x30)
    });
    if bound.all(|d| d.heard) {
        100_000_000
    } else {
        8_000_000
    }
}

/// Asks the USB controllers if `usb_poll_ns` has passed since the last time, and gives
/// the time left until it has again.
pub fn poll_usb_when_due() -> u64 {
    use core::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    let every = usb_poll_ns();
    let now = crate::time::now();
    let since = now.saturating_sub(LAST.load(Ordering::Relaxed));
    if since < every {
        return every - since;
    }
    LAST.store(now, Ordering::Relaxed);
    poll_usb();
    every
}

/// Wakes every bound USB controller, as its interrupt would. Machines route PCI
/// interrupts in more ways than we know of (VirtualBox on Arm is one), and a
/// lost one would leave keyboard and mouse dead; the driver finds nothing to do
/// when nothing happened.
pub fn poll_usb() {
    let n = count();
    for i in 0..n {
        let usb = {
            let st = DEV.lock();
            st.devs.get(i).is_some_and(|d| {
                d.live
                    && d.irq_gate.is_some()
                    && (d.class, d.subclass, d.prog_if) == (0x0c, 3, 0x30)
            })
        };
        if usb {
            fire_irq(i);
        }
    }
}

/// Delivers one interrupt event for device `index` through its bound Gate.
/// Called by the kernel's interrupt paths (and by tests).
pub fn fire_irq(index: usize) -> bool {
    let gate = {
        let st = DEV.lock();
        match st.devs.get(index).filter(|d| d.live) {
            Some(d) => d.irq_gate,
            None => None,
        }
    };
    match gate {
        Some(g) => crate::ipc::deliver_device_irq(g, index as u32),
        None => false,
    }
}

/// Gate ids that must lose a reference when a Task ends.
pub struct Cleanup {
    pub gates: [Option<u32>; MAX_DEVICES],
    pub n: usize,
}

/// Releases every device owned by `task`, unmaps its MMIO and DMA windows and
/// frees its DMA frames. Returns the Gate ids whose references the caller must
/// drop (M7 T4).
pub fn cleanup_task(task: u32, space: usize) -> Cleanup {
    let mut out = Cleanup {
        gates: [None; MAX_DEVICES],
        n: 0,
    };
    let mut maps = [EMPTY_MAP; MAX_TASK_MAPS];
    let mut reset = false;
    {
        let mut st = DEV.lock();
        let n = st.count;
        for d in st.devs.iter_mut().take(n) {
            if d.live && d.owner == Some(task) {
                disable_bus_master(d.cfg);
                d.owner = None;
                d.irq_line = None;
                d.irq_line2 = None;
                if let Some(g) = d.irq_gate.take()
                    && out.n < out.gates.len()
                {
                    out.gates[out.n] = Some(g);
                    out.n += 1;
                }
            }
        }
        if let Some(ta) = st.allocs.get_mut(task as usize) {
            maps = ta.maps;
            ta.maps = [EMPTY_MAP; MAX_TASK_MAPS];
            ta.next_va = EXTRA_VA_BASE;
            reset = true;
        }
    }
    if !reset {
        return out;
    }
    for m in maps {
        if !m.live {
            continue;
        }
        let pages = m.size / PAGE_4K;
        for i in 0..pages {
            let _ = paging::unmap_user_page(space, m.va + i * PAGE_4K);
        }
        if m.dma_pa != 0 && m.dma_pages != 0 {
            memory::free_contiguous(m.dma_pa, m.dma_pages as usize);
        }
    }
    out
}
