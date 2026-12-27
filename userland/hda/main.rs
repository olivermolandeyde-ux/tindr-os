// SPDX-License-Identifier: Apache-2.0
//! HD Audio driver (M17 T9, M18 T4): controller reset, CORB/RIRB command rings,
//! codec and widget enumeration, an output converter plus pin complex path,
//! and a four-period cyclic DMA stream.
//!
//! In a test boot the driver first runs the M17 self-test: it programs a 500 Hz tone,
//! waits for two period completions and logs `hda-ok`. It then publishes a
//! Gate in the Registry as `hda`. The audio service opens a stream by sending
//! an `OPEN` message that carries a 16 KiB shared-memory handle; the driver
//! maps it, waits for the shared state to become `RUN`, and copies 256-frame
//! periods (5.33 ms) from the shared ring into the cyclic DMA buffer as each
//! period completes. It counts underruns and stream errors in the shared
//! header and stops when the service sets the state to `STOP`.

#![no_std]
#![no_main]

use core::sync::atomic::{Ordering, fence};
use zelqa_audio::shm;
use zelqa_rt::{
    ERR_NOT_FOUND, close, dev_irq, dev_list, dev_mmio, dev_open, dma_alloc, gate_create, mem_map,
    recv_handle, reg_register, say, yield_now,
};

const HDA_VENDOR: u16 = 0x8086;
const HDA_DEVICE: u16 = 0x2668;

const REG_GCAP: u64 = 0x00;
const REG_VMIN: u64 = 0x02;
const REG_VMAJ: u64 = 0x03;
const REG_GCTL: u64 = 0x08;
const REG_STATESTS: u64 = 0x0e;
const REG_CORBLBASE: u64 = 0x40;
const REG_CORBUBASE: u64 = 0x44;
const REG_CORBWP: u64 = 0x48;
const REG_CORBRP: u64 = 0x4a;
const REG_CORBCTL: u64 = 0x4c;
const REG_CORBSTS: u64 = 0x4d;
const REG_CORBSIZE: u64 = 0x4e;
const REG_RIRBLBASE: u64 = 0x50;
const REG_RIRBUBASE: u64 = 0x54;
const REG_RIRBWP: u64 = 0x58;
const REG_RINTCNT: u64 = 0x5a;
const REG_RIRBCTL: u64 = 0x5c;
const REG_RIRBSTS: u64 = 0x5d;
const REG_RIRBSIZE: u64 = 0x5e;

const GCTL_CRST: u32 = 1 << 0;
const CORBCTL_RUN: u8 = 1 << 1;
const RIRBCTL_IRQ_EN: u8 = 1 << 0;
const RIRBCTL_DMA_EN: u8 = 1 << 1;
const RIRBSTS_IRQ: u8 = 1 << 0;

const SD_BASE: u64 = 0x80;
const SD_STRIDE: u64 = 0x20;
const SD_CTL: u64 = 0x00;
const SD_STS: u64 = 0x03;
const SD_LPIB: u64 = 0x04;
const SD_CBL: u64 = 0x08;
const SD_LVI: u64 = 0x0c;
const SD_FMT: u64 = 0x12;
const SD_BDPL: u64 = 0x18;
const SD_BDPU: u64 = 0x1c;

const CTL_SRST: u32 = 1 << 0;
const CTL_RUN: u32 = 1 << 1;
const CTL_TAG_SHIFT: u32 = 20;
const CTL_TAG_MASK: u32 = 0x0f << CTL_TAG_SHIFT;

const STS_BCIS: u8 = 1 << 2;
const STS_FIFOE: u8 = 1 << 3;
const STS_DESE: u8 = 1 << 4;
const STS_CLEAR: u8 = STS_BCIS | STS_FIFOE | STS_DESE;

const RIRB_OFF: u64 = 0x800;

const VERB_GET_PARAMETER: u16 = 0xf00;
const VERB_GET_CONFIG_DEFAULT: u16 = 0xf1c;
const VERB_SET_STREAM_FORMAT: u16 = 0x200;
const VERB_SET_POWER_STATE: u16 = 0x705;
const VERB_SET_CHANNEL_STREAMID: u16 = 0x706;
const VERB_SET_PIN_WIDGET_CONTROL: u16 = 0x707;

const WIDGET_TYPE_OUTPUT: u32 = 0;
const WIDGET_TYPE_PIN: u32 = 4;
const WIDGET_POWER: u32 = 1 << 10;

