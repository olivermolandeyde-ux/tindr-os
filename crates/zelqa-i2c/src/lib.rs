// SPDX-License-Identifier: Apache-2.0
//! The I2C controller built into PC chipsets (Synopsys DesignWare, as Intel's "Serial IO"
//! wraps it), and the HID over I2C protocol (Microsoft, version 1.0) that the touchpads
//! on such a bus speak. Registers are reached through [`Regs`], so that all of it runs
//! against a pretended controller on the host.
//!
//! Nothing here waits without a limit: a part that is not there, or a bus that hangs,
//! ends in a [`Fault`].
#![cfg_attr(not(test), no_std)]

pub mod hid;

/// The controller's registers, and time.
pub trait Regs {
    fn read(&mut self, offset: usize) -> u32;
    fn write(&mut self, offset: usize, value: u32);
    /// Nanoseconds since any fixed moment.
    fn now_ns(&mut self) -> u64;
    /// Gives others a turn while something is awaited.
    fn pause(&mut self);
}

const CON: usize = 0x00;
const TARGET: usize = 0x04;
const DATA: usize = 0x10;
const SS_HCNT: usize = 0x14;
const SS_LCNT: usize = 0x18;
const FS_HCNT: usize = 0x1c;
const FS_LCNT: usize = 0x20;
const INTR_MASK: usize = 0x30;
const RAW_INTR: usize = 0x34;
const RX_LEVEL: usize = 0x38;
const TX_LEVEL: usize = 0x3c;
const CLR_INTR: usize = 0x40;
const CLR_ABORT: usize = 0x54;
const CLR_STOP: usize = 0x60;
const ENABLE: usize = 0x6c;
const STATUS: usize = 0x70;
const SDA_HOLD: usize = 0x7c;
const ABORT_SOURCE: usize = 0x80;
const SEND_HELD: usize = 0x74;
const RECEIVE_HELD: usize = 0x78;
const ENABLE_STATUS: usize = 0x9c;
const TYPE: usize = 0xfc;
/// What [`TYPE`] reads as on this controller.
const DESIGNWARE: u32 = 0x4457_0140;
/// Intel's own register beside the controller: both parts out of reset when 3.
const LPSS_RESETS: usize = 0x204;

/// In [`DATA`]: a byte is asked for; the transaction ends; it turns around.
const READ: u32 = 1 << 8;
const STOP: u32 = 1 << 9;
const RESTART: u32 = 1 << 10;
/// In [`STATUS`]: the send queue takes more; a byte has come.
const SEND_ROOM: u32 = 1 << 1;
const RECEIVED: u32 = 1 << 3;
/// In [`RAW_INTR`].
const ABORTED: u32 = 1 << 6;
const STOPPED: u32 = 1 << 9;
/// Bytes asked for and not yet taken, at most: well inside the receive queue.
const ASKED: usize = 32;

/// The longest the controller is given to switch off.
const SWITCH_NS: u64 = 10_000_000;
/// The time a transaction is given, and that much more for each byte of it.
const TRANSFER_NS: u64 = 20_000_000;
const BYTE_NS: u64 = 100_000;

/// Why a transaction did not happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// There is another kind of controller at these registers.
    Unknown(u32),
    /// The controller gave the transaction up; the word says why. Bit 0: nothing
    /// answered at the address.
    Aborted(u32),
    /// The controller did not finish.
    TimedOut,
}

/// Clock high and low counts and data hold time, in controller clock cycles.
pub type Timing = (u32, u32, u32);

/// Standard mode counts that keep within 100 kHz on every input clock Intel uses.
const CAUTIOUS: Timing = (900, 1100, 0);

#[derive(Debug)]
pub struct Controller<R: Regs> {
    regs: R,
    /// What the controller showed when a transaction last ran out of time, before it
    /// was switched off: status, raw interrupts, send and receive levels, and the lines.
    pub stuck: [u32; 5],
}

