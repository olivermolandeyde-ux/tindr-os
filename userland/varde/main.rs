// SPDX-License-Identifier: LicenseRef-VTL-1.0
//! Tindr host for the Varde host contract 0.8 (`docs/tindr-api.md`).
//!
//! Runs Varde WebAssembly modules on `varde-wasm` and implements the host
//! side of Log, Ui, Files, Clock and async `resume` over the kernel's Unix
//! syscalls. The test at the bottom loads Varde-compiled apps from the initrd
//! and checks their real effects: log lines, UI tree changes on button
//! events, file contents and the live-object count.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use varde_rt::{LIVE_EXPORT, LOG_HANDLE};
use varde_wasm::{Host, Instance, Memory, Trap, Value};
use zelqa_rt::{
    SYS_FS_MKDIR, SYS_FS_READPATH, SYS_FS_REMOVE, SYS_FS_WRITEPATH, clock_ms, say, syscall,
    yield_now,
};

const FUEL: u64 = 200_000_000;
const ROOT: &str = "/varde";
const MAX_FILE: usize = 64 * 1024;

const STATUS_OK: i32 = 0;
const STATUS_NOT_FOUND: i32 = 1;
const STATUS_INVALID: i32 = 3;
const STATUS_IO: i32 = 4;

fn is_err(rc: u64) -> bool {
    rc >= u64::MAX - 64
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

fn fs_writepath(path: &str, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    )
}

