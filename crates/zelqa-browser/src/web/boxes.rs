// SPDX-License-Identifier: Apache-2.0
//! From elements to boxes: what each looks like, its words, and which of them stand in
//! lines and which are blocks.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::Cell;
use zelqa_gfx::{FP, TextFace, Typeface};

use super::dom::{Child, Dom};
use super::look::{Display, Letters, Look, Sign, Spaces, Window, looked};
use super::sheet::{Beside, Holding, Sheets, declarations};
use crate::layout::font_style;

/// The longest word, in letters, that is measured as one.
const LONG: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// In parts of a pixel, [`FP`] to each: many words on a line add up.
    pub wide: i32,
    /// Spaces before it; when there are none it may still begin a line where `may`.
    pub spaces: u16,
    pub may: bool,
}

#[derive(Debug)]
pub enum Kind {
    /// A block, or a stretch of a line, by its look.
    Box,
    /// Words, and whether there is space after the last.
    Words(Vec<Word>, bool),
    Break,
}

#[derive(Debug)]
pub struct Bx {
    pub look: Rc<Look>,
    pub kind: Kind,
    pub kids: Vec<Bx>,
    /// The element, and the link it stands in, by their place in the page.
    pub at: Option<usize>,
    pub link: Option<usize>,
    /// What stands before an item of a list.
    pub sign: Option<String>,
    /// How many columns and rows a cell covers.
    pub span: (u16, u16),
    /// The least and the most width it could want, once found out.
    pub wants: Cell<Option<(i32, i32)>>,
}

impl Bx {
    fn new(look: Rc<Look>, kind: Kind, kids: Vec<Bx>, link: Option<usize>) -> Self {
        Bx {
            look,
            kind,
            kids,
            at: None,
            link,
            sign: None,
            span: (1, 1),
            wants: Cell::new(None),
        }
    }

    /// Whether it is a block, and not part of a line.
    pub fn is_block(&self) -> bool {
        matches!(self.kind, Kind::Box) && self.look.is_block()
    }

    /// Neither in the lines nor among the blocks: it floats or stands free.
    pub fn is_aside(&self) -> bool {
        self.look.float.is_some() || self.look.is_free()
    }

    fn is_blank(&self) -> bool {
        match &self.kind {
            Kind::Words(words, _) => words.is_empty(),
            Kind::Break => false,
            Kind::Box => {
                self.look.display == Display::Inline
                    && self.at.is_none()
                    && self.kids.iter().all(Bx::is_blank)
            }
        }
    }

    /// Whether all it holds stands in lines.
    pub fn in_lines(&self) -> bool {
        !self.kids.iter().any(|k| k.is_block() && !k.is_aside())
    }
}

