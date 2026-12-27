// SPDX-License-Identifier: Apache-2.0
//! The functions of `Math`, which there are none of without a system below. They are
//! worked out from series on a narrow range, with the rest of the range led back to it.

use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, LN_2, PI};

pub fn trunc(v: f64) -> f64 {
    let power = ((v.to_bits() >> 52) & 0x7ff) as i32 - 1023;
    if power >= 52 {
        return v;
    }
    if power < 0 {
        return 0.0_f64.copysign(v);
    }
    f64::from_bits(v.to_bits() & !((1u64 << (52 - power)) - 1))
}

pub fn floor(v: f64) -> f64 {
    let t = trunc(v);
    if t > v { t - 1.0 } else { t }
}

pub fn ceil(v: f64) -> f64 {
    -floor(-v)
}

/// Halves go up, as in JavaScript.
pub fn round(v: f64) -> f64 {
    if v.is_nan() || v.abs() >= 4_503_599_627_370_496.0 {
        return v;
    }
    let f = floor(v);
    let r = if v - f >= 0.5 { f + 1.0 } else { f };
    r.copysign(v)
}

pub fn sqrt(v: f64) -> f64 {
    if v == 0.0 || v.is_nan() || v == f64::INFINITY {
        return v;
    }
    if v < 0.0 {
        return f64::NAN;
    }
    let (m, e) = parts(v);
    // An even power, and room for all the digits of the root and some to round by.
    let odd = e & 1;
    let wide = u128::from((m * 9_007_199_254_740_992.0) as u64) << (55 + odd);
    let e = (e - odd) / 2;
    // From a near guess, a few rounds make it whole.
    let mut root = {
        let guess = f64::from_bits((v.to_bits() >> 1) + 0x1ff7_a3be_a91d_9b1b);
        let mut g = guess;
        for _ in 0..4 {
            g = 0.5 * (g + v / g);
        }
        (g / scale(1.0, e) * scale(1.0, 54)) as u128
    };
    while root * root > wide {
        root -= 1;
    }
    while (root + 1) * (root + 1) <= wide {
        root += 1;
    }
    let sticky = u128::from(root * root != wide);
    let all = (root << 1 | sticky) as u64;
    // 55 digits and one that tells of more: made 53, halves to even.
    let drop = 64 - all.leading_zeros() - 53;
    let kept = all >> drop;
    let rest = all & ((1 << drop) - 1);
    let half = 1u64 << (drop - 1);
    let kept = kept + u64::from(rest > half || (rest == half && kept & 1 == 1));
    scale(kept as f64, e - 55 + drop as i32)
}

/// `v` as something from a half up to 1, and a power of two.
fn parts(v: f64) -> (f64, i32) {
    let bits = v.to_bits();
    let e = ((bits >> 52) & 0x7ff) as i32;
    if e == 0 {
        let (m, e) = parts(v * 18_014_398_509_481_984.0);
        return (m, e - 54);
    }
    (
        f64::from_bits(bits & !(0x7ff << 52) | (1022 << 52)),
        e - 1022,
    )
}

/// `v` times two to the power `e`.
pub fn scale(mut v: f64, mut e: i32) -> f64 {
    let two = |e: i32| f64::from_bits(((e + 1023) as u64) << 52);
    while e > 1023 {
        v *= two(1023);
        e -= 1023;
        if v.is_infinite() {
            return v;
        }
    }
    while e < -1022 {
        v *= two(-969);
        e += 969;
        if v == 0.0 {
            return v;
        }
    }
    v * two(e)
}

// Sums and products with what they lose.

#[derive(Clone, Copy)]
struct Two(f64, f64);

fn sum(a: f64, b: f64) -> Two {
    let s = a + b;
    let t = s - a;
    Two(s, (a - (s - t)) + (b - t))
}

fn split(a: f64) -> (f64, f64) {
    let c = 134_217_729.0 * a;
    let h = c - (c - a);
    (h, a - h)
}

fn product(a: f64, b: f64) -> Two {
    let p = a * b;
    let ((ah, al), (bh, bl)) = (split(a), split(b));
    Two(p, ((ah * bh - p) + ah * bl + al * bh) + al * bl)
}

