// SPDX-License-Identifier: Apache-2.0
//! e1000e driver (M17 T8): MMIO register setup, MAC address read from the
//! receive address registers, legacy RX and TX descriptor rings with DMA
//! buffers, an ARP request/reply with the QEMU user-network gateway, and an
//! ICMP echo request/reply (ping) to the same gateway.
//!
//! The driver is a user-space service (`kind = driver`) matched to the QEMU
//! e1000e PCI function (`8086:10d3`). It maps BAR 0 with `SYS_DEV_MMIO`, uses
//! `SYS_DMA_ALLOC` for the rings and buffers, and binds the device interrupt
//! to a Gate with `SYS_DEV_IRQ`. Interrupts stay masked and completions are
//! polled so the test is deterministic.
//!
//! On a normal boot there is no self-test: the card is given to the kernel's network
//! stack, and frames are carried both ways for as long as the machine runs.
#![no_std]
#![no_main]

const E1000E_VENDOR: u16 = 0x8086;
const E1000E_DEVICE: u16 = 0x10d3;
/// The wired card of an Arrow Lake laptop (I219): the same registers and rings.
const I219_DEVICE: u16 = 0x57a1;

const REG_CTRL: u64 = 0x0000;
const REG_STATUS: u64 = 0x0008;
const REG_EERD: u64 = 0x0014;
const REG_ICR: u64 = 0x00c0;
const REG_IMS: u64 = 0x00d0;
const REG_IMC: u64 = 0x00d8;
const REG_RCTL: u64 = 0x0100;
const REG_TCTL: u64 = 0x0400;
const REG_TIPG: u64 = 0x0410;
const REG_RDBAL: u64 = 0x2800;
const REG_RDBAH: u64 = 0x2804;
const REG_RDLEN: u64 = 0x2808;
const REG_RDH: u64 = 0x2810;
const REG_RDT: u64 = 0x2818;
const REG_TDBAL: u64 = 0x3800;
const REG_TDBAH: u64 = 0x3804;
const REG_TDLEN: u64 = 0x3808;
const REG_TDH: u64 = 0x3810;
const REG_TDT: u64 = 0x3818;
const REG_RAL0: u64 = 0x5400;
const REG_RAH0: u64 = 0x5404;

const CTRL_RST: u32 = 1 << 26;
const CTRL_SLU: u32 = 1 << 6;
const RCTL_EN: u32 = 1 << 1;
const RCTL_BAM: u32 = 1 << 15;
const RCTL_SECRC: u32 = 1 << 26;
const TCTL_EN: u32 = 1 << 1;
const TCTL_PSP: u32 = 1 << 3;
const TX_CMD: u8 = 0x01 | 0x02 | 0x08; // EOP | IFCS | RS
const DESC_DD: u8 = 0x01;

const RING_DESC: usize = 8;
const RING_BYTES: usize = RING_DESC * 16;
const RX_BUF: usize = 2048;
/// A whole frame: 14 bytes of header and 1500 of content fit with room to spare.
const TX_BUF: usize = 2048;
/// How long the pump sleeps when there was nothing to do, and after much of nothing.
const SOON_NS: u64 = 5_000_000;
const LATER_NS: u64 = 50_000_000;
const CALM: u32 = 200;

const OUR_IP: [u8; 4] = [10, 0, 2, 15];
const GW_IP: [u8; 4] = [10, 0, 2, 2];
const EXPECTED_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x57];
const ICMP_PAYLOAD: &[u8] = b"ZELQA-E1000E-OK!";

fn rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn dma_rd8(a: u64) -> u8 {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u8) }
}

fn dma_rd16(a: u64) -> u16 {
    // SAFETY: `a` is a 2-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u16) }
}

fn dma_wr8(a: u64, v: u8) {
    // SAFETY: `a` is inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u8, v) }
}

fn dma_wr16(a: u64, v: u16) {
    // SAFETY: `a` is a 2-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u16, v) }
}

fn dma_wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

struct Dma {
    va: u64,
    pa: u64,
}

fn alloc_dma(pages: u64) -> Result<Dma, &'static str> {
    let mut pa = 0u64;
    let va = zelqa_rt::dma_alloc(pages, &mut pa);
    if va >= u64::MAX - 64 || pa == 0 || pa & 0xfff != 0 || va & 0xfff != 0 {
        return Err("DMA allocation failed");
    }
    // SAFETY: `va` is the start of `pages` zeroed DMA pages mapped writable into this Task.
    unsafe { core::ptr::write_bytes(va as *mut u8, 0, (pages * 4096) as usize) }
    Ok(Dma { va, pa })
}

