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
/// Creates a gate and returns a handle with send, receive, reply and grant.
pub const SYS_GATE_CREATE: u64 = 3;
/// Sends bytes on a gate. The fourth argument is a handle to move, or zero.
pub const SYS_SEND: u64 = 4;
/// Receives bytes from a gate. Blocks when the queue is empty.
pub const SYS_RECV: u64 = 5;
/// Sends and waits for a reply on a gate.
pub const SYS_CALL: u64 = 6;
/// Completes the outstanding call on a gate.
pub const SYS_REPLY: u64 = 7;
/// Creates a shared-memory object of N pages and returns a handle.
pub const SYS_MEM_CREATE: u64 = 8;
/// Maps a shared-memory object at a user virtual address.
pub const SYS_MEM_MAP: u64 = 9;
/// Publishes a handle under a UTF-8 name.
pub const SYS_REG_REGISTER: u64 = 10;
/// Looks up a name and returns a handle in the caller's ledger.
pub const SYS_REG_LOOKUP: u64 = 11;
/// Closes a handle.
pub const SYS_CLOSE: u64 = 12;
/// Blocks while a user word equals the expected value.
pub const SYS_FUTEX_WAIT: u64 = 13;
/// Wakes weaves waiting on a user word. The second argument is how many.
pub const SYS_FUTEX_WAKE: u64 = 14;

/// Returned in the syscall result register when the number is not in the table.
pub const ERR_UNKNOWN: u64 = u64::MAX;

/// Returned by `write` when the buffer is not readable user memory or is too long.
pub const ERR_FAULT: u64 = u64::MAX - 1;

/// The handle is live but does not carry the right this operation needs.
pub const ERR_DENIED: u64 = u64::MAX - 2;

/// The handle is null, stale, or does not name the kind of object required.
pub const ERR_BAD_HANDLE: u64 = u64::MAX - 3;

/// A budget or the kernel's object table is exhausted.
pub const ERR_NOMEM: u64 = u64::MAX - 4;

/// A call is already outstanding, or a second receiver is already waiting.
pub const ERR_BUSY: u64 = u64::MAX - 5;

/// The registry has no entry under that name.
pub const ERR_NOT_FOUND: u64 = u64::MAX - 6;

/// The registry already has that name.
pub const ERR_EXISTS: u64 = u64::MAX - 7;

/// A message, name, or memory size is outside the limit.
pub const ERR_TOO_BIG: u64 = u64::MAX - 8;

/// 10 ms at the 1 kHz tick (D35).
pub const QUANTUM_TICKS: u32 = 10;

/// User-ELF operation codes. The program in `userland/` switches on the value the
/// kernel places in r12 (x86-64) or x19 (AArch64). The numbers are part of the
/// test ABI: `userland/src/main.rs` spells the same constants.
pub const OP_ELF: u64 = 1;
pub const OP_AS: u64 = 2;
pub const OP_PING: u64 = 3;
pub const OP_PONG: u64 = 4;
pub const OP_DENIED: u64 = 5;
pub const OP_FP: u64 = 6;
pub const OP_GUARD: u64 = 7;
pub const OP_BENCH: u64 = 8;
pub const OP_BENCH_PONG: u64 = 9;
pub const OP_MEMW: u64 = 10;
pub const OP_MEMR: u64 = 11;
pub const OP_MAPDENY: u64 = 12;
pub const OP_XFER_A: u64 = 13;
pub const OP_XFER_B: u64 = 14;
pub const OP_BLOCK: u64 = 15;
pub const OP_WAKE: u64 = 16;
pub const OP_COPY: u64 = 17;
pub const OP_COPY_B: u64 = 18;
pub const OP_KEEP_RECV: u64 = 19;
pub const OP_KEEP_BUSY: u64 = 20;
pub const OP_KEEP_DENY: u64 = 21;
pub const OP_CALL_A: u64 = 22;
pub const OP_CALL_B: u64 = 23;
pub const OP_LIFE: u64 = 24;
pub const OP_DROP_A: u64 = 25;
pub const OP_DROP_B: u64 = 26;
pub const OP_DROP_C: u64 = 27;

