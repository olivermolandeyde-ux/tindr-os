// SPDX-License-Identifier: Apache-2.0
//! Grids: tracks of a size of their own, of a share, or as large as what is in them.

use alloc::rc::Rc;
use alloc::vec::Vec;

use super::boxes::Bx;
use super::flow::{Cell, Flow, Frag, InsideOf, Total, around, on, own_align, spread, times};
use super::look::{Align, Display, Line, Look, Track};
use super::value::{Len, round};

/// So many columns there may be, and so many rows a thing may ask for or cover.
const MOST: usize = 400;
const MOST_DOWN: usize = 10_000;
const MOST_OVER: usize = 1000;
/// The most a track can be that has no end of its own.
const OPEN: i32 = i32::MAX;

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
        .total();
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
        let one = each.iter().map(|t| least(t) + gap).total();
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
    most: usize,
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
    let place = |v: i32| v.clamp(0, most as i32) as usize;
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

/// What decides the least a track is.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Low {
    Said(i32),
    /// The least of what is in it, which is nothing for one that cuts its content.
    Auto,
    /// As narrow as its content can be, or as wide as it would like to be.
    Min,
    Max,
}

/// What decides the most.
#[derive(Debug, Clone, Copy, PartialEq)]
enum High {
    Said(i32),
    Min,
    /// As much as its content would like, up to so much.
    Max(i32),
    Share(f32),
}

/// What something in a grid asks of the tracks it covers.
#[derive(Debug, Clone, Copy)]
struct Asks {
    from: usize,
    span: usize,
    /// The least it may be made, the least it can be without anything standing outside
    /// it, and what it would like.
    least: i32,
    low: i32,
    high: i32,
    /// What is round it, which it is never less than.
    edges: i32,
    /// Whether it is only what is in it that decides the least.
    by_content: bool,
}

/// Which tracks one step is about, and what of a thing it makes room for.
type Step = (fn(Low) -> bool, fn(&Asks) -> i32);

/// What each track came to.
struct Sizes {
    low: Vec<Low>,
    high: Vec<High>,
    /// Those that take what is left over.
    auto: Vec<bool>,
    base: Vec<i32>,
    most: Vec<i32>,
    gap: i32,
}

/// Shares `extra` evenly between some tracks, each only up to its end. What is left is
/// given back.
fn evenly(mut extra: i32, of: &[usize], given: &mut [i32], end: impl Fn(usize) -> i32) -> i32 {
    let mut open: Vec<usize> = of.to_vec();
    while extra > 0 {
        open.retain(|&t| given[t] < end(t));
        if open.is_empty() {
            break;
        }
        let count = open.len() as i32;
        let (each, rest) = (extra / count, extra % count);
        for (n, &t) in open.iter().enumerate() {
            let part = each + i32::from((n as i32) < rest);
            let part = part.min(end(t) - given[t]);
            given[t] += part;
            extra -= part;
        }
    }
    extra
}

impl Sizes {
    fn new(tracks: &[Track], room: Option<i32>, gap: i32) -> Self {
        let low = |t: &Track| match t {
            Track::Size(Len::MinContent) => Low::Min,
            Track::Size(Len::MaxContent) => Low::Max,
            Track::Size(len) => len.parts(room).map_or(Low::Auto, |v| Low::Said(v.max(0))),
            _ => Low::Auto,
        };
        let high = |t: &Track| match t {
            Track::Size(Len::MinContent) => High::Min,
            Track::Size(len) => len
                .parts(room)
                .map_or(High::Max(OPEN), |v| High::Said(v.max(0))),
            Track::Share(v) => High::Share(v.max(0.0)),
            Track::Fit(len) => High::Max(len.parts(room).unwrap_or(OPEN)),
            _ => High::Max(OPEN),
        };
        let ends = |t: &Track| match t {
            Track::Between(a, b) => (low(a), high(b)),
            t => (low(t), high(t)),
        };
        let is_auto = |t: &Track| match t {
            Track::Between(_, high) => matches!(**high, Track::Auto | Track::Size(Len::Auto)),
            t => matches!(t, Track::Auto | Track::Size(Len::Auto)),
        };
        let (low, high): (Vec<Low>, Vec<High>) = tracks.iter().map(ends).unzip();
        let base: Vec<i32> = low
            .iter()
            .map(|l| if let Low::Said(v) = l { *v } else { 0 })
            .collect();
        let most = high.iter().zip(&base).map(|(h, base)| match h {
            High::Said(v) => (*v).max(*base),
            _ => OPEN,
        });
        Sizes {
            most: most.collect(),
            low,
            high,
            auto: tracks.iter().map(is_auto).collect(),
            base,
            gap,
        }
    }

