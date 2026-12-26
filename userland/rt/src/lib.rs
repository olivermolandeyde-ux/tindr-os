// SPDX-License-Identifier: Apache-2.0
//! ZELQA's Rust runtime for user programs (D84).
//!
//! The kernel enters `_start` with three argument registers (r12/r13/r14 on
//! x86-64, x19/x20/x21 on AArch64). `_start` calls the program's
//! `extern "C" fn zelqa_main(a0, a1, a2) -> i32`, passes its return value to
//! `exit`, and never returns. Programs get syscall wrappers, a `#[global_allocator]`
//! backed by `zelqa-alloc` and `SYS_HEAP_GROW`, and a panic handler that writes
//! `panic: ...` and exits with status 101.
#![no_std]

extern crate alloc;

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use zelqa_alloc::{Grow, Heap};

pub const SYS_WRITE: u64 = 0;
pub const SYS_YIELD: u64 = 1;
pub const SYS_EXIT: u64 = 2;
pub const SYS_GATE_CREATE: u64 = 3;
pub const SYS_SEND: u64 = 4;
pub const SYS_MEM_CREATE: u64 = 8;
pub const SYS_MEM_MAP: u64 = 9;
pub const SYS_REG_REGISTER: u64 = 10;
pub const SYS_REG_LOOKUP: u64 = 11;
pub const SYS_RECV: u64 = 5;
pub const SYS_HEAP_GROW: u64 = 16;
pub const SYS_INITRD_LIST: u64 = 17;
pub const SYS_INITRD_READ: u64 = 18;
pub const SYS_SPAWN: u64 = 19;
pub const SYS_DEV_LIST: u64 = 20;
pub const SYS_DEV_OPEN: u64 = 21;
pub const SYS_DEV_MMIO: u64 = 22;
pub const SYS_DEV_IRQ: u64 = 23;
pub const SYS_DMA_ALLOC: u64 = 24;
pub const SYS_DEV_CONFIG: u64 = 25;
pub const SYS_PORT: u64 = 80;
pub const SYS_INSPECT_GRANT: u64 = 81;
pub const SYS_TASK_LIST: u64 = 82;
pub const SYS_NET_GRANT: u64 = 83;

/// One byte from a port of the keyboard controller held as `device`.
pub fn port_read(device: u64, port: u16) -> u64 {
    syscall(SYS_PORT, device, u64::from(port), u64::MAX, 0)
}

/// One byte to such a port.
pub fn port_write(device: u64, port: u16, value: u8) -> u64 {
    syscall(SYS_PORT, device, u64::from(port), u64::from(value), 0)
}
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
pub const SYS_PIPE_CREATE: u64 = 37;
pub const SYS_PIPE_READ: u64 = 38;
pub const SYS_PIPE_WRITE: u64 = 39;
pub const SYS_PIPE_CLOSE: u64 = 40;
pub const SYS_SPAWN_CMD: u64 = 41;
pub const SYS_CMDLINE: u64 = 42;
pub const SYS_TTY_READ: u64 = 43;
pub const SYS_CLOSE: u64 = 12;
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
pub const SYS_APP_LIST: u64 = 55;
pub const SYS_APP_START: u64 = 56;
pub const SYS_APP_STOP: u64 = 57;
pub const SYS_FILE_PICK: u64 = 58;
pub const SYS_FILE_REVOKE: u64 = 59;
pub const SYS_FILE_READ: u64 = 60;
pub const SYS_FILE_WRITE: u64 = 61;
pub const SYS_RANDOM: u64 = 62;
pub const SYS_SYSTEM_SET: u64 = 63;
pub const SYS_APP_UNINSTALL: u64 = 64;
pub const SYS_FS_SEEK: u64 = 65;
pub const SYS_TIME: u64 = 66;
pub const SYS_RADIO: u64 = 84;
pub const SYS_DEV_RESET: u64 = 85;
pub const ERR_BAD_HANDLE: u64 = u64::MAX - 3;
pub const ERR_NOMEM: u64 = u64::MAX - 4;
pub const ERR_BUSY: u64 = u64::MAX - 5;
pub const ERR_NOT_FOUND: u64 = u64::MAX - 6;
pub const ERR_TOO_BIG: u64 = u64::MAX - 8;
pub const ERR_DENIED: u64 = u64::MAX - 2;
pub const ERR_FAULT: u64 = u64::MAX - 1;
pub const ERR_AGAIN: u64 = u64::MAX - 10;
pub const ERR_PIPE: u64 = u64::MAX - 11;
pub const ERR_NET: u64 = u64::MAX - 12;

