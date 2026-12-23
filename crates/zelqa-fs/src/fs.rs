// SPDX-License-Identifier: Apache-2.0
//! Copy-on-write ZelqaFS: inodes, hashed directories, files and snapshots (M8).
use crate::{BLOCK_SIZE, BlockCache, BlockDevice, Error, Superblock, VERSION, crc32};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Content bytes per checked block (trailing 4 bytes hold the CRC32).
pub const BLOCK_DATA: usize = BLOCK_SIZE - 4;
/// File inode kind.
pub const KIND_FILE: u8 = 1;
/// Directory inode kind.
pub const KIND_DIR: u8 = 2;
const INODE_MAGIC: [u8; 4] = *b"INOD";
const BUCKETS: usize = 256;
const SLOT_SIZE: usize = 56;
const SLOTS_PER_BUCKET: usize = 64;
const NAME_MAX: usize = 47;
const DIR_TABLE_OFF: usize = 32;
const DATA_TABLE_OFF: usize = 32;
const BUCKET_NEXT_OFF: usize = SLOTS_PER_BUCKET * SLOT_SIZE;
const MAX_CHAIN_BLOCKS: usize = 256;
/// Blocks that only removing may take: removing also writes new directory blocks before
/// the old ones are let go, so a full device could not be emptied without them.
const RESERVE: u64 = 16;
/// Maximum file size supported by the direct block table.
pub const MAX_FILE_SIZE: u64 = ((BLOCK_SIZE - DATA_TABLE_OFF) / 8 * BLOCK_DATA) as u64;

/// One directory entry returned by `list` or `stat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// File or directory name.
    pub name: String,
    /// Inode block number.
    pub inode: u64,
    /// `KIND_FILE` or `KIND_DIR`.
    pub kind: u8,
    /// Size in bytes (0 for directories).
    pub size: u64,
}

fn encode_checked(content: &[u8]) -> [u8; BLOCK_SIZE] {
    let mut block = [0u8; BLOCK_SIZE];
    let n = content.len().min(BLOCK_DATA);
    block[..n].copy_from_slice(&content[..n]);
    let check = crc32(&block[..BLOCK_DATA]);
    block[BLOCK_DATA..].copy_from_slice(&check.to_le_bytes());
    block
}

fn verify_checked(block: &[u8; BLOCK_SIZE]) -> Result<(), Error> {
    let want = u32::from_le_bytes(block[BLOCK_DATA..].try_into().unwrap());
    if crc32(&block[..BLOCK_DATA]) != want {
        return Err(Error::Corrupt);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn bucket_index(name: &str) -> usize {
    fnv1a(name)
}

fn fnv1a(name: &str) -> usize {
    let mut hash = 0x811c_9dc5u32;
    for byte in name.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    (hash as usize) % BUCKETS
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && !name.contains('/') && name != "." && name != ".."
}

/// A mounted or newly formatted ZelqaFS instance.
pub struct FileSystem<D: BlockDevice> {
    dev: D,
    sb: Superblock,
    cache: alloc::boxed::Box<BlockCache<8>>,
    /// Blocks before `free_hint` that nothing reaches, found by the last [`Self::collect`].
    free: Vec<u64>,
}

impl<D: BlockDevice> core::fmt::Debug for FileSystem<D> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FileSystem").field("sb", &self.sb).finish()
    }
}

impl<D: BlockDevice> FileSystem<D> {
    /// Format a fresh filesystem and write the first superblock.
    pub fn format(dev: D) -> Result<Self, Error> {
        let sb = Superblock {
            version: VERSION,
            generation: 1,
            root: 0,
            snapshot_root: 0,
            free_hint: 2,
        };
        let mut fs = Self {
            dev,
            sb,
            cache: alloc::boxed::Box::new(BlockCache::new()),
            free: Vec::new(),
        };
        let root = fs.alloc_dir()?;
        fs.sb.root = root;
        fs.dev.flush()?;
        fs.sb.commit(&mut fs.dev)?;
        Ok(fs)
    }

    /// Mount an existing filesystem from the newest valid superblock.
    pub fn mount(mut dev: D) -> Result<Self, Error> {
        let sb = Superblock::load(&mut dev)?;
        let mut fs = Self {
            dev,
            sb,
            cache: alloc::boxed::Box::new(BlockCache::new()),
            free: Vec::new(),
        };
        fs.read_inode(sb.root)?;
        Ok(fs)
    }

    /// Current superblock (for tests and tools).
    pub fn superblock(&self) -> Superblock {
        self.sb
    }

    fn alloc_block(&mut self, content: &[u8]) -> Result<u64, Error> {
        let block = encode_checked(content);
        self.alloc_raw(&block)
    }

    fn alloc_raw(&mut self, block: &[u8; BLOCK_SIZE]) -> Result<u64, Error> {
        let id = match self.free.pop() {
            Some(id) => id,
            None => {
                let id = self.sb.free_hint;
                if self.dev.block_count().is_some_and(|all| id >= all) {
                    return Err(Error::NoSpace);
                }
                self.sb.free_hint = id.checked_add(1).ok_or(Error::Io)?;
                id
            }
        };
        self.cache.write(&mut self.dev, id, block)?;
        Ok(id)
    }

