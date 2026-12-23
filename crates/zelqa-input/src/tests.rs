// SPDX-License-Identifier: Apache-2.0
//! Host tests for the Norwegian keyboard layout and keyboard state machine.

use super::evdev::*;
use super::*;

fn mods(shift: bool, caps_lock: bool, alt_gr: bool) -> Modifiers {
    Modifiers {
        shift,
        caps_lock,
        alt_gr,
        ctrl: false,
        alt: false,
    }
}

fn ch(kb: &mut Keyboard, code: u16) -> Option<char> {
    match kb.handle(code, EventKind::Press) {
        Some(KeyOut::Char(c)) => Some(c),
        other => panic!("expected a character, got {other:?}"),
    }
}

#[test]
fn norwegian_letters_sit_on_the_norwegian_keys() {
    let l = Layout::Norwegian;
    let plain = mods(false, false, false);
    let shifted = mods(true, false, false);
    assert_eq!(char_for(l, KEY_LEFTBRACE, plain), Some('å'));
    assert_eq!(char_for(l, KEY_LEFTBRACE, shifted), Some('Å'));
    assert_eq!(char_for(l, KEY_SEMICOLON, plain), Some('ø'));
    assert_eq!(char_for(l, KEY_SEMICOLON, shifted), Some('Ø'));
    assert_eq!(char_for(l, KEY_APOSTROPHE, plain), Some('æ'));
    assert_eq!(char_for(l, KEY_APOSTROPHE, shifted), Some('Æ'));
    // Letters on the remaining rows.
    for (code, lower, upper) in [
        (KEY_Q, 'q', 'Q'),
        (KEY_W, 'w', 'W'),
        (KEY_E, 'e', 'E'),
        (KEY_R, 'r', 'R'),
        (KEY_T, 't', 'T'),
        (KEY_Y, 'y', 'Y'),
        (KEY_U, 'u', 'U'),
        (KEY_I, 'i', 'I'),
        (KEY_O, 'o', 'O'),
        (KEY_P, 'p', 'P'),
        (KEY_A, 'a', 'A'),
        (KEY_S, 's', 'S'),
        (KEY_D, 'd', 'D'),
        (KEY_F, 'f', 'F'),
        (KEY_G, 'g', 'G'),
        (KEY_H, 'h', 'H'),
        (KEY_J, 'j', 'J'),
        (KEY_K, 'k', 'K'),
        (KEY_L, 'l', 'L'),
        (KEY_Z, 'z', 'Z'),
        (KEY_X, 'x', 'X'),
        (KEY_C, 'c', 'C'),
        (KEY_V, 'v', 'V'),
        (KEY_B, 'b', 'B'),
        (KEY_N, 'n', 'N'),
        (KEY_M, 'm', 'M'),
    ] {
        assert_eq!(char_for(l, code, plain), Some(lower));
        assert_eq!(char_for(l, code, shifted), Some(upper));
    }
}

#[test]
fn symbols_and_altgr_match_the_norwegian_layout() {
    let l = Layout::Norwegian;
    let plain = mods(false, false, false);
    let shifted = mods(true, false, false);
    let altgr = mods(false, false, true);
    for (code, base, up, third) in [
        (KEY_GRAVE, '|', '§', None),
        (KEY_1, '1', '!', None),
        (KEY_2, '2', '"', Some('@')),
        (KEY_3, '3', '#', Some('£')),
        (KEY_4, '4', '¤', Some('$')),
        (KEY_5, '5', '%', None),
        (KEY_6, '6', '&', None),
        (KEY_7, '7', '/', Some('{')),
        (KEY_8, '8', '(', Some('[')),
        (KEY_9, '9', ')', Some(']')),
        (KEY_0, '0', '=', Some('}')),
        (KEY_MINUS, '+', '?', Some('\\')),
        (KEY_EQUAL, '\\', '`', Some('´')),
        (KEY_RIGHTBRACE, '¨', '^', Some('~')),
        (KEY_BACKSLASH, '\'', '*', None),
        (KEY_102ND, '<', '>', Some('|')),
        (KEY_COMMA, ',', ';', None),
        (KEY_DOT, '.', ':', None),
        (KEY_SLASH, '-', '_', None),
        (KEY_SPACE, ' ', ' ', None),
    ] {
        assert_eq!(char_for(l, code, plain), Some(base), "code {code} base");
        assert_eq!(char_for(l, code, shifted), Some(up), "code {code} shifted");
        assert_eq!(
            char_for(l, code, altgr),
            Some(third.unwrap_or(base)),
            "code {code} altgr"
        );
    }
}

