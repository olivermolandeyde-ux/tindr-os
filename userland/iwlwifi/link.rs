// SPDX-License-Identifier: Apache-2.0
//! One connection to a network: the queues its frames are sent in, joining it, and
//! carrying the kernel's frames until it is left or lost.

use crate::{Desk, Ear, Later, Mapped, Story, Wanted, order, store, tell_state};
use zelqa_wifi::air::Network;
use zelqa_wifi::join::{self, Answer, Heard, Step};
use zelqa_wifi::{Card as _, Causes, talk::Stands, tx};
use zelqa_wpa::{ANSWER, Handshake, Keys, Outcome};

/// Bytes each frame has in its queue, with the order that sends it: data, and a frame
/// about the connection.
const SLOT: usize = 2048;
const SMALL_SLOT: usize = 512;
/// The longest frame on a cable without its checksum.
const LONGEST: usize = 1514;
/// Frames that carry keys, kept until they are answered.
const WAITING: usize = 4;
const KEY_FRAME: usize = 640;

/// A queue of frames to send.
struct Queue {
    number: u16,
    ring: u64,
    lengths: u64,
    bytes: (u64, u64),
    /// Bytes for each frame in it.
    slot: usize,
    next: u16,
    /// Frames sent that nothing has been heard of.
    out: u16,
}

pub struct Link {
    network: Network,
    own: [u8; 6],
    about: Option<Queue>,
    data: Option<Queue>,
    /// There are keys: only what was encrypted is taken.
    keyed: bool,
    /// The kernel takes the data.
    open: bool,
    /// The highest count heard with this machine's key, and with the one for all.
    counts: [Option<u64>; 2],
    answer: Option<Answer>,
    keys: [([u8; KEY_FRAME], usize); WAITING],
    waiting: usize,
    /// What became of the last frame, as the card says it, and how many in a row did
    /// not arrive.
    last: Option<(bool, u16)>,
    failed: u32,
    /// When the air stops being kept on the network's channel.
    kept_until: u64,
    /// Data frames taken in and sent, for the log.
    taken: u32,
    given: u32,
    /// Data frames from the network that could not be read, and the last one's words.
    unread: (u32, u32),
}

impl Link {
    fn new(network: Network, own: [u8; 6]) -> Self {
        Link {
            network,
            own,
            about: None,
            data: None,
            keyed: false,
            open: false,
            counts: [None; 2],
            answer: None,
            keys: [([0; KEY_FRAME], 0); WAITING],
            waiting: 0,
            last: None,
            failed: 0,
            kept_until: 0,
            taken: 0,
            given: 0,
            unread: (0, 0),
        }
    }

    /// Takes in a frame from the air. `true` when it is one that is waited for.
    pub fn hear(&mut self, message: &[u8]) -> bool {
        let heard = join::heard(message, self.network.address, self.own, self.keyed);
        let data = match heard {
            None => {
                if let Some(words) = join::unread(message, self.network.address) {
                    self.unread = (self.unread.0.saturating_add(1), words);
                }
                return false;
            }
            Some(Heard::Answer(answer)) => {
                self.answer = Some(answer);
                return true;
            }
            Some(Heard::Data(data)) => data,
        };
        // An old frame sent again has a count that was already heard.
        if let Some(count) = data.count {
            let last = &mut self.counts[usize::from(data.to != self.own)];
            if last.is_some_and(|last| count <= last) {
                return false;
            }
            *last = Some(count);
        }
        // The network sends this machine's own words to all back to it as well.
        if data.from == self.own {
            return false;
        }
        if let Some(keys) = data.data.strip_prefix(&join::KEY_FRAME) {
            let Some((room, length)) = self.keys.get_mut(self.waiting) else {
                return false;
            };
            let Some(room) = room.get_mut(..keys.len()) else {
                return false;
            };
            room.copy_from_slice(keys);
            *length = keys.len();
            self.waiting += 1;
            return true;
        }
        if self.open {
            let mut frame = [0u8; LONGEST];
            let end = 12 + data.data.len();
            if let Some(room) = frame.get_mut(12..end) {
                room.copy_from_slice(data.data);
                frame[..6].copy_from_slice(&data.to);
                frame[6..12].copy_from_slice(&data.from);
                self.taken = self.taken.saturating_add(1);
                let _ = zelqa_rt::net_rx(&frame[..end]);
            }
        }
        false
    }

