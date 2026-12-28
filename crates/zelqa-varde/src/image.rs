// SPDX-License-Identifier: Apache-2.0
//! Picture files (`Bilde`, contract V41.7): PNG, JPEG, GIF, BMP, TIFF and WebP, decoded in the app's own
//! process. The size a file claims is looked at before anything of it is unpacked, so a
//! small file cannot ask for more memory than there is.

use alloc::vec::Vec;

use crate::canvas::Picture;

/// The most pixels of one picture. Unpacking takes many times the four bytes each ends
/// up as, and an app's memory is 128 MiB. A larger one is made smaller as it is unpacked.
pub const MAX_PIXELS: u64 = 2560 * 1440;
/// The side of a small picture.
pub const THUMB: i32 = 280;
/// The longest side taken.
const MAX_SIDE: u32 = 16_384;

/// The width and height the head of a file says its picture has.
pub fn size(data: &[u8]) -> Option<(u32, u32)> {
    if is_ico(data) {
        return size(&zelqa_png::ico::png_of(data)?);
    }
    let be32 = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let be16 = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some((be32(16)?, be32(20)?));
    }
    if !data.starts_with(&[0xff, 0xd8]) {
        return zelqa_pictures::size(data);
    }
    // The segments of a JPEG, up to the one that starts the frame (ITU T.81, B.2).
    let mut at = 2;
    loop {
        if *data.get(at)? != 0xff {
            return None;
        }
        let marker = *data.get(at + 1)?;
        match marker {
            0xff => at += 1,
            0x01 | 0xd0..=0xd8 => at += 2,
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                return Some((be16(at + 7)?.into(), be16(at + 5)?.into()));
            }
            0xd9 | 0xda => return None,
            _ => at += 2 + usize::from(be16(at + 2)?),
        }
    }
}

/// Whether a file is one of the icon files sites have, `favicon.ico` and its like.
fn is_ico(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1, 0])
}

/// The size the picture in a file is held in, when it is to have no more than `most`
/// pixels: a large one is made smaller.
pub fn held(data: &[u8], most: u64) -> Option<(u32, u32)> {
    let (w, h) = size(data)?;
    let by = match data {
        [0xff, 0xd8, ..] => zelqa_jpeg::shrink_for(w, h, most)?,
        [0x89, b'P', ..] => zelqa_png::shrink_for(w, h, most)?,
        _ => zelqa_pictures::shrink_for(w, h, most)?,
    };
    // The rows of an interlaced PNG do not come in order.
    let mixed = data.starts_with(&[0x89, b'P']) && data.get(28) == Some(&1);
    (by == 1 || !mixed).then_some((w.div_ceil(by), h.div_ceil(by)))
}

/// The size of the picture in a file, when there is room to unpack it.
fn fits(data: &[u8], most: u64) -> Option<(u32, u32)> {
    let (w, h) = held(data, most)?;
    let fits =
        w > 0 && h > 0 && w <= MAX_SIDE && h <= MAX_SIDE && u64::from(w) * u64::from(h) <= most;
    fits.then_some((w, h))
}

/// The picture in a file, its colours multiplied by how opaque they are, as
/// [`Picture`] keeps them. `None` for what is not a picture or is too large.
pub fn decode(data: &[u8]) -> Option<Picture> {
    decode_within(data, MAX_PIXELS)
}

/// As [`decode`], made smaller when it would have more pixels than `most`.
pub fn decode_within(data: &[u8], most: u64) -> Option<Picture> {
    if is_ico(data) {
        return decode_within(&zelqa_png::ico::png_of(data)?, most);
    }
    fits(data, most)?;
    let argb = |r: u8, g: u8, b: u8, a: u8| {
        let part = |v: u8| (u32::from(v) * u32::from(a) + 127) / 255;
        u32::from(a) << 24 | part(r) << 16 | part(g) << 8 | part(b)
    };
    let (w, h, px): (u32, u32, Vec<u32>) = if data.starts_with(&[0xff, 0xd8]) {
        let image = zelqa_jpeg::decode_within(data, most).ok()?;
        let px = image.pixels.iter().map(|p| argb(p.r, p.g, p.b, 255));
        (image.width, image.height, px.collect())
    } else if zelqa_pictures::size(data).is_some() {
        let image = zelqa_pictures::decode_within(data, most).ok()?;
        (image.w, image.h, image.px)
    } else {
        let image = zelqa_png::decode_within(data, most).ok()?;
        let px = image.pixels().iter().map(|p| argb(p.r, p.g, p.b, p.a));
        (image.width(), image.height(), px.collect())
    };
    (px.len() as u64 == u64::from(w) * u64::from(h)).then(|| {
        let picture = Picture {
            w: w as i32,
            h: h as i32,
            px,
        };
        turned(picture, orientation(data).unwrap_or(1))
    })
}

