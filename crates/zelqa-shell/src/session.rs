// SPDX-License-Identifier: Apache-2.0
//! A shell session in one process: pipes are buffers, and there is a folder one stands
//! in. Nothing above the root given at the start can be reached.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::{Files, assignment_line, run_command, set_var, tokenize};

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
    fn path(&self, path: &str) -> String {
        resolve(self.root, self.at, path)
    }
}

impl Files for Rooted<'_> {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        let path = self.path(path);
        self.files.read(&path)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), ()> {
        let path = self.path(path);
        self.files.write(&path, data)
    }
    fn touch(&mut self, path: &str) -> Result<(), ()> {
        let path = self.path(path);
        self.files.touch(&path)
    }
    fn list(&mut self, path: &str) -> Result<Vec<u8>, ()> {
        let path = self.path(path);
        self.files.list(&path)
    }
    fn make_folder(&mut self, path: &str) -> Result<(), ()> {
        let path = self.path(path);
        self.files.make_folder(&path)
    }
    fn remove(&mut self, path: &str) -> Result<(), ()> {
        let path = self.path(path);
        // The root itself is not the user's to take away.
        if path == self.root {
            return Err(());
        }
        self.files.remove(&path)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), ()> {
        let (from, to) = (self.path(from), self.path(to));
        if from == self.root {
            return Err(());
        }
        self.files.rename(&from, &to)
    }
}

/// The commands there are, for `help`.
const HELP: &str = "navn whoami history cd pwd ls cat echo printf cp mv rm mkdir touch head tail wc grep \
sort uniq rev tr cut seq tee ed true false klar clear\n";

/// What must have happened for the next command of a line to be run.
#[derive(Clone, Copy)]
enum After {
    Anything,
    Success,
    Failure,
}

/// The commands of a line, parted by `;`, `&&` and `||` outside quotes. `Err` says
/// what stands in the line that this shell does not know.
fn commands(line: &str) -> Result<Vec<(After, &str)>, &'static str> {
    let mut out = Vec::new();
    let mut quote = None;
    let mut start = 0;
    let mut after = After::Anything;
    let mut chars = line.char_indices().peekable();
    let mut before = ' ';
    let mut end = line.len();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|n| n.1);
        let previous = core::mem::replace(&mut before, c);
        if quote != Some('\'') && c == '\\' {
            chars.next();
            before = 'a';
            continue;
        }
        if quote != Some('\'') && c == '$' && next == Some('(') {
            return Err("$(");
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        if c == '#' && (previous == ' ' || previous == '\t' || previous == ';') {
            end = at;
            break;
        }
        let (then, long) = match c {
            '\'' | '"' => {
                quote = Some(c);
                continue;
            }
            ';' => (After::Anything, 1),
            '&' if next == Some('&') => (After::Success, 2),
            '|' if next == Some('|') => (After::Failure, 2),
            '&' => return Err("&"),
            _ => continue,
        };
        out.push((after, &line[start..at]));
        after = then;
        start = at + long;
        if long == 2 {
            chars.next();
        }
    }
    if quote.is_some() {
        return Err("linjer med et anførselstegn som ikke lukkes");
    }
    out.push((after, &line[start..end]));
    Ok(out)
}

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

/// `*` and `?` outside quotes, marked so that they are still known after the line has
/// been split into words.
const ANY: char = '\u{2}';
const ONE: char = '\u{3}';
/// `~` outside quotes at the start of a word: the home folder.
const HOME_MARK: char = '\u{4}';

