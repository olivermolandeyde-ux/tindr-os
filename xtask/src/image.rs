// SPDX-License-Identifier: Apache-2.0
//! Building UEFI applications and EFI system partition images (plain files under `build/`).

use crate::arch::Arch;
use crate::util::{cmd, repo_root, run};
use std::path::{Path, PathBuf};
use zelqa_efi::crc32::crc32;

pub const ESP_SECTORS: u64 = 262_144; // 128 MiB with 512-byte sectors: large enough for FAT32.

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
    make_esp_sized(arch, efi, out, ESP_SECTORS)
}

/// As [`make_esp`] with `sectors` 512-byte sectors: FAT32 at the usual size,
/// the variant mformat picks for smaller images.
fn make_esp_sized(arch: Arch, efi: &Path, out: &Path, sectors: u64) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let _ = std::fs::remove_file(out);
    let f = std::fs::File::create(out).map_err(|e| format!("create {}: {e}", out.display()))?;
    f.set_len(sectors * 512).map_err(|e| e.to_string())?;
    drop(f);
    let img = out.to_string_lossy().to_string();
    let count = sectors.to_string();
    // A volume number of our own: mformat would draw one at random.
    let mut format = vec!["-i", &img, "-T", &count, "-v", "ZELQA", "-N", VOLUME];
    if sectors == ESP_SECTORS {
        format.push("-F");
    }
    format.push("::");
    run(cmd("mformat").args(format))?;
    run(cmd("mmd").args(["-i", &img, "::/EFI", "::/EFI/BOOT"]))?;
    let dest = format!("::/EFI/BOOT/{}", arch.boot_file_name());
    run(cmd("mcopy").args(["-i", &img, &efi.to_string_lossy(), &dest]))?;
    Ok(())
}

const VOLUME: &str = "5a454c51";

/// The EFI system partition inside the ISO image: 96 MiB. El Torito counts it in
/// 512-byte sectors in a 16-bit field, which holds less than 32 MiB; a larger one is
/// marked with a count of 1, which UEFI firmware reads as "to the end of the disc".
const ISO_ESP_SECTORS: u64 = 196_608;
const ISO_SECTOR: usize = 2048;
/// Where the boot catalog, the root directory and the boot image start.
const ISO_CATALOG_LBA: u32 = 19;
const ISO_ROOT_LBA: u32 = 22;
const ISO_IMAGE_LBA: u32 = 23;

/// A number stored little-endian and then big-endian, as ISO 9660 wants it.
fn both32(out: &mut [u8], value: u32) {
    out[..4].copy_from_slice(&value.to_le_bytes());
    out[4..8].copy_from_slice(&value.to_be_bytes());
}

fn both16(out: &mut [u8], value: u16) {
    out[..2].copy_from_slice(&value.to_le_bytes());
    out[2..4].copy_from_slice(&value.to_be_bytes());
}

/// One directory record; returns its length.
fn iso_record(out: &mut [u8], name: &[u8], lba: u32, len: u32, directory: bool) -> usize {
    let size = (33 + name.len()).next_multiple_of(2);
    out[0] = size as u8;
    both32(&mut out[2..10], lba);
    both32(&mut out[10..18], len);
    out[25] = if directory { 2 } else { 0 };
    both16(&mut out[28..32], 1);
    out[32] = name.len() as u8;
    out[33..33 + name.len()].copy_from_slice(name);
    size
}

