// SPDX-License-Identifier: Apache-2.0
//! Audio service (M18 T5).
//!
//! Publishes a Gate in the Registry as `audio`. Clients queue sources with
//! `PLAY_WAV` and `PLAY_TONE` and start playback with `START` carrying the name
//! of a reply Gate. On `START` the service opens a 16 KiB shared-memory region
//! (four pages: 4 KiB header plus a 3072-frame ring), hands the handle to the
//! `hda` driver with `OPEN`, and mixes 240-frame periods (5 ms at 48 kHz) into
//! the ring. The driver copies 256-frame DMA periods out of the ring.
//!
//! Messages (at most 32 bytes):
//! - `[1, len, path...]`            queue a 48 kHz stereo PCM16 WAV from the initrd
//! - `[2, hz:u16, amp:u16, frames:u32]` queue a sine tone
//! - `[3, len, reply-name...]`      play all queued sources, reply when played
//! - `[4, which, volume]`           play one of the desktop's sounds now, no reply
//!
//! Reply (21 bytes): `[status, frames:u32, underruns:u32, errors:u32,
//! played_periods:u32, mixer_underruns:u32]`; status 0 is success.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{Ordering, fence};
use zelqa_audio::chime::Chime;
use zelqa_audio::mixer::{Gain, Mixer, StreamId};
use zelqa_audio::shm;
use zelqa_audio::signal::Tone;
use zelqa_audio::wav;
use zelqa_rt::{
    close, gate_create, initrd_read, mem_create, mem_map, recv, reg_lookup, reg_register, say,
    send, send_handle, spawn, yield_now,
};

const PERIOD_FRAMES: usize = zelqa_audio::PERIOD_FRAMES;
const SAMPLE_RATE: u32 = zelqa_audio::SAMPLE_RATE;
const WAV_BUFFER_BYTES: usize = 131_072;
const REPLY_BYTES: usize = 21;
const CMD_PLAY_WAV: u8 = 1;
const CMD_PLAY_TONE: u8 = 2;
const CMD_START: u8 = 3;
/// `[4, which, volume]`: one of the desktop's own sounds, played at once, with no reply.
const CMD_CHIME: u8 = 4;
const STATUS_OK: u8 = 0;
const STATUS_ERROR: u8 = 1;

fn shm_rd(off: usize) -> u32 {
    shm::read_u32(shm::USER_VA, off)
}

fn shm_wr(off: usize, value: u32) {
    shm::write_u32(shm::USER_VA, off, value);
}

/// Spins with yields until `f` holds; returns false after about two million
/// attempts.
fn wait_until<F: FnMut() -> bool>(mut f: F) -> bool {
    for _ in 0..2_000_000u32 {
        if f() {
            return true;
        }
        yield_now();
    }
    false
}

enum Kind {
    Wav { samples: Vec<i16>, frames: u32 },
    Tone { hz: u32, amp: i16, frames: u32 },
}

impl Kind {
    fn frames(&self) -> u32 {
        match self {
            Kind::Wav { frames, .. } | Kind::Tone { frames, .. } => *frames,
        }
    }
}

struct Voice {
    kind: VoiceKind,
    frames_left: u32,
    stream: StreamId,
}

enum VoiceKind {
    Wav { samples: Vec<i16>, pos: usize },
    Tone(Tone),
}

impl Voice {
    /// Fills `buf` with up to `frames` stereo frames of this voice.
    fn fill(&mut self, frames: usize, buf: &mut [i16]) {
        match &mut self.kind {
            VoiceKind::Wav { samples, pos } => {
                let start = *pos * 2;
                let count = (frames * 2).min(samples.len().saturating_sub(start));
                buf[..count].copy_from_slice(&samples[start..start + count]);
                *pos += count / 2;
            }
            VoiceKind::Tone(tone) => tone.fill_stereo(&mut buf[..frames * 2]),
        }
    }
}

