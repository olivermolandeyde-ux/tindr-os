// SPDX-License-Identifier: Apache-2.0
//! What ZELQA's shell knows how to do, apart from how the machine runs it: splitting a
//! line into words and the built-in commands, with the files behind [`Files`]. The
//! system's shell runs each command as a Task of its own; a terminal that may not start
//! anything runs them in its own process, with its own rights ([`session`]).
#![cfg_attr(not(test), no_std)]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub mod session;

/// The files the commands work on. Paths are as the user wrote them.
#[allow(clippy::result_unit_err)]
pub trait Files {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, ()>;
    /// Makes or replaces a file.
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), ()>;
    /// Makes the file if it is not there.
    fn touch(&mut self, path: &str) -> Result<(), ()>;
    /// The names in a folder, a line each; a folder's name ends with a slash.
    fn list(&mut self, path: &str) -> Result<Vec<u8>, ()>;
    fn make_folder(&mut self, path: &str) -> Result<(), ()>;
    fn remove(&mut self, path: &str) -> Result<(), ()>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), ()>;
}

fn lookup_var(vars: &[(String, String)], name: &str) -> String {
    vars.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

pub fn set_var(vars: &mut Vec<(String, String)>, name: &str, value: String) {
    if let Some(pair) = vars.iter_mut().find(|(k, _)| k == name) {
        pair.1 = value;
    } else {
        vars.push((name.to_string(), value));
    }
}

/// Expands a `$NAME`, `${NAME}` or `$?` starting at `chars[i] == '$'`.
fn expand_at(chars: &[char], i: usize, vars: &[(String, String)], last: i32) -> (String, usize) {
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
pub fn tokenize(line: &str, vars: &[(String, String)], last: i32) -> Vec<String> {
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

pub fn valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Recognises `NAME=value` assignments before the command is tokenized.
pub fn assignment_line(line: &str) -> Option<(&str, &str)> {
    let eq = line.find('=')?;
    let name = &line[..eq];
    if !valid_var_name(name) {
        return None;
    }
    Some((name, &line[eq + 1..]))
}

pub fn lines(data: &[u8]) -> Vec<&[u8]> {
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

pub fn to_string(data: &[u8]) -> String {
    String::from_utf8_lossy(data).into_owned()
}

fn input_or_file(files: &mut dyn Files, args: &[String], input: &[u8]) -> Result<Vec<u8>, ()> {
    if args.len() > 1 {
        files.read(&args[1])
    } else {
        Ok(input.to_vec())
    }
}

/// The choices written first, `-rf` as `r` and `f`, and what stands after them. `Err` for
/// a choice the command does not know.
fn choices<'a>(args: &'a [String], known: &str) -> Result<(Vec<char>, &'a [String]), ()> {
    let mut chosen = Vec::new();
    let mut rest = &args[1..];
    while let Some(letters) = rest.first().and_then(|a| a.strip_prefix('-'))
        && !letters.is_empty()
    {
        if !letters.chars().all(|c| known.contains(c)) {
            return Err(());
        }
        chosen.extend(letters.chars());
        rest = &rest[1..];
    }
    Ok((chosen, rest))
}

/// Takes away a file, or a folder and all in it.
fn remove_all(files: &mut dyn Files, path: &str, deep: u32) -> Result<(), ()> {
    if deep < 32
        && let Ok(listed) = files.list(path)
    {
        for name in to_string(&listed).lines() {
            let below = format!("{path}/{}", name.trim_end_matches('/'));
            remove_all(files, &below, deep + 1)?;
        }
    }
    files.remove(path)
}

/// Where a file called `from` lands when it is copied or moved to `to`: in `to` when
/// that is a folder.
fn landing(files: &mut dyn Files, from: &str, to: &str) -> String {
    if files.list(to).is_err() {
        return to.to_string();
    }
    let name = from
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(from);
    format!("{}/{name}", to.trim_end_matches('/'))
}

/// Runs one built-in command with `input` on its standard input. Gives its status and
/// what it wrote; `Err` for a command there is none of, or one that could not be done.
#[allow(clippy::result_unit_err)]
pub fn run_command(
    files: &mut dyn Files,
    args: &[String],
    input: &[u8],
) -> Result<(i32, Vec<u8>), ()> {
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
            let mut out = String::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    match chars.next() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some(other) => out.push(other),
                        None => out.push('\\'),
                    }
                } else {
                    out.push(c);
                }
            }
            Ok((0, out.into_bytes()))
        }
        "mkdir" => {
            let (chosen, paths) = choices(args, "p")?;
            if paths.is_empty() {
                return Err(());
            }
            let parents = chosen.contains(&'p');
            let mut status = 0;
            for path in paths {
                if parents {
                    // Each folder on the way, those that are there already left be.
                    let ends = path.match_indices('/').map(|m| m.0).chain([path.len()]);
                    for end in ends.filter(|&end| end > 0) {
                        let part = &path[..end];
                        if files.list(part).is_err() && files.make_folder(part).is_err() {
                            status = 1;
                        }
                    }
                } else if files.make_folder(path).is_err() {
                    status = 1;
                }
            }
            Ok((status, Vec::new()))
        }
        "rm" => {
            let (chosen, paths) = choices(args, "rf")?;
            if paths.is_empty() {
                return Err(());
            }
            let mut status = 0;
            for path in paths {
                let gone = if chosen.contains(&'r') {
                    remove_all(files, path, 0)
                } else {
                    files.remove(path)
                };
                if gone.is_err() && !chosen.contains(&'f') {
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
                files.touch(p)?;
            }
            Ok((0, Vec::new()))
        }
        "cp" => {
            if args.len() != 3 {
                return Err(());
            }
            let data = files.read(&args[1])?;
            let to = landing(files, &args[1], &args[2]);
            files.write(&to, &data)?;
            Ok((0, Vec::new()))
        }
        "mv" => {
            if args.len() != 3 {
                return Err(());
            }
            let to = landing(files, &args[1], &args[2]);
            if files.rename(&args[1], &to).is_ok() {
                return Ok((0, Vec::new()));
            }
            let data = files.read(&args[1])?;
            files.write(&to, &data)?;
            files.remove(&args[1])?;
            Ok((0, Vec::new()))
        }
        "ls" => {
            let (chosen, paths) = choices(args, "al1")?;
            let mut paths = paths.to_vec();
            if paths.is_empty() {
                paths.push("/".to_string());
            }
            // A file is listed as itself, under the folder it is in.
            let mut names = Vec::new();
            let folders = paths.iter().filter(|p| files.list(p).is_ok()).count();
            for path in &paths {
                match files.list(path) {
                    Ok(listed) => {
                        if paths.len() > 1 && folders > 0 {
                            names.push((String::new(), format!("{path}:")));
                        }
                        let under = path.trim_end_matches('/');
                        for name in to_string(&listed).lines() {
                            names.push((format!("{under}/{name}"), name.to_string()));
                        }
                    }
                    Err(()) => {
                        files.read(path)?;
                        names.push((path.clone(), path.clone()));
                    }
                }
            }
            let mut out = String::new();
            for (path, name) in &names {
                // As on any such system, names that begin with a dot are not shown.
                let inside = !path.is_empty() && path.ends_with(&format!("/{name}"));
                if inside && name.starts_with('.') && !chosen.contains(&'a') {
                    continue;
                }
                if chosen.contains(&'l') {
                    let size = match name.ends_with('/') {
                        true => "-".to_string(),
                        false => files
                            .read(path)
                            .map_or("?".to_string(), |data| data.len().to_string()),
                    };
                    out.push_str(&format!("{size:>8}  "));
                }
                out.push_str(name);
                out.push('\n');
            }
            Ok((0, out.into_bytes()))
        }
        "cat" => {
            let mut out = Vec::new();
            if args.len() == 1 {
                out.extend_from_slice(input);
            } else {
                for p in &args[1..] {
                    out.extend_from_slice(&files.read(p)?);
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
                files.read(&args[file_index])?
            } else {
                input.to_vec()
            };
            let count = match mode {
                'c' => data.len() as u64,
                'w' => String::from_utf8_lossy(&data).split_whitespace().count() as u64,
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
            } else if let Some(flag) = args.get(1).and_then(|a| a.strip_prefix('-')) {
                n = flag
                    .strip_prefix('n')
                    .unwrap_or(flag)
                    .parse()
                    .map_err(|_| ())?;
                file_index = 2;
            }
            let data = if args.len() > file_index {
                files.read(&args[file_index])?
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
            let (chosen, rest) = choices(args, "qiv")?;
            let (quiet, any_case) = (chosen.contains(&'q'), chosen.contains(&'i'));
            let pattern = rest.first().ok_or(())?;
            let pattern = match any_case {
                true => pattern.to_lowercase(),
                false => pattern.clone(),
            };
            let file_index = args.len() - rest.len() + 1;
            let data = if args.len() > file_index {
                files.read(&args[file_index])?
            } else {
                input.to_vec()
            };
            let mut out = Vec::new();
            let mut found = false;
            for line in lines(&data) {
                let mut text = to_string(line);
                if any_case {
                    text = text.to_lowercase();
                }
                if text.contains(&pattern) != chosen.contains(&'v') {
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
            let backwards = args.get(1).map(String::as_str) == Some("-r");
            let mut args = args.to_vec();
            if backwards {
                args.remove(1);
            }
            let data = input_or_file(files, &args, input)?;
            let mut all: Vec<Vec<u8>> = lines(&data).into_iter().map(|l| l.to_vec()).collect();
            all.sort();
            if backwards {
                all.reverse();
            }
            let mut out = Vec::new();
            for line in all {
                out.extend_from_slice(&line);
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "uniq" => {
            let data = input_or_file(files, args, input)?;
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
            let data = input_or_file(files, args, input)?;
            let mut out = Vec::new();
            for line in lines(&data) {
                let turned: String = to_string(line).chars().rev().collect();
                out.extend_from_slice(turned.as_bytes());
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "tr" => {
            let from = args.get(1).ok_or(())?;
            let to = args.get(2).ok_or(())?;
            let from: Vec<char> = from.chars().collect();
            let to: Vec<char> = to.chars().collect();
            let (false, Some(&last)) = (from.is_empty(), to.last()) else {
                return Err(());
            };
            let file_index = 3;
            let data = if args.len() > file_index {
                files.read(&args[file_index])?
            } else {
                input.to_vec()
            };
            let out: String = to_string(&data)
                .chars()
                .map(|c| match from.iter().position(|&f| f == c) {
                    Some(at) => to.get(at).copied().unwrap_or(last),
                    None => c,
                })
                .collect();
            Ok((0, out.into_bytes()))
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
                files.read(&args[index])?
            } else {
                input.to_vec()
            };
            let mut out = Vec::new();
            for line in lines(&data) {
                let taken: String = to_string(line).chars().take(count).collect();
                out.extend_from_slice(taken.as_bytes());
                out.push(b'\n');
            }
            Ok((0, out))
        }
        "seq" => {
            let a: i64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
            let b: i64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(a);
            let step: i64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
            if step == 0 {
                return Err(());
            }
            let mut out = Vec::new();
            let mut n = a;
            let mut guard = 0;
            while (step > 0 && n <= b) || (step < 0 && n >= b) {
                out.extend_from_slice(format!("{n}\n").as_bytes());
                let Some(next) = n.checked_add(step) else {
                    break;
                };
                n = next;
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
            files.write(path, &data)?;
            Ok((0, data))
        }
        "ed" => {
            let path = args.get(1).ok_or(())?;
            let mut doc: Vec<String> = match files.read(path) {
                Ok(data) => lines(&data).into_iter().map(to_string).collect(),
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
                        files.write(path, out.as_bytes())?;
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
