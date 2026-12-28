// SPDX-License-Identifier: Apache-2.0
//! TIFF (6.0): the first picture in the file, in strips or tiles, as it is or packed with
//! LZW, Deflate or PackBits.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Broken, Data, Res, pixel, room};

struct Tags<'a> {
    d: Data<'a>,
    from: usize,
    count: usize,
}

fn tags(data: &[u8]) -> Res<Tags<'_>> {
    let d = Data {
        all: data,
        big: data.first() == Some(&b'M'),
    };
    let from = d.u32(4)? as usize;
    Ok(Tags {
        d,
        from: from + 2,
        count: d.u16(from)?.into(),
    })
}

impl Tags<'_> {
    /// All the numbers a tag has.
    fn all(&self, tag: u16) -> Res<Vec<u32>> {
        for n in 0..self.count {
            let at = self.from + 12 * n;
            if self.d.u16(at)? != tag {
                continue;
            }
            let count = self.d.u32(at + 4)? as usize;
            let size = match self.d.u16(at + 2)? {
                1 | 7 => 1,
                3 => 2,
                4 => 4,
                _ => return Err(Broken),
            };
            if count > self.d.all.len() {
                return Err(Broken);
            }
            let from = match count * size {
                0..=4 => at + 8,
                _ => self.d.u32(at + 8)? as usize,
            };
            let one = |n: usize| match size {
                1 => self.d.u8(from + n).map(u32::from),
                2 => self.d.u16(from + 2 * n).map(u32::from),
                _ => self.d.u32(from + 4 * n),
            };
            return (0..count).map(one).collect();
        }
        Ok(Vec::new())
    }

    fn one(&self, tag: u16, or: u32) -> Res<u32> {
        Ok(self.all(tag)?.first().copied().unwrap_or(or))
    }
}

pub fn size(data: &[u8]) -> Res<(u32, u32)> {
    let tags = tags(data)?;
    Ok((tags.one(256, 0)?, tags.one(257, 0)?))
}

pub fn decode(data: &[u8]) -> Res<Vec<u32>> {
    let tags = tags(data)?;
    let (w, h) = size(data)?;
    let mut out = vec![0u32; room(w, h)?];
    let (w, h) = (w as usize, h as usize);
    let parts = tags.one(277, 1)? as usize;
    let bits = tags.one(258, 1)? as usize;
    let (packed, means) = (tags.one(259, 1)?, tags.one(262, 1)?);
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) || !(1..=8).contains(&parts) {
        return Err(Broken);
    }
    // The least number of parts each way of saying a colour needs.
    let least = match means {
        0 | 1 | 3 => 1,
        2 => 3,
        5 => 4,
        _ => return Err(Broken),
    };
    if parts < least {
        return Err(Broken);
    }
    let colours = if means == 3 {
        tags.all(320)?
    } else {
        Vec::new()
    };
    let extra = tags.one(338, 0)?;
    let apart = tags.one(284, 1)? == 2;
    let leaned = tags.one(317, 1)? == 2;
    let tiled = !tags.all(324)?.is_empty();
    let (offsets, sizes) = match tiled {
        true => (tags.all(324)?, tags.all(325)?),
        false => (tags.all(273)?, tags.all(279)?),
    };
    let (wide, high) = match tiled {
        true => (tags.one(322, 0)? as usize, tags.one(323, 0)? as usize),
        false => (w, (tags.one(278, h as u32)? as usize).min(h)),
    };
    if wide == 0 || high == 0 || wide > 65_536 || high > 65_536 {
        return Err(Broken);
    }
    // How many parts of a pixel lie together, and how long a row of them is.
    let together = if apart { 1 } else { parts };
    let long = (wide * together * bits).div_ceil(8);
    let across = w.div_ceil(wide);
    let of_one = across * h.div_ceil(high);
    let mut all = vec![0u8; w * h * parts];
    for (n, from) in offsets.iter().enumerate() {
        let plane = n / of_one.max(1);
        if plane >= if apart { parts } else { 1 } {
            break;
        }
        let place = n % of_one;
        let (left, top) = (place % across * wide, place / across * high);
        let rows = if tiled { high } else { high.min(h - top) };
        let size = sizes.get(n).map_or(data.len(), |s| *s as usize);
        let from = *from as usize;
        let end = from.saturating_add(size).min(data.len());
        let file = data.get(from..end).ok_or(Broken)?;
        let whole = long * rows;
        let mut own = match packed {
            1 => file.to_vec(),
            5 => lzw(file, whole)?,
            8 | 32_946 => {
                let inner = file.get(2..).ok_or(Broken)?;
                zelqa_png::inflate(inner, whole + 64).map_err(|_| Broken)?
            }
            32_773 => pack_bits(file, whole),
            _ => return Err(Broken),
        };
        own.resize(whole, 0);
        if leaned {
            lean_back(&mut own, long, together, bits, tags.d.big)?;
        }
        for y in 0..rows.min(h - top) {
            let row = &own[y * long..(y + 1) * long];
            for x in 0..wide.min(w - left) {
                for part in 0..together {
                    let at = (x * together + part) * bits;
                    let byte = row[at / 8];
                    let v = match bits {
                        // Of two bytes the larger says enough.
                        16 => row[at / 8 + usize::from(!tags.d.big)],
                        8 => byte,
                        _ => {
                            let v = byte >> (8 - bits - at % 8) & (0xff_u8 >> (8 - bits));
                            if means == 3 {
                                v
                            } else {
                                (u32::from(v) * 255 / ((1 << bits) - 1)) as u8
                            }
                        }
                    };
                    let place = (top + y) * w + left + x;
                    all[place * parts + if apart { plane } else { part }] = v;
                }
            }
        }
    }
    for (px, own) in out.iter_mut().zip(all.chunks_exact(parts)) {
        // How opaque it is comes after the colours, when it is said to be that.
        let a = match extra {
            1 | 2 => own.get(least).copied().unwrap_or(255),
            _ => 255,
        };
        let (r, g, b) = match means {
            0 => (255 - own[0], 255 - own[0], 255 - own[0]),
            1 => (own[0], own[0], own[0]),
            3 => {
                let (n, count) = (usize::from(own[0]), colours.len() / 3);
                let part = |k: usize| colours.get(k * count + n).map_or(0, |v| (v >> 8) as u8);
                (part(0), part(1), part(2))
            }
            5 => {
                let ink = |v: u8| (u32::from(255 - v) * u32::from(255 - own[3]) / 255) as u8;
                (ink(own[0]), ink(own[1]), ink(own[2]))
            }
            _ => (own[0], own[1], own[2]),
        };
        *px = match extra {
            // The colours are multiplied by it already.
            1 => {
                let part = |v: u8| u32::from(v.min(a));
                u32::from(a) << 24 | part(r) << 16 | part(g) << 8 | part(b)
            }
            _ => pixel(r, g, b, a),
        };
    }
    Ok(out)
}

