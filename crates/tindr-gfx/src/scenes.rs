// SPDX-License-Identifier: Apache-2.0
//! The two screens of M1: the boot screen and the panic screen. Pure functions of their
//! inputs and the canvas size, so they can be golden-tested on the host.

use crate::{Canvas, Color, FP, Rect, Style, mix, rgb, scale_for};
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
        weight: ts::WEIGHT_MEDIUM,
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

/// What the panic screen shows.
#[derive(Debug, Clone, Copy)]
pub struct PanicScreen<'a> {
    pub appearance: Appearance,
    /// The panic message.
    pub message: &'a str,
    /// Where it happened (file:line).
    pub location: &'a str,
    /// Whether the panic was also written to a serial console (changes the help text, so the
    /// screen never points to a console that does not exist).
    pub serial: bool,
}

/// Title and help text of the panic screen (Norwegian, decision D21).
pub const PANIC_TITLE: &str = "Tindr har stoppet";
pub const PANIC_HELP: &str =
    "Start maskinen på nytt. De samme detaljene er også skrevet til seriekonsollen.";
/// Help text when there is no serial console: the screen is the only record.
pub const PANIC_HELP_NO_SERIAL: &str =
    "Start maskinen på nytt. Ta et bilde av skjermen hvis feilen kommer igjen.";

/// Draws the panic screen: a calm card with what happened, where, and what to do.
pub fn panic_screen(c: &mut Canvas<'_>, s: &PanicScreen<'_>) {
    let p = s.appearance.palette();
    let (w, h) = (c.width(), c.height());
    let k = scale_for(w as u32, h as u32) as i32;
    // A deep, quiet gradient: the panic colour fading into the night colour at the bottom.
    let deep = color_of(mix(rgb(p.panic_background), rgb(p.background_bottom), 150));
    c.vertical_gradient(Rect::new(0, 0, w, h), p.panic_background, deep);

    let card_w = (640 * k).min(w - 2 * 32 * k);
    let card_h = (320 * k).min(h - 2 * 32 * k);
    let card = Rect::new((w - card_w) / 2, (h - card_h) / 2, card_w, card_h);
    c.fill_round_rect(card, radius::LARGE as i32 * k, p.panic_surface, 255);
    let pad = 40 * k;
    let (x, mut y) = (card.x + pad, card.y + pad);
    c.fill_round_rect(Rect::new(x, y, 32 * k, 4 * k), 2 * k, p.panic_accent, 255);
    y += 4 * k + 40 * k;

    let title = Style {
        size: ts::HEADING * k as u32,
        weight: ts::WEIGHT_BOLD,
        tracking: 0,
    };
    c.text(PANIC_TITLE, x * FP, y * FP, &title, p.panic_text);
    y += 40 * k;

    let body = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let line = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
    let text_w = (card_w - 2 * pad) * FP;
    let after = c.text_wrapped(
        s.message,
        x * FP,
        y * FP,
        text_w,
        line * FP,
        &body,
        p.panic_text,
    );
    y = after / FP + 4 * k;

    let muted = color_of(mix(rgb(p.panic_surface), rgb(p.panic_text), 175));
    let small = Style {
        size: ts::CAPTION * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY * 2,
    };
    c.text(s.location, x * FP, y * FP, &small, muted);

    let help_y = card.y + card_h - pad;
    let small_line = (ts::CAPTION * ts::LINE_HEIGHT / 1000) as i32 * k;
    c.fill_rect(
        Rect::new(x, help_y - 2 * small_line - 4 * k, card_w - 2 * pad, k),
        p.line_on(p.panic_surface),
    );
    c.text_wrapped(
        if s.serial {
            PANIC_HELP
        } else {
            PANIC_HELP_NO_SERIAL
        },
        x * FP,
        (help_y - small_line) * FP,
        text_w,
        small_line * FP,
        &small,
        muted,
    );
}

trait LineOn {
    fn line_on(&self, surface: Color) -> Color;
}

impl LineOn for tindr_design::Palette {
    /// A hairline colour that is visible on `surface` in this palette.
    fn line_on(&self, surface: Color) -> Color {
        color_of(mix(rgb(surface), rgb(self.panic_text), 40))
    }
}

/// What the screen console shows (the kernel log when there is no serial port).
#[derive(Debug, Clone, Copy)]
pub struct ConsoleScreen<'a> {
    pub appearance: Appearance,
    /// Small caption next to the wordmark in the header, e.g. "logg".
    pub title: &'a str,
}

/// Lines and bytes per line the screen console keeps (128 bytes fit the smallest screen).
pub type ConsoleLines = crate::log_lines::LogLines<64, 128>;

/// Draws the screen console: a header and the newest lines at the bottom, older lines above
/// fading out towards the header.
pub fn console_screen<'l>(
    c: &mut Canvas<'_>,
    s: &ConsoleScreen<'_>,
    lines: impl DoubleEndedIterator<Item = &'l str>,
) {
    let p = s.appearance.palette();
    let (w, h) = (c.width(), c.height());
    let k = scale_for(w as u32, h as u32) as i32;
    c.vertical_gradient(Rect::new(0, 0, w, h), p.background_top, p.background);

    let margin = 32 * k;
    let mark = Style {
        size: ts::TITLE * k as u32,
        weight: ts::WEIGHT_BOLD,
        tracking: 0,
    };
    let header_base = margin + 20 * k;
    let after = c.text("Tindr", margin * FP, header_base * FP, &mark, p.text);
    let cap = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    c.text(
        s.title,
        after + 10 * k * FP,
        header_base * FP,
        &cap,
        p.text_muted,
    );
    let rule_y = header_base + 16 * k;
    c.fill_rect(Rect::new(margin, rule_y, w - 2 * margin, k), p.line);

    let body = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let line_h = (ts::BODY * ts::LINE_HEIGHT / 1000) as i32 * k;
    let top = rule_y + 16 * k + line_h;
    let fade_rows = 4;
    let mut y = h - margin;
    for (i, line) in lines.rev().enumerate() {
        if y < top {
            break;
        }
        let rows_left = (y - top) / line_h;
        let base = if i == 0 { p.text } else { p.text_muted };
        let color = if rows_left < fade_rows {
            // Fade into the background over the last rows below the header.
            let a = (255 * (rows_left + 1) / (fade_rows + 1)) as u8;
            color_of(mix(rgb(p.background_top), rgb(base), a))
        } else {
            base
        };
        c.text(line, margin * FP, y * FP, &body, color);
        y -= line_h;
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
