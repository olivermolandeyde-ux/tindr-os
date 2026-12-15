// SPDX-License-Identifier: Apache-2.0
//! Tasks, Gates, the Ledger and the Registry (M4).
//!
//! A Task is an address space plus a ledger. Weaves of one Task share both. A Gate
//! carries short messages and at most one transferred handle. Shared memory is a
//! kernel object mapped into whichever Tasks hold a handle with the map right.
//! The Registry binds a UTF-8 name to a capability so a Task can obtain a handle
//! it was not born with (D55–D60).

use crate::paging::{self, USER_BASE};
use crate::sync::IrqSpinLock;
use tindr_elf::{Elf, Machine};
use tindr_gate::{Gate, MSG_BYTES, Message};
use tindr_ledger::{
    self, GRANT, Handle, Ledger, MAP, ObjectId, ObjectKind, READ, RECV, REPLY, Rights, SEND, WRITE,
};
use tindr_paging::{Flags, PAGE_4K};
use tindr_registry::Registry;
use tindr_sched::{
    ERR_BAD_HANDLE, ERR_BUSY, ERR_DENIED, ERR_EXISTS, ERR_FAULT, ERR_NOMEM, ERR_NOT_FOUND,
    ERR_TOO_BIG, ERR_UNKNOWN, OP_AS, OP_BENCH, OP_BENCH_PONG, OP_BLOCK, OP_DENIED, OP_ELF, OP_FP,
    OP_GUARD, OP_MAPDENY, OP_MEMR, OP_MEMW, OP_PING, OP_PONG, OP_WAKE, OP_XFER_A, OP_XFER_B,
    SYS_CALL, SYS_CLOSE, SYS_GATE_CREATE, SYS_MEM_CREATE, SYS_MEM_MAP, SYS_RECV, SYS_REG_LOOKUP,
    SYS_REG_REGISTER, SYS_REPLY, SYS_SEND,
};

const MAX_TASKS: usize = 8;
const MAX_GATES: usize = 16;
const MAX_MEM: usize = 8;
const MAX_MEM_PAGES: usize = 4;
/// The user ELF must fit under the fixed test mappings.
const ELF_MAX: u64 = 0x8_0000;
const AS_VA: u64 = USER_BASE + 0x10_0000;
const MEM_VA: u64 = USER_BASE + 0x20_0000;
const _: () = assert!(MEM_VA > AS_VA && STACK_GUARD > MEM_VA);
/// Unmapped page directly under each user stack.
const STACK_GUARD: u64 = USER_BASE + 0x30_0000;
const USER_STACK: u64 = 8 * 1024;
const BENCH_TRIPS: u32 = 100;
/// A round trip slower than this on average means the call path is spinning.
const BENCH_MAX_NS: u64 = 50_000_000;

const USER_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/userland.elf"));

#[derive(Clone, Copy, Debug)]
struct Xfer {
    kind: ObjectKind,
    id: u32,
    rights: Rights,
}

struct KGate {
    live: bool,
    inner: Gate<Xfer>,
    recv_waiter: Option<u32>,
    send_waiter: Option<u32>,
    caller: Option<u32>,
}

struct KMem {
    live: bool,
    frames: [u64; MAX_MEM_PAGES],
    pages: u8,
}

struct Task {
    live: bool,
    space: usize,
    ledger: Ledger,
}

#[derive(Clone, Copy, Debug)]
enum Wait {
    Recv {
        gate: u32,
        buf: u64,
        cap: u64,
        xfer_ptr: u64,
    },
    Call {
        gate: u32,
        buf: u64,
        len: u64,
    },
    Send {
        gate: u32,
        msg_len: u8,
        msg: [u8; MSG_BYTES],
        extra: Option<Xfer>,
    },
}

struct Score {
    bad: bool,
    elf_ok: bool,
    as_ok: u32,
    ipc_ok: bool,
    reg_ok: bool,
    denied_ok: bool,
    denied_hits: u32,
    fp_ok: u32,
    mem_ok: bool,
    map_denied_ok: bool,
    xfer_a: bool,
    xfer_b: bool,
    bench_ok: bool,
    bench_trips: u32,
    bench_ns: u64,
    bench_start: u64,
    woke_ok: bool,
    idle_seen: bool,
    phase: Phase,
    bench_gate: Option<u32>,
    /// Gate and handle for the Weave the idle loop spawns.
    wake_gate: u64,
    wake_ready: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    None,
    Elf,
    Tasks,
    Ipc,
    Rights,
    Bench,
    Mem,
    Xfer,
    Fp,
    Guard,
    Idle,
}

struct World {
    tasks: [Task; MAX_TASKS],
    gates: [KGate; MAX_GATES],
    mems: [KMem; MAX_MEM],
    registry: Registry<Xfer>,
    waiting: [Option<Wait>; tindr_sched::MAX_WEAVES],
    score: Score,
}

/// What the scheduler should do with the Weave that made the syscall.
pub enum Outcome {
    Done(u64),
    /// The Weave is blocked. `wake` lists Weaves to make ready.
    Block,
}

pub struct Born {
    pub task: u32,
    pub entry: u64,
    pub sp: u64,
    pub arg0: u64,
    pub arg1: u64,
    pub arg2: u64,
    pub name: &'static str,
}

