// SPDX-License-Identifier: Apache-2.0
//! The start of the card: its real firmware file, and a pretend card that runs when it
//! has been told everything.

use std::collections::BTreeMap;
use std::vec::Vec;

use super::boot::*;
use super::fw::{self, Part};
use super::*;

const FILE: &[u8] =
    include_bytes!("../../../third_party/firmware/iwlwifi/iwlwifi-bz-b0-fm-c0-c107.ucode");

#[test]
fn the_cards_own_firmware_is_read() {
    let firmware = fw::parse(FILE).expect("the file");
    assert_eq!(firmware.loader.len(), 13944);
    assert_eq!(firmware.paging, 630_784);
    assert_eq!(firmware.errors, (0x2f_74a0, 0x25_5190));
    assert_eq!(firmware.sections().len(), 70);
    let count = |part| {
        firmware
            .sections()
            .iter()
            .filter(|s| s.part == part)
            .count()
    };
    assert_eq!(
        (count(Part::Lower), count(Part::Upper), count(Part::Paged)),
        (29, 20, 21)
    );
    assert!(firmware.sections().iter().all(|s| s.data.len() <= 32768));
}

#[test]
fn a_broken_file_is_refused_and_never_read_past_its_end() {
    assert!(matches!(fw::parse(&[]), Err(fw::Error::NotFirmware)));
    for cut in [88, 89, 95, 1000, 4096, FILE.len() - 1] {
        assert!(fw::parse(&FILE[..cut]).is_err(), "{cut}");
    }
    let mut state = 0x1234_5678_u32;
    let mut copy: Vec<u8> = FILE[..4096].to_vec();
    for _ in 0..4000 {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let at = state as usize % copy.len();
        let old = copy[at];
        copy[at] = (state >> 24) as u8;
        let _ = fw::parse(&copy);
        copy[at] = old;
    }
}

#[test]
fn the_card_is_told_where_each_section_is() {
    let firmware = fw::parse(FILE).unwrap();
    let placed: Vec<u64> = (0..firmware.sections().len() as u64)
        .map(|i| 0x10_0000 + i * 0x8000)
        .collect();
    let mut area = [0u8; SCRATCH];
    scratch(&mut area, 0x460, 0xabc000, &firmware, &placed).unwrap();
    let word = |at: usize| u64::from_le_bytes(area[at..at + 8].try_into().unwrap());
    assert_eq!(area[0..2], [0x60, 0x04]);
    assert_eq!(word(48), 0xabc000);
    // The first section of the file is the lower processor's first.
    assert_eq!(word(124 + 512), placed[0]);
    let upper = firmware
        .sections()
        .iter()
        .position(|s| s.part == Part::Upper);
    assert_eq!(word(124), placed[upper.unwrap()]);
    let paged = firmware
        .sections()
        .iter()
        .position(|s| s.part == Part::Paged);
    assert_eq!(word(124 + 1024), placed[paged.unwrap()]);
    assert_eq!(SCRATCH_USED, 1660);
    let mut told = [0u8; CONTEXT];
    let at = Places {
        scratch: 0x1000,
        info: 0x2000,
        used_buffers: 0x3000,
        receive_status: 0x4000,
        commands: 0x5000,
    };
    context(&mut told, at);
    // The whole context, written out field by field from the card's layout.
    let mut wanted = Vec::new();
    wanted.extend_from_slice(&[0; 8]); // version, size, config
    for address in [0x2000_u64, 0x4000, 0x2800, 0x2c00, 0] {
        // notes, receive status, two tail positions, no head positions
        wanted.extend_from_slice(&address.to_le_bytes());
    }
    wanted.extend_from_slice(&[0; 4]); // sizes of the index arrays
    for address in [0x5000_u64, 0x3000] {
        wanted.extend_from_slice(&address.to_le_bytes());
    }
    wanted.extend_from_slice(&[4, 0, 9, 0]); // queue sizes
    wanted.extend_from_slice(&[0; 16]); // vectors, header sizes, flags
    wanted.extend_from_slice(&0x1000_u64.to_le_bytes());
    wanted.extend_from_slice(&SCRATCH_USED.to_le_bytes());
    wanted.extend_from_slice(&[0; 4]);
    assert_eq!(wanted.len(), CONTEXT);
    assert_eq!(told[..], wanted[..]);
}

#[derive(Default)]
struct Card_ {
    registers: BTreeMap<u32, u32>,
    now: u64,
    answers: bool,
    /// Set among the causes together with "it runs".
    also: u32,
    /// Runs only after this many reads with no wait between them.
    fetching: Option<u32>,
}

