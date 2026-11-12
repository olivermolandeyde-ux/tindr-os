// SPDX-License-Identifier: Apache-2.0
//! The boot, panic and exception screens. Pure functions of their inputs and the
//! canvas size, so they can be golden-tested on the host.

use crate::{Canvas, Color, FP, Rect, Style, Typeface, mix, rgb, scale_for, system_fonts};
use tindr_design::{Appearance, radius, type_scale as ts};

/// What the boot screen shows.
#[derive(Debug, Clone, Copy)]
pub struct BootScreen<'a> {
    pub appearance: Appearance,
    /// Small line at the bottom, e.g. "Tindr 0.1 · x86-64".
    pub caption: &'a str,
    /// Progress in thousandths (0..=1000).
    pub progress: u32,
}

/// The line under the mark: Norwegian letters, so a broken font shows at once.
pub const TAGLINE: &str = "Blåbærsyltetøy æøå ÆØÅ";

/// Far and near ridge lines, as thousandths of (width, height). Drawn for Tindr: a calm
/// mountain skyline with one clear peak (the "tind").
const FAR_RIDGE: [(i32, i32); 9] = [
    (0, 800),
    (110, 760),
    (230, 785),
    (360, 730),
    (470, 770),
    (600, 715),
    (740, 765),
    (870, 735),
    (1000, 775),
];
const NEAR_RIDGE: [(i32, i32); 10] = [
    (0, 875),
    (140, 850),
    (260, 868),
    (400, 820),
    (520, 845),
    (640, 772),
    (720, 830),
    (830, 812),
    (930, 846),
    (1000, 835),
];

fn color_of(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn ridge<const N: usize>(c: &Canvas<'_>, pts: &[(i32, i32); N]) -> [(i32, i32); N] {
    let (w, h) = (i64::from(c.width()), i64::from(c.height()));
    pts.map(|(x, y)| {
        (
            (i64::from(x) * w * i64::from(FP) / 1000) as i32,
            (i64::from(y) * h * i64::from(FP) / 1000) as i32,
        )
    })
}

/// Draws the boot screen.
pub fn boot_screen(c: &mut Canvas<'_>, s: &BootScreen<'_>) {
    let p = s.appearance.palette();
    let (w, h) = (c.width(), c.height());
    let k = scale_for(w as u32, h as u32) as i32;
    c.vertical_gradient(Rect::new(0, 0, w, h), p.background_top, p.background_bottom);

    // Mountains: a hazy far ridge, then the near ridge with a fine line of glacier light.
    let far = ridge(c, &FAR_RIDGE);
    c.fill_below(&far, p.surface_raised, 150);
    let near = ridge(c, &NEAR_RIDGE);
    c.fill_below(&near, p.background_bottom, 255);
    c.stroke(&near, 3 * FP * k / 2, p.accent, 150);
    // The peak: a small glacier-blue mark above the highest point.
    let (px, py) = near[5];
    c.fill_round_rect(
        Rect::new(px / FP - 2 * k, py / FP - 14 * k, 4 * k, 4 * k),
        2 * k,
        p.accent_strong,
        255,
    );

    // Official mark (two notched peaks), a smaller wordmark, the tagline and the
    // progress bar, as a centred lockup in the sky above the ridges.
    let cx = w * FP / 2;
    let logo_w = 420 * k;
    let logo_h = crate::logo::height_for_width(logo_w);
    let mark = Style {
        size: ts::DISPLAY * k as u32,
        weight: ts::WEIGHT_BOLD,
        tracking: ts::TRACKING_DISPLAY,
    };
    let tag = Style {
        size: ts::TITLE * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let gap_logo = 36 * k;
    let gap_tag = 20 * k;
    let gap_bar = 36 * k;
    let mark_h = ts::DISPLAY as i32 * k;
    let tag_h = ts::TITLE as i32 * k;
    let bar_h = 4 * k;
    let stack_h = logo_h + gap_logo + mark_h + gap_tag + tag_h + gap_bar + bar_h;
    // Optical centre of the lockup, a little above the middle of the screen and
    // well clear of the far ridge (~71 % down).
    let mid = h * 38 / 100;
    let logo_top = mid - stack_h / 2;
    crate::logo::draw(c, w / 2 - logo_w / 2, logo_top, logo_w, p.text);

    let mark_base = logo_top + logo_h + gap_logo + mark_h;
    c.text_centred("Tindr", cx, mark_base * FP, &mark, p.text);
    let tag_base = mark_base + gap_tag + tag_h;
    c.text_centred(TAGLINE, cx, tag_base * FP, &tag, p.text_muted);

    let bar_w = 200 * k;
    let bar = Rect::new(w / 2 - bar_w / 2, tag_base + gap_bar, bar_w, bar_h);
    c.fill_round_rect(bar, 2 * k, p.line, 255);
    let filled = bar_w * s.progress.min(1000) as i32 / 1000;
    if filled > 0 {
        c.fill_round_rect(
            Rect {
                w: filled.max(4 * k),
                ..bar
            },
            2 * k,
            p.accent,
            255,
        );
    }

    let cap = Style {
        size: ts::CAPTION * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY * 4,
    };
    c.text_centred(s.caption, cx, (h - 22 * k) * FP, &cap, p.text_muted);
}

/// A general-purpose register shown on the exception screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reg<'a> {
    pub name: &'a str,
    pub value: u64,
}

/// Extra fields when the stop screen is an unexpected exception (T7).
#[derive(Debug, Clone, Copy)]
pub struct ExceptionInfo<'a> {
    /// Short Norwegian description, e.g. "Ugyldig instruksjon".
    pub kind: &'a str,
    pub vector: u64,
    /// Faulting address (CR2 / FAR); 0 when the exception has none.
    pub addr: u64,
    /// Program counter as an offset from a known symbol for tests, or the
    /// raw PC in production.
    pub pc: u64,
    pub regs: &'a [Reg<'a>],
}