    fn share(&self, at: usize) -> f32 {
        match self.high[at] {
            High::Share(v) => v,
            _ => 0.0,
        }
    }

    fn is_share(&self, at: usize) -> bool {
        matches!(self.high[at], High::Share(_))
    }

    fn gaps(&self, asks: &Asks) -> i32 {
        times(self.gap, asks.span as i32 - 1).max(0)
    }

    /// Makes room for all that is in the tracks: first for what is in one alone, then for
    /// what covers more and more of them, and last for what is in one that shares the room.
    fn hold(&mut self, all: &mut [Asks]) {
        let count = self.low.len();
        for a in all.iter_mut() {
            a.from = a.from.min(count.saturating_sub(1));
            a.span = a.span.clamp(1, (count - a.from).max(1));
        }
        if count == 0 {
            return;
        }
        let shares = |s: &Self, a: &Asks| (a.from..a.from + a.span).any(|t| s.is_share(t));
        for a in all.iter_mut() {
            let over = a.from..a.from + a.span;
            if !a.by_content {
                continue;
            }
            if a.span > 1 && shares(self, a) {
                a.least = 0;
            }
            // In tracks that all have an end it is no more than they can be.
            let ends = over.map(|t| match self.high[t] {
                High::Said(_) => Some(self.most[t]),
                _ => None,
            });
            if let Some(ends) = ends.collect::<Option<Vec<i32>>>() {
                let room = ends.into_iter().total() + self.gaps(a);
                a.least = a.least.min(room.max(a.edges));
            }
        }
        all.sort_by_key(|a| (shares(self, a), if shares(self, a) { 0 } else { a.span }));
        let mut from = 0;
        while from < all.len() {
            let first = all[from];
            let flexes = shares(self, &first);
            let same = |a: &&Asks| flexes || a.span == first.span;
            let to = from + all[from..].iter().take_while(same).count();
            self.hold_some(&all[from..to], flexes);
            from = to;
        }
        for (most, base) in self.most.iter_mut().zip(&self.base) {
            if *most == OPEN {
                *most = *base;
            }
        }
    }

    fn hold_some(&mut self, all: &[Asks], flexes: bool) {
        let count = self.low.len();
        let steps: [Step; 3] = [
            (|l| !matches!(l, Low::Said(_)), |a| a.least),
            (|l| matches!(l, Low::Min | Low::Max), |a| a.low),
            (|l| matches!(l, Low::Max), |a| a.high),
        ];
        let mut planned = alloc::vec![0; count];
        let mut given = alloc::vec![0; count];
        for (which, wants) in steps {
            planned.fill(0);
            for a in all {
                let over = a.from..a.from + a.span;
                let of: Vec<usize> = over
                    .clone()
                    .filter(|&t| which(self.low[t]) && (!flexes || self.is_share(t)))
                    .collect();
                let has = over.map(|t| self.base[t]).total() + self.gaps(a);
                let extra = wants(a) - has;
                if of.is_empty() || extra <= 0 {
                    continue;
                }
                of.iter().for_each(|&t| given[t] = 0);
                let sum: f32 = of.iter().map(|&t| self.share(t)).sum();
                if flexes && sum > 0.0 {
                    let mut end = 0.0;
                    for &t in &of {
                        let from = round(end);
                        end += extra as f32 * self.share(t) / sum;
                        given[t] = round(end) - from;
                    }
                } else {
                    // Up to the most each may be, and then those with no end of their own.
                    let left = evenly(extra, &of, &mut given, |t| match self.most[t] {
                        OPEN => OPEN,
                        most => most - self.base[t],
                    });
                    if left > 0 {
                        let grows = |t: &usize| !matches!(self.high[*t], High::Said(_));
                        let open: Vec<usize> = of.iter().copied().filter(grows).collect();
                        let open = if open.is_empty() { &of } else { &open };
                        evenly(left, open, &mut given, |_| OPEN);
                    }
                }
                of.iter()
                    .for_each(|&t| planned[t] = planned[t].max(given[t]));
            }
            for (t, more) in planned.iter().enumerate() {
                self.base[t] += more;
                self.most[t] = self.most[t].max(self.base[t]);
            }
        }
        if flexes {
            return;
        }
        // Then the most they may be, by the same rule.
        let mut fresh = alloc::vec![false; count];
        for (by_most, wants) in [(false, (|a| a.low) as fn(&Asks) -> i32), (true, |a| a.high)] {
            planned.fill(-1);
            for a in all {
                let over = a.from..a.from + a.span;
                let takes = |t: &usize| match self.high[*t] {
                    High::Min => !by_most,
                    High::Max(_) => true,
                    _ => false,
                };
                let of: Vec<usize> = over.clone().filter(takes).collect();
                if of.is_empty() {
                    continue;
                }
                of.iter().for_each(|&t| given[t] = 0);
                let own = |t: usize| match self.most[t] {
                    OPEN => self.base[t],
                    most => most,
                };
                let extra = wants(a) - over.map(own).total() - self.gaps(a);
                if extra > 0 {
                    let end = |t: usize| match self.high[t] {
                        High::Max(end) if end != OPEN => (end - own(t)).max(0),
                        _ => OPEN,
                    };
                    let grows = |t: &usize| self.most[*t] == OPEN || fresh[*t];
                    let open: Vec<usize> = of.iter().copied().filter(grows).collect();
                    evenly(
                        extra,
                        if open.is_empty() { &of } else { &open },
                        &mut given,
                        end,
                    );
                }
                of.iter()
                    .for_each(|&t| planned[t] = planned[t].max(given[t]));
            }
            for (t, more) in planned.iter().enumerate().filter(|p| *p.1 >= 0) {
                fresh[t] = !by_most && self.most[t] == OPEN;
                self.most[t] = match self.most[t] {
                    OPEN => self.base[t],
                    most => most,
                } + more;
            }
        }
    }