#[cfg(target_arch = "x86_64")]
pub fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
    let ret: u64;
    // SAFETY: the ZELQA syscall ABI; rcx and r11 are clobbered by `syscall`.
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            in("r10") d,
            out("rcx") _,
            out("r11") _,
        );
    }
    ret
}

#[cfg(target_arch = "aarch64")]
pub fn syscall(n: u64, a: u64, b: u64, c: u64, d: u64) -> u64 {
    let ret: u64;
    // SAFETY: the ZELQA syscall ABI; x8 carries the number and x0 the result.
    unsafe {
        core::arch::asm!(
            "svc #0",
            in("x8") n,
            inlateout("x0") a => ret,
            in("x1") b,
            in("x2") c,
            in("x3") d,
        );
    }
    ret
}

pub fn write(bytes: &[u8]) -> u64 {
    syscall(
        SYS_WRITE,
        bytes.as_ptr() as u64,
        bytes.len() as u64,
        0,
        0,
    )
}

/// Writes a string to the serial console (through the kernel's `write`).
pub fn say(s: &str) {
    let _ = write(s.as_bytes());
}

/// Lists the verified application package at `index` into `buf`; returns the
/// name length or an error.
pub fn app_list(index: u64, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_APP_LIST,
        index,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        0,
    )
}

/// Starts a verified package by name or initrd path, optionally supervised by a gate.
pub fn app_start(name: &str, supervisor: u64, arg0: u64) -> u64 {
    syscall(
        SYS_APP_START,
        name.as_ptr() as u64,
        name.len() as u64,
        supervisor,
        arg0,
    )
}

/// Requests that a running app Task stops at its next syscall.
pub fn app_stop(task: u64) -> u64 {
    syscall(SYS_APP_STOP, task, 0, 0, 0)
}

/// Removes every file and directory of an installed app (M16 T8).
pub fn app_uninstall(name: &str) -> u64 {
    syscall(
        SYS_APP_UNINSTALL,
        name.as_ptr() as u64,
        name.len() as u64,
        0,
        0,
    )
}

/// Collects the next file grant the picker queued for this app (`ERR_AGAIN` if none).
pub fn file_pick_collect() -> u64 {
    syscall(SYS_FILE_PICK, 0, 0, 0, 0)
}

/// Picker-only: grants `path` to `target` (mode 1 read, 2 read+write).
pub fn file_pick_grant(target: u64, path: &str, mode: u64, ttl_ms: u64) -> u64 {
    syscall(
        SYS_FILE_PICK,
        target,
        path.as_ptr() as u64,
        path.len() as u64,
        (mode & 0xff) | (ttl_ms << 8),
    )
}

/// Picker-only: revokes a raw file handle in `target`.
pub fn file_revoke(target: u64, handle: u64) -> u64 {
    syscall(SYS_FILE_REVOKE, target, handle, 0, 0)
}

/// Reads from a picked-file handle at `offset`.
pub fn file_read(handle: u64, offset: u64, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_FILE_READ,
        handle,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        offset,
    )
}

/// Writes to a picked-file handle at `offset`.
pub fn file_write(handle: u64, offset: u64, data: &[u8]) -> u64 {
    syscall(
        SYS_FILE_WRITE,
        handle,
        data.as_ptr() as u64,
        data.len() as u64,
        offset,
    )
}

pub fn yield_now() {
    syscall(SYS_YIELD, 0, 0, 0, 0);
}

/// Exits the Task with `code` (the kernel records it in the Task event).
pub fn exit_now(code: i32) -> ! {
    syscall(SYS_EXIT, code as u64, 0, 0, 0);
    loop {
        yield_now();
    }
}

/// Creates a Gate handle with all rights.
pub fn gate_create() -> u64 {
    syscall(SYS_GATE_CREATE, 0, 0, 0, 0)
}