/// What the panic / exception screen shows.
#[derive(Debug, Clone, Copy)]
pub struct PanicScreen<'a> {
    pub appearance: Appearance,
    /// The panic message (or a one-line exception summary).
    pub message: &'a str,
    /// Where it happened (file:line), or an empty string.
    pub location: &'a str,
    /// Whether the panic was also written to a serial console (changes the help text, so the
    /// screen never points to a console that does not exist).
    pub serial: bool,
    /// When `Some`, the stop is an unexpected exception: vector, address and registers.
    pub exception: Option<ExceptionInfo<'a>>,
}

/// Title and help text of the panic screen (Norwegian, decision D21).
pub const PANIC_TITLE: &str = "Tindr har stoppet";
pub const PANIC_HELP: &str =
    "Start maskinen på nytt. De samme detaljene er også skrevet til seriekonsollen.";
/// Help text when there is no serial console: the screen is the only record.
pub const PANIC_HELP_NO_SERIAL: &str =
    "Start maskinen på nytt. Ta et bilde av skjermen hvis feilen kommer igjen.";

/// Labels on the exception fact row.
pub const EXC_VECTOR: &str = "Vektor";
pub const EXC_ADDR: &str = "Adresse";
pub const EXC_PC: &str = "pc";
pub const EXC_REGS: &str = "Register";
pub const EXC_WHERE: &str = "Sted";
pub const EXC_WHAT: &str = "Hva skjedde";

