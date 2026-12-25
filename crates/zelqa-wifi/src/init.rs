// SPDX-License-Identifier: Apache-2.0
//! What is said between the driver and the firmware once it runs: its own first
//! message, the extra file, the two commands that start the setting up, and where it
//! writes down what went wrong.

use crate::fw::Firmware;
use crate::{Card, write_inner};

/// The firmware's first message, and the status in it when all is well.
pub const ALIVE: (u8, u8) = (0, 0x01);
pub const ALIVE_OK: u16 = 0xcafe;
/// The extra file has been taken in.
pub const PNVM_TAKEN: (u8, u8) = (0x0c, 0xfe);
/// The setting up is done.
pub const SET_UP: (u8, u8) = (0, 0x04);
/// The two commands: what the driver is going to send, and how the radio is built.
pub const EXTENDED_SETUP: (u8, u8) = (0x02, 0x03);
pub const RADIO_SETUP: (u8, u8) = (0x01, 0x6a);
/// Says that the radio set-up is among what is sent.
pub const EXTENDED_DATA: [u8; 4] = [1 << 2, 0, 0, 0];

/// In [`PnvmPlace`]: the addresses of the pieces, of which there is room for this many.
pub const ADDRESSES: usize = 64;
/// Where in the scratch area the card reads where the extra file is.
pub const PNVM_AT: usize = 16;

const DOORBELL: u32 = 0x00d0_5c04;
const PNVM_IS_THERE: u32 = 1 << 20;
const MEMORY_AT: u32 = 0x40c;
const MEMORY: u32 = 0x41c;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alive {
    pub status: u16,
    /// The card's name for itself, which picks its part of the extra file.
    pub name: [u32; 3],
    /// Where in the card's memory its two error tables lie.
    pub lower_errors: u32,
    pub upper_errors: u32,
}

/// Reads the first message. `None` when it is of a shape not known here.
pub fn alive(data: &[u8]) -> Option<Alive> {
    // Two shapes, which differ only in what follows the name.
    if data.len() != 144 && data.len() != 152 {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    Some(Alive {
        status: u16::from_le_bytes([data[0], data[1]]),
        name: [word(116), word(120), word(124)],
        lower_errors: word(20),
        upper_errors: word(108) & !0xc000_0000,
    })
}

/// The 16 bytes of the scratch area that say where the pieces' addresses are listed
/// and how many bytes the pieces have together.
pub fn pnvm_place(addresses: u64, bytes: u32) -> [u8; 16] {
    let mut place = [0u8; 16];
    place[..8].copy_from_slice(&addresses.to_le_bytes());
    place[8..12].copy_from_slice(&bytes.to_le_bytes());
    place
}

/// Tells the card that the extra file is in place.
pub fn kick_pnvm(card: &mut impl Card) {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    write_inner(card, DOORBELL, PNVM_IS_THERE);
}

/// The radio set-up, as the firmware file says it should be.
pub fn radio_data(firmware: &Firmware<'_>) -> [u8; 28] {
    let mut data = [0u8; 28];
    data[..4].copy_from_slice(&firmware.radio.to_le_bytes());
    data[4..8].copy_from_slice(&firmware.calibration.0.to_le_bytes());
    data[8..12].copy_from_slice(&firmware.calibration.1.to_le_bytes());
    data
}

/// Reads words from the card's own memory.
pub fn read_memory(card: &mut impl Card, at: u32, into: &mut [u32]) {
    card.write(MEMORY_AT, at);
    for word in into {
        *word = card.read(MEMORY);
    }
}