struct Stats {
    frames: u32,
    underruns: u32,
    errors: u32,
    played: u32,
    mixer_underruns: u64,
    /// Derived upper bound of buffered audio in microseconds at 48 kHz.
    latency_us: u64,
}

struct Service {
    pending: Vec<Kind>,
    error: Option<&'static str>,
    opened: bool,
}

impl Service {
    fn new() -> Self {
        Self {
            pending: Vec::new(),
            error: None,
            opened: false,
        }
    }

    /// Starts a fresh queue after an earlier error so a bad request never
    /// sticks for the rest of the service lifetime.
    fn begin_batch_after_error(&mut self) {
        if self.error.is_some() {
            self.error = None;
            self.pending.clear();
        }
    }

    fn queue_wav(&mut self, path: &str) {
        self.begin_batch_after_error();
        let mut bytes = vec![0u8; WAV_BUFFER_BYTES];
        let n = initrd_read(path, &mut bytes);
        if n >= u64::MAX - 64 {
            self.error = Some("could not read the WAV from the initrd");
            self.pending.clear();
            return;
        }
        let decoded = match wav::decode(&bytes[..n as usize]) {
            Ok(w) => w,
            Err(_) => {
                self.error = Some("could not decode the WAV");
                self.pending.clear();
                return;
            }
        };
        if decoded.sample_rate != SAMPLE_RATE || decoded.channels != 2 {
            self.error = Some("WAV must be 48 kHz stereo");
            self.pending.clear();
            return;
        }
        if decoded.format != wav::SampleFormat::Pcm || decoded.bits_per_sample != 16 {
            self.error = Some("WAV must be 16-bit PCM");
            self.pending.clear();
            return;
        }
        let frames = decoded.frames() as u32;
        if frames == 0 {
            self.error = Some("WAV has no frames");
            self.pending.clear();
            return;
        }
        self.pending.push(Kind::Wav {
            samples: decoded.samples,
            frames,
        });
    }

    fn queue_tone(&mut self, hz: u32, amp: i16, frames: u32) {
        self.begin_batch_after_error();
        if !(20..=20_000).contains(&hz) || frames == 0 || frames > SAMPLE_RATE * 8 || amp == 0 {
            self.error = Some("tone parameters are out of range");
            self.pending.clear();
            return;
        }
        self.pending.push(Kind::Tone { hz, amp, frames });
    }