    /// Before a change that may need `need` blocks: finds those that can be used again
    /// when the end of the device is near. Only ever between changes, so that no block
    /// of a change under way is taken for free.
    fn make_room(&mut self, need: usize, keep: u64) -> Result<(), Error> {
        let Some(all) = self.dev.block_count() else {
            return Ok(());
        };
        let need = need as u64 + keep;
        let room = |fs: &Self| fs.free.len() as u64 + all.saturating_sub(fs.sb.free_hint);
        if room(self) < need + 64 {
            self.collect(all)?;
            if room(self) < need {
                return Err(Error::NoSpace);
            }
        }
        Ok(())
    }

    /// Marks what the live tree and the snapshot reach; the rest before `free_hint` is
    /// free. Older trees are gone once a newer one has been committed.
    fn collect(&mut self, all: u64) -> Result<(), Error> {
        let end = self.sb.free_hint.min(all);
        let mut used = alloc::vec![false; end as usize];
        let mut inodes = alloc::vec![self.sb.root];
        if self.sb.snapshot_root != 0 {
            inodes.push(self.sb.snapshot_root);
        }
        // `true` when the block was not marked before.
        let mark = |used: &mut [bool], id: u64| {
            let slot = used.get_mut(id as usize).ok_or(Error::Corrupt)?;
            Ok::<bool, Error>(!core::mem::replace(slot, true))
        };
        while let Some(id) = inodes.pop() {
            if !mark(&mut used, id)? {
                continue;
            }
            let inode = self.read_inode(id)?;
            if Self::inode_kind(&inode) == KIND_FILE {
                for block in Self::decode_file_inode(&inode)?.1 {
                    mark(&mut used, block)?;
                }
                continue;
            }
            for bucket in 0..BUCKETS {
                let mut next = self.dir_bucket(&inode, bucket)?;
                let mut guard = 0;
                while next != 0 && mark(&mut used, next)? {
                    guard += 1;
                    if guard > MAX_CHAIN_BLOCKS {
                        return Err(Error::Corrupt);
                    }
                    let block = self.read_checked(next)?;
                    for slot in 0..SLOTS_PER_BUCKET {
                        let off = slot * SLOT_SIZE;
                        let child = u64::from_le_bytes(block[off..off + 8].try_into().unwrap());
                        if child != 0 {
                            inodes.push(child);
                        }
                    }
                    next = u64::from_le_bytes(
                        block[BUCKET_NEXT_OFF..BUCKET_NEXT_OFF + 8]
                            .try_into()
                            .unwrap(),
                    );
                }
            }
        }
        // The two superblock slots come first. Lowest last, so that it is taken first.
        self.free = (2..end).rev().filter(|&id| !used[id as usize]).collect();
        Ok(())
    }

    fn read_checked(&mut self, id: u64) -> Result<[u8; BLOCK_SIZE], Error> {
        let block = *self.cache.read(&mut self.dev, id)?;
        verify_checked(&block)?;
        Ok(block)
    }

    fn alloc_dir(&mut self) -> Result<u64, Error> {
        let mut content = [0u8; 4096];
        content[0..4].copy_from_slice(&INODE_MAGIC);
        content[4] = KIND_DIR;
        self.alloc_block(&content)
    }

    fn make_file_content(&self, size: u64, blocks: &[u64]) -> [u8; 4096] {
        let mut content = [0u8; 4096];
        content[0..4].copy_from_slice(&INODE_MAGIC);
        content[4] = KIND_FILE;
        content[8..16].copy_from_slice(&size.to_le_bytes());
        content[16..20].copy_from_slice(&(blocks.len() as u32).to_le_bytes());
        for (i, id) in blocks.iter().enumerate() {
            let off = DATA_TABLE_OFF + i * 8;
            content[off..off + 8].copy_from_slice(&id.to_le_bytes());
        }
        content
    }

    fn read_inode(&mut self, id: u64) -> Result<[u8; BLOCK_SIZE], Error> {
        let block = self.read_checked(id)?;
        if block[0..4] != INODE_MAGIC {
            return Err(Error::Corrupt);
        }
        match block[4] {
            KIND_FILE | KIND_DIR => Ok(block),
            _ => Err(Error::Corrupt),
        }
    }

    fn inode_kind(block: &[u8; BLOCK_SIZE]) -> u8 {
        block[4]
    }

    fn dir_bucket(&mut self, dir: &[u8; BLOCK_SIZE], bucket: usize) -> Result<u64, Error> {
        let off = DIR_TABLE_OFF + bucket * 8;
        Ok(u64::from_le_bytes(dir[off..off + 8].try_into().unwrap()))
    }

    fn find_in_dir(&mut self, dir_id: u64, name: &str) -> Result<Option<u64>, Error> {
        let dir = self.read_inode(dir_id)?;
        if Self::inode_kind(&dir) != KIND_DIR {
            return Err(Error::BadFormat);
        }
        let mut bucket_id = self.dir_bucket(&dir, fnv1a(name))?;
        let mut guard = 0;
        while bucket_id != 0 {
            guard += 1;
            if guard > MAX_CHAIN_BLOCKS {
                return Err(Error::Corrupt);
            }
            let bucket = self.read_checked(bucket_id)?;
            for slot in 0..SLOTS_PER_BUCKET {
                let off = slot * SLOT_SIZE;
                let inode = u64::from_le_bytes(bucket[off..off + 8].try_into().unwrap());
                let len = bucket[off + 8] as usize;
                if inode != 0
                    && len == name.len()
                    && &bucket[off + 9..off + 9 + len] == name.as_bytes()
                {
                    return Ok(Some(inode));
                }
            }
            bucket_id = u64::from_le_bytes(
                bucket[BUCKET_NEXT_OFF..BUCKET_NEXT_OFF + 8]
                    .try_into()
                    .unwrap(),
            );
        }
        Ok(None)
    }

