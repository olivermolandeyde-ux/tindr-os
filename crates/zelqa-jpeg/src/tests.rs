// SPDX-License-Identifier: Apache-2.0
//! Host tests for the baseline JPEG decoder against first-party fixtures.

extern crate alloc;

use alloc::borrow::ToOwned;
use alloc::vec;
use alloc::vec::Vec;

use super::*;

const DEMO_JPG: &[u8] = include_bytes!("../../../assets/jpeg/zelqa-demo.jpg");
const DEMO_PPM: &[u8] = include_bytes!("../../../assets/jpeg/zelqa-demo.ppm");
const GRAY_JPG: &[u8] = include_bytes!("../../../assets/jpeg/zelqa-gray.jpg");
const GRAY_PPM: &[u8] = include_bytes!("../../../assets/jpeg/zelqa-gray.ppm");
const FULL_JPG: &[u8] = include_bytes!("../../../assets/jpeg/zelqa-full.jpg");
const FULL_PPM: &[u8] = include_bytes!("../../../assets/jpeg/zelqa-full.ppm");

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }
}

/// Parses the P6 PPM references written by `assets/jpeg/build.py`.
fn parse_ppm(data: &[u8]) -> (u32, u32, Vec<Rgb>) {
    assert_eq!(&data[..3], b"P6\n");
    let mut at = 3usize;
    let mut tokens = Vec::new();
    while tokens.len() < 3 {
        let start = at;
        while data[at] != b'\n' && data[at] != b' ' {
            at += 1;
        }
        tokens.push(core::str::from_utf8(&data[start..at]).unwrap().to_owned());
        at += 1;
    }
    assert_eq!(tokens[2], "255");
    let w: u32 = tokens[0].parse().unwrap();
    let h: u32 = tokens[1].parse().unwrap();
    let body = &data[at..];
    assert_eq!(body.len(), (w * h * 3) as usize);
    let pixels = body
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| Rgb {
            r: p[0],
            g: p[1],
            b: p[2],
        })
        .collect();
    (w, h, pixels)
}

/// Compares a decode with its PPM reference and returns (max, mean) absolute
/// error per channel.
fn compare(image: &Image, ppm: &[u8]) -> (i32, f64) {
    let (w, h, pixels) = parse_ppm(ppm);
    assert_eq!(image.width, w);
    assert_eq!(image.height, h);
    assert_eq!(image.pixels.len(), pixels.len());
    let mut max = 0i32;
    let mut sum = 0u64;
    for (got, want) in image.pixels.iter().zip(pixels.iter()) {
        for (a, b) in [(got.r, want.r), (got.g, want.g), (got.b, want.b)] {
            let diff = (i32::from(a) - i32::from(b)).abs();
            max = max.max(diff);
            sum += diff as u64;
        }
    }
    (max, sum as f64 / (pixels.len() * 3) as f64)
}

#[test]
fn demo_four_two_zero_matches_reference() {
    let image = decode(DEMO_JPG).unwrap();
    assert_eq!((image.width, image.height), (64, 48));
    let (max, mean) = compare(&image, DEMO_PPM);
    std::eprintln!("demo: max {max} mean {mean:.3}");
    assert!(max <= 20, "demo max error {max}");
    assert!(mean <= 3.0, "demo mean error {mean}");
    // Flat white patch interior survives subsampling and quantisation.
    let white = image.pixel(24, 20).unwrap();
    for (got, want) in [(white.r, 245), (white.g, 245), (white.b, 245)] {
        assert!(
            (i32::from(got) - want).abs() <= 6,
            "white patch {got} != {want}"
        );
    }
    let black = image.pixel(48, 36).unwrap();
    for got in [black.r, black.g, black.b] {
        assert!(got <= 32, "black patch {got}");
    }
    let red = image.pixel(8, 44).unwrap();
    assert!(red.r > 190 && red.g < 80 && red.b < 70, "red strip {red:?}");
    let green = image.pixel(55, 3).unwrap();
    assert!(
        green.g > 120 && green.r < 80 && green.b < 100,
        "green strip {green:?}"
    );
    assert_eq!(image.pixel(64, 0), None);
    assert_eq!(image.pixel(0, 48), None);
}