/// Fixture for `test=exception-screen` (D33). The kernel preloads these GPRs,
/// then executes an undefined instruction whose address is the `pc` symbol
/// (so the offset drawn on the screen is 0). Absolute PC and SP are written
/// only to the serial log, because they depend on the load address.
pub const EXCEPTION_TEST_KIND_X86: &str = "Ugyldig instruksjon";
pub const EXCEPTION_TEST_VECTOR_X86: u64 = 6;
pub const EXCEPTION_TEST_KIND_A64: &str = "Udefinert instruksjon";
/// ESR.EC = 0, IL = 1, ISS = 0: the syndrome of `udf #0`.
pub const EXCEPTION_TEST_VECTOR_A64: u64 = 0x0200_0000;
pub const EXCEPTION_TEST_REGS_X86: &[Reg<'static>] = &[
    Reg {
        name: "rax",
        value: 0xA0A0_0000_0000_0001,
    },
    Reg {
        name: "rbx",
        value: 0xA0A0_0000_0000_0002,
    },
    Reg {
        name: "rcx",
        value: 0xA0A0_0000_0000_0003,
    },
    Reg {
        name: "rdx",
        value: 0xA0A0_0000_0000_0004,
    },
    Reg {
        name: "rsi",
        value: 0xA0A0_0000_0000_0005,
    },
    Reg {
        name: "rdi",
        value: 0xA0A0_0000_0000_0006,
    },
    Reg {
        name: "rbp",
        value: 0xA0A0_0000_0000_0007,
    },
    Reg {
        name: "rsp",
        value: 0xA0A0_0000_0000_0010,
    },
    Reg {
        name: "r8",
        value: 0xA0A0_0000_0000_0008,
    },
    Reg {
        name: "r9",
        value: 0xA0A0_0000_0000_0009,
    },
    Reg {
        name: "r10",
        value: 0xA0A0_0000_0000_000A,
    },
    Reg {
        name: "r11",
        value: 0xA0A0_0000_0000_000B,
    },
    Reg {
        name: "r12",
        value: 0xA0A0_0000_0000_000C,
    },
    Reg {
        name: "r13",
        value: 0xA0A0_0000_0000_000D,
    },
    Reg {
        name: "r14",
        value: 0xA0A0_0000_0000_000E,
    },
    Reg {
        name: "r15",
        value: 0xA0A0_0000_0000_000F,
    },
];
pub const EXCEPTION_TEST_REGS_A64: &[Reg<'static>] = &[
    Reg {
        name: "x0",
        value: 0xA0A0_0000_0000_0000,
    },
    Reg {
        name: "x1",
        value: 0xA0A0_0000_0000_0001,
    },
    Reg {
        name: "x2",
        value: 0xA0A0_0000_0000_0002,
    },
    Reg {
        name: "x3",
        value: 0xA0A0_0000_0000_0003,
    },
    Reg {
        name: "x4",
        value: 0xA0A0_0000_0000_0004,
    },
    Reg {
        name: "x5",
        value: 0xA0A0_0000_0000_0005,
    },
    Reg {
        name: "x6",
        value: 0xA0A0_0000_0000_0006,
    },
    Reg {
        name: "x7",
        value: 0xA0A0_0000_0000_0007,
    },
    Reg {
        name: "x8",
        value: 0xA0A0_0000_0000_0008,
    },
    Reg {
        name: "x9",
        value: 0xA0A0_0000_0000_0009,
    },
    Reg {
        name: "x10",
        value: 0xA0A0_0000_0000_000A,
    },
    Reg {
        name: "x11",
        value: 0xA0A0_0000_0000_000B,
    },
    Reg {
        name: "x12",
        value: 0xA0A0_0000_0000_000C,
    },
    Reg {
        name: "x13",
        value: 0xA0A0_0000_0000_000D,
    },
    Reg {
        name: "x14",
        value: 0xA0A0_0000_0000_000E,
    },
    Reg {
        name: "x15",
        value: 0xA0A0_0000_0000_000F,
    },
];

fn hex_u64(v: u64, buf: &mut [u8; 16]) -> &str {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for i in 0..16 {
        buf[i] = DIGITS[((v >> (60 - 4 * i)) & 0xF) as usize];
    }
    core::str::from_utf8(buf).unwrap_or("????????????????")
}

