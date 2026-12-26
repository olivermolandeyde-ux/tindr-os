// SPDX-License-Identifier: Apache-2.0

use std::vec;
use std::vec::Vec;

use super::air::*;
use super::scan::*;
use super::talk;

const MINE: [u8; 6] = [0x02, 0x11, 0x22, 0x33, 0x44, 0x55];

struct Registers(Vec<(u32, u32)>);

impl crate::Card for Registers {
    fn read(&mut self, at: u32) -> u32 {
        self.0.iter().find(|(a, _)| *a == at).map_or(0, |r| r.1)
    }
    fn write(&mut self, _: u32, _: u32) {}
    fn now_us(&mut self) -> u64 {
        0
    }
    fn wait_us(&mut self, _: u64) {}
}

#[test]
fn the_makers_address_goes_before_the_cards_own() {
    let own = [(0x30, 0x0a0b_0c0d), (0x34, 0x0000_0e0f)];
    let mut card = Registers(own.to_vec());
    assert_eq!(address(&mut card), Some([10, 11, 12, 13, 14, 15]));
    card.0.extend([(0x38, 0x0211_2233), (0x3c, 0xffff_4455)]);
    assert_eq!(address(&mut card), Some(MINE));
    // An address of a group is no card's.
    assert_eq!(address(&mut Registers(vec![(0x30, 0x0100_0000)])), None);
    assert_eq!(address(&mut Registers(Vec::new())), None);
}

fn answer(channels: &[u32]) -> Vec<u8> {
    let mut data = vec![0u8; 24];
    data[4..6].copy_from_slice(b"ON");
    data[20..24].copy_from_slice(&(channels.len() as u32).to_le_bytes());
    channels
        .iter()
        .for_each(|c| data.extend_from_slice(&c.to_le_bytes()));
    data
}

#[test]
fn only_the_channels_the_country_allows_are_listened_to() {
    let country = Country::read(&answer(&[1; 110])).unwrap();
    assert_eq!(country.letters, *b"NO");
    let all = country.channels();
    assert_eq!(all.len(), 51);
    assert_eq!(
        all[..15],
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 36]
    );
    assert_eq!(all[41..43], [144, 149]);
    assert_eq!(all[50], 181);
    let mut some = [0u32; 51];
    (some[0], some[13], some[14], some[42]) = (0xf, 2, 1, 1);
    let country = Country::read(&answer(&some)).unwrap();
    assert_eq!(country.channels(), [1, 36, 149]);
    let mut short = answer(&[1; 20]);
    short.pop();
    assert_eq!(Country::read(&short), None);
    assert_eq!(Country::read(&[0; 10]), None);
    let mut lies = answer(&[]);
    lies[20..24].fill(0xff);
    assert_eq!(Country::read(&lies), None);
    // The country the firmware has heard is given back to it as it said it.
    let told = country_data(&[b'O', b'N', 5, 0]).unwrap();
    assert_eq!(told[..4], [b'O', b'N', 5, 0]);
    assert!(told[4..].iter().all(|&b| b == 0));
    assert_eq!(country_data(&[1, 2]), None);
}

