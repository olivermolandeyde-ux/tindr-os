// SPDX-License-Identifier: Apache-2.0
//! M9 Unix layer: RAM-backed ZelqaFS and file handles exposed through syscalls.
use crate::sync::SpinLock;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_fs::{BLOCK_SIZE, BlockDevice, Error as FsError, FileSystem};
use zelqa_sched::{ERR_BAD_HANDLE, ERR_BUSY, ERR_FAULT, ERR_NOMEM, ERR_NOT_FOUND, ERR_TOO_BIG};

const ERR_IO: u64 = u64::MAX - 9;
const RAM_BLOCKS: usize = 512;
const MAX_IO: u64 = 256 * 1024;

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
}

struct Handle {
    owner: u32,
    path: String,
    data: Vec<u8>,
    offset: u64,
    writable: bool,
    dirty: bool,
}

struct UnixState {
    fs: Option<FileSystem<RamDisk>>,
    handles: Vec<Option<Handle>>,
}

impl UnixState {
    const fn new() -> Self {
        Self {
            fs: None,
            handles: Vec::new(),
        }
    }

    fn fs(&mut self) -> Result<&mut FileSystem<RamDisk>, u64> {
        if self.fs.is_none() {
            let dev = RamDisk::new(RAM_BLOCKS);
            self.fs = Some(FileSystem::format(dev).map_err(map_err)?);
        }
        self.fs.as_mut().ok_or(ERR_IO)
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
        && (bytes.len() as u64 > MAX_IO || !crate::paging::user_range_ok(ptr, bytes.len() as u64))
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

/// Dispatch an M9 filesystem syscall for `task` (the caller).
pub fn syscall(task: u32, num: u64, a0: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    let mut guard = UNIX.lock();
    let state = &mut *guard;
    match num {
        26 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let flags = a2;
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            let (data, writable, dirty) = match flags {
                0 => match fs.read_file(&path) {
                    Ok(d) => (d, false, false),
                    Err(e) => return map_err(e),
                },
                1 => {
                    if let Err(e) = fs.write_file(&path, b"") {
                        return map_err(e);
                    }
                    (Vec::new(), true, false)
                }
                2 => (fs.read_file(&path).unwrap_or_default(), true, false),
                _ => return ERR_FAULT,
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
                path,
                data,
                offset,
                writable,
                dirty,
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
            handle.offset += n as u64;
            match copy_out(a1, &chunk) {
                Ok(()) => n as u64,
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
                let fs = match state.fs() {
                    Ok(fs) => fs,
                    Err(rc) => return rc,
                };
                if let Err(e) = fs.write_file(&handle.path, &handle.data) {
                    return map_err(e);
                }
            }
            0
        }
        30 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            let entry = match fs.stat(&path) {
                Ok(e) => e,
                Err(e) => return map_err(e),
            };
            let mut out = [0u8; 16];
            out[0] = entry.kind;
            out[8..16].copy_from_slice(&entry.size.to_le_bytes());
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
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            let entries = match fs.list(&path) {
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
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            match fs.create_dir(&path) {
                Ok(_) => 0,
                Err(e) => map_err(e),
            }
        }
        33 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            match fs.remove(&path) {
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
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            match fs.rename(&old, &new) {
                Ok(()) => 0,
                Err(e) => map_err(e),
            }
        }
        35 => {
            let path = match path_arg(a0, a1) {
                Ok(p) => p,
                Err(rc) => return rc,
            };
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            let data = match fs.read_file(&path) {
                Ok(d) => d,
                Err(e) => return map_err(e),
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
            let data = match copy_in(a2, a3.min(MAX_IO)) {
                Ok(d) => d,
                Err(rc) => return rc,
            };
            let fs = match state.fs() {
                Ok(fs) => fs,
                Err(rc) => return rc,
            };
            match fs.write_file(&path, &data) {
                Ok(_) => data.len() as u64,
                Err(e) => map_err(e),
            }
        }
        _ => ERR_FAULT,
    }
}

/// Format a clean test volume.
pub fn reset() -> Result<(), u64> {
    let mut guard = UNIX.lock();
    guard.handles.clear();
    let dev = RamDisk::new(RAM_BLOCKS);
    guard.fs = Some(FileSystem::format(dev).map_err(map_err)?);
    Ok(())
}
