// SPDX-License-Identifier: Apache-2.0
//! The functions a module can call. Every one takes a handle, and a handle the module was
//! not given stops it: a module cannot be trusted to ask only for what is its own.

use crate::tree::Tree;
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use varde_wasm::{Host, Memory, Trap, Value};

/// The answer of a host function that can fail, as the contract numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    NotFound = 1,
    Denied = 2,
    BadArgument = 3,
    Io = 4,
    Closed = 5,
}

/// One name in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    /// When it was last written, in milliseconds since 1970; 0 when nobody knows.
    pub changed: i64,
}

/// What the machine does for an app. Paths are absolute and come from here, never from the
/// app: it only names things below a folder it was given.
pub trait System {
    /// Milliseconds since 1970.
    fn wall_ms(&self) -> i64;
    /// Nanoseconds from a clock that never goes backwards.
    fn monotonic_ns(&self) -> i64;
    fn log(&mut self, line: &str);
    fn read(&mut self, path: &str) -> Result<Vec<u8>, Status>;
    /// Replaces the file, or makes it.
    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), Status>;
    fn remove(&mut self, path: &str) -> Result<(), Status>;
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, Status>;
    fn make_folder(&mut self, path: &str) -> Result<(), Status>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Status>;
}

/// A right an app can ask for with `uses`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    Clock,
    /// A storage area of its own.
    Files,
}

impl Grant {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "Clock" => Grant::Clock,
            "Files" => Grant::Files,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Handle {
    Log,
    Ui,
    Clock,
    /// The app's own storage area, below this path.
    Files(String),
    Dir(String),
    File(String),
}

/// An operation that is not answered yet.
#[derive(Debug, Clone, Copy)]
struct Pending {
    op: i32,
    /// `monotonic_ns` when it is to be answered.
    due: i64,
    status: i32,
    value: i64,
}

/// The largest file an app can read or write here.
const MAX_FILE: usize = 16 << 20;
/// Handles one app can have at a time.
const MAX_HANDLES: usize = 1024;

pub(crate) struct HostState {
    pub system: Box<dyn System>,
    handles: Vec<(i32, Handle)>,
    next_handle: i32,
    next_op: i32,
    pending: Vec<Pending>,
    /// The picture being described.
    drawing: Option<Tree>,
    /// What the app was told is in a folder, by handle, while it reads on in it.
    listings: Vec<(i32, Vec<Entry>)>,
    pub tree: Tree,
    /// A new picture has come since somebody last looked.
    pub changed: bool,
}

impl core::fmt::Debug for HostState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "HostState({} handles)", self.handles.len())
    }
}

type Answer = Result<Vec<Value>, Trap>;

fn wrong(why: impl Into<String>) -> Trap {
    Trap::Host(why.into())
}

fn int(args: &[Value], i: usize) -> Result<i32, Trap> {
    args.get(i)
        .and_then(|v| v.as_i32())
        .ok_or(Trap::TypeMismatch)
}

fn long(args: &[Value], i: usize) -> Result<i64, Trap> {
    args.get(i)
        .and_then(|v| v.as_i64())
        .ok_or(Trap::TypeMismatch)
}

fn bytes(memory: &Memory, args: &[Value], i: usize) -> Result<Vec<u8>, Trap> {
    let (at, len) = (int(args, i)? as u32, int(args, i + 1)?);
    let len = usize::try_from(len).map_err(|_| wrong("a length is negative"))?;
    memory
        .read(at as usize, len)
        .map(<[u8]>::to_vec)
        .map_err(|_| wrong("data is outside the app's memory"))
}

fn text(memory: &Memory, args: &[Value], i: usize) -> Result<String, Trap> {
    String::from_utf8(bytes(memory, args, i)?).map_err(|_| wrong("text is not UTF-8"))
}

