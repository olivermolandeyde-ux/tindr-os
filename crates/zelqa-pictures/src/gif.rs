// SPDX-License-Identifier: Apache-2.0
//! GIF (87a and 89a): the first picture in the file.

use alloc::vec;
use alloc::vec::Vec;

use crate::{Broken, Data, Res, pixel, room};

pub fn size(data: &[u8]) -> Res<(u32, u32)> {
    let d = Data::little(data);
    Ok((d.u16(6)?.into(), d.u16(8)?.into()))
}

pub fn decode(data: &[u8]) -> Res<Vec<u32>> {
    let (w, h) = size(data)?;
    let mut out = vec![0u32; room(w, h)?];
    let d = Data::little(data);
    let table = |at: usize, flags: u8| -> Res<(&[u8], usize)> {
        if flags & 0x80 == 0 {
            return Ok((&[], at));
        }
        let size = 3 << ((flags & 7) + 1);
        Ok((d.part(at, size)?, at + size))
    };
    let (shared, mut at) = table(13, d.u8(10)?)?;
    let mut through = None;
    loop {
        match d.u8(at)? {
            // Something said beside the picture: which colour is seen through, or words.
            0x21 => {
                if d.u8(at + 1)? == 0xf9 && d.u8(at + 2)? >= 4 {
                    through = (d.u8(at + 3)? & 1 != 0).then_some(d.u8(at + 6)?);
                }
                at += 2;
                loop {
                    let size = usize::from(d.u8(at)?);
                    at += 1 + size;
                    if size == 0 {
                        break;
                    }
                }
            }
            0x2c => break,
            _ => return Err(Broken),
        }
    }
    let at_u16 = |n: usize| d.u16(at + n).map(usize::from);
    let (left, top, wide, high) = (at_u16(1)?, at_u16(3)?, at_u16(5)?, at_u16(7)?);
    let flags = d.u8(at + 9)?;
    let (own, mut at) = table(at + 10, flags)?;
    let colours = if own.is_empty() { shared } else { own };
    let least = d.u8(at)?;
    at += 1;
    let mut packed = Vec::new();
    // A file that ends too early shows what came.
    while let Ok(size) = d.u8(at) {
        let size = usize::from(size);
        if size == 0 {
            break;
        }
        let end = (at + 1 + size).min(data.len());
        packed.extend_from_slice(&data[at + 1..end]);
        at += 1 + size;
    }
    let all = room(wide as u32, high as u32)?;
    let mut rows = rows(high, flags & 0x40 != 0);
    let mut row = rows.next();
    let mut x = 0;
    unpack(&packed, least, all, &mut |c| {
        let Some(y) = row else {
            return;
        };
        let (px, py) = (left + x, top + y);
        if px < w as usize && py < h as usize && Some(c) != through {
            let n = 3 * usize::from(c);
            if let Some([r, g, b]) = colours.get(n..n + 3) {
                out[py * w as usize + px] = pixel(*r, *g, *b, 255);
            }
        }
        x += 1;
        if x == wide {
            x = 0;
            row = rows.next();
        }
    })?;
    Ok(out)
}

/// The rows in the order they come: every eighth first, then those between.
fn rows(high: usize, mixed: bool) -> impl Iterator<Item = usize> {
    let passes: &[(usize, usize)] = match mixed {
        true => &[(0, 8), (4, 8), (2, 4), (1, 2)],
        false => &[(0, 1)],
    };
    passes
        .iter()
        .flat_map(move |&(from, step)| (from..high).step_by(step))
}

/// Unpacks LZW with the lowest bit first, no more than `most` bytes of it.
fn unpack(packed: &[u8], least: u8, most: usize, out: &mut dyn FnMut(u8)) -> Res<()> {
    if !(1..=8).contains(&least) {
        return Err(Broken);
    }
    let clear = 1usize << least;
    // Each code is the one before it with a letter more.
    let mut before = vec![0u16; 4096];
    let mut last: Vec<u8> = (0..4096usize).map(|n| n as u8).collect();
    let mut stack: Vec<u8> = Vec::with_capacity(4096);
    let (mut next, mut width) = (clear + 2, u32::from(least) + 1);
    let mut old: Option<(usize, u8)> = None;
    let (mut held, mut bits, mut given) = (0u32, 0, 0);
    let mut bytes = packed.iter();
    while given < most {
        while bits < width {
            let Some(b) = bytes.next() else {
                return Ok(());
            };
            held |= u32::from(*b) << bits;
            bits += 8;
        }
        let code = (held & ((1 << width) - 1)) as usize;
        held >>= width;
        bits -= width;
        if code == clear {
            (next, width, old) = (clear + 2, u32::from(least) + 1, None);
            continue;
        }
        if code == clear + 1 {
            return Ok(());
        }
        // One that is not there yet is the last with its own first letter after it.
        let mut at = code;
        stack.clear();
        match old {
            _ if code < next && code != clear => {}
            Some((o, first)) if code == next && next < 4096 => {
                stack.push(first);
                at = o;
            }
            _ => return Ok(()),
        }
        while at >= clear {
            if stack.len() > 4096 {
                return Err(Broken);
            }
            stack.push(last[at]);
            at = usize::from(before[at]);
        }
        let first = at as u8;
        stack.push(first);
        for c in stack.iter().rev() {
            if given < most {
                out(*c);
                given += 1;
            }
        }
        if let Some((o, _)) = old
            && next < 4096
        {
            before[next] = o as u16;
            last[next] = first;
            next += 1;
            if next == 1 << width && width < 12 {
                width += 1;
            }
        }
        old = Some((code, first));
    }
    Ok(())
}
