<!-- SPDX-License-Identifier: Apache-2.0 -->
# Journal

## 2026-11-11 Session 1 (M0)
- Setup: apt got HTTP 500 from the mirror; works through the box egress proxy
  (`-o Acquire::http::Proxy=http://127.0.0.1:8791`). Installed rustup, just, QEMU 10.0.13 (x86 +
  arm), OVMF/AAVMF 2025.02, mtools. Rust 1.99.1 with both UEFI targets.
- KVM: `/dev/kvm` is root:pulse-access 0660. Added an ACL and put `box` in pulse-access. The ACL
  got reset twice (once mid-`just ci`, x86 silently ran on TCG — the runner labelled it). Stable
  fix: run as `sg pulse-access -c "just ci"`. Recorded in D10 and toolchain.md.
- Wrote tindr-efi (own UEFI layouts + CRC-32, UCS-2, memmap, RSDP; host tests + random fuzz),
  boot-smoke, and xtask (runner, QMP, PPM, own PNG encoder/decoder, golden compare).
- boot-smoke passed first try on both arches. The UEFI layout test had a wrong expectation of
  mine (Stall slot), fixed (D8). Clippy findings fixed (is_multiple_of, as_chunks, SAFETY layout).
- `just ci` green: x86-64 KVM boot-to-PASS 1.10 s median, ARM64 TCG 5.57 s (estimert).
- GitHub origin connected during the session; branch milestone-0 pushed.
- Stopped before merge/tag: M0 waits for an independent grading pass.