#[test]
fn grayscale_with_restarts_matches_reference() {
    let image = decode(GRAY_JPG).unwrap();
    assert_eq!((image.width, image.height), (37, 23));
    let (max, mean) = compare(&image, GRAY_PPM);
    std::eprintln!("gray: max {max} mean {mean:.3}");
    assert!(max <= 6, "gray max error {max}");
    assert!(mean <= 1.5, "gray mean error {mean}");
    // Every grayscale pixel has equal channels.
    for pixel in &image.pixels {
        assert!(pixel.r == pixel.g && pixel.g == pixel.b);
    }
}

#[test]
fn four_four_four_matches_reference() {
    let image = decode(FULL_JPG).unwrap();
    assert_eq!((image.width, image.height), (32, 24));
    let (max, mean) = compare(&image, FULL_PPM);
    std::eprintln!("full: max {max} mean {mean:.3}");
    assert!(max <= 16, "full max error {max}");
    assert!(mean <= 2.5, "full mean error {mean}");
}

#[test]
fn checksum_is_deterministic_and_sensitive() {
    let a = decode(DEMO_JPG).unwrap();
    let b = decode(DEMO_JPG).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.checksum(), b.checksum());
    assert_ne!(a.checksum(), 0);
    let mut altered = a.clone();
    altered.pixels[0].r ^= 1;
    assert_ne!(a.checksum(), altered.checksum());
    let gray = decode(GRAY_JPG).unwrap();
    assert_ne!(gray.checksum(), FULL_JPG.len() as u32);
}

/// Finds the first occurrence of a marker code (`0xFF, code`) at or after `from`.
fn find_marker(data: &[u8], code: u8, from: usize) -> usize {
    let mut i = from;
    while i + 1 < data.len() {
        if data[i] == 0xff && data[i + 1] == code {
            return i;
        }
        i += 1;
    }
    panic!("marker {code:#04x} not found");
}

/// Start of the entropy-coded payload after the SOS header.
fn entropy_start(data: &[u8]) -> usize {
    let sos = find_marker(data, 0xda, 2);
    let len = usize::from(u16::from_be_bytes([data[sos + 2], data[sos + 3]]));
    sos + 2 + len
}

