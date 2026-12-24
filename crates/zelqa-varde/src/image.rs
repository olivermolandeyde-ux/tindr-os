// SPDX-License-Identifier: Apache-2.0
//! Picture files (`Bilde`, contract V41.7): PNG and JPEG, decoded in the app's own
//! process. The size a file claims is looked at before anything of it is unpacked, so a
//! small file cannot ask for more memory than there is.

use alloc::vec::Vec;

use crate::canvas::Picture;

/// The most pixels of one picture. Unpacking takes many times the four bytes each ends
/// up as, and an app's memory is 128 MiB. A PNG of 16 bits a colour may have half.
pub const MAX_PIXELS: u64 = 2560 * 1440;
/// The longest side taken.
const MAX_SIDE: u32 = 8192;

/// The width and height the head of a PNG or JPEG file says it has.
pub fn size(data: &[u8]) -> Option<(u32, u32)> {
    let be32 = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let be16 = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
    if data.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some((be32(16)?, be32(20)?));
    }
    if !data.starts_with(&[0xff, 0xd8]) {
        return None;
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

/// The picture in a file, its colours multiplied by how opaque they are, as
/// [`Picture`] keeps them. `None` for what is not a picture or is too large.
pub fn decode(data: &[u8]) -> Option<Picture> {
    let (w, h) = size(data)?;
    // The depth stands after the sizes in a PNG's head.
    let deep = data.starts_with(&[0x89, b'P']) && data.get(24) == Some(&16);
    let most = if deep { MAX_PIXELS / 2 } else { MAX_PIXELS };
    let fits =
        w > 0 && h > 0 && w <= MAX_SIDE && h <= MAX_SIDE && u64::from(w) * u64::from(h) <= most;
    if !fits {
        return None;
    }
    let argb = |r: u8, g: u8, b: u8, a: u8| {
        let part = |v: u8| (u32::from(v) * u32::from(a) + 127) / 255;
        u32::from(a) << 24 | part(r) << 16 | part(g) << 8 | part(b)
    };
    let (w, h, px): (u32, u32, Vec<u32>) = if data.starts_with(&[0xff, 0xd8]) {
        let image = zelqa_jpeg::decode(data).ok()?;
        let px = image.pixels.iter().map(|p| argb(p.r, p.g, p.b, 255));
        (image.width, image.height, px.collect())
    } else {
        let image = zelqa_png::decode(data).ok()?;
        let px = image.pixels().iter().map(|p| argb(p.r, p.g, p.b, p.a));
        (image.width(), image.height(), px.collect())
    };
    (px.len() as u64 == u64::from(w) * u64::from(h)).then_some(Picture {
        w: w as i32,
        h: h as i32,
        px,
    })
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
