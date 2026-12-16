// SPDX-License-Identifier: Apache-2.0
//! The boot, panic and exception screens. Pure functions of their inputs and the
//! canvas size, so they can be golden-tested on the host.

use crate::{Canvas, Color, FP, Rect, Style, Typeface, mix, rgb, scale_for, system_fonts};
use zelqa_design::{Appearance, radius, type_scale as ts};

/// What the boot screen shows.
#[derive(Debug, Clone, Copy)]
pub struct BootScreen<'a> {
    pub appearance: Appearance,
    /// Small line at the bottom, e.g. "ZELQA 0.1 · x86-64".
    pub caption: &'a str,
    /// Progress in thousandths (0..=1000).
    pub progress: u32,
}

/// The line under the mark: Norwegian letters, so a broken font shows at once.
pub const TAGLINE: &str = "Blåbærsyltetøy æøå ÆØÅ";

/// Far and near ridge lines, as thousandths of (width, height). Drawn for ZELQA: a calm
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

    // Official mark (the chrome ribbon orb with a Z slash), a smaller wordmark,
    // the tagline and the progress bar, as a centred lockup in the sky above the
    // ridges.
    let cx = w * FP / 2;
    let logo_w = 240 * k;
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
    let gap_logo = 24 * k;
    let gap_tag = 16 * k;
    let gap_bar = 28 * k;
    let mark_h = ts::DISPLAY as i32 * k;
    let tag_h = ts::TITLE as i32 * k;
    let bar_h = 4 * k;
    let stack_h = logo_h + gap_logo + mark_h + gap_tag + tag_h + gap_bar + bar_h;
    // Optical centre of the lockup, a little above the middle of the screen and
    // well clear of the far ridge (~71 % down).
    let mid = h * 38 / 100;
    let logo_top = mid - stack_h / 2;
    let highlight = color_of(mix(rgb(p.text), 0xFFFFFF, 160));
    crate::logo::draw_chrome(
        c,
        w / 2 - logo_w / 2,
        logo_top,
        logo_w,
        p.text_muted,
        p.text,
        highlight,
    );

    let mark_base = logo_top + logo_h + gap_logo + mark_h;
    c.text_centred("ZELQA", cx, mark_base * FP, &mark, p.text);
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
    /// Program counter (RIP / ELR).
    pub pc: u64,
    pub regs: &'a [Reg<'a>],
    /// Label on the program-counter tile (`rip` / `elr`).
    pub pc_label: &'a str,
    /// Label on the fault-address tile (`cr2` / `far`).
    pub addr_label: &'a str,
    /// When `Some`, ESR is drawn as its own field, decoded into EC and ISS.
    pub esr: Option<u64>,
    /// When true, the ISS hex on the ESR strip is masked in the golden compare (D40).
    pub mask_iss: bool,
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
pub const PANIC_TITLE: &str = "ZELQA har stoppet";
pub const PANIC_HELP: &str =
    "Start maskinen på nytt. De samme detaljene er også skrevet til seriekonsollen.";
/// Help text when there is no serial console: the screen is the only record.
pub const PANIC_HELP_NO_SERIAL: &str =
    "Start maskinen på nytt. Ta et bilde av skjermen hvis feilen kommer igjen.";

/// Labels on the exception fact row.
pub const EXC_VECTOR: &str = "Vektor";
pub const EXC_ADDR: &str = "Adresse";
pub const EXC_PC: &str = "pc";
pub const EXC_PC_X86: &str = "rip";
pub const EXC_PC_A64: &str = "elr";
pub const EXC_ADDR_X86: &str = "cr2";
pub const EXC_ADDR_A64: &str = "far";
pub const EXC_ESR: &str = "ESR";
pub const EXC_REGS: &str = "Register";
pub const EXC_WHERE: &str = "Sted";
pub const EXC_WHAT: &str = "Hva skjedde";
pub const EXC_ISS: &str = "ISS";

/// A known unmapped address used by `test=exception-fault`. It sits far above any
/// RAM or MMIO window the kernel maps, so a store there is a page fault / data abort
/// at a stable, documented VA (D40).
pub const EXCEPTION_FAULT_VA: u64 = 0x0000_0BAD_CAFE_0000;

/// Fixture GPRs for `test=exception-screen`. The kernel preloads these, then executes
/// an undefined instruction. Load-dependent values (RIP/ELR, SP, RBP/x29, x30,
/// RFLAGS/SPSR) are the real ones, drawn on screen and asserted on serial; only their
/// glyph rectangles are masked in the golden compare (D40).
pub const EXCEPTION_TEST_KIND_X86: &str = "Ugyldig instruksjon";
pub const EXCEPTION_TEST_VECTOR_X86: u64 = 6;
pub const EXCEPTION_TEST_KIND_A64: &str = "Udefinert instruksjon";
/// VBAR offset of Current EL, SPx, Synchronous (the slot `udf` takes from the kernel).
pub const EXCEPTION_TEST_VECTOR_A64: u64 = 0x200;
/// ESR.EC = 0, IL = 1, ISS = 0: the syndrome of `udf #0`.
pub const EXCEPTION_TEST_ESR_A64: u64 = 0x0200_0000;

