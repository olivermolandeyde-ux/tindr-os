// SPDX-License-Identifier: Apache-2.0
//! Weave control blocks, the user-mode address region, syscalls, and the
//! preemptive round-robin scheduler (M3 T6–T11).
//!
//! A Weave has a name, a kernel stack in the higher half, a user stack in the
//! low half, and a saved trap frame. Only the boot CPU runs Weaves in M3.
//!
//! Locking: the tick itself ([`on_tick`]) only touches atomics. Everything else
//! goes through `SCHED`, which the timer IRQ also takes on its way out
//! ([`maybe_switch`]). It is therefore an `IrqSpinLock`, which can only be taken
//! with interrupts masked, so the holder cannot be interrupted by a handler that
//! wants the same lock. The scheduler is
//! switched on (`STARTED`) only in [`enter_first`], with interrupts masked, after
//! every Weave exists and just before the boot context is saved; until then the
//! tick and `maybe_switch` leave the scheduler alone.

use crate::paging::{self, USER_BASE};
use crate::sync::IrqSpinLock;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use zelqa_paging::{Flags, PAGE_4K};
use zelqa_sched::{
    MAX_WEAVES, Priority, QUANTUM_TICKS, RunQueue, WaitKey, WaitTable, classify, proves_preemption,
    stride,
};

const KERNEL_STACK: usize = 64 * 1024;
const USER_STACK: u64 = 8 * 1024;
const TEXT_VA: u64 = USER_BASE;
const STRING_VA: u64 = USER_BASE + PAGE_4K;
const STACKS_VA: u64 = USER_BASE + 2 * PAGE_4K;
const TRACE_CAP: usize = 512;
const TEST_TICKS: u64 = 2_000; // 2 s at 1 kHz
/// Offsets of the three programs inside the user text page.
const CRASH_OFF: usize = 0x80;
const PROBE_OFF: usize = 0x100;
const FAULT_OFF: usize = 0x200;
const YIELD_OFF: usize = 0x280;
const FUTEX_WAIT_OFF: usize = 0x300;
const FUTEX_WAKE_OFF: usize = 0x500;
/// Fixed user address of the shared page used by the M5 tests.
pub const SHARED_VA: u64 = USER_BASE + 0x10_0000;
// Every Weave stack and its guard page must end below the shared page.
const _: () = assert!(STACKS_VA + MAX_WEAVES as u64 * (USER_STACK + PAGE_4K) <= SHARED_VA);
/// How long `test=sched-lock` holds the scheduler lock: several tick periods.
const LOCK_HOLD_NS: u64 = 5_000_000;
const SLICE_CAP: usize = 64;
/// `qemu:weaves` passes only when every Weave has written in this many separate slices,
/// and at least this many slices in total ended in a timer preemption.
const WRITTEN_SLICES: u32 = 3;
const MIN_PREEMPTED: usize = 8;
/// A preempted slice is ten 1 ms ticks. The median must land within 0.5 ms (D66).
const SLICE_MIN_NS: u64 = 9_500_000;
const SLICE_MAX_NS: u64 = 10_500_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Free,
    Ready,
    Running,
    Blocked,
    Dead,
}

struct Weave {
    name: &'static str,
    state: State,
    /// Task whose address space and ledger this Weave uses. 0 is the M3 shared space.
    task: u32,
    /// Top (high address) of the kernel stack, 16-byte aligned.
    kstack_top: u64,
    /// Pointer to the saved trap frame on the kernel stack, or 0 before first run.
    frame: u64,
    user_sp: u64,
    entry: u64,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    fp: crate::arch::FpState,
    /// Scheduling weight (M5).
    priority: Priority,
    /// Stride `pass` while this Weave is not in the ready queue.
    vpass: u64,
    /// CPU whose ready queue holds this Weave (or which is running it).
    cpu: usize,
    /// A wake arrived after the Weave registered as blocked but before it left the CPU.
    wake_pending: bool,
    /// End-of-Task data for `TaskEvent` (M6, D85).
    exit_status: u64,
    end_reason: u32,
    end_addr: u64,
    end_pc: u64,
}

/// Per-CPU scheduler state, protected by the global `SCHED` lock.
struct CpuSched {
    queue: RunQueue,
    current: Option<u32>,
    /// `time::now()` when the running Weave got the CPU.
    slice_start: u64,
    wrote_this_slice: bool,
}

impl CpuSched {
    const fn empty() -> Self {
        CpuSched {
            queue: RunQueue::new(),
            current: None,
            slice_start: 0,
            wrote_this_slice: false,
        }
    }
}

struct Sched {
    weaves: [Weave; MAX_WEAVES],
    cpus: [CpuSched; crate::smp::MAX_CPUS],
    /// True for M5 tests: place new Weaves on the least-loaded CPU.
    smp_mode: bool,
    test: Option<TestKind>,
    start_tick: u64,
    trace: [u32; TRACE_CAP],
    trace_len: usize,
    /// Weaves killed for a fault, and whether one of them was a page fault and one
    /// an undefined instruction.
    kills: u32,
    killed_page_fault: bool,
    killed_undefined: bool,
    /// Bit `i` is set when looping Weave `i` wrote after the last kill.
    after_kill: u32,
    /// `yield` syscalls handled, and rounds the yielding Weave completed.
    yields: u32,
    yield_writes: u32,
    /// Another Weave got the CPU since the yielding Weave last wrote.
    other_ran: bool,
    yield_bad: bool,
    /// `write` calls refused with `ERR_FAULT`.
    bad_writes: u32,
    /// A looping Weave wrote something other than its own name: its registers or its
    /// user stack were not its own after a switch.
    wrong_name: bool,
    /// Per Weave: slices in which it wrote at least once. A Weave reads its name from
    /// its user stack for every write, so several written slices per Weave mean the
    /// stack survived being switched out and in.
    written_slices: [u32; MAX_WEAVES],
    preempt_slices: [u32; MAX_WEAVES],
    user_ready: bool,
    /// Lengths (ns) of slices that ended in a timer preemption.
    slices: [u64; SLICE_CAP],
    slices_len: usize,
    /// `exit` syscalls handled.
    exited: u32,
    /// Syscalls with a number outside the table.
    unknown_calls: u32,
    probe_ok: bool,
    probe_bad: bool,
    /// Writes from the looping Weave after the probe exited.
    after_exit: usize,
    /// `qemu:prio`: the high and low priority looping Weaves.
    prio_hi: Option<u32>,
    prio_lo: Option<u32>,
    /// Futex waiters, keyed by address space and word address (M5 T8).
    waiters: WaitTable,
    futex_blocked: bool,
    futex_woken: bool,
    futex_cross_cpu: bool,
    futex_ok: bool,
    futex_ok_count: u32,
    futex_waker_done: bool,
    futex_bad: bool,
    futex_blocks: u32,
    futex_wake_events: u32,
    /// `qemu:smp`: for each CPU, the bit set of Weaves that wrote on it.
    cpu_written: [u32; crate::smp::MAX_CPUS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestKind {
    Weaves,
    WeaveCrash,
    /// Seven Weaves fault at once while one survivor keeps running (M16 T8).
    CrashStorm,
    Syscalls,
    /// Two looping Weaves with different priorities (M5 T2).
    Prio,
    /// An M4 test whose pass condition lives in [`crate::ipc`].
    Ipc,
    /// Four vCPUs, four looping Weaves (M5 T6).
    Smp,
    /// Four vCPUs, 200 rounds without a stall (M5 T9).
    SmpStress,
    /// Futex wait/wake across CPUs (M5 T8).
    Futex,
    /// M6 userland: one of the C, Rust or Hearth tests.
    M6,
}

/// Every looping Weave, as a bit set.
const ALL_LOOPERS: u32 = (1 << crate::userprog::NAMES.len()) - 1;

static NEED_RESCHED: [AtomicBool; crate::smp::MAX_CPUS] =
    [const { AtomicBool::new(false) }; crate::smp::MAX_CPUS];
static SLICE: [AtomicU32; crate::smp::MAX_CPUS] =
    [const { AtomicU32::new(0) }; crate::smp::MAX_CPUS];
static STARTED: AtomicBool = AtomicBool::new(false);
/// Set when the test is over so application CPUs stop scheduling.
static STOP: AtomicBool = AtomicBool::new(false);
/// The test outcome, written before jumping back to the boot context.
static OUTCOME: AtomicU64 = AtomicU64::new(0);
const OUT_RUNNING: u64 = 0;
const OUT_PASS: u64 = 1;
const OUT_FAIL: u64 = 2;

static SCHED: IrqSpinLock<Sched> = IrqSpinLock::new(Sched::empty());

/// Tops of the mapped kernel stacks (guard page underneath). Filled by [`init`].
static KTOPS: [AtomicU64; MAX_WEAVES] = [const { AtomicU64::new(0) }; MAX_WEAVES];
/// Weaves whose current syscall registered an IPC wait and is about to switch out.
static BLOCKING: [AtomicBool; MAX_WEAVES] = [const { AtomicBool::new(false) }; MAX_WEAVES];
/// Set when a user trap's kernel SP was outside the current Weave's stack.
static SP_BAD: AtomicBool = AtomicBool::new(false);
/// How many user traps had SP inside the Weave's kernel stack (D66).
static SP_OK: AtomicU32 = AtomicU32::new(0);

impl Sched {
    const fn empty() -> Self {
        const W: Weave = Weave {
            name: "",
            state: State::Free,
            task: 0,
            kstack_top: 0,
            frame: 0,
            user_sp: 0,
            entry: 0,
            arg0: 0,
            arg1: 0,
            arg2: 0,
            fp: crate::arch::FpState::zero(),
            priority: Priority::Normal,
            vpass: 0,
            cpu: 0,
            wake_pending: false,
            exit_status: 0,
            end_reason: 0,
            end_addr: 0,
            end_pc: 0,
        };

        Sched {
            weaves: [W; MAX_WEAVES],
            cpus: [
                CpuSched::empty(),
                CpuSched::empty(),
                CpuSched::empty(),
                CpuSched::empty(),
            ],
            smp_mode: false,
            test: None,
            start_tick: 0,
            trace: [0; TRACE_CAP],
            trace_len: 0,
            kills: 0,
            killed_page_fault: false,
            killed_undefined: false,
            after_kill: 0,
            yields: 0,
            yield_writes: 0,
            other_ran: false,
            yield_bad: false,
            bad_writes: 0,
            wrong_name: false,
            written_slices: [0; MAX_WEAVES],
            preempt_slices: [0; MAX_WEAVES],
            user_ready: false,
            slices: [0; SLICE_CAP],
            slices_len: 0,
            exited: 0,
            unknown_calls: 0,
            probe_ok: false,
            probe_bad: false,
            after_exit: 0,
            prio_hi: None,
            prio_lo: None,
            waiters: WaitTable::new(),
            futex_blocked: false,
            futex_woken: false,
            futex_cross_cpu: false,
            futex_ok: false,
            futex_ok_count: 0,
            futex_waker_done: false,
            futex_bad: false,
            futex_blocks: 0,
            futex_wake_events: 0,
            cpu_written: [0; crate::smp::MAX_CPUS],
        }
    }

    fn alloc(&mut self, name: &'static str) -> Result<u32, &'static str> {
        let id = self
            .weaves
            .iter()
            .position(|w| matches!(w.state, State::Free | State::Dead))
            .ok_or("no free Weave slot")? as u32;
        let top = KTOPS[id as usize].load(Ordering::Acquire);
        if top == 0 {
            return Err("kernel stack is not mapped");
        }
        self.weaves[id as usize] = Weave {
            name,
            state: State::Ready,
            task: 0,
            kstack_top: top,
            frame: 0,
            user_sp: 0,
            entry: 0,
            arg0: 0,
            arg1: 0,
            arg2: 0,
            fp: crate::arch::FpState::fresh(),
            priority: Priority::Normal,
            vpass: self.min_pass(),
            cpu: 0,
            wake_pending: false,
            exit_status: 0,
            end_reason: 0,
            end_addr: 0,
            end_pc: 0,
        };
        Ok(id)
    }

    /// The `pass` a CPU has come to, when it has anything to tell by.
    fn floor_of(&self, cpu: usize) -> Option<u64> {
        let slot = &self.cpus[cpu];
        let running = slot.current.map(|id| self.weaves[id as usize].vpass);
        slot.queue.floor(running)
    }

    /// The lowest of them. An idle CPU has no say: read as zero it would give a new
    /// Weave all the turns until it had caught up with every other.
    fn min_pass(&self) -> u64 {
        (0..self.cpus.len())
            .filter_map(|cpu| self.floor_of(cpu))
            .min()
            .unwrap_or(0)
    }

    /// Where a Weave joins `cpu`.
    fn floor_on(&self, cpu: usize) -> u64 {
        self.floor_of(cpu).unwrap_or_else(|| self.min_pass())
    }

    fn any_ready(&self) -> bool {
        self.cpus.iter().any(|c| !c.queue.is_empty())
    }

    fn least_loaded_cpu(&self) -> usize {
        let n = crate::smp::cpu_count().max(1);
        let mut best = 0usize;
        let mut best_load = usize::MAX;
        for (cpu, cs) in self.cpus.iter().enumerate().take(n) {
            if !crate::smp::is_online(cpu) {
                continue;
            }
            let load = cs.queue.len() + usize::from(cs.current.is_some());
            if load < best_load {
                best = cpu;
                best_load = load;
            }
        }
        best
    }
}

/// Called from the 1 kHz tick with the number of elapsed periods; only atomics,
/// never a lock or a draw. A catch-up interrupt adds all missed periods in one
/// step so one quantum expires once instead of producing a burst of preemptions.
pub fn on_tick_n(periods: u64) {
    if !STARTED.load(Ordering::Acquire) {
        return;
    }
    let cpu = crate::smp::current_cpu();
    let add = periods.min(u64::from(u32::MAX)) as u32;
    let n = SLICE[cpu]
        .fetch_add(add, Ordering::Relaxed)
        .saturating_add(add);
    if n >= QUANTUM_TICKS {
        NEED_RESCHED[cpu].store(true, Ordering::Release);
    }
}

/// Called from the IPI handler: ask this CPU to reschedule.
pub fn on_ipi() {
    let cpu = crate::smp::current_cpu();
    NEED_RESCHED[cpu].store(true, Ordering::Release);
}

fn reset_slice(cpu: usize) {
    SLICE[cpu].store(0, Ordering::Relaxed);
    NEED_RESCHED[cpu].store(false, Ordering::Relaxed);
}

/// Sets up syscall entry and the user-mode region. The scheduler itself stays off
/// until [`enter_first`].
pub fn init() -> Result<(), &'static str> {
    for (i, slot) in KTOPS.iter().enumerate() {
        let top = paging::map_kernel_stack(i)?;
        slot.store(top, Ordering::Release);
    }
    ensure_idle_stacks()?;
    crate::kprintln!("stacks: guard page under each kernel stack");
    crate::arch::init_user_mode()?;
    map_user_region()
}

/// Maps the per-CPU idle stacks if they are not mapped yet. Called before AP
/// bring-up and again from [`init`].
pub fn ensure_idle_stacks() -> Result<(), &'static str> {
    for (cpu, slot) in IDLE_TOPS.iter().enumerate() {
        if slot.load(Ordering::Acquire) == 0 {
            let top = paging::map_kernel_stack(MAX_WEAVES + cpu)?;
            slot.store(top, Ordering::Release);
        }
    }
    Ok(())
}

/// Top of `cpu`'s idle stack, mapped by [`init`].
pub fn idle_stack_top(cpu: usize) -> u64 {
    IDLE_TOPS
        .get(cpu)
        .map(|t| t.load(Ordering::Acquire))
        .unwrap_or(0)
}

fn map_user_region() -> Result<(), &'static str> {
    let text_pa = crate::memory::alloc_raw_frame().ok_or("no frame for user text")?;
    let str_pa = crate::memory::alloc_raw_frame().ok_or("no frame for user strings")?;
    // The three programs share the text page at fixed offsets.
    let mut page = [0u8; PAGE_4K as usize];
    for (off, room, code) in [
        (0, CRASH_OFF, crate::userprog::loop_code()),
        (
            CRASH_OFF,
            PROBE_OFF - CRASH_OFF,
            crate::userprog::crash_code(),
        ),
        (
            PROBE_OFF,
            FAULT_OFF - PROBE_OFF,
            crate::userprog::probe_code(),
        ),
        (
            FAULT_OFF,
            YIELD_OFF - FAULT_OFF,
            crate::userprog::fault_code(),
        ),
        (
            YIELD_OFF,
            FUTEX_WAIT_OFF - YIELD_OFF,
            crate::userprog::yield_code(),
        ),
        (
            FUTEX_WAIT_OFF,
            FUTEX_WAKE_OFF - FUTEX_WAIT_OFF,
            crate::userprog::futex_wait_code(),
        ),
        (
            FUTEX_WAKE_OFF,
            PAGE_4K as usize - FUTEX_WAKE_OFF,
            crate::userprog::futex_wake_code(),
        ),
    ] {
        if code.is_empty() || code.len() > room {
            return Err("a user program does not fit its slot in the text page");
        }
        page[off..off + code.len()].copy_from_slice(code);
    }
    paging::write_phys(text_pa, &page)?;