/// 48 kHz, 16-bit, two channels: 0x0011 as defined by the stream format verb.
const STREAM_FORMAT: u16 = 0x0011;
const STREAM_TAG: u32 = 1;
const PERIOD_FRAMES: u32 = shm::PERIOD_FRAMES as u32;
const FRAME_BYTES: u32 = shm::FRAME_BYTES as u32;
const PERIOD_BYTES: u32 = PERIOD_FRAMES * FRAME_BYTES;
const PERIODS: u32 = shm::DMA_PERIODS;
const CYCLIC_BYTES: u32 = PERIOD_BYTES * PERIODS;

fn rd8(a: u64) -> u8 {
    // SAFETY: `a` is a byte register inside the mapped BAR 0 window.
    unsafe { core::ptr::read_volatile(a as *const u8) }
}

fn rd16(a: u64) -> u16 {
    // SAFETY: `a` is a 2-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::read_volatile(a as *const u16) }
}

fn rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::read_volatile(a as *const u32) }
}

fn wr8(a: u64, v: u8) {
    // SAFETY: `a` is a byte register inside the mapped BAR 0 window.
    unsafe { core::ptr::write_volatile(a as *mut u8, v) }
}

fn wr16(a: u64, v: u16) {
    // SAFETY: `a` is a 2-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::write_volatile(a as *mut u16, v) }
}

fn wr32(a: u64, v: u32) {
    // SAFETY: `a` is a 4-byte aligned register inside the mapped BAR 0 window.
    unsafe { core::ptr::write_volatile(a as *mut u32, v) }
}

fn dma_rd32(a: u64) -> u32 {
    // SAFETY: `a` is a 4-byte aligned address inside a DMA page mapped into this Task.
    unsafe { core::ptr::read_volatile(a as *const u32) }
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

/// Volatile 32-bit read in the shared audio region.
fn shm_rd(off: usize) -> u32 {
    shm::read_u32(shm::USER_VA, off)
}

/// Volatile 32-bit write in the shared audio region.
fn shm_wr(off: usize, value: u32) {
    shm::write_u32(shm::USER_VA, off, value);
}

/// Copies one stereo frame out of the shared ring into the DMA period buffer.
fn copy_ring_frame(frame: u32, dst: u64) {
    let off = shm::frame_offset(frame);
    for byte in 0..4u64 {
        let value = shm::read_u8(shm::USER_VA, off + byte as usize);
        dma_wr8(dst + byte, value);
    }
}

struct Dma {
    va: u64,
    pa: u64,
}

fn alloc_page() -> Result<Dma, &'static str> {
    let mut pa = 0u64;
    let va = dma_alloc(1, &mut pa);
    if va >= u64::MAX - 64 || pa == 0 || pa & 0xfff != 0 || va & 0xfff != 0 {
        return Err("DMA page allocation failed");
    }
    // SAFETY: `va` is the start of one zeroed DMA page mapped writable into this Task.
    unsafe { core::ptr::write_bytes(va as *mut u8, 0, 4096) }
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
            yield_now();
        }
        if spins > 20_000_000 {
            return Err(what);
        }
    }
}

/// Chooses the largest ring size the controller advertises and returns the
/// number of entries (2, 16 or 256).
fn select_ring_size(mmio: u64, reg: u64) -> Result<u16, &'static str> {
    let cap = rd8(mmio + reg);
    if cap & 0x40 != 0 {
        wr8(mmio + reg, 0x02);
        Ok(256)
    } else if cap & 0x20 != 0 {
        wr8(mmio + reg, 0x01);
        Ok(16)
    } else if cap & 0x10 != 0 {
        wr8(mmio + reg, 0x00);
        Ok(2)
    } else {
        Err("HDA controller advertised no ring size")
    }
}

struct Controller {
    mmio: u64,
    corb: Dma,
    ring: u16,
    rirb_rp: u16,
}

