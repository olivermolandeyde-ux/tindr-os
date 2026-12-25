// SPDX-License-Identifier: Apache-2.0
//! M9 Unix layer: RAM-backed ZelqaFS and file handles exposed through syscalls.
use crate::ipc::World;
use crate::sync::SpinLock;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_experience::timetravel::{Revision, Timeline};
use zelqa_fs::{BLOCK_SIZE, BlockDevice, Error as FsError, FileSystem};
use zelqa_sched::{
    ERR_AGAIN, ERR_BAD_HANDLE, ERR_BUSY, ERR_DENIED, ERR_FAULT, ERR_NOMEM, ERR_NOT_FOUND, ERR_PIPE,
    ERR_TOO_BIG,
};
use zelqa_update::ab::Slot;
use zelqa_update::{SystemImage, Version};

const ERR_IO: u64 = u64::MAX - 9;
const RAM_BLOCKS: usize = 512;
/// Separate userdata volume mounted at `/home` (4 MiB). The data disk keeps two copies
/// of all of it, so a disk of 8 MiB holds it.
const HOME_BLOCKS: usize = 1024;
/// The most one read or write can move: more than the largest file of the file system.
const MAX_IO: u64 = 2 * 1024 * 1024;
/// Bytes one pipe can hold before a writer gets `ERR_AGAIN`.
const PIPE_CAP: usize = 256 * 1024;

struct RamDisk {
    data: Vec<u8>,
}

impl RamDisk {
    fn new(blocks: usize) -> Self {
        Self {
            data: vec![0u8; blocks * BLOCK_SIZE],
        }
    }
}

impl BlockDevice for RamDisk {
    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), FsError> {
        let start = usize::try_from(block)
            .ok()
            .and_then(|b| b.checked_mul(BLOCK_SIZE))
            .ok_or(FsError::Io)?;
        let end = start.checked_add(BLOCK_SIZE).ok_or(FsError::Io)?;
        if end > self.data.len() {
            return Err(FsError::Io);
        }
        out.copy_from_slice(&self.data[start..end]);
        Ok(())
    }
    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), FsError> {
        let start = usize::try_from(block)
            .ok()
            .and_then(|b| b.checked_mul(BLOCK_SIZE))
            .ok_or(FsError::Io)?;
        let end = start.checked_add(BLOCK_SIZE).ok_or(FsError::Io)?;
        if end > self.data.len() {
            return Err(FsError::Io);
        }
        self.data[start..end].copy_from_slice(data);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), FsError> {
        Ok(())
    }
    fn block_count(&self) -> Option<u64> {
        Some((self.data.len() / BLOCK_SIZE) as u64)
    }
}

struct Handle {
    owner: u32,
    path: String,
    data: Vec<u8>,
    offset: u64,
    writable: bool,
    dirty: bool,
    /// True for a handle opened read-only on the virtual `/system` volume.
    readonly_system: bool,
    /// True when the handle belongs to the separate `/home` userdata volume.
    on_home: bool,
}

/// Maps a `/home` path to a path inside the separate userdata volume.
fn home_rel(path: &str) -> Option<Result<String, u64>> {
    if path == "/home" {
        return Some(Ok(String::from("/")));
    }
    let rest = path.strip_prefix("/home/")?;
    if rest.is_empty()
        || rest
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Some(Err(ERR_FAULT));
    }
    Some(Ok(format!("/{rest}")))
}

/// Returns `(on_home, mapped_path)` for a filesystem path.
fn map_path(path: &str) -> Result<(bool, String), u64> {
    match home_rel(path) {
        Some(rel) => Ok((true, rel?)),
        None => Ok((false, String::from(path))),
    }
}

/// A validated ZELSYS1 system image selected for the read-only `/system` view.
struct SystemView {
    bytes: Vec<u8>,
    slot: Slot,
}

/// Metadata of the installed read-only system image.
#[derive(Clone, Copy, Debug)]
pub struct SystemInfo {
    pub version: Version,
    pub build_id: u64,
    pub files: usize,
    pub slot: Slot,
}

fn system_rel_path(path: &str) -> Option<&str> {
    if path == "/system" {
        Some("")
    } else {
        path.strip_prefix("/system/")
    }
}

fn is_system_path(path: &str) -> bool {
    system_rel_path(path).is_some()
}