/// Recognised syscalls. Unknown numbers are an error, never a panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syscall {
    Write,
    Yield,
    Exit,
    GateCreate,
    Send,
    Recv,
    Call,
    Reply,
    MemCreate,
    MemMap,
    RegRegister,
    RegLookup,
    Close,
    FutexWait,
    FutexWake,
}

/// Classifies a syscall number. `None` means the kernel should return [`ERR_UNKNOWN`].
pub fn classify(number: u64) -> Option<Syscall> {
    match number {
        SYS_WRITE => Some(Syscall::Write),
        SYS_YIELD => Some(Syscall::Yield),
        SYS_EXIT => Some(Syscall::Exit),
        SYS_GATE_CREATE => Some(Syscall::GateCreate),
        SYS_SEND => Some(Syscall::Send),
        SYS_RECV => Some(Syscall::Recv),
        SYS_CALL => Some(Syscall::Call),
        SYS_REPLY => Some(Syscall::Reply),
        SYS_MEM_CREATE => Some(Syscall::MemCreate),
        SYS_MEM_MAP => Some(Syscall::MemMap),
        SYS_REG_REGISTER => Some(Syscall::RegRegister),
        SYS_REG_LOOKUP => Some(Syscall::RegLookup),
        SYS_CLOSE => Some(Syscall::Close),
        SYS_FUTEX_WAIT => Some(Syscall::FutexWait),
        SYS_FUTEX_WAKE => Some(Syscall::FutexWake),
        _ => None,
    }
}

/// Maximum Weaves the M3 scheduler tracks (including a crash Weave in that test).
pub const MAX_WEAVES: usize = 8;

/// A FIFO ready queue of Weave ids, used as a round-robin ring.
#[derive(Debug, Clone, Copy)]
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

/// CPUs the scheduler will track. The stress test boots four.
pub const MAX_CPUS: usize = 4;
/// Low, normal, high. A higher number runs first.
pub const PRIORITY_LEVELS: usize = 3;
pub const PRIORITY_LOW: u8 = 0;
pub const PRIORITY_NORMAL: u8 = 1;
pub const PRIORITY_HIGH: u8 = 2;
/// After this many decisions that passed a queued Weave over, it runs next.
pub const AGE_LIMIT: u32 = 8;

/// One ready queue per CPU per priority, with aging so a low priority is not
/// starved by a higher one on the same CPU (D76).
#[derive(Debug)]
pub struct CpuQueues {
    online: usize,
    queues: [[RunQueue; PRIORITY_LEVELS]; MAX_CPUS],
    home: [u8; MAX_WEAVES],
    pinned: [bool; MAX_WEAVES],
    placed: [bool; MAX_WEAVES],
    priority: [u8; MAX_WEAVES],
    /// Decisions since this Weave last ran, while it was queued.
    age: [u32; MAX_WEAVES],
    queued: [bool; MAX_WEAVES],
}

impl Default for CpuQueues {
    fn default() -> Self {
        Self::new()
    }
}

impl CpuQueues {
    pub const fn new() -> Self {
        Self {
            online: 1,
            queues: [[RunQueue::new(); PRIORITY_LEVELS]; MAX_CPUS],
            home: [0; MAX_WEAVES],
            pinned: [false; MAX_WEAVES],
            placed: [false; MAX_WEAVES],
            priority: [PRIORITY_NORMAL; MAX_WEAVES],
            age: [0; MAX_WEAVES],
            queued: [false; MAX_WEAVES],
        }
    }

    pub fn set_online(&mut self, n: usize) {
        self.online = n.clamp(1, MAX_CPUS);
    }

    pub fn online(&self) -> usize {
        self.online
    }

    pub fn set_priority(&mut self, id: u32, priority: u8) {
        if (id as usize) < MAX_WEAVES {
            self.priority[id as usize] = priority.min(PRIORITY_HIGH);
        }
    }

