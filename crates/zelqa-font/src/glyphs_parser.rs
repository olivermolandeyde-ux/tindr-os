// SPDX-License-Identifier: Apache-2.0
//! Parser and flattener for the `.glyphs` stroke format (see the header of
//! `design/font/zelqa-sans.glyphs`). Host-side (std); arcs become line segments here so the
//! rasteriser in the kernel needs only integer arithmetic.

#[allow(unused_imports)]
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

/// Coordinates are stored in quarter font units.
pub const SUBUNITS: f64 = 4.0;
/// Maximum angle covered by one flattened arc segment, in degrees.
pub const ARC_STEP_DEG: f64 = 5.0;

/// How a segment end is finished. Stored in `Seg::flags`: start in bits 0-1, end in bits 2-3.
pub const END_ROUND: u8 = 0;
/// Open stroke end: cut flat, perpendicular, at the point.
pub const END_BUTT: u8 = 1;
/// Sharp corner: cut flat half a stroke width beyond the point, so corners stay crisp.
pub const END_SQUARE: u8 = 2;
/// A joint turning more than this many degrees is a sharp corner (square ends), else round.
pub const SHARP_TURN_DEG: f64 = 25.0;
/// Most segments a glyph may have (the rasteriser's scratch space).
pub const MAX_SEGMENTS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seg {
    pub x0: i16,
    pub y0: i16,
    pub x1: i16,
    pub y1: i16,
    /// End styles: start in bits 0-1, end in bits 2-3 (`END_*`).
    pub flags: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    pub ch: char,
    pub advance: u16,
    pub segs: Vec<Seg>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Font {
    pub metrics: BTreeMap<String, i32>,
    pub glyphs: Vec<Glyph>,
}

pub const REQUIRED_METRICS: &[&str] = &["units", "cap", "x", "ascender", "descender"];

fn q(v: f64) -> Result<i16, String> {
    let s = (v * SUBUNITS).round();
    if (f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&s) {
        Ok(s as i16)
    } else {
        Err(format!("coordinate {v} is out of range"))
    }
}

/// Collects the points of one stroke, then turns them into segments.
struct Stroke {
    pts: Vec<(f64, f64)>,
    closed: bool,
}

impl Stroke {
    fn segs(&self, out: &mut Vec<Seg>) -> Result<(), String> {
        // Drop zero-length steps (they would have no direction).
        let mut pts: Vec<(i16, i16)> = Vec::new();
        for &(x, y) in &self.pts {
            let p = (q(x)?, q(y)?);
            if pts.last() != Some(&p) {
                pts.push(p);
            }
        }
        let closed = self.closed || (pts.len() > 2 && pts.first() == pts.last());
        if pts.len() < 2 {
            // A dot: a single point becomes a tiny closed square path so it still draws.
            let (x, y) = pts.first().copied().ok_or("empty stroke")?;
            pts = vec![(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1), (x, y)];
            return Stroke::emit(&pts, true, out);
        }
        Stroke::emit(&pts, closed, out)
    }

    fn emit(pts: &[(i16, i16)], closed: bool, out: &mut Vec<Seg>) -> Result<(), String> {
        let n = pts.len() - 1;
        // Turning angle at point i (between segment i-1 and segment i), in degrees.
        let dir = |i: usize| {
            let (a, b) = (pts[i], pts[i + 1]);
            f64::from(b.1 - a.1).atan2(f64::from(b.0 - a.0))
        };
        let turn = |prev: usize, next: usize| {
            let mut t = (dir(next) - dir(prev)).to_degrees().abs();
            if t > 180.0 {
                t = 360.0 - t;
            }
            t
        };
        let joint = |prev: usize, next: usize| {
            if turn(prev, next) > SHARP_TURN_DEG {
                END_SQUARE
            } else {
                END_ROUND
            }
        };
        for i in 0..n {
            let start = match (i, closed) {
                (0, false) => END_BUTT,
                (0, true) => joint(n - 1, 0),
                _ => joint(i - 1, i),
            };
            let end = match (i == n - 1, closed) {
                (true, false) => END_BUTT,
                (true, true) => joint(n - 1, 0),
                _ => joint(i, i + 1),
            };
            let flags = start | (end << 2);
            out.push(Seg {
                x0: pts[i].0,
                y0: pts[i].1,
                x1: pts[i + 1].0,
                y1: pts[i + 1].1,
                flags,
            });
        }
        Ok(())
    }
}

fn arc_points(cx: f64, cy: f64, rx: f64, ry: f64, a0: f64, a1: f64) -> Vec<(f64, f64)> {
    let sweep = a1 - a0;
    let steps = ((sweep.abs() / ARC_STEP_DEG).ceil() as usize).max(2);
    (0..=steps)
        .map(|i| {
            let a = (a0 + sweep * i as f64 / steps as f64).to_radians();
            (cx + rx * a.cos(), cy + ry * a.sin())
        })
        .collect()
}

fn nums<const N: usize>(parts: &[&str], at: usize) -> Result<[f64; N], String> {
    if parts.len() != N + 1 {
        return Err(format!(
            "line {at}: `{}` takes {N} numbers",
            parts.first().unwrap_or(&"")
        ));
    }
    let mut v = [0.0; N];
    for (i, p) in parts[1..].iter().enumerate() {
        v[i] = p
            .parse::<f64>()
            .map_err(|_| format!("line {at}: {p:?} is not a number"))?;
        if !v[i].is_finite() {
            return Err(format!("line {at}: {p:?} is not finite"));
        }
    }
    Ok(v)
}

fn glyph_char(s: &str, at: usize) -> Result<char, String> {
    if let Some(hex) = s.strip_prefix("U+") {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| format!("line {at}: bad code point {s}"));
    }
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Ok(c),
        _ => Err(format!(
            "line {at}: glyph name {s:?} must be one character or U+XXXX"
        )),
    }
}

