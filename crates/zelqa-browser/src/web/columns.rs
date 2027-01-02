// SPDX-License-Identifier: Apache-2.0
//! Text in columns: what is in a box is laid out as in one narrow column, and then cut
//! into pieces that stand beside each other, about as high as each other.

use alloc::rc::Rc;
use alloc::vec::Vec;

use super::boxes::Bx;
use super::flow::{Flow, Frag, Free, Inside, Mark, on, side, times};
use super::look::{Display, Look};
use super::value::{Len, PARTS};

/// The most columns there are beside each other.
const MOST: i32 = 1000;

/// What a page says of the columns in a box.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Said {
    pub count: Option<u16>,
    /// The first are filled before the next, when the box has a height.
    pub filled: bool,
    /// The least one of them is wide, in pixels.
    pub wide: Option<f32>,
    /// The line between them, when it is seen: how wide, its colour and how it is drawn.
    pub rule: (
        i32,
        Option<super::value::Ink>,
        Option<crate::layout::Stroke>,
    ),
}

impl Said {
    pub fn any(&self) -> bool {
        self.count.is_some() || self.wide.is_some()
    }
}

/// The room between two columns: about as wide as a letter when nothing is said.
fn gap(look: &Look, w: i32) -> i32 {
    match look.gapped[1] {
        true => look.gap[1].part(w).max(0),
        false => (look.px * PARTS as f32) as i32,
    }
}

/// How many columns there are in a room `w` wide, and how wide each is.
fn shape(look: &Look, w: i32) -> (i32, i32, i32) {
    let gap = gap(look, w);
    let own = look
        .columned
        .wide
        .map(|v| ((v * PARTS as f32) as i32).max(1));
    let fits = own.map(|v| ((w + gap) / v.saturating_add(gap)).max(1));
    let count = match (look.columned.count, fits) {
        (Some(count), Some(fits)) => i32::from(count).min(fits),
        (Some(count), None) => i32::from(count),
        (None, fits) => fits.unwrap_or(1),
    };
    let count = count.clamp(1, MOST);
    (count, ((w + gap) / count - gap).max(0), gap)
}

/// How narrow and how wide a box with columns wants to be, when each of them wants this.
pub fn wants(look: &Look, (least, most): (i32, i32)) -> (i32, i32) {
    let count = look.columned.count.map_or(1, i32::from).clamp(1, MOST);
    let gaps = times(gap(look, 0), count - 1);
    let own = look.columned.wide.map_or(0, |v| (v * PARTS as f32) as i32);
    let all = |one: i32| on(times(one.max(own), count), gaps);
    let least = if own > 0 { least.min(own) } else { all(least) };
    (least, all(most).max(least))
}

/// Lays out what is in a box with columns.
#[inline(never)]
pub fn lay<'b>(
    flow: &mut Flow,
    b: &'b Bx,
    w: i32,
    h: Option<i32>,
    most: Option<i32>,
) -> Inside<'b> {
    let mut out = Inside::default();
    let (count, wide, gap) = shape(&b.look, w);
    let (mut from, mut under) = (0, 0);
    while from < b.kids.len() {
        if b.kids[from].look.spans_all && !b.kids[from].look.is_free() {
            // One across them all stands between what is before it and what comes after.
            let kid = &b.kids[from];
            let mut frag = flow.across_all(kid, w, h);
            let over = side(&kid.look.margin, 0, w);
            frag.x = side(&kid.look.margin, 3, w);
            frag.y = out.h + over.max(under);
            under = side(&kid.look.margin, 2, w);
            out.h = on(frag.y, frag.h);
            out.take(frag);
            from += 1;
            continue;
        }
        let some = &b.kids[from..];
        let to = some
            .iter()
            .position(|k| k.look.spans_all && !k.look.is_free());
        let to = from + to.unwrap_or(some.len());
        let around = core::mem::replace(&mut flow.in_columns, true);
        let inside = flow.some_of(b, &b.kids[from..to], wide, None);
        flow.in_columns = around;
        from = to;
        if inside.kids.is_empty() && inside.marks.is_empty() && inside.free.is_empty() {
            continue;
        }
        let top = out.h + core::mem::take(&mut under);
        let limit = h.or(most).map(|h| (h - top).max(PARTS));
        let high = beside(inside, (count, wide, gap), limit, (&b.look, top), &mut out);
        out.h = on(top, high);
    }
    out.h += under;
    out
}

