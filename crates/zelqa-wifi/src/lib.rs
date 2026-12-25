// SPDX-License-Identifier: Apache-2.0
//! The first steps with an Intel Wi-Fi card of the "Bz" family (the BE201): asking the
//! firmware of the machine for it, waking it and reading which card and radio it is.
//!
//! The registers were learnt from the files of Linux' `iwlwifi` that are offered under
//! `GPL-2.0 OR BSD-3-Clause` (see `docs/decisions.md`); the code is ZELQA's own.
#![no_std]
#![forbid(unsafe_code)]

pub mod boot;
pub mod fw;
pub mod rx;

#[cfg(test)]
mod rx_tests;

#[cfg(test)]
extern crate std;

/// Offsets into the card's first region.
const HW_IF_CONFIG: u32 = 0x000;
const GP_CNTRL: u32 = 0x024;
const HW_REV: u32 = 0x028;
const MBOX_SET: u32 = 0x088;
const HW_RF_ID: u32 = 0x09c;
const LINK_PWR_MGMT: u32 = 0x250;
const GIO: u32 = 0x03c;
/// The window to the card's inner registers.
const INNER_WRITE_AT: u32 = 0x444;
const INNER_READ_AT: u32 = 0x448;
const INNER_WRITE: u32 = 0x44c;
const INNER_READ: u32 = 0x450;
/// An inner register that says which step of the chip this is, and one that says that
/// interrupts are not sent as messages of their own.
const CHIP_STEP: u32 = 0x00a2_00b0;
const INTERRUPTS: u32 = 0x00d0_5c00;
const ONE_INTERRUPT: u32 = 1 << 24;
/// The chip family whose step is read from [`CHIP_STEP`].
const BZ: u32 = 0x46;
const BZ_U: u32 = 0x930;

/// "This system has the card", in [`HW_IF_CONFIG`].
const OWN: u32 = 1 << 22;
const WAKE_ME: u32 = 1 << 27;
const OS_ALIVE: u32 = 1 << 5;
const LINK_PWR_MGMT_DISABLED: u32 = 1 << 31;
/// In [`GP_CNTRL`]: asking the card to power up, and its answer.
const MAC_INIT: u32 = 1 << 6;
const MAC_STATUS: u32 = 1 << 20;
const MAC_ACCESS_REQ: u32 = 1 << 21;

const INT: u32 = 0x008;
const INT_MASK: u32 = 0x00c;
const FUNC_SCRATCH: u32 = 0x02c;
const GP1_CLEAR: u32 = 0x05c;
const SHADOW_CONTROL: u32 = 0x0a8;
const GIO_CHICKEN: u32 = 0x100;
const CONTEXT_ADDRESS: u32 = 0x118;
const LOADER_ADDRESS: u32 = 0x120;
const LOADER_SIZE: u32 = 0x128;
const LOADER_ANSWER: u32 = 0x12c;
const HPET_MEMORY: u32 = 0x240;
const WRITE_POINTER: u32 = 0x460;

/// In [`HW_IF_CONFIG`]: the card may wake its link, and is to start by itself.
const HAP_WAKE: u32 = 1 << 19;
const SELF_START: u32 = 1 << 1;
/// In [`GP_CNTRL`].
const ROM_START: u32 = 1 << 7;
const SOFTWARE_RESET: u32 = 1 << 31;
/// In [`INT`]: the firmware runs, or something went wrong.
pub const INT_ALIVE: u32 = 1;
const INT_SOFTWARE_ERROR: u32 = 1 << 25;
const INT_HARDWARE_ERROR: u32 = 1 << 29;
/// The receive queue's number in [`WRITE_POINTER`].
const RECEIVE_QUEUE: u32 = 512 << 16;

/// The card's registers and a clock.
pub trait Card {
    fn read(&mut self, at: u32) -> u32;
    fn write(&mut self, at: u32, value: u32);
    /// Microseconds that only go forward.
    fn now_us(&mut self) -> u64;
    fn wait_us(&mut self, us: u64);
}

/// How far the card came. The numbers are what Settings is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Awake: its radio can be read.
    Awake = 1,
    /// Something else on the machine will not let go of it.
    NotGiven = 2,
    /// It was given but did not power up.
    Asleep = 3,
    /// Its registers read as all ones: it does not answer.
    Silent = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub state: State,
    pub hw_rev: u32,
    pub rf_id: u32,
}

fn set(card: &mut impl Card, at: u32, bits: u32) {
    let value = card.read(at);
    card.write(at, value | bits);
}

/// Whether `bits` are all set at `at` within `us` microseconds.
fn came(card: &mut impl Card, at: u32, bits: u32, us: u64) -> bool {
    let until = card.now_us() + us;
    loop {
        if card.read(at) & bits == bits {
            return true;
        }
        if card.now_us() >= until {
            return false;
        }
        card.wait_us(10);
    }
}

