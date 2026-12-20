// SPDX-License-Identifier: Apache-2.0
//! Shared-memory protocol between the audio service and the HD Audio driver.
//!
//! One 16 KiB shared region (four 4 KiB pages, the kernel's `MAX_MEM_PAGES`)
//! holds a 4 KiB header page followed by a 12 KiB ring of interleaved stereo
//! 16-bit frames. The service is the producer: it mixes 240-frame periods
//! into the ring and advances `write_frames`. The driver is the consumer: it
//! copies up to 256 frames per DMA period into its own cyclic buffer and
//! advances `read_frames`. Both counters are monotonic frame counts; the ring
//! index is `counter % RING_FRAMES`.
//!
//! All header fields are 32-bit little-endian words at fixed byte offsets.
//! Accessors here are plain integer helpers; the service and the driver wrap
//! them in volatile reads and writes with fences.

/// Magic word in the header: ASCII "ZLQA".
pub const MAGIC: u32 = 0x5a4c_5141;
/// Pages in the shared region.
pub const SHARED_PAGES: u64 = 4;
/// Header bytes at the start of the region.
pub const HEADER_BYTES: usize = 4096;
/// Bytes in one interleaved stereo 16-bit frame.
pub const FRAME_BYTES: usize = 4;
/// Ring capacity in frames: 3072 frames (64 ms at 48 kHz).
pub const RING_FRAMES: usize = 3072;
/// DMA period length in frames: 256 frames = 5.33 ms, 1024 bytes (a multiple
/// of the HD Audio 128-byte buffer alignment).
pub const PERIOD_FRAMES: usize = 256;
/// Total shared region size in bytes.
pub const SHARED_BYTES: usize = HEADER_BYTES + RING_FRAMES * FRAME_BYTES;

/// Stream stopped; the driver is waiting for `RUN`.
pub const STATE_STOPPED: u32 = 0;
/// Stream running: the driver copies frames from the ring into DMA periods.
pub const STATE_RUN: u32 = 1;
/// The service asks the driver to drain what it already copied and stop.
pub const STATE_STOP: u32 = 2;

/// Header byte offsets of the 32-bit words.
pub const OFF_MAGIC: usize = 0;
pub const OFF_STATE: usize = 4;
/// Frames mixed into the ring by the service (monotonic).
pub const OFF_WRITE_FRAMES: usize = 8;
/// Frames copied out of the ring into DMA periods by the driver (monotonic).
pub const OFF_READ_FRAMES: usize = 12;
/// DMA periods completed by the driver.
pub const OFF_PLAYED_PERIODS: usize = 16;
/// Times a running driver refilled a period while the ring was empty.
pub const OFF_UNDERRUNS: usize = 20;
/// HD Audio stream errors seen by the driver (FIFOE/DESE/timeouts).
pub const OFF_ERRORS: usize = 24;
/// Constant ring capacity, written once by the service.
pub const OFF_RING_FRAMES: usize = 28;
/// Constant DMA period length, written once by the service.
pub const OFF_PERIOD_FRAMES: usize = 32;

/// Byte offset of `frame` inside the shared region (ring starts after the header).
pub fn frame_offset(frame: u32) -> Option<usize> {
    let slot = (frame as usize) % RING_FRAMES;
    let offset = HEADER_BYTES + slot * FRAME_BYTES;
    if offset + FRAME_BYTES <= SHARED_BYTES {
        Some(offset)
    } else {
        None
    }
}

/// Ring index of a monotonic frame counter.
pub fn ring_index(frame: u32) -> usize {
    (frame as usize) % RING_FRAMES
}

/// Free frames in the ring for the given counters, capped at [`RING_FRAMES`].
pub fn free_frames(write_frames: u32, read_frames: u32) -> usize {
    let used = write_frames.wrapping_sub(read_frames) as usize;
    RING_FRAMES.saturating_sub(used.min(RING_FRAMES))
}
