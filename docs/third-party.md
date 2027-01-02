<!-- SPDX-License-Identifier: Apache-2.0 -->
# Third-party components

AGENTS.md part 8: third-party code is only allowed as host build tools, audited cryptography,
open-licensed fonts, official test suites and ports under `ports/`. The only third-party code
linked into ZELQA itself is the reviewed cryptography crate set in `crates/zelqa-net` (M13 TLS
1.3, D107) and the owner's own Varde runtime under `third_party/varde`; every other external crate is a host tool or host test dependency and is not
shipped in the kernel or the system image.

## Host build and test tools (not shipped)
| Component | License | Use |
|---|---|---|
| Rust toolchain 1.99.1 (rustc, cargo, rustfmt, clippy, `core` for UEFI targets) | MIT / Apache-2.0 | compiler; `core`/`compiler_builtins` are linked into UEFI binaries as the language runtime |
| rustup | MIT / Apache-2.0 | toolchain installer |
| just | CC0-1.0 | command runner |
| QEMU 10.0 | GPL-2.0 (and others) | emulator, run as a separate process |
| edk2 OVMF / AAVMF firmware (Debian 2025.02) | BSD-2-Clause-Patent | UEFI firmware inside QEMU only |
| mtools 4.0 | GPL-3.0 | building FAT32 ESP image files |
| gcc 13.3.0 / gcc-13-aarch64-linux-gnu 13.3.0 | GPL-3.0 with GCC runtime exception | compiling the M6 C test program and libc for x86-64 and AArch64 (host build tool, not shipped) |
| binutils-aarch64-linux-gnu 2.42 | GPL-3.0 | assembling AArch64 C programs and linking AArch64 C and Rust programs (host build tool, not shipped) |
| git | GPL-2.0 | version control |
| OpenSSL 3.0.13 | Apache-2.0 | generated the self-signed Ed25519 test certificate and key in `xtask/testdata/` once (not shipped) |
| WABT 1.0.42 | Apache-2.0 | host build tool used once to convert the WebAssembly spec `.wast` tests to the JSON/WASM/WAT fixtures under `crates/zelqa-wasm/tests/spec/`; not shipped in the kernel |
| rustls 0.23.49 + ring 0.17.14 (with their transitive crates, pinned in `Cargo.lock`) | Apache-2.0 OR ISC OR MIT; ring Apache-2.0 AND ISC | host-only TLS 1.3 test server for `net-tls` in `xtask` and the `zelqa-net` loopback interop test; not linked into ZELQA |

## Data from open standards (shipped)

| File | Origin | License |
|---|---|---|
| `crates/zelqa-woff/src/dictionary.bin` | The word list of RFC 7932 (Brotli), appendix A: 122,784 bytes, CRC-32 `5136cb04`. Every Brotli file may point into it, so no reader can do without it. | IETF Trust; the same list is MIT-licensed in Google's Brotli |
| The list of 121 changes in `crates/zelqa-woff/src/brotli.rs` | RFC 7932, appendix B, CRC-32 `3d965f81` as the RFC gives it. | IETF Trust |

`xtask/testdata/side.woff2` (not shipped) is a part of Source Serif 4 Bold (OFL 1.1, see
`assets/fonts/source-serif/OFL.txt`), packed for the browser's test page.

The readers themselves (Brotli, WOFF2, WOFF, TrueType, CFF, variations) are ZELQA's own, written from
the specifications. `fonttools` (MIT) and `brotli` (MIT) made the small test fonts once on the host.

## Shipped first-party source from Varde (same owner)

| Path | Origin | License |
|---|---|---|
| `third_party/varde/varde-wasm` | Varde's `no_std` WebAssembly decoder, validator and interpreter, copied from https://github.com/olivermolandeyde-ux/varde commit `7271f60`. | `LicenseRef-VTL-1.0` (VTL 1.0, Oliver Moland Eyde; see `third_party/varde/LICENSE`) |
| `third_party/varde/varde-rt` | The ABI constants of Varde's host contract 0.8, from the same commit. | `LicenseRef-VTL-1.0` |

