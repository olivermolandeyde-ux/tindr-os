// SPDX-License-Identifier: Apache-2.0
//! Thin line icons for controls, drawn from strokes so they are sharp at any size.

use super::*;

/// The line icons of the top bar and the control center.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineIcon {
    Search,
    Sliders,
    Back,
    Moon,
    Bell,
    Motion,
    Tiles,
    Clipboard,
    Document,
    Pin,
    Close,
    Redo,
    Forward,
    Undo,
    Clock,
    Gear,
    Picture,
    Archive,
    Lock,
    Window,
}

/// Points on a circle, in tenths of a glyph unit: 16 steps from three o'clock, clockwise.
const CIRCLE: [(i32, i32); 17] = [
    (1000, 0),
    (924, 383),
    (707, 707),
    (383, 924),
    (0, 1000),
    (-383, 924),
    (-707, 707),
    (-924, 383),
    (-1000, 0),
    (-924, -383),
    (-707, -707),
    (-383, -924),
    (0, -1000),
    (383, -924),
    (707, -707),
    (924, -383),
    (1000, 0),
];

/// Draws `glyph` with thin round strokes on a 24×24 grid centred in `r`; `size` is
/// the grid's side in pixels.
pub(crate) fn draw(
    c: &mut Canvas<'_>,
    glyph: LineIcon,
    r: Rect,
    size: i32,
    color: zelqa_design::Color,
) {
    // Grid coordinates are in tenths, so 240 is the whole side; the canvas takes 1/256 px.
    let (ox, oy) = ((2 * r.x + r.w - size) * 128, (2 * r.y + r.h - size) * 128);
    let at = |(x, y): (i32, i32)| (ox + x * size * 256 / 240, oy + y * size * 256 / 240);
    let width = 18 * size * 256 / 240;
    let mut line = |pts: &[(i32, i32)]| {
        let pts: Vec<(i32, i32)> = pts.iter().map(|&p| at(p)).collect();
        c.stroke(&pts, width, color, 255);
    };
    let arc = |cx: i32, cy: i32, radius: i32, from: usize, to: usize| -> Vec<(i32, i32)> {
        (from..=to)
            .map(|i| {
                let (x, y) = CIRCLE[i % 16];
                (cx + x * radius / 1000, cy + y * radius / 1000)
            })
            .collect()
    };
    let square = |x: i32, y: i32, side_x: i32, side_y: i32| {
        [
            (x, y),
            (x + side_x, y),
            (x + side_x, y + side_y),
            (x, y + side_y),
            (x, y),
        ]
    };
    match glyph {
        LineIcon::Search => {
            line(&arc(105, 105, 65, 0, 16));
            line(&[(153, 153), (205, 205)]);
        }
        LineIcon::Sliders => {
            line(&[(35, 80), (120, 80)]);
            line(&arc(145, 80, 25, 0, 16));
            line(&[(170, 80), (205, 80)]);
            line(&[(35, 160), (70, 160)]);
            line(&arc(95, 160, 25, 0, 16));
            line(&[(120, 160), (205, 160)]);
        }
        LineIcon::Back => {
            line(&[(145, 45), (75, 120), (145, 195)]);
        }
        LineIcon::Forward => {
            line(&[(95, 45), (165, 120), (95, 195)]);
        }
        LineIcon::Close => {
            line(&[(60, 60), (180, 180)]);
            line(&[(180, 60), (60, 180)]);
        }
        LineIcon::Document => {
            line(&[
                (145, 30),
                (55, 30),
                (55, 210),
                (185, 210),
                (185, 70),
                (145, 30),
                (145, 70),
                (185, 70),
            ]);
            line(&[(85, 115), (155, 115)]);
            line(&[(85, 155), (155, 155)]);
        }
        LineIcon::Pin => {
            line(&[(80, 35), (160, 35)]);
            line(&[
                (95, 35),
                (90, 100),
                (60, 135),
                (180, 135),
                (150, 100),
                (145, 35),
            ]);
            line(&[(120, 135), (120, 210)]);
        }
        LineIcon::Redo => {
            line(&[(160, 45), (200, 85), (160, 125)]);
            let mut pts = vec![(200, 85), (100, 85)];
            pts.extend(arc(100, 140, 55, 4, 12).into_iter().rev());
            pts.push((150, 195));
            line(&pts);
        }
        LineIcon::Moon => {
            // Outer edge the long way round, inner edge back.
            let mut pts = arc(115, 125, 80, 0, 12);
            pts.extend([(98, 75), (105, 105), (130, 132), (163, 140), (195, 125)]);
            line(&pts);
        }
        LineIcon::Bell => {
            let mut pts = vec![(45, 170), (65, 145), (65, 100)];
            pts.extend(arc(120, 95, 55, 8, 16));
            pts.extend([(175, 145), (195, 170), (45, 170)]);
            line(&pts);
            line(&[(105, 200), (120, 205), (135, 200)]);
        }
        LineIcon::Motion => {
            // A ball and the trail it leaves.
            line(&arc(155, 120, 50, 0, 16));
            line(&[(30, 85), (85, 85)]);
            line(&[(20, 120), (75, 120)]);
            line(&[(30, 155), (85, 155)]);
        }
        LineIcon::Tiles => {
            line(&square(35, 50, 170, 140));
            line(&[(120, 50), (120, 190)]);
        }
        LineIcon::Clipboard => {
            line(&[
                (85, 50),
                (50, 50),
                (50, 210),
                (190, 210),
                (190, 50),
                (155, 50),
            ]);
            line(&square(85, 32, 70, 36));
            line(&[(85, 115), (155, 115)]);
            line(&[(85, 155), (135, 155)]);
        }
        LineIcon::Undo => {
            line(&[(80, 45), (40, 85), (80, 125)]);
            let mut pts = vec![(40, 85), (140, 85)];
            pts.extend(arc(140, 140, 55, 12, 20));
            pts.push((90, 195));
            line(&pts);
        }
        LineIcon::Clock => {
            line(&arc(120, 120, 85, 0, 16));
            line(&[(120, 70), (120, 120), (155, 140)]);
        }
        LineIcon::Gear => {
            // Eight teeth: out, along, in and along, all the way round.
            let mut pts = Vec::new();
            for step in 0..33usize {
                let (x, y) = CIRCLE[step.div_ceil(2) % 16];
                let radius = if (step / 2) % 2 == 0 { 92 } else { 68 };
                pts.push((120 + x * radius / 1000, 120 + y * radius / 1000));
            }
            line(&pts);
            line(&arc(120, 120, 28, 0, 16));
        }
        LineIcon::Picture => {
            line(&square(35, 45, 170, 150));
            line(&[(35, 175), (90, 115), (130, 155), (155, 130), (205, 175)]);
            line(&arc(150, 88, 14, 0, 16));
        }
        LineIcon::Archive => {
            line(&square(35, 45, 170, 45));
            line(&[(50, 90), (50, 200), (190, 200), (190, 90)]);
            line(&[(98, 130), (142, 130)]);
        }
        LineIcon::Lock => {
            line(&square(50, 110, 140, 95));
            let mut pts = vec![(80, 110), (80, 80)];
            pts.extend(arc(120, 80, 40, 8, 16));
            pts.push((160, 110));
            line(&pts);
        }
        LineIcon::Window => {
            line(&square(35, 45, 170, 150));
            line(&[(35, 88), (205, 88)]);
        }
    }
}

/// A small arrow that points right: this row opens something.
pub(crate) fn draw_chevron(c: &mut Canvas<'_>, r: Rect, k: i32, color: zelqa_design::Color) {
    let (x, y) = ((r.x + r.w / 2) * 256, (r.y + r.h / 2) * 256);
    let d = 4 * 256 * k;
    c.stroke(
        &[(x - d / 2, y - d), (x + d / 2, y), (x - d / 2, y + d)],
        3 * 256 * k / 2,
        color,
        255,
    );
}
