// SPDX-License-Identifier: Apache-2.0
//! Intel BE201 Wi-Fi (`8086:7740`): wake the card, read which card and radio it is,
//! load its firmware, set it up and listen for the networks around, and tell the kernel
//! how far that came, so that Settings can show it. When asked it joins a network with a
//! password (`link.rs`) and carries the kernel's frames. See `docs/wifi-plan.md`.
#![no_std]
#![no_main]

mod link;

use link::Link;
use zelqa_wifi::{Card as _, Causes, Signals, air, join, scan, talk};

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
const BUFFERS: usize = 64;
const PAGE: usize = 4096;
/// The pages asked for at once, the most one request gives.
const CHUNK: usize = 256;

/// The most pieces of [`CHUNK`] pages asked for: 16 MiB.
const CHUNKS: usize = 16;

/// Memory the card may reach, handed out in whole pages from large pieces. It is not
/// given back while the card may be using it; once the card is stopped all of it can be
/// handed out anew.
struct Pool {
    chunks: [(u64, u64); CHUNKS],
    count: usize,
    /// The piece handed out from, and how far into it.
    at: usize,
    used: usize,
}

impl Pool {
    const fn new() -> Self {
        Pool {
            chunks: [(0, 0); CHUNKS],
            count: 0,
            at: 0,
            used: 0,
        }
    }

    /// Only for a card that is stopped.
    fn anew(&mut self) {
        (self.at, self.used) = (0, 0);
    }