impl World {
    const fn empty() -> Self {
        const TASK: Task = Task {
            live: false,
            space: 0,
            ledger: Ledger::new(),
        };
        const GATE: KGate = KGate {
            live: false,
            inner: Gate::new(),
            recv_waiter: None,
            send_waiter: None,
            caller: None,
        };
        const MEM: KMem = KMem {
            live: false,
            frames: [0; MAX_MEM_PAGES],
            pages: 0,
        };
        Self {
            tasks: [TASK; MAX_TASKS],
            gates: [GATE; MAX_GATES],
            mems: [MEM; MAX_MEM],
            registry: Registry::new(),
            waiting: [None; tindr_sched::MAX_WEAVES],
            score: Score {
                bad: false,
                elf_ok: false,
                as_ok: 0,
                ipc_ok: false,
                reg_ok: false,
                denied_ok: false,
                denied_hits: 0,
                fp_ok: 0,
                mem_ok: false,
                map_denied_ok: false,
                xfer_a: false,
                xfer_b: false,
                bench_ok: false,
                bench_trips: 0,
                bench_ns: 0,
                bench_start: 0,
                woke_ok: false,
                idle_seen: false,
                phase: Phase::None,
                bench_gate: None,
                wake_gate: 0,
                wake_ready: false,
            },
        }
    }
}

static IPC: IrqSpinLock<World> = IrqSpinLock::new(World::empty());

fn machine() -> Machine {
    if cfg!(target_arch = "x86_64") {
        Machine::X86_64
    } else {
        Machine::Aarch64
    }
}

fn rights(bits: u32) -> Rights {
    Rights::new(bits).unwrap_or(Rights::EMPTY)
}

/// A fresh Task with its own address space. Task 0 is the kernel space used by M3.
fn create_task(world: &mut World) -> Result<u32, &'static str> {
    let space = paging::fork_space()?;
    let id = world
        .tasks
        .iter()
        .position(|t| !t.live)
        .ok_or("no free Task")?;
    world.tasks[id] = Task {
        live: true,
        space,
        ledger: Ledger::new(),
    };
    Ok(id as u32)
}

fn load_elf(world: &World, task: u32) -> Result<u64, &'static str> {
    let elf = Elf::parse(USER_ELF, machine()).map_err(|_| "user ELF was refused")?;
    if elf.image_size() > ELF_MAX || elf.image_size() == 0 {
        return Err("user ELF is larger than the reserved window");
    }
    let space = world.tasks[task as usize].space;
    let mut buf = alloc::vec![0u8; elf.image_size() as usize];
    let loaded = elf
        .load_into(&mut buf, USER_BASE)
        .map_err(|_| "user ELF did not load")?;
    let pages = (elf.image_size() / PAGE_4K) as usize;
    for i in 0..pages {
        let va = USER_BASE + i as u64 * PAGE_4K;
        let Some(flags) = flags_for_page(&elf, va)? else {
            continue;
        };
        let pa = crate::memory::alloc_raw_frame().ok_or("no frame for the user ELF")?;
        let start = i * PAGE_4K as usize;
        let end = start + PAGE_4K as usize;
        paging::write_phys(pa, &buf[start..end])?;
        paging::map_user_space(space, va, pa, PAGE_4K, flags)?;
    }
    Ok(loaded.entry)
}

/// Flags for a page that overlaps any `PT_LOAD`. A page is mapped when the segment
/// starts in the middle of it (the entry point often does); a page that is both
/// writable and executable is refused.
fn flags_for_page(elf: &Elf<'_>, va: u64) -> Result<Option<Flags>, &'static str> {
    let link = elf.image_base() + (va - USER_BASE);
    let page_end = link + PAGE_4K;
    let mut any = false;
    let mut exec = false;
    let mut write = false;
    for seg in elf.segments() {
        if !seg.is_load() {
            continue;
        }
        let seg_end = seg.vaddr + seg.memsz;
        if seg.vaddr < page_end && link < seg_end {
            any = true;
            if seg.flags & tindr_elf::pt::FLAG_X != 0 {
                exec = true;
            }
            if seg.flags & tindr_elf::pt::FLAG_W != 0 {
                write = true;
            }
        }
    }
    if !any {
        return Ok(None);
    }
    if exec && write {
        return Err("a user ELF page is writable and executable");
    }
    if exec {
        Ok(Some(Flags::USER_CODE))
    } else if write {
        Ok(Some(Flags::USER_DATA))
    } else {
        Ok(Some(Flags::USER_RO))
    }
}

fn map_stack(world: &World, task: u32) -> Result<u64, &'static str> {
    let space = world.tasks[task as usize].space;
    let base = STACK_GUARD + PAGE_4K;
    for off in [0u64, PAGE_4K] {
        let pa = crate::memory::alloc_raw_frame().ok_or("no frame for a user stack")?;
        paging::map_user_space(space, base + off, pa, PAGE_4K, Flags::USER_DATA)?;
    }
    // The page at STACK_GUARD stays unmapped: a store below the stack faults.
    if paging::space_mapped(space, STACK_GUARD) {
        return Err("the user stack guard page is mapped");
    }
    Ok(base + USER_STACK)
}

