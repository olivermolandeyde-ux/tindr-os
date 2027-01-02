// SPDX-License-Identifier: Apache-2.0
//! Integer painting of a browser layout on `zelqa-gfx`: panels, text, bullets,
//! PNG images and form controls. Colours come from the design palette and the
//! computed CSS style, so host renders and QEMU captures are pixel-identical.

use alloc::format;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;
use zelqa_design::{Color, Palette, type_scale as ts};
use zelqa_gfx::{Canvas, FP, Rect, Style as FontStyle, Typeface, system_fonts};

use crate::layout::{
    Fine, FormState, InputKind, Layout, Paint, PxRect, Round, Run, Stop, Stroke, Turn, View,
};
use crate::web::finish::{self, Mix};
use crate::web::pictures::Pix;

fn font(px: u32, bold: bool) -> FontStyle {
    FontStyle {
        size: px,
        weight: if bold {
            ts::WEIGHT_BOLD
        } else {
            ts::WEIGHT_REGULAR
        },
        tracking: ts::TRACKING_BODY,
    }
}

/// The whole pixels letters are drawn in, `k` screen pixels to each of the page's.
fn large(px: u32, fine: u32, k: i32) -> u32 {
    match fine {
        0 => px * k as u32,
        fine => (fine * k as u32 + 128) / 256,
    }
}

fn draw_str(
    c: &mut Canvas<'_>,
    text: &str,
    x: i32,
    baseline: i32,
    px: u32,
    bold: bool,
    color: Color,
) {
    let style = font(px, bold);
    c.text(text, x * FP, baseline * FP, &style, color);
}

fn text_w(text: &str, px: u32, bold: bool) -> i32 {
    (system_fonts().measure(text, &font(px, bold)) / FP).max(0)
}

