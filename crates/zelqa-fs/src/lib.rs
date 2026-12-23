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
    /// A directory that still has something in it cannot be removed.
    NotEmpty,
}

/// A device that reads and writes whole ZelqaFS blocks.
pub trait BlockDevice {
    /// Read one block into `out`.
    fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Error>;
    /// Write one block.
    fn write_block(&mut self, block: u64, data: &[u8; BLOCK_SIZE]) -> Result<(), Error>;
    /// Flush completed writes to stable storage.
    fn flush(&mut self) -> Result<(), Error>;
    /// How many blocks the device has, when it says. A device that does is never written
    /// past its end, and blocks nothing uses any more are used again.
    fn block_count(&self) -> Option<u64> {
        None
    }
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
    fn block_count(&self) -> Option<u64> {
        (**self).block_count()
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
        let slot = self.generation % 2;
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
            if let Ok(sb) = Self::decode(bytes)
                && best.is_none_or(|old| sb.generation > old.generation)
            {
                best = Some(sb);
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
mod reuse_tests;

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
        flushes: u64,
        fail_at: Option<u64>,
        fail_flush_at: Option<u64>,
        order_violations: usize,
    }

    impl Disk {
        fn new(blocks: usize) -> Self {
            Self {
                data: alloc::vec![0u8; blocks * BLOCK_SIZE],
                pending: alloc::vec::Vec::new(),
                writes: 0,
                flushes: 0,
                fail_at: None,
                fail_flush_at: None,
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
                if block < 2 {
                    // Torn superblock write: half the sector reaches the medium.
                    let half = BLOCK_SIZE / 2;
                    self.data[start..start + half].copy_from_slice(&data[..half]);
                }
                // Power cut: every other unflushed write is lost.
                self.pending.clear();
                return Err(Error::Io);
            }
            self.pending.push((block, *data));
            Ok(())
        }
        fn flush(&mut self) -> Result<(), Error> {
            self.flushes += 1;
            if self.fail_flush_at == Some(self.flushes) {
                self.fail_flush_at = None;
                // Power cut during flush: half of the pending blocks (or half
                // of the only block) reach stable storage, the rest is lost.
                if self.pending.len() == 1 {
                    let (block, data) = self.pending.remove(0);
                    let start = block as usize * BLOCK_SIZE;
                    let half = BLOCK_SIZE / 2;
                    self.data[start..start + half].copy_from_slice(&data[..half]);
                } else {
                    let half = self.pending.len() / 2;
                    for (block, data) in self.pending.drain(..half) {
                        let start = block as usize * BLOCK_SIZE;
                        self.data[start..start + BLOCK_SIZE].copy_from_slice(&data);
                    }
                }
                self.pending.clear();
                return Err(Error::Io);
            }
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
        assert_eq!(fs.remove("/docs"), Err(Error::NotEmpty));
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
        let mut failures = 0usize;
        for round in 0..50u64 {
            let mut disk = Disk::new(2048);
            {
                let mut fs = FileSystem::format(&mut disk).unwrap();
                fs.write_file("/base", &before).unwrap();
                fs.write_file("/annet", b"stabil").unwrap();
                fs.write_file("/keep", b"flytt").unwrap();
                fs.snapshot().unwrap();
            }
            disk.writes = 0;
            disk.flushes = 0;
            if round % 7 == 0 {
                disk.fail_flush_at = Some(1 + (round % 3));
            } else {
                disk.fail_at = Some(1 + (round % 12));
            }
            let op = round % 5;
            let failed = {
                let mut fs = FileSystem::mount(&mut disk).unwrap();
                match op {
                    0 => fs.write_file("/extra", b"ny verdi").is_err(),
                    1 => fs.snapshot().is_err(),
                    2 => fs.rollback().is_err(),
                    3 => fs.remove("/keep").is_err(),
                    _ => fs.rename("/keep", "/keep2").is_err(),
                }
            };
            if failed {
                failures += 1;
            }
            disk.fail_at = None;
            disk.fail_flush_at = None;
            let mut fs = FileSystem::mount(&mut disk).unwrap();
            assert_eq!(fs.read_file("/base").unwrap(), before);
            assert_eq!(fs.read_file("/annet").unwrap(), b"stabil");
            match fs.read_file("/extra") {
                Ok(value) => assert_eq!(value, b"ny verdi"),
                Err(_) => assert!(fs.list("/").unwrap().iter().all(|e| e.name != "extra")),
            }
            let keep = fs.read_file("/keep");
            let keep2 = fs.read_file("/keep2");
            if op == 4 {
                // Rename is atomic: never both names, never neither.
                assert!(keep.is_ok() != keep2.is_ok());
            }
            if let Ok(value) = keep {
                assert_eq!(value, b"flytt");
            }
            if let Ok(value) = keep2 {
                assert_eq!(value, b"flytt");
            }
            // Post-crash rollback restores the snapshot taken before the edit.
            assert!(fs.rollback().unwrap());
            assert_eq!(fs.read_file("/base").unwrap(), before);
            assert_eq!(fs.read_file("/annet").unwrap(), b"stabil");
            assert_eq!(fs.read_file("/keep").unwrap(), b"flytt");
            assert!(fs.read_file("/keep2").is_err());
            assert!(fs.read_file("/extra").is_err());
            fs.write_file("/recovered", b"ok").unwrap();
            assert_eq!(fs.read_file("/recovered").unwrap(), b"ok");
            assert_eq!(fs.read_file("/base").unwrap(), before);
            assert_eq!(disk.order_violations, 0);
        }
        assert!(failures > 0, "no simulated crash interrupted an operation");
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
        // Cross-directory rename is refused, same name is a no-op, and an
        // existing destination is never silently overwritten.
        fs.write_file("/dir/other.txt", b"annen").unwrap();
        assert!(fs.rename("/dir/b.txt", "/dir/other.txt").is_err());
        assert_eq!(fs.read_file("/dir/other.txt").unwrap(), b"annen");
        fs.rename("/dir/b.txt", "/dir/b.txt").unwrap();
        assert!(fs.rename("/dir/b.txt", "/b.txt").is_err());
        let mut vfs = Vfs::new();
        vfs.mount("/", alloc::boxed::Box::new(fs)).unwrap();
        vfs.rename("/dir/b.txt", "/dir/c.txt").unwrap();
        assert_eq!(vfs.read_file("/dir/c.txt").unwrap(), b"innhold");
    }
    #[test]
    fn a_move_to_another_folder_is_whole_or_not_at_all() {
        let mut fs = FileSystem::format(Disk::new(2048)).unwrap();
        fs.create_dir("/home").unwrap();
        fs.create_dir("/home/kurv").unwrap();
        fs.create_dir("/home/dok").unwrap();
        fs.write_file("/home/dok/a.txt", b"innhold").unwrap();
        fs.move_to("/home/dok/a.txt", "/home/kurv/a.txt").unwrap();
        assert!(fs.read_file("/home/dok/a.txt").is_err());
        assert_eq!(fs.read_file("/home/kurv/a.txt").unwrap(), b"innhold");
        // Back again under another name, and a folder with what is in it.
        fs.move_to("/home/kurv/a.txt", "/home/b.txt").unwrap();
        fs.write_file("/home/dok/c.txt", b"c").unwrap();
        fs.move_to("/home/dok", "/home/kurv/dok").unwrap();
        assert_eq!(fs.read_file("/home/kurv/dok/c.txt").unwrap(), b"c");
        // Nothing is written over, lost, or put inside itself.
        fs.write_file("/home/kurv/b.txt", b"annen").unwrap();
        assert!(fs.move_to("/home/b.txt", "/home/kurv/b.txt").is_err());
        assert_eq!(fs.read_file("/home/b.txt").unwrap(), b"innhold");
        assert_eq!(fs.read_file("/home/kurv/b.txt").unwrap(), b"annen");
        assert!(fs.move_to("/home/kurv", "/home/kurv/dok/kurv").is_err());
        assert!(fs.move_to("/home/ingen", "/home/kurv/ingen").is_err());
        assert!(fs.move_to("/home/b.txt", "/home/ingen/b.txt").is_err());
        assert_eq!(fs.read_file("/home/b.txt").unwrap(), b"innhold");
    }
    #[test]
    fn a_power_cut_in_a_move_leaves_the_file_in_one_place() {
        use alloc::vec::Vec;
        let mut cut = 0usize;
        for at in 1..=20u64 {
            let mut disk = Disk::new(2048);
            {
                let mut fs = FileSystem::format(&mut disk).unwrap();
                fs.create_dir("/a").unwrap();
                fs.create_dir("/b").unwrap();
                fs.write_file("/a/fil", b"flytt").unwrap();
            }
            disk.writes = 0;
            disk.fail_at = Some(at);
            {
                let mut fs = FileSystem::mount(&mut disk).unwrap();
                cut += usize::from(fs.move_to("/a/fil", "/b/fil").is_err());
            }
            disk.fail_at = None;
            let mut fs = FileSystem::mount(&mut disk).unwrap();
            let found: Vec<_> = ["/a/fil", "/b/fil"]
                .iter()
                .filter_map(|p| fs.read_file(p).ok())
                .collect();
            assert_eq!(found, [b"flytt".to_vec()], "cut at write {at}");
        }
        assert!(cut > 0, "the power was never cut in the move");
    }

    #[test]
    fn quick_selftest_passes() {
        selftest_quick().unwrap();
    }
    #[test]
    fn partial_io_and_bucket_overflow_chain() {
        let mut fs = FileSystem::format(Disk::new(8192)).unwrap();
        fs.write_file("/p.bin", b"abcdef").unwrap();
        let mut buf = [0u8; 3];
        assert_eq!(fs.read_at("/p.bin", 2, &mut buf).unwrap(), 3);
        assert_eq!(&buf, b"cde");
        fs.write_at("/p.bin", 8, b"XY").unwrap();
        assert_eq!(fs.read_file("/p.bin").unwrap(), b"abcdef\0\0XY");
        fs.write_at("/p.bin", 1, b"ZZ").unwrap();
        assert_eq!(fs.read_file("/p.bin").unwrap(), b"aZZdef\0\0XY");
        // Extending write_at across several new blocks in one call.
        fs.write_file("/span.bin", b"ab").unwrap();
        let big: alloc::vec::Vec<u8> = (0..9000u32).map(|i| (i % 251) as u8).collect();
        fs.write_at("/span.bin", 8000, &big).unwrap();
        let got = fs.read_file("/span.bin").unwrap();
        assert_eq!(got.len(), 17_000);
        assert_eq!(&got[..2], b"ab");
        assert!(got[2..8000].iter().all(|&b| b == 0));
        assert_eq!(&got[8000..], &big[..]);
        let mut part = [0u8; 4];
        assert_eq!(fs.read_at("/span.bin", 4094, &mut part).unwrap(), 4);
        assert_eq!(&part, &[0, 0, 0, 0]);
        assert_eq!(fs.read_at("/span.bin", 8000, &mut part).unwrap(), 4);
        assert_eq!(&part, &big[..4]);
        // Force more than 64 names into one hash bucket: chain overflow.
        let mut names = alloc::vec::Vec::new();
        let mut i = 0u32;
        while names.len() < 130 {
            let name = alloc::format!("k{}", i);
            if crate::fs::bucket_index(&name) == 0 {
                names.push(name);
            }
            i += 1;
        }
        for name in &names {
            let path = alloc::format!("/{}", name);
            fs.write_file(&path, name.as_bytes()).unwrap();
        }
        assert_eq!(fs.list("/").unwrap().len(), 132);
        for name in names.iter().step_by(17) {
            let path = alloc::format!("/{}", name);
            assert_eq!(fs.read_file(&path).unwrap(), name.as_bytes());
        }
        for name in names.iter().take(10) {
            let path = alloc::format!("/{}", name);
            fs.remove(&path).unwrap();
        }
        assert_eq!(fs.list("/").unwrap().len(), 122);
        // A removed entry from an overflow chain stays removed.
        let path = alloc::format!("/{}", names[0]);
        assert!(fs.read_file(&path).is_err());
    }
    #[test]
    fn corrupt_file_inode_is_rejected_by_read_and_partial_io() {
        let mut disk = Disk::new(256);
        let inode_id = {
            let mut fs = FileSystem::format(&mut disk).unwrap();
            fs.write_file("/f", b"hello").unwrap()
        };
        let off = inode_id as usize * BLOCK_SIZE;
        // Change the block count from 1 to 0 while keeping a valid CRC.
        disk.data[off + 16..off + 20].copy_from_slice(&0u32.to_le_bytes());
        let check = crc32(&disk.data[off..off + 4092]);
        disk.data[off + 4092..off + 4096].copy_from_slice(&check.to_le_bytes());
        let mut fs = FileSystem::mount(&mut disk).unwrap();
        assert_eq!(fs.read_file("/f"), Err(Error::Corrupt));
        let mut buf = [0u8; 4];
        assert_eq!(fs.read_at("/f", 0, &mut buf), Err(Error::Corrupt));
        assert_eq!(fs.write_at("/f", 1, b"xx"), Err(Error::Corrupt));
        assert_eq!(fs.read_file("/f"), Err(Error::Corrupt));
    }

    #[test]
    fn parser_fuzz_random_inputs_do_not_panic() {
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed
        };
        for _ in 0..500 {
            let mut block = [0u8; SUPERBLOCK_SIZE];
            for b in &mut block {
                *b = next() as u8;
            }
            let _ = Superblock::decode(&block);
        }
        for i in 0..300 {
            let len = 512 + (next() as usize % 2048);
            let mut img = alloc::vec![0u8; len];
            for b in &mut img {
                *b = next() as u8;
            }
            if i % 2 == 0 {
                img[510] = 0x55;
                img[511] = 0xAA;
            }
            let _ = Fat::new(&img);
        }
        for i in 0..300 {
            let mut disk = Disk::new(4);
            for b in &mut disk.data {
                *b = next() as u8;
            }
            if i % 2 == 0 {
                disk.data[446 + 4] = 0xEE;
                disk.data[510] = 0x55;
                disk.data[511] = 0xAA;
            }
            if i % 3 == 0 {
                disk.data[512..520].copy_from_slice(b"EFI PART");
            }
            let _ = read_gpt(&mut disk, 512);
        }
        // Valid GPT and FAT images with single-byte mutations must never panic.
        let gpt = selftest::gpt_fixture_for_fuzz();
        for i in 0..gpt.len() {
            let mut disk = Disk::new(4);
            disk.data[..gpt.len()].copy_from_slice(&gpt);
            disk.data[i] ^= 0xAA;
            let _ = read_gpt(&mut disk, 512);
        }
    }
}
