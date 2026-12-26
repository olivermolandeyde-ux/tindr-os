// SPDX-License-Identifier: Apache-2.0
//! What the firmware is told between being set up and hearing the networks around: the
//! country, the antennas, a machine address to be, and the order to listen on each
//! channel. The listening is passive: nothing is sent into the air.

use crate::Card;

pub const COUNTRY: (u8, u8) = (0x01, 0xc8);
pub const ANTENNAS: (u8, u8) = (0x01, 0x98);
pub const BLUETOOTH: (u8, u8) = (0x01, 0x9b);
pub const CLOCK: (u8, u8) = (0x02, 0x01);
pub const SCAN_SETUP: (u8, u8) = (0x01, 0x0c);
pub const POWER: (u8, u8) = (0x01, 0x77);
pub const STATION: (u8, u8) = (0x03, 0x08);
pub const LINK: (u8, u8) = (0x03, 0x09);
pub const SCAN: (u8, u8) = (0x01, 0x0d);
/// The firmware is through all the channels.
pub const SCANNED: (u8, u8) = (0x00, 0x0f);

/// The firmware has heard from the networks around which country this is. It goes by the
/// rules there only when it is told to.
pub const COUNTRY_HEARD: (u8, u8) = (0x00, 0xc9);

/// Tells the firmware to go by the country in its message of kind [`COUNTRY_HEARD`].
pub fn country_data(heard: &[u8]) -> Option<[u8; 28]> {
    let &[second, first, source, _] = heard else {
        return None;
    };
    let mut data = [0u8; 28];
    data[..3].copy_from_slice(&[second, first, source]);
    Some(data)
}

/// Asks which country's rules hold now ("ZZ": whichever they are).
pub const COUNTRY_DATA: [u8; 28] = {
    let mut data = [0u8; 28];
    data[0] = b'Z';
    data[1] = b'Z';
    data[2] = 0x10;
    data
};
/// Shares the 2.4 GHz antenna with Bluetooth as the network needs it.
pub const BLUETOOTH_DATA: [u8; 8] = [1, 0, 0, 0, 0x11, 0, 0, 0];
/// The card's clock, built into the machine's chipset: exact when awake (2), 2.5 ms
/// before the bus must answer (8), and 12 ms to wake up.
pub const CLOCK_DATA: [u8; 8] = [0x0a, 0, 0, 0, 0xe0, 0x2e, 0, 0];
/// Never asleep: the driver asks the card, the card does not call.
pub const POWER_DATA: [u8; 4] = [0; 4];

/// The antennas that send and that hear, one bit each, from the firmware file's word on
/// how the radio is built.
pub fn antennas(radio: u32) -> (u8, u8) {
    ((radio >> 16) as u8 & 0xf, (radio >> 20) as u8 & 0xf)
}

pub fn antennas_data(radio: u32) -> [u8; 4] {
    u32::from(antennas(radio).0).to_le_bytes()
}

pub fn scan_setup_data(radio: u32) -> [u8; 12] {
    let (sends, hears) = antennas(radio);
    let mut data = [0u8; 12];
    data[4] = sends;
    data[8] = hears;
    data
}

const ADDRESS_PLACES: [u32; 2] = [0x38, 0x30];

/// The card's own address: the one the machine's maker gave it, else the one it was
/// made with. `None` when neither is one that a card can have.
pub fn address(card: &mut impl Card) -> Option<[u8; 6]> {
    ADDRESS_PLACES.into_iter().find_map(|at| {
        let first = card.read(at).to_be_bytes();
        let last = card.read(at + 4).to_be_bytes();
        let address = [first[0], first[1], first[2], first[3], last[2], last[3]];
        (address != [0; 6] && address[0] & 1 == 0).then_some(address)
    })
}

const ADD: u8 = 1;
const ORDINARY_STATION: u8 = 5;
/// Frames to groups, and beacons while not connected.
const HEARS: u8 = 1 << 2 | 1 << 3;

/// Station number 0, which belongs to no network yet.
pub fn station_data(address: [u8; 6]) -> [u8; 56] {
    let mut data = [0u8; 56];
    data[4] = ADD;
    data[8] = ORDINARY_STATION;
    data[12..18].copy_from_slice(&address);
    data[20] = HEARS;
    // It does not take acknowledgements inside a bundle of frames.
    data[32] = 1;
    data
}

/// Link number 0 of that station, on no channel yet.
pub fn link_data(address: [u8; 6]) -> [u8; 208] {
    let mut data = [0u8; 208];
    data[0] = ADD;
    data[12..16].fill(0xff);
    data[16..22].copy_from_slice(&address);
    data
}

/// The channels the card names in its answer on the country, in its order.
const NAMED: usize = 51;
/// Room for channels in the scan order.
const ROOM: usize = 68;

/// Number `at` in the card's order: 1 to 14, then every fourth from 36 and from 149.
fn channel(at: usize) -> u8 {
    match at {
        0..14 => at as u8 + 1,
        14..42 => 36 + 4 * (at as u8 - 14),
        _ => 149 + 4 * (at as u8 - 42),
    }
}

