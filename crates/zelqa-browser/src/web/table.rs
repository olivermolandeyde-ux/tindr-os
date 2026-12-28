// SPDX-License-Identifier: Apache-2.0
//! Tables: columns as wide as what is in them asks for, and rows as high as their highest
//! cell.

use alloc::rc::Rc;
use alloc::vec::Vec;

use super::boxes::Bx;
use super::flow::{Flow, Frag, InsideOf, Room};
use super::look::{Display, Hang};
use super::value::{Ink, Len, PARTS};
use crate::html::MAX_PAGE_NODES;

/// The most columns and rows followed.
const MOST: usize = 400;

/// A row, and the cells in it with the column each begins in.
#[derive(Debug)]
pub struct Row<'b> {
    row: Option<&'b Bx>,
    /// The part of the table it is in.
    group: Option<&'b Bx>,
    cells: Vec<(&'b Bx, usize)>,
}

/// The rows of a table or a part of one, in order.
pub fn rows_of(b: &Bx) -> Vec<Row<'_>> {
    let mut out: Vec<Row<'_>> = Vec::new();
    // How many more rows each column is covered for by a cell above.
    let mut covered: Vec<u16> = Vec::new();
    gather(b, &mut out, &mut covered, 0);
    out
}

fn gather<'b>(b: &'b Bx, out: &mut Vec<Row<'b>>, covered: &mut Vec<u16>, depth: usize) {
    let mut cells_before = false;
    for kid in &b.kids {
        if out.len() >= MAX_PAGE_NODES {
            return;
        }
        if kid.look.display != Display::Cell {
            cells_before = false;
        }
        match kid.look.display {
            Display::Group if depth < 4 => gather(kid, out, covered, depth + 1),
            Display::Row => {
                let mut cells = Vec::new();
                let mut column = 0;
                let was: Vec<u16> = covered.clone();
                for left in covered.iter_mut() {
                    *left = left.saturating_sub(1);
                }
                for cell in kid.kids.iter().filter(|c| !c.look.is_free()) {
                    while was.get(column).is_some_and(|&left| left > 0) {
                        column += 1;
                    }
                    if column >= MOST {
                        break;
                    }
                    cells.push((cell, column));
                    let end = (column + usize::from(cell.span.0)).min(MOST);
                    if covered.len() < end {
                        covered.resize(end, 0);
                    }
                    if cell.span.1 > 1 {
                        for left in &mut covered[column..end] {
                            *left = cell.span.1 - 1;
                        }
                    }
                    column = end;
                }
                out.push(Row {
                    row: Some(kid),
                    group: (depth > 0).then_some(b),
                    cells,
                });
            }
            _ if kid.is_aside() => {}
            // Cells with no row around them: those that follow each other are one.
            Display::Cell => {
                let follows = core::mem::replace(&mut cells_before, true);
                match out.last_mut() {
                    Some(row) if follows && row.cells.len() < MOST => {
                        let at = row
                            .cells
                            .last()
                            .map_or(0, |c| c.1 + usize::from(c.0.span.0));
                        row.cells.push((kid, at.min(MOST - 1)));
                    }
                    _ => out.push(Row {
                        row: None,
                        group: (depth > 0).then_some(b),
                        cells: Vec::from([(kid, 0)]),
                    }),
                }
                continue;
            }
            // What is no row stands across the table by itself.
            Display::Block if depth == 0 => {}
            _ => out.push(Row {
                row: None,
                group: None,
                cells: Vec::from([(kid, 0)]),
            }),
        }
    }
}

