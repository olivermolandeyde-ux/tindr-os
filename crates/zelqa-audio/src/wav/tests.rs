// SPDX-License-Identifier: Apache-2.0
//! Host tests for the WAV reader and writer.

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use super::*;

const DEMO: &[u8] = include_bytes!("../../../../assets/wav/zelqa-demo.wav");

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

/// Builds a minimal WAV file around a `fmt ` body and `data` payload, with
/// optional extra chunks before and between them.
fn build(fmt: &[u8], extra: &[(&[u8; 4], &[u8])], data: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, payload) in extra {
        body.extend_from_slice(*id);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }
    body.extend_from_slice(b"fmt ");
    body.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    body.extend_from_slice(fmt);
    if fmt.len() % 2 == 1 {
        body.push(0);
    }
    body.extend_from_slice(b"data");
    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    body.extend_from_slice(data);
    if data.len() % 2 == 1 {
        body.push(0);
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(&body);
    out
}

fn fmt_pcm(channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let align = channels * (bits / 8);
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&1u16.to_le_bytes());
    fmt.extend_from_slice(&channels.to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    fmt.extend_from_slice(&align.to_le_bytes());
    fmt.extend_from_slice(&bits.to_le_bytes());
    fmt
}

#[test]
fn demo_fixture_decodes_and_round_trips_byte_for_byte() {
    let wav = decode(DEMO).unwrap();
    assert_eq!(wav.sample_rate, 48_000);
    assert_eq!(wav.channels, 2);
    assert_eq!(wav.bits_per_sample, 16);
    assert_eq!(wav.format, SampleFormat::Pcm);
    assert_eq!(wav.frames(), 24_000);
    assert_eq!(wav.duration_ms(), 500);
    assert_eq!(wav.samples.len(), 48_000);
    // Left and right carry the same tone; the first two frames are near zero.
    for frame in wav.samples.as_chunks::<2>().0 {
        assert_eq!(frame[0], frame[1]);
    }
    assert!(wav.samples[0].abs() <= 2);
    // The first quarter is 440 Hz and the last quarter is 660 Hz.
    let left: Vec<i16> = wav.samples.iter().step_by(2).copied().collect();
    let first = &left[1000..10_000];
    let last = &left[14_000..23_000];
    assert!(goertzel(first, 440) > 100.0 * goertzel(first, 660));
    assert!(goertzel(last, 660) > 100.0 * goertzel(last, 440));
    // Peak amplitudes match the generator (8000 and 6000).
    let peak_first = first.iter().map(|s| i32::from(*s).abs()).max().unwrap();
    let peak_last = last.iter().map(|s| i32::from(*s).abs()).max().unwrap();
    assert!((peak_first - 8000).abs() <= 2);
    assert!((peak_last - 6000).abs() <= 2);
    // Writing the samples back gives the exact same file.
    let encoded = encode_pcm16(48_000, 2, &wav.samples).unwrap();
    assert_eq!(encoded.as_slice(), DEMO);
}

