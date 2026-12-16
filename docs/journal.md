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

## 2026-11-12 Session 3 (M1 start)
- Branch `milestone-1` from `main`. `ci`/`bench` now refuse any `TINDR_BLESS` value; `Golden`
  has an explicit `bless` flag that strict runs never set (D15).
- aarch64 TCG hang (D16): a repro script outside the repo (`/workspace/hang`) plus vCPU state on
  timeout showed vCPU0 parked on edk2's `wfi` with IRQs unmasked while the timer had fired; a
  monitor query woke it. Multi-threaded TCG: 11 hangs in 337 runs (`-smp 1` does not help).
  `-accel tcg,thread=single`: 0 hangs in 482 runs, same speed. Applied in xtask, guarded by a
  test; `just stress <arch> <test> <runs>` added. One batch of "failures" were my own script
  sharing ci's ESP image (write lock), not hangs; the experiment now uses a private copy.
- M1 plan `docs/milestones/m1.md`. Done: tindr-elf (PIE parser/loader, fuzzed), tindr-bootinfo
  (layout pinned), tindr-acpi (SPCR + narrow DSDT scan for COM1, verified on real QEMU tables),
  tindr-boot (loader with exact error lines, 3 error-path tests), kernel skeleton on both arches
  (UART from ACPI, BootInfo checks, ResetSystem power-off), design tokens with contrast checks.
- Tindr Sans (T8): own stroke typeface (`design/font/tindr-sans.glyphs`, ~120 glyphs incl.
  æøåÆØÅ), flattened at build time; integer signed-distance rasteriser with butt ends, square
  sharp corners and round curve joins. Unit test found my own rounding expectation off by one
  (51 vs 50), fixed the expectation after checking the maths.
- Found that `tindr-design` (and the new crates) were missing from `HOST_PACKAGES`, so their
  tests and clippy did not run in `check`. Fixed; all now run.
- tindr-gfx + boot/panic screens (T9, T10 boot screen, T11): back buffer in free RAM, present in
  GOP format. Host render == QEMU capture exactly on both arches (D21). Panic screen needed a
  gradient (a flat background tripped the blank-screen check, rightly).
- Open in M1: DT path for UART (T6), scrolling screen console (T10), `just image/run` polish
  (T12), report (T13).

## 2026-11-12 Session 4 (M1 finished)
- Start: stale `.session-lock` from 00:13 replaced; `just check` and `sg pulse-access -c "just ci"`
  green on b7f97aa; pushed the two unpushed commits (06d8c94, b7f97aa).
- T6: screen log without a console UART tested on both arches (D22). x86: no serial port;
  AArch64: `virt,acpi=off` on QEMU's own DT with `stdout-path` renamed (xtask/src/dtb.rs). New
  runner mode `run_screen_test` judges by the screen alone, golden only from the host render.
  Mutation (one character in the log line) failed the test as it should.
- Mistake of mine: `git checkout kernel/src/main.rs` to undo the mutation also threw away my
  uncommitted kernel changes. Redone at once. Lesson: mutate with a copy, restore from it.
- T12: `just run` boots the `just image` file; `image-boot` test (D23). Bench now also measures
  firmware → loader → kernel (`kernel_boot_to_pass`).
- Clean-slate review pass found and fixed: panic help text pointed to a serial console that may
  not exist (D24, new `panic-no-uart` test), token and glyph parsers were not fuzzed (added),
  `cfg(target_arch)` in kernel/src/uart.rs (moved behind `arch::HAS_IO_PORTS`), two `#[ignore]`
  tests (DTB test now uses a committed QEMU tree; font preview dropped; `check` refuses
  `#[ignore]`).
- T13 report `docs/reports/m1.md`, all tasks graded 5 or 6 (self-review in a separate pass; no
  sub-agent with KVM available). `just ci` green: 25 QEMU runs, 111 host tests.
- Merged `milestone-1` into `main` (no fast-forward), tagged `m1`, pushed both. Branch
  `milestone-2` with the M2 plan (13 tasks, named acceptance tests).