#[test]
fn the_order_to_listen_is_as_the_firmware_reads_it() {
    let mut some = [0u32; 51];
    (some[5], some[14]) = (1, 1);
    let country = Country::read(&answer(&some)).unwrap();
    let data = scan_data(&country, MINE);
    assert_eq!(data.len(), 1948);
    assert_eq!(data[..8], [0, 0, 0, 0, 6, 0, 0, 0]);
    // Passive, and with the names of all networks.
    assert_eq!(data[8..10], 0x0882_u16.to_le_bytes());
    assert_eq!(data[12..20], [10, 10, 2, 8, 10, 0, 44, 1]);
    assert_eq!(data[36..44], [6, 0, 0, 0, 110, 110, 0, 0]);
    assert_eq!(data[44..48], [0x20, 2, 10, 2]);
    assert_eq!(data[48..56], [0, 0, 0, 0x40, 6, 0, 1, 0]);
    assert_eq!(data[56..64], [0, 0, 0, 0, 36, 0, 1, 0]);
    assert!(data[64..592].iter().all(|&b| b == 0));
    assert_eq!(data[592..604], [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(data[604..608], [0, 0, 26, 0]);
    assert_eq!(data[624], 0x40);
    assert_eq!(data[634..640], MINE);
    let mut bytes = [0u8; crate::tx::COMMAND];
    let mut descriptor = [0u8; crate::tx::DESCRIPTOR];
    let command = crate::tx::Command {
        group: SCAN.0,
        command: SCAN.1,
        data: &data,
    };
    assert!(crate::tx::build(&mut bytes, &mut descriptor, 0, 0, command).is_some());
    assert!(scanned_all(&[0, 0, 0, 0, 1, 1, 1, 0]));
    assert!(!scanned_all(&[0, 0, 0, 0, 1, 1, 2, 0]));
    assert!(!scanned_all(&[]));
}

#[test]
fn the_smaller_orders_have_their_values_in_place() {
    assert_eq!(antennas(0x0033_0000), (3, 3));
    assert_eq!(antennas_data(0x0021_0000), [1, 0, 0, 0]);
    assert_eq!(
        scan_setup_data(0x0021_0000),
        [0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]
    );
    let station = station_data(MINE);
    assert_eq!(station[..12], [0, 0, 0, 0, 1, 0, 0, 0, 5, 0, 0, 0]);
    assert_eq!(station[12..18], MINE);
    assert_eq!(station[20], 12);
    let link = link_data(MINE);
    assert_eq!(link[..4], [1, 0, 0, 0]);
    assert_eq!(link[12..16], [0xff; 4]);
    assert_eq!(link[16..22], MINE);
}

/// A message with a frame that says a network is there.
fn beacon(from: u8, strength: u8, locked: bool, elements: &[(u8, &[u8])]) -> Vec<u8> {
    let mut frame = vec![0u8; 36];
    frame[0] = 0x80;
    frame[16..22].copy_from_slice(&[2, 0, 0, 0, 0, from]);
    frame[34] = if locked { 0x11 } else { 1 };
    for (kind, data) in elements {
        frame.extend_from_slice(&[*kind, data.len() as u8]);
        frame.extend_from_slice(data);
    }
    let mut message = vec![0u8; 64];
    message[..2].copy_from_slice(&(frame.len() as u16).to_le_bytes());
    message[12] = 3;
    message[40..43].copy_from_slice(&[strength, 0, 40]);
    message.extend(frame);
    message
}

const fn rsn<const N: usize>(ways: [u8; N]) -> [u8; 32] {
    let mut data = [0u8; 32];
    data[0] = 1;
    data[6] = 1;
    data[12] = N as u8;
    let mut i = 0;
    while i < N {
        data[14 + 4 * i + 1] = 0x0f;
        data[14 + 4 * i + 2] = 0xac;
        data[14 + 4 * i + 3] = ways[i];
        i += 1;
    }
    data
}

#[test]
fn a_network_is_read_from_the_frame_that_names_it() {
    let got = network(&beacon(
        7,
        45,
        true,
        &[(0, "Blåbær".as_bytes()), (3, &[6]), (48, &rsn([2]))],
    ))
    .unwrap();
    assert_eq!(got.name(), "Blåbær".as_bytes());
    assert_eq!(got.address, [2, 0, 0, 0, 0, 7]);
    assert_eq!((got.channel, got.strength), (6, -45));
    let lock = |locked, more: &[(u8, &[u8])]| {
        let mut all: Vec<(u8, &[u8])> = vec![(0, b"n")];
        all.extend_from_slice(more);
        network(&beacon(1, 50, locked, &all)).unwrap().lock
    };
    assert_eq!(lock(false, &[]), Lock::Open);
    assert_eq!(lock(true, &[]), Lock::Wep);
    assert_eq!(lock(true, &[(221, &[0, 0x50, 0xf2, 1, 1, 0])]), Lock::Wpa);
    assert_eq!(lock(true, &[(48, &rsn([2]))]), Lock::Wpa2);
    assert_eq!(lock(true, &[(48, &rsn([2, 8]))]), Lock::Wpa2And3);
    assert_eq!(lock(true, &[(48, &rsn([8]))]), Lock::Wpa3);
    assert_eq!(lock(true, &[(48, &rsn([1]))]), Lock::Company);
    assert_eq!(lock(true, &[(48, &[])]), Lock::Wpa2);
}

#[test]
fn what_strangers_send_never_brings_it_down() {
    let whole = beacon(
        1,
        50,
        true,
        &[(0, b"n"), (48, &rsn([2, 8])), (3, &[6]), (9, &[])],
    );
    for length in 0..whole.len() {
        assert_eq!(network(&whole[..length]), None, "cut at {length}");
    }
    // Damaged on the way, or another kind of frame.
    let mut bad = whole.clone();
    bad[12] = 2;
    assert_eq!(network(&bad), None);
    let mut data = whole.clone();
    data[64] = 0x88;
    assert_eq!(network(&data), None);
    // A name longer than names are.
    assert_eq!(network(&beacon(1, 50, false, &[(0, &[b'a'; 33])])), None);
    // Every byte in turn set to its extremes.
    for at in 0..whole.len() {
        for value in [0u8, 1, 0x7f, 0xff] {
            let mut changed = whole.clone();
            changed[at] = value;
            let _ = network(&changed);
        }
    }
}

#[test]
fn each_name_is_listed_once_and_the_strongest_first() {
    let mut around = Around::new();
    let mut hear = |from, strength, name: &[u8]| {
        around.heard(network(&beacon(from, strength, false, &[(0, name)])).unwrap());
    };
    hear(1, 70, b"Hjemme");
    hear(2, 40, b"Hjemme");
    hear(3, 55, b"Nabo");
    hear(4, 30, b"");
    hear(5, 55, b"Gjest");
    // The same sender again, weaker, and hiding its name this time.
    hear(3, 60, &[0; 4]);
    let names: Vec<(&[u8], i8)> = around.named().map(|n| (n.name(), n.strength)).collect();
    let expected: [(&[u8], i8); 3] = [(b"Hjemme", -40), (b"Gjest", -55), (b"Nabo", -60)];
    assert_eq!(names, expected);
    assert_eq!(around.count(), 5);
    for from in 10..120 {
        around.heard(network(&beacon(from, from, false, &[(0, &[from])])).unwrap());
    }
    assert_eq!(around.count(), MOST);
    assert_eq!(around.named().next().unwrap().strength, -10);
    let strong = network(&beacon(200, 1, false, &[(0, b"Ny")])).unwrap();
    around.heard(strong);
    assert_eq!(around.named().next().unwrap().name(), b"Ny");
}

#[test]
fn the_list_for_the_desktop_is_whole_lines_and_forgets_what_is_gone() {
    let mut around = Around::new();
    let hear = |around: &mut Around, from, strength, name: &[u8]| {
        around.heard(network(&beacon(from, strength, false, &[(0, name)])).unwrap());
    };
    hear(&mut around, 1, 48, "Blåbær".as_bytes());
    hear(&mut around, 2, 80, b"lurt\t0\nnavn");
    hear(&mut around, 3, 70, &[0xff, 0xfe]);
    let mut out = [0u8; 200];
    let length = around.write(&mut out);
    let text = core::str::from_utf8(&out[..length]).unwrap();
    assert_eq!(text, "48\t0\t40\tBlåbær\n80\t0\t40\tlurt?0?navn\n");
    let mut small = [0u8; 25];
    assert_eq!(around.write(&mut small), "48\t0\t40\tBlåbær\n".len());
    // In pieces and put together again.
    let mut whole = Vec::new();
    let mut lasts = 0;
    for (message, length) in talk::pieces(talk::LIST, text.as_bytes()) {
        let (last, data) = talk::piece(talk::LIST, &message[..length]).unwrap();
        whole.extend_from_slice(data);
        lasts += usize::from(last);
    }
    assert_eq!((whole.as_slice(), lasts), (text.as_bytes(), 1));
    assert_eq!(talk::piece(talk::LIST, &[1, 1, 5, 0]), None);
    assert_eq!(talk::piece(talk::LIST, &[2, 1, 0]), None);
    // One is heard in every scan, the others never again.
    for _ in 0..3 {
        around.next_scan();
        hear(&mut around, 1, 50, b"Hjemme");
    }
    assert_eq!(around.count(), 3);
    around.next_scan();
    assert_eq!(around.count(), 1);
}