impl Controller {
    fn new(mmio: u64, handle: u64) -> Result<Self, &'static str> {
        if mmio == 0 || mmio >= u64::MAX - 64 || mmio & 0xfff != 0 {
            return Err("HDA BAR 0 is not mapped");
        }
        let gate = gate_create();
        if gate >= u64::MAX - 64 {
            return Err("could not create the HDA IRQ gate");
        }
        if dev_irq(handle, gate) != 0 {
            return Err("could not bind the HDA interrupt");
        }
        let gcap = rd16(mmio + REG_GCAP);
        if gcap == 0 || gcap == 0xffff {
            return Err("HDA global capabilities are not readable");
        }
        if rd8(mmio + REG_VMAJ) != 1 {
            return Err("HDA controller version is not 1.x");
        }
        Ok(Self {
            mmio,
            corb: alloc_page()?,
            ring: 0,
            rirb_rp: 0,
        })
    }

    /// Asserts and releases the controller reset, then waits for codec
    /// detection.
    fn reset(&mut self) -> Result<(), &'static str> {
        wr32(self.mmio + REG_GCTL, 0);
        wait_true(
            || rd32(self.mmio + REG_GCTL) & GCTL_CRST == 0,
            "HDA controller did not enter reset",
        )?;
        wr32(self.mmio + REG_GCTL, GCTL_CRST);
        wait_true(
            || rd32(self.mmio + REG_GCTL) & GCTL_CRST != 0,
            "HDA controller did not leave reset",
        )?;
        wait_true(
            || rd16(self.mmio + REG_STATESTS) & 1 != 0,
            "HDA codec at address 0 was not detected",
        )?;
        // Clear the codec state change bit after detection.
        wr16(self.mmio + REG_STATESTS, rd16(self.mmio + REG_STATESTS));
        Ok(())
    }

    fn setup_rings(&mut self) -> Result<(), &'static str> {
        wr8(self.mmio + REG_CORBCTL, 0);
        wr8(self.mmio + REG_RIRBCTL, 0);

        let corb_size = select_ring_size(self.mmio, REG_CORBSIZE)?;
        let rirb_size = select_ring_size(self.mmio, REG_RIRBSIZE)?;
        if corb_size != rirb_size {
            return Err("HDA CORB and RIRB ring sizes differ");
        }
        self.ring = corb_size;

        // CORB at offset 0 (1 KiB max) and RIRB at offset 2 KiB (2 KiB max),
        // both 128-byte aligned.
        wr32(self.mmio + REG_CORBLBASE, self.corb.pa as u32);
        wr32(self.mmio + REG_CORBUBASE, (self.corb.pa >> 32) as u32);
        wr16(self.mmio + REG_CORBWP, 0);
        wr16(self.mmio + REG_CORBRP, 0x8000);
        wr16(self.mmio + REG_CORBRP, 0);
        wr8(self.mmio + REG_CORBSTS, 1);
        wr8(self.mmio + REG_CORBCTL, CORBCTL_RUN);

        let rirb = self.corb.pa + RIRB_OFF;
        wr32(self.mmio + REG_RIRBLBASE, rirb as u32);
        wr32(self.mmio + REG_RIRBUBASE, (rirb >> 32) as u32);
        wr16(self.mmio + REG_RIRBWP, 0x8000);
        wr16(self.mmio + REG_RINTCNT, 1);
        wr8(self.mmio + REG_RIRBSTS, 0x05);
        wr8(
            self.mmio + REG_RIRBCTL,
            RIRBCTL_DMA_EN | RIRBCTL_IRQ_EN,
        );
        self.rirb_rp = 0;
        Ok(())
    }

    fn mask(&self) -> u16 {
        self.ring - 1
    }

    /// Sends one codec command through the CORB and waits for the solicited
    /// response through the RIRB.
    fn command(
        &mut self,
        cad: u8,
        nid: u8,
        verb: u16,
        payload: u16,
    ) -> Result<u32, &'static str> {
        let mut wp = rd16(self.mmio + REG_CORBWP) & self.mask();
        wp = (wp + 1) & self.mask();
        let rp = rd16(self.mmio + REG_CORBRP) & self.mask();
        if wp == rp {
            return Err("HDA CORB ring is full");
        }
        let cmd = (u32::from(cad) << 28)
            | (u32::from(nid) << 20)
            | (u32::from(verb) << 8)
            | u32::from(payload);
        dma_wr32(self.corb.va + u64::from(wp) * 4, cmd);
        fence(Ordering::SeqCst);
        wr16(self.mmio + REG_CORBWP, wp);

        let mut spins = 0u64;
        loop {
            let rirb_wp = rd16(self.mmio + REG_RIRBWP) & self.mask();
            if rirb_wp != self.rirb_rp {
                while self.rirb_rp != rirb_wp {
                    self.rirb_rp = (self.rirb_rp + 1) & self.mask();
                    let at = self.corb.va + RIRB_OFF + u64::from(self.rirb_rp) * 8;
                    let response = dma_rd32(at);
                    let extended = dma_rd32(at + 4);
                    // Bit 4 marks an unsolicited response.
                    if extended & (1 << 4) != 0 {
                        continue;
                    }
                    if (extended & 0xf) as u8 != cad {
                        continue;
                    }
                    wr8(self.mmio + REG_RIRBSTS, RIRBSTS_IRQ);
                    return Ok(response);
                }
            }
            spins += 1;
            if spins % 1024 == 0 {
                yield_now();
            }
            if spins > 20_000_000 {
                return Err("HDA codec command timed out");
            }
        }
    }

    fn parameter(&mut self, nid: u8, param: u8) -> Result<u32, &'static str> {
        self.command(0, nid, VERB_GET_PARAMETER, u16::from(param))
    }
}

