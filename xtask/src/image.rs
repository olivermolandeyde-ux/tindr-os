// SPDX-License-Identifier: Apache-2.0
//! Building UEFI applications and EFI system partition images (plain files under `build/`).

use crate::arch::Arch;
use crate::util::{cmd, repo_root, run};
use std::path::{Path, PathBuf};

const ESP_SECTORS: u64 = 131_072; // 64 MiB with 512-byte sectors: large enough for FAT32.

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
        "TINDR",
        "::",
    ]))?;
    run(cmd("mmd").args(["-i", &img, "::/EFI", "::/EFI/BOOT"]))?;
    let dest = format!("::/EFI/BOOT/{}", arch.boot_file_name());
    run(cmd("mcopy").args(["-i", &img, &efi.to_string_lossy(), &dest]))?;
    Ok(())
}

/// Build directory for one architecture and purpose.
pub fn build_dir(arch: Arch, what: &str) -> PathBuf {
    repo_root().join("build").join(arch.name()).join(what)
}