pub const EXCEPTION_FAULT_KIND_X86: &str = "Sidefeil";
pub const EXCEPTION_FAULT_VECTOR_X86: u64 = 14;
pub const EXCEPTION_FAULT_KIND_A64: &str = "Dataavbrudd";
pub const EXCEPTION_FAULT_VECTOR_A64: u64 = 0x200;

/// Kernel code and data selectors on the exception screen (x86-64 GDT).
pub const EXCEPTION_CS: u64 = 0x08;
pub const EXCEPTION_SS: u64 = 0x10;

const fn pattern(n: u64) -> u64 {
    0xA0A0_0000_0000_0000 | n
}

/// Preloaded general-purpose registers for `test=exception-screen` (not rbp/rsp).
pub const EXCEPTION_TEST_GPRS_X86: &[Reg<'static>] = &[
    Reg {
        name: "rax",
        value: pattern(0x01),
    },
    Reg {
        name: "rbx",
        value: pattern(0x02),
    },
    Reg {
        name: "rcx",
        value: pattern(0x03),
    },
    Reg {
        name: "rdx",
        value: pattern(0x04),
    },
    Reg {
        name: "rsi",
        value: pattern(0x05),
    },
    Reg {
        name: "rdi",
        value: pattern(0x06),
    },
    Reg {
        name: "r8",
        value: pattern(0x08),
    },
    Reg {
        name: "r9",
        value: pattern(0x09),
    },
    Reg {
        name: "r10",
        value: pattern(0x0A),
    },
    Reg {
        name: "r11",
        value: pattern(0x0B),
    },
    Reg {
        name: "r12",
        value: pattern(0x0C),
    },
    Reg {
        name: "r13",
        value: pattern(0x0D),
    },
    Reg {
        name: "r14",
        value: pattern(0x0E),
    },
    Reg {
        name: "r15",
        value: pattern(0x0F),
    },
];

/// Same as [`EXCEPTION_TEST_GPRS_X86`], but `r8` holds the known fault address.
pub const EXCEPTION_FAULT_GPRS_X86: &[Reg<'static>] = &[
    Reg {
        name: "rax",
        value: pattern(0x01),
    },
    Reg {
        name: "rbx",
        value: pattern(0x02),
    },
    Reg {
        name: "rcx",
        value: pattern(0x03),
    },
    Reg {
        name: "rdx",
        value: pattern(0x04),
    },
    Reg {
        name: "rsi",
        value: pattern(0x05),
    },
    Reg {
        name: "rdi",
        value: pattern(0x06),
    },
    Reg {
        name: "r8",
        value: EXCEPTION_FAULT_VA,
    },
    Reg {
        name: "r9",
        value: pattern(0x09),
    },
    Reg {
        name: "r10",
        value: pattern(0x0A),
    },
    Reg {
        name: "r11",
        value: pattern(0x0B),
    },
    Reg {
        name: "r12",
        value: pattern(0x0C),
    },
    Reg {
        name: "r13",
        value: pattern(0x0D),
    },
    Reg {
        name: "r14",
        value: pattern(0x0E),
    },
    Reg {
        name: "r15",
        value: pattern(0x0F),
    },
];

/// Preloaded x0–x28 for `test=exception-screen` (not x29/x30, which follow the frame).
pub const EXCEPTION_TEST_GPRS_A64: &[Reg<'static>] = &[
    Reg {
        name: "x0",
        value: pattern(0x00),
    },
    Reg {
        name: "x1",
        value: pattern(0x01),
    },
    Reg {
        name: "x2",
        value: pattern(0x02),
    },
    Reg {
        name: "x3",
        value: pattern(0x03),
    },
    Reg {
        name: "x4",
        value: pattern(0x04),
    },
    Reg {
        name: "x5",
        value: pattern(0x05),
    },
    Reg {
        name: "x6",
        value: pattern(0x06),
    },
    Reg {
        name: "x7",
        value: pattern(0x07),
    },
    Reg {
        name: "x8",
        value: pattern(0x08),
    },
    Reg {
        name: "x9",
        value: pattern(0x09),
    },
    Reg {
        name: "x10",
        value: pattern(0x0A),
    },
    Reg {
        name: "x11",
        value: pattern(0x0B),
    },
    Reg {
        name: "x12",
        value: pattern(0x0C),
    },
    Reg {
        name: "x13",
        value: pattern(0x0D),
    },
    Reg {
        name: "x14",
        value: pattern(0x0E),
    },
    Reg {
        name: "x15",
        value: pattern(0x0F),
    },
    Reg {
        name: "x16",
        value: pattern(0x10),
    },
    Reg {
        name: "x17",
        value: pattern(0x11),
    },
    Reg {
        name: "x18",
        value: pattern(0x12),
    },
    Reg {
        name: "x19",
        value: pattern(0x13),
    },
    Reg {
        name: "x20",
        value: pattern(0x14),
    },
    Reg {
        name: "x21",
        value: pattern(0x15),
    },
    Reg {
        name: "x22",
        value: pattern(0x16),
    },
    Reg {
        name: "x23",
        value: pattern(0x17),
    },
    Reg {
        name: "x24",
        value: pattern(0x18),
    },
    Reg {
        name: "x25",
        value: pattern(0x19),
    },
    Reg {
        name: "x26",
        value: pattern(0x1A),
    },
    Reg {
        name: "x27",
        value: pattern(0x1B),
    },
    Reg {
        name: "x28",
        value: pattern(0x1C),
    },
];

