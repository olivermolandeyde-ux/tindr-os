// SPDX-License-Identifier: Apache-2.0
//! Parser, schema and accessibility checks for `design/tokens.toml` (host-side, std).
//!
//! The format is a strict subset of TOML: `[section.sub]` headers, `key = "string"`,
//! `key = integer`, `key = [integer, ...]`, and `#` comments. Every key in the schema must be
//! present, unknown keys are errors (typos never pass silently), and colour pairs must meet the
//! contrast ratios in [`CONTRAST_RULES`].

// Explicit imports so the module also compiles inside the `no_std` crate's tests.
#[allow(unused_imports)]
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    format,
    string::{String, ToString},
    vec::Vec,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Str(String),
    Int(i64),
    List(Vec<i64>),
}

/// Flat map from `section.key` to value.
pub type Doc = BTreeMap<String, Value>;

/// Colour roles every palette defines (and the `Palette` struct has, in the same order).
pub const PALETTE_KEYS: &[&str] = &[
    "background",
    "background_top",
    "background_bottom",
    "surface",
    "surface_raised",
    "line",
    "text",
    "text_muted",
    "accent",
    "accent_strong",
    "on_accent",
    "success",
    "warning",
    "danger",
    "panic_background",
    "panic_surface",
    "panic_text",
    "panic_accent",
    "glass_tint",
    "glass_edge",
    "chrome",
    "signal",
    "on_signal",
    "slot",
    "shadow",
];

pub const PALETTES: &[&str] = &["dark", "light", "dark_contrast", "light_contrast"];

/// What the high contrast palettes must reach besides [`CONTRAST_RULES`].
pub const HIGH_RULES: &[(&str, &str, f64)] = &[
    ("text", "background", 15.0),
    ("text", "surface", 15.0),
    ("text", "surface_raised", 15.0),
    ("text_muted", "background", 10.0),
    ("text_muted", "surface", 10.0),
    ("text_muted", "surface_raised", 10.0),
    ("line", "background", 4.5),
    ("line", "surface", 4.5),
    ("on_accent", "accent", 7.0),
    ("on_signal", "signal", 7.0),
    ("success", "background", 7.0),
    ("warning", "background", 7.0),
    ("danger", "background", 7.0),
];

/// (foreground, background, minimum WCAG 2.2 contrast ratio). 7.0 = AAA body text,
/// 4.5 = AA body text, 3.0 = large text and UI components.
pub const CONTRAST_RULES: &[(&str, &str, f64)] = &[
    ("text", "background", 7.0),
    ("text", "surface", 7.0),
    ("text", "surface_raised", 7.0),
    ("text", "background_top", 7.0),
    ("text", "background_bottom", 7.0),
    ("text_muted", "background", 4.5),
    ("text_muted", "surface", 4.5),
    ("on_accent", "accent", 4.5),
    ("on_signal", "signal", 4.5),
    ("accent", "background", 3.0),
    ("success", "background", 3.0),
    ("warning", "background", 3.0),
    ("danger", "background", 3.0),
    ("panic_text", "panic_background", 7.0),
    ("panic_text", "panic_surface", 7.0),
    ("panic_accent", "panic_background", 3.0),
    ("text", "glass_tint", 7.0),
];

pub const TYPE_KEYS: &[&str] = &[
    "caption",
    "body",
    "title",
    "heading",
    "display",
    "hero",
    "weight_thin",
    "weight_regular",
    "weight_bold",
    "stroke_thin",
    "stroke_regular",
    "stroke_bold",
    "tracking_body",
    "tracking_display",
    "line_height",
];
pub const RADIUS_KEYS: &[&str] = &["small", "medium", "large", "round"];
pub const MOTION_KEYS: &[&str] = &[
    "fast",
    "normal",
    "slow",
    "spring_stiffness",
    "spring_damping",
];

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return &line[..i],
            _ => {}
        }
    }
    line
}

fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() || s.contains(['.', 'e', 'E']) {
        return None;
    }
    s.replace('_', "").parse().ok()
}

/// Parses the subset described in the module docs. Errors carry the line number.
pub fn parse(src: &str) -> Result<Doc, String> {
    let mut doc = Doc::new();
    let mut section = String::new();
    for (n, raw) in src.lines().enumerate() {
        let line = strip_comment(raw).trim();
        let at = n + 1;
        if line.is_empty() {
            continue;
        }
        if let Some(h) = line.strip_prefix('[') {
            let name = h
                .strip_suffix(']')
                .ok_or_else(|| format!("line {at}: section header must end with ]"))?
                .trim();
            if name.is_empty()
                || !name.split('.').all(|p| {
                    !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
            {
                return Err(format!("line {at}: bad section name {name:?}"));
            }
            section = name.to_string();
            continue;
        }
        let (key, val) = line
            .split_once('=')
            .ok_or_else(|| format!("line {at}: expected `key = value`"))?;
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("line {at}: bad key {key:?}"));
        }
        if section.is_empty() {
            return Err(format!("line {at}: key {key:?} outside any [section]"));
        }
        let val = val.trim();
        let value = if let Some(s) = val.strip_prefix('"') {
            let s = s
                .strip_suffix('"')
                .ok_or_else(|| format!("line {at}: unterminated string"))?;
            if s.contains(['"', '\\']) {
                return Err(format!("line {at}: escapes are not supported in strings"));
            }
            Value::Str(s.to_string())
        } else if let Some(l) = val.strip_prefix('[') {
            let l = l
                .strip_suffix(']')
                .ok_or_else(|| format!("line {at}: list must end with ]"))?;
            let items = l
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| parse_int(s).ok_or_else(|| format!("line {at}: {s:?} is not an integer")))
                .collect::<Result<Vec<_>, _>>()?;
            Value::List(items)
        } else {
            Value::Int(parse_int(val).ok_or_else(|| format!("line {at}: {val:?} is not a value"))?)
        };
        let full = format!("{section}.{key}");
        if doc.insert(full.clone(), value).is_some() {
            return Err(format!("line {at}: {full} is defined twice"));
        }
    }
    Ok(doc)
}