fn map_page(world: &World, task: u32, va: u64) -> Result<(), &'static str> {
    let space = world.tasks[task as usize].space;
    let pa = crate::memory::alloc_raw_frame().ok_or("no frame for a user page")?;
    paging::map_user_space(space, va, pa, PAGE_4K, Flags::USER_DATA)
}

fn alloc_gate(world: &mut World) -> Result<u32, &'static str> {
    let id = world
        .gates
        .iter()
        .position(|g| !g.live)
        .ok_or("no free gate")?;
    world.gates[id] = KGate {
        live: true,
        inner: Gate::new(),
        recv_waiter: None,
        send_waiter: None,
        caller: None,
    };
    Ok(id as u32)
}

fn alloc_mem(world: &mut World, pages: usize) -> Result<u32, &'static str> {
    if pages == 0 || pages > MAX_MEM_PAGES {
        return Err("shared memory size is out of range");
    }
    let id = world
        .mems
        .iter()
        .position(|m| !m.live)
        .ok_or("no free memory object")?;
    let mut frames = [0u64; MAX_MEM_PAGES];
    for f in frames.iter_mut().take(pages) {
        *f = crate::memory::alloc_raw_frame().ok_or("no frame for shared memory")?;
    }
    world.mems[id] = KMem {
        live: true,
        frames,
        pages: pages as u8,
    };
    Ok(id as u32)
}

fn mint(world: &mut World, task: u32, object: ObjectId, bits: u32) -> Result<u64, &'static str> {
    let handle = world.tasks[task as usize]
        .ledger
        .mint(object, rights(bits))
        .map_err(|_| "ledger refused a handle")?;
    Ok(handle.raw())
}

fn born(
    task: u32,
    entry: u64,
    sp: u64,
    arg0: u64,
    arg1: u64,
    arg2: u64,
    name: &'static str,
) -> Born {
    Born {
        task,
        entry,
        sp,
        arg0,
        arg1,
        arg2,
        name,
    }
}

fn prepare(world: &World, task: u32) -> Result<(u64, u64), &'static str> {
    let entry = load_elf(world, task)?;
    let sp = map_stack(world, task)?;
    Ok((entry, sp))
}

/// One Task that loads the ELF and writes `elf-ok`.
pub fn setup_elf() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Elf;
    let task = create_task(&mut w)?;
    let (entry, sp) = prepare(&w, task)?;
    Ok(born(task, entry, sp, OP_ELF, 0, 0, "elf"))
}

/// Two Tasks, same virtual address, private pages.
pub fn setup_as() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Tasks;
    let mut out = [born(0, 0, 0, 0, 0, 0, ""), born(0, 0, 0, 0, 0, 0, "")];
    for (i, marker) in [1u64, 2].into_iter().enumerate() {
        let task = create_task(&mut w)?;
        let (entry, sp) = prepare(&w, task)?;
        map_page(&w, task, AS_VA)?;
        out[i] = born(
            task,
            entry,
            sp,
            OP_AS,
            marker,
            0,
            if i == 0 { "as-a" } else { "as-b" },
        );
    }
    Ok(out)
}

/// Ping holds a handle. Pong looks the same gate up in the Registry under `echo`.
pub fn setup_ipc() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Ipc;
    let ping = create_task(&mut w)?;
    let pong = create_task(&mut w)?;
    // Two gates: a sender must not be able to receive its own message.
    let to_pong = alloc_gate(&mut w)?;
    let to_ping = alloc_gate(&mut w)?;
    w.registry
        .register(
            b"echo",
            Xfer {
                kind: ObjectKind::Gate,
                id: to_pong,
                rights: rights(RECV),
            },
        )
        .map_err(|_| "could not register echo")?;
    w.registry
        .register(
            b"back",
            Xfer {
                kind: ObjectKind::Gate,
                id: to_ping,
                rights: rights(SEND),
            },
        )
        .map_err(|_| "could not register back")?;
    let send_h = mint(
        &mut w,
        ping,
        ObjectId {
            kind: ObjectKind::Gate,
            id: to_pong,
        },
        SEND,
    )?;
    let recv_h = mint(
        &mut w,
        ping,
        ObjectId {
            kind: ObjectKind::Gate,
            id: to_ping,
        },
        RECV,
    )?;
    let (ep, sp) = prepare(&w, ping)?;
    let (eo, so) = prepare(&w, pong)?;
    Ok([
        born(ping, ep, sp, OP_PING, send_h, recv_h, "ping"),
        born(pong, eo, so, OP_PONG, 0, 0, "pong"),
    ])
}

/// A handle that can receive but not send.
pub fn setup_rights() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Rights;
    let task = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    let handle = mint(
        &mut w,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        RECV,
    )?;
    let (entry, sp) = prepare(&w, task)?;
    Ok(born(task, entry, sp, OP_DENIED, handle, 0, "denied"))
}

/// Call/reply round trips. The kernel times them.
pub fn setup_bench() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Bench;
    let ping = create_task(&mut w)?;
    let pong = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    w.score.bench_gate = Some(gate);
    let hping = mint(
        &mut w,
        ping,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        SEND,
    )?;
    let hpong = mint(
        &mut w,
        pong,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        RECV | REPLY,
    )?;
    let (ep, sp) = prepare(&w, ping)?;
    let (eo, so) = prepare(&w, pong)?;
    Ok([
        born(ping, ep, sp, OP_BENCH, hping, 0, "bench"),
        born(pong, eo, so, OP_BENCH_PONG, hpong, 0, "bench-pong"),
    ])
}

