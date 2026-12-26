// SPDX-License-Identifier: Apache-2.0

use std::vec;
use std::vec::Vec;

use super::*;

fn unhex(text: &str) -> Vec<u8> {
    let digits = |i| u8::from_str_radix(&text[i..i + 2], 16).unwrap();
    (0..text.len()).step_by(2).map(digits).collect()
}

#[test]
fn the_master_key_is_the_standards() {
    // IEEE 802.11i, annex H.4.
    let expected = [
        (
            "password",
            "IEEE",
            "f42c6fc52df0ebef9ebb4b90b38a5f902e83fe1b135a70e23aed762e9710a12e",
        ),
        (
            "ThisIsAPassword",
            "ThisIsASSID",
            "0dc0d6eb90555ed6419756b9a15ec3e3209b63df707dd508d14581f8982721af",
        ),
    ];
    for (password, name, key) in expected {
        assert_eq!(master(password, name.as_bytes()).unwrap()[..], unhex(key));
    }
    assert!(master("kort", b"nett").is_none());
    assert!(master("blåbærsyltetøy", b"nett").is_none());
    assert!(master(&"a".repeat(64), b"nett").is_none());
}

#[test]
fn keys_are_stretched_as_the_standard_does() {
    // IEEE 802.11i, annex H.3, the first case.
    let mut out = [0u8; 64];
    stretch(&[0x0b; 20], b"prefix", &[b"Hi There"], &mut out);
    let expected = "bcd4c650b30b9684951829e0d75f9d54b862175ed9f00606e17d8da35402ffee\
                    75df78c3d31e0f889f012120c0862beb67753e7439ae242edb8373698356cf5a";
    assert_eq!(out[..], unhex(expected));
}

const AP: [u8; 6] = [2, 0, 0, 0, 0, 9];
const ME: [u8; 6] = [2, 0, 0, 0, 0, 1];
const RSN: [u8; 22] = [
    48, 20, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 4, 1, 0, 0, 15, 172, 2, 0, 0,
];
const GROUP: Key = [0x47; 16];

/// The network's side, from the same standard.
struct Network {
    session: Option<Session>,
    nonce: [u8; 32],
    replay: u64,
}

impl Network {
    fn new() -> Self {
        Network {
            session: None,
            nonce: [0xa5; 32],
            replay: 0,
        }
    }

    fn message(&mut self, info: u16, data: &[u8]) -> Vec<u8> {
        self.replay += 1;
        let mut out = vec![0u8; HEAD];
        out[..2].copy_from_slice(&[2, KEYS]);
        out[LENGTH..LENGTH + 2].copy_from_slice(&((HEAD - 4 + data.len()) as u16).to_be_bytes());
        out[DESCRIPTOR] = RSN_KEYS;
        out[INFO..INFO + 2].copy_from_slice(&(info | AES_AND_SHA1 | ANSWERED).to_be_bytes());
        out[REPLAY..REPLAY + 8].copy_from_slice(&self.replay.to_be_bytes());
        out[NONCE..NONCE + 32].copy_from_slice(&self.nonce);
        out[65] = 7;
        out[DATA_LENGTH..DATA_LENGTH + 2].copy_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(data);
        if let Some(session) = &self.session {
            let made = sum(&session.checksum, &[&out]);
            out[CHECKSUM..CHECKSUM + 16].copy_from_slice(&made[..16]);
        }
        out
    }

    fn first(&mut self) -> Vec<u8> {
        self.session = None;
        self.message(PAIRWISE, &[])
    }

    /// Takes the second message in: whether whoever sent it knows the password.
    fn believes(&mut self, second: &[u8], master: Master) -> bool {
        let mut nonce = [0u8; 32];
        nonce.copy_from_slice(&second[NONCE..NONCE + 32]);
        let other = Handshake::new(master, (AP, ME), nonce, (&[], &[]));
        let session = other.session(&self.nonce);
        let good = fits(second, &session.checksum) && second[HEAD..] == RSN;
        self.session = Some(session);
        good
    }