/// `#RRGGBB` -> [r, g, b].
pub fn hex_color(s: &str) -> Result<[u8; 3], String> {
    let h = s
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| format!("{s:?} is not a #RRGGBB colour"))?;
    let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    Ok([byte(0), byte(2), byte(4)])
}

/// WCAG 2.2 relative luminance of an sRGB colour.
pub fn luminance(c: [u8; 3]) -> f64 {
    let lin = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

/// WCAG 2.2 contrast ratio (1.0 ..= 21.0).
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn int(doc: &Doc, key: &str) -> Result<i64, String> {
    match doc.get(key) {
        Some(Value::Int(v)) => Ok(*v),
        Some(_) => Err(format!("{key} must be an integer")),
        None => Err(format!("{key} is missing")),
    }
}

fn upper(s: &str) -> String {
    s.to_ascii_uppercase()
}

/// Validates the document against the schema and emits the Rust constants.
pub fn generate(doc: &Doc) -> Result<String, String> {
    // Unknown keys are errors.
    for key in doc.keys() {
        let (sec, k) = key.rsplit_once('.').unwrap_or(("", key));
        let known = match sec {
            "color.dark" | "color.light" | "color.dark_contrast" | "color.light_contrast" => {
                PALETTE_KEYS.contains(&k)
            }
            "type" => TYPE_KEYS.contains(&k),
            "space" => k == "scale",
            "radius" => RADIUS_KEYS.contains(&k),
            "motion" => MOTION_KEYS.contains(&k),
            _ => false,
        };
        if !known {
            return Err(format!("unknown token {key}"));
        }
    }
    let mut out = String::from("// Generated from design/tokens.toml by build.rs. Do not edit.\n");
    for p in PALETTES {
        let mut colors = BTreeMap::new();
        for k in PALETTE_KEYS {
            let key = format!("color.{p}.{k}");
            let v = match doc.get(&key) {
                Some(Value::Str(s)) => hex_color(s).map_err(|e| format!("{key}: {e}"))?,
                Some(_) => return Err(format!("{key} must be a \"#RRGGBB\" string")),
                None => return Err(format!("{key} is missing")),
            };
            colors.insert(*k, v);
        }
        let high: &[(&str, &str, f64)] = match p.ends_with("_contrast") {
            true => HIGH_RULES,
            false => &[],
        };
        for (fg, bg, min) in CONTRAST_RULES.iter().chain(high) {
            let r = contrast(colors[fg], colors[bg]);
            if r < *min {
                return Err(format!(
                    "color.{p}: {fg} on {bg} has contrast {r:.2}:1, needs at least {min}:1"
                ));
            }
        }
        let _ = writeln!(out, "pub const {}: Palette = Palette {{", upper(p));
        for k in PALETTE_KEYS {
            let [r, g, b] = colors[k];
            let _ = writeln!(out, "    {k}: Color::rgb({r}, {g}, {b}),");
        }
        out.push_str("};\n");
    }
    out.push_str("pub mod type_scale {\n");
    for k in TYPE_KEYS {
        let v = int(doc, &format!("type.{k}"))?;
        let ty = if k.starts_with("tracking") {
            "i32"
        } else {
            "u32"
        };
        if ty == "u32" && v <= 0 {
            return Err(format!("type.{k} must be positive"));
        }
        let _ = writeln!(out, "    pub const {}: {ty} = {v};", upper(k));
    }
    out.push_str("}\n");
    match doc.get("space.scale") {
        Some(Value::List(l)) if !l.is_empty() => {
            if l.iter().any(|&v| v < 0) || l.windows(2).any(|w| w[0] >= w[1]) {
                return Err("space.scale must be non-negative and strictly increasing".into());
            }
            let items: Vec<String> = l.iter().map(i64::to_string).collect();
            let _ = writeln!(
                out,
                "pub const SPACE: [u32; {}] = [{}];",
                l.len(),
                items.join(", ")
            );
        }
        _ => return Err("space.scale must be a non-empty integer list".into()),
    }
    for (sec, keys) in [("radius", RADIUS_KEYS), ("motion", MOTION_KEYS)] {
        let _ = writeln!(out, "pub mod {sec} {{");
        for k in keys {
            let v = int(doc, &format!("{sec}.{k}"))?;
            if v < 0 {
                return Err(format!("{sec}.{k} must not be negative"));
            }
            let _ = writeln!(out, "    pub const {}: u32 = {v};", upper(k));
        }
        out.push_str("}\n");
    }
    Ok(out)
}
