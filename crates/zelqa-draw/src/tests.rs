// SPDX-License-Identifier: Apache-2.0

extern crate std;

use alloc::vec::Vec;

use crate::*;

const BLACK: Ink = Ink::Flat([0, 0, 0, 255]);

fn spots(all: Vec<Chain>) -> Vec<Vec<Spot>> {
    all.into_iter().map(|c| c.0).collect()
}

/// How much `d` covers of a picture of 20 by 20, in pixels.
fn area(d: &str, how: Fill) -> f32 {
    let mut sheet = Sheet::new(20, 20);
    let lines = spots(Outline::read(d).straight(Matrix::default(), 1.0));
    sheet.fill(&lines, how, &BLACK, 1.0, None);
    covered(&sheet)
}

fn covered(sheet: &Sheet) -> f32 {
    sheet.px.iter().map(|p| (p >> 24) as f32 / 255.0).sum()
}

fn near(a: f32, b: f32, by: f32) {
    assert!((a - b).abs() <= by, "{a} is not {b}");
}

/// The same within one part of a hundred: a bend is made of short straight lines.
fn about(a: f32, b: f32) {
    near(a, b, b * 0.01);
}

#[test]
fn roots_and_turns_are_right() {
    for v in [1e-6f32, 0.25, 1.0, 2.0, 1000.0, 3e8] {
        near(sqrt(v) / std::primitive::f32::sqrt(v), 1.0, 1e-5);
    }
    for degrees in [-450.0f32, -30.0, 0.0, 45.0, 89.0, 90.0, 200.0, 359.0, 720.5] {
        let (sin, cos) = sin_cos(degrees);
        let (s, c) = std::primitive::f32::sin_cos(degrees.to_radians());
        near(sin, s, 2e-5);
        near(cos, c, 2e-5);
    }
}

#[test]
fn steps_are_read_however_they_are_written() {
    use Step::*;
    let read = |d: &str| Outline::read(d).0;
    assert_eq!(
        read("M1 2 3,4l1-1.5.5H9v1z"),
        [
            Move((1.0, 2.0)),
            Line((3.0, 4.0)),
            Line((4.0, 2.5)),
            Line((4.5, 2.5)),
        ][..2]
            .iter()
            .copied()
            .chain([Line((4.0, 2.5))])
            .collect::<Vec<_>>(),
        "what stands before a fault is kept"
    );
    assert_eq!(
        read("m1 1h2V5h-2zl1 0"),
        [
            Move((1.0, 1.0)),
            Line((3.0, 1.0)),
            Line((3.0, 5.0)),
            Line((1.0, 5.0)),
            Close,
            Move((1.0, 1.0)),
            Line((2.0, 1.0)),
        ]
    );
    // A smooth curve goes on as the last one ended; after a line it has nothing to go on from.
    let two = read("M0 0C0 1 1 2 2 2S4 3 4 4M0 0L1 1S2 2 3 3");
    assert_eq!(two[2], Curve((3.0, 2.0), (4.0, 3.0), (4.0, 4.0)));
    assert_eq!(two[5], Curve((1.0, 1.0), (2.0, 2.0), (3.0, 3.0)));
    // The two flags of an arc need nothing between them.
    assert_eq!(
        read("M0 0a5 5 0 0110 0").len(),
        read("M0 0A5,5,0,0,1,10,0").len()
    );
    assert!(read("L1 1").is_empty() && read("").is_empty());
    assert_eq!(read("M1e1-2E-1"), [Move((10.0, -0.2))]);
}

