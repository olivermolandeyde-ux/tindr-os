// SPDX-License-Identifier: Apache-2.0
//! CSS parser and cascade for the ZELQA browser subset: rules with element,
//! class, id and descendant selectors; inline `style` attributes; and the
//! computed style the layout and renderer use.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use zelqa_design::Color;
use zelqa_gfx::Family;

use crate::html::Element;

/// Maximum rules in one stylesheet.
pub const MAX_RULES: usize = 256;
/// Maximum declarations across one stylesheet.
pub const MAX_DECLS: usize = 2048;
/// Maximum length of a selector.
pub const MAX_SELECTOR: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CssError {
    /// A comment or block was not closed.
    Truncated,
    /// More rules or declarations than the limits allow.
    TooMany,
    /// A selector was empty or too long.
    BadSelector,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    /// Descendant chain, outermost first; the last compound matches the element.
    pub compounds: Vec<Compound>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stylesheet {
    /// The face used where a page asks for letters without serifs, or says nothing.
    pub plain: Family,
    pub rules: Vec<Rule>,
}

impl Stylesheet {
    /// Parses a CSS stylesheet. Unknown at-rules and invalid declarations are
    /// skipped; an unterminated comment or block is an error.
    pub fn parse(input: &str) -> Result<Stylesheet, CssError> {
        // Comments may stand anywhere, also inside a selector: they go first.
        let input = &without_comments(input)?;
        let bytes = input.as_bytes();
        let mut i = 0usize;
        let mut rules = Vec::new();
        let mut decl_total = 0usize;
        while i < bytes.len() {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            if bytes[i] == b'@' {
                // Skip an at-rule up to ';' or the end of its block.
                while i < bytes.len() && bytes[i] != b';' && bytes[i] != b'{' {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'{' {
                    i = skip_block(input, i)?;
                } else {
                    i += 1;
                }
                continue;
            }
            let sel_start = i;
            while i < bytes.len() && bytes[i] != b'{' {
                i += 1;
            }
            if i >= bytes.len() {
                return Err(CssError::Truncated);
            }
            let sel_text = input[sel_start..i].trim();
            if sel_text.len() > MAX_SELECTOR {
                return Err(CssError::BadSelector);
            }
            if rules.len() >= MAX_RULES {
                return Err(CssError::TooMany);
            }
            let block_start = i + 1;
            i = skip_block(input, i)?;
            let block = &input[block_start..i - 1];
            let mut selectors = Vec::new();
            for part in sel_text.split(',') {
                if let Some(sel) = parse_selector(part.trim()) {
                    selectors.push(sel);
                }
            }
            if selectors.is_empty() {
                continue;
            }
            let mut declarations = Vec::new();
            for decl in block.split(';') {
                if let Some((name, value)) = parse_declaration(decl) {
                    decl_total += 1;
                    if decl_total > MAX_DECLS {
                        return Err(CssError::TooMany);
                    }
                    declarations.push((name, value));
                }
            }
            if !declarations.is_empty() {
                rules.push(Rule {
                    selectors,
                    declarations,
                });
            }
        }
        Ok(Stylesheet {
            plain: Family::Sans,
            rules,
        })
    }

    /// Computes the style of `element` given its ancestor chain (outermost
    /// first, excluding the element itself but including the body) and the
    /// parent's computed style.
    pub fn resolve(
        &self,
        element: &Element,
        ancestors: &[&Element],
        parent: &Style,
        viewport_px: i32,
    ) -> Style {
        let mut style = parent.clone();
        // Tag defaults override inherited values, inherited properties stay
        // unless the element sets them.
        let defaults = Style::defaults_for(&element.tag, parent);
        let tag_sets_font = matches!(element.tag.as_str(), "h1" | "h2" | "h3" | "h4" | "small");
        style.color = defaults.color.or(parent.color);
        style.font_px = if tag_sets_font {
            defaults.font_px
        } else {
            parent.font_px
        };
        style.bold = defaults.bold || parent.bold;
        style.italic = defaults.italic || parent.italic;
        style.family = match defaults.family {
            Family::Sans if parent.family == self.plain => Family::Sans,
            Family::Sans => parent.family,
            own => own,
        };
        style.align = parent.align;
        style.underline = parent.underline;
        style.display = defaults.display;
        style.margin_top = defaults.margin_top;
        style.margin_bottom = defaults.margin_bottom;
        style.margin_left = defaults.margin_left;
        style.margin_right = defaults.margin_right;
        style.padding = [0; 4];
        style.border = 0;
        style.border_color = None;
        style.background = None;
        style.width = None;
        style.height = defaults.height;
        style.background = defaults.background;
        // Said by a list for all its items.
        style.list_bullet = defaults.list_bullet && !parent.no_bullets;
        style.number = 0;
        style.pre = parent.pre || element.tag == "pre";
        // A link is underlined, also one that is a box around other things.
        if element.tag == "a" && element.attr("href").is_some() {
            style.underline = true;
        }
        // Matching rules sorted by specificity, then source order.
        type MatchedDecls<'a> = Vec<(u32, usize, &'a Vec<(String, String)>)>;
        let mut matched: MatchedDecls<'_> = Vec::new();
        for (order, rule) in self.rules.iter().enumerate() {
            let mut best: Option<u32> = None;
            for sel in &rule.selectors {
                if matches_selector(sel, element, ancestors) {
                    let spec = specificity(sel);
                    if best.is_none_or(|b| spec > b) {
                        best = Some(spec);
                    }
                }
            }
            if let Some(spec) = best {
                matched.push((spec, order, &rule.declarations));
            }
        }
        matched.sort_by_key(|(spec, order, _)| (*spec, *order));
        for (_, _, decls) in matched {
            for (name, value) in decls {
                apply_property(&mut style, name, value, viewport_px, parent);
            }
        }
        if let Some(inline) = element.attr("style") {
            for decl in inline.split(';') {
                if let Some((name, value)) = parse_declaration(decl) {
                    apply_property(&mut style, &name, &value, viewport_px, parent);
                }
            }
        }
        if style.family == Family::Sans {
            style.family = self.plain;
        }
        style
    }
}

fn skip_block(input: &str, open: usize) -> Result<usize, CssError> {
    let bytes = input.as_bytes();
    let mut depth = 0i32;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(i + 1);
                }
            }
            b'"' | b'\'' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err(CssError::Truncated);
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err(CssError::Truncated)
}

