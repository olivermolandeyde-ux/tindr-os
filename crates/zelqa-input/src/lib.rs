// SPDX-License-Identifier: Apache-2.0
//! Keyboard translation for ZELQA: evdev key codes to text and control keys.
//!
//! The virtio-input driver receives Linux `input-event-codes` key codes. This
//! crate turns them into [`KeyOut`] values with a layout table; the Norwegian
//! bokmål layout puts æ, ø and å on the keys where they sit on a Norwegian
//! keyboard, handles Shift, Caps Lock (including æ, ø and å) and AltGr, and
//! keeps left/right modifiers separate so releasing one Shift does not clear
//! the other. No allocation and no `unsafe` code.

#![no_std]

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

/// Linux evdev key codes used by the layout table and the virtio-input driver.
pub mod evdev {
    pub const KEY_ESC: u16 = 1;
    pub const KEY_1: u16 = 2;
    pub const KEY_2: u16 = 3;
    pub const KEY_3: u16 = 4;
    pub const KEY_4: u16 = 5;
    pub const KEY_5: u16 = 6;
    pub const KEY_6: u16 = 7;
    pub const KEY_7: u16 = 8;
    pub const KEY_8: u16 = 9;
    pub const KEY_9: u16 = 10;
    pub const KEY_0: u16 = 11;
    pub const KEY_MINUS: u16 = 12;
    pub const KEY_EQUAL: u16 = 13;
    pub const KEY_BACKSPACE: u16 = 14;
    pub const KEY_TAB: u16 = 15;
    pub const KEY_Q: u16 = 16;
    pub const KEY_W: u16 = 17;
    pub const KEY_E: u16 = 18;
    pub const KEY_R: u16 = 19;
    pub const KEY_T: u16 = 20;
    pub const KEY_Y: u16 = 21;
    pub const KEY_U: u16 = 22;
    pub const KEY_I: u16 = 23;
    pub const KEY_O: u16 = 24;
    pub const KEY_P: u16 = 25;
    pub const KEY_LEFTBRACE: u16 = 26;
    pub const KEY_RIGHTBRACE: u16 = 27;
    pub const KEY_ENTER: u16 = 28;
    pub const KEY_LEFTCTRL: u16 = 29;
    pub const KEY_A: u16 = 30;
    pub const KEY_S: u16 = 31;
    pub const KEY_D: u16 = 32;
    pub const KEY_F: u16 = 33;
    pub const KEY_G: u16 = 34;
    pub const KEY_H: u16 = 35;
    pub const KEY_J: u16 = 36;
    pub const KEY_K: u16 = 37;
    pub const KEY_L: u16 = 38;
    pub const KEY_SEMICOLON: u16 = 39;
    pub const KEY_APOSTROPHE: u16 = 40;
    pub const KEY_GRAVE: u16 = 41;
    pub const KEY_LEFTSHIFT: u16 = 42;
    pub const KEY_BACKSLASH: u16 = 43;
    pub const KEY_Z: u16 = 44;
    pub const KEY_X: u16 = 45;
    pub const KEY_C: u16 = 46;
    pub const KEY_V: u16 = 47;
    pub const KEY_B: u16 = 48;
    pub const KEY_N: u16 = 49;
    pub const KEY_M: u16 = 50;
    pub const KEY_COMMA: u16 = 51;
    pub const KEY_DOT: u16 = 52;
    pub const KEY_SLASH: u16 = 53;
    pub const KEY_RIGHTSHIFT: u16 = 54;
    pub const KEY_KPASTERISK: u16 = 55;
    pub const KEY_LEFTALT: u16 = 56;
    pub const KEY_SPACE: u16 = 57;
    pub const KEY_CAPSLOCK: u16 = 58;
    pub const KEY_F1: u16 = 59;
    pub const KEY_F10: u16 = 68;
    pub const KEY_F11: u16 = 87;
    pub const KEY_F12: u16 = 88;
    pub const KEY_KP7: u16 = 71;
    pub const KEY_KP8: u16 = 72;
    pub const KEY_KP9: u16 = 73;
    pub const KEY_KPMINUS: u16 = 74;
    pub const KEY_KP4: u16 = 75;
    pub const KEY_KP5: u16 = 76;
    pub const KEY_KP6: u16 = 77;
    pub const KEY_KPPLUS: u16 = 78;
    pub const KEY_KP1: u16 = 79;
    pub const KEY_KP2: u16 = 80;
    pub const KEY_KP3: u16 = 81;
    pub const KEY_KP0: u16 = 82;
    pub const KEY_KPDOT: u16 = 83;
    pub const KEY_102ND: u16 = 86;
    pub const KEY_KPENTER: u16 = 96;
    pub const KEY_RIGHTCTRL: u16 = 97;
    pub const KEY_KPSLASH: u16 = 98;
    pub const KEY_RIGHTALT: u16 = 100;
    pub const KEY_HOME: u16 = 102;
    pub const KEY_UP: u16 = 103;
    pub const KEY_PAGEUP: u16 = 104;
    pub const KEY_LEFT: u16 = 105;
    pub const KEY_RIGHT: u16 = 106;
    pub const KEY_END: u16 = 107;
    pub const KEY_DOWN: u16 = 108;
    pub const KEY_PAGEDOWN: u16 = 109;
    pub const KEY_INSERT: u16 = 110;
    pub const KEY_DELETE: u16 = 111;
    pub const KEY_LEFTMETA: u16 = 125;
    pub const KEY_RIGHTMETA: u16 = 126;
}

/// USB HID boot-protocol keyboard usages (HID Usage Page 0x07) mapped to
/// ZELQA's evdev key codes, so USB keyboards share the layout state machine.
pub mod hid {
    use super::evdev::*;

