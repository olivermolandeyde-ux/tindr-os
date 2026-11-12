// SPDX-License-Identifier: Apache-2.0
//! Run queue, preemption quantum and syscall numbers for Weaves (M3).
//!
//! The kernel holds the control blocks and the architecture stubs; this crate is
//! the policy that can be tested on the host: a round-robin ready queue, a 10-tick
//! (10 ms at 1 kHz) quantum, and the syscall table (`write`, `yield`, `exit`).
#![no_std]

/// A Weave that writes a buffer from user memory to the kernel log / serial.
pub const SYS_WRITE: u64 = 0;
/// A Weave that yields the CPU to the next ready Weave.
pub const SYS_YIELD: u64 = 1;
/// A Weave that exits and will never run again.
pub const SYS_EXIT: u64 = 2;

/// Returned in the syscall result register when the number is not in the table.
pub const ERR_UNKNOWN: u64 = u64::MAX;

/// 10 ms at the 1 kHz tick (D35).
pub const QUANTUM_TICKS: u32 = 10;

/// Recognised syscalls. Unknown numbers are an error, never a panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syscall {
    Write,
    Yield,
    Exit,
}

/// Classifies a syscall number. `None` means the kernel should return [`ERR_UNKNOWN`].
pub fn classify(number: u64) -> Option<Syscall> {
    match number {
        SYS_WRITE => Some(Syscall::Write),
        SYS_YIELD => Some(Syscall::Yield),
        SYS_EXIT => Some(Syscall::Exit),
        _ => None,
    }
}

/// Maximum Weaves the M3 scheduler tracks (including a crash Weave in that test).
pub const MAX_WEAVES: usize = 8;

/// A FIFO ready queue of Weave ids, used as a round-robin ring.
#[derive(Debug, Clone)]
pub struct RunQueue {
    ids: [u32; MAX_WEAVES],
    head: usize,
    len: usize,
}

impl Default for RunQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl RunQueue {
    pub const fn new() -> Self {
        RunQueue {
            ids: [0; MAX_WEAVES],
            head: 0,
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Adds `id` at the tail if there is room and it is not already queued.
    pub fn enqueue(&mut self, id: u32) -> bool {
        if self.len >= MAX_WEAVES || self.contains(id) {
            return false;
        }
        let i = (self.head + self.len) % MAX_WEAVES;
        self.ids[i] = id;
        self.len += 1;
        true
    }

    /// Removes the head, or `None` if the queue is empty.
    pub fn dequeue(&mut self) -> Option<u32> {
        if self.len == 0 {
            return None;
        }
        let id = self.ids[self.head];
        self.head = (self.head + 1) % MAX_WEAVES;
        self.len -= 1;
        Some(id)
    }

    /// Moves the current head to the tail (a completed time slice or a `yield`).
    pub fn rotate(&mut self) -> Option<u32> {
        let id = self.dequeue()?;
        let _ = self.enqueue(id);
        Some(id)
    }

    pub fn contains(&self, id: u32) -> bool {
        self.iter().any(|x| x == id)
    }

    /// Drops `id` wherever it sits, keeping the relative order of the others.
    pub fn remove(&mut self, id: u32) -> bool {
        let Some(pos) = self.iter().position(|x| x == id) else {
            return false;
        };
        let abs = (self.head + pos) % MAX_WEAVES;
        let mut i = abs;
        for _ in pos..(self.len - 1) {
            let next = (i + 1) % MAX_WEAVES;
            self.ids[i] = self.ids[next];
            i = next;
        }
        self.len -= 1;
        true
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.len).map(move |i| self.ids[(self.head + i) % MAX_WEAVES])
    }
}

/// Counts ticks in the current slice. `tick` returns true when a preemption is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quantum {
    ticks: u32,
}

impl Default for Quantum {
    fn default() -> Self {
        Self::new()
    }
}

impl Quantum {
    pub const fn new() -> Self {
        Quantum { ticks: 0 }
    }

    pub fn reset(&mut self) {
        self.ticks = 0;
    }