    fn rechecksum(mut block: [u8; BLOCK_SIZE]) -> [u8; BLOCK_SIZE] {
        let check = crc32(&block[..BLOCK_DATA]);
        block[BLOCK_DATA..].copy_from_slice(&check.to_le_bytes());
        block
    }

    /// Copy-on-write insert, replace or delete of one directory entry.
    /// Buckets chain through the next pointer at `BUCKET_NEXT_OFF`; a full
    /// bucket gets a new head block instead of failing.
    fn set_in_dir(
        &mut self,
        dir_id: u64,
        name: &str,
        new_inode: Option<u64>,
    ) -> Result<u64, Error> {
        if !valid_name(name) {
            return Err(Error::BadFormat);
        }
        let dir = self.read_inode(dir_id)?;
        if Self::inode_kind(&dir) != KIND_DIR {
            return Err(Error::BadFormat);
        }
        let bucket_index = fnv1a(name);
        let head_id = self.dir_bucket(&dir, bucket_index)?;
        let mut chain: Vec<[u8; BLOCK_SIZE]> = Vec::new();
        let mut current = head_id;
        let mut found: Option<(usize, usize)> = None;
        let mut free: Option<(usize, usize)> = None;
        let mut guard = 0;
        while current != 0 {
            guard += 1;
            if guard > MAX_CHAIN_BLOCKS {
                return Err(Error::Corrupt);
            }
            let block = self.read_checked(current)?;
            for slot in 0..SLOTS_PER_BUCKET {
                let off = slot * SLOT_SIZE;
                let inode = u64::from_le_bytes(block[off..off + 8].try_into().unwrap());
                let len = block[off + 8] as usize;
                if inode != 0
                    && len == name.len()
                    && &block[off + 9..off + 9 + len] == name.as_bytes()
                {
                    found = Some((chain.len(), slot));
                } else if inode == 0 && free.is_none() {
                    free = Some((chain.len(), slot));
                }
            }
            let next = u64::from_le_bytes(
                block[BUCKET_NEXT_OFF..BUCKET_NEXT_OFF + 8]
                    .try_into()
                    .unwrap(),
            );
            chain.push(block);
            current = next;
        }
        let target = match (new_inode, found) {
            (None, None) => return Ok(dir_id),
            (None, Some(pos)) => pos,
            (Some(_), Some(pos)) => pos,
            (Some(_), None) => match free {
                Some(pos) => pos,
                None => {
                    if chain.len() >= MAX_CHAIN_BLOCKS {
                        return Err(Error::NoSpace);
                    }
                    // Append a fresh head bucket holding the new entry. A
                    // non-empty existing chain becomes its next block.
                    let mut block = [0u8; BLOCK_SIZE];
                    let off = 0;
                    let inode = new_inode.unwrap();
                    block[off..off + 8].copy_from_slice(&inode.to_le_bytes());
                    block[off + 8] = name.len() as u8;
                    block[off + 9..off + 9 + name.len()].copy_from_slice(name.as_bytes());
                    block[BUCKET_NEXT_OFF..BUCKET_NEXT_OFF + 8]
                        .copy_from_slice(&head_id.to_le_bytes());
                    let new_head = self.alloc_block(&block)?;
                    return self.write_dir_bucket_ptr(dir, bucket_index, new_head);
                }
            },
        };
        let (bucket_pos, slot) = target;
        let off = slot * SLOT_SIZE;
        match new_inode {
            Some(inode) => {
                chain[bucket_pos][off..off + 8].copy_from_slice(&inode.to_le_bytes());
                chain[bucket_pos][off + 8] = name.len() as u8;
                chain[bucket_pos][off + 9..off + 9 + NAME_MAX].fill(0);
                chain[bucket_pos][off + 9..off + 9 + name.len()].copy_from_slice(name.as_bytes());
            }
            None => {
                chain[bucket_pos][off..off + SLOT_SIZE].fill(0);
            }
        }
        let empty = (0..SLOTS_PER_BUCKET).all(|slot| {
            let off = slot * SLOT_SIZE;
            chain[bucket_pos][off..off + 8] == [0; 8]
        });
        // Rebuild the chain from the changed bucket back to the head. Each
        // preceding bucket only needs its next pointer updated. An empty bucket is
        // left out, so that what was removed gives its room back.
        let mut child_id = if empty {
            u64::from_le_bytes(
                chain[bucket_pos][BUCKET_NEXT_OFF..BUCKET_NEXT_OFF + 8]
                    .try_into()
                    .unwrap(),
            )
        } else {
            self.alloc_block(&chain[bucket_pos])?
        };
        for j in (0..bucket_pos).rev() {
            let mut block = chain[j];
            block[BUCKET_NEXT_OFF..BUCKET_NEXT_OFF + 8].copy_from_slice(&child_id.to_le_bytes());
            child_id = self.alloc_block(&block)?;
        }
        self.write_dir_bucket_ptr(dir, bucket_index, child_id)
    }