    /// Takes in what became of a frame that was sent.
    pub fn sent(&mut self, data: &[u8]) -> bool {
        let Some((arrived, word)) = join::arrived(data) else {
            return false;
        };
        let number = u16::from_le_bytes([data[36], data[37]]);
        for queue in [&mut self.about, &mut self.data].into_iter().flatten() {
            if queue.number == number {
                queue.out = queue.out.saturating_sub(1);
            }
        }
        self.failed = if arrived { 0 } else { self.failed + 1 };
        self.last = Some((arrived, word));
        true
    }

    /// Sends a frame about the connection, or data.
    fn send(&mut self, card: &mut Mapped, about: bool, frame: &[u8], with_key: bool) -> bool {
        let queue = if about {
            &mut self.about
        } else {
            &mut self.data
        };
        let Some(queue) = queue else {
            return false;
        };
        // Some room is always left, so that a full queue is not taken for an empty one.
        if usize::from(queue.out) + 8 > join::ROOM {
            return false;
        }
        let slot = usize::from(queue.next) % join::ROOM;
        let mut bytes = [0u8; SLOT];
        let mut descriptor = [0u8; tx::DESCRIPTOR];
        let own = (slot * queue.slot) as u64;
        let place = (queue.number, slot as u16);
        let at = queue.bytes.1 + own;
        let Some(length) = join::send(
            &mut bytes[..queue.slot],
            &mut descriptor,
            at,
            place,
            frame,
            with_key,
        ) else {
            return false;
        };
        store(queue.bytes.0 + own, &bytes[..length]);
        store(queue.ring + (slot * tx::DESCRIPTOR) as u64, &descriptor);
        let length = (frame.len() as u16).to_le_bytes();
        store(queue.lengths + 2 * slot as u64, &length);
        // Counted on past the ring's end: the card goes by the count, not the place.
        queue.next = queue.next.wrapping_add(1);
        queue.out += 1;
        zelqa_wifi::ring_queue(card, queue.number, queue.next);
        true
    }

    /// Sends the answer to a message with keys.
    fn send_keys(&mut self, card: &mut Mapped, answer: &[u8]) -> bool {
        let mut inside = [0u8; 2 + ANSWER];
        inside[..2].copy_from_slice(&join::KEY_FRAME);
        inside[2..2 + answer.len()].copy_from_slice(answer);
        let mut frame = [0u8; 64 + ANSWER];
        let inside = &inside[..2 + answer.len()];
        let network = self.network.address;
        let Some(length) = join::data(network, self.own, network, inside, &mut frame) else {
            return false;
        };
        self.last = None;
        self.send(card, false, &frame[..length], self.keyed)
    }
}

/// Asks the firmware for a queue. `None` when it gives none or there is no memory.
fn queue(card: &mut Mapped, ear: &mut Ear, later: &mut Later, kind: u8) -> Option<Queue> {
    let ring = later.pool.take(join::ROOM * tx::DESCRIPTOR)?;
    let lengths = later.pool.take(join::LENGTHS)?;
    let slot = if kind == join::DATA { SLOT } else { SMALL_SLOT };
    let bytes = later.pool.take(join::ROOM * slot)?;
    let data = join::queue_data(kind, ring.1, lengths.1);
    if !order(card, ear, later, join::QUEUE, &data) {
        return None;
    }
    let (number, next) = join::queue(&ear.answer.0[..ear.answer.1])?;
    Some(Queue {
        number,
        ring: ring.0,
        lengths: lengths.0,
        bytes,
        slot,
        next,
        out: 0,
    })
}

/// Gives orders one after another, and tells of the first that is not answered.
fn orders(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    story: &mut Story,
    all: &[((u8, u8), &[u8])],
) -> bool {
    for (kind, data) in all {
        if !order(card, ear, later, *kind, data) {
            story.tell("no answer to", &[u32::from(kind.0), u32::from(kind.1)]);
            tell_state(card, story, "state");
            if let Some(alive) = ear.alive {
                crate::tell_errors(card, (alive.lower_errors, alive.upper_errors), story);
            }
            return false;
        }
    }
    true
}