fn read_inner(card: &mut impl Card, at: u32) -> u32 {
    card.write(INNER_READ_AT, at & 0x00ff_ffff | 3 << 24);
    card.read(INNER_READ)
}

fn write_inner(card: &mut impl Card, at: u32, value: u32) {
    card.write(INNER_WRITE_AT, at & 0x00ff_ffff | 3 << 24);
    card.write(INNER_WRITE, value);
}

fn take(card: &mut impl Card) -> bool {
    set(card, HW_IF_CONFIG, OWN);
    came(card, HW_IF_CONFIG, OWN, 50)
}

/// Asks for the card, several times over if it is not handed over at once.
fn hand_over(card: &mut impl Card) -> bool {
    if take(card) {
        return true;
    }
    set(card, LINK_PWR_MGMT, LINK_PWR_MGMT_DISABLED);
    card.wait_us(1_500);
    for _ in 0..10 {
        set(card, HW_IF_CONFIG, WAKE_ME);
        for _ in 0..150 {
            if take(card) {
                return true;
            }
            card.wait_us(1_000);
        }
        card.wait_us(25_000);
    }
    false
}

/// Wakes the card and says what it is.
pub fn probe(card: &mut impl Card) -> Report {
    let hw_rev = card.read(HW_REV);
    let report = |state, rf_id| Report {
        state,
        hw_rev,
        rf_id,
    };
    if hw_rev == u32::MAX {
        return report(State::Silent, 0);
    }
    if !hand_over(card) {
        return report(State::NotGiven, 0);
    }
    // Firmware left from before a restart still knows the old memory: it is stopped.
    set(card, GP_CNTRL, SOFTWARE_RESET);
    card.wait_us(15_000);
    if !hand_over(card) {
        return report(State::NotGiven, 0);
    }
    // All ones has every bit set, also those waited for: that is no answer.
    if card.read(HW_IF_CONFIG) == u32::MAX {
        return report(State::Silent, 0);
    }
    set(card, MBOX_SET, OS_ALIVE);
    set(card, GP_CNTRL, MAC_ACCESS_REQ | MAC_INIT);
    if !came(card, GP_CNTRL, MAC_STATUS, 25_000) {
        return report(State::Asleep, 0);
    }
    let rf_id = card.read(HW_RF_ID);
    if rf_id == u32::MAX {
        return report(State::Silent, 0);
    }
    // This family's revision does not carry its step: it is added from inside.
    let mut full = hw_rev;
    if (hw_rev >> 4) & 0xfff == BZ {
        let chip = read_inner(card, CHIP_STEP);
        let mut step = (chip >> 24) & 0xf;
        if chip & 0xfff == BZ_U && step == 0 {
            step = 1;
        }
        full |= step;
    }
    Report {
        state: State::Awake,
        hw_rev: full,
        rf_id,
    }
}

/// What the card is pointed to when it starts: all in memory it may reach.
#[derive(Debug, Clone, Copy)]
pub struct Launch {
    pub context: u64,
    pub loader: u64,
    pub loader_length: u32,
    /// Receive buffers already listed for it; a multiple of eight.
    pub buffers: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    /// The firmware said it runs.
    pub alive: bool,
    /// The card's interrupt causes, and the image loader's answer, for the log.
    pub causes: u32,
    pub loader: u32,
}

/// Tells the card how far the list of free buffers goes. Once it runs it is told again:
/// what was said before its firmware had set up the queue does not count.
pub fn listed(card: &mut impl Card, index: u32) {
    card.write(WRITE_POINTER, (index & !7) | RECEIVE_QUEUE);
}

fn write_wide(card: &mut impl Card, at: u32, value: u64) {
    card.write(at, value as u32);
    card.write(at + 4, (value >> 32) as u32);
}