    fn write_dir_bucket_ptr(
        &mut self,
        dir: [u8; BLOCK_SIZE],
        bucket_index: usize,
        new_bucket: u64,
    ) -> Result<u64, Error> {
        let mut new_dir = dir;
        let off = DIR_TABLE_OFF + bucket_index * 8;
        new_dir[off..off + 8].copy_from_slice(&new_bucket.to_le_bytes());
        let new_dir = Self::rechecksum(new_dir);
        self.alloc_raw(&new_dir)
    }

    fn split_path(path: &str) -> Result<Vec<&str>, Error> {
        if path == "/" {
            return Ok(Vec::new());
        }
        let trimmed = path.strip_prefix('/').unwrap_or(path);
        if trimmed.is_empty() || trimmed.ends_with('/') {
            return Err(Error::BadFormat);
        }
        let parts: Vec<&str> = trimmed.split('/').collect();
        if parts.iter().any(|p| !valid_name(p)) {
            return Err(Error::BadFormat);
        }
        Ok(parts)
    }

    fn resolve(&mut self, path: &str) -> Result<u64, Error> {
        let parts = Self::split_path(path)?;
        let mut inode = self.sb.root;
        for name in parts {
            let dir = self.read_inode(inode)?;
            if Self::inode_kind(&dir) != KIND_DIR {
                return Err(Error::BadFormat);
            }
            inode = self.find_in_dir(inode, name)?.ok_or(Error::BadFormat)?;
        }
        Ok(inode)
    }

    fn modify_dir_chain<F>(&mut self, dir_id: u64, dirs: &[&str], action: F) -> Result<u64, Error>
    where
        F: FnOnce(&mut Self, u64) -> Result<u64, Error>,
    {
        if dirs.is_empty() {
            return action(self, dir_id);
        }
        let child_name = dirs[0];
        let child_id = self
            .find_in_dir(dir_id, child_name)?
            .ok_or(Error::BadFormat)?;
        let child = self.read_inode(child_id)?;
        if Self::inode_kind(&child) != KIND_DIR {
            return Err(Error::BadFormat);
        }
        let new_child = self.modify_dir_chain(child_id, &dirs[1..], action)?;
        if new_child == child_id {
            return Ok(dir_id);
        }
        self.set_in_dir(dir_id, child_name, Some(new_child))
    }

    fn commit_new_root(&mut self, new_root: u64) -> Result<(), Error> {
        if new_root != self.sb.root {
            self.sb.root = new_root;
        }
        self.sb.generation = self.sb.generation.checked_add(1).ok_or(Error::Io)?;
        // Data and metadata blocks must reach the device before the superblock
        // that makes them reachable is written.
        self.dev.flush()?;
        self.sb.commit(&mut self.dev)
    }

    /// Create or replace a file. Parent directories must exist.
    pub fn write_file(&mut self, path: &str, data: &[u8]) -> Result<u64, Error> {
        if data.len() as u64 > MAX_FILE_SIZE {
            return Err(Error::Io);
        }
        let parts = Self::split_path(path)?;
        if parts.is_empty() {
            return Err(Error::BadFormat);
        }
        self.make_room(data.len().div_ceil(BLOCK_DATA) + parts.len() * 4, RESERVE)?;
        // Only replace an existing file; replacing a directory is refused.
        if let Ok(inode_id) = self.resolve(path) {
            let old = self.read_inode(inode_id)?;
            if Self::inode_kind(&old) != KIND_FILE {
                return Err(Error::BadFormat);
            }
        }
        let mut blocks = Vec::new();
        for chunk in data.chunks(BLOCK_DATA) {
            blocks.push(self.alloc_block(chunk)?);
        }
        let inode_content = self.make_file_content(data.len() as u64, &blocks);
        let new_inode_id = self.alloc_block(&inode_content)?;
        let leaf = parts[parts.len() - 1];
        let parent_parts = parts[..parts.len() - 1].to_vec();
        let new_root = self.modify_dir_chain(self.sb.root, &parent_parts, |fs, dir_id| {
            fs.set_in_dir(dir_id, leaf, Some(new_inode_id))
        })?;
        self.commit_new_root(new_root)?;
        Ok(new_inode_id)
    }

    /// Decode and validate a file inode: size, block count and block ids.
    fn decode_file_inode(inode: &[u8; BLOCK_SIZE]) -> Result<(usize, Vec<u64>), Error> {
        let size = u64::from_le_bytes(inode[8..16].try_into().unwrap());
        if size > MAX_FILE_SIZE {
            return Err(Error::Corrupt);
        }
        let size = size as usize;
        let count = u32::from_le_bytes(inode[16..20].try_into().unwrap()) as usize;
        let needed = size.div_ceil(BLOCK_DATA);
        let capacity = (BLOCK_SIZE - DATA_TABLE_OFF) / 8;
        if count > capacity || count != needed {
            return Err(Error::Corrupt);
        }
        let mut blocks = Vec::with_capacity(count);
        for i in 0..count {
            let off = DATA_TABLE_OFF + i * 8;
            let block_id = u64::from_le_bytes(inode[off..off + 8].try_into().unwrap());
            if block_id < 2 {
                return Err(Error::Corrupt);
            }
            blocks.push(block_id);
        }
        Ok((size, blocks))
    }