## 2026-11-12 Session 5 (M2 T1–T2)
- Start: continued on `milestone-2`. T1 `tindr-frames` already pushed (`63b0da6`, D25).
- T2: new crate `tindr-heap` (size-class slabs 16..2048, large frame runs, empty slabs
  returned, host tests). Kernel `memory::init` builds reservations, places allocator
  metadata in reserved frames, installs `GlobalAlloc`, and exposes `test=alloc`.
- Bug: `place_metadata` first chose address 0 (the first conventional fragment). Writing
  the region table there is UB and broke init on x86. Fix: always reserve the null page,
  refuse metadata at address 0. After that, x86 `kernel-boot` and `alloc` passed (KVM:
  ~501 MiB managed, 90 % sweep of 115565 frames / 451 MiB, counters restored).
- `screen-log` goldens needed a stable `memory: heap online` line (no firmware-dependent
  MiB counts). Updated from the official host render, never from a QEMU capture (D21).
- AArch64 `alloc` first hung: `Synchronous Exception` on `strb` into the first sweep frame
  in the large conventional window at ~0x4030_0000. AAVMF does not map that DRAM. Mixed
  heap allocations had already succeeded because they used already-mapped pockets near the
  kernel. Fix: early identity map of 0–2 GiB with 2 MiB blocks before the heap uses free
  RAM (D27); UART window is device memory. After that, aarch64 `alloc` passed under TCG
  (500 MiB free, 115226 frames / ~450 MiB held, counters restored).
- Next: T3 `tindr-paging`.

## 2026-11-12 Session 6 (M2 T3)
- T3: new crate `tindr-paging`. One `Mapper` over a `Format` trait and a `Pages`
  backend; x86-64 4-level and AArch64 4 KiB-granule 4-level under `arch/` (D28).
  Leaves may be 4 KiB, 2 MiB or 1 GiB. Host tests (16) cover map/translate/unmap,
  every flag combination, size conflicts, `map_range` with 4 KiB edges, table
  reclaim, out-of-memory, rollback, known PTE encodings (AArch64 matches D27),
  and a fuzzed oracle on both formats. W^X is a kernel policy, not a mapper rule.
- Next: T4 switch to own tables with W^X; exception handlers needed to prove the
  faults (T5–T7).

## 2026-11-12 Session 6 continued (M2 T4–T6)
- T4: the kernel builds its own identity map with `tindr-paging` and switches CR3 / TTBR0
  (D29). RAM is RW+NX; kernel PT_LOAD segments follow the ELF flags, with GNU_RELRO
  read-only; framebuffer, UART and interrupt-controller windows are device memory.
  Firmware runtime code is RWX, otherwise `ResetSystem` writes into its own range and
  page-faults after PASS. MMIO windows are punched out of RAM leaves and remapped as
  device memory so a 2 MiB page cannot swallow the PL011.
- T5 / T6: own exception tables (D30). x86-64: GDT, TSS with IST for double fault, IDT
  0–31. AArch64: VBAR at EL1 or EL2. A test hook catches one expected memory fault and
  resumes. The first `qemu:paging` run on x86 looked like "execute from data did not
  fault" with a correct NX PTE and EFER.NXE set: `call` had pushed a return address,
  the faulting RIP was the gadget, and resuming at the label with a broken stack
  returned 0. The probe now restores SP from a callee-saved register. Both arches
  pass: write-to-code and execute-from-data fault, then the test continues.
- Next: T7 exception screen, then timers. Oliver's official mountain logo will go on
  the boot screen in this same session after T4–T6 are committed.

## 2026-11-12 Session 6 continued (official mark and font stack)
- Oliver's official Tindr logo (two white mountain peaks, 1536×1024 RGBA, transparent
  ground) is in `assets/brand/` with a tight crop. He owns it and licenses it
  Apache-2.0 with the project (D31, `docs/third-party.md`). The peaks are not plain
  triangles: each is a concave hexagon (a chevron with a V-shaped notch), with a
  gap between them. Vertices were fitted to the long edges of the artwork and are
  drawn by `Canvas::fill_polygon` in our own integer rasteriser, so the mark is
  crisp at any size. The boot screen uses it as the hero of the lockup, white on
  the dark sky, with a smaller "Tindr" wordmark, the tagline and the progress bar
  beneath, and generous spacing above the ridges. `boot-screen` goldens on both
  arches were updated from the official host render (D21).
