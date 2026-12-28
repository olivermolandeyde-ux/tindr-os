// SPDX-License-Identifier: Apache-2.0
//! The functions of numbers that CSS has (CSS Values 4, 10): roots, powers, angles, and
//! rounding. A number that is infinite is one too large for any screen.

use core::f32::consts::{LN_2, PI};

/// What `infinity` is here: wider than anything that is shown.
pub(super) const ENDLESS: f32 = 1.0e6;

pub(super) fn floor(v: f32) -> f32 {
    if !v.is_finite() || v.abs() >= 8_388_608.0 {
        return v;
    }
    let cut = v as i32 as f32;
    if cut > v { cut - 1.0 } else { cut }
}

pub(super) fn root(v: f32) -> f32 {
    if v <= 0.0 || !v.is_finite() {
        return 0.0;
    }
    // Half the exponent is a guess that a few steps make exact.
    let mut guess = f32::from_bits((v.to_bits() >> 1) + 0x1fbd_1df5);
    for _ in 0..4 {
        guess = (guess + v / guess) / 2.0;
    }
    guess
}

/// e to the power of `v`.
pub(super) fn exp(v: f32) -> f32 {
    if v > 88.0 {
        return ENDLESS;
    }
    if v < -80.0 {
        return 0.0;
    }
    let whole = floor(v / LN_2 + 0.5);
    let x = v - whole * LN_2;
    let mut sum = 1.0;
    for n in (1..=8).rev() {
        sum = 1.0 + x * sum / n as f32;
    }
    sum * f32::from_bits(((whole as i32 + 127) as u32) << 23)
}

/// The natural logarithm.
pub(super) fn log(v: f32) -> f32 {
    if v <= 0.0 {
        return -ENDLESS;
    }
    let bits = v.to_bits();
    let mut power = (bits >> 23) as i32 - 127;
    let mut part = f32::from_bits(bits & 0x007f_ffff | 0x3f80_0000);
    if part > core::f32::consts::SQRT_2 {
        part /= 2.0;
        power += 1;
    }
    let x = (part - 1.0) / (part + 1.0);
    let y = x * x;
    let series = 1.0 + y * (1.0 / 3.0 + y * (1.0 / 5.0 + y * (1.0 / 7.0 + y / 9.0)));
    2.0 * x * series + power as f32 * LN_2
}

pub(super) fn power(base: f32, by: f32) -> f32 {
    let whole = floor(by) == by && by.abs() < 64.0;
    if whole {
        let mut out = 1.0;
        for _ in 0..by.abs() as i32 {
            out *= base;
        }
        return if by < 0.0 { 1.0 / out } else { out };
    }
    exp(by * log(base))
}

/// The angle whose tangent is `y / x`, in degrees.
pub(super) fn angle_of(y: f32, x: f32) -> f32 {
    if x == 0.0 && y == 0.0 {
        return 0.0;
    }
    let turned = y.abs() > x.abs();
    let slope = if turned { x / y } else { y / x };
    // The series is short near zero: from an eighth of a turn it goes by the angle there.
    let near = |v: f32| {
        let s = v * v;
        v * (1.0 - s * (1.0 / 3.0 - s * (1.0 / 5.0 - s * (1.0 / 7.0 - s * (1.0 / 9.0 - s / 11.0)))))
    };
    let small = slope.abs();
    let made = match small > 0.414_213_57 {
        true => PI / 4.0 + near((small - 1.0) / (small + 1.0)),
        false => near(small),
    };
    let made = if slope < 0.0 { -made } else { made };
    let made = match (turned, x < 0.0) {
        (true, _) => (if y > 0.0 { PI / 2.0 } else { -PI / 2.0 }) - made,
        (false, false) => made,
        (false, true) => made + if y < 0.0 { -PI } else { PI },
    };
    made * 180.0 / PI
}

/// `v` to a whole number of `step`, as `how` says.
pub(super) fn rounded(how: &str, v: f32, step: f32) -> f32 {
    if step == 0.0 {
        return v;
    }
    let step = step.abs();
    let below = floor(v / step) * step;
    let above = if below == v { v } else { below + step };
    match how {
        "up" => above,
        "down" => below,
        "to-zero" if v < 0.0 => above,
        "to-zero" => below,
        _ if v - below < above - v => below,
        _ => above,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_are_as_those_of_the_machine() {
        let near = |a: f32, b: f32| assert!((a - b).abs() <= 1e-4 * b.abs().max(1.0), "{a} {b}");
        for n in 1..200 {
            let v = n as f32 / 13.0;
            near(root(v), v.sqrt());
            near(root(v * 1e6), (v * 1e6).sqrt());
            near(log(v), v.ln());
            near(exp(v / 2.0), (v / 2.0).exp());
            near(exp(-v), (-v).exp());
            near(power(v, 1.7), v.powf(1.7));
            near(power(v, -2.0), v.powi(-2));
            near(floor(-v), (-v).floor());
        }
        for d in -180..180 {
            let (sin, cos) = (d as f32).to_radians().sin_cos();
            near(
                angle_of(sin * 3.0, cos * 3.0),
                (sin * 3.0).atan2(cos * 3.0).to_degrees(),
            );
        }
        assert_eq!(rounded("nearest", 7.5, 5.0), 10.0);
        assert_eq!(rounded("down", -7.0, 5.0), -10.0);
        assert_eq!(rounded("to-zero", -7.0, 5.0), -5.0);
        assert_eq!(rounded("up", 10.0, 5.0), 10.0);
    }
}
