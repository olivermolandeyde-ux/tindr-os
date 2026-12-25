// SPDX-License-Identifier: Apache-2.0
//! xHCI driver (M17 T3/T4): controller reset and start, command and event
//! rings, port reset, device addressing, control transfers, configuration
//! descriptors, and HID boot-protocol keyboard and mouse input.
//!
//! The driver is a user-space service (`kind = driver`) matched to the QEMU
//! xHCI PCI function. It uses DMA pages, the BAR 0 MMIO window and an
//! interrupt Gate from the kernel device API. Events are polled from the
//! event ring so tests are deterministic; the Gate is bound and the
//! controller interrupt is enabled and acknowledged through USBSTS.EINT.
#![no_std]
#![no_main]

extern crate alloc;

use zelqa_input::event::Input;
use zelqa_input::report::{Layout, Motion};

/// Serial bus controller, USB, xHCI: any vendor's.
mod ethernet;

const XHCI_CLASS: (u8, u8, u8) = (0x0c, 0x03, 0x30);

const TRB_BYTES: u64 = 16;
const RING_TRBS: usize = 256;
const RING_LINK_SLOT: usize = 255;

const USBCMD_RS: u32 = 1;
const USBCMD_HCRST: u32 = 1 << 1;
const USBCMD_INTE: u32 = 1 << 2;
const USBSTS_EINT: u32 = 1 << 3;
const USBSTS_HCE: u32 = 1 << 12;
const USBSTS_CNR: u32 = 1 << 11;
const USBSTS_HCH: u32 = 1;

const CMD_ENABLE_SLOT: u32 = 9;
const CMD_DISABLE_SLOT: u32 = 10;
const CMD_ADDRESS_DEVICE: u32 = 11;
const CMD_CONFIGURE_ENDPOINT: u32 = 12;
const CMD_EVALUATE_CONTEXT: u32 = 13;
const CMD_RESET_ENDPOINT: u32 = 14;
const CMD_STOP_ENDPOINT: u32 = 15;
const CMD_SET_TR_DEQUEUE: u32 = 16;
const CMD_NOOP: u32 = 23;

const EVT_TRANSFER: u32 = 32;
const EVT_CMD_COMPLETION: u32 = 33;
const COMPLETION_SUCCESS: u32 = 1;
const COMPLETION_SHORT_PACKET: u32 = 13;
const COMPLETION_STALL: u32 = 6;

const TRB_LINK: u32 = 6;
const TRB_NORMAL: u32 = 1;
const TRB_SETUP: u32 = 2;
const TRB_DATA: u32 = 3;
const TRB_STATUS: u32 = 4;
const TRB_TC: u32 = 2;
const TRB_IDT: u32 = 64;
const TRB_IOC: u32 = 32;
const TRB_DIR_IN: u32 = 1 << 16;

const PORTSC_CCS: u32 = 1;
const PORTSC_PED: u32 = 1 << 1;
const PORTSC_PR: u32 = 1 << 4;
const PORTSC_LWS: u32 = 1 << 16;
const PORTSC_CHANGE: u32 = 0x00FE_0000;

const DCI_EP0: u32 = 1;
const DCI_EP1_IN: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HidKind {
    Keyboard,
    Mouse,
    /// Reports as its own descriptor lays them out.
    Pointer(Layout),
}

/// Lets other work run for `ms` milliseconds.
fn now_ns() -> u64 {
    zelqa_rt::syscall(zelqa_rt::SYS_TIME, 0, 0, 0, 0)
}

fn pause_ms(ms: u64) {
    let end = now_ns() + ms * 1_000_000;
    while now_ns() < end {
        zelqa_rt::yield_now();
    }
}

fn rd32(a: u64) -> u32 {
    // A hypervisor can only decode plain loads and stores, and the compiler may pick
    // another form for a volatile access.
    #[cfg(target_arch = "aarch64")]
    {
        let v: u32;
        // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
        unsafe { core::arch::asm!("ldr {:w}, [{}]", out(reg) v, in(reg) a, options(nostack)) };
        v
    }
    #[cfg(not(target_arch = "aarch64"))]
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe {
        core::ptr::read_volatile(a as *const u32)
    }
}

fn wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window. The barrier
    // makes DMA memory written before it visible to the controller first.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("dsb sy", "str {:w}, [{}]", in(reg) v, in(reg) a, options(nostack))
    };
    #[cfg(not(target_arch = "aarch64"))]
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe {
        core::ptr::write_volatile(a as *mut u32, v)
    }
}

fn wr64(a: u64, v: u64) {
    wr32(a, v as u32);
    wr32(a + 4, (v >> 32) as u32);
}

fn dma_rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn dma_rd8(a: u64) -> u8 {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u8) }
}

fn dma_wr8(a: u64, v: u8) {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u8, v) }
}

fn put_bytes(a: u64, bytes: &[u8]) {
    for (i, b) in bytes.iter().enumerate() {
        dma_wr8(a + i as u64, *b);
    }
}

fn dma_wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn dma_wr64(a: u64, v: u64) {
    dma_wr32(a, v as u32);
    dma_wr32(a + 4, (v >> 32) as u32);
}

struct Dma {
    va: u64,
    pa: u64,
}

fn zero_page(va: u64) {
    // SAFETY: `va` is the start of a DMA page mapped writable into this Task.
    unsafe { core::ptr::write_bytes(va as *mut u8, 0, 4096) };
}

fn alloc_page() -> Result<Dma, &'static str> {
    let mut pa = 0u64;
    let va = zelqa_rt::dma_alloc(1, &mut pa);
    if va >= u64::MAX - 64 || pa == 0 || pa & 0xfff != 0 || va & 0xfff != 0 {
        return Err("DMA page allocation failed");
    }
    zero_page(va);
    Ok(Dma { va, pa })
}

/// A transfer or command ring in one DMA page. A Link TRB closes the segment
/// before a transfer descriptor would cross the end of the page.
struct Ring {
    va: u64,
    pa: u64,
    index: usize,
    cycle: bool,
}

impl Ring {
    fn new() -> Result<Self, &'static str> {
        let page = alloc_page()?;
        Ok(Self {
            va: page.va,
            pa: page.pa,
            index: 0,
            cycle: true,
        })
    }

    fn dequeue_ptr(&self) -> u64 {
        let at = self.pa + (self.index as u64) * TRB_BYTES;
        at | u64::from(self.cycle)
    }

    /// Makes room for `slots` consecutive TRBs, wrapping with a Link TRB if needed.
    fn reserve(&mut self, slots: usize) -> Result<(), &'static str> {
        if slots == 0 || slots > RING_LINK_SLOT {
            return Err("xHCI transfer descriptor is too long");
        }
        if self.index + slots > RING_LINK_SLOT {
            let at = self.va + (self.index as u64) * TRB_BYTES;
            dma_wr32(at, self.pa as u32);
            dma_wr32(at + 4, (self.pa >> 32) as u32);
            dma_wr32(at + 8, 0);
            dma_wr32(at + 12, (TRB_LINK << 10) | TRB_TC | u32::from(self.cycle));
            self.index = 0;
            self.cycle = !self.cycle;
        }
        Ok(())
    }

    fn push(&mut self, ptr: u64, status: u32, kind_flags: u32) -> Result<(), &'static str> {
        if self.index >= RING_LINK_SLOT {
            return Err("xHCI ring overflow");
        }
        let at = self.va + (self.index as u64) * TRB_BYTES;
        dma_wr32(at, ptr as u32);
        dma_wr32(at + 4, (ptr >> 32) as u32);
        dma_wr32(at + 8, status);
        dma_wr32(at + 12, kind_flags | u32::from(self.cycle));
        self.index += 1;
        Ok(())
    }
}

