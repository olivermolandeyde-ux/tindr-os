// SPDX-License-Identifier: Apache-2.0
//! Intel BE201 Wi-Fi (`8086:7740`): wake the card, read which card and radio it is,
//! load its firmware and wait for it to run, and tell the kernel how far that came, so
//! that Settings can show it. It does not yet carry any traffic. See `docs/wifi-plan.md`.
#![no_std]
#![no_main]

const VENDOR: u16 = 0x8086;
const DEVICE: u16 = 0x7740;
/// Intel's own file for this card and radio, unchanged; see `docs/third-party.md`.
static FIRMWARE: &[u8] =
    include_bytes!("../../third_party/firmware/iwlwifi/iwlwifi-bz-b0-fm-c0-c107.ucode");
/// The card and radio that file is for: chip step B and radio step C.
const FOR_REVISION: u32 = 0x461;
const FOR_RADIO: u32 = 0x0011_2200;
/// What Settings is told once the firmware has been tried.
const RUNS: u32 = 6;
const DOES_NOT_RUN: u32 = 7;
/// Receive buffers listed for the card, of the 512 its list has room for.
const BUFFERS: usize = 8;
const PAGE: usize = 4096;
/// The pages asked for at once, the most one request gives.
const CHUNK: usize = 256;

/// Memory the card may reach, handed out in whole pages from large pieces. It is never
/// given back: the card goes on using it.
struct Pool {
    va: u64,
    pa: u64,
    left: usize,
}

impl Pool {
    fn take(&mut self, bytes: usize) -> Option<(u64, u64)> {
        let size = bytes.max(1).div_ceil(PAGE) * PAGE;
        if size > self.left {
            let pages = CHUNK;
            let mut pa = 0u64;
            let va = zelqa_rt::dma_alloc(pages as u64, &mut pa);
            if va >= u64::MAX - 64 || va == 0 || pa == 0 {
                return None;
            }
            *self = Pool {
                va,
                pa,
                left: pages * PAGE,
            };
        }
        let got = (self.va, self.pa);
        self.va += size as u64;
        self.pa += size as u64;
        self.left -= size;
        Some(got)
    }

    /// A piece that holds `data`.
    fn holding(&mut self, data: &[u8]) -> Option<u64> {
        let (va, pa) = self.take(data.len())?;
        // SAFETY: `va` is the start of at least `data.len()` bytes mapped for this Task.
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), va as *mut u8, data.len()) };
        Some(pa)
    }
}

fn store(va: u64, bytes: &[u8]) {
    for (i, byte) in bytes.iter().enumerate() {
        // SAFETY: the callers pass pieces of the pool at least as long as `bytes`.
        unsafe { core::ptr::write_volatile((va + i as u64) as *mut u8, *byte) };
    }
}

/// Where the receive side of the shared memory is mapped.
struct Ring {
    status: u64,
    used: u64,
    free: u64,
    /// Each buffer, as this Task sees it and as the card does.
    buffers: [(u64, u64); BUFFERS],
}

/// A line of the free list: the buffer's name and where the card finds it.
fn list_free(free: u64, at: usize, number: u16, buffer: u64) {
    let mut entry = [0u8; 16];
    entry[..2].copy_from_slice(&number.to_le_bytes());
    entry[8..].copy_from_slice(&buffer.to_le_bytes());
    store(free + 16 * at as u64, &entry);
}

impl zelqa_wifi::rx::Shared for Ring {
    fn done(&mut self) -> u16 {
        // SAFETY: the status page of the pool, mapped for this Task.
        unsafe { core::ptr::read_volatile(self.status as *const u16) & 0x0fff }
    }
    fn used(&mut self, at: usize) -> (u16, bool) {
        let entry = self.used + 4 * (at % 512) as u64;
        // SAFETY: the used list has 512 entries of four bytes, and `at` is below that.
        unsafe {
            let number = core::ptr::read_volatile(entry as *const u16);
            let flags = core::ptr::read_volatile((entry + 2) as *const u8);
            (number, flags & 1 != 0)
        }
    }
    fn take(&mut self, number: u16, into: &mut [u8; zelqa_wifi::rx::BUFFER]) {
        let from = self.buffers[usize::from(number - 1) % BUFFERS].0;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        for (i, byte) in into.iter_mut().enumerate() {
            // SAFETY: the buffer is a page of the pool, mapped for this Task.
            *byte = unsafe { core::ptr::read_volatile((from + i as u64) as *const u8) };
        }
    }
    fn give(&mut self, at: usize, number: u16) {
        let (mine, buffer) = self.buffers[usize::from(number - 1) % BUFFERS];
        // Emptied, so that what was in it is not heard again.
        store(mine, &[0; zelqa_wifi::rx::BUFFER]);
        list_free(self.free, at, number, buffer);
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    }
}

