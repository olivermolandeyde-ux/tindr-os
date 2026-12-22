<!-- SPDX-License-Identifier: Apache-2.0 -->
# ZELQA brand mark

The official ZELQA logo, designed by Oliver Torden in 2026: a polished chrome
ribbon sphere with a bold stylised Z slash. Oliver owns the artwork and
licenses it with the project under Apache-2.0.

- `zelqa-logo.png` — the mark on a transparent ground, 1024×1024 RGBA.
- `zelqa-logo-tight.png` — the same mark cropped tight, 1024×1024 RGBA.

Since 2026-12-22 the desktop's mark is the new liquid-metal logo the owner
supplied (`zelqa-logo-2026-original.png`, `zelqa-mark-128.png`). The boot
screen still draws the older mark.

Both older PNGs are rendered from the vector reconstruction in
`crates/zelqa-gfx/src/logo.rs`. The boot screen does not blit these bitmaps:
it draws the mark with our own rasteriser, crisp at any size, with three
nested ribbon outlines for the chrome shading (D31, D89). See
`docs/third-party.md`.
