// SPDX-License-Identifier: Apache-2.0
//! The first steps with an Intel Wi-Fi card of the "Bz" family (the BE201): asking the
//! firmware of the machine for it, waking it and reading which card and radio it is.
//!
//! The registers were learnt from the files of Linux' `iwlwifi` that are offered under
//! `GPL-2.0 OR BSD-3-Clause` (see `docs/decisions.md`); the code is ZELQA's own.
#![no_std]
#![forbid(unsafe_code)]

pub mod air;
pub mod boot;
pub mod fw;
pub mod init;
pub mod join;
pub mod pnvm;
pub mod rx;
pub mod scan;
pub mod talk;
pub mod tx;

#[cfg(test)]
mod init_tests;

#[cfg(test)]
mod tx_tests;

#[cfg(test)]
mod rx_tests;

#[cfg(test)]
mod join_tests;

#[cfg(test)]
mod scan_tests;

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
const OWN_MESSAGES: u32 = 1 << 25;
/// Where each processor of the card is in its program, two registers for the upper one.
const UPPER_IS_AT: u32 = 0x00d0_5c18;
const LOWER_IS_AT: u32 = 0x00d0_5c20;
/// The causes when interrupts are messages of their own: of moved data, and of the rest;
/// and what is kept from being sent.
const DATA_CAUSES: u32 = 0x2800;
const DATA_MASK: u32 = 0x2804;
const OTHER_CAUSES: u32 = 0x2808;
const OTHER_MASK: u32 = 0x280c;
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
const LAST_LATENCY: u32 = 0x0dc;
const GIO_CHICKEN: u32 = 0x100;
const CONTEXT_ADDRESS: u32 = 0x118;
const LOADER_ADDRESS: u32 = 0x120;
const LOADER_SIZE: u32 = 0x128;
const LOADER_ANSWER: u32 = 0x12c;
const DOORBELL: u32 = 0x130;
const HPET_MEMORY: u32 = 0x240;
const WRITE_POINTER: u32 = 0x460;

/// In [`HW_IF_CONFIG`]: the card may wake its link, and is to start by itself.
const HAP_WAKE: u32 = 1 << 19;
const SELF_START: u32 = 1 << 1;
/// In [`GP_CNTRL`].
const ROM_START: u32 = 1 << 7;
const SOFTWARE_RESET: u32 = 1 << 31;
const BUS_LEFT: u32 = 1 << 28;
const LEAVE_BUS: u32 = 1 << 29;
/// At [`DOORBELL`]: the firmware is to stop, and among the causes that it has.
const STOP: u32 = 3;
const STOPPED: u32 = 1 << 2;
/// In [`INTERRUPTS`]: the upper processor stays stopped.
const HALT_UPPER: u32 = 1 << 31;
/// In [`INT`]: the firmware runs, or something went wrong.
pub const INT_ALIVE: u32 = 1;
/// The older cards' bit for a software error. This family has been seen to set it while
/// its error tables were empty and its messages well, so it is noted and nothing more.
pub const INT_SOFTWARE_ERROR: u32 = 1 << 25;
const INT_HARDWARE_ERROR: u32 = 1 << 29;
/// The same among [`OTHER_CAUSES`], where this family has its software error elsewhere.
const OWN_SOFTWARE_ERROR: u32 = 1 << 5;
const OWN_FATAL: u32 = 1 << 3;

/// How the card is told to say that something happened. No interrupt is taken either
/// way: the causes are read. Which registers hold them follows from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signals {
    /// All causes in one register, as the older cards have it.
    One,
    /// Messages of their own (MSI-X), the way Intel's driver runs this family.
    Own,
}

/// What the card says has happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Causes {
    pub one: u32,
    pub data: u32,
    pub other: u32,
}

impl Causes {
    pub fn read(card: &mut impl Card) -> Self {
        Causes {
            one: card.read(INT),
            data: card.read(DATA_CAUSES),
            other: card.read(OTHER_CAUSES),
        }
    }

    fn alive(self, signals: Signals) -> bool {
        match signals {
            Signals::One => self.one & INT_ALIVE != 0,
            // Either register: which one is filled is what is being found out.
            Signals::Own => (self.other | self.one) & INT_ALIVE != 0,
        }
    }

    /// Something that nothing more is to be waited for after.
    pub fn over(self, signals: Signals) -> bool {
        match signals {
            Signals::One => self.one & INT_HARDWARE_ERROR != 0,
            Signals::Own => self.other & (INT_HARDWARE_ERROR | OWN_SOFTWARE_ERROR | OWN_FATAL) != 0,
        }
    }
}

/// How long the machine is kept busy while the card fetches its firmware.
const BUSY_US: u64 = 300_000;

/// What the card and its loading program say of a start, for the log: control, the
/// loader's scratch word, and the latency it last asked the machine for.
pub fn start_words(card: &mut impl Card) -> [u32; 3] {
    [GP_CNTRL, FUNC_SCRATCH, LAST_LATENCY].map(|at| card.read(at))
}

