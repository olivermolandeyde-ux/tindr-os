// SPDX-License-Identifier: Apache-2.0
//! The fonts a page brings along: what it says of them, which of them its words need, and
//! words set in them.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;

use zelqa_gfx::{Style, TextFace, Typeface};
use zelqa_woff::{Face, Font};

use super::sheet::{Decl, split_top};
use super::world::{FILES, LETTERS};

/// Where the fonts of the system for other languages are from; no page is from there.
pub const SYSTEM: &str = "skrift:";

/// The most fonts of a page, and the most bytes in one that stands in the sheet itself.
const MOST: usize = 32;
const MOST_INSIDE: usize = 2 * 1024 * 1024;

/// What a sheet says of one font file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    family: String,
    weights: (u16, u16),
    italic: bool,
    /// The letters it is for; none is all.
    ranges: Vec<(u32, u32)>,
    /// The address of the sheet, and that of the font as the sheet writes it.
    from: String,
    source: String,
}

impl Rule {
    /// Reads what stands in `@font-face`.
    pub fn read(said: &[Decl], from: &str) -> Option<Self> {
        let get = |name: &str| said.iter().rev().find(|d| d.name == name);
        let family = bare(&get("font-family")?.value).to_ascii_lowercase();
        let source = said
            .iter()
            .rev()
            .filter(|d| d.name == "src")
            .find_map(|d| source(&d.value))?;
        let weights = get("font-weight").map_or("400", |d| &d.value);
        let mut weights = weights.split_ascii_whitespace().filter_map(weight);
        let low = weights.next().unwrap_or(400);
        let high = weights.next().unwrap_or(low);
        let style = get("font-style").map_or("", |d| d.value.trim());
        let ranges = get("unicode-range").map_or(Vec::new(), |d| {
            d.value.split(',').filter_map(range).collect()
        });
        Some(Rule {
            family,
            weights: (low.min(high), low.max(high)),
            italic: style.starts_with("italic") || style.starts_with("oblique"),
            ranges,
            from: from.to_string(),
            source,
        })
    }

    fn covers(&self, c: char) -> bool {
        let c = c as u32;
        self.ranges.is_empty() || self.ranges.iter().any(|r| (r.0..=r.1).contains(&c))
    }

    /// The file it is of: two rules may be of the same.
    fn name(&self) -> Name {
        Name {
            from: self.from.clone(),
            source: self.source.clone(),
        }
    }
}

/// A font file: the address of the sheet that names it, and how it is written there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Name {
    pub from: String,
    pub source: String,
}

fn bare(text: &str) -> &str {
    text.trim().trim_matches(['"', '\'']).trim()
}

pub fn weight(word: &str) -> Option<u16> {
    match word {
        "normal" => Some(400),
        "bold" => Some(700),
        _ => {
            let v = word.parse::<f32>().ok()?;
            (1.0..=1000.0).contains(&v).then_some(v as u16)
        }
    }
}

/// The first file in `src` of a kind that can be read.
fn source(value: &str) -> Option<String> {
    split_top(value, ',').into_iter().find_map(|one| {
        let at = one.find("url(")?;
        let inner = &one[at + 4..];
        let quote = inner.chars().next().filter(|c| matches!(c, '"' | '\''));
        let end = match quote {
            Some(quote) => 1 + inner[1..].find(quote)?,
            None => inner.find(')')?,
        };
        let address = bare(&inner[..end]);
        let kind = one[at + 4 + end..].to_ascii_lowercase();
        let known = !kind.contains("format(")
            || ["woff", "truetype", "opentype"]
                .iter()
                .any(|k| kind.contains(k));
        let plain = address.split(['?', '#']).next().unwrap_or("");
        let other = [".eot", ".svg"].iter().any(|end| plain.ends_with(end));
        (known && !other && !address.is_empty()).then(|| address.to_string())
    })
}