    pub fn pin(&mut self, id: u32, cpu: u8) {
        if (id as usize) < MAX_WEAVES && (cpu as usize) < self.online {
            self.home[id as usize] = cpu;
            self.pinned[id as usize] = true;
        }
    }

    pub fn home(&self, id: u32) -> u8 {
        self.home.get(id as usize).copied().unwrap_or(0)
    }

    pub fn priority(&self, id: u32) -> u8 {
        self.priority
            .get(id as usize)
            .copied()
            .unwrap_or(PRIORITY_NORMAL)
    }

    /// Queues `id` on its CPU. A Weave that is not pinned is placed on the
    /// least-loaded online CPU the first time it is queued.
    pub fn enqueue(&mut self, id: u32) -> bool {
        let Some(slot) = self.slot(id) else {
            return false;
        };
        if self.queued[slot] {
            return false;
        }
        if !self.pinned[slot] && self.age[slot] == 0 && !self.ever_placed(slot) {
            self.home[slot] = self.least_loaded();
        }
        let cpu = self.home[slot] as usize;
        let prio = self.priority[slot] as usize;
        if !self.queues[cpu][prio].enqueue(id) {
            return false;
        }
        self.queued[slot] = true;
        self.placed[slot] = true;
        true
    }

    /// The next Weave for `cpu`: a starved one, otherwise the highest priority.
    pub fn pop(&mut self, cpu: usize) -> Option<u32> {
        if cpu >= self.online {
            return None;
        }
        let starved = self
            .oldest_on(cpu)
            .filter(|&id| self.age[id as usize] >= AGE_LIMIT);
        let id = if let Some(id) = starved {
            id
        } else {
            self.highest_on(cpu)?
        };
        let prio = self.priority[id as usize] as usize;
        if !self.queues[cpu][prio].remove(id) {
            return None;
        }
        self.queued[id as usize] = false;
        for other in 0..MAX_WEAVES {
            if self.queued[other] && self.home[other] as usize == cpu {
                self.age[other] = self.age[other].saturating_add(1);
            }
        }
        self.age[id as usize] = 0;
        Some(id)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let Some(slot) = self.slot(id) else {
            return false;
        };
        if !self.queued[slot] {
            return false;
        }
        let cpu = self.home[slot] as usize;
        let prio = self.priority[slot] as usize;
        let ok = self.queues[cpu][prio].remove(id);
        self.queued[slot] = false;
        ok
    }

    pub fn any_ready(&self) -> bool {
        self.queued.iter().any(|q| *q)
    }

    /// Any queued Weave, preferring CPU 0. Used to enter the first one.
    pub fn first(&self) -> Option<u32> {
        for cpu in 0..self.online {
            if let Some(id) = self.highest_on(cpu) {
                return Some(id);
            }
        }
        None
    }

    pub fn has_priority(&self, cpu: usize, priority: u8) -> bool {
        if cpu >= MAX_CPUS || priority as usize >= PRIORITY_LEVELS {
            return false;
        }
        !self.queues[cpu][priority as usize].is_empty()
    }

    pub fn ready_on(&self, cpu: usize) -> usize {
        if cpu >= MAX_CPUS {
            return 0;
        }
        (0..PRIORITY_LEVELS)
            .map(|p| self.queues[cpu][p].len())
            .sum()
    }

    fn slot(&self, id: u32) -> Option<usize> {
        let slot = id as usize;
        (slot < MAX_WEAVES).then_some(slot)
    }

    fn ever_placed(&self, slot: usize) -> bool {
        self.placed[slot]
    }

    fn least_loaded(&self) -> u8 {
        let mut best = 0usize;
        let mut load = usize::MAX;
        for cpu in 0..self.online {
            let n = self.ready_on(cpu);
            if n < load {
                load = n;
                best = cpu;
            }
        }
        best as u8
    }