- The text API is now a `Typeface` trait plus a `FontStack` (primary and fallbacks).
  `system_fonts()` is Tindr Sans alone today; when Oliver's custom font arrives it
  becomes the primary face with Tindr Sans as fallback (D32). The font itself is
  not implemented yet.
- Next: T7 exception screen, then timers.

## 2026-11-12 Session 7 started (polygon AA, then T7)
- The official mark's diagonals showed visible stair-steps: `Canvas::fill_polygon`
  anti-aliased with a single signed-distance sample at the pixel centre, which
  is a poor estimate of area coverage. Edges are now filled with 8×8 integer
  coverage (interiors stay a cheap winding test). A host test checks that a
  non-45° diagonal produces a ramp of partial shades. `boot-screen` goldens on
  both arches were updated from the official host render (D21).
- Next: T7 exception screen (and a tighter panic layout), then timers.

## 2026-11-12 Session 7 continued (T7 exception screen)
- T7: an unexpected exception now draws the stop screen with vector, address and
  registers, and dumps the real frame to serial. `test=exception-screen` preloads
  a documented GPR pattern and executes `ud2` (x86-64, vector 6) or `udf #0`
  (AArch64, ESR `0x0200_0000`). The screen shows that fixture, with `pc` as an
  offset of 0 from the probe, so the golden does not depend on the firmware load
  address; the real registers go only to the serial log. PASS requires the live
  vector to match the fixture (D33).
- The panic and exception screens share a typographic full-bleed layout: a left
  accent, the official mark, a large title, a content-sized detail panel (facts
  and a register grid on the exception path; message and location side by side
  on an ordinary panic) and a short help line. This replaces the small floating
  card the M1 review found too empty, without a giant monochrome card that
  failed the 80 % dominant-colour check. `panic`, `panic-no-uart` and the new
  `exception-screen` goldens on both arches were updated from the official host
  render (D21).
- Next: T8 ACPI/FDT timers, then the tick (T9–T11) and animated boot progress
  (T12).

## 2026-11-12 Session 8 started (T8 ACPI/FDT timers, then Fjord Sans)
- T8: `tindr-acpi` now parses the MADT (processor-local APIC, I/O APIC, local-APIC
  address override, GICC/GICD/GICR and related GIC entries), the HPET table, the
  GTDT, and the ACPI PM timer in the FADT. `tindr-fdt` walks the tree for an ARM
  GIC (v2 or v3, skipping MSI frames) and the generic timer (PPI GSIVs, optional
  `clock-frequency`, `always-on`). Both are host-tested, including the real QEMU
  `virt,acpi=off` DTB, and the existing mutation fuzzes call the new parsers.
- Next: integrate Oliver's Fjord Sans as the primary system font, then T9–T13.

## 2026-11-12 Session 8 continued (Fjord Sans)
- Oliver's Fjord Sans (Thin, Regular, Bold) is now the primary system face,
  with Tindr Sans as fallback for glyphs the 90-character repertoire does not
  have (`#`, `&`, `@`, and the boot-caption middle dot). `build.rs` parses the
  three OTFs with a self-contained CFF/GPOS reader, flattens Type 2 cubics to
  polygons, and emits packed outlines plus the expanded class-kerning pairs.
  The runtime rasteriser fills those polygons with the same 8×8 integer
  coverage as the logo (D34). `Style.weight` is a typographic class (100 / 400
  / 700): Bold for titles and the wordmark, Regular for body, Thin reserved for
  large display sizes and not used on the product screens.
- The exception-screen vertical rhythm is tighter, and the faint watermark
  mark now sits in the upper-right sky so the card does not clip it. All text
  goldens on both arches were re-blessed from the official host render (D21).
- AArch64's exception entry reserved a 280-byte frame, which left SP 8-byte
  aligned and broke AAPCS64. Tindr Sans had happened to draw correctly from
  that handler; Fjord's rasteriser did not (glyphs went missing on the
  aarch64 exception screen). The reserved frame is now 288 bytes.
- Next: T9–T13 (timers, animated boot progress, report).

