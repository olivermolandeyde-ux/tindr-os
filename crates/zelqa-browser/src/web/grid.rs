// SPDX-License-Identifier: Apache-2.0
//! Grids: tracks of a size of their own, of a share, or as large as what is in them.

use alloc::vec::Vec;

use super::boxes::Bx;
use super::flow::{Cell, Flow, Frag, InsideOf, Total, own_align, spread};
use super::look::{Align, Line, Look, Track};
use super::value::{Len, round};

const MOST: usize = 400;

/// The size a track has whatever is in it.
fn plain_size(track: &Track, room: Option<i32>) -> Option<i32> {
    match track {
        Track::Size(len) => len.parts(room),
        Track::Between(low, high) => {
            let high = plain_size(high, room);
            plain_size(low, room)
                .map(|l| high.map_or(l, |h| h.max(l)))
                .or(high)
        }
        _ => None,
    }
}

/// The tracks with those that fill the room written out, and which of them are to go
/// when nothing is put in them.
fn written_out(tracks: &[Track], room: Option<i32>, gap: i32) -> (Vec<Track>, Vec<bool>) {
    let (mut out, mut goes) = (Vec::new(), Vec::new());
    let others: i32 = tracks
        .iter()
        .filter(|t| !matches!(t, Track::Repeat(..)))
        .map(|t| plain_size(t, room).unwrap_or(0) + gap)
        .sum();
    for track in tracks {
        let Track::Repeat(each, fit) = track else {
            out.push(track.clone());
            goes.push(false);
            continue;
        };
        // A share never decides how many there is room for, but its least does.
        let least = |t: &Track| match t {
            Track::Between(low, high) => plain_size(low, room)
                .or_else(|| plain_size(high, room))
                .unwrap_or(0),
            t => plain_size(t, room).unwrap_or(0),
        };
        let one: i32 = each.iter().map(|t| least(t) + gap).sum();
        let times = match room {
            Some(room) if one > 0 => ((room - others + gap) / one).max(1),
            _ => 1,
        };
        for _ in 0..times {
            if out.len() + each.len() > MOST {
                break;
            }
            out.extend(each.iter().cloned());
            goes.resize(out.len(), *fit);
        }
    }
    (out, goes)
}

/// Where a thing asks to be along one side: from which track, and over how many.
fn asked(
    lines: &[Line; 2],
    count: usize,
    area: impl Fn(&str) -> Option<(usize, usize)>,
) -> (Option<usize>, usize) {
    let line = |line: &Line, end: bool| -> Option<i32> {
        match line {
            Line::At(n) if *n > 0 => Some(n - 1),
            Line::At(n) => Some(count as i32 + 1 + n),
            Line::Area(name) => {
                let bare = name
                    .strip_suffix("-start")
                    .or_else(|| name.strip_suffix("-end"));
                let found = area(name).or_else(|| area(bare?))?;
                let end = if bare.is_some() {
                    name.ends_with("-end")
                } else {
                    end
                };
                Some(if end { found.1 as i32 } else { found.0 as i32 })
            }
            _ => None,
        }
    };
    let (from, to) = (line(&lines[0], false), line(&lines[1], true));
    let span = lines.iter().find_map(|l| match l {
        Line::Span(n) => Some(*n as usize),
        _ => None,
    });
    let place = |v: i32| v.clamp(0, MOST as i32) as usize;
    match (from, to) {
        (Some(a), Some(b)) => {
            let (a, b) = (place(a.min(b)), place(a.max(b)));
            (Some(a), (b - a).max(1))
        }
        (Some(a), None) => (Some(place(a)), span.unwrap_or(1)),
        (None, Some(b)) => {
            let span = span.unwrap_or(1);
            (Some(place(b).saturating_sub(span)), span)
        }
        (None, None) => (None, span.unwrap_or(1)),
    }
}

/// What each track came to.
struct Sizes<'t> {
    tracks: &'t [Track],
    low: Vec<i32>,
    high: Vec<i32>,
}