fn system_rel_valid(rel: &str) -> bool {
    if rel.is_empty() {
        return true;
    }
    if rel.starts_with('/') || rel.ends_with('/') {
        return false;
    }
    rel.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn system_dir_exists(image: &SystemImage<'_>, rel: &str) -> bool {
    if rel.is_empty() {
        return true;
    }
    for index in 0..image.file_count() {
        let Some(file) = image.file(index) else {
            continue;
        };
        let path = file.path.as_bytes();
        let wanted = rel.as_bytes();
        if path.len() > wanted.len() && path.starts_with(wanted) && path[wanted.len()] == b'/' {
            return true;
        }
    }
    false
}

const SYSTEM_VERSION_FILE: &str = "version";
const SYSTEM_SLOT_FILE: &str = "slot";

impl SystemView {
    fn image(&self) -> Result<SystemImage<'_>, u64> {
        SystemImage::parse(&self.bytes).map_err(|_| ERR_FAULT)
    }

    fn virtual_file(&self, rel: &str) -> Option<Result<Vec<u8>, u64>> {
        match rel {
            SYSTEM_VERSION_FILE => Some(self.image().map(|image| {
                let mut out = image.version_text().as_bytes().to_vec();
                out.push(b'\n');
                out
            })),
            SYSTEM_SLOT_FILE => Some(Ok(vec![
                match self.slot {
                    Slot::A => b'A',
                    Slot::B => b'B',
                },
                b'\n',
            ])),
            _ => None,
        }
    }

    fn read(&self, rel: &str) -> Result<Vec<u8>, u64> {
        if !system_rel_valid(rel) || rel.is_empty() {
            return Err(ERR_NOT_FOUND);
        }
        if let Some(file) = self.virtual_file(rel) {
            return file;
        }
        let image = self.image()?;
        image
            .read(rel)
            .map(|data| data.to_vec())
            .ok_or(ERR_NOT_FOUND)
    }

    fn stat(&self, rel: &str) -> Result<(u8, u64), u64> {
        if !system_rel_valid(rel) {
            return Err(ERR_NOT_FOUND);
        }
        if rel.is_empty() {
            return Ok((zelqa_fs::KIND_DIR, 0));
        }
        if let Some(file) = self.virtual_file(rel) {
            return file.map(|data| (zelqa_fs::KIND_FILE, data.len() as u64));
        }
        let image = self.image()?;
        if let Some(file) = image.find(rel) {
            return Ok((zelqa_fs::KIND_FILE, file.data.len() as u64));
        }
        if system_dir_exists(&image, rel) {
            Ok((zelqa_fs::KIND_DIR, 0))
        } else {
            Err(ERR_NOT_FOUND)
        }
    }

    fn list(&self, rel: &str) -> Result<Vec<u8>, u64> {
        if !system_rel_valid(rel) {
            return Err(ERR_NOT_FOUND);
        }
        let image = self.image()?;
        if !system_dir_exists(&image, rel) {
            return Err(ERR_NOT_FOUND);
        }
        let prefix = if rel.is_empty() {
            String::new()
        } else {
            let mut p = String::from(rel);
            p.push('/');
            p
        };
        let mut names: Vec<(String, bool)> = Vec::new();
        for index in 0..image.file_count() {
            let Some(file) = image.file(index) else {
                continue;
            };
            let Some(rest) = file.path.strip_prefix(&prefix) else {
                continue;
            };
            let (first, dir) = match rest.find('/') {
                Some(pos) => (&rest[..pos], true),
                None => (rest, false),
            };
            if !names.iter().any(|(name, _)| name == first) {
                names.push((String::from(first), dir));
            }
        }
        if rel.is_empty() {
            names.retain(|(name, _)| name != SYSTEM_VERSION_FILE && name != SYSTEM_SLOT_FILE);
            names.push((String::from(SYSTEM_SLOT_FILE), false));
            names.push((String::from(SYSTEM_VERSION_FILE), false));
        }
        names.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        let mut out = Vec::new();
        for (name, dir) in names {
            out.extend_from_slice(name.as_bytes());
            if dir {
                out.push(b'/');
            }
            out.push(b'\n');
        }
        Ok(out)
    }
}

struct Pipe {
    buf: Vec<u8>,
}

/// One open end of a pipe, owned by a Task. `write` selects the write end.
struct PipeEnd {
    pipe: usize,
    task: u32,
    write: bool,
}

/// Maximum number of files that keep a revision history (M20 T3).
const MAX_HISTORY_FILES: usize = 64;
/// The most all old versions together may take of the kernel's memory.
const MAX_HISTORY_BYTES: usize = 4 << 20;

/// Revision history of one user file: metadata from `zelqa-experience` and the
/// stored content of each revision, kept in lock step with the timeline.
struct FileHistory {
    path: String,
    timeline: Timeline,
    contents: Vec<Vec<u8>>,
}

struct UnixState {
    fs: Option<FileSystem<RamDisk>>,
    /// Separate userdata volume mounted at `/home`.
    home: Option<FileSystem<RamDisk>>,
    /// Read-only system volume selected from a ZELSYS1 slot, when installed.
    system: Option<SystemView>,
    handles: Vec<Option<Handle>>,
    pipes: Vec<Option<Pipe>>,
    ends: Vec<PipeEnd>,
    /// M20 T3: per-file revision history, oldest file first.
    history: Vec<FileHistory>,
}

impl UnixState {
    const fn new() -> Self {
        Self {
            fs: None,
            home: None,
            system: None,
            handles: Vec::new(),
            pipes: Vec::new(),
            ends: Vec::new(),
            history: Vec::new(),
        }
    }

    /// Records `data` as a new revision of `path` labeled `label`. Timestamps
    /// come from the kernel clock and are made strictly increasing per path.
    fn record_history(&mut self, path: &str, label: &str, data: &[u8]) {
        if data.len() as u64 > MAX_IO {
            return;
        }
        if !self.history.iter().any(|h| h.path == path) {
            if self.history.len() >= MAX_HISTORY_FILES {
                self.history.remove(0);
            }
            self.history.push(FileHistory {
                path: String::from(path),
                timeline: Timeline::new(path),
                contents: Vec::new(),
            });
        }
        let stamp = {
            let mut stamp = crate::time::now();
            if let Some(entry) = self.history.iter().find(|h| h.path == path)
                && let Some(last) = entry.timeline.newest()
                && stamp <= last.timestamp
            {
                stamp = last.timestamp.saturating_add(1);
            }
            stamp
        };
        let Some(entry) = self.history.iter_mut().find(|h| h.path == path) else {
            return;
        };
        let before = entry.timeline.len();
        let accepted = entry.timeline.record(stamp, label, data);
        if accepted && entry.timeline.len() > before {
            entry.contents.push(data.to_vec());
        }
        while entry.contents.len() > entry.timeline.len() {
            entry.contents.remove(0);
        }
        self.trim_history();
    }