impl Two {
    fn add(self, o: Two) -> Two {
        let s = sum(self.0, o.0);
        sum(s.0, s.1 + self.1 + o.1)
    }
    fn mul(self, o: Two) -> Two {
        let p = product(self.0, o.0);
        sum(p.0, p.1 + self.0 * o.1 + self.1 * o.0)
    }
    fn div(self, o: Two) -> Two {
        let q = self.0 / o.0;
        let r = self.add(o.mul(Two(-q, 0.0)));
        let q2 = r.0 / o.0;
        let r = r.add(o.mul(Two(-q2, 0.0)));
        let s = sum(q, q2);
        sum(s.0, s.1 + r.0 / o.0)
    }
}

const LN2: Two = Two(LN_2, 2.319_046_813_846_299_6e-17);

/// The logarithm of a finite number above 0, with twice the digits.
fn ln_two(v: f64) -> Two {
    let (mut m, mut e) = parts(v);
    if m < core::f64::consts::FRAC_1_SQRT_2 {
        m *= 2.0;
        e -= 1;
    }
    let s = sum(m, -1.0).div(sum(m, 1.0));
    let q = s.mul(s);
    // 2 (s + s³/3 + s⁵/5 …)
    let mut n = 41.0;
    let mut all = Two(1.0, 0.0).div(Two(n, 0.0));
    while n > 1.0 {
        n -= 2.0;
        all = all.mul(q).add(Two(1.0, 0.0).div(Two(n, 0.0)));
    }
    let all = all.mul(s);
    let e = f64::from(e);
    LN2.mul(Two(e, 0.0)).add(Two(all.0 * 2.0, all.1 * 2.0))
}

/// e to a power given with twice the digits.
fn exp_two(v: Two) -> f64 {
    if v.0.is_nan() {
        return v.0;
    }
    if v.0 > 709.8 {
        return f64::INFINITY;
    }
    if v.0 < -745.2 {
        return 0.0;
    }
    let k = round(v.0 / LN_2);
    let r = v.add(LN2.mul(Two(-k, 0.0)));
    // A small part of it, squared back.
    let r = Two(r.0 / 32.0, r.1 / 32.0);
    let mut all = Two(1.0, 0.0);
    let mut n = 12.0;
    while n >= 1.0 {
        all = all.mul(r).div(Two(n, 0.0)).add(Two(1.0, 0.0));
        n -= 1.0;
    }
    for _ in 0..5 {
        all = all.mul(all);
    }
    scale(all.0, k as i32)
}

pub fn exp(v: f64) -> f64 {
    exp_two(Two(v, 0.0))
}

pub fn expm1(v: f64) -> f64 {
    if v.abs() > 0.3 {
        return exp(v) - 1.0;
    }
    if v == 0.0 {
        return v;
    }
    let mut all = 1.0;
    let mut n = 16.0;
    while n > 1.0 {
        all = 1.0 + all * v / n;
        n -= 1.0;
    }
    all * v
}

pub fn ln(v: f64) -> f64 {
    if v == 0.0 {
        return f64::NEG_INFINITY;
    }
    if v < 0.0 || v.is_nan() {
        return f64::NAN;
    }
    if v.is_infinite() {
        return v;
    }
    ln_two(v).0
}

pub fn ln_1p(v: f64) -> f64 {
    if v.abs() > 1e-5 || v.is_nan() {
        let s = sum(1.0, v);
        if s.0 <= 0.0 || s.0.is_infinite() || s.0.is_nan() {
            return ln(s.0);
        }
        return ln_two(s.0).0 + s.1 / s.0;
    }
    v - v * v / 2.0 + v * v * v / 3.0
}

fn log_to(v: f64, base: Two) -> f64 {
    let whole = ln(v);
    if !whole.is_finite() {
        return whole;
    }
    ln_two(v).div(base).0
}

pub fn log2(v: f64) -> f64 {
    log_to(v, LN2)
}

pub fn log10(v: f64) -> f64 {
    log_to(v, ln_two(10.0))
}

fn is_odd(v: f64) -> bool {
    v.abs() < 9_007_199_254_740_992.0 && trunc(v) == v && (v as i64) & 1 == 1
}

