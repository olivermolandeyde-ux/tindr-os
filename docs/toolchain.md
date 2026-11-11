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
`x86_64-unknown-uefi` and `aarch64-unknown-uefi` (loader, test apps) and `x86_64-unknown-none`
and `aarch64-unknown-none` (kernel, added in M1 with `rustup target add`; static PIE flags in
`.cargo/config.toml`, D17).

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

## Firmware overrides
xtask searches the Debian, Fedora/Arch and Homebrew paths. Override with
`TINDR_FW_CODE_X86_64`, `TINDR_FW_VARS_X86_64`, `TINDR_FW_CODE_AARCH64`, `TINDR_FW_VARS_AARCH64`.

## Environment knobs
- `TINDR_ACCEL=tcg` — force emulation (timeouts scale ×8 automatically).
- `TINDR_TIMEOUT_SCALE=N` — multiply timeouts further (never reduces them).
- `TINDR_RUN_TIMEOUT=secs` — limit for `just run` (default 1800 s).
- `TINDR_BLESS=1` — (re)write golden images instead of comparing (`just test` only; `ci` and `bench` refuse to run with `TINDR_BLESS` set, D15).

## Git
Remote `origin` = https://github.com/eolivermoland-lang/tindr-os (private). Normal pushes only.
