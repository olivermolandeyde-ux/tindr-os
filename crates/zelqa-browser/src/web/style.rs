// SPDX-License-Identifier: Apache-2.0
//! What a page's scripts are told when they ask how an element looks: each property as the
//! standard writes it (CSSOM, "resolved values"). What the engine itself goes by comes from
//! the element's look; the rest is what the page said, or what holds when nobody has.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use super::boxes::Maker;
use super::dom::Dom;
use super::fields::Fields;
use super::letters::Fonts;
use super::look::{
    Align, Display, Fit, Hang, Letters, Line, LineHeight, Look, Position, Side, Track, Window,
};
use super::moves::Moves;
use super::pictures::Pictures;
use super::sheet::{Beside, Sheets, declarations};
use super::value::{Ink, Len, filled};
use crate::html::Element;
use crate::layout::Stroke;

/// How an element looks, for those who ask of one property at a time.
#[derive(Debug)]
pub struct Styled {
    pub look: Rc<Look>,
    /// All that was said of it, the last word on each, and what of that is handed down
    /// from those around it.
    said: BTreeMap<String, String>,
}

/// Properties that are handed down and that the engine does nothing with.
const HANDED: &[&str] = &[
    "accent-color",
    "border-collapse",
    "caret-color",
    "color-scheme",
    "cursor",
    "direction",
    "empty-cells",
    "font-feature-settings",
    "font-kerning",
    "font-language-override",
    "font-optical-sizing",
    "font-palette",
    "font-size-adjust",
    "font-stretch",
    "font-synthesis",
    "font-synthesis-small-caps",
    "font-synthesis-style",
    "font-synthesis-weight",
    "font-variant",
    "font-variant-alternates",
    "font-variant-caps",
    "font-variant-east-asian",
    "font-variant-emoji",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variant-position",
    "font-variation-settings",
    "font-width",
    "forced-color-adjust",
    "hanging-punctuation",
    "hyphenate-character",
    "hyphenate-limit-chars",
    "hyphens",
    "image-orientation",
    "image-rendering",
    "interactivity",
    "line-break",
    "list-style-image",
    "list-style-position",
    "list-style-type",
    "math-depth",
    "math-shift",
    "math-style",
    "orphans",
    "overflow-wrap",
    "pointer-events",
    "print-color-adjust",
    "quotes",
    "ruby-align",
    "ruby-position",
    "scrollbar-color",
    "speak",
    "speak-as",
    "tab-size",
    "text-align",
    "text-align-all",
    "text-align-last",
    "text-anchor",
    "text-autospace",
    "text-box-edge",
    "text-combine-upright",
    "text-emphasis-color",
    "text-emphasis-position",
    "text-emphasis-style",
    "text-indent",
    "text-justify",
    "text-orientation",
    "text-rendering",
    "text-shadow",
    "text-size-adjust",
    "text-spacing-trim",
    "text-transform",
    "text-underline-offset",
    "text-underline-position",
    "text-wrap-mode",
    "text-wrap-style",
    "user-select",
    "visibility",
    "white-space",
    "white-space-collapse",
    "widows",
    "word-break",
    "word-spacing",
    "word-wrap",
    "writing-mode",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-opacity",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-miterlimit",
    "clip-rule",
    "marker-start",
    "marker-mid",
    "marker-end",
    "paint-order",
    "shape-rendering",
    "color-interpolation",
];

