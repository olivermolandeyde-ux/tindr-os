// SPDX-License-Identifier: Apache-2.0
//! The data disk. It holds one picture of the user's files in two slots, and a save goes
//! to the slot with the older picture, so that a power cut leaves the newer one whole.
//!
//! Only a disk that carries ZELQA's own mark is ever written to. The mark is put on a
//! disk that holds nothing but zeros, and only when the user has asked for it.
//!
//! Block 0 is the mark. Then come two slots of the same size, each a header block and the
//! blocks of the picture.
#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use sha2::{Digest, Sha256};

pub mod archive;

pub const BLOCK_SIZE: usize = 4096;

/// The disk, in whole blocks.
pub trait Blocks {
    fn read(&mut self, at: u64, out: &mut Block) -> Result<(), Error>;
    fn write(&mut self, at: u64, data: &Block) -> Result<(), Error>;
    /// Makes what has been written stay written.
    fn flush(&mut self) -> Result<(), Error>;
    /// How many blocks there are.
    fn count(&self) -> u64;
}

impl<D: Blocks + ?Sized> Blocks for &mut D {
    fn read(&mut self, at: u64, out: &mut Block) -> Result<(), Error> {
        (**self).read(at, out)
    }
    fn write(&mut self, at: u64, data: &Block) -> Result<(), Error> {
        (**self).write(at, data)
    }
    fn flush(&mut self) -> Result<(), Error> {
        (**self).flush()
    }
    fn count(&self) -> u64 {
        (**self).count()
    }
}

const MARK: &[u8; 8] = b"ZELQADAT";
const SLOT: &[u8; 8] = b"ZELQASLT";
const VERSION: u32 = 1;

/// Why the disk was left as it was, or what could not be done with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The disk could not be read or written.
    Io,
    /// The disk does not carry ZELQA's mark, so it is not touched.
    NotOurs,
    /// The disk holds something, so it is not marked.
    NotBlank,
    /// The disk, or the picture, is too large or too small for the other.
    NoRoom,
    /// Both slots are damaged: there was a picture and it cannot be trusted.
    Damaged,
}

pub type Block = [u8; BLOCK_SIZE];

fn read<D: Blocks>(disk: &mut D, at: u64) -> Result<Block, Error> {
    let mut block = [0u8; BLOCK_SIZE];
    disk.read(at, &mut block)?;
    Ok(block)
}

fn number(block: &Block, at: usize) -> u64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&block[at..at + 8]);
    u64::from_le_bytes(bytes)
}

/// The sum over the first `len` bytes of a header, kept right after them.
fn seal(block: &mut Block, len: usize) {
    let sum = Sha256::digest(&block[..len]);
    block[len..len + 32].copy_from_slice(&sum);
}

fn sealed(block: &Block, len: usize) -> bool {
    Sha256::digest(&block[..len]).as_slice() == &block[len..len + 32]
}

const MARK_LEN: usize = 24;
const HEAD_LEN: usize = 64;

/// What one slot says it holds.
#[derive(Clone, Copy)]
struct Head {
    generation: u64,
    length: u64,
    sum: [u8; 32],
}

/// A disk that carries the mark.
#[derive(Debug)]
pub struct Store<D> {
    disk: D,
    /// Blocks in each slot, the header among them.
    slot: u64,
}

impl<D: Blocks> Store<D> {
    /// Takes a marked disk. Nothing is written.
    pub fn open(mut disk: D) -> Result<Self, Error> {
        let mark = read(&mut disk, 0)?;
        if &mark[..8] != MARK || !sealed(&mark, MARK_LEN) || mark[8..12] != VERSION.to_le_bytes() {
            return Err(Error::NotOurs);
        }
        let slot = number(&mark, 16);
        let all = disk.count();
        if slot < 2 || slot > (all - 1) / 2 {
            return Err(Error::NoRoom);
        }
        Ok(Self { disk, slot })
    }

