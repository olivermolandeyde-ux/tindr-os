// SPDX-License-Identifier: Apache-2.0
//! Tasks, Gates, the Ledger and the Registry (M4).
//!
//! A Task is an address space plus a ledger. Weaves of one Task share both. A Gate
//! carries short messages and at most one transferred handle. Shared memory is a
//! kernel object mapped into whichever Tasks hold a handle with the map right.
//! The Registry binds a UTF-8 name to a capability so a Task can obtain a handle
//! it was not born with (D55–D60).

use crate::apps::{self, AppSandbox};
use crate::devices;
use crate::files;
use crate::paging::{self, USER_BASE};
use crate::sync::IrqSpinLock;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use zelqa_elf::{Elf, Machine, pt};
use zelqa_gate::{Gate, MSG_BYTES, Message};
use zelqa_ledger::{
    self, GRANT, Handle, IRQ, Ledger, MAP, MMIO, ObjectId, ObjectKind, READ, RECV, REPLY, Rights,
    SEND, WRITE,
};
use zelqa_paging::{Flags, PAGE_4K};
use zelqa_registry::Registry;
use zelqa_sched::{
    ERR_AGAIN, ERR_BAD_HANDLE, ERR_BUSY, ERR_DENIED, ERR_EXISTS, ERR_FAULT, ERR_NOMEM,
    ERR_NOT_FOUND, ERR_TOO_BIG, ERR_UNKNOWN, EVENT_EXIT, EVENT_KILL, KILL_PAGE_FAULT,
    KILL_UNDEFINED, OP_AS, OP_BENCH, OP_BENCH_PONG, OP_BLOCK, OP_CALL_A, OP_CALL_B, OP_COPY,
    OP_COPY_B, OP_DENIED, OP_DROP_A, OP_DROP_B, OP_DROP_C, OP_ELF, OP_FP, OP_GUARD, OP_KEEP_BUSY,
    OP_KEEP_DENY, OP_KEEP_RECV, OP_LIFE, OP_MAPDENY, OP_MEMR, OP_MEMW, OP_MLIFE_A, OP_MLIFE_B,
    OP_PING, OP_PONG, OP_WAKE, OP_XFER_A, OP_XFER_B, SYS_ALARM, SYS_APP_LIST, SYS_APP_START,
    SYS_APP_STOP, SYS_APP_UNINSTALL, SYS_BELL, SYS_CALL, SYS_CLOCK, SYS_CLOSE, SYS_CMDLINE,
    SYS_DEV_CONFIG, SYS_DEV_IRQ, SYS_DEV_LIST, SYS_DEV_MMIO, SYS_DEV_OPEN, SYS_DEV_RESET,
    SYS_DISPLAY_GRANT, SYS_DISPLAY_MAP, SYS_DMA_ALLOC, SYS_FILE_PICK, SYS_FILE_READ,
    SYS_FILE_REVOKE, SYS_FILE_WRITE, SYS_FS_CLOSE, SYS_FS_LIST, SYS_FS_MKDIR, SYS_FS_OPEN,
    SYS_FS_READ, SYS_FS_READPATH, SYS_FS_REMOVE, SYS_FS_RENAME, SYS_FS_SEEK, SYS_FS_STAT,
    SYS_FS_WRITE, SYS_FS_WRITEPATH, SYS_GATE_CREATE, SYS_HEAP_GROW, SYS_HOST, SYS_INITRD_LIST,
    SYS_INITRD_READ, SYS_INSPECT_GRANT, SYS_INVITE, SYS_MEM_CREATE, SYS_MEM_MAP, SYS_MEM_UNMAP,
    SYS_NET_GRANT, SYS_NET_INFO, SYS_NET_OPEN, SYS_NET_RX, SYS_NET_TX, SYS_PENDING, SYS_PIPE_CLOSE,
    SYS_PIPE_CREATE, SYS_PIPE_READ, SYS_PIPE_WRITE, SYS_PORT, SYS_RADIO, SYS_RANDOM, SYS_RECV,
    SYS_REG_LOOKUP, SYS_REG_REGISTER, SYS_REPLY, SYS_SEND, SYS_SHARE, SYS_SOCK_BIND,
    SYS_SOCK_CLOSE, SYS_SOCK_CONNECT, SYS_SOCK_OPEN, SYS_SOCK_POLL, SYS_SOCK_RECV, SYS_SOCK_SEND,
    SYS_SPAWN, SYS_SPAWN_CMD, SYS_SPAWN_CONFINED, SYS_SYSTEM_SET, SYS_TASK_LIST, SYS_TIME,
    SYS_TRY_SEND, SYS_TTY_READ, SYS_USAGE, TASK_EVENT_BYTES, TASK_RECORD, TaskEvent, USAGE_BUSY_NS,
    USAGE_CPUS, USAGE_MEMORY, USAGE_MEMORY_TOTAL, USAGE_ONLINE,
};

const MAX_TASKS: usize = 32;
const MAX_GATES: usize = 64;
const MAX_MEM: usize = 32;
/// One alarm for each Gate, so there is always room for one more Gate's.
const MAX_ALARMS: usize = MAX_GATES;
/// Largest shared object: 40 MiB, enough for a window that fills a 4096×2304 screen.
const MAX_MEM_PAGES: usize = 10240;
/// Live shared-memory mappings one Task may hold.
const MAX_SHM_MAPS: usize = 16;
/// Small images load under the fixed test mappings; larger ones get a window
/// of their own.
const ELF_MAX: u64 = 24 << 20;
const BIG_ELF_BASE: u64 = USER_BASE + 0x200_0000;
const BIG_ELF_END: u64 = USER_BASE + 0x400_0000;
const AS_VA: u64 = USER_BASE + 0x10_0000;
const MEM_VA: u64 = USER_BASE + 0x20_0000;
/// Private page the M14 T9 security test maps only in its victim Task; the
/// attacker Task reads the same virtual address and must fault.
const SEC_VA: u64 = USER_BASE + 0x28_0000;
/// Kernel higher-half address the M14 T9 attacker Task tries to read.
const SEC_KERNEL_VA: u64 = 0xffff_8000_0000_0000;
const _: () = assert!(MEM_VA > AS_VA && STACK_GUARD > MEM_VA);
const _: () = assert!(SEC_VA > MEM_VA && SEC_VA + zelqa_paging::PAGE_4K < STACK_GUARD);
/// Lowest guard page of the randomized user stack window. The guard page moves
/// up to `STACK_SLIDE_PAGES - 1` pages (64 page-aligned slots) and the 512 KiB
/// stack stays below the heap window (M14 T6).
const STACK_GUARD: u64 = USER_BASE + 0x30_0000;
const STACK_SLIDE_PAGES: u64 = 64;
const USER_STACK: u64 = 512 * 1024;
/// The most a program may ask for: the apps run the scripts of web pages, which call each
/// other deeply.
const MOST_STACK: u64 = 4 * 1024 * 1024;
const _: () = assert!(
    STACK_GUARD + STACK_SLIDE_PAGES * PAGE_4K + PAGE_4K + MOST_STACK
        <= crate::devices::EXTRA_VA_BASE
);
const BENCH_TRIPS: u32 = 100;
/// The median round trip must stay under this limit (D11/M5). Measured under
/// TCG at about 55–70 µs per trip; a single host stall only affects one
/// sample, while a genuinely spinning call path moves the median above the
/// limit.
const BENCH_MAX_NS: u64 = 200_000;

/// M14 T10: syscalls each fuzz Task sends before it reports completion.
const SYSCALL_FUZZ_ITERS: u64 = 1000;

const USER_ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/userland.elf"));
/// The M6 initrd image (`ZELQAIN1`, D81), built by `kernel/build.rs`.
const INITRD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/initrd.img"));
/// Per-Task heap window above the fixed M4 mappings (D82). The base slides up
/// to `HEAP_SLIDE_PAGES` pages so the 8 MiB heap still fits under 16 MiB.
const HEAP_BASE: u64 = USER_BASE + 0xc00_0000;
const HEAP_SLIDE_PAGES: u64 = 1024;
/// Room for the display service's three buffers on a 4096×2304 screen.
/// A web page with scripts may need more.
const HEAP_MAX: u64 = 256 * 1024 * 1024;
const _: () =
    assert!(HEAP_BASE + HEAP_SLIDE_PAGES * PAGE_4K + HEAP_MAX <= USER_BASE + paging::USER_SPAN);
/// Number of Tasks the ASLR test spawns; four makes an accidental all-equal
/// draw negligible while still fitting in the task and weave tables.
const ASLR_TASKS: usize = 4;
const NAME_MAX: usize = 64;
/// Longest command line a child Task can receive (NUL-separated argv).
const CMD_MAX: usize = 192;
/// A zero page for freshly grown heap pages (`SYS_HEAP_GROW` maps zeroed pages).
static ZERO_PAGE: [u8; PAGE_4K as usize] = [0u8; PAGE_4K as usize];

#[derive(Clone, Copy, Debug)]
struct Xfer {
    kind: ObjectKind,
    id: u32,
    rights: Rights,
}

struct KGate {
    live: bool,
    /// Handles, in-flight transfers, registry entries and blocked waiters.
    refs: u32,
    /// Task whose budget was charged, when `charged` is set.
    owner: u32,
    charged: bool,
    inner: Gate<Xfer>,
    recv_waiter: Option<u32>,
    send_waiter: Option<u32>,
    caller: Option<u32>,
    /// The Task that published this Gate as its inbox: others may send, never receive.
    inbox_of: Option<u32>,
    /// That Task has ended. Nobody will ever read what is sent here.
    closed: bool,
    /// The Gate of the same Task that is rung when a message comes here.
    bell: Option<u32>,
}

struct KMem {
    live: bool,
    refs: u32,
    owner: u32,
    charged: bool,
    bytes: u64,
    frames: Vec<u64>,
}

/// One mapping of a shared object into a Task. It holds a reference, so the
/// pages stay allocated until the mapping is gone.
#[derive(Clone, Copy)]
struct ShmMap {
    va: u64,
    mem: u32,
    pages: u64,
}

struct Task {
    live: bool,
    space: usize,
    ledger: Ledger,
    /// Initrd path or a fixed test name; used in logs and crash reports.
    name: &'static str,
    /// Base and next virtual address for `SYS_HEAP_GROW`; the base is random
    /// inside the heap window since M14 T6.
    heap_base: u64,
    heap_end: u64,
    /// Gate object that receives this Task's end event (D85).
    supervisor: Option<u32>,
    /// App manifest permissions; `None` for system and non-sandboxed Tasks (M14 T3).
    sandbox: Option<AppSandbox>,
    /// Set by `SYS_APP_STOP`; handled at the Task's next syscall (M14 T3).
    stop_requested: bool,
    /// Raw file handles the picker minted for this Task and it has not
    /// collected with `SYS_FILE_PICK(0)` yet (M14 T4).
    pending_files: Vec<u64>,
    /// Command line copied from the parent shell (M9 T4).
    cmdline: [u8; CMD_MAX],
    cmdline_len: u16,
    /// The Task that spawned this one, while that Task lives.
    parent: Option<u32>,
    /// The Gate the parent invited this Task to send to, until it asks for it.
    host: Option<u32>,
    /// Whether this Task may list what runs on the machine.
    may_inspect: bool,
    /// Whether this Task may open sockets although it is confined.
    may_net: bool,
    /// What the Task was started with, which tells hosted apps apart.
    arg: u64,
    /// Pages of the framebuffer mapped here, as (address, page count).
    display_map: Option<(u64, u64)>,
    /// Shared-memory mappings made by `SYS_MEM_MAP`.
    shm: Vec<ShmMap>,
    /// User pages mapped into this Task as (virtual address, physical frame).
    /// A zero frame means the page is owned elsewhere (shared memory).
    frames: Vec<(u64, u64)>,
}

struct M6Score {
    c_ok: bool,
    c_status: Option<u32>,
    rust_ok: bool,
    rust_status: Option<u32>,
    svc_start: bool,
    svc_restarted: bool,
    hearth_restarted: bool,
    hearth_report: bool,
    crash: bool,
    crash_pc: u64,
    spawns: u32,
    hearth_exited: bool,
    bad: bool,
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
    PipeRead {
        pipe: u64,
        buf: u64,
        cap: u64,
    },
}

struct Score {
    bad: bool,
    elf_ok: bool,
    as_ok: u32,
    ipc_ok: bool,
    reg_ok: bool,
    denied_ok: bool,
    denied_recv: bool,
    denied_reply: bool,
    denied_grant: bool,
    denied_close: bool,
    denied_reg: bool,
    denied_noread: bool,
    grant_kept: bool,
    denied_hits: u32,
    copy_ok: bool,
    copy_b_ok: bool,
    keep_recv: bool,
    keep_busy: bool,
    call_ok: bool,
    call_busy: bool,
    call_second_busy: bool,
    drop_ok: bool,
    drop_b_ok: bool,
    life_ok: bool,
    fp_ok: u32,
    mem_ok: bool,
    mlife_a: bool,
    room_ok: bool,
    display_ok: bool,
    usage_ok: bool,
    mlife_b: bool,
    mlife_frames: u64,
    map_denied_ok: bool,
    xfer_a: bool,
    xfer_b: bool,
    bench_ok: bool,
    bench_trips: u32,
    bench_ns: u64,
    bench_start: u64,
    bench_last: u64,
    bench_median_ns: u64,
    bench_max_ns: u64,
    bench_samples: [u64; BENCH_TRIPS as usize],
    woke_ok: bool,
    idle_seen: bool,
    /// M7: driver block I/O succeeded, a restarted driver succeeded, and Hearth
    /// logged the restart.
    dev_block: bool,
    dev_crash: bool,
    dev_restart: bool,
    dev_restarted: bool,
    dev_net: bool,
    dev_gpu: bool,
    dev_input: bool,
    dev_xhci: bool,
    xhci_hid: bool,
    xhci_storage: bool,
    nvme_ok: bool,
    ahci_ok: bool,
    e1000e_ok: bool,
    hda_ok: bool,
    audio_ok: bool,
    /// M19 T2: the POSIX test program reported `posix-ok`.
    posix_ok: bool,
    posix_status: Option<u32>,
    /// M19 T3: the SDK template program reported `sdk-app-ok`.
    sdk_ok: bool,
    sdk_status: Option<u32>,
    /// M19 T5: the WASI demo guest reported `wasm-ok`.
    wasm_ok: bool,
    wasm_status: Option<u32>,
    /// M19 T7: the ported C programs reported `ports-ok`.
    ports_ok: bool,
    ports_status: Option<u32>,
    fs_ok: bool,
    unix_ok: bool,
    system_ok: bool,
    uninstall_ok: bool,
    install_format: bool,
    install_first: bool,
    install_update: bool,
    install_ok: bool,
    update_install_ok: bool,
    update_applied: bool,
    update_confirm_ok: bool,
    update_confirmed: bool,
    update_broken: bool,
    update_rollback: bool,
    update_rolled_back: bool,
    recovery_prepared: bool,
    recovery_ok: bool,
    recovery_mode_seen: bool,
    recovery_reinstalled: bool,
    install_boot_ok: bool,
    ab_boot_ok: bool,
    install_userdata: bool,
    recovery_flag_prepared: bool,
    recovery_flag_ok: bool,
    recovery_listed: bool,
    recovery_booted: bool,
    /// M13: network acceptance evidence, one flag per QEMU test.
    net_dhcp: bool,
    net_dns: bool,
    net_http: bool,
    net_tls: bool,
    net_stress: bool,
    /// M9 T4: child Tasks spawned for commands, pipes created and interactive TTY input.
    unix_children: u32,
    unix_pipes: u32,
    tty_ok: bool,
    tty_child_ok: bool,
    /// M14 T3/T4: app test markers seen (bit per marker) and File objects
    /// released when an app Task exited with handles still open.
    app_seen: u64,
    app_files_released: u32,
    /// M14 T5: `SYS_RANDOM` test program reported `rng-ok`.
    rng_ok: bool,
    /// M14 T6: one sample per ASLR test Task (user-observed code, stack, heap).
    aslr: [AslrSample; ASLR_TASKS],
    /// M14 T7: bit per W^X Task killed for a page fault (code, data, stack).
    wx_killed: u32,
    /// M14 T9: security markers, normal exits (bit per Task) and kill bits
    /// (other Task's space, kernel address, code write, data execute).
    sec_victim_ok: bool,
    sec_handles_ok: bool,
    sec_exits: u32,
    sec_killed: u32,
    /// M14 T10: fuzz tasks completed (bit per Task), clean exits (bit per
    /// Task), syscall count and killed Tasks.
    fuzz_done: u32,
    fuzz_exited: u32,
    fuzz_calls: u64,
    fuzz_killed: u32,
    phase: Phase,
    bench_gate: Option<u32>,
    /// Gate and handle for the Weave the idle loop spawns.
    wake_gate: u64,
    wake_ready: bool,
    m6: M6Score,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    None,
    WifiPage,
    Elf,
    Tasks,
    Ipc,
    Rights,
    Bench,
    Mem,
    MemLife,
    Room,
    Display,
    DisplayRestart,
    Reader,
    Usage,
    Xfer,
    Fp,
    Guard,
    Idle,
    Copy,
    Keep,
    Call,
    Life,
    Drop,
    /// M6: the C program writes `c-ok` and exits with status 0.
    M6C,
    /// M6: the Rust program writes `rust-ok` and exits with status 0.
    M6Rust,
    /// M6: Hearth reports a crash and restarts the demo service.
    M6Hearth,
    // M7: the virtio-blk driver writes and reads a sector on a QEMU disk.
    DriverBlock,
    // M7: the driver exits after I/O, Hearth restarts it and I/O works again.
    DriverRestart,
    // M7: the virtio-net driver completes an ARP request and answer exchange.
    DriverNet,
    // M7: the virtio-gpu driver queries the display and flushes a resource.
    DriverGpu,
    // M7: the virtio-input driver receives a key event and mouse movement.
    DriverInput,
    /// M17 T3: the xHCI driver brings up a QEMU controller and resets a port.
    Xhci,
    /// M17 T4: xHCI HID keyboard and mouse receive injected QMP input.
    XhciHid,
    /// M17 T5: xHCI USB mass storage writes and reads a sector.
    XhciStorage,
    /// M17 T6: the NVMe driver identifies the controller and reads/writes a sector.
    Nvme,
    /// M17 T7: the AHCI driver sets up a port and reads/writes a sector.
    Ahci,
    /// M17 T8: the e1000e driver exchanges ARP and ICMP with the host network.
    E1000e,
    /// M17 T9: the HD Audio driver programs a tone and completes stream periods.
    Hda,
    /// M19 T2: the POSIX C library test program runs and exits with status 0.
    Posix,
    /// M19 T3: the SDK app template runs and exits with status 0.
    SdkApp,
    /// M19 T5: the WASI demo guest runs through zelqa-wasm and exits 0.
    Wasm,
    /// M19 T7: the ported sbase programs run under pipes and match stdout.
    Ports,
    /// M18 T5: the audio service mixes a WAV and two tones through the driver.
    Audio,
    FsTest,
    Unix,
    /// M13: DHCPv4 lease obtained through the virtio-net frame pump.
    NetDhcp,
    /// M13: DNS query answered by the host test server.
    NetDns,
    /// M13: HTTP/1.1 exchange with the host test server.
    NetHttp,
    /// M13: TLS 1.3 handshake and HTTPS exchange with the host test server.
    NetTls,
    /// M13: TCP bulk transfer stress against the host test server.
    NetStress,
    /// M14: signed app packages, sandbox rights and picked files.
    AppTest,
    /// M16 T8: uninstall leaves zero files, and no telemetry or account exists.
    Uninstall,
    /// M14: `SYS_RANDOM` returns fresh bytes.
    Rng,
    /// M14: user-observed ELF, stack and heap addresses differ between spawns.
    Aslr,
    /// M14: write to code and execute from data or stack fault per Task.
    Wx,
    /// M14 T9: escape attempts are rejected and the system stays alive.
    Security,
    /// M14 T10: deterministic syscall fuzzer from several Tasks.
    SysFuzz,
    /// M15 T4: read-only `/system` view from a ZELSYS1 slot.
    SystemTest,
    /// M15 T5: installer formats an A/B disk and writes an update.
    InstallTest,
    /// M15 T6/T7: fresh install, healthy update, confirmation, broken update
    /// and automatic rollback.
    UpdateInstall,
    UpdateApply,
    UpdateConfirm,
    UpdateBreak,
    UpdateBoot,
    RecoveryPrepare,
    RecoveryTest,
    InstallBoot,
    AbBoot,
    RecoveryFlagPrepare,
    RecoveryFlagTest,
}

#[derive(Clone, Copy)]
struct AslrSample {
    seen: bool,
    code: u64,
    stack: u64,
    heap: u64,
    /// Stack top the kernel gave this Task, and its randomized heap base.
    sp: u64,
    heap_base: u64,
}

const ASLR_EMPTY: AslrSample = AslrSample {
    seen: false,
    code: 0,
    stack: 0,
    heap: 0,
    sp: 0,
    heap_base: 0,
};

/// Every marker the app test must print (bits 0..=40).
const APP_MARKERS: &[(&str, u32)] = &[
    ("app-list-ok", 0),
    ("app-unsigned-denied-ok", 1),
    ("app-badsig-denied-ok", 2),
    ("app-tampered-denied-ok", 3),
    ("app-missing-ok", 4),
    ("app-revoke-ok", 5),
    ("app-limited-exit-ok", 6),
    ("app-trusted-exit-ok", 7),
    ("app-stop-ok", 8),
    ("app-stop-exit-ok", 9),
    ("app-test-ok", 10),
    ("app-spinner-start", 11),
    ("app-net-denied-ok", 12),
    ("app-dev-denied-ok", 13),
    ("app-launch-denied-ok", 14),
    ("app-pick-denied-ok", 15),
    ("app-lookup-denied-ok", 16),
    ("app-register-denied-ok", 17),
    ("app-spawn-denied-ok", 18),
    ("app-public-read-ok", 19),
    ("app-secret-denied-ok", 20),
    ("app-open-denied-ok", 21),
    ("app-out-write-ok", 22),
    ("app-write-denied-ok", 23),
    ("app-stat-denied-ok", 24),
    ("app-picked-read-ok", 25),
    ("app-picked-write-ok", 26),
    ("app-readonly-read-ok", 27),
    ("app-readonly-write-denied-ok", 28),
    ("app-expire-ok", 29),
    ("app-revoked-ok", 30),
    ("app-cleanup-ok", 31),
    ("app-limited-ok", 32),
    ("app-net-allowed-ok", 33),
    ("app-dev-allowed-ok", 34),
    ("app-lookup-allowed-ok", 35),
    ("app-trusted-no-launch-ok", 36),
    ("app-trusted-no-pick-ok", 37),
    ("app-trusted-ok", 38),
    ("app-reuse-grant-ok", 39),
    ("app-tty-denied-ok", 40),
];
const APP_ALL: u64 = (1u64 << 41) - 1;

fn app_marker(line: &str) -> Option<u64> {
    for &(name, bit) in APP_MARKERS {
        if name == line {
            return Some(1u64 << bit);
        }
    }
    None
}

pub(crate) struct World {
    tasks: [Task; MAX_TASKS],
    gates: [KGate; MAX_GATES],
    mems: [KMem; MAX_MEM],
    registry: Registry<Xfer>,
    /// Gates that get an message at a time (`time::now`).
    alarms: [Option<(u32, u64)>; MAX_ALARMS],
    waiting: [Option<Wait>; zelqa_sched::MAX_WEAVES],
    score: Score,
    initrd: Option<zelqa_initrd::Archive<'static>>,
    /// The folders confined Tasks have been given, each kept once.
    folders: Vec<&'static str>,
    /// Address spaces of Tasks that ended; freed after the next Task activates.
    dead_spaces: Vec<(usize, Vec<(u64, u64)>)>,
}

/// What the scheduler should do with the Weave that made the syscall.
pub enum Outcome {
    Done(u64),
    /// The Weave is blocked. `wake` lists Weaves to make ready.
    Block,
    /// A new Task and Weave are ready; spawn the Weave after the IPC lock is
    /// dropped, then return `task_id` as the syscall result (D82).
    Spawn(Born, u64),
}

#[derive(Clone, Copy)]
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
            name: "",
            heap_base: 0,
            heap_end: 0,
            supervisor: None,
            sandbox: None,
            stop_requested: false,
            pending_files: Vec::new(),
            cmdline: [0; CMD_MAX],
            cmdline_len: 0,
            parent: None,
            host: None,
            may_inspect: false,
            may_net: false,
            arg: 0,
            display_map: None,
            shm: Vec::new(),
            frames: Vec::new(),
        };
        const GATE: KGate = KGate {
            live: false,
            refs: 0,
            owner: 0,
            charged: false,
            inner: Gate::new(),
            recv_waiter: None,
            send_waiter: None,
            caller: None,
            inbox_of: None,
            closed: false,
            bell: None,
        };
        const MEM: KMem = KMem {
            live: false,
            refs: 0,
            owner: 0,
            charged: false,
            bytes: 0,
            frames: Vec::new(),
        };
        Self {
            tasks: [TASK; MAX_TASKS],
            gates: [GATE; MAX_GATES],
            mems: [MEM; MAX_MEM],
            registry: Registry::new(),
            alarms: [None; MAX_ALARMS],
            waiting: [None; zelqa_sched::MAX_WEAVES],
            score: Score {
                bad: false,
                elf_ok: false,
                as_ok: 0,
                ipc_ok: false,
                reg_ok: false,
                denied_ok: false,
                denied_recv: false,
                denied_reply: false,
                denied_grant: false,
                denied_close: false,
                denied_reg: false,
                denied_noread: false,
                grant_kept: false,
                denied_hits: 0,
                copy_ok: false,
                copy_b_ok: false,
                keep_recv: false,
                keep_busy: false,
                call_ok: false,
                call_busy: false,
                call_second_busy: false,
                drop_ok: false,
                drop_b_ok: false,
                life_ok: false,
                fp_ok: 0,
                mem_ok: false,
                mlife_a: false,
                room_ok: false,
                display_ok: false,
                usage_ok: false,
                mlife_b: false,
                mlife_frames: 0,
                map_denied_ok: false,
                xfer_a: false,
                xfer_b: false,
                bench_ok: false,
                bench_trips: 0,
                bench_ns: 0,
                bench_start: 0,
                bench_last: 0,
                bench_median_ns: 0,
                bench_max_ns: 0,
                bench_samples: [0; BENCH_TRIPS as usize],
                woke_ok: false,
                idle_seen: false,
                dev_block: false,
                dev_crash: false,
                dev_restart: false,
                dev_restarted: false,
                dev_net: false,
                dev_gpu: false,
                dev_input: false,
                dev_xhci: false,
                xhci_hid: false,
                xhci_storage: false,
                nvme_ok: false,
                ahci_ok: false,
                e1000e_ok: false,
                hda_ok: false,
                audio_ok: false,
                posix_ok: false,
                posix_status: None,
                sdk_ok: false,
                sdk_status: None,
                wasm_ok: false,
                wasm_status: None,
                ports_ok: false,
                ports_status: None,
                fs_ok: false,
                unix_ok: false,
                system_ok: false,
                uninstall_ok: false,
                install_format: false,
                install_first: false,
                install_update: false,
                install_ok: false,
                update_install_ok: false,
                update_applied: false,
                update_confirm_ok: false,
                update_confirmed: false,
                update_broken: false,
                update_rollback: false,
                update_rolled_back: false,
                recovery_prepared: false,
                recovery_ok: false,
                recovery_mode_seen: false,
                recovery_reinstalled: false,
                install_boot_ok: false,
                ab_boot_ok: false,
                install_userdata: false,
                recovery_flag_prepared: false,
                recovery_flag_ok: false,
                recovery_listed: false,
                recovery_booted: false,
                net_dhcp: false,
                net_dns: false,
                net_http: false,
                net_tls: false,
                net_stress: false,
                unix_children: 0,
                unix_pipes: 0,
                tty_ok: false,
                tty_child_ok: false,
                app_seen: 0,
                app_files_released: 0,
                rng_ok: false,
                aslr: [ASLR_EMPTY; ASLR_TASKS],
                wx_killed: 0,
                sec_victim_ok: false,
                sec_handles_ok: false,
                sec_exits: 0,
                sec_killed: 0,
                fuzz_done: 0,
                fuzz_exited: 0,
                fuzz_calls: 0,
                fuzz_killed: 0,
                phase: Phase::None,
                bench_gate: None,
                wake_gate: 0,
                wake_ready: false,
                m6: M6Score {
                    c_ok: false,
                    c_status: None,
                    rust_ok: false,
                    rust_status: None,
                    svc_start: false,
                    svc_restarted: false,
                    hearth_restarted: false,
                    hearth_report: false,
                    crash: false,
                    crash_pc: 0,
                    spawns: 0,
                    hearth_exited: false,
                    bad: false,
                },
            },
            initrd: None,
            folders: Vec::new(),
            dead_spaces: Vec::new(),
        }
    }
}