fn wait_true<F: FnMut() -> bool>(mut f: F, what: &'static str) -> Result<(), &'static str> {
    let mut spins = 0u64;
    loop {
        if f() {
            return Ok(());
        }
        spins += 1;
        if spins % 1024 == 0 {
            zelqa_rt::yield_now();
        }
        if spins > 20_000_000 {
            return Err(what);
        }
    }
}

fn checksum(data: &[u8]) -> u16 {
    let mut sum = 0u32;
    let mut i = 0;
    while i + 1 < data.len() {
        sum += u32::from(u16::from_be_bytes([data[i], data[i + 1]]));
        i += 2;
    }
    if i < data.len() {
        sum += u32::from(data[i]) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

struct Controller {
    mmio: u64,
    mac: [u8; 6],
    rx_ring: Dma,
    rx_bufs: Dma,
    tx_ring: Dma,
    tx_bufs: Dma,
    rx_next: usize,
    tx_next: usize,
    /// Rings when the card interrupts, and when an alarm set on it goes off.
    gate: u64,
}

impl Controller {
    fn read_eeprom_word(&self, addr: u32) -> Result<u16, &'static str> {
        wr32(self.mmio + REG_EERD, 1 | (addr << 2));
        wait_true(
            || rd32(self.mmio + REG_EERD) & 2 != 0,
            "e1000e EEPROM read timed out",
        )?;
        Ok(((rd32(self.mmio + REG_EERD) >> 16) & 0xffff) as u16)
    }

    fn new(mmio: u64, handle: u64, normal: bool) -> Result<Self, &'static str> {
        if mmio == 0 || mmio >= u64::MAX - 64 || mmio & 0xfff != 0 {
            return Err("e1000e BAR 0 is not mapped");
        }
        let gate = zelqa_rt::gate_create();
        if gate >= u64::MAX - 64 {
            return Err("could not create the e1000e IRQ gate");
        }
        if zelqa_rt::dev_irq(handle, gate) != 0 {
            return Err("could not bind the e1000e interrupt");
        }
        wr32(mmio + REG_IMC, 0xffff_ffff);
        wr32(mmio + REG_IMS, 0);
        // Reading ICR clears any pending interrupt cause left from firmware.
        let _ = rd32(mmio + REG_ICR);

        let mut c = Self {
            mmio,
            mac: [0; 6],
            rx_ring: alloc_dma(1)?,
            rx_bufs: alloc_dma((RING_DESC * RX_BUF / 4096) as u64)?,
            tx_ring: alloc_dma(1)?,
            tx_bufs: alloc_dma((RING_DESC * TX_BUF).div_ceil(4096) as u64)?,
            rx_next: 0,
            tx_next: 0,
            gate,
        };

        // Device reset, then bring the link up.
        let ctrl = rd32(mmio + REG_CTRL);
        wr32(mmio + REG_CTRL, ctrl | CTRL_RST);
        wait_true(
            || rd32(mmio + REG_CTRL) & CTRL_RST == 0,
            "e1000e reset did not finish",
        )?;
        wr32(mmio + REG_CTRL, rd32(mmio + REG_CTRL) | CTRL_SLU);

        // Read the MAC from RAL0/RAH0; fall back to EEPROM words 0..2.
        let ral = rd32(mmio + REG_RAL0);
        let rah = rd32(mmio + REG_RAH0);
        if rah & (1 << 31) != 0 && (ral != 0 || rah & 0xffff != 0) {
            c.mac = [
                ral as u8,
                (ral >> 8) as u8,
                (ral >> 16) as u8,
                (ral >> 24) as u8,
                rah as u8,
                (rah >> 8) as u8,
            ];
        } else {
            let w0 = c.read_eeprom_word(0)?;
            let w1 = c.read_eeprom_word(1)?;
            let w2 = c.read_eeprom_word(2)?;
            c.mac = [
                w0 as u8,
                (w0 >> 8) as u8,
                w1 as u8,
                (w1 >> 8) as u8,
                w2 as u8,
                (w2 >> 8) as u8,
            ];
        }
        // The test knows which card it asked QEMU for; a real card has its own address.
        if normal && c.mac == [0; 6] {
            return Err("e1000e has no MAC address");
        }
        if !normal && c.mac != EXPECTED_MAC {
            return Err("e1000e MAC does not match the device configuration");
        }
        if rd32(mmio + REG_STATUS) & 0xffff_ffff == 0xffff_ffff {
            return Err("e1000e status register is not readable");
        }

        // Legacy RX ring: one buffer per descriptor, 2048 bytes each.
        for i in 0..RING_DESC {
            let desc = c.rx_ring.va + (i * 16) as u64;
            let buf = c.rx_bufs.pa + (i * RX_BUF) as u64;
            dma_wr32(desc, buf as u32);
            dma_wr32(desc + 4, (buf >> 32) as u32);
            dma_wr16(desc + 8, 0);
            dma_wr8(desc + 12, 0);
            dma_wr8(desc + 13, 0);
            dma_wr16(desc + 14, 0);
        }
        wr32(mmio + REG_RDBAL, c.rx_ring.pa as u32);
        wr32(mmio + REG_RDBAH, (c.rx_ring.pa >> 32) as u32);
        wr32(mmio + REG_RDLEN, RING_BYTES as u32);
        wr32(mmio + REG_RDH, 0);
        wr32(mmio + REG_RDT, (RING_DESC - 1) as u32);

        // Legacy TX ring.
        for i in 0..RING_DESC {
            let desc = c.tx_ring.va + (i * 16) as u64;
            let buf = c.tx_bufs.pa + (i * TX_BUF) as u64;
            dma_wr32(desc, buf as u32);
            dma_wr32(desc + 4, (buf >> 32) as u32);
            dma_wr16(desc + 8, 0);
            dma_wr8(desc + 11, 0);
            dma_wr8(desc + 12, 0);
            dma_wr8(desc + 13, 0);
            dma_wr16(desc + 14, 0);
        }
        wr32(mmio + REG_TDBAL, c.tx_ring.pa as u32);
        wr32(mmio + REG_TDBAH, (c.tx_ring.pa >> 32) as u32);
        wr32(mmio + REG_TDLEN, RING_BYTES as u32);
        wr32(mmio + REG_TDH, 0);
        wr32(mmio + REG_TDT, 0);

        wr32(mmio + REG_TIPG, 0x0060_200a);
        wr32(mmio + REG_TCTL, TCTL_EN | TCTL_PSP | (15 << 4) | (64 << 12));
        wr32(
            mmio + REG_RCTL,
            RCTL_EN | RCTL_BAM | RCTL_SECRC | (0 << 16),
        );
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        Ok(c)
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), &'static str> {
        if frame.is_empty() || frame.len() > TX_BUF {
            return Err("e1000e transmit frame has an invalid size");
        }
        let slot = self.tx_next;
        let buf_va = self.tx_bufs.va + (slot * TX_BUF) as u64;
        let buf_pa = self.tx_bufs.pa + (slot * TX_BUF) as u64;
        for (i, byte) in frame.iter().enumerate() {
            dma_wr8(buf_va + i as u64, *byte);
        }
        let desc = self.tx_ring.va + (slot * 16) as u64;
        dma_wr32(desc, buf_pa as u32);
        dma_wr32(desc + 4, (buf_pa >> 32) as u32);
        dma_wr16(desc + 8, frame.len() as u16);
        dma_wr8(desc + 10, 0);
        dma_wr8(desc + 11, TX_CMD);
        dma_wr8(desc + 12, 0);
        dma_wr8(desc + 13, 0);
        dma_wr16(desc + 14, 0);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.tx_next = (slot + 1) % RING_DESC;
        wr32(self.mmio + REG_TDT, self.tx_next as u32);
        wait_true(
            || dma_rd8(desc + 12) & DESC_DD != 0,
            "e1000e transmit did not complete",
        )
    }

    /// Whether a received frame is waiting to be taken.
    fn has_frame(&self) -> bool {
        dma_rd8(self.rx_ring.va + (self.rx_next * 16) as u64 + 12) & DESC_DD != 0
    }

    fn recv(&mut self, out: &mut [u8]) -> Result<usize, &'static str> {
        let slot = self.rx_next;
        let desc = self.rx_ring.va + (slot * 16) as u64;
        wait_true(|| self.has_frame(), "e1000e receive timed out")?;
        // The length and the data are read only after the card's word that they are there.
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        let len = dma_rd16(desc + 8) as usize;
        let errors = dma_rd8(desc + 13);
        let buf_va = self.rx_bufs.va + (slot * RX_BUF) as u64;
        let n = len.min(RX_BUF).min(out.len());
        for (i, byte) in out[..n].iter_mut().enumerate() {
            *byte = dma_rd8(buf_va + i as u64);
        }
        // Hand the descriptor back to the device.
        dma_wr16(desc + 8, 0);
        dma_wr8(desc + 12, 0);
        dma_wr8(desc + 13, 0);
        dma_wr16(desc + 14, 0);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        wr32(self.mmio + REG_RDT, slot as u32);
        self.rx_next = (slot + 1) % RING_DESC;
        if errors != 0 {
            return Err("e1000e receive reported a descriptor error");
        }
        if len > RX_BUF {
            return Err("e1000e received a frame larger than the buffer");
        }
        Ok(n)
    }
}