    /// How large one share of `room` is over some tracks, when none of them may be less
    /// than it is.
    fn one_share(&self, over: core::ops::Range<usize>, room: i32) -> f32 {
        let mut held: Vec<bool> = over.clone().map(|t| !self.is_share(t)).collect();
        loop {
            let kept = over.clone().zip(&held).filter(|(_, held)| **held);
            let left = room - kept.map(|(t, _)| self.base[t]).total();
            let open = over.clone().zip(&held).filter(|(_, held)| !**held);
            let sum: f32 = open.map(|(t, _)| self.share(t)).sum();
            let each = left.max(0) as f32 / sum.max(1.0);
            let mut changed = false;
            for (t, held) in over.clone().zip(&mut held) {
                if !*held && self.base[t] as f32 > each * self.share(t) {
                    (*held, changed) = (true, true);
                }
            }
            if !changed {
                return each;
            }
        }
    }

    /// Each that shares as large as its shares come to. They end where all of them
    /// together would, so that no part of a pixel is lost on the way.
    fn give_shares(&self, each: f32) -> Vec<i32> {
        let mut end = 0.0;
        let own = (0..self.base.len()).map(|t| {
            if !self.is_share(t) || self.share(t) * each < self.base[t] as f32 {
                return self.base[t];
            }
            let from = round(end);
            end += each * self.share(t);
            round(end) - from
        });
        own.collect()
    }

    /// The sizes in a room, which is shared out when it is known. When it is not, they are
    /// as large as they would like to be, but together no less than `least`.
    fn end(
        mut self,
        all: &[Asks],
        room: Option<i32>,
        (least, most): (i32, i32),
        gaps: i32,
        fills: bool,
    ) -> Vec<i32> {
        let count = self.base.len();
        let every: Vec<usize> = (0..count).collect();
        match room {
            Some(room) => {
                let left = room - gaps - self.base.iter().copied().total();
                let mut given = alloc::vec![0; count];
                evenly(left, &every, &mut given, |t| self.most[t] - self.base[t]);
                self.base.iter_mut().zip(given).for_each(|(b, v)| *b += v);
            }
            None => self.base.clone_from(&self.most),
        }
        if every.iter().any(|&t| self.is_share(t)) {
            let each = match room {
                Some(room) => self.one_share(0..count, room - gaps),
                None => {
                    let own = every.iter().filter(|&&t| self.is_share(t));
                    let own = own.map(|&t| self.base[t] as f32 / self.share(t).max(1.0));
                    let in_them = all
                        .iter()
                        .filter(|a| (a.from..a.from + a.span).any(|t| self.is_share(t)));
                    let in_them = in_them
                        .map(|a| self.one_share(a.from..a.from + a.span, a.high - self.gaps(a)));
                    own.chain(in_them).fold(0.0, f32::max)
                }
            };
            let mut out = self.give_shares(each);
            let came = out.iter().copied().total() + gaps;
            if room.is_none() && (came < least || came > most) {
                let to = came.min(most).max(least);
                out = self.give_shares(self.one_share(0..count, to - gaps));
            }
            self.base = out;
        }
        let left = room.unwrap_or(least) - gaps - self.base.iter().copied().total();
        if fills && left > 0 {
            let open: Vec<usize> = (0..count).filter(|&t| self.auto[t]).collect();
            evenly(left, &open, &mut self.base, |_| OPEN);
        }
        self.base
    }
}

