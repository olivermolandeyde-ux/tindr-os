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
//! The accessors use volatile accesses and expect the caller to add fences
//! around the counter hand-offs.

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
/// Cyclic DMA periods the driver queues ahead of the codec.
pub const DMA_PERIODS: u32 = 4;
/// Total shared region size in bytes.
pub const SHARED_BYTES: usize = HEADER_BYTES + RING_FRAMES * FRAME_BYTES;
/// Fixed user address where the driver and the audio service map the region
/// (the kernel's `MEM_VA` slot).
pub const USER_VA: u64 = 0x0000_0040_0020_0000;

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
/// DMA periods completed by the driver (monotonic).
pub const OFF_PLAYED_PERIODS: usize = 16;
/// Times a running driver refilled a period while the ring was empty.
pub const OFF_UNDERRUNS: usize = 20;
/// HD Audio stream errors seen by the driver (FIFOE/DESE/timeouts).
pub const OFF_ERRORS: usize = 24;
/// Constant ring capacity, written once by the service.
pub const OFF_RING_FRAMES: usize = 28;
/// Constant DMA period length, written once by the service.
pub const OFF_PERIOD_FRAMES: usize = 32;

/// Byte offset of `frame` inside the mapped shared region; the ring starts
/// after the header and wraps around at [`RING_FRAMES`].
pub fn frame_offset(frame: u32) -> usize {
    HEADER_BYTES + ring_index(frame) * FRAME_BYTES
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

/// Volatile 32-bit read at `base + off`.
pub fn read_u32(base: u64, off: usize) -> u32 {
    // SAFETY: callers pass offsets of header words inside a mapped region.
    unsafe { core::ptr::read_volatile((base + off as u64) as *const u32) }
}

/// Volatile 32-bit write at `base + off`.
pub fn write_u32(base: u64, off: usize, value: u32) {
    // SAFETY: callers pass offsets of header words inside a mapped region.
    unsafe { core::ptr::write_volatile((base + off as u64) as *mut u32, value) }
}

/// Volatile signed 16-bit read at `base + off`.
pub fn read_u16(base: u64, off: usize) -> i16 {
    // SAFETY: callers pass 2-byte aligned sample offsets inside a mapped ring.
    unsafe { core::ptr::read_volatile((base + off as u64) as *const i16) }
}

/// Volatile 16-bit write at `base + off`.
pub fn write_u16(base: u64, off: usize, value: i16) {
    // SAFETY: callers pass 2-byte aligned sample offsets inside a mapped ring.
    unsafe { core::ptr::write_volatile((base + off as u64) as *mut i16, value) }
}

/// Volatile 8-bit read at `base + off`.
pub fn read_u8(base: u64, off: usize) -> u8 {
    // SAFETY: callers pass byte offsets inside a mapped ring.
    unsafe { core::ptr::read_volatile((base + off as u64) as *const u8) }
}

/// Writes one stereo frame into the ring at `base`.
pub fn write_frame(base: u64, frame: u32, left: i16, right: i16) {
    let off = frame_offset(frame);
    write_u16(base, off, left);
    write_u16(base, off + 2, right);
}