/// Shared memory, plus a handle that is not allowed to map it.
pub fn setup_mem() -> Result<[Born; 3], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Mem;
    let writer = create_task(&mut w)?;
    let reader = create_task(&mut w)?;
    let denied = create_task(&mut w)?;
    let mem = alloc_mem(&mut w, 1)?;
    let obj = ObjectId {
        kind: ObjectKind::Memory,
        id: mem,
    };
    let hw = mint(&mut w, writer, obj, MAP | READ | WRITE)?;
    let hr = mint(&mut w, reader, obj, MAP | READ)?;
    let hd = mint(&mut w, denied, obj, READ)?;
    let (ew, sw) = prepare(&w, writer)?;
    let (er, sr) = prepare(&w, reader)?;
    let (ed, sd) = prepare(&w, denied)?;
    Ok([
        born(writer, ew, sw, OP_MEMW, hw, 0, "memw"),
        born(reader, er, sr, OP_MEMR, hr, 0, "memr"),
        born(denied, ed, sd, OP_MAPDENY, hd, 0, "nomap"),
    ])
}

/// Task A moves a memory handle to Task B. A can no longer map it; B can, and sees A's byte.
pub fn setup_xfer() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Xfer;
    let a = create_task(&mut w)?;
    let b = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    let mem = alloc_mem(&mut w, 1)?;
    let hg = mint(
        &mut w,
        a,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        SEND,
    )?;
    let _ = mint(
        &mut w,
        b,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        RECV,
    )?;
    // B's receive handle is looked up from the message, not from a register.
    // Give B a recv handle so it can receive before it holds the transferred one.
    let hb = world_recv_handle(&mut w, b, gate)?;
    let hm = mint(
        &mut w,
        a,
        ObjectId {
            kind: ObjectKind::Memory,
            id: mem,
        },
        MAP | READ | WRITE | GRANT,
    )?;
    let (ea, sa) = prepare(&w, a)?;
    let (eb, sb) = prepare(&w, b)?;
    let _ = hb;
    Ok([
        born(a, ea, sa, OP_XFER_A, hg, hm, "xfer-a"),
        born(b, eb, sb, OP_XFER_B, hb, 0, "xfer-b"),
    ])
}

fn world_recv_handle(world: &mut World, task: u32, gate: u32) -> Result<u64, &'static str> {
    mint(
        world,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        RECV,
    )
}

/// Two Weaves with different FP patterns. Each must observe its own after a switch.
pub fn setup_fp() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Fp;
    let mut out = [born(0, 0, 0, 0, 0, 0, ""), born(0, 0, 0, 0, 0, 0, "")];
    let patterns = [0x1122_3344_5566_7788u64, 0x99AA_BBCC_DDEE_0011u64];
    for (i, pat) in patterns.into_iter().enumerate() {
        let task = create_task(&mut w)?;
        let (entry, sp) = prepare(&w, task)?;
        out[i] = born(
            task,
            entry,
            sp,
            OP_FP,
            pat,
            0,
            if i == 0 { "fp-a" } else { "fp-b" },
        );
    }
    Ok(out)
}

/// A store to the unmapped page under the user stack.
pub fn setup_guard() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Guard;
    let task = create_task(&mut w)?;
    let (entry, sp) = prepare(&w, task)?;
    Ok(born(task, entry, sp, OP_GUARD, STACK_GUARD, 0, "guard"))
}

/// A Weave that blocks in recv. The idle loop later spawns the sender.
pub fn setup_idle() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Idle;
    let task = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    let handle = mint(
        &mut w,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        RECV,
    )?;
    w.score.wake_gate = gate as u64;
    w.score.wake_ready = true;
    let (entry, sp) = prepare(&w, task)?;
    Ok(born(task, entry, sp, OP_BLOCK, handle, 0, "blocker"))
}

/// The sender spawned from the idle Weave, once.
pub fn take_idle_wake() -> Option<Born> {
    let mut w = IPC.lock();
    if !w.score.wake_ready {
        return None;
    }
    w.score.wake_ready = false;
    let gate = w.score.wake_gate as u32;
    let task = create_task(&mut w).ok()?;
    let handle = mint(
        &mut w,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        SEND,
    )
    .ok()?;
    let (entry, sp) = prepare(&w, task).ok()?;
    Some(born(task, entry, sp, OP_WAKE, handle, 0, "waker"))
}

/// Switches CR3 / TTBR0 to the Task's address space.
pub fn activate_task(task: u32) {
    let w = IPC.lock();
    if let Some(t) = w.tasks.get(task as usize).filter(|t| t.live) {
        paging::activate(t.space);
    }
}

