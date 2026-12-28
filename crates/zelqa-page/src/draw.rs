// SPDX-License-Identifier: Apache-2.0
//! What scripts ask of the canvases they draw on. The drawing itself is in
//! `zelqa_browser::web::canvas`; here the numbers they give are read.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use zelqa_browser::web::canvas::{self, Board, Brush, How, Manner};
use zelqa_browser::web::letters::Fonts;
use zelqa_browser::web::pictures::Pix;
use zelqa_browser::web::sheet::Sheets;
use zelqa_browser::web::value::{Ink, ink};
use zelqa_draw::{Cap, Fill, Ink as Paint, Join, Matrix, Outline, Pen, Step, Stop};
use zelqa_js::{Args, Id, NONE, Native, Res, Value, Vm};

use crate::helpers::{bytes, bytes_of, node_of};
use crate::nodes::string_arg;
use crate::state::page;

/// The most canvases of one page.
const MOST: usize = 200;

/// The numbers in a list a script gave.
fn floats(vm: &Vm, v: &Value) -> Vec<f32> {
    let Value::Obj(id) = v else {
        return Vec::new();
    };
    let zelqa_js::Kind::List(all) = &vm.heap.obj(*id).kind else {
        return Vec::new();
    };
    let each = all.iter().map(|v| match v {
        Value::Num(v) => *v as f32,
        _ => 0.0,
    });
    each.collect()
}

fn matrix(all: &[f32]) -> Matrix {
    let mut out = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for (to, from) in out.iter_mut().zip(all) {
        *to = if from.is_finite() { *from } else { 0.0 };
    }
    Matrix(out)
}

fn stops(all: &[f32]) -> Vec<Stop> {
    let each = all.as_chunks::<5>().0.iter();
    let each = each.map(|s| Stop {
        at: s[0],
        ink: [s[1] as u8, s[2] as u8, s[3] as u8, s[4] as u8],
    });
    each.collect()
}

/// The pixels of a canvas or a picture, once it is here.
fn picture_of(vm: &mut Vm, id: Id) -> Option<Rc<Pix>> {
    let p = page(vm);
    if let Some(board) = p.boards.get(&id) {
        return Some(Rc::new(board.picture()));
    }
    p.images.get(&id).cloned()
}

/// What to fill with: a kind and its numbers, and for pictures over and over which.
fn brush(vm: &mut Vm, a: Args, at: usize) -> Option<Brush> {
    let all = floats(vm, &vm.arg(a, at));
    let n = |at: usize| all.get(at).copied().unwrap_or(0.0);
    let to = |from: usize| matrix(all.get(from..from + 6).unwrap_or(&[])).undone();
    let rest = |from: usize| {
        let mut all = stops(all.get(from..).unwrap_or(&[]));
        all.sort_by(|a, b| a.at.total_cmp(&b.at));
        all
    };
    Some(match n(0) as i32 {
        0 => Brush::Paint(Paint::Flat([
            n(1) as u8,
            n(2) as u8,
            n(3) as u8,
            n(4) as u8,
        ])),
        1 => Brush::Paint(Paint::Along {
            from: (n(1), n(2)),
            till: (n(3), n(4)),
            to: to(5)?,
            stops: rest(11),
        }),
        2 => Brush::Paint(Paint::Out {
            middle: (n(1), n(2)),
            far: n(3),
            inner: ((n(4), n(5)), n(6)),
            to: to(7)?,
            stops: rest(13),
        }),
        3 => {
            let of = node_of(vm, a, at + 1);
            let pix = picture_of(vm, of)?;
            Brush::Tiles(pix, [n(1) > 0.0, n(2) > 0.0], to(3)?)
        }
        _ => Brush::Round((n(1), n(2)), n(3), rest(10), to(4)?),
    })
}