    fn highest_on(&self, cpu: usize) -> Option<u32> {
        for prio in (0..PRIORITY_LEVELS).rev() {
            if let Some(id) = self.queues[cpu][prio].iter().next() {
                return Some(id);
            }
        }
        None
    }

    fn oldest_on(&self, cpu: usize) -> Option<u32> {
        let mut best: Option<u32> = None;
        let mut age = 0u32;
        for id in 0..MAX_WEAVES as u32 {
            let slot = id as usize;
            if self.queued[slot] && self.home[slot] as usize == cpu && self.age[slot] >= age {
                age = self.age[slot];
                best = Some(id);
            }
        }
        best.filter(|_| age > 0)
    }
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
        assert_eq!(classify(SYS_GATE_CREATE), Some(Syscall::GateCreate));
        assert_eq!(classify(SYS_SEND), Some(Syscall::Send));
        assert_eq!(classify(SYS_RECV), Some(Syscall::Recv));
        assert_eq!(classify(SYS_CALL), Some(Syscall::Call));
        assert_eq!(classify(SYS_REPLY), Some(Syscall::Reply));
        assert_eq!(classify(SYS_MEM_CREATE), Some(Syscall::MemCreate));
        assert_eq!(classify(SYS_MEM_MAP), Some(Syscall::MemMap));
        assert_eq!(classify(SYS_REG_REGISTER), Some(Syscall::RegRegister));
        assert_eq!(classify(SYS_REG_LOOKUP), Some(Syscall::RegLookup));
        assert_eq!(classify(SYS_CLOSE), Some(Syscall::Close));
        assert_eq!(classify(SYS_FUTEX_WAIT), Some(Syscall::FutexWait));
        assert_eq!(classify(SYS_FUTEX_WAKE), Some(Syscall::FutexWake));
        assert_eq!(classify(15), None);
        assert_eq!(classify(99), None);
        assert_eq!(ERR_DENIED, u64::MAX - 2);
        assert_ne!(ERR_DENIED, ERR_FAULT);
        assert_ne!(ERR_BAD_HANDLE, ERR_DENIED);
        assert_eq!(ERR_UNKNOWN, u64::MAX);
        assert_ne!(ERR_FAULT, ERR_UNKNOWN);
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

    #[test]
    fn priority_runs_before_low_until_the_low_one_ages() {
        let mut cpus = CpuQueues::new();
        cpus.set_online(1);
        cpus.set_priority(0, PRIORITY_HIGH);
        cpus.set_priority(1, PRIORITY_LOW);
        assert!(cpus.enqueue(0));
        assert!(cpus.enqueue(1));
        assert!(!cpus.enqueue(0), "a queued Weave is not queued twice");
        for _ in 0..AGE_LIMIT {
            assert_eq!(cpus.pop(0), Some(0));
            assert!(cpus.enqueue(0));
        }
        assert_eq!(cpus.pop(0), Some(1), "the low priority must run");
    }

    #[test]
    fn placement_spreads_weaves_and_an_empty_cpu_pops_nothing() {
        let mut cpus = CpuQueues::new();
        cpus.set_online(4);
        for id in 0..4u32 {
            assert!(cpus.enqueue(id));
        }
        for cpu in 0..4 {
            assert_eq!(cpus.ready_on(cpu), 1);
            assert!(cpus.pop(cpu).is_some());
            assert!(cpus.pop(cpu).is_none());
        }
        assert!(!cpus.any_ready());
        assert!(cpus.pop(9).is_none());
    }

    #[test]
    fn a_pinned_weave_stays_on_its_cpu_and_remove_of_a_missing_one_fails() {
        let mut cpus = CpuQueues::new();
        cpus.set_online(2);
        cpus.pin(3, 1);
        cpus.set_priority(3, 9); // clamped to high
        assert!(cpus.enqueue(3));
        assert_eq!(cpus.home(3), 1);
        assert_eq!(cpus.ready_on(0), 0);
        assert_eq!(cpus.pop(1), Some(3));
        assert!(!cpus.remove(3));
        assert!(!cpus.enqueue(99));
    }
}
