// SPDX-License-Identifier: Apache-2.0
//! The kind of WebP that loses nothing (`VP8L`): each part of a colour has a code of its
//! own, what came before is pointed back to, and what was done to the colours to make
//! them alike is undone at the end.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Broken, Res, room};

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 56 {
            let byte = self.data.get(self.at).copied();
            // Past the end there are zeros, for a while.
            self.held |= u64::from(byte.unwrap_or(0)) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }

    fn take(&mut self, n: u32) -> u32 {
        if self.count < n {
            self.fill();
        }
        let v = self.held & ((1 << n) - 1);
        self.held >>= n;
        self.count -= n;
        v as u32
    }

    fn is_past(&self) -> bool {
        self.at > self.data.len() + 16
    }
}

/// The codes of one kind of part, the lowest bit first.
#[derive(Debug, Clone)]
struct Codes {
    /// For the next eight bits: how many of them are the code, and what it is.
    short: Vec<(u8, u16)>,
    /// How many codes there are of each length, and what they are, in order.
    counts: [u16; 16],
    all: Vec<u16>,
    /// The one there is, which takes no bits.
    only: Option<u16>,
}

const SHORT: u32 = 8;

impl Codes {
    fn new(lengths: &[u8]) -> Res<Self> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[usize::from(l)] += 1;
        }
        counts[0] = 0;
        let used = counts.iter().sum::<u16>();
        if used == 0 {
            return Err(Broken);
        }
        let mut from = [0u16; 17];
        for n in 1..16 {
            from[n + 1] = from[n] + counts[n];
        }
        let mut all = vec![0u16; usize::from(used)];
        for (n, &l) in lengths.iter().enumerate().filter(|(_, l)| **l > 0) {
            let at = &mut from[usize::from(l)];
            all[usize::from(*at)] = n as u16;
            *at += 1;
        }
        if used == 1 {
            let only = Some(all[0]);
            return Ok(Codes {
                short: Vec::new(),
                counts,
                all,
                only,
            });
        }
        // Every row of bits must be some code.
        let left = (1..16).try_fold(1i32, |left, n| {
            let left = left * 2 - i32::from(counts[n]);
            (left >= 0).then_some(left)
        });
        if left != Some(0) {
            return Err(Broken);
        }
        let mut codes = Codes {
            short: vec![(0, 0); 1 << SHORT],
            counts,
            all,
            only: None,
        };
        for bits in 0..1u32 << SHORT {
            if let Some((long, what)) = codes.long(bits, SHORT) {
                codes.short[bits as usize] = (long, what);
            }
        }
        Ok(codes)
    }

    /// Finds a code a bit at a time, in no more than `most` of them.
    fn long(&self, bits: u32, most: u32) -> Option<(u8, u16)> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for n in 1..=most.min(15) {
            code |= (bits >> (n - 1) & 1) as i32;
            let count = i32::from(self.counts[n as usize]);
            if code - count < first {
                return Some((n as u8, self.all[(index + code - first) as usize]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }

    fn next(&self, bits: &mut Bits<'_>) -> Res<u16> {
        if let Some(only) = self.only {
            return Ok(only);
        }
        if bits.count < 15 {
            bits.fill();
        }
        let held = bits.held as u32;
        let (long, what) = match self.short[(held & ((1 << SHORT) - 1)) as usize] {
            (0, _) => self.long(held, 15).ok_or(Broken)?,
            found => found,
        };
        bits.take(u32::from(long));
        Ok(what)
    }

    fn read(bits: &mut Bits<'_>, count: usize) -> Res<Self> {
        let mut lengths = vec![0u8; count];
        if bits.take(1) == 1 {
            let two = bits.take(1) == 1;
            let size = if bits.take(1) == 1 { 8 } else { 1 };
            let first = bits.take(size) as usize;
            *lengths.get_mut(first).ok_or(Broken)? = 1;
            if two {
                let other = bits.take(8) as usize;
                *lengths.get_mut(other).ok_or(Broken)? = 1;
            }
            return Codes::new(&lengths);
        }
        const ORDER: [u8; 19] = [
            17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
        ];
        let mut own = [0u8; 19];
        for at in ORDER.iter().take(4 + bits.take(4) as usize) {
            own[usize::from(*at)] = bits.take(3) as u8;
        }
        let own = Codes::new(&own)?;
        let mut left = match bits.take(1) {
            0 => count,
            _ => {
                let size = 2 + 2 * bits.take(3);
                2 + bits.take(size) as usize
            }
        };
        let (mut at, mut last) = (0, 8);
        while at < count && left > 0 {
            left -= 1;
            let (value, again) = match own.next(bits)? {
                16 => (last, 3 + bits.take(2)),
                17 => (0, 3 + bits.take(3)),
                18 => (0, 11 + bits.take(7)),
                l => {
                    if l != 0 {
                        last = l as u8;
                    }
                    (l as u8, 1)
                }
            };
            let end = at + again as usize;
            lengths.get_mut(at..end).ok_or(Broken)?.fill(value);
            at = end;
        }
        Codes::new(&lengths)
    }
}

/// Where the nearest pixels are, for the first 120 ways to point back: across and up.
const NEAR: [(i8, i8); 120] = [
    (0, 1),
    (1, 0),
    (1, 1),
    (-1, 1),
    (0, 2),
    (2, 0),
    (1, 2),
    (-1, 2),
    (2, 1),
    (-2, 1),
    (2, 2),
    (-2, 2),
    (0, 3),
    (3, 0),
    (1, 3),
    (-1, 3),
    (3, 1),
    (-3, 1),
    (2, 3),
    (-2, 3),
    (3, 2),
    (-3, 2),
    (0, 4),
    (4, 0),
    (1, 4),
    (-1, 4),
    (4, 1),
    (-4, 1),
    (3, 3),
    (-3, 3),
    (2, 4),
    (-2, 4),
    (4, 2),
    (-4, 2),
    (0, 5),
    (3, 4),
    (-3, 4),
    (4, 3),
    (-4, 3),
    (5, 0),
    (1, 5),
    (-1, 5),
    (5, 1),
    (-5, 1),
    (2, 5),
    (-2, 5),
    (5, 2),
    (-5, 2),
    (4, 4),
    (-4, 4),
    (3, 5),
    (-3, 5),
    (5, 3),
    (-5, 3),
    (0, 6),
    (6, 0),
    (1, 6),
    (-1, 6),
    (6, 1),
    (-6, 1),
    (2, 6),
    (-2, 6),
    (6, 2),
    (-6, 2),
    (4, 5),
    (-4, 5),
    (5, 4),
    (-5, 4),
    (3, 6),
    (-3, 6),
    (6, 3),
    (-6, 3),
    (0, 7),
    (7, 0),
    (1, 7),
    (-1, 7),
    (5, 5),
    (-5, 5),
    (7, 1),
    (-7, 1),
    (4, 6),
    (-4, 6),
    (6, 4),
    (-6, 4),
    (2, 7),
    (-2, 7),
    (7, 2),
    (-7, 2),
    (3, 7),
    (-3, 7),
    (7, 3),
    (-7, 3),
    (5, 6),
    (-5, 6),
    (6, 5),
    (-6, 5),
    (8, 0),
    (4, 7),
    (-4, 7),
    (7, 4),
    (-7, 4),
    (8, 1),
    (8, 2),
    (6, 6),
    (-6, 6),
    (8, 3),
    (5, 7),
    (-5, 7),
    (7, 5),
    (-7, 5),
    (8, 4),
    (6, 7),
    (-6, 7),
    (7, 6),
    (-7, 6),
    (8, 5),
    (7, 7),
    (-7, 7),
    (8, 6),
    (8, 7),
];

fn far(bits: &mut Bits<'_>, code: u16) -> usize {
    if code < 4 {
        return usize::from(code) + 1;
    }
    let more = (u32::from(code) - 2) >> 1;
    let from = (2 + (usize::from(code) & 1)) << more;
    from + bits.take(more) as usize + 1
}

/// Reads one picture of `w` by `h`; the outermost may have codes that change over it.
fn pixels(bits: &mut Bits<'_>, w: usize, h: usize, outermost: bool) -> Res<Vec<u32>> {
    let cache_bits = match bits.take(1) {
        1 => bits.take(4),
        _ => 0,
    };
    if cache_bits > 11 {
        return Err(Broken);
    }
    let mut cache = vec![0u32; if cache_bits > 0 { 1 << cache_bits } else { 0 }];
    let (mut shift, mut which) = (0, Vec::new());
    if outermost && bits.take(1) == 1 {
        shift = bits.take(3) + 2;
        let (gw, gh) = (w.div_ceil(1 << shift), h.div_ceil(1 << shift));
        which = pixels(bits, gw, gh, false)?;
    }
    let count = which.iter().map(|p| p >> 8 & 0xffff).max().unwrap_or(0) as usize + 1;
    let mut groups: Vec<[Codes; 5]> = Vec::new();
    for _ in 0..count {
        if bits.is_past() {
            return Err(Broken);
        }
        let mut one = |n: usize| Codes::read(bits, n);
        groups.push([
            one(280 + cache.len())?,
            one(256)?,
            one(256)?,
            one(256)?,
            one(40)?,
        ]);
    }
    let all = w * h;
    let mut out: Vec<u32> = Vec::with_capacity(all);
    let across = w.div_ceil(1 << shift);
    while out.len() < all {
        if bits.is_past() {
            return Err(Broken);
        }
        let (x, y) = (out.len() % w, out.len() / w);
        let group = match which.is_empty() {
            true => 0,
            false => (which[(y >> shift) * across + (x >> shift)] >> 8 & 0xffff) as usize,
        };
        let [green, red, blue, alpha, back] = &groups[group];
        let from = out.len();
        match green.next(bits)? {
            g @ 0..=255 => {
                let r = u32::from(red.next(bits)?);
                let b = u32::from(blue.next(bits)?);
                let a = u32::from(alpha.next(bits)?);
                out.push(a << 24 | r << 16 | u32::from(g) << 8 | b);
            }
            code @ 256..=279 => {
                let long = far(bits, code - 256);
                let code = back.next(bits)?;
                let code = far(bits, code);
                let away = match NEAR.get(code - 1) {
                    Some(&(dx, dy)) => {
                        let away = i64::from(dx) + i64::from(dy) * w as i64;
                        away.max(1) as usize
                    }
                    None => code - 120,
                };
                let begin = from.checked_sub(away).ok_or(Broken)?;
                for n in 0..long.min(all - from) {
                    out.push(out[begin + n]);
                }
            }
            code => out.push(*cache.get(usize::from(code) - 280).ok_or(Broken)?),
        }
        if cache_bits > 0 {
            for p in &out[from..] {
                cache[(p.wrapping_mul(0x1e35_a7bd) >> (32 - cache_bits)) as usize] = *p;
            }
        }
    }
    Ok(out)
}

enum Change {
    /// Each pixel is said by how far it is from what those around it make likely.
    Likely(u32, Vec<u32>),
    /// Red and blue lean on green.
    Leans(u32, Vec<u32>),
    Green,
    /// The colours are numbers in a list, several to a pixel when it is short.
    Listed(Vec<u32>),
}

/// Parts of two colours together, each by itself.
fn add(a: u32, b: u32) -> u32 {
    let (x, y) = (0xff00_ff00, 0x00ff_00ff);
    ((a & x).wrapping_add(b & x) & x) | ((a & y).wrapping_add(b & y) & y)
}

fn half(a: u32, b: u32) -> u32 {
    (a & b) + (((a ^ b) & 0xfefe_fefe) >> 1)
}

fn each(f: impl Fn(i32, usize) -> i32) -> u32 {
    let part = |n: usize| (f(0, n).clamp(0, 255) as u32) << (8 * n);
    part(0) | part(1) | part(2) | part(3)
}

fn likely(how: u32, l: u32, t: u32, tl: u32, tr: u32) -> u32 {
    let of = |v: u32, n: usize| (v >> (8 * n) & 255) as i32;
    match how {
        1 => l,
        2 => t,
        3 => tr,
        4 => tl,
        5 => half(half(l, tr), t),
        6 => half(l, tl),
        7 => half(l, t),
        8 => half(tl, t),
        9 => half(t, tr),
        10 => half(half(l, tl), half(t, tr)),
        11 => {
            let far = |a: u32, b: u32| (0..4).map(|n| (of(a, n) - of(b, n)).abs()).sum::<i32>();
            if far(t, tl) < far(l, tl) { l } else { t }
        }
        12 => each(|_, n| of(l, n) + of(t, n) - of(tl, n)),
        13 => {
            let a = half(l, t);
            each(|_, n| of(a, n) + (of(a, n) - of(tl, n)) / 2)
        }
        _ => 0xff00_0000,
    }
}

/// The picture in `data`, as `0xAARRGGBB` with the colours as they are. Its size is said
/// at the beginning, unless it is known from elsewhere.
pub fn decode(data: &[u8], known: Option<(u32, u32)>) -> Res<Vec<u32>> {
    let mut bits = Bits {
        data,
        at: 0,
        held: 0,
        count: 0,
    };
    let (w, h) = match known {
        Some(size) => size,
        None => {
            if bits.take(8) != 0x2f {
                return Err(Broken);
            }
            let size = (bits.take(14) + 1, bits.take(14) + 1);
            bits.take(4);
            size
        }
    };
    room(w, h)?;
    let (whole, h) = (w as usize, h as usize);
    let mut w = whole;
    let mut changes = Vec::new();
    while bits.take(1) == 1 {
        if changes.len() >= 4 {
            return Err(Broken);
        }
        let of = |bits: &mut Bits<'_>| -> Res<(u32, Vec<u32>)> {
            let shift = bits.take(3) + 2;
            let own = pixels(bits, w.div_ceil(1 << shift), h.div_ceil(1 << shift), false)?;
            Ok((shift, own))
        };
        changes.push(match bits.take(2) {
            0 => {
                let (shift, own) = of(&mut bits)?;
                (Change::Likely(shift, own), w)
            }
            1 => {
                let (shift, own) = of(&mut bits)?;
                (Change::Leans(shift, own), w)
            }
            2 => (Change::Green, w),
            _ => {
                let count = bits.take(8) as usize + 1;
                let mut list = pixels(&mut bits, count, 1, false)?;
                for n in 1..count {
                    list[n] = add(list[n], list[n - 1]);
                }
                let before = w;
                w = w.div_ceil(8 / bits_of(count));
                (Change::Listed(list), before)
            }
        });
    }
    let mut px = pixels(&mut bits, w, h, true)?;
    for (change, w) in changes.into_iter().rev() {
        px = undone(change, px, w, h);
    }
    (px.len() == whole * h).then_some(px).ok_or(Broken)
}

/// How many bits a number in a list of so many takes.
fn bits_of(count: usize) -> usize {
    match count {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    }
}

fn undone(change: Change, mut px: Vec<u32>, w: usize, h: usize) -> Vec<u32> {
    match change {
        Change::Green => {
            for p in &mut px {
                let g = *p >> 8 & 255;
                *p = add(*p, g << 16 | g);
            }
        }
        Change::Leans(shift, own) => {
            let across = w.div_ceil(1 << shift);
            for (n, p) in px.iter_mut().enumerate() {
                let how = own[((n / w) >> shift) * across + ((n % w) >> shift)];
                let by = |lean: u32, v: u32| {
                    let v = i32::from(lean as u8 as i8) * i32::from(v as u8 as i8);
                    (v >> 5) as u32
                };
                let g = *p >> 8;
                let r = (*p >> 16).wrapping_add(by(how, g)) & 255;
                let b = p
                    .wrapping_add(by(how >> 8, g))
                    .wrapping_add(by(how >> 16, r));
                *p = *p & 0xff00_ff00 | r << 16 | b & 255;
            }
        }
        Change::Likely(shift, own) => {
            let across = w.div_ceil(1 << shift);
            for y in 0..h {
                for x in 0..w {
                    let n = y * w + x;
                    let guess = match (x, y) {
                        (0, 0) => 0xff00_0000,
                        (_, 0) => px[n - 1],
                        (0, _) => px[n - w],
                        _ => {
                            let how = own[(y >> shift) * across + (x >> shift)] >> 8 & 15;
                            likely(how, px[n - 1], px[n - w], px[n - w - 1], px[n - w + 1])
                        }
                    };
                    px[n] = add(px[n], guess);
                }
            }
        }
        Change::Listed(list) => {
            let bits = bits_of(list.len());
            let each = 8 / bits;
            let narrow = w.div_ceil(each);
            let mut out = Vec::with_capacity(w * h);
            for y in 0..h {
                for x in 0..w {
                    let held = px[y * narrow + x / each] >> 8 & 255;
                    let at = held >> (x % each * bits) & ((1 << bits) - 1);
                    out.push(list.get(at as usize).copied().unwrap_or(0));
                }
            }
            return out;
        }
    }
    px
}
