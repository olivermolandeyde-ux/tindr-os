// SPDX-License-Identifier: Apache-2.0
//! The touchpad of most laptops of today: a HID part on an I2C bus. The kernel lists it
//! with what the firmware tables say of it; this service drives its controller, asks it
//! for reports and gives what they mean to the display service, as a mouse.
//!
//! It asks, and waits for no interrupt: often while the pad is in use, seldom when it has
//! been quiet. A part that cannot be readied costs the machine its pointer and nothing
//! else: the service says why and goes to rest.
#![no_std]
#![no_main]

use core::fmt::Write;
use zelqa_i2c::{Controller, Regs, hid};
use zelqa_input::event::Input;
use zelqa_input::report::{Layout, Motion, mouse_collection};

/// The ids the kernel lists a HID part on an I2C bus by.
const PART: (u16, u16) = (0x5a51, 0x0c50);
/// Between two questions while the pad is in use, when it has been quiet a while, and
/// when it has stopped answering.
const ACTIVE_NS: u64 = 8_000_000;
const QUIET_NS: u64 = 30_000_000;
const LOST_NS: u64 = 1_000_000_000;
/// How long after its last report the pad counts as in use.
const IN_USE_NS: u64 = 2_000_000_000;
/// Faults in a row before the pad is asked seldom.
const PATIENCE: u32 = 20;
/// How many reports a diagnostic start writes out, and how often it says how it stands.
const SHOWN: u32 = 6;
const REPORT_NS: u64 = 5_000_000_000;

/// A line put together without an allocator; what does not fit is left out.
struct Line {
    bytes: [u8; 160],
    len: usize,
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let room = self.bytes.len() - self.len;
        let mut n = text.len().min(room);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        self.bytes[self.len..self.len + n].copy_from_slice(&text.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}

fn say(args: core::fmt::Arguments<'_>) {
    let mut line = Line {
        bytes: [0; 160],
        len: 0,
    };
    let _ = line.write_str("touchpad: ");
    let _ = line.write_fmt(args);
    let _ = line.write_str("\n");
    zelqa_rt::say(core::str::from_utf8(&line.bytes[..line.len]).unwrap_or("touchpad: ?\n"));
}

/// The controller's registers, mapped at this address.
struct Mmio(u64);

impl Regs for Mmio {
    fn read(&mut self, offset: usize) -> u32 {
        // SAFETY: the base is the BAR the kernel mapped for this Task, at least a page
        // long, and every offset used is a register inside its first 4 KiB.
        unsafe { ((self.0 + offset as u64) as *const u32).read_volatile() }
    }

    fn write(&mut self, offset: usize, value: u32) {
        // SAFETY: as in `read`.
        unsafe { ((self.0 + offset as u64) as *mut u32).write_volatile(value) }
    }

    fn now_ns(&mut self) -> u64 {
        zelqa_rt::uptime_ns()
    }

