// SPDX-License-Identifier: Apache-2.0
//! Read-only FAT12/16/32 image reader (M8).
use crate::{DirEntry, Error, KIND_DIR, KIND_FILE, Volume};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// A parsed FAT volume backed by a byte slice (usually a partition from GPT).
#[derive(Debug)]
pub struct Fat<'a> {
    data: &'a [u8],
    bytes_per_cluster: usize,
    fat_offset: usize,
    root_offset: usize,
    root_entries: usize,
    data_offset: usize,
    cluster_count: usize,
    fat_end: usize,
}

/// One directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FatEntry {
    /// 8.3 name, trimmed.
    pub name: String,
    /// True for directories.
    pub is_dir: bool,
    /// First cluster.
    pub cluster: u32,
    /// File size in bytes.
    pub size: u32,
}

impl<'a> Fat<'a> {
    /// Parse a FAT12/16/32 boot sector and superblock fields.
    pub fn new(data: &'a [u8]) -> Result<Self, Error> {
        if data.len() < 512 || data[510] != 0x55 || data[511] != 0xAA {
            return Err(Error::BadFormat);
        }
        let bps = u16::from_le_bytes([data[11], data[12]]) as usize;
        let spc = data[13] as usize;
        let reserved = u16::from_le_bytes([data[14], data[15]]) as usize;
        let fats = data[16] as usize;
        let root_entries = u16::from_le_bytes([data[17], data[18]]) as usize;
        let total = {
            let small = u16::from_le_bytes([data[19], data[20]]) as usize;
            if small != 0 {
                small
            } else {
                u32::from_le_bytes(data[32..36].try_into().unwrap()) as usize
            }
        };
        let fat_size = {
            let small = u16::from_le_bytes([data[22], data[23]]) as usize;
            if small != 0 {
                small
            } else {
                u32::from_le_bytes(data[36..40].try_into().unwrap()) as usize
            }
        };
        if !(512..=4096).contains(&bps)
            || !bps.is_power_of_two()
            || spc == 0
            || !spc.is_power_of_two()
            || fats == 0
            || reserved == 0
            || fat_size == 0
        {
            return Err(Error::BadFormat);
        }
        let bytes_per_cluster = bps.checked_mul(spc).ok_or(Error::BadFormat)?;
        let fat_offset = reserved.checked_mul(bps).ok_or(Error::BadFormat)?;
        let fat_bytes = fat_size.checked_mul(bps).ok_or(Error::BadFormat)?;
        let fat_end = fat_offset.checked_add(fat_bytes).ok_or(Error::BadFormat)?;
        let root_offset = fats
            .checked_mul(fat_bytes)
            .and_then(|v| fat_offset.checked_add(v))
            .ok_or(Error::BadFormat)?;
        let root_bytes = root_entries.checked_mul(32).ok_or(Error::BadFormat)?;
        let data_offset = root_offset
            .checked_add(root_bytes)
            .ok_or(Error::BadFormat)?;
        if data_offset % bps != 0 {
            return Err(Error::BadFormat);
        }
        let data_sectors = total
            .checked_sub(data_offset / bps)
            .ok_or(Error::BadFormat)?;
        let cluster_count = data_sectors / spc;
        if cluster_count == 0
            || data_offset > data.len()
            || fat_end > data.len()
            || total
                .checked_mul(bps)
                .is_none_or(|bytes| bytes > data.len())
        {
            return Err(Error::BadFormat);
        }
        // The first FAT must cover cluster numbers 0 ..= cluster_count + 1.
        let entries = cluster_count + 2;
        let needed = if cluster_count < 4085 {
            entries
                .checked_mul(3)
                .and_then(|v| v.checked_add(1))
                .map(|v| v / 2)
        } else if cluster_count < 65_525 {
            entries.checked_mul(2)
        } else {
            entries.checked_mul(4)
        }
        .ok_or(Error::BadFormat)?;
        if needed > fat_bytes {
            return Err(Error::BadFormat);
        }
        Ok(Self {
            data,
            bytes_per_cluster,
            fat_offset,
            root_offset,
            root_entries,
            data_offset,
            cluster_count,
            fat_end,
        })
    }

