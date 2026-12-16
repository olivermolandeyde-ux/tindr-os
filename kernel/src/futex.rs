// SPDX-License-Identifier: Apache-2.0
//! Futex wait and wake (M5). A wait blocks only when the user word matches.
//! The comparison and the waiter list share one lock, so a wake cannot pass
//! between the check and the park.

use crate::sync::IrqSpinLock;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tindr_sched::{ERR_FAULT, SYS_FUTEX_WAIT, SYS_FUTEX_WAKE};

const MAX_WAITERS: usize = tindr_sched::MAX_WEAVES;

#[derive(Clone, Copy)]
struct Waiter {
    used: bool,
    weave: u32,
    addr: u64,
    frame: u64,
}

impl Waiter {
    const EMPTY: Self = Self {
        used: false,
        weave: 0,
        addr: 0,
        frame: 0,
    };
}

struct Table {
    slots: [Waiter; MAX_WAITERS],
}

impl Table {
    const fn new() -> Self {
        Self {
            slots: [Waiter::EMPTY; MAX_WAITERS],
        }
    }
}

static TABLE: IrqSpinLock<Table> = IrqSpinLock::new(Table::new());
static PRE_OK: AtomicBool = AtomicBool::new(false);
static ZERO_TRIED: AtomicBool = AtomicBool::new(false);
static ZERO_OK: AtomicBool = AtomicBool::new(false);
static WOKE_N: AtomicU32 = AtomicU32::new(u32::MAX);
static WOKE_WRITES: AtomicU32 = AtomicU32::new(0);
static MIS_SEEN: AtomicBool = AtomicBool::new(false);
static BAD: AtomicBool = AtomicBool::new(false);

#[derive(Debug)]
pub enum Outcome {
    Done(u64),
    Block,
}

fn read_u32(addr: u64) -> Result<u32, u64> {
    if !crate::paging::user_range_ok(addr, 4) {
        return Err(ERR_FAULT);
    }
    let mut buf = [0u8; 4];
    if !crate::arch::user_copy(buf.as_mut_ptr(), addr as *const u8, 4) {
        return Err(ERR_FAULT);
    }
    Ok(u32::from_le_bytes(buf))
}

pub fn wait(weave: u32, addr: u64, expected: u32, frame: u64) -> Outcome {
    let mut table = TABLE.lock();
    let value = match read_u32(addr) {
        Ok(v) => v,
        Err(rc) => return Outcome::Done(rc),
    };
    if value != expected {
        return Outcome::Done(1);
    }
    if (weave as usize) >= MAX_WAITERS {
        return Outcome::Done(ERR_FAULT);
    }
    if table.slots.iter().any(|w| w.used && w.weave == weave) {
        return Outcome::Done(tindr_sched::ERR_BUSY);
    }
    let Some(slot) = table.slots.iter_mut().find(|w| !w.used) else {
        return Outcome::Done(tindr_sched::ERR_BUSY);
    };
    *slot = Waiter {
        used: true,
        weave,
        addr,
        frame,
    };
    Outcome::Block
}

/// Wakes up to `n` waiters on `addr`. Returns how many were woken.
pub fn wake(addr: u64, n: u32) -> u64 {
    if n == 0 {
        return 0;
    }
    let mut woken = [Waiter::EMPTY; MAX_WAITERS];
    let mut count = 0usize;
    {
        let mut table = TABLE.lock();
        for slot in table.slots.iter_mut() {
            if count >= n as usize {
                break;
            }
            if !slot.used || slot.addr != addr {
                continue;
            }
            woken[count] = *slot;
            *slot = Waiter::EMPTY;
            count += 1;
        }
    }
    for waiter in woken.iter().take(count) {
        crate::arch::set_syscall_result(waiter.frame as *mut u8, 0);
        crate::weave::wake(waiter.weave);
    }
    count as u64
}

pub fn cancel(weave: u32) {
    let mut table = TABLE.lock();
    for slot in table.slots.iter_mut() {
        if slot.used && slot.weave == weave {
            *slot = Waiter::EMPTY;
        }
    }
}

fn blocked_on(addr: u64) -> usize {
    let table = TABLE.lock();
    table
        .slots
        .iter()
        .filter(|w| w.used && w.addr == addr)
        .count()
}