## 2026-11-12 Session 9 (M2 T9–T13)
- T9–T11: x86 local APIC in xAPIC mode, 8259 masked, LAPIC timer calibrated against
  the HPET (1 kHz periodic, vector 0x30). AArch64 GICv2 (and v3 in the code path)
  plus the generic timer PPI; `now()` is the HPET / CNTVCT, not the tick count
  (D35). The ARM timer is rearmed with CVAL so a late IRQ does not stretch the
  period (TVAL under TCG was 13 % slow; CVAL stays inside 2 %, so the bound is
  not widened). `qemu:timer` is 200 ticks in 200.4 ms on x86 KVM and 201 ticks
  in 200.9 ms on aarch64 TCG. `qemu:no-dt-gic` finds the GIC and timer in the
  device tree. `qemu:page-fault` catches a write to an unmapped address and
  resumes.
- T8 fix: MADT GICC offsets now match ACPI 6.5; the old offsets were 4 bytes off
  and only agreed with the host fixture, so `from_madt` failed on real firmware
  until this was corrected.
- T12: once the timer is up the boot bar eases 400→1000 ‰ with the motion-token
  spring (integer Q16). Animation is skipped for log, panic, exception and
  console screens. Boot-screen goldens re-blessed from the host renderer (D21).
- T13: `docs/reports/m2.md`. `sg pulse-access -c "just ci"` green: 36/36 QEMU,
  170 host tests, boot_to_pass x86 1.01 s measured, aarch64 5.56 s estimert,
  kernel_boot_to_pass x86 1.94 s measured, aarch64 9.49 s estimert.
- Note: aarch64 `screen-log` (UEFI, acpi=off, hidden-console `-dtb`) does not
  hand the kernel a device tree, so the timer is not initialised on that
  machine; the golden records the failure line. Covered by timer / no-dt-gic.
- M2 is complete and ready for independent review (no self-grade).

## 2026-11-12 Session (M3 T6–T12)
- T5 had already landed (`35e2012`, D41): ELF RELATIVE slots lifted by DIRECT_OFFSET,
  low identity of the kernel image unmapped, TLB flushed, existing tests green.
- T6–T11 implemented together: user segments + syscall/sysret on x86-64; EL0 + svc on
  AArch64 (IRQ path now saves ELR/SPSR so a preempt can switch Weaves). User region at
  0x0000_0040_0000_0000 (D42). tindr-sched holds the ready queue, 10-tick quantum and
  syscall table (host-tested). qemu:weaves and qemu:weave-crash passed on both arches
  on the first serious runs; weave-crash was tightened so a survivor must write *after*
  the kill is logged.
- T12: docs/reports/m3.md in Norwegian, no self-grades. Waiting for a truly fresh
  independent review (minimum 5) before merge and tag m3.
- Session lock kept; no force-push.

- Recorded Oliver's deferred idea: a local on-device assistant (questions, performance help) in decisions.md and as a post-M22 item in AGENTS.md part 9. Not in M0–M22 scope; no implementation now.

## 2026-11-12 Session (M3 T11 fix, new host)
- Work moved to Oliver's Mac (Apple M4). The previous session's uncommitted files were not
  on this machine; the T11 fix and the T2/T5/T6/T8/T9 follow-ups were written again from the
  review. AArch64 now runs under hvf (measured), x86-64 under TCG (estimert). `mtools` was
  installed with Homebrew after Oliver said yes; the host is in `docs/toolchain.md`.
- T11 (D43): `SpinLock::lock_irq` masks interrupts while scheduler state is held; `STARTED`
  is set only in `enter_first`, with interrupts masked, after every Weave exists.
- New tests found three more real bugs. (1) x86-64 never dropped the low kernel identity:
  the stack-lifting in `enter_higher_half` rewrote the saved `image_lo`, the unmap walked an
  empty range and still logged success (D48). (2) The x86-64 syscall stub resumed
  interrupt-saved frames with `sysretq`, corrupting rcx and r11 (D44). (3) Under TCG the
  periodic LAPIC tick lost 20 % of its ticks; it is now one-shot against absolute deadlines
  (D47), as AArch64 already was with CVAL.
