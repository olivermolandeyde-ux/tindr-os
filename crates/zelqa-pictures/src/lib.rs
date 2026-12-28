// SPDX-License-Identifier: Apache-2.0
//! Picture files beside PNG and JPEG: GIF, BMP, TIFF and WebP. What a file says is never
//! trusted: its size is looked at before room is made, and all reading has an end.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

mod bmp;
mod gif;
mod lossless;
mod lossy;
mod numbers;
#[cfg(test)]
mod tests;
mod tiff;
mod webp;

use alloc::vec::Vec;

/// The file is not a picture that can be read, or it is too large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Broken;

type Res<T> = Result<T, Broken>;

/// The most pixels a file may hold, before it is made smaller.
const MOST: u64 = 24_000_000;

/// A picture: `0xAARRGGBB`, the colours multiplied by how opaque they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

/// Which kind of file it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Gif,
    Bmp,
    Tiff,
    Webp,
}

fn kind(data: &[u8]) -> Option<Kind> {
    match data {
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Kind::Gif),
        [b'B', b'M', ..] => Some(Kind::Bmp),
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => Some(Kind::Tiff),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(Kind::Webp),
        _ => None,
    }
}

/// The width and height a file says its picture has; `None` for other files.
pub fn size(data: &[u8]) -> Option<(u32, u32)> {
    let size = match kind(data)? {
        Kind::Gif => gif::size(data),
        Kind::Bmp => bmp::size(data),
        Kind::Tiff => tiff::size(data),
        Kind::Webp => webp::size(data),
    };
    size.ok().filter(|s| s.0 > 0 && s.1 > 0)
}

/// How many times smaller each way a picture is to be, to have no more pixels than `most`.
pub fn shrink_for(w: u32, h: u32, most: u64) -> Option<u32> {
    let all = u64::from(w) * u64::from(h);
    if all == 0 || all > MOST {
        return None;
    }
    (1..=64).find(|&by| u64::from(w.div_ceil(by)) * u64::from(h.div_ceil(by)) <= most)
}

/// The picture in a file, made smaller when it would have more pixels than `most`.
pub fn decode_within(data: &[u8], most: u64) -> Result<Image, Broken> {
    let (w, h) = size(data).ok_or(Broken)?;
    let by = shrink_for(w, h, most).ok_or(Broken)?;
    let px = match kind(data).ok_or(Broken)? {
        Kind::Gif => gif::decode(data)?,
        Kind::Bmp => bmp::decode(data)?,
        Kind::Tiff => tiff::decode(data)?,
        Kind::Webp => webp::decode(data)?,
    };
    if px.len() as u64 != u64::from(w) * u64::from(h) {
        return Err(Broken);
    }
    Ok(shrunk(Image { w, h, px }, by))
}

/// One pixel of a picture from its parts.
fn pixel(r: u8, g: u8, b: u8, a: u8) -> u32 {
    let part = |v: u8| (u32::from(v) * u32::from(a) + 127) / 255;
    u32::from(a) << 24 | part(r) << 16 | part(g) << 8 | part(b)
}

/// Each pixel of the new is the middle of `by` by `by` of the old.
fn shrunk(image: Image, by: u32) -> Image {
    if by <= 1 {
        return image;
    }
    let (w, h) = (image.w.div_ceil(by), image.h.div_ceil(by));
    let mut px = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut count) = ([0u32; 4], 0);
            for j in y * by..((y + 1) * by).min(image.h) {
                for i in x * by..((x + 1) * by).min(image.w) {
                    let p = image.px[j as usize * image.w as usize + i as usize].to_be_bytes();
                    for (sum, p) in sum.iter_mut().zip(p) {
                        *sum += u32::from(p);
                    }
                    count += 1;
                }
            }
            let part = sum.map(|s| ((s + count / 2) / count.max(1)) as u8);
            px.push(u32::from_be_bytes(part));
        }
    }
    Image { w, h, px }
}

/// Numbers in a file, past the end of which there is nothing.
#[derive(Debug, Clone, Copy)]
struct Data<'a> {
    all: &'a [u8],
    /// The largest byte comes first.
    big: bool,
}

impl<'a> Data<'a> {
    fn little(all: &'a [u8]) -> Self {
        Data { all, big: false }
    }

    fn part(self, at: usize, size: usize) -> Res<&'a [u8]> {
        let end = at.checked_add(size).ok_or(Broken)?;
        self.all.get(at..end).ok_or(Broken)
    }

    fn u8(self, at: usize) -> Res<u8> {
        self.all.get(at).copied().ok_or(Broken)
    }

    fn u16(self, at: usize) -> Res<u16> {
        let b = self.part(at, 2)?.try_into().map_err(|_| Broken)?;
        Ok(match self.big {
            true => u16::from_be_bytes(b),
            false => u16::from_le_bytes(b),
        })
    }

    fn u32(self, at: usize) -> Res<u32> {
        let b = self.part(at, 4)?.try_into().map_err(|_| Broken)?;
        Ok(match self.big {
            true => u32::from_be_bytes(b),
            false => u32::from_le_bytes(b),
        })
    }
}

/// How many pixels a picture so large has, when that is not too many.
fn room(w: u32, h: u32) -> Res<usize> {
    let all = u64::from(w) * u64::from(h);
    if all == 0 || all > MOST {
        return Err(Broken);
    }
    Ok(all as usize)
}