pub fn pow(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        return 1.0;
    }
    if b.is_nan() || a.is_nan() {
        return f64::NAN;
    }
    if b.is_infinite() {
        let size = a.abs();
        return match (size == 1.0, (size > 1.0) == (b > 0.0)) {
            (true, _) => f64::NAN,
            (_, true) => f64::INFINITY,
            _ => 0.0,
        };
    }
    let odd = is_odd(b);
    if a == 0.0 || a.is_infinite() {
        let large = a.is_infinite() == (b > 0.0);
        let v = if large { f64::INFINITY } else { 0.0 };
        return if odd { v.copysign(a) } else { v };
    }
    if a < 0.0 && trunc(b) != b {
        return f64::NAN;
    }
    if b == 1.0 {
        return a;
    }
    if b == 2.0 {
        return a * a;
    }
    if b == 0.5 {
        return sqrt(a);
    }
    if a.abs() == 1.0 {
        return if odd { a } else { 1.0 };
    }
    let e = ln_two(a.abs()).mul(Two(b, 0.0));
    let v = exp_two(e);
    if a < 0.0 && odd { -v } else { v }
}

/// How many quarters of a turn `v` is, by four, and what is left.
fn quarter(v: f64) -> (i32, Two) {
    const A: f64 = FRAC_PI_2;
    const B: f64 = 6.123_233_995_736_766e-17;
    const C: f64 = -1.497_384_904_859_169_8e-33;
    if v.abs() <= FRAC_PI_4 {
        return (0, Two(v, 0.0));
    }
    let v = if v.abs() > 1e15 {
        v % (PI * 1_048_576.0)
    } else {
        v
    };
    let k = round(v / A);
    let r = Two(v, 0.0)
        .add(product(-k, A))
        .add(product(-k, B))
        .add(Two(-k * C, 0.0));
    ((k % 4.0) as i32 & 3, r)
}

fn sin_near(v: Two) -> f64 {
    let q = v.0 * v.0;
    let mut all = 0.0;
    for n in [19.0, 17.0, 15.0, 13.0, 11.0, 9.0, 7.0, 5.0, 3.0] {
        all = (1.0 + all) * -q / (n * (n - 1.0));
    }
    v.0 + (v.0 * all + v.1 * (1.0 - q / 2.0))
}

fn cos_near(v: Two) -> f64 {
    let q = v.0 * v.0;
    let mut all = 0.0;
    for n in [20.0, 18.0, 16.0, 14.0, 12.0, 10.0, 8.0, 6.0, 4.0] {
        all = (1.0 + all) * -q / (n * (n - 1.0));
    }
    let half = q / 2.0;
    let first = 1.0 - half;
    first + ((1.0 - first - half) - half * all - v.0 * v.1)
}

pub fn sin(v: f64) -> f64 {
    if !v.is_finite() {
        return f64::NAN;
    }
    if v == 0.0 {
        return v;
    }
    let (k, r) = quarter(v);
    match k {
        0 => sin_near(r),
        1 => cos_near(r),
        2 => -sin_near(r),
        _ => -cos_near(r),
    }
}

pub fn cos(v: f64) -> f64 {
    if !v.is_finite() {
        return f64::NAN;
    }
    let (k, r) = quarter(v);
    match k {
        0 => cos_near(r),
        1 => -sin_near(r),
        2 => -cos_near(r),
        _ => sin_near(r),
    }
}

pub fn tan(v: f64) -> f64 {
    if v == 0.0 {
        return v;
    }
    sin(v) / cos(v)
}

pub fn atan(v: f64) -> f64 {
    if v.is_nan() || v == 0.0 {
        return v;
    }
    if v.abs() > 1.0 {
        let near = atan_two(Two(1.0, 0.0).div(Two(v.abs(), 0.0)));
        let v2 = Two(FRAC_PI_2, 6.123_233_995_736_766e-17).add(Two(-near.0, -near.1));
        return (v2.0).copysign(v);
    }
    atan_two(Two(v.abs(), 0.0)).0.copysign(v)
}

