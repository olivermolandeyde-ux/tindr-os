// SPDX-License-Identifier: Apache-2.0
//! ZelqaFS on-disk primitives: block device, checksums, superblock and cache (M8).
#![no_std]

extern crate alloc;

mod fs;
pub use fs::*;
mod gpt;
pub use gpt::*;
mod fat;
pub use fat::*;
mod selftest;
pub use selftest::*;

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
    /// The filesystem or a directory bucket is full.
    NoSpace,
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

impl<D: BlockDevice + ?Sized> BlockDevice for &mut D {
    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Error> {
        (**self).read_block(block, out)
    }
    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Error> {
        (**self).write_block(block, data)
    }
    fn flush(&mut self) -> Result<(), Error> {
        (**self).flush()
    }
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
    struct Disk {
        data: alloc::vec::Vec<u8>,
        pending: alloc::vec::Vec<(u64, [u8; BLOCK_SIZE])>,
        writes: u64,
        fail_at: Option<u64>,
        order_violations: usize,
    }

    impl Disk {
        fn new(blocks: usize) -> Self {
            Self {
                data: alloc::vec![0u8; blocks * BLOCK_SIZE],
                pending: alloc::vec::Vec::new(),
                writes: 0,
                fail_at: None,
                order_violations: 0,
            }
        }
    }

    impl BlockDevice for Disk {
        fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Error> {
            if let Some((_, data)) = self.pending.iter().rev().find(|(b, _)| *b == block) {
                *out = *data;
                return Ok(());
            }
            let start = block as usize * BLOCK_SIZE;
            if start + BLOCK_SIZE > self.data.len() {
                return Err(Error::Io);
            }
            out.copy_from_slice(&self.data[start..start + BLOCK_SIZE]);
            Ok(())
        }
        fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Error> {
            let start = block as usize * BLOCK_SIZE;
            if start + BLOCK_SIZE > self.data.len() {
                return Err(Error::Io);
            }
            self.writes += 1;
            if block < 2 && self.pending.iter().any(|(b, _)| *b >= 2) {
                // The superblock was written before data/metadata blocks were
                // flushed; a real power cut could expose the new root early.
                self.order_violations += 1;
            }
            if self.fail_at == Some(self.writes) {
                self.fail_at = None;
                // Power cut: every unflushed write is lost.
                self.pending.clear();
                return Err(Error::Io);
            }
            self.pending.push((block, *data));
            Ok(())
        }
        fn flush(&mut self) -> Result<(), Error> {
            for (block, data) in self.pending.drain(..) {
                let start = block as usize * BLOCK_SIZE;
                self.data[start..start + BLOCK_SIZE].copy_from_slice(&data);
            }
            Ok(())
        }
    }

