// SPDX-License-Identifier: Apache-2.0
//! `cargo xtask`: Tindr's host-side build, image and test runner.
//!
//! Commands: check, build, image, test, run, bench, ci. See `justfile` and docs/toolchain.md.

mod arch;
mod image;
mod png;
mod ppm;
mod qemu;
mod qmp;
mod serial;
mod util;

use arch::{ALL, Arch};
use std::process::ExitCode;
use std::time::Duration;
use util::{cmd, repo_root, run};

/// An automated QEMU test: a UEFI test application and the marker name it must report.
#[derive(Debug, Clone, Copy)]
struct QemuTest {
    name: &'static str,
    package: &'static str,
    /// Timeout with hardware acceleration; scaled up for emulation (see `arch::timeout_scale`).
    base_timeout_secs: u64,
    /// Capture and verify the screen over QMP after PASS (saved as build/<arch>/<name>/screen.png).
    screen: bool,
    /// Compare the captured screen with docs/golden/<arch>/<name>.png (needs `screen`).
    golden: bool,
}

const QEMU_TESTS: &[QemuTest] = &[QemuTest {
    name: "boot",
    package: "boot-smoke",
    base_timeout_secs: 30,
    screen: true,
    // The M0 screen is drawn by firmware text output, which varies with firmware versions;
    // the first golden-image test is M1's boot banner.
    golden: false,
}];