/// Parses the embedded initrd once and keeps it in the World (D81).
fn ensure_initrd(world: &mut World) -> Result<(), &'static str> {
    if world.initrd.is_some() {
        return Ok(());
    }
    let archive =
        zelqa_initrd::Archive::parse(INITRD).map_err(|_| "the initrd image is malformed")?;
    world.initrd = Some(archive);
    Ok(())
}

/// Parses the initrd before a test measures its memory baseline (M14 T10).
pub fn prepare_initrd() -> Result<(), &'static str> {
    let mut w = IPC.lock();
    ensure_initrd(&mut w)
}

static IPC: IrqSpinLock<World> = IrqSpinLock::new(World::empty());
/// True from `setup_sysfuzz` onward, so blocking syscall paths return an error
/// instead of sleeping forever and the syscall hook counts fuzz calls cheaply.
static FUZZ_PHASE: AtomicBool = AtomicBool::new(false);

/// True while the syscall fuzzer is running.
pub fn sysfuzz_active() -> bool {
    FUZZ_PHASE.load(Ordering::Relaxed)
}

/// Counts one syscall made during the fuzz test (M14 T10).
pub fn note_fuzz_call() {
    if !sysfuzz_active() {
        return;
    }
    let mut w = IPC.lock();
    if w.score.phase == Phase::SysFuzz {
        w.score.fuzz_calls = w.score.fuzz_calls.saturating_add(1);
    }
}

/// `(calls, killed Tasks)` observed by the syscall fuzzer.
pub fn sysfuzz_stats() -> (u64, u32) {
    let w = IPC.lock();
    (w.score.fuzz_calls, w.score.fuzz_killed)
}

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
    let heap_slide = crate::rng::next_u64() % (HEAP_SLIDE_PAGES + 1);
    let heap_base = HEAP_BASE + heap_slide * PAGE_4K;
    world.tasks[id] = Task {
        live: true,
        space,
        ledger: Ledger::new(),
        name: "",
        heap_base,
        heap_end: heap_base,
        supervisor: None,
        sandbox: None,
        stop_requested: false,
        pending_files: Vec::new(),
        cmdline: [0; CMD_MAX],
        cmdline_len: 0,
        parent: None,
        host: None,
        display_map: None,
        may_inspect: false,
        may_net: false,
        arg: 0,
        shm: Vec::new(),
        frames: Vec::new(),
    };
    crate::weave::forget_task_time(id);
    Ok(id as u32)
}

/// Marks a Task that failed to spawn as dead and queues its address space for reaping.
fn abandon_task(world: &mut World, task: u32) {
    let frames = core::mem::take(&mut world.tasks[task as usize].frames);
    let space = world.tasks[task as usize].space;
    world.tasks[task as usize].live = false;
    world.dead_spaces.push((space, frames));
}

fn load_elf_bytes(world: &mut World, task: u32, bytes: &[u8]) -> Result<u64, &'static str> {
    let elf = Elf::parse(bytes, machine()).map_err(|_| "user ELF was refused")?;
    if elf.image_size() > ELF_MAX || elf.image_size() == 0 {
        return Err("user ELF is larger than the reserved window");
    }
    let space = world.tasks[task as usize].space;
    // M14 T6: slide the ELF image inside [USER_BASE, AS_VA). The image is page
    // aligned and always fits below `AS_VA`, so it cannot collide with the fixed
    // M4 test mappings or the randomized stack/heap windows.
    let (window, end) = if elf.image_size() <= AS_VA - USER_BASE {
        (USER_BASE, AS_VA)
    } else {
        (BIG_ELF_BASE, BIG_ELF_END)
    };
    let max_slide_pages = (end - window - elf.image_size()) / PAGE_4K;
    let slide = crate::rng::next_u64() % (max_slide_pages + 1);
    let load_base = window + slide * PAGE_4K;
    let mut buf = alloc::vec![0u8; elf.image_size() as usize];
    let loaded = elf
        .load_into(&mut buf, load_base)
        .map_err(|_| "user ELF did not load")?;
    let pages = (elf.image_size() / PAGE_4K) as usize;
    for i in 0..pages {
        let va = load_base + i as u64 * PAGE_4K;
        let Some(flags) = flags_for_page(&elf, va, load_base)? else {
            continue;
        };
        let pa = crate::memory::alloc_raw_frame().ok_or("no frame for the user ELF")?;
        let start = i * PAGE_4K as usize;
        let end = start + PAGE_4K as usize;
        paging::write_phys(pa, &buf[start..end])?;
        paging::map_user_space(space, va, pa, PAGE_4K, flags)?;
        world.tasks[task as usize].frames.push((va, pa));
    }
    Ok(loaded.entry)
}

/// Flags for a page that overlaps any `PT_LOAD`. A page is mapped when the segment
/// starts in the middle of it (the entry point often does); a page that is both
/// writable and executable is refused.
fn flags_for_page(elf: &Elf<'_>, va: u64, load_base: u64) -> Result<Option<Flags>, &'static str> {
    let link = elf.image_base() + (va - load_base);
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
            if seg.flags & zelqa_elf::pt::FLAG_X != 0 {
                exec = true;
            }
            if seg.flags & zelqa_elf::pt::FLAG_W != 0 {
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

/// How large a stack the program asks for, as its linker has noted it, in whole pages.
fn stack_of(bytes: &[u8]) -> u64 {
    let asked = Elf::parse(bytes, machine()).ok().and_then(|elf| {
        let mut notes = elf.segments().filter(|s| s.kind == pt::STACK);
        notes.next().map(|s| s.memsz)
    });
    let asked = asked.unwrap_or(0).clamp(USER_STACK, MOST_STACK);
    asked.div_ceil(PAGE_4K) * PAGE_4K
}

fn map_stack(world: &mut World, task: u32, size: u64) -> Result<u64, &'static str> {
    let space = world.tasks[task as usize].space;
    // M14 T6: choose the guard page inside a 64-page window; the stack height
    // changes with it and the page directly below the stack stays unmapped.
    let slide = crate::rng::next_u64() % STACK_SLIDE_PAGES;
    let guard = STACK_GUARD + slide * PAGE_4K;
    let base = guard + PAGE_4K;
    for off in (0..size).step_by(PAGE_4K as usize) {
        let pa = crate::memory::alloc_raw_frame().ok_or("no frame for a user stack")?;
        paging::map_user_space(space, base + off, pa, PAGE_4K, Flags::USER_DATA)?;
        world.tasks[task as usize].frames.push((base + off, pa));
    }
    // The chosen guard page stays unmapped: a store below the stack faults.
    if paging::space_mapped(space, guard) {
        return Err("the user stack guard page is mapped");
    }
    Ok(base + size)
}

fn map_page(world: &mut World, task: u32, va: u64) -> Result<(), &'static str> {
    let space = world.tasks[task as usize].space;
    let pa = crate::memory::alloc_raw_frame().ok_or("no frame for a user page")?;
    paging::map_user_space(space, va, pa, PAGE_4K, Flags::USER_DATA)?;
    world.tasks[task as usize].frames.push((va, pa));
    Ok(())
}

fn alloc_gate(world: &mut World) -> Result<u32, &'static str> {
    let id = world
        .gates
        .iter()
        .position(|g| !g.live)
        .ok_or("no free gate")?;
    world.gates[id] = KGate {
        live: true,
        refs: 0,
        owner: 0,
        charged: false,
        inner: Gate::new(),
        recv_waiter: None,
        send_waiter: None,
        caller: None,
        inbox_of: None,
        closed: false,
        bell: None,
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
    let mut frames = Vec::with_capacity(pages);
    for _ in 0..pages {
        let Some(pa) = crate::memory::alloc_raw_frame() else {
            free_frames(&frames);
            return Err("no frame for shared memory");
        };
        frames.push(pa);
    }
    world.mems[id] = KMem {
        live: true,
        refs: 0,
        owner: 0,
        charged: false,
        bytes: (pages as u64).saturating_mul(PAGE_4K),
        frames,
    };
    Ok(id as u32)
}

fn free_frames(frames: &[u64]) {
    for &pa in frames {
        crate::memory::free_raw_frame(pa);
    }
}

/// A new handle. The object gains one reference.
fn mint(world: &mut World, task: u32, object: ObjectId, bits: u32) -> Result<u64, &'static str> {
    let raw =
        mint_adopt(world, task, object, rights(bits)).map_err(|_| "ledger refused a handle")?;
    retain(world, object.kind, object.id);
    Ok(raw)
}

/// A handle that adopts a reference the caller already holds (a transfer).
fn mint_adopt(world: &mut World, task: u32, object: ObjectId, have: Rights) -> Result<u64, u64> {
    world.tasks[task as usize]
        .ledger
        .mint(object, have)
        .map(|h| h.raw())
        .map_err(ledger_err)
}

fn retain(world: &mut World, kind: ObjectKind, id: u32) {
    match kind {
        ObjectKind::Gate => {
            world.gates[id as usize].refs = world.gates[id as usize].refs.saturating_add(1)
        }
        ObjectKind::Memory => {
            world.mems[id as usize].refs = world.mems[id as usize].refs.saturating_add(1)
        }
        // Device ownership is tracked by the device table, not by a refcount.
        ObjectKind::Device => {}
        // Sockets are owned by the Task socket table (see crate::net).
        ObjectKind::Socket => {}
        // There is one screen; who has it mapped is tracked in the World.
        ObjectKind::Display => {}
        // A picked-file grant is one handle and one object; no refcount.
        ObjectKind::File => {}
    }
}

fn release(world: &mut World, kind: ObjectKind, id: u32) {
    match kind {
        ObjectKind::Gate => {
            let g = &mut world.gates[id as usize];
            if g.refs == 0 {
                return;
            }
            g.refs -= 1;
            if g.refs == 0 {
                let owner = g.owner;
                let charged = g.charged;
                g.live = false;
                g.inner = Gate::new();
                g.caller = None;
                g.recv_waiter = None;
                g.send_waiter = None;
                g.charged = false;
                g.bell = None;
                set_alarm(world, id, None);
                for other in &mut world.gates {
                    if other.bell == Some(id) {
                        other.bell = None;
                    }
                }
                if charged
                    && let Some(task) = world.tasks.get_mut(owner as usize).filter(|t| t.live)
                {
                    task.ledger.refund_gate();
                }
            }
        }
        ObjectKind::Memory => {
            let m = &mut world.mems[id as usize];
            if m.refs == 0 {
                return;
            }
            m.refs -= 1;
            if m.refs == 0 {
                let owner = m.owner;
                let charged = m.charged;
                let bytes = m.bytes;
                free_frames(&core::mem::take(&mut m.frames));
                m.live = false;
                m.bytes = 0;
                m.charged = false;
                if charged
                    && let Some(task) = world.tasks.get_mut(owner as usize).filter(|t| t.live)
                {
                    task.ledger.refund_memory(bytes);
                }
            }
        }
        // Closing the last device handle drops ownership and the IRQ binding.
        ObjectKind::Device => {
            if let Some(owner) = devices::owner(id as usize)
                && let Some(space) = world
                    .tasks
                    .get(owner as usize)
                    .filter(|t| t.live)
                    .map(|t| t.space)
            {
                devices::unmap_windows(owner, space, id as usize);
            }
            if let Some(gate) = devices::release_device(id as usize) {
                release(world, ObjectKind::Gate, gate);
            }
        }
        // Closing a socket handle closes the socket and flushes its FIN/RST.
        ObjectKind::Socket => crate::net::close_socket_object(id),
        ObjectKind::Display => {}
        // Closing a file grant frees its slot and drops the stored path.
        ObjectKind::File => {
            files::release(id);
        }
    }
}

fn release_message(world: &mut World, message: Option<Message<Xfer>>) {
    let Some(message) = message else {
        return;
    };
    if let Some(extra) = message.extra {
        release(world, extra.kind, extra.id);
    }
}

fn restore_xfer(world: &mut World, task: u32, extra: Option<Xfer>) {
    let Some(extra) = extra else {
        return;
    };
    let object = ObjectId {
        kind: extra.kind,
        id: extra.id,
    };
    if world.tasks.get(task as usize).filter(|t| t.live).is_none()
        || mint_adopt(world, task, object, extra.rights).is_err()
    {
        release(world, extra.kind, extra.id);
    }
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

fn prepare(world: &mut World, task: u32) -> Result<(u64, u64), &'static str> {
    prepare_bytes(world, task, USER_ELF)
}

fn prepare_bytes(world: &mut World, task: u32, bytes: &[u8]) -> Result<(u64, u64), &'static str> {
    let entry = load_elf_bytes(world, task, bytes)?;
    let sp = map_stack(world, task, stack_of(bytes))?;
    Ok((entry, sp))
}

/// One Task that loads the ELF and writes `elf-ok`.
pub fn setup_elf() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Elf;
    let task = create_task(&mut w)?;
    let (entry, sp) = prepare(&mut w, task)?;
    Ok(born(task, entry, sp, OP_ELF, 0, 0, "elf"))
}

/// Two Tasks, same virtual address, private pages.
pub fn setup_as() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Tasks;
    let mut out = [born(0, 0, 0, 0, 0, 0, ""), born(0, 0, 0, 0, 0, 0, "")];
    for (i, marker) in [1u64, 2].into_iter().enumerate() {
        let task = create_task(&mut w)?;
        let (entry, sp) = prepare(&mut w, task)?;
        map_page(&mut w, task, AS_VA)?;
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
    retain(&mut w, ObjectKind::Gate, to_pong);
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
    retain(&mut w, ObjectKind::Gate, to_ping);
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
    let (ep, sp) = prepare(&mut w, ping)?;
    let (eo, so) = prepare(&mut w, pong)?;
    Ok([
        born(ping, ep, sp, OP_PING, send_h, recv_h, "ping"),
        born(pong, eo, so, OP_PONG, 0, 0, "pong"),
    ])
}

/// Handles that lack Send, Recv, Reply, Grant and Read. The memory handle is
/// stored at [`AS_VA`] because a Weave only receives two argument registers.
pub fn setup_rights() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Rights;
    let task = create_task(&mut w)?;
    let recv_gate = alloc_gate(&mut w)?;
    let send_gate = alloc_gate(&mut w)?;
    let h_recv = mint(
        &mut w,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id: recv_gate,
        },
        RECV,
    )?;
    let h_send = mint(
        &mut w,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id: send_gate,
        },
        SEND,
    )?;
    let mem = alloc_mem(&mut w, 1)?;
    let h_mem = mint(
        &mut w,
        task,
        ObjectId {
            kind: ObjectKind::Memory,
            id: mem,
        },
        MAP | READ | WRITE,
    )?;
    let noread = alloc_mem(&mut w, 1)?;
    w.mems[noread as usize].refs = 1;
    w.registry
        .register(
            b"noread",
            Xfer {
                kind: ObjectKind::Memory,
                id: noread,
                rights: rights(MAP),
            },
        )
        .map_err(|_| "could not register noread")?;
    let space = w.tasks[task as usize].space;
    let pa = crate::memory::alloc_raw_frame().ok_or("no frame for the rights scratch")?;
    paging::write_phys(pa, &h_mem.to_ne_bytes())?;
    paging::map_user_space(space, AS_VA, pa, PAGE_4K, Flags::USER_DATA)?;
    w.tasks[task as usize].frames.push((AS_VA, pa));
    let (entry, sp) = prepare(&mut w, task)?;
    Ok(born(task, entry, sp, OP_DENIED, h_recv, h_send, "denied"))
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
    let (ep, sp) = prepare(&mut w, ping)?;
    let (eo, so) = prepare(&mut w, pong)?;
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
    let (ew, sw) = prepare(&mut w, writer)?;
    let (er, sr) = prepare(&mut w, reader)?;
    let (ed, sd) = prepare(&mut w, denied)?;
    Ok([
        born(writer, ew, sw, OP_MEMW, hw, 0, "memw"),
        born(reader, er, sr, OP_MEMR, hr, 0, "memr"),
        born(denied, ed, sd, OP_MAPDENY, hd, 0, "nomap"),
    ])
}

/// Two Tasks exercise the lifetime of shared mappings (`test=mem-life`).
pub fn setup_mem_life() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::MemLife;
    w.score.mlife_frames = crate::memory::raw_frames();
    let a = create_task(&mut w)?;
    let b = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    let obj = ObjectId {
        kind: ObjectKind::Gate,
        id: gate,
    };
    let ha = mint(&mut w, a, obj, SEND)?;
    let hb = mint(&mut w, b, obj, RECV)?;
    let (ea, sa) = prepare(&mut w, a)?;
    let (eb, sb) = prepare(&mut w, b)?;
    Ok([
        born(a, ea, sa, OP_MLIFE_A, ha, 0, "mlife-a"),
        born(b, eb, sb, OP_MLIFE_B, hb, 0, "mlife-b"),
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
    let (ea, sa) = prepare(&mut w, a)?;
    let (eb, sb) = prepare(&mut w, b)?;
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
        let (entry, sp) = prepare(&mut w, task)?;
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
    let (entry, sp) = prepare(&mut w, task)?;
    // The stack is randomized (M14 T6), so pass this Task's actual guard page.
    let guard = sp - USER_STACK - PAGE_4K;
    Ok(born(task, entry, sp, OP_GUARD, guard, 0, "guard"))
}

/// M14 T6: four Tasks run the same ELF; each reports its own code, stack and
/// heap addresses. The pass condition requires all four inside the documented
/// windows and at least two different values in every window.
pub fn setup_aslr() -> Result<[Born; ASLR_TASKS], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Aslr;
    ensure_initrd(&mut w)?;
    let names = ["aslr-0", "aslr-1", "aslr-2", "aslr-3"];
    let mut out = [born(0, 0, 0, 0, 0, 0, ""); ASLR_TASKS];
    for (role, slot) in out.iter_mut().enumerate() {
        let mut b = initrd_born(&mut w, "system/aslrtest.elf")?;
        b.arg0 = role as u64;
        b.name = names[role];
        let heap_base = w.tasks[b.task as usize].heap_base;
        w.score.aslr[role] = AslrSample {
            seen: false,
            code: 0,
            stack: 0,
            heap: 0,
            sp: b.sp,
            heap_base,
        };
        *slot = b;
    }
    Ok(out)
}

/// M14 T7: three Tasks try the forbidden W^X operations. Each must be killed
/// for a page fault; a normal exit or a success marker fails the test.
pub fn setup_wx() -> Result<[Born; 3], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Wx;
    ensure_initrd(&mut w)?;
    let names = ["wx-code", "wx-data", "wx-stack"];
    let mut out = [born(0, 0, 0, 0, 0, 0, ""); 3];
    for (mode, slot) in out.iter_mut().enumerate() {
        let mut b = initrd_born(&mut w, "system/wxtest.elf")?;
        b.arg0 = mode as u64;
        b.name = names[mode];
        w.tasks[b.task as usize].name = names[mode];
        *slot = b;
    }
    Ok(out)
}

/// M14 T9: Tasks that attempt to escape their sandbox. The victim Task maps
/// `SEC_VA` in its own space, the attacker reads another Task's address, one
/// reads a kernel address, one tries invalid and wrong-rights handles, and two
/// try a code write and a data execute; the kernel must reject each attempt.
pub fn setup_security() -> Result<[Born; 6], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Security;
    ensure_initrd(&mut w)?;
    let names = [
        "sec-victim",
        "sec-other",
        "sec-kernel",
        "sec-handle",
        "sec-code",
        "sec-data",
    ];
    let mut out = [born(0, 0, 0, 0, 0, 0, ""); 6];
    for (mode, slot) in out.iter_mut().enumerate() {
        let mut b = initrd_born(&mut w, "system/security.elf")?;
        b.arg0 = mode as u64;
        b.arg1 = if mode < 2 { SEC_VA } else { 0 };
        b.name = names[mode];
        w.tasks[b.task as usize].name = names[mode];
        let space = w.tasks[b.task as usize].space;
        if mode == 0 {
            map_page(&mut w, b.task, SEC_VA)?;
        } else if paging::space_mapped(space, SEC_VA) {
            return Err("the security attacker inherited the victim page");
        }
        *slot = b;
    }
    Ok(out)
}

/// M14 T10: four fuzz Tasks with fixed seeds run a deterministic stream of
/// arbitrary syscall numbers and arguments while the kernel counts calls and
/// killed Tasks. Blocking waits are disabled in Phase::SysFuzz, and syscalls
/// that could spawn Tasks, mutate the RAM filesystem or create pipes are
/// refused so the run stays bounded and repeatable.
pub fn setup_sysfuzz() -> Result<[Born; 4], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::SysFuzz;
    ensure_initrd(&mut w)?;
    let seeds = [
        0x51f0_0001_7a3c_9e11u64,
        0x51f0_0002_c4d5_2b73u64,
        0x51f0_0003_8e6f_41a9u64,
        0x51f0_0004_b2a7_d0c5u64,
    ];
    let names = ["fuzz-0", "fuzz-1", "fuzz-2", "fuzz-3"];
    let mut out = [born(0, 0, 0, 0, 0, 0, ""); 4];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut b = initrd_born(&mut w, "system/sysfuzz.elf")?;
        b.arg0 = seeds[i];
        b.arg1 = SYSCALL_FUZZ_ITERS;
        b.name = names[i];
        w.tasks[b.task as usize].name = names[i];
        *slot = b;
    }
    FUZZ_PHASE.store(true, Ordering::Release);
    Ok(out)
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
    let (entry, sp) = prepare(&mut w, task)?;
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
    let (entry, sp) = prepare(&mut w, task).ok()?;
    Some(born(task, entry, sp, OP_WAKE, handle, 0, "waker"))
}

/// Recv into a code page and a read-only page must fail without consuming the
/// message, and a later call whose reply buffer is code must return a fault.
pub fn setup_copy() -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Copy;
    let a = create_task(&mut w)?;
    let b = create_task(&mut w)?;
    // The queued `ping` goes on its own gate so copy-b can never consume it
    // while copy-a is testing bad receive buffers: the two Weaves are preempted
    // independently, and a shared gate made the test depend on their order.
    let ping_gate = alloc_gate(&mut w)?;
    let msg = Message::from_slice(b"ping", None).map_err(|_| "copy message")?;
    w.gates[ping_gate as usize]
        .inner
        .send(msg)
        .map_err(|_| "copy queue")?;
    let hp = mint(
        &mut w,
        a,
        ObjectId {
            kind: ObjectKind::Gate,
            id: ping_gate,
        },
        RECV,
    )?;
    let call_gate = alloc_gate(&mut w)?;
    let ha = mint(
        &mut w,
        a,
        ObjectId {
            kind: ObjectKind::Gate,
            id: call_gate,
        },
        SEND,
    )?;
    let hb = mint(
        &mut w,
        b,
        ObjectId {
            kind: ObjectKind::Gate,
            id: call_gate,
        },
        RECV | REPLY,
    )?;
    let (ea, sa) = prepare(&mut w, a)?;
    let (eb, sb) = prepare(&mut w, b)?;
    Ok([
        born(a, ea, sa, OP_COPY, hp, ha, "copy-a"),
        born(b, eb, sb, OP_COPY_B, hb, 0, "copy-b"),
    ])
}

/// A short or read-only receive must leave the message and its capability queued.
/// A send onto a full gate that already has a waiter must leave the handle in place.
pub fn setup_keep() -> Result<[Born; 3], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Keep;
    let recv = create_task(&mut w)?;
    let busy = create_task(&mut w)?;
    let deny = create_task(&mut w)?;
    let gate_msg = alloc_gate(&mut w)?;
    let gate_full = alloc_gate(&mut w)?;
    let mem = alloc_mem(&mut w, 1)?;
    let pa = w.mems[mem as usize].frames[0];
    paging::write_phys(pa, &[0x5A])?;
    w.mems[mem as usize].refs = 1;
    let msg = Message::from_slice(
        b"keep",
        Some(Xfer {
            kind: ObjectKind::Memory,
            id: mem,
            rights: rights(MAP | READ | WRITE),
        }),
    )
    .map_err(|_| "keep message")?;
    w.gates[gate_msg as usize]
        .inner
        .send(msg)
        .map_err(|_| "keep queue")?;
    for _ in 0..4 {
        let filler = Message::from_slice(b"full", None).map_err(|_| "filler")?;
        w.gates[gate_full as usize]
            .inner
            .send(filler)
            .map_err(|_| "could not fill the gate")?;
    }
    let h_recv = mint(
        &mut w,
        recv,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate_msg,
        },
        RECV,
    )?;
    let mem_busy = alloc_mem(&mut w, 1)?;
    let h_busy_gate = mint(
        &mut w,
        busy,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate_full,
        },
        SEND,
    )?;
    let h_busy_mem = mint(
        &mut w,
        busy,
        ObjectId {
            kind: ObjectKind::Memory,
            id: mem_busy,
        },
        MAP | READ | WRITE | GRANT,
    )?;
    let mem_deny = alloc_mem(&mut w, 1)?;
    paging::write_phys(w.mems[mem_deny as usize].frames[0], &[0x11])?;
    let h_deny_gate = mint(
        &mut w,
        deny,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate_full,
        },
        SEND,
    )?;
    let h_deny_mem = mint(
        &mut w,
        deny,
        ObjectId {
            kind: ObjectKind::Memory,
            id: mem_deny,
        },
        MAP | READ | WRITE | GRANT,
    )?;
    let space = w.tasks[deny as usize].space;
    let pa = crate::memory::alloc_raw_frame().ok_or("no frame for the deny scratch")?;
    paging::write_phys(pa, &h_deny_mem.to_ne_bytes())?;
    paging::map_user_space(space, AS_VA, pa, PAGE_4K, Flags::USER_DATA)?;
    w.tasks[deny as usize].frames.push((AS_VA, pa));
    let (er, sr) = prepare(&mut w, recv)?;
    let (eb, sb) = prepare(&mut w, busy)?;
    let (ed, sd) = prepare(&mut w, deny)?;
    Ok([
        born(
            busy,
            eb,
            sb,
            OP_KEEP_BUSY,
            h_busy_gate,
            h_busy_mem,
            "keep-busy",
        ),
        born(deny, ed, sd, OP_KEEP_DENY, h_deny_gate, 0, "keep-deny"),
        born(recv, er, sr, OP_KEEP_RECV, h_recv, 0, "keep-recv"),
    ])
}