struct Controller {
    op: u64,
    rt: u64,
    db: u64,
    max_slots: u8,
    max_ports: u8,
    ctx_size: u64,
    dcbaa: Dma,
    cmd: Ring,
    evt: Dma,
    erst: Dma,
    evt_idx: usize,
    evt_cycle: bool,
    /// Gate the kernel signals when the controller interrupts.
    irq: u64,
    /// HID reports that arrived while a command was waited for.
    early: alloc::vec::Vec<[u32; 4]>,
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
        let params2 = rd32(mmio + 8);
        let scratchpads = u64::from(((params2 >> 21) & 0x1f) << 5 | params2 >> 27);
        // Bit 0 clear means 32-bit addresses only; DMA pages are all below 4 GiB.
        let ctx_size = if hcc & 4 != 0 { 64 } else { 32 };
        // DBOFF and RTSOFF are byte offsets from BAR 0.
        let dboff = u64::from(rd32(mmio + 0x14));
        let rtsoff = u64::from(rd32(mmio + 0x18));
        if dboff == 0 || rtsoff == 0 {
            return Err("xHCI doorbell or runtime offset is zero");
        }
        let dcbaa = alloc_page()?;
        if scratchpads > 0 {
            // Pages the controller keeps for itself: a table of them, then the pages.
            if scratchpads > 128 {
                return Err("xHCI asks for too many scratchpad pages");
            }
            let mut pa = 0u64;
            let va = zelqa_rt::dma_alloc(1 + scratchpads, &mut pa);
            if va >= u64::MAX - 64 || pa == 0 {
                return Err("scratchpad allocation failed");
            }
            for i in 0..scratchpads {
                dma_wr64(va + i * 8, pa + (1 + i) * 4096);
            }
            dma_wr64(dcbaa.va, pa);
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
            ctx_size,
            dcbaa,
            cmd: Ring::new()?,
            evt: alloc_page()?,
            erst: alloc_page()?,
            evt_idx: 0,
            evt_cycle: true,
            irq: 0,
            early: alloc::vec::Vec::new(),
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

        wr64(self.op + 0x18, self.cmd.dequeue_ptr());

        let gate = zelqa_rt::gate_create();
        if gate >= u64::MAX - 64 {
            return Err("could not create the xHCI IRQ gate");
        }
        if zelqa_rt::dev_irq(handle, gate) != 0 {
            return Err("could not bind the xHCI interrupt");
        }
        self.irq = gate;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        wr32(self.op, USBCMD_RS | USBCMD_INTE);
        self.wait_status(USBSTS_HCH, false, "xHCI did not start")?;
        if rd32(self.op + 4) & USBSTS_HCE != 0 {
            wr32(self.op + 4, USBSTS_HCE);
            return Err("xHCI reported a host controller error at start");
        }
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

    /// Sends one command TRB on the command ring and waits for its completion.
    fn command(
        &mut self,
        trb_type: u32,
        parameter: u64,
        slot: u8,
        what: &'static str,
    ) -> Result<u8, &'static str> {
        self.cmd.reserve(1)?;
        self.cmd
            .push(parameter, 0, (trb_type << 10) | (u32::from(slot) << 24))?;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        // Doorbell 0, target 0: new command TRBs on the command ring.
        wr32(self.db, 0);
        let mut events = 0usize;
        loop {
            let event = self.next_event(20_000_000)?.ok_or(what)?;
            events += 1;
            if events > 32 {
                return Err(what);
            }
            let typ = (event[3] >> 10) & 0x3f;
            if typ != EVT_CMD_COMPLETION {
                if typ == EVT_TRANSFER {
                    self.early.push(event);
                }
                continue;
            }
            let code = (event[2] >> 24) & 0xff;
            if code != COMPLETION_SUCCESS {
                return Err(what);
            }
            return Ok((event[3] >> 24) as u8);
        }
    }

    /// Waits for a transfer event for one slot and endpoint id; a failed one is an error.
    fn wait_transfer(
        &mut self,
        slot: u8,
        dci: u32,
        what: &'static str,
    ) -> Result<[u32; 4], &'static str> {
        let event = self.wait_transfer_event(slot, dci, what)?;
        let code = (event[2] >> 24) & 0xff;
        if code != COMPLETION_SUCCESS && code != COMPLETION_SHORT_PACKET {
            return Err("USB transfer did not complete successfully");
        }
        Ok(event)
    }

    /// The same, whatever the event says.
    fn wait_transfer_event(
        &mut self,
        slot: u8,
        dci: u32,
        what: &'static str,
    ) -> Result<[u32; 4], &'static str> {
        let mut events = 0usize;
        loop {
            let event = self.next_event(20_000_000)?.ok_or(what)?;
            events += 1;
            if events > 64 {
                return Err(what);
            }
            let typ = (event[3] >> 10) & 0x3f;
            if typ != EVT_TRANSFER {
                continue;
            }
            let event_slot = ((event[3] >> 24) & 0xff) as u8;
            let event_dci = (event[3] >> 16) & 0x1f;
            if event_slot != slot || event_dci != dci {
                continue;
            }
            return Ok(event);
        }
    }

    fn port_reg(&self, port: u8) -> u64 {
        self.op + 0x400 + u64::from(port - 1) * 0x10
    }

    /// Lists the connected ports, up to four, with their PORTSC value.
    fn connected_ports(&self) -> ([u8; 4], [u32; 4], usize) {
        let mut ports = [0u8; 4];
        let mut states = [0u32; 4];
        let mut count = 0usize;
        for p in 1..=self.max_ports {
            if count == ports.len() {
                break;
            }
            let v = rd32(self.port_reg(p));
            if v & PORTSC_CCS != 0 {
                ports[count] = p;
                states[count] = v;
                count += 1;
            }
        }
        (ports, states, count)
    }

    /// Resets one connected port and verifies the enabled U0 link; returns its speed.
    fn reset_port(&self, port: u8) -> Result<u8, &'static str> {
        let reg = self.port_reg(port);
        let before = rd32(reg);
        // Writing 1 to PED would disable the port.
        let write = (before & !(PORTSC_CHANGE | PORTSC_LWS | PORTSC_PED)) | PORTSC_PR;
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
                    let speed = ((v >> 10) & 0x0f) as u8;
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
        Ok(((rd32(reg) >> 10) & 0x0f) as u8)
    }
}

