// SPDX-License-Identifier: Apache-2.0
//! Joining a network: the orders that tune the card to it, the two questions that let
//! this machine in, and frames in and out. The password is the business of `zelqa-wpa`.

use crate::air::Network;

pub const CHANNEL: (u8, u8) = (0x01, 0x08);
pub const PEER: (u8, u8) = (0x03, 0x0a);
pub const RATES: (u8, u8) = (0x05, 0x0f);
pub const QUEUE: (u8, u8) = (0x05, 0x17);
pub const KEY: (u8, u8) = (0x05, 0x18);
/// Asks for the air to be kept on the network's channel for a while.
pub const STAY: (u8, u8) = (0x03, 0x05);
/// Whether that has begun or ended.
pub const STAYS: (u8, u8) = (0x03, 0xfb);
/// What became of a frame that was sent.
pub const SENT: (u8, u8) = (0x00, 0x1c);

const ADD: u8 = 1;
const CHANGE: u8 = 2;
/// The kinds of traffic a queue is for: frames about the connection, and data.
pub const ABOUT: u8 = 15;
pub const DATA: u8 = 0;
/// Frames a queue has room for, and what is written of them for the card.
pub const ROOM: usize = 128;
/// Bytes of the list of lengths beside each queue.
pub const LENGTHS: usize = 2 * 4096;

/// Tunes to the network's channel, 20 MHz wide.
pub fn channel_data(network: &Network) -> [u8; 32] {
    let mut data = [0u8; 32];
    data[4] = ADD;
    data[8] = network.channel;
    data[12] = u8::from(network.channel <= 14);
    // The other half of a wide channel, which this is not.
    data[28] = 4;
    data
}

/// Which speeds a control frame may be answered with: those all must know.
const MUST_24: u8 = 0x0f;
const MUST: u8 = 0x15;

/// What of the link is told.
const ACTIVE: u8 = 1;
const SPEEDS: u8 = 1 << 1;
const TURNS: u8 = 1 << 3;
const BEATS: u8 = 1 << 4;

/// How far the link has come. The first two cannot be one order: the card passes over
/// the channel in an order that turns the link on, and then stops for want of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Put on the channel tuned to, still off.
    Tuned,
    On,
    /// Told the network's rhythm as well.
    Joined,
}

/// Takes the link one step further.
pub fn link_data(network: &Network, address: [u8; 6], step: Step) -> [u8; 208] {
    let mut data = [0u8; 208];
    data[0] = CHANGE;
    data[16..22].copy_from_slice(&address);
    data[24] = match step {
        Step::Tuned => SPEEDS,
        Step::On => ACTIVE,
        Step::Joined => SPEEDS | TURNS | BEATS,
    };
    data[28] = u8::from(step != Step::Tuned);
    data[36] = MUST_24;
    data[40] = MUST;
    data[48] = 1;
    // Waiting times before sending, by how much it hurries: background, ordinary,
    // pictures, speech. The least and most of the draw, and the pause before it.
    let turns: [(u16, u16, u8, u8); 4] = [
        (15, 1023, 7, 1),
        (15, 1023, 3, 2),
        (7, 15, 2, 4),
        (3, 7, 2, 8),
    ];
    for (entry, (least, most, pause, way)) in
        data[60..92].as_chunks_mut::<8>().0.iter_mut().zip(turns)
    {
        entry[..2].copy_from_slice(&least.to_le_bytes());
        entry[2..4].copy_from_slice(&most.to_le_bytes());
        (entry[4], entry[5]) = (pause, way);
    }
    let beat = u32::from(network.interval.max(1));
    data[136..140].copy_from_slice(&beat.to_le_bytes());
    data[140..144].copy_from_slice(&(beat * u32::from(network.dtim.max(1))).to_le_bytes());
    data
}

/// The network as the one spoken with. `number` is what it calls this machine, 0 until
/// it does; `open` when the keys are in place.
pub fn peer_data(network: &Network, number: u16, open: bool) -> [u8; 112] {
    let mut data = [0u8; 112];
    data[4] = 1;
    data[8..14].copy_from_slice(&network.address);
    data[16..22].copy_from_slice(&network.address);
    data[28..30].copy_from_slice(&number.to_le_bytes());
    data[36] = u8::from(!open);
    data
}