/// Draws the stop screen: a typographic full-bleed composition with the official
/// mark, a clear title, a content-sized detail panel, and — for an unexpected
/// exception — vector, address and registers.
pub fn panic_screen(c: &mut Canvas<'_>, s: &PanicScreen<'_>) {
    let p = s.appearance.palette();
    let (w, h) = (c.width(), c.height());
    let k = scale_for(w as u32, h as u32) as i32;
    let deep = color_of(mix(rgb(p.panic_background), rgb(p.background_bottom), 150));
    c.vertical_gradient(Rect::new(0, 0, w, h), p.panic_background, deep);

    // A full-height accent at the left edge. The faint mark in the upper right
    // is drawn after the panel is placed, so it sits in the open sky and is
    // not clipped by the card edge.
    c.fill_rect(Rect::new(0, 0, 8 * k, h), p.panic_accent);

    let left = 8 * k + 56 * k;
    let right = 56 * k;
    let content_w = w - left - right;
    let muted = color_of(mix(rgb(p.panic_background), rgb(p.panic_text), 175));
    let rule = color_of(mix(rgb(p.panic_background), rgb(p.panic_text), 48));

    let display = Style {
        size: ts::DISPLAY * k as u32,
        weight: ts::WEIGHT_BOLD,
        tracking: ts::TRACKING_DISPLAY,
    };
    let body = Style {
        size: ts::TITLE * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let label = Style {
        size: ts::CAPTION * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY * 3,
    };
    let mono = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: 0,
    };
    let help_style = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };

    let logo_w = 88 * k;
    let logo_h = crate::logo::height_for_width(logo_w);
    let help = if s.serial {
        PANIC_HELP
    } else {
        PANIC_HELP_NO_SERIAL
    };
    let help_line = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
    let help_h = wrap_advance(help, &help_style, content_w * FP, help_line * FP) / FP;

    let pad = 32 * k;
    let inner_w = content_w - 2 * pad;
    let body_line = (ts::TITLE * ts::LINE_HEIGHT / 1000) as i32 * k;
    let message = s
        .exception
        .map(|e| e.kind)
        .filter(|k| !k.is_empty())
        .unwrap_or(s.message);
    // Ordinary panics: message and location share a row so the wide panel is not a void.
    let split = s.exception.is_none() && !s.location.is_empty();
    let col_gutter = 32 * k;
    let msg_w = if split {
        (inner_w - col_gutter) / 2
    } else {
        inner_w
    };
    let msg_h = wrap_advance(message, &body, msg_w * FP, body_line * FP) / FP;
    let loc_h = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
    let mut inner_h = 22 * k + msg_h;
    if !s.location.is_empty() && !split {
        inner_h += 24 * k + 18 * k + loc_h;
    } else if split {
        inner_h = inner_h.max(22 * k + loc_h);
    }
    let fact_h = 16 * k + 18 * k + 22 * k;
    let mut cols = 2;
    let mut row_h = 0;
    let mut name_col = 0;
    if let Some(exc) = s.exception {
        inner_h += 16 * k + fact_h;
        row_h = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
        name_col = exc
            .regs
            .iter()
            .map(|r| system_fonts().measure(r.name, &mono))
            .max()
            .unwrap_or(0);
        let hex_w = system_fonts().measure("0123456789abcdef", &mono);
        let cell_w = name_col / FP + 12 * k + hex_w / FP + 20 * k;
        cols = (inner_w / cell_w.max(1)).clamp(2, 4);
        let rows = (exc.regs.len() as i32 + cols - 1) / cols;
        inner_h += 20 * k + 22 * k + rows * row_h;
    }

    let header_h = logo_h + 28 * k + ts::DISPLAY as i32 * k;
    let gap = 36 * k;
    let panel_h = pad + inner_h + pad;
    let foot_h = k + 28 * k + help_h;
    let stack_h = header_h + gap + panel_h + gap + foot_h;
    // Optical centre: a little above the geometric middle.
    let top = ((h - stack_h) * 45 / 100).max(32 * k);

    crate::logo::draw(c, left, top, logo_w, p.panic_text);
    let title_base = top + logo_h + 28 * k + ts::DISPLAY as i32 * k;
    c.text(
        PANIC_TITLE,
        left * FP,
        title_base * FP,
        &display,
        p.panic_text,
    );

    let panel = Rect::new(left, title_base + gap, content_w, panel_h);
    // Faint mark in the upper-right sky, sized to sit fully above the card.
    let sky_top = 24 * k;
    let sky_h = (panel.y - 16 * k - sky_top).max(0);
    let mut wm_w = (560 * k).min(w * 52 / 100);
    let mut wm_h = crate::logo::height_for_width(wm_w);
    if sky_h > 0 && wm_h > sky_h {
        wm_w = (i64::from(sky_h) * i64::from(crate::logo::W) / i64::from(crate::logo::H)) as i32;
        wm_h = crate::logo::height_for_width(wm_w);
    }
    if wm_w > 0 && wm_h > 0 && sky_h > 0 {
        let wm = color_of(mix(rgb(p.panic_background), rgb(p.panic_text), 40));
        let wm_y = sky_top + (sky_h - wm_h).max(0) / 5;
        crate::logo::draw(c, w - 40 * k - wm_w, wm_y, wm_w, wm);
    }
    c.fill_round_rect(panel, radius::LARGE as i32 * k, p.panic_surface, 255);

    let ix = panel.x + pad;
    let mut y = panel.y + pad;
    let surface_muted = color_of(mix(rgb(p.panic_surface), rgb(p.panic_text), 175));
    let surface_label = color_of(mix(rgb(p.panic_surface), rgb(p.panic_text), 140));
    c.text(EXC_WHAT, ix * FP, y * FP, &label, surface_label);
    if split {
        c.text(
            EXC_WHERE,
            (ix + msg_w + col_gutter) * FP,
            y * FP,
            &label,
            surface_label,
        );
    }
    y += 22 * k;
    let after_msg = c.text_wrapped(
        message,
        ix * FP,
        y * FP,
        msg_w * FP,
        body_line * FP,
        &body,
        p.panic_text,
    ) / FP;
    if split {
        c.text(
            s.location,
            (ix + msg_w + col_gutter) * FP,
            y * FP,
            &mono,
            surface_muted,
        );
    }
    y = after_msg;

    if !s.location.is_empty() && !split {
        y += 24 * k;
        c.text(EXC_WHERE, ix * FP, y * FP, &label, surface_label);
        y += 18 * k;
        c.text(s.location, ix * FP, y * FP, &mono, surface_muted);
        y += loc_h;
    }

    if let Some(exc) = s.exception {
        y += 16 * k;
        let facts = [
            (EXC_VECTOR, exc.vector),
            (EXC_ADDR, exc.addr),
            (EXC_PC, exc.pc),
        ];
        let gutter = 12 * k;
        let fact_w = (inner_w - 2 * gutter) / 3;
        let tile = color_of(mix(rgb(p.panic_surface), rgb(p.panic_text), 16));
        for (i, (name, val)) in facts.iter().enumerate() {
            let x = ix + i as i32 * (fact_w + gutter);
            c.fill_round_rect(
                Rect::new(x, y, fact_w, fact_h),
                radius::MEDIUM as i32 * k,
                tile,
                255,
            );
            c.text(
                name,
                (x + 14 * k) * FP,
                (y + 16 * k) * FP,
                &label,
                surface_label,
            );
            let mut buf = [0u8; 16];
            let hex = hex_u64(*val, &mut buf);
            c.text(
                hex,
                (x + 14 * k) * FP,
                (y + 16 * k + 22 * k) * FP,
                &mono,
                p.panic_text,
            );
        }
        y += fact_h + 20 * k;
        c.text(EXC_REGS, ix * FP, y * FP, &label, surface_label);
        y += 22 * k;
        for (i, r) in exc.regs.iter().enumerate() {
            let col = i as i32 % cols;
            let row = i as i32 / cols;
            let x = ix + col * (inner_w / cols);
            let ry = y + row * row_h;
            c.text(r.name, x * FP, ry * FP, &mono, surface_muted);
            let mut buf = [0u8; 16];
            let hex = hex_u64(r.value, &mut buf);
            c.text(
                hex,
                x * FP + name_col + 12 * k * FP,
                ry * FP,
                &mono,
                p.panic_text,
            );
        }
    }

    let help_y = panel.y + panel.h + gap + 28 * k;
    c.fill_rect(Rect::new(left, help_y - 28 * k, content_w, k), rule);
    c.text_wrapped(
        help,
        left * FP,
        help_y * FP,
        content_w * FP,
        help_line * FP,
        &help_style,
        muted,
    );
}