/// A thing as wide as its cell: its rows, how far in that begins and how wide it is, and
/// the tracks it shares.
type Laid<'b> = (Cell<'b>, (usize, usize), i32, i32, Given);

struct Placed<'b> {
    b: &'b Bx,
    column: (usize, usize),
    row: (usize, usize),
}

/// Gives each its place: first those that ask for one, then the rest where there is room.
/// `columns` and `rows` are how many the page has said there are, and then how many there
/// came to be.
fn places<'b>(
    look: &Look,
    members: &[&'b Bx],
    columns: &mut usize,
    rows: &mut usize,
) -> Vec<Placed<'b>> {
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
    // They are laid along one way, in as many as there are across it, and go on down the
    // other. Which way that is, is all that differs.
    let turned = look.by_column;
    let mut wanted = Vec::with_capacity(members.len());
    let mut count = if turned { *rows } else { *columns }.min(MOST);
    for &b in members {
        let column = asked(
            &b.look.column,
            *columns,
            if turned { MOST_DOWN } else { MOST },
            area(false),
        );
        let row = asked(
            &b.look.row,
            *rows,
            if turned { MOST } else { MOST_DOWN },
            area(true),
        );
        let (along, down) = if turned { (row, column) } else { (column, row) };
        count = count.max(along.0.unwrap_or(0) + along.1).min(MOST);
        wanted.push((b, along, down));
    }
    let count = count.max(1);
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let free = |taken: &[Vec<bool>], c: usize, r: usize, w: usize, h: usize| {
        c + w <= count && (r..(r + h).min(taken.len())).all(|r| !taken[r][c..c + w].contains(&true))
    };
    let mut out: Vec<Option<Placed<'b>>> = Vec::new();
    out.resize_with(wanted.len(), || None);
    let mut put = |taken: &mut Vec<Vec<bool>>, n: usize, c: usize, r: usize, w: usize, h: usize| {
        let (h, w) = (h.min(MOST_OVER), w.min(count - c.min(count - 1)));
        let c = c.min(count - 1);
        while taken.len() < r + h {
            taken.push(alloc::vec![false; count]);
        }
        for row in &mut taken[r..r + h] {
            row[c..c + w].fill(true);
        }
        let (along, down) = ((c, w), (r, h));
        out[n] = Some(Placed {
            b: wanted[n].0,
            column: if turned { down } else { along },
            row: if turned { along } else { down },
        });
    };
    for (n, (_, along, down)) in wanted.iter().enumerate() {
        if let (Some(c), Some(r)) = (along.0, down.0) {
            put(&mut taken, n, c, r, along.1, down.1);
        }
    }
    // Then those that are held to a line.
    for (n, (_, along, down)) in wanted.iter().enumerate() {
        if let (None, Some(r)) = (along.0, down.0) {
            let (w, h) = (along.1.min(count), down.1.min(MOST_OVER));
            let c = (0..count).find(|&c| free(&taken, c, r, w, h)).unwrap_or(0);
            put(&mut taken, n, c, r, w, h);
        }
    }
    let (mut at_c, mut at_r) = (0, 0);
    // The first row with room in it, and how long there is still time to look for it.
    let (mut open, mut time) = (0, 3_000_000usize);
    for (n, (_, along, down)) in wanted.iter().enumerate() {
        if down.0.is_some() {
            continue;
        }
        let (w, h) = (along.1.min(count), down.1.min(MOST_OVER));
        if look.dense && time > 0 {
            while taken.get(open).is_some_and(|row| !row.contains(&false)) {
                open += 1;
            }
            (at_c, at_r) = (0, open);
        }
        // Below all that is taken there is always room.
        if let Some(c) = along.0 {
            let c = c.min(count - 1);
            let w = w.min(count - c);
            let mut r = if c < at_c { at_r + 1 } else { at_r };
            while !free(&taken, c, r, w, h) {
                time = time.saturating_sub(w + h);
                r += 1;
            }
            put(&mut taken, n, c, r, w, h);
            (at_c, at_r) = (c, r);
        } else {
            while !free(&taken, at_c, at_r, w, h) {
                time = time.saturating_sub(w + h);
                at_c += 1;
                if at_c + w > count {
                    (at_c, at_r) = (0, at_r + 1);
                }
            }
            put(&mut taken, n, at_c, at_r, w, h);
        }
    }
    let down = taken.len();
    if turned {
        (*columns, *rows) = ((*columns).max(down), count);
    } else {
        (*columns, *rows) = (count, (*rows).max(down));
    }
    out.into_iter().flatten().collect()
}