fn parse_declaration(text: &str) -> Option<(String, String)> {
    let (name, value) = text.split_once(':')?;
    let name = name.trim().to_ascii_lowercase();
    let value = value.trim();
    if name.is_empty() || value.is_empty() || name.len() > 32 || value.len() > 128 {
        return None;
    }
    Some((name, value.to_string()))
}

pub fn parse_selector(text: &str) -> Option<Selector> {
    if text.is_empty() || text.len() > MAX_SELECTOR {
        return None;
    }
    let mut compounds = Vec::new();
    for part in text.split_whitespace() {
        let mut c = Compound::default();
        let mut rest = part;
        // Tag name first, if any.
        let split = rest.find(['.', '#']).unwrap_or(rest.len());
        if split > 0 {
            let tag = rest[..split].to_ascii_lowercase();
            if tag == "*" {
                // Universal selector: no tag constraint.
            } else if tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                c.tag = Some(tag);
            } else {
                return None;
            }
            rest = &rest[split..];
        }
        while !rest.is_empty() {
            let marker = rest.as_bytes()[0];
            if marker != b'.' && marker != b'#' {
                return None;
            }
            let tail = &rest[1..];
            let end = tail.find(['.', '#']).unwrap_or(tail.len());
            if end == 0 {
                return None;
            }
            let name = &tail[..end];
            if !name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
            {
                return None;
            }
            if marker == b'.' {
                c.classes.push(name.to_string());
            } else {
                if c.id.is_some() {
                    return None;
                }
                c.id = Some(name.to_string());
            }
            rest = &tail[end..];
        }
        if c.tag.is_none() && c.id.is_none() && c.classes.is_empty() {
            return None;
        }
        compounds.push(c);
    }
    if compounds.is_empty() {
        None
    } else {
        Some(Selector { compounds })
    }
}

