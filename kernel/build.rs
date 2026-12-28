// SPDX-License-Identifier: Apache-2.0
//! Builds the user binaries and the M6 initrd for the architecture the kernel
//! is being built for: the M4 test ELF, the Rust runtime and programs, the
//! C program linked against ZELQA's own libc and allocator, and the initrd
//! archive embedded in the kernel (`ZELQAIN1`, D81–D84).
use std::path::{Path, PathBuf};
use std::process::Command;

fn rustc_bin() -> String {
    std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string())
}

fn run(mut cmd: Command, what: &str) {
    let status = cmd.status().unwrap_or_else(|e| panic!("{what}: {e}"));
    if !status.success() {
        panic!("{what} failed for the kernel target");
    }
}

fn rustc_common(cmd: &mut Command, target: &str) {
    cmd.arg("--edition=2024")
        .arg("--target")
        .arg(target)
        .arg("-C")
        .arg("opt-level=s")
        .arg("-C")
        .arg("panic=abort")
        .arg("-C")
        .arg("debuginfo=0");
    // The programs carry the paths of their sources (panic messages). Written from the
    // repository and from Cargo's folder, the same source gives the same programs
    // wherever it lies.
    let kernel = Path::new(env!("CARGO_MANIFEST_DIR"));
    if let Some(root) = kernel.parent() {
        cmd.arg(format!("--remap-path-prefix={}=zelqa", root.display()));
    }
    if let Some(home) = std::env::var_os("CARGO_HOME") {
        cmd.arg(format!(
            "--remap-path-prefix={}=cargo",
            Path::new(&home).display()
        ));
    }
}

fn build_rlib(
    manifest: &Path,
    target: &str,
    out_dir: &Path,
    crate_name: &str,
    src: &Path,
    externs: &[(&str, String)],
) -> PathBuf {
    let dest = out_dir.join(format!("lib{crate_name}.rlib"));
    let mut cmd = Command::new(rustc_bin());
    rustc_common(&mut cmd, target);
    cmd.arg("--crate-name")
        .arg(crate_name)
        .arg("--crate-type=rlib")
        .arg("-C")
        .arg("relocation-model=pie")
        .arg("-o")
        .arg(&dest)
        .arg("-L")
        .arg(format!("dependency={}", out_dir.display()));
    for (name, path) in externs {
        cmd.arg("--extern").arg(format!("{name}={path}"));
    }
    cmd.arg(src);
    run(cmd, &format!("rustc rlib {crate_name}"));
    println!("cargo:rerun-if-changed={}", src.display());
    let _ = manifest;
    dest
}

fn build_bin(
    target: &str,
    out_dir: &Path,
    src: &Path,
    dest_name: &str,
    externs: &[(&str, String)],
) -> PathBuf {
    build_bin_with_deps(target, out_dir, src, dest_name, externs, &[])
}

/// The stack of the apps, which run the scripts of web pages.
const APP_STACK: u32 = 4 * 1024 * 1024;

fn build_bin_with_deps(
    target: &str,
    out_dir: &Path,
    src: &Path,
    dest_name: &str,
    externs: &[(&str, String)],
    dep_dirs: &[PathBuf],
) -> PathBuf {
    let dest = out_dir.join(dest_name);
    let mut cmd = Command::new(rustc_bin());
    rustc_common(&mut cmd, target);
    cmd.arg("--crate-name")
        .arg(dest_name.trim_end_matches(".elf").replace('-', "_"))
        .arg("--crate-type=bin")
        .arg("-C")
        .arg("relocation-model=pie")
        // The programs are embedded in the kernel: symbol tables would make it
        // many times larger (the AArch64 link already drops them).
        .arg("-C")
        .arg("strip=symbols");
    if target.starts_with("aarch64") {
        // rust-lld refuses the absolute relocations in the sysroot `alloc` for a
        // PIE AArch64 image; GNU ld emits R_AARCH64_RELATIVE for them instead, and
        // the kernel applies those when it loads the ELF.
        let cc = c_toolchain(target);
        cmd.arg("-C")
            .arg(format!("linker={cc}"))
            .arg("-C")
            .arg("link-arg=-Wl,-pie")
            .arg("-C")
            .arg("link-arg=-Wl,--no-dynamic-linker")
            .arg("-C")
            .arg("link-arg=-Wl,-e,_start")
            .arg("-C")
            .arg("link-arg=-nostdlib")
            .arg("-C")
            .arg("link-arg=-Wl,--build-id=none")
            .arg("-C")
            .arg("link-arg=-Wl,-z,noexecstack")
            .arg("-C")
            .arg("link-arg=-Wl,-s");
        if dest_name == "varde.elf" {
            cmd.arg("-C")
                .arg(format!("link-arg=-Wl,-z,stack-size={APP_STACK}"));
        }
    } else {
        if dest_name == "varde.elf" {
            cmd.arg("-C")
                .arg(format!("link-arg=-zstack-size={APP_STACK}"));
        }
        cmd.arg("-C")
            .arg("link-arg=-pie")
            .arg("-C")
            .arg("link-arg=--no-dynamic-linker")
            .arg("-C")
            .arg("link-arg=-e")
            .arg("-C")
            .arg("link-arg=_start");
    }
    cmd.arg("-o")
        .arg(&dest)
        .arg("-L")
        .arg(format!("dependency={}", out_dir.display()));
    for dir in dep_dirs {
        cmd.arg("-L").arg(format!("dependency={}", dir.display()));
    }
    for (name, path) in externs {
        cmd.arg("--extern").arg(format!("{name}={path}"));
    }
    cmd.arg(src);
    run(cmd, dest_name);
    println!("cargo:rerun-if-changed={}", src.display());
    dest
}