/// What holds of a property when nobody has said anything, for those the look knows
/// nothing of.
const FIRST: &[(&str, &str)] = &[
    ("accent-color", "auto"),
    ("alignment-baseline", "baseline"),
    ("animation-composition", "replace"),
    ("animation-delay", "0s"),
    ("animation-direction", "normal"),
    ("animation-duration", "0s"),
    ("animation-fill-mode", "none"),
    ("animation-iteration-count", "1"),
    ("animation-name", "none"),
    ("animation-play-state", "running"),
    ("animation-range-end", "normal"),
    ("animation-range-start", "normal"),
    ("animation-timeline", "auto"),
    ("animation-timing-function", "ease"),
    ("appearance", "none"),
    ("aspect-ratio", "auto"),
    ("backdrop-filter", "none"),
    ("backface-visibility", "visible"),
    ("background-attachment", "scroll"),
    ("background-blend-mode", "normal"),
    ("background-clip", "border-box"),
    ("background-image", "none"),
    ("background-origin", "padding-box"),
    ("background-position", "0% 0%"),
    ("background-position-x", "0%"),
    ("background-position-y", "0%"),
    ("background-repeat", "repeat"),
    ("background-size", "auto"),
    ("baseline-shift", "0px"),
    ("border-collapse", "separate"),
    ("border-image-outset", "0"),
    ("border-image-repeat", "stretch"),
    ("border-image-slice", "100%"),
    ("border-image-source", "none"),
    ("border-image-width", "1"),
    ("box-decoration-break", "slice"),
    ("box-shadow", "none"),
    ("break-after", "auto"),
    ("break-before", "auto"),
    ("break-inside", "auto"),
    ("caption-side", "top"),
    ("caret-shape", "auto"),
    ("clip", "auto"),
    ("clip-path", "none"),
    ("clip-rule", "nonzero"),
    ("color-interpolation", "srgb"),
    ("color-scheme", "normal"),
    ("column-count", "auto"),
    ("column-fill", "balance"),
    ("column-rule-style", "none"),
    ("column-rule-width", "0px"),
    ("column-span", "none"),
    ("column-width", "auto"),
    ("contain", "none"),
    ("contain-intrinsic-height", "none"),
    ("contain-intrinsic-width", "none"),
    ("container-name", "none"),
    ("container-type", "normal"),
    ("content", "normal"),
    ("content-visibility", "visible"),
    ("counter-increment", "none"),
    ("counter-reset", "none"),
    ("counter-set", "none"),
    ("cursor", "auto"),
    ("direction", "ltr"),
    ("dominant-baseline", "auto"),
    ("empty-cells", "show"),
    ("field-sizing", "fixed"),
    ("fill", "rgb(0, 0, 0)"),
    ("fill-opacity", "1"),
    ("fill-rule", "nonzero"),
    ("filter", "none"),
    ("flood-color", "rgb(0, 0, 0)"),
    ("flood-opacity", "1"),
    ("font-feature-settings", "normal"),
    ("font-kerning", "auto"),
    ("font-language-override", "normal"),
    ("font-optical-sizing", "auto"),
    ("font-palette", "normal"),
    ("font-size-adjust", "none"),
    ("font-stretch", "100%"),
    ("font-width", "100%"),
    ("font-synthesis-small-caps", "auto"),
    ("font-synthesis-style", "auto"),
    ("font-synthesis-weight", "auto"),
    ("font-synthesis", "weight style small-caps"),
    ("font-variant", "normal"),
    ("font-variant-alternates", "normal"),
    ("font-variant-caps", "normal"),
    ("font-variant-east-asian", "normal"),
    ("font-variant-emoji", "normal"),
    ("font-variant-ligatures", "normal"),
    ("font-variant-numeric", "normal"),
    ("font-variant-position", "normal"),
    ("font-variation-settings", "normal"),
    ("forced-color-adjust", "auto"),
    ("hanging-punctuation", "none"),
    ("hyphenate-character", "auto"),
    ("hyphenate-limit-chars", "auto"),
    ("hyphens", "manual"),
    ("image-orientation", "from-image"),
    ("image-rendering", "auto"),
    ("initial-letter", "normal"),
    ("interactivity", "auto"),
    ("isolation", "auto"),
    ("line-break", "auto"),
    ("line-clamp", "none"),
    ("list-style-image", "none"),
    ("marker-end", "none"),
    ("marker-mid", "none"),
    ("marker-start", "none"),
    ("mask", "none"),
    ("mask-clip", "border-box"),
    ("mask-composite", "add"),
    ("mask-image", "none"),
    ("mask-mode", "match-source"),
    ("mask-origin", "border-box"),
    ("mask-position", "0% 0%"),
    ("mask-repeat", "repeat"),
    ("mask-size", "auto"),
    ("mask-type", "luminance"),
    ("math-depth", "0"),
    ("math-shift", "normal"),
    ("math-style", "normal"),
    ("mix-blend-mode", "normal"),
    ("object-position", "50% 50%"),
    ("offset-anchor", "auto"),
    ("offset-distance", "0px"),
    ("offset-path", "none"),
    ("offset-position", "normal"),
    ("offset-rotate", "auto"),
    ("orphans", "2"),
    ("overflow-anchor", "auto"),
    ("overflow-clip-margin", "0px"),
    ("overflow-wrap", "normal"),
    ("overlay", "none"),
    ("overscroll-behavior", "auto"),
    ("overscroll-behavior-x", "auto"),
    ("overscroll-behavior-y", "auto"),
    ("page", "auto"),
    ("paint-order", "normal"),
    ("perspective", "none"),
    ("pointer-events", "auto"),
    ("position-anchor", "auto"),
    ("position-area", "none"),
    ("position-try-fallbacks", "none"),
    ("position-try-order", "normal"),
    ("position-visibility", "anchors-visible"),
    ("print-color-adjust", "economy"),
    ("quotes", "auto"),
    ("resize", "none"),
    ("rotate", "none"),
    ("ruby-align", "space-around"),
    ("ruby-position", "over"),
    ("scale", "none"),
    ("scroll-behavior", "auto"),
    ("scroll-margin-top", "0px"),
    ("scroll-margin-right", "0px"),
    ("scroll-margin-bottom", "0px"),
    ("scroll-margin-left", "0px"),
    ("scroll-padding-top", "auto"),
    ("scroll-padding-right", "auto"),
    ("scroll-padding-bottom", "auto"),
    ("scroll-padding-left", "auto"),
    ("scroll-snap-align", "none"),
    ("scroll-snap-stop", "normal"),
    ("scroll-snap-type", "none"),
    ("scrollbar-color", "auto"),
    ("scrollbar-gutter", "auto"),
    ("scrollbar-width", "auto"),
    ("shape-image-threshold", "0"),
    ("shape-margin", "0px"),
    ("shape-outside", "none"),
    ("shape-rendering", "auto"),
    ("stop-color", "rgb(0, 0, 0)"),
    ("stop-opacity", "1"),
    ("stroke", "none"),
    ("stroke-dasharray", "none"),
    ("stroke-dashoffset", "0px"),
    ("stroke-linecap", "butt"),
    ("stroke-linejoin", "miter"),
    ("stroke-miterlimit", "4"),
    ("stroke-opacity", "1"),
    ("stroke-width", "1px"),
    ("tab-size", "8"),
    ("table-layout", "auto"),
    ("text-align-last", "auto"),
    ("text-anchor", "start"),
    ("text-autospace", "no-autospace"),
    ("text-box-edge", "auto"),
    ("text-box-trim", "none"),
    ("text-combine-upright", "none"),
    ("text-decoration-skip-ink", "auto"),
    ("text-decoration-style", "solid"),
    ("text-decoration-thickness", "auto"),
    ("text-emphasis-position", "over"),
    ("text-emphasis-style", "none"),
    ("text-justify", "auto"),
    ("text-orientation", "mixed"),
    ("text-overflow", "clip"),
    ("text-rendering", "auto"),
    ("text-size-adjust", "auto"),
    ("text-spacing-trim", "normal"),
    ("text-underline-offset", "auto"),
    ("text-underline-position", "auto"),
    ("text-wrap-style", "auto"),
    ("touch-action", "auto"),
    ("transform", "none"),
    ("transform-box", "view-box"),
    ("transform-style", "flat"),
    ("transition-behavior", "normal"),
    ("transition-delay", "0s"),
    ("transition-duration", "0s"),
    ("transition-property", "all"),
    ("transition-timing-function", "ease"),
    ("translate", "none"),
    ("unicode-bidi", "normal"),
    ("user-select", "auto"),
    ("vector-effect", "none"),
    ("view-transition-class", "none"),
    ("view-transition-name", "none"),
    ("widows", "2"),
    ("will-change", "auto"),
    ("word-break", "normal"),
    ("word-spacing", "0px"),
    ("writing-mode", "horizontal-tb"),
    ("zoom", "1"),
];