/// Receives one message on `gate` into `buf`; returns the byte count or an error.
pub fn recv(gate: u64, buf: &mut [u8]) -> u64 {
    syscall(SYS_RECV, gate, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}

/// Receives one message on `gate` and stores the moved capability handle in
/// `handle` (0 when the message carried none); returns the byte count or an error.
pub fn recv_handle(gate: u64, buf: &mut [u8], handle: &mut u64) -> u64 {
    syscall(
        SYS_RECV,
        gate,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        (handle as *mut u64) as u64,
    )
}

/// Sends `data` on `gate`; returns the byte count or an error.
pub fn send(gate: u64, data: &[u8]) -> u64 {
    syscall(
        SYS_SEND,
        gate,
        data.as_ptr() as u64,
        data.len() as u64,
        0,
    )
}

/// Sends `data` on `gate` and moves `handle` with the message.
pub fn send_handle(gate: u64, data: &[u8], handle: u64) -> u64 {
    syscall(
        SYS_SEND,
        gate,
        data.as_ptr() as u64,
        data.len() as u64,
        handle,
    )
}

/// Creates a shared memory object of `pages` zeroed pages (at most 10240).
pub fn mem_create(pages: u64) -> u64 {
    syscall(SYS_MEM_CREATE, pages, 0, 0, 0)
}

/// Maps a shared memory handle at `va` (page aligned); 0 on success.
pub fn mem_map(handle: u64, va: u64) -> u64 {
    syscall(SYS_MEM_MAP, handle, va, 0, 0)
}

/// Geometry of the mapped framebuffer. `format` 1 is RGBX, 2 is BGRX.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DisplayInfo {
    pub width: u32,
    pub height: u32,
    /// Pixels per scan line.
    pub stride: u32,
    pub format: u32,
}

/// Gives the child Task `task` a copy of this Task's display handle.
pub fn display_grant(task: u64) -> u64 {
    syscall(67, task, 0, 0, 0)
}

/// Maps the framebuffer at `va` and fills in `info`; 0 on success.
pub fn display_map(va: u64, info: &mut DisplayInfo) -> u64 {
    syscall(68, va, (info as *mut DisplayInfo) as u64, 0, 0)
}

/// Seconds since 1970 on the machine's wall clock, if it has one.
pub fn clock() -> Option<u64> {
    Some(syscall(69, 0, 0, 0, 0)).filter(|&s| s < u64::MAX - 64)
}

/// Asks for one message of a single byte to `gate` after `ns` nanoseconds; 0 on success.
pub fn alarm(gate: u64, ns: u64) -> u64 {
    syscall(70, gate, ns, 0, 0)
}

/// Nanoseconds since the machine started.
pub fn uptime_ns() -> u64 {
    syscall(SYS_TIME, 0, 0, 0, 0)
}

/// How busy the machine is, for the Task that has the screen.
#[derive(Debug, Clone, Copy)]
pub struct Usage {
    /// Nanoseconds of work on all CPUs since the start.
    pub busy_ns: u64,
    pub cpus: u64,
    pub memory: u64,
    pub memory_total: u64,
}

/// Lets the child Task `task` list what runs; only for who has the screen.
pub fn inspect_grant(task: u64) -> u64 {
    syscall(SYS_INSPECT_GRANT, task, 0, 0, 0)
}

/// Lets the child Task `task` open sockets; only for who has the screen.
pub fn net_grant(task: u64) -> u64 {
    syscall(SYS_NET_GRANT, task, 0, 0, 0)
}

/// The size of one record of [`task_list`].
pub const TASK_RECORD: usize = 64;

/// Writes a record for every live Task into `out` and gives how many: id, parent and
/// argument (4 bytes each), 4 unused, memory and processor time (8 each), name (32).
pub fn task_list(out: &mut [u8]) -> u64 {
    let (at, room) = (out.as_mut_ptr() as u64, out.len() as u64);
    syscall(SYS_TASK_LIST, at, room, 0, 0)
}

/// The CPUs that are online, whether or not Weaves run on them; 0 for who may not know.
pub fn online_cpus() -> u64 {
    Some(syscall(72, 4, 0, 0, 0))
        .filter(|&v| v < u64::MAX - 64)
        .unwrap_or(0)
}

/// `None` when this Task may not know.
pub fn usage() -> Option<Usage> {
    let ask = |what| Some(syscall(72, what, 0, 0, 0)).filter(|&v| v < u64::MAX - 64);
    Some(Usage {
        busy_ns: ask(0)?,
        cpus: ask(1)?.max(1),
        memory: ask(2)?,
        memory_total: ask(3)?,
    })
}