/// The tracks the page has said the size of, and which of them are to go when nothing is
/// put in them. One that takes them from the grid around it has as many as it covers there.
fn said(
    tracks: &[Track],
    given: Option<usize>,
    room: Option<i32>,
    gap: i32,
) -> (Vec<Track>, Vec<bool>) {
    match given {
        Some(count) => (alloc::vec![Track::Auto; count], alloc::vec![false; count]),
        None if tracks == [Track::Around] => (Vec::new(), Vec::new()),
        None => written_out(tracks, room, gap),
    }
}

/// Whether a thing in a grid takes its columns, or its rows, from that.
fn takes(b: &Bx, down: bool) -> bool {
    matches!(b.look.display, Display::Grid | Display::InlineGrid)
        && *(if down { &b.look.rows } else { &b.look.columns }) == [Track::Around]
}

/// The tracks a grid has got from the one around it.
#[derive(Debug, Default, Clone)]
pub struct Given {
    columns: Option<Vec<i32>>,
    /// How many rows, and how high each is once that is known.
    rows: Option<(usize, Option<Vec<i32>>)>,
    /// The room between the columns and the rows there, for one that says nothing of its own.
    gap: (i32, i32),
}

/// What one whose own gap is `own` has less of a track, before and after it, when those
/// around it are `gap` from each other: half of the difference is taken of each.
fn halves(own: i32, gap: i32) -> (i32, i32) {
    let more = own - gap;
    (more / 2, more - more / 2)
}

/// The parts of the tracks around that a grid inside them has within its edges, when the
/// room between its own is `own` and between theirs `gap`.
fn within(sizes: &[i32], gap: i32, own: i32, (near, far): (i32, i32)) -> Vec<i32> {
    let last = sizes.len().saturating_sub(1);
    let half = halves(own, gap);
    let part = |(n, size): (usize, &i32)| {
        let near = if n == 0 { near } else { half.1 };
        let far = if n == last { far } else { half.0 };
        (size - near - far).max(0)
    };
    sizes.iter().enumerate().map(part).collect()
}

/// What `b` asks of the columns `from` and on, or what is in it when it shares them.
fn asks_across(
    flow: &mut Flow,
    b: &Bx,
    (from, span): (usize, usize),
    gap: i32,
    deep: usize,
    out: &mut Vec<Asks>,
) {
    let look = &b.look;
    let margins = look.margin[1].part(0) + look.margin[3].part(0);
    if takes(b, false) && deep < 8 {
        let members: Vec<&Bx> = b.kids.iter().filter(|k| !k.look.is_free()).collect();
        let (mut columns, mut rows) = (span, look.rows.len().max(look.areas.len()));
        let edges = around(look, 0);
        let own_gap = match look.gapped[1] {
            false => gap,
            true => look.gap[1].part(0).max(0),
        };
        let half = halves(own_gap, gap);
        let before = out.len();
        for p in places(look, &members, &mut columns, &mut rows) {
            if p.column.0 >= span {
                continue;
            }
            let own = (p.column.0, p.column.1.min(span - p.column.0));
            let first = out.len();
            asks_across(flow, p.b, (from + own.0, own.1), own_gap, deep + 1, out);
            for a in &mut out[first..] {
                let near = if a.from == from {
                    edges[3] + look.margin[3].part(0)
                } else {
                    half.1
                };
                let far = a.from + a.span == from + span;
                let far = if far {
                    edges[1] + look.margin[1].part(0)
                } else {
                    half.0
                };
                let more = near + far;
                (a.least, a.low, a.high) = (a.least + more, a.low + more, a.high + more);
            }
        }
        if out.len() > before {
            return;
        }
    }
    let wants = flow.wants(b);
    let (low, high) = (wants.0 + margins, wants.1 + margins);
    let round = around(look, 0);
    let round = round[1] + round[3];
    // A field the page gave no size has its own, but may be less where it can be rolled.
    let auto = look.width.is_auto() || (b.natural && look.scrolls != [false; 2]);
    let by_content = auto && look.least[0].is_auto();
    // What cuts its content, or says that it may, can be as narrow as it is told.
    let least = match auto {
        true if look.cut || !look.least[0].is_auto() => {
            let edges = round;
            let said = look.least[0].part(0);
            let said = if look.border_box {
                said.max(edges)
            } else {
                said + edges
            };
            (said + margins).min(low)
        }
        _ => low,
    };
    out.push(Asks {
        from,
        span,
        least,
        low,
        high,
        edges: round + margins,
        by_content,
    });
}

