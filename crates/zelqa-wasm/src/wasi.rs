// SPDX-License-Identifier: Apache-2.0
//! WASI preview1 host ("wasi_snapshot_preview1").

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::error::Trap;
use crate::runtime::{Host, HostFunc};
use crate::types::Value;

pub const ERRNO_SUCCESS: u32 = 0;
pub const ERRNO_BADF: u32 = 8;
pub const ERRNO_FAULT: u32 = 21;
pub const ERRNO_INVAL: u32 = 28;
pub const ERRNO_SPIPE: u32 = 29;
pub const ERRNO_NOTSUP: u32 = 58;

/// Platform I/O behind the WASI calls.
pub trait WasiIo {
    fn write(&mut self, fd: u32, data: &[u8]) -> Result<usize, u32>;
    fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<usize, u32>;
    /// Monotonic clock in nanoseconds.
    fn clock_ns(&mut self) -> u64;
    fn random(&mut self, buf: &mut [u8]) -> Result<(), u32>;
}

/// In-memory I/O for host tests.
#[derive(Clone, Debug, Default)]
pub struct CaptureIo {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdin: Vec<u8>,
    pub stdin_pos: usize,
    pub ticks: u64,
    pub random_seed: u64,
}

impl WasiIo for CaptureIo {
    fn write(&mut self, fd: u32, data: &[u8]) -> Result<usize, u32> {
        match fd {
            1 => {
                self.stdout.extend_from_slice(data);
                Ok(data.len())
            }
            2 => {
                self.stderr.extend_from_slice(data);
                Ok(data.len())
            }
            _ => Err(ERRNO_BADF),
        }
    }

    fn read(&mut self, fd: u32, buf: &mut [u8]) -> Result<usize, u32> {
        if fd != 0 {
            return Err(ERRNO_BADF);
        }
        let avail = self.stdin.len().saturating_sub(self.stdin_pos);
        let n = avail.min(buf.len());
        buf[..n].copy_from_slice(&self.stdin[self.stdin_pos..self.stdin_pos + n]);
        self.stdin_pos += n;
        Ok(n)
    }

    fn clock_ns(&mut self) -> u64 {
        self.ticks
    }

    fn random(&mut self, buf: &mut [u8]) -> Result<(), u32> {
        let mut s = self.random_seed;
        for b in buf.iter_mut() {
            s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            *b = (s >> 33) as u8;
        }
        self.random_seed = s;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasiFunc {
    ArgsGet = 0,
    ArgsSizesGet = 1,
    EnvironGet = 2,
    EnvironSizesGet = 3,
    ClockResGet = 4,
    ClockTimeGet = 5,
    FdClose = 6,
    FdFdstatGet = 7,
    FdFdstatSetFlags = 8,
    FdPrestatGet = 9,
    FdPrestatDirName = 10,
    FdRead = 11,
    FdSeek = 12,
    FdSync = 13,
    FdWrite = 14,
    PathOpen = 15,
    ProcExit = 16,
    RandomGet = 17,
    SchedYield = 18,
}

pub const WASI_IMPORTS: &[(&str, WasiFunc)] = &[
    ("args_get", WasiFunc::ArgsGet),
    ("args_sizes_get", WasiFunc::ArgsSizesGet),
    ("environ_get", WasiFunc::EnvironGet),
    ("environ_sizes_get", WasiFunc::EnvironSizesGet),
    ("clock_res_get", WasiFunc::ClockResGet),
    ("clock_time_get", WasiFunc::ClockTimeGet),
    ("fd_close", WasiFunc::FdClose),
    ("fd_fdstat_get", WasiFunc::FdFdstatGet),
    ("fd_fdstat_set_flags", WasiFunc::FdFdstatSetFlags),
    ("fd_prestat_get", WasiFunc::FdPrestatGet),
    ("fd_prestat_dir_name", WasiFunc::FdPrestatDirName),
    ("fd_read", WasiFunc::FdRead),
    ("fd_seek", WasiFunc::FdSeek),
    ("fd_sync", WasiFunc::FdSync),
    ("fd_write", WasiFunc::FdWrite),
    ("path_open", WasiFunc::PathOpen),
    ("proc_exit", WasiFunc::ProcExit),
    ("random_get", WasiFunc::RandomGet),
    ("sched_yield", WasiFunc::SchedYield),
];

/// Host function table for the WASI preview1 imports.
pub fn host_funcs() -> Vec<HostFunc> {
    WASI_IMPORTS
        .iter()
        .map(|(name, f)| HostFunc {
            module: "wasi_snapshot_preview1",
            name,
            index: *f as usize,
        })
        .collect()
}

/// A WASI preview1 host instance.
pub struct Wasi<I: WasiIo> {
    pub io: I,
    pub args: Vec<String>,
    pub env: Vec<String>,
    pub preopens: Vec<String>,
    pub exit_code: Option<u32>,
}

impl<I: WasiIo> core::fmt::Debug for Wasi<I> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Wasi")
            .field("args", &self.args)
            .field("exit_code", &self.exit_code)
            .finish()
    }
}