/// Cuts what stands in one column into several beside each other, and gives how high the
/// highest of them is.
fn beside<'b>(
    inside: Inside<'b>,
    (count, wide, gap): (i32, i32, i32),
    limit: Option<i32>,
    (look, top): (&Look, i32),
    out: &mut Inside<'b>,
) -> i32 {
    let whole = inside.h;
    let mut rest = Frag {
        w: wide,
        h: whole,
        kids: inside.kids,
        marks: inside.marks,
        ..Frag::default()
    };
    let mut free = inside.free;
    let mut solid = Vec::new();
    let mut parted = Vec::new();
    solids(&rest, 0, 0, &mut solid, &mut parted);
    parted.sort_unstable();
    solid.sort_unstable();
    let least = (whole + count - 1) / count;
    let high = match limit {
        Some(limit)
            if look.columned.filled || ends(&solid, &parted, limit).0.len() as i32 >= count =>
        {
            limit
        }
        limit => {
            // The lowest that has room for all of it.
            let (mut low, mut high) = (least, whole.max(least));
            let fits = |high: i32| {
                let (ends, tall) = ends(&solid, &parted, high);
                ends.len() < count as usize && tall <= high
            };
            if fits(low) {
                high = low;
            }
            while high - low > PARTS / 4 {
                let half = low + (high - low) / 2;
                match fits(half) {
                    true => high = half,
                    false => low = half,
                }
            }
            limit.map_or(high, |l| high.min(l))
        }
    };
    let ends = ends(&solid, &parted, high).0;
    let (mut from, mut used) = (0, 0);
    let mut n = 0;
    for end in ends.iter().map(|e| Some(*e)).chain([None]) {
        let (piece, next) = match end {
            Some((end, next)) => {
                let lower = cut(&mut rest, (end - from, high), next - end);
                (core::mem::replace(&mut rest, lower), next)
            }
            None => (core::mem::take(&mut rest), i32::MAX),
        };
        let x = times(wide + gap, n);
        used = used.max(match end {
            Some((end, _)) => end - from,
            None => whole - from,
        });
        let (mine, later): (Vec<Free<'b>>, Vec<Free<'b>>) =
            free.into_iter().partition(|f| f.at().1 < next);
        free = later;
        for one in mine {
            out.free.push(one.moved(x, top - from));
        }
        out.take(Frag {
            x,
            y: top,
            w: wide,
            h: high,
            kids: piece.kids,
            marks: piece.marks,
            ..Frag::default()
        });
        from = next;
        n += 1;
    }
    let used = used.min(high).max(least.min(high));
    if look.columned.rule.0 > 0 {
        for n in 1..n.min(count) {
            out.kids
                .push(rule(look, (wide + gap) * n - gap / 2, top, used));
        }
    }
    used
}

/// The line between two columns, at `x`.
fn rule<'b>(look: &Look, x: i32, y: i32, h: i32) -> Frag<'b> {
    let mut own = Look::first();
    let (wide, ink, stroke) = &look.columned.rule;
    let stroke = stroke.map(super::joined::shared);
    own.border[3] = *wide;
    own.border_ink = [ink.unwrap_or(look.ink); 4];
    own.strokes = [stroke.unwrap_or_default(); 4];
    let w = wide * PARTS;
    Frag {
        x: x - w / 2,
        y,
        w,
        h,
        look: Some(Rc::new(own)),
        ..Frag::default()
    }
}

/// What may not be cut: from where to where down it goes. A column ends at each of the
/// places in `parted`, whatever room is left in it.
fn solids(frag: &Frag<'_>, y: i32, deep: usize, out: &mut Vec<(i32, i32)>, parted: &mut Vec<i32>) {
    let mut lines: Vec<(i32, i32)> = Vec::new();
    for mark in &frag.marks {
        match mark {
            Mark::Line(top, foot) => lines.push((y + top, y + foot)),
            Mark::Place { y: at, h, .. } | Mark::Back { y: at, h, .. } => {
                out.push((y + at, y + at + h));
            }
            Mark::Words { .. } | Mark::Name(..) => {}
        }
    }
    // No line stands alone: neither the first of a paragraph nor its last.
    if let [first, second, ..] = lines[..] {
        out.push((first.0, second.1));
    }
    if let [_, .., second, last] = lines[..]
        && lines.len() > 3
    {
        out.push((second.0, last.1));
    }
    out.append(&mut lines);
    for kid in &frag.kids {
        let top = y + kid.y;
        let said = kid.look.as_ref().map_or([false; 2], |l| l.parted);
        parted.extend(said[0].then_some(top));
        parted.extend(said[1].then_some(top + kid.h));
        if !may_cut(kid) || deep >= 60 {
            out.push((top, top + kid.h));
            continue;
        }
        if kid.kids.is_empty() && kid.marks.is_empty() {
            // Nothing is in it, so it may be cut anywhere.
            let slice = PARTS.max(kid.h / 200);
            let all = (0..kid.h).step_by(slice as usize);
            out.extend(all.map(|at| (top + at, top + (at + slice).min(kid.h))));
            continue;
        }
        let from = out.len();
        solids(kid, top, deep + 1, out, parted);
        // Its edges go with what is first and last in it.
        let edges = kid.look.as_ref().map_or([0; 4], |l| edges(l, kid.w));
        let inner = &mut out[from..];
        let first = inner.iter().map(|s| s.0).min().unwrap_or(0);
        let last = inner.iter().map(|s| s.1).max().unwrap_or(0);
        for one in inner {
            if one.0 == first && edges[0] > 0 {
                one.0 = one.0.min(top);
            }
            if one.1 == last && edges[2] > 0 {
                one.1 += edges[2];
            }
        }
    }
}