/// Notes a line a user Weave wrote, for the test outcome.
pub fn observe_write(text: &str) {
    let mut w = IPC.lock();
    match text {
        "elf-ok" => w.score.elf_ok = true,
        "as-ok" => w.score.as_ok += 1,
        "ipc-ok" => w.score.ipc_ok = true,
        "reg-ok" => w.score.reg_ok = true,
        "denied-ok" => w.score.denied_ok = true,
        "fp-ok" => w.score.fp_ok += 1,
        "mem-ok" => w.score.mem_ok = true,
        "map-denied-ok" => w.score.map_denied_ok = true,
        "xfer-a-ok" => w.score.xfer_a = true,
        "xfer-b-ok" => w.score.xfer_b = true,
        "bench-ok" => w.score.bench_ok = true,
        "woke-ok" => w.score.woke_ok = true,
        "as-bad" | "ipc-bad" | "reg-bad" | "denied-bad" | "fp-bad" | "mem-bad"
        | "map-denied-bad" | "xfer-a-bad" | "xfer-b-bad" | "bench-bad" | "woke-bad"
        | "guard-bad" | "bad-op" => w.score.bad = true,
        _ => {}
    }
}

/// `Some(true)` when the running test has its evidence, `Some(false)` on a bad line.
pub fn poll() -> Option<bool> {
    let w = IPC.lock();
    if w.score.bad {
        return Some(false);
    }
    let ok = match w.score.phase {
        Phase::None => false,
        Phase::Elf => w.score.elf_ok,
        Phase::Tasks => w.score.as_ok >= 2,
        Phase::Ipc => w.score.ipc_ok && w.score.reg_ok,
        Phase::Rights => w.score.denied_ok && w.score.denied_hits >= 1,
        Phase::Bench => {
            w.score.bench_ok
                && w.score.bench_trips == BENCH_TRIPS
                && w.score.bench_ns > 0
                && w.score.bench_ns / u64::from(BENCH_TRIPS) < BENCH_MAX_NS
        }
        Phase::Mem => w.score.mem_ok && w.score.map_denied_ok,
        Phase::Xfer => w.score.xfer_a && w.score.xfer_b,
        // Each Weave yields while the other holds a different pattern, so a missing
        // save/restore fails the value check. The save path is the same one a timer
        // preemption uses.
        Phase::Fp => w.score.fp_ok >= 2,
        Phase::Guard => false, // the kill path reports this
        Phase::Idle => w.score.woke_ok && w.score.idle_seen,
    };
    if ok { Some(true) } else { None }
}

/// The guard test passes when that Weave was killed for a page fault and did not report success.
pub fn guard_killed(page_fault: bool) -> bool {
    let w = IPC.lock();
    w.score.phase == Phase::Guard && page_fault && !w.score.bad
}

/// The guard test faults before any syscall, so it never samples the kernel stack pointer.
pub fn sp_check_required() -> bool {
    !matches!(IPC.lock().score.phase, Phase::Guard | Phase::None)
}

pub fn idle_test() -> bool {
    IPC.lock().score.phase == Phase::Idle
}

pub fn note_idle() {
    IPC.lock().score.idle_seen = true;
}

/// Drops a blocked Weave from any gate wait list.
pub fn on_kill(weave: u32) {
    let mut w = IPC.lock();
    if (weave as usize) < w.waiting.len() {
        w.waiting[weave as usize] = None;
    }
    for g in &mut w.gates {
        if g.recv_waiter == Some(weave) {
            g.recv_waiter = None;
        }
        if g.send_waiter == Some(weave) {
            g.send_waiter = None;
        }
        if g.caller == Some(weave) {
            g.caller = None;
        }
    }
}

/// Finishes a syscall that blocked, now that this Weave's address space is current.
pub fn complete(weave: u32, task: u32, frame: *mut u8) {
    let mut wakes = [None; 4];
    let mut nw = 0usize;
    let result = {
        let mut w = IPC.lock();
        let Some(wait) = w.waiting.get_mut(weave as usize).and_then(|s| s.take()) else {
            return;
        };
        finish_wait(&mut w, task, weave, wait, &mut wakes, &mut nw)
    };
    for id in wakes.into_iter().flatten() {
        crate::weave::wake(id);
    }
    if let Some(rc) = result {
        crate::arch::set_syscall_result(frame, rc);
    }
}

fn finish_wait(
    world: &mut World,
    task: u32,
    weave: u32,
    wait: Wait,
    wakes: &mut [Option<u32>; 4],
    nw: &mut usize,
) -> Option<u64> {
    match wait {
        Wait::Recv {
            gate,
            buf,
            cap,
            xfer_ptr,
        } => {
            let rc = pop_recv(world, task, gate as usize, buf, cap, xfer_ptr);
            world.gates[gate as usize].recv_waiter = None;
            if let Some(id) = world.gates[gate as usize].send_waiter.take() {
                push_wake(wakes, nw, id);
            }
            Some(rc)
        }
        Wait::Call { gate, buf, len } => Some(take_reply(world, gate as usize, buf, len)),
        Wait::Send {
            gate,
            msg_len,
            msg,
            extra,
        } => {
            let message = Message {
                bytes: msg,
                len: msg_len,
                extra,
            };
            match world.gates[gate as usize].inner.send(message) {
                Ok(()) => {
                    world.gates[gate as usize].send_waiter = None;
                    if let Some(id) = world.gates[gate as usize].recv_waiter.take() {
                        push_wake(wakes, nw, id);
                    }
                    Some(u64::from(msg_len))
                }
                Err(_) => {
                    world.waiting[weave as usize] = Some(Wait::Send {
                        gate,
                        msg_len,
                        msg,
                        extra,
                    });
                    None
                }
            }
        }
    }
}