/// Proves a killed caller does not stick the gate, and a blocked send that
/// cannot be queued returns an error instead of looking like success.
fn call_msg(byte: u8) -> Message<Xfer> {
    let mut bytes = [0u8; MSG_BYTES];
    bytes[0] = byte;
    Message {
        bytes,
        len: 4,
        extra: None,
        call: false,
    }
}

/// One Weave waits for many Gates by the bell, and a child gets the Gate it was invited to:
/// to send, once, and only from its parent.
fn prove_host() -> Result<(), &'static str> {
    let mut w = IPC.lock();
    let parent = create_task(&mut w)?;
    let child = create_task(&mut w)?;
    let stranger = create_task(&mut w)?;
    w.tasks[child as usize].parent = Some(parent);
    let waits = sys_gate_create(&mut w, parent);
    let hears = sys_gate_create(&mut w, parent);
    let result = (|| {
        if sys_host(&mut w, child) != ERR_NOT_FOUND {
            return Err("a Task had a host before it was invited");
        }
        if sys_bell(&mut w, parent, hears, hears) != ERR_BUSY
            || sys_bell(&mut w, parent, hears, waits) != 0
        {
            return Err("the bell is wrong");
        }
        if sys_invite(&mut w, parent, u64::from(stranger), hears) != ERR_DENIED
            || sys_invite(&mut w, parent, u64::from(child), hears) != 0
        {
            return Err("the wrong Task was invited");
        }
        let given = sys_host(&mut w, child);
        if sys_host(&mut w, child) != ERR_NOT_FOUND
            || gate_index(&w, child, given, RECV) != Err(ERR_DENIED)
            || sys_bell(&mut w, child, given, given) != ERR_DENIED
        {
            return Err("an invited Task got more than the right to send");
        }
        let gate = gate_index(&w, child, given, SEND).map_err(|_| "no host")?;
        let rung = gate_index(&w, parent, waits, RECV).map_err(|_| "no gate")?;
        w.gates[rung].recv_waiter = Some(7);
        let hello = Message {
            bytes: [9; MSG_BYTES],
            len: 3,
            extra: None,
            call: false,
        };
        w.gates[gate].inner.send(hello).map_err(|_| "full")?;
        if ring_bell(&mut w, gate) != Some(7) || w.gates[rung].inner.len() != 1 {
            return Err("the bell did not wake who waited");
        }
        if ring_bell(&mut w, gate).is_some() || w.gates[rung].inner.len() != 1 {
            return Err("the bell rang twice");
        }
        // What a confined Task may reach: its folder, and nothing else at all.
        let own = confinement(&mut w, "/home/A").map_err(|_| "no confinement")?;
        let none = confinement(&mut w, "").map_err(|_| "no confinement")?;
        let shut =
            |s: &AppSandbox, path: &str| !s.allows_path(path, false) && !s.allows_path(path, true);
        if !own.allows_path("/home/A/f", true)
            || !["/home/B", "/home", "/home/Ab", "/", "/system/x"]
                .iter()
                .all(|path| shut(&own, path))
            || !["/home/A", "/", "/home"]
                .iter()
                .all(|path| shut(&none, path))
            || own.allows_socket(0)
            || own.allows_socket(1)
            || own.allows_device(0x1af4, 0x1001)
            || own.allows_lookup("input")
        {
            return Err("a confined Task could reach more than its folder");
        }
        let home = confinement(&mut w, "/home").map_err(|_| "no confinement")?;
        if !home.allows_path("/home/.innstillinger", true)
            || !["/home/.bruker", "/home/.konto"]
                .iter()
                .all(|path| shut(&home, path))
        {
            return Err("a program with the home folder reaches the user's record");
        }
        if [
            "/",
            "/system",
            "/home/../x",
            "/home/a/b",
            "/home/",
            "/homex",
        ]
        .iter()
        .any(|bad| confinement(&mut w, bad).is_ok())
        {
            return Err("a Task could be confined to more than a home folder");
        }
        let copy = sys_share(&mut w, parent, waits);
        if gate_index(&w, parent, copy, RECV) != Err(ERR_DENIED)
            || gate_index(&w, parent, copy, SEND) != Ok(rung)
            || sys_share(&mut w, parent, copy) != ERR_DENIED
            || sys_share(&mut w, child, given) != ERR_DENIED
            || sys_close(&mut w, parent, copy) != 0
        {
            return Err("a shared handle got more than the right to send");
        }
        // The child fills the Gate and ends: its end is still told.
        for _ in 0..3 {
            w.gates[gate].inner.send(hello).map_err(|_| "full")?;
        }
        w.tasks[child as usize].supervisor = Some(gate as u32);
        retain(&mut w, ObjectKind::Gate, gate as u32);
        Ok(gate)
    })();
    drop(w);
    on_task_end(child, EVENT_EXIT, 0, 5, 0, 0);
    let result = result.and_then(|gate| {
        let mut w = IPC.lock();
        let mut last = None;
        while let Ok(m) = w.gates[gate].inner.recv() {
            last = Some(m.len as usize);
        }
        (last == Some(TASK_EVENT_BYTES))
            .then_some(())
            .ok_or("a full Gate hid the end of a Task")
    });
    on_task_end(parent, EVENT_EXIT, 0, 0, 0, 0);
    on_task_end(stranger, EVENT_EXIT, 0, 0, 0, 0);
    reap_ended();
    let w = IPC.lock();
    if w.gates.iter().any(|g| g.live) {
        return Err("a Gate outlived the Tasks that had it");
    }
    result
}

pub fn prove_failures() -> Result<(), &'static str> {
    prove_host()?;
    crate::unix::prove_reuse()?;
    crate::unix::prove_history_bound()?;
    let gate = {
        let mut w = IPC.lock();
        let id = alloc_gate(&mut w)?;
        w.gates[id as usize]
            .inner
            .begin_call(call_msg(1))
            .map_err(|_| "could not start the call")?;
        w.gates[id as usize].caller = Some(3);
        w.waiting[3] = Some(Wait::Call {
            gate: id,
            buf: 0,
            len: 4,
        });
        id
    };
    on_kill(3);
    {
        let w = IPC.lock();
        if w.gates[gate as usize].inner.has_caller() || w.gates[gate as usize].caller.is_some() {
            return Err("a killed caller left the gate busy");
        }
        if !w.gates[gate as usize].inner.is_empty() {
            return Err("a killed caller left its request queued");
        }
    }
    // Four killed callers used to fill the queue, so the next call stayed busy.
    for _ in 0..4 {
        {
            let mut w = IPC.lock();
            w.gates[gate as usize]
                .inner
                .begin_call(call_msg(2))
                .map_err(|_| "killed callers filled the gate")?;
            w.gates[gate as usize].caller = Some(3);
            w.waiting[3] = Some(Wait::Call {
                gate,
                buf: 0,
                len: 4,
            });
        }
        on_kill(3);
    }
    {
        let mut w = IPC.lock();
        if !w.gates[gate as usize].inner.is_empty() {
            return Err("cancelled calls were still queued");
        }
        w.gates[gate as usize]
            .inner
            .begin_call(call_msg(3))
            .map_err(|_| "the gate rejected a call after its callers were killed")?;
        w.gates[gate as usize].inner.cancel_call();
        w.gates[gate as usize].caller = None;
        prove_map_rollback(&mut w)?;
    }
    prove_reused_call_slot()?;
    prove_failed_reply_is_released()?;
    prove_no_stale_refund()?;
    prove_screen_cannot_be_published()?;
    prove_inbox()?;
    prove_late_completion_keeps_waiters()?;
    let (task, mem) = {
        let mut w = IPC.lock();
        let task = create_task(&mut w)?;
        let mem = alloc_mem(&mut w, 1)?;
        w.mems[mem as usize].refs = 1;
        let g = alloc_gate(&mut w)?;
        for _ in 0..4 {
            let msg = Message {
                bytes: [0; MSG_BYTES],
                len: 1,
                extra: None,
                call: false,
            };
            w.gates[g as usize]
                .inner
                .send(msg)
                .map_err(|_| "could not fill the gate")?;
        }
        w.gates[g as usize].refs = 1;
        w.waiting[2] = Some(Wait::Send {
            gate: g,
            msg_len: 1,
            msg: [0; MSG_BYTES],
            extra: Some(Xfer {
                kind: ObjectKind::Memory,
                id: mem,
                rights: rights(MAP | READ | WRITE),
            }),
        });
        (task, mem)
    };
    let rc = {
        let mut w = IPC.lock();
        let wait = w.waiting[2].take().ok_or("the blocked send was missing")?;
        let mut wakes = [None; zelqa_sched::MAX_WEAVES];
        let mut nw = 0;
        finish_wait(&mut w, task, 2, wait, &mut wakes, &mut nw)
    };
    if rc != Some(ERR_BUSY) {
        return Err("a blocked send resumed as success");
    }
    let w = IPC.lock();
    let object = ObjectId {
        kind: ObjectKind::Memory,
        id: mem,
    };
    if !w.mems[mem as usize].live || w.mems[mem as usize].refs == 0 {
        return Err("a failed send freed the transferred object instead of restoring it");
    }
    if !w.tasks[task as usize].ledger.names(object) {
        return Err("a failed send did not restore the capability to the sender");
    }
    Ok(())
}

/// An object that outlives its creator must not be refunded to the Task that
/// later takes the creator's slot.
fn prove_no_stale_refund() -> Result<(), &'static str> {
    let mut w = IPC.lock();
    let first = create_task(&mut w)?;
    let holder = create_task(&mut w)?;
    let made = sys_mem_create(&mut w, first, 1);
    let (object, _) = w.tasks[first as usize]
        .ledger
        .lookup(Handle::from_raw(made), rights(MAP))
        .map_err(|_| "could not create the shared object")?;
    let held = mint(&mut w, holder, object, MAP | READ)?;
    drop(w);
    on_task_end(first, EVENT_EXIT, 0, 0, 0, 0);
    let mut w = IPC.lock();
    let next = create_task(&mut w)?;
    if next != first {
        return Err("the ended Task's slot was not reused");
    }
    if sys_mem_create(&mut w, next, 1) >= ERR_TOO_BIG {
        return Err("could not create the second object");
    }
    if sys_close(&mut w, holder, held) != 0 {
        return Err("could not close the last handle");
    }
    if w.tasks[next as usize].ledger.memory_bytes() != PAGE_4K {
        return Err("an old object was refunded to the new Task in its slot");
    }
    drop(w);
    on_task_end(next, EVENT_EXIT, 0, 0, 0, 0);
    on_task_end(holder, EVENT_EXIT, 0, 0, 0, 0);
    Ok(())
}

/// Publishing the display handle would hand the screen to whoever looks the
/// name up.
fn prove_screen_cannot_be_published() -> Result<(), &'static str> {
    let mut w = IPC.lock();
    let task = create_task(&mut w)?;
    give_screen(&mut w, task)?;
    let object = ObjectId {
        kind: ObjectKind::Display,
        id: 0,
    };
    let handle = mint(&mut w, task, object, MAP | GRANT)?;
    let name_va = MEM_VA;
    let space = w.tasks[task as usize].space;
    let page = crate::memory::alloc_raw_frame().ok_or("no frame for the name")?;
    paging::write_phys(page, b"screen")?;
    paging::map_user_space(space, name_va, page, PAGE_4K, Flags::USER_DATA)?;
    w.tasks[task as usize].frames.push((name_va, page));
    drop(w);
    let back = paging::current_space_id() as usize;
    paging::activate(space);
    let rc = sys_reg_register(&mut IPC.lock(), task, name_va, 6, handle, false);
    paging::activate(back);
    on_task_end(task, EVENT_EXIT, 0, 0, 0, 0);
    if rc != ERR_DENIED {
        return Err("the display handle could be published in the Registry");
    }
    Ok(())
}

/// Whoever finds an inbox can send to it but never read it; when its owner ends, the name
/// is free, a waiting sender is let go, and later sends fail.
fn prove_inbox() -> Result<(), &'static str> {
    let name_va = MEM_VA;
    let mut w = IPC.lock();
    let with_name = |w: &mut World| -> Result<u32, &'static str> {
        let task = create_task(w)?;
        let page = crate::memory::alloc_raw_frame().ok_or("no frame for the name")?;
        paging::write_phys(page, b"secret")?;
        paging::map_user_space(
            w.tasks[task as usize].space,
            name_va,
            page,
            PAGE_4K,
            Flags::USER_DATA,
        )?;
        w.tasks[task as usize].frames.push((name_va, page));
        Ok(task)
    };
    let owner = with_name(&mut w)?;
    let other = with_name(&mut w)?;
    let (owner_space, other_space) = (w.tasks[owner as usize].space, w.tasks[other as usize].space);
    let inbox = sys_gate_create(&mut w, owner);
    drop(w);
    let back = paging::current_space_id() as usize;
    let mut wakes = [None; zelqa_sched::MAX_WEAVES];
    let mut nw = 0;

    paging::activate(owner_space);
    let mut published = sys_reg_register(&mut IPC.lock(), owner, name_va, 6, inbox, true);
    // A second name for the same inbox: both must go when its owner does. A statement of
    // its own, for the lock is held to the end of the one it is taken in.
    published |= sys_reg_register(&mut IPC.lock(), owner, name_va, 5, inbox, true);
    paging::activate(other_space);
    let result = (|| {
        if published != 0 {
            return Err("an inbox could not be published");
        }
        let mut w = IPC.lock();
        let found = sys_reg_lookup(&mut w, other, name_va, 6);
        if gate_index(&w, other, found, RECV) != Err(ERR_DENIED) {
            return Err("whoever finds an inbox can read it");
        }
        for _ in 0..4 {
            match sys_send(&mut w, 2, other, found, name_va, 6, 0, &mut wakes, &mut nw) {
                Outcome::Done(6) => {}
                _ => return Err("a send to an inbox failed"),
            }
        }
        if !matches!(
            sys_send(&mut w, 2, other, found, name_va, 6, 0, &mut wakes, &mut nw),
            Outcome::Block
        ) {
            return Err("a send to a full inbox did not wait");
        }
        drop(w);
        on_task_end(owner, EVENT_EXIT, 0, 0, 0, 0);
        let mut w = IPC.lock();
        let wait = w.waiting[2].take().ok_or("the waiting send was lost")?;
        if finish_wait(&mut w, other, 2, wait, &mut wakes, &mut nw) != Some(ERR_NOT_FOUND) {
            return Err("a send that waited for a dead reader did not fail");
        }
        if gate_index(&w, other, found, SEND) != Err(ERR_NOT_FOUND) {
            return Err("a closed inbox can still be sent to");
        }
        if sys_reg_lookup(&mut w, other, name_va, 6) != ERR_NOT_FOUND
            || sys_reg_lookup(&mut w, other, name_va, 5) != ERR_NOT_FOUND
        {
            return Err("the name outlived its inbox");
        }
        Ok(())
    })();
    paging::activate(back);
    on_task_end(other, EVENT_EXIT, 0, 0, 0, 0);
    result
}

/// A woken sender or receiver that completes late must not erase the Weave
/// that started waiting on the same Gate in the meantime, or that one is never
/// woken.
fn prove_late_completion_keeps_waiters() -> Result<(), &'static str> {
    let mut w = IPC.lock();
    let task = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    let mut wakes = [None; zelqa_sched::MAX_WEAVES];
    let mut nw = 0;
    // Weave 2 was woken by a receiver; Weave 3 is now the waiting sender.
    w.gates[gate as usize].refs = 2;
    w.gates[gate as usize].send_waiter = Some(3);
    let sent = Wait::Send {
        gate,
        msg_len: 1,
        msg: [7; MSG_BYTES],
        extra: None,
    };
    if finish_wait(&mut w, task, 2, sent, &mut wakes, &mut nw) != Some(1) {
        return Err("the woken sender did not send");
    }
    if w.gates[gate as usize].send_waiter != Some(3) {
        return Err("a late send completion erased another waiting sender");
    }
    // Weave 4 was woken by that send; Weave 5 is now the waiting receiver.
    w.gates[gate as usize].refs = 2;
    w.gates[gate as usize].send_waiter = None;
    w.gates[gate as usize].recv_waiter = Some(5);
    let received = Wait::Recv {
        gate,
        buf: 0,
        cap: 0,
        xfer_ptr: 0,
    };
    let _ = finish_wait(&mut w, task, 4, received, &mut wakes, &mut nw);
    if w.gates[gate as usize].recv_waiter != Some(5) {
        return Err("a late receive completion erased another waiting receiver");
    }
    drop(w);
    on_task_end(task, EVENT_EXIT, 0, 0, 0, 0);
    Ok(())
}

/// A map that fails on a later page must unmap the pages it already installed.
fn prove_map_rollback(world: &mut World) -> Result<(), &'static str> {
    let task = create_task(world)?;
    let mem = alloc_mem(world, 2)?;
    let handle = mint(
        world,
        task,
        ObjectId {
            kind: ObjectKind::Memory,
            id: mem,
        },
        MAP | READ | WRITE,
    )?;
    let space = world.tasks[task as usize].space;
    let blocker = crate::memory::alloc_raw_frame().ok_or("no frame for the blocking page")?;
    let second = MEM_VA + PAGE_4K;
    paging::map_user_space(space, second, blocker, PAGE_4K, Flags::USER_DATA)
        .map_err(|_| "could not map the blocking page")?;
    world.tasks[task as usize].frames.push((second, blocker));
    let rc = sys_mem_map(world, task, handle, MEM_VA);
    if rc != ERR_FAULT {
        return Err("a map that hits an existing page did not fail");
    }
    if paging::space_mapped(space, MEM_VA) {
        return Err("a failed map left its first page installed");
    }
    if !paging::space_mapped(space, second) {
        return Err("a failed map removed the page that blocked it");
    }
    Ok(())
}

/// The server has received the request and four later messages reuse the ring.
/// Killing the caller must leave those messages, and their capabilities, queued.
fn prove_reused_call_slot() -> Result<(), &'static str> {
    let (gate, mems) = {
        let mut w = IPC.lock();
        let gate = alloc_gate(&mut w)?;
        w.gates[gate as usize]
            .inner
            .begin_call(call_msg(1))
            .map_err(|_| "could not queue the call")?;
        w.gates[gate as usize].caller = Some(5);
        let got = w.gates[gate as usize]
            .inner
            .recv()
            .map_err(|_| "could not receive the call")?;
        if got.bytes[0] != 1 {
            return Err("the received message was not the call");
        }
        let mut mems = [0u32; 4];
        for (i, mem) in mems.iter_mut().enumerate() {
            let id = alloc_mem(&mut w, 1)?;
            w.mems[id as usize].refs = 1;
            *mem = id;
            let message = Message {
                bytes: [i as u8; MSG_BYTES],
                len: 1,
                extra: Some(Xfer {
                    kind: ObjectKind::Memory,
                    id,
                    rights: rights(MAP | READ),
                }),
                call: false,
            };
            w.gates[gate as usize]
                .inner
                .send(message)
                .map_err(|_| "could not reuse the call slot")?;
        }
        (gate, mems)
    };
    on_kill(5);
    let w = IPC.lock();
    if w.gates[gate as usize].inner.len() != 4 {
        return Err("killing the caller removed a message that reused the call slot");
    }
    for id in mems {
        if !w.mems[id as usize].live || w.mems[id as usize].refs == 0 {
            return Err("a message that reused the call slot lost its capability");
        }
    }
    Ok(())
}

/// A reply that could not be copied keeps the call. Ending the caller, with no
/// wait left, must cancel it and drop the reference taken when the call blocked.
fn prove_failed_reply_is_released() -> Result<(), &'static str> {
    let gate = {
        let mut w = IPC.lock();
        let gate = alloc_gate(&mut w)?;
        w.gates[gate as usize].refs = 1;
        w.gates[gate as usize]
            .inner
            .begin_call(call_msg(2))
            .map_err(|_| "could not start the undelivered call")?;
        w.gates[gate as usize]
            .inner
            .reply(call_msg(9))
            .map_err(|_| "could not post the reply")?;
        w.gates[gate as usize].caller = Some(6);
        let rc = deliver_reply(&mut w, gate as usize, 0, 4);
        if rc != ERR_FAULT {
            return Err("a reply into a null buffer did not fail");
        }
        if !w.gates[gate as usize].inner.has_caller() {
            return Err("a failed reply copy dropped the call");
        }
        gate
    };
    on_kill(6);
    let w = IPC.lock();
    if w.gates[gate as usize].refs != 0 || w.gates[gate as usize].inner.has_caller() {
        return Err("ending the caller left the call busy and the gate referenced");
    }
    Ok(())
}

/// Call and reply. The kernel also tries a second call before the reply is taken.
pub fn setup_call() -> Result<[Born; 2], &'static str> {
    prove_failures()?;
    let mut w = IPC.lock();
    w.score.phase = Phase::Call;
    let a = create_task(&mut w)?;
    let b = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    let ha = mint(
        &mut w,
        a,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        SEND,
    )?;
    let hb = mint(
        &mut w,
        b,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        RECV | REPLY | SEND,
    )?;
    let (ea, sa) = prepare(&mut w, a)?;
    let (eb, sb) = prepare(&mut w, b)?;
    Ok([
        born(a, ea, sa, OP_CALL_A, ha, 0, "call-a"),
        born(b, eb, sb, OP_CALL_B, hb, 0, "call-b"),
    ])
}

/// The caller exits after a failed reply copy. A later call must be accepted.
pub fn setup_drop() -> Result<[Born; 3], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Drop;
    let a = create_task(&mut w)?;
    let b = create_task(&mut w)?;
    let c = create_task(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    let ha = mint(
        &mut w,
        a,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        SEND,
    )?;
    let hb = mint(
        &mut w,
        b,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        RECV | REPLY,
    )?;
    let hc = mint(
        &mut w,
        c,
        ObjectId {
            kind: ObjectKind::Gate,
            id: gate,
        },
        SEND,
    )?;
    let (ea, sa) = prepare(&mut w, a)?;
    let (eb, sb) = prepare(&mut w, b)?;
    let (ec, sc) = prepare(&mut w, c)?;
    Ok([
        born(a, ea, sa, OP_DROP_A, ha, 0, "drop-a"),
        born(b, eb, sb, OP_DROP_B, hb, 0, "drop-b"),
        born(c, ec, sc, OP_DROP_C, hc, 0, "drop-c"),
    ])
}

/// Create and close more gates and memory objects than the kernel tables hold.
pub fn setup_life() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Life;
    let task = create_task(&mut w)?;
    let (entry, sp) = prepare(&mut w, task)?;
    Ok(born(task, entry, sp, OP_LIFE, 0, 0, "life"))
}

fn initrd_born(world: &mut World, path: &str) -> Result<Born, &'static str> {
    let (name, data) = {
        let archive = world.initrd.as_ref().ok_or("the initrd image is missing")?;
        let entry = archive
            .entries()
            .iter()
            .find(|e| e.name == path)
            .ok_or("the initrd entry is missing")?;
        (entry.name, entry.data)
    };
    let task = create_task(world)?;
    world.tasks[task as usize].name = name;
    let (entry, sp) = prepare_bytes(world, task, data)?;
    Ok(born(task, entry, sp, 0, 0, 0, name))
}

fn setup_initrd_task(phase: Phase, path: &str) -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = phase;
    ensure_initrd(&mut w)?;
    initrd_born(&mut w, path)
}

/// The first Task holds the screen and hands it on (`test=display`).
pub fn setup_display() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Display;
    ensure_initrd(&mut w)?;
    let born = initrd_born(&mut w, "system/displaytest.elf")?;
    give_screen(&mut w, born.task)?;
    Ok(born)
}

/// A normal boot whose display service exits once (`test=display-restart`).
pub fn setup_display_restart() -> Result<Born, &'static str> {
    let mut born = setup_hearth_plain()?;
    IPC.lock().score.phase = Phase::DisplayRestart;
    born.arg0 |= 16;
    Ok(born)
}

/// A normal boot where a key starts the screen reader (`test=reader`).
pub fn setup_reader() -> Result<Born, &'static str> {
    let mut born = setup_hearth_plain()?;
    IPC.lock().score.phase = Phase::Reader;
    born.arg0 |= 128;
    Ok(born)
}

/// A normal boot where the Wi-Fi driver pretends to have a card (`test=wifi-page`).
pub fn setup_wifi_page() -> Result<Born, &'static str> {
    let mut born = setup_hearth_plain()?;
    IPC.lock().score.phase = Phase::WifiPage;
    born.arg0 |= 256;
    Ok(born)
}

/// A normal boot whose display service measures the machine (`test=usage`).
pub fn setup_usage() -> Result<Born, &'static str> {
    let mut born = setup_hearth_plain()?;
    IPC.lock().score.phase = Phase::Usage;
    born.arg0 |= 32;
    Ok(born)
}

/// The boot-time display handle, with the right to grant copies.
fn give_screen(world: &mut World, task: u32) -> Result<(), &'static str> {
    let object = ObjectId {
        kind: ObjectKind::Display,
        id: 0,
    };
    mint(world, task, object, MAP | GRANT).map(|_| ())
}

/// A large program, a large surface and many Tasks (`test=room`).
pub fn setup_room() -> Result<Born, &'static str> {
    let mut w = IPC.lock();
    w.score.phase = Phase::Room;
    ensure_initrd(&mut w)?;
    w.score.mlife_frames = crate::memory::raw_frames();
    initrd_born(&mut w, "system/roomtest.elf")
}

/// M6: load the C program from the initrd.
pub fn setup_c() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::M6C, "programs/hello-c.elf")
}

/// M19 T3: run the C app template built by `sdk/zelqa-cc`.
pub fn setup_sdk_app() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::SdkApp, "programs/sdkapp.elf")
}

/// M19 T5: run the WASI preview1 demo guest from the initrd.
pub fn setup_wasm() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::Wasm, "system/wasmtest.elf")
}

/// M19 T7: run the ported C program test driver from the initrd.
pub fn setup_ports() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::Ports, "system/portstest.elf")
}

/// M19 T2: run the POSIX C library test program with a two-argument cmdline.
pub fn setup_posix_test() -> Result<Born, &'static str> {
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    let mut w = IPC.lock();
    w.score.phase = Phase::Posix;
    ensure_initrd(&mut w)?;
    let born = initrd_born(&mut w, "programs/posixprog.elf")?;
    let cmd = b"posixprog\0--check\0";
    if cmd.len() > CMD_MAX {
        return Err("posix cmdline too long");
    }
    let t = &mut w.tasks[born.task as usize];
    t.cmdline[..cmd.len()].copy_from_slice(cmd);
    t.cmdline_len = cmd.len() as u16;
    Ok(born)
}