/// Host packages: linted and unit-tested on the build machine.
const HOST_PACKAGES: &[&str] = &["tindr-efi", "xtask"];
/// Packages that only build for UEFI targets.
const UEFI_PACKAGES: &[&str] = &["boot-smoke"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("check") => check(),
        Some("build") => arch_arg(&args, 1).and_then(|a| build(&a)),
        Some("image") => arch_arg(&args, 1).and_then(|a| make_images(&a)),
        Some("test") => arch_arg(&args, 1).and_then(|a| test(&a, args.get(2).map(String::as_str))),
        Some("run") => {
            arch_arg(&args, 1).and_then(|a| run_qemu(&a, args.get(2).map(String::as_str)))
        }
        Some("bench") => bench(),
        Some("ci") => check().and_then(|_| test(&ALL, None)).and_then(|_| bench()),
        _ => Err(usage()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> String {
    "usage: cargo xtask <check | build [arch] | image [arch] | test [arch] [name] | run <arch> [name] | bench | ci>\n       arch = x86 | arm | all".into()
}

fn arch_arg(args: &[String], i: usize) -> Result<Vec<Arch>, String> {
    Arch::parse(args.get(i).map(String::as_str).unwrap_or("all"))
}

/// Fast checks: formatting, SPDX headers, clippy without warnings, host tests, UEFI builds.
fn check() -> Result<(), String> {
    run(cmd("cargo").args(["fmt", "--all", "--check"]))?;
    spdx_check()?;
    let mut clippy = cmd("cargo");
    clippy.args(["clippy", "--all-targets"]);
    for p in HOST_PACKAGES {
        clippy.args(["--package", p]);
    }
    run(clippy.args(["--", "-D", "warnings"]))?;
    for a in ALL {
        let mut c = cmd("cargo");
        c.args(["clippy", "--release", "--target", a.uefi_target()]);
        for p in UEFI_PACKAGES {
            c.args(["--package", p]);
        }
        run(c.args(["--", "-D", "warnings"]))?;
    }
    let mut test = cmd("cargo");
    test.arg("test");
    for p in HOST_PACKAGES {
        test.args(["--package", p]);
    }
    run(&mut test)?;
    build(&ALL)?;
    eprintln!("check: OK");
    Ok(())
}

/// Every tracked source file must carry an SPDX line (AGENTS.md and LICENSE are verbatim texts).
fn spdx_check() -> Result<(), String> {
    let out = cmd("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    let listing = String::from_utf8_lossy(&out.stdout);
    let exempt = ["AGENTS.md", "LICENSE", "Cargo.lock"];
    let checked_ext = [".rs", ".toml", ".md", ".sh"];
    let mut missing = Vec::new();
    for f in listing.lines() {
        let is_checked =
            f == "justfile" || f == ".gitignore" || checked_ext.iter().any(|e| f.ends_with(e));
        if exempt.contains(&f) || !is_checked {
            continue;
        }
        let path = repo_root().join(f);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !text
            .lines()
            .take(3)
            .any(|l| l.contains("SPDX-License-Identifier: Apache-2.0"))
        {
            missing.push(f.to_string());
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("missing SPDX header in: {}", missing.join(", ")))
    }
}

fn build(arches: &[Arch]) -> Result<(), String> {
    for &a in arches {
        for p in UEFI_PACKAGES {
            image::build_efi(a, p)?;
        }
    }
    Ok(())
}

fn esp_for(a: Arch, t: &QemuTest) -> Result<std::path::PathBuf, String> {
    let efi = image::build_efi(a, t.package)?;
    let esp = image::build_dir(a, t.name).join("esp.img");
    image::make_esp(a, &efi, &esp)?;
    Ok(esp)
}

/// `just image`: bootable ESP images for each architecture. In M0 the bootable payload is the
/// boot-smoke app; from M1 it becomes tindr-boot plus the kernel.
fn make_images(arches: &[Arch]) -> Result<(), String> {
    for &a in arches {
        let esp = esp_for(a, &QEMU_TESTS[0])?;
        let out = repo_root()
            .join("build")
            .join(format!("tindr-{}.img", a.name()));
        std::fs::copy(&esp, &out).map_err(|e| e.to_string())?;
        let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        println!("image: {} ({} MiB)", out.display(), size >> 20);
    }
    Ok(())
}

fn launch_for(a: Arch, t: &QemuTest, esp: std::path::PathBuf, headless: bool) -> qemu::Launch {
    let dir = image::build_dir(a, t.name);
    qemu::Launch {
        arch: a,
        accel: a.accel(),
        esp,
        vars: dir.join("vars.fd"),
        qmp: Some(dir.join("qmp.sock")),
        headless,
    }
}

fn run_one(a: Arch, t: &QemuTest) -> Result<qemu::Outcome, String> {
    let esp = esp_for(a, t)?;
    let launch = launch_for(a, t, esp, true);
    let timeout =
        Duration::from_secs(t.base_timeout_secs * u64::from(arch::timeout_scale(launch.accel)));
    let dir = image::build_dir(a, t.name);
    let screen = dir.join("screen.png");
    let golden = t.golden.then(|| qemu::Golden {
        path: repo_root()
            .join("docs/golden")
            .join(a.name())
            .join(format!("{}.png", t.name)),
        channel_tolerance: 8,
        max_diff_permille: 2,
    });
    qemu::run_test(
        &launch,
        t.name,
        timeout,
        &dir.join("serial.log"),
        t.screen.then_some(screen.as_path()),
        golden.as_ref(),
    )
}

/// `just test`: every QEMU test on each requested architecture.
fn test(arches: &[Arch], only: Option<&str>) -> Result<(), String> {
    let tests: Vec<&QemuTest> = QEMU_TESTS
        .iter()
        .filter(|t| only.is_none_or(|n| n == t.name))
        .collect();
    if tests.is_empty() {
        return Err(format!("no QEMU test named {:?}", only.unwrap_or("")));
    }
    let mut failures = 0;
    let mut summaries = Vec::new();
    for &a in arches {
        for t in &tests {
            let o = run_one(a, t)?;
            println!("---- serial: {} [{}] ----", t.name, a.name());
            for l in o.log.iter().filter(|l| !l.trim().is_empty()) {
                println!("  | {l}");
            }
            println!("{}", o.summary);
            if !o.passed {
                failures += 1;
            }
            summaries.push(o.summary);
        }
    }
    println!("==== QEMU test summary ====");
    for s in &summaries {
        println!("{s}");
    }
    if failures == 0 {
        println!("all {} QEMU test runs passed", summaries.len());
        Ok(())
    } else {
        Err(format!(
            "{failures} of {} QEMU test runs failed",
            summaries.len()
        ))
    }
}

fn run_qemu(arches: &[Arch], name: Option<&str>) -> Result<(), String> {
    let [a] = arches else {
        return Err("`run` takes exactly one architecture: x86 or arm".into());
    };
    let t = QEMU_TESTS
        .iter()
        .find(|t| name.is_none_or(|n| n == t.name))
        .ok_or("unknown test app")?;
    let esp = esp_for(*a, t)?;
    let headless =
        std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none();
    let launch = launch_for(*a, t, esp, headless);
    let limit = std::env::var("TINDR_RUN_TIMEOUT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1800);
    qemu::run_interactive(&launch, Duration::from_secs(limit))
}

/// `just bench`: firmware-to-PASS boot time per architecture (median of runs).
/// Numbers from emulation (TCG) are marked "estimert" per the setup rules.
fn bench() -> Result<(), String> {
    const RUNS: usize = 3;
    let t = &QEMU_TESTS[0];
    let mut report =
        String::from("{\n  \"benchmark\": \"boot_to_pass_seconds\",\n  \"results\": [\n");
    for (i, a) in ALL.iter().enumerate() {
        let mut times = Vec::new();
        let mut accel = a.accel();
        for _ in 0..RUNS {
            let o = run_one(*a, t)?;
            if !o.passed {
                return Err(format!("bench run failed: {}", o.summary));
            }
            accel = a.accel();
            times.push(o.elapsed.as_secs_f64());
        }
        times.sort_by(f64::total_cmp);
        let median = times[RUNS / 2];
        let note = if accel.is_hardware() {
            "measured"
        } else {
            "estimert"
        };
        println!(
            "bench boot_to_pass {:<8} accel={:<4} median={median:.2}s runs={:?} ({note})",
            a.name(),
            accel.name(),
            times.iter().map(|t| format!("{t:.2}")).collect::<Vec<_>>()
        );
        report.push_str(&format!(
            "    {{\"arch\": \"{}\", \"accel\": \"{}\", \"median_s\": {median:.3}, \"note\": \"{note}\"}}{}\n",
            a.name(),
            accel.name(),
            if i + 1 < ALL.len() { "," } else { "" }
        ));
    }
    report.push_str("  ]\n}\n");
    let out = repo_root().join("build").join("bench.json");
    std::fs::write(&out, report).map_err(|e| e.to_string())?;
    println!("bench: wrote {}", out.display());
    Ok(())
}