fn mark_patterns(line: &str) -> String {
    let mut out = String::new();
    let mut quote = None;
    let mut last = ' ';
    let mut chars = line
        .chars()
        .filter(|&c| !matches!(c, ANY | ONE | HOME_MARK));
    while let Some(c) = chars.next() {
        let previous = core::mem::replace(&mut last, c);
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            // What a backslash hides is passed on for the splitting to take as it is.
            (None, '\\') => {
                out.push(c);
                out.extend(chars.next());
                last = 'a';
                continue;
            }
            (None, '*') => {
                out.push(ANY);
                continue;
            }
            // `$?` is the last status, not a pattern.
            (None, '?') if previous != '$' => {
                out.push(ONE);
                continue;
            }
            (None, '~') if previous == ' ' => {
                out.push(HOME_MARK);
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

fn unmarked(word: &str) -> String {
    word.replace(ANY, "*")
        .replace(ONE, "?")
        .replace(HOME_MARK, "~")
}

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

/// One command of a line, with where it reads from and writes to.
#[derive(Default)]
struct Stage {
    args: Vec<String>,
    from: Option<String>,
    to: Option<(String, bool)>,
}

fn stages(words: Vec<String>) -> Option<Vec<Stage>> {
    let mut out = Vec::new();
    let mut stage = Stage::default();
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "|" => {
                if stage.args.is_empty() {
                    return None;
                }
                out.push(core::mem::take(&mut stage));
            }
            "<" => stage.from = Some(words.next()?),
            ">" => stage.to = Some((words.next()?, false)),
            ">>" => stage.to = Some((words.next()?, true)),
            _ => stage.args.push(word),
        }
    }
    if stage.args.is_empty() {
        return None;
    }
    out.push(stage);
    Some(out)
}

impl Session {
    pub fn new(root: &str) -> Self {
        let root = root.trim_end_matches('/');
        Session {
            vars: alloc::vec![("HOME".to_string(), root.to_string())],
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
        if line.starts_with('#') {
            return Vec::new();
        }
        let parts = match commands(line) {
            Ok(parts) => parts,
            Err(what) => {
                self.last = 2;
                return format!("{what} støttes ikke ennå\n").into_bytes();
            }
        };
        if !line.is_empty() {
            if self.typed.len() >= REMEMBERED {
                self.typed.remove(0);
            }
            self.typed.push(line.to_string());
        }
        let mut out = Vec::new();
        for (after, command) in parts {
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

    /// Puts the names that fit in place of each word with a pattern. A pattern that
    /// nothing fits stays as it was written.
    fn expand(&self, files: &mut dyn Files, words: Vec<String>) -> Vec<String> {
        let mut out = Vec::new();
        for word in words {
            let word = match word.strip_prefix(HOME_MARK) {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                    format!("{}{rest}", self.root)
                }
                Some(rest) => format!("~{rest}"),
                None => word,
            };
            if !word.contains([ANY, ONE]) {
                out.push(word);
                continue;
            }
            let cut = word.rfind('/').map_or(0, |at| at + 1);
            let (folder, pattern) = word.split_at(cut);
            let at = if folder.is_empty() { "." } else { folder };
            let listed = files
                .list(&resolve(&self.root, &self.at, at))
                .unwrap_or_default();
            let pattern: Vec<char> = pattern.chars().collect();
            let hidden = pattern.first() == Some(&'.');
            let mut found: Vec<String> = crate::to_string(&listed)
                .lines()
                .map(|name| name.trim_end_matches('/'))
                .filter(|name| hidden || !name.starts_with('.'))
                .filter(|name| fits(&pattern, &name.chars().collect::<Vec<_>>()))
                .map(|name| format!("{folder}{name}"))
                .collect();
            found.sort();
            match found.is_empty() {
                true => out.push(unmarked(&word)),
                false => out.append(&mut found),
            }
        }
        out
    }

    fn command(&mut self, files: &mut dyn Files, line: &str) -> Vec<u8> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return Vec::new();
        }
        if let Some((name, raw)) = assignment_line(line) {
            let words = tokenize(raw, &self.vars, self.last);
            if words.len() > 1 {
                self.last = 2;
                return "bare én verdi: skriv NAVN=verdi alene, eller sett verdien i anførselstegn\n"
                    .as_bytes()
                    .to_vec();
            }
            let value = words.join(" ");
            if value.len() > LONGEST_VALUE {
                self.last = 1;
                return format!("{name}: verdien er for lang\n").into_bytes();
            }
            set_var(&mut self.vars, name, value);
            self.last = 0;
            return Vec::new();
        }
        let marked = mark_patterns(line);
        let words = tokenize(&marked, &self.vars, self.last);
        let words = self.expand(files, words);
        let Some(stages) = stages(words) else {
            self.last = 2;
            return b"syntaksfeil\n".to_vec();
        };
        let mut piped = Vec::new();
        let count = stages.len();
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
                let root = stage.args.iter().skip(1).filter(|a| !a.starts_with('-'));
                let mut root = root.filter(|a| resolve(&self.root, &self.at, a) == self.root);
                if root.next().is_some() {
                    return Err("rm: hjemmemappa kan ikke fjernes\n".to_string());
                }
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
                if ["cat", "head", "tail", "sort", "uniq", "rev"].contains(&name)
                    && let Some(missing) = asked
                        .filter(|a| !a.starts_with('-') && a.parse::<usize>().is_err())
                        .find(|a| files.read(a).is_err())
                {
                    format!("{name}: kan ikke lese {missing}\n")
                } else if let Some(flag) = args.get(1).filter(|a| a.starts_with('-')) {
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
