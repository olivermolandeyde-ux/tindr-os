// SPDX-License-Identifier: Apache-2.0
//! Host tests for the TrueType reader, rasteriser and font cache.

use super::*;
use alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
use truetype::MAX_SIZE;

fn style(size: u32) -> Style {
    Style {
        size,
        weight: WEIGHT_REGULAR,
        tracking: 0,
    }
}

/// Minimal sfnt writer used to build small fonts with chosen tables.
struct FontBuilder {
    glyphs: Vec<GlyphInput>,
}

enum GlyphInput {
    Simple {
        advance: u16,
        contours: Vec<Vec<(i16, i16, bool)>>,
    },
    Composite {
        advance: u16,
        components: Vec<Component>,
    },
}

struct Component {
    gid: u16,
    dx: i16,
    dy: i16,
    scale: Option<i16>,
}

impl FontBuilder {
    fn new() -> Self {
        FontBuilder { glyphs: Vec::new() }
    }

    fn simple(&mut self, advance: u16, contours: &[&[(i16, i16, bool)]]) -> u16 {
        let contours = contours.iter().map(|c| c.to_vec()).collect();
        self.glyphs.push(GlyphInput::Simple { advance, contours });
        (self.glyphs.len() - 1) as u16
    }

    fn composite(&mut self, advance: u16, components: Vec<Component>) -> u16 {
        self.glyphs.push(GlyphInput::Composite {
            advance,
            components,
        });
        (self.glyphs.len() - 1) as u16
    }