    fn fat_bits(&self) -> u32 {
        if self.cluster_count < 4085 {
            12
        } else if self.cluster_count < 65_525 {
            16
        } else {
            32
        }
    }

    fn next_cluster(&self, cluster: u32) -> Result<u32, Error> {
        let ci = cluster as usize;
        if ci < 2 || ci >= self.cluster_count + 2 {
            return Err(Error::Corrupt);
        }
        let value = match self.fat_bits() {
            12 => {
                let off = self.fat_offset + ci + ci / 2;
                if off.checked_add(2).is_none_or(|end| end > self.fat_end) {
                    return Err(Error::Corrupt);
                }
                let raw = u16::from_le_bytes([self.data[off], self.data[off + 1]]) as u32;
                if ci & 1 == 0 { raw & 0x0FFF } else { raw >> 4 }
            }
            16 => {
                let off = self.fat_offset + ci * 2;
                if off.checked_add(2).is_none_or(|end| end > self.fat_end) {
                    return Err(Error::Corrupt);
                }
                u16::from_le_bytes([self.data[off], self.data[off + 1]]) as u32
            }
            _ => {
                let off = self.fat_offset + ci * 4;
                if off.checked_add(4).is_none_or(|end| end > self.fat_end) {
                    return Err(Error::Corrupt);
                }
                u32::from_le_bytes(self.data[off..off + 4].try_into().unwrap()) & 0x0FFF_FFFF
            }
        };
        let end = match self.fat_bits() {
            12 => 0x0FF8,
            16 => 0xFFF8,
            _ => 0x0FFF_FFF8,
        };
        if value >= end {
            Ok(0)
        } else if value < 2 {
            Err(Error::Corrupt)
        } else {
            Ok(value)
        }
    }

    /// Read the raw directory table of the root directory.
    pub fn root_entries(&self) -> Result<Vec<FatEntry>, Error> {
        if self.fat_bits() == 32 {
            let root_cluster =
                u32::from_le_bytes(self.data[44..48].try_into().unwrap()) & 0x0FFF_FFFF;
            self.read_directory(root_cluster)
        } else {
            let end = (self.root_offset + self.root_entries * 32).min(self.data.len());
            Ok(self.parse_dir(&self.data[self.root_offset..end])?)
        }
    }

    /// Read a directory by first cluster.
    pub fn read_directory(&self, cluster: u32) -> Result<Vec<FatEntry>, Error> {
        let mut bytes = Vec::new();
        let mut current = cluster;
        let mut guard = 0;
        while current != 0 {
            guard += 1;
            if guard > self.cluster_count + 2 {
                return Err(Error::Corrupt);
            }
            let start = self.cluster_offset(current)?;
            bytes.extend_from_slice(&self.data[start..start + self.bytes_per_cluster]);
            current = self.next_cluster(current)?;
        }
        self.parse_dir(&bytes)
    }

    fn parse_dir(&self, bytes: &[u8]) -> Result<Vec<FatEntry>, Error> {
        let mut out = Vec::new();
        for raw in bytes.as_chunks::<32>().0 {
            if raw[0] == 0 {
                break;
            }
            if raw[0] == 0xE5 || raw[11] == 0x0F {
                continue;
            }
            let attr = raw[11];
            if attr & 0x08 != 0 {
                // Volume label.
                continue;
            }
            let mut base = String::new();
            for &b in &raw[0..8] {
                if b == b' ' {
                    break;
                }
                base.push((b as char).to_ascii_uppercase());
            }
            let mut ext = String::new();
            for &b in &raw[8..11] {
                if b == b' ' {
                    break;
                }
                ext.push((b as char).to_ascii_uppercase());
            }
            let name = if ext.is_empty() {
                base
            } else {
                let mut n = base;
                n.push('.');
                n.push_str(&ext);
                n
            };
            let hi = u16::from_le_bytes([raw[20], raw[21]]) as u32;
            let lo = u16::from_le_bytes([raw[26], raw[27]]) as u32;
            out.push(FatEntry {
                name,
                is_dir: attr & 0x10 != 0,
                cluster: (hi << 16) | lo,
                size: u32::from_le_bytes(raw[28..32].try_into().unwrap()),
            });
        }
        Ok(out)
    }

