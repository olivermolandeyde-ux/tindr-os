// SPDX-License-Identifier: Apache-2.0
//! M9 shell and coreutils: runs every command as a child Task with its own pipes,
//! supports variables and expansion, redirection, pipelines and an interactive TTY.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use zelqa_shell::{Files, assignment_line, run_command, set_var, to_string, tokenize};
use zelqa_rt::{
    ERR_AGAIN, SYS_FS_CLOSE, SYS_FS_LIST, SYS_FS_MKDIR, SYS_FS_OPEN, SYS_FS_READ, SYS_FS_READPATH,
    SYS_FS_REMOVE, SYS_FS_RENAME, SYS_FS_STAT, SYS_FS_WRITE, SYS_FS_WRITEPATH, syscall,
};

const MAX_FILE: usize = 128 * 1024;
const CHILD_PROGRAM: &str = "system/shell.elf";

fn fs_open(path: &str, flags: u64) -> u64 {
    syscall(
        SYS_FS_OPEN,
        path.as_ptr() as u64,
        path.len() as u64,
        flags,
        0,
    )
}
fn fs_read(fd: u64, buf: &mut [u8]) -> u64 {
    syscall(SYS_FS_READ, fd, buf.as_mut_ptr() as u64, buf.len() as u64, 0)
}
fn fs_write(fd: u64, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITE,
        fd,
        data.as_ptr() as u64,
        data.len() as u64,
        0,
    )
}
fn fs_close(fd: u64) -> u64 {
    syscall(SYS_FS_CLOSE, fd, 0, 0, 0)
}
fn fs_readpath(path: &str) -> Result<Vec<u8>, u64> {
    let mut buf = vec![0u8; MAX_FILE];
    let rc = syscall(
        SYS_FS_READPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if rc >= u64::MAX - 64 {
        return Err(rc);
    }
    buf.truncate(rc as usize);
    Ok(buf)
}
fn fs_writepath(path: &str, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    )
}
fn fs_list(path: &str) -> Result<Vec<u8>, u64> {
    let mut buf = vec![0u8; 32 * 1024];
    let rc = syscall(
        SYS_FS_LIST,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if rc >= u64::MAX - 64 {
        return Err(rc);
    }
    buf.truncate(rc as usize);
    Ok(buf)
}
fn fs_mkdir(path: &str) -> u64 {
    syscall(
        SYS_FS_MKDIR,
        path.as_ptr() as u64,
        path.len() as u64,
        0,
        0,
    )
}
fn fs_remove(path: &str) -> u64 {
    syscall(
        SYS_FS_REMOVE,
        path.as_ptr() as u64,
        path.len() as u64,
        0,
        0,
    )
}
fn fs_rename(old: &str, new: &str) -> u64 {
    syscall(
        SYS_FS_RENAME,
        old.as_ptr() as u64,
        old.len() as u64,
        new.as_ptr() as u64,
        new.len() as u64,
    )
}
fn fs_stat(path: &str) -> Result<(u8, u64), u64> {
    let mut out = [0u8; 16];
    let rc = syscall(
        SYS_FS_STAT,
        path.as_ptr() as u64,
        path.len() as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    );
    if rc != 0 {
        return Err(rc);
    }
    let mut size = [0u8; 8];
    size.copy_from_slice(&out[8..16]);
    Ok((out[0], u64::from_le_bytes(size)))
}
fn is_err(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

/// The machine's files, through the system calls.
struct Machine;

impl Files for Machine {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        fs_readpath(path).map_err(|_| ())
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), ()> {
        (!is_err(fs_writepath(path, data))).then_some(()).ok_or(())
    }
    fn touch(&mut self, path: &str) -> Result<(), ()> {
        let fd = fs_open(path, 1);
        if is_err(fd) {
            return Err(());
        }
        fs_close(fd);
        Ok(())
    }
    fn list(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        fs_list(path).map_err(|_| ())
    }
    fn make_folder(&mut self, path: &str) -> Result<(), ()> {
        (!is_err(fs_mkdir(path))).then_some(()).ok_or(())
    }
    fn remove(&mut self, path: &str) -> Result<(), ()> {
        (!is_err(fs_remove(path))).then_some(()).ok_or(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), ()> {
        (!is_err(fs_rename(from, to))).then_some(()).ok_or(())
    }
}

/// Writes output to a child's stdout: the console when `out_id == 0`, else its pipe.
fn write_out(out_id: u64, data: &[u8]) -> bool {
    if data.is_empty() {
        return true;
    }
    if out_id == 0 {
        let mut off = 0usize;
        while off < data.len() {
            let end = (off + 200).min(data.len());
            let n = zelqa_rt::write(&data[off..end]);
            if is_err(n) || n == 0 {
                return false;
            }
            off += n as usize;
        }
        return true;
    }
    let mut off = 0usize;
    while off < data.len() {
        let n = zelqa_rt::pipe_write(out_id, &data[off..]);
        if n == ERR_AGAIN {
            zelqa_rt::yield_now();
            continue;
        }
        if is_err(n) {
            return false;
        }
        if n == 0 {
            zelqa_rt::yield_now();
            continue;
        }
        off += n as usize;
    }
    true
}

fn read_pipe_all(id: u64) -> Result<Vec<u8>, ()> {
    let mut out = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = zelqa_rt::pipe_read(id, &mut buf);
        if n == 0 {
            return Ok(out);
        }
        if n == ERR_AGAIN {
            zelqa_rt::yield_now();
            continue;
        }
        if is_err(n) {
            return Err(());
        }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() > MAX_FILE {
            return Err(());
        }
    }
}

/// True when the command reads its input from stdin unless it names a file.
fn needs_stdin(args: &[String]) -> bool {
    let cmd = args.first().map(String::as_str).unwrap_or("");
    match cmd {
        "cat" | "sort" | "uniq" | "rev" => args.len() == 1,
        "wc" => {
            let mut file_index = 1;
            if args.get(1).is_some_and(|f| f.starts_with('-')) {
                file_index = 2;
            }
            args.len() <= file_index
        }
        "head" | "tail" => {
            let mut file_index = 1;
            if args.get(1).map(String::as_str) == Some("-n") {
                file_index = 3;
            }
            args.len() <= file_index
        }
        "grep" => {
            let mut index = 1;
            if args.get(1).map(String::as_str) == Some("-q") {
                index = 2;
            }
            args.len() <= index + 1
        }
        "tr" => args.len() <= 3,
        "cut" => {
            let mut file_index = 1;
            if args.get(1).map(String::as_str) == Some("-c") {
                file_index = 3;
            }
            args.len() <= file_index
        }
        "tee" | "ed" => true,
        _ => false,
    }
}

/// Reads typed TTY input for a child command until Ctrl-D, or until `q` for `ed`.
fn read_tty_stdin(stop_on_q: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut line = String::new();
    loop {
        let mut buf = [0u8; 16];
        let n = zelqa_rt::tty_read(&mut buf);
        if n == ERR_AGAIN {
            zelqa_rt::yield_now();
            continue;
        }
        if is_err(n) {
            break;
        }
        let mut eof = false;
        for &b in &buf[..n as usize] {
            if b == 4 {
                eof = true;
                break;
            }
            if b == b'\r' || b == b'\n' {
                let trimmed = line.trim().to_string();
                out.extend_from_slice(line.as_bytes());
                out.push(b'\n');
                line.clear();
                if stop_on_q && trimmed == "q" {
                    return out;
                }
            } else if b == 8 || b == 127 {
                line.pop();
            } else {
                line.push(b as char);
            }
        }
        if eof {
            if !line.is_empty() {
                out.extend_from_slice(line.as_bytes());
                out.push(b'\n');
            }
            break;
        }
    }
    out
}

/// Child Task entry: runs one command from its command line on its pipes.
fn run_child(stdin_id: u64, stdout_id: u64, cmd: &[u8]) -> i32 {
    let mut args = Vec::new();
    let mut start = 0usize;
    for (i, &b) in cmd.iter().enumerate() {
        if b == 0 {
            args.push(to_string(&cmd[start..i]));
            start = i + 1;
        }
    }
    if start < cmd.len() {
        args.push(to_string(&cmd[start..]));
    }
    if args.is_empty() {
        zelqa_rt::say("unix-bad\n");
        return 1;
    }
    let input = if stdin_id != 0 {
        match read_pipe_all(stdin_id) {
            Ok(v) => v,
            Err(()) => {
                zelqa_rt::say("unix-bad\n");
                return 1;
            }
        }
    } else if needs_stdin(&args) {
        read_tty_stdin(args[0] == "ed")
    } else {
        Vec::new()
    };
    match run_command(&mut Machine, &args, &input) {
        Ok((status, out)) => {
            if !write_out(stdout_id, &out) {
                zelqa_rt::say("unix-bad\n");
                return 1;
            }
            status
        }
        Err(()) => {
            zelqa_rt::say("unix-bad\n");
            1
        }
    }
}

/// A pipeline stage: argv plus shell redirections.
struct Stage {
    args: Vec<String>,
    in_file: Option<String>,
    out_file: Option<(String, bool)>,
}

fn parse_stage(words: &[String]) -> Result<Stage, ()> {
    let mut args = Vec::new();
    let mut in_file = None;
    let mut out_file = None;
    let mut i = 0usize;
    while i < words.len() {
        match words[i].as_str() {
            "<" => {
                in_file = Some(words.get(i + 1).ok_or(())?.clone());
                i += 2;
            }
            ">" | ">>" => {
                let append = words[i] == ">>";
                out_file = Some((words.get(i + 1).ok_or(())?.clone(), append));
                i += 2;
            }
            _ => {
                args.push(words[i].clone());
                i += 1;
            }
        }
    }
    if args.is_empty() {
        return Err(());
    }
    Ok(Stage {
        args,
        in_file,
        out_file,
    })
}

fn write_file(path: &str, data: &[u8], append: bool) -> Result<(), ()> {
    let mut fd = if append {
        fs_open(path, 2)
    } else {
        fs_open(path, 1)
    };
    if append && is_err(fd) {
        fd = fs_open(path, 1);
    }
    if is_err(fd) {
        return Err(());
    }
    let mut off = 0usize;
    while off < data.len() {
        let n = fs_write(fd, &data[off..]);
        if is_err(n) || n == 0 {
            return Err(());
        }
        off += n as usize;
    }
    if is_err(fs_close(fd)) {
        return Err(());
    }
    Ok(())
}

fn drain_pipe(id: u64) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = zelqa_rt::pipe_read(id, &mut buf);
        if n == 0 {
            break;
        }
        if n == ERR_AGAIN {
            zelqa_rt::yield_now();
            continue;
        }
        if is_err(n) {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
    out
}

fn spawn_child(gate: u64, args: &[String], stdin_id: u64, stdout_id: u64) -> u64 {
    let mut cmd = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            cmd.push(0);
        }
        cmd.extend_from_slice(arg.as_bytes());
    }
    if cmd.is_empty() || cmd.len() > 180 {
        return u64::MAX - 1;
    }
    zelqa_rt::spawn_cmd(CHILD_PROGRAM, gate, &cmd, stdin_id, stdout_id)
}