    let mut strings = [0u8; PAGE_4K as usize];
    let mut off = 0usize;
    for name in crate::userprog::NAMES
        .iter()
        .chain(core::iter::once(&crate::userprog::CRASH_NAME))
    {
        let b = name.as_bytes();
        if off + b.len() + 1 > strings.len() {
            return Err("user string table is full");
        }
        strings[off..off + b.len()].copy_from_slice(b);
        off += b.len() + 1; // trailing NUL as a separator; write() uses the length
    }
    paging::write_phys(str_pa, &strings)?;
    paging::map_user(TEXT_VA, text_pa, PAGE_4K, Flags::USER_CODE)?;
    paging::map_user(STRING_VA, str_pa, PAGE_4K, Flags::USER_RO)?;

    for i in 0..MAX_WEAVES {
        let pa0 = crate::memory::alloc_raw_frame().ok_or("no frame for a user stack")?;
        let pa1 = crate::memory::alloc_raw_frame().ok_or("no frame for a user stack")?;
        // One unmapped page, then the 8 KiB stack. A store below the stack faults (D64).
        let slot = STACKS_VA + i as u64 * (USER_STACK + PAGE_4K);
        let va = slot + PAGE_4K;
        paging::map_user(va, pa0, PAGE_4K, Flags::USER_DATA)?;
        paging::map_user(va + PAGE_4K, pa1, PAGE_4K, Flags::USER_DATA)?;
        if paging::space_mapped(0, slot) {
            return Err("a user stack guard page is mapped");
        }
    }
    let shared_pa = crate::memory::alloc_raw_frame().ok_or("no frame for the shared page")?;
    let zeros = [0u8; PAGE_4K as usize];
    paging::write_phys(shared_pa, &zeros)?;
    paging::map_user(SHARED_VA, shared_pa, PAGE_4K, Flags::USER_DATA)?;
    let mut g = SCHED.lock();
    g.user_ready = true;
    Ok(())
}

fn string_va(name: &str) -> Result<(u64, u64), &'static str> {
    let mut off = 0u64;
    for n in crate::userprog::NAMES
        .iter()
        .chain(core::iter::once(&crate::userprog::CRASH_NAME))
    {
        if *n == name {
            return Ok((STRING_VA + off, n.len() as u64));
        }
        off += n.len() as u64 + 1;
    }
    Err("unknown Weave name")
}

fn m3_stack_top(id: u32) -> u64 {
    let slot = STACKS_VA + id as u64 * (USER_STACK + PAGE_4K);
    slot + PAGE_4K + USER_STACK
}

fn spawn(name: &'static str, entry: u64, arg0: u64, arg1: u64) -> Result<u32, &'static str> {
    spawn_full(Spawn {
        name,
        entry,
        arg0,
        arg1,
        priority: Priority::Normal,
        ..Spawn::DEFAULT
    })
}

/// Everything needed to create a Weave. `DEFAULT` covers the fields an M3 test
/// leaves at zero; `spawn_born` fills all of them from an M4 `Born`.
struct Spawn {
    name: &'static str,
    entry: u64,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    task: u32,
    user_sp: Option<u64>,
    priority: Priority,
}

impl Spawn {
    const DEFAULT: Spawn = Spawn {
        name: "",
        entry: 0,
        arg0: 0,
        arg1: 0,
        arg2: 0,
        task: 0,
        user_sp: None,
        priority: Priority::Normal,
    };
}

fn spawn_full(s: Spawn) -> Result<u32, &'static str> {
    let Spawn {
        name,
        entry,
        arg0,
        arg1,
        arg2,
        task,
        user_sp,
        priority,
    } = s;
    let mut g = SCHED.lock();
    if !g.user_ready {
        return Err("user region is not mapped");
    }
    let id = g.alloc(name)?;
    let w = &mut g.weaves[id as usize];
    w.entry = entry;
    w.arg0 = arg0;
    w.arg1 = arg1;
    w.arg2 = arg2;
    w.task = task;
    w.user_sp = user_sp.unwrap_or_else(|| m3_stack_top(id));
    w.priority = priority;
    let frame =
        crate::arch::build_user_frame(w.kstack_top, w.entry, w.user_sp, w.arg0, w.arg1, w.arg2);
    w.frame = frame as u64;
    let target = if g.smp_mode { g.least_loaded_cpu() } else { 0 };
    let pass = g.floor_on(target);
    g.weaves[id as usize].vpass = pass;
    g.weaves[id as usize].cpu = target;
    let _ = g.cpus[target].queue.enqueue(id, priority, pass);
    Ok(id)
}

fn spawn_loop(name: &'static str) -> Result<u32, &'static str> {
    spawn_loop_prio(name, Priority::Normal)
}

fn spawn_loop_prio(name: &'static str, priority: Priority) -> Result<u32, &'static str> {
    let (ptr, len) = string_va(name)?;
    spawn_full(Spawn {
        name,
        entry: TEXT_VA,
        arg0: ptr,
        arg1: len,
        priority,
        ..Spawn::DEFAULT
    })
}

fn spawn_crash() -> Result<u32, &'static str> {
    spawn(
        crate::userprog::CRASH_NAME,
        TEXT_VA + CRASH_OFF as u64,
        0,
        0,
    )
}

fn spawn_fault() -> Result<u32, &'static str> {
    spawn(
        crate::userprog::FAULT_NAME,
        TEXT_VA + FAULT_OFF as u64,
        0,
        0,
    )
}

fn spawn_yielder() -> Result<u32, &'static str> {
    spawn(
        crate::userprog::YIELD_NAME,
        TEXT_VA + YIELD_OFF as u64,
        0,
        0,
    )
}

fn spawn_probe() -> Result<u32, &'static str> {
    spawn(
        crate::userprog::PROBE_NAME,
        TEXT_VA + PROBE_OFF as u64,
        0,
        0,
    )
}

fn spawn_futex_waiter(ready_off: u64, rounds: u64) -> Result<u32, &'static str> {
    spawn_full(Spawn {
        name: crate::userprog::FUTEX_WAIT_NAME,
        entry: TEXT_VA + FUTEX_WAIT_OFF as u64,
        arg0: SHARED_VA,
        arg1: ready_off,
        arg2: rounds,
        ..Spawn::DEFAULT
    })
}

fn spawn_futex_waker(waiters: u64, rounds: u64) -> Result<u32, &'static str> {
    spawn_full(Spawn {
        name: crate::userprog::FUTEX_WAKE_NAME,
        entry: TEXT_VA + FUTEX_WAKE_OFF as u64,
        arg0: SHARED_VA,
        arg1: waiters,
        arg2: rounds,
        ..Spawn::DEFAULT
    })
}