/// M6: load the Rust program from the initrd.
pub fn setup_rust() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::M6Rust, "programs/hello-rust.elf")
}

/// M6: load Hearth from the initrd.
pub fn setup_hearth() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::M6Hearth, "system/hearth.elf")
}

/// Normal boot: load Hearth without a test pass condition.
pub fn setup_hearth_plain() -> Result<Born, &'static str> {
    let mut born = setup_initrd_task(Phase::None, "system/hearth.elf")?;
    // Bit 3: a normal boot, not a test.
    born.arg0 = 8;
    // Bit 6: `diag` on the command line, to try the machine with the log on the screen.
    if crate::diag_mode() {
        born.arg0 |= 64;
    }
    if crate::screen::hardware().is_some() {
        give_screen(&mut IPC.lock(), born.task)?;
        // Tells Hearth to start the services that need the screen.
        born.arg0 |= 4;
    }
    Ok(born)
}

/// M7: Hearth plus the virtio-blk driver for the block I/O test.
pub fn setup_driver_block() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::DriverBlock, "system/hearth.elf")
}

/// M7: Hearth plus the virtio-blk driver for the restart test.
pub fn setup_driver_restart() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::DriverRestart, "system/hearth.elf")
}

/// M7: Hearth plus the virtio-net driver for the network test.
pub fn setup_driver_net() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::DriverNet, "system/hearth.elf")
}

/// M7: Hearth plus the virtio-gpu driver for the graphics test.
pub fn setup_driver_gpu() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::DriverGpu, "system/hearth.elf")
}

/// M7: Hearth plus the virtio-input driver for the input test.
pub fn setup_driver_input() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::DriverInput, "system/hearth.elf")
}

/// M17 T3: Hearth plus the xHCI driver for the QEMU xHCI core test.
pub fn setup_xhci() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::Xhci, "system/hearth.elf")
}

/// M17 T4: Hearth plus the xHCI driver for the USB HID test.
pub fn setup_xhci_hid() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::XhciHid, "system/hearth.elf")
}

/// M17 T5: Hearth plus the xHCI driver for the USB mass storage test.
pub fn setup_xhci_storage() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::XhciStorage, "system/hearth.elf")
}

/// M17 T6: Hearth plus the NVMe driver for the QEMU NVMe test.
pub fn setup_nvme() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::Nvme, "system/hearth.elf")
}

/// M17 T7: Hearth plus the AHCI driver for the QEMU SATA test.
pub fn setup_ahci() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::Ahci, "system/hearth.elf")
}

/// M17 T8: Hearth plus the e1000e driver for the QEMU network test.
pub fn setup_e1000e() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::E1000e, "system/hearth.elf")
}

/// M17 T9: Hearth plus the HD Audio driver for the QEMU audio test.
pub fn setup_hda() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::Hda, "system/hearth.elf")
}

/// M18 T5: Hearth, the audio service and its test client with a WAV capture
/// device.
pub fn setup_audio() -> Result<Born, &'static str> {
    let mut born = setup_initrd_task(Phase::Audio, "system/hearth.elf")?;
    // Bit 1 tells Hearth to pass bit 33 to the audio service, which then
    // spawns the test client.
    born.arg0 = 2;
    Ok(born)
}

/// M8: Hearth plus the virtio-blk driver, which also exercises ZelqaFS on the disk.
pub fn setup_fs_test() -> Result<Born, &'static str> {
    let mut born = setup_initrd_task(Phase::FsTest, "system/hearth.elf")?;
    born.arg0 = 1;
    Ok(born)
}

/// M9: the shell runs the 50-command Unix-layer script on the RAM ZelqaFS.
pub fn setup_unix_test() -> Result<Born, &'static str> {
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    setup_initrd_task(Phase::Unix, "system/shell.elf")
}

/// M15 T4: install a small ZELSYS1 image in slot B and run the read-only
/// `/system` acceptance program.
pub fn setup_system_test() -> Result<Born, &'static str> {
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    let version = zelqa_update::Version {
        major: 1,
        minor: 2,
        patch: 3,
    };
    let build_id = 0x5a4c_0001;
    let mut builder = zelqa_update::SystemBuilder::new(version, build_id)
        .map_err(|_| "system image builder refused the version")?;
    builder
        .add("hello.txt", b"hello from zelsys\n")
        .map_err(|_| "system image add hello failed")?;
    builder
        .add("dir/nested.txt", b"nested\n")
        .map_err(|_| "system image add nested failed")?;
    builder
        .add("empty.txt", b"")
        .map_err(|_| "system image add empty failed")?;
    let bytes = builder.build().map_err(|_| "system image build failed")?;
    let info = crate::unix::install_system_image(bytes, zelqa_update::ab::Slot::B)
        .map_err(|_| "system image install failed")?;
    if info.version != version
        || info.build_id != build_id
        || info.files != 3
        || info.slot != zelqa_update::ab::Slot::B
    {
        return Err("system image metadata did not match");
    }
    crate::kprintln!(
        "system: read-only image {} build {:#x} slot B ({} files)",
        info.version,
        info.build_id,
        info.files
    );
    setup_initrd_task(Phase::SystemTest, "system/systemtest.elf")
}

/// M16 T8: a clean RAM volume and the uninstall acceptance program.
pub fn setup_uninstall_test() -> Result<Born, &'static str> {
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    setup_initrd_task(Phase::Uninstall, "system/uninstall.elf")
}

/// M14 T3/T4: the non-sandboxed app harness, the RAM notes used by the file
/// picker tests, and a registered `echo` gate for the registry permission test.
pub fn setup_app_test() -> Result<Born, &'static str> {
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    crate::unix::mkdir_path("/notes").map_err(|_| "could not create /notes")?;
    crate::unix::write_file_path("/notes/public.txt", b"public notice\n")
        .map_err(|_| "could not create public note")?;
    crate::unix::write_file_path("/notes/secret.txt", b"secret: picker granted\n")
        .map_err(|_| "could not create secret note")?;
    crate::unix::write_file_path("/notes/readonly.txt", b"readonly file\n")
        .map_err(|_| "could not create readonly note")?;
    crate::unix::write_file_path("/notes/expire.txt", b"expire me\n")
        .map_err(|_| "could not create expire note")?;
    crate::unix::write_file_path("/notes/revoke.txt", b"revoke me\n")
        .map_err(|_| "could not create revoke note")?;
    let mut w = IPC.lock();
    w.score.phase = Phase::AppTest;
    ensure_initrd(&mut w)?;
    let gate = alloc_gate(&mut w)?;
    w.registry
        .register(
            b"echo",
            Xfer {
                kind: ObjectKind::Gate,
                id: gate,
                rights: rights(SEND | RECV | REPLY),
            },
        )
        .map_err(|_| "could not register echo")?;
    retain(&mut w, ObjectKind::Gate, gate);
    let mut harness = initrd_born(&mut w, "system/apptest.elf")?;
    harness.arg0 = 0;
    Ok(harness)
}

/// M15 T5: the installer formats a fresh A/B raw disk, installs version 1.0.0
/// into slot A and writes an update into slot B through `zelqa_update`.
pub fn setup_install_test() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::InstallTest, "system/installer.elf")
}

/// M15 T6/T7: one updater Task with the given mode in `arg0`.
fn setup_updater(mode: u64, phase: Phase) -> Result<Born, &'static str> {
    let mut born = setup_initrd_task(phase, "system/updater.elf")?;
    born.arg0 = mode;
    Ok(born)
}

pub fn setup_update_install() -> Result<Born, &'static str> {
    setup_updater(1, Phase::UpdateInstall)
}

pub fn setup_update_apply() -> Result<Born, &'static str> {
    setup_updater(2, Phase::UpdateApply)
}

pub fn setup_update_break() -> Result<Born, &'static str> {
    setup_updater(3, Phase::UpdateBreak)
}

/// M15 T6/T7: Hearth performs boot selection/confirmation while the updater
/// probe checks the kernel's `/system` view after boot.
fn setup_update_boot_pair(mode: u64, phase: Phase) -> Result<[Born; 2], &'static str> {
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    let mut w = IPC.lock();
    w.score.phase = phase;
    ensure_initrd(&mut w)?;
    let hearth = initrd_born(&mut w, "system/hearth.elf")?;
    let mut probe = initrd_born(&mut w, "system/updater.elf")?;
    probe.arg0 = mode;
    Ok([hearth, probe])
}

pub fn setup_update_confirm() -> Result<[Born; 2], &'static str> {
    setup_update_boot_pair(4, Phase::UpdateConfirm)
}

pub fn setup_update_boot() -> Result<[Born; 2], &'static str> {
    setup_update_boot_pair(5, Phase::UpdateBoot)
}

pub fn setup_recovery_prepare() -> Result<Born, &'static str> {
    setup_updater(6, Phase::RecoveryPrepare)
}

pub fn setup_recovery_test() -> Result<[Born; 2], &'static str> {
    setup_update_boot_pair(7, Phase::RecoveryTest)
}

/// M15 T10: Hearth boots the system installed by `install-test` while the
/// updater probe checks `/system` and `/home` are separate volumes.
pub fn setup_install_boot() -> Result<[Born; 2], &'static str> {
    // The kernel formats the root and the separate `/home` userdata volumes;
    // the probe creates the user file through syscalls to prove separation.
    crate::unix::reset().map_err(|_| "unix volume format failed")?;
    let mut w = IPC.lock();
    w.score.phase = Phase::InstallBoot;
    ensure_initrd(&mut w)?;
    let hearth = initrd_born(&mut w, "system/hearth.elf")?;
    let mut probe = initrd_born(&mut w, "system/updater.elf")?;
    probe.arg0 = 8;
    Ok([hearth, probe])
}

/// M15 T11: boot a host-built A/B disk image and check `/system` from slot A.
pub fn setup_ab_boot() -> Result<[Born; 2], &'static str> {
    setup_update_boot_pair(9, Phase::AbBoot)
}

pub fn setup_recovery_flag_prepare() -> Result<Born, &'static str> {
    setup_updater(10, Phase::RecoveryFlagPrepare)
}

pub fn setup_recovery_flag_test() -> Result<[Born; 2], &'static str> {
    setup_update_boot_pair(11, Phase::RecoveryFlagTest)
}

/// M15 T6: `SYS_SYSTEM_SET(slot, ptr, len)` copies a validated ZELSYS1 image
/// from a non-sandboxed manager Task (Hearth) into the kernel's read-only
/// `/system` view and tags it with the selected A/B slot.
fn sys_system_set(world: &World, task: u32, slot: u64, ptr: u64, len: u64) -> u64 {
    if world
        .tasks
        .get(task as usize)
        .is_some_and(|t| t.sandbox.is_some())
    {
        return ERR_DENIED;
    }
    let slot = match slot {
        0 => zelqa_update::ab::Slot::A,
        1 => zelqa_update::ab::Slot::B,
        _ => return ERR_FAULT,
    };
    if len == 0 || len > zelqa_update::disk::SLOT_BYTES {
        return ERR_TOO_BIG;
    }
    if !paging::user_range_ok(ptr, len) {
        return ERR_FAULT;
    }
    let mut bytes = alloc::vec![0u8; len as usize];
    if !crate::arch::user_copy(bytes.as_mut_ptr(), ptr as *const u8, len as usize) {
        return ERR_FAULT;
    }
    match crate::unix::install_system_image(bytes, slot) {
        Ok(_) => 0,
        Err(rc) => rc,
    }
}

/// M14 T5: the `SYS_RANDOM` QEMU test program.
pub fn setup_rng_test() -> Result<Born, &'static str> {
    setup_initrd_task(Phase::Rng, "system/rngtest.elf")
}

/// M13: Hearth starts the virtio-net driver and the network test program runs
/// `mode` (1 DHCPv4, 2 DNS, 3 HTTP) against the kernel stack.
fn setup_net_test(phase: Phase, mode: u64) -> Result<[Born; 2], &'static str> {
    let mut w = IPC.lock();
    w.score.phase = phase;
    ensure_initrd(&mut w)?;
    let hearth = initrd_born(&mut w, "system/hearth.elf")?;
    let mut test = initrd_born(&mut w, "system/nettest.elf")?;
    test.arg0 = mode;
    Ok([hearth, test])
}

pub fn setup_net_dhcp() -> Result<[Born; 2], &'static str> {
    setup_net_test(Phase::NetDhcp, 1)
}

pub fn setup_net_dns() -> Result<[Born; 2], &'static str> {
    setup_net_test(Phase::NetDns, 2)
}

pub fn setup_net_http() -> Result<[Born; 2], &'static str> {
    setup_net_test(Phase::NetHttp, 3)
}

pub fn setup_net_tls() -> Result<[Born; 2], &'static str> {
    setup_net_test(Phase::NetTls, 5)
}

pub fn setup_net_stress() -> Result<[Born; 2], &'static str> {
    setup_net_test(Phase::NetStress, 4)
}

/// Reports the end of a Task (last Weave exited or was killed) to its supervisor
/// and logs a structured crash line (D85).
pub fn on_task_end(task: u32, kind: u32, reason: u32, status: u32, addr: u64, pc: u64) {
    let mut wake_id = None;
    let mut gate_full = None;
    let mut pipe_wakes: [Option<u32>; zelqa_sched::MAX_WEAVES] = [None; zelqa_sched::MAX_WEAVES];
    let mut npipe = 0usize;
    let mut inbox_wakes = [None; MAX_GATES];
    let mut bell_wake = None;
    let name = {
        let mut w = IPC.lock();
        let Some(t) = w.tasks.get(task as usize) else {
            return;
        };
        if !t.live {
            return;
        }
        let name = t.name;
        // M9 T4: close the ending Task's pipe ends and wake readers that wait.
        crate::unix::pipe_on_task_end(task);
        crate::unix::handles_on_task_end(task);
        crate::net::on_task_end(task);
        for (i, wait) in w.waiting.iter().enumerate() {
            if matches!(wait, Some(Wait::PipeRead { .. })) && npipe < pipe_wakes.len() {
                pipe_wakes[npipe] = Some(i as u32);
                npipe += 1;
            }
        }
        // M7 T4: free device ownership, IRQ bindings, MMIO and DMA before the
        // end event reaches the supervisor, so a new instance can open the device.
        let space = w.tasks[task as usize].space;
        let cleanup = devices::cleanup_task(task, space);
        for gid in cleanup.gates.into_iter().flatten() {
            release(&mut w, ObjectKind::Gate, gid);
        }
        // Close every handle the Task still owns and release its object references.
        let mut held = Vec::new();
        w.tasks[task as usize]
            .ledger
            .close_all(|object, _rights| held.push(object));
        let files_closed = held
            .iter()
            .filter(|object| object.kind == ObjectKind::File)
            .count() as u32;
        unmap_shared(&mut w, task);
        // The screen is free for the next Task, and the kernel may draw again.
        if let Some((va, pages)) = w.tasks[task as usize].display_map.take() {
            paging::unmap_user_range(space, va, pages);
            crate::screen::set_handed_over(false);
        }
        for child in w.tasks.iter_mut().filter(|t| t.parent == Some(task)) {
            child.parent = None;
        }
        // Its inboxes close: the names are free for whoever takes over, and a sender
        // that waits for room learns that nobody will make any.
        for (gate, wake) in inbox_wakes.iter_mut().enumerate() {
            if !w.gates[gate].live || w.gates[gate].inbox_of != Some(task) {
                continue;
            }
            w.gates[gate].closed = true;
            *wake = w.gates[gate].send_waiter.take();
            let mine = |c: &Xfer| c.kind == ObjectKind::Gate && c.id == gate as u32;
            while w.registry.remove(mine).is_some() {
                release(&mut w, ObjectKind::Gate, gate as u32);
            }
        }
        for object in held {
            release(&mut w, object.kind, object.id);
        }
        forget_charges(&mut w, task);
        if w.score.phase == Phase::AppTest {
            w.score.app_files_released += files_closed;
        }
        let supervisor = w.tasks[task as usize].supervisor.take();
        if let Some(gate) = w.tasks[task as usize].host.take() {
            release(&mut w, ObjectKind::Gate, gate);
        }
        let phase = w.score.phase;
        let is_hearth = name == "system/hearth.elf";
        match phase {
            Phase::Wx => {
                let bit = match name {
                    "wx-code" => 1u32,
                    "wx-data" => 2u32,
                    "wx-stack" => 4u32,
                    _ => 0,
                };
                if bit == 0 || kind != EVENT_KILL || reason != KILL_PAGE_FAULT {
                    w.score.bad = true;
                } else {
                    w.score.wx_killed |= bit;
                }
            }
            Phase::Security => {
                let bit = match name {
                    "sec-other" => 1u32,
                    "sec-kernel" => 2u32,
                    "sec-code" => 4u32,
                    "sec-data" => 8u32,
                    _ => 0,
                };
                if bit != 0 {
                    let addr_ok = match name {
                        "sec-other" => addr == SEC_VA,
                        "sec-kernel" => addr == SEC_KERNEL_VA,
                        _ => addr != 0,
                    };
                    if kind != EVENT_KILL || reason != KILL_PAGE_FAULT || !addr_ok {
                        w.score.bad = true;
                    } else {
                        w.score.sec_killed |= bit;
                    }
                } else if name == "sec-victim" {
                    if kind == EVENT_EXIT && status == 0 {
                        w.score.sec_exits |= 1;
                    } else {
                        w.score.bad = true;
                    }
                } else if name == "sec-handle" {
                    if kind == EVENT_EXIT && status == 0 {
                        w.score.sec_exits |= 2;
                    } else {
                        w.score.bad = true;
                    }
                } else {
                    w.score.bad = true;
                }
            }
            Phase::SysFuzz => {
                let bit = match name {
                    "fuzz-0" => 1u32,
                    "fuzz-1" => 2u32,
                    "fuzz-2" => 4u32,
                    "fuzz-3" => 8u32,
                    _ => 0,
                };
                if bit == 0 {
                    w.score.bad = true;
                } else {
                    if kind == EVENT_EXIT && status == 0 {
                        w.score.fuzz_exited |= bit;
                    } else if kind == EVENT_KILL {
                        w.score.fuzz_killed = w.score.fuzz_killed.saturating_add(1);
                    } else {
                        w.score.bad = true;
                    }
                    w.score.fuzz_done |= bit;
                }
            }
            Phase::M6C => {
                w.score.m6.c_status = Some(if kind == EVENT_EXIT { status } else { u32::MAX });
            }
            Phase::Posix => {
                w.score.posix_status = Some(if kind == EVENT_EXIT { status } else { u32::MAX });
            }
            Phase::SdkApp => {
                w.score.sdk_status = Some(if kind == EVENT_EXIT { status } else { u32::MAX });
            }
            Phase::Wasm => {
                w.score.wasm_status = Some(if kind == EVENT_EXIT { status } else { u32::MAX });
            }
            Phase::Ports => {
                w.score.ports_status = Some(if kind == EVENT_EXIT { status } else { u32::MAX });
            }
            Phase::M6Rust => {
                w.score.m6.rust_status = Some(if kind == EVENT_EXIT { status } else { u32::MAX });
            }
            Phase::M6Hearth => {
                if is_hearth {
                    w.score.m6.hearth_exited = true;
                    w.score.m6.bad = true;
                } else if kind == EVENT_KILL
                    && reason == KILL_PAGE_FAULT
                    && addr == 0x40_00e0_0000
                    && pc != 0
                {
                    w.score.m6.crash = true;
                    w.score.m6.crash_pc = pc;
                } else {
                    w.score.m6.bad = true;
                }
            }
            _ => {}
        }
        if let Some(gid) = supervisor {
            let event = TaskEvent {
                task,
                kind,
                reason,
                status,
                addr,
                pc,
            };
            let bytes = event.to_bytes();
            if w.gates[gid as usize].live {
                let mut msg = Message {
                    bytes: [0u8; MSG_BYTES],
                    len: TASK_EVENT_BYTES as u8,
                    extra: None,
                    call: false,
                };
                msg.bytes[..TASK_EVENT_BYTES].copy_from_slice(&bytes);
                // A Task that filled the Gate before it ended must not hide its end: what
                // it said last gives way.
                if w.gates[gid as usize].inner.is_full() {
                    gate_full = Some(gid);
                    if let Ok(Message {
                        extra: Some(extra), ..
                    }) = w.gates[gid as usize].inner.recv()
                    {
                        release(&mut w, extra.kind, extra.id);
                    }
                }
                let _ = w.gates[gid as usize].inner.send(msg);
                wake_id = w.gates[gid as usize].recv_waiter.take();
                bell_wake = ring_bell(&mut w, gid as usize);
            }
            release(&mut w, ObjectKind::Gate, gid);
        }
        let frames = core::mem::take(&mut w.tasks[task as usize].frames);
        let space = w.tasks[task as usize].space;
        w.tasks[task as usize].live = false;
        w.dead_spaces.push((space, frames));
        name
    };
    if kind == EVENT_KILL {
        let why = match reason {
            KILL_PAGE_FAULT => "page fault",
            KILL_UNDEFINED => "undefined instruction",
            _ => "exception",
        };
        crate::kprintln!("crash: task {task} ({name}) {why} pc={pc:#x} addr={addr:#x}");
    } else {
        crate::kprintln!("exit: task {task} ({name}) status {status}");
    }
    if let Some(gid) = gate_full {
        crate::kprintln!("supervisor: gate {gid} full");
    }
    for wid in wake_id.into_iter().chain(bell_wake) {
        crate::weave::wake(wid);
    }
    for id in pipe_wakes.into_iter().chain(inbox_wakes).flatten() {
        crate::weave::wake(id);
    }
}

/// Frees address spaces of Tasks that ended, now that another Task is active.
pub fn reap_ended() {
    let dead: Vec<(usize, Vec<(u64, u64)>)> = {
        let mut w = IPC.lock();
        core::mem::take(&mut w.dead_spaces)
    };
    for (space, mappings) in dead {
        paging::destroy_space(space, &mappings);
    }
}

/// Switches CR3 / TTBR0 to the Task's address space.
pub fn activate_task(task: u32) {
    let w = IPC.lock();
    if let Some(t) = w.tasks.get(task as usize).filter(|t| t.live) {
        paging::activate(t.space);
    }
}

fn parse_hex64(s: &str) -> Option<u64> {
    if s.is_empty() || s.len() > 16 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(s, 16).ok()
}

/// Parses `aslr <role> <code> <stack> <heap>` from the T6 test program and
/// checks the addresses against this Task's ELF, stack and heap windows.
fn note_aslr_line(world: &mut World, rest: &str) {
    let mut parts = rest.split(' ');
    let fields = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    );
    let (Some(role), Some(code), Some(stack), Some(heap), None) = fields else {
        world.score.bad = true;
        return;
    };
    let Some(role) = role.parse::<usize>().ok().filter(|r| *r < ASLR_TASKS) else {
        world.score.bad = true;
        return;
    };
    let (Some(code), Some(stack), Some(heap)) =
        (parse_hex64(code), parse_hex64(stack), parse_hex64(heap))
    else {
        world.score.bad = true;
        return;
    };
    let sample = &mut world.score.aslr[role];
    if world.score.phase != Phase::Aslr || sample.seen || sample.sp == 0 {
        world.score.bad = true;
        return;
    }
    let code_ok = (USER_BASE..AS_VA).contains(&code);
    let stack_ok = stack >= sample.sp.saturating_sub(USER_STACK) && stack < sample.sp;
    let heap_ok = heap == sample.heap_base && heap >= HEAP_BASE && heap % PAGE_4K == 0;
    if !(code_ok && stack_ok && heap_ok) {
        world.score.bad = true;
        return;
    }
    sample.seen = true;
    sample.code = code;
    sample.stack = stack;
    sample.heap = heap;
}