/// The names of all properties that have a value of their own, in the order of letters.
pub fn names() -> Vec<&'static str> {
    let mut all: Vec<&str> = FIRST
        .iter()
        .map(|f| f.0)
        .chain(OWN.iter().copied())
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Those that [`Styled::own`] answers for.
const OWN: &[&str] = &[
    "align-content",
    "align-items",
    "align-self",
    "background-color",
    "border-bottom-color",
    "border-bottom-left-radius",
    "border-bottom-right-radius",
    "border-bottom-style",
    "border-bottom-width",
    "border-left-color",
    "border-left-style",
    "border-left-width",
    "border-right-color",
    "border-right-style",
    "border-right-width",
    "border-spacing",
    "border-top-color",
    "border-top-left-radius",
    "border-top-right-radius",
    "border-top-style",
    "border-top-width",
    "bottom",
    "box-sizing",
    "caret-color",
    "clear",
    "color",
    "column-gap",
    "column-rule-color",
    "display",
    "flex-basis",
    "flex-direction",
    "flex-grow",
    "flex-shrink",
    "flex-wrap",
    "float",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "grid-auto-columns",
    "grid-auto-flow",
    "grid-auto-rows",
    "grid-column-end",
    "grid-column-start",
    "grid-row-end",
    "grid-row-start",
    "grid-template-areas",
    "grid-template-columns",
    "grid-template-rows",
    "height",
    "justify-content",
    "justify-items",
    "justify-self",
    "left",
    "letter-spacing",
    "line-height",
    "list-style-position",
    "list-style-type",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "max-height",
    "max-width",
    "min-height",
    "min-width",
    "object-fit",
    "opacity",
    "order",
    "outline-color",
    "outline-offset",
    "outline-style",
    "outline-width",
    "overflow-x",
    "overflow-y",
    "padding-bottom",
    "padding-left",
    "padding-right",
    "padding-top",
    "position",
    "right",
    "row-gap",
    "text-align",
    "text-decoration-color",
    "text-decoration-line",
    "text-emphasis-color",
    "text-indent",
    "text-shadow",
    "text-transform",
    "text-wrap-mode",
    "top",
    "transform-origin",
    "perspective-origin",
    "vertical-align",
    "visibility",
    "white-space-collapse",
    "width",
    "z-index",
];

/// What a property is where nobody says anything of it.
pub(super) fn first_of(name: &str) -> Option<&'static str> {
    match name {
        "opacity" => Some("1"),
        "transform" | "translate" | "rotate" | "scale" | "box-shadow" | "text-shadow" => {
            Some("none")
        }
        "background-color" => Some("transparent"),
        "visibility" => Some("visible"),
        "letter-spacing" => Some("0px"),
        "border-radius" | "margin" | "padding" => Some("0px"),
        _ if name.starts_with("margin-") || name.starts_with("padding-") => Some("0px"),
        _ => FIRST.iter().find(|f| f.0 == name).map(|f| f.1),
    }
}