/// How a camera says its JPEG is to be turned: 1 to 8, as Exif counts them
/// (CIPA DC-008, tag 0x0112).
fn orientation(data: &[u8]) -> Option<u8> {
    if !data.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    loop {
        if *data.get(at)? != 0xff {
            return None;
        }
        let marker = *data.get(at + 1)?;
        if marker == 0xff {
            at += 1;
            continue;
        }
        if marker == 0xda || marker == 0xd9 {
            return None;
        }
        let long = usize::from(u16::from_be_bytes(
            data.get(at + 2..at + 4)?.try_into().ok()?,
        ));
        let body = data.get(at + 4..at + 2 + long)?;
        if marker == 0xe1
            && let Some(tiff) = body.strip_prefix(b"Exif\0\0")
        {
            return turn_named(tiff);
        }
        at += 2 + long;
    }
}

/// The turn the first folder of the TIFF structure in an Exif segment names.
fn turn_named(tiff: &[u8]) -> Option<u8> {
    let little = tiff.starts_with(b"II");
    if !little && !tiff.starts_with(b"MM") {
        return None;
    }
    let short = |at: usize| {
        let two: [u8; 2] = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(match little {
            true => u16::from_le_bytes(two),
            false => u16::from_be_bytes(two),
        })
    };
    let long = |at: usize| {
        let four: [u8; 4] = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(match little {
            true => u32::from_le_bytes(four),
            false => u32::from_be_bytes(four),
        })
    };
    let folder = usize::try_from(long(4)?).ok()?;
    let entries = usize::from(short(folder)?);
    let entry = (0..entries)
        .map(|n| folder.saturating_add(2 + 12 * n))
        .find(|&at| short(at) == Some(0x0112))?;
    let said = u8::try_from(short(entry + 8)?).ok()?;
    (1..=8).contains(&said).then_some(said)
}

