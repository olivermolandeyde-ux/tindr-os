// SPDX-License-Identifier: Apache-2.0
//! The files and what is in them (`fasit.txt`: a sum over all pixels) are made by
//! `testdata/build.py` with Pillow, which knows these kinds of files from elsewhere.

use std::path::Path;
use std::vec::Vec;

use crate::*;

fn files() -> Vec<(String, Vec<u8>, u32, u32, u64)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    let said = std::fs::read_to_string(folder.join("fasit.txt")).expect("the answers");
    let one = |line: &str| {
        let parts: Vec<&str> = line.split(' ').collect();
        let file = std::fs::read(folder.join(parts[0])).expect("a file");
        let number = |n: usize| parts[n].parse().expect("a number");
        let sum = u64::from_str_radix(parts[3], 16).expect("a sum");
        (parts[0].to_string(), file, number(1), number(2), sum)
    };
    said.lines().map(one).collect()
}

fn sum(px: &[u32]) -> u64 {
    px.iter()
        .flat_map(|p| p.to_be_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |sum, b| {
            (sum ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
}

#[test]
fn every_kind_of_file_comes_to_the_same_pixels_as_elsewhere() {
    let mut wrong = Vec::new();
    let files = files();
    assert!(files.len() > 20);
    for (name, file, w, h, want) in files {
        assert_eq!(size(&file), Some((w, h)), "{name}");
        match decode_within(&file, 1 << 20) {
            Ok(image) if sum(&image.px) == want => {}
            Ok(_) => wrong.push(format!("{name}: other pixels")),
            Err(Broken) => wrong.push(format!("{name}: not read")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_large_one_is_made_smaller_and_one_too_large_is_not_taken() {
    let (_, file, w, h, _) = files().swap_remove(0);
    let small = decode_within(&file, 400).expect("a picture");
    assert!(small.w * small.h <= 400 && small.w == w.div_ceil(2) && small.h == h.div_ceil(2));
    // One that says it is as large as a town.
    let mut file = file;
    file[6..10].copy_from_slice(&[0xff; 4]);
    assert_eq!(decode_within(&file, 1 << 20), Err(Broken));
    assert_eq!(size(b"GIF89a"), None);
    assert_eq!(size(b"\x89PNG"), None);
}

#[test]
fn a_broken_file_comes_to_an_end() {
    let mut state = 9u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize
    };
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    let more = ["tap-lite", "tap-gjennom"]
        .map(|name| std::fs::read(folder.join(format!("{name}.webp"))).expect("a file"));
    let all = files().into_iter().map(|f| f.1).chain(more);
    for file in all {
        for _ in 0..12 {
            let _ = decode_within(&file[..next() % file.len()], 1 << 20);
        }
        for round in 0..150 {
            let mut file = file.clone();
            for _ in 0..1 + round % 6 {
                // Most often near the beginning, where more is said.
                let at = next()
                    % if round % 2 == 0 {
                        file.len()
                    } else {
                        file.len().min(120)
                    };
                file[at] = next() as u8;
            }
            if let Ok(image) = decode_within(&file, 1 << 20) {
                assert_eq!(image.px.len() as u32, image.w * image.h);
            }
        }
    }
}

#[test]
fn a_picture_that_leaves_out_what_is_hardly_seen_is_as_elsewhere() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    for name in ["tap", "tap-lite", "tap-fin", "tap-gjennom"] {
        let file = std::fs::read(folder.join(format!("{name}.webp"))).expect("a file");
        let want = std::fs::read(folder.join(format!("{name}.px"))).expect("the answer");
        let image = decode_within(&file, 1 << 20).expect(name);
        assert_eq!(want.len(), 4 * image.px.len(), "{name}");
        let (mut most, mut other) = (0, 0);
        for (px, want) in image.px.iter().zip(want.chunks(4)) {
            let want = pixel(want[0], want[1], want[2], want[3]).to_be_bytes();
            for (a, b) in px.to_be_bytes().into_iter().zip(want) {
                most = most.max(a.abs_diff(b));
                other += u32::from(a != b);
            }
        }
        // Where the colours are spread the last bit may be rounded another way.
        assert!(most <= 2, "{name}: {most} away, {other} parts");
    }
}