/// How to draw it: which way by its name, and then how much is seen, the shadow and the cut.
fn manner(vm: &mut Vm, a: Args, at: usize) -> Res<Manner> {
    let how = string_arg(vm, a, at)?;
    let all = floats(vm, &vm.arg(a, at + 1));
    let n = |at: usize| all.get(at).copied().unwrap_or(0.0);
    let shade = Ink {
        r: n(4) as u8,
        g: n(5) as u8,
        b: n(6) as u8,
        a: n(7) as u8,
    };
    let seen = shade.a > 0 && (n(1) != 0.0 || n(2) != 0.0 || n(3) > 0.0);
    Ok(Manner {
        how: How::read(&how).unwrap_or(How::Over),
        seen: n(0).clamp(0.0, 1.0),
        shade: seen.then_some(((n(1), n(2)), n(3).clamp(0.0, 400.0), shade)),
        cut: (n(8) >= 0.0).then_some(n(8) as usize),
    })
}

fn fonts_of(vm: &mut Vm) -> (Rc<Fonts>, Rc<Sheets>) {
    let measure = page(vm).measure.clone();
    measure.and_then(|m| m.fonts()).unwrap_or_default()
}

fn with(vm: &mut Vm, id: Id, does: impl FnOnce(&mut Board)) -> Res {
    if let Some(board) = page(vm).boards.get_mut(&id) {
        does(board);
        page(vm).painted = true;
    }
    Ok(Value::Undef)
}

fn number(vm: &mut Vm, a: Args, at: usize) -> Res<f32> {
    let v = vm.arg(a, at);
    let v = vm.to_num(&v)? as f32;
    Ok(if v.is_finite() { v } else { 0.0 })
}

