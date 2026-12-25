// SPDX-License-Identifier: Apache-2.0
//! A pretended controller with a pretended touchpad on its bus.

use super::*;
use std::collections::VecDeque;

const ADDRESS: u16 = 0x2c;
const HID: u16 = 0x0020;
const REPORT: u16 = 0x0021;
const COMMAND: u16 = 0x0022;

#[derive(Default)]
struct Fake {
    enabled: bool,
    target: u32,
    kind: u32,
    /// The controller neither takes nor gives.
    stuck: bool,
    /// The first look for bytes finds none, and the wait after it is long: the program
    /// that waits does not get the processor back at once.
    late: bool,
    held_up: bool,
    /// The program is taken off the processor while it asks, and the first answer is
    /// still on the bus when it has asked for all.
    preempted: bool,
    to_hide: u32,
    sent: Vec<u8>,
    answer: Option<VecDeque<u8>>,
    received: VecDeque<u8>,
    most_waiting: usize,
    aborted: bool,
    stopped: bool,
    time: u64,
    written: Vec<(usize, u32)>,
    orders: Vec<Vec<u8>>,
    reports: VecDeque<Vec<u8>>,
    descriptor: Vec<u8>,
}

impl Fake {
    fn new() -> Self {
        Fake {
            kind: DESIGNWARE,
            descriptor: (0..700u32).map(|i| i as u8).collect(),
            ..Fake::default()
        }
    }

    fn hid_descriptor(&self) -> Vec<u8> {
        let words = [
            30,
            0x0100,
            self.descriptor.len() as u16,
            REPORT,
            0x24,
            16,
            0x25,
            0,
            COMMAND,
            0x23,
            0x04f3,
            0x3321,
            1,
            0,
            0,
        ];
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    fn command(&mut self, word: u32) {
        if self.aborted || self.target != u32::from(ADDRESS) {
            self.aborted = true;
            return;
        }
        if word & READ == 0 {
            self.sent.push(word as u8);
        } else {
            if self.answer.is_none() {
                // Turning from writing to reading needs a repeated start.
                assert_eq!(word & RESTART != 0, !self.sent.is_empty(), "restart");
                let asked = self.sent.clone();
                let bytes = if asked == HID.to_le_bytes() {
                    self.hid_descriptor()
                } else if asked == REPORT.to_le_bytes() {
                    self.descriptor.clone()
                } else {
                    assert!(asked.is_empty(), "an unknown register {asked:?}");
                    self.reports.pop_front().unwrap_or_else(|| vec![0, 0])
                };
                self.answer = Some(bytes.into());
            }
            let byte = self.answer.as_mut().unwrap().pop_front().unwrap_or(0);
            self.received.push_back(byte);
            self.most_waiting = self.most_waiting.max(self.received.len());
        }
        if word & STOP != 0 {
            if self.answer.is_none() {
                self.orders.push(self.sent.clone());
            }
            self.sent.clear();
            self.answer = None;
            self.stopped = true;
        }
    }
}

impl Regs for Fake {
    fn read(&mut self, offset: usize) -> u32 {
        match offset {
            TYPE => self.kind,
            ENABLE_STATUS => u32::from(self.enabled),
            STATUS if self.stuck => 0,
            STATUS => {
                if self.to_hide > 0 && !self.received.is_empty() && self.stopped {
                    self.to_hide -= 1;
                    return SEND_ROOM;
                }
                let hidden = self.late && !self.received.is_empty();
                if hidden {
                    self.late = false;
                    self.held_up = true;
                }
                (if hidden { 0 } else { SEND_ROOM })
                    | if self.received.is_empty() || hidden {
                        0
                    } else {
                        RECEIVED
                    }
            }
            RAW_INTR => {
                (if self.aborted { ABORTED } else { 0 }) | (if self.stopped { STOPPED } else { 0 })
            }
            ABORT_SOURCE => 1,
            CLR_ABORT | CLR_INTR => {
                self.aborted = false;
                self.stopped = false;
                0
            }
            CLR_STOP => {
                self.stopped = false;
                0
            }
            DATA => u32::from(self.received.pop_front().expect("nothing was received")),
            _ => 0,
        }
    }

    fn write(&mut self, offset: usize, value: u32) {
        self.written.push((offset, value));
        match offset {
            ENABLE => {
                self.enabled = value & 1 != 0;
                if !self.enabled {
                    self.sent.clear();
                    self.answer = None;
                    self.received.clear();
                }
            }
            TARGET => self.target = value,
            DATA => {
                assert!(self.enabled);
                if self.preempted {
                    self.time += 30_000_000;
                }
                self.command(value);
            }
            _ => {}
        }
    }

    fn now_ns(&mut self) -> u64 {
        self.time += 1_000;
        self.time
    }