/// Notes a line a user Weave wrote, for the test outcome.
pub fn observe_write(text: &str) {
    let mut w = IPC.lock();
    if w.score.phase == Phase::Security {
        let (sup, act) = crate::arch::user_data_protection();
        if !sup || !act {
            w.score.bad = true;
        }
    }
    match text {
        "elf-ok" => w.score.elf_ok = true,
        "as-ok" => w.score.as_ok += 1,
        "ipc-ok" => w.score.ipc_ok = true,
        "reg-ok" => w.score.reg_ok = true,
        "denied-ok" => w.score.denied_ok = true,
        "denied-recv-ok" => w.score.denied_recv = true,
        "denied-reply-ok" => w.score.denied_reply = true,
        "denied-grant-ok" => w.score.denied_grant = true,
        "denied-close-ok" => w.score.denied_close = true,
        "denied-reg-ok" => w.score.denied_reg = true,
        "noread-ok" => w.score.denied_noread = true,
        "grant-kept-ok" => w.score.grant_kept = true,
        "copy-ok" => w.score.copy_ok = true,
        "copy-b-ok" => w.score.copy_b_ok = true,
        "keep-recv-ok" => w.score.keep_recv = true,
        "keep-busy-ok" => w.score.keep_busy = true,
        "call-ok" => w.score.call_ok = true,
        "call-busy-ok" => w.score.call_busy = true,
        "drop-ok" => w.score.drop_ok = true,
        "drop-b-ok" => w.score.drop_b_ok = true,
        "life-ok" => w.score.life_ok = true,
        "fp-ok" => w.score.fp_ok += 1,
        "mem-ok" => w.score.mem_ok = true,
        "mlife-a-ok" => w.score.mlife_a = true,
        "mlife-b-ok" => w.score.mlife_b = true,
        "mlife-bad" => w.score.bad = true,
        "room-bad" | "display-bad" => w.score.bad = true,
        // The next frame allocation is aimed at the shared page the writing Task
        // has mapped at `MEM_VA`: a page freed too early is handed out again at
        // once, and the program sees the aliasing.
        "mlife-seek" if w.score.phase == Phase::MemLife => {
            let space = paging::current_space_id() as usize;
            let sought = paging::space_phys(space, MEM_VA).is_some_and(crate::memory::seek_frames);
            if !sought {
                w.score.bad = true;
            }
        }
        "map-denied-ok" => w.score.map_denied_ok = true,
        "xfer-a-ok" => w.score.xfer_a = true,
        "xfer-b-ok" => w.score.xfer_b = true,
        "bench-ok" => w.score.bench_ok = true,
        "woke-ok" => w.score.woke_ok = true,
        "as-bad" | "ipc-bad" | "reg-bad" | "denied-bad" | "fp-bad" | "mem-bad"
        | "map-denied-bad" | "xfer-a-bad" | "xfer-b-bad" | "bench-bad" | "woke-bad"
        | "guard-bad" | "bad-op" | "copy-bad" | "keep-bad" | "call-bad" | "life-bad"
        | "rights-bad" | "drop-bad" => w.score.bad = true,
        _ => {}
    }
    let line = text.trim_end();
    if let Some(bit) = app_marker(line) {
        w.score.app_seen |= bit;
    }
    if line == "app-bad" || (line.starts_with("app-") && line.ends_with("-bad")) {
        w.score.bad = true;
    }
    if line == "uninstall-bad" {
        w.score.bad = true;
    }
    match line {
        "room-ok" => w.score.room_ok = true,
        "display-ok" => w.score.display_ok = true,
        // The screen is lent out: a kernel redraw now must not reach it.
        "display-probe" if w.score.phase == Phase::Display => crate::screen::console(),
        "display: desktop ready" if w.score.phase == Phase::DisplayRestart => {
            crate::kprintln!("ZELQA-TEST: PASS display-restart");
        }
        // The runner opens an app and starts the reader once the desktop is there.
        "display: desktop ready" if w.score.phase == Phase::WifiPage => {
            crate::kprintln!("ZELQA-TEST: PASS wifi-page");
        }
        "display: desktop ready" if w.score.phase == Phase::Reader => {
            crate::kprintln!("ZELQA-TEST: PASS reader");
        }
        "display: usage ok" => w.score.usage_ok = true,
        "display: usage bad" => w.score.bad = true,
        "c-ok" => w.score.m6.c_ok = true,
        "rust-ok" => w.score.m6.rust_ok = true,
        "svc-start" => w.score.m6.svc_start = true,
        "svc-restarted" => w.score.m6.svc_restarted = true,
        "hearth: restarted hello" => w.score.m6.hearth_restarted = true,
        "driver-block-ok" => w.score.dev_block = true,
        "driver-restart-ok" => w.score.dev_restart = true,
        "hearth: restarted virtio-blk" => w.score.dev_restarted = true,
        "driver-net-ok" => w.score.dev_net = true,
        "driver-gpu-ok" => w.score.dev_gpu = true,
        "driver-input-ok" => w.score.dev_input = true,
        "xhci-ok" => w.score.dev_xhci = true,
        "xhci-hid-ok" => w.score.xhci_hid = true,
        "xhci-storage-ok" => w.score.xhci_storage = true,
        "nvme-ok" => w.score.nvme_ok = true,
        "ahci-ok" => w.score.ahci_ok = true,
        "e1000e-ok" => w.score.e1000e_ok = true,
        "hda-ok" => w.score.hda_ok = true,
        "audio-ok" => w.score.audio_ok = true,
        "posix-ok" => w.score.posix_ok = true,
        "sdk-app-ok" => w.score.sdk_ok = true,
        "wasm-ok" => w.score.wasm_ok = true,
        "ports-ok" => w.score.ports_ok = true,
        "fs-ok" => w.score.fs_ok = true,
        "unix-ok" => w.score.unix_ok = true,
        "system-ok" => w.score.system_ok = true,
        "system-bad" => w.score.bad = true,
        "uninstall-ok" => w.score.uninstall_ok = true,
        "install-format-ok" => w.score.install_format = true,
        "install-first-ok" => w.score.install_first = true,
        "install-update-ok" => w.score.install_update = true,
        "install-ok" => w.score.install_ok = true,
        "install-bad" => w.score.bad = true,
        "update-install-ok" => w.score.update_install_ok = true,
        "update-applied-ok" => w.score.update_applied = true,
        "update-confirm-ok" => w.score.update_confirm_ok = true,
        "hearth: confirmed update slot B" => w.score.update_confirmed = true,
        "update-broken-ok" => w.score.update_broken = true,
        "update-rollback-ok" => w.score.update_rollback = true,
        "hearth: rolled back to slot B" => w.score.update_rolled_back = true,
        "update-bad" => w.score.bad = true,
        "recovery-prepared-ok" => w.score.recovery_prepared = true,
        "recovery-ok" => w.score.recovery_ok = true,
        "recovery: mode" => w.score.recovery_mode_seen = true,
        "recovery: reinstalled slot B version 1.0.0" => w.score.recovery_reinstalled = true,
        "install-boot-ok" => w.score.install_boot_ok = true,
        "install-userdata-ok" => w.score.install_userdata = true,
        "ab-boot-ok" => w.score.ab_boot_ok = true,
        "recovery-flag-prepared-ok" => w.score.recovery_flag_prepared = true,
        "recovery-flag-ok" => w.score.recovery_flag_ok = true,
        "recovery: list" => w.score.recovery_listed = true,
        "recovery: booting slot A" => w.score.recovery_booted = true,
        "net-dhcp-ok" => w.score.net_dhcp = true,
        "net-dns-ok" => w.score.net_dns = true,
        "net-http-ok" => w.score.net_http = true,
        "net-tls-ok" => w.score.net_tls = true,
        "net-stress-ok" => w.score.net_stress = true,
        "net-dhcp-bad" | "net-dns-bad" | "net-http-bad" | "net-tls-bad" | "net-stress-bad" => {
            w.score.bad = true
        }
        "tty-ok" => w.score.tty_ok = true,
        "tty-child-ok" => w.score.tty_child_ok = true,
        "rng-ok" => w.score.rng_ok = true,
        "rng-bad" => w.score.bad = true,
        "aslr-bad" => w.score.bad = true,
        "wx-ready" => {}
        "wx-bad" => w.score.bad = true,
        "sec-ready" => {}
        "sec-victim-ok" => w.score.sec_victim_ok = true,
        "sec-handles-ok" => w.score.sec_handles_ok = true,
        "sec-bad" => w.score.bad = true,
        "sysfuzz-done" => {}
        "sysfuzz-bad" => w.score.bad = true,
        "unix-bad" => w.score.bad = true,
        "c-bad" | "rust-bad" | "svc-bad" => w.score.m6.bad = true,
        "posix-bad" | "sdk-app-bad" | "wasm-bad" | "ports-bad" => w.score.bad = true,
        _ => {}
    }
    if let Some(rest) = line.strip_prefix("aslr ") {
        note_aslr_line(&mut w, rest);
    } else if line.starts_with("aslr") && line != "aslr-bad" {
        w.score.bad = true;
    }
    if line.starts_with("driver-bad") {
        w.score.bad = true;
    }
    if line.starts_with("nvme-bad") {
        w.score.bad = true;
    }
    if line.starts_with("ahci-bad") {
        w.score.bad = true;
    }
    if line.starts_with("e1000e-bad") {
        w.score.bad = true;
    }
    if line.starts_with("hda-bad") {
        w.score.bad = true;
    }
    if line.starts_with("audio-bad") {
        w.score.bad = true;
    }
    if line.starts_with("install-bad") {
        w.score.bad = true;
    }
    if line == "update-bad" || line.starts_with("update-bad:") {
        w.score.bad = true;
    }
    if w.score.phase == Phase::DriverRestart
        && let Some(rest) =
            line.strip_prefix("hearth: crash report name=virtio-blk reason=page-fault ")
    {
        if rest.starts_with("pc=0x") && rest.contains(" addr=0x4000e00000") {
            w.score.dev_crash = true;
        } else {
            w.score.bad = true;
        }
    }
    if w.score.phase == Phase::M6Hearth
        && let Some(rest) =
            line.strip_prefix("hearth: crash report name=hello reason=page-fault pc=0x")
    {
        let mut parts = rest.split(' ');
        let pc = parts
            .next()
            .filter(|h| !h.is_empty() && h.len() <= 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|h| u64::from_str_radix(h, 16).ok());
        let addr_ok = parts.next() == Some("addr=0x4000e00000") && parts.next().is_none();
        match pc {
            Some(pc) if addr_ok && w.score.m6.crash && pc == w.score.m6.crash_pc => {
                w.score.m6.hearth_report = true;
            }
            _ => w.score.m6.bad = true,
        }
    }
    if w.score.phase == Phase::M6Hearth
        && line.starts_with("hearth:")
        && !line.starts_with("hearth: restarted ")
        && !line.starts_with("hearth: crash report ")
        && !line.starts_with("hearth: started ")
    {
        w.score.m6.bad = true;
    }
}

/// `Some(true)` when the running test has its evidence, `Some(false)` on a bad line.
pub fn poll() -> Option<bool> {
    let w = IPC.lock();
    if w.score.bad || w.score.m6.bad {
        return Some(false);
    }
    let ok = match w.score.phase {
        Phase::None => false,
        Phase::Elf => w.score.elf_ok,
        Phase::Tasks => w.score.as_ok >= 2,
        Phase::Ipc => w.score.ipc_ok && w.score.reg_ok,
        Phase::Rights => {
            w.score.denied_ok
                && w.score.denied_recv
                && w.score.denied_reply
                && w.score.denied_grant
                && w.score.denied_close
                && w.score.denied_reg
                && w.score.denied_noread
                && w.score.grant_kept
                && w.score.denied_hits >= 4
        }
        Phase::Bench => {
            w.score.bench_ok
                && w.score.bench_trips == BENCH_TRIPS
                && w.score.bench_ns > 0
                && w.score.bench_median_ns > 0
                && w.score.bench_median_ns < BENCH_MAX_NS
        }
        Phase::Mem => w.score.mem_ok && w.score.map_denied_ok,
        Phase::Display => w.score.display_ok && w.tasks.iter().all(|t| !t.live),
        // Runs until the runner has photographed the screen.
        Phase::DisplayRestart | Phase::Reader | Phase::WifiPage => false,
        Phase::Usage => w.score.usage_ok,
        // As `MemLife`: nothing may be left once the thirteen Tasks are gone.
        Phase::Room => {
            w.score.room_ok
                && w.tasks.iter().all(|t| !t.live)
                && w.dead_spaces.is_empty()
                && w.mems.iter().all(|m| !m.live)
                && crate::memory::raw_frames() == w.score.mlife_frames
        }
        // Both Tasks must be gone, every object freed and every frame back.
        Phase::MemLife => {
            w.score.mlife_a
                && w.score.mlife_b
                && w.tasks.iter().all(|t| !t.live)
                && w.dead_spaces.is_empty()
                && w.mems.iter().all(|m| !m.live)
                && crate::memory::raw_frames() == w.score.mlife_frames
        }
        Phase::Xfer => w.score.xfer_a && w.score.xfer_b,
        // Each Weave yields while the other holds a different pattern, so a missing
        // save/restore fails the value check. The save path is the same one a timer
        // preemption uses.
        Phase::Fp => w.score.fp_ok >= 2,
        Phase::Guard => false, // the kill path reports this
        Phase::Idle => w.score.woke_ok && w.score.idle_seen,
        Phase::Copy => w.score.copy_ok && w.score.copy_b_ok,
        Phase::Keep => w.score.keep_recv && w.score.keep_busy,
        Phase::Call => w.score.call_ok && w.score.call_busy && w.score.call_second_busy,
        Phase::Life => w.score.life_ok,
        Phase::Drop => w.score.drop_ok && w.score.drop_b_ok,
        Phase::M6C => w.score.m6.c_ok && w.score.m6.c_status == Some(0),
        Phase::M6Rust => w.score.m6.rust_ok && w.score.m6.rust_status == Some(0),
        Phase::M6Hearth => {
            w.score.m6.svc_start
                && w.score.m6.svc_restarted
                && w.score.m6.hearth_restarted
                && w.score.m6.hearth_report
                && w.score.m6.crash
                && w.score.m6.spawns >= 2
                && !w.score.m6.hearth_exited
        }
        Phase::DriverBlock => w.score.dev_block,
        Phase::DriverRestart => {
            w.score.dev_block && w.score.dev_crash && w.score.dev_restart && w.score.dev_restarted
        }
        Phase::DriverNet => w.score.dev_net,
        Phase::DriverGpu => w.score.dev_gpu,
        Phase::DriverInput => w.score.dev_input,
        Phase::Xhci => w.score.dev_xhci,
        Phase::XhciHid => w.score.dev_xhci && w.score.xhci_hid,
        Phase::XhciStorage => w.score.dev_xhci && w.score.xhci_storage,
        Phase::Nvme => w.score.nvme_ok && !w.score.bad,
        Phase::Ahci => w.score.ahci_ok && !w.score.bad,
        Phase::E1000e => w.score.e1000e_ok && !w.score.bad,
        Phase::Hda => w.score.hda_ok && !w.score.bad,
        Phase::Audio => w.score.audio_ok && !w.score.bad,
        Phase::Posix => w.score.posix_ok && w.score.posix_status == Some(0) && !w.score.bad,
        Phase::SdkApp => w.score.sdk_ok && w.score.sdk_status == Some(0) && !w.score.bad,
        Phase::Wasm => w.score.wasm_ok && w.score.wasm_status == Some(0) && !w.score.bad,
        Phase::Ports => w.score.ports_ok && w.score.ports_status == Some(0) && !w.score.bad,
        Phase::FsTest => w.score.dev_block && w.score.fs_ok,
        Phase::Unix => {
            w.score.unix_ok
                && w.score.tty_ok
                && w.score.tty_child_ok
                && w.score.unix_children >= 70
                && w.score.unix_pipes >= 5
                && !w.score.bad
        }
        Phase::SystemTest => w.score.system_ok && !w.score.bad,
        Phase::Uninstall => w.score.uninstall_ok && !w.score.bad,
        Phase::InstallTest => {
            w.score.install_format
                && w.score.install_first
                && w.score.install_update
                && w.score.install_userdata
                && w.score.install_ok
                && !w.score.bad
        }
        Phase::UpdateInstall => w.score.update_install_ok && !w.score.bad,
        Phase::UpdateApply => w.score.update_applied && !w.score.bad,
        Phase::UpdateConfirm => {
            w.score.update_confirm_ok && w.score.update_confirmed && !w.score.bad
        }
        Phase::UpdateBreak => w.score.update_broken && !w.score.bad,
        Phase::UpdateBoot => w.score.update_rollback && w.score.update_rolled_back && !w.score.bad,
        Phase::RecoveryPrepare => w.score.recovery_prepared && !w.score.bad,
        Phase::RecoveryTest => {
            w.score.recovery_ok
                && w.score.recovery_mode_seen
                && w.score.recovery_reinstalled
                && !w.score.bad
        }
        Phase::InstallBoot => w.score.install_boot_ok && w.score.update_confirmed && !w.score.bad,
        Phase::AbBoot => w.score.ab_boot_ok && !w.score.bad,
        Phase::RecoveryFlagPrepare => w.score.recovery_flag_prepared && !w.score.bad,
        Phase::RecoveryFlagTest => {
            w.score.recovery_flag_ok
                && w.score.recovery_listed
                && w.score.recovery_booted
                && !w.score.bad
        }
        Phase::NetDhcp => w.score.net_dhcp && !w.score.bad,
        Phase::NetDns => w.score.net_dns && !w.score.bad,
        Phase::NetHttp => w.score.net_http && !w.score.bad,
        Phase::NetTls => w.score.net_tls && !w.score.bad,
        Phase::NetStress => w.score.net_stress && !w.score.bad,
        Phase::AppTest => {
            w.score.app_seen == APP_ALL
                && w.score.app_files_released >= 1
                && files::reuse_count() > 0
                && files::live_count() == 0
        }
        Phase::Rng => w.score.rng_ok && !w.score.bad,
        Phase::Aslr => {
            let s = &w.score.aslr;
            s.iter().all(|x| x.seen)
                && s.iter().any(|x| x.code != s[0].code)
                && s.iter().any(|x| x.stack != s[0].stack)
                && s.iter().any(|x| x.heap != s[0].heap)
                && !w.score.bad
        }
        Phase::Wx => w.score.wx_killed == 0x7 && !w.score.bad,
        Phase::Security => {
            w.score.sec_victim_ok
                && w.score.sec_handles_ok
                && w.score.sec_exits == 0x3
                && w.score.sec_killed == 0xf
                && !w.score.bad
        }
        Phase::SysFuzz => {
            w.score.fuzz_done == 0xf
                && w.score.fuzz_calls > 0
                && w.dead_spaces.is_empty()
                && !w.score.bad
        }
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

/// Drops a blocked Weave from any gate wait list. A transferred capability is
/// put back on the Task or released, and a call the Weave owned is cancelled
/// so the gate does not stay busy (D69, D70).
pub fn on_kill(weave: u32) {
    let task = crate::weave::task_of(weave).unwrap_or(0);
    let mut w = IPC.lock();
    let wait = if (weave as usize) < w.waiting.len() {
        w.waiting[weave as usize].take()
    } else {
        None
    };
    // A call that already resumed (the reply copy failed) has no Wait left, but
    // still holds the reference taken when the call blocked.
    let blocked_call = match wait {
        Some(Wait::Call { gate, .. }) => Some(gate),
        _ => None,
    };
    let mut orphan = [None; MAX_GATES];
    let mut norphan = 0;
    let mut dropped_request = None;
    let mut dropped_reply = None;
    for (i, g) in w.gates.iter_mut().enumerate() {
        if g.recv_waiter == Some(weave) {
            g.recv_waiter = None;
        }
        if g.send_waiter == Some(weave) {
            g.send_waiter = None;
        }
        if g.caller == Some(weave) {
            g.caller = None;
            let (request, reply) = g.inner.cancel_call();
            dropped_request = request;
            dropped_reply = reply;
            // The wait still holds the block reference when the call has not
            // resumed. A failed delivery has already taken the wait, so the
            // reference is released here.
            if blocked_call != Some(i as u32) && norphan < orphan.len() {
                orphan[norphan] = Some(i as u32);
                norphan += 1;
            }
        }
    }
    release_message(&mut w, dropped_request);
    release_message(&mut w, dropped_reply);
    for id in orphan.into_iter().flatten() {
        release(&mut w, ObjectKind::Gate, id);
    }
    match wait {
        Some(Wait::Recv { gate, .. }) | Some(Wait::Call { gate, .. }) => {
            release(&mut w, ObjectKind::Gate, gate);
        }
        Some(Wait::Send { gate, extra, .. }) => {
            restore_xfer(&mut w, task, extra);
            release(&mut w, ObjectKind::Gate, gate);
        }
        Some(Wait::PipeRead { .. }) | None => {}
    }
}

/// Finishes a syscall that blocked, now that this Weave's address space is current.
pub fn complete(weave: u32, task: u32, frame: *mut u8) {
    let mut wakes = [None; zelqa_sched::MAX_WEAVES];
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
    // A missing result used to leave rax holding the syscall number, which a
    // send (number 4) reads as success. Always write an explicit error.
    crate::arch::set_syscall_result(frame, result.unwrap_or(ERR_BUSY));
}

/// Clears a Gate's waiter slot only if it still names `weave`.
fn forget_waiter(slot: &mut Option<u32>, weave: u32) {
    if *slot == Some(weave) {
        *slot = None;
    }
}

fn finish_wait(
    world: &mut World,
    task: u32,
    weave: u32,
    wait: Wait,
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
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
            forget_waiter(&mut world.gates[gate as usize].recv_waiter, weave);
            // A failed receive leaves the message queued, so the sender stays blocked.
            if rc < ERR_TOO_BIG
                && let Some(id) = world.gates[gate as usize].send_waiter.take()
            {
                push_wake(wakes, nw, id);
            }
            release(world, ObjectKind::Gate, gate);
            Some(rc)
        }
        Wait::Call { gate, buf, len } => {
            let rc = deliver_reply(world, gate as usize, buf, len);
            // A bad buffer leaves the reply in place so the caller can retry.
            if rc <= MSG_BYTES as u64 {
                world.gates[gate as usize].caller = None;
                release(world, ObjectKind::Gate, gate);
            }
            Some(rc)
        }
        Wait::Send {
            gate,
            msg_len,
            msg,
            extra,
        } => {
            let rc = if world.gates[gate as usize].closed {
                forget_waiter(&mut world.gates[gate as usize].send_waiter, weave);
                restore_xfer(world, task, extra);
                ERR_NOT_FOUND
            } else if world.gates[gate as usize].inner.is_full() {
                // Do not park the wait again. A later schedule would complete
                // it into whatever frame this Weave happens to be in.
                forget_waiter(&mut world.gates[gate as usize].send_waiter, weave);
                restore_xfer(world, task, extra);
                ERR_BUSY
            } else {
                let message = Message {
                    bytes: msg,
                    len: msg_len,
                    extra,
                    call: false,
                };
                match world.gates[gate as usize].inner.send(message) {
                    Ok(()) => {
                        forget_waiter(&mut world.gates[gate as usize].send_waiter, weave);
                        if let Some(id) = world.gates[gate as usize].recv_waiter.take() {
                            push_wake(wakes, nw, id);
                        }
                        u64::from(msg_len)
                    }
                    Err(_) => {
                        forget_waiter(&mut world.gates[gate as usize].send_waiter, weave);
                        restore_xfer(world, task, extra);
                        ERR_BUSY
                    }
                }
            };
            release(world, ObjectKind::Gate, gate);
            Some(rc)
        }
        Wait::PipeRead { pipe, buf, cap } => Some(crate::unix::pipe_read(task, pipe, buf, cap)),
    }
}

fn user_str(ptr: u64, len: u64) -> Result<([u8; NAME_MAX], usize), u64> {
    if len == 0 {
        return Err(ERR_FAULT);
    }
    if len > NAME_MAX as u64 {
        return Err(ERR_TOO_BIG);
    }
    if !paging::user_range_ok(ptr, len) {
        return Err(ERR_FAULT);
    }
    let mut buf = [0u8; NAME_MAX];
    if !crate::arch::user_copy(buf.as_mut_ptr(), ptr as *const u8, len as usize) {
        return Err(ERR_FAULT);
    }
    Ok((buf, len as usize))
}

/// Grows the calling Task's heap by `pages` zeroed pages (D82).
fn sys_heap_grow(world: &mut World, task: u32, pages: u64) -> u64 {
    if pages == 0 || pages > HEAP_MAX / PAGE_4K {
        return ERR_TOO_BIG;
    }
    let (start, space, heap_base) = {
        let Some(t) = world.tasks.get(task as usize).filter(|t| t.live) else {
            return ERR_BAD_HANDLE;
        };
        (t.heap_end, t.space, t.heap_base)
    };
    let bytes = pages * PAGE_4K;
    if start < heap_base || start.saturating_add(bytes) > heap_base.saturating_add(HEAP_MAX) {
        return ERR_NOMEM;
    }
    let mut va = start;
    let mut mapped: Vec<(u64, u64)> = Vec::new();
    let give_back = |mapped: &[(u64, u64)]| {
        paging::unmap_user_range(space, start, mapped.len() as u64);
        for &(_, pa) in mapped {
            crate::memory::free_raw_frame(pa);
        }
    };
    for _ in 0..pages {
        let Some(pa) = crate::memory::alloc_raw_frame() else {
            give_back(&mapped);
            return ERR_NOMEM;
        };
        if paging::write_phys(pa, &ZERO_PAGE).is_err()
            || paging::map_user_space(space, va, pa, PAGE_4K, Flags::USER_DATA).is_err()
        {
            crate::memory::free_raw_frame(pa);
            give_back(&mapped);
            return ERR_NOMEM;
        }
        mapped.push((va, pa));
        va += PAGE_4K;
    }
    if let Some(t) = world.tasks.get_mut(task as usize) {
        t.heap_end = start + bytes;
        t.frames.extend(mapped.iter().copied());
    }
    start
}

/// Lists one initrd entry name (D82).
fn sys_initrd_list(world: &mut World, index: u64, ptr: u64, cap: u64) -> u64 {
    if ensure_initrd(world).is_err() {
        return ERR_UNKNOWN;
    }
    let Some(archive) = world.initrd.as_ref() else {
        return ERR_UNKNOWN;
    };
    let Some(entry) = archive.entries().get(index as usize) else {
        return ERR_NOT_FOUND;
    };
    let name = entry.name.as_bytes();
    if cap < name.len() as u64 {
        return ERR_TOO_BIG;
    }
    match copy_to_user(ptr, name) {
        Ok(()) => name.len() as u64,
        Err(rc) => rc,
    }
}

/// Reads one initrd file by name (D82).
fn sys_initrd_read(
    world: &mut World,
    task: u32,
    name_ptr: u64,
    name_len: u64,
    buf: u64,
    cap: u64,
) -> u64 {
    let (raw, n) = match user_str(name_ptr, name_len) {
        Ok(v) => v,
        Err(rc) => return rc,
    };
    let Ok(path) = core::str::from_utf8(&raw[..n]) else {
        return ERR_FAULT;
    };
    // An app in its sandbox may read the fonts for other languages, and nothing else.
    if is_sandboxed(world, task) && !path.starts_with("skrifter/") {
        note_denied(world);
        return ERR_DENIED;
    }
    if ensure_initrd(world).is_err() {
        return ERR_UNKNOWN;
    }
    let Some(data) = world.initrd.as_ref().and_then(|a| a.find(path)) else {
        return ERR_NOT_FOUND;
    };
    if cap < data.len() as u64 {
        return ERR_TOO_BIG;
    }
    match copy_to_user(buf, data) {
        Ok(()) => data.len() as u64,
        Err(rc) => rc,
    }
}

/// Spawns an initrd ELF as a new Task, optionally watched by a supervisor Gate (D85).
fn sys_spawn(
    world: &mut World,
    task: u32,
    name_ptr: u64,
    name_len: u64,
    supervisor: u64,
    arg0: u64,
) -> Outcome {
    let (raw, n) = match user_str(name_ptr, name_len) {
        Ok(v) => v,
        Err(rc) => return Outcome::Done(rc),
    };
    let Ok(path) = core::str::from_utf8(&raw[..n]) else {
        return Outcome::Done(ERR_FAULT);
    };
    if ensure_initrd(world).is_err() {
        return Outcome::Done(ERR_UNKNOWN);
    }
    let (name, data) = {
        let Some(archive) = world.initrd.as_ref() else {
            return Outcome::Done(ERR_UNKNOWN);
        };
        let Some(entry) = archive.entries().iter().find(|e| e.name == path) else {
            return Outcome::Done(ERR_NOT_FOUND);
        };
        (entry.name, entry.data)
    };
    if Elf::parse(data, machine()).is_err() {
        return Outcome::Done(ERR_FAULT);
    }
    let supervisor_id = if supervisor != 0 {
        match gate_index(world, task, supervisor, SEND) {
            Ok(gate) => Some(gate as u32),
            Err(rc) => return Outcome::Done(rc),
        }
    } else {
        None
    };
    let Ok(new_task) = create_task(world) else {
        return Outcome::Done(ERR_NOMEM);
    };
    world.tasks[new_task as usize].name = name;
    world.tasks[new_task as usize].arg = arg0;
    world.tasks[new_task as usize].parent = Some(task);
    let (entry, sp) = match prepare_bytes(world, new_task, data) {
        Ok(v) => v,
        Err(_) => {
            // Give the Task slot back; the address space is still retained (D86).
            world.tasks[new_task as usize].live = false;
            return Outcome::Done(ERR_NOMEM);
        }
    };
    if let Some(gid) = supervisor_id {
        retain(world, ObjectKind::Gate, gid);
        world.tasks[new_task as usize].supervisor = Some(gid);
    }
    if world.score.phase == Phase::M6Hearth {
        world.score.m6.spawns += 1;
    }
    Outcome::Spawn(born(new_task, entry, sp, arg0, 0, 0, name), new_task as u64)
}

/// The most folders there can be rules for.
const MAX_FOLDERS: usize = 64;