/// Sample of the 500 Hz self-test tone: 48 kHz / 96 frames = 500 Hz. A
/// parabola approximates a sine wave.
fn tone_sample(frame: u32) -> i16 {
    const CYCLE_FRAMES: u32 = 96;
    let phase = ((frame % CYCLE_FRAMES) * 1000 / CYCLE_FRAMES) % 1000;
    let (half, negative) = if phase < 500 {
        (phase, false)
    } else {
        (phase - 500, true)
    };
    let product = u64::from(half) * u64::from(1000 - half);
    let denom = 5_000_000 - 4 * product;
    let amplitude = 8_000u64;
    let magnitude = (16 * product * amplitude / denom) as i16;
    if negative { -magnitude } else { magnitude }
}

/// Fills all four DMA periods (1024 frames) with the 500 Hz self-test tone.
fn fill_tone(va: u64) {
    for frame in 0..(PERIOD_FRAMES * PERIODS) {
        let sample = tone_sample(frame).to_le_bytes();
        let at = va + u64::from(frame) * u64::from(FRAME_BYTES);
        dma_wr8(at, sample[0]);
        dma_wr8(at + 1, sample[1]);
        dma_wr8(at + 2, sample[0]);
        dma_wr8(at + 3, sample[1]);
    }
}

/// Zeroes all four DMA periods.
fn zero_periods(va: u64) {
    for frame in 0..(PERIOD_FRAMES * PERIODS) {
        let at = va + u64::from(frame) * u64::from(FRAME_BYTES);
        dma_wr32(at, 0);
    }
}

struct Path {
    dac: u8,
    dac_caps: u32,
    pin: u8,
    pin_caps: u32,
}

fn find_path(ctl: &mut Controller) -> Result<Path, &'static str> {
    let vendor = ctl.parameter(0, 0x00)?;
    if vendor == 0 || vendor == 0xffff_ffff {
        return Err("HDA codec returned no vendor id");
    }
    let root = ctl.parameter(0, 0x04)?;
    let root_start = ((root >> 16) & 0xff) as u8;
    let root_count = (root & 0xff) as u8;
    if root_count == 0 {
        return Err("HDA codec has no function groups");
    }

    let mut afg = None;
    for offset in 0..root_count {
        let nid = root_start.wrapping_add(offset);
        let group_type = ctl.parameter(nid, 0x05)? & 0xff;
        if group_type == 1 {
            afg = Some(nid);
            break;
        }
    }
    let afg = afg.ok_or("HDA codec has no audio function group")?;

    let widgets = ctl.parameter(afg, 0x04)?;
    let start = ((widgets >> 16) & 0xff) as u8;
    let count = (widgets & 0xff) as u8;
    if count == 0 {
        return Err("HDA audio function group has no widgets");
    }

    let mut dac: Option<(u8, u32)> = None;
    let mut pin: Option<(u8, u32)> = None;
    let mut fallback_pin: Option<(u8, u32)> = None;
    for offset in 0..count {
        let nid = start.wrapping_add(offset);
        let caps = ctl.parameter(nid, 0x09)?;
        let kind = (caps >> 20) & 0xf;
        if kind == WIDGET_TYPE_OUTPUT && dac.is_none() {
            dac = Some((nid, caps));
        } else if kind == WIDGET_TYPE_PIN {
            let cfg = ctl.command(0, nid, VERB_GET_CONFIG_DEFAULT, 0)?;
            let device = (cfg >> 20) & 0xf;
            if device <= 2 && pin.is_none() {
                pin = Some((nid, caps));
            }
            if fallback_pin.is_none() {
                fallback_pin = Some((nid, caps));
            }
        }
    }

    let (dac, dac_caps) = dac.ok_or("HDA codec has no output converter widget")?;
    let (pin, pin_caps) =
        pin.or(fallback_pin).ok_or("HDA codec has no pin complex widget")?;
    Ok(Path {
        dac,
        dac_caps,
        pin,
        pin_caps,
    })
}