#[test]
fn malformed_streams_are_rejected_with_named_errors() {
    assert_eq!(decode(&[]).unwrap_err(), Error::MissingSoi);
    assert_eq!(decode(&[0xff, 0xd8]).unwrap_err(), Error::Truncated);
    let mut bad = DEMO_JPG.to_vec();
    bad[0] = 0;
    assert_eq!(decode(&bad).unwrap_err(), Error::MissingSoi);
    let mut bad = DEMO_JPG.to_vec();
    bad[2] = 0x12;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadMarker);
    // Unknown marker code.
    let mut bad = DEMO_JPG.to_vec();
    bad[3] = 0x02;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadMarker);
    // Truncated in the middle of a segment or entropy stream.
    assert_eq!(
        decode(&DEMO_JPG[..DEMO_JPG.len() / 2]).unwrap_err(),
        Error::Truncated
    );
    assert_eq!(
        decode(&DEMO_JPG[..DEMO_JPG.len() - 1]).unwrap_err(),
        Error::Truncated
    );
    // Segment length below two.
    let mut bad = DEMO_JPG.to_vec();
    bad[4] = 0;
    bad[5] = 1;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadMarker);

    // Extended, lossless and arithmetic (SOF9) frames are refused.
    let sof = find_marker(DEMO_JPG, 0xc0, 2);
    for marker in [0xc1u8, 0xc3, 0xc9, 0xca] {
        let mut bad = DEMO_JPG.to_vec();
        bad[sof + 1] = marker;
        assert_eq!(decode(&bad).unwrap_err(), Error::UnsupportedFrame);
    }
    // 12-bit precision.
    let mut bad = DEMO_JPG.to_vec();
    bad[sof + 4] = 12;
    assert_eq!(decode(&bad).unwrap_err(), Error::UnsupportedPrecision);
    // Zero width, four components, bad sampling and chroma denser than luma.
    let mut bad = DEMO_JPG.to_vec();
    bad[sof + 7] = 0;
    bad[sof + 8] = 0;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadFrame);
    let mut bad = DEMO_JPG.to_vec();
    bad[sof + 9] = 4;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadFrame);
    let mut bad = DEMO_JPG.to_vec();
    bad[sof + 11] = 0x31;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadFrame);
    let mut bad = DEMO_JPG.to_vec();
    bad[sof + 11] = 0x11;
    bad[sof + 14] = 0x22;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadFrame);
    // Duplicate component ids.
    let sof_full = find_marker(FULL_JPG, 0xc0, 2);
    let mut bad = FULL_JPG.to_vec();
    bad[sof_full + 13] = bad[sof_full + 10];
    assert_eq!(decode(&bad).unwrap_err(), Error::BadFrame);
    // Image over the limit.
    let mut bad = DEMO_JPG.to_vec();
    bad[sof + 5] = 0x10;
    bad[sof + 6] = 0x01;
    bad[sof + 7] = 0x10;
    bad[sof + 8] = 0x01;
    assert_eq!(decode(&bad).unwrap_err(), Error::TooLarge);

    // 16-bit quantisation table precision is not baseline.
    let dqt = find_marker(DEMO_JPG, 0xdb, 2);
    let mut bad = DEMO_JPG.to_vec();
    bad[dqt + 4] = 0x10;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadQuantTable);
    // Missing quant table referenced by the frame.
    let mut bad = DEMO_JPG.to_vec();
    bad[sof + 12] = 3;
    assert_eq!(decode(&bad).unwrap_err(), Error::MissingTable);

    // Bad Huffman table id and an over-subscribed table.
    let dht = find_marker(DEMO_JPG, 0xc4, 2);
    let mut bad = DEMO_JPG.to_vec();
    bad[dht + 4] = 0x04;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadHuffmanTable);
    // Over-subscribed table: insert a DHT with two codes of length 1.
    let mut over = Vec::new();
    over.extend_from_slice(&DEMO_JPG[..2]);
    over.extend_from_slice(&[0xff, 0xc4, 0x00, 20, 0x00]);
    over.extend_from_slice(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    over.extend_from_slice(&[0x00, 0x01]);
    over.extend_from_slice(&DEMO_JPG[2..]);
    assert_eq!(decode(&over).unwrap_err(), Error::BadHuffmanTable);

    // Scan errors.
    let sos = find_marker(DEMO_JPG, 0xda, 2);
    let mut bad = DEMO_JPG.to_vec();
    bad[sos + 4] = 1;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadScan);
    let mut bad = DEMO_JPG.to_vec();
    bad[sos + 5] = 9;
    assert_eq!(decode(&bad).unwrap_err(), Error::UnknownComponent);
    let mut bad = DEMO_JPG.to_vec();
    bad[sos + 8] = 0x33;
    assert_eq!(decode(&bad).unwrap_err(), Error::MissingTable);
    // Spectral selection outside baseline interleaved (Ss != 0).
    let mut bad = DEMO_JPG.to_vec();
    let tail = sos + 2 + usize::from(u16::from_be_bytes([DEMO_JPG[sos + 2], DEMO_JPG[sos + 3]]));
    bad[tail - 3] = 1;
    assert_eq!(decode(&bad).unwrap_err(), Error::UnsupportedScan);

    // A marker inside the entropy-coded data where a stuffed byte is required.
    let start = entropy_start(DEMO_JPG);
    let mut bad = DEMO_JPG.to_vec();
    bad[start] = 0xff;
    bad[start + 1] = 0xc0;
    assert_eq!(decode(&bad).unwrap_err(), Error::BadEntropy);

    // A wrong restart marker in the grayscale fixture (DRI = 2).
    let gray_start = entropy_start(GRAY_JPG);
    let mut rst = None;
    for i in gray_start..GRAY_JPG.len() - 1 {
        if GRAY_JPG[i] == 0xff && (0xd0..=0xd7).contains(&GRAY_JPG[i + 1]) {
            rst = Some(i);
            break;
        }
    }
    let rst = rst.expect("grayscale fixture must contain a restart marker");
    let mut bad = GRAY_JPG.to_vec();
    bad[rst + 1] = 0xd0 + ((GRAY_JPG[rst + 1] - 0xd0 + 1) & 7);
    assert_eq!(decode(&bad).unwrap_err(), Error::BadRestart);
    // Removing the restart marker makes the scan fail on the raw bytes.
    let mut bad = GRAY_JPG.to_vec();
    bad[rst] = 0x00;
    bad[rst + 1] = 0x00;
    assert!(decode(&bad).is_err());

    // Wrong frame markers after SOI (EOI without a scan, second SOI).
    assert_eq!(
        decode(&[0xff, 0xd8, 0xff, 0xd9]).unwrap_err(),
        Error::BadMarker
    );
    assert_eq!(
        decode(&[0xff, 0xd8, 0xff, 0xd8]).unwrap_err(),
        Error::BadMarker
    );

    // Every error variant has a message.
    for err in [
        Error::Truncated,
        Error::BadMarker,
        Error::MissingSoi,
        Error::UnsupportedFrame,
        Error::UnsupportedPrecision,
        Error::BadFrame,
        Error::TooLarge,
        Error::BadQuantTable,
        Error::BadHuffmanTable,
        Error::BadScan,
        Error::UnsupportedScan,
        Error::UnknownComponent,
        Error::MissingTable,
        Error::BadEntropy,
        Error::BadRestart,
    ] {
        assert!(!alloc::format!("{err}").is_empty());
    }
}