Varde's `secrets/` directory was never cloned or read.

## Reviewed cryptography linked into `crates/zelqa-net` (D107), `crates/zelqa-package` (M14) and `crates/zelqa-update` (M15)

Used by the TLS client (1.3 and 1.2) (`crates/zelqa-net/src/tls.rs`) and the `net-tls` test program, and
by the M14 package format for SHA-256 and Ed25519 signature verification
(`crates/zelqa-package`, D108). `crates/zelqa-wpa` (Wi-Fi, WPA2) uses `pbkdf2`, `hmac`, `sha1`,
`aes` and `aes-kw`. No cryptography is implemented by ZELQA itself. Versions are
pinned in `Cargo.lock`.

| Crate | Version | License |
|---|---|---|
| `pbkdf2` | 0.12.2 | MIT OR Apache-2.0 |
| `sha1` | 0.10.7 | MIT OR Apache-2.0 |
| `aes-kw` | 0.2.1 | MIT OR Apache-2.0 |
| `x25519-dalek` | 2.0.1 | BSD-3-Clause |
| `ed25519-dalek` | 2.2.0 | BSD-3-Clause |
| `curve25519-dalek` | 4.1.3 | BSD-3-Clause |
| `curve25519-dalek-derive` | 0.1.1 | MIT/Apache-2.0 |
| `p256` | 0.13.2 | Apache-2.0 OR MIT |
| `ecdsa` | 0.16.9 | Apache-2.0 OR MIT |
| `elliptic-curve` | 0.13.8 | Apache-2.0 OR MIT |
| `primeorder` | 0.13.6 | Apache-2.0 OR MIT |
| `crypto-bigint` | 0.5.5 | Apache-2.0 OR MIT |
| `rfc6979` | 0.4.0 | Apache-2.0 OR MIT |
| `sec1` | 0.7.3 | Apache-2.0 OR MIT |
| `ff` | 0.13.1 | MIT/Apache-2.0 |
| `group` | 0.13.0 | MIT/Apache-2.0 |
| `base16ct` | 0.2.0 | Apache-2.0 OR MIT |
| `der` | 0.7.10 | Apache-2.0 OR MIT |
| `const-oid` | 0.9.6 | Apache-2.0 OR MIT |
| `ed25519` | 2.2.3 | Apache-2.0 OR MIT |
| `signature` | 2.2.0 | Apache-2.0 OR MIT |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 |
| `hmac` | 0.12.1 | MIT OR Apache-2.0 |
| `hkdf` | 0.12.4 | MIT OR Apache-2.0 |
| `digest` | 0.10.7 | MIT OR Apache-2.0 |
| `block-buffer` | 0.10.4 | MIT OR Apache-2.0 |
| `crypto-common` | 0.1.7 | MIT OR Apache-2.0 |
| `generic-array` | 0.14.7 | MIT |
| `typenum` | 1.20.1 | MIT OR Apache-2.0 |
| `chacha20poly1305` | 0.10.1 | Apache-2.0 OR MIT |
| `chacha20` | 0.9.1 | Apache-2.0 OR MIT |
| `cipher` | 0.4.4 | MIT OR Apache-2.0 |
| `poly1305` | 0.8.0 | Apache-2.0 OR MIT |
| `aead` | 0.5.2 | MIT OR Apache-2.0 |
| `universal-hash` | 0.5.1 | MIT OR Apache-2.0 |
| `inout` | 0.1.4 | MIT OR Apache-2.0 |
| `opaque-debug` | 0.3.1 | MIT OR Apache-2.0 |
| `subtle` | 2.6.1 | BSD-3-Clause |
| `cpufeatures` | 0.2.17 | MIT OR Apache-2.0 |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 |
| `rand_core` | 0.6.4 | MIT OR Apache-2.0 |
| `zeroize` | 1.9.2 | Apache-2.0 OR MIT |
| `zeroize_derive` | 1.5.0 | Apache-2.0 OR MIT |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 |
| `quote` | 1.0.47 | MIT OR Apache-2.0 |
| `syn` | 2.0.119 | MIT OR Apache-2.0 |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 |
| `webpki-roots` | 1.0.12 | CDLA-Permissive-2.0 (data: the root certificates of Mozilla's program, used by `zelqa-fetch` and shipped in the browser's process) |

