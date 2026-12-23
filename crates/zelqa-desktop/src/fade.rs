// SPDX-License-Identifier: Apache-2.0
//! A window that is opened comes in over a short time, not all at once. Only the picture
//! is faded: the window takes clicks and keys from the start.

use crate::Desktop;
use alloc::vec::Vec;
use zelqa_gfx::{Rect, mix};

/// How long a window takes to come in.
pub const FADE_NS: u64 = 150_000_000;
/// How often the picture is drawn again while it does.
pub const FRAME_NS: u64 = 16_000_000;
/// The room around a window that its shadow takes, at scale 1.
const SHADOW: i32 = 32;

/// What was on the screen where a window is coming in.
#[derive(Debug)]
pub struct Fade {
    pub rect: Rect,
    before: Vec<u32>,
    start: u64,
}

impl Fade {
    /// Keeps what `scene`, `width` pixels wide, has in `rect` before the window is drawn.
    pub fn new(scene: &[u32], width: usize, rect: Rect, now: u64) -> Self {
        let mut before = Vec::with_capacity((rect.w * rect.h) as usize);
        for y in rect.y..rect.y + rect.h {
            let from = y as usize * width + rect.x as usize;
            before.extend_from_slice(&scene[from..from + rect.w as usize]);
        }
        Self {
            rect,
            before,
            start: now,
        }
    }

    /// Writes into `back` what is to be seen at `now`, between what was there and what
    /// `scene` has there now. True when the window is all there.
    pub fn draw(&self, back: &mut [u32], scene: &[u32], width: usize, now: u64) -> bool {
        let gone = now.saturating_sub(self.start).min(FADE_NS);
        let alpha = (gone * 255 / FADE_NS) as u8;
        let r = self.rect;
        let mut before = self.before.iter();
        for y in r.y..r.y + r.h {
            let from = y as usize * width + r.x as usize;
            let row = from..from + r.w as usize;
            for (to, &new) in back[row.clone()].iter_mut().zip(&scene[row]) {
                let old = before.next().copied().unwrap_or(new);
                *to = mix(old, new, alpha);
            }
        }
        gone >= FADE_NS
    }
}

impl Desktop {
    /// The number of the newest window there has been.
    pub fn newest_window(&self) -> u32 {
        self.next_id.saturating_sub(1)
    }

    /// Where on the screen a window opened since window `seen` is, with its shadow, when
    /// it is to be faded in: none when animations are off.
    pub fn window_to_fade(&self, seen: u32) -> Option<Rect> {
        if !self.animations {
            return None;
        }
        let (w, h) = self.viewport();
        let k = self.k();
        let (_, r) = self
            .window_rects((w, h), k)
            .into_iter()
            .find(|(window, _)| window.id > seen)?;
        let by = SHADOW * k;
        let (x, y) = ((r.x - by).max(0), (r.y - by).max(0));
        let (right, bottom) = ((r.x + r.w + by).min(w), (r.y + r.h + by).min(h));
        (right > x && bottom > y).then(|| Rect::new(x, y, right - x, bottom - y))
    }
}