fn write_ep_context(
    dev: &Device,
    dci: u32,
    ep_type: u32,
    maxp: u16,
    interval: u8,
    ring: &Ring,
) {
    let base = dev.in_ctx.va + (u64::from(dci) + 1) * dev.ctx_size;
    dma_wr32(base, u32::from(interval) << 16);
    let ep_info2 = (3 << 1) | (ep_type << 3) | (u32::from(maxp) << 16);
    dma_wr32(base + 4, ep_info2);
    dma_wr64(base + 8, ring.dequeue_ptr());
    // Interrupt endpoints also need the most they move per service interval.
    let esit = if ep_type == 7 { u32::from(maxp) } else { 0 };
    dma_wr32(base + 16, (esit << 16) | u32::from(maxp));
}

struct Device {
    slot: u8,
    port: u8,
    speed: u8,
    ctx_size: u64,
    in_ctx: Dma,
    out_ctx: Dma,
    ep0: Ring,
    data: Dma,
    ep0_max_packet: u16,
}

impl Device {
    fn new(slot: u8, port: u8, speed: u8, ctx_size: u64) -> Result<Self, &'static str> {
        Ok(Self {
            slot,
            port,
            speed,
            ctx_size,
            in_ctx: alloc_page()?,
            out_ctx: alloc_page()?,
            ep0: Ring::new()?,
            data: alloc_page()?,
            ep0_max_packet: zelqa_input::usb::first_ep0_packet(speed),
        })
    }

    fn input_control(&self, drop: u32, add: u32) {
        dma_wr32(self.in_ctx.va, drop);
        dma_wr32(self.in_ctx.va + 4, add);
    }

    fn write_slot_context(&self, entries: u32) {
        let base = self.in_ctx.va + self.ctx_size;
        let dev_info = (u32::from(self.speed) << 20) | (entries << 27);
        dma_wr32(base, dev_info);
        dma_wr32(base + 4, u32::from(self.port) << 16);
        dma_wr32(base + 8, 0);
        dma_wr32(base + 12, 0);
    }

    fn write_ep0_context(&self) {
        let base = self.in_ctx.va + 2 * self.ctx_size;
        dma_wr32(base, 0);
        let info2 = (3 << 1) | (4 << 3) | (u32::from(self.ep0_max_packet) << 16);
        dma_wr32(base + 4, info2);
        dma_wr64(base + 8, self.ep0.dequeue_ptr());
        dma_wr32(base + 16, 8);
    }
}

impl Controller {
    fn address_device(&mut self, dev: &mut Device) -> Result<(), &'static str> {
        dma_wr64(
            self.dcbaa.va + u64::from(dev.slot) * 8,
            dev.out_ctx.pa,
        );
        zero_page(dev.in_ctx.va);
        dev.input_control(0, 0x3); // Slot Context + EP0
        dev.write_slot_context(1);
        dev.write_ep0_context();
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        let slot = self.command(
            CMD_ADDRESS_DEVICE,
            dev.in_ctx.pa,
            dev.slot,
            "Address Device did not complete",
        )?;
        if slot != dev.slot {
            return Err("Address Device returned the wrong slot");
        }
        Ok(())
    }

    fn update_ep0_max_packet(&mut self, dev: &mut Device, maxp: u16) -> Result<(), &'static str> {
        zero_page(dev.in_ctx.va);
        dev.input_control(0, 0x3);
        dev.write_slot_context(1);
        dev.write_ep0_context();
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        let slot = self.command(
            CMD_EVALUATE_CONTEXT,
            dev.in_ctx.pa,
            dev.slot,
            "Evaluate Context did not complete",
        )?;
        if slot != dev.slot {
            return Err("Evaluate Context returned the wrong slot");
        }
        Ok(())
    }

    fn configure_hid_endpoint(
        &mut self,
        dev: &Device,
        ring: &Ring,
        max_packet: u16,
        interval: u8,
    ) -> Result<(), &'static str> {
        zero_page(dev.in_ctx.va);
        dev.input_control(0, 0x1 | (1 << DCI_EP1_IN));
        dev.write_slot_context(DCI_EP1_IN);
        let interval = zelqa_input::usb::interrupt_interval(dev.speed, interval);
        write_ep_context(dev, DCI_EP1_IN, 7, max_packet, interval, ring);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        let slot = self.command(
            CMD_CONFIGURE_ENDPOINT,
            dev.in_ctx.pa,
            dev.slot,
            "Configure Endpoint did not complete",
        )?;
        if slot != dev.slot {
            return Err("Configure Endpoint returned the wrong slot");
        }
        Ok(())
    }

    fn configure_bulk_endpoints(
        &mut self,
        dev: &Device,
        in_ring: &Ring,
        in_dci: u32,
        in_maxp: u16,
        out_ring: &Ring,
        out_dci: u32,
        out_maxp: u16,
    ) -> Result<(), &'static str> {
        zero_page(dev.in_ctx.va);
        dev.input_control(0, 0x1 | (1 << in_dci) | (1 << out_dci));
        let entries = in_dci.max(out_dci);
        dev.write_slot_context(entries);
        write_ep_context(dev, in_dci, 6, in_maxp, 0, in_ring);
        write_ep_context(dev, out_dci, 2, out_maxp, 0, out_ring);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        let slot = self.command(
            CMD_CONFIGURE_ENDPOINT,
            dev.in_ctx.pa,
            dev.slot,
            "Configure Endpoint did not complete",
        )?;
        if slot != dev.slot {
            return Err("Configure Endpoint returned the wrong slot");
        }
        Ok(())
    }

    fn bulk_transfer(
        &mut self,
        slot: u8,
        dci: u32,
        ring: &mut Ring,
        pa: u64,
        len: u32,
        what: &'static str,
    ) -> Result<u32, &'static str> {
        ring.reserve(1)?;
        ring.push(pa, len, (TRB_NORMAL << 10) | TRB_IOC)?;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        wr32(self.db + u64::from(slot) * 4, dci);
        let event = self.wait_transfer(slot, dci, what)?;
        let residual = event[2] & 0x00ff_ffff;
        if residual > len {
            return Err("USB transfer returned a bad residual length");
        }
        Ok(len - residual)
    }

    /// A control transfer. A refusal (stall) is final; other failures are tried again.
    /// The control endpoint is usable afterwards either way.
    fn control_transfer(
        &mut self,
        dev: &mut Device,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
    ) -> Result<(), &'static str> {
        for _ in 0..3 {
            let code =
                self.control_once(dev, request_type, request, value, index, length)?;
            if code == COMPLETION_SUCCESS || code == COMPLETION_SHORT_PACKET {
                return Ok(());
            }
            zelqa_rt::say(&alloc::format!(
                "xhci: slot {} request {request_type:02x} {request:02x} value {value:04x} length {length}: code {code}\n",
                dev.slot
            ));
            // The endpoint is halted: reset it and go on after the failed transfer.
            // (After some errors it is not halted, and the reset itself is refused.)
            let endpoint = DCI_EP0 << 6; // lands in bits 16.. of the command
            let _ = self.command(CMD_RESET_ENDPOINT | endpoint, 0, dev.slot, "");
            self.command(
                CMD_SET_TR_DEQUEUE | endpoint,
                dev.ep0.dequeue_ptr(),
                dev.slot,
                "the control endpoint could not be restarted",
            )?;
            if code == COMPLETION_STALL {
                return Err("the USB device refused a request");
            }
        }
        Err("a USB control transfer failed three times")
    }

    /// One attempt at a control transfer; returns the completion code.
    fn control_once(
        &mut self,
        dev: &mut Device,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        length: u16,
    ) -> Result<u32, &'static str> {
        let dir_in = request_type & 0x80 != 0;
        let setup_bytes = [
            request_type,
            request,
            value as u8,
            (value >> 8) as u8,
            index as u8,
            (index >> 8) as u8,
            length as u8,
            (length >> 8) as u8,
        ];
        let mut setup = 0u64;
        for (i, b) in setup_bytes.iter().enumerate() {
            setup |= u64::from(*b) << (8 * i);
        }
        // Setup, data and status are transfer descriptors of their own (xHCI 4.11.2.2):
        // not chained, and only the status stage reports an event.
        let trbs = if length > 0 { 3 } else { 2 };
        dev.ep0.reserve(trbs)?;
        let trt = if length == 0 {
            0
        } else if dir_in {
            3
        } else {
            2
        };
        dev.ep0.push(
            setup,
            8,
            (TRB_SETUP << 10) | (trt << 16) | TRB_IDT,
        )?;
        if length > 0 {
            let dir = if dir_in { TRB_DIR_IN } else { 0 };
            dev.ep0.push(
                dev.data.pa,
                u32::from(length),
                (TRB_DATA << 10) | dir,
            )?;
        }
        // Status stage direction is opposite the data stage direction.
        let status_dir = if length > 0 && dir_in { 0 } else { TRB_DIR_IN };
        dev.ep0
            .push(0, 0, (TRB_STATUS << 10) | TRB_IOC | status_dir)?;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        wr32(self.db + u64::from(dev.slot) * 4, DCI_EP0);
        let event =
            self.wait_transfer_event(dev.slot, DCI_EP0, "control transfer did not complete")?;
        Ok((event[2] >> 24) & 0xff)
    }

    fn get_descriptor(
        &mut self,
        dev: &mut Device,
        desc_type: u8,
        index: u8,
        length: u16,
    ) -> Result<(), &'static str> {
        let value = (u16::from(desc_type) << 8) | u16::from(index);
        self.control_transfer(dev, 0x80, 0x06, value, 0, length)
    }
}