/// Closes a failed pipeline's pipes and reaps already-spawned children whose
/// events have not been consumed yet. Children reading the TTY are not waited
/// for (their later events are ignored by the next pipeline's wait loop).
fn cleanup_pipeline(
    gate: u64,
    inter: &[u64],
    file_inputs: &[(u64, Vec<u8>)],
    out_capture: &Option<(u64, String, bool)>,
    pids: &[(u64, bool)],
    reaped: &[bool],
) {
    for id in inter {
        let _ = zelqa_rt::pipe_close(*id, false);
        let _ = zelqa_rt::pipe_close(*id, true);
    }
    for (id, _) in file_inputs {
        let _ = zelqa_rt::pipe_close(*id, false);
        let _ = zelqa_rt::pipe_close(*id, true);
    }
    if let Some((id, _, _)) = out_capture {
        let _ = zelqa_rt::pipe_close(*id, false);
        let _ = zelqa_rt::pipe_close(*id, true);
    }
    for (i, &(_pid, pipe_stdin)) in pids.iter().enumerate() {
        if reaped.get(i).copied().unwrap_or(false) || !pipe_stdin {
            continue;
        }
        let mut ev = [0u8; 32];
        let _ = zelqa_rt::recv(gate, &mut ev);
    }
}

/// Runs one pipeline: each stage is its own Task; pipes connect the stages.
fn run_pipeline(segments: &[Vec<String>], gate: u64) -> Result<i32, ()> {
    let mut stages = Vec::new();
    for seg in segments {
        stages.push(parse_stage(seg)?);
    }
    let n = stages.len();
    if n == 0 {
        return Ok(0);
    }
    for (i, st) in stages.iter().enumerate() {
        if (i > 0 && st.in_file.is_some()) || (i + 1 < n && st.out_file.is_some()) {
            return Err(());
        }
    }
    let mut inter: Vec<u64> = Vec::new();
    let mut file_inputs: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut out_capture: Option<(u64, String, bool)> = None;
    // Each entry is (child Task id, whether its stdin is a pipe).
    let mut pids: Vec<(u64, bool)> = Vec::new();
    let mut reaped: Vec<bool> = Vec::new();
    let result = (|| -> Result<i32, ()> {
        for _ in 0..n.saturating_sub(1) {
            let id = zelqa_rt::pipe_create();
            if is_err(id) {
                return Err(());
            }
            inter.push(id);
        }
        for (i, st) in stages.iter().enumerate() {
            let stdin_id = if i > 0 {
                inter[i - 1]
            } else if let Some(path) = &st.in_file {
                let data = fs_readpath(path).map_err(|_| ())?;
                let id = zelqa_rt::pipe_create();
                if is_err(id) {
                    return Err(());
                }
                file_inputs.push((id, data));
                id
            } else {
                0
            };
            let stdout_id = if i + 1 < n {
                inter[i]
            } else if let Some((path, append)) = &st.out_file {
                let id = zelqa_rt::pipe_create();
                if is_err(id) {
                    return Err(());
                }
                out_capture = Some((id, path.clone(), *append));
                id
            } else {
                0
            };
            let pid = spawn_child(gate, &st.args, stdin_id, stdout_id);
            if is_err(pid) {
                return Err(());
            }
            pids.push((pid, stdin_id != 0));
            reaped.push(false);
            if i == 0 && st.in_file.is_some() {
                let _ = zelqa_rt::pipe_close(stdin_id, false);
            }
            if i + 1 == n && st.out_file.is_some() {
                let _ = zelqa_rt::pipe_close(stdout_id, true);
            }
        }
        // The shell keeps no copy of the pipes between stages.
        for id in &inter {
            let _ = zelqa_rt::pipe_close(*id, false);
            let _ = zelqa_rt::pipe_close(*id, true);
        }
        for (id, data) in &file_inputs {
            if !write_out(*id, data) {
                return Err(());
            }
            if is_err(zelqa_rt::pipe_close(*id, true)) {
                return Err(());
            }
        }
        if let Some((id, path, append)) = out_capture.take() {
            let data = drain_pipe(id);
            let _ = zelqa_rt::pipe_close(id, false);
            write_file(&path, &data, append)?;
        }
        let mut statuses = vec![0i32; n];
        let mut remaining = n;
        while remaining > 0 {
            let mut ev = [0u8; 32];
            let r = zelqa_rt::recv(gate, &mut ev);
            if r != 32 {
                return Err(());
            }
            let task_id = u32::from_le_bytes([ev[0], ev[1], ev[2], ev[3]]) as u64;
            let kind = u32::from_le_bytes([ev[4], ev[5], ev[6], ev[7]]);
            let status = u32::from_le_bytes([ev[12], ev[13], ev[14], ev[15]]) as i32;
            // A child that exits before the next stage is spawned frees its
            // Task slot, so a later stage can get the same Task id. Match the
            // event to the first *unreaped* stage with that id: events for a
            // reused slot are queued in spawn order, so this keeps stages
            // aligned. Matching only by id used to leave the shell waiting
            // forever for an event that had already been consumed.
            if let Some(idx) = pids
                .iter()
                .enumerate()
                .position(|(i, &(p, _))| p == task_id && !reaped[i])
            {
                reaped[idx] = true;
                statuses[idx] = if kind == 1 { status } else { 255 };
                remaining -= 1;
            }
        }
        if statuses.iter().any(|&s| s == 255) {
            return Err(());
        }
        Ok(statuses[n - 1])
    })();
    if result.is_err() {
        cleanup_pipeline(gate, &inter, &file_inputs, &out_capture, &pids, &reaped);
    }
    result
}