/// The command ring and the one page its commands are written in.
struct Orders {
    ring: u64,
    page: (u64, u64),
    index: u16,
}

impl Orders {
    /// Puts one command in the ring and tells the card.
    fn send(&mut self, card: &mut Mapped, command: zelqa_wifi::tx::Command<'_>) -> bool {
        use zelqa_wifi::tx;
        let mut bytes = [0u8; tx::COMMAND];
        let mut descriptor = [0u8; tx::DESCRIPTOR];
        if tx::build(&mut bytes, &mut descriptor, self.page.1, self.index, command).is_none() {
            return false;
        }
        store(self.page.0, &bytes);
        let slot = u64::from(self.index) % (1 << zelqa_wifi::boot::COMMANDS_LOG2);
        store(self.ring + slot * tx::DESCRIPTOR as u64, &descriptor);
        self.index = self.index.wrapping_add(1);
        zelqa_wifi::ring_commands(card, self.index);
        true
    }
}

/// Lays out in memory all the card reads when it starts, and gives where it answers
/// and where it is told things.
fn lay_out(hw_rev: u32) -> Option<(zelqa_wifi::Launch, Ring, Orders)> {
    use zelqa_wifi::{boot, fw};
    let firmware = fw::parse(FIRMWARE).ok()?;
    let mut pool = Pool {
        va: 0,
        pa: 0,
        left: 0,
    };
    let mut placed = [0u64; fw::MOST_SECTIONS];
    for (at, section) in placed.iter_mut().zip(firmware.sections()) {
        *at = pool.holding(section.data)?;
    }
    let loader = pool.holding(firmware.loader)?;
    // The list of free buffers (512 of 16 bytes) and the buffers themselves.
    let (free_va, free) = pool.take(512 * 16)?;
    let mut buffers = [(0u64, 0u64); BUFFERS];
    for (i, buffer) in buffers.iter_mut().enumerate() {
        *buffer = pool.take(PAGE)?;
        list_free(free_va, i, i as u16 + 1, buffer.1);
    }
    let (scratch_va, scratch) = pool.take(boot::SCRATCH)?;
    let mut area = [0u8; boot::SCRATCH];
    boot::scratch(&mut area, hw_rev, free, &firmware, &placed).ok()?;
    store(scratch_va, &area);
    let info = pool.take(PAGE)?.1;
    let (used_va, used_buffers) = pool.take(512 * 4)?;
    let (status_va, receive_status) = pool.take(PAGE)?;
    let (ring_va, commands) = pool.take(256 << boot::COMMANDS_LOG2)?;
    let orders = Orders {
        ring: ring_va,
        page: pool.take(PAGE)?,
        index: 0,
    };
    let places = boot::Places {
        scratch,
        info,
        used_buffers,
        receive_status,
        commands,
    };
    let (context_va, context) = pool.take(boot::CONTEXT)?;
    let mut told = [0u8; boot::CONTEXT];
    boot::context(&mut told, places);
    store(context_va, &told);
    core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
    let launch = zelqa_wifi::Launch {
        context,
        loader,
        loader_length: firmware.loader.len() as u32,
        buffers: BUFFERS as u32,
    };
    let ring = Ring {
        status: status_va,
        used: used_va,
        free: free_va,
        buffers,
    };
    Some((launch, ring, orders))
}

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

/// The messages written to the log: enough to see what came first.
const SHOWN: u32 = 8;

fn report((group, command, length, first): (u8, u8, u32, [u8; 4])) {
    let mut line = *b"iwlwifi: message group 00000000 command 00000000 length 00000000 first 00000000\n";
    hex(&mut line[23..31], u32::from(group));
    hex(&mut line[40..48], u32::from(command));
    hex(&mut line[56..64], length);
    hex(&mut line[71..79], u32::from_le_bytes(first));
    let _ = zelqa_rt::write(&line);
}

/// A command that changes nothing: the card sends back what it was given.
const ECHO: zelqa_wifi::tx::Command<'static> = zelqa_wifi::tx::Command {
    group: 1,
    command: 3,
    data: b"ZELQ",
};

/// The first messages heard, to be said once more.
type Kept = [(u8, u8, u32, [u8; 4]); SHOWN as usize];

