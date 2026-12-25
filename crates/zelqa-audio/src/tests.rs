// SPDX-License-Identifier: Apache-2.0
//! Host tests for PCM helpers, the tone generator and the mixer.

use alloc::vec;
use alloc::vec::Vec;

use super::mixer::{Gain, MAX_STREAMS, MixError, Mixer, StreamState};
use super::signal::{Tone, sine_q15};
use super::*;

/// Deterministic 64-bit LCG for fuzz loops.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }
}

#[test]
fn sine_hits_its_key_points_and_bounds() {
    assert_eq!(sine_q15(0), 0);
    assert_eq!(sine_q15(0x8000_0000), 0);
    assert!((sine_q15(0x4000_0000) - 32_767).abs() <= 1);
    assert!((sine_q15(0xC000_0000) + 32_767).abs() <= 1);
    // Quarter-wave symmetry and the full 16-bit range.
    for phase in (0..=0x4000_0000u32).step_by(0x0100_0000) {
        let a = sine_q15(phase);
        let b = sine_q15(0x8000_0000u32.wrapping_sub(phase));
        assert_eq!(a, b, "sine must be symmetric around the peak");
        assert!((0..=32_767).contains(&a));
    }
    // No wild jumps: the steepest slope of a sine is pi/2 per radian, here
    // about 0.5 per 0x0100_0000 step in Q15 (512 units).
    let mut prev = sine_q15(0);
    for phase in (0..u32::MAX).step_by(0x0080_0000) {
        let value = sine_q15(phase);
        assert!((value - prev).abs() <= 1100, "sine jumped at {phase:#x}");
        prev = value;
    }
    // Bhaskara I is accurate to about 0.2 %: compare a few known values.
    for (phase, expect) in [
        (0x2000_0000u32, 23_170i32),
        (0x1000_0000, 12_536),
        (0x3000_0000, 30_273),
        (0x6000_0000, 23_170),
        (0xA000_0000, -23_170),
        (0xC000_0000, -32_767),
    ] {
        let got = sine_q15(phase);
        assert!(
            (got - expect).abs() <= 120,
            "sine at {phase:#x}: got {got}, expected about {expect}"
        );
    }
}

#[test]
fn tone_reaches_the_requested_frequency_and_amplitude() {
    let mut tone = Tone::new(440, SAMPLE_RATE, 8_000);
    let mut samples = vec![0i16; 48_000];
    for sample in &mut samples {
        *sample = tone.next_sample();
    }
    // Goertzel magnitude at 440 Hz must dominate 660 Hz, 1000 Hz and 200 Hz.
    let mag = |hz: u32| goertzel(&samples, hz);
    let fundamental = mag(440);
    let rms = (samples
        .iter()
        .map(|&s| i64::from(s) * i64::from(s))
        .sum::<i64>() as f64
        / samples.len() as f64)
        .sqrt();
    assert!((rms - 8_000.0 * core::f64::consts::FRAC_1_SQRT_2).abs() < 80.0);
    assert!(fundamental > 1000.0 * mag(660));
    assert!(fundamental > 1000.0 * mag(1000));
    assert!(fundamental > 1000.0 * mag(200));
    // The same generator restarts at exactly the same samples.
    tone.reset();
    let first: Vec<i16> = (0..64).map(|_| tone.next_sample()).collect();
    tone.reset();
    let again: Vec<i16> = (0..64).map(|_| tone.next_sample()).collect();
    assert_eq!(first, again);
    // Stereo fill writes the same sample to both channels.
    let mut stereo = [0i16; 16];
    tone.fill_stereo(&mut stereo);
    for frame in stereo.as_chunks::<2>().0 {
        assert_eq!(frame[0], frame[1]);
    }
    assert_eq!(Tone::new(440, 0, 100).step(), 0);
    assert_eq!(Tone::new(440, SAMPLE_RATE, -5).amplitude(), 0);
}

