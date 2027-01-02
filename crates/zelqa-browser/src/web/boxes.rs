// SPDX-License-Identifier: Apache-2.0
//! From elements to boxes: what each looks like, its words, and which of them stand in
//! lines and which are blocks.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use zelqa_gfx::{FP, Family, TextFace, Typeface};

use super::dom::{Child, Dom};
use super::drawing;
use super::fields::{self, Control, Fields};
use super::letters::{Fonts, Lettering};
use super::look::{
    Across, Counts, Display, EVEN, Hang, INTER, Letters, LineHeight, Look, Piece, Position, SERIF,
    Sign, Spaces, Window, family, looked,
};
use super::pictures::{Pictures, chosen, said_wide, sharpness, source, waits};
use super::sheet::{Beside, Decl, Holding, Sheets, valid_declarations};
use super::value::{Ink, Len, filled, round};
use super::{signs, ways};
use crate::layout::{Fine, font_style};
use zelqa_draw::Outline;

/// The longest word, in letters, that is measured as one.
const LONG: usize = 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// In parts of a pixel, [`FP`] to each: many words on a line add up.
    pub wide: i32,
    /// Spaces before it; when there are none it may still begin a line where `may`.
    pub spaces: u16,
    /// How much further than its spaces it stands from the word before it, in parts too.
    pub near: i32,
    pub may: bool,
    /// Where a line may end with a stroke after it.
    pub soft: bool,
    /// It goes on from the one before in a word too long to be measured as one: a line
    /// ends between them only where the word would else be out of sight.
    pub glued: bool,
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
    /// For what is drawn beside an element: between which elements it stands.
    pub beside: usize,
    pub link: Option<usize>,
    /// What stands before an item of a list.
    pub sign: Option<String>,
    /// How many columns and rows a cell covers.
    pub span: (u16, u16),
    /// How wide the columns of a table are said to be, apart from its cells.
    pub columns: Vec<Len>,
    /// The `<col>`s and their groups: which element, the first column and how many, and how
    /// it looks.
    pub cols: Vec<(usize, usize, usize, Rc<Look>)>,
    /// How its mark looks, when the page says that by itself.
    pub marker: Option<Rc<Look>>,
    /// A picture: its shape is that of what it holds, whatever its edges.
    pub replaced: bool,
    /// One of them that the page gave neither width nor height.
    pub natural: bool,
    /// How wide the picture is by itself, in CSS pixels; 0 when it is not shown.
    pub natural_wide: i32,
    /// A drawing with a shape and no size: it fills a block, and takes nothing in a row.
    pub sizeless: bool,
    /// The least and the most width it could want, once found out.
    pub wants: Cell<Option<(i32, i32)>>,
    /// The lines of a table whose cells share them, once found out.
    pub joined: RefCell<Option<Rc<super::joined::Joined>>>,
}

