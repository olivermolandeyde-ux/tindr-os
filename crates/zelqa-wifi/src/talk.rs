// SPDX-License-Identifier: Apache-2.0
//! What the desktop and the driver say to each other over the driver's Gate, which has
//! the name [`SERVICE`]. Messages are of at most sixteen bytes; a text goes in pieces.

/// The name the driver's Gate has in the Registry. A confined program may not look it up.
pub const SERVICE: &str = "wifi";
/// To the driver: here, with a handle, is where the list is to be sent.
pub const HELLO: u8 = 1;
/// To the driver: listen for networks once more.
pub const AGAIN: u8 = 2;
/// To the driver: a piece of the name of the network to join, a line end, and its password.
pub const JOIN: u8 = 3;
/// To the driver: leave the network.
pub const LEAVE: u8 = 4;
/// From the driver: a piece of the list, and of how it stands with the connection: a
/// digit of [`Stands`], a line end and the network's name.
pub const LIST: u8 = 1;
pub const STANDING: u8 = 2;
/// From the driver: a piece of what it did to join, for whoever is to find out why it
/// did not work. There is no password in it.
pub const LOG: u8 = 3;
const PIECE: usize = 13;

/// How it stands with the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    Alone = 0,
    Joining = 1,
    /// Joined, with keys: what is sent goes through.
    Joined = 2,
    WrongPassword = 3,
    /// It said no, or threw this machine out.
    Refused = 4,
    /// It did not answer.
    Silent = 5,
    /// Its way of locking is not known here.
    NotKnown = 6,
    /// It is not heard any more.
    Gone = 7,
    /// The card or this driver stopped on the way: not the network's doing.
    Fault = 8,
}

/// The longest list sent.
pub const MOST: usize = 2048;

/// The messages that carry `text`; one empty last one when there is nothing.
pub fn pieces(kind: u8, text: &[u8]) -> impl Iterator<Item = ([u8; 16], usize)> {
    let count = text.len().div_ceil(PIECE).max(1);
    (0..count).map(move |i| {
        let from = (i * PIECE).min(text.len());
        let part = &text[from..(from + PIECE).min(text.len())];
        let mut message = [0u8; 16];
        message[..3].copy_from_slice(&[kind, u8::from(i + 1 == count), part.len() as u8]);
        message[3..3 + part.len()].copy_from_slice(part);
        (message, 3 + part.len())
    })
}

/// Reads one of `kind`: whether it is the last, and what it carries.
pub fn piece(kind: u8, message: &[u8]) -> Option<(bool, &[u8])> {
    let (&[first, last @ (0 | 1), length], data) = message.split_first_chunk::<3>()? else {
        return None;
    };
    (first == kind && data.len() == usize::from(length)).then_some((last == 1, data))
}
