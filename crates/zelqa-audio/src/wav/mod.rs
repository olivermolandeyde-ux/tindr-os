// SPDX-License-Identifier: Apache-2.0
//! Defensive WAV (RIFF/WAVE) reader and canonical 16-bit PCM writer.
//!
//! The reader walks RIFF chunks (skipping unknown ones with their pad byte),
//! validates the `fmt ` and `data` chunks and returns interleaved 16-bit
//! samples. It accepts PCM with 8/16/24/32 bits per sample and IEEE float
//! with 32 bits per sample, mono or stereo, plus WAVE_FORMAT_EXTENSIBLE with
//! a PCM or float subformat. Every length is bounds checked; hostile input
//! returns a [`WavError`], never a panic (fuzzed in the tests).
//!
//! Samples wider than 16 bits are reduced to their top 16 bits; float samples
//! are converted to Q15 with pure integer bit handling. No floating point and
//! no `unsafe`.

use alloc::vec::Vec;
use core::fmt;

#[cfg(test)]
mod tests;

/// Largest accepted `data` chunk, in bytes.
pub const MAX_DATA_BYTES: usize = 8 * 1024 * 1024;
/// Largest accepted number of RIFF chunks.
pub const MAX_CHUNKS: usize = 64;
/// Largest accepted sample rate, in Hz.
pub const MAX_SAMPLE_RATE: u32 = 384_000;

/// Sample encoding inside the WAV file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    /// Integer PCM.
    Pcm,
    /// IEEE 754 32-bit float.
    Float,
}

/// Decoder and encoder failures. Every variant names a rejected input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WavError {
    /// The input ended inside a header, chunk or chunk padding.
    Truncated,
    /// The file does not start with `RIFF`.
    BadRiff,
    /// The RIFF form type is not `WAVE`.
    BadWave,
    /// No `fmt ` chunk was found.
    MissingFmt,
    /// No `data` chunk was found.
    MissingData,
    /// The `fmt ` chunk is too short or its fields contradict each other.
    BadFormat,
    /// The format tag is not PCM, IEEE float or a matching extensible form.
    UnsupportedFormat,
    /// The bit depth is not supported for the chosen sample format.
    UnsupportedBits,
    /// The channel count is not mono or stereo.
    UnsupportedChannels,
    /// The sample rate is zero or above [`MAX_SAMPLE_RATE`].
    BadSampleRate,
    /// Block alignment or byte rate does not match channels and bit depth.
    BadBlockAlign,
    /// The `data` payload is not a whole number of frames.
    BadDataLength,
    /// The payload or sample count exceeds the limits of this decoder.
    TooLarge,
    /// The file has more than [`MAX_CHUNKS`] chunks.
    TooManyChunks,
}

impl fmt::Display for WavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Truncated => "truncated WAV data",
            Self::BadRiff => "missing RIFF header",
            Self::BadWave => "RIFF form is not WAVE",
            Self::MissingFmt => "missing fmt chunk",
            Self::MissingData => "missing data chunk",
            Self::BadFormat => "bad or contradictory fmt chunk",
            Self::UnsupportedFormat => "unsupported WAV format tag",
            Self::UnsupportedBits => "unsupported WAV bit depth",
            Self::UnsupportedChannels => "unsupported channel count (only mono and stereo)",
            Self::BadSampleRate => "invalid WAV sample rate",
            Self::BadBlockAlign => "inconsistent block alignment or byte rate",
            Self::BadDataLength => "data chunk does not hold whole frames",
            Self::TooLarge => "WAV payload exceeds the decoder limit",
            Self::TooManyChunks => "too many RIFF chunks",
        };
        f.write_str(text)
    }
}

/// A decoded WAV file as interleaved 16-bit samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wav {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub format: SampleFormat,
    /// Interleaved samples: `channels` values per frame.
    pub samples: Vec<i16>,
}

impl Wav {
    /// Number of sample frames in the file.
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }

    /// Length of the audio in milliseconds (rounded down).
    pub fn duration_ms(&self) -> u32 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.frames() as u64 * 1000 / u64::from(self.sample_rate)) as u32
    }
}

