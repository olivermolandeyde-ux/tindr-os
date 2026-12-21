// SPDX-License-Identifier: Apache-2.0
//! Runs the selected WebAssembly spec tests (converted to JSON + wasm).

use std::collections::BTreeMap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use zelqa_wasm::{Error, Expect, Host, HostFunc, Instance, Module, NoHost, Trap, Value};

struct SpectestHost;

impl Host for SpectestHost {
    fn call(&mut self, _: usize, _: &[Value], _: &mut [u8]) -> Result<Vec<Value>, Trap> {
        Ok(Vec::new())
    }
}

fn spectest_funcs() -> Vec<HostFunc> {
    const NAMES: &[&str] = &[
        "print",
        "print_i32",
        "print_i64",
        "print_f32",
        "print_f64",
        "print_i32_f32",
        "print_f64_f64",
    ];
    NAMES
        .iter()
        .enumerate()
        .map(|(i, name)| HostFunc {
            module: "spectest",
            name,
            index: i,
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(v) => Some(v),
            _ => None,
        }
    }
    fn as_u32(&self) -> Option<u32> {
        match self {
            Json::Num(n) => Some(*n as u32),
            _ => None,
        }
    }
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn parse(b: &'a [u8]) -> Result<Json, String> {
        let mut p = Parser { b, i: 0 };
        let v = p.value()?;
        p.ws();
        if p.i != p.b.len() {
            return Err(format!("trailing bytes at {}", p.i));
        }
        Ok(v)
    }

    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\n' | b'\r' | b'\t') {
            self.i += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.peek().ok_or("unexpected eof")? {
            b'{' => self.object(),
            b'[' => self.array(),
            b'"' => Ok(Json::Str(self.string()?)),
            b't' => {
                self.lit(b"true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.lit(b"false")?;
                Ok(Json::Bool(false))
            }
            b'n' => {
                self.lit(b"null")?;
                Ok(Json::Null)
            }
            _ => self.number(),
        }
    }

    fn lit(&mut self, word: &[u8]) -> Result<(), String> {
        if self.b[self.i..].starts_with(word) {
            self.i += word.len();
            Ok(())
        } else {
            Err("bad literal".into())
        }
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-') {
                self.i += 1;
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.b[start..self.i]).map_err(|_| "bad number")?;
        s.parse::<f64>()
            .map(Json::Num)
            .map_err(|e| format!("bad number {s}: {e}"))
    }

    fn string(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err("expected string".into());
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            let c = self.peek().ok_or("eof in string")?;
            self.i += 1;
            match c {
                b'"' => return Ok(out),
                b'\\' => {
                    let e = self.peek().ok_or("eof in escape")?;
                    self.i += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let cp = self.hex4()?;
                            if (0xd800..0xdc00).contains(&cp) {
                                if self.peek() == Some(b'\\') {
                                    self.i += 1;
                                    if self.peek() == Some(b'u') {
                                        self.i += 1;
                                        let lo = self.hex4()?;
                                        if (0xdc00..0xe000).contains(&lo) {
                                            let c = 0x10000 + ((cp - 0xd800) << 10) + (lo - 0xdc00);
                                            out.push(char::from_u32(c).unwrap_or('\u{fffd}'));
                                            continue;
                                        }
                                    }
                                }
                                out.push('\u{fffd}');
                            } else {
                                out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                            }
                        }
                        _ => return Err("bad escape".into()),
                    }
                }
                _ => {
                    // Decode UTF-8 sequences as raw bytes.
                    let start = self.i - 1;
                    let len = utf8_len(c);
                    if self.i - 1 + len > self.b.len() {
                        return Err("truncated utf8".into());
                    }
                    self.i = start + len;
                    let s = std::str::from_utf8(&self.b[start..self.i])
                        .map_err(|_| "bad utf8 in json")?;
                    out.push_str(s);
                }
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        if self.i + 4 > self.b.len() {
            return Err("bad unicode escape".into());
        }
        let s = std::str::from_utf8(&self.b[self.i..self.i + 4]).map_err(|_| "bad hex")?;
        self.i += 4;
        u32::from_str_radix(s, 16).map_err(|_| "bad hex".into())
    }

    fn array(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut out = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.i += 1;
            return Ok(Json::Arr(out));
        }
        loop {
            out.push(self.value()?);
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(out));
                }
                _ => return Err("bad array".into()),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut out = Vec::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.i += 1;
            return Ok(Json::Obj(out));
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            if self.peek() != Some(b':') {
                return Err("expected colon".into());
            }
            self.i += 1;
            let val = self.value()?;
            out.push((key, val));
            self.ws();
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(out));
                }
                _ => return Err("bad object".into()),
            }
        }
    }
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else if b >> 3 == 0b11110 {
        4
    } else {
        1
    }
}

