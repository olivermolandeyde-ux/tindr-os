// SPDX-License-Identifier: Apache-2.0
//! A shell session in one process: pipes are buffers, and there is a folder one stands
//! in. Nothing above the root given at the start can be reached.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::{Files, run_command, set_var};

mod lex;
use lex::{Op, Token, Word, lex};

/// The most a command may write before the rest is left out.
const MOST: usize = 64 * 1024;
/// The most a variable may hold.
const LONGEST_VALUE: usize = 4096;
/// How many lines `history` holds.
const REMEMBERED: usize = 100;

/// What a terminal keeps between its lines.
#[derive(Debug)]
pub struct Session {
    vars: Vec<(String, String)>,
    last: i32,
    /// The folder that is all there is, such as `/home`.
    root: String,
    /// Where one stands: the root or below it.
    at: String,
    /// Who the prompt says is typing.
    name: String,
    /// Where one stood before the last `cd`.
    before: String,
    /// The lines typed, the oldest first.
    typed: Vec<String>,
    /// The screen is to be cleared before the next that is said.
    clearing: bool,
}

/// The name before one is chosen, the machine's name, and the file the chosen name is
/// kept in, in the root.
const NAME: &str = "bruker";
const HOST: &str = "zelqa";
const NAME_FILE: &str = ".navn";
const LONGEST_NAME: usize = 24;

/// Whether `name` can stand in a prompt.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= LONGEST_NAME
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

/// `path` as seen from `at`, with `.` and `..` worked out, and never above `root`.
fn resolve(root: &str, at: &str, path: &str) -> String {
    let inner = at.strip_prefix(root).unwrap_or("");
    // `~` and a leading slash both mean the root: it is all the user has.
    let (start, rest) = match path.strip_prefix('~').or_else(|| path.strip_prefix(root)) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => ("", rest),
        _ if path.starts_with('/') => ("", path),
        _ => (inner, path),
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in start.split('/').chain(rest.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let mut out = String::from(root);
    for part in parts {
        out.push('/');
        out.push_str(part);
    }
    out
}

/// The machine's files with the paths of a session.
struct Rooted<'a> {
    files: &'a mut dyn Files,
    root: &'a str,
    at: &'a str,
}

impl Rooted<'_> {
    /// The full path; no name at all is never the folder one stands in.
    fn path(&self, path: &str) -> Result<String, ()> {
        match path.is_empty() {
            true => Err(()),
            false => Ok(resolve(self.root, self.at, path)),
        }
    }

    /// The full path of a file. `name/` says a folder is meant, and is never a file.
    fn file(&mut self, path: &str) -> Result<String, ()> {
        let full = self.path(path)?;
        match path.ends_with('/') && self.files.list(&full).is_err() {
            true => Err(()),
            false => Ok(full),
        }
    }
}

impl Files for Rooted<'_> {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        let path = self.file(path)?;
        self.files.read(&path)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), ()> {
        let path = self.file(path)?;
        self.files.write(&path, data)
    }
    fn touch(&mut self, path: &str) -> Result<(), ()> {
        let path = self.file(path)?;
        self.files.touch(&path)
    }
    fn list(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        let path = self.path(path)?;
        self.files.list(&path)
    }
    fn make_folder(&mut self, path: &str) -> Result<(), ()> {
        let path = self.path(path)?;
        self.files.make_folder(&path)
    }
    fn remove(&mut self, path: &str) -> Result<(), ()> {
        let path = self.file(path)?;
        // The root itself is not the user's to take away.
        if path == self.root {
            return Err(());
        }
        self.files.remove(&path)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), ()> {
        let (from, to) = (self.path(from)?, self.path(to)?);
        if from == self.root {
            return Err(());
        }
        // A file moved onto itself stays; moved as a copy it would be lost.
        if from == to {
            return self.files.read(&from).map(drop);
        }
        self.files.rename(&from, &to)
    }
}