    fn history_bytes(&self) -> usize {
        let all = self.history.iter().flat_map(|h| &h.contents);
        all.map(Vec::len).sum()
    }

    /// Lets the oldest versions of the files longest in the list go, until the rest
    /// fit. The last version of the last file stays: one is never more than `MAX_IO`.
    fn trim_history(&mut self) {
        while self.history_bytes() > MAX_HISTORY_BYTES {
            let alone = self.history.len() == 1;
            let Some(first) = self.history.first_mut() else {
                return;
            };
            if first.contents.len() > 1 {
                first.contents.remove(0);
                first.timeline.forget_oldest();
            } else if alone {
                return;
            } else {
                self.history.remove(0);
            }
        }
    }

    fn fs(&mut self) -> Result<&mut FileSystem<RamDisk>, u64> {
        if self.fs.is_none() {
            let dev = RamDisk::new(RAM_BLOCKS);
            self.fs = Some(FileSystem::format(dev).map_err(map_err)?);
        }
        self.fs.as_mut().ok_or(ERR_IO)
    }

    fn home(&mut self) -> Result<&mut FileSystem<RamDisk>, u64> {
        if self.home.is_none() {
            let dev = RamDisk::new(HOME_BLOCKS);
            self.home = Some(FileSystem::format(dev).map_err(map_err)?);
        }
        self.home.as_mut().ok_or(ERR_IO)
    }

    fn volume(&mut self, on_home: bool) -> Result<&mut FileSystem<RamDisk>, u64> {
        if on_home { self.home() } else { self.fs() }
    }
}

static UNIX: SpinLock<UnixState> = SpinLock::new(UnixState::new());

fn map_err(e: FsError) -> u64 {
    match e {
        FsError::Io => ERR_IO,
        FsError::Corrupt => ERR_FAULT,
        FsError::BadFormat => ERR_NOT_FOUND,
        FsError::CacheFull => ERR_BUSY,
        FsError::NoSpace => ERR_NOMEM,
        // It is there, and may not go: apps are told it is refused.
        FsError::NotEmpty => ERR_DENIED,
    }
}

fn copy_in(ptr: u64, len: u64) -> Result<Vec<u8>, u64> {
    if len > MAX_IO || (len > 0 && !crate::paging::user_range_ok(ptr, len)) {
        return Err(ERR_FAULT);
    }
    let len = len as usize;
    let mut buf = vec![0u8; len];
    if len > 0 && !crate::arch::user_copy(buf.as_mut_ptr(), ptr as *const u8, len) {
        return Err(ERR_FAULT);
    }
    Ok(buf)
}

fn copy_out(ptr: u64, bytes: &[u8]) -> Result<(), u64> {
    if !bytes.is_empty()
        && (bytes.len() as u64 > MAX_IO
            || !crate::paging::user_range_ok(ptr, bytes.len() as u64)
            || !crate::paging::user_writable(ptr, bytes.len() as u64))
    {
        return Err(ERR_FAULT);
    }
    if !bytes.is_empty() && !crate::arch::user_copy(ptr as *mut u8, bytes.as_ptr(), bytes.len()) {
        return Err(ERR_FAULT);
    }
    Ok(())
}

fn path_arg(ptr: u64, len: u64) -> Result<String, u64> {
    let bytes = copy_in(ptr, len)?;
    let path = String::from_utf8(bytes).map_err(|_| ERR_FAULT)?;
    if path.is_empty() || !path.starts_with('/') {
        return Err(ERR_NOT_FOUND);
    }
    Ok(path)
}

fn handle_index(handles: &[Option<Handle>], owner: u32, fd: u64) -> Result<usize, u64> {
    if fd < 3 {
        return Err(ERR_BAD_HANDLE);
    }
    let idx = (fd - 3) as usize;
    match handles.get(idx) {
        Some(Some(h)) if h.owner == owner => Ok(idx),
        _ => Err(ERR_BAD_HANDLE),
    }
}