/// Reads the report descriptor of `interface` and finds the pointer in it.
fn read_layout(
    ctl: &mut Controller,
    dev: &mut Device,
    interface: u8,
    length: u16,
) -> Result<Option<Layout>, &'static str> {
    let mut bytes = [0u8; 1024];
    let Some(bytes) = bytes.get_mut(..usize::from(length)) else {
        return Ok(None);
    };
    // GET_DESCRIPTOR (report) is asked of the interface.
    ctl.control_transfer(dev, 0x81, 0x06, 0x2200, u16::from(interface), length)?;
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = dma_rd8(dev.data.va + i as u64);
    }
    Ok(Layout::parse(bytes))
}

struct Hid {
    slot: u8,
    kind: HidKind,
    ring: Ring,
    data: Dma,
    max_packet: u16,
}

impl Hid {
    /// Restarts the endpoint after a failed transfer and asks for the next report.
    fn restart(&mut self, ctl: &mut Controller) -> Result<(), &'static str> {
        let endpoint = DCI_EP1_IN << 6;
        let _ = ctl.command(CMD_RESET_ENDPOINT | endpoint, 0, self.slot, "");
        ctl.command(
            CMD_SET_TR_DEQUEUE | endpoint,
            self.ring.dequeue_ptr(),
            self.slot,
            "a HID endpoint could not be restarted",
        )?;
        self.post(ctl)
    }

    fn post(&mut self, ctl: &Controller) -> Result<(), &'static str> {
        self.ring.reserve(1)?;
        self.ring
            .push(self.data.pa, u32::from(self.max_packet), (TRB_NORMAL << 10) | TRB_IOC)?;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        wr32(ctl.db + u64::from(self.slot) * 4, DCI_EP1_IN);
        Ok(())
    }
}

struct Storage {
    slot: u8,
    in_dci: u32,
    out_dci: u32,
    in_ring: Ring,
    out_ring: Ring,
    buf: Dma,
    tag: u32,
}

enum DeviceKind {
    Hid(Hid),
    Storage(Storage),
    Network(ethernet::Card),
}

fn pattern(i: u32) -> u8 {
    (i as u8).wrapping_mul(7).wrapping_add(0x5a)
}

impl Storage {
    fn bulk_out(
        &mut self,
        ctl: &mut Controller,
        pa: u64,
        len: u32,
        what: &'static str,
    ) -> Result<(), &'static str> {
        let actual = ctl.bulk_transfer(
            self.slot,
            self.out_dci,
            &mut self.out_ring,
            pa,
            len,
            what,
        )?;
        if actual != len {
            return Err("USB bulk OUT transfer was short");
        }
        Ok(())
    }

    fn bulk_in(
        &mut self,
        ctl: &mut Controller,
        pa: u64,
        len: u32,
        what: &'static str,
    ) -> Result<u32, &'static str> {
        ctl.bulk_transfer(self.slot, self.in_dci, &mut self.in_ring, pa, len, what)
    }

    /// One Bulk-Only Transport command with one 10-byte SCSI CDB.
    fn bot(
        &mut self,
        ctl: &mut Controller,
        cdb: [u8; 10],
        data_len: u32,
        dir_in: bool,
    ) -> Result<(), &'static str> {
        self.tag = self.tag.wrapping_add(1);
        let va = self.buf.va;
        for i in 0..31u64 {
            dma_wr8(va + i, 0);
        }
        put_bytes(va, &0x4342_5355u32.to_le_bytes());
        put_bytes(va + 4, &self.tag.to_le_bytes());
        put_bytes(va + 8, &data_len.to_le_bytes());
        dma_wr8(va + 12, if dir_in { 0x80 } else { 0 });
        dma_wr8(va + 13, 0);
        dma_wr8(va + 14, 10);
        put_bytes(va + 15, &cdb);
        self.bulk_out(ctl, self.buf.pa, 31, "USB CBW OUT did not complete")?;
        if data_len > 0 {
            let data_pa = self.buf.pa + 64;
            if dir_in {
                let actual = self.bulk_in(ctl, data_pa, data_len, "USB data IN did not complete")?;
                if actual != data_len {
                    return Err("USB data IN transfer was short");
                }
            } else {
                self.bulk_out(ctl, data_pa, data_len, "USB data OUT did not complete")?;
            }
        }
        let actual = self.bulk_in(ctl, self.buf.pa + 1024, 13, "USB CSW IN did not complete")?;
        if actual != 13 {
            return Err("USB CSW was short");
        }
        let csw = self.buf.va + 1024;
        if dma_rd8(csw) != 0x55
            || dma_rd8(csw + 1) != 0x53
            || dma_rd8(csw + 2) != 0x42
            || dma_rd8(csw + 3) != 0x53
        {
            return Err("USB CSW signature is wrong");
        }
        let tag = u32::from_le_bytes([
            dma_rd8(csw + 4),
            dma_rd8(csw + 5),
            dma_rd8(csw + 6),
            dma_rd8(csw + 7),
        ]);
        if tag != self.tag {
            return Err("USB CSW tag does not match the CBW");
        }
        if dma_rd8(csw + 12) != 0 {
            return Err("USB storage command reported an error");
        }
        Ok(())
    }

    fn validate(&mut self, ctl: &mut Controller) -> Result<(), &'static str> {
        self.bot(ctl, [0u8; 10], 0, false)?;
        let mut cdb = [0u8; 10];
        cdb[0] = 0x12;
        cdb[4] = 36;
        self.bot(ctl, cdb, 36, true)?;
        let mut cdb = [0u8; 10];
        cdb[0] = 0x25;
        self.bot(ctl, cdb, 8, true)?;
        let cap = self.buf.va + 64;
        let last_lba = u32::from_be_bytes([
            dma_rd8(cap),
            dma_rd8(cap + 1),
            dma_rd8(cap + 2),
            dma_rd8(cap + 3),
        ]);
        let block_len = u32::from_be_bytes([
            dma_rd8(cap + 4),
            dma_rd8(cap + 5),
            dma_rd8(cap + 6),
            dma_rd8(cap + 7),
        ]);
        if block_len != 512 {
            return Err("USB storage block size is not 512");
        }
        if last_lba < 16 {
            return Err("USB storage capacity is too small");
        }
        let lba: u32 = 2;
        let data = self.buf.va + 64;
        for i in 0..512u32 {
            dma_wr8(data + u64::from(i), pattern(i));
        }
        let mut cdb = [0u8; 10];
        cdb[0] = 0x2a;
        cdb[2] = (lba >> 24) as u8;
        cdb[3] = (lba >> 16) as u8;
        cdb[4] = (lba >> 8) as u8;
        cdb[5] = lba as u8;
        cdb[8] = 1;
        self.bot(ctl, cdb, 512, false)?;
        for i in 0..512u32 {
            dma_wr8(data + u64::from(i), 0);
        }
        let mut cdb = [0u8; 10];
        cdb[0] = 0x28;
        cdb[2] = (lba >> 24) as u8;
        cdb[3] = (lba >> 16) as u8;
        cdb[4] = (lba >> 8) as u8;
        cdb[5] = lba as u8;
        cdb[8] = 1;
        self.bot(ctl, cdb, 512, true)?;
        for i in 0..512u32 {
            if dma_rd8(data + u64::from(i)) != pattern(i) {
                return Err("USB storage read-back data mismatch");
            }
        }
        Ok(())
    }
}

