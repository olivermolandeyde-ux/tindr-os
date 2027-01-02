// SPDX-License-Identifier: Apache-2.0
//! How much closer some letters stand to each other, as `AV` does.

use alloc::vec::Vec;

use crate::{Broken, Data};

#[derive(Debug, Default)]
pub struct Pairs {
    newer: Vec<u8>,
    /// The table that says how much steps change as the font glides.
    glides: Vec<u8>,
    /// Where in it the lists of pairs are, those of each lookup together.
    lists: Vec<Vec<usize>>,
    /// The older table, sorted: both outlines in one number, and the step.
    older: Vec<(u32, i16)>,
}

impl Pairs {
    pub fn read(gpos: Option<&[u8]>, kern: Option<&[u8]>, gdef: Option<&[u8]>) -> Self {
        let mut out = Pairs::default();
        if let Some(gpos) = gpos {
            out.lists = lists(Data(gpos)).unwrap_or_default();
            if !out.lists.is_empty() {
                out.newer = gpos.to_vec();
                out.glides = gdef.and_then(|g| store(Data(g)).ok()).unwrap_or_default();
            }
        }
        if out.lists.is_empty()
            && let Some(kern) = kern
        {
            out.older = older(Data(kern)).unwrap_or_default();
        }
        out
    }

    /// How much closer the two stand, where the font is at `places` on its axes.
    pub fn between(&self, left: u16, right: u16, places: &[f32]) -> f32 {
        if !self.older.is_empty() {
            let key = u32::from(left) << 16 | u32::from(right);
            let at = self.older.binary_search_by_key(&key, |p| p.0);
            return at.map_or(0.0, |at| f32::from(self.older[at].1));
        }
        let mut sum = 0.0;
        for lists in &self.lists {
            // The first list of a lookup that has the pair decides.
            let found = lists
                .iter()
                .find_map(|&at| step(Data(&self.newer).from(at).ok()?, left, right).ok()?);
            let Some(Step { own, change }) = found else {
                continue;
            };
            sum += f32::from(own);
            if let Some((outer, inner)) = change
                && places.iter().any(|p| *p != 0.0)
            {
                sum += more(Data(&self.glides), outer, inner, places).unwrap_or(0.0);
            }
        }
        sum
    }
}

fn older(kern: Data<'_>) -> Result<Vec<(u32, i16)>, Broken> {
    // One table, of pairs across.
    if kern.u16(0)? != 0 || kern.u16(8)? & 0xff01 != 1 {
        return Err(Broken);
    }
    let each = (0..kern.at(10)?).map(|n| {
        let at = 18 + 6 * n;
        Ok::<_, Broken>((kern.u32(at)?, kern.i16(at + 4)?))
    });
    let mut out: Vec<_> = each.collect::<Result<_, _>>()?;
    out.sort_unstable();
    Ok(out)
}

/// The lists of pairs in the lookups that the feature `kern` names.
fn lists(gpos: Data<'_>) -> Result<Vec<Vec<usize>>, Broken> {
    let (features, lookups) = (gpos.at(6)?, gpos.at(8)?);
    let mut named = Vec::new();
    for n in 0..gpos.at(features)? {
        let entry = features + 2 + 6 * n;
        if gpos.part(entry, 4)? != b"kern" {
            continue;
        }
        let feature = features + gpos.at(entry + 4)?;
        for k in 0..gpos.at(feature + 2)? {
            named.push(gpos.at(feature + 4 + 2 * k)?);
        }
    }
    named.sort_unstable();
    named.dedup();
    let mut out = Vec::new();
    for n in named.into_iter().take(64) {
        let lookup = lookups + gpos.at(lookups + 2 + 2 * n)?;
        let kind = gpos.u16(lookup)?;
        let mut own = Vec::new();
        for k in 0..gpos.at(lookup + 4)?.min(512) {
            let mut at = lookup + gpos.at(lookup + 6 + 2 * k)?;
            let mut kind = kind;
            if kind == 9 {
                kind = gpos.u16(at + 2)?;
                at += gpos.far(at + 4)?;
            }
            if kind == 2 {
                own.push(at);
            }
        }
        if !own.is_empty() {
            out.push(own);
        }
    }
    Ok(out)
}

/// The part of `GDEF` that says how much things change as the font glides.
fn store(gdef: Data<'_>) -> Result<Vec<u8>, Broken> {
    if gdef.u32(0)? < 0x1_0003 {
        return Err(Broken);
    }
    Ok(gdef.from(gdef.far(14)?)?.0.to_vec())
}

