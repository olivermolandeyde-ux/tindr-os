// SPDX-License-Identifier: Apache-2.0
//! M14 T3/T4 test program (three roles selected by `a0`).
//!
//! `a0 == 0`: the non-sandboxed harness. It lists the signed packages, tries
//! invalid packages, starts the sandboxed test apps under a supervisor Gate,
//! grants and revokes picked files, and stops a spinning app.
//! `a0 == 1`: the limited app (manifest: read `/notes/public.txt`, write
//! `/notes/out.txt`, no network, device, registry or launch rights).
//! `a0 == 2`: the trusted app (adds UDP/TCP, device `1af4:1001` and registry
//! name `echo`).
//! `a0 == 3`: a spinner that runs until the harness stops it.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use zelqa_rt::{
    ERR_AGAIN, ERR_BAD_HANDLE, ERR_DENIED, ERR_NOT_FOUND, SYS_FS_OPEN, SYS_FS_READPATH,
    SYS_FS_STAT, SYS_FS_WRITEPATH, SYS_REG_LOOKUP, SYS_REG_REGISTER, app_list, app_start, app_stop,
    close, dev_list, dev_open, exit_now, file_pick_collect, file_pick_grant, file_read, file_revoke,
    file_write, gate_create, recv, say, sock_open, spawn, syscall, tty_read, yield_now,
};
use zelqa_sched::{EVENT_EXIT, KILL_NONE, TASK_EVENT_BYTES};

const SECRET: &str = "secret: picker granted\n";
const READONLY: &str = "readonly file\n";
const PUBLIC: &str = "public notice\n";

fn fail() -> ! {
    say("app-bad");
    exit_now(1)
}

fn check(ok: bool, marker: &str) {
    if ok {
        say(marker);
    } else {
        fail();
    }
}

fn is_err(rc: u64) -> bool {
    rc >= u64::MAX - 64
}

fn fs_open(path: &str, flags: u64) -> u64 {
    syscall(
        SYS_FS_OPEN,
        path.as_ptr() as u64,
        path.len() as u64,
        flags,
        0,
    )
}