fn reset_shared() {
    // SHARED_VA is a writable user page in space 0; go through `user_copy` so
    // SMAP/PAN allows the store (M14 T8).
    let zeros = [0u8; 16];
    let _ = crate::arch::user_copy(SHARED_VA as *mut u8, zeros.as_ptr(), zeros.len());
}

fn set_smp_mode(on: bool) {
    ALL_CPUS.store(on, Ordering::Relaxed);
    SCHED.lock().smp_mode = on;
    if on {
        crate::smp::enable_ap_timers();
    }
}

/// Four vCPUs, four looping Weaves: every CPU must run a distinct Weave and
/// count its own timer interrupts (M5 T6).
pub fn test_smp() -> Result<(), &'static str> {
    init()?;
    set_smp_mode(true);
    for name in crate::userprog::NAMES {
        spawn_loop(name)?;
    }
    run_test(TestKind::Smp)
}

/// Four vCPUs, three waiting Weaves and one waker, for 200 futex rounds
/// without a hang or starvation (M5 T9).
pub fn test_smp_stress() -> Result<(), &'static str> {
    init()?;
    set_smp_mode(true);
    reset_shared();
    for i in 0..3u64 {
        spawn_futex_waiter(4 + 4 * i, 200)?;
    }
    spawn_futex_waker(3, 200)?;
    run_test(TestKind::SmpStress)
}

/// Changes a user page and checks that every CPU sees the change after the
/// TLB shootdown (M5 T7).
pub fn test_tlb() -> Result<(), &'static str> {
    init()?;
    paging::test_tlb()
}

/// One waiter blocks on a shared word; a waker on another CPU changes it and
/// wakes the waiter, which then reads the new value (M5 T8).
pub fn test_futex() -> Result<(), &'static str> {
    init()?;
    set_smp_mode(true);
    reset_shared();
    // Spawn the waker first so it owns CPU 0 while the waiter runs on CPU 1.
    // With the waiter first, CPU 0 can finish blocking and steal the waker.
    spawn_futex_waker(1, 1)?;
    spawn_futex_waiter(4, 1)?;
    run_test(TestKind::Futex)
}

/// Runs four looping Weaves until the serial trace proves preemption.
pub fn test_weaves() -> Result<(), &'static str> {
    init()?;
    for name in crate::userprog::NAMES {
        spawn_loop(name)?;
    }
    run_test(TestKind::Weaves)
}

/// Two looping Weaves with different weights: High must get about eight times
/// as many slices as Low, and Low must still run (M5 T2).
pub fn test_prio() -> Result<(), &'static str> {
    init()?;
    let hi = spawn_loop_prio(crate::userprog::NAMES[0], Priority::High)?;
    let lo = spawn_loop_prio(crate::userprog::NAMES[1], Priority::Low)?;
    {
        let mut g = SCHED.lock();
        g.prio_hi = Some(hi);
        g.prio_lo = Some(lo);
    }
    run_test(TestKind::Prio)
}

/// Like [`test_weaves`], plus two Weaves that fault (an undefined instruction and a
/// store to an unmapped address). Both must be killed, and every one of the four
/// looping Weaves must write again after the second kill.
pub fn test_weave_crash() -> Result<(), &'static str> {
    init()?;
    for name in crate::userprog::NAMES {
        spawn_loop(name)?;
    }
    spawn_crash()?;
    spawn_fault()?;
    run_test(TestKind::WeaveCrash)
}

/// Every free Weave slot faults at once (undefined instruction and page fault),
/// while one survivor keeps writing. Kills must match the storm exactly and the
/// survivor must run again after the last kill (M16 T8).
pub fn test_crash_storm() -> Result<(), &'static str> {
    init()?;
    spawn_loop(crate::userprog::NAMES[0])?;
    for i in 0..CRASH_STORM_KILLS {
        if i % 2 == 0 {
            spawn_crash()?;
        } else {
            spawn_fault()?;
        }
    }
    run_test(TestKind::CrashStorm)
}

/// Number of faulting Weaves in the crash storm: every slot except the survivor.
const CRASH_STORM_KILLS: u32 = (zelqa_sched::MAX_WEAVES - 1) as u32;

/// One looping Weave, the probe and the yielder: an unknown syscall number returns the
/// error value to user mode, a Weave that calls `exit` never runs again while the others
/// do, and every `yield` hands the CPU to another Weave before the yielder runs again.
pub fn test_syscalls() -> Result<(), &'static str> {
    init()?;
    spawn_loop(crate::userprog::NAMES[0])?;
    spawn_probe()?;
    spawn_yielder()?;
    run_test(TestKind::Syscalls)
}

/// The locking rules behind D43, checked directly instead of waiting for a race:
/// the scheduler stays off until the first Weave is entered, the scheduler lock
/// masks interrupts for as long as it is held (no tick is delivered, even with the
/// scheduler switched on), and the interrupt state comes back afterwards.
pub fn test_sched_lock() -> Result<(), &'static str> {
    let irqs_on = || {
        let on = crate::arch::irq_save();
        crate::arch::irq_restore(on);
        on
    };
    if !irqs_on() {
        return Err("interrupts are not enabled before the test");
    }
    init()?;
    for name in crate::userprog::NAMES {
        spawn_loop(name)?;
    }
    if STARTED.load(Ordering::Acquire) {
        return Err("the scheduler was switched on before the first Weave was entered");
    }
    let (masked, t0, t1) = {
        let g = SCHED.lock();
        let masked = !irqs_on();
        // From here a tick that got through would reach `maybe_switch`, find the
        // scheduler on, and spin on the lock we hold: the deadlock of D43.
        STARTED.store(true, Ordering::Release);
        let t0 = crate::time::tick_count();
        let n0 = crate::time::now();
        while crate::time::now().saturating_sub(n0) < LOCK_HOLD_NS {
            core::hint::spin_loop();
        }
        let t1 = crate::time::tick_count();
        STARTED.store(false, Ordering::Release);
        drop(g);
        (masked, t0, t1)
    };
    if !masked {
        return Err("interrupts were enabled while the scheduler lock was held");
    }
    if t1 != t0 {
        return Err("a tick was delivered while the scheduler lock was held");
    }
    if !irqs_on() {
        return Err("releasing the scheduler lock did not restore interrupts");
    }
    crate::time::wait_ns(3_000_000);
    if crate::time::tick_count() == t1 {
        return Err("the tick did not resume after the lock was released");
    }
    crate::kprintln!("sched-lock: no tick in 5 ms under the lock; ticks resumed after");
    // The scheduler must still work after all that.
    run_test(TestKind::Weaves)
}

fn run_test(kind: TestKind) -> Result<(), &'static str> {
    {
        let mut g = SCHED.lock();
        g.test = Some(kind);
        g.start_tick = crate::time::tick_count();
        OUTCOME.store(OUT_RUNNING, Ordering::Release);
        STOP.store(false, Ordering::Release);
    }
    let first = {
        let g = SCHED.lock();
        g.cpus[0]
            .queue
            .iter()
            .next()
            .or_else(|| g.cpus.iter().find_map(|c| c.queue.iter().next()))
    };
    let Some(first) = first else {
        return Err("no Weave to run");
    };
    enter_first(first);
    if !BOOT_RESTORED.load(Ordering::Acquire) {
        return Err("the boot context was not restored when the Weaves finished");
    }
    if DF_LEAKED.load(Ordering::Acquire) {
        return Err("the kernel ran with the user's direction flag set");
    }
    if cfg!(target_arch = "x86_64")
        && kind != TestKind::Syscalls
        && kind != TestKind::Ipc
        && kind != TestKind::Smp
        && kind != TestKind::SmpStress
        && kind != TestKind::Futex
        && kind != TestKind::M6
        && DF_TRAPS.load(Ordering::Acquire) == 0
    {
        return Err("no trap came from user code with the direction flag set");
    }
    if SP_BAD.load(Ordering::Acquire) {
        return Err("the kernel stack pointer was outside the Weave's stack");
    }
    if (kind != TestKind::Ipc || crate::ipc::sp_check_required())
        && SP_OK.load(Ordering::Acquire) == 0
    {
        return Err("the kernel stack pointer was never checked");
    }
    match OUTCOME.load(Ordering::Acquire) {
        OUT_PASS if kind == TestKind::Weaves => report_slices(),
        OUT_PASS if kind == TestKind::Prio => report_prio(),
        OUT_PASS if kind == TestKind::Smp => report_smp(),
        OUT_PASS if kind == TestKind::SmpStress => report_stress(),
        OUT_PASS => Ok(()),
        OUT_FAIL => Err(fail_reason()),
        _ => Err("scheduler returned without an outcome"),
    }
}

fn fail_reason() -> &'static str {
    let g = SCHED.lock();
    if g.wrong_name {
        return "a Weave wrote another name: its user stack or registers were not its own";
    }
    match g.test {
        Some(TestKind::Weaves) => {
            if g.kills > 0 {
                "a looping Weave faulted (its user stack is not usable)"
            } else if g.trace_len == 0 {
                "no Weave wrote anything"
            } else if proves_preemption(&g.trace[..g.trace_len], &[0, 1, 2, 3]) {
                "not every Weave wrote in three separate slices"
            } else {
                "the write order does not prove preemption"
            }
        }
        Some(TestKind::WeaveCrash) => {
            if !g.killed_undefined {
                "the Weave with the undefined instruction was not killed"
            } else if !g.killed_page_fault {
                "the Weave with the page fault was not killed"
            } else if g.kills != 2 {
                "a Weave that did not fault was killed"
            } else {
                "not every other Weave kept running after the crashes"
            }
        }
        Some(TestKind::CrashStorm) => {
            if g.kills != CRASH_STORM_KILLS {
                "the crash storm did not kill exactly one Weave per fault"
            } else if !g.killed_undefined || !g.killed_page_fault {
                "the storm did not cover both undefined instructions and page faults"
            } else if g.after_kill & 1 == 0 {
                "the surviving Weave did not run again after the last crash"
            } else {
                "a faulting Weave stayed alive after the crash storm"
            }
        }
        Some(TestKind::Syscalls) => {
            if g.probe_bad {
                "the probe saw a wrong error value, or ran again after exit"
            } else if g.bad_writes != 2 {
                "write did not refuse both bad buffers"
            } else if g.unknown_calls != 1 || !g.probe_ok {
                "the unknown syscall did not return the error value to user mode"
            } else if g.exited != 1 {
                "the probe did not exit"
            } else if g.yield_bad {
                "the yielding Weave ran twice in a row: yield did not switch"
            } else if g.yields < 3 || g.yield_writes < 3 {
                "the yielding Weave did not complete three rounds"
            } else {
                "the looping Weave did not keep running after the probe exited"
            }
        }
        Some(TestKind::Prio) => {
            if g.kills > 0 {
                "a looping Weave faulted"
            } else if g.prio_hi.is_none() || g.prio_lo.is_none() {
                "the priority test did not spawn both Weaves"
            } else {
                "the high priority Weave did not get its weighted share, or the low one starved"
            }
        }
        Some(TestKind::Ipc) => "the task test did not reach its pass condition",
        Some(TestKind::M6) => "the M6 userland test did not reach its pass condition",
        Some(TestKind::Smp) => {
            if g.kills > 0 {
                "a looping Weave faulted"
            } else if g.cpu_written.contains(&0) {
                "at least one CPU never ran a Weave"
            } else {
                "the CPUs did not run distinct Weaves, or a CPU counted no ticks"
            }
        }
        Some(TestKind::SmpStress) => "the 4-vCPU stress test stalled or ran too few rounds",
        Some(TestKind::Futex) => {
            if g.futex_bad {
                "the waiter saw a wrong value after wake"
            } else if !g.futex_blocked {
                "the waiter never blocked"
            } else if !g.futex_woken {
                "wake did not find a waiter"
            } else if !g.futex_cross_cpu {
                "the waiter and waker ran on the same CPU"
            } else {
                "the waiter did not finish after wake"
            }
        }
        None => "Weave test failed",
    }
}