/// As many digits as there is something to say with, and no more than six.
pub fn number(v: f32) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    let whole = format!("{}", v.abs() as u64).len();
    let mut out = format!("{v:.*}", 6usize.saturating_sub(whole));
    if out.contains('.') {
        let kept = out.trim_end_matches('0').trim_end_matches('.').len();
        out.truncate(kept);
    }
    if out == "-0" { "0".to_string() } else { out }
}

pub fn px(v: f32) -> String {
    number(v) + "px"
}

/// The tracks of a grid, as they came to be.
pub fn came_to(tracks: &[i32]) -> String {
    let each = tracks
        .iter()
        .map(|v| px(*v as f32 / super::value::PARTS as f32));
    each.collect::<Vec<_>>().join(" ")
}

pub fn colour(ink: Ink) -> String {
    let Ink { r, g, b, a } = ink;
    if a == 255 {
        return format!("rgb({r}, {g}, {b})");
    }
    // The shortest that comes to the same.
    let part = f32::from(a) / 255.0;
    let near = |by: f32| ((part * by + 0.5) as u32) as f32 / by;
    let short = near(100.0);
    let same = (short * 255.0 + 0.5) as u32 == u32::from(a);
    let part = if same { short } else { near(1000.0) };
    format!("rgba({r}, {g}, {b}, {})", number(part))
}

fn length(len: &Len, auto: &str) -> String {
    match len {
        Len::Auto => auto.to_string(),
        Len::Sum(v, 0.0) => px(*v),
        Len::Sum(0.0, share) => number(*share) + "%",
        Len::Sum(v, share) => {
            let sign = if *v < 0.0 { '-' } else { '+' };
            format!("calc({}% {sign} {})", number(*share), px(v.abs()))
        }
        Len::Least(all) | Len::Most(all) => {
            let name = if matches!(len, Len::Least(_)) {
                "min"
            } else {
                "max"
            };
            let all: Vec<String> = all.iter().map(|l| length(l, auto)).collect();
            format!("{name}({})", all.join(", "))
        }
        Len::MaxContent => "max-content".to_string(),
        Len::MinContent => "min-content".to_string(),
    }
}

fn track(one: &Track) -> String {
    match one {
        Track::Size(len) => length(len, "auto"),
        Track::Share(v) => number(*v) + "fr",
        Track::Between(a, b) => format!("minmax({}, {})", track(a), track(b)),
        Track::Auto => "auto".to_string(),
        Track::Fit(len) => format!("fit-content({})", length(len, "auto")),
        Track::Around => "subgrid".to_string(),
        Track::Repeat(all, empty) => {
            let how = if *empty { "auto-fit" } else { "auto-fill" };
            format!("repeat({how}, {})", tracks(all))
        }
    }
}

fn tracks(all: &[Track]) -> String {
    match all.is_empty() {
        true => "none".to_string(),
        false => all.iter().map(track).collect::<Vec<_>>().join(" "),
    }
}

fn line(line: &Line) -> String {
    match line {
        Line::Auto => "auto".to_string(),
        Line::At(n) => n.to_string(),
        Line::Span(n) => format!("span {n}"),
        Line::Area(name) => name.clone(),
    }
}

fn stroke(stroke: Stroke) -> &'static str {
    match stroke {
        Stroke::Solid => "solid",
        Stroke::Dashed => "dashed",
        Stroke::Dotted => "dotted",
        Stroke::Double => "double",
        Stroke::Inset => "inset",
        Stroke::Outset => "outset",
        Stroke::Groove => "groove",
        Stroke::Ridge => "ridge",
    }
}

fn side_of(name: &str) -> Option<usize> {
    ["top", "right", "bottom", "left"]
        .iter()
        .position(|s| *s == name)
}

impl Styled {
    /// What the page said last, unless that was one of the words that only refer.
    fn said(&self, name: &str) -> Option<&str> {
        let v = self.said.get(name)?.trim();
        let refers = matches!(
            v,
            "initial" | "inherit" | "unset" | "revert" | "revert-layer" | ""
        );
        (!refers).then_some(v)
    }