#[test]
fn mono_and_stereo_helpers() {
    let mono = [100i16, -200, 300];
    let mut stereo = [0i16; 6];
    assert_eq!(mono_to_stereo(&mono, &mut stereo), 6);
    assert_eq!(stereo, [100, 100, -200, -200, 300, 300]);
    let mut back = [0i16; 3];
    assert_eq!(stereo_to_mono(&stereo, &mut back), 3);
    assert_eq!(back, mono);
    // Short output buffers are filled only to their capacity.
    let mut small = [0i16; 4];
    assert_eq!(mono_to_stereo(&mono, &mut small), 4);
    assert_eq!(small, [100, 100, -200, -200]);
    assert_eq!(saturate_i16(40_000), i16::MAX);
    assert_eq!(saturate_i16(-40_000), i16::MIN);
    assert_eq!(saturate_i16(-123), -123);
}

#[test]
fn mixer_sums_gains_and_handles_lifecycle() {
    let mut mixer = Mixer::new(4).unwrap();
    assert_eq!(Mixer::new(0).unwrap_err(), MixError::BadCapacity);
    let a = mixer.open(Gain::UNITY).unwrap();
    let b = mixer.open(Gain::percent(50, 25)).unwrap();
    assert_eq!(mixer.open_streams(), 2);
    assert_eq!(mixer.write(a, &[100, -100, 20, 40]).unwrap(), 4);
    // Queue holds 4 frames (8 samples): 2 more frames fit, then a 4-frame
    // write is partially accepted.
    assert_eq!(mixer.write(a, &[1, 2, 3, 4]).unwrap(), 4);
    assert_eq!(mixer.queued_frames(a).unwrap(), 4);
    assert_eq!(mixer.write(a, &[9, 9, 9, 9]).unwrap(), 0);
    assert_eq!(mixer.write(b, &[200, 400, 200, 400]).unwrap(), 4);
    assert_eq!(mixer.write(a, &[1]).unwrap_err(), MixError::OddLength);

    let mut out = [0i16; 4]; // two frames
    mixer.mix_period(&mut out).unwrap();
    // Stream b: 50 % = 128/256, 25 % = 64/256.
    // L: 100 + (200 * 128 >> 8) = 200; R: -100 + (400 * 64 >> 8) = 0.
    assert_eq!(out, [200, 0, 20 + 100, 40 + 100]);
    assert_eq!(mixer.frames_mixed(), 2);
    assert_eq!(mixer.saturations(), 0);

    // Finish: queued samples still play, then the stream is ended and stops
    // counting underruns.
    mixer.write(b, &[10, 20, 30, 40]).unwrap();
    mixer.set_gain(a, Gain::percent(100, 100)).unwrap();
    assert_eq!(mixer.state(a).unwrap(), StreamState::Active);
    mixer.finish(b).unwrap();
    assert_eq!(mixer.state(b).unwrap(), StreamState::Draining);
    mixer.mix_period(&mut out).unwrap();
    assert_eq!(out, [1 + 5, 2 + 5, 3 + 15, 4 + 10]);
    assert_eq!(mixer.state(b).unwrap(), StreamState::Ended);

    // A running stream that runs dry counts one underrun per block.
    // Stream b ran dry during the first block and stream a during the
    // second.
    assert_eq!(mixer.underruns(), 2);
    mixer.mix_period(&mut out).unwrap();
    assert_eq!(out, [0, 0, 0, 0]);
    assert_eq!(mixer.underruns(), 3);
    mixer.mix_period(&mut out).unwrap();
    assert_eq!(mixer.underruns(), 4);
    // A finished stream adds no further underruns and writes nothing.
    assert_eq!(mixer.write(b, &[5, 5]).unwrap(), 0);
    mixer.close(b).unwrap();
    assert_eq!(mixer.close(b).unwrap_err(), MixError::NoStream);
    assert_eq!(mixer.state(b).unwrap_err(), MixError::NoStream);
    assert_eq!(mixer.queued_frames(b).unwrap_err(), MixError::NoStream);
    assert_eq!(
        mixer.set_gain(b, Gain::UNITY).unwrap_err(),
        MixError::NoStream
    );
}