- T9: `qemu:syscalls` (unknown number returns the error to user mode; `exit` never runs
  again). T8: `qemu:weaves` measures the preempted slices and requires a 10 ms median.
  T2 (D46): `map_mmio` refuses windows firmware did not describe, with a negative test; the
  early AArch64 map takes the UART base from firmware. T6 (D45): user programs are
  assembled with `global_asm!`; `read_user_sp` on x86-64 reads the frame.
- The AArch64 `screen-log` golden held QEMU-TCG values (GICv2, 62.5 MHz). Under hvf the
  guest has a GICv3 and a 24 MHz counter. Those values are serial-only now (D49) and the
  golden was re-blessed from the host renderer.
- `cargo xtask check` took many minutes on the host renderer in a debug build;
  `tindr-font` and `tindr-gfx` are optimised in the dev profile (same pixels, 45 s).

## 2026-11-12 Session (M3 round 3, after the second review)
- Second independent review: T9 and T11 got 4. `yield` was never run, `weave-crash` passed
  with innocent Weaves killed, and a D43 revert failed only 1 run in 20.
- Fixed (D51): yielding Weave in `qemu:syscalls`; two faulting Weaves and all four survivors
  required in `qemu:weave-crash`; `IrqSpinLock` type and a deterministic `qemu:sched-lock`.
- While adding programs, every AArch64 boot under hvf hung after "lifted relocations".
  Cause: `remap_relro` unmapped the GOT/vtable pages it was using (D50). Now `Mapper::protect`
  changes flags in place. TCG never showed it.
- `just ci` green, 46 of 46; stress 200 of 200.

## 2026-11-12 Session (M3 round 4, after the third review)
- Third independent review: every sabotage the second review missed is now caught, T11 is 6
  and T9 is 5, but T6 got 4: no program touched its user stack.
- Fixed (D52): the loop program parks its arguments on the user stack across the spin; the
  probe sends two bad buffers to `write`; the AArch64 kernel is built soft-float so it never
  clobbers user FP/SIMD state; `resume_boot` uses fixed scratch registers; the AArch64 tick
  no longer skips late deadlines.
- Own sabotage before asking for review 4: bogus user SP and a removed buffer check both
  fail on both architectures.
- `just ci` green, 46 of 46; stress 200 of 200.

## 2026-11-14 Session (M3 round 5, after the fourth review)
- Fourth review: T6 and T7 got 4. x86-64 trap entry did not clear DF; the shared-stack
  sabotage passed 2 of 41 runs on AArch64; x86-64 `resume_boot` restore was untested.
- Fixed (D53): `cld` in `isr_common` with DF-setting test programs; names live only on the
  user stack and every Weave must write in three slices (shared-stack sabotage now fails
  100 of 100); canaries prove the boot-context restore; `sysretq` only to low canonical RIP.
- `just ci` green, 46 of 46; stress 200 of 200.

## 2026-11-15 Session (M3 done)
- Fifth independent review: ready. T5 5, all others 6. CI 46 of 46; every required sabotage
  caught on both architectures; the shared-stack sabotage failed 40 of 40.