fn fs_readpath(path: &str) -> Result<Vec<u8>, i32> {
    let mut buf = vec![0u8; MAX_FILE];
    let rc = syscall(
        SYS_FS_READPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if rc == u64::MAX - 6 {
        return Err(STATUS_NOT_FOUND);
    }
    if is_err(rc) {
        return Err(STATUS_IO);
    }
    buf.truncate(rc as usize);
    Ok(buf)
}

fn ensure_parent_dir(path: &str) -> u64 {
    let Some(pos) = path.rfind('/') else {
        return 0;
    };
    let dir = &path[..pos];
    let mut cur = String::new();
    let mut rc = 0;
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        cur.push('/');
        cur.push_str(part);
        rc = fs_mkdir(&cur);
    }
    rc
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

#[derive(Clone, Debug)]
enum Handle {
    Log,
    Ui,
    Files,
    Clock,
    Dir(String),
    File(String),
}

#[derive(Clone, Debug, Default)]
struct Node {
    id: i32,
    parent: i32,
    kind: i32,
    text: String,
    hint: String,
    props: Vec<(i32, i32)>,
    on: Vec<(i32, i32)>,
    generation: i32,
}

enum PendingKind {
    Ready {
        status: i32,
        value: i64,
    },
    Sleep {
        due: i64,
    },
    DirOpen {
        path: String,
        create: bool,
    },
    DirRemove {
        path: String,
    },
    FileSize {
        path: String,
    },
    FileRead {
        path: String,
        ptr: u32,
        len: u32,
        offset: u64,
    },
    FileWrite {
        path: String,
        ptr: u32,
        len: u32,
        offset: u64,
    },
}

struct Pending {
    op: i32,
    kind: PendingKind,
}

struct HostState {
    /// An app has handle 2 (Ui); a `fn main` program has only the log.
    app: bool,
    handles: Vec<(i32, Handle)>,
    next_handle: i32,
    next_op: i32,
    pending: Vec<Pending>,
    log: String,
    drawing: bool,
    picture: i32,
    next_tree: Vec<Node>,
    tree: Vec<Node>,
    now_ms: i64,
}

impl HostState {
    fn new(app: bool, uses: &[Handle]) -> Self {
        let mut state = Self {
            app,
            handles: Vec::new(),
            next_handle: 1,
            next_op: 0,
            pending: Vec::new(),
            log: String::new(),
            drawing: false,
            picture: 0,
            next_tree: Vec::new(),
            tree: Vec::new(),
            now_ms: clock_ms() as i64,
        };
        state.insert(LOG_HANDLE, Handle::Log);
        if app {
            state.insert(2, Handle::Ui);
        }
        let mut next = state.next_handle;
        for handle in uses {
            state.insert(next, handle.clone());
            next += 1;
        }
        state.next_handle = next;
        state
    }

    fn insert(&mut self, number: i32, handle: Handle) {
        self.handles.push((number, handle));
        if number >= self.next_handle {
            self.next_handle = number + 1;
        }
    }

    fn new_handle(&mut self, handle: Handle) -> i32 {
        let n = self.next_handle;
        self.next_handle += 1;
        self.handles.push((n, handle));
        n
    }

    fn get(&self, number: i32) -> Option<&Handle> {
        self.handles
            .iter()
            .find(|(n, _)| *n == number)
            .map(|(_, h)| h)
    }

    fn remove_handle(&mut self, number: i32) {
        self.handles.retain(|(n, _)| *n != number);
    }

    fn op(&mut self, kind: PendingKind) -> i32 {
        self.next_op += 1;
        let op = self.next_op;
        self.pending.push(Pending { op, kind });
        op
    }

    fn tick(&mut self) {
        let now = clock_ms() as i64;
        if now > self.now_ms {
            self.now_ms = now;
        }
    }
}

fn arg_i32(args: &[Value], i: usize) -> Result<i32, Trap> {
    args.get(i)
        .and_then(|v| v.as_i32())
        .ok_or(Trap::TypeMismatch)
}

fn arg_i64(args: &[Value], i: usize) -> Result<i64, Trap> {
    args.get(i)
        .and_then(|v| v.as_i64())
        .ok_or(Trap::TypeMismatch)
}

fn read_text(memory: &Memory, ptr: i32, len: i32) -> Result<String, Trap> {
    if len < 0 {
        return Err(Trap::Host("negative string length".into()));
    }
    let bytes = memory
        .read(ptr as u32 as usize, len as u32 as usize)
        .map_err(|_| Trap::Host("text is outside memory".into()))?;
    core::str::from_utf8(bytes)
        .map(ToString::to_string)
        .map_err(|_| Trap::Host("text is not UTF-8".into()))
}

fn valid_name(ptr: i32, len: i32, memory: &Memory) -> Result<String, i32> {
    let text = read_text(memory, ptr, len).map_err(|_| STATUS_INVALID)?;
    if text.is_empty()
        || text.starts_with('/')
        || text.contains('\0')
        || text.split('/').any(|part| part == ".." || part.is_empty())
    {
        return Err(STATUS_INVALID);
    }
    Ok(text)
}

fn join(base: &str, name: &str) -> String {
    format!("{base}/{name}")
}

fn require(state: &HostState, number: i32, want: fn(&Handle) -> bool) -> Result<(), Trap> {
    match state.get(number) {
        Some(h) if want(h) => Ok(()),
        Some(_) => Err(Trap::Host(format!("handle {number} has the wrong type"))),
        None => Err(Trap::Host(format!("unknown handle {number}"))),
    }
}

fn h_log(h: &Handle) -> bool {
    matches!(h, Handle::Log)
}
fn h_ui(h: &Handle) -> bool {
    matches!(h, Handle::Ui)
}
fn h_files(h: &Handle) -> bool {
    matches!(h, Handle::Files)
}
fn h_clock(h: &Handle) -> bool {
    matches!(h, Handle::Clock)
}
fn h_dir(h: &Handle) -> bool {
    matches!(h, Handle::Dir(_))
}
fn h_file(h: &Handle) -> bool {
    matches!(h, Handle::File(_))
}

impl Host for HostState {
    fn call(
        &mut self,
        module: &str,
        name: &str,
        args: &[Value],
        memory: &mut Memory,
    ) -> Result<Vec<Value>, Trap> {
        if module != "tindr" {
            return Err(Trap::UnsupportedImport);
        }
        match name {
            "log_write" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_log)?;
                let text = read_text(memory, arg_i32(args, 1)?, arg_i32(args, 2)?)?;
                self.log.push_str(&text);
                self.log.push('\n');
                Ok(Vec::new())
            }
            "ui_begin" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_ui)?;
                self.picture = arg_i32(args, 1)?;
                self.next_tree.clear();
                self.drawing = true;
                Ok(Vec::new())
            }
            "ui_node" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_ui)?;
                if !self.drawing {
                    return Err(Trap::Host("ui_node outside ui_begin".into()));
                }
                let (id, parent, kind) =
                    (arg_i32(args, 1)?, arg_i32(args, 2)?, arg_i32(args, 3)?);
                if !(1..=6).contains(&kind) {
                    return Err(Trap::Host(format!("unknown node kind {kind}")));
                }
                if self.next_tree.iter().any(|n| n.id == id) {
                    return Err(Trap::Host(format!("node id {id} is used twice")));
                }
                if parent != 0 && !self.next_tree.iter().any(|n| n.id == parent) {
                    return Err(Trap::Host(format!(
                        "node {id} has an unknown parent {parent}"
                    )));
                }
                let generation = self.picture;
                self.next_tree.push(Node {
                    id,
                    parent,
                    kind,
                    generation,
                    ..Node::default()
                });
                Ok(Vec::new())
            }
            "ui_text" | "ui_hint" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_ui)?;
                let id = arg_i32(args, 1)?;
                let value = read_text(memory, arg_i32(args, 2)?, arg_i32(args, 3)?)?;
                let node = self
                    .next_tree
                    .iter_mut()
                    .find(|n| n.id == id)
                    .ok_or_else(|| Trap::Host(format!("no node {id}")))?;
                if name == "ui_text" {
                    node.text = value;
                } else {
                    node.hint = value;
                }
                Ok(Vec::new())
            }
            "ui_prop" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_ui)?;
                let id = arg_i32(args, 1)?;
                let (prop, value) = (arg_i32(args, 2)?, arg_i32(args, 3)?);
                let node = self
                    .next_tree
                    .iter_mut()
                    .find(|n| n.id == id)
                    .ok_or_else(|| Trap::Host(format!("no node {id}")))?;
                node.props.push((prop, value));
                Ok(Vec::new())
            }
            "ui_on" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_ui)?;
                let id = arg_i32(args, 1)?;
                let (event, callback) = (arg_i32(args, 2)?, arg_i32(args, 3)?);
                let node = self
                    .next_tree
                    .iter_mut()
                    .find(|n| n.id == id)
                    .ok_or_else(|| Trap::Host(format!("no node {id}")))?;
                node.on.push((event, callback));
                Ok(Vec::new())
            }
            "ui_commit" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_ui)?;
                if !self.drawing {
                    return Err(Trap::Host("ui_commit outside ui_begin".into()));
                }
                self.tree = core::mem::take(&mut self.next_tree);
                self.drawing = false;
                Ok(Vec::new())
            }
            "files_dir" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_files)?;
                let name = valid_name(arg_i32(args, 1)?, arg_i32(args, 2)?, memory)
                    .map_err(|_| Trap::Host("files_dir: invalid name".into()))?;
                let n = self.new_handle(Handle::Dir(join(ROOT, &name)));
                Ok(vec![Value::i32(n)])
            }
            "dir_subdir" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_dir)?;
                let base = match self.get(h) {
                    Some(Handle::Dir(p)) => p.clone(),
                    _ => return Err(Trap::Host("dir_subdir: not a dir".into())),
                };
                let name = valid_name(arg_i32(args, 1)?, arg_i32(args, 2)?, memory)
                    .map_err(|_| Trap::Host("dir_subdir: invalid name".into()))?;
                let n = self.new_handle(Handle::Dir(join(&base, &name)));
                Ok(vec![Value::i32(n)])
            }
            "dir_close" => {
                let d = arg_i32(args, 0)?;
                require(self, d, h_dir)?;
                self.remove_handle(d);
                Ok(Vec::new())
            }
            "dir_open" | "dir_create" => {
                let create = name == "dir_create";
                let h = arg_i32(args, 0)?;
                require(self, h, h_dir)?;
                let base = match self.get(h) {
                    Some(Handle::Dir(p)) => p.clone(),
                    _ => return Err(Trap::Host("not a dir".into())),
                };
                let kind = match (arg_i32(args, 1), arg_i32(args, 2)) {
                    (Ok(ptr), Ok(len)) => match valid_name(ptr, len, memory) {
                        Ok(file_name) => self.op(PendingKind::DirOpen {
                            path: join(&base, &file_name),
                            create,
                        }),
                        Err(status) => self.op(PendingKind::Ready { status, value: 0 }),
                    },
                    _ => self.op(PendingKind::Ready {
                        status: STATUS_INVALID,
                        value: 0,
                    }),
                };
                Ok(vec![Value::i32(kind)])
            }
            "dir_remove" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_dir)?;
                let base = match self.get(h) {
                    Some(Handle::Dir(p)) => p.clone(),
                    _ => return Err(Trap::Host("not a dir".into())),
                };
                let kind = match (arg_i32(args, 1), arg_i32(args, 2)) {
                    (Ok(ptr), Ok(len)) => match valid_name(ptr, len, memory) {
                        Ok(name) => self.op(PendingKind::DirRemove {
                            path: join(&base, &name),
                        }),
                        Err(status) => self.op(PendingKind::Ready { status, value: 0 }),
                    },
                    _ => self.op(PendingKind::Ready {
                        status: STATUS_INVALID,
                        value: 0,
                    }),
                };
                Ok(vec![Value::i32(kind)])
            }
            "file_read" | "file_write" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_file)?;
                let path = match self.get(h) {
                    Some(Handle::File(p)) => p.clone(),
                    _ => return Err(Trap::Host("not a file".into())),
                };
                let ptr = arg_i32(args, 1)?;
                let len = arg_i32(args, 2)?;
                let offset = arg_i64(args, 3)?;
                let kind = if len < 0 || offset < 0 {
                    PendingKind::Ready {
                        status: STATUS_INVALID,
                        value: 0,
                    }
                } else if name == "file_write" {
                    PendingKind::FileWrite {
                        path,
                        ptr: ptr as u32,
                        len: len as u32,
                        offset: offset as u64,
                    }
                } else {
                    PendingKind::FileRead {
                        path,
                        ptr: ptr as u32,
                        len: len as u32,
                        offset: offset as u64,
                    }
                };
                let op = self.op(kind);
                Ok(vec![Value::i32(op)])
            }
            "file_size" => {
                let h = arg_i32(args, 0)?;
                require(self, h, h_file)?;
                let path = match self.get(h) {
                    Some(Handle::File(p)) => p.clone(),
                    _ => return Err(Trap::Host("not a file".into())),
                };
                let op = self.op(PendingKind::FileSize { path });
                Ok(vec![Value::i32(op)])
            }
            "file_close" => {
                let f = arg_i32(args, 0)?;
                require(self, f, h_file)?;
                self.remove_handle(f);
                Ok(Vec::new())
            }
            "file_size_now" | "file_read_now" | "clock_sleep_blocking" => Err(Trap::Host(format!(
                "{name}: blocking host functions are for services, not this app host"
            ))),
            "clock_now" | "clock_monotonic" => {
                let c = arg_i32(args, 0)?;
                require(self, c, h_clock)?;
                self.tick();
                let v = if name == "clock_now" {
                    self.now_ms
                } else {
                    self.now_ms * 1_000_000
                };
                Ok(vec![Value::i64(v)])
            }
            "clock_sleep" => {
                let c = arg_i32(args, 0)?;
                require(self, c, h_clock)?;
                let ms = arg_i64(args, 1)?;
                let due = self.now_ms + ms.max(0);
                let op = self.op(PendingKind::Sleep { due });
                Ok(vec![Value::i32(op)])
            }
            "gate_call" | "gate_attach" | "gate_reply" | "gate_reply_read" | "gate_close" => Err(
                Trap::Host("gate messaging is not connected in this host build".into()),
            ),
            "net_get" | "response_status" | "response_read" | "response_close" => Err(
                Trap::Host("net is not connected in this host build".into()),
            ),
            _ => Err(Trap::UnsupportedImport),
        }
    }
}

