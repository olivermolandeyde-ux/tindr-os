// SPDX-License-Identifier: Apache-2.0
//! What the display service and an app in its own process say to each other.
//!
//! The display makes a Gate for the app, starts it and invites it to that Gate. The app
//! makes a Gate of its own, and says [`FromApp::Hello`] with a handle that can only send
//! to it. The display decides how large the pictures are: it makes the shared memory they
//! come in and moves it to the app with [`ToApp::Size`]. The app draws there and says
//! [`FromApp::Frame`] when a picture is finished; it does not draw again before
//! [`ToApp::Shown`]. The display never waits for an app.
#![no_std]

extern crate alloc;

use alloc::collections::VecDeque;

/// The most one message takes. A message of 32 bytes is the kernel's word that a Task
/// has ended, so none of these is that long.
pub const MAX: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FromApp {
    /// With the handle to send to the app on. `height` is how high its views want to be
    /// at `width`, both at scale 1.
    Hello { width: u16, height: u16 },
    /// A picture is finished.
    Frame,
    /// The settings app asks for a setting to be changed. Only it is listened to.
    Set { key: u8, value: u32 },
    /// The app has a field that is being written in, or no longer: while it has and its
    /// window is in front, it is told when the caret shows.
    Writing { on: bool },
    /// A piece of what the app shows, in words, asked for with [`ToApp::Describe`].
    /// The first `len` bytes of `data` count; `last` ends the answer.
    Described {
        last: bool,
        len: u8,
        data: [u8; PIECE],
    },
    /// The screen reader asks for what is on the screen. It is answered with
    /// [`ToApp::Report`]; from any other program it is not heard.
    Read,
    /// A piece of a text the settings app hands over: a name or a password, by
    /// [`field`]. Laid out as [`FromApp::Described`]. Only that app is heard.
    Said {
        field: u8,
        last: bool,
        len: u8,
        data: [u8; PIECE],
    },
}

/// Which text [`FromApp::Said`] is a piece of.
pub mod field {
    pub const NAME: u8 = 0;
    pub const PASSWORD: u8 = 1;
    /// An e-mail address, and a code mailed to it.
    pub const EMAIL: u8 = 2;
    pub const CODE: u8 = 3;
    /// The password there is, when a new one is to take its place.
    pub const OLD: u8 = 4;
    /// A Wi-Fi network to join, and its password.
    pub const NETWORK: u8 = 5;
    pub const NETWORK_PASSWORD: u8 = 6;
    pub(crate) const LAST: u8 = NETWORK_PASSWORD;
}
/// The longest name or password that is taken, in bytes.
pub const MOST_SAID: usize = 512;

/// The messages that carry `text` for `field`; one empty last one when there is nothing.
pub fn said(field: u8, text: &[u8]) -> impl Iterator<Item = FromApp> {
    described(text).filter_map(move |piece| match piece {
        FromApp::Described { last, len, data } => Some(FromApp::Said {
            field,
            last,
            len,
            data,
        }),
        _ => None,
    })
}

/// A name or a password on its way in. It may be a secret: what is held is written over
/// with zeros as soon as it is given up, and the room for it never moves.
pub struct Typed {
    bytes: [u8; MOST_SAID],
    len: usize,
    too_long: bool,
}

impl Default for Typed {
    fn default() -> Self {
        Typed {
            bytes: [0; MOST_SAID],
            len: 0,
            too_long: false,
        }
    }
}

impl Typed {
    /// Takes a piece in. With the last one, `use_it` is given the whole text, or nothing
    /// when it was too long or no text; what was held is then gone.
    pub fn take<R>(
        &mut self,
        last: bool,
        piece: &[u8],
        use_it: impl FnOnce(Option<&str>) -> R,
    ) -> Option<R> {
        match self.bytes.get_mut(self.len..self.len + piece.len()) {
            Some(room) if !self.too_long => {
                room.copy_from_slice(piece);
                self.len += piece.len();
            }
            _ => {
                self.too_long = true;
                self.wipe();
            }
        }
        if !last {
            return None;
        }
        let whole = (!self.too_long)
            .then(|| core::str::from_utf8(&self.bytes[..self.len]).ok())
            .flatten();
        let result = use_it(whole);
        self.too_long = false;
        self.wipe();
        Some(result)
    }