fn intersect(r: PxRect, clip: PxRect) -> Option<PxRect> {
    let x0 = r.x.max(clip.x);
    let y0 = r.y.max(clip.y);
    let x1 = (r.x + r.w).min(clip.x + clip.w);
    let y1 = (r.y + r.h).min(clip.y + clip.h);
    if x1 > x0 && y1 > y0 {
        Some(PxRect::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

/// Paints the layout onto `c` with the page palette, translated by `origin`
/// and clipped to `clip`, `scale` screen pixels to each CSS pixel. `image` resolves an
/// `<img src>` to PNG bytes. Returns where the caret belongs when a text field has focus.
#[allow(clippy::too_many_arguments)]
pub fn paint_at(
    c: &mut Canvas<'_>,
    layout: &Layout,
    palette: &Palette,
    page: Color,
    (origin, scale): ((i32, i32), i32),
    clip: PxRect,
    image: fn(&str) -> Option<&'static [u8]>,
) -> Option<Rect> {
    let canvas = PxRect::new(0, 0, c.width(), c.height());
    let clip = intersect(clip, canvas).unwrap_or(PxRect::new(0, 0, 0, 0));
    if clip.w <= 0 || clip.h <= 0 {
        return None;
    }
    c.fill_rect(Rect::new(clip.x, clip.y, clip.w, clip.h), page);
    let k = scale.max(1);
    let own = Own::default();
    let paints = &layout.paints;
    paint_all(c, layout, paints, palette, (origin, k), clip, image, &own)
}

/// What is known of the groups that are painted by themselves, for those further in.
#[derive(Default)]
struct Own<'a> {
    /// The pixels of those around.
    held: i64,
    /// What has been painted already for the paper before this one.
    done: Option<&'a RefCell<Groups>>,
}

/// Groups that have been painted, by the place of what turns them.
type Groups = Vec<(usize, Option<Rc<Group>>)>;

/// The most pixels all groups inside each other are, on one paper.
const MOST_OWN: i64 = 12_000_000;

/// Something painted by itself: `own` pixels to each of the page, on black and on white.
struct Group {
    from: PxRect,
    own: i32,
    /// Blue, green, red and how much it covers, multiplied by the last.
    px: Vec<[u8; 4]>,
}

/// Paints `items`, as [`paint_at`] does all there are.
#[allow(clippy::too_many_arguments)]
fn paint_all(
    c: &mut Canvas<'_>,
    layout: &Layout,
    items: &[Paint],
    palette: &Palette,
    (origin, k): ((i32, i32), i32),
    clip: PxRect,
    image: fn(&str) -> Option<&'static [u8]>,
    own: &Own<'_>,
) -> Option<Rect> {
    let mut caret = None;
    let shift = |r: PxRect| PxRect::new(r.x * k + origin.0, r.y * k + origin.1, r.w * k, r.h * k);
    // What is drawn now: the whole window, or the part of it the page has cut out.
    let (window, mut clip) = (clip, clip);
    let mut corners = Corners::default();
    let mut past = 0;
    for (at, item) in items.iter().enumerate() {
        if past > 0 {
            past -= 1;
            continue;
        }
        match item {
            Paint::Turn(turn) => {
                past = turn.many;
                let end = (at + 1 + turn.many).min(items.len());
                let inside = &items[at + 1..end];
                paint_turned(c, turn, (origin, k), clip, own, &mut |c, at, clip, own| {
                    paint_all(c, layout, inside, palette, at, clip, image, own);
                });
            }
            Paint::Area(view) => {
                past = view.many;
                let end = (at + 1 + view.many).min(items.len());
                let Some(seen) = intersect(shift(view.rect), clip) else {
                    continue;
                };
                let moved = (origin.0 - view.gone.0 * k, origin.1 - view.gone.1 * k);
                let inside = &items[at + 1..end];
                let found = paint_all(c, layout, inside, palette, (moved, k), seen, image, own);
                caret = caret.or(found);
                paint_bars(c, view, (origin, k), seen);
            }
            Paint::Cut(cut) => {
                corners.put_back(c);
                let to = cut.map_or(Some(window), |cut| intersect(shift(cut.rect), window));
                clip = to.unwrap_or(PxRect::new(0, 0, 0, 0));
                if let Some((r, round)) = cut.and_then(|cut| cut.round) {
                    corners = Corners::of(c, shift(r), round.each(|r| r * k), clip);
                }
            }
            Paint::Frame { rect, which } => {
                let r = shift(*rect);
                let Some((seen, frame)) = intersect(r, clip).zip(layout.frames.get(*which)) else {
                    continue;
                };
                let Some(inner) = &frame.layout else {
                    continue;
                };
                if let Some(ink) = frame.behind {
                    c.fill_rect(Rect::new(seen.x, seen.y, seen.w, seen.h), ink);
                }
                let at = (r.x, r.y - frame.down * k);
                let found = paint_all(c, inner, &inner.paints, palette, (at, k), seen, image, own);
                caret = caret.or(found);
            }
            Paint::Behind {
                rect,
                round,
                filters,
            } => {
                let r = shift(*rect);
                if let Some(seen) = intersect(r, clip) {
                    paint_behind(c, (r, round.each(|r| r * k)), seen, filters, k);
                }
            }
            Paint::Blend {
                rect,
                round,
                run,
                stops,
                repeats,
                piece,
                begins,
            } => {
                let r = shift(*rect);
                let Some(seen) = intersect(r, clip) else {
                    continue;
                };
                c.within(Rect::new(seen.x, seen.y, seen.w, seen.h), |c| {
                    let how = (*run, &stops[..], *repeats);
                    blend_box(
                        c,
                        seen,
                        (r, round.each(|r| r * k)),
                        how,
                        (piece.0 * k, piece.1 * k),
                        (begins.0 * k, begins.1 * k),
                        k,
                    );
                });
            }
            Paint::Box {
                rect,
                round,
                fill,
                border,
                lines,
                strokes,
            } => {
                let r = shift(*rect);
                let Some(seen) = intersect(r, clip) else {
                    continue;
                };
                let lines = (border.map(|b| b * k), lines);
                c.within(Rect::new(seen.x, seen.y, seen.w, seen.h), |c| {
                    paint_box(c, r, round.each(|r| r * k), *fill, (lines, strokes, k));
                });
            }
            Paint::Shade {
                rect,
                round,
                blur,
                ink,
                of,
                inside,
            } => {
                let (r, soft) = (shift(*rect), blur * k);
                let of = (shift(of.0), of.1.each(|r| r * k));
                if *inside {
                    if let Some(seen) = intersect(of.0, clip) {
                        hollow_box(c, seen, (r, round.each(|r| r * k), soft), *ink, of);
                    }
                    continue;
                }
                let wide = PxRect::new(r.x - soft, r.y - soft, r.w + 2 * soft, r.h + 2 * soft);
                let Some(seen) = intersect(wide, clip) else {
                    continue;
                };
                shade_box(c, seen, (r, round.each(|r| r * k), soft), *ink, of);
            }
            Paint::Panel {
                rect,
                color,
                border,
                border_color,
            } => {
                let Some(clipped) = intersect(shift(*rect), clip) else {
                    continue;
                };
                let r = Rect::new(clipped.x, clipped.y, clipped.w, clipped.h);
                if let Some(bg) = color {
                    c.fill_rect(r, *bg);
                }
                let bw = (*border).max(0) * k;
                let bc = border_color.unwrap_or(palette.line);
                if bw > 0 {
                    let full = shift(*rect);
                    c.fill_rect(
                        Rect::new(clipped.x, full.y, clipped.w, bw.min(clipped.h)),
                        bc,
                    );
                    let by = full.y + full.h - bw;
                    if by < clipped.y + clipped.h && by >= clipped.y {
                        c.fill_rect(Rect::new(clipped.x, by, clipped.w, bw), bc);
                    }
                    if full.x >= clipped.x {
                        c.fill_rect(
                            Rect::new(full.x, clipped.y, bw.min(clipped.w), clipped.h),
                            bc,
                        );
                    }
                    let bx = full.x + full.w - bw;
                    if bx >= clipped.x && bx < clipped.x + clipped.w {
                        c.fill_rect(Rect::new(bx, clipped.y, bw, clipped.h), bc);
                    }
                }
            }
            Paint::Text {
                x,
                baseline,
                text,
                px,
                bold,
                face,
                own,
                color,
                underline,
                width,
                tracking,
                fine,
            } => {
                let sx = *x * k + origin.0;
                let by = *baseline * k + origin.1;
                let (px, width) = (large(*px, *fine, k), *width * k);
                let size = fine * k as u32;
                // What is partly inside is drawn and cut by the edge.
                if sx + width <= clip.x
                    || sx >= clip.x + clip.w
                    || by - (px as i32) >= clip.y + clip.h
                    || by + 3 * k <= clip.y
                {
                    continue;
                }
                let style = FontStyle {
                    tracking: *tracking,
                    ..font(px, *bold)
                };
                c.within(Rect::new(clip.x, clip.y, clip.w, clip.h), |c| {
                    let at = (sx * FP, by * FP);
                    match own {
                        Some(face) => {
                            c.text_with(&Fine { face, size }, text, at.0, at.1, &style, *color)
                        }
                        None => c.text_with(
                            &Fine {
                                face: &face.stack(),
                                size,
                            },
                            text,
                            at.0,
                            at.1,
                            &style,
                            *color,
                        ),
                    };
                    if *underline {
                        c.fill_rect(Rect::new(sx, by + 2 * k, width.max(1), k), *color);
                    }
                });
            }
            Paint::Haze {
                x,
                baseline,
                text,
                px,
                bold,
                face,
                own,
                ink,
                width,
                tracking,
                fine,
                blur,
            } => {
                let (soft, px) = (blur * k, large(*px, *fine, k));
                let asked = fine * k as u32;
                let size = px as i32;
                let whole = PxRect::new(
                    *x * k + origin.0 - soft - size / 4,
                    *baseline * k + origin.1 - size - soft,
                    *width * k + 2 * soft + size / 2,
                    size * 3 / 2 + 2 * soft,
                );
                let Some(seen) = intersect(whole, clip) else {
                    continue;
                };
                let style = FontStyle {
                    tracking: *tracking,
                    ..font(px, *bold)
                };
                let at = ((*x * k + origin.0) * FP, (*baseline * k + origin.1) * FP);
                haze(c, (whole, seen, soft), *ink, |plot| match own {
                    Some(face) => {
                        Fine { face, size: asked }.draw_text(text, at.0, at.1, &style, plot)
                    }
                    None => Fine {
                        face: &face.stack(),
                        size: asked,
                    }
                    .draw_text(text, at.0, at.1, &style, plot),
                });
            }
            Paint::Bullet { x, y, color } => {
                let bx = *x * k + origin.0;
                let by = *y * k + origin.1;
                c.within(Rect::new(clip.x, clip.y, clip.w, clip.h), |c| {
                    c.fill_round_rect(Rect::new(bx, by - 3 * k, 6 * k, 6 * k), 3 * k, *color, 255);
                });
            }
            Paint::Picture {
                rect,
                which,
                seen: part,
            } => {
                let target = shift(*rect);
                let Some(seen) = intersect(target, clip) else {
                    continue;
                };
                if let Some(pix) = layout.pictures.get(*which) {
                    paint_picture(c, pix, target, seen, *part);
                }
            }
            Paint::Tiles {
                rect,
                which,
                size,
                step,
                begins,
                seen: part,
                tint,
            } => {
                let r = shift(*rect);
                let (Some(seen), Some(pix)) = (intersect(r, clip), layout.pictures.get(*which))
                else {
                    continue;
                };
                let by = |p: (i32, i32)| (p.0.saturating_mul(k), p.1.saturating_mul(k));
                let tinted = tint.map(|ink| pix.tinted(ink));
                let pix = tinted.as_ref().unwrap_or(pix);
                paint_tiles(
                    c,
                    pix,
                    (r, seen),
                    (by(*size), by(*step), by(*begins)),
                    *part,
                );
            }
            Paint::Image { rect, src } => {
                let target = shift(*rect);
                let Some(clipped) = intersect(target, clip) else {
                    continue;
                };
                match image(src).and_then(|bytes| zelqa_png::decode(bytes).ok()) {
                    Some(img) => paint_png(c, &img, target, clipped),
                    None => {
                        let r = Rect::new(clipped.x, clipped.y, clipped.w, clipped.h);
                        c.fill_rect(r, palette.surface);
                        c.fill_rect(Rect::new(target.x, target.y, target.w, 1), palette.line);
                        let label = format!("bilde mangler: {src}");
                        if clipped.y + 18 <= clip.y + clip.h && target.y + 18 >= clip.y {
                            draw_str(
                                c,
                                &label,
                                target.x + 8,
                                target.y + 18,
                                12,
                                false,
                                palette.text_muted,
                            );
                        }
                    }
                }
            }
            Paint::Input {
                rect,
                kind,
                text,
                checked,
                focused,
                caret: before,
                slide,
                colors,
                ..
            } => {
                let target = shift(*rect);
                if target.x < clip.x
                    || target.y < clip.y
                    || target.x + target.w > clip.x + clip.w
                    || target.y + target.h > clip.y + clip.h
                {
                    continue;
                }
                let at = paint_input(
                    c,
                    (target, k),
                    *kind,
                    (text, *before, *slide, *colors),
                    *checked,
                    *focused,
                    palette,
                );
                caret = caret.or(at);
            }
        }
    }
    corners.put_back(c);
    caret
}

/// A box of a page: what fills it, and then its lines.
fn paint_box(
    c: &mut Canvas<'_>,
    r: PxRect,
    round: Round,
    fill: (Color, u8),
    ((border, lines), strokes, k): (Lines<'_>, &[Stroke; 4], i32),
) {
    if strokes.iter().all(|s| *s == Stroke::Double) && border.iter().all(|b| *b != 1 && *b != 2) {
        // Two boxes, one in the other.
        let one = border.map(|b| (b + 1) / 3);
        let solid = [Stroke::Solid; 4];
        paint_box(c, r, round, fill, ((one, lines), &solid, k));
        let [top, right, low, left] = core::array::from_fn(|n| border[n] - one[n]);
        let inner = PxRect::new(r.x + left, r.y + top, r.w - left - right, r.h - top - low);
        let round = round.within([top, right, low, left]);
        return paint_box(c, inner, round, (fill.0, 0), ((one, lines), &solid, k));
    }
    if strokes
        .iter()
        .any(|s| matches!(s, Stroke::Groove | Stroke::Ridge))
    {
        // One box in the other, that go opposite ways.
        let one = core::array::from_fn(|n| (border[n] + i32::from(n == 0 || n == 3)) / 2);
        let two = core::array::from_fn(|n| border[n] - one[n]);
        let half = |ridge: Stroke, groove: Stroke| {
            strokes.map(|s| match s {
                Stroke::Ridge => ridge,
                Stroke::Groove => groove,
                other => other,
            })
        };
        let (outer, inner) = (
            half(Stroke::Outset, Stroke::Inset),
            half(Stroke::Inset, Stroke::Outset),
        );
        paint_box(c, r, round, fill, ((one, lines), &outer, k));
        let [top, right, low, left] = one;
        let r = PxRect::new(r.x + left, r.y + top, r.w - left - right, r.h - top - low);
        return paint_box(
            c,
            r,
            round.within(one),
            (fill.0, 0),
            ((two, lines), &inner, k),
        );
    }
    if strokes
        .iter()
        .any(|s| matches!(s, Stroke::Inset | Stroke::Outset))
    {
        let lines = core::array::from_fn(|n| {
            let (ink, covers) = lines[n];
            match strokes[n] {
                Stroke::Inset => (pressed(ink, n == 0 || n == 3), covers),
                Stroke::Outset => (pressed(ink, n == 1 || n == 2), covers),
                _ => (ink, covers),
            }
        });
        let strokes = strokes.map(|s| match s {
            Stroke::Inset | Stroke::Outset => Stroke::Solid,
            other => other,
        });
        return paint_box(c, r, round, fill, ((border, &lines), &strokes, k));
    }
    let solid = strokes.iter().all(|s| *s == Stroke::Solid);
    let even = (0..4).all(|n| border[n] == border[0] && lines[n] == lines[0]);
    let lined = border[0] > 0 && lines[0].1 > 0;
    // A line all the way round follows the corners: a ring, by filling twice.
    let ring = even && lined && solid && round.most() > 0;
    if ring && fill.1 == 255 && lines[0].1 == 255 {
        let b = border[0];
        fill_box(c, r, round, lines[0]);
        let inner = PxRect::new(r.x + b, r.y + b, r.w - 2 * b, r.h - 2 * b);
        fill_box(c, inner, round.within(border), fill);
        return;
    }
    fill_box(c, r, round, fill);
    if ring {
        ring_box(c, r, round, border[0], lines[0]);
        return;
    }
    let [top, right, low, left] = border;
    let odd = (0..4).any(|n| {
        let next = (n + 1) % 4;
        border[n] > 0 && border[next] > 0 && lines[n] != lines[next]
    });
    if solid && (odd || round.most() > 0) {
        return framed(c, r, round, (border, lines));
    }
    let sides = [
        PxRect::new(r.x, r.y, r.w, top),
        PxRect::new(r.x + r.w - right, r.y + top, right, r.h - top - low),
        PxRect::new(r.x, r.y + r.h - low, r.w, low),
        PxRect::new(r.x, r.y + top, left, r.h - top - low),
    ];
    // Lines on some sides only end in the corners of the box.
    let mut corners = Corners::of(c, r, round, r);
    for (n, (side, line)) in sides.into_iter().zip(lines).enumerate() {
        if side.w > 0 && side.h > 0 && line.1 > 0 {
            stroke(c, side, n % 2 == 0, strokes[n], *line, k);
        }
    }
    corners.put_back(c);
}

/// The colour of a side of a box that looks pressed in or standing out: a third of all
/// there is darker on two of its sides, and as much lighter on the others, unless it is
/// so light already. One that is nearly black is made lighter first.
fn pressed(ink: Color, dark: bool) -> Color {
    let most = |c: Color| f32::from(c.r.max(c.g).max(c.b)) / 255.0;
    let to = |c: Color, wanted: f32| {
        let own = most(c);
        if own == 0.0 {
            let v = (wanted * 255.0 + 0.5) as u8;
            return Color::rgb(v, v, v);
        }
        let [r, g, b] =
            [c.r, c.g, c.b].map(|v| (f32::from(v) * wanted / own + 0.5).min(255.0) as u8);
        Color::rgb(r, g, b)
    };
    let lighter = |c: Color| to(c, (most(c) + 0.33).min(1.0));
    let one = |v: u8| {
        let v = f32::from(v) / 255.0;
        // Near enough to how light it looks: between the square and the cube of it.
        if v < 0.04 {
            v / 12.92
        } else {
            v * v * (0.7 + 0.3 * v)
        }
    };
    let light = 0.2126 * one(ink.r) + 0.7152 * one(ink.g) + 0.0722 * one(ink.b);
    if light < 0.02 {
        let own = lighter(ink);
        return if dark { own } else { lighter(own) };
    }
    match dark {
        true => to(ink, (most(ink) - 0.33).max(0.0)),
        false if light > 0.8 => ink,
        false => lighter(ink),
    }
}

/// The lines of a box: how wide each is, and its colour.
type Lines<'a> = ([i32; 4], &'a [(Color, u8); 4]);

fn fill_box(c: &mut Canvas<'_>, r: PxRect, round: Round, (ink, covers): (Color, u8)) {
    if covers == 0 || r.w <= 0 || r.h <= 0 {
        return;
    }
    let whole = Rect::new(r.x, r.y, r.w, r.h);
    if let Some(round) = round.even() {
        c.fill_round_rect(whole, round, ink, covers);
        return;
    }
    let mut corners = Corners::of(c, r, round, r);
    c.fill_round_rect(whole, 0, ink, covers);
    corners.put_back(c);
}

/// One line of a box, whole or in pieces.
fn stroke(
    c: &mut Canvas<'_>,
    r: PxRect,
    across: bool,
    how: Stroke,
    (ink, covers): (Color, u8),
    k: i32,
) {
    let mut part = |x: i32, y: i32, w: i32, h: i32, round: i32| {
        c.fill_round_rect(Rect::new(x, y, w, h), round, ink, covers);
    };
    let (long, wide) = if across { (r.w, r.h) } else { (r.h, r.w) };
    match how {
        Stroke::Double if wide >= 3 * k => {
            let one = wide / 3;
            let (dx, dy) = if across {
                (0, wide - one)
            } else {
                (wide - one, 0)
            };
            let (w, h) = if across { (r.w, one) } else { (one, r.h) };
            part(r.x, r.y, w, h, 0);
            part(r.x + dx, r.y + dy, w, h, 0);
        }
        Stroke::Dashed | Stroke::Dotted => {
            let dots = how == Stroke::Dotted;
            // Thin ones are longer for how wide they are, and further apart.
            let (own, gap) = match (dots, wide >= 3 * k) {
                (true, _) => (wide, wide),
                (_, true) => (2 * wide, wide),
                _ => (3 * wide, 2 * wide),
            };
            // As many as leave gaps nearest to that, so that there is one at both ends.
            let count = ((long + gap + (own + gap) / 2) / (own + gap)).max(1);
            for n in 0..count {
                let at = if count > 1 {
                    (long - own) * n / (count - 1)
                } else {
                    0
                };
                let own = own.min(long - at);
                let round = if dots && wide > 2 * k { wide / 2 } else { 0 };
                match across {
                    true => part(r.x + at, r.y, own, wide, round),
                    false => part(r.x, r.y + at, wide, own, round),
                }
            }
        }
        _ => part(r.x, r.y, r.w, r.h, 0),
    }
}

/// The shadow `r` with an edge `soft` pixels to each side, where `seen` is, outside `of`.
fn shade_box(
    c: &mut Canvas<'_>,
    seen: PxRect,
    (r, round, soft): (PxRect, Round, i32),
    (ink, covers): (Color, u8),
    (of, of_round): (PxRect, Round),
) {
    if r.w <= 0 || r.h <= 0 {
        return;
    }
    // The corners of what is soft are rounder than those of the box.
    let most = r.w.min(r.h) / 2;
    let soften = |all: [i32; 4]| all.map(|own| own.max(soft / 2).min(own.max(most)));
    let round = Round {
        wide: soften(round.wide),
        tall: soften(round.tall),
    };
    let edge = of_round.most();
    let (x1, y1) = (seen.x + seen.w, seen.y + seen.h);
    for y in seen.y..y1 {
        let past = |x: i32| (of.x + edge..of.x + of.w - edge).contains(&x);
        let inside = y >= of.y && y < of.y + of.h;
        let mut x = seen.x;
        while x < x1 {
            // Straight past what the box itself covers.
            if inside && past(x) {
                x = (of.x + of.w - edge).max(x + 1);
                continue;
            }
            let hole = 255 - covered(of, of_round, x, y);
            let there = if soft == 0 {
                covered(r, round, x, y)
            } else {
                softly(outside(r, round, x, y), soft)
            };
            let a = i32::from(covers) * there * hole / (255 * 255);
            if a > 0 {
                c.fill_round_rect(Rect::new(x, y, 1, 1), 0, ink, a as u8);
            }
            x += 1;
        }
    }
}

/// The shadow along the inside of `of`: all of it that is not in `r`, whose edge is soft.
fn hollow_box(
    c: &mut Canvas<'_>,
    seen: PxRect,
    (r, round, soft): (PxRect, Round, i32),
    (ink, covers): (Color, u8),
    (of, of_round): (PxRect, Round),
) {
    let deep = soft + round.most();
    for y in seen.y..seen.y + seen.h {
        let far = y >= r.y + deep && y < r.y + r.h - deep;
        let mut x = seen.x;
        while x < seen.x + seen.w {
            // Straight past the middle, where there is none of it.
            if far && x >= r.x + deep && x < r.x + r.w - deep {
                x = r.x + r.w - deep;
                continue;
            }
            let there = match soft {
                0 => covered(r, round, x, y),
                _ if r.w <= 0 || r.h <= 0 => 0,
                _ => softly(outside(r, round, x, y), soft),
            };
            let a = i32::from(covers) * (255 - there) * covered(of, of_round, x, y) / (255 * 255);
            c.blend(x, y, ink, a as u8);
            x += 1;
        }
    }
}

/// Lines round a box, each of its own width and colour: two of them meet in a slant from
/// the corner of the box to the corner of its inside. A box with no inside is all slants.
fn framed(c: &mut Canvas<'_>, r: PxRect, round: Round, lines: Lines<'_>) {
    let ([top, right, low, left], inks) = lines;
    let inner = PxRect::new(r.x + left, r.y + top, r.w - left - right, r.h - top - low);
    let inner_round = round.within([top, right, low, left]);
    let edge = round.most();
    // How far in, by how wide the line is, from each side, in eighths of a pixel; the
    // nearest has that place.
    let part = |far: i32, wide: i32| match wide {
        0 => i64::MAX,
        wide => i64::from(far) * 4096 / i64::from(8 * wide),
    };
    let nearest = |on: i32, down: i32| {
        let parts = [
            part(down, top),
            part(8 * r.w - on, right),
            part(8 * r.h - down, low),
            part(on, left),
        ];
        (0..4).min_by_key(|&n| parts[n]).unwrap_or(0)
    };
    for y in r.y.max(0)..(r.y + r.h).min(c.height()) {
        let (down, up) = (y - r.y, r.y + r.h - 1 - y);
        let across = down < top.max(edge) || up < low.max(edge);
        let mut x = r.x.max(0);
        while x < (r.x + r.w).min(c.width()) {
            let (on, back) = (x - r.x, r.x + r.w - 1 - x);
            if !across && on >= left && back >= right {
                x = (r.x + r.w - right).max(x + 1);
                continue;
            }
            let own = covered(r, round, x, y) - covered(inner, inner_round, x, y);
            if own > 0 {
                let (ox, oy) = (8 * on, 8 * down);
                let first = nearest(ox, oy);
                let ends = [(8, 0), (0, 8), (8, 8)];
                let (ink, covers) = if ends.iter().all(|e| nearest(ox + e.0, oy + e.1) == first) {
                    inks[first]
                } else {
                    // The slant goes through it: as much of each colour as there is.
                    let all = (0..16).map(|n| (2 * (n % 4) + 1, 2 * (n / 4) + 1));
                    as_one(all.map(|(dx, dy)| inks[nearest(ox + dx, oy + dy)]))
                };
                c.blend(x, y, ink, (own * i32::from(covers) / 255) as u8);
            }
            x += 1;
        }
    }
}

/// Sixteen colours as one, each by how much it covers.
fn as_one(all: impl Iterator<Item = (Color, u8)>) -> (Color, u8) {
    let (mut sum, mut covers) = ([0u32; 3], 0u32);
    for (ink, own) in all {
        let own = u32::from(own);
        for (sum, v) in sum.iter_mut().zip([ink.r, ink.g, ink.b]) {
            *sum += u32::from(v) * own;
        }
        covers += own;
    }
    let [r, g, b] = sum.map(|v| (v / covers.max(1)) as u8);
    (Color::rgb(r, g, b), (covers / 16) as u8)
}

/// How far outside the bend of a corner something is, in 1/256 pixels, when the middle of
/// the bend is `dx` and `dy` halves of a pixel away.
fn past_bend((wide, tall): (i32, i32), dx: i32, dy: i32) -> i32 {
    let (dx, dy) = (i64::from(dx) * 128, i64::from(dy) * 128);
    if wide == tall {
        return zelqa_gfx::isqrt(dx * dx + dy * dy) as i32 - wide * 256;
    }
    // By how many times the bend it is, and by how fast that grows here.
    let (wide, tall) = (i64::from(wide.max(1)), i64::from(tall.max(1)));
    let (nx, ny) = (dx * 16 / wide, dy * 16 / tall);
    let times = zelqa_gfx::isqrt(nx * nx + ny * ny);
    let (gx, gy) = (nx * 4096 / wide, ny * 4096 / tall);
    let grows = zelqa_gfx::isqrt(gx * gx + gy * gy).max(1);
    ((times - 4096) * times * 256 / grows).clamp(-1 << 24, 1 << 24) as i32
}

/// How far the middle of a pixel is outside a box with round corners, in 1/256 pixels.
fn outside(r: PxRect, round: Round, x: i32, y: i32) -> i32 {
    let (left, top) = (2 * (x - r.x) < r.w, 2 * (y - r.y) < r.h);
    let at = match (left, top) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    };
    let (wide, tall) = (round.wide[at], round.tall[at]);
    let off = |v: i32, from: i32, size: i32, round: i32| {
        let v = 2 * v + 1;
        (2 * (from + round) - v).max(v - 2 * (from + size - round))
    };
    let (dx, dy) = (off(x, r.x, r.w, wide), off(y, r.y, r.h, tall));
    if dx > 0 && dy > 0 {
        past_bend((wide, tall), dx, dy)
    } else {
        (dx * 128 - wide * 256).max(dy * 128 - tall * 256)
    }
}

/// How dark a shadow is `far` outside its edge, of 255: from all to nothing, `soft`
/// pixels to each side, slowly at both ends.
fn softly(far: i32, soft: i32) -> i32 {
    let whole = i64::from(soft) * 512;
    let t = (i64::from(soft) * 256 - i64::from(far)).clamp(0, whole) * 1024 / whole;
    (((t * t * (3 * 1024 - 2 * t)) >> 20) * 255 / 1024) as i32
}

/// How much of the pixel at (`x`, `y`) of a box with round corners is in it, of 255.
fn covered(r: PxRect, round: Round, x: i32, y: i32) -> i32 {
    let (left, top) = (x - r.x, y - r.y);
    let (right, low) = (r.w - 1 - left, r.h - 1 - top);
    if left < 0 || top < 0 || right < 0 || low < 0 {
        return 0;
    }
    let from = [(left, top), (right, top), (right, low), (left, low)];
    let bends = round.wide.into_iter().zip(round.tall);
    let mut near = from.into_iter().zip(bends);
    let Some(((x, y), bend)) = near.find(|((x, y), (w, t))| x < w && y < t) else {
        return 255;
    };
    let far = past_bend(bend, 2 * (bend.0 - x) - 1, 2 * (bend.1 - y) - 1);
    (128 - far).clamp(0, 255)
}

/// A line of `wide` pixels round a box, along its corners.
fn ring_box(c: &mut Canvas<'_>, r: PxRect, round: Round, wide: i32, (ink, covers): (Color, u8)) {
    let inner = PxRect::new(r.x + wide, r.y + wide, r.w - 2 * wide, r.h - 2 * wide);
    let band = round.most().max(wide) + 1;
    let (top, low) = (r.y.max(0), (r.y + r.h).min(c.height()));
    for y in top..low {
        let edge = y < r.y + band || y >= r.y + r.h - band;
        let mut x = r.x.max(0);
        while x < (r.x + r.w).min(c.width()) {
            if !edge && x >= r.x + band && x < r.x + r.w - band {
                x = r.x + r.w - band;
                continue;
            }
            let own = covered(r, round, x, y) - covered(inner, round.each(|r| r - wide), x, y);
            if own > 0 {
                c.blend(x, y, ink, (own * i32::from(covers) / 255) as u8);
            }
            x += 1;
        }
    }
}

/// The pixels outside the round corners of a box, as they were before something was painted
/// in it that knows nothing of its corners.
#[derive(Debug, Default)]
struct Corners(Vec<(i32, i32, Color, u8)>);

impl Corners {
    /// Of the box `r`, where `seen` is.
    fn of(c: &Canvas<'_>, r: PxRect, round: Round, seen: PxRect) -> Self {
        let mut all = Vec::new();
        let [a, b, d, e] = round.wide;
        let [at, bt, dt, et] = round.tall;
        for (x, y, w, h) in [
            (r.x, r.y, a, at),
            (r.x + r.w - b, r.y, b, bt),
            (r.x + r.w - d, r.y + r.h - dt, d, dt),
            (r.x, r.y + r.h - et, e, et),
        ] {
            let Some(part) = intersect(PxRect::new(x, y, w, h), seen) else {
                continue;
            };
            for y in part.y..part.y + part.h {
                for x in part.x..part.x + part.w {
                    let out = 255 - covered(r, round, x, y);
                    if out > 0
                        && let Some(px) = c.get(x, y)
                    {
                        let [_, red, green, blue] = px.to_be_bytes();
                        all.push((x, y, Color::rgb(red, green, blue), out as u8));
                    }
                }
            }
        }
        Corners(all)
    }

    fn put_back(&mut self, c: &mut Canvas<'_>) {
        for (x, y, color, out) in self.0.drain(..) {
            c.blend(x, y, color, out);
        }
    }
}

/// Paints what `draw` plots as a haze with an edge `soft` pixels to each side.
fn haze(
    c: &mut Canvas<'_>,
    (whole, seen, soft): (PxRect, PxRect, i32),
    (ink, covers): (Color, u8),
    draw: impl FnOnce(&mut dyn FnMut(i32, i32, u8)) -> i32,
) {
    // So large that it is no shadow of words any more.
    if i64::from(whole.w) * i64::from(whole.h) > 4_000_000 || whole.w <= 0 || whole.h <= 0 {
        return;
    }
    let (w, h) = (whole.w as usize, whole.h as usize);
    let mut mask = alloc::vec![0u8; w * h];
    draw(&mut |x, y, a| {
        let (x, y) = (x - whole.x, y - whole.y);
        if x >= 0 && y >= 0 && x < whole.w && y < whole.h {
            let at = &mut mask[y as usize * w + x as usize];
            *at = (*at).max(a);
        }
    });
    // Twice the mean of what is near, both ways, is close to a true haze.
    let near = (soft as usize).div_ceil(2);
    let mut line = Vec::with_capacity(w.max(h));
    let mut smooth = |from: usize, step: usize, count: usize, mask: &mut [u8]| {
        line.clear();
        line.extend((0..count).map(|n| u32::from(mask[from + n * step])));
        let wide = 2 * near as u32 + 1;
        let mut sum: u32 = line.iter().take(near).sum();
        for n in 0..count {
            sum += line.get(n + near).copied().unwrap_or(0);
            mask[from + n * step] = (sum / wide) as u8;
            sum -= n.checked_sub(near).map_or(0, |n| line[n]);
        }
    };
    for _ in 0..2 {
        for y in 0..h {
            smooth(y * w, 1, w, &mut mask);
        }
        for x in 0..w {
            smooth(x, w, h, &mut mask);
        }
    }
    for y in seen.y..seen.y + seen.h {
        for x in seen.x..seen.x + seen.w {
            let own = mask[(y - whole.y) as usize * w + (x - whole.x) as usize];
            c.blend(x, y, ink, (u32::from(own) * u32::from(covers) / 255) as u8);
        }
    }
}

/// Which way a point lies, in 65,536ths of a turn from straight up and to the right.
pub(crate) fn turned_to(x: f32, y: f32) -> i64 {
    let (dx, dy) = (x.max(-x), y.max(-y));
    let (small, large) = (dx.min(dy), dx.max(dy));
    if large <= 0.0 {
        return 0;
    }
    let z = small / large;
    let q = z * z;
    // An eighth of a turn, as close as a hundred thousandth of it.
    let near = z
        * (0.999_977_26
            + q * (-0.332_623_47
                + q * (0.193_543_46 + q * (-0.116_432_87 + q * (0.052_653_32 - q * 0.011_721_2)))));
    let near = near / (2.0 * core::f32::consts::PI);
    // From straight up or down, and then in which quarter.
    let from = if dx <= dy { near } else { 0.25 - near };
    let turn = match (x >= 0.0, y <= 0.0) {
        (true, true) => from,
        (true, false) => 0.5 - from,
        (false, false) => 0.5 + from,
        (false, true) => 1.0 - from,
    };
    (turn * 65_536.0) as i64
}

/// How many shades a blend is worked out in before it is painted.
const SHADES: usize = 1024;

/// The shades from the first of `stops` to the last.
fn shades(stops: &[Stop]) -> Vec<(Color, u8)> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return Vec::new();
    };
    let span = i64::from(last.at) - i64::from(first.at);
    let mut at = 0;
    let mut out = Vec::with_capacity(SHADES);
    for n in 0..SHADES as i64 {
        let here = i64::from(first.at) + span * n / (SHADES as i64 - 1);
        while at + 2 < stops.len() && i64::from(stops[at + 1].at) <= here {
            at += 1;
        }
        let (a, b) = (&stops[at], &stops[(at + 1).min(stops.len() - 1)]);
        let wide = i64::from(b.at) - i64::from(a.at);
        let part = if wide > 0 {
            ((here - i64::from(a.at)) * 256 / wide).clamp(0, 256)
        } else {
            256
        };
        // Weighed by how much each covers, so that what cannot be seen lends no colour.
        let covers = i64::from(a.covers) * (256 - part) + i64::from(b.covers) * part;
        let mix = |of: fn(&Color) -> u8| {
            let a = i64::from(of(&a.ink)) * i64::from(a.covers) * (256 - part);
            let b = i64::from(of(&b.ink)) * i64::from(b.covers) * part;
            ((a + b + covers / 2) / covers.max(1)) as u8
        };
        let ink = Color::rgb(mix(|c| c.r), mix(|c| c.g), mix(|c| c.b));
        out.push((ink, (covers / 256) as u8));
    }
    // What is before the first and after the last is theirs, however near they are.
    out[0] = (first.ink, first.covers);
    out[SHADES - 1] = (last.ink, last.covers);
    out
}

