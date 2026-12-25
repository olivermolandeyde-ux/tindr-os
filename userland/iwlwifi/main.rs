// SPDX-License-Identifier: Apache-2.0
//! Intel BE201 Wi-Fi (`8086:7740`), the first step: wake the card, read which card and
//! radio it is and tell the kernel, so that Settings can show it. It does not yet carry
//! any traffic. See `docs/wifi-plan.md`.
#![no_std]
#![no_main]

const VENDOR: u16 = 0x8086;
const DEVICE: u16 = 0x7740;

struct Mapped {
    base: u64,
    /// Rung by the alarm that ends a wait.
    gate: u64,
}

impl zelqa_wifi::Card for Mapped {
    fn read(&mut self, at: u32) -> u32 {
        // SAFETY: the offsets used are aligned registers inside the mapped BAR 0.
        unsafe { core::ptr::read_volatile((self.base + u64::from(at)) as *const u32) }
    }
    fn write(&mut self, at: u32, value: u32) {
        // SAFETY: as for `read`.
        unsafe { core::ptr::write_volatile((self.base + u64::from(at)) as *mut u32, value) }
    }
    fn now_us(&mut self) -> u64 {
        zelqa_rt::uptime_ns() / 1000
    }
    fn wait_us(&mut self, us: u64) {
        // The long waits are slept, so that the machine starts meanwhile.
        if us >= 1_000 && zelqa_rt::alarm(self.gate, us * 1_000) == 0 {
            let mut message = [0u8; 16];
            let _ = zelqa_rt::recv(self.gate, &mut message);
            return;
        }
        let until = self.now_us() + us;
        while self.now_us() < until {
            zelqa_rt::yield_now();
        }
    }
}

fn hex(out: &mut [u8], value: u32) {
    for (i, byte) in out.iter_mut().take(8).enumerate() {
        *byte = b"0123456789abcdef"[(value >> (28 - 4 * i)) as usize & 15];
    }
}

fn done() -> ! {
    // A driver that ends is started again: this one has said what it had to.
    let gate = zelqa_rt::gate_create();
    loop {
        let mut message = [0u8; 16];
        let _ = zelqa_rt::recv(gate, &mut message);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        if zelqa_rt::dev_list(index, &mut info) != 0 {
            zelqa_rt::say("iwlwifi: no card\n");
            done();
        }
        let this = index;
        index += 1;
        if info.vendor != VENDOR || info.device != DEVICE {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, VENDOR, DEVICE);
        if handle >= u64::MAX - 64 {
            zelqa_rt::say("iwlwifi: the card could not be opened\n");
            done();
        }
        let base = zelqa_rt::dev_mmio(handle, 0);
        if base >= u64::MAX - 64 {
            zelqa_rt::say("iwlwifi: the card could not be mapped\n");
            let _ = zelqa_rt::radio_tell(handle, 5, 0, 0);
            done();
        }
        let gate = zelqa_rt::gate_create();
        let got = zelqa_wifi::probe(&mut Mapped { base, gate });
        let _ = zelqa_rt::radio_tell(handle, got.state as u32, got.hw_rev, got.rf_id);
        let mut line = *b"iwlwifi: state 0 rev 00000000 radio 00000000\n";
        line[15] = b'0' + got.state as u8;
        hex(&mut line[21..29], got.hw_rev);
        hex(&mut line[36..44], got.rf_id);
        let _ = zelqa_rt::write(&line);
        done();
    }
}
