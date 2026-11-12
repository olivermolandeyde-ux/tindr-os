<!-- SPDX-License-Identifier: Apache-2.0 -->
# Tindr brand mark

The official Tindr logo, designed by Oliver Torden in 2026. Two white mountain
peaks (each a notched chevron) on a transparent background. Oliver owns the
artwork and licenses it with the project under Apache-2.0.

- `tindr-logo.png` — the original, 1536×1024 RGBA.
- `tindr-logo-tight.png` — a tight crop of the same file (no new design).

The boot screen does not blit these bitmaps. It draws a vector reconstruction
of the two peaks (`crates/tindr-gfx/src/logo.rs`) so the mark is crisp at any
size. See D31 and `docs/third-party.md`.
