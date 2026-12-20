// SPDX-License-Identifier: Apache-2.0
//! Audio test client (M18 T5).
//!
//! Spawned by the audio service only in the `test=audio` boot. It first checks
//! the error paths: a `START` with nothing queued must fail, and an invalid
//! tone followed by `START` must fail without poisoning later requests. Then it
//! queues the 48 kHz stereo WAV fixture from the initrd and two sine tones
//! (440 Hz and 660 Hz, amplitude 4000, 12 000 frames each), starts playback and
//! checks the reply from the service. It logs `audio-ok` on success and
//! `audio-bad` on failure.

#![no_std]
#![no_main]

use zelqa_rt::{close, gate_create, recv, reg_lookup, reg_register, say, send, yield_now};

const WAV_PATH: &str = "media/zelqa-demo.wav";
const REPLY_NAME: &str = "audiotest-reply";
const WAV_FRAMES: u32 = 24_000;
const TONE_FRAMES: u32 = 12_000;
const TONE_AMP: u16 = 4_000;

fn send_msg(gate: u64, msg: &[u8]) -> bool {
    let rc = send(gate, msg);
    rc < u64::MAX - 64 && rc as usize == msg.len()
}

fn send_start(audio: u64) -> bool {
    let mut start = [0u8; 32];
    start[0] = 3;
    start[1] = REPLY_NAME.len() as u8;
    start[2..2 + REPLY_NAME.len()].copy_from_slice(REPLY_NAME.as_bytes());
    send_msg(audio, &start[..2 + REPLY_NAME.len()])
}

fn recv_reply(reply: u64) -> Option<[u8; 32]> {
    let mut buf = [0u8; 32];
    let n = recv(reply, &mut buf);
    if n >= u64::MAX - 64 || n < 21 {
        return None;
    }
    Some(buf)
}

fn fail(line: &str) -> ! {
    let _ = zelqa_rt::write(line.as_bytes());
    zelqa_rt::exit_now(1)
}

fn tone_msg(hz: u16, amp: u16, frames: u32) -> [u8; 9] {
    let mut tone = [0u8; 9];
    tone[0] = 2;
    tone[1..3].copy_from_slice(&hz.to_le_bytes());
    tone[3..5].copy_from_slice(&amp.to_le_bytes());
    tone[5..9].copy_from_slice(&frames.to_le_bytes());
    tone
}

#[unsafe(no_mangle)]
pub extern "C" fn zelqa_main(_a0: u64, _a1: u64, _a2: u64) -> i32 {
    let reply = gate_create();
    if reply >= u64::MAX - 64 {
        fail("audio-bad: no reply gate\n");
    }
    if reg_register(REPLY_NAME, reply) != 0 {
        fail("audio-bad: could not register the reply gate\n");
    }

    let mut audio = 0u64;
    for _ in 0..10_000u32 {
        audio = reg_lookup("audio");
        if audio < u64::MAX - 64 {
            break;
        }
        yield_now();
    }
    if audio >= u64::MAX - 64 {
        fail("audio-bad: audio service is not registered\n");
    }

    // Error path 1: START without queued sources must be rejected.
    if !send_start(audio) {
        fail("audio-bad: START was not accepted\n");
    }
    let Some(first) = recv_reply(reply) else {
        fail("audio-bad: no reply for the empty START\n");
    };
    if first[0] != 1 {
        fail("audio-bad: START without sources was not rejected\n");
    }

    // Error path 2: an invalid tone (zero amplitude) must fail the batch, and
    // the next valid request must start a clean batch.
    if !send_msg(audio, &tone_msg(440, 0, 1_000)) {
        fail("audio-bad: bad PLAY_TONE was not accepted\n");
    }
    if !send_start(audio) {
        fail("audio-bad: START after a bad tone was not accepted\n");
    }
    let Some(second) = recv_reply(reply) else {
        fail("audio-bad: no reply for the bad tone START\n");
    };
    if second[0] != 1 {
        fail("audio-bad: an invalid tone was not rejected\n");
    }

    // Normal path: WAV fixture plus two tones.
    let mut play_wav = [0u8; 32];
    play_wav[0] = 1;
    play_wav[1] = WAV_PATH.len() as u8;
    play_wav[2..2 + WAV_PATH.len()].copy_from_slice(WAV_PATH.as_bytes());
    if !send_msg(audio, &play_wav[..2 + WAV_PATH.len()]) {
        fail("audio-bad: PLAY_WAV was not accepted\n");
    }
    for hz in [440u16, 660u16] {
        if !send_msg(audio, &tone_msg(hz, TONE_AMP, TONE_FRAMES)) {
            fail("audio-bad: PLAY_TONE was not accepted\n");
        }
    }
    if !send_start(audio) {
        fail("audio-bad: START was not accepted\n");
    }
    let Some(buf) = recv_reply(reply) else {
        fail("audio-bad: no reply from the audio service\n");
    };
    let status = buf[0];
    let frames = u32::from_le_bytes([buf[1], buf[2], buf[3], buf[4]]);
    let underruns = u32::from_le_bytes([buf[5], buf[6], buf[7], buf[8]]);
    let errors = u32::from_le_bytes([buf[9], buf[10], buf[11], buf[12]]);
    let played = u32::from_le_bytes([buf[13], buf[14], buf[15], buf[16]]);
    let mixed_underruns = u32::from_le_bytes([buf[17], buf[18], buf[19], buf[20]]);
    let _ = close(audio);
    let _ = close(reply);

    if status != 0 {
        fail("audio-bad: the audio service reported an error\n");
    }
    if frames != WAV_FRAMES || underruns != 0 || errors != 0 || mixed_underruns != 0 {
        fail("audio-bad: stream statistics are wrong\n");
    }
    if played < WAV_FRAMES / 256 {
        fail("audio-bad: too few DMA periods played\n");
    }
    say("audio-ok\n");
    zelqa_rt::exit_now(0)
}