/// Builds `zelqa-net` and its reviewed crypto dependencies for the user target
/// with a nested cargo invocation (raw rustc cannot resolve the crate graph).
/// Returns the rlib path and the dependency directory to search with `-L`.
fn build_nettest_net(root: &Path, target: &str) -> (PathBuf, Vec<PathBuf>) {
    let target_dir = root.join("target").join("nettest-deps");
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()));
    cmd.current_dir(root)
        .args([
            "build",
            "--quiet",
            "--package",
            "zelqa-net",
            "--lib",
            "--release",
            "--target",
            target,
        ])
        .arg("--target-dir")
        .arg(&target_dir)
        .env("CARGO_PROFILE_RELEASE_LTO", "false")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16");
    run(cmd, &format!("cargo build zelqa-net for {target}"));
    let release = target_dir.join(target).join("release");
    // Proc macros are built for the host and live in the target dir root's deps.
    (
        release.join("libzelqa_net.rlib"),
        vec![
            release.join("deps"),
            target_dir.join("release").join("deps"),
        ],
    )
}

/// Builds `zelqa-desktop` and its crates (two of them have build scripts) for
/// the user target with a nested cargo invocation.
fn build_desktop_deps(root: &Path, target: &str) -> (PathBuf, PathBuf, Vec<PathBuf>) {
    let target_dir = root.join("target").join("desktop-deps");
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()));
    cmd.current_dir(root)
        .args([
            "build",
            "--quiet",
            "--package",
            "zelqa-desktop",
            "--package",
            "zelqa-gfx",
            "--package",
            "zelqa-varde",
            "--package",
            "zelqa-design",
            "--package",
            "zelqa-fetch",
            "--package",
            "zelqa-wpa",
            "--lib",
            "--release",
            "--target",
            target,
        ])
        .arg("--target-dir")
        .arg(&target_dir)
        .env("CARGO_PROFILE_RELEASE_LTO", "false")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16");
    run(cmd, &format!("cargo build zelqa-desktop for {target}"));
    let release = target_dir.join(target).join("release");
    for input in [
        "crates/zelqa-browser",
        "crates/zelqa-design",
        "crates/zelqa-desktop",
        "crates/zelqa-experience",
        "crates/zelqa-fetch",
        "crates/zelqa-js",
        "crates/zelqa-konto",
        "crates/zelqa-net",
        "crates/zelqa-font",
        "crates/zelqa-gfx",
        "crates/zelqa-jpeg",
        "crates/zelqa-look",
        "assets/brand",
        "assets/icons",
        "assets/wallpaper",
        "crates/zelqa-page",
        "crates/zelqa-pictures",
        "crates/zelqa-png",
        "crates/zelqa-search",
        "crates/zelqa-shell",
        "crates/zelqa-ui",
        "crates/zelqa-varde",
        // Programs of more files than their main one.
        "userland/xhci",
        "userland/iwlwifi",
        "crates/zelqa-wifi",
        "crates/zelqa-wpa",
        "third_party/varde",
        "design",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(input).display());
    }
    (
        release.join("libzelqa_desktop.rlib"),
        release.join("libzelqa_gfx.rlib"),
        vec![
            release.join("deps"),
            target_dir.join("release").join("deps"),
        ],
    )
}

/// Builds a library with its reviewed sha2 dependencies (`zelqa-update`, `zelqa-store`)
/// for the user target with a nested cargo invocation (raw rustc cannot resolve the
/// graph). Returns the rlib path and the dependency directories to search with `-L`.
fn build_with_cargo(root: &Path, target: &str, package: &str) -> (PathBuf, Vec<PathBuf>) {
    let target_dir = root.join("target").join(format!("{package}-deps"));
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()));
    cmd.current_dir(root)
        .args([
            "build",
            "--quiet",
            "--package",
            package,
            "--lib",
            "--release",
            "--target",
            target,
        ])
        .arg("--target-dir")
        .arg(&target_dir)
        .env("CARGO_PROFILE_RELEASE_LTO", "false")
        .env("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16");
    run(cmd, &format!("cargo build {package} for {target}"));
    let release = target_dir.join(target).join("release");
    (
        release.join(format!("lib{}.rlib", package.replace('-', "_"))),
        vec![
            release.join("deps"),
            target_dir.join("release").join("deps"),
        ],
    )
}

fn c_toolchain(target: &str) -> String {
    if target.starts_with("aarch64") {
        std::env::var("ZELQA_CROSS_CC").unwrap_or_else(|_| "aarch64-linux-gnu-gcc-13".to_string())
    } else {
        std::env::var("ZELQA_HOST_CC").unwrap_or_else(|_| "gcc".to_string())
    }
}