/// Vertical advance of [`Canvas::text_wrapped`] for `text` at `max_width`.
fn wrap_advance(text: &str, style: &Style, max_width: i32, line_height: i32) -> i32 {
    let mut y = 0;
    for paragraph in text.split('\n') {
        let mut line: Option<(usize, usize)> = None;
        for word in paragraph.split(' ').filter(|w| !w.is_empty()) {
            let ws = word.as_ptr() as usize - paragraph.as_ptr() as usize;
            let we = ws + word.len();
            line = match line {
                None => Some((ws, we)),
                Some((ls, _)) if system_fonts().measure(&paragraph[ls..we], style) <= max_width => {
                    Some((ls, we))
                }
                Some(_) => {
                    y += line_height;
                    Some((ws, we))
                }
            };
        }
        y += line_height;
    }
    y
}

/// What the screen console shows (the kernel log when there is no serial port).
#[derive(Debug, Clone, Copy)]
pub struct ConsoleScreen<'a> {
    pub appearance: Appearance,
    /// Small caption next to the wordmark in the header, e.g. "logg".
    pub title: &'a str,
    /// Quiet meta line on the right of the header, e.g. "Tindr 0.0.1 · x86-64".
    pub caption: &'a str,
}

/// Lines and bytes per line the screen console keeps (128 bytes fit the smallest screen).
pub type ConsoleLines = crate::log_lines::LogLines<64, 128>;

