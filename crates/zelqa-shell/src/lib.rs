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
        if c == '\\' && i + 1 < chars.len() {
            cur.push(chars[i + 1]);
            has = true;
            i += 2;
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

/// `\n`, `\t` and `\\` written out as what they stand for.
fn escaped(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// What each of the files holds, with its name; what came in, unnamed, when none is named.
#[allow(clippy::type_complexity)]
fn each(
    files: &mut dyn Files,
    paths: &[String],
    input: &[u8],
) -> Result<Vec<(String, Vec<u8>)>, ()> {
    if paths.is_empty() {
        return Ok(alloc::vec![(String::new(), input.to_vec())]);
    }
    let read = paths.iter().map(|p| Ok((p.clone(), files.read(p)?)));
    read.collect()
}

/// Every file at or below `path`.
fn below(files: &mut dyn Files, path: &str, out: &mut Vec<String>, deep: u32) {
    match files.list(path) {
        Ok(listed) if deep < 32 => {
            for name in to_string(&listed).lines() {
                let inside = format!(
                    "{}/{}",
                    path.trim_end_matches('/'),
                    name.trim_end_matches('/')
                );
                below(files, &inside, out, deep + 1);
            }
        }
        _ => out.push(path.to_string()),
    }
}

/// Copies a folder and all in it.
fn copy_all(files: &mut dyn Files, from: &str, to: &str, deep: u32) -> Result<(), ()> {
    // A folder copied into itself would never end.
    let inside = format!("{}/", from.trim_end_matches('/'));
    if deep >= 32 || (deep == 0 && (to == from || to.starts_with(&inside))) {
        return Err(());
    }
    let listed = files.list(from)?;
    if files.list(to).is_err() {
        files.make_folder(to)?;
    }
    for name in to_string(&listed).lines() {
        let (name, folder) = (name.trim_end_matches('/'), name.ends_with('/'));
        let (from, to) = (format!("{from}/{name}"), format!("{to}/{name}"));
        if folder {
            copy_all(files, &from, &to, deep + 1)?;
        } else {
            let data = files.read(&from)?;
            files.write(&to, &data)?;
        }
    }
    Ok(())
}

/// The letters `tr` is given, with `a-z` written out.
fn ranges(set: &str) -> Result<Vec<char>, ()> {
    let letters: Vec<char> = set.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < letters.len() {
        if i + 2 < letters.len() && letters[i + 1] == '-' {
            let (a, b) = (letters[i], letters[i + 2]);
            if a > b || u32::from(b) - u32::from(a) > 256 {
                return Err(());
            }
            out.extend(a..=b);
            i += 3;
        } else {
            out.push(letters[i]);
            i += 1;
        }
    }
    Ok(out)
}

/// What is copied or moved, and where to. Several need a folder to go into, and so does
/// a name that ends with a slash.
fn sources<'a>(
    files: &mut dyn Files,
    paths: &'a [String],
) -> Result<(&'a [String], &'a String), ()> {
    let (to, from) = paths.split_last().ok_or(())?;
    let folder = files.list(to).is_ok();
    if from.is_empty() || ((from.len() > 1 || to.ends_with('/')) && !folder) {
        return Err(());
    }
    // A file is not a folder because its name is written as one.
    if from
        .iter()
        .any(|f| f.ends_with('/') && files.list(f).is_err())
    {
        return Err(());
    }
    Ok((from, to))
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
            let mut newline = true;
            let mut escapes = false;
            let mut rest = &args[1..];
            while let Some(flag) = rest.first().map(String::as_str) {
                match flag {
                    "-n" => newline = false,
                    "-e" => escapes = true,
                    _ => break,
                }
                rest = &rest[1..];
            }
            let mut out = rest.join(" ");
            if escapes {
                out = escaped(&out);
            }
            if newline {
                out.push('\n');
            }
            Ok((0, out.into_bytes()))
        }
        "printf" => {
            let format = escaped(args.get(1).map_or("", String::as_str));
            let mut given = args.iter().skip(2);
            let mut out = String::new();
            // The format is used again for as long as there are words left for it.
            loop {
                let before = given.len();
                let mut chars = format.chars();
                while let Some(c) = chars.next() {
                    if c != '%' {
                        out.push(c);
                        continue;
                    }
                    match chars.next() {
                        Some('%') => out.push('%'),
                        Some('s') => out.push_str(given.next().map_or("", String::as_str)),
                        Some('d') => {
                            let word = given.next().map_or("0", String::as_str);
                            let number: i64 = word.parse().map_err(drop)?;
                            out.push_str(&number.to_string());
                        }
                        _ => return Err(()),
                    }
                }
                if given.len() == 0 || given.len() == before || out.len() > 65536 {
                    break;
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
            let (_, paths) = choices(args, "")?;
            if paths.is_empty() {
                return Err(());
            }
            for p in paths {
                files.touch(p)?;
            }
            Ok((0, Vec::new()))
        }
        "cp" => {
            let (chosen, paths) = choices(args, "rf")?;
            let (sources, to) = sources(files, paths)?;
            for from in sources {
                let to = landing(files, from, to);
                if files.list(from).is_ok() {
                    if !chosen.contains(&'r') {
                        return Err(());
                    }
                    copy_all(files, from, &to, 0)?;
                } else {
                    let data = files.read(from)?;
                    files.write(&to, &data)?;
                }
            }
            Ok((0, Vec::new()))
        }
        "mv" => {
            let (_, paths) = choices(args, "f")?;
            let (sources, to) = sources(files, paths)?;
            for from in sources {
                let to = landing(files, from, to);
                if files.rename(from, &to).is_ok() {
                    continue;
                }
                let data = files.read(from)?;
                files.write(&to, &data)?;
                files.remove(from)?;
            }
            Ok((0, Vec::new()))
        }
        "ls" => {
            let (chosen, paths) = choices(args, "al1htr")?;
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
            // The file system keeps no times, so `-t` has nothing to order by.
            if chosen.contains(&'r') {
                names.reverse();
            }
            let mut out = String::new();
            for (path, name) in &names {
                // The line that names a folder has no size of its own.
                if path.is_empty() {
                    out.push_str(name);
                    out.push('\n');
                    continue;
                }
                // As on any such system, names that begin with a dot are not shown.
                let inside = !path.is_empty() && path.ends_with(&format!("/{name}"));
                if inside && name.starts_with('.') && !chosen.contains(&'a') {
                    continue;
                }
                if chosen.contains(&'l') {
                    let size = match name.ends_with('/') {
                        true => "-".to_string(),
                        false => files.read(path).map_or("?".to_string(), |data| {
                            match chosen.contains(&'h') {
                                true if data.len() >= 1024 => {
                                    format!("{}K", data.len().div_ceil(1024))
                                }
                                _ => data.len().to_string(),
                            }
                        }),
                    };
                    out.push_str(&format!("{size:>8}  "));
                }
                out.push_str(name);
                out.push('\n');
            }
            Ok((0, out.into_bytes()))
        }
        "cat" => {
            let (_, paths) = choices(args, "")?;
            let mut out = Vec::new();
            for (_, data) in each(files, paths, input)? {
                out.extend_from_slice(&data);
            }
            Ok((0, out))
        }
        "wc" => {
            let (chosen, paths) = choices(args, "lwc")?;
            let mut out = String::new();
            for (name, data) in each(files, paths, input)? {
                let counts = [
                    ('l', lines(&data).len()),
                    (
                        'w',
                        String::from_utf8_lossy(&data).split_whitespace().count(),
                    ),
                    ('c', data.len()),
                ];
                let wanted: Vec<String> = counts
                    .iter()
                    .filter(|c| chosen.is_empty() || chosen.contains(&c.0))
                    .map(|c| c.1.to_string())
                    .collect();
                out.push_str(&wanted.join(" "));
                // A name is said when it is not plain which file is meant.
                if !name.is_empty() && (paths.len() > 1 || chosen.is_empty()) {
                    out.push(' ');
                    out.push_str(&name);
                }
                out.push('\n');
            }
            Ok((0, out.into_bytes()))
        }
        "head" | "tail" => {
            let mut n = 10usize;
            let mut rest = &args[1..];
            if rest.first().map(String::as_str) == Some("-n") {
                n = rest.get(1).and_then(|s| s.parse().ok()).ok_or(())?;
                rest = &rest[2..];
            } else if let Some(flag) = rest.first().and_then(|a| a.strip_prefix('-')) {
                n = flag
                    .strip_prefix('n')
                    .unwrap_or(flag)
                    .parse()
                    .map_err(|_| ())?;
                rest = &rest[1..];
            }
            let mut out = Vec::new();
            for (i, (name, data)) in each(files, rest, input)?.iter().enumerate() {
                if rest.len() > 1 {
                    let gap = if i > 0 { "\n" } else { "" };
                    out.extend_from_slice(format!("{gap}==> {name} <==\n").as_bytes());
                }
                let all = lines(data);
                let take = n.min(all.len());
                let chosen = if cmd == "head" {
                    &all[..take]
                } else {
                    &all[all.len() - take..]
                };
                for line in chosen {
                    out.extend_from_slice(line);
                    out.push(b'\n');
                }
            }
            Ok((0, out))
        }
        "grep" => {
            let (chosen, rest) = choices(args, "qivnr")?;
            let any_case = chosen.contains(&'i');
            let pattern = rest.first().ok_or(())?;
            let mut pattern = pattern.as_str();
            let from_start = pattern.starts_with('^');
            pattern = pattern.strip_prefix('^').unwrap_or(pattern);
            let to_end = pattern.ends_with('$');
            pattern = pattern.strip_suffix('$').unwrap_or(pattern);
            if pattern.contains(['*', '[', ']', '\\']) {
                return Err(());
            }
            let pattern = match any_case {
                true => pattern.to_lowercase(),
                false => pattern.to_string(),
            };
            let mut paths = rest[1..].to_vec();
            if chosen.contains(&'r') {
                if paths.is_empty() {
                    paths.push(".".to_string());
                }
                let mut all = Vec::new();
                for path in &paths {
                    below(files, path, &mut all, 0);
                }
                paths = all;
            }
            let named = paths.len() > 1 || chosen.contains(&'r');
            let mut out = Vec::new();
            let mut found = false;
            for (name, data) in each(files, &paths, input)? {
                for (number, line) in lines(&data).into_iter().enumerate() {
                    let mut text = to_string(line);
                    if any_case {
                        text = text.to_lowercase();
                    }
                    let matches = match (from_start, to_end) {
                        (true, true) => text == pattern,
                        (true, false) => text.starts_with(&pattern),
                        (false, true) => text.ends_with(&pattern),
                        (false, false) => text.contains(&pattern),
                    };
                    if matches != chosen.contains(&'v') {
                        found = true;
                        if chosen.contains(&'q') {
                            continue;
                        }
                        if named {
                            out.extend_from_slice(format!("{name}:").as_bytes());
                        }
                        if chosen.contains(&'n') {
                            out.extend_from_slice(format!("{}:", number + 1).as_bytes());
                        }
                        out.extend_from_slice(line);
                        out.push(b'\n');
                    }
                }
            }
            Ok((i32::from(!found), out))
        }
        "sort" => {
            let (chosen, paths) = choices(args, "rn")?;
            let mut all: Vec<Vec<u8>> = Vec::new();
            for (_, data) in each(files, paths, input)? {
                all.extend(lines(&data).into_iter().map(|l| l.to_vec()));
            }
            all.sort();
            if chosen.contains(&'n') {
                // A line that begins with no number counts as 0.
                all.sort_by_key(|line| {
                    let text = to_string(line);
                    let text = text.trim_start();
                    let end = text
                        .char_indices()
                        .find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && c == '-')))
                        .map_or(text.len(), |c| c.0);
                    text[..end].parse::<i64>().unwrap_or(0)
                });
            }
            if chosen.contains(&'r') {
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
            let (_, paths) = choices(args, "")?;
            let mut out = Vec::new();
            for (_, data) in each(files, paths, input)? {
                let mut prev: Option<&[u8]> = None;
                for line in lines(&data) {
                    if prev != Some(line) {
                        out.extend_from_slice(line);
                        out.push(b'\n');
                    }
                    prev = Some(line);
                }
            }
            Ok((0, out))
        }
        "rev" => {
            let (_, paths) = choices(args, "")?;
            let mut out = Vec::new();
            for (_, data) in each(files, paths, input)? {
                for line in lines(&data) {
                    let turned: String = to_string(line).chars().rev().collect();
                    out.extend_from_slice(turned.as_bytes());
                    out.push(b'\n');
                }
            }
            Ok((0, out))
        }
        "tr" => {
            let (chosen, rest) = choices(args, "d")?;
            let delete = chosen.contains(&'d');
            let from = ranges(rest.first().ok_or(())?)?;
            let to = match delete {
                true => Vec::new(),
                false => ranges(rest.get(1).ok_or(())?)?,
            };
            let used = if delete { 1 } else { 2 };
            if from.is_empty() || (!delete && to.is_empty()) {
                return Err(());
            }
            let mut out = String::new();
            for (_, data) in each(files, &rest[used..], input)? {
                for c in to_string(&data).chars() {
                    match from.iter().position(|&f| f == c) {
                        Some(_) if delete => {}
                        Some(at) => out.push(to.get(at).or(to.last()).copied().ok_or(())?),
                        None => out.push(c),
                    }
                }
            }
            Ok((0, out.into_bytes()))
        }
        "cut" => {
            // `-c 3`, `-c 2-4`, `-c -4` and `-c 2-`: letters, counted from 1.
            let flag = args.get(1).and_then(|a| a.strip_prefix("-c")).ok_or(())?;
            let (list, rest) = match flag.is_empty() {
                true => (args.get(2).ok_or(())?.as_str(), 3),
                false => (flag, 2),
            };
            let number = |text: &str, or: usize| match text {
                "" => Ok(or),
                text => text.parse::<usize>().map_err(drop),
            };
            let (first, last) = match list.split_once('-') {
                Some((a, b)) => (number(a, 1)?, number(b, usize::MAX)?),
                None => {
                    let only = list.parse::<usize>().map_err(drop)?;
                    (only, only)
                }
            };
            if first == 0 || last < first {
                return Err(());
            }
            let mut out = Vec::new();
            for (_, data) in each(files, &args[rest..], input)? {
                for line in lines(&data) {
                    let taken: String = to_string(line)
                        .chars()
                        .skip(first - 1)
                        .take((last - first).saturating_add(1))
                        .collect();
                    out.extend_from_slice(taken.as_bytes());
                    out.push(b'\n');
                }
            }
            Ok((0, out))
        }
        "seq" => {
            // `seq LAST`, `seq FIRST LAST` or `seq FIRST STEP LAST`.
            let mut numbers = Vec::new();
            for arg in &args[1..] {
                numbers.push(arg.parse::<i64>().map_err(drop)?);
            }
            let (a, step, b) = match numbers[..] {
                [b] => (1, 1, b),
                [a, b] => (a, 1, b),
                [a, step, b] => (a, step, b),
                _ => return Err(()),
            };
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
            let (chosen, paths) = choices(args, "a")?;
            if paths.is_empty() {
                return Err(());
            }
            for path in paths {
                let mut data = match chosen.contains(&'a') {
                    true => files.read(path).unwrap_or_default(),
                    false => Vec::new(),
                };
                data.extend_from_slice(input);
                files.write(path, &data)?;
            }
            Ok((0, input.to_vec()))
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