#[allow(clippy::too_many_arguments)]
/// Paints a blend in the box `r`, in pieces of the size `piece`, where `seen` is.
fn blend_box(
    c: &mut Canvas<'_>,
    seen: PxRect,
    (r, round): (PxRect, Round),
    (run, stops, repeats): (Run, &[Stop], bool),
    piece: (i32, i32),
    begins: (i32, i32),
    k: i32,
) {
    let shades = shades(stops);
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return;
    };
    let from = i64::from(first.at);
    let span = i64::from(last.at) - from;
    // The middle of a pixel, in 1/256 CSS pixels from the corner of its piece.
    let of = |v: i32| i64::from(2 * v + 1) * 128 / i64::from(k);
    let place = |x: i32, y: i32| -> i64 {
        let (x, y) = (of(x), of(y));
        match run {
            Run::Along { from: a, to: b } => {
                let (dx, dy) = (
                    i64::from(b.0) - i64::from(a.0),
                    i64::from(b.1) - i64::from(a.1),
                );
                let along = (x - i64::from(a.0)) * dx + (y - i64::from(a.1)) * dy;
                let long = ((dx * dx + dy * dy) >> 16).max(1);
                along / long
            }
            Run::Out { at, reach } => {
                let dx = (x - i64::from(at.0)) * 4096 / i64::from(reach.0);
                let dy = (y - i64::from(at.1)) * 4096 / i64::from(reach.1);
                let far = dx.clamp(-1 << 24, 1 << 24).pow(2) + dy.clamp(-1 << 24, 1 << 24).pow(2);
                zelqa_gfx::isqrt(far) * 16
            }
            Run::Round { at, from: past } => {
                let turn = turned_to((x - i64::from(at.0)) as f32, (y - i64::from(at.1)) as f32);
                (turn - i64::from(past)).rem_euclid(65_536)
            }
        }
    };
    let shade = |at: i64| -> (Color, u8) {
        let at = at - from;
        if span <= 0 {
            return shades[if at < 0 { 0 } else { SHADES - 1 }];
        }
        let at = if repeats {
            at.rem_euclid(span)
        } else {
            at.clamp(0, span)
        };
        shades[(at * (SHADES as i64 - 1) / span) as usize]
    };
    let edge = round.most();
    let corner = |v: i32, from: i32, size: i32| v < from + edge || v >= from + size - edge;
    let (wide, high) = (piece.0.max(1), piece.1.max(1));
    // Where it goes straight down a whole row has one colour.
    let even = matches!(run, Run::Along { from: a, to: b } if a.0 == b.0);
    for y in seen.y..seen.y + seen.h {
        let py = (y - r.y - begins.1).rem_euclid(high);
        let row = even.then(|| shade(place(0, py)));
        for x in seen.x..seen.x + seen.w {
            let (ink, covers) = match row {
                Some(own) => own,
                None => shade(place((x - r.x - begins.0).rem_euclid(wide), py)),
            };
            let own = if corner(x, r.x, r.w) && corner(y, r.y, r.h) {
                (covered(r, round, x, y) * i32::from(covers) / 255) as u8
            } else {
                covers
            };
            c.blend(x, y, ink, own);
        }
    }
}

