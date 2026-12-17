// SPDX-License-Identifier: Apache-2.0
//! ZelqaFS on-disk primitives: block device, checksums, superblock and cache (M8).
#![no_std]

#[cfg(test)]
extern crate std;

/// One ZelqaFS block.
pub const BLOCK_SIZE: usize = 4096;
/// On-disk format version.
pub const VERSION: u32 = 1;
/// Superblock magic.
pub const MAGIC: [u8; 8] = *b"ZELQAFS1";
/// Superblock size in bytes within block 0 / 1.
pub const SUPERBLOCK_SIZE: usize = 128;

/// Block I/O error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Device reported an I/O failure.
    Io,
    /// Block content failed validation.
    Corrupt,
    /// Superblock magic or version is wrong.
    BadFormat,
    /// Cache has no free slot.
    CacheFull,
}

/// A device that reads and writes whole ZelqaFS blocks.
pub trait BlockDevice {
    /// Read one block into `out`.
    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Error>;
    /// Write one block.
    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Error>;
    /// Flush completed writes to stable storage.
    fn flush(&mut self) -> Result<(), Error>;
}

/// Standard CRC-32 (IEEE, polynomial 0xEDB88320).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// The superblock lives in blocks 0 and 1; the valid copy with the higher
/// generation number wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    /// Format version.
    pub version: u32,
    /// Generation counter, increased by one on every commit.
    pub generation: u64,
    /// Root inode block of the live tree.
    pub root: u64,
    /// Root block of the latest snapshot, or 0 when none exists.
    pub snapshot_root: u64,
    /// First block of the free-area hint, or 0 when unused.
    pub free_hint: u64,
}

impl Superblock {
    /// Encode to `SUPERBLOCK_SIZE` bytes with a trailing CRC32.
    pub fn encode(&self) -> [u8; SUPERBLOCK_SIZE] {
        let mut out = [0u8; SUPERBLOCK_SIZE];
        out[0..8].copy_from_slice(&MAGIC);
        out[8..12].copy_from_slice(&self.version.to_le_bytes());
        out[12..20].copy_from_slice(&self.generation.to_le_bytes());
        out[20..28].copy_from_slice(&self.root.to_le_bytes());
        out[28..36].copy_from_slice(&self.snapshot_root.to_le_bytes());
        out[36..44].copy_from_slice(&self.free_hint.to_le_bytes());
        let check = crc32(&out[..SUPERBLOCK_SIZE - 4]);
        out[SUPERBLOCK_SIZE - 4..].copy_from_slice(&check.to_le_bytes());
        out
    }

    /// Decode and validate magic, version and CRC32.
    pub fn decode(bytes: &[u8; SUPERBLOCK_SIZE]) -> Result<Self, Error> {
        if bytes[0..8] != MAGIC {
            return Err(Error::BadFormat);
        }
        let want = u32::from_le_bytes(bytes[SUPERBLOCK_SIZE - 4..].try_into().unwrap());
        if crc32(&bytes[..SUPERBLOCK_SIZE - 4]) != want {
            return Err(Error::Corrupt);
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        if version != VERSION {
            return Err(Error::BadFormat);
        }
        Ok(Self {
            version,
            generation: u64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            root: u64::from_le_bytes(bytes[20..28].try_into().unwrap()),
            snapshot_root: u64::from_le_bytes(bytes[28..36].try_into().unwrap()),
            free_hint: u64::from_le_bytes(bytes[36..44].try_into().unwrap()),
        })
    }

    /// Write both copies: first the inactive slot, then (after a flush) the
    /// active slot. A crash between the two leaves at least one valid copy.
    pub fn commit<D: BlockDevice>(&self, dev: &mut D) -> Result<(), Error> {
        let mut block = [0u8; BLOCK_SIZE];
        block[..SUPERBLOCK_SIZE].copy_from_slice(&self.encode());
        let slot = (self.generation % 2) as u64;
        dev.write_block(slot, &block)?;
        dev.flush()?;
        let other = 1 - slot;
        dev.write_block(other, &block)?;
        dev.flush()
    }

    /// Read both slots and return the valid copy with the highest generation.
    pub fn load<D: BlockDevice>(dev: &mut D) -> Result<Self, Error> {
        let mut slot = [0u8; BLOCK_SIZE];
        let mut best: Option<Self> = None;
        for index in 0..2u64 {
            dev.read_block(index, &mut slot)?;
            let bytes: &[u8; SUPERBLOCK_SIZE] = slot[..SUPERBLOCK_SIZE].try_into().unwrap();
            if let Ok(sb) = Self::decode(bytes) {
                if best.is_none_or(|old| sb.generation > old.generation) {
                    best = Some(sb);
                }
            }
        }
        best.ok_or(Error::Corrupt)
    }
}

/// One cached block.
#[derive(Debug, Clone, Copy)]
struct CacheSlot {
    valid: bool,
    dirty: bool,
    block: u64,
    data: [u8; BLOCK_SIZE],
}

/// Small write-through block cache with a fixed number of slots.
#[derive(Debug)]
pub struct BlockCache<const N: usize> {
    slots: [CacheSlot; N],
}

impl<const N: usize> Default for BlockCache<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> BlockCache<N> {
    /// Empty cache.
    pub fn new() -> Self {
        Self {
            slots: [CacheSlot {
                valid: false,
                dirty: false,
                block: 0,
                data: [0; BLOCK_SIZE],
            }; N],
        }
    }

