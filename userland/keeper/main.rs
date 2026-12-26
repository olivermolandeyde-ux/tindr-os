// SPDX-License-Identifier: Apache-2.0
//! Keeps the user's files over a restart. At a normal boot it puts what is on ZELQA's
//! data disk into `/home`, and then saves `/home` there when it has changed.
//!
//! Only a disk that carries ZELQA's mark is written to (`zelqa-store`); no other disk is
//! ever written, and this program marks none.
#![no_std]
#![no_main]

extern crate alloc;

#[path = "../virtio-blk/disk.rs"]
#[allow(dead_code)]
mod disk;

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use disk::{Ready, block_request, setup};
use zelqa_store::archive::{self, Entry};
use zelqa_store::{Block, Blocks, Error, Store};

const HOME: &str = "/home";
/// Made when what was on the disk is in `/home`; the display service waits for it. It is
/// not saved.
const RESTORED: &str = ".klar";
/// Made as soon as there is a data disk, before what is on it is read. Not saved.
const FOUND: &str = ".disk";
/// How often `/home` is looked at.
const EVERY_NS: u64 = 2_000_000_000;
/// The most one read of a file or a folder can give (the kernel's own limit).
const MOST: usize = 2 * 1024 * 1024;

struct Disk {
    ready: Ready,
    blocks: u64,
}

impl Blocks for Disk {
    fn read(&mut self, at: u64, out: &mut Block) -> Result<(), Error> {
        block_request(&mut self.ready, at, false, out).map_err(|_| Error::Io)
    }
    fn write(&mut self, at: u64, data: &Block) -> Result<(), Error> {
        let mut copy = *data;
        block_request(&mut self.ready, at, true, &mut copy).map_err(|_| Error::Io)
    }
    fn flush(&mut self) -> Result<(), Error> {
        // The flush feature is not asked for, so the device writes through.
        Ok(())
    }
    fn count(&self) -> u64 {
        self.blocks
    }
}

/// The first disk with ZELQA's mark.
fn find() -> Option<Store<Disk>> {
    let mut index = 0u64;
    loop {
        let mut info = zelqa_rt::DevInfo::default();
        if zelqa_rt::dev_list(index, &mut info) != 0 {
            return None;
        }
        let this = index;
        index += 1;
        if info.vendor != 0x1af4 || (info.device != 0x1001 && info.device != 0x1042) {
            continue;
        }
        let handle = zelqa_rt::dev_open(this, info.vendor, info.device);
        if handle >= u64::MAX - 64 {
            continue;
        }
        if let Ok(Some(ready)) = setup(handle) {
            // `sector` is the last one; a block is eight of them.
            let blocks = (ready.sector + 1) / 8;
            if let Ok(store) = Store::open(Disk { ready, blocks }) {
                return Some(store);
            }
        }
        zelqa_rt::close(handle);
    }
}

fn read(call: u64, path: &str, out: &mut [u8]) -> Option<usize> {
    let n = zelqa_rt::syscall(
        call,
        path.as_ptr() as u64,
        path.len() as u64,
        out.as_mut_ptr() as u64,
        out.len() as u64,
    );
    (n < u64::MAX - 64).then_some(n as usize)
}

/// Makes an empty file in `/home` that says how far things have come.
fn mark(name: &str) {
    let path = format!("{HOME}/{name}");
    let (at, len) = (path.as_ptr() as u64, path.len() as u64);
    if zelqa_rt::syscall(zelqa_rt::SYS_FS_WRITEPATH, at, len, at, 0) != 0 {
        zelqa_rt::say("keeper: could not leave a mark in /home\n");
    }
}

fn unmark(name: &str) {
    let path = format!("{HOME}/{name}");
    let (at, len) = (path.as_ptr() as u64, path.len() as u64);
    if zelqa_rt::syscall(zelqa_rt::SYS_FS_REMOVE, at, len, 0, 0) != 0 {
        zelqa_rt::say("keeper: a mark in /home could not be taken away\n");
    }
}

