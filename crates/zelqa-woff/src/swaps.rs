// SPDX-License-Identifier: Apache-2.0
//! Outlines that stand for others: some letters are drawn another way in some weights.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::pairs::covered;
use crate::{Broken, Data};

/// The features that always count and need no more than one letter to know it.
const USED: [&[u8; 4]; 3] = [b"rvrn", b"ccmp", b"rlig"];

/// What stands for what in the weight that is at `place`, from -1 to 1, on axis `axis`.
pub fn swaps(gsub: &[u8], axis: usize, place: f32) -> BTreeMap<u16, u16> {
    let mut out = BTreeMap::new();
    let _ = read(Data(gsub), axis, place, &mut out);
    out
}

fn read(
    gsub: Data<'_>,
    axis: usize,
    place: f32,
    out: &mut BTreeMap<u16, u16>,
) -> Result<(), Broken> {
    let (features, lookups) = (gsub.at(6)?, gsub.at(8)?);
    let varied = match gsub.u16(2)? {
        0 => None,
        _ => varied(gsub, axis, place)?,
    };
    let mut named = Vec::new();
    for n in 0..gsub.at(features)? {
        let entry = features + 2 + 6 * n;
        if !USED.iter().any(|tag| gsub.part(entry, 4) == Ok(&tag[..])) {
            continue;
        }
        let other = varied.and_then(|v| feature(gsub, v, n).ok()?);
        let at = match other {
            Some(at) => at,
            None => features + gsub.at(entry + 4)?,
        };
        for k in 0..gsub.at(at + 2)? {
            named.push(gsub.at(at + 4 + 2 * k)?);
        }
    }
    named.sort_unstable();
    named.dedup();
    let count = gsub.at(lookups)?;
    for n in named.into_iter().filter(|n| *n < count).take(64) {
        let lookup = lookups + gsub.at(lookups + 2 + 2 * n)?;
        let mut own = BTreeMap::new();
        for k in 0..gsub.at(lookup + 4)?.min(64) {
            let mut at = lookup + gsub.at(lookup + 6 + 2 * k)?;
            let mut kind = gsub.u16(lookup)?;
            if kind == 7 {
                kind = gsub.u16(at + 2)?;
                at += gsub.far(at + 4)?;
            }
            if kind == 1 {
                single(gsub.from(at)?, &mut own)?;
            }
        }
        // What an earlier one put there may be swapped once more.
        for to in out.values_mut() {
            *to = own.get(to).copied().unwrap_or(*to);
        }
        for (from, to) in own {
            out.entry(from).or_insert(to);
        }
    }
    Ok(())
}

fn single(table: Data<'_>, out: &mut BTreeMap<u16, u16>) -> Result<(), Broken> {
    let list = table.from(table.at(2)?)?;
    let step = table.u16(4)?;
    let direct = table.u16(0)? == 1;
    for glyph in 0..=u16::MAX {
        let Some(at) = covered(list, glyph)? else {
            continue;
        };
        let to = match direct {
            true => glyph.wrapping_add(step),
            false => table.u16(6 + 2 * at)?,
        };
        out.entry(glyph).or_insert(to);
    }
    Ok(())
}

/// The features that are others in this weight, if some are.
fn varied(gsub: Data<'_>, axis: usize, place: f32) -> Result<Option<usize>, Broken> {
    let from = gsub.far(10)?;
    if from == 0 {
        return Ok(None);
    }
    for n in 0..gsub.far(from + 4)?.min(256) {
        let entry = from + 8 + 8 * n;
        let (asked, given) = (gsub.far(entry)?, gsub.far(entry + 4)?);
        let mut fits = true;
        if asked != 0 {
            let set = from + asked;
            for k in 0..gsub.at(set)? {
                let one = set + gsub.far(set + 2 + 4 * k)?;
                let part = |at: usize| gsub.i16(at).map(|v| f32::from(v) / 16384.0);
                let (low, high) = (part(one + 4)?, part(one + 6)?);
                let own = if gsub.at(one + 2)? == axis {
                    place
                } else {
                    0.0
                };
                fits &= gsub.u16(one)? == 1 && low <= own && own <= high;
            }
        }
        if fits {
            return Ok((given != 0).then_some(from + given));
        }
    }
    Ok(None)
}

/// Where feature `n` is in the list of those that are others.
fn feature(gsub: Data<'_>, list: usize, n: usize) -> Result<Option<usize>, Broken> {
    for k in 0..gsub.at(list + 4)? {
        let entry = list + 6 + 6 * k;
        if gsub.at(entry)? == n {
            return Ok(Some(list + gsub.far(entry + 2)?));
        }
    }
    Ok(None)
}