/// The picture mirrored and turned as `how` says.
fn turned(picture: Picture, how: u8) -> Picture {
    if !(2..=8).contains(&how) {
        return picture;
    }
    let (w, h) = (picture.w as usize, picture.h as usize);
    let (wide, high) = if how >= 5 { (h, w) } else { (w, h) };
    let mut px = Vec::with_capacity(picture.px.len());
    for y in 0..high {
        for x in 0..wide {
            let (from_x, from_y) = match how {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            px.push(picture.px[from_y * w + from_x]);
        }
    }
    Picture {
        w: wide as i32,
        h: high as i32,
        px,
    }
}

/// Draws `picture` in `w` by `h` pixels, calling `put` with each of them. Whole and at
/// its own shape in the middle, never larger than `most` times its own size, or, with
/// `fill`, filling the place and cut where it sticks out. A pixel that stands for several
/// of the file's takes their mean.
pub fn scaled(
    picture: &Picture,
    (w, h): (i32, i32),
    fill: bool,
    most: i32,
    mut put: impl FnMut(i32, i32, u32),
) {
    let (pw, ph) = (i64::from(picture.w), i64::from(picture.h));
    let (w, h) = (i64::from(w), i64::from(h));
    if pw <= 0 || ph <= 0 || w <= 0 || h <= 0 {
        return;
    }
    // The size it is drawn at.
    let wide = if fill {
        w * ph > h * pw
    } else {
        w * ph < h * pw
    };
    let (mut dw, mut dh) = if wide {
        (w, (ph * w / pw).max(1))
    } else {
        ((pw * h / ph).max(1), h)
    };
    // A small picture is not blown up into squares.
    let most = i64::from(most.max(1));
    if !fill && (dw > pw * most || dh > ph * most) {
        (dw, dh) = (pw * most, ph * most);
    }
    let (left, top) = ((w - dw) / 2, (h - dh) / 2);
    for y in top.max(0)..(top + dh).min(h) {
        let from_y = (y - top) * ph / dh;
        let to_y = (((y - top + 1) * ph + dh - 1) / dh).clamp(from_y + 1, ph);
        for x in left.max(0)..(left + dw).min(w) {
            let from_x = (x - left) * pw / dw;
            let to_x = (((x - left + 1) * pw + dw - 1) / dw).clamp(from_x + 1, pw);
            let mut sum = [0u64; 4];
            for row in from_y..to_y {
                for column in from_x..to_x {
                    let p = picture.px[(row * pw + column) as usize];
                    for (i, s) in sum.iter_mut().enumerate() {
                        *s += u64::from(p >> (8 * i) & 255);
                    }
                }
            }
            let many = ((to_y - from_y) * (to_x - from_x)) as u64;
            let px = sum.iter().enumerate().fold(0u32, |out, (i, s)| {
                out | (((s + many / 2) / many) as u32) << (8 * i)
            });
            put(x as i32, y as i32, px);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Where `scaled` draws, and with what.
    fn drawn(picture: &Picture, room: (i32, i32), fill: bool) -> Vec<(i32, i32, u32)> {
        let mut out = Vec::new();
        scaled(picture, room, fill, 1, |x, y, px| out.push((x, y, px)));
        out
    }

    fn corners(out: &[(i32, i32, u32)]) -> (i32, i32, i32, i32) {
        let xs = || out.iter().map(|p| p.0);
        let ys = || out.iter().map(|p| p.1);
        (
            xs().min().unwrap(),
            ys().min().unwrap(),
            xs().max().unwrap(),
            ys().max().unwrap(),
        )
    }

    #[test]
    fn a_large_picture_keeps_its_shape_and_mixes_what_it_leaves_out() {
        // Black and white, one pixel each: half of each in every pixel drawn.
        let wide = Picture {
            w: 8,
            h: 4,
            px: (0..32)
                .map(|i| if i % 2 == 0 { 0xff00_0000 } else { 0xffff_ffff })
                .collect(),
        };
        let out = drawn(&wide, (4, 4), false);
        assert_eq!(corners(&out), (0, 1, 3, 2));
        assert!(out.iter().all(|p| p.2 == 0xff80_8080), "{out:x?}");
        // A tall one stands in the middle; filled, it covers the whole place.
        let tall = Picture {
            w: 4,
            h: 8,
            px: vec![0xffff_0000; 32],
        };
        assert_eq!(corners(&drawn(&tall, (4, 4), false)), (1, 0, 2, 3));
        assert_eq!(corners(&drawn(&tall, (4, 4), true)), (0, 0, 3, 3));
    }

    #[test]
    fn only_what_there_is_room_to_unpack_is_taken() {
        let head = |w: u32, h: u32, depth: u8| {
            let mut png = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10, 0, 0, 0, 13];
            png.extend_from_slice(b"IHDR");
            png.extend_from_slice(&w.to_be_bytes());
            png.extend_from_slice(&h.to_be_bytes());
            png.extend_from_slice(&[depth, 6, 0, 0, 0]);
            png
        };
        assert_eq!(size(&head(640, 480, 8)), Some((640, 480)));
        // Only the head is here, so nothing decodes; what is told apart is whether the
        // size is let through to the decoder at all.
        let let_through = |w, h, depth| fits(&head(w, h, depth), MAX_PIXELS).is_some();
        assert!(let_through(2560, 1440, 8));
        // A larger one is made smaller while it is unpacked, but not one whose rows do
        // not come in order, nor one of more pixels than there is time for.
        assert_eq!(
            super::held(&head(2940, 1666, 8), MAX_PIXELS),
            Some((1470, 833))
        );
        let mut mixed = head(2940, 1666, 8);
        mixed[28] = 1;
        assert!(fits(&mixed, MAX_PIXELS).is_none());
        assert!(!let_through(16_385, 1, 8));
        assert!(!let_through(8192, 4096, 8));
        assert!(!let_through(0, 1, 8));
        // A photograph of a telephone is a JPEG, and is let through at half its size.
        let photo = |w: u16, h: u16| {
            let mut jpeg = vec![0xff, 0xd8, 0xff, 0xc0, 0, 17, 8];
            jpeg.extend_from_slice(&h.to_be_bytes());
            jpeg.extend_from_slice(&w.to_be_bytes());
            jpeg.push(3);
            jpeg
        };
        assert_eq!(
            super::held(&photo(4032, 3024), MAX_PIXELS),
            Some((2016, 1512))
        );
        assert!(fits(&photo(4032, 3024), MAX_PIXELS).is_some());
        assert!(fits(&photo(8000, 6000), MAX_PIXELS).is_none());
        assert!(let_through(1920, 960, 16));
    }

    #[test]
    fn a_photograph_is_turned_as_its_camera_says() {
        const PHOTO: &[u8] = include_bytes!("../../../assets/jpeg/base-444.jpg");
        let plain = super::decode(PHOTO).unwrap();
        let (w, h) = (plain.w, plain.h);
        let at = |p: &super::Picture, x: i32, y: i32| p.px[(y * p.w + x) as usize];
        // The segment, written in either byte order.
        let with = |how: u8, little: bool| {
            let two = |v: u16| {
                if little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            };
            let four = |v: u32| {
                if little {
                    v.to_le_bytes()
                } else {
                    v.to_be_bytes()
                }
            };
            let mut tiff = Vec::from(if little { *b"II" } else { *b"MM" });
            tiff.extend(two(42));
            tiff.extend(four(8));
            tiff.extend(two(1));
            tiff.extend(two(0x0112));
            tiff.extend(two(3));
            tiff.extend(four(1));
            tiff.extend(two(u16::from(how)));
            tiff.extend([0; 6]);
            let mut file = Vec::from(&PHOTO[..2]);
            file.extend([0xff, 0xe1]);
            file.extend((tiff.len() as u16 + 8).to_be_bytes());
            file.extend(b"Exif\0\0");
            file.extend(tiff);
            file.extend(&PHOTO[2..]);
            file
        };
        // Where the corner at the top left of the stored picture ends up, and the one
        // to the right of it.
        let ends = [
            (1, (0, 0), (w - 1, 0)),
            (2, (w - 1, 0), (0, 0)),
            (3, (w - 1, h - 1), (0, h - 1)),
            (4, (0, h - 1), (w - 1, h - 1)),
            (5, (0, 0), (0, w - 1)),
            (6, (h - 1, 0), (h - 1, w - 1)),
            (7, (h - 1, w - 1), (h - 1, 0)),
            (8, (0, w - 1), (0, 0)),
        ];
        for (how, first, second) in ends {
            for little in [true, false] {
                let turned = super::decode(&with(how, little)).unwrap();
                let size = if how >= 5 { (h, w) } else { (w, h) };
                assert_eq!((turned.w, turned.h), size, "{how}");
                assert_eq!(at(&turned, first.0, first.1), at(&plain, 0, 0), "{how}");
                assert_eq!(
                    at(&turned, second.0, second.1),
                    at(&plain, w - 1, 0),
                    "{how}"
                );
            }
        }
        // Torn segments are passed over.
        let whole = with(6, true);
        for cut in 2..60 {
            let _ = super::decode(&whole[..cut]);
        }
        let mut bad = whole.clone();
        bad[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(super::decode(&bad).unwrap().w, w);
    }
}

#[cfg(test)]
mod icon_tests {
    /// An icon file of one bitmap, 2 by 2, of 32 bits: all of one colour.
    #[test]
    fn a_favicon_file_is_a_picture_like_any_other() {
        let mut bitmap = alloc::vec::Vec::new();
        for n in [40u32, 2, 4] {
            bitmap.extend_from_slice(&n.to_le_bytes());
        }
        bitmap.extend_from_slice(&[1, 0, 32, 0]);
        bitmap.extend_from_slice(&[0; 24]);
        bitmap.extend([9u8, 8, 7, 255].repeat(4));
        bitmap.extend_from_slice(&[0; 8]);
        let mut file = alloc::vec![0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0];
        file.extend_from_slice(&(bitmap.len() as u32).to_le_bytes());
        file.extend_from_slice(&22u32.to_le_bytes());
        file.extend(bitmap);
        assert_eq!(super::size(&file), Some((2, 2)));
        let picture = super::decode(&file).expect("a picture");
        assert_eq!((picture.w, picture.h, picture.px[0]), (2, 2, 0xff07_0809));
    }

    #[test]
    fn all_kinds_of_picture_files_are_taken_and_made_smaller() {
        use crate::image::{decode, decode_within, held, size};
        macro_rules! file {
            ($name:literal) => {
                include_bytes!(concat!("../../zelqa-pictures/testdata/", $name)) as &[u8]
            };
        }
        for (file, w, h) in [
            (file!("farger.gif"), 45, 31),
            (file!("a24.bmp"), 45, 31),
            (file!("lzw.tif"), 45, 31),
            (file!("tapsfri.webp"), 45, 31),
            (file!("tap.webp"), 200, 150),
        ] {
            assert_eq!(size(file), Some((w, h)));
            let picture = decode(file).expect("a picture");
            assert_eq!((picture.w, picture.h), (w as i32, h as i32));
            let small = decode_within(file, 400).expect("a smaller one");
            assert_eq!(held(file, 400), Some((small.w as u32, small.h as u32)));
            assert!(small.w * small.h <= 400);
        }
        assert!(decode(&file!("tap.webp")[..40]).is_none());
    }
}