/// The commands there are, for `help`.
const HELP: &str = "navn whoami history cd pwd ls cat echo printf cp mv rm mkdir touch head tail wc grep \
sort uniq rev tr cut seq tee ed true false klar clear\n";

/// A word with its backslashes taken out.
fn bare(word: &str) -> String {
    let mut out = String::new();
    let mut hidden = false;
    for c in word.chars() {
        if c == '\\' && !hidden {
            hidden = true;
            continue;
        }
        hidden = false;
        out.push(c);
    }
    out
}

/// A name with a backslash before each letter the shell would take as something else.
fn quoted(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if " '\"\\$|;&<>*?#()".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Adds what a command said to what the terminal is given. A file may hold anything, and
/// the terminal takes control characters as signals: only line breaks get through, and a
/// tab as spaces.
fn shown(said: &[u8], out: &mut Vec<u8>) {
    for &byte in said {
        match byte {
            b'\n' => out.push(byte),
            b'\t' => out.extend_from_slice(b"    "),
            0..0x20 | 0x7f => {}
            _ => out.push(byte),
        }
    }
}

/// The two signs of a pattern: any run of letters, and one letter.
const ANY: char = '\u{2}';
const ONE: char = '\u{3}';

/// Whether `name` fits `pattern`, where [`ANY`] stands for any run and [`ONE`] for one.
fn fits(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n, mut back) = (0, 0, None);
    while n < name.len() {
        match pattern.get(p) {
            Some(&ANY) => {
                back = Some((p, n));
                p += 1;
            }
            Some(&c) if c == ONE || c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => {
                let Some((star, from)) = back else {
                    return false;
                };
                p = star + 1;
                n = from + 1;
                back = Some((star, from + 1));
            }
        }
    }
    pattern[p..].iter().all(|&c| c == ANY)
}

/// What must have happened for the next command of a line to be run.
#[derive(Clone, Copy)]
enum After {
    Anything,
    Success,
    Failure,
}

/// One command of a line, with where it reads from and writes to.
#[derive(Default)]
struct Stage {
    args: Vec<String>,
    from: Option<String>,
    to: Option<(String, bool)>,
}

const SYNTAX: &str = "syntaksfeil";

/// The commands of the shell itself; the others are listed in [`HELP`].
const OWN: [&str; 6] = ["help", "hjelp", "exit", "rmdir", "export", "unset"];

/// Refuses a line that names a command there is none of.
fn known(parts: Vec<(After, Vec<Token>)>) -> Result<Vec<(After, Vec<Token>)>, String> {
    for (_, tokens) in &parts {
        let mut first = true;
        for token in tokens {
            match token {
                Token::Op(Op::Pipe) => first = true,
                Token::Word(word) if first && word.assigns().is_none() => {
                    first = false;
                    let name = word.text();
                    let there = OWN.contains(&name.as_str())
                        || HELP.split_whitespace().any(|known| known == name);
                    if !there && !word.missing {
                        return Err(format!("ukjent kommando: {name} (skriv hjelp)"));
                    }
                }
                _ => {}
            }
        }
    }
    Ok(parts)
}

/// Whether every choice written for `name` is one it has.
fn choices_known<'a>(name: &str, args: &'a [String]) -> Option<&'a String> {
    let letters = match name {
        "cp" | "rm" => "rf",
        "mv" => "f",
        "mkdir" => "p",
        "ls" => "al1htr",
        "grep" => "qivnr",
        "wc" => "lwc",
        "sort" => "rn",
        "tee" => "a",
        "tr" => "d",
        "cut" => "c",
        "head" | "tail" => "n0123456789",
        "echo" | "printf" | "seq" => return None,
        _ => "",
    };
    args.iter().skip(1).find(|a| {
        a.strip_prefix('-').is_some_and(|flags| {
            let numbered = name == "cut" && flags.starts_with('c');
            !flags.is_empty() && !numbered && !flags.chars().all(|c| letters.contains(c))
        })
    })
}