#[test]
fn trailing_markers_and_application_segments_are_accepted() {
    // Insert an APP0 and a COM segment after SOI and before EOI; the decoder
    // must skip them both.
    let mut file = Vec::new();
    file.extend_from_slice(&DEMO_JPG[..2]);
    file.extend_from_slice(&[0xff, 0xe0, 0x00, 0x06, b'J', b'F', b'I', b'F']);
    file.extend_from_slice(&[0xff, 0xfe, 0x00, 0x04, b'h', b'i']);
    file.extend_from_slice(&DEMO_JPG[2..]);
    let a = decode(DEMO_JPG).unwrap();
    let b = decode(&file).unwrap();
    assert_eq!(a, b);
    // Extra 0xFF fill bytes before a marker are legal.
    let mut filled = Vec::new();
    filled.extend_from_slice(&DEMO_JPG[..2]);
    filled.extend_from_slice(&[0xff, 0xff, 0xff]);
    filled.extend_from_slice(&DEMO_JPG[2..]);
    assert_eq!(decode(&filled).unwrap(), a);
}

#[test]
fn decoder_fuzz_never_panics() {
    let mut rng = Rng(0xfeed_face_dead_beef);
    let fixtures: [&[u8]; 3] = [DEMO_JPG, GRAY_JPG, FULL_JPG];
    for round in 0..3000 {
        let base = fixtures[round % fixtures.len()];
        let mut file = base.to_vec();
        let edits = 1 + (rng.next() % 4) as usize;
        for _ in 0..edits {
            let at = (rng.next() as usize) % file.len();
            file[at] = (rng.next() & 0xff) as u8;
        }
        if let Ok(image) = decode(&file) {
            assert_eq!(image.pixels.len(), (image.width * image.height) as usize);
        }
    }
    for round in 0..1500 {
        let len = (rng.next() % 200) as usize;
        let mut file = vec![0u8; len];
        for byte in &mut file {
            *byte = (rng.next() & 0xff) as u8;
        }
        if file.len() >= 2 && round % 2 == 0 {
            file[0] = 0xff;
            file[1] = 0xd8;
        }
        if let Ok(image) = decode(&file) {
            assert!(image.width <= MAX_DIMENSION && image.height <= MAX_DIMENSION);
            assert_eq!(image.pixels.len(), (image.width * image.height) as usize);
        }
    }
}

/// The same pictures saved both ways by libjpeg, which keeps the same coefficients.
const BOTH: [(&[u8], &[u8]); 5] = [
    (
        include_bytes!("../../../assets/jpeg/base-420.jpg"),
        include_bytes!("../../../assets/jpeg/prog-420.jpg"),
    ),
    (
        include_bytes!("../../../assets/jpeg/base-422.jpg"),
        include_bytes!("../../../assets/jpeg/prog-422.jpg"),
    ),
    (
        include_bytes!("../../../assets/jpeg/base-444.jpg"),
        include_bytes!("../../../assets/jpeg/prog-444.jpg"),
    ),
    (
        include_bytes!("../../../assets/jpeg/base-gray.jpg"),
        include_bytes!("../../../assets/jpeg/prog-gray.jpg"),
    ),
    (
        include_bytes!("../../../assets/jpeg/base-420.jpg"),
        include_bytes!("../../../assets/jpeg/prog-restart.jpg"),
    ),
];

