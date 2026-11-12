// SPDX-License-Identifier: Apache-2.0
//! Weave control blocks, the user-mode address region, syscalls, and the
//! preemptive round-robin scheduler (M3 T6–T11).
//!
//! A Weave has a name, a kernel stack in the higher half, a user stack in the
//! low half, and a saved trap frame. Only the boot CPU runs Weaves in M3.
//! The timer IRQ is lock-free except for a short critical section in
//! [`maybe_switch`]; it never draws the screen.

use crate::paging::{self, USER_BASE};
use crate::sync::SpinLock;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use tindr_paging::{Flags, PAGE_4K};
use tindr_sched::{MAX_WEAVES, QUANTUM_TICKS, RunQueue, SYS_WRITE, classify, proves_preemption};

const KERNEL_STACK: usize = 16 * 1024;
const USER_STACK: u64 = 8 * 1024;
const TEXT_VA: u64 = USER_BASE;
const STRING_VA: u64 = USER_BASE + PAGE_4K;
const STACKS_VA: u64 = USER_BASE + 2 * PAGE_4K;
const TRACE_CAP: usize = 512;
const TEST_TICKS: u64 = 2_000; // 2 s at 1 kHz

#[repr(C, align(16))]
struct KernelStack([u8; KERNEL_STACK]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Free,
    Ready,
    Running,
    Dead,
}

struct Weave {
    name: &'static str,
    state: State,
    /// Top (high address) of the kernel stack, 16-byte aligned.
    kstack_top: u64,
    /// Pointer to the saved trap frame on the kernel stack, or 0 before first run.
    frame: u64,
    user_sp: u64,
    entry: u64,
    arg0: u64,
    arg1: u64,
}

struct Sched {
    weaves: [Weave; MAX_WEAVES],
    queue: RunQueue,
    current: Option<u32>,
    test: Option<TestKind>,
    start_tick: u64,
    trace: [u32; TRACE_CAP],
    trace_len: usize,
    killed: Option<&'static str>,
    /// Writes from surviving Weaves after a crash was logged.
    after_kill: usize,
    user_ready: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestKind {
    Weaves,
    WeaveCrash,
}

static NEED_RESCHED: AtomicBool = AtomicBool::new(false);
static SLICE: AtomicU32 = AtomicU32::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);
/// The test outcome, written before jumping back to the boot context.
static OUTCOME: AtomicU64 = AtomicU64::new(0);
const OUT_RUNNING: u64 = 0;
const OUT_PASS: u64 = 1;
const OUT_FAIL: u64 = 2;

static SCHED: SpinLock<Sched> = SpinLock::new(Sched::empty());

static mut KSTACKS: [KernelStack; MAX_WEAVES] =
    [const { KernelStack([0; KERNEL_STACK]) }; MAX_WEAVES];

impl Sched {
    const fn empty() -> Self {
        const W: Weave = Weave {
            name: "",
            state: State::Free,
            kstack_top: 0,
            frame: 0,
            user_sp: 0,
            entry: 0,
            arg0: 0,
            arg1: 0,
        };
        Sched {
            weaves: [W; MAX_WEAVES],
            queue: RunQueue::new(),
            current: None,
            test: None,
            start_tick: 0,
            trace: [0; TRACE_CAP],
            trace_len: 0,
            killed: None,
            after_kill: 0,
            user_ready: false,
        }
    }

    fn alloc(&mut self, name: &'static str) -> Result<u32, &'static str> {
        let id = self
            .weaves
            .iter()
            .position(|w| w.state == State::Free)
            .ok_or("no free Weave slot")? as u32;
        // SAFETY: each slot is used only for the Weave we are allocating on the boot CPU.
        let kstack = unsafe { &mut KSTACKS[id as usize] };
        let top = kstack.0.as_mut_ptr() as u64 + kstack.0.len() as u64;
        let top = top & !0xF;
        self.weaves[id as usize] = Weave {
            name,
            state: State::Ready,
            kstack_top: top,
            frame: 0,
            user_sp: 0,
            entry: 0,
            arg0: 0,
            arg1: 0,
        };
        Ok(id)
    }
}

/// Called from the 1 kHz tick; only atomics, never a lock or a draw.
pub fn on_tick() {
    if !STARTED.load(Ordering::Acquire) {
        return;
    }
    let n = SLICE.fetch_add(1, Ordering::Relaxed) + 1;
    if n >= QUANTUM_TICKS {
        NEED_RESCHED.store(true, Ordering::Release);
    }
}

fn reset_slice() {
    SLICE.store(0, Ordering::Relaxed);
    NEED_RESCHED.store(false, Ordering::Relaxed);
}

/// Sets up syscall entry, the user-mode region, and empty control blocks.
pub fn init() -> Result<(), &'static str> {
    crate::arch::init_user_mode()?;
    map_user_region()?;
    STARTED.store(true, Ordering::Release);
    Ok(())
}

