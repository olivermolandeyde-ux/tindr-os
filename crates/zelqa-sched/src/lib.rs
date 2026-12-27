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
/// Waits while a 32-bit word in user memory equals the expected value (M5).
pub const SYS_WAIT: u64 = 14;
/// Wakes up to `count` Weaves waiting on a 32-bit word in user memory (M5).
pub const SYS_WAKE: u64 = 15;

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
/// A non-blocking pipe or TTY operation has no data yet.
pub const ERR_AGAIN: u64 = u64::MAX - 10;
/// A pipe write had no reader left.
pub const ERR_PIPE: u64 = u64::MAX - 11;
/// A network operation failed, was refused or has no connection.
pub const ERR_NET: u64 = u64::MAX - 12;

/// M6 syscalls: user heap, initrd listing/read and Task spawn (D82).
pub const SYS_HEAP_GROW: u64 = 16;
pub const SYS_INITRD_LIST: u64 = 17;
pub const SYS_INITRD_READ: u64 = 18;
pub const SYS_SPAWN: u64 = 19;
/// M7 syscalls: device enumeration, opening, MMIO, IRQ binding and DMA (D90).
pub const SYS_DEV_LIST: u64 = 20;
pub const SYS_DEV_OPEN: u64 = 21;
pub const SYS_DEV_MMIO: u64 = 22;
pub const SYS_DEV_IRQ: u64 = 23;
pub const SYS_DMA_ALLOC: u64 = 24;
/// Reads a snapshot of the opened device's PCI config space (M7 T6).
pub const SYS_DEV_CONFIG: u64 = 25;
pub const SYS_FS_OPEN: u64 = 26;
pub const SYS_FS_READ: u64 = 27;
pub const SYS_FS_WRITE: u64 = 28;
pub const SYS_FS_CLOSE: u64 = 29;
pub const SYS_FS_STAT: u64 = 30;
pub const SYS_FS_LIST: u64 = 31;
pub const SYS_FS_MKDIR: u64 = 32;
pub const SYS_FS_REMOVE: u64 = 33;
pub const SYS_FS_RENAME: u64 = 34;
pub const SYS_FS_READPATH: u64 = 35;
pub const SYS_FS_WRITEPATH: u64 = 36;
/// M9 T4: pipes, command processes, arguments and TTY input.
pub const SYS_PIPE_CREATE: u64 = 37;
pub const SYS_PIPE_READ: u64 = 38;
pub const SYS_PIPE_WRITE: u64 = 39;
pub const SYS_PIPE_CLOSE: u64 = 40;
pub const SYS_SPAWN_CMD: u64 = 41;
pub const SYS_CMDLINE: u64 = 42;
pub const SYS_TTY_READ: u64 = 43;
/// M13: NIC frame exchange, network state and Task socket syscalls.
pub const SYS_NET_OPEN: u64 = 44;
pub const SYS_NET_INFO: u64 = 45;
pub const SYS_NET_RX: u64 = 46;
pub const SYS_NET_TX: u64 = 47;
pub const SYS_SOCK_OPEN: u64 = 48;
pub const SYS_SOCK_BIND: u64 = 49;
pub const SYS_SOCK_CONNECT: u64 = 50;
pub const SYS_SOCK_SEND: u64 = 51;
pub const SYS_SOCK_RECV: u64 = 52;
pub const SYS_SOCK_CLOSE: u64 = 53;
pub const SYS_SOCK_POLL: u64 = 54;
/// M14: signed app packages, picked-file grants and picked-file I/O.
pub const SYS_APP_LIST: u64 = 55;
pub const SYS_APP_START: u64 = 56;
pub const SYS_APP_STOP: u64 = 57;
pub const SYS_FILE_PICK: u64 = 58;
pub const SYS_FILE_REVOKE: u64 = 59;
pub const SYS_FILE_READ: u64 = 60;
pub const SYS_FILE_WRITE: u64 = 61;
/// M14: kernel random bytes for user Tasks and ASLR.
pub const SYS_RANDOM: u64 = 62;
/// M15: install the read-only `/system` view from a ZELSYS1 slot (Hearth).
pub const SYS_SYSTEM_SET: u64 = 63;
/// M16 T8: non-sandboxed uninstall of an app's data directory.
pub const SYS_APP_UNINSTALL: u64 = 64;
/// M19: set a file handle offset (SET/CUR/END) and return the new offset.
pub const SYS_FS_SEEK: u64 = 65;
/// M19: monotonic nanoseconds from the kernel timer.
pub const SYS_TIME: u64 = 66;
/// Copies the caller's display handle (which needs Grant) into a child Task.
pub const SYS_DISPLAY_GRANT: u64 = 67;
/// Maps the framebuffer into a Task that holds the display handle.
pub const SYS_DISPLAY_MAP: u64 = 68;
/// Seconds since 1970 on the machine's wall clock.
pub const SYS_CLOCK: u64 = 69;
/// Sends one message of a single zero byte to a Gate this Task receives from, after a delay.
pub const SYS_ALARM: u64 = 70;
/// How many messages wait in a Gate this Task receives from.
pub const SYS_PENDING: u64 = 71;
/// How busy the machine is, for the Task that shows the screen. The argument picks one of
/// `USAGE_*`.
pub const SYS_USAGE: u64 = 72;
/// Nanoseconds the CPUs have run Weaves since the start, added up.
pub const USAGE_BUSY_NS: u64 = 0;
/// How many CPUs run Weaves.
pub const USAGE_CPUS: u64 = 1;
/// Bytes of memory in use, and all there is.
pub const USAGE_MEMORY: u64 = 2;
pub const USAGE_MEMORY_TOTAL: u64 = 3;
/// Rings one Gate of this Task when a message comes to another: one Weave can then wait for
/// many. The bell is a message of a single byte, and is left out when the Gate that is rung
/// has something waiting already.
pub const SYS_BELL: u64 = 73;
/// Sends like `SYS_SEND`, but gives `ERR_AGAIN` instead of waiting when the Gate is full.
pub const SYS_TRY_SEND: u64 = 74;
/// Lets a child Task send to one of the caller's Gates.
pub const SYS_INVITE: u64 = 75;
/// The Gate the parent invited this Task to, as a handle that can only send.
pub const SYS_HOST: u64 = 76;
/// Takes away a mapping made by `SYS_MEM_MAP`.
pub const SYS_MEM_UNMAP: u64 = 77;
/// A second handle to one of the caller's Gates that can only send, to give away.
pub const SYS_SHARE: u64 = 78;
/// Spawns a program that has no rights beyond one folder of its own.
pub const SYS_SPAWN_CONFINED: u64 = 79;
/// Reads or writes a port of the keyboard controller: `(device, port, value)`, where a
/// value of `u64::MAX` reads.
pub const SYS_PORT: u64 = 80;
/// Lets a child Task list what runs; only for who has the screen.
pub const SYS_INSPECT_GRANT: u64 = 81;
/// Writes a record for every live Task.
pub const SYS_TASK_LIST: u64 = 82;
/// Lets a child Task open sockets; only for who has the screen.
pub const SYS_NET_GRANT: u64 = 83;
/// The Wi-Fi driver says what card it found, and others ask.
pub const SYS_RADIO: u64 = 84;
/// The driver of an opened PCI function resets it: begins (0), and 100 ms later ends (1).
pub const SYS_DEV_RESET: u64 = 85;
/// What [`SYS_USAGE`] answers besides the contract's numbers: the CPUs there are online.
pub const USAGE_ONLINE: u64 = 4;
/// The size of one record of [`SYS_TASK_LIST`]: id, parent and argument (4 bytes each), 4
/// unused, memory in bytes and processor time in nanoseconds (8 each), and the name (32).
pub const TASK_RECORD: usize = 64;

