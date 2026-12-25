// SPDX-License-Identifier: Apache-2.0
//! What a "Bz" card reads from memory when it starts: where the pieces of its firmware
//! are, and where it may write. The layouts are the card's; every number is little
//! endian and nothing is padded.

use crate::fw::{Firmware, Part};

/// Bytes of the "peripheral scratch" area, and of the context that points at it.
pub const SCRATCH: usize = 1724;
pub const CONTEXT: usize = 104;
/// Sections one processor can be given.
const MOST_PER_PART: usize = 64;

/// Where in the scratch area the lists of section addresses begin: the upper
/// processor's, then the lower's, then the paged ones.
const UPPER_AT: usize = 124;
const LOWER_AT: usize = UPPER_AT + 8 * MOST_PER_PART;
const PAGED_AT: usize = LOWER_AT + 8 * MOST_PER_PART;
/// How much of the area the card is told of when it holds no extra firmware.
pub const SCRATCH_USED: u32 = (PAGED_AT + 8 * MOST_PER_PART) as u32;

/// Receive buffers of 4 KiB, 256-byte transfer descriptors.
const CONTROL: u32 = 1 << 16 | 1 << 17 | 0x000c_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooMany;

fn put16(to: &mut [u8], at: usize, value: u16) {
    to[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(to: &mut [u8], at: usize, value: u32) {
    to[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(to: &mut [u8], at: usize, value: u64) {
    to[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// Fills the scratch area. `placed[i]` is where section `i` of the firmware was put, and
/// `free_buffers` the list of receive buffers.
pub fn scratch(
    to: &mut [u8; SCRATCH],
    hw_rev: u32,
    free_buffers: u64,
    firmware: &Firmware<'_>,
    placed: &[u64],
) -> Result<(), TooMany> {
    to.fill(0);
    // Version 0 of the layout, of the card with this revision, this many words long.
    put16(to, 0, hw_rev as u16);
    put16(to, 4, (SCRATCH / 4) as u16);
    put32(to, 8, CONTROL);
    put64(to, 48, free_buffers);
    let mut used = [0usize; 3];
    for (section, &at) in firmware.sections().iter().zip(placed) {
        let (list, count) = match section.part {
            Part::Upper => (UPPER_AT, &mut used[0]),
            Part::Lower => (LOWER_AT, &mut used[1]),
            Part::Paged => (PAGED_AT, &mut used[2]),
        };
        if *count == MOST_PER_PART {
            return Err(TooMany);
        }
        put64(to, list + 8 * *count, at);
        *count += 1;
    }
    Ok(())
}

/// The addresses the context points the card to.
#[derive(Debug, Clone, Copy)]
pub struct Places {
    pub scratch: u64,
    /// A page: the card's notes, and two places it writes queue positions.
    pub info: u64,
    /// The list of receive buffers it has used, and how far it has come.
    pub used_buffers: u64,
    pub receive_status: u64,
    /// The queue of commands to the card.
    pub commands: u64,
}

/// Commands the queue holds and receive buffers there are, as powers of two.
pub const COMMANDS_LOG2: u16 = 7;
pub const BUFFERS_LOG2: u16 = 9;

pub fn context(to: &mut [u8; CONTEXT], at: Places) {
    to.fill(0);
    put64(to, 8, at.info);
    put64(to, 16, at.receive_status);
    put64(to, 24, at.info + 2048);
    put64(to, 32, at.info + 3072);
    put64(to, 52, at.commands);
    put64(to, 60, at.used_buffers);
    put16(to, 68, COMMANDS_LOG2 - 3);
    put16(to, 70, BUFFERS_LOG2);
    // After the sizes come four vectors, four header sizes and two words of flags.
    put64(to, 88, at.scratch);
    put32(to, 96, SCRATCH_USED);
}