/// Logs the measured length of the preempted slices and checks the 10 ms quantum.
fn report_slices() -> Result<(), &'static str> {
    let (mut slices, n) = {
        let g = SCHED.lock();
        (g.slices, g.slices_len)
    };
    if n < MIN_PREEMPTED {
        return Err("too few slices ended in a timer preemption");
    }
    let s = &mut slices[..n];
    s.sort_unstable();
    let us = |ns: u64| ns / 1_000;
    let median = s[n / 2];
    crate::kprintln!(
        "weaves: {n} preempted slices, min {} us, median {} us, max {} us",
        us(s[0]),
        us(median),
        us(s[n - 1])
    );
    if !(SLICE_MIN_NS..=SLICE_MAX_NS).contains(&median) {
        return Err("the median preempted slice is not 10 ms");
    }
    Ok(())
}

/// Logs which Weave each CPU ran and how many ticks it counted.
fn report_smp() -> Result<(), &'static str> {
    let n = crate::smp::cpu_count();
    let mut rows = [(0u64, "?"); crate::smp::MAX_CPUS];
    {
        let g = SCHED.lock();
        for (cpu, row) in rows.iter_mut().enumerate().take(n) {
            let m = g.cpu_written[cpu];
            let id = m.trailing_zeros() as usize;
            let name = g.weaves.get(id).map(|w| w.name).unwrap_or("?");
            *row = (crate::time::ticks_of(cpu), name);
        }
    }
    for (cpu, &(ticks, name)) in rows.iter().enumerate().take(n) {
        crate::log::serial_line(format_args!("smp: cpu {cpu} ran {name}, ticks {ticks}"));
    }
    Ok(())
}

/// Logs the per-CPU tick counts of `qemu:smp-stress`.
fn report_stress() -> Result<(), &'static str> {
    let n = crate::smp::cpu_count();
    let mut parts = [0u64; crate::smp::MAX_CPUS];
    for (cpu, part) in parts.iter_mut().enumerate().take(n) {
        *part = crate::time::ticks_of(cpu);
    }
    let (blocks, wakes, ok, waker_done) = {
        let g = SCHED.lock();
        (
            g.futex_blocks,
            g.futex_wake_events,
            g.futex_ok_count,
            g.futex_waker_done,
        )
    };
    crate::log::serial_line(format_args!(
        "smp-stress: {} CPUs, 200 rounds, blocks {blocks}, wakes {wakes}, ok {ok}, waker {waker_done}, ticks {:?}",
        n,
        &parts[..n]
    ));
    Ok(())
}

/// Logs the slice counts of the two Weaves in `qemu:prio`.
fn report_prio() -> Result<(), &'static str> {
    let g = SCHED.lock();
    let (Some(hi), Some(lo)) = (g.prio_hi, g.prio_lo) else {
        return Err("the priority test did not spawn both Weaves");
    };
    let h = g.preempt_slices[hi as usize];
    let l = g.preempt_slices[lo as usize];
    drop(g);
    crate::kprintln!("prio: high {h} slices, low {l} slices (weights 8 to 1)");
    Ok(())
}

fn enter_first(id: u32) {
    // Masked until the first Weave's exception return unmasks them: no tick may see
    // the scheduler half started, or land between restoring the return state and
    // the return itself.
    let irq = crate::arch::irq_save();
    let (frame, top, user_sp, task) = {
        let mut g = SCHED.lock();
        for cs in g.cpus.iter_mut() {
            let _ = cs.queue.remove(id);
        }
        g.cpus[0].current = Some(id);
        let w = &mut g.weaves[id as usize];
        w.state = State::Running;
        w.cpu = 0;
        // The first Weave has used its first turn: advance its pass here, just
        // as `next_frame` does for every later pick (D76).
        w.vpass = w.vpass.saturating_add(stride(w.priority.weight()));
        g.cpus[0].slice_start = crate::time::now();
        g.cpus[0].wrote_this_slice = false;
        let w = &g.weaves[id as usize];
        (w.frame, w.kstack_top, w.user_sp, w.task)
    };
    reset_slice(0);
    crate::arch::set_kernel_stack(top);
    crate::arch::set_user_sp(user_sp);
    crate::ipc::activate_task(task);
    restore_fp();
    STARTED.store(true, Ordering::Release);
    crate::smp::send_ipi_all_others(crate::smp::IPI_VECTOR);
    // SAFETY: boot CPU, once per test, interrupts masked; resume_boot jumps back to
    // this call (still masked, from inside a trap handler).
    let restored = unsafe {
        crate::arch::capture_boot_and_enter(frame as *mut u8, core::ptr::addr_of_mut!(BOOT_SAVE))
    };
    BOOT_RESTORED.store(restored, Ordering::Release);
    crate::arch::irq_restore(irq);
}

static mut BOOT_SAVE: crate::arch::BootCtx = crate::arch::BootCtx::empty();
/// Traps taken from user code that had the direction flag set (x86-64 only).
static DF_TRAPS: AtomicU32 = AtomicU32::new(0);
/// The kernel was seen running with the direction flag set.
static DF_LEAKED: AtomicBool = AtomicBool::new(false);
/// Whether the boot context's callee-saved registers survived the trip through the Weaves.
static BOOT_RESTORED: AtomicBool = AtomicBool::new(false);

fn finish(pass: bool) -> ! {
    OUTCOME.store(if pass { OUT_PASS } else { OUT_FAIL }, Ordering::Release);
    STARTED.store(false, Ordering::Release);
    STOP.store(true, Ordering::Release);
    crate::smp::send_ipi_all_others(crate::smp::IPI_VECTOR);
    // SAFETY: we only finish after capture_boot_and_enter has saved the context.
    unsafe { crate::arch::resume_boot(core::ptr::addr_of_mut!(BOOT_SAVE)) }
}

/// After an IRQ or syscall: maybe rotate, maybe stop the test, return the next frame.
pub fn maybe_switch(frame: *mut u8, from_user: bool, reason: Switch) -> *mut u8 {
    let cpu = crate::smp::current_cpu();
    if STOP.load(Ordering::Acquire) && cpu != 0 {
        crate::arch::halt_forever();
    }
    #[cfg(target_arch = "aarch64")]
    ensure_ap_timer_started(cpu);
    if !STARTED.load(Ordering::Acquire) {
        return frame;
    }
    // A Weave is about to run again: idle may have stopped this CPU's tick.
    crate::time::ensure_tick_running();
    if from_user {
        save_fp();
        check_kernel_sp();
        save_current(frame);
        // x86-64: the test programs trap with the direction flag set. The kernel
        // must never run with it (D53), and the test must really have seen it.
        if crate::arch::frame_user_df(frame) {
            DF_TRAPS.fetch_add(1, Ordering::Relaxed);
        }
        if !crate::arch::kernel_df_clear() {
            DF_LEAKED.store(true, Ordering::Release);
        }
    }
    if cpu == 0
        && let Some(pass) = test_done()
    {
        finish(pass);
    }
    let should = {
        let g = SCHED.lock();
        let cs = &g.cpus[cpu];
        match reason {
            Switch::Preempt | Switch::None => {
                // A timer IRQ from user mode is Preempt. From the idle Weave it is
                // None, and that is when a Weave spawned by idle has to be entered.
                let quantum = reason == Switch::Preempt
                    && from_user
                    && NEED_RESCHED[cpu].load(Ordering::Acquire);
                let idle_ready = cs.current.is_none() && !cs.queue.is_empty();
                quantum || idle_ready
            }
            Switch::Yield | Switch::Exit | Switch::Kill | Switch::Block => true,
        }
    };
    if !should {
        if from_user {
            arm_current_stack();
            restore_fp();
        }
        return frame;
    }
    let next = next_frame(frame, reason);
    restore_fp();
    next
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    None,
    Preempt,
    Yield,
    Exit,
    Kill,
    Block,
}

fn save_current(frame: *mut u8) {
    let cpu = crate::smp::current_cpu();
    let mut g = SCHED.lock();
    if let Some(id) = g.cpus[cpu].current {
        g.weaves[id as usize].frame = frame as u64;
        g.weaves[id as usize].user_sp = crate::arch::read_user_sp(frame);
    }
}

fn arm_current_stack() {
    let cpu = crate::smp::current_cpu();
    let g = SCHED.lock();
    if let Some(id) = g.cpus[cpu].current {
        crate::arch::set_kernel_stack(g.weaves[id as usize].kstack_top);
        crate::arch::set_user_sp(g.weaves[id as usize].user_sp);
    }
}

enum Picked {
    Stay,
    Frame {
        frame: *mut u8,
        top: u64,
        user_sp: u64,
        task: u32,
        next: u32,
    },
    Idle {
        blocked: bool,
        any_ready: bool,
        any_running: bool,
    },
}