/// The channels that may be used where the machine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Country {
    pub letters: [u8; 2],
    list: [u8; NAMED],
    count: usize,
}

impl Country {
    /// Reads the firmware's answer to [`COUNTRY`]. `None` when it is of another shape.
    pub fn read(data: &[u8]) -> Option<Self> {
        const HEAD: usize = 24;
        let word = |at: usize| {
            let bytes = data.get(at..at.checked_add(4)?)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?))
        };
        let count = word(HEAD - 4)? as usize;
        if data.len() != HEAD.checked_add(count.checked_mul(4)?)? {
            return None;
        }
        let mut country = Country {
            letters: [data[5], data[4]],
            list: [0; NAMED],
            count: 0,
        };
        // Those after are of the 6 GHz band, which is not listened to yet.
        for at in 0..count.min(NAMED) {
            if word(HEAD + 4 * at)? & 1 != 0 {
                country.list[country.count] = channel(at);
                country.count += 1;
            }
        }
        Some(country)
    }

    pub fn channels(&self) -> &[u8] {
        &self.list[..self.count]
    }
}

/// Bytes of the scan order. Its parts, one after another: who asks, how long to listen,
/// the channels, how often, and what to send where it is allowed.
pub const SCAN_DATA: usize = CHANNELS + 4 + 8 * ROOM + 12 + ASKING;
const GENERAL: usize = 8;
const CHANNELS: usize = GENERAL + 36;
const OFTEN: usize = CHANNELS + 4 + 8 * ROOM;
const ASK: usize = OFTEN + 12;
const ASKING: usize = 1344;
/// Pass on all that is heard, stay longer where there is much, and never send.
const PASSIVELY: u16 = 1 << 1 | 1 << 7 | 1 << 11;
/// How much a scan matters next to other work, of 0 to 7.
const PRIORITY: u8 = 6;
/// Time units of 1.024 ms on a channel: when sending, and when only listening. A network
/// says its name about every hundredth.
const SENDING: u8 = 10;
const LISTENING: u8 = 110;
const BAND_24: u8 = 1 << 6;

/// Listens once on each of the country's channels.
pub fn scan_data(country: &Country, address: [u8; 6]) -> [u8; SCAN_DATA] {
    let mut data = [0u8; SCAN_DATA];
    data[4] = PRIORITY;
    let general = &mut data[GENERAL..CHANNELS];
    general[..2].copy_from_slice(&PASSIVELY.to_le_bytes());
    general[4..6].fill(SENDING);
    // The networks expected on a channel, for how long to stay: 2.4 GHz, 5 GHz, and the
    // three channels most use; and the most extra time in all.
    general[6..9].copy_from_slice(&[2, 8, 10]);
    general[10..12].copy_from_slice(&300u16.to_le_bytes());
    general[28] = PRIORITY;
    general[32..34].fill(LISTENING);
    let channels = &mut data[CHANNELS..OFTEN];
    // In the order that finds most first.
    channels[0] = 1 << 5;
    channels[1] = country.count as u8;
    channels[2..4].copy_from_slice(&[10, 2]);
    for (entry, &number) in channels[4..]
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(country.channels())
    {
        entry[3] = if number <= 14 { BAND_24 } else { 0 };
        entry[4] = number;
        entry[6] = 1;
    }
    // Once.
    data[OFTEN + 2] = 1;
    ask(&mut data[ASK..], address);
    data
}

/// The question "who is there", which the firmware wants in the order also when it is
/// told not to send it.
fn ask(into: &mut [u8], address: [u8; 6]) {
    const FRAME: usize = 20;
    const RATES: [u8; 10] = [1, 8, 0x82, 0x84, 0x8b, 0x96, 12, 18, 24, 36];
    const RATES_5: [u8; 10] = [1, 8, 0x8c, 18, 0x98, 36, 0xb0, 72, 96, 108];
    // Each part as where it begins in the frame and how long it is.
    for (entry, (from, length)) in [(0u16, 26u16), (26, 10), (36, 10), (46, 0), (46, 0)]
        .into_iter()
        .enumerate()
    {
        into[4 * entry..4 * entry + 2].copy_from_slice(&from.to_le_bytes());
        into[4 * entry + 2..4 * entry + 4].copy_from_slice(&length.to_le_bytes());
    }
    let frame = &mut into[FRAME..];
    frame[0] = 0x40;
    frame[4..10].fill(0xff);
    frame[10..16].copy_from_slice(&address);
    frame[16..22].fill(0xff);
    // An empty name, for all networks, takes bytes 24 and 25.
    frame[26..36].copy_from_slice(&RATES);
    frame[36..46].copy_from_slice(&RATES_5);
}

/// Whether the message that a scan is over says that it was done and not stopped.
pub fn scanned_all(data: &[u8]) -> bool {
    data.get(6) == Some(&1)
}