fn build_c_program(
    target: &str,
    manifest: &Path,
    out_dir: &Path,
    shim: &Path,
    program: &str,
    main_src: &Path,
) -> PathBuf {
    let cc = c_toolchain(target);
    let libc = manifest.join("../userland/libc");
    let include = libc.join("include");
    let sources = [
        (
            "start",
            if target.starts_with("aarch64") {
                libc.join("src/start_aarch64.S")
            } else {
                libc.join("src/start_x86_64.S")
            },
        ),
        (
            "syscall_arch",
            if target.starts_with("aarch64") {
                libc.join("src/aarch64/syscall.S")
            } else {
                libc.join("src/x86_64/syscall.S")
            },
        ),
        ("crt", libc.join("src/crt.c")),
        ("syscall", libc.join("src/syscall.c")),
        ("posix", libc.join("src/posix.c")),
        ("stdio", libc.join("src/stdio.c")),
        ("stdlib", libc.join("src/stdlib.c")),
        ("ctype", libc.join("src/ctype.c")),
        ("string", libc.join("src/string.c")),
        ("malloc", libc.join("src/malloc.c")),
        ("main", main_src.to_path_buf()),
    ];
    let mut objs = Vec::new();
    for (source, src) in &sources {
        println!("cargo:rerun-if-changed={}", src.display());
        let obj = out_dir.join(format!("{program}_{source}.o"));
        let mut cmd = Command::new(&cc);
        cmd.arg("-c")
            .arg("-ffreestanding")
            .arg("-fno-builtin")
            .arg("-fno-stack-protector")
            .arg("-fno-asynchronous-unwind-tables")
            .arg("-fno-unwind-tables")
            .arg("-fPIE")
            .arg("-O2")
            .arg("-Wall")
            .arg("-Wextra")
            .arg("-Werror")
            .arg("-nostdinc")
            .arg("-I")
            .arg(&include)
            .arg("-o")
            .arg(&obj)
            .arg(src);
        run(cmd, &format!("compile {program} {source}"));
        objs.push(obj);
    }
    println!("cargo:rerun-if-changed={}", include.display());
    println!(
        "cargo:rerun-if-changed={}",
        libc.join("src/alloc_shim.rs").display()
    );
    println!("cargo:rerun-if-env-changed=ZELQA_CROSS_CC");
    println!("cargo:rerun-if-env-changed=ZELQA_HOST_CC");
    let dest = out_dir.join(format!("{program}.elf"));
    let mut cmd = Command::new(&cc);
    cmd.arg("-nostdlib")
        .arg("-pie")
        .arg("-Wl,-e,_start")
        .arg("-Wl,--no-dynamic-linker")
        .arg("-Wl,--build-id=none")
        .arg("-Wl,-z,noexecstack")
        .arg("-Wl,-s")
        .arg("-o")
        .arg(&dest);
    for obj in &objs {
        cmd.arg(obj);
    }
    cmd.arg(shim);
    run(cmd, &format!("link {program}"));
    dest
}