#[test]
fn all_pcm_widths_and_float_convert_to_16_bit() {
    // 8-bit mono: unsigned with 128 as silence.
    let fmt8 = fmt_pcm(1, 8_000, 8);
    let wav8 = decode(&build(&fmt8, &[], &[0, 128, 255, 64])).unwrap();
    assert_eq!(wav8.samples, [-32_768, 0, 32_512, -16_384]);
    assert_eq!(wav8.frames(), 4);

    // 24-bit mono: signed little endian, top 16 bits kept.
    let fmt24 = fmt_pcm(1, 48_000, 24);
    let data24 = [0x00, 0x00, 0x7f, 0x00, 0x00, 0x80, 0xff, 0xff, 0x7f];
    let wav24 = decode(&build(&fmt24, &[], &data24)).unwrap();
    assert_eq!(wav24.samples, [0x7f00, -0x8000, 0x7fff]);

    // 32-bit stereo: signed little endian, top 16 bits kept.
    let fmt32 = fmt_pcm(2, 48_000, 32);
    let mut data32 = Vec::new();
    for value in [0x1234_5678i32, -0x0001_0000, 0x0000_ffff, 0x7fff_0000] {
        data32.extend_from_slice(&value.to_le_bytes());
    }
    let wav32 = decode(&build(&fmt32, &[], &data32)).unwrap();
    assert_eq!(wav32.samples, [0x1234, -1, 0, 0x7fff]);
    assert_eq!(wav32.frames(), 2);

    // Float32 stereo: integer conversion with saturation and NaN silence.
    let mut fmtf = fmt_pcm(2, 48_000, 32);
    fmtf[0] = 3;
    let mut dataf = Vec::new();
    for value in [0.0f32, 0.5, -0.5, 1.0, -1.0, 2.5, f32::NAN, f32::INFINITY] {
        dataf.extend_from_slice(&value.to_le_bytes());
    }
    let wavf = decode(&build(&fmtf, &[], &dataf)).unwrap();
    assert_eq!(wavf.format, SampleFormat::Float);
    assert_eq!(
        wavf.samples,
        [0, 16_384, -16_384, 32_767, -32_768, 32_767, 0, 32_767]
    );
    // Negative infinity saturates low.
    let mut neg_inf = Vec::new();
    neg_inf.extend_from_slice(&f32::NEG_INFINITY.to_bits().to_le_bytes());
    neg_inf.extend_from_slice(&0.0f32.to_bits().to_le_bytes());
    let wav_ninf = decode(&build(&fmtf, &[], &neg_inf)).unwrap();
    assert_eq!(wav_ninf.samples, [-32_768, 0]);

    // WAVE_FORMAT_EXTENSIBLE with the PCM subformat GUID.
    let mut ext = Vec::new();
    ext.extend_from_slice(&0xFFFEu16.to_le_bytes());
    ext.extend_from_slice(&2u16.to_le_bytes());
    ext.extend_from_slice(&48_000u32.to_le_bytes());
    ext.extend_from_slice(&192_000u32.to_le_bytes());
    ext.extend_from_slice(&4u16.to_le_bytes());
    ext.extend_from_slice(&16u16.to_le_bytes());
    ext.extend_from_slice(&22u16.to_le_bytes());
    ext.extend_from_slice(&16u16.to_le_bytes());
    ext.extend_from_slice(&3u32.to_le_bytes());
    ext.extend_from_slice(&1u16.to_le_bytes());
    ext.extend_from_slice(&[0u8; 14]);
    let ext_data = [1i16, 2]
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect::<Vec<u8>>();
    let wav_ext = decode(&build(&ext, &[], &ext_data)).unwrap();
    assert_eq!(wav_ext.samples, [1, 2]);
    assert_eq!(wav_ext.format, SampleFormat::Pcm);
    // An extensible file with an unknown subformat is refused.
    let mut bad_ext = ext.clone();
    bad_ext[24] = 2;
    assert_eq!(
        decode(&build(&bad_ext, &[], &ext_data)).unwrap_err(),
        WavError::UnsupportedFormat
    );
    let mut short_ext = ext.clone();
    short_ext.truncate(30);
    assert_eq!(
        decode(&build(&short_ext, &[], &ext_data)).unwrap_err(),
        WavError::BadFormat
    );
}