    fn take(&mut self, bytes: usize) -> Option<(u64, u64)> {
        let size = bytes.max(1).div_ceil(PAGE) * PAGE;
        if size > CHUNK * PAGE {
            return None;
        }
        if self.at < self.count && self.used + size > CHUNK * PAGE {
            (self.at, self.used) = (self.at + 1, 0);
        }
        if self.at == self.count {
            let mut pa = 0u64;
            let place = self.chunks.get_mut(self.count)?;
            let va = zelqa_rt::dma_alloc(CHUNK as u64, &mut pa);
            if va >= u64::MAX - 64 || va == 0 || pa == 0 {
                return None;
            }
            *place = (va, pa);
            self.count += 1;
        }
        let (va, pa) = self.chunks[self.at];
        let from = self.used as u64;
        self.used += size;
        // SAFETY: `size` bytes from here are inside a piece mapped for this Task.
        unsafe { core::ptr::write_bytes((va + from) as *mut u8, 0, size) };
        Some((va + from, pa + from))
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

/// The command ring and the pages its commands are written in.
struct Orders {
    ring: u64,
    pages: (u64, u64),
    index: u16,
}

/// Commands that can be written at once, each in its own part of the pages.
const WRITTEN: u64 = 16;

impl Orders {
    /// Puts one command in the ring and tells the card.
    fn send(&mut self, card: &mut Mapped, (group, command): (u8, u8), data: &[u8]) -> bool {
        use zelqa_wifi::tx;
        let mut bytes = [0u8; tx::COMMAND];
        let mut descriptor = [0u8; tx::DESCRIPTOR];
        let own = u64::from(self.index) % WRITTEN * tx::COMMAND as u64;
        let order = tx::Command {
            group,
            command,
            data,
        };
        let at = self.pages.1 + own;
        if tx::build(&mut bytes, &mut descriptor, at, self.index, order).is_none() {
            return false;
        }
        store(self.pages.0 + own, &bytes);
        let slot = u64::from(self.index) % (1 << zelqa_wifi::boot::COMMANDS_LOG2);
        store(self.ring + slot * tx::DESCRIPTOR as u64, &descriptor);
        self.index = self.index.wrapping_add(1);
        zelqa_wifi::ring_commands(card, self.index);
        true
    }
}

/// What is needed to go on once the firmware runs.
struct Later {
    orders: Orders,
    pool: Pool,
    /// The scratch area, where the card is told of the extra file.
    scratch: u64,
    radio_set_up: [u8; 28],
    /// How the radio is built, as the firmware file says.
    radio: u32,
    /// The data the firmware asks for, from inside its own file.
    extra: &'static [u8],
    /// Where each processor writes what went wrong.
    errors: (u32, u32),
    /// The keys of the connection there is.
    handshake: Option<zelqa_wpa::Handshake>,
}

/// Lays out in memory all the card reads when it starts, and gives where it answers
/// and where it is told things.
fn lay_out(hw_rev: u32, mut pool: Pool) -> Option<(zelqa_wifi::Launch, Ring, Later)> {
    use zelqa_wifi::{boot, fw};
    let firmware = fw::parse(FIRMWARE).ok()?;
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
        pages: pool.take(WRITTEN as usize * zelqa_wifi::tx::COMMAND)?,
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
    let later = Later {
        orders,
        pool,
        scratch: scratch_va,
        radio_set_up: zelqa_wifi::init::radio_data(&firmware),
        radio: firmware.radio,
        extra: firmware.extra,
        errors: firmware.errors,
        handshake: None,
    };
    Some((launch, ring, later))
}

struct Mapped {
    base: u64,
    /// Rung by the alarm that ends a wait.
    gate: u64,
    handle: u64,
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
    let mut line =
        *b"iwlwifi: message group 00000000 command 00000000 length 00000000 first 00000000\n";
    hex(&mut line[23..31], u32::from(group));
    hex(&mut line[40..48], u32::from(command));
    hex(&mut line[56..64], length);
    hex(&mut line[71..79], u32::from_le_bytes(first));
    let _ = zelqa_rt::write(&line);
}

/// The lines that say how far it came, kept to be said once more.
struct Story {
    lines: [([u8; LINE], usize); LINES],
    count: usize,
}

const LINE: usize = 120;
const LINES: usize = 64;

impl Story {
    const fn new() -> Self {
        Story {
            lines: [([0; LINE], 0); LINES],
            count: 0,
        }
    }

    /// Says `text` and then each number in hexadecimal.
    fn tell(&mut self, text: &str, numbers: &[u32]) {
        let mut line = [0u8; LINE];
        let mut length = 0;
        for &byte in b"iwlwifi: ".iter().chain(text.as_bytes()) {
            line[length] = byte;
            length += 1;
        }
        for &number in numbers {
            if length + 10 > LINE {
                break;
            }
            line[length] = b' ';
            hex(&mut line[length + 1..length + 9], number);
            length += 9;
        }
        line[length] = b'\n';
        self.keep(line, length + 1);
    }

    /// Says `text` as it is, with what a stranger may have put in it made harmless.
    fn say(&mut self, text: &[u8]) {
        let mut line = [0u8; LINE];
        let mut length = 0;
        for &byte in b"iwlwifi: ".iter().chain(text).take(LINE - 1) {
            line[length] = if byte < 0x20 || byte == 0x7f {
                b'?'
            } else {
                byte
            };
            length += 1;
        }
        line[length] = b'\n';
        self.keep(line, length + 1);
    }

    fn keep(&mut self, line: [u8; LINE], length: usize) {
        let _ = zelqa_rt::write(&line[..length]);
        if let Some(kept) = self.lines.get_mut(self.count) {
            *kept = (line, length);
            self.count += 1;
        }
    }

    /// The lines for the desktop, without what they all begin with and with short
    /// numbers. Gives how much was written.
    fn write(&self, out: &mut [u8]) -> usize {
        let mut at = 0;
        for (line, length) in &self.lines[..self.count] {
            let line = &line[..*length];
            let line = line.strip_prefix(b"iwlwifi: ").unwrap_or(line);
            if at + line.len() > out.len() {
                break;
            }
            for word in line.trim_ascii_end().split(|&b| b == b' ') {
                let number = word.len() == 8 && word.iter().all(u8::is_ascii_hexdigit);
                let zeros = word.iter().take(7).take_while(|&&b| number && b == b'0');
                let word = &word[zeros.count()..];
                out[at..at + word.len()].copy_from_slice(word);
                out[at + word.len()] = b' ';
                at += word.len() + 1;
            }
            out[at - 1] = b'\n';
        }
        at.saturating_sub(1)
    }

    fn again(&self) {
        // Two lines at a time, so that a photograph of the screen holds them all.
        for pair in self.lines[..self.count].chunks(2) {
            let mut both = [0u8; 2 * LINE];
            let mut at = 0;
            for (line, length) in pair {
                both[at..at + length].copy_from_slice(&line[..*length]);
                at += length;
            }
            let _ = zelqa_rt::write(&both[..at.saturating_sub(1)]);
        }
    }
}

/// The receive side, and what has come through it.
struct Ear {
    ring: Ring,
    receive: zelqa_wifi::rx::Receive,
    heard: u32,
    first: [(u8, u8, u32, [u8; 4]); SHOWN as usize],
    alive: Option<zelqa_wifi::init::Alive>,
    signals: Signals,
    country: Option<scan::Country>,
    around: air::Around,
    /// Frames from the air, whatever they were.
    frames: u32,
    /// Whether the last scan was done and not stopped.
    scanned: bool,
    /// The first bytes of the last answer waited for.
    answer: ([u8; 16], usize),
    /// Whether the air is kept on the network's channel.
    stays: bool,
    /// The order to go by the country the firmware has heard this is.
    here: Option<[u8; 28]>,
    /// The connection there is, or is being made.
    link: Option<Link>,
}

/// What is waited for: a message of a kind, or the answer to a command.
#[derive(Clone, Copy)]
enum Wanted {
    Kind((u8, u8)),
    Answer {
        command: u8,
        sequence: u16,
    },
    /// Something the connection waits for.
    Link,
    /// Nothing: what there is is taken in.
    Nothing,
}

impl Ear {
    /// Hears the firmware until `wanted` comes, it reports an error or `time_us` has
    /// passed, listing the buffers again as they are used. `true` when it came.
    fn hear(&mut self, card: &mut Mapped, wanted: Wanted, time_us: u64) -> bool {
        let until = card.now_us() + time_us;
        loop {
            let over = card.now_us() >= until || Causes::read(card).over(self.signals);
            // Also once after the time or an error: what came before it counts.
            if self.take(card, wanted) {
                return true;
            }
            if over {
                return false;
            }
            card.wait_us(10_000);
        }
    }

    fn take(&mut self, card: &mut Mapped, wanted: Wanted) -> bool {
        use zelqa_wifi::init;
        let mut came = false;
        let Ear {
            ring,
            receive,
            heard,
            first,
            alive,
            country,
            around,
            frames,
            scanned,
            answer,
            stays,
            here,
            link,
            ..
        } = self;
        let new = receive.poll(ring, &mut |message| {
            let kind = (message.group, message.command);
            came |= match wanted {
                Wanted::Kind(wanted) => kind == wanted,
                Wanted::Answer { command, sequence } => {
                    let it = message.command == command && message.sequence == sequence;
                    if it {
                        let length = message.data.len().min(answer.0.len());
                        answer.0[..length].copy_from_slice(&message.data[..length]);
                        answer.1 = length;
                    }
                    it
                }
                Wanted::Link | Wanted::Nothing => false,
            };
            match kind {
                init::ALIVE => *alive = init::alive(message.data),
                scan::COUNTRY => *country = scan::Country::read(message.data),
                scan::SCANNED => *scanned = scan::scanned_all(message.data),
                air::FRAME => {
                    *frames = frames.saturating_add(1);
                    if let Some(network) = air::network(message.data) {
                        around.heard(network);
                    }
                    if let Some(link) = link {
                        came |= link.hear(message.data) && matches!(wanted, Wanted::Link);
                    }
                }
                scan::COUNTRY_HEARD => *here = scan::country_data(message.data),
                join::STAYS => *stays = join::stays(message.data),
                join::SENT => {
                    if let Some(link) = link {
                        came |= link.sent(message.data) && matches!(wanted, Wanted::Link);
                    }
                }
                _ => {}
            }
            if let Some(kept) = first.get_mut(*heard as usize) {
                let mut start = [0u8; 4];
                for (to, from) in start.iter_mut().zip(message.data) {
                    *to = *from;
                }
                let length = message.data.len() as u32;
                *kept = (message.group, message.command, length, start);
                report(*kept);
            }
            *heard = heard.saturating_add(1);
        });
        if new {
            zelqa_wifi::listed(card, self.receive.listed());
        }
        came
    }
}

/// Puts the extra data where the card can take it, and says it is there. `false` when
/// none of it is for this card or there is no room; the card is told even so, as it
/// waits to be.
fn give_extra_file(card: &mut Mapped, later: &mut Later, name: [u32; 3], revs: (u32, u32)) -> bool {
    let placed = place_extra(later, name, revs).is_some();
    zelqa_wifi::init::kick_pnvm(card);
    placed
}

fn place_extra(later: &mut Later, name: [u32; 3], (hw_rev, rf_id): (u32, u32)) -> Option<()> {
    use zelqa_wifi::{init, pnvm};
    let chip = (hw_rev >> 4) as u16 & 0x0fff;
    let radio = (rf_id >> 12) as u16 & 0x0fff;
    let found = pnvm::find(later.extra, name, chip, radio)?;
    let mut addresses = [0u8; 8 * init::ADDRESSES];
    let mut bytes = 0u32;
    for (i, piece) in found.all().iter().enumerate() {
        let at = later.pool.holding(piece)?;
        addresses[8 * i..8 * i + 8].copy_from_slice(&at.to_le_bytes());
        bytes += piece.len() as u32;
    }
    let list = later.pool.holding(&addresses)?;
    store(
        later.scratch + init::PNVM_AT as u64,
        &init::pnvm_place(list, bytes),
    );
    Some(())
}

/// Says what the card says of itself just now: its causes, and where its processors are.
fn tell_state(card: &mut Mapped, story: &mut Story, after: &str) {
    let causes = Causes::read(card);
    let first = zelqa_wifi::processors(card);
    let then = zelqa_wifi::processors(card);
    story.tell(
        after,
        &[
            causes.one,
            causes.data,
            causes.other,
            first[0],
            then[0],
            first[1],
            then[1],
        ],
    );
}

/// Sets the card up as far as is written, and says after each step how it went. `true`
/// when the firmware said that all of it is done.
fn set_up(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    story: &mut Story,
    revs: (u32, u32),
) -> bool {
    use zelqa_wifi::init;
    let came = ear.hear(card, Wanted::Kind(init::ALIVE), 1_000_000);
    story.tell("first message", &[u32::from(came)]);
    tell_state(card, story, "state");
    let Some(alive) = ear.alive.filter(|a| a.status == init::ALIVE_OK) else {
        return false;
    };
    story.tell(
        "tables at, name",
        &[
            alive.lower_errors,
            alive.upper_errors,
            alive.name[0],
            alive.name[1],
            alive.name[2],
        ],
    );
    // A card that gives no name asks for no data.
    if alive.name != [0; 3] {
        let given = give_extra_file(card, later, alive.name, revs);
        let taken = ear.hear(card, Wanted::Kind(init::PNVM_TAKEN), 2_000_000);
        story.tell(
            "extra data given, taken",
            &[u32::from(given), u32::from(taken)],
        );
        tell_state(card, story, "state");
        if !taken {
            return false;
        }
    }
    let (extended, radio) = (init::EXTENDED_SETUP, init::RADIO_SETUP);
    let sent = later.orders.send(card, extended, &init::EXTENDED_DATA)
        && later.orders.send(card, radio, &later.radio_set_up);
    let done = sent && ear.hear(card, Wanted::Kind(init::SET_UP), 3_000_000);
    story.tell("set up", &[u32::from(done)]);
    tell_state(card, story, "state");
    done
}

/// Gives one command and waits for its answer.
fn order(card: &mut Mapped, ear: &mut Ear, later: &mut Later, kind: (u8, u8), data: &[u8]) -> bool {
    let wanted = Wanted::Answer {
        command: kind.1,
        sequence: zelqa_wifi::tx::sequence(later.orders.index),
    };
    later.orders.send(card, kind, data) && ear.hear(card, wanted, 1_000_000)
}

/// Makes the card ready to listen: `None` when an order was not answered, and then the
/// story says which.
fn prepare(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    story: &mut Story,
) -> Option<(scan::Country, [u8; 6])> {
    let address = scan::address(card);
    story.tell(
        "radio let on, has an address",
        &[
            u32::from(zelqa_wifi::radio_let_on(card)),
            u32::from(address.is_some()),
        ],
    );
    let address = address?;
    let antennas = scan::antennas_data(later.radio);
    let listening = scan::scan_setup_data(later.radio);
    let station = scan::station_data(address);
    let link = scan::link_data(address);
    let orders: [((u8, u8), &[u8]); 8] = [
        (scan::COUNTRY, &scan::COUNTRY_DATA),
        (scan::ANTENNAS, &antennas),
        (scan::BLUETOOTH, &scan::BLUETOOTH_DATA),
        (scan::CLOCK, &scan::CLOCK_DATA),
        (scan::SCAN_SETUP, &listening),
        (scan::POWER, &scan::POWER_DATA),
        (scan::STATION, &station),
        (scan::LINK, &link),
    ];
    for (kind, data) in orders {
        if !order(card, ear, later, kind, data) {
            story.tell("no answer to", &[u32::from(kind.0), u32::from(kind.1)]);
            tell_state(card, story, "state");
            return None;
        }
    }
    let country = ear.country;
    let channels = country.map_or(0, |c| c.channels().len()) as u32;
    let letters = country.map_or(0, |c| u16::from_be_bytes(c.letters));
    story.tell("ready: country, channels", &[u32::from(letters), channels]);
    country.filter(|_| channels > 0).map(|c| (c, address))
}

/// Listens once through all channels. `true` when the firmware says it did.
fn listen_around(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    story: &mut Story,
    (country, address): (scan::Country, [u8; 6]),
) -> bool {
    ear.scanned = false;
    let data = scan::scan_data(&country, address);
    let taken = order(card, ear, later, scan::SCAN, &data);
    let through = taken && ear.hear(card, Wanted::Kind(scan::SCANNED), 20_000_000);
    story.tell(
        "scan taken, through, whole, frames, senders",
        &[
            u32::from(taken),
            u32::from(through),
            u32::from(ear.scanned),
            ear.frames,
            ear.around.count() as u32,
        ],
    );
    if !through {
        tell_state(card, story, "state");
    }
    through && ear.scanned
}

/// Goes by the rules of the country the firmware has heard this is, if it has: until
/// then it goes by those that hold everywhere, and sends on few channels.
fn go_by_country(card: &mut Mapped, ear: &mut Ear, later: &mut Later, story: &mut Story) {
    let Some(data) = ear.here.take() else {
        return;
    };
    let before = ear.country;
    let taken = order(card, ear, later, scan::COUNTRY, &data);
    let known = ear.country.filter(|c| !c.channels().is_empty());
    ear.country = known.or(before);
    let letters = known.map_or(0, |c| u16::from_be_bytes(c.letters));
    let channels = known.map_or(0, |c| c.channels().len());
    story.tell(
        "country heard, taken, now, channels",
        &[
            u32::from(data[1]) << 8 | u32::from(data[0]),
            u32::from(taken),
            u32::from(letters),
            channels as u32,
        ],
    );
}

/// Networks written to the log, the strongest first.
const NAMED: usize = 20;

fn tell_networks(around: &air::Around, story: &mut Story) {
    for network in around.named().take(NAMED) {
        let mut line = *b"net -000 dBm channel 000 lock 0                                 ";
        const AT: usize = 32;
        decimal(&mut line[5..8], network.strength.unsigned_abs());
        decimal(&mut line[21..24], network.channel);
        line[30] = b'0' + network.lock as u8;
        let name = network.name();
        line[AT..AT + name.len()].copy_from_slice(name);
        story.say(&line[..AT + name.len()]);
    }
}

fn decimal(out: &mut [u8], mut value: u8) {
    for digit in out.iter_mut().rev() {
        *digit = b'0' + value % 10;
        value /= 10;
    }
}

/// The first words of the two tables where the firmware writes what went wrong.
fn tell_errors(card: &mut Mapped, (lower, upper): (u32, u32), story: &mut Story) {
    for (text, at) in [("lower errors", lower), ("upper errors", upper)] {
        let mut words = [0u32; 14];
        zelqa_wifi::init::read_memory(card, at, &mut words);
        story.tell(text, &words[..9]);
        story.tell("and", &words[9..]);
    }
}

/// Hears the firmware after it has started and takes it as far as is written.
fn listen(
    card: &mut Mapped,
    ring: Ring,
    later: &mut Later,
    revs: (u32, u32),
    signals: Signals,
    story: &mut Story,
) -> Option<(Ear, Option<(scan::Country, [u8; 6])>)> {
    let mut ear = Ear {
        ring,
        receive: zelqa_wifi::rx::Receive::new(BUFFERS as u16),
        heard: 0,
        first: [(0, 0, 0, [0; 4]); SHOWN as usize],
        alive: None,
        signals,
        country: None,
        around: air::Around::new(),
        frames: 0,
        scanned: false,
        answer: ([0; 16], 0),
        stays: false,
        here: None,
        link: None,
    };
    zelqa_wifi::listed(card, ear.receive.listed());
    let done = set_up(card, &mut ear, later, story, revs);
    let ready = if done {
        prepare(card, &mut ear, later, story)
    } else {
        None
    };
    let scanned = ready.is_some_and(|ready| listen_around(card, &mut ear, later, story, ready));
    tell_networks(&ear.around, story);
    if let Some(alive) = ear.alive.filter(|_| !scanned) {
        tell_errors(card, (alive.lower_errors, alive.upper_errors), story);
    }
    // Each message as its group, its number and its length.
    let mut kinds = [0u32; SHOWN as usize];
    let shown = ear.heard.min(SHOWN) as usize;
    for (kind, (group, command, length, _)) in kinds.iter_mut().zip(ear.first) {
        *kind = u32::from(group) << 24 | u32::from(command) << 16 | length & 0xffff;
    }
    story.tell("messages", &kinds[..shown]);
    done.then_some((ear, ready))
}

/// How long after the last word in the log it is all said once more.
const AGAIN_US: u64 = 12_000_000;

/// The network that is wanted, and its password.
struct Wish {
    text: [u8; 32 + 1 + 63],
    length: usize,
    /// Times it was lost or did not answer since it last worked.
    lost: u32,
}

impl Wish {
    /// Name and password with a line end between.
    fn read(text: &[u8]) -> Option<Self> {
        let mut wish = Wish {
            text: [0; 96],
            length: text.len(),
            lost: 0,
        };
        wish.text.get_mut(..text.len())?.copy_from_slice(text);
        wish.parts().map(|_| ())?;
        Some(wish)
    }

    fn parts(&self) -> Option<(&[u8], &str)> {
        let text = &self.text[..self.length];
        let end = text.iter().position(|&b| b == b'\n')?;
        let password = core::str::from_utf8(&text[end + 1..]).ok()?;
        Some((&text[..end], password))
    }
}

impl Drop for Wish {
    fn drop(&mut self) {
        self.text.fill(0);
        core::hint::black_box(&self.text);
    }
}

/// The desktop's side: where it asks and where it is answered.
struct Desk {
    gate: u64,
    to: Option<u64>,
    /// A network and password on their way in.
    coming: ([u8; 96], usize),
    wish: Option<Wish>,
    /// The wish is new, and not one that is already being seen to.
    new: bool,
    leave: bool,
    again: bool,
    stands: talk::Stands,
}

impl Desk {
    fn new() -> Self {
        Desk {
            gate: zelqa_rt::gate_create(),
            to: None,
            coming: ([0; 96], 0),
            wish: None,
            new: false,
            leave: false,
            again: false,
            stands: talk::Stands::Alone,
        }
    }

    /// Takes in one message, waiting for it.
    fn take(&mut self) {
        let (mut message, mut handle) = ([0u8; 32], 0u64);
        let n = zelqa_rt::recv_handle(self.gate, &mut message, &mut handle);
        let message = message.get(..n as usize).unwrap_or(&[]);
        if message == [talk::HELLO] && handle != 0 {
            if let Some(old) = self.to.replace(handle) {
                let _ = zelqa_rt::close(old);
            }
            return;
        }
        if handle != 0 {
            let _ = zelqa_rt::close(handle);
        }
        match message {
            [talk::AGAIN] => self.again = true,
            [talk::LEAVE] => {
                self.wish = None;
                self.leave = true;
            }
            _ => {
                let Some((last, data)) = talk::piece(talk::JOIN, message) else {
                    return;
                };
                let (room, length) = &mut self.coming;
                let end = *length + data.len();
                // One too long is no network: it is never read as one.
                if let Some(room) = room.get_mut(*length..end) {
                    room.copy_from_slice(data);
                }
                *length = end;
                if last {
                    self.wish = room.get(..end).and_then(Wish::read);
                    self.new = self.wish.is_some();
                    room.fill(0);
                    *length = 0;
                }
            }
        }
    }

    fn send(&self, kind: u8, text: &[u8]) {
        let Some(to) = self.to else {
            return;
        };
        for (message, length) in talk::pieces(kind, text) {
            // Waits when the desktop is behind: half a list is none. It gives back how much
            // was sent.
            if zelqa_rt::send(to, &message[..length]) >= u64::MAX - 64 {
                return;
            }
        }
    }

    fn send_list(&self, around: &air::Around) {
        let mut text = [0u8; talk::MOST];
        let length = around.write(&mut text);
        self.send(talk::LIST, &text[..length]);
    }

    fn send_log(&self, story: &Story) {
        let mut text = [0u8; talk::MOST];
        let length = story.write(&mut text);
        self.send(talk::LOG, &text[..length]);
    }

    /// Says how it stands with the network that was wanted.
    fn say(&mut self, stands: talk::Stands) {
        self.stands = stands;
        let mut text = [0u8; 34];
        text[0] = b'0' + stands as u8;
        text[1] = b'\n';
        let name = self.wish.as_ref().and_then(Wish::parts).map(|w| w.0);
        let name = name.unwrap_or(&[]);
        let length = 2 + name.len().min(32);
        text[2..length].copy_from_slice(&name[..length - 2]);
        self.send(talk::STANDING, &text[..length]);
    }
}

/// Loads the firmware anew and takes the card to where it has listened once for the
/// networks around: with one way of signalling and then the other, until one works.
/// `running` is how a card that runs already signals: it is stopped first.
fn bring_up(
    card: &mut Mapped,
    pool: &mut Option<Pool>,
    running: &mut Option<Signals>,
    revs: (u32, u32),
    story: &mut Story,
) -> (bool, Option<(Ear, Later, (scan::Country, [u8; 6]))>) {
    // How long to let it rest first, and whether to reset all of it. As it is, twice;
    // then one that was left stuck by the system before this may need more. On the HP a
    // plain start has worked where those after a whole reset did not.
    const WAYS: [(u64, bool); 4] = [
        (0, false),
        (500_000, false),
        (100_000, true),
        (2_000_000, false),
    ];
    let signals = Signals::Own;
    let mut runs = false;
    for (rest, whole) in WAYS {
        if let Some(before) = running.take() {
            let stopped = zelqa_wifi::stop(card, before);
            story.tell(
                "stopped: firmware, bus, ours",
                &[
                    u32::from(stopped.firmware),
                    u32::from(stopped.bus),
                    u32::from(stopped.ours),
                ],
            );
        }
        if rest > 0 {
            card.wait_us(rest);
        }
        if whole {
            let reset = zelqa_rt::dev_reset(card.handle, card.gate);
            let state = zelqa_wifi::probe(card).state;
            story.tell("whole card reset, state", &[u32::from(reset), state as u32]);
        }
        // The card is stopped, or has not run yet: all of the memory is free.
        let mut memory = pool.take().unwrap_or(Pool::new());
        memory.anew();
        let Some((launch, ring, mut later)) = lay_out(revs.0, memory) else {
            story.tell("no memory for the firmware", &[]);
            break;
        };
        zelqa_rt::say("iwlwifi: starting the firmware\n");
        let started = zelqa_wifi::start(card, launch, signals);
        *running = Some(signals);
        runs |= started.alive;
        let own = u32::from(signals == Signals::Own);
        story.tell(
            "---- own messages, alive, causes, loader",
            &[
                own,
                u32::from(started.alive),
                started.causes,
                started.loader,
            ],
        );
        if !started.alive {
            story.tell("start words", &zelqa_wifi::start_words(card));
            tell_errors(card, later.errors, story);
        }
        // Also when it did not say so by its causes: its first message says it too.
        if let Some((ear, ready)) = listen(card, ring, &mut later, revs, signals, story) {
            let Some(ready) = ready else {
                *pool = Some(later.pool);
                return (true, None);
            };
            return (true, Some((ear, later, ready)));
        }
        *pool = Some(later.pool);
    }
    (runs, None)
}

/// Answers the desktop from here on: listens for networks when it asks, and joins the
/// one it names. Comes back when the card is to be started anew, with its memory.
fn serve(
    card: &mut Mapped,
    desk: &mut Desk,
    (mut ear, mut later, ready): (Ear, Later, (scan::Country, [u8; 6])),
    story: &mut Story,
    said: &mut bool,
) -> Pool {
    desk.send_list(&ear.around);
    loop {
        if desk.wish.is_some() && (desk.new || desk.stands == talk::Stands::Gone) {
            desk.new = false;
            join_wish(card, desk, &mut ear, &mut later, ready.1, story);
            // Whatever came of it, the card has a network's settings in it now.
            return later.pool;
        }
        let _ = zelqa_rt::alarm(desk.gate, AGAIN_US * 1_000);
        desk.take();
        if !*said && card.now_us() > 40_000_000 {
            *said = true;
            zelqa_rt::say("iwlwifi: ---- once more for the photograph ----\n");
            story.again();
        }
        if core::mem::take(&mut desk.leave) {
            desk.say(talk::Stands::Alone);
        }
        if core::mem::take(&mut desk.again) {
            ear.around.next_scan();
            go_by_country(card, &mut ear, &mut later, story);
            let ready = (ear.country.unwrap_or(ready.0), ready.1);
            if !listen_around(card, &mut ear, &mut later, story, ready) {
                zelqa_rt::say("iwlwifi: the scan did not go through\n");
            }
            desk.send_list(&ear.around);
        }
    }
}

/// Times in a row a network that was joined is tried once more by itself.
const TRIES: u32 = 5;

/// Joins the network that is wanted and carries its traffic until it is left or lost.
fn join_wish(
    card: &mut Mapped,
    desk: &mut Desk,
    ear: &mut Ear,
    later: &mut Later,
    own: [u8; 6],
    story: &mut Story,
) {
    use talk::Stands;
    let retry = desk.stands == Stands::Gone;
    // What is told from here on is about this.
    *story = Story::new();
    desk.say(Stands::Joining);
    let Some((name, password)) = desk.wish.as_ref().and_then(Wish::parts) else {
        return;
    };
    go_by_country(card, ear, later, story);
    let network = ear.around.best(name);
    story.tell(
        "---- joining: heard, joinable",
        &[
            u32::from(network.is_some()),
            u32::from(network.is_some_and(|n| n.joinable())),
        ],
    );
    let came = match network {
        None => Stands::Silent,
        Some(n) if !n.joinable() => Stands::NotKnown,
        Some(network) => match zelqa_wpa::master(password, name) {
            None => Stands::WrongPassword,
            Some(master) => link::join(card, ear, later, (network, own), master, story),
        },
    };
    story.tell("---- stands", &[came as u32]);
    desk.send_log(story);
    zelqa_rt::say("iwlwifi: ---- once more for the photograph ----\n");
    story.again();
    if came == Stands::Joined {
        if let Some(wish) = &mut desk.wish {
            wish.lost = 0;
        }
        desk.say(came);
        link::carry(card, desk, ear, later, story);
        if desk.wish.is_some() && !desk.new {
            // Lost, not left: it is tried again once the card has started anew.
            desk.say(Stands::Gone);
        }
        return;
    }
    let lost = desk.wish.as_mut().map_or(u32::MAX, |wish| {
        wish.lost += 1;
        wish.lost
    });
    // One that worked a moment ago may only be away for a while.
    if retry && matches!(came, Stands::Silent | Stands::Fault) && lost < TRIES {
        desk.say(Stands::Gone);
    } else {
        desk.say(came);
        desk.wish = None;
    }
}

/// `test=wifi-page`: there is no card, but the desktop is answered as if there were, by
/// the same code: three networks, of which one can be joined with one password.
fn pretend() -> ! {
    use air::{Lock, Network};
    let mut desk = Desk::new();
    let mut around = air::Around::new();
    for (name, strength, channel, lock) in [
        ("Kafé gjest", -72, 11, Lock::Open),
        ("Nabonett", -88, 1, Lock::Wpa3),
        ("Blåbærstua", -46, 100, Lock::Wpa2),
    ] {
        if let Some(network) = Network::pretended(name, strength, channel, lock) {
            around.heard(network);
        }
    }
    let told = zelqa_rt::radio_tell(u64::MAX, RUNS, FOR_REVISION, FOR_RADIO) == 0;
    if !told || zelqa_rt::reg_register_inbox(talk::SERVICE, desk.gate) != 0 {
        zelqa_rt::say("iwlwifi: the test could not begin\n");
        done();
    }
    loop {
        desk.take();
        if core::mem::take(&mut desk.again) {
            desk.send_list(&around);
        }
        if core::mem::take(&mut desk.new) {
            let wish = desk.wish.as_ref().and_then(Wish::parts);
            let right = wish == Some(("Blåbærstua".as_bytes(), "hemmelig1"));
            desk.say(talk::Stands::Joining);
            let mut story = Story::new();
            story.tell("---- pretended", &[u32::from(right)]);
            desk.send_log(&story);
            desk.say(match right {
                true => talk::Stands::Joined,
                false => talk::Stands::WrongPassword,
            });
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    if a0 & 1 << 39 != 0 {
        pretend();
    }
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
        let mut card = Mapped { base, gate, handle };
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
        run(&mut card, handle, (got.hw_rev, got.rf_id));
        done();
    }
}

/// Times a card that has worked is started over again when it does not come back.
const STARTS: u32 = 3;

/// Starts the card and serves the desktop, over again for as long as it starts.
fn run(card: &mut Mapped, handle: u64, revs: (u32, u32)) {
    let mut story = Story::new();
    let mut pool = None;
    let mut running = None;
    let mut said = false;
    let mut desk = Desk::new();
    let mut worked = false;
    let mut failed = 0u32;
    // From the start, so that the desktop can be told also of a card that does not run.
    if zelqa_rt::reg_register_inbox(talk::SERVICE, desk.gate) != 0 {
        zelqa_rt::say("iwlwifi: no name to be found by\n");
        return;
    }
    loop {
        let (runs, up) = bring_up(card, &mut pool, &mut running, revs, &mut story);
        let Some(up) = up else {
            failed = failed.saturating_add(1);
            desk.send_log(&story);
            // One that has worked is given another chance before it is given up.
            if worked && failed < STARTS {
                card.wait_us(2_000_000);
                continue;
            }
            let state = if runs { RUNS } else { DOES_NOT_RUN };
            let _ = zelqa_rt::radio_tell(handle, state, revs.0, revs.1);
            if failed == 1 {
                // Said once more when the starting is over, so that one photograph holds
                // it all though other lines have passed since.
                card.wait_us(AGAIN_US);
                zelqa_rt::say("iwlwifi: ---- once more for the photograph ----\n");
                story.again();
            }
            // Never given up for good: tried again now and then. The desktop is still
            // heard, and told why nothing happens.
            let next = card.now_us() + AGAIN_US;
            while card.now_us() < next {
                let _ = zelqa_rt::alarm(desk.gate, 1_000_000_000);
                desk.take();
                if core::mem::take(&mut desk.again) {
                    desk.send_log(&story);
                }
            }
            story = Story::new();
            continue;
        };
        failed = 0;
        let _ = zelqa_rt::radio_tell(handle, RUNS, revs.0, revs.1);
        if worked {
            // How the last joining went, and the start after it.
            desk.send_log(&story);
        }
        worked = true;
        pool = Some(serve(card, &mut desk, up, &mut story, &mut said));
    }
}