impl<'t> Sizes<'t> {
    fn new(tracks: &'t [Track], room: Option<i32>) -> Self {
        let low = tracks.iter().map(|t| match t {
            Track::Size(len) => len.parts(room).unwrap_or(0).max(0),
            Track::Between(low, _) => plain_size(low, room).unwrap_or(0).max(0),
            _ => 0,
        });
        let low: Vec<i32> = low.collect();
        let high = tracks.iter().zip(&low).map(|(t, low)| match t {
            Track::Between(_, high) => plain_size(high, room).unwrap_or(*low).max(*low),
            _ => *low,
        });
        let high = high.collect();
        Sizes { tracks, low, high }
    }

    /// Whether what is in the track decides its least, and its most.
    fn open(&self, at: usize) -> (bool, bool) {
        let by_content = |t: &Track| match t {
            Track::Size(len) => matches!(len, Len::Auto | Len::MaxContent | Len::MinContent),
            Track::Auto => true,
            _ => false,
        };
        match &self.tracks[at] {
            Track::Share(_) => (true, false),
            Track::Between(low, high) => {
                // `minmax(auto, …)`, and what is so high that it must be made out.
                (by_content(low), by_content(high))
            }
            t => (by_content(t), by_content(t)),
        }
    }

    fn share(&self, at: usize) -> f32 {
        match &self.tracks[at] {
            Track::Share(v) => v.max(0.0),
            Track::Between(_, high) => match **high {
                Track::Share(v) => v.max(0.0),
                _ => 0.0,
            },
            _ => 0.0,
        }
    }

    /// Makes room for something that wants from `least` to `most` over some tracks.
    fn fill(&mut self, from: usize, span: usize, (least, most): (i32, i32), gap: i32) {
        let to = (from + span).min(self.tracks.len());
        if span == 1 && from < to {
            let (low, high) = self.open(from);
            if low {
                self.low[from] = self.low[from].max(least);
            }
            if high {
                self.high[from] = self.high[from].max(most);
            }
            self.high[from] = self.high[from].max(self.low[from]);
            return;
        }
        // What it lacks goes to those of its tracks that go by what is in them.
        let gaps = gap * (to.saturating_sub(from) as i32 - 1).max(0);
        if (from..to).any(|t| self.share(t) > 0.0) {
            return;
        }
        let open: Vec<usize> = (from..to).filter(|&t| self.open(t).0).collect();
        let count = open.len() as i32;
        if count == 0 {
            return;
        }
        let low: i32 = self.low[from..to].iter().sum();
        let high: i32 = self.high[from..to].iter().sum();
        let lacks = ((least - gaps - low).max(0), (most - gaps - high).max(0));
        for t in open {
            self.low[t] += (lacks.0 + count - 1) / count;
            self.high[t] = (self.high[t] + (lacks.1 + count - 1) / count).max(self.low[t]);
        }
    }