/// Entry from a syscall. May block the current Weave.
#[allow(clippy::too_many_arguments)]
pub fn syscall(weave: u32, task: u32, num: u64, a0: u64, a1: u64, a2: u64, a3: u64) -> Outcome {
    let mut wakes = [None; 4];
    let mut nw = 0usize;
    let outcome = {
        let mut w = IPC.lock();
        dispatch(
            &mut w, weave, task, num, a0, a1, a2, a3, &mut wakes, &mut nw,
        )
    };
    for id in wakes.into_iter().flatten() {
        crate::weave::wake(id);
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
fn dispatch(
    world: &mut World,
    weave: u32,
    task: u32,
    num: u64,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    wakes: &mut [Option<u32>; 4],
    nw: &mut usize,
) -> Outcome {
    let rc = match num {
        SYS_GATE_CREATE => sys_gate_create(world, task),
        SYS_SEND => return sys_send(world, weave, task, a0, a1, a2, a3, wakes, nw),
        SYS_RECV => return sys_recv(world, weave, task, a0, a1, a2, a3, wakes, nw),
        SYS_CALL => return sys_call(world, weave, task, a0, a1, a2, wakes, nw),
        SYS_REPLY => return sys_reply(world, weave, task, a0, a1, a2, wakes, nw),
        SYS_MEM_CREATE => sys_mem_create(world, task, a0),
        SYS_MEM_MAP => sys_mem_map(world, task, a0, a1),
        SYS_REG_REGISTER => sys_reg_register(world, task, a0, a1, a2),
        SYS_REG_LOOKUP => sys_reg_lookup(world, task, a0, a1),
        SYS_CLOSE => sys_close(world, task, a0),
        _ => ERR_UNKNOWN,
    };
    Outcome::Done(rc)
}

fn push_wake(wakes: &mut [Option<u32>; 4], nw: &mut usize, id: u32) {
    if *nw < wakes.len() {
        wakes[*nw] = Some(id);
        *nw += 1;
    }
}

fn copy_from_user(ptr: u64, len: u64) -> Result<[u8; MSG_BYTES], u64> {
    if len > MSG_BYTES as u64 || (len > 0 && !paging::user_range_ok(ptr, len)) {
        return Err(ERR_FAULT);
    }
    let mut buf = [0u8; MSG_BYTES];
    if len > 0 {
        // SAFETY: `user_range_ok` accepted this range in the current address space,
        // and this runs with interrupts masked.
        unsafe {
            core::ptr::copy_nonoverlapping(ptr as *const u8, buf.as_mut_ptr(), len as usize);
        }
    }
    Ok(buf)
}

fn copy_to_user(ptr: u64, bytes: &[u8]) -> Result<(), u64> {
    if bytes.is_empty() {
        return Ok(());
    }
    if !paging::user_range_ok(ptr, bytes.len() as u64) {
        return Err(ERR_FAULT);
    }
    // SAFETY: same as `copy_from_user`.
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
    }
    Ok(())
}

fn write_u64_user(ptr: u64, value: u64) -> Result<(), u64> {
    if ptr == 0 {
        return Ok(());
    }
    if !paging::user_range_ok(ptr, 8) {
        return Err(ERR_FAULT);
    }
    // SAFETY: the 8 bytes are a mapped user range.
    unsafe { (ptr as *mut u64).write_volatile(value) };
    Ok(())
}

fn ledger_err(err: tindr_ledger::Error) -> u64 {
    match err {
        tindr_ledger::Error::BadHandle => ERR_BAD_HANDLE,
        tindr_ledger::Error::Denied | tindr_ledger::Error::NotSubset => ERR_DENIED,
        tindr_ledger::Error::Exhausted => ERR_NOMEM,
    }
}

fn note_denied(world: &mut World) {
    world.score.denied_hits += 1;
}

fn sys_gate_create(world: &mut World, task: u32) -> u64 {
    if world.tasks[task as usize].ledger.charge_gate().is_err() {
        return ERR_NOMEM;
    }
    let Ok(id) = alloc_gate(world) else {
        return ERR_NOMEM;
    };
    match mint(
        world,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id,
        },
        SEND | RECV | REPLY | GRANT,
    ) {
        Ok(h) => h,
        Err(_) => ERR_NOMEM,
    }
}

fn sys_mem_create(world: &mut World, task: u32, pages: u64) -> u64 {
    let pages = pages as usize;
    let bytes = (pages as u64).saturating_mul(PAGE_4K);
    if world.tasks[task as usize]
        .ledger
        .charge_memory(bytes)
        .is_err()
    {
        return ERR_NOMEM;
    }
    let Ok(id) = alloc_mem(world, pages) else {
        return ERR_NOMEM;
    };
    match mint(
        world,
        task,
        ObjectId {
            kind: ObjectKind::Memory,
            id,
        },
        MAP | READ | WRITE | GRANT,
    ) {
        Ok(h) => h,
        Err(_) => ERR_NOMEM,
    }
}