fn fs_readpath(path: &str) -> Result<Vec<u8>, u64> {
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

fn fs_writepath(path: &str, data: &[u8]) -> u64 {
    syscall(
        SYS_FS_WRITEPATH,
        path.as_ptr() as u64,
        path.len() as u64,
        data.as_ptr() as u64,
        data.len() as u64,
    )
}

fn fs_stat(path: &str) -> u64 {
    let mut buf = [0u8; 16];
    syscall(
        SYS_FS_STAT,
        path.as_ptr() as u64,
        path.len() as u64,
        buf.as_mut_ptr() as u64,
        buf.len() as u64,
    )
}

fn reg_lookup(name: &str) -> u64 {
    syscall(
        SYS_REG_LOOKUP,
        name.as_ptr() as u64,
        name.len() as u64,
        0,
        0,
    )
}

fn reg_register(name: &str, handle: u64) -> u64 {
    syscall(
        SYS_REG_REGISTER,
        name.as_ptr() as u64,
        name.len() as u64,
        handle,
        0,
    )
}

fn wait_exit(gate: u64) -> bool {
    let mut buf = [0u8; TASK_EVENT_BYTES];
    let n = recv(gate, &mut buf);
    if n != TASK_EVENT_BYTES as u64 {
        return false;
    }
    let u32_at = |off: usize| u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
    u32_at(4) == EVENT_EXIT && u32_at(8) == KILL_NONE && u32_at(12) == 0
}

fn collect() -> u64 {
    loop {
        let rc = file_pick_collect();
        if rc != ERR_AGAIN {
            return rc;
        }
        yield_now();
    }
}

fn list_has(name: &str, buf: &[u8], len: u64) -> bool {
    len <= buf.len() as u64 && &buf[..len as usize] == name.as_bytes()
}

fn harness() {
    let mut buf = [0u8; 64];
    let (mut limited, mut trusted, mut spinner) = (false, false, false);
    let mut total = 0u64;
    loop {
        let rc = app_list(total, &mut buf);
        if rc == ERR_NOT_FOUND {
            break;
        }
        if is_err(rc) {
            fail();
        }
        if list_has("zelqa.limited", &buf, rc) {
            limited = true;
        } else if list_has("zelqa.trusted", &buf, rc) {
            trusted = true;
        } else if list_has("zelqa.spinner", &buf, rc) {
            spinner = true;
        } else {
            fail();
        }
        total += 1;
    }
    check(limited && trusted && spinner && total == 3, "app-list-ok");

    check(
        app_start("apps/unsigned.zelqapk", 0, 0) == ERR_DENIED,
        "app-unsigned-denied-ok",
    );
    check(
        app_start("apps/bad-sig.zelqapk", 0, 0) == ERR_DENIED,
        "app-badsig-denied-ok",
    );
    check(
        app_start("apps/tampered.zelqapk", 0, 0) == ERR_DENIED,
        "app-tampered-denied-ok",
    );
    check(
        app_start("apps/missing.zelqapk", 0, 0) == ERR_NOT_FOUND,
        "app-missing-ok",
    );

    let gate = gate_create();
    if is_err(gate) {
        fail();
    }
    let tid = app_start("zelqa.limited", gate, 1);
    if is_err(tid) {
        fail();
    }
    let h1 = file_pick_grant(tid, "/notes/secret.txt", 2, 0);
    let h2 = file_pick_grant(tid, "/notes/readonly.txt", 1, 0);
    let h3 = file_pick_grant(tid, "/notes/expire.txt", 1, 1);
    let h4 = file_pick_grant(tid, "/notes/revoke.txt", 1, 0);
    if is_err(h1) || is_err(h2) || is_err(h3) || is_err(h4) {
        fail();
    }
    for _ in 0..400 {
        yield_now();
    }
    check(file_revoke(tid, h4) == 0, "app-revoke-ok");
    check(wait_exit(gate), "app-limited-exit-ok");

    let tid = app_start("apps/trusted.zelqapk", gate, 2);
    if is_err(tid) {
        fail();
    }
    // The limited app released all four grants on exit. This grant must recycle
    // one of those slots; the kernel checks that `files::reuse_count()` grew.
    if is_err(file_pick_grant(tid, "/notes/revoke.txt", 1, 0)) {
        fail();
    }
    check(wait_exit(gate), "app-trusted-exit-ok");

    let tid = app_start("zelqa.spinner", gate, 3);
    if is_err(tid) {
        fail();
    }
    for _ in 0..200 {
        yield_now();
    }
    check(app_stop(tid) == 0, "app-stop-ok");
    check(wait_exit(gate), "app-stop-exit-ok");

    say("app-test-ok");
}

fn limited() {
    check(sock_open(0) == ERR_DENIED, "app-net-denied-ok");
    check(
        dev_open(0, 0x1af4, 0x1001) == ERR_DENIED,
        "app-dev-denied-ok",
    );
    check(
        app_start("zelqa.limited", 0, 0) == ERR_DENIED,
        "app-launch-denied-ok",
    );
    check(
        file_pick_grant(1, "/notes/secret.txt", 2, 0) == ERR_DENIED,
        "app-pick-denied-ok",
    );
    check(reg_lookup("echo") == ERR_DENIED, "app-lookup-denied-ok");
    // Console input belongs to the shell; a sandboxed app must not read it.
    check(tty_read(&mut [0u8; 8]) == ERR_DENIED, "app-tty-denied-ok");
    let gate = gate_create();
    if is_err(gate) {
        fail();
    }
    let rc = reg_register("evil", gate);
    let closed = close(gate);
    check(rc == ERR_DENIED && closed == 0, "app-register-denied-ok");
    check(
        spawn("system/apptest.elf", 0, 0) == ERR_DENIED,
        "app-spawn-denied-ok",
    );

    check(
        fs_readpath("/notes/public.txt").ok().as_deref() == Some(PUBLIC.as_bytes()),
        "app-public-read-ok",
    );
    check(
        fs_readpath("/notes/secret.txt") == Err(ERR_DENIED),
        "app-secret-denied-ok",
    );
    check(
        fs_open("/notes/secret.txt", 0) == ERR_DENIED,
        "app-open-denied-ok",
    );
    let wrote = b"limited-output";
    check(
        fs_writepath("/notes/out.txt", wrote) == wrote.len() as u64,
        "app-out-write-ok",
    );
    check(
        fs_writepath("/notes/public.txt", b"x") == ERR_DENIED,
        "app-write-denied-ok",
    );
    check(fs_stat("/notes/secret.txt") == ERR_DENIED, "app-stat-denied-ok");

    let h1 = collect();
    let h2 = collect();
    let h3 = collect();
    let h4 = collect();
    if is_err(h1) || is_err(h2) || is_err(h3) || is_err(h4) {
        fail();
    }
    let mut buf = [0u8; 512];
    let n = file_read(h1, 0, &mut buf);
    check(
        n == SECRET.len() as u64 && &buf[..n as usize] == SECRET.as_bytes(),
        "app-picked-read-ok",
    );
    let extra = b"edited-by-picked-app";
    let w = file_write(h1, n, extra);
    let n2 = file_read(h1, 0, &mut buf);
    let total = SECRET.len() + extra.len();
    check(
        w == extra.len() as u64
            && n2 == total as u64
            && &buf[..SECRET.len()] == SECRET.as_bytes()
            && &buf[SECRET.len()..total] == extra.as_slice(),
        "app-picked-write-ok",
    );

    let n = file_read(h2, 0, &mut buf);
    check(
        n == READONLY.len() as u64 && &buf[..n as usize] == READONLY.as_bytes(),
        "app-readonly-read-ok",
    );
    check(
        file_write(h2, 0, b"x") == ERR_DENIED,
        "app-readonly-write-denied-ok",
    );

    for _ in 0..3000 {
        yield_now();
    }
    check(file_read(h3, 0, &mut buf) == ERR_DENIED, "app-expire-ok");
    check(file_read(h4, 0, &mut buf) == ERR_BAD_HANDLE, "app-revoked-ok");

    // h1 stays open on purpose: the Task exit must release it, which the
    // kernel counts as `app_files_released`. h2 and h3 close as an app would.
    let cleanup_ok = close(h2) == 0 && close(h3) == 0 && close(h4) == ERR_BAD_HANDLE;
    check(cleanup_ok, "app-cleanup-ok");
    say("app-limited-ok");
}

fn trusted() {
    check(
        sock_open(0) == ERR_AGAIN && sock_open(1) == ERR_AGAIN,
        "app-net-allowed-ok",
    );
    let mut info = zelqa_rt::DevInfo::default();
    let mut found = None;
    let mut idx = 0;
    loop {
        let rc = dev_list(idx, &mut info);
        if rc == ERR_NOT_FOUND {
            break;
        }
        if rc == 0 && info.vendor == 0x1af4 && info.device == 0x1001 {
            found = Some(idx);
            break;
        }
        idx += 1;
        if idx > 64 {
            break;
        }
    }
    let Some(idx) = found else {
        fail();
    };
    let handle = dev_open(idx, 0x1af4, 0x1001);
    check(
        !is_err(handle) && close(handle) == 0,
        "app-dev-allowed-ok",
    );
    let handle = reg_lookup("echo");
    check(
        !is_err(handle) && close(handle) == 0,
        "app-lookup-allowed-ok",
    );
    check(
        app_start("zelqa.limited", 0, 0) == ERR_DENIED,
        "app-trusted-no-launch-ok",
    );
    check(
        file_pick_grant(1, "/notes/secret.txt", 1, 0) == ERR_DENIED,
        "app-trusted-no-pick-ok",
    );
    let reused = collect();
    check(
        !is_err(reused) && close(reused) == 0,
        "app-reuse-grant-ok",
    );
    say("app-trusted-ok");
}

fn spinner() {
    say("app-spinner-start");
    loop {
        yield_now();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(role: u64, _a1: u64, _a2: u64) -> i32 {
    match role {
        0 => harness(),
        1 => limited(),
        2 => trusted(),
        3 => spinner(),
        _ => fail(),
    }
    0
}