pub const ALL: &[(&str, u32, Native)] = &[
    // A canvas of this size, with nothing on it; or whether there is one.
    ("board", 3, |vm, a| {
        let id = node_of(vm, a, 0);
        let (w, h) = (number(vm, a, 1)? as i32, number(vm, a, 2)? as i32);
        let size = (w.max(1) as usize).saturating_mul(h.max(1) as usize);
        vm.need(size.min(canvas::MOST_PIXELS as usize) * 4)?;
        let gone: Vec<Id> = page(vm).boards.keys().copied().collect();
        for old in gone {
            if crate::nodes::node(vm, old).is_none() {
                page(vm).boards.remove(&old);
            }
        }
        let p = page(vm);
        if id == NONE || (p.boards.len() >= MOST && !p.boards.contains_key(&id)) {
            return Ok(Value::Bool(false));
        }
        let new = p.boards.insert(id, Board::new(w, h)).is_none();
        p.painted = true;
        if new {
            crate::nodes::touch(vm, id);
        }
        Ok(Value::Bool(true))
    }),
    // Fills (0, or 1 for every other time round) or strokes (2) a path.
    ("draw", 9, |vm, a| {
        let id = node_of(vm, a, 0);
        let kind = number(vm, a, 1)? as i32;
        let lines = canvas::path(&floats(vm, &vm.arg(a, 2)));
        let Some(brush) = brush(vm, a, 3) else {
            return Ok(Value::Undef);
        };
        let manner = manner(vm, a, 5)?;
        let pen = floats(vm, &vm.arg(a, 7));
        with(vm, id, |board| {
            if kind == 2 {
                let n = |at: usize| pen.get(at).copied().unwrap_or(0.0);
                let own = Pen {
                    wide: n(0),
                    cap: [Cap::Flat, Cap::Round, Cap::Square][(n(1) as usize).min(2)],
                    join: [Join::Sharp, Join::Round, Join::Cut][(n(2) as usize).min(2)],
                    sharpest: n(3),
                    from: n(4),
                    dashes: pen.get(5..).unwrap_or(&[]).to_vec(),
                };
                board.stroke(&lines, &own, &brush, &manner);
            } else {
                let rule = if kind == 1 { Fill::Odd } else { Fill::Round };
                let all: Vec<_> = lines.into_iter().map(|l| l.0).collect();
                board.fill(&all, rule, &brush, &manner);
            }
        })
    }),
    ("cut", 4, |vm, a| {
        let id = node_of(vm, a, 0);
        let lines = canvas::path(&floats(vm, &vm.arg(a, 1)));
        let odd = vm.truthy(&vm.arg(a, 2));
        let within = number(vm, a, 3)?;
        let all: Vec<_> = lines.into_iter().map(|l| l.0).collect();
        let mut number = -1.0;
        with(vm, id, |board| {
            let rule = if odd { Fill::Odd } else { Fill::Round };
            let within = (within >= 0.0).then_some(within as usize);
            number = board.cut(&all, rule, within) as f64;
        })?;
        Ok(Value::Num(number))
    }),
    // Whether a place is inside a path.
    ("inPath", 4, |vm, a| {
        let lines = canvas::path(&floats(vm, &vm.arg(a, 0)));
        let (x, y) = (number(vm, a, 1)?, number(vm, a, 2)?);
        let odd = vm.truthy(&vm.arg(a, 3));
        let mut turns = 0;
        for (spots, _) in &lines {
            let next = spots.iter().skip(1).chain(spots.first());
            for (a, b) in spots.iter().zip(next) {
                if (a.1 <= y) != (b.1 <= y) {
                    let at = a.0 + (y - a.1) * (b.0 - a.0) / (b.1 - a.1);
                    if at > x {
                        turns += if a.1 < b.1 { 1 } else { -1 };
                    }
                }
            }
        }
        Ok(Value::Bool(if odd { turns % 2 != 0 } else { turns != 0 }))
    }),
    // The outline of a path written as in drawings, and of what a pen leaves along one.
    ("outline", 1, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        let mut all = Vec::new();
        for step in Outline::read(&text).0 {
            match step {
                Step::Move((x, y)) => all.extend([0.0, x, y]),
                Step::Line((x, y)) => all.extend([1.0, x, y]),
                Step::Curve(a, b, c) => all.extend([2.0, a.0, a.1, b.0, b.1, c.0, c.1]),
                Step::Close => all.push(3.0),
            }
        }
        let all = all.into_iter().map(|v| Value::Num(f64::from(v))).collect();
        Ok(vm.list(all))
    }),
    ("lay", 7, |vm, a| {
        let id = node_of(vm, a, 0);
        let from = node_of(vm, a, 1);
        let part = floats(vm, &vm.arg(a, 2));
        let by = matrix(&floats(vm, &vm.arg(a, 3)));
        let smooth = vm.truthy(&vm.arg(a, 4));
        let manner = manner(vm, a, 5)?;
        let Some(pix) = picture_of(vm, from) else {
            return Ok(Value::Undef);
        };
        let Ok(part) = <[f32; 4]>::try_from(part) else {
            return Ok(Value::Undef);
        };
        with(vm, id, |board| {
            board.picture_on(&pix, part, by, smooth, &manner);
        })
    }),
    ("pixelSize", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let p = page(vm);
        let size = match (p.boards.get(&id), p.images.get(&id)) {
            (Some(b), _) => Some(b.size()),
            (_, Some(pix)) => Some((pix.w, pix.h)),
            _ => None,
        };
        Ok(match size {
            Some((w, h)) => {
                let all = [w, h].map(|v| Value::Num(f64::from(v)));
                vm.list(all.to_vec())
            }
            None => Value::Null,
        })
    }),
    ("write", 8, |vm, a| {
        let id = node_of(vm, a, 0);
        let (text, font) = (string_arg(vm, a, 1)?, string_arg(vm, a, 2)?);
        let spacing = number(vm, a, 3)?;
        let by = matrix(&floats(vm, &vm.arg(a, 4)));
        let Some(brush) = brush(vm, a, 5) else {
            return Ok(Value::Undef);
        };
        let manner = manner(vm, a, 7)?;
        let (fonts, sheets) = fonts_of(vm);
        let look = canvas::letters(&font, spacing, &text, &fonts, &sheets);
        with(vm, id, |board| {
            board.write(&text, &look, by, &brush, &manner)
        })
    }),
    ("wide", 3, |vm, a| {
        let (text, font) = (string_arg(vm, a, 0)?, string_arg(vm, a, 1)?);
        let spacing = number(vm, a, 2)?;
        let (fonts, sheets) = fonts_of(vm);
        let look = canvas::letters(&font, spacing, &text, &fonts, &sheets);
        let all = [canvas::wide(&text, &look), look.px];
        let all = all.map(|v| Value::Num(f64::from(v)));
        Ok(vm.list(all.to_vec()))
    }),
    ("readPixels", 5, |vm, a| {
        let id = node_of(vm, a, 0);
        let mut at = [0; 4];
        for (n, at) in at.iter_mut().enumerate() {
            *at = number(vm, a, n + 1)? as i32;
        }
        let [x, y, w, h] = at;
        let size = i64::from(w.max(0)) * i64::from(h.max(0));
        vm.need(size.min(1 << 40) as usize * 4)?;
        let all = page(vm).boards.get(&id).map(|b| b.read(x, y, w, h));
        bytes(vm, all.unwrap_or_default())
    }),
    ("putPixels", 6, |vm, a| {
        let id = node_of(vm, a, 0);
        let all = bytes_of(vm, &vm.arg(a, 1));
        let wide = number(vm, a, 2)? as i32;
        let place = (number(vm, a, 3)? as i32, number(vm, a, 4)? as i32);
        let part = floats(vm, &vm.arg(a, 5));
        let Ok(part) = <[f32; 4]>::try_from(part) else {
            return Ok(Value::Undef);
        };
        with(vm, id, |board| {
            board.put(&all, wide, place, part.map(|v| v as i32))
        })
    }),
    // A colour as a sheet writes it: red, green, blue and cover, of 255.
    ("ink", 1, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        let Some(Ink { r, g, b, a }) = ink(&text.to_ascii_lowercase(), Ink::BLACK) else {
            return Ok(Value::Null);
        };
        let all = [r, g, b, a].map(|v| Value::Num(f64::from(v)));
        Ok(vm.list(all.to_vec()))
    }),
    // A file of what is on a canvas.
    ("png", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let made = page(vm).boards.get(&id).map(|b| {
            let (w, h) = b.size();
            png(w as u32, h as u32, &b.read(0, 0, w, h))
        });
        bytes(vm, made.unwrap_or_default())
    }),
    // Something is said to another page: to the one around (0), the outermost (1), or the
    // one in an element.
    ("post", 3, |vm, a| {
        let to = match vm.arg(a, 0) {
            Value::Num(v) => v as u32,
            _ => node_of(vm, a, 0),
        };
        let (text, only) = (string_arg(vm, a, 1)?, string_arg(vm, a, 2)?);
        let p = page(vm);
        if to != NONE && p.letters.len() < 1000 {
            p.letters.push((to, text, only));
        }
        Ok(Value::Undef)
    }),
    // A picture is to be fetched for this element.
    ("want", 1, |vm, a| {
        let id = node_of(vm, a, 0);
        let p = page(vm);
        p.images.remove(&id);
        if p.wants.len() < 4000 {
            p.wants.push(id);
        }
        Ok(Value::Undef)
    }),
    // The bytes a `blob:` address stands for; none any more without them.
    ("blob", 2, |vm, a| {
        let name: String = string_arg(vm, a, 0)?;
        let all = bytes_of(vm, &vm.arg(a, 1));
        match all.is_empty() {
            true => page(vm).blobs.remove(&name),
            false => page(vm).blobs.insert(name, all.into()),
        };
        Ok(Value::Undef)
    }),
];

/// A PNG file of these pixels, not packed.
fn png(w: u32, h: u32, all: &[u8]) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut part = |kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend(kind);
        out.extend(data);
        let sum = zelqa_png::crc32(&out[from..]);
        out.extend(sum.to_be_bytes());
    };
    let mut head = Vec::from(w.to_be_bytes());
    head.extend(h.to_be_bytes());
    head.extend([8, 6, 0, 0, 0]);
    part(b"IHDR", &head);
    let mut rows = Vec::with_capacity(all.len() + h as usize);
    for row in all.chunks((w as usize * 4).max(1)) {
        rows.push(0);
        rows.extend(row);
    }
    let mut data = Vec::from([0x78, 0x01]);
    let mut pieces = rows.chunks(65_535).peekable();
    while let Some(piece) = pieces.next() {
        data.push(u8::from(pieces.peek().is_none()));
        data.extend((piece.len() as u16).to_le_bytes());
        data.extend((!(piece.len() as u16)).to_le_bytes());
        data.extend(piece);
    }
    data.extend(zelqa_png::adler32(&rows).to_be_bytes());
    part(b"IDAT", &data);
    part(b"IEND", &[]);
    out
}
