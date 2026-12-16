// SPDX-License-Identifier: Apache-2.0
//! Guest architectures, QEMU binaries, firmware discovery and accelerator selection.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

pub const ALL: [Arch; 2] = [Arch::X86_64, Arch::Aarch64];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accel {
    Kvm,
    Hvf,
    Tcg,
}

impl Accel {
    pub fn name(self) -> &'static str {
        match self {
            Accel::Kvm => "kvm",
            Accel::Hvf => "hvf",
            Accel::Tcg => "tcg",
        }
    }

    pub fn is_hardware(self) -> bool {
        self != Accel::Tcg
    }
}

/// Firmware image pair: read-only code and a template for the writable variable store.
#[derive(Debug, Clone)]
pub struct Firmware {
    pub code: PathBuf,
    pub vars: PathBuf,
}

impl Arch {
    pub fn parse(s: &str) -> Result<Vec<Arch>, String> {
        match s {
            "x86" | "x86_64" | "x86-64" | "amd64" => Ok(vec![Arch::X86_64]),
            "arm" | "arm64" | "aarch64" | "AArch64" => Ok(vec![Arch::Aarch64]),
            "all" | "both" => Ok(ALL.to_vec()),
            other => Err(format!(
                "unknown architecture '{other}' (use x86, arm or all)"
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        }
    }

    /// User-visible architecture name (D39). Paths and rustc targets keep [`Self::name`].
    pub fn label(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86-64",
            Arch::Aarch64 => "AArch64",
        }
    }

    pub fn uefi_target(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64-unknown-uefi",
            Arch::Aarch64 => "aarch64-unknown-uefi",
        }
    }

    /// Bare-metal target the kernel is built for.
    pub fn kernel_target(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64-unknown-none",
            Arch::Aarch64 => "aarch64-unknown-none-softfloat",
        }
    }

    /// Removable-media boot path file name from the UEFI specification (section 3.5.1.1).
    pub fn boot_file_name(self) -> &'static str {
        match self {
            Arch::X86_64 => "BOOTX64.EFI",
            Arch::Aarch64 => "BOOTAA64.EFI",
        }
    }

    pub fn qemu_binary(self) -> &'static str {
        match self {
            Arch::X86_64 => "qemu-system-x86_64",
            Arch::Aarch64 => "qemu-system-aarch64",
        }
    }

    fn host_matches(self) -> bool {
        matches!(
            (self, std::env::consts::ARCH),
            (Arch::X86_64, "x86_64") | (Arch::Aarch64, "aarch64")
        )
    }

    /// True if this host should run this guest with hardware acceleration: same CPU architecture
    /// and either a KVM device (Linux) or macOS (HVF). `TINDR_ACCEL=tcg` is an explicit opt-out.
    pub fn expects_hardware_accel(self) -> bool {
        if std::env::var("TINDR_ACCEL").as_deref() == Ok("tcg") || !self.host_matches() {
            return false;
        }
        match std::env::consts::OS {
            "linux" => Path::new("/dev/kvm").exists(),
            "macos" => true,
            _ => false,
        }
    }

    /// A loud explanation if hardware acceleration is expected but not usable right now.
    pub fn accel_problem(self) -> Option<String> {
        if self.expects_hardware_accel() && !self.accel().is_hardware() {
            Some(format!(
                "\n!!!! KVM IS NOT USABLE: /dev/kvm exists but cannot be opened read-write by this user.\n\
                 !!!! {} guests would run under TCG emulation (slow, timeouts x8, bench numbers invalid).\n{KVM_HINT}\n",
                self.name()
            ))
        } else {
            None
        }
    }

    /// Picks the fastest accelerator that is actually usable. `TINDR_ACCEL=tcg` forces emulation.
    pub fn accel(self) -> Accel {
        if std::env::var("TINDR_ACCEL").as_deref() == Ok("tcg") || !self.host_matches() {
            return Accel::Tcg;
        }
        match std::env::consts::OS {
            "linux" if kvm_usable() => Accel::Kvm,
            "macos" => Accel::Hvf,
            _ => Accel::Tcg,
        }
    }

    /// QEMU machine arguments (without firmware, disks or display). With `acpi` false the
    /// machine has no ACPI tables, so the firmware hands over a device tree only.
    pub fn machine_args(self, accel: Accel, acpi: bool, smp: u32) -> Vec<String> {
        let cpu = if accel.is_hardware() {
            "host"
        } else {
            match self {
                Arch::X86_64 => "max",
                Arch::Aarch64 => "cortex-a72",
            }
        };
        let machine = match (self, acpi) {
            (Arch::X86_64, true) => "q35",
            (Arch::X86_64, false) => "q35,acpi=off",
            (Arch::Aarch64, true) => "virt",
            (Arch::Aarch64, false) => "virt,acpi=off",
        };
        // Under TCG, QEMU's default multi-threaded mode loses the wake-up of a vCPU sleeping
        // in WFI now and then (~3 % of aarch64 boots hang in firmware, D16). Round-robin
        // single-threaded TCG does not; it is the same speed for our 1-CPU-busy boots.
        let accel_arg = match accel {
            Accel::Tcg => "tcg,thread=single",
            other => other.name(),
        };
        let mut args: Vec<String> = [
            "-machine", machine, "-accel", accel_arg, "-cpu", cpu, "-m", "512M",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        args.push("-smp".to_string());
        args.push(smp.clamp(1, 4).to_string());
        args
    }

    /// Locates edk2 firmware. Override with `TINDR_FW_CODE_<ARCH>` / `TINDR_FW_VARS_<ARCH>`.
    pub fn firmware(self) -> Result<Firmware, String> {
        let up = self.name().to_uppercase();
        if let (Ok(code), Ok(vars)) = (
            std::env::var(format!("TINDR_FW_CODE_{up}")),
            std::env::var(format!("TINDR_FW_VARS_{up}")),
        ) {
            return Ok(Firmware {
                code: code.into(),
                vars: vars.into(),
            });
        }
        let candidates: &[(&str, &str)] = match self {
            Arch::X86_64 => &[
                (
                    "/usr/share/OVMF/OVMF_CODE_4M.fd",
                    "/usr/share/OVMF/OVMF_VARS_4M.fd",
                ),
                (
                    "/usr/share/OVMF/OVMF_CODE.fd",
                    "/usr/share/OVMF/OVMF_VARS.fd",
                ),
                (
                    "/usr/share/edk2/x64/OVMF_CODE.4m.fd",
                    "/usr/share/edk2/x64/OVMF_VARS.4m.fd",
                ),
                (
                    "/opt/homebrew/share/qemu/edk2-x86_64-code.fd",
                    "/opt/homebrew/share/qemu/edk2-i386-vars.fd",
                ),
            ],
            Arch::Aarch64 => &[
                (
                    "/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd",
                    "/usr/share/AAVMF/AAVMF_VARS.fd",
                ),
                (
                    "/usr/share/AAVMF/AAVMF_CODE.fd",
                    "/usr/share/AAVMF/AAVMF_VARS.fd",
                ),
                (
                    "/usr/share/edk2/aarch64/QEMU_EFI-pflash.raw",
                    "/usr/share/edk2/aarch64/vars-template-pflash.raw",
                ),
                (
                    "/opt/homebrew/share/qemu/edk2-aarch64-code.fd",
                    "/opt/homebrew/share/qemu/edk2-arm-vars.fd",
                ),
            ],
        };
        candidates
            .iter()
            .find(|(c, v)| Path::new(c).is_file() && Path::new(v).is_file())
            .map(|(c, v)| Firmware {
                code: c.into(),
                vars: v.into(),
            })
            .ok_or_else(|| {
                format!(
                    "no edk2 firmware found for {} (see docs/toolchain.md)",
                    self.name()
                )
            })
    }
}