/// Applies the caller's manifest file permissions before the filesystem lock
/// is taken. The IPC lock is always taken before the Unix lock (the order
/// `on_task_end` uses), so this check must run outside `UNIX.lock()`.
fn check_sandbox(
    world: &World,
    task: u32,
    num: u64,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> Result<(), u64> {
    let check = |ptr: u64, len: u64, write: bool| -> Result<(), u64> {
        let path = path_arg(ptr, len)?;
        if crate::ipc::sandbox_path_allowed(world, task, &path, write) {
            Ok(())
        } else {
            Err(ERR_DENIED)
        }
    };
    match num {
        26 => {
            let path = path_arg(a0, a1)?;
            let write = match a2 {
                0 => false,
                1 | 2 => true,
                _ => return Err(ERR_FAULT),
            };
            if crate::ipc::sandbox_path_allowed(world, task, &path, write) {
                Ok(())
            } else {
                Err(ERR_DENIED)
            }
        }
        30 | 31 | 35 => check(a0, a1, false),
        32 | 33 | 36 => check(a0, a1, true),
        34 => {
            check(a0, a1, true)?;
            check(a2, a3, true)
        }
        27..=29 | 65 => Ok(()),
        _ => Ok(()),
    }
}

/// Dispatch an M9 filesystem syscall for `task` (the caller).
pub fn syscall(world: &World, task: u32, num: u64, a0: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    if let Err(rc) = check_sandbox(world, task, num, a0, a1, a2, a3) {
        return rc;
    }
    let mut guard = UNIX.lock();
    let state = &mut *guard;
    match num {
        26 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let flags = a2;
            let (on_home, stored_path) = if system_rel_path(&path).is_some() {
                (false, path.clone())
            } else {
                match map_path(&path) {
                    Ok(pair) => pair,
                    Err(rc) => return rc,
                }
            };
            let (data, writable, dirty, readonly_system) = if let Some(rel) = system_rel_path(&path)
            {
                if !matches!(flags, 0..=4) {
                    return ERR_FAULT;
                }
                if flags != 0 {
                    return ERR_DENIED;
                }
                let view = match state.system.as_ref() {
                    Some(view) => view,
                    None => return ERR_NOT_FOUND,
                };
                match view.read(rel) {
                    Ok(data) => (data, false, false, true),
                    Err(rc) => return rc,
                }
            } else {
                let fs = match state.volume(on_home) {
                    Ok(fs) => fs,
                    Err(rc) => return rc,
                };
                let (data, writable, dirty) = match flags {
                    0 => match fs.read_file(&stored_path) {
                        Ok(d) => (d, false, false),
                        Err(e) => return map_err(e),
                    },
                    1 => {
                        if let Err(e) = fs.write_file(&stored_path, b"") {
                            return map_err(e);
                        }
                        (Vec::new(), true, false)
                    }
                    2 => (fs.read_file(&stored_path).unwrap_or_default(), true, false),
                    3 => match fs.read_file(&stored_path) {
                        Ok(d) => (d, true, false),
                        Err(e) => return map_err(e),
                    },
                    4 => (fs.read_file(&stored_path).unwrap_or_default(), true, false),
                    _ => return ERR_FAULT,
                };
                (data, writable, dirty, false)
            };
            let offset = if flags == 2 { data.len() as u64 } else { 0 };
            let index = match state.handles.iter().position(|h| h.is_none()) {
                Some(i) => i,
                None => {
                    state.handles.push(None);
                    state.handles.len() - 1
                }
            };
            state.handles[index] = Some(Handle {
                owner: task,
                path: stored_path,
                data,
                offset,
                writable,
                dirty,
                readonly_system,
                on_home,
            });
            (index + 3) as u64
        }
        27 => {
            let idx = match handle_index(&state.handles, task, a0) {
                Ok(i) => i,
                Err(rc) => return rc,
            };
            let len = a2.min(MAX_IO);
            let Some(handle) = state.handles[idx].as_mut() else {
                return ERR_BAD_HANDLE;
            };
            let start = handle.offset as usize;
            if start >= handle.data.len() {
                return 0;
            }
            let n = (handle.data.len() - start).min(len as usize);
            let chunk = handle.data[start..start + n].to_vec();
            match copy_out(a1, &chunk) {
                Ok(()) => {
                    if let Some(handle) = state.handles[idx].as_mut() {
                        handle.offset += n as u64;
                    }
                    n as u64
                }
                Err(rc) => rc,
            }
        }
        28 => {
            let idx = match handle_index(&state.handles, task, a0) {
                Ok(i) => i,
                Err(rc) => return rc,
            };
            let bytes = match copy_in(a1, a2.min(MAX_IO)) {
                Ok(b) => b,
                Err(rc) => return rc,
            };
            let Some(mut handle) = state.handles[idx].take() else {
                return ERR_BAD_HANDLE;
            };
            if handle.readonly_system {
                state.handles[idx] = Some(handle);
                return ERR_DENIED;
            }
            if !handle.writable {
                state.handles[idx] = Some(handle);
                return ERR_NOT_FOUND;
            }
            let start = handle.offset as usize;
            let end = match start.checked_add(bytes.len()) {
                Some(e) => e,
                None => {
                    state.handles[idx] = Some(handle);
                    return ERR_IO;
                }
            };
            if end > MAX_IO as usize {
                state.handles[idx] = Some(handle);
                return ERR_TOO_BIG;
            }
            if handle.data.len() < end {
                handle.data.resize(end, 0);
            }
            handle.data[start..end].copy_from_slice(&bytes);
            handle.offset = end as u64;
            handle.dirty = true;
            state.handles[idx] = Some(handle);
            bytes.len() as u64
        }
        29 => {
            let idx = match handle_index(&state.handles, task, a0) {
                Ok(i) => i,
                Err(rc) => return rc,
            };
            let Some(handle) = state.handles[idx].take() else {
                return ERR_BAD_HANDLE;
            };
            if handle.writable && handle.dirty {
                let failed = match state.volume(handle.on_home) {
                    Ok(fs) => fs
                        .write_file(&handle.path, &handle.data)
                        .map_err(map_err)
                        .err(),
                    Err(rc) => Some(rc),
                };
                if let Some(rc) = failed {
                    state.handles[idx] = Some(handle);
                    return rc;
                }
                let user_path = if handle.on_home {
                    format!("/home{}", handle.path)
                } else {
                    handle.path.clone()
                };
                state.record_history(&user_path, "saved", &handle.data);
            }
            0
        }
        30 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let (kind, size) = if let Some(rel) = system_rel_path(&path) {
                let view = match state.system.as_ref() {
                    Some(view) => view,
                    None => return ERR_NOT_FOUND,
                };
                match view.stat(rel) {
                    Ok(entry) => entry,
                    Err(rc) => return rc,
                }
            } else {
                let (on_home, fspath) = match map_path(&path) {
                    Ok(v) => v,
                    Err(rc) => return rc,
                };
                let fs = match state.volume(on_home) {
                    Ok(fs) => fs,
                    Err(rc) => return rc,
                };
                let entry = match fs.stat(&fspath) {
                    Ok(e) => e,
                    Err(e) => return map_err(e),
                };
                (entry.kind, entry.size)
            };
            let mut out = [0u8; 16];
            out[0] = kind;
            out[8..16].copy_from_slice(&size.to_le_bytes());
            match copy_out(a2, &out) {
                Ok(()) => 0,
                Err(rc) => rc,
            }
        }
        31 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let out = if let Some(rel) = system_rel_path(&path) {
                let view = match state.system.as_ref() {
                    Some(view) => view,
                    None => return ERR_NOT_FOUND,
                };
                match view.list(rel) {
                    Ok(out) => out,
                    Err(rc) => return rc,
                }
            } else {
                let (on_home, fspath) = match map_path(&path) {
                    Ok(v) => v,
                    Err(rc) => return rc,
                };
                let fs = match state.volume(on_home) {
                    Ok(fs) => fs,
                    Err(rc) => return rc,
                };
                let entries = match fs.list(&fspath) {
                    Ok(e) => e,
                    Err(e) => return map_err(e),
                };
                let mut out = Vec::new();
                for entry in entries {
                    out.extend_from_slice(entry.name.as_bytes());
                    if entry.kind == zelqa_fs::KIND_DIR {
                        out.push(b'/');
                    }
                    out.push(b'\n');
                }
                out
            };
            if out.len() as u64 > a3 {
                return ERR_TOO_BIG;
            }
            let n = out.len() as u64;
            match copy_out(a2, &out) {
                Ok(()) => n,
                Err(rc) => rc,
            }
        }
        32 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            if is_system_path(&path) {
                return ERR_DENIED;
            }
            let (on_home, fspath) = match map_path(&path) {
                Ok(v) => v,
                Err(rc) => return rc,
            };
            let fs = match state.volume(on_home) {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            match fs.create_dir(&fspath) {
                Ok(_) => 0,
                Err(e) => map_err(e),
            }
        }
        33 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            if is_system_path(&path) {
                return ERR_DENIED;
            }
            let (on_home, fspath) = match map_path(&path) {
                Ok(v) => v,
                Err(rc) => return rc,
            };
            let fs = match state.volume(on_home) {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            match fs.remove(&fspath) {
                Ok(()) => 0,
                Err(e) => map_err(e),
            }
        }
        34 => {
            let old = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let new = match path_arg(a2, a3) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            if is_system_path(&old) || is_system_path(&new) {
                return ERR_DENIED;
            }
            let (old_home, old_path) = match map_path(&old) {
                Ok(v) => v,
                Err(rc) => return rc,
            };
            let (new_home, new_path) = match map_path(&new) {
                Ok(v) => v,
                Err(rc) => return rc,
            };
            if old_home != new_home {
                return ERR_DENIED;
            }
            let fs = match state.volume(old_home) {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            match fs.move_to(&old_path, &new_path) {
                Ok(()) => 0,
                Err(e) => map_err(e),
            }
        }
        35 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let data = if let Some(rel) = system_rel_path(&path) {
                let view = match state.system.as_ref() {
                    Some(view) => view,
                    None => return ERR_NOT_FOUND,
                };
                match view.read(rel) {
                    Ok(data) => data,
                    Err(rc) => return rc,
                }
            } else {
                let (on_home, fspath) = match map_path(&path) {
                    Ok(v) => v,
                    Err(rc) => return rc,
                };
                let fs = match state.volume(on_home) {
                    Ok(fs) => fs,
                    Err(rc) => return rc,
                };
                match fs.read_file(&fspath) {
                    Ok(d) => d,
                    Err(e) => return map_err(e),
                }
            };
            if data.len() as u64 > a3 {
                return ERR_TOO_BIG;
            }
            let n = data.len() as u64;
            match copy_out(a2, &data) {
                Ok(()) => n,
                Err(rc) => rc,
            }
        }
        36 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            if is_system_path(&path) {
                return ERR_DENIED;
            }
            if a3 > MAX_IO {
                return ERR_TOO_BIG;
            }
            let data = match copy_in(a2, a3) {
                Ok(d) => d,
                Err(rc) => return rc,
            };
            let (on_home, fspath) = match map_path(&path) {
                Ok(v) => v,
                Err(rc) => return rc,
            };
            let result = {
                let fs = match state.volume(on_home) {
                    Ok(fs) => fs,
                    Err(rc) => return rc,
                };
                fs.write_file(&fspath, &data)
            };
            match result {
                Ok(_) => {
                    state.record_history(&path, "saved", &data);
                    data.len() as u64
                }
                Err(e) => map_err(e),
            }
        }
        65 => {
            let idx = match handle_index(&state.handles, task, a0) {
                Ok(i) => i,
                Err(rc) => return rc,
            };
            let Some(handle) = state.handles[idx].as_mut() else {
                return ERR_BAD_HANDLE;
            };
            let base = match a2 {
                0 => 0i128,
                1 => handle.offset as i128,
                2 => handle.data.len() as i128,
                _ => return ERR_FAULT,
            };
            let target = base + (a1 as i64 as i128);
            if target < 0 {
                return ERR_FAULT;
            }
            if target > MAX_IO as i128 {
                return ERR_TOO_BIG;
            }
            handle.offset = target as u64;
            target as u64
        }
        _ => ERR_FAULT,
    }
}

