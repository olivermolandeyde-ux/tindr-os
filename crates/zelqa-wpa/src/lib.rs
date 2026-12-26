// SPDX-License-Identifier: Apache-2.0
//! The password side of Wi-Fi: WPA2 with a password shared by all (IEEE 802.11,
//! "4-way handshake"). It says nothing itself: it reads the network's messages and
//! writes the answers, and gives the keys the card is to use. The password never leaves
//! this machine. What the network sends is not trusted before its checksum fits.
#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

use hmac::{Hmac, Mac};
use sha1::Sha1;

/// What a shared password and the network's name come to.
pub type Master = [u8; 32];
/// A key for the card.
pub type Key = [u8; 16];

/// The longest answer written.
pub const ANSWER: usize = HEAD + 64;
/// Bytes before the key data, from the version of the frame on.
const HEAD: usize = 99;
const KIND: usize = 1;
const LENGTH: usize = 2;
const DESCRIPTOR: usize = 4;
const INFO: usize = 5;
const KEY_LENGTH: usize = 7;
const REPLAY: usize = 9;
const NONCE: usize = 17;
const CHECKSUM: usize = 81;
const DATA_LENGTH: usize = 97;
/// The kind of frame that carries keys, and the only description of them in use.
const KEYS: u8 = 3;
const RSN_KEYS: u8 = 2;

/// Bits of the word that says what a message is.
const AES_AND_SHA1: u16 = 2;
const VERSION: u16 = 7;
const PAIRWISE: u16 = 1 << 3;
const INSTALL: u16 = 1 << 6;
const ANSWERED: u16 = 1 << 7;
const CHECKED: u16 = 1 << 8;
const SECURE: u16 = 1 << 9;
const ERROR: u16 = 1 << 10;
const ASKED: u16 = 1 << 11;
const ENCRYPTED: u16 = 1 << 12;

/// The longest that is read of what the network sends encrypted.
const MOST_DATA: usize = 512;

/// The master key: 4096 rounds, so that guessing passwords is slow. `None` when the
/// password is not one a network can have.
pub fn master(password: &str, name: &[u8]) -> Option<Master> {
    let printable = password.bytes().all(|b| (0x20..0x7f).contains(&b));
    if !(8..=63).contains(&password.len()) || !printable || name.len() > 32 {
        return None;
    }
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha1>(password.as_bytes(), name, 4096, &mut key);
    Some(key)
}

fn sum(key: &[u8], parts: &[&[u8]]) -> [u8; 20] {
    // A key of any length is taken.
    let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(key) else {
        return [0; 20];
    };
    parts.iter().for_each(|part| mac.update(part));
    mac.finalize().into_bytes().into()
}

/// The standard's way of making many key bytes of few.
fn stretch(key: &[u8], label: &[u8], data: &[&[u8]], out: &mut [u8]) {
    for (piece, count) in out.chunks_mut(20).zip(0u8..) {
        let mut parts: [&[u8]; 8] = [&[]; 8];
        parts[..2].copy_from_slice(&[label, &[0]]);
        let count = [count];
        let mut used = 2;
        for part in data.iter().take(5).copied().chain([&count[..]]) {
            parts[used] = part;
            used += 1;
        }
        let made = sum(key, &parts[..used]);
        piece.copy_from_slice(&made[..piece.len()]);
    }
}

/// The three keys of one connection.
#[derive(Clone, PartialEq, Eq)]
struct Session {
    checksum: Key,
    wrapping: Key,
    traffic: Key,
}

/// The key for what the network sends to all, and its number.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Group {
    pub key: Key,
    pub number: u8,
    /// The count the network had come to with it.
    pub count: [u8; 8],
}

/// Keys the card is to use from now on.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Keys {
    /// For this machine alone.
    pub own: Option<Key>,
    pub group: Option<Group>,
}

/// Which keys there are is printed, never what they are.
impl core::fmt::Debug for Keys {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (own, group) = (self.own.is_some(), self.group.is_some());
        write!(f, "Keys(own: {own}, group: {group})")
    }
}

impl core::fmt::Debug for Group {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Group(number: {})", self.number)
    }
}

/// What came of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Not for this, or not to be believed: nothing is sent.
    Ignored,
    /// Send so many bytes of the answer, and go on waiting.
    Send(usize),
    /// Send so many bytes, and when they are sent use these keys.
    Done(usize, Keys),
    /// The network is not the one its beacon said: leave it.
    Lied,
}