    /// A property as the engine goes by it.
    fn own(&self, name: &str) -> Option<String> {
        let l = &*self.look;
        let word = |w: &str| Some(w.to_string());
        if let Some(side) = side_of(name) {
            return Some(length(&l.inset[side], "auto"));
        }
        if let Some(side) = name.strip_prefix("margin-").and_then(side_of) {
            return Some(length(&l.margin[side], "auto"));
        }
        if let Some(side) = name.strip_prefix("padding-").and_then(side_of) {
            return Some(length(&l.padding[side], "0px"));
        }
        if let Some((side, what)) = name.strip_prefix("border-").and_then(|r| r.split_once('-'))
            && let Some(at) = side_of(side)
        {
            match what {
                "width" => return Some(px(l.border[at] as f32)),
                "color" => {
                    let said = ["border", "border-color"]
                        .iter()
                        .any(|n| self.said(n).is_some())
                        || self.said(name).is_some()
                        || self.said(&format!("border-{side}")).is_some();
                    let ink = if said || l.is_lined(at) {
                        l.border_ink[at]
                    } else {
                        l.ink
                    };
                    return Some(colour(ink));
                }
                "style" => {
                    return word(match l.is_lined(at) {
                        true => stroke(l.strokes[at]),
                        false => match self.said(name).or_else(|| self.said("border-style")) {
                            Some("hidden") => "hidden",
                            _ => "none",
                        },
                    });
                }
                _ => {}
            }
        }
        const CORNERS: [&str; 4] = ["top-left", "top-right", "bottom-right", "bottom-left"];
        if let Some(corner) = name
            .strip_prefix("border-")
            .and_then(|r| r.strip_suffix("-radius"))
            && let Some(at) = CORNERS.iter().position(|c| *c == corner)
        {
            let across = length(&l.radius[at], "0px");
            let down = l.radius_down.as_ref().map(|d| length(&d[at], "0px"));
            return Some(match down.filter(|d| *d != across) {
                Some(down) => format!("{across} {down}"),
                None => across,
            });
        }
        let align = |a: Align, auto: &str, start: &str, end: &str| {
            Some(
                match a {
                    Align::Auto => auto,
                    Align::Start => start,
                    Align::Middle => "center",
                    Align::End => end,
                    Align::Stretch => "stretch",
                    Align::Baseline => "baseline",
                    Align::Between => "space-between",
                    Align::Around => "space-around",
                    Align::Evenly => "space-evenly",
                }
                .to_string(),
            )
        };
        Some(match name {
            "display" => return word(self.display()),
            "position" => match (l.position, l.sticks) {
                (_, true) => "sticky".to_string(),
                (Position::Normal, _) => "static".to_string(),
                (Position::Moved, _) => "relative".to_string(),
                (Position::Free, _) => "absolute".to_string(),
                (Position::Fixed, _) => "fixed".to_string(),
            },
            "float" => match l.float {
                None => "none",
                Some(Side::Left) => "left",
                Some(Side::Right) => "right",
            }
            .to_string(),
            "clear" => match l.clear {
                [true, true] => "both",
                [true, false] => "left",
                [false, true] => "right",
                _ => "none",
            }
            .to_string(),
            "width" => length(&l.width, "auto"),
            "height" => length(&l.height, "auto"),
            "min-width" => length(&l.least[0], "auto"),
            "min-height" => length(&l.least[1], "auto"),
            "max-width" => length(&l.most[0], "none"),
            "max-height" => length(&l.most[1], "none"),
            "box-sizing" => {
                return word(if l.border_box {
                    "border-box"
                } else {
                    "content-box"
                });
            }
            "color"
            | "caret-color"
            | "column-rule-color"
            | "text-emphasis-color"
            | "text-decoration-color"
            | "outline-color" => {
                let said = self.said(name).filter(|_| name != "color");
                let ink = said.and_then(|v| super::value::ink(v, l.ink)).or_else(|| {
                    (name == "outline-color")
                        .then_some(l.outline)
                        .flatten()
                        .map(|o| o.1)
                });
                colour(ink.unwrap_or(l.ink))
            }
            "background-color" => match self.said("background-color") {
                Some(v) => colour(super::value::ink(v, l.ink).unwrap_or(l.paper)),
                None => colour(l.paper),
            },
            "opacity" => number(
                match self.said("opacity").map(|v| super::value::number(v)) {
                    Some(Some((v, "%"))) => (v / 100.0).clamp(0.0, 1.0),
                    Some(Some((v, ""))) => v.clamp(0.0, 1.0),
                    _ => l.opacity,
                },
            ),
            "visibility" => match l.hidden {
                true => self.said("visibility").unwrap_or("hidden").to_string(),
                false => "visible".to_string(),
            },
            "z-index" => l.layer.map_or("auto".to_string(), |n| n.to_string()),
            "font-size" => px(l.px),
            "font-weight" => l.weight.to_string(),
            "font-style" => match self.said("font-style") {
                Some(v) if v.starts_with("oblique") => v.to_string(),
                _ => if l.italic { "italic" } else { "normal" }.to_string(),
            },
            "font-family" => match l.families.is_empty() {
                true => "sans-serif".to_string(),
                false => self
                    .said("font-family")
                    .map_or(l.families.to_string(), str::to_string),
            },
            "line-height" => match l.line {
                LineHeight::Normal => "normal".to_string(),
                LineHeight::Times(n) => px(n * l.px),
                LineHeight::Px(v) => px(v),
            },
            "letter-spacing" if l.spacing == 0.0 => "normal".to_string(),
            "letter-spacing" => px(l.spacing),
            "text-align" => return Some(self.said("text-align").unwrap_or("start").to_string()),
            "text-indent" => length(&l.indent, "0px"),
            "text-transform" => match l.letters {
                Letters::AsWritten => "none",
                Letters::Upper => "uppercase",
                Letters::Lower => "lowercase",
                Letters::Capital => "capitalize",
            }
            .to_string(),
            "text-decoration-line" => match self.said("text-decoration-line") {
                Some(v) => v.to_string(),
                None => {
                    let v = self.said("text-decoration").unwrap_or("none");
                    let known = ["underline", "overline", "line-through", "blink"];
                    let all: Vec<&str> = known.into_iter().filter(|k| v.contains(k)).collect();
                    if all.is_empty() {
                        "none".to_string()
                    } else {
                        all.join(" ")
                    }
                }
            },
            "white-space-collapse" | "text-wrap-mode" => {
                use super::look::Spaces::{Kept, Lines, NoWrap, Normal, Pre};
                let wraps = !l.spaces.holds();
                match (name, l.spaces) {
                    ("text-wrap-mode", _) => {
                        if wraps {
                            "wrap"
                        } else {
                            "nowrap"
                        }
                    }
                    (_, Kept | Pre) => "preserve",
                    (_, Lines) => "preserve-breaks",
                    (_, Normal | NoWrap) => "collapse",
                }
                .to_string()
            }
            "text-shadow" => match self.said("text-shadow") {
                Some(_) if !l.word_shades.is_empty() => shades(&l.word_shades, false),
                _ => "none".to_string(),
            },
            "vertical-align" => match l.hang {
                Hang::Top => "top".to_string(),
                Hang::Middle => "middle".to_string(),
                Hang::Bottom => "bottom".to_string(),
                Hang::WordsTop => "text-top".to_string(),
                Hang::WordsBottom => "text-bottom".to_string(),
                Hang::Line => self
                    .said("vertical-align")
                    .unwrap_or("baseline")
                    .to_string(),
            },
            "overflow-x" | "overflow-y" => {
                let both = self.said("overflow");
                let part = |n: usize| {
                    both.and_then(|b| b.split_whitespace().nth(n).or(b.split_whitespace().next()))
                };
                let x = self.said("overflow-x").or(part(0)).unwrap_or("visible");
                let y = self.said("overflow-y").or(part(1)).unwrap_or("visible");
                let (own, other) = if name == "overflow-x" { (x, y) } else { (y, x) };
                let open = |v: &str| matches!(v, "visible" | "clip");
                match (own, open(own) && !open(other)) {
                    ("visible", true) => "auto",
                    ("clip", true) => "hidden",
                    _ => own,
                }
                .to_string()
            }
            "outline-style" => l.outline.map_or("none", |o| stroke(o.2)).to_string(),
            "outline-width" => px(l.outline.map_or(0.0, |o| o.0 as f32)),
            "outline-offset" => px(l.outline_off as f32),
            "object-fit" => self
                .said("object-fit")
                .unwrap_or(match l.fit {
                    Fit::Cover => "cover",
                    Fit::Contain => "contain",
                    Fit::Stretch => "fill",
                })
                .to_string(),
            "list-style-position" => if l.sign_inside { "inside" } else { "outside" }.to_string(),
            "list-style-type" => {
                use super::look::Sign;
                match (&l.sign_said, l.sign) {
                    (Some(text), _) => format!("\"{text}\""),
                    (_, Sign::None) => "none".to_string(),
                    (_, Sign::Dot) => "disc".to_string(),
                    (_, Sign::Ring) => "circle".to_string(),
                    (_, Sign::Square) => "square".to_string(),
                    (_, Sign::Arrow(false)) => "disclosure-closed".to_string(),
                    (_, Sign::Arrow(true)) => "disclosure-open".to_string(),
                    (_, Sign::Number(_)) => self
                        .said("list-style-type")
                        .or(self.said("list-style"))
                        .unwrap_or("decimal")
                        .to_string(),
                }
            }
            "direction" => if l.leftward { "rtl" } else { "ltr" }.to_string(),
            "flex-direction" => match (l.down, l.backwards) {
                (false, false) => "row",
                (false, true) => "row-reverse",
                (true, false) => "column",
                (true, true) => "column-reverse",
            }
            .to_string(),
            "flex-wrap" => {
                let turned = |n: &str| self.said(n).is_some_and(|v| v.contains("wrap-reverse"));
                match l.wraps {
                    true if turned("flex-wrap") || turned("flex-flow") => "wrap-reverse",
                    true => "wrap",
                    false => "nowrap",
                }
                .to_string()
            }
            "flex-grow" => number(l.grow),
            "flex-shrink" => number(l.shrink),
            "flex-basis" => match self.said("flex-basis") {
                Some("content") => "content".to_string(),
                _ => length(&l.basis, "auto"),
            },
            "order" => l.order.to_string(),
            "justify-content" | "align-content" | "align-items" | "justify-items"
            | "align-self" | "justify-self" => {
                if let Some(v) = self.said(name) {
                    return word(v.strip_prefix("first ").unwrap_or(v));
                }
                match name {
                    "justify-content" => return align(l.justify, "normal", "normal", "end"),
                    "align-content" => return align(l.align_all, "normal", "start", "end"),
                    "align-self" => return align(l.align_self, "auto", "start", "end"),
                    "justify-self" => return align(l.justify_self, "auto", "start", "end"),
                    _ => "normal".to_string(),
                }
            }
            "row-gap" | "column-gap" => {
                let shared = ["gap", "grid-gap", name, &format!("grid-{name}")]
                    .iter()
                    .any(|n| self.said(n).is_some_and(|v| v != "normal"));
                match shared {
                    true => length(&l.gap[usize::from(name == "column-gap")], "normal"),
                    false => "normal".to_string(),
                }
            }
            "border-spacing" => match self.said("border-spacing") {
                Some(_) => format!("{} {}", length(&l.gap[1], "0px"), length(&l.gap[0], "0px")),
                None => "0px 0px".to_string(),
            },
            "grid-template-columns" => tracks(&l.columns),
            "grid-template-rows" => tracks(&l.rows),
            "grid-auto-columns" => track(&l.auto_columns),
            "grid-auto-rows" => track(&l.auto_rows),
            "grid-auto-flow" => match (l.by_column, l.dense) {
                (false, false) => "row",
                (false, true) => "row dense",
                (true, false) => "column",
                (true, true) => "column dense",
            }
            .to_string(),
            "grid-template-areas" => match l.areas.is_empty() {
                true => "none".to_string(),
                false => {
                    let row = |r: &Vec<String>| format!("\"{}\"", r.join(" "));
                    l.areas.iter().map(row).collect::<Vec<_>>().join(" ")
                }
            },
            "grid-column-start" => line(&l.column[0]),
            "grid-column-end" => line(&l.column[1]),
            "grid-row-start" => line(&l.row[0]),
            "grid-row-end" => line(&l.row[1]),
            "transform" => {
                self.said("transform").filter(|v| *v != "none")?;
                let m = l.shift.as_ref()?.steps_only().matrix((0.0, 0.0));
                format!("matrix({})", m.map(number).join(", "))
            }
            "box-shadow" if !l.shades.is_empty() => shades(&l.shades, true),
            "aspect-ratio" if l.ratio.is_some() => {
                let v = self.said("aspect-ratio")?;
                let auto = v.contains("auto");
                let v = v.replace("auto", " ").replace('/', " / ");
                let v = v.split_whitespace().collect::<Vec<_>>().join(" ");
                let v = if v.contains('/') { v } else { v + " / 1" };
                if auto { format!("auto {v}") } else { v }
            }
            _ => return None,
        })
    }

