// SPDX-License-Identifier: Apache-2.0
//! The few functions on real numbers the drawing needs. They use only plus, minus, times
//! and divide, so that every machine gets the same bits.

pub(crate) const PI: f64 = core::f64::consts::PI;

pub(crate) fn floor(x: f64) -> f64 {
    let whole = x as i64 as f64;
    if whole > x { whole - 1.0 } else { whole }
}

pub(crate) fn sqrt(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    // Half the exponent is a guess within a factor of two; Newton does the rest.
    let mut y = f64::from_bits((x.to_bits() >> 1) + (1023 << 51));
    for _ in 0..5 {
        y = 0.5 * (y + x / y);
    }
    y
}

pub(crate) fn sin(x: f64) -> f64 {
    let turns = floor(x / (2.0 * PI) + 0.5);
    let mut x = x - turns * 2.0 * PI;
    // Into the quarter around zero, where the series is short.
    if x > PI / 2.0 {
        x = PI - x;
    } else if x < -PI / 2.0 {
        x = -PI - x;
    }
    let s = x * x;
    let tail = 1.0 / 362_880.0 - s / 39_916_800.0 + s * s / 6_227_020_800.0;
    x * (1.0 - s * (1.0 / 6.0 - s * (1.0 / 120.0 - s * (1.0 / 5040.0 - s * tail))))
}

pub(crate) fn cos(x: f64) -> f64 {
    sin(x + PI / 2.0)
}

/// The angle of (`x`, `y`) in turns, from 0 up to 1, clockwise from three o'clock on a
/// screen where y goes down.
pub(crate) fn turn(x: f64, y: f64) -> f64 {
    let (ax, ay) = (x.abs(), y.abs());
    if ax + ay == 0.0 {
        return 0.0;
    }
    // atan of a number up to one, first brought below tan(15 degrees).
    let t = ax.min(ay) / ax.max(ay);
    let root3 = 1.732_050_807_568_877_2;
    let (t, more) = if t > 0.267_949_192_431_122_7 {
        ((t * root3 - 1.0) / (root3 + t), PI / 6.0)
    } else {
        (t, 0.0)
    };
    let s = t * t;
    let series = 1.0 - s * (1.0 / 3.0 - s * (0.2 - s * (1.0 / 7.0 - s * (1.0 / 9.0 - s / 11.0))));
    let mut a = t * series + more;
    if ay > ax {
        a = PI / 2.0 - a;
    }
    if x < 0.0 {
        a = PI - a;
    }
    if y < 0.0 {
        a = 2.0 * PI - a;
    }
    let turn = a / (2.0 * PI);
    if turn >= 1.0 { 0.0 } else { turn }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_agree_with_the_real_ones() {
        for i in -2000..2000 {
            let x = f64::from(i) * 0.0137;
            assert!((sin(x) - x.sin()).abs() < 1e-7, "sin {x}");
            assert!((cos(x) - x.cos()).abs() < 1e-7, "cos {x}");
            assert_eq!(floor(x), x.floor());
            let y = x.abs() * 731.0;
            assert!((sqrt(y) - y.sqrt()).abs() <= y.sqrt() * 1e-12, "sqrt {y}");
            let (px, py) = (x.cos(), x.sin());
            let real = py.atan2(px).rem_euclid(2.0 * PI) / (2.0 * PI);
            let off = (turn(px, py) - real).abs();
            assert!(off < 1e-6 || off > 1.0 - 1e-6, "turn {x}: {off}");
        }
        assert_eq!(turn(0.0, 0.0), 0.0);
    }
}