fn configure_path(ctl: &mut Controller, path: &Path) -> Result<(), &'static str> {
    if path.dac_caps & WIDGET_POWER != 0 {
        ctl.command(0, path.dac, VERB_SET_POWER_STATE, 0)?;
    }
    if path.pin_caps & WIDGET_POWER != 0 {
        ctl.command(0, path.pin, VERB_SET_POWER_STATE, 0)?;
    }
    ctl.command(
        0,
        path.dac,
        VERB_SET_CHANNEL_STREAMID,
        (STREAM_TAG as u16) << 4,
    )?;
    ctl.command(0, path.dac, VERB_SET_STREAM_FORMAT, STREAM_FORMAT)?;
    // Pin widget control: output enable (bit 6).
    ctl.command(0, path.pin, VERB_SET_PIN_WIDGET_CONTROL, 0x40)?;
    Ok(())
}

/// Resets the stream descriptor and clears its status bits.
fn stream_reset(sd: u64) -> Result<(), &'static str> {
    let ctl0 = rd32(sd + SD_CTL);
    wr32(sd + SD_CTL, ctl0 | CTL_SRST);
    wait_true(
        || rd32(sd + SD_CTL) & CTL_SRST != 0,
        "HDA stream reset did not start",
    )?;
    wr32(sd + SD_CTL, rd32(sd + SD_CTL) & !CTL_SRST);
    wait_true(
        || rd32(sd + SD_CTL) & CTL_SRST == 0,
        "HDA stream reset did not finish",
    )?;
    wr8(sd + SD_STS, STS_CLEAR);
    Ok(())
}

/// Programs the four-period cyclic buffer and starts the stream.
fn stream_start(sd: u64, bdl: &Dma, periods: &Dma) -> Result<(), &'static str> {
    stream_reset(sd)?;
    for i in 0..PERIODS {
        let entry = bdl.va + u64::from(i) * 16;
        let addr = periods.pa + u64::from(i) * u64::from(PERIOD_BYTES);
        dma_wr32(entry, addr as u32);
        dma_wr32(entry + 4, (addr >> 32) as u32);
        dma_wr32(entry + 8, PERIOD_BYTES);
        dma_wr32(entry + 12, 1);
    }
    wr32(sd + SD_CBL, CYCLIC_BYTES);
    wr16(sd + SD_LVI, (PERIODS - 1) as u16);
    wr16(sd + SD_FMT, STREAM_FORMAT);
    wr32(sd + SD_BDPL, bdl.pa as u32);
    wr32(sd + SD_BDPU, (bdl.pa >> 32) as u32);
    wr8(sd + SD_STS, STS_CLEAR);
    fence(Ordering::SeqCst);
    let ctl_bits =
        (rd32(sd + SD_CTL) & !(CTL_TAG_MASK | CTL_RUN)) | (STREAM_TAG << CTL_TAG_SHIFT);
    wr32(sd + SD_CTL, ctl_bits | CTL_RUN);
    Ok(())
}

/// Stops the stream after the current period and clears its status bits.
fn stream_stop(sd: u64) -> Result<(), &'static str> {
    let ctl_bits = rd32(sd + SD_CTL) & !CTL_RUN;
    wr32(sd + SD_CTL, ctl_bits);
    wait_true(
        || rd32(sd + SD_CTL) & CTL_RUN == 0,
        "HDA stream did not stop",
    )?;
    wr8(sd + SD_STS, STS_CLEAR);
    Ok(())
}