fn next_frame(cur_frame: *mut u8, reason: Switch) -> *mut u8 {
    let cpu = crate::smp::current_cpu();
    // (task, kind, reason, status, addr, pc) when the last Weave of a Task ends.
    let mut ended: Option<(u32, u32, u32, u32, u64, u64)> = None;
    let mut resume_wait: Option<(u32, u32)> = None;
    let picked = {
        let mut g = SCHED.lock();
        let mut stay = false;
        if let Some(cur) = g.cpus[cpu].current {
            BLOCKING[cur as usize].store(false, Ordering::Release);
            if reason == Switch::Preempt && g.slices_len < SLICE_CAP {
                let n = g.slices_len;
                g.slices[n] = crate::time::now().saturating_sub(g.cpus[cpu].slice_start);
                g.slices_len = n + 1;
                g.preempt_slices[cur as usize] += 1;
            }
            if reason == Switch::Exit {
                g.exited += 1;
            }
            if reason == Switch::Yield {
                g.yields += 1;
            }
            match reason {
                Switch::Exit | Switch::Kill => {
                    g.waiters.remove(cur);
                    let task = g.weaves[cur as usize].task;
                    let status = g.weaves[cur as usize].exit_status as u32;
                    let kill_reason = g.weaves[cur as usize].end_reason;
                    let end_addr = g.weaves[cur as usize].end_addr;
                    let end_pc = g.weaves[cur as usize].end_pc;
                    g.weaves[cur as usize].state = State::Dead;
                    for cs in g.cpus.iter_mut() {
                        let _ = cs.queue.remove(cur);
                    }
                    let other_live = g.weaves.iter().enumerate().any(|(i, w)| {
                        i as u32 != cur
                            && w.task == task
                            && matches!(w.state, State::Ready | State::Running | State::Blocked)
                    });
                    if !other_live {
                        let (kind, kr, st, addr, pc) = if reason == Switch::Exit {
                            (
                                zelqa_sched::EVENT_EXIT,
                                zelqa_sched::KILL_NONE,
                                status,
                                0,
                                0,
                            )
                        } else {
                            (zelqa_sched::EVENT_KILL, kill_reason, 0, end_addr, end_pc)
                        };
                        ended = Some((task, kind, kr, st, addr, pc));
                    }
                }
                Switch::Block => {
                    if g.weaves[cur as usize].wake_pending {
                        g.weaves[cur as usize].wake_pending = false;
                        g.weaves[cur as usize].state = State::Running;
                        g.weaves[cur as usize].frame = cur_frame as u64;
                        resume_wait = Some((cur, g.weaves[cur as usize].task));
                        stay = true;
                    } else {
                        g.weaves[cur as usize].state = State::Blocked;
                        g.weaves[cur as usize].frame = cur_frame as u64;
                        for cs in g.cpus.iter_mut() {
                            let _ = cs.queue.remove(cur);
                        }
                    }
                }
                Switch::Preempt | Switch::Yield => {
                    g.weaves[cur as usize].wake_pending = false;
                    g.weaves[cur as usize].state = State::Ready;
                    let pass = g.weaves[cur as usize].vpass;
                    let prio = g.weaves[cur as usize].priority;
                    g.weaves[cur as usize].cpu = cpu;
                    let _ = g.cpus[cpu].queue.enqueue(cur, prio, pass);
                    g.weaves[cur as usize].frame = cur_frame as u64;
                }
                Switch::None => {}
            }
        }
        if stay {
            Picked::Stay
        } else {
            let mut picked = g.cpus[cpu].queue.dequeue();
            if picked.is_none() && g.smp_mode {
                // Work stealing keeps all CPUs busy when one queue empties.
                for other in 0..crate::smp::MAX_CPUS {
                    if other == cpu || !crate::smp::is_online(other) {
                        continue;
                    }
                    if let Some((id, pass)) = g.cpus[other].queue.dequeue() {
                        g.weaves[id as usize].cpu = cpu;
                        picked = Some((id, pass));
                        break;
                    }
                }
            }
            if let Some((next, pass)) = picked {
                g.cpus[cpu].current = Some(next);
                count_busy(cpu, Some(g.weaves[next as usize].task));
                g.weaves[next as usize].state = State::Running;
                g.weaves[next as usize].vpass = pass;
                g.weaves[next as usize].cpu = cpu;
                g.cpus[cpu].slice_start = crate::time::now();
                g.cpus[cpu].wrote_this_slice = false;
                if g.weaves[next as usize].name != crate::userprog::YIELD_NAME {
                    g.other_ran = true;
                }
                let w = &g.weaves[next as usize];
                Picked::Frame {
                    frame: w.frame as *mut u8,
                    top: w.kstack_top,
                    user_sp: w.user_sp,
                    task: w.task,
                    next,
                }
            } else {
                let blocked = g.weaves.iter().any(|w| w.state == State::Blocked);
                let any_ready = g.any_ready();
                let any_running = g.weaves.iter().any(|w| w.state == State::Running);
                g.cpus[cpu].current = None;
                count_busy(cpu, None);
                Picked::Idle {
                    blocked,
                    any_ready,
                    any_running,
                }
            }
        }
    };
    if let Some((weave, task)) = resume_wait {
        crate::ipc::complete(weave, task, cur_frame);
    }
    if let Some((task, kind, reason, status, addr, pc)) = ended {
        crate::ipc::on_task_end(task, kind, reason, status, addr, pc);
    }
    match picked {
        Picked::Stay => cur_frame,
        Picked::Frame {
            frame,
            top,
            user_sp,
            task,
            next,
        } => {
            reset_slice(cpu);
            crate::arch::set_kernel_stack(top);
            crate::arch::set_user_sp(user_sp);
            crate::ipc::activate_task(task);
            crate::ipc::reap_ended();
            crate::ipc::complete(next, task, frame);
            frame
        }
        Picked::Idle {
            blocked,
            any_ready,
            any_running,
        } => {
            if cpu == 0 {
                // The last Task that ended left its address space in `dead_spaces`;
                // reap it before a test can pass and check its memory baseline.
                crate::ipc::reap_ended();
                // A test can pass while one Weave is still blocked (a send that is
                // waiting on a full gate). Ending here is what makes that observable.
                if let Some(pass) = test_done() {
                    finish(pass);
                }
                if !blocked && !any_ready && !any_running {
                    finish(false);
                }
            }
            // Nobody is ready and somebody is waiting: run the idle Weave (D62).
            idle_frame(cpu)
        }
    }
}

fn test_done() -> Option<bool> {
    let g = SCHED.lock();
    let kind = g.test?;
    if g.wrong_name {
        return Some(false);
    }
    if crate::ipc::guard_killed(g.killed_page_fault) {
        return Some(true);
    }
    if let Some(pass) = crate::ipc::poll() {
        return Some(pass);
    }
    let elapsed = crate::time::tick_count().saturating_sub(g.start_tick);
    match kind {
        TestKind::Weaves => {
            if g.kills > 0 {
                return Some(false);
            }
            let ok = proves_preemption(&g.trace[..g.trace_len], &[0, 1, 2, 3])
                && g.written_slices[..crate::userprog::NAMES.len()]
                    .iter()
                    .all(|&n| n >= WRITTEN_SLICES)
                && g.slices_len >= MIN_PREEMPTED;
            if ok {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                return Some(false);
            }
            None
        }
        TestKind::Prio => {
            if g.kills > 0 || g.wrong_name {
                return Some(false);
            }
            let (Some(hi), Some(lo)) = (g.prio_hi, g.prio_lo) else {
                return Some(false);
            };
            let h = g.preempt_slices[hi as usize];
            let l = g.preempt_slices[lo as usize];
            // 48 slices is enough for five full 8:1 rounds: steady state, no
            // transient from the first turn. Both weights must show up. Count
            // preempted slices, not writes: under TCG a Weave writes zero or
            // two times inside one slice.
            if g.slices_len >= 48 {
                return Some(h >= 6 * l.max(1) && l >= 3 && h >= 24);
            }
            if elapsed >= TEST_TICKS {
                return Some(false);
            }
            None
        }
        TestKind::WeaveCrash => {
            // Exactly the two faulting Weaves are dead, and all four others have
            // written since the second kill.
            let dead = g.weaves.iter().filter(|w| w.state == State::Dead).count();
            let after_kill = g.killed_undefined
                && g.killed_page_fault
                && g.kills == 2
                && dead == 2
                && g.after_kill == ALL_LOOPERS;
            if after_kill {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                return Some(false);
            }
            None
        }
        TestKind::CrashStorm => {
            let dead = g.weaves.iter().filter(|w| w.state == State::Dead).count();
            let ok = g.killed_undefined
                && g.killed_page_fault
                && g.kills == CRASH_STORM_KILLS
                && dead == CRASH_STORM_KILLS as usize
                && g.after_kill == 1;
            if ok {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                return Some(false);
            }
            None
        }
        TestKind::Syscalls => {
            if g.probe_bad || g.yield_bad {
                return Some(false);
            }
            let probe_dead = g
                .weaves
                .iter()
                .any(|w| w.name == crate::userprog::PROBE_NAME && w.state == State::Dead);
            if g.probe_ok
                && g.unknown_calls == 1
                && g.exited == 1
                && probe_dead
                && g.after_exit >= 2
                && g.yields >= 3
                && g.yield_writes >= 3
                && !g.yield_bad
                && g.bad_writes == 2
            {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                return Some(false);
            }
            None
        }
        TestKind::Ipc => {
            if elapsed >= TEST_TICKS {
                Some(false)
            } else {
                None
            }
        }
        TestKind::Smp => {
            let n = crate::smp::cpu_count();
            let mut seen = 0u32;
            let mut ok = n == 4;
            for (cpu, &mask) in g.cpu_written.iter().enumerate().take(n) {
                if mask == 0 || mask.count_ones() != 1 || crate::time::ticks_of(cpu) == 0 {
                    ok = false;
                }
                if seen & mask != 0 {
                    ok = false;
                }
                seen |= mask;
            }
            if ok && seen.count_ones() as usize == n {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                Some(false)
            } else {
                None
            }
        }
        TestKind::SmpStress => {
            if g.kills > 0 || g.futex_bad {
                return Some(false);
            }
            let n = crate::smp::cpu_count();
            let ok = n >= 4
                && (0..n).all(|cpu| crate::time::ticks_of(cpu) > 0)
                && g.futex_ok_count >= 3
                && g.futex_waker_done
                && g.futex_blocks >= 300
                && g.futex_wake_events >= 100;
            if ok {
                return Some(true);
            }
            if elapsed >= 5000 { Some(false) } else { None }
        }
        TestKind::Futex => {
            if g.futex_bad {
                return Some(false);
            }
            if g.futex_ok && g.futex_blocked && g.futex_woken && g.futex_cross_cpu {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                Some(false)
            } else {
                None
            }
        }
        TestKind::M6 => {
            // M7 driver tests include several user processes and disk I/O under TCG.
            // The M8 fs-test also creates 10 000 files on the real virtio disk.
            // driver-input injects a sequence of keys over QMP, which can cross the
            // default limit when the AArch64 TCG boot already took most of it.
            let limit = if matches!(crate::test_mode(), Some("fs-test" | "unix" | "net-stress")) {
                600_000
            } else if crate::test_mode().is_some_and(|m| {
                m == "app-test"
                    || m == "system-test"
                    || m == "install-test"
                    || m.starts_with("update-")
                    || m.starts_with("recovery-")
                    || m == "install-boot"
                    || m == "ab-boot"
                    || m == "syscall-fuzz"
                    || m == "room"
                    // The runner types and looks at the screen after the guest's PASS.
                    || m == "display-restart"
                    || m == "reader"
                    || m == "wifi-page"
                    || m.starts_with("net-")
            }) {
                120_000
            } else if crate::test_mode() == Some("driver-input") {
                30_000
            } else {
                15000
            };
            if elapsed >= limit { Some(false) } else { None }
        }
    }
}

/// A user-mode exception: kill the current Weave, log it, and run the next one.
pub fn kill_current(frame: *mut u8, why: &'static str, addr: u64) -> *mut u8 {
    let cpu = crate::smp::current_cpu();
    let pc = crate::arch::frame_pc(frame);
    let reason = match why {
        "page fault" => zelqa_sched::KILL_PAGE_FAULT,
        "undefined instruction" => zelqa_sched::KILL_UNDEFINED,
        _ => zelqa_sched::KILL_OTHER,
    };
    let (name, killed_id) = {
        let mut g = SCHED.lock();
        let id = g.cpus[cpu].current;
        let name = id.map(|i| g.weaves[i as usize].name).unwrap_or("?");
        if let Some(i) = id {
            g.weaves[i as usize].end_reason = reason;
            g.weaves[i as usize].end_addr = addr;
            g.weaves[i as usize].end_pc = pc;
        }
        g.kills += 1;
        match why {
            "page fault" => g.killed_page_fault = true,
            "undefined instruction" => g.killed_undefined = true,
            _ => {}
        }
        // Survivors must show up again after every kill.
        g.after_kill = 0;
        (name, id)
    };
    crate::kprintln!("weave: {name} killed ({why})");
    if let Some(id) = killed_id {
        crate::ipc::on_kill(id);
    }
    maybe_switch(frame, true, Switch::Kill)
}

