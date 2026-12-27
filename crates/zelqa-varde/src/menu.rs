// SPDX-License-Identifier: Apache-2.0
//! The list that opens under a `<select>` of a web page: where it is, which of the
//! choices are seen, and where one is in it.

use alloc::string::String;
use alloc::vec::Vec;

use zelqa_gfx::Rect;

use crate::paint::CHOICE_H;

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
        let below = self.field.y + self.field.h + 4 * k;
        let (under, over) = (
            Self::fit(h - below - 4 * k, k),
            Self::fit(self.field.y - 8 * k, k),
        );
        let high = |rows: usize| rows as i32 * CHOICE_H * k + 8 * k;
        if under >= many || under >= over.max(4) {
            (many.min(under), below)
        } else if over >= 4.min(many) {
            let rows = many.min(over);
            (rows, self.field.y - 4 * k - high(rows))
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
        let wide = self.field.w.max(self.widest + 28 * k).max(120 * k).min(w);
        let x = self.field.x.min(w - wide).max(0);
        Rect::new(x, y, wide, rows as i32 * CHOICE_H * k + 8 * k)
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