fn invoke(
    instance: &mut Instance<'static>,
    host: &mut HostState,
    name: &str,
    args: &[Value],
) -> Result<Vec<Value>, String> {
    instance.set_fuel(FUEL);
    instance
        .invoke(host, name, args)
        .map_err(|t| format!("{name}: {t}"))
}

fn drive(instance: &mut Instance<'static>, host: &mut HostState) -> Result<(), String> {
    loop {
        if host.pending.is_empty() {
            return Ok(());
        }
        let pending = host.pending.remove(0);
        let (status, value) = match pending.kind {
            PendingKind::Sleep { due } => {
                loop {
                    host.tick();
                    if host.now_ms >= due {
                        break;
                    }
                    yield_now();
                }
                (STATUS_OK, 0)
            }
            kind => complete(instance, host, kind)?,
        };
        invoke(
            instance,
            host,
            "resume",
            &[
                Value::i32(pending.op),
                Value::i32(status),
                Value::i64(value),
            ],
        )?;
    }
}

fn complete(
    instance: &mut Instance<'static>,
    host: &mut HostState,
    kind: PendingKind,
) -> Result<(i32, i64), String> {
    match kind {
        PendingKind::Ready { status, value } => Ok((status, value)),
        PendingKind::Sleep { .. } => Ok((STATUS_OK, 0)),
        PendingKind::DirOpen { path, create } => {
            if create {
                let _ = ensure_parent_dir(&path);
                let rc = fs_writepath(&path, b"");
                if is_err(rc) {
                    return Ok((STATUS_IO, 0));
                }
            } else if let Err(status) = fs_readpath(&path) {
                return Ok((status, 0));
            }
            let handle = host.new_handle(Handle::File(path));
            Ok((STATUS_OK, i64::from(handle)))
        }
        PendingKind::DirRemove { path } => {
            let rc = fs_remove(&path);
            if rc == 0 {
                Ok((STATUS_OK, 0))
            } else if rc == u64::MAX - 6 {
                Ok((STATUS_NOT_FOUND, 0))
            } else {
                Ok((STATUS_IO, 0))
            }
        }
        PendingKind::FileSize { path } => match fs_readpath(&path) {
            Ok(data) => Ok((STATUS_OK, data.len() as i64)),
            Err(status) => Ok((status, 0)),
        },
        PendingKind::FileRead {
            path,
            ptr,
            len,
            offset,
        } => match fs_readpath(&path) {
            Ok(data) => {
                let start = (offset as usize).min(data.len());
                let n = (data.len() - start).min(len as usize);
                if instance
                    .memory_mut()
                    .write(ptr as usize, &data[start..start + n])
                    .is_err()
                {
                    return Ok((STATUS_INVALID, 0));
                }
                Ok((STATUS_OK, n as i64))
            }
            Err(status) => Ok((status, 0)),
        },
        PendingKind::FileWrite {
            path,
            ptr,
            len,
            offset,
        } => {
            let bytes = match instance.memory().read(ptr as usize, len as usize) {
                Ok(b) => b.to_vec(),
                Err(_) => return Ok((STATUS_INVALID, 0)),
            };
            let mut data = fs_readpath(&path).unwrap_or_default();
            let start = offset as usize;
            let end = match start.checked_add(bytes.len()) {
                Some(e) if e <= MAX_FILE => e,
                _ => return Ok((STATUS_IO, 0)),
            };
            if data.len() < end {
                data.resize(end, 0);
            }
            data[start..end].copy_from_slice(&bytes);
            let rc = fs_writepath(&path, &data);
            if is_err(rc) {
                return Ok((STATUS_IO, 0));
            }
            Ok((STATUS_OK, bytes.len() as i64))
        }
    }
}