/// A name below a folder, never above or beside it.
fn is_safe(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\0', '\n', '\t'])
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

impl HostState {
    /// `home` is where the storage area of the app lies.
    pub fn new(uses: &[Grant], home: &str, system: Box<dyn System>) -> Self {
        let mut state = Self {
            system,
            handles: vec![(varde_rt::LOG_HANDLE, Handle::Log), (2, Handle::Ui)],
            next_handle: 3,
            next_op: 0,
            pending: Vec::new(),
            drawing: None,
            listings: Vec::new(),
            tree: Tree::default(),
            changed: false,
        };
        for right in uses {
            let handle = match right {
                Grant::Clock => Handle::Clock,
                Grant::Files => Handle::Files(home.into()),
            };
            // Few enough to always have room.
            let _ = state.give(handle);
        }
        state
    }

    /// A new handle, or 0 when the app has too many.
    fn give(&mut self, handle: Handle) -> i32 {
        if self.handles.len() >= MAX_HANDLES {
            return 0;
        }
        let number = self.next_handle;
        self.next_handle += 1;
        self.handles.push((number, handle));
        number
    }

    fn handle(&self, args: &[Value]) -> Result<Handle, Trap> {
        let number = int(args, 0)?;
        self.handles
            .iter()
            .find(|h| h.0 == number)
            .map(|h| h.1.clone())
            .ok_or_else(|| wrong(format!("there is no handle {number}")))
    }

    fn close(&mut self, args: &[Value]) -> Answer {
        let number = int(args, 0)?;
        self.handles.retain(|h| h.0 != number);
        self.listings.retain(|l| l.0 != number);
        Ok(Vec::new())
    }

    /// Starts an operation whose answer is known already.
    fn answer(&mut self, answer: Result<i64, Status>) -> Answer {
        self.later(0, answer)
    }

    fn later(&mut self, due: i64, answer: Result<i64, Status>) -> Answer {
        self.next_op += 1;
        let (status, value) = match answer {
            Ok(value) => (0, value),
            Err(status) => (status as i32, 0),
        };
        self.pending.push(Pending {
            op: self.next_op,
            due,
            status,
            value,
        });
        Ok(vec![Value::i32(self.next_op)])
    }

    /// The next operation that is due, as the arguments of `resume`.
    pub fn take_due(&mut self) -> Option<[Value; 3]> {
        let now = self.system.monotonic_ns();
        let due = self.pending.iter().enumerate().filter(|p| p.1.due <= now);
        // The one that has waited longest first.
        let at = due.min_by_key(|p| (p.1.due, p.1.op))?.0;
        let done = self.pending.remove(at);
        Some([
            Value::i32(done.op),
            Value::i32(done.status),
            Value::i64(done.value),
        ])
    }

    /// How long until something is due, in nanoseconds.
    pub fn next_due(&self) -> Option<i64> {
        let now = self.system.monotonic_ns();
        self.pending.iter().map(|p| (p.due - now).max(0)).min()
    }

    fn ui(&mut self, name: &str, args: &[Value], memory: &Memory) -> Answer {
        if name == "ui_begin" {
            self.drawing = Some(Tree::new(int(args, 1)?));
            return Ok(Vec::new());
        }
        let Some(tree) = &mut self.drawing else {
            return Err(wrong(format!("{name} outside a picture")));
        };
        if name == "ui_commit" {
            self.tree = self.drawing.take().unwrap_or_default();
            self.changed = true;
            return Ok(Vec::new());
        }
        let id = int(args, 1)?;
        let known = match name {
            "ui_node" => {
                tree.add(id, int(args, 2)?, int(args, 3)?).map_err(wrong)?;
                true
            }
            "ui_prop" => tree.set_prop(id, int(args, 2)?, int(args, 3)?),
            "ui_on" => tree.set_callback(id, int(args, 2)?, int(args, 3)?),
            _ => tree.set_text(id, text(memory, args, 2)?, name == "ui_hint"),
        };
        if known {
            Ok(Vec::new())
        } else {
            Err(wrong(format!("{name} for a node that is not there")))
        }
    }

    fn folder(&mut self, name: &str, base: &str, args: &[Value], memory: &Memory) -> Answer {
        let wanted = text(memory, args, 1)?;
        let safe = is_safe(&wanted);
        let path = format!("{base}/{wanted}");
        match name {
            "files_dir" | "dir_subdir" => {
                if !safe {
                    return Err(wrong(format!("{name}: a name that is not allowed")));
                }
                Ok(vec![Value::i32(self.give(Handle::Dir(path)))])
            }
            _ if !safe => self.answer(Err(Status::BadArgument)),
            "dir_open" => {
                let found = self.system.read(&path).map(|_| ());
                self.opened(found, path)
            }
            "dir_make" => {
                let made = match self.exists(&path) {
                    true => Err(Status::Denied),
                    false => self
                        .make_way(base)
                        .and_then(|()| self.system.make_folder(&path)),
                };
                self.answer(made.map(|()| 0))
            }
            "dir_create" => {
                let made = self
                    .make_way(base)
                    .and_then(|()| self.system.write(&path, b""));
                self.opened(made, path)
            }
            _ => {
                let gone = self.system.remove(&path).map(|()| 0);
                self.answer(gone)
            }
        }
    }

    fn exists(&mut self, path: &str) -> bool {
        self.system.list(path).is_ok() || self.system.read(path).is_ok()
    }

    /// Whole entries from number `from`, each ended by a NUL. The list is made when the app
    /// asks from the start, so that all of it is from the same moment.
    fn list(&mut self, base: &str, args: &[Value], memory: &mut Memory) -> Answer {
        let (handle, from) = (int(args, 0)?, int(args, 1)?);
        let (at, room) = (int(args, 2)? as u32 as usize, int(args, 3)?);
        let (Ok(from), Ok(room)) = (usize::try_from(from), usize::try_from(room)) else {
            return self.answer(Err(Status::BadArgument));
        };
        if from == 0 {
            // A folder nobody has written in yet is empty.
            let _ = self.make_way(base);
            self.listings.retain(|l| l.0 != handle);
            match self.system.list(base) {
                Ok(entries) => self.listings.push((handle, entries)),
                Err(status) => return self.answer(Err(status)),
            }
        }
        let known = self.listings.iter().find(|l| l.0 == handle);
        let rest = known.and_then(|l| l.1.get(from..)).unwrap_or(&[]);
        let mut out = String::new();
        for entry in rest {
            let kind = if entry.folder { 'm' } else { 'f' };
            let (size, changed) = (entry.size, entry.changed);
            let line = format!("{kind}\t{size}\t{changed}\t{}\0", entry.name);
            if out.len() + line.len() > room {
                break;
            }
            out.push_str(&line);
        }
        if out.is_empty() && !rest.is_empty() {
            return self.answer(Err(Status::BadArgument));
        }
        let written = memory.write(at, out.as_bytes());
        self.answer(match written {
            Ok(()) => Ok(out.len() as i64),
            Err(_) => Err(Status::BadArgument),
        })
    }

    fn rename(&mut self, base: &str, args: &[Value], memory: &Memory) -> Answer {
        let names = text(memory, args, 1)?;
        let cut = usize::try_from(int(args, 3)?).ok();
        let Some((old, new)) = cut.and_then(|cut| names.split_at_checked(cut)) else {
            return self.answer(Err(Status::BadArgument));
        };
        let Handle::Dir(to) = self.handle(&args[4..])? else {
            return Err(wrong("dir_rename: that is not a folder"));
        };
        if !is_safe(old) || !is_safe(new) {
            return self.answer(Err(Status::BadArgument));
        }
        let (old, new) = (format!("{base}/{old}"), format!("{to}/{new}"));
        let done = if !self.exists(&old) {
            Err(Status::NotFound)
        } else if self.exists(&new) || new.starts_with(&format!("{old}/")) {
            Err(Status::Denied)
        } else {
            self.system.rename(&old, &new)
        };
        self.answer(done.map(|()| 0))
    }

    /// Makes the folder and all above it. That it is there already is as good.
    fn make_way(&mut self, folder: &str) -> Result<(), Status> {
        let ends = folder.match_indices('/').map(|m| m.0).skip(1);
        for end in ends.chain([folder.len()]) {
            let _ = self.system.make_folder(&folder[..end]);
        }
        self.system.list(folder).map(|_| ())
    }

    fn opened(&mut self, result: Result<(), Status>, path: String) -> Answer {
        let answer = result.and_then(|()| match self.give(Handle::File(path)) {
            0 => Err(Status::Io),
            handle => Ok(i64::from(handle)),
        });
        self.answer(answer)
    }

    fn file(&mut self, name: &str, path: &str, args: &[Value], memory: &mut Memory) -> Answer {
        match name {
            "file_size" => {
                let size = self.system.read(path).map(|d| d.len() as i64);
                self.answer(size)
            }
            "file_read" => {
                let (at, len) = (int(args, 1)? as u32 as usize, int(args, 2)?);
                let (Ok(len), Ok(from)) = (usize::try_from(len), usize::try_from(long(args, 3)?))
                else {
                    return self.answer(Err(Status::BadArgument));
                };
                let read = self.system.read(path).and_then(|data| {
                    let rest = data.get(from..).unwrap_or(&[]);
                    let part = &rest[..rest.len().min(len)];
                    memory
                        .write(at, part)
                        .map(|()| part.len() as i64)
                        .map_err(|_| Status::BadArgument)
                });
                self.answer(read)
            }
            _ => {
                let new = bytes(memory, args, 1)?;
                let Ok(from) = usize::try_from(long(args, 3)?) else {
                    return self.answer(Err(Status::BadArgument));
                };
                let end = from.saturating_add(new.len());
                if end > MAX_FILE {
                    return self.answer(Err(Status::Io));
                }
                let written = self.system.read(path).and_then(|mut data| {
                    data.resize(data.len().max(end), 0);
                    data[from..end].copy_from_slice(&new);
                    self.system.write(path, &data)
                });
                self.answer(written.map(|()| new.len() as i64))
            }
        }
    }
}

impl Host for HostState {
    fn call(&mut self, module: &str, name: &str, args: &[Value], memory: &mut Memory) -> Answer {
        if module != "tindr" {
            return Err(Trap::UnsupportedImport);
        }
        let handle = self.handle(args)?;
        match (name, handle) {
            ("log_write", Handle::Log) => {
                let line = text(memory, args, 1)?;
                self.system.log(&line);
                Ok(Vec::new())
            }
            (
                "ui_begin" | "ui_node" | "ui_text" | "ui_hint" | "ui_prop" | "ui_on" | "ui_commit",
                Handle::Ui,
            ) => self.ui(name, args, memory),
            ("clock_now", Handle::Clock) => Ok(vec![Value::i64(self.system.wall_ms())]),
            ("clock_monotonic", Handle::Clock) => Ok(vec![Value::i64(self.system.monotonic_ns())]),
            ("clock_sleep", Handle::Clock) => {
                let ns = long(args, 1)?.max(0).saturating_mul(1_000_000);
                let due = self.system.monotonic_ns().saturating_add(ns);
                self.later(due, Ok(0))
            }
            ("files_dir", Handle::Files(base))
            | (
                "dir_subdir" | "dir_open" | "dir_create" | "dir_remove" | "dir_make",
                Handle::Dir(base),
            ) => self.folder(name, &base, args, memory),
            ("dir_list", Handle::Dir(base)) => self.list(&base, args, memory),
            ("dir_rename", Handle::Dir(base)) => self.rename(&base, args, memory),
            ("file_read" | "file_write" | "file_size", Handle::File(path)) => {
                self.file(name, &path, args, memory)
            }
            ("dir_close", Handle::Dir(_)) | ("file_close", Handle::File(_)) => self.close(args),
            _ => Err(wrong(format!("{name} is not for that handle"))),
        }
    }
}
