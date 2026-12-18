// SPDX-License-Identifier: Apache-2.0
//! The graphics showcase screen drawn by `test=gfx`.
//!
//! It exercises the M10 T1 vector library end to end: flattened curves, non-zero
//! winding holes, linear and radial gradients, strokes, drop shadows and blur,
//! plus the M10 T2 TrueType rasteriser and font cache drawing with the shipped
//! `ZelqaTest.ttf` glyf/loca/cmap font, and the M10 T3 PNG decoder drawing the
//! shipped 64x64 `zelqa-demo.png`. The same function renders the golden
//! images on the host (`cargo xtask check`) and on x86-64 and AArch64 in QEMU.

use alloc::vec;
use zelqa_design::{Appearance, radius, type_scale as ts};

use crate::vector::{LinearGradient, Path, Point, RadialGradient, Stop};
use crate::{
    Canvas, Color, FP, Rect, Scale, Style, Typeface, blur_scratch_len, scale_for,
    shadow_scratch_len,
};

/// Adds a circle contour made of four cubic Béziers (kappa = 0.5523), in 1/256 px.
/// `reverse` flips the winding direction so the circle can cut a hole.
fn add_circle(p: &mut Path, cx: i32, cy: i32, r: i32, reverse: bool) {
    let k = (i64::from(r) * 5523 / 10000) as i32;
    if reverse {
        p.move_to(cx + r, cy);
        p.cubic_to(cx + r, cy - k, cx + k, cy - r, cx, cy - r);
        p.cubic_to(cx - k, cy - r, cx - r, cy - k, cx - r, cy);
        p.cubic_to(cx - r, cy + k, cx - k, cy + r, cx, cy + r);
        p.cubic_to(cx + k, cy + r, cx + r, cy + k, cx + r, cy);
    } else {
        p.move_to(cx + r, cy);
        p.cubic_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
        p.cubic_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
        p.cubic_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
        p.cubic_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
    }
    p.close();
}

