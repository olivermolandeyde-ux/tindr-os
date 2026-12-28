// SPDX-License-Identifier: Apache-2.0
//! The lines of a table whose cells share them: which of those that meet is seen, how much
//! of each stands in the cells beside it, and where they are drawn.

use alloc::rc::Rc;
use alloc::vec::Vec;

use super::boxes::Bx;
use super::flow::Frag;
use super::look::{Display, Look};
use super::table::Row;
use super::value::{Ink, PARTS};
use crate::layout::Stroke;

/// One line, and how wide it is in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Line {
    wide: i32,
    ink: Ink,
    stroke: Stroke,
    /// None is wanted here, whatever else meets it.
    veiled: bool,
}

const NONE: Line = Line {
    wide: 0,
    ink: Ink::NONE,
    stroke: Stroke::Solid,
    veiled: false,
};

/// The lines between the cells of a table, those at its edges with them.
#[derive(Debug)]
pub struct Joined {
    rows: usize,
    columns: usize,
    /// Those to the left of each cell, row by row, with the one at the far right last.
    down: Vec<Line>,
    /// Those over each cell, with the ones under the last row last.
    over: Vec<Line>,
    /// How much of its outermost lines is inside the table, in parts of a pixel.
    pub edges: [i32; 4],
}

/// The side `n` of a box, as a line.
fn side(look: &Look, n: usize) -> Line {
    Line {
        wide: if look.veiled[n] {
            0
        } else {
            look.border[n].max(0)
        },
        ink: look.border_ink[n],
        stroke: look.strokes[n],
        veiled: look.veiled[n],
    }
}

/// What there is to a line, among those that are as wide.
fn rank(line: &Line) -> i32 {
    match line.stroke {
        Stroke::Double => 7,
        Stroke::Solid => 6,
        Stroke::Dashed => 5,
        Stroke::Dotted => 4,
        Stroke::Ridge => 3,
        Stroke::Outset => 2,
        Stroke::Groove => 1,
        Stroke::Inset => 0,
    }
}

/// Of two that meet the wider is seen, then that with the most to it, and else the one
/// that came first. Where one wants none, there is none.
fn meet(own: &mut Line, other: Line) {
    let more = other.wide > 0 && (other.wide, rank(&other)) > (own.wide, rank(own));
    if !own.veiled && (other.veiled || own.wide == 0 && other.wide > 0 || more) {
        *own = other;
    }
}

impl Joined {
    /// The lines of the table `b`, when its cells share them.
    pub fn of(b: &Bx) -> Option<Rc<Self>> {
        if !b.look.joins || b.look.display != Display::Table {
            return None;
        }
        if let Some(found) = b.joined.borrow().as_ref() {
            return Some(found.clone());
        }
        let found = Rc::new(Self::new(b));
        *b.joined.borrow_mut() = Some(found.clone());
        Some(found)
    }

