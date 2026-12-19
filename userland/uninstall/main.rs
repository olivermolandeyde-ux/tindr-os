// SPDX-License-Identifier: Apache-2.0
//! M16 T8 QEMU test: uninstall leaves zero files behind, and the platform
//! carries no telemetry, advertising or account services.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use zelqa_rt::{
    ERR_DENIED, ERR_NOT_FOUND, SYS_FS_LIST, SYS_FS_MKDIR, SYS_FS_READPATH, SYS_FS_STAT,
    SYS_FS_WRITEPATH, app_uninstall, exit_now, initrd_list, say, syscall,
};

const KIND_FILE: u8 = 1;
const KIND_DIR: u8 = 2;
const FORBIDDEN: &[&str] = &[
    "telemetry",
    "analytics",
    "advert",
    "tracker",
    "account",
    "cookie",
];

fn fail() -> ! {
    say("uninstall-bad");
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

fn contains_forbidden(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    FORBIDDEN.iter().any(|needle| lower.contains(needle))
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

fn writepath(path: &str, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    )
}

fn write_ok(path: &str, data: &[u8]) {
    check(writepath(path, data) == data.len() as u64);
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

/// No initrd entry or verified app package may advertise telemetry, ads or an
/// account requirement (promise 10).
fn check_no_tracking_services() {
    let mut index = 0u64;
    loop {
        let mut buf = [0u8; 128];
        let rc = initrd_list(index, &mut buf);
        if is_err(rc) {
            check(rc == ERR_NOT_FOUND);
            break;
        }
        let name = core::str::from_utf8(&buf[..rc as usize]).unwrap_or("");
        check(!contains_forbidden(name));
        index += 1;
    }
    let mut apps = 0u64;
    let mut index = 0u64;
    loop {
        let mut buf = [0u8; 128];
        let rc = zelqa_rt::app_list(index, &mut buf);
        if is_err(rc) {
            check(rc == ERR_NOT_FOUND);
            break;
        }
        let name = core::str::from_utf8(&buf[..rc as usize]).unwrap_or("");
        check(!contains_forbidden(name));
        apps += 1;
        index += 1;
    }
    check(apps >= 3);
}

fn check_uninstall() {
    check(mkdir("/apps") == 0);
    check(mkdir("/apps/zelqa.demo") == 0);
    check(mkdir("/apps/zelqa.demo/sub") == 0);
    check(mkdir("/apps/zelqa.demo/sub/deep") == 0);
    write_ok("/apps/zelqa.demo/data.txt", b"demo data");
    write_ok("/apps/zelqa.demo/sub/note.txt", b"note");
    write_ok("/apps/zelqa.demo/sub/deep/leaf.txt", b"leaf");
    check(mkdir("/apps/other") == 0);
    write_ok("/apps/other/data.bin", b"other app");
    write_ok("/keep.txt", b"keep me");

    check(app_uninstall("") == ERR_DENIED);
    check(app_uninstall("../evil") == ERR_DENIED);
    check(app_uninstall("missing.app") == ERR_NOT_FOUND);

    check(app_uninstall("zelqa.demo") == 0);
    check(stat("/apps/zelqa.demo") == Err(ERR_NOT_FOUND));
    check(stat("/apps/zelqa.demo/sub/deep/leaf.txt") == Err(ERR_NOT_FOUND));
    check(readpath("/apps/zelqa.demo/data.txt") == Err(ERR_NOT_FOUND));
    check(list("/apps") == Ok(b"other/\n".to_vec()));
    check(readpath("/apps/other/data.bin") == Ok(b"other app".to_vec()));
    check(readpath("/keep.txt") == Ok(b"keep me".to_vec()));
    check(stat("/apps") == Ok((KIND_DIR, 0)));

    check(app_uninstall("other") == 0);
    check(stat("/apps/other") == Err(ERR_NOT_FOUND));
    check(readpath("/apps/other/data.bin") == Err(ERR_NOT_FOUND));
    check(list("/apps") == Ok(Vec::new()));
    check(readpath("/keep.txt") == Ok(b"keep me".to_vec()));

    check(stat("/apps/zelqa.demo/data.txt") == Err(ERR_NOT_FOUND));
    check(stat("/keep.txt") == Ok((KIND_FILE, 7)));
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    check_no_tracking_services();
    check_uninstall();
    say("uninstall-ok");
    0
}