/// What a driver may do with the two ports of an 8042 keyboard controller. The
/// controller can also reset the machine and change the address lines (commands `0xd1`
/// and `0xf0` to `0xff`), so only the commands a driver needs get through.
pub fn i8042_allowed(port: u64, write: Option<u64>) -> bool {
    match (port, write) {
        (0x60 | 0x64, None) => true,
        // Data for the keyboard, the pointer or the controller's settings.
        (0x60, Some(value)) => value <= 0xff,
        // Read and write the settings, the two ports on and off, a byte to the pointer.
        (0x64, Some(command)) => {
            matches!(command, 0x20 | 0x60 | 0xa7 | 0xa8 | 0xad | 0xae | 0xd4)
        }
        _ => false,
    }
}

/// 10 ms at the 1 kHz tick (D35).
pub const QUANTUM_TICKS: u32 = 10;

/// Bytes in one Task exit/crash event sent on a supervisor Gate (D85).
pub const TASK_EVENT_BYTES: usize = 32;
/// Event kinds.
pub const EVENT_EXIT: u32 = 1;
pub const EVENT_KILL: u32 = 2;
/// Kill reasons carried by an `EVENT_KILL` event.
pub const KILL_NONE: u32 = 0;
pub const KILL_PAGE_FAULT: u32 = 1;
pub const KILL_UNDEFINED: u32 = 2;
pub const KILL_OTHER: u32 = 3;

/// Sent by the kernel when the last Weave of a supervised Task ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskEvent {
    pub task: u32,
    pub kind: u32,
    pub reason: u32,
    pub status: u32,
    pub addr: u64,
    pub pc: u64,
}

impl TaskEvent {
    pub fn to_bytes(&self) -> [u8; TASK_EVENT_BYTES] {
        let mut b = [0u8; TASK_EVENT_BYTES];
        b[0..4].copy_from_slice(&self.task.to_le_bytes());
        b[4..8].copy_from_slice(&self.kind.to_le_bytes());
        b[8..12].copy_from_slice(&self.reason.to_le_bytes());
        b[12..16].copy_from_slice(&self.status.to_le_bytes());
        b[16..24].copy_from_slice(&self.addr.to_le_bytes());
        b[24..32].copy_from_slice(&self.pc.to_le_bytes());
        b
    }