    fn display(&self) -> &str {
        let l = &*self.look;
        let said = self.said("display").unwrap_or("");
        if l.item && l.display == Display::Block {
            return "list-item";
        }
        match l.display {
            Display::None => "none",
            Display::Column => "table-column",
            Display::Columns => "table-column-group",
            Display::Contents => "contents",
            Display::Block if said == "flow-root" => "flow-root",
            Display::Block if l.caption => "table-caption",
            Display::Block => "block",
            Display::Inline => "inline",
            Display::InlineBlock => "inline-block",
            Display::Flex => "flex",
            Display::InlineFlex => "inline-flex",
            Display::Grid => "grid",
            Display::InlineGrid => "inline-grid",
            Display::Table if said == "inline-table" => "inline-table",
            Display::Table => "table",
            Display::Group => match said {
                "table-header-group" | "table-footer-group" => said,
                _ => "table-row-group",
            },
            Display::Row => "table-row",
            Display::Cell => "table-cell",
        }
    }

    /// One property; `None` for one there is no such thing as.
    pub fn get(&self, name: &str) -> Option<String> {
        if name.starts_with("--") {
            return self.look.names.get(name).map(|v| v.trim().to_string());
        }
        if let Some(v) = self.own(name) {
            return Some(v);
        }
        if let Some((name, first)) = FIRST.iter().find(|f| f.0 == name) {
            return Some(self.said(name).unwrap_or(first).to_string());
        }
        self.said(name).map(str::to_string)
    }
}