    fn wipe(&mut self) {
        // Black box, so that the writing is not thought to be for nothing and left out.
        self.bytes = [0; MOST_SAID];
        core::hint::black_box(&self.bytes);
        self.len = 0;
    }

    /// True when nothing of a text is held.
    pub fn is_empty(&self) -> bool {
        self.len == 0 && self.bytes.iter().all(|&b| b == 0)
    }
}

/// The room holds what may be a password: it is never printed.
impl core::fmt::Debug for Typed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Typed")
    }
}

/// Bytes of the answer one message carries.
pub const PIECE: usize = 13;
/// The longest answer that is put together; a longer one is dropped whole.
const MOST_DESCRIBED: usize = 16 * 1024;

/// The messages that carry `text`; one empty last one when there is nothing.
pub fn described(text: &[u8]) -> impl Iterator<Item = FromApp> {
    let pieces = text.len().div_ceil(PIECE).max(1);
    (0..pieces).map(move |i| {
        let from = (i * PIECE).min(text.len());
        let part = &text[from..(from + PIECE).min(text.len())];
        let mut data = [0; PIECE];
        data[..part.len()].copy_from_slice(part);
        FromApp::Described {
            last: i + 1 == pieces,
            len: part.len() as u8,
            data,
        }
    })
}

/// The messages that tell the settings app that the text `name` is `value` now. They are
/// laid out as a report, which that app is never sent.
pub fn text(name: &str, value: &str) -> alloc::vec::Vec<ToApp> {
    report(alloc::format!("{name}\n{value}").as_bytes()).collect()
}

/// The messages that carry the desktop's report to the screen reader.
pub fn report(text: &[u8]) -> impl Iterator<Item = ToApp> {
    described(text).filter_map(|piece| match piece {
        FromApp::Described { last, len, data } => Some(ToApp::Report { last, len, data }),
        _ => None,
    })
}

/// An answer on its way in. What an app sends is not trusted: it is bounded, and must
/// be text.
#[derive(Debug, Default)]
pub struct Told {
    bytes: alloc::vec::Vec<u8>,
    too_long: bool,
}