/// Same as [`EXCEPTION_TEST_GPRS_A64`], but `x16` holds the known fault address.
pub const EXCEPTION_FAULT_GPRS_A64: &[Reg<'static>] = &[
    Reg {
        name: "x0",
        value: pattern(0x00),
    },
    Reg {
        name: "x1",
        value: pattern(0x01),
    },
    Reg {
        name: "x2",
        value: pattern(0x02),
    },
    Reg {
        name: "x3",
        value: pattern(0x03),
    },
    Reg {
        name: "x4",
        value: pattern(0x04),
    },
    Reg {
        name: "x5",
        value: pattern(0x05),
    },
    Reg {
        name: "x6",
        value: pattern(0x06),
    },
    Reg {
        name: "x7",
        value: pattern(0x07),
    },
    Reg {
        name: "x8",
        value: pattern(0x08),
    },
    Reg {
        name: "x9",
        value: pattern(0x09),
    },
    Reg {
        name: "x10",
        value: pattern(0x0A),
    },
    Reg {
        name: "x11",
        value: pattern(0x0B),
    },
    Reg {
        name: "x12",
        value: pattern(0x0C),
    },
    Reg {
        name: "x13",
        value: pattern(0x0D),
    },
    Reg {
        name: "x14",
        value: pattern(0x0E),
    },
    Reg {
        name: "x15",
        value: pattern(0x0F),
    },
    Reg {
        name: "x16",
        value: EXCEPTION_FAULT_VA,
    },
    Reg {
        name: "x17",
        value: pattern(0x11),
    },
    Reg {
        name: "x18",
        value: pattern(0x12),
    },
    Reg {
        name: "x19",
        value: pattern(0x13),
    },
    Reg {
        name: "x20",
        value: pattern(0x14),
    },
    Reg {
        name: "x21",
        value: pattern(0x15),
    },
    Reg {
        name: "x22",
        value: pattern(0x16),
    },
    Reg {
        name: "x23",
        value: pattern(0x17),
    },
    Reg {
        name: "x24",
        value: pattern(0x18),
    },
    Reg {
        name: "x25",
        value: pattern(0x19),
    },
    Reg {
        name: "x26",
        value: pattern(0x1A),
    },
    Reg {
        name: "x27",
        value: pattern(0x1B),
    },
    Reg {
        name: "x28",
        value: pattern(0x1C),
    },
];

/// Fills the x86-64 exception-screen register grid in the same order the kernel draws.
/// Variable registers ([`variable_reg`]) are left as `0` so a host golden can mask them.
pub fn fill_x86_regs(gprs: &[Reg<'static>], addr: u64, out: &mut [Reg<'static>; 21]) {
    const ORDER: [&str; 21] = [
        "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rbp", "rsp", "r8", "r9", "r10", "r11", "r12",
        "r13", "r14", "r15", "rip", "rflags", "cr2", "cs", "ss",
    ];
    for (slot, name) in out.iter_mut().zip(ORDER) {
        let value = match name {
            "rip" | "rflags" | "rbp" | "rsp" => 0,
            "cr2" => addr,
            "cs" => EXCEPTION_CS,
            "ss" => EXCEPTION_SS,
            _ => reg_value(gprs, name).unwrap_or(0),
        };
        *slot = Reg { name, value };
    }
}

/// Fills the AArch64 exception-screen register grid in the same order the kernel draws.
/// Variable registers are left as `0` so a host golden can mask them.
pub fn fill_a64_regs(gprs: &[Reg<'static>], addr: u64, esr: u64, out: &mut [Reg<'static>; 36]) {
    const ORDER: [&str; 36] = [
        "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13",
        "x14", "x15", "x16", "x17", "x18", "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26",
        "x27", "x28", "x29", "x30", "sp", "elr", "spsr", "esr", "far",
    ];
    for (slot, name) in out.iter_mut().zip(ORDER) {
        let value = match name {
            "x29" | "x30" | "sp" | "elr" | "spsr" => 0,
            "esr" => esr,
            "far" => addr,
            _ => reg_value(gprs, name).unwrap_or(0),
        };
        *slot = Reg { name, value };
    }
}

