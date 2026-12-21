// SPDX-License-Identifier: Apache-2.0
//! M19 T5 QEMU test: run the WASI preview1 demo module from the initrd through
//! `zelqa-wasm` with a host backed by ZELQA syscalls.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_rt::{
    SYS_RANDOM, SYS_TIME, exit_now, initrd_read, say, syscall, write,
};
use zelqa_wasm::{
    Error, Instance, Module, Trap, Wasi, WasiIo, wasi_host_funcs,
};

const ERRNO_FAULT: u32 = 21;
const ERRNO_BADF: u32 = 8;
const ERRNO_IO: u32 = 29;

fn fail() -> ! {
    say("wasm-bad\n");
    exit_now(1)
}

struct GuestIo {
    out: [u8; 128],
    out_len: usize,
    clock_calls: u32,
    random_calls: u32,
    clock_ok: bool,
    random_ok: bool,
    last_time: u64,
}

impl GuestIo {
    fn new() -> Self {
        GuestIo {
            out: [0u8; 128],
            out_len: 0,
            clock_calls: 0,
            random_calls: 0,
            clock_ok: false,
            random_ok: false,
            last_time: 0,
        }
    }
}

impl WasiIo for GuestIo {
    fn write(&mut self, fd: u32, data: &[u8]) -> Result<usize, u32> {
        if fd != 1 && fd != 2 {
            return Err(ERRNO_BADF);
        }
        if self.out_len + data.len() > self.out.len() {
            return Err(ERRNO_FAULT);
        }
        let start = self.out_len;
        self.out[start..start + data.len()].copy_from_slice(data);
        self.out_len += data.len();
        Ok(data.len())
    }

    fn read(&mut self, fd: u32, _buf: &mut [u8]) -> Result<usize, u32> {
        if fd == 0 {
            Ok(0)
        } else {
            Err(ERRNO_BADF)
        }
    }

    fn clock_ns(&mut self) -> u64 {
        let now = syscall(SYS_TIME, 0, 0, 0, 0);
        self.clock_calls = self.clock_calls.saturating_add(1);
        self.last_time = now;
        if now != 0 && now < u64::MAX - 64 {
            self.clock_ok = true;
        }
        now
    }

    fn random(&mut self, buf: &mut [u8]) -> Result<(), u32> {
        let rc = syscall(
            SYS_RANDOM,
            buf.as_mut_ptr() as u64,
            buf.len() as u64,
            0,
            0,
        );
        if rc != buf.len() as u64 {
            return Err(ERRNO_IO);
        }
        if buf.iter().any(|&b| b != 0) {
            self.random_calls = self.random_calls.saturating_add(1);
            self.random_ok = true;
        }
        Ok(())
    }
}

fn run_module() -> Result<(), ()> {
    let mut buf: Vec<u8> = vec![0u8; 8192];
    let name = "wasm/wasi-demo.wasm";
    let len = initrd_read(name, &mut buf);
    if len == 0 || len as usize > buf.len() {
        return Err(());
    }
    buf.truncate(len as usize);
    let module = Module::parse(&buf).map_err(|_| ())?;
    let mut host = Wasi::new(
        GuestIo::new(),
        vec![String::from("wasi-demo"), String::from("--check")],
    );
    let funcs = wasi_host_funcs();
    let mut inst = Instance::instantiate(module, &funcs, &mut host).map_err(|_| ())?;
    match inst.invoke_export("_start", &[], &mut host) {
        Err(Error::Trap(Trap::Exit(0))) => {}
        _ => return Err(()),
    }
    if host.exit_code != Some(0)
        || !host.io.clock_ok
        || host.io.clock_calls == 0
        || !host.io.random_ok
        || host.io.random_calls == 0
    {
        return Err(());
    }
    if host.io.out_len != 16 || &host.io.out[..16] != b"hello from wasm\n" {
        return Err(());
    }
    let mem = inst.memory();
    if mem.len() < 272 {
        return Err(());
    }
    let arg0 = u32::from_le_bytes([mem[16], mem[17], mem[18], mem[19]]);
    let arg1 = u32::from_le_bytes([mem[20], mem[21], mem[22], mem[23]]);
    if arg0 != 64 || arg1 != 74 || &mem[64..82] != b"wasi-demo\0--check\0" {
        return Err(());
    }
    if u64::from_le_bytes([
        mem[8], mem[9], mem[10], mem[11], mem[12], mem[13], mem[14], mem[15],
    ]) != host.io.last_time
    {
        return Err(());
    }
    if !mem[256..272].iter().any(|&b| b != 0) {
        return Err(());
    }
    let n = host.io.out_len;
    let prefix = b"wasm-output: ";
    let mut line = [0u8; 64];
    let total = prefix.len() + n;
    if total > line.len() {
        return Err(());
    }
    line[..prefix.len()].copy_from_slice(prefix);
    line[prefix.len()..total].copy_from_slice(&host.io.out[..n]);
    if write(&line[..total]) != total as u64 {
        return Err(());
    }
    say("wasm-clock: ok\n");
    say("wasm-random: ok\n");
    say("wasm-args: ok\n");
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    match run_module() {
        Ok(()) => {
            say("wasm-ok\n");
            0
        }
        Err(()) => fail(),
    }
}