/// An ISO 9660 image that UEFI firmware boots through El Torito: `esp` is the
/// FAT system partition, listed as `EFI.IMG` in the root directory.
pub fn iso_bytes(esp: &[u8]) -> Result<Vec<u8>, String> {
    let esp_sectors = esp.len() / 512;
    if esp.is_empty() || !esp.len().is_multiple_of(ISO_SECTOR) {
        return Err(format!(
            "a boot image of {} bytes cannot go on an ISO",
            esp.len()
        ));
    }
    let total = ISO_IMAGE_LBA as usize + esp.len() / ISO_SECTOR;
    let mut iso = vec![0u8; total * ISO_SECTOR];
    let at = |lba: u32| lba as usize * ISO_SECTOR;

    // Primary volume descriptor.
    let p = &mut iso[at(16)..at(17)];
    p[0] = 1;
    p[1..6].copy_from_slice(b"CD001");
    p[6] = 1;
    p[8..72].fill(b' ');
    p[40..45].copy_from_slice(b"ZELQA");
    both32(&mut p[80..88], total as u32);
    both16(&mut p[120..124], 1);
    both16(&mut p[124..128], 1);
    both16(&mut p[128..132], ISO_SECTOR as u16);
    both32(&mut p[132..140], 10); // path table size: the root entry only
    p[140..144].copy_from_slice(&20u32.to_le_bytes());
    p[148..152].copy_from_slice(&21u32.to_be_bytes());
    iso_record(
        &mut p[156..190],
        &[0],
        ISO_ROOT_LBA,
        ISO_SECTOR as u32,
        true,
    );
    p[190..813].fill(b' ');
    p[881] = 1;

    // Boot record pointing at the El Torito catalog, then the terminator.
    let b = &mut iso[at(17)..at(18)];
    b[1..6].copy_from_slice(b"CD001");
    b[6] = 1;
    b[7..30].copy_from_slice(b"EL TORITO SPECIFICATION");
    b[71..75].copy_from_slice(&ISO_CATALOG_LBA.to_le_bytes());
    let t = &mut iso[at(18)..at(19)];
    t[0] = 255;
    t[1..6].copy_from_slice(b"CD001");
    t[6] = 1;

    // Boot catalog: a validation entry for the EFI platform, then one entry
    // without emulation.
    let c = &mut iso[at(ISO_CATALOG_LBA)..at(ISO_CATALOG_LBA) + 64];
    c[0] = 1;
    c[1] = 0xef;
    c[30] = 0x55;
    c[31] = 0xaa;
    let sum = c[..32].chunks(2).fold(0u16, |s, w| {
        s.wrapping_add(u16::from_le_bytes([w[0], w[1]]))
    });
    c[28..30].copy_from_slice(&0u16.wrapping_sub(sum).to_le_bytes());
    c[32] = 0x88;
    // The boot image is the last thing on the disc, so "the rest of it" is the image.
    let counted = u16::try_from(esp_sectors).unwrap_or(1);
    c[38..40].copy_from_slice(&counted.to_le_bytes());
    c[40..44].copy_from_slice(&ISO_IMAGE_LBA.to_le_bytes());

    // Path tables (little- and big-endian) with the root directory.
    for (lba, big) in [(20u32, false), (21, true)] {
        let e = &mut iso[at(lba)..at(lba) + 10];
        e[0] = 1;
        let (root, parent) = if big {
            (ISO_ROOT_LBA.to_be_bytes(), 1u16.to_be_bytes())
        } else {
            (ISO_ROOT_LBA.to_le_bytes(), 1u16.to_le_bytes())
        };
        e[2..6].copy_from_slice(&root);
        e[6..8].copy_from_slice(&parent);
    }

    // Root directory: itself, its parent and the boot image.
    let r = &mut iso[at(ISO_ROOT_LBA)..at(ISO_IMAGE_LBA)];
    let mut off = iso_record(r, &[0], ISO_ROOT_LBA, ISO_SECTOR as u32, true);
    off += iso_record(&mut r[off..], &[1], ISO_ROOT_LBA, ISO_SECTOR as u32, true);
    iso_record(
        &mut r[off..],
        b"EFI.IMG;1",
        ISO_IMAGE_LBA,
        esp.len() as u32,
        false,
    );

    iso[at(ISO_IMAGE_LBA)..].copy_from_slice(esp);
    Ok(iso)
}