    /// The sizes in a room, which is shared out when it is known.
    fn end(self, room: Option<i32>, gaps: i32, fills: bool) -> Vec<i32> {
        let mut out = self.low.clone();
        let count = out.len();
        let shares: f32 = (0..count).map(|t| self.share(t)).sum();
        let Some(room) = room else {
            // Each share as large as the one that asks for the most.
            let each = (0..count)
                .filter(|&t| self.share(t) > 0.0)
                .map(|t| self.low[t].max(self.high[t]) as f32 / self.share(t).max(1.0))
                .fold(0.0, f32::max);
            for (t, own) in out.iter_mut().enumerate() {
                *own = match self.share(t) {
                    0.0 => self.high[t].max(*own),
                    share => round(each * share).max(*own),
                };
            }
            return out;
        };
        let mut left = room - gaps - out.iter().copied().total();
        // First those with an end of their own, evenly, up to it.
        for _ in 0..8 {
            let can: Vec<usize> = (0..count)
                .filter(|&t| self.share(t) == 0.0 && out[t] < self.high[t])
                .collect();
            if left <= 0 || can.is_empty() {
                break;
            }
            let each = (left / can.len() as i32).max(1);
            for t in can {
                let more = each.min(self.high[t] - out[t]).min(left);
                out[t] += more;
                left -= more;
            }
        }
        if shares > 0.0 {
            // Then the shares, of all that no other has. One whose least is more than its
            // share keeps that, and the rest share what is then left.
            let others: i32 = (0..count)
                .filter(|&t| self.share(t) == 0.0)
                .map(|t| out[t])
                .sum();
            let mut held = alloc::vec![false; count];
            for _ in 0..count {
                let kept: i32 = (0..count).filter(|&t| held[t]).map(|t| self.low[t]).sum();
                let sum: f32 = (0..count)
                    .filter(|&t| !held[t])
                    .map(|t| self.share(t))
                    .sum();
                let whole = (room - gaps - others - kept).max(0) as f32;
                let each = whole / sum.max(1.0);
                let mut changed = false;
                // Rounded where each ends, so that together they are the whole.
                let mut end = 0.0;
                for t in 0..count {
                    if self.share(t) > 0.0 && !held[t] {
                        let from = round(end);
                        end += each * self.share(t);
                        out[t] = round(end) - from;
                        if out[t] < self.low[t] {
                            out[t] = self.low[t];
                            held[t] = true;
                            changed = true;
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
        } else if fills && left > 0 {
            // Only those that are `auto`: one as high as what is in it stays so.
            let even = |t: &Track| matches!(t, Track::Auto | Track::Size(Len::Auto));
            let grows = |t: &usize| match &self.tracks[*t] {
                Track::Between(_, high) => even(high),
                t => even(t),
            };
            let open: Vec<usize> = (0..count).filter(grows).collect();
            let count = open.len() as i32;
            for (n, t) in open.into_iter().enumerate() {
                out[t] += left / count + i32::from((n as i32) < left % count);
            }
        }
        out
    }
}

struct Placed<'b> {
    b: &'b Bx,
    column: (usize, usize),
    row: (usize, usize),
}

/// Gives each its place: first those that ask for one, then the rest where there is room.
fn places<'b>(look: &Look, members: &[&'b Bx], columns: &mut usize) -> (Vec<Placed<'b>>, usize) {
    let area = |down: bool| {
        move |name: &str| -> Option<(usize, usize)> {
            let mut found: Option<(usize, usize)> = None;
            for (r, row) in look.areas.iter().enumerate() {
                for (c, own) in row.iter().enumerate() {
                    if own == name {
                        let at = if down { r } else { c };
                        found = Some(match found {
                            Some((a, b)) => (a.min(at), b.max(at + 1)),
                            None => (at, at + 1),
                        });
                    }
                }
            }
            // Lines have names of their own too, and two of them say an area.
            let lines = &look.named[usize::from(down)];
            let line = |own: &dyn Fn(&str) -> bool| lines.iter().find(|l| own(&l.0)).map(|l| l.1);
            let ends = |end: &'static str| {
                line(&move |own: &str| own.strip_suffix(end).is_some_and(|own| own == name))
            };
            found
                .or_else(|| line(&|own| own == name).map(|at| (at, at)))
                .or_else(|| Some((ends("-start")?, ends("-end")?)))
        }
    };
    let rows = look.rows.len().max(look.areas.len());
    let mut wanted = Vec::with_capacity(members.len());
    for &b in members {
        let column = asked(&b.look.column, *columns, area(false));
        let row = asked(&b.look.row, rows, area(true));
        *columns = (*columns).max(column.0.unwrap_or(0) + column.1).min(MOST);
        wanted.push((b, column, row));
    }
    let count = (*columns).max(1);
    *columns = count;
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let free = |taken: &[Vec<bool>], c: usize, r: usize, w: usize, h: usize| {
        c + w <= count
            && (r..r + h).all(|r| {
                taken
                    .get(r)
                    .is_none_or(|row| !row[c..c + w].contains(&true))
            })
    };
    let mut out: Vec<Option<Placed<'b>>> = Vec::new();
    out.resize_with(wanted.len(), || None);
    let mut put = |taken: &mut Vec<Vec<bool>>, n: usize, c: usize, r: usize, w: usize, h: usize| {
        let (h, w) = (h.min(MOST), w.min(count - c.min(count - 1)));
        let c = c.min(count - 1);
        while taken.len() < r + h {
            taken.push(alloc::vec![false; count]);
        }
        for row in &mut taken[r..r + h] {
            row[c..c + w].fill(true);
        }
        out[n] = Some(Placed {
            b: wanted[n].0,
            column: (c, w),
            row: (r, h),
        });
    };
    for (n, (_, column, row)) in wanted.iter().enumerate() {
        if let (Some(c), Some(r)) = (column.0, row.0) {
            put(&mut taken, n, c, r, column.1, row.1);
        }
    }
    let (mut at_c, mut at_r) = (0, 0);
    for (n, (_, column, row)) in wanted.iter().enumerate() {
        let (w, h) = (column.1.min(count), row.1.min(MOST));
        match (column.0, row.0) {
            (Some(_), Some(_)) => {}
            (None, Some(r)) => {
                let c = (0..count).find(|&c| free(&taken, c, r, w, h)).unwrap_or(0);
                put(&mut taken, n, c, r, w, h);
            }
            (Some(c), None) => {
                let c = c.min(count - 1);
                let w = w.min(count - c);
                let mut r = if c < at_c { at_r + 1 } else { at_r };
                while !free(&taken, c, r, w, h) && r < 10_000 {
                    r += 1;
                }
                put(&mut taken, n, c, r, w, h);
                (at_c, at_r) = (c, r);
            }
            (None, None) => {
                if look.dense && wanted.len() < 2000 {
                    (at_c, at_r) = (0, 0);
                }
                while !free(&taken, at_c, at_r, w, h) && at_r < 10_000 {
                    at_c += 1;
                    if at_c + w > count {
                        (at_c, at_r) = (0, at_r + 1);
                    }
                }
                put(&mut taken, n, at_c, at_r, w, h);
            }
        }
    }
    (out.into_iter().flatten().collect(), taken.len())
}

