// SPDX-License-Identifier: Apache-2.0
//! The keyboard and pointer built into most PCs (PS/2, behind an 8042 controller): reads
//! their bytes and gives what they mean to the display service, as the USB driver does.
#![no_std]
#![no_main]

use zelqa_input::event::Input;
use zelqa_input::ps2::{Keys, Pointer};

const DATA: u16 = 0x60;
/// Status when read, commands when written.
const COMMAND: u16 = 0x64;
/// Status: a byte waits to be read; the controller still takes the one before; the byte
/// that waits is the pointer's.
const FULL: u64 = 1 << 0;
const BUSY: u64 = 1 << 1;
const AUX: u64 = 1 << 5;
/// The longest any answer is waited for.
const WAIT_NS: u64 = 100_000_000;
/// How often the controller is looked at though no interrupt has come: rarely, until one
/// has been seen to be missing.
const LOOK_NS: u64 = 1_000_000_000;
const POLL_NS: u64 = 10_000_000;
/// How often a diagnostic start says how many bytes have come.
const REPORT_NS: u64 = 5_000_000_000;
/// How many bytes a diagnostic start writes out.
const SHOWN: u32 = 14;

/// Says `what` and two hexadecimal digits.
fn say_byte(what: &str, value: u8) {
    let mut line = [0u8; 64];
    let n = what.len().min(line.len() - 4);
    line[..n].copy_from_slice(&what.as_bytes()[..n]);
    let digit = |d: u8| b"0123456789abcdef"[usize::from(d & 15)];
    line[n..n + 4].copy_from_slice(&[b' ', digit(value >> 4), digit(value), b'\n']);
    zelqa_rt::say(core::str::from_utf8(&line[..n + 4]).unwrap_or("ps2: ?\n"));
}

struct Controller(u64);

impl Controller {
    fn status(&self) -> u64 {
        zelqa_rt::port_read(self.0, COMMAND)
    }

    /// Waits until `ready` of the status, but never for long.
    fn wait(&self, ready: impl Fn(u64) -> bool) -> bool {
        let start = zelqa_rt::uptime_ns();
        loop {
            if ready(self.status()) {
                return true;
            }
            if zelqa_rt::uptime_ns() - start > WAIT_NS {
                return false;
            }
            zelqa_rt::yield_now();
        }
    }

    fn write(&self, port: u16, value: u8) {
        if self.wait(|s| s & BUSY == 0) {
            zelqa_rt::port_write(self.0, port, value);
        }
    }

    fn read(&self) -> Option<u8> {
        self.wait(|s| s & FULL != 0)
            .then(|| zelqa_rt::port_read(self.0, DATA) as u8)
    }

    /// Throws away what nobody asked for.
    fn empty(&self) {
        for _ in 0..64 {
            if self.status() & FULL == 0 {
                return;
            }
            zelqa_rt::port_read(self.0, DATA);
        }
    }

    /// Sends a byte to the pointer and takes its answer.
    fn pointer(&self, value: u8) -> Option<u8> {
        self.write(COMMAND, 0xd4);
        self.write(DATA, value);
        self.read()
    }

    /// Readies both, and says whether the pointer is there and has a wheel.
    fn start(&self, diag: bool) -> Option<bool> {
        if diag {
            say_byte("ps2: status", self.status() as u8);
        }
        // Both off while they are set up.
        self.write(COMMAND, 0xad);
        self.write(COMMAND, 0xa7);
        self.empty();
        self.write(COMMAND, 0x20);
        let settings = self.read()?;
        if diag {
            say_byte("ps2: settings", settings);
        }
        // No interrupts yet, and the keyboard's codes translated to set 1.
        let quiet = settings & !0x03 | 0x40;
        self.write(COMMAND, 0x60);
        self.write(DATA, quiet);
        self.write(COMMAND, 0xae);
        self.write(COMMAND, 0xa8);
        // A pointer with a wheel says so (3) after these three rates have been set.
        self.pointer(0xf6);
        for rate in [200, 100, 80] {
            self.pointer(0xf3);
            self.pointer(rate);
        }
        let wheel = self.pointer(0xf2) == Some(0xfa) && self.read() == Some(3);
        let pointer = self.pointer(0xf4);
        if diag {
            say_byte("ps2: pointer answered", pointer.unwrap_or(0));
        }
        self.write(DATA, 0xf4);
        let keyboard = self.read();
        if diag {
            // 0xfa is yes; 0 is no answer at all.
            say_byte("ps2: keyboard answered", keyboard.unwrap_or(0));
        }
        self.empty();
        self.write(COMMAND, 0x60);
        self.write(DATA, quiet & !0x30 | 0x03);
        // The ports are turned on again after the settings are written: some controllers
        // take the settings and leave a port off.
        self.write(COMMAND, 0xae);
        self.write(COMMAND, 0xa8);
        if diag {
            self.write(COMMAND, 0x20);
            say_byte("ps2: settings now", self.read().unwrap_or(0));
        }
        Some(wheel)
    }
}