    fn build(&self, long_loca: bool, mappings: &[(u32, u16)]) -> Vec<u8> {
        let mut glyf = Vec::new();
        let mut offsets = Vec::new();
        let mut boxes = Vec::new();
        for g in &self.glyphs {
            while glyf.len() % 4 != 0 {
                glyf.push(0);
            }
            offsets.push(glyf.len() as u32);
            match g {
                GlyphInput::Simple { contours, .. } => {
                    if contours.is_empty() {
                        continue;
                    }
                    let pts: Vec<(i16, i16, bool)> = contours.iter().flatten().copied().collect();
                    let xs: Vec<i16> = pts.iter().map(|p| p.0).collect();
                    let ys: Vec<i16> = pts.iter().map(|p| p.1).collect();
                    let (x0, x1) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
                    let (y0, y1) = (*ys.iter().min().unwrap(), *ys.iter().max().unwrap());
                    boxes.push((x0, y0, x1, y1));
                    put_i16(&mut glyf, contours.len() as i16);
                    for v in [x0, y0, x1, y1] {
                        put_i16(&mut glyf, v);
                    }
                    let mut end = -1i32;
                    for c in contours {
                        end += c.len() as i32;
                        put_u16(&mut glyf, end as u16);
                    }
                    put_u16(&mut glyf, 0); // instruction length
                    let (mut px, mut py) = (0i16, 0i16);
                    let mut flags = Vec::new();
                    let mut xd = Vec::new();
                    let mut yd = Vec::new();
                    for &(x, y, on) in &pts {
                        let mut f = if on { 1u8 } else { 0 };
                        if x == px {
                            f |= 0x10;
                        } else {
                            put_i16(&mut xd, x - px);
                        }
                        if y == py {
                            f |= 0x20;
                        } else {
                            put_i16(&mut yd, y - py);
                        }
                        flags.push(f);
                        px = x;
                        py = y;
                    }
                    glyf.extend_from_slice(&flags);
                    glyf.extend_from_slice(&xd);
                    glyf.extend_from_slice(&yd);
                }
                GlyphInput::Composite { components, .. } => {
                    put_i16(&mut glyf, -1);
                    for _ in 0..4 {
                        put_i16(&mut glyf, 0);
                    }
                    for (i, c) in components.iter().enumerate() {
                        let mut f = 0x0001 | 0x0002;
                        if i + 1 < components.len() {
                            f |= 0x0020;
                        }
                        if c.scale.is_some() {
                            f |= 0x0008;
                        }
                        put_u16(&mut glyf, f);
                        put_u16(&mut glyf, c.gid);
                        put_i16(&mut glyf, c.dx);
                        put_i16(&mut glyf, c.dy);
                        if let Some(s) = c.scale {
                            put_i16(&mut glyf, s);
                        }
                    }
                }
            }
        }
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
        offsets.push(glyf.len() as u32);
        let mut loca = Vec::new();
        for &o in &offsets {
            if long_loca {
                put_u32(&mut loca, o);
            } else {
                put_u16(&mut loca, (o / 2) as u16);
            }
        }
        let n = self.glyphs.len();
        let mut hmtx = Vec::new();
        for g in &self.glyphs {
            let adv = match g {
                GlyphInput::Simple { advance, .. } => *advance,
                GlyphInput::Composite { advance, .. } => *advance,
            };
            put_u16(&mut hmtx, adv);
            put_i16(&mut hmtx, 0);
        }
        // head
        let mut head = Vec::new();
        put_u32(&mut head, 0x0001_0000);
        put_u32(&mut head, 0x0001_0000);
        put_u32(&mut head, 0);
        put_u32(&mut head, 0x5F0F_3CF5);
        put_u16(&mut head, 0);
        put_u16(&mut head, 1000);
        put_u32(&mut head, 0);
        put_u32(&mut head, 0);
        put_u32(&mut head, 0);
        put_u32(&mut head, 0);
        let (mut gx0, mut gy0, mut gx1, mut gy1) = (0i16, 0i16, 0i16, 0i16);
        for &(x0, y0, x1, y1) in &boxes {
            gx0 = gx0.min(x0);
            gy0 = gy0.min(y0);
            gx1 = gx1.max(x1);
            gy1 = gy1.max(y1);
        }
        for v in [gx0, gy0, gx1, gy1] {
            put_i16(&mut head, v);
        }
        put_u16(&mut head, 0); // macStyle
        put_u16(&mut head, 8); // lowestRecPPEM
        put_i16(&mut head, 2);
        put_i16(&mut head, if long_loca { 1 } else { 0 });
        put_i16(&mut head, 0);
        assert_eq!(head.len(), 54);
        // hhea
        let mut hhea = Vec::new();
        put_u32(&mut hhea, 0x0001_0000);
        put_i16(&mut hhea, 800);
        put_i16(&mut hhea, -200);
        put_i16(&mut hhea, 0);
        put_u16(&mut hhea, 800);
        for _ in 0..11 {
            put_i16(&mut hhea, 0);
        }
        put_u16(&mut hhea, n as u16);
        assert_eq!(hhea.len(), 36);
        // maxp
        let mut maxp = Vec::new();
        put_u32(&mut maxp, 0x0001_0000);
        put_u16(&mut maxp, n as u16);
        maxp.resize(32, 0);
        // Tag tables and assemble.
        let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
            (*b"cmap", build_cmap(mappings)),
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"maxp", maxp),
        ];
        tables.sort_by_key(|t| t.0);
        let n_tables = tables.len();
        let mut out = Vec::new();
        put_u32(&mut out, 0x0001_0000);
        put_u16(&mut out, n_tables as u16);
        put_u16(&mut out, 16);
        put_u16(&mut out, 0);
        put_u16(&mut out, (n_tables * 16 - 16) as u16);
        let mut offset = 12 + n_tables * 16;
        for (tag, data) in &tables {
            out.extend_from_slice(tag);
            put_u32(&mut out, 0);
            put_u32(&mut out, offset as u32);
            put_u32(&mut out, data.len() as u32);
            offset += data.len().div_ceil(4) * 4;
        }
        for (_, data) in &tables {
            out.extend_from_slice(data);
            while out.len() % 4 != 0 {
                out.push(0);
            }
        }
        out
    }
}

fn put_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn put_i16(v: &mut Vec<u8>, x: i16) {
    v.extend_from_slice(&x.to_be_bytes());
}
fn put_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

