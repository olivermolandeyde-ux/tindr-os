// SPDX-License-Identifier: Apache-2.0

use std::vec;
use std::vec::Vec;

use super::air::*;
use super::join::*;

const ME: [u8; 6] = [2, 0x11, 0x22, 0x33, 0x44, 0x55];
const AP: [u8; 6] = [2, 0, 0, 0, 0, 7];

/// A message with `frame` in it, as the firmware hands it on.
fn message(frame: &[u8], status: u32) -> Vec<u8> {
    let mut message = vec![0u8; 64];
    message[..2].copy_from_slice(&(frame.len() as u16).to_le_bytes());
    message[12..16].copy_from_slice(&(status | 3).to_le_bytes());
    message[40..43].copy_from_slice(&[48, 0, 100]);
    message.extend_from_slice(frame);
    message
}

fn home(cipher_for_all: u8) -> Network {
    let mut frame = vec![0u8; 36];
    frame[0] = 0x80;
    frame[16..22].copy_from_slice(&AP);
    frame[32..36].copy_from_slice(&[100, 0, 0x11, 0]);
    let mut rsn = ASKED;
    rsn[7] = cipher_for_all;
    frame.extend_from_slice(&[0, 6]);
    frame.extend_from_slice(b"Hjemme");
    frame.extend_from_slice(&[1, 8, 0x8c, 18, 0x98, 36, 0xb0, 72, 96, 108]);
    frame.extend_from_slice(&[5, 4, 0, 3, 0, 0]);
    frame.extend_from_slice(&rsn);
    network(&message(&frame, 0)).unwrap()
}

#[test]
fn what_is_needed_to_join_is_read_from_the_beacon() {
    let home_net = home(4);
    assert!(home_net.joinable());
    assert_eq!((home_net.interval, home_net.dtim), (100, 3));
    assert_eq!(home_net.offered(), ASKED);
    // The old cipher for all is not one to join with.
    assert!(!home(2).joinable());
    let rates = rates_data(&home_net, 3);
    // Who, where, four bytes on the way, two on what, the old speeds, two streams at
    // three widths, and two limits. The firmware stops at any other length.
    assert_eq!(rates.len(), 4 + 4 + 4 + 2 + 2 + 2 * 3 * 4 + 2 + 2);
    assert_eq!(rates[..12], [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0]);
    assert_eq!(rates[14..16], 0x0ff0_u16.to_le_bytes());
}