`crates/zelqa-user` bruker `argon2` 0.5 (RustCrypto, MIT eller Apache-2.0) til å hashe
brukerens passord. Den er ikke koblet inn i systemet ennå.

## Test fixtures
| File | Origin | License |
|---|---|---|
| `xtask/testdata/foreign-rgb.png`, `foreign-rgba.png` | 64×64 gradient generated on the build host with Pillow (to prove the PNG reader refuses foreign PNGs). Generated data, no third-party content. | Apache-2.0 (ours) |
| `crates/zelqa-fdt/testdata/qemu-virt-acpi-off.dtb` | Device tree QEMU 10.0.13 generates for `-machine virt,acpi=off -m 512M -smp 2` (`dumpdtb`), trimmed to its blocks (header `totalsize` set to 7752). Machine description data produced by the tool, no code. | Generated data (QEMU is GPL-2.0; the output is a hardware description) |
| `xtask/testdata/tls-cert.der`, `tls-key.der` | Self-signed Ed25519 certificate for DNS `zelqa.test` and `localhost` with its PKCS#8 private key, generated once with OpenSSL 3.0.13 for the host TLS test server and `net-tls` (test-only; never used outside tests). | Apache-2.0 (generated data, ours) |
| `xtask/testdata/package-root.pub`, `package-signing.key` | Test-only Ed25519 root public key (32 raw bytes) and its signing seed (32 raw bytes), generated once with OpenSSL 3.0.13 (`genpkey -algorithm ED25519`) for M14 package tests and the signed test app package in the kernel build. The kernel embeds only the public key; the test signing key never ships in a real image (D108). | Apache-2.0 (generated data, ours) |
| `crates/zelqa-wasm/tests/spec/` | 48 official WebAssembly 1.0 core tests from `WebAssembly/spec` tag `wg-1.0` (`test/core/*.wast`), converted with WABT 1.0.42 to JSON, `.wasm` and `.wat` fixtures; old `assert_return_canonical_nan`/`arithmetic_nan` assertions were rewritten to the current `nan:canonical`/`nan:arithmetic` syntax before conversion. `elem.wast` is omitted because WABT rejects its old elem syntax; `LICENSE` and `README.md` in that folder give provenance. | Apache-2.0 |

## Ported programs under `ports/` (M19 T7)