/// M17 self-test: plays the 500 Hz tone for two periods and checks that the
/// stream completes without FIFO or descriptor errors and that the link
/// position advances.
fn self_test(sd: u64, bdl: &Dma, periods: &Dma) -> Result<(), &'static str> {
    fill_tone(periods.va);
    stream_start(sd, bdl, periods)?;
    wait_true(
        || rd8(sd + SD_STS) & STS_BCIS != 0,
        "HDA stream did not complete the first period",
    )?;
    let first = rd8(sd + SD_STS);
    if first & (STS_FIFOE | STS_DESE) != 0 {
        return Err("HDA stream reported an error in the first period");
    }
    let lpib1 = rd32(sd + SD_LPIB);
    wr8(sd + SD_STS, STS_BCIS);

    wait_true(
        || rd8(sd + SD_STS) & STS_BCIS != 0,
        "HDA stream did not complete the second period",
    )?;
    let second = rd8(sd + SD_STS);
    if second & (STS_FIFOE | STS_DESE) != 0 {
        return Err("HDA stream reported an error in the second period");
    }
    let lpib2 = rd32(sd + SD_LPIB);
    if lpib1 == 0 && lpib2 == 0 {
        return Err("HDA link position in buffer did not advance");
    }
    wr8(sd + SD_STS, STS_CLEAR);
    stream_stop(sd)
}

/// Runs one streaming session: waits for `RUN` in the shared header, pumps
/// DMA periods until the service sets `STOP`, then acks with `STOPPED`.
/// How often a driver with nothing to play looks for something.
const IDLE_NS: u64 = 10_000_000;

/// Sleeps until the next stream is asked for, however long that is. `gate` rings
/// the alarm; without it the processor is given away between looks.
fn wait_for_stream(gate: u64) {
    while shm_rd(shm::OFF_STATE) != shm::STATE_RUN {
        nap(gate, IDLE_NS);
    }
}

/// How long the driver sleeps between looks at a playing stream: a period is 5 ms.
const LOOK_NS: u64 = 1_000_000;
/// A card that has finished no period for this long is not playing.
const STUCK_NS: u64 = 1_000_000_000;
/// Periods in a row with nothing to play after which the one that fills the ring is
/// taken to be gone: two seconds.
const DESERTED: u32 = 400;

/// Sleeps a moment. A driver that asks again and again keeps a whole processor busy.
fn nap(gate: u64, ns: u64) {
    if zelqa_rt::alarm(gate, ns) == 0 {
        let mut message = [0u8; 32];
        let _ = zelqa_rt::recv(gate, &mut message);
    } else {
        yield_now();
    }
}

fn pump_session(gate: u64, sd: u64, bdl: &Dma, periods: &Dma) -> Result<(), &'static str> {
    zero_periods(periods.va);
    stream_start(sd, bdl, periods)?;

    let mut played = 0u32;
    let mut read = shm_rd(shm::OFF_READ_FRAMES);
    let mut underruns = shm_rd(shm::OFF_UNDERRUNS);
    let mut errors = shm_rd(shm::OFF_ERRORS);
    let mut slot_has_data = [false; PERIODS as usize];
    let mut quiet_periods = 0u32;
    let mut empty_periods = 0u32;
    let mut last = zelqa_rt::uptime_ns();

    loop {
        let sts = rd8(sd + SD_STS);
        if sts & STS_BCIS == 0 {
            if zelqa_rt::uptime_ns().saturating_sub(last) > STUCK_NS {
                say("hda: the card plays nothing; the stream is let go\n");
                break;
            }
            nap(gate, LOOK_NS);
            continue;
        }
        last = zelqa_rt::uptime_ns();
        if sts & (STS_FIFOE | STS_DESE) != 0 {
            errors = errors.wrapping_add(1);
            shm_wr(shm::OFF_ERRORS, errors);
        }
        wr8(sd + SD_STS, STS_BCIS);

        // Refill the period that just finished. Follow the link position in
        // the buffer instead of a local counter so a late interrupt still
        // targets the slot the codec is about to reuse next cycle.
        let lpib = rd32(sd + SD_LPIB) % CYCLIC_BYTES;
        let current = (lpib / PERIOD_BYTES) as usize % PERIODS as usize;
        let slot = (current + PERIODS as usize - 1) % PERIODS as usize;
        let write = shm_rd(shm::OFF_WRITE_FRAMES);
        fence(Ordering::SeqCst);
        let state = shm_rd(shm::OFF_STATE);
        let mut copied = 0u32;
        let base = periods.va + slot as u64 * u64::from(PERIOD_BYTES);
        for frame in 0..PERIOD_FRAMES {
            let dst = base + u64::from(frame) * u64::from(FRAME_BYTES);
            if read != write && copied < shm::RING_FRAMES as u32 {
                copy_ring_frame(read, dst);
                read = read.wrapping_add(1);
                copied += 1;
            } else {
                dma_wr32(dst, 0);
            }
        }
        slot_has_data[slot] = copied > 0;
        empty_periods = if copied > 0 { 0 } else { empty_periods + 1 };
        if empty_periods >= DESERTED {
            break;
        }
        if copied == 0 && state == shm::STATE_RUN {
            underruns = underruns.wrapping_add(1);
            shm_wr(shm::OFF_UNDERRUNS, underruns);
        }
        played = played.wrapping_add(1);
        fence(Ordering::SeqCst);
        shm_wr(shm::OFF_READ_FRAMES, read);
        shm_wr(shm::OFF_PLAYED_PERIODS, played);

        if state != shm::STATE_RUN && !slot_has_data.iter().any(|&has| has) {
            // Keep playing silence for a while after the last data period so
            // a host audio backend flushes its buffer before the stream stops.
            quiet_periods += 1;
            if quiet_periods >= 24 {
                break;
            }
        }
    }

    stream_stop(sd)?;
    fence(Ordering::SeqCst);
    shm_wr(shm::OFF_STATE, shm::STATE_STOPPED);
    Ok(())
}