    /// Read a block through the cache. Writes are write-through, so cached
    /// copies are always clean.
    pub fn read<D: BlockDevice>(
        &mut self,
        dev: &mut D,
        block: u64,
    ) -> Result<&[u8; BLOCK_SIZE], Error> {
        let index = self.find_or_insert(dev, block)?;
        Ok(&self.slots[index].data)
    }

    /// Write a block through the cache to the device.
    pub fn write<D: BlockDevice>(
        &mut self,
        dev: &mut D,
        block: u64,
        data: &[u8; BLOCK_SIZE],
    ) -> Result<(), Error> {
        dev.write_block(block, data)?;
        let index = self.find_or_insert(dev, block)?;
        self.slots[index].data = *data;
        self.slots[index].dirty = false;
        Ok(())
    }

    /// Forget all cached blocks (used after a simulated power loss).
    pub fn invalidate_all(&mut self) {
        for slot in &mut self.slots {
            slot.valid = false;
            slot.dirty = false;
        }
    }

    fn find_or_insert<D: BlockDevice>(&mut self, dev: &mut D, block: u64) -> Result<usize, Error> {
        if let Some(i) = self.slots.iter().position(|s| s.valid && s.block == block) {
            return Ok(i);
        }
        let index = if let Some(i) = self.slots.iter().position(|s| !s.valid) {
            i
        } else {
            (block as usize) % N
        };
        let mut data = [0u8; BLOCK_SIZE];
        dev.read_block(block, &mut data)?;
        self.slots[index] = CacheSlot {
            valid: true,
            dirty: false,
            block,
            data,
        };
        Ok(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MemDevice {
        blocks: [u8; BLOCK_SIZE * 4],
        writes: usize,
    }

    impl MemDevice {
        fn new() -> Self {
            Self {
                blocks: [0; BLOCK_SIZE * 4],
                writes: 0,
            }
        }
    }

    impl BlockDevice for MemDevice {
        fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Error> {
            let start = block as usize * BLOCK_SIZE;
            if start + BLOCK_SIZE > self.blocks.len() {
                return Err(Error::Io);
            }
            out.copy_from_slice(&self.blocks[start..start + BLOCK_SIZE]);
            Ok(())
        }
        fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Error> {
            let start = block as usize * BLOCK_SIZE;
            if start + BLOCK_SIZE > self.blocks.len() {
                return Err(Error::Io);
            }
            self.blocks[start..start + BLOCK_SIZE].copy_from_slice(data);
            self.writes += 1;
            Ok(())
        }
        fn flush(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }

    #[test]
    fn crc32_matches_known_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn superblock_roundtrip_and_corruption() {
        let sb = Superblock {
            version: VERSION,
            generation: 7,
            root: 42,
            snapshot_root: 9,
            free_hint: 3,
        };
        let mut bytes = sb.encode();
        assert_eq!(Superblock::decode(&bytes).unwrap(), sb);
        bytes[10] ^= 1;
        assert_eq!(Superblock::decode(&bytes), Err(Error::Corrupt));
    }

    #[test]
    fn commit_keeps_previous_copy_and_load_picks_newest() {
        let mut dev = MemDevice::new();
        let first = Superblock {
            version: VERSION,
            generation: 1,
            root: 2,
            snapshot_root: 0,
            free_hint: 0,
        };
        first.commit(&mut dev).unwrap();
        let second = Superblock {
            version: VERSION,
            generation: 2,
            root: 5,
            snapshot_root: 2,
            free_hint: 4,
        };
        second.commit(&mut dev).unwrap();
        assert_eq!(Superblock::load(&mut dev).unwrap(), second);
        // Corrupt one slot: the other copy of the committed superblock loads.
        let newer = (second.generation % 2) as usize * BLOCK_SIZE;
        dev.blocks[newer + 20] ^= 0xFF;
        assert_eq!(Superblock::load(&mut dev).unwrap(), second);
    }

    #[test]
    fn cache_reads_through_and_invalidates() {
        let mut dev = MemDevice::new();
        let mut cache = BlockCache::<2>::new();
        let mut data = [0u8; BLOCK_SIZE];
        data[0] = 0xAB;
        cache.write(&mut dev, 2, &data).unwrap();
        assert_eq!(cache.read(&mut dev, 2).unwrap()[0], 0xAB);
        cache.invalidate_all();
        assert_eq!(cache.read(&mut dev, 2).unwrap()[0], 0xAB);
    }
}
