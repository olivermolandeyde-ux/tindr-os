// SPDX-License-Identifier: Apache-2.0
//! Tables: columns as wide as what is in them asks for, and rows as high as their highest
//! cell.

use alloc::rc::Rc;
use alloc::vec::Vec;

use super::boxes::Bx;
use super::flow::{Flow, Frag, InsideOf, Room, Total, times};
use super::joined::{Joined, bare};
use super::look::{Display, Hang, Stands};
use super::value::{Ink, Len, PARTS};
use crate::html::MAX_PAGE_NODES;

/// The most columns and rows followed.
pub const MOST: usize = 400;

/// A row, and the cells in it with the column each begins in.
#[derive(Debug)]
pub struct Row<'b> {
    pub row: Option<&'b Bx>,
    /// The part of the table it is in.
    pub group: Option<&'b Bx>,
    pub cells: Vec<(&'b Bx, usize)>,
}

/// The last row the cell that begins in row `n` is in. It never leaves its part of the table.
pub fn last_row(rows: &[Row<'_>], n: usize, cell: &Bx) -> usize {
    let same = |r: &&Row<'_>| match (r.group, rows[n].group) {
        (Some(a), Some(b)) => core::ptr::eq(a, b),
        (None, None) => true,
        _ => false,
    };
    let most = usize::from(cell.span.1).max(1) - 1;
    n + rows[n + 1..].iter().take(most).take_while(same).count()
}

/// The rows of a table or a part of one, in order.
pub fn rows_of(b: &Bx) -> Vec<Row<'_>> {
    let mut out: Vec<Row<'_>> = Vec::new();
    // How many more rows each column is covered for by a cell above.
    let mut covered: Vec<u16> = Vec::new();
    gather(b, &mut out, &mut covered, 0);
    out
}

/// What is in a table: its first head before all else, and its first foot after it,
/// wherever they are written.
fn in_order(b: &Bx, depth: usize) -> Vec<&Bx> {
    let mut all: Vec<&Bx> = b.kids.iter().collect();
    if depth == 0 {
        let is =
            |how: Stands| move |k: &&Bx| k.look.display == Display::Group && k.look.stands == how;
        if let Some(at) = all.iter().position(is(Stands::First)) {
            all[..=at].rotate_right(1);
        }
        if let Some(at) = all.iter().position(is(Stands::Last)) {
            all[at..].rotate_left(1);
        }
    }
    all
}

