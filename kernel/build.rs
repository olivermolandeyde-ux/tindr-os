// SPDX-License-Identifier: Apache-2.0
//! Builds the user binaries and the M6 initrd for the architecture the kernel
//! is being built for: the M4 test ELF, the Rust runtime and programs, the
//! C program linked against Tindr's own libc and allocator, and the initrd
//! archive embedded in the kernel (`TINDRIN1`, D81–D84).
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
    let dest = out_dir.join(dest_name);
    let mut cmd = Command::new(rustc_bin());
    rustc_common(&mut cmd, target);
    cmd.arg("--crate-name")
        .arg(dest_name.trim_end_matches(".elf").replace('-', "_"))
        .arg("--crate-type=bin")
        .arg("-C")
        .arg("relocation-model=pie");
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
    } else {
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
    for (name, path) in externs {
        cmd.arg("--extern").arg(format!("{name}={path}"));
    }
    cmd.arg(src);
    run(cmd, dest_name);
    println!("cargo:rerun-if-changed={}", src.display());
    dest
}

fn c_toolchain(target: &str) -> String {
    if target.starts_with("aarch64") {
        std::env::var("TINDR_CROSS_CC").unwrap_or_else(|_| "aarch64-linux-gnu-gcc-13".to_string())
    } else {
        std::env::var("TINDR_HOST_CC").unwrap_or_else(|_| "gcc".to_string())
    }
}

fn build_c_program(target: &str, manifest: &Path, out_dir: &Path, shim: &Path) -> PathBuf {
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
        ("syscall", libc.join("src/syscall.c")),
        ("string", libc.join("src/string.c")),
        ("malloc", libc.join("src/malloc.c")),
        ("main", manifest.join("../userland/cprog/main.c")),
    ];
    let mut objs = Vec::new();
    for (name, src) in &sources {
        println!("cargo:rerun-if-changed={}", src.display());
        let obj = out_dir.join(format!("cprog_{name}.o"));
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
        run(cmd, &format!("compile {name}"));
        objs.push(obj);
    }
    println!("cargo:rerun-if-changed={}", include.display());
    println!(
        "cargo:rerun-if-changed={}",
        libc.join("src/alloc_shim.rs").display()
    );
    println!("cargo:rerun-if-env-changed=TINDR_CROSS_CC");
    println!("cargo:rerun-if-env-changed=TINDR_HOST_CC");
    let dest = out_dir.join("cprog.elf");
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
    run(cmd, "link cprog");
    dest
}

fn main() {
    let target = std::env::var("TARGET").expect("TARGET");
    if !target.contains("unknown-none") {
        return;
    }
    println!("cargo:rerun-if-changed=build.rs");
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
    cmd.arg("--crate-name=tindr_userland")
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
    let alloc_src = root.join("crates/tindr-alloc/src/lib.rs");
    let sched_src = root.join("crates/tindr-sched/src/lib.rs");
    let manifest_src = root.join("crates/tindr-manifest/src/lib.rs");
    let rt_src = root.join("userland/rt/src/lib.rs");
    let alloc_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "tindr_alloc",
        &alloc_src,
        &[],
    );
    let sched_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "tindr_sched",
        &sched_src,
        &[],
    );
    let manifest_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "tindr_manifest",
        &manifest_src,
        &[],
    );
    let alloc_extern = ("tindr_alloc", alloc_rlib.to_string_lossy().into_owned());
    let rt_rlib = build_rlib(
        &manifest,
        user_target,
        &out_dir,
        "tindr_rt",
        &rt_src,
        std::slice::from_ref(&alloc_extern),
    );
    let rt_extern = ("tindr_rt", rt_rlib.to_string_lossy().into_owned());
    let sched_extern = ("tindr_sched", sched_rlib.to_string_lossy().into_owned());
    let manifest_extern = (
        "tindr_manifest",
        manifest_rlib.to_string_lossy().into_owned(),
    );

    // C allocator shim: a static library with the C ABI for tindr-alloc.
    let shim_src = root.join("userland/libc/src/alloc_shim.rs");
    println!("cargo:rerun-if-changed={}", shim_src.display());
    let shim = out_dir.join("libtindr_alloc_shim.a");
    let mut cmd = Command::new(rustc_bin());
    rustc_common(&mut cmd, user_target);
    cmd.arg("--crate-name=tindr_alloc_shim")
        .arg("--crate-type=staticlib")
        .arg("-C")
        .arg("relocation-model=pie")
        .arg("-o")
        .arg(&shim)
        .arg("-L")
        .arg(format!("dependency={}", out_dir.display()))
        .arg("--extern")
        .arg(format!("tindr_alloc={}", alloc_rlib.display()))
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
    let hearth = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/hearth/main.rs"),
        "hearth.elf",
        &[
            rt_extern.clone(),
            sched_extern.clone(),
            manifest_extern.clone(),
        ],
    );
    let service = build_bin(
        user_target,
        &out_dir,
        &root.join("userland/service/main.rs"),
        "service.elf",
        std::slice::from_ref(&rt_extern),
    );
    let cprog = build_c_program(user_target, &manifest, &out_dir, &shim);

    // The initrd embedded in the kernel image.
    let read = |p: &Path| std::fs::read(p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
    let hearth_bytes = read(&hearth);
    let c_bytes = read(&cprog);
    let rust_bytes = read(&rustprog);
    let service_bytes = read(&service);
    let manifest_bytes =
        b"# Hello demo service\nname = hello\nprogram = services/hello.elf\nrestart = always\n";
    let mut b = tindr_initrd::Builder::new();
    b.add("system/hearth.elf", &hearth_bytes)
        .expect("hearth name");
    b.add("programs/hello-c.elf", &c_bytes).expect("c name");
    b.add("programs/hello-rust.elf", &rust_bytes)
        .expect("rust name");
    b.add("services/hello.elf", &service_bytes)
        .expect("service name");
    b.add("services/hello.manifest", manifest_bytes)
        .expect("manifest name");
    let archive = b.finish().expect("initrd archive");
    std::fs::write(out_dir.join("initrd.img"), &archive).expect("write initrd.img");
}
