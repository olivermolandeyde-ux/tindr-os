// SPDX-License-Identifier: Apache-2.0
//! The list that opens under a `<select>` of a web page: where it is, which of the
//! choices are seen, and where one is in it.

use alloc::string::String;
use alloc::vec::Vec;

use zelqa_gfx::Rect;

use crate::paint::CHOICE_H;

/// What of the list's width is not for a name: its edges, the mark's and the bar's.
const EDGES: i32 = 32;

/// How much room a name has in a list `wide` pixels wide.
pub(crate) fn room_for_name(wide: i32, k: i32) -> i32 {
    wide - EDGES * k
}

/// Something the reader is told about a field of a web page, until they do something.
#[derive(Debug, Clone)]
pub(crate) struct Tip {
    /// The node of the web page, the place of the field in that page, and where it is in
    /// the window.
    pub node: i32,
    pub at: usize,
    pub field: Rect,
    pub words: String,
}

impl Tip {
    /// Where it stands in a window `w` by `h`, when its words are `wide`: under the field,
    /// or over it where there is no room.
    pub fn frame(&self, wide: i32, (w, h, k): (i32, i32, i32)) -> Rect {
        let (wide, high) = ((wide + 48 * k).min(w - 16 * k), 36 * k);
        let below = self.field.y + self.field.h + 6 * k;
        let y = match below + high + 8 * k <= h {
            true => below,
            false => self.field.y - high - 6 * k,
        };
        let x = self.field.x.min(w - wide - 8 * k).max(8 * k);
        Rect::new(x, y, wide, high)
    }
}

/// An open list of choices.
#[derive(Debug, Clone)]
pub(crate) struct Menu {
    /// The node of the web page, and the place of the field in that page.
    pub node: i32,
    pub at: usize,
    /// Where the field stands in the window.
    pub field: Rect,
    /// What the choices are called, and whether each can be taken.
    pub choices: Vec<(String, bool)>,
    /// The choice that is marked, and the first one seen.
    pub on: usize,
    pub first: usize,
    /// How wide the widest of them is written.
    pub widest: i32,
}

impl Menu {
    /// How many fit in `high` pixels, with the edges of the list.
    fn fit(high: i32, k: i32) -> usize {
        usize::try_from((high - 8 * k) / (CHOICE_H * k)).unwrap_or(0)
    }

    /// Under the field, over it, or where neither has room for a few rows, over the
    /// window: how many are seen in a window `h` high, and where the list begins.
    fn place(&self, h: i32, k: i32) -> (usize, i32) {
        let many = self.choices.len();
        // Never outside the window, wherever the field is said to be.
        let top = self.field.y.clamp(0, h);
        let below = (self.field.y + self.field.h + 4 * k).clamp(0, h);
        let (under, over) = (Self::fit(h - below - 4 * k, k), Self::fit(top - 8 * k, k));
        let high = |rows: usize| rows as i32 * CHOICE_H * k + 8 * k;
        if under >= many || under >= over.max(4) {
            (many.min(under), below)
        } else if over >= 4.min(many) {
            let rows = many.min(over);
            (rows, top - 4 * k - high(rows))
        } else {
            (many.min(Self::fit(h - 8 * k, k).max(1)), 4 * k)
        }
    }

    /// How many are seen in a window `h` high.
    pub fn rows(&self, h: i32, k: i32) -> usize {
        self.place(h, k).0
    }

    /// Where the list is in a window of `w` by `h`.
    pub fn frame(&self, w: i32, h: i32, k: i32) -> Rect {
        let (rows, y) = self.place(h, k);
        let wide = self
            .field
            .w
            .max(self.widest + EDGES * k)
            .max(120 * k)
            .min(w);
        let x = self.field.x.min(w - wide).max(0);
        Rect::new(x, y, wide, rows as i32 * CHOICE_H * k + 8 * k)
    }

    /// Whether a point is on the bar that shows how far a long list is turned, and
    /// then which way a press there turns it.
    pub fn bar_at(&self, (x, y): (i32, i32), (w, h, k): (i32, i32, i32)) -> Option<isize> {
        let (r, rows) = (self.frame(w, h, k), self.rows(h, k));
        let long = rows < self.choices.len();
        if !long || x < r.x + r.w - 12 * k || x >= r.x + r.w || y < r.y || y >= r.y + r.h {
            return None;
        }
        let page = rows.max(2) as isize - 1;
        let before = (y - r.y) * (self.choices.len() as i32) < r.h * self.first as i32;
        let after = (y - r.y) * (self.choices.len() as i32) >= r.h * (self.first + rows) as i32;
        Some(if before {
            -page
        } else if after {
            page
        } else {
            0
        })
    }

    /// Whether the marked choice is among those seen.
    pub fn is_marked_seen(&self, h: i32, k: i32) -> bool {
        self.on >= self.first && self.on < self.first + self.rows(h, k)
    }

    /// The choice at a point of the window.
    pub fn row_at(&self, (x, y): (i32, i32), (w, h, k): (i32, i32, i32)) -> Option<usize> {
        let r = self.frame(w, h, k);
        if x < r.x || y < r.y || x >= r.x + r.w || y >= r.y + r.h {
            return None;
        }
        let row = usize::try_from((y - r.y - 4 * k).div_euclid(CHOICE_H * k)).ok()?;
        (row < self.rows(h, k)).then(|| self.first + row)
    }

    /// Scrolls the list so that the marked choice is seen.
    pub fn show_marked(&mut self, h: i32, k: i32) {
        let rows = self.rows(h, k);
        let most = self.choices.len() - rows;
        self.first = self
            .first
            .min(self.on)
            .max((self.on + 1).saturating_sub(rows))
            .min(most);
    }

    /// The list turned by `steps` rows.
    pub fn turn(&mut self, steps: isize, h: i32, k: i32) {
        let most = self.choices.len() - self.rows(h, k);
        self.first = self.first.saturating_add_signed(steps).min(most);
    }

    /// Marks the next choice that can be taken, `down` or up from the marked one.
    pub fn step(&mut self, down: bool) {
        let mut at = self.on;
        loop {
            let next = match down {
                true => at + 1,
                false => at.wrapping_sub(1),
            };
            match self.choices.get(next) {
                Some((_, true)) => {
                    self.on = next;
                    return;
                }
                Some(_) => at = next,
                None => return,
            }
        }
    }

    /// Marks the next choice after the marked one that begins with `letter`.
    pub fn seek(&mut self, letter: char) {
        let many = self.choices.len();
        let found = (1..=many).map(|n| (self.on + n) % many).find(|&n| {
            let (name, usable) = &self.choices[n];
            let first = name.chars().next();
            *usable && first.is_some_and(|c| c.to_lowercase().eq(letter.to_lowercase()))
        });
        self.on = found.unwrap_or(self.on);
    }
}