impl<I: WasiIo> Wasi<I> {
    pub fn new(io: I, args: Vec<String>) -> Self {
        Wasi {
            io,
            args,
            env: Vec::new(),
            preopens: Vec::new(),
            exit_code: None,
        }
    }

    fn function(index: usize) -> Option<WasiFunc> {
        WASI_IMPORTS
            .iter()
            .find(|(_, f)| *f as usize == index)
            .map(|(_, f)| *f)
    }
}

fn range(memory: &[u8], ptr: u32, len: u32) -> Result<core::ops::Range<usize>, u32> {
    let start = ptr as usize;
    let end = start.checked_add(len as usize).ok_or(ERRNO_FAULT)?;
    if end > memory.len() {
        return Err(ERRNO_FAULT);
    }
    Ok(start..end)
}

fn put_u32(memory: &mut [u8], ptr: u32, value: u32) -> Result<(), u32> {
    let r = range(memory, ptr, 4)?;
    memory[r].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn put_u64(memory: &mut [u8], ptr: u32, value: u64) -> Result<(), u32> {
    let r = range(memory, ptr, 8)?;
    memory[r].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn get_u32(memory: &[u8], ptr: u32) -> Result<u32, u32> {
    let r = range(memory, ptr, 4)?;
    Ok(u32::from_le_bytes([
        memory[r.start],
        memory[r.start + 1],
        memory[r.start + 2],
        memory[r.start + 3],
    ]))
}

fn arg_u32(args: &[Value], i: usize) -> Result<u32, Trap> {
    match args.get(i) {
        Some(Value::I32(v)) => Ok(*v),
        _ => Err(Trap::Unreachable),
    }
}

impl<I: WasiIo> Host for Wasi<I> {
    fn call(&mut self, func: usize, args: &[Value], memory: &mut [u8]) -> Result<Vec<Value>, Trap> {
        let Some(f) = Self::function(func) else {
            return Err(Trap::Unreachable);
        };
        if f == WasiFunc::ProcExit {
            let code = arg_u32(args, 0)?;
            self.exit_code = Some(code);
            return Err(Trap::Exit(code));
        }
        let errno = match f {
            WasiFunc::ArgsSizesGet => {
                let argc_ptr = arg_u32(args, 0)?;
                let size_ptr = arg_u32(args, 1)?;
                let size: usize = self.args.iter().map(|a| a.len() + 1).sum();
                put_u32(memory, argc_ptr, self.args.len() as u32)
                    .and_then(|_| put_u32(memory, size_ptr, size as u32))
                    .err()
                    .unwrap_or(ERRNO_SUCCESS)
            }
            WasiFunc::ArgsGet => {
                let argv_ptr = arg_u32(args, 0)?;
                let buf_ptr = arg_u32(args, 1)?;
                let mut err = ERRNO_SUCCESS;
                let mut base = buf_ptr;
                for (i, a) in self.args.iter().enumerate() {
                    if put_u32(memory, argv_ptr.wrapping_add((i as u32) * 4), base).is_err() {
                        err = ERRNO_FAULT;
                        break;
                    }
                    let bytes = a.as_bytes();
                    match range(memory, base, (bytes.len() + 1) as u32) {
                        Ok(r) => {
                            memory[r.start..r.start + bytes.len()].copy_from_slice(bytes);
                            memory[r.start + bytes.len()] = 0;
                        }
                        Err(e) => {
                            err = e;
                            break;
                        }
                    }
                    base = base.wrapping_add((bytes.len() + 1) as u32);
                }
                err
            }
            WasiFunc::EnvironSizesGet => {
                let count_ptr = arg_u32(args, 0)?;
                let size_ptr = arg_u32(args, 1)?;
                let size: usize = self.env.iter().map(|e| e.len() + 1).sum();
                put_u32(memory, count_ptr, self.env.len() as u32)
                    .and_then(|_| put_u32(memory, size_ptr, size as u32))
                    .err()
                    .unwrap_or(ERRNO_SUCCESS)
            }
            WasiFunc::EnvironGet => {
                let env_ptr = arg_u32(args, 0)?;
                let buf_ptr = arg_u32(args, 1)?;
                let mut err = ERRNO_SUCCESS;
                let mut base = buf_ptr;
                for (i, e) in self.env.iter().enumerate() {
                    if put_u32(memory, env_ptr.wrapping_add((i as u32) * 4), base).is_err() {
                        err = ERRNO_FAULT;
                        break;
                    }
                    let bytes = e.as_bytes();
                    match range(memory, base, (bytes.len() + 1) as u32) {
                        Ok(r) => {
                            memory[r.start..r.start + bytes.len()].copy_from_slice(bytes);
                            memory[r.start + bytes.len()] = 0;
                        }
                        Err(e) => {
                            err = e;
                            break;
                        }
                    }
                    base = base.wrapping_add((bytes.len() + 1) as u32);
                }
                err
            }
            WasiFunc::ClockResGet => {
                let _id = arg_u32(args, 0)?;
                let ptr = arg_u32(args, 1)?;
                put_u64(memory, ptr, 1).err().unwrap_or(ERRNO_SUCCESS)
            }
            WasiFunc::ClockTimeGet => {
                let _id = arg_u32(args, 0)?;
                let _precision = match args.get(1) {
                    Some(Value::I64(v)) => *v,
                    _ => return Err(Trap::Unreachable),
                };
                let ptr = arg_u32(args, 2)?;
                let now = self.io.clock_ns();
                put_u64(memory, ptr, now).err().unwrap_or(ERRNO_SUCCESS)
            }
            WasiFunc::RandomGet => {
                let ptr = arg_u32(args, 0)?;
                let len = arg_u32(args, 1)?;
                match range(memory, ptr, len) {
                    Ok(r) => match self.io.random(&mut memory[r.clone()]) {
                        Ok(()) => ERRNO_SUCCESS,
                        Err(e) => e,
                    },
                    Err(e) => e,
                }
            }
            WasiFunc::FdWrite => {
                let fd = arg_u32(args, 0)?;
                let iovs = arg_u32(args, 1)?;
                let count = arg_u32(args, 2)?;
                let nwritten_ptr = arg_u32(args, 3)?;
                let mut total: u32 = 0;
                let mut err = ERRNO_SUCCESS;
                for i in 0..count {
                    let entry = iovs.wrapping_add(i.wrapping_mul(8));
                    let buf_ptr = match get_u32(memory, entry) {
                        Ok(v) => v,
                        Err(e) => {
                            err = e;
                            break;
                        }
                    };
                    let buf_len = match get_u32(memory, entry.wrapping_add(4)) {
                        Ok(v) => v,
                        Err(e) => {
                            err = e;
                            break;
                        }
                    };
                    let r = match range(memory, buf_ptr, buf_len) {
                        Ok(r) => r,
                        Err(e) => {
                            err = e;
                            break;
                        }
                    };
                    match self.io.write(fd, &memory[r]) {
                        Ok(n) => total = total.wrapping_add(n as u32),
                        Err(e) => {
                            err = e;
                            break;
                        }
                    }
                }
                if err == ERRNO_SUCCESS && put_u32(memory, nwritten_ptr, total).is_err() {
                    err = ERRNO_FAULT;
                }
                err
            }
            WasiFunc::FdRead => {
                let fd = arg_u32(args, 0)?;
                let iovs = arg_u32(args, 1)?;
                let count = arg_u32(args, 2)?;
                let nread_ptr = arg_u32(args, 3)?;
                let mut total: u32 = 0;
                let mut err = ERRNO_SUCCESS;
                for i in 0..count {
                    let entry = iovs.wrapping_add(i.wrapping_mul(8));
                    let buf_ptr = match get_u32(memory, entry) {
                        Ok(v) => v,
                        Err(e) => {
                            err = e;
                            break;
                        }
                    };
                    let buf_len = match get_u32(memory, entry.wrapping_add(4)) {
                        Ok(v) => v,
                        Err(e) => {
                            err = e;
                            break;
                        }
                    };
                    let r = match range(memory, buf_ptr, buf_len) {
                        Ok(r) => r,
                        Err(e) => {
                            err = e;
                            break;
                        }
                    };
                    match self.io.read(fd, &mut memory[r.clone()]) {
                        Ok(n) => {
                            total = total.wrapping_add(n as u32);
                            if n < buf_len as usize {
                                break;
                            }
                        }
                        Err(e) => {
                            err = e;
                            break;
                        }
                    }
                }
                if err == ERRNO_SUCCESS && put_u32(memory, nread_ptr, total).is_err() {
                    err = ERRNO_FAULT;
                }
                err
            }
            WasiFunc::FdClose => {
                let fd = arg_u32(args, 0)?;
                if fd <= 2 { ERRNO_SUCCESS } else { ERRNO_BADF }
            }
            WasiFunc::FdSync => {
                let fd = arg_u32(args, 0)?;
                if fd <= 2 { ERRNO_SUCCESS } else { ERRNO_BADF }
            }
            WasiFunc::FdFdstatGet => {
                let fd = arg_u32(args, 0)?;
                let ptr = arg_u32(args, 1)?;
                if fd > 2 {
                    ERRNO_BADF
                } else {
                    match range(memory, ptr, 24) {
                        Ok(r) => {
                            memory[r.clone()].fill(0);
                            memory[r.start] = 2; // character device
                            ERRNO_SUCCESS
                        }
                        Err(e) => e,
                    }
                }
            }
            WasiFunc::FdFdstatSetFlags => {
                let fd = arg_u32(args, 0)?;
                if fd <= 2 { ERRNO_SUCCESS } else { ERRNO_BADF }
            }
            WasiFunc::FdSeek => {
                let fd = arg_u32(args, 0)?;
                let ptr = arg_u32(args, 3)?;
                if fd <= 2 {
                    ERRNO_SPIPE
                } else {
                    let _ = put_u32(memory, ptr, 0);
                    ERRNO_BADF
                }
            }
            WasiFunc::FdPrestatGet => {
                let fd = arg_u32(args, 0)?;
                let ptr = arg_u32(args, 1)?;
                let idx = fd.wrapping_sub(3) as usize;
                if fd < 3 || idx >= self.preopens.len() {
                    ERRNO_BADF
                } else {
                    match range(memory, ptr, 8) {
                        Ok(r) => {
                            memory[r.clone()].fill(0);
                            let len = self.preopens[idx].len() as u32;
                            memory[r.start + 4..r.start + 8].copy_from_slice(&len.to_le_bytes());
                            ERRNO_SUCCESS
                        }
                        Err(e) => e,
                    }
                }
            }
            WasiFunc::FdPrestatDirName => {
                let fd = arg_u32(args, 0)?;
                let ptr = arg_u32(args, 1)?;
                let len = arg_u32(args, 2)?;
                let idx = fd.wrapping_sub(3) as usize;
                if fd < 3 || idx >= self.preopens.len() {
                    ERRNO_BADF
                } else {
                    let name = self.preopens[idx].as_bytes();
                    let n = (len as usize).min(name.len());
                    match range(memory, ptr, n as u32) {
                        Ok(r) => {
                            memory[r].copy_from_slice(&name[..n]);
                            ERRNO_SUCCESS
                        }
                        Err(e) => e,
                    }
                }
            }
            WasiFunc::PathOpen => {
                let _ = arg_u32(args, 0);
                ERRNO_NOTSUP
            }
            WasiFunc::SchedYield => ERRNO_SUCCESS,
            WasiFunc::ProcExit => ERRNO_SUCCESS,
        };
        Ok(vec![Value::I32(errno)])
    }
}

/// Convenience for callers that only need a WASI error name.
pub fn errno_name(errno: u32) -> &'static str {
    match errno {
        ERRNO_SUCCESS => "success",
        ERRNO_BADF => "badf",
        ERRNO_FAULT => "fault",
        ERRNO_INVAL => "inval",
        ERRNO_SPIPE => "spipe",
        ERRNO_NOTSUP => "notsup",
        _ => "error",
    }
}

#[allow(dead_code)]
fn _assert_no_std() {
    let _ = String::new();
}