/// The speeds the card may choose among: the old ones, up to 54 Mbit/s.
pub fn rates_data(network: &Network, antennas: u8) -> [u8; 44] {
    let mut data = [0u8; 44];
    data[0] = 1;
    data[10] = antennas & 3;
    data[14..16].copy_from_slice(&network.speeds().to_le_bytes());
    data
}

/// A queue for one kind of traffic, whose descriptors and lengths lie at `ring` and
/// `lengths`.
pub fn queue_data(kind: u8, ring: u64, lengths: u64) -> [u8; 36] {
    let mut data = [0u8; 36];
    data[4] = 1;
    data[8] = kind;
    data[16] = ROOM.ilog2() as u8 - 3;
    data[20..28].copy_from_slice(&lengths.to_le_bytes());
    data[28..36].copy_from_slice(&ring.to_le_bytes());
    data
}

/// The queue's number and where in it to begin.
pub fn queue(answer: &[u8]) -> Option<(u16, u16)> {
    let &[a, b, _, _, c, d, _, _] = answer else {
        return None;
    };
    let number = u16::from_le_bytes([a, b]);
    // Number 0 is the commands' own, and there are not more than this.
    (1..512)
        .contains(&number)
        .then_some((number, u16::from_le_bytes([c, d])))
}

/// For 900 ms.
pub fn stay_data() -> [u8; 24] {
    let mut data = [0u8; 24];
    data[4] = ADD;
    data[12..14].copy_from_slice(&878u16.to_le_bytes());
    data
}

/// Whether a message of kind [`STAYS`] says that it has begun.
pub fn stays(data: &[u8]) -> bool {
    data.len() == 16 && data[4] != 0 && data[8] != 0
}

/// This machine as part of the network, or of none. `open` when the keys are in place.
pub fn station_data(address: [u8; 6], number: u16, open: bool) -> [u8; 56] {
    let mut data = crate::scan::station_data(address);
    data[4] = CHANGE;
    if number != 0 {
        // Frames to groups, and no longer every beacon.
        data[20] = 1 << 2;
        data[36] = 1;
        data[40..42].copy_from_slice(&number.to_le_bytes());
        // Goes before Bluetooth until it is open.
        data[44] = if open { 0 } else { 1 << 5 };
    }
    data
}

/// A key: for this machine alone, or with `group` its number and count for what is sent
/// to all, which is only for hearing.
pub fn key_data(key: &[u8; 16], group: Option<(u8, [u8; 8])>) -> [u8; 80] {
    const CCMP: u8 = 2;
    const ONLY_HEAR: u8 = 1 << 3;
    const TO_ALL: u8 = 1 << 6;
    let mut data = [0u8; 80];
    data[0] = ADD;
    data[4] = 1;
    data[12] = CCMP;
    data[16..32].copy_from_slice(key);
    if let Some((number, count)) = group {
        data[8] = number;
        data[12] |= ONLY_HEAR | TO_ALL;
        data[64..72].copy_from_slice(&count);
    }
    data
}

const HEADER: usize = 24;
/// In a header's second byte: what follows it is encrypted.
const LOCKED: u8 = 0x40;
const TO_ALL: [u8; 6] = [0xff; 6];

/// "It is me": the first of the two questions, which any network says yes to.
pub fn knock(network: &Network, own: [u8; 6], out: &mut [u8]) -> Option<usize> {
    let frame = out.get_mut(..HEADER + 6)?;
    frame.fill(0);
    header(frame, 0xb0, network.address, own, network.address);
    frame[HEADER + 2] = 1;
    Some(frame.len())
}

fn header(frame: &mut [u8], kind: u8, to: [u8; 6], from: [u8; 6], third: [u8; 6]) {
    frame[0] = kind;
    frame[4..10].copy_from_slice(&to);
    frame[10..16].copy_from_slice(&from);
    frame[16..22].copy_from_slice(&third);
}

/// What this machine asks for: AES for itself, a shared password, and for all what the
/// network uses, which must be AES as well.
pub const ASKED: [u8; 22] = [
    48, 20, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 2, 0, 0,
];