| Path | Origin | License |
|---|---|---|
| `ports/sbase/` | `cat.c`, `head.c`, `uniq.c`, `arg.h`, `text.h`, `libutil/*.c` and `LICENSE` copied unchanged from sbase commit `c546c3a5724c81cee9a11d816a38ccdf17472129` (https://git.suckless.org/sbase). `util.h` is trimmed to the declarations used; `uniq.c` initialises `loff` to 0 for `-Werror=maybe-uninitialized`. Built with `sdk/zelqa-cc` into the initrd and tested by the `ports` QEMU test on x86-64 and AArch64. See `ports/sbase/README.md`. | MIT |

## Project artwork (first-party)
Oliver's own work, licensed with the project. Not third-party, but recorded here
so the origin of every shipped asset is in one place (AGENTS.md part 8).

| File | Origin | License |
|---|---|---|
| `assets/brand/zelqa-logo.png` | The ZELQA mark designed by the owner (Oliver), 2026-12-22 version, white on a transparent ground, 1024×1024 RGBA. The system draws it from `zelqa-mark-512.alpha` (D140), not from this file. | Apache-2.0 (Oliver-provided) |
| `assets/brand/zelqa-logo-tight.png` | Tight square crop of the same mark (no new design). | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans-Thin.otf` | Fjord Sans Thin (weight 100), designed by Oliver Torden in 2026. CFF outlines and GPOS kerning, 90 glyphs. On 2026-12-23 the figure one got a foot and 2, 4, 6 and 9 were redrawn (`figures.py`, run on the OTFs after `build.py`) in all three weights, at his wish. He owns the typeface. Flattened to polygons at build time (D34). | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans-Regular.otf` | Fjord Sans Regular (weight 400), same family and origin. | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans-Bold.otf` | Fjord Sans Bold (weight 700), same family and origin. | Apache-2.0 (Oliver-provided) |
| `assets/fonts/fjord-sans/FjordSans.glyphs` | Glyphs source for the Regular cut (build scripts and previews sit beside it and are not shipped in the kernel). | Apache-2.0 (Oliver-provided) |
| `assets/fonts/tt-test/ZelqaTest.ttf` | ZelqaTest, our own 14-glyph TrueType test font built by `assets/fonts/tt-test/build.py` from first-party polygons, quadratic contours and one scaled composite glyph, with cmap formats 4 and 12. Used by the M10 T2 TrueType tests and the `gfx` showcase (D97); the build script is not shipped in the kernel. | Apache-2.0 (first-party) |
| `assets/jpeg/zelqa-demo.jpg`, `zelqa-gray.jpg`, `zelqa-full.jpg` (+ `.ppm` references) | Our own baseline JPEG fixtures built by `assets/jpeg/build.py` with the Python standard library from deterministic pixel formulas: 64x48 YCbCr 4:2:0 colour gradient with flat patches, 37x23 grayscale with DRI = 2, and 32x24 YCbCr 4:4:4 colour bars. Used by the M18 JPEG tests and the `media` QEMU test; the build script is not shipped in the kernel. | Apache-2.0 (first-party) |
| `assets/jpeg/base-*.jpg`, `prog-*.jpg` | Our own test pictures (the demo picture scaled to 101x67), saved as baseline and progressive JPEG with Pillow/libjpeg on the host. `large.jpg` is a two-colour 3000x1400 picture made the same way. Only used by the JPEG tests. | Apache-2.0 (first-party) |
| `assets/wav/zelqa-demo.wav` | Our own 48 kHz 16-bit stereo WAV demo (0.5 s: 440 Hz at amplitude 8000, then 660 Hz at amplitude 6000) built by `assets/wav/build.py` with the Python standard library. Used by the M18 WAV tests and the `audio` QEMU test; the build script is not shipped in the kernel. | Apache-2.0 (first-party) |
| `assets/wasm/wasi-demo.wasm` | Our own 1093-byte WASI preview1 demo module built by `assets/wasm/build.py` with the Python standard library: checks `argc == 2`, `args_get`, `clock_time_get`, `random_get`, 23 f32/f64 results (ceil/floor/trunc/nearest/sqrt, subnormals, signs and NaN quieting) against exact bit patterns, writes `hello from wasm` on fd 1 and exits 0. Used by the M19 T5 `wasm` QEMU test; the build script is not shipped in the kernel. | Apache-2.0 (first-party) |
| `assets/png/zelqa-demo.png` | Our own 64x64 RGBA PNG badge (blue/teal diagonal ribbons, rounded transparent corners, all five row filters) built by `assets/png/build.py` with the Python standard library. Used by the M10 T3 `gfx` showcase (D98); the build script is not shipped in the kernel. | Apache-2.0 (first-party) |

## Wallpaper

| Component | Origin | Use |
|---|---|---|
| `assets/wallpaper/zelqa-gull.jpg`, `zelqa-titan.jpg`, `zelqa-honning.jpg`, `zelqa-fjell.jpg`, `zelqa-krom.jpg` | Supplied by the owner (Oliver) on 2026-12-23 as images in chat, 2000x1250; put in place by `assets/wallpaper/build.py` | the desktop background; selectable in Settings |
| `assets/wallpaper/zelqa-thumbs-112x70.rgb` | Made from the five wallpapers above: centre crop to 8:5, scaled to 112x70 (Lanczos), raw RGB, in the order of `look::WALLPAPERS` | small pictures in Settings |
| `assets/png/zelqa-side-fjord.png`, `zelqa-side-fjell.png` | Made from the owner's wallpapers `zelqa-fjell.jpg` and `zelqa-gull.jpg`: centre crop to 8:5, 640x400, 128 colours | pictures on the built-in web pages |
| `assets/brand/zelqa-mark-original.png`, `zelqa-mark-512.alpha` | ZELQA's logo, supplied by the owner (Oliver) on 2026-12-22; the `.alpha` file is its shape with the black background removed | boot screen, panic screen and top bar |
| `assets/icons/zelqa-window-buttons*` | Three round window buttons supplied by the owner (Oliver) on 2026-12-22 as an image in chat; cut out with a circular mask and scaled to 64×64 | minimise, maximise and close |
| `assets/icons/apps/*.png`, `assets/icons/zelqa-apps.rgba` | 21 app icons supplied by the owner (Oliver) on 2026-12-23 in `zelqa_icons-2.zip`; cut to the tile and scaled by `assets/icons/apps/build.py` | dock, icon column, search and file lists; the ones without an app yet are kept for later |
| `assets/icons/*` | Icon and control sheets supplied by the owner (Oliver) on 2026-12-22 | dock, icon column, window buttons, pointer |

## JetBrains Mono

| Component | Origin | Licence | Use |
|---|---|---|---|
| `assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf` | JetBrains Mono, unmodified, supplied by the owner (Oliver) on 2026-12-22; `OFL.txt` and `AUTHORS.txt` sit next to it | SIL Open Font License 1.1 | the original, kept for reference |
| `assets/fonts/jetbrains-mono/JetBrainsMono-*.otf` | JetBrains Mono from Google Fonts (`ofl/jetbrainsmono`), regular and bold cut from the variable font, letters ZELQA uses, no hinting; made by `assets/fonts/source-serif/build.py` | SIL Open Font License 1.1 | terminal, editor and `monospace` on web pages |
| `assets/fonts/source-serif/SourceSerif4-*.otf` | Source Serif 4 from Google Fonts (`ofl/sourceserif4`), regular, bold and italic, cut the same way; `OFL.txt` sits next to them | SIL Open Font License 1.1 | `serif` on web pages and for programs that ask for it |

## Inter

| Path | What | License | Use |
|---|---|---|---|
| `assets/fonts/inter/Inter-*.otf` | Inter 4.0 (https://github.com/rsms/inter), regular and semibold, the letters ZELQA uses, scaled to 1000 units, no hinting; made by `assets/fonts/inter/build.py`; `OFL.txt` sits next to them | SIL Open Font License 1.1 | text in the windows of apps (asked for by the owner, 2026-12-23) |

## Noto Color Emoji

| Path | What | License | Use |
|---|---|---|---|
| `assets/fonts/noto-color-emoji/NotoColorEmoji.ttf` | Noto Color Emoji by Google, from the npm package `@fontsource/noto-color-emoji` 6.0.1. Unpacked and with only the tables ZELQA reads, contents unchanged; made by `build.py` beside it (`fonttools` and `brotli` on the host). `OFL.txt` sits next to it | SIL Open Font License 1.1 | faces, flags and other coloured signs on web pages |

## html5lib tests

| Path | What | License | Use |
|---|---|---|---|
| `crates/zelqa-browser/html5lib/*.dat` | The official collection of pages and the trees they come to, copied unchanged from `html/syntax/parsing/resources` of https://github.com/web-platform-tests/wpt (commit 4ad746aa). `LICENSE.txt` sits next to them | 3-Clause BSD | tests of the HTML reader on the host; nothing of it is in the system |
| `crates/zelqa-browser/src/html5/names.rs` | The names of letters and what they stand for, from the table in § 13.5 of the HTML standard | data of the standard | `&name;` on web pages |

## Noto for all languages

| Path | What | License | Use |
|---|---|---|---|
| `assets/fonts/noto-world/*.woff2` | Noto Sans for 34 scripts, and Noto Serif Tibetan, from the npm packages `@fontsource-variable/noto-*` and `@fontsource/noto-*` 6.0, already cut into small files and copied as they are; chosen by `build.py` beside them. `OFL.txt` and `COPYRIGHTS.txt` sit next to them | SIL Open Font License 1.1 | letters the system's own fonts lack, on web pages |

## Honning- og kromtegningen

| Path | What | License | Use |
|---|---|---|---|
| `crates/zelqa-varde/src/material.rs` | Written here in Rust for the processor, with the light, colours and numbers of the liquid shader in Varde's preview (`crates/varde-cli/assets/ide.html`, same owner) | Apache-2.0; the reference is VTL 1.0 | `material honey\|metal` on a canvas |

## Bakgrunn til senere

`design/wallpaper/source/12-natt.jpg` and `13-dag.jpg` (2472x1600): one fjord by night and by day, made by the owner (Oliver)
with Google Gemini on 2026-12-23; not yet shown anywhere.

## Flere bilder til senere

Made by the owner (Oliver) with Google Gemini on 2026-12-23. The wallpapers 12, 13 and 15 to
19 are copied to `assets/wallpaper/` by `assets/wallpaper/build.py` and can be chosen as the
background; the arrow of pointer sheet
`design/icons/source/14-pekere.jpg` can be chosen as the pointer (`assets/pointers/build.py`).
The other pictures are not shown yet.

| Path | What |
|---|---|
| `design/wallpaper/source/15-*.jpg` to `19-*.jpg`, `28-velkomst-hytte.jpg` | wallpapers and a picture for a welcome screen |
| `design/avatars/source/*.jpg` | six animal profile pictures, shown small in Settings (`assets/avatars/build.py`) |
| `design/icons/source/20-*.jpg`, `21-*.jpg` | an empty and a full wastebasket |

## Filikoner

| Path | What | License | Use |
|---|---|---|---|
| `design/icons/source/*.jpg` | File icons on a green ground, made by the owner (Oliver) with Google Gemini on 2026-12-23 and supplied for ZELQA | owner-supplied, under Google's terms for Gemini output | the pictures of files and folders in Filer, cut out and shrunk to `assets/icons/zelqa-files.rgba` by `assets/icons/files/build.py` |

## HTTPS to real sites (24 December 2026)

For certificate chains and the ciphers servers use: RSA and P-384 signatures and AES-128-GCM,
in `crates/zelqa-net`. ZELQA only verifies with `rsa`, and never holds an RSA private key, so
the timing advisory against that crate's private-key operations does not apply.

| Crate | Version | License |
| --- | --- | --- |
| `rsa` | 0.9.10 | MIT OR Apache-2.0 |
| `p384` | 0.13.1 | Apache-2.0 OR MIT |
| `aes-gcm` | 0.10.3 | Apache-2.0 OR MIT |
| `aes` | 0.8.4 | MIT OR Apache-2.0 |
| `ghash` | 0.5.1 | Apache-2.0 OR MIT |
| `polyval` | 0.6.2 | Apache-2.0 OR MIT |
| `ctr` | 0.9.2 | MIT OR Apache-2.0 |
| `pkcs1` | 0.7.5 | Apache-2.0 OR MIT |
| `num-bigint-dig` | 0.8.6 | MIT OR Apache-2.0 |
| `num-integer` | 0.1.47 | MIT OR Apache-2.0 |
| `num-iter` | 0.1.46 | MIT OR Apache-2.0 |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 |
| `libm` | 0.2.16 | MIT |
| `spin` | 0.9.9 | MIT |
| `lazy_static` | 1.5.1 | MIT OR Apache-2.0 |
| `smallvec` | 1.16.7 | MIT OR Apache-2.0 |
| `rand` | 0.8.8 | MIT OR Apache-2.0 |
| `rand_chacha` | 0.3.1 | MIT OR Apache-2.0 |
| `ppv-lite86` | 0.2.21 | MIT OR Apache-2.0 |
| `zerocopy` | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT |

Surfy-jobben (`.github/workflows/surfy.yml`) bruker `actions/checkout` (MIT) og, ved
passordinnlogging, `sshpass` (GPL-2.0) på GitHubs maskin. Ingen av delene følger med i ZELQA
eller installeres på serveren.

## Intels Wi-Fi-fastvare

`third_party/firmware/iwlwifi/iwlwifi-bz-b0-fm-c0-c107.ucode` er Intels egen fil for Wi-Fi-
kortet BE201, hentet uendret fra `linux-firmware` (gitlab.com/kernel-firmware/linux-firmware,
6569e83). SHA-256 `75117e1bc7139e1aae3aff8af24a1118ad3f286e9473b547bedfde29868044d1`.
Lisensen ligger ved siden av (`LICENCE.iwlwifi-firmware`): den kan sendes videre i binær form,
uendret, med opphavsrettsteksten, og skal ikke analyseres bakover. Den kjører på
nettkortet, ikke på prosessoren.

## Lydene

`assets/sounds/start.wav` (oppstart) og `assets/sounds/notice.wav` (varsel) er levert av
Oliver 25. desember 2026 («ZELQA_Startup_01_Horizon» og
«ZELQA_Notification_02_Double_v2»), for bruk i ZELQA. De er her gjort om fra 24 til 16 bit
uten annen endring.

`crates/zelqa-konto` bruker `ed25519-dalek` 2 (BSD-3-Clause, alt i bruk i `zelqa-package`) til å sjekke
signaturen fra kontotjenesten.

## Prøver for nettleseren (ikke i repoet)

- **test262** (BSD-3-Clause, tc39) og **Web Platform Tests** (BSD-3-Clause) er de offisielle
  prøvesamlingene for JavaScript og nettsider. De hentes ved siden av repoet og kjøres på
  verten. Ingen av filene ligger her.
- **Node** og **Chromium** (Playwright) lager fasiten til egne prøver: `.txt`-filene i
  `crates/zelqa-js/testdata` og `crates/zelqa-page/testdata`. Bare det de skriver ut, brukes.
- `sha1` og `sha2` (MIT/Apache-2.0, alt i bruk) regner ut `crypto.subtle.digest` på sider.

## Unicode-egenskaper for regulære uttrykk

`assets/unicode/props.bin` sier hvilke tegn som har hver egenskap (`\p{L}`, `\p{Script=Greek}` …).
Den er laget av `assets/unicode/build.cjs` på verten ut fra Unicode 17 (Unicode License v3),
hentet med npm-pakkene `@unicode/unicode-17.0.0`, `unicode-property-aliases-ecmascript` og
`unicode-property-value-aliases-ecmascript` (alle MIT). Pakkene ligger ikke i repoet.

## Prøvebilder i `zelqa-pictures`

| Path | What | License | Use |
|---|---|---|---|
| `crates/zelqa-pictures/testdata/` | Our own test pictures, written by `build.py` with Pillow (MIT-CMU) on the host, which also gives the expected pixels | our own | tests only |

## Språk og klokker for `Intl`
`crates/zelqa-js/src/intl.bin` (1,0 MB) sier hvordan 104 språk skriver tall, datoer, lister og navn, og hva
klokka er i alle tidssoner. Den er laget av skriptene i `crates/zelqa-js/testdata/intl` på verten:
- Språkene er data fra CLDR (Unicode License v3), spurt gjennom det standardiserte `Intl` i Chromium og Node.
  Det er fakta om språkene, ikke kode. Koden som bruker dem (`intl.js`, `lib_intl.rs`), er vår egen.
- Tidssonene er fra IANAs tidssonebase, utgave 2026f, som er fri (public domain).
- `crates/zelqa-browser/testdata/ways.txt` er svar fra **python-bidi** (LGPL, kjørt på verten; ingenting av koden er med) på
  tilfeldige linjer i begge skriveretninger, for å prøve vår egen utgave av UAX #9.