/// Reads the device and configuration descriptors, checks for a HID boot
/// keyboard or mouse interface or a bulk-only mass storage interface, sets the
/// configuration and configures the endpoints.
fn setup_device(ctl: &mut Controller, dev: &mut Device) -> Result<Option<DeviceKind>, &'static str> {
    ctl.get_descriptor(dev, 1, 0, 8)?;
    let bcd_usb = u16::from_le_bytes([dma_rd8(dev.data.va + 2), dma_rd8(dev.data.va + 3)]);
    let maxp0 = if dev.speed >= 4 && bcd_usb >= 0x0300 {
        512u16
    } else {
        u16::from(dma_rd8(dev.data.va + 7))
    };
    if maxp0 == 0 || maxp0 > 512 || !maxp0.is_power_of_two() {
        return Err("USB device reported a bad EP0 packet size");
    }
    if maxp0 != dev.ep0_max_packet {
        dev.ep0_max_packet = maxp0;
        ctl.update_ep0_max_packet(dev, maxp0)?;
    }
    ctl.get_descriptor(dev, 1, 0, 18)?;
    let num_configs = dma_rd8(dev.data.va + 17);
    if num_configs == 0 {
        return Err("USB device has no configuration");
    }

    // A network card often has a maker's own configuration first and the standard one
    // after it, so every configuration is looked at for one.
    for index in 0..num_configs.min(4) {
        ctl.get_descriptor(dev, 2, index, 9)?;
        let total = u16::from_le_bytes([dma_rd8(dev.data.va + 2), dma_rd8(dev.data.va + 3)]);
        if !(9..=1024).contains(&total) {
            continue;
        }
        ctl.get_descriptor(dev, 2, index, total)?;
        let mut bytes = [0u8; 1024];
        for (i, byte) in bytes[..usize::from(total)].iter_mut().enumerate() {
            *byte = dma_rd8(dev.data.va + i as u64);
        }
        if let Some(card) = zelqa_input::usb::ethernet(&bytes[..usize::from(total)]) {
            return ethernet::set_up(ctl, dev, card).map(|c| Some(DeviceKind::Network(c)));
        }
    }

    ctl.get_descriptor(dev, 2, 0, 9)?;
    let total = u16::from_le_bytes([dma_rd8(dev.data.va + 2), dma_rd8(dev.data.va + 3)]);
    if !(9..=1024).contains(&total) {
        return Err("USB configuration descriptor length is out of range");
    }
    ctl.get_descriptor(dev, 2, 0, total)?;

    let mut config_value = 0u8;
    let mut interface = 0u8;
    let mut pending: Option<HidKind> = None;
    let mut found_hid: Option<(HidKind, u8, u8, u16, u8)> = None;
    // The first other HID interface that could be a tablet:
    // (interface, report descriptor length, max packet, interval).
    let mut tablet: Option<(u8, u16, u16, u8)> = None;
    let mut other_hid: Option<(u8, u16)> = None;
    let mut boot_report_length = 0u16;
    let mut storage_interface = false;
    let mut bulk_in: Option<(u32, u16)> = None;
    let mut bulk_out: Option<(u32, u16)> = None;
    let mut off = 0usize;
    while off + 2 <= usize::from(total) {
        let len = usize::from(dma_rd8(dev.data.va + off as u64));
        let dtype = dma_rd8(dev.data.va + off as u64 + 1);
        if len < 2 || off + len > usize::from(total) {
            return Err("USB configuration descriptor is malformed");
        }
        let at = dev.data.va + off as u64;
        match dtype {
            2 if len >= 9 => {
                config_value = dma_rd8(at + 5);
            }
            4 if len >= 9 => {
                interface = dma_rd8(at + 2);
                let class = dma_rd8(at + 5);
                let subclass = dma_rd8(at + 6);
                let protocol = dma_rd8(at + 7);
                pending = if class == 3 && subclass == 1 {
                    match protocol {
                        1 => Some(HidKind::Keyboard),
                        2 => Some(HidKind::Mouse),
                        _ => None,
                    }
                } else {
                    None
                };
                other_hid = (class == 3 && pending.is_none()).then_some((interface, 0));
                storage_interface = class == 8 && subclass == 6 && protocol == 0x50;
            }
            // The HID descriptor gives the length of the report descriptor.
            0x21 if len >= 9 => {
                let report = u16::from_le_bytes([dma_rd8(at + 7), dma_rd8(at + 8)]);
                if let Some((_, length)) = other_hid.as_mut() {
                    *length = report;
                } else if matches!(pending, Some(HidKind::Mouse)) {
                    boot_report_length = report;
                }
            }
            5 if len >= 7 => {
                let addr = dma_rd8(at + 2);
                let attrs = dma_rd8(at + 3);
                let maxp = u16::from_le_bytes([dma_rd8(at + 4), dma_rd8(at + 5)]) & 0x07ff;
                if let Some(kind) = pending {
                    if addr == 0x81 && attrs & 3 == 3 && found_hid.is_none() {
                        let interval = dma_rd8(at + 6);
                        if maxp == 0 || maxp > 64 {
                            return Err("USB HID endpoint packet size is out of range");
                        }
                        found_hid = Some((kind, interface, addr, maxp, interval));
                    }
                }
                if let Some((number, length)) = other_hid
                    && addr == 0x81
                    && attrs & 3 == 3
                    && tablet.is_none()
                    && (1..=1024).contains(&length)
                    && (1..=64).contains(&maxp)
                {
                    tablet = Some((number, length, maxp, dma_rd8(at + 6)));
                }
                if storage_interface && attrs & 3 == 2 {
                    let ep = u32::from(addr & 0x0f);
                    if ep != 0 && maxp > 0 && maxp <= 1024 {
                        if addr & 0x80 != 0 {
                            if bulk_in.is_none() {
                                bulk_in = Some((ep * 2 + 1, maxp));
                            }
                        } else if bulk_out.is_none() {
                            bulk_out = Some((ep * 2, maxp));
                        }
                    }
                }
            }
            _ => {}
        }
        off += len;
    }
    if let Some((mut kind, interface, _endpoint, max_packet, interval)) = found_hid {
        if config_value == 0 {
            return Err("USB configuration has no configuration value");
        }
        ctl.control_transfer(dev, 0x00, 0x09, u16::from(config_value), 0, 0)?;
        // A boot report of a mouse is three bytes: no wheel. So a mouse is asked what
        // its own reports hold, and keeps them when they have a wheel in them. Keyboards,
        // and mice without one or that cannot say, are asked for boot reports.
        let own = match kind {
            HidKind::Mouse => read_layout(ctl, dev, interface, boot_report_length)
                .ok()
                .flatten(),
            _ => None,
        };
        match own.filter(|layout| layout.has_wheel()) {
            Some(layout) => {
                // SET_PROTOCOL 1: its own reports. One that refuses sends them anyway.
                let _ = ctl.control_transfer(dev, 0x21, 0x0b, 1, u16::from(interface), 0);
                kind = HidKind::Pointer(layout);
            }
            None => {
                let boot = ctl.control_transfer(dev, 0x21, 0x0b, 0, u16::from(interface), 0);
                if boot.is_err()
                    && let Some(layout) = own
                {
                    kind = HidKind::Pointer(layout);
                }
            }
        }
        let ring = Ring::new()?;
        ctl.configure_hid_endpoint(dev, &ring, max_packet, interval)?;
        return Ok(Some(DeviceKind::Hid(Hid {
            slot: dev.slot,
            kind,
            ring,
            data: Dma {
                va: dev.data.va,
                pa: dev.data.pa,
            },
            max_packet,
        })));
    }
    if let Some((interface, length, max_packet, interval)) = tablet {
        if config_value == 0 {
            return Err("USB configuration has no configuration value");
        }
        ctl.control_transfer(dev, 0x00, 0x09, u16::from(config_value), 0, 0)?;
        let Some(layout) = read_layout(ctl, dev, interface, length)? else {
            return Ok(None);
        };
        let ring = Ring::new()?;
        ctl.configure_hid_endpoint(dev, &ring, max_packet, interval)?;
        return Ok(Some(DeviceKind::Hid(Hid {
            slot: dev.slot,
            kind: HidKind::Pointer(layout),
            ring,
            data: Dma {
                va: dev.data.va,
                pa: dev.data.pa,
            },
            max_packet,
        })));
    }
    if let (Some((in_dci, in_maxp)), Some((out_dci, out_maxp))) = (bulk_in, bulk_out) {
        if config_value == 0 {
            return Err("USB configuration has no configuration value");
        }
        ctl.control_transfer(dev, 0x00, 0x09, u16::from(config_value), 0, 0)?;
        let in_ring = Ring::new()?;
        let out_ring = Ring::new()?;
        ctl.configure_bulk_endpoints(
            dev,
            &in_ring,
            in_dci,
            in_maxp,
            &out_ring,
            out_dci,
            out_maxp,
        )?;
        let buf = alloc_page()?;
        return Ok(Some(DeviceKind::Storage(Storage {
            slot: dev.slot,
            in_dci,
            out_dci,
            in_ring,
            out_ring,
            buf,
            tag: 0,
        })));
    }
    Ok(None)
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

