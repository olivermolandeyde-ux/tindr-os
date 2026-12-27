// SPDX-License-Identifier: Apache-2.0
//! Runs the official tests of the language (test262, which is not in this repository):
//! `cargo run --release -p zelqa-js --example test262 -- <test262> <path part>…`
//! Says which fail, and how many pass in each folder.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

use zelqa_js::{Fault, Host, Text, Value, Vm};

/// What is not in the language as browsers have it, or is not made here on purpose.
const NOT_HERE: &[&str] = &[
    "Temporal",
    "ShadowRealm",
    "Atomics",
    "SharedArrayBuffer",
    "decorators",
    "explicit-resource-management",
    "source-phase-imports",
    "import-defer",
    "IsHTMLDDA",
    "regexp-modifiers",
    "Float16Array",
    "iterator-sequencing",
    "uint8array-base64",
    "immutable-arraybuffer",
    "resizable-arraybuffer",
    "arraybuffer-transfer",
    "tail-call-optimization",
    "cross-realm",
    "canonical-tz",
    "error-stack-accessor",
    "Math.sumPrecise",
    "json-parse-with-source",
    "import-attributes",
    "import-text",
    "import-bytes",
    "joint-iteration",
    "host-gc-required",
    "legacy-regexp",
    "regexp-v-flag",
    "Intl.Era-monthcode",
    "nonextensible-applies-to-private",
];

#[derive(Default)]
struct Said(Rc<RefCell<Vec<String>>>);

impl Host for Said {
    fn now(&mut self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
    }
    fn say(&mut self, _: &str, text: &str) {
        self.0.borrow_mut().push(text.to_string());
    }
}

#[derive(Default)]
struct Meta {
    flags: Vec<String>,
    includes: Vec<String>,
    features: Vec<String>,
    negative: Option<(String, String)>,
}

