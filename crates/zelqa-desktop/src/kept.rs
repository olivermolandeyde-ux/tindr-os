// SPDX-License-Identifier: Apache-2.0
//! The choices that are kept over a restart, as text: one `name=number` to a line, by the
//! names the Settings app knows them by.

use crate::Desktop;
use alloc::format;
use alloc::string::String;
use zelqa_window::setting::{self, NAMES};

/// Not what the machine says about itself, and not which page Settings is on.
const KEPT: [u8; 20] = [
    setting::DARK,
    setting::MOTION,
    setting::TILING,
    setting::NOTICES,
    setting::WALLPAPER,
    setting::CLOCK,
    setting::ICONS,
    setting::HOUR12,
    setting::DATE,
    setting::SPEED,
    setting::NATURAL,
    setting::USER,
    setting::ARROW,
    setting::ARROW_SIZE,
    setting::SCALE,
    setting::LAYOUT,
    setting::CONTRAST,
    setting::VOLUME,
    setting::START_SOUND,
    setting::NOTICE_SOUND,
];

impl Desktop {
    /// The choices as they are now.
    pub fn kept_settings(&self) -> String {
        let now = self.app_settings();
        KEPT.iter()
            .map(|&key| format!("{}={}\n", NAMES[usize::from(key)], now[usize::from(key)]))
            .collect()
    }

    /// Takes choices that were kept. A line that names no choice, or gives one a value it
    /// cannot have, is passed over.
    pub fn take_kept_settings(&mut self, text: &str) {
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let key = KEPT.iter().find(|&&k| NAMES[usize::from(k)] == name);
            if let (Some(&key), Ok(value)) = (key, value.parse()) {
                let now = self.app_settings()[usize::from(key)];
                // A choice that is as it was is not made again: that would be undoable.
                if now != value {
                    self.set_app_setting(key, value);
                }
            }
        }
        // What is only brought back is not something to be heard.
        self.chime = None;
    }
}