fn parse_i32(s: &str) -> u32 {
    let v: i128 = s.parse().unwrap_or_else(|_| panic!("bad i32 {s}"));
    v as u32
}

fn parse_i64(s: &str) -> u64 {
    let v: i128 = s.parse().unwrap_or_else(|_| panic!("bad i64 {s}"));
    v as u64
}

fn parse_f32(s: &str) -> u32 {
    match s {
        "inf" | "+inf" => f32::INFINITY.to_bits(),
        "-inf" => f32::NEG_INFINITY.to_bits(),
        "nan:canonical" | "nan:arithmetic" => 0x7fc0_0000,
        // wast2json writes float values as raw bit patterns in decimal.
        _ => s
            .parse::<u32>()
            .unwrap_or_else(|_| panic!("bad f32 bits {s}")),
    }
}

fn parse_f64(s: &str) -> u64 {
    match s {
        "inf" | "+inf" => f64::INFINITY.to_bits(),
        "-inf" => f64::NEG_INFINITY.to_bits(),
        "nan:canonical" | "nan:arithmetic" => 0x7ff8_0000_0000_0000,
        // wast2json writes float values as raw bit patterns in decimal.
        _ => s
            .parse::<u64>()
            .unwrap_or_else(|_| panic!("bad f64 bits {s}")),
    }
}

fn parse_value(v: &Json) -> Value {
    let ty = v.get("type").and_then(Json::as_str).expect("value type");
    let s = v.get("value").and_then(Json::as_str).expect("value");
    match ty {
        "i32" => Value::I32(parse_i32(s)),
        "i64" => Value::I64(parse_i64(s)),
        "f32" => Value::F32(parse_f32(s)),
        "f64" => Value::F64(parse_f64(s)),
        other => panic!("unsupported arg type {other}"),
    }
}

fn parse_expect(v: &Json) -> Expect {
    let ty = v.get("type").and_then(Json::as_str).expect("expect type");
    let s = v.get("value").and_then(Json::as_str).expect("expect value");
    match (ty, s) {
        ("f32", "nan:canonical") => Expect::F32CanonicalNan,
        ("f32", "nan:arithmetic") => Expect::F32ArithmeticNan,
        ("f64", "nan:canonical") => Expect::F64CanonicalNan,
        ("f64", "nan:arithmetic") => Expect::F64ArithmeticNan,
        _ => Expect::Exact(parse_value(v)),
    }
}