/// Parses and flattens a `.glyphs` file.
pub fn parse(src: &str) -> Result<Font, String> {
    let mut font = Font {
        metrics: BTreeMap::new(),
        glyphs: Vec::new(),
    };
    let mut cur: Option<(Glyph, Option<Stroke>)> = None;
    let finish =
        |cur: &mut Option<(Glyph, Option<Stroke>)>, font: &mut Font| -> Result<(), String> {
            if let Some((mut g, stroke)) = cur.take() {
                if let Some(s) = stroke {
                    s.segs(&mut g.segs)?;
                }
                if g.segs.len() > MAX_SEGMENTS {
                    return Err(format!(
                        "glyph {:?} has {} segments (max {MAX_SEGMENTS})",
                        g.ch,
                        g.segs.len()
                    ));
                }
                if font.glyphs.iter().any(|h| h.ch == g.ch) {
                    return Err(format!("glyph {:?} is defined twice", g.ch));
                }
                font.glyphs.push(g);
            }
            Ok(())
        };
    for (n, raw) in src.lines().enumerate() {
        let at = n + 1;
        // `#` starts a comment, except as the glyph name in `glyph # ...`.
        let line = raw.trim();
        let line = if line.starts_with("glyph # ") {
            line
        } else {
            line.split_once('#').map_or(line, |(a, _)| a).trim()
        };
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        match parts[0] {
            "metrics" => {
                for kv in &parts[1..] {
                    let (k, v) = kv
                        .split_once('=')
                        .ok_or_else(|| format!("line {at}: metrics need key=value"))?;
                    let v: i32 = v
                        .parse()
                        .map_err(|_| format!("line {at}: metric {k} is not an integer"))?;
                    font.metrics.insert(k.to_string(), v);
                }
            }
            "glyph" => {
                finish(&mut cur, &mut font)?;
                if parts.len() != 3 {
                    return Err(format!("line {at}: expected `glyph <char> <advance>`"));
                }
                let ch = glyph_char(parts[1], at)?;
                let advance: u16 = parts[2]
                    .parse()
                    .map_err(|_| format!("line {at}: bad advance {:?}", parts[2]))?;
                cur = Some((
                    Glyph {
                        ch,
                        advance,
                        segs: Vec::new(),
                    },
                    None,
                ));
            }
            cmd @ ("M" | "L" | "A" | "O") => {
                let (g, stroke) = cur
                    .as_mut()
                    .ok_or_else(|| format!("line {at}: `{cmd}` outside a glyph"))?;
                match cmd {
                    "M" => {
                        let [x, y] = nums::<2>(&parts, at)?;
                        if let Some(s) = stroke.take() {
                            s.segs(&mut g.segs)?;
                        }
                        *stroke = Some(Stroke {
                            pts: vec![(x, y)],
                            closed: false,
                        });
                    }
                    "L" => {
                        let [x, y] = nums::<2>(&parts, at)?;
                        stroke
                            .as_mut()
                            .ok_or_else(|| format!("line {at}: `L` before `M`"))?
                            .pts
                            .push((x, y));
                    }
                    "A" => {
                        let [cx, cy, rx, ry, a0, a1] = nums::<6>(&parts, at)?;
                        if rx <= 0.0 || ry <= 0.0 || a0 == a1 || (a1 - a0).abs() > 360.0 {
                            return Err(format!("line {at}: bad arc"));
                        }
                        let pts = arc_points(cx, cy, rx, ry, a0, a1);
                        match stroke.as_mut() {
                            Some(s) => s.pts.extend(pts),
                            None => *stroke = Some(Stroke { pts, closed: false }),
                        }
                    }
                    _ => {
                        let [cx, cy, rx, ry] = nums::<4>(&parts, at)?;
                        if rx <= 0.0 || ry <= 0.0 {
                            return Err(format!("line {at}: bad ellipse"));
                        }
                        if let Some(s) = stroke.take() {
                            s.segs(&mut g.segs)?;
                        }
                        Stroke {
                            pts: arc_points(cx, cy, rx, ry, 0.0, 360.0),
                            closed: true,
                        }
                        .segs(&mut g.segs)?;
                    }
                }
            }
            other => return Err(format!("line {at}: unknown command {other:?}")),
        }
    }
    finish(&mut cur, &mut font)?;
    for m in REQUIRED_METRICS {
        if !font.metrics.contains_key(*m) {
            return Err(format!("metric {m} is missing"));
        }
    }
    if font.metrics["units"] != 1000 {
        return Err("units must be 1000".into());
    }
    if !font.glyphs.iter().any(|g| g.ch == '\u{FFFD}') {
        return Err("the fallback glyph U+FFFD is missing".into());
    }
    font.glyphs.sort_by_key(|g| g.ch);
    Ok(font)
}