/// Hears the firmware for `time_us`, listing the buffers again as they are used. Sets
/// `answered` when the echo's answer is among what came.
fn hear(
    card: &mut Mapped,
    ring: &mut Ring,
    receive: &mut zelqa_wifi::rx::Receive,
    (heard, first, answered): (&mut u32, &mut Kept, &mut bool),
    time_us: u64,
) {
    use zelqa_wifi::Card as _;
    let until = card.now_us() + time_us;
    while card.now_us() < until {
        let new = receive.poll(ring, &mut |message| {
            let echo = (message.group, message.command) == (ECHO.group, ECHO.command);
            if echo && message.sequence == zelqa_wifi::tx::sequence(0) {
                *answered = true;
            }
            if let Some(kept) = first.get_mut(*heard as usize) {
                let mut start = [0u8; 4];
                for (to, from) in start.iter_mut().zip(message.data) {
                    *to = *from;
                }
                *kept = (message.group, message.command, message.data.len() as u32, start);
                report(*kept);
            }
            *heard = heard.saturating_add(1);
        });
        if new {
            zelqa_wifi::listed(card, receive.listed());
        }
        card.wait_us(10_000);
    }
}

/// Hears the firmware after it has started, and says one harmless thing to it.
fn listen(card: &mut Mapped, ring: &mut Ring, orders: &mut Orders) {
    use zelqa_wifi::Card as _;
    let mut receive = zelqa_wifi::rx::Receive::new(BUFFERS as u16);
    zelqa_wifi::listed(card, receive.listed());
    let mut heard = 0u32;
    let mut first: Kept = [(0, 0, 0, [0; 4]); SHOWN as usize];
    let mut answered = false;
    let what = (&mut heard, &mut first, &mut answered);
    hear(card, ring, &mut receive, what, 1_000_000);
    zelqa_rt::say("iwlwifi: asking for an echo\n");
    let sent = orders.send(card, ECHO);
    let what = (&mut heard, &mut first, &mut answered);
    hear(card, ring, &mut receive, what, 1_000_000);
    let mut count = *b"iwlwifi: heard 00000000 messages\n";
    hex(&mut count[15..23], heard);
    let mut echo = *b"iwlwifi: echo answered 0 causes 00000000\n";
    echo[23] = b'0' + u8::from(sent && answered);
    hex(&mut echo[32..40], card.read(0x008));
    let _ = zelqa_rt::write(&count);
    let _ = zelqa_rt::write(&echo);
    // Said once more when the starting is over, so that one photograph holds it all
    // though other lines have passed since.
    card.wait_us(12_000_000);
    zelqa_rt::say("iwlwifi: ---- once more for the photograph ----\n");
    for &kept in first.iter().take(heard as usize) {
        report(kept);
    }
    let _ = zelqa_rt::write(&count);
    let _ = zelqa_rt::write(&echo);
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
        let mut card = Mapped { base, gate };
        let got = zelqa_wifi::probe(&mut card);
        let _ = zelqa_rt::radio_tell(handle, got.state as u32, got.hw_rev, got.rf_id);
        let mut line = *b"iwlwifi: state 0 rev 00000000 radio 00000000\n";
        line[15] = b'0' + got.state as u8;
        hex(&mut line[21..29], got.hw_rev);
        hex(&mut line[36..44], got.rf_id);
        let _ = zelqa_rt::write(&line);
        // The firmware is only given to the card it was made for.
        if got.state != zelqa_wifi::State::Awake
            || got.hw_rev & 0xffff != FOR_REVISION
            || got.rf_id & 0x00ff_ff00 != FOR_RADIO
        {
            done();
        }
        let Some((launch, mut ring, mut orders)) = lay_out(got.hw_rev) else {
            zelqa_rt::say("iwlwifi: no memory for the firmware\n");
            done();
        };
        zelqa_rt::say("iwlwifi: starting the firmware\n");
        let started = zelqa_wifi::start(&mut card, launch);
        let state = if started.alive { RUNS } else { DOES_NOT_RUN };
        let _ = zelqa_rt::radio_tell(handle, state, got.hw_rev, got.rf_id);
        let mut line = *b"iwlwifi: alive 0 causes 00000000 loader 00000000\n";
        line[15] = b'0' + u8::from(started.alive);
        hex(&mut line[24..32], started.causes);
        hex(&mut line[40..48], started.loader);
        let _ = zelqa_rt::write(&line);
        if started.alive {
            listen(&mut card, &mut ring, &mut orders);
        }
        done();
    }
}