/// What a keyboard reports in every place when it cannot tell which keys are down (HID
/// Usage Tables, keyboard page: ErrorRollOver).
const ROLL_OVER: u8 = 0x01;

fn key_in(list: &[u8], usage: u8) -> bool {
    list.iter().any(|&k| k == usage)
}

/// Never returns: the Task has nothing left to do and must not spin.
fn sleep_forever() -> ! {
    let gate = zelqa_rt::gate_create();
    let mut buf = [0u8; 8];
    loop {
        let _ = zelqa_rt::recv(gate, &mut buf);
    }
}

/// Where input events go, once the display service has published its Gate.
struct Sink(u64);

impl Sink {
    fn send(&mut self, event: Input) {
        let bytes = event.encode();
        // Twice at most: when the display has ended, its replacement has a new Gate.
        for _ in 0..2 {
            if self.0 == 0 {
                let gate = zelqa_rt::reg_lookup("input");
                if gate >= u64::MAX - 64 {
                    return; // no display yet: the event has nowhere to go
                }
                self.0 = gate;
            }
            // The queue is short. A full one makes `send` wait until some of it is read;
            // it only refuses while another Task already waits.
            let mut rc = zelqa_rt::send(self.0, &bytes);
            while rc == zelqa_rt::ERR_BUSY {
                zelqa_rt::yield_now();
                rc = zelqa_rt::send(self.0, &bytes);
            }
            if rc < u64::MAX - 64 {
                return;
            }
            let _ = zelqa_rt::close(self.0);
            self.0 = 0;
        }
    }
}