fn build_cmap(mappings: &[(u32, u16)]) -> Vec<u8> {
    let mut bmp: Vec<(u16, u16)> = mappings
        .iter()
        .filter(|&&(cp, _)| cp <= 0xFFFF)
        .map(|&(cp, gid)| (cp as u16, gid))
        .collect();
    bmp.sort();
    bmp.push((0xFFFF, 0));
    let seg = bmp.len();
    let seg2 = seg * 2;
    let mut f4 = Vec::new();
    put_u16(&mut f4, 4);
    put_u16(&mut f4, 0); // length placeholder
    put_u16(&mut f4, 0);
    put_u16(&mut f4, seg2 as u16);
    put_u16(&mut f4, 2);
    put_u16(&mut f4, 0);
    put_u16(&mut f4, (seg2 - 2) as u16);
    for &(cp, _) in &bmp {
        put_u16(&mut f4, cp);
    }
    put_u16(&mut f4, 0);
    for &(cp, _) in &bmp {
        put_u16(&mut f4, cp);
    }
    for &(cp, gid) in &bmp {
        let d = if cp == 0xFFFF {
            1
        } else {
            gid.wrapping_sub(cp)
        };
        put_u16(&mut f4, d);
    }
    for _ in &bmp {
        put_u16(&mut f4, 0);
    }
    let len = f4.len() as u16;
    f4[2..4].copy_from_slice(&len.to_be_bytes());

    let mut sorted: Vec<(u32, u16)> = mappings.to_vec();
    sorted.sort();
    let mut groups: Vec<(u32, u32, u16)> = Vec::new();
    for (cp, gid) in sorted {
        if let Some(last) = groups.last_mut()
            && cp == last.1 + 1
            && u32::from(gid) == u32::from(last.2) + (cp - last.0)
        {
            last.1 = cp;
            continue;
        }
        groups.push((cp, cp, gid));
    }
    let mut f12 = Vec::new();
    put_u16(&mut f12, 12);
    put_u16(&mut f12, 0);
    put_u32(&mut f12, (16 + groups.len() * 12) as u32);
    put_u32(&mut f12, 0);
    put_u32(&mut f12, groups.len() as u32);
    for (s, e, g) in &groups {
        put_u32(&mut f12, *s);
        put_u32(&mut f12, *e);
        put_u32(&mut f12, u32::from(*g));
    }
    let mut out = Vec::new();
    put_u16(&mut out, 0);
    put_u16(&mut out, 2);
    put_u16(&mut out, 3);
    put_u16(&mut out, 1);
    put_u32(&mut out, 20);
    put_u16(&mut out, 3);
    put_u16(&mut out, 10);
    put_u32(&mut out, (20 + f4.len()) as u32);
    out.extend_from_slice(&f4);
    out.extend_from_slice(&f12);
    out
}

const RECT_A: &[(i16, i16, bool)] = &[
    (0, 0, true),
    (500, 0, true),
    (500, 700, true),
    (0, 700, true),
];
const RECT_HOLE: &[(i16, i16, bool)] = &[
    (100, 100, true),
    (100, 600, true),
    (400, 600, true),
    (400, 100, true),
];

/// A small test font: gid 0 .notdef, 1 'A' (rect with hole), 2 'B' (two rects),
/// 3 space, 4 'C' (line+quadratic round shape), 5 composite of A at x=600.
fn fixture(long_loca: bool) -> Vec<u8> {
    let mut b = FontBuilder::new();
    // gid 0 is .notdef, an empty glyph; real cmaps never map a character to it.
    b.simple(600, &[]);
    let a = b.simple(600, &[RECT_A, RECT_HOLE]);
    assert_eq!(a, 1);
    b.simple(
        500,
        &[
            &[
                (0, 0, true),
                (200, 0, true),
                (200, 700, true),
                (0, 700, true),
            ],
            &[
                (300, 0, true),
                (500, 0, true),
                (500, 700, true),
                (300, 700, true),
            ],
        ],
    );
    b.simple(250, &[]);
    b.simple(
        600,
        &[&[
            (150, 0, true),
            (450, 0, true),
            (550, 350, false),
            (450, 700, true),
            (150, 700, true),
            (50, 350, false),
        ]],
    );
    b.composite(
        700,
        vec![Component {
            gid: 1,
            dx: 600,
            dy: 0,
            scale: None,
        }],
    );
    b.build(
        long_loca,
        &[
            (0x20, 3),
            (0x41, 1),
            (0x42, 2),
            (0x43, 4),
            (0x44, 5),
            (0x1F600, 2),
        ],
    )
}

