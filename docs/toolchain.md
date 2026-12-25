<!-- SPDX-License-Identifier: Apache-2.0 -->
# Toolchain

Host: Debian GNU/Linux 13 (trixie), x86-64, 8 cores, 15 GB RAM, KVM (`/dev/kvm`).

## Installed with apt (2026-11-11)
`sudo apt-get install --no-install-recommends rustup just qemu-system-x86 qemu-system-arm ovmf qemu-efi-aarch64 mtools dosfstools qemu-utils git`

| Tool | Version | Used for |
|---|---|---|
| rustup | 1.27.1 (Debian) | installs the pinned Rust toolchain |
| just | 1.40.0 | command runner (`justfile`) |
| qemu-system-x86 / qemu-system-arm | 10.0.13 | guests (`qemu-system-x86_64`, `qemu-system-aarch64`) |
| ovmf | 2025.02-8+deb13u1 | x86-64 edk2 firmware: `/usr/share/OVMF/OVMF_CODE_4M.fd`, `/usr/share/OVMF/OVMF_VARS_4M.fd` |
| qemu-efi-aarch64 | 2025.02-8+deb13u1 | ARM64 edk2 firmware: `/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd`, `/usr/share/AAVMF/AAVMF_VARS.fd` |
| mtools | 4.0.48 | FAT32 ESP images (`mformat`, `mmd`, `mcopy`) |
| dosfstools, qemu-utils | 4.2, 10.0.13 | image inspection |
| git | 2.47 | version control |

Installing rustup removed Debian's `rustc`/`cargo` 1.85 packages; `/usr/bin/cargo` is now the
rustup proxy.

Note: on this box apt must go through the box's egress proxy:
`sudo apt-get -o Acquire::http::Proxy=http://127.0.0.1:8791 ...` (direct apt requests got HTTP 500).

## Rust (rustup)
`rustup toolchain install 1.99.1 --profile minimal -c rustfmt,clippy -t x86_64-unknown-uefi,aarch64-unknown-uefi,x86_64-unknown-none,aarch64-unknown-none`

Pinned in `rust-toolchain.toml`: channel 1.99.1, components rustfmt + clippy, targets
`x86_64-unknown-uefi` and `aarch64-unknown-uefi` (loader, test apps), `x86_64-unknown-none`
and `aarch64-unknown-none-softfloat` (kernel; static PIE flags in `.cargo/config.toml`, D17),
and `aarch64-unknown-none` (the user ELF, which needs scalar SIMD; the kernel stays soft-float).

## Version check
`just check` prints the `just` and QEMU versions it found. A version that is not already
written in this file is not a failure: stock Ubuntu and Debian images ship different
package versions, and the tools are fine if they run. Add the version here when a host
should be recorded. A missing tool fails the check. Firmware fails it too when the path
actually opened is not written in this file: the error names that path and the
`ZELQA_FW_*` variable, so either install edk2 at a path listed below or add the path
you used.

## KVM access
**On this box run QEMU commands as `sg pulse-access -c "just ci"`** (or `just test`, `just bench`).

`/dev/kvm` is `root:pulse-access 0660`. Under Oliver's setup override (decision D12) two sudo
commands were run once in M0, outside package installs:
- `sudo usermod -aG pulse-access box` — makes `box` a member of the device's group. This is what
  `sg pulse-access` relies on; it needs no sudo afterwards.
- `sudo setfacl -m u:box:rw /dev/kvm` — a user ACL. The box resets it (seen several times), so it
  is **not** relied on and not re-applied.

xtask opens `/dev/kvm` read-write to decide. When KVM should be there but is not usable,
`just ci`/`just bench` stop with a `!!!! KVM IS NOT USABLE` message; `just test`/`run`/`check`
print the same message and continue under TCG with ×8 timeouts (D12).

Under TCG, QEMU runs with `-accel tcg,thread=single` (round-robin), because the default
multi-threaded TCG of QEMU 10.0.13 sometimes loses the wake-up of a vCPU sleeping in WFI (D16).
`just stress arm boot 100` repeats a test to check for rare hangs; on any timeout the runner
prints every vCPU's PC and state.

## Second host: Mac with Apple Silicon (from 2026-11-12)
Development moved to Oliver's Mac (Apple M4, macOS 27, arm64) in M3. The Debian notes above
describe the first host and still apply there. On the Mac nothing needs `sudo` and there is no
KVM step: AArch64 guests run with `-accel hvf` (measured), x86-64 guests run under TCG
(timeouts ×8, bench numbers marked "estimert").

| Tool | Version | Used for |
|---|---|---|
| rustup | toolchain 1.99.1 auto-installed from `rust-toolchain.toml` | Rust |
| just | 1.58.0 (Homebrew) | command runner |
| qemu | 11.1.2 (Homebrew) | `qemu-system-x86_64`, `qemu-system-aarch64` |
| edk2 (ships with Homebrew QEMU) | — | x86-64: `/opt/homebrew/share/qemu/edk2-x86_64-code.fd` + `/opt/homebrew/share/qemu/edk2-i386-vars.fd`; AArch64: `/opt/homebrew/share/qemu/edk2-aarch64-code.fd` + `/opt/homebrew/share/qemu/edk2-arm-vars.fd` |
| mtools | 4.0.50 (`brew install mtools`) | FAT32 ESP images (`mformat`, `mmd`, `mcopy`) |