/// Pipe ends one Task may own at once.
const MAX_ENDS_PER_TASK: usize = 32;

fn count_ends(state: &UnixState, idx: usize, write: bool) -> u32 {
    state
        .ends
        .iter()
        .filter(|e| e.pipe == idx && e.write == write)
        .count() as u32
}

/// Creates a pipe owned by `task` (both ends). Returns its 1-based id or an error.
pub fn pipe_create(task: u32) -> Result<u64, u64> {
    let mut guard = UNIX.lock();
    if guard.ends.iter().filter(|e| e.task == task).count() + 2 > MAX_ENDS_PER_TASK {
        return Err(ERR_NOMEM);
    }
    let idx = match guard.pipes.iter().position(|p| p.is_none()) {
        Some(i) => {
            guard.pipes[i] = Some(Pipe { buf: Vec::new() });
            i
        }
        None => {
            guard.pipes.push(Some(Pipe { buf: Vec::new() }));
            guard.pipes.len() - 1
        }
    };
    guard.ends.push(PipeEnd {
        pipe: idx,
        task,
        write: false,
    });
    guard.ends.push(PipeEnd {
        pipe: idx,
        task,
        write: true,
    });
    Ok((idx + 1) as u64)
}

fn pipe_index(id: u64) -> Result<usize, u64> {
    if id == 0 {
        return Err(ERR_BAD_HANDLE);
    }
    let idx = (id - 1) as usize;
    Ok(idx)
}