impl Told {
    /// Takes a piece in; gives the whole answer with its last one.
    pub fn take(&mut self, last: bool, piece: &[u8]) -> Option<alloc::string::String> {
        if self.bytes.len() + piece.len() > MOST_DESCRIBED {
            self.too_long = true;
            self.bytes.clear();
        }
        if !self.too_long {
            self.bytes.extend_from_slice(piece);
        }
        if !last {
            return None;
        }
        let whole = core::mem::take(&mut self.bytes);
        if core::mem::take(&mut self.too_long) {
            return None;
        }
        alloc::string::String::from_utf8(whole).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    Move = 0,
    Down = 1,
    Up = 2,
    Right = 3,
    Leave = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToApp {
    /// The inside of the window in screen pixels, `scale` of them to each of the app's.
    /// With the handle of the shared memory for pictures of that size, when it is new.
    Size {
        w: u16,
        h: u16,
        scale: u8,
        dark: bool,
        contrast: bool,
    },
    /// Where the pointer is, from the corner of the inside of the window.
    Pointer { kind: Pointer, x: i16, y: i16 },
    /// A key: its character, or one of the codes of [`key`]. Then what is held down.
    Key { code: u32, shift: bool, ctrl: bool },
    /// The caret is to be shown or hidden.
    Caret { on: bool },
    /// What it shows is wanted in words: it answers with [`FromApp::Described`].
    Describe,
    /// A piece of the desktop's report, for the screen reader, laid out as
    /// [`FromApp::Described`].
    Report {
        last: bool,
        len: u8,
        data: [u8; PIECE],
    },
    /// The last picture has been taken.
    Shown,
    /// The wheel, or two fingers, at a point of the window: how far down, in screen
    /// pixels.
    Wheel { x: i16, y: i16, dy: i16 },
    /// What one of the desktop's settings is now, told to the settings app.
    Setting { key: u8, value: u32 },
}

/// The settings the desktop and its settings app say to each other, each a number.
pub mod setting {
    /// What the app calls them, in the order of their keys.
    pub const NAMES: [&str; 38] = [
        "mørk",
        "animasjoner",
        "fliser",
        "varsler",
        "bakgrunn",
        "minne",
        "minne-totalt",
        "prosessorer",
        "side",
        "klokke",
        "ikoner",
        "tid12",
        "dato",
        "fart",
        "naturlig",
        "bruker",
        "bredde",
        "høyde",
        "oppetid",
        "peker",
        "pekerstørrelse",
        "skala",
        "tastatur",
        "kontrast",
        "wifi",
        "wifi-utgave",
        "wifi-radio",
        "volum",
        "lydkort",
        "lyd-oppstart",
        "lyd-varsel",
        "velkommen",
        "konto",
        "kontosvar",
        "epost",
        "epostsvar",
        "lagring",
        "wifi-på",
    ];
    pub const DARK: u8 = 0;
    pub const MOTION: u8 = 1;
    pub const TILING: u8 = 2;
    pub const NOTICES: u8 = 3;
    pub const WALLPAPER: u8 = 4;
    pub const MEMORY: u8 = 5;
    pub const MEMORY_TOTAL: u8 = 6;
    pub const PROCESSORS: u8 = 7;
    pub const PAGE: u8 = 8;
    /// The big clock, the icons on the desktop and the date in the top bar: shown or not.
    pub const CLOCK: u8 = 9;
    pub const ICONS: u8 = 10;
    pub const HOUR12: u8 = 11;
    pub const DATE: u8 = 12;
    /// How fast the pointer goes: 0 slow, 1 ordinary, 2 fast.
    pub const SPEED: u8 = 13;
    /// The wheel moves what is read, not the view over it.
    pub const NATURAL: u8 = 14;
    /// The user's picture: 0 none, else its number from 1.
    pub const USER: u8 = 15;
    pub const WIDTH: u8 = 16;
    pub const HEIGHT: u8 = 17;
    /// Minutes since the machine started.
    pub const UPTIME: u8 = 18;
    /// Which arrow: 0 the ordinary one, 1 the ZELQA one.
    pub const ARROW: u8 = 19;
    /// How large the pointer is: 0 ordinary, 1 large, 2 largest.
    pub const ARROW_SIZE: u8 = 20;
    /// How large everything is drawn: 0 as the screen suggests, 1 or 2 times.
    pub const SCALE: u8 = 21;
    /// The keyboard: 0 Norwegian, 1 Swedish, 2 Danish, 3 US, 4 UK.
    pub const LAYOUT: u8 = 22;
    /// High contrast, on or off.
    pub const CONTRAST: u8 = 23;
    /// The Wi-Fi card: how far it came (0 none), its revision and its radio.
    pub const WIFI: u8 = 24;
    pub const WIFI_REVISION: u8 = 25;
    pub const WIFI_RADIO: u8 = 26;
    /// How loud the desktop's sounds are, 0 to 3.
    pub const VOLUME: u8 = 27;
    /// Whether the machine has a sound card ZELQA can use. Only the machine says so.
    pub const SOUND_CARD: u8 = 28;
    /// Whether the desktop is heard when it starts, and when it says something.
    pub const START_SOUND: u8 = 29;
    pub const NOTICE_SOUND: u8 = 30;
    /// Which step of the welcome is shown, 1 to 10, or 11 for the sign-in screen; 0 when there is none.
    pub const WELCOME: u8 = 31;
    /// Whether there is a user, and what came of the last thing asked about one. Only
    /// the machine says so.
    pub const ACCOUNT: u8 = 32;
    pub const ACCOUNT_ANSWER: u8 = 33;
    /// Whether an e-mail address is confirmed (1), or whether a new password may be
    /// set without the old one (2 added to it), and what came of the last thing asked
    /// about the address. Only the machine says so.
    pub const MAIL: u8 = 34;
    pub const MAIL_ANSWER: u8 = 35;
    /// Whether what is made is kept when the machine is turned off: there is a data
    /// disk. Only the machine says so.
    pub const STORAGE: u8 = 36;
    /// Whether ZELQA listens for Wi-Fi networks.
    pub const WIFI_ON: u8 = 37;
    /// Asked for only: a code to the address handed over, the code of that mail handed
    /// back, and a new password in place of the old.
    pub const SEND_CODE: u8 = 205;
    pub const SEND_CODE_NAME: &str = "send epostkode";
    pub const CONFIRM_MAIL: u8 = 206;
    pub const CONFIRM_MAIL_NAME: &str = "bekreft epost";
    pub const NEW_PASSWORD: u8 = 207;
    pub const NEW_PASSWORD_NAME: &str = "nytt passord";
    /// Asked for only: join the network handed over, or leave the one joined.
    pub const JOIN: u8 = 208;
    pub const JOIN_NAME: &str = "koble til nett";
    pub const LEAVE: u8 = 209;
    pub const LEAVE_NAME: &str = "koble fra nett";
    /// Asked for only: make the user from the name and password handed over. See
    /// [`crate::field`].
    pub const MAKE_USER: u8 = 203;
    pub const MAKE_USER_NAME: &str = "lag konto";
    /// Asks for one of the sounds to be heard, by its number.
    pub const PLAY: u8 = 202;
    pub const PLAY_NAME: &str = "spill";
    /// Asked for only: one of the desktop's own panels, 1 backup, 2 access, 3 history,
    /// 4 session.
    pub const OPEN: u8 = 200;
    pub const OPEN_NAME: &str = "åpne";
    /// Asked for only, by the system app: end the hosted app with this number.
    pub const END: u8 = 201;
    pub const END_NAME: &str = "avslutt";

    pub fn key(name: &str) -> Option<u8> {
        if name == OPEN_NAME {
            return Some(OPEN);
        }
        if name == END_NAME {
            return Some(END);
        }
        if name == PLAY_NAME {
            return Some(PLAY);
        }
        if name == MAKE_USER_NAME {
            return Some(MAKE_USER);
        }
        if name == SEND_CODE_NAME {
            return Some(SEND_CODE);
        }
        if name == CONFIRM_MAIL_NAME {
            return Some(CONFIRM_MAIL);
        }
        if name == JOIN_NAME {
            return Some(JOIN);
        }
        if name == LEAVE_NAME {
            return Some(LEAVE);
        }
        if name == NEW_PASSWORD_NAME {
            return Some(NEW_PASSWORD);
        }
        NAMES.iter().position(|&n| n == name).map(|i| i as u8)
    }
}

/// Codes for keys that write nothing. Above the last character there is.
pub mod key {
    pub const ENTER: u32 = 0x11_0000;
    pub const TAB: u32 = 0x11_0001;
    pub const ESCAPE: u32 = 0x11_0002;
    pub const BACKSPACE: u32 = 0x11_0003;
    pub const DELETE: u32 = 0x11_0004;
    pub const LEFT: u32 = 0x11_0005;
    pub const RIGHT: u32 = 0x11_0006;
    pub const UP: u32 = 0x11_0007;
    pub const DOWN: u32 = 0x11_0008;
    pub const HOME: u32 = 0x11_0009;
    pub const END: u32 = 0x11_000a;
    pub const PAGE_UP: u32 = 0x11_000b;
    pub const PAGE_DOWN: u32 = 0x11_000c;
}

const TAG_HELLO: u8 = 1;
const TAG_FRAME: u8 = 3;
const TAG_SET: u8 = 4;
const TAG_WRITING: u8 = 5;
const TAG_DESCRIBED: u8 = 6;
const TAG_READ: u8 = 7;
const TAG_SAID: u8 = 8;
const TAG_SETTING: u8 = 22;
const TAG_SIZE: u8 = 16;
const TAG_POINTER: u8 = 17;
const TAG_KEY: u8 = 18;
const TAG_CARET: u8 = 19;
const TAG_SHOWN: u8 = 20;
const TAG_WHEEL: u8 = 21;
const TAG_DESCRIBE: u8 = 23;
const TAG_REPORT: u8 = 24;

/// A message ready to send.
#[derive(Debug, Clone, Copy)]
pub struct Bytes {
    data: [u8; MAX],
    len: usize,
}

impl core::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data[..self.len]
    }
}