fn compound_matches(c: &Compound, el: &Element) -> bool {
    if let Some(tag) = &c.tag
        && el.tag != *tag
    {
        return false;
    }
    if let Some(id) = &c.id
        && el.attr("id") != Some(id.as_str())
    {
        return false;
    }
    for class in &c.classes {
        if !el.has_class(class) {
            return false;
        }
    }
    true
}

/// Matches `selector` against `element`, walking up `ancestors` for descendant
/// compounds.
pub fn matches_selector(selector: &Selector, element: &Element, ancestors: &[&Element]) -> bool {
    let Some(last) = selector.compounds.last() else {
        return false;
    };
    if !compound_matches(last, element) {
        return false;
    }
    if selector.compounds.len() == 1 {
        return true;
    }
    let mut need = selector.compounds.len() - 1;
    for anc in ancestors.iter().rev() {
        if need == 0 {
            break;
        }
        if compound_matches(&selector.compounds[need - 1], anc) {
            need -= 1;
        }
    }
    need == 0
}

pub fn specificity(sel: &Selector) -> u32 {
    let mut ids = 0u32;
    let mut classes = 0u32;
    let mut tags = 0u32;
    for c in &sel.compounds {
        if c.id.is_some() {
            ids += 1;
        }
        classes += c.classes.len() as u32;
        if c.tag.is_some() {
            tags += 1;
        }
    }
    ids * 10_000 + classes * 100 + tags
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    Inline,
    None,
}

/// Computed style of one element. Lengths are in CSS pixels at scale 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    pub color: Option<Color>,
    pub background: Option<Color>,
    pub font_px: u32,
    pub bold: bool,
    pub italic: bool,
    pub family: Family,
    pub align: Align,
    pub underline: bool,
    pub display: Display,
    pub margin_top: i32,
    pub margin_bottom: i32,
    pub margin_left: i32,
    pub margin_right: i32,
    /// Top, right, bottom, left.
    pub padding: [i32; 4],
    pub border: i32,
    pub border_color: Option<Color>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub list_bullet: bool,
    /// The page wants no signs before the items of its lists here.
    pub no_bullets: bool,
    /// The number of an item of an ordered list; 0 for any other element.
    pub number: u32,
    /// Inside `<pre>`: spaces and line breaks stand as they are written.
    pub pre: bool,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            color: None,
            background: None,
            font_px: 16,
            bold: false,
            italic: false,
            family: Family::Sans,
            align: Align::Left,
            underline: false,
            display: Display::Inline,
            margin_top: 0,
            margin_bottom: 0,
            margin_left: 0,
            margin_right: 0,
            padding: [0; 4],
            border: 0,
            border_color: None,
            width: None,
            height: None,
            list_bullet: false,
            no_bullets: false,
            number: 0,
            pre: false,
        }
    }
}

impl Style {
    /// Element defaults without inherited properties.
    pub fn defaults_for(tag: &str, _parent: &Style) -> Style {
        let mut s = Style {
            display: Display::Inline,
            ..Style::default()
        };
        match tag {
            "html" | "body" | "div" | "section" | "article" | "header" | "footer" | "nav"
            | "main" | "ul" | "ol" | "form" | "p" | "h1" | "h2" | "h3" | "h4" | "blockquote"
            | "pre" => s.display = Display::Block,
            "script" | "style" | "head" | "meta" | "link" | "title" => s.display = Display::None,
            "table" | "tr" => s.display = Display::Block,
            "h5" | "h6" | "aside" | "dl" | "dt" | "dd" | "figure" | "figcaption" | "hr"
            | "details" | "summary" | "address" | "caption" | "center" | "fieldset" | "legend"
            | "menu" | "thead" | "tbody" | "tfoot" => s.display = Display::Block,
            _ => {}
        }
        match tag {
            "h1" => {
                s.font_px = 34;
                s.bold = true;
                s.margin_top = 10;
                s.margin_bottom = 8;
            }
            "h2" => {
                s.font_px = 26;
                s.bold = true;
                s.margin_top = 10;
                s.margin_bottom = 6;
            }
            "h3" => {
                s.font_px = 20;
                s.bold = true;
                s.margin_top = 8;
                s.margin_bottom = 4;
            }
            "h5" | "h6" => s.bold = true,
            "dd" => {
                s.margin_left = 22;
                s.margin_bottom = 4;
            }
            // A line across the page.
            "hr" => {
                s.margin_top = 8;
                s.margin_bottom = 8;
                s.height = Some(1);
                s.background = Some(Color::rgb(190, 190, 190));
            }
            "h4" => {
                s.font_px = 17;
                s.bold = true;
                s.margin_top = 6;
                s.margin_bottom = 3;
            }
            "p" => {
                s.margin_top = 0;
                s.margin_bottom = 10;
            }
            "ul" | "ol" => {
                s.margin_top = 4;
                s.margin_bottom = 8;
                s.margin_left = 22;
            }
            "li" => {
                s.display = Display::Block;
                s.list_bullet = true;
                s.margin_bottom = 3;
            }
            "strong" | "b" => s.bold = true,
            "em" | "i" | "cite" => s.italic = true,
            "code" | "pre" | "kbd" | "samp" | "tt" => s.family = Family::Mono,
            "small" => s.font_px = 12,
            "blockquote" => {
                s.margin_left = 16;
                s.margin_right = 16;
                s.margin_top = 6;
                s.margin_bottom = 10;
            }
            "button" | "input" => {
                s.display = Display::Inline;
            }
            _ => {}
        }
        s
    }
}