    pub fn from_bytes(b: &[u8; TASK_EVENT_BYTES]) -> Option<Self> {
        let task = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let kind = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let reason = u32::from_le_bytes([b[8], b[9], b[10], b[11]]);
        if kind != EVENT_EXIT && kind != EVENT_KILL {
            return None;
        }
        if reason > KILL_OTHER {
            return None;
        }
        let status = u32::from_le_bytes([b[12], b[13], b[14], b[15]]);
        let addr = u64::from_le_bytes([b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23]]);
        let pc = u64::from_le_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]]);
        // An exit has no kill reason and no fault address; a kill always has one.
        if kind == EVENT_EXIT && (reason != KILL_NONE || addr != 0 || pc != 0) {
            return None;
        }
        if kind == EVENT_KILL && reason == KILL_NONE {
            return None;
        }
        Some(Self {
            task,
            kind,
            reason,
            status,
            addr,
            pc,
        })
    }
}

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
/// Shared memory must outlive every mapping of it (`test=mem-life`).
pub const OP_MLIFE_A: u64 = 28;
pub const OP_MLIFE_B: u64 = 29;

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
    Wait,
    Wake,
    HeapGrow,
    InitrdList,
    InitrdRead,
    Spawn,
    DevList,
    DevOpen,
    DevMmio,
    DevIrq,
    DmaAlloc,
    DevConfig,
    FsOpen,
    FsRead,
    FsWrite,
    FsClose,
    FsStat,
    FsList,
    FsMkdir,
    FsRemove,
    FsRename,
    FsReadPath,
    FsWritePath,
    PipeCreate,
    PipeRead,
    PipeWrite,
    PipeClose,
    SpawnCmd,
    Cmdline,
    TtyRead,
    NetOpen,
    NetInfo,
    NetRx,
    NetTx,
    SockOpen,
    SockBind,
    SockConnect,
    SockSend,
    SockRecv,
    SockClose,
    SockPoll,
    AppList,
    AppStart,
    AppStop,
    FilePick,
    FileRevoke,
    FileRead,
    FileWrite,
    Random,
    SystemSet,
    AppUninstall,
    FsSeek,
    Time,
    Radio,
    DevReset,
    DisplayGrant,
    DisplayMap,
    Clock,
    Alarm,
    Pending,
    Usage,
    Bell,
    TrySend,
    Invite,
    Host,
    MemUnmap,
    Share,
    SpawnConfined,
    Port,
    InspectGrant,
    TaskList,
    NetGrant,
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
        SYS_WAIT => Some(Syscall::Wait),
        SYS_WAKE => Some(Syscall::Wake),
        SYS_HEAP_GROW => Some(Syscall::HeapGrow),
        SYS_INITRD_LIST => Some(Syscall::InitrdList),
        SYS_INITRD_READ => Some(Syscall::InitrdRead),
        SYS_SPAWN => Some(Syscall::Spawn),
        SYS_DEV_LIST => Some(Syscall::DevList),
        SYS_DEV_OPEN => Some(Syscall::DevOpen),
        SYS_DEV_MMIO => Some(Syscall::DevMmio),
        SYS_DEV_IRQ => Some(Syscall::DevIrq),
        SYS_DMA_ALLOC => Some(Syscall::DmaAlloc),
        SYS_DEV_CONFIG => Some(Syscall::DevConfig),
        SYS_FS_OPEN => Some(Syscall::FsOpen),
        SYS_FS_READ => Some(Syscall::FsRead),
        SYS_FS_WRITE => Some(Syscall::FsWrite),
        SYS_FS_CLOSE => Some(Syscall::FsClose),
        SYS_FS_STAT => Some(Syscall::FsStat),
        SYS_FS_LIST => Some(Syscall::FsList),
        SYS_FS_MKDIR => Some(Syscall::FsMkdir),
        SYS_FS_REMOVE => Some(Syscall::FsRemove),
        SYS_FS_RENAME => Some(Syscall::FsRename),
        SYS_FS_READPATH => Some(Syscall::FsReadPath),
        SYS_FS_WRITEPATH => Some(Syscall::FsWritePath),
        SYS_PIPE_CREATE => Some(Syscall::PipeCreate),
        SYS_PIPE_READ => Some(Syscall::PipeRead),
        SYS_PIPE_WRITE => Some(Syscall::PipeWrite),
        SYS_PIPE_CLOSE => Some(Syscall::PipeClose),
        SYS_SPAWN_CMD => Some(Syscall::SpawnCmd),
        SYS_CMDLINE => Some(Syscall::Cmdline),
        SYS_TTY_READ => Some(Syscall::TtyRead),
        SYS_NET_OPEN => Some(Syscall::NetOpen),
        SYS_NET_INFO => Some(Syscall::NetInfo),
        SYS_NET_RX => Some(Syscall::NetRx),
        SYS_NET_TX => Some(Syscall::NetTx),
        SYS_SOCK_OPEN => Some(Syscall::SockOpen),
        SYS_SOCK_BIND => Some(Syscall::SockBind),
        SYS_SOCK_CONNECT => Some(Syscall::SockConnect),
        SYS_SOCK_SEND => Some(Syscall::SockSend),
        SYS_SOCK_RECV => Some(Syscall::SockRecv),
        SYS_SOCK_CLOSE => Some(Syscall::SockClose),
        SYS_SOCK_POLL => Some(Syscall::SockPoll),
        SYS_APP_LIST => Some(Syscall::AppList),
        SYS_APP_START => Some(Syscall::AppStart),
        SYS_APP_STOP => Some(Syscall::AppStop),
        SYS_FILE_PICK => Some(Syscall::FilePick),
        SYS_FILE_REVOKE => Some(Syscall::FileRevoke),
        SYS_FILE_READ => Some(Syscall::FileRead),
        SYS_FILE_WRITE => Some(Syscall::FileWrite),
        SYS_RANDOM => Some(Syscall::Random),
        SYS_SYSTEM_SET => Some(Syscall::SystemSet),
        SYS_APP_UNINSTALL => Some(Syscall::AppUninstall),
        SYS_FS_SEEK => Some(Syscall::FsSeek),
        SYS_TIME => Some(Syscall::Time),
        SYS_RADIO => Some(Syscall::Radio),
        SYS_DEV_RESET => Some(Syscall::DevReset),
        SYS_DISPLAY_GRANT => Some(Syscall::DisplayGrant),
        SYS_DISPLAY_MAP => Some(Syscall::DisplayMap),
        SYS_CLOCK => Some(Syscall::Clock),
        SYS_ALARM => Some(Syscall::Alarm),
        SYS_PENDING => Some(Syscall::Pending),
        SYS_USAGE => Some(Syscall::Usage),
        SYS_BELL => Some(Syscall::Bell),
        SYS_TRY_SEND => Some(Syscall::TrySend),
        SYS_INVITE => Some(Syscall::Invite),
        SYS_HOST => Some(Syscall::Host),
        SYS_MEM_UNMAP => Some(Syscall::MemUnmap),
        SYS_SHARE => Some(Syscall::Share),
        SYS_SPAWN_CONFINED => Some(Syscall::SpawnConfined),
        SYS_PORT => Some(Syscall::Port),
        SYS_INSPECT_GRANT => Some(Syscall::InspectGrant),
        SYS_TASK_LIST => Some(Syscall::TaskList),
        SYS_NET_GRANT => Some(Syscall::NetGrant),
        _ => None,
    }
}

