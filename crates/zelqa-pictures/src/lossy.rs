// SPDX-License-Identifier: Apache-2.0
//! The kind of WebP that leaves out what is hardly seen: one key frame of VP8 (RFC 6386).
//! The picture is made of squares of 16 pixels. Each is first guessed from those above and
//! to the left of it, then what the guess lacked is added, and at the end the edges
//! between them are smoothed.

use alloc::vec;
use alloc::vec::Vec;

use crate::numbers::{CHANGES, FIRST, OTHERS, SMALL, STEPS};
use crate::{Broken, Data, Res, room};

/// Reads bits that were packed by how likely each was.
struct Likely<'a> {
    data: &'a [u8],
    at: usize,
    value: u64,
    /// How many bits of `value` lie under the eight being looked at.
    more: i32,
    range: u32,
}

impl<'a> Likely<'a> {
    fn new(data: &'a [u8]) -> Self {
        Likely {
            data,
            at: 0,
            value: 0,
            more: -8,
            range: 255,
        }
    }

    /// Whether the next is set, when it is not `clear` times of 256.
    fn bit(&mut self, clear: u8) -> bool {
        if self.more < 0 {
            // Past the end there are zeros.
            for _ in 0..6 {
                let byte = self.data.get(self.at).copied().unwrap_or(0);
                self.value = self.value << 8 | u64::from(byte);
                self.at += 1;
                self.more += 8;
            }
        }
        let split = 1 + (((self.range - 1) * u32::from(clear)) >> 8);
        let high = u64::from(split) << self.more;
        let set = self.value >= high;
        if set {
            self.value -= high;
            self.range -= split;
        } else {
            self.range = split;
        }
        let shift = self.range.leading_zeros() as i32 - 24;
        self.range <<= shift;
        self.more -= shift;
        set
    }

    fn flag(&mut self) -> bool {
        self.bit(128)
    }

    fn number(&mut self, bits: u32) -> i32 {
        (0..bits).fold(0, |v, _| v << 1 | i32::from(self.flag()))
    }

    fn signed(&mut self, bits: u32) -> i32 {
        let v = self.number(bits);
        if self.flag() { -v } else { v }
    }

    /// One that is only there when a flag says so.
    fn perhaps(&mut self, bits: u32) -> i32 {
        if self.flag() { self.signed(bits) } else { 0 }
    }
}

/// How a square is guessed. The first four are for large and small, the rest for small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Guess {
    Even,
    Both,
    Down,
    Across,
    LeftDown,
    RightDown,
    DownRight,
    DownLeft,
    AcrossDown,
    AcrossUp,
}

/// Those of a small square, in the order the list of how likely they are has them.
fn small_guess(bits: &mut Likely<'_>, p: &[u8; 9]) -> Guess {
    if !bits.bit(p[0]) {
        return Guess::Even;
    }
    if !bits.bit(p[1]) {
        return Guess::Both;
    }
    if !bits.bit(p[2]) {
        return Guess::Down;
    }
    if !bits.bit(p[3]) {
        return match bits.bit(p[4]) {
            false => Guess::Across,
            true if bits.bit(p[5]) => Guess::DownRight,
            true => Guess::RightDown,
        };
    }
    if !bits.bit(p[6]) {
        return Guess::LeftDown;
    }
    if !bits.bit(p[7]) {
        return Guess::DownLeft;
    }
    match bits.bit(p[8]) {
        false => Guess::AcrossDown,
        true => Guess::AcrossUp,
    }
}

/// What is said of one large square before its numbers.
#[derive(Debug, Clone)]
struct Square {
    part: usize,
    /// All of it at once, or each small square by itself.
    whole: Option<Guess>,
    small: [Guess; 16],
    colour: Guess,
    /// How strongly its edges are smoothed, and whether those inside it are too.
    strength: i32,
    inside: bool,
}