/// How to get KVM on the build box (see docs/toolchain.md and decisions D10/D12).
pub const KVM_HINT: &str = "!!!! Fix: run the command as  sg pulse-access -c \"just <command>\"  (see docs/toolchain.md).\n\
     !!!! To emulate on purpose instead, set TINDR_ACCEL=tcg.";

/// True if /dev/kvm can be opened read-write by this user.
pub fn kvm_usable() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}

/// Multiplier applied to test timeouts. Emulation is slow, so TCG gets 8x; never shorter.
pub fn timeout_scale(accel: Accel) -> u32 {
    let extra = std::env::var("TINDR_TIMEOUT_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1u32);
    let base = if accel.is_hardware() { 1 } else { 8 };
    base * extra.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_names() {
        assert_eq!(Arch::parse("x86").unwrap(), vec![Arch::X86_64]);
        assert_eq!(Arch::parse("arm").unwrap(), vec![Arch::Aarch64]);
        assert_eq!(Arch::parse("all").unwrap(), ALL.to_vec());
        assert!(Arch::parse("riscv").is_err());
    }

    #[test]
    fn tcg_never_gets_shorter_timeouts() {
        assert!(timeout_scale(Accel::Tcg) >= timeout_scale(Accel::Kvm));
    }

    #[test]
    fn machine_args_use_accel() {
        let a = Arch::Aarch64.machine_args(Accel::Tcg, true, 2);
        assert!(
            a.windows(2)
                .any(|w| w[0] == "-accel" && w[1] == "tcg,thread=single"),
            "TCG must run single-threaded (D16)"
        );
        assert!(a.contains(&"cortex-a72".to_string()));
        let x = Arch::X86_64.machine_args(Accel::Kvm, true, 2);
        assert!(x.windows(2).any(|w| w[0] == "-cpu" && w[1] == "host"));
        let dt = Arch::Aarch64.machine_args(Accel::Tcg, false, 2);
        assert!(a.windows(2).any(|w| w[0] == "-smp" && w[1] == "2"));
        assert!(
            dt.windows(2)
                .any(|w| w[0] == "-machine" && w[1] == "virt,acpi=off")
        );
    }
}
