// SPDX-License-Identifier: Apache-2.0
//! HID over I2C: a part describes itself in a register the ACPI tables name, takes its
//! orders in another, and hands out its reports to anyone who reads without asking for a
//! register.

use crate::{Controller, Fault, Regs};

/// The length of the HID descriptor of version 1.0.
const DESCRIPTOR: usize = 30;
/// Orders, in the second byte of the command register.
const RESET: u8 = 0x01;
const SET_POWER: u8 = 0x08;
/// The time a part is given to come round after a reset.
const RESET_NS: u64 = 100_000_000;
const POWER_NS: u64 = 5_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Bus(Fault),
    /// The answer is not a HID descriptor.
    NotHid,
    /// The report descriptor is longer than the room for it.
    TooLong,
}

impl From<Fault> for Error {
    fn from(fault: Fault) -> Self {
        Error::Bus(fault)
    }
}

/// A part that has been readied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub address: u16,
    pub vendor: u16,
    pub product: u16,
    /// The longest input report, its two bytes of length included.
    pub input: u16,
}

fn wait<R: Regs>(controller: &mut Controller<R>, ns: u64) {
    let regs = controller.regs();
    let start = regs.now_ns();
    while regs.now_ns().saturating_sub(start) < ns {
        regs.pause();
    }
}

/// Wakes and resets the part at `address`, and reads its report descriptor into `report`;
/// the second value says how many bytes of it there are.
pub fn open<R: Regs>(
    controller: &mut Controller<R>,
    address: u16,
    register: u16,
    report: &mut [u8],
) -> Result<(Part, usize), Error> {
    let mut d = [0u8; DESCRIPTOR];
    controller.transfer(address, &register.to_le_bytes(), &mut d)?;
    let word = |at: usize| u16::from_le_bytes([d[at], d[at + 1]]);
    if usize::from(word(0)) != DESCRIPTOR || word(2) != 0x0100 {
        return Err(Error::NotHid);
    }
    let length = usize::from(word(4));
    let (report_register, command) = (word(6), word(16).to_le_bytes());
    let part = Part {
        address,
        vendor: word(20),
        product: word(22),
        input: word(10),
    };
    if part.input < 2 {
        return Err(Error::NotHid);
    }
    // Power on (state 0), and reset.
    controller.transfer(address, &[command[0], command[1], 0, SET_POWER], &mut [])?;
    wait(controller, POWER_NS);
    controller.transfer(address, &[command[0], command[1], 0, RESET], &mut [])?;
    wait(controller, RESET_NS);
    // The part says it is done with a report of no length, which is taken away here.
    let mut done = [0u8; 2];
    controller.transfer(address, &[], &mut done)?;
    let report = report.get_mut(..length).ok_or(Error::TooLong)?;
    controller.transfer(address, &report_register.to_le_bytes(), report)?;
    Ok((part, length))
}

/// The report that waits, without its two bytes of length; `None` when none does.
/// `buffer` must hold [`Part::input`] bytes.
pub fn poll<'a, R: Regs>(
    controller: &mut Controller<R>,
    part: &Part,
    buffer: &'a mut [u8],
) -> Result<Option<&'a [u8]>, Error> {
    let room = buffer
        .get_mut(..usize::from(part.input))
        .ok_or(Error::TooLong)?;
    controller.transfer(part.address, &[], room)?;
    let length = usize::from(u16::from_le_bytes([room[0], room[1]]));
    // Nothing to say is length 0; a part that does not drive the line reads as all ones.
    Ok((length > 2).then(|| room.get(2..length)).flatten())
}