/// Handles a syscall from the architecture stub. Returns the frame to resume.
pub fn handle_syscall(frame: *mut u8) -> *mut u8 {
    // M14 T3: a stop request from the app launcher ends the Task at its next
    // syscall, with a clean exit event for the supervisor (D109). The atomic
    // check keeps the normal syscall path free of extra locks.
    if crate::ipc::stop_check_needed() {
        let cpu = crate::smp::current_cpu();
        let (cur_id, cur_task) = {
            let g = SCHED.lock();
            match g.cpus[cpu].current {
                Some(id) => (Some(id), Some(g.weaves[id as usize].task)),
                None => (None, None),
            }
        };
        if let (Some(id), Some(task)) = (cur_id, cur_task)
            && crate::ipc::take_stop_request(task)
        {
            {
                let mut g = SCHED.lock();
                g.weaves[id as usize].exit_status = 0;
                g.weaves[id as usize].end_reason = zelqa_sched::KILL_NONE;
            }
            crate::ipc::on_kill(id);
            crate::arch::set_syscall_result(frame, 0);
            return maybe_switch(frame, true, Switch::Exit);
        }
    }
    crate::ipc::note_fuzz_call();
    let (num, a0, a1, a2) = crate::arch::syscall_args(frame);
    match classify(num) {
        Some(zelqa_sched::Syscall::Write) => {
            let rc = sys_write(a0, a1);
            crate::arch::set_syscall_result(frame, rc);
            maybe_switch(frame, true, Switch::Preempt)
        }
        Some(zelqa_sched::Syscall::Yield) => {
            crate::arch::set_syscall_result(frame, 0);
            maybe_switch(frame, true, Switch::Yield)
        }
        Some(zelqa_sched::Syscall::Wait) => sys_wait(frame, a0, a1),
        Some(zelqa_sched::Syscall::Wake) => sys_wake(frame, a0, a1),
        Some(zelqa_sched::Syscall::Exit) => {
            // A call whose reply could not be copied is no longer a queued wait,
            // but it still owns the gate. Exit has to cancel it (D75).
            let cpu = crate::smp::current_cpu();
            let id = {
                let mut g = SCHED.lock();
                let id = g.cpus[cpu].current;
                if let Some(i) = id {
                    g.weaves[i as usize].exit_status = a0;
                    g.weaves[i as usize].end_reason = zelqa_sched::KILL_NONE;
                }
                id
            };
            if let Some(id) = id {
                crate::ipc::on_kill(id);
            }
            crate::arch::set_syscall_result(frame, 0);
            maybe_switch(frame, true, Switch::Exit)
        }
        Some(_) => {
            let cpu = crate::smp::current_cpu();
            let (id, task) = {
                let mut g = SCHED.lock();
                let id = g.cpus[cpu].current.unwrap_or(0);
                let task = g.weaves[id as usize].task;
                // A wake received while in user mode belongs to an older wait; a
                // new blocking syscall registers its wait after this point.
                g.weaves[id as usize].wake_pending = false;
                (id, task)
            };
            let a3 = crate::arch::syscall_arg3(frame);
            match crate::ipc::syscall(id, task, num, a0, a1, a2, a3) {
                crate::ipc::Outcome::Done(rc) => {
                    crate::arch::set_syscall_result(frame, rc);
                    maybe_switch(frame, true, Switch::Preempt)
                }
                crate::ipc::Outcome::Block => maybe_switch(frame, true, Switch::Block),
                crate::ipc::Outcome::Spawn(..) => {
                    crate::arch::set_syscall_result(frame, zelqa_sched::ERR_NOMEM);
                    maybe_switch(frame, true, Switch::Preempt)
                }
            }
        }
        None => {
            crate::arch::set_syscall_result(frame, zelqa_sched::ERR_UNKNOWN);
            SCHED.lock().unknown_calls += 1;
            maybe_switch(frame, true, Switch::None)
        }
    }
}

fn sys_wait(frame: *mut u8, addr: u64, expected: u64) -> *mut u8 {
    if !paging::user_range_ok(addr, 4) {
        crate::arch::set_syscall_result(frame, zelqa_sched::ERR_FAULT);
        return maybe_switch(frame, true, Switch::None);
    }
    let key = WaitKey {
        space: paging::current_space_id(),
        addr: addr & !3,
    };
    // M14 T8: read the futex word through `user_copy`, because a direct kernel
    // load faults under SMAP/PAN.
    let read = || -> Option<u64> {
        let mut bytes = [0u8; 4];
        if crate::arch::user_copy(bytes.as_mut_ptr(), addr as *const u8, 4) {
            Some(u64::from(u32::from_ne_bytes(bytes)))
        } else {
            None
        }
    };
    let Some(current) = read() else {
        crate::arch::set_syscall_result(frame, zelqa_sched::ERR_FAULT);
        return maybe_switch(frame, true, Switch::None);
    };
    if current != expected {
        crate::arch::set_syscall_result(frame, 0);
        return maybe_switch(frame, true, Switch::Preempt);
    }
    // M14 T10: the syscall fuzzer must never sleep forever on a random wait.
    if crate::ipc::sysfuzz_active() {
        crate::arch::set_syscall_result(frame, zelqa_sched::ERR_AGAIN);
        return maybe_switch(frame, true, Switch::Preempt);
    }
    let cpu = crate::smp::current_cpu();
    let outcome: Result<bool, u64> = {
        let mut g = SCHED.lock();
        match g.cpus[cpu].current {
            None => Err(zelqa_sched::ERR_BUSY),
            Some(id) => {
                if !g.waiters.wait(key, id) {
                    Err(zelqa_sched::ERR_BUSY)
                } else if read() != Some(expected) {
                    // The waker changed the word after we checked it, before we registered.
                    g.waiters.remove(id);
                    Ok(false)
                } else {
                    g.futex_blocked = true;
                    g.futex_blocks += 1;
                    g.cpu_written[cpu] |= 1u32.checked_shl(id).unwrap_or(0);
                    g.weaves[id as usize].state = State::Blocked;
                    g.weaves[id as usize].wake_pending = false;
                    Ok(true)
                }
            }
        }
    };
    match outcome {
        Err(rc) => {
            crate::arch::set_syscall_result(frame, rc);
            maybe_switch(frame, true, Switch::Preempt)
        }
        Ok(false) => {
            crate::arch::set_syscall_result(frame, 0);
            maybe_switch(frame, true, Switch::Preempt)
        }
        Ok(true) => {
            crate::arch::set_syscall_result(frame, 0);
            maybe_switch(frame, true, Switch::Block)
        }
    }
}

fn sys_wake(frame: *mut u8, addr: u64, count: u64) -> *mut u8 {
    if !paging::user_range_ok(addr, 4) {
        crate::arch::set_syscall_result(frame, zelqa_sched::ERR_FAULT);
        return maybe_switch(frame, true, Switch::None);
    }
    let key = WaitKey {
        space: paging::current_space_id(),
        addr: addr & !3,
    };
    crate::arch::memory_barrier();
    let cpu = crate::smp::current_cpu();
    let mut ids = [0u32; zelqa_sched::MAX_WAITERS];
    let n = {
        let mut g = SCHED.lock();
        let n = g.waiters.wake(key, count as usize, &mut ids);
        if n > 0 {
            g.futex_woken = true;
            g.futex_wake_events += 1;
            for &id in ids[..n].iter() {
                if g.weaves.get(id as usize).is_some_and(|w| w.cpu != cpu) {
                    g.futex_cross_cpu = true;
                }
            }
        }
        n
    };
    for &id in ids[..n].iter() {
        wake(id);
    }
    crate::arch::set_syscall_result(frame, n as u64);
    maybe_switch(frame, true, Switch::Preempt)
}

fn sys_write(ptr: u64, len: u64) -> u64 {
    if len == 0 {
        return 0;
    }
    if len > 256 || !paging::user_range_ok(ptr, len) {
        SCHED.lock().bad_writes += 1;
        return zelqa_sched::ERR_FAULT;
    }
    let mut buf = [0u8; 256];
    let n = len as usize;
    // M14 T8: copy through the SMAP/PAN-aware primitive; a direct load from user
    // memory would fault while the protection is enabled.
    if !crate::arch::user_copy(buf.as_mut_ptr(), ptr as *const u8, n) {
        SCHED.lock().bad_writes += 1;
        return zelqa_sched::ERR_FAULT;
    }
    let text = core::str::from_utf8(&buf[..n]).unwrap_or("?");
    crate::kprintln!("{text}");
    record_write(text);
    n as u64
}

fn record_write(text: &str) {
    let cpu = crate::smp::current_cpu();
    let mut g = SCHED.lock();
    let Some(id) = g.cpus[cpu].current else {
        return;
    };
    let is_futex = g.weaves[id as usize].name == crate::userprog::FUTEX_WAIT_NAME
        || g.weaves[id as usize].name == crate::userprog::FUTEX_WAKE_NAME;
    if is_futex {
        if g.weaves[id as usize].name == crate::userprog::FUTEX_WAIT_NAME {
            match text {
                crate::userprog::FUTEX_OK => {
                    g.futex_ok = true;
                    g.futex_ok_count += 1;
                }
                _ => g.futex_bad = true,
            }
        } else if text != crate::userprog::FUTEX_WAKE_MSG {
            g.futex_bad = true;
        } else {
            g.futex_waker_done = true;
        }
        g.cpu_written[cpu] |= 1u32.checked_shl(id).unwrap_or(0);
        let notify = cpu != 0 && g.test.is_some();
        drop(g);
        if notify {
            // CPU 0 is the only CPU that may finish a test, and its idle loop
            // can park the tick: wake it so it re-checks the pass condition.
            crate::smp::send_ipi(0, crate::smp::IPI_VECTOR);
        }
        return;
    }
    if g.weaves[id as usize].name == crate::userprog::PROBE_NAME {
        match text {
            crate::userprog::PROBE_OK if g.exited == 0 => g.probe_ok = true,
            _ => g.probe_bad = true,
        }
        return;
    }
    if g.weaves[id as usize].name == crate::userprog::YIELD_NAME {
        // Between two rounds of the yielder, the scheduler must have run someone else.
        if text != crate::userprog::YIELD_MSG || (g.yield_writes > 0 && !g.other_ran) {
            g.yield_bad = true;
        }
        g.yield_writes += 1;
        g.other_ran = false;
        return;
    }
    // A looping Weave only ever writes its own name; the pointer and length live on
    // its user stack while it spins, so anything else means a broken switch.
    // M4 programs write other lines; those are scored by the IPC test, not this check.
    if !crate::userprog::NAMES.contains(&g.weaves[id as usize].name) {
        drop(g);
        crate::ipc::observe_write(text);
        return;
    }
    if text != g.weaves[id as usize].name {
        g.wrong_name = true;
        return;
    }
    g.cpu_written[cpu] |= 1u32.checked_shl(id).unwrap_or(0);
    if !g.cpus[cpu].wrote_this_slice {
        g.cpus[cpu].wrote_this_slice = true;
        g.written_slices[id as usize] += 1;
    }
    // Only the looping names count toward the preemption trace.
    if crate::userprog::NAMES.contains(&text) {
        if g.trace_len < TRACE_CAP {
            let n = g.trace_len;
            g.trace[n] = id;
            g.trace_len = n + 1;
        }
        if g.kills > 0
            && let Some(i) = crate::userprog::NAMES.iter().position(|n| *n == text)
        {
            g.after_kill |= 1 << i;
        }
        if g.exited > 0 {
            g.after_exit += 1;
        }
    }
}

/// Whether a trap frame was taken from user mode; used by the architecture stubs.
pub fn running() -> bool {
    STARTED.load(Ordering::Acquire)
        && SCHED.lock().cpus[crate::smp::current_cpu()]
            .current
            .is_some()
}

fn save_fp() {
    let cpu = crate::smp::current_cpu();
    let mut g = SCHED.lock();
    if let Some(id) = g.cpus[cpu].current {
        let ptr = g.weaves[id as usize].fp.as_mut_ptr();
        crate::arch::fp_save(ptr);
    }
}

fn restore_fp() {
    let cpu = crate::smp::current_cpu();
    let mut g = SCHED.lock();
    if let Some(id) = g.cpus[cpu].current {
        let ptr = g.weaves[id as usize].fp.as_mut_ptr();
        crate::arch::fp_restore(ptr);
    }
}

fn check_kernel_sp() {
    let sp = crate::arch::kernel_sp();
    let cpu = crate::smp::current_cpu();
    let g = SCHED.lock();
    let Some(id) = g.cpus[cpu].current else {
        return;
    };
    let top = g.weaves[id as usize].kstack_top;
    let base = top.saturating_sub(KERNEL_STACK as u64);
    if sp >= base && sp < top {
        SP_OK.fetch_add(1, Ordering::Relaxed);
    } else {
        SP_BAD.store(true, Ordering::Release);
    }
}

static IDLE_TOPS: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];

fn idle_frame(cpu: usize) -> *mut u8 {
    // The idle stack is mapped like a Weave stack, with an unmapped guard page
    // under it. This runs on a trap stack, not on the idle stack.
    let top = idle_stack_top(cpu);
    let entry = idle_entry as *const () as u64;
    crate::arch::build_kernel_frame(top, entry, top)
}