#[test]
fn unknown_chunks_and_padding_are_skipped() {
    let fmt = fmt_pcm(1, 8_000, 16);
    let data = [100i16, -100]
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect::<Vec<u8>>();
    let file = build(
        &fmt,
        &[(b"JUNK", &[1, 2, 3]), (b"LIST", &[4, 5, 6, 7])],
        &data,
    );
    let wav = decode(&file).unwrap();
    assert_eq!(wav.samples, [100, -100]);
    // A streaming file may use size 0xFFFFFFFF for the RIFF size.
    let mut streaming = file.clone();
    streaming[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(decode(&streaming).unwrap(), wav);
    // Trailing bytes beyond the RIFF size are ignored.
    let mut trailing = file.clone();
    trailing.extend_from_slice(&[0xAA; 10]);
    trailing[4..8].copy_from_slice(&((file.len() - 8) as u32).to_le_bytes());
    assert_eq!(decode(&trailing).unwrap(), wav);
}

#[test]
fn encoder_validates_its_arguments() {
    let bytes = encode_pcm16(48_000, 2, &[1, -1, 32_767, -32_768]).unwrap();
    assert_eq!(bytes.len(), 44 + 8);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(u32_at(&bytes, 4) as usize, 36 + 8);
    assert_eq!(&bytes[8..16], b"WAVEfmt ");
    assert_eq!(u32_at(&bytes, 40) as usize, 8);
    assert_eq!(decode(&bytes).unwrap().samples, [1, -1, 32_767, -32_768]);
    assert_eq!(
        encode_pcm16(48_000, 2, &[1]).unwrap_err(),
        WavError::BadDataLength
    );
    assert_eq!(
        encode_pcm16(48_000, 3, &[1, 2, 3]).unwrap_err(),
        WavError::UnsupportedChannels
    );
    assert_eq!(
        encode_pcm16(0, 1, &[1]).unwrap_err(),
        WavError::BadSampleRate
    );
    assert_eq!(
        encode_pcm16(MAX_SAMPLE_RATE + 1, 1, &[1]).unwrap_err(),
        WavError::BadSampleRate
    );
    // Mono round trip.
    let mono = encode_pcm16(8_000, 1, &[5, -5, 7]).unwrap();
    let wav = decode(&mono).unwrap();
    assert_eq!(wav.channels, 1);
    assert_eq!(wav.samples, [5, -5, 7]);
    assert_eq!(wav.duration_ms(), 0);
}

#[test]
fn every_error_variant_is_reachable() {
    let good = build(&fmt_pcm(1, 8_000, 16), &[], &[1, 0]);
    assert_eq!(decode(&[0u8; 4]).unwrap_err(), WavError::Truncated);
    let mut bad = good.clone();
    bad[0] = b'X';
    assert_eq!(decode(&bad).unwrap_err(), WavError::BadRiff);
    let mut bad = good.clone();
    bad[8] = b'X';
    assert_eq!(decode(&bad).unwrap_err(), WavError::BadWave);
    let mut bad = good.clone();
    bad[4..8].copy_from_slice(&9999u32.to_le_bytes());
    assert_eq!(decode(&bad).unwrap_err(), WavError::Truncated);

    // Missing fmt or data.
    let mut body = Vec::new();
    body.extend_from_slice(b"data");
    body.extend_from_slice(&2u32.to_le_bytes());
    body.extend_from_slice(&[1, 0]);
    let mut no_fmt = b"RIFF".to_vec();
    no_fmt.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    no_fmt.extend_from_slice(b"WAVE");
    no_fmt.extend_from_slice(&body);
    assert_eq!(decode(&no_fmt).unwrap_err(), WavError::MissingFmt);
    let mut no_data = b"RIFF".to_vec();
    let fmt = fmt_pcm(1, 8_000, 16);
    no_data.extend_from_slice(&((fmt.len() + 8 + 4) as u32).to_le_bytes());
    no_data.extend_from_slice(b"WAVEfmt ");
    no_data.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    no_data.extend_from_slice(&fmt);
    assert_eq!(decode(&no_data).unwrap_err(), WavError::MissingData);

    // Format errors.
    let short = &fmt_pcm(1, 8_000, 16)[..10];
    assert_eq!(
        decode(&build(short, &[], &[1, 0])).unwrap_err(),
        WavError::BadFormat
    );
    let duplicate = {
        let mut f = Vec::new();
        f.extend_from_slice(b"RIFF\0\0\0\0WAVE");
        let fmt = fmt_pcm(1, 8_000, 16);
        for _ in 0..2 {
            f.extend_from_slice(b"fmt ");
            f.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
            f.extend_from_slice(&fmt);
        }
        f.extend_from_slice(b"data\0\0\0\0");
        let flen = (f.len() - 8) as u32;
        f[4..8].copy_from_slice(&flen.to_le_bytes());
        f
    };
    assert_eq!(decode(&duplicate).unwrap_err(), WavError::BadFormat);
    let mut adpcm = fmt_pcm(1, 8_000, 16);
    adpcm[0] = 2;
    assert_eq!(
        decode(&build(&adpcm, &[], &[1, 0])).unwrap_err(),
        WavError::UnsupportedFormat
    );
    assert_eq!(
        decode(&build(&fmt_pcm(3, 8_000, 16), &[], &[1, 0, 0, 0, 0, 0])).unwrap_err(),
        WavError::UnsupportedChannels
    );
    assert_eq!(
        decode(&build(&fmt_pcm(1, 8_000, 12), &[], &[1, 0])).unwrap_err(),
        WavError::UnsupportedBits
    );
    let mut float64 = fmt_pcm(1, 8_000, 64);
    float64[0] = 3;
    assert_eq!(
        decode(&build(&float64, &[], &[0; 8])).unwrap_err(),
        WavError::UnsupportedBits
    );
    assert_eq!(
        decode(&build(&fmt_pcm(1, 0, 16), &[], &[1, 0])).unwrap_err(),
        WavError::BadSampleRate
    );
    assert_eq!(
        decode(&build(&fmt_pcm(1, MAX_SAMPLE_RATE + 1, 16), &[], &[1, 0])).unwrap_err(),
        WavError::BadSampleRate
    );
    let mut bad_align = fmt_pcm(2, 8_000, 16);
    bad_align[12] = 2;
    assert_eq!(
        decode(&build(&bad_align, &[], &[1, 0, 2, 0])).unwrap_err(),
        WavError::BadBlockAlign
    );
    let mut bad_rate = fmt_pcm(1, 8_000, 16);
    bad_rate[8..12].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        decode(&build(&bad_rate, &[], &[1, 0])).unwrap_err(),
        WavError::BadBlockAlign
    );
    assert_eq!(
        decode(&build(&fmt_pcm(1, 8_000, 16), &[], &[1, 0, 2])).unwrap_err(),
        WavError::BadDataLength
    );

    // A header that claims a data chunk above the limit is refused before
    // any sample is decoded.
    let fmt = fmt_pcm(1, 8_000, 16);
    let huge_len = MAX_DATA_BYTES as u32 + 2;
    let mut huge = b"RIFF".to_vec();
    huge.extend_from_slice(&(4 + 8 + fmt.len() as u32 + 8 + huge_len).to_le_bytes());
    huge.extend_from_slice(b"WAVEfmt ");
    huge.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    huge.extend_from_slice(&fmt);
    huge.extend_from_slice(b"data");
    huge.extend_from_slice(&huge_len.to_le_bytes());
    huge.resize(huge.len() + huge_len as usize, 0);
    assert_eq!(decode(&huge).unwrap_err(), WavError::TooLarge);

    // More chunks than the limit.
    let mut many = b"RIFF\0\0\0\0WAVE".to_vec();
    for _ in 0..(MAX_CHUNKS + 1) {
        many.extend_from_slice(b"JUNK\0\0\0\0");
    }
    let len = (many.len() - 8) as u32;
    many[4..8].copy_from_slice(&len.to_le_bytes());
    assert_eq!(decode(&many).unwrap_err(), WavError::TooManyChunks);

    // Display names every variant.
    for err in [
        WavError::Truncated,
        WavError::BadRiff,
        WavError::BadWave,
        WavError::MissingFmt,
        WavError::MissingData,
        WavError::BadFormat,
        WavError::UnsupportedFormat,
        WavError::UnsupportedBits,
        WavError::UnsupportedChannels,
        WavError::BadSampleRate,
        WavError::BadBlockAlign,
        WavError::BadDataLength,
        WavError::TooLarge,
        WavError::TooManyChunks,
    ] {
        assert!(!alloc::format!("{err}").is_empty());
    }
}