impl Card for Card_ {
    fn read(&mut self, at: u32) -> u32 {
        if let Some(left) = &mut self.fetching
            && self
                .registers
                .get(&0x024)
                .is_some_and(|c| c & (1 << 7) != 0)
        {
            *left -= 1;
            if *left == 0 {
                self.fetching = None;
                self.registers.insert(0x2808, 1);
            }
        }
        *self.registers.get(&at).unwrap_or(&0)
    }
    fn write(&mut self, at: u32, value: u32) {
        let mut value = value;
        if [0x008, 0x2800, 0x2808].contains(&at) {
            // Causes are cleared by writing them.
            value = self.read(at) & !value;
        }
        if at == 0x024 {
            if value & (1 << 6) != 0 {
                value |= 1 << 20;
            }
            // It starts when the bit is set, not because it stands there.
            if value & !self.read(at) & (1 << 7) != 0 {
                let told = self.read(0x118) == 0x5000_0000
                    && self.read(0x11c) == 1
                    && self.read(0x120) == 0x6000_0000
                    && self.read(0x128) == 13944
                    && self.read(0x000) & 2 != 0;
                if told && self.answers {
                    // Where it says so follows from what it was told of its signals.
                    let own = self.read(0x44c) == 1 << 25;
                    let causes = 1 | self.also;
                    self.registers
                        .insert(if own { 0x2808 } else { 0x008 }, causes);
                }
            }
        }
        if at == 0x024 && value & (1 << 29) != 0 {
            value |= 1 << 28;
        }
        if at == 0x130 && value == 3 && self.answers {
            let own = self.read(0x2808);
            self.registers.insert(0x2808, own | 1 << 2);
        }
        self.registers.insert(at, value);
    }
    fn now_us(&mut self) -> u64 {
        self.now += 1;
        self.now
    }
    fn wait_us(&mut self, us: u64) {
        self.now += us;
        if self
            .registers
            .get(&0x024)
            .is_some_and(|c| c & (1 << 7) != 0)
        {
            // The machine slept: what was being fetched came too late.
            self.fetching = None;
        }
    }
}

#[test]
fn the_card_runs_when_it_is_told_everything_and_silence_is_said() {
    let launch = Launch {
        context: 0x1_5000_0000,
        loader: 0x6000_0000,
        loader_length: 13944,
        buffers: 70,
    };
    let mut card = Card_ {
        answers: true,
        ..Card_::default()
    };
    assert!(start(&mut card, launch, Signals::One).alive);
    // The card was told that this system has it, and to leave L0s alone.
    assert_ne!(card.read(0x088) & 1 << 5, 0);
    assert_ne!(card.read(0x03c) & 2, 0);
    assert_eq!(card.read(0x444), 0x03d0_5c00);
    assert_eq!(card.read(0x44c), 1 << 24);
    assert_eq!(card.read(0x460), 64 | 512 << 16);
    let mut quiet = Card_::default();
    assert!(!start(&mut quiet, launch, Signals::One).alive);
    assert!(quiet.now < 4_000_000, "{}", quiet.now);
}

#[test]
fn the_machine_is_kept_awake_while_the_firmware_is_fetched() {
    let launch = Launch {
        context: 0x1_5000_0000,
        loader: 0x6000_0000,
        loader_length: 13944,
        buffers: 70,
    };
    let mut card = Card_ {
        fetching: Some(5_000),
        ..Card_::default()
    };
    assert!(start(&mut card, launch, Signals::Own).alive);
}

#[test]
fn each_way_of_signalling_has_its_own_bits() {
    let launch = Launch {
        context: 0x1_5000_0000,
        loader: 0x6000_0000,
        loader_length: 13944,
        buffers: 64,
    };
    // Bit 25 is noted with one interrupt and does not stop the start; bit 29 does. With
    // messages of its own the software error is bit 5.
    for (signals, also, runs) in [
        (Signals::One, 1 << 25, true),
        (Signals::One, 1 << 29, false),
        (Signals::Own, 0, true),
        (Signals::Own, 1 << 25, true),
        (Signals::Own, 1 << 5, false),
        (Signals::Own, 1 << 3, false),
    ] {
        let mut card = Card_ {
            answers: true,
            also,
            ..Card_::default()
        };
        let started = start(&mut card, launch, signals);
        assert_eq!(started.alive, runs, "{signals:?} {also:x}");
        assert_eq!(started.causes, 1 | also);
        if signals == Signals::Own {
            assert_eq!(card.read(0x44c), 1 << 25);
            // Nothing is let out as an interrupt.
            assert_eq!((card.read(0x2804), card.read(0x280c)), (u32::MAX, u32::MAX));
        }
    }
}

#[test]
fn a_card_that_ran_is_stopped_and_starts_anew() {
    let launch = Launch {
        context: 0x1_5000_0000,
        loader: 0x6000_0000,
        loader_length: 13944,
        buffers: 64,
    };
    let mut card = Card_ {
        answers: true,
        ..Card_::default()
    };
    assert!(start(&mut card, launch, Signals::Own).alive);
    let stopped = stop(&mut card, Signals::Own);
    assert_eq!(
        stopped,
        Stopped {
            firmware: true,
            bus: true,
            ours: true
        }
    );
    // Nothing of what starts it stands there any more.
    assert_eq!(
        card.read(0x024) & (1 << 6 | 1 << 7 | 1 << 21 | 1 << 29 | 1 << 31),
        0
    );
    assert!(start(&mut card, launch, Signals::Own).alive);
    // Without being stopped it does not start a second time.
    assert!(!start(&mut card, launch, Signals::Own).alive);
    // One whose firmware is dead is stopped all the same.
    card.answers = false;
    assert!(!stop(&mut card, Signals::Own).firmware);
}