    /// Translates one HID keyboard usage (modifier usages 0xE0..=0xE7 or
    /// keyboard/keypad usages) to an evdev key code. Unknown usages return `None`.
    pub fn evdev_key(usage: u8) -> Option<u16> {
        Some(match usage {
            0x04 => KEY_A,
            0x05 => KEY_B,
            0x06 => KEY_C,
            0x07 => KEY_D,
            0x08 => KEY_E,
            0x09 => KEY_F,
            0x0A => KEY_G,
            0x0B => KEY_H,
            0x0C => KEY_I,
            0x0D => KEY_J,
            0x0E => KEY_K,
            0x0F => KEY_L,
            0x10 => KEY_M,
            0x11 => KEY_N,
            0x12 => KEY_O,
            0x13 => KEY_P,
            0x14 => KEY_Q,
            0x15 => KEY_R,
            0x16 => KEY_S,
            0x17 => KEY_T,
            0x18 => KEY_U,
            0x19 => KEY_V,
            0x1A => KEY_W,
            0x1B => KEY_X,
            0x1C => KEY_Y,
            0x1D => KEY_Z,
            0x1E => KEY_1,
            0x1F => KEY_2,
            0x20 => KEY_3,
            0x21 => KEY_4,
            0x22 => KEY_5,
            0x23 => KEY_6,
            0x24 => KEY_7,
            0x25 => KEY_8,
            0x26 => KEY_9,
            0x27 => KEY_0,
            0x28 => KEY_ENTER,
            0x29 => KEY_ESC,
            0x2A => KEY_BACKSPACE,
            0x2B => KEY_TAB,
            0x2C => KEY_SPACE,
            0x2D => KEY_MINUS,
            0x2E => KEY_EQUAL,
            0x2F => KEY_LEFTBRACE,
            0x30 => KEY_RIGHTBRACE,
            0x31 => KEY_BACKSLASH,
            0x33 => KEY_SEMICOLON,
            0x34 => KEY_APOSTROPHE,
            0x35 => KEY_GRAVE,
            0x36 => KEY_COMMA,
            0x37 => KEY_DOT,
            0x38 => KEY_SLASH,
            0x39 => KEY_CAPSLOCK,
            0x3A => KEY_F1,
            0x3B => KEY_F1 + 1,
            0x3C => KEY_F1 + 2,
            0x3D => KEY_F1 + 3,
            0x3E => KEY_F1 + 4,
            0x3F => KEY_F1 + 5,
            0x40 => KEY_F1 + 6,
            0x41 => KEY_F1 + 7,
            0x42 => KEY_F1 + 8,
            0x43 => KEY_F1 + 9,
            0x44 => KEY_F11,
            0x45 => KEY_F12,
            0x49 => KEY_INSERT,
            0x4A => KEY_HOME,
            0x4B => KEY_PAGEUP,
            0x4C => KEY_DELETE,
            0x4D => KEY_END,
            0x4E => KEY_PAGEDOWN,
            0x4F => KEY_RIGHT,
            0x50 => KEY_LEFT,
            0x51 => KEY_DOWN,
            0x52 => KEY_UP,
            0xE0 => KEY_LEFTCTRL,
            0xE1 => KEY_LEFTSHIFT,
            0xE2 => KEY_LEFTALT,
            0xE3 => KEY_LEFTMETA,
            0xE4 => KEY_RIGHTCTRL,
            0xE5 => KEY_RIGHTSHIFT,
            0xE6 => KEY_RIGHTALT,
            0xE7 => KEY_RIGHTMETA,
            _ => return None,
        })
    }
}

/// The layouts ZELQA translates from evdev codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Norwegian bokmål (ISO): æ on the apostrophe key, ø on semicolon, å on
    /// the left-bracket key, plus AltGr symbols such as @, £, $ and braces.
    Norwegian,
    /// Swedish (ISO): ö and ä where Norwegian has ø and æ.
    Swedish,
    /// Danish (ISO): æ and ø the other way round from Norwegian.
    Danish,
    /// English as in the United States (ANSI).
    EnglishUs,
    /// English as in the United Kingdom (ISO).
    EnglishUk,
}

impl Layout {
    /// In the order the settings list them; a number that is none of them is Norwegian.
    pub fn from_number(number: u32) -> Self {
        match number {
            1 => Layout::Swedish,
            2 => Layout::Danish,
            3 => Layout::EnglishUs,
            4 => Layout::EnglishUk,
            _ => Layout::Norwegian,
        }
    }
}

/// What happened to a key, as reported by virtio-input's `value` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Release,
    Press,
    Repeat,
}

impl EventKind {
    /// `0` = release, `1` = press, `2` = repeat; other values are ignored.
    pub fn from_evdev(value: u32) -> Option<Self> {
        match value {
            0 => Some(EventKind::Release),
            1 => Some(EventKind::Press),
            2 => Some(EventKind::Repeat),
            _ => None,
        }
    }
}

/// Effective modifiers at the moment a key is handled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub caps_lock: bool,
    /// Right Alt (AltGr on a Norwegian keyboard).
    pub alt_gr: bool,
    pub ctrl: bool,
    /// Left Alt only; it is not AltGr.
    pub alt: bool,
}

/// The result of handling one key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOut {
    /// A printable character, including `' '` for the space bar and the
    /// Norwegian letters æ/ø/å.
    Char(char),
    Enter,
    Backspace,
    Tab,
    /// Shift+Tab.
    Backtab,
    /// Ctrl+Space, or the key with the logo.
    Find,
    Escape,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Right,
    Up,
    Down,
    /// Function key number 1..=12.
    Function(u8),
}

impl KeyOut {
    /// Whether holding the key does it again: writing and moving, not commands.
    pub fn repeats(self) -> bool {
        matches!(
            self,
            KeyOut::Char(_)
                | KeyOut::Backspace
                | KeyOut::Delete
                | KeyOut::Left
                | KeyOut::Right
                | KeyOut::Up
                | KeyOut::Down
                | KeyOut::PageUp
                | KeyOut::PageDown
        )
    }
}

/// Which key is held, and when it repeats next. Times are in nanoseconds from any start.
#[derive(Debug, Clone, Copy, Default)]
pub struct Held(Option<(u16, u64)>);

impl Held {
    /// How long a key is held before it repeats, and how often it does then.
    pub const DELAY: u64 = 450_000_000;
    pub const EVERY: u64 = 33_000_000;

    /// A key went down or up. The last one that went down is the one that repeats.
    pub fn key(&mut self, code: u16, down: bool, now: u64) {
        use evdev::*;
        let modifier = matches!(
            code,
            KEY_LEFTSHIFT
                | KEY_RIGHTSHIFT
                | KEY_LEFTCTRL
                | KEY_RIGHTCTRL
                | KEY_LEFTALT
                | KEY_RIGHTALT
                | KEY_LEFTMETA
                | KEY_RIGHTMETA
                | KEY_CAPSLOCK
        );
        if down && !modifier {
            self.0 = Some((code, now + Self::DELAY));
        } else if self.0.is_some_and(|(held, _)| held == code) {
            self.0 = None;
        }
    }

    /// The key to repeat now, if it is time. Time that was missed is not caught up.
    pub fn due(&mut self, now: u64) -> Option<u16> {
        let (code, at) = self.0?;
        if now < at {
            return None;
        }
        self.0 = Some((code, now + Self::EVERY));
        Some(code)
    }
}