/// Register names whose hex glyphs depend on the load address or the live stack (D40).
pub fn variable_reg(name: &str) -> bool {
    matches!(
        name,
        "rip" | "elr" | "rsp" | "sp" | "rbp" | "x29" | "x30" | "rflags" | "spsr"
    )
}

/// Looks up a register in a fixture list.
pub fn reg_value(regs: &[Reg<'_>], name: &str) -> Option<u64> {
    regs.iter().find(|r| r.name == name).map(|r| r.value)
}

/// ESR.EC, bits 31:26.
pub fn esr_ec(esr: u64) -> u64 {
    (esr >> 26) & 0x3f
}

/// ESR.ISS, bits 24:0.
pub fn esr_iss(esr: u64) -> u64 {
    esr & 0x01ff_ffff
}

/// Short Norwegian (or conventional) name for an ESR exception class.
pub fn esr_ec_name(ec: u64) -> &'static str {
    match ec {
        0x00 => "ukjent årsak",
        0x15 => "SVC",
        0x20 => "IABT, nedre EL",
        0x21 => "IABT",
        0x24 => "DABT, nedre EL",
        0x25 => "DABT",
        0x2c => "FPU",
        _ => "ukjent",
    }
}

fn write_str(buf: &mut [u8], n: &mut usize, s: &str) {
    let b = s.as_bytes();
    buf[*n..*n + b.len()].copy_from_slice(b);
    *n += b.len();
}

fn hex_digits(v: u64, digits: usize, buf: &mut [u8]) -> &str {
    const D: &[u8; 16] = b"0123456789abcdef";
    for i in 0..digits {
        buf[i] = D[((v >> (4 * (digits - 1 - i))) & 0xF) as usize];
    }
    core::str::from_utf8(&buf[..digits]).unwrap_or("?")
}

fn hex_u64(v: u64, buf: &mut [u8; 16]) -> &str {
    hex_digits(v, 16, buf)
}