#[test]
fn parses_tables_metrics_and_cmaps() {
    let data = fixture(true);
    let font = TrueTypeFont::parse(&data).unwrap();
    assert_eq!(font.units_per_em(), 1000);
    assert_eq!(font.glyph_count(), 6);
    assert_eq!(font.ascender(), 800);
    assert_eq!(font.descender(), -200);
    assert_eq!(font.glyph_id('A'), Some(1));
    assert_eq!(font.glyph_id('B'), Some(2));
    assert_eq!(font.glyph_id(' '), Some(3));
    assert_eq!(font.glyph_id('C'), Some(4));
    assert_eq!(font.glyph_id('D'), Some(5));
    assert_eq!(font.glyph_id('Z'), None);
    // Format 12 reaches outside the BMP; format 4 still serves BMP characters.
    assert_eq!(font.glyph_id('\u{1F600}'), Some(2));
    assert_eq!(font.advance_units(1).unwrap(), 600);
    assert_eq!(font.advance_units(3).unwrap(), 250);
    assert_eq!(font.advance_units(6), Err(FontError::BadGlyph));
    // .notdef is empty and never mapped.
    assert_eq!(font.glyph_id('Z'), None);
    assert_eq!(font.glyph_bitmap(0, 100).unwrap().width, 0);
}

#[test]
fn short_and_long_loca_give_identical_bitmaps() {
    let long = fixture(true);
    let short = fixture(false);
    let fl = TrueTypeFont::parse(&long).unwrap();
    let fs = TrueTypeFont::parse(&short).unwrap();
    for gid in 0..6u16 {
        for size in [12u32, 29, 64] {
            assert_eq!(
                fl.glyph_bitmap(gid, size).unwrap(),
                fs.glyph_bitmap(gid, size).unwrap(),
                "gid {gid} at {size} px"
            );
        }
    }
}

#[test]
fn fills_rectangles_holes_and_aa_edges() {
    let data = fixture(true);
    let font = TrueTypeFont::parse(&data).unwrap();
    // 'A' is 0..500 x 0..700 units, 1000 upem: at 100 px it is 50 x 70 px.
    let bmp = font.glyph_bitmap(1, 100).unwrap();
    assert_eq!((bmp.left, bmp.top, bmp.width, bmp.height), (0, -70, 50, 70));
    // Solid in the left and right stems, the top and bottom bars; empty in the
    // counter (cols 10..39, rows 10..59) and outside the box.
    assert_eq!(bmp.coverage(2, 20), 255);
    assert_eq!(bmp.coverage(45, 20), 255);
    assert_eq!(bmp.coverage(25, 5), 255);
    assert_eq!(bmp.coverage(25, 65), 255);
    assert_eq!(bmp.coverage(25, 35), 0);
    assert_eq!(bmp.coverage(12, 12), 0);
    assert_eq!(bmp.coverage(-1, 0), 0);
    // Ink is below the full bounding box because of the hole.
    assert!(bmp.ink() < 50 * 70 * 255);
    assert_eq!(bmp.ink(), (50 * 70 - 30 * 50) * 255);
    // A half-pixel shift: at 33 px the rectangle is 16.5 px wide, so the last
    // column is half covered and anti-aliased.
    let small = font.glyph_bitmap(1, 33).unwrap();
    let mid: Vec<u8> = (0..small.height as i32)
        .map(|y| small.coverage(16, y))
        .collect();
    assert!(mid.iter().any(|&a| (120..=136).contains(&a)), "{mid:?}");
    // A fractional hole edge (x = 3.3 px, 13.2 px at 33 px) is anti-aliased too.
    let hole_edge = (0..small.height as i32)
        .filter_map(|y| {
            let a = small.coverage(13, y);
            ((10..240).contains(&a)).then_some(a)
        })
        .count();
    assert!(hole_edge > 5, "fractional hole edge pixels: {hole_edge}");
}