/// What the numbers are multiplied by: of the light, of what is shared, of the colours.
#[derive(Debug, Clone, Copy, Default)]
struct Scale {
    light: (i32, i32),
    shared: (i32, i32),
    colour: (i32, i32),
}

/// One of the three pictures: light, blue and red.
struct Plane {
    px: Vec<u8>,
    long: usize,
}

struct Head {
    parts: bool,
    scales: [Scale; 4],
    strengths: [i32; 4],
    simple: bool,
    sharp: i32,
    /// What is added to the strength for a key frame, and for one in small squares.
    more: (i32, i32),
    steps: [[[[u8; 11]; 3]; 8]; 4],
    /// How likely it is that a square has numbers, when some have none.
    skips: Option<u8>,
}

fn head(bits: &mut Likely<'_>, files: &mut usize, map: &mut Option<[u8; 3]>) -> Head {
    bits.number(2);
    let parts = bits.flag();
    let (mut exact, mut levels, mut strengths) = (false, [0; 4], [0; 4]);
    if parts {
        let mapped = bits.flag();
        if bits.flag() {
            exact = bits.flag();
            levels = [0; 4].map(|_| bits.perhaps(7));
            strengths = [0; 4].map(|_| bits.perhaps(6));
        }
        if mapped {
            let one = |bits: &mut Likely<'_>| match bits.flag() {
                true => bits.number(8) as u8,
                false => 255,
            };
            *map = Some([one(bits), one(bits), one(bits)]);
        }
    }
    let simple = bits.flag();
    let (strength, sharp) = (bits.number(6), bits.number(3));
    let mut more = [0; 8];
    if bits.flag() && bits.flag() {
        more = more.map(|_| bits.perhaps(6));
    }
    *files = 1 << bits.number(2);
    let base = bits.number(7);
    let [light, shared, shared_more, colour, colour_more] = [0; 5].map(|_| bits.perhaps(4));
    let with = |n: usize, whole: i32, own: [i32; 4]| match (parts, exact) {
        (false, _) => whole,
        (true, true) => own[n],
        (true, false) => whole + own[n],
    };
    let scales = [0, 1, 2, 3].map(|n| {
        let level = with(n, base, levels);
        let of = |list: &[i32; 128], more: i32| list[(level + more).clamp(0, 127) as usize];
        Scale {
            light: (of(&FIRST, light), of(&OTHERS, 0)),
            shared: (
                2 * of(&FIRST, shared),
                (of(&OTHERS, shared_more) * 155 / 100).max(8),
            ),
            colour: (of(&FIRST, colour).min(132), of(&OTHERS, colour_more)),
        }
    });
    let strengths = [0, 1, 2, 3].map(|n| with(n, strength, strengths));
    // Whether the numbers below are kept says nothing for one picture.
    bits.flag();
    let mut steps = STEPS;
    for (steps, changes) in steps.iter_mut().zip(&CHANGES) {
        for (steps, changes) in steps.iter_mut().zip(changes) {
            for (steps, changes) in steps.iter_mut().zip(changes) {
                for (step, change) in steps.iter_mut().zip(changes) {
                    if bits.bit(*change) {
                        *step = bits.number(8) as u8;
                    }
                }
            }
        }
    }
    let skips = bits.flag().then(|| bits.number(8) as u8);
    Head {
        parts,
        scales,
        strengths,
        simple,
        sharp,
        more: (more[0], more[4]),
        steps,
        skips,
    }
}

/// The order the numbers of a small square come in.
const ORDER: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const BANDS: [usize; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];