    /// Read a whole file.
    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>, Error> {
        let inode_id = self.resolve(path)?;
        let inode = self.read_inode(inode_id)?;
        if Self::inode_kind(&inode) != KIND_FILE {
            return Err(Error::BadFormat);
        }
        let (size, blocks) = Self::decode_file_inode(&inode)?;
        let mut out = Vec::with_capacity(size);
        for (i, block_id) in blocks.iter().enumerate() {
            let block = self.read_checked(*block_id)?;
            let remaining = size - i * BLOCK_DATA;
            let take = remaining.min(BLOCK_DATA);
            out.extend_from_slice(&block[..take]);
        }
        Ok(out)
    }

    /// Create a directory. Parents must exist.
    pub fn create_dir(&mut self, path: &str) -> Result<u64, Error> {
        let parts = Self::split_path(path)?;
        if parts.is_empty() {
            return Err(Error::BadFormat);
        }
        if self.resolve(path).is_ok() {
            return Err(Error::BadFormat);
        }
        self.make_room(parts.len() * 4, RESERVE)?;
        let dir_id = self.alloc_dir()?;
        let leaf = parts[parts.len() - 1];
        let parent_parts = parts[..parts.len() - 1].to_vec();
        let new_root = self.modify_dir_chain(self.sb.root, &parent_parts, |fs, parent_id| {
            fs.set_in_dir(parent_id, leaf, Some(dir_id))
        })?;
        self.commit_new_root(new_root)?;
        Ok(dir_id)
    }

    /// Remove a file or an empty directory.
    pub fn remove(&mut self, path: &str) -> Result<(), Error> {
        let parts = Self::split_path(path)?;
        if parts.is_empty() {
            return Err(Error::BadFormat);
        }
        let inode_id = self.resolve(path)?;
        let inode = self.read_inode(inode_id)?;
        if Self::inode_kind(&inode) == KIND_DIR && !self.list(path)?.is_empty() {
            return Err(Error::NotEmpty);
        }
        self.make_room(parts.len() * 4, 0)?;
        let leaf = parts[parts.len() - 1];
        let parent_parts = parts[..parts.len() - 1].to_vec();
        let new_root = self.modify_dir_chain(self.sb.root, &parent_parts, |fs, parent_id| {
            fs.set_in_dir(parent_id, leaf, None)
        })?;
        self.commit_new_root(new_root)?;
        Ok(())
    }

    /// List a directory in on-disk bucket and slot order.
    pub fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, Error> {
        let dir_id = self.resolve(path)?;
        let dir = self.read_inode(dir_id)?;
        if Self::inode_kind(&dir) != KIND_DIR {
            return Err(Error::BadFormat);
        }
        let mut out = Vec::new();
        for bucket_idx in 0..BUCKETS {
            let mut bucket_id = self.dir_bucket(&dir, bucket_idx)?;
            let mut guard = 0;
            while bucket_id != 0 {
                guard += 1;
                if guard > MAX_CHAIN_BLOCKS {
                    return Err(Error::Corrupt);
                }
                let bucket = self.read_checked(bucket_id)?;
                for slot in 0..SLOTS_PER_BUCKET {
                    let off = slot * SLOT_SIZE;
                    let inode_id = u64::from_le_bytes(bucket[off..off + 8].try_into().unwrap());
                    if inode_id == 0 {
                        continue;
                    }
                    let len = bucket[off + 8] as usize;
                    if len > NAME_MAX {
                        return Err(Error::Corrupt);
                    }
                    let name = core::str::from_utf8(&bucket[off + 9..off + 9 + len])
                        .map_err(|_| Error::Corrupt)?
                        .to_string();
                    let inode = self.read_inode(inode_id)?;
                    let size = u64::from_le_bytes(inode[8..16].try_into().unwrap());
                    out.push(DirEntry {
                        name,
                        inode: inode_id,
                        kind: Self::inode_kind(&inode),
                        size,
                    });
                }
                bucket_id = u64::from_le_bytes(
                    bucket[BUCKET_NEXT_OFF..BUCKET_NEXT_OFF + 8]
                        .try_into()
                        .unwrap(),
                );
            }
        }
        Ok(out)
    }

    /// Stat one path.
    pub fn stat(&mut self, path: &str) -> Result<DirEntry, Error> {
        let inode_id = self.resolve(path)?;
        let inode = self.read_inode(inode_id)?;
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        Ok(DirEntry {
            name,
            inode: inode_id,
            kind: Self::inode_kind(&inode),
            size: u64::from_le_bytes(inode[8..16].try_into().unwrap()),
        })
    }