/// The commands of a line, parted by `;`, `&&` and `||`.
fn parts(tokens: Vec<Token>) -> Result<Vec<(After, Vec<Token>)>, String> {
    let mut out = Vec::new();
    let mut part = Vec::new();
    let mut after = After::Anything;
    for token in tokens {
        let then = match token {
            Token::Op(Op::Then) => After::Anything,
            Token::Op(Op::And) => After::Success,
            Token::Op(Op::Or) => After::Failure,
            other => {
                part.push(other);
                continue;
            }
        };
        if part.is_empty() {
            return Err(SYNTAX.to_string());
        }
        out.push((after, core::mem::take(&mut part)));
        after = then;
    }
    // A line may end with `;`, but not with what waits for a command.
    if !part.is_empty() {
        out.push((after, part));
    } else if !matches!(after, After::Anything) {
        return Err(SYNTAX.to_string());
    }
    Ok(out)
}

impl Session {
    pub fn new(root: &str) -> Self {
        let root = root.trim_end_matches('/');
        Session {
            vars: alloc::vec![
                ("HOME".to_string(), root.to_string()),
                ("PWD".to_string(), root.to_string()),
                ("OLDPWD".to_string(), root.to_string()),
            ],
            last: 0,
            root: root.to_string(),
            at: root.to_string(),
            before: root.to_string(),
            typed: Vec::new(),
            clearing: false,
            name: NAME.to_string(),
        }
    }

    /// Takes the name that was chosen before, if one was.
    pub fn load(&mut self, files: &mut dyn Files) {
        let path = format!("{}/{NAME_FILE}", self.root);
        if let Ok(data) = files.read(&path)
            && let Ok(text) = core::str::from_utf8(&data)
            && is_name(text.trim())
        {
            self.name = text.trim().to_string();
        }
    }

    /// What stands before what is typed: who, on which machine, and where, seen from
    /// the root.
    pub fn prompt(&self) -> String {
        let at = self.at.strip_prefix(&self.root).unwrap_or("");
        // A folder may have been given any name by another app.
        let at: String = at.chars().filter(|c| !c.is_control()).collect();
        format!("{}@{HOST}:~{at}$ ", self.name)
    }

    /// What Tab makes of `line`: the word at its end written out as far as it is
    /// certain, and the names to choose between when it is not.
    pub fn complete(&mut self, files: &mut dyn Files, line: &str) -> (String, Vec<String>) {
        let mut start = 0;
        let mut hidden = false;
        for (at, c) in line.char_indices() {
            if !hidden && matches!(c, ' ' | '|' | ';' | '&' | '<' | '>') {
                start = at + 1;
            }
            hidden = !hidden && c == '\\';
        }
        let (before, written_word) = line.split_at(start);
        let word = bare(written_word);
        let word = word.as_str();
        let command = before.trim_end().is_empty() || before.trim_end().ends_with(['|', ';', '&']);
        let cut = word.rfind('/').map_or(0, |at| at + 1);
        let (folder, begun) = word.split_at(cut);
        let mut found: Vec<String> = if command && folder.is_empty() {
            let known = HELP.split_whitespace().chain(["cd", "help", "hjelp"]);
            let mut all: Vec<String> = known.map(|n| format!("{n} ")).collect();
            all.sort();
            all.dedup();
            all
        } else {
            let at = if folder.is_empty() { "." } else { folder };
            let listed = files
                .list(&resolve(&self.root, &self.at, at))
                .unwrap_or_default();
            crate::to_string(&listed)
                .lines()
                .map(|n| match n.ends_with('/') {
                    true => n.to_string(),
                    false => format!("{n} "),
                })
                .collect()
        };
        found.retain(|n| {
            let hidden = n.starts_with('.') && !begun.starts_with('.');
            n.starts_with(begun) && !hidden && !n.chars().any(char::is_control)
        });
        let Some(first) = found.first() else {
            return (line.to_string(), Vec::new());
        };
        // As far as all of them agree.
        let mut same = first.len();
        for name in &found[1..] {
            let agree = first.char_indices().zip(name.chars());
            let end = agree
                .take_while(|((_, a), b)| a == b)
                .last()
                .map_or(0, |((at, a), _)| at + a.len_utf8());
            same = same.min(end);
        }
        // A space that ends a whole name is not part of it.
        let (name, space) = match first[..same].strip_suffix(' ') {
            Some(name) if found.len() == 1 => (name, " "),
            _ => (&first[..same], ""),
        };
        let written = format!("{before}{}{}{space}", quoted(folder), quoted(name));
        let choice = match found.len() > 1 && same <= begun.len() {
            true => found.iter().map(|n| n.trim_end().to_string()).collect(),
            false => Vec::new(),
        };
        (written, choice)
    }