#[test]
fn keyboard_state_handles_shift_caps_altgr_and_right_alt() {
    let mut kb = Keyboard::new(Layout::Norwegian);
    assert_eq!(kb.layout(), Layout::Norwegian);
    assert_eq!(kb.modifiers(), Modifiers::default());

    // Both Shift keys: releasing one leaves the other active.
    assert_eq!(kb.handle(KEY_LEFTSHIFT, EventKind::Press), None);
    assert_eq!(kb.handle(KEY_RIGHTSHIFT, EventKind::Press), None);
    assert!(kb.modifiers().shift);
    assert_eq!(ch(&mut kb, KEY_LEFTBRACE), Some('Å'));
    assert_eq!(kb.handle(KEY_LEFTSHIFT, EventKind::Release), None);
    assert!(kb.modifiers().shift);
    assert_eq!(ch(&mut kb, KEY_SEMICOLON), Some('Ø'));
    assert_eq!(kb.handle(KEY_RIGHTSHIFT, EventKind::Release), None);
    assert!(!kb.modifiers().shift);
    assert_eq!(ch(&mut kb, KEY_SEMICOLON), Some('ø'));

    // Caps Lock toggles on press, not on release or repeat, and flips æ, ø, å.
    assert_eq!(kb.handle(KEY_CAPSLOCK, EventKind::Press), None);
    assert!(kb.modifiers().caps_lock);
    assert_eq!(ch(&mut kb, KEY_A), Some('A'));
    assert_eq!(ch(&mut kb, KEY_APOSTROPHE), Some('Æ'));
    assert_eq!(ch(&mut kb, KEY_2), Some('2'));
    assert_eq!(kb.handle(KEY_CAPSLOCK, EventKind::Repeat), None);
    assert_eq!(ch(&mut kb, KEY_A), Some('A'));
    // Caps + Shift gives lowercase letters, as on every desktop.
    assert_eq!(kb.handle(KEY_LEFTSHIFT, EventKind::Press), None);
    assert_eq!(ch(&mut kb, KEY_LEFTBRACE), Some('å'));
    assert_eq!(kb.handle(KEY_CAPSLOCK, EventKind::Press), None);
    assert_eq!(kb.handle(KEY_CAPSLOCK, EventKind::Release), None);
    assert!(!kb.modifiers().caps_lock);
    assert_eq!(ch(&mut kb, KEY_LEFTBRACE), Some('Å'));
    assert_eq!(kb.handle(KEY_LEFTSHIFT, EventKind::Release), None);

    // Right Alt is AltGr; left Alt is not.
    assert_eq!(kb.handle(KEY_LEFTALT, EventKind::Press), None);
    assert!(kb.modifiers().alt);
    assert!(!kb.modifiers().alt_gr);
    assert_eq!(ch(&mut kb, KEY_2), Some('2'));
    assert_eq!(kb.handle(KEY_LEFTALT, EventKind::Release), None);
    assert_eq!(kb.handle(KEY_RIGHTALT, EventKind::Press), None);
    assert!(kb.modifiers().alt_gr);
    assert_eq!(ch(&mut kb, KEY_2), Some('@'));
    assert_eq!(ch(&mut kb, KEY_8), Some('['));
    assert_eq!(ch(&mut kb, KEY_MINUS), Some('\\'));
    assert_eq!(kb.handle(KEY_RIGHTALT, EventKind::Release), None);
    assert_eq!(ch(&mut kb, KEY_2), Some('2'));

    // Ctrl is tracked for shortcut handling; the character still comes out.
    assert_eq!(kb.handle(KEY_LEFTCTRL, EventKind::Press), None);
    assert!(kb.modifiers().ctrl);
    assert_eq!(ch(&mut kb, KEY_C), Some('c'));
    assert_eq!(kb.handle(KEY_LEFTCTRL, EventKind::Release), None);
    assert!(!kb.modifiers().ctrl);
}