#[test]
fn shapes_cover_what_they_should() {
    let pi = core::f32::consts::PI;
    near(area("M2 2h10v5h-10z", Fill::Round), 50.0, 0.01);
    near(area("M2.5 2.25h10v5h-10z", Fill::Round), 50.0, 0.3);
    about(area("M10 2a8 8 0 1 0 .001 0z", Fill::Round), 64.0 * pi);
    about(area("M2 10a8 8 0 0 1 16 0z", Fill::Round), 32.0 * pi);
    about(area("M10 18a8 8 0 0 0 8-8l-8 0z", Fill::Round), 16.0 * pi);
    // Three quarters, and the ellipse lying on its side.
    about(area("M10 10V2A8 8 0 1 0 18 10z", Fill::Round), 48.0 * pi);
    about(
        area("M6 10a8 4 90 0 0 8 0a8 4 90 0 0-8 0z", Fill::Round),
        32.0 * pi,
    );
    // Under y = x² / 16, turned over.
    about(area("M0 0Q8 0 16 16L16 0z", Fill::Round), 256.0 / 3.0);
    // One in another, the same way round, and out over the edge.
    let nested = "M2 2h12v12h-12zM5 5h6v6h-6z";
    near(area(nested, Fill::Round), 144.0, 0.01);
    near(area(nested, Fill::Odd), 108.0, 0.01);
    near(
        area("M-5-5h10v10h-10zM15 15h99v99h-99z", Fill::Round),
        50.0,
        0.01,
    );
    let oval = Outline::ellipse((10.0, 10.0), 8.0, 4.0);
    assert_eq!(
        oval.bounds().map(|b| b.map(|v| (v * 100.0) as i32)),
        Some([200, 600, 1800, 1400])
    );
    let boxed = Outline::rect(2.0, 2.0, 16.0, 16.0, (4.0, 4.0));
    let mut sheet = Sheet::new(20, 20);
    sheet.fill(
        &spots(boxed.straight(Matrix::default(), 1.0)),
        Fill::Round,
        &BLACK,
        1.0,
        None,
    );
    about(covered(&sheet), 256.0 - 16.0 * (4.0 - pi));
}

fn stroked(d: &str, pen: &Pen) -> f32 {
    let mut sheet = Sheet::new(40, 40);
    let lines = Outline::read(d).straight(Matrix::default(), 1.0);
    sheet.fill(&pen.along(&lines, 1.0), Fill::Round, &BLACK, 1.0, None);
    covered(&sheet)
}

#[test]
fn pens_leave_what_they_should() {
    let pi = core::f32::consts::PI;
    let pen = |cap, join| Pen {
        wide: 4.0,
        cap,
        join,
        ..Pen::default()
    };
    let line = "M10 10h20";
    near(stroked(line, &pen(Cap::Flat, Join::Sharp)), 80.0, 0.1);
    near(stroked(line, &pen(Cap::Square, Join::Sharp)), 96.0, 0.1);
    about(
        stroked(line, &pen(Cap::Round, Join::Sharp)),
        80.0 + 4.0 * pi,
    );
    // A corner to either side: whole, cut and round.
    for corner in ["M10 10h20v20", "M10 30h20v-20"] {
        near(stroked(corner, &pen(Cap::Flat, Join::Sharp)), 160.0, 0.1);
        near(stroked(corner, &pen(Cap::Flat, Join::Cut)), 158.0, 0.1);
        about(stroked(corner, &pen(Cap::Flat, Join::Round)), 156.0 + pi);
    }
    near(
        stroked("M10 10h20v20h-20z", &pen(Cap::Round, Join::Sharp)),
        320.0,
        0.1,
    );
    // Too sharp to be let out: it is cut.
    let blunt = Pen {
        sharpest: 1.0,
        ..pen(Cap::Flat, Join::Sharp)
    };
    near(stroked("M10 10h20v20", &blunt), 158.0, 0.1);
    // Broken lines, and where in them they begin.
    let broken = |dashes: &[f32], from| Pen {
        dashes: dashes.into(),
        from,
        ..pen(Cap::Flat, Join::Sharp)
    };
    near(stroked(line, &broken(&[3.0, 2.0], 0.0)), 48.0, 0.1);
    near(stroked(line, &broken(&[5.0], 0.0)), 40.0, 0.1);
    near(stroked(line, &broken(&[15.0, 5.0], -10.0)), 60.0, 0.1);
    near(stroked(line, &broken(&[15.0, 100.0], 10.0)), 20.0, 0.1);
    near(stroked(line, &broken(&[0.0, 0.0], 0.0)), 80.0, 0.1);
    // A line of no length is a dot when its ends are round.
    about(stroked("M10 10h0", &pen(Cap::Round, Join::Sharp)), 4.0 * pi);
    near(stroked("M10 10h0", &pen(Cap::Flat, Join::Sharp)), 0.0, 0.0);
}