/// Sends one of the two questions, up to three times, and waits for the answer.
fn question(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    story: &mut Story,
    second: bool,
) -> Result<Answer, Stands> {
    let mut frame = [0u8; 256];
    let link = ear.link.as_ref().ok_or(Stands::Fault)?;
    let length = if second {
        join::ask(&link.network, link.own, &mut frame).ok_or(Stands::Fault)?
    } else {
        join::knock(&link.network, link.own, &mut frame).ok_or(Stands::Fault)?
    };
    // Whether the card ever said that it had sent it.
    let mut went = false;
    for _ in 0..3 {
        // The air is kept on this channel, or the answer would not be heard.
        // Not asked for again while enough of the last time is left.
        let enough = ear.link.as_ref().ok_or(Stands::Fault)?.kept_until > card.now_us() + 400_000;
        if !(ear.stays && enough) {
            ear.stays = false;
            if !orders(card, ear, later, story, &[(join::STAY, &join::stay_data())]) {
                return Err(Stands::Fault);
            }
            ear.link.as_mut().ok_or(Stands::Fault)?.kept_until = card.now_us() + 900_000;
        }
        let until = card.now_us() + 1_000_000;
        while !ear.stays && card.now_us() < until {
            ear.hear(card, Wanted::Kind(join::STAYS), 100_000);
        }
        let link = ear.link.as_mut().ok_or(Stands::Fault)?;
        (link.answer, link.last) = (None, None);
        let given = link.send(card, true, &frame[..length], false);
        let until = card.now_us() + 600_000;
        while card.now_us() < until {
            ear.hear(card, Wanted::Link, 100_000);
            let wanted = |answer: &Answer| match answer {
                Answer::Knock(_) => !second,
                Answer::Ask(..) => second,
                Answer::Out(_) => true,
            };
            if let Some(answer) = ear
                .link
                .as_ref()
                .ok_or(Stands::Fault)?
                .answer
                .filter(wanted)
            {
                return Ok(answer);
            }
        }
        let last = ear.link.as_ref().ok_or(Stands::Fault)?.last;
        went |= last.is_some();
        story.tell(
            "no answer: kept, sent, arrived, word",
            &[
                u32::from(ear.stays),
                u32::from(given),
                u32::from(last.is_some_and(|l| l.0)),
                last.map_or(0xffff, |l| u32::from(l.1)),
            ],
        );
    }
    Err(if went { Stands::Silent } else { Stands::Fault })
}

/// Joins the network: tunes to it, asks to be let in, and agrees on keys.
pub fn join(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    (network, own): (Network, [u8; 6]),
    master: zelqa_wpa::Master,
    story: &mut Story,
) -> Stands {
    let antennas = zelqa_wifi::scan::antennas(later.radio).0;
    let rates = join::rates_data(&network, antennas);
    let tune: [((u8, u8), &[u8]); 5] = [
        (join::CHANNEL, &join::channel_data(&network)),
        (
            zelqa_wifi::scan::LINK,
            &join::link_data(&network, own, Step::Tuned),
        ),
        (
            zelqa_wifi::scan::LINK,
            &join::link_data(&network, own, Step::On),
        ),
        (join::PEER, &join::peer_data(&network, 0, false)),
        (join::RATES, &rates),
    ];
    if !orders(card, ear, later, story, &tune) {
        return Stands::Fault;
    }
    ear.link = Some(Link::new(network, own));
    let about = queue(card, ear, later, join::ABOUT);
    let data = queue(card, ear, later, join::DATA);
    let numbers = [&about, &data].map(|q| q.as_ref().map_or(0, |q| u32::from(q.number)));
    story.tell("tuned; queues", &numbers);
    let Some(link) = ear.link.as_mut().filter(|_| !numbers.contains(&0)) else {
        return Stands::Fault;
    };
    (link.about, link.data) = (about, data);
    let first = question(card, ear, later, story, false);
    if let Ok(Answer::Knock(why)) = first {
        story.tell("first question answered", &[u32::from(why)]);
    }
    match first {
        Ok(Answer::Knock(0)) => {}
        Ok(_) => return Stands::Refused,
        Err(stands) => return stands,
    }
    let second = question(card, ear, later, story, true);
    if let Ok(Answer::Ask(why, number)) = second {
        story.tell(
            "second question answered, number",
            &[u32::from(why), u32::from(number)],
        );
    }
    let number = match second {
        Ok(Answer::Ask(0, number)) => number,
        Ok(_) => return Stands::Refused,
        Err(stands) => return stands,
    };
    let part: [((u8, u8), &[u8]); 4] = [
        (join::PEER, &join::peer_data(&network, number, false)),
        (join::RATES, &rates),
        (
            zelqa_wifi::scan::STATION,
            &join::station_data(own, number, false),
        ),
        (
            zelqa_wifi::scan::LINK,
            &join::link_data(&network, own, Step::Joined),
        ),
    ];
    if !orders(card, ear, later, story, &part) {
        return Stands::Fault;
    }
    let mut nonce = [0u8; 32];
    let at = nonce.as_mut_ptr() as u64;
    if zelqa_rt::syscall(zelqa_rt::SYS_RANDOM, at, 32, 0, 0) != 32 {
        return Stands::Fault;
    }
    let texts = (&join::ASKED[..], network.offered());
    let mut handshake = Handshake::new(master, (network.address, own), nonce, texts);
    let came = agree(card, ear, later, story, &mut handshake);
    if came != Stands::Joined {
        return came;
    }
    let open: [((u8, u8), &[u8]); 3] = [
        (join::PEER, &join::peer_data(&network, number, true)),
        (
            zelqa_wifi::scan::STATION,
            &join::station_data(own, number, true),
        ),
        (join::RATES, &rates),
    ];
    if !orders(card, ear, later, story, &open) {
        return Stands::Fault;
    }
    let taken = zelqa_rt::net_open(&own) == 0;
    story.tell("joined; the kernel takes it", &[u32::from(taken)]);
    if let Some(link) = &mut ear.link {
        link.open = taken;
        later.handshake = Some(handshake);
    }
    Stands::Joined
}