fn initrd_file(name: &str) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; 256 * 1024];
    let rc = zelqa_rt::initrd_read(name, &mut buf);
    if is_err(rc) {
        return Err(format!("initrd {name} missing ({rc})"));
    }
    buf.truncate(rc as usize);
    Ok(buf)
}

fn load(wasm: Vec<u8>) -> Result<Instance<'static>, String> {
    Instance::from_owned(wasm, FUEL).map_err(|e| format!("load: {e}"))
}

fn live(instance: &mut Instance<'static>, host: &mut HostState) -> Result<i32, String> {
    if instance.export_func(LIVE_EXPORT).is_none() {
        return Ok(0);
    }
    let values = invoke(instance, host, LIVE_EXPORT, &[])?;
    values
        .first()
        .and_then(|v| v.as_i32())
        .ok_or_else(|| "varde_live did not return an i32".to_string())
}

fn check_live_zero(
    instance: &mut Instance<'static>,
    host: &mut HostState,
) -> Result<(), String> {
    let count = live(instance, host)?;
    if count != 0 {
        return Err(format!("varde_live is {count}, expected 0"));
    }
    Ok(())
}

fn has_text(host: &HostState, text: &str) -> bool {
    host.tree.iter().any(|n| n.kind == 3 && n.text == text)
}