    fn cluster_offset(&self, cluster: u32) -> Result<usize, Error> {
        let ci = cluster as usize;
        if ci < 2 || ci >= self.cluster_count + 2 {
            return Err(Error::Corrupt);
        }
        let off = self.data_offset + (ci - 2) * self.bytes_per_cluster;
        if off + self.bytes_per_cluster > self.data.len() {
            return Err(Error::Corrupt);
        }
        Ok(off)
    }

    /// Read a file's content from its directory entry. A truncated or
    /// invalid cluster chain is an error, never a short file.
    pub fn read_file(&self, entry: &FatEntry) -> Result<Vec<u8>, Error> {
        if entry.is_dir {
            return Err(Error::BadFormat);
        }
        let size = entry.size as usize;
        if size == 0 {
            return Ok(Vec::new());
        }
        if entry.cluster < 2 {
            return Err(Error::Corrupt);
        }
        let mut out = Vec::with_capacity(size);
        let mut current = entry.cluster;
        let mut guard = 0;
        while out.len() < size {
            guard += 1;
            if guard > self.cluster_count + 2 || current == 0 {
                return Err(Error::Corrupt);
            }
            let start = self.cluster_offset(current)?;
            let take = (size - out.len()).min(self.bytes_per_cluster);
            out.extend_from_slice(&self.data[start..start + take]);
            if out.len() < size {
                current = self.next_cluster(current)?;
            }
        }
        Ok(out)
    }

    /// Read up to `out.len()` bytes at `offset` by walking only the needed
    /// clusters of the chain.
    pub fn read_at(&self, entry: &FatEntry, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        if entry.is_dir {
            return Err(Error::BadFormat);
        }
        let size = entry.size as usize;
        let start = usize::try_from(offset).map_err(|_| Error::Corrupt)?;
        if out.is_empty() || start >= size {
            return Ok(0);
        }
        let n = out.len().min(size - start);
        if entry.cluster < 2 {
            return Err(Error::Corrupt);
        }
        let mut current = entry.cluster;
        let mut cluster_no = 0usize;
        let mut written = 0usize;
        loop {
            if current == 0 || cluster_no > self.cluster_count + 2 {
                return Err(Error::Corrupt);
            }
            let cstart = cluster_no
                .checked_mul(self.bytes_per_cluster)
                .ok_or(Error::Corrupt)?;
            let cend = cstart
                .checked_add(self.bytes_per_cluster)
                .ok_or(Error::Corrupt)?;
            if cend > start && cstart < start + n {
                let off = self.cluster_offset(current)?;
                let from = start.max(cstart) - cstart;
                let to = (start + n).min(cend) - cstart;
                let dst = start.max(cstart) - start;
                out[dst..dst + (to - from)].copy_from_slice(&self.data[off + from..off + to]);
                written += to - from;
            }
            if cend >= start + n {
                break;
            }
            current = self.next_cluster(current)?;
            cluster_no += 1;
        }
        if written != n {
            return Err(Error::Corrupt);
        }
        Ok(n)
    }
}

/// Owned FAT volume adapter so a FAT image can be mounted behind `Vfs`
/// (read-only).
#[derive(Debug)]
pub struct FatVolume {
    data: Vec<u8>,
}

impl FatVolume {
    /// Wrap a FAT12/16/32 image.
    pub fn new(data: Vec<u8>) -> Result<Self, Error> {
        Fat::new(&data)?;
        Ok(Self { data })
    }