/// Reads the numbers of one small square, times `scale`. Whether there were any.
fn numbers(
    bits: &mut Likely<'_>,
    steps: &[[[u8; 11]; 3]; 8],
    around: usize,
    from: usize,
    scale: (i32, i32),
    out: &mut [i32; 16],
) -> bool {
    let mut p = &steps[BANDS[from]][around];
    let mut n = from;
    if !bits.bit(p[0]) {
        return false;
    }
    loop {
        // After a zero there is always more.
        while !bits.bit(p[1]) {
            n += 1;
            if n == 16 {
                return true;
            }
            p = &steps[BANDS[n]][0];
        }
        let v = if bits.bit(p[2]) { large(bits, p) } else { 1 };
        let next = usize::from(v > 1) + 1;
        let v = if bits.flag() { -v } else { v };
        out[ORDER[n]] = v * if n == 0 { scale.0 } else { scale.1 };
        n += 1;
        if n == 16 {
            return true;
        }
        p = &steps[BANDS[n]][next];
        if !bits.bit(p[0]) {
            return true;
        }
    }
}

/// A number of two or more.
fn large(bits: &mut Likely<'_>, p: &[u8; 11]) -> i32 {
    if !bits.bit(p[3]) {
        if !bits.bit(p[4]) {
            return 2;
        }
        return 3 + i32::from(bits.bit(p[5]));
    }
    let (from, more): (i32, &[u8]) = if !bits.bit(p[6]) {
        match bits.bit(p[7]) {
            false => (5, &[159]),
            true => (7, &[165, 145]),
        }
    } else if !bits.bit(p[8]) {
        match bits.bit(p[9]) {
            false => (11, &[173, 148, 140]),
            true => (19, &[176, 155, 140, 135]),
        }
    } else {
        match bits.bit(p[10]) {
            false => (35, &[180, 157, 141, 134, 130]),
            true => (67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]),
        }
    };
    from + more.iter().fold(0, |v, p| v << 1 | i32::from(bits.bit(*p)))
}

/// The first numbers of sixteen squares from those they share.
fn unshared(own: &[i32; 16]) -> [i32; 16] {
    let mut half = [0; 16];
    for n in 0..4 {
        let (a, b) = (own[n] + own[12 + n], own[4 + n] + own[8 + n]);
        let (c, d) = (own[4 + n] - own[8 + n], own[n] - own[12 + n]);
        (half[n], half[4 + n]) = (a + b, c + d);
        (half[8 + n], half[12 + n]) = (a - b, d - c);
    }
    let mut out = [0; 16];
    for (out, h) in out.chunks_mut(4).zip(half.chunks(4)) {
        let (a, b) = (h[0] + h[3] + 3, h[1] + h[2]);
        let (c, d) = (h[1] - h[2], h[0] - h[3] + 3);
        out.copy_from_slice(&[(a + b) >> 3, (c + d) >> 3, (a - b) >> 3, (d - c) >> 3]);
    }
    out
}

/// Adds what a small square lacked, from the numbers that say it in waves.
fn add(plane: &mut Plane, at: usize, own: &[i32; 16]) {
    let sine = |v: i32| (v * 35_468) >> 16;
    let cosine = |v: i32| v + ((v * 20_091) >> 16);
    let mix = |v: [i32; 4]| {
        let (a, b) = (v[0] + v[2], v[0] - v[2]);
        let (c, d) = (sine(v[1]) - cosine(v[3]), cosine(v[1]) + sine(v[3]));
        [a + d, b + c, b - c, a - d]
    };
    let mut half = [[0; 4]; 4];
    for x in 0..4 {
        let down = mix([own[x], own[4 + x], own[8 + x], own[12 + x]]);
        for y in 0..4 {
            half[y][x] = down[y];
        }
    }
    for (y, row) in half.into_iter().enumerate() {
        let at = at + y * plane.long;
        for (px, more) in plane.px[at..at + 4].iter_mut().zip(mix(row)) {
            *px = (i32::from(*px) + ((more + 4) >> 3)).clamp(0, 255) as u8;
        }
    }
}

impl Plane {
    /// Room for squares of `side` pixels, `w` by `h` of them, with a row above and pixels
    /// to the left and right of them all.
    fn new(side: usize, w: usize, h: usize) -> Self {
        let long = w * side + 32;
        let mut px = vec![127; long * (h * side + 1)];
        for row in px.chunks_mut(long).skip(1) {
            row[15] = 129;
        }
        Plane { px, long }
    }