fn bytes(parts: &[&[u8]]) -> Bytes {
    let mut data = [0; MAX];
    let mut len = 0;
    for part in parts {
        data[len..len + part.len()].copy_from_slice(part);
        len += part.len();
    }
    Bytes { data, len }
}

fn two(m: &[u8], at: usize) -> Option<[u8; 2]> {
    m.get(at..at + 2)?.try_into().ok()
}

impl FromApp {
    pub fn encode(self) -> Bytes {
        match self {
            Self::Hello { width, height } => {
                bytes(&[&[TAG_HELLO], &width.to_le_bytes(), &height.to_le_bytes()])
            }
            Self::Frame => bytes(&[&[TAG_FRAME]]),
            Self::Set { key, value } => bytes(&[&[TAG_SET, key], &value.to_le_bytes()]),
            Self::Writing { on } => bytes(&[&[TAG_WRITING, u8::from(on)]]),
            Self::Described { last, len, data } => {
                bytes(&[&[TAG_DESCRIBED, u8::from(last), len], &data])
            }
            Self::Read => bytes(&[&[TAG_READ]]),
            Self::Said {
                field,
                last,
                len,
                data,
            } => bytes(&[&[TAG_SAID, field << 1 | u8::from(last), len], &data]),
        }
    }

    /// What an app said. It is not trusted: anything else is `None`.
    pub fn decode(m: &[u8]) -> Option<Self> {
        let pair = || {
            Some((
                u16::from_le_bytes(two(m, 1)?),
                u16::from_le_bytes(two(m, 3)?),
            ))
        };
        match (*m.first()?, m.len()) {
            (TAG_HELLO, 5) => pair().map(|(width, height)| Self::Hello { width, height }),
            (TAG_FRAME, 1) => Some(Self::Frame),
            (TAG_WRITING, 2) if m[1] <= 1 => Some(Self::Writing { on: m[1] == 1 }),
            (TAG_READ, 1) => Some(Self::Read),
            (TAG_DESCRIBED, MAX) if m[1] <= 1 && usize::from(m[2]) <= PIECE => {
                Some(Self::Described {
                    last: m[1] == 1,
                    len: m[2],
                    data: m[3..].try_into().ok()?,
                })
            }
            (TAG_SAID, MAX) if m[1] >> 1 <= field::LAST && usize::from(m[2]) <= PIECE => {
                Some(Self::Said {
                    field: m[1] >> 1,
                    last: m[1] & 1 == 1,
                    len: m[2],
                    data: m[3..].try_into().ok()?,
                })
            }
            (TAG_SET, 6) => Some(Self::Set {
                key: m[1],
                value: u32::from_le_bytes(m.get(2..6)?.try_into().ok()?),
            }),
            _ => None,
        }
    }
}