    fn fat(&self) -> Result<Fat<'_>, Error> {
        Fat::new(&self.data)
    }

    fn resolve(&self, path: &str) -> Result<FatEntry, Error> {
        let fat = self.fat()?;
        let trimmed = path.strip_prefix('/').unwrap_or(path);
        if trimmed.is_empty() {
            return Err(Error::BadFormat);
        }
        let mut current: Option<FatEntry> = None;
        for part in trimmed.split('/') {
            if part.is_empty() {
                return Err(Error::BadFormat);
            }
            let entries = match &current {
                None => fat.root_entries()?,
                Some(entry) if entry.is_dir => fat.read_directory(entry.cluster)?,
                Some(_) => return Err(Error::BadFormat),
            };
            let find = |list: &[FatEntry], name: &str| {
                list.iter()
                    .find(|e| e.name.eq_ignore_ascii_case(name))
                    .cloned()
            };
            let next = find(&entries, part).ok_or(Error::BadFormat)?;
            current = Some(next);
        }
        current.ok_or(Error::BadFormat)
    }
}

impl Volume for FatVolume {
    fn read_file(&mut self, path: &str) -> Result<Vec<u8>, Error> {
        let entry = self.resolve(path)?;
        self.fat()?.read_file(&entry)
    }
    fn write_file(&mut self, _: &str, _: &[u8]) -> Result<u64, Error> {
        Err(Error::BadFormat)
    }
    fn create_dir(&mut self, _: &str) -> Result<u64, Error> {
        Err(Error::BadFormat)
    }
    fn remove(&mut self, _: &str) -> Result<(), Error> {
        Err(Error::BadFormat)
    }
    fn rename(&mut self, _: &str, _: &str) -> Result<(), Error> {
        Err(Error::BadFormat)
    }
    fn list(&mut self, path: &str) -> Result<Vec<DirEntry>, Error> {
        let fat = self.fat()?;
        let trimmed = path.strip_prefix('/').unwrap_or(path);
        let entries = if trimmed.is_empty() {
            fat.root_entries()?
        } else {
            let entry = self.resolve(path)?;
            if !entry.is_dir {
                return Err(Error::BadFormat);
            }
            fat.read_directory(entry.cluster)?
        };
        Ok(entries
            .into_iter()
            .map(|e| DirEntry {
                name: e.name,
                inode: u64::from(e.cluster),
                kind: if e.is_dir { KIND_DIR } else { KIND_FILE },
                size: u64::from(e.size),
            })
            .collect())
    }
    fn stat(&mut self, path: &str) -> Result<DirEntry, Error> {
        let trimmed = path.strip_prefix('/').unwrap_or(path);
        if trimmed.is_empty() {
            return Ok(DirEntry {
                name: "/".to_string(),
                inode: 0,
                kind: KIND_DIR,
                size: 0,
            });
        }
        let entry = self.resolve(path)?;
        let name = path.rsplit('/').next().unwrap_or(path).to_string();
        Ok(DirEntry {
            name,
            inode: u64::from(entry.cluster),
            kind: if entry.is_dir { KIND_DIR } else { KIND_FILE },
            size: u64::from(entry.size),
        })
    }
    fn read_at(&mut self, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, Error> {
        let entry = self.resolve(path)?;
        self.fat()?.read_at(&entry, offset, out)
    }
    fn write_at(&mut self, _: &str, _: u64, _: &[u8]) -> Result<(), Error> {
        Err(Error::BadFormat)
    }
    fn snapshot(&mut self) -> Result<(), Error> {
        Err(Error::BadFormat)
    }
    fn rollback(&mut self) -> Result<bool, Error> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn fat16_image() -> Vec<u8> {
        // 512-byte sectors, 1 sector per cluster, 2 FATs, 1 reserved sector,
        // 1 sector per FAT, 16 root entries, total 8 clusters.
        let mut img = vec![0u8; 512 * 16];
        img[11..13].copy_from_slice(&512u16.to_le_bytes());
        img[13] = 1;
        img[14..16].copy_from_slice(&1u16.to_le_bytes());
        img[16] = 2;
        img[17..19].copy_from_slice(&16u16.to_le_bytes());
        img[19..21].copy_from_slice(&16u16.to_le_bytes());
        img[22..24].copy_from_slice(&1u16.to_le_bytes());
        img[510] = 0x55;
        img[511] = 0xAA;
        let fat = 512usize;
        let root = 512 * 3;
        let data = 512 * 4;
        // Cluster 2 ends the file.
        img[fat + 2 * 2..fat + 2 * 2 + 2].copy_from_slice(&0xFFFFu16.to_le_bytes());
        // Root entry HELLO.TXT -> cluster 2, 5 bytes.
        let e = root;
        img[e..e + 8].copy_from_slice(b"HELLO   ");
        img[e + 8..e + 11].copy_from_slice(b"TXT");
        img[e + 26..e + 28].copy_from_slice(&2u16.to_le_bytes());
        img[e + 28..e + 32].copy_from_slice(&5u32.to_le_bytes());
        // Data cluster 2.
        img[data..data + 5].copy_from_slice(b"hei!\n");
        img
    }

    #[test]
    fn reads_fat16_root_and_file() {
        let img = fat16_image();
        let fat = Fat::new(&img).unwrap();
        let entries = fat.root_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "HELLO.TXT");
        assert_eq!(entries[0].size, 5);
        assert_eq!(fat.read_file(&entries[0]).unwrap(), b"hei!\n");
    }