/// "EC 00  ukjent årsak" (or another class name).
pub fn format_esr_ec(esr: u64, buf: &mut [u8; 40]) -> &str {
    let mut n = 0;
    write_str(buf, &mut n, "EC ");
    let mut hx = [0u8; 2];
    let h = hex_digits(esr_ec(esr), 2, &mut hx);
    write_str(buf, &mut n, h);
    write_str(buf, &mut n, "  ");
    write_str(buf, &mut n, esr_ec_name(esr_ec(esr)));
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

/// Seven hex digits of ISS (25 bits).
pub fn format_esr_iss(esr: u64, buf: &mut [u8; 8]) -> &str {
    hex_digits(esr_iss(esr), 7, buf)
}

/// A rectangle of pixels to ignore in a golden compare (D40).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaskRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// Enough slots for the PC tile, the variable registers, and the ISS hex.
pub const EXCEPTION_MASK_MAX: usize = 16;

fn hex_glyph_mask(x: i32, baseline: i32, style: &Style, digits: &str) -> MaskRect {
    let w = system_fonts().measure(digits, style);
    let size = style.size as i32;
    MaskRect {
        x: x - 1,
        y: baseline - size - 1,
        w: w / FP + 2,
        h: size + 3,
    }
}

fn push_mask(out: &mut [MaskRect], n: &mut usize, m: MaskRect) {
    if *n < out.len() && m.w > 0 && m.h > 0 {
        out[*n] = m;
        *n += 1;
    }
}

/// Draws the stop screen: a typographic full-bleed composition with the official
/// mark, a clear title, a content-sized detail panel, and — for an unexpected
/// exception — vector, address, registers and (on AArch64) a decoded ESR.
pub fn panic_screen(c: &mut Canvas<'_>, s: &PanicScreen<'_>) {
    let mut unused = [MaskRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; EXCEPTION_MASK_MAX];
    let (w, h) = (c.width(), c.height());
    let layout = PanicLayout::new(w, h, s);
    layout.draw(c, s, &mut unused);
}

/// Glyph rectangles of values that vary with the load address (D40). Host goldens
/// use placeholders in these boxes; QEMU captures show the live values.
pub fn exception_masks(w: i32, h: i32, s: &PanicScreen<'_>) -> [MaskRect; EXCEPTION_MASK_MAX] {
    let mut out = [MaskRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; EXCEPTION_MASK_MAX];
    let layout = PanicLayout::new(w, h, s);
    layout.record_masks(s, &mut out);
    out
}

/// How many leading mask rects in [`exception_masks`] are in use (non-empty).
pub fn mask_count(masks: &[MaskRect]) -> usize {
    masks.iter().take_while(|m| m.w > 0 && m.h > 0).count()
}

struct PanicLayout {
    k: i32,
    left: i32,
    content_w: i32,
    pad: i32,
    gap: i32,
    inner_w: i32,
    logo_w: i32,
    logo_h: i32,
    top: i32,
    title_base: i32,
    panel: Rect,
    split: bool,
    col_gutter: i32,
    msg_w: i32,
    body_line: i32,
    loc_h: i32,
    help_line: i32,
    help_h: i32,
    fact_y: i32,
    fact_h: i32,
    fact_gutter: i32,
    fact_w: i32,
    esr_y: i32,
    esr_h: i32,
    reg_label_y: i32,
    reg_y: i32,
    cols: i32,
    row_h: i32,
    name_col: i32,
    help_y: i32,
    display: Style,
    body: Style,
    label: Style,
    mono: Style,
    help_style: Style,
}

impl PanicLayout {
    fn new(w: i32, h: i32, s: &PanicScreen<'_>) -> Self {
        let k = scale_for(w as u32, h as u32) as i32;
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
        let left = 8 * k + 56 * k;
        let right = 56 * k;
        let content_w = w - left - right;
        let help = if s.serial {
            PANIC_HELP
        } else {
            PANIC_HELP_NO_SERIAL
        };
        let help_line = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
        let help_h = wrap_advance(help, &help_style, content_w * FP, help_line * FP) / FP;
        let body_line = (ts::TITLE * ts::LINE_HEIGHT / 1000) as i32 * k;
        let loc_h = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
        let fact_h = 16 * k + 18 * k + 22 * k;
        let esr_h = fact_h;
        let col_gutter = 32 * k;

        let message = s
            .exception
            .map(|e| e.kind)
            .filter(|knd| !knd.is_empty())
            .unwrap_or(s.message);
        let split = s.exception.is_none() && !s.location.is_empty();

        let mut pad = 32 * k;
        let mut gap = 36 * k;
        let mut logo_w = 88 * k;
        let mut laid = Self::measure(
            w, h, s, k, left, content_w, pad, gap, logo_w, split, col_gutter, message, body_line,
            loc_h, fact_h, esr_h, help_line, help_h, display, body, label, mono, help_style,
        );
        if laid.top + laid.stack_h() > h - 16 * k {
            pad = 24 * k;
            gap = 24 * k;
            logo_w = 72 * k;
            laid = Self::measure(
                w, h, s, k, left, content_w, pad, gap, logo_w, split, col_gutter, message,
                body_line, loc_h, fact_h, esr_h, help_line, help_h, display, body, label, mono,
                help_style,
            );
        }
        laid
    }

    fn stack_h(&self) -> i32 {
        let header_h = self.logo_h + 28 * self.k + ts::DISPLAY as i32 * self.k;
        let panel_h = self.panel.h;
        let foot_h = self.k + 28 * self.k + self.help_h;
        header_h + self.gap + panel_h + self.gap + foot_h
    }

    #[allow(clippy::too_many_arguments)]
    fn measure(
        _w: i32,
        h: i32,
        s: &PanicScreen<'_>,
        k: i32,
        left: i32,
        content_w: i32,
        pad: i32,
        gap: i32,
        logo_w: i32,
        split: bool,
        col_gutter: i32,
        message: &str,
        body_line: i32,
        loc_h: i32,
        fact_h: i32,
        esr_h: i32,
        help_line: i32,
        help_h: i32,
        display: Style,
        body: Style,
        label: Style,
        mono: Style,
        help_style: Style,
    ) -> Self {
        let inner_w = content_w - 2 * pad;
        let logo_h = crate::logo::height_for_width(logo_w);
        let msg_w = if split {
            (inner_w - col_gutter) / 2
        } else {
            inner_w
        };
        let msg_h = wrap_advance(message, &body, msg_w * FP, body_line * FP) / FP;
        let mut inner_h = 22 * k + msg_h;
        if !s.location.is_empty() && !split {
            inner_h += 24 * k + 18 * k + loc_h;
        } else if split {
            inner_h = inner_h.max(22 * k + loc_h);
        }

        let mut cols = 2;
        let mut row_h = 0;
        let mut name_col = 0;
        let mut esr_extra = 0;
        if let Some(exc) = s.exception {
            inner_h += 16 * k + fact_h;
            if exc.esr.is_some() {
                esr_extra = 12 * k + esr_h;
                inner_h += esr_extra;
            }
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
        let panel_h = pad + inner_h + pad;
        let foot_h = k + 28 * k + help_h;
        let stack_h = header_h + gap + panel_h + gap + foot_h;
        let top = ((h - stack_h) * 45 / 100)
            .max(16 * k)
            .min((h - stack_h).max(8 * k));
        let title_base = top + logo_h + 28 * k + ts::DISPLAY as i32 * k;
        let panel = Rect::new(left, title_base + gap, content_w, panel_h);
        let ix = panel.x + pad;
        let mut y = panel.y + pad + 22 * k + msg_h;
        if !s.location.is_empty() && !split {
            y += 24 * k + 18 * k + loc_h;
        }
        let mut fact_y = 0;
        let fact_gutter = 12 * k;
        let fact_w = (inner_w - 2 * fact_gutter) / 3;
        let mut esr_y = 0;
        let mut reg_label_y = 0;
        let mut reg_y = 0;
        if s.exception.is_some() {
            y += 16 * k;
            fact_y = y;
            y += fact_h;
            if s.exception.and_then(|e| e.esr).is_some() {
                y += 12 * k;
                esr_y = y;
                y += esr_h;
            }
            y += 20 * k;
            reg_label_y = y;
            y += 22 * k;
            reg_y = y;
        }
        let help_y = panel.y + panel.h + gap + 28 * k;
        let _ = (ix, esr_extra);
        Self {
            k,
            left,
            content_w,
            pad,
            gap,
            inner_w,
            logo_w,
            logo_h,
            top,
            title_base,
            panel,
            split,
            col_gutter,
            msg_w,
            body_line,
            loc_h,
            help_line,
            help_h,
            fact_y,
            fact_h,
            fact_gutter,
            fact_w,
            esr_y,
            esr_h,
            reg_label_y,
            reg_y,
            cols,
            row_h,
            name_col,
            help_y,
            display,
            body,
            label,
            mono,
            help_style,
        }
    }

    fn fact_x(&self, i: i32) -> i32 {
        self.panel.x + self.pad + i * (self.fact_w + self.fact_gutter)
    }

    fn record_masks(&self, s: &PanicScreen<'_>, out: &mut [MaskRect]) -> usize {
        let mut n = 0;
        let Some(exc) = s.exception else {
            return 0;
        };
        let k = self.k;
        // PC tile value (always load-dependent). Address and vector are stable in our tests.
        let pc_x = self.fact_x(2) + 14 * k;
        let pc_base = self.fact_y + 16 * k + 22 * k;
        let mut buf = [0u8; 16];
        let hex = hex_u64(exc.pc, &mut buf);
        push_mask(out, &mut n, hex_glyph_mask(pc_x, pc_base, &self.mono, hex));
        if exc.mask_iss
            && let Some(esr) = exc.esr
        {
            let mut iss = [0u8; 8];
            let iss_s = format_esr_iss(esr, &mut iss);
            let iss_x = self.panel.x + self.pad + self.inner_w
                - 14 * k
                - system_fonts().measure(iss_s, &self.mono) / FP;
            let iss_base = self.esr_y + 16 * k + 22 * k;
            push_mask(
                out,
                &mut n,
                hex_glyph_mask(iss_x, iss_base, &self.mono, iss_s),
            );
        }
        for (i, r) in exc.regs.iter().enumerate() {
            // The ESR register includes ISS, which is load-independent in class
            // but not in the fault-status bits of a live data abort (D40).
            if !variable_reg(r.name) && !(exc.mask_iss && r.name == "esr") {
                continue;
            }
            let col = i as i32 % self.cols;
            let row = i as i32 / self.cols;
            let x = self.panel.x + self.pad + col * (self.inner_w / self.cols);
            let ry = self.reg_y + row * self.row_h;
            let mut buf = [0u8; 16];
            let hex = hex_u64(r.value, &mut buf);
            let hx = x + self.name_col / FP + 12 * k;
            push_mask(out, &mut n, hex_glyph_mask(hx, ry, &self.mono, hex));
        }
        n
    }

    fn draw(&self, c: &mut Canvas<'_>, s: &PanicScreen<'_>, masks: &mut [MaskRect]) {
        let p = s.appearance.palette();
        let (w, h) = (c.width(), c.height());
        let k = self.k;
        let deep = color_of(mix(rgb(p.panic_background), rgb(p.background_bottom), 150));
        c.vertical_gradient(Rect::new(0, 0, w, h), p.panic_background, deep);
        c.fill_rect(Rect::new(0, 0, 8 * k, h), p.panic_accent);

        let muted = color_of(mix(rgb(p.panic_background), rgb(p.panic_text), 175));
        let rule = color_of(mix(rgb(p.panic_background), rgb(p.panic_text), 48));
        let help = if s.serial {
            PANIC_HELP
        } else {
            PANIC_HELP_NO_SERIAL
        };

        crate::logo::draw(c, self.left, self.top, self.logo_w, p.panic_text);
        c.text(
            PANIC_TITLE,
            self.left * FP,
            self.title_base * FP,
            &self.display,
            p.panic_text,
        );

        // Faint mark in the upper-right sky, sized to sit fully above the card.
        let sky_top = 24 * k;
        let sky_h = (self.panel.y - 16 * k - sky_top).max(0);
        let mut wm_w = (560 * k).min(w * 52 / 100);
        let mut wm_h = crate::logo::height_for_width(wm_w);
        if sky_h > 0 && wm_h > sky_h {
            wm_w =
                (i64::from(sky_h) * i64::from(crate::logo::W) / i64::from(crate::logo::H)) as i32;
            wm_h = crate::logo::height_for_width(wm_w);
        }
        if wm_w > 0 && wm_h > 0 && sky_h > 0 {
            let wm = color_of(mix(rgb(p.panic_background), rgb(p.panic_text), 40));
            let wm_y = sky_top + (sky_h - wm_h).max(0) / 5;
            crate::logo::draw(c, w - 40 * k - wm_w, wm_y, wm_w, wm);
        }
        c.fill_round_rect(self.panel, radius::LARGE as i32 * k, p.panic_surface, 255);

        let ix = self.panel.x + self.pad;
        let mut y = self.panel.y + self.pad;
        let surface_muted = color_of(mix(rgb(p.panic_surface), rgb(p.panic_text), 175));
        let surface_label = color_of(mix(rgb(p.panic_surface), rgb(p.panic_text), 140));
        let message = s
            .exception
            .map(|e| e.kind)
            .filter(|knd| !knd.is_empty())
            .unwrap_or(s.message);
        c.text(EXC_WHAT, ix * FP, y * FP, &self.label, surface_label);
        if self.split {
            c.text(
                EXC_WHERE,
                (ix + self.msg_w + self.col_gutter) * FP,
                y * FP,
                &self.label,
                surface_label,
            );
        }
        y += 22 * k;
        let after_msg = c.text_wrapped(
            message,
            ix * FP,
            y * FP,
            self.msg_w * FP,
            self.body_line * FP,
            &self.body,
            p.panic_text,
        ) / FP;
        if self.split {
            c.text(
                s.location,
                (ix + self.msg_w + self.col_gutter) * FP,
                y * FP,
                &self.mono,
                surface_muted,
            );
        }
        y = after_msg;

        if !s.location.is_empty() && !self.split {
            y += 24 * k;
            c.text(EXC_WHERE, ix * FP, y * FP, &self.label, surface_label);
            y += 18 * k;
            c.text(s.location, ix * FP, y * FP, &self.mono, surface_muted);
            y += self.loc_h;
        }
        let _ = y;

        if let Some(exc) = s.exception {
            let facts = [
                (EXC_VECTOR, exc.vector),
                (exc.addr_label, exc.addr),
                (exc.pc_label, exc.pc),
            ];
            let tile = color_of(mix(rgb(p.panic_surface), rgb(p.panic_text), 16));
            for (i, (name, val)) in facts.iter().enumerate() {
                let x = self.fact_x(i as i32);
                c.fill_round_rect(
                    Rect::new(x, self.fact_y, self.fact_w, self.fact_h),
                    radius::MEDIUM as i32 * k,
                    tile,
                    255,
                );
                c.text(
                    name,
                    (x + 14 * k) * FP,
                    (self.fact_y + 16 * k) * FP,
                    &self.label,
                    surface_label,
                );
                let mut buf = [0u8; 16];
                let hex = hex_u64(*val, &mut buf);
                c.text(
                    hex,
                    (x + 14 * k) * FP,
                    (self.fact_y + 16 * k + 22 * k) * FP,
                    &self.mono,
                    p.panic_text,
                );
            }
            if let Some(esr) = exc.esr {
                c.fill_round_rect(
                    Rect::new(ix, self.esr_y, self.inner_w, self.esr_h),
                    radius::MEDIUM as i32 * k,
                    tile,
                    255,
                );
                c.text(
                    EXC_ESR,
                    (ix + 14 * k) * FP,
                    (self.esr_y + 16 * k) * FP,
                    &self.label,
                    surface_label,
                );
                let mut ec_buf = [0u8; 40];
                let ec_s = format_esr_ec(esr, &mut ec_buf);
                let value_base = self.esr_y + 16 * k + 22 * k;
                c.text(
                    ec_s,
                    (ix + 14 * k) * FP,
                    value_base * FP,
                    &self.mono,
                    p.panic_text,
                );
                let mut iss = [0u8; 8];
                let iss_s = format_esr_iss(esr, &mut iss);
                let iss_w = system_fonts().measure(iss_s, &self.mono);
                let label_w = system_fonts().measure(EXC_ISS, &self.label);
                let iss_hex_x = ix + self.inner_w - 14 * k - iss_w / FP;
                let iss_lab_x = iss_hex_x - 8 * k - label_w / FP;
                c.text(
                    EXC_ISS,
                    iss_lab_x * FP,
                    (self.esr_y + 16 * k) * FP,
                    &self.label,
                    surface_label,
                );
                c.text(
                    iss_s,
                    iss_hex_x * FP,
                    value_base * FP,
                    &self.mono,
                    p.panic_text,
                );
            }
            c.text(
                EXC_REGS,
                ix * FP,
                self.reg_label_y * FP,
                &self.label,
                surface_label,
            );
            for (i, r) in exc.regs.iter().enumerate() {
                let col = i as i32 % self.cols;
                let row = i as i32 / self.cols;
                let x = ix + col * (self.inner_w / self.cols);
                let ry = self.reg_y + row * self.row_h;
                c.text(r.name, x * FP, ry * FP, &self.mono, surface_muted);
                let mut buf = [0u8; 16];
                let hex = hex_u64(r.value, &mut buf);
                c.text(
                    hex,
                    x * FP + self.name_col + 12 * k * FP,
                    ry * FP,
                    &self.mono,
                    p.panic_text,
                );
            }
        }

        self.record_masks(s, masks);

        c.fill_rect(
            Rect::new(self.left, self.help_y - 28 * k, self.content_w, k),
            rule,
        );
        c.text_wrapped(
            help,
            self.left * FP,
            self.help_y * FP,
            self.content_w * FP,
            self.help_line * FP,
            &self.help_style,
            muted,
        );
    }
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

/// Word-wraps (and splits a word that is itself too wide) into `out`. Returns the row count.
fn wrap_visual<'a>(text: &'a str, style: &Style, max_width: i32, out: &mut [&'a str]) -> usize {
    if out.is_empty() {
        return 0;
    }
    if text.is_empty() {
        out[0] = text;
        return 1;
    }
    let fonts = system_fonts();
    let mut n = 0;
    let mut start = 0;
    let mut last_space: Option<usize> = None;
    let mut prev = 0;
    for (i, ch) in text.char_indices() {
        let end = i + ch.len_utf8();
        if ch == ' ' {
            last_space = Some(i);
        }
        if fonts.measure(&text[start..end], style) > max_width && prev > start {
            let (cut, next) = if let Some(sp) = last_space {
                if sp > start {
                    (sp, {
                        let mut nstart = sp;
                        while nstart < text.len() && text.as_bytes()[nstart] == b' ' {
                            nstart += 1;
                        }
                        nstart
                    })
                } else {
                    (prev, prev)
                }
            } else {
                (prev, prev)
            };
            if n < out.len() {
                out[n] = &text[start..cut];
                n += 1;
            }
            start = next;
            last_space = None;
            if start < end && fonts.measure(&text[start..end], style) > max_width && start < prev {
                // The current character still doesn't fit on the new line (should be rare);
                // leave it for the next iteration.
            }
        }
        prev = end;
    }
    if start < text.len() && n < out.len() {
        out[n] = &text[start..];
        n += 1;
    } else if start == text.len() && n == 0 && !out.is_empty() {
        out[0] = text;
        n = 1;
    }
    n
}

/// What the screen console shows (the kernel log when there is no serial port).
#[derive(Debug, Clone, Copy)]
pub struct ConsoleScreen<'a> {
    pub appearance: Appearance,
    /// Small caption next to the wordmark in the header, e.g. "logg".
    pub title: &'a str,
    /// Quiet meta line on the right of the header, e.g. "ZELQA 0.0.1 · x86-64".
    pub caption: &'a str,
}

/// Lines and bytes per line the screen console keeps. A 128-byte line is a storage cap;
/// the screen also wraps to the sheet width, so nothing is clipped with an ellipsis.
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
    let after = c.text("ZELQA", margin * FP, header_base * FP, &mark, p.text);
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

    let inner_w = (w - 2 * margin - 2 * inset) * FP;
    let mut visual = [""; 96];
    let mut vn = 0usize;
    for line in &stored[..n] {
        if vn >= visual.len() {
            break;
        }
        vn += wrap_visual(line, &body, inner_w, &mut visual[vn..]);
    }
    if vn == 0 {
        return;
    }

    let max_rows = (max_inner / line_h) as usize;
    let overflow = vn > max_rows;
    let shown = if overflow {
        &visual[vn - max_rows..vn]
    } else {
        &visual[..vn]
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
/// than fit on screen, Norwegian letters, and one line that wraps instead of being cut.
pub fn write_console_test(out: &mut impl core::fmt::Write) -> core::fmt::Result {
    for i in 1..=40 {
        writeln!(out, "skjermkonsoll: linje {i} av 40, æøå ÆØÅ")?;
    }
    let long = "en svært lang linje som er lengre enn konsollens bredde og derfor blir delt, ";
    writeln!(out, "{long}{long}")?;
    write!(out, "siste linje uten linjeskift")
}