/// How narrow a grid can be and how wide it would like to be, without its edges.
#[inline(never)]
pub fn wants(flow: &mut Flow, b: &Bx) -> (i32, i32) {
    let look = &b.look;
    let members: Vec<&Bx> = b.kids.iter().filter(|k| !k.look.is_free()).collect();
    let gap = look.gap[1].part(0).max(0);
    let (mut columns, _) = said(&look.columns, None, None, gap);
    let named = look.areas.iter().map(Vec::len).max().unwrap_or(0);
    let mut count = columns.len().max(named);
    let mut rows = said(&look.rows, None, None, 0)
        .0
        .len()
        .max(look.areas.len());
    let placed = places(look, &members, &mut count, &mut rows);
    columns.resize(count, look.auto_columns.clone());
    let gaps = times(gap, count as i32 - 1).max(0);
    let mut asks = Vec::with_capacity(placed.len());
    for p in &placed {
        asks_across(flow, p.b, p.column, gap, 0, &mut asks);
    }
    // When it is to be as narrow as it can, so is all that is in it.
    let mut narrow: Vec<Asks> = asks.clone();
    for a in &mut narrow {
        a.high = a.low;
    }
    let mut least = Sizes::new(&columns, None, gap);
    least.hold(&mut narrow);
    let least = least.base.iter().copied().total() + gaps;
    let mut most = Sizes::new(&columns, None, gap);
    most.hold(&mut asks);
    let most = most
        .end(&asks, None, (0, OPEN), gaps, false)
        .into_iter()
        .total()
        + gaps;
    (least, most.max(least))
}