    /// Where a pixel is.
    fn at(&self, x: usize, y: usize) -> usize {
        (y + 1) * self.long + 16 + x
    }

    /// Guesses a square of `side` pixels all at once.
    fn guess(&mut self, how: Guess, side: usize, (x, y): (usize, usize)) {
        let at = self.at(x, y);
        let above = at - self.long;
        let mut row = [0u8; 16];
        row[..side].copy_from_slice(&self.px[above..above + side]);
        let corner = i32::from(self.px[above - 1]);
        let mut sum = 0;
        let mut count = 0;
        if y > 0 {
            sum += row[..side].iter().map(|v| u32::from(*v)).sum::<u32>();
            count += side as u32;
        }
        if x > 0 {
            let left = (0..side).map(|n| u32::from(self.px[at + n * self.long - 1]));
            sum += left.sum::<u32>();
            count += side as u32;
        }
        let even = match count {
            0 => 128,
            _ => ((sum + count / 2) / count) as u8,
        };
        for n in 0..side {
            let from = at + n * self.long;
            let left = self.px[from - 1];
            let to = &mut self.px[from..from + side];
            match how {
                Guess::Down => to.copy_from_slice(&row[..side]),
                Guess::Across => to.fill(left),
                Guess::Both => {
                    for (to, above) in to.iter_mut().zip(row) {
                        let v = i32::from(left) + i32::from(above) - corner;
                        *to = v.clamp(0, 255) as u8;
                    }
                }
                _ => to.fill(even),
            }
        }
    }

    /// Guesses a small square; `right` is what stands above and to the right of it.
    fn guess_small(&mut self, how: Guess, at: usize, right: [u8; 4]) {
        // Round it from below on the left, over the corner, to far out on the right.
        let mut e = [0u32; 13];
        for (n, e) in e.iter_mut().enumerate() {
            *e = u32::from(match n {
                0..=3 => self.px[at + (3 - n) * self.long - 1],
                4..=8 => self.px[at - self.long + n - 5],
                _ => right[n - 9],
            });
        }
        let two = |n: usize| (e[n] + e[n + 1]).div_ceil(2);
        let three = |n: usize| (e[n - 1] + 2 * e[n] + e[n + 1] + 2) / 4;
        // The last on a side counts twice, for there is none after it.
        let low = (e[1] + 3 * e[0] + 2) / 4;
        let out = (e[11] + 3 * e[12] + 2) / 4;
        let even = (e[..4].iter().sum::<u32>() + e[5..9].iter().sum::<u32>() + 4) / 8;
        for y in 0..4 {
            for x in 0..4 {
                let v = match how {
                    Guess::Even => even,
                    Guess::Both => (e[3 - y] + e[5 + x]).saturating_sub(e[4]).min(255),
                    Guess::Down => three(5 + x),
                    Guess::Across if y == 3 => low,
                    Guess::Across => three(3 - y),
                    Guess::LeftDown if x + y == 6 => out,
                    Guess::LeftDown => three(6 + x + y),
                    Guess::RightDown => three(4 + x - y),
                    Guess::DownRight => match (2 * x + 1).checked_sub(y) {
                        // On the lines between two rows further down it is as those above.
                        None => three(4 - (y - 2 * x) + 1),
                        Some(0) => three(4),
                        Some(n) if n % 2 == 1 => two(4 + n / 2),
                        Some(n) => three(4 + n / 2),
                    },
                    Guess::DownLeft => match (x, y) {
                        (3, 2) => three(10),
                        (3, 3) => three(11),
                        _ if y % 2 == 0 => two(5 + x + y / 2),
                        _ => three(6 + x + y / 2),
                    },
                    Guess::AcrossDown => match (2 * y + 1).checked_sub(x) {
                        None => three(4 + (x - 2 * y) - 1),
                        Some(0) => three(4),
                        Some(n) if n % 2 == 1 => two(3 - n / 2),
                        Some(n) => three(4 - n / 2),
                    },
                    Guess::AcrossUp => match x + 2 * y {
                        n @ 0..=4 if n % 2 == 0 => two(2 - n / 2),
                        n @ 0..=3 => three(2 - n / 2),
                        5 => low,
                        _ => e[0],
                    },
                };
                self.px[at + y * self.long + x] = v as u8;
            }
        }
    }
}