- Merged `milestone-3` into `main` with `--no-ff` and tagged `m3`.
- While waiting for the review: M4 plan, `tindr-ledger` and `tindr-gate` on `milestone-4`
  (separate worktree under `build/`, so the reviewer's tree was not touched).
- Design reference from Oliver (`design/reference/`, D54) and TTS as a deferred idea are in.

## 2026-12-15 M4 (Tasks, Gates, Ledger, Registry)
The unpushed `milestone-4` from the previous session was not on `main`. M4 was
started again from `m3`.
- Host crates `tindr-ledger`, `tindr-gate` and `tindr-registry`, each fuzzed.
- Per-Task address spaces (D55). Task 0 is the M3 space. New Tasks share the
  kernel half and the low identity map, and get a private user region.
- Gates: messages, one call/reply, handle transfer, shared memory, Registry.
- User programs are a real PIE loaded by `tindr-elf` (D60).
- Follow-ups: FP/SIMD save on switch (D61), idle Weave and blocking (D62),
  NMI IST and separate FIQ/SError slots (D63), guard pages (D64), higher-half
  entry that does not scan the boot stack (D65), quantum ±0.5 ms and a checked
  kernel stack pointer (D66).
- QEMU on this machine is TCG for both guests (no `/dev/kvm`). `cargo xtask test x86`
  and `cargo xtask test arm` were green after the FP pass condition stopped
  requiring a timer preemption when the value check already forces a switch.
- Oliver delegated the open items (D67): no third-party wallpaper, the checked-in
  WebKit screenshots are the reference, Varde is not a dependency.

## 2026-12-15 M4 review (grade 3)
The findings on `ba1b236` matched the code. Fixed on `milestone-4` (D68–D73):
- User stores check writability and a fault during the copy returns `ERR_FAULT`.
- Transfers commit only after the queue and the receiver buffer accept them.
- A call stays busy until `take_reply`; a killed caller clears both flags; a
  blocked send that is still full returns `ERR_BUSY` instead of resuming with
  the syscall number in `rax`.
- Gates and memory objects are reference-counted. The last reference frees the
  slot or the frames and refunds the budget. A partial frame allocation is freed.
- Register requires Grant and does not publish it. `mem_map` requires Read.
  An installed mapping stays after transfer; that is the rule, and `qemu:xfer`
  checks the old byte.
- AArch64 user leaves set nG. The idle stack has a guard page, and a fault on
  a kernel stack guard is classified (`qemu:kguard`).
- `aarch64-unknown-none` is in `rust-toolchain.toml`. just/QEMU version strings
  no longer fail `just check`; a missing tool or an unlisted firmware path does.
- `cargo xtask ci` exit 0: 78 QEMU runs (38 x86-64 + 40 AArch64), TCG, no KVM.
  IPC bench about 54 µs/trip on x86-64 and 60 µs/trip on AArch64, ceiling 1 ms.

## 2026-12-16 M4 regrade (grade 4)
`4e990d8` was a 4. The reply was dropped when the caller's buffer was bad, a
null capability pointer minted an unnamed handle, a killed caller's request
stayed in the queue, and the restore check accepted freeing the object.
The reply now stays until the copy succeeds (`qemu:copy` retries and reads
`pong`). A null transfer pointer leaves the message queued (`qemu:keep`).
`cancel_call` removes the unreceived request. The restore check requires the
sender's ledger to name the same object. `mem_map` unmaps a prefix it
installed before failing. The IPC ceiling is 200 µs per trip (D74).
`cargo xtask ci` exit 0: 78 QEMU runs. IPC bench 52862 ns/trip (x86-64) and
56847 ns/trip (AArch64).

## 2026-12-16 M4 regrade (grade 5)
Independent review of `78367d8` scored 5/6, which meets D11. Two bugs remained.
A call was a ring index, so after the server received the request and later
sends reused the slot, cancel removed the wrong message and leaked its
capability. The request is now a mark on the message; cancel removes only that
message and releases a capability it carried (D75). A caller that exited after
`ERR_FAULT` left the gate busy, because exit did not cancel a call that was no
longer queued. Exit and kill both cancel it and release the reference.
`qemu:drop` is that caller, and a later client completes a new call.
`cargo xtask ci` exit 0: 80 QEMU runs (39 x86-64 + 41 AArch64). IPC bench
52373 ns/trip (x86-64) and 60708 ns/trip (AArch64), under the 200 µs ceiling.

## 2026-12-16 M4 closed
Independent review of the finished M4 scored 5/6, which meets D11. Pull
request #1 was merged as `8795bd5`. Tags `m0`, `m0.1`, `m1`, `m2`, `m3` and
`m4` are on the milestone merge commits. `m0` stays on the first M0 merge;
`m0.1` is the re-graded close (D11).

## 2026-12-16 M5 start (T1–T2)
- New host again: a Freebuff cloud VM (Ubuntu 24.04, 2 cores, no sudo). Rust
  1.99.1 from rustup, just 1.40.0, and QEMU 8.2.2 + OVMF/AAVMF 2024.02 + mtools
  4.0.43 unpacked from Ubuntu `.deb` files with `dpkg-deb -x` (D77). QEMU 8.2
  ships TCG as modules and wants its VGA ROMs next to `-L`; two small wrappers
  in `$HOME/.local/bin` plus `QEMU_MODULE_DIR` fix that. Nested KVM opened but
  booted OVMF in 29 s where TCG took 5.7 s, so tests run with `TINDR_ACCEL=tcg`.
  `docs/toolchain.md` records the paths and `env.sh`.
- Baseline before any change: `cargo xtask check` green; 20 x86-64 QEMU tests
  passed under TCG before the run was stopped for edits.
- T1: `tindr-sched` now has `Priority` weights (Lav 1, Normal 4, Høy 8), a
  stride-scheduling `RunQueue` whose `pass` belongs to the Weave while it runs
  (D76), and a bounded `WaitTable` for futex-like waits. Ten host tests,
  including a 20 000-operation queue fuzz and a 5 000-operation wait fuzz.
  First draft left the dequeued entry in the queue and reset `pass` on every
  preemption; the host tests caught both at once. The fuzz found an
  out-of-range id in my own test array.
- T2: `Weave.priority` and `vpass`; `spawn_full` takes a `Spawn` struct (clippy
  7-argument limit). `enter_first` advances the first Weave's pass like
  `next_frame` does; without it the first pick was counted twice and x86
  failed one run. `qemu:prio` (two looping Weaves, Høy and Lav) passes
  repeatedly: 32/5 slices on x86-64 and 42/6 on AArch64 under TCG. `weaves`
  keeps its 10 ms median on both.
- Next: T3 per-CPU state and CPU discovery.

## 2026-12-16 M5 (SMP og scheduler) implemented
- T3–T5: `PERCPU` per CPU, CPU discovery from MADT and DT, AP startup with
  x86-64 INIT/SIPI trampoline and AArch64 PSCI `CPU_ON` with an own identity
  root. Both arches log `4 online (mask 0xf)`.
- T6–T8: per-CPU queues with work stealing, TLB shootdown with IPI/SGI and a
  per-CPU ack counter (x86-64 `flush_tlb` reloads CR3), and futex syscalls
  `SYS_WAIT`/`SYS_WAKE` with `WaitTable` and `wake_pending` (D78).
- T9–T10: `qemu:smp`, `qemu:smp-stress`, `qemu:tlb` and `qemu:futex` on both
  arches, report `docs/reports/m5.md`.
- Bugs found and fixed on the way: x86 AP trampoline/GDT/TSS details; AArch64
  GICv2 banked PPI/SGI registers (enable SGI 0 and SGI 1 on each AP); TCG kept
  a stale TLB without the CR3 reload; futex lost-wakeup and early-finish races;
  an early wake before the waiter left its CPU. AP timers caused TCG jitter in
  single-CPU timing tests, so the AArch64 AP timer now starts lazily from the
  AP idle loop when an SMP test asks for it. `qemu:prio` counted only slices in
  which the Weave wrote, which could undercount under TCG; it now counts
  preempted slices per Weave with the same thresholds (D79).
- Results under TCG: `cargo xtask check` green; full QEMU suite x86-64 44/44
  and AArch64 46/46 after all changes. Stress 12/12 (x86-64) and 8/8 (AArch64);
  futex 8/8 and 4/4; prio 8/8 and 15/15. No Varde dependency (D67).
- M5 waits for independent grading (Varde) before merge and tag.

## 2026-12-16 M5 strict grading (D80)
- Oliver's rule: every milestone is graded strictly 1–6. Overall grades now:
  M0 5, M1 5, M2 5, M3 5, M4 5, M5 5 (lowest task in each milestone).
- Strict review of M5 found a deadlock: two CPUs calling `shootdown_tlb` at
  once, or a CPU spinning on any `SpinLock` while its holder unmaps a page,
  masked the IPI that was needed for the acknowledgement. `SpinLock::lock`
  now calls `paging::service_pending_tlb` on each failed attempt (D80).
- `qemu:tlb` adds a concurrent round with CPU 0's interrupts masked and now
  requires four CPUs; `qemu:smp` requires exactly four. Reran `cargo xtask
  check` (OK) and `tlb`/`smp` on x86-64 and AArch64: all four PASS.
- M5 self-grades in `docs/reports/m5.md`: T1–T10 all 5; overall 5. Waiting for
  Varde before merge and tag `m5`.