/// Convenience wrapper: paints at the origin, clipped to the canvas.
pub fn paint(
    c: &mut Canvas<'_>,
    layout: &Layout,
    palette: &Palette,
    page: Color,
    image: fn(&str) -> Option<&'static [u8]>,
) {
    let clip = PxRect::new(0, 0, c.width(), c.height());
    if let Some(caret) = paint_at(c, layout, palette, page, ((0, 0), 1), clip, image) {
        c.fill_rect(caret, palette.accent);
    }
}

/// The bars that show how far a box is scrolled, thin and over what is in it.
fn paint_bars(c: &mut Canvas<'_>, view: &View, (origin, k): ((i32, i32), i32), clip: PxRect) {
    for r in [0, 1].into_iter().filter_map(|way| view.bar(way)) {
        let r = PxRect::new(r.x * k + origin.0, r.y * k + origin.1, r.w * k, r.h * k);
        let thick = r.w.min(r.h);
        // Round at its ends: how far a pixel is outside the round of the corner.
        let out = |at: i32, from: i32, long: i32| {
            let at = 2 * (at - from) + 1;
            (thick - at).max(at - (2 * long - thick)).max(0)
        };
        for y in r.y.max(clip.y)..(r.y + r.h).min(clip.y + clip.h) {
            for x in r.x.max(clip.x)..(r.x + r.w).min(clip.x + clip.w) {
                let (dx, dy) = (out(x, r.x, r.w), out(y, r.y, r.h));
                if dx * dx + dy * dy <= thick * thick {
                    c.blend(x, y, Color::rgb(128, 128, 128), 150);
                }
            }
        }
    }
}