fn press(
    instance: &mut Instance<'static>,
    host: &mut HostState,
    title: &str,
) -> Result<(), String> {
    let node = host
        .tree
        .iter()
        .find(|n| n.kind == 4 && n.text == title)
        .cloned()
        .ok_or_else(|| format!("no button {title:?} in the tree"))?;
    let (_, callback) = node
        .on
        .iter()
        .find(|(event, _)| *event == 1)
        .copied()
        .ok_or_else(|| format!("button {title:?} has no press handler"))?;
    invoke(
        instance,
        host,
        "ui_event",
        &[
            Value::i32(callback),
            Value::i32(node.generation),
            Value::i32(0),
            Value::i32(0),
        ],
    )?;
    drive(instance, host)
}

fn run_hello() -> Result<(), String> {
    let wasm = initrd_file("apps/varde/hello.wasm")?;
    let mut instance = load(wasm)?;
    let mut host = HostState::new(false, &[]);
    invoke(&mut instance, &mut host, "main", &[])?;
    drive(&mut instance, &mut host)?;
    if host.log != "hei fra varde\n42\n" {
        return Err(format!("hello log was {:?}", host.log));
    }
    check_live_zero(&mut instance, &mut host)?;
    Ok(())
}

fn run_teller() -> Result<(), String> {
    let wasm = initrd_file("apps/varde/teller.wasm")?;
    let mut instance = load(wasm)?;
    let mut host = HostState::new(true, &[]);
    invoke(&mut instance, &mut host, "start", &[])?;
    drive(&mut instance, &mut host)?;
    if !has_text(&host, "Trykk: 0") {
        return Err("teller did not draw Trykk: 0".into());
    }
    press(&mut instance, &mut host, "Øk")?;
    if !has_text(&host, "Trykk: 1") {
        return Err("teller did not draw Trykk: 1 after Øk".into());
    }
    let base = live(&mut instance, &mut host)?;
    press(&mut instance, &mut host, "Øk")?;
    if !has_text(&host, "Trykk: 2") {
        return Err("teller did not draw Trykk: 2 after two presses".into());
    }
    let after = live(&mut instance, &mut host)?;
    if after != base {
        return Err(format!("teller live grew from {base} to {after}"));
    }
    Ok(())
}