/// Base/shifted characters and an optional AltGr character for a key code.
/// The table follows the Norwegian bokmål layout used on ISO keyboards.
fn key_chars(code: u16) -> Option<(char, char, Option<char>)> {
    use evdev::*;
    Some(match code {
        // Row above the letters: | 1 2 3 4 5 6 7 8 9 0 + \
        KEY_GRAVE => ('|', '§', None),
        KEY_1 => ('1', '!', None),
        KEY_2 => ('2', '"', Some('@')),
        KEY_3 => ('3', '#', Some('£')),
        KEY_4 => ('4', '¤', Some('$')),
        KEY_5 => ('5', '%', None),
        KEY_6 => ('6', '&', None),
        KEY_7 => ('7', '/', Some('{')),
        KEY_8 => ('8', '(', Some('[')),
        KEY_9 => ('9', ')', Some(']')),
        KEY_0 => ('0', '=', Some('}')),
        KEY_MINUS => ('+', '?', Some('\\')),
        KEY_EQUAL => ('\\', '`', Some('´')),
        // QWERTY row with å and the diaeresis/circumflex key.
        KEY_Q => ('q', 'Q', None),
        KEY_W => ('w', 'W', None),
        KEY_E => ('e', 'E', Some('€')),
        KEY_R => ('r', 'R', None),
        KEY_T => ('t', 'T', None),
        KEY_Y => ('y', 'Y', None),
        KEY_U => ('u', 'U', None),
        KEY_I => ('i', 'I', None),
        KEY_O => ('o', 'O', None),
        KEY_P => ('p', 'P', None),
        KEY_LEFTBRACE => ('å', 'Å', None),
        KEY_RIGHTBRACE => ('¨', '^', Some('~')),
        // Home row with ø and æ, and the apostrophe key right of æ.
        KEY_A => ('a', 'A', None),
        KEY_S => ('s', 'S', None),
        KEY_D => ('d', 'D', None),
        KEY_F => ('f', 'F', None),
        KEY_G => ('g', 'G', None),
        KEY_H => ('h', 'H', None),
        KEY_J => ('j', 'J', None),
        KEY_K => ('k', 'K', None),
        KEY_L => ('l', 'L', None),
        KEY_SEMICOLON => ('ø', 'Ø', None),
        KEY_APOSTROPHE => ('æ', 'Æ', None),
        KEY_BACKSLASH => ('\'', '*', None),
        // Bottom row with the ISO key left of Z.
        KEY_102ND => ('<', '>', Some('|')),
        KEY_Z => ('z', 'Z', None),
        KEY_X => ('x', 'X', None),
        KEY_C => ('c', 'C', None),
        KEY_V => ('v', 'V', None),
        KEY_B => ('b', 'B', None),
        KEY_N => ('n', 'N', None),
        KEY_M => ('m', 'M', None),
        KEY_COMMA => (',', ';', None),
        KEY_DOT => ('.', ':', None),
        KEY_SLASH => ('-', '_', None),
        KEY_SPACE => (' ', ' ', None),
        // Numeric keypad.
        KEY_KP0 => ('0', '0', None),
        KEY_KP1 => ('1', '1', None),
        KEY_KP2 => ('2', '2', None),
        KEY_KP3 => ('3', '3', None),
        KEY_KP4 => ('4', '4', None),
        KEY_KP5 => ('5', '5', None),
        KEY_KP6 => ('6', '6', None),
        KEY_KP7 => ('7', '7', None),
        KEY_KP8 => ('8', '8', None),
        KEY_KP9 => ('9', '9', None),
        KEY_KPDOT => ('.', '.', None),
        KEY_KPMINUS => ('-', '-', None),
        KEY_KPPLUS => ('+', '+', None),
        KEY_KPSLASH => ('/', '/', None),
        KEY_KPASTERISK => ('*', '*', None),
        _ => return None,
    })
}

/// The characters of the keys that differ from the Norwegian table.
fn differs(layout: Layout, code: u16) -> Option<(char, char, Option<char>)> {
    use evdev::*;
    Some(match layout {
        Layout::Norwegian => return None,
        Layout::Swedish => match code {
            KEY_GRAVE => ('§', '½', None),
            KEY_EQUAL => ('´', '`', None),
            KEY_SEMICOLON => ('ö', 'Ö', None),
            KEY_APOSTROPHE => ('ä', 'Ä', None),
            _ => return None,
        },
        Layout::Danish => match code {
            KEY_GRAVE => ('½', '§', None),
            KEY_EQUAL => ('´', '`', Some('|')),
            KEY_SEMICOLON => ('æ', 'Æ', None),
            KEY_APOSTROPHE => ('ø', 'Ø', None),
            KEY_102ND => ('<', '>', Some('\\')),
            _ => return None,
        },
        Layout::EnglishUs | Layout::EnglishUk => {
            let uk = layout == Layout::EnglishUk;
            match code {
                KEY_E if !uk => ('e', 'E', None),
                KEY_GRAVE if uk => ('`', '¬', Some('¦')),
                KEY_GRAVE => ('`', '~', None),
                KEY_1 => ('1', '!', None),
                KEY_2 if uk => ('2', '"', None),
                KEY_2 => ('2', '@', None),
                KEY_3 if uk => ('3', '£', None),
                KEY_3 => ('3', '#', None),
                KEY_4 => ('4', '$', uk.then_some('€')),
                KEY_5 => ('5', '%', None),
                KEY_6 => ('6', '^', None),
                KEY_7 => ('7', '&', None),
                KEY_8 => ('8', '*', None),
                KEY_9 => ('9', '(', None),
                KEY_0 => ('0', ')', None),
                KEY_MINUS => ('-', '_', None),
                KEY_EQUAL => ('=', '+', None),
                KEY_LEFTBRACE => ('[', '{', None),
                KEY_RIGHTBRACE => (']', '}', None),
                KEY_SEMICOLON => (';', ':', None),
                KEY_APOSTROPHE if uk => ('\'', '@', None),
                KEY_APOSTROPHE => ('\'', '"', None),
                KEY_BACKSLASH if uk => ('#', '~', None),
                KEY_BACKSLASH | KEY_102ND => ('\\', '|', None),
                KEY_COMMA => (',', '<', None),
                KEY_DOT => ('.', '>', None),
                KEY_SLASH => ('/', '?', None),
                _ => return None,
            }
        }
    })
}

/// Translates a printable key code with the given modifiers, without any
/// keyboard state. Returns `None` for control/modifier keys.
pub fn char_for(layout: Layout, code: u16, mods: Modifiers) -> Option<char> {
    let (base, shifted, altgr) = differs(layout, code).or_else(|| key_chars(code))?;
    if mods.alt_gr
        && let Some(c) = altgr
    {
        return Some(c);
    }
    if mods.caps_lock && base.is_alphabetic() {
        // Caps Lock reverses the Shift choice for letters, including æ, ø and å.
        Some(if mods.shift { base } else { shifted })
    } else {
        Some(if mods.shift { shifted } else { base })
    }
}

/// Stateful keyboard translator. Left and right modifiers are tracked
/// separately; Caps Lock toggles on press only; key repeat produces the same
/// output as the original press without toggling anything.
#[derive(Debug, Clone)]
pub struct Keyboard {
    layout: Layout,
    shift_l: bool,
    shift_r: bool,
    ctrl_l: bool,
    ctrl_r: bool,
    alt_l: bool,
    alt_r: bool,
    caps_lock: bool,
    /// An accent that waits for its letter.
    dead: Option<char>,
    /// A character typed after the one `handle` gave, by the same key.
    after: Option<char>,
}

impl Keyboard {
    pub fn new(layout: Layout) -> Self {
        Keyboard {
            layout,
            shift_l: false,
            shift_r: false,
            ctrl_l: false,
            ctrl_r: false,
            alt_l: false,
            alt_r: false,
            caps_lock: false,
            dead: None,
            after: None,
        }
    }