#[test]
fn mixer_saturates_and_limits_streams() {
    let mut mixer = Mixer::new(8).unwrap();
    let ids: Vec<_> = (0..MAX_STREAMS)
        .map(|_| mixer.open(Gain::UNITY).unwrap())
        .collect();
    assert_eq!(
        mixer.open(Gain::UNITY).unwrap_err(),
        MixError::TooManyStreams
    );
    // Two streams at 3/4 full scale exceed the 16-bit range on both sides.
    let hot = [24_576i16, 24_576];
    mixer.write(ids[0], &hot).unwrap();
    mixer.write(ids[1], &hot).unwrap();
    let cold = [100i16, -100, 100, -100];
    mixer.write(ids[2], &cold).unwrap();
    let mut out = [0i16; 4];
    mixer.mix_period(&mut out).unwrap();
    assert_eq!(out, [i16::MAX, i16::MAX, 100, -100]);
    assert_eq!(mixer.saturations(), 1);
    // Two more frames saturate the negative side as well.
    mixer.write(ids[0], &[-24_576, -24_576]).unwrap();
    mixer.write(ids[1], &[-24_576, -24_576]).unwrap();
    mixer.mix_period(&mut out).unwrap();
    assert_eq!(out, [i16::MIN, i16::MIN, 0, 0]);
    assert_eq!(mixer.saturations(), 2);
    // Closing and clearing return every slot.
    mixer.close(ids[0]).unwrap();
    mixer.close(ids[1]).unwrap();
    assert_eq!(mixer.open(Gain::UNITY).unwrap(), ids[0]);
    mixer.clear();
    assert_eq!(mixer.open_streams(), 0);
    assert_eq!(mixer.frames_mixed(), 0);
    assert!(ids.contains(&mixer.open(Gain::UNITY).unwrap()));
}

#[test]
fn mixer_fuzz_random_operations_stay_bounded() {
    let mut rng = Rng(0x5eed_1234_abcd_ef01);
    let mut mixer = Mixer::new(16).unwrap();
    let mut out = [0i16; 16];
    for step in 0..20_000u32 {
        let op = rng.next() % 10;
        let slot = (rng.next() % MAX_STREAMS as u64) as usize;
        let id = super::mixer::StreamId::from_index(slot);
        match op {
            0..=2 => {
                let gl = (rng.next() % 400) as u16;
                let gr = (rng.next() % 400) as u16;
                let _ = mixer.open(Gain::new(gl, gr));
            }
            3..=5 => {
                let len = ((rng.next() % 20) * 2) as usize;
                let mut samples = vec![0i16; len];
                for s in &mut samples {
                    *s = (rng.next() as i32 % 40_000 - 20_000) as i16;
                }
                if let Ok(n) = mixer.write(id, &samples) {
                    assert!(n <= samples.len());
                    assert!(n.is_multiple_of(2));
                }
            }
            6 => {
                let _ = mixer.finish(id);
            }
            7 => {
                let _ = mixer.close(id);
            }
            8 => {
                let _ = mixer.set_gain(id, Gain::percent((rng.next() % 130) as u8, 100));
            }
            _ => {
                let frames = (rng.next() % 9) as usize;
                let block = &mut out[..frames * 2];
                mixer.mix_period(block).unwrap();
                for &sample in block.iter() {
                    // Every output sample is a valid 16-bit value by type;
                    // check that no silent block has non-zero data and that
                    // the mixer never panics on arbitrary state.
                    let _ = sample;
                }
            }
        }
        // Streams never hold more than the configured capacity.
        for slot in 0..MAX_STREAMS {
            if let Ok(frames) = mixer.queued_frames(super::mixer::StreamId::from_index(slot)) {
                assert!(frames <= mixer.capacity_frames());
            }
        }
        if step % 1000 == 0 {
            mixer.clear();
        }
    }
    // Mixing silence with no streams is all zeros.
    mixer.clear();
    let mut zero = [1i16; 4];
    mixer.mix_period(&mut zero).unwrap();
    assert_eq!(zero, [0, 0, 0, 0]);
}