/// How what is in a group is painted.
type Draw<'a> = dyn FnMut(&mut Canvas<'_>, ((i32, i32), i32), PxRect, &Own<'_>) + 'a;

/// Paints what is turned by itself, as far as it comes into `to`. What is seen through it
/// is told by how it differs on black and on white.
#[inline(never)]
fn group(turn: &Turn, to: PxRect, k: i32, within: &Own<'_>, draw: &mut Draw<'_>) -> Option<Group> {
    let from = Turn::around(to, |p| turn.back(p));
    // What is spread out also comes from beyond what is seen.
    let done_to = turn.finish.as_deref();
    let more = done_to.map_or(0, |d| d.reach().into_iter().max().unwrap_or(0)) + 2;
    let from = PxRect::new(
        from.x - more,
        from.y - more,
        from.w + 2 * more,
        from.h + 2 * more,
    );
    let from = intersect(from, turn.rect)?;
    // Made larger, it is drawn larger, so that words stay sharp.
    let most = turn.by.iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
    let mut own = k * (most.div_ceil(65_536).clamp(1, 4) as i32);
    let room = |own: i32| i64::from(from.w) * i64::from(from.h) * i64::from(own * own);
    while own > 1 && room(own) > MOST_OWN / 3 {
        own -= 1;
    }
    let held = within.held + room(own);
    if held > MOST_OWN {
        return None;
    }
    let (w, h) = (from.w * own, from.h * own);
    let mut on = [0x0000_0000u32, 0x00ff_ffff].map(|paper| alloc::vec![paper; (w * h) as usize]);
    // What is turned in it in turn is only painted for the first, or each further in would
    // be twice the work.
    let done = RefCell::default();
    for px in &mut on {
        let mut canvas = Canvas::new(px, w as u32, h as u32)?;
        let at = (-from.x * own, -from.y * own);
        let done = Some(&done);
        draw(
            &mut canvas,
            (at, own),
            PxRect::new(0, 0, w, h),
            &Own { held, done },
        );
    }
    let [black, white] = on;
    // What is seen through it is told by how much it differs.
    let part = |v: u32, n: u32| (v >> (8 * n) & 255) as i32;
    let px = black.iter().zip(&white).map(|(b, w)| {
        let through: i32 = (0..3).map(|n| part(*w, n) - part(*b, n)).sum();
        let covers = 255 - (through / 3).clamp(0, 255);
        [part(*b, 0), part(*b, 1), part(*b, 2), covers].map(|v| v as u8)
    });
    let mut made = finish::Own {
        w,
        h,
        px: px.collect(),
    };
    if let Some(done) = done_to {
        made.filter(&done.filters, own);
        if let Some(points) = &done.shape {
            let corner = (turn.corner.0 - from.x, turn.corner.1 - from.y);
            let points: Vec<(i32, i32)> = points
                .iter()
                .map(|p| ((p.0 + corner.0 * 256) * own, (p.1 + corner.1 * 256) * own))
                .collect();
            made.keep(&points, done.uneven);
        }
    }
    let px = made.px;
    Some(Group { from, own, px })
}