/// Faults, a mismatch, and a wake of nobody. None of these block.
pub fn precheck() -> Result<(), &'static str> {
    match wait(0, 0, 0, 0) {
        Outcome::Done(rc) if rc == ERR_FAULT => {}
        Outcome::Block => return Err("a null futex pointer blocked"),
        Outcome::Done(_) => return Err("a null futex pointer did not fault"),
    }
    match wait(0, crate::paging::USER_BASE + 0x0090_0000, 0, 0) {
        Outcome::Done(rc) if rc == ERR_FAULT => {}
        Outcome::Block => return Err("an unmapped futex pointer blocked"),
        Outcome::Done(_) => return Err("an unmapped futex pointer did not fault"),
    }
    match wait(0, crate::userprog::FUTEX_VA, 99, 0) {
        Outcome::Done(1) => {}
        Outcome::Block => return Err("a mismatched futex wait blocked"),
        Outcome::Done(_) => return Err("a mismatched futex wait did not return 1"),
    }
    if wake(crate::userprog::FUTEX_VA, 1) != 0 {
        return Err("waking nobody did not return 0");
    }
    if wake(crate::userprog::FUTEX_VA, 0) != 0 {
        return Err("wake of zero did not return 0");
    }
    PRE_OK.store(true, Ordering::Release);
    Ok(())
}

/// Called from the idle Weave. Wakes nobody first, then exactly one waiter.
pub fn idle_kick() {
    if !PRE_OK.load(Ordering::Acquire) || BAD.load(Ordering::Acquire) {
        return;
    }
    let addr = crate::userprog::FUTEX_VA;
    if blocked_on(addr) < 2 {
        return;
    }
    if !ZERO_TRIED.swap(true, Ordering::AcqRel) {
        let n = wake(addr, 0);
        ZERO_OK.store(n == 0 && blocked_on(addr) == 2, Ordering::Release);
        return;
    }
    if WOKE_N.load(Ordering::Acquire) != u32::MAX {
        return;
    }
    let n = wake(addr, 1);
    WOKE_N.store(n as u32, Ordering::Release);
}

/// Records a line from a futex Weave. Returns true when the name was ours.
pub fn note_write(name: &str, text: &str) -> bool {
    if name == crate::userprog::FUTEX_WAIT_NAME {
        if text == "woke" {
            WOKE_WRITES.fetch_add(1, Ordering::Release);
        } else {
            BAD.store(true, Ordering::Release);
        }
        return true;
    }
    if name == crate::userprog::FUTEX_MIS_NAME {
        if text == "mis" {
            MIS_SEEN.store(true, Ordering::Release);
        } else {
            BAD.store(true, Ordering::Release);
        }
        return true;
    }
    false
}

pub fn failed() -> bool {
    BAD.load(Ordering::Acquire)
}

pub fn passed(blocked: usize) -> bool {
    PRE_OK.load(Ordering::Acquire)
        && ZERO_OK.load(Ordering::Acquire)
        && MIS_SEEN.load(Ordering::Acquire)
        && WOKE_N.load(Ordering::Acquire) == 1
        && WOKE_WRITES.load(Ordering::Acquire) == 1
        && blocked == 1
        && !BAD.load(Ordering::Acquire)
}

pub fn fail_reason() -> &'static str {
    if !PRE_OK.load(Ordering::Acquire) {
        "the futex fault and mismatch checks did not pass"
    } else if BAD.load(Ordering::Acquire) {
        "a futex Weave returned an unexpected error"
    } else if !MIS_SEEN.load(Ordering::Acquire) {
        "the mismatched user wait did not return without blocking"
    } else if !ZERO_OK.load(Ordering::Acquire) {
        "waking zero waiters did not leave both blocked"
    } else if WOKE_N.load(Ordering::Acquire) != 1 {
        "wake of one did not return 1"
    } else if WOKE_WRITES.load(Ordering::Acquire) != 1 {
        "not exactly one waiter resumed"
    } else {
        "the other waiter did not stay blocked"
    }
}

pub fn syscall(weave: u32, num: u64, addr: u64, arg: u64, frame: u64) -> Outcome {
    if num == SYS_FUTEX_WAIT {
        let expected = arg as u32;
        wait(weave, addr, expected, frame)
    } else if num == SYS_FUTEX_WAKE {
        Outcome::Done(wake(addr, arg as u32))
    } else {
        Outcome::Done(tindr_sched::ERR_UNKNOWN)
    }
}