/// Idle loop for application CPUs. Interrupts are enabled; timer and IPI handlers
/// enter Weaves when this CPU's queue has work.
#[cfg(target_arch = "aarch64")]
static AP_TIMER_STARTED: [AtomicBool; crate::smp::MAX_CPUS] =
    [const { AtomicBool::new(false) }; crate::smp::MAX_CPUS];

/// Starts this CPU's 1 kHz timer once an SMP test asks for AP ticks. It is called
/// from the idle loop and also from [`maybe_switch`] so an AP that takes a pending
/// reschedule IPI straight into a Weave does not skip the idle-loop check.
#[cfg(target_arch = "aarch64")]
fn ensure_ap_timer_started(cpu: usize) {
    if cpu != 0
        && crate::smp::ap_timers_enabled()
        && !AP_TIMER_STARTED[cpu].swap(true, Ordering::AcqRel)
    {
        crate::arch::start_ap_timer();
    }
}

pub fn ap_idle_loop() -> ! {
    loop {
        if STOP.load(Ordering::Acquire) {
            crate::arch::halt_forever();
        }
        #[cfg(target_arch = "aarch64")]
        ensure_ap_timer_started(crate::smp::current_cpu());
        crate::paging::ap_tlb_probe();
        crate::arch::wait_for_interrupt();
    }
}

/// Since when a Weave has had each CPU, 0 when none has, and how long Weaves had it before
/// that. Only the CPU itself writes. No lock, for the scheduler's may not be taken by who
/// holds the one of `ipc`.
static BUSY_FROM: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];
static BUSY_NS: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];
/// Whether Weaves run on every CPU, as `Sched::smp_mode` says.
static ALL_CPUS: AtomicBool = AtomicBool::new(false);

/// The most Tasks whose processor time is counted.
const TIMED_TASKS: usize = 64;
/// How long each Task has run, and whose Weave each CPU runs.
static TASK_NS: [AtomicU64; TIMED_TASKS] = [const { AtomicU64::new(0) }; TIMED_TASKS];
static BUSY_TASK: [AtomicU64; crate::smp::MAX_CPUS] =
    [const { AtomicU64::new(0) }; crate::smp::MAX_CPUS];

/// A Weave of `task` gets `cpu`, or none does.
fn count_busy(cpu: usize, runs: Option<u32>) {
    let now = crate::time::now();
    let from = BUSY_FROM[cpu].swap(
        if runs.is_some() { now.max(1) } else { 0 },
        Ordering::Relaxed,
    );
    let before = BUSY_TASK[cpu].swap(u64::from(runs.unwrap_or(0)), Ordering::Relaxed);
    if from != 0 {
        let ran = now.saturating_sub(from);
        BUSY_NS[cpu].fetch_add(ran, Ordering::Relaxed);
        if let Some(of) = TASK_NS.get(before as usize) {
            of.fetch_add(ran, Ordering::Relaxed);
        }
    }
}

/// How long `task` has run, in nanoseconds, the turns that are over.
pub fn task_time(task: usize) -> u64 {
    TASK_NS.get(task).map_or(0, |t| t.load(Ordering::Relaxed))
}

/// A new Task takes the number: it has not run.
pub fn forget_task_time(task: usize) {
    if let Some(of) = TASK_NS.get(task) {
        of.store(0, Ordering::Relaxed);
    }
}

/// How long Weaves have run, in nanoseconds over all CPUs, and how many CPUs run them.
pub fn busy() -> (u64, u64) {
    let now = crate::time::now();
    let ran = |cpu: usize| {
        let from = BUSY_FROM[cpu].load(Ordering::Relaxed);
        let since = if from == 0 {
            0
        } else {
            now.saturating_sub(from)
        };
        BUSY_NS[cpu].load(Ordering::Relaxed) + since
    };
    let cpus = if ALL_CPUS.load(Ordering::Relaxed) {
        u64::from(crate::smp::online_mask().count_ones())
    } else {
        1
    };
    ((0..crate::smp::MAX_CPUS).map(ran).sum(), cpus)
}

/// The Task a Weave belongs to, if that slot was ever started.
pub fn task_of(id: u32) -> Option<u32> {
    let g = SCHED.lock();
    g.weaves.get(id as usize).map(|w| w.task)
}

/// True when `cpu` has a Weave waiting in its own queue.
fn idle_has_local_work(cpu: usize) -> bool {
    let g = SCHED.lock();
    g.cpus[cpu].current.is_some() || !g.cpus[cpu].queue.is_empty()
}

extern "C" fn idle_entry() -> ! {
    loop {
        let cpu = crate::smp::current_cpu();
        if cpu == 0 {
            idle_hook();
            // M16 T2 tickless idle: with no ready Weave the periodic tick is
            // stopped, so the CPU sleeps until a device IRQ or IPI wakes it.
            // Mask interrupts across the decision, the timer change and the
            // halt so work queued on another CPU cannot slip between the queue
            // check and HLT/WFI. wait_for_interrupt halts and unmasks in a
            // wake-safe order on both architectures (x86 STI;HLT, AArch64 WFI
            // then DAIFClr), so a pending IPI/device IRQ is never lost.
            let _was = crate::arch::irq_save();
            let mut work = idle_has_local_work(cpu);
            if !work {
                // USB input is also asked for, in case its interrupt does not come.
                let poll = crate::devices::usb_bound().then(crate::devices::poll_usb_when_due);
                let alarm =
                    crate::ipc::next_alarm().map(|at| at.saturating_sub(crate::time::now()));
                match poll.into_iter().chain(alarm).min() {
                    // Sleep until then: one interrupt, no ticks on the way.
                    Some(left) => crate::time::arm_one_shot(left.max(1)),
                    None => crate::time::idle_stop_tick(),
                }
                // Asking the controllers may have woken a driver.
                work = idle_has_local_work(cpu);
            }
            if work {
                crate::time::ensure_tick_running();
            }
            crate::arch::wait_for_interrupt();
            continue;
        }
        crate::arch::wait_for_interrupt();
    }
}

fn idle_hook() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if crate::ipc::idle_test() && !LOGGED.swap(true, Ordering::AcqRel) {
        crate::kprintln!("idle: halted");
        crate::ipc::note_idle();
    }
    if let Some(born) = crate::ipc::take_idle_wake()
        && let Err(why) = spawn_born(&born)
    {
        crate::kprintln!("idle: spawn failed ({why})");
    }
}

pub fn spawn_born(born: &crate::ipc::Born) -> Result<u32, &'static str> {
    spawn_full(Spawn {
        name: born.name,
        entry: born.entry,
        arg0: born.arg0,
        arg1: born.arg1,
        arg2: born.arg2,
        task: born.task,
        user_sp: Some(born.sp),
        priority: Priority::Normal,
    })
}

fn run_ipc(borns: &[crate::ipc::Born]) -> Result<(), &'static str> {
    for born in borns {
        spawn_born(born)?;
    }
    run_test(TestKind::Ipc)
}

/// M19 T3: the SDK app template runs and exits 0.
pub fn test_sdk_app() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_sdk_app()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M19 T5: the WASI preview1 demo guest runs in zelqa-wasm and exits 0.
pub fn test_wasm() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_wasm()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M19 T7: the ported C programs run under pipes and exit 0.
pub fn test_ports() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_ports()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M19 T2: the POSIX C library program runs its checks and exits 0.
pub fn test_posix() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_posix_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)?;
    let flushed = crate::unix::read_file_path("/unclosed.txt")
        .map(|data| data.as_slice() == b"unflushed\n")
        .unwrap_or(false);
    if !flushed {
        return Err("dirty file handle was not flushed on task exit");
    }
    Ok(())
}

/// M6: the C program runs, writes `c-ok`, and exits with status 0.
pub fn test_c() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_c()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M6: the Rust program runs, writes `rust-ok`, and exits with status 0.
pub fn test_rust() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_rust()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M6: Hearth starts the demo service, gets a crash event, and restarts it.
pub fn test_hearth() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_hearth()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M7: the virtio-blk driver writes and reads a sector on a QEMU disk.
pub fn test_driver_block() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_driver_block()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M7: the driver exits after I/O; Hearth restarts it and I/O works again.
pub fn test_driver_restart() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_driver_restart()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M7: the virtio-net driver sends an ARP request and checks the reply.
pub fn test_driver_net() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_driver_net()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M7: the virtio-gpu driver queries the display and flushes a resource.
pub fn test_driver_gpu() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_driver_gpu()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M8: the virtio-blk driver formats and exercises ZelqaFS on the real disk.
pub fn test_fs() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_fs_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M9: the shell runs a 50-command script over the Unix filesystem syscalls.
pub fn test_unix() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_unix_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M15 T4: the read-only `/system` view serves the ZELSYS1 slot and rejects
/// every mutating call with `ERR_DENIED`.
pub fn test_system() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_system_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M14 T3/T4: signed app packages, the permission sandbox and picked files.
pub fn test_app() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_app_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M16 T8: uninstall leaves zero files behind and the system carries no
/// telemetry, ads or account services.
pub fn test_uninstall() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_uninstall_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M14 T5: `SYS_RANDOM` returns fresh bytes and rejects bad buffers.
pub fn test_rng() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_rng_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M14 T6: four spawns of the same ELF report different ELF, stack and heap
/// addresses inside the documented windows.
pub fn test_aslr() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_aslr()?;
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// M14 T7: writes to code and execution from data and stack fault per Task.
pub fn test_wx() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_wx()?;
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// M14 T8: SMEP/SMAP or PAN is active when the CPU supports it, a direct
/// kernel read of a user page faults, and `user_copy` reads and writes it.
fn check_user_protection() -> Result<(), &'static str> {
    let (exec_sup, exec_act) = crate::arch::user_exec_protection();
    let (data_sup, data_act) = crate::arch::user_data_protection();
    crate::kprintln!(
        "security: exec supported={exec_sup} active={exec_act}; data supported={data_sup} active={data_act}"
    );
    if exec_sup && !exec_act {
        return Err("user execute protection is supported but not active");
    }
    if !data_sup {
        return Err("the CPU does not support SMAP/PAN for the security test");
    }
    if !data_act {
        return Err("SMAP/PAN is supported but not active");
    }
    let pa = crate::memory::alloc_raw_frame().ok_or("no frame for the protection probe")?;
    let va = USER_BASE + 0x7_0000;
    let pattern = [0x5A, 0xA5, 0x3C, 0xC3];
    if let Err(why) = crate::paging::write_phys(pa, &pattern) {
        crate::memory::free_raw_frame(pa);
        return Err(why);
    }
    if let Err(why) = crate::paging::map_user(va, pa, PAGE_4K, Flags::USER_DATA) {
        crate::memory::free_raw_frame(pa);
        return Err(why);
    }
    let result = (|| -> Result<(), &'static str> {
        let fault = crate::arch::probe_read(va as *const u8)
            .ok_or("a direct kernel read of user memory did not fault")?;
        if fault.write || fault.exec || fault.addr != va {
            return Err("the user-memory read fault had the wrong kind or address");
        }
        let mut buf = [0u8; 4];
        if !crate::arch::user_copy(buf.as_mut_ptr(), va as *const u8, 4) {
            return Err("user_copy could not read user memory");
        }
        if buf != pattern {
            return Err("user_copy read the wrong bytes from user memory");
        }
        let written = [0x11, 0x22, 0x33, 0x44];
        if !crate::arch::user_copy(va as *mut u8, written.as_ptr(), 4) {
            return Err("user_copy could not write user memory");
        }
        let mut back = [0u8; 4];
        if !crate::arch::user_copy(back.as_mut_ptr(), va as *const u8, 4) || back != written {
            return Err("user_copy write did not reach user memory");
        }
        Ok(())
    })();
    let _ = crate::paging::unmap_user_page(0, va);
    crate::memory::free_raw_frame(pa);
    result?;
    crate::kprintln!(
        "security: direct kernel read of {va:#x} faulted; user_copy read/write succeeded"
    );
    Ok(())
}

