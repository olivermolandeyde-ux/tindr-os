// SPDX-License-Identifier: Apache-2.0

use std::vec::Vec;

use super::init::*;
use super::{Card, fw, pnvm};

const FIRMWARE: &[u8] =
    include_bytes!("../../../third_party/firmware/iwlwifi/iwlwifi-bz-b0-fm-c0-c107.ucode");
/// The extra data inside the firmware file.
fn extra() -> &'static [u8] {
    fw::parse(FIRMWARE).unwrap().extra
}

fn first_name() -> [u32; 3] {
    let file = extra();
    let mut at = 0;
    loop {
        let word = |i: usize| u32::from_le_bytes(file[i..i + 4].try_into().unwrap());
        if word(at) == 64 {
            return [word(at + 8), word(at + 12), word(at + 16)];
        }
        at = (at + 8 + word(at + 4) as usize).next_multiple_of(4);
    }
}

#[test]
fn the_part_for_this_chip_and_radio_is_found_in_the_real_file() {
    let file = extra();
    let name = first_name();
    let found = pnvm::find(file, name, 0x46, 0x112).expect("the laptop's part");
    assert_eq!(found.all().len(), 2);
    assert_eq!(found.all()[0].len(), 1656);
    assert!(found.all()[1].len() > 4000);
    assert!(pnvm::find(file, name, 0x46, 0x999).is_none());
    assert!(pnvm::find(file, [name[0], 7, 7], 0x46, 0x112).is_none());
    assert!(pnvm::find(&[], name, 0x46, 0x112).is_none());
}

#[test]
fn a_broken_extra_file_is_never_read_past_its_end() {
    let file = extra();
    let name = first_name();
    let mut copy: Vec<u8> = file[..12000].to_vec();
    let mut state = 0x1234_5678_u32;
    for _ in 0..3000 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let at = state as usize % copy.len();
        let old = copy[at];
        copy[at] = (state >> 24) as u8;
        let _ = pnvm::find(&copy, name, 0x46, 0x112);
        let _ = pnvm::find(&copy[..at], name, 0x46, 0x112);
        copy[at] = old;
    }
}

#[test]
fn the_first_message_is_read() {
    let mut data = [0u8; 152];
    data[..2].copy_from_slice(&ALIVE_OK.to_le_bytes());
    data[20..24].copy_from_slice(&0x0080_1000_u32.to_le_bytes());
    data[108..112].copy_from_slice(&0xc040_2000_u32.to_le_bytes());
    data[116..128].copy_from_slice(&[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
    let said = alive(&data).unwrap();
    assert_eq!(
        said,
        Alive {
            status: 0xcafe,
            name: [1, 2, 3],
            lower_errors: 0x0080_1000,
            upper_errors: 0x0040_2000,
        }
    );
    assert!(alive(&data[..100]).is_none());
}

/// Remembers what was written, and counts up what is read from memory.
#[derive(Default)]
struct Notes {
    written: Vec<(u32, u32)>,
    read: u32,
}

impl Card for Notes {
    fn read(&mut self, _: u32) -> u32 {
        self.read += 1;
        self.read
    }
    fn write(&mut self, at: u32, value: u32) {
        self.written.push((at, value));
    }
    fn now_us(&mut self) -> u64 {
        0
    }
    fn wait_us(&mut self, _: u64) {}
}

#[test]
fn the_card_is_told_of_the_extra_file_and_its_memory_read() {
    let mut card = Notes::default();
    kick_pnvm(&mut card);
    assert_eq!(card.written, [(0x444, 0x03d0_5c04), (0x44c, 1 << 20)]);
    card.written.clear();
    let mut words = [0u32; 3];
    read_memory(&mut card, 0x1000, &mut words);
    assert_eq!((card.written, words), ([(0x40c, 0x1000)].into(), [1, 2, 3]));
    let place = pnvm_place(0x1_2345_6000, 8832);
    assert_eq!(place[..8], 0x1_2345_6000_u64.to_le_bytes());
    assert_eq!(place[8..], [0x80, 0x22, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn the_radio_set_up_is_what_the_firmware_file_says() {
    let firmware = fw::parse(FIRMWARE).unwrap();
    let data = radio_data(&firmware);
    assert_eq!(data[..4], [0x18, 0x00, 0x33, 0x00]);
    assert_eq!(data[4..8], [0xff, 0x3f, 0x35, 0x3d]);
    assert_eq!(data[8..12], [0xaf, 0x52, 0x22, 0x38]);
    assert!(data[12..].iter().all(|&b| b == 0));
}