/// Lays out what is in a grid. `h` is how high its inside is when that is known, and
/// `least` and `limit` how high it is at the least and at the most.
#[inline(never)]
pub fn lay<'b>(
    flow: &mut Flow,
    b: &'b Bx,
    w: i32,
    h: Option<i32>,
    (least, limit): (Option<i32>, Option<i32>),
) -> InsideOf<'b> {
    let look = &b.look;
    let given = flow.given.take().unwrap_or_default();
    // What one further out has said of its rows is still to be heard after this one.
    let said_before = core::mem::take(&mut flow.told);
    let (mut members, mut free) = (Vec::new(), Vec::new());
    for kid in &b.kids {
        match kid.look.is_free() {
            true => free.push(kid),
            false => members.push(kid),
        }
    }
    members.sort_by_key(|k| k.look.order);
    let gap = (
        match given.columns {
            Some(_) if !look.gapped[1] => given.gap.0,
            _ => look.gap[1].part(w).max(0),
        },
        match given.rows {
            Some(_) if !look.gapped[0] => given.gap.1,
            _ => look.gap[0].part(h.unwrap_or(0)).max(0),
        },
    );
    let (mut columns, mut goes) = said(
        &look.columns,
        given.columns.as_ref().map(Vec::len),
        Some(w),
        gap.0,
    );
    let named = look.areas.iter().map(Vec::len).max().unwrap_or(0);
    let mut count = columns.len().max(named);
    let (mut rows, mut rows_go) = said(&look.rows, given.rows.as_ref().map(|r| r.0), h, gap.1);
    let mut row_count = rows.len().max(look.areas.len());
    let placed = places(look, &members, &mut count, &mut row_count);
    columns.resize(count, look.auto_columns.clone());
    goes.resize(count, false);
    // Those that were only there to fill the room, and hold nothing.
    let mut held = (alloc::vec![false; count], alloc::vec![false; row_count]);
    for p in &placed {
        held.0[p.column.0..(p.column.0 + p.column.1).min(count)].fill(true);
        held.1[p.row.0..(p.row.0 + p.row.1).min(row_count)].fill(true);
    }
    let drop = |tracks: &mut [Track], goes: &[bool], held: &[bool]| -> Vec<bool> {
        let gone: Vec<bool> = goes
            .iter()
            .zip(held)
            .map(|(goes, held)| *goes && !held)
            .collect();
        for (track, _) in tracks.iter_mut().zip(&gone).filter(|t| *t.1) {
            *track = Track::Size(Len::ZERO);
        }
        gone
    };
    let gone = drop(&mut columns, &goes, &held.0);
    let there = gone.iter().filter(|g| !**g).count();
    let gaps = times(gap.0, there as i32 - 1).max(0);
    let wide = match &given.columns {
        Some(own) => {
            let mut own = own.clone();
            own.resize(count, 0);
            own
        }
        None => {
            let mut sizes = Sizes::new(&columns, Some(w), gap.0);
            let mut asks = Vec::with_capacity(placed.len());
            for p in &placed {
                asks_across(flow, p.b, p.column, gap.0, 0, &mut asks);
            }
            sizes.hold(&mut asks);
            let fills = matches!(look.justify, Align::Stretch | Align::Auto);
            sizes.end(&asks, Some(w), (0, OPEN), gaps, fills)
        }
    };
    let used = wide.iter().copied().total() + gaps;
    let (mut x, between) = spread(look.justify, w - used, there);
    let mut lefts = Vec::with_capacity(count);
    for (own, gone) in wide.iter().zip(&gone) {
        lefts.push(x);
        x = on(x, own + if *gone { 0 } else { gap.0 + between });
    }
    // Every thing as wide as its cell, and then the rows as high as what is in them.
    // One that shares the tracks here is always as large as those it covers.
    let across = |b: &Bx| match b.look.justify_self {
        _ if takes(b, false) => Align::Stretch,
        Align::Auto => look.justify_items,
        own => own,
    };
    let upright = |b: &Bx| match takes(b, true) {
        true => Align::Stretch,
        false => own_align(b, look.align),
    };
    // What a grid that shares the tracks of this one gets of them.
    let part = |b: &Bx, sizes: &[i32], (from, span): (usize, usize), down: bool| {
        let (gap, n) = if down {
            (gap.1, 0)
        } else {
            (gap.0 + between, 1)
        };
        let own = match b.look.gapped[n] {
            false => gap,
            true => b.look.gap[n].part(w).max(0),
        };
        let edges = around(&b.look, w);
        let margin = |side: usize| b.look.margin[side].part(w);
        let (near, far) = if down { (0, 2) } else { (3, 1) };
        let ends = (edges[near] + margin(near), edges[far] + margin(far));
        let to = (from + span).min(sizes.len());
        within(&sizes[from.min(to)..to], gap, own, ends)
    };
    let mut asks: Vec<Asks> = Vec::with_capacity(placed.len());
    let mut cells: Vec<Laid<'b>> = Vec::with_capacity(placed.len());
    // Each is laid out several times over, so there is an end to how far in they go.
    let may = flow.nested < 10;
    for p in &placed {
        let last = (p.column.0 + p.column.1 - 1).min(count - 1);
        let own = lefts[last] + wide[last] - lefts[p.column.0];
        let shares = Given {
            columns: (may && takes(p.b, false)).then(|| part(p.b, &wide, p.column, false)),
            rows: (may && takes(p.b, true)).then_some((p.row.1, None)),
            gap: (gap.0 + between, gap.1),
        };
        flow.given = (shares.columns.is_some() || shares.rows.is_some()).then(|| shares.clone());
        flow.told.clear();
        flow.nested += 1;
        let cell = flow.in_cell(p.b, across(p.b), own, None, false);
        flow.nested -= 1;
        flow.given = None;
        let (from, span) = p.row;
        let told = core::mem::take(&mut flow.told);
        if shares.rows.is_some() && !told.is_empty() {
            let edges = around(&p.b.look, w);
            let half = match p.b.look.gapped[0] {
                false => (0, 0),
                true => halves(p.b.look.gap[0].part(0).max(0), gap.1),
            };
            for (row, over, high) in told {
                let near = if row == 0 {
                    edges[0] + cell.margin[0]
                } else {
                    half.1
                };
                let far = if row + over >= span {
                    edges[2] + cell.margin[2]
                } else {
                    half.0
                };
                let high = high + near + far;
                asks.push(Asks {
                    from: from + row.min(span - 1),
                    span: over.min(span - row.min(span - 1)),
                    least: high,
                    low: high,
                    high,
                    edges: 0,
                    by_content: true,
                });
            }
        } else {
            let k = &p.b.look;
            let high = cell.high();
            let round = around(k, own);
            let round = round[0] + round[2] + cell.margin[0] + cell.margin[2];
            // One that cuts its content may be as low as it is told.
            let auto = k.height.is_auto() && k.ratio.is_none() && !p.b.replaced;
            let least = match auto && (k.cut || !k.least[1].is_auto()) {
                true => (k.least[1].part(0) + round).min(high),
                false => high,
            };
            asks.push(Asks {
                from,
                span,
                least,
                low: high,
                high,
                edges: round,
                by_content: k.height.is_auto(),
            });
        }
        cells.push((cell, p.row, lefts[p.column.0], own, shares));
    }
    // Those that begin on the same row and stand on one line push each other down.
    let mut lines: Vec<(usize, i32)> = Vec::new();
    let stands = |b: &Bx| upright(b) == Align::Baseline;
    let line_of = |cell: &Cell<'_>| cell.margin[0] + cell.frag.base.unwrap_or(cell.frag.h);
    for (cell, row, ..) in cells.iter().filter(|c| stands(c.0.b)) {
        match lines.iter_mut().find(|l| l.0 == row.0) {
            Some(line) => line.1 = line.1.max(line_of(cell)),
            None => lines.push((row.0, line_of(cell))),
        }
    }
    let lower = |cell: &Cell<'_>, row: usize| {
        let line = lines.iter().find(|l| l.0 == row).filter(|_| stands(cell.b));
        line.map_or(0, |l| l.1 - line_of(cell))
    };
    if !lines.is_empty() && asks.len() == cells.len() {
        for (a, (cell, row, ..)) in asks.iter_mut().zip(&cells) {
            let more = lower(cell, row.0);
            (a.least, a.low, a.high) = (a.least + more, a.low + more, a.high + more);
        }
    }
    // The one around asks for this instead, when it is that whose rows these are.
    let told = match given.rows {
        Some((_, None)) => asks.iter().map(|a| (a.from, a.span, a.high)).collect(),
        _ => said_before,
    };
    rows.resize(row_count, look.auto_rows.clone());
    rows_go.resize(row_count, false);
    let rows_gone = drop(&mut rows, &rows_go, &held.1);
    let rows_there = rows_gone.iter().filter(|g| !**g).count();
    let gaps = times(gap.1, rows_there as i32 - 1).max(0);
    let fills = matches!(look.align_all, Align::Stretch | Align::Auto);
    let sized = |room: Option<i32>, asks: &[Asks]| {
        let mut asks = asks.to_vec();
        let mut sizes = Sizes::new(&rows, room, gap.1);
        sizes.hold(&mut asks);
        sizes.end(
            &asks,
            room,
            (least.unwrap_or(0), limit.unwrap_or(OPEN)),
            gaps,
            fills,
        )
    };
    let whole_of = |high: &[i32]| {
        let used = high.iter().copied().total() + gaps;
        h.unwrap_or(used.max(least.unwrap_or(0)))
    };
    let had_rows = given.rows.is_some();
    let (high, whole) = match given.rows {
        Some((_, Some(mut own))) => {
            own.resize(row_count, 0);
            let whole = whole_of(&own);
            (own, whole)
        }
        _ => {
            let high = sized(h, &asks);
            let whole = whole_of(&high);
            // Rows that are a part of a height that was not known are so of what it came to.
            let is_part = |t: &Track| match t {
                Track::Size(len) | Track::Fit(len) => len.is_share(),
                _ => false,
            };
            let parts = |t: &Track| match t {
                Track::Between(a, b) => is_part(a) || is_part(b),
                t => is_part(t),
            };
            match h.is_none() && rows.iter().any(parts) {
                true => (sized(Some(whole), &asks), whole),
                false => (high, whole),
            }
        }
    };
    let used = high.iter().copied().total() + gaps;
    let (mut y, between) = spread(look.align_all, whole - used, rows_there);
    let mut tops = Vec::with_capacity(rows.len());
    for (own, gone) in high.iter().zip(&rows_gone) {
        tops.push(y);
        y = on(y, own + if *gone { 0 } else { gap.1 + between });
    }
    let mut kids: Vec<Frag<'b>> = Vec::with_capacity(cells.len());
    for (cell, row, x, own, mut shares) in cells {
        let last = (row.0 + row.1 - 1).min(row_count - 1);
        let tall = tops[last] + high[last] - tops[row.0];
        let how = (across(cell.b), upright(cell.b));
        let down = lower(&cell, row.0);
        if let Some(rows) = &mut shares.rows {
            rows.1 = Some(part(cell.b, &high, row, true));
        }
        flow.given = (shares.columns.is_some() || shares.rows.is_some()).then_some(shares);
        flow.in_grid = true;
        flow.nested += 1;
        flow.settle(cell, how, (x, tops[row.0] + down, own, tall), &mut kids);
        flow.in_grid = false;
        flow.nested -= 1;
        flow.given = None;
    }
    flow.told = told;
    // One that would share the tracks around it, where there are none, tells of none.
    if let Some(at) = b.at {
        let across = given.columns.is_some() || look.columns != [Track::Around];
        let down = had_rows || look.rows != [Track::Around];
        let own = [(across, wide), (down, high)];
        let own = own.map(|(has, own)| if has { own } else { Vec::new() });
        flow.tracks.insert(at, Rc::new(own));
    }
    let how = |k: &Bx| (across(k), own_align(k, look.align));
    // Where the grid is what they are placed by they have the room of its edges too.
    match look.position {
        super::look::Position::Normal => InsideOf::new(kids, whole, &free).free_in((w, whole), how),
        _ => {
            let pad = [0, 1, 2, 3].map(|n| look.padding[n].part(w).max(0));
            let room = (w + pad[1] + pad[3], whole + pad[0] + pad[2]);
            InsideOf::new(kids, whole, &free).free_from((-pad[3], -pad[0]), room, how)
        }
    }
}