#[test]
fn decoder_fuzz_never_panics() {
    let mut rng = Rng(0x1234_5678_9abc_def0);
    // Mutations of the fixture.
    for _ in 0..3000 {
        let mut file = DEMO.to_vec();
        let edits = 1 + (rng.next() % 6) as usize;
        for _ in 0..edits {
            let at = (rng.next() as usize) % file.len();
            file[at] = (rng.next() & 0xff) as u8;
        }
        let _ = decode(&file);
    }
    // Random bytes behind a valid RIFF/WAVE prefix and random complete files.
    for round in 0..1500 {
        let len = (rng.next() % 96) as usize;
        let mut file = vec![0u8; len];
        for byte in &mut file {
            *byte = (rng.next() & 0xff) as u8;
        }
        if file.len() >= 12 && round % 2 == 0 {
            file[0..4].copy_from_slice(b"RIFF");
            file[8..12].copy_from_slice(b"WAVE");
        }
        if let Ok(wav) = decode(&file) {
            assert!(wav.samples.len() <= MAX_DATA_BYTES / 2);
            assert!(wav.channels <= 2);
        }
    }
    // Encoder fuzz with arbitrary sample counts and channels.
    for _ in 0..500 {
        let channels = (rng.next() % 4) as u16;
        let rate = (rng.next() % 500_000) as u32;
        let count = (rng.next() % 20) as usize;
        let samples: Vec<i16> = (0..count).map(|_| rng.next() as i16).collect();
        if let Ok(bytes) = encode_pcm16(rate, channels, &samples) {
            let back = decode(&bytes).unwrap();
            assert_eq!(back.samples, samples);
        }
    }
}

fn goertzel(samples: &[i16], hz: u32) -> f64 {
    let n = samples.len() as f64;
    let w = 2.0 * core::f64::consts::PI * f64::from(hz) / 48_000.0;
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    let coeff = 2.0 * w.cos();
    for &sample in samples {
        let s0 = f64::from(sample) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (power / (n * n)).abs().sqrt()
}