/// The sheet with each comment made a space. What looks like one inside quotes stays.
fn without_comments(input: &str) -> Result<String, CssError> {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    // Where the part not yet copied begins; always at an ASCII byte or the very start.
    let (mut from, mut i, mut quote) = (0, 0, None);
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if matches!(b, b'"' | b'\'') => quote = Some(b),
            None if bytes[i..].starts_with(b"/*") => {
                let end = bytes[i + 2..].windows(2).position(|w| w == b"*/");
                let end = end.ok_or(CssError::Truncated)?;
                out.push_str(&input[from..i]);
                out.push(' ');
                i += 2 + end + 2;
                from = i;
                continue;
            }
            None => {}
        }
        i += 1;
    }
    out.push_str(&input[from..]);
    Ok(out)
}

fn parse_length(text: &str, viewport_px: i32) -> Option<i32> {
    let t = text.trim();
    if t == "0" {
        return Some(0);
    }
    if let Some(num) = t.strip_suffix("px") {
        return num.trim().parse::<i32>().ok().map(|v| v.clamp(0, 4096));
    }
    if let Some(num) = t.strip_suffix('%') {
        return num
            .trim()
            .parse::<i32>()
            .ok()
            .map(|v| (v.clamp(0, 100) * viewport_px / 100).clamp(0, 4096));
    }
    None
}

fn parse_shorthand(value: &str, viewport_px: i32, out: &mut [i32; 4]) -> bool {
    let parts: Vec<&str> = value.split_whitespace().collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    let mut vals = [0i32; 4];
    for (i, part) in parts.iter().enumerate() {
        let Some(v) = parse_length(part, viewport_px) else {
            return false;
        };
        vals[i] = v;
    }
    *out = match parts.len() {
        1 => [vals[0]; 4],
        2 => [vals[0], vals[1], vals[0], vals[1]],
        3 => [vals[0], vals[1], vals[2], vals[1]],
        _ => vals,
    };
    true
}

/// Parses a subset of CSS colours: `#rgb`, `#rrggbb`, named colours and
/// `rgb(r,g,b)`.
pub fn parse_color(text: &str) -> Option<Color> {
    let t = text.trim().to_ascii_lowercase();
    if let Some(hex) = t.strip_prefix('#') {
        let digits: Vec<u8> = hex.bytes().collect();
        let h = |b: u8| -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                _ => None,
            }
        };
        if digits.len() == 3 {
            let r = h(digits[0])?;
            let g = h(digits[1])?;
            let b = h(digits[2])?;
            return Some(Color::rgb(r * 17, g * 17, b * 17));
        }
        if digits.len() == 6 {
            let r = h(digits[0])? * 16 + h(digits[1])?;
            let g = h(digits[2])? * 16 + h(digits[3])?;
            let b = h(digits[4])? * 16 + h(digits[5])?;
            return Some(Color::rgb(r, g, b));
        }
        return None;
    }
    if let Some(inner) = t.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').collect();
        if parts.len() != 3 {
            return None;
        }
        let r = parts[0].trim().parse::<u8>().ok()?;
        let g = parts[1].trim().parse::<u8>().ok()?;
        let b = parts[2].trim().parse::<u8>().ok()?;
        return Some(Color::rgb(r, g, b));
    }
    let color = match t.as_str() {
        "white" => Color::rgb(255, 255, 255),
        "black" => Color::rgb(0, 0, 0),
        "red" => Color::rgb(220, 50, 50),
        "green" => Color::rgb(40, 150, 80),
        "blue" => Color::rgb(50, 90, 220),
        "navy" => Color::rgb(20, 35, 80),
        "teal" => Color::rgb(20, 130, 130),
        "gray" | "grey" => Color::rgb(128, 128, 128),
        "darkgray" => Color::rgb(70, 70, 70),
        "lightgray" => Color::rgb(220, 220, 220),
        "yellow" => Color::rgb(240, 210, 60),
        "orange" => Color::rgb(230, 140, 40),
        "purple" => Color::rgb(120, 70, 170),
        _ => return None,
    };
    Some(color)
}