    /// Marks a disk that holds nothing but zeros. To be called only when the user has
    /// said that this disk is to be ZELQA's.
    pub fn mark(mut disk: D) -> Result<Self, Error> {
        let all = disk.count();
        if all < 5 {
            return Err(Error::NoRoom);
        }
        for at in 0..all {
            if read(&mut disk, at)?.iter().any(|&b| b != 0) {
                return Err(Error::NotBlank);
            }
        }
        let slot = (all - 1) / 2;
        let mut mark = [0u8; BLOCK_SIZE];
        mark[..8].copy_from_slice(MARK);
        mark[8..12].copy_from_slice(&VERSION.to_le_bytes());
        mark[16..24].copy_from_slice(&slot.to_le_bytes());
        seal(&mut mark, MARK_LEN);
        disk.write(0, &mark)?;
        disk.flush()?;
        Ok(Self { disk, slot })
    }

    /// The most a picture can be.
    pub fn room(&self) -> u64 {
        (self.slot - 1) * BLOCK_SIZE as u64
    }

    fn start(&self, which: usize) -> u64 {
        1 + which as u64 * self.slot
    }

    fn head(&mut self, which: usize) -> Result<Option<Head>, Error> {
        let start = self.start(which);
        let block = read(&mut self.disk, start)?;
        if &block[..8] != SLOT || !sealed(&block, HEAD_LEN) {
            return Ok(None);
        }
        let mut sum = [0u8; 32];
        sum.copy_from_slice(&block[24..56]);
        let head = Head {
            generation: number(&block, 8),
            length: number(&block, 16),
            sum,
        };
        Ok((head.length <= self.room()).then_some(head))
    }

    /// The picture of a slot, when it is all there.
    fn picture(&mut self, which: usize, head: Head) -> Result<Option<Vec<u8>>, Error> {
        let length = usize::try_from(head.length).map_err(|_| Error::NoRoom)?;
        let mut out = Vec::with_capacity(length);
        let mut at = self.start(which) + 1;
        while out.len() < length {
            let block = read(&mut self.disk, at)?;
            out.extend_from_slice(&block[..BLOCK_SIZE.min(length - out.len())]);
            at += 1;
        }
        Ok((Sha256::digest(&out).as_slice() == head.sum).then_some(out))
    }

    /// The newest picture that is whole, or `None` when nothing has been saved.
    pub fn load(&mut self) -> Result<Option<Vec<u8>>, Error> {
        let mut heads = [self.head(0)?, self.head(1)?];
        let mut found = false;
        while let Some(which) = newest(&heads) {
            found = true;
            if let Some(head) = heads[which].take()
                && let Some(picture) = self.picture(which, head)?
            {
                return Ok(Some(picture));
            }
        }
        match found {
            true => Err(Error::Damaged),
            false => Ok(None),
        }
    }

    /// Saves `picture` over the older of the two. The blocks reach the disk before the
    /// header that makes them count.
    pub fn save(&mut self, picture: &[u8]) -> Result<(), Error> {
        if picture.len() as u64 > self.room() {
            return Err(Error::NoRoom);
        }
        let mut heads = [self.head(0)?, self.head(1)?];
        // A newer header over damaged blocks must not be what protects the slot.
        for (which, head) in heads.iter_mut().enumerate() {
            if let Some(said) = *head
                && self.picture(which, said)?.is_none()
            {
                *head = None;
            }
        }
        let keep = newest(&heads);
        let which = keep.map_or(0, |k| 1 - k);
        let generation = keep
            .and_then(|k| heads[k])
            .map_or(1, |h| h.generation.saturating_add(1));
        let start = self.start(which);
        for (i, part) in picture.chunks(BLOCK_SIZE).enumerate() {
            let mut block = [0u8; BLOCK_SIZE];
            block[..part.len()].copy_from_slice(part);
            let at = start + 1 + i as u64;
            self.disk.write(at, &block)?;
        }
        self.disk.flush()?;
        let mut block = [0u8; BLOCK_SIZE];
        block[..8].copy_from_slice(SLOT);
        block[8..16].copy_from_slice(&generation.to_le_bytes());
        block[16..24].copy_from_slice(&(picture.len() as u64).to_le_bytes());
        block[24..56].copy_from_slice(&Sha256::digest(picture));
        seal(&mut block, HEAD_LEN);
        self.disk.write(start, &block)?;
        self.disk.flush()
    }
}

fn newest(heads: &[Option<Head>; 2]) -> Option<usize> {
    (0..2)
        .filter_map(|i| heads[i].map(|h| (h.generation, i)))
        .max()
        .map(|(_, i)| i)
}

#[cfg(test)]
mod tests;
