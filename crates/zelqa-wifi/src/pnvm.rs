// SPDX-License-Identifier: Apache-2.0
//! The extra data the firmware asks for once it runs (PNVM), in pieces for one card
//! each. The firmware names itself with three words, and the chip and radio must match
//! too. It comes from outside, so every length is checked.

const SECTION: u32 = 19;
const HARDWARE: u32 = 58;
const NAME: u32 = 64;
/// A piece that only separates others.
const SEPARATOR: u32 = 0xdddd_eeee;
/// Pieces one card can have; the file for the BE201 has two.
pub const MOST_PIECES: usize = 8;

/// The pieces to give the card, in order.
#[derive(Debug, Clone, Copy)]
pub struct Pieces<'a> {
    pieces: [&'a [u8]; MOST_PIECES],
    count: usize,
}

impl<'a> Pieces<'a> {
    pub fn all(&self) -> &[&'a [u8]] {
        &self.pieces[..self.count]
    }
}

/// The piece at `at`: its kind, its bytes and where the next one starts.
fn at(file: &[u8], at: usize) -> Option<(u32, &[u8], usize)> {
    let head = file.get(at..at.checked_add(8)?)?;
    let kind = u32::from_le_bytes(head[..4].try_into().ok()?);
    let length = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
    let end = at.checked_add(8)?.checked_add(length)?;
    Some((
        kind,
        file.get(at + 8..end)?,
        end.checked_next_multiple_of(4)?,
    ))
}

/// The pieces for the card that calls itself `name`, with this chip and radio.
pub fn find(file: &[u8], name: [u32; 3], chip: u16, radio: u16) -> Option<Pieces<'_>> {
    let mut next = 0;
    while let Some((kind, data, after)) = at(file, next) {
        next = after;
        if kind != NAME || data.len() < 12 {
            continue;
        }
        let word = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
        if [word(0), word(4), word(8)] != name {
            continue;
        }
        if let Some(found) = part(file, next, chip, radio) {
            return Some(found);
        }
    }
    None
}

/// The part that starts at `next` and ends at the next name, if it is for this card.
fn part(file: &[u8], mut next: usize, chip: u16, radio: u16) -> Option<Pieces<'_>> {
    let mut found = Pieces {
        pieces: [&[]; MOST_PIECES],
        count: 0,
    };
    let mut fits = false;
    while let Some((kind, data, after)) = at(file, next) {
        next = after;
        match kind {
            NAME => break,
            HARDWARE if data.len() >= 4 => {
                fits |= u16::from_le_bytes([data[0], data[1]]) == chip
                    && u16::from_le_bytes([data[2], data[3]]) == radio;
            }
            // Four bytes that say where it goes, and then the data.
            SECTION if data.len() > 4 && data[..4] != SEPARATOR.to_le_bytes() => {
                *found.pieces.get_mut(found.count)? = &data[4..];
                found.count += 1;
            }
            _ => {}
        }
    }
    (fits && found.count > 0).then_some(found)
}