    /// Opens the shared region and hands it to the HD Audio driver once.
    fn open_shared(&mut self) -> Result<(), &'static str> {
        if self.opened {
            return Ok(());
        }
        // The driver registers its Gate after its startup self-test, which can
        // finish after this service starts; wait for it.
        let mut driver = reg_lookup("hda");
        if driver >= u64::MAX - 64 {
            wait_until(|| {
                driver = reg_lookup("hda");
                driver < u64::MAX - 64
            });
        }
        if driver >= u64::MAX - 64 {
            return Err("hda driver is not registered");
        }
        let mem = mem_create(shm::SHARED_PAGES);
        if mem >= u64::MAX - 64 {
            let _ = close(driver);
            return Err("could not create the shared audio memory");
        }
        let rc = mem_map(mem, shm::USER_VA);
        if rc != 0 {
            let _ = close(mem);
            let _ = close(driver);
            return Err("could not map the shared audio memory");
        }
        // Initialize the whole header word by word.
        shm_wr(shm::OFF_MAGIC, shm::MAGIC);
        shm_wr(shm::OFF_STATE, shm::STATE_STOPPED);
        shm_wr(shm::OFF_WRITE_FRAMES, 0);
        shm_wr(shm::OFF_READ_FRAMES, 0);
        shm_wr(shm::OFF_PLAYED_PERIODS, 0);
        shm_wr(shm::OFF_UNDERRUNS, 0);
        shm_wr(shm::OFF_ERRORS, 0);
        shm_wr(shm::OFF_RING_FRAMES, shm::RING_FRAMES as u32);
        shm_wr(shm::OFF_PERIOD_FRAMES, shm::PERIOD_FRAMES as u32);
        fence(Ordering::SeqCst);
        let sent = send_handle(driver, b"OPEN", mem);
        let _ = close(driver);
        if sent >= u64::MAX - 64 {
            return Err("could not hand the shared memory to the hda driver");
        }
        self.opened = true;
        Ok(())
    }

    /// Mixes all pending sources into the ring for the driver.
    fn play(&mut self) -> Result<Stats, &'static str> {
        if let Some(why) = self.error.take() {
            self.pending.clear();
            return Err(why);
        }
        let sources = core::mem::take(&mut self.pending);
        if sources.is_empty() {
            return Err("no audio sources are queued");
        }
        let total = sources.iter().map(Kind::frames).max().unwrap_or(0);
        if total == 0 {
            return Err("audio sources are empty");
        }
        self.open_shared()?;
        let played_base = shm_rd(shm::OFF_PLAYED_PERIODS);
        let underruns_base = shm_rd(shm::OFF_UNDERRUNS);
        let errors_base = shm_rd(shm::OFF_ERRORS);

        let mut mixer = match Mixer::new(zelqa_audio::DEFAULT_CAPACITY_FRAMES) {
            Ok(m) => m,
            Err(_) => return Err("could not create the mixer"),
        };
        let mut voices: Vec<Voice> = Vec::new();
        for source in sources {
            let stream = match mixer.open(Gain::UNITY) {
                Ok(s) => s,
                Err(_) => return Err("could not open a mixer stream"),
            };
            let (kind, frames) = match source {
                Kind::Wav { samples, frames } => (
                    VoiceKind::Wav { samples, pos: 0 },
                    frames,
                ),
                Kind::Tone { hz, amp, frames } => {
                    (VoiceKind::Tone(Tone::new(hz, SAMPLE_RATE, amp)), frames)
                }
            };
            voices.push(Voice {
                kind,
                frames_left: frames,
                stream,
            });
        }

        let periods = total.div_ceil(PERIOD_FRAMES as u32);
        let mut write = shm_rd(shm::OFF_WRITE_FRAMES);
        let start_write = write;
        let mut started = false;
        let mut max_ring_frames = 0u32;
        let mut stem = [0i16; PERIOD_FRAMES * 2];
        let mut pcm = [0i16; PERIOD_FRAMES * 2];

        for _ in 0..periods {
            // Top each voice up to one queued period so the mixer never
            // underruns while the stream is running.
            for voice in &mut voices {
                if voice.frames_left == 0 {
                    continue;
                }
                // Keep two periods queued: one plays now, one plays next
                // period, so the mixer never runs dry mid-stream.
                let target = (PERIOD_FRAMES * 2) as u32;
                let mut queued = match mixer.queued_frames(voice.stream) {
                    Ok(q) => q as u32,
                    Err(_) => return Err("mixer stream state is invalid"),
                };
                while queued < target && voice.frames_left > 0 {
                    let want = (target - queued).min(PERIOD_FRAMES as u32);
                    let n = want.min(voice.frames_left) as usize;
                    stem[..n * 2].fill(0);
                    voice.fill(n, &mut stem);
                    let mut written = 0usize;
                    while written < n * 2 {
                        match mixer.write(voice.stream, &stem[written..n * 2]) {
                            Ok(0) => return Err("mixer queue refused samples"),
                            Ok(k) => written += k,
                            Err(_) => return Err("mixer write failed"),
                        }
                    }
                    queued += n as u32;
                    voice.frames_left -= n as u32;
                    if voice.frames_left == 0 {
                        if mixer.finish(voice.stream).is_err() {
                            return Err("mixer finish failed");
                        }
                    }
                }
            }
            if mixer.mix_period(&mut pcm).is_err() {
                return Err("mixer period failed");
            }

            // Pace the producer: keep at most two 240-frame periods (10 ms)
            // queued in the ring so playback latency stays low.
            let mut read = shm_rd(shm::OFF_READ_FRAMES);
            if !wait_until(|| {
                read = shm_rd(shm::OFF_READ_FRAMES);
                fence(Ordering::SeqCst);
                let ahead = write.wrapping_sub(read) as usize;
                ahead <= PERIOD_FRAMES && shm::free_frames(write, read) >= PERIOD_FRAMES
            }) {
                return Err("shared ring did not drain");
            }
            for i in 0..PERIOD_FRAMES {
                shm::write_frame(shm::USER_VA, write.wrapping_add(i as u32), pcm[i * 2], pcm[i * 2 + 1]);
            }
            fence(Ordering::SeqCst);
            write = write.wrapping_add(PERIOD_FRAMES as u32);
            shm_wr(shm::OFF_WRITE_FRAMES, write);
            max_ring_frames = max_ring_frames.max(write.wrapping_sub(read));

            if !started && write.wrapping_sub(start_write) >= (PERIOD_FRAMES * 2) as u32 {
                // Start the DMA stream once two 5 ms mixer periods are buffered.
                fence(Ordering::SeqCst);
                shm_wr(shm::OFF_STATE, shm::STATE_RUN);
                started = true;
            }
        }

        // Wait until the driver has copied every frame out of the ring, then
        // ask it to drain what is already in DMA periods and stop.
        if !wait_until(|| shm_rd(shm::OFF_READ_FRAMES) == write) {
            return Err("audio driver did not consume the stream");
        }
        fence(Ordering::SeqCst);
        shm_wr(shm::OFF_STATE, shm::STATE_STOP);
        if !wait_until(|| shm_rd(shm::OFF_STATE) == shm::STATE_STOPPED) {
            return Err("audio driver did not acknowledge the stop");
        }
        fence(Ordering::SeqCst);
        // Report per-session totals: the header counters persist across
        // sessions in the same shared region.
        let played = shm_rd(shm::OFF_PLAYED_PERIODS).wrapping_sub(played_base);
        let underruns = shm_rd(shm::OFF_UNDERRUNS).wrapping_sub(underruns_base);
        let errors = shm_rd(shm::OFF_ERRORS).wrapping_sub(errors_base);
        // Derived upper bound on playback latency during this stream: the
        // largest ring occupancy observed plus the four 256-frame DMA periods
        // the driver may hold ahead of the codec and the 480-frame mixer
        // lookahead (two 240-frame periods). This is a frame-count bound, not
        // a wall-clock measurement.
        let dma_frames = shm::DMA_PERIODS * shm::PERIOD_FRAMES as u32;
        let lookahead_frames = (PERIOD_FRAMES * 2) as u32;
        let buffered_max = max_ring_frames
            .saturating_add(dma_frames)
            .saturating_add(lookahead_frames);
        let buffered_us = u64::from(buffered_max) * 1_000_000 / u64::from(SAMPLE_RATE);
        let mixer_underruns = mixer.underruns();
        mixer.clear();
        Ok(Stats {
            frames: total,
            underruns,
            errors,
            played,
            mixer_underruns,
            latency_us: buffered_us,
        })
    }
}