/// Agrees on keys. The network begins.
fn agree(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    story: &mut Story,
    handshake: &mut Handshake,
) -> Stands {
    let mut answered = 0u32;
    let until = card.now_us() + 8_000_000;
    while card.now_us() < until {
        ear.hear(card, Wanted::Link, 200_000);
        match key_messages(card, ear, later, handshake) {
            Keyed::Nothing => {}
            Keyed::Answered => answered += 1,
            Keyed::Lied => return Stands::Refused,
            Keyed::Done => {
                story.tell("keys agreed on, answers", &[answered + 1]);
                return Stands::Joined;
            }
            Keyed::Failed => {
                story.tell("the keys were not taken", &[]);
                return Stands::Fault;
            }
        }
        if let Some(Answer::Out(why)) = ear.link.as_ref().and_then(|l| l.answer) {
            story.tell("thrown out, answers", &[u32::from(why), answered]);
            // It goes no further than the first message when the passwords differ.
            return match answered {
                0 => Stands::Refused,
                _ => Stands::WrongPassword,
            };
        }
    }
    let last = ear.link.as_ref().and_then(|l| l.last);
    story.tell(
        "no keys: answers, arrived, word",
        &[
            answered,
            u32::from(last.is_some_and(|l| l.0)),
            last.map_or(0xffff, |l| u32::from(l.1)),
        ],
    );
    match last {
        Some((true, _)) if answered > 0 => Stands::WrongPassword,
        _ => Stands::Silent,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Keyed {
    Nothing,
    Answered,
    Done,
    Lied,
    Failed,
}

/// Answers the messages with keys that have come, and gives the card the keys.
fn key_messages(
    card: &mut Mapped,
    ear: &mut Ear,
    later: &mut Later,
    handshake: &mut Handshake,
) -> Keyed {
    let mut came = Keyed::Nothing;
    let waiting = match &mut ear.link {
        Some(link) => core::mem::take(&mut link.waiting),
        None => 0,
    };
    for at in 0..waiting {
        let Some(link) = &mut ear.link else {
            break;
        };
        let (message, length) = link.keys[at];
        let mut out = [0u8; ANSWER];
        match handshake.hear(&message[..length], &mut out) {
            Outcome::Ignored => {}
            Outcome::Lied => return Keyed::Lied,
            Outcome::Send(length) => {
                link.send_keys(card, &out[..length]);
                came = Keyed::Answered;
            }
            Outcome::Done(length, keys) => {
                link.send_keys(card, &out[..length]);
                // The answer goes out before the keys: the network waits for it plain.
                let until = card.now_us() + 300_000;
                while card.now_us() < until && ear.link.as_ref().is_some_and(|l| l.last.is_none()) {
                    ear.hear(card, Wanted::Link, 50_000);
                }
                if !give_keys(card, ear, later, keys) {
                    return Keyed::Failed;
                }
                came = Keyed::Done;
            }
        }
    }
    came
}

fn give_keys(card: &mut Mapped, ear: &mut Ear, later: &mut Later, keys: Keys) -> bool {
    let mut given = true;
    if let Some(own) = keys.own {
        given &= order(card, ear, later, join::KEY, &join::key_data(&own, None));
    }
    if let Some(group) = keys.group {
        let data = join::key_data(&group.key, Some((group.number, group.count)));
        given &= order(card, ear, later, join::KEY, &data);
    }
    if let Some(link) = &mut ear.link {
        link.keyed = true;
        if keys.own.is_some() {
            link.counts[0] = None;
        }
        if keys.group.is_some() {
            link.counts[1] = None;
        }
    }
    given
}

/// Frames in a row that do not arrive before the network is taken to be gone.
const LOST: u32 = 30;
/// How long to sleep when there was something just now, and when it has been quiet.
const SOON_US: u64 = 1_000;
const LATER_US: u64 = 10_000;

/// Whether anything goes through, and what the network said of itself.
fn tell_traffic(link: &Link, seconds: u32, story: &mut Story) {
    let mut net = [0u8; 16];
    let _ = zelqa_rt::net_info(&mut net);
    let word = |at: usize| u32::from_be_bytes([net[at], net[at + 1], net[at + 2], net[at + 3]]);
    story.tell(
        "after seconds, sent, taken, failed, address",
        &[seconds, link.given, link.taken, link.failed, word(0)],
    );
    story.tell(
        "router, names, not read, the last",
        &[word(8), word(12), link.unread.0, link.unread.1],
    );
}

/// Carries the kernel's frames to and from the network, until it is left or lost.
pub fn carry(
    card: &mut Mapped,
    desk: &mut Desk,
    ear: &mut Ear,
    later: &mut Later,
    story: &mut Story,
) {
    let mut frame = [0u8; LONGEST];
    let mut packed = [0u8; SLOT];
    let mut quiet = 0u32;
    let began = card.now_us();
    // Told of after so many seconds, for a photograph: whether anything goes through.
    let mut tell = [10u32, 30, 60].into_iter().peekable();
    // What was told last: sent, taken, and when; and how often it may still be told.
    let (mut shown, mut left) = ((0, 0, 0), 12u32);
    let why = loop {
        let before = ear.frames;
        ear.take(card, Wanted::Nothing);
        if Causes::read(card).over(ear.signals) {
            tell_state(card, story, "the firmware stopped");
            break 1;
        }
        if let Some(mut handshake) = later.handshake.take() {
            let came = key_messages(card, ear, later, &mut handshake);
            later.handshake = Some(handshake);
            if matches!(came, Keyed::Lied | Keyed::Failed) {
                break 2;
            }
        }
        let Some(link) = &mut ear.link else {
            break 3;
        };
        if let Some(Answer::Out(why)) = link.answer {
            story.tell("thrown out", &[u32::from(why)]);
            break 4;
        }
        if link.failed > LOST {
            break 5;
        }
        let mut busy = false;
        while link
            .data
            .as_ref()
            .is_some_and(|q| usize::from(q.out) + 8 < zelqa_wifi::join::ROOM)
        {
            let n = zelqa_rt::net_tx(&mut frame);
            if n < 14 || n > LONGEST as u64 {
                break;
            }
            busy = true;
            let n = n as usize;
            let mut to = [0u8; 6];
            to.copy_from_slice(&frame[..6]);
            let network = link.network.address;
            let inside = &frame[12..n];
            if let Some(length) = join::data(network, link.own, to, inside, &mut packed) {
                link.given = link.given.saturating_add(1);
                link.send(card, false, &packed[..length], true);
            }
        }
        // Lets the kernel's timers (DHCP, ARP, TCP) run when the air is quiet.
        let _ = zelqa_rt::net_rx(&[]);
        let seconds = ((card.now_us() - began) / 1_000_000) as u32;
        if tell.next_if(|&at| seconds >= at).is_some() {
            shown = (link.given, link.taken, seconds);
            tell_traffic(link, seconds, story);
            desk.send_log(story);
        }
        quiet = if busy || ear.frames != before {
            0
        } else {
            quiet.saturating_add(1)
        };
        let wait = if quiet < 50 { SOON_US } else { LATER_US };
        if zelqa_rt::alarm(desk.gate, wait * 1_000) != 0 {
            zelqa_rt::yield_now();
        }
        // An alarm at the latest: whatever the desktop has said meanwhile goes first.
        desk.take();
        // It listens to this network alone now, and goes on showing the last list.
        if core::mem::take(&mut desk.again) {
            desk.send_list(&ear.around);
            desk.say(Stands::Joined);
            // How it goes now, for the one who looks, when something has gone through.
            let seconds = ((card.now_us() - began) / 1_000_000) as u32;
            if let Some(link) = ear.link.as_ref().filter(|_| left > 0)
                && seconds > 60.max(shown.2 + 5)
                && (link.given, link.taken) != (shown.0, shown.1)
            {
                (shown, left) = ((link.given, link.taken, seconds), left - 1);
                tell_traffic(link, seconds, story);
                desk.send_log(story);
            }
        }
        if core::mem::take(&mut desk.leave) || desk.new {
            break 0;
        }
    };
    story.tell("---- the network is left, why", &[why]);
    desk.send_log(story);
    later.handshake = None;
    ear.link = None;
    if why == 0 && !desk.new {
        desk.say(Stands::Alone);
    }
}