fn run_filer() -> Result<(), String> {
    let wasm = initrd_file("apps/varde/filer.wasm")?;
    let mut instance = load(wasm)?;
    let mut host = HostState::new(true, &[Handle::Files]);
    invoke(&mut instance, &mut host, "start", &[])?;
    drive(&mut instance, &mut host)?;
    if !has_text(&host, "-") {
        return Err("filer did not draw its initial state".into());
    }
    press(&mut instance, &mut host, "Skriv")?;
    if !has_text(&host, "skrevet") {
        return Err("filer did not report skrevet after Skriv".into());
    }
    let stored =
        fs_readpath("/varde/notater/a.txt").map_err(|_| "file was not created".to_string())?;
    if stored != b"hei fra varde" {
        return Err("file contents on the kernel FS are wrong".into());
    }
    press(&mut instance, &mut host, "Les")?;
    if !has_text(&host, "hei fra varde") {
        return Err("filer did not show the text read from the file".into());
    }
    let base = live(&mut instance, &mut host)?;
    press(&mut instance, &mut host, "Les")?;
    if !has_text(&host, "hei fra varde") {
        return Err("filer lost the text after the second Les".into());
    }
    let after = live(&mut instance, &mut host)?;
    if after != base {
        return Err(format!("filer live grew from {base} to {after}"));
    }
    Ok(())
}

fn run_klokke() -> Result<(), String> {
    let wasm = initrd_file("apps/varde/klokke.wasm")?;
    let mut instance = load(wasm)?;
    let mut host = HostState::new(true, &[Handle::Clock]);
    invoke(&mut instance, &mut host, "start", &[])?;
    drive(&mut instance, &mut host)?;
    if !has_text(&host, "-") {
        return Err("klokke did not draw its initial state".into());
    }
    let before = clock_ms();
    press(&mut instance, &mut host, "Vent")?;
    let elapsed = clock_ms().saturating_sub(before);
    if !has_text(&host, "true") {
        return Err("klokke did not see the clock move forward".into());
    }
    if elapsed < 5 {
        return Err(format!("clock_sleep returned after {elapsed} ms, expected >= 5"));
    }
    let base = live(&mut instance, &mut host)?;
    press(&mut instance, &mut host, "Vent")?;
    let after = live(&mut instance, &mut host)?;
    if after != base {
        return Err(format!("klokke live grew from {base} to {after}"));
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let _ = fs_mkdir(ROOT);
    run_hello()?;
    run_teller()?;
    run_filer()?;
    run_klokke()?;
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    match run() {
        Ok(()) => {
            say("varde-ok");
            0
        }
        Err(why) => {
            let bytes = why.as_bytes();
            let mut at = 0usize;
            while at < bytes.len() {
                let end = (at + 200).min(bytes.len());
                if let Ok(chunk) = core::str::from_utf8(&bytes[at..end]) {
                    say(chunk);
                }
                at = end;
            }
            say("varde-bad");
            1
        }
    }
}
