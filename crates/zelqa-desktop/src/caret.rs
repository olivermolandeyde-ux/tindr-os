// SPDX-License-Identifier: Apache-2.0
//! The caret: the bar that shows where the next letter goes.
//!
//! Drawing the desktop only notes where it is. Whoever shows the picture puts it on top, so
//! it can blink without anything else being drawn again.
use crate::{Desktop, FP, Family, FontStyle, TextFace, notification_rect, overlap, style, ts};
use alloc::vec::Vec;
use zelqa_design::Color;
use zelqa_gfx::{Canvas, Rect, Typeface};

/// How long the caret is shown, and then hidden, while nothing is typed.
pub const BLINK_MS: u64 = 530;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caret {
    pub rect: Rect,
    pub color: Color,
}

impl Caret {
    pub fn draw(&self, c: &mut Canvas<'_>) {
        c.fill_rect(self.rect, self.color);
    }
}

/// Where the letters of a text of equal width go in a window.
pub(crate) struct CodeView {
    pub face: FontStyle,
    /// The width of one letter, in 1/64 or whatever [`FP`] is.
    letter: i32,
    pub line: i32,
    /// Start and end of every line.
    pub lines: Vec<(usize, usize)>,
    /// The first line that shows, and how many there is room for.
    pub first: usize,
    pub room: usize,
    r: Rect,
    k: i32,
}

impl CodeView {
    /// The lines from `first` on, or as near to it as the caret at `at` and the end of the
    /// text allow.
    pub fn new(text: &str, at: usize, first: usize, r: Rect, k: i32) -> Self {
        let mut face = style(ts::BODY - 1, ts::WEIGHT_REGULAR, k);
        face.tracking = 0;
        let mono = TextFace::new(Family::Mono, false).stack();
        let letter = mono.advance('m', &face).max(1);
        let line = 21 * k;
        let room = ((r.h - 4 * k) / line).max(1) as usize;
        let lines = wrapped(text, ((r.w * FP / letter) as usize).max(1));
        let mut view = Self {
            face,
            letter,
            line,
            lines,
            first: 0,
            room,
            r,
            k,
        };
        let row = view.row(at);
        view.first = first
            .min(view.lines.len().saturating_sub(room))
            .clamp((row + 1).saturating_sub(room), row);
        view
    }

    /// The line the caret is on when it is before byte `at`.
    pub fn row(&self, at: usize) -> usize {
        self.lines
            .iter()
            .rposition(|&(from, _)| from <= at)
            .unwrap_or(0)
    }

    pub fn baseline(&self, row: usize) -> i32 {
        self.r.y + 16 * self.k + (row - self.first) as i32 * self.line
    }

    pub fn caret(&self, text: &str, at: usize) -> Rect {
        let row = self.row(at);
        let column = text[self.lines[row].0..at].chars().count() as i32;
        let (k, y) = (self.k, self.baseline(row));
        let x = self.r.x + column * self.letter / FP;
        Rect::new(x + k, y - 14 * k, 2 * k, 19 * k)
    }

    /// The place in the text a click is nearest to.
    pub fn at(&self, text: &str, x: i32, y: i32) -> usize {
        let down = ((y - self.r.y).max(0) / self.line) as usize;
        let row = (self.first + down).min(self.lines.len() - 1);
        let across = ((x - self.r.x).max(0) * FP + self.letter / 2) / self.letter;
        self.column(text, row, across as usize)
    }

    /// How many letters are before `at` on its line.
    pub fn column_of(&self, text: &str, at: usize) -> usize {
        text[self.lines[self.row(at)].0..at].chars().count()
    }

    /// `column` one line up or down from `at`.
    pub fn beside(&self, text: &str, at: usize, column: usize, down: bool) -> Option<usize> {
        let row = self.row(at);
        let to = if down { row + 1 } else { row.checked_sub(1)? };
        (to < self.lines.len()).then(|| self.column(text, to, column))
    }

    /// The last place of a line. One that goes on in the next has it before its last
    /// letter, mostly a space: the place after that one is where the next line starts.
    pub fn end_of(&self, text: &str, row: usize) -> usize {
        let (from, to) = self.lines[row];
        let goes_on = self.lines.get(row + 1).is_some_and(|next| next.0 == to);
        let last = text[from..to].chars().next_back().map_or(0, char::len_utf8);
        if goes_on { to - last } else { to }
    }

    fn column(&self, text: &str, row: usize, column: usize) -> usize {
        let (from, to) = self.lines[row];
        text[from..to]
            .char_indices()
            .nth(column)
            .map_or(self.end_of(text, row), |(at, _)| from + at)
    }
}

/// Where the lines of `text` start and end when none is longer than `columns` letters, not
/// counting one space at the end. They break after a space if there is one. There is always
/// at least one line, also for an empty text.
pub(crate) fn wrapped(text: &str, columns: usize) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let (mut from, mut count) = (0, 0);
    // After the last space on the line, and how many letters came before it.
    let mut space = None;
    for (at, ch) in text.char_indices() {
        if ch == '\n' {
            lines.push((from, at));
            (from, count, space) = (at + 1, 0, None);
            continue;
        }
        if count > columns || (count == columns && ch != ' ') {
            let (cut, before) = space.unwrap_or((at, count));
            lines.push((from, cut));
            (from, count, space) = (cut, count - before, None);
        }
        count += 1;
        if ch == ' ' {
            space = Some((at + 1, count));
        }
    }
    lines.push((from, text.len()));
    lines
}

impl Desktop {
    /// Where the next letter goes, in the picture that was drawn last. `None` when nothing
    /// takes text.
    pub fn caret(&self) -> Option<Caret> {
        self.caret.get()
    }

    pub(crate) fn note_caret(&self, rect: Rect, color: Color) {
        self.caret.set(Some(Caret { rect, color }));
    }

    /// A card over the text hides the caret too.
    pub(crate) fn hide_covered_caret(&self, w: i32, h: i32, k: i32) {
        let covered = |caret: Caret| {
            (0..self.notifications.len().min(3))
                .any(|i| overlap(notification_rect(i, w, h, k), caret.rect))
        };
        if self.overview_open || self.caret.get().is_some_and(covered) {
            self.caret.set(None);
        }
    }
}