/// `U+0-7F`, `U+131` or `U+4??`.
fn range(text: &str) -> Option<(u32, u32)> {
    let text = text.trim();
    let text = text
        .strip_prefix("U+")
        .or_else(|| text.strip_prefix("u+"))?;
    let read = |t: &str| u32::from_str_radix(t, 16).ok();
    match text.split_once('-') {
        Some((from, to)) => Some((read(from)?, read(to)?)),
        None => Some((
            read(&text.replace('?', "0"))?,
            read(&text.replace('?', "F"))?,
        )),
    }
}

#[derive(Debug)]
enum State {
    /// It is asked for, and has not come.
    Asked,
    Here(Rc<Font>),
    /// It did not come, or is no font.
    Not,
}

/// Letters for all languages: those of the page before them, the weight, those of the system
/// before them, and all of it together.
type Far = (Option<Lettering>, u16, TextFace, Lettering);

/// The fonts of a page, as they come.
#[derive(Debug, Default)]
pub struct Fonts {
    held: RefCell<BTreeMap<Name, State>>,
    wanted: RefCell<Vec<Name>>,
    made: RefCell<BTreeMap<(String, u16, bool), Option<Lettering>>>,
    /// Letters for all languages in one weight, behind those of a page or none.
    world: RefCell<Vec<Far>>,
    /// The signs with colours of their own, as they are drawn.
    pub signs: super::signs::Held,
}

impl Fonts {
    /// The next font that words wait for.
    pub fn wants(&self) -> Option<Name> {
        self.wanted.borrow_mut().pop()
    }

    pub fn is_wanting(&self) -> bool {
        !self.wanted.borrow().is_empty()
    }

    /// Takes in a font that has come; `None` when it did not. Whether words may now look
    /// otherwise.
    pub fn take(&self, name: &Name, file: Option<&[u8]>) -> bool {
        let font = file.and_then(|f| Font::read(f).ok());
        let came = font.is_some();
        let state = font.map_or(State::Not, |f| State::Here(Rc::new(f)));
        self.held.borrow_mut().insert(name.clone(), state);
        self.made.borrow_mut().clear();
        self.world.borrow_mut().clear();
        came
    }

    /// The font by this name, which is asked for when it is not here.
    fn get(&self, name: &Name) -> Option<Rc<Font>> {
        let mut held = self.held.borrow_mut();
        if let Some(state) = held.get(name) {
            return match state {
                State::Here(font) => Some(font.clone()),
                State::Asked | State::Not => None,
            };
        }
        if held.len() >= MOST {
            return None;
        }
        if name.source.starts_with("data:") {
            let font = inside(&name.source).and_then(|f| Font::read(&f).ok());
            let font = font.map(Rc::new);
            let state = font.clone().map_or(State::Not, State::Here);
            held.insert(name.clone(), state);
            return font;
        }
        held.insert(name.clone(), State::Asked);
        self.wanted.borrow_mut().push(name.clone());
        None
    }

    /// The letters that `text` is set in when neither `own` nor the system's usual ones have
    /// all of it, but some font for other languages has.
    pub fn for_all(
        self: &Rc<Self>,
        text: &str,
        own: Option<&Lettering>,
        weight: u16,
        behind: TextFace,
    ) -> Option<Lettering> {
        let has = |c: char| own.is_some_and(|own| own.has_glyph(c)) || behind.stack().has_glyph(c);
        let lacks = |c: char| c as u32 > 0xff && file_of(c).is_some() && !has(c);
        if text.is_ascii() || !text.chars().any(lacks) {
            return None;
        }
        let mut all = self.world.borrow_mut();
        let known = all
            .iter()
            .find(|w| w.0.as_ref() == own && w.1 == weight && w.2 == behind);
        if let Some(known) = known {
            return Some(known.3.clone());
        }
        let made = Lettering(Rc::new(Set {
            parts: Vec::new(),
            weight,
            leans: behind.italic,
            behind,
            fonts: self.clone(),
            world: Some(World {
                before: own.cloned(),
                faces: RefCell::default(),
            }),
        }));
        all.push((own.cloned(), weight, behind, made.clone()));
        Some(made)
    }

