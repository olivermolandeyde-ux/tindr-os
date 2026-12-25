// SPDX-License-Identifier: Apache-2.0

use std::vec;
use std::vec::Vec;

use super::rx::*;

fn put(buffer: &mut [u8], at: usize, group: u8, command: u8, data: &[u8]) -> usize {
    let length = 4 + data.len();
    buffer[at..at + 4].copy_from_slice(&(length as u32).to_le_bytes());
    buffer[at + 4..at + 8].copy_from_slice(&[command, group, 0, 0]);
    buffer[at + 8..at + 8 + data.len()].copy_from_slice(data);
    (at + 4 + length).next_multiple_of(64)
}

#[test]
fn a_buffer_is_read_message_by_message_and_never_past_its_end() {
    let mut buffer = vec![0u8; BUFFER];
    let next = put(&mut buffer, 0, 0, 1, &[0xfe, 0xca]);
    let next = put(&mut buffer, next, 5, 9, &[7; 100]);
    buffer[next..next + 4].copy_from_slice(&0x5555_0000_u32.to_le_bytes());
    let got: Vec<(u8, u8, usize)> = messages(&buffer)
        .map(|m| (m.group, m.command, m.data.len()))
        .collect();
    assert_eq!(got, [(0, 1, 2), (5, 9, 100)]);
    // A length that runs past the end, or none at all, ends the reading.
    let mut long = vec![0u8; BUFFER];
    long[..4].copy_from_slice(&0x3fff_u32.to_le_bytes());
    assert_eq!(messages(&long).count(), 0);
    assert_eq!(messages(&vec![0u8; BUFFER]).count(), 0);
    assert_eq!(messages(&[1, 2, 3]).count(), 0);
}

#[derive(Default)]
struct Fake {
    done: u16,
    used: Vec<u16>,
    given: Vec<(usize, u16)>,
    parts: Vec<usize>,
}

impl Shared for Fake {
    fn done(&mut self) -> u16 {
        self.done
    }
    fn used(&mut self, at: usize) -> (u16, bool) {
        (self.used[at], self.parts.contains(&at))
    }
    fn take(&mut self, number: u16, into: &mut [u8; BUFFER]) {
        into.fill(0);
        put(into, 0, 0, number as u8, &[]);
    }
    fn give(&mut self, at: usize, number: u16) {
        self.given.push((at, number));
    }
}

#[test]
fn used_buffers_are_heard_and_listed_again_and_strange_names_passed_over() {
    let mut card = Fake {
        used: vec![3, 0, 99, 1, 2, 4, 5, 6, 7, 8],
        ..Fake::default()
    };
    let mut receive = Receive::new(8);
    assert_eq!(receive.listed(), 8);
    let mut heard = Vec::new();
    assert!(!receive.poll(&mut card, &mut |m| heard.push(m.command)));
    card.done = 4;
    assert!(receive.poll(&mut card, &mut |m| heard.push(m.command)));
    assert_eq!(heard, [3, 1]);
    assert_eq!(card.given, [(8, 3), (9, 1)]);
    // Only whole groups of eight are told.
    assert_eq!(receive.listed(), 8);
    card.done = 10;
    assert!(receive.poll(&mut card, &mut |m| heard.push(m.command)));
    assert_eq!(heard, [3, 1, 2, 4, 5, 6, 7, 8]);
    assert_eq!(receive.listed(), 16);
}

#[test]
fn the_lists_go_round_and_a_part_of_a_message_is_not_heard() {
    let mut card = Fake {
        used: (0..RING).map(|i| (i % 8) as u16 + 1).collect(),
        parts: vec![1],
        ..Fake::default()
    };
    let mut receive = Receive::new(8);
    let mut heard = 0;
    // Three times round and a bit, a few at a time.
    for done in (7..).step_by(7).map(|d| d % RING).take(230) {
        card.done = done as u16;
        receive.poll(&mut card, &mut |_| heard += 1);
    }
    let taken = 230 * 7;
    assert_eq!(card.given.len(), taken);
    // Each time round, the part and the piece after it.
    assert_eq!(heard, taken - 2 * taken.div_ceil(RING));
    assert!(
        card.given
            .iter()
            .all(|&(at, n)| at < RING && (1..=8).contains(&n))
    );
    assert_eq!(receive.listed() as usize, (8 + taken) / 8 * 8 % RING);
}