#[test]
fn a_progressive_picture_is_the_same_as_the_baseline_one() {
    for (n, (base, progressive)) in BOTH.iter().enumerate() {
        let base = decode(base).unwrap();
        let progressive = decode(progressive).unwrap_or_else(|e| panic!("{n}: {e}"));
        assert_eq!((base.width, base.height), (101, 67), "{n}");
        let off = base.pixels.iter().zip(&progressive.pixels);
        let off = off.filter(|(a, b)| a != b).count();
        assert_eq!(off, 0, "{n}");
    }
}

#[test]
fn torn_and_twisted_progressive_streams_never_panic() {
    let mut state = 0x9e37_79b9u32;
    let mut random = move |most: usize| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize % most
    };
    for (_, progressive) in BOTH {
        for cut in (0..progressive.len()).step_by(7) {
            assert!(decode(&progressive[..cut]).is_err());
        }
        for _ in 0..3000 {
            let mut bad = progressive.to_vec();
            for _ in 0..1 + random(6) {
                let at = 2 + random(bad.len() - 2);
                bad[at] = random(256) as u8;
            }
            let _ = decode(&bad);
        }
    }
}

#[test]
fn a_progressive_picture_may_not_have_scans_without_end() {
    let progressive = BOTH[0].1;
    let first = find_marker(progressive, 0xda, 2);
    let next = find_marker(progressive, 0xc4, first + 2);
    let mut many = progressive[..first].to_vec();
    for _ in 0..=MAX_SCANS {
        many.extend_from_slice(&progressive[first..next]);
    }
    many.extend_from_slice(&[0xff, 0xd9]);
    assert_eq!(decode(&many).unwrap_err(), Error::UnsupportedScan);
}

#[test]
fn a_picture_made_smaller_is_the_mean_of_its_pixels() {
    let (base, progressive) = BOTH[0];
    let full = decode(base).unwrap();
    for (by, most) in [(2u32, 2000u64), (4, 500)] {
        let small = decode_within(base, most).unwrap();
        assert_eq!(small, decode_within(progressive, most).unwrap());
        assert_eq!(
            (small.width, small.height),
            (101u32.div_ceil(by), 67u32.div_ceil(by))
        );
        let mut off = 0u64;
        for y in 0..67 / by {
            for x in 0..101 / by {
                let mut sum = 0u32;
                for j in 0..by {
                    for i in 0..by {
                        sum += u32::from(full.pixel(x * by + i, y * by + j).unwrap().g);
                    }
                }
                let mean = sum / (by * by);
                off += u64::from(mean.abs_diff(u32::from(small.pixel(x, y).unwrap().g)));
            }
        }
        let mean_off = off / u64::from((101 / by) * (67 / by));
        assert!(mean_off <= 4, "{by}: {mean_off}");
    }
    assert_eq!(decode_within(base, 101 * 67).unwrap(), full);
    assert_eq!(decode_within(base, 10).unwrap_err(), Error::TooLarge);
}

#[test]
fn a_large_photograph_comes_out_at_half_its_size() {
    const LARGE: &[u8] = include_bytes!("../../../assets/jpeg/large.jpg");
    let image = decode_within(LARGE, 2560 * 1440).unwrap();
    assert_eq!((image.width, image.height), (1500, 700));
    let near = |x: u32, rgb: [u8; 3]| {
        let p = image.pixel(x, 350).unwrap();
        let off = |a: u8, b: u8| a.abs_diff(b);
        assert!(
            off(p.r, rgb[0]) < 8 && off(p.g, rgb[1]) < 8 && off(p.b, rgb[2]) < 8,
            "{p:?}"
        );
    };
    near(300, [200, 60, 30]);
    near(1200, [20, 120, 220]);
}

#[test]
fn what_is_too_large_even_to_make_smaller_is_refused() {
    assert_eq!(shrink_for(4032, 3024, 2560 * 1440), Some(2));
    assert_eq!(shrink_for(4096, 4096, 2560 * 1440), Some(4));
    assert_eq!(shrink_for(8192, 2048, 2560 * 1440), Some(4));
    assert_eq!(shrink_for(8193, 10, 2560 * 1440), None);
    assert_eq!(shrink_for(5000, 4000, 2560 * 1440), None);
}