/// Resets the card that [`probe`] has woken, points it to its firmware and waits for it
/// to say that it runs.
pub fn start(card: &mut impl Card, launch: Launch) -> Started {
    let failed = |card: &mut dyn FnMut(u32) -> u32| Started {
        alive: false,
        causes: card(INT),
        loader: card(LOADER_ANSWER),
    };
    set(card, GP_CNTRL, SOFTWARE_RESET);
    card.wait_us(15_000);
    if !hand_over(card) {
        return failed(&mut |at| card.read(at));
    }
    set(card, MBOX_SET, OS_ALIVE);
    set(card, GIO, 0x2);
    set(card, GIO_CHICKEN, 0x0080_0000);
    set(card, HPET_MEMORY, 0xffff_0000);
    set(card, HW_IF_CONFIG, HAP_WAKE);
    set(card, GP_CNTRL, MAC_ACCESS_REQ | MAC_INIT);
    if !came(card, GP_CNTRL, MAC_STATUS, 25_000) {
        return failed(&mut |at| card.read(at));
    }
    write_inner(card, INTERRUPTS, ONE_INTERRUPT);
    // No interrupts: the causes are read.
    card.write(INT_MASK, 0);
    card.write(GP1_CLEAR, 0x2);
    card.write(GP1_CLEAR, 0x4);
    card.write(INT, u32::MAX);
    set(card, SHADOW_CONTROL, 0x800f_ffff);
    listed(card, launch.buffers);
    write_wide(card, CONTEXT_ADDRESS, launch.context);
    write_wide(card, LOADER_ADDRESS, launch.loader);
    card.write(LOADER_SIZE, launch.loader_length);
    set(card, HW_IF_CONFIG, SELF_START);
    card.write(FUNC_SCRATCH, 0x0101_0101);
    set(card, GP_CNTRL, ROM_START);
    let until = card.now_us() + 3_000_000;
    loop {
        let causes = card.read(INT);
        let wrong = causes & (INT_SOFTWARE_ERROR | INT_HARDWARE_ERROR) != 0;
        if causes & INT_ALIVE != 0 || wrong || card.now_us() >= until {
            return Started {
                alive: causes & INT_ALIVE != 0 && !wrong,
                causes,
                loader: card.read(LOADER_ANSWER),
            };
        }
        card.wait_us(1_000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card that is handed over after `refusals` asks, and wakes if `wakes`.
    struct Fake {
        config: u32,
        control: u32,
        rev: u32,
        /// What the inner step register says.
        chip: u32,
        resets: u32,
        refusals: u32,
        wakes: bool,
        /// Everything but the revision reads as all ones.
        ones_from_now: bool,
        now: u64,
    }

    impl Fake {
        fn new(refusals: u32, wakes: bool) -> Self {
            Fake {
                config: 0,
                control: 0,
                rev: 0x0000_0460,
                chip: 1 << 24,
                resets: 0,
                refusals,
                wakes,
                ones_from_now: false,
                now: 0,
            }
        }
    }

    impl Card for Fake {
        fn read(&mut self, at: u32) -> u32 {
            match at {
                HW_REV => self.rev,
                _ if self.ones_from_now => u32::MAX,
                HW_IF_CONFIG => self.config,
                GP_CNTRL => self.control,
                // The radio can only be read from an awake card.
                HW_RF_ID if self.control & MAC_STATUS != 0 => 0x0011_2200,
                INNER_READ => self.chip,
                _ => 0,
            }
        }
        fn write(&mut self, at: u32, value: u32) {
            match at {
                HW_IF_CONFIG => {
                    self.config = value & !OWN;
                    if value & OWN != 0 {
                        if self.refusals == 0 {
                            self.config |= OWN;
                        } else {
                            self.refusals -= 1;
                        }
                    }
                }
                GP_CNTRL if value & SOFTWARE_RESET != 0 => {
                    self.resets += 1;
                    self.control = 0;
                }
                GP_CNTRL => {
                    let ready = self.wakes && value & MAC_INIT != 0 && self.config & OWN != 0;
                    self.control = value | if ready { MAC_STATUS } else { 0 };
                }
                _ => {}
            }
        }
        fn now_us(&mut self) -> u64 {
            self.now += 1;
            self.now
        }
        fn wait_us(&mut self, us: u64) {
            self.now += us;
        }
    }

    #[test]
    fn a_card_is_taken_woken_and_read() {
        for refusals in [0, 5] {
            let got = probe(&mut Fake::new(refusals, true));
            assert_eq!(
                got,
                Report {
                    state: State::Awake,
                    hw_rev: 0x0000_0461,
                    rf_id: 0x0011_2200
                }
            );
        }
    }

    #[test]
    fn a_u_chip_that_says_step_a_is_taken_as_step_b() {
        let mut card = Fake::new(0, true);
        card.chip = BZ_U;
        assert_eq!(probe(&mut card).hw_rev, 0x461);
        card.chip = 0x123;
        assert_eq!(probe(&mut card).hw_rev, 0x460);
    }

    #[test]
    fn a_card_left_running_is_reset_before_it_is_read() {
        let mut card = Fake::new(0, true);
        card.control = MAC_STATUS;
        assert_eq!(probe(&mut card).state, State::Awake);
        assert!(card.resets == 1, "{}", card.resets);
    }

    #[test]
    fn what_goes_wrong_is_said_and_takes_no_more_than_a_few_seconds() {
        let mut held = Fake::new(u32::MAX, true);
        assert_eq!(probe(&mut held).state, State::NotGiven);
        assert!(held.now < 3_000_000, "{}", held.now);
        assert_eq!(probe(&mut Fake::new(0, false)).state, State::Asleep);
        let mut fallen = Fake::new(0, true);
        fallen.ones_from_now = true;
        assert_eq!(probe(&mut fallen).state, State::Silent);
        let mut gone = Fake::new(0, true);
        gone.rev = u32::MAX;
        assert_eq!(probe(&mut gone).state, State::Silent);
    }
}

#[cfg(test)]
mod start_tests;