fn has_end(state: &UnixState, task: u32, idx: usize, write: bool) -> bool {
    state
        .ends
        .iter()
        .any(|e| e.pipe == idx && e.task == task && e.write == write)
}

/// Lets a spawned child inherit an open pipe end that its parent owns.
pub fn pipe_inherit(parent: u32, task: u32, id: u64, write: bool) -> Result<(), u64> {
    let mut guard = UNIX.lock();
    let idx = pipe_index(id)?;
    if !has_end(&guard, parent, idx, write) {
        return Err(ERR_BAD_HANDLE);
    }
    if guard.ends.iter().filter(|e| e.task == task).count() >= MAX_ENDS_PER_TASK {
        return Err(ERR_NOMEM);
    }
    if guard.pipes.get(idx).and_then(|p| p.as_ref()).is_none() {
        return Err(ERR_BAD_HANDLE);
    }
    if write && count_ends(&guard, idx, false) == 0 {
        return Err(ERR_PIPE);
    }
    guard.ends.push(PipeEnd {
        pipe: idx,
        task,
        write,
    });
    Ok(())
}

/// Closes one end of `id` owned by `task`. Returns the number of closed ends (0/1).
fn close_end(state: &mut UnixState, task: u32, idx: usize, write: bool) -> bool {
    let Some(pos) = state
        .ends
        .iter()
        .position(|e| e.pipe == idx && e.task == task && e.write == write)
    else {
        return false;
    };
    state.ends.swap_remove(pos);
    if !state.ends.iter().any(|e| e.pipe == idx) && idx < state.pipes.len() {
        state.pipes[idx] = None;
    }
    true
}

/// Closes one end of a pipe. `dir` 0 = read end, 1 = write end.
pub fn pipe_close(task: u32, id: u64, dir: u64) -> u64 {
    let Ok(idx) = pipe_index(id) else {
        return ERR_BAD_HANDLE;
    };
    let mut guard = UNIX.lock();
    if close_end(&mut guard, task, idx, dir != 0) {
        0
    } else {
        ERR_BAD_HANDLE
    }
}

/// Reads up to `cap` bytes into user memory. Returns the count, 0 at EOF, or `ERR_AGAIN`.
pub fn pipe_read(task: u32, id: u64, ptr: u64, cap: u64) -> u64 {
    let Ok(idx) = pipe_index(id) else {
        return ERR_BAD_HANDLE;
    };
    let mut guard = UNIX.lock();
    if !has_end(&guard, task, idx, false) {
        return ERR_BAD_HANDLE;
    }
    if cap == 0 {
        return ERR_FAULT;
    }
    let writers = count_ends(&guard, idx, true);
    let Some(Some(pipe)) = guard.pipes.get_mut(idx) else {
        return ERR_BAD_HANDLE;
    };
    if pipe.buf.is_empty() {
        return if writers == 0 { 0 } else { ERR_AGAIN };
    }
    let n = (pipe.buf.len() as u64).min(cap).min(MAX_IO) as usize;
    let chunk: Vec<u8> = pipe.buf[..n].to_vec();
    if let Err(rc) = copy_out(ptr, &chunk) {
        return rc;
    }
    pipe.buf.drain(..n);
    n as u64
}

