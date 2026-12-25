// SPDX-License-Identifier: Apache-2.0
//! The desktop's own sounds, made from a few tones: no files to carry.

use alloc::vec::Vec;

use crate::SAMPLE_RATE;
use crate::signal::Tone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chime {
    /// The desktop is ready.
    Start,
    /// Something is said to the user.
    Notice,
}

/// Each note: its pitch and how long it lasts.
const START: &[(u32, u32)] = &[(523, 90), (659, 90), (784, 240)];
const NOTICE: &[(u32, u32)] = &[(880, 70), (1175, 180)];
/// How long a note takes to reach full strength, so that it does not click.
const ATTACK: u32 = SAMPLE_RATE / 200;
/// The loudest volume there is, in percent; 0 is silent.
pub const LOUDEST: u8 = 100;
/// The volume there is until one is chosen.
pub const ORDINARY: u8 = 64;
const LOUDEST_PEAK: i32 = 11_000;

impl Chime {
    pub fn from_number(number: u8) -> Option<Self> {
        match number {
            0 => Some(Chime::Start),
            1 => Some(Chime::Notice),
            _ => None,
        }
    }

    pub fn number(self) -> u8 {
        match self {
            Chime::Start => 0,
            Chime::Notice => 1,
        }
    }

    /// The sound as interleaved stereo frames; nothing at volume 0.
    pub fn samples(self, volume: u8) -> Vec<i16> {
        let notes = match self {
            Chime::Start => START,
            Chime::Notice => NOTICE,
        };
        // The ear hears strength unevenly: squared, the middle of the way sounds it.
        let part = i32::from(volume.min(LOUDEST));
        let peak = LOUDEST_PEAK * part * part / (i32::from(LOUDEST) * i32::from(LOUDEST));
        let mut out = Vec::new();
        if peak == 0 {
            return out;
        }
        for &(hz, ms) in notes {
            let frames = SAMPLE_RATE / 1000 * ms;
            let mut tone = Tone::new(hz, SAMPLE_RATE, peak as i16);
            for frame in 0..frames {
                // Up over the attack, then down to nothing at the end of the note.
                let strength = if frame < ATTACK {
                    frame * 1024 / ATTACK
                } else {
                    (frames - frame) * 1024 / (frames - ATTACK)
                };
                let sample = (i32::from(tone.next_sample()) * strength as i32 / 1024) as i16;
                out.push(sample);
                out.push(sample);
            }
        }
        out
    }
}