/// How narrow a grid can be and how wide it would like to be, without its edges.
#[inline(never)]
pub fn wants(flow: &mut Flow, b: &Bx) -> (i32, i32) {
    let look = &b.look;
    let members: Vec<&Bx> = b.kids.iter().filter(|k| !k.look.is_free()).collect();
    let gap = look.gap[1].part(0).max(0);
    let (mut columns, _) = written_out(&look.columns, None, gap);
    let named = look.areas.iter().map(Vec::len).max().unwrap_or(0);
    let mut count = columns.len().max(named);
    if look.by_column && look.columns.is_empty() {
        count = count.max(members.len().div_ceil(look.rows.len().max(1)));
    }
    let (placed, _) = places(look, &members, &mut count);
    while columns.len() < count {
        columns.push(look.auto_columns.clone());
    }
    let gaps = gap * (count as i32 - 1).max(0);
    // At its widest what would share the room has as much as it wants.
    let shares = |t: &Track| match t {
        Track::Share(_) => true,
        Track::Between(_, high) => matches!(**high, Track::Share(_)),
        _ => false,
    };
    let open: Vec<Track> = columns
        .iter()
        .map(|t| if shares(t) { Track::Auto } else { t.clone() })
        .collect();
    let (mut least, mut most) = (Sizes::new(&columns, None), Sizes::new(&open, None));
    for alone in [true, false] {
        for p in placed.iter().filter(|p| (p.column.1 == 1) == alone) {
            let wants = flow.wants(p.b);
            let margins = p.b.look.margin[1].part(0) + p.b.look.margin[3].part(0);
            let (low, high) = (wants.0 + margins, wants.1 + margins);
            least.fill(p.column.0, p.column.1, (low, low), gap);
            most.fill(p.column.0, p.column.1, (high, high), gap);
        }
    }
    let least = least.low.iter().copied().total() + gaps;
    (least, (most.high.iter().copied().total() + gaps).max(least))
}

