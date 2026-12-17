// SPDX-License-Identifier: Apache-2.0
//! GUID partition table reader with CRC32 validation (M8).
use crate::{BLOCK_SIZE, BlockDevice, Error, crc32};
use alloc::string::String;
use alloc::vec::Vec;

/// One GPT partition entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    /// Partition type GUID bytes as stored on disk.
    pub type_guid: [u8; 16],
    /// Unique partition GUID bytes.
    pub unique_guid: [u8; 16],
    /// First included LBA (512-byte sectors).
    pub first_lba: u64,
    /// Last included LBA.
    pub last_lba: u64,
    /// UTF-8 name decoded from the UTF-16LE field.
    pub name: String,
}

fn le_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn le_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

fn read_at<D: BlockDevice>(dev: &mut D, offset: u64, out: &mut [u8]) -> Result<(), Error> {
    let mut block = [0u8; BLOCK_SIZE];
    let mut done = 0;
    while done < out.len() {
        let pos = offset + done as u64;
        let block_id = pos / BLOCK_SIZE as u64;
        let in_block = (pos % BLOCK_SIZE as u64) as usize;
        dev.read_block(block_id, &mut block)?;
        let n = (out.len() - done).min(BLOCK_SIZE - in_block);
        out[done..done + n].copy_from_slice(&block[in_block..in_block + n]);
        done += n;
    }
    Ok(())
}

fn decode_utf16_name(raw: &[u8]) -> String {
    let mut out = String::new();
    for pair in raw.as_chunks::<2>().0 {
        let code = u16::from_le_bytes([pair[0], pair[1]]);
        if code == 0 {
            break;
        }
        if let Some(ch) = char::from_u32(u32::from(code)) {
            out.push(ch);
        }
    }
    out
}