    /// Rename an entry within the same directory (atomic COW update).
    pub fn rename(&mut self, old_path: &str, new_path: &str) -> Result<(), Error> {
        let old_parts = Self::split_path(old_path)?;
        let new_parts = Self::split_path(new_path)?;
        if old_parts.is_empty() || new_parts.is_empty() || old_parts.len() != new_parts.len() {
            return Err(Error::BadFormat);
        }
        let parents_equal = old_parts[..old_parts.len() - 1] == new_parts[..new_parts.len() - 1];
        if !parents_equal {
            return Err(Error::BadFormat);
        }
        let old_name = old_parts[old_parts.len() - 1];
        let new_name = new_parts[new_parts.len() - 1];
        if old_name == new_name {
            return Ok(());
        }
        let inode_id = self.resolve(old_path)?;
        if self.resolve(new_path).is_ok() {
            return Err(Error::BadFormat);
        }
        self.make_room(old_parts.len() * 8, RESERVE)?;
        let parent_parts = old_parts[..old_parts.len() - 1].to_vec();
        let new_root = self.modify_dir_chain(self.sb.root, &parent_parts, |fs, dir_id| {
            let interim = fs.set_in_dir(dir_id, old_name, None)?;
            fs.set_in_dir(interim, new_name, Some(inode_id))
        })?;
        self.commit_new_root(new_root)
    }

    /// Moves a file or folder to another folder, or renames it. Nothing is written over,
    /// and a folder cannot be put inside itself. Both folders change in one commit: after
    /// a power cut it is in the one or in the other, never in both and never in neither.
    pub fn move_to(&mut self, old_path: &str, new_path: &str) -> Result<(), Error> {
        let old_parts = Self::split_path(old_path)?;
        let new_parts = Self::split_path(new_path)?;
        let (Some((&old_name, old_parent)), Some((&new_name, new_parent))) =
            (old_parts.split_last(), new_parts.split_last())
        else {
            return Err(Error::BadFormat);
        };
        if old_parent == new_parent {
            return self.rename(old_path, new_path);
        }
        if new_parts.starts_with(&old_parts) {
            return Err(Error::BadFormat);
        }
        let inode_id = self.resolve(old_path)?;
        if self.resolve(new_path).is_ok() {
            return Err(Error::BadFormat);
        }
        // A move adds nothing, and it is how things are thrown away: it may use the reserve,
        // as `remove` does, so that a full disk can still be cleared.
        self.make_room((old_parts.len() + new_parts.len()) * 2, 0)?;
        let old_parent = old_parent.to_vec();
        let without = self.modify_dir_chain(self.sb.root, &old_parent, |fs, dir_id| {
            fs.set_in_dir(dir_id, old_name, None)
        })?;
        let new_parent = new_parent.to_vec();
        let new_root = self.modify_dir_chain(without, &new_parent, |fs, dir_id| {
            fs.set_in_dir(dir_id, new_name, Some(inode_id))
        })?;
        self.commit_new_root(new_root)
    }

    /// Read up to `out.len()` bytes starting at `offset` (partial I/O).
    pub fn read_at(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let inode_id = self.resolve(path)?;
        let inode = self.read_inode(inode_id)?;
        if Self::inode_kind(&inode) != KIND_FILE {
            return Err(Error::BadFormat);
        }
        let (size, blocks) = Self::decode_file_inode(&inode)?;
        let start = usize::try_from(offset).map_err(|_| Error::Io)?;
        if start >= size || out.is_empty() {
            return Ok(0);
        }
        let n = out.len().min(size - start);
        let mut done = 0usize;
        while done < n {
            let pos = start + done;
            let block_index = pos / BLOCK_DATA;
            let in_block = pos % BLOCK_DATA;
            let take = (n - done).min(BLOCK_DATA - in_block);
            let block = self.read_checked(blocks[block_index])?;
            out[done..done + take].copy_from_slice(&block[in_block..in_block + take]);
            done += take;
        }
        Ok(n)
    }

    /// Overwrite part of a file, growing it with zero bytes when needed.
    /// Only the affected data blocks are rewritten; untouched blocks are
    /// shared with the old COW file. Corrupt files return an error.
    pub fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), Error> {
        let inode_id = self.resolve(path)?;
        let inode = self.read_inode(inode_id)?;
        if Self::inode_kind(&inode) != KIND_FILE {
            return Err(Error::BadFormat);
        }
        let (old_size, old_blocks) = Self::decode_file_inode(&inode)?;
        let start = usize::try_from(offset).map_err(|_| Error::Io)?;
        let end = start.checked_add(data.len()).ok_or(Error::Io)?;
        if end as u64 > MAX_FILE_SIZE {
            return Err(Error::Io);
        }
        if data.is_empty() {
            return Ok(());
        }
        let need = data.len().div_ceil(BLOCK_DATA) + 2 + Self::split_path(path)?.len() * 4;
        self.make_room(need, RESERVE)?;
        let new_size = old_size.max(end);
        let new_count = new_size.div_ceil(BLOCK_DATA);
        let mut blocks = Vec::with_capacity(new_count);
        for i in 0..new_count {
            let block_start = i * BLOCK_DATA;
            let block_end = block_start + BLOCK_DATA;
            let ov_start = start.max(block_start);
            let ov_end = end.min(block_end);
            if ov_start >= ov_end && i < old_blocks.len() {
                blocks.push(old_blocks[i]);
                continue;
            }
            let mut content = [0u8; BLOCK_DATA];
            if let Some(&old_id) = old_blocks.get(i) {
                let old = self.read_checked(old_id)?;
                let valid = old_size.saturating_sub(block_start).min(BLOCK_DATA);
                content[..valid].copy_from_slice(&old[..valid]);
            }
            if ov_start < ov_end {
                content[ov_start - block_start..ov_end - block_start]
                    .copy_from_slice(&data[ov_start - start..ov_end - start]);
            }
            blocks.push(self.alloc_block(&content)?);
        }
        let content = self.make_file_content(new_size as u64, &blocks);
        let new_inode_id = self.alloc_block(&content)?;
        let parts = Self::split_path(path)?;
        if parts.is_empty() {
            return Err(Error::BadFormat);
        }
        let leaf = parts[parts.len() - 1];
        let parent_parts = parts[..parts.len() - 1].to_vec();
        let new_root = self.modify_dir_chain(self.sb.root, &parent_parts, |fs, dir_id| {
            fs.set_in_dir(dir_id, leaf, Some(new_inode_id))
        })?;
        self.commit_new_root(new_root)
    }

    /// Save the current root as the snapshot root.
    pub fn snapshot(&mut self) -> Result<(), Error> {
        self.sb.snapshot_root = self.sb.root;
        self.sb.generation = self.sb.generation.checked_add(1).ok_or(Error::Io)?;
        self.sb.commit(&mut self.dev)
    }

    /// Roll the live root back to the snapshot root. Returns false when no
    /// snapshot exists.
    pub fn rollback(&mut self) -> Result<bool, Error> {
        if self.sb.snapshot_root == 0 {
            return Ok(false);
        }
        self.sb.root = self.sb.snapshot_root;
        self.sb.generation = self.sb.generation.checked_add(1).ok_or(Error::Io)?;
        self.sb.commit(&mut self.dev)?;
        Ok(true)
    }
}