fn apply_property(style: &mut Style, name: &str, value: &str, viewport_px: i32, parent: &Style) {
    let value = value.trim();
    match name {
        "color" => {
            if let Some(c) = parse_color(value) {
                style.color = Some(c);
            }
        }
        "background" | "background-color" => {
            if value != "transparent" {
                style.background = parse_color(value);
            }
        }
        "font-size" => {
            if let Some(px) = parse_length(value, viewport_px) {
                style.font_px = (px as u32).clamp(10, 96);
            } else if let Some(em) = value.strip_suffix("em")
                && let Ok(v) = em.trim().parse::<i32>()
            {
                style.font_px = (parent.font_px as i32).saturating_mul(v).clamp(10, 96) as u32;
            }
        }
        "font-weight" => {
            if value == "bold" || value.parse::<u32>().is_ok_and(|v| v >= 600) {
                style.bold = true;
            } else if value == "normal" || value.parse::<u32>().is_ok_and(|v| v < 600) {
                style.bold = false;
            }
        }
        "font-family" => {
            // The first name in the list that says what kind of letters it wants.
            if let Some(family) = value.split(',').find_map(family_named) {
                style.family = family;
            }
        }
        "font-style" => {
            style.italic = matches!(value, "italic" | "oblique");
        }
        "text-align" => {
            style.align = match value {
                "center" => Align::Center,
                "right" => Align::Right,
                _ => Align::Left,
            };
        }
        "text-decoration" => {
            style.underline = value.contains("underline");
        }
        "display" => {
            style.display = match value {
                "none" => Display::None,
                "block" | "flex" => Display::Block,
                "inline" | "inline-block" => Display::Inline,
                _ => style.display,
            };
        }
        "margin" => {
            let mut m = [0; 4];
            if parse_shorthand(value, viewport_px, &mut m) {
                style.margin_top = m[0];
                style.margin_right = m[1];
                style.margin_bottom = m[2];
                style.margin_left = m[3];
            }
        }
        "margin-top" | "margin-bottom" | "margin-left" | "margin-right" => {
            if let Some(v) = parse_length(value, viewport_px) {
                match name {
                    "margin-top" => style.margin_top = v,
                    "margin-bottom" => style.margin_bottom = v,
                    "margin-left" => style.margin_left = v,
                    _ => style.margin_right = v,
                }
            }
        }
        "padding" => {
            let mut p = [0; 4];
            if parse_shorthand(value, viewport_px, &mut p) {
                style.padding = p;
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            if let Some(v) = parse_length(value, viewport_px) {
                let slot = match name {
                    "padding-top" => 0,
                    "padding-right" => 1,
                    "padding-bottom" => 2,
                    _ => 3,
                };
                style.padding[slot] = v;
            }
        }
        "border" => {
            // `1px solid #ccc` or `none`
            if value == "none" || value == "0" {
                style.border = 0;
            } else {
                let mut width = 1;
                let mut color = None;
                for part in value.split_whitespace() {
                    if let Some(w) = parse_length(part, viewport_px) {
                        width = w;
                    } else if let Some(c) = parse_color(part) {
                        color = Some(c);
                    }
                }
                style.border = width.clamp(0, 16);
                style.border_color = color;
            }
        }
        "border-color" => {
            if let Some(c) = parse_color(value) {
                style.border_color = Some(c);
            }
        }
        "border-radius" => {}
        "width" => {
            style.width = parse_length(value, viewport_px);
        }
        "height" => {
            style.height = parse_length(value, viewport_px);
        }
        "list-style" | "list-style-type" if value.starts_with("none") => {
            style.list_bullet = false;
            style.no_bullets = true;
        }
        _ => {}
    }
}

/// The family a page means by `name`: one of the names every browser knows, or a well-known
/// typeface of that kind.
fn family_named(name: &str) -> Option<Family> {
    let name = name.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
    Some(match name.as_str() {
        "sans-serif" | "system-ui" | "ui-sans-serif" | "ui-rounded" | "arial" | "helvetica"
        | "helvetica neue" | "verdana" | "tahoma" | "segoe ui" | "roboto" | "inter"
        | "open sans" | "fjord sans" => Family::Sans,
        "serif" | "ui-serif" | "times" | "times new roman" | "georgia" | "garamond"
        | "palatino" | "cambria" | "source serif 4" => Family::Serif,
        "monospace" | "ui-monospace" | "courier" | "courier new" | "consolas" | "menlo"
        | "monaco" | "jetbrains mono" => Family::Mono,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html;
    use alloc::vec;

    fn element(html_text: &str) -> html::Document {
        html::parse(html_text).unwrap()
    }

    #[test]
    fn parses_rules_selectors_and_colors() {
        let sheet = Stylesheet::parse(
            "/* comment */ h1, .lead { color: #f0a; margin: 2px 4px; font-weight: bold }\n\
             #main p { background-color: rgb(10, 20, 30); padding: 1px 2px 3px 4px }\n\
             @media x { p { color: red } }",
        )
        .unwrap();
        assert_eq!(sheet.rules.len(), 2);
        assert_eq!(sheet.rules[0].selectors.len(), 2);
        assert_eq!(parse_color("#f0a"), Some(Color::rgb(255, 0, 170)));
        assert_eq!(parse_color("rgb(10, 20, 30)"), Some(Color::rgb(10, 20, 30)));
        assert_eq!(parse_color("notacolor"), None);
        assert_eq!(
            sheet.rules[0].declarations[1],
            ("margin".to_string(), "2px 4px".to_string())
        );
    }

    #[test]
    fn cascade_uses_specificity_and_inline_style() {
        let doc =
            element("<body id=\"main\"><p class=\"lead\" style=\"color: red\">Hei</p></body>");
        let body = doc.body().unwrap();
        let p = body.find_tag("p").unwrap();
        let sheet = Stylesheet::parse(
            "p { color: #111; font-size: 18px } .lead { color: #222 } #main p { color: #333; margin-bottom: 20px }",
        )
        .unwrap();
        let parent = Style::defaults_for("body", &Style::default());
        let body_style = sheet.resolve(
            body,
            &doc.root
                .children
                .iter()
                .filter_map(|n| match n {
                    html::Node::Element(e) => Some(e),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            &parent,
            800,
        );
        let p_style = sheet.resolve(p, &[body], &body_style, 800);
        // Inline style wins over all selectors.
        assert_eq!(p_style.color, Some(Color::rgb(220, 50, 50)));
        // #main p (specificity) beats p.
        assert_eq!(p_style.margin_bottom, 20);
        assert_eq!(p_style.font_px, 18);
    }

    #[test]
    fn descendant_selector_needs_an_ancestor() {
        let sel = parse_selector("article .card p").unwrap();
        let doc = element("<article><div class=\"card\"><p>x</p></div></article>");
        let article = doc.root.find_tag("article").unwrap();
        let div = article.find_tag("div").unwrap();
        let p = div.find_tag("p").unwrap();
        assert!(matches_selector(&sel, p, &[article, div]));
        assert!(!matches_selector(&sel, p, &[div]));
    }

    #[test]
    fn rejects_broken_css_and_fuzzes() {
        assert_eq!(
            Stylesheet::parse("p { color: red"),
            Err(CssError::Truncated)
        );
        assert_eq!(
            Stylesheet::parse("/* aldri slutt"),
            Err(CssError::Truncated)
        );
        assert!(Stylesheet::parse("p { color: red } .x { margin: nope }").is_ok());
        let src = "body p, .lead { color: #333; margin: 4px 2px; font-size: 14px }\n#x { border: 1px solid gray; display:block }";
        let sheet = Stylesheet::parse(src).unwrap();
        let mut state = 0x9e37_79b9u32;
        let alphabet = b"{}:;.,#p @/*\"'0123456789pxemred\n\t";
        for _ in 0..600 {
            let mut s = String::new();
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = (state >> 16) as usize % 100;
            for _ in 0..len {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push(char::from(
                    alphabet[(state >> 16) as usize % alphabet.len()],
                ));
            }
            let _ = Stylesheet::parse(&s);
            if let Ok(sheet) = Stylesheet::parse(&s) {
                let _ = sheet.resolve(
                    &Element {
                        key: 0,
                        tag: "p".to_string(),
                        attrs: vec![("class".to_string(), "lead".to_string())],
                        children: Vec::new(),
                    },
                    &[],
                    &Style::default(),
                    800,
                );
            }
        }
        let _ = sheet;
    }

    #[test]
    fn strong_inside_lead_inherits_size_and_gets_bold() {
        let sheet =
            Stylesheet::parse(".lead { font-size: 18px } b { font-weight: normal }").unwrap();
        let lead = Element {
            key: 0,
            tag: "p".to_string(),
            attrs: vec![("class".to_string(), "lead".to_string())],
            children: Vec::new(),
        };
        let parent = sheet.resolve(&lead, &[], &Style::default(), 800);
        assert_eq!(parent.font_px, 18);
        let strong = Element {
            key: 0,
            tag: "strong".to_string(),
            attrs: Vec::new(),
            children: Vec::new(),
        };
        let child = sheet.resolve(&strong, &[&lead], &parent, 800);
        assert_eq!(child.font_px, 18);
        assert!(child.bold);
        let em = Element {
            key: 0,
            tag: "em".to_string(),
            attrs: Vec::new(),
            children: Vec::new(),
        };
        let italic = sheet.resolve(&em, &[&lead], &parent, 800);
        assert_eq!(italic.font_px, 18);
        assert!(italic.italic);
    }

    #[test]
    fn pages_choose_the_kind_of_letters() {
        let font = |css: &str, html: &str, tag: &str| {
            let doc = crate::html::parse(html).unwrap();
            let sheet = Stylesheet::parse(css).unwrap();
            let children = &doc.body().unwrap().children;
            let el = children
                .iter()
                .find_map(|n| match n {
                    crate::html::Node::Element(e) if e.tag == tag => Some(e),
                    _ => None,
                })
                .unwrap();
            sheet.resolve(el, &[], &Style::default(), 800).family
        };
        let p = "<body><p>a</p><code>b</code></body>";
        assert_eq!(font("", p, "p"), Family::Sans);
        assert_eq!(font("", p, "code"), Family::Mono);
        assert_eq!(
            font("p { font-family: Georgia, serif }", p, "p"),
            Family::Serif
        );
        assert_eq!(
            font("p { font-family: 'Ukjent', monospace }", p, "p"),
            Family::Mono
        );
        assert_eq!(font("p { font-family: Ukjent }", p, "p"), Family::Sans);
        assert_eq!(
            font("code { font-family: sans-serif }", p, "code"),
            Family::Sans
        );
    }

    #[test]
    fn letters_of_any_kind_never_stop_the_reading_of_a_sheet() {
        let sheet =
            ".rød { color: red } p { font-family: Blåbær, serif } a /* å */ { color: blue }";
        assert_eq!(Stylesheet::parse(sheet).map(|s| s.rules.len()), Ok(3));
        let alphabet: Vec<char> = "{}();:,.#@/*\"' \nabpcoløræå€-0123!>[]=".chars().collect();
        let mut state = 0x51f1_5eedu32;
        for _ in 0..20_000 {
            let mut text = alloc::string::String::new();
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            for _ in 0..(state >> 16) % 60 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                text.push(alphabet[(state >> 16) as usize % alphabet.len()]);
            }
            let _ = Stylesheet::parse(&text);
        }
    }
}