fn shades(all: &[super::look::Shade], boxes: bool) -> String {
    let one = |s: &super::look::Shade| {
        let mut out = format!("{} {}px {}px {}px", colour(s.ink), s.by.0, s.by.1, s.blur);
        if boxes {
            out += &format!(" {}px", s.more);
        }
        if s.inside {
            out += " inset";
        }
        out
    };
    all.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// Which elements to look at: one, or a part beside it, or all there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    One(u32, Option<Beside>),
    All,
}

/// How the element with this key looks on the page of `root`, or a part of it.
pub fn styled(
    root: &Element,
    sheets: &Sheets,
    fonts: &Rc<Fonts>,
    window: (i32, i32),
    (key, beside): (u32, Option<Beside>),
    moves: &Rc<Moves>,
) -> Option<Styled> {
    let which = Which::One(key, beside);
    looked_at(root, sheets, fonts, window, which, moves)
        .pop()
        .map(|s| s.1)
}

/// How the elements asked about look, each with its key. All of them take little longer
/// than a few do one by one, since the page is gone through only once.
pub fn looked_at(
    root: &Element,
    sheets: &Sheets,
    fonts: &Rc<Fonts>,
    (wide, high): (i32, i32),
    which: Which,
    moves: &Rc<Moves>,
) -> Vec<(u32, Styled)> {
    let mut dom = Dom::new(root);
    let mut fields = Fields::of_page(&dom);
    fields.show_in(&mut dom);
    let mut path = Vec::new();
    if let Which::One(key, _) = which {
        let Some(at) = dom.nodes.iter().position(|n| n.el.key == key) else {
            return Vec::new();
        };
        path.push(at);
        while let Some(up) = dom.nodes[path[path.len() - 1]].parent {
            path.push(up);
        }
        path.reverse();
    }
    let is_top = |n: usize| dom.nodes[n].el.tag == "html";
    let top = match which {
        Which::All => (0..dom.nodes.len()).find(|&n| is_top(n)),
        Which::One(..) => path.iter().copied().find(|&n| is_top(n)),
    };
    let top = top.or(path.first().copied()).unwrap_or(0);
    let from = path.iter().position(|&n| n == top).unwrap_or(0);
    path.drain(..from);
    if dom.nodes.is_empty() {
        return Vec::new();
    }
    let plain = fields.known.borrow_mut().plain();
    let holding = sheets.holding(wide as f32, high as f32);
    let (pictures, widths) = (Pictures::default(), BTreeMap::new());
    fields.moves = moves.clone();
    let drawings = RefCell::default();
    let mut maker = Maker {
        drawings: &drawings,
        ids: RefCell::default(),
        outlines: RefCell::default(),
        steps_left: Cell::new(0),
        walked: Cell::new(0),
        dom: &dom,
        plain: &plain,
        sheets,
        fonts,
        pictures: &pictures,
        fields: &fields,
        widths: &widths,
        unsure: Cell::new(false),
        holding: &holding,
        window: Window {
            held: wide as f32,
            wide: wide as f32,
            high: high as f32,
            rem: 16.0,
        },
        counted: RefCell::default(),
        last: RefCell::default(),
        level: Cell::new(0),
        parts: Vec::new(),
    };
    let around = Look::of_page(&sheets.registered);
    maker.window.rem = maker.look(top, &around, None).px.max(1.0);
    let first = Styled {
        look: Rc::new(around),
        said: BTreeMap::new(),
    };
    if which == Which::All {
        // Parents stand before what is in them.
        let mut all: Vec<Option<Styled>> = Vec::new();
        for (n, node) in dom.nodes.iter().enumerate() {
            let around = node.parent.and_then(|p| all.get(p)?.as_ref());
            let inside = n == top || around.is_some();
            all.push(inside.then(|| step(&maker, n, None, around.unwrap_or(&first))));
        }
        let keyed = dom.nodes.iter().zip(all);
        return keyed.filter_map(|(n, s)| Some((n.el.key, s?))).collect();
    }
    let Which::One(key, beside) = which else {
        return Vec::new();
    };
    let mut now = first;
    let mut hidden = false;
    for &n in &path {
        now = step(&maker, n, None, &now);
        hidden |= now.look.display == Display::None;
    }
    if let (Some(_), Some(&at)) = (beside, path.last()) {
        now = step(&maker, at, beside, &now);
        if hidden {
            Rc::make_mut(&mut now.look).display = Display::None;
        }
    }
    Vec::from([(key, now)])
}