/// The rights of a confined Task: nothing but what lies under `folder`, or nothing at all
/// when it is empty.
fn confinement(world: &mut World, folder: &str) -> Result<AppSandbox, u64> {
    let mut rules = Vec::new();
    if !folder.is_empty() {
        // The home folder, or one folder straight under it: nothing leads elsewhere.
        if folder != "/home" {
            let name = folder.strip_prefix("/home/").ok_or(ERR_DENIED)?;
            if name.is_empty() || name.contains('/') || name == "." || name == ".." {
                return Err(ERR_DENIED);
            }
        }
        let kept = match world.folders.iter().find(|f| **f == folder) {
            Some(kept) => *kept,
            None => {
                if world.folders.len() >= MAX_FOLDERS {
                    return Err(ERR_NOMEM);
                }
                let kept: &'static str = String::from(folder).leak();
                world.folders.push(kept);
                kept
            }
        };
        rules.push(kept);
    }
    Ok(AppSandbox {
        file_read: rules.clone(),
        file_write: rules,
        udp: false,
        tcp: false,
        devices: Vec::new(),
        registry: Vec::new(),
        gates: Vec::new(),
    })
}

/// [`sys_spawn`] of a Task that is confined before it has run at all. `what` names the
/// program and the folder, with a NUL between them.
fn sys_spawn_confined(
    world: &mut World,
    task: u32,
    what_ptr: u64,
    what_len: u64,
    supervisor: u64,
    arg0: u64,
) -> Outcome {
    let (raw, n) = match user_str(what_ptr, what_len) {
        Ok(v) => v,
        Err(rc) => return Outcome::Done(rc),
    };
    let Some(cut) = raw[..n].iter().position(|&b| b == 0) else {
        return Outcome::Done(ERR_FAULT);
    };
    let Ok(folder) = core::str::from_utf8(&raw[cut + 1..n]) else {
        return Outcome::Done(ERR_FAULT);
    };
    let sandbox = match confinement(world, folder) {
        Ok(sandbox) => sandbox,
        Err(rc) => return Outcome::Done(rc),
    };
    // The name is the first part of what was given.
    let outcome = sys_spawn(world, task, what_ptr, cut as u64, supervisor, arg0);
    if let Outcome::Spawn(_, child) = &outcome {
        world.tasks[*child as usize].sandbox = Some(sandbox);
    }
    outcome
}

/// Entry from a syscall. May block the current Weave.
#[allow(clippy::too_many_arguments)]
pub fn syscall(weave: u32, task: u32, num: u64, a0: u64, a1: u64, a2: u64, a3: u64) -> Outcome {
    let mut wakes = [None; zelqa_sched::MAX_WEAVES];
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
    match outcome {
        Outcome::Spawn(born, task_id) => match crate::weave::spawn_born(&born) {
            Ok(_) => Outcome::Done(task_id),
            Err(_) => {
                // No Weave was created: drop the supervisor reference, close any
                // inherited pipe ends and queue the address space for reaping.
                let mut w = IPC.lock();
                let tid = task_id as u32;
                let supervisor = w.tasks[tid as usize].supervisor.take();
                if let Some(gid) = supervisor {
                    release(&mut w, ObjectKind::Gate, gid);
                }
                crate::unix::pipe_on_task_end(tid);
                abandon_task(&mut w, tid);
                Outcome::Done(ERR_NOMEM)
            }
        },
        other => other,
    }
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
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
    nw: &mut usize,
) -> Outcome {
    if world.score.phase == Phase::SysFuzz
        && matches!(
            num,
            SYS_SPAWN
                | SYS_SPAWN_CMD
                | SYS_SPAWN_CONFINED
                | SYS_APP_START
                | SYS_APP_STOP
                | SYS_APP_UNINSTALL
                | SYS_NET_OPEN
                | SYS_FS_MKDIR
                | SYS_FS_REMOVE
                | SYS_FS_RENAME
                | SYS_FS_WRITE
                | SYS_FS_WRITEPATH
                | SYS_PIPE_CREATE
                | SYS_SYSTEM_SET
        )
    {
        note_denied(world);
        return Outcome::Done(ERR_DENIED);
    }
    if is_sandboxed(world, task) {
        let blocked = matches!(
            num,
            SYS_SPAWN
                | SYS_SPAWN_CMD
                | SYS_SPAWN_CONFINED
                | SYS_REG_REGISTER
                | SYS_INITRD_LIST
                | SYS_NET_OPEN
                | SYS_NET_RX
                | SYS_NET_TX
                | SYS_APP_START
                | SYS_APP_UNINSTALL
                | SYS_DMA_ALLOC
                | SYS_SYSTEM_SET
                | SYS_TTY_READ
        );
        if blocked {
            note_denied(world);
            return Outcome::Done(ERR_DENIED);
        }
    }
    let rc = match num {
        SYS_RANDOM => sys_random(a0, a1),
        SYS_SYSTEM_SET => sys_system_set(world, task, a0, a1, a2),
        SYS_APP_LIST => sys_app_list(world, a0, a1, a2),
        SYS_APP_START => return sys_app_start(world, task, a0, a1, a2, a3),
        SYS_APP_STOP => sys_app_stop(world, task, a0, wakes, nw),
        SYS_APP_UNINSTALL => sys_app_uninstall(world, task, a0, a1),
        SYS_FILE_PICK => sys_file_pick(world, task, a0, a1, a2, a3),
        SYS_FILE_REVOKE => sys_file_revoke(world, task, a0, a1),
        SYS_FILE_READ => sys_file_read(world, task, a0, a1, a2, a3),
        SYS_FILE_WRITE => sys_file_write(world, task, a0, a1, a2, a3),
        SYS_GATE_CREATE => sys_gate_create(world, task),
        SYS_SEND => return sys_send(world, weave, task, a0, a1, a2, a3, wakes, nw),
        SYS_TRY_SEND => {
            let full = gate_index(world, task, a0, SEND)
                .is_ok_and(|gate| world.gates[gate].inner.is_full());
            if full {
                ERR_AGAIN
            } else {
                return sys_send(world, weave, task, a0, a1, a2, a3, wakes, nw);
            }
        }
        SYS_BELL => sys_bell(world, task, a0, a1),
        SYS_INVITE => sys_invite(world, task, a0, a1),
        SYS_HOST => sys_host(world, task),
        SYS_MEM_UNMAP => sys_mem_unmap(world, task, a0),
        SYS_SHARE => sys_share(world, task, a0),
        SYS_RECV => return sys_recv(world, weave, task, a0, a1, a2, a3, wakes, nw),
        SYS_CALL => return sys_call(world, weave, task, a0, a1, a2, wakes, nw),
        SYS_REPLY => return sys_reply(world, weave, task, a0, a1, a2, wakes, nw),
        SYS_MEM_CREATE => sys_mem_create(world, task, a0),
        SYS_MEM_MAP => sys_mem_map(world, task, a0, a1),
        SYS_REG_REGISTER => sys_reg_register(world, task, a0, a1, a2, a3 == 1),
        SYS_REG_LOOKUP => sys_reg_lookup(world, task, a0, a1),
        SYS_CLOSE => sys_close(world, task, a0),
        SYS_HEAP_GROW => sys_heap_grow(world, task, a0),
        SYS_INITRD_LIST => sys_initrd_list(world, a0, a1, a2),
        SYS_INITRD_READ => sys_initrd_read(world, task, a0, a1, a2, a3),
        SYS_SPAWN => return sys_spawn(world, task, a0, a1, a2, a3),
        SYS_SPAWN_CONFINED => return sys_spawn_confined(world, task, a0, a1, a2, a3),
        SYS_DEV_LIST => sys_dev_list(world, a0, a1, a2),
        SYS_DEV_OPEN => sys_dev_open(world, task, a0, a1, a2),
        SYS_DEV_MMIO => sys_dev_mmio(world, task, a0, a1),
        SYS_DEV_IRQ => sys_dev_irq(world, task, a0, a1),
        SYS_DMA_ALLOC => sys_dma_alloc(world, task, a0, a1),
        SYS_DEV_CONFIG => sys_dev_config(world, task, a0, a1, a2, a3),
        SYS_PORT => sys_port(world, task, a0, a1, a2),
        SYS_TIME => crate::time::now(),
        SYS_RADIO => sys_radio(world, task, a0, a1, a2),
        SYS_DEV_RESET => sys_dev_reset(world, task, a0, a1),
        SYS_CLOCK => crate::time::wall().unwrap_or(ERR_NOT_FOUND),
        SYS_USAGE => sys_usage(world, task, a0),
        SYS_INSPECT_GRANT => sys_inspect_grant(world, task, a0),
        SYS_NET_GRANT => sys_net_grant(world, task, a0),
        SYS_TASK_LIST => sys_task_list(world, task, a0, a1),
        SYS_ALARM => sys_alarm(world, task, a0, a1),
        SYS_PENDING => match gate_index(world, task, a0, RECV) {
            Ok(gate) => {
                let g = &world.gates[gate];
                g.inner.len() as u64 + u64::from(g.send_waiter.is_some())
            }
            Err(rc) => {
                if rc == ERR_DENIED {
                    note_denied(world);
                }
                rc
            }
        },
        SYS_DISPLAY_GRANT => sys_display_grant(world, task, a0),
        SYS_DISPLAY_MAP => sys_display_map(world, task, a0, a1),
        SYS_FS_OPEN | SYS_FS_READ | SYS_FS_WRITE | SYS_FS_CLOSE | SYS_FS_STAT | SYS_FS_LIST
        | SYS_FS_MKDIR | SYS_FS_REMOVE | SYS_FS_RENAME | SYS_FS_READPATH | SYS_FS_WRITEPATH
        | SYS_FS_SEEK => crate::unix::syscall(world, task, num, a0, a1, a2, a3),
        SYS_PIPE_CREATE => match crate::unix::pipe_create(task) {
            Ok(id) => {
                if world.score.phase == Phase::Unix {
                    world.score.unix_pipes += 1;
                }
                id
            }
            Err(rc) => rc,
        },
        SYS_PIPE_READ => {
            let rc = crate::unix::pipe_read(task, a0, a1, a2);
            if rc == ERR_AGAIN && world.score.phase != Phase::SysFuzz {
                world.waiting[weave as usize] = Some(Wait::PipeRead {
                    pipe: a0,
                    buf: a1,
                    cap: a2,
                });
                crate::weave::mark_blocking(weave);
                return Outcome::Block;
            }
            rc
        }
        SYS_PIPE_WRITE => {
            let rc = crate::unix::pipe_write(task, a0, a1, a2);
            if rc > 0 && rc <= 256 * 1024 {
                wake_pipe_waiters(world, a0, wakes, nw);
            }
            rc
        }
        SYS_PIPE_CLOSE => {
            let rc = crate::unix::pipe_close(task, a0, a1);
            if rc == 0 {
                wake_pipe_waiters(world, a0, wakes, nw);
            }
            rc
        }
        SYS_SPAWN_CMD => return sys_spawn_cmd(world, task, a0),
        SYS_CMDLINE => sys_cmdline(world, task, a0, a1),
        SYS_TTY_READ => sys_tty_read(a0, a1),
        SYS_NET_OPEN | SYS_NET_INFO | SYS_NET_RX | SYS_NET_TX | SYS_SOCK_OPEN | SYS_SOCK_BIND
        | SYS_SOCK_CONNECT | SYS_SOCK_SEND | SYS_SOCK_RECV | SYS_SOCK_CLOSE | SYS_SOCK_POLL => {
            crate::net::syscall(world, task, num, a0, a1, a2, a3)
        }
        _ => ERR_UNKNOWN,
    };
    Outcome::Done(rc)
}

/// Wakes weaves blocked in `SYS_PIPE_READ` on `pipe` after data or EOF arrives.
fn wake_pipe_waiters(
    world: &World,
    pipe: u64,
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
    nw: &mut usize,
) {
    for (i, wait) in world.waiting.iter().enumerate() {
        if let Some(Wait::PipeRead { pipe: p, .. }) = wait
            && *p == pipe
        {
            push_wake(wakes, nw, i as u32);
        }
    }
}

/// Copies this Task's command line (NUL-separated argv) into user memory.
fn sys_cmdline(world: &World, task: u32, ptr: u64, cap: u64) -> u64 {
    let Some(t) = world.tasks.get(task as usize).filter(|t| t.live) else {
        return ERR_BAD_HANDLE;
    };
    let len = usize::from(t.cmdline_len);
    if cap < len as u64 {
        return ERR_TOO_BIG;
    }
    if len == 0 {
        return 0;
    }
    match copy_to_user(ptr, &t.cmdline[..len]) {
        Ok(()) => len as u64,
        Err(rc) => rc,
    }
}

/// Reads typed console bytes for the calling Task (non-blocking).
fn sys_tty_read(ptr: u64, cap: u64) -> u64 {
    let cap = cap.min(256) as usize;
    if cap == 0 {
        return 0;
    }
    if !paging::user_writable(ptr, cap as u64) {
        return ERR_FAULT;
    }
    let mut buf = [0u8; 256];
    let mut n = 0usize;
    while n < cap {
        let Some(b) = crate::log::read_char() else {
            break;
        };
        buf[n] = b;
        n += 1;
    }
    if n == 0 {
        return ERR_AGAIN;
    }
    match copy_to_user(ptr, &buf[..n]) {
        Ok(()) => {
            crate::log::echo_bytes(&buf[..n]);
            n as u64
        }
        Err(rc) => rc,
    }
}

/// Spawns an initrd ELF as a Task with a command line and pipe ends (M9 T4).
fn sys_spawn_cmd(world: &mut World, task: u32, params_ptr: u64) -> Outcome {
    if !paging::user_range_ok(params_ptr, 56) {
        return Outcome::Done(ERR_FAULT);
    }
    let mut raw = [0u8; 56];
    if !crate::arch::user_copy(raw.as_mut_ptr(), params_ptr as *const u8, 56) {
        return Outcome::Done(ERR_FAULT);
    }
    let field = |i: usize| {
        let mut b = [0u8; 8];
        b.copy_from_slice(&raw[i * 8..i * 8 + 8]);
        u64::from_le_bytes(b)
    };
    let (name_ptr, name_len, supervisor, cmd_ptr, cmd_len, stdin_id, stdout_id) = (
        field(0),
        field(1),
        field(2),
        field(3),
        field(4),
        field(5),
        field(6),
    );
    let (name_raw, n) = match user_str(name_ptr, name_len) {
        Ok(v) => v,
        Err(rc) => return Outcome::Done(rc),
    };
    let Ok(path) = core::str::from_utf8(&name_raw[..n]) else {
        return Outcome::Done(ERR_FAULT);
    };
    if cmd_len > CMD_MAX as u64 {
        return Outcome::Done(ERR_TOO_BIG);
    }
    let mut cmdline = [0u8; CMD_MAX];
    if cmd_len > 0 {
        if !paging::user_range_ok(cmd_ptr, cmd_len) {
            return Outcome::Done(ERR_FAULT);
        }
        if !crate::arch::user_copy(cmdline.as_mut_ptr(), cmd_ptr as *const u8, cmd_len as usize) {
            return Outcome::Done(ERR_FAULT);
        }
    }
    if ensure_initrd(world).is_err() {
        return Outcome::Done(ERR_UNKNOWN);
    }
    let (entry_name, data) = {
        let Some(archive) = world.initrd.as_ref() else {
            return Outcome::Done(ERR_UNKNOWN);
        };
        let Some(entry) = archive.entries().iter().find(|e| e.name == path) else {
            return Outcome::Done(ERR_NOT_FOUND);
        };
        (entry.name, entry.data)
    };
    if Elf::parse(data, machine()).is_err() {
        return Outcome::Done(ERR_FAULT);
    }
    let supervisor_id = if supervisor != 0 {
        match gate_index(world, task, supervisor, SEND) {
            Ok(gate) => Some(gate as u32),
            Err(rc) => return Outcome::Done(rc),
        }
    } else {
        None
    };
    let Ok(new_task) = create_task(world) else {
        return Outcome::Done(ERR_NOMEM);
    };
    let (entry, sp) = match prepare_bytes(world, new_task, data) {
        Ok(v) => v,
        Err(_) => {
            abandon_task(world, new_task);
            return Outcome::Done(ERR_NOMEM);
        }
    };
    {
        let t = &mut world.tasks[new_task as usize];
        t.name = entry_name;
        t.cmdline = cmdline;
        t.cmdline_len = cmd_len as u16;
    }
    if stdin_id != 0
        && let Err(rc) = crate::unix::pipe_inherit(task, new_task, stdin_id, false)
    {
        abandon_task(world, new_task);
        return Outcome::Done(rc);
    }
    if stdout_id != 0
        && let Err(rc) = crate::unix::pipe_inherit(task, new_task, stdout_id, true)
    {
        crate::unix::pipe_on_task_end(new_task);
        abandon_task(world, new_task);
        return Outcome::Done(rc);
    }
    if let Some(gid) = supervisor_id {
        retain(world, ObjectKind::Gate, gid);
        world.tasks[new_task as usize].supervisor = Some(gid);
    }
    if world.score.phase == Phase::Unix {
        world.score.unix_children += 1;
    }
    Outcome::Spawn(
        born(new_task, entry, sp, stdin_id, stdout_id, 0, entry_name),
        new_task as u64,
    )
}

fn push_wake(wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES], nw: &mut usize, id: u32) {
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
    if len > 0 && !crate::arch::user_copy(buf.as_mut_ptr(), ptr as *const u8, len as usize) {
        return Err(ERR_FAULT);
    }
    Ok(buf)
}

fn copy_to_user(ptr: u64, bytes: &[u8]) -> Result<(), u64> {
    if bytes.is_empty() {
        return Ok(());
    }
    // User code and read-only pages are not writable from the kernel (CR0.WP,
    // AArch64 AP[2]). Reject them before the store, and still catch a fault so
    // a missed check returns an error instead of halting (D68).
    if !paging::user_writable(ptr, bytes.len() as u64) {
        return Err(ERR_FAULT);
    }
    if !crate::arch::user_copy(ptr as *mut u8, bytes.as_ptr(), bytes.len()) {
        return Err(ERR_FAULT);
    }
    Ok(())
}

fn write_u64_user(ptr: u64, value: u64) -> Result<(), u64> {
    // A null pointer is not a successful store. Callers that have nothing to
    // write skip this function; callers that have a capability must not mint
    // it into a slot the user can never name.
    if ptr == 0 || !paging::user_writable(ptr, 8) {
        return Err(ERR_FAULT);
    }
    let bytes = value.to_ne_bytes();
    if !crate::arch::user_copy(ptr as *mut u8, bytes.as_ptr(), 8) {
        return Err(ERR_FAULT);
    }
    Ok(())
}

fn ledger_err(err: zelqa_ledger::Error) -> u64 {
    match err {
        zelqa_ledger::Error::BadHandle => ERR_BAD_HANDLE,
        zelqa_ledger::Error::Denied | zelqa_ledger::Error::NotSubset => ERR_DENIED,
        zelqa_ledger::Error::Exhausted => ERR_NOMEM,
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
        world.tasks[task as usize].ledger.refund_gate();
        return ERR_NOMEM;
    };
    world.gates[id as usize].owner = task;
    match mint(
        world,
        task,
        ObjectId {
            kind: ObjectKind::Gate,
            id,
        },
        SEND | RECV | REPLY | GRANT,
    ) {
        Ok(h) => {
            world.gates[id as usize].charged = true;
            h
        }
        Err(_) => {
            world.gates[id as usize].live = false;
            world.tasks[task as usize].ledger.refund_gate();
            ERR_NOMEM
        }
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
        world.tasks[task as usize].ledger.refund_memory(bytes);
        return ERR_NOMEM;
    };
    world.mems[id as usize].owner = task;
    match mint(
        world,
        task,
        ObjectId {
            kind: ObjectKind::Memory,
            id,
        },
        MAP | READ | WRITE | GRANT,
    ) {
        Ok(h) => {
            world.mems[id as usize].charged = true;
            h
        }
        Err(_) => {
            release(world, ObjectKind::Memory, id);
            // alloc left refs at 0, so release will not free the frames.
            free_frames(&core::mem::take(&mut world.mems[id as usize].frames));
            world.mems[id as usize].live = false;
            world.tasks[task as usize].ledger.refund_memory(bytes);
            ERR_NOMEM
        }
    }
}

fn sys_mem_map(world: &mut World, task: u32, handle: u64, va: u64) -> u64 {
    let h = Handle::from_raw(handle);
    // Mapping hands out the bytes, so Read is required as well as Map (D71).
    let need = rights(MAP | READ);
    let (object, have) = match world.tasks[task as usize].ledger.lookup(h, need) {
        Ok(v) => v,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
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
    if world.tasks[task as usize].shm.len() >= MAX_SHM_MAPS {
        return ERR_NOMEM;
    }
    let pages = mem.frames.len() as u64;
    let space = world.tasks[task as usize].space;
    for (i, &frame) in mem.frames.iter().enumerate() {
        let i = i as u64;
        if paging::map_user_space(space, va + i * PAGE_4K, frame, PAGE_4K, flags).is_err() {
            paging::unmap_user_range(space, va, i);
            return ERR_FAULT;
        }
    }
    retain(world, ObjectKind::Memory, object.id);
    world.tasks[task as usize].shm.push(ShmMap {
        va,
        mem: object.id,
        pages,
    });
    0
}

/// Takes away the shared mapping that starts at `va`.
fn sys_mem_unmap(world: &mut World, task: u32, va: u64) -> u64 {
    let maps = &mut world.tasks[task as usize].shm;
    let Some(at) = maps.iter().position(|m| m.va == va) else {
        return ERR_NOT_FOUND;
    };
    let map = maps.swap_remove(at);
    // As in `unmap_shared`: no translation may point at a page that is freed.
    paging::unmap_user_range(world.tasks[task as usize].space, map.va, map.pages);
    release(world, ObjectKind::Memory, map.mem);
    0
}

/// Removes every shared mapping of an ending Task, then drops the references
/// the mappings held. The order matters: a page may only be freed once no
/// translation points at it.
fn unmap_shared(world: &mut World, task: u32) {
    let space = world.tasks[task as usize].space;
    for map in core::mem::take(&mut world.tasks[task as usize].shm) {
        paging::unmap_user_range(space, map.va, map.pages);
        release(world, ObjectKind::Memory, map.mem);
    }
}

/// Objects charged to an ended Task must not later be refunded to whichever
/// Task reuses its slot.
fn forget_charges(world: &mut World, task: u32) {
    for g in world.gates.iter_mut().filter(|g| g.owner == task) {
        g.charged = false;
    }
    for m in world.mems.iter_mut().filter(|m| m.owner == task) {
        m.charged = false;
    }
}

/// Copies the display handle into a Task the caller spawned. The copy has no
/// Grant, and the caller keeps its own, so it can serve a restarted child.
fn sys_display_grant(world: &mut World, task: u32, child: u64) -> u64 {
    let allowed = world.tasks[task as usize]
        .ledger
        .rights_of_kind(ObjectKind::Display)
        .is_some_and(|r| r.contains(rights(GRANT)));
    let is_child = world
        .tasks
        .get(child as usize)
        .is_some_and(|t| t.live && t.parent == Some(task));
    if !allowed || !is_child {
        note_denied(world);
        return ERR_DENIED;
    }
    let object = ObjectId {
        kind: ObjectKind::Display,
        id: 0,
    };
    match mint(world, child as u32, object, MAP) {
        Ok(_) => 0,
        Err(_) => ERR_NOMEM,
    }
}

/// Only for the Task that has the screen and the one it lets look: what others do on the
/// machine is not for all.
fn sys_usage(world: &mut World, task: u32, what: u64) -> u64 {
    let asks = &world.tasks[task as usize];
    if asks.display_map.is_none() && !asks.may_inspect {
        note_denied(world);
        return ERR_DENIED;
    }
    match what {
        USAGE_BUSY_NS => crate::weave::busy().0,
        USAGE_CPUS => crate::weave::busy().1,
        USAGE_MEMORY => crate::memory::footprint_bytes(),
        USAGE_MEMORY_TOTAL => crate::memory::total_bytes(),
        USAGE_ONLINE => (0..crate::smp::MAX_CPUS)
            .filter(|&cpu| crate::smp::is_online(cpu))
            .count() as u64,
        _ => ERR_NOT_FOUND,
    }
}

/// The display lets one app it has started reach the network.
fn sys_net_grant(world: &mut World, task: u32, child: u64) -> u64 {
    let allowed = world.tasks[task as usize].display_map.is_some();
    let is_child = world
        .tasks
        .get(child as usize)
        .is_some_and(|t| t.live && t.parent == Some(task));
    if !allowed || !is_child {
        note_denied(world);
        return ERR_DENIED;
    }
    world.tasks[child as usize].may_net = true;
    0
}

fn sys_inspect_grant(world: &mut World, task: u32, child: u64) -> u64 {
    let allowed = world.tasks[task as usize].display_map.is_some();
    let is_child = world
        .tasks
        .get(child as usize)
        .is_some_and(|t| t.live && t.parent == Some(task));
    if !allowed || !is_child {
        note_denied(world);
        return ERR_DENIED;
    }
    world.tasks[child as usize].may_inspect = true;
    0
}

/// The records of all live Tasks, as many as fit; the number written.
fn sys_task_list(world: &mut World, task: u32, ptr: u64, cap: u64) -> u64 {
    if !world.tasks[task as usize].may_inspect {
        note_denied(world);
        return ERR_DENIED;
    }
    let mut out = Vec::new();
    let mut count = 0;
    for (id, t) in world.tasks.iter().enumerate().filter(|t| t.1.live) {
        if out.len() + TASK_RECORD > cap as usize {
            break;
        }
        let owned = t.frames.iter().filter(|f| f.1 != 0).count() as u64 * PAGE_4K;
        let mut record = [0u8; TASK_RECORD];
        record[0..4].copy_from_slice(&(id as u32).to_le_bytes());
        record[4..8].copy_from_slice(&t.parent.unwrap_or(u32::MAX).to_le_bytes());
        record[8..12].copy_from_slice(&(t.arg as u32).to_le_bytes());
        record[16..24].copy_from_slice(&owned.to_le_bytes());
        record[24..32].copy_from_slice(&crate::weave::task_time(id).to_le_bytes());
        let name = t.name.as_bytes();
        let n = name.len().min(32);
        record[32..32 + n].copy_from_slice(&name[..n]);
        out.extend_from_slice(&record);
        count += 1;
    }
    match copy_to_user(ptr, &out) {
        Ok(()) => count,
        Err(rc) => rc,
    }
}

/// Maps the framebuffer into the calling Task, if it holds the display handle
/// and no other Task has the screen.
fn sys_display_map(world: &mut World, task: u32, va: u64, info_ptr: u64) -> u64 {
    let allowed = world.tasks[task as usize]
        .ledger
        .rights_of_kind(ObjectKind::Display)
        .is_some_and(|r| r.contains(rights(MAP)));
    if !allowed {
        note_denied(world);
        return ERR_DENIED;
    }
    if world
        .tasks
        .iter()
        .any(|t| t.live && t.display_map.is_some())
    {
        return ERR_BUSY;
    }
    let Some(screen) = crate::screen::hardware() else {
        return ERR_NOT_FOUND;
    };
    if !va.is_multiple_of(PAGE_4K) || va < USER_BASE || !screen.base.is_multiple_of(PAGE_4K) {
        return ERR_FAULT;
    }
    if !paging::user_writable(info_ptr, 16) {
        return ERR_FAULT;
    }
    let space = world.tasks[task as usize].space;
    let pages = screen.bytes.div_ceil(PAGE_4K);
    // The same memory type as the kernel's own mapping of the framebuffer.
    let flags = Flags {
        write: true,
        execute: false,
        user: true,
        device: true,
    };
    for i in 0..pages {
        let pa = screen.base + i * PAGE_4K;
        if paging::map_user_space(space, va + i * PAGE_4K, pa, PAGE_4K, flags).is_err() {
            paging::unmap_user_range(space, va, i);
            return ERR_FAULT;
        }
    }
    let mut info = [0u8; 16];
    for (slot, word) in info.chunks_mut(4).zip(screen.info) {
        slot.copy_from_slice(&word.to_le_bytes());
    }
    if let Err(rc) = copy_to_user(info_ptr, &info) {
        paging::unmap_user_range(space, va, pages);
        return rc;
    }
    world.tasks[task as usize].display_map = Some((va, pages));
    crate::screen::set_handed_over(true);
    0
}

/// Sequence number carried by device interrupt events.
static IRQ_SEQ: AtomicU32 = AtomicU32::new(1);

/// Sends one 8-byte interrupt event (`device` u32, sequence u32) on `gate` and
/// wakes a waiting receiver. Called by the kernel's device interrupt paths.
pub fn deliver_device_irq(gate: u32, device: u32) -> bool {
    let seq = IRQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut wake = None;
    let sent = {
        let mut w = IPC.lock();
        match w.gates.get_mut(gate as usize).filter(|g| g.live) {
            Some(g) => {
                let mut msg = Message {
                    bytes: [0u8; MSG_BYTES],
                    len: 8,
                    extra: None,
                    call: false,
                };
                msg.bytes[0..4].copy_from_slice(&device.to_le_bytes());
                msg.bytes[4..8].copy_from_slice(&seq.to_le_bytes());
                if g.inner.send(msg).is_ok() {
                    wake = g.recv_waiter.take();
                    true
                } else {
                    false
                }
            }
            None => false,
        }
    };
    if let Some(id) = wake {
        crate::weave::wake(id);
    }
    sent
}

/// The next time an alarm goes off, or `u64::MAX`: read on every tick without a lock.
static NEXT_ALARM: AtomicU64 = AtomicU64::new(u64::MAX);

/// When the next alarm goes off (`time::now`), if one is set.
pub fn next_alarm() -> Option<u64> {
    Some(NEXT_ALARM.load(Ordering::Acquire)).filter(|&at| at != u64::MAX)
}

/// Replaces the alarm of `gate`. False when every place is taken.
fn set_alarm(world: &mut World, gate: u32, at: Option<u64>) -> bool {
    let mine = |a: &Option<(u32, u64)>| a.is_some_and(|(g, _)| g == gate);
    if let Some(slot) = world.alarms.iter_mut().find(|a| mine(a)) {
        *slot = None;
    }
    let mut ok = true;
    if let Some(at) = at {
        match world.alarms.iter_mut().find(|a| a.is_none()) {
            Some(slot) => *slot = Some((gate, at)),
            None => ok = false,
        }
    }
    let next = world.alarms.iter().flatten().map(|a| a.1).min();
    NEXT_ALARM.store(next.unwrap_or(u64::MAX), Ordering::Release);
    ok
}

/// `SYS_ALARM`: one message of a single zero byte to `handle` after `delay` nanoseconds; 0 calls it off.
/// Tells the Gate that `gate`'s owner waits at that something came to `gate`. Returns the
/// Weave to wake. Whoever has something waiting is awake, or will be, and looks for itself.
fn ring_bell(world: &mut World, gate: usize) -> Option<u32> {
    let rung = world.gates[gate].bell? as usize;
    if !world.gates[rung].live || !world.gates[rung].inner.is_empty() {
        return None;
    }
    let bell = Message {
        bytes: [1; MSG_BYTES],
        len: 1,
        extra: None,
        call: false,
    };
    world.gates[rung].inner.send(bell).ok()?;
    world.gates[rung].recv_waiter.take()
}

/// Both Gates must be the caller's to receive from.
fn sys_bell(world: &mut World, task: u32, from: u64, rung: u64) -> u64 {
    let mine = |w: &World, h| gate_index(w, task, h, RECV);
    match (mine(world, from), mine(world, rung)) {
        (Ok(a), Ok(b)) if a != b => {
            world.gates[a].bell = Some(b as u32);
            0
        }
        (Ok(_), Ok(_)) => ERR_BUSY,
        (Err(rc), _) | (_, Err(rc)) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            rc
        }
    }
}