/// How a page looks before it says anything itself.
pub const PLAIN: &str = "
html, body, div, section, article, header, footer, nav, main, aside, form, p, h1, h2, h3, h4, h5,
h6, blockquote, pre, ul, ol, dl, dt, dd, figure, figcaption, hr, details, summary, address,
center, fieldset, legend, menu, hgroup, search, dialog, optgroup, option { display: block }
head, script, style, meta, link, title, template, noembed, noframes, param, source, track,
datalist, area, base, dialog:not([open]) { display: none }
body { margin: 12px }
li { display: list-item }
table { display: table; border-spacing: 2px } thead, tbody, tfoot { display: table-row-group }
caption { display: table-caption; text-align: center }
tr { display: table-row } td, th { display: table-cell; padding: 1px 6px 1px 1px; vertical-align: middle }
th { font-weight: bold; text-align: center } table th { text-align: left }
col, colgroup { display: none }
p, blockquote, ul, ol, dl, figure, pre, menu { margin: 1em 0 }
blockquote, figure { margin-left: 40px; margin-right: 40px }
ul, ol, menu { padding-left: 40px } ul { list-style: disc } ol { list-style: decimal }
ul ul, ul ol, ol ul, ol ol { margin: 0 }
dd { margin-left: 32px }
h1 { font-size: 2em; margin: .67em 0; font-weight: bold } h2 { font-size: 1.5em; margin: .75em 0; font-weight: bold }
h3 { font-size: 1.17em; margin: .83em 0; font-weight: bold } h4 { margin: 1.12em 0; font-weight: bold }
h5 { font-size: .83em; margin: 1.5em 0; font-weight: bold } h6 { font-size: .75em; margin: 1.67em 0; font-weight: bold }
hr { border-top: 1px solid #bbb; margin: .5em 0 }
b, strong { font-weight: bold } i, em, cite, dfn, var, address { font-style: italic }
u, ins { text-decoration: underline }
a[href] { color: #1a56c4; text-decoration: underline }
code, kbd, samp, tt, pre { font-family: monospace; font-size: .92em }
pre { white-space: pre }
small { font-size: .83em } big { font-size: 1.2em }
sub { vertical-align: sub; font-size: .75em } sup { vertical-align: super; font-size: .75em }
center { text-align: center } mark { background: #ffef7a; color: #000 }
fieldset { border: 1px solid #bbb; padding: 8px 12px; margin: 0 }
button { display: inline-block; padding: 4px 12px; border: 1px solid #aaa; border-radius: 6px;
  background: #efefef; color: #000; text-align: center; font-size: 14px }
summary { font-weight: bold }
[hidden] { display: none }
";

#[derive(Debug)]
pub struct Maker<'a> {
    pub dom: &'a Dom<'a>,
    pub plain: &'a Sheets,
    pub sheets: &'a Sheets,
    pub holding: Holding,
    pub window: Window,
}

impl Maker<'_> {
    /// How element `at` looks, whose parent looks like `parent`.
    ///
    /// Out of line, as all that boxes inside boxes do not need while they are made: a look
    /// is large, and pages are deep.
    #[inline(never)]
    pub fn look(&self, at: usize, parent: &Look, beside: Option<Beside>) -> Rc<Look> {
        let mut said = self
            .plain
            .matching(self.dom, at, &Holding::default(), beside);
        said.extend(self.sheets.matching(self.dom, at, &self.holding, beside));
        let el = self.dom.nodes[at].el;
        let own = match (beside, el.attr("style")) {
            (None, Some(style)) => declarations(style),
            _ => Vec::new(),
        };
        if beside.is_some() && said.is_empty() {
            return Rc::new(Look::first());
        }
        Rc::new(looked(el, parent, &said, &own, &self.window))
    }

    /// The boxes of element `at`: most often one.
    pub fn make(&self, at: usize, parent: &Look, link: Option<usize>, out: &mut Vec<Bx>) {
        let node = &self.dom.nodes[at];
        let el = node.el;
        let mut look = self.look(at, parent, None);
        if look.display == Display::None {
            return;
        }
        // Closed, only its first line is shown.
        let closed = el.tag == "details" && el.attr("open").is_none();
        // Without script nothing would ever make them seen: words that wait to be shown.
        if look.opacity < 0.05 && !look.is_free() {
            Rc::make_mut(&mut look).opacity = 1.0;
        }
        if el.tag == "br" {
            let mut br = Bx::new(look, Kind::Break, Vec::new(), None);
            br.at = Some(at);
            out.push(br);
            return;
        }
        let link = match el.tag == "a" && el.attr("href").is_some() {
            true => Some(at),
            false => link,
        };
        let mut kids = Vec::new();
        self.drawn(at, &look, Beside::Before, link, &mut kids);
        for child in &node.children {
            match child {
                Child::Element(inner) => {
                    if !closed || self.dom.nodes[*inner].el.tag == "summary" {
                        self.make(*inner, &look, link, &mut kids);
                    }
                }
                Child::Text(_) if closed => {}
                Child::Text(text) => {
                    kids.push(words(text, &child_of(&look), link));
                }
            }
        }
        self.drawn(at, &look, Beside::After, link, &mut kids);
        if look.display == Display::Contents {
            out.append(&mut kids);
            return;
        }
        if look.display == Display::Inline {
            // Blocks inside part of a line make a block of it.
            let holds = kids.iter().any(|k| k.is_block() && !k.is_aside());
            if holds {
                Rc::make_mut(&mut look).display = Display::Block;
            }
        }
        let sign = if look.item {
            self.sign(at, &look)
        } else {
            None
        };
        let spans = |name: &str| -> u16 {
            let said = el.attr(name).and_then(|v| v.trim().parse().ok());
            said.unwrap_or(1).clamp(1, 100)
        };
        let span = match look.display {
            Display::Cell => (spans("colspan"), spans("rowspan")),
            _ => (1, 1),
        };
        let mut made = finished(look, kids, link);
        made.at = Some(at);
        made.sign = sign;
        made.span = span;
        out.push(made);
    }

    /// What the page draws before or after the element.
    #[inline(never)]
    fn drawn(
        &self,
        at: usize,
        parent: &Look,
        beside: Beside,
        link: Option<usize>,
        out: &mut Vec<Bx>,
    ) {
        let look = self.look(at, parent, Some(beside));
        let Some(content) = &look.content else {
            return;
        };
        if look.display == Display::None {
            return;
        }
        let kids = match content.is_empty() {
            true => Vec::new(),
            false => Vec::from([words(content, &child_of(&look), link)]),
        };
        // An empty one that is part of a line shows nothing but takes its edges.
        out.push(finished(look, kids, link));
    }

    /// The dot or the number of an item.
    #[inline(never)]
    fn sign(&self, at: usize, look: &Look) -> Option<String> {
        match look.sign {
            Sign::None => None,
            Sign::Dot => Some("•".to_string()),
            Sign::Number => {
                let el = |at: usize| self.dom.nodes[at].el;
                let said = |at: usize, name: &str| el(at).attr(name)?.trim().parse::<i32>().ok();
                let mut number = 1;
                let mut before = Some(at);
                loop {
                    let here = before?;
                    if let Some(value) = said(here, "value") {
                        number += value - 1;
                        break;
                    }
                    before = self.dom.nodes[here].before;
                    if before.is_none() {
                        let list = self.dom.nodes[at].parent?;
                        number += said(list, "start").unwrap_or(1) - 1;
                        break;
                    }
                    let counts = before.is_some_and(|b| el(b).tag == "li");
                    number += i32::from(counts);
                }
                Some(format!("{number}."))
            }
        }
    }
}

#[inline(never)]
fn child_of(look: &Look) -> Rc<Look> {
    Rc::new(look.child())
}

/// A box with its children in order: where some are blocks, all are.
#[inline(never)]
fn finished(look: Rc<Look>, kids: Vec<Bx>, link: Option<usize>) -> Bx {
    let outer = matches!(
        look.display,
        Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
    );
    let blocks = kids.iter().any(|k| k.is_block() && !k.is_aside());
    let mut out: Vec<Bx> = Vec::with_capacity(kids.len());
    let row = matches!(look.display, Display::Table | Display::Group | Display::Row);
    if look.display != Display::Inline && (outer || blocks || row) {
        let plain = {
            let mut plain = look.child();
            plain.display = Display::Block;
            Rc::new(plain)
        };
        let mut line: Vec<Bx> = Vec::new();
        let close = |line: &mut Vec<Bx>, out: &mut Vec<Bx>| {
            let line = core::mem::take(line);
            if !line.iter().all(Bx::is_blank) {
                out.push(Bx::new(plain.clone(), Kind::Box, line, None));
            }
        };
        for mut kid in kids {
            // In a row or a grid each element is one of the things placed there.
            let own = kid.is_block()
                || kid.is_aside()
                || (outer && matches!(kid.kind, Kind::Box) && kid.at.is_some())
                || (outer && kid.look.content.is_some());
            if !own {
                line.push(kid);
                continue;
            }
            // What floats among words stays among them.
            if kid.is_aside() && !outer && !line.iter().all(Bx::is_blank) {
                line.push(kid);
                continue;
            }
            close(&mut line, &mut out);
            if !kid.look.is_block() {
                let mut own = (*kid.look).clone();
                own.display = super::look::as_block(own.display);
                kid.look = Rc::new(own);
            }
            out.push(kid);
        }
        close(&mut line, &mut out);
    } else {
        out = kids;
    }
    Bx::new(look, Kind::Box, out, link)
}

pub fn face_of(look: &Look) -> TextFace {
    TextFace::new(look.family, look.italic)
}

/// The width of `text` in parts of a pixel, [`FP`] to each.
pub fn wide(text: &str, look: &Look) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let style = font_style(look.size(), look.bold, look.tracking());
    // The room after the last letter counts too: another word follows it.
    let after = i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000;
    (face_of(look).stack().measure(text, &style) + after as i32).max(0)
}

/// Whole pixels that hold this many parts.
pub fn whole(parts: i32) -> i32 {
    parts.div_euclid(FP) + i32::from(parts.rem_euclid(FP) > 0)
}

/// The words of `text`, measured, with its spaces and line breaks as `look` wants them.
#[inline(never)]
fn words(text: &str, look: &Rc<Look>, link: Option<usize>) -> Bx {
    let written;
    let text = match look.letters {
        Letters::AsWritten => text,
        Letters::Upper => {
            written = text.to_uppercase();
            &written
        }
        Letters::Lower => {
            written = text.to_lowercase();
            &written
        }
        Letters::Capital => {
            let mut start = true;
            let mut out = String::with_capacity(text.len());
            for c in text.chars() {
                match start && c.is_alphanumeric() {
                    true => out.extend(c.to_uppercase()),
                    false => out.push(c),
                }
                start = c.is_whitespace() || (start && !c.is_alphanumeric());
            }
            written = out;
            &written
        }
    };
    let kept = look.spaces == Spaces::Kept;
    if !matches!(look.spaces, Spaces::Kept | Spaces::Lines) || !text.contains('\n') {
        let (words, after) = split(text, look, kept);
        return Bx::new(look.clone(), Kind::Words(words, after), Vec::new(), link);
    }
    // The line breaks count: a stretch of lines with a break between each.
    let mut kids = Vec::new();
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            kids.push(Bx::new(look.clone(), Kind::Break, Vec::new(), None));
        }
        let (words, after) = split(line.trim_end_matches('\r'), look, kept);
        if !words.is_empty() {
            let kind = Kind::Words(words, after);
            kids.push(Bx::new(look.clone(), kind, Vec::new(), link));
        }
    }
    let mut plain = look.child();
    plain.display = Display::Inline;
    Bx::new(Rc::new(plain), Kind::Box, kids, link)
}