/// Maximum Weaves the M3 scheduler tracks (including a crash Weave in that test).
pub const MAX_WEAVES: usize = 32;

/// The priority of a Weave. It is a weight, not a rank: a heavier Weave gets a
/// larger share of the CPU, and every Weave still runs (D76).
pub const WEIGHT_LOW: u32 = 1;
pub const WEIGHT_NORMAL: u32 = 4;
pub const WEIGHT_HIGH: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Low,
    Normal,
    High,
}

impl Priority {
    /// How many shares this priority gets relative to [`Priority::Low`].
    pub const fn weight(self) -> u32 {
        match self {
            Priority::Low => WEIGHT_LOW,
            Priority::Normal => WEIGHT_NORMAL,
            Priority::High => WEIGHT_HIGH,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
        }
    }
}

/// The distance one unit of weight adds to `pass`, in fixed point. Any power of
/// two above the largest weight divides evenly.
pub const STRIDE_UNIT: u64 = 1 << 20;

/// The stride of a weight: `pass` grows by this after every turn.
pub const fn stride(weight: u32) -> u64 {
    let w = if weight == 0 { 1 } else { weight };
    STRIDE_UNIT.div_ceil(w as u64)
}

/// The `pass` with which a Weave that has waited comes back to a CPU at `floor`: never
/// behind, so that waiting earns no burst of turns, and never far ahead, as it can be
/// after moving from a CPU that has come further.
pub fn rejoin(own: u64, floor: u64) -> u64 {
    own.clamp(floor, floor.saturating_add(STRIDE_UNIT))
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    id: u32,
    pass: u64,
    stride: u64,
}

/// A weighted fair ready queue of Weave ids (stride scheduling, D76).
///
/// Every ready Weave has a `pass`. The Weave with the lowest `pass` is picked
/// next; its `pass` then grows by `STRIDE_UNIT / weight`. With equal weights
/// that is plain round-robin, because the picked entry moves to the back and
/// ties go to the entry that has waited longest. With different weights each
/// Weave gets a CPU share proportional to its weight, and no Weave starves
/// because `pass` never stops growing for the one that runs.
///
/// `pass` belongs to the Weave while it runs: the caller stores the value
/// returned by [`RunQueue::dequeue`] and gives it back to [`RunQueue::enqueue`].
/// A Weave that was preempted therefore resumes at the point it had reached.
#[derive(Debug, Clone)]
pub struct RunQueue {
    entries: [Entry; MAX_WEAVES],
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
            entries: [Entry {
                id: 0,
                pass: 0,
                stride: 0,
            }; MAX_WEAVES],
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The lowest `pass` among the ready Weaves, or 0 when the queue is empty.
    /// A Weave that enters the queue starts here, so it neither gets a burst of
    /// old credit nor waits behind work that is already far ahead.
    pub fn min_pass(&self) -> u64 {
        self.entries[..self.len]
            .iter()
            .map(|e| e.pass)
            .min()
            .unwrap_or(0)
    }

    /// Where a Weave that joins this CPU starts: the lowest `pass` among the ready
    /// ones and the one that runs. `None` when the CPU has neither: it has no say,
    /// and must not be read as zero.
    pub fn floor(&self, running: Option<u64>) -> Option<u64> {
        let ready = self.entries[..self.len].iter().map(|e| e.pass).min();
        ready.into_iter().chain(running).min()
    }

    /// Adds `id` at the tail with `priority` and its own `pass`. Refuses a
    /// duplicate, a full queue, or an id that is already running in it.
    pub fn enqueue(&mut self, id: u32, priority: Priority, pass: u64) -> bool {
        if self.len >= MAX_WEAVES || self.contains(id) {
            return false;
        }
        self.entries[self.len] = Entry {
            id,
            pass,
            stride: stride(priority.weight()),
        };
        self.len += 1;
        true
    }

    /// Removes the Weave with the lowest `pass`, advances its `pass` by its
    /// stride, and returns the id and the new `pass`.
    pub fn dequeue(&mut self) -> Option<(u32, u64)> {
        if self.len == 0 {
            return None;
        }
        let mut best = 0usize;
        for i in 1..self.len {
            if self.entries[i].pass < self.entries[best].pass {
                best = i;
            }
        }
        let e = self.entries[best];
        let pass = e.pass.saturating_add(e.stride);
        for i in best..self.len - 1 {
            self.entries[i] = self.entries[i + 1];
        }
        self.len -= 1;
        Some((e.id, pass))
    }

    pub fn contains(&self, id: u32) -> bool {
        self.entries[..self.len].iter().any(|e| e.id == id)
    }

    /// Drops `id` wherever it sits, keeping the relative order of the others.
    pub fn remove(&mut self, id: u32) -> bool {
        let Some(pos) = self.entries[..self.len].iter().position(|e| e.id == id) else {
            return false;
        };
        for i in pos..self.len - 1 {
            self.entries[i] = self.entries[i + 1];
        }
        self.len -= 1;
        true
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries[..self.len].iter().map(|e| e.id)
    }
}