## Firmware overrides
xtask searches the Debian, Fedora/Arch and Homebrew paths. Override with
`ZELQA_FW_CODE_X86_64`, `ZELQA_FW_VARS_X86_64`, `ZELQA_FW_CODE_AARCH64`, `ZELQA_FW_VARS_AARCH64`.
A machine without those system paths can point the variables at an extracted
edk2 tree, for example
`/home/ubuntu/.local/share/zelqa-fw/OVMF_CODE_4M.fd`,
`/home/ubuntu/.local/share/zelqa-fw/OVMF_VARS_4M.fd`,
`/home/ubuntu/.local/share/zelqa-fw/AAVMF_CODE.no-secboot.fd` and
`/home/ubuntu/.local/share/zelqa-fw/AAVMF_VARS.fd`.

## Environment knobs
- `ZELQA_ACCEL=tcg` — force emulation (timeouts scale ×8 automatically).
- `ZELQA_TIMEOUT_SCALE=N` — multiply timeouts further (never reduces them).
- `ZELQA_RUN_TIMEOUT=secs` — limit for `just run` (default 1800 s).
- `ZELQA_BLESS=1` — (re)write golden images instead of comparing (`just test` only; `ci` and `bench` refuse to run with `ZELQA_BLESS` set, D15).

## Git
Remote `origin` = https://github.com/eolivermoland-lang/tindr-os (private). Normal pushes only.

## Third host: Freebuff cloud VM (from 2026-12-16)
Ubuntu 24.04 x86-64, 2 cores, 3 GB RAM, KVM (`/dev/kvm` readable by the user). No sudo:
tools were unpacked from Ubuntu `.deb` files with `dpkg-deb -x` into
`/workspace/homes/bab17488409ed3abf214ed8a/tindr-tools/sysroot`, and `just` 1.40.0 is the musl release binary.

| Tool | Version | Used for |
|---|---|---|
| rustup | toolchain 1.99.1 installed from `rust-toolchain.toml` | Rust |
| just | 1.40.0 | command runner |
| qemu-system-x86 / qemu-system-arm | 8.2.2 (Ubuntu) | guests (`qemu-system-x86_64`, `qemu-system-aarch64`) |
| ovmf | 2024.02-2ubuntu0.10 | x86-64 firmware: `/workspace/homes/bab17488409ed3abf214ed8a/tindr-tools/sysroot/usr/share/OVMF/OVMF_CODE_4M.fd`, `/workspace/homes/bab17488409ed3abf214ed8a/tindr-tools/sysroot/usr/share/OVMF/OVMF_VARS_4M.fd` |
| qemu-efi-aarch64 | 2024.02-2ubuntu0.10 | ARM64 firmware: `/workspace/homes/bab17488409ed3abf214ed8a/tindr-tools/sysroot/usr/share/AAVMF/AAVMF_CODE.no-secboot.fd`, `/workspace/homes/bab17488409ed3abf214ed8a/tindr-tools/sysroot/usr/share/AAVMF/AAVMF_VARS.fd` |
| mtools | 4.0.43 | FAT32 ESP images (`mformat`, `mmd`, `mcopy`) |
| gcc 13.3.0 (host x86-64) | GPL-3.0 with GCC runtime exception | C programs for x86-64 |
| gcc-13-aarch64-linux-gnu 13.3.0 (`13.3.0-6ubuntu2~24.04.2cross1`) | GPL-3.0 with GCC runtime exception | C programs for AArch64 (`aarch64-linux-gnu-gcc-13`, from Ubuntu `.deb` files unpacked with `dpkg-deb -x`) |
| binutils-aarch64-linux-gnu 2.42 | GPL-3.0 | assembler and linker for AArch64 C programs |

`source $HOME/env.sh` puts the QEMU and mtools binaries and their libraries on the path and
sets `ZELQA_FW_CODE_X86_64`, `ZELQA_FW_VARS_X86_64`, `ZELQA_FW_CODE_AARCH64` and
`ZELQA_FW_VARS_AARCH64` to the four firmware files above. The C cross compiler for
AArch64 is installed the same way: Ubuntu noble-security `.deb` packages
(`gcc-13-aarch64-linux-gnu`, `cpp-13-aarch64-linux-gnu`, `binutils-aarch64-linux-gnu`,
`libgcc-13-dev-arm64-cross`, `libc6-dev-arm64-cross`, `gcc-13-aarch64-linux-gnu-base`,
`gcc-13-cross-base`, `libc6-arm64-cross`) unpacked into `$HOME/tindr-tools/sysroot`.
`kernel/build.rs` uses `aarch64-linux-gnu-gcc-13` (override with `ZELQA_CROSS_CC`).

On this host `source $HOME/env.sh` also sets `QEMU_MODULE_DIR` and the
`qemu-system-*` wrappers in `$HOME/.local/bin` pass `-L` to an unpacked BIOS
directory, because QEMU 8.2 ships TCG as modules and looks for its VGA ROMs
outside an extracted prefix. Nested KVM opened but was slower than TCG here
(OVMF boot 29 s against 5.7 s), so tests run with `ZELQA_ACCEL=tcg`.

## Font figures (host, only when the typeface changes)

`assets/fonts/fjord-sans/figures.py` needs `fontTools` and `skia-pathops` in a Python virtual
environment (installed with `pip` there). Neither is needed to build the system.

## Reproduserbare bygg

`cargo xtask repro [x86|arm|all]` bygger bildene her og fra en kopi av kildekoden i en tom
mappe, og sammenligner dem byte for byte. Det trenger rundt 2 GB ledig plass per
arkitektur. Likheten gjelder med samme verktøykjede (`rust-toolchain.toml`) og samme
versjon av mtools. Filtidene i bildene er satt til 1. januar 2026; `SOURCE_DATE_EPOCH`
overstyrer.