/// How the edges of a square are smoothed.
#[derive(Clone, Copy)]
struct Smooth {
    /// As much as the two sides may differ, and those beside each other on one side.
    edge: i32,
    inner: i32,
    /// Where they differ more than this, only the nearest are changed.
    rough: i32,
}

fn signed(v: u8) -> i32 {
    i32::from(v) - 128
}

fn part(v: i32) -> i32 {
    v.clamp(-128, 127)
}

fn pixel(v: i32) -> u8 {
    (part(v) + 128) as u8
}

impl Plane {
    fn differ(&self, a: usize, b: usize) -> i32 {
        i32::from(self.px[a].abs_diff(self.px[b]))
    }

    /// Brings the two at an edge closer; `outer` counts those beyond them too.
    fn nearer(&mut self, at: usize, step: usize, outer: bool) -> i32 {
        let of = |n: usize| signed(self.px[n]);
        let (p1, p0) = (of(at - 2 * step), of(at - step));
        let (q0, q1) = (of(at), of(at + step));
        let a = part(if outer { part(p1 - q1) } else { 0 } + 3 * (q0 - p0));
        let (b, a) = (part(a + 3) >> 3, part(a + 4) >> 3);
        self.px[at] = pixel(q0 - a);
        self.px[at - step] = pixel(p0 + b);
        a
    }

    fn is_smooth(&self, at: usize, step: usize, edge: i32) -> bool {
        2 * self.differ(at - step, at) + self.differ(at - 2 * step, at + step) / 2 <= edge
    }

    /// Smooths an edge `long` pixels long. `step` leads across it and `next` along it;
    /// `outer` is one between large squares.
    fn smooth(
        &mut self,
        at: usize,
        (step, next): (usize, usize),
        long: usize,
        how: Smooth,
        outer: bool,
    ) {
        for at in (0..long).map(|n| at + n * next) {
            let within = self.is_smooth(at, step, how.edge)
                && [4, 3, 2, 0].iter().enumerate().all(|(n, &from)| {
                    // Each and the one after it, on both sides.
                    let a = at + n * step;
                    let own = n == 3 || self.differ(a, a + step) <= how.inner;
                    own && (from == 0
                        || self.differ(at - from * step, at - (from - 1) * step) <= how.inner)
                });
            if !within {
                continue;
            }
            let rough = self.differ(at - 2 * step, at - step) > how.rough
                || self.differ(at + step, at) > how.rough;
            if rough {
                self.nearer(at, step, true);
                continue;
            }
            let of = |n: usize| signed(self.px[n]);
            if outer {
                let (p2, p1, p0) = (of(at - 3 * step), of(at - 2 * step), of(at - step));
                let (q0, q1, q2) = (of(at), of(at + step), of(at + 2 * step));
                let w = part(part(p1 - q1) + 3 * (q0 - p0));
                for (n, times, p, q) in [(1, 27, p0, q0), (2, 18, p1, q1), (3, 9, p2, q2)] {
                    let a = part((times * w + 63) >> 7);
                    self.px[at + (n - 1) * step] = pixel(q - a);
                    self.px[at - n * step] = pixel(p + a);
                }
            } else {
                let (p1, q1) = (of(at - 2 * step), of(at + step));
                let a = (self.nearer(at, step, false) + 1) >> 1;
                self.px[at + step] = pixel(q1 - a);
                self.px[at - 2 * step] = pixel(p1 + a);
            }
        }
    }
}

