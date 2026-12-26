// SPDX-License-Identifier: Apache-2.0

use std::vec::Vec;

use super::*;

#[test]
fn a_user_is_let_in_with_the_right_password_only() {
    let user = User::new("  Ola Nordmann ", "blåbær123", [7; SALT]).unwrap();
    assert_eq!(user.name(), "Ola Nordmann");
    assert!(user.verify("blåbær123"));
    for wrong in ["blåbær124", "Blåbær123", "blåbær12", ""] {
        assert!(!user.verify(wrong), "{wrong}");
    }
    // Two users with the same password do not look alike.
    let other = User::new("Kari", "blåbær123", [8; SALT]).unwrap();
    assert_ne!(user.hash, other.hash);
}

#[test]
fn the_record_holds_no_password_and_reads_back() {
    let user = User::new("Ola", "hemmelig", [3; SALT]).unwrap();
    let record = user.record();
    assert!(!record.contains("hemmelig"));
    assert!(!std::format!("{user:?}").contains("0303"));
    let back = User::read(&record).expect("its own record");
    assert_eq!(back, user);
    assert!(back.verify("hemmelig"));
}

#[test]
fn what_is_refused_and_what_is_not_a_record() {
    let new = |name: &str, password: &str| User::new(name, password, [1; SALT]).unwrap_err();
    assert_eq!(new(" ", "hemmelig"), Refused::Name);
    assert_eq!(new("a\nb", "hemmelig"), Refused::Name);
    assert_eq!(new(&"a".repeat(49), "hemmelig"), Refused::Name);
    assert_eq!(new("Ola", "abc"), Refused::TooShort);
    assert_eq!(new("Ola", &"a".repeat(129)), Refused::TooLong);
    let good = User::new("Ola", "hemmelig", [1; SALT]).unwrap().record();
    for cut in 0..good.len() - 2 {
        assert!(good.is_char_boundary(cut));
        assert_eq!(User::read(&good[..cut]), None, "{cut}");
    }
    // A record that asks for more than there is, is not one.
    assert_eq!(User::read(&good.replace("12288 3", "4000000 3")), None);
    assert_eq!(User::read(&good.replace("12288 3", "12288 4000")), None);
    let mut state = 0x1234_5678_u32;
    let mut copy: Vec<u8> = good.clone().into_bytes();
    for _ in 0..300 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let at = state as usize % copy.len();
        let old = copy[at];
        copy[at] = (state >> 24) as u8;
        if let Ok(text) = core::str::from_utf8(&copy) {
            let _ = User::read(text);
        }
        copy[at] = old;
    }
}

#[test]
fn wrong_tries_are_made_to_wait_longer() {
    let waits: Vec<u64> = (0..12).map(wait_after).collect();
    assert_eq!(waits, [0, 0, 0, 2, 4, 8, 16, 32, 60, 60, 60, 60]);
}
