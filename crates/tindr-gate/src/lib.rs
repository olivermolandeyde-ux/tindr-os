// SPDX-License-Identifier: Apache-2.0
//! A Gate: a bounded queue of short messages, plus one outstanding call.
//!
//! The kernel decides when a Weave blocks. This crate only tracks the bytes and the
//! single transferred capability a message may carry, and the rule that a second call
//! cannot start while one is waiting for a reply (D57).
#![no_std]

#[cfg(test)]
extern crate std;

/// Bytes in one message.
pub const MSG_BYTES: usize = 32;
/// Messages waiting in one gate.
pub const QUEUE_CAP: usize = 4;

/// Why a gate operation was refused. Blocking is the kernel's decision; a full queue
/// or an empty one is reported, not waited on, so the policy can be tested on the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Full,
    Empty,
    Busy,
    NoCall,
    TooBig,
}

/// One message. `extra` is whatever capability the sender moved with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message<T: Copy> {
    pub bytes: [u8; MSG_BYTES],
    pub len: u8,
    pub extra: Option<T>,
    /// Set by [`Gate::begin_call`]. The mark travels with the bytes, so reusing
    /// the ring slot cannot make [`Gate::cancel_call`] drop a different message.
    pub call: bool,
}

impl<T: Copy> Message<T> {
    /// Copies `data` into a message. More than [`MSG_BYTES`] is [`Error::TooBig`].
    pub fn from_slice(data: &[u8], extra: Option<T>) -> Result<Self, Error> {
        if data.len() > MSG_BYTES {
            return Err(Error::TooBig);
        }
        let mut bytes = [0u8; MSG_BYTES];
        bytes[..data.len()].copy_from_slice(data);
        Ok(Self {
            bytes,
            len: data.len() as u8,
            extra,
            call: false,
        })
    }

    pub fn payload(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }
}

/// Queue and call state for one gate.
#[derive(Clone, Debug)]
pub struct Gate<T: Copy> {
    slots: [Option<Message<T>>; QUEUE_CAP],
    head: usize,
    len: usize,
    /// A call is waiting for [`Gate::reply`].
    caller: bool,
    reply: Option<Message<T>>,
}

