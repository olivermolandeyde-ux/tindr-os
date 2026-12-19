// SPDX-License-Identifier: Apache-2.0
//! M15 T4 QEMU test: the read-only `/system` view from a ZELSYS1 slot.
//!
//! Reads the version, selected slot and files (including nested entries and an
//! empty file), lists directories, and proves every mutating call against
//! `/system` is refused with `ERR_DENIED` without changing the image or the
//! writable user volume.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use zelqa_rt::{
    ERR_DENIED, ERR_NOT_FOUND, SYS_FS_CLOSE, SYS_FS_LIST, SYS_FS_MKDIR, SYS_FS_OPEN,
    SYS_FS_READ, SYS_FS_READPATH, SYS_FS_REMOVE, SYS_FS_RENAME, SYS_FS_STAT, SYS_FS_WRITE,
    SYS_FS_WRITEPATH, exit_now, say, syscall,
};

const KIND_FILE: u8 = 1;
const KIND_DIR: u8 = 2;
const HELLO: &[u8] = b"hello from zelsys\n";
const NESTED: &[u8] = b"nested\n";

fn fail() -> ! {
    say("system-bad");
    exit_now(1)
}

fn check(ok: bool) {
    if !ok {
        fail();
    }
}

fn is_err(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

fn open(path: &str, flags: u64) -> u64 {
    syscall(
        SYS_FS_OPEN,
        path.as_ptr() as u64,
        path.len() as u64,
        flags,
        0,
    )
}

fn read(fd: u64, buf: &mut [u8]) -> u64 {
    syscall(
        SYS_FS_READ,
        fd,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
        0,
    )
}

fn write(fd: u64, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITE,
        fd,
        data.as_ptr() as u64,
        data.len() as u64,
        0,
    )
}

fn close(fd: u64) -> u64 {
    syscall(SYS_FS_CLOSE, fd, 0, 0, 0)
}

fn readpath(path: &str) -> Result<Vec<u8>, u64> {
    let mut buf = vec![0u8; 4096];
    let rc = syscall(
        SYS_FS_READPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if is_err(rc) {
        return Err(rc);
    }
    buf.truncate(rc as usize);
    Ok(buf)
}

fn writepath(path: &str, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    )
}

fn list(path: &str) -> Result<Vec<u8>, u64> {
    let mut buf = vec![0u8; 4096];
    let rc = syscall(
        SYS_FS_LIST,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    );
    if is_err(rc) {
        return Err(rc);
    }
    buf.truncate(rc as usize);
    Ok(buf)
}

fn stat(path: &str) -> Result<(u8, u64), u64> {
    let mut out = [0u8; 16];
    let rc = syscall(
        SYS_FS_STAT,
        path.as_ptr() as u64,
        path.len() as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    );
    if rc != 0 {
        return Err(rc);
    }
    let size = u64::from_le_bytes([
        out[8], out[9], out[10], out[11], out[12], out[13], out[14], out[15],
    ]);
    Ok((out[0], size))
}

fn mkdir(path: &str) -> u64 {
    syscall(
        SYS_FS_MKDIR,
        path.as_ptr() as u64,
        path.len() as u64,
        0,
        0,
    )
}

fn remove(path: &str) -> u64 {
    syscall(
        SYS_FS_REMOVE,
        path.as_ptr() as u64,
        path.len() as u64,
        0,
        0,
    )
}

fn rename(old: &str, new: &str) -> u64 {
    syscall(
        SYS_FS_RENAME,
        old.as_ptr() as u64,
        old.len() as u64,
        new.as_ptr() as u64,
        new.len() as u64,
    )
}