fn reply(reply_name: &str, status: u8, stats: Option<&Stats>) {
    let gate = reg_lookup(reply_name);
    if gate >= u64::MAX - 64 {
        return;
    }
    let mut msg = [0u8; REPLY_BYTES];
    msg[0] = status;
    if let Some(s) = stats {
        msg[1..5].copy_from_slice(&s.frames.to_le_bytes());
        msg[5..9].copy_from_slice(&s.underruns.to_le_bytes());
        msg[9..13].copy_from_slice(&s.errors.to_le_bytes());
        msg[13..17].copy_from_slice(&s.played.to_le_bytes());
        let mixed = (s.mixer_underruns as u32).to_le_bytes();
        msg[17..21].copy_from_slice(&mixed);
    }
    let _ = send(gate, &msg);
    let _ = close(gate);
}

fn parse_name<'a>(buf: &'a [u8], len: usize) -> Option<&'a str> {
    if buf.len() < 2 + len {
        return None;
    }
    core::str::from_utf8(&buf[2..2 + len]).ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(a0: u64, _a1: u64, _a2: u64) -> i32 {
    let gate = gate_create();
    if gate >= u64::MAX - 64 {
        say("audio-bad: could not create the audio gate\n");
        zelqa_rt::exit_now(1);
    }
    if reg_register("audio", gate) != 0 {
        say("audio-bad: could not register the audio gate\n");
        zelqa_rt::exit_now(1);
    }
    say("audio-ready\n");

    // M18 test mode: the kernel passes bit 33 through Hearth. Start the test
    // client; it is not an always-on manifest service.
    if a0 & (1u64 << 33) != 0 {
        let supervisor = gate_create();
        if supervisor < u64::MAX - 64 {
            let id = spawn("programs/audiotest.elf", supervisor, 0);
            if id >= u64::MAX - 64 {
                let _ = close(supervisor);
                say("audio-bad: could not spawn the audio test client\n");
            }
        }
    }

    let mut service = Service::new();
    loop {
        let mut buf = [0u8; 32];
        let n = recv(gate, &mut buf);
        if n >= u64::MAX - 64 {
            say("audio-bad: gate receive failed\n");
            zelqa_rt::exit_now(1);
        }
        let n = n as usize;
        if n < 2 {
            continue;
        }
        match buf[0] {
            CMD_PLAY_WAV => {
                let len = usize::from(buf[1]);
                if let Some(path) = parse_name(&buf[..n], len) {
                    service.queue_wav(path);
                }
            }
            CMD_PLAY_TONE => {
                if n < 9 {
                    continue;
                }
                let hz = u32::from(u16::from_le_bytes([buf[1], buf[2]]));
                let amp = u16::from_le_bytes([buf[3], buf[4]]) as i16;
                let frames = u32::from_le_bytes([buf[5], buf[6], buf[7], buf[8]]);
                service.queue_tone(hz, amp, frames);
            }
            CMD_CHIME => {
                if n < 3 {
                    continue;
                }
                let Some(chime) = Chime::from_number(buf[1]) else {
                    continue;
                };
                let samples = chime.samples(buf[2]);
                if samples.is_empty() {
                    continue;
                }
                service.begin_batch_after_error();
                let frames = (samples.len() / 2) as u32;
                service.pending.push(Kind::Wav { samples, frames });
                match service.play() {
                    Ok(_) => say("audio: chime played\n"),
                    Err(why) => {
                        say("audio: chime not played: ");
                        say(why);
                        say("\n");
                        // A driver that was started again knows nothing of the memory
                        // it was handed: a fresh service hands it over anew.
                        if service.opened {
                            zelqa_rt::exit_now(1);
                        }
                    }
                }
            }
            CMD_START => {
                let len = usize::from(buf[1]);
                let Some(reply_name) = parse_name(&buf[..n], len) else {
                    continue;
                };
                let mut owned = [0u8; 32];
                let name_len = reply_name.len().min(owned.len());
                owned[..name_len].copy_from_slice(&reply_name.as_bytes()[..name_len]);
                let Ok(reply_name) = core::str::from_utf8(&owned[..name_len]) else {
                    continue;
                };
                match service.play() {
                    Ok(stats) => {
                        let line = alloc::format!(
                            "audio-stats frames={} underruns={} errors={} played={} mixed={} latency_us={}\n",
                            stats.frames,
                            stats.underruns,
                            stats.errors,
                            stats.played,
                            stats.mixer_underruns,
                            stats.latency_us
                        );
                        say(&line);
                        reply(reply_name, STATUS_OK, Some(&stats));
                    }
                    Err(why) => {
                        say(&alloc::format!("audio-error: {why}\n"));
                        reply(reply_name, STATUS_ERROR, None);
                    }
                }
            }
            _ => {}
        }
    }
}
