// SPDX-License-Identifier: Apache-2.0
//! WebP: what is in the file, and which way it is packed. Of one that moves, the first
//! picture is taken.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Broken, Data, Res, lossless, lossy, pixel, room};

/// The parts of a file, by their names.
fn chunks(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut at = 0;
    core::iter::from_fn(move || {
        let name = data.get(at..at + 4)?;
        let size = Data::little(data).u32(at + 4).ok()? as usize;
        let end = (at + 8).checked_add(size)?;
        // One that is cut short is taken as far as it goes.
        let own = data.get(at + 8..end.min(data.len()))?;
        at = end + size % 2;
        Some((name, own))
    })
}

fn u24(d: Data<'_>, at: usize) -> Res<u32> {
    Ok(u32::from(d.u16(at)?) | u32::from(d.u8(at + 2)?) << 16)
}

/// How large a picture packed one way or the other says it is.
fn own_size(name: &[u8], own: &[u8]) -> Res<(u32, u32)> {
    let d = Data::little(own);
    if name == b"VP8L" {
        let bits = d.u32(1)?;
        return Ok(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1));
    }
    if d.part(3, 3)? != [0x9d, 1, 0x2a] {
        return Err(Broken);
    }
    let side = |at: usize| d.u16(at).map(|v| u32::from(v) & 0x3fff);
    Ok((side(6)?, side(8)?))
}

pub fn size(data: &[u8]) -> Res<(u32, u32)> {
    for (name, own) in chunks(&data[12..]) {
        match name {
            b"VP8X" => {
                let d = Data::little(own);
                return Ok((u24(d, 4)? + 1, u24(d, 7)? + 1));
            }
            b"VP8 " | b"VP8L" => return own_size(name, own),
            _ => {}
        }
    }
    Err(Broken)
}

pub fn decode(data: &[u8]) -> Res<Vec<u32>> {
    let (w, h) = size(data)?;
    room(w, h)?;
    let mut alpha = None;
    for (name, own) in chunks(&data[12..]) {
        match name {
            b"ALPH" => alpha = Some(own),
            b"VP8 " | b"VP8L" => {
                return (own_size(name, own)? == (w, h))
                    .then(|| picture(name, own, alpha))
                    .ok_or(Broken)?;
            }
            b"ANMF" => {
                let d = Data::little(own);
                let (left, top) = (u24(d, 0)? as usize * 2, u24(d, 3)? as usize * 2);
                return frame(own.get(16..).ok_or(Broken)?, (left, top), (w, h));
            }
            _ => {}
        }
    }
    Err(Broken)
}

/// One picture of several, which may be smaller than all of them together.
fn frame(data: &[u8], (left, top): (usize, usize), (w, h): (u32, u32)) -> Res<Vec<u32>> {
    let mut out = vec![0u32; room(w, h)?];
    let mut alpha = None;
    for (name, own) in chunks(data) {
        match name {
            b"ALPH" => alpha = Some(own),
            b"VP8 " | b"VP8L" => {
                let (fw, fh) = own_size(name, own)?;
                room(fw, fh)?;
                let px = picture(name, own, alpha)?;
                for (y, row) in px.chunks(fw as usize).enumerate() {
                    for (x, p) in row.iter().enumerate() {
                        let (x, y) = (left + x, top + y);
                        if x < w as usize && y < h as usize {
                            out[y * w as usize + x] = *p;
                        }
                    }
                }
                return Ok(out);
            }
            _ => {}
        }
    }
    Err(Broken)
}

fn picture(name: &[u8], own: &[u8], alpha: Option<&[u8]>) -> Res<Vec<u32>> {
    if name == b"VP8L" {
        let mut px = lossless::decode(own, None)?;
        for p in &mut px {
            let [a, r, g, b] = p.to_be_bytes();
            *p = pixel(r, g, b, a);
        }
        return Ok(px);
    }
    let (w, h) = own_size(name, own)?;
    let mut px = lossy::decode(own, w, h)?;
    if let Some(alpha) = alpha {
        let seen = opaque(alpha, w, h)?;
        for (p, a) in px.iter_mut().zip(seen) {
            let [_, r, g, b] = p.to_be_bytes();
            *p = pixel(r, g, b, a);
        }
    }
    Ok(px)
}

/// How opaque each pixel is, which lies by itself.
fn opaque(data: &[u8], w: u32, h: u32) -> Res<Vec<u8>> {
    let (head, own) = data.split_first().ok_or(Broken)?;
    let (all, w_) = (room(w, h)?, w as usize);
    let mut out: Vec<u8> = match head & 3 {
        0 => own.get(..all).ok_or(Broken)?.to_vec(),
        1 => {
            let px = lossless::decode(own, Some((w, h)))?;
            px.iter().map(|p| (p >> 8) as u8).collect()
        }
        _ => return Err(Broken),
    };
    // Each may be said by how far it is from those beside it.
    let how = head >> 2 & 3;
    for n in 0..if how == 0 { 0 } else { all } {
        let (x, y) = (n % w_, n / w_);
        let guess = match (x, y, how) {
            (0, 0, _) => 0,
            (_, 0, _) | (1.., _, 1) => out[n - 1],
            (0, _, _) | (_, _, 2) => out[n - w_],
            _ => {
                let of = |n: usize| i32::from(out[n]);
                (of(n - 1) + of(n - w_) - of(n - w_ - 1)).clamp(0, 255) as u8
            }
        };
        out[n] = out[n].wrapping_add(guess);
    }
    Ok(out)
}