/// "Let me in": the second question.
pub fn ask(network: &Network, own: [u8; 6], out: &mut [u8]) -> Option<usize> {
    out.get_mut(..HEADER + 4)?.fill(0);
    header(out, 0x00, network.address, own, network.address);
    let low = network.channel <= 14;
    // Part of a network with a password; short pauses where the old standard is.
    let abilities: u16 = 1 | 1 << 4 | if low { 1 << 10 | 1 << 5 } else { 0 };
    out[HEADER..HEADER + 2].copy_from_slice(&abilities.to_le_bytes());
    // Wakes up for every tenth beacon at the least.
    out[HEADER + 2] = 10;
    let mut at = HEADER + 4;
    let mut element = |kind: u8, data: &[u8]| {
        let end = at + 2 + data.len();
        let room = out.get_mut(at..end)?;
        room[..2].copy_from_slice(&[kind, data.len() as u8]);
        room[2..].copy_from_slice(data);
        at = end;
        Some(())
    };
    element(0, network.name())?;
    let (first, more) = network.rates.split_at(network.rate_count.min(8));
    element(1, first)?;
    let more = &more[..network.rate_count.saturating_sub(8).min(more.len())];
    if !more.is_empty() {
        element(50, more)?;
    }
    element(48, &ASKED[2..])?;
    Some(at)
}

/// What the network answered to one of the two questions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// To the first, with why not (0 is yes).
    Knock(u16),
    /// To the second: why not, and what this machine is called there.
    Ask(u16, u16),
    /// It has thrown this machine out, and why.
    Out(u16),
}

/// A frame from the network, out of a message of kind [`crate::air::FRAME`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard<'a> {
    Answer(Answer),
    Data(Data<'a>),
}

/// A data frame, as it would be on a cable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Data<'a> {
    pub to: [u8; 6],
    pub from: [u8; 6],
    /// From its type on.
    pub data: &'a [u8],
    /// Its number among those with the same key: each is higher than the one before,
    /// or somebody has sent an old one again. `None` when it was not encrypted.
    pub count: Option<u64>,
}

/// The network's frame in `message`, if it is one and it is to this machine or to all.
/// Once there are keys, a data frame counts only when the card has decrypted it.
pub fn heard<'a>(
    message: &'a [u8],
    network: [u8; 6],
    own: [u8; 6],
    keys: bool,
) -> Option<Heard<'a>> {
    let (about, frame) = crate::air::frame(message)?;
    let status = u32::from_le_bytes([about[12], about[13], about[14], about[15]]);
    let part = |at: usize| -> Option<[u8; 6]> { frame.get(at..at + 6)?.try_into().ok() };
    let (to, from) = (part(4)?, part(10)?);
    if from != network || (to != own && to[0] & 1 == 0) {
        return None;
    }
    let word = |at: usize| Some(u16::from_le_bytes([*frame.get(at)?, *frame.get(at + 1)?]));
    let locked = frame[1] & LOCKED != 0;
    match frame[0] {
        0xb0 if to == own => {
            // Of the open kind, and the second step of it.
            if (word(HEADER)?, word(HEADER + 2)?) != (0, 2) {
                return None;
            }
            Some(Heard::Answer(Answer::Knock(word(HEADER + 4)?)))
        }
        0x10 if to == own => {
            let (why, number) = (word(HEADER + 2)?, word(HEADER + 4)? & 0x3fff);
            Some(Heard::Answer(Answer::Ask(why, number)))
        }
        0xc0 | 0xa0 => Some(Heard::Answer(Answer::Out(word(HEADER)?))),
        // Data from the network, with or without a word on how much it hurries.
        kind @ (0x08 | 0x88) if frame[1] & 0x03 == 0x02 => {
            // In pieces: not put together.
            if frame[1] & 0x04 != 0 || frame[22] & 0x0f != 0 {
                return None;
            }
            let mut start = HEADER;
            if kind == 0x88 {
                // Several frames in one, which was not agreed on.
                if frame.get(HEADER)? & 0x80 != 0 {
                    return None;
                }
                start += 2;
            }
            let mut end = frame.len();
            let mut count = None;
            if locked {
                // By AES, and with a checksum that fits.
                const DECRYPTED: u32 = 1 << 6 | 2 << 8;
                const LOOKED_AT: u32 = 1 << 6 | 7 << 8;
                if status & LOOKED_AT != DECRYPTED {
                    return None;
                }
                // The count is still there before the data, and the checksum after.
                let at = |i: usize| frame.get(start + i).copied();
                let bytes = [0, 0, at(7)?, at(6)?, at(5)?, at(4)?, at(1)?, at(0)?];
                count = Some(u64::from_be_bytes(bytes));
                start += 8;
            } else if keys {
                return None;
            }
            // The card has filled up to a whole word, right before the data.
            if about[3] & 0x20 != 0 {
                start += 2;
            }
            end = end.checked_sub(usize::from(about[2] >> 4) * 2)?;
            let data = frame.get(start..end)?;
            // Sent as what it would be on a cable.
            let data = data.strip_prefix(&[0xaa, 0xaa, 0x03, 0, 0, 0])?;
            let from = part(16)?;
            Some(Heard::Data(Data {
                to,
                from,
                data,
                count,
            }))
        }
        _ => None,
    }
}