/// Rings `rung` with a message of one byte when something comes to `from`, unless something
/// waits in `rung` already.
pub fn bell(from: u64, rung: u64) -> u64 {
    syscall(73, from, rung, 0, 0)
}

/// [`send`], or `ERR_AGAIN` at once when the Gate is full.
pub fn try_send(gate: u64, data: &[u8]) -> u64 {
    syscall(74, gate, data.as_ptr() as u64, data.len() as u64, 0)
}

/// [`try_send`] that moves `handle` with the message. On an error the handle stays.
pub fn try_send_handle(gate: u64, data: &[u8], handle: u64) -> u64 {
    syscall(74, gate, data.as_ptr() as u64, data.len() as u64, handle)
}

/// Lets the child Task `task` send to `gate`.
pub fn invite(task: u64, gate: u64) -> u64 {
    syscall(75, task, gate, 0, 0)
}

/// The Gate the parent invited this Task to; `ERR_NOT_FOUND` until it has.
pub fn host() -> u64 {
    syscall(76, 0, 0, 0, 0)
}

/// A copy of a Gate handle that can only send and be given away, for someone else.
pub fn share(gate: u64) -> u64 {
    syscall(78, gate, 0, 0, 0)
}

/// Spawns a program confined to `folder`, or to no files at all when it is empty. It
/// cannot start programs, look names up, reach the network or stop anyone but itself.
/// `what` is the program's name, a NUL and the folder.
pub fn spawn_confined(what: &str, supervisor: u64, arg0: u64) -> u64 {
    syscall(79, what.as_ptr() as u64, what.len() as u64, supervisor, arg0)
}

/// Takes away the mapping [`mem_map`] made at `va`.
pub fn mem_unmap(va: u64) -> u64 {
    syscall(77, va, 0, 0, 0)
}

/// How many messages wait in `gate`.
pub fn pending(gate: u64) -> u64 {
    match syscall(71, gate, 0, 0, 0) {
        n if n < u64::MAX - 64 => n,
        _ => 0,
    }
}

/// Publishes `gate` in the Registry under `name`; 0 on success.
pub fn reg_register(name: &str, gate: u64) -> u64 {
    syscall(
        SYS_REG_REGISTER,
        name.as_ptr() as u64,
        name.len() as u64,
        gate,
        0,
    )
}

/// Publishes `gate` so that others can send to it but not read from it. The name goes
/// away when this Task ends. 0 on success.
pub fn reg_register_inbox(name: &str, gate: u64) -> u64 {
    syscall(
        SYS_REG_REGISTER,
        name.as_ptr() as u64,
        name.len() as u64,
        gate,
        1,
    )
}

/// Looks up a Registry name; returns a Gate handle or an error.
pub fn reg_lookup(name: &str) -> u64 {
    syscall(
        SYS_REG_LOOKUP,
        name.as_ptr() as u64,
        name.len() as u64,
        0,
        0,
    )
}

/// Copies the name of initrd entry `index` into `buf`; returns its length or an error.
pub fn initrd_list(index: u64, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_INITRD_LIST,
        index,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        0,
    )
}