impl ToApp {
    pub fn encode(self) -> Bytes {
        match self {
            Self::Size {
                w,
                h,
                scale,
                dark,
                contrast,
            } => bytes(&[
                &[TAG_SIZE],
                &w.to_le_bytes(),
                &h.to_le_bytes(),
                &[scale, u8::from(dark) | u8::from(contrast) << 1],
            ]),
            Self::Pointer { kind, x, y } => bytes(&[
                &[TAG_POINTER, kind as u8],
                &x.to_le_bytes(),
                &y.to_le_bytes(),
            ]),
            Self::Key { code, shift, ctrl } => bytes(&[
                &[TAG_KEY],
                &code.to_le_bytes(),
                &[u8::from(shift), u8::from(ctrl)],
            ]),
            Self::Caret { on } => bytes(&[&[TAG_CARET, u8::from(on)]]),
            Self::Describe => bytes(&[&[TAG_DESCRIBE]]),
            Self::Report { last, len, data } => bytes(&[&[TAG_REPORT, u8::from(last), len], &data]),
            Self::Shown => bytes(&[&[TAG_SHOWN]]),
            Self::Setting { key, value } => bytes(&[&[TAG_SETTING, key], &value.to_le_bytes()]),
            Self::Wheel { x, y, dy } => bytes(&[
                &[TAG_WHEEL],
                &x.to_le_bytes(),
                &y.to_le_bytes(),
                &dy.to_le_bytes(),
            ]),
        }
    }