fn fuzz_free_frames() -> Result<u64, &'static str> {
    crate::memory::with_heap(|h| h.frames().free_frames()).ok_or("the frame allocator is offline")
}

fn fuzz_heap_objects() -> Result<u64, &'static str> {
    crate::memory::stats()
        .map(|s| s.user_objects)
        .ok_or("the kernel heap is offline")
}

/// M14 T10: deterministic syscall fuzzer from four Tasks. All four Tasks must
/// finish (exit or be killed) with no bad marker; the kernel counts syscalls
/// and killed Tasks, and compares free frames and heap objects with the
/// baseline taken after the fuzzer's one-time setup.
pub fn test_syscall_fuzz() -> Result<(), &'static str> {
    init()?;
    crate::ipc::prepare_initrd()?;
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    let frames_start = fuzz_free_frames()?;
    let heap_start = fuzz_heap_objects()?;
    let borns = crate::ipc::setup_sysfuzz()?;
    for born in &borns {
        spawn_born(born)?;
    }
    let result = run_test(TestKind::M6);
    let (calls, killed) = crate::ipc::sysfuzz_stats();
    let frames_end = fuzz_free_frames()?;
    let heap_end = fuzz_heap_objects()?;
    crate::kprintln!(
        "sysfuzz: calls={calls} killed={killed} free_frames={frames_end} (start {frames_start}) heap_objects={heap_end} (start {heap_start})"
    );
    result?;
    if frames_end != frames_start {
        return Err("the syscall fuzzer leaked physical frames");
    }
    if heap_end != heap_start {
        return Err("the syscall fuzzer leaked kernel heap objects");
    }
    crate::kprintln!("sysfuzz: no panic and no memory leak after {calls} calls");
    Ok(())
}

/// M14 T8/T9: kernel user-access protection and escape attempts.
pub fn test_security() -> Result<(), &'static str> {
    init()?;
    check_user_protection()?;
    let borns = crate::ipc::setup_security()?;
    for born in &borns {
        spawn_born(born)?;
    }
    let result = run_test(TestKind::M6);
    if result.is_ok() {
        crate::kprintln!("security: escape attempts rejected; victim and handle Tasks exited");
    }
    result
}

/// M13: the virtio-net driver forwards frames to the kernel stack, which gets
/// a DHCPv4 lease and reports it through `SYS_NET_INFO`.
pub fn test_net_dhcp() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_net_dhcp()?;
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// M13: DNS queries over the kernel stack reach the host test server.
pub fn test_net_dns() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_net_dns()?;
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// M13: HTTP/1.1 requests over the kernel stack reach the host test server.
pub fn test_net_http() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_net_http()?;
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// M13: TLS 1.3 handshake and HTTPS exchange against the host test server.
pub fn test_net_tls() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_net_tls()?;
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// M13: TCP bulk download and upload stress against the host test server.
pub fn test_net_stress() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_net_stress()?;
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// M7: the virtio-input driver receives a key event and relative mouse movement.
pub fn test_driver_input() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_driver_input()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M17 T3: the xHCI driver resets the controller, runs ring commands and resets a port.
pub fn test_xhci() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_xhci()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M17 T4: the xHCI driver receives HID keyboard and mouse reports from QMP.
pub fn test_xhci_hid() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_xhci_hid()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M17 T5: the xHCI driver writes and reads a sector on a USB mass storage device.
pub fn test_xhci_storage() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_xhci_storage()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M17 T6: the NVMe driver identifies the controller and writes and reads a sector.
pub fn test_nvme() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_nvme()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M17 T7: the AHCI driver sets up a port and writes and reads a sector.
pub fn test_ahci() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_ahci()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M17 T8: the e1000e driver exchanges ARP and ICMP with the host network.
pub fn test_e1000e() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_e1000e()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M17 T9: the HD Audio driver programs a tone and completes stream periods.
pub fn test_hda() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_hda()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M18 T5/T6: the audio service mixes a WAV and two tones through the HD Audio
/// driver while QEMU records the output to a WAV file.
pub fn test_audio() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_audio()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M15 T5: the installer formats an A/B disk and writes an update.
pub fn test_install() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_install_test()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// M15 T6/T7: one-boot updater stages (fresh install, healthy update, broken
/// update) and two-boot stages with Hearth boot selection.
pub fn test_update_stage(phase: &str) -> Result<(), &'static str> {
    init()?;
    let born = match phase {
        "update-install" => crate::ipc::setup_update_install()?,
        "update-apply" => crate::ipc::setup_update_apply()?,
        "update-break" => crate::ipc::setup_update_break()?,
        "recovery-prepare" => crate::ipc::setup_recovery_prepare()?,
        "recovery-flag-prepare" => crate::ipc::setup_recovery_flag_prepare()?,
        _ => return Err("unknown updater stage"),
    };
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

pub fn test_update_probe(phase: &str) -> Result<(), &'static str> {
    init()?;
    let borns = match phase {
        "update-confirm" => crate::ipc::setup_update_confirm()?,
        "update-boot" => crate::ipc::setup_update_boot()?,
        "recovery-test" => crate::ipc::setup_recovery_test()?,
        "install-boot" => crate::ipc::setup_install_boot()?,
        "ab-boot" => crate::ipc::setup_ab_boot()?,
        "recovery-flag-test" => crate::ipc::setup_recovery_flag_test()?,
        _ => return Err("unknown update probe stage"),
    };
    for born in &borns {
        spawn_born(born)?;
    }
    run_test(TestKind::M6)
}

/// Normal boot: start Hearth and let the system run without a test harness.
pub fn run_hearth() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_hearth_plain()?;
    spawn_born(&born)?;
    {
        let mut g = SCHED.lock();
        g.test = None;
        g.start_tick = crate::time::tick_count();
        OUTCOME.store(OUT_RUNNING, Ordering::Release);
        STOP.store(false, Ordering::Release);
    }
    let first = {
        let g = SCHED.lock();
        g.cpus[0]
            .queue
            .iter()
            .next()
            .or_else(|| g.cpus.iter().find_map(|c| c.queue.iter().next()))
    };
    let Some(first) = first else {
        return Err("no Weave to run");
    };
    enter_first(first);
    Err("Hearth returned to the boot context")
}

/// Loads a real ELF and runs it. The program must write `elf-ok`.
pub fn test_elf() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_elf()?;
    run_ipc(&[born])
}

/// Two Tasks write a private marker at the same virtual address.
pub fn test_tasks() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_as()?;
    run_ipc(&borns)
}

/// Ping-pong over a Gate. The receiver finds the Gate through the Registry.
pub fn test_ipc() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_ipc()?;
    run_ipc(&borns)
}

/// A kernel store to the idle stack's guard page is classified at fault time.
pub fn test_kguard() -> Result<(), &'static str> {
    init()?;
    let guard = paging::kernel_stack_guard_va(MAX_WEAVES);
    if !paging::is_kernel_stack_guard(guard) {
        return Err("the idle stack guard was not classified");
    }
    // SAFETY: the page under the idle stack is unmapped. The fault handler
    // recognises it and ends the test. Returning means the store succeeded.
    unsafe { (guard as *mut u8).write_volatile(0xA5) };
    Err("a store to the kernel stack guard returned")
}

/// A handle without Send is refused.
pub fn test_rights() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_rights()?;
    run_ipc(&[born])
}

/// A receive or call aimed at the program text or read-only data returns a fault.
pub fn test_copy() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_copy()?;
    run_ipc(&borns)
}

/// A failed receive or a busy send does not drop the transferred capability.
pub fn test_keep() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_keep()?;
    run_ipc(&borns)
}

/// A second call cannot drop an untaken reply, and a killed caller frees the gate.
pub fn test_call() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_call()?;
    run_ipc(&borns)
}

/// A caller that exits after a failed reply copy must not leave the gate busy.
pub fn test_drop() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_drop()?;
    run_ipc(&borns)
}

/// Closing the last handle frees the object, so the fixed tables do not fill up.
pub fn test_life() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_life()?;
    run_ipc(&[born])
}

/// One hundred call/reply round trips, timed by the kernel.
pub fn test_ipc_bench() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_bench()?;
    run_ipc(&borns)
}

/// Shared memory is visible to a second Task. A handle without Map is refused.
pub fn test_mem() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_mem()?;
    run_ipc(&borns)
}

/// The display service comes back after it has exited.
pub fn test_display_restart() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_display_restart()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

pub fn test_reader() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_reader()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

pub fn test_wifi_page() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_wifi_page()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// The display service measures how busy the machine is, at rest and at work.
pub fn test_usage() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_usage()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// The screen is a capability that one Task at a time can map.
pub fn test_display() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_display()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// A large program, a large shared surface and thirteen Tasks at once.
pub fn test_room() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_room()?;
    spawn_born(&born)?;
    run_test(TestKind::M6)
}

/// A shared mapping keeps its pages alive after the handle is closed or the
/// creator exits, and nothing leaks once both Tasks are gone.
pub fn test_mem_life() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_mem_life()?;
    run_ipc(&borns)
}

/// A handle moves from one Task to another and is not usable by the sender afterwards.
pub fn test_xfer() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_xfer()?;
    run_ipc(&borns)
}

/// FP/SIMD state survives a switch to a Weave that uses different values.
pub fn test_fp() -> Result<(), &'static str> {
    init()?;
    let borns = crate::ipc::setup_fp()?;
    run_ipc(&borns)
}

/// A store to the unmapped page under the user stack kills that Weave only.
pub fn test_guard() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_guard()?;
    run_ipc(&[born])
}

/// A blocked Weave lets the idle Weave run, which wakes it.
pub fn test_idle() -> Result<(), &'static str> {
    init()?;
    let born = crate::ipc::setup_idle()?;
    run_ipc(&[born])
}

/// NMI uses its own stack on x86-64. FIQ and SError have their own vector entries on AArch64.
pub fn test_vectors() -> Result<(), &'static str> {
    #[cfg(target_arch = "x86_64")]
    {
        crate::arch::prove_nmi_stack()?;
    }
    #[cfg(target_arch = "aarch64")]
    {
        crate::arch::vectors_are_distinct()?;
    }
    crate::kprintln!("exceptions: nmi, fiq and serror are distinct");
    Ok(())
}

/// Makes a blocked Weave ready. Called with the scheduler lock free.
/// Notes that `weave` registered an IPC wait and is about to block.
pub fn mark_blocking(weave: u32) {
    if let Some(flag) = BLOCKING.get(weave as usize) {
        flag.store(true, Ordering::Release);
    }
}

pub fn wake(id: u32) {
    let target;
    {
        let mut g = SCHED.lock();
        let cpu = g.weaves.get(id as usize).map(|w| w.cpu).unwrap_or(0);
        let still_current = g.cpus.iter().any(|cs| cs.current == Some(id));
        let floor = g.floor_on(cpu);
        let blocking = BLOCKING
            .get(id as usize)
            .is_some_and(|f| f.load(Ordering::Acquire));
        let w = &mut g.weaves[id as usize];
        if w.state == State::Running {
            // Only a syscall that has registered an IPC wait can still be
            // woken before it switches out. A stale wake for user code is ignored.
            if still_current && blocking {
                w.wake_pending = true;
            }
            return;
        }
        if w.state != State::Blocked {
            return;
        }
        if still_current {
            // The waiter has registered but not switched out yet. Let its syscall
            // path see the wake when it reaches `Switch::Block`.
            w.wake_pending = true;
            return;
        }
        w.state = State::Ready;
        // A blocked Weave resumes at the pass it had, but never behind the
        // minimum: waking it does not hand it a burst of credit (D76).
        let pass = zelqa_sched::rejoin(w.vpass, floor);
        w.vpass = pass;
        let prio = w.priority;
        let _ = g.cpus[cpu].queue.enqueue(id, prio, pass);
        target = cpu;
    }
    if target != crate::smp::current_cpu() && crate::smp::is_online(target) {
        crate::smp::send_ipi(target, crate::smp::IPI_VECTOR);
    }
}