/// The caller must own the Gate, and the Task must be its child.
fn sys_invite(world: &mut World, task: u32, child: u64, handle: u64) -> u64 {
    let gate = match gate_index(world, task, handle, RECV) {
        Ok(gate) => gate as u32,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return rc;
        }
    };
    let is_child = |t: &&mut Task| t.live && t.parent == Some(task);
    let Some(guest) = world.tasks.get_mut(child as usize).filter(is_child) else {
        note_denied(world);
        return ERR_DENIED;
    };
    let before = guest.host.replace(gate);
    retain(world, ObjectKind::Gate, gate);
    if let Some(old) = before {
        release(world, ObjectKind::Gate, old);
    }
    // When the caller ends, a send fails instead of waiting for ever.
    world.gates[gate as usize].inbox_of = Some(task);
    0
}

/// The caller must be the one who reads the Gate. The new handle can send and be given
/// away, and nothing else; a send on it fails once the caller has ended.
fn sys_share(world: &mut World, task: u32, handle: u64) -> u64 {
    let gate = match gate_index(world, task, handle, RECV) {
        Ok(gate) => gate as u32,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return rc;
        }
    };
    let object = ObjectId {
        kind: ObjectKind::Gate,
        id: gate,
    };
    match mint(world, task, object, SEND | GRANT) {
        Ok(copy) => {
            world.gates[gate as usize].inbox_of = Some(task);
            copy
        }
        Err(_) => ERR_NOMEM,
    }
}

/// Once: the handle is the child's from then on.
fn sys_host(world: &mut World, task: u32) -> u64 {
    let Some(gate) = world.tasks[task as usize].host.take() else {
        return ERR_NOT_FOUND;
    };
    let object = ObjectId {
        kind: ObjectKind::Gate,
        id: gate,
    };
    let minted = mint(world, task, object, SEND);
    release(world, ObjectKind::Gate, gate);
    minted.unwrap_or(ERR_NOMEM)
}

fn sys_alarm(world: &mut World, task: u32, handle: u64, delay: u64) -> u64 {
    let gate = match gate_index(world, task, handle, RECV) {
        Ok(gate) => gate as u32,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return rc;
        }
    };
    let at = (delay != 0).then(|| crate::time::now().saturating_add(delay).min(u64::MAX - 1));
    if !set_alarm(world, gate, at) {
        return ERR_NOMEM;
    }
    // The boot CPU keeps the time; it may be asleep with its timer stopped.
    if at.is_some() && crate::smp::current_cpu() != 0 {
        crate::smp::send_ipi(0, crate::smp::IPI_VECTOR);
    }
    0
}

/// Called from the boot CPU's timer interrupt: delivers the alarms that are due.
pub fn ring_alarms(now: u64) {
    if now < NEXT_ALARM.load(Ordering::Acquire) {
        return;
    }
    let mut wakes = [None; MAX_ALARMS];
    {
        let mut w = IPC.lock();
        for (i, wake) in wakes.iter_mut().enumerate() {
            let Some((gate, _)) = w.alarms[i].filter(|a| a.1 <= now) else {
                continue;
            };
            let g = &mut w.gates[gate as usize];
            let empty = Message {
                bytes: [0; MSG_BYTES],
                len: 1,
                extra: None,
                call: false,
            };
            if g.inner.send(empty).is_ok() {
                *wake = g.recv_waiter.take();
                set_alarm(&mut w, gate, None);
            } else {
                // The queue is full: its owner is busy. Try again in 10 ms.
                set_alarm(&mut w, gate, Some(now + 10_000_000));
            }
        }
    }
    for id in wakes.into_iter().flatten() {
        crate::weave::wake(id);
    }
}

/// The manifest sandbox of a live sandboxed Task, if any.
fn sandbox_of(world: &World, task: u32) -> Option<&AppSandbox> {
    world
        .tasks
        .get(task as usize)
        .filter(|t| t.live)
        .and_then(|t| t.sandbox.as_ref())
}

fn is_sandboxed(world: &World, task: u32) -> bool {
    sandbox_of(world, task).is_some()
}

/// Path permission check for the Unix filesystem syscalls (M14 T3).
pub(crate) fn sandbox_path_allowed(world: &World, task: u32, path: &str, write: bool) -> bool {
    match sandbox_of(world, task) {
        None => true,
        Some(sb) => sb.allows_path(path, write),
    }
}

/// Socket permission check for `SYS_SOCK_OPEN` (M14 T3).
pub(crate) fn sandbox_net_allowed(world: &World, task: u32, kind: u64) -> bool {
    if world.tasks.get(task as usize).is_some_and(|t| t.may_net) {
        return true;
    }
    match sandbox_of(world, task) {
        None => true,
        Some(sb) => sb.allows_socket(kind),
    }
}

/// Device permission check for `SYS_DEV_OPEN` (M14 T3).
fn sandbox_device_allowed(world: &World, task: u32, vendor: u16, device: u16) -> bool {
    match sandbox_of(world, task) {
        None => true,
        Some(sb) => sb.allows_device(vendor, device),
    }
}

/// True when a `SYS_APP_STOP` request is outstanding; read without locks on
/// the normal syscall path.
static STOP_PENDING: AtomicBool = AtomicBool::new(false);

pub fn stop_check_needed() -> bool {
    STOP_PENDING.load(Ordering::Acquire)
}

/// Consumes a stop request for `task`. Used by the syscall entry path (M14 T3).
pub fn take_stop_request(task: u32) -> bool {
    if !STOP_PENDING.load(Ordering::Acquire) {
        return false;
    }
    let mut w = IPC.lock();
    let hit = match w.tasks.get_mut(task as usize).filter(|t| t.live) {
        Some(t) if t.stop_requested => {
            t.stop_requested = false;
            true
        }
        _ => false,
    };
    if !w.tasks.iter().any(|t| t.live && t.stop_requested) {
        STOP_PENDING.store(false, Ordering::Release);
    }
    hit
}

fn now_ms() -> u64 {
    crate::time::now() / 1_000_000
}

/// `SYS_RANDOM`: fills up to 4096 bytes of user memory from the kernel RNG.
fn sys_random(ptr: u64, len: u64) -> u64 {
    if len > 4096 {
        return ERR_TOO_BIG;
    }
    let mut buf = alloc::vec![0u8; len as usize];
    crate::rng::fill(&mut buf);
    match copy_to_user(ptr, &buf) {
        Ok(()) => len,
        Err(rc) => rc,
    }
}

/// `SYS_APP_LIST`: copies the manifest name of verified app package `index`.
fn sys_app_list(world: &mut World, index: u64, ptr: u64, cap: u64) -> u64 {
    if ensure_initrd(world).is_err() {
        return ERR_UNKNOWN;
    }
    let names = match world.initrd.as_ref() {
        Some(archive) => apps::app_names(archive),
        None => return ERR_UNKNOWN,
    };
    let Some(name) = names.get(index as usize) else {
        return ERR_NOT_FOUND;
    };
    if cap < name.len() as u64 {
        return ERR_TOO_BIG;
    }
    match copy_to_user(ptr, name.as_bytes()) {
        Ok(()) => name.len() as u64,
        Err(rc) => rc,
    }
}

/// `SYS_APP_START`: verifies the signed package by name or path and starts it
/// as a Task whose sandbox is its manifest permission set (M14 T3).
fn sys_app_start(
    world: &mut World,
    task: u32,
    name_ptr: u64,
    name_len: u64,
    supervisor: u64,
    arg0: u64,
) -> Outcome {
    if is_sandboxed(world, task) {
        note_denied(world);
        return Outcome::Done(ERR_DENIED);
    }
    let (raw, n) = match user_str(name_ptr, name_len) {
        Ok(v) => v,
        Err(rc) => return Outcome::Done(rc),
    };
    let Ok(query) = core::str::from_utf8(&raw[..n]) else {
        return Outcome::Done(ERR_FAULT);
    };
    if ensure_initrd(world).is_err() {
        return Outcome::Done(ERR_UNKNOWN);
    }
    let found = {
        let Some(archive) = world.initrd.as_ref() else {
            return Outcome::Done(ERR_UNKNOWN);
        };
        apps::find_app(archive, query)
    };
    let (_entry_path, pkg) = match found {
        Ok(v) => v,
        Err(rc) => return Outcome::Done(rc),
    };
    let supervisor_id = if supervisor != 0 {
        match gate_index(world, task, supervisor, SEND) {
            Ok(gate) => Some(gate as u32),
            Err(rc) => return Outcome::Done(rc),
        }
    } else {
        None
    };
    let Ok(new_task) = create_task(world) else {
        return Outcome::Done(ERR_NOMEM);
    };
    let sandbox = AppSandbox::from_package(&pkg);
    let (entry, sp) = match prepare_bytes(world, new_task, pkg.elf) {
        Ok(v) => v,
        Err(_) => {
            abandon_task(world, new_task);
            return Outcome::Done(ERR_FAULT);
        }
    };
    let task_name = pkg.manifest.name;
    world.tasks[new_task as usize].name = task_name;
    world.tasks[new_task as usize].sandbox = Some(sandbox);
    if let Some(gid) = supervisor_id {
        retain(world, ObjectKind::Gate, gid);
        world.tasks[new_task as usize].supervisor = Some(gid);
    }
    Outcome::Spawn(
        born(new_task, entry, sp, arg0, 0, 0, task_name),
        new_task as u64,
    )
}

/// `SYS_APP_STOP`: asks a Task (normally a sandboxed app) to exit cleanly at
/// its next syscall. Sandboxed apps may only stop themselves (M14 T3). One that is
/// waiting for a message is given an empty one, so that it gets to that next syscall:
/// an idle app would otherwise wait, and live, for ever.
fn sys_app_stop(
    world: &mut World,
    task: u32,
    target: u64,
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
    nw: &mut usize,
) -> u64 {
    let Ok(tid) = u32::try_from(target) else {
        return ERR_NOT_FOUND;
    };
    if world.tasks.get(tid as usize).is_none_or(|t| !t.live) {
        return ERR_NOT_FOUND;
    }
    if is_sandboxed(world, task) && tid != task {
        note_denied(world);
        return ERR_DENIED;
    }
    world.tasks[tid as usize].stop_requested = true;
    STOP_PENDING.store(true, Ordering::Release);
    for gate in &mut world.gates {
        if !gate.live || gate.owner != tid || gate.recv_waiter.is_none() {
            continue;
        }
        let nothing = Message {
            bytes: [0; MSG_BYTES],
            len: 0,
            extra: None,
            call: false,
        };
        if gate.inner.send(nothing).is_ok()
            && let Some(id) = gate.recv_waiter.take()
        {
            push_wake(wakes, nw, id);
        }
    }
    0
}

/// `SYS_APP_UNINSTALL`: removes the app's data directory `/apps/<name>`,
/// including every file below it, and returns 0. Only a non-sandboxed caller
/// may uninstall, and a running app with that name must stop first (M16 T8).
fn sys_app_uninstall(world: &mut World, task: u32, name_ptr: u64, name_len: u64) -> u64 {
    if is_sandboxed(world, task) {
        note_denied(world);
        return ERR_DENIED;
    }
    if name_len == 0 {
        return ERR_DENIED;
    }
    let (raw, n) = match user_str(name_ptr, name_len) {
        Ok(v) => v,
        Err(rc) => return rc,
    };
    let Ok(name) = core::str::from_utf8(&raw[..n]) else {
        return ERR_FAULT;
    };
    let valid = !name.is_empty()
        && name.len() <= 48
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid {
        return ERR_DENIED;
    }
    if world
        .tasks
        .iter()
        .any(|t| t.live && t.sandbox.is_some() && t.name == name)
    {
        return ERR_BUSY;
    }
    let mut dir = String::from("/apps/");
    dir.push_str(name);
    match crate::unix::remove_tree(&dir) {
        Ok(_) => 0,
        Err(rc) => rc,
    }
}

/// `SYS_FILE_PICK`: with a non-zero target, a non-sandboxed picker grants a
/// path to a sandboxed app (returns the raw handle minted in its Ledger); with
/// target 0, the app collects its next queued grant (M14 T4).
fn sys_file_pick(
    world: &mut World,
    task: u32,
    target: u64,
    path_ptr: u64,
    path_len: u64,
    mode_ttl: u64,
) -> u64 {
    if target == 0 {
        let Some(t) = world.tasks.get_mut(task as usize).filter(|t| t.live) else {
            return ERR_BAD_HANDLE;
        };
        if t.pending_files.is_empty() {
            return ERR_AGAIN;
        }
        return t.pending_files.remove(0);
    }
    if is_sandboxed(world, task) {
        note_denied(world);
        return ERR_DENIED;
    }
    let Ok(tid) = u32::try_from(target) else {
        return ERR_NOT_FOUND;
    };
    if tid == task {
        return ERR_DENIED;
    }
    let Some(t) = world.tasks.get(tid as usize).filter(|t| t.live) else {
        return ERR_NOT_FOUND;
    };
    if t.sandbox.is_none() {
        return ERR_DENIED;
    }
    let (raw, n) = match user_str(path_ptr, path_len) {
        Ok(v) => v,
        Err(rc) => return rc,
    };
    let Ok(path_str) = core::str::from_utf8(&raw[..n]) else {
        return ERR_FAULT;
    };
    if !zelqa_package::manifest::valid_file_path(path_str) {
        return ERR_FAULT;
    }
    if !crate::unix::file_exists(path_str) {
        return ERR_NOT_FOUND;
    }
    let bits = match mode_ttl & 0xff {
        1 => READ,
        2 => READ | WRITE,
        _ => return ERR_FAULT,
    };
    let ttl = mode_ttl >> 8;
    let ttl = if ttl == 0 { files::DEFAULT_TTL_MS } else { ttl };
    let expires = now_ms().saturating_add(ttl);
    let id = match files::create(tid, String::from(path_str), bits, expires) {
        Ok(id) => id,
        Err(rc) => return rc,
    };
    let object = ObjectId {
        kind: ObjectKind::File,
        id,
    };
    let raw_handle = match mint_adopt(world, tid, object, rights(bits)) {
        Ok(h) => h,
        Err(rc) => {
            files::release(id);
            return rc;
        }
    };
    world.tasks[tid as usize].pending_files.push(raw_handle);
    raw_handle
}

/// `SYS_FILE_REVOKE`: the picker closes a raw file handle in the target app's
/// Ledger and releases the grant; a queued but uncollected grant is dropped.
fn sys_file_revoke(world: &mut World, task: u32, target: u64, handle: u64) -> u64 {
    if is_sandboxed(world, task) {
        note_denied(world);
        return ERR_DENIED;
    }
    let Ok(tid) = u32::try_from(target) else {
        return ERR_NOT_FOUND;
    };
    if tid == task {
        return ERR_DENIED;
    }
    let Some(t) = world.tasks.get(tid as usize).filter(|t| t.live) else {
        return ERR_NOT_FOUND;
    };
    if t.sandbox.is_none() {
        return ERR_DENIED;
    }
    let h = Handle::from_raw(handle);
    let object = match world.tasks[tid as usize].ledger.lookup(h, Rights::EMPTY) {
        Ok((object, _)) => object,
        Err(e) => return ledger_err(e),
    };
    if object.kind != ObjectKind::File || files::owner(object.id) != Some(tid) {
        return ERR_BAD_HANDLE;
    }
    let closed = match world.tasks[tid as usize].ledger.close(h) {
        Ok(object) => object,
        Err(e) => return ledger_err(e),
    };
    world.tasks[tid as usize]
        .pending_files
        .retain(|&queued| queued != handle);
    release(world, closed.kind, closed.id);
    0
}

fn file_lookup(world: &mut World, task: u32, handle: u64, need: u32) -> Result<ObjectId, u64> {
    let h = Handle::from_raw(handle);
    let (object, _) = match world
        .tasks
        .get(task as usize)
        .filter(|t| t.live)
        .ok_or(ERR_BAD_HANDLE)?
        .ledger
        .lookup(h, rights(need))
    {
        Ok(v) => v,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
                note_denied(world);
            }
            return Err(ledger_err(e));
        }
    };
    if object.kind != ObjectKind::File {
        return Err(ERR_BAD_HANDLE);
    }
    Ok(object)
}

/// `SYS_FILE_READ`: reads from a picked-file handle at an explicit offset.
fn sys_file_read(
    world: &mut World,
    task: u32,
    handle: u64,
    ptr: u64,
    len: u64,
    offset: u64,
) -> u64 {
    let object = match file_lookup(world, task, handle, READ) {
        Ok(o) => o,
        Err(rc) => return rc,
    };
    if len == 0 {
        return 0;
    }
    if len > 64 * 1024 {
        return ERR_TOO_BIG;
    }
    let data = match files::read(object.id, task, offset, len as usize) {
        Ok(d) => d,
        Err(rc) => return rc,
    };
    match copy_to_user(ptr, &data) {
        Ok(()) => data.len() as u64,
        Err(rc) => rc,
    }
}

/// `SYS_FILE_WRITE`: writes to a picked-file handle at an explicit offset.
fn sys_file_write(
    world: &mut World,
    task: u32,
    handle: u64,
    ptr: u64,
    len: u64,
    offset: u64,
) -> u64 {
    let object = match file_lookup(world, task, handle, WRITE) {
        Ok(o) => o,
        Err(rc) => return rc,
    };
    if len > 64 * 1024 {
        return ERR_TOO_BIG;
    }
    if len > 0 && !paging::user_range_ok(ptr, len) {
        return ERR_FAULT;
    }
    let mut data = alloc::vec![0u8; len as usize];
    if len > 0 && !crate::arch::user_copy(data.as_mut_ptr(), ptr as *const u8, len as usize) {
        return ERR_FAULT;
    }
    match files::write(object.id, task, offset, &data) {
        Ok(n) => n as u64,
        Err(rc) => rc,
    }
}

/// `SYS_DEV_LIST`: writes the 64-byte description of PCI function `index`.
fn sys_dev_list(world: &mut World, index: u64, ptr: u64, cap: u64) -> u64 {
    let _ = world;
    if cap < devices::DEV_RECORD_BYTES as u64 {
        return ERR_TOO_BIG;
    }
    let mut rec = [0u8; devices::DEV_RECORD_BYTES];
    if !devices::describe(index as usize, &mut rec) {
        return ERR_NOT_FOUND;
    }
    match copy_to_user(ptr, &rec) {
        Ok(()) => rec.len() as u64,
        Err(rc) => rc,
    }
}

/// What the Wi-Fi driver has said of its card: state, revision and radio.
static RADIO: [core::sync::atomic::AtomicU32; 3] =
    [const { core::sync::atomic::AtomicU32::new(0) }; 3];

/// `SYS_RADIO`: with no handle, part `a1` of what is known. With the handle of the open
/// card (8086:7740), the driver's word: state `a1` and the two numbers in `a2`.
fn sys_radio(world: &mut World, task: u32, handle: u64, a1: u64, a2: u64) -> u64 {
    use core::sync::atomic::Ordering::SeqCst;
    if handle == 0 {
        return RADIO
            .get(a1 as usize)
            .map_or(ERR_NOT_FOUND, |part| u64::from(part.load(SeqCst)));
    }
    let tell = || {
        for (part, value) in RADIO.iter().zip([a1, a2 & 0xffff_ffff, a2 >> 32]) {
            part.store(value as u32, SeqCst);
        }
        0
    };
    // Without a card, only where the test of the page has been asked for at the boot.
    if handle == u64::MAX && world.score.phase == Phase::WifiPage {
        return tell();
    }
    let object = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(MMIO))
    {
        Ok((object, _)) => object,
        Err(e) => return ledger_err(e),
    };
    if object.kind != ObjectKind::Device {
        return ERR_BAD_HANDLE;
    }
    // Only the card's own driver has a word on it, and only a state there is.
    if !devices::is(object.id as usize, 0x8086, 0x7740) || !(1..=7).contains(&a1) {
        note_denied(world);
        return ERR_DENIED;
    }
    tell()
}

/// `SYS_DEV_RESET`: only for who has the function open.
fn sys_dev_reset(world: &mut World, task: u32, handle: u64, step: u64) -> u64 {
    let object = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(MMIO))
    {
        Ok((object, _)) => object,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
                note_denied(world);
            }
            return ledger_err(e);
        }
    };
    if object.kind != ObjectKind::Device {
        return ERR_BAD_HANDLE;
    }
    let index = object.id as usize;
    if devices::owner(index) != Some(task) {
        note_denied(world);
        return ERR_DENIED;
    }
    let done = match step {
        0 => devices::reset_begin(index),
        1 => devices::reset_end(index),
        _ => false,
    };
    if done { 0 } else { ERR_NOT_FOUND }
}

/// `SYS_DEV_OPEN`: claims PCI function `index` after checking vendor and device.
fn sys_dev_open(world: &mut World, task: u32, index: u64, vendor: u64, device: u64) -> u64 {
    if vendor > u16::MAX as u64 || device > u16::MAX as u64 {
        return ERR_NOT_FOUND;
    }
    if !sandbox_device_allowed(world, task, vendor as u16, device as u16) {
        note_denied(world);
        return ERR_DENIED;
    }
    if index >= devices::count() as u64 {
        return ERR_NOT_FOUND;
    }
    let idx = match devices::open(task, index as usize, vendor as u16, device as u16) {
        Ok(i) => i,
        Err(rc) => return rc,
    };
    match mint(
        world,
        task,
        ObjectId {
            kind: ObjectKind::Device,
            id: idx,
        },
        MMIO | IRQ,
    ) {
        Ok(h) => h,
        Err(_) => {
            let _ = devices::release_device(idx as usize);
            ERR_NOMEM
        }
    }
}

/// `SYS_DEV_MMIO`: maps one BAR of an opened device into the calling Task.
fn sys_dev_mmio(world: &mut World, task: u32, handle: u64, bar: u64) -> u64 {
    let (object, _) = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(MMIO))
    {
        Ok(v) => v,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
                note_denied(world);
            }
            return ledger_err(e);
        }
    };
    if object.kind != ObjectKind::Device {
        return ERR_BAD_HANDLE;
    }
    let Some(space) = world
        .tasks
        .get(task as usize)
        .filter(|t| t.live)
        .map(|t| t.space)
    else {
        return ERR_BAD_HANDLE;
    };
    if bar > usize::MAX as u64 {
        return ERR_FAULT;
    }
    match devices::map_bar(task, space, object.id as usize, bar as usize) {
        Ok(va) => va,
        Err(rc) => rc,
    }
}

/// `SYS_DEV_IRQ`: binds the device's interrupt to a Gate the Task can receive on.
fn sys_dev_irq(world: &mut World, task: u32, handle: u64, gate_handle: u64) -> u64 {
    let (object, _) = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(IRQ))
    {
        Ok(v) => v,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
                note_denied(world);
            }
            return ledger_err(e);
        }
    };
    if object.kind != ObjectKind::Device {
        return ERR_BAD_HANDLE;
    }
    let gate = match gate_index(world, task, gate_handle, RECV) {
        Ok(g) => g as u32,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return rc;
        }
    };
    if let Err(rc) = devices::bind_irq(task, object.id as usize, gate) {
        return rc;
    }
    retain(world, ObjectKind::Gate, gate);
    0
}

