// SPDX-License-Identifier: Apache-2.0
//! M19 T7 QEMU driver: spawns the three ported C programs with pipes, feeds
//! stdin, checks exit status and compares stdout.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use zelqa_rt::{
    ERR_AGAIN, exit_now, gate_create, pipe_close, pipe_create, pipe_read, pipe_write, recv, say,
    spawn_cmd, yield_now,
};

fn is_err(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

fn write_all(id: u64, data: &[u8]) -> bool {
    let mut off = 0usize;
    while off < data.len() {
        let n = pipe_write(id, &data[off..]);
        if n == ERR_AGAIN || n == 0 {
            yield_now();
            continue;
        }
        if is_err(n) {
            return false;
        }
        off += n as usize;
    }
    true
}

fn build_cmd(argv: &[&str], out: &mut [u8; 128]) -> Option<usize> {
    let mut len = 0usize;
    for (i, arg) in argv.iter().enumerate() {
        if i > 0 {
            if len >= out.len() {
                return None;
            }
            out[len] = 0;
            len += 1;
        }
        let bytes = arg.as_bytes();
        if len + bytes.len() > out.len() {
            return None;
        }
        out[len..len + bytes.len()].copy_from_slice(bytes);
        len += bytes.len();
    }
    Some(len)
}

fn run_case(
    gate: u64,
    label: &'static str,
    program: &str,
    argv: &[&str],
    input: &[u8],
    expected: &[u8],
) -> bool {
    let mut cmd = [0u8; 128];
    let Some(cmd_len) = build_cmd(argv, &mut cmd) else {
        return false;
    };
    let in_id = pipe_create();
    if is_err(in_id) {
        return false;
    }
    let out_id = pipe_create();
    if is_err(out_id) {
        let _ = pipe_close(in_id, false);
        let _ = pipe_close(in_id, true);
        return false;
    }
    let pid = spawn_cmd(program, gate, &cmd[..cmd_len], in_id, out_id);
    if is_err(pid) {
        let _ = pipe_close(in_id, false);
        let _ = pipe_close(in_id, true);
        let _ = pipe_close(out_id, false);
        let _ = pipe_close(out_id, true);
        return false;
    }
    // The child owns the read end of stdin and the write end of stdout now.
    let _ = pipe_close(out_id, true);
    let ok_input = write_all(in_id, input);
    let _ = pipe_close(in_id, false);
    let _ = pipe_close(in_id, true);
    if !ok_input {
        let _ = pipe_close(out_id, false);
        return false;
    }
    let mut ev = [0u8; 32];
    let mut exited = false;
    for _ in 0..100_000u32 {
        let r = recv(gate, &mut ev);
        if r == 32 {
            let task_id = u32::from_le_bytes([ev[0], ev[1], ev[2], ev[3]]) as u64;
            let kind = u32::from_le_bytes([ev[4], ev[5], ev[6], ev[7]]);
            let status = u32::from_le_bytes([ev[12], ev[13], ev[14], ev[15]]) as i32;
            if task_id == pid {
                exited = kind == 1 && status == 0;
                break;
            }
            continue;
        }
        if r == ERR_AGAIN {
            yield_now();
            continue;
        }
        break;
    }
    let mut got: Vec<u8> = Vec::new();
    let mut buf = [0u8; 128];
    if exited {
        for _ in 0..100_000u32 {
            let n = pipe_read(out_id, &mut buf);
            if n == 0 {
                break;
            }
            if n == ERR_AGAIN {
                yield_now();
                continue;
            }
            if is_err(n) {
                exited = false;
                break;
            }
            got.extend_from_slice(&buf[..n as usize]);
        }
    }
    let _ = pipe_close(out_id, false);
    let ok = exited && got.as_slice() == expected;
    if ok {
        let mut line = [0u8; 32];
        let prefix = b"ports-";
        let suffix = b": ok\n";
        let name = label.as_bytes();
        let total = prefix.len() + name.len() + suffix.len();
        if total <= line.len() {
            line[..prefix.len()].copy_from_slice(prefix);
            line[prefix.len()..prefix.len() + name.len()].copy_from_slice(name);
            line[prefix.len() + name.len()..total].copy_from_slice(suffix);
            let _ = zelqa_rt::write(&line[..total]);
        }
    }
    ok
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let gate = gate_create();
    if is_err(gate) {
        say("ports-bad\n");
        return 1;
    }
    let ok = run_case(
        gate,
        "cat",
        "ports/cat.elf",
        &["cat", "-u"],
        b"zelqa ports\nline two\n",
        b"zelqa ports\nline two\n",
    ) && run_case(
        gate,
        "head",
        "ports/head.elf",
        &["head", "-n", "2"],
        b"one\ntwo\nthree\nfour\n",
        b"one\ntwo\n",
    ) && run_case(
        gate,
        "uniq",
        "ports/uniq.elf",
        &["uniq"],
        b"alpha\nalpha\nbeta\ngamma\ngamma\n",
        b"alpha\nbeta\ngamma\n",
    );
    if !ok {
        say("ports-bad\n");
        return 1;
    }
    say("ports-ok\n");
    0
}