    /// Runs one line, which may hold several commands, and gives what they have to say.
    pub fn line(&mut self, files: &mut dyn Files, line: &str) -> Vec<u8> {
        let line = line.trim();
        if !line.is_empty() {
            if self.typed.len() >= REMEMBERED {
                self.typed.remove(0);
            }
            self.typed.push(line.to_string());
        }
        // Read through once before anything is run, so that a line with a mistake or a
        // command there is none of does nothing at all: what follows may count on it.
        let parts = match lex(line, &self.vars, self.last)
            .and_then(parts)
            .and_then(known)
        {
            Ok(parts) => parts.len(),
            Err(why) => {
                self.last = 2;
                return format!("{why}\n").into_bytes();
            }
        };
        let mut out = Vec::new();
        for nr in 0..parts {
            // Each command is read when its turn comes, with the variables and the `$?`
            // there are then.
            let Ok(mut parts) = lex(line, &self.vars, self.last).and_then(self::parts) else {
                break;
            };
            if nr >= parts.len() {
                break;
            }
            let (after, command) = parts.swap_remove(nr);
            let wanted = match after {
                After::Anything => true,
                After::Success => self.last == 0,
                After::Failure => self.last != 0,
            };
            if !wanted {
                continue;
            }
            let said = self.command(files, command);
            while self.at != self.root && files.list(&self.at).is_err() {
                self.at = resolve(&self.root, &self.at, "..");
            }
            if core::mem::take(&mut self.clearing) {
                out.push(0x0c);
            }
            shown(&said, &mut out);
        }
        // As on a terminal, it is the end of a long answer that stays.
        if out.len() > MOST {
            let mut cut = out.len() - MOST;
            while cut < out.len() && out[cut] & 0xc0 == 0x80 {
                cut += 1;
            }
            let mut kept = "… begynnelsen er utelatt\n".as_bytes().to_vec();
            kept.extend_from_slice(&out[cut..]);
            out = kept;
        }
        out
    }

    /// The names a word stands for: itself, or those that fit its pattern. A pattern
    /// that nothing fits stays as it was written.
    fn expand(&self, files: &mut dyn Files, word: &Word) -> Vec<String> {
        let letters = &word.letters;
        // `~` written bare at the start, alone or before a slash, is the home folder.
        let home = letters.first() == Some(&('~', true))
            && matches!(letters.get(1), None | Some(('/', _)));
        let pattern: String = letters
            .iter()
            .skip(usize::from(home))
            .map(|&(c, bare)| match c {
                '*' if bare => ANY,
                '?' if bare => ONE,
                ANY | ONE => ' ',
                c => c,
            })
            .collect();
        let root = if home { self.root.as_str() } else { "" };
        let plain = || {
            let text: String = letters
                .iter()
                .skip(usize::from(home))
                .map(|l| l.0)
                .collect();
            alloc::vec![format!("{root}{text}")]
        };
        if !pattern.contains([ANY, ONE]) {
            return plain();
        }
        let pattern = format!("{root}{pattern}");
        let folders = pattern.ends_with('/');
        let pattern = pattern.trim_end_matches('/');
        let cut = pattern.rfind('/').map_or(0, |at| at + 1);
        let (folder, name) = pattern.split_at(cut);
        let at = if folder.is_empty() { "." } else { folder };
        let listed = files
            .list(&resolve(&self.root, &self.at, at))
            .unwrap_or_default();
        let name: Vec<char> = name.chars().collect();
        let hidden = name.first() == Some(&'.');
        let mut found: Vec<String> = crate::to_string(&listed)
            .lines()
            .filter(|n| !folders || n.ends_with('/'))
            .map(|n| n.trim_end_matches('/'))
            .filter(|n| hidden || !n.starts_with('.'))
            .filter(|n| fits(&name, &n.chars().collect::<Vec<_>>()))
            .map(|n| format!("{folder}{n}{}", if folders { "/" } else { "" }))
            .collect();
        found.sort();
        match found.is_empty() {
            true => plain(),
            false => found,
        }
    }