    pub fn decode(m: &[u8]) -> Option<Self> {
        match (*m.first()?, m.len()) {
            (TAG_SIZE, 7) => Some(Self::Size {
                w: u16::from_le_bytes(two(m, 1)?),
                h: u16::from_le_bytes(two(m, 3)?),
                scale: m[5],
                dark: m[6] & 1 != 0,
                contrast: m[6] & 2 != 0,
            }),
            (TAG_POINTER, 6) => Some(Self::Pointer {
                kind: match m[1] {
                    0 => Pointer::Move,
                    1 => Pointer::Down,
                    2 => Pointer::Up,
                    3 => Pointer::Right,
                    4 => Pointer::Leave,
                    _ => return None,
                },
                x: i16::from_le_bytes(two(m, 2)?),
                y: i16::from_le_bytes(two(m, 4)?),
            }),
            (TAG_KEY, 7) => Some(Self::Key {
                code: u32::from_le_bytes(m.get(1..5)?.try_into().ok()?),
                shift: m[5] != 0,
                ctrl: m[6] != 0,
            }),
            (TAG_CARET, 2) => Some(Self::Caret { on: m[1] != 0 }),
            (TAG_DESCRIBE, 1) => Some(Self::Describe),
            (TAG_REPORT, MAX) if m[1] <= 1 && usize::from(m[2]) <= PIECE => Some(Self::Report {
                last: m[1] == 1,
                len: m[2],
                data: m[3..].try_into().ok()?,
            }),
            (TAG_SHOWN, 1) => Some(Self::Shown),
            (TAG_SETTING, 6) => Some(Self::Setting {
                key: m[1],
                value: u32::from_le_bytes(m.get(2..6)?.try_into().ok()?),
            }),
            (TAG_WHEEL, 7) => Some(Self::Wheel {
                x: i16::from_le_bytes(two(m, 1)?),
                y: i16::from_le_bytes(two(m, 3)?),
                dy: i16::from_le_bytes(two(m, 5)?),
            }),
            _ => None,
        }
    }
}

/// The most messages kept for an app before pointer movements and turns of the wheel
/// are let go, and the most keys kept at all.
const MAX_WAITING: usize = 64;
const MAX_KEYS_WAITING: usize = 1024;

/// Keeps the queue of what an app has not taken yet from growing without end. Where the
/// pointer was is let go first. A key is what somebody wrote, or pasted: it goes only
/// when the app has clearly stopped listening. The size, with its memory, and the word
/// that a picture was taken always arrive.
pub fn trim<T>(queue: &mut VecDeque<(ToApp, T)>) {
    while queue.len() > MAX_WAITING {
        let at = queue
            .iter()
            .position(|m| matches!(m.0, ToApp::Pointer { .. } | ToApp::Wheel { .. }));
        let at = at.or_else(|| {
            let keys = queue.len() > MAX_KEYS_WAITING;
            let at = queue.iter().position(|m| matches!(m.0, ToApp::Key { .. }));
            at.filter(|_| keys)
        });
        let Some(at) = at else {
            break;
        };
        queue.remove(at);
    }
}