/// Turns HID boot reports into events, sleeping between interrupts.
fn serve(
    ctl: &mut Controller,
    mut keyboard: Option<Hid>,
    mut mouse: Option<Hid>,
    mut tablet: Option<Hid>,
    mut network: Option<ethernet::Card>,
) -> Result<(), &'static str> {
    if let Some(card) = network.as_mut() {
        if card.open(ctl)? {
            zelqa_rt::say("xhci: network card\n");
        } else {
            zelqa_rt::say("xhci: there is a network card already\n");
        }
    }
    if let Some(k) = keyboard.as_mut() {
        k.post(ctl)?;
    }
    if let Some(m) = mouse.as_mut() {
        m.post(ctl)?;
    }
    if let Some(t) = tablet.as_mut() {
        t.post(ctl)?;
    }
    for (found, name) in [
        (keyboard.is_some(), "xhci: keyboard\n"),
        (mouse.is_some(), "xhci: mouse\n"),
        (tablet.is_some(), "xhci: pointer with its own report format\n"),
    ] {
        if found {
            zelqa_rt::say(name);
        }
    }
    zelqa_rt::say("xhci: input ready\n");
    let mut reported = false;
    let mut failures = 0u32;
    let mut sink = Sink(0);
    let mut held = zelqa_input::Held::default();
    let mut prev_mods = 0u8;
    let mut prev_keys = [0u8; 6];
    let mut wake = [0u8; 8];
    loop {
        // Acknowledge the interrupt before draining: anything that arrives
        // after this raises a new one.
        wr32(ctl.rt + 0x20, 0b11);
        wr32(ctl.op + 4, USBSTS_EINT);
        loop {
            let event = match ctl.early.is_empty() {
                false => ctl.early.remove(0),
                true => match ctl.next_event(0)? {
                    Some(event) => event,
                    None => break,
                },
            };
            if (event[3] >> 10) & 0x3f != EVT_TRANSFER {
                continue;
            }
            if let Some(card) = network.as_mut() {
                match card.take(ctl, &event) {
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(why) => {
                        // Unplugged, most likely: the keyboard goes on without it.
                        zelqa_rt::say(&alloc::format!("xhci: {why}\n"));
                        network = None;
                        continue;
                    }
                }
            }
            if (event[3] >> 16) & 0x1f != DCI_EP1_IN {
                continue;
            }
            let code = (event[2] >> 24) & 0xff;
            let ok = code == COMPLETION_SUCCESS || code == COMPLETION_SHORT_PACKET;
            let slot = ((event[3] >> 24) & 0xff) as u8;
            if !reported {
                reported = true;
                zelqa_rt::say(if ok {
                    "xhci: first report\n"
                } else {
                    "xhci: first report failed\n"
                });
            }
            if ok {
                failures = 0;
            } else {
                // One lost packet must not end the device; an unplugged one never
                // comes back, so stop asking after a while.
                failures += 1;
                let device = [&mut keyboard, &mut mouse, &mut tablet]
                    .into_iter()
                    .find(|d| d.as_ref().is_some_and(|h| h.slot == slot));
                if let Some(device) = device
                    && let Some(hid) = device
                    && (failures > 50 || hid.restart(ctl).is_err())
                {
                    zelqa_rt::say("xhci: lost a device\n");
                    *device = None;
                    // Nobody will ever let go of the keys on a keyboard that is gone.
                    if keyboard.is_none() {
                        let mods = (0..8u8).filter(|b| prev_mods & (1 << b) != 0).map(|b| 0xe0 + b);
                        for usage in mods.chain(prev_keys.into_iter().filter(|&u| u != 0)) {
                            if let Some(code) = zelqa_input::hid::evdev_key(usage) {
                                let kind = zelqa_input::EventKind::Release;
                                sink.send(Input::Key { code, kind });
                            }
                        }
                        held = zelqa_input::Held::default();
                        prev_mods = 0;
                        prev_keys = [0; 6];
                    }
                }
                continue;
            }
            if let Some(k) = keyboard.as_mut().filter(|k| k.slot == slot) {
                let mods = dma_rd8(k.data.va);
                let mut now = [0u8; 6];
                for (i, usage) in now.iter_mut().enumerate() {
                    *usage = dma_rd8(k.data.va + 2 + i as u64);
                }
                k.post(ctl)?;
                // Too many keys at once: the report says nothing about which are down.
                if now.contains(&ROLL_OVER) {
                    continue;
                }
                let time = now_ns();
                let mut key = |usage: u8, down: bool| {
                    if let Some(code) = zelqa_input::hid::evdev_key(usage) {
                        held.key(code, down, time);
                        let kind = if down {
                            zelqa_input::EventKind::Press
                        } else {
                            zelqa_input::EventKind::Release
                        };
                        sink.send(Input::Key { code, kind });
                    }
                };
                for bit in 0..8u8 {
                    if (prev_mods ^ mods) & (1 << bit) != 0 {
                        key(0xe0 + bit, mods & (1 << bit) != 0);
                    }
                }
                for &usage in prev_keys.iter().filter(|&&u| u != 0) {
                    if !key_in(&now, usage) {
                        key(usage, false);
                    }
                }
                for &usage in now.iter().filter(|&&u| u != 0) {
                    if !key_in(&prev_keys, usage) {
                        key(usage, true);
                    }
                }
                prev_mods = mods;
                prev_keys = now;
            } else if let Some(m) = mouse.as_mut().filter(|m| m.slot == slot) {
                let buttons = dma_rd8(m.data.va);
                let dx = i16::from(dma_rd8(m.data.va + 1) as i8);
                let dy = i16::from(dma_rd8(m.data.va + 2) as i8);
                m.post(ctl)?;
                sink.send(Input::Pointer { dx, dy, buttons });
            } else if let Some(t) = tablet.as_mut().filter(|t| t.slot == slot) {
                let mut report = [0u8; 64];
                let report = &mut report[..usize::from(t.max_packet)];
                for (i, b) in report.iter_mut().enumerate() {
                    *b = dma_rd8(t.data.va + i as u64);
                }
                t.post(ctl)?;
                if let HidKind::Pointer(layout) = t.kind {
                    let steps = layout.wheel(report);
                    match layout.decode(report) {
                        Some(Motion::At { x, y, buttons }) => {
                            sink.send(Input::Position { x, y, buttons });
                        }
                        Some(Motion::By { dx, dy, buttons }) => {
                            sink.send(Input::Pointer { dx, dy, buttons });
                        }
                        None => {}
                    }
                    if steps != 0 {
                        sink.send(Input::Wheel { steps });
                    }
                }
            }
        }
        if let Some(card) = network.as_mut()
            && let Err(why) = card.pump(ctl)
        {
            zelqa_rt::say(&alloc::format!("xhci: {why}\n"));
            network = None;
        }
        // The timer wakes this Task every 8 ms, which is when a held key can repeat.
        if let Some(code) = held.due(now_ns()) {
            let kind = zelqa_input::EventKind::Repeat;
            sink.send(Input::Key { code, kind });
        }
        let _ = zelqa_rt::recv(ctl.irq, &mut wake);
    }
}