/// Adds what is below `folder` (a path below `/home`, empty for all of it). `None` when
/// something could not be read: half a picture is not saved.
fn pack(folder: &str, into: &mut Vec<u8>, buffer: &mut [u8]) -> Option<()> {
    let full = match folder.is_empty() {
        true => String::from(HOME),
        false => format!("{HOME}/{folder}"),
    };
    let n = read(zelqa_rt::SYS_FS_LIST, &full, buffer)?;
    let mut names: Vec<String> = core::str::from_utf8(&buffer[..n])
        .ok()?
        .lines()
        .map(String::from)
        .collect();
    // The same files give the same bytes, whatever order the folder is listed in.
    names.sort();
    for name in names {
        if folder.is_empty() && (name == RESTORED || name == FOUND) {
            continue;
        }
        let is_folder = name.ends_with('/');
        let name = name.trim_end_matches('/');
        let path = match folder.is_empty() {
            true => String::from(name),
            false => format!("{folder}/{name}"),
        };
        if is_folder {
            let entry = Entry {
                path: &path,
                data: None,
            };
            if !archive::push(into, &entry) {
                return None;
            }
            pack(&path, into, buffer)?;
        } else {
            let full = format!("{HOME}/{path}");
            let n = read(zelqa_rt::SYS_FS_READPATH, &full, buffer)?;
            let entry = Entry {
                path: &path,
                data: Some(&buffer[..n]),
            };
            if !archive::push(into, &entry) {
                return None;
            }
        }
    }
    Some(())
}

/// Puts the picture into `/home`. False when not all of it got there.
fn restore(picture: &[u8]) -> bool {
    let Some(entries) = archive::entries(picture) else {
        return false;
    };
    for entry in entries {
        let full = format!("{HOME}/{}", entry.path);
        let (at, len) = (full.as_ptr() as u64, full.len() as u64);
        match entry.data {
            None => {
                // A folder that is there already is as good as one that is made.
                let mut stat = [0u8; 16];
                let made = zelqa_rt::syscall(zelqa_rt::SYS_FS_MKDIR, at, len, 0, 0);
                let out = stat.as_mut_ptr() as u64;
                if made != 0 && zelqa_rt::syscall(zelqa_rt::SYS_FS_STAT, at, len, out, 0) != 0 {
                    return false;
                }
            }
            Some(data) => {
                let (from, size) = (data.as_ptr() as u64, data.len() as u64);
                let n = zelqa_rt::syscall(zelqa_rt::SYS_FS_WRITEPATH, at, len, from, size);
                if n != size {
                    return false;
                }
            }
        }
    }
    true
}

/// Nothing more is to be done: the machine is left to sleep.
fn rest(why: &str) -> ! {
    zelqa_rt::say(why);
    let gate = zelqa_rt::gate_create();
    let mut event = [0u8; 32];
    loop {
        zelqa_rt::recv(gate, &mut event);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let restarted = a0 & 0xffff_ffff != 0;
    let Some(mut store) = find() else {
        rest("keeper: no data disk\n");
    };
    mark(FOUND);
    let picture = match store.load() {
        Ok(picture) => picture,
        Err(_) => {
            // Nothing is kept on it, and nothing waits for it.
            unmark(FOUND);
            rest("keeper: the data disk cannot be trusted and is left as it is\n")
        }
    };
    // Started again after a failure, `/home` is newer than the disk and stays.
    if let Some(picture) = picture.as_ref().filter(|_| !restarted) {
        if !restore(picture) {
            unmark(FOUND);
            rest("keeper: not all files fitted, so nothing is saved over them\n");
        }
        zelqa_rt::say("keeper: restored\n");
    }
    let mut saved = picture.unwrap_or_else(archive::empty);
    mark(RESTORED);
    zelqa_rt::say("keeper: ready\n");
    let gate = zelqa_rt::gate_create();
    let mut event = [0u8; 32];
    let mut buffer = vec![0u8; MOST];
    loop {
        if zelqa_rt::alarm(gate, EVERY_NS) != 0 {
            rest("keeper: no alarm, so nothing more is saved\n");
        }
        zelqa_rt::recv(gate, &mut event);
        let mut now = archive::empty();
        if pack("", &mut now, &mut buffer).is_none() || now == saved {
            continue;
        }
        match store.save(&now) {
            Ok(()) => {
                saved = now;
                zelqa_rt::say("keeper: saved\n");
            }
            Err(_) => zelqa_rt::say("keeper: could not save\n"),
        }
    }
}
