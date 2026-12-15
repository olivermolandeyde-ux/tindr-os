// SPDX-License-Identifier: Apache-2.0
//! Builds the M4 user ELF with the same target the kernel is being built for.
fn main() {
    let target = std::env::var("TARGET").expect("TARGET");
    if !target.contains("unknown-none") {
        return;
    }
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let dest = std::path::Path::new(&out_dir).join("userland.elf");
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = manifest.join("../userland/src/main.rs");
    println!("cargo:rerun-if-changed={}", src.display());
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
    // The kernel is soft-float so it cannot clobber user SIMD. The user program is
    // built for the hard-float target so the FP test can use scalar SIMD.
    let user_target = if target.starts_with("aarch64") {
        "aarch64-unknown-none"
    } else {
        target.as_str()
    };
    let status = std::process::Command::new(rustc)
        .arg("--edition=2024")
        .arg("--crate-name=tindr_userland")
        .arg("--crate-type=bin")
        .arg("--target")
        .arg(user_target)
        .arg("-C")
        .arg("opt-level=s")
        .arg("-C")
        .arg("panic=abort")
        .arg("-C")
        .arg("relocation-model=pie")
        .arg("-C")
        .arg("link-arg=-pie")
        .arg("-C")
        .arg("link-arg=--no-dynamic-linker")
        .arg("-C")
        .arg("link-arg=-e")
        .arg("-C")
        .arg("link-arg=_start")
        .arg("-o")
        .arg(&dest)
        .arg(&src)
        .status()
        .expect("run rustc for the userland ELF");
    if !status.success() {
        panic!("userland ELF failed to build for {target}");
    }
}