/// Of something from 0 to 1.
fn atan_two(v: Two) -> Two {
    // atan(v) = 2 atan(v / (1 + √(1 + v²))), done until it is small.
    let mut v = v;
    let mut times = 1.0;
    while v.0 > 0.1 {
        let s = v.mul(v).add(Two(1.0, 0.0));
        let r = sqrt(s.0);
        let left = s.add(product(-r, r));
        let root = sum(r, left.0 / (2.0 * r));
        v = v.div(root.add(Two(1.0, 0.0)));
        times *= 2.0;
    }
    let q = v.mul(v);
    let mut n = 25.0;
    let mut all = Two(1.0, 0.0).div(Two(n, 0.0));
    while n > 1.0 {
        n -= 2.0;
        let less = all.mul(q);
        all = Two(1.0, 0.0).div(Two(n, 0.0)).add(Two(-less.0, -less.1));
    }
    let all = all.mul(v);
    Two(all.0 * times, all.1 * times)
}

pub fn atan2(y: f64, x: f64) -> f64 {
    if y.is_nan() || x.is_nan() {
        return f64::NAN;
    }
    if y == 0.0 {
        return if x.is_sign_negative() {
            PI.copysign(y)
        } else {
            y
        };
    }
    if x == 0.0 {
        return FRAC_PI_2.copysign(y);
    }
    if x.is_infinite() || y.is_infinite() {
        let v = match (x.is_infinite(), y.is_infinite()) {
            (true, true) if x > 0.0 => FRAC_PI_4,
            (true, true) => 3.0 * FRAC_PI_4,
            (true, _) if x > 0.0 => 0.0,
            (true, _) => PI,
            _ => FRAC_PI_2,
        };
        return v.copysign(y);
    }
    let v = atan((y / x).abs());
    if x > 0.0 { v } else { PI - v }.copysign(y)
}

pub fn asin(v: f64) -> f64 {
    if v.abs() > 1.0 {
        return f64::NAN;
    }
    if v == 0.0 {
        return v;
    }
    atan2(v, sqrt((1.0 - v) * (1.0 + v)))
}

pub fn acos(v: f64) -> f64 {
    if v.abs() > 1.0 {
        return f64::NAN;
    }
    atan2(sqrt((1.0 - v) * (1.0 + v)), v)
}

pub fn sinh(v: f64) -> f64 {
    if v.abs() < 0.3 {
        let e = expm1(v);
        return (e + e / (e + 1.0)) / 2.0;
    }
    (exp(v) - exp(-v)) / 2.0
}

pub fn cosh(v: f64) -> f64 {
    (exp(v) + exp(-v)) / 2.0
}

pub fn tanh(v: f64) -> f64 {
    if v.abs() > 20.0 {
        return 1.0_f64.copysign(v);
    }
    if v == 0.0 {
        return v;
    }
    let e = expm1(2.0 * v);
    e / (e + 2.0)
}

pub fn asinh(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let a = v.abs();
    ln_1p(a + a * a / (1.0 + sqrt(a * a + 1.0))).copysign(v)
}

pub fn acosh(v: f64) -> f64 {
    if v < 1.0 {
        return f64::NAN;
    }
    ln(v + sqrt(v * v - 1.0))
}

pub fn atanh(v: f64) -> f64 {
    if v == 0.0 {
        return v;
    }
    ln_1p(2.0 * v / (1.0 - v)) / 2.0
}

pub fn cbrt(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let a = v.abs();
    let mut r = exp(ln(a) / 3.0);
    r = r - (r * r * r - a) / (3.0 * r * r);
    let near = round(r);
    if near * near * near == a {
        r = near;
    }
    r.copysign(v)
}

pub fn hypot(all: &[f64]) -> f64 {
    if all.iter().any(|v| v.is_infinite()) {
        return f64::INFINITY;
    }
    let most = all
        .iter()
        .fold(0.0_f64, |m, v| if v.is_nan() { *v } else { m.max(v.abs()) });
    if most == 0.0 || most.is_nan() || all.iter().any(|v| v.is_nan()) {
        return if all.iter().any(|v| v.is_nan()) {
            f64::NAN
        } else {
            most
        };
    }
    let mut total = Two(0.0, 0.0);
    for v in all {
        let v = v / most;
        total = total.add(product(v, v));
    }
    most * sqrt(total.0)
}
