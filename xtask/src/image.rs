// SPDX-License-Identifier: Apache-2.0
//! Building UEFI applications and EFI system partition images (plain files under `build/`).

use crate::arch::Arch;
use crate::util::{cmd, repo_root, run};
use std::path::{Path, PathBuf};
use zelqa_efi::crc32::crc32;

const ESP_SECTORS: u64 = 131_072; // 64 MiB with 512-byte sectors: large enough for FAT32.

/// GPT partition entry array: 128 entries of 128 bytes (32 sectors at LBA 2).
const GPT_ENTRY_COUNT: u32 = 128;
const GPT_ENTRY_SIZE: u32 = 128;
const GPT_ENTRY_SECTORS: u64 = 32;
/// First partition sector; keeps the partition aligned to 1 MiB.
const GPT_FIRST_PARTITION_LBA: u64 = 2048;
const GPT_FIRST_USABLE_LBA: u64 = 2 + GPT_ENTRY_SECTORS;
/// EFI System Partition type GUID (`C12A7328-F81F-11D2-BA4B-00A0C93EC93B`)
/// in on-disk mixed-endian byte order.
pub const ESP_TYPE_GUID: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];

/// Builds a UEFI package in release mode and returns the path to its `.efi` file.
pub fn build_efi(arch: Arch, package: &str) -> Result<PathBuf, String> {
    let mut c = cmd("cargo");
    c.args([
        "build",
        "--release",
        "--package",
        package,
        "--target",
        arch.uefi_target(),
    ]);
    run(&mut c)?;
    let path = repo_root()
        .join("target")
        .join(arch.uefi_target())
        .join("release")
        .join(format!("{package}.efi"));
    if !path.is_file() {
        return Err(format!(
            "expected build output {} is missing",
            path.display()
        ));
    }
    Ok(path)
}

/// Builds the kernel for `arch` (static PIE, D17) and returns the ELF path.
pub fn build_kernel(arch: Arch) -> Result<PathBuf, String> {
    run(cmd("cargo").args([
        "build",
        "--release",
        "--package",
        KERNEL_PACKAGE,
        "--target",
        arch.kernel_target(),
    ]))?;
    let path = repo_root()
        .join("target")
        .join(arch.kernel_target())
        .join("release")
        .join(KERNEL_PACKAGE);
    if !path.is_file() {
        return Err(format!("expected kernel {} is missing", path.display()));
    }
    Ok(path)
}

pub const KERNEL_PACKAGE: &str = "zelqa-kernel";
pub const LOADER_PACKAGE: &str = "zelqa-boot";

/// A ZELQA ESP: zelqa-boot as the boot file, `\zelqa\kernel.elf`, and `\zelqa\cmdline.txt`
/// when `cmdline` is given.
pub fn make_zelqa_esp(arch: Arch, cmdline: Option<&str>, out: &Path) -> Result<(), String> {
    let loader = build_efi(arch, LOADER_PACKAGE)?;
    let kernel = build_kernel(arch)?;
    make_esp(arch, &loader, out)?;
    let img = out.to_string_lossy().to_string();
    run(cmd("mmd").args(["-i", &img, "::/zelqa"]))?;
    run(cmd("mcopy").args(["-i", &img, &kernel.to_string_lossy(), "::/zelqa/kernel.elf"]))?;
    if let Some(line) = cmdline {
        let tmp = out.with_extension("cmdline.txt");
        std::fs::write(&tmp, format!("{line}\n")).map_err(|e| e.to_string())?;
        run(cmd("mcopy").args(["-i", &img, &tmp.to_string_lossy(), "::/zelqa/cmdline.txt"]))?;
    }
    Ok(())
}

/// Ways to break the kernel file for the loader's error-path tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrokenKernel {
    /// No `\zelqa\kernel.elf` at all.
    Missing,
    /// Only the first 100 bytes: a valid ELF header whose program headers are cut off.
    Truncated,
    /// A valid kernel for the other architecture.
    OtherArch,
}

