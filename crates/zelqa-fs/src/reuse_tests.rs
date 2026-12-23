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
