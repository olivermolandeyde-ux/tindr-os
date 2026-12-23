// SPDX-License-Identifier: Apache-2.0
use super::*;
use alloc::vec;

/// A disk whose writes count only once flushed, and whose power can be cut.
struct Disk {
    data: Vec<u8>,
    pending: Vec<(u64, Block)>,
    writes: usize,
    /// The write at which the power goes: only the start of that block lands.
    cut_at: usize,
    dead: bool,
}

impl Disk {
    fn new(blocks: usize) -> Self {
        Self {
            data: vec![0; blocks * BLOCK_SIZE],
            pending: Vec::new(),
            writes: 0,
            cut_at: usize::MAX,
            dead: false,
        }
    }

    fn put(&mut self, at: u64, bytes: &[u8]) {
        let from = at as usize * BLOCK_SIZE;
        self.data[from..from + bytes.len()].copy_from_slice(bytes);
    }
}

impl Blocks for Disk {
    fn read(&mut self, block: u64, out: &mut Block) -> Result<(), Error> {
        let from = block as usize * BLOCK_SIZE;
        let held = self.pending.iter().rev().find(|p| p.0 == block);
        let bytes = self.data.get(from..from + BLOCK_SIZE);
        let bytes = bytes.ok_or(Error::Io)?;
        out.copy_from_slice(held.map_or(bytes, |p| &p.1[..]));
        Ok(())
    }
    fn write(&mut self, block: u64, data: &Block) -> Result<(), Error> {
        if self.dead || block as usize >= self.data.len() / BLOCK_SIZE {
            return Err(Error::Io);
        }
        self.writes += 1;
        if self.writes == self.cut_at {
            // What was not flushed is lost, or lands in part.
            self.pending.clear();
            // Less than a whole header: the sum is missing.
            self.put(block, &data[..40]);
            self.dead = true;
            return Err(Error::Io);
        }
        self.pending.push((block, *data));
        Ok(())
    }
    fn flush(&mut self) -> Result<(), Error> {
        if self.dead {
            return Err(Error::Io);
        }
        for (at, block) in core::mem::take(&mut self.pending) {
            self.put(at, &block);
        }
        Ok(())
    }
    fn count(&self) -> u64 {
        (self.data.len() / BLOCK_SIZE) as u64
    }
}

fn picture(n: u8) -> Vec<u8> {
    (0..3 * BLOCK_SIZE + 17)
        .map(|i| n ^ (i % 251) as u8)
        .collect()
}

#[test]
fn what_is_saved_is_loaded_again() {
    let mut store = Store::mark(Disk::new(41)).unwrap();
    assert_eq!(store.load(), Ok(None));
    for n in 1..=5 {
        store.save(&picture(n)).unwrap();
        let disk = Disk {
            data: store.disk.data.clone(),
            ..Disk::new(0)
        };
        assert_eq!(Store::open(disk).unwrap().load(), Ok(Some(picture(n))));
    }
    let room = store.room() as usize;
    assert_eq!(store.save(&vec![1; room + 1]), Err(Error::NoRoom));
    store.save(&vec![1; room]).unwrap();
    assert_eq!(store.load(), Ok(Some(vec![1; room])));
}

#[test]
fn a_disk_without_the_mark_is_never_written() {
    let mut other = Disk::new(41);
    other.put(1, b"EFI PART");
    assert_eq!(Store::open(&mut other).err(), Some(Error::NotOurs));
    assert_eq!(Store::mark(&mut other).err(), Some(Error::NotBlank));
    // Something in the very last block is enough to leave it alone.
    let mut other = Disk::new(41);
    other.put(40, b"x");
    assert_eq!(Store::mark(&mut other).err(), Some(Error::NotBlank));
    // A blank disk is not ours either until someone says so.
    let mut blank = Disk::new(41);
    assert_eq!(Store::open(&mut blank).err(), Some(Error::NotOurs));
    assert_eq!(other.writes + blank.writes, 0);
}

#[test]
fn a_power_cut_in_a_save_leaves_the_picture_before_it() {
    // A save is four blocks and a header.
    for cut in 1..=5 {
        for saved in 1..=2 {
            let mut store = Store::mark(Disk::new(41)).unwrap();
            for n in 1..=saved {
                store.save(&picture(n)).unwrap();
            }
            store.disk.cut_at = store.disk.writes + cut;
            assert_eq!(store.save(&picture(9)), Err(Error::Io), "cut {cut}");
            let disk = Disk {
                data: store.disk.data.clone(),
                ..Disk::new(0)
            };
            let mut after = Store::open(disk).unwrap();
            assert_eq!(after.load(), Ok(Some(picture(saved))), "cut {cut}");
        }
    }
}

#[test]
fn a_damaged_slot_is_passed_over_and_saved_over_first() {
    let mut store = Store::mark(Disk::new(41)).unwrap();
    store.save(&picture(1)).unwrap();
    store.save(&picture(2)).unwrap();
    // The second went to the second slot: one of its blocks goes bad.
    let second = store.start(1) + 1;
    store.disk.put(second, b"rot");
    assert_eq!(store.load(), Ok(Some(picture(1))));
    // The next save must not take the slot with the only whole picture.
    store.disk.cut_at = store.disk.writes + 3;
    assert!(store.save(&picture(3)).is_err());
    store.disk.dead = false;
    assert_eq!(store.load(), Ok(Some(picture(1))));
    let first = store.start(0) + 1;
    store.disk.put(first, b"rot");
    assert_eq!(store.load(), Err(Error::Damaged));
}

#[test]
fn folders_and_files_come_back_and_nothing_leaves_the_folder() {
    use crate::archive::{Entry, empty, entries, push};
    let kept = [
        Entry {
            path: "mappe",
            data: None,
        },
        Entry {
            path: "mappe/blåbær.txt",
            data: Some("syltetøy".as_bytes()),
        },
        Entry {
            path: "tom",
            data: Some(b""),
        },
    ];
    let mut bytes = empty();
    for entry in &kept {
        assert!(push(&mut bytes, entry));
    }
    assert_eq!(entries(&bytes).unwrap(), kept);
    for path in ["", "/etc", "a/../b", ".", "a//b"] {
        let entry = Entry { path, data: None };
        assert!(!push(&mut bytes, &entry), "{path:?}");
    }
    // A cut or foreign run of bytes is refused as a whole.
    for len in 0..bytes.len() {
        let whole = entries(&bytes[..len]).is_some_and(|e| e.len() == kept.len());
        assert!(!whole, "cut to {len}");
    }
    let mut outside = empty();
    outside.extend_from_slice(&[0, 2, 0, 0, 0, 0, 0]);
    outside.extend_from_slice(b"..");
    assert_eq!(entries(&outside), None);
}