/// How element `n`, or a part beside it, looks in what looks like `around`.
fn step(maker: &Maker<'_>, n: usize, beside: Option<Beside>, around: &Styled) -> Styled {
    let dom = maker.dom;
    let (look, more) = maker.look_and_more(n, &around.look, beside);
    let handed = |name: &String| HANDED.contains(&name.as_str());
    let from = || around.said.iter().filter(|(name, _)| handed(name));
    let mut said: BTreeMap<String, String> =
        from().map(|(name, v)| (name.clone(), v.clone())).collect();
    let none = super::sheet::Holding::default();
    let mut all = maker.plain.matching(dom, n, &none, beside);
    all.extend(maker.sheets.matching(dom, n, maker.holding, beside));
    let own_style = dom.nodes[n].el.attr("style").filter(|_| beside.is_none());
    let own_style = own_style.map(declarations).unwrap_or_default();
    for heavy in [false, true] {
        let all = all
            .iter()
            .flat_map(|s| s.iter())
            .chain(&own_style)
            .chain(&more);
        for d in all.filter(|d| d.important == heavy && !d.name.starts_with("--")) {
            let v = match d.value.contains("var(") {
                true => filled(&d.value, &look.names).unwrap_or_default(),
                false => d.value.clone(),
            };
            match v.trim() {
                "initial" => _ = said.remove(&d.name),
                "inherit" | "unset" | "" => match around.said.get(&d.name) {
                    Some(v) => _ = said.insert(d.name.clone(), v.clone()),
                    None => _ = said.remove(&d.name),
                },
                v => _ = said.insert(d.name.clone(), v.to_string()),
            }
        }
    }
    Styled { look, said }
}