/// Draws the screen console: a compact header (wordmark, title, and a quiet meta
/// line on the right) and a surface sheet that grows with the log. A short log
/// stays a tight card under the header so the background can breathe; a log that
/// overflows fills down to the bottom margin, with the newest line at the bottom
/// and the oldest visible lines fading at the top.
pub fn console_screen<'l>(
    c: &mut Canvas<'_>,
    s: &ConsoleScreen<'_>,
    lines: impl Iterator<Item = &'l str>,
) {
    let p = s.appearance.palette();
    let (w, h) = (c.width(), c.height());
    let k = scale_for(w as u32, h as u32) as i32;
    c.vertical_gradient(Rect::new(0, 0, w, h), p.background_top, p.background_bottom);

    let margin = 28 * k;
    let mark = Style {
        size: ts::TITLE * k as u32,
        weight: ts::WEIGHT_BOLD,
        tracking: 0,
    };
    let header_base = margin + 16 * k;
    let after = c.text("Tindr", margin * FP, header_base * FP, &mark, p.text);
    let cap = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let after_title = c.text(
        s.title,
        after + 10 * k * FP,
        header_base * FP,
        &cap,
        p.text_muted,
    );
    let foot = Style {
        size: ts::CAPTION * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let cap_w = system_fonts().measure(s.caption, &foot);
    c.text(
        s.caption,
        (w - margin) * FP - cap_w,
        header_base * FP,
        &foot,
        p.text_muted,
    );
    let rule_y = header_base + 10 * k;
    let rule_w = after_title / FP - margin;
    if rule_w > 0 {
        c.fill_rect(Rect::new(margin, rule_y, rule_w, k), p.line);
    }

    let body = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let line_h = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
    let inset = 16 * k;
    let sheet_top = rule_y + 16 * k;
    let sheet_max_bot = h - margin;
    let max_inner = sheet_max_bot - sheet_top - 2 * inset;
    if line_h <= 0 || max_inner < line_h {
        return;
    }

    let mut stored = [""; 64];
    let mut n = 0usize;
    for line in lines {
        if n < stored.len() {
            stored[n] = line;
            n += 1;
        }
    }
    if n == 0 {
        return;
    }

    let max_rows = (max_inner / line_h) as usize;
    let overflow = n > max_rows;
    let shown = if overflow {
        &stored[n - max_rows..n]
    } else {
        &stored[..n]
    };
    let sheet_h = 2 * inset + shown.len() as i32 * line_h;
    let sheet = Rect::new(margin, sheet_top, w - 2 * margin, sheet_h);
    c.fill_round_rect(sheet, radius::MEDIUM as i32 * k, p.surface, 255);

    let text_x = sheet.x + inset;
    let first_base = sheet.y + inset + line_h;
    let last_base = sheet.y + sheet.h - inset;
    if overflow {
        let fade_rows = 4;
        let mut y = last_base;
        for (i, line) in shown.iter().rev().enumerate() {
            if y < first_base {
                break;
            }
            let rows_from_top = (y - first_base) / line_h;
            let base = if i == 0 { p.text } else { p.text_muted };
            let color = if rows_from_top < fade_rows {
                let a = (255 * (rows_from_top + 1) / (fade_rows + 1)) as u8;
                color_of(mix(rgb(p.surface), rgb(base), a))
            } else {
                base
            };
            c.text(line, text_x * FP, y * FP, &body, color);
            y -= line_h;
        }
    } else {
        let mut y = first_base;
        for (i, line) in shown.iter().enumerate() {
            let color = if i + 1 == shown.len() {
                p.text
            } else {
                p.text_muted
            };
            c.text(line, text_x * FP, y * FP, &body, color);
            y += line_h;
        }
    }
}

/// The lines `test=screen-console` writes (also rendered on the host for the golden): more
/// than fit on screen, Norwegian letters, and one line too long for the console's width.
pub fn write_console_test(out: &mut impl core::fmt::Write) -> core::fmt::Result {
    for i in 1..=40 {
        writeln!(out, "skjermkonsoll: linje {i} av 40, æøå ÆØÅ")?;
    }
    let long = "en svært lang linje som er lengre enn konsollens bredde og derfor blir kuttet, ";
    writeln!(out, "{long}{long}")?;
    write!(out, "siste linje uten linjeskift")
}