#[test]
fn places_are_moved_in_the_order_that_is_written() {
    let at = |text: &str, spot| Matrix::read(text).expect("a matrix").at(spot);
    assert_eq!(at("translate(10 5) scale(2)", (1.0, 1.0)), (12.0, 7.0));
    assert_eq!(at("scale(2),translate(10)", (1.0, 1.0)), (22.0, 2.0));
    let turned = at("rotate(90 10 10)", (12.0, 10.0));
    near(turned.0, 10.0, 1e-4);
    near(turned.1, 12.0, 1e-4);
    assert_eq!(at("matrix(1,2,3,4,5,6)", (1.0, 1.0)), (9.0, 12.0));
    let there = Matrix::read("rotate(30) translate(3 4) scale(2 3)").expect("one");
    let back = there.undone().expect("a way back").at(there.at((5.0, 7.0)));
    near(back.0, 5.0, 1e-3);
    near(back.1, 7.0, 1e-3);
    assert!(Matrix::read("spin(3)").is_none() && Matrix::scaled(0.0, 1.0).undone().is_none());
}

#[test]
fn inks_go_over_into_each_other_and_layers_lie_over_each_other() {
    let all = [Vec::from([
        (0.0, 0.0),
        (10.0, 0.0),
        (10.0, 2.0),
        (0.0, 2.0),
    ])];
    let stops = Vec::from([
        Stop {
            at: 0.0,
            ink: [0, 0, 0, 255],
        },
        Stop {
            at: 1.0,
            ink: [200, 100, 0, 255],
        },
    ]);
    let ink = Ink::Along {
        from: (0.0, 0.0),
        till: (1.0, 0.0),
        stops: stops.clone(),
        to: Matrix::scaled(0.1, 0.1),
    };
    let mut sheet = Sheet::new(10, 2);
    sheet.fill(&all, Fill::Round, &ink, 1.0, None);
    let red = |x: usize| sheet.px[x] >> 16 & 255;
    assert_eq!((red(0), red(5), red(9)), (10, 110, 190));
    let ink = Ink::Out {
        middle: (0.0, 0.0),
        far: 5.0,
        inner: ((0.0, 0.0), 0.0),
        stops,
        to: Matrix::default(),
    };
    let mut round = Sheet::new(10, 2);
    round.fill(&all, Fill::Round, &ink, 1.0, None);
    assert!(round.px[0] >> 16 & 255 < 40 && round.px[9] >> 16 & 255 == 200);
    // Half of white over black, also where a mask lets only half of it through.
    let white = Ink::Flat([255; 4]);
    let mut under = Sheet::new(10, 2);
    under.fill(&all, Fill::Round, &BLACK, 1.0, None);
    let mut layer = Sheet::new(10, 2);
    layer.fill(&all, Fill::Round, &white, 1.0, None);
    let mut half = under.clone();
    half.lay(&layer, 0.5);
    assert_eq!(half.px[3], 0xff80_8080);
    let mask = alloc::vec![128u8; 20];
    under.fill(&all, Fill::Round, &white, 1.0, Some(&mask));
    assert_eq!(under.px[3], 0xff80_8080);
    let left = [Vec::from([(0.0, 0.0), (5.0, 0.0), (5.0, 2.0), (0.0, 2.0)])];
    let mask = under.mask(&left, Fill::Round, Some(&mask));
    assert_eq!((mask[4], mask[5]), (128, 0));
}

#[test]
fn what_makes_no_sense_comes_to_an_end() {
    let mut seed = 7u32;
    let letters = b"MmLlHhVvCcSsQqTtAaZz0123456789.-+e ,,  ";
    let start = std::time::Instant::now();
    for _ in 0..3000 {
        let text: std::string::String = (0..60)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                char::from(letters[(seed >> 16) as usize % letters.len()])
            })
            .collect();
        let outline = Outline::read(&(std::string::String::from("M5 5") + &text));
        let lines = outline.straight(Matrix::scaled(0.1, 3.0), 1.0);
        let pen = Pen {
            dashes: [1e-3, 2.0].into(),
            ..Pen::default()
        };
        let mut sheet = Sheet::new(8, 8);
        // Lines as long as numbers go are not followed to their end.
        if outline
            .bounds()
            .is_none_or(|b| b.iter().all(|v| v.abs() < 1e4))
        {
            sheet.fill(&pen.along(&lines, 1.0), Fill::Round, &BLACK, 1.0, None);
        }
        sheet.fill(&spots(lines), Fill::Odd, &BLACK, 1.0, None);
    }
    let huge = Outline::read("M0 0L1e30 1e30 5e8 0z");
    let pen = Pen {
        dashes: [0.5].into(),
        ..Pen::default()
    };
    let lines = huge.straight(Matrix::default(), 1.0);
    Sheet::new(9, 9).fill(&pen.along(&lines, 1.0), Fill::Round, &BLACK, 1.0, None);
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}