fn run_line(line: &str, gate: u64, vars: &[(String, String)], last: i32) -> Result<i32, ()> {
    let tokens = tokenize(line, vars, last);
    if tokens.is_empty() {
        return Ok(0);
    }
    let mut segments: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for token in tokens {
        if token == "|" {
            segments.push(core::mem::take(&mut current));
        } else {
            current.push(token);
        }
    }
    segments.push(current);
    run_pipeline(&segments, gate)
}

/// Reads one typed line. Bytes past the newline stay in `pending` so a batch
/// of typed input (several lines in one UART FIFO read) is never lost.
fn read_tty_line(pending: &mut Vec<u8>) -> Option<String> {
    loop {
        if let Some(pos) = pending.iter().position(|&b| b == b'\r' || b == b'\n' || b == 4) {
            let end = pending.remove(pos);
            let raw: Vec<u8> = pending.drain(..pos).collect();
            if end == 4 {
                return None;
            }
            let mut line = String::new();
            for &b in &raw {
                if b == 8 || b == 127 {
                    line.pop();
                    continue;
                }
                line.push(b as char);
            }
            return Some(line);
        }
        let mut buf = [0u8; 16];
        let n = zelqa_rt::tty_read(&mut buf);
        if n == ERR_AGAIN {
            zelqa_rt::yield_now();
            continue;
        }
        if is_err(n) {
            return None;
        }
        for &b in &buf[..n as usize] {
            pending.push(b);
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, a1: u64, _a2: u64) -> i32 {
    let mut cmd = [0u8; 192];
    let n = zelqa_rt::cmdline(&mut cmd);
    if !is_err(n) && n > 0 {
        return run_child(a0, a1, &cmd[..n as usize]);
    }
    let mut script = vec![0u8; 32 * 1024];
    let n = zelqa_rt::initrd_read("system/unix-script.sh", &mut script);
    if is_err(n) || n == 0 {
        zelqa_rt::say("unix-bad\n");
        return 1;
    }
    let text = to_string(&script[..n as usize]);
    let gate = zelqa_rt::gate_create();
    if is_err(gate) {
        zelqa_rt::say("unix-bad\n");
        return 1;
    }
    let mut vars: Vec<(String, String)> = Vec::new();
    set_var(&mut vars, "HOME", "/".to_string());
    let mut last = 0i32;
    let mut commands = 0u32;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        commands += 1;
        if let Some((name, raw)) = assignment_line(trimmed) {
            let parts = tokenize(raw, &vars, last);
            set_var(&mut vars, name, parts.join(" "));
            continue;
        }
        match run_line(trimmed, gate, &vars, last) {
            Ok(status) => last = status,
            Err(()) => {
                zelqa_rt::say("unix-bad\n");
                return 1;
            }
        }
    }
    if commands < 50 {
        zelqa_rt::say("unix-bad\n");
        return 1;
    }
    if zelqa_rt::write(b"unix-tty-ready\n") != 15 {
        zelqa_rt::say("unix-bad\n");
        return 1;
    }
    let mut pending: Vec<u8> = Vec::new();
    loop {
        let Some(line) = read_tty_line(&mut pending) else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "exit" {
            break;
        }
        if let Some((name, raw)) = assignment_line(trimmed) {
            let parts = tokenize(raw, &vars, last);
            set_var(&mut vars, name, parts.join(" "));
            last = 0;
            continue;
        }
        match run_line(trimmed, gate, &vars, last) {
            Ok(status) => last = status,
            Err(()) => {
                zelqa_rt::say("unix-bad\n");
                return 1;
            }
        }
    }
    let _ = last;
    zelqa_rt::write(b"unix-ok\n");
    0
}
