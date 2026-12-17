// SPDX-License-Identifier: Apache-2.0
//! Compact ZelqaFS self-test used by both host tests and the QEMU driver (M8).
use crate::{BLOCK_SIZE, BlockDevice, Error, Fat, FileSystem, read_gpt};
use alloc::vec;
use alloc::vec::Vec;

struct MemDisk {
    data: Vec<u8>,
    pending: Vec<(u64, [u8; BLOCK_SIZE])>,
    writes: u64,
    flushes: u64,
    fail_at: Option<u64>,
    fail_flush_at: Option<u64>,
    order_violations: usize,
}

impl MemDisk {
    fn new(blocks: usize) -> Self {
        Self {
            data: vec![0u8; blocks * BLOCK_SIZE],
            pending: Vec::new(),
            writes: 0,
            flushes: 0,
            fail_at: None,
            fail_flush_at: None,
            order_violations: 0,
        }
    }
}

impl BlockDevice for MemDisk {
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
            self.order_violations += 1;
        }
        if self.fail_at == Some(self.writes) {
            self.fail_at = None;
            if block < 2 {
                // Torn superblock: only the first half reaches the disk.
                let half = BLOCK_SIZE / 2;
                self.data[start..start + half].copy_from_slice(&data[..half]);
            }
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

fn crash_checks() -> Result<(), Error> {
    let mut failures = 0u64;
    for round in 0..50u64 {
        let mut disk = MemDisk::new(128);
        {
            let mut fs = FileSystem::format(&mut disk)?;
            fs.write_file("/base", b"base")?;
            fs.write_file("/annet", b"stabil")?;
            fs.write_file("/keep", b"flytt")?;
            fs.snapshot()?;
        }
        disk.writes = 0;
        disk.flushes = 0;
        if round % 7 == 0 {
            disk.fail_flush_at = Some(1 + round % 3);
        } else {
            disk.fail_at = Some(1 + round % 12);
        }
        let op = round % 5;
        let failed = {
            let mut fs = FileSystem::mount(&mut disk)?;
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
        let order_violations = disk.order_violations;
        let mut fs = FileSystem::mount(&mut disk)?;
        if fs.read_file("/base")? != b"base"
            || fs.read_file("/annet")? != b"stabil"
            || order_violations != 0
        {
            return Err(Error::Corrupt);
        }
        match fs.read_file("/extra") {
            Ok(v) if v == b"ny verdi" && op == 0 => {}
            Err(_) if fs.list("/")?.iter().all(|e| e.name != "extra") => {}
            _ => return Err(Error::Corrupt),
        }
        let keep = fs.read_file("/keep");
        let keep2 = fs.read_file("/keep2");
        match op {
            3 => {
                if let Ok(v) = keep {
                    if v != b"flytt" || keep2.is_ok() {
                        return Err(Error::Corrupt);
                    }
                } else if keep2.is_ok() {
                    return Err(Error::Corrupt);
                }
            }
            4 => {
                // Rename is atomic: exactly one of the two names exists.
                if keep.is_ok() == keep2.is_ok() {
                    return Err(Error::Corrupt);
                }
                if let Ok(v) = keep {
                    if v != b"flytt" {
                        return Err(Error::Corrupt);
                    }
                }
                if let Ok(v) = keep2 {
                    if v != b"flytt" {
                        return Err(Error::Corrupt);
                    }
                }
            }
            _ => {
                if keep? != b"flytt" || keep2.is_ok() {
                    return Err(Error::Corrupt);
                }
            }
        }
        // Rolling back to the pre-crash snapshot always restores the base tree.
        if !fs.rollback()?
            || fs.read_file("/base")? != b"base"
            || fs.read_file("/keep")? != b"flytt"
            || fs.read_file("/keep2").is_ok()
            || fs.read_file("/extra").is_ok()
        {
            return Err(Error::Corrupt);
        }
        fs.write_file("/recovered", b"ok")?;
        if fs.read_file("/recovered")? != b"ok" || fs.read_file("/base")? != b"base" {
            return Err(Error::Corrupt);
        }
    }
    if failures == 0 {
        return Err(Error::Corrupt);
    }
    Ok(())
}

fn gpt_check() -> Result<(), Error> {
    let mut disk = MemDisk::new(4);
    disk.data[446 + 4] = 0xEE;
    disk.data[510] = 0x55;
    disk.data[511] = 0xAA;
    let entries_lba = 2u64;
    let mut entry = [0u8; 128];
    entry[0..16].fill(0x11);
    entry[16..32].fill(0x22);
    entry[32..40].copy_from_slice(&2048u64.to_le_bytes());
    entry[40..48].copy_from_slice(&4095u64.to_le_bytes());
    let eoff = entries_lba as usize * 512;
    disk.data[eoff..eoff + 128].copy_from_slice(&entry);
    let entries_crc = crate::crc32(&entry);
    let h = 512usize;
    disk.data[h..h + 8].copy_from_slice(b"EFI PART");
    disk.data[h + 8..h + 12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    disk.data[h + 12..h + 16].copy_from_slice(&92u32.to_le_bytes());
    disk.data[h + 24..h + 32].copy_from_slice(&1u64.to_le_bytes());
    disk.data[h + 72..h + 80].copy_from_slice(&entries_lba.to_le_bytes());
    disk.data[h + 80..h + 84].copy_from_slice(&1u32.to_le_bytes());
    disk.data[h + 84..h + 88].copy_from_slice(&128u32.to_le_bytes());
    disk.data[h + 88..h + 92].copy_from_slice(&entries_crc.to_le_bytes());
    let hcrc = crate::crc32(&disk.data[h..h + 92]);
    disk.data[h + 16..h + 20].copy_from_slice(&hcrc.to_le_bytes());
    let parts = read_gpt(&mut disk, 512)?;
    if parts.len() != 1 || parts[0].first_lba != 2048 {
        return Err(Error::Corrupt);
    }
    Ok(())
}

fn fat_check() -> Result<(), Error> {
    let mut disk = MemDisk::new(4);
    let img = &mut disk.data[..512 * 16];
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
    img[fat + 4..fat + 6].copy_from_slice(&0xFFFFu16.to_le_bytes());
    img[root..root + 8].copy_from_slice(b"HELLO   ");
    img[root + 8..root + 11].copy_from_slice(b"TXT");
    img[root + 26..root + 28].copy_from_slice(&2u16.to_le_bytes());
    img[root + 28..root + 32].copy_from_slice(&5u32.to_le_bytes());
    img[data..data + 5].copy_from_slice(b"hei!\n");
    let fat = Fat::new(&disk.data[..512 * 16])?;
    let entries = fat.root_entries()?;
    if entries.len() != 1
        || entries[0].name != "HELLO.TXT"
        || fat.read_file(&entries[0])? != b"hei!\n"
    {
        return Err(Error::Corrupt);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn gpt_fixture_for_fuzz() -> Vec<u8> {
    let mut disk = MemDisk::new(4);
    disk.data[446 + 4] = 0xEE;
    disk.data[510] = 0x55;
    disk.data[511] = 0xAA;
    let entries_lba = 2u64;
    let mut entry = [0u8; 128];
    entry[0..16].fill(0x11);
    entry[16..32].fill(0x22);
    entry[32..40].copy_from_slice(&2048u64.to_le_bytes());
    entry[40..48].copy_from_slice(&4095u64.to_le_bytes());
    let eoff = entries_lba as usize * 512;
    disk.data[eoff..eoff + 128].copy_from_slice(&entry);
    let entries_crc = crate::crc32(&entry);
    let h = 512usize;
    disk.data[h..h + 8].copy_from_slice(b"EFI PART");
    disk.data[h + 8..h + 12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    disk.data[h + 12..h + 16].copy_from_slice(&92u32.to_le_bytes());
    disk.data[h + 24..h + 32].copy_from_slice(&1u64.to_le_bytes());
    disk.data[h + 72..h + 80].copy_from_slice(&entries_lba.to_le_bytes());
    disk.data[h + 80..h + 84].copy_from_slice(&1u32.to_le_bytes());
    disk.data[h + 84..h + 88].copy_from_slice(&128u32.to_le_bytes());
    disk.data[h + 88..h + 92].copy_from_slice(&entries_crc.to_le_bytes());
    let hcrc = crate::crc32(&disk.data[h..h + 92]);
    disk.data[h + 16..h + 20].copy_from_slice(&hcrc.to_le_bytes());
    disk.data
}

/// Runs 50 simulated power cuts, a GPT parse and a FAT16 read in memory.
/// Host unit tests cover the larger 10 000-file load and FAT12/FAT32 variants.
pub fn selftest_quick() -> Result<(), Error> {
    crash_checks()?;
    gpt_check()?;
    fat_check()
}
