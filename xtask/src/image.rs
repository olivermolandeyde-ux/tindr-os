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

pub const KERNEL_PACKAGE: &str = "tindr-kernel";
pub const LOADER_PACKAGE: &str = "tindr-boot";

/// A Tindr ESP: tindr-boot as the boot file, `\tindr\kernel.elf`, and `\tindr\cmdline.txt`
/// when `cmdline` is given.
pub fn make_tindr_esp(arch: Arch, cmdline: Option<&str>, out: &Path) -> Result<(), String> {
    let loader = build_efi(arch, LOADER_PACKAGE)?;
    let kernel = build_kernel(arch)?;
    make_esp(arch, &loader, out)?;
    let img = out.to_string_lossy().to_string();
    run(cmd("mmd").args(["-i", &img, "::/tindr"]))?;
    run(cmd("mcopy").args(["-i", &img, &kernel.to_string_lossy(), "::/tindr/kernel.elf"]))?;
    if let Some(line) = cmdline {
        let tmp = out.with_extension("cmdline.txt");
        std::fs::write(&tmp, format!("{line}\n")).map_err(|e| e.to_string())?;
        run(cmd("mcopy").args(["-i", &img, &tmp.to_string_lossy(), "::/tindr/cmdline.txt"]))?;
    }
    Ok(())
}

/// Ways to break the kernel file for the loader's error-path tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrokenKernel {
    /// No `\tindr\kernel.elf` at all.
    Missing,
    /// Only the first 100 bytes: a valid ELF header whose program headers are cut off.
    Truncated,
    /// A valid kernel for the other architecture.
    OtherArch,
}

/// A Tindr ESP whose kernel is broken in the given way.
pub fn make_broken_esp(arch: Arch, broken: BrokenKernel, out: &Path) -> Result<(), String> {
    let loader = build_efi(arch, LOADER_PACKAGE)?;
    make_esp(arch, &loader, out)?;
    let img = out.to_string_lossy().to_string();
    run(cmd("mmd").args(["-i", &img, "::/tindr"]))?;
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
    run(cmd("mcopy").args(["-i", &img, &kernel.to_string_lossy(), "::/tindr/kernel.elf"]))?;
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