/// A ZELQA ESP whose kernel is broken in the given way.
pub fn make_broken_esp(arch: Arch, broken: BrokenKernel, out: &Path) -> Result<(), String> {
    let loader = build_efi(arch, LOADER_PACKAGE)?;
    make_esp(arch, &loader, out)?;
    let img = out.to_string_lossy().to_string();
    run(cmd("mmd").args(["-i", &img, "::/zelqa"]))?;
    let kernel = match broken {
        BrokenKernel::Missing => return Ok(()),
        BrokenKernel::Truncated => {
            let full = std::fs::read(build_kernel(arch)?).map_err(|e| e.to_string())?;
            let tmp = out.with_extension("truncated.elf");
            std::fs::write(&tmp, &full[..100]).map_err(|e| e.to_string())?;
            tmp
        }
        BrokenKernel::OtherArch => build_kernel(match arch {
            Arch::X86_64 => Arch::Aarch64,
            Arch::Aarch64 => Arch::X86_64,
        })?,
    };
    run(cmd("mcopy").args(["-i", &img, &kernel.to_string_lossy(), "::/zelqa/kernel.elf"]))?;
    Ok(())
}

/// Creates a FAT32 ESP image at `out` with `efi` installed as the removable-media boot file.
pub fn make_esp(arch: Arch, efi: &Path, out: &Path) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let _ = std::fs::remove_file(out);
    let f = std::fs::File::create(out).map_err(|e| format!("create {}: {e}", out.display()))?;
    f.set_len(ESP_SECTORS * 512).map_err(|e| e.to_string())?;
    drop(f);
    let img = out.to_string_lossy().to_string();
    run(cmd("mformat").args([
        "-i",
        &img,
        "-F",
        "-T",
        &ESP_SECTORS.to_string(),
        "-v",
        "ZELQA",
        "::",
    ]))?;
    run(cmd("mmd").args(["-i", &img, "::/EFI", "::/EFI/BOOT"]))?;
    let dest = format!("::/EFI/BOOT/{}", arch.boot_file_name());
    run(cmd("mcopy").args(["-i", &img, &efi.to_string_lossy(), &dest]))?;
    Ok(())
}

/// Size in bytes of a GPT disk image that wraps an ESP of `esp_bytes` bytes.
pub fn gpt_image_len(esp_bytes: u64) -> u64 {
    (GPT_FIRST_PARTITION_LBA + esp_bytes / 512 + 1 + GPT_ENTRY_SECTORS) * 512
}