    fn pause(&mut self) {
        zelqa_rt::yield_now();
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

/// What the kernel lists of one part.
#[derive(Clone, Copy)]
struct Listed {
    controller: (u8, u8),
    address: u16,
    register: u16,
    speed: u32,
    timing: Option<(u32, u32, u32)>,
}

impl Listed {
    fn from(info: &zelqa_rt::DevInfo) -> Self {
        let [first, speed, counts, ..] = info.bar_sizes;
        let count = |at: u32| u32::from((counts >> at) as u16);
        Listed {
            controller: (info.dev, info.func),
            address: first as u16,
            register: (first >> 16) as u16,
            speed: speed as u32,
            timing: (count(0) != 0).then(|| (count(0), count(16), count(32))),
        }
    }
}

/// The registers of the controller at PCI device and function `at` of bus 0, mapped. A
/// controller with two parts on it is opened once and `held`.
fn registers(at: (u8, u8), held: &mut Option<((u8, u8), u64)>) -> Option<u64> {
    if let Some((where_, base)) = held
        && *where_ == at
    {
        return Some(*base);
    }
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        if zelqa_rt::dev_list(index, &mut info) != 0 {
            return None;
        }
        if (info.bus, info.dev, info.func) == (0, at.0, at.1)
            && (info.class, info.subclass) == (0x0c, 0x80)
            && info.vendor != PART.0
        {
            let handle = zelqa_rt::dev_open(index, info.vendor, info.device);
            if handle >= u64::MAX - 64 {
                return None;
            }
            let base = zelqa_rt::dev_mmio(handle, 0);
            if base >= u64::MAX - 64 {
                return None;
            }
            *held = Some((at, base));
            return Some(base);
        }
        index += 1;
    }
}

/// A pad that answers, and how its reports are read.
struct Pad {
    controller: Controller<Mmio>,
    part: hid::Part,
    layout: Layout,
}

/// Readies one listed part, if it is a pointer.
fn ready(listed: Listed, held: &mut Option<((u8, u8), u64)>, diag: bool) -> Option<Pad> {
    let (dev, func) = listed.controller;
    let Listed {
        address,
        register,
        speed,
        timing,
        ..
    } = listed;
    if diag {
        say(format_args!(
            "a part at {address:#x} on 00:{dev:02x}.{func}, register {register:#x}, \
             {speed} bit/s, counts {timing:?}"
        ));
    }
    let Some(base) = registers(listed.controller, held) else {
        say(format_args!(
            "cannot open the controller at 00:{dev:02x}.{func}"
        ));
        return None;
    };
    let mut controller = match Controller::start(Mmio(base), speed, timing) {
        Ok(controller) => controller,
        Err(fault) => {
            say(format_args!("the controller does not start: {fault:x?}"));
            if diag {
                let mut regs = Mmio(base);
                say(format_args!(
                    "registers: clock {:#x} reset {:#x} status {:#x} type {:#x}",
                    regs.read(0x200),
                    regs.read(0x204),
                    regs.read(0x70),
                    regs.read(0xfc),
                ));
            }
            return None;
        }
    };
    let mut report = [0u8; 4096];
    let (part, length) = match hid::open(&mut controller, address, register, &mut report) {
        Ok(found) => found,
        Err(error) => {
            say(format_args!(
                "the part at {address:#x} does not answer: {error:x?}"
            ));
            if diag {
                let regs = controller.regs();
                say(format_args!(
                    "con {:#x} enable {:#x}/{:#x} status {:#x} raw {:#x} abort {:#x}",
                    regs.read(0x00),
                    regs.read(0x6c),
                    regs.read(0x9c),
                    regs.read(0x70),
                    regs.read(0x34),
                    regs.read(0x80),
                ));
                say(format_args!(
                    "tx {} rx {} clock {:#x} counts {} {} lines {:#x}",
                    regs.read(0x74),
                    regs.read(0x78),
                    regs.read(0x200),
                    regs.read(0x1c),
                    regs.read(0x20),
                    regs.read(0x98),
                ));
            }
            return None;
        }
    };
    let description = report.get(..length)?;
    let layout = mouse_collection(description).and_then(Layout::parse);
    if diag {
        say(format_args!(
            "{:04x}:{:04x}, reports of {} bytes, description of {length}, mouse {}",
            part.vendor,
            part.product,
            part.input,
            if layout.is_some() {
                "found"
            } else {
                "not found"
            },
        ));
    }
    Some(Pad {
        controller,
        part,
        layout: layout?,
    })
}

fn find(diag: bool) -> Option<Pad> {
    let mut held = None;
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        if zelqa_rt::dev_list(index, &mut info) != 0 {
            return None;
        }
        if (info.vendor, info.device) == PART
            && let Some(pad) = ready(Listed::from(&info), &mut held, diag)
        {
            return Some(pad);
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
    let Some(mut pad) = find(diag) else {
        if diag {
            say(format_args!("no touchpad to drive"));
        }
        rest(gate);
    };
    say(format_args!("ready"));
    let mut sink = Sink(0);
    let mut buffer = [0u8; 256];
    let mut event = [0u8; 32];
    let (mut reports, mut faults, mut in_a_row) = (0u32, 0u32, 0u32);
    let mut last = 0u64;
    let mut buttons_held = 0u8;
    let mut told = zelqa_rt::uptime_ns();
    let mut tellings = 0u32;
    loop {
        match hid::poll(&mut pad.controller, &pad.part, &mut buffer) {
            Ok(Some(report)) => {
                in_a_row = 0;
                reports = reports.saturating_add(1);
                if diag && reports <= SHOWN {
                    say(format_args!(
                        "report {:02x?}",
                        &report[..report.len().min(12)]
                    ));
                }
                if let Some(Motion::By { dx, dy, buttons }) = pad.layout.decode(report) {
                    let wheel = pad.layout.wheel(report);
                    // A pad at rest may repeat a report that says nothing.
                    if dx != 0 || dy != 0 || wheel != 0 || buttons != buttons_held {
                        last = zelqa_rt::uptime_ns();
                        buttons_held = buttons;
                        sink.send(Input::Pointer { dx, dy, buttons });
                        if wheel != 0 {
                            sink.send(Input::Wheel { steps: wheel });
                        }
                    }
                }
            }
            Ok(None) => in_a_row = 0,
            Err(error) => {
                faults = faults.saturating_add(1);
                in_a_row = in_a_row.saturating_add(1);
                if diag && faults == 1 {
                    say(format_args!("asking failed: {error:x?}"));
                }
            }
        }
        if diag && tellings < 4 && zelqa_rt::uptime_ns() - told > REPORT_NS {
            tellings += 1;
            told = zelqa_rt::uptime_ns();
            say(format_args!("{reports} reports, {faults} faults so far"));
        }
        let pause = if in_a_row >= PATIENCE {
            LOST_NS
        } else if zelqa_rt::uptime_ns().saturating_sub(last) < IN_USE_NS {
            ACTIVE_NS
        } else {
            QUIET_NS
        };
        zelqa_rt::alarm(gate, pause);
        zelqa_rt::recv(gate, &mut event);
    }
}
