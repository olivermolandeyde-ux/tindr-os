// SPDX-License-Identifier: Apache-2.0
//! Audio core for ZELQA: PCM format, deterministic tone generation and a
//! bounded low-latency mixer.
//!
//! The output format is 48 kHz, 16-bit signed, interleaved stereo. Streams
//! carry a bounded queue (two periods by default), a fixed-point left/right
//! gain and a `finish` mark. [`Mixer::mix_period`] mixes any number of streams
//! into one block, sums in 32-bit, saturates to 16-bit and counts underruns.
//! No `unsafe` code and no floating point, so host and guest produce the same
//! samples.

#![no_std]

extern crate alloc;

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

pub mod mixer;
pub mod shm;
pub mod signal;
pub mod wav;

/// Output sample rate of the ZELQA audio path, in Hz.
pub const SAMPLE_RATE: u32 = 48_000;
/// Number of interleaved channels on the output path.
pub const CHANNELS: usize = 2;
/// One mixer period: 240 frames at 48 kHz is 5 ms.
pub const PERIOD_FRAMES: usize = 240;
/// Default stream queue capacity: two periods (10 ms).
pub const DEFAULT_CAPACITY_FRAMES: usize = PERIOD_FRAMES * 2;

/// Interleaved stereo samples, as stored in stream queues.
pub type Stereo = [i16];

/// Turns mono samples into interleaved stereo by copying each sample to both
/// channels. Returns the number of stereo samples written (always even).
pub fn mono_to_stereo(input: &[i16], out: &mut [i16]) -> usize {
    let frames = input.len().min(out.len() / 2);
    for (i, &sample) in input.iter().take(frames).enumerate() {
        out[i * 2] = sample;
        out[i * 2 + 1] = sample;
    }
    frames * 2
}

/// Mixes interleaved stereo down to mono by averaging the two channels with
/// rounding toward zero. Returns the number of mono samples written.
pub fn stereo_to_mono(input: &[i16], out: &mut [i16]) -> usize {
    let frames = (input.len() / 2).min(out.len());
    for i in 0..frames {
        let sum = i32::from(input[i * 2]) + i32::from(input[i * 2 + 1]);
        out[i] = (sum / 2) as i16;
    }
    frames
}

/// Clamps a 32-bit mixer sum to the 16-bit sample range.
#[inline]
pub fn saturate_i16(value: i32) -> i16 {
    if value > i32::from(i16::MAX) {
        i16::MAX
    } else if value < i32::from(i16::MIN) {
        i16::MIN
    } else {
        value as i16
    }
}