/// An element, held.
#[derive(Clone, Copy)]
struct Held {
    bytes: [u8; 257],
    length: usize,
}

impl Held {
    fn of(element: &[u8]) -> Self {
        let mut held = Held {
            bytes: [0; 257],
            length: element.len().min(257),
        };
        held.bytes[..held.length].copy_from_slice(&element[..held.length]);
        held
    }

    fn get(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

/// One connection's handshake.
pub struct Handshake {
    master: Master,
    network: [u8; 6],
    own: [u8; 6],
    nonce: [u8; 32],
    /// What this machine asked for when it joined, and what the network says it offers.
    asked: Held,
    offered: Held,
    session: Option<Session>,
    replay: Option<u64>,
    /// The keys have been given. The same ones are never given twice, which would start
    /// their count anew.
    installed: bool,
    group: Option<Group>,
}

impl core::fmt::Debug for Handshake {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Handshake(installed: {})", self.installed)
    }
}

impl Handshake {
    /// `nonce` must be drawn at random for each connection.
    pub fn new(
        master: Master,
        (network, own): ([u8; 6], [u8; 6]),
        nonce: [u8; 32],
        (asked, offered): (&[u8], &[u8]),
    ) -> Self {
        Handshake {
            master,
            network,
            own,
            nonce,
            asked: Held::of(asked),
            offered: Held::of(offered),
            session: None,
            replay: None,
            installed: false,
            group: None,
        }
    }

    fn session(&self, theirs: &[u8]) -> Session {
        let (first, second) = match self.network < self.own {
            true => (&self.network, &self.own),
            false => (&self.own, &self.network),
        };
        let (low, high) = match theirs < &self.nonce[..] {
            true => (theirs, &self.nonce[..]),
            false => (&self.nonce[..], theirs),
        };
        let mut made = [0u8; 48];
        let data: [&[u8]; 4] = [first, second, low, high];
        stretch(&self.master, b"Pairwise key expansion", &data, &mut made);
        let part = |at: usize| {
            let mut key = [0u8; 16];
            key.copy_from_slice(&made[at..at + 16]);
            key
        };
        Session {
            checksum: part(0),
            wrapping: part(16),
            traffic: part(32),
        }
    }

    /// Reads one message, from its version on, and writes the answer into `out`.
    pub fn hear(&mut self, message: &[u8], out: &mut [u8; ANSWER]) -> Outcome {
        self.read(message, out).unwrap_or(Outcome::Ignored)
    }

