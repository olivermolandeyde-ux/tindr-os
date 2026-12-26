// SPDX-License-Identifier: Apache-2.0
//! The desktop's smaller choices, kept as bits so that a session and an undo step carry
//! them as one number. 0 is everything as it comes.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Prefs(u32);

const NO_CLOCK: u32 = 1;
const NO_ICONS: u32 = 2;
const HOUR12: u32 = 4;
const NO_DATE: u32 = 8;
const NATURAL: u32 = 16;
const SPEED_AT: u32 = 5;
const USER_AT: u32 = 7;
const OWN_ARROW: u32 = 1 << 10;
const SIZE_AT: u32 = 11;
const SCALE_AT: u32 = 13;
const LAYOUT_AT: u32 = 15;
const HIGH_CONTRAST: u32 = 1 << 18;
const VOLUME_AT: u32 = 23;
/// The volume there is until one is chosen, in percent.
pub const ORDINARY_VOLUME: u32 = 64;
const NO_START_SOUND: u32 = 1 << 21;
const NO_NOTICE_SOUND: u32 = 1 << 22;
const NO_WIFI: u32 = 1 << 30;
/// Keyboard layouts there are.
pub const LAYOUTS: u32 = 5;
/// Pictures a user can have.
pub const USERS: u32 = 6;

impl Prefs {
    /// Bits nobody knows, and numbers out of range, are dropped.
    pub fn from_bits(bits: u32) -> Self {
        let mut prefs = Prefs(
            bits & (NO_CLOCK
                | NO_ICONS
                | HOUR12
                | NO_DATE
                | NATURAL
                | HIGH_CONTRAST
                | NO_START_SOUND
                | NO_NOTICE_SOUND
                | NO_WIFI),
        );
        prefs.set_speed([1, 0, 2, 1][((bits >> SPEED_AT) & 3) as usize]);
        prefs.set_user((bits >> USER_AT) & 7);
        prefs.set_arrow(u32::from(bits & OWN_ARROW != 0));
        prefs.set_size((bits >> SIZE_AT) & 3);
        prefs.set_scale((bits >> SCALE_AT) & 3);
        prefs.set_layout((bits >> LAYOUT_AT) & 7);
        if let Some(volume) = ((bits >> VOLUME_AT) & 127).checked_sub(1) {
            prefs.set_volume(volume);
        }
        prefs
    }

    pub fn bits(self) -> u32 {
        self.0
    }

    pub fn clock(self) -> bool {
        self.0 & NO_CLOCK == 0
    }
    pub fn icons(self) -> bool {
        self.0 & NO_ICONS == 0
    }
    pub fn hour12(self) -> bool {
        self.0 & HOUR12 != 0
    }
    pub fn date(self) -> bool {
        self.0 & NO_DATE == 0
    }
    pub fn natural(self) -> bool {
        self.0 & NATURAL != 0
    }

    pub fn contrast(self) -> bool {
        self.0 & HIGH_CONTRAST != 0
    }

    /// 0 slow, 1 ordinary, 2 fast. Kept so that 0 bits are ordinary.
    pub fn speed(self) -> u32 {
        [1, 0, 2][(((self.0 >> SPEED_AT) & 3) as usize).min(2)]
    }

    pub fn user(self) -> u32 {
        (self.0 >> USER_AT) & 7
    }

    /// 0 the ordinary arrow, 1 the ZELQA one.
    pub fn arrow(self) -> u32 {
        u32::from(self.0 & OWN_ARROW != 0)
    }

    /// 0 ordinary, 1 large, 2 largest.
    pub fn size(self) -> u32 {
        ((self.0 >> SIZE_AT) & 3).min(2)
    }

    /// How large everything is: 0 as the screen suggests, 1 one to one, 2 doubled.
    pub fn scale(self) -> u32 {
        ((self.0 >> SCALE_AT) & 3).min(2)
    }

    pub fn set_scale(&mut self, scale: u32) {
        let scale = if scale <= 2 { scale } else { 0 };
        self.0 = self.0 & !(3 << SCALE_AT) | scale << SCALE_AT;
    }

    pub fn set_arrow(&mut self, arrow: u32) {
        self.flag(OWN_ARROW, arrow == 1);
    }
    pub fn set_size(&mut self, size: u32) {
        let size = if size <= 2 { size } else { 0 };
        self.0 = self.0 & !(3 << SIZE_AT) | size << SIZE_AT;
    }

    /// The keyboard: 0 Norwegian, then Swedish, Danish, US and UK.
    pub fn layout(self) -> u32 {
        (self.0 >> LAYOUT_AT) & 7
    }

    pub fn set_layout(&mut self, layout: u32) {
        let layout = if layout < LAYOUTS { layout } else { 0 };
        self.0 = self.0 & !(7 << LAYOUT_AT) | layout << LAYOUT_AT;
    }

    /// How loud the sounds are, in percent; 0 is off. Kept one higher, so that 0 bits
    /// are the ordinary volume.
    pub fn volume(self) -> u32 {
        ((self.0 >> VOLUME_AT) & 127)
            .checked_sub(1)
            .unwrap_or(ORDINARY_VOLUME)
    }

    pub fn set_volume(&mut self, volume: u32) {
        let kept = match volume {
            ORDINARY_VOLUME => 0,
            0..=100 => volume + 1,
            _ => 0,
        };
        self.0 = self.0 & !(127 << VOLUME_AT) | kept << VOLUME_AT;
    }

    pub fn start_sound(self) -> bool {
        self.0 & NO_START_SOUND == 0
    }
    pub fn notice_sound(self) -> bool {
        self.0 & NO_NOTICE_SOUND == 0
    }
    pub fn set_start_sound(&mut self, on: bool) {
        self.flag(NO_START_SOUND, !on);
    }
    pub fn set_notice_sound(&mut self, on: bool) {
        self.flag(NO_NOTICE_SOUND, !on);
    }

    pub fn wifi(self) -> bool {
        self.0 & NO_WIFI == 0
    }
    pub fn set_wifi(&mut self, on: bool) {
        self.flag(NO_WIFI, !on);
    }

    fn flag(&mut self, bit: u32, on: bool) {
        self.0 = if on { self.0 | bit } else { self.0 & !bit };
    }
    pub fn set_clock(&mut self, on: bool) {
        self.flag(NO_CLOCK, !on);
    }
    pub fn set_icons(&mut self, on: bool) {
        self.flag(NO_ICONS, !on);
    }
    pub fn set_hour12(&mut self, on: bool) {
        self.flag(HOUR12, on);
    }
    pub fn set_date(&mut self, on: bool) {
        self.flag(NO_DATE, !on);
    }
    pub fn set_natural(&mut self, on: bool) {
        self.flag(NATURAL, on);
    }
    pub fn set_contrast(&mut self, on: bool) {
        self.flag(HIGH_CONTRAST, on);
    }
    pub fn set_speed(&mut self, speed: u32) {
        let kept: u32 = match speed {
            0 => 1,
            2 => 2,
            _ => 0,
        };
        self.0 = self.0 & !(3 << SPEED_AT) | kept << SPEED_AT;
    }
    pub fn set_user(&mut self, user: u32) {
        let user = if user <= USERS { user } else { 0 };
        self.0 = self.0 & !(7 << USER_AT) | user << USER_AT;
    }
}