impl<T: Copy> Default for Gate<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy> Gate<T> {
    pub const fn new() -> Self {
        Self {
            slots: [None; QUEUE_CAP],
            head: 0,
            len: 0,
            caller: false,
            reply: None,
        }
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub const fn has_caller(&self) -> bool {
        self.caller
    }

    /// Queues `message`. The caller is not blocked here; [`Error::Full`] means the
    /// kernel should block the sender or return a busy error.
    pub fn send(&mut self, message: Message<T>) -> Result<(), Error> {
        if self.len >= QUEUE_CAP {
            return Err(Error::Full);
        }
        let tail = (self.head + self.len) % QUEUE_CAP;
        self.slots[tail] = Some(message);
        self.len += 1;
        Ok(())
    }

    /// Takes the oldest message.
    pub fn recv(&mut self) -> Result<Message<T>, Error> {
        if self.len == 0 {
            return Err(Error::Empty);
        }
        let message = self.slots[self.head].take().ok_or(Error::Empty)?;
        self.head = (self.head + 1) % QUEUE_CAP;
        self.len -= 1;
        Ok(message)
    }

    pub const fn is_full(&self) -> bool {
        self.len >= QUEUE_CAP
    }

    /// The oldest message, without removing it.
    pub fn peek(&self) -> Option<&Message<T>> {
        if self.len == 0 {
            None
        } else {
            self.slots[self.head].as_ref()
        }
    }

    /// Puts `message` back at the head. Used when a receive cannot be committed.
    pub fn push_front(&mut self, message: Message<T>) -> Result<(), Error> {
        if self.len >= QUEUE_CAP {
            return Err(Error::Full);
        }
        self.head = (self.head + QUEUE_CAP - 1) % QUEUE_CAP;
        self.slots[self.head] = Some(message);
        self.len += 1;
        Ok(())
    }

    /// Starts a call: the message is queued and no second call is accepted until
    /// the reply has been taken. An untaken reply is not discarded here.
    pub fn begin_call(&mut self, mut message: Message<T>) -> Result<(), Error> {
        if self.caller || self.reply.is_some() {
            return Err(Error::Busy);
        }
        message.call = true;
        self.send(message)?;
        self.caller = true;
        Ok(())
    }

    /// Completes the outstanding call. The caller flag stays set until
    /// [`Gate::take_reply`] or [`Gate::cancel_call`], so a second client cannot
    /// start a call and drop this reply.
    pub fn reply(&mut self, message: Message<T>) -> Result<(), Error> {
        if !self.caller {
            return Err(Error::NoCall);
        }
        if self.reply.is_some() {
            return Err(Error::Busy);
        }
        self.reply = Some(message);
        Ok(())
    }

    /// The reply posted by [`Gate::reply`], once. Clears the caller flag.
    pub fn take_reply(&mut self) -> Option<Message<T>> {
        let reply = self.reply.take()?;
        self.caller = false;
        Some(reply)
    }

    /// The reply waiting to be taken, if the server has already posted one.
    pub fn peek_reply(&self) -> Option<&Message<T>> {
        self.reply.as_ref()
    }

    /// Drops an outstanding call. Returns the request, if the server has not
    /// received it, and any untaken reply, so the kernel can release a
    /// capability they carried. A message is the request only when it is marked
    /// as the call; a slot the call used to occupy is left alone.
    pub fn cancel_call(&mut self) -> (Option<Message<T>>, Option<Message<T>>) {
        self.caller = false;
        let reply = self.reply.take();
        let request = self.extract_call();
        (request, reply)
    }

    fn extract_call(&mut self) -> Option<Message<T>> {
        let mut found = None;
        let mut kept: [Option<Message<T>>; QUEUE_CAP] = [None; QUEUE_CAP];
        let mut n = 0;
        for i in 0..self.len {
            let phys = (self.head + i) % QUEUE_CAP;
            let message = self.slots[phys].take();
            if found.is_none() && message.as_ref().is_some_and(|m| m.call) {
                found = message;
                continue;
            }
            kept[n] = message;
            n += 1;
        }
        self.slots = [None; QUEUE_CAP];
        for (i, slot) in kept.iter_mut().enumerate().take(n) {
            self.slots[i] = slot.take();
        }
        self.head = 0;
        self.len = n;
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(text: &[u8], extra: Option<u32>) -> Message<u32> {
        Message::from_slice(text, extra).unwrap()
    }

    #[test]
    fn queue_is_fifo_and_bounded_and_keeps_the_capability() {
        let mut gate = Gate::new();
        assert_eq!(gate.recv(), Err(Error::Empty));
        gate.send(msg(b"one", Some(9))).unwrap();
        gate.send(msg(b"two", None)).unwrap();
        let first = gate.recv().unwrap();
        assert_eq!(first.payload(), b"one");
        assert_eq!(first.extra, Some(9));
        assert_eq!(gate.recv().unwrap().payload(), b"two");
        assert!(gate.is_empty());
        for i in 0..QUEUE_CAP {
            gate.send(msg(&[i as u8], None)).unwrap();
        }
        assert_eq!(gate.send(msg(b"x", None)), Err(Error::Full));
        assert_eq!(
            Message::<u32>::from_slice(&[0; MSG_BYTES + 1], None),
            Err(Error::TooBig)
        );
    }

    #[test]
    fn ordered_call_reply() {
        let mut gate = Gate::new();
        gate.begin_call(msg(b"ping", None)).unwrap();
        assert_eq!(gate.recv().unwrap().payload(), b"ping");
        gate.reply(msg(b"pong", Some(4))).unwrap();
        assert!(gate.has_caller(), "the caller still owns the slot");
        assert_eq!(gate.reply(msg(b"again", None)), Err(Error::Busy));
        assert_eq!(
            gate.begin_call(msg(b"other", None)),
            Err(Error::Busy),
            "a second client must not drop the untaken reply"
        );
        let reply = gate.take_reply().unwrap();
        assert_eq!(reply.payload(), b"pong");
        assert_eq!(reply.extra, Some(4));
        assert!(!gate.has_caller());
        assert!(gate.take_reply().is_none());
        assert_eq!(gate.reply(msg(b"again", None)), Err(Error::NoCall));
        gate.begin_call(msg(b"next", None)).unwrap();
        gate.cancel_call();
        assert!(!gate.has_caller());
        assert!(
            gate.is_empty(),
            "cancel drops the request still in the queue"
        );
        gate.begin_call(msg(b"after-cancel", None)).unwrap();
    }

    #[test]
    fn cancel_removes_only_the_queued_call_and_does_not_fill_the_gate() {
        let mut gate = Gate::new();
        gate.send(msg(b"other", None)).unwrap();
        gate.begin_call(msg(b"ping", None)).unwrap();
        assert_eq!(gate.len(), 2);
        gate.cancel_call();
        assert!(!gate.has_caller());
        assert_eq!(gate.len(), 1);
        assert_eq!(gate.recv().unwrap().payload(), b"other");
        for _ in 0..QUEUE_CAP {
            gate.begin_call(msg(b"c", None)).unwrap();
            gate.cancel_call();
            assert!(gate.is_empty());
        }
        gate.begin_call(msg(b"ok", None)).unwrap();
        assert_eq!(gate.recv().unwrap().payload(), b"ok");
    }

    /// Recv of the request, then enough sends to reuse that ring slot. Cancel
    /// must not drop the new messages or the capabilities they carry.
    #[test]
    fn reused_call_slot_is_not_cancelled() {
        let mut gate = Gate::new();
        gate.begin_call(msg(b"ping", None)).unwrap();
        assert_eq!(gate.recv().unwrap().payload(), b"ping");
        for i in 0..QUEUE_CAP {
            gate.send(msg(&[i as u8], Some(100 + i as u32))).unwrap();
        }
        gate.reply(msg(b"pong", None)).unwrap();
        let (request, reply) = gate.cancel_call();
        assert!(request.is_none(), "the request was already received");
        assert_eq!(reply.unwrap().payload(), b"pong");
        assert_eq!(gate.len(), QUEUE_CAP);
        for i in 0..QUEUE_CAP {
            let message = gate.recv().unwrap();
            assert_eq!(message.extra, Some(100 + i as u32));
            assert!(!message.call);
        }
    }

    /// Random send/recv and call/reply sequences keep the queue length honest and
    /// never panic. A reply is only available after a call.
    #[test]
    fn fuzz_queue_length_matches_sends_and_recvs() {
        let mut rng = 0x6a1e_u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut gate = Gate::new();
        let mut queued = 0usize;
        let mut calls = 0usize;
        for _ in 0..4_000 {
            match next() % 4 {
                0 => match gate.send(msg(b"m", None)) {
                    Ok(()) => queued += 1,
                    Err(Error::Full) => assert_eq!(queued, QUEUE_CAP),
                    Err(other) => panic!("{other:?}"),
                },
                1 => match gate.recv() {
                    Ok(_) => queued -= 1,
                    Err(Error::Empty) => assert_eq!(queued, 0),
                    Err(other) => panic!("{other:?}"),
                },
                2 => match gate.begin_call(msg(b"c", None)) {
                    Ok(()) => {
                        queued += 1;
                        calls += 1;
                    }
                    Err(Error::Busy) => assert!(calls > 0),
                    Err(Error::Full) => assert_eq!(queued, QUEUE_CAP),
                    Err(other) => panic!("{other:?}"),
                },
                _ => match gate.reply(msg(b"r", None)) {
                    Ok(()) => {
                        assert!(calls > 0);
                        assert!(gate.has_caller());
                        calls -= 1;
                        assert!(gate.take_reply().is_some());
                        assert!(!gate.has_caller());
                    }
                    Err(Error::NoCall) => assert_eq!(calls, 0),
                    Err(Error::Busy) => assert!(calls > 0),
                    Err(other) => panic!("{other:?}"),
                },
            }
            assert_eq!(gate.len(), queued);
            assert_eq!(gate.has_caller(), calls > 0);
        }
    }
}