/// `c`, or what stands for it where no font has it: a dot for a star or a flower. A tick
/// or a heart says something, and stays.
fn drawable(c: char, look: &Look) -> Option<char> {
    match c {
        '\u{200d}' | '\u{fe00}'..='\u{fe0f}' => None,
        '\u{2720}'..='\u{274b}' if !face_of(look).stack().has_glyph(c) => Some('•'),
        _ => Some(c),
    }
}

fn split(text: &str, look: &Look, kept: bool) -> (Vec<Word>, bool) {
    let holds = look.spaces == Spaces::NoWrap;
    let mut out = Vec::new();
    let mut word = String::new();
    let (mut spaces, mut may, mut letters) = (0u16, false, 0);
    let mut push = |word: &mut String, spaces: &mut u16, may: &mut bool| {
        if !word.is_empty() {
            let text = core::mem::take(word);
            out.push(Word {
                wide: wide(&text, look),
                text,
                spaces: *spaces,
                may: (*may || *spaces > 0) && !holds,
            });
            (*spaces, *may) = (0, false);
        }
    };
    let mut before = ' ';
    for c in text.chars() {
        // Only these divide words; a no-break space is part of one.
        if c.is_ascii_whitespace() {
            if !word.is_empty() {
                push(&mut word, &mut spaces, &mut may);
            }
            letters = 0;
            let more = if c == '\t' && kept { 4 } else { 1 };
            spaces = if kept {
                spaces.saturating_add(more).min(400)
            } else {
                1
            };
            before = ' ';
            continue;
        }
        // After a stroke between letters a new line may begin.
        let stroke = matches!(before, '-' | '–' | '—' | '/') && c.is_alphanumeric() && letters > 1;
        if stroke || letters >= LONG {
            push(&mut word, &mut spaces, &mut may);
            may = true;
            letters = 0;
        }
        if c == '\u{200b}' || c == '\u{ad}' {
            continue;
        }
        let Some(c) = drawable(c, look) else {
            continue;
        };
        word.push(if c == '\u{a0}' { ' ' } else { c });
        letters += 1;
        before = c;
    }
    push(&mut word, &mut spaces, &mut may);
    (out, spaces > 0)
}
