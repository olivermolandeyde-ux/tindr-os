// SPDX-License-Identifier: Apache-2.0
//! The files of the machine, as an app's host asks for them. Only full paths the host made
//! itself come here: the app names things below folders it was given.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use zelqa_rt::{
    ERR_DENIED, ERR_FAULT, ERR_NOT_FOUND, SYS_FS_LIST, SYS_FS_MKDIR,
    SYS_FS_READPATH, SYS_FS_REMOVE, SYS_FS_RENAME, SYS_FS_STAT, SYS_FS_WRITEPATH, syscall,
};
use zelqa_varde::{Entry, Status};

/// The kernel's answer when a name is taken.
const EXISTS: u64 = u64::MAX - 7;
/// The most one call can carry.
const MAX_IO: usize = 2 * 1024 * 1024;

fn answer(rc: u64) -> Result<u64, Status> {
    match rc {
        ERR_NOT_FOUND => Err(Status::NotFound),
        ERR_DENIED | EXISTS => Err(Status::Denied),
        ERR_FAULT => Err(Status::BadArgument),
        rc if rc >= u64::MAX - 64 => Err(Status::Io),
        rc => Ok(rc),
    }
}

fn call(number: u64, path: &str, out: &mut [u8]) -> Result<u64, Status> {
    answer(syscall(
        number,
        path.as_ptr() as u64,
        path.len() as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    ))
}

/// Whether it is a folder, and how large it is.
fn stat(path: &str) -> Result<(bool, u64), Status> {
    let mut out = [0u8; 16];
    call(SYS_FS_STAT, path, &mut out)?;
    let size = out[8..].try_into().map_or(0, u64::from_le_bytes);
    // Kind 2 is a folder in ZelqaFS.
    Ok((out[0] == 2, size))
}

pub fn read(path: &str) -> Result<Vec<u8>, Status> {
    let (folder, size) = stat(path)?;
    if folder || size > MAX_IO as u64 {
        return Err(Status::Io);
    }
    let mut data = vec![0u8; size as usize + 1];
    let got = call(SYS_FS_READPATH, path, &mut data)?;
    data.truncate(got as usize);
    Ok(data)
}

pub fn write(path: &str, data: &[u8]) -> Result<(), Status> {
    if data.len() > MAX_IO {
        return Err(Status::Io);
    }
    answer(syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    ))
    .map(|_| ())
}

pub fn remove(path: &str) -> Result<(), Status> {
    call(SYS_FS_REMOVE, path, &mut []).map(|_| ())
}

pub fn make_folder(path: &str) -> Result<(), Status> {
    call(SYS_FS_MKDIR, path, &mut []).map(|_| ())
}

pub fn rename(from: &str, to: &str) -> Result<(), Status> {
    answer(syscall(
        SYS_FS_RENAME,
        from.as_ptr() as u64,
        from.len() as u64,
        to.as_ptr() as u64,
        to.len() as u64,
    ))
    .map(|_| ())
}

pub fn list(path: &str) -> Result<Vec<Entry>, Status> {
    let mut names = vec![0u8; 32 * 1024];
    let got = call(SYS_FS_LIST, path, &mut names)?;
    names.truncate(got as usize);
    let names = String::from_utf8(names).map_err(|_| Status::Io)?;
    let entries = names.lines().filter(|l| !l.is_empty()).map(|line| {
        // A folder's name ends with a slash.
        let name = line.trim_end_matches('/');
        let folder = name.len() != line.len();
        let size = match folder {
            true => 0,
            false => stat(&format!("{path}/{name}")).map_or(0, |s| s.1),
        };
        Entry {
            name: name.into(),
            folder,
            size,
            // ZelqaFS does not say when.
            changed: 0,
        }
    });
    Ok(entries.collect())
}
