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

## 2026-11-11 Session 2 (M0 fixes after review, D11)
- Review gave T2, T7, T8 a 4; new minimum is 5. `main` and tag `m0` already pushed: left alone.
- T8: `Outcome.accel` + `bench_label()` (fails on mixed accelerators), bench refuses TCG where KVM
  should exist. First ci run failed: I had not wired `accel` into `run_test` (my Python edit did
  not match the rustfmt'd code). The bench guard caught it — lesson: assert edits applied.
- T2: loud KVM handling (ci/bench stop early, others warn), toolchain check in `just check`
  (found two undocumented firmware paths immediately). D12 documents the sudo deviation.
- T7: `screen-pattern` app (GOP Blt draw + read-back, serial-only reporting), shared wrappers moved
  to `crates/tindr-uefi-app`, exact golden PNGs for both arches, host test that goldens equal the
  pattern, mutation run failed as expected (712 px). Stricter screen check; boot test no longer
  captures the firmware screen. PNG reader limits documented and tested with Pillow PNGs.
- Small: RSDP Length field, process-gone assertions, exact æøå sequence.
- `sg pulse-access -c "just ci"` green in 58 s. Waiting for fresh grading.

## 2026-11-11 Independent M0 re-grade
- Fresh reviewer ran `just ci` (green, 56.9 s) and `just bench`; confirmed the KVM stop without `sg`.
- Mutation: 1 pixel changed in screen-pattern -> golden comparison failed (1 of 480000 pixels). Reverted.
- Found: aarch64 TCG runs occasionally hang inside firmware before the app loads (2 of ~70 runs,
  QEMU idle). Runner handled it correctly (timeout, kill, FAIL). To investigate first in M1.
- All tasks graded 5; M0 closed with tag m0.1 (m0 kept, D11).