    #[test]
    fn rejects_bad_boot_sector() {
        let mut img = fat16_image();
        img[510] = 0;
        assert!(Fat::new(&img).is_err());
    }
    #[test]
    fn reads_fat12_and_directory_entries() {
        let mut img = vec![0u8; 512 * 64];
        img[11..13].copy_from_slice(&512u16.to_le_bytes());
        img[13] = 1;
        img[14..16].copy_from_slice(&1u16.to_le_bytes());
        img[16] = 1;
        img[17..19].copy_from_slice(&16u16.to_le_bytes());
        img[19..21].copy_from_slice(&64u16.to_le_bytes());
        img[22..24].copy_from_slice(&1u16.to_le_bytes());
        img[510] = 0x55;
        img[511] = 0xAA;
        let fat = 512usize;
        let root = 1024usize;
        let data = 1536usize;
        // FAT12: cluster 2, 3 and 4 all point to end-of-chain.
        img[fat + 3] = 0xFF;
        img[fat + 4] = 0xFF;
        img[fat + 5] = 0xFF;
        img[fat + 6] = 0xFF;
        img[fat + 7] = 0x0F;
        // Root: file HELLO.TXT -> cluster 2 (4 bytes), dir SUB -> cluster 3.
        let e = root;
        img[e..e + 8].copy_from_slice(b"HELLO   ");
        img[e + 8..e + 11].copy_from_slice(b"TXT");
        img[e + 26..e + 28].copy_from_slice(&2u16.to_le_bytes());
        img[e + 28..e + 32].copy_from_slice(&4u32.to_le_bytes());
        let d = root + 32;
        img[d..d + 8].copy_from_slice(b"SUB     ");
        img[d + 11] = 0x10;
        img[d + 26..d + 28].copy_from_slice(&3u16.to_le_bytes());
        // Directory cluster 3: NEST.TXT -> cluster 4.
        let n = data + 512;
        img[n..n + 8].copy_from_slice(b"NEST    ");
        img[n + 8..n + 11].copy_from_slice(b"TXT");
        img[n + 26..n + 28].copy_from_slice(&4u16.to_le_bytes());
        img[n + 28..n + 32].copy_from_slice(&3u32.to_le_bytes());
        img[data..data + 4].copy_from_slice(b"hei!");
        img[data + 2 * 512..data + 2 * 512 + 3].copy_from_slice(b"dyb");
        let fat = Fat::new(&img).unwrap();
        assert_eq!(fat.fat_bits(), 12);
        let entries = fat.root_entries().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(fat.read_file(&entries[0]).unwrap(), b"hei!");
        assert!(entries[1].is_dir);
        let sub = fat.read_directory(entries[1].cluster).unwrap();
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].name, "NEST.TXT");
        assert_eq!(fat.read_file(&sub[0]).unwrap(), b"dyb");
    }

    #[test]
    fn reads_fat32_root_and_file() {
        let total_sectors = 66_500u32;
        let mut img = vec![0u8; total_sectors as usize * 512];
        img[11..13].copy_from_slice(&512u16.to_le_bytes());
        img[13] = 1;
        img[14..16].copy_from_slice(&1u16.to_le_bytes());
        img[16] = 1;
        img[17..19].copy_from_slice(&0u16.to_le_bytes());
        img[22..24].copy_from_slice(&0u16.to_le_bytes());
        img[32..36].copy_from_slice(&total_sectors.to_le_bytes());
        img[36..40].copy_from_slice(&520u32.to_le_bytes());
        img[44..48].copy_from_slice(&2u32.to_le_bytes());
        img[510] = 0x55;
        img[511] = 0xAA;
        let fat = 512usize;
        let data = 512 + 520 * 512;
        // FAT32: root cluster 2 -> end, file cluster 10 -> end.
        img[fat + 2 * 4..fat + 2 * 4 + 4].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
        img[fat + 10 * 4..fat + 10 * 4 + 4].copy_from_slice(&0x0FFF_FFFFu32.to_le_bytes());
        let e = data;
        img[e..e + 8].copy_from_slice(b"LANG    ");
        img[e + 8..e + 11].copy_from_slice(b"TXT");
        img[e + 26..e + 28].copy_from_slice(&10u16.to_le_bytes());
        img[e + 28..e + 32].copy_from_slice(&3u32.to_le_bytes());
        let fd = data + 8 * 512;
        img[fd..fd + 3].copy_from_slice(b"abc");
        let fat = Fat::new(&img).unwrap();
        assert_eq!(fat.fat_bits(), 32);
        let entries = fat.root_entries().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "LANG.TXT");
        assert_eq!(fat.read_file(&entries[0]).unwrap(), b"abc");
    }
    #[test]
    fn fat_volume_mounts_behind_vfs_read_only() {
        use crate::Vfs;
        let img = fat16_image();
        let mut vfs = Vfs::new();
        vfs.mount("/fat", alloc::boxed::Box::new(FatVolume::new(img).unwrap()))
            .unwrap();
        assert_eq!(vfs.read_file("/fat/HELLO.TXT").unwrap(), b"hei!\n");
        let list = vfs.list("/fat").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "HELLO.TXT");
        assert!(
            vfs.mount(
                "/fat",
                alloc::boxed::Box::new(FatVolume::new(fat16_image()).unwrap())
            )
            .is_err()
        );
        let mut vfs = Vfs::new();
        vfs.mount(
            "/fat",
            alloc::boxed::Box::new(FatVolume::new(fat16_image()).unwrap()),
        )
        .unwrap();
        // Read-only file system refuses writes and supports partial reads.
        assert!(vfs.write_file("/fat/ny.txt", b"x").is_err());
        let mut buf = [0u8; 3];
        assert_eq!(vfs.read_at("/fat/HELLO.TXT", 1, &mut buf).unwrap(), 3);
        assert_eq!(&buf, b"ei!");
    }
    #[test]
    fn rejects_bad_fat_region_and_truncated_chains() {
        // FAT table too small for the cluster count (341 clusters need 515
        // bytes of FAT12 entries, but fat_size is one 512-byte sector).
        let mut img = fat16_image();
        img.resize(512 * 345, 0);
        img[19..21].copy_from_slice(&345u16.to_le_bytes());
        assert!(matches!(Fat::new(&img), Err(Error::BadFormat)));
        // Image shorter than total sectors.
        let mut img = fat16_image();
        img.truncate(512 * 8);
        assert!(matches!(Fat::new(&img), Err(Error::BadFormat)));

        // Truncated chain: file says 1024 bytes but cluster 2 ends the chain.
        let mut img = fat16_image();
        img[512 * 3 + 28..512 * 3 + 32].copy_from_slice(&1024u32.to_le_bytes());
        let fat = Fat::new(&img).unwrap();
        let entry = fat.root_entries().unwrap().remove(0);
        assert_eq!(fat.read_file(&entry), Err(Error::Corrupt));

        // Nonzero size with cluster 0 is corrupt, not an empty file.
        let mut img = fat16_image();
        img[512 * 3 + 26..512 * 3 + 28].copy_from_slice(&0u16.to_le_bytes());
        let fat = Fat::new(&img).unwrap();
        let entry = fat.root_entries().unwrap().remove(0);
        assert_eq!(fat.read_file(&entry), Err(Error::Corrupt));

        // Empty file with cluster 0 is valid.
        let mut img = fat16_image();
        img[512 * 3 + 26..512 * 3 + 28].copy_from_slice(&0u16.to_le_bytes());
        img[512 * 3 + 28..512 * 3 + 32].copy_from_slice(&0u32.to_le_bytes());
        let fat = Fat::new(&img).unwrap();
        let entry = fat.root_entries().unwrap().remove(0);
        assert_eq!(fat.read_file(&entry).unwrap(), b"");
    }

    #[test]
    fn read_at_walks_partial_clusters_and_vfs_root_stats() {
        use crate::Vfs;
        let mut img = fat16_image();
        // Extend HELLO.TXT to 700 bytes over FAT12 clusters 2 -> 3.
        img[512 + 3] = 3;
        img[512 + 4] = 0xF0;
        img[512 + 5] = 0xFF;
        img[512 * 3 + 28..512 * 3 + 32].copy_from_slice(&700u32.to_le_bytes());
        let data = 512 * 4;
        img[data..data + 700].fill(b'x');
        img[data..data + 5].copy_from_slice(b"hei!\n");
        img[data + 512..data + 700].fill(b'y');
        let fat = Fat::new(&img).unwrap();
        let entry = fat.root_entries().unwrap().remove(0);
        assert_eq!(fat.read_file(&entry).unwrap().len(), 700);
        let mut out = [0u8; 10];
        assert_eq!(fat.read_at(&entry, 505, &mut out).unwrap(), 10);
        assert_eq!(&out[..7], b"xxxxxxx");
        assert_eq!(&out[7..], b"yyy");
        assert_eq!(fat.read_at(&entry, 700, &mut out).unwrap(), 0);

        let mut vfs = Vfs::new();
        vfs.mount("/fat", alloc::boxed::Box::new(FatVolume::new(img).unwrap()))
            .unwrap();
        let root = vfs.stat("/fat").unwrap();
        assert_eq!(root.kind, KIND_DIR);
        let file = vfs.stat("/fat/HELLO.TXT").unwrap();
        assert_eq!(file.kind, KIND_FILE);
        assert_eq!(file.size, 700);
        let mut out = [0u8; 4];
        assert_eq!(vfs.read_at("/fat/HELLO.TXT", 510, &mut out).unwrap(), 4);
        assert_eq!(&out, b"xxyy");
        assert!(vfs.rename("/fat/HELLO.TXT", "/fat/X.TXT").is_err());
        assert!(vfs.remove("/fat/HELLO.TXT").is_err());
    }

    #[test]
    fn mutating_a_valid_fat16_image_never_panics() {
        let base = fat16_image();
        for i in 0..base.len() {
            let mut img = base.clone();
            img[i] ^= 0x5A;
            if let Ok(fat) = Fat::new(&img) {
                if let Ok(entries) = fat.root_entries() {
                    for entry in entries {
                        if entry.is_dir {
                            let _ = fat.read_directory(entry.cluster);
                        } else {
                            let _ = fat.read_file(&entry);
                        }
                        let mut buf = [0u8; 8];
                        let _ = fat.read_at(&entry, 2, &mut buf);
                    }
                }
            }
        }
    }
}