    fn with_keys(&mut self, info: u16, rsn: &[u8], group: &Key) -> Vec<u8> {
        let mut data = rsn.to_vec();
        data.extend_from_slice(&[0xdd, 22, 0, 15, 172, 1, 2, 0]);
        data.extend_from_slice(group);
        data.push(0xdd);
        data.resize(data.len().next_multiple_of(8), 0);
        let mut wrapped = vec![0u8; data.len() + 8];
        let key = aes_kw::KekAes128::from(self.session.as_ref().unwrap().wrapping);
        key.wrap(&data, &mut wrapped).unwrap();
        self.message(info | CHECKED | SECURE | ENCRYPTED, &wrapped)
    }

    fn third(&mut self) -> Vec<u8> {
        self.with_keys(PAIRWISE | INSTALL, &RSN, &GROUP)
    }
}

fn machine(password: &str) -> Handshake {
    let master = master(password, b"Nett").unwrap();
    Handshake::new(master, (AP, ME), [0x5a; 32], (&RSN, &RSN))
}

#[test]
fn both_sides_come_to_the_same_keys() {
    let (mut network, mut me) = (Network::new(), machine("hemmelig1"));
    let mut out = [0u8; ANSWER];
    let Outcome::Send(length) = me.hear(&network.first(), &mut out) else {
        panic!("no answer to the first");
    };
    assert!(network.believes(&out[..length], master("hemmelig1", b"Nett").unwrap()));
    // The frame may be longer than its message.
    let mut third = network.third();
    third.extend_from_slice(&[0; 9]);
    let Outcome::Done(length, keys) = me.hear(&third, &mut out) else {
        panic!("no keys");
    };
    let session = network.session.clone().unwrap();
    assert!(fits(&out[..length], &session.checksum));
    assert_eq!(length, HEAD);
    assert!(keys.own == Some(session.traffic));
    let group = keys.group.unwrap();
    assert!(group.key == GROUP && group.number == 2 && group.count[0] == 7);
    // The third once more is answered, and gives no key to start anew. The very same
    // message again is not heard at all.
    assert_eq!(me.hear(&third, &mut out), Outcome::Ignored);
    let again = me.hear(&network.third(), &mut out);
    assert_eq!(again, Outcome::Done(HEAD, Keys::default()));
    // A new group key later.
    let new = network.with_keys(0, &[], &[0x48; 16]);
    let Outcome::Done(length, keys) = me.hear(&new, &mut out) else {
        panic!("no new group key");
    };
    assert!(fits(&out[..length], &session.checksum));
    assert!(keys.own.is_none() && keys.group.unwrap().key == [0x48; 16]);
}

#[test]
fn a_wrong_password_and_a_false_network_give_no_keys() {
    let (mut network, mut me) = (Network::new(), machine("feil passord"));
    let mut out = [0u8; ANSWER];
    let Outcome::Send(length) = me.hear(&network.first(), &mut out) else {
        panic!("no answer to the first");
    };
    assert!(!network.believes(&out[..length], master("hemmelig1", b"Nett").unwrap()));
    // One that does not know the password goes on all the same: it is not believed.
    assert_eq!(me.hear(&network.third(), &mut out), Outcome::Ignored);

    // One that offered something else in the open than under the checksum.
    let (mut network, mut me) = (Network::new(), machine("hemmelig1"));
    let Outcome::Send(length) = me.hear(&network.first(), &mut out) else {
        panic!("no answer to the first");
    };
    network.believes(&out[..length], master("hemmelig1", b"Nett").unwrap());
    let mut other = RSN;
    other[7] = 2;
    let third = network.with_keys(PAIRWISE | INSTALL, &other, &GROUP);
    assert_eq!(me.hear(&third, &mut out), Outcome::Lied);
}

#[test]
fn damaged_messages_are_passed_over() {
    let mut out = [0u8; ANSWER];
    let mut network = Network::new();
    let mut me = machine("hemmelig1");
    let first = network.first();
    let Outcome::Send(length) = me.hear(&first, &mut out) else {
        panic!("no answer to the first");
    };
    network.believes(&out[..length], master("hemmelig1", b"Nett").unwrap());
    let third = network.third();
    for length in 0..third.len() {
        assert_eq!(me.hear(&third[..length], &mut out), Outcome::Ignored);
    }
    for at in 0..third.len() {
        let mut changed = third.clone();
        changed[at] ^= 0x10;
        let keys = matches!(me.hear(&changed, &mut out), Outcome::Done(..));
        assert!(!keys, "byte {at} was changed and it was believed");
    }
    // None of that was in the way of the real one.
    assert!(matches!(me.hear(&third, &mut out), Outcome::Done(..)));
}