fn run(handle: u64, normal: bool) -> Result<(), &'static str> {
    let mmio = dev_mmio(handle, 0);
    if mmio >= u64::MAX - 64 {
        return Err("could not map the HDA BAR 0");
    }
    let mut ctl = Controller::new(mmio, handle)?;
    ctl.reset()?;
    ctl.setup_rings()?;

    let path = find_path(&mut ctl)?;
    configure_path(&mut ctl, &path)?;

    let gcap = rd16(mmio + REG_GCAP);
    let inputs = u16::from(((gcap >> 8) & 0xf) as u8);
    let outputs = (gcap >> 12) & 0xf;
    if outputs == 0 {
        return Err("HDA controller has no output stream");
    }

    let bdl = alloc_page()?;
    let periods = alloc_page()?;
    // First output stream descriptor follows the input descriptors.
    let sd = mmio + SD_BASE + u64::from(inputs) * SD_STRIDE;

    // The self-test is heard, so a normal boot goes without it.
    if !normal {
        self_test(sd, &bdl, &periods)?;
        say("hda-ok\n");
    }

    let gate = gate_create();
    if gate >= u64::MAX - 64 {
        return Err("could not create the hda service gate");
    }
    if reg_register("hda", gate) != 0 {
        return Err("could not register the hda gate");
    }
    say("hda-ready\n");

    let mut buf = [0u8; 32];
    let mut mem = 0u64;
    let n = recv_handle(gate, &mut buf, &mut mem);
    if n >= u64::MAX - 64 || n < 4 || &buf[..4] != b"OPEN" {
        return Err("hda service did not receive OPEN");
    }
    if mem == 0 || mem >= u64::MAX - 64 {
        return Err("OPEN did not carry a shared memory handle");
    }
    if mem_map(mem, shm::USER_VA) != 0 {
        return Err("could not map the shared audio memory");
    }
    if shm_rd(shm::OFF_MAGIC) != shm::MAGIC
        || shm_rd(shm::OFF_RING_FRAMES) != shm::RING_FRAMES as u32
        || shm_rd(shm::OFF_PERIOD_FRAMES) != PERIOD_FRAMES
    {
        return Err("shared audio header is invalid");
    }
    let _ = close(mem);
    say("hda-stream-ready\n");
    loop {
        wait_for_stream(gate);
        pump_session(gate, sd, &bdl, &periods)?;
        say("hda-stream-stopped\n");
    }
}

fn report_bad(why: &str) -> ! {
    let mut buf = [0u8; 160];
    let prefix = b"hda-bad: ";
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
        let rc = dev_list(index, &mut info);
        if rc == ERR_NOT_FOUND {
            report_bad("no HD Audio device found");
        }
        if rc != 0 {
            report_bad("device list failed");
        }
        let this = index;
        index += 1;
        if info.vendor != HDA_VENDOR || info.device != HDA_DEVICE {
            continue;
        }
        let handle = dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            report_bad("could not open the HD Audio device");
        }
        match run(handle, normal) {
            Ok(()) => loop {
                yield_now();
            },
            Err(why) => {
                close(handle);
                report_bad(why);
            }
        }
    }
}
