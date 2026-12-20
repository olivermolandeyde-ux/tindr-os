// SPDX-License-Identifier: Apache-2.0
//! xHCI driver core (M17 T3): capability decode, controller reset and start,
//! DCBAA/command ring/event ring setup, Enable Slot and No Op commands and a
//! port reset with link verification.
//!
//! The driver is a user-space service (`kind = driver`) matched to the
//! QEMU xHCI PCI function. It uses DMA pages, the BAR 0 MMIO window and an
//! interrupt Gate from the kernel device API. Events are polled from the
//! event ring so the core test is deterministic; the Gate is bound and the
//! controller interrupt is enabled and acknowledged through USBSTS.EINT.
#![no_std]
#![no_main]

const XHCI_VENDOR: u16 = 0x1b36;
const XHCI_DEVICE: u16 = 0x000d;

const RING_TRBS: usize = 256;
const TRB_BYTES: u64 = 16;

const USBCMD_RS: u32 = 1;
const USBCMD_HCRST: u32 = 1 << 1;
const USBCMD_INTE: u32 = 1 << 2;
const USBSTS_EINT: u32 = 1 << 3;
const USBSTS_HCE: u32 = 1 << 12;
const USBSTS_CNR: u32 = 1 << 11;
const USBSTS_HCH: u32 = 1;

const CMD_ENABLE_SLOT: u32 = 9;
const CMD_NOOP: u32 = 23;
const EVT_CMD_COMPLETION: u32 = 33;
const EVT_PORT_STATUS: u32 = 34;
const COMPLETION_SUCCESS: u32 = 1;

const PORTSC_CCS: u32 = 1;
const PORTSC_PED: u32 = 1 << 1;
const PORTSC_PR: u32 = 1 << 4;
const PORTSC_LWS: u32 = 1 << 16;
const PORTSC_CHANGE: u32 = 0x00FE_0000;

fn rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn wr64(a: u64, v: u64) {
    wr32(a, v as u32);
    wr32(a + 4, (v >> 32) as u32);
}

fn dma_rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn dma_wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

struct Dma {
    va: u64,
    pa: u64,
}

fn alloc_page() -> Result<Dma, &'static str> {
    let mut pa = 0u64;
    let va = zelqa_rt::dma_alloc(1, &mut pa);
    if va >= u64::MAX - 64 || pa == 0 || pa & 0xfff != 0 || va & 0xfff != 0 {
        return Err("DMA page allocation failed");
    }
    // SAFETY: the page was just allocated for this Task and is writable.
    unsafe { core::ptr::write_bytes(va as *mut u8, 0, 4096) };
    Ok(Dma { va, pa })
}

struct Controller {
    op: u64,
    rt: u64,
    db: u64,
    max_slots: u8,
    max_ports: u8,
    dcbaa: Dma,
    cmd: Dma,
    evt: Dma,
    erst: Dma,
    cmd_idx: usize,
    cmd_cycle: bool,
    evt_idx: usize,
    evt_cycle: bool,
}