fn map_user_region() -> Result<(), &'static str> {
    let text_pa = crate::memory::alloc_raw_frame().ok_or("no frame for user text")?;
    let str_pa = crate::memory::alloc_raw_frame().ok_or("no frame for user strings")?;
    paging::write_phys(text_pa, crate::userprog::LOOP_CODE)?;
    // Crash bytes live at TEXT_VA + 0x80 so the looping image can share the page.
    if TEXT_VA.checked_add(0x80).is_none() {
        return Err("user text layout overflow");
    }
    let mut page = [0u8; PAGE_4K as usize];
    page[..crate::userprog::LOOP_CODE.len()].copy_from_slice(crate::userprog::LOOP_CODE);
    page[0x80..0x80 + crate::userprog::CRASH_CODE.len()]
        .copy_from_slice(crate::userprog::CRASH_CODE);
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
        let va = STACKS_VA + i as u64 * USER_STACK;
        paging::map_user(va, pa0, PAGE_4K, Flags::USER_DATA)?;
        paging::map_user(va + PAGE_4K, pa1, PAGE_4K, Flags::USER_DATA)?;
    }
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

fn spawn(name: &'static str, entry: u64, arg0: u64, arg1: u64) -> Result<u32, &'static str> {
    let mut g = SCHED.lock();
    if !g.user_ready {
        return Err("user region is not mapped");
    }
    let id = g.alloc(name)?;
    let w = &mut g.weaves[id as usize];
    w.entry = entry;
    w.arg0 = arg0;
    w.arg1 = arg1;
    w.user_sp = STACKS_VA + id as u64 * USER_STACK + USER_STACK;
    let frame = crate::arch::build_user_frame(w.kstack_top, w.entry, w.user_sp, w.arg0, w.arg1);
    w.frame = frame as u64;
    let _ = g.queue.enqueue(id);
    Ok(id)
}

fn spawn_loop(name: &'static str) -> Result<u32, &'static str> {
    let (ptr, len) = string_va(name)?;
    spawn(name, TEXT_VA, ptr, len)
}

fn spawn_crash() -> Result<u32, &'static str> {
    spawn(crate::userprog::CRASH_NAME, TEXT_VA + 0x80, 0, 0)
}

/// Runs four looping Weaves until the serial trace proves preemption.
pub fn test_weaves() -> Result<(), &'static str> {
    init()?;
    for name in crate::userprog::NAMES {
        spawn_loop(name)?;
    }
    run_test(TestKind::Weaves)
}

/// Like [`test_weaves`], plus a fifth Weave that faults and must be killed.
pub fn test_weave_crash() -> Result<(), &'static str> {
    init()?;
    for name in crate::userprog::NAMES {
        spawn_loop(name)?;
    }
    spawn_crash()?;
    run_test(TestKind::WeaveCrash)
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
        g.queue.iter().next()
    };
    let Some(first) = first else {
        return Err("no Weave to run");
    };
    enter_first(first);
    match OUTCOME.load(Ordering::Acquire) {
        OUT_PASS => Ok(()),
        OUT_FAIL => Err(fail_reason()),
        _ => Err("scheduler returned without an outcome"),
    }
}

fn fail_reason() -> &'static str {
    let g = SCHED.lock();
    match g.test {
        Some(TestKind::Weaves) => {
            if g.trace_len == 0 {
                "no Weave wrote anything"
            } else {
                "the write order does not prove preemption"
            }
        }
        Some(TestKind::WeaveCrash) => {
            if g.killed.is_none() {
                "the crashing Weave was not killed"
            } else {
                "the other Weaves did not keep running after the crash"
            }
        }
        None => "Weave test failed",
    }
}

fn enter_first(id: u32) {
    let (frame, top, user_sp) = {
        let mut g = SCHED.lock();
        let _ = g.queue.remove(id);
        g.current = Some(id);
        g.weaves[id as usize].state = State::Running;
        let w = &g.weaves[id as usize];
        (w.frame, w.kstack_top, w.user_sp)
    };
    reset_slice();
    crate::arch::set_kernel_stack(top);
    crate::arch::set_user_sp(user_sp);
    // SAFETY: boot CPU, once per test; resume_boot jumps back to this call.
    unsafe {
        crate::arch::capture_boot_and_enter(frame as *mut u8, core::ptr::addr_of_mut!(BOOT_SAVE))
    }
}

static mut BOOT_SAVE: crate::arch::BootCtx = crate::arch::BootCtx::empty();

fn finish(pass: bool) -> ! {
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
        save_current(frame);
    }
    if let Some(pass) = test_done() {
        finish(pass);
    }
    let should = match reason {
        Switch::Preempt => from_user && NEED_RESCHED.load(Ordering::Acquire),
        Switch::Yield | Switch::Exit | Switch::Kill => true,
        Switch::None => false,
    };
    if !should {
        if from_user {
            arm_current_stack();
        }
        return frame;
    }
    next_frame(frame, reason)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    None,
    Preempt,
    Yield,
    Exit,
    Kill,
}