/// `SYS_PORT`: one byte from or to the keyboard controller, for the Task that holds it.
fn sys_port(world: &mut World, task: u32, handle: u64, port: u64, value: u64) -> u64 {
    let (object, _) = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(MMIO))
    {
        Ok(v) => v,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
                note_denied(world);
            }
            return ledger_err(e);
        }
    };
    if object.kind != ObjectKind::Device || !devices::holds_i8042(task, object.id as usize) {
        return ERR_BAD_HANDLE;
    }
    let write = (value != u64::MAX).then_some(value);
    if !zelqa_sched::i8042_allowed(port, write) {
        note_denied(world);
        return ERR_DENIED;
    }
    let port = port as u16;
    match write {
        // SAFETY: a port and a value `i8042_allowed` let through.
        Some(value) => unsafe {
            crate::arch::outb(port, value as u8);
            0
        },
        // SAFETY: the same.
        None => u64::from(unsafe { crate::arch::inb(port) }),
    }
}

/// `SYS_DMA_ALLOC`: contiguous zeroed DMA pages mapped into the Task. Returns
/// the user address and stores the device-visible physical address at `out_ptr`.
fn sys_dma_alloc(world: &mut World, task: u32, pages: u64, out_ptr: u64) -> u64 {
    if out_ptr == 0 || !paging::user_writable(out_ptr, 8) {
        return ERR_FAULT;
    }
    if pages == 0 || pages > devices::MAX_DMA_PAGES {
        return ERR_TOO_BIG;
    }
    let bytes = pages * PAGE_4K;
    if world.tasks[task as usize].ledger.charge_dma(bytes).is_err() {
        return ERR_NOMEM;
    }
    let space = world.tasks[task as usize].space;
    let (va, pa) = match devices::alloc_dma(task, space, pages) {
        Ok(v) => v,
        Err(rc) => {
            world.tasks[task as usize].ledger.refund_dma(bytes);
            return rc;
        }
    };
    if let Err(rc) = write_u64_user(out_ptr, pa) {
        devices::free_map(task, space, va);
        world.tasks[task as usize].ledger.refund_dma(bytes);
        return rc;
    }
    va
}

/// `SYS_DEV_CONFIG`: copies a dword-aligned snapshot of the device config
/// space into the caller's buffer so a driver can read PCI capabilities.
fn sys_dev_config(
    world: &mut World,
    task: u32,
    handle: u64,
    offset: u64,
    ptr: u64,
    len: u64,
) -> u64 {
    let (object, _) = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(MMIO))
    {
        Ok(v) => v,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
                note_denied(world);
            }
            return ledger_err(e);
        }
    };
    if object.kind != ObjectKind::Device {
        return ERR_BAD_HANDLE;
    }
    if len == 0 || len > 256 || !len.is_multiple_of(4) || !offset.is_multiple_of(4) {
        return ERR_TOO_BIG;
    }
    if offset > u16::MAX as u64 || offset + len > zelqa_pci::CONFIG_SIZE as u64 {
        return ERR_TOO_BIG;
    }
    if !paging::user_writable(ptr, len) {
        return ERR_FAULT;
    }
    let mut buf = [0u8; 256];
    if let Err(rc) =
        devices::read_config(object.id as usize, offset as u16, &mut buf[..len as usize])
    {
        return rc;
    }
    match copy_to_user(ptr, &buf[..len as usize]) {
        Ok(()) => len,
        Err(rc) => rc,
    }
}

/// Mints a Task-local socket capability. Sockets carry only READ and WRITE,
/// so they cannot be granted or taken through a Gate.
pub(crate) fn net_mint_socket(world: &mut World, task: u32, socket_id: u32) -> Result<u64, u64> {
    if world.tasks.get(task as usize).is_none_or(|t| !t.live) {
        return Err(ERR_BAD_HANDLE);
    }
    let object = ObjectId {
        kind: ObjectKind::Socket,
        id: socket_id,
    };
    mint_adopt(world, task, object, rights(READ | WRITE))
}

/// Resolves a socket capability in the calling Task's Ledger. A handle from
/// another Task or a non-socket handle is refused.
pub(crate) fn net_lookup_socket(world: &World, task: u32, raw: u64) -> Result<u32, u64> {
    let Some(t) = world.tasks.get(task as usize).filter(|t| t.live) else {
        return Err(ERR_BAD_HANDLE);
    };
    let (object, _) = t
        .ledger
        .lookup(Handle::from_raw(raw), rights(READ | WRITE))
        .map_err(ledger_err)?;
    if object.kind != ObjectKind::Socket {
        return Err(ERR_BAD_HANDLE);
    }
    Ok(object.id)
}

/// Closes a socket capability in the calling Task's Ledger and releases the
/// socket object (which closes the socket and flushes its FIN/RST).
pub(crate) fn net_close_socket(world: &mut World, task: u32, raw: u64) -> Result<(), u64> {
    let Some(t) = world.tasks.get_mut(task as usize).filter(|t| t.live) else {
        return Err(ERR_BAD_HANDLE);
    };
    let object = t.ledger.close(Handle::from_raw(raw)).map_err(ledger_err)?;
    if object.kind != ObjectKind::Socket {
        return Err(ERR_BAD_HANDLE);
    }
    release(world, object.kind, object.id);
    Ok(())
}

fn sys_close(world: &mut World, task: u32, handle: u64) -> u64 {
    match world.tasks[task as usize]
        .ledger
        .close(Handle::from_raw(handle))
    {
        Ok(object) => {
            release(world, object.kind, object.id);
            0
        }
        Err(e) => ledger_err(e),
    }
}

/// Publishes `handle` under a name. As an `inbox`, whoever looks it up can only send to
/// it, and the name disappears with the Task that published it.
fn sys_reg_register(
    world: &mut World,
    task: u32,
    ptr: u64,
    len: u64,
    handle: u64,
    inbox: bool,
) -> u64 {
    let Ok(buf) = copy_from_user(ptr, len) else {
        return ERR_FAULT;
    };
    let name = &buf[..len as usize];
    // Publishing requires Grant. The name does not receive Grant, so a lookup
    // cannot register the object again or move it (D71).
    let (object, have) = match world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(GRANT))
    {
        Ok(v) => v,
        Err(e) => {
            if e == zelqa_ledger::Error::Denied {
                note_denied(world);
            }
            return ledger_err(e);
        }
    };
    let shared = if inbox {
        SEND
    } else {
        SEND | RECV | REPLY | MAP | READ | WRITE
    };
    let published = have.intersection(rights(shared));
    if inbox && (object.kind != ObjectKind::Gate || !have.contains(rights(RECV))) {
        note_denied(world);
        return ERR_DENIED;
    }
    if published.is_empty() || object.kind == ObjectKind::Display {
        note_denied(world);
        return ERR_DENIED;
    }
    let cap = Xfer {
        kind: object.kind,
        id: object.id,
        rights: published,
    };
    retain(world, object.kind, object.id);
    match world.registry.register(name, cap) {
        Ok(()) => {
            if inbox {
                world.gates[object.id as usize].inbox_of = Some(task);
            }
            0
        }
        Err(e) => {
            release(world, object.kind, object.id);
            match e {
                zelqa_registry::Error::Exists => ERR_EXISTS,
                zelqa_registry::Error::NotFound => ERR_NOT_FOUND,
                zelqa_registry::Error::Full | zelqa_registry::Error::EmptyName => ERR_NOMEM,
                _ => ERR_TOO_BIG,
            }
        }
    }
}

fn sys_reg_lookup(world: &mut World, task: u32, ptr: u64, len: u64) -> u64 {
    let Ok(buf) = copy_from_user(ptr, len) else {
        return ERR_FAULT;
    };
    let name = &buf[..len as usize];
    if let Some(sb) = sandbox_of(world, task) {
        let allowed = core::str::from_utf8(name).is_ok_and(|n| sb.allows_lookup(n));
        if !allowed {
            note_denied(world);
            return ERR_DENIED;
        }
    }
    let cap = match world.registry.lookup(name) {
        Ok(c) => *c,
        Err(zelqa_registry::Error::NotFound) => return ERR_NOT_FOUND,
        Err(_) => return ERR_TOO_BIG,
    };
    match mint(
        world,
        task,
        ObjectId {
            kind: cap.kind,
            id: cap.id,
        },
        cap.rights.bits(),
    ) {
        Ok(h) => h,
        Err(_) => ERR_NOMEM,
    }
}

fn gate_index(world: &World, task: u32, handle: u64, need: u32) -> Result<usize, u64> {
    let (object, _) = world.tasks[task as usize]
        .ledger
        .lookup(Handle::from_raw(handle), rights(need))
        .map_err(|e| {
            if e == zelqa_ledger::Error::Denied {
                // counted by the caller when it sees ERR_DENIED
            }
            ledger_err(e)
        })?;
    if object.kind != ObjectKind::Gate || !world.gates[object.id as usize].live {
        return Err(ERR_BAD_HANDLE);
    }
    if need == SEND && world.gates[object.id as usize].closed {
        return Err(ERR_NOT_FOUND);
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
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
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
    // Check Grant before removing the handle. A busy gate must not drop it.
    if xfer != 0 {
        match world.tasks[task as usize]
            .ledger
            .lookup(Handle::from_raw(xfer), rights(GRANT))
        {
            Ok(_) => {}
            Err(e) => {
                if e == zelqa_ledger::Error::Denied {
                    note_denied(world);
                }
                return Outcome::Done(ledger_err(e));
            }
        }
    }
    if world.gates[gate].inner.is_full() && world.gates[gate].send_waiter.is_some() {
        return Outcome::Done(ERR_BUSY);
    }
    let extra = match take_xfer(world, task, xfer) {
        Ok(x) => x,
        Err(rc) => {
            if rc == ERR_DENIED {
                note_denied(world);
            }
            return Outcome::Done(rc);
        }
    };
    if world.gates[gate].inner.is_full() {
        if world.score.phase == Phase::SysFuzz {
            restore_xfer(world, task, extra);
            return Outcome::Done(ERR_AGAIN);
        }
        retain(world, ObjectKind::Gate, gate as u32);
        world.gates[gate].send_waiter = Some(weave);
        world.waiting[weave as usize] = Some(Wait::Send {
            gate: gate as u32,
            msg_len: len as u8,
            msg: bytes,
            extra,
        });
        crate::weave::mark_blocking(weave);
        return Outcome::Block;
    }
    let message = Message {
        bytes,
        len: len as u8,
        extra,
        call: false,
    };
    match world.gates[gate].inner.send(message) {
        Ok(()) => {
            if let Some(id) = world.gates[gate].recv_waiter.take() {
                push_wake(wakes, nw, id);
            }
            if let Some(id) = ring_bell(world, gate) {
                push_wake(wakes, nw, id);
            }
            Outcome::Done(len)
        }
        Err(_) => {
            restore_xfer(world, task, extra);
            Outcome::Done(ERR_TOO_BIG)
        }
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
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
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
        if world.score.phase == Phase::SysFuzz {
            return Outcome::Done(ERR_AGAIN);
        }
        if world.gates[gate].recv_waiter.is_some() {
            return Outcome::Done(ERR_BUSY);
        }
        // Asked to stop after this call was entered, on another CPU: waiting now would
        // be waiting for ever. The next call ends the Task.
        if world.tasks[task as usize].stop_requested {
            return Outcome::Done(ERR_AGAIN);
        }
        retain(world, ObjectKind::Gate, gate as u32);
        world.gates[gate].recv_waiter = Some(weave);
        world.waiting[weave as usize] = Some(Wait::Recv {
            gate: gate as u32,
            buf: ptr,
            cap,
            xfer_ptr,
        });
        crate::weave::mark_blocking(weave);
        return Outcome::Block;
    }
    let rc = pop_recv(world, task, gate, ptr, cap, xfer_ptr);
    if rc <= MSG_BYTES as u64
        && let Some(id) = world.gates[gate].send_waiter.take()
    {
        push_wake(wakes, nw, id);
    }
    Outcome::Done(rc)
}

fn pop_recv(world: &mut World, task: u32, gate: usize, buf: u64, cap: u64, xfer_ptr: u64) -> u64 {
    let Some(pending) = world.gates[gate].inner.peek() else {
        return ERR_BUSY;
    };
    let len = u64::from(pending.len);
    let has_extra = pending.extra.is_some();
    if len > cap {
        return ERR_TOO_BIG;
    }
    if len > 0 && !paging::user_writable(buf, len) {
        return ERR_FAULT;
    }
    // A capability needs a pointer the user can read back. Null used to count
    // as a successful store and left the handle in an unnamed slot.
    if has_extra && (xfer_ptr == 0 || !paging::user_writable(xfer_ptr, 8)) {
        return ERR_FAULT;
    }
    if has_extra && !world.tasks[task as usize].ledger.has_room() {
        return ERR_NOMEM;
    }
    let message = match world.gates[gate].inner.recv() {
        Ok(m) => m,
        Err(_) => return ERR_BUSY,
    };
    if let Err(rc) = copy_to_user(buf, &message.bytes[..message.len as usize]) {
        let _ = world.gates[gate].inner.push_front(message);
        return rc;
    }
    if let Some(extra) = message.extra {
        let object = ObjectId {
            kind: extra.kind,
            id: extra.id,
        };
        match mint_adopt(world, task, object, extra.rights) {
            Ok(h) => {
                if let Err(rc) = write_u64_user(xfer_ptr, h) {
                    // The handle adopted the reference. Put that reference back
                    // on the message and drop the handle without releasing.
                    let _ = world.tasks[task as usize].ledger.close(Handle::from_raw(h));
                    let _ = world.gates[gate].inner.push_front(Message {
                        bytes: message.bytes,
                        len: message.len,
                        extra: Some(extra),
                        call: false,
                    });
                    return rc;
                }
            }
            Err(rc) => {
                let _ = world.gates[gate].inner.push_front(Message {
                    bytes: message.bytes,
                    len: message.len,
                    extra: Some(extra),
                    call: false,
                });
                return rc;
            }
        }
    } else if xfer_ptr != 0
        && let Err(rc) = write_u64_user(xfer_ptr, 0)
    {
        let _ = world.gates[gate].inner.push_front(message);
        return rc;
    }
    u64::from(message.len)
}

/// Copies a posted reply into `buf`. The reply stays on the gate until the copy
/// succeeds, so a short or read-only buffer can be retried (D74).
fn deliver_reply(world: &mut World, gate: usize, buf: u64, cap: u64) -> u64 {
    let Some(pending) = world.gates[gate].inner.peek_reply() else {
        return ERR_BUSY;
    };
    let len = u64::from(pending.len);
    if len > cap {
        return ERR_TOO_BIG;
    }
    if len > 0 && !paging::user_writable(buf, len) {
        return ERR_FAULT;
    }
    let mut bytes = [0u8; MSG_BYTES];
    bytes[..len as usize].copy_from_slice(&pending.bytes[..len as usize]);
    if let Err(rc) = copy_to_user(buf, &bytes[..len as usize]) {
        return rc;
    }
    if world.gates[gate].inner.take_reply().is_none() {
        return ERR_BUSY;
    }
    len
}

#[allow(clippy::too_many_arguments)]
fn sys_call(
    world: &mut World,
    weave: u32,
    task: u32,
    handle: u64,
    ptr: u64,
    len: u64,
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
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
    // The previous attempt kept the reply because the buffer was bad. Deliver
    // it into this buffer instead of starting another call.
    if world.gates[gate].caller == Some(weave) && world.gates[gate].inner.peek_reply().is_some() {
        let rc = deliver_reply(world, gate, ptr, len);
        if rc <= MSG_BYTES as u64 {
            world.gates[gate].caller = None;
            release(world, ObjectKind::Gate, gate as u32);
        }
        return Outcome::Done(rc);
    }
    let bytes = match copy_from_user(ptr, len) {
        Ok(b) => b,
        Err(rc) => return Outcome::Done(rc),
    };
    if world.gates[gate].caller.is_some() || world.gates[gate].inner.has_caller() {
        return Outcome::Done(ERR_BUSY);
    }
    if world.score.phase == Phase::SysFuzz {
        return Outcome::Done(ERR_AGAIN);
    }
    let message = Message {
        bytes,
        len: len as u8,
        extra: None,
        call: false,
    };
    if world.gates[gate].inner.begin_call(message).is_err() {
        return Outcome::Done(ERR_BUSY);
    }
    retain(world, ObjectKind::Gate, gate as u32);
    world.gates[gate].caller = Some(weave);
    if world.score.bench_gate == Some(gate as u32) {
        let now = crate::time::now();
        if world.score.bench_start == 0 {
            world.score.bench_start = now;
        }
        world.score.bench_last = now;
    }
    if let Some(id) = world.gates[gate].recv_waiter.take() {
        push_wake(wakes, nw, id);
    }
    world.waiting[weave as usize] = Some(Wait::Call {
        gate: gate as u32,
        buf: ptr,
        len,
    });
    crate::weave::mark_blocking(weave);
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
    wakes: &mut [Option<u32>; zelqa_sched::MAX_WEAVES],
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
    // Leave `caller` set until the client takes the reply. Clearing it here let
    // a second client start a call and drop the first reply (D69).
    let Some(caller) = world.gates[gate].caller else {
        return Outcome::Done(ERR_BUSY);
    };
    let message = Message {
        bytes,
        len: len as u8,
        extra: None,
        call: false,
    };
    if world.gates[gate].inner.reply(message).is_err() {
        return Outcome::Done(ERR_BUSY);
    }
    if world.score.phase == Phase::Call && !world.score.call_second_busy {
        let probe = Message {
            bytes: [0; MSG_BYTES],
            len: 1,
            extra: None,
            call: false,
        };
        world.score.call_second_busy = world.gates[gate].inner.begin_call(probe).is_err();
    }
    if world.score.bench_gate == Some(gate as u32) {
        let now = crate::time::now();
        let trip = now.saturating_sub(world.score.bench_last);
        let idx = world.score.bench_trips as usize;
        if idx < BENCH_TRIPS as usize {
            world.score.bench_samples[idx] = trip;
        }
        world.score.bench_trips += 1;
        if world.score.bench_trips == BENCH_TRIPS {
            world.score.bench_ns = now.saturating_sub(world.score.bench_start);
            let mut sorted = world.score.bench_samples;
            sorted.sort_unstable();
            let mid = BENCH_TRIPS as usize / 2;
            let median = (sorted[mid - 1] + sorted[mid]) / 2;
            world.score.bench_median_ns = median;
            world.score.bench_max_ns = sorted[BENCH_TRIPS as usize - 1];
            crate::kprintln!(
                "ipc-bench: {} round-trips in {} ns, median {} ns, max {} ns",
                BENCH_TRIPS,
                world.score.bench_ns,
                median,
                world.score.bench_max_ns
            );
            crate::kprintln!("ZELQA-METRIC ipc_roundtrip_ns {median}");
        }
    }
    push_wake(wakes, nw, caller);
    Outcome::Done(len)
}

/// M7 T3/T4 kernel test: discovers the PCI function of the QEMU ESP disk,
/// checks owner isolation, BAR mapping flags, DMA allocation and IRQ-to-Gate
/// delivery, then proves cleanup releases everything for the next Task.
pub fn test_devices() -> Result<(), &'static str> {
    let n = devices::count();
    if n == 0 {
        return Err("no PCI function was discovered from MCFG/ECAM");
    }
    let mut found = None;
    for i in 0..n {
        let mut rec = [0u8; devices::DEV_RECORD_BYTES];
        if !devices::describe(i, &mut rec) {
            continue;
        }
        let vendor = u16::from_le_bytes([rec[0], rec[1]]);
        let device = u16::from_le_bytes([rec[2], rec[3]]);
        if vendor == 0x1af4 && device != 0 {
            found = Some((i, vendor, device));
            break;
        }
    }
    let (idx, vendor, device) = found.ok_or("no virtio PCI function was found")?;
    let mut rec = [0u8; devices::DEV_RECORD_BYTES];
    if !devices::describe(idx, &mut rec) {
        return Err("device description failed");
    }
    if rec[10] == 0 {
        return Err("the virtio function has no BARs");
    }
    // Ownership: one Task at a time, and the expected ids must match.
    let _ = devices::release_device(idx);
    devices::open(1, idx, vendor, device).map_err(|_| "own device open failed")?;
    if devices::open(2, idx, vendor, device) != Err(ERR_BUSY) {
        devices::cleanup_task(1, 0);
        return Err("a second Task opened a device another Task owns");
    }
    if devices::open(1, idx, vendor, device) != Err(ERR_BUSY) {
        devices::cleanup_task(1, 0);
        return Err("a Task opened the same device twice");
    }
    if devices::open(2, idx, vendor ^ 1, device) != Err(ERR_NOT_FOUND) {
        devices::cleanup_task(1, 0);
        return Err("a wrong vendor id was accepted");
    }
    if devices::open(2, idx, vendor, device ^ 1) != Err(ERR_NOT_FOUND) {
        devices::cleanup_task(1, 0);
        return Err("a wrong device id was accepted");
    }
    // Map the first memory BAR into the kernel's user area (space 0).
    let mut mapped = None;
    for bar in 0..devices::MAX_BARS {
        let at = 16 + bar * 8;
        let size = u64::from_le_bytes([
            rec[at],
            rec[at + 1],
            rec[at + 2],
            rec[at + 3],
            rec[at + 4],
            rec[at + 5],
            rec[at + 6],
            rec[at + 7],
        ]);
        if size == 0 {
            continue;
        }
        if let Ok(va) = devices::map_bar(1, 0, idx, bar) {
            mapped = Some(va);
            break;
        }
    }
    let Some(va) = mapped else {
        devices::cleanup_task(1, 0);
        return Err("no memory BAR could be mapped");
    };
    let Some(flags) = paging::space_flags(0, va) else {
        devices::cleanup_task(1, 0);
        return Err("the mapped BAR is not in the page tables");
    };
    if !flags.user || !flags.device || flags.execute || !flags.write {
        devices::cleanup_task(1, 0);
        return Err("a device BAR was not mapped as writable user device memory");
    }
    if devices::map_bar(2, 0, idx, 0) != Err(ERR_DENIED) {
        devices::cleanup_task(1, 0);
        return Err("a non-owner Task mapped another Task's device BAR");
    }
    let c = devices::cleanup_task(1, 0);
    if c.n != 0 {
        return Err("cleanup reported an IRQ gate that was never bound");
    }
    if paging::space_mapped(0, va) {
        return Err("cleanup left a device BAR mapped");
    }
    devices::open(2, idx, vendor, device)
        .map_err(|_| "a device could not be reopened after cleanup")?;
    // DMA: contiguous zeroed frames, mapped user data, freed by cleanup.
    let (dva, pa) = devices::alloc_dma(2, 0, 2).map_err(|_| "DMA allocation failed")?;
    if pa == 0 || !pa.is_multiple_of(PAGE_4K) {
        devices::cleanup_task(2, 0);
        return Err("DMA physical address is not page aligned");
    }
    // SAFETY: `pa` is a DMA frame just allocated and covered by `kpa`.
    let first = unsafe { core::ptr::read_volatile(paging::kpa(pa) as *const u64) };
    // SAFETY: the second page belongs to the same contiguous DMA run.
    let second = unsafe { core::ptr::read_volatile(paging::kpa(pa + PAGE_4K) as *const u64) };
    if first != 0 || second != 0 {
        devices::cleanup_task(2, 0);
        return Err("DMA pages were not zeroed");
    }
    let Some(dflags) = paging::space_flags(0, dva) else {
        devices::cleanup_task(2, 0);
        return Err("DMA pages are not mapped");
    };
    if !dflags.user || dflags.device || !dflags.write || dflags.execute {
        devices::cleanup_task(2, 0);
        return Err("DMA pages are not writable user normal memory");
    }
    // IRQ: bind a real Gate, fire, receive the 8-byte event, then clean up.
    let gate = {
        let mut w = IPC.lock();
        let gate = alloc_gate(&mut w).map_err(|_| "no free gate for the IRQ test")?;
        w.gates[gate as usize].refs = 1;
        gate
    };
    devices::bind_irq(2, idx, gate).map_err(|_| "binding the IRQ gate failed")?;
    if devices::bind_irq(2, idx, gate) != Err(ERR_BUSY) {
        devices::cleanup_task(2, 0);
        return Err("a second IRQ binding was accepted");
    }
    if !devices::fire_irq(idx) {
        devices::cleanup_task(2, 0);
        return Err("the device IRQ event was not delivered");
    }
    {
        let mut w = IPC.lock();
        let Some(msg) = w.gates[gate as usize].inner.recv().ok() else {
            devices::cleanup_task(2, 0);
            return Err("the IRQ event did not arrive on the Gate");
        };
        let from = u32::from_le_bytes([msg.bytes[0], msg.bytes[1], msg.bytes[2], msg.bytes[3]]);
        if msg.len != 8 || from != idx as u32 {
            devices::cleanup_task(2, 0);
            return Err("the IRQ event carried the wrong device");
        }
    }
    let cleanup = devices::cleanup_task(2, 0);
    if paging::space_mapped(0, dva) {
        return Err("cleanup left DMA pages mapped");
    }
    if cleanup.n != 1 || cleanup.gates[0] != Some(gate) {
        return Err("cleanup did not return the bound IRQ gate");
    }
    {
        let mut w = IPC.lock();
        release(&mut w, ObjectKind::Gate, gate);
        if w.gates[gate as usize].refs != 0 {
            return Err("the IRQ gate was not released");
        }
    }
    // Closing the handle takes the register window away and stops DMA.
    let (task, space) = {
        let mut w = IPC.lock();
        let task = create_task(&mut w)?;
        (task, w.tasks[task as usize].space)
    };
    let handle = {
        let mut w = IPC.lock();
        let handle = sys_dev_open(&mut w, task, idx as u64, vendor.into(), device.into());
        if handle >= ERR_TOO_BIG {
            return Err("the device could not be opened for the close test");
        }
        handle
    };
    let bar = (0..devices::MAX_BARS)
        .find_map(|bar| devices::map_bar(task, space, idx, bar).ok())
        .ok_or("no BAR to map for the close test")?;
    if !paging::space_mapped(space, bar) || !devices::bus_master_enabled(idx) {
        return Err("an open device had no window or no bus mastering");
    }
    if sys_close(&mut IPC.lock(), task, handle) != 0 {
        return Err("closing the device handle failed");
    }
    if paging::space_mapped(space, bar) {
        return Err("a closed device handle left its registers mapped");
    }
    if devices::bus_master_enabled(idx) {
        return Err("a closed device could still do DMA");
    }
    // The same for a driver that dies with the handle open.
    devices::open(task, idx, vendor, device).map_err(|_| "reopen failed")?;
    let _ = devices::cleanup_task(task, space);
    if devices::bus_master_enabled(idx) {
        return Err("an ended driver's device could still do DMA");
    }
    on_task_end(task, EVENT_EXIT, 0, 0, 0, 0);
    crate::kprintln!(
        "devices: {n} functions, virtio {vendor:04x}:{device:04x}, BAR, DMA and IRQ gates work"
    );
    Ok(())
}
