// SPDX-License-Identifier: Apache-2.0
//! Sending a command to the firmware. The command queue is a ring of descriptors, each
//! naming the pieces of memory that make up one command: its first twenty bytes, and
//! the rest. After a descriptor is filled the card is told how far the ring goes.

/// Bytes of one descriptor.
pub const DESCRIPTOR: usize = 256;
/// Bytes a command may take with its header: the order to scan is the longest.
pub const COMMAND: usize = 2048;
/// The part of a command the card takes by itself first.
const FIRST: usize = 20;
const HEADER: usize = 8;
/// The command queue's number.
const QUEUE: u16 = 0;

/// Where one command lies, as the driver fills it in.
#[derive(Debug, Clone, Copy)]
pub struct Command<'a> {
    pub group: u8,
    pub command: u8,
    pub data: &'a [u8],
}

/// The number the card gives back with its answer to the command at `index`.
pub fn sequence(index: u16) -> u16 {
    QUEUE << 8 | (index & 0xff)
}

/// Writes the command and its descriptor. `at` is where the card finds `bytes`. `None`
/// when the command is too long.
pub fn build(
    bytes: &mut [u8; COMMAND],
    descriptor: &mut [u8; DESCRIPTOR],
    at: u64,
    index: u16,
    command: Command<'_>,
) -> Option<()> {
    let total = HEADER.checked_add(command.data.len())?;
    if total > COMMAND {
        return None;
    }
    bytes.fill(0);
    bytes[0] = command.command;
    bytes[1] = command.group;
    bytes[2..4].copy_from_slice(&sequence(index).to_le_bytes());
    bytes[4..6].copy_from_slice(&(command.data.len() as u16).to_le_bytes());
    bytes[HEADER..total].copy_from_slice(command.data);
    descriptor.fill(0);
    let pieces = if total > FIRST { 2u16 } else { 1 };
    descriptor[..2].copy_from_slice(&pieces.to_le_bytes());
    let mut piece = |n: usize, length: usize, from: u64| {
        let entry = 2 + 10 * n;
        descriptor[entry..entry + 2].copy_from_slice(&(length as u16).to_le_bytes());
        descriptor[entry + 2..entry + 10].copy_from_slice(&from.to_le_bytes());
    };
    piece(0, total.min(FIRST), at);
    if total > FIRST {
        piece(1, total - FIRST, at + FIRST as u64);
    }
    Some(())
}
