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
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use tindr_paging::{Flags, PAGE_4K};
use tindr_sched::{CpuQueues, MAX_CPUS, MAX_WEAVES, QUANTUM_TICKS, classify, proves_preemption};

const KERNEL_STACK: usize = 16 * 1024;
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
const FUTEX_WAIT_OFF: usize = 0x340;
const FUTEX_MIS_OFF: usize = 0x500;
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
    /// Yields this Weave has completed. The stress test requires every one to move.
    progress: u32,
    /// A wake arrived before the blocking syscall had parked this Weave.
    wake_pending: bool,
}

struct Sched {
    weaves: [Weave; MAX_WEAVES],
    cpus: CpuQueues,
    current: [Option<u32>; MAX_CPUS],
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
    wrote_this_slice: bool,
    user_ready: bool,
    /// `time::now()` when the running Weave got the CPU.
    slice_start: u64,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestKind {
    Weaves,
    WeaveCrash,
    Syscalls,
    /// An M4 test whose pass condition lives in [`crate::ipc`].
    Ipc,
    /// A low-priority Weave must run while a high-priority one is still queued.
    Fair,
    /// Four yielding Weaves across every online CPU.
    Stress,
    /// Futex mismatch, faults, and waking one of two waiters.
    Futex,
}

/// Every looping Weave, as a bit set.
const ALL_LOOPERS: u32 = (1 << crate::userprog::NAMES.len()) - 1;

static NEED_RESCHED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static SLICE: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(0) }; MAX_CPUS];
static FINISHING: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// The test outcome, written before jumping back to the boot context.
static OUTCOME: AtomicU64 = AtomicU64::new(0);
const OUT_RUNNING: u64 = 0;
const OUT_PASS: u64 = 1;
const OUT_FAIL: u64 = 2;

static SCHED: IrqSpinLock<Sched> = IrqSpinLock::new(Sched::empty());

/// Tops of the mapped kernel stacks (guard page underneath). Filled by [`init`].
static KTOPS: [AtomicU64; MAX_WEAVES] = [const { AtomicU64::new(0) }; MAX_WEAVES];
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
            progress: 0,
            wake_pending: false,
        };
        Sched {
            weaves: [W; MAX_WEAVES],
            cpus: CpuQueues::new(),
            current: [None; MAX_CPUS],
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
            wrote_this_slice: false,
            user_ready: false,
            slice_start: 0,
            slices: [0; SLICE_CAP],
            slices_len: 0,
            exited: 0,
            unknown_calls: 0,
            probe_ok: false,
            probe_bad: false,
            after_exit: 0,
        }
    }

    fn alloc(&mut self, name: &'static str) -> Result<u32, &'static str> {
        let id = self
            .weaves
            .iter()
            .position(|w| w.state == State::Free)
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
            progress: 0,
            wake_pending: false,
        };
        Ok(id)
    }
}

/// Called from the 1 kHz tick; only atomics, never a lock or a draw.
fn cpu() -> usize {
    crate::smp::cpu_index().min(MAX_CPUS - 1)
}

fn current_id(g: &Sched) -> Option<u32> {
    g.current[cpu()]
}

static FAIR_OVERLAP: AtomicBool = AtomicBool::new(false);

pub fn spread_online(n: usize) {
    SCHED.lock().cpus.set_online(n);
}

pub fn on_tick() {
    if !STARTED.load(Ordering::Acquire) {
        return;
    }
    let cpu = cpu();
    let n = SLICE[cpu].fetch_add(1, Ordering::Relaxed) + 1;
    if n >= QUANTUM_TICKS {
        NEED_RESCHED[cpu].store(true, Ordering::Release);
    }
}