/// Where the events go, once the display service has published its Gate.
struct Sink(u64);

impl Sink {
    fn send(&mut self, event: Input) {
        let bytes = event.encode();
        for _ in 0..2 {
            if self.0 == 0 {
                let gate = zelqa_rt::reg_lookup("input");
                if gate >= u64::MAX - 64 {
                    return;
                }
                self.0 = gate;
            }
            let mut rc = zelqa_rt::send(self.0, &bytes);
            while rc == zelqa_rt::ERR_BUSY {
                zelqa_rt::yield_now();
                rc = zelqa_rt::send(self.0, &bytes);
            }
            if rc < u64::MAX - 64 {
                return;
            }
            let _ = zelqa_rt::close(self.0);
            self.0 = 0;
        }
    }
}

fn find() -> Option<u64> {
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        if zelqa_rt::dev_list(index, &mut info) != 0 {
            return None;
        }
        if info.vendor == 0x5a51 && info.device == 0x8042 {
            let handle = zelqa_rt::dev_open(index, info.vendor, info.device);
            return (handle < u64::MAX - 64).then_some(handle);
        }
        index += 1;
    }
}

/// Nothing to drive: the machine is left to sleep.
fn rest(gate: u64) -> ! {
    let mut event = [0u8; 32];
    loop {
        zelqa_rt::recv(gate, &mut event);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let diag = (a0 >> 37) & 1 != 0;
    let gate = zelqa_rt::gate_create();
    let Some(device) = find() else {
        if diag {
            zelqa_rt::say("ps2: this machine shows no keyboard controller\n");
        }
        rest(gate);
    };
    let controller = Controller(device);
    let Some(wheel) = controller.start(diag) else {
        zelqa_rt::say("ps2: the controller does not answer\n");
        rest(gate);
    };
    if zelqa_rt::dev_irq(device, gate) != 0 {
        zelqa_rt::say("ps2: no interrupt\n");
        rest(gate);
    }
    zelqa_rt::say("ps2: input ready\n");
    let mut keys = Keys::default();
    let mut pointer = Pointer::new(wheel);
    let mut sink = Sink(0);
    let mut event = [0u8; 32];
    let mut polling = false;
    let mut shown = 0u32;
    // A diagnostic start says a few times how things stand, and then is quiet.
    let mut reports = 0u32;
    let mut reported = zelqa_rt::uptime_ns();
    if diag {
        zelqa_rt::say("ps2: PRESS KEYS AND TOUCH THE PAD NOW\n");
    }
    // Woken by the alarm and not by the controller.
    let mut looked = false;
    loop {
        // Everything that waits is read, also what came before the interrupt was bound:
        // an edge that has passed does not come again.
        for _ in 0..256 {
            let status = controller.status();
            if status & FULL == 0 {
                break;
            }
            if looked && !polling {
                polling = true;
                zelqa_rt::say("ps2: bytes without an interrupt, so it is asked often\n");
            }
            let byte = zelqa_rt::port_read(device, DATA) as u8;
            if diag && shown < SHOWN {
                shown += 1;
                let from = match status & AUX != 0 {
                    true => "ps2: from the pointer",
                    false => "ps2: from the keyboard",
                };
                say_byte(from, byte);
            }
            if status & AUX != 0 {
                let Some(moved) = pointer.push(byte) else {
                    continue;
                };
                let (dx, dy, buttons) = (moved.dx, moved.dy, moved.buttons);
                sink.send(Input::Pointer { dx, dy, buttons });
                if moved.wheel != 0 {
                    let steps = moved.wheel;
                    sink.send(Input::Wheel { steps });
                }
            } else if let Some((code, kind)) = keys.push(byte) {
                sink.send(Input::Key { code, kind });
            }
        }
        if diag && reports < 4 && zelqa_rt::uptime_ns() - reported > REPORT_NS {
            reports += 1;
            reported = zelqa_rt::uptime_ns();
            say_byte("ps2: bytes so far", shown as u8);
        }
        // With no display to take them, events are only decoded.
        zelqa_rt::alarm(gate, if polling { POLL_NS } else { LOOK_NS });
        looked = zelqa_rt::recv(gate, &mut event) == 1 && event[0] == 0;
    }
}