#[test]
fn quadratic_contours_are_flattened_and_curved() {
    let data = fixture(true);
    let font = TrueTypeFont::parse(&data).unwrap();
    let bmp = font.glyph_bitmap(4, 100).unwrap();
    assert!(bmp.ink() > 0);
    // The quadratic sides bulge outward: mid-height row is wider than the
    // straight 150..450 part at the top/bottom corners (15..45 px).
    // The curve from (450, 0) through control (550, 350) to (450, 700) reaches
    // x = 500 units = 50 px halfway up; the left curve reaches 100 units = 10 px.
    let span = |row: i32| -> (i32, i32) {
        let first = (0..bmp.width as i32)
            .find(|&x| bmp.coverage(x, row) > 0)
            .unwrap();
        let last = (0..bmp.width as i32)
            .rev()
            .find(|&x| bmp.coverage(x, row) > 0)
            .unwrap();
        (first, last)
    };
    let (mid_first, mid_last) = span(bmp.height as i32 / 2);
    let (top_first, top_last) = span(2);
    // The bitmap starts at the leftmost curve point (100 units = 10 px).
    assert_eq!(bmp.left, 10);
    assert_eq!(mid_first, 0);
    assert!(mid_last >= 38, "mid row ends at {mid_last}");
    // Near the top the outline is back at 150..450 units = 5..35 px into the box.
    assert!(
        (4..=6).contains(&top_first),
        "top row starts at {top_first}"
    );
    assert!(mid_last - mid_first >= top_last - top_first + 6);
    // Deterministic.
    assert_eq!(bmp, font.glyph_bitmap(4, 100).unwrap());
}

#[test]
fn composite_glyphs_apply_offsets_and_scales() {
    let data = fixture(true);
    let font = TrueTypeFont::parse(&data).unwrap();
    let comp = font.glyph_bitmap(5, 100).unwrap();
    // 'A' shifted by 600 units = 60 px.
    assert_eq!(comp.left, 60);
    assert_eq!(comp.width, 50);
    assert_eq!(comp.height, 70);
    assert_eq!(font.advance_units(5).unwrap(), 700);
    // A composite with a 0.5 scale and offset.
    let mut b = FontBuilder::new();
    b.simple(600, &[]); // .notdef
    let r = b.simple(600, &[RECT_A]);
    b.composite(
        600,
        vec![Component {
            gid: r,
            dx: 100,
            dy: -100,
            scale: Some(8192),
        }],
    );
    let data = b.build(true, &[(0x41, 1), (0x42, 2)]);
    let font = TrueTypeFont::parse(&data).unwrap();
    let bmp = font.glyph_bitmap(2, 100).unwrap();
    // 250 units wide = 25 px, 350 tall = 35 px, offset (10, -10) px.
    assert_eq!(
        (bmp.left, bmp.top, bmp.width, bmp.height),
        (10, -25, 25, 35)
    );
    assert!(bmp.ink() > 0);
}