/// Rust source with the metrics, the glyph table (sorted by char) and all segments.
#[cfg_attr(test, allow(dead_code))]
pub fn generate(font: &Font) -> String {
    let mut out = String::from("// Generated from design/font/zelqa-sans.glyphs. Do not edit.\n");
    for (k, v) in &font.metrics {
        let _ = writeln!(out, "pub const {}: i32 = {v};", k.to_ascii_uppercase());
    }
    let mut segs = String::new();
    let mut count = 0usize;
    let _ = writeln!(out, "pub static GLYPHS: [Glyph; {}] = [", font.glyphs.len());
    for g in &font.glyphs {
        let _ = writeln!(
            out,
            "    Glyph {{ ch: {:?}, advance: {}, first: {count}, count: {} }},",
            g.ch,
            g.advance,
            g.segs.len()
        );
        for s in &g.segs {
            let _ = writeln!(
                segs,
                "    Seg {{ x0: {}, y0: {}, x1: {}, y1: {}, flags: {} }},",
                s.x0, s.y0, s.x1, s.y1, s.flags
            );
        }
        count += g.segs.len();
    }
    out.push_str("];\n");
    let _ = writeln!(out, "pub static SEGMENTS: [Seg; {count}] = [");
    out.push_str(&segs);
    out.push_str("];\n");
    out
}