/// Paints something turned, each point where it goes.
#[inline(never)]
fn paint_turned(
    c: &mut Canvas<'_>,
    turn: &Turn,
    (origin, k): ((i32, i32), i32),
    clip: PxRect,
    within: &Own<'_>,
    draw: &mut Draw<'_>,
) {
    // The part of the page that is seen, and of what is turned that comes there.
    let page = PxRect::new(
        (clip.x - origin.0).div_euclid(k),
        (clip.y - origin.1).div_euclid(k),
        clip.w / k + 2,
        clip.h / k + 2,
    );
    let to = Turn::around(turn.rect, |p| Some(turn.to(p)));
    let Some(to) = intersect(to, page) else {
        return;
    };
    let which = core::ptr::from_ref(turn) as usize;
    let before = within.done.and_then(|done| {
        let mut done = done.borrow_mut();
        let at = done.iter().position(|d| d.0 == which)?;
        Some(done.swap_remove(at).1)
    });
    let made = match before {
        Some(made) => made,
        None => {
            let made = group(turn, to, k, within, draw).map(Rc::new);
            if let Some(done) = within.done {
                done.borrow_mut().push((which, made.clone()));
            }
            made
        }
    };
    let Some(made) = made else {
        return;
    };
    let (from, own, px) = (made.from, made.own, &made.px);
    let mix = turn.finish.as_ref().map_or(Mix::Over, |d| d.mix);
    let (w, h) = (from.w * own, from.h * own);
    let seen = PxRect::new(to.x * k + origin.0, to.y * k + origin.1, to.w * k, to.h * k);
    let Some(seen) = intersect(seen, clip) else {
        return;
    };
    // Between four points: blue, green and red on black, and what is seen through it.
    let at = |x: i32, y: i32| -> [i32; 4] {
        if x < 0 || y < 0 || x >= w || y >= h {
            return [0; 4];
        }
        px[(y * w + x) as usize].map(i32::from)
    };
    let (k, own) = (k as f32, own as f32);
    for y in seen.y..seen.y + seen.h {
        for x in seen.x..seen.x + seen.w {
            let here = ((x - origin.0) as f32 + 0.5, (y - origin.1) as f32 + 0.5);
            let Some((fx, fy)) = turn.back((here.0 / k, here.1 / k)) else {
                return;
            };
            let fx = ((fx - from.x as f32) * own - 0.5) * 256.0;
            let fy = ((fy - from.y as f32) * own - 0.5) * 256.0;
            let (fx, fy) = (super::web::value::whole(fx), super::web::value::whole(fy));
            let (ix, iy, px, py) = (fx >> 8, fy >> 8, fx & 255, fy & 255);
            let all = [
                at(ix, iy),
                at(ix + 1, iy),
                at(ix, iy + 1),
                at(ix + 1, iy + 1),
            ];
            let mut sum = [0u32; 4];
            for (n, sum) in sum.iter_mut().enumerate() {
                let top = all[0][n] * (256 - px) + all[1][n] * px;
                let low = all[2][n] * (256 - px) + all[3][n] * px;
                *sum = ((top * (256 - py) + low * py + 32_768) >> 16) as u32;
            }
            put(c, x, y, mixed(c, (x, y), sum, mix), 255);
        }
    }
}

/// A point as it is to be put on what is there, by how the two go together.
fn mixed(c: &Canvas<'_>, (x, y): (i32, i32), own: [u32; 4], mix: Mix) -> [u32; 4] {
    let [b, g, r, a] = own;
    if mix == Mix::Over || a == 0 {
        return own;
    }
    let Some(behind) = c.get(x, y) else {
        return own;
    };
    let part = |v: u32| (v * 255 / a).min(255) as u8;
    let of = |n: u32| (behind >> (8 * n) & 255) as u8;
    let [r, g, b] = mix.of([of(2), of(1), of(0)], [part(r), part(g), part(b)]);
    let over = |v: u8| (u32::from(v) * a + 127) / 255;
    [over(b), over(g), over(r), a]
}