#[test]
fn the_orders_to_join_are_as_the_firmware_reads_them() {
    let net = home(4);
    let channel = channel_data(&net);
    assert_eq!(
        channel[..16],
        [0, 0, 0, 0, 1, 0, 0, 0, 100, 0, 0, 0, 0, 0, 0, 0]
    );
    // The channel is given while the link is off, and only then is it turned on.
    let link = link_data(&net, ME, Step::Tuned);
    assert_eq!(link[..4], [2, 0, 0, 0]);
    assert_eq!((link[12], link[24], link[28]), (0, 2, 0));
    let link = link_data(&net, ME, Step::On);
    assert_eq!((link[12], link[24], link[28]), (0, 1, 1));
    assert_eq!(link[16..22], ME);
    let link = link_data(&net, ME, Step::Joined);
    assert_eq!((link[24], link[28]), (0x1a, 1));
    assert_eq!(link[68..76], [15, 0, 0xff, 3, 3, 2, 0, 0]);
    assert_eq!(link[136..144], [100, 0, 0, 0, 44, 1, 0, 0]);
    let peer = peer_data(&net, 5, false);
    assert_eq!((peer[4], peer[28], peer[36]), (1, 5, 1));
    assert_eq!((&peer[8..14], &peer[16..22]), (&AP[..], &AP[..]));
    assert_eq!(peer_data(&net, 5, true)[36], 0);
    let queue_order = queue_data(ABOUT, 0x1000, 0x2000);
    assert_eq!(
        (queue_order[4], queue_order[8], queue_order[16]),
        (1, 15, 4)
    );
    assert_eq!(
        queue_order[20..36],
        [0, 0x20, 0, 0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(queue(&[2, 0, 0, 0, 9, 0, 0, 0]), Some((2, 9)));
    assert_eq!(queue(&[0, 0, 0, 0, 0, 0, 0, 0]), None);
    assert_eq!(queue(&[1, 0]), None);
    let station = station_data(ME, 5, false);
    assert_eq!((station[4], station[20], station[36]), (2, 4, 1));
    assert_eq!((station[40], station[44]), (5, 32));
    assert_eq!(station_data(ME, 5, true)[44], 0);
    let key = key_data(&[9; 16], Some((2, [7; 8])));
    assert_eq!((key[0], key[4], key[8], key[12]), (1, 1, 2, 0x4a));
    assert_eq!((key[16], key[64], key[72]), (9, 7, 0));
    assert_eq!(key_data(&[9; 16], None)[12], 2);
    assert!(stays(&[0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]));
    assert!(!stays(&[0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert!(!stays(&[1; 12]));
}

#[test]
fn the_two_questions_and_their_answers() {
    let net = home(4);
    let mut out = [0u8; 256];
    let length = knock(&net, ME, &mut out).unwrap();
    assert_eq!(length, 30);
    assert_eq!(out[0], 0xb0);
    assert_eq!(
        (&out[4..10], &out[10..16], &out[16..22]),
        (&AP[..], &ME[..], &AP[..])
    );
    assert_eq!(out[24..30], [0, 0, 1, 0, 0, 0]);
    let length = ask(&net, ME, &mut out).unwrap();
    let mut expected = vec![0x11, 0, 10, 0, 0, 6];
    expected.extend_from_slice(b"Hjemme");
    expected.extend_from_slice(&[1, 8, 0x8c, 18, 0x98, 36, 0xb0, 72, 96, 108]);
    expected.extend_from_slice(&ASKED);
    assert_eq!(out[24..length], expected);

    let reply = |kind: u8, to: [u8; 6], body: &[u8]| {
        let mut frame = vec![0u8; 24];
        frame[0] = kind;
        frame[4..10].copy_from_slice(&to);
        frame[10..16].copy_from_slice(&AP);
        frame.extend_from_slice(body);
        message(&frame, 0)
    };
    let answered = |m: &[u8]| match heard(m, AP, ME, false) {
        Some(Heard::Answer(answer)) => Some(answer),
        _ => None,
    };
    let yes = reply(0xb0, ME, &[0, 0, 2, 0, 0, 0]);
    assert_eq!(answered(&yes), Some(Answer::Knock(0)));
    let named = reply(0x10, ME, &[0x11, 0, 0, 0, 5, 0xc0]);
    assert_eq!(answered(&named), Some(Answer::Ask(0, 5)));
    assert_eq!(answered(&reply(0xc0, ME, &[15, 0])), Some(Answer::Out(15)));
    // To another machine, or from another network.
    assert_eq!(answered(&reply(0xb0, [2; 6], &[0, 0, 2, 0, 0, 0])), None);
    assert_eq!(heard(&yes, [4; 6], ME, false), None);
    for length in 0..yes.len() {
        assert_eq!(heard(&yes[..length], AP, ME, false), None);
    }
}

#[test]
fn data_goes_out_and_comes_in_and_only_decrypted_once_there_are_keys() {
    let mut out = [0u8; 256];
    let length = data(AP, ME, [9; 6], b"\x08\x00hei", &mut out).unwrap();
    assert_eq!(out[..2], [0x08, 1]);
    assert_eq!(
        (&out[4..10], &out[10..16], &out[16..22]),
        (&AP[..], &ME[..], &[9u8; 6][..])
    );
    assert_eq!(&out[24..length], b"\xaa\xaa\x03\x00\x00\x00\x08\x00hei");

    let from_network = |kind: u8, flags: u8, before: &[u8], after: &[u8]| {
        let mut frame = vec![0u8; 24];
        frame[..2].copy_from_slice(&[kind, 2 | flags]);
        frame[4..10].copy_from_slice(&ME);
        frame[10..16].copy_from_slice(&AP);
        frame[16..22].fill(9);
        frame.extend_from_slice(before);
        frame.extend_from_slice(b"\xaa\xaa\x03\x00\x00\x00\x08\x00hei");
        frame.extend_from_slice(after);
        frame
    };
    let expected = |count| {
        Some(Heard::Data(Data {
            to: ME,
            from: [9; 6],
            data: b"\x08\x00hei",
            count,
        }))
    };
    let plain = message(&from_network(0x08, 0, &[], &[]), 0);
    assert_eq!(heard(&plain, AP, ME, false), expected(None));
    assert_eq!(heard(&plain, AP, ME, true), None, "taken unencrypted");
    // Encrypted: the count before it, the checksum after, and the card's word on both.
    let good = 1 << 11 | 1 << 6 | 2 << 8;
    let mut locked = message(
        &from_network(0x08, 0x40, &[1, 2, 0, 0x20, 3, 4, 5, 6], &[2; 8]),
        good,
    );
    locked[2] = 4 << 4;
    assert_eq!(
        heard(&locked, AP, ME, true),
        expected(Some(0x0605_0403_0201))
    );
    locked[12] = 3;
    assert_eq!(heard(&locked, AP, ME, true), None, "checksum was wrong");
    // With a word on how much it hurries, filled up to a whole word.
    // right before the data.
    let before = [7, 0, 1, 0, 0, 0x20, 0, 0, 0, 0, 0xee, 0xee];
    let mut hurried = message(&from_network(0x88, 0x40, &before, &[]), good);
    hurried[3] = 0x20;
    assert_eq!(heard(&hurried, AP, ME, true), expected(Some(1)));
    // What could not be read is told of, but not what is somebody else's.
    let raw = message(&from_network(0x08, 0x40, &[0; 8], &[]), 5 << 8);
    assert_eq!(unread(&raw, AP), Some(0x4208_0000 | 5 << 8 | 3));
    assert_eq!(unread(&raw, [4; 6]), None);
    // In pieces, and cut off anywhere.
    let mut piece = from_network(0x08, 0, &[], &[]);
    piece[1] |= 4;
    assert_eq!(heard(&message(&piece, 0), AP, ME, false), None);
    for length in 0..hurried.len() {
        let _ = heard(&hurried[..length], AP, ME, true);
    }
}

#[test]
fn a_frame_and_its_descriptor_are_as_the_card_reads_them() {
    let mut bytes = [0xaa_u8; 256];
    let mut descriptor = [0xaa_u8; crate::tx::DESCRIPTOR];
    let frame: Vec<u8> = (0..60).collect();
    let length = send(
        &mut bytes,
        &mut descriptor,
        0x4000,
        (3, 0x85),
        &frame,
        false,
    )
    .unwrap();
    assert_eq!(length, 92);
    assert_eq!(bytes[..12], [0x1c, 0, 0x85, 3, 60, 0, 6, 0, 0, 12, 0, 0]);
    assert!(bytes[12..32].iter().all(|&b| b == 0));
    assert_eq!(bytes[32..92], frame);
    assert_eq!(descriptor[..12], [3, 0, 20, 0, 0, 0x40, 0, 0, 0, 0, 0, 0]);
    assert_eq!(descriptor[12..22], [36, 0, 0x14, 0x40, 0, 0, 0, 0, 0, 0]);
    assert_eq!(descriptor[22..32], [36, 0, 0x38, 0x40, 0, 0, 0, 0, 0, 0]);
    assert!(descriptor[32..].iter().all(|&b| b == 0));
    send(&mut bytes, &mut descriptor, 0, (3, 0), &frame, true).unwrap();
    assert_eq!(bytes[6..8], [0, 0]);
    // Its header says that it is encrypted, and is otherwise as it was.
    assert_eq!((bytes[33], frame[1]), (0x41, 1));
    assert_eq!(bytes[34..92], frame[2..]);
    let mut sent = [0u8; 44];
    sent[40] = 1;
    assert_eq!(arrived(&sent), Some((true, 1)));
    sent[40] = 0x83;
    assert_eq!(arrived(&sent), Some((false, 0x83)));
    assert_eq!(arrived(&sent[..40]), None);
}

/// The driver may use 8 MiB, and the card's memory is laid out twice: anew while the
/// card still uses the old. All of it must go in half, in pieces of 1 MiB.
#[test]
fn all_the_card_needs_goes_twice_in_what_the_driver_may_have() {
    const PIECE: usize = 1 << 20;
    let file =
        include_bytes!("../../../third_party/firmware/iwlwifi/iwlwifi-bz-b0-fm-c0-c107.ucode");
    let firmware = crate::fw::parse(file).unwrap();
    let mut wanted: Vec<usize> = firmware.sections().iter().map(|s| s.data.len()).collect();
    wanted.push(firmware.loader.len());
    wanted.push(512 * 16);
    wanted.extend([4096; 64]);
    // The small areas, the command ring and its pages.
    wanted.extend([4096; 6]);
    wanted.extend([256 << crate::boot::COMMANDS_LOG2, 16 * crate::tx::COMMAND]);
    // The extra data, and the two queues.
    wanted.push(firmware.extra.len());
    for slot in [512, 2048] {
        wanted.extend([ROOM * crate::tx::DESCRIPTOR, LENGTHS, ROOM * slot]);
    }
    let (mut pieces, mut used) = (1, 0);
    for bytes in wanted {
        let size = bytes.max(1).next_multiple_of(4096);
        assert!(size <= PIECE, "{size}");
        if used + size > PIECE {
            (pieces, used) = (pieces + 1, 0);
        }
        used += size;
    }
    assert!(pieces <= 4, "{pieces} pieces");
}