/// Parse and validate the primary GPT.
///
/// `sector_size` is normally 512. The header CRC and the partition-entry
/// array CRC are both checked; the protective MBR must carry the 0xEE entry.
pub fn read_gpt<D: BlockDevice>(dev: &mut D, sector_size: u32) -> Result<Vec<Partition>, Error> {
    if sector_size != 512 {
        return Err(Error::BadFormat);
    }
    let mut mbr = [0u8; 512];
    read_at(dev, 0, &mut mbr)?;
    if mbr[510] != 0x55 || mbr[511] != 0xAA || mbr[446 + 4] != 0xEE {
        return Err(Error::BadFormat);
    }
    let mut header = [0u8; 512];
    read_at(dev, 512, &mut header)?;
    if &header[0..8] != b"EFI PART" {
        return Err(Error::BadFormat);
    }
    let header_size = le_u32(&header, 12) as usize;
    if !(92..=512).contains(&header_size) {
        return Err(Error::BadFormat);
    }
    let want = le_u32(&header, 16);
    let mut zeroed = header;
    zeroed[16..20].fill(0);
    if crc32(&zeroed[..header_size]) != want {
        return Err(Error::Corrupt);
    }
    let current_lba = le_u64(&header, 24);
    if current_lba != 1 {
        return Err(Error::BadFormat);
    }
    let entries_lba = le_u64(&header, 72);
    let entry_count = le_u32(&header, 80) as usize;
    let entry_size = le_u32(&header, 84) as usize;
    let entries_crc = le_u32(&header, 88);
    if entry_count == 0 || entry_count > 4096 || entry_size < 128 || !entry_size.is_multiple_of(8) {
        return Err(Error::BadFormat);
    }
    let total = entry_count
        .checked_mul(entry_size)
        .ok_or(Error::BadFormat)?;
    if total > 4 * 1024 * 1024 {
        return Err(Error::BadFormat);
    }
    let entries_offset = entries_lba
        .checked_mul(u64::from(sector_size))
        .ok_or(Error::BadFormat)?;
    let mut entries = alloc::vec![0u8; total];
    read_at(dev, entries_offset, &mut entries)?;
    if crc32(&entries) != entries_crc {
        return Err(Error::Corrupt);
    }
    let mut out = Vec::new();
    for index in 0..entry_count {
        let entry = &entries[index * entry_size..(index + 1) * entry_size];
        let mut type_guid = [0u8; 16];
        type_guid.copy_from_slice(&entry[0..16]);
        if type_guid.iter().all(|&b| b == 0) {
            continue;
        }
        let mut unique_guid = [0u8; 16];
        unique_guid.copy_from_slice(&entry[16..32]);
        let first_lba = le_u64(entry, 32);
        let last_lba = le_u64(entry, 40);
        if first_lba > last_lba {
            return Err(Error::Corrupt);
        }
        out.push(Partition {
            type_guid,
            unique_guid,
            first_lba,
            last_lba,
            name: decode_utf16_name(&entry[56..entry.len().min(128)]),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    struct Mem {
        data: Vec<u8>,
    }
    impl BlockDevice for Mem {
        fn read_block(&mut self, block: u64, out: &mut [u8; BLOCK_SIZE]) -> Result<(), Error> {
            let start = block as usize * BLOCK_SIZE;
            if start + BLOCK_SIZE > self.data.len() {
                return Err(Error::Io);
            }
            out.copy_from_slice(&self.data[start..start + BLOCK_SIZE]);
            Ok(())
        }
        fn write_block(&mut self, _: u64, _: &[u8; BLOCK_SIZE]) -> Result<(), Error> {
            Err(Error::Io)
        }
        fn flush(&mut self) -> Result<(), Error> {
            Ok(())
        }
    }

    fn sample_disk() -> Mem {
        let mut data = vec![0u8; 8192];
        // Protective MBR.
        data[446 + 4] = 0xEE;
        data[510] = 0x55;
        data[511] = 0xAA;
        // One entry.
        let entries_lba = 2u64;
        let mut entries = vec![0u8; 128];
        entries[0..16].fill(0x11);
        entries[16..32].fill(0x22);
        entries[32..40].copy_from_slice(&2048u64.to_le_bytes());
        entries[40..48].copy_from_slice(&4095u64.to_le_bytes());
        for (i, ch) in "Zelqa rot".encode_utf16().enumerate() {
            let at = 56 + i * 2;
            entries[at..at + 2].copy_from_slice(&ch.to_le_bytes());
        }
        let eoff = entries_lba as usize * 512;
        data[eoff..eoff + 128].copy_from_slice(&entries);
        let entries_crc = crc32(&entries);
        // Header at byte 512.
        let h = 512;
        data[h..h + 8].copy_from_slice(b"EFI PART");
        data[h + 8..h + 12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        data[h + 12..h + 16].copy_from_slice(&92u32.to_le_bytes());
        data[h + 24..h + 32].copy_from_slice(&1u64.to_le_bytes());
        data[h + 72..h + 80].copy_from_slice(&entries_lba.to_le_bytes());
        data[h + 80..h + 84].copy_from_slice(&1u32.to_le_bytes());
        data[h + 84..h + 88].copy_from_slice(&128u32.to_le_bytes());
        data[h + 88..h + 92].copy_from_slice(&entries_crc.to_le_bytes());
        let hcrc = crc32(&data[h..h + 92]);
        data[h + 16..h + 20].copy_from_slice(&hcrc.to_le_bytes());
        Mem { data }
    }

    #[test]
    fn parses_and_validates_gpt() {
        let mut mem = sample_disk();
        let parts = read_gpt(&mut mem, 512).unwrap();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].first_lba, 2048);
        assert_eq!(parts[0].last_lba, 4095);
        assert_eq!(parts[0].name, "Zelqa rot");
        // Corrupt entry array: CRC must fail.
        mem.data[1024] ^= 1;
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::Corrupt));
    }

    #[test]
    fn validates_header_crc_and_extended_header_size() {
        let mut mem = sample_disk();
        // Header CRC mismatch.
        mem.data[512 + 20] ^= 0xFF;
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::Corrupt));

        // Extended 96-byte header with CRC over all 96 bytes.
        let mut mem = sample_disk();
        let h = 512;
        mem.data[h + 12..h + 16].copy_from_slice(&96u32.to_le_bytes());
        mem.data[h + 92..h + 96].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
        mem.data[h + 16..h + 20].fill(0);
        let crc = crc32(&mem.data[h..h + 96]);
        mem.data[h + 16..h + 20].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(read_gpt(&mut mem, 512).unwrap().len(), 1);
        mem.data[h + 93] ^= 1;
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::Corrupt));

        // Header sizes below 92 and above 512 are rejected.
        let mut mem = sample_disk();
        mem.data[h + 12..h + 16].copy_from_slice(&91u32.to_le_bytes());
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::BadFormat));
        let mut mem = sample_disk();
        mem.data[h + 12..h + 16].copy_from_slice(&513u32.to_le_bytes());
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::BadFormat));
    }

    #[test]
    fn rejects_bad_bounds_and_entries_lba_overflow() {
        let mut mem = sample_disk();
        // Partition entry CRC mismatch.
        mem.data[1024] ^= 1;
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::Corrupt));

        // first_lba > last_lba with a valid entries CRC.
        let mut mem = sample_disk();
        let entry = &mut mem.data[1024..1152];
        entry[32..40].copy_from_slice(&5000u64.to_le_bytes());
        entry[40..48].copy_from_slice(&4000u64.to_le_bytes());
        let crc = crc32(&mem.data[1024..1152]);
        mem.data[512 + 88..512 + 92].copy_from_slice(&crc.to_le_bytes());
        mem.data[512 + 16..512 + 20].fill(0);
        let hcrc = crc32(&mem.data[512..512 + 92]);
        mem.data[512 + 16..512 + 20].copy_from_slice(&hcrc.to_le_bytes());
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::Corrupt));

        // Multiplication overflow in entries_lba * sector_size must not panic.
        let mut mem = sample_disk();
        mem.data[512 + 72..512 + 80].copy_from_slice(&u64::MAX.to_le_bytes());
        mem.data[512 + 16..512 + 20].fill(0);
        let hcrc = crc32(&mem.data[512..512 + 92]);
        mem.data[512 + 16..512 + 20].copy_from_slice(&hcrc.to_le_bytes());
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::BadFormat));

        // Unsupported sector size.
        let mut mem = sample_disk();
        assert_eq!(read_gpt(&mut mem, 4096), Err(Error::BadFormat));
    }

    #[test]
    fn rejects_missing_protective_mbr() {
        let mut mem = sample_disk();
        mem.data[446 + 4] = 0x83;
        assert_eq!(read_gpt(&mut mem, 512), Err(Error::BadFormat));
    }
}