/// Tells the card how far queue `number` of frames is filled.
pub fn ring_queue(card: &mut impl Card, number: u16, index: u16) {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    card.write(WRITE_POINTER, u32::from(index) | u32::from(number) << 16);
}

/// Whether the machine lets the radio be on: a key or a switch may hold it off.
pub fn radio_let_on(card: &mut impl Card) -> bool {
    card.read(GP_CNTRL) & (1 << 27) != 0
}

/// Where the card's processors are in their programs: the upper one and the lower one.
/// Read twice, it shows whether they still run.
pub fn processors(card: &mut impl Card) -> [u32; 2] {
    [read_inner(card, UPPER_IS_AT), read_inner(card, LOWER_IS_AT)]
}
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

/// Tells the card that the command ring is filled up to `index`.
pub fn ring_commands(card: &mut impl Card, index: u16) {
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    card.write(WRITE_POINTER, u32::from(index));
}

fn write_wide(card: &mut impl Card, at: u32, value: u64) {
    card.write(at, value as u32);
    card.write(at + 4, (value >> 32) as u32);
}

/// How the stopping of the card went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped {
    /// The firmware said that it has stopped, and the card that it has left the bus.
    pub firmware: bool,
    pub bus: bool,
    /// It was given back to this system after the reset.
    pub ours: bool,
}

/// Stops a card that runs, the way Intel's driver does, so that it can be started anew:
/// the firmware is asked first, then the card leaves the bus, is reset and is put back
/// to where it was before it was woken. From then on it touches no memory.
pub fn stop(card: &mut impl Card, signals: Signals) -> Stopped {
    let causes = match signals {
        Signals::One => INT,
        Signals::Own => OTHER_CAUSES,
    };
    card.write(causes, STOPPED);
    card.write(DOORBELL, STOP);
    let firmware = came(card, causes, STOPPED, 200_000);
    let how = read_inner(card, INTERRUPTS);
    write_inner(card, INTERRUPTS, how | HALT_UPPER);
    card.write(INT_MASK, 0);
    for mask in [DATA_MASK, OTHER_MASK] {
        card.write(mask, u32::MAX);
    }
    set(card, GP_CNTRL, LEAVE_BUS);
    let bus = came(card, GP_CNTRL, BUS_LEFT, 1_000);
    card.wait_us(15_000);
    set(card, GP_CNTRL, SOFTWARE_RESET);
    card.wait_us(15_000);
    // Set again by the next start: the card acts on their being set, not on their
    // standing there.
    let left = card.read(GP_CNTRL) & !(MAC_INIT | ROM_START | MAC_ACCESS_REQ | LEAVE_BUS);
    card.write(GP_CNTRL, left & !SOFTWARE_RESET);
    card.wait_us(1_000);
    Stopped {
        firmware,
        bus,
        ours: hand_over(card),
    }
}

/// Resets the card that [`probe`] has woken, points it to its firmware and waits for it
/// to say that it runs.
pub fn start(card: &mut impl Card, launch: Launch, signals: Signals) -> Started {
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
    let how = match signals {
        Signals::One => ONE_INTERRUPT,
        Signals::Own => OWN_MESSAGES,
    };
    write_inner(card, INTERRUPTS, how);
    // No interrupts: the causes are read.
    card.write(INT_MASK, 0);
    card.write(GP1_CLEAR, 0x2);
    card.write(GP1_CLEAR, 0x4);
    card.write(INT, u32::MAX);
    if signals == Signals::Own {
        for mask in [DATA_MASK, OTHER_MASK, DATA_CAUSES, OTHER_CAUSES] {
            card.write(mask, u32::MAX);
        }
    }
    set(card, SHADOW_CONTROL, 0x800f_ffff);
    listed(card, launch.buffers);
    write_wide(card, CONTEXT_ADDRESS, launch.context);
    write_wide(card, LOADER_ADDRESS, launch.loader);
    card.write(LOADER_SIZE, launch.loader_length);
    set(card, HW_IF_CONFIG, SELF_START);
    card.write(FUNC_SCRATCH, 0x0101_0101);
    set(card, GP_CNTRL, ROM_START);
    let begun = card.now_us();
    loop {
        let causes = Causes::read(card);
        let (alive, wrong) = (causes.alive(signals), causes.over(signals));
        let past = card.now_us() - begun;
        if alive || wrong || past >= 3_000_000 {
            return Started {
                alive: alive && !wrong,
                causes: match signals {
                    Signals::One => causes.one,
                    Signals::Own => causes.other,
                },
                loader: card.read(LOADER_ANSWER),
            };
        }
        // The firmware is fetched from memory now. A machine with nothing to do goes to
        // sleep between two waits, and is then slow to answer the card: it is kept busy
        // for as long as the fetching takes at the most.
        if past < BUSY_US {
            let _ = card.read(LAST_LATENCY);
        } else {
            card.wait_us(1_000);
        }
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