    fn read(&mut self, message: &[u8], out: &mut [u8; ANSWER]) -> Option<Outcome> {
        let head = message.get(..HEAD)?;
        let word = |at: usize| u16::from_be_bytes([head[at], head[at + 1]]);
        // What the frame is padded with after its length is not part of it.
        let message = message.get(..4 + usize::from(word(LENGTH)))?;
        let data = message.get(HEAD..HEAD.checked_add(usize::from(word(DATA_LENGTH)))?)?;
        let info = word(INFO);
        if head[KIND] != KEYS
            || head[DESCRIPTOR] != RSN_KEYS
            || info & VERSION != AES_AND_SHA1
            || info & ANSWERED == 0
            || info & (ERROR | ASKED) != 0
        {
            return None;
        }
        let replay = u64::from_be_bytes(head[REPLAY..REPLAY + 8].try_into().ok()?);
        if self.replay.is_some_and(|last| replay <= last) {
            return None;
        }
        if info & CHECKED == 0 {
            // The first message. Anybody could have sent it: nothing is kept but the
            // keys to try the third with.
            if info & PAIRWISE == 0 || self.installed {
                return None;
            }
            let session = self.session(&head[NONCE..NONCE + 32]);
            let length = answer(
                out,
                (PAIRWISE, head),
                Some(&self.nonce),
                self.asked.get(),
                &session,
            )?;
            self.session = Some(session);
            return Some(Outcome::Send(length));
        }
        let session = self.session.clone()?;
        if !fits(message, &session.checksum) {
            return None;
        }
        self.replay = Some(replay);
        if info & ENCRYPTED == 0 || info & SECURE == 0 {
            return None;
        }
        let mut room = [0u8; MOST_DATA];
        let data = unwrap(&session.wrapping, data, &mut room)?;
        let mut group = group_key(data);
        if let Some(group) = &mut group {
            group.count.copy_from_slice(&head[65..73]);
        }
        // The same key given once more is not started anew.
        let same = |new: &Group| {
            let known = |old: Group| (old.key, old.number) == (new.key, new.number);
            self.group.is_some_and(known)
        };
        let group = group.filter(|new| !same(new));
        self.group = group.or(self.group);
        if info & PAIRWISE == 0 {
            // A new group key while connected.
            let length = answer(out, (SECURE, head), None, &[], &session)?;
            return Some(Outcome::Done(length, Keys { own: None, group }));
        }
        if info & INSTALL == 0 {
            return None;
        }
        // The keys of this session were made of the first message's nonce: the third's
        // must be the same.
        if self.session(&head[NONCE..NONCE + 32]) != session {
            return None;
        }
        // What was offered in the open is said again under the checksum. Is it another,
        // somebody has changed the first.
        if element(data, 48) != self.offered.get().get(2..) {
            return Some(Outcome::Lied);
        }
        let length = answer(out, (PAIRWISE | SECURE, head), None, &[], &session)?;
        let own = (!self.installed).then_some(session.traffic);
        self.installed = true;
        Some(Outcome::Done(length, Keys { own, group }))
    }
}

impl Drop for Handshake {
    fn drop(&mut self) {
        self.master = [0; 32];
        self.session = None;
        core::hint::black_box(&self.master);
    }
}

/// Writes the answer to the message that began with `head`.
fn answer(
    out: &mut [u8; ANSWER],
    (what, head): (u16, &[u8]),
    nonce: Option<&[u8; 32]>,
    data: &[u8],
    session: &Session,
) -> Option<usize> {
    let length = HEAD + data.len();
    out.fill(0);
    out[0] = 1;
    out[KIND] = KEYS;
    out[LENGTH..LENGTH + 2].copy_from_slice(&((length - 4) as u16).to_be_bytes());
    out[DESCRIPTOR] = RSN_KEYS;
    out[INFO..INFO + 2].copy_from_slice(&(AES_AND_SHA1 | CHECKED | what).to_be_bytes());
    // The length of the key is said only by the network.
    out[KEY_LENGTH..KEY_LENGTH + 2].fill(0);
    out[REPLAY..REPLAY + 8].copy_from_slice(&head[REPLAY..REPLAY + 8]);
    if let Some(nonce) = nonce {
        out[NONCE..NONCE + 32].copy_from_slice(nonce);
    }
    out[DATA_LENGTH..DATA_LENGTH + 2].copy_from_slice(&(data.len() as u16).to_be_bytes());
    out.get_mut(HEAD..length)?.copy_from_slice(data);
    let made = sum(&session.checksum, &[&out[..length]]);
    out[CHECKSUM..CHECKSUM + 16].copy_from_slice(&made[..16]);
    Some(length)
}

/// Whether the message's checksum is what the one who knows the password makes.
fn fits(message: &[u8], key: &Key) -> bool {
    let Some(given) = message.get(CHECKSUM..CHECKSUM + 16) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(key) else {
        return false;
    };
    mac.update(&message[..CHECKSUM]);
    mac.update(&[0; 16]);
    mac.update(&message[CHECKSUM + 16..]);
    // Compared in the same time however much of it is right.
    mac.verify_truncated_left(given).is_ok()
}

fn unwrap<'b>(key: &Key, data: &[u8], room: &'b mut [u8; MOST_DATA]) -> Option<&'b [u8]> {
    let length = data.len().checked_sub(8)?;
    let out = room.get_mut(..length)?;
    let key = aes_kw::KekAes128::from(*key);
    key.unwrap(data, out).ok()?;
    Some(out)
}

/// The data of the first element of this kind.
fn element(mut data: &[u8], wanted: u8) -> Option<&[u8]> {
    loop {
        let (&[kind, length], rest) = data.split_first_chunk::<2>()?;
        let (body, next) = rest.split_at_checked(usize::from(length))?;
        if kind == wanted {
            return Some(body);
        }
        data = next;
    }
}

fn group_key(mut data: &[u8]) -> Option<Group> {
    loop {
        let (&[kind, length], rest) = data.split_first_chunk::<2>()?;
        let (body, next) = rest.split_at_checked(usize::from(length))?;
        if kind == 0xdd
            && let Some(&[number, _, ref key @ ..]) = body.strip_prefix(&[0x00, 0x0f, 0xac, 1])
        {
            return Some(Group {
                key: key.try_into().ok()?,
                number: number & 3,
                count: [0; 8],
            });
        }
        data = next;
    }
}
