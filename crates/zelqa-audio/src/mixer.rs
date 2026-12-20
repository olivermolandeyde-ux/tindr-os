// SPDX-License-Identifier: Apache-2.0
//! Bounded low-latency mixer for interleaved 16-bit stereo streams.
//!
//! Every stream owns a queue bounded to `capacity_frames` frames (the default
//! is two 5 ms periods). A stream carries fixed-point left/right gains in Q8
//! (`0..=256`, where 256 is unity) and an optional `finish` mark. Each call to
//! [`Mixer::mix_period`] pops one block's worth of frames from every stream,
//! scales them, sums in 32-bit and saturates the result to 16-bit. A running
//! stream whose queue runs empty during a mix counts one underrun for that
//! block.

use alloc::collections::VecDeque;

use crate::saturate_i16;

/// Largest number of simultaneous streams.
pub const MAX_STREAMS: usize = 8;

/// Fixed-point gain, Q8: 256 is unity, 0 is silent.
pub const GAIN_UNITY: u16 = 256;

/// Mixer failure modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixError {
    /// No stream exists under that id.
    NoStream,
    /// All stream slots are in use.
    TooManyStreams,
    /// An interleaved stereo buffer had an odd sample count.
    OddLength,
    /// The stream queue capacity would be zero frames.
    BadCapacity,
}

/// Left and right stream gains in Q8 (`0..=GAIN_UNITY`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gain {
    pub left: u16,
    pub right: u16,
}

impl Gain {
    /// Unity gain on both channels.
    pub const UNITY: Self = Self {
        left: GAIN_UNITY,
        right: GAIN_UNITY,
    };

    /// Builds a gain pair, clamping each side to `0..=256`.
    pub fn new(left: u16, right: u16) -> Self {
        Self {
            left: left.min(GAIN_UNITY),
            right: right.min(GAIN_UNITY),
        }
    }

    /// Builds a gain pair from percentages, clamping each side to `0..=100`.
    pub fn percent(left: u8, right: u8) -> Self {
        let q = |p: u8| u16::from(p.min(100)) * GAIN_UNITY / 100;
        Self::new(q(left), q(right))
    }
}

/// Lifecycle state of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamState {
    /// Open and still accepting samples.
    Active,
    /// Marked finished; queued samples still play out.
    Draining,
    /// Marked finished and fully drained.
    Ended,
}

#[derive(Debug)]
struct Stream {
    queue: VecDeque<i16>,
    gain: Gain,
    finishing: bool,
}

/// A bounded mixer with up to [`MAX_STREAMS`] stereo streams.
#[derive(Debug)]
pub struct Mixer {
    capacity_frames: usize,
    streams: [Option<Stream>; MAX_STREAMS],
    frames_mixed: u64,
    underruns: u64,
    saturations: u64,
}

/// Identifier of an open stream, valid until it is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StreamId(usize);

impl StreamId {
    /// Slot index, for logging and tests.
    pub fn index(self) -> usize {
        self.0
    }

    /// Builds an id from a slot index; only crate tests use this to probe
    /// closed slots.
    #[cfg(test)]
    pub(crate) fn from_index(index: usize) -> Self {
        Self(index)
    }
}

impl Mixer {
    /// Creates an empty mixer whose streams each hold `capacity_frames` frames.
    pub fn new(capacity_frames: usize) -> Result<Self, MixError> {
        if capacity_frames == 0 {
            return Err(MixError::BadCapacity);
        }
        Ok(Self {
            capacity_frames,
            streams: [const { None }; MAX_STREAMS],
            frames_mixed: 0,
            underruns: 0,
            saturations: 0,
        })
    }