impl Controller {
    fn new(mmio: u64) -> Result<Self, &'static str> {
        if mmio == 0 || mmio >= u64::MAX - 64 || mmio & 0xfff != 0 {
            return Err("xHCI BAR 0 is not mapped");
        }
        // CAPLENGTH (byte 0) and HCIVERSION (bytes 2..4) share the first dword;
        // the controller only answers 32-bit MMIO accesses.
        let cap0 = rd32(mmio);
        let caplength = u64::from(cap0 & 0xff);
        let hciversion = (cap0 >> 16) as u16;
        if caplength < 0x20 || caplength > 0x100 || hciversion < 0x0100 {
            return Err("xHCI capability registers are not supported");
        }
        let params1 = rd32(mmio + 4);
        let max_slots = (params1 & 0xff) as u8;
        let max_intrs = ((params1 >> 8) & 0x7ff) as u16;
        let max_ports = ((params1 >> 24) & 0xff) as u8;
        if max_slots == 0 || max_slots > 64 || max_intrs == 0 || max_ports == 0 || max_ports > 64 {
            return Err("xHCI capabilities are out of range");
        }
        let hcc = rd32(mmio + 0x10);
        if hcc & 1 == 0 {
            return Err("xHCI does not support 64-bit addresses");
        }
        let dboff = u64::from(rd32(mmio + 0x14));
        let rtsoff = u64::from(rd32(mmio + 0x18));
        if dboff == 0 || rtsoff == 0 {
            return Err("xHCI doorbell or runtime offset is zero");
        }
        let op = mmio + caplength;
        let rt = mmio.checked_add(rtsoff).ok_or("bad runtime offset")?;
        let db = mmio.checked_add(dboff).ok_or("bad doorbell offset")?;
        Ok(Self {
            op,
            rt,
            db,
            max_slots,
            max_ports,
            dcbaa: alloc_page()?,
            cmd: alloc_page()?,
            evt: alloc_page()?,
            erst: alloc_page()?,
            cmd_idx: 0,
            cmd_cycle: true,
            evt_idx: 0,
            evt_cycle: true,
        })
    }

    fn wait_status(&self, mask: u32, set: bool, what: &'static str) -> Result<(), &'static str> {
        let mut spins = 0u64;
        loop {
            let v = rd32(self.op + 4);
            if (v & mask != 0) == set {
                return Ok(());
            }
            spins += 1;
            if spins % 1024 == 0 {
                zelqa_rt::yield_now();
            }
            if spins > 2_000_000 {
                return Err(what);
            }
        }
    }

    /// Resets the controller with HCRST and leaves it stopped.
    fn reset(&self) -> Result<(), &'static str> {
        self.wait_status(USBSTS_CNR, false, "xHCI controller reset did not finish")?;
        wr32(self.op, USBCMD_HCRST);
        self.wait_status(USBSTS_CNR, false, "xHCI HCRST did not finish")?;
        let mut spins = 0u64;
        while rd32(self.op) & USBCMD_HCRST != 0 {
            spins += 1;
            if spins % 1024 == 0 {
                zelqa_rt::yield_now();
            }
            if spins > 2_000_000 {
                return Err("xHCI HCRST bit did not clear");
            }
        }
        self.wait_status(USBSTS_HCH, true, "xHCI is not halted after reset")?;
        Ok(())
    }

    /// Programs DCBAA, CONFIG, the command ring, the event ring and starts the controller.
    fn start(&mut self, handle: u64) -> Result<(), &'static str> {
        wr64(self.op + 0x30, self.dcbaa.pa);
        wr32(self.op + 0x38, u32::from(self.max_slots));

        // One event ring segment of RING_TRBS entries described by one ERST entry.
        dma_wr32(self.erst.va, self.evt.pa as u32);
        dma_wr32(self.erst.va + 4, (self.evt.pa >> 32) as u32);
        dma_wr32(self.erst.va + 8, RING_TRBS as u32);
        dma_wr32(self.erst.va + 12, 0);
        // Interrupt management: enable the interrupter and clear a stale pending bit.
        wr32(self.rt + 0x20, 0);
        wr32(self.rt + 0x28, 1);
        wr64(self.rt + 0x30, self.erst.pa);
        wr64(self.rt + 0x38, self.evt.pa);
        wr32(self.rt + 0x20, 1 << 1);

        wr64(self.op + 0x18, self.cmd.pa | 1);

        let gate = zelqa_rt::gate_create();
        if gate >= u64::MAX - 64 {
            return Err("could not create the xHCI IRQ gate");
        }
        if zelqa_rt::dev_irq(handle, gate) != 0 {
            return Err("could not bind the xHCI interrupt");
        }
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        wr32(self.op, USBCMD_RS | USBCMD_INTE);
        self.wait_status(USBSTS_HCH, false, "xHCI did not start")?;
        if rd32(self.op + 4) & USBSTS_HCE != 0 {
            wr32(self.op + 4, USBSTS_HCE);
            return Err("xHCI reported a host controller error at start");
        }
        Ok(())
    }

    fn push_command(&mut self, trb_type: u32, parameter: u64) -> Result<(), &'static str> {
        if trb_type > 0x3f || self.cmd_idx >= RING_TRBS {
            return Err("bad command TRB");
        }
        let at = self.cmd.va + (self.cmd_idx as u64) * TRB_BYTES;
        dma_wr32(at, parameter as u32);
        dma_wr32(at + 4, (parameter >> 32) as u32);
        dma_wr32(at + 8, 0);
        let control = (trb_type << 10) | u32::from(self.cmd_cycle);
        dma_wr32(at + 12, control);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.cmd_idx += 1;
        if self.cmd_idx == RING_TRBS {
            self.cmd_idx = 0;
            self.cmd_cycle = !self.cmd_cycle;
        }
        // Doorbell 0, target 0: new command TRBs on the command ring.
        wr32(self.db, 0);
        Ok(())
    }

    /// Waits for one event TRB, consumes it, advances ERDP and clears EINT.
    fn next_event(&mut self, spins_max: u64) -> Result<Option<[u32; 4]>, &'static str> {
        let mut spins = 0u64;
        loop {
            let at = self.evt.va + (self.evt_idx as u64) * TRB_BYTES;
            let control = dma_rd32(at + 12);
            if control & 1 == u32::from(self.evt_cycle) {
                core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
                let control = dma_rd32(at + 12);
                if control & 1 != u32::from(self.evt_cycle) {
                    return Err("xHCI event cycle bit changed while reading");
                }
                let event = [
                    dma_rd32(at),
                    dma_rd32(at + 4),
                    dma_rd32(at + 8),
                    control,
                ];
                self.evt_idx += 1;
                if self.evt_idx == RING_TRBS {
                    self.evt_idx = 0;
                    self.evt_cycle = !self.evt_cycle;
                }
                let deq = self.evt.pa + (self.evt_idx as u64) * TRB_BYTES;
                // ERDP with EHB set to acknowledge the event handler, then clear EINT.
                wr64(self.rt + 0x38, deq | 0x8);
                wr32(self.op + 4, USBSTS_EINT);
                core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
                return Ok(Some(event));
            }
            spins += 1;
            if spins % 1024 == 0 {
                zelqa_rt::yield_now();
            }
            if spins > spins_max {
                return Ok(None);
            }
        }
    }

    fn wait_command(&mut self, what: &'static str) -> Result<u8, &'static str> {
        let mut events = 0usize;
        loop {
            let event = self
                .next_event(4_000_000)?
                .ok_or(what)?;
            events += 1;
            if events > 16 {
                return Err(what);
            }
            let typ = (event[3] >> 10) & 0x3f;
            if typ == EVT_PORT_STATUS {
                continue;
            }
            if typ != EVT_CMD_COMPLETION {
                return Err("unexpected xHCI event on the command ring");
            }
            let code = (event[2] >> 24) & 0xff;
            if code != COMPLETION_SUCCESS {
                return Err("xHCI command completion was not successful");
            }
            return Ok((event[3] >> 24) as u8);
        }
    }

    fn port_reg(&self, port: u8) -> u64 {
        self.op + 0x400 + u64::from(port - 1) * 0x10
    }

    /// Finds a connected port, resets it and verifies the enabled U0 link.
    fn reset_connected_port(&mut self) -> Result<u8, &'static str> {
        let mut port = 0u8;
        let mut spins = 0u64;
        'search: loop {
            for p in 1..=self.max_ports {
                if rd32(self.port_reg(p)) & PORTSC_CCS != 0 {
                    port = p;
                    break 'search;
                }
            }
            spins += 1;
            if spins % 1024 == 0 {
                zelqa_rt::yield_now();
            }
            if spins > 4_000_000 {
                return Err("no USB device is connected to xHCI");
            }
        }
        let reg = self.port_reg(port);
        let before = rd32(reg);
        let write = (before & !(PORTSC_CHANGE | PORTSC_LWS)) | PORTSC_PR;
        wr32(reg, write);
        let mut spins = 0u64;
        loop {
            let v = rd32(reg);
            if v & PORTSC_PR == 0 {
                if v & PORTSC_CCS == 0 {
                    return Err("USB device disconnected during port reset");
                }
                if v & PORTSC_PED != 0 {
                    let pls = (v >> 5) & 0x0f;
                    if pls != 0 {
                        return Err("USB port did not reach the U0 link state");
                    }
                    let speed = (v >> 10) & 0x0f;
                    if speed == 0 {
                        return Err("USB port reported an unknown speed");
                    }
                    break;
                }
            }
            spins += 1;
            if spins % 1024 == 0 {
                zelqa_rt::yield_now();
            }
            if spins > 6_000_000 {
                return Err("USB port reset timed out");
            }
        }
        if rd32(self.op + 4) & USBSTS_HCE != 0 {
            wr32(self.op + 4, USBSTS_HCE);
            return Err("host controller error after port reset");
        }
        // Consume the port status change event(s) the reset produced.
        let mut drained = 0usize;
        while drained < 8 && self.next_event(50_000)?.is_some() {
            drained += 1;
        }
        wr32(self.op + 4, USBSTS_EINT);
        Ok(port)
    }
}