/// The key a futex-like wait is filed under: the address space and the word
/// address inside it. Two Tasks that map the same memory at different addresses
/// therefore do not share a wait unless they agree on the address (M5 T8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitKey {
    pub space: u32,
    pub addr: u64,
}

/// Maximum blocked waiters the kernel waits on at once.
pub const MAX_WAITERS: usize = 16;

#[derive(Debug, Clone, Copy)]
struct Waiter {
    key: WaitKey,
    weave: u32,
}

/// Blocked waiters for a memory word, in the order they blocked.
#[derive(Debug, Clone)]
pub struct WaitTable {
    entries: [Option<Waiter>; MAX_WAITERS],
    len: usize,
}

impl Default for WaitTable {
    fn default() -> Self {
        Self::new()
    }
}

impl WaitTable {
    pub const fn new() -> Self {
        WaitTable {
            entries: [None; MAX_WAITERS],
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Registers `weave` as waiting on `key`. Refuses a full table, and refuses a
    /// second entry for the same Weave so a killed waiter can never be left behind.
    pub fn wait(&mut self, key: WaitKey, weave: u32) -> bool {
        if self.len >= MAX_WAITERS || self.contains(weave) {
            return false;
        }
        self.entries[self.len] = Some(Waiter { key, weave });
        self.len += 1;
        true
    }

    pub fn contains(&self, weave: u32) -> bool {
        self.entries[..self.len]
            .iter()
            .any(|e| e.is_some_and(|w| w.weave == weave))
    }

    /// Removes up to `count` waiters for `key`, oldest first, into `out`, and
    /// returns how many were written. The others keep their place in the order.
    pub fn wake(&mut self, key: WaitKey, count: usize, out: &mut [u32]) -> usize {
        let limit = count.min(out.len());
        let mut woken = 0usize;
        let mut i = 0usize;
        while i < self.len && woken < limit {
            if self.entries[i].is_some_and(|w| w.key == key) {
                out[woken] = self.entries[i].unwrap_or(Waiter { key, weave: 0 }).weave;
                woken += 1;
                for j in i..self.len - 1 {
                    self.entries[j] = self.entries[j + 1];
                }
                self.len -= 1;
            } else {
                i += 1;
            }
        }
        woken
    }

    /// Removes `weave` from the table, wherever it is (used when it is killed or
    /// exits while blocked).
    pub fn remove(&mut self, weave: u32) -> bool {
        let Some(pos) = self.entries[..self.len]
            .iter()
            .position(|e| e.is_some_and(|w| w.weave == weave))
        else {
            return false;
        };
        for j in pos..self.len - 1 {
            self.entries[j] = self.entries[j + 1];
        }
        self.entries[self.len - 1] = None;
        self.len -= 1;
        true
    }

    /// The Weaves waiting on `key`, oldest first.
    pub fn waiters(&self, key: WaitKey) -> impl Iterator<Item = u32> + '_ {
        self.entries[..self.len]
            .iter()
            .flatten()
            .filter(move |w| w.key == key)
            .map(|w| w.weave)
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
        assert_eq!(classify(SYS_WAIT), Some(Syscall::Wait));
        assert_eq!(classify(SYS_WAKE), Some(Syscall::Wake));
        assert_eq!(classify(SYS_HEAP_GROW), Some(Syscall::HeapGrow));
        assert_eq!(classify(SYS_INITRD_LIST), Some(Syscall::InitrdList));
        assert_eq!(classify(SYS_INITRD_READ), Some(Syscall::InitrdRead));
        assert_eq!(classify(SYS_SPAWN), Some(Syscall::Spawn));
        assert_eq!(classify(SYS_DEV_LIST), Some(Syscall::DevList));
        assert_eq!(classify(SYS_DEV_OPEN), Some(Syscall::DevOpen));
        assert_eq!(classify(SYS_DEV_MMIO), Some(Syscall::DevMmio));
        assert_eq!(classify(SYS_DEV_IRQ), Some(Syscall::DevIrq));
        assert_eq!(classify(SYS_DMA_ALLOC), Some(Syscall::DmaAlloc));
        assert_eq!(classify(SYS_DEV_CONFIG), Some(Syscall::DevConfig));
        assert_eq!(classify(SYS_PIPE_CREATE), Some(Syscall::PipeCreate));
        assert_eq!(classify(SYS_PIPE_READ), Some(Syscall::PipeRead));
        assert_eq!(classify(SYS_PIPE_WRITE), Some(Syscall::PipeWrite));
        assert_eq!(classify(SYS_PIPE_CLOSE), Some(Syscall::PipeClose));
        assert_eq!(classify(SYS_SPAWN_CMD), Some(Syscall::SpawnCmd));
        assert_eq!(classify(SYS_CMDLINE), Some(Syscall::Cmdline));
        assert_eq!(classify(SYS_TTY_READ), Some(Syscall::TtyRead));
        assert_eq!(classify(SYS_DISPLAY_GRANT), Some(Syscall::DisplayGrant));
        assert_eq!(classify(SYS_INSPECT_GRANT), Some(Syscall::InspectGrant));
        assert_eq!(classify(SYS_TASK_LIST), Some(Syscall::TaskList));
        assert_eq!(classify(SYS_NET_GRANT), Some(Syscall::NetGrant));
        assert_eq!(classify(SYS_DISPLAY_MAP), Some(Syscall::DisplayMap));
        assert_eq!(classify(SYS_CLOCK), Some(Syscall::Clock));
        assert_eq!(classify(SYS_RADIO), Some(Syscall::Radio));
        assert_eq!(classify(SYS_DEV_RESET), Some(Syscall::DevReset));
        assert_eq!(classify(SYS_ALARM), Some(Syscall::Alarm));
        assert_eq!(classify(SYS_PENDING), Some(Syscall::Pending));
        assert_eq!(classify(SYS_USAGE), Some(Syscall::Usage));
        assert_eq!(classify(SYS_BELL), Some(Syscall::Bell));
        assert_eq!(classify(SYS_TRY_SEND), Some(Syscall::TrySend));
        assert_eq!(classify(SYS_INVITE), Some(Syscall::Invite));
        assert_eq!(classify(SYS_HOST), Some(Syscall::Host));
        assert_eq!(classify(SYS_MEM_UNMAP), Some(Syscall::MemUnmap));
        assert_eq!(classify(SYS_SHARE), Some(Syscall::Share));
        assert_eq!(classify(SYS_SPAWN_CONFINED), Some(Syscall::SpawnConfined));
        assert_eq!(classify(SYS_PORT), Some(Syscall::Port));
        assert_eq!(classify(SYS_NET_OPEN), Some(Syscall::NetOpen));
        assert_eq!(classify(SYS_NET_INFO), Some(Syscall::NetInfo));
        assert_eq!(classify(SYS_NET_RX), Some(Syscall::NetRx));
        assert_eq!(classify(SYS_NET_TX), Some(Syscall::NetTx));
        assert_eq!(classify(SYS_SOCK_OPEN), Some(Syscall::SockOpen));
        assert_eq!(classify(SYS_SOCK_BIND), Some(Syscall::SockBind));
        assert_eq!(classify(SYS_SOCK_CONNECT), Some(Syscall::SockConnect));
        assert_eq!(classify(SYS_SOCK_SEND), Some(Syscall::SockSend));
        assert_eq!(classify(SYS_SOCK_RECV), Some(Syscall::SockRecv));
        assert_eq!(classify(SYS_SOCK_CLOSE), Some(Syscall::SockClose));
        assert_eq!(classify(SYS_SOCK_POLL), Some(Syscall::SockPoll));
        assert_eq!(classify(SYS_SYSTEM_SET), Some(Syscall::SystemSet));
        assert_eq!(classify(13), None);
        assert_eq!(classify(99), None);
        assert_eq!(ERR_DENIED, u64::MAX - 2);
        assert_ne!(ERR_DENIED, ERR_FAULT);
        assert_ne!(ERR_BAD_HANDLE, ERR_DENIED);
        assert_eq!(ERR_UNKNOWN, u64::MAX);
        assert_ne!(ERR_FAULT, ERR_UNKNOWN);
    }

    #[test]
    fn task_event_roundtrips_and_rejects_bad_kinds() {
        let e = TaskEvent {
            task: 7,
            kind: EVENT_KILL,
            reason: KILL_PAGE_FAULT,
            status: 0,
            addr: 0x4000_00e0_0000,
            pc: 0x4000_0000_1234,
        };
        let bytes = e.to_bytes();
        assert_eq!(TaskEvent::from_bytes(&bytes), Some(e));
        let exit = TaskEvent {
            task: 3,
            kind: EVENT_EXIT,
            reason: KILL_NONE,
            status: 42,
            addr: 0,
            pc: 0,
        };
        let bytes = exit.to_bytes();
        assert_eq!(TaskEvent::from_bytes(&bytes), Some(exit));
        let mut bad = e.to_bytes();
        bad[4] = 9;
        assert_eq!(TaskEvent::from_bytes(&bad), None);
        let mut bad = e.to_bytes();
        bad[8] = 9;
        assert_eq!(TaskEvent::from_bytes(&bad), None);
        let mut bad = exit.to_bytes();
        bad[8] = KILL_PAGE_FAULT as u8;
        assert_eq!(TaskEvent::from_bytes(&bad), None);
        let mut bad = e.to_bytes();
        bad[8] = KILL_NONE as u8;
        assert_eq!(TaskEvent::from_bytes(&bad), None);
    }

    #[test]
    fn ready_queue_is_round_robin() {
        let mut q = RunQueue::new();
        assert!(q.is_empty());
        assert!(q.enqueue(1, Priority::Normal, 0));
        assert!(q.enqueue(2, Priority::Normal, 0));
        assert!(q.enqueue(3, Priority::Normal, 0));
        assert!(
            !q.enqueue(2, Priority::Normal, 0),
            "a Weave is not queued twice"
        );
        let (id, pass) = q.dequeue().unwrap();
        assert_eq!(id, 1);
        let (id, _) = q.dequeue().unwrap();
        assert_eq!(id, 2);
        assert!(q.enqueue(1, Priority::Normal, pass));
        assert_eq!(q.dequeue().map(|(id, _)| id), Some(3));
        assert_eq!(q.dequeue().map(|(id, _)| id), Some(1));
        assert!(q.is_empty());
    }

    #[test]
    fn remove_drops_a_killed_weave_from_the_middle() {
        let mut q = RunQueue::new();
        for id in [1, 2, 3, 4] {
            assert!(q.enqueue(id, Priority::Normal, 0));
        }
        assert!(q.remove(3));
        assert!(!q.remove(3));
        let got: Vec<u32> = q.iter().collect();
        assert_eq!(got, vec![1, 2, 4]);
        assert_eq!(q.dequeue().map(|(id, _)| id), Some(1));
        assert!(q.remove(4));
        let got: Vec<u32> = q.iter().collect();
        assert_eq!(got, vec![2]);
    }

    /// Runs `ids` with the given priorities for `turns` picks; every pick is
    /// handed straight back with the pass it returned, as a preempted Weave is.
    fn simulate(ids: &[(u32, Priority)], turns: usize) -> Vec<u32> {
        let mut q = RunQueue::new();
        for &(id, p) in ids {
            let mp = q.min_pass();
            assert!(q.enqueue(id, p, mp));
        }
        let mut order = Vec::new();
        for _ in 0..turns {
            let (id, pass) = q.dequeue().unwrap();
            order.push(id);
            // The Weave ran and was preempted: put it back with its own pass.
            let prio = ids.iter().find(|(i, _)| *i == id).unwrap().1;
            assert!(q.enqueue(id, prio, pass));
        }
        order
    }

    #[test]
    fn high_priority_gets_eight_times_the_turns_and_low_never_starves() {
        let order = simulate(&[(0, Priority::High), (1, Priority::Low)], 90);
        let high = order.iter().filter(|&&id| id == 0).count();
        let low = order.iter().filter(|&&id| id == 1).count();
        assert!(low >= 9, "the low Weave ran only {low} of 90 turns");
        assert!(
            high >= 7 * low,
            "high ran {high} and low {low}: not the 8:1 share"
        );
        // No long starvation: low shows up in every window of nine turns
        // after the first one.
        for w in order[9..].windows(9) {
            assert!(w.contains(&1), "low was absent for nine turns in a row");
        }
    }

    #[test]
    fn a_preempted_weave_keeps_its_place_in_the_share() {
        let mut q = RunQueue::new();
        q.enqueue(0, Priority::High, 0);
        q.enqueue(1, Priority::Low, 0);
        // One turn of the high Weave, then back with the pass it reached.
        let (id, pass) = q.dequeue().unwrap();
        assert_eq!(id, 0);
        assert_eq!(pass, stride(WEIGHT_HIGH));
        assert!(q.enqueue(id, Priority::High, pass));
        // A Weave that freshly joins starts at the queue's lowest pass and
        // does not jump ahead of the one that has waited.
        assert_eq!(q.min_pass(), 0);
        let order = simulate(&[(0, Priority::High), (1, Priority::Low)], 18);
        let high = order.iter().filter(|&&id| id == 0).count();
        let low = order.iter().filter(|&&id| id == 1).count();
        assert!(high > low && low >= 2, "high {high}, low {low}");
    }

    #[test]
    fn a_new_weave_shares_with_one_that_has_run_for_long() {
        // One Weave has run for long, and runs now: the queue is empty.
        let mut q = RunQueue::new();
        let far = 5_000 * stride(WEIGHT_NORMAL);
        assert_eq!(q.floor(None), None);
        let floor = q.floor(Some(far)).unwrap();
        assert_eq!(floor, far);
        assert!(q.enqueue(1, Priority::Normal, floor));
        // Both are now preempted in turn: the old one gets every other turn.
        assert!(q.enqueue(0, Priority::Normal, far));
        let mut turns = Vec::new();
        for _ in 0..10 {
            let (id, pass) = q.dequeue().unwrap();
            turns.push(id);
            assert!(q.enqueue(id, Priority::Normal, pass));
        }
        assert_eq!(turns.iter().filter(|&&id| id == 0).count(), 5, "{turns:?}");
        // With Weaves ready, the lowest of them and the running one is the floor.
        assert_eq!(q.floor(Some(0)), Some(0));
        assert_eq!(q.floor(None), q.floor(Some(u64::MAX)));
    }

    #[test]
    fn coming_back_is_never_behind_and_never_far_ahead() {
        assert_eq!(rejoin(10, 500), 500);
        assert_eq!(rejoin(600, 500), 600);
        assert_eq!(rejoin(u64::MAX, 500), 500 + STRIDE_UNIT);
    }

    #[test]
    fn random_queue_operations_stay_consistent() {
        let mut q = RunQueue::new();
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let prios = [Priority::Low, Priority::Normal, Priority::High];
        let mut held = [0u64; 12];
        for _ in 0..20_000 {
            match rnd() % 3 {
                0 => {
                    let id = (rnd() % 10) as u32;
                    let p = prios[(rnd() % 3) as usize];
                    let pass = if held[id as usize] == 0 {
                        q.min_pass()
                    } else {
                        held[id as usize]
                    };
                    if q.enqueue(id, p, pass) {
                        held[id as usize] = 1;
                    }
                }
                1 => {
                    if let Some((id, pass)) = q.dequeue() {
                        let unique = q.iter().filter(|&x| x == id).count();
                        assert_eq!(unique, 0, "dequeued id still in the queue");
                        held[id as usize] = pass;
                    }
                }
                _ => {
                    let id = (rnd() % 10) as u32;
                    let had = q.remove(id);
                    assert!(!q.contains(id), "removed id {id} is still queued");
                    if had {
                        held[id as usize] = 0;
                    }
                }
            }
            assert!(q.len() <= MAX_WEAVES);
        }
    }

    #[test]
    fn wait_table_wakes_oldest_first_and_only_the_key() {
        let mut t = WaitTable::new();
        let a = WaitKey {
            space: 1,
            addr: 0x1000,
        };
        let b = WaitKey {
            space: 1,
            addr: 0x2000,
        };
        assert!(t.wait(a, 10));
        assert!(t.wait(b, 11));
        assert!(t.wait(a, 12));
        assert!(!t.wait(a, 10), "a Weave waits only once");
        assert_eq!(t.len(), 3);
        let mut out = [0u32; 4];
        assert_eq!(t.wake(a, 1, &mut out), 1);
        assert_eq!(out[0], 10);
        assert_eq!(t.waiters(a).collect::<Vec<_>>(), vec![12]);
        assert_eq!(t.wake(a, 5, &mut out), 1);
        assert_eq!(out[0], 12);
        assert!(t.waiters(a).next().is_none());
        assert_eq!(t.wake(b, 1, &mut out), 1);
        assert_eq!(out[0], 11);
        assert!(t.is_empty());
    }

    #[test]
    fn wait_table_remove_and_limits_hold() {
        let mut t = WaitTable::new();
        let key = WaitKey { space: 0, addr: 4 };
        for w in 0..MAX_WAITERS as u32 {
            assert!(t.wait(key, w));
        }
        assert!(!t.wait(key, 100), "the table is bounded");
        assert!(t.remove(5));
        assert!(!t.remove(5));
        assert!(!t.contains(5));
        assert!(t.wait(key, 100));
        let mut out = [0u32; MAX_WAITERS];
        let n = t.wake(key, 100, &mut out);
        assert_eq!(n, MAX_WAITERS);
        assert!(out[..n].contains(&100));
        assert!(!out[..n].contains(&5));
        assert!(t.is_empty());
    }

    #[test]
    fn random_wait_wake_remove_stays_consistent() {
        let mut t = WaitTable::new();
        let mut members = Vec::new();
        let mut state = 0xD1B5_4A32_D192_ED03u64;
        let mut rnd = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut out = [0u32; MAX_WAITERS];
        for _ in 0..5000 {
            let key = WaitKey {
                space: (rnd() % 2) as u32,
                addr: (rnd() % 3) * 4,
            };
            let weave = (rnd() % 24) as u32;
            match rnd() % 3 {
                0 => {
                    let ok = t.wait(key, weave);
                    let expected = !members.contains(&weave) && members.len() < MAX_WAITERS;
                    assert_eq!(ok, expected);
                    if ok {
                        members.push(weave);
                    }
                }
                1 => {
                    let count = (rnd() % 4) as usize;
                    let n = t.wake(key, count, &mut out);
                    assert!(n <= count);
                    for &w in &out[..n] {
                        let before = members.len();
                        members.retain(|&x| x != w);
                        assert_eq!(members.len() + 1, before);
                        assert!(!t.contains(w));
                    }
                }
                _ => {
                    let had = t.remove(weave);
                    let before = members.len();
                    members.retain(|&x| x != weave);
                    assert_eq!(had, before != members.len());
                    assert!(!t.contains(weave));
                }
            }
            assert_eq!(t.len(), members.len());
        }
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

#[cfg(test)]
mod i8042_tests {
    use super::i8042_allowed;

    #[test]
    fn nothing_that_resets_the_machine_gets_through() {
        for command in 0..=0x1ff {
            let allowed = i8042_allowed(0x64, Some(command));
            let needed = [0x20, 0x60, 0xa7, 0xa8, 0xad, 0xae, 0xd4].contains(&command);
            assert_eq!(allowed, needed, "{command:#x}");
        }
        assert!(i8042_allowed(0x60, None) && i8042_allowed(0x64, None));
        assert!(i8042_allowed(0x60, Some(0xff)) && !i8042_allowed(0x60, Some(0x100)));
        // No other port of the machine: not the reset register, not the serial one.
        for port in [0x61, 0x70, 0x92, 0xcf9, 0x3f8] {
            assert!(!i8042_allowed(port, None) && !i8042_allowed(port, Some(0)));
        }
    }
}

/// The local APIC of a PC has two ways in: a window in memory (xAPIC), and, when the
/// firmware has switched it over (x2APIC, common on new machines), model specific
/// registers. This is the register number for an offset in the window.
pub fn x2apic_msr(offset: u32) -> u32 {
    0x800 + (offset >> 4)
}

/// The interrupt command of x2APIC is one 64-bit register: the whole destination id
/// above the command.
pub fn x2apic_command(destination: u32, low: u32) -> u64 {
    u64::from(destination) << 32 | u64::from(low)
}

/// What `IA32_APIC_BASE` is to be: a controller in x2APIC mode is left in it (going back
/// in one step faults, and new machines do not allow it at all), one in xAPIC mode gets
/// its window at `window`.
pub fn apic_base(msr: u64, window: u64) -> u64 {
    const ENABLE: u64 = 1 << 11;
    const X2: u64 = 1 << 10;
    if msr & X2 != 0 {
        msr | ENABLE
    } else {
        (msr & 0xfff) | (window & !0xfff) | ENABLE
    }
}

#[cfg(test)]
mod apic_tests {
    use super::{apic_base, x2apic_command, x2apic_msr};

    #[test]
    fn a_controller_the_firmware_switched_over_stays_switched() {
        // What an HP zBook 8 G1i has at start: x2APIC on, this CPU the first one. Writing
        // 0xfee00900, the old mode, faulted there.
        assert_eq!(apic_base(0xfee0_0d00, 0xfee0_0000), 0xfee0_0d00);
        assert_eq!(apic_base(0xfee0_0900, 0xfee0_0000), 0xfee0_0900);
        assert_eq!(apic_base(0x0000_0100, 0xfee0_0000), 0xfee0_0900);
        assert_eq!(apic_base(0xfee0_0400, 0), 0xfee0_0c00);
    }

    #[test]
    fn registers_and_commands_have_their_numbers() {
        // Id, end of interrupt, spurious vector, command, timer and its divider.
        for (offset, msr) in [
            (0x020, 0x802),
            (0x080, 0x808),
            (0x0b0, 0x80b),
            (0x0f0, 0x80f),
            (0x300, 0x830),
            (0x320, 0x832),
            (0x380, 0x838),
            (0x390, 0x839),
            (0x3e0, 0x83e),
        ] {
            assert_eq!(x2apic_msr(offset), msr);
        }
        assert_eq!(x2apic_command(0x1_0004, 0x4500), 0x0001_0004_0000_4500);
    }
}