/// A rounded rectangle path built from lines and quadratic corner curves, in 1/256 px.
fn rounded_rect_path(x: i32, y: i32, w: i32, h: i32, r: i32) -> Path {
    let r = r.clamp(0, w.min(h) / 2);
    let mut p = Path::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.quad_to(x + w, y, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.quad_to(x + w, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.quad_to(x, y + h, x, y + h - r);
    p.line_to(x, y + r);
    p.quad_to(x, y, x + r, y);
    p.close();
    p
}

/// Draws the vector showcase on `c`.
pub fn vector_showcase(c: &mut Canvas<'_>) {
    let p = Appearance::Dark.palette();
    let (w, h) = (c.width(), c.height());
    let k = scale_for(w as u32, h as u32) as i32;
    c.vertical_gradient(Rect::new(0, 0, w, h), p.background_top, p.background_bottom);

    let title = Style {
        size: ts::TITLE * k as u32,
        weight: ts::WEIGHT_BOLD,
        tracking: ts::TRACKING_DISPLAY,
    };
    let caption = Style {
        size: ts::CAPTION * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let body = Style {
        size: ts::BODY * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    c.text("Vektorgrafikk", 40 * k * FP, 64 * k * FP, &title, p.text);

    // 1. Card: quadratic corners, a three-stop linear gradient and a drop shadow.
    let card = Rect::new(w * 8 / 100, h * 20 / 100, w * 26 / 100, h * 36 / 100);
    let card_path = rounded_rect_path(
        card.x * FP,
        card.y * FP,
        card.w * FP,
        card.h * FP,
        radius::LARGE as i32 * k * FP,
    );
    if let Some(len) = shadow_scratch_len(&card_path, 10 * k) {
        let mut mask = vec![0u8; len];
        c.shadow(
            &card_path,
            (8 * k, 10 * k),
            10 * k,
            Color::rgb(0, 0, 0),
            170,
            &mut mask,
        );
    }
    if let Some(grad) = LinearGradient::new(
        Point::new(card.x * FP, card.y * FP),
        Point::new((card.x + card.w) * FP, (card.y + card.h) * FP),
        &[
            Stop::new(0, p.accent_strong),
            Stop::new(500, p.accent),
            Stop::new(1000, p.surface_raised),
        ],
    ) {
        c.fill_path(&card_path, grad, 255);
    }
    c.text(
        "baner og gradienter",
        (card.x + 18 * k) * FP,
        (card.y + card.h - 22 * k) * FP,
        &body,
        p.on_accent,
    );

    // 2. Orb: four cubic Béziers with a radial gradient from the upper left.
    let orb_r = h * 12 / 100;
    let orb_x = w * 66 / 100;
    let orb_y = h * 36 / 100;
    let mut orb = Path::new();
    add_circle(&mut orb, orb_x * FP, orb_y * FP, orb_r * FP, false);
    if let Some(grad) = RadialGradient::new(
        Point::new((orb_x - orb_r / 3) * FP, (orb_y - orb_r / 3) * FP),
        orb_r * FP,
        &[
            Stop::new(0, Color::rgb(240, 248, 255)),
            Stop::new(450, p.accent),
            Stop::new(1000, p.background_bottom),
        ],
    ) {
        c.fill_path(&orb, grad, 255);
    }

    // 3. Ring: outer circle clockwise and inner circle counter-clockwise, so the
    // non-zero winding rule leaves a hole in the middle.
    let ring_x = w * 84 / 100;
    let ring_y = h * 36 / 100;
    let ring_r = h * 9 / 100;
    let mut ring = Path::new();
    add_circle(&mut ring, ring_x * FP, ring_y * FP, ring_r * FP, false);
    add_circle(
        &mut ring,
        ring_x * FP,
        ring_y * FP,
        ring_r * 3 / 5 * FP,
        true,
    );
    c.fill_path(&ring, p.warning, 255);

    // 4. Wave: a stroked cubic chain with a horizontal gradient paint.
    let wx0 = w * 8 / 100;
    let wx1 = w * 92 / 100;
    let wy = h * 68 / 100;
    let amp = h * 7 / 100;
    let seg = (wx1 - wx0) / 3;
    let mut wave = Path::new();
    wave.move_to(wx0 * FP, wy * FP);
    for i in 0..3 {
        let x0 = wx0 + i * seg;
        let x3 = x0 + seg;
        let dir = if i % 2 == 0 { -1 } else { 1 };
        wave.cubic_to(
            (x0 + seg / 3) * FP,
            (wy + dir * amp) * FP,
            (x0 + 2 * seg / 3) * FP,
            (wy + dir * amp) * FP,
            x3 * FP,
            wy * FP,
        );
    }
    if let Some(grad) = LinearGradient::new(
        Point::new(wx0 * FP, wy * FP),
        Point::new(wx1 * FP, wy * FP),
        &[
            Stop::new(0, p.accent),
            Stop::new(500, p.success),
            Stop::new(1000, p.warning),
        ],
    ) {
        c.stroke_path(&wave, 6 * k * FP, grad, 255);
    }

    // 5. Blur: a panelled row of colour bars blurred in place.
    let panel = Rect::new(w * 8 / 100, h * 80 / 100, w * 44 / 100, h * 12 / 100);
    c.fill_round_rect(panel, radius::MEDIUM as i32 * k, p.surface, 255);
    let bars = [
        p.accent,
        p.accent_strong,
        p.success,
        p.warning,
        p.danger,
        p.text_muted,
    ];
    let inset = 10 * k;
    let gap = 4 * k;
    let inner_w = panel.w - 2 * inset;
    let bar_w = (inner_w - gap * (bars.len() as i32 - 1)) / bars.len() as i32;
    for (i, &color) in bars.iter().enumerate() {
        let x = panel.x + inset + i as i32 * (bar_w + gap);
        c.fill_rect(
            Rect::new(x, panel.y + inset, bar_w, panel.h - 2 * inset),
            color,
        );
    }
    let mut scratch = vec![0u32; blur_scratch_len(panel)];
    c.blur(panel, 4 * k, &mut scratch);

    // 6. A quiet caption under the title naming what the scene shows.
    c.text(
        "baner · gradienter · skygger · blur",
        40 * k * FP,
        (h * 14 / 100) * FP,
        &caption,
        p.text_muted,
    );

    // 7. TrueType: glyphs read from the shipped glyf/loca/cmap font and
    // rasterised with the integer scanline rasteriser, cached per glyph.
    const TT_FONT: &[u8] = include_bytes!("../../../assets/fonts/tt-test/ZelqaTest.ttf");
    let tt_style = Style {
        size: ts::TITLE * k as u32,
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    let tt_x = w * 56 / 100;
    c.text(
        "TrueType glyf/loca/cmap",
        tt_x * FP,
        (h * 81 / 100) * FP,
        &caption,
        p.text_muted,
    );
    if let Ok(face) = zelqa_font::TrueTypeFace::new(TT_FONT, 128 * 1024) {
        c.text_with(
            &face,
            "ZELQA TTF",
            tt_x * FP,
            (h * 89 / 100) * FP,
            &tt_style,
            p.text,
        );
        c.text_with(
            &face,
            "AHO",
            tt_x * FP,
            (h * 95 / 100) * FP,
            &tt_style,
            p.accent,
        );
    }

    // 8. PNG: decode the shipped RGBA demo (all five filters, palette-free
    // colour type 6) and blend it over the background, top right.
    const PNG_DEMO: &[u8] = include_bytes!("../../../assets/png/zelqa-demo.png");
    if let Ok(img) = zelqa_png::decode(PNG_DEMO) {
        let size = img.width().min(img.height()) as i32 * k;
        let x0 = w - size - 24 * k;
        let y0 = 24 * k;
        if let Some(scale) = Scale::new(k as u32)
            && let Some(big) = scale.image(&img)
        {
            for y in 0..big.height() {
                for x in 0..big.width() {
                    if let Some(px) = big.pixel(x, y) {
                        c.blend(
                            x0 + x as i32,
                            y0 + y as i32,
                            Color::rgb(px.r, px.g, px.b),
                            px.a,
                        );
                    }
                }
            }
        }
        c.text_centred(
            "png-dekoder",
            (x0 + size / 2) * FP,
            (y0 + size + 18 * k) * FP,
            &caption,
            p.text_muted,
        );
    }

    // 8b. HiDPI: draw at a fixed 2x display factor independent of the screen
    // factor, so the golden image exercises scaled font metrics and pixels.
    if let Some(s2) = Scale::new(2) {
        let hidpi_style = s2.style(&caption);
        let label = "HiDPI 2×";
        let tw = crate::system_fonts().measure(label, &hidpi_style) / FP;
        c.text(
            label,
            (w - 24 * k - tw) * FP,
            (h - 20 * k) * FP,
            &hidpi_style,
            p.text_muted,
        );
    }

    // 9. Compositor: draw a rounded badge into an offscreen layer and blend it
    // through the layer compositor, which repaints only the damaged rectangle.
    let (bw, bh) = (232 * k, 48 * k);
    if let Some(mut layer) = crate::Layer::new(bw as u32, bh as u32) {
        if let Some(mut lc) = layer.canvas() {
            lc.fill_round_rect(
                Rect::new(0, 0, bw, bh),
                radius::MEDIUM as i32 * k,
                p.accent_strong,
                255,
            );
            lc.fill_round_rect(
                Rect::new(2 * k, 2 * k, bw - 4 * k, bh - 4 * k),
                (radius::MEDIUM as i32 - 2) * k,
                p.surface_raised,
                255,
            );
            lc.text(
                "lag · damage · vsync",
                14 * k * FP,
                29 * k * FP,
                &body,
                p.text,
            );
        }
        layer.set_position(w * 38 / 100, h * 26 / 100);
        layer.set_opacity(235);
        if let Some(mut comp) = crate::Compositor::overlay(w, h) {
            comp.add_layer(layer);
            comp.composite(c);
        }
    }
}
