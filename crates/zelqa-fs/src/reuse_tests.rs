// SPDX-License-Identifier: Apache-2.0
//! A small device with an end: blocks nothing reaches are used again, and what is there
//! stays whole when there is no room.

use crate::{BLOCK_SIZE, BlockDevice, Error, FileSystem};
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;

struct Small {
    data: Vec<u8>,
}

impl BlockDevice for Small {
    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Error> {
        let at = block as usize * BLOCK_SIZE;
        out.copy_from_slice(self.data.get(at..at + BLOCK_SIZE).ok_or(Error::Io)?);
        Ok(())
    }
    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Error> {
        let at = block as usize * BLOCK_SIZE;
        let into = self.data.get_mut(at..at + BLOCK_SIZE).ok_or(Error::Io)?;
        into.copy_from_slice(data);
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn block_count(&self) -> Option<u64> {
        Some((self.data.len() / BLOCK_SIZE) as u64)
    }
}

fn small(blocks: usize) -> FileSystem<Small> {
    FileSystem::format(Small {
        data: vec![0; blocks * BLOCK_SIZE],
    })
    .expect("formatted")
}

#[test]
fn saving_over_and_over_does_not_fill_the_device() {
    let mut fs = small(96);
    fs.create_dir("/d").unwrap();
    fs.write_file("/d/keep", b"kept").unwrap();
    fs.write_file("/old", b"as it was").unwrap();
    fs.snapshot().unwrap();
    for i in 0..600 {
        let text = format!("save number {i}");
        fs.write_file("/d/note", text.as_bytes())
            .unwrap_or_else(|e| panic!("save {i}: {e:?}"));
        assert_eq!(fs.read_file("/d/note").unwrap(), text.as_bytes());
        if i % 7 == 0 {
            fs.create_dir("/e").unwrap();
            fs.rename("/e", "/f").unwrap();
            fs.remove("/f").unwrap();
        }
    }
    assert_eq!(fs.read_file("/d/keep").unwrap(), b"kept");
    fs.write_file("/old", b"changed since").unwrap();
    // Only the snapshot reaches the old blocks now; they must survive more collecting.
    for i in 0..600 {
        fs.write_file("/d/note", format!("again {i}").as_bytes())
            .unwrap();
    }
    // What the snapshot holds was never written over.
    assert!(fs.rollback().unwrap());
    assert_eq!(fs.read_file("/old").unwrap(), b"as it was");
}

#[test]
fn too_much_for_the_device_leaves_the_old_content() {
    let mut fs = small(40);
    fs.write_file("/note", b"precious").unwrap();
    let big = vec![7u8; 60 * BLOCK_SIZE];
    for _ in 0..3 {
        assert_eq!(fs.write_file("/note", &big), Err(Error::NoSpace));
        assert_eq!(fs.read_file("/note").unwrap(), b"precious");
    }
    // The blocks the failed writes took are found again.
    for i in 0..100 {
        fs.write_file("/note", format!("{i}").as_bytes()).unwrap();
    }
}

#[test]
fn a_full_device_can_be_emptied_again() {
    let mut fs = small(256);
    fs.create_dir("/a").unwrap();
    let mut files = 0;
    loop {
        match fs.write_file(&format!("/a/f{files}"), b"x") {
            Ok(_) => files += 1,
            Err(Error::NoSpace) => break,
            Err(e) => panic!("{e:?}"),
        }
    }
    assert!(files > 40, "{files}");
    for i in 0..files {
        fs.remove(&format!("/a/f{i}"))
            .unwrap_or_else(|e| panic!("remove {i}: {e:?}"));
    }
    fs.write_file("/a/again", b"room").unwrap();
    // One large file that fills it can be taken away too.
    let big = vec![1u8; 200 * (BLOCK_SIZE - 4)];
    fs.write_file("/big", &big).unwrap();
    while fs.write_file(&format!("/a/g{files}"), b"").is_ok() {
        files += 1;
    }
    fs.remove("/big").unwrap();
    fs.write_file("/a/last", b"yes").unwrap();
}

#[test]
fn folders_and_names_alone_never_fill_it() {
    let mut fs = small(128);
    fs.write_file("/keep", b"k").unwrap();
    for i in 0..400 {
        fs.create_dir("/e")
            .unwrap_or_else(|e| panic!("dir {i}: {e:?}"));
        fs.rename("/e", "/f")
            .unwrap_or_else(|e| panic!("rename {i}: {e:?}"));
        fs.remove("/f")
            .unwrap_or_else(|e| panic!("remove {i}: {e:?}"));
    }
    // Nothing but renaming, many more times than there are blocks.
    for i in 0..300 {
        let (from, to) = if i % 2 == 0 {
            ("/keep", "/kept")
        } else {
            ("/kept", "/keep")
        };
        fs.rename(from, to)
            .unwrap_or_else(|e| panic!("rename alone {i}: {e:?}"));
    }
    // Only removing, after the device has filled.
    for i in 0..20 {
        fs.create_dir(&format!("/d{i}")).unwrap();
    }
    for i in 0..20 {
        fs.remove(&format!("/d{i}")).unwrap();
    }
    assert_eq!(fs.read_file("/keep").unwrap(), b"k");
}

#[test]
fn a_long_chain_of_one_bucket_is_marked_to_its_end() {
    let mut fs = small(1024);
    // More names in one bucket than one block holds.
    let names: Vec<_> = (0u32..)
        .map(|i| format!("n{i}"))
        .filter(|n| crate::fs::bucket_index(n) == 7)
        .take(150)
        .collect();
    fs.create_dir("/d").unwrap();
    for n in &names {
        fs.write_file(&format!("/d/{n}"), n.as_bytes()).unwrap();
    }
    for i in 0..1500 {
        fs.write_file("/churn", format!("{i}").as_bytes()).unwrap();
    }
    for n in &names {
        assert_eq!(
            fs.read_file(&format!("/d/{n}")).unwrap(),
            n.as_bytes(),
            "{n}"
        );
    }
}

#[test]
fn folders_cannot_take_what_is_kept_for_removing() {
    let mut fs = small(96);
    let mut made = 0;
    loop {
        match fs.create_dir(&format!("/d{made}")) {
            Ok(_) => made += 1,
            Err(Error::NoSpace) => break,
            Err(e) => panic!("{e:?}"),
        }
    }
    for i in 0..made {
        fs.remove(&format!("/d{i}"))
            .unwrap_or_else(|e| panic!("remove {i} of {made}: {e:?}"));
    }
}

#[test]
fn a_full_device_can_still_be_cleared_into_the_bin() {
    let mut fs = small(200);
    fs.create_dir("/home").unwrap();
    fs.create_dir("/home/kurv").unwrap();
    fs.create_dir("/home/dok").unwrap();
    fs.write_file("/home/dok/a.txt", b"innhold").unwrap();
    // Filled to the last block an ordinary write may take.
    let mut n = 0;
    for chunk in [4000, 1] {
        while fs
            .write_file(&format!("/home/fyll{n}"), &vec![7u8; chunk])
            .is_ok()
        {
            n += 1;
        }
    }
    assert_eq!(fs.write_file("/home/en", b"x"), Err(Error::NoSpace));
    fs.move_to("/home/dok/a.txt", "/home/kurv/a.txt").unwrap();
    assert_eq!(fs.read_file("/home/kurv/a.txt").unwrap(), b"innhold");
    fs.remove("/home/kurv/a.txt").unwrap();
}