fn arp_request(mac: &[u8; 6]) -> [u8; 42] {
    let mut f = [0u8; 42];
    f[0..6].copy_from_slice(&[0xff; 6]);
    f[6..12].copy_from_slice(mac);
    f[12..14].copy_from_slice(&[0x08, 0x06]);
    f[14..22].copy_from_slice(&[0x00, 0x01, 0x08, 0x00, 0x06, 0x04, 0x00, 0x01]);
    f[22..28].copy_from_slice(mac);
    f[28..32].copy_from_slice(&OUR_IP);
    f[32..38].copy_from_slice(&[0; 6]);
    f[38..42].copy_from_slice(&GW_IP);
    f
}

fn wait_arp_reply(ctl: &mut Controller, buf: &mut [u8]) -> Result<[u8; 6], &'static str> {
    for _ in 0..16 {
        let n = ctl.recv(buf)?;
        if n < 42 {
            continue;
        }
        let f = &buf[..n];
        if f[12..14] != [0x08, 0x06] || f[14..22] != [0x00, 0x01, 0x08, 0x00, 0x06, 0x04, 0x00, 0x02]
        {
            continue;
        }
        if f[28..32] != GW_IP || f[38..42] != OUR_IP || f[32..38] != ctl.mac[..] {
            continue;
        }
        let mut gw = [0u8; 6];
        gw.copy_from_slice(&f[22..28]);
        if gw == [0; 6] || gw == [0xff; 6] {
            continue;
        }
        return Ok(gw);
    }
    Err("no ARP reply from the QEMU gateway")
}

