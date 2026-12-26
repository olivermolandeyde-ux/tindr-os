// SPDX-License-Identifier: Apache-2.0
//! Writing in a field: caret, marked text and undo. The app holds the text; this holds
//! where in it the user is.

use crate::layout::width_of;
use alloc::string::String;
use alloc::vec::Vec;
use zelqa_gfx::Style;

/// Steps back that are kept for each field.
const MAX_UNDO: usize = 200;

#[derive(Debug, Clone, Default)]
pub(crate) struct Edit {
    pub id: i32,
    /// Bytes into the text, always between two letters.
    pub caret: usize,
    /// The other end of what is marked.
    pub anchor: usize,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    /// Where on the line the user was before going up or down.
    goal: Option<i32>,
    /// The last thing written was a letter: it goes back together with the next.
    typing: bool,
    /// The text as the user last left it.
    left: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Move {
    Left,
    Right,
    Up,
    Down,
    /// The start and the end of the line.
    Home,
    End,
    /// The start and the end of all of it.
    Top,
    Bottom,
}

/// What stands for each letter of a secret.
const DOT: char = '•';

/// A secret as it is shown: a dot for each letter.
pub(crate) fn veil(text: &str) -> String {
    text.chars().map(|_| DOT).collect()
}

/// Where in the dots the place `at` of the secret `text` is.
fn veiled_at(text: &str, at: usize) -> usize {
    let letters = text.char_indices().take_while(|&(i, _)| i < at).count();
    letters * DOT.len_utf8()
}

/// Where in the secret `text` the place `at` of its dots is.
pub(crate) fn unveiled_at(text: &str, at: usize) -> usize {
    let letters = text.char_indices().map(|(i, _)| i);
    letters
        .chain([text.len()])
        .nth(at / DOT.len_utf8())
        .unwrap_or(text.len())
}

impl Edit {
    /// The caret and the mark as they stand among the dots of `text`.
    pub(crate) fn veiled(&self, text: &str) -> Edit {
        Edit {
            id: self.id,
            caret: veiled_at(text, self.caret),
            anchor: veiled_at(text, self.anchor),
            ..Edit::default()
        }
    }
}

/// The lines a text is shown in, as byte ranges.
pub(crate) type Rows = Vec<(usize, usize)>;

/// `text` broken at line shifts and, with `room`, where it is too wide.
pub(crate) fn rows(text: &str, style: &Style, room: Option<i32>) -> Rows {
    let mut rows = Vec::new();
    let mut start = 0;
    for paragraph in text.split('\n') {
        let end = start + paragraph.len();
        let mut from = start;
        if let Some(room) = room
            && width_of(paragraph, style) > room
        {
            let mut stop = from;
            for word in paragraph.split_inclusive(' ') {
                if width_of(text[from..stop + word.len()].trim_end(), style) > room {
                    if stop > from {
                        rows.push((from, stop));
                        from = stop;
                    }
                    // A word that is too long alone is cut.
                    let mut at = from;
                    for ch in word.chars() {
                        let next = at + ch.len_utf8();
                        if at > from && width_of(&text[from..next], style) > room {
                            rows.push((from, at));
                            from = at;
                        }
                        at = next;
                    }
                }
                stop += word.len();
            }
        }
        rows.push((from, end));
        start = end + 1;
    }
    rows
}

/// Which row the byte `at` is on.
pub(crate) fn row_of(rows: &Rows, at: usize) -> usize {
    rows.iter().rposition(|r| r.0 <= at).unwrap_or(0)
}

/// The byte in `text[row]` closest to `x` pixels from its left end.
pub(crate) fn closest(text: &str, row: (usize, usize), style: &Style, x: i32) -> usize {
    let line = &text[row.0..row.1];
    let mut before = 0;
    for (i, ch) in line.char_indices() {
        let after = width_of(&line[..i + ch.len_utf8()], style);
        if x < (before + after) / 2 {
            return row.0 + i;
        }
        before = after;
    }
    row.1
}

impl Edit {
    pub fn new(id: i32) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    pub fn marked(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    /// Keeps the places inside a text the app may have changed.
    /// A text the app has put there is another text: there is nothing to go back to
    /// in it, and what was gone back from belongs to the one before.
    pub fn fit(&mut self, text: &str) {
        if (!self.undo.is_empty() || !self.redo.is_empty()) && self.left != text {
            self.undo.clear();
            self.redo.clear();
            self.typing = false;
        }
        for at in [&mut self.caret, &mut self.anchor] {
            *at = (*at).min(text.len());
            while !text.is_char_boundary(*at) {
                *at -= 1;
            }
        }
    }

    pub fn put(&mut self, at: usize, marking: bool) {
        self.caret = at;
        if !marking {
            self.anchor = at;
        }
        self.goal = None;
        self.typing = false;
    }

    /// Replaces what is marked.
    pub fn write(&mut self, text: &mut String, new: &str) {
        let (from, to) = self.marked();
        let letter = new.chars().count() == 1 && from == to && new != " " && new != "\n";
        if !(letter && self.typing) {
            self.keep(text);
        }
        text.replace_range(from..to, new);
        self.put(from + new.len(), false);
        self.typing = letter;
        self.redo.clear();
        self.left.clone_from(text);
    }

    fn keep(&mut self, text: &str) {
        if self.undo.len() == MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push((text.into(), self.caret));
    }

    /// Takes away the letter before the caret, or the one after it.
    pub fn delete(&mut self, text: &mut String, after: bool) -> bool {
        if self.caret == self.anchor {
            self.anchor = if after {
                next(text, self.caret)
            } else {
                previous(text, self.caret)
            };
        }
        if self.caret == self.anchor {
            return false;
        }
        self.write(text, "");
        true
    }

    /// Goes one step back, or one step forward again.
    pub fn undo(&mut self, text: &mut String, again: bool) -> bool {
        let from = if again {
            &mut self.redo
        } else {
            &mut self.undo
        };
        let Some((old, caret)) = from.pop() else {
            return false;
        };
        let now = (core::mem::replace(text, old), self.caret);
        if again {
            self.undo.push(now);
        } else {
            self.redo.push(now);
        }
        self.left.clone_from(text);
        self.put(caret, false);
        self.fit(text);
        true
    }

    pub fn go(&mut self, text: &str, rows: &Rows, style: &Style, to: Move, marking: bool) {
        let (from, end) = self.marked();
        let row = row_of(rows, self.caret);
        let vertical = |edit: &mut Self, to: Option<usize>, otherwise: usize| {
            let x = edit
                .goal
                .unwrap_or_else(|| width_of(&text[rows[row].0..edit.caret], style));
            let at = match to.and_then(|r| rows.get(r)) {
                Some(&r) => closest(text, r, style, x),
                None => otherwise,
            };
            edit.put(at, marking);
            edit.goal = Some(x);
        };
        let at = match to {
            // Without marking, what is marked is left at that end.
            Move::Left if from != end && !marking => from,
            Move::Right if from != end && !marking => end,
            Move::Left => previous(text, self.caret),
            Move::Right => next(text, self.caret),
            Move::Up => return vertical(self, row.checked_sub(1), 0),
            Move::Down => return vertical(self, Some(row + 1), text.len()),
            Move::Home => rows[row].0,
            Move::End => match rows.get(row + 1) {
                // Where a line is broken, its end is also the start of the next one.
                Some(r) if r.0 == rows[row].1 => previous(text, r.0),
                _ => rows[row].1,
            },
            Move::Top => 0,
            Move::Bottom => text.len(),
        };
        self.put(at, marking);
    }
}

fn previous(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |c| c.0)
}

fn next(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::style_of;
    use crate::tree::Look;

    fn style() -> Style {
        style_of(Look::Normal, 1).0
    }

    #[test]
    fn writing_marking_and_going_back() {
        let mut text = String::from("blåbær");
        let mut edit = Edit::new(1);
        edit.put(3, false);
        // Between `l` and `å`: byte 3 is inside `å` after the app shortened something.
        edit.fit(&text);
        assert_eq!(edit.caret, 2);
        let rows1 = rows(&text, &style(), None);
        edit.go(&text, &rows1, &style(), Move::Right, true);
        assert_eq!(edit.marked(), (2, 4));
        edit.write(&mut text, "ø");
        assert_eq!(text, "bløbær");
        // Two letters after each other go back in one step.
        edit.write(&mut text, "e");
        edit.write(&mut text, "e");
        assert_eq!(text, "bløeebær");
        assert!(edit.undo(&mut text, false));
        assert_eq!(text, "bløbær");
        assert!(edit.undo(&mut text, false));
        assert_eq!(text, "blåbær");
        assert!(edit.undo(&mut text, true));
        assert!(edit.undo(&mut text, true));
        assert_eq!(text, "bløeebær");
        assert!(!edit.undo(&mut text, true));
        assert!(edit.delete(&mut text, false));
        assert!(edit.delete(&mut text, false));
        assert_eq!(text, "bløbær");
        assert!(edit.delete(&mut text, true));
        assert_eq!(text, "bløær");
        edit.put(0, false);
        assert!(!edit.delete(&mut text, false));
    }

    #[test]
    fn another_text_put_there_by_the_app_has_no_history() {
        let mut text = String::from("en");
        let mut edit = Edit::new(1);
        edit.put(2, false);
        edit.write(&mut text, "!");
        let mut other = String::from("to");
        edit.fit(&other);
        assert!(!edit.undo(&mut other, false));
        assert_eq!(other, "to");
    }

    #[test]
    fn writing_after_going_back_leaves_nothing_to_redo() {
        let mut text = String::new();
        let mut edit = Edit::new(1);
        edit.write(&mut text, "a");
        assert!(edit.undo(&mut text, false));
        edit.write(&mut text, "b");
        assert!(!edit.undo(&mut text, true));
        assert_eq!(text, "b");
    }

    #[test]
    fn long_lines_are_broken_without_losing_anything() {
        let text = "en ganske lang linje som må brytes flere steder\n\nblåbærsyltetøyglasslokk";
        let rows = rows(text, &style(), Some(90));
        assert!(rows.len() > 6, "{rows:?}");
        let mut at = 0;
        for &(from, to) in &rows {
            assert!(from == at || text[at..from] == *"\n", "{from} after {at}");
            assert!(width_of(text[from..to].trim_end(), &style()) <= 90);
            at = to;
        }
        assert_eq!(at, text.len());
    }

    #[test]
    fn up_and_down_keep_the_place_on_the_line() {
        let text = "en lang linje\nk\nenda en lang linje";
        let rows = rows(text, &style(), None);
        let mut edit = Edit::new(1);
        edit.put(8, false);
        edit.go(text, &rows, &style(), Move::Down, false);
        assert_eq!(edit.caret, 15);
        edit.go(text, &rows, &style(), Move::Down, false);
        let there = width_of(&text[16..edit.caret], &style());
        assert!((there - width_of(&text[..8], &style())).abs() < 8);
        edit.go(text, &rows, &style(), Move::Home, false);
        assert_eq!(edit.caret, 16);
        edit.go(text, &rows, &style(), Move::End, true);
        assert_eq!(edit.marked(), (16, text.len()));
    }
}