    /// Types as `layout` from the next key on; what is held stays held.
    pub fn set_layout(&mut self, layout: Layout) {
        if layout != self.layout {
            self.dead = None;
        }
        self.layout = layout;
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn modifiers(&self) -> Modifiers {
        Modifiers {
            shift: self.shift_l || self.shift_r,
            caps_lock: self.caps_lock,
            alt_gr: self.alt_r,
            ctrl: self.ctrl_l || self.ctrl_r,
            alt: self.alt_l,
        }
    }

    /// Handles one evdev key event. Returns `None` for releases, modifier
    /// changes and keys the layout does not use.
    pub fn handle(&mut self, code: u16, kind: EventKind) -> Option<KeyOut> {
        use evdev::*;
        match code {
            KEY_CAPSLOCK => {
                if kind == EventKind::Press {
                    self.caps_lock = !self.caps_lock;
                }
                return None;
            }
            KEY_LEFTSHIFT | KEY_RIGHTSHIFT | KEY_LEFTCTRL | KEY_RIGHTCTRL | KEY_LEFTALT
            | KEY_RIGHTALT | KEY_LEFTMETA | KEY_RIGHTMETA => {
                if kind == EventKind::Press && matches!(code, KEY_LEFTMETA | KEY_RIGHTMETA) {
                    return Some(KeyOut::Find);
                }
                if kind != EventKind::Repeat {
                    let down = kind == EventKind::Press;
                    match code {
                        KEY_LEFTSHIFT => self.shift_l = down,
                        KEY_RIGHTSHIFT => self.shift_r = down,
                        KEY_LEFTCTRL => self.ctrl_l = down,
                        KEY_RIGHTCTRL => self.ctrl_r = down,
                        KEY_LEFTALT => self.alt_l = down,
                        KEY_RIGHTALT => self.alt_r = down,
                        _ => {} // Meta keys are recorded only as "not a character".
                    }
                }
                return None;
            }
            _ => {}
        }
        if kind == EventKind::Release {
            return None;
        }
        // Rubbing out takes the waiting accent back; other keys that type nothing drop it.
        if self.dead.is_some() && code == KEY_BACKSPACE {
            self.dead = None;
            return None;
        }
        if matches!(code, KEY_ENTER | KEY_KPENTER | KEY_TAB | KEY_ESC)
            || (KEY_HOME..=KEY_DELETE).contains(&code)
        {
            self.dead = None;
        }
        match code {
            KEY_ENTER | KEY_KPENTER => return Some(KeyOut::Enter),
            KEY_BACKSPACE => return Some(KeyOut::Backspace),
            KEY_TAB if self.modifiers().shift => return Some(KeyOut::Backtab),
            KEY_TAB => return Some(KeyOut::Tab),
            KEY_SPACE if self.modifiers().ctrl => return Some(KeyOut::Find),
            KEY_ESC => return Some(KeyOut::Escape),
            KEY_DELETE => return Some(KeyOut::Delete),
            KEY_INSERT => return Some(KeyOut::Insert),
            KEY_HOME => return Some(KeyOut::Home),
            KEY_END => return Some(KeyOut::End),
            KEY_PAGEUP => return Some(KeyOut::PageUp),
            KEY_PAGEDOWN => return Some(KeyOut::PageDown),
            KEY_LEFT => return Some(KeyOut::Left),
            KEY_RIGHT => return Some(KeyOut::Right),
            KEY_UP => return Some(KeyOut::Up),
            KEY_DOWN => return Some(KeyOut::Down),
            KEY_F1..=KEY_F10 => return Some(KeyOut::Function((code - KEY_F1 + 1) as u8)),
            KEY_F11 => return Some(KeyOut::Function(11)),
            KEY_F12 => return Some(KeyOut::Function(12)),
            _ => {}
        }
        let c = char_for(self.layout, code, self.modifiers())?;
        self.accented(code, kind, c).map(KeyOut::Char)
    }

    /// The character that was typed by the same key as the last one `handle` gave: an
    /// accent no letter takes comes out before what followed it.
    pub fn take_after(&mut self) -> Option<char> {
        self.after.take()
    }

    /// Holds back an accent of the Nordic layouts until the key after it says what letter
    /// it is for.
    fn accented(&mut self, code: u16, kind: EventKind, c: char) -> Option<char> {
        let nordic = matches!(
            self.layout,
            Layout::Norwegian | Layout::Swedish | Layout::Danish
        );
        let dead = nordic
            && matches!(code, evdev::KEY_EQUAL | evdev::KEY_RIGHTBRACE)
            && matches!(c, '´' | '`' | '¨' | '^' | '~');
        if dead && kind == EventKind::Repeat {
            return None;
        }
        let Some(accent) = self.dead.take() else {
            if dead {
                self.dead = Some(c);
                return None;
            }
            return Some(c);
        };
        // The mark itself: asked for by the space bar, or by the same key again.
        if c == ' ' || c == accent {
            return Some(accent);
        }
        if let Some(both) = composed(accent, c) {
            return Some(both);
        }
        self.after = Some(c);
        Some(accent)
    }
}

/// The letter `c` with `accent` over it, when there is such a letter.
fn composed(accent: char, c: char) -> Option<char> {
    let (from, to) = match accent {
        '´' => ("aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"),
        '`' => ("aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
        '¨' => ("aeiouyAEIOUY", "äëïöüÿÄËÏÖÜŸ"),
        '^' => ("aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
        '~' => ("anoANO", "ãñõÃÑÕ"),
        _ => return None,
    };
    let at = from.chars().position(|f| f == c)?;
    to.chars().nth(at)
}

/// The keyboard and the pointer built into most PCs (PS/2, through an 8042 controller):
/// what their bytes mean. Keys come as scan code set 1, which the controller translates to.
pub mod ps2 {
    use super::EventKind;
    use super::evdev::*;

    /// Turns the keyboard's bytes into key codes, one byte at a time.
    #[derive(Debug, Clone)]
    pub struct Keys {
        /// The byte before was the prefix of the second set of keys.
        extended: bool,
        /// Bytes still to be passed over (the Pause key sends a long run).
        skip: u8,
        /// Which codes are held, to tell a repeat from a new press.
        down: [bool; 256],
    }

    impl Default for Keys {
        fn default() -> Self {
            Keys {
                extended: false,
                skip: 0,
                down: [false; 256],
            }
        }
    }

    impl Keys {
        pub fn push(&mut self, byte: u8) -> Option<(u16, EventKind)> {
            if self.skip > 0 {
                self.skip -= 1;
                return None;
            }
            match byte {
                0xe0 => {
                    self.extended = true;
                    return None;
                }
                0xe1 => {
                    self.skip = 2;
                    return None;
                }
                _ => {}
            }
            let extended = core::mem::take(&mut self.extended);
            let released = byte & 0x80 != 0;
            let code = match (extended, byte & 0x7f) {
                // The numbers of the main keys are those of set 1.
                (false, c @ (0x01..=0x53 | 0x56..=0x58)) => u16::from(c),
                (true, 0x1c) => KEY_KPENTER,
                (true, 0x1d) => KEY_RIGHTCTRL,
                (true, 0x35) => KEY_KPSLASH,
                (true, 0x38) => KEY_RIGHTALT,
                (true, 0x47) => KEY_HOME,
                (true, 0x48) => KEY_UP,
                (true, 0x49) => KEY_PAGEUP,
                (true, 0x4b) => KEY_LEFT,
                (true, 0x4d) => KEY_RIGHT,
                (true, 0x4f) => KEY_END,
                (true, 0x50) => KEY_DOWN,
                (true, 0x51) => KEY_PAGEDOWN,
                (true, 0x52) => KEY_INSERT,
                (true, 0x53) => KEY_DELETE,
                (true, 0x5b) => KEY_LEFTMETA,
                (true, 0x5c) => KEY_RIGHTMETA,
                // The made-up shifts around the arrows, and keys ZELQA has no use for.
                _ => return None,
            };
            let held = &mut self.down[usize::from(code)];
            let kind = match (released, *held) {
                (true, _) => EventKind::Release,
                (false, true) => EventKind::Repeat,
                (false, false) => EventKind::Press,
            };
            *held = !released;
            Some((code, kind))
        }
    }

    /// A movement of the pointer, as the display service takes it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Moved {
        pub dx: i16,
        pub dy: i16,
        /// Bit 0 the left button, 1 the right, 2 the middle one.
        pub buttons: u8,
        /// Notches of the wheel, away from the user positive.
        pub wheel: i8,
    }

    /// Puts the pointer's packets together: three bytes, or four when it has a wheel.
    #[derive(Debug, Clone)]
    pub struct Pointer {
        packet: [u8; 4],
        have: usize,
        len: usize,
    }

    impl Pointer {
        pub fn new(wheel: bool) -> Self {
            Pointer {
                packet: [0; 4],
                have: 0,
                len: if wheel { 4 } else { 3 },
            }
        }

        pub fn push(&mut self, byte: u8) -> Option<Moved> {
            // The first byte of a packet has bit 3 set: without it a byte has been lost,
            // and the next one that has it begins again.
            if self.have == 0 && byte & 0x08 == 0 {
                return None;
            }
            self.packet[self.have] = byte;
            self.have += 1;
            if self.have < self.len {
                return None;
            }
            self.have = 0;
            let [first, x, y, z] = self.packet;
            // A movement too large to be told is not a movement.
            let overflow = first & 0xc0 != 0;
            let far = |low: u8, sign: u8| {
                let value = i16::from(low) - if first & sign != 0 { 256 } else { 0 };
                if overflow { 0 } else { value }
            };
            let turned = match self.len {
                // Four bits, two's complement; the pointer counts the other way.
                4 => -(((z << 4) as i8) >> 4),
                _ => 0,
            };
            Some(Moved {
                dx: far(x, 0x10),
                // The pointer counts upwards, the screen downwards.
                dy: -far(y, 0x20),
                buttons: first & 0x07,
                wheel: turned,
            })
        }
    }
}

/// USB numbers an xHCI driver derives from a port's speed (xHCI 1.2, 4.3 and 6.2.3.6).
/// Speeds are PORTSC's: 1 full, 2 low, 3 high, 4 and up SuperSpeed.
pub mod usb {
    /// The endpoint context's interval, an exponent of 125 µs, for an interrupt
    /// endpoint whose descriptor says `b_interval`.
    pub fn interrupt_interval(speed: u8, b_interval: u8) -> u8 {
        let given = b_interval.max(1);
        if speed >= 3 {
            // Already an exponent, counted from 1.
            (given - 1).min(15)
        } else {
            // Milliseconds: 8 periods each, rounded down to a power of two.
            3 + given.ilog2() as u8
        }
    }

    /// A network card that follows the Communications Device Class, Ethernet model
    /// (CDC ECM 1.2), as found in one configuration of a device.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Ethernet {
        /// The value `SET_CONFIGURATION` takes for it.
        pub config: u8,
        pub control_interface: u8,
        /// The interface frames go through, and its setting that has the endpoints.
        pub data_interface: u8,
        pub data_setting: u8,
        /// The number of the string that writes out the card's address.
        pub address_string: u8,
        /// Bulk endpoint numbers (1 to 15) and their largest packets.
        pub in_endpoint: (u8, u16),
        pub out_endpoint: (u8, u16),
    }

    /// Looks for an Ethernet card in the bytes of a configuration descriptor, which
    /// come from the device and may be anything at all.
    pub fn ethernet(bytes: &[u8]) -> Option<Ethernet> {
        let mut config = 0;
        let mut control = None;
        let mut address_string = 0;
        let mut data_named = None;
        // The interface being read: number, setting, class, subclass.
        let mut at = (0u8, 0u8, 0u8, 0u8);
        // The endpoints of one setting of a data interface.
        let mut found: Option<(u8, u8)> = None;
        let (mut bulk_in, mut bulk_out) = (None, None);
        let mut data = None;
        let mut off = 0;
        while off + 2 <= bytes.len() {
            let len = usize::from(bytes[off]);
            if len < 2 || off + len > bytes.len() {
                return None;
            }
            let d = &bytes[off..off + len];
            off += len;
            match d[1] {
                2 if len >= 9 => config = d[5],
                4 if len >= 9 => {
                    at = (d[2], d[3], d[5], d[6]);
                    if at.2 == 2 && at.3 == 6 && control.is_none() {
                        control = Some(at.0);
                    }
                    (bulk_in, bulk_out) = (None, None);
                }
                // Functional descriptors of the control interface.
                0x24 if len >= 4 && at.2 == 2 && at.3 == 6 => match d[2] {
                    0x0f => address_string = d[3],
                    0x06 if len >= 5 => data_named = Some(d[4]),
                    _ => {}
                },
                5 if len >= 7 && at.2 == 0x0a && d[3] & 3 == 2 => {
                    let number = d[2] & 0x0f;
                    let packet = u16::from_le_bytes([d[4], d[5]]) & 0x07ff;
                    if number != 0 && packet != 0 && packet <= 1024 {
                        if d[2] & 0x80 != 0 {
                            bulk_in.get_or_insert((number, packet));
                        } else {
                            bulk_out.get_or_insert((number, packet));
                        }
                    }
                    if let (Some(i), Some(o)) = (bulk_in, bulk_out)
                        && found.is_none()
                    {
                        found = Some((at.0, at.1));
                        data = Some((i, o));
                    }
                }
                _ => {}
            }
        }
        let (data_interface, data_setting) = found?;
        let (in_endpoint, out_endpoint) = data?;
        if data_named.is_some_and(|named| named != data_interface) || config == 0 {
            return None;
        }
        Some(Ethernet {
            config,
            control_interface: control?,
            data_interface,
            data_setting,
            address_string,
            in_endpoint,
            out_endpoint,
        })
    }

    /// The card's address from its string descriptor: twelve hexadecimal digits in
    /// UTF-16 (CDC ECM 1.2, section 5.4).
    pub fn ethernet_address(string: &[u8]) -> Option<[u8; 6]> {
        if string.len() < 26 || string[0] < 26 || string[1] != 3 {
            return None;
        }
        let mut address = [0u8; 6];
        for (i, pair) in string[2..26].as_chunks::<2>().0.iter().enumerate() {
            if pair[1] != 0 {
                return None;
            }
            let digit = char::from(pair[0]).to_digit(16)? as u8;
            address[i / 2] = address[i / 2] << 4 | digit;
        }
        Some(address)
    }

    /// Max packet size of the control endpoint before the device has told its own.
    pub fn first_ep0_packet(speed: u8) -> u16 {
        match speed {
            0..=2 => 8,
            3 => 64,
            _ => 512,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Configuration, control interface with its Ethernet descriptors, a data
        /// interface without endpoints and its setting with two.
        const CARD: &[u8] = &[
            9, 2, 0, 0, 2, 2, 0, 0x80, 50, //
            9, 4, 0, 0, 1, 2, 6, 0, 0, //
            5, 0x24, 6, 0, 1, //
            13, 0x24, 0x0f, 3, 0, 0, 0, 0, 0xea, 5, 0, 0, 0, //
            7, 5, 0x81, 3, 16, 0, 9, //
            9, 4, 1, 0, 0, 0x0a, 0, 0, 0, //
            9, 4, 1, 1, 2, 0x0a, 0, 0, 0, //
            7, 5, 0x82, 2, 0, 2, 0, //
            7, 5, 0x02, 2, 0, 2, 0,
        ];

        #[test]
        fn an_ethernet_card_is_found_and_its_address_read() {
            assert_eq!(
                ethernet(CARD),
                Some(Ethernet {
                    config: 2,
                    control_interface: 0,
                    data_interface: 1,
                    data_setting: 1,
                    address_string: 3,
                    in_endpoint: (2, 512),
                    out_endpoint: (2, 512),
                })
            );
            // A vendor's own kind of control interface is not this one.
            let mut other = CARD.to_vec();
            other[15] = 2;
            assert_eq!(ethernet(&other), None);
            let mut string = std::vec![26, 3];
            string.extend("52540012ABcd".bytes().flat_map(|b| [b, 0]));
            assert_eq!(
                ethernet_address(&string),
                Some([0x52, 0x54, 0, 0x12, 0xab, 0xcd])
            );
            assert_eq!(ethernet_address(&string[..20]), None);
        }

        #[test]
        fn no_bytes_from_a_device_stop_the_search_for_a_card() {
            let mut state = 0x2545_f491u32;
            for round in 0..40_000usize {
                let mut bytes = CARD.to_vec();
                for _ in 0..1 + round % 5 {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    let at = state as usize % bytes.len();
                    bytes[at] = (state >> 8) as u8;
                }
                let cut = state as usize % (bytes.len() + 1);
                let _ = ethernet(&bytes[..cut]);
                let _ = ethernet(&bytes);
                let _ = ethernet_address(&bytes[..cut]);
            }
        }

        #[test]
        fn intervals_follow_the_speed() {
            // Full speed, 10 ms: 64 periods of 125 µs, 8 ms.
            assert_eq!(interrupt_interval(1, 10), 6);
            assert_eq!(interrupt_interval(2, 1), 3);
            assert_eq!(interrupt_interval(1, 255), 10);
            assert_eq!(interrupt_interval(1, 0), 3);
            // High speed, 4: 8 periods, 1 ms.
            assert_eq!(interrupt_interval(3, 4), 3);
            assert_eq!(interrupt_interval(3, 255), 15);
            assert_eq!([1, 3, 4].map(first_ep0_packet), [8, 64, 512]);
        }
    }
}

/// Pointers whose reports are laid out by the device's HID report descriptor (HID 1.11,
/// section 6.2.2): tablets, as virtual machines offer them, and mice that refuse the
/// boot protocol.
pub mod report {
    /// Full scale of a decoded coordinate.
    pub const FULL: u16 = 0x7fff;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    struct Axis {
        bit: u32,
        size: u32,
        min: i32,
        max: i32,
    }

    /// Where the position and buttons sit in one input report.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Layout {
        /// The first byte every such report starts with; 0 when there is none.
        id: u8,
        x: Axis,
        y: Axis,
        buttons_bit: u32,
        buttons: u32,
        relative: bool,
        /// The wheel, when the report has one.
        wheel: Option<Axis>,
    }

    /// What one report says.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Motion {
        /// A position, 0 to [`FULL`] on each axis.
        At { x: u16, y: u16, buttons: u8 },
        /// A movement.
        By { dx: i16, dy: i16, buttons: u8 },
    }