fn list(line: &str) -> Vec<String> {
    let inner = line.trim().trim_start_matches('[').trim_end_matches(']');
    inner
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn meta(src: &str) -> Meta {
    let mut m = Meta::default();
    let Some(head) = src
        .split_once("/*---")
        .and_then(|s| s.1.split_once("---*/"))
    else {
        return m;
    };
    let mut at = String::new();
    for line in head.0.lines() {
        let inside = line.starts_with([' ', '-']);
        if !inside && let Some((key, rest)) = line.split_once(':') {
            at = key.to_string();
            match key {
                "flags" => m.flags = list(rest),
                "includes" => m.includes = list(rest),
                "features" => m.features = list(rest),
                "negative" => m.negative = Some(Default::default()),
                _ => {}
            }
            continue;
        }
        let item = line.trim().trim_start_matches("- ").to_string();
        match at.as_str() {
            "flags" if line.trim().starts_with('-') => m.flags.push(item),
            "includes" if line.trim().starts_with('-') => m.includes.push(item),
            "features" if line.trim().starts_with('-') => m.features.push(item),
            "negative" => {
                if let (Some(n), Some((key, v))) = (&mut m.negative, item.split_once(':')) {
                    match key {
                        "phase" => n.0 = v.trim().to_string(),
                        "type" => n.1 = v.trim().to_string(),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    m
}

fn fault(vm: &mut Vm, f: &Fault) -> String {
    match f {
        Fault::Throw(v) | Fault::Return(v) => zelqa_js::inspect(vm, v, 0)
            .lines()
            .next()
            .unwrap_or("")
            .to_string(),
        Fault::Stop(why) => format!("stopped: {why}"),
    }
}

fn run(root: &Path, path: &Path, src: &str, m: &Meta, strict: bool) -> Result<(), String> {
    let said = Rc::new(RefCell::new(Vec::new()));
    let mut vm = Vm::new(Box::new(Said(said.clone())));
    vm.fuel = 3_000_000;
    vm.room = 96 << 20;
    let global = vm.global;
    vm.method(global, "print", 1, |vm, a| {
        let v = vm.arg(a, 0);
        let text = vm.to_string(&v)?;
        vm.host.say("log", &text);
        Ok(Value::Undef)
    });
    let name = path.to_string_lossy().to_string();
    let raw = m.flags.iter().any(|f| f == "raw");
    if !raw {
        let mut all = vec!["assert.js".to_string(), "sta.js".to_string()];
        if m.flags.iter().any(|f| f == "async") {
            all.push("doneprintHandle.js".to_string());
        }
        all.extend(m.includes.iter().cloned());
        let help = "var $262 = { global: globalThis, gc() {}, evalScript: (0, eval), detachArrayBuffer() { throw new Test262Error('no detach'); }, createRealm() { throw new Test262Error('no realm'); } };";
        let done = vm.run_script(help, "$262");
        if let Err(f) = done {
            return Err(format!("help: {}", fault(&mut vm, &f)));
        }
        for file in all {
            let text = fs::read_to_string(root.join("harness").join(&file)).unwrap_or_default();
            if let Err(f) = vm.run_script(&text, &file) {
                return Err(format!("harness {file}: {}", fault(&mut vm, &f)));
            }
        }
    }
    let dir = path.parent().unwrap_or(root).to_path_buf();
    let got = if m.flags.iter().any(|f| f == "module") {
        module(&mut vm, &dir, &name, src)
    } else {
        let text = if strict {
            format!("\"use strict\";\n{src}")
        } else {
            src.to_string()
        };
        vm.run_script(&text, &name).map(|_| ())
    };
    let got = got.and_then(|()| jobs(&mut vm, &dir));
    match (&m.negative, got) {
        (Some((_, kind)), Err(f)) => {
            let what = fault(&mut vm, &f);
            if what.contains(kind.as_str()) {
                Ok(())
            } else {
                Err(format!("wanted {kind}, got {what}"))
            }
        }
        (Some((phase, kind)), Ok(())) => Err(format!("wanted {kind} in {phase}")),
        (None, Err(f)) => Err(fault(&mut vm, &f)),
        (None, Ok(())) if m.flags.iter().any(|f| f == "async") => {
            let said = said.borrow();
            match said.iter().find(|s| s.starts_with("Test262:")) {
                Some(s) if s == "Test262:AsyncTestComplete" => Ok(()),
                Some(s) => Err(s.clone()),
                None => Err(format!("async test said nothing {:?}", said.last())),
            }
        }
        (None, Ok(())) => Ok(()),
    }
}

fn whole(dir: &str, name: &str) -> Text {
    let path = Path::new(dir).parent().unwrap_or(Path::new("")).join(name);
    Text::from(path.to_string_lossy().replace("/./", "/").as_str())
}

/// Takes in a module and all it asks for.
fn take(vm: &mut Vm, name: &str, src: &str) -> Result<usize, Fault> {
    let mut left = vec![(Text::from(name), src.to_string())];
    while let Some((url, src)) = left.pop() {
        for more in vm.add_module(&url, &src)? {
            let url = whole(&url.read(), &more.read());
            if vm.find_module(&url).is_none() && !left.iter().any(|l| l.0 == url) {
                let text = fs::read_to_string(&*url.read()).unwrap_or_default();
                left.push((url, text));
            }
        }
    }
    Ok(vm.find_module(&Text::from(name)).unwrap_or(0))
}

fn module(vm: &mut Vm, _: &Path, name: &str, src: &str) -> Result<(), Fault> {
    let at = take(vm, name, src)?;
    let promise = vm.run_module(at, &|from, name| whole(&from.read(), &name.read()))?;
    vm.run_jobs()?;
    if let Some((zelqa_js::State::Broken, why)) = vm.is_settled(promise) {
        return Err(Fault::Throw(why));
    }
    Ok(())
}

fn jobs(vm: &mut Vm, _: &Path) -> Result<(), Fault> {
    loop {
        vm.run_jobs()?;
        let wanted = core::mem::take(&mut vm.wanted);
        if wanted.is_empty() {
            return Ok(());
        }
        for w in wanted {
            let url = whole(&w.from.read(), &w.name.read());
            let text = fs::read_to_string(&*url.read());
            let got = match (vm.find_module(&url), text) {
                (Some(at), _) => Ok(at),
                (None, Ok(text)) => take(vm, &url.read(), &text),
                (None, Err(_)) => {
                    let why = vm.error(zelqa_js::Err::Type, "no such module");
                    vm.import_done(w.promise, Err(Value::Obj(why)))?;
                    continue;
                }
            };
            let run = got.and_then(|at| {
                vm.run_module(at, &|from, name| whole(&from.read(), &name.read()))?;
                Ok(at)
            });
            match run {
                Ok(at) => vm.import_done(w.promise, Ok(at))?,
                Err(Fault::Throw(why)) => vm.import_done(w.promise, Err(why))?,
                Err(f) => return Err(f),
            }
        }
    }
}

fn one(root: &Path, path: &Path) -> String {
    let Ok(src) = fs::read_to_string(path) else {
        return "SKIP not text".to_string();
    };
    let m = meta(&src);
    if m.features.iter().any(|f| NOT_HERE.contains(&f.as_str()))
        || m.flags.iter().any(|f| f == "CanBlockIsFalse")
        || src.contains("$262.createRealm")
        || src.contains("$262.agent")
        || src.contains("$DETACHBUFFER(")
        || src.contains("detachArrayBuffer")
    {
        return "SKIP".to_string();
    }
    let has = |f: &str| m.flags.iter().any(|x| x == f);
    let modes: &[bool] = match () {
        () if has("module") || has("raw") || has("noStrict") => &[false],
        () if has("onlyStrict") => &[true],
        () => &[false, true],
    };
    for &strict in modes {
        if let Err(why) = run(root, path, &src, &m, strict) {
            let why: String = why.chars().take(160).collect();
            return format!("FAIL {}{why}", if strict { "(strict) " } else { "" });
        }
    }
    "PASS".to_string()
}

fn all_in(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut all: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
    all.sort();
    for path in all {
        if path.is_dir() {
            all_in(&path, out);
        } else if path.extension().is_some_and(|e| e == "js")
            && !path.to_string_lossy().contains("_FIXTURE")
        {
            out.push(path);
        }
    }
}

/// Runs each file named on standard input, and says how it went.
fn worker(root: &Path) {
    use std::sync::atomic::{AtomicU32, Ordering};
    // One that takes too long takes the process with it, and has failed.
    static BEGUN: AtomicU32 = AtomicU32::new(0);
    std::thread::spawn(|| {
        let mut last = 0;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let now = BEGUN.load(Ordering::Relaxed);
            if now == last {
                std::process::exit(9);
            }
            last = now;
        }
    });
    for line in std::io::stdin().lines().map_while(Result::ok) {
        BEGUN.fetch_add(1, Ordering::Relaxed);
        println!("{}", one(root, Path::new(&line)));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(args.first().map_or(".", String::as_str));
    if args.get(1).is_some_and(|a| a == "--worker") {
        let thread = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || worker(&root));
        let _ = thread.map(std::thread::JoinHandle::join);
        return;
    }
    let mut files = Vec::new();
    for part in &args[1..] {
        let path = root.join("test").join(part);
        if path.is_file() {
            files.push(path);
        } else {
            all_in(&path, &mut files);
        }
    }
    let count = std::thread::available_parallelism().map_or(2, usize::from);
    let files = std::sync::Arc::new(files);
    let next = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let threads: Vec<_> = (0..count)
        .map(|_| {
            let (files, next, root) = (files.clone(), next.clone(), root.clone());
            std::thread::spawn(move || {
                let mut out = Vec::new();
                loop {
                    let from = next.fetch_add(200, std::sync::atomic::Ordering::Relaxed);
                    if from >= files.len() {
                        return out;
                    }
                    let part = &files[from..(from + 200).min(files.len())];
                    let mut at = 0;
                    while at < part.len() {
                        at += batch(&root, &part[at..], &mut out);
                    }
                }
            })
        })
        .collect();
    let mut all: Vec<(PathBuf, String)> = Vec::new();
    for t in threads {
        all.extend(t.join().unwrap_or_default());
    }
    all.sort();
    let mut folders: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let mut sums = [0; 3];
    for (path, how) in &all {
        let short = path.strip_prefix(root.join("test")).unwrap_or(path);
        let folder: Vec<_> = short
            .components()
            .take(2)
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        let at = if how == "PASS" {
            0
        } else if how.starts_with("SKIP") {
            2
        } else {
            1
        };
        folders.entry(folder.join("/")).or_default()[at] += 1;
        sums[at] += 1;
        if at == 1 {
            println!("{} {how}", short.display());
        }
    }
    for (folder, [good, bad, not]) in &folders {
        println!("== {folder}: {good} pass, {bad} fail, {not} not here");
    }
    let [good, bad, not] = sums;
    println!("== all: {good} pass, {bad} fail, {not} not here");
}

/// One process for many files; when it falls, the file it fell on has failed.
fn batch(root: &Path, files: &[PathBuf], out: &mut Vec<(PathBuf, String)>) -> usize {
    let me = std::env::current_exe().unwrap_or_default();
    let child = Command::new(me)
        .arg(root)
        .arg("--worker")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return files.len();
    };
    if let Some(mut input) = child.stdin.take() {
        let names: String = files.iter().map(|f| format!("{}\n", f.display())).collect();
        let _ = std::io::Write::write_all(&mut input, names.as_bytes());
    }
    let mut done = 0;
    if let Some(output) = child.stdout.take() {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if done < files.len() {
                out.push((files[done].clone(), line));
                done += 1;
            }
        }
    }
    let _ = child.wait();
    if done < files.len() {
        out.push((
            files[done].clone(),
            "FAIL the machine itself fell, or took too long".to_string(),
        ));
        done += 1;
    }
    done
}