fn save_current(frame: *mut u8) {
    let mut g = SCHED.lock();
    if let Some(id) = g.current {
        g.weaves[id as usize].frame = frame as u64;
        g.weaves[id as usize].user_sp = crate::arch::read_user_sp();
    }
}

fn arm_current_stack() {
    let g = SCHED.lock();
    if let Some(id) = g.current {
        crate::arch::set_kernel_stack(g.weaves[id as usize].kstack_top);
        crate::arch::set_user_sp(g.weaves[id as usize].user_sp);
    }
}

fn next_frame(cur_frame: *mut u8, reason: Switch) -> *mut u8 {
    let (frame, top, user_sp) = {
        let mut g = SCHED.lock();
        if let Some(cur) = g.current {
            match reason {
                Switch::Exit | Switch::Kill => {
                    g.weaves[cur as usize].state = State::Dead;
                    let _ = g.queue.remove(cur);
                }
                Switch::Preempt | Switch::Yield => {
                    g.weaves[cur as usize].state = State::Ready;
                    let _ = g.queue.enqueue(cur);
                    g.weaves[cur as usize].frame = cur_frame as u64;
                }
                Switch::None => {}
            }
        }
        let Some(next) = g.queue.dequeue() else {
            // No ready Weave: end the test (the looping tests should not drain the queue).
            drop(g);
            if let Some(pass) = test_done() {
                finish(pass);
            }
            finish(false);
        };
        g.current = Some(next);
        g.weaves[next as usize].state = State::Running;
        let w = &g.weaves[next as usize];
        (w.frame as *mut u8, w.kstack_top, w.user_sp)
    };
    reset_slice();
    crate::arch::set_kernel_stack(top);
    crate::arch::set_user_sp(user_sp);
    if frame.is_null() { cur_frame } else { frame }
}

fn test_done() -> Option<bool> {
    let g = SCHED.lock();
    let kind = g.test?;
    let elapsed = crate::time::tick_count().saturating_sub(g.start_tick);
    match kind {
        TestKind::Weaves => {
            let ok = proves_preemption(&g.trace[..g.trace_len], &[0, 1, 2, 3]);
            if ok {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                return Some(false);
            }
            None
        }
        TestKind::WeaveCrash => {
            let after_kill = g.killed.is_some()
                && crate::userprog::NAMES
                    .iter()
                    .enumerate()
                    .all(|(i, _)| g.trace.iter().take(g.trace_len).any(|&id| id == i as u32))
                && g.after_kill >= 1;
            if after_kill {
                return Some(true);
            }
            if elapsed >= TEST_TICKS {
                return Some(false);
            }
            None
        }
    }
}

/// A user-mode exception: kill the current Weave, log it, and run the next one.
pub fn kill_current(frame: *mut u8, why: &'static str) -> *mut u8 {
    let name = {
        let g = SCHED.lock();
        g.current
            .map(|id| g.weaves[id as usize].name)
            .unwrap_or("?")
    };
    crate::kprintln!("weave: {name} killed ({why})");
    {
        let mut g = SCHED.lock();
        g.killed = Some(name);
    }
    maybe_switch(frame, true, Switch::Kill)
}

/// Handles a syscall from the architecture stub. Returns the frame to resume.
pub fn handle_syscall(frame: *mut u8) -> *mut u8 {
    let (num, a0, a1, _a2) = crate::arch::syscall_args(frame);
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
            crate::arch::set_syscall_result(frame, 0);
            maybe_switch(frame, true, Switch::Exit)
        }
        None => {
            crate::arch::set_syscall_result(frame, tindr_sched::ERR_UNKNOWN);
            maybe_switch(frame, true, Switch::None)
        }
    }
}

fn sys_write(ptr: u64, len: u64) -> u64 {
    if len == 0 {
        return 0;
    }
    if len > 256 || !paging::user_range_ok(ptr, len) {
        return tindr_sched::ERR_UNKNOWN;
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
    let _ = SYS_WRITE;
    n as u64
}

fn record_write(text: &str) {
    let mut g = SCHED.lock();
    let Some(id) = g.current else { return };
    // Only the looping names count toward the preemption trace.
    if crate::userprog::NAMES.contains(&text) && g.trace_len < TRACE_CAP {
        let n = g.trace_len;
        g.trace[n] = id;
        g.trace_len = n + 1;
        if g.killed.is_some() {
            g.after_kill += 1;
        }
    }
}

/// Whether a trap frame was taken from user mode; used by the architecture stubs.
pub fn running() -> bool {
    STARTED.load(Ordering::Acquire) && SCHED.lock().current.is_some()
}