/// Takes away the line at `side`, over or under, and the round corners there.
fn open(look: &mut Rc<Look>, side: usize) {
    let own = Rc::make_mut(look);
    own.border[side] = 0;
    for corner in [side, side + 1] {
        own.radius[corner] = Len::ZERO;
        if let Some(down) = &mut own.radius_down {
            down[corner] = Len::ZERO;
        }
    }
}

/// The line and the room at each side of a box, inside it.
fn edges(look: &Look, wide: i32) -> [i32; 4] {
    [0, 1, 2, 3].map(|n| look.border[n] * PARTS + look.padding[n].part(wide).max(0))
}

/// Whether a box may go on in the next column.
fn may_cut(frag: &Frag<'_>) -> bool {
    let Some(look) = &frag.look else {
        return true;
    };
    look.display == Display::Block
        && !look.stays
        && !look.cut
        && !look.closed
        && look.float.is_none()
        && !frag.solid
}

/// Where each column but the last ends, and where the next begins, when none is higher
/// than `high`, and how high the highest is all the same: what may not be cut goes over.
/// `solid` is in order.
fn ends(solid: &[(i32, i32)], parted: &[i32], high: i32) -> (Vec<(i32, i32)>, i32) {
    let mut out: Vec<(i32, i32)> = Vec::new();
    let (mut from, mut end, mut tall) = (0, 0, 0);
    // Where the first in this column begins.
    let mut begun = None;
    let mut parted = parted.iter().copied().peekable();
    for (n, &(top, foot)) in solid.iter().enumerate() {
        let first = *begun.get_or_insert(top);
        let mut part = None;
        while let Some(at) = parted.next_if(|&at| at <= top) {
            part = Some(at).filter(|&at| at > first);
        }
        if let Some(next) = part {
            out.push((end.min(next), next));
            (from, end, begun) = (next, foot, Some(next));
            tall = tall.max(foot - from);
            continue;
        }
        if foot - from <= high || top <= first {
            end = end.max(foot);
            tall = tall.max(foot - from);
            continue;
        }
        // What is beside this and begins before it goes along.
        let first = solid[..n].iter().rev();
        let first = first.take_while(|s| s.1 > top).map(|s| s.0).min();
        let next = first.filter(|&f| f > from).map_or(top, |f| f.min(top));
        out.push((end.min(next), next));
        (from, end, begun) = (next, foot, Some(next));
        tall = tall.max(foot - from);
        if out.len() >= MOST as usize {
            break;
        }
    }
    (out, tall)
}

/// Takes from `frag` all that is below `at`, less the `skipped` room there. What goes on
/// in the next column fills this one, down to `full`.
fn cut<'b>(frag: &mut Frag<'b>, (at, full): (i32, i32), skipped: i32) -> Frag<'b> {
    let below = at + skipped;
    let mut lower = Frag {
        x: frag.x,
        w: frag.w,
        h: (frag.h - below).max(0),
        at: frag.at,
        order: frag.order,
        link: frag.link,
        moved: frag.moved,
        look: frag.look.clone(),
        ..Frag::default()
    };
    // It has no line where it is cut.
    if let Some(look) = &mut frag.look {
        if look.border != [0; 4] || look.radius != [const { Len::ZERO }; 4] {
            open(look, 2);
            lower.look = lower.look.take().map(|mut l| {
                open(&mut l, 0);
                l
            });
        }
        frag.h = at.max(full);
    }
    for mut mark in core::mem::take(&mut frag.marks) {
        let (y, on) = match &mut mark {
            Mark::Words { base, look, .. } => {
                let up = super::lines::halves(look).0;
                (*base - up, base)
            }
            Mark::Place { y, .. } | Mark::Back { y, .. } | Mark::Name(_, y) => (*y, y),
            Mark::Line(y, _) => (*y, y),
        };
        if y < below {
            frag.marks.push(mark);
        } else {
            *on -= below;
            lower.marks.push(mark);
        }
    }
    for mut kid in core::mem::take(&mut frag.kids) {
        if kid.y >= below {
            kid.y -= below;
            lower.kids.push(kid);
        } else if kid.y + kid.h > below && may_cut(&kid) {
            let within = (at - kid.y, full - kid.y);
            lower.kids.push(cut(&mut kid, within, skipped));
            frag.kids.push(kid);
        } else {
            frag.kids.push(kid);
        }
    }
    lower
}

/// What a page has said of one of these, or nothing when it is not understood.
pub fn count(word: &str) -> Option<u16> {
    word.parse::<u16>().ok().filter(|n| *n > 0)
}

pub fn width(len: Option<Len>) -> Option<f32> {
    match len {
        Some(Len::Sum(v, share)) if share == 0.0 && v >= 0.0 => Some(v),
        _ => None,
    }
}