impl Bx {
    fn new(look: Rc<Look>, kind: Kind, kids: Vec<Bx>, link: Option<usize>) -> Self {
        Bx {
            look,
            kind,
            kids,
            at: None,
            beside: usize::MAX,
            link,
            sign: None,
            span: (1, 1),
            columns: Vec::new(),
            cols: Vec::new(),
            marker: None,
            replaced: false,
            natural: false,
            natural_wide: 0,
            sizeless: false,
            wants: Cell::new(None),
            joined: RefCell::new(None),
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

    /// About how many letters there are in it.
    fn letters(&self, depth: usize) -> usize {
        let own = match &self.kind {
            Kind::Words(words, _) => words.iter().map(|w| w.text.len() + 1).sum(),
            _ => 0,
        };
        let inner = self.kids.iter().filter(|k| !k.look.is_free() && depth < 20);
        own + inner.map(|k| k.letters(depth + 1)).sum::<usize>()
    }

    pub fn is_blank(&self) -> bool {
        match &self.kind {
            // Spaces that do not count make no word: one of spaces alone is held together
            // by the page itself.
            Kind::Words(words, _) => {
                let kept = self.look.spaces.kept();
                let none = |w: &Word| w.text.is_empty() || (kept && w.text.trim().is_empty());
                words.iter().all(none)
            }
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
center, fieldset, legend, menu, dir, xmp, listing, plaintext, hgroup, search, dialog, optgroup, option { display: block }
head, script, style, meta, link, title, template, noembed, noframes, param, source, track,
datalist, area, base, dialog:not([open]) { display: none }
body { margin: 8px }
li { display: list-item } slot { display: contents }
table { display: table; border-spacing: 2px; box-sizing: border-box } thead { display: table-header-group } tbody { display: table-row-group } tfoot { display: table-footer-group }
caption { display: table-caption; text-align: center }
table[rules] { border-collapse: collapse } table[rules]:not([border]):not([frame]) { border-style: hidden }
table:is([rules=none i],[rules=rows i],[rules=cols i],[rules=groups i]) > * > tr > * { border-style: none }
table[rules=all i]:not([border]) > * > tr > * { border: 1px solid } table[rules=rows i] > * > tr { border: solid; border-width: 1px 0 }
table[rules=cols i] > * > tr > * { border: solid; border-width: 0 1px } table[rules=groups i] > * { border: solid; border-width: 1px 0 }
table[frame]:not([frame=void i]) { border: 1px outset } table[frame=void i] { border-style: hidden }
table[frame=above i] { border-style: outset hidden hidden } table[frame=below i] { border-style: hidden hidden outset } table[frame=hsides i] { border-style: outset hidden }
table[frame=lhs i] { border-style: hidden hidden hidden outset } table[frame=rhs i] { border-style: hidden outset hidden hidden } table[frame=vsides i] { border-style: hidden outset }
tr { display: table-row } td, th { display: table-cell; padding: 1px; vertical-align: middle }
td[valign=top], th[valign=top] { vertical-align: top } td[valign=bottom], th[valign=bottom] { vertical-align: bottom }
th { font-weight: bold } ::placeholder { color: #757575 }
col { display: table-column } colgroup { display: table-column-group }
p, blockquote, ul, ol, dl, figure, pre, menu, dir, xmp, listing { margin: 1em 0 }
blockquote, figure { margin-left: 40px; margin-right: 40px }
ul, ol, menu, dir { padding-inline-start: 40px } ul, menu, dir { list-style: disc } ol { list-style: decimal }
ol[type=a] { list-style: lower-alpha } ol[type=A] { list-style: upper-alpha }
ol[type=i] { list-style: lower-roman } ol[type=I] { list-style: upper-roman }
ul ul, ul ol, ol ul, ol ol { margin: 0 } ul ul, ol ul { list-style: circle } ul ul ul, ul ol ul, ol ul ul, ol ol ul { list-style: square }
q::before { content: open-quote } q::after { content: close-quote }
dd { margin-inline-start: 40px }
h1 { font-size: 2em; margin: .67em 0; font-weight: bold } h2 { font-size: 1.5em; margin: .83em 0; font-weight: bold }
h3 { font-size: 1.17em; margin: 1em 0; font-weight: bold } h4 { margin: 1.33em 0; font-weight: bold }
h5 { font-size: .83em; margin: 1.67em 0; font-weight: bold } h6 { font-size: .67em; margin: 2.33em 0; font-weight: bold }
hr { overflow: hidden; border: 1px inset #eee; margin: .5em auto } hr:not([color]) { color: #808080 } hr[noshade], hr[color] { border: 1px solid; background: currentcolor }
marquee { display: inline-block; width: 100%; overflow: hidden }
b, strong { font-weight: bold } i, em, cite, dfn, var, address { font-style: italic }
u, ins { text-decoration: underline } s, strike, del { text-decoration: line-through }
a[href] { color: #1a56c4; text-decoration: underline }
code, kbd, samp, tt, pre, xmp, listing, plaintext { font-family: monospace }
pre, xmp, listing, plaintext { white-space: pre }
small { font-size: .83em } rt { font-size: 50%; line-height: normal } rp { display: none } big { font-size: 1.2em }
sub { vertical-align: sub; font-size: .8333em } sup { vertical-align: super; font-size: .8333em }
center { text-align: center } center table, div[align=center] table, td[align=center] table { text-align: start }
center > table, center > div, div[align=center] > table, div[align=center] > div,
td[align=center] > table { margin-left: auto; margin-right: auto } mark { background: #ffef7a; color: #000 }
fieldset { border: 2px groove #efefef; padding: .35em .75em .625em; margin: 0 2px }
iframe { border: 2px inset #eee } iframe[frameborder='0'], iframe[frameborder=no] { border: 0 }
video { object-fit: contain }
br[clear=all i], br[clear=both i] { clear: both } br[clear=left i] { clear: left } br[clear=right i] { clear: right }
option { padding: 0 2px 1px; min-height: 1.2em }
legend { width: fit-content; padding: 0 2px } legend[align=center] { margin: 0 auto } legend[align=right] { margin-left: auto }
progress, meter { display: inline-block; box-sizing: border-box; width: 10em; height: 1em; vertical-align: -.2em }
meter { width: 5em }
dialog { position: absolute; left: 0; right: 0; width: fit-content; height: fit-content; margin: auto; border: solid;
  padding: 1em; background: #fff; color: #000 }
[popover] { position: fixed; inset: 0; width: fit-content; height: fit-content; margin: auto; border: solid;
  padding: .25em; overflow: auto; background: #fff; color: #000; z-index: 2147483647 }
[popover]:not(:popover-open) { display: none }
dialog:modal { position: fixed; top: 0; bottom: 0; overflow: auto; max-width: calc(100% - 6px - 2em);
  max-height: calc(100% - 6px - 2em); z-index: 2147483647; box-shadow: 0 0 0 4000px rgba(0, 0, 0, .1) }
button { display: inline-block; box-sizing: border-box; padding: 1px 6px; border: 2px outset #767676; border-radius: 3px;
  background: #efefef; color: #000; text-align: center; font-size: 13.333px; line-height: normal }
details > summary:first-of-type { display: list-item; list-style: disclosure-closed inside }
details[open] > summary:first-of-type { list-style-type: disclosure-open }
[hidden] { display: none } annotation, annotation-xml { display: none }
input { border: 2px inset #767676 } textarea, select { border: 1px solid #767676 }
input, textarea, select { display: inline-block; border-radius: 3px;
  background: #fff; color: #000; font-size: 13.333px; font-weight: normal; text-align: start; text-indent: 0;
  line-height: normal; padding: 1px 2px; overflow: hidden; white-space: nowrap }
textarea { padding: 2px; white-space: pre-wrap; font-family: monospace }
select { box-sizing: border-box; padding: 0 }
input[type=file] { border: 0; padding: 0; background: transparent }
input[type=submit], input[type=button], input[type=reset], input::file-selector-button { padding: 1px 6px;
  box-sizing: border-box; background: #efefef; text-align: center }
input::file-selector-button { display: inline-block; border: 2px outset #767676; border-radius: 3px; color: #000;
  margin-right: 4px }
input[type=checkbox], input[type=radio] { border: 0; background: transparent; box-sizing: border-box; padding: 0; margin: 3px 3px 3px 4px }
input[type=radio] { border-radius: 50% } input[type=search] { box-sizing: border-box }
input[type=range] { border: 0; background: transparent; padding: 0; margin: 2px }
input[type=image] { border: 0; padding: 0; background: transparent }
input[type=color] { box-sizing: border-box; padding: 5px; width: 50px; height: 27px; background: #efefef }
input[type=hidden] { display: none }
input:focus-visible, textarea:focus-visible, select:focus-visible, button:focus-visible {
  outline: 2px solid #0b57d0; outline-offset: 1px }
input:disabled, textarea:disabled { color: #545454; background: rgba(239, 239, 239, .3);
  border-color: #c9c9c9 }
button:disabled, input[type=submit]:disabled, input[type=button]:disabled, input[type=reset]:disabled {
  color: rgba(16, 16, 16, .3); background: #efefef; border-color: #c9c9c9 }
select:disabled { opacity: .7 }
";

#[derive(Debug)]
pub struct Maker<'a> {
    pub dom: &'a Dom<'a>,
    pub plain: &'a Sheets,
    pub sheets: &'a Sheets,
    pub holding: &'a Holding,
    pub fonts: &'a Rc<Fonts>,
    pub pictures: &'a Pictures,
    /// What has been written and chosen in its fields.
    pub fields: &'a Fields,
    /// How wide its fields came to be when the page was laid out before.
    pub widths: &'a BTreeMap<usize, i32>,
    /// Set when a field with something in it has a width that is only known by that.
    pub unsure: Cell<bool>,
    /// The drawings of the page, by the place of their `<svg>`.
    pub drawings: &'a RefCell<BTreeMap<usize, Rc<Look>>>,
    /// The elements by their `id`, found out when a drawing first asks.
    pub ids: RefCell<Option<BTreeMap<String, usize>>>,
    /// The outlines of drawings read so far, and how many steps more there may be.
    pub outlines: RefCell<BTreeMap<usize, Rc<Outline>>>,
    pub steps_left: Cell<usize>,
    pub walked: Cell<usize>,
    /// The parts of elements that the page speaks of, of those that are seldom spoken of.
    pub parts: Vec<Beside>,
    /// The looks made last.
    pub last: RefCell<Vec<Rc<Look>>>,
    /// What the page counts, the innermost last.
    pub counted: RefCell<Vec<(String, i32)>>,
    /// Where those of the elements now being gone through begin.
    pub level: Cell<usize>,
    pub window: Window,
}

impl Maker<'_> {
    /// How element `at` looks, whose parent looks like `parent`.
    ///
    /// Out of line, as all that boxes inside boxes do not need while they are made: a look
    /// is large, and pages are deep.
    #[inline(never)]
    pub fn look(&self, at: usize, parent: &Look, beside: Option<Beside>) -> Rc<Look> {
        self.look_and_more(at, parent, beside).0
    }

    /// As [`look`](Self::look), with what is said of it since something is on its way.
    pub fn look_and_more(
        &self,
        at: usize,
        parent: &Look,
        beside: Option<Beside>,
    ) -> (Rc<Look>, Vec<Decl>) {
        let mut said = self
            .plain
            .matching(self.dom, at, &Holding::default(), beside);
        said.extend(self.sheets.matching(self.dom, at, self.holding, beside));
        let el = self.dom.nodes[at].el;
        let own = match (beside, el.attr("style")) {
            (None, Some(style)) => valid_declarations(style),
            _ => Vec::new(),
        };
        if beside.is_some() && said.is_empty() {
            return (Rc::new(Look::first()), Vec::new());
        }
        let mut window = self.window;
        if let Some(held) = self.held_by(at) {
            window.held = held;
        }
        // A picture is as large as the source that was taken for it says, when that does.
        let taken = (el.tag == "img" && beside.is_none())
            .then(|| chosen(self.dom, at, (self.window.wide, self.window.high)))
            .filter(|t| t.attr("width").is_some() || t.attr("height").is_some());
        let sized = taken.filter(|t| !core::ptr::eq(*t, el)).map(|taken| {
            let mut sized = el.clone();
            sized.attrs.retain(|a| a.0 != "width" && a.0 != "height");
            let of = taken
                .attrs
                .iter()
                .filter(|a| a.0 == "width" || a.0 == "height");
            sized.attrs.extend(of.cloned());
            sized
        });
        let el = sized.as_ref().unwrap_or(el);
        let asked = super::looks::Asked::of(el, &said, &own, &window, beside);
        let known = asked.as_ref().and_then(|asked| {
            let mut known = self.fields.known.borrow_mut();
            known.looks.find(asked, parent)
        });
        if let Some(known) = known {
            return (known, Vec::new());
        }
        let mut look = looked(el, parent, &said, &own, &window);
        let mut more = Vec::new();
        // One that moves looks another way each time.
        let look_is_still = look.moving.is_none();
        if look.moving.is_some() {
            let all = || said.iter().flat_map(|s| s.iter()).chain(&own);
            let say = |name: &str| {
                let own = all().filter(|d| d.name == name);
                let d = own.max_by_key(|d| d.important)?;
                match d.value.contains("var(") {
                    true => filled(&d.value, &look.names),
                    false => Some(d.value.clone()),
                }
            };
            // An element of a page without scripts has no number of its own.
            let key = match el.key {
                0 => at as u32 | 1 << 31,
                key => key,
            };
            more = self
                .fields
                .moves
                .say((key, beside), &look, &say, self.sheets);
            if !more.is_empty() {
                let own: Vec<Decl> = own.iter().chain(&more).cloned().collect();
                look = looked(el, parent, &said, &own, &window);
            }
        }
        if !self.sheets.faces.is_empty() {
            look.own = self.lettering(&look);
        }
        let own = look.own.as_ref().and_then(Lettering::tall);
        look.tall = own.unwrap_or(match look.family {
            Family::Serif => SERIF,
            Family::Mono => EVEN,
            _ => INTER,
        });
        if look.hang == Hang::Middle && look.display == Display::Inline {
            // Its middle is at that of the small letters around it.
            let (over, under, _) = look.tall();
            let high = look.line_height();
            let middle = over + (high - over - under).div_euclid(2) - high / 2;
            look.raised = parent.raised + super::value::round(parent.middle()) - middle;
        }
        let (look, still) = (self.shared(look), look_is_still);
        if let Some(asked) = asked.filter(|_| still) {
            let mut known = self.fields.known.borrow_mut();
            known.looks.keep(asked, parent, &look);
        }
        (look, more)
    }

    /// The width of the box `at` stands in that others measure themselves by.
    fn held_by(&self, at: usize) -> Option<f32> {
        let boxes = self.holding.boxes()?;
        let mut up = self.dom.nodes[at].parent;
        while let Some(at) = up {
            if let Some(held) = boxes.get(&at) {
                return Some(held.0);
            }
            up = self.dom.nodes[at].parent;
        }
        None
    }

    /// `look`, held once for elements that look the same and stand near each other: it is
    /// large, and long pages have many of them.
    fn shared(&self, look: Look) -> Rc<Look> {
        let mut last = self.last.borrow_mut();
        if let Some(same) = last.iter().find(|l| ***l == look) {
            return same.clone();
        }
        let own = Rc::new(look);
        if last.len() >= 12 {
            last.remove(0);
        }
        last.push(own.clone());
        own
    }

    fn lettering(&self, look: &Look) -> Option<Lettering> {
        lettering(self.fonts, self.sheets, look)
    }

    /// The boxes of element `at`: most often one.
    pub fn make(&self, at: usize, parent: &Look, link: Option<usize>, out: &mut Vec<Bx>) {
        let node = &self.dom.nodes[at];
        let el = node.el;
        let mut look = self.look(at, parent, None);
        if matches!(
            look.display,
            Display::None | Display::Column | Display::Columns
        ) {
            return;
        }
        if el.tag == "button" {
            Rc::make_mut(&mut look).control = true;
        }
        // Closed, only its first line is shown.
        let closed = el.tag == "details" && el.attr("open").is_none();
        // Without script nothing would ever make them seen: words that wait to be shown.
        if look.opacity < 0.05 && !look.is_free() && !self.fields.moves.scripted.get() {
            Rc::make_mut(&mut look).opacity = 1.0;
        }
        if el.tag == "wbr" {
            // Nothing, before which a new line may begin.
            let empty = Word {
                text: String::new(),
                wide: 0,
                spaces: 0,
                may: !look.spaces.holds(),
                soft: false,
                glued: false,
                near: 0,
            };
            out.push(Bx::new(
                look,
                Kind::Words(Vec::from([empty]), false),
                Vec::new(),
                link,
            ));
            return;
        }
        // One whose picture does not come has something else in it to be seen.
        let pictured = super::pictures::is_pictured(el) && {
            let window = (self.window.wide, self.window.high);
            let from = source(el, window);
            from.is_some_and(|s| !matches!(self.pictures.is_here(s), Some(None)))
        };
        if pictured
            || matches!(
                el.tag.as_str(),
                "img" | "canvas" | "iframe" | "video" | "embed"
            )
            || el.tag == "input" && fields::control(el).is_none()
        {
            self.picture(at, look, link, out);
            return;
        }
        if el.tag == "svg" {
            self.drawn_picture(at, look, link, out);
            return;
        }
        if matches!(el.tag.as_str(), "progress" | "meter") && !look.bare {
            let own = el.attr("style").map(valid_declarations).unwrap_or_default();
            let said = self.sheets.matching(self.dom, at, self.holding, None);
            let mut said = said.into_iter().flat_map(|s| s.iter()).chain(&own);
            if said.any(|d| d.name.starts_with("background") || d.name.starts_with("border")) {
                Rc::make_mut(&mut look).bare = true;
            }
        }
        if el.tag == "ruby" && look.display == Display::Inline {
            self.ruby(at, &look, link, out);
            return;
        }
        if fields::is_list(el) {
            self.list(at, look, out);
            return;
        }
        if let Some(kind) = fields::control(el).filter(|_| el.tag != "button") {
            self.control(at, kind, look, link, out);
            return;
        }
        if el.tag == "br" {
            let mut br = Bx::new(look, Kind::Break, Vec::new(), None);
            br.at = Some(at);
            out.push(br);
            return;
        }
        // The words of a label are pressed as its field is.
        let link = match el.tag == "a" && el.attr("href").is_some()
            || el.tag == "label" && link.is_none()
        {
            true => Some(at),
            false => link,
        };
        self.count(&look);
        // What is counted from here in ends with this element.
        let open = self.counted.borrow().len();
        let level = self.level.replace(open);
        let mut kids = Vec::new();
        // All its own words look the same.
        let mut inner: Option<Rc<Look>> = None;
        let mut sign = None;
        if let (true, Sign::Arrow(open)) = (look.item, look.sign) {
            kids.extend(self.arrow(at, &look, open));
        } else if look.item {
            sign = self.sign(at, &look);
            if let Some(own) = sign.take_if(|_| look.sign_inside) {
                let plain = look.sign_said.is_none() && own == "•";
                match plain {
                    // As far from the words as in other browsers.
                    true => {
                        let mut mark = look.child();
                        let wide = wide("• ", &mark) as f32 / FP as f32;
                        mark.margin[1] = Len::px((look.px * 1.375 - wide).max(0.0));
                        let mut own = child_of(&look);
                        if matches!(look.sign, Sign::Dot | Sign::Ring | Sign::Square) {
                            Rc::make_mut(&mut own).shaped = true;
                        }
                        let words = self.words("• ", &own, link);
                        kids.push(Bx::new(Rc::new(mark), Kind::Box, Vec::from([words]), link));
                    }
                    false => kids.push(self.words(&format!("{own} "), &child_of(&look), link)),
                }
            }
        }
        self.drawn(at, &look, Beside::Before, link, &mut kids);
        // What can be opened begins with what it is called, wherever that is said.
        let called = (el.tag == "details").then(|| {
            let mut all = node.children.iter().filter_map(|c| match c {
                Child::Element(one) => Some(*one),
                Child::Text(_) => None,
            });
            all.find(|&one| self.dom.nodes[one].el.tag == "summary")
        });
        match called {
            Some(Some(summary)) => self.make(summary, &look, link, &mut kids),
            Some(None) => {
                let mut own = look.child();
                own.display = Display::Block;
                let own = Rc::new(own);
                let mut words: Vec<Bx> = self.arrow(at, &own, !closed).into_iter().collect();
                words.push(self.words("Detaljer", &child_of(&own), link));
                let mut made = finished(own, words, link);
                made.at = Some(at);
                kids.push(made);
            }
            None => {}
        }
        for child in &node.children {
            match child {
                Child::Element(inner) => {
                    if !closed && called != Some(Some(*inner)) {
                        self.make(*inner, &look, link, &mut kids);
                    }
                }
                Child::Text(_) if closed => {}
                Child::Text(text) => {
                    let own = inner.get_or_insert_with(|| self.shared(look.child()));
                    kids.push(self.words(text, own, link));
                }
            }
        }
        if !matches!(look.display, Display::Inline | Display::Contents)
            && let Some(own) = self.part(at, &look, Beside::Letter)
        {
            first_letter(&mut kids, &own, link);
        }
        self.drawn(at, &look, Beside::After, link, &mut kids);
        self.counted.borrow_mut().truncate(open);
        self.level.set(level);
        if look.display == Display::Contents {
            out.append(&mut kids);
            return;
        }
        if look.display == Display::Inline {
            kids = in_tables(&look, kids);
            // Blocks inside part of a line make a block of it.
            let holds = kids.iter().any(|k| k.is_block() && !k.is_aside());
            if holds {
                // Its words have moved and faded by themselves.
                let own = Rc::make_mut(&mut look);
                own.display = Display::Block;
                own.faint = 1.0;
                // Its blocks stand in the box around it, and by which way words go there.
                own.leftward = parent.leftward;
                own.inset = [const { Len::Auto }; 4];
            }
            // What stands free in a few words is placed by those, as by a box.
            let free = kids.iter().any(|k| k.look.is_free());
            let short = || kids.iter().map(|k| k.letters(0)).sum::<usize>() < 40;
            if !holds
                && free
                && look.position == super::look::Position::Moved
                && look.drift == (0, 0)
                && short()
            {
                let own = Rc::make_mut(&mut look);
                own.display = Display::InlineBlock;
                own.faint = 1.0;
            }
        }
        let spans = |name: &str| -> u16 {
            let said = el.attr(name).and_then(|v| v.trim().parse().ok());
            said.unwrap_or(1)
        };
        let span = match look.display {
            Display::Cell => {
                // None at all is as many as there are.
                let rows = match spans("rowspan") {
                    0 => u16::MAX - 1,
                    rows => rows.min(u16::MAX - 1),
                };
                (spans("colspan").clamp(1, 1000), rows)
            }
            _ => (1, 1),
        };
        let mut made = finished(look, kids, link);
        made.at = Some(at);
        if sign.is_some() {
            made.marker = self.part(at, &made.look, Beside::Marker);
        }
        made.sign = sign;
        made.span = span;
        if el.tag == "table" {
            (made.columns, made.cols) = self.columns(at, &made.look);
        }
        out.push(made);
    }

    /// An `<img>`: a box as large as its picture unless the page says otherwise. Until
    /// the picture is here, or when it never comes, it holds what the page calls it.
    #[inline(never)]
    fn picture(&self, at: usize, mut look: Rc<Look>, link: Option<usize>, out: &mut Vec<Bx>) {
        let el = self.dom.nodes[at].el;
        // One that a script would put in, with the same picture for those without it
        // right after, is that one.
        let window = (self.window.wide, self.window.high);
        let taken = chosen(self.dom, at, window);
        let from = source(taken, window);
        let later = el.attr("data-src").is_some() && from == el.attr("data-src");
        if later && self.followed_by_noscript(at) {
            return;
        }
        // One that may wait is asked for when it is known where it stands.
        let here = from.and_then(|s| match waits(el) {
            true => self.pictures.have(s),
            false => self.pictures.get(s),
        });
        // As wide as the page says it is shown, where the file was one of a set.
        let set = from.filter(|_| from != el.attr("src") && !later);
        let said_wide = set.and_then(|_| said_wide(taken, window));
        let sharp = sharpness(taken, window);
        let own = Rc::make_mut(&mut look);
        let in_line = own.display == Display::Inline;
        if in_line {
            own.display = Display::InlineBlock;
        }
        let mut kids = Vec::new();
        let pictured =
            matches!(el.tag.as_str(), "img" | "input") || super::pictures::is_pictured(el);
        if !pictured {
            // As large as it says, or as they are; its shape is its own.
            let said = |name: &str, or: f32| {
                // Whatever stands after the number says nothing.
                let v = el.attr(name).and_then(|v| super::value::number(v.trim()));
                v.map(|v| v.0).filter(|v| *v >= 0.0).unwrap_or(or)
            };
            let (w, h) = (said("width", 300.0), said("height", 150.0));
            let mut own = own.clone();
            if own.width.is_auto() && own.height.is_auto() {
                (own.width, own.height) = (Len::px(w), Len::px(h));
            } else if el.tag == "iframe" {
                // A page has no shape of its own.
                if own.width.is_auto() {
                    own.width = Len::px(w);
                }
                if own.height.is_auto() {
                    own.height = Len::px(h);
                }
            } else if own.width.is_auto() || own.height.is_auto() || own.height.is_share() {
                own.ratio = own.ratio.or((w > 0.0 && h > 0.0).then(|| w / h));
            }
            let mut made = finished(Rc::new(own), kids, link);
            made.at = Some(at);
            made.replaced = true;
            made.natural_wide = w as i32;
            out.push(made);
            return;
        }
        let shown = here.is_some();
        let natural = shown && own.width.is_auto() && own.height.is_auto();
        let natural_wide = here.as_ref().map_or(0, |pix| match (said_wide, sharp) {
            (Some(w), _) => w as i32,
            (None, Some(sharp)) => round(pix.wide as f32 / sharp).max(1),
            _ => pix.wide,
        });
        // Until it is here, the page may still have said what shape it has.
        let said = |name: &str| {
            let v = taken.attr(name).or(el.attr(name))?;
            let v = v.trim().parse::<f32>().ok()?;
            (v >= 1.0).then_some(v)
        };
        let shape = said("width").zip(said("height")).map(|(w, h)| w / h);
        match here {
            Some(pix) => {
                let shape = pix.w as f32 / pix.h as f32;
                if own.width.is_auto() && own.height.is_auto() {
                    own.width = Len::px(natural_wide as f32);
                    // One that may not be so high is narrower, to keep its shape.
                    if let Some(high) = own.most[1].size(None) {
                        own.width = Len::px((natural_wide as f32).min(high as f32 * shape));
                    }
                }
                // A height that is a share of nothing is as none, and the picture
                // keeps its shape.
                if own.width.is_auto() || own.height.is_auto() || own.height.is_share() {
                    own.ratio = own.ratio.or(Some(shape));
                }
            }
            None => {
                let mut name = el.attr("alt").unwrap_or("").replace('\u{ad}', "");
                // A picture that is a link must leave something to click. One that is
                // said to have no name, and has a size, is an empty box of that size.
                let mute =
                    el.attr("alt") == Some("") && !own.width.is_auto() && !own.height.is_auto();
                if name.trim().is_empty() && link.is_some() && !mute {
                    name = el.attr("title").unwrap_or("bilde").to_string();
                }
                // While it is on its way nothing stands in its place; when it does not
                // come its name does, after a sign that something is missing.
                let gone = from.is_some_and(|s| matches!(self.pictures.is_here(s), Some(None)));
                let sizeless = own.width.is_auto() && own.height.is_auto();
                own.ratio = own.ratio.or(shape);
                // What it is called is kept inside a box that has a size of its own.
                if !own.width.is_auto() || !own.height.is_auto() || own.ratio.is_some() {
                    own.cut = true;
                }
                let inner = child_of(own);
                let quiet = name.trim().is_empty();
                if gone
                    && !mute
                    && matches!(el.tag.as_str(), "img" | "input")
                    && !(quiet && el.attr("alt") == Some(""))
                {
                    kids.push(missing(&inner));
                }
                if !quiet && (gone || link.is_some()) {
                    kids.push(self.words(name.trim(), &inner, link));
                }
                // One in a line with a name is no more than its words then.
                // Pages of the older kind keep the room they have said for it.
                let kept = own.old && !own.width.is_auto() && !own.height.is_auto();
                if in_line && gone && !quiet && !kept && el.tag == "img" {
                    (own.width, own.height) = (Len::Auto, Len::Auto);
                    own.ratio = None;
                    own.cut = false;
                    let mut made = finished(look, kids, link);
                    made.at = Some(at);
                    out.push(made);
                    return;
                }
                let nameless = gone && el.attr("alt") == Some("") && el.tag == "img";
                if kids.is_empty() && (sizeless || nameless && !mute && own.ratio.is_none()) {
                    (own.width, own.height) = (Len::ZERO, Len::ZERO);
                } else if quiet
                    && in_line
                    && kids.len() == 1
                    && (own.width.is_auto() || own.height.is_auto())
                {
                    own.ratio = None;
                    (own.width, own.height) = (Len::px(16.0), Len::px(16.0));
                    own.cut = true;
                }
            }
        }
        let mut made = finished(look, kids, link);
        made.at = Some(at);
        made.replaced = shown;
        made.natural = natural;
        made.natural_wide = natural_wide;
        made.replaced |= !shown && shape.is_some();
        out.push(made);
    }

    /// What the rules say of element `at`, for what its look does not hold.
    pub fn said(&self, at: usize) -> Vec<&Rc<[super::sheet::Decl]>> {
        let mut said = self.plain.matching(self.dom, at, &Holding::default(), None);
        said.extend(self.sheets.matching(self.dom, at, self.holding, None));
        said
    }

    /// An `<svg>`: a box of the size it says, or of its shape as wide as there is room.
    #[inline(never)]
    fn drawn_picture(&self, at: usize, mut look: Rc<Look>, link: Option<usize>, out: &mut Vec<Bx>) {
        let el = self.dom.nodes[at].el;
        // What is in it is read when it is known how large it is shown.
        self.drawings.borrow_mut().insert(at, look.clone());
        let own = Rc::make_mut(&mut look);
        if own.display == Display::Inline {
            own.display = Display::InlineBlock;
        }
        let shape = drawing::view_box(el).map(|[_, _, w, h]| w / h);
        let mut natural_wide = 0;
        let mut sizeless = false;
        if own.width.is_auto() && own.height.is_auto() {
            match shape {
                Some(_) => {
                    own.width = Len::Sum(0.0, 100.0);
                    sizeless = true;
                }
                None => {
                    (own.width, own.height) = (Len::px(300.0), Len::px(150.0));
                    natural_wide = 300;
                }
            }
        } else if shape.is_none() {
            if own.width.is_auto() {
                own.width = Len::px(300.0);
                natural_wide = 300;
            }
            if own.height.is_auto() {
                own.height = Len::px(150.0);
            }
        }
        own.ratio = own.ratio.or(shape);
        let mut made = finished(look, Vec::new(), link);
        made.at = Some(at);
        made.replaced = true;
        made.natural_wide = natural_wide;
        made.sizeless = sizeless;
        out.push(made);
    }

    /// A field of a form: a box like any other, which the page may style, holding what
    /// is written or chosen in it.
    #[inline(never)]
    fn control(
        &self,
        at: usize,
        kind: Control,
        mut look: Rc<Look>,
        link: Option<usize>,
        out: &mut Vec<Bx>,
    ) {
        if kind == Control::Hidden {
            return;
        }
        let el = self.dom.nodes[at].el;
        let unsized_by_page =
            look.width.is_auto() && !matches!(kind, Control::Tick | Control::Radio);
        let own = Rc::make_mut(&mut look);
        if own.display == Display::Inline {
            own.display = Display::InlineBlock;
        }
        // An area stands in a line by its foot, as one with more in it than is seen would
        // else be placed by words that are not.
        own.control = !matches!(
            kind,
            Control::Tick | Control::Radio | Control::Area | Control::Slide
        );
        // One that shows what is chosen in it has room for its arrow, beside what the page
        // says, and its words stand as they would alone.
        if kind == Control::Choice && !own.bare {
            for (pad, more) in own.padding.iter_mut().zip([1.0, 17.0, 1.0, 3.0]) {
                *pad = match pad {
                    Len::Sum(v, share) => Len::Sum(*v + more, *share),
                    _ => Len::px(pad.exact(0.0) + more),
                };
            }
            own.line = LineHeight::Normal;
            // One the page makes smaller than that has less of it.
            for (size, sides) in [(&own.width, [1, 3]), (&own.height, [0, 2])] {
                let Some(mut left) = size.size(None).filter(|_| own.border_box) else {
                    continue;
                };
                left -= sides.iter().map(|&n| own.border[n]).sum::<i32>();
                for n in sides {
                    let pad = own.padding[n].size(None).unwrap_or(0).min(left.max(0));
                    own.padding[n] = Len::px(pad as f32);
                    left -= pad;
                }
            }
        }
        let edge = |own: &Look, n: usize| own.padding[n].size(None).unwrap_or(0) + own.border[n];
        // To the part of a pixel, which counts for how high it is.
        let exact = |n: usize| match own.padding[n].is_share() {
            true => own.border[n] as f32,
            false => own.padding[n].exact(0.0) + own.border[n] as f32,
        };
        let is_file = el.tag == "input" && fields::kind_of(el) == "file";
        let down = if own.border_box {
            exact(0) + exact(2)
        } else {
            0.0
        };
        let across = if own.border_box {
            edge(own, 1) + edge(own, 3)
        } else {
            0
        };
        let said = |name: &str, or: f32| {
            let v = el.attr(name).and_then(|v| v.trim().parse::<f32>().ok());
            v.filter(|v| *v >= 1.0).unwrap_or(or).min(200.0)
        };
        // It stands on the line by its own foot, not by the room under it.
        if kind == Control::Slide {
            own.lift -= own.margin[2].exact(0.0);
        }
        // The words of a field have room for their letters, whatever the page says.
        if matches!(kind, Control::Line(_)) {
            let (over, under, between) = own.tall();
            if own.line_exact() < (over + under + between) as f32 {
                own.line = LineHeight::Normal;
            }
        }
        let line = own.line_exact().max(1.0);
        // Room for so many letters of middling width, and the last may be the widest.
        let [middling, widest] = own
            .own
            .as_ref()
            .and_then(super::letters::Lettering::broad)
            .unwrap_or(match own.family {
                Family::Serif => [0.401, 2.6],
                Family::Mono => [0.6, 0.6],
                // The sizes fields have in other browsers, whatever letters stand in them.
                _ => [0.441, 2.665],
            })
            .map(|w| w * own.px);
        let middling = middling.max(super::value::round(middling) as f32);
        let holds = |letters: f32| {
            let last = (super::value::round(widest) as f32 - middling).max(0.0);
            super::value::whole(letters * middling + last) as f32
        };
        let px = own.px;
        let mut kids = Vec::new();
        // What it would be, for one that asks for a share of what is around it.
        let mut natural_wide = 0;
        match kind {
            Control::Tick | Control::Radio => {
                // One the page does not draw by itself is a small square or round,
                // which is painted whatever the page says of edges and grounds.
                if !own.bare {
                    own.border = [0; 4];
                    own.padding = core::array::from_fn(|_| Len::px(0.0));
                    own.paper = Ink::NONE;
                    own.blends.clear();
                    own.shades.clear();
                }
                // It stands on the line by its own foot, not by the room under it.
                own.lift -= own.margin[2].exact(0.0);
                if own.width.is_auto() {
                    own.width = Len::px(13.0);
                }
                if own.height.is_auto() {
                    own.height = Len::px(13.0);
                }
            }
            _ => {
                // One to slide along is as long as it is, unless it is stretched.
                if kind == Control::Slide {
                    natural_wide = 129;
                    if own.width.is_auto() {
                        own.width = Len::px(129.0);
                    }
                    if own.height.is_auto() {
                        own.height = Len::px(16.0);
                    }
                }
                let rows = if kind == Control::Area {
                    said("rows", 2.0)
                } else {
                    1.0
                };
                if own.width.is_auto() || own.width.is_share() {
                    let room = match kind {
                        // One for a day or a time is as wide as what is written in it.
                        Control::Line(_) => Some(match el.attr("type") {
                            Some("date") => px * 8.87,
                            Some("time") => px * 6.6,
                            Some("datetime-local") => px * 14.12,
                            Some("month") => px * 10.45,
                            Some("week") => px * 9.77,
                            // One for numbers has room for the longest there may be.
                            Some("number") if numbers(el).is_some() => {
                                holds(numbers(el).unwrap_or(0) as f32) + 15.0
                            }
                            _ => holds(said("size", 20.0)),
                        }),
                        Control::Plain if is_file => Some(px * 21.45),
                        // With the room a bar to scroll it by takes.
                        Control::Area => {
                            Some(super::value::whole(said("cols", 20.0) * middling) as f32 + 15.0)
                        }
                        _ => None,
                    };
                    if let Some(room) = room {
                        natural_wide = super::value::whole(room).max(1);
                        if own.width.is_auto() {
                            own.width = Len::px(room + across as f32);
                        }
                    }
                }
                // It is as high as its lines, and what does not fit is scrolled.
                let high = line * rows + down;
                if own.height.is_auto() && kind == Control::Area {
                    own.height = Len::px(high);
                } else if own.height.is_auto() && own.least[1].size(None).unwrap_or(0) < high as i32
                {
                    own.least[1] = Len::px(high);
                }
            }
        }
        let mut text = own.child();
        text.line = LineHeight::Px(line);
        match kind {
            Control::Slide | Control::Colour => {}
            Control::Line(hidden) => {
                let room = self.room(at, own, across);
                self.one_line(at, hidden, text, room, &mut kids);
            }
            Control::Area => {
                text.spaces = Spaces::Kept;
                let value = self.fields.text(self.dom, at);
                match self.caret(at, &value) {
                    Some(caret) => {
                        let text = Rc::new(text);
                        kids.push(self.words(&value[..caret], &text, None));
                        kids.push(caret_box(&text));
                        kids.push(self.words(&value[caret..], &text, None));
                    }
                    None if value.is_empty() => {
                        self.hint(at, text, &mut kids);
                    }
                    None => kids.push(self.words(&value, &Rc::new(text), None)),
                }
            }
            Control::Choice => {
                let all = fields::options(self.dom, at);
                let chosen = self.fields.choice(self.dom, at);
                let label = chosen.map_or_else(String::new, |n| fields::label_of(self.dom, all[n]));
                // As wide as the widest of them, so that nothing moves with the choice. One
                // that fills what is around it still says how wide that would be.
                if own.width.is_auto() || own.width.is_share() {
                    let widest = all.iter().take(500).map(|&o| {
                        let called = unbroken(&fields::label_of(self.dom, o));
                        // Those of a group stand further in where they are chosen from.
                        let up = self.dom.nodes[o].parent;
                        let grouped = up.is_some_and(|u| self.dom.nodes[u].el.tag == "optgroup");
                        let room = if grouped { 4 * wide(" ", &text) } else { 0 };
                        wide(&called, &text) + room
                    });
                    let widest = widest.max().unwrap_or(0).min(600 * FP);
                    let widest = (widest + FP - 1).div_euclid(FP);
                    match own.width.is_auto() {
                        true => own.width = Len::px(widest as f32 + across as f32),
                        false => natural_wide = widest.max(1),
                    }
                }
                kids.push(self.words(&unbroken(&label), &Rc::new(text), None));
            }
            Control::Plain if is_file => {
                let look = self.look(at, own, Some(Beside::Button));
                let words = self.words("Velg fil", &child_of(&look), None);
                kids.push(finished(look, Vec::from([words]), None));
                kids.push(self.words("Ingen fil valgt", &Rc::new(text), None));
            }
            Control::Submit | Control::Reset | Control::Plain => {
                let otherwise = match (kind, el.attr("type")) {
                    (Control::Reset, _) => "Nullstill",
                    (Control::Plain, _) => "",
                    _ => "Send inn",
                };
                let label = el.attr("value").or(el.attr("alt")).unwrap_or(otherwise);
                kids.push(self.words(&unbroken(label), &Rc::new(text), None));
            }
            Control::Tick | Control::Radio => {
                // What the page puts before and after one it draws by itself.
                if own.bare {
                    self.drawn(at, own, Beside::Before, link, &mut kids);
                    self.drawn(at, own, Beside::After, link, &mut kids);
                }
            }
            Control::Hidden => {}
        }
        // An empty one stands in its line as one with words does.
        if kids.is_empty() && own.control {
            let mut text = own.child();
            text.line = LineHeight::Px(line);
            kids.push(self.words("\u{a0}", &Rc::new(text), None));
        }
        let mut made = finished(look, kids, link);
        made.at = Some(at);
        // In a column it is stretched across, as one the page gave no width.
        made.natural = unsized_by_page;
        made.natural_wide = natural_wide;
        out.push(made);
    }

    /// Words with others in small letters over them, which say how they are read: each part
    /// stands in a box of its own, as wide as the widest of the two.
    #[inline(never)]
    fn ruby(&self, at: usize, look: &Rc<Look>, link: Option<usize>, out: &mut Vec<Bx>) {
        let mut under: Vec<Bx> = Vec::new();
        let mut all: Vec<Bx> = Vec::new();
        let inner = self.shared(look.child());
        for child in &self.dom.nodes[at].children {
            let kid = match child {
                Child::Text(text) => {
                    under.push(self.words(text, &inner, link));
                    continue;
                }
                Child::Element(kid) => *kid,
            };
            match self.dom.nodes[kid].el.tag.as_str() {
                "rp" => {}
                "rt" | "rtc" => {
                    let mut over = (*self.look(kid, look, None)).clone();
                    if over.display == Display::None {
                        continue;
                    }
                    over.display = Display::Block;
                    over.position = Position::Free;
                    over.spaces = Spaces::NoWrap;
                    over.across = Across::Middle;
                    let text = self.dom.nodes[kid].el.text();
                    let wide = wide(text.trim(), &over) as f32 / FP as f32;
                    // Its foot at the head of what it stands over.
                    let (up, _, _) = look.tall();
                    let half = (look.line_height() - up - look.tall().1).div_euclid(2);
                    let top = half - over.line_height() + super::value::floor(up as f32 * 0.2);
                    over.inset = [Len::px(top as f32), Len::ZERO, Len::Auto, Len::ZERO];
                    let words = self.words(text.trim(), &child_of(&over), link);
                    let mut over = finished(Rc::new(over), Vec::from([words]), link);
                    over.at = Some(kid);
                    let mut own = look.child();
                    own.display = Display::InlineBlock;
                    own.position = Position::Moved;
                    own.across = Across::Middle;
                    own.least[0] = Len::px(wide);
                    let mut kids = core::mem::take(&mut under);
                    kids.push(over);
                    all.push(finished(Rc::new(own), kids, link));
                }
                _ => self.make(kid, look, link, &mut under),
            }
        }
        all.append(&mut under);
        let mut made = finished(look.clone(), all, link);
        made.at = Some(at);
        out.push(made);
    }

    /// A `<select>` that shows several of its choices at once, each on a line of its own.
    #[inline(never)]
    fn list(&self, at: usize, mut look: Rc<Look>, out: &mut Vec<Bx>) {
        let own = Rc::make_mut(&mut look);
        if own.display == Display::Inline {
            own.display = Display::InlineBlock;
        }
        (own.cut, own.scrolls) = (true, [false, true]);
        // Others in its line stand level with the words at its foot.
        own.lift -= super::value::round(own.px * 0.3) as f32;
        let edge = |n: usize| own.border[n] as f32 + own.padding[n].size(None).unwrap_or(0) as f32;
        let edges = match own.border_box {
            true => (edge(0) + edge(2), edge(1) + edge(3)),
            false => (0.0, 0.0),
        };
        let mut text = own.child();
        text.spaces = Spaces::NoWrap;
        text.line = LineHeight::Normal;
        text.display = Display::Block;
        let rows = fields::rows(self.dom.nodes[at].el);
        let mut kids = Vec::new();
        // The widest of the choices, and the highest: all of them have room for that.
        let (mut widest, mut tallest) = (0, text.line_exact() + 1.0);
        let mut row =
            |maker: &Self, label: &str, mut own: Look, option: Option<usize>, deep: f32| {
                let pad = |own: &Look, n: usize| own.padding[n].exact(0.0) + own.border[n] as f32;
                own.padding[3] = Len::px(own.padding[3].exact(0.0) + deep);
                let least = own.least[1].exact(0.0);
                tallest = tallest.max(own.line_exact().max(least) + pad(&own, 0) + pad(&own, 2));
                let words = maker.words(&unbroken(label), &child_of(&own), None);
                let beside = super::value::whole(pad(&own, 1) + pad(&own, 3));
                widest = widest.max(wide(label, &own) + beside * FP);
                let mut made = finished(Rc::new(own), Vec::from([words]), None);
                made.at = option;
                kids.push(made);
            };
        for part in self.dom.within(at).take(4000) {
            let el = self.dom.nodes[part].el;
            let said = self.look(part, &text, None);
            if said.display == Display::None {
                continue;
            }
            match el.tag.as_str() {
                "optgroup" => {
                    let mut own = text.clone();
                    (own.bold, own.weight) = (true, 700);
                    own.padding = [0.0, 2.0, 1.0, 2.0].map(Len::px);
                    row(self, el.attr("label").unwrap_or(""), own, None, 0.0);
                }
                "option" => {
                    let mut own = (*said).clone();
                    own.display = Display::Block;
                    own.spaces = Spaces::NoWrap;
                    if self.fields.is_taken(self.dom, at, part) {
                        own.paper = Ink::rgba(0xce, 0xce, 0xce, 255);
                        own.ink = Ink::rgba(0x10, 0x10, 0x10, 255);
                        own.blends.clear();
                    } else if !fields::usable(self.dom, part) {
                        own.ink = own.ink.faded(0.5);
                    }
                    let up = self.dom.nodes[part].parent;
                    let grouped = up.is_some_and(|u| self.dom.nodes[u].el.tag == "optgroup");
                    let label = fields::label_of(self.dom, part);
                    row(
                        self,
                        &label,
                        own,
                        Some(part),
                        if grouped { 20.0 } else { 0.0 },
                    );
                }
                _ => {}
            }
        }
        if own.height.is_auto() {
            own.height = Len::px(rows as f32 * tallest + edges.0);
        }
        let widest = (widest.min(600 * FP) + FP - 1).div_euclid(FP);
        let shares = own.width.is_share();
        if own.width.is_auto() {
            own.width = Len::px(widest as f32 + edges.1);
        }
        let mut made = finished(look, kids, None);
        made.natural_wide = if shares { widest.max(1) } else { 0 };
        made.at = Some(at);
        out.push(made);
    }

    /// The byte of `value` the caret is before, when the field at `at` has the keyboard.
    fn caret(&self, at: usize, value: &str) -> Option<usize> {
        let (_, mut caret) = self.fields.focus.filter(|f| f.0 == at)?;
        caret = caret.min(value.len());
        while !value.is_char_boundary(caret) {
            caret -= 1;
        }
        Some(caret)
    }

    /// `look` in letters that have all of `text`, where there are such.
    pub(super) fn lettered(&self, text: &str, look: &Rc<Look>) -> Rc<Look> {
        lettered(self.fonts, text, look)
    }

    /// The words of `text`, in letters that have them all where there are such.
    fn words(&self, text: &str, look: &Rc<Look>, link: Option<usize>) -> Bx {
        let joined = ways::joined(text);
        let text = joined.as_deref().unwrap_or(text);
        let weight = look.weight;
        let far = self
            .fonts
            .for_all(text, look.own.as_ref(), weight, face_of(look));
        let Some(far) = far else {
            return words(text, look, link);
        };
        let mut look = (**look).clone();
        look.own = Some(far);
        words(text, &Rc::new(look), link)
    }

    /// The words a field shows while nothing is written in it.
    fn hint(&self, at: usize, mut look: Look, kids: &mut Vec<Bx>) {
        let el = self.dom.nodes[at].el;
        let said = el.attr("placeholder").unwrap_or("");
        if said.trim().is_empty() {
            return;
        }
        let Some(own) = self.part(at, &look, Beside::Placeholder) else {
            look.ink = Ink::rgba(117, 117, 117, 255);
            return kids.push(self.hinted(said, look));
        };
        look.ink = own.ink;
        let seen = own.opacity.clamp(0.0, 1.0) * own.faint;
        look.ink.a = round(f32::from(own.ink.a) * seen) as u8;
        (look.px, look.bold, look.weight) = (own.px, own.bold, own.weight);
        (look.italic, look.family, look.tall) = (own.italic, own.family, own.tall);
        look.families.clone_from(&own.families);
        look.cuts.clone_from(&own.cuts);
        look.own.clone_from(&own.own);
        (look.spacing, look.letters) = (own.spacing, own.letters);
        kids.push(self.hinted(said, look));
    }

    fn hinted(&self, said: &str, look: Look) -> Bx {
        let said = match look.spaces {
            Spaces::NoWrap => unbroken(said),
            _ => said.to_string(),
        };
        self.words(&said, &Rc::new(look), None)
    }

    /// How much room the words of the field at `at` have, in CSS pixels.
    fn room(&self, at: usize, own: &Look, across: i32) -> i32 {
        if let Some(&wide) = self.widths.get(&at) {
            let pad = |n: usize| own.padding[n].size(None).unwrap_or(0) + own.border[n];
            return (wide - pad(1) - pad(3)).max(8);
        }
        // Laid out, it may come to another width than it says, by its share of a row or
        // the room around it: then the page is laid out once more. A few letters fit
        // any field.
        if self.fields.text(self.dom, at).len() > 6 {
            self.unsure.set(true);
        }
        let said = own.width.size(None);
        said.map_or(300, |w| (w - across).max(8))
    }

    /// What is in a line: only as much of it as there is room for, so that it never
    /// goes over into another, and so that the caret is seen.
    fn one_line(&self, at: usize, hidden: bool, mut text: Look, room: i32, kids: &mut Vec<Bx>) {
        text.spaces = Spaces::NoWrap;
        let value = self.fields.text(self.dom, at);
        let caret = self.caret(at, &value);
        if value.is_empty() && caret.is_none() {
            self.hint(at, text, kids);
            return;
        }
        let room = room * FP;
        let split = caret.unwrap_or(0);
        // Only as much of each side is gone through as can be seen.
        let shown = |c: char| match hidden {
            true => '•',
            false if c.is_whitespace() => '\u{a0}',
            false => c,
        };
        let of = |c: char| wide(shown(c).encode_utf8(&mut [0; 4]), &text);
        // Some of what follows the caret is seen too, so that one sees where one is.
        let mut ahead = 0;
        for c in value[split..].chars() {
            if ahead >= room / 4 {
                break;
            }
            ahead += of(c);
        }
        let mut used = ahead;
        let mut from = split;
        for (i, c) in value[..split].char_indices().rev() {
            used += of(c);
            if used > room - FP {
                break;
            }
            from = i;
        }
        used -= ahead;
        let before: String = value[from..split].chars().map(shown).collect();
        let mut after = String::new();
        for c in value[split..].chars() {
            used += of(c);
            if used > room {
                break;
            }
            after.push(shown(c));
        }
        let text = Rc::new(text);
        if !before.is_empty() {
            kids.push(self.words(&before, &text, None));
        }
        if caret.is_some() {
            kids.push(caret_box(&text));
        }
        if !after.is_empty() {
            kids.push(self.words(&after, &text, None));
        }
    }

    fn followed_by_noscript(&self, at: usize) -> bool {
        let Some(parent) = self.dom.nodes[at].parent else {
            return false;
        };
        let mut after = self.dom.nodes[parent]
            .children
            .iter()
            .filter_map(|c| match c {
                Child::Element(k) => Some(*k),
                Child::Text(_) => None,
            });
        after.find(|&k| k == at);
        after
            .next()
            .is_some_and(|k| self.dom.nodes[k].el.tag == "noscript")
    }

    /// How a part of element `at` looks, when the page says anything of it.
    #[inline(never)]
    fn part(&self, at: usize, parent: &Look, part: Beside) -> Option<Rc<Look>> {
        if !self.parts.contains(&part) {
            return None;
        }
        let said = self.sheets.matching(self.dom, at, self.holding, Some(part));
        (!said.is_empty()).then(|| self.look(at, parent, Some(part)))
    }

    /// How wide the `<col>`s of a table say its columns are.
    #[inline(never)]
    #[allow(clippy::type_complexity)]
    fn columns(&self, at: usize, table: &Look) -> (Vec<Len>, Vec<(usize, usize, usize, Rc<Look>)>) {
        let mut out = Vec::new();
        let mut cols = Vec::new();
        let inner = |at: usize| {
            self.dom.nodes[at].children.iter().filter_map(|c| match c {
                Child::Element(inner) => Some(*inner),
                Child::Text(_) => None,
            })
        };
        let mut add = |at: usize| {
            let count = self.dom.nodes[at].el.attr("span");
            let count = count
                .and_then(|n| n.trim().parse::<usize>().ok())
                .unwrap_or(1);
            let look = self.look(at, table, None);
            let wide = look.width.clone();
            let from = out.len();
            for _ in 0..count.clamp(1, 100) {
                if out.len() < 400 {
                    out.push(wide.clone());
                }
            }
            (from, out.len() - from, look)
        };
        for kid in inner(at) {
            match self.dom.nodes[kid].el.tag.as_str() {
                "col" => {
                    let (from, count, look) = add(kid);
                    cols.push((kid, from, count, look));
                }
                "colgroup" if inner(kid).next().is_none() => {
                    let (from, count, look) = add(kid);
                    cols.push((kid, from, count, look));
                }
                "colgroup" => {
                    let group = cols.len();
                    cols.push((kid, 0, 0, self.look(kid, table, None)));
                    for col in inner(kid) {
                        let (from, count, look) = add(col);
                        if cols.len() == group + 1 {
                            cols[group].1 = from;
                        }
                        cols[group].2 += count;
                        cols.push((col, from, count, look));
                    }
                }
                _ => {}
            }
        }
        (out, cols)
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
        self.count(&look);
        let content = self.written(at, content);
        let kids = match content.is_empty() {
            true => Vec::new(),
            false => Vec::from([self.words(&content, &child_of(&look), link)]),
        };
        // An empty one that is part of a line shows nothing but takes its edges.
        let mut made = finished(look, kids, link);
        // Before all that is in the element, or after it.
        made.beside = match beside {
            Beside::After => 2 * self.dom.nodes[at].end - 1,
            _ => 2 * at + 1,
        };
        out.push(made);
    }

    /// Counts what `look` says is to be counted.
    fn count(&self, look: &Look) {
        for (how, name, number) in &look.counts {
            let mut all = self.counted.borrow_mut();
            // One that begins anew among its own is the same; further in it is another.
            let from = match how {
                Counts::Begins => self.level.get(),
                _ => 0,
            };
            let room = all.len() < 512;
            let held = all.iter_mut().skip(from).rev().find(|c| c.0 == *name);
            match (how, held) {
                (Counts::Adds, Some(held)) => held.1 = held.1.saturating_add(*number),
                (Counts::Is | Counts::Begins, Some(held)) => held.1 = *number,
                (_, None) if room => all.push((name.clone(), *number)),
                (_, None) => {}
            }
        }
    }

    /// The words that `content` comes to for element `at`.
    fn written(&self, at: usize, content: &[Piece]) -> String {
        let mut out = String::new();
        for piece in content {
            match piece {
                Piece::Text(text) => out.push_str(text),
                Piece::Quote(side) => {
                    let mut around = Some(at);
                    let said = loop {
                        let Some(here) = around else { break "" };
                        let el = self.dom.nodes[here].el;
                        if let Some(lang) = el.attr("lang").or_else(|| el.attr("xml:lang")) {
                            break lang.get(..2).unwrap_or("");
                        }
                        around = self.dom.nodes[here].parent;
                    };
                    let signs = match said.to_ascii_lowercase().as_str() {
                        "no" | "nb" | "nn" | "fr" | "it" | "es" | "ru" => ["«", "»"],
                        "sv" | "fi" => ["”", "”"],
                        "de" | "da" | "is" | "cs" => ["„", "“"],
                        _ => ["“", "”"],
                    };
                    out.push_str(signs[*side]);
                }
                Piece::Attr(name) => {
                    out.push_str(self.dom.nodes[at].el.attr(name).unwrap_or(""));
                }
                Piece::Count(name, between, digits) => {
                    let all = self.counted.borrow();
                    let each: Vec<i32> = all.iter().filter(|c| c.0 == *name).map(|c| c.1).collect();
                    let from = match between {
                        Some(_) => 0,
                        None => each.len().saturating_sub(1),
                    };
                    let each: Vec<String> = each[from..].iter().map(|n| digits.write(*n)).collect();
                    match each.is_empty() {
                        true => out.push_str(&digits.write(0)),
                        false => out.push_str(&each.join(between.as_deref().unwrap_or(""))),
                    }
                }
            }
        }
        out
    }

    /// The arrow of what can be opened, as large as in other browsers: to the side while it
    /// is closed, and then down. A page may say that it has none, or words in its place.
    #[inline(never)]
    fn arrow(&self, at: usize, look: &Rc<Look>, open: bool) -> Option<Bx> {
        let said = self.part(at, look, Beside::Marker);
        if let Some(content) = said.as_ref().and_then(|own| own.content.as_ref()) {
            let words = self.written(at, content);
            let own = child_of(said.as_ref().unwrap_or(look));
            return (!words.is_empty()).then(|| self.words(&words, &own, None));
        }
        let mut own = look.child();
        own.display = Display::InlineBlock;
        own.ink = said.as_ref().map_or(look.ink, |own| own.ink);
        let px = said.as_ref().map_or(look.px, |own| own.px);
        let size = px * 0.66;
        let (half, long) = (round(size / 2.0), round(size * 0.86));
        own.border_ink = [Ink::NONE; 4];
        // It points the way the words go.
        let side = match open {
            true => 0,
            false if look.leftward => 1,
            false => 3,
        };
        own.border_ink[side] = own.ink;
        own.border = match side {
            0 => [long, half, 0, half],
            1 => [half, long, half, 0],
            _ => [half, 0, half, long],
        };
        let wide = (own.border[1] + own.border[3]) as f32;
        let after = if look.leftward { 3 } else { 1 };
        own.margin[after] = Len::px(size + px * 0.4 - wide);
        if open {
            own.margin[2] = Len::px(size * 0.07);
        }
        own.width = Len::ZERO;
        own.height = Len::ZERO;
        Some(Bx::new(Rc::new(own), Kind::Box, Vec::new(), None))
    }

    /// The dot or the number of an item.
    #[inline(never)]
    fn sign(&self, at: usize, look: &Look) -> Option<String> {
        if let Some(said) = &look.sign_said {
            return Some(said.trim_end().to_string());
        }
        match look.sign {
            Sign::None | Sign::Arrow(_) => None,
            // Drawn as shapes and not as letters: few fonts have them all.
            Sign::Dot | Sign::Ring | Sign::Square if look.sign_inside => Some("•".to_string()),
            Sign::Dot | Sign::Ring | Sign::Square => Some(String::new()),
            Sign::Number(digits) => {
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
                        if el(list).attr("reversed").is_none() {
                            number += said(list, "start").unwrap_or(1) - 1;
                            break;
                        }
                        // Counted down, to one at the last of them.
                        let all = self.dom.nodes[list].children.iter();
                        let all =
                            all.filter(|c| matches!(c, Child::Element(k) if el(*k).tag == "li"));
                        let from = said(list, "start").unwrap_or(all.count().min(30_000) as i32);
                        number = from + 1 - number;
                        break;
                    }
                    let counts = before.is_some_and(|b| el(b).tag == "li");
                    number += i32::from(counts);
                }
                Some(format!("{}.", digits.write(number)))
            }
        }
    }
}

/// `text` as one piece, with every space kept.
fn unbroken(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { '\u{a0}' } else { c })
        .collect()
}

/// The stroke that shows where the next letter goes.
fn caret_box(text: &Look) -> Bx {
    let mut look = text.child();
    look.display = Display::InlineBlock;
    look.caret = true;
    look.width = Len::px(1.0);
    look.height = Len::px(text.px);
    look.margin[1] = Len::px(-1.0);
    look.paper = text.ink;
    Bx::new(Rc::new(look), Kind::Box, Vec::new(), None)
}

/// The sign before the name of a picture that did not come: an empty frame.
fn missing(text: &Look) -> Bx {
    let mut look = text.child();
    look.display = Display::InlineBlock;
    (look.width, look.height) = (Len::px(12.0), Len::px(10.0));
    look.margin = [1.0, 2.0, 1.0, 0.0].map(Len::px);
    look.border = [1; 4];
    look.border_ink = [text.ink.faded(0.5); 4];
    look.radius = look.radius.map(|_| Len::px(2.0));
    // A sun over a hill, as on a picture.
    let part = |wide: f32, high: f32, from: [f32; 2]| {
        let mut part = look.child();
        part.display = Display::Block;
        (part.width, part.height) = (Len::px(wide), Len::px(high));
        (part.margin[0], part.margin[3]) = (Len::px(from[0]), Len::px(from[1]));
        part.paper = look.border_ink[0];
        part.radius = part.radius.map(|_| Len::px(1.0));
        Bx::new(Rc::new(part), Kind::Box, Vec::new(), None)
    };
    let kids = Vec::from([part(2.0, 2.0, [2.0, 2.0]), part(8.0, 3.0, [1.0, 2.0])]);
    Bx::new(Rc::new(look), Kind::Box, kids, None)
}

fn child_of(look: &Look) -> Rc<Look> {
    Rc::new(look.child())
}

/// Cells and rows that stand in no table get one round them.
fn in_tables(look: &Look, kids: Vec<Bx>) -> Vec<Bx> {
    let is_part = |k: &Bx| {
        let display = k.look.display;
        matches!(display, Display::Cell | Display::Row | Display::Group) && !k.is_aside()
    };
    if !kids.iter().any(is_part) {
        return kids;
    }
    let mut out = Vec::with_capacity(kids.len());
    let mut kids = kids.into_iter().peekable();
    while let Some(kid) = kids.next() {
        if !is_part(&kid) {
            out.push(kid);
            continue;
        }
        let (mut parts, mut blank) = (Vec::from([kid]), None);
        // What is only room between them is nothing.
        while let Some(next) = kids.next_if(|k| is_part(k) || blank.is_none() && k.is_blank()) {
            match is_part(&next) {
                true => {
                    blank = None;
                    parts.push(next);
                }
                false => blank = Some(next),
            }
        }
        let mut own = look.child();
        own.display = Display::Table;
        own.lined_table = look.display == Display::Inline;
        out.push(finished(Rc::new(own), parts, None));
        out.extend(blank);
    }
    out
}

/// A box with its children in order: where some are blocks, all are.
#[inline(never)]
fn finished(look: Rc<Look>, kids: Vec<Bx>, link: Option<usize>) -> Bx {
    let outer = matches!(
        look.display,
        Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
    );
    let row = matches!(look.display, Display::Table | Display::Group | Display::Row);
    let kids = if row || outer {
        kids
    } else {
        in_tables(&look, kids)
    };
    let blocks = kids.iter().any(|k| k.is_block() && !k.is_aside());
    let mut out: Vec<Bx> = Vec::with_capacity(kids.len());
    if look.display != Display::Inline && (outer || blocks || row) {
        let plain = {
            let mut plain = look.child();
            plain.dotted = look.dots && look.cut;
            plain.display = if row { Display::Cell } else { Display::Block };
            plain.closed = outer;
            Rc::new(plain)
        };
        let mut line: Vec<Bx> = Vec::new();
        let close = |line: &mut Vec<Bx>, out: &mut Vec<Bx>| {
            let line = core::mem::take(line);
            if line.iter().all(Bx::is_blank) {
                return;
            }
            // What is no part of a table is in a cell of its own there.
            out.push(match row {
                true => finished(plain.clone(), line, None),
                false => Bx::new(plain.clone(), Kind::Box, line, None),
            });
        };
        for mut kid in kids {
            // In a row or a grid each element is one of the things placed there.
            let part = matches!(
                kid.look.display,
                Display::Group | Display::Row | Display::Cell
            );
            let odd = row && !part && !kid.look.caption && !kid.is_aside();
            let own = (kid.is_block() && !odd)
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
                let own = Rc::make_mut(&mut kid.look);
                own.display = super::look::as_block(own.display);
                own.lined_table = false;
            }
            // The margins inside one of them stay inside it.
            if outer && !kid.look.closed {
                Rc::make_mut(&mut kid.look).closed = true;
            }
            out.push(kid);
        }
        close(&mut line, &mut out);
    } else {
        out = kids;
    }
    Bx::new(look, Kind::Box, out, link)
}

/// `look` in letters that have all of `text`, where there are such.
pub(super) fn lettered(fonts: &Rc<Fonts>, text: &str, look: &Rc<Look>) -> Rc<Look> {
    let far = fonts.for_all(text, look.own.as_ref(), look.weight, face_of(look));
    let Some(far) = far else {
        return look.clone();
    };
    let mut look = (**look).clone();
    look.own = Some(far);
    Rc::new(look)
}

/// The page's own letters, when they come before any that the system has.
pub(super) fn lettering(fonts: &Rc<Fonts>, sheets: &Sheets, look: &Look) -> Option<Lettering> {
    for name in look.families.split(',') {
        let name = name.trim().trim_matches(['"', '\'']).trim();
        let cuts = look.cuts.as_deref();
        let own = fonts.lettering(&sheets.faces, name, look.weight, cuts, face_of(look));
        if own.is_some() || family(name).is_some() {
            return own;
        }
    }
    None
}

pub fn face_of(look: &Look) -> TextFace {
    let family = match look.family {
        Family::Ui if look.weight >= 700 => Family::Heavy,
        family => family,
    };
    TextFace::new(family, look.italic)
}

/// The width of `text` in parts of a pixel, [`FP`] to each.
pub fn wide(text: &str, look: &Look) -> i32 {
    if text.is_empty() || look.vanishes() {
        return 0;
    }
    if text.contains(signs::is_sign) {
        let each = text.split_inclusive(signs::is_sign);
        return each
            .map(|part| {
                let words = part.trim_end_matches(signs::is_sign);
                let size = match look.fine() {
                    0 => look.size() * 256,
                    fine => fine,
                };
                let sign = if words.len() < part.len() {
                    signs::wide(size)
                } else {
                    0
                };
                wide(words, look) + sign
            })
            .sum();
    }
    let style = font_style(look.size(), look.bold, look.tracking());
    // The room after the last letter counts too: another word follows it.
    let after = i64::from(style.tracking) * i64::from(style.size) * i64::from(FP) / 1000;
    let size = look.fine();
    let wide = match &look.own {
        Some(own) => Fine { face: own, size }.measure(text, &style),
        None => {
            let face = &face_of(look).stack();
            Fine { face, size }.measure(text, &style)
        }
    };
    (wide + after as i32).max(0)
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
    let has = |c: char| {
        look.own.as_ref().is_some_and(|own| own.has_glyph(c)) || face_of(look).stack().has_glyph(c)
    };
    let with_signs = signs::mapped(text, &has);
    let text = with_signs.as_deref().unwrap_or(text);
    let kept = look.spaces.kept();
    if !matches!(look.spaces, Spaces::Kept | Spaces::Pre | Spaces::Lines) || !text.contains('\n') {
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
        '\u{2720}'..='\u{274b}' => {
            let own = look.own.as_ref().is_some_and(|own| own.has_glyph(c));
            let has = own || face_of(look).stack().has_glyph(c);
            Some(if has { c } else { '•' })
        }
        _ => Some(c),
    }
}

/// Whether a line may be broken at each side of a letter.
fn stands_alone(c: char) -> bool {
    signs::is_sign(c)
        || matches!(c as u32, 0x2e80..=0x2fff | 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff
            | 0xf900..=0xfaff | 0x2_0000..=0x3_ffff)
}

/// What a line is not begun with.
fn ends(c: char) -> bool {
    matches!(
        c,
        ')' | ']'
            | '}'
            | '.'
            | ','
            | ':'
            | ';'
            | '!'
            | '?'
            | '%'
            | '\''
            | '"'
            | '”'
            | '’'
            | '»'
            | '…'
    ) || matches!(
        c,
        '、' | '。'
            | '，'
            | '．'
            | '：'
            | '；'
            | '！'
            | '？'
            | '）'
            | '」'
            | '』'
            | '】'
            | '〉'
            | '》'
            | '〕'
            | '］'
            | '｝'
    ) || matches!(
        c,
        '々' | '゛'
            | '゜'
            | 'ゝ'
            | 'ゞ'
            | '・'
            | 'ー'
            | 'ぁ'
            | 'ぃ'
            | 'ぅ'
            | 'ぇ'
            | 'ぉ'
            | 'っ'
            | 'ゃ'
            | 'ゅ'
            | 'ょ'
            | 'ゎ'
            | 'ァ'
            | 'ィ'
            | 'ゥ'
            | 'ェ'
            | 'ォ'
            | 'ッ'
            | 'ャ'
            | 'ュ'
            | 'ョ'
            | 'ヮ'
            | 'ヵ'
            | 'ヶ'
    )
}

/// What a line is not ended with.
fn opens(c: char) -> bool {
    matches!(
        c,
        '(' | '['
            | '{'
            | '"'
            | '“'
            | '‘'
            | '«'
            | '（'
            | '「'
            | '『'
            | '【'
            | '〈'
            | '《'
            | '〔'
            | '［'
            | '｛'
    )
}

/// Letters stand closer to some others over a space as well.
fn nears(words: &mut [Word], look: &Look) {
    if look.vanishes() {
        return;
    }
    let style = font_style(look.size(), look.bold, look.tracking());
    let size = look.fine();
    let stack = face_of(look).stack();
    let kern = |a: char, b: char| match &look.own {
        Some(own) => Fine { face: own, size }.kern(a, b, &style),
        None => Fine { face: &stack, size }.kern(a, b, &style),
    };
    for n in 1..words.len() {
        let last = words[n - 1].text.chars().next_back();
        let next = words[n].text.chars().next();
        if let (Some(last), Some(next)) = (last, next) {
            words[n].near = match words[n].spaces {
                0 => kern(last, next),
                _ => kern(last, ' ') + kern(' ', next),
            };
        }
    }
}

fn split(text: &str, look: &Look, kept: bool) -> (Vec<Word>, bool) {
    let holds = look.spaces.holds();
    let mut out = Vec::new();
    let mut word = String::new();
    let (mut spaces, mut may, mut letters) = (0u16, false, 0);
    let mut glued = false;
    let mut push = |word: &mut String, spaces: &mut u16, may: &mut bool, soft: bool, next: bool| {
        if !word.is_empty() {
            let text = core::mem::take(word);
            out.push(Word {
                wide: wide(&text, look),
                text,
                spaces: *spaces,
                may: (*may || *spaces > 0) && !holds,
                soft,
                glued,
                near: 0,
            });
            glued = next;
            (*spaces, *may) = (0, false);
        }
    };
    let mut before = ' ';
    for c in text.chars() {
        // Only these divide words; a no-break space is part of one.
        if c.is_ascii_whitespace() {
            if !word.is_empty() {
                push(&mut word, &mut spaces, &mut may, false, false);
            }
            letters = 0;
            let more = if c == '\t' && kept { 8 } else { 1 };
            spaces = if kept {
                spaces.saturating_add(more).min(400)
            } else {
                1
            };
            before = ' ';
            continue;
        }
        // After a stroke between letters a new line may begin.
        let stroke = matches!(before, '-' | '–' | '—') && c.is_alphanumeric() && letters > 1;
        // So it may at each side of a sign, and between those of the languages that write
        // without spaces, but not before what ends a sentence or after what opens one.
        let alone = look.breaks_all
            || (stands_alone(c) || stands_alone(before)) && !ends(c) && !opens(before);
        if stroke || (alone && letters > 0) {
            push(&mut word, &mut spaces, &mut may, false, false);
            may = true;
            letters = 0;
        } else if letters >= LONG {
            push(&mut word, &mut spaces, &mut may, false, true);
            letters = 0;
        }
        if c == '\u{200b}' || c == '\u{ad}' {
            // A line may end here, the second with a stroke.
            if !word.is_empty() {
                push(
                    &mut word,
                    &mut spaces,
                    &mut may,
                    c == '\u{ad}' && !holds,
                    false,
                );
                (may, letters) = (true, 0);
            }
            continue;
        }
        let Some(c) = drawable(c, look) else {
            continue;
        };
        word.push(if c == '\u{a0}' { ' ' } else { c });
        letters += 1;
        before = c;
    }
    push(&mut word, &mut spaces, &mut may, false, false);
    // Where every space counts, those at the end are words of their own: what follows
    // stands so far in.
    if kept && spaces > 0 {
        let text = " ".repeat(usize::from(spaces));
        out.push(Word {
            wide: wide(&text, look),
            text,
            spaces: 0,
            may: false,
            soft: false,
            glued: false,
            near: 0,
        });
        nears(&mut out, look);
        return (out, false);
    }
    nears(&mut out, look);
    (out, spaces > 0)
}

/// How many signs the longest number a field may hold has, when it says both ends.
fn numbers(el: &crate::html::Element) -> Option<usize> {
    let said = |name: &str| {
        let text = el.attr(name)?.trim();
        text.parse::<f32>().ok().map(|_| text)
    };
    let parts = |text: &str| {
        let (whole, part) = text.split_once('.').unwrap_or((text, ""));
        (whole.len(), part.len())
    };
    let (low, high) = (parts(said("min")?), parts(said("max")?));
    let step = said("step").map_or((0, 0), parts);
    let whole = low.0.max(high.0).max(step.0);
    let part = low.1.max(high.1).max(step.1);
    Some((whole + part + usize::from(part > 0)).min(40))
}

/// Takes the first letter out of the words in `kids`, with the marks that stand at it, and
/// puts it before them in a box that looks like `look`.
fn first_letter(kids: &mut Vec<Bx>, look: &Rc<Look>, link: Option<usize>) -> bool {
    let first = kids
        .iter()
        .position(|k| !k.is_blank() && !k.is_aside() && k.look.content.is_none());
    let Some(at) = first else {
        return false;
    };
    let kid = &mut kids[at];
    let own = kid.look.clone();
    let words_of = match &mut kid.kind {
        Kind::Words(words, _) => words,
        Kind::Box if matches!(own.display, Display::Inline | Display::Block) => {
            return first_letter(&mut kid.kids, look, link);
        }
        _ => return false,
    };
    let Some(word) = words_of.iter_mut().find(|w| !w.text.trim().is_empty()) else {
        return false;
    };
    let mark = |c: char| !c.is_alphanumeric() && !c.is_whitespace();
    let mut end = 0;
    let mut taken = false;
    for (n, c) in word.text.char_indices() {
        if !mark(c) && core::mem::replace(&mut taken, true) {
            break;
        }
        end = n + c.len_utf8();
    }
    let letter = word.text[..end].to_string();
    word.text = word.text[end..].to_string();
    (word.wide, word.spaces, word.may) = (wide(&word.text, &own), 0, false);
    word.near = 0;
    if word.text.is_empty() {
        words_of.remove(0);
    }
    let inner = Vec::from([words(&letter, &child_of(look), link)]);
    kids.insert(at, finished(look.clone(), inner, link));
    true
}