    /// The commands a pipe joins, with their words written out.
    fn stages(&self, files: &mut dyn Files, tokens: Vec<Token>) -> Result<Vec<Stage>, String> {
        let mut out = Vec::new();
        let mut stage = Stage::default();
        let mut tokens = tokens.into_iter();
        // A name with a hole in it may be far more than was meant: `$X/*` with no X is
        // everything there is.
        let hole =
            || "en variabel som ikke er satt står i et filnavn; ingenting er gjort".to_string();
        while let Some(token) = tokens.next() {
            match token {
                Token::Word(word) => {
                    let takes = stage.args.first().map_or("", String::as_str);
                    if word.missing && ["rm", "rmdir", "mv", "cp", "tee"].contains(&takes) {
                        return Err(hole());
                    }
                    if !word.letters.is_empty() || !word.missing {
                        stage.args.append(&mut self.expand(files, &word));
                    }
                }
                Token::Op(Op::Pipe) if !stage.args.is_empty() => {
                    out.push(core::mem::take(&mut stage));
                }
                Token::Op(op @ (Op::From | Op::To | Op::Append)) => {
                    let Some(Token::Word(word)) = tokens.next() else {
                        return Err(SYNTAX.to_string());
                    };
                    if word.missing {
                        return Err(hole());
                    }
                    let mut named = self.expand(files, &word);
                    let (1, Some(path)) = (named.len(), named.pop()) else {
                        return Err(format!("{}: passer på flere filer", word.text()));
                    };
                    match op {
                        Op::From => stage.from = Some(path),
                        _ => stage.to = Some((path, op == Op::Append)),
                    }
                }
                _ => return Err(SYNTAX.to_string()),
            }
        }
        if stage.args.is_empty() {
            return Err(SYNTAX.to_string());
        }
        out.push(stage);
        Ok(out)
    }

    fn command(&mut self, files: &mut dyn Files, tokens: Vec<Token>) -> Vec<u8> {
        if let Some(Token::Word(first)) = tokens.first()
            && let Some((name, from)) = first.assigns()
        {
            if tokens.len() > 1 {
                self.last = 2;
                return "bare én verdi: skriv NAVN=verdi alene, eller sett verdien i anførselstegn\n"
                    .as_bytes()
                    .to_vec();
            }
            let value: String = first.letters[from..].iter().map(|l| l.0).collect();
            if value.len() > LONGEST_VALUE {
                self.last = 1;
                return format!("{name}: verdien er for lang\n").into_bytes();
            }
            set_var(&mut self.vars, &name, value);
            self.last = 0;
            return Vec::new();
        }
        let stages = match self.stages(files, tokens) {
            Ok(stages) => stages,
            Err(why) => {
                self.last = 2;
                return format!("{why}\n").into_bytes();
            }
        };
        let mut piped = Vec::new();
        let count = stages.len();
        // Each part of a pipe stands for itself: where it goes and what it sets is gone
        // when it ends.
        let kept = (count > 1).then(|| (self.at.clone(), self.vars.clone(), self.before.clone()));
        for (i, stage) in stages.into_iter().enumerate() {
            match self.run(files, &stage, &piped) {
                Ok((status, out)) => {
                    self.last = status;
                    piped = out;
                }
                Err(why) => {
                    self.last = 1;
                    return why.into_bytes();
                }
            }
            if i + 1 == count && stage.to.is_some() {
                piped.clear();
            }
        }
        if let Some((at, vars, before)) = kept {
            (self.at, self.vars, self.before) = (at, vars, before);
        }
        piped
    }