fn reset_slice() {
    let cpu = cpu();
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
    for (cpu, slot) in IDLE_TOPS.iter().enumerate() {
        let top = paging::map_kernel_stack(MAX_WEAVES + cpu)?;
        slot.store(top, Ordering::Release);
    }
    crate::kprintln!("stacks: guard page under each kernel stack");
    let n = crate::smp::start();
    crate::kprintln!("smp: {n} cpus online");
    crate::arch::init_user_mode()?;
    map_user_region()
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
            FUTEX_MIS_OFF - FUTEX_WAIT_OFF,
            crate::userprog::futex_wait_code(),
        ),
        (
            FUTEX_MIS_OFF,
            PAGE_4K as usize - FUTEX_MIS_OFF,
            crate::userprog::futex_mis_code(),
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
    let futex_pa = crate::memory::alloc_raw_frame().ok_or("no frame for the futex word")?;
    paging::write_phys(futex_pa, &[0, 0, 0, 0])?;
    paging::map_user(
        crate::userprog::FUTEX_VA,
        futex_pa,
        PAGE_4K,
        Flags::USER_DATA,
    )?;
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
    spawn_full(name, entry, arg0, arg1, 0, 0, None)
}

fn spawn_full(
    name: &'static str,
    entry: u64,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    task: u32,
    user_sp: Option<u64>,
) -> Result<u32, &'static str> {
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
    let frame =
        crate::arch::build_user_frame(w.kstack_top, w.entry, w.user_sp, w.arg0, w.arg1, w.arg2);
    w.frame = frame as u64;
    let prio = PLACE_PRIO.swap(0xFF, Ordering::AcqRel);
    let pin = PLACE_PIN.swap(0xFF, Ordering::AcqRel);
    if prio != 0xFF {
        g.cpus.set_priority(id, prio);
    }
    if pin != 0xFF {
        g.cpus.pin(id, pin);
    }
    let _ = g.cpus.enqueue(id);
    let home = g.cpus.home(id) as usize;
    drop(g);
    if home != cpu() {
        crate::smp::poke(home);
    }
    Ok(id)
}

static PLACE_PRIO: AtomicU8 = AtomicU8::new(0xFF);
static PLACE_PIN: AtomicU8 = AtomicU8::new(0xFF);

/// The next [`spawn`] uses this priority and, when `cpu` is set, stays there.
pub fn place_next(priority: u8, cpu: Option<u8>) {
    PLACE_PRIO.store(priority, Ordering::Release);
    PLACE_PIN.store(cpu.unwrap_or(0xFF), Ordering::Release);
}

fn spawn_loop(name: &'static str) -> Result<u32, &'static str> {
    let (ptr, len) = string_va(name)?;
    spawn(name, TEXT_VA, ptr, len)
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

/// Runs four looping Weaves until the serial trace proves preemption.
pub fn test_weaves() -> Result<(), &'static str> {
    init()?;
    for name in crate::userprog::NAMES {
        spawn_loop(name)?;
    }
    run_test(TestKind::Weaves)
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

/// A high-priority yielder and a low-priority loop, both pinned to CPU 1.
/// The low one must be scheduled on that secondary CPU while the high one is
/// still queued there.
pub fn test_fair() -> Result<(), &'static str> {
    init()?;
    if crate::smp::online() < 2 {
        return Err("fair needs a second CPU");
    }
    spread_online(crate::smp::online());
    place_next(tindr_sched::PRIORITY_HIGH, Some(1));
    spawn_yielder()?;
    place_next(tindr_sched::PRIORITY_LOW, Some(1));
    spawn_loop(crate::userprog::NAMES[0])?;
    run_test(TestKind::Fair)
}

/// Four yielding Weaves on four CPUs, 200 yields each.
pub fn test_stress() -> Result<(), &'static str> {
    init()?;
    let n = crate::smp::online();
    if n < tindr_sched::MAX_CPUS {
        return Err("smp-stress needs four CPUs online");
    }
    spread_online(n);
    for _ in 0..4 {
        spawn_yielder()?;
    }
    run_test(TestKind::Stress)
}