fn put_u32(buf: &mut [u8], off: usize, value: u32) {
    buf[off..off + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(buf: &mut [u8], off: usize, value: u64) {
    buf[off..off + 8].copy_from_slice(&value.to_le_bytes());
}

fn gpt_header(
    current_lba: u64,
    backup_lba: u64,
    last_usable_lba: u64,
    disk_guid: [u8; 16],
    entries_lba: u64,
    entries_crc: u32,
) -> [u8; 512] {
    let mut h = [0u8; 512];
    h[0..8].copy_from_slice(b"EFI PART");
    put_u32(&mut h, 8, 0x0001_0000);
    put_u32(&mut h, 12, 92);
    put_u64(&mut h, 24, current_lba);
    put_u64(&mut h, 32, backup_lba);
    put_u64(&mut h, 40, GPT_FIRST_USABLE_LBA);
    put_u64(&mut h, 48, last_usable_lba);
    h[56..72].copy_from_slice(&disk_guid);
    put_u64(&mut h, 72, entries_lba);
    put_u32(&mut h, 80, GPT_ENTRY_COUNT);
    put_u32(&mut h, 84, GPT_ENTRY_SIZE);
    put_u32(&mut h, 88, entries_crc);
    let crc = crc32(&h[..92]);
    put_u32(&mut h, 16, crc);
    h
}

/// Wraps a FAT32 ESP image in a GPT disk (protective MBR, primary and backup
/// headers and entry arrays, one EFI System Partition entry).
pub fn gpt_disk_bytes(
    esp: &[u8],
    disk_guid: [u8; 16],
    part_guid: [u8; 16],
) -> Result<Vec<u8>, String> {
    if esp.is_empty() || !esp.len().is_multiple_of(512) {
        return Err("ESP image is not a whole number of sectors".into());
    }
    let esp_sectors = (esp.len() / 512) as u64;
    if esp_sectors < 2 {
        return Err("ESP image is too small for a GPT partition".into());
    }
    let part_first = GPT_FIRST_PARTITION_LBA;
    let part_last = part_first + esp_sectors - 1;
    let backup_entries_lba = part_last + 1;
    let backup_header_lba = backup_entries_lba + GPT_ENTRY_SECTORS;
    let total_sectors = backup_header_lba + 1;
    let total_bytes = usize::try_from(total_sectors * 512)
        .map_err(|_| "GPT disk image is too large".to_string())?;
    let mut disk = vec![0u8; total_bytes];

    // Protective MBR: one 0xEE entry covering the disk.
    let mbr = &mut disk[..512];
    mbr[446] = 0x00;
    mbr[448] = 0x02;
    mbr[450] = 0xEE;
    mbr[451..454].copy_from_slice(&[0xFF, 0xFF, 0xFF]);
    put_u32(mbr, 454, 1);
    let mbr_size = u32::try_from(total_sectors - 1).unwrap_or(u32::MAX);
    put_u32(mbr, 458, mbr_size);
    mbr[510] = 0x55;
    mbr[511] = 0xAA;

    let entries_len = (GPT_ENTRY_COUNT * GPT_ENTRY_SIZE) as usize;
    let mut entries = vec![0u8; entries_len];
    entries[0..16].copy_from_slice(&ESP_TYPE_GUID);
    entries[16..32].copy_from_slice(&part_guid);
    put_u64(&mut entries, 32, part_first);
    put_u64(&mut entries, 40, part_last);
    put_u64(&mut entries, 48, 0);
    for (i, unit) in "ZELQA ESP".encode_utf16().enumerate() {
        let b = unit.to_le_bytes();
        entries[56 + i * 2..58 + i * 2].copy_from_slice(&b);
    }
    let entries_crc = crc32(&entries);

    let primary_entries = 2 * 512;
    disk[primary_entries..primary_entries + entries_len].copy_from_slice(&entries);
    let esp_offset = (part_first * 512) as usize;
    disk[esp_offset..esp_offset + esp.len()].copy_from_slice(esp);
    let backup_entries = (backup_entries_lba * 512) as usize;
    disk[backup_entries..backup_entries + entries_len].copy_from_slice(&entries);

    let primary = gpt_header(1, backup_header_lba, part_last, disk_guid, 2, entries_crc);
    let backup = gpt_header(
        backup_header_lba,
        1,
        part_last,
        disk_guid,
        backup_entries_lba,
        entries_crc,
    );
    disk[512..1024].copy_from_slice(&primary);
    let backup_offset = (backup_header_lba * 512) as usize;
    disk[backup_offset..backup_offset + 512].copy_from_slice(&backup);
    Ok(disk)
}

/// Descriptor for a flat VMware disk backed by `flat_name` in the same folder.
pub fn vmdk_descriptor(flat_name: &str, sectors: u64, cid: u32) -> String {
    let cylinders = sectors.div_ceil(16 * 63);
    format!(
        "# Disk DescriptorFile\n\
         version=1\n\
         encoding=\"UTF-8\"\n\
         CID={cid:08x}\n\
         parentCID=ffffffff\n\
         createType=\"monolithicFlat\"\n\
         \n\
         # Extent description\n\
         RW {sectors} FLAT \"{flat_name}\" 0\n\
         \n\
         # The Disk Data Base\n\
         #DDB\n\
         \n\
         ddb.adapterType = \"lsilogic\"\n\
         ddb.geometry.cylinders = \"{cylinders}\"\n\
         ddb.geometry.heads = \"16\"\n\
         ddb.geometry.sectors = \"63\"\n\
         ddb.virtualHWVersion = \"20\"\n"
    )
}

/// Builds a normal-boot ESP and wraps it in a GPT disk image at `out`.
pub fn make_zelqa_gpt(
    arch: Arch,
    out: &Path,
    disk_guid: [u8; 16],
    part_guid: [u8; 16],
) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let tmp = out.with_extension("esp.tmp");
    make_zelqa_esp(arch, None, &tmp)?;
    let esp = std::fs::read(&tmp).map_err(|e| format!("read {}: {e}", tmp.display()))?;
    let _ = std::fs::remove_file(&tmp);
    let bytes = gpt_disk_bytes(&esp, disk_guid, part_guid)?;
    std::fs::write(out, bytes).map_err(|e| format!("write {}: {e}", out.display()))?;
    Ok(())
}

/// Build directory for one architecture and purpose.
pub fn build_dir(arch: Arch, what: &str) -> PathBuf {
    repo_root().join("build").join(arch.name()).join(what)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le32(bytes: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
    }

    fn le64(bytes: &[u8], off: usize) -> u64 {
        u64::from_le_bytes(bytes[off..off + 8].try_into().unwrap())
    }

    fn header_crc_ok(h: &[u8]) -> bool {
        let mut copy = [0u8; 92];
        copy.copy_from_slice(&h[..92]);
        copy[16..20].fill(0);
        crc32(&copy) == le32(h, 16)
    }

    #[test]
    fn gpt_disk_has_protective_mbr_headers_and_esp() {
        let esp: Vec<u8> = (0..(8 * 512)).map(|i| (i % 251) as u8).collect();
        let disk_guid = [0xA5u8; 16];
        let part_guid = [0x5Au8; 16];
        let disk = gpt_disk_bytes(&esp, disk_guid, part_guid).unwrap();
        let total_sectors = (disk.len() / 512) as u64;
        assert_eq!(disk.len() as u64, gpt_image_len(esp.len() as u64));
        assert_eq!(total_sectors, 2048 + 8 + 33);

        // Protective MBR.
        assert_eq!(&disk[510..512], &[0x55, 0xAA]);
        assert_eq!(disk[446 + 4], 0xEE);
        assert_eq!(le32(&disk, 446 + 8), 1);
        assert_eq!(le32(&disk, 446 + 12), (total_sectors - 1) as u32);

        // Primary and backup headers.
        let primary = &disk[512..1024];
        let backup_off = ((total_sectors - 1) * 512) as usize;
        let backup = &disk[backup_off..backup_off + 512];
        for (h, current, other) in [
            (primary, 1u64, total_sectors - 1),
            (backup, total_sectors - 1, 1),
        ] {
            assert_eq!(&h[..8], b"EFI PART");
            assert_eq!(le32(h, 12), 92);
            assert_eq!(le64(h, 24), current);
            assert_eq!(le64(h, 32), other);
            assert_eq!(le64(h, 40), 34);
            assert_eq!(le64(h, 48), 2048 + 8 - 1);
            assert_eq!(&h[56..72], &disk_guid);
            assert_eq!(le32(h, 80), 128);
            assert_eq!(le32(h, 84), 128);
            assert!(header_crc_ok(h));
        }

        // Partition entry array and its CRC.
        let entries_off = 2 * 512;
        let entries = &disk[entries_off..entries_off + 128 * 128];
        assert_eq!(le32(primary, 88), crc32(entries));
        assert_eq!(le64(primary, 72), 2);
        let backup_entries_off = ((total_sectors - 33) * 512) as usize;
        assert_eq!(le64(backup, 72), total_sectors - 33);
        assert_eq!(
            entries,
            &disk[backup_entries_off..backup_entries_off + 128 * 128]
        );
        assert_eq!(entries[0..16], ESP_TYPE_GUID);
        assert_eq!(entries[16..32], part_guid);
        assert_eq!(le64(entries, 32), 2048);
        assert_eq!(le64(entries, 40), 2048 + 8 - 1);
        let name: String = entries[56..56 + 18]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| char::from_u32(u32::from(u16::from_le_bytes(*p))).unwrap())
            .collect();
        assert_eq!(name, "ZELQA ESP");

        // The ESP bytes are copied verbatim into partition 1.
        let esp_off = 2048 * 512;
        assert_eq!(&disk[esp_off..esp_off + esp.len()], &esp[..]);

        assert!(gpt_disk_bytes(&[], disk_guid, part_guid).is_err());
        assert!(gpt_disk_bytes(&[0u8; 513], disk_guid, part_guid).is_err());
        assert!(gpt_disk_bytes(&[0u8; 512], disk_guid, part_guid).is_err());
    }

    #[test]
    fn vmdk_descriptor_names_flat_extent() {
        let text = vmdk_descriptor("zelqa-vmware-fusion-aarch64.img", 133_153, 0x5a4c_0001);
        assert!(text.contains("createType=\"monolithicFlat\""));
        assert!(text.contains("RW 133153 FLAT \"zelqa-vmware-fusion-aarch64.img\" 0"));
        assert!(text.contains("ddb.geometry.cylinders = \"133\""));
    }
}