    /// Records one 1 kHz tick. Returns `true` when the 10 ms quantum has elapsed.
    pub fn tick(&mut self) -> bool {
        if self.ticks < QUANTUM_TICKS {
            self.ticks += 1;
        }
        self.ticks >= QUANTUM_TICKS
    }

    pub fn ticks(&self) -> u32 {
        self.ticks
    }
}

/// Whether a recorded stream of Weave identifiers proves preemption: every id
/// appears, and the order is not one Weave running to the end before the next starts.
pub fn proves_preemption(trace: &[u32], expected: &[u32]) -> bool {
    if expected.is_empty() {
        return false;
    }
    if !expected.iter().all(|id| trace.contains(id)) {
        return false;
    }
    // A single run of each id in turn (A..A B..B C..C) would be "one Weave to
    // completion first". After the first change of id, an earlier id must appear
    // again, which is what a live round-robin of looping Weaves produces.
    let mut saw_change = false;
    let first = trace[0];
    for &id in trace.iter().skip(1) {
        if id != first {
            saw_change = true;
        }
        if saw_change && id == first {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;
    use std::vec::Vec;

    #[test]
    fn classifies_the_three_syscalls_and_rejects_unknown() {
        assert_eq!(classify(SYS_WRITE), Some(Syscall::Write));
        assert_eq!(classify(SYS_YIELD), Some(Syscall::Yield));
        assert_eq!(classify(SYS_EXIT), Some(Syscall::Exit));
        assert_eq!(classify(3), None);
        assert_eq!(classify(99), None);
        assert_eq!(ERR_UNKNOWN, u64::MAX);
    }

    #[test]
    fn ready_queue_is_round_robin() {
        let mut q = RunQueue::new();
        assert!(q.is_empty());
        assert!(q.enqueue(1));
        assert!(q.enqueue(2));
        assert!(q.enqueue(3));
        assert!(!q.enqueue(2), "a Weave is not queued twice");
        assert_eq!(q.dequeue(), Some(1));
        assert_eq!(q.dequeue(), Some(2));
        let _ = q.enqueue(1);
        assert_eq!(q.dequeue(), Some(3));
        assert_eq!(q.dequeue(), Some(1));
        assert!(q.is_empty());
    }

    #[test]
    fn rotate_puts_the_head_at_the_tail() {
        let mut q = RunQueue::new();
        for id in [1, 2, 3] {
            assert!(q.enqueue(id));
        }
        assert_eq!(q.rotate(), Some(1));
        let got: Vec<u32> = q.iter().collect();
        assert_eq!(got, vec![2, 3, 1]);
    }

    #[test]
    fn remove_drops_a_killed_weave_from_the_middle() {
        let mut q = RunQueue::new();
        for id in [1, 2, 3, 4] {
            assert!(q.enqueue(id));
        }
        assert!(q.remove(3));
        assert!(!q.remove(3));
        let got: Vec<u32> = q.iter().collect();
        assert_eq!(got, vec![1, 2, 4]);
        assert_eq!(q.dequeue(), Some(1));
        assert!(q.remove(4));
        let got: Vec<u32> = q.iter().collect();
        assert_eq!(got, vec![2]);
    }

    #[test]
    fn quantum_fires_on_the_tenth_tick() {
        let mut q = Quantum::new();
        for i in 1..QUANTUM_TICKS {
            assert!(!q.tick(), "tick {i} should not preempt");
        }
        assert!(q.tick());
        assert!(q.tick(), "once due, it stays due until reset");
        q.reset();
        assert!(!q.tick());
        assert_eq!(q.ticks(), 1);
    }

    #[test]
    fn preemption_trace_rejects_run_to_completion() {
        // One Weave to the end, then the next: not preemption.
        assert!(!proves_preemption(
            &[1, 1, 1, 2, 2, 2, 3, 3, 4, 4],
            &[1, 2, 3, 4]
        ));
        // Round-robin of looping Weaves: the first id returns after a change.
        assert!(proves_preemption(
            &[1, 1, 2, 2, 3, 3, 4, 4, 1, 1],
            &[1, 2, 3, 4]
        ));
        assert!(!proves_preemption(&[1, 1, 2, 2], &[1, 2, 3, 4]));
        assert!(!proves_preemption(&[], &[1]));
    }
}