#[derive(Debug, Clone, Copy)]
struct Format {
    channels: u16,
    rate: u32,
    block_align: usize,
    bits: u16,
    format: SampleFormat,
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn parse_fmt(body: &[u8]) -> Result<Format, WavError> {
    if body.len() < 16 {
        return Err(WavError::BadFormat);
    }
    let tag = u16_at(body, 0);
    let channels = u16_at(body, 2);
    let rate = u32_at(body, 4);
    let byte_rate = u32_at(body, 8);
    let block_align = u16_at(body, 12);
    let bits = u16_at(body, 14);

    let (format, bits) = match tag {
        1 => (SampleFormat::Pcm, bits),
        3 => (SampleFormat::Float, bits),
        // WAVE_FORMAT_EXTENSIBLE: the real format tag is the first two bytes
        // of the SubFormat GUID at offset 24.
        0xFFFE => {
            if body.len() < 40 || u16_at(body, 16) < 22 {
                return Err(WavError::BadFormat);
            }
            match u16_at(body, 24) {
                1 => (SampleFormat::Pcm, bits),
                3 => (SampleFormat::Float, bits),
                _ => return Err(WavError::UnsupportedFormat),
            }
        }
        _ => return Err(WavError::UnsupportedFormat),
    };
    if !(1..=2).contains(&channels) {
        return Err(WavError::UnsupportedChannels);
    }
    if rate == 0 || rate > MAX_SAMPLE_RATE {
        return Err(WavError::BadSampleRate);
    }
    let sample_bytes = match (format, bits) {
        (SampleFormat::Pcm, 8 | 16 | 24 | 32) => u32::from(bits) / 8,
        (SampleFormat::Float, 32) => 4,
        _ => return Err(WavError::UnsupportedBits),
    };
    let expected_align = sample_bytes * u32::from(channels);
    let expected_rate = rate
        .checked_mul(expected_align)
        .ok_or(WavError::BadBlockAlign)?;
    if u32::from(block_align) != expected_align || byte_rate != expected_rate {
        return Err(WavError::BadBlockAlign);
    }
    Ok(Format {
        channels,
        rate,
        block_align: expected_align as usize,
        bits,
        format,
    })
}

/// Converts one IEEE 754 float sample (raw bits) to Q15 with integer maths.
/// NaN and denormals become silence; infinities and out-of-range values
/// saturate to the 16-bit limits.
fn float_to_i16(bits: u32) -> i16 {
    let negative = bits >> 31 != 0;
    let exponent = ((bits >> 23) & 0xff) as i32;
    let mantissa = i64::from(bits & 0x007f_ffff);
    if exponent == 0xff {
        // Infinity saturates; NaN is silence.
        return if mantissa == 0 {
            if negative { i16::MIN } else { i16::MAX }
        } else {
            0
        };
    }
    if exponent == 0 {
        return 0;
    }
    // value = (2^23 + mantissa) * 2^(exponent - 127 - 23).
    // scaled = value * 2^15 = (2^23 + mantissa) * 2^(exponent - 135).
    let shift = exponent - 135;
    let significand = 0x0080_0000i64 + mantissa;
    let magnitude = if shift >= 0 {
        if shift > 8 {
            i64::from(i16::MAX) + 1
        } else {
            significand << shift
        }
    } else {
        let right = -shift;
        if right >= 32 { 0 } else { significand >> right }
    };
    if negative {
        if magnitude >= 32_768 {
            i16::MIN
        } else {
            -(magnitude as i16)
        }
    } else if magnitude > 32_767 {
        i16::MAX
    } else {
        magnitude as i16
    }
}

fn decode_samples(
    data: &[u8],
    format: SampleFormat,
    bits: u16,
    channels: u16,
    block_align: usize,
) -> Result<Vec<i16>, WavError> {
    let frames = data.len() / block_align;
    let total = frames
        .checked_mul(usize::from(channels))
        .ok_or(WavError::TooLarge)?;
    let mut samples = Vec::with_capacity(total);
    match (format, bits) {
        (SampleFormat::Pcm, 8) => {
            for &byte in data {
                samples.push((i16::from(byte) - 128) << 8);
            }
        }
        (SampleFormat::Pcm, 16) => {
            for pair in data.as_chunks::<2>().0 {
                samples.push(i16::from_le_bytes(*pair));
            }
        }
        (SampleFormat::Pcm, 24) => {
            for triple in data.as_chunks::<3>().0 {
                let value = i32::from(triple[0])
                    | (i32::from(triple[1]) << 8)
                    | (i32::from(triple[2] as i8) << 16);
                samples.push((value >> 8) as i16);
            }
        }
        (SampleFormat::Pcm, 32) => {
            for quad in data.as_chunks::<4>().0 {
                let value = i32::from_le_bytes(*quad);
                samples.push((value >> 16) as i16);
            }
        }
        (SampleFormat::Float, 32) => {
            for quad in data.as_chunks::<4>().0 {
                samples.push(float_to_i16(u32::from_le_bytes(*quad)));
            }
        }
        _ => return Err(WavError::UnsupportedBits),
    }
    Ok(samples)
}

/// Decodes a complete RIFF/WAVE file into interleaved 16-bit samples.
pub fn decode(bytes: &[u8]) -> Result<Wav, WavError> {
    if bytes.len() < 12 {
        return Err(WavError::Truncated);
    }
    if &bytes[0..4] != b"RIFF" {
        return Err(WavError::BadRiff);
    }
    if &bytes[8..12] != b"WAVE" {
        return Err(WavError::BadWave);
    }
    let riff_size = u32_at(bytes, 4);
    let end = if riff_size == u32::MAX {
        bytes.len()
    } else {
        let end = 8u64 + u64::from(riff_size);
        if end > bytes.len() as u64 {
            return Err(WavError::Truncated);
        }
        end as usize
    };

    let mut pos = 12usize;
    let mut chunks = 0usize;
    let mut format: Option<Format> = None;
    let mut data: Option<(usize, usize)> = None;
    while pos < end {
        if end - pos < 8 {
            return Err(WavError::Truncated);
        }
        chunks += 1;
        if chunks > MAX_CHUNKS {
            return Err(WavError::TooManyChunks);
        }
        let id = &bytes[pos..pos + 4];
        let len = u32_at(bytes, pos + 4) as usize;
        let body = pos + 8;
        let body_end = body.checked_add(len).ok_or(WavError::Truncated)?;
        if body_end > end {
            return Err(WavError::Truncated);
        }
        match id {
            b"fmt " if format.is_some() => return Err(WavError::BadFormat),
            b"fmt " => format = Some(parse_fmt(&bytes[body..body_end])?),
            b"data" if data.is_none() => data = Some((body, len)),
            _ => {}
        }
        if body_end == end {
            pos = end;
        } else {
            // Odd-sized chunks carry one pad byte. Some writers omit the pad
            // byte after the very last chunk, which the branch above allows.
            pos = body_end + (len & 1);
            if pos > end {
                return Err(WavError::Truncated);
            }
        }
    }

    let format = format.ok_or(WavError::MissingFmt)?;
    let (offset, len) = data.ok_or(WavError::MissingData)?;
    if len > MAX_DATA_BYTES {
        return Err(WavError::TooLarge);
    }
    if !len.is_multiple_of(format.block_align) {
        return Err(WavError::BadDataLength);
    }
    let samples = decode_samples(
        &bytes[offset..offset + len],
        format.format,
        format.bits,
        format.channels,
        format.block_align,
    )?;
    Ok(Wav {
        sample_rate: format.rate,
        channels: format.channels,
        bits_per_sample: format.bits,
        format: format.format,
        samples,
    })
}

/// Encodes interleaved 16-bit PCM as a canonical 44-byte-header RIFF/WAVE
/// file with one or two channels.
pub fn encode_pcm16(sample_rate: u32, channels: u16, samples: &[i16]) -> Result<Vec<u8>, WavError> {
    if !(1..=2).contains(&channels) {
        return Err(WavError::UnsupportedChannels);
    }
    if sample_rate == 0 || sample_rate > MAX_SAMPLE_RATE {
        return Err(WavError::BadSampleRate);
    }
    if !samples.len().is_multiple_of(usize::from(channels)) {
        return Err(WavError::BadDataLength);
    }
    let data_len = samples.len().checked_mul(2).ok_or(WavError::TooLarge)?;
    if data_len > MAX_DATA_BYTES {
        return Err(WavError::TooLarge);
    }
    let block_align = u32::from(channels) * 2;
    let byte_rate = sample_rate * block_align;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36u32 + data_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&(block_align as u16).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(out)
}