/// Kernel checks for the futex faults and the mismatch, then two user waiters
/// of which only one is woken.
pub fn test_futex() -> Result<(), &'static str> {
    init()?;
    crate::futex::precheck()?;
    spawn(
        crate::userprog::FUTEX_MIS_NAME,
        TEXT_VA + FUTEX_MIS_OFF as u64,
        0,
        0,
    )?;
    for _ in 0..2 {
        spawn(
            crate::userprog::FUTEX_WAIT_NAME,
            TEXT_VA + FUTEX_WAIT_OFF as u64,
            0,
            0,
        )?;
    }
    run_test(TestKind::Futex)
}

fn run_test(kind: TestKind) -> Result<(), &'static str> {
    {
        let mut g = SCHED.lock();
        g.test = Some(kind);
        g.start_tick = crate::time::tick_count();
        OUTCOME.store(OUT_RUNNING, Ordering::Release);
    }
    let first = {
        let g = SCHED.lock();
        g.cpus.first()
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
        && kind != TestKind::Fair
        && kind != TestKind::Stress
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
        Some(TestKind::Ipc) => "the task test did not reach its pass condition",
        Some(TestKind::Fair) => "the low-priority Weave did not run while the high one was queued",
        Some(TestKind::Stress) => "a Weave made no progress, or not every CPU ran one",
        Some(TestKind::Futex) => crate::futex::fail_reason(),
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

fn enter_first(id: u32) {
    // Masked until the first Weave's exception return unmasks them: no tick may see
    // the scheduler half started, or land between restoring the return state and
    // the return itself.
    let irq = crate::arch::irq_save();
    let (frame, top, user_sp, task) = {
        let mut g = SCHED.lock();
        let _ = g.cpus.remove(id);
        g.current[0] = Some(id);
        CPU_RAN.fetch_or(1, Ordering::Release);
        g.weaves[id as usize].state = State::Running;
        g.slice_start = crate::time::now();
        g.wrote_this_slice = false;
        let w = &g.weaves[id as usize];
        (w.frame, w.kstack_top, w.user_sp, w.task)
    };
    reset_slice();
    crate::arch::set_kernel_stack(top);
    crate::arch::set_user_sp(user_sp);
    crate::ipc::activate_task(task);
    restore_fp();
    STARTED.store(true, Ordering::Release);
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
    // The boot context was saved on CPU 0. Another CPU just stops.
    if cpu() != 0 {
        loop {
            crate::arch::wait_for_interrupt();
        }
    }
    if FINISHING.swap(true, Ordering::AcqRel) {
        loop {
            crate::arch::wait_for_interrupt();
        }
    }
    OUTCOME.store(if pass { OUT_PASS } else { OUT_FAIL }, Ordering::Release);
    STARTED.store(false, Ordering::Release);
    // SAFETY: we only finish after capture_boot_and_enter has saved the context.
    unsafe { crate::arch::resume_boot(core::ptr::addr_of_mut!(BOOT_SAVE)) }
}

/// After an IRQ or syscall: maybe rotate, maybe stop the test, return the next frame.
pub fn maybe_switch(frame: *mut u8, from_user: bool, reason: Switch) -> *mut u8 {
    if !STARTED.load(Ordering::Acquire) {
        return frame;
    }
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
    if let Some(pass) = test_done() {
        finish(pass);
    }
    let should = {
        let g = SCHED.lock();
        match reason {
            Switch::Preempt | Switch::None => {
                // A timer IRQ from user mode is Preempt. From the idle Weave it is
                // None, and that is when a Weave spawned by idle has to be entered.
                let quantum = reason == Switch::Preempt
                    && from_user
                    && NEED_RESCHED[cpu()].load(Ordering::Acquire);
                let idle_ready = g.current[cpu()].is_none() && g.cpus.ready_on(cpu()) > 0;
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
    let mut g = SCHED.lock();
    if let Some(id) = current_id(&g) {
        g.weaves[id as usize].frame = frame as u64;
        g.weaves[id as usize].user_sp = crate::arch::read_user_sp(frame);
    }
}

fn arm_current_stack() {
    let g = SCHED.lock();
    if let Some(id) = current_id(&g) {
        crate::arch::set_kernel_stack(g.weaves[id as usize].kstack_top);
        crate::arch::set_user_sp(g.weaves[id as usize].user_sp);
    }
}

fn next_frame(cur_frame: *mut u8, reason: Switch) -> *mut u8 {
    let (frame, top, user_sp, task, next) = {
        let mut g = SCHED.lock();
        if let Some(cur) = current_id(&g) {
            if reason == Switch::Preempt && g.slices_len < SLICE_CAP {
                let n = g.slices_len;
                g.slices[n] = crate::time::now().saturating_sub(g.slice_start);
                g.slices_len = n + 1;
            }
            if reason == Switch::Exit {
                g.exited += 1;
            }
            if reason == Switch::Yield {
                g.yields += 1;
                g.weaves[cur as usize].progress = g.weaves[cur as usize].progress.saturating_add(1);
            }
            match reason {
                Switch::Exit | Switch::Kill => {
                    g.weaves[cur as usize].state = State::Dead;
                    let _ = g.cpus.remove(cur);
                }
                Switch::Block => {
                    g.weaves[cur as usize].frame = cur_frame as u64;
                    if g.weaves[cur as usize].wake_pending {
                        // The wake landed while this syscall was still on this
                        // CPU. Keep the Weave here so another CPU cannot resume
                        // a frame whose stack we have not left.
                        g.weaves[cur as usize].wake_pending = false;
                        g.weaves[cur as usize].state = State::Running;
                        g.current[cpu()] = Some(cur);
                        drop(g);
                        return cur_frame;
                    }
                    g.weaves[cur as usize].state = State::Blocked;
                    let _ = g.cpus.remove(cur);
                }
                Switch::Preempt | Switch::Yield => {
                    g.weaves[cur as usize].state = State::Ready;
                    let _ = g.cpus.enqueue(cur);
                    g.weaves[cur as usize].frame = cur_frame as u64;
                }
                Switch::None => {}
            }
        }
        let me = cpu();
        let Some(next) = g.cpus.pop(me) else {
            let blocked = g.weaves.iter().any(|w| w.state == State::Blocked);
            let any = g.cpus.any_ready();
            g.current[me] = None;
            drop(g);
            // A test can pass while one Weave is still blocked (a send that is
            // waiting on a full gate). Ending here is what makes that observable.
            if let Some(pass) = test_done() {
                finish(pass);
            }
            // Another CPU still has work, or someone is blocked: idle here.
            if any || blocked {
                return idle_frame();
            }
            finish(false);
        };
        if !g.weaves[next as usize].name.is_empty()
            && g.cpus.priority(next) == tindr_sched::PRIORITY_LOW
            && g.cpus.has_priority(me, tindr_sched::PRIORITY_HIGH)
        {
            FAIR_OVERLAP.store(true, Ordering::Release);
        }
        CPU_RAN.fetch_or(1 << me, Ordering::Release);
        g.current[me] = Some(next);
        g.weaves[next as usize].state = State::Running;
        g.slice_start = crate::time::now();
        g.wrote_this_slice = false;
        if g.weaves[next as usize].name != crate::userprog::YIELD_NAME {
            g.other_ran = true;
        }
        let w = &g.weaves[next as usize];
        (w.frame as *mut u8, w.kstack_top, w.user_sp, w.task, next)
    };
    reset_slice();
    crate::arch::set_kernel_stack(top);
    crate::arch::set_user_sp(user_sp);
    crate::ipc::activate_task(task);
    crate::ipc::complete(next, task, frame);
    frame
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
        TestKind::Fair => {
            if FAIR_OVERLAP.load(Ordering::Acquire) && g.trace_len > 0 {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                Some(false)
            } else {
                None
            }
        }
        TestKind::Stress => {
            let yielders: usize = g
                .weaves
                .iter()
                .filter(|w| w.name == crate::userprog::YIELD_NAME)
                .count();
            let each = g
                .weaves
                .iter()
                .filter(|w| w.name == crate::userprog::YIELD_NAME)
                .all(|w| w.progress >= 200);
            let ran = CPU_RAN.load(Ordering::Acquire).count_ones();
            if yielders == 4
                && each
                && ran >= tindr_sched::MAX_CPUS as u32
                && crate::smp::online() >= tindr_sched::MAX_CPUS
            {
                return Some(true);
            }
            if elapsed >= TEST_TICKS * 5 {
                crate::kprintln!(
                    "stress: mask {ran:#x} online {} yielders {yielders}",
                    crate::smp::online()
                );
                for (i, w) in g.weaves.iter().enumerate() {
                    if w.name == crate::userprog::YIELD_NAME {
                        crate::kprintln!(
                            "stress: weave {i} progress {} home {}",
                            w.progress,
                            g.cpus.home(i as u32)
                        );
                    }
                }
                Some(false)
            } else {
                None
            }
        }
        TestKind::Futex => {
            if crate::futex::failed() {
                return Some(false);
            }
            let blocked = g
                .weaves
                .iter()
                .filter(|w| w.state == State::Blocked)
                .count();
            if crate::futex::passed(blocked) {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                Some(false)
            } else {
                None
            }
        }
    }
}

/// A user-mode exception: kill the current Weave, log it, and run the next one.
pub fn kill_current(frame: *mut u8, why: &'static str) -> *mut u8 {
    let name = {
        let g = SCHED.lock();
        current_id(&g)
            .map(|id| g.weaves[id as usize].name)
            .unwrap_or("?")
    };
    crate::kprintln!("weave: {name} killed ({why})");
    {
        let mut g = SCHED.lock();
        g.kills += 1;
        match why {
            "page fault" => g.killed_page_fault = true,
            "undefined instruction" => g.killed_undefined = true,
            _ => {}
        }
        // Survivors must show up again after every kill.
        g.after_kill = 0;
        if let Some(id) = current_id(&g) {
            drop(g);
            crate::ipc::on_kill(id);
        }
    }
    maybe_switch(frame, true, Switch::Kill)
}

/// Handles a syscall from the architecture stub. Returns the frame to resume.
pub fn handle_syscall(frame: *mut u8) -> *mut u8 {
    let (num, a0, a1, a2) = crate::arch::syscall_args(frame);
    match classify(num) {
        Some(tindr_sched::Syscall::Write) => {
            let rc = sys_write(a0, a1);
            crate::arch::set_syscall_result(frame, rc);
            maybe_switch(frame, true, Switch::Preempt)
        }
        Some(tindr_sched::Syscall::Yield) => {
            crate::arch::set_syscall_result(frame, 0);
            maybe_switch(frame, true, Switch::Yield)
        }
        Some(tindr_sched::Syscall::Exit) => {
            // A call whose reply could not be copied is no longer a queued wait,
            // but it still owns the gate. Exit has to cancel it (D75).
            let id = {
                let g = SCHED.lock();
                current_id(&g)
            };
            if let Some(id) = id {
                crate::ipc::on_kill(id);
            }
            crate::arch::set_syscall_result(frame, 0);
            maybe_switch(frame, true, Switch::Exit)
        }
        Some(_) => {
            let (id, task) = {
                let g = SCHED.lock();
                let id = current_id(&g).unwrap_or(0);
                let task = g.weaves[id as usize].task;
                (id, task)
            };
            let a3 = crate::arch::syscall_arg3(frame);
            match crate::ipc::syscall(id, task, num, a0, a1, a2, a3, frame) {
                crate::ipc::Outcome::Done(rc) => {
                    crate::arch::set_syscall_result(frame, rc);
                    maybe_switch(frame, true, Switch::Preempt)
                }
                crate::ipc::Outcome::Block => maybe_switch(frame, true, Switch::Block),
            }
        }
        None => {
            crate::arch::set_syscall_result(frame, tindr_sched::ERR_UNKNOWN);
            SCHED.lock().unknown_calls += 1;
            maybe_switch(frame, true, Switch::None)
        }
    }
}

fn sys_write(ptr: u64, len: u64) -> u64 {
    if len == 0 {
        return 0;
    }
    if len > 256 || !paging::user_range_ok(ptr, len) {
        SCHED.lock().bad_writes += 1;
        return tindr_sched::ERR_FAULT;
    }
    let mut buf = [0u8; 256];
    let n = len as usize;
    // SAFETY: `user_range_ok` proved this is a mapped user range; IRQs are masked.
    unsafe {
        core::ptr::copy_nonoverlapping(ptr as *const u8, buf.as_mut_ptr(), n);
    }
    let text = core::str::from_utf8(&buf[..n]).unwrap_or("?");
    crate::kprintln!("{text}");
    record_write(text);
    n as u64
}

fn record_write(text: &str) {
    let mut g = SCHED.lock();
    let Some(id) = current_id(&g) else { return };
    if crate::futex::note_write(g.weaves[id as usize].name, text) {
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
    if !g.wrote_this_slice {
        g.wrote_this_slice = true;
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
    STARTED.load(Ordering::Acquire) && current_id(&SCHED.lock()).is_some()
}

fn save_fp() {
    let mut g = SCHED.lock();
    if let Some(id) = current_id(&g) {
        let ptr = g.weaves[id as usize].fp.as_mut_ptr();
        crate::arch::fp_save(ptr);
    }
}

fn restore_fp() {
    let mut g = SCHED.lock();
    if let Some(id) = current_id(&g) {
        let ptr = g.weaves[id as usize].fp.as_mut_ptr();
        crate::arch::fp_restore(ptr);
    }
}

fn check_kernel_sp() {
    let sp = crate::arch::kernel_sp();
    let g = SCHED.lock();
    let Some(id) = current_id(&g) else { return };
    let top = g.weaves[id as usize].kstack_top;
    let base = top.saturating_sub(KERNEL_STACK as u64);
    if sp >= base && sp < top {
        SP_OK.fetch_add(1, Ordering::Relaxed);
    } else {
        SP_BAD.store(true, Ordering::Release);
    }
}

static IDLE_TOPS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static CPU_RAN: AtomicU32 = AtomicU32::new(0);

fn idle_frame() -> *mut u8 {
    // The idle stack is mapped like a Weave stack, with an unmapped guard page
    // under it. This runs on a trap stack, not on the idle stack.
    let top = IDLE_TOPS[cpu()].load(Ordering::Acquire);
    let entry = idle_entry as *const () as u64;
    crate::arch::build_kernel_frame(top, entry, top)
}

/// The Task a Weave belongs to, if that slot was ever started.
pub fn task_of(id: u32) -> Option<u32> {
    let g = SCHED.lock();
    g.weaves.get(id as usize).map(|w| w.task)
}

extern "C" fn idle_entry() -> ! {
    loop {
        idle_hook();
        crate::arch::wait_for_interrupt();
    }
}

fn idle_hook() {
    static LOGGED: AtomicBool = AtomicBool::new(false);
    crate::futex::idle_kick();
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

fn spawn_born(born: &crate::ipc::Born) -> Result<u32, &'static str> {
    spawn_full(
        born.name,
        born.entry,
        born.arg0,
        born.arg1,
        born.arg2,
        born.task,
        Some(born.sp),
    )
}

fn run_ipc(borns: &[crate::ipc::Born]) -> Result<(), &'static str> {
    for born in borns {
        spawn_born(born)?;
    }
    run_test(TestKind::Ipc)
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
pub fn wake(id: u32) {
    let mut g = SCHED.lock();
    if (id as usize) >= MAX_WEAVES {
        return;
    }
    let w = &mut g.weaves[id as usize];
    if w.state == State::Blocked {
        w.state = State::Ready;
        w.wake_pending = false;
        let _ = g.cpus.enqueue(id);
    } else if w.state == State::Running {
        w.wake_pending = true;
    }
}
