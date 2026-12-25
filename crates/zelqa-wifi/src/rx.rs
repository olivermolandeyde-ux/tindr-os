// SPDX-License-Identifier: Apache-2.0
//! Taking in what the firmware sends. It fills one of the buffers listed for it, says
//! which in the "used" list, and counts up its status. A buffer holds one message after
//! another, each on a 64-byte boundary. Everything here comes from the card and is
//! checked before it is used.

/// Entries in the lists of free and used buffers.
pub const RING: usize = 512;
/// Bytes of one buffer.
pub const BUFFER: usize = 4096;
/// The card takes notice of new free buffers in groups of this many.
const GROUP: usize = 8;
/// The length field and the message's own header.
const HEAD: usize = 8;
const ALIGN: usize = 64;
/// A length field that says nothing more is in the buffer.
const NOTHING: u32 = 0x5555_0000;

/// The memory shared with the card, as the receive side sees it.
pub trait Shared {
    /// How far the card says it has come in the used list.
    fn done(&mut self) -> u16;
    /// The buffer named by entry `at` of the used list, and whether it holds only a
    /// part of a message.
    fn used(&mut self, at: usize) -> (u16, bool);
    /// Copies buffer `number` (from 1) out.
    fn take(&mut self, number: u16, into: &mut [u8; BUFFER]);
    /// Lists buffer `number` as free in entry `at` of the free list.
    fn give(&mut self, at: usize, number: u16);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Message<'a> {
    pub group: u8,
    pub command: u8,
    /// What a command's answer is told apart by; bit 15 marks what nobody asked for.
    pub sequence: u16,
    pub data: &'a [u8],
}

/// The messages in one buffer.
pub fn messages(buffer: &[u8]) -> impl Iterator<Item = Message<'_>> {
    let mut at = 0usize;
    core::iter::from_fn(move || {
        let head = buffer.get(at..at.checked_add(HEAD)?)?;
        let field = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        // The length counts the header and the data, not the field itself.
        let length = (field & 0x3fff) as usize;
        if field == NOTHING || length < 4 {
            return None;
        }
        let data = buffer.get(at + HEAD..at + 4 + length)?;
        let message = Message {
            command: head[4],
            group: head[5],
            sequence: u16::from_le_bytes([head[6], head[7]]),
            data,
        };
        at = (at + 4 + length).next_multiple_of(ALIGN);
        Some(message)
    })
}

/// Where the driver is in the two lists.
#[derive(Debug)]
pub struct Receive {
    read: usize,
    write: usize,
    buffers: u16,
    /// The buffers being passed over hold one long message.
    in_parts: bool,
}

impl Receive {
    /// For a card that has had buffers 1 to `buffers` listed, from entry 0.
    pub fn new(buffers: u16) -> Self {
        Receive {
            read: 0,
            write: usize::from(buffers),
            buffers,
            in_parts: false,
        }
    }

    /// The write index to tell the card: it only counts whole groups.
    pub fn listed(&self) -> u32 {
        (self.write - self.write % GROUP) as u32 % RING as u32
    }

    /// Hands each new message to `hear` and lists the buffers as free again. `true`
    /// when something was taken in.
    pub fn poll(&mut self, shared: &mut impl Shared, hear: &mut dyn FnMut(Message<'_>)) -> bool {
        let done = usize::from(shared.done()) % RING;
        let mut any = false;
        let mut buffer = [0u8; BUFFER];
        while self.read != done {
            let (number, part) = shared.used(self.read);
            self.read = (self.read + 1) % RING;
            // A name the card was never given is passed over.
            if number == 0 || number > self.buffers {
                continue;
            }
            // Messages in parts are not put together: none we ask for is that long. All
            // but the last part are marked, and the last is passed over with them.
            let passed = part || self.in_parts;
            self.in_parts = part;
            if !passed {
                shared.take(number, &mut buffer);
                for message in messages(&buffer) {
                    hear(message);
                }
            }
            shared.give(self.write % RING, number);
            self.write += 1;
            any = true;
        }
        any
    }
}
