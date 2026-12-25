// SPDX-License-Identifier: Apache-2.0
//! The first steps with an Intel Wi-Fi card of the "Bz" family (the BE201): asking the
//! firmware of the machine for it, waking it and reading which card and radio it is.
//!
//! The registers were learnt from the files of Linux' `iwlwifi` that are offered under
//! `GPL-2.0 OR BSD-3-Clause` (see `docs/decisions.md`); the code is ZELQA's own.
#![no_std]
#![forbid(unsafe_code)]

/// Offsets into the card's first region.
const HW_IF_CONFIG: u32 = 0x000;
const GP_CNTRL: u32 = 0x024;
const HW_REV: u32 = 0x028;
const MBOX_SET: u32 = 0x088;
const HW_RF_ID: u32 = 0x09c;
const LINK_PWR_MGMT: u32 = 0x250;

/// "This system has the card", in [`HW_IF_CONFIG`].
const OWN: u32 = 1 << 22;
const WAKE_ME: u32 = 1 << 27;
const OS_ALIVE: u32 = 1 << 5;
const LINK_PWR_MGMT_DISABLED: u32 = 1 << 31;
/// In [`GP_CNTRL`]: asking the card to power up, and its answer.
const MAC_INIT: u32 = 1 << 6;
const MAC_STATUS: u32 = 1 << 20;
const MAC_ACCESS_REQ: u32 = 1 << 21;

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
    report(State::Awake, rf_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card that is handed over after `refusals` asks, and wakes if `wakes`.
    struct Fake {
        config: u32,
        control: u32,
        rev: u32,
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
                rev: 0x0046_0440,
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
                    hw_rev: 0x0046_0440,
                    rf_id: 0x0011_2200
                }
            );
        }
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