#[test]
fn control_keys_and_key_repeat_work() {
    let mut kb = Keyboard::new(Layout::Norwegian);
    let press = |kb: &mut Keyboard, code| kb.handle(code, EventKind::Press);
    assert_eq!(press(&mut kb, KEY_ENTER), Some(KeyOut::Enter));
    assert_eq!(press(&mut kb, KEY_KPENTER), Some(KeyOut::Enter));
    assert_eq!(press(&mut kb, KEY_BACKSPACE), Some(KeyOut::Backspace));
    assert_eq!(press(&mut kb, KEY_TAB), Some(KeyOut::Tab));
    assert_eq!(press(&mut kb, KEY_ESC), Some(KeyOut::Escape));
    assert_eq!(press(&mut kb, KEY_DELETE), Some(KeyOut::Delete));
    assert_eq!(press(&mut kb, KEY_INSERT), Some(KeyOut::Insert));
    assert_eq!(press(&mut kb, KEY_HOME), Some(KeyOut::Home));
    assert_eq!(press(&mut kb, KEY_END), Some(KeyOut::End));
    assert_eq!(press(&mut kb, KEY_PAGEUP), Some(KeyOut::PageUp));
    assert_eq!(press(&mut kb, KEY_PAGEDOWN), Some(KeyOut::PageDown));
    assert_eq!(press(&mut kb, KEY_LEFT), Some(KeyOut::Left));
    assert_eq!(press(&mut kb, KEY_RIGHT), Some(KeyOut::Right));
    assert_eq!(press(&mut kb, KEY_UP), Some(KeyOut::Up));
    assert_eq!(press(&mut kb, KEY_DOWN), Some(KeyOut::Down));
    assert_eq!(press(&mut kb, KEY_F1), Some(KeyOut::Function(1)));
    assert_eq!(press(&mut kb, KEY_F10), Some(KeyOut::Function(10)));
    assert_eq!(press(&mut kb, KEY_F11), Some(KeyOut::Function(11)));
    assert_eq!(press(&mut kb, KEY_F12), Some(KeyOut::Function(12)));
    for (code, c) in [
        (KEY_KP0, '0'),
        (KEY_KP1, '1'),
        (KEY_KP5, '5'),
        (KEY_KP9, '9'),
        (KEY_KPDOT, '.'),
        (KEY_KPMINUS, '-'),
        (KEY_KPPLUS, '+'),
        (KEY_KPSLASH, '/'),
        (KEY_KPASTERISK, '*'),
    ] {
        assert_eq!(kb.handle(code, EventKind::Press), Some(KeyOut::Char(c)));
    }

    // Release produces nothing; repeat repeats the character.
    assert_eq!(kb.handle(KEY_A, EventKind::Release), None);
    assert_eq!(kb.handle(KEY_A, EventKind::Repeat), Some(KeyOut::Char('a')));
    assert_eq!(
        kb.handle(KEY_APOSTROPHE, EventKind::Repeat),
        Some(KeyOut::Char('æ'))
    );
    assert_eq!(kb.handle(KEY_UNKNOWN, EventKind::Press), None);
    // The key with the logo opens the search field (D143).
    assert_eq!(
        kb.handle(KEY_LEFTMETA, EventKind::Press),
        Some(KeyOut::Find)
    );
    assert_eq!(kb.handle(KEY_LEFTMETA, EventKind::Release), None);

    assert_eq!(EventKind::from_evdev(0), Some(EventKind::Release));
    assert_eq!(EventKind::from_evdev(1), Some(EventKind::Press));
    assert_eq!(EventKind::from_evdev(2), Some(EventKind::Repeat));
    assert_eq!(EventKind::from_evdev(3), None);
    assert_eq!(EventKind::from_evdev(u32::MAX), None);
}

const KEY_UNKNOWN: u16 = 999;

