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
    match look.gapped {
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
        let inside = flow.some_of(b, &b.kids[from..to], wide, None);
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
    solids(&rest, 0, 0, &mut solid);
    solid.sort_unstable();
    let least = (whole + count - 1) / count;
    let high = match limit {
        Some(limit) if ends(&solid, limit).0.len() as i32 >= count => limit,
        limit => {
            // The lowest that has room for all of it.
            let (mut low, mut high) = (least, whole.max(least));
            let fits = |high: i32| {
                let (ends, tall) = ends(&solid, high);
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
    let ends = ends(&solid, high).0;
    let (mut from, mut used) = (0, 0);
    let mut n = 0;
    for end in ends.iter().map(|e| Some(*e)).chain([None]) {
        let (piece, next) = match end {
            Some((end, next)) => {
                let lower = cut(&mut rest, end - from, next - end);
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

/// What may not be cut: from where to where down it goes.
fn solids(frag: &Frag<'_>, y: i32, deep: usize, out: &mut Vec<(i32, i32)>) {
    let mut lines: Vec<(i32, i32)> = Vec::new();
    for mark in &frag.marks {
        match mark {
            Mark::Words { base, look, .. } => {
                let (up, down) = super::lines::halves(look);
                let (top, foot) = (y + base - up, y + base + down);
                match lines.last_mut().filter(|l| l.1 > top) {
                    Some(last) => *last = (last.0.min(top), last.1.max(foot)),
                    None => lines.push((top, foot)),
                }
            }
            Mark::Place { y: at, h, .. } | Mark::Back { y: at, h, .. } => {
                out.push((y + at, y + at + h));
            }
            Mark::Name(..) => {}
        }
    }
    // No line stands alone: neither the first of a paragraph nor its last.
    if let [first, second, ..] = lines[..] {
        out.push((first.0, second.1));
    }
    if let [.., second, last] = lines[..] {
        out.push((second.0, last.1));
    }
    out.append(&mut lines);
    for kid in &frag.kids {
        let top = y + kid.y;
        match may_cut(kid) && deep < 60 {
            true => solids(kid, top, deep + 1, out),
            false => out.push((top, top + kid.h)),
        }
    }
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
        && !(frag.kids.is_empty() && frag.marks.is_empty())
}

/// Where each column but the last ends, and where the next begins, when none is higher
/// than `high`, and how high the highest is all the same: what may not be cut goes over.
/// `solid` is in order.
fn ends(solid: &[(i32, i32)], high: i32) -> (Vec<(i32, i32)>, i32) {
    let mut out: Vec<(i32, i32)> = Vec::new();
    let (mut from, mut end, mut tall) = (0, 0, 0);
    // Where the first in this column begins.
    let mut begun = None;
    for (n, &(top, foot)) in solid.iter().enumerate() {
        let first = *begun.get_or_insert(top);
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

/// Takes from `frag` all that is below `at`, less the `skipped` room there.
fn cut<'b>(frag: &mut Frag<'b>, at: i32, skipped: i32) -> Frag<'b> {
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
        if look.border != [0; 4] {
            Rc::make_mut(look).border[2] = 0;
            lower.look = lower.look.take().map(|mut l| {
                Rc::make_mut(&mut l).border[0] = 0;
                l
            });
        }
        frag.h = at;
    }
    for mut mark in core::mem::take(&mut frag.marks) {
        let (y, on) = match &mut mark {
            Mark::Words { base, look, .. } => {
                let up = super::lines::halves(look).0;
                (*base - up, base)
            }
            Mark::Place { y, .. } | Mark::Back { y, .. } | Mark::Name(_, y) => (*y, y),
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
            let within = at - kid.y;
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
