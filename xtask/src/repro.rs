// SPDX-License-Identifier: Apache-2.0
//! `cargo xtask repro`: the same source gives the same images. The source is copied to
//! an empty folder somewhere else, built there, and compared byte for byte with what is
//! built here.

use std::path::{Path, PathBuf};

use crate::arch::Arch;
use crate::util::{cmd, repo_root, run};

/// The images a person installs or boots, under `build/`.
fn names(arch: Arch) -> [String; 4] {
    let platform = match arch {
        Arch::X86_64 => "zelqa-hp-pc-x86_64.img",
        Arch::Aarch64 => "zelqa-vmware-fusion-aarch64.img",
    };
    [
        "zelqa-system.zelsys".into(),
        format!("zelqa-{}.img", arch.name()),
        format!("zelqa-{}.iso", arch.name()),
        platform.into(),
    ]
}

/// The first byte at which two files differ, counting the end of the shorter one.
fn differs(a: &[u8], b: &[u8]) -> Option<usize> {
    let same = a.iter().zip(b).position(|(x, y)| x != y);
    same.or_else(|| (a.len() != b.len()).then(|| a.len().min(b.len())))
}

/// Copies what git would keep, also what is not committed yet.
fn copy_source(to: &Path) -> Result<(), String> {
    let list = cmd("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    if !list.status.success() {
        return Err("git ls-files failed".into());
    }
    for name in list.stdout.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        let name = std::str::from_utf8(name).map_err(|e| e.to_string())?;
        let from = repo_root().join(name);
        // A file removed but not yet committed is still listed.
        if !from.is_file() {
            continue;
        }
        let into = to.join(name);
        if let Some(dir) = into.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        }
        std::fs::copy(&from, &into).map_err(|e| format!("copy {name}: {e}"))?;
    }
    Ok(())
}

fn build_images(at: &Path, arch: Arch) -> Result<(), String> {
    let mut build = cmd("cargo");
    build
        .current_dir(at)
        .env_remove("CARGO_TARGET_DIR")
        .args(["xtask", "image", arch.name()]);
    run(&mut build)
}

fn compare(other: &Path, arch: Arch) -> Result<(), String> {
    let mut wrong = Vec::new();
    for name in names(arch) {
        let read = |root: &Path| -> Result<Vec<u8>, String> {
            let path = root.join("build").join(&name);
            std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))
        };
        match differs(&read(&repo_root())?, &read(other)?) {
            None => println!("repro: {name} is the same"),
            Some(at) => wrong.push(format!("{name} differs from byte {at}")),
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("; "))
    }
}

pub fn repro(arches: &[Arch]) -> Result<(), String> {
    let other: PathBuf = std::env::temp_dir().join(format!("zelqa-repro-{}", std::process::id()));
    // Only a folder made here is removed afterwards.
    std::fs::create_dir(&other).map_err(|e| format!("create {}: {e}", other.display()))?;
    let outcome = copy_source(&other).and_then(|()| {
        for &arch in arches {
            build_images(&repo_root(), arch)?;
            build_images(&other, arch)?;
            compare(&other, arch)?;
        }
        Ok(())
    });
    let removed = std::fs::remove_dir_all(&other);
    outcome?;
    removed.map_err(|e| format!("remove {}: {e}", other.display()))?;
    println!("repro: OK");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::differs;

    #[test]
    fn a_difference_is_found_also_in_length() {
        assert_eq!(differs(b"abc", b"abc"), None);
        assert_eq!(differs(b"abc", b"abd"), Some(2));
        assert_eq!(differs(b"ab", b"abc"), Some(2));
    }
}