fn build_icmp_echo(mac: &[u8; 6], gw: &[u8; 6], out: &mut [u8; 64]) -> usize {
    let total = 14 + 20 + 8 + ICMP_PAYLOAD.len();
    out[..total].fill(0);
    out[0..6].copy_from_slice(gw);
    out[6..12].copy_from_slice(mac);
    out[12..14].copy_from_slice(&[0x08, 0x00]);
    {
        let ip = &mut out[14..34];
        ip[0] = 0x45;
        let ip_len = (20 + 8 + ICMP_PAYLOAD.len()) as u16;
        ip[2..4].copy_from_slice(&ip_len.to_be_bytes());
        ip[4..6].copy_from_slice(&[0x1a, 0x2b]);
        ip[6..8].copy_from_slice(&[0x40, 0x00]);
        ip[8] = 64;
        ip[9] = 1;
        ip[12..16].copy_from_slice(&OUR_IP);
        ip[16..20].copy_from_slice(&GW_IP);
    }
    let ip_sum = checksum(&out[14..34]);
    out[24..26].copy_from_slice(&ip_sum.to_be_bytes());
    {
        let icmp = &mut out[34..total];
        icmp[0] = 8;
        icmp[1] = 0;
        icmp[4..6].copy_from_slice(&[0x5a, 0x1a]);
        icmp[6..8].copy_from_slice(&[0x00, 0x01]);
        icmp[8..8 + ICMP_PAYLOAD.len()].copy_from_slice(ICMP_PAYLOAD);
    }
    let icmp_sum = checksum(&out[34..total]);
    out[36..38].copy_from_slice(&icmp_sum.to_be_bytes());
    total
}