/// How much the thing by these two numbers changes at `places`.
fn more(store: Data<'_>, outer: usize, inner: usize, places: &[f32]) -> Result<f32, Broken> {
    let regions = store.from(store.far(2)?)?;
    let axes = regions.at(0)?;
    if outer >= store.at(6)? || axes != places.len() {
        return Err(Broken);
    }
    let rows = store.from(store.far(8 + 4 * outer)?)?;
    let (count, wide, each) = (rows.at(0)?, rows.at(2)?, rows.at(4)?);
    let (long, wide) = (wide & 0x8000 != 0, wide & 0x7fff);
    if inner >= count || wide > each {
        return Err(Broken);
    }
    let small = if long { 2 } else { 1 };
    let row = 6 + 2 * each + inner * small * (wide + each);
    let mut sum = 0.0;
    for n in 0..each {
        let at = row + small * (n + n.min(wide));
        let by = match (n < wide, long) {
            (true, true) => rows.u32(at)? as i32 as f32,
            (true, false) | (false, true) => f32::from(rows.i16(at)?),
            (false, false) => f32::from(rows.part(at, 1)?[0] as i8),
        };
        let region = 4 + 6 * axes * rows.at(6 + 2 * n)?;
        let mut much = 1.0;
        for (axis, &place) in places.iter().enumerate() {
            let one = |k: usize| {
                let v = regions.i16(region + 6 * axis + 2 * k)?;
                Ok::<_, Broken>(f32::from(v) / 16384.0)
            };
            much *= share(place, one(0)?, one(1)?, one(2)?);
        }
        sum += by * much;
    }
    Ok(sum)
}

/// How much of a change counts at a place, which is all of it at its peak.
pub fn share(at: f32, low: f32, peak: f32, high: f32) -> f32 {
    if peak == 0.0 || at == peak {
        1.0
    } else if at <= low || at >= high {
        0.0
    } else if at < peak {
        (at - low) / (peak - low)
    } else {
        (high - at) / (high - peak)
    }
}

/// How much closer two letters stand, and by which numbers that changes as the font glides.
struct Step {
    own: i16,
    change: Option<(usize, usize)>,
}

/// The step of a pair in one list, if it has it.
fn step(list: Data<'_>, left: u16, right: u16) -> Result<Option<Step>, Broken> {
    let Some(place) = covered(list.from(list.at(2)?)?, left)? else {
        return Ok(None);
    };
    let (first, second) = (list.u16(4)?, list.u16(6)?);
    let size = |kinds: u16| 2 * kinds.count_ones() as usize;
    let both = size(first) + size(second);
    // The width is after the two places, where those are given.
    let own = |at: usize, parent: usize| {
        let own = match first & 4 {
            0 => 0,
            _ => list.i16(at + size(first & 3))?,
        };
        let change = match first & 0x40 {
            0 => 0,
            _ => list.at(at + size(first & 0x3f))?,
        };
        let table = parent + change;
        let change = match change != 0 && list.u16(table + 4)? == 0x8000 {
            true => Some((list.at(table)?, list.at(table + 2)?)),
            false => None,
        };
        Ok(Step { own, change })
    };
    if list.u16(0)? == 1 {
        let set = list.at(10 + 2 * place)?;
        let (mut low, mut high) = (0, list.at(set)?);
        while low < high {
            let middle = (low + high) / 2;
            let at = set + 2 + middle * (2 + both);
            match list.u16(at)?.cmp(&right) {
                core::cmp::Ordering::Less => low = middle + 1,
                core::cmp::Ordering::Greater => high = middle,
                core::cmp::Ordering::Equal => return own(at + 2, set).map(Some),
            }
        }
        return Ok(None);
    }
    let a = class(list.from(list.at(8)?)?, left)?;
    let b = class(list.from(list.at(10)?)?, right)?;
    let (rows, columns) = (list.at(12)?, list.at(14)?);
    if a >= rows || b >= columns {
        return Ok(None);
    }
    own(16 + (a * columns + b) * both, 0).map(Some)
}

/// Finds the stretch that holds `glyph` in a sorted list of them, six bytes each.
fn stretch(
    table: Data<'_>,
    from: usize,
    count: usize,
    glyph: u16,
) -> Result<Option<usize>, Broken> {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        let at = from + 6 * middle;
        if table.u16(at + 2)? < glyph {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    let at = from + 6 * low;
    Ok((low < count && table.u16(at)? <= glyph).then_some(at))
}

pub fn covered(table: Data<'_>, glyph: u16) -> Result<Option<usize>, Broken> {
    let count = table.at(2)?;
    if table.u16(0)? == 2 {
        let Some(at) = stretch(table, 4, count, glyph)? else {
            return Ok(None);
        };
        return Ok(Some(
            table.at(at + 4)? + usize::from(glyph - table.u16(at)?),
        ));
    }
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        match table.u16(4 + 2 * middle)?.cmp(&glyph) {
            core::cmp::Ordering::Less => low = middle + 1,
            core::cmp::Ordering::Greater => high = middle,
            core::cmp::Ordering::Equal => return Ok(Some(middle)),
        }
    }
    Ok(None)
}

fn class(table: Data<'_>, glyph: u16) -> Result<usize, Broken> {
    if table.u16(0)? == 1 {
        let first = table.u16(2)?;
        let at = usize::from(glyph.wrapping_sub(first));
        return match glyph >= first && at < table.at(4)? {
            true => table.at(6 + 2 * at),
            false => Ok(0),
        };
    }
    match stretch(table, 4, table.at(2)?, glyph)? {
        Some(at) => table.at(at + 4),
        None => Ok(0),
    }
}
