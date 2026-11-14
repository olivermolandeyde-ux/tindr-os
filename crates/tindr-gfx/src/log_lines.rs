// SPDX-License-Identifier: Apache-2.0
//! A fixed-size ring of text lines for the screen console (no heap). Lines longer than the
//! width wrap onto the next ring slot at a character boundary; the oldest lines drop out.

/// Up to `LINES` lines of at most `WIDTH` bytes each. The last line is the one being written.
#[derive(Debug)]
pub struct LogLines<const LINES: usize, const WIDTH: usize> {
    buf: [[u8; WIDTH]; LINES],
    lens: [usize; LINES],
    /// Slot of the oldest line.
    first: usize,
    /// Lines in use, including the current one (always >= 1).
    count: usize,
}

impl<const LINES: usize, const WIDTH: usize> Default for LogLines<LINES, WIDTH> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const LINES: usize, const WIDTH: usize> LogLines<LINES, WIDTH> {
    pub const fn new() -> Self {
        assert!(LINES > 0 && WIDTH >= 8);
        LogLines {
            buf: [[0; WIDTH]; LINES],
            lens: [0; LINES],
            first: 0,
            count: 1,
        }
    }

    pub fn clear(&mut self) {
        self.first = 0;
        self.count = 1;
        self.lens[0] = 0;
    }

    fn slot(&self, i: usize) -> usize {
        (self.first + i) % LINES
    }

    fn newline(&mut self) {
        if self.count == LINES {
            self.first = (self.first + 1) % LINES;
        } else {
            self.count += 1;
        }
        let s = self.slot(self.count - 1);
        self.lens[s] = 0;
    }

    fn push_char(&mut self, c: char) {
        let w = c.len_utf8();
        if w > WIDTH {
            return;
        }
        let s = self.slot(self.count - 1);
        let len = self.lens[s];
        if len + w > WIDTH {
            self.newline();
            let s = self.slot(self.count - 1);
            c.encode_utf8(&mut self.buf[s][..]);
            self.lens[s] = w;
            return;
        }
        c.encode_utf8(&mut self.buf[s][len..]);
        self.lens[s] += w;
    }

    /// Appends text; `\n` ends the current line. Control characters other than `\n` are dropped.
    pub fn push_str(&mut self, s: &str) {
        for c in s.chars() {
            match c {
                '\n' => self.newline(),
                c if c.is_control() => {}
                c => self.push_char(c),
            }
        }
    }

    /// Complete lines plus the current one if it is not empty, oldest first.
    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &str> + '_ {
        let last_empty = self.lens[self.slot(self.count - 1)] == 0;
        let n = self.count - usize::from(last_empty);
        (0..n).map(move |i| {
            let s = self.slot(i);
            core::str::from_utf8(&self.buf[s][..self.lens[s]]).unwrap_or("")
        })
    }
}

impl<const LINES: usize, const WIDTH: usize> core::fmt::Write for LogLines<LINES, WIDTH> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.push_str(s);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn keeps_newest_lines_and_partial_line() {
        let mut l = LogLines::<3, 16>::new();
        assert_eq!(l.lines().count(), 0);
        l.push_str("a\nb\nc\nd");
        assert_eq!(l.lines().collect::<Vec<_>>(), ["b", "c", "d"]);
        l.push_str("e\n");
        assert_eq!(l.lines().collect::<Vec<_>>(), ["c", "de"]);
        assert_eq!(l.lines().next_back(), Some("de"));
        l.clear();
        assert_eq!(l.lines().count(), 0);
    }

    #[test]
    fn long_lines_wrap_at_char_boundaries() {
        let mut l = LogLines::<3, 10>::new();
        l.push_str("æøåæøåæøå\n");
        let got: Vec<_> = l.lines().collect();
        assert_eq!(got, ["æøåæø", "åæøå"]);
        assert!(got.iter().all(|line| line.len() <= 10));
        l.push_str("x\ty\r\n");
        assert_eq!(l.lines().last(), Some("xy"));
    }
}