#[test]
fn cache_hits_misses_and_eviction() {
    let data = fixture(true);
    let font = TrueTypeFont::parse(&data).unwrap();
    let budget = 2 * 50 * 70 + 10;
    let mut cache = FontCache::new(font, budget);
    // Two 50x70 bitmaps fit in the budget; a third evicts the least recent.
    let a = cache.bitmap(1, 100).unwrap().clone();
    let s1 = cache.stats();
    assert_eq!((s1.hits, s1.misses, s1.entries), (0, 1, 1));
    assert_eq!(cache.bitmap(1, 100).unwrap(), &a);
    let s2 = cache.stats();
    assert_eq!((s2.hits, s2.misses), (1, 1));
    let _ = cache.bitmap(2, 100).unwrap();
    let s3 = cache.stats();
    assert_eq!((s3.hits, s3.misses, s3.entries), (1, 2, 2));
    assert!(s3.bytes <= budget);
    // Touch gid 1 so gid 2 becomes the least recently used, then add gid 4.
    let _ = cache.bitmap(1, 100).unwrap();
    let _ = cache.bitmap(4, 100).unwrap();
    let s4 = cache.stats();
    assert_eq!(s4.entries, 2);
    assert_eq!(s4.evictions, 1);
    assert!(s4.bytes <= budget);
    // gid 1 was kept, gid 2 was evicted (a miss, then evicts gid 4).
    let hits_before = cache.stats().hits;
    let _ = cache.bitmap(1, 100).unwrap();
    assert_eq!(cache.stats().hits, hits_before + 1);
    let misses_before = cache.stats().misses;
    let _ = cache.bitmap(2, 100).unwrap();
    assert_eq!(cache.stats().misses, misses_before + 1);
    // Cached bitmaps equal freshly rasterised ones.
    let cached = cache.bitmap(1, 100).unwrap().clone();
    assert_eq!(cached, cache.font().glyph_bitmap(1, 100).unwrap());
    // A glyph larger than the whole budget is cached alone.
    let mut tiny = FontCache::new(TrueTypeFont::parse(&data).unwrap(), 8);
    let b = tiny.bitmap(1, 100).unwrap();
    assert_eq!(b.width, 50);
    let st = tiny.stats();
    assert_eq!(st.entries, 1);
    assert!(st.bytes > 8);
    let _ = tiny.bitmap(2, 100).unwrap();
    let st = tiny.stats();
    assert_eq!(st.entries, 1);
    assert_eq!(st.evictions, 1);
}

#[test]
fn typeface_measures_draws_and_reports_cache_hits() {
    let data = fixture(true);
    let face = TrueTypeFace::new(&data, 1 << 20).unwrap();
    assert!(face.has_glyph('A'));
    assert!(!face.has_glyph('Z'));
    assert_eq!(face.units_per_em(), 1000);
    let s = style(40);
    // 'B' is 500 units = 20 px at 40 px; 'D' is 700 units = 28 px.
    assert_eq!(face.advance('B', &s), 20 * FP);
    assert_eq!(face.advance('D', &s), 28 * FP);
    assert_eq!(face.measure("BD", &s) - face.advance('D', &s), 20 * FP);
    let mut pixels = std::collections::BTreeMap::new();
    let mut plot = |x: i32, y: i32, a: u8| {
        assert!(a > 0);
        *pixels.entry((x, y)).or_insert(0u32) += u32::from(a);
    };
    let pen = face.draw_text("AB", 0, 40 * FP, &s, &mut plot);
    assert_eq!(pen, face.measure("AB", &s));
    assert!(!pixels.is_empty());
    let first = face.cache_stats();
    assert_eq!(first.misses, 2);
    let mut again = 0u32;
    face.draw_glyph('A', 0, 40 * FP, &s, &mut |_, _, a| again += u32::from(a));
    assert!(again > 0);
    let second = face.cache_stats();
    assert_eq!(second.misses, 2);
    assert_eq!(second.hits, 1);

    // The face works in a FontStack with a fallback.
    let fallbacks: &[&dyn Typeface] = &[&ZELQA_SANS];
    let stack = FontStack::new(&face, fallbacks);
    assert!(stack.has_glyph('A'));
    assert!(stack.has_glyph('#'));
    assert!(stack.measure("A#", &style(24)) > 0);
}

