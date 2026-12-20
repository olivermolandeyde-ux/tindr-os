// SPDX-License-Identifier: Apache-2.0
//! Deterministic integer tone generation.
//!
//! A 32-bit phase accumulator drives a quarter-wave fixed-point sine built
//! from Bhaskara I's parabola approximation. No tables and no floating point:
//! the host and the guest compute the exact same samples.

/// Sine of a full-cycle phase, in Q15 (`-32767..=32767`).
///
/// `phase` wraps over the whole 32-bit range: 0 is zero, `0x4000_0000` is the
/// positive peak, `0x8000_0000` is zero and `0xC000_0000` is the negative
/// peak. Bhaskara I's approximation has a worst-case error below 0.2 %.
pub fn sine_q15(phase: u32) -> i32 {
    let negative = phase >= 0x8000_0000;
    let folded = if negative {
        phase.wrapping_neg()
    } else {
        phase
    };
    // Fold the first half wave to a 0..32768 ramp.
    let t = u64::from(folded >> 16);
    let product = t * (32_768 - t);
    // sin(pi * t / 32768) = 16 p / (5 * 32768^2 - 4 p), p = t * (32768 - t).
    let numerator = 16 * product * 32_767;
    let denominator = 5 * 32_768u64 * 32_768 - 4 * product;
    let magnitude = (numerator / denominator) as i32;
    if negative { -magnitude } else { magnitude }
}

/// A fixed-frequency tone with a phase accumulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tone {
    phase: u32,
    step: u32,
    amplitude: i16,
}

impl Tone {
    /// Creates a tone of `hz` at `rate` Hz with peak amplitude `amplitude`
    /// (clamped to the non-negative 16-bit range).
    pub fn new(hz: u32, rate: u32, amplitude: i16) -> Self {
        let amplitude = amplitude.max(0);
        let step = if rate == 0 {
            0
        } else {
            (((u64::from(hz) << 32) + u64::from(rate) / 2) / u64::from(rate)) as u32
        };
        Self {
            phase: 0,
            step,
            amplitude,
        }
    }

    /// Current phase step per sample.
    pub fn step(&self) -> u32 {
        self.step
    }

    /// Peak amplitude of this tone.
    pub fn amplitude(&self) -> i16 {
        self.amplitude
    }

    /// Restarts the tone at phase zero.
    pub fn reset(&mut self) {
        self.phase = 0;
    }

    /// Returns the next mono sample and advances the phase.
    pub fn next_sample(&mut self) -> i16 {
        let value = (sine_q15(self.phase) * i32::from(self.amplitude)) >> 15;
        self.phase = self.phase.wrapping_add(self.step);
        value as i16
    }

    /// Fills `out` with interleaved stereo frames of this tone.
    pub fn fill_stereo(&mut self, out: &mut [i16]) {
        for frame in out.as_chunks_mut::<2>().0 {
            let sample = self.next_sample();
            frame[0] = sample;
            frame[1] = sample;
        }
    }
}