fn wait_icmp_reply(ctl: &mut Controller, buf: &mut [u8]) -> Result<(), &'static str> {
    let needed = 14 + 20 + 8 + ICMP_PAYLOAD.len();
    for _ in 0..16 {
        let n = ctl.recv(buf)?;
        if n < needed {
            continue;
        }
        let f = &buf[..n];
        if f[0..6] != ctl.mac[..] || f[12..14] != [0x08, 0x00] {
            continue;
        }
        let ip = &f[14..];
        if ip[0] != 0x45 || ip[9] != 1 {
            continue;
        }
        if ip[12..16] != GW_IP || ip[16..20] != OUR_IP {
            continue;
        }
        let total = u16::from_be_bytes([ip[2], ip[3]]) as usize;
        if total < 20 + 8 + ICMP_PAYLOAD.len() || 14 + total > n {
            continue;
        }
        let icmp = &ip[20..total];
        if icmp[0] != 0 || icmp[1] != 0 {
            continue;
        }
        if icmp[4..6] != [0x5a, 0x1a] || icmp[6..8] != [0x00, 0x01] {
            continue;
        }
        if icmp[8..8 + ICMP_PAYLOAD.len()] != ICMP_PAYLOAD[..] {
            continue;
        }
        return Ok(());
    }
    Err("no ICMP echo reply from the QEMU gateway")
}

/// Carries frames between the card and the kernel's stack, and sleeps when there are none.
fn pump(ctl: &mut Controller) -> Result<(), &'static str> {
    if zelqa_rt::net_open(&ctl.mac) != 0 {
        zelqa_rt::say("e1000e: there is a network card already\n");
        loop {
            let mut message = [0u8; 16];
            let _ = zelqa_rt::recv(ctl.gate, &mut message);
        }
    }
    // Said once, for a photograph of the log: whether a cable is in.
    zelqa_rt::say(match rd32(ctl.mmio + REG_STATUS) & 2 != 0 {
        true => "e1000e: card ready, link up\n",
        false => "e1000e: card ready, no link yet\n",
    });
    let mut frame = [0u8; RX_BUF];
    let mut quiet = 0u32;
    loop {
        let mut progress = false;
        // At most one ring of frames before the kernel's own are sent.
        for _ in 0..RING_DESC {
            if !ctl.has_frame() {
                break;
            }
            progress = true;
            // A damaged or oversized frame is dropped, as the network drops others.
            if let Ok(n) = ctl.recv(&mut frame)
                && n >= 14
            {
                let _ = zelqa_rt::net_rx(&frame[..n]);
            }
        }
        for _ in 0..RING_DESC {
            let n = zelqa_rt::net_tx(&mut frame);
            if n == 0 || n > TX_BUF as u64 {
                break;
            }
            progress = true;
            // A frame the card does not send is lost, as the network loses others; the
            // card stays in service.
            let _ = ctl.send(&frame[..n as usize]);
        }
        // Lets the kernel's timers (DHCP, ARP, TCP) run when the card is quiet.
        let _ = zelqa_rt::net_rx(&[]);
        quiet = if progress { 0 } else { quiet.saturating_add(1) };
        if !progress {
            let wait = if quiet < CALM { SOON_NS } else { LATER_NS };
            if zelqa_rt::alarm(ctl.gate, wait) == 0 {
                let mut message = [0u8; 16];
                let _ = zelqa_rt::recv(ctl.gate, &mut message);
            } else {
                zelqa_rt::yield_now();
            }
        }
    }
}

fn run(handle: u64, normal: bool) -> Result<(), &'static str> {
    let mmio = zelqa_rt::dev_mmio(handle, 0);
    if mmio >= u64::MAX - 64 {
        return Err("could not map the e1000e BAR 0");
    }
    let mut ctl = Controller::new(mmio, handle, normal)?;
    if normal {
        return pump(&mut ctl);
    }

    let mut frame = [0u8; RX_BUF];
    let request = arp_request(&ctl.mac);
    ctl.send(&request)?;
    let gw_mac = wait_arp_reply(&mut ctl, &mut frame)?;

    let mut ping = [0u8; 64];
    let len = build_icmp_echo(&ctl.mac, &gw_mac, &mut ping);
    ctl.send(&ping[..len])?;
    wait_icmp_reply(&mut ctl, &mut frame)?;

    zelqa_rt::say("e1000e-ok\n");
    loop {
        zelqa_rt::yield_now();
    }
}

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"e1000e-bad: ";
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
            report_bad("no e1000e device found");
        }
        if rc != 0 {
            report_bad("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != E1000E_VENDOR || (info.device != E1000E_DEVICE && info.device != I219_DEVICE) {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            report_bad("could not open the e1000e device");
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
