// SPDX-License-Identifier: Apache-2.0
//! Whole numbers of any length, as `BigInt` has them.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;

/// The most bits of one: products of the longest still come in a second.
pub const MOST_BITS: usize = 1 << 20;

/// Parts of 32 bits, the lowest first and with no nought last, and whether it is below
/// nought.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Big {
    neg: bool,
    parts: Vec<u32>,
}

fn made(neg: bool, mut parts: Vec<u32>) -> Big {
    while parts.last() == Some(&0) {
        parts.pop();
    }
    Big {
        neg: neg && !parts.is_empty(),
        parts,
    }
}

fn order(a: &[u32], b: &[u32]) -> Ordering {
    let by_length = a.len().cmp(&b.len());
    by_length.then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

fn sum(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (long, short) = if a.len() < b.len() { (b, a) } else { (a, b) };
    let mut out = Vec::with_capacity(long.len() + 1);
    let mut over = 0;
    for (n, part) in long.iter().enumerate() {
        over += u64::from(*part) + short.get(n).map_or(0, |v| u64::from(*v));
        out.push(over as u32);
        over >>= 32;
    }
    out.push(over as u32);
    out
}

/// `a - b`, where `a` is no less than `b`.
fn less(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut lent = 0;
    let each = a.iter().enumerate().map(|(n, part)| {
        let v = i64::from(*part) - b.get(n).map_or(0, |v| i64::from(*v)) - lent;
        lent = i64::from(v < 0);
        v as u32
    });
    each.collect()
}

fn product(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = vec![0u32; a.len() + b.len()];
    for (n, x) in a.iter().enumerate() {
        let mut over = 0u64;
        for (m, y) in b.iter().enumerate() {
            over += u64::from(*x) * u64::from(*y) + u64::from(out[n + m]);
            out[n + m] = over as u32;
            over >>= 32;
        }
        out[n + b.len()] = over as u32;
    }
    out
}

#[inline]
fn by_small(a: &[u32], b: u32) -> (Vec<u32>, u32) {
    let (mut out, mut left) = (vec![0; a.len()], 0u64);
    for n in (0..a.len()).rev() {
        left = left << 32 | u64::from(a[n]);
        out[n] = (left / u64::from(b)) as u32;
        left %= u64::from(b);
    }
    (out, left as u32)
}

fn up(a: &[u32], by: usize) -> Vec<u32> {
    let (whole, bits) = (by / 32, by % 32);
    let mut out = vec![0; whole];
    let mut over = 0u64;
    for part in a {
        over |= u64::from(*part) << bits;
        out.push(over as u32);
        over >>= 32;
    }
    out.push(over as u32);
    out
}

fn down(a: &[u32], by: usize) -> Vec<u32> {
    let (whole, bits) = (by / 32, by % 32);
    let each = (whole..a.len()).map(|n| {
        let next = a.get(n + 1).map_or(0, |v| u64::from(*v));
        ((next << 32 | u64::from(a[n])) >> bits) as u32
    });
    each.collect()
}

/// The most tens that go in one part.
const TENS: u32 = 1_000_000_000;

/// How often `b` goes in `a`, and what is left: long division, two parts at a time.
fn division(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if order(a, b) == Ordering::Less {
        return (Vec::new(), a.to_vec());
    }
    if let [b] = b {
        let (out, left) = by_small(a, *b);
        return (out, vec![left]);
    }
    // Both as far up as makes the highest bit of the other one: the guesses are then at
    // most two too high.
    let by = b[b.len() - 1].leading_zeros() as usize;
    let (b, mut left) = (made(false, up(b, by)).parts, up(a, by));
    let size = b.len();
    let (high, next) = (u64::from(b[size - 1]), u64::from(b[size - 2]));
    let mut out = vec![0; left.len() - size];
    for at in (0..left.len() - size).rev() {
        let top = u64::from(left[at + size]) << 32 | u64::from(left[at + size - 1]);
        let (mut guess, mut rest) = (top / high, top % high);
        while guess >> 32 != 0 || guess * next > (rest << 32 | u64::from(left[at + size - 2])) {
            guess -= 1;
            rest += high;
            if rest >> 32 != 0 {
                break;
            }
        }
        let (mut lent, mut over) = (0i64, 0u64);
        for (n, part) in b.iter().enumerate() {
            over += guess * u64::from(*part);
            let v = i64::from(left[at + n]) - lent - i64::from(over as u32);
            left[at + n] = v as u32;
            lent = i64::from(v < 0);
            over >>= 32;
        }
        let v = i64::from(left[at + size]) - lent - over as i64;
        left[at + size] = v as u32;
        if v < 0 {
            guess -= 1;
            let mut over = 0u64;
            for (n, part) in b.iter().enumerate() {
                over += u64::from(left[at + n]) + u64::from(*part);
                left[at + n] = over as u32;
                over >>= 32;
            }
            left[at + size] = left[at + size].wrapping_add(over as u32);
        }
        out[at] = guess as u32;
    }
    (out, down(&made(false, left).parts, by))
}

impl Big {
    pub fn is_zero(&self) -> bool {
        self.parts.is_empty()
    }

    pub fn is_below(&self) -> bool {
        self.neg
    }

    /// How many bits it takes, but for which side of nought it is on.
    pub fn bits(&self) -> usize {
        let top = self.parts.last().map_or(0, |p| p.leading_zeros() as usize);
        self.parts.len() * 32 - top
    }

    pub fn minus(&self) -> Self {
        made(!self.neg, self.parts.clone())
    }

    pub fn plus(&self, by: &Self) -> Self {
        if self.neg == by.neg {
            return made(self.neg, sum(&self.parts, &by.parts));
        }
        match order(&self.parts, &by.parts) {
            Ordering::Less => made(by.neg, less(&by.parts, &self.parts)),
            _ => made(self.neg, less(&self.parts, &by.parts)),
        }
    }

    pub fn times(&self, by: &Self) -> Self {
        made(self.neg != by.neg, product(&self.parts, &by.parts))
    }

    /// How often `by` goes in it, towards nought, and what is left. `None` by nought.
    pub fn parted(&self, by: &Self) -> Option<(Self, Self)> {
        if by.is_zero() {
            return None;
        }
        let (out, left) = division(&self.parts, &by.parts);
        Some((made(self.neg != by.neg, out), made(self.neg, left)))
    }

    /// `None` when it would be longer than any may be.
    pub fn power(&self, by: &Self) -> Option<Self> {
        let one = self.parts == [1];
        if self.is_zero() || one || by.is_zero() {
            let odd = by.parts.first().is_some_and(|p| p & 1 == 1);
            return Some(match (by.is_zero(), one) {
                (true, _) => Self::from(1),
                (_, true) => made(self.neg && odd, vec![1]),
                _ => Self::default(),
            });
        }
        let times = by.small()?;
        if self.bits().saturating_sub(1).checked_mul(times)? > MOST_BITS {
            return None;
        }
        let (mut out, mut base, mut left) = (Self::from(1), self.clone(), times);
        loop {
            if left & 1 == 1 {
                out = out.times(&base);
            }
            left >>= 1;
            if left == 0 {
                return Some(out);
            }
            base = base.times(&base);
        }
    }

    /// As a count of something, if it is that.
    fn small(&self) -> Option<usize> {
        match self.parts[..] {
            [] => Some(0),
            [one] if !self.neg => Some(one as usize),
            _ => None,
        }
    }

    /// Moved up by so many bits, or down when that is below nought. `None` when it would
    /// be longer than any may be.
    pub fn moved(&self, by: &Self, back: bool) -> Option<Self> {
        let goes_down = by.neg != back;
        let far = made(false, by.parts.clone()).small();
        if goes_down {
            let far = far.unwrap_or(usize::MAX);
            if far >= self.bits() {
                let under = if self.neg { -1 } else { 0 };
                return Some(Self::from(under));
            }
            let out = made(self.neg, down(&self.parts, far));
            // Towards the lower of the two nearest.
            let lost = (0..far).any(|n| self.parts[n / 32] >> (n % 32) & 1 == 1);
            return Some(match self.neg && lost {
                true => out.plus(&Self::from(-1)),
                false => out,
            });
        }
        if self.is_zero() {
            return Some(Self::default());
        }
        let far = far.filter(|far| far.saturating_add(self.bits()) <= MOST_BITS)?;
        Some(made(self.neg, up(&self.parts, far)))
    }

    /// The part at `n` of it as written with two's complement, where all above are alike.
    fn wrapped(&self, count: usize) -> Vec<u32> {
        let mut over = true;
        let each = (0..count).map(|n| {
            let part = self.parts.get(n).copied().unwrap_or(0);
            if !self.neg {
                return part;
            }
            let (out, more) = (!part).overflowing_add(u32::from(over));
            over = more;
            out
        });
        each.collect()
    }

    fn unwrapped(parts: Vec<u32>) -> Self {
        if parts.last().is_none_or(|p| p >> 31 == 0) {
            return made(false, parts);
        }
        let all = made(false, parts.iter().map(|p| !p).collect());
        all.plus(&Self::from(1)).minus()
    }

    pub fn bit_by_bit(&self, other: &Self, f: impl Fn(u32, u32) -> u32) -> Self {
        let count = self.parts.len().max(other.parts.len()) + 1;
        let (a, b) = (self.wrapped(count), other.wrapped(count));
        Self::unwrapped(a.iter().zip(&b).map(|(a, b)| f(*a, *b)).collect())
    }

    /// The lowest bits of it, read as a number with a sign or without.
    pub fn lowest(&self, bits: usize, signed: bool) -> Self {
        if bits == 0 {
            return Self::default();
        }
        if !self.neg && self.bits() < bits {
            return self.clone();
        }
        let mut parts = self.wrapped(bits.div_ceil(32));
        let over = parts.len() * 32 - bits;
        let Some(last) = parts.last_mut() else {
            return Self::default();
        };
        if signed {
            *last = ((*last << over) as i32 >> over) as u32;
            return Self::unwrapped(parts);
        }
        *last = *last << over >> over;
        made(false, parts)
    }

    /// The lowest 64 bits, as they stand in the memory of a machine.
    pub fn low64(&self) -> u64 {
        let parts = self.wrapped(2);
        u64::from(parts[1]) << 32 | u64::from(parts[0])
    }

    /// The nearest number of the other kind.
    pub fn near(&self) -> f64 {
        let bits = self.bits();
        let over = bits.saturating_sub(64);
        let top = down(&self.parts, over);
        let part = |n: usize| top.get(n).map_or(0, |v| u64::from(*v));
        let mut high = part(1) << 32 | part(0);
        if (0..over).any(|n| self.parts[n / 32] >> (n % 32) & 1 == 1) {
            // Only whether something is under it counts, not what.
            high |= 1;
        }
        if over > 1024 {
            return if self.neg {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        let mut out = high as f64;
        for _ in 0..over {
            out *= 2.0;
        }
        if self.neg { -out } else { out }
    }

    /// Which is the greater, this or a number of the other kind. `None` for what is none.
    pub fn against(&self, v: f64) -> Option<Ordering> {
        if v.is_nan() {
            return None;
        }
        if v.is_infinite() {
            return Some(if v > 0.0 {
                Ordering::Less
            } else {
                Ordering::Greater
            });
        }
        let whole = super::math::trunc(v);
        let order = self.cmp(&Self::whole(whole)?);
        Some(order.then(whole.partial_cmp(&v)?))
    }

    /// The same number, when it is a whole one.
    pub fn whole(v: f64) -> Option<Self> {
        if !v.is_finite() || super::math::trunc(v) != v {
            return None;
        }
        let bits = v.to_bits();
        let far = (bits >> 52 & 0x7ff) as i32 - 1075;
        if v == 0.0 {
            return Some(Self::default());
        }
        let parts = bits & ((1 << 52) - 1) | 1 << 52;
        let all = made(v < 0.0, vec![parts as u32, (parts >> 32) as u32]);
        let by = Self::from(i64::from(far));
        let size = made(false, all.parts.clone()).moved(&by, false)?;
        Some(made(all.neg, size.parts))
    }

    /// Reads digits of base 2 to 36, with nothing else among them but a sign first.
    pub fn read(text: &str, base: u32) -> Option<Self> {
        let (neg, digits) = match text.as_bytes() {
            [b'-', ..] => (true, &text[1..]),
            [b'+', ..] => (false, &text[1..]),
            _ => (false, text),
        };
        if digits.is_empty() || digits.len() > MOST_BITS / 2 {
            return None;
        }
        let mut parts: Vec<u32> = Vec::new();
        if base.is_power_of_two() {
            // Each digit is some bits by itself.
            let each = base.trailing_zeros() as usize;
            parts.resize(digits.len() * each / 32 + 1, 0);
            for (n, c) in digits.chars().rev().enumerate() {
                let (at, digit) = (n * each, u64::from(c.to_digit(base)?));
                let put = digit << (at % 32);
                parts[at / 32] |= put as u32;
                if put >> 32 > 0 {
                    parts[at / 32 + 1] |= (put >> 32) as u32;
                }
            }
        } else {
            // As many digits at a time as one part holds.
            let (mut step, mut value) = (1u32, 0u32);
            for (n, c) in digits.chars().enumerate() {
                value = value * base + c.to_digit(base)?;
                step *= base;
                if step.checked_mul(base).is_some() && n + 1 < digits.len() {
                    continue;
                }
                let mut over = u64::from(value);
                for part in &mut parts {
                    over += u64::from(*part) * u64::from(step);
                    *part = over as u32;
                    over >>= 32;
                }
                if over > 0 {
                    parts.push(over as u32);
                }
                (step, value) = (1, 0);
            }
        }
        let made = made(neg, parts);
        (made.parts.len() <= MOST_BITS / 32 + 1).then_some(made)
    }

    /// Written in a base where each digit is some bits by itself.
    fn in_bits(&self, base: u32) -> String {
        let each = base.trailing_zeros() as usize;
        let count = (self.parts.len() * 32).div_ceil(each);
        let digit = |n: usize| {
            let (at, by) = (n * each / 32, n * each % 32);
            let two = [at, at + 1].map(|at| u64::from(self.parts.get(at).copied().unwrap_or(0)));
            let bits = (two[0] | two[1] << 32) >> by;
            char::from_digit(bits as u32 & (base - 1), base).unwrap_or('0')
        };
        let mut out = String::from(if self.neg { "-" } else { "" });
        out.extend((0..count).rev().map(digit).skip_while(|c| *c == '0'));
        out
    }

    pub fn written(&self, base: u32) -> String {
        if self.is_zero() {
            return "0".into();
        }
        if base.is_power_of_two() {
            return self.in_bits(base);
        }
        // As many digits at a time as one part holds.
        let (mut step, mut count) = (base, 1);
        while let Some(next) = step.checked_mul(base) {
            (step, count) = (next, count + 1);
        }
        let mut out = Vec::new();
        let mut left = self.parts.clone();
        while !left.is_empty() {
            // By a number that is known beforehand it goes much faster.
            let (rest, mut digits) = match step {
                TENS => by_small(&left, TENS),
                step => by_small(&left, step),
            };
            left = made(false, rest).parts;
            for _ in 0..count {
                if left.is_empty() && digits == 0 {
                    break;
                }
                out.push(char::from_digit(digits % base, base).unwrap_or('0'));
                digits /= base;
            }
        }
        if self.neg {
            out.push('-');
        }
        out.iter().rev().collect()
    }
}

impl From<i64> for Big {
    fn from(v: i64) -> Self {
        let size = v.unsigned_abs();
        made(v < 0, vec![size as u32, (size >> 32) as u32])
    }
}

impl From<u64> for Big {
    fn from(v: u64) -> Self {
        made(false, vec![v as u32, (v >> 32) as u32])
    }
}

impl From<i32> for Big {
    fn from(v: i32) -> Self {
        Self::from(i64::from(v))
    }
}

impl Ord for Big {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.neg, other.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => order(&self.parts, &other.parts),
            (true, true) => order(&other.parts, &self.parts),
        }
    }
}

impl PartialOrd for Big {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Big {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.written(10))
    }
}
