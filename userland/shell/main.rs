// SPDX-License-Identifier: Apache-2.0
//! M9 shell and coreutils: executes a script over the kernel Unix filesystem
//! syscalls. Supports pipelines, redirection, base utilities and a line editor.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use zelqa_rt::{
    SYS_FS_CLOSE, SYS_FS_LIST, SYS_FS_MKDIR, SYS_FS_OPEN, SYS_FS_READ, SYS_FS_READPATH,
    SYS_FS_REMOVE, SYS_FS_RENAME, SYS_FS_STAT, SYS_FS_WRITE, SYS_FS_WRITEPATH, syscall,
};

const MAX_FILE: usize = 128 * 1024;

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

/// Splits a command line into words, honoring single and double quotes and
/// treating `|`, `>`, `>>` and `<` as separate tokens when unquoted.
fn tokenize(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                cur.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            ' ' | '\t' | '\r' => {
                if !cur.is_empty() {
                    out.push(core::mem::take(&mut cur));
                }
            }
            '|' => {
                if !cur.is_empty() {
                    out.push(core::mem::take(&mut cur));
                }
                out.push("|".to_string());
            }
            '>' => {
                if !cur.is_empty() {
                    out.push(core::mem::take(&mut cur));
                }
                if chars.peek() == Some(&'>') {
                    chars.next();
                    out.push(">>".to_string());
                } else {
                    out.push(">".to_string());
                }
            }
            '<' => {
                if !cur.is_empty() {
                    out.push(core::mem::take(&mut cur));
                }
                out.push("<".to_string());
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn lines(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &b) in data.iter().enumerate() {
        if b == b'\n' {
            out.push(&data[start..i]);
            start = i + 1;
        }
    }
    if start < data.len() {
        out.push(&data[start..]);
    }
    out
}

fn to_string(data: &[u8]) -> String {
    String::from_utf8_lossy(data).into_owned()
}

fn input_or_file(args: &[String], input: &[u8]) -> Result<Vec<u8>, ()> {
    if args.len() > 1 {
        fs_readpath(&args[1]).map_err(|_| ())
    } else {
        Ok(input.to_vec())
    }
}

fn run_command(args: &[String], input: &[u8]) -> Result<(i32, Vec<u8>), ()> {
    if args.is_empty() {
        return Ok((0, Vec::new()));
    }
    let cmd = args[0].as_str();
    match cmd {
        "echo" => {
            let mut out = Vec::new();
            let mut start = 1;
            let mut newline = true;
            if args.get(1).map(String::as_str) == Some("-n") {
                newline = false;
                start = 2;
            }
            for (i, arg) in args[start..].iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                out.extend_from_slice(arg.as_bytes());
            }
            if newline {
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "printf" => {
            let text = args.get(1).map(String::as_str).unwrap_or("");
            let mut out = Vec::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    match chars.next() {
                        Some('n') => out.push(b'\n'),
                        Some('t') => out.push(b'\t'),
                        Some('\\') => out.push(b'\\'),
                        Some(other) => out.push(other as u8),
                        None => out.push(b'\\'),
                    }
                } else {
                    out.push(c as u8);
                }
            }
            Ok((0, out))
        }
        "mkdir" => {
            if args.len() < 2 {
                return Err(());
            }
            let rc = fs_mkdir(&args[1]);
            Ok((if is_err(rc) { 1 } else { 0 }, Vec::new()))
        }
        "rm" => {
            if args.len() < 2 {
                return Err(());
            }
            let mut status = 0;
            for p in &args[1..] {
                if is_err(fs_remove(p)) {
                    status = 1;
                }
            }
            Ok((status, Vec::new()))
        }
        "touch" => {
            if args.len() < 2 {
                return Err(());
            }
            for p in &args[1..] {
                let fd = fs_open(p, 1);
                if is_err(fd) {
                    return Err(());
                }
                fs_close(fd);
            }
            Ok((0, Vec::new()))
        }
        "cp" => {
            if args.len() != 3 {
                return Err(());
            }
            let data = fs_readpath(&args[1]).map_err(|_| ())?;
            if is_err(fs_writepath(&args[2], &data)) {
                return Err(());
            }
            Ok((0, Vec::new()))
        }
        "mv" => {
            if args.len() != 3 {
                return Err(());
            }
            if !is_err(fs_rename(&args[1], &args[2])) {
                return Ok((0, Vec::new()));
            }
            let data = fs_readpath(&args[1]).map_err(|_| ())?;
            if is_err(fs_writepath(&args[2], &data)) || is_err(fs_remove(&args[1])) {
                return Err(());
            }
            Ok((0, Vec::new()))
        }
        "ls" => {
            let path = args.get(1).cloned().unwrap_or_else(|| "/".to_string());
            let out = fs_list(&path).map_err(|_| ())?;
            Ok((0, out))
        }
        "cat" => {
            let mut out = Vec::new();
            if args.len() == 1 {
                out.extend_from_slice(input);
            } else {
                for p in &args[1..] {
                    out.extend_from_slice(&fs_readpath(p).map_err(|_| ())?);
                }
            }
            Ok((0, out))
        }
        "wc" => {
            let mut mode = 'l';
            let mut file_index = 1;
            if let Some(flag) = args.get(1)
                && flag.starts_with('-')
            {
                mode = flag.chars().nth(1).unwrap_or('l');
                file_index = 2;
            }
            let data = if args.len() > file_index {
                fs_readpath(&args[file_index]).map_err(|_| ())?
            } else {
                input.to_vec()
            };
            let count = match mode {
                'c' => data.len() as u64,
                'w' => String::from_utf8_lossy(&data)
                    .split_whitespace()
                    .count() as u64,
                _ => lines(&data).len() as u64,
            };
            Ok((0, format!("{count}\n").into_bytes()))
        }
        "head" | "tail" => {
            let mut n = 10usize;
            let mut file_index = 1;
            if args.get(1).map(String::as_str) == Some("-n") {
                n = args
                    .get(2)
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or(())?;
                file_index = 3;
            }
            let data = if args.len() > file_index {
                fs_readpath(&args[file_index]).map_err(|_| ())?
            } else {
                input.to_vec()
            };
            let all = lines(&data);
            let take = n.min(all.len());
            let chosen: Vec<&[u8]> = if cmd == "head" {
                all[..take].to_vec()
            } else {
                all[all.len() - take..].to_vec()
            };
            let mut out = Vec::new();
            for line in chosen {
                out.extend_from_slice(line);
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "grep" => {
            let mut quiet = false;
            let mut index = 1;
            if args.get(1).map(String::as_str) == Some("-q") {
                quiet = true;
                index = 2;
            }
            let pattern = args.get(index).ok_or(())?;
            let file_index = index + 1;
            let data = if args.len() > file_index {
                fs_readpath(&args[file_index]).map_err(|_| ())?
            } else {
                input.to_vec()
            };
            let mut out = Vec::new();
            let mut found = false;
            for line in lines(&data) {
                if String::from_utf8_lossy(line).contains(pattern.as_str()) {
                    found = true;
                    if !quiet {
                        out.extend_from_slice(line);
                        out.push(b'\n');
                    }
                }
            }
            if quiet {
                return Ok((if found { 0 } else { 1 }, Vec::new()));
            }
            Ok((0, out))
        }
        "sort" => {
            let data = input_or_file(args, input)?;
            let mut all: Vec<Vec<u8>> = lines(&data).into_iter().map(|l| l.to_vec()).collect();
            all.sort();
            let mut out = Vec::new();
            for line in all {
                out.extend_from_slice(&line);
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "uniq" => {
            let data = input_or_file(args, input)?;
            let mut out = Vec::new();
            let mut prev: Option<&[u8]> = None;
            for line in lines(&data) {
                if prev != Some(line) {
                    out.extend_from_slice(line);
                    out.push(b'\n');
                }
                prev = Some(line);
            }
            Ok((0, out))
        }
        "rev" => {
            let data = input_or_file(args, input)?;
            let mut out = Vec::new();
            for line in lines(&data) {
                let mut r = line.to_vec();
                r.reverse();
                out.extend_from_slice(&r);
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "tr" => {
            let from = args.get(1).ok_or(())?;
            let to = args.get(2).ok_or(())?;
            let fb = from.as_bytes();
            let tb = to.as_bytes();
            if fb.is_empty() || tb.is_empty() {
                return Err(());
            }
            let file_index = 3;
            let data = if args.len() > file_index {
                fs_readpath(&args[file_index]).map_err(|_| ())?
            } else {
                input.to_vec()
            };
            let mut out = Vec::with_capacity(data.len());
            for &b in &data {
                if let Some(pos) = fb.iter().position(|&f| f == b) {
                    out.push(tb[pos.min(tb.len() - 1)]);
                } else {
                    out.push(b);
                }
            }
            Ok((0, out))
        }
        "cut" => {
            let mut index = 1;
            let mut count = 1usize;
            if args.get(1).map(String::as_str) == Some("-c") {
                count = args
                    .get(2)
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or(())?;
                index = 3;
            }
            let data = if args.len() > index {
                fs_readpath(&args[index]).map_err(|_| ())?
            } else {
                input.to_vec()
            };
            let mut out = Vec::new();
            for line in lines(&data) {
                let take = count.min(line.len());
                out.extend_from_slice(&line[..take]);
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "seq" => {
            let a: i64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
            let b: i64 = args
                .get(2)
                .and_then(|s| s.parse().ok())
                .unwrap_or(a);
            let step: i64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
            if step == 0 {
                return Err(());
            }
            let mut out = Vec::new();
            let mut n = a;
            let mut guard = 0;
            while (step > 0 && n <= b) || (step < 0 && n >= b) {
                out.extend_from_slice(format!("{n}\n").as_bytes());
                n += step;
                guard += 1;
                if guard > 100_000 {
                    break;
                }
            }
            Ok((0, out))
        }
        "tee" => {
            let path = args.get(1).ok_or(())?;
            let mut data = input.to_vec();
            if is_err(fs_writepath(path, &data)) {
                return Err(());
            }
            Ok((0, core::mem::take(&mut data)))
        }
        "ed" => {
            let path = args.get(1).ok_or(())?;
            let mut doc: Vec<String> = match fs_readpath(path) {
                Ok(data) => lines(&data)
                    .into_iter()
                    .map(|l| to_string(l))
                    .collect(),
                Err(_) => Vec::new(),
            };
            let text = to_string(input);
            for line in text.lines() {
                let mut parts = line.splitn(2, ' ');
                let op = parts.next().unwrap_or("");
                let rest = parts.next().unwrap_or("");
                match op {
                    "a" => doc.push(rest.to_string()),
                    "i" => doc.insert(0, rest.to_string()),
                    "d" => {
                        let n: usize = rest.parse().unwrap_or(0);
                        if n >= 1 && n <= doc.len() {
                            doc.remove(n - 1);
                        } else {
                            return Err(());
                        }
                    }
                    "w" => {
                        let mut out = String::new();
                        for l in &doc {
                            out.push_str(l);
                            out.push('\n');
                        }
                        if is_err(fs_writepath(path, out.as_bytes())) {
                            return Err(());
                        }
                    }
                    "p" => {
                        let mut out = String::new();
                        for l in &doc {
                            out.push_str(l);
                            out.push('\n');
                        }
                        return Ok((0, out.into_bytes()));
                    }
                    "q" | "" => {}
                    _ => return Err(()),
                }
            }
            Ok((0, Vec::new()))
        }
        "true" => Ok((0, Vec::new())),
        "false" => Ok((1, Vec::new())),
        _ => {
            // Fall back to an existing file as a command? Report failure.
            let _ = fs_stat(cmd);
            Err(())
        }
    }
}

/// Runs one pipeline segment with its redirections applied.
fn run_segment(words: &[String], mut input: Vec<u8>) -> Result<(i32, Vec<u8>), ()> {
    let mut args = Vec::new();
    let mut redirect_in: Option<String> = None;
    let mut redirect_out: Option<(String, bool)> = None;
    let mut i = 0;
    while i < words.len() {
        match words[i].as_str() {
            "<" => {
                let name = words.get(i + 1).ok_or(())?;
                redirect_in = Some(name.clone());
                i += 2;
            }
            ">" | ">>" => {
                let name = words.get(i + 1).ok_or(())?;
                redirect_out = Some((name.clone(), words[i] == ">>"));
                i += 2;
            }
            _ => {
                args.push(words[i].clone());
                i += 1;
            }
        }
    }
    if let Some(path) = redirect_in {
        input = fs_readpath(&path).map_err(|_| ())?;
    }
    let (status, mut out) = run_command(&args, &input)?;
    if status != 0 {
        return Ok((status, Vec::new()));
    }
    if let Some((path, append)) = redirect_out {
        if append {
            let mut fd = fs_open(&path, 2);
            if is_err(fd) {
                fd = fs_open(&path, 1);
            }
            if is_err(fd) {
                return Err(());
            }
            while !out.is_empty() {
                let n = fs_write(fd, &out);
                if is_err(n) || n == 0 {
                    return Err(());
                }
                out.drain(..n as usize);
            }
            if is_err(fs_close(fd)) {
                return Err(());
            }
            out = Vec::new();
        } else if is_err(fs_writepath(&path, &out)) {
            return Err(());
        } else {
            out = Vec::new();
        }
    }
    Ok((status, out))
}

fn run_line(line: &str) -> Result<Vec<u8>, ()> {
    let tokens = tokenize(line);
    if tokens.is_empty() {
        return Ok(Vec::new());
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
    let mut data = Vec::new();
    for (i, seg) in segments.iter().enumerate() {
        let (status, out) = run_segment(seg, data)?;
        if status != 0 {
            return Err(());
        }
        data = out;
        if i + 1 == segments.len() {
            return Ok(data);
        }
    }
    Ok(data)
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let mut script = vec![0u8; 32 * 1024];
    let n = zelqa_rt::initrd_read("system/unix-script.sh", &mut script);
    if is_err(n) || n == 0 {
        zelqa_rt::say("unix-bad\n");
        return 1;
    }
    let text = to_string(&script[..n as usize]);
    let mut commands = 0u32;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        commands += 1;
        match run_line(trimmed) {
            Ok(out) => {
                if !out.is_empty() && zelqa_rt::write(&out) != out.len() as u64 {
                    zelqa_rt::say("unix-bad\n");
                    return 1;
                }
            }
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
    0
}