fn read_system_checks() {
    check(readpath("/system/version").as_deref() == Ok(b"1.2.3\n"));
    check(readpath("/system/slot").as_deref() == Ok(b"B\n"));
    check(readpath("/system/hello.txt").as_deref() == Ok(HELLO));
    check(readpath("/system/dir/nested.txt").as_deref() == Ok(NESTED));
    check(readpath("/system/empty.txt").as_deref() == Ok(b""));
    check(stat("/system") == Ok((KIND_DIR, 0)));
    check(stat("/system/dir") == Ok((KIND_DIR, 0)));
    check(stat("/system/hello.txt") == Ok((KIND_FILE, HELLO.len() as u64)));
    check(stat("/system/version") == Ok((KIND_FILE, 6)));
    check(stat("/system/slot") == Ok((KIND_FILE, 2)));
    check(stat("/system/missing") == Err(ERR_NOT_FOUND));
    check(readpath("/system/missing") == Err(ERR_NOT_FOUND));
    check(readpath("/system") == Err(ERR_NOT_FOUND));
    check(readpath("/system/dir") == Err(ERR_NOT_FOUND));
    check(readpath("/system/../hello.txt") == Err(ERR_NOT_FOUND));
    check(list("/system").as_deref() == Ok(b"dir/\nempty.txt\nhello.txt\nslot\nversion\n"));
    check(list("/system/dir").as_deref() == Ok(b"nested.txt\n"));
    check(list("/system/hello.txt") == Err(ERR_NOT_FOUND));
    check(list("/system/missing") == Err(ERR_NOT_FOUND));

    let fd = open("/system/hello.txt", 0);
    check(fd >= 3);
    let mut buf = [0u8; 64];
    check(read(fd, &mut buf) == HELLO.len() as u64);
    check(&buf[..HELLO.len()] == HELLO);
    check(read(fd, &mut buf) == 0);
    check(close(fd) == 0);

    let fd = open("/system/version", 0);
    check(fd >= 3);
    let mut version = [0u8; 16];
    check(read(fd, &mut version) == 6);
    check(&version[..6] == b"1.2.3\n");
    check(close(fd) == 0);
}

fn denied_checks() {
    check(open("/system/hello.txt", 1) == ERR_DENIED);
    check(open("/system/hello.txt", 2) == ERR_DENIED);
    check(open("/system/new.txt", 1) == ERR_DENIED);
    check(open("/system", 1) == ERR_DENIED);
    check(mkdir("/system") == ERR_DENIED);
    check(mkdir("/system/newdir") == ERR_DENIED);
    check(remove("/system") == ERR_DENIED);
    check(remove("/system/hello.txt") == ERR_DENIED);
    check(remove("/system/dir") == ERR_DENIED);
    check(rename("/system/hello.txt", "/moved.txt") == ERR_DENIED);
    check(rename("/system/hello.txt", "/system/other.txt") == ERR_DENIED);
    check(rename("/system", "/other") == ERR_DENIED);
    check(rename("/user.txt", "/system/user.txt") == ERR_DENIED);
    check(rename("/", "/system/x") == ERR_DENIED);
    check(writepath("/system/hello.txt", b"overwrite\n") == ERR_DENIED);
    check(writepath("/system/new.txt", b"new\n") == ERR_DENIED);
    check(writepath("/system", b"x") == ERR_DENIED);
    check(writepath("/system/dir/nested.txt", b"changed\n") == ERR_DENIED);
    check(writepath("/system/../escape.txt", b"x") == ERR_DENIED);
    check(writepath("/system//x", b"x") == ERR_DENIED);

    let fd = open("/system/hello.txt", 0);
    check(fd >= 3);
    check(write(fd, b"X") == ERR_DENIED);
    check(write(fd, HELLO) == ERR_DENIED);
    check(close(fd) == 0);

    // Nothing above changed the image, and the user volume still works.
    check(readpath("/system/hello.txt").as_deref() == Ok(HELLO));
    check(readpath("/system/dir/nested.txt").as_deref() == Ok(NESTED));
    check(writepath("/user.txt", b"user data\n") == 10);
    check(readpath("/user.txt").as_deref() == Ok(b"user data\n"));
    check(stat("/user.txt") == Ok((KIND_FILE, 10)));
    check(readpath("/system/user.txt") == Err(ERR_NOT_FOUND));
    check(remove("/user.txt") == 0);
    check(readpath("/user.txt") == Err(ERR_NOT_FOUND));
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    read_system_checks();
    denied_checks();
    say("system-ok");
    0
}