/// Each part was said by how far it is from the one before it.
fn lean_back(own: &mut [u8], long: usize, together: usize, bits: usize, big: bool) -> Res<()> {
    for row in own.chunks_mut(long) {
        match bits {
            8 => {
                for n in together..row.len() {
                    row[n] = row[n].wrapping_add(row[n - together]);
                }
            }
            16 => {
                let get = |row: &[u8], n: usize| {
                    let two = [row[2 * n], row[2 * n + 1]];
                    if big {
                        u16::from_be_bytes(two)
                    } else {
                        u16::from_le_bytes(two)
                    }
                };
                for n in together..row.len() / 2 {
                    let v = get(row, n).wrapping_add(get(row, n - together));
                    let two = if big {
                        v.to_be_bytes()
                    } else {
                        v.to_le_bytes()
                    };
                    row[2 * n..2 * n + 2].copy_from_slice(&two);
                }
            }
            _ => return Err(Broken),
        }
    }
    Ok(())
}

fn pack_bits(file: &[u8], most: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&n) = file.get(at)
        && out.len() < most
    {
        at += 1;
        match n {
            0..=127 => {
                let end = (at + usize::from(n) + 1).min(file.len());
                out.extend_from_slice(&file[at..end]);
                at = end;
            }
            128 => {}
            _ => {
                let Some(&b) = file.get(at) else {
                    break;
                };
                out.resize(out.len() + 257 - usize::from(n), b);
                at += 1;
            }
        }
    }
    out
}

/// LZW with the highest bit first, whose codes grow one earlier than in GIF.
fn lzw(file: &[u8], most: usize) -> Res<Vec<u8>> {
    // Where in what has come each code is, and how long.
    let mut codes: Vec<(usize, usize)> = Vec::with_capacity(4096);
    let mut out: Vec<u8> = Vec::new();
    let (mut held, mut bits, mut width) = (0u32, 0, 9);
    let mut old: Option<(usize, usize)> = None;
    let mut bytes = file.iter();
    while out.len() < most {
        while bits < width {
            let Some(b) = bytes.next() else {
                return Ok(out);
            };
            held = held << 8 | u32::from(*b);
            bits += 8;
        }
        bits -= width;
        let code = (held >> bits & ((1 << width) - 1)) as usize;
        held &= (1 << bits) - 1;
        match code {
            256 => {
                codes.clear();
                (width, old) = (9, None);
                continue;
            }
            257 => break,
            _ => {}
        }
        let at = out.len();
        if code < 256 {
            out.push(code as u8);
        } else if let Some(&(from, long)) = codes.get(code - 258) {
            for n in from..from + long {
                out.push(out[n]);
            }
        } else if let Some((from, long)) = old.filter(|_| code - 258 == codes.len()) {
            for n in from..from + long {
                out.push(out[n]);
            }
            out.push(out[from]);
        } else {
            return Err(Broken);
        }
        // The last one with the first letter of this: they lie beside each other.
        if let Some((from, long)) = old
            && codes.len() < 4096 - 258
        {
            codes.push((from, long + 1));
        }
        old = Some((at, out.len() - at));
        // The width grows when the next code but one would not fit.
        width = match codes.len() + 258 + usize::from(old.is_some()) {
            0..=511 => 9,
            512..=1023 => 10,
            1024..=2047 => 11,
            _ => 12,
        };
    }
    Ok(out)
}