fn gather<'b>(b: &'b Bx, out: &mut Vec<Row<'b>>, covered: &mut Vec<u16>, depth: usize) {
    let mut cells_before = false;
    for kid in in_order(b, depth) {
        if out.len() >= MAX_PAGE_NODES {
            return;
        }
        if kid.look.display != Display::Cell {
            cells_before = false;
        }
        match kid.look.display {
            Display::Group if depth < 4 => {
                // No cell goes on into another part.
                covered.clear();
                gather(kid, out, covered, depth + 1);
                covered.clear();
            }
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

/// `room` in parts as large beside each other as `sizes` are, or even when those are none.
fn part_out(room: i32, sizes: impl Iterator<Item = i32>) -> Vec<i32> {
    let sizes: Vec<i64> = sizes.map(|s| i64::from(s.max(0))).collect();
    let (sum, count) = (sizes.iter().sum::<i64>(), sizes.len() as i64);
    let (mut before, mut given) = (0, 0);
    let ends = sizes.iter().map(|size| {
        before += if sum > 0 { *size } else { 1 };
        let end = i64::from(room) * before / sum.max(if sum > 0 { 1 } else { count }).max(1);
        end as i32 - core::mem::replace(&mut given, end as i32)
    });
    ends.collect()
}

/// What a column asks for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Column {
    /// The least it can be, and what it would like.
    low: i32,
    high: i32,
    /// So much of the whole table, of a hundred.
    share: Option<f32>,
    /// What a cell that asks for a share has beside that, where only the first row counts.
    edges: i32,
    /// The page has said how wide it is.
    said: bool,
    /// One that no cell begins in is not there: it takes no room, nor any beside it.
    there: bool,
}

/// The most of anything there is, so that sums of it hold.
pub const MOST_WIDE: i32 = 1 << 24;

/// The width a page has said, or the share it has asked for.
fn asked(len: &Len) -> (Option<i32>, Option<f32>) {
    match len {
        Len::Sum(_, share) if *share > 0.0 => (None, Some(*share)),
        len => (len.parts(None), None),
    }
}

/// Shares `more` between columns by how much each has, or evenly where none has any.
fn add_by(out: &mut [i32], more: i32, by: impl Fn(usize) -> Option<i32>) {
    let of: Vec<usize> = (0..out.len()).filter(|&n| by(n).is_some()).collect();
    let parts = part_out(more, of.iter().map(|&n| by(n).unwrap_or(0)));
    for (n, part) in of.into_iter().zip(parts) {
        out[n] += part;
    }
}

/// The columns in `room`: first as narrow as they can be, then those that ask for a share
/// as wide as that, then those that have said how wide they are, then the others, and what
/// is left goes to those that have said the least. With `held` what a page has said is
/// only passed when there is nothing else.
fn in_room(columns: &[Column], room: i32, held: bool) -> Vec<i32> {
    let there = |n: usize| columns[n].there;
    let low = |c: &Column| c.low;
    let by_share = |c: &Column| match c.share {
        Some(share) => (f64::from(room.max(0)) * f64::from(share) / 100.0) as i32,
        None => c.low,
    };
    let shared = |c: &Column| by_share(c).max(c.low);
    let said = |c: &Column| {
        if c.said && c.share.is_none() {
            c.high
        } else {
            shared(c)
        }
    };
    let full = |c: &Column| if c.share.is_none() { c.high } else { shared(c) };
    let steps: [&dyn Fn(&Column) -> i32; 4] = [&low, &shared, &said, &full];
    let mut out: Vec<i32> = columns.iter().map(low).collect();
    let mut left = room - out.iter().copied().total();
    for step in &steps[1..] {
        if left <= 0 {
            return out;
        }
        let grows: Vec<i32> = columns
            .iter()
            .zip(&out)
            .map(|(c, own)| step(c) - own)
            .collect();
        let sum = grows.iter().copied().total();
        if sum > left {
            add_by(&mut out, left, |n| Some(grows[n]).filter(|&g| g > 0));
            return out;
        }
        out.iter_mut()
            .zip(&grows)
            .for_each(|(own, more)| *own += more);
        left -= sum;
    }
    if left <= 0 {
        return out;
    }
    let open = |n: usize| there(n) && columns[n].share.is_none() && !columns[n].said;
    let fixed = |n: usize| there(n) && columns[n].share.is_none() && columns[n].said;
    let part = |n: usize| columns[n].share.filter(|_| there(n));
    let all = 0..columns.len();
    if all.clone().any(open) {
        add_by(&mut out, left, |n| open(n).then_some(columns[n].high));
    } else if all.clone().any(fixed) && !(held && all.clone().any(|n| part(n).is_some())) {
        add_by(&mut out, left, |n| fixed(n).then_some(columns[n].high));
    } else {
        add_by(&mut out, left, |n| part(n).map(|p| (p * 1000.0) as i32));
    }
    out
}

/// What each column asks for, by the cells in it and by what the page has said of it.
#[inline(never)]
pub fn columns_of(
    flow: &mut Flow,
    rows: &[Row<'_>],
    b: &Bx,
    between: i32,
    joined: Option<&Joined>,
) -> Vec<Column> {
    let mut columns: Vec<Column> = Vec::new();
    for said in &b.columns {
        let (wide, share) = asked(said);
        let wide = wide.unwrap_or(0).clamp(0, MOST_WIDE);
        columns.push(Column {
            low: if is_fixed(b) { wide } else { 0 },
            high: wide,
            edges: 0,
            share,
            said: wide > 0,
            there: wide > 0 || share.is_some(),
        });
    }
    let is_fixed = is_fixed(b);
    let mut across: Vec<(usize, usize, Column)> = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        if is_fixed && n > 0 {
            // Only the first row counts, but the others may have more columns.
            for (cell, at) in &row.cells {
                let end = (at + usize::from(cell.span.0)).min(MOST);
                columns.resize(columns.len().max(end), Column::default());
            }
            continue;
        }
        for (cell, at) in &row.cells {
            let end = (at + usize::from(cell.span.0)).min(MOST);
            columns.resize(columns.len().max(end), Column::default());
            let look = &cell.look;
            let mut edges = super::flow::across(look);
            let (mut low, mut high) = match is_fixed {
                true => (0, 0),
                false => flow.wants(cell),
            };
            if let Some(joined) = joined {
                // Of the lines it shares only its part counts.
                let shared = joined.cell(cell, (n, last_row(rows, n, cell)), *at);
                let own = (look.border[1] + look.border[3]) * PARTS;
                let more = shared[1] + shared[3] - own;
                (low, high) = ((low + more).max(0), (high + more).max(0));
                edges = (edges + more).max(0);
            }
            let (wide, share) = match look.display {
                Display::Cell => asked(&look.width),
                _ => (None, None),
            };
            if let Some(wide) = wide.filter(|w| *w > 0) {
                let wide = if look.border_box {
                    wide.max(edges)
                } else {
                    wide + edges
                };
                let most = look.most[0]
                    .parts(None)
                    .map(|m| m + if look.border_box { 0 } else { edges });
                let wide = most.map_or(wide, |m| wide.min(m));
                high = wide.max(low);
                if is_fixed {
                    low = wide;
                }
            }
            let asks = Column {
                low: low.min(MOST_WIDE),
                high: high.min(MOST_WIDE),
                share,
                edges: if share.is_some() && !look.border_box {
                    edges
                } else {
                    0
                },
                said: wide.is_some_and(|w| w > 0),
                there: true,
            };
            let column = &mut columns[*at];
            column.there = true;
            if end - at <= 1 {
                if is_fixed && (column.said || column.share.is_some()) {
                    continue;
                }
                column.low = column.low.max(asks.low);
                // One that has said how wide it is has the last word over what it holds.
                column.high = match (column.said, asks.said) {
                    (true, false) => column.high.max(asks.low),
                    (false, true) => asks.high.max(column.low),
                    _ => column.high.max(asks.high),
                };
                column.said |= asks.said;
                column.edges = column.edges.max(asks.edges);
                column.share = match (column.share, asks.share) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            } else {
                across.push((*at, end, asks));
            }
        }
    }
    across.sort_by_key(|(from, to, _)| (to - from, *from));
    for (from, to, asks) in across {
        over_several(&mut columns[from..to], &asks, between, is_fixed);
    }
    // Together they never ask for more than all of it.
    let mut left = 100.0f32;
    for column in &mut columns {
        if let Some(share) = &mut column.share {
            *share = share.min(left);
            left -= *share;
        }
        column.high = column.high.max(column.low);
    }
    columns
}

/// What a cell over several columns lacks is shared out between them.
fn over_several(part: &mut [Column], asks: &Column, between: i32, is_fixed: bool) {
    let count = part.iter().filter(|c| c.there).count().max(1) as i32;
    // The room between them is its too.
    let gaps = times(between, count - 1);
    let (low, high) = ((asks.low - gaps).max(0), (asks.high - gaps).max(0));
    if is_fixed {
        let open = |c: &Column| !c.said && c.share.is_none();
        let each = part.len() as i32;
        for column in part.iter_mut().filter(|c| open(c)) {
            column.there = true;
            if asks.said {
                (column.low, column.high, column.said) = (low / each, low / each, true);
            }
            column.share = asks.share.map(|s| s / each as f32);
            column.edges = asks.edges / each;
        }
        return;
    }
    if let Some(share) = asks.share {
        let taken: f32 = part.iter().filter_map(|c| c.share).sum();
        let open = |c: &Column| c.there && c.share.is_none();
        let sum = part.iter().filter(|c| open(c)).map(|c| c.high).total();
        let opens = part.iter().filter(|c| open(c)).count();
        if share > taken && opens > 0 {
            for column in part.iter_mut().filter(|c| open(c)) {
                let own = match sum {
                    0 => 1.0 / opens as f32,
                    sum => column.high as f32 / sum as f32,
                };
                column.share = Some((share - taken) * own);
            }
        }
    }
    let lows = in_room(part, low, asks.said);
    let highs = in_room(part, high, asks.said);
    for ((column, low), high) in part.iter_mut().zip(lows).zip(highs) {
        column.low = column.low.max(low);
        column.high = column.high.max(high).max(column.low);
    }
}

/// Whether it is only what the page says of the first row that decides.
fn is_fixed(b: &Bx) -> bool {
    b.look.fixed && !b.look.width.is_auto() && b.look.display == Display::Table
}

/// The least a table can be, and what it would like: so much that those of its columns
/// that ask for a share of it have what they want.
pub fn wants(columns: &[Column], between: i32) -> (i32, i32) {
    let there = columns.iter().filter(|c| c.there).count() as i32;
    let gaps = times(between.max(0), there + 1);
    let gaps = if columns.is_empty() {
        2 * between.max(0)
    } else {
        gaps
    };
    let low = columns.iter().map(|c| c.low).total();
    let high = columns.iter().map(|c| c.high).total();
    let (mut shares, mut others, mut most) = (0.0f64, 0i64, 0.0f64);
    for column in columns {
        match column.share {
            Some(share) if share > 0.0 => {
                shares += f64::from(share);
                most = most.max(f64::from(column.high) * 100.0 / f64::from(share));
            }
            _ => others += i64::from(column.high),
        }
    }
    if others > 0 && shares > 0.0 {
        let rest = 100.0 - shares;
        most = most.max(if rest > 0.01 {
            others as f64 * 100.0 / rest
        } else {
            f64::MAX
        });
    }
    let high = high.max(most.min(f64::from(MOST_WIDE)) as i32).max(low);
    (low.saturating_add(gaps), high.saturating_add(gaps))
}

/// The columns when only the first row and the `<col>`s say how wide they are: the others
/// share what is left evenly.
fn fixed(columns: &[Column], room: i32) -> Vec<i32> {
    let own = columns.iter().map(|c| match c.share {
        Some(share) => Some((f64::from(room) * f64::from(share) / 100.0) as i32 + c.edges),
        None => c.said.then_some(c.low.max(c.high)),
    });
    let own: Vec<Option<i32>> = own.collect();
    let left = room - own.iter().flatten().copied().total();
    let mut out: Vec<i32> = own.iter().map(|o| o.unwrap_or(0)).collect();
    if left > 0 {
        let open = own.iter().any(Option::is_none);
        add_by(&mut out, left, |n| match open {
            true => own[n].is_none().then_some(0),
            false => own[n],
        });
    }
    out
}

/// What a row is, when it is to be made higher.
#[derive(Debug, Clone, Copy, Default)]
struct High {
    high: i32,
    /// The page has said how high it is, or what share of the table.
    said: bool,
    share: Option<f32>,
    /// A cell that goes on below it begins here.
    begins: bool,
    /// It is not to be seen at all.
    fallen: bool,
}

/// Makes rows higher, `more` together: first those that ask for a share of the `whole`,
/// then those the page has said nothing of, and else all by how high they are.
fn heighten(rows: &mut [&mut High], mut more: i32, whole: Option<i32>, spans: bool) {
    if more <= 0 || rows.is_empty() {
        return;
    }
    let add = |rows: &mut [&mut High], more: i32, which: &dyn Fn(usize, &High) -> Option<i32>| {
        let mut out = alloc::vec![0; rows.len()];
        add_by(&mut out, more, |n| {
            which(n, rows[n]).filter(|_| !rows[n].fallen)
        });
        rows.iter_mut().zip(out).for_each(|(r, v)| r.high += v);
    };
    if let Some(whole) = whole {
        let lacks = |r: &High| {
            let share = f64::from(r.share?) / 100.0;
            let own = (f64::from(whole) * share) as i32 - r.high;
            (own > 0).then_some(own)
        };
        let sum = rows.iter().filter_map(|r| lacks(r)).total();
        if sum > 0 {
            add(rows, sum.min(more), &|_, r| lacks(r));
            more -= sum.min(more);
        }
    }
    let open = |r: &High| r.high > 0 && !r.said && (r.share.is_none() || whole.is_none());
    if more <= 0 {
    } else if spans && rows.iter().skip(1).any(|r| r.begins) {
        add(rows, more, &|n, r| (n > 0 && r.begins).then_some(r.high));
    } else if rows.iter().any(|r| open(r)) {
        add(rows, more, &|_, r| open(r).then_some(r.high));
    } else if rows.iter().any(|r| r.high == 0 && !r.fallen) {
        let last = rows.iter().rposition(|r| r.high == 0 && !r.fallen);
        add(rows, more, &|n, r| {
            (r.high == 0 && (!spans || Some(n) == last)).then_some(0)
        });
    } else {
        add(rows, more, &|_, r| Some(r.high));
    }
}

/// Whether the cell stands on the same line as others in its row.
fn stands_on_line(cell: &Bx) -> bool {
    cell.look.display == Display::Cell
        && !matches!(cell.look.hang, Hang::Top | Hang::Middle | Hang::Bottom)
}

/// How far down in a cell its first line of words is, or the foot of what is in it.
fn line_from(frag: &Frag<'_>) -> i32 {
    let under = frag
        .look
        .as_ref()
        .map_or(0, |l| super::flow::around(l, frag.w)[2]);
    frag.base.unwrap_or(frag.filled - under)
}

#[inline(never)]
pub fn lay<'b>(flow: &mut Flow, b: &'b Bx, w: i32, h: Option<i32>) -> InsideOf<'b> {
    let joined = Joined::of(b);
    let gap = |n: usize| match &joined {
        Some(_) => 0,
        None => b.look.gap[n].part(0).max(0),
    };
    let between = gap(1);
    let rows = rows_of(b);
    let columns = columns_of(flow, &rows, b, between, joined.as_deref());
    let count = columns.len();
    let edge = between;
    let apart = gap(0);
    let there = columns.iter().filter(|c| c.there).count() as i32;
    let room = (w - times(between, there + 1)).max(0);
    let wide = match is_fixed(b) {
        true => fixed(&columns, room),
        false => in_room(&columns, room, false),
    };
    // Where each begins. One that is not there begins where the next does.
    let mut starts = Vec::with_capacity(count + 1);
    let mut x = edge;
    for (own, column) in wide.iter().zip(&columns) {
        starts.push(x);
        x = (x + own + if column.there { between } else { 0 }).min(super::flow::FURTHEST);
    }
    starts.push(x);
    let mut kids: Vec<Frag<'b>> = Vec::new();
    let mut y = 0;
    // What stands over and under it is as wide as its outside, and outside its lines.
    let sides = match &joined {
        Some(joined) => joined.edges,
        None => super::flow::around(&b.look, w),
    };
    let block = |flow: &mut Flow, kid: &'b Bx, y: &mut i32, kids: &mut Vec<Frag<'b>>| {
        let out = match (kid.look.caption, kid.look.below) {
            (false, _) => [0; 3],
            (_, false) => [sides[3], sides[1], -sides[0]],
            (_, true) => [sides[3], sides[1], sides[2]],
        };
        let w = w + out[0] + out[1];
        let room = Room {
            wide: w,
            ..Room::default()
        };
        let mut frag = flow.alone(kid, room);
        frag.y = *y + kid.look.margin[0].part(w);
        *y = frag.y + frag.h + kid.look.margin[2].part(w);
        (frag.x, frag.y) = (frag.x - out[0], frag.y + out[2]);
        kids.push(frag);
    };
    let over = |k: &&Bx| k.look.display == Display::Block && !k.look.below;
    for kid in b.kids.iter().filter(over) {
        block(flow, kid, &mut y, &mut kids);
    }
    let above = y;
    if !rows.is_empty() {
        y += apart;
    }
    // Every cell as wide as its columns, and then the rows by the highest in each.
    let mut laid: Vec<Vec<(Frag<'b>, usize, usize)>> = Vec::with_capacity(rows.len());
    let mut highs: Vec<High> = Vec::with_capacity(rows.len());
    let mut lines: Vec<i32> = Vec::with_capacity(rows.len());
    for (n, row) in rows.iter().enumerate() {
        let mut own = High::default();
        if let Some(row) = row.row {
            let (high, share) = asked(&row.look.height);
            own.fallen = row.look.fallen;
            own.high = high.unwrap_or(0).max(0);
            (own.said, own.share) = (own.high > 0, share);
        }
        let mut cells = Vec::with_capacity(row.cells.len());
        // Those that stand on one line, and how far that is down.
        let (mut line, mut below) = (0, None);
        for (cell, at) in &row.cells {
            let end = (at + usize::from(cell.span.0)).min(count);
            // What is no cell goes across them all.
            let end = if cell.look.display == Display::Cell {
                end
            } else {
                count.max(1)
            };
            let wide = starts[end.min(count)] - starts[*at] - between;
            let last = last_row(&rows, n, cell);
            let room = Room {
                wide,
                w: Some(wide.max(0)),
                lines: joined.as_ref().map(|j| j.cell(cell, (n, last), *at)),
                ..Room::default()
            };
            let mut frag = flow.alone(cell, room);
            frag.x = starts[*at];
            let foot = frag.h;
            if stands_on_line(cell) {
                let own = line_from(&frag);
                line = line.max(own);
                if last == n {
                    // Less than nothing, where its words stand under its foot.
                    below = below.max(Some(frag.h - own));
                }
            }
            if last == n {
                own.high = own.high.max(foot);
                let (said, share) = asked(&cell.look.height);
                own.said |= said.is_some_and(|h| h > 0);
                own.share = own.share.or(share);
            } else {
                own.begins = true;
            }
            cells.push((frag, n, last));
        }
        own.high = own.high.max(line + below.unwrap_or(-line));
        if own.fallen {
            own.high = 0;
        }
        lines.push(line);
        highs.push(own);
        laid.push(cells);
    }
    // What a cell over several rows lacks is shared out between them, those over the
    // fewest first.
    let mut over: Vec<(usize, usize, i32)> = Vec::new();
    let spanning = laid.iter().flatten().filter(|c| c.2 > c.1);
    over.extend(spanning.map(|(frag, from, to)| (*from, *to, frag.h)));
    over.sort_by_key(|(from, to, _)| (to - from, *from));
    for (from, to, high) in over {
        let part = &mut highs[from..=to];
        let seen = part.iter().filter(|r| !r.fallen).count() as i32;
        let has = part.iter().map(|r| r.high).total() + times(apart, (seen - 1).max(0));
        let mut part: Vec<&mut High> = part.iter_mut().collect();
        heighten(&mut part, high - has, None, true);
    }
    let seen = highs.iter().filter(|r| !r.fallen).count() as i32;
    let gaps = times(apart, seen.max(1));
    // Higher than what is in it: the rows share out the rest, and first those that are in
    // neither its head nor its foot.
    let used = y - above + highs.iter().map(|r| r.high).total() + gaps;
    if let Some(rest) = h.map(|h| h - used).filter(|&r| r > 0) {
        let whole = h.map(|h| h - gaps - apart);
        let is_body = |r: &Row<'_>| r.group.is_none_or(|g| g.look.stands == Stands::Among);
        let any = rows.iter().any(is_body);
        let part = highs
            .iter_mut()
            .zip(&rows)
            .filter(|(_, r)| !any || is_body(r));
        let mut part: Vec<&mut High> = part.map(|p| p.0).collect();
        heighten(&mut part, rest, whole, false);
    }
    let mut aparts: Vec<i32> = highs
        .iter()
        .map(|r| if r.fallen { 0 } else { apart })
        .collect();
    if let Some(last) = aparts.last_mut().filter(|_| seen == 0) {
        *last = apart;
    }
    let highs: Vec<i32> = highs.iter().map(|r| r.high).collect();
    let mut tops = Vec::with_capacity(rows.len() + 1);
    for (high, apart) in highs.iter().zip(&aparts) {
        tops.push(y);
        y = (y + high + apart).min(super::flow::FURTHEST);
    }
    tops.push(y);
    let reaches = laid.iter().flatten().any(|c| c.2 > c.1);
    // The columns lie behind the rows, as high as all of them.
    for (at, from, span, look) in &b.cols {
        let (from, to) = ((*from).min(count), (from + span).min(count));
        if look.display == Display::None || rows.is_empty() {
            continue;
        }
        kids.push(Frag {
            x: starts[from],
            y: tops[0],
            w: (starts[to] - starts[from] - between).max(0),
            h: tops[rows.len() - 1] + highs[rows.len() - 1] - tops[0],
            at: Some(*at),
            look: Some(bare(look)),
            ..Frag::default()
        });
    }
    // A part with no rows is a place all the same: right under the one before it.
    let mut foot = tops[0];
    for part in in_order(b, 0) {
        if part.look.display != Display::Group {
            continue;
        }
        let own = |r: &Row<'_>| r.group.is_some_and(|g| core::ptr::eq(g, part));
        match rows.iter().rposition(own) {
            Some(last) => foot = tops[last] + highs[last],
            None if part.at.is_some() => kids.push(Frag {
                x: if rows.is_empty() { 0 } else { edge },
                y: foot,
                w: match rows.is_empty() {
                    true => w,
                    false => (x - between - edge).max(0),
                },
                at: part.at,
                ..Frag::default()
            }),
            None => {}
        }
    }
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
            // Lines round a row are only seen where cells share theirs, and drawn with those.
            look = bare(&look);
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
            let high = tops[to] + highs[to] - tops[from];
            let left = (high - frag.filled).max(0);
            match frag.look.as_ref().map(|l| l.hang) {
                Some(Hang::Middle) => frag.inwards(0, left / 2),
                Some(Hang::Bottom) => frag.inwards(0, left),
                Some(Hang::Top) | None => {}
                _ => {
                    let own = line_from(&frag);
                    frag.inwards(0, (lines[from] - own).clamp(0, left.max(0)));
                }
            }
            frag.y = tops[from];
            frag.h = high;
            kids.push(frag);
        }
    }
    if let Some(joined) = &joined {
        joined.drawn(&starts, &tops, &mut kids);
    }
    let free: Vec<&'b Bx> = b.kids.iter().filter(|k| k.look.is_free()).collect();
    let mut low = if rows.is_empty() {
        y
    } else {
        y - apart + apart
    };
    let under = low;
    for kid in b.kids.iter().filter(|k| k.look.caption && k.look.below) {
        block(flow, kid, &mut low, &mut kids);
    }
    // It stands on the line of its first row, or on the foot of what is in that when no
    // cell in it stands on one.
    let first = rows.first().map(|row| {
        let on_line = row.cells.iter().any(|c| stands_on_line(c.0));
        let under = row
            .cells
            .iter()
            .map(|c| super::flow::around(&c.0.look, w)[2]);
        tops[0]
            + match on_line {
                true => lines[0],
                false => highs[0] - under.min().unwrap_or(0),
            }
    });
    InsideOf::new(kids, low.max(0), &free)
        .after((above, low - under))
        .on_line(first)
}