/// Common file operations for a mounted volume.
pub trait Volume {
    /// Read a whole file.
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, Error>;
    /// Create or replace a file.
    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<u64, Error>;
    /// Create a directory.
    fn create_dir(&mut self, path: &str) -> Result<u64, Error>;
    /// Remove a file or empty directory.
    fn remove(&mut self, path: &str) -> Result<(), Error>;
    /// Rename within one directory.
    fn rename(&mut self, old_path: &str, new_path: &str) -> Result<(), Error>;
    /// Like `rename`, but also from one folder to another. A volume that cannot says no.
    fn move_to(&mut self, old_path: &str, new_path: &str) -> Result<(), Error> {
        self.rename(old_path, new_path)
    }
    /// Partial read at byte offset.
    fn read_at(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error>;
    /// Partial write at byte offset.
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), Error>;
    /// List a directory.
    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, Error>;
    /// Stat a path.
    fn stat(&mut self, path: &str) -> Result<DirEntry, Error>;
    /// Save a snapshot.
    fn snapshot(&mut self) -> Result<(), Error>;
    /// Roll back to the snapshot; false when none exists.
    fn rollback(&mut self) -> Result<bool, Error>;
}

impl<D: BlockDevice> Volume for FileSystem<D> {
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, Error> {
        FileSystem::read_file(self, path)
    }
    fn write_file(&mut self, path: &str, data: &[u8]) -> Result<u64, Error> {
        FileSystem::write_file(self, path, data)
    }
    fn create_dir(&mut self, path: &str) -> Result<u64, Error> {
        FileSystem::create_dir(self, path)
    }
    fn remove(&mut self, path: &str) -> Result<(), Error> {
        FileSystem::remove(self, path)
    }
    fn rename(&mut self, old_path: &str, new_path: &str) -> Result<(), Error> {
        FileSystem::rename(self, old_path, new_path)
    }
    fn move_to(&mut self, old_path: &str, new_path: &str) -> Result<(), Error> {
        FileSystem::move_to(self, old_path, new_path)
    }
    fn read_at(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        FileSystem::read_at(self, path, offset, out)
    }
    fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), Error> {
        FileSystem::write_at(self, path, offset, data)
    }
    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, Error> {
        FileSystem::list(self, path)
    }
    fn stat(&mut self, path: &str) -> Result<DirEntry, Error> {
        FileSystem::stat(self, path)
    }
    fn snapshot(&mut self) -> Result<(), Error> {
        FileSystem::snapshot(self)
    }
    fn rollback(&mut self) -> Result<bool, Error> {
        FileSystem::rollback(self)
    }
}

struct Mount<'a> {
    prefix: String,
    volume: alloc::boxed::Box<dyn Volume + 'a>,
}

/// Virtual file system mount table. Each volume owns a path prefix; the
/// longest matching prefix wins.
pub struct Vfs<'a> {
    mounts: Vec<Mount<'a>>,
}

impl core::fmt::Debug for Vfs<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Vfs")
            .field("mounts", &self.mounts.len())
            .finish()
    }
}

impl<'a> Vfs<'a> {
    /// Empty mount table.
    pub fn new() -> Self {
        Self { mounts: Vec::new() }
    }

    /// Mount `volume` at `prefix` (`/` or `/name`).
    pub fn mount(
        &mut self,
        prefix: &str,
        volume: alloc::boxed::Box<dyn Volume + 'a>,
    ) -> Result<(), Error> {
        if !prefix.starts_with('/')
            || (prefix != "/" && (prefix.ends_with('/') || prefix.len() < 2))
        {
            return Err(Error::BadFormat);
        }
        if self.mounts.iter().any(|m| m.prefix == prefix) {
            return Err(Error::BadFormat);
        }
        self.mounts.push(Mount {
            prefix: prefix.to_string(),
            volume,
        });
        Ok(())
    }