#[test]
fn every_key_code_is_total_and_state_is_deterministic() {
    // Every evdev code 0..=300 with every shift/caps/altgr combination must
    // return cleanly (never panic), and repeating a press with the same
    // modifiers gives the same result.
    for code in 0..=300u16 {
        for bits in 0..8u8 {
            let m = mods(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let a = char_for(Layout::Norwegian, code, m);
            let b = char_for(Layout::Norwegian, code, m);
            assert_eq!(a, b);
            if let Some(c) = a {
                assert!(!c.is_control());
            }
        }
        let mut kb = Keyboard::new(Layout::Norwegian);
        let a = kb.handle(code, EventKind::Press);
        let _ = kb.handle(code, EventKind::Release);
        let mut kb2 = Keyboard::new(Layout::Norwegian);
        assert_eq!(a, kb2.handle(code, EventKind::Press));
    }
}

#[test]
fn hid_boot_usages_use_the_norwegian_layout() {
    use super::hid::evdev_key;
    assert_eq!(evdev_key(0x04), Some(KEY_A));
    assert_eq!(evdev_key(0x2F), Some(KEY_LEFTBRACE));
    assert_eq!(evdev_key(0x33), Some(KEY_SEMICOLON));
    assert_eq!(evdev_key(0x34), Some(KEY_APOSTROPHE));
    assert_eq!(evdev_key(0x44), Some(KEY_F11));
    assert_eq!(evdev_key(0xE1), Some(KEY_LEFTSHIFT));
    assert_eq!(evdev_key(0xE5), Some(KEY_RIGHTSHIFT));
    assert_eq!(evdev_key(0x00), None);
    assert_eq!(evdev_key(0x32), None);
    assert_eq!(evdev_key(0xFF), None);
    let mut kb = Keyboard::new(Layout::Norwegian);
    let ch = |kb: &mut Keyboard, usage: u8| match kb
        .handle(evdev_key(usage).unwrap(), EventKind::Press)
    {
        Some(KeyOut::Char(c)) => Some(c),
        _ => None,
    };
    assert_eq!(ch(&mut kb, 0x04), Some('a'));
    assert_eq!(ch(&mut kb, 0x33), Some('ø'));
    assert_eq!(ch(&mut kb, 0x34), Some('æ'));
    assert_eq!(ch(&mut kb, 0x2F), Some('å'));
    kb.handle(KEY_LEFTSHIFT, EventKind::Press);
    assert_eq!(ch(&mut kb, 0x34), Some('Æ'));
    kb.handle(KEY_LEFTSHIFT, EventKind::Release);
    assert_eq!(ch(&mut kb, 0x34), Some('æ'));
}

#[test]
fn shortcuts_have_their_own_keys() {
    let mut kb = Keyboard::new(Layout::Norwegian);
    let _ = kb.handle(KEY_LEFTSHIFT, EventKind::Press);
    assert_eq!(kb.handle(KEY_TAB, EventKind::Press), Some(KeyOut::Backtab));
    let _ = kb.handle(KEY_LEFTSHIFT, EventKind::Release);
    assert_eq!(kb.handle(KEY_TAB, EventKind::Press), Some(KeyOut::Tab));
    let _ = kb.handle(KEY_LEFTCTRL, EventKind::Press);
    assert_eq!(kb.handle(KEY_SPACE, EventKind::Press), Some(KeyOut::Find));
    let _ = kb.handle(KEY_LEFTCTRL, EventKind::Release);
    assert_eq!(
        kb.handle(KEY_SPACE, EventKind::Press),
        Some(KeyOut::Char(' '))
    );
    assert_eq!(
        kb.handle(KEY_LEFTMETA, EventKind::Press),
        Some(KeyOut::Find)
    );
    assert_eq!(kb.handle(KEY_LEFTMETA, EventKind::Repeat), None);
    assert_eq!(kb.handle(KEY_LEFTMETA, EventKind::Release), None);
}

#[test]
fn a_held_key_repeats_until_it_is_released() {
    const MS: u64 = 1_000_000;
    let mut held = Held::default();
    assert_eq!(held.due(5), None);
    held.key(KEY_A, true, 0);
    assert_eq!(held.due(Held::DELAY - 1), None);
    assert_eq!(held.due(Held::DELAY), Some(KEY_A));
    assert_eq!(held.due(Held::DELAY + MS), None);
    // A long pause gives one repeat, not a burst.
    assert_eq!(held.due(Held::DELAY + 900 * MS), Some(KEY_A));
    assert_eq!(held.due(Held::DELAY + 901 * MS), None);
    // Another key takes over; letting go of the first changes nothing.
    held.key(KEY_B, true, 2000 * MS);
    held.key(KEY_A, false, 2001 * MS);
    held.key(KEY_LEFTSHIFT, true, 2002 * MS);
    assert_eq!(held.due(2100 * MS), None);
    assert_eq!(held.due(2000 * MS + Held::DELAY), Some(KEY_B));
    held.key(KEY_B, false, 3000 * MS);
    assert_eq!(held.due(9000 * MS), None);
    assert!(KeyOut::Backspace.repeats() && !KeyOut::Enter.repeats());
}

#[test]
fn each_layout_has_its_own_letters_and_signs() {
    use evdev::*;
    let typed = |layout: Layout, code: u16, shift: bool| {
        let mods = Modifiers {
            shift,
            ..Modifiers::default()
        };
        char_for(layout, code, mods).unwrap()
    };
    let row =
        |layout| [KEY_SEMICOLON, KEY_APOSTROPHE, KEY_2, KEY_SLASH].map(|k| typed(layout, k, false));
    assert_eq!(row(Layout::from_number(0)), ['ø', 'æ', '2', '-']);
    assert_eq!(row(Layout::from_number(1)), ['ö', 'ä', '2', '-']);
    assert_eq!(row(Layout::from_number(2)), ['æ', 'ø', '2', '-']);
    assert_eq!(row(Layout::from_number(3)), [';', '\'', '2', '/']);
    assert_eq!(row(Layout::from_number(4)), [';', '\'', '2', '/']);
    assert_eq!(typed(Layout::EnglishUs, KEY_2, true), '@');
    assert_eq!(typed(Layout::EnglishUk, KEY_2, true), '"');
    assert_eq!(typed(Layout::EnglishUk, KEY_3, true), '£');
    // The signs that tell the Nordic layouts apart, shifted and not.
    let corner = |n| [false, true].map(|s| typed(Layout::from_number(n), KEY_GRAVE, s));
    assert_eq!(corner(0), ['|', '§']);
    assert_eq!(corner(1), ['§', '½']);
    assert_eq!(corner(2), ['½', '§']);
    let third = |n, code| {
        let mods = Modifiers {
            alt_gr: true,
            ..Modifiers::default()
        };
        char_for(Layout::from_number(n), code, mods)
    };
    for n in [0, 1, 2, 4] {
        assert_eq!(third(n, KEY_E), Some('€'), "{n}");
    }
    assert_eq!(third(3, KEY_E), Some('e'));
    assert_eq!(third(2, KEY_102ND), Some('\\'));
    assert_eq!(third(4, KEY_4), Some('€'));
    assert_eq!(typed(Layout::EnglishUs, KEY_EQUAL, false), '=');
    assert_eq!(Layout::from_number(99), Layout::Norwegian);
    // Changing it keeps what is held down.
    let mut keys = Keyboard::new(Layout::Norwegian);
    let _ = keys.handle(KEY_LEFTSHIFT, EventKind::Press);
    keys.set_layout(Layout::Swedish);
    assert_eq!(
        keys.handle(KEY_SEMICOLON, EventKind::Press),
        Some(KeyOut::Char('Ö'))
    );
}

/// Types keys and gives what comes of them, with what follows from the same key.
fn words(keys: &mut Keyboard, codes: &[u16]) -> std::string::String {
    let mut out = std::string::String::new();
    for &code in codes {
        if let Some(KeyOut::Char(c)) = keys.handle(code, EventKind::Press) {
            out.push(c);
        }
        out.extend(keys.take_after());
        let _ = keys.handle(code, EventKind::Release);
    }
    out
}

#[test]
fn accents_wait_for_their_letter_on_the_nordic_layouts() {
    use evdev::*;
    let mut keys = Keyboard::new(Layout::Swedish);
    // The acute accent stands right of the plus, the diaeresis left of Enter.
    assert_eq!(words(&mut keys, &[KEY_EQUAL, KEY_E]), "é");
    assert_eq!(words(&mut keys, &[KEY_RIGHTBRACE, KEY_U]), "ü");
    assert_eq!(words(&mut keys, &[KEY_EQUAL, KEY_SPACE]), "´");
    assert_eq!(words(&mut keys, &[KEY_EQUAL, KEY_EQUAL]), "´");
    assert_eq!(words(&mut keys, &[KEY_EQUAL, KEY_T]), "´t");
    assert_eq!(words(&mut keys, &[KEY_EQUAL, KEY_BACKSPACE, KEY_E]), "e");
    assert_eq!(words(&mut keys, &[KEY_EQUAL, KEY_ENTER, KEY_E]), "e");
    let _ = keys.handle(KEY_LEFTSHIFT, EventKind::Press);
    // Shift does not end the waiting, and makes a capital.
    let circumflex = words(&mut keys, &[KEY_RIGHTBRACE, KEY_E]);
    assert_eq!(circumflex, "Ê");
    // On the English layouts the same keys type at once.
    let mut keys = Keyboard::new(Layout::EnglishUs);
    assert_eq!(words(&mut keys, &[KEY_EQUAL, KEY_E]), "=e");
}

#[test]
fn a_built_in_keyboard_gives_the_same_codes_as_a_usb_one() {
    use super::ps2::Keys;
    use evdev::*;
    let mut keys = Keys::default();
    let all = |keys: &mut Keys, bytes: &[u8]| -> std::vec::Vec<_> {
        bytes.iter().filter_map(|&b| keys.push(b)).collect()
    };
    assert_eq!(
        all(&mut keys, &[0x1e, 0x1e, 0x9e, 0x1e]),
        [
            (KEY_A, EventKind::Press),
            (KEY_A, EventKind::Repeat),
            (KEY_A, EventKind::Release),
            (KEY_A, EventKind::Press),
        ]
    );
    // An arrow comes with a prefix, and with a made-up shift that is passed over.
    assert_eq!(
        all(&mut keys, &[0xe0, 0x2a, 0xe0, 0x4b, 0xe0, 0xcb]),
        [(KEY_LEFT, EventKind::Press), (KEY_LEFT, EventKind::Release)]
    );
    assert_eq!(
        all(&mut keys, &[0xe0, 0x38, 0x56]),
        [
            (KEY_RIGHTALT, EventKind::Press),
            (KEY_102ND, EventKind::Press)
        ]
    );
    // Pause types nothing, and does not leave a Control key held.
    assert_eq!(all(&mut keys, &[0xe1, 0x1d, 0x45, 0xe1, 0x9d, 0xc5]), []);
    assert_eq!(all(&mut keys, &[0x00, 0xfa, 0xff]), []);
}

#[test]
fn a_built_in_pointer_moves_clicks_and_turns() {
    use super::ps2::{Moved, Pointer};
    let moved = |dx, dy, buttons, wheel| {
        Some(Moved {
            dx,
            dy,
            buttons,
            wheel,
        })
    };
    let mut plain = Pointer::new(false);
    // Left button held, five right and three up.
    assert_eq!(plain.push(0x09), None);
    assert_eq!(plain.push(5), None);
    assert_eq!(plain.push(3), moved(5, -3, 1, 0));
    // Left and down are negative, with their sign bits.
    let packet = [0x38, 0xfb, 0xfe].map(|b| plain.push(b));
    assert_eq!(packet[2], moved(-5, 2, 0, 0));
    // A byte that cannot begin a packet is passed over, and the next one is taken.
    assert_eq!(plain.push(0x00), None);
    assert_eq!([0x0a, 1, 0].map(|b| plain.push(b))[2], moved(1, 0, 2, 0));
    // Too far to tell: no movement.
    assert_eq!([0x48, 200, 0].map(|b| plain.push(b))[2], moved(0, 0, 0, 0));
    let mut wheeled = Pointer::new(true);
    assert_eq!(
        [0x08, 0, 0, 0x0f].map(|b| wheeled.push(b))[3],
        moved(0, 0, 0, 1)
    );
    assert_eq!(
        [0x08, 0, 0, 0x01].map(|b| wheeled.push(b))[3],
        moved(0, 0, 0, -1)
    );
}