    /// The lettering of `family` in this weight, if the page has rules for it.
    pub fn lettering(
        self: &Rc<Self>,
        rules: &[Rule],
        family: &str,
        weight: u16,
        behind: TextFace,
    ) -> Option<Lettering> {
        let key = (
            format!("{family}/{:?}", behind.family),
            weight,
            behind.italic,
        );
        if let Some(made) = self.made.borrow().get(&key) {
            return made.clone();
        }
        let made = chosen(rules, family, weight, behind.italic).map(|(rules, leans)| {
            Lettering(Rc::new(Set {
                parts: rules
                    .into_iter()
                    .map(|rule| Part {
                        rule: rule.clone(),
                        face: RefCell::new(None),
                    })
                    .collect(),
                weight,
                leans,
                behind,
                fonts: self.clone(),
                world: None,
            }))
        });
        self.made.borrow_mut().insert(key, made.clone());
        made
    }
}

/// The rules of `family` that are nearest to what is asked, and whether they must be made
/// to lean.
fn chosen<'r>(
    rules: &'r [Rule],
    family: &str,
    weight: u16,
    italic: bool,
) -> Option<(Vec<&'r Rule>, bool)> {
    let own: Vec<&Rule> = rules.iter().filter(|r| r.family == family).collect();
    let leaning = own.iter().any(|r| r.italic == italic);
    let own = own.into_iter().filter(|r| r.italic == italic || !leaning);
    // How far from what is asked: the nearest on the side it leans to, then on the other.
    let far = |r: &Rule| -> u32 {
        let (low, high) = r.weights;
        let (below, above) = (weight.saturating_sub(high), low.saturating_sub(weight));
        let (below, above) = (u32::from(below), u32::from(above));
        match weight {
            _ if below == 0 && above == 0 => 0,
            400..=500 if above > 0 && low <= 500 => above,
            ..=500 if above > 0 => 2000 + above,
            501.. if below > 0 => 2000 + below,
            _ => below + above,
        }
    };
    let own: Vec<&Rule> = own.collect();
    let least = own.iter().map(|r| far(r)).min()?;
    let mut best: Vec<&Rule> = own.into_iter().filter(|r| far(r) == least).collect();
    // The last that is said counts first.
    best.reverse();
    Some((best, italic && !leaning))
}