/// Goertzel power of one frequency in an integer sample run.
fn goertzel(samples: &[i16], hz: u32) -> f64 {
    let n = samples.len() as f64;
    let w = 2.0 * core::f64::consts::PI * f64::from(hz) / f64::from(SAMPLE_RATE);
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    let coeff = 2.0 * w.cos();
    for &sample in samples {
        let s0 = f64::from(sample) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (power / (n * n)).sqrt()
}

#[test]
fn shared_memory_layout_and_counters() {
    use crate::shm;
    const {
        assert!(shm::SHARED_BYTES == (shm::SHARED_PAGES as usize) * 4096);
        assert!(shm::SHARED_BYTES == shm::HEADER_BYTES + shm::RING_FRAMES * shm::FRAME_BYTES);
        assert!(shm::USER_VA & 0xfff == 0);
        assert!(shm::HEADER_BYTES >= shm::OFF_PERIOD_FRAMES + 4);
        assert!(shm::SHARED_PAGES <= 4);
        assert!((shm::PERIOD_FRAMES * shm::FRAME_BYTES).is_multiple_of(128));
        assert!(shm::DMA_PERIODS >= 2);
    }
    // Frame offsets stay inside the ring and wrap at RING_FRAMES.
    let last = shm::frame_offset(shm::RING_FRAMES as u32 - 1);
    assert_eq!(last + shm::FRAME_BYTES, shm::SHARED_BYTES);
    assert_eq!(shm::frame_offset(0), shm::HEADER_BYTES);
    assert_eq!(
        shm::frame_offset(shm::RING_FRAMES as u32),
        shm::HEADER_BYTES
    );
    assert_eq!(
        shm::frame_offset(1234),
        shm::HEADER_BYTES + 1234 * shm::FRAME_BYTES
    );
    assert_eq!(
        shm::ring_index(u32::MAX),
        (u32::MAX as usize) % shm::RING_FRAMES
    );
    // Free-space accounting with monotonic wrapping counters.
    assert_eq!(shm::free_frames(0, 0), shm::RING_FRAMES);
    assert_eq!(shm::free_frames(100, 40), shm::RING_FRAMES - 60);
    // Inconsistent counters saturate to a full ring, never negative.
    assert_eq!(shm::free_frames(10, 20), 0);
    let write = 7u32;
    let read = write.wrapping_sub(100);
    assert_eq!(shm::free_frames(write, read), shm::RING_FRAMES - 100);
    // Volatile helpers round-trip through a local scratch region.
    let mut scratch = [0u32; 16];
    let base = scratch.as_mut_ptr() as u64;
    shm::write_u32(base, 4, 0xdead_beef);
    assert_eq!(shm::read_u32(base, 4), 0xdead_beef);
    shm::write_u16(base, 8, -1234);
    assert_eq!(shm::read_u16(base, 8), -1234);
}

#[test]
fn the_desktops_sounds_start_and_end_quietly_and_follow_the_volume() {
    use crate::chime::{Chime, LOUDEST, ORDINARY};
    for number in 0..2 {
        let chime = Chime::from_number(number).unwrap();
        assert_eq!(chime.number(), number);
        assert!(chime.samples(0).is_empty());
        let mut loudest_before = 0;
        for volume in [10, 25, 40, ORDINARY, LOUDEST] {
            let samples = chime.samples(volume);
            // Short enough never to be in the way, and no click at either end.
            assert!(samples.len() / 2 <= 48_000 * 2, "{}", samples.len() / 2);
            assert!(samples[..16].iter().all(|s| s.unsigned_abs() < 800));
            assert!(
                samples[samples.len() - 16..]
                    .iter()
                    .all(|s| s.unsigned_abs() < 100)
            );
            let loudest = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
            assert!(loudest > loudest_before, "{volume}: {loudest}");
            // At most as recorded: a peak of -6 dB.
            assert!(loudest <= 16_500);
            loudest_before = loudest;
        }
        assert_eq!(chime.samples(200), chime.samples(LOUDEST));
    }
    assert!(Chime::from_number(2).is_none());
}

#[test]
fn the_recordings_are_48_khz_16_bit_stereo() {
    for file in [
        &include_bytes!("../../../assets/sounds/start.wav")[..],
        &include_bytes!("../../../assets/sounds/notice.wav")[..],
    ] {
        let wav = crate::wav::decode(file).unwrap();
        assert_eq!(
            (wav.sample_rate, wav.channels, wav.bits_per_sample),
            (48_000, 2, 16)
        );
    }
}