fn say_field(prefix: &str, value: u8) {
    let mut buf = [0u8; 64];
    let pb = prefix.as_bytes();
    let n = pb.len().min(buf.len() - 5);
    buf[..n].copy_from_slice(&pb[..n]);
    let mut at = n;
    let mut div = 100u8;
    let mut started = false;
    while div > 0 {
        let d = (value / div) % 10;
        if d != 0 || started || div == 1 {
            started = true;
            buf[at] = b'0' + d;
            at += 1;
        }
        div /= 10;
    }
    buf[at] = b'\n';
    at += 1;
    let _ = zelqa_rt::write(&buf[..at]);
}

fn run(handle: u64) -> Result<(), &'static str> {
    let mmio = zelqa_rt::dev_mmio(handle, 0);
    if mmio >= u64::MAX - 64 {
        return Err("could not map the xHCI BAR 0");
    }
    let mut ctl = Controller::new(mmio)?;
    ctl.reset()?;
    ctl.start(handle)?;

    ctl.push_command(CMD_ENABLE_SLOT, 0)?;
    let slot = ctl.wait_command("Enable Slot did not complete")?;
    if slot == 0 || slot > ctl.max_slots {
        return Err("Enable Slot returned an invalid slot id");
    }
    ctl.push_command(CMD_NOOP, 0)?;
    let _ = ctl.wait_command("No Op command did not complete")?;

    let port = ctl.reset_connected_port()?;
    say_field("xhci: slot ", slot);
    say_field("xhci: port ", port);
    Ok(())
}

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"xhci-bad: ";
    buf[..prefix.len()].copy_from_slice(prefix);
    let bytes = why.as_bytes();
    let n = bytes.len().min(buf.len() - prefix.len() - 1);
    buf[prefix.len()..prefix.len() + n].copy_from_slice(&bytes[..n]);
    buf[prefix.len() + n] = b'\n';
    let _ = zelqa_rt::write(&buf[..prefix.len() + n + 1]);
    zelqa_rt::exit_now(1)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        let rc = zelqa_rt::dev_list(index, &mut info);
        if rc == zelqa_rt::ERR_NOT_FOUND {
            report_bad("no xHCI device found");
        }
        if rc != 0 {
            report_bad("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != XHCI_VENDOR || info.device != XHCI_DEVICE {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            report_bad("could not open the xHCI device");
        }
        match run(handle) {
            Ok(()) => {
                zelqa_rt::say("xhci-ok\n");
                loop {
                    zelqa_rt::yield_now();
                }
            }
            Err(why) => {
                zelqa_rt::close(handle);
                report_bad(why);
            }
        }
    }
}