fn read_file(dir: &Path, name: &str) -> Vec<u8> {
    let path = dir.join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn invoke(
    instances: &mut [Instance],
    current: Option<usize>,
    named: &BTreeMap<String, usize>,
    action: &Json,
    ctx: &dyn Fn(String) -> String,
) -> Result<Vec<Value>, String> {
    let idx = match action.get("module").and_then(Json::as_str) {
        Some(name) => *named
            .get(name)
            .ok_or_else(|| ctx(format!("unknown named module {name}")))?,
        None => current.ok_or_else(|| ctx("no module".into()))?,
    };
    let inst = &mut instances[idx];
    let ty = action.get("type").and_then(Json::as_str).unwrap_or("");
    let field = action.get("field").and_then(Json::as_str).expect("field");
    match ty {
        "get" => inst
            .export_global(field)
            .map(|v| vec![v])
            .ok_or_else(|| ctx(format!("unknown global export {field}"))),
        "invoke" => {
            let args: Vec<Value> = action
                .get("args")
                .and_then(Json::as_arr)
                .map(|a| a.iter().map(parse_value).collect())
                .unwrap_or_default();
            let mut host = NoHost;
            inst.invoke_export(field, &args, &mut host)
                .map_err(|e| ctx(format!("invoke error {e}")))
        }
        _ => Err(ctx(format!("unsupported action {ty}"))),
    }
}

fn is_text_module(cmd: &Json, filename: &str) -> bool {
    cmd.get("module_type")
        .and_then(Json::as_str)
        .is_some_and(|t| t == "text")
        || filename.ends_with(".wat")
}

fn run_file(path: &Path) -> Result<(u64, u64, u64), String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let json = Parser::parse(text.as_bytes()).map_err(|e| format!("json: {e}"))?;
    let commands = json
        .get("commands")
        .and_then(Json::as_arr)
        .ok_or("no commands")?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut instances: Vec<Instance> = Vec::new();
    let mut current: Option<usize> = None;
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    let mut assertions = 0u64;
    let mut modules = 0u64;
    let mut skipped_text = 0u64;
    for cmd in commands {
        let line = cmd.get("line").and_then(Json::as_u32).unwrap_or(0);
        let ty = cmd.get("type").and_then(Json::as_str).unwrap_or("");
        let filename = cmd.get("filename").and_then(Json::as_str);
        let ctx = |msg: String| format!("{}:{}: {msg}", path.display(), line);
        match ty {
            "module" => {
                let name = filename.ok_or_else(|| ctx("module without file".into()))?;
                let bytes = read_file(dir, name);
                let module =
                    Module::parse(&bytes).map_err(|e| ctx(format!("module parse: {e}")))?;
                let funcs = spectest_funcs();
                let mut host = SpectestHost;
                let inst = Instance::instantiate(module, &funcs, &mut host)
                    .map_err(|e| ctx(format!("module instantiate: {e}")))?;
                let idx = instances.len();
                instances.push(inst);
                current = Some(idx);
                if let Some(n) = cmd.get("name").and_then(Json::as_str) {
                    named.insert(n.to_string(), idx);
                }
                modules += 1;
            }
            "assert_return" => {
                let action = cmd.get("action").ok_or_else(|| ctx("no action".into()))?;
                let expected: Vec<Expect> = cmd
                    .get("expected")
                    .and_then(Json::as_arr)
                    .map(|a| a.iter().map(parse_expect).collect())
                    .unwrap_or_default();
                let got = invoke(&mut instances, current, &named, action, &ctx)
                    .map_err(|e| ctx(format!("unexpected error {e}")))?;
                if got.len() != expected.len() {
                    return Err(ctx(format!(
                        "expected {} values, got {}",
                        expected.len(),
                        got.len()
                    )));
                }
                for (e, g) in expected.iter().zip(got.iter()) {
                    if !e.matches(*g) {
                        return Err(ctx(format!("expected {e:?}, got {g:?}")));
                    }
                }
                assertions += 1;
            }
            "assert_trap" => {
                let action = cmd.get("action").ok_or_else(|| ctx("no action".into()))?;
                let idx = match action.get("module").and_then(Json::as_str) {
                    Some(name) => *named
                        .get(name)
                        .ok_or_else(|| ctx(format!("unknown named module {name}")))?,
                    None => current.ok_or_else(|| ctx("no module".into()))?,
                };
                let inst = &mut instances[idx];
                let ty = action.get("type").and_then(Json::as_str).unwrap_or("");
                let field = action.get("field").and_then(Json::as_str).unwrap_or("");
                let args: Vec<Value> = action
                    .get("args")
                    .and_then(Json::as_arr)
                    .map(|a| a.iter().map(parse_value).collect())
                    .unwrap_or_default();
                let mut host = NoHost;
                if ty != "invoke" {
                    return Err(ctx(format!("unsupported trap action {ty}")));
                }
                match inst.invoke_export(field, &args, &mut host) {
                    Err(Error::Trap(_)) => {}
                    other => {
                        return Err(ctx(format!("expected trap, got {other:?}")));
                    }
                }
                assertions += 1;
            }
            "assert_exhaustion" => {
                let action = cmd.get("action").ok_or_else(|| ctx("no action".into()))?;
                let idx = current.ok_or_else(|| ctx("no module".into()))?;
                let inst = &mut instances[idx];
                let ty = action.get("type").and_then(Json::as_str).unwrap_or("");
                let field = action.get("field").and_then(Json::as_str).unwrap_or("");
                let args: Vec<Value> = action
                    .get("args")
                    .and_then(Json::as_arr)
                    .map(|a| a.iter().map(parse_value).collect())
                    .unwrap_or_default();
                let mut host = NoHost;
                let res = if ty == "invoke" {
                    inst.invoke_export(field, &args, &mut host)
                } else {
                    Err(Error::Invalid("unsupported action"))
                };
                match res {
                    Err(Error::Trap(Trap::CallStackExhausted)) => {}
                    other => {
                        return Err(ctx(format!(
                            "expected call stack exhaustion, got {other:?}"
                        )));
                    }
                }
                assertions += 1;
            }
            "assert_invalid" => {
                let name = filename.ok_or_else(|| ctx("no filename".into()))?;
                if is_text_module(cmd, name) {
                    skipped_text += 1;
                    continue;
                }
                let bytes = read_file(dir, name);
                match Module::parse(&bytes) {
                    Err(Error::Invalid(_)) => {}
                    other => {
                        return Err(ctx(format!("expected invalid, got {other:?}")));
                    }
                }
                assertions += 1;
            }
            "assert_malformed" => {
                let name = filename.ok_or_else(|| ctx("no filename".into()))?;
                if is_text_module(cmd, name) {
                    // The fixture is raw `.wat` text; this harness decodes
                    // binary modules only, so text-level malformed modules
                    // are counted separately instead of passing trivially.
                    skipped_text += 1;
                    continue;
                }
                let bytes = read_file(dir, name);
                match Module::parse(&bytes) {
                    Err(Error::Malformed(_)) => {}
                    other => {
                        return Err(ctx(format!("expected malformed, got {other:?}")));
                    }
                }
                assertions += 1;
            }
            "assert_unlinkable" => {
                let name = filename.ok_or_else(|| ctx("no filename".into()))?;
                let expect = cmd.get("text").and_then(Json::as_str).unwrap_or("");
                if expect.is_empty() {
                    return Err(ctx("unlinkable without reason".into()));
                }
                let bytes = read_file(dir, name);
                let module = Module::parse(&bytes).map_err(|e| ctx(format!("parse: {e}")))?;
                let funcs = spectest_funcs();
                let mut host = SpectestHost;
                match Instance::instantiate(module, &funcs, &mut host).err() {
                    Some(Error::Trap(Trap::MemoryOutOfBounds))
                        if expect.contains("data segment does not fit") => {}
                    other => {
                        return Err(ctx(format!(
                            "expected unlinkable ({expect}), got {other:?}"
                        )));
                    }
                }
                assertions += 1;
            }
            "assert_uninstantiable" => {
                let name = filename.ok_or_else(|| ctx("no filename".into()))?;
                let expect = cmd.get("text").and_then(Json::as_str).unwrap_or("");
                if expect.is_empty() {
                    return Err(ctx("uninstantiable without reason".into()));
                }
                let bytes = read_file(dir, name);
                let module = Module::parse(&bytes).map_err(|e| ctx(format!("parse: {e}")))?;
                let funcs = spectest_funcs();
                let mut host = SpectestHost;
                match Instance::instantiate(module, &funcs, &mut host).err() {
                    Some(Error::Trap(Trap::Unreachable)) if expect == "unreachable" => {}
                    other => {
                        return Err(ctx(format!(
                            "expected uninstantiable ({expect}), got {other:?}"
                        )));
                    }
                }
                assertions += 1;
            }
            "action" => {
                let action = cmd.get("action").ok_or_else(|| ctx("no action".into()))?;
                invoke(&mut instances, current, &named, action, &ctx)?;
                assertions += 1;
            }
            "register" => {}
            other => {
                return Err(ctx(format!("unsupported command {other}")));
            }
        }
    }
    Ok((assertions, modules, skipped_text))
}