fn sys_mem_map(world: &mut World, task: u32, handle: u64, va: u64) -> u64 {
    let h = Handle::from_raw(handle);
    let need = rights(MAP);
    let (object, have) = match world.tasks[task as usize].ledger.lookup(h, need) {
        Ok(v) => v,
        Err(e) => {
            if e == tindr_ledger::Error::Denied {
                note_denied(world);
            }
            return ledger_err(e);
        }
    };
    if object.kind != ObjectKind::Memory {
        return ERR_BAD_HANDLE;
    }
    let mem = &world.mems[object.id as usize];
    if !mem.live {
        return ERR_BAD_HANDLE;
    }
    if !va.is_multiple_of(PAGE_4K) || va < USER_BASE {
        return ERR_FAULT;
    }
    let flags = if have.contains(rights(WRITE)) {
        Flags::USER_DATA
    } else {
        Flags::USER_RO
    };
    let space = world.tasks[task as usize].space;
    for i in 0..mem.pages as u64 {
        if paging::map_user_space(
            space,
            va + i * PAGE_4K,
            mem.frames[i as usize],
            PAGE_4K,
            flags,
        )
        .is_err()
        {
            return ERR_FAULT;
        }
    }
    0
}

fn sys_close(world: &mut World, task: u32, handle: u64) -> u64 {
    match world.tasks[task as usize]
        .ledger
        .close(Handle::from_raw(handle))
    {
        Ok(_) => 0,
        Err(e) => ledger_err(e),
    }
}

fn sys_reg_register(world: &mut World, task: u32, ptr: u64, len: u64, handle: u64) -> u64 {
    let Ok(buf) = copy_from_user(ptr, len) else {
        return ERR_FAULT;
    };
    let name = &buf[..len as usize];
    let (object, have) = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), Rights::EMPTY)
    {
        Ok(v) => v,
        Err(e) => return ledger_err(e),
    };
    let cap = Xfer {
        kind: object.kind,
        id: object.id,
        rights: have,
    };
    match world.registry.register(name, cap) {
        Ok(()) => 0,
        Err(tindr_registry::Error::Exists) => ERR_EXISTS,
        Err(tindr_registry::Error::NotFound) => ERR_NOT_FOUND,
        Err(tindr_registry::Error::Full | tindr_registry::Error::EmptyName) => ERR_NOMEM,
        Err(_) => ERR_TOO_BIG,
    }
}

fn sys_reg_lookup(world: &mut World, task: u32, ptr: u64, len: u64) -> u64 {
    let Ok(buf) = copy_from_user(ptr, len) else {
        return ERR_FAULT;
    };
    let name = &buf[..len as usize];
    let cap = match world.registry.lookup(name) {
        Ok(c) => *c,
        Err(tindr_registry::Error::NotFound) => return ERR_NOT_FOUND,
        Err(_) => return ERR_TOO_BIG,
    };
    match world.tasks[task as usize].ledger.mint(
        ObjectId {
            kind: cap.kind,
            id: cap.id,
        },
        cap.rights,
    ) {
        Ok(h) => h.raw(),
        Err(e) => ledger_err(e),
    }
}

fn gate_index(world: &World, task: u32, handle: u64, need: u32) -> Result<usize, u64> {
    let (object, _) = world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(need))
        .map_err(|e| {
            if e == tindr_ledger::Error::Denied {
                // counted by the caller when it sees ERR_DENIED
            }
            ledger_err(e)
        })?;
    if object.kind != ObjectKind::Gate || !world.gates[object.id as usize].live {
        return Err(ERR_BAD_HANDLE);
    }
    Ok(object.id as usize)
}

fn take_xfer(world: &mut World, task: u32, raw: u64) -> Result<Option<Xfer>, u64> {
    if raw == 0 {
        return Ok(None);
    }
    let (object, have) = world.tasks[task as usize]
        .ledger
        .take(Handle::from_raw(raw), rights(GRANT))
        .map_err(ledger_err)?;
    Ok(Some(Xfer {
        kind: object.kind,
        id: object.id,
        rights: have,
    }))
}

#[allow(clippy::too_many_arguments)]
fn sys_send(
    world: &mut World,
    weave: u32,
    task: u32,
    handle: u64,
    ptr: u64,
    len: u64,
    xfer: u64,
    wakes: &mut [Option<u32>; 4],
    nw: &mut usize,
) -> Outcome {
    let gate = match gate_index(world, task, handle, SEND) {
        Ok(g) => g,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return Outcome::Done(rc);
        }
    };
    let bytes = match copy_from_user(ptr, len) {
        Ok(b) => b,
        Err(rc) => return Outcome::Done(rc),
    };
    let extra = match take_xfer(world, task, xfer) {
        Ok(x) => x,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return Outcome::Done(rc);
        }
    };
    let message = Message {
        bytes,
        len: len as u8,
        extra,
    };
    match world.gates[gate].inner.send(message) {
        Ok(()) => {
            if let Some(id) = world.gates[gate].recv_waiter.take() {
                push_wake(wakes, nw, id);
            }
            Outcome::Done(len)
        }
        Err(tindr_gate::Error::Full) => {
            if world.gates[gate].send_waiter.is_some() {
                return Outcome::Done(ERR_BUSY);
            }
            world.gates[gate].send_waiter = Some(weave);
            world.waiting[weave as usize] = Some(Wait::Send {
                gate: gate as u32,
                msg_len: len as u8,
                msg: bytes,
                extra: message.extra,
            });
            Outcome::Block
        }
        Err(_) => Outcome::Done(ERR_TOO_BIG),
    }
}