    fn new(b: &Bx) -> Self {
        let table = super::table::rows_of(b);
        let ends = table.iter().flat_map(|r| &r.cells);
        let ends = ends.map(|(c, at)| at + usize::from(c.span.0).max(1));
        let (rows, columns) = (table.len(), ends.max().unwrap_or(0).min(super::table::MOST));
        let mut own = Joined {
            rows,
            columns,
            down: alloc::vec![NONE; rows * (columns + 1)],
            over: alloc::vec![NONE; (rows + 1) * columns],
            edges: [0; 4],
        };
        if rows == 0 || columns == 0 {
            own.edges = b.look.border.map(|w| w * PARTS / 2);
            return own;
        }
        // Where a cell covers several there is no line within it, whatever a row says.
        let mut within: Vec<(usize, usize)> = Vec::new();
        for (r, row) in table.iter().enumerate() {
            for (cell, c) in &row.cells {
                let right = (c + usize::from(cell.span.0).max(1)).min(columns);
                let foot = super::table::last_row(&table, r, cell) + 1;
                own.around(&cell.look, (r, foot), (*c, right));
                for r in r + 1..foot {
                    within.extend((*c..right).map(|c| (r, c)));
                }
            }
        }
        for (r, row) in table.iter().enumerate() {
            if let Some(b) = row.row {
                own.around(&b.look, (r, r + 1), (0, columns));
            }
        }
        let mut from = 0;
        while from < rows {
            let group = table[from].group;
            let same = |r: &Row<'_>| match (r.group, group) {
                (Some(a), Some(b)) => core::ptr::eq(a, b),
                _ => false,
            };
            let more = table[from + 1..].iter().take_while(|r| same(r)).count();
            if let Some(b) = group {
                own.around(&b.look, (from, from + more + 1), (0, columns));
            }
            from += more + 1;
        }
        own.around(&b.look, (0, rows), (0, columns));
        for (r, c) in within {
            own.over[r * columns + c] = NONE;
        }
        let half = |lines: &mut dyn Iterator<Item = &Line>| {
            lines.map(|l| l.wide).max().unwrap_or(0) * PARTS / 2
        };
        own.edges = [
            half(&mut own.over[..columns].iter()),
            half(&mut own.down.iter().skip(columns).step_by(columns + 1)),
            half(&mut own.over[rows * columns..].iter()),
            half(&mut own.down.iter().step_by(columns + 1)),
        ];
        own
    }

    /// Takes in the four lines of what stands in these rows and columns.
    fn around(&mut self, look: &Look, (top, foot): (usize, usize), (left, right): (usize, usize)) {
        if look.border == [0; 4] && look.veiled == [false; 4] {
            return;
        }
        for r in top..foot {
            meet(&mut self.down[r * (self.columns + 1) + left], side(look, 3));
            meet(
                &mut self.down[r * (self.columns + 1) + right],
                side(look, 1),
            );
        }
        for c in left..right {
            meet(&mut self.over[top * self.columns + c], side(look, 0));
            meet(&mut self.over[foot * self.columns + c], side(look, 2));
        }
    }

    /// How much of the lines around it is inside the cell in these rows and columns, in
    /// parts of a pixel.
    pub fn cell(&self, cell: &Bx, (r, last): (usize, usize), c: usize) -> [i32; 4] {
        let right = (c + usize::from(cell.span.0).max(1)).min(self.columns);
        let foot = (last + 1).min(self.rows);
        if self.rows == 0 || c >= right {
            return [0; 4];
        }
        let half = |line: Option<i32>| line.unwrap_or(0) * PARTS / 2;
        let down = |c: usize| (r..foot).map(move |r| self.down[r * (self.columns + 1) + c].wide);
        let over = |r: usize| (c..right).map(move |c| self.over[r * self.columns + c].wide);
        [
            half(over(r).max()),
            half(down(right).max()),
            half(over(foot).max()),
            half(down(c).max()),
        ]
    }

    /// The lines, drawn where the rows and columns begin. Both lists end with where the
    /// last of them ends.
    pub fn drawn<'b>(&self, lefts: &[i32], tops: &[i32], out: &mut Vec<Frag<'b>>) {
        let (rows, columns) = (self.rows, self.columns);
        if rows == 0 || lefts.len() <= columns || tops.len() <= rows {
            return;
        }
        for (c, left) in lefts.iter().enumerate().take(columns + 1) {
            let line = |r: usize| self.down[r * (columns + 1) + c];
            for (from, to) in runs(rows, line) {
                let line = line(from);
                // Out over the lines across that it wins over, or up to the others.
                let beside = |r: usize| {
                    let near = [c.checked_sub(1), (c < columns).then_some(c)];
                    let near = near.into_iter().flatten();
                    past(&line, near.map(|c| self.over[r * columns + c]), true)
                };
                let (y, foot) = (tops[from] - beside(from), tops[to] + beside(to));
                let wide = line.wide * PARTS;
                let at = (left - wide / 2, y, wide, foot - y);
                out.push(stroke(line, 3, at));
            }
        }
        for (r, top) in tops.iter().enumerate().take(rows + 1) {
            let line = |c: usize| self.over[r * columns + c];
            for (from, to) in runs(columns, line) {
                let line = line(from);
                let beside = |c: usize| {
                    let near = [r.checked_sub(1), (r < rows).then_some(r)];
                    let near = near.into_iter().flatten();
                    let near = near.map(|r| self.down[r * (columns + 1) + c]);
                    past(&line, near, false)
                };
                let (left, right) = (lefts[from] - beside(from), lefts[to] + beside(to));
                let wide = line.wide * PARTS;
                let at = (left, top - wide / 2, right - left, wide);
                out.push(stroke(line, 0, at));
            }
        }
    }
}

/// How far past the middle of where they meet `line` goes, among those that cross it there:
/// over them when there is more to it, and else not up to that. Of two alike the one that
/// goes across, or `first`, does.
fn past(line: &Line, others: impl Iterator<Item = Line>, first: bool) -> i32 {
    let most = others.max_by_key(|l| (l.wide, rank(l)));
    let Some(most) = most.filter(|l| l.wide > 0 && l.ink.a > 0) else {
        return 0;
    };
    let (own, other) = ((line.wide, rank(line)), (most.wide, rank(&most)));
    let wins =
        own > other || (own == other && !first) || line.stroke == Stroke::Double && own == other;
    most.wide * PARTS / 2 * if wins { 1 } else { -1 }
}

/// From where to where the same line goes on.
fn runs(count: usize, line: impl Fn(usize) -> Line) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for n in 0..count {
        let own = line(n);
        if own.wide == 0 || own.ink.a == 0 {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.1 == n && line(last.0) == own => last.1 = n + 1,
            _ => out.push((n, n + 1)),
        }
    }
    out
}

/// How a line is drawn that has something at both sides of it.
pub fn shared(how: Stroke) -> Stroke {
    match how {
        Stroke::Inset => Stroke::Ridge,
        Stroke::Outset => Stroke::Groove,
        how => how,
    }
}

/// A line as a box with nothing but its side `n`.
fn stroke<'b>(line: Line, n: usize, (x, y, w, h): (i32, i32, i32, i32)) -> Frag<'b> {
    let mut look = Look::first();
    // One that all beside it share is neither pressed in nor stands out.
    let how = shared(line.stroke);
    let two = matches!(how, Stroke::Ridge | Stroke::Groove);
    look.border[n] = line.wide;
    look.border_ink = [line.ink; 4];
    look.strokes[n] = if two && line.wide < 2 {
        Stroke::Solid
    } else {
        how
    };
    Frag {
        x,
        y,
        w,
        h,
        look: Some(Rc::new(look)),
        ..Frag::default()
    }
}

/// `look` with no lines of its own, where others draw them.
pub fn bare(look: &Rc<Look>) -> Rc<Look> {
    if look.border == [0; 4] {
        return look.clone();
    }
    let mut bare = (**look).clone();
    bare.border = [0; 4];
    Rc::new(bare)
}
