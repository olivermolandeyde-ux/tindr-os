// SPDX-License-Identifier: Apache-2.0
//! The desktop's sounds, sent to the audio service. Nothing here waits: a sound that
//! cannot be handed over is dropped.

use zelqa_desktop::Desktop;
use zelqa_rt::{close, reg_lookup, try_send, uptime_ns};

const CHIME: u8 = 4;
const START: u8 = 0;
/// How long after starting the sound card and the service are waited for.
const WAIT_NS: u64 = 10_000_000_000;

#[derive(Default)]
pub struct Sound {
    service: Option<u64>,
}

impl Sound {
    /// Whether the sound card may still turn up.
    pub fn seeking(&self, started: u64) -> bool {
        self.service.is_none() && uptime_ns() - started < WAIT_NS
    }

    /// Looks for the sound card while it may come, and sends the sound that is due.
    /// `true` when what is known about the machine changed.
    /// While a pointer button is held nothing new is sent: what is dragged is heard
    /// when it is let go.
    pub fn go(&mut self, desktop: &mut Desktop, started: u64, held: bool) -> bool {
        let mut found = false;
        if self.seeking(started) {
            // The driver gives its name only when the card has answered it.
            let driver = reg_lookup("hda");
            if driver < u64::MAX - 64 {
                let _ = close(driver);
                let service = reg_lookup("audio");
                if service < u64::MAX - 64 {
                    self.service = Some(service);
                    found = true;
                }
            }
        }
        if found {
            desktop.found_sound_card();
            // The start is heard instead of whatever was said while starting.
            let _ = desktop.take_chime();
            let volume = desktop.start_volume();
            if volume > 0 {
                self.send(START, volume);
            }
        } else if !held && let Some((chime, volume)) = desktop.take_chime() {
            self.send(chime, volume);
        }
        found
    }

    fn send(&self, chime: u8, volume: u8) {
        if let Some(service) = self.service {
            let _ = try_send(service, &[CHIME, chime, volume]);
        }
    }
}