/// Changes what has been painted in the box `r`, as far as it is `seen`.
fn paint_behind(
    c: &mut Canvas<'_>,
    (r, round): (PxRect, Round),
    seen: PxRect,
    filters: &[finish::Filter],
    k: i32,
) {
    let done = finish::Done {
        filters: filters.to_vec(),
        ..finish::Done::default()
    };
    let more = done.reach().into_iter().max().unwrap_or(0) * k;
    let page = PxRect::new(0, 0, c.width(), c.height());
    let wide = PxRect::new(
        seen.x - more,
        seen.y - more,
        seen.w + 2 * more,
        seen.h + 2 * more,
    );
    let Some(from) = intersect(wide, page) else {
        return;
    };
    let each =
        (from.y..from.y + from.h).flat_map(|y| (from.x..from.x + from.w).map(move |x| (x, y)));
    let px = each.map(|(x, y)| {
        let v = c.get(x, y).unwrap_or(0);
        [v as u8, (v >> 8) as u8, (v >> 16) as u8, 255]
    });
    let mut own = finish::Own {
        w: from.w,
        h: from.h,
        px: px.collect(),
    };
    own.filter(filters, k);
    for y in seen.y..seen.y + seen.h {
        for x in seen.x..seen.x + seen.w {
            let [b, g, r2, a] = own.px[((y - from.y) * from.w + x - from.x) as usize];
            let covers = covered(r, round, x, y).clamp(0, 255) as u8;
            put(c, x, y, [b, g, r2, a].map(u32::from), covers);
        }
    }
}

/// Fills `r` with a picture over and over, as far as it is `seen`: how large each is, from
/// one to the next, and where the first begins.
fn paint_tiles(
    c: &mut Canvas<'_>,
    pix: &Pix,
    (r, seen): (PxRect, PxRect),
    (size, step, begins): ((i32, i32), (i32, i32), (i32, i32)),
    part: u8,
) {
    let step = (step.0.max(1), step.1.max(1));
    let first = |from: i32, at: i32, step: i32| (at - from).div_euclid(step);
    let origin = (r.x + begins.0, r.y + begins.1);
    let columns = first(origin.0, seen.x, step.0)..=first(origin.0, seen.x + seen.w - 1, step.0);
    let rows = first(origin.1, seen.y, step.1)..=first(origin.1, seen.y + seen.h - 1, step.1);
    let many = (columns.end() - columns.start() + 1) * (rows.end() - rows.start() + 1);
    // Many small ones are made one larger one, close together.
    let mut held = None;
    let mut size = size;
    let mut step = step;
    let mut origin = origin;
    if many > 64 && size.0 <= 256 && size.1 <= 256 {
        let grow = |step: i32| (256 / step).max(1);
        let (across, down) = (grow(step.0), grow(step.1));
        let (w, h) = (step.0 * across, step.1 * down);
        let one = resized(pix, size.0, size.1);
        let mut px = alloc::vec![0u32; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let (ix, iy) = (x % step.0, y % step.1);
                if ix < size.0 && iy < size.1 {
                    px[(y * w + x) as usize] = one.px[(iy * size.0 + ix) as usize];
                }
            }
        }
        origin.0 += first(origin.0, seen.x, step.0) * step.0;
        origin.1 += first(origin.1, seen.y, step.1) * step.1;
        (size, step) = ((w, h), (w, h));
        held = Some(Pix { w, h, wide: w, px });
    }
    let pix = held.as_ref().unwrap_or(pix);
    let from = (
        first(origin.0, seen.x, step.0),
        first(origin.1, seen.y, step.1),
    );
    let mut y = origin.1 + from.1 * step.1;
    while y < seen.y + seen.h {
        let mut x = origin.0 + from.0 * step.0;
        while x < seen.x + seen.w {
            let target = PxRect::new(x, y, size.0, size.1);
            if let Some(own) = intersect(target, seen) {
                paint_picture(c, pix, target, own, part);
            }
            x += step.0;
        }
        y += step.1;
    }
}

/// The picture made this large: each pixel the mean of those it stands for.
fn resized(pix: &Pix, w: i32, h: i32) -> Pix {
    let span = |at: i32, size: i32, of: i32| {
        let low = (i64::from(at) * i64::from(of) / i64::from(size)) as i32;
        let high = (i64::from(at + 1) * i64::from(of) / i64::from(size)) as i32;
        (low.min(of - 1), high.clamp(low + 1, of.max(low + 1)))
    };
    let mut px = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        let (top, low) = span(y, h, pix.h);
        for x in 0..w {
            let (left, right) = span(x, w, pix.w);
            let (mut sum, mut count) = ([0u32; 4], 0);
            for j in (top..low).take(4) {
                for i in (left..right).take(4) {
                    let one = pix.px[(j * pix.w + i) as usize];
                    for (n, part) in sum.iter_mut().enumerate() {
                        *part += one >> (8 * n) & 255;
                    }
                    count += 1;
                }
            }
            let mean = |n: usize| ((sum[n] + count / 2) / count.max(1)) << (8 * n);
            px.push(mean(0) | mean(1) | mean(2) | mean(3));
        }
    }
    Pix { w, h, wide: w, px }
}

/// Stretches a picture over `target`, each pixel the mean of those it stands for, as
/// far as four by four of them, and paints what is in `seen`.
fn paint_picture(c: &mut Canvas<'_>, pix: &Pix, target: PxRect, seen: PxRect, part: u8) {
    let (w, h) = (i64::from(target.w.max(1)), i64::from(target.h.max(1)));
    let (from_w, from_h) = (i64::from(pix.w), i64::from(pix.h));
    let span = |at: i32, from: i32, size: i64, of: i64| {
        let at = i64::from(at - from);
        let low = (at * of / size).clamp(0, of - 1);
        let high = ((at + 1) * of / size).clamp(low + 1, of);
        (low, high)
    };
    let larger = w > from_w || h > from_h;
    for y in seen.y..seen.y + seen.h {
        if larger {
            smooth_row(c, pix, target, seen, y, part);
            continue;
        }
        let (top, low) = span(y, target.y, h, from_h);
        let down = (low - top).clamp(1, 4);
        for x in seen.x..seen.x + seen.w {
            let (left, right) = span(x, target.x, w, from_w);
            let across = (right - left).clamp(1, 4);
            let mut sum = [0u32; 4];
            for j in 0..down {
                let row = top + j * (low - top) / down;
                for i in 0..across {
                    let column = left + i * (right - left) / across;
                    let px = pix.px[(row * from_w + column) as usize];
                    for (n, part) in sum.iter_mut().enumerate() {
                        *part += px >> (8 * n) & 255;
                    }
                }
            }
            let count = (down * across) as u32;
            put(c, x, y, sum.map(|v| (v + count / 2) / count), part);
        }
    }
}

/// Blends blue, green, red and how much it covers, the colours multiplied by the last.
fn put(c: &mut Canvas<'_>, x: i32, y: i32, [b, g, r, a]: [u32; 4], seen: u8) {
    if a == 0 {
        return;
    }
    let part = |v: u32| (v * 255 / a).min(255) as u8;
    let a = (a * u32::from(seen) + 127) / 255;
    c.blend(x, y, Color::rgb(part(r), part(g), part(b)), a as u8);
}

/// One row of a picture made larger: each pixel between the four it comes from.
fn smooth_row(c: &mut Canvas<'_>, pix: &Pix, target: PxRect, seen: PxRect, y: i32, part: u8) {
    // Where the middle of screen pixel `at` falls among `of` pixels, in 256ths.
    let place = |at: i32, from: i32, size: i32, of: i32| {
        let middle = (i64::from(at - from) * 2 + 1) * i64::from(of) * 128;
        let at = middle / i64::from(size.max(1)) - 128;
        let at = at.clamp(0, i64::from(of - 1) * 256);
        let low = (at / 256) as i32;
        (low, (low + 1).min(of - 1), (at % 256) as u32)
    };
    let (top, low, down) = place(y, target.y, target.h, pix.h);
    for x in seen.x..seen.x + seen.w {
        let (left, right, across) = place(x, target.x, target.w, pix.w);
        let at = |column: i32, row: i32| pix.px[(row * pix.w + column) as usize];
        let four = [
            (at(left, top), (256 - across) * (256 - down)),
            (at(right, top), across * (256 - down)),
            (at(left, low), (256 - across) * down),
            (at(right, low), across * down),
        ];
        let mix = |shift: u32| {
            let sum: u32 = four.iter().map(|(p, part)| (p >> shift & 255) * part).sum();
            (sum + 32_768) >> 16
        };
        put(c, x, y, [mix(0), mix(8), mix(16), mix(24)], part);
    }
}