#[test]
fn spec_tests() {
    let handle = std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(run_spec_tests)
        .expect("spawn");
    if let Err(e) = handle.join() {
        std::panic::resume_unwind(e);
    }
}

fn run_spec_tests() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/spec");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("spec dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no spec json files found");
    let mut total_assertions = 0u64;
    let mut total_modules = 0u64;
    let mut total_skipped = 0u64;
    let mut failures: BTreeMap<String, String> = BTreeMap::new();
    for file in &files {
        let name = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let result = catch_unwind(AssertUnwindSafe(|| run_file(file)));
        match result {
            Ok(Ok((a, m, s))) => {
                total_assertions += a;
                total_modules += m;
                total_skipped += s;
                eprintln!("spec {name}: {a} assertions, {m} modules OK ({s} text modules skipped)");
            }
            Ok(Err(e)) => {
                failures.insert(name, e);
            }
            Err(_) => {
                failures.insert(name, "panic during test".into());
            }
        }
    }
    if !failures.is_empty() {
        let mut msg = format!(
            "{} spec files failed ({} assertions passed):\n",
            failures.len(),
            total_assertions
        );
        for (k, v) in &failures {
            msg.push_str(&format!("  {k}: {v}\n"));
        }
        panic!("{msg}");
    }
    eprintln!(
        "spec: {} files, {total_modules} modules, {total_assertions} binary assertions passed, {total_skipped} text-module assertions skipped (no WAT parser)",
        files.len()
    );
    assert!(total_assertions > 14_000);
    assert_eq!(total_skipped, 220, "expected 220 text-module assertions");
}