impl<R: Regs> Controller<R> {
    /// Takes the controller out of reset and sets it up as the only master of the bus.
    /// `speed` is what the part allows and `timing` the counts the tables give; without
    /// them what the firmware had set is used, or else a slow bus.
    pub fn start(mut regs: R, speed: u32, timing: Option<Timing>) -> Result<Self, Fault> {
        let fast = speed > 100_000 && timing.is_some();
        // What the firmware left, before the reset takes it away.
        let left = (regs.read(TYPE) == DESIGNWARE)
            .then(|| (regs.read(SS_HCNT), regs.read(SS_LCNT), regs.read(SDA_HOLD)))
            .filter(|t| t.0 != 0 && t.1 != 0 && t.0 != u32::MAX);
        regs.write(LPSS_RESETS, 0);
        regs.write(LPSS_RESETS, 3);
        // Out of reset is not at once ready: it is given a moment to say what it is.
        let start = regs.now_ns();
        let mut kind = regs.read(TYPE);
        while kind != DESIGNWARE && regs.now_ns().saturating_sub(start) < SWITCH_NS {
            regs.pause();
            kind = regs.read(TYPE);
        }
        if kind != DESIGNWARE {
            return Err(Fault::Unknown(kind));
        }
        let mut controller = Self {
            regs,
            stuck: [0; 5],
        };
        controller.disable()?;
        let (high, low, hold) = timing.or(left).unwrap_or(CAUTIOUS);
        // Master, repeated start allowed, not a slave; speed 1 is standard, 2 fast.
        let regs = &mut controller.regs;
        regs.write(CON, 0x61 | if fast { 2 << 1 } else { 1 << 1 });
        regs.write(if fast { FS_HCNT } else { SS_HCNT }, high);
        regs.write(if fast { FS_LCNT } else { SS_LCNT }, low);
        if hold != 0 {
            regs.write(SDA_HOLD, hold);
        }
        regs.write(INTR_MASK, 0);
        regs.write(RX_LEVEL, 0);
        regs.write(TX_LEVEL, 0);
        Ok(controller)
    }

    pub fn regs(&mut self) -> &mut R {
        &mut self.regs
    }

    fn disable(&mut self) -> Result<(), Fault> {
        self.regs.write(ENABLE, 0);
        let start = self.regs.now_ns();
        while self.regs.read(ENABLE_STATUS) & 1 != 0 {
            if self.regs.now_ns().saturating_sub(start) > SWITCH_NS {
                return Err(Fault::TimedOut);
            }
            self.regs.pause();
        }
        Ok(())
    }

    fn aborted(&mut self) -> Result<(), Fault> {
        if self.regs.read(RAW_INTR) & ABORTED != 0 {
            let why = self.regs.read(ABORT_SOURCE);
            self.regs.read(CLR_ABORT);
            self.disable()?;
            return Err(Fault::Aborted(why));
        }
        Ok(())
    }

    /// Asked when there is nothing to do but wait, so that a transaction which is over
    /// is taken in however long this program was kept from the processor.
    fn check(&mut self, start: u64, limit: u64) -> Result<(), Fault> {
        self.aborted()?;
        if self.regs.now_ns().saturating_sub(start) > limit {
            self.stuck = [STATUS, RAW_INTR, SEND_HELD, RECEIVE_HELD, ENABLE_STATUS]
                .map(|at| self.regs.read(at));
            self.disable()?;
            return Err(Fault::TimedOut);
        }
        Ok(())
    }

    /// One transaction with the part at `address`: `send` is written, and then, without
    /// letting go of the bus, `receive` is filled. Either may be empty.
    pub fn transfer(&mut self, address: u16, send: &[u8], receive: &mut [u8]) -> Result<(), Fault> {
        let total = send.len() + receive.len();
        if total == 0 {
            return Ok(());
        }
        self.disable()?;
        self.regs.write(TARGET, u32::from(address & 0x7f));
        self.regs.read(CLR_INTR);
        self.regs.write(ENABLE, 1);
        // The time allowed is for standing still: each byte that moves starts it anew,
        // so that a program kept from the processor does not give up a working bus.
        let mut since = self.regs.now_ns();
        let limit = TRANSFER_NS + total as u64 * BYTE_NS;
        let (mut put, mut got) = (0usize, 0usize);
        while put < total || got < receive.len() {
            let status = self.regs.read(STATUS);
            let mut moved = false;
            let room = put < send.len() || put - send.len() - got < ASKED;
            if put < total && status & SEND_ROOM != 0 && room {
                let mut word = match send.get(put) {
                    Some(byte) => u32::from(*byte),
                    None if put == send.len() && put != 0 => READ | RESTART,
                    None => READ,
                };
                if put + 1 == total {
                    word |= STOP;
                }
                self.regs.write(DATA, word);
                put += 1;
                moved = true;
            }
            if status & RECEIVED != 0
                && let Some(byte) = receive.get_mut(got)
            {
                *byte = self.regs.read(DATA) as u8;
                got += 1;
                moved = true;
            }
            if moved {
                since = self.regs.now_ns();
            } else {
                self.check(since, limit)?;
                self.regs.pause();
            }
        }
        while self.regs.read(RAW_INTR) & STOPPED == 0 {
            self.check(since, limit)?;
            self.regs.pause();
        }
        self.aborted()?;
        self.regs.read(CLR_STOP);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