/// The light and the two colours of a picture, each colour for four pixels.
pub struct Planes {
    all: [Plane; 3],
}

/// Reads the picture in `data`, `w` by `h` pixels large.
pub fn decode(data: &[u8], w: u32, h: u32) -> Res<Vec<u32>> {
    room(w, h)?;
    let d = Data::little(data);
    let tag = u32::from(d.u16(0)?) | u32::from(d.u8(2)?) << 16;
    // Only a picture that needs no other before it.
    if tag & 1 != 0 {
        return Err(Broken);
    }
    let first = (tag >> 5) as usize;
    let rest = data.get(10..).ok_or(Broken)?;
    let mut bits = Likely::new(&rest[..first.min(rest.len())]);
    let (mut count, mut map) = (1, None);
    let head = head(&mut bits, &mut count, &mut map);
    // The numbers lie in several rows of bits, taken in turn by the rows of squares.
    let sizes = rest.get(first..).ok_or(Broken)?;
    let mut at = 3 * (count - 1);
    let mut files = Vec::with_capacity(count);
    for n in 0..count {
        let own = sizes.get(at.min(sizes.len())..).unwrap_or(&[]);
        let size = match sizes.get(3 * n..3 * n + 3) {
            Some([a, b, c]) if n + 1 < count => {
                usize::from(*a) | usize::from(*b) << 8 | usize::from(*c) << 16
            }
            _ => own.len(),
        };
        files.push(Likely::new(&own[..size.min(own.len())]));
        at += size;
    }
    let (across, down) = (w.div_ceil(16) as usize, h.div_ceil(16) as usize);
    let mut planes = Planes {
        all: [
            Plane::new(16, across, down),
            Plane::new(8, across, down),
            Plane::new(8, across, down),
        ],
    };
    let mut squares: Vec<Square> = Vec::with_capacity(across * down);
    // What was guessed above and to the left, and whether there were numbers there: four
    // for the light, two for each colour and one for what is shared.
    let mut above = vec![[Guess::Even; 4]; across];
    let mut had = vec![[false; 9]; across];
    for y in 0..down {
        let mut left = [Guess::Even; 4];
        let mut left_had = [false; 9];
        let file = &mut files[y % count];
        // A file that ends too early is not guessed at.
        if bits.at > bits.data.len() + 32 || file.at > file.data.len() + 32 {
            return Err(Broken);
        }
        for x in 0..across {
            let part = match map {
                Some(p) if head.parts => {
                    let high = bits.bit(p[0]);
                    2 * usize::from(high) + usize::from(bits.bit(p[1 + usize::from(high)]))
                }
                _ => 0,
            };
            let skipped = head.skips.is_some_and(|p| bits.bit(p));
            let mut one = guesses(&mut bits, &mut above[x], &mut left);
            one.part = part;
            let own = match skipped {
                true => {
                    // What is shared stays as it was where nothing is.
                    let kept = one.whole.is_none();
                    for had in [&mut had[x], &mut left_had] {
                        *had = [
                            false,
                            false,
                            false,
                            false,
                            false,
                            false,
                            false,
                            false,
                            had[8] && kept,
                        ];
                    }
                    None
                }
                false => read(file, &head, &one, &mut had[x], &mut left_had),
            };
            one.inside = one.whole.is_none() || own.is_some();
            let strength = head.strengths[part];
            let more = if one.whole.is_none() { head.more.1 } else { 0 };
            one.strength = (strength + head.more.0 + more).clamp(0, 63);
            planes.draw(&one, own.as_ref(), (x, y), across);
            squares.push(one);
        }
    }
    planes.smooth(&squares, &head, across);
    Ok(planes.pixels(w as usize, h as usize))
}