fn run(handle: u64, normal: bool) -> Result<(), &'static str> {
    let mmio = zelqa_rt::dev_mmio(handle, 0);
    if mmio >= u64::MAX - 64 {
        return Err("could not map the xHCI BAR 0");
    }
    let mut ctl = Controller::new(mmio)?;
    ctl.reset()?;
    ctl.start(handle)?;

    // Core bring-up proved by the xhci test: Enable Slot, No Op and port reset.
    let first_slot = match ctl.command(CMD_ENABLE_SLOT, 0, 0, "Enable Slot did not complete") {
        Ok(s) if s != 0 && s <= ctl.max_slots => s,
        Ok(_) => return Err("Enable Slot returned an invalid slot id"),
        Err(why) => return Err(why),
    };
    ctl.command(CMD_NOOP, 0, 0, "No Op command did not complete")?;
    // The controller's reset resets the devices too: let them finish and settle
    // (USB 2.0, 7.1.7.3: 100 ms) before touching a port.
    pause_ms(100);
    let (ports, _states, count) = ctl.connected_ports();
    if count == 0 {
        if normal {
            zelqa_rt::say("xhci: no USB device\n");
            sleep_forever();
        }
        return Err("no USB device is connected to xHCI");
    }

    // M17 T4/T5: address every connected device and configure HID or storage.
    let mut keyboard: Option<Hid> = None;
    let mut mouse: Option<Hid> = None;
    let mut storage: Option<Storage> = None;
    let mut tablet: Option<Hid> = None;
    let mut network: Option<ethernet::Card> = None;
    for (i, &port) in ports[..count].iter().enumerate() {
        // A device answers address 0 from its reset until it is addressed, so the next
        // one is reset only after that. A failed device is tried again from its reset.
        let mut attempt = 0;
        let kind = loop {
            attempt += 1;
            let slot = if i == 0 && attempt == 1 {
                first_slot
            } else {
                match ctl.command(CMD_ENABLE_SLOT, 0, 0, "Enable Slot did not complete") {
                    Ok(s) if s != 0 && s <= ctl.max_slots => s,
                    _ => break None,
                }
            };
            let set_up = ctl.reset_port(port).and_then(|speed| {
                if i == 0 && attempt == 1 {
                    say_field("xhci: slot ", first_slot);
                    say_field("xhci: port ", port);
                    zelqa_rt::say("xhci-ok\n");
                }
                // Recovery time after a reset (USB 2.0, 7.1.7.5: at least 10 ms).
                pause_ms(20);
                let mut dev = Device::new(slot, port, speed, ctl.ctx_size)?;
                ctl.address_device(&mut dev)?;
                pause_ms(5);
                setup_device(&mut ctl, &mut dev)
            });
            match set_up {
                Ok(kind) => break kind,
                Err(why) if !normal => return Err(why),
                Err(why) => {
                    zelqa_rt::say(&alloc::format!(
                        "xhci: port {port} attempt {attempt}: {why}\n"
                    ));
                    let _ = ctl.command(CMD_DISABLE_SLOT, 0, slot, "");
                    // On a real machine one odd device must not take the keyboard down.
                    if attempt == 4 {
                        break None;
                    }
                    pause_ms(50);
                }
            }
        };
        match kind {
            Some(DeviceKind::Hid(hid)) => match hid.kind {
                HidKind::Keyboard if keyboard.is_none() => keyboard = Some(hid),
                HidKind::Mouse if mouse.is_none() => mouse = Some(hid),
                HidKind::Pointer(_) if tablet.is_none() => tablet = Some(hid),
                _ => {}
            },
            Some(DeviceKind::Storage(store)) if storage.is_none() => storage = Some(store),
            Some(DeviceKind::Network(card)) if network.is_none() => network = Some(card),
            _ => {}
        }
    }
    if normal {
        // Never the storage check here: it writes to the stick.
        if keyboard.is_none() && mouse.is_none() && tablet.is_none() && network.is_none() {
            zelqa_rt::say("xhci: no keyboard, mouse or network card\n");
            sleep_forever();
        }
        return serve(&mut ctl, keyboard, mouse, tablet, network);
    }
    if let Some(mut store) = storage {
        store.validate(&mut ctl)?;
        zelqa_rt::say("xhci-storage-ok\n");
        loop {
            zelqa_rt::yield_now();
        }
    }
    // A mouse with a wheel keeps its own report format, and is told by what it says.
    let Some(mouse) = mouse.or(tablet) else {
        loop {
            zelqa_rt::yield_now();
        }
    };
    let (Some(mut keyboard), mut mouse) = (keyboard, mouse) else {
        loop {
            zelqa_rt::yield_now();
        }
    };
    keyboard.post(&ctl)?;
    mouse.post(&ctl)?;
    zelqa_rt::say("xhci-hid-ready\n");

    let mut keys = zelqa_input::Keyboard::new(zelqa_input::Layout::Norwegian);
    let expected = ['a', 'ø', 'æ', 'å', 'Æ'];
    let mut matched = 0usize;
    let mut prev_mods = 0u8;
    let mut prev_keys = [0u8; 6];
    let mut mouse_dx = 0i32;
    loop {
        let Some(event) = ctl.next_event(4_000_000)? else {
            continue;
        };
        let typ = (event[3] >> 10) & 0x3f;
        if typ != EVT_TRANSFER {
            continue;
        }
        let code = (event[2] >> 24) & 0xff;
        if code != COMPLETION_SUCCESS && code != COMPLETION_SHORT_PACKET {
            return Err("HID interrupt transfer failed");
        }
        let slot = ((event[3] >> 24) & 0xff) as u8;
        let dci = (event[3] >> 16) & 0x1f;
        if dci != DCI_EP1_IN {
            continue;
        }
        if slot == keyboard.slot {
            let mods = dma_rd8(keyboard.data.va);
            for bit in 0..8u8 {
                let old = prev_mods & (1 << bit) != 0;
                let now = mods & (1 << bit) != 0;
                if old != now
                    && let Some(key_code) = zelqa_input::hid::evdev_key(0xe0 + bit)
                {
                    let kind = if now {
                        zelqa_input::EventKind::Press
                    } else {
                        zelqa_input::EventKind::Release
                    };
                    keys.handle(key_code, kind);
                }
            }
            let mut now_keys = [0u8; 6];
            for (i, slot_ref) in now_keys.iter_mut().enumerate() {
                *slot_ref = dma_rd8(keyboard.data.va + 2 + i as u64);
            }
            for &usage in &now_keys {
                if usage == 0 || key_in(&prev_keys, usage) {
                    continue;
                }
                if let Some(key_code) = zelqa_input::hid::evdev_key(usage)
                    && let Some(zelqa_input::KeyOut::Char(c)) =
                        keys.handle(key_code, zelqa_input::EventKind::Press)
                    && matched < expected.len()
                    && c == expected[matched]
                {
                    matched += 1;
                }
            }
            for &usage in &prev_keys {
                if usage == 0 || key_in(&now_keys, usage) {
                    continue;
                }
                if let Some(key_code) = zelqa_input::hid::evdev_key(usage) {
                    keys.handle(key_code, zelqa_input::EventKind::Release);
                }
            }
            prev_mods = mods;
            prev_keys = now_keys;
            keyboard.post(&ctl)?;
        } else if slot == mouse.slot {
            if let HidKind::Pointer(layout) = mouse.kind {
                let mut report = [0u8; 64];
                let report = &mut report[..usize::from(mouse.max_packet).min(64)];
                for (i, byte) in report.iter_mut().enumerate() {
                    *byte = dma_rd8(mouse.data.va + i as u64);
                }
                if let Some(Motion::By { dx, .. }) = layout.decode(report) {
                    mouse_dx += i32::from(dx);
                }
            } else {
                mouse_dx += i32::from(dma_rd8(mouse.data.va + 1) as i8);
            }
            mouse.post(&ctl)?;
        } else {
            continue;
        }
        if matched == expected.len() && mouse_dx == 17 {
            zelqa_rt::say("xhci-hid-ok\n");
            loop {
                zelqa_rt::yield_now();
            }
        }
    }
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
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let normal = (a0 >> 34) & 1 != 0;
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
        if (info.class, info.subclass, info.prog_if) != XHCI_CLASS {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            report_bad("could not open the xHCI device");
        }
        match run(handle, normal) {
            Ok(()) => loop {
                zelqa_rt::yield_now();
            },
            Err(why) => {
                zelqa_rt::close(handle);
                report_bad(why);
            }
        }
    }
}