    fn target(&mut self, path: &str) -> Result<(&mut (dyn Volume + 'a), String), Error> {
        if !path.starts_with('/') {
            return Err(Error::BadFormat);
        }
        let mut best = 0usize;
        let mut best_len = 0usize;
        let mut relative = String::new();
        let mut found = false;
        for (i, m) in self.mounts.iter().enumerate() {
            let rest = if m.prefix == "/" {
                Some(path)
            } else if path == m.prefix {
                Some("/")
            } else {
                path.strip_prefix(&m.prefix).filter(|r| r.starts_with('/'))
            };
            if let Some(rest) = rest
                && (!found || m.prefix.len() > best_len)
            {
                found = true;
                best = i;
                best_len = m.prefix.len();
                relative = rest.to_string();
            }
        }
        if !found {
            return Err(Error::BadFormat);
        }
        Ok((self.mounts[best].volume.as_mut(), relative))
    }

    /// Read a whole file through the mount table.
    pub fn read_file(&mut self, path: &str) -> Result<Vec<u8>, Error> {
        let (volume, relative) = self.target(path)?;
        volume.read_file(&relative)
    }
    /// Create or replace a file through the mount table.
    pub fn write_file(&mut self, path: &str, data: &[u8]) -> Result<u64, Error> {
        let (volume, relative) = self.target(path)?;
        volume.write_file(&relative, data)
    }
    /// Create a directory through the mount table.
    pub fn create_dir(&mut self, path: &str) -> Result<u64, Error> {
        let (volume, relative) = self.target(path)?;
        volume.create_dir(&relative)
    }
    /// Rename within one directory through the mount table.
    pub fn rename(&mut self, old_path: &str, new_path: &str) -> Result<(), Error> {
        let (index, old, new) = self.on_one_volume(old_path, new_path)?;
        self.mounts[index].volume.rename(&old, &new)
    }

    /// As `rename`, and also between folders of one volume.
    pub fn move_to(&mut self, old_path: &str, new_path: &str) -> Result<(), Error> {
        let (index, old, new) = self.on_one_volume(old_path, new_path)?;
        self.mounts[index].volume.move_to(&old, &new)
    }

    /// The volume `old_path` is on, and both paths as it knows them.
    fn on_one_volume(
        &self,
        old_path: &str,
        new_path: &str,
    ) -> Result<(usize, String, String), Error> {
        let mut best: Option<(usize, usize)> = None;
        for (i, m) in self.mounts.iter().enumerate() {
            let matches = if m.prefix == "/" {
                old_path.starts_with('/')
            } else {
                old_path == m.prefix
                    || old_path
                        .strip_prefix(&m.prefix)
                        .is_some_and(|r| r.starts_with('/'))
            };
            if matches && best.is_none_or(|(_, len)| m.prefix.len() > len) {
                best = Some((i, m.prefix.len()));
            }
        }
        let (index, _) = best.ok_or(Error::BadFormat)?;
        let prefix = self.mounts[index].prefix.clone();
        let rel = |path: &str| -> Result<String, Error> {
            if prefix == "/" {
                if path.starts_with('/') {
                    Ok(path.to_string())
                } else {
                    Err(Error::BadFormat)
                }
            } else if path == prefix {
                Ok("/".to_string())
            } else if let Some(rest) = path.strip_prefix(&prefix) {
                if rest.starts_with('/') {
                    Ok(rest.to_string())
                } else {
                    Err(Error::BadFormat)
                }
            } else {
                Err(Error::BadFormat)
            }
        };
        let old_rel = rel(old_path)?;
        let new_rel = rel(new_path)?;
        Ok((index, old_rel, new_rel))
    }
    /// Remove an entry through the mount table.
    pub fn remove(&mut self, path: &str) -> Result<(), Error> {
        let (volume, relative) = self.target(path)?;
        volume.remove(&relative)
    }
    /// List a directory through the mount table.
    pub fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, Error> {
        let (volume, relative) = self.target(path)?;
        volume.list(&relative)
    }
    /// Stat a path through the mount table.
    pub fn stat(&mut self, path: &str) -> Result<DirEntry, Error> {
        let (volume, relative) = self.target(path)?;
        volume.stat(&relative)
    }
    /// Partial read through the mount table.
    pub fn read_at(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let (volume, relative) = self.target(path)?;
        volume.read_at(&relative, offset, out)
    }
    /// Partial write through the mount table.
    pub fn write_at(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<(), Error> {
        let (volume, relative) = self.target(path)?;
        volume.write_at(&relative, offset, data)
    }
    /// Snapshot the volume mounted at `path`.
    pub fn snapshot(&mut self, path: &str) -> Result<(), Error> {
        let (volume, _) = self.target(path)?;
        volume.snapshot()
    }
    /// Roll back the volume mounted at `path`.
    pub fn rollback(&mut self, path: &str) -> Result<bool, Error> {
        let (volume, _) = self.target(path)?;
        volume.rollback()
    }
}

impl Default for Vfs<'_> {
    fn default() -> Self {
        Self::new()
    }
}