/// Writes user bytes into a pipe. Returns the number written, 0 when full, or an error.
pub fn pipe_write(task: u32, id: u64, ptr: u64, len: u64) -> u64 {
    let Ok(idx) = pipe_index(id) else {
        return ERR_BAD_HANDLE;
    };
    let data = match copy_in(ptr, len.min(MAX_IO)) {
        Ok(d) => d,
        Err(rc) => return rc,
    };
    let mut guard = UNIX.lock();
    if !has_end(&guard, task, idx, true) {
        return ERR_BAD_HANDLE;
    }
    if count_ends(&guard, idx, false) == 0 {
        return ERR_PIPE;
    }
    let Some(Some(pipe)) = guard.pipes.get_mut(idx) else {
        return ERR_BAD_HANDLE;
    };
    let free = PIPE_CAP.saturating_sub(pipe.buf.len());
    let n = data.len().min(free);
    if n == 0 {
        return 0;
    }
    pipe.buf.extend_from_slice(&data[..n]);
    n as u64
}

/// Closes all pipe ends a Task still owns when the Task ends.
pub fn pipe_on_task_end(task: u32) {
    let mut guard = UNIX.lock();
    let owned: Vec<(usize, bool)> = guard
        .ends
        .iter()
        .filter(|e| e.task == task)
        .map(|e| (e.pipe, e.write))
        .collect();
    for (idx, write) in owned {
        close_end(&mut guard, task, idx, write);
    }
}

/// Installs a validated ZELSYS1 system image as the read-only `/system` view.
/// The image belongs to the selected A/B slot; parsing happens before the
/// Unix lock is taken and invalid images change nothing.
pub fn install_system_image(bytes: Vec<u8>, slot: Slot) -> Result<SystemInfo, u64> {
    let parsed = SystemImage::parse(&bytes).map_err(|_| ERR_FAULT)?;
    let info = SystemInfo {
        version: parsed.version(),
        build_id: parsed.build_id(),
        files: parsed.file_count(),
        slot,
    };
    let mut guard = UNIX.lock();
    guard.system = Some(SystemView { bytes, slot });
    Ok(info)
}

/// True when `path` names an existing regular file on the user volume or `/system`.
pub fn file_exists(path: &str) -> bool {
    let mut guard = UNIX.lock();
    if let Some(rel) = system_rel_path(path) {
        return matches!(
            guard.system.as_ref().and_then(|view| view.stat(rel).ok()),
            Some((kind, _)) if kind == zelqa_fs::KIND_FILE
        );
    }
    let Ok((on_home, fspath)) = map_path(path) else {
        return false;
    };
    let Ok(fs) = guard.volume(on_home) else {
        return false;
    };
    matches!(fs.stat(&fspath), Ok(e) if e.kind == zelqa_fs::KIND_FILE)
}

/// Closes every file handle still open for an ending Task, flushing dirty
/// writable handles like `SYS_FS_CLOSE` before releasing their path and data
/// allocations (M19 T8 regression fix for `syscall-fuzz`).
pub fn handles_on_task_end(task: u32) {
    let mut guard = UNIX.lock();
    let state = &mut *guard;
    let mut i = 0;
    while i < state.handles.len() {
        let owned = state.handles[i].as_ref().is_some_and(|h| h.owner == task);
        if !owned {
            i += 1;
            continue;
        }
        if let Some(handle) = state.handles[i].take()
            && handle.writable
            && handle.dirty
        {
            let wrote = match state.volume(handle.on_home) {
                Ok(fs) => fs.write_file(&handle.path, &handle.data).is_ok(),
                Err(_) => false,
            };
            if wrote {
                let user_path = if handle.on_home {
                    format!("/home{}", handle.path)
                } else {
                    handle.path.clone()
                };
                state.record_history(&user_path, "saved", &handle.data);
            }
        }
        i += 1;
    }
}

/// Reads a whole file by path (used by picked-file handles).
pub fn read_file_path(path: &str) -> Result<Vec<u8>, u64> {
    let mut guard = UNIX.lock();
    if let Some(rel) = system_rel_path(path) {
        let view = guard.system.as_ref().ok_or(ERR_NOT_FOUND)?;
        return view.read(rel);
    }
    let (on_home, fspath) = map_path(path)?;
    let fs = guard.volume(on_home)?;
    fs.read_file(&fspath).map_err(map_err)
}

/// Overwrites a file by path (used by picked-file handles and test setup).
pub fn write_file_path(path: &str, data: &[u8]) -> Result<(), u64> {
    if is_system_path(path) {
        return Err(ERR_DENIED);
    }
    let mut guard = UNIX.lock();
    let (on_home, fspath) = map_path(path)?;
    {
        let fs = guard.volume(on_home)?;
        fs.write_file(&fspath, data).map_err(map_err)?;
    }
    guard.record_history(path, "saved", data);
    Ok(())
}

/// M20 T3: returns the recorded revisions of `path`, oldest first.
pub fn revisions(path: &str) -> Vec<Revision> {
    let guard = UNIX.lock();
    guard
        .history
        .iter()
        .find(|h| h.path == path)
        .map(|h| h.timeline.revisions().to_vec())
        .unwrap_or_default()
}

/// M20 T3: returns the stored bytes of the newest revision at or before `at`.
pub fn revision_content(path: &str, at: u64) -> Result<Vec<u8>, u64> {
    let guard = UNIX.lock();
    let entry = guard
        .history
        .iter()
        .find(|h| h.path == path)
        .ok_or(ERR_NOT_FOUND)?;
    let target = entry.timeline.at(at).ok_or(ERR_NOT_FOUND)?;
    let index = entry
        .timeline
        .revisions()
        .iter()
        .position(|r| r.timestamp == target.timestamp)
        .ok_or(ERR_NOT_FOUND)?;
    entry.contents.get(index).cloned().ok_or(ERR_NOT_FOUND)
}