/// Builds the bootable ISO for `arch` (VirtualBox, VMware Fusion, real DVD drives).
pub fn make_zelqa_iso(arch: Arch, out: &Path) -> Result<(), String> {
    let loader = build_efi(arch, LOADER_PACKAGE)?;
    let kernel = build_kernel(arch)?;
    let esp = out.with_extension("esp.img");
    make_esp_sized(arch, &loader, &esp, ISO_ESP_SECTORS)?;
    let img = esp.to_string_lossy().to_string();
    run(cmd("mmd").args(["-i", &img, "::/zelqa"]))?;
    run(cmd("mcopy").args(["-i", &img, &kernel.to_string_lossy(), "::/zelqa/kernel.elf"]))?;
    let bytes = std::fs::read(&esp).map_err(|e| format!("read {}: {e}", esp.display()))?;
    std::fs::write(out, iso_bytes(&bytes)?).map_err(|e| format!("write {}: {e}", out.display()))?;
    std::fs::remove_file(&esp).map_err(|e| e.to_string())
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
    cmdline: Option<&str>,
) -> Result<(), String> {
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    let tmp = out.with_extension("esp.tmp");
    make_zelqa_esp(arch, cmdline, &tmp)?;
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
    #[test]
    fn the_iso_carries_the_boot_image_and_a_valid_el_torito_catalog() {
        let esp: Vec<u8> = (0..8 * 2048).map(|i| (i % 251) as u8).collect();
        let iso = super::iso_bytes(&esp).unwrap();
        assert_eq!(&iso[16 * 2048 + 1..16 * 2048 + 6], b"CD001");
        assert_eq!(
            &iso[17 * 2048 + 7..17 * 2048 + 30],
            b"EL TORITO SPECIFICATION"
        );
        let catalog = &iso[19 * 2048..19 * 2048 + 64];
        let sum = catalog[..32].chunks(2).fold(0u16, |s, w| {
            s.wrapping_add(u16::from_le_bytes([w[0], w[1]]))
        });
        assert_eq!(sum, 0, "the validation entry must sum to zero");
        assert_eq!((catalog[1], catalog[30], catalog[31]), (0xef, 0x55, 0xaa));
        assert_eq!((catalog[32], catalog[33]), (0x88, 0));
        assert_eq!(u16::from_le_bytes([catalog[38], catalog[39]]), 32);
        let lba = u32::from_le_bytes(catalog[40..44].try_into().unwrap()) as usize;
        assert_eq!(&iso[lba * 2048..], &esp[..]);
        // Too large for the count: 1, and the image ends the disc.
        let large: Vec<u8> = (0..65_536 * 512).map(|i| (i % 249) as u8).collect();
        let iso = super::iso_bytes(&large).unwrap();
        let catalog = &iso[19 * 2048..19 * 2048 + 64];
        assert_eq!(u16::from_le_bytes([catalog[38], catalog[39]]), 1);
        let lba = u32::from_le_bytes(catalog[40..44].try_into().unwrap()) as usize;
        assert!(iso[lba * 2048..] == large[..]);
        assert!(super::iso_bytes(&[0; 100]).is_err());
    }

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
    fn a_boot_partition_is_the_same_bytes_every_time() {
        let dir = std::env::temp_dir().join(format!("zelqa-repro-{}", std::process::id()));
        let efi = dir.join("boot.efi");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&efi, b"not really a program").unwrap();
        let build = |name: &str| {
            let out = dir.join(name);
            make_esp(Arch::X86_64, &efi, &out).unwrap();
            std::fs::read(out).unwrap()
        };
        let first = build("first.img");
        // FAT counts time in steps of two seconds, and the file is touched meanwhile.
        std::thread::sleep(std::time::Duration::from_millis(2100));
        std::fs::write(&efi, b"not really a program").unwrap();
        let second = build("second.img");
        std::fs::remove_file(&efi).unwrap();
        std::fs::remove_file(dir.join("first.img")).unwrap();
        std::fs::remove_file(dir.join("second.img")).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(first.len(), second.len());
        let differs = first.iter().zip(&second).position(|(a, b)| a != b);
        assert_eq!(differs, None, "the images differ at this byte");
    }

    #[test]
    fn vmdk_descriptor_names_flat_extent() {
        let text = vmdk_descriptor("zelqa-vmware-fusion-aarch64.img", 133_153, 0x5a4c_0001);
        assert!(text.contains("createType=\"monolithicFlat\""));
        assert!(text.contains("RW 133153 FLAT \"zelqa-vmware-fusion-aarch64.img\" 0"));
        assert!(text.contains("ddb.geometry.cylinders = \"133\""));
    }
}