    #[derive(Clone, Copy, Default)]
    struct Globals {
        page: u32,
        min: i32,
        max: i32,
        size: u32,
        count: u32,
        id: u8,
    }

    const USAGES: usize = 16;

    /// The part of a report descriptor that describes a mouse: its top-level collection of
    /// that use (Generic Desktop, Mouse). A touchpad describes fingers and settings beside
    /// it, which are not for a mouse's reader.
    pub fn mouse_collection(descriptor: &[u8]) -> Option<&[u8]> {
        let (mut page, mut usage, mut depth) = (0u32, 0u32, 0u32);
        let mut start = None;
        let mut at = 0;
        while let Some(&prefix) = descriptor.get(at) {
            if prefix == 0xfe {
                at += 3 + usize::from(*descriptor.get(at + 1)?);
                continue;
            }
            let len = [0usize, 1, 2, 4][usize::from(prefix & 3)];
            let data = descriptor.get(at + 1..at + 1 + len)?;
            let mut raw = [0u8; 4];
            raw[..len].copy_from_slice(data);
            let value = u32::from_le_bytes(raw);
            let next = at + 1 + len;
            match prefix & 0xfc {
                0x04 => page = value,
                0x08 => usage = value,
                0xa0 => {
                    if depth == 0 && page == 1 && usage == 2 {
                        start = Some(at);
                    }
                    depth += 1;
                }
                0xc0 => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0
                        && let Some(start) = start
                    {
                        return descriptor.get(start..next);
                    }
                }
                _ => {}
            }
            at = next;
        }
        None
    }

    impl Layout {
        /// The X/Y pointer a report descriptor describes, if it has one.
        /// Malformed input gives `None`.
        pub fn parse(mut bytes: &[u8]) -> Option<Self> {
            let mut g = Globals::default();
            // Bits used so far by the input report of each id.
            let mut used = [0u32; 256];
            let mut usages = [0u32; USAGES];
            let mut listed = 0usize;
            let mut first = 0u32;
            let (mut x, mut y, mut buttons, mut wheel) = (None, None, None, None);
            while let Some((&prefix, rest)) = bytes.split_first() {
                if prefix == 0xfe {
                    // A long item: its size byte, a tag byte and the data.
                    let size = usize::from(*rest.first()?);
                    bytes = rest.get(size + 2..)?;
                    continue;
                }
                let len = [0usize, 1, 2, 4][usize::from(prefix & 3)];
                let data = rest.get(..len)?;
                bytes = &rest[len..];
                let mut raw = [0u8; 4];
                raw[..len].copy_from_slice(data);
                let value = u32::from_le_bytes(raw);
                let signed = match len {
                    1 => i32::from(value as u8 as i8),
                    2 => i32::from(value as u16 as i16),
                    _ => value as i32,
                };
                match prefix & 0xfc {
                    0x04 => g.page = value,
                    0x14 => g.min = signed,
                    // A maximum below the minimum was written unsigned.
                    0x24 => g.max = if signed < g.min { value as i32 } else { signed },
                    0x74 => g.size = value,
                    0x84 => g.id = u8::try_from(value).ok()?,
                    0x94 => g.count = value,
                    // Push and pop: no pointer we know of needs them.
                    0xa4 | 0xb4 => return None,
                    0x08 => {
                        if listed < USAGES {
                            usages[listed] = value;
                            listed += 1;
                        }
                    }
                    0x18 => first = value,
                    0x80 => {
                        if g.size > 32 || g.count > 256 {
                            return None;
                        }
                        let id = usize::from(g.id);
                        let start = used[id] + if g.id == 0 { 0 } else { 8 };
                        let constant = value & 1 != 0;
                        let relative = value & 4 != 0;
                        if !constant && g.page == 9 && g.size == 1 && first == 1 {
                            buttons = Some((g.id, start, g.count.min(8)));
                        }
                        if !constant && g.page == 1 && g.size > 0 {
                            for i in 0..g.count as usize {
                                let usage = usages[i.min(listed.checked_sub(1)?)];
                                let axis = Axis {
                                    bit: start + i as u32 * g.size,
                                    size: g.size,
                                    min: g.min,
                                    max: g.max,
                                };
                                match usage {
                                    0x30 if x.is_none() => x = Some((g.id, axis, relative)),
                                    0x31 if y.is_none() => y = Some((g.id, axis, relative)),
                                    0x38 if wheel.is_none() => wheel = Some((g.id, axis)),
                                    _ => {}
                                }
                            }
                        }
                        used[id] = used[id].checked_add(g.size * g.count)?;
                        if used[id] > 8 * 1024 {
                            return None;
                        }
                        (listed, first) = (0, 0);
                    }
                    // Output, collection, feature and end collection.
                    0x90 | 0xa0 | 0xb0 | 0xc0 => (listed, first) = (0, 0),
                    _ => {}
                }
            }
            let ((id, x, relative), (y_id, y, y_relative)) = (x?, y?);
            if y_id != id || y_relative != relative || x.max <= x.min || y.max <= y.min {
                return None;
            }
            let (buttons_bit, buttons) = match buttons {
                Some((b, bit, count)) if b == id => (bit, count),
                _ => (0, 0),
            };
            Some(Self {
                id,
                x,
                y,
                buttons_bit,
                buttons,
                relative,
                wheel: wheel.filter(|w| w.0 == id).map(|w| w.1),
            })
        }

        pub fn has_wheel(&self) -> bool {
            self.wheel.is_some()
        }

        /// How far the wheel turned in this report: 0 when it says nothing of one.
        pub fn wheel(&self, report: &[u8]) -> i8 {
            let Some(axis) = self.wheel else {
                return 0;
            };
            if (self.id != 0 && report.first() != Some(&self.id)) || axis.size > 16 {
                return 0;
            }
            let value = (0..axis.size).try_fold(0i32, |out, i| {
                let bit = (axis.bit + i) as usize;
                let byte = *report.get(bit / 8)?;
                Some(out | i32::from((byte >> (bit % 8)) & 1) << i)
            });
            let Some(mut value) = value else {
                return 0;
            };
            if axis.size > 0 && value >= 1 << (axis.size - 1) {
                value -= 1 << axis.size;
            }
            value.clamp(-127, 127) as i8
        }

        /// What one report says; `None` when it is short or of another kind.
        pub fn decode(&self, report: &[u8]) -> Option<Motion> {
            if self.id != 0 && report.first() != Some(&self.id) {
                return None;
            }
            let bits = |at: u32, size: u32| -> Option<u32> {
                (0..size).try_fold(0u32, |out, i| {
                    let bit = at + i;
                    let byte = *report.get(bit as usize / 8)?;
                    Some(out | u32::from((byte >> (bit % 8)) & 1) << i)
                })
            };
            let number = |a: Axis| -> Option<i64> {
                let mut value = i64::from(bits(a.bit, a.size)?);
                if a.min < 0 && a.size < 32 && value >= 1 << (a.size - 1) {
                    value -= 1 << a.size;
                }
                Some(value)
            };
            let buttons = bits(self.buttons_bit, self.buttons)? as u8;
            if self.relative {
                let axis =
                    |a| number(a).map(|v| v.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16);
                return Some(Motion::By {
                    dx: axis(self.x)?,
                    dy: axis(self.y)?,
                    buttons,
                });
            }
            let axis = |a: Axis| -> Option<u16> {
                let (min, max) = (i64::from(a.min), i64::from(a.max));
                let value = number(a)?.clamp(min, max);
                Some(((value - min) * i64::from(FULL) / (max - min)) as u16)
            };
            Some(Motion::At {
                x: axis(self.x)?,
                y: axis(self.y)?,
                buttons,
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_touchpads_mouse_is_picked_out_from_its_fingers() {
            // A digitizer collection with absolute X and Y first, then a mouse with report
            // id 2: two buttons, six bits of padding, X and Y as signed bytes.
            let fingers: &[u8] = &[
                0x05, 0x0d, 0x09, 0x05, 0xa1, 0x01, 0x85, 0x04, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31,
                0x15, 0x00, 0x26, 0xff, 0x0f, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02, 0xc0,
            ];
            let mouse: &[u8] = &[
                0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x85, 0x02, 0x09, 0x01, 0xa1, 0x00, 0x05, 0x09,
                0x19, 0x01, 0x29, 0x02, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x02, 0x81, 0x02,
                0x95, 0x06, 0x81, 0x01, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x15, 0x81, 0x25, 0x7f,
                0x75, 0x08, 0x95, 0x02, 0x81, 0x06, 0xc0, 0xc0,
            ];
            let whole = [fingers, mouse].concat();
            let part = mouse_collection(&whole).expect("a mouse");
            assert_eq!(part, &mouse[4..]);
            let layout = Layout::parse(part).expect("a pointer");
            assert_eq!(
                layout.decode(&[2, 1, 5, 0xfb]),
                Some(Motion::By {
                    dx: 5,
                    dy: -5,
                    buttons: 1
                })
            );
            assert_eq!(layout.decode(&[4, 1, 5, 0xfb]), None);
            assert_eq!(mouse_collection(fingers), None);
            // Cut anywhere, it is refused and never a panic.
            for end in 0..mouse.len() - 1 {
                assert_eq!(mouse_collection(&mouse[..end]), None);
            }
        }

        /// A tablet written out from the HID item format: three buttons, five
        /// bits of padding, then X and Y in 16 bits from 0 to 32767.
        const TABLET: &[u8] = &[
            0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00,
            0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x01,
            0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x02, 0x81,
            0x02, 0xc0,
        ];

        fn at(x: u16, y: u16, buttons: u8) -> Motion {
            Motion::At { x, y, buttons }
        }

        #[test]
        fn a_tablet_report_gives_position_and_buttons() {
            let t = Layout::parse(TABLET).expect("tablet");
            assert_eq!(t.decode(&[0, 0, 0, 0, 0]), Some(at(0, 0, 0)));
            assert_eq!(
                t.decode(&[0b101, 0x34, 0x12, 0xff, 0x7f]),
                Some(at(0x1234, 0x7fff, 0b101))
            );
            assert_eq!(t.decode(&[0, 0, 0, 0]), None, "short report");
        }

        #[test]
        fn a_report_id_is_checked_and_skipped() {
            let mut bytes = TABLET.to_vec();
            bytes.splice(6..6, [0x85, 0x02]);
            let t = Layout::parse(&bytes).expect("tablet with an id");
            assert_eq!(t.decode(&[2, 1, 5, 0, 6, 0]), Some(at(5, 6, 1)));
            assert_eq!(t.decode(&[3, 1, 5, 0, 6, 0]), None, "another report");
        }

        #[test]
        fn a_mouse_report_gives_movement_with_its_sign() {
            // The tablet with 8-bit axes from -127 to 127 and the relative flag.
            let mut bytes = TABLET[..34].to_vec();
            bytes.extend_from_slice(&[
                0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x02, 0x81, 0x06, 0xc0,
            ]);
            let mouse = Layout::parse(&bytes).expect("mouse");
            assert_eq!(
                mouse.decode(&[1, 5, 0xfd, 0]),
                Some(Motion::By {
                    dx: 5,
                    dy: -3,
                    buttons: 1
                })
            );
        }

        #[test]
        fn a_wheel_in_the_report_is_read_with_its_sign() {
            // The tablet, and after it a wheel of eight bits.
            let mut bytes = TABLET[..TABLET.len() - 1].to_vec();
            bytes.extend_from_slice(&[
                0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06, 0xc0,
            ]);
            let t = Layout::parse(&bytes).expect("tablet with a wheel");
            assert!(t.has_wheel());
            assert_eq!(t.wheel(&[0, 0, 0, 0, 0, 1]), 1);
            assert_eq!(t.wheel(&[0, 0, 0, 0, 0, 0xfe]), -2);
            assert_eq!(t.wheel(&[0, 0, 0, 0, 0]), 0, "short");
            let plain = Layout::parse(TABLET).expect("tablet");
            assert_eq!(plain.wheel(&[0, 0, 0, 0, 0, 1]), 0);
        }

        #[test]
        fn bad_bytes_are_refused() {
            for end in 0..TABLET.len() - 1 {
                assert_eq!(Layout::parse(&TABLET[..end]), None, "cut at {end}");
            }
            // Every single-byte corruption parses or not, without panicking,
            // and whatever parses decodes without panicking.
            for at in 0..TABLET.len() {
                for value in 0..=255u8 {
                    let mut bytes = TABLET.to_vec();
                    bytes[at] = value;
                    if let Some(t) = Layout::parse(&bytes) {
                        let _ = t.decode(&[0xff; 16]);
                    }
                }
            }
        }
    }
}

/// Events input drivers send to the display service, and the pointer they move.
pub mod event {
    use crate::EventKind;

    /// Bytes of one encoded event.
    pub const LEN: usize = 8;
    const POINTER: u8 = 1;
    const KEY: u8 = 2;
    const POSITION: u8 = 3;
    const WHEEL: u8 = 4;

    /// One thing the user did.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Input {
        /// Relative movement and the buttons held now (bit 0 is the left one).
        Pointer { dx: i16, dy: i16, buttons: u8 },
        /// A position on the whole screen, 0 to [`crate::report::FULL`], and buttons.
        Position { x: u16, y: u16, buttons: u8 },
        /// An evdev key code going down, up, or down again because it is held.
        Key { code: u16, kind: EventKind },
        /// The wheel turned, or two fingers moved: notches, away from the user is
        /// positive, as a mouse reports it.
        Wheel { steps: i8 },
    }

    impl Input {
        pub fn encode(self) -> [u8; LEN] {
            let mut out = [0u8; LEN];
            match self {
                Self::Pointer { dx, dy, buttons } => {
                    out[0] = POINTER;
                    out[1] = buttons;
                    out[2..4].copy_from_slice(&dx.to_le_bytes());
                    out[4..6].copy_from_slice(&dy.to_le_bytes());
                }
                Self::Position { x, y, buttons } => {
                    out[0] = POSITION;
                    out[1] = buttons;
                    out[2..4].copy_from_slice(&x.to_le_bytes());
                    out[4..6].copy_from_slice(&y.to_le_bytes());
                }
                Self::Wheel { steps } => {
                    out[0] = WHEEL;
                    out[1] = steps as u8;
                }
                Self::Key { code, kind } => {
                    out[0] = KEY;
                    out[1] = kind as u8;
                    out[2..4].copy_from_slice(&code.to_le_bytes());
                }
            }
            out
        }

        pub fn decode(bytes: &[u8]) -> Option<Self> {
            let b: &[u8; LEN] = bytes.try_into().ok()?;
            let word = |at: usize| [b[at], b[at + 1]];
            match b[0] {
                POINTER => Some(Self::Pointer {
                    dx: i16::from_le_bytes(word(2)),
                    dy: i16::from_le_bytes(word(4)),
                    buttons: b[1],
                }),
                POSITION => Some(Self::Position {
                    x: u16::from_le_bytes(word(2)),
                    y: u16::from_le_bytes(word(4)),
                    buttons: b[1],
                }),
                WHEEL => Some(Self::Wheel { steps: b[1] as i8 }),
                KEY => Some(Self::Key {
                    code: u16::from_le_bytes(word(2)),
                    kind: EventKind::from_evdev(u32::from(b[1]))?,
                }),
                _ => None,
            }
        }
    }

    /// The pointer on a screen. It starts in the middle and cannot leave it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Pointer {
        pub x: i32,
        pub y: i32,
        width: i32,
        height: i32,
        left: bool,
    }

    impl Pointer {
        pub fn new(width: i32, height: i32) -> Self {
            let (width, height) = (width.max(1), height.max(1));
            Self {
                x: width / 2,
                y: height / 2,
                width,
                height,
                left: false,
            }
        }

        /// Whether the left button is down.
        pub fn held(&self) -> bool {
            self.left
        }

        /// Puts the pointer at a tablet position; `true` when the left button has
        /// just gone down.
        pub fn place(&mut self, x: u16, y: u16, buttons: u8) -> bool {
            let scale = |v: u16, side: i32| {
                let full = i64::from(crate::report::FULL);
                (i64::from(v).min(full) * i64::from(side - 1) / full) as i32
            };
            self.x = scale(x, self.width);
            self.y = scale(y, self.height);
            self.apply(0, 0, buttons)
        }

        /// Moves the pointer; `true` when the left button has just gone down.
        pub fn apply(&mut self, dx: i16, dy: i16, buttons: u8) -> bool {
            self.x = (self.x + i32::from(dx)).clamp(0, self.width - 1);
            self.y = (self.y + i32::from(dy)).clamp(0, self.height - 1);
            let left = buttons & 1 != 0;
            let pressed = left && !self.left;
            self.left = left;
            pressed
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn events_round_trip_and_bad_bytes_are_refused() {
            for event in [
                Input::Pointer {
                    dx: -155,
                    dy: 364,
                    buttons: 5,
                },
                Input::Position {
                    x: 0x1234,
                    y: 0x7fff,
                    buttons: 1,
                },
                Input::Key {
                    code: 40,
                    kind: EventKind::Press,
                },
                Input::Key {
                    code: 40,
                    kind: EventKind::Release,
                },
                Input::Key {
                    code: 40,
                    kind: EventKind::Repeat,
                },
            ] {
                assert_eq!(Input::decode(&event.encode()), Some(event));
            }
            assert_eq!(Input::decode(&[0; LEN]), None);
            assert_eq!(Input::decode(&[KEY, 3, 0, 0, 0, 0, 0, 0]), None);
            assert_eq!(Input::decode(&[POINTER; 7]), None);
        }

        #[test]
        fn the_pointer_stays_on_screen_and_reports_one_press() {
            let mut p = Pointer::new(100, 50);
            assert_eq!((p.x, p.y), (50, 25));
            assert!(!p.apply(i16::MAX, i16::MIN, 0));
            assert_eq!((p.x, p.y), (99, 0));
            assert!(p.apply(0, 0, 1));
            assert!(!p.apply(1, 1, 1));
            assert!(!p.apply(0, 0, 0));
            assert!(p.apply(0, 0, 1));
        }
    }
}