/// Where `len` bytes can lie from `from` up to `end` without touching any of `used`
/// (start and length of each): the lowest place there is.
pub fn place(used: &[(u64, u64)], len: u64, (from, end): (u64, u64)) -> Option<u64> {
    let mut at = from;
    loop {
        let stop = at.checked_add(len)?;
        if stop > end {
            return None;
        }
        // Past the first range in the way, and look again.
        let in_the_way = used
            .iter()
            .filter(|(start, len)| *start < stop && start + len > at)
            .map(|(start, len)| start + len)
            .max();
        match in_the_way {
            Some(after) => at = after,
            None => return Some(at),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_placed_in_the_first_gap_that_holds_them() {
        let room = (100, 200);
        assert_eq!(place(&[], 100, room), Some(100));
        assert_eq!(place(&[], 101, room), None);
        let used = [(150, 10), (100, 20)];
        assert_eq!(place(&used, 30, room), Some(120));
        assert_eq!(place(&used, 31, room), Some(160));
        assert_eq!(place(&used, 41, room), None);
        // Never over another, whatever the order they stand in.
        for len in 1..=40 {
            if let Some(at) = place(&used, len, room) {
                assert!(
                    used.iter().all(|u| at + len <= u.0 || at >= u.0 + u.1),
                    "{len}"
                );
            }
        }
    }

    #[test]
    fn a_description_comes_over_in_pieces_and_is_bounded() {
        for text in [
            "",
            "kort",
            "knapp\tBlåbær og fløte\t\nbryter\tHøy kontrast\tav\n",
        ] {
            let mut told = Told::default();
            let mut whole = None;
            for message in described(text.as_bytes()) {
                assert!(whole.is_none(), "nothing after the last");
                let back = FromApp::decode(&message.encode()).expect("its own message");
                assert_eq!(back, message);
                let FromApp::Described { last, len, data } = back else {
                    panic!("not a piece");
                };
                whole = told.take(last, &data[..usize::from(len)]);
            }
            assert_eq!(whole.as_deref(), Some(text));
        }
        // More than is put together is dropped, and the next answer is heard.
        let mut told = Told::default();
        for _ in 0..2000 {
            assert_eq!(told.take(false, &[b'a'; PIECE]), None);
        }
        assert_eq!(told.take(true, b"a"), None);
        assert_eq!(told.take(true, b"neste").as_deref(), Some("neste"));
        assert_eq!(told.take(true, &[0xff, 0xfe]), None);
        // The report goes the other way in the same pieces.
        let text = "element app=calculator role=knapp name=\"÷\" state=\"\"\n".repeat(3);
        let mut told = Told::default();
        let mut whole = None;
        for message in report(text.as_bytes()) {
            let Some(ToApp::Report { last, len, data }) = ToApp::decode(&message.encode()) else {
                panic!("not a piece of a report");
            };
            whole = told.take(last, &data[..usize::from(len)]);
        }
        assert_eq!(whole, Some(text));
        for message in super::text("epostadresse", "ola@x.no") {
            let ToApp::Report { last, len, data } = message else {
                panic!("not a piece of a text");
            };
            whole = told.take(last, &data[..usize::from(len)]);
        }
        assert_eq!(whole.as_deref(), Some("epostadresse\nola@x.no"));
        assert_eq!(
            FromApp::decode(&FromApp::Read.encode()),
            Some(FromApp::Read)
        );
        // A length past the piece is no message.
        let mut bad = FromApp::Described {
            last: true,
            len: 1,
            data: [0; PIECE],
        }
        .encode()
        .to_vec();
        bad[2] = 14;
        assert_eq!(FromApp::decode(&bad), None);
    }

    #[test]
    fn a_long_paste_keeps_its_start() {
        let mut queue: VecDeque<(ToApp, ())> = VecDeque::new();
        queue.push_back((
            ToApp::Pointer {
                kind: Pointer::Move,
                x: 1,
                y: 1,
            },
            (),
        ));
        for code in 0..512 {
            let key = ToApp::Key {
                code,
                shift: false,
                ctrl: false,
            };
            queue.push_back((key, ()));
            trim(&mut queue);
        }
        assert_eq!(queue.len(), 512);
        assert!(matches!(queue[0].0, ToApp::Key { code: 0, .. }));
        for code in 512..2000 {
            let key = ToApp::Key {
                code,
                shift: false,
                ctrl: false,
            };
            queue.push_back((key, ()));
            trim(&mut queue);
        }
        queue.push_back((ToApp::Shown, ()));
        trim(&mut queue);
        assert_eq!(queue.len(), 1024);
        assert_eq!(queue.back().map(|m| m.0), Some(ToApp::Shown));
    }

    #[test]
    fn everything_comes_back_as_it_was_sent() {
        for m in [
            FromApp::Hello {
                width: 300,
                height: 411,
            },
            FromApp::Frame,
            FromApp::Writing { on: true },
            FromApp::Writing { on: false },
            FromApp::Set {
                key: setting::OPEN,
                value: 4,
            },
        ] {
            assert_eq!(FromApp::decode(&m.encode()), Some(m));
        }
        assert_eq!(setting::key("åpne"), Some(setting::OPEN));
        assert_eq!(setting::key("bakgrunn"), Some(setting::WALLPAPER));
        assert_eq!(setting::key("ukjent"), None);
        for m in [
            ToApp::Setting {
                key: setting::MEMORY,
                value: 70_000,
            },
            ToApp::Size {
                w: 600,
                h: 880,
                scale: 2,
                dark: true,
                contrast: false,
            },
            ToApp::Size {
                w: 600,
                h: 880,
                scale: 1,
                dark: false,
                contrast: true,
            },
            ToApp::Pointer {
                kind: Pointer::Right,
                x: -3,
                y: 900,
            },
            ToApp::Key {
                code: key::PAGE_DOWN,
                shift: true,
                ctrl: false,
            },
            ToApp::Key {
                code: 'æ' as u32,
                shift: false,
                ctrl: true,
            },
            ToApp::Caret { on: true },
            ToApp::Shown,
            ToApp::Wheel {
                x: -3,
                y: 700,
                dy: -96,
            },
        ] {
            assert_eq!(ToApp::decode(&m.encode()), Some(m));
        }
    }

    #[test]
    fn what_is_not_a_message_is_nothing() {
        let mut seed = 3u32;
        for len in 0..=32 {
            for tag in 0..=40u8 {
                let mut m = [0u8; 32];
                for b in &mut m {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                    *b = (seed >> 16) as u8;
                }
                m[0] = tag;
                let _ = ToApp::decode(&m[..len]);
                if let Some(said) = FromApp::decode(&m[..len]) {
                    assert_eq!(&*said.encode(), &m[..len]);
                }
            }
        }
        assert_eq!(FromApp::decode(&[]), None);
        assert_eq!(FromApp::decode(&[TAG_FRAME, 0]), None);
    }

    #[test]
    fn a_name_and_a_password_come_over_in_pieces_and_are_not_left_behind() {
        let long = "blåbær og ÆØÅ, over flere biter";
        for (which, text) in [
            (field::NAME, long),
            (field::PASSWORD, ""),
            (field::PASSWORD, "hemmelig"),
        ] {
            let mut typed = Typed::default();
            let mut got = None;
            for m in said(which, text.as_bytes()) {
                let Some(FromApp::Said {
                    field,
                    last,
                    len,
                    data,
                }) = FromApp::decode(&m.encode())
                else {
                    panic!("not a piece of a text");
                };
                assert_eq!(field, which);
                got = typed.take(last, &data[..usize::from(len)], |whole| {
                    whole.map(alloc::string::String::from)
                });
            }
            assert_eq!(got, Some(Some(text.into())));
            assert!(typed.is_empty(), "something of the text is still held");
        }
        // Too long, or no text, is refused whole, and the next one is taken as usual.
        let mut typed = Typed::default();
        for _ in 0..MOST_SAID / PIECE + 1 {
            assert_eq!(typed.take(false, &[b'a'; PIECE], |_| ()), None);
        }
        assert_eq!(typed.take(true, b"a", |whole| whole.is_none()), Some(true));
        assert_eq!(
            typed.take(true, &[0xff], |whole| whole.is_none()),
            Some(true)
        );
        assert_eq!(
            typed.take(true, b"ja", |whole| whole == Some("ja")),
            Some(true)
        );
        assert!(typed.is_empty());
        // A field there is none of, or more bytes than a piece has, is no message.
        let mut m = [0u8; 16];
        m[0] = TAG_SAID;
        m[1] = (field::LAST + 1) << 1;
        assert_eq!(FromApp::decode(&m), None);
        m[1] = 1;
        m[2] = PIECE as u8 + 1;
        assert_eq!(FromApp::decode(&m), None);
    }
}