#[allow(clippy::too_many_arguments)]
fn sys_recv(
    world: &mut World,
    weave: u32,
    task: u32,
    handle: u64,
    ptr: u64,
    cap: u64,
    xfer_ptr: u64,
    wakes: &mut [Option<u32>; 4],
    nw: &mut usize,
) -> Outcome {
    let gate = match gate_index(world, task, handle, RECV) {
        Ok(g) => g,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return Outcome::Done(rc);
        }
    };
    if world.gates[gate].inner.is_empty() {
        if world.gates[gate].recv_waiter.is_some() {
            return Outcome::Done(ERR_BUSY);
        }
        world.gates[gate].recv_waiter = Some(weave);
        world.waiting[weave as usize] = Some(Wait::Recv {
            gate: gate as u32,
            buf: ptr,
            cap,
            xfer_ptr,
        });
        return Outcome::Block;
    }
    let rc = pop_recv(world, task, gate, ptr, cap, xfer_ptr);
    if let Some(id) = world.gates[gate].send_waiter.take() {
        push_wake(wakes, nw, id);
    }
    Outcome::Done(rc)
}

fn pop_recv(world: &mut World, task: u32, gate: usize, buf: u64, cap: u64, xfer_ptr: u64) -> u64 {
    let message = match world.gates[gate].inner.recv() {
        Ok(m) => m,
        Err(_) => return ERR_BUSY,
    };
    if u64::from(message.len) > cap {
        return ERR_TOO_BIG;
    }
    if let Err(rc) = copy_to_user(buf, &message.bytes[..message.len as usize]) {
        return rc;
    }
    if let Some(extra) = message.extra {
        match world.tasks[task as usize].ledger.mint(
            ObjectId {
                kind: extra.kind,
                id: extra.id,
            },
            extra.rights,
        ) {
            Ok(h) => {
                if let Err(rc) = write_u64_user(xfer_ptr, h.raw()) {
                    return rc;
                }
            }
            Err(e) => return ledger_err(e),
        }
    } else if let Err(rc) = write_u64_user(xfer_ptr, 0) {
        return rc;
    }
    u64::from(message.len)
}

fn take_reply(world: &mut World, gate: usize, buf: u64, cap: u64) -> u64 {
    let Some(message) = world.gates[gate].inner.take_reply() else {
        return ERR_BUSY;
    };
    if u64::from(message.len) > cap {
        return ERR_TOO_BIG;
    }
    if let Err(rc) = copy_to_user(buf, &message.bytes[..message.len as usize]) {
        return rc;
    }
    u64::from(message.len)
}

#[allow(clippy::too_many_arguments)]
fn sys_call(
    world: &mut World,
    weave: u32,
    task: u32,
    handle: u64,
    ptr: u64,
    len: u64,
    wakes: &mut [Option<u32>; 4],
    nw: &mut usize,
) -> Outcome {
    let gate = match gate_index(world, task, handle, SEND) {
        Ok(g) => g,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return Outcome::Done(rc);
        }
    };
    let bytes = match copy_from_user(ptr, len) {
        Ok(b) => b,
        Err(rc) => return Outcome::Done(rc),
    };
    if world.gates[gate].caller.is_some() {
        return Outcome::Done(ERR_BUSY);
    }
    let message = Message {
        bytes,
        len: len as u8,
        extra: None,
    };
    if world.gates[gate].inner.begin_call(message).is_err() {
        return Outcome::Done(ERR_BUSY);
    }
    world.gates[gate].caller = Some(weave);
    if world.score.bench_gate == Some(gate as u32) && world.score.bench_start == 0 {
        world.score.bench_start = crate::time::now();
    }
    if let Some(id) = world.gates[gate].recv_waiter.take() {
        push_wake(wakes, nw, id);
    }
    world.waiting[weave as usize] = Some(Wait::Call {
        gate: gate as u32,
        buf: ptr,
        len,
    });
    Outcome::Block
}

#[allow(clippy::too_many_arguments)]
fn sys_reply(
    world: &mut World,
    weave: u32,
    task: u32,
    handle: u64,
    ptr: u64,
    len: u64,
    wakes: &mut [Option<u32>; 4],
    nw: &mut usize,
) -> Outcome {
    let _ = weave;
    let gate = match gate_index(world, task, handle, REPLY) {
        Ok(g) => g,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return Outcome::Done(rc);
        }
    };
    let bytes = match copy_from_user(ptr, len) {
        Ok(b) => b,
        Err(rc) => return Outcome::Done(rc),
    };
    let Some(caller) = world.gates[gate].caller.take() else {
        return Outcome::Done(ERR_BUSY);
    };
    let message = Message {
        bytes,
        len: len as u8,
        extra: None,
    };
    if world.gates[gate].inner.reply(message).is_err() {
        world.gates[gate].caller = Some(caller);
        return Outcome::Done(ERR_BUSY);
    }
    if world.score.bench_gate == Some(gate as u32) {
        world.score.bench_trips += 1;
        if world.score.bench_trips == BENCH_TRIPS {
            world.score.bench_ns = crate::time::now().saturating_sub(world.score.bench_start);
            crate::kprintln!(
                "ipc-bench: {} round-trips in {} ns ({} ns each)",
                BENCH_TRIPS,
                world.score.bench_ns,
                world.score.bench_ns / u64::from(BENCH_TRIPS)
            );
        }
    }
    push_wake(wakes, nw, caller);
    Outcome::Done(len)
}