    /// Queue capacity of each stream, in frames.
    pub fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }

    /// Opens a new stream with the given gain.
    pub fn open(&mut self, gain: Gain) -> Result<StreamId, MixError> {
        for (index, slot) in self.streams.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(Stream {
                    queue: VecDeque::new(),
                    gain: Gain::new(gain.left, gain.right),
                    finishing: false,
                });
                return Ok(StreamId(index));
            }
        }
        Err(MixError::TooManyStreams)
    }

    /// Closes a stream and drops any queued samples.
    pub fn close(&mut self, id: StreamId) -> Result<(), MixError> {
        let slot = self.streams.get_mut(id.0).ok_or(MixError::NoStream)?;
        if slot.take().is_none() {
            return Err(MixError::NoStream);
        }
        Ok(())
    }

    /// Replaces the gain of an open stream.
    pub fn set_gain(&mut self, id: StreamId, gain: Gain) -> Result<(), MixError> {
        let stream = self.stream_mut(id)?;
        stream.gain = Gain::new(gain.left, gain.right);
        Ok(())
    }

    /// Queues interleaved stereo samples, returning how many samples were
    /// accepted (always even; fewer than `samples.len()` when the queue is
    /// full).
    pub fn write(&mut self, id: StreamId, samples: &[i16]) -> Result<usize, MixError> {
        if !samples.len().is_multiple_of(2) {
            return Err(MixError::OddLength);
        }
        let capacity = self.capacity_frames * 2;
        let stream = self.stream_mut(id)?;
        if stream.finishing {
            return Ok(0);
        }
        let free = capacity.saturating_sub(stream.queue.len());
        let accepted = free.min(samples.len());
        stream.queue.extend(&samples[..accepted]);
        Ok(accepted)
    }

    /// Marks a stream finished: queued samples still play, then it stays
    /// silent without counting underruns.
    pub fn finish(&mut self, id: StreamId) -> Result<(), MixError> {
        self.stream_mut(id)?.finishing = true;
        Ok(())
    }

    /// Number of frames queued on a stream.
    pub fn queued_frames(&self, id: StreamId) -> Result<usize, MixError> {
        let stream = self
            .streams
            .get(id.0)
            .and_then(Option::as_ref)
            .ok_or(MixError::NoStream)?;
        Ok(stream.queue.len() / 2)
    }

    /// Lifecycle state of a stream.
    pub fn state(&self, id: StreamId) -> Result<StreamState, MixError> {
        let stream = self
            .streams
            .get(id.0)
            .and_then(Option::as_ref)
            .ok_or(MixError::NoStream)?;
        if !stream.finishing {
            Ok(StreamState::Active)
        } else if stream.queue.is_empty() {
            Ok(StreamState::Ended)
        } else {
            Ok(StreamState::Draining)
        }
    }

    /// Number of open streams.
    pub fn open_streams(&self) -> usize {
        self.streams.iter().filter(|slot| slot.is_some()).count()
    }

    /// Frames mixed so far.
    pub fn frames_mixed(&self) -> u64 {
        self.frames_mixed
    }

    /// Count of running streams that ran dry during a mix, one per stream and
    /// block.
    pub fn underruns(&self) -> u64 {
        self.underruns
    }

    /// Count of output frames whose left or right sample hit the 16-bit limit.
    pub fn saturations(&self) -> u64 {
        self.saturations
    }

    /// Forgets every stream and resets the counters, keeping the capacity.
    pub fn clear(&mut self) {
        self.streams = [const { None }; MAX_STREAMS];
        self.frames_mixed = 0;
        self.underruns = 0;
        self.saturations = 0;
    }

    fn stream_mut(&mut self, id: StreamId) -> Result<&mut Stream, MixError> {
        self.streams
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .ok_or(MixError::NoStream)
    }

    /// Mixes the next block of frames into `out`, which must hold an even
    /// number of interleaved stereo samples. Every open stream contributes
    /// its next frames; missing samples are silence.
    pub fn mix_period(&mut self, out: &mut [i16]) -> Result<(), MixError> {
        if !out.len().is_multiple_of(2) {
            return Err(MixError::OddLength);
        }
        let frames = out.len() / 2;
        for frame in 0..frames {
            let mut left = 0i32;
            let mut right = 0i32;
            for slot in &mut self.streams {
                let Some(stream) = slot else { continue };
                if let (Some(l), Some(r)) = (stream.queue.pop_front(), stream.queue.pop_front()) {
                    left += (i32::from(l) * i32::from(stream.gain.left)) >> 8;
                    right += (i32::from(r) * i32::from(stream.gain.right)) >> 8;
                }
            }
            let mixed_l = saturate_i16(left);
            let mixed_r = saturate_i16(right);
            if i32::from(mixed_l) != left || i32::from(mixed_r) != right {
                self.saturations += 1;
            }
            out[frame * 2] = mixed_l;
            out[frame * 2 + 1] = mixed_r;
        }
        self.frames_mixed += frames as u64;
        // One underrun per stream that is still running and has no data left
        // after this block.
        for slot in &self.streams {
            if let Some(stream) = slot
                && !stream.finishing
                && stream.queue.is_empty()
            {
                self.underruns += 1;
            }
        }
        Ok(())
    }
}