/// How a square and those in it are guessed.
fn guesses(bits: &mut Likely<'_>, above: &mut [Guess; 4], left: &mut [Guess; 4]) -> Square {
    let mut small = [Guess::Even; 16];
    let whole = bits.bit(145).then(|| match bits.bit(156) {
        false if bits.bit(163) => Guess::Down,
        false => Guess::Even,
        true if bits.bit(128) => Guess::Both,
        true => Guess::Across,
    });
    match whole {
        Some(whole) => {
            (*above, *left) = ([whole; 4], [whole; 4]);
        }
        None => {
            for (n, small) in small.iter_mut().enumerate() {
                let (x, y) = (n % 4, n / 4);
                let p = &SMALL[above[x] as usize][left[y] as usize];
                *small = small_guess(bits, p);
                (above[x], left[y]) = (*small, *small);
            }
        }
    }
    let colour = match bits.bit(142) {
        false => Guess::Even,
        true if !bits.bit(114) => Guess::Down,
        true if bits.bit(183) => Guess::Both,
        true => Guess::Across,
    };
    Square {
        part: 0,
        whole,
        small,
        colour,
        strength: 0,
        inside: false,
    }
}

/// The numbers of all the small squares in one: sixteen of light and four of each colour.
/// `None` when all are zero.
fn read(
    file: &mut Likely<'_>,
    head: &Head,
    one: &Square,
    above: &mut [bool; 9],
    left: &mut [bool; 9],
) -> Option<[[i32; 16]; 24]> {
    let scale = &head.scales[one.part];
    let mut all = [[0; 16]; 24];
    let mut any = false;
    let (mut from, mut kind) = (0, 3);
    if one.whole.is_some() {
        let mut shared = [0; 16];
        let around = usize::from(above[8]) + usize::from(left[8]);
        let some = numbers(file, &head.steps[1], around, 0, scale.shared, &mut shared);
        (above[8], left[8]) = (some, some);
        any |= some;
        for (own, first) in all.iter_mut().zip(unshared(&shared)) {
            own[0] = first;
        }
        (from, kind) = (1, 0);
    }
    for (n, own) in all.iter_mut().enumerate() {
        let (a, l, kind, from, scale) = match n {
            0..16 => (n % 4, n / 4, kind, from, scale.light),
            _ => {
                let (first, n) = (4 + (n - 16) / 4 * 2, n % 4);
                (first + n % 2, first + n / 2, 2, 0, scale.colour)
            }
        };
        let around = usize::from(above[a]) + usize::from(left[l]);
        let some = numbers(file, &head.steps[kind], around, from, scale, own);
        (above[a], left[l]) = (some, some);
        any |= some;
    }
    any.then_some(all)
}

impl Planes {
    fn draw(
        &mut self,
        one: &Square,
        own: Option<&[[i32; 16]; 24]>,
        (x, y): (usize, usize),
        across: usize,
    ) {
        let some = |own: &[i32; 16]| own.iter().any(|v| *v != 0);
        let light = &mut self.all[0];
        let at = light.at(16 * x, 16 * y);
        match one.whole {
            Some(how) => {
                light.guess(how, 16, (16 * x, 16 * y));
                for (n, own) in own.iter().flat_map(|o| o[..16].iter()).enumerate() {
                    if some(own) {
                        add(light, at + n / 4 * 4 * light.long + n % 4 * 4, own);
                    }
                }
            }
            None => {
                // The last to the right have none beside them there but at the top.
                let top = at - light.long;
                let mut right = [0; 4];
                right.copy_from_slice(&light.px[top + 16..top + 20]);
                if y > 0 && x + 1 == across {
                    right = [light.px[top + 15]; 4];
                }
                for n in 0..16 {
                    let at = at + n / 4 * 4 * light.long + n % 4 * 4;
                    let mut beside = right;
                    if n % 4 < 3 {
                        let above = at - light.long + 4;
                        beside.copy_from_slice(&light.px[above..above + 4]);
                    }
                    light.guess_small(one.small[n], at, beside);
                    if let Some(own) = own.map(|o| &o[n]).filter(|o| some(o)) {
                        add(light, at, own);
                    }
                }
            }
        }
        for (k, plane) in self.all[1..].iter_mut().enumerate() {
            plane.guess(one.colour, 8, (8 * x, 8 * y));
            let at = plane.at(8 * x, 8 * y);
            let own = own.iter().flat_map(|o| o[16 + 4 * k..20 + 4 * k].iter());
            for (n, own) in own.enumerate() {
                if some(own) {
                    add(plane, at + n / 2 * 4 * plane.long + n % 2 * 4, own);
                }
            }
        }
    }