    fn pause(&mut self) {
        self.time += if core::mem::take(&mut self.held_up) {
            500_000_000
        } else {
            100_000
        };
    }
}

fn started() -> Controller<Fake> {
    Controller::start(Fake::new(), 400_000, Some((101, 202, 30))).expect("a controller")
}

#[test]
fn the_controller_is_taken_out_of_reset_and_set_up() {
    let mut c = started();
    let written = &c.regs().written;
    assert_eq!(&written[..2], &[(LPSS_RESETS, 0), (LPSS_RESETS, 3)]);
    for set in [(CON, 0x65), (FS_HCNT, 101), (FS_LCNT, 202), (SDA_HOLD, 30)] {
        assert!(written.contains(&set), "{set:?} in {written:?}");
    }
    let mut slow = Controller::start(Fake::new(), 400_000, None).expect("a controller");
    assert!(slow.regs().written.contains(&(CON, 0x63)));
    assert!(slow.regs().written.contains(&(SS_HCNT, 900)));
}

#[test]
fn another_kind_of_controller_is_left_alone() {
    let mut fake = Fake::new();
    fake.kind = 0;
    let got = Controller::start(fake, 100_000, None).err();
    assert_eq!(got, Some(Fault::Unknown(0)));
}

#[test]
fn a_part_is_powered_reset_and_read_without_ever_overfilling_the_queue() {
    let mut c = started();
    let mut report = [0u8; 4096];
    let (part, length) = hid::open(&mut c, ADDRESS, HID, &mut report).expect("a part");
    assert_eq!(
        (part.vendor, part.product, part.input),
        (0x04f3, 0x3321, 16)
    );
    assert_eq!(length, 700);
    assert_eq!(&report[..700], &c.regs().descriptor[..]);
    assert_eq!(c.regs().orders, [vec![0x22, 0, 0, 8], vec![0x22, 0, 0, 1]]);
    assert!(c.regs().most_waiting <= ASKED);
    // The reset was waited out.
    assert!(c.regs().time > 100_000_000);
}

#[test]
fn reports_come_one_at_a_time_and_silence_is_not_a_report() {
    let mut c = started();
    let part = hid::Part {
        address: ADDRESS,
        vendor: 0,
        product: 0,
        input: 16,
    };
    c.regs().reports.push_back(vec![6, 0, 1, 2, 3, 4]);
    // A length longer than a report can be, and a line nobody drives.
    c.regs().reports.push_back(vec![17, 0]);
    c.regs().reports.push_back(vec![0xff; 16]);
    let mut buffer = [0u8; 16];
    assert_eq!(
        hid::poll(&mut c, &part, &mut buffer),
        Ok(Some(&[1, 2, 3, 4][..]))
    );
    for _ in 0..3 {
        assert_eq!(hid::poll(&mut c, &part, &mut buffer), Ok(None));
    }
}

#[test]
fn an_address_nothing_answers_and_a_hung_bus_end_in_a_fault() {
    let mut c = started();
    let mut buffer = [0u8; 4];
    assert_eq!(c.transfer(0x15, &[1], &mut buffer), Err(Fault::Aborted(1)));
    // The controller is good for the next transaction.
    assert_eq!(c.transfer(ADDRESS, &[], &mut buffer), Ok(()));
    c.regs().stuck = true;
    let before = c.regs().time;
    assert_eq!(c.transfer(ADDRESS, &[], &mut buffer), Err(Fault::TimedOut));
    assert!(c.regs().time - before < 40_000_000);
}

#[test]
fn what_is_not_a_hid_descriptor_is_refused() {
    let mut c = started();
    let mut report = [0u8; 16];
    // The room for the report descriptor is too small.
    assert_eq!(
        hid::open(&mut c, ADDRESS, HID, &mut report),
        Err(hid::Error::TooLong)
    );
    assert_eq!(
        hid::open(&mut c, 0x10, HID, &mut report),
        Err(hid::Error::Bus(Fault::Aborted(1)))
    );
}

#[test]
fn an_answer_that_has_come_is_taken_however_late_the_look_is() {
    let mut c = started();
    // Everything is asked for, then there is one long wait before the bytes are seen.
    c.regs().late = true;
    let mut answer = [0u8; 30];
    c.transfer(ADDRESS, &HID.to_le_bytes(), &mut answer)
        .expect("the answer");
    assert_eq!(&answer[..2], &30u16.to_le_bytes());
}

#[test]
fn a_program_kept_waiting_while_it_asks_does_not_give_up_a_working_bus() {
    let mut c = started();
    c.regs().preempted = true;
    // The bytes show a few looks after the last has been asked for.
    c.regs().to_hide = 3;
    let mut answer = [0u8; 30];
    c.transfer(ADDRESS, &HID.to_le_bytes(), &mut answer)
        .expect("the answer");
    assert_eq!(&answer[..2], &30u16.to_le_bytes());
}