/// For the log, of a data frame from `network` that [`heard`] could not read: the first
/// two bytes of its header, high, and what the card said of it, low.
pub fn unread(message: &[u8], network: [u8; 6]) -> Option<u32> {
    let (about, frame) = crate::air::frame(message)?;
    if frame.get(10..16)? != network || !matches!(frame[0], 0x08 | 0x88) {
        return None;
    }
    Some(u32::from_be_bytes([
        frame[1], frame[0], about[13], about[12],
    ]))
}

/// Writes `data`, from its type on, as a frame to `to` through the network.
pub fn data(
    network: [u8; 6],
    own: [u8; 6],
    to: [u8; 6],
    data: &[u8],
    out: &mut [u8],
) -> Option<usize> {
    const START: usize = HEADER + 6;
    let end = START + data.len();
    let frame = out.get_mut(..end)?;
    frame[..HEADER].fill(0);
    header(frame, 0x08, network, own, to);
    frame[1] = 1;
    frame[HEADER..START].copy_from_slice(&[0xaa, 0xaa, 0x03, 0, 0, 0]);
    frame[START..].copy_from_slice(data);
    Some(end)
}

/// What is written of a frame for the card: this, then the frame's header.
pub const ORDER: usize = 32;
const FIRST: usize = 20;

/// The order that sends `frame`, with its header, and the descriptor that says where in
/// the memory at `at` all of it is: the order first, and right after it the rest of the
/// frame. `slot` is its place in queue `number`. Gives the length of what was written.
pub fn send(
    bytes: &mut [u8],
    descriptor: &mut [u8; crate::tx::DESCRIPTOR],
    at: u64,
    (number, slot): (u16, u16),
    frame: &[u8],
    with_key: bool,
) -> Option<usize> {
    const WITHOUT_KEY: u16 = 1 << 1;
    const HURRIES: u16 = 1 << 2;
    let total = ORDER + frame.len();
    if frame.len() <= HEADER || bytes.len() < total {
        return None;
    }
    bytes[..ORDER].fill(0);
    bytes[0] = SENT.1;
    bytes[2..4].copy_from_slice(&(number << 8 | slot & 0xff).to_le_bytes());
    bytes[4..6].copy_from_slice(&(frame.len() as u16).to_le_bytes());
    let flags = if with_key { 0 } else { WITHOUT_KEY | HURRIES };
    bytes[6..8].copy_from_slice(&flags.to_le_bytes());
    // The header's length in halves of words.
    bytes[9] = (HEADER / 2) as u8;
    bytes[ORDER..total].copy_from_slice(frame);
    if with_key {
        // The card encrypts, but it does not write in the header that it has: without
        // this the network throws the frame away.
        bytes[ORDER + 1] |= LOCKED;
    }
    descriptor.fill(0);
    descriptor[0] = 3;
    let body = ORDER + HEADER;
    let pieces = [(0, FIRST), (FIRST, body - FIRST), (body, total - body)];
    for (entry, (from, length)) in descriptor[2..]
        .as_chunks_mut::<10>()
        .0
        .iter_mut()
        .zip(pieces)
    {
        entry[..2].copy_from_slice(&(length as u16).to_le_bytes());
        entry[2..].copy_from_slice(&(at + from as u64).to_le_bytes());
    }
    Some(total)
}

/// Whether a message of kind [`SENT`] says that the network got the frame, and the raw
/// word that says so.
pub fn arrived(data: &[u8]) -> Option<(bool, u16)> {
    let word = u16::from_le_bytes([*data.get(40)?, *data.get(41)?]);
    Some((matches!(word & 0xff, 1 | 2), word))
}

/// To all on the network.
pub const EVERYBODY: [u8; 6] = TO_ALL;
/// The type of a frame that carries keys.
pub const KEY_FRAME: [u8; 2] = [0x88, 0x8e];
