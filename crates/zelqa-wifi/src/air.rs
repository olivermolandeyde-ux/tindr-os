// SPDX-License-Identifier: Apache-2.0
//! The networks around, from the frames in which they say their names. All of it was
//! sent by strangers: nothing is taken for granted about lengths or contents.

/// A frame from the air, as the firmware hands it on.
pub const FRAME: (u8, u8) = (0x00, 0xc1);
/// What the firmware says of a frame, before the frame itself.
const ABOUT: usize = 64;
/// Heard whole and without errors.
const WHOLE: u8 = 0b11;
const HEADER: usize = 24;
/// Time, interval and abilities, before the elements.
const FIXED: usize = 12;
const NAME: u8 = 0;
const CHANNEL: u8 = 3;
const RSN: u8 = 48;
const OF_MAKERS: u8 = 221;

/// What it takes to get in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lock {
    Open = 0,
    /// Broken long ago.
    Wep = 1,
    Wpa = 2,
    Wpa2 = 3,
    /// Both ways of WPA2 and WPA3.
    Wpa2And3 = 4,
    Wpa3 = 5,
    /// Each user signs in by name.
    Company = 6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    pub address: [u8; 6],
    pub channel: u8,
    /// How strong it is, in dBm: nearer 0 is stronger.
    pub strength: i8,
    pub lock: Lock,
    name: [u8; 32],
    length: u8,
}

impl Network {
    /// The name as it was sent; empty when the network hides it.
    pub fn name(&self) -> &[u8] {
        &self.name[..usize::from(self.length)]
    }
}

/// The network that a message of kind [`FRAME`] tells of. `None` for other frames and
/// for damaged ones.
pub fn network(message: &[u8]) -> Option<Network> {
    let about = message.get(..ABOUT)?;
    let length = usize::from(u16::from_le_bytes([about[0], about[1]]));
    let frame = message.get(ABOUT..ABOUT.checked_add(length)?)?;
    if about[12] & WHOLE != WHOLE {
        return None;
    }
    // A network that says it is there, or answers one that asked.
    if !matches!(frame.first()?, 0x80 | 0x50) {
        return None;
    }
    let fixed = frame.get(HEADER..HEADER + FIXED)?;
    let locked = fixed[10] & 0x10 != 0;
    let mut found = Network {
        address: frame.get(16..22)?.try_into().ok()?,
        channel: about[42],
        strength: strength(about[40], about[41]),
        lock: if locked { Lock::Wep } else { Lock::Open },
        name: [0; 32],
        length: 0,
    };
    let (mut named, mut rsn) = (false, false);
    for (kind, data) in elements(&frame[HEADER + FIXED..]) {
        match kind {
            NAME if !named && data.len() <= 32 => {
                named = true;
                // A hidden name is sent as nothing or as zeros.
                if data.iter().any(|&byte| byte != 0) {
                    found.name[..data.len()].copy_from_slice(data);
                    found.length = data.len() as u8;
                }
            }
            // The frame may have been heard from the channel beside.
            CHANNEL if data.len() == 1 && (1..=14).contains(&data[0]) => found.channel = data[0],
            RSN if !rsn => {
                rsn = true;
                found.lock = rsn_lock(data);
            }
            OF_MAKERS if !rsn && data.starts_with(&[0x00, 0x50, 0xf2, 0x01]) => {
                found.lock = Lock::Wpa;
            }
            _ => {}
        }
    }
    named.then_some(found)
}

/// Of the two antennas' measures, each so many dBm below zero, 0 for none.
fn strength(a: u8, b: u8) -> i8 {
    let below = [a, b].into_iter().filter(|&below| below != 0).min();
    below.map_or(i8::MIN, |below| -(below.min(127) as i8))
}

/// Each element's kind and data, as far as they are whole.
fn elements(mut rest: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    core::iter::from_fn(move || {
        let (&[kind, length], after) = rest.split_first_chunk::<2>()?;
        let (data, next) = after.split_at_checked(usize::from(length))?;
        rest = next;
        Some((kind, data))
    })
}

/// What the network's list of ways to get in comes to.
fn rsn_lock(data: &[u8]) -> Lock {
    let ways = || {
        // Version and the group's cipher, then the ciphers for one, then the ways in.
        let ciphers = usize::from(u16::from_le_bytes([*data.get(6)?, *data.get(7)?]));
        let at = 8 + 4 * ciphers;
        let count = usize::from(u16::from_le_bytes([*data.get(at)?, *data.get(at + 1)?]));
        data.get(at + 2..at + 2 + 4 * count)
    };
    let (mut shared, mut newer, mut company) = (false, false, false);
    for way in ways().unwrap_or(&[]).as_chunks::<4>().0 {
        if way[..3] != [0x00, 0x0f, 0xac] {
            continue;
        }
        match way[3] {
            2 | 4 | 6 => shared = true,
            8 | 9 | 24 | 25 => newer = true,
            1 | 3 | 5 | 11..=13 => company = true,
            _ => {}
        }
    }
    match (shared, newer, company) {
        (true, true, _) => Lock::Wpa2And3,
        (false, true, _) => Lock::Wpa3,
        (false, false, true) => Lock::Company,
        _ => Lock::Wpa2,
    }
}

/// Networks kept: enough for a block of flats, and the strongest when there are more.
pub const MOST: usize = 48;

/// The networks heard, each by its address once.
#[derive(Debug)]
pub struct Around {
    list: [Option<Network>; MOST],
}

impl Default for Around {
    fn default() -> Self {
        Around::new()
    }
}

impl Around {
    pub const fn new() -> Self {
        Around { list: [None; MOST] }
    }

    pub fn heard(&mut self, new: Network) {
        let known = |old: &&mut Option<Network>| old.is_some_and(|n| n.address == new.address);
        if let Some(old) = self.list.iter_mut().find(known) {
            let mut new = new;
            // A name once given is not lost to a frame that hides it.
            if let Some(before) = old.filter(|_| new.length == 0) {
                (new.name, new.length) = (before.name, before.length);
            }
            *old = Some(new);
        } else if let Some(free) = self.list.iter_mut().find(|n| n.is_none()) {
            *free = Some(new);
        } else {
            let weakest = self.list.iter_mut().flatten().min_by_key(|n| n.strength);
            if let Some(weakest) = weakest.filter(|n| n.strength < new.strength) {
                *weakest = new;
            }
        }
    }

    /// How many were heard, with the hidden ones and each sender of the same name.
    pub fn count(&self) -> usize {
        self.list.iter().flatten().count()
    }

    /// Those with a name, each name once by its strongest sender, strongest first.
    pub fn named(&self) -> impl Iterator<Item = &Network> {
        let mut last: Option<(i8, [u8; 6])> = None;
        core::iter::from_fn(move || {
            let order = |n: &Network| (n.strength, n.address);
            let next = self
                .list
                .iter()
                .flatten()
                .filter(|n| n.length > 0 && last.is_none_or(|last| order(n) < last))
                .filter(|n| {
                    let same = self.list.iter().flatten().filter(|m| m.name() == n.name());
                    same.map(order).max() == Some(order(n))
                })
                .max_by_key(|n| order(n))?;
            last = Some(order(next));
            Some(next)
        })
    }
}
