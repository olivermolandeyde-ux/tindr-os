// SPDX-License-Identifier: Apache-2.0
//! The desktop's own sounds, from the recordings in `assets/sounds` (48 kHz, 16-bit
//! stereo), made as loud as chosen.

use alloc::vec::Vec;

use crate::wav;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chime {
    /// The desktop is ready.
    Start,
    /// Something is said to the user.
    Notice,
}

const START: &[u8] = include_bytes!("../../../assets/sounds/start.wav");
const NOTICE: &[u8] = include_bytes!("../../../assets/sounds/notice.wav");
/// The loudest volume there is, in percent: the recording as it is. 0 is silent.
pub const LOUDEST: u8 = 100;
/// The volume there is until one is chosen.
pub const ORDINARY: u8 = 64;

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
        // The ear hears strength unevenly: squared, the middle of the way sounds it.
        let part = i32::from(volume.min(LOUDEST));
        if part == 0 {
            return Vec::new();
        }
        let file = match self {
            Chime::Start => START,
            Chime::Notice => NOTICE,
        };
        let Ok(recording) = wav::decode(file) else {
            return Vec::new();
        };
        let whole = i32::from(LOUDEST) * i32::from(LOUDEST);
        let mut samples = recording.samples;
        for sample in &mut samples {
            *sample = (i32::from(*sample) * (part * part) / whole) as i16;
        }
        samples
    }
}