/// M20 T3: rolls `path` back to the newest revision at or before `at`. The old
/// content is written back to the real filesystem and recorded as a new
/// `rollback` revision. Returns `ERR_BUSY` when that revision is already the
/// newest one, and `ERR_NOT_FOUND` when the file has no revision that old.
pub fn rollback_file(path: &str, at: u64) -> Result<Revision, u64> {
    if is_system_path(path) {
        return Err(ERR_DENIED);
    }
    let (on_home, fspath) = map_path(path)?;
    let mut guard = UNIX.lock();
    let (target, content) = {
        let entry = guard
            .history
            .iter()
            .find(|h| h.path == path)
            .ok_or(ERR_NOT_FOUND)?;
        let target = entry.timeline.at(at).cloned().ok_or(ERR_NOT_FOUND)?;
        if entry
            .timeline
            .newest()
            .is_some_and(|newest| newest.timestamp == target.timestamp)
        {
            return Err(ERR_BUSY);
        }
        let index = entry
            .timeline
            .revisions()
            .iter()
            .position(|r| r.timestamp == target.timestamp)
            .ok_or(ERR_NOT_FOUND)?;
        let content = entry.contents.get(index).cloned().ok_or(ERR_NOT_FOUND)?;
        (target, content)
    };
    {
        let fs = guard.volume(on_home)?;
        fs.write_file(&fspath, &content).map_err(map_err)?;
    }
    guard.record_history(path, "rollback", &content);
    Ok(target)
}

/// Old versions stay within their bytes (run by `test=call`).
pub fn prove_history_bound() -> Result<(), &'static str> {
    // Saves of many large files, then of one of them over and over: more than
    // there is room for both ways, and the newest version is still there.
    let mut state = UnixState::new();
    let mut data = vec![0u8; MAX_IO as usize];
    for i in 0..60u8 {
        data[0] = i;
        let name = if i < 30 {
            format!("/home/h{i}")
        } else {
            String::from("/home/one")
        };
        state.record_history(&name, "saved", &data);
        if state.history_bytes() > MAX_HISTORY_BYTES {
            return Err("old versions take more than they may");
        }
        let kept = state.history.iter().find(|h| h.path == name);
        let newest = kept.and_then(|h| h.contents.last());
        if newest.is_none_or(|c| c[0] != i) {
            return Err("the version just saved is gone");
        }
        if kept.is_some_and(|h| h.contents.len() != h.timeline.len()) {
            return Err("a version has no contents");
        }
    }
    Ok(())
}

pub fn prove_reuse() -> Result<(), &'static str> {
    // Many more saves than /home has blocks: only reuse makes room for them.
    for i in 0..600u32 {
        write_file_path("/home/reuse", &i.to_le_bytes()).map_err(|_| "/home filled up")?;
    }
    let last = read_file_path("/home/reuse").map_err(|_| "the file is gone")?;
    remove_tree("/home/reuse").map_err(|_| "it cannot be removed")?;
    (last == 599u32.to_le_bytes())
        .then_some(())
        .ok_or("the last save is not what was read")
}

/// Creates a directory by path (used by test setup).
pub fn mkdir_path(path: &str) -> Result<(), u64> {
    if is_system_path(path) {
        return Err(ERR_DENIED);
    }
    let mut guard = UNIX.lock();
    let (on_home, fspath) = map_path(path)?;
    let fs = guard.volume(on_home)?;
    fs.create_dir(&fspath).map(|_| ()).map_err(map_err)
}

/// Removes a file or a directory tree and returns the number of removed
/// entries. Used by `SYS_APP_UNINSTALL` so an uninstall leaves no files behind
/// (M16 T8).
pub fn remove_tree(path: &str) -> Result<u32, u64> {
    if is_system_path(path) {
        return Err(ERR_DENIED);
    }
    let mut guard = UNIX.lock();
    let (on_home, fspath) = map_path(path)?;
    let fs = guard.volume(on_home)?;
    remove_tree_at(fs, &fspath, 0)
}

fn remove_tree_at(fs: &mut FileSystem<RamDisk>, path: &str, depth: u32) -> Result<u32, u64> {
    if depth > 8 {
        return Err(ERR_TOO_BIG);
    }
    let entry = fs.stat(path).map_err(map_err)?;
    if entry.kind != zelqa_fs::KIND_DIR {
        fs.remove(path).map_err(map_err)?;
        return Ok(1);
    }
    let entries = fs.list(path).map_err(map_err)?;
    let mut removed = 0u32;
    for child in entries {
        let child_path = if path == "/" {
            format!("/{}", child.name)
        } else {
            format!("{}/{}", path.trim_end_matches('/'), child.name)
        };
        removed += remove_tree_at(fs, &child_path, depth + 1)?;
    }
    fs.remove(path).map_err(map_err)?;
    Ok(removed)
}

/// Format a clean test volume.
pub fn reset() -> Result<(), u64> {
    let mut guard = UNIX.lock();
    guard.handles.clear();
    guard.pipes.clear();
    guard.ends.clear();
    guard.history.clear();
    let dev = RamDisk::new(RAM_BLOCKS);
    guard.fs = Some(FileSystem::format(dev).map_err(map_err)?);
    let home = RamDisk::new(HOME_BLOCKS);
    guard.home = Some(FileSystem::format(home).map_err(map_err)?);
    Ok(())
}
