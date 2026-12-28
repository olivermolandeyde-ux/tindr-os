// SPDX-License-Identifier: Apache-2.0
//! BMP: with a list of colours or without, and with its rows packed or not.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Broken, Data, Res, pixel, room};

struct Head {
    w: u32,
    h: u32,
    /// The rows come from the top.
    down: bool,
    bits: u16,
    packed: u32,
    /// How large the head is, after the first 14 bytes.
    size: usize,
}

fn head(d: Data<'_>) -> Res<Head> {
    let size = d.u32(14)? as usize;
    if size == 12 {
        return Ok(Head {
            w: d.u16(18)?.into(),
            h: d.u16(20)?.into(),
            down: false,
            bits: d.u16(24)?,
            packed: 0,
            size,
        });
    }
    if size < 40 {
        return Err(Broken);
    }
    let (w, h) = (d.u32(18)? as i32, d.u32(22)? as i32);
    Ok(Head {
        w: u32::try_from(w).map_err(|_| Broken)?,
        h: h.unsigned_abs(),
        down: h < 0,
        bits: d.u16(28)?,
        packed: d.u32(30)?,
        size,
    })
}

pub fn size(data: &[u8]) -> Res<(u32, u32)> {
    let head = head(Data::little(data))?;
    Ok((head.w, head.h))
}

pub fn decode(data: &[u8]) -> Res<Vec<u32>> {
    let d = Data::little(data);
    let head = head(d)?;
    let (w, h) = (head.w as usize, head.h as usize);
    let mut out = vec![0u32; room(head.w, head.h)?];
    let begin = d.u32(10)? as usize;
    // The masks lie in the head, or right after an old one.
    let mut masks = [0u32; 4];
    let mut colours = 14 + head.size;
    if matches!(head.packed, 3 | 6) {
        let count = if head.size >= 56 || head.packed == 6 {
            4
        } else {
            3
        };
        for (n, mask) in masks.iter_mut().enumerate().take(count) {
            *mask = d.u32(54 + 4 * n)?;
        }
        if head.size == 40 {
            colours += 4 * count;
        }
    } else if head.bits == 16 {
        masks = [0x7c00, 0x3e0, 0x1f, 0];
    } else {
        masks = [0xff_0000, 0xff00, 0xff, 0];
    }
    let step = if head.size == 12 { 3 } else { 4 };
    let colour = |n: usize| -> u32 {
        let at = colours + step * n;
        match d.part(at, 3) {
            Ok([b, g, r]) if at < begin => pixel(*r, *g, *b, 255),
            _ => 0xff00_0000,
        }
    };
    let row = |y: usize| if head.down { y } else { h - 1 - y };
    if matches!(head.packed, 1 | 2) {
        let list: Vec<u32> = (0..256).map(colour).collect();
        let small = head.packed == 2;
        if head.bits != if small { 4 } else { 8 } {
            return Err(Broken);
        }
        rows(
            data.get(begin..).ok_or(Broken)?,
            small,
            (w, h),
            &mut |x, y, c| {
                out[row(y) * w + x] = list[usize::from(c)];
            },
        );
        return Ok(out);
    }
    if !matches!(head.packed, 0 | 3 | 6) {
        return Err(Broken);
    }
    let long = (w * usize::from(head.bits)).div_ceil(32) * 4;
    let part = |v: u32, mask: u32| {
        if mask == 0 {
            return 255;
        }
        let most = mask >> mask.trailing_zeros();
        let v = (v & mask) >> mask.trailing_zeros();
        ((u64::from(v) * 255 + u64::from(most) / 2) / u64::from(most)) as u8
    };
    let list: Vec<u32> = match head.bits {
        1 | 4 | 8 => (0..1 << head.bits).map(colour).collect(),
        16 | 24 | 32 => Vec::new(),
        _ => return Err(Broken),
    };
    for y in 0..h {
        // A file that ends too early shows what came.
        let Ok(line) = d.part(begin + y * long, long) else {
            break;
        };
        let line = Data::little(line);
        for x in 0..w {
            let px = match head.bits {
                16 | 32 => {
                    let v = match head.bits {
                        16 => line.u16(2 * x)?.into(),
                        _ => line.u32(4 * x)?,
                    };
                    let [r, g, b, a] = masks.map(|m| part(v, m));
                    pixel(r, g, b, a)
                }
                24 => {
                    let [b, g, r] = line.part(3 * x, 3)? else {
                        return Err(Broken);
                    };
                    pixel(*r, *g, *b, 255)
                }
                bits => {
                    let bits = usize::from(bits);
                    let byte = line.u8(x * bits / 8)?;
                    let v = byte >> (8 - bits - x * bits % 8) & (0xff >> (8 - bits)) as u8;
                    list[usize::from(v)]
                }
            };
            out[row(y) * w + x] = px;
        }
    }
    Ok(out)
}

/// Rows where the same colour again and again is said once.
fn rows(data: &[u8], small: bool, (w, h): (usize, usize), put: &mut dyn FnMut(usize, usize, u8)) {
    let (mut x, mut y, mut at) = (0, 0, 0);
    let mut put = |x: &mut usize, y: usize, c: u8| {
        if *x < w && y < h {
            put(*x, y, c);
        }
        *x += 1;
    };
    let half = |byte: u8, n: usize| match (small, n % 2) {
        (false, _) => byte,
        (true, 0) => byte >> 4,
        (true, _) => byte & 15,
    };
    while let Some(&[count, what]) = data.get(at..at + 2) {
        at += 2;
        if count > 0 {
            for n in 0..usize::from(count) {
                put(&mut x, y, half(what, n));
            }
            continue;
        }
        match what {
            0 => (x, y) = (0, y + 1),
            1 => return,
            2 => {
                let Some(&[right, down]) = data.get(at..at + 2) else {
                    return;
                };
                (x, y) = (x + usize::from(right), y + usize::from(down));
                at += 2;
            }
            count => {
                let count = usize::from(count);
                let size = if small { count.div_ceil(2) } else { count };
                let Some(own) = data.get(at..at + size) else {
                    return;
                };
                for n in 0..count {
                    put(&mut x, y, half(own[if small { n / 2 } else { n }], n));
                }
                at += size + size % 2;
            }
        }
        if y >= h {
            return;
        }
    }
}