/// The bytes in an address that is itself the file.
pub fn inside(address: &str) -> Option<Vec<u8>> {
    /// Bytes as addresses have them, `%` and two digits for what they cannot hold.
    fn unwritten(data: &str) -> Vec<u8> {
        let (all, mut at) = (data.as_bytes(), 0);
        let digit = |at: usize| (*all.get(at)? as char).to_digit(16).map(|d| d as u8);
        let mut out = Vec::with_capacity(all.len());
        while let Some(&b) = all.get(at) {
            match (b, digit(at + 1), digit(at + 2)) {
                (b'%', Some(a), Some(b)) => {
                    out.push(a << 4 | b);
                    at += 3;
                }
                _ => {
                    out.push(b);
                    at += 1;
                }
            }
        }
        out
    }
    let (head, data) = address.split_once(',')?;
    if data.len() > MOST_INSIDE {
        return None;
    }
    if !head.to_ascii_lowercase().contains("base64") {
        return Some(unwritten(data));
    }
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    let (mut held, mut bits) = (0u32, 0);
    for c in data.bytes() {
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        held = held << 6 | u32::from(six);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[derive(Debug)]
struct Part {
    rule: Rule,
    face: RefCell<Option<Rc<Face>>>,
}

#[derive(Debug)]
struct Set {
    parts: Vec<Part>,
    weight: u16,
    leans: bool,
    /// For the letters none of them has, and until they have come.
    behind: TextFace,
    fonts: Rc<Fonts>,
    /// It is one of those for all languages.
    world: Option<World>,
}

#[derive(Debug)]
struct World {
    /// The letters of the page itself, which go before.
    before: Option<Lettering>,
    /// Those that are here, by their numbers in [`FILES`].
    faces: RefCell<BTreeMap<u16, Rc<Face>>>,
}

/// Which file has a letter.
fn file_of(c: char) -> Option<u16> {
    let c = c as u32;
    let at = LETTERS.partition_point(|l| l.1 < c);
    LETTERS.get(at).filter(|l| l.0 <= c).map(|l| l.2)
}

/// A page's own letters in one weight: most often of several files, each with some of them.
#[derive(Debug, Clone)]
pub struct Lettering(Rc<Set>);

impl PartialEq for Lettering {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Lettering {}

impl Lettering {
    /// The letter in one of the fonts for all languages.
    fn far_face(&self, world: &World, c: char) -> Option<Rc<Face>> {
        if let Some(face) = world.before.as_ref().and_then(|b| b.face(c)) {
            return Some(face);
        }
        if self.0.behind.stack().has_glyph(c) {
            return None;
        }
        let file = file_of(c)?;
        if let Some(face) = world.faces.borrow().get(&file) {
            return Some(face.clone());
        }
        let font = self.0.fonts.get(&Name {
            from: SYSTEM.to_string(),
            source: FILES[usize::from(file)].to_string(),
        })?;
        let (low, high) = font.weights().unwrap_or((400, 400));
        let weight = self.0.weight.clamp(low, high);
        let thick = self.0.weight >= 600 && high < 600;
        let face = Rc::new(Face::new(font, weight, self.0.leans).thickened(thick));
        world.faces.borrow_mut().insert(file, face.clone());
        Some(face)
    }

    /// How high its lines are, by the font that is for the space, whether it has one or
    /// not: see [`Font::tall`](zelqa_woff::Font::tall).
    pub fn tall(&self) -> Option<[f32; 4]> {
        if self.0.world.is_some() {
            return None;
        }
        let mut for_space = self.0.parts.iter().filter(|p| p.rule.covers(' '));
        for_space.find_map(|p| self.0.fonts.get(&p.rule.name())?.tall())
    }

    /// How wide its letters are, in the same way: see
    /// [`Font::broad`](zelqa_woff::Font::broad).
    pub fn broad(&self) -> Option<[f32; 2]> {
        if self.0.world.is_some() {
            return None;
        }
        let mut for_space = self.0.parts.iter().filter(|p| p.rule.covers(' '));
        for_space.find_map(|p| self.0.fonts.get(&p.rule.name())?.broad())
    }

    fn face(&self, c: char) -> Option<Rc<Face>> {
        if let Some(world) = &self.0.world {
            return self.far_face(world, c);
        }
        let covering = self.0.parts.iter().filter(|p| p.rule.covers(c));
        covering.into_iter().find_map(|part| {
            let mut held = part.face.borrow_mut();
            if held.is_none() {
                let font = self.0.fonts.get(&part.rule.name())?;
                let (low, high) = font.weights().unwrap_or(part.rule.weights);
                let weight = self.0.weight.clamp(low, high);
                let thick = self.0.weight >= 600 && part.rule.weights.1 < 600;
                *held = Some(Rc::new(
                    Face::new(font, weight, self.0.leans).thickened(thick),
                ));
            }
            held.clone().filter(|f| f.has_glyph(c))
        })
    }
}

impl Typeface for Lettering {
    fn has_glyph(&self, c: char) -> bool {
        self.face(c).is_some() || self.0.behind.stack().has_glyph(c)
    }

    fn advance(&self, c: char, style: &Style) -> i32 {
        match self.face(c) {
            Some(face) => face.advance(c, style),
            None => self.0.behind.stack().advance(c, style),
        }
    }

    fn kern(&self, left: char, right: char, style: &Style) -> i32 {
        match (self.face(left), self.face(right)) {
            (Some(a), Some(b)) if Rc::ptr_eq(&a, &b) => a.kern(left, right, style),
            (None, None) => self.0.behind.stack().kern(left, right, style),
            _ => 0,
        }
    }

    fn draw_glyph(
        &self,
        c: char,
        x: i32,
        baseline: i32,
        style: &Style,
        plot: &mut dyn FnMut(i32, i32, u8),
    ) {
        match self.face(c) {
            Some(face) => face.draw_glyph(c, x, baseline, style, plot),
            None => {
                let stack = self.0.behind.stack();
                stack.draw_glyph(c, x, baseline, style, plot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html::parse_page;
    use crate::layout::Paint;
    use crate::web::out::{Shown, show_in};
    use crate::web::sheet::Sheets;

    const GLIDER: &[u8] = include_bytes!("../../../zelqa-woff/testdata/glider.woff2");
    const POINTS: &[u8] = include_bytes!("../../../zelqa-woff/testdata/points.woff2");

    fn rules(css: &str) -> Vec<Rule> {
        let mut sheets = Sheets::default();
        sheets.add_from(css, "https://a.no/s.css");
        sheets.faces
    }

    #[test]
    fn what_a_sheet_says_of_a_font_is_read() {
        let all = rules(
            "@font-face { font-family: 'Fin Skrift'; src: local('x'), url('a.eot'), url(\"b (1).woff2?v=2\") format('woff2'), url(c.ttf);\
             font-weight: 100 900; font-style: italic; unicode-range: U+0-7F, U+4??, u+131 }\
             @font-face { font-family: b; src: url(d.svg) format('svg') }\
             @media screen { @font-face { font-family: c; src: url(E.woff) } }",
        );
        assert_eq!(all.len(), 2, "{all:?}");
        let one = &all[0];
        assert_eq!(
            (one.family.as_str(), one.weights, one.italic),
            ("fin skrift", (100, 900), true)
        );
        assert_eq!(
            (one.source.as_str(), one.from.as_str()),
            ("b (1).woff2?v=2", "https://a.no/s.css")
        );
        assert_eq!(one.ranges, [(0, 0x7f), (0x400, 0x4ff), (0x131, 0x131)]);
        assert_eq!(
            (all[1].source.as_str(), all[1].weights),
            ("E.woff", (400, 400))
        );
    }

    #[test]
    fn the_nearest_weight_and_style_are_chosen() {
        let of = |w: &str, more: &str| {
            format!(
                "@font-face {{ font-family: a; src: url({w}{more}); font-weight: {w}; font-style: {} }}",
                if more.is_empty() { "normal" } else { "italic" }
            )
        };
        let all = rules(&["300", "400", "500", "700"].map(|w| of(w, "")).concat());
        let pick = |weight, italic| {
            let (found, leans) = chosen(&all, "a", weight, italic).expect("one");
            (found[0].source.clone(), leans)
        };
        for (asked, given) in [
            (100, "300"),
            (400, "400"),
            (450, "500"),
            (600, "700"),
            (900, "700"),
            (350, "300"),
        ] {
            assert_eq!(pick(asked, false), (given.to_string(), false), "{asked}");
        }
        assert_eq!(pick(400, true), ("400".to_string(), true));
        let all = rules(&(of("400", "") + &of("400", "i")));
        let (found, leans) = chosen(&all, "a", 700, true).expect("one");
        assert!(found[0].source == "400i" && !leans);
        assert!(chosen(&all, "b", 400, false).is_none());
    }

    fn page(css: &str, body: &str, fonts: &Rc<Fonts>) -> Shown {
        let mut sheets = Sheets::default();
        sheets.add_from(css, "https://a.no/s.css");
        let html = format!("<html><body>{body}</body></html>");
        show_in(&parse_page(&html).root, &sheets, fonts, 2000, 600)
    }

    fn wide(shown: &Shown) -> i32 {
        let each = shown.layout.paints.iter().filter_map(|p| match p {
            Paint::Text { width, .. } => Some(*width),
            _ => None,
        });
        each.sum()
    }

    #[test]
    fn words_ask_for_their_font_and_are_set_in_it_when_it_comes() {
        let css = "@font-face { font-family: Min; src: url(g.woff2); font-weight: 100 900 }\
                   @font-face { font-family: Annen; src: url(p.woff2) }\
                   p { font: 100px Min } b { font-weight: 900 } i { font-family: serif, Annen }";
        let fonts = Rc::new(Fonts::default());
        let body = "<p>AA<b>V</b><i>A</i></p>";
        let before = wide(&page(css, body, &fonts));
        let name = fonts.wants().expect("a font");
        assert_eq!(
            (name.source.as_str(), name.from.as_str()),
            ("g.woff2", "https://a.no/s.css")
        );
        // A font no words are set in is not asked for, and one only once.
        page(css, body, &fonts);
        assert!(fonts.wants().is_none());
        assert!(fonts.take(&name, Some(GLIDER)));
        let shown = page(css, body, &fonts);
        // Two in the common weight, closer to each other by nothing, and one at its heaviest.
        let serif = wide(&page("p { font: italic 100px serif }", "<p>A</p>", &fonts));
        assert_eq!(wide(&shown), 100 + 90 + serif);
        assert_ne!(before, wide(&shown));
        // One that does not come leaves the words as they were.
        let fonts = Rc::new(Fonts::default());
        page(css, body, &fonts);
        assert!(!fonts.take(&fonts.wants().expect("a font"), Some(b"<html>nei</html>")));
        assert_eq!(wide(&page(css, body, &fonts)), before);
        assert!(fonts.wants().is_none());
    }

    #[test]
    fn letters_take_the_room_of_the_size_that_is_asked_for() {
        let fonts = Rc::new(Fonts::default());
        let words = "<p>".to_string() + &"n".repeat(60) + "</p>";
        for family in ["sans-serif", "serif", "monospace"] {
            let of = |px: &str| {
                let css = format!("p {{ font: {px} {family} }}");
                let shown = page(&css, &words, &fonts);
                let said = shown.layout.paints.iter().find_map(|p| match p {
                    Paint::Text { fine, px, .. } => Some((*fine, *px)),
                    _ => None,
                });
                (wide(&shown), said.expect("words"))
            };
            let ((low, one), (mid, half), (high, _)) = (of("16px"), of("16.5px"), of("17px"));
            assert_eq!((one, half), ((0, 16), (4224, 17)), "{family}");
            assert!((low + high - 2 * mid).abs() <= 2, "{low} {mid} {high}");
        }
    }

    #[test]
    fn a_font_may_stand_in_the_sheet_and_letters_come_from_several() {
        const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut packed = String::new();
        for three in POINTS.chunks(3) {
            let v =
                three.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)) << (8 * (3 - three.len()));
            for n in 0..=three.len() {
                packed.push(char::from(SET[(v >> (18 - 6 * n) & 63) as usize]));
            }
        }
        let css = format!(
            "@font-face {{ font-family: Min; src: url(data:font/woff2;base64,{packed}) format('woff2'); unicode-range: U+41 }}\
             @font-face {{ font-family: Min; src: url(cyr.woff2); unicode-range: U+400-4FF }}\
             p {{ font: 100px Min, sans-serif }}"
        );
        let fonts = Rc::new(Fonts::default());
        assert_eq!(wide(&page(&css, "<p>AA</p>", &fonts)), 100);
        assert!(fonts.wants().is_none(), "no word has a letter of the other");
        page(&css, "<p>AЖ</p>", &fonts);
        // The page's own, and until that comes the system's.
        let mut wanted: Vec<Name> = core::iter::from_fn(|| fonts.wants()).collect();
        wanted.sort();
        let wanted: Vec<_> = (wanted.iter())
            .map(|n| (n.from == SYSTEM, n.source.as_str()))
            .collect();
        assert_eq!(wanted, [(false, "cyr.woff2"), (true, "cyrillic.woff2")]);
        // `V` is in the font, but the rule is not for it.
        let plain = wide(&page("p { font: 100px sans-serif }", "<p>V</p>", &fonts));
        assert_eq!(wide(&page(&css, "<p>V</p>", &fonts)), plain);
    }
}