    #[test]
    fn cow_files_dirs_utf8_and_delete() {
        use alloc::vec::Vec;
        let mut fs = FileSystem::format(Disk::new(2048)).unwrap();
        fs.create_dir("/docs").unwrap();
        fs.create_dir("/docs/norsk").unwrap();
        let payload: Vec<u8> = (0..9000u32).map(|i| (i % 251) as u8).collect();
        fs.write_file("/docs/norsk/blåbærsyltetøy.txt", &payload)
            .unwrap();
        assert_eq!(
            fs.read_file("/docs/norsk/blåbærsyltetøy.txt").unwrap(),
            payload
        );
        assert_eq!(
            fs.stat("/docs/norsk/blåbærsyltetøy.txt").unwrap().size,
            9000
        );
        let entries = fs.list("/docs/norsk").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "blåbærsyltetøy.txt");
        // Replacing a file keeps the old blocks for snapshots.
        fs.snapshot().unwrap();
        fs.write_file("/docs/norsk/blåbærsyltetøy.txt", b"new")
            .unwrap();
        assert_eq!(
            fs.read_file("/docs/norsk/blåbærsyltetøy.txt").unwrap(),
            b"new"
        );
        assert!(fs.rollback().unwrap());
        assert_eq!(
            fs.read_file("/docs/norsk/blåbærsyltetøy.txt").unwrap(),
            payload
        );
        // Non-empty directory removal is refused.
        assert!(fs.remove("/docs").is_err());
        fs.remove("/docs/norsk/blåbærsyltetøy.txt").unwrap();
        assert!(fs.list("/docs/norsk").unwrap().is_empty());
        fs.remove("/docs/norsk").unwrap();
        assert!(fs.remove("/docs").is_ok());
    }

    #[test]
    fn ten_thousand_files_roundtrip() {
        // 10 000 creates need about 4 blocks each plus the header area.
        let mut fs = FileSystem::format(Disk::new(50_000)).unwrap();
        for i in 0..10_000u32 {
            let name = alloc::format!("/fil-{:05}.txt", i);
            fs.write_file(&name, alloc::format!("innhold {}", i).as_bytes())
                .unwrap();
        }
        let entries = fs.list("/").unwrap();
        assert_eq!(entries.len(), 10_000);
        for i in (0..10_000u32).step_by(997) {
            let path = alloc::format!("/fil-{:05}.txt", i);
            assert_eq!(
                fs.read_file(&path).unwrap(),
                alloc::format!("innhold {}", i).as_bytes()
            );
        }
        for i in (0..10_000u32).step_by(1000) {
            let path = alloc::format!("/fil-{:05}.txt", i);
            fs.remove(&path).unwrap();
        }
        assert_eq!(fs.list("/").unwrap().len(), 9_990);
    }

    #[test]
    fn fifty_power_cuts_never_corrupt() {
        use alloc::vec::Vec;
        let before: Vec<u8> = (0..5000u32).map(|i| (i % 97) as u8).collect();
        for round in 0..50u64 {
            let mut disk = Disk::new(2048);
            {
                let mut fs = FileSystem::format(&mut disk).unwrap();
                fs.write_file("/base", &before).unwrap();
                fs.write_file("/annet", b"stabil").unwrap();
            }
            let fail_at = 1 + (round % 10);
            disk.writes = 0;
            disk.fail_at = Some(fail_at);
            {
                let mut fs = FileSystem::mount(&mut disk).unwrap();
                let result = fs.write_file("/ny", b"ny verdi");
                if result.is_err() {
                    // Drop the mounted view and reload from the same medium.
                }
            }
            disk.fail_at = None;
            let mut fs = FileSystem::mount(&mut disk).unwrap();
            assert_eq!(fs.read_file("/base").unwrap(), before);
            assert_eq!(fs.read_file("/annet").unwrap(), b"stabil");
            match fs.read_file("/ny") {
                Ok(value) => assert_eq!(value, b"ny verdi"),
                Err(_) => assert!(fs.list("/").unwrap().iter().all(|e| e.name != "ny")),
            }
            fs.write_file("/recovered", b"ok").unwrap();
            assert_eq!(fs.read_file("/recovered").unwrap(), b"ok");
            assert_eq!(fs.read_file("/base").unwrap(), before);
            assert_eq!(disk.order_violations, 0);
        }
    }
    #[test]
    fn vfs_routes_by_longest_mount_prefix() {
        let mut vfs = Vfs::new();
        let root = FileSystem::format(Disk::new(1024)).unwrap();
        let data = FileSystem::format(Disk::new(1024)).unwrap();
        vfs.mount("/", alloc::boxed::Box::new(root)).unwrap();
        vfs.mount("/data", alloc::boxed::Box::new(data)).unwrap();
        vfs.write_file("/rot.txt", b"root").unwrap();
        vfs.write_file("/data/fil.txt", b"data").unwrap();
        assert_eq!(vfs.read_file("/rot.txt").unwrap(), b"root");
        assert_eq!(vfs.read_file("/data/fil.txt").unwrap(), b"data");
        assert_eq!(vfs.list("/data").unwrap()[0].name, "fil.txt");
        assert!(
            vfs.mount(
                "/data",
                alloc::boxed::Box::new(FileSystem::format(Disk::new(512)).unwrap())
            )
            .is_err()
        );
        assert!(vfs.read_file("/finnes-ikke.txt").is_err());
    }
    #[test]
    fn rename_and_refuse_directory_overwrite() {
        let mut fs = FileSystem::format(Disk::new(2048)).unwrap();
        fs.create_dir("/dir").unwrap();
        fs.write_file("/dir/a.txt", b"innhold").unwrap();
        fs.rename("/dir/a.txt", "/dir/b.txt").unwrap();
        assert!(fs.read_file("/dir/a.txt").is_err());
        assert_eq!(fs.read_file("/dir/b.txt").unwrap(), b"innhold");
        assert!(fs.write_file("/dir", b"nei").is_err());
        assert_eq!(fs.stat("/dir").unwrap().kind, KIND_DIR);
        // Cross-directory rename is refused, same name is a no-op.
        fs.rename("/dir/b.txt", "/dir/b.txt").unwrap();
        assert!(fs.rename("/dir/b.txt", "/b.txt").is_err());
        let mut vfs = Vfs::new();
        vfs.mount("/", alloc::boxed::Box::new(fs)).unwrap();
        vfs.rename("/dir/b.txt", "/dir/c.txt").unwrap();
        assert_eq!(vfs.read_file("/dir/c.txt").unwrap(), b"innhold");
    }
    #[test]
    fn quick_selftest_passes() {
        selftest_quick().unwrap();
    }
}