#[inline(never)]
pub fn lay<'b>(
    flow: &mut Flow,
    b: &'b Bx,
    w: i32,
    h: Option<i32>,
    least: Option<i32>,
) -> InsideOf<'b> {
    let look = &b.look;
    let (mut members, mut free) = (Vec::new(), Vec::new());
    for kid in &b.kids {
        match kid.look.is_free() {
            true => free.push(kid),
            false => members.push(kid),
        }
    }
    members.sort_by_key(|k| k.look.order);
    let gap = (
        look.gap[1].part(w).max(0),
        look.gap[0].part(h.unwrap_or(0)).max(0),
    );
    let (mut columns, mut goes) = written_out(&look.columns, Some(w), gap.0);
    let named = look.areas.iter().map(Vec::len).max().unwrap_or(0);
    let mut count = columns.len().max(named);
    // All beside each other, when that is the way they go on.
    if look.by_column && look.columns.is_empty() {
        let rows = look.rows.len().max(1);
        count = count.max(members.len().div_ceil(rows));
    }
    let (placed, row_count) = places(look, &members, &mut count);
    while columns.len() < count {
        columns.push(look.auto_columns.clone());
        goes.push(false);
    }
    // Those that were only there to fill the room, and hold nothing.
    let holds = |t: usize| {
        placed
            .iter()
            .any(|p| (p.column.0..p.column.0 + p.column.1).contains(&t))
    };
    let gone: Vec<bool> = (0..count).map(|t| goes[t] && !holds(t)).collect();
    for (track, gone) in columns.iter_mut().zip(&gone) {
        if *gone {
            *track = Track::Size(Len::ZERO);
        }
    }
    let there = gone.iter().filter(|g| !**g).count() as i32;
    let mut sizes = Sizes::new(&columns, Some(w));
    for alone in [true, false] {
        for p in placed.iter().filter(|p| (p.column.1 == 1) == alone) {
            let wants = flow.wants(p.b);
            let margins = p.b.look.margin[1].part(0) + p.b.look.margin[3].part(0);
            // What cuts its content can be as narrow as it is told.
            let low = if p.b.look.cut { 0 } else { wants.0 + margins };
            sizes.fill(p.column.0, p.column.1, (low, wants.1 + margins), gap.0);
        }
    }
    let gaps = gap.0 * (there - 1).max(0);
    let fills = matches!(look.justify, Align::Stretch | Align::Auto | Align::Start);
    let wide = sizes.end(Some(w), gaps, fills);
    let used: i32 = wide.iter().copied().total() + gaps;
    let (mut x, between) = spread(look.justify, w - used, there as usize);
    let mut lefts = Vec::with_capacity(count);
    for (own, gone) in wide.iter().zip(&gone) {
        lefts.push(x);
        x += own + if *gone { 0 } else { gap.0 + between };
    }
    // Every thing as wide as its cell, and then the rows as high as what is in them.
    let across = |b: &Bx| match b.look.justify_self {
        Align::Auto => look.justify_items,
        own => own,
    };
    let mut cells: Vec<(Cell<'b>, (usize, usize), i32, i32)> = Vec::with_capacity(placed.len());
    let (rows, _) = written_out(&look.rows, h, gap.1);
    let mut rows = rows;
    while rows.len() < row_count {
        rows.push(look.auto_rows.clone());
    }
    let mut sizes = Sizes::new(&rows, h);
    for p in &placed {
        let last = p.column.0 + p.column.1 - 1;
        let own = lefts[last] + wide[last] - lefts[p.column.0];
        let cell = flow.in_cell(p.b, across(p.b), own, None, false);
        cells.push((cell, p.row, lefts[p.column.0], own));
    }
    for alone in [true, false] {
        for (cell, row, ..) in cells.iter().filter(|c| (c.1.1 == 1) == alone) {
            let high = cell.high();
            sizes.fill(row.0, row.1, (high, high), gap.1);
        }
    }
    let gaps = gap.1 * (rows.len() as i32 - 1).max(0);
    let asked = h.or(least);
    let fills = matches!(look.align_all, Align::Stretch | Align::Auto);
    let natural: i32 = sizes.low.iter().copied().total() + gaps;
    // At least so high, but never lower than what is in it.
    let room = asked.filter(|&a| h.is_some() || a > natural);
    let high = sizes.end(room, gaps, fills);
    let used: i32 = high.iter().copied().total() + gaps;
    let whole = h.unwrap_or(used.max(least.unwrap_or(0)));
    let (mut y, between) = spread(look.align_all, whole - used, rows.len());
    let mut tops = Vec::with_capacity(rows.len());
    for own in &high {
        tops.push(y);
        y += own + gap.1 + between;
    }
    let mut kids: Vec<Frag<'b>> = Vec::with_capacity(cells.len());
    for (cell, row, x, own) in cells {
        let last = row.0 + row.1 - 1;
        let tall = tops[last] + high[last] - tops[row.0];
        let how = (across(cell.b), own_align(cell.b, look.align));
        flow.settle(cell, how, (x, tops[row.0], own, tall), &mut kids);
    }
    InsideOf::new(kids, whole, &free).free_in((w, whole), |k| (across(k), own_align(k, look.align)))
}