/// Copies initrd file `name` into `buf`; returns its length or an error.
pub fn initrd_read(name: &str, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_INITRD_READ,
        name.as_ptr() as u64,
        name.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

/// Starts a Task from initrd `name`, supervised through `supervisor` (0 for none).
pub fn spawn(name: &str, supervisor: u64, arg0: u64) -> u64 {
    syscall(
        SYS_SPAWN,
        name.as_ptr() as u64,
        name.len() as u64,
        supervisor,
        arg0,
    )
}

/// Creates a pipe; returns its id or an error. The caller owns both ends.
pub fn pipe_create() -> u64 {
    syscall(SYS_PIPE_CREATE, 0, 0, 0, 0)
}

/// Reads up to `buf.len()` bytes from pipe `id`. Returns an error code,
/// 0 at end of file, or the byte count.
pub fn pipe_read(id: u64, buf: &mut [u8]) -> u64 {
    syscall(SYS_PIPE_READ, id, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}

/// Writes bytes to pipe `id`; returns the byte count or `ERR_AGAIN`/error.
pub fn pipe_write(id: u64, data: &[u8]) -> u64 {
    syscall(
        SYS_PIPE_WRITE,
        id,
        data.as_ptr() as u64,
        data.len() as u64,
        0,
    )
}

/// Closes one end of pipe `id` (`write` selects the write end).
pub fn pipe_close(id: u64, write: bool) -> u64 {
    syscall(SYS_PIPE_CLOSE, id, u64::from(write), 0, 0)
}

/// Parameters for `SYS_SPAWN_CMD`, copied by the kernel from user memory.
#[repr(C)]
pub struct SpawnParams {
    pub name_ptr: u64,
    pub name_len: u64,
    pub supervisor: u64,
    pub cmd_ptr: u64,
    pub cmd_len: u64,
    pub stdin: u64,
    pub stdout: u64,
}

/// Starts an initrd ELF as a supervised Task with a command line and pipe ends.
/// The child receives `stdin` and `stdout` as its first two arguments.
pub fn spawn_cmd(name: &str, supervisor: u64, cmd: &[u8], stdin: u64, stdout: u64) -> u64 {
    let p = SpawnParams {
        name_ptr: name.as_ptr() as u64,
        name_len: name.len() as u64,
        supervisor,
        cmd_ptr: cmd.as_ptr() as u64,
        cmd_len: cmd.len() as u64,
        stdin,
        stdout,
    };
    syscall(SYS_SPAWN_CMD, &p as *const SpawnParams as u64, 0, 0, 0)
}

/// Copies this Task's command line (NUL-separated argv) into `buf`.
pub fn cmdline(buf: &mut [u8]) -> u64 {
    syscall(SYS_CMDLINE, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0)
}

/// Reads typed console bytes; returns `ERR_AGAIN` when nothing is ready.
pub fn tty_read(buf: &mut [u8]) -> u64 {
    syscall(SYS_TTY_READ, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0)
}

/// Bytes in one `SYS_DEV_LIST` record (M7).
pub const DEV_RECORD_BYTES: usize = 64;

/// One PCI function from the kernel's device table.
#[derive(Clone, Copy, Debug, Default)]
pub struct DevInfo {
    pub vendor: u16,
    pub device: u16,
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
    pub class: u8,
    pub subclass: u8,
    pub prog_if: u8,
    pub nbars: u8,
    pub owned: bool,
    pub segment: u16,
    pub bar_sizes: [u64; 6],
}

impl DevInfo {
    pub fn from_record(rec: &[u8; DEV_RECORD_BYTES]) -> Self {
        let u16_at = |off: usize| u16::from_le_bytes([rec[off], rec[off + 1]]);
        let u64_at = |off: usize| {
            let mut b = [0u8; 8];
            b.copy_from_slice(&rec[off..off + 8]);
            u64::from_le_bytes(b)
        };
        let mut bar_sizes = [0u64; 6];
        for (i, slot) in bar_sizes.iter_mut().enumerate() {
            *slot = u64_at(16 + i * 8);
        }
        Self {
            vendor: u16_at(0),
            device: u16_at(2),
            bus: rec[4],
            dev: rec[5],
            func: rec[6],
            class: rec[7],
            subclass: rec[8],
            prog_if: rec[9],
            nbars: rec[10],
            owned: rec[11] != 0,
            segment: u16_at(12),
            bar_sizes,
        }
    }
}

/// Lists PCI function `index` into `info`; returns 0 on success or an error.
pub fn dev_list(index: u64, info: &mut DevInfo) -> u64 {
    let mut rec = [0u8; DEV_RECORD_BYTES];
    let rc = syscall(
        SYS_DEV_LIST,
        index,
        rec.as_mut_ptr() as u64,
        rec.len() as u64,
        0,
    );
    if rc == DEV_RECORD_BYTES as u64 {
        *info = DevInfo::from_record(&rec);
        0
    } else {
        rc
    }
}

/// Opens PCI function `index` after checking vendor and device ids.
pub fn dev_open(index: u64, vendor: u16, device: u16) -> u64 {
    syscall(
        SYS_DEV_OPEN,
        index,
        u64::from(vendor),
        u64::from(device),
        0,
    )
}

/// Maps BAR `bar` of an opened device; returns the user virtual address.
pub fn dev_mmio(handle: u64, bar: u64) -> u64 {
    syscall(SYS_DEV_MMIO, handle, bar, 0, 0)
}

/// Binds the device interrupt to `gate`. Returns 0 or an error.
pub fn dev_irq(handle: u64, gate: u64) -> u64 {
    syscall(SYS_DEV_IRQ, handle, gate, 0, 0)
}

/// Allocates `pages` contiguous zeroed DMA pages mapped into this Task.
/// Returns the user address and stores the physical address in `phys`.
pub fn dma_alloc(pages: u64, phys: &mut u64) -> u64 {
    syscall(SYS_DMA_ALLOC, pages, phys as *mut u64 as u64, 0, 0)
}

/// Reads a dword-aligned snapshot of the opened device's PCI config space.
pub fn dev_config(handle: u64, offset: u64, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_DEV_CONFIG,
        handle,
        offset,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

/// Closes a handle.
pub fn close(handle: u64) -> u64 {
    syscall(SYS_CLOSE, handle, 0, 0, 0)
}

/// Registers this Task's NIC MAC with the kernel stack and starts DHCPv4.
pub fn net_open(mac: &[u8; 6]) -> u64 {
    syscall(SYS_NET_OPEN, mac.as_ptr() as u64, mac.len() as u64, 0, 0)
}

/// Resets an opened PCI function as if the power had been taken from it, and puts back
/// where it answers. `gate` is one the caller alone reads: the wait is slept on it.
/// `false` when the function cannot be reset.
pub fn dev_reset(handle: u64, gate: u64) -> bool {
    if syscall(SYS_DEV_RESET, handle, 0, 0, 0) != 0 {
        return false;
    }
    let until = uptime_ns() + 110_000_000;
    while uptime_ns() < until {
        if alarm(gate, until.saturating_sub(uptime_ns()).max(1)) == 0 {
            let mut message = [0u8; 16];
            let _ = recv(gate, &mut message);
        } else {
            yield_now();
        }
    }
    syscall(SYS_DEV_RESET, handle, 1, 0, 0) == 0
}

/// The Wi-Fi driver's word on the card it holds `handle` to.
pub fn radio_tell(handle: u64, state: u32, hw_rev: u32, rf_id: u32) -> u64 {
    let numbers = u64::from(hw_rev) | u64::from(rf_id) << 32;
    syscall(SYS_RADIO, handle, u64::from(state), numbers, 0)
}

/// What the Wi-Fi driver has said: its state (0 when there is no card), the card's
/// revision and the radio's.
pub fn radio() -> (u32, u32, u32) {
    let part = |which: u64| syscall(SYS_RADIO, 0, which, 0, 0) as u32;
    (part(0), part(1), part(2))
}

/// Reads the kernel network configuration: IPv4, mask, router and DNS.
pub fn net_info(buf: &mut [u8; 16]) -> u64 {
    syscall(SYS_NET_INFO, buf.as_mut_ptr() as u64, 0, 0, 0)
}

/// Hands one received Ethernet frame to the kernel stack; an empty slice ticks timers.
pub fn net_rx(frame: &[u8]) -> u64 {
    syscall(SYS_NET_RX, frame.as_ptr() as u64, frame.len() as u64, 0, 0)
}

/// Copies the next outgoing Ethernet frame into `buf`; returns its length or `ERR_AGAIN`.
pub fn net_tx(buf: &mut [u8]) -> u64 {
    syscall(SYS_NET_TX, buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0)
}

/// Opens a socket: 0 = UDP, 1 = TCP. Returns a Task-local descriptor or an error.
pub fn sock_open(kind: u64) -> u64 {
    syscall(SYS_SOCK_OPEN, kind, 0, 0, 0)
}

/// Binds a socket to a local port (0 picks an ephemeral port).
pub fn sock_bind(fd: u64, port: u16) -> u64 {
    syscall(SYS_SOCK_BIND, fd, u64::from(port), 0, 0)
}

/// Connects a socket to an IPv4 address (`a.b.c.d` packed with `a` in the top byte) and port.
pub fn sock_connect(fd: u64, ip: u32, port: u16) -> u64 {
    syscall(SYS_SOCK_CONNECT, fd, u64::from(ip), u64::from(port), 0)
}

/// Sends bytes on a socket; returns the count accepted or an error.
pub fn sock_send(fd: u64, data: &[u8]) -> u64 {
    syscall(
        SYS_SOCK_SEND,
        fd,
        data.as_ptr() as u64,
        data.len() as u64,
        0,
    )
}

/// Receives bytes from a socket; `ERR_AGAIN` means no data yet.
pub fn sock_recv(fd: u64, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_SOCK_RECV,
        fd,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        0,
    )
}

/// Closes a socket.
pub fn sock_close(fd: u64) -> u64 {
    syscall(SYS_SOCK_CLOSE, fd, 0, 0, 0)
}

/// Polls socket readiness bits (1 readable, 2 writable, 4 hangup, 8 error).
pub fn sock_poll(fd: u64) -> u64 {
    syscall(SYS_SOCK_POLL, fd, 0, 0, 0)
}

struct SysGrow;

impl Grow for SysGrow {
    fn grow(&mut self, pages: usize) -> Option<u64> {
        let rc = syscall(SYS_HEAP_GROW, pages as u64, 0, 0, 0);
        if rc == ERR_NOMEM || rc >= u64::MAX - 64 {
            None
        } else {
            Some(rc)
        }
    }
}

struct LockedAlloc {
    lock: AtomicBool,
    heap: UnsafeCell<Heap<SysGrow>>,
}

// SAFETY: every access to `heap` goes through `lock`, which makes the calls
// mutually exclusive. A Task's heap is private to its address space.
unsafe impl Sync for LockedAlloc {}

impl LockedAlloc {
    const fn new() -> Self {
        Self {
            lock: AtomicBool::new(false),
            heap: UnsafeCell::new(Heap::new(SysGrow)),
        }
    }

    fn lock(&self) {
        while self.lock.swap(true, Ordering::Acquire) {
            core::hint::spin_loop();
        }
    }

    fn unlock(&self) {
        self.lock.store(false, Ordering::Release);
    }
}

// SAFETY: the spin lock makes every call to the heap exclusive, and the heap
// only hands out non-overlapping live blocks inside pages the kernel mapped.
unsafe impl GlobalAlloc for LockedAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.lock();
        // SAFETY: the lock is held, so this is the only access to the heap, and
        // the layout is valid for GlobalAlloc.
        let p = unsafe {
            let heap = &mut *self.heap.get();
            match layout.align() > zelqa_alloc::ALIGN {
                true => heap.alloc_wide(layout.size(), layout.align()),
                false => heap.alloc(layout.size(), layout.align()),
            }
        };
        self.unlock();
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.lock();
        // SAFETY: the lock is held, and the caller passes a pointer from this
        // allocator with the layout it was got with, per GlobalAlloc.
        unsafe {
            let heap = &mut *self.heap.get();
            match layout.align() > zelqa_alloc::ALIGN {
                true => heap.dealloc_wide(ptr),
                false => heap.dealloc(ptr),
            }
        };
        self.unlock();
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if layout.align() > zelqa_alloc::ALIGN {
            // SAFETY: the new layout has the old alignment and a size the caller
            // vouches for; the old block is freed only when the new one is there.
            unsafe {
                let new = self.alloc(Layout::from_size_align_unchecked(new_size, layout.align()));
                if !new.is_null() {
                    core::ptr::copy_nonoverlapping(ptr, new, layout.size().min(new_size));
                    self.dealloc(ptr, layout);
                }
                return new;
            }
        }
        self.lock();
        // SAFETY: the lock is held, and the caller passes a live pointer from
        // this allocator.
        let p = unsafe { (&mut *self.heap.get()).realloc(ptr, new_size, layout.align()) };
        self.unlock();
        p
    }
}

#[global_allocator]
static ALLOCATOR: LockedAlloc = LockedAlloc::new();

struct PanicOut;

impl core::fmt::Write for PanicOut {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        say(s);
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write as _;
    let _ = write!(PanicOut, "panic: {}\n", info.message());
    if let Some(loc) = info.location() {
        let _ = write!(PanicOut, "panic at {}:{}:{}\n", loc.file(), loc.line(), loc.column());
    }
    exit_now(101)
}

/// Called by `_start` with the program's return value.
#[unsafe(no_mangle)]
pub extern "C" fn zelqa_rt_exit(code: i32) -> ! {
    exit_now(code)
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "mov rdi, r12",
    "mov rsi, r13",
    "mov rdx, r14",
    "and rsp, -16",
    "call zelqa_main",
    "mov edi, eax",
    "call zelqa_rt_exit",
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "mov x0, x19",
    "mov x1, x20",
    "mov x2, x21",
    "bl zelqa_main",
    "bl zelqa_rt_exit",
);
