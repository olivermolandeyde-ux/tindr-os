// SPDX-License-Identifier: Apache-2.0
//! The individual hand-off checks. Each returns `Err(reason)` on the first violated property.

use crate::firmware::{Console, Firmware};
use core::fmt::Write;
use tindr_efi::raw::{
    BOOT_SERVICES_SIGNATURE, RUNTIME_SERVICES_SIGNATURE, TABLE_HEADER_CRC_OFFSET,
};
use tindr_efi::{crc32, guid, memmap, rsdp, ucs2};

/// Runs every check and logs what it found.
pub fn run(fw: &Firmware, con: &mut Console) -> Result<(), &'static str> {
    let arch = if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        "unknown"
    };
    let _ = write!(con, "arch: {arch}\nfirmware: ");
    for c in fw.vendor() {
        let _ = con.write_char(c);
    }
    let rev = fw.uefi_revision();
    let _ = writeln!(con, " (UEFI {}.{})", rev >> 16, (rev & 0xFFFF) / 10);

    system_table_crc(fw, con)?;
    service_tables(fw)?;
    crc_matches_firmware(fw, con)?;
    memory_map(fw, con)?;
    hardware_description(fw, con)?;
    utf8_console(con)?;
    Ok(())
}

fn system_table_crc(fw: &Firmware, con: &mut Console) -> Result<(), &'static str> {
    let bytes = fw
        .system_table_bytes()
        .ok_or("system table header size is invalid")?;
    let ours =
        crc32::crc32_with_zeroed_field(bytes, TABLE_HEADER_CRC_OFFSET).ok_or("header too short")?;
    let stored = fw.system_table_crc();
    let _ = writeln!(
        con,
        "system table crc32: stored {stored:#010x}, computed {ours:#010x}"
    );
    if ours != stored {
        return Err("system table CRC-32 mismatch");
    }
    Ok(())
}

fn service_tables(fw: &Firmware) -> Result<(), &'static str> {
    if fw.boot_services_signature() != BOOT_SERVICES_SIGNATURE {
        return Err("boot services signature is wrong");
    }
    if fw.runtime_services_signature() != RUNTIME_SERVICES_SIGNATURE {
        return Err("runtime services signature is wrong");
    }
    Ok(())
}

fn crc_matches_firmware(fw: &Firmware, con: &mut Console) -> Result<(), &'static str> {
    // A buffer whose content depends on the system table address, so the value is not fixed at
    // build time.
    let seed = fw.system_table_address() as u64;
    let mut buf = [0u8; 1024];
    let mut x = seed | 1;
    for b in buf.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    let theirs = fw
        .firmware_crc32(&buf)
        .map_err(|_| "CalculateCrc32 failed")?;
    let ours = crc32::crc32(&buf);
    let _ = writeln!(
        con,
        "crc32 vs firmware: ours {ours:#010x}, firmware {theirs:#010x}"
    );
    if ours != theirs {
        return Err("our CRC-32 disagrees with the firmware's");
    }
    Ok(())
}

fn memory_map(fw: &Firmware, con: &mut Console) -> Result<(), &'static str> {
    let summary = fw
        .with_memory_map(|bytes, map_size, desc_size| {
            let map = memmap::MemoryMap::parse(bytes, map_size, desc_size)
                .map_err(|_| "memory map failed validation")?;
            if map.is_empty() {
                return Err("memory map is empty");
            }
            if !map.is_non_overlapping() {
                return Err("memory map has overlapping ranges");
            }
            if map.pages_of(memmap::kind::LOADER_CODE) == 0 {
                return Err("memory map does not contain our own loader code");
            }
            Ok((map.len(), desc_size, map.usable_bytes()))
        })
        .map_err(|_| "GetMemoryMap failed")??;
    let (entries, desc_size, usable) = summary;
    let _ = writeln!(
        con,
        "memory map: {entries} entries, descriptor size {desc_size}, usable {} MiB",
        usable >> 20
    );
    if usable < 64 << 20 {
        return Err("less than 64 MiB usable memory reported");
    }
    Ok(())
}

fn hardware_description(fw: &Firmware, con: &mut Console) -> Result<(), &'static str> {
    let tables = fw.configuration_tables();
    let has_dtb = tables.iter().any(|t| t.vendor_guid == guid::DTB_TABLE);
    let acpi = fw.acpi_rsdp_bytes();
    let _ = writeln!(con, "configuration tables: {}", tables.len());
    if let Some(bytes) = acpi {
        let r = rsdp::parse(bytes).map_err(|_| "ACPI RSDP failed validation")?;
        let _ = write!(con, "acpi: rsdp revision {}, oem \"", r.revision);
        for &b in &r.oem_id {
            let _ = con.write_char(if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '?'
            });
        }
        let _ = writeln!(con, "\", xsdt present: {}", r.xsdt_address.is_some());
    }
    let _ = writeln!(
        con,
        "device tree: {}",
        if has_dtb { "present" } else { "absent" }
    );
    if acpi.is_none() && !has_dtb {
        return Err("firmware exposes neither ACPI nor a Device Tree");
    }
    Ok(())
}

fn utf8_console(con: &mut Console) -> Result<(), &'static str> {
    let text = "Blåbærsyltetøy æøå ÆØÅ";
    // Verify our own encoding before handing it to the firmware.
    let mut buf = [0u16; 32];
    let n = ucs2::ChunkEncoder::new(text)
        .next_chunk(&mut buf)
        .ok_or("encoder produced nothing")?;
    // Exact UCS-2 code units, in order: "Blåbærsyltetøy æøå ÆØÅ".
    const EXPECT: [u16; 22] = [
        0x42, 0x6C, 0xE5, 0x62, 0xE6, 0x72, 0x73, 0x79, 0x6C, 0x74, 0x65, 0x74, 0xF8, 0x79, 0x20,
        0xE6, 0xF8, 0xE5, 0x20, 0xC6, 0xD8, 0xC5,
    ];
    if buf[..n] != EXPECT || buf[n] != 0 {
        return Err("UCS-2 encoding of æøå/ÆØÅ is wrong");
    }
    con.write_str(text)
        .map_err(|_| "OutputString rejected UTF-8 text")?;
    con.write_str("\n").map_err(|_| "OutputString failed")?;
    Ok(())
}