fn main() {
    let target = std::env::var("TARGET").expect("TARGET");
    if !target.contains("unknown-none") {
        return;
    }
    println!("cargo:rerun-if-changed=build.rs");
    // Every file of every program and library built here, also those beside the main
    // one: a change that is not noticed leaves the old program in the image.
    println!("cargo:rerun-if-changed=../userland");
    println!("cargo:rerun-if-changed=../crates");
    // The sounds are built into the audio service.
    println!("cargo:rerun-if-changed=../assets/sounds");
    println!("cargo:rerun-if-changed=../assets/apps/permissions.txt");
    // The Varde apps are built into `varde.elf`.
    for app in [
        "kalkulator",
        "filer",
        "innstillinger",
        "editor",
        "bilder",
        "terminal",
        "system",
        "nett",
    ] {
        println!("cargo:rerun-if-changed=../apps/{app}/{app}.zel");
    }
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf();
    let root = manifest.join("..");

    // The kernel is soft-float so it cannot clobber user SIMD. The user programs
    // are built for the hard-float AArch64 target so the FP test can use scalar SIMD.
    let user_target = if target.starts_with("aarch64") {
        "aarch64-unknown-none"
    } else {
        target.as_str()
    };

    // The M4 test ELF stays exactly as it was.
    let old_user = out_dir.join("userland.elf");
    let old_src = root.join("userland/src/main.rs");
    println!("cargo:rerun-if-changed={}", old_src.display());
    let mut cmd = Command::new(rustc_bin());
    rustc_common(&mut cmd, user_target);
    cmd.arg("--crate-name=zelqa_userland")
        .arg("--crate-type=bin")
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
        .arg(&old_user)
        .arg(&old_src);
    run(cmd, "rustc userland.elf");

    // Bootstrap rlibs for the M6 user programs (D84).
    let alloc_src = root.join("crates/zelqa-alloc/src/lib.rs");
    let sched_src = root.join("crates/zelqa-sched/src/lib.rs");
    let manifest_src = root.join("crates/zelqa-manifest/src/lib.rs");
    let rt_src = root.join("userland/rt/src/lib.rs");
    let alloc_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_alloc",
        &alloc_src,
        &[],
    );
    let sched_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_sched",
        &sched_src,
        &[],
    );
    let manifest_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_manifest",
        &manifest_src,
        &[],
    );
    let alloc_extern = ("zelqa_alloc", alloc_rlib.to_string_lossy().into_owned());
    let rt_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_rt",
        &rt_src,
        std::slice::from_ref(&alloc_extern),
    );
    let rt_extern = ("zelqa_rt", rt_rlib.to_string_lossy().into_owned());
    let sched_extern = ("zelqa_sched", sched_rlib.to_string_lossy().into_owned());
    let manifest_extern = (
        "zelqa_manifest",
        manifest_rlib.to_string_lossy().into_owned(),
    );
    let pci_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_pci",
        &root.join("crates/zelqa-pci/src/lib.rs"),
        &[],
    );
    let virtio_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_virtio",
        &root.join("crates/zelqa-virtio/src/lib.rs"),
        &[],
    );
    let pci_extern = ("zelqa_pci", pci_rlib.to_string_lossy().into_owned());
    let virtio_extern = ("zelqa_virtio", virtio_rlib.to_string_lossy().into_owned());
    let virtio_pci_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_virtio_pci",
        &root.join("userland/virtio-pci/main.rs"),
        &[rt_extern.clone(), pci_extern.clone(), virtio_extern.clone()],
    );
    let virtio_pci_extern = (
        "zelqa_virtio_pci",
        virtio_pci_rlib.to_string_lossy().into_owned(),
    );
    let fs_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_fs",
        &root.join("crates/zelqa-fs/src/lib.rs"),
        &[],
    );
    let fs_extern = ("zelqa_fs", fs_rlib.to_string_lossy().into_owned());
    let (update_rlib, update_deps) = build_with_cargo(&root, user_target, "zelqa-update");
    let update_extern = ("zelqa_update", update_rlib.to_string_lossy().into_owned());
    let input_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_input",
        &root.join("crates/zelqa-input/src/lib.rs"),
        &[],
    );
    let input_extern = ("zelqa_input", input_rlib.to_string_lossy().into_owned());
    let wifi_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_wifi",
        &root.join("crates/zelqa-wifi/src/lib.rs"),
        &[],
    );
    let wifi_extern = ("zelqa_wifi", wifi_rlib.to_string_lossy().into_owned());
    let i2c_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_i2c",
        &root.join("crates/zelqa-i2c/src/lib.rs"),
        &[],
    );
    let i2c_extern = ("zelqa_i2c", i2c_rlib.to_string_lossy().into_owned());
    let shell_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_shell",
        &root.join("crates/zelqa-shell/src/lib.rs"),
        &[],
    );
    let shell_extern = ("zelqa_shell", shell_rlib.to_string_lossy().into_owned());
    println!("cargo:rerun-if-changed=../crates/zelqa-shell/src");
    let audio_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_audio",
        &root.join("crates/zelqa-audio/src/lib.rs"),
        &[],
    );
    let audio_extern = ("zelqa_audio", audio_rlib.to_string_lossy().into_owned());

    // C allocator shim: a static library with the C ABI for zelqa-alloc.
    let shim_src = root.join("userland/libc/src/alloc_shim.rs");
    println!("cargo:rerun-if-changed={}", shim_src.display());
    let shim = out_dir.join("libzelqa_alloc_shim.a");
    let mut cmd = Command::new(rustc_bin());
    rustc_common(&mut cmd, user_target);
    cmd.arg("--crate-name=zelqa_alloc_shim")
        .arg("--crate-type=staticlib")
        .arg("-C")
        .arg("relocation-model=pie")
        .arg("-o")
        .arg(&shim)
        .arg("-L")
        .arg(format!("dependency={}", out_dir.display()))
        .arg("--extern")
        .arg(format!("zelqa_alloc={}", alloc_rlib.display()))
        .arg(&shim_src);
    run(cmd, "rustc alloc shim");

    // M6 Rust programs and the C program.
    let rustprog = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/rustprog/main.rs"),
        "rustprog.elf",
        std::slice::from_ref(&rt_extern),
    );
    let hearth = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/hearth/main.rs"),
        "hearth.elf",
        &[
            rt_extern.clone(),
            sched_extern.clone(),
            manifest_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
            fs_extern.clone(),
            update_extern.clone(),
        ],
        &update_deps,
    );
    let service = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/service/main.rs"),
        "service.elf",
        std::slice::from_ref(&rt_extern),
    );
    let virtio_blk = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/virtio-blk/main.rs"),
        "virtio-blk.elf",
        &[
            rt_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
            fs_extern.clone(),
            update_extern.clone(),
        ],
        &update_deps,
    );
    let (store_rlib, store_deps) = build_with_cargo(&root, user_target, "zelqa-store");
    let store_extern = ("zelqa_store", store_rlib.to_string_lossy().into_owned());
    let keeper = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/keeper/main.rs"),
        "keeper.elf",
        &[
            rt_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
            fs_extern.clone(),
            store_extern,
        ],
        &store_deps,
    );
    let installer = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/installer/main.rs"),
        "installer.elf",
        &[
            rt_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
            fs_extern.clone(),
            update_extern.clone(),
        ],
        &update_deps,
    );
    let updater = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/updater/main.rs"),
        "updater.elf",
        &[
            rt_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
            fs_extern.clone(),
            update_extern.clone(),
        ],
        &update_deps,
    );
    let virtio_net = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/virtio-net/main.rs"),
        "virtio-net.elf",
        &[
            rt_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
        ],
    );
    let virtio_gpu = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/virtio-gpu/main.rs"),
        "virtio-gpu.elf",
        &[
            rt_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
        ],
    );
    let virtio_input = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/virtio-input/main.rs"),
        "virtio-input.elf",
        &[
            rt_extern.clone(),
            virtio_extern.clone(),
            virtio_pci_extern.clone(),
            input_extern.clone(),
        ],
    );
    let ps2 = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/ps2/main.rs"),
        "ps2.elf",
        &[rt_extern.clone(), input_extern.clone()],
    );
    let touchpad = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/touchpad/main.rs"),
        "touchpad.elf",
        &[rt_extern.clone(), input_extern.clone(), i2c_extern.clone()],
    );
    let xhci = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/xhci/main.rs"),
        "xhci.elf",
        &[rt_extern.clone(), input_extern.clone()],
    );
    let nvme = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/nvme/main.rs"),
        "nvme.elf",
        std::slice::from_ref(&rt_extern),
    );
    let ahci = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/ahci/main.rs"),
        "ahci.elf",
        std::slice::from_ref(&rt_extern),
    );
    let e1000e = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/e1000e/main.rs"),
        "e1000e.elf",
        std::slice::from_ref(&rt_extern),
    );
    let hda = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/hda/main.rs"),
        "hda.elf",
        &[rt_extern.clone(), audio_extern.clone()],
    );
    let audio_service = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/audio/main.rs"),
        "audio.elf",
        &[rt_extern.clone(), audio_extern.clone()],
    );
    let audiotest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/audiotest/main.rs"),
        "audiotest.elf",
        std::slice::from_ref(&rt_extern),
    );
    let shell = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/shell/main.rs"),
        "shell.elf",
        &[rt_extern.clone(), shell_extern.clone()],
    );
    let apptest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/apptest/main.rs"),
        "apptest.elf",
        &[rt_extern.clone(), sched_extern.clone()],
    );
    let rngtest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/rngtest/main.rs"),
        "rngtest.elf",
        std::slice::from_ref(&rt_extern),
    );
    let aslrtest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/aslrtest/main.rs"),
        "aslrtest.elf",
        std::slice::from_ref(&rt_extern),
    );
    let wxtest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/wxtest/main.rs"),
        "wxtest.elf",
        std::slice::from_ref(&rt_extern),
    );
    let security = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/security/main.rs"),
        "security.elf",
        std::slice::from_ref(&rt_extern),
    );
    let systemtest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/systemtest/main.rs"),
        "systemtest.elf",
        std::slice::from_ref(&rt_extern),
    );
    let uninstall = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/uninstall/main.rs"),
        "uninstall.elf",
        std::slice::from_ref(&rt_extern),
    );
    let displaytest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/displaytest/main.rs"),
        "displaytest.elf",
        std::slice::from_ref(&rt_extern),
    );
    let (desktop_rlib, gfx_rlib, desktop_deps) = build_desktop_deps(&root, user_target);
    let window_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_window",
        &root.join("crates/zelqa-window/src/lib.rs"),
        &[],
    );
    let window_extern = ("zelqa_window", window_rlib.to_string_lossy().into_owned());
    let library = |name: &str| {
        let path = desktop_rlib.with_file_name(format!("lib{name}.rlib"));
        path.to_string_lossy().into_owned()
    };
    let iwlwifi = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/iwlwifi/main.rs"),
        "iwlwifi.elf",
        &[
            rt_extern.clone(),
            wifi_extern.clone(),
            ("zelqa_wpa", library("zelqa_wpa")),
        ],
        &desktop_deps,
    );
    let varde_app = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/varde/main.rs"),
        "varde.elf",
        &[
            rt_extern.clone(),
            ("zelqa_varde", library("zelqa_varde")),
            ("zelqa_fetch", library("zelqa_fetch")),
            ("zelqa_design", library("zelqa_design")),
            ("zelqa_gfx", gfx_rlib.to_string_lossy().into_owned()),
            window_extern.clone(),
        ],
        &desktop_deps,
    );
    println!("cargo:rerun-if-changed={}", root.join("apps").display());
    // The whole folder: `main.rs` has modules beside it.
    println!(
        "cargo:rerun-if-changed={}",
        root.join("userland/varde").display()
    );
    let display = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/display/main.rs"),
        "display.elf",
        &[
            rt_extern.clone(),
            ("zelqa_desktop", desktop_rlib.to_string_lossy().into_owned()),
            ("zelqa_gfx", gfx_rlib.to_string_lossy().into_owned()),
            input_extern.clone(),
            window_extern.clone(),
            wifi_extern.clone(),
        ],
        &desktop_deps,
    );
    for file in ["apps.rs", "sound.rs", "wifi.rs"] {
        let path = root.join("userland/display").join(file);
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let roomtest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/roomtest/main.rs"),
        "roomtest.elf",
        std::slice::from_ref(&rt_extern),
    );
    let sysfuzz = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/sysfuzz/main.rs"),
        "sysfuzz.elf",
        std::slice::from_ref(&rt_extern),
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("crates/zelqa-package").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("xtask/testdata/package-signing.key").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("crates/zelqa-net").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("xtask/testdata/tls-cert.der").display()
    );
    let (net_rlib, net_deps) = build_nettest_net(&root, user_target);
    let net_extern = ("zelqa_net", net_rlib.to_string_lossy().into_owned());
    let nettest = build_bin_with_deps(
        user_target,
        &out_dir,
        &root.join("userland/nettest/main.rs"),
        "nettest.elf",
        &[rt_extern.clone(), net_extern],
        &net_deps,
    );
    let cprog = build_c_program(
        user_target,
        &manifest,
        &out_dir,
        &shim,
        "cprog",
        &root.join("userland/cprog/main.c"),
    );
    let posixprog = build_c_program(
        user_target,
        &manifest,
        &out_dir,
        &shim,
        "posixprog",
        &root.join("userland/posixprog/main.c"),
    );
    // M19 T3: build the app templates through the public SDK drivers.
    let sdk_arch = if target.starts_with("aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    let sdk_cc = root.join("sdk/zelqa-cc");
    let sdk_rs = root.join("sdk/zelqa-rs");
    let sdk_app_c = out_dir.join("sdkapp.elf");
    let sdk_app_rs = out_dir.join("sdkapp-rs.elf");
    for path in [
        sdk_cc.clone(),
        sdk_rs.clone(),
        root.join("templates/app/main.c"),
        root.join("templates/app/main.rs"),
        root.join("userland/wasmtest/main.rs"),
    ] {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let mut cmd = Command::new("bash");
    cmd.arg(&sdk_cc)
        .arg("--arch")
        .arg(sdk_arch)
        .arg("-o")
        .arg(&sdk_app_c)
        .arg(root.join("templates/app/main.c"));
    run(cmd, "sdk template C");
    let mut cmd = Command::new("bash");
    cmd.arg(&sdk_rs)
        .arg("--arch")
        .arg(sdk_arch)
        .arg("-o")
        .arg(&sdk_app_rs)
        .arg(root.join("templates/app/main.rs"));
    run(cmd, "sdk template Rust");

    // M19 T7: build the three ported sbase programs with sdk/zelqa-cc.
    let port_common = [
        root.join("ports/sbase/libutil/concat.c"),
        root.join("ports/sbase/libutil/writeall.c"),
        root.join("ports/sbase/libutil/eprintf.c"),
        root.join("ports/sbase/libutil/fshut.c"),
        root.join("ports/sbase/libutil/strtonum.c"),
        root.join("ports/sbase/libutil/ealloc.c"),
    ];
    let port_srcs = [
        ("cat", root.join("ports/sbase/cat.c")),
        ("head", root.join("ports/sbase/head.c")),
        ("uniq", root.join("ports/sbase/uniq.c")),
    ];
    for path in [
        root.join("ports/sbase/util.h"),
        root.join("ports/sbase/arg.h"),
        root.join("ports/sbase/text.h"),
    ]
    .iter()
    .chain(port_common.iter())
    {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let mut port_elfs = Vec::new();
    for (name, src) in &port_srcs {
        println!("cargo:rerun-if-changed={}", src.display());
        let dest = out_dir.join(format!("ports-{name}.elf"));
        let mut cmd = Command::new("bash");
        cmd.arg(&sdk_cc)
            .arg("--arch")
            .arg(sdk_arch)
            .arg("-o")
            .arg(&dest)
            .arg(src);
        for common in &port_common {
            cmd.arg(common);
        }
        run(cmd, &format!("sdk port {name}"));
        port_elfs.push(dest);
    }
    let portstest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/portstest/main.rs"),
        "portstest.elf",
        std::slice::from_ref(&rt_extern),
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("userland/portstest/main.rs").display()
    );

    // M19 T5: build zelqa-wasm as a no_std+alloc rlib and the guest WASI host.
    let wasm_src = root.join("crates/zelqa-wasm/src");
    let wasm_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "zelqa_wasm",
        &wasm_src.join("lib.rs"),
        &[],
    );
    let wasm_extern = ("zelqa_wasm", wasm_rlib.to_string_lossy().into_owned());
    let wasmtest = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/wasmtest/main.rs"),
        "wasmtest.elf",
        &[rt_extern.clone(), wasm_extern],
    );
    for name in [
        "lib.rs",
        "decode.rs",
        "error.rs",
        "instr.rs",
        "module.rs",
        "runtime.rs",
        "types.rs",
        "validate.rs",
        "wasi.rs",
    ] {
        println!("cargo:rerun-if-changed={}", wasm_src.join(name).display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        root.join("assets/wasm/build.py").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("assets/wasm/wasi-demo.wasm").display()
    );

    // The initrd embedded in the kernel image.
    let read = |p: &Path| std::fs::read(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
    let hearth_bytes = read(&hearth);
    let c_bytes = read(&cprog);
    let posix_bytes = read(&posixprog);
    let sdkapp_bytes = read(&sdk_app_c);
    let wasmtest_bytes = read(&wasmtest);
    let wasm_demo_bytes = read(&root.join("assets/wasm/wasi-demo.wasm"));
    let port_cat_bytes = read(&port_elfs[0]);
    let port_head_bytes = read(&port_elfs[1]);
    let port_uniq_bytes = read(&port_elfs[2]);
    let portstest_bytes = read(&portstest);
    let rust_bytes = read(&rustprog);
    let service_bytes = read(&service);
    let virtio_blk_bytes = read(&virtio_blk);
    let keeper_bytes = read(&keeper);
    let installer_bytes = read(&installer);
    let updater_bytes = read(&updater);
    let virtio_net_bytes = read(&virtio_net);
    let virtio_gpu_bytes = read(&virtio_gpu);
    let virtio_input_bytes = read(&virtio_input);
    let xhci_bytes = read(&xhci);
    let ps2_bytes = read(&ps2);
    let touchpad_bytes = read(&touchpad);
    let nvme_bytes = read(&nvme);
    let ahci_bytes = read(&ahci);
    let iwlwifi_bytes = read(&iwlwifi);
    let e1000e_bytes = read(&e1000e);
    let hda_bytes = read(&hda);
    let audio_bytes = read(&audio_service);
    let audiotest_bytes = read(&audiotest);
    let demo_wav_bytes = read(&root.join("assets/wav/zelqa-demo.wav"));
    let shell_bytes = read(&shell);
    let apptest_bytes = read(&apptest);
    let rngtest_bytes = read(&rngtest);
    let aslrtest_bytes = read(&aslrtest);
    let wxtest_bytes = read(&wxtest);
    let security_bytes = read(&security);
    let systemtest_bytes = read(&systemtest);
    let uninstall_bytes = read(&uninstall);
    let roomtest_bytes = read(&roomtest);
    let display_bytes = read(&display);
    let varde_bytes = read(&varde_app);
    let displaytest_bytes = read(&displaytest);
    let sysfuzz_bytes = read(&sysfuzz);
    let nettest_bytes = read(&nettest);

    // M14 T3: signed test application packages. The limited app may read only
    // `/notes/public.txt` and write `/notes/out.txt`; the trusted app adds
    // UDP/TCP sockets, device 1af4:1001 and the registry name `echo`; the
    // spinner has no permissions and is used for `SYS_APP_STOP`. `bad-sig` is
    // signed with a different key, `unsigned` carries an all-zero signature and
    // `tampered` has one ELF byte flipped after signing.
    let seed: [u8; 32] = read(&root.join("xtask/testdata/package-signing.key"))
        .try_into()
        .expect("package-signing.key must be 32 bytes");
    let sign = |name: &str, perms: &[&str], key: &[u8; 32]| -> Vec<u8> {
        let digest = zelqa_package::sha256(&apptest_bytes);
        let manifest = zelqa_package::render_manifest(name, "1.0.0", "app.elf", &digest, perms);
        zelqa_package::sign_package(zelqa_package::TEST_KEY_ID, &manifest, &apptest_bytes, key)
            .expect("sign test app package")
    };
    // M20 T7: the installed packages' manifest rights come from one shared
    // file that the desktop access view also reads.
    let permissions_text = std::fs::read_to_string(root.join("assets/apps/permissions.txt"))
        .expect("assets/apps/permissions.txt");
    let mut app_specs: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in permissions_text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (app, right) = line.split_once('|').unwrap_or((line, ""));
        let index = match app_specs.iter().position(|(name, _)| *name == app) {
            Some(index) => index,
            None => {
                app_specs.push((app, Vec::new()));
                app_specs.len() - 1
            }
        };
        if !right.is_empty() {
            app_specs[index].1.push(right);
        }
    }
    let sign_named = |name: &str| -> Vec<u8> {
        let perms = app_specs
            .iter()
            .find(|(app, _)| *app == name)
            .map(|(_, perms)| perms.as_slice())
            .expect("installed app permissions");
        sign(name, perms, &seed)
    };
    let limited_pkg = sign_named("zelqa.limited");
    let trusted_pkg = sign_named("zelqa.trusted");
    let spinner_pkg = sign_named("zelqa.spinner");
    let bad_sig_pkg = sign("zelqa.badsig", &[], &[0x5a; 32]);
    let mut unsigned_pkg = {
        let digest = zelqa_package::sha256(&apptest_bytes);
        let manifest =
            zelqa_package::render_manifest("zelqa.unsigned", "1.0.0", "app.elf", &digest, &[]);
        zelqa_package::assemble(
            zelqa_package::TEST_KEY_ID,
            &manifest,
            &apptest_bytes,
            [0u8; 64],
        )
        .expect("assemble unsigned test package")
    };
    unsigned_pkg[0] ^= 0; // keep the all-zero signature; parsing succeeds, verification fails
    let mut tampered_pkg = sign("zelqa.tampered", &[], &seed);
    if let Some(last) = tampered_pkg.last_mut() {
        *last ^= 0xff;
    }
    let unix_script_bytes = read(&root.join("userland/shell/script.sh"));
    let manifest_bytes =
        b"# Hello demo service\nname = hello\nprogram = services/hello.elf\nrestart = always\n";
    let block_manifest_bytes = b"# Virtio block driver\nname = virtio-blk\nprogram = drivers/virtio-blk.elf\nkind = driver\nmatch = 1af4:1001\nrestart = always\n";
    let net_manifest_bytes = b"# Virtio net driver\nname = virtio-net\nprogram = drivers/virtio-net.elf\nkind = driver\nmatch = 1af4:1000\nrestart = always\nboot = normal\n";
    let gpu_manifest_bytes = b"# Virtio gpu driver\nname = virtio-gpu\nprogram = drivers/virtio-gpu.elf\nkind = driver\nmatch = 1af4:1050\nrestart = always\n";
    let input_manifest_bytes = b"# Virtio input driver\nname = virtio-input\nprogram = drivers/virtio-input.elf\nkind = driver\nmatch = 1af4:1052\nrestart = always\n";
    let xhci_manifest_bytes = b"# xHCI USB controller driver\nname = xhci\nprogram = drivers/xhci.elf\nkind = driver\nmatch = class:0c0330\nrestart = always\nboot = normal\n";
    let nvme_manifest_bytes = b"# NVMe controller driver\nname = nvme\nprogram = drivers/nvme.elf\nkind = driver\nmatch = 1b36:0010\nrestart = always\n";
    let ahci_manifest_bytes = b"# AHCI controller driver\nname = ahci\nprogram = drivers/ahci.elf\nkind = driver\nmatch = 8086:2922\nrestart = always\n";
    let e1000e_manifest_bytes = b"# e1000e network driver\nname = e1000e\nprogram = drivers/e1000e.elf\nkind = driver\nmatch = 8086:10d3\nrestart = always\nboot = normal\n";
    let iwlwifi_manifest_bytes = b"# Intel Wi-Fi driver\nname = iwlwifi\nprogram = drivers/iwlwifi.elf\nkind = driver\nmatch = 8086:7740\nrestart = always\nboot = normal\n";
    let hda_manifest_bytes = b"# HD Audio controller driver\nname = hda\nprogram = drivers/hda.elf\nkind = driver\nmatch = 8086:2668\nrestart = always\nboot = normal\n";
    let audio_manifest_bytes = b"# Audio service\nname = audio\nprogram = services/audio.elf\nkind = service\nrestart = always\nboot = normal\n";
    let mut b = zelqa_initrd::Builder::new();
    b.add("system/hearth.elf", &hearth_bytes)
        .expect("hearth name");
    b.add("programs/hello-c.elf", &c_bytes).expect("c name");
    b.add("programs/posixprog.elf", &posix_bytes)
        .expect("posix name");
    b.add("programs/sdkapp.elf", &sdkapp_bytes)
        .expect("sdk app name");
    b.add("system/wasmtest.elf", &wasmtest_bytes)
        .expect("wasmtest name");
    b.add("wasm/wasi-demo.wasm", &wasm_demo_bytes)
        .expect("wasi demo name");
    b.add("system/portstest.elf", &portstest_bytes)
        .expect("portstest name");
    b.add("ports/cat.elf", &port_cat_bytes)
        .expect("cat port name");
    b.add("ports/head.elf", &port_head_bytes)
        .expect("head port name");
    b.add("ports/uniq.elf", &port_uniq_bytes)
        .expect("uniq port name");
    b.add("programs/hello-rust.elf", &rust_bytes)
        .expect("rust name");
    b.add("services/hello.elf", &service_bytes)
        .expect("service name");
    b.add("services/hello.manifest", manifest_bytes)
        .expect("manifest name");
    // A service, not a driver: it takes only a disk that carries ZELQA's mark.
    let keeper_manifest_bytes = b"# Keeps /home on ZELQA's data disk\nname = keeper\nprogram = services/keeper.elf\nrestart = always\nboot = normal\n";
    b.add("services/keeper.elf", &keeper_bytes)
        .expect("keeper name");
    b.add("services/keeper.manifest", keeper_manifest_bytes)
        .expect("keeper manifest name");
    b.add("drivers/virtio-blk.elf", &virtio_blk_bytes)
        .expect("virtio-blk name");
    b.add("drivers/virtio-blk.manifest", block_manifest_bytes)
        .expect("virtio-blk manifest name");
    b.add("drivers/virtio-net.elf", &virtio_net_bytes)
        .expect("virtio-net name");
    b.add("drivers/virtio-net.manifest", net_manifest_bytes)
        .expect("virtio-net manifest name");
    b.add("drivers/virtio-gpu.elf", &virtio_gpu_bytes)
        .expect("virtio-gpu name");
    b.add("drivers/virtio-gpu.manifest", gpu_manifest_bytes)
        .expect("virtio-gpu manifest name");
    b.add("drivers/virtio-input.elf", &virtio_input_bytes)
        .expect("virtio-input name");
    b.add("drivers/virtio-input.manifest", input_manifest_bytes)
        .expect("virtio-input manifest name");
    // A service, not a driver: it looks for the controller itself, and writes to no disk.
    let ps2_manifest_bytes = b"# The keyboard and pointer built into a PC\nname = ps2\nprogram = services/ps2.elf\nrestart = always\nboot = normal\n";
    b.add("services/ps2.elf", &ps2_bytes).expect("ps2 name");
    b.add("services/ps2.manifest", ps2_manifest_bytes)
        .expect("ps2 manifest name");
    let touchpad_manifest_bytes = b"# The touchpad of a laptop, on an I2C bus\nname = touchpad\nprogram = services/touchpad.elf\nrestart = always\nboot = normal\n";
    b.add("services/touchpad.elf", &touchpad_bytes)
        .expect("touchpad name");
    b.add("services/touchpad.manifest", touchpad_manifest_bytes)
        .expect("touchpad manifest name");
    b.add("drivers/xhci.elf", &xhci_bytes).expect("xhci name");
    b.add("drivers/xhci.manifest", xhci_manifest_bytes)
        .expect("xhci manifest name");
    b.add("drivers/nvme.elf", &nvme_bytes).expect("nvme name");
    b.add("drivers/nvme.manifest", nvme_manifest_bytes)
        .expect("nvme manifest name");
    b.add("drivers/ahci.elf", &ahci_bytes).expect("ahci name");
    b.add("drivers/ahci.manifest", ahci_manifest_bytes)
        .expect("ahci manifest name");
    b.add("drivers/iwlwifi.elf", &iwlwifi_bytes)
        .expect("iwlwifi name");
    b.add("drivers/iwlwifi.manifest", iwlwifi_manifest_bytes)
        .expect("iwlwifi manifest name");
    b.add("drivers/e1000e.elf", &e1000e_bytes)
        .expect("e1000e name");
    b.add("drivers/e1000e.manifest", e1000e_manifest_bytes)
        .expect("e1000e manifest name");
    b.add("drivers/hda.elf", &hda_bytes).expect("hda name");
    b.add("drivers/hda.manifest", hda_manifest_bytes)
        .expect("hda manifest name");
    b.add("services/audio.elf", &audio_bytes)
        .expect("audio service name");
    b.add("services/audio.manifest", audio_manifest_bytes)
        .expect("audio manifest name");
    b.add("programs/audiotest.elf", &audiotest_bytes)
        .expect("audiotest name");
    b.add("media/zelqa-demo.wav", &demo_wav_bytes)
        .expect("demo wav name");
    b.add("system/shell.elf", &shell_bytes).expect("shell name");
    b.add("system/apptest.elf", &apptest_bytes)
        .expect("apptest name");
    b.add("system/rngtest.elf", &rngtest_bytes)
        .expect("rngtest name");
    b.add("system/aslrtest.elf", &aslrtest_bytes)
        .expect("aslrtest name");
    b.add("system/wxtest.elf", &wxtest_bytes)
        .expect("wxtest name");
    b.add("system/security.elf", &security_bytes)
        .expect("security name");
    b.add("system/systemtest.elf", &systemtest_bytes)
        .expect("systemtest name");
    b.add("system/uninstall.elf", &uninstall_bytes)
        .expect("uninstall name");
    b.add("varde.elf", &varde_bytes).expect("varde name");
    b.add("services/display.elf", &display_bytes)
        .expect("display name");
    b.add(
        "services/display.manifest",
        b"# Desktop\nname = display\nprogram = services/display.elf\nkind = service\nrestart = always\ngrant = screen\nboot = normal\n",
    )
    .expect("display manifest name");
    b.add("system/displaytest.elf", &displaytest_bytes)
        .expect("displaytest name");
    b.add("system/roomtest.elf", &roomtest_bytes)
        .expect("roomtest name");
    b.add("system/installer.elf", &installer_bytes)
        .expect("installer name");
    b.add("system/updater.elf", &updater_bytes)
        .expect("updater name");
    b.add("system/sysfuzz.elf", &sysfuzz_bytes)
        .expect("sysfuzz name");
    b.add("apps/limited.zelqapk", &limited_pkg)
        .expect("limited package name");
    b.add("apps/trusted.zelqapk", &trusted_pkg)
        .expect("trusted package name");
    b.add("apps/spinner.zelqapk", &spinner_pkg)
        .expect("spinner package name");
    b.add("apps/bad-sig.zelqapk", &bad_sig_pkg)
        .expect("bad signature package name");
    b.add("apps/unsigned.zelqapk", &unsigned_pkg)
        .expect("unsigned package name");
    b.add("apps/tampered.zelqapk", &tampered_pkg)
        .expect("tampered package name");
    b.add("system/nettest.elf", &nettest_bytes)
        .expect("nettest name");
    b.add("system/unix-script.sh", &unix_script_bytes)
        .expect("unix script name");
    // The fonts for other languages, which apps read one at a time as they need them.
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts/noto-world");
    println!("cargo:rerun-if-changed={}", fonts.display());
    let mut names: Vec<_> = std::fs::read_dir(&fonts)
        .expect("the fonts")
        .map(|f| {
            f.expect("a font")
                .file_name()
                .into_string()
                .expect("its name")
        })
        .filter(|n| n.ends_with(".woff2"))
        .collect();
    names.sort();
    let font_files: Vec<(String, Vec<u8>)> = names
        .into_iter()
        .map(|n| {
            (
                format!("skrifter/{n}"),
                std::fs::read(fonts.join(&n)).expect("a font"),
            )
        })
        .collect();
    for (name, bytes) in &font_files {
        b.add(name, bytes).expect("font name");
    }
    let archive = b.finish().expect("initrd archive");
    std::fs::write(out_dir.join("initrd.img"), &archive).expect("write initrd.img");
}