    /// Smooths the edges between the squares, after all are drawn.
    fn smooth(&mut self, squares: &[Square], head: &Head, across: usize) {
        for (n, one) in squares.iter().enumerate().filter(|(_, s)| s.strength > 0) {
            let (x, y) = (n % across, n / across);
            let mut inner = one.strength;
            if head.sharp > 0 {
                inner >>= if head.sharp > 4 { 2 } else { 1 };
                inner = inner.min(9 - head.sharp);
            }
            let inner = inner.max(1);
            let within = Smooth {
                edge: 2 * one.strength + inner,
                inner,
                rough: i32::from(one.strength >= 15) + i32::from(one.strength >= 40),
            };
            let between = Smooth {
                edge: within.edge + 4,
                ..within
            };
            for (k, plane) in self.all.iter_mut().enumerate() {
                let side = if k == 0 { 16 } else { 8 };
                if k > 0 && head.simple {
                    break;
                }
                let at = plane.at(side * x, side * y);
                let long = plane.long;
                // First the edges that go down, then those across.
                for (edges, ways) in [(x > 0, (1, long)), (y > 0, (long, 1))] {
                    let mut smooth = |at: usize, how: Smooth, outer: bool| {
                        if !head.simple {
                            plane.smooth(at, ways, side, how, outer);
                            return;
                        }
                        for at in (0..side).map(|n| at + n * ways.1) {
                            if plane.is_smooth(at, ways.0, how.edge) {
                                plane.nearer(at, ways.0, true);
                            }
                        }
                    };
                    if edges {
                        smooth(at, between, true);
                    }
                    if one.inside {
                        for n in (4..side).step_by(4) {
                            smooth(at + n * ways.0, within, false);
                        }
                    }
                }
            }
        }
    }

    /// The pixels, with the colours spread softly over those they are for.
    fn pixels(&self, w: usize, h: usize) -> Vec<u32> {
        let [light, blue, red] = &self.all;
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            // The nearest row of colours counts three times the next nearest.
            let near = y / 2;
            let far = match y % 2 {
                0 => near.saturating_sub(1),
                _ => (near + 1).min(ch - 1),
            };
            let row = light.at(0, y);
            let (near, far) = (blue.at(0, near), blue.at(0, far));
            for x in 0..w {
                let own = x / 2;
                let beside = match x % 2 {
                    0 => own.saturating_sub(1),
                    _ => (own + 1).min(cw - 1),
                };
                let of = |plane: &Plane| {
                    let at = |from: usize, x: usize| i32::from(plane.px[from + x]);
                    let near = 9 * at(near, own) + 3 * at(near, beside);
                    (near + 3 * at(far, own) + at(far, beside) + 8) >> 4
                };
                let (l, u, v) = (i32::from(light.px[row + x]), of(blue), of(red));
                out.push(coloured(l, u, v));
            }
        }
        out
    }
}

/// A pixel from its light, blue and red (ITU-R BT.601, where light goes from 16 to 235).
fn coloured(y: i32, u: i32, v: i32) -> u32 {
    let times = |v: i32, by: i32| (v * by) >> 8;
    let y = times(y, 19_077);
    let part = |v: i32| (v >> 6).clamp(0, 255) as u32;
    let r = part(y + times(v, 26_149) - 14_234);
    let g = part(y - times(u, 6_419) - times(v, 13_320) + 8_708);
    let b = part(y + times(u, 33_050) - 17_685);
    0xff00_0000 | r << 16 | g << 8 | b
}