#[test]
fn rejects_bad_fonts_with_specific_errors() {
    let good = fixture(true);
    assert_eq!(
        TrueTypeFont::parse(&good[..8]).unwrap_err(),
        FontError::Truncated
    );
    let mut bad = good.clone();
    bad[0..4].copy_from_slice(&0x4F54_544Fu32.to_be_bytes()); // OTTO (CFF)
    assert_eq!(
        TrueTypeFont::parse(&bad).unwrap_err(),
        FontError::UnsupportedSfnt
    );
    // Corrupt the head magic.
    let mut bad = good.clone();
    let head_off = find_table(&good, b"head");
    bad[head_off + 12] ^= 0xFF;
    assert_eq!(TrueTypeFont::parse(&bad).unwrap_err(), FontError::BadHead);
    // Corrupt indexToLocFormat (the second byte of the big-endian i16).
    let mut bad = good.clone();
    bad[head_off + 51] = 2;
    assert_eq!(TrueTypeFont::parse(&bad).unwrap_err(), FontError::BadHead);
    // Corrupt the loca table order.
    let mut bad = good.clone();
    let loca_off = find_table(&good, b"loca");
    bad[loca_off + 8] ^= 0xFF;
    assert_eq!(TrueTypeFont::parse(&bad).unwrap_err(), FontError::BadLoca);
    // Remove the cmap table tag so it is missing.
    let mut bad = good.clone();
    let cmap_rec = find_record(&good, b"cmap");
    bad[cmap_rec] = b'x';
    assert_eq!(
        TrueTypeFont::parse(&bad).unwrap_err(),
        FontError::MissingTable
    );
    // Bad sizes and glyph ids.
    let font = TrueTypeFont::parse(&good).unwrap();
    assert_eq!(font.glyph_bitmap(0, 0).unwrap_err(), FontError::BadSize);
    assert_eq!(
        font.glyph_bitmap(0, MAX_SIZE + 1).unwrap_err(),
        FontError::BadSize
    );
    assert_eq!(font.glyph_bitmap(99, 12).unwrap_err(), FontError::BadGlyph);
}

fn find_record(data: &[u8], tag: &[u8; 4]) -> usize {
    let n = u16::from_be_bytes([data[4], data[5]]) as usize;
    (0..n)
        .map(|i| 12 + i * 16)
        .find(|&rec| &data[rec..rec + 4] == tag)
        .unwrap()
}

fn find_table(data: &[u8], tag: &[u8; 4]) -> usize {
    let rec = find_record(data, tag);
    u32::from_be_bytes(data[rec + 8..rec + 12].try_into().unwrap()) as usize
}

#[test]
fn fuzz_malformed_fonts_never_panic() {
    let base = fixture(true);
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let (mut ok, mut err) = (0usize, 0usize);
    for _ in 0..4000 {
        let mut d = base.clone();
        match next() % 4 {
            0 => {
                let cut = (next() % d.len() as u64) as usize;
                d.truncate(cut);
            }
            1 => {
                for _ in 0..1 + next() % 6 {
                    let i = (next() % d.len() as u64) as usize;
                    d[i] = next() as u8;
                }
            }
            2 => {
                // Mutate bytes only inside tables, not the directory.
                let start = 12 + 16 * 7;
                let i = start + (next() % (d.len() - start) as u64) as usize;
                d[i] = next() as u8;
            }
            _ => {
                let i = (next() % d.len() as u64) as usize;
                d[i] = d[i].wrapping_add((next() % 255 + 1) as u8);
            }
        }
        match TrueTypeFont::parse(&d) {
            Ok(font) => {
                ok += 1;
                for gid in 0..font.glyph_count().min(8) {
                    for size in [9u32, 24, 72] {
                        match font.glyph_bitmap(gid, size) {
                            Ok(b) => {
                                assert_eq!(
                                    b.alpha.len(),
                                    b.width as usize * b.height as usize,
                                    "bitmap size mismatch"
                                );
                            }
                            Err(e) => assert!(!e.to_string().is_empty()),
                        }
                    }
                }
            }
            Err(e) => {
                assert!(!e.to_string().is_empty());
                err += 1;
            }
        }
    }
    assert!(ok > 0 && err > 0, "ok {ok}, err {err}");
}