    fn run(
        &mut self,
        files: &mut dyn Files,
        stage: &Stage,
        piped: &[u8],
    ) -> Result<(i32, Vec<u8>), String> {
        let name = stage.args.first().map_or("", String::as_str);
        let arg = stage.args.get(1).map(String::as_str);
        match name {
            "cd" => {
                let to = match arg {
                    Some("-") => self.before.clone(),
                    _ => resolve(&self.root, &self.at, arg.unwrap_or("~")),
                };
                if files.list(&to).is_err() {
                    return Err(format!("cd: ingen mappe som heter {}\n", arg.unwrap_or("")));
                }
                self.before = core::mem::replace(&mut self.at, to);
                set_var(&mut self.vars, "PWD", self.at.clone());
                set_var(&mut self.vars, "OLDPWD", self.before.clone());
                return Ok((0, Vec::new()));
            }
            "pwd" => return Ok((0, format!("{}\n", self.at).into_bytes())),
            "whoami" => return Ok((0, format!("{}\n", self.name).into_bytes())),
            // `navn Ola` chooses what the prompt says, and it is remembered.
            "navn" => {
                let Some(name) = arg.filter(|_| stage.args.len() == 2) else {
                    return Ok((0, format!("{}\n", self.name).into_bytes()));
                };
                if !is_name(name) {
                    return Err("navn: bare bokstaver, tall, - og _, høyst 24\n".to_string());
                }
                let path = format!("{}/{NAME_FILE}", self.root);
                files
                    .write(&path, name.as_bytes())
                    .map_err(|()| "navn: kunne ikke lagres\n".to_string())?;
                self.name = name.to_string();
                return Ok((0, Vec::new()));
            }
            "help" | "hjelp" => return Ok((0, HELP.as_bytes().to_vec())),
            // The terminal clears its screen when it meets a form feed.
            "clear" | "klar" => {
                self.clearing = true;
                return Ok((0, Vec::new()));
            }
            "history" => {
                let lines = self.typed.iter().enumerate();
                let said: String = lines.map(|(i, l)| format!("{:>4}  {l}\n", i + 1)).collect();
                return Ok((0, said.into_bytes()));
            }
            "rm" => {
                for path in stage.args.iter().skip(1).filter(|a| !a.starts_with('-')) {
                    if !path.is_empty() && resolve(&self.root, &self.at, path) == self.root {
                        return Err("rm: hjemmemappa kan ikke fjernes\n".to_string());
                    }
                    let last = path.trim_end_matches('/').rsplit('/').next();
                    if matches!(last, Some("." | "..")) {
                        return Err(format!("rm: {path}: . og .. kan ikke fjernes\n"));
                    }
                    let deep = stage
                        .args
                        .iter()
                        .any(|a| a.starts_with('-') && a.contains('r'));
                    let full = resolve(&self.root, &self.at, path);
                    if !deep && !path.is_empty() && files.list(&full).is_ok() {
                        return Err(format!("rm: {path} er en mappe (bruk -r eller rmdir)\n"));
                    }
                }
            }
            "cp" => {
                let mut paths = stage.args.iter().skip(1).filter(|a| !a.starts_with('-'));
                if let (Some(from), Some(to)) = (paths.next(), paths.next()) {
                    let from = resolve(&self.root, &self.at, from);
                    let to = resolve(&self.root, &self.at, to);
                    if files.list(&from).is_ok()
                        && format!("{to}/").starts_with(&format!("{from}/"))
                    {
                        return Err("cp: en mappe kan ikke kopieres inn i seg selv\n".to_string());
                    }
                }
            }
            "ed" if stage.from.is_none() && piped.is_empty() => {
                return Err(
                    "ed tar kommandoene gjennom et rør; bruk Editor for å skrive\n".to_string(),
                );
            }
            "export" => {
                for word in &stage.args[1..] {
                    let Some((name, value)) = word.split_once('=') else {
                        continue;
                    };
                    if !crate::valid_var_name(name) || value.len() > LONGEST_VALUE {
                        return Err(format!("export: {name} kan ikke settes\n"));
                    }
                    set_var(&mut self.vars, name, value.to_string());
                }
                return Ok((0, Vec::new()));
            }
            "unset" => {
                self.vars.retain(|v| !stage.args[1..].contains(&v.0));
                return Ok((0, Vec::new()));
            }
            "rmdir" => {
                for path in &stage.args[1..] {
                    let full = resolve(&self.root, &self.at, path);
                    let empty = files.list(&full).is_ok_and(|l| l.is_empty());
                    if path.is_empty()
                        || full == self.root
                        || !empty
                        || files.remove(&full).is_err()
                    {
                        return Err(format!("rmdir: {path} er ikke en tom mappe\n"));
                    }
                }
                return Ok((0, Vec::new()));
            }
            "exit" => return Err("lukk vinduet for å avslutte\n".to_string()),
            _ => {}
        }
        let mut files = Rooted {
            files,
            root: &self.root,
            at: &self.at,
        };
        let input = match &stage.from {
            Some(path) => files
                .read(path)
                .map_err(|()| format!("kan ikke lese {path}\n"))?,
            None => piped.to_vec(),
        };
        // `ls` on its own lists where one stands.
        let mut args = stage.args.clone();
        if name == "ls" && args.iter().skip(1).all(|a| a.starts_with('-')) {
            args.push(".".to_string());
        }
        let (status, mut out) = run_command(&mut files, &args, &input).map_err(|()| {
            if HELP.split_whitespace().any(|known| known == name) {
                // Say which file is not there, or which choice is not known.
                let asked = args.iter().skip(1);
                if ["cat", "head", "tail", "sort", "uniq", "rev", "wc", "grep"].contains(&name)
                    && let Some(folder) = args
                        .iter()
                        .skip(1)
                        .find(|a| !a.starts_with('-') && files.list(a).is_ok())
                    && !(name == "grep"
                        && args.iter().any(|a| a.starts_with('-') && a.contains('r')))
                {
                    format!("{name}: {folder} er en mappe\n")
                } else if ["cat", "head", "tail", "sort", "uniq", "rev", "wc"].contains(&name)
                    && let Some(missing) = asked
                        .filter(|a| !a.starts_with('-') && a.parse::<usize>().is_err())
                        .find(|a| files.read(a).is_err())
                {
                    format!("{name}: kan ikke lese {missing}\n")
                } else if let Some(flag) = choices_known(name, &args) {
                    format!("{name}: valget {flag} støttes ikke\n")
                } else {
                    format!("{name}: kunne ikke gjøres\n")
                }
            } else {
                format!("ukjent kommando: {name} (skriv hjelp)\n")
            }
        })?;
        // A command that only says so in its status is silent; a person has to be told.
        // `false` and `grep` answer a question that way.
        if status != 0 && out.is_empty() && !["false", "grep"].contains(&name) {
            return Err(format!("{name}: kunne ikke gjøres\n"));
        }
        if let Some((path, append)) = &stage.to {
            if *append && let Ok(mut before) = files.read(path) {
                before.append(&mut out);
                out = before;
            }
            files
                .write(path, &out)
                .map_err(|()| format!("kan ikke skrive {path}\n"))?;
        }
        Ok((status, out))
    }
}

#[cfg(test)]
mod tests;
