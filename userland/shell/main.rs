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

fn lookup_var(vars: &[(String, String)], name: &str) -> String {
    vars.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

fn set_var(vars: &mut Vec<(String, String)>, name: &str, value: String) {
    if let Some(pair) = vars.iter_mut().find(|(k, _)| k == name) {
        pair.1 = value;
    } else {
        vars.push((name.to_string(), value));
    }
}

/// Expands a `$NAME`, `${NAME}` or `$?` starting at `chars[i] == '$'`.
fn expand_at(
    chars: &[char],
    i: usize,
    vars: &[(String, String)],
    last: i32,
) -> (String, usize) {
    if i + 1 >= chars.len() {
        return ("$".to_string(), i + 1);
    }
    let c = chars[i + 1];
    if c == '?' {
        return (last.to_string(), i + 2);
    }
    if c == '$' {
        return ("$".to_string(), i + 2);
    }
    if c == '{' {
        let mut j = i + 2;
        let mut name = String::new();
        while j < chars.len() && chars[j] != '}' {
            name.push(chars[j]);
            j += 1;
        }
        if j < chars.len() {
            return (lookup_var(vars, &name), j + 1);
        }
        return ("$".to_string(), i + 1);
    }
    if c.is_ascii_alphabetic() || c == '_' {
        let mut j = i + 1;
        let mut name = String::new();
        while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
            name.push(chars[j]);
            j += 1;
        }
        return (lookup_var(vars, &name), j);
    }
    ("$".to_string(), i + 1)
}

/// Splits a command line into words, honoring quotes, `$` expansion and the
/// operators `|`, `>`, `>>` and `<`.
fn tokenize(line: &str, vars: &[(String, String)], last: i32) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
                i += 1;
                continue;
            }
            if q == '"' && c == '$' {
                let (val, next) = expand_at(&chars, i, vars, last);
                cur.push_str(&val);
                has = true;
                i = next;
                continue;
            }
            cur.push(c);
            has = true;
            i += 1;
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                has = true;
                i += 1;
            }
            '$' => {
                let (val, next) = expand_at(&chars, i, vars, last);
                cur.push_str(&val);
                has = true;
                i = next;
            }
            ' ' | '\t' | '\r' => {
                if has {
                    out.push(core::mem::take(&mut cur));
                    has = false;
                }
                i += 1;
            }
            '|' => {
                if has {
                    out.push(core::mem::take(&mut cur));
                    has = false;
                }
                out.push("|".to_string());
                i += 1;
            }
            '>' => {
                if has {
                    out.push(core::mem::take(&mut cur));
                    has = false;
                }
                if i + 1 < chars.len() && chars[i + 1] == '>' {
                    out.push(">>".to_string());
                    i += 2;
                } else {
                    out.push(">".to_string());
                    i += 1;
                }
            }
            '<' => {
                if has {
                    out.push(core::mem::take(&mut cur));
                    has = false;
                }
                out.push("<".to_string());
                i += 1;
            }
            _ => {
                cur.push(c);
                has = true;
                i += 1;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

fn valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Recognises `NAME=value` assignments before the command is tokenized.
fn assignment_line(line: &str) -> Option<(&str, &str)> {
    let eq = line.find('=')?;
    let name = &line[..eq];
    if !valid_var_name(name) {
        return None;
    }
    Some((name, &line[eq + 1..]))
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
            Ok((if found { 0 } else { 1 }, out))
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
            let data = input.to_vec();
            if is_err(fs_writepath(path, &data)) {
                return Err(());
            }
            Ok((0, data))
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
        _ => Err(()),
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
    match run_command(&args, &input) {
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