fn paint_png(c: &mut Canvas<'_>, img: &zelqa_png::Image, target: PxRect, clipped: PxRect) {
    if target.w <= 0 || target.h <= 0 {
        return;
    }
    let (iw, ih) = (img.width().max(1), img.height().max(1));
    // The mean of the picture's pixels under each pixel of the screen: skipping some
    // would make a smaller picture grainy.
    let span = |at: i32, side: i32, source: u32| {
        let from = (at as u32 * source / side as u32).min(source - 1);
        let to = ((at as u32 + 1) * source / side as u32).clamp(from + 1, source);
        from..to
    };
    for y in clipped.y..clipped.y + clipped.h {
        for x in clipped.x..clipped.x + clipped.w {
            let (mut sum, mut alpha, mut n) = ([0u32; 3], 0u32, 0u32);
            for sy in span(y - target.y, target.h, ih) {
                for sx in span(x - target.x, target.w, iw) {
                    if let Some(px) = img.pixel(sx, sy) {
                        let a = u32::from(px.a);
                        for (s, v) in sum.iter_mut().zip([px.r, px.g, px.b]) {
                            *s += u32::from(v) * a;
                        }
                        alpha += a;
                    }
                    n += 1;
                }
            }
            if alpha > 0 {
                let [r, g, b] = sum.map(|s| (s / alpha) as u8);
                c.blend(x, y, Color::rgb(r, g, b), (alpha / n) as u8);
            }
        }
    }
}

/// How far the text in a field `room` wide is moved to the left: as far as it was `held`,
/// or as near to that as shows the caret.
fn slide_for(to_caret: i32, room: i32, held: i32, k: i32) -> i32 {
    held.clamp((to_caret + 3 * k - room).max(0), to_caret)
}

/// How far the text in field `id`, `width` CSS pixels wide, is moved to the left.
pub fn field_slide(form: &FormState, id: &str, width: i32) -> i32 {
    let to_caret = text_w(&form.value(id)[..form.caret(id)], 15, false);
    slide_for(to_caret, width - 16, form.held_slide(id), 1)
}

/// The byte of `text` that a click `x` from the left of a field is nearest to, when the text
/// is moved `slide` to the left. All in CSS pixels.
pub fn field_at(text: &str, slide: i32, x: i32) -> usize {
    let x = x - 8 + slide;
    let places = text.char_indices().map(|(at, _)| at).chain([text.len()]);
    places
        .min_by_key(|&at| (text_w(&text[..at], 15, false) - x).abs())
        .unwrap_or(text.len())
}

fn paint_input(
    c: &mut Canvas<'_>,
    (rect, k): (PxRect, i32),
    kind: InputKind,
    (text, before, held, colors): (&str, usize, i32, Option<(Color, Color)>),
    checked: bool,
    focused: bool,
    palette: &Palette,
) -> Option<Rect> {
    let r = Rect::new(rect.x, rect.y, rect.w, rect.h);
    let px = 15 * k as u32;
    let edge = if focused {
        palette.accent
    } else {
        palette.line
    };
    // A border drawn as a larger shape under a smaller one, so the corners are smooth.
    let field = |c: &mut Canvas<'_>, radius: i32, fill: Color| {
        c.fill_round_rect(r, radius * k, edge, 255);
        let inner = Rect::new(r.x + k, r.y + k, r.w - 2 * k, r.h - 2 * k);
        c.fill_round_rect(inner, (radius - 1) * k, fill, 255);
    };
    match kind {
        InputKind::Text => {
            field(c, 6, palette.surface_raised);
            // The text slides to the left as far as it takes to show the caret.
            let room = Rect::new(r.x + 8 * k, r.y + k, r.w - 16 * k, r.h - 2 * k);
            let to_caret = text_w(&text[..before], px, false);
            let slide = if focused {
                slide_for(to_caret, room.w, held * k, k)
            } else {
                0
            };
            let x = room.x - slide;
            c.within(room, |c| {
                draw_str(c, text, x, r.y + 18 * k, px, false, palette.text);
            });
            if focused {
                let at = x + to_caret + k;
                return Some(Rect::new(at, r.y + 5 * k, 2 * k, r.h - 10 * k));
            }
        }
        InputKind::Checkbox => {
            field(c, 4, palette.surface_raised);
            if checked {
                let mark = Rect::new(r.x + 4 * k, r.y + 4 * k, r.w - 8 * k, r.h - 8 * k);
                c.fill_round_rect(mark, 2 * k, palette.accent, 255);
            }
        }
        InputKind::Button | InputKind::Submit => {
            let (bg, fg) = match (colors, kind) {
                (Some(own), _) => own,
                (None, InputKind::Submit) => (palette.accent, palette.on_accent),
                _ => (palette.surface, palette.text),
            };
            field(c, 7, bg);
            let tw = text_w(text, px, true);
            draw_str(c, text, r.x + (r.w - tw) / 2, r.y + 19 * k, px, true, fg);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::Stylesheet;
    use crate::html;
    use crate::layout::{FormState, layout_document};
    use crate::pages;
    use alloc::vec;
    use alloc::vec::Vec;

    fn frame(page: &pages::Page, w: u32, h: u32) -> (Vec<u32>, Layout) {
        let doc = html::parse(page.html).unwrap();
        let sheet = Stylesheet::parse(page.css).unwrap();
        let palette = zelqa_design::Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, w as i32 - 24, &FormState::new());
        let mut px = vec![0u32; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w, h).unwrap();
        paint(
            &mut c,
            &layout,
            palette,
            palette.surface_raised,
            pages::image,
        );
        (px, layout)
    }

    #[test]
    fn paints_pages_with_text_images_and_controls() {
        let home = pages::page("hjem").unwrap();
        let (px, layout) = frame(home, 640, 520);
        assert!(
            layout
                .paints
                .iter()
                .any(|p| matches!(p, Paint::Image { .. }))
        );
        assert!(
            layout
                .paints
                .iter()
                .any(|p| matches!(p, Paint::Text { .. }))
        );
        let background = zelqa_gfx::rgb(zelqa_design::Appearance::Light.palette().surface_raised);
        assert!(px.iter().any(|&p| p != background));
        let (px2, _) = frame(home, 640, 520);
        assert_eq!(px, px2);
        let form = pages::page("skjema").unwrap();
        let (px3, layout3) = frame(form, 640, 520);
        assert_ne!(px, px3);
        assert_ne!(layout.paints.len(), layout3.paints.len());
    }

    #[test]
    fn missing_image_draws_a_placeholder_not_a_panic() {
        let doc = html::parse("<body><img src=\"missing.png\" width=\"80\" height=\"40\"></body>")
            .unwrap();
        let sheet = Stylesheet::parse("").unwrap();
        let palette = zelqa_design::Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, 200, &FormState::new());
        let mut px = vec![0u32; 120 * 80];
        let mut c = Canvas::new(&mut px, 120, 80).unwrap();
        paint(
            &mut c,
            &layout,
            palette,
            palette.surface_raised,
            pages::image,
        );
        assert!(px.iter().any(|&p| p == zelqa_gfx::rgb(palette.line)));
    }

    #[test]
    fn paint_at_translates_and_clips_to_the_window() {
        let home = pages::page("hjem").unwrap();
        let doc = html::parse(home.html).unwrap();
        let sheet = Stylesheet::parse(home.css).unwrap();
        let palette = zelqa_design::Appearance::Light.palette();
        let layout = layout_document(&doc, &sheet, palette, 240, &FormState::new());
        let mut px = vec![0u32; 300 * 220];
        let bg = zelqa_gfx::rgb(palette.background);
        px.fill(bg);
        let mut c = Canvas::new(&mut px, 300, 220).unwrap();
        let clip = PxRect::new(20, 30, 200, 120);
        paint_at(
            &mut c,
            &layout,
            palette,
            palette.surface_raised,
            ((20, 30), 1),
            clip,
            pages::image,
        );
        // Pixels outside the clip keep the background.
        assert_eq!(px[0], bg);
        assert_eq!(px[219 * 300 + 299], bg);
        // Inside the clip some page pixel differs.
        assert!(px.iter().skip(30 * 300 + 20).take(120).any(|&p| p != bg));
    }
}