/// The least and the most width of each column.
#[inline(never)]
pub fn columns_of(
    flow: &mut Flow,
    rows: &[Row<'_>],
    said: &[Len],
    between: i32,
) -> Vec<(i32, i32)> {
    let mut columns: Vec<(i32, i32)> = Vec::new();
    let mut across: Vec<(usize, usize, (i32, i32))> = Vec::new();
    for row in rows {
        for (cell, at) in &row.cells {
            let end = (at + usize::from(cell.span.0)).min(MOST);
            if columns.len() < end {
                columns.resize(end, (0, 0));
            }
            let wants = flow.wants(cell);
            if end - at <= 1 {
                let column = &mut columns[*at];
                *column = (column.0.max(wants.0), column.1.max(wants.1));
            } else {
                across.push((*at, end, wants));
            }
        }
    }
    for (column, said) in columns.iter_mut().zip(said) {
        if let Some(own) = said.parts(None) {
            column.1 = own.max(column.0);
        }
    }
    // What covers several shares out what they lack.
    for (from, to, wants) in across {
        let part = &mut columns[from..to];
        let count = part.len() as i32;
        let sum = part.iter().fold((0, 0), |s, c| (s.0 + c.0, s.1 + c.1));
        // The room between them is theirs too.
        let gaps = between * (count - 1);
        let lacks = (
            (wants.0 - gaps - sum.0).max(0),
            (wants.1 - gaps - sum.1).max(0),
        );
        for (n, column) in part.iter_mut().enumerate() {
            let rest = |v: i32| v / count + i32::from((n as i32) < v % count);
            column.0 += rest(lacks.0);
            column.1 = (column.1 + rest(lacks.1)).max(column.0);
        }
    }
    columns
}

/// The columns when only the first row and the `<col>`s say how wide they are: the others
/// share what is left evenly.
fn fixed(rows: &[Row<'_>], said: &[Len], count: usize, room: i32) -> Vec<i32> {
    let mut own: Vec<Option<i32>> = alloc::vec![None; count];
    for (own, said) in own.iter_mut().zip(said) {
        *own = said.parts(Some(room));
    }
    for (cell, at) in rows.first().map_or(&[][..], |r| &r.cells) {
        let look = &cell.look;
        let edges = if look.border_box {
            0
        } else {
            super::flow::across(look)
        };
        if let Some(wide) = look.width.parts(Some(room)) {
            let count = usize::from(cell.span.0);
            for own in own.iter_mut().skip(*at).take(count) {
                *own = own.or(Some((wide + edges) / count as i32));
            }
        }
    }
    let taken: i32 = own.iter().flatten().sum();
    let open = own.iter().filter(|o| o.is_none()).count() as i32;
    let left = (room - taken).max(0);
    let mut n = 0;
    let shares = own.into_iter().map(|own| {
        own.unwrap_or_else(|| {
            n += 1;
            left * n / open - left * (n - 1) / open
        })
    });
    let mut out: Vec<i32> = shares.collect();
    if open == 0 && taken > 0 {
        for own in &mut out {
            *own = (i64::from(*own) * i64::from(room) / i64::from(taken)) as i32;
        }
    }
    out
}

#[inline(never)]
pub fn lay<'b>(flow: &mut Flow, b: &'b Bx, w: i32, h: Option<i32>) -> InsideOf<'b> {
    let between = b.look.gap[1].part(0);
    let rows = rows_of(b);
    let columns = columns_of(flow, &rows, &b.columns, between);
    let count = columns.len();
    // Cells that share their lines still begin at the table's own edge.
    let edge = between.max(0);
    let apart = b.look.gap[0].part(0);
    let room = (w - 2 * edge - between * (count as i32 - 1).max(0)).max(0);
    // Shares of the table's width that cells ask for.
    let mut asked: Vec<Option<i32>> = alloc::vec![None; count];
    for row in &rows {
        for (cell, at) in &row.cells {
            if cell.span.0 == 1 && cell.look.width.is_share() {
                let want = cell.look.width.part(room).max(columns[*at].0);
                asked[*at] = Some(asked[*at].unwrap_or(0).max(want));
            }
        }
    }
    for (n, said) in b.columns.iter().enumerate().take(count) {
        if said.is_share() {
            asked[n] = Some(said.part(room).max(columns[n].0));
        }
    }
    let low: i32 = columns.iter().map(|c| c.0).sum();
    let high: i32 = columns.iter().map(|c| c.1).sum();
    let mut wide: Vec<i32> = if room <= low {
        columns.iter().map(|c| c.0).collect()
    } else if asked.iter().any(Option::is_some) {
        let mut wide: Vec<i32> = columns.iter().map(|c| c.0).collect();
        let mut left = room - low;
        for (own, want) in wide.iter_mut().zip(&asked) {
            let more = (want.unwrap_or(*own) - *own).clamp(0, left);
            *own += more;
            left -= more;
        }
        for (n, own) in wide.iter_mut().enumerate() {
            if asked[n].is_none() {
                let more = (columns[n].1 - *own).clamp(0, left);
                *own += more;
                left -= more;
            }
        }
        wide
    } else if room < high {
        let (left, span) = (i64::from(room - low), i64::from((high - low).max(1)));
        let own = |c: &(i32, i32)| c.0 + (left * i64::from(c.1 - c.0) / span) as i32;
        columns.iter().map(own).collect()
    } else {
        columns.iter().map(|c| c.1).collect()
    };
    // What is left over goes to those that have not said how wide they are, by how much
    // each has, or else to all.
    let left = room - wide.iter().sum::<i32>();
    if left > 0 && count > 0 {
        let mut open = alloc::vec![true; count];
        for row in &rows {
            for (cell, at) in row.cells.iter().filter(|c| c.0.span.0 == 1) {
                open[*at] &= cell.look.width.is_auto();
            }
        }
        for (open, said) in open.iter_mut().zip(&b.columns) {
            *open &= said.is_auto();
        }
        if !open.contains(&true) {
            open.fill(true);
        }
        let of: Vec<usize> = (0..count).filter(|&t| open[t]).collect();
        let sum: i64 = of.iter().map(|&t| i64::from(wide[t])).sum();
        let mut given = 0;
        for (n, &t) in of.iter().enumerate() {
            let more = match (n + 1 == of.len(), sum) {
                (true, _) => left - given,
                (_, 0) => left / of.len() as i32,
                _ => (i64::from(left) * i64::from(wide[t]) / sum) as i32,
            };
            wide[t] += more;
            given += more;
        }
    }
    if b.look.fixed && !b.look.width.is_auto() && count > 0 {
        wide = fixed(&rows, &b.columns, count, room);
    }
    let mut starts = Vec::with_capacity(count + 1);
    let mut x = edge;
    for own in &wide {
        starts.push(x);
        x += own + between;
    }
    starts.push(x);
    let mut kids: Vec<Frag<'b>> = Vec::new();
    let mut y = 0;
    let block = |flow: &mut Flow, kid: &'b Bx, y: &mut i32, kids: &mut Vec<Frag<'b>>| {
        let room = Room {
            wide: w,
            ..Room::default()
        };
        let mut frag = flow.alone(kid, room);
        frag.y = *y + kid.look.margin[0].part(w);
        *y = frag.y + frag.h + kid.look.margin[2].part(w);
        kids.push(frag);
    };
    let over = |k: &&Bx| k.look.display == Display::Block && !k.look.below;
    for kid in b.kids.iter().filter(over) {
        block(flow, kid, &mut y, &mut kids);
    }
    let above = y;
    if !rows.is_empty() {
        y += apart.max(0);
    }
    // Every cell as wide as its columns, and then the rows by the highest in each.
    // The line under a row, where cells share theirs, is under what is in it.
    let lines: Vec<i32> = rows
        .iter()
        .map(|r| {
            r.row
                .filter(|_| between < 0)
                .map_or(0, |r| r.look.border[2] * PARTS)
        })
        .collect();
    let mut laid: Vec<Vec<(Frag<'b>, usize, usize)>> = Vec::with_capacity(rows.len());
    let mut highs: Vec<i32> = Vec::with_capacity(rows.len());
    for (n, row) in rows.iter().enumerate() {
        let said = row.row.and_then(|r| r.look.height.parts(None));
        let mut high = said.unwrap_or(0);
        let mut cells = Vec::with_capacity(row.cells.len());
        for (cell, at) in &row.cells {
            let end = (at + usize::from(cell.span.0)).min(count);
            // What is no cell goes across them all.
            let end = if cell.look.display == Display::Cell {
                end
            } else {
                count.max(1)
            };
            let own = starts[end.min(count)] - starts[*at] - between;
            let room = Room {
                wide: own,
                w: Some(own.max(0)),
                ..Room::default()
            };
            let mut frag = flow.alone(cell, room);
            frag.x = starts[*at];
            let last = (n + usize::from(cell.span.1) - 1).min(rows.len() - 1);
            if last == n {
                high = high.max(frag.h);
            }
            cells.push((frag, n, last));
        }
        highs.push(high + lines[n]);
        laid.push(cells);
    }
    for cells in &laid {
        for (frag, from, to) in cells.iter().filter(|c| c.2 > c.1) {
            let has: i32 = highs[*from..=*to].iter().sum::<i32>() + apart * (*to - *from) as i32;
            highs[*to] += (frag.h - has).max(0);
        }
    }
    // Higher than what is in it: the rows share out the rest.
    let used = y + highs.iter().sum::<i32>() + apart * (rows.len() as i32 - 1) + apart.max(0);
    let rest = h.map_or(0, |h| h - used);
    if rest > 0 && !highs.is_empty() {
        let count = highs.len() as i32;
        for (n, high) in highs.iter_mut().enumerate() {
            let n = n as i32;
            *high += rest * (n + 1) / count - rest * n / count;
        }
    }
    let mut tops = Vec::with_capacity(rows.len() + 1);
    for high in &highs {
        tops.push(y);
        y += high + apart;
    }
    tops.push(y);
    let reaches = laid.iter().flatten().any(|c| c.2 > c.1);
    // The rows themselves are only drawn: they lie behind all the cells.
    // The cells that reach down from rows above the one at hand: where they stand and how
    // wide, and the last row they are in.
    let mut spanning: Vec<(i32, i32, usize)> = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        spanning.retain(|c| c.2 >= n);
        // A part of the table is where all its rows are.
        let part = row.group.filter(|g| g.at.is_some());
        let same = |r: &Row<'_>| match (r.group, part) {
            (Some(a), Some(b)) => core::ptr::eq(a, b),
            _ => false,
        };
        if let Some(part) = part.filter(|_| n == 0 || !same(&rows[n - 1])) {
            let last = rows.iter().rposition(same).unwrap_or(n);
            kids.push(Frag {
                x: edge,
                y: tops[n],
                w: (x - between - edge).max(0),
                h: tops[last] + highs[last] - tops[n],
                at: part.at,
                ..Frag::default()
            });
        }
        for b in [row.group, row.row].into_iter().flatten() {
            let mut look = b.look.clone();
            // The ground of a row goes on under its cells that reach further down, and
            // stops where cells from above do.
            let coloured = look.paper.a > 0 || !look.blends.is_empty();
            if coloured && reaches {
                let mut plain = (*look).clone();
                plain.border = [0; 4];
                let plain = Rc::new(plain);
                let mut ground = |x: i32, w: i32, h: i32| {
                    if w > 0 {
                        kids.push(Frag {
                            x,
                            y: tops[n],
                            w,
                            h,
                            look: Some(plain.clone()),
                            ..Frag::default()
                        });
                    }
                };
                let mut from = edge;
                let end = x - between;
                let above = spanning.iter();
                let mut taken: Vec<(i32, i32, i32)> = above.map(|c| (c.0, c.1, 0)).collect();
                let own = laid[n].iter().filter(|c| c.2 > n);
                taken.extend(own.map(|c| (c.0.x, c.0.w, tops[c.2] + highs[c.2] - tops[n])));
                taken.sort_unstable();
                for (at, w, h) in taken {
                    ground(from, at - from, highs[n]);
                    if h > 0 {
                        ground(at, w, h);
                    }
                    from = at + w;
                }
                ground(from, end - from, highs[n]);
                let own = Rc::make_mut(&mut look);
                own.paper = Ink::NONE;
                own.blends.clear();
            }
            // Lines of a part or a row are drawn where its cells have none.
            if b.look.border != [0; 4] && between < 0 {
                let own = Rc::make_mut(&mut look);
                if n > 0 {
                    own.border[0] = 0;
                }
            }
            kids.push(Frag {
                x: edge,
                y: tops[n],
                w: (x - between - edge).max(0),
                h: highs[n],
                look: Some(look),
                at: row.row.filter(|r| core::ptr::eq(*r, b)).and_then(|r| r.at),
                ..Frag::default()
            });
        }
        let reaching = laid[n].iter().filter(|c| c.2 > n);
        spanning.extend(reaching.map(|c| (c.0.x, c.0.w, c.2)));
    }
    for cells in laid {
        for (mut frag, from, to) in cells {
            let high = tops[to] + highs[to] - tops[from] - lines[to];
            let left = (high - frag.filled).max(0);
            match frag.look.as_ref().map(|l| l.hang) {
                Some(Hang::Middle) => frag.inwards(0, left / 2),
                Some(Hang::Bottom) => frag.inwards(0, left),
                _ => {}
            }
            frag.y = tops[from];
            frag.h = high;
            // A line between two cells is one, that of the first of them.
            if between < 0
                && let Some(look) = &frag.look
            {
                let mut shared = look.clone();
                let own = Rc::make_mut(&mut shared);
                // The thinnest is painted over the other's; the ground here would hide it.
                let thin = |n: usize| own.border[n] == 1 && own.border_ink[n].a == 255;
                let (left, top) = (thin(3), thin(0));
                if frag.x > edge && own.border[1] > 0 && !left {
                    own.border[3] = 0;
                }
                if from > 0 && own.border[2] > 0 && !top {
                    own.border[0] = 0;
                }
                // Where it has no line of its own, that of the one beside it is seen.
                let (bare_left, bare_top) = (own.border[3] == 0, own.border[0] == 0);
                frag.look = Some(shared);
                if frag.x > edge && bare_left {
                    (frag.x, frag.w) = (frag.x + PARTS, frag.w - PARTS);
                    frag.inwards(-PARTS, 0);
                }
                if from > 0 && bare_top {
                    (frag.y, frag.h) = (frag.y + PARTS, frag.h - PARTS);
                    frag.inwards(0, -PARTS);
                }
            }
            kids.push(frag);
        }
    }
    let free: Vec<&'b Bx> = b.kids.iter().filter(|k| k.look.is_free()).collect();
    let mut low = if rows.is_empty() {
        y
    } else {
        y - apart + apart.max(0)
    };
    let under = low;
    for kid in b.kids.iter().filter(|k| k.look.caption && k.look.below) {
        block(flow, kid, &mut low, &mut kids);
    }
    InsideOf::new(kids, low.max(0), &free).after((above, low - under))
}