#[test]
fn shipped_true_type_test_font_renders() {
    let data = include_bytes!("../../../assets/fonts/tt-test/ZelqaTest.ttf");
    let font = TrueTypeFont::parse(data).unwrap();
    assert_eq!(font.units_per_em(), 1000);
    assert_eq!(font.glyph_count(), 14);
    for c in "ZELQA TTF".chars() {
        assert!(font.glyph_id(c).is_some(), "missing {c:?}");
    }
    for (c, gid) in [('A', 2), ('E', 3), ('O', 7), ('Q', 8), ('T', 9), ('Z', 10)] {
        assert_eq!(font.glyph_id(c), Some(gid));
    }
    assert_eq!(font.glyph_id('\u{1D40D}'), Some(9));
    assert_eq!(font.advance_units(0).unwrap(), 600);
    // O has a counter: the centre pixel is empty, the rim is solid.
    let o = font.glyph_bitmap(7, 100).unwrap();
    let (cx, cy) = (o.width as i32 / 2, o.height as i32 / 2);
    assert_eq!(o.coverage(cx, cy), 0);
    assert_eq!(o.coverage(cx, 1), 255);
    // Q is O plus the overlapping tail contour, so it has strictly more ink.
    let q = font.glyph_bitmap(8, 100).unwrap();
    assert!(q.ink() > o.ink(), "Q ink {} O ink {}", q.ink(), o.ink());
    // Composite g includes the descender below the baseline.
    let g = font.glyph_bitmap(13, 100).unwrap();
    assert!(
        g.top + g.height as i32 > 0,
        "g should descend below baseline"
    );
    // Text renders deterministically with ink and the expected advanced pen.
    let face = TrueTypeFace::new(data, 64 * 1024).unwrap();
    let s = style(48);
    let mut ink = 0u32;
    let pen = face.draw_text("ZELQA", 0, 48 * FP, &s, &mut |_, _, a| ink += u32::from(a));
    assert!(ink > 5000, "ink {ink}");
    assert_eq!(pen, face.measure("ZELQA", &s));
    // Z 600, E 560, L 520, Q 640, A 620 units: each advance is truncated to
    // 1/256 px, giving 7372 + 6881 + 6389 + 7864 + 7618 = 36124.
    assert_eq!(pen, 36124);
    let stats = face.cache_stats();
    assert_eq!((stats.misses, stats.entries), (5, 5));
}

#[test]
fn font_metrics_and_errors_cover_edge_cases() {
    // Empty glyph, small sizes and a composite with scaled offset components.
    let mut b = FontBuilder::new();
    b.simple(600, &[]); // .notdef
    let r = b.simple(100, &[&[(0, 0, true), (1000, 0, true), (1000, 1000, true)]]);
    b.composite(
        0,
        vec![
            Component {
                gid: r,
                dx: 0,
                dy: 0,
                scale: Some(16384),
            },
            Component {
                gid: r,
                dx: 100,
                dy: 100,
                scale: Some(-16384),
            },
        ],
    );
    let data = b.build(false, &[(0x41, 1), (0x42, 2)]);
    let font = TrueTypeFont::parse(&data).unwrap();
    let bmp = font.glyph_bitmap(2, 20).unwrap();
    assert!(bmp.width > 20);
    assert!(bmp.ink() > 0);
    // A font with only a format 4 subtable still maps BMP characters.
    let mut f4_only = data.clone();
    let cmap_off = find_table(&data, b"cmap");
    // Turn the format 12 record (second record) into an unsupported platform.
    f4_only[cmap_off + 4 + 8 + 1] = 1;
    f4_only[cmap_off + 4 + 8 + 2] = 0;
    let font = TrueTypeFont::parse(&f4_only).unwrap();
    assert_eq!(font.glyph_id('A'), Some(1));
    // A cmap table with no usable subtable fails cleanly.
    let mut no_cmap = data.clone();
    no_cmap[cmap_off + 4 + 1] = 1;
    no_cmap[cmap_off + 4 + 8 + 1] = 1;
    no_cmap[cmap_off + 4 + 8 + 2] = 0;
    assert_eq!(
        TrueTypeFont::parse(&no_cmap).unwrap_err(),
        FontError::BadCmap
    );
}
