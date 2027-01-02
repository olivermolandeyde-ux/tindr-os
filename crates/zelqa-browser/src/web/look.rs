// SPDX-License-Identifier: Apache-2.0
//! How an element looks once all that is said of it has been weighed: every property the
//! layout and the painting go by.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use zelqa_gfx::Family;

use super::blend::{Blend, blends};
use super::finish::{Filter, Finish, Mix, Shape, filters};
use super::letters::{Cuts, Lettering, stretch, weight};
use super::sheet::{Decl, split_top};
use super::value::{Ink, Len, Names, Units, filled, ink, length, number, round};
use crate::html::Element;
use crate::layout::Stroke;

/// The line under words, over them or through them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rule {
    pub ink: Option<Ink>,
    pub how: Drawn,
    pub thick: Option<f32>,
    /// How far under where it would be.
    pub off: Option<f32>,
    pub over: bool,
    /// How far the words that asked for it are raised, and their size, where these are
    /// other words inside them: the line is one.
    pub of: Option<(i32, f32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Drawn {
    #[default]
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

/// `<fieldset>` and its `<legend>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Framed {
    #[default]
    No,
    Box,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    None,
    /// Not a box itself: its children stand where it would.
    Contents,
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    Group,
    Row,
    Cell,
    /// `<col>` and `<colgroup>`: only places in a table.
    Column,
    Columns,
}

/// A shadow of a box: how far it is moved, how soft its edge is, and how much larger than
/// the box it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shade {
    pub by: (i32, i32),
    pub blur: i32,
    pub more: i32,
    pub ink: Ink,
    /// Along the inside of the box and not round it.
    pub inside: bool,
}

/// What a box is painted through: pictures, as they stand behind boxes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mask {
    pub layers: Vec<Blend>,
    pub sizes: Vec<Spread>,
    pub places: Vec<[Place; 2]>,
    pub again: Vec<[Again; 2]>,
}

/// How large a picture behind a box is.
#[derive(Debug, Clone, PartialEq)]
pub enum Spread {
    Said([Len; 2]),
    /// As small as it can be and leave nothing bare, or as large as it can be and be whole.
    Cover,
    Contain,
}

/// How a picture behind a box goes on beside itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    On,
    Once,
    /// Made so large that a whole number of them fits, or with even room between them.
    Round,
    Space,
}

/// A part of a box: with its lines, inside them, or only what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Border,
    Padding,
    Content,
}

impl Part {
    fn named(word: &str) -> Option<Part> {
        Some(match word {
            "border-box" => Part::Border,
            "padding-box" => Part::Padding,
            "content-box" => Part::Content,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Position {
    Normal,
    /// Moved from where it is, or at least what others are placed by.
    Moved,
    Free,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Across {
    /// Where the words begin, as nobody has said otherwise.
    Start,
    /// The same, but the page says so.
    Left,
    Middle,
    End,
    /// Each line but the last fills the room.
    Even,
}

/// How things are placed where there is room left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Auto,
    Start,
    Middle,
    End,
    Stretch,
    Baseline,
    Between,
    Around,
    Evenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spaces {
    /// Runs of them are one, and lines are broken where they must.
    Normal,
    NoWrap,
    /// Kept, also the line breaks.
    Kept,
    /// Only the line breaks are kept.
    Lines,
    /// Kept, in a line that may not be broken.
    Pre,
}

impl Spaces {
    pub fn kept(self) -> bool {
        matches!(self, Spaces::Kept | Spaces::Pre)
    }

    /// Whether a line may not be broken where it has grown too long.
    pub fn holds(self) -> bool {
        matches!(self, Spaces::NoWrap | Spaces::Pre)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Letters {
    AsWritten,
    Upper,
    Lower,
    Capital,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    Normal,
    Times(f32),
    Px(f32),
}

/// How far the lines of the system's fonts go over and under, and the room between them.
pub(super) const INTER: [f32; 4] = [0.969, 0.241, 0.0, 0.546];
pub(super) const SERIF: [f32; 4] = [1.036, 0.335, 0.0, 0.47];
pub(super) const EVEN: [f32; 4] = [1.02, 0.3, 0.0, 0.55];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    None,
    Dot,
    Ring,
    Square,
    /// The arrow of what can be opened, and whether it is.
    Arrow(bool),
    Number(Digits),
}

/// Where something stands in the height of its line or its cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Stretch,
    Cover,
    Contain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hang {
    Line,
    Top,
    Middle,
    Bottom,
    /// At the top or the foot of the letters around it.
    WordsTop,
    WordsBottom,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Track {
    Size(Len),
    /// A share of what is left over.
    Share(f32),
    /// No less than the first and no more than the second.
    Between(Box<Track>, Box<Track>),
    Auto,
    /// As wide as its content would like, but no more than this unless it must.
    Fit(Len),
    /// Those of the grid around it.
    Around,
    /// As many as there is room for; with `true` those left empty take none.
    Repeat(Vec<Track>, bool),
}

/// Where a part of a table is among the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stands {
    First,
    Among,
    Last,
}

/// Where in a grid: a line, counted from the end when below 0, or how many to cover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Auto,
    At(i32),
    Span(u32),
    Area(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub display: Display,
    pub position: Position,
    /// Stays in sight as the page is moved, as far from the edges of the window as `inset`
    /// says.
    pub sticks: bool,
    /// Top, right, bottom, left, as everything with four sides here.
    pub inset: [Len; 4],
    pub float: Option<Side>,
    /// Goes below what floats at the left, and at the right.
    pub clear: [bool; 2],
    pub margin: [Len; 4],
    pub padding: [Len; 4],
    pub border: [i32; 4],
    pub border_ink: [Ink; 4],
    /// Which sides have a line at all, whatever its width.
    lined: [bool; 4],
    pub strokes: [Stroke; 4],
    /// Sides where the page wants no line, whatever others that share it say.
    pub veiled: [bool; 4],
    /// At the top the left and the right, then at the bottom the right and the left.
    pub radius: [Len; 4],
    /// How far down each bend goes, when that is not as far as it goes across.
    pub radius_down: Option<[Len; 4]>,
    /// A line round it that takes no room, and how far out it is.
    pub outline: Option<(i32, Ink, Stroke)>,
    pub outline_off: i32,
    /// Shadows of its words.
    pub word_shades: Vec<Shade>,
    /// How far in its first line begins.
    pub indent: Len,
    /// The room in the cells of a table, said in the older way.
    pub cell_room: Option<i32>,
    pub width: Len,
    pub height: Len,
    pub least: [Len; 2],
    pub most: [Len; 2],
    pub border_box: bool,
    /// The width for a height of 1.
    pub ratio: Option<f32>,
    /// How a picture fills a box of another shape: stretched, covering it, or whole in it.
    pub fit: Fit,
    /// Where a picture that is not the size of its box stands in it; the middle if unsaid.
    pub object_at: Option<[Place; 2]>,
    pub px: f32,
    pub bold: bool,
    /// How heavy, from 1 to 1000: `bold` is this for the letters of the system.
    pub weight: u16,
    /// What is said of how the letters of the page's own fonts are cut, beside that.
    pub cuts: Option<Rc<Cuts>>,
    pub italic: bool,
    pub family: Family,
    /// All the names the page gave, and the letters of its own they came to.
    pub families: Rc<str>,
    /// The size of its letters was said in pixels, here or further out.
    pub sized: bool,
    pub own: Option<Lettering>,
    /// What is written goes from the right to the left.
    pub leftward: bool,
    /// What it says of moving by itself.
    pub moving: Option<Rc<super::moves::Moving>>,
    /// What is done to all of it when it has been painted, and to what is behind it.
    pub finish: Option<Rc<Finish>>,
    pub behind: Option<Rc<[Filter]>>,
    pub line: LineHeight,
    pub ink: Ink,
    pub underline: bool,
    /// How that is drawn, when it is not as is usual.
    pub rule: Option<Rc<Rule>>,
    /// The colour of what is chosen in fields.
    pub accent: Option<Ink>,
    /// A line may end between any two letters.
    pub breaks_all: bool,
    /// A box with a name in its upper line, or that name.
    pub framed: Framed,
    /// A line through the words.
    pub struck: bool,
    /// Words that go past the edge end in dots.
    pub dots: bool,
    /// So they do for lines among blocks, in a box that has it so.
    pub dotted: bool,
    /// No more lines than this.
    pub clamp: Option<u16>,
    pub across: Across,
    pub letters: Letters,
    pub spaces: Spaces,
    /// Words that are too long are divided anywhere.
    pub breaks: bool,
    /// How wide the window is.
    pub window: i32,
    /// Moved from where it stands, with the part of a line it is in, and how much of the
    /// ink that lets be seen.
    pub drift: (i32, i32),
    pub faint: f32,
    /// The names it goes by for rules that ask how wide what they stand in is.
    pub holds: Option<Rc<str>>,
    /// How wide it is does not follow from what it holds, which may then measure
    /// itself by it.
    pub sealed: bool,
    /// It keeps what is in it to itself by `contain` or `content-visibility`.
    pub contained: bool,
    /// Above or below the line, for the small letters of notes and powers.
    pub raised: i32,
    /// How far over the line around it it stands itself, in pixels.
    pub lift: f32,
    /// More room between the letters, in pixels.
    pub spacing: f32,
    pub hang: Hang,
    pub paper: Ink,
    /// The blends over `paper`, the one on top first.
    pub blends: Vec<Blend>,
    /// How large each of them is, where it stands and how it goes on: the first of each
    /// for the first of them, and over again when there are fewer.
    pub sizes: Vec<Spread>,
    pub places: Vec<[Place; 2]>,
    /// How it goes on across, and down.
    pub again: Vec<[Again; 2]>,
    /// Which part of the box each is placed in, and which it is seen in.
    pub begins_in: Vec<Part>,
    pub seen_in: Vec<Part>,
    /// Only the words show what is behind them.
    pub in_words: bool,
    pub opacity: f32,
    pub hidden: bool,
    /// Rows of a table are then not there at all.
    pub fallen: bool,
    pub cut: bool,
    /// The only part of it that is seen, when it stands free: from its corner to each side.
    pub clip: Option<[Len; 4]>,
    /// Cut, but what is outside can be scrolled to.
    /// No bars are to show how far it is scrolled.
    pub barless: bool,
    /// Whether its reader can scroll what is in it, across and down.
    pub scrolls: [bool; 2],
    /// Keeps to itself what floats in it, and stands beside what floats next to it.
    pub closed: bool,
    /// Stands over a table.
    pub caption: bool,
    /// It is a table that stands in a line.
    pub lined_table: bool,
    /// The page is shown as in the old days.
    pub old: bool,
    /// It would have stood in a line, had it not been taken out of it.
    pub was_inline: bool,
    /// The cells of this table share the lines between them.
    pub joins: bool,
    /// A part of a table that is before all the others, or after them.
    pub stands: Stands,
    /// A field of a form: it stands in a line by its words, though it cuts what is in it.
    pub control: bool,
    /// `appearance: none`: a field that the page draws by itself.
    pub bare: bool,
    /// The stroke that shows where the next letter goes.
    pub caret: bool,
    /// It stands under it instead.
    pub below: bool,
    /// A table whose first row says how wide its columns are.
    pub fixed: bool,
    /// Painted through a picture, which gives it its form.
    pub masked: bool,
    pub mask: Option<Rc<Mask>>,
    pub shades: Vec<Shade>,
    pub layer: Option<i32>,
    pub sign: Sign,
    /// What the page itself puts before the items of a list.
    pub sign_said: Option<Rc<str>>,
    /// It stands in the first line and not beside it.
    pub sign_inside: bool,
    /// These words are the sign of an item that is drawn as a ring or a square.
    pub shaped: bool,
    /// The lines the older way gives all cells of a table.
    pub cell_lines: bool,
    /// The colour the page gave those lines, in the older way.
    pub lines_ink: Option<Ink>,
    /// The colour a table with lines has given its own, which its cells take after.
    pub cells_ink: Option<Ink>,
    pub item: bool,
    pub shift: Option<Rc<Shift>>,
    // Of a box that lays its children out in a row or a grid.
    pub down: bool,
    pub backwards: bool,
    pub wraps: bool,
    pub justify: Align,
    pub align: Align,
    pub align_all: Align,
    pub justify_items: Align,
    pub gap: [Len; 2],
    /// The page has said how wide that is.
    pub gapped: [bool; 2],
    /// What is in it stands in columns beside each other, as those of a newspaper do.
    pub columned: super::columns::Said,
    /// In such columns it goes across them all, or is not cut in two.
    pub spans_all: bool,
    /// A new column begins before it, and after it.
    pub parted: [bool; 2],
    pub stays: bool,
    pub columns: Vec<Track>,
    pub rows: Vec<Track>,
    pub auto_columns: Track,
    pub auto_rows: Track,
    pub areas: Vec<Vec<String>>,
    pub by_column: bool,
    /// What is small fills the holes that are left.
    pub dense: bool,
    /// The names of the lines between the columns and between the rows, and where they are.
    pub named: [Vec<(String, usize)>; 2],
    // Of a child in one.
    pub grow: f32,
    pub shrink: f32,
    pub basis: Len,
    pub order: i32,
    pub align_self: Align,
    pub justify_self: Align,
    pub column: [Line; 2],
    pub row: [Line; 2],
    /// The words a `::before` or `::after` has.
    pub content: Option<Vec<Piece>>,
    pub counts: Vec<(Counts, String, i32)>,
    pub names: Rc<Names>,
    /// Of its letters: see [`tall`](Look::tall).
    pub tall: [f32; 4],
    /// What the page has said of names themselves.
    pub registered: Rc<super::sheet::Registered>,
}

impl Look {
    /// Whether it is moved, turned or made larger from where it stands.
    pub fn is_shifted(&self) -> bool {
        self.shift.as_ref().is_some_and(|s| !s.is_none())
    }

    /// Whether it is painted by itself first, so that something can be done to all of it.
    pub fn is_finished(&self) -> bool {
        self.finish.as_ref().is_some_and(|f| !f.is_none())
    }

    pub fn first() -> Self {
        Look {
            display: Display::Inline,
            position: Position::Normal,
            sticks: false,
            inset: [const { Len::Auto }; 4],
            float: None,
            clear: [false; 2],
            margin: [Len::ZERO; 4],
            padding: [Len::ZERO; 4],
            border: [0; 4],
            border_ink: [Ink::BLACK; 4],
            lined: [false; 4],
            strokes: [Stroke::Solid; 4],
            veiled: [false; 4],
            radius: [Len::ZERO; 4],
            radius_down: None,
            outline: None,
            outline_off: 0,
            word_shades: Vec::new(),
            indent: Len::ZERO,
            cell_room: None,
            width: Len::Auto,
            height: Len::Auto,
            least: [const { Len::Auto }; 2],
            most: [const { Len::Auto }; 2],
            border_box: false,
            ratio: None,
            fit: Fit::Stretch,
            object_at: None,
            px: 16.0,
            bold: false,
            weight: 400,
            cuts: None,
            italic: false,
            family: Family::Ui,
            families: Rc::from(""),
            sized: false,
            own: None,
            leftward: false,
            moving: None,
            finish: None,
            behind: None,
            line: LineHeight::Normal,
            ink: Ink::BLACK,
            underline: false,
            rule: None,
            accent: None,
            breaks_all: false,
            framed: Framed::No,
            struck: false,
            dots: false,
            dotted: false,
            clamp: None,
            across: Across::Start,
            letters: Letters::AsWritten,
            spaces: Spaces::Normal,
            breaks: false,
            window: 0,
            raised: 0,
            lift: 0.0,
            spacing: 0.0,
            hang: Hang::Line,
            paper: Ink::NONE,
            blends: Vec::new(),
            sizes: Vec::new(),
            places: Vec::new(),
            again: Vec::new(),
            begins_in: Vec::new(),
            seen_in: Vec::new(),
            in_words: false,
            opacity: 1.0,
            hidden: false,
            fallen: false,
            drift: (0, 0),
            faint: 1.0,
            holds: None,
            sealed: false,
            contained: false,
            cut: false,
            clip: None,
            barless: false,
            scrolls: [false; 2],
            closed: false,
            caption: false,
            lined_table: false,
            old: false,
            was_inline: false,
            joins: false,
            stands: Stands::Among,
            control: false,
            bare: false,
            caret: false,
            below: false,
            fixed: false,
            masked: false,
            mask: None,
            shades: Vec::new(),
            layer: None,
            sign: Sign::Dot,
            sign_said: None,
            sign_inside: false,
            shaped: false,
            cell_lines: false,
            lines_ink: None,
            cells_ink: None,
            item: false,
            shift: None,
            down: false,
            backwards: false,
            wraps: false,
            justify: Align::Stretch,
            align: Align::Stretch,
            align_all: Align::Stretch,
            justify_items: Align::Stretch,
            gap: [Len::ZERO; 2],
            gapped: [false; 2],
            columned: super::columns::Said::default(),
            spans_all: false,
            parted: [false; 2],
            stays: false,
            columns: Vec::new(),
            rows: Vec::new(),
            auto_columns: Track::Auto,
            auto_rows: Track::Auto,
            areas: Vec::new(),
            by_column: false,
            dense: false,
            named: [const { Vec::new() }; 2],
            grow: 0.0,
            shrink: 1.0,
            basis: Len::Auto,
            order: 0,
            align_self: Align::Auto,
            justify_self: Align::Auto,
            column: [const { Line::Auto }; 2],
            row: [const { Line::Auto }; 2],
            content: None,
            counts: Vec::new(),
            names: Rc::new(Names::new()),
            tall: INTER,
            registered: Rc::default(),
        }
    }

    /// What a child begins with: only what is handed down.
    /// What the outermost element of a page begins from.
    pub fn of_page(registered: &Rc<super::sheet::Registered>) -> Self {
        let first = registered.iter();
        let first = first.filter_map(|r| Some((r.0.clone(), r.1.first.clone()?)));
        Look {
            names: Rc::new(first.collect()),
            registered: registered.clone(),
            ..Look::first()
        }
    }

    pub fn child(&self) -> Self {
        Look {
            px: self.px,
            bold: self.bold,
            weight: self.weight,
            cuts: self.cuts.clone(),
            italic: self.italic,
            family: self.family,
            families: self.families.clone(),
            sized: self.sized,
            own: self.own.clone(),
            leftward: self.leftward,
            old: self.old,
            line: self.line,
            ink: self.ink,
            // Drawn under all that is inside, though strictly not handed down.
            underline: self.underline,
            rule: self.rule.clone(),
            accent: self.accent,
            breaks_all: self.breaks_all,
            struck: self.struck,
            across: self.across,
            letters: self.letters,
            spaces: self.spaces,
            breaks: self.breaks,
            window: self.window,
            raised: self.raised,
            spacing: self.spacing,
            hidden: self.hidden,
            fallen: self.fallen,
            drift: if self.display == Display::Inline {
                self.drift
            } else {
                (0, 0)
            },
            faint: if self.display == Display::Inline {
                self.faint
            } else {
                1.0
            },
            sign: self.sign,
            sign_said: self.sign_said.clone(),
            below: self.below,
            sign_inside: self.sign_inside,
            cell_lines: self.cell_lines,
            lines_ink: self.lines_ink,
            cells_ink: self.cells_ink,
            cell_room: self.cell_room,
            word_shades: self.word_shades.clone(),
            indent: self.indent.clone(),
            names: self.names.clone(),
            tall: self.tall,
            registered: self.registered.clone(),
            ..Look::first()
        }
    }

    /// Whether there is a line on this side.
    pub fn is_lined(&self, side: usize) -> bool {
        self.lined[side]
    }

    pub fn size(&self) -> u32 {
        round(self.px).clamp(1, 400) as u32
    }

    /// Whether its letters are too small to be there. Pages set 0 where the space between
    /// boxes on a line should be gone.
    pub fn vanishes(&self) -> bool {
        self.px < 0.5
    }

    /// How far a line of its letters goes over and under where they stand, in whole pixels
    /// each, and the room it wants to the next.
    pub fn tall(&self) -> (i32, i32, i32) {
        let [over, under, between, _] = self.tall;
        let px = self.px.min(1000.0);
        (round(px * over), round(px * under), round(px * between))
    }

    /// How far over the line the letters stand on their middle is: half way up the small
    /// ones.
    pub fn middle(&self) -> f32 {
        let small = self.tall[3];
        self.px * if small > 0.1 { small / 2.0 } else { 0.25 }
    }

    /// The size to the 256th of a pixel, or 0 where it is a whole number of them.
    pub fn fine(&self) -> u32 {
        let fine = round(self.px.clamp(1.0, 400.0) * 256.0) as u32;
        if fine == self.size() * 256 { 0 } else { fine }
    }

    /// The room between the letters, in thousandths of their size.
    pub fn tracking(&self) -> i32 {
        round(self.spacing * 1000.0 / self.px.clamp(1.0, 400.0)).clamp(-500, 5000)
    }

    /// How high a line of its letters is.
    pub fn line_height(&self) -> i32 {
        round(self.line_exact())
    }

    /// The same in the parts of a pixel boxes are laid out in.
    pub fn line_parts(&self) -> i32 {
        super::value::in_parts(self.line_exact())
    }

    /// The same, before it is made whole pixels.
    pub fn line_exact(&self) -> f32 {
        let high = match self.line {
            LineHeight::Normal => {
                let (over, under, between) = self.tall();
                (over + under + between) as f32
            }
            LineHeight::Times(n) => self.px * n,
            LineHeight::Px(px) => px,
        };
        high.clamp(0.0, 1000.0)
    }

    pub fn is_block(&self) -> bool {
        !self.lined_table
            && !matches!(
                self.display,
                Display::Inline
                    | Display::InlineBlock
                    | Display::InlineFlex
                    | Display::InlineGrid
                    | Display::Contents
                    | Display::None
            )
    }

    pub fn is_free(&self) -> bool {
        matches!(self.position, Position::Free | Position::Fixed)
    }
}

/// What the page is laid out for.
#[derive(Debug, Clone, Copy)]
pub struct Window {
    pub wide: f32,
    pub high: f32,
    /// The size of the letters of `<html>`, which `rem` counts by.
    pub rem: f32,
    /// How wide the nearest box that says others may measure themselves by it is.
    pub held: f32,
}

/// Weighs what is said of an element: `said` by rules, the ones that count most last,
/// and `own` in its `style`.
pub fn looked(
    el: &Element,
    parent: &Look,
    said: &[&Rc<[Decl]>],
    own: &[Decl],
    window: &Window,
) -> Look {
    let mut look = parent.child();
    // A line that is asked for and not measured is this wide.
    look.border = [3; 4];
    look.window = round(window.wide);
    hints(el, &mut look);
    let drawn = letters_of(el);
    let all = || {
        drawn
            .iter()
            .chain(said.iter().flat_map(|s| s.iter()))
            .chain(own)
    };
    // Some names begin anew in each element.
    let registered = look.registered.clone();
    let stale = |names: &Names| {
        let own = registered.iter().filter(|r| !r.1.inherits);
        own.filter(|r| names.get(r.0) != r.1.first.as_ref())
            .map(|r| (r.0.clone(), r.1.first.clone()))
            .collect::<Vec<_>>()
    };
    let stale = stale(&look.names);
    if !stale.is_empty() {
        let names = Rc::make_mut(&mut look.names);
        for (name, first) in stale {
            match first {
                Some(first) => names.insert(name, first),
                None => names.remove(&name),
            };
        }
    }
    // Names first: whatever uses them may stand before them. Most often an element says
    // again what it has from those around it, and then shares theirs.
    let mut said_names: BTreeMap<&str, &str> = BTreeMap::new();
    for heavy in [false, true] {
        for d in all().filter(|d| d.important == heavy && d.name.starts_with("--")) {
            said_names.insert(&d.name, &d.value);
        }
    }
    for (name, value) in said_names {
        // `initial` is to be as if nobody had said it.
        let value = match value.trim().eq_ignore_ascii_case("initial") {
            true => registered.get(name).and_then(|r| r.first.as_deref()),
            false => Some(value),
        };
        let old = look.names.get(name).map(String::as_str);
        if old == value || old.is_none() && look.names.len() >= 4096 {
            continue;
        }
        let names = Rc::make_mut(&mut look.names);
        match value {
            Some(value) => names.insert(name.to_string(), value.to_string()),
            None => names.remove(name),
        };
    }
    // Letters that are all as wide are smaller, where only their kind is named and nobody
    // has said how large they are.
    let named = all().filter(|d| d.name == "font-family");
    let named = named.max_by_key(|d| d.important).map(|d| d.value.trim());
    let even = |families: &str| families.eq_ignore_ascii_case("monospace");
    let resized;
    let mut parent = parent;
    if let Some(named) = named
        && !parent.sized
        && even(named) != even(&parent.families)
    {
        let mut own = Box::new(parent.clone());
        own.px *= if even(named) { 0.8125 } else { 1.0 / 0.8125 };
        look.px = own.px;
        resized = own;
        parent = &resized;
    }
    // The size of its letters next, which other lengths count by, and then its ink.
    for turn in 0..3 {
        for heavy in [false, true] {
            for d in all() {
                let kind = match d.name.as_str() {
                    "font-size" | "font" => 0,
                    "color" | "direction" => 1,
                    _ => 2,
                };
                let first_of_font = turn == 2 && d.name == "font";
                // What counts by the height of a line needs that before the rest.
                let all = turn < 2 && d.name == "all" || turn == 1 && d.name == "line-height";
                if d.important == heavy && (kind == turn || first_of_font || all) {
                    // `font` is heard again for what it says besides the size. Its size
                    // was weighed in the first turn, against every later `font-size`.
                    let size = look.px;
                    say(&mut look, d, parent, window, turn);
                    if first_of_font {
                        look.px = size;
                    }
                }
            }
        }
    }
    // A drawing's own size in letters follows theirs.
    if el.tag == "svg" {
        for (name, side) in [("width", 0), ("height", 1)] {
            if all().any(|d| d.name == name) {
                continue;
            }
            let Some(said) = el.attr(name).map(str::trim) else {
                continue;
            };
            let letters = |unit: &str, of: f32| {
                let n = said.strip_suffix(unit)?.trim().parse::<f32>().ok()?;
                (n >= 0.0).then(|| Len::px(n * of))
            };
            if let Some(size) = letters("rem", window.rem).or_else(|| letters("em", look.px)) {
                match side {
                    0 => look.width = size,
                    _ => look.height = size,
                }
            }
        }
    }
    for side in 0..4 {
        if !look.lined[side] {
            look.border[side] = 0;
        }
    }
    // Words show what is behind them, and nothing else of it is seen.
    if look.in_words && (look.ink.a == 255 || (look.blends.is_empty() && look.paper.a == 0)) {
        look.in_words = false;
        look.blends.clear();
        look.paper = Ink::NONE;
    }
    if el.tag == "table" {
        look.cells_ink = look.cell_lines.then_some(look.border_ink[0]);
    }
    // The older way to say how much room cells have: only where no sheet says it.
    if look.display == Display::Cell
        && let Some(room) = look.cell_room
        && look.padding == [1.0; 4].map(Len::px)
    {
        look.padding = [const { Len::ZERO }; 4].map(|_| Len::px(room as f32));
    }
    let apart = el
        .attr("cellspacing")
        .and_then(|v| v.trim().parse::<f32>().ok());
    if let Some(apart) = apart.filter(|v| (0.0..200.0).contains(v))
        && look.display == Display::Table
        && look.gap[1] == Len::px(2.0)
    {
        look.gap = [Len::px(apart), Len::px(apart)];
    }
    // What floats, stands free or is laid out by its parent is a box, whatever it was.
    let laid = matches!(
        parent.display,
        Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
    );
    if look.is_free() || look.float.is_some() || laid {
        look.was_inline = !look.is_block();
        look.display = as_block(look.display);
        look.lined_table = false;
    }
    // Part of a line is no box that is moved or faded: its words are.
    if look.display == Display::Inline {
        if (0.05..1.0).contains(&look.opacity) {
            look.faint *= core::mem::replace(&mut look.opacity, 1.0);
        }
        if look.position == Position::Moved && !look.sticks {
            let by = |near: usize, far: usize| {
                let near = look.inset[near].size(None);
                near.or_else(|| look.inset[far].size(None).map(|v| -v))
            };
            look.drift.0 += by(3, 1).unwrap_or(0);
            look.drift.1 += by(0, 2).unwrap_or(0);
        }
    }
    // So many lines and no more: the older way needs a box that has no other use.
    if look.clamp.is_some() && look.display == Display::Flex {
        look.display = Display::Block;
    }
    // The line under words does not go into boxes of their own among them.
    let alone = !matches!(
        look.display,
        Display::Inline | Display::Block | Display::Contents
    ) || look.is_free()
        || look.float.is_some();
    if alone && !all().any(|d| d.name.starts_with("text-decoration")) {
        (look.underline, look.struck) = (false, false);
        look.rule = None;
    }
    // The line keeps the colour of the words of the one that asked for it.
    if !(look.underline || look.struck || look.rule.as_ref().is_some_and(|r| r.over)) {
        look.rule = None;
    } else if (look.ink, look.raised, look.px) != (parent.ink, parent.raised, parent.px)
        && (parent.underline || parent.struck || parent.rule.is_some())
        && !all().any(|d| d.name.starts_with("text-decoration"))
    {
        let rule = Rc::make_mut(look.rule.get_or_insert_default());
        rule.ink = rule.ink.or(Some(parent.ink));
        rule.of = rule.of.or(Some((parent.raised, parent.px)));
    }
    look
}

/// What an element of a drawing says of its letters by itself, before any rule.
fn letters_of(el: &Element) -> Vec<Decl> {
    if !matches!(
        el.tag.as_str(),
        "svg" | "g" | "text" | "tspan" | "textpath" | "symbol" | "use"
    ) {
        return Vec::new();
    }
    let names = [
        "font-size",
        "font-weight",
        "font-family",
        "font-style",
        "letter-spacing",
    ];
    let each = names.iter().filter_map(|name| {
        let said = el.attr(name)?.trim();
        // A number alone is of the drawing's own measure.
        let bare = *name != "font-weight" && said.parse::<f32>().is_ok();
        Some(Decl {
            name: name.to_string(),
            value: if bare {
                format!("{said}px")
            } else {
                said.to_string()
            },
            important: false,
        })
    });
    each.collect()
}

/// The kind of box `display` is when it may not stand in a line.
pub fn as_block(display: Display) -> Display {
    match display {
        Display::Inline | Display::InlineBlock => Display::Block,
        Display::InlineFlex => Display::Flex,
        Display::InlineGrid => Display::Grid,
        Display::Cell | Display::Row | Display::Group | Display::Column | Display::Columns => {
            Display::Block
        }
        other => other,
    }
}

/// What the page's older way of saying it, in attributes, comes to.
fn hints(el: &Element, look: &mut Look) {
    look.framed = match el.tag.as_str() {
        "fieldset" => Framed::Box,
        "legend" => Framed::Name,
        _ => Framed::No,
    };
    let pixels = |name: &str| -> Option<Len> {
        let text = el.attr(name)?.trim();
        let (v, unit) = number(text)?;
        (v >= 0.0).then(|| match unit {
            "%" => Len::Sum(0.0, v),
            _ => Len::px(v),
        })
    };
    if matches!(
        el.tag.as_str(),
        "img"
            | "svg"
            | "table"
            | "td"
            | "th"
            | "video"
            | "iframe"
            | "col"
            | "hr"
            | "object"
            | "embed"
    ) || el.tag == "input"
        && el
            .attr("type")
            .is_some_and(|t| t.eq_ignore_ascii_case("image"))
    {
        if let Some(w) = pixels("width") {
            look.width = w;
        }
        if let Some(h) = pixels("height") {
            look.height = h;
        }
    }
    if el.tag == "hr" {
        // Its lines are of its height too, and one pixel is the upper alone.
        if let Some(Len::Sum(size, _)) = pixels("size") {
            look.height = Len::px((size - 2.0).max(0.0));
            if size <= 1.0 {
                look.border[2] = 0;
            }
        }
        if let Some(color) = el.attr("color").and_then(|c| ink(c, look.ink)) {
            (look.ink, look.border_ink) = (color, [color; 4]);
            look.paper = color;
        }
        match el.attr("align").map(str::to_ascii_lowercase).as_deref() {
            Some("left") => look.margin[3] = Len::ZERO,
            Some("right") => look.margin[1] = Len::ZERO,
            _ => {}
        }
    }
    match el.attr("dir").map(str::to_ascii_lowercase).as_deref() {
        Some("rtl") => look.leftward = true,
        Some("ltr") => look.leftward = false,
        Some("auto") => {
            look.leftward = super::ways::first_way(&el.text()) == Some(super::ways::Way::Left);
        }
        _ => {}
    }
    if let Some(paper) = el.attr("bgcolor").and_then(|c| ink(c, look.ink)) {
        look.paper = paper;
    }
    let lined = el.attr("border").is_some_and(|b| b.trim() != "0");
    let cell = matches!(el.tag.as_str(), "td" | "th");
    if el.tag == "table" {
        look.cell_lines = lined;
        look.lines_ink = el.attr("bordercolor").and_then(|c| ink(c, look.ink));
        let room = el
            .attr("cellpadding")
            .and_then(|v| v.trim().parse::<i32>().ok());
        look.cell_room = room.map(|v| v.clamp(0, 200));
    }
    if (el.tag == "table" && lined) || (cell && look.cell_lines) {
        let said = el.attr("border").and_then(|b| b.trim().parse::<i32>().ok());
        let wide = if cell {
            1
        } else {
            said.unwrap_or(1).clamp(1, 100)
        };
        (look.border, look.lined) = ([wide; 4], [true; 4]);
        // The table stands out, and its cells are pressed into it.
        let how = if cell { Stroke::Inset } else { Stroke::Outset };
        look.strokes = [how; 4];
        look.border_ink = [look.cells_ink.filter(|_| cell).unwrap_or(look.ink); 4];
        if let Some(own) = look.lines_ink {
            (look.strokes, look.border_ink) = ([Stroke::Solid; 4], [own; 4]);
        }
    }
    if cell && el.attr("nowrap").is_some() {
        look.spaces = Spaces::NoWrap;
    }
    if el.tag == "font"
        && let Some(size) = el.attr("size").and_then(|s| s.trim().parse::<i32>().ok())
    {
        let relative = el
            .attr("size")
            .is_some_and(|s| s.trim().starts_with(['+', '-']));
        let step = if relative { 3 + size } else { size };
        look.px = [10.0, 13.0, 16.0, 18.0, 24.0, 32.0, 48.0][(step.clamp(1, 7) - 1) as usize];
    }
    if el.tag == "font"
        && let Some(color) = el.attr("color").and_then(|c| ink(c, look.ink))
    {
        look.ink = color;
    }
    match el.attr("align").map(str::to_ascii_lowercase).as_deref() {
        Some("center") if el.tag == "table" => {
            (look.margin[1], look.margin[3]) = (Len::Auto, Len::Auto);
        }
        Some("center") => look.across = Across::Middle,
        Some("right") if el.tag == "img" || el.tag == "table" => look.float = Some(Side::Right),
        Some("right") => look.across = Across::End,
        Some("left") if el.tag == "img" || el.tag == "table" => look.float = Some(Side::Left),
        Some("left") => look.across = Across::Left,
        // In the middle, unless what it stands in says otherwise.
        None if el.tag == "th" && look.across == Across::Start => look.across = Across::Middle,
        _ => {}
    }
}

fn say(look: &mut Look, decl: &Decl, parent: &Look, window: &Window, turn: usize) {
    let filled_in;
    let value = if decl.value.contains("var(") {
        match filled(&decl.value, &look.names) {
            Some(value) => {
                filled_in = value;
                filled_in.trim()
            }
            None => return,
        }
    } else {
        decl.value.trim()
    };
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "" => return,
        "inherit" | "unset" | "initial" | "revert" | "revert-layer" if decl.name == "all" => {
            let from = match lower.as_str() {
                "inherit" => parent.clone(),
                "initial" => Look::first(),
                _ => parent.child(),
            };
            // How large its letters are is weighed first of all, and then their colour.
            match turn {
                0 => (look.px, look.sized) = (from.px, from.sized),
                1 => look.ink = from.ink,
                _ => {}
            }
            if turn < 2 {
                return;
            }
            let (px, sized, ink, way) = (look.px, look.sized, look.ink, look.leftward);
            take(look, "all", &from);
            (look.px, look.sized, look.ink, look.leftward) = (px, sized, ink, way);
            if !lower.starts_with("revert") {
                look.display = from.display;
            }
            return;
        }
        "inherit" => return take(look, &decl.name, parent),
        // Those that are handed down stay so when nothing is wanted of them.
        "unset" | "revert" | "revert-layer" => take(look, &decl.name, &parent.child()),
        "initial" => take(look, &decl.name, &Look::first()),
        _ => {}
    }
    // What is said of nothing else is as the standard has it at first.
    let first = match lower.as_str() {
        "unset" | "revert" | "revert-layer" | "initial" => match first_word(&decl.name) {
            Some(first) => first,
            None => return,
        },
        _ => "",
    };
    let (value, lower) = match first {
        "" => (value, lower),
        first => (first, first.to_string()),
    };
    let units = Units {
        em: if turn == 0 { parent.px } else { look.px },
        rem: window.rem,
        wide: window.wide,
        high: window.high,
        held: window.held,
        zero: 0.0,
        line: 0.0,
    };
    let mut units = units;
    // Few ask for these, and they take a look at the letters.
    let by = if turn == 0 { parent } else { &*look };
    if lower.contains("ch") {
        units.zero = super::boxes::wide("0", by) as f32 / zelqa_gfx::FP as f32;
    }
    if lower.contains("lh") {
        units.line = by.line_exact();
    }
    // What can be reckoned out is.
    if lower.contains('(')
        && let Some(mut done) = super::value::reckoned(value, &units)
    {
        // What came out too small for the property is as small as it can be.
        if done.starts_with('-')
            && !done.contains(' ')
            && !super::grammar::is_valid(&decl.name, &done)
        {
            let bare = done.ends_with(|c: char| c.is_ascii_digit());
            done = String::from(if bare { "0" } else { "0px" });
        }
        let lower = done.to_ascii_lowercase();
        return set(look, &decl.name, &done, &lower, &units, parent, turn);
    }
    set(look, &decl.name, value, &lower, &units, parent, turn);
}

/// The name of a property that speaks of where words begin and end, for words that go left.
fn other_way(name: &str) -> String {
    for (a, b) in [
        ("inline-start", "inline-end"),
        ("inline-end", "inline-start"),
        ("start-start", "start-end"),
        ("start-end", "start-start"),
        ("end-start", "end-end"),
        ("end-end", "end-start"),
    ] {
        if name.contains(a) {
            return name.replace(a, b);
        }
    }
    match name {
        "margin-inline" | "padding-inline" | "inset-inline" => format!("{name}-back"),
        _ => name.to_string(),
    }
}

/// Whether a property says how something moves by itself.
fn moves(name: &str) -> bool {
    let name = name.strip_prefix("-webkit-").unwrap_or(name);
    name.starts_with("animation") || name.starts_with("transition")
}

/// What a property that [`take`] does not know is at first.
fn first_word(name: &str) -> Option<&'static str> {
    Some(match name {
        "flex" => "0 1 auto",
        "grid-area" | "grid-column" | "grid-row" => "auto",
        "transition" | "animation" | "outline" => "none",
        _ if name.starts_with("flex")
            || name.starts_with("grid")
            || name.starts_with("align")
            || name.starts_with("justify")
            || matches!(
                name,
                "object-fit"
                    | "object-position"
                    | "aspect-ratio"
                    | "clip"
                    | "text-overflow"
                    | "table-layout"
                    | "order"
                    | "clear"
                    | "vertical-align"
                    | "text-indent"
                    | "letter-spacing"
                    | "overflow-wrap"
                    | "word-break"
            ) =>
        {
            super::style::first_of(name)?
        }
        _ => return None,
    })
}

/// Takes one property as it is in `from`.
fn take(look: &mut Look, name: &str, from: &Look) {
    match name {
        "all" => {
            let kept = (look.names.clone(), look.display);
            *look = from.clone();
            (look.names, look.display) = kept;
        }
        "color" => look.ink = from.ink,
        "background" | "background-color" => {
            look.paper = from.paper;
            look.blends = from.blends.clone();
            if name == "background" {
                (look.sizes, look.places) = (from.sizes.clone(), from.places.clone());
                look.again = from.again.clone();
                look.begins_in = from.begins_in.clone();
                look.seen_in = from.seen_in.clone();
            }
        }
        "background-image" => look.blends = from.blends.clone(),
        "display" => look.display = from.display,
        "font" => {
            look.px = from.px;
            (look.bold, look.weight) = (from.bold, from.weight);
            look.cuts = from.cuts.clone();
            look.families = from.families.clone();
            look.italic = from.italic;
            look.family = from.family;
            look.line = from.line;
        }
        "font-size" => look.px = from.px,
        "font-weight" => (look.bold, look.weight) = (from.bold, from.weight),
        "font-style" => look.italic = from.italic,
        "font-stretch" | "font-width" => {
            let wide = from.cuts.as_ref().map_or(1000, |c| c.wide);
            Cuts::with(look, |c| c.wide = wide);
        }
        "font-variation-settings" => {
            let axes = from.cuts.as_ref().map_or(Vec::new(), |c| c.axes.clone());
            Cuts::with(look, |c| c.axes = axes);
        }
        "font-kerning" => {
            let apart = from.cuts.as_ref().is_some_and(|c| c.apart);
            Cuts::with(look, |c| c.apart = apart);
        }
        "font-optical-sizing" => {
            let alike = from.cuts.as_ref().is_some_and(|c| c.alike);
            Cuts::with(look, |c| c.alike = alike);
        }
        "font-family" => {
            look.family = from.family;
            look.families = from.families.clone();
        }
        "line-height" => look.line = from.line,
        "direction" => look.leftward = from.leftward,
        "animation"
        | "animation-name"
        | "transition"
        | "transition-property"
        | "transition-duration" => {
            if let Some(own) = &mut look.moving {
                Rc::make_mut(own).say(name, "none", "none");
            }
        }
        "text-align" => look.across = from.across,
        "text-decoration" | "text-decoration-line" => {
            look.rule = from.rule.clone();
            (look.underline, look.struck) = (from.underline, from.struck);
        }
        "text-transform" => look.letters = from.letters,
        "white-space" => look.spaces = from.spaces,
        "width" => look.width = from.width.clone(),
        "height" => look.height = from.height.clone(),
        "max-width" => look.most[0] = from.most[0].clone(),
        "max-height" => look.most[1] = from.most[1].clone(),
        "min-width" => look.least[0] = from.least[0].clone(),
        "min-height" => look.least[1] = from.least[1].clone(),
        "margin" => look.margin = from.margin.clone(),
        "padding" => look.padding = from.padding.clone(),
        "border" => {
            look.border = from.border;
            look.lined = from.lined;
            look.strokes = from.strokes;
            look.veiled = from.veiled;
            look.border_ink = from.border_ink;
        }
        "border-radius" => {
            look.radius = from.radius.clone();
            look.radius_down = from.radius_down.clone();
        }
        "position" => (look.position, look.sticks) = (from.position, from.sticks),
        "float" => look.float = from.float,
        "visibility" => (look.hidden, look.fallen) = (from.hidden, from.fallen),
        "opacity" => look.opacity = from.opacity,
        "list-style" | "list-style-type" => look.sign = from.sign,
        "box-sizing" => look.border_box = from.border_box,
        "gap" => look.gap = from.gap.clone(),
        "transform" | "translate" | "rotate" | "scale" => look.shift = from.shift.clone(),
        "overflow" => (look.cut, look.scrolls) = (from.cut, from.scrolls),
        "filter" | "clip-path" | "mix-blend-mode" => look.finish = from.finish.clone(),
        "backdrop-filter" => look.behind = from.behind.clone(),
        "box-shadow" => look.shades = from.shades.clone(),
        "align-items" => look.align = from.align,
        "align-self" => look.align_self = from.align_self,
        "justify-content" => look.justify = from.justify,
        "z-index" => look.layer = from.layer,
        "cursor" | "pointer-events" => {}
        _ => {
            let (kind, rest) = name.split_once('-').unwrap_or((name, ""));
            let (side, what) = match kind {
                "border" => rest.rsplit_once('-').unwrap_or((rest, "")),
                "margin" | "padding" | "inset" => (rest, ""),
                _ => (name, ""),
            };
            // One side, or what is said of the lines of all.
            let (side, what) = match side {
                "width" | "style" | "color" => ("", side),
                side => (side, what),
            };
            for &n in sides(side) {
                match kind {
                    "margin" => look.margin[n] = from.margin[n].clone(),
                    "padding" => look.padding[n] = from.padding[n].clone(),
                    "border" => {
                        if matches!(what, "" | "width") {
                            look.border[n] = from.border[n];
                        }
                        if matches!(what, "" | "style") {
                            look.lined[n] = from.lined[n];
                            look.strokes[n] = from.strokes[n];
                            look.veiled[n] = from.veiled[n];
                        }
                        if matches!(what, "" | "color") {
                            look.border_ink[n] = from.border_ink[n];
                        }
                    }
                    "inset" | "top" | "right" | "bottom" | "left" => {
                        look.inset[n] = from.inset[n].clone();
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Which of the four sides the end of a property's name speaks of.
fn sides(name: &str) -> &'static [usize] {
    match name {
        "top" | "block-start" => &[0],
        "right" | "inline-end" => &[1],
        "bottom" | "block-end" => &[2],
        "left" | "inline-start" => &[3],
        "block" => &[0, 2],
        "inline" => &[3, 1],
        "inline-back" => &[1, 3],
        "" => &[0, 1, 2, 3],
        _ => &[],
    }
}

/// One to four values given to the sides `name` speaks of.
fn four<T: Clone>(name: &str, value: &str, read: impl Fn(&str) -> Option<T>, to: &mut [T; 4]) {
    let parts: Option<Vec<T>> = split_top(value, ' ').into_iter().map(read).collect();
    let Some(parts) = parts.filter(|p| !p.is_empty() && p.len() <= 4) else {
        return;
    };
    let which = sides(name);
    if which.len() == 4 {
        let at = |n: usize| match (n, parts.len()) {
            (3, 2 | 3) => 1,
            (n, len) if n < len => n,
            (2, _) => 0,
            _ => 0,
        };
        for side in 0..4 {
            to[side] = parts[at(side)].clone();
        }
    } else {
        for (n, &side) in which.iter().enumerate() {
            to[side] = parts[n.min(parts.len() - 1)].clone();
        }
    }
}

fn stroke(word: &str) -> Option<Stroke> {
    Some(match word {
        "dashed" => Stroke::Dashed,
        "dotted" => Stroke::Dotted,
        "double" => Stroke::Double,
        "inset" => Stroke::Inset,
        "outset" => Stroke::Outset,
        "groove" => Stroke::Groove,
        "ridge" => Stroke::Ridge,
        _ => Stroke::Solid,
    })
}

fn corner(look: &mut Look, which: usize, value: &str, units: &Units) {
    let first = split_top(value, ' ').first().and_then(|w| length(w, units));
    if let Some(own) = first {
        look.radius[which] = own;
    }
}

fn line_style(word: &str) -> Option<bool> {
    match word {
        "none" | "hidden" => Some(false),
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(true)
        }
        _ => None,
    }
}

fn align(word: &str) -> Option<Align> {
    let word = word.strip_prefix("safe ").unwrap_or(word);
    Some(match word {
        "auto" => Align::Auto,
        "start" | "flex-start" | "self-start" | "left" => Align::Start,
        "end" | "flex-end" | "self-end" | "right" => Align::End,
        "center" => Align::Middle,
        "stretch" | "normal" => Align::Stretch,
        "baseline" | "first baseline" | "last baseline" => Align::Baseline,
        "space-between" => Align::Between,
        "space-around" => Align::Around,
        "space-evenly" => Align::Evenly,
        _ => return None,
    })
}

/// The tracks of a grid. `None` for what is not understood.
fn tracks(text: &str, units: &Units, depth: usize) -> Option<Vec<Track>> {
    let mut out = Vec::new();
    if text.split_ascii_whitespace().next() == Some("subgrid") {
        return Some(Vec::from([Track::Around]));
    }
    for word in split_top(text, ' ') {
        // The names of the lines: see [`named`].
        if word.starts_with('[') {
            continue;
        }
        let Some(inner) = word
            .strip_prefix("repeat(")
            .and_then(|w| w.strip_suffix(')'))
        else {
            out.push(track(word, units)?);
            continue;
        };
        let (count, each) = inner.split_once(',')?;
        let each = if depth < 2 {
            tracks(each, units, depth + 1)?
        } else {
            return None;
        };
        match count.trim() {
            "auto-fill" => out.push(Track::Repeat(each, false)),
            "auto-fit" => out.push(Track::Repeat(each, true)),
            count => {
                for _ in 0..count.parse::<usize>().ok()?.min(200) {
                    if out.len() + each.len() > 400 {
                        break;
                    }
                    out.extend(each.iter().cloned());
                }
            }
        }
    }
    Some(out)
}

/// The names of the lines in a list of tracks, up to where they cannot be counted.
fn named(text: &str) -> Vec<(String, usize)> {
    fn walk(text: &str, at: &mut usize, depth: usize, out: &mut Vec<(String, usize)>) -> bool {
        for word in split_top(text, ' ') {
            if let Some(names) = word.strip_prefix('[') {
                let names = names.trim_end_matches(']').split_ascii_whitespace();
                out.extend(names.take(8).map(|n| (n.to_string(), *at)));
            } else if let Some(inner) = word.strip_prefix("repeat(") {
                let inner = inner.strip_suffix(')').unwrap_or(inner);
                let Some((count, each)) = inner.split_once(',') else {
                    return false;
                };
                let Ok(count) = count.trim().parse::<usize>() else {
                    return false;
                };
                for _ in 0..count.min(200) {
                    if depth > 1 || out.len() > 400 || !walk(each, at, depth + 1, out) {
                        return false;
                    }
                }
            } else {
                *at += 1;
            }
        }
        true
    }
    let mut out = Vec::new();
    if text.contains('[') {
        walk(text, &mut 0, 0, &mut out);
    }
    out
}

fn track(word: &str, units: &Units) -> Option<Track> {
    if let Some(share) = word.strip_suffix("fr") {
        return share.parse().ok().map(Track::Share);
    }
    if let Some(inner) = word
        .strip_prefix("minmax(")
        .and_then(|w| w.strip_suffix(')'))
    {
        let parts = split_top(inner, ',');
        let [low, high] = parts.as_slice() else {
            return None;
        };
        return Some(Track::Between(
            Box::new(track(low.trim(), units)?),
            Box::new(track(high.trim(), units)?),
        ));
    }
    if word == "auto" {
        return Some(Track::Auto);
    }
    if let Some(inner) = word
        .strip_prefix("fit-content(")
        .and_then(|w| w.strip_suffix(')'))
    {
        return length(inner, units).map(Track::Fit);
    }
    length(word, units).map(Track::Size)
}

fn grid_line(text: &str) -> Line {
    let words: Vec<&str> = text.split_whitespace().collect();
    let count = words.iter().find_map(|w| w.parse::<i32>().ok());
    if words.contains(&"span") {
        return Line::Span(count.unwrap_or(1).clamp(1, 200) as u32);
    }
    match (count, words.as_slice()) {
        (Some(at), _) if at != 0 => Line::At(at.clamp(-400, 400)),
        (_, ["auto"] | []) => Line::Auto,
        (_, [name, ..]) => Line::Area((*name).to_string()),
    }
}

fn grid_lines(value: &str) -> [Line; 2] {
    let (from, to) = value.split_once('/').unwrap_or((value, ""));
    let from = grid_line(from);
    let to = match (to.trim(), &from) {
        // One name is both its lines.
        ("", Line::Area(_)) => from.clone(),
        (to, _) => grid_line(to),
    };
    [from, to]
}

/// Where something stands in the room there is: so much of what is left, and so far on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Place {
    share: f32,
    px: f32,
}

impl Place {
    /// Where something of `size` begins in `room`.
    pub fn of(self, room: i32, size: i32) -> i32 {
        round((room - size) as f32 * self.share / 100.0 + self.px)
    }
}

/// `background-position` for one layer.
pub(super) fn placed_at(value: &str, units: &Units) -> [Place; 2] {
    let half = Place {
        share: 50.0,
        px: 0.0,
    };
    let (mut out, mut said) = ([Place::default(); 2], [false; 2]);
    let mut last = None;
    for word in split_top(value, ' ') {
        let edge = |share: f32| Place { share, px: 0.0 };
        let named = match word {
            "left" => Some((0, edge(0.0))),
            "right" => Some((0, edge(100.0))),
            "top" => Some((1, edge(0.0))),
            "bottom" => Some((1, edge(100.0))),
            "center" => Some((usize::from(said[0]), half)),
            _ => None,
        };
        if let Some((side, place)) = named {
            (out[side], said[side]) = (place, true);
            last = (word != "center").then_some(side);
            continue;
        }
        let Some(Len::Sum(px, share)) = length(word, units) else {
            continue;
        };
        // After the name of a side it is how far from it.
        let after = last.take().filter(|_| split_top(value, ' ').len() > 2);
        if let Some(side) = after {
            let way = if out[side].share > 50.0 { -1.0 } else { 1.0 };
            out[side].px += way * px;
            out[side].share += way * share;
            continue;
        }
        let side = usize::from(said[0]);
        (out[side], said[side]) = (Place { share, px }, true);
    }
    // One alone leaves the other in the middle.
    match said {
        [true, false] => out[1] = half,
        [false, true] => out[0] = half,
        _ => {}
    }
    out
}

/// `background-size` for one layer; `auto` is all the room.
fn sized_as(value: &str, units: &Units) -> Spread {
    match value.trim() {
        "cover" => return Spread::Cover,
        "contain" => return Spread::Contain,
        _ => {}
    }
    let words = split_top(value, ' ');
    let part = |n: usize| {
        let own = words.get(n).and_then(|w| length(w, units));
        own.filter(|l| matches!(l, Len::Sum(..)))
            .unwrap_or(Len::Auto)
    };
    Spread::Said([part(0), part(1)])
}

/// `mask` and its parts, which are said as those of `background` are.
fn mask(look: &mut Look, name: &str, raw: &str, value: &str, units: &Units) {
    let own = Rc::make_mut(look.mask.get_or_insert_with(Rc::default));
    let each = || split_top(value, ',').into_iter().take(16);
    match name.strip_prefix("-webkit-").unwrap_or(name) {
        "mask-size" => own.sizes = each().map(|v| sized_as(v, units)).collect(),
        "mask-position" => own.places = each().map(|v| placed_at(v, units)).collect(),
        "mask-repeat" => own.again = each().map(goes_on).collect(),
        "mask-image" => own.layers = blends(raw, value, units, Ink::BLACK),
        _ => {
            *own = Mask {
                layers: blends(raw, value, units, Ink::BLACK),
                ..Mask::default()
            };
            for layer in each() {
                let bare: Vec<&str> = split_top(layer, ' ')
                    .into_iter()
                    .filter(|w| !w.contains("gradient(") && !w.starts_with("url("))
                    .collect();
                let bare = bare.join(" ").replace('/', " / ");
                let mut halves = bare.split('/');
                own.places
                    .push(placed_at(halves.next().unwrap_or(""), units));
                own.sizes.push(sized_as(halves.next().unwrap_or(""), units));
                own.again.push(goes_on(&bare));
            }
        }
    }
    look.masked = own.layers.iter().any(|l| l.picture.is_some());
}

fn goes_on(value: &str) -> [Again; 2] {
    let mut said = value.split_ascii_whitespace().filter_map(|w| {
        Some(match w {
            "repeat-x" => (Again::On, Again::Once),
            "repeat-y" => (Again::Once, Again::On),
            "repeat" => (Again::On, Again::On),
            "no-repeat" => (Again::Once, Again::Once),
            "round" => (Again::Round, Again::Round),
            "space" => (Again::Space, Again::Space),
            _ => return None,
        })
    });
    match (said.next(), said.next()) {
        (Some(a), Some(b)) => [a.0, b.1],
        (Some(a), None) => [a.0, a.1],
        _ => [Again::On; 2],
    }
}

/// The shadows round and in a box, the one on top first.
fn shades(value: &str, units: &Units, current: Ink) -> Vec<Shade> {
    let mut out = Vec::new();
    for one in split_top(value, ',').into_iter().take(6) {
        let (mut sizes, mut said) = (Vec::new(), None);
        let mut inside = false;
        for word in split_top(one, ' ') {
            match length(word, units) {
                Some(Len::Sum(px, _)) => sizes.push(round(px).clamp(-400, 400)),
                _ if word == "inset" => inside = true,
                _ => said = ink(word, current).or(said),
            }
        }
        let ink = said.unwrap_or(current);
        if let [x, y, ..] = &sizes[..]
            && ink.a > 0
        {
            out.push(Shade {
                by: (*x, *y),
                blur: sizes.get(2).copied().unwrap_or(0).max(0),
                more: sizes.get(3).copied().unwrap_or(0),
                ink,
                inside,
            });
        }
    }
    out
}

/// A part of what the page draws before or after an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    /// The sign before (0) or after (1) what is quoted, as its language has it.
    Quote(usize),
    /// What the element says of itself by this name.
    Attr(String),
    /// The number counted by this name, or all of them with this between.
    Count(String, Option<String>, Digits),
}

/// How a number is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Digits {
    Plain,
    /// Never fewer than two digits.
    Two,
    Letters(bool),
    Roman(bool),
}

impl Digits {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "decimal" => Digits::Plain,
            "decimal-leading-zero" => Digits::Two,
            "lower-alpha" | "lower-latin" => Digits::Letters(false),
            "upper-alpha" | "upper-latin" => Digits::Letters(true),
            "lower-roman" => Digits::Roman(false),
            "upper-roman" => Digits::Roman(true),
            _ => return None,
        })
    }

    pub fn write(self, n: i32) -> String {
        let (small, large) = match self {
            Digits::Two => return format!("{n:02}"),
            Digits::Letters(large) if n > 0 => {
                let (mut left, mut out) = (n, Vec::new());
                while left > 0 {
                    out.push(char::from(b'a' + ((left - 1) % 26) as u8));
                    left = (left - 1) / 26;
                }
                (out.into_iter().rev().collect::<String>(), large)
            }
            Digits::Roman(large) if (1..4000).contains(&n) => {
                let (mut left, mut out) = (n, String::new());
                for (value, letters) in [
                    (1000, "m"),
                    (900, "cm"),
                    (500, "d"),
                    (400, "cd"),
                    (100, "c"),
                    (90, "xc"),
                    (50, "l"),
                    (40, "xl"),
                    (10, "x"),
                    (9, "ix"),
                    (5, "v"),
                    (4, "iv"),
                    (1, "i"),
                ] {
                    while left >= value {
                        out.push_str(letters);
                        left -= value;
                    }
                }
                (out, large)
            }
            _ => return n.to_string(),
        };
        if large { small.to_uppercase() } else { small }
    }
}

/// What `content` says, in its parts.
fn content(value: &str) -> Option<Vec<Piece>> {
    let mut out = Vec::new();
    let mut rest = value.trim_start();
    while let Some(first) = rest.chars().next() {
        if first == '"' || first == '\'' {
            let mut end = rest.len();
            let mut skip = false;
            for (at, c) in rest.char_indices().skip(1) {
                if core::mem::take(&mut skip) {
                    continue;
                }
                skip = c == '\\';
                if c == first {
                    end = at;
                    break;
                }
            }
            out.push(Piece::Text(unquoted(&rest[1..end])));
            rest = rest.get(end + 1..).unwrap_or("").trim_start();
            continue;
        }
        if first == '/' {
            // What stands after a line is for those who listen.
            break;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '(' | '"' | '\'' | '/'))
            .unwrap_or(rest.len());
        let word = rest[..end].to_ascii_lowercase();
        rest = &rest[end..];
        let mut said = Vec::new();
        if let Some(inner) = rest.strip_prefix('(') {
            let mut depth = 1;
            let close = inner.bytes().position(|b| {
                depth += i32::from(b == b'(') - i32::from(b == b')');
                depth == 0
            });
            let close = close.unwrap_or(inner.len());
            said = split_top(&inner[..close], ',');
            rest = inner.get(close + 1..).unwrap_or("");
        } else if end == 0 {
            rest = &rest[first.len_utf8()..];
        }
        rest = rest.trim_start();
        let at = |n: usize| said.get(n).map_or("", |s: &&str| s.trim());
        let digits = |n: usize| Digits::of(at(n)).unwrap_or(Digits::Plain);
        match word.as_str() {
            "none" | "normal" => return None,
            "attr" => out.push(Piece::Attr(at(0).to_ascii_lowercase())),
            "counter" => out.push(Piece::Count(at(0).to_string(), None, digits(1))),
            "counters" => {
                let between = unquoted(at(1).trim_matches(['"', '\'']));
                out.push(Piece::Count(at(0).to_string(), Some(between), digits(2)));
            }
            "open-quote" => out.push(Piece::Quote(0)),
            "close-quote" => out.push(Piece::Quote(1)),
            _ => {}
        }
    }
    Some(out)
}

/// The words between quotes, with what `\\` stands for.
fn unquoted(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let mut code = 0u32;
        let mut digits = 0;
        while digits < 6
            && let Some(d) = chars.peek().and_then(|c| c.to_digit(16))
        {
            code = code * 16 + d;
            digits += 1;
            chars.next();
        }
        if digits == 0 {
            out.extend(chars.next());
        } else {
            chars.next_if_eq(&' ');
            // Signs of a font that only the page has would be empty boxes.
            let sign = char::from_u32(code);
            out.extend(sign);
        }
    }
    out
}

/// What an element does to a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counts {
    Begins,
    Adds,
    Is,
}

/// `name 2 other` as the names and their numbers.
fn counts(value: &str, how: Counts, other: i32, out: &mut Vec<(Counts, String, i32)>) {
    out.retain(|c| c.0 != how);
    let words = split_top(value, ' ');
    for (at, word) in words.iter().enumerate().take(16) {
        if *word == "none" || word.parse::<i32>().is_ok() {
            continue;
        }
        let number = words.get(at + 1).and_then(|n| n.parse().ok());
        out.push((how, word.to_string(), number.unwrap_or(other)));
    }
}

/// The kind of letters a page means by a list of names.
pub fn family(value: &str) -> Option<Family> {
    value.split(',').find_map(|name| {
        let name = name.trim().trim_matches(['"', '\'']).trim();
        Some(match name {
            "sans-serif" | "system-ui" | "ui-sans-serif" | "ui-rounded" | "-apple-system"
            | "blinkmacsystemfont" | "arial" | "helvetica" | "helvetica neue" | "verdana"
            | "tahoma" | "segoe ui" | "roboto" | "inter" | "open sans" | "noto sans" | "lato"
            | "montserrat" | "poppins" | "source sans pro" | "work sans" | "dm sans" => Family::Ui,
            "serif" | "ui-serif" | "times" | "times new roman" | "georgia" | "garamond"
            | "palatino" | "cambria" | "source serif 4" | "source serif pro"
            | "playfair display" | "merriweather" | "lora" | "linux libertine" | "newsreader"
            | "fraunces" | "instrument serif" | "eb garamond" => Family::Serif,
            "monospace" | "ui-monospace" | "courier" | "courier new" | "consolas" | "menlo"
            | "monaco" | "sfmono-regular" | "jetbrains mono" | "fira code" | "ibm plex mono"
            | "geist mono" | "space mono" | "dm mono" | "roboto mono" => Family::Mono,
            _ => return None,
        })
    })
}

fn font_size(value: &str, units: &Units, parent: &Look) -> Option<f32> {
    let px = match value {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => parent.px / 1.2,
        "larger" => parent.px * 1.2,
        _ => {
            let len = length(value, units).filter(|l| !l.is_auto())?;
            match len {
                Len::Sum(px, share) => px + share * parent.px / 100.0,
                other => other.of(round(parent.px)) as f32,
            }
        }
    };
    (px >= 0.0).then(|| px.clamp(0.0, 400.0))
}

fn line_height(value: &str, units: &Units, px: f32) -> Option<LineHeight> {
    if value == "normal" {
        return Some(LineHeight::Normal);
    }
    if value.starts_with('-') {
        return None;
    }
    if let Some((times, "")) = number(value) {
        return Some(LineHeight::Times(times.clamp(0.0, 20.0)));
    }
    match length(value, units)? {
        Len::Sum(own, share) => Some(LineHeight::Px(
            (own + share * px / 100.0).clamp(0.0, 1000.0),
        )),
        other => Some(LineHeight::Px(other.of(round(px)) as f32)),
    }
}

/// `"wdth" 90`, in thousandths.
fn axis(said: &str) -> Option<([u8; 4], i32)> {
    let (name, much) = said.trim().rsplit_once(char::is_whitespace)?;
    let tag = name.trim().trim_matches(['"', '\'']);
    let much = much.parse::<f32>().ok()?;
    Some((tag.as_bytes().try_into().ok()?, round(much * 1000.0)))
}

fn heavy(look: &mut Look, value: &str, parent: &Look) -> bool {
    let from = parent.weight;
    let own = match value {
        "bolder" => Some(match from {
            0..350 => 400,
            350..550 => 700,
            _ => from.max(900),
        }),
        "lighter" => Some(match from {
            0..550 => from.min(100),
            550..750 => 400,
            _ => 700,
        }),
        _ => weight(value),
    };
    if let Some(own) = own {
        (look.weight, look.bold) = (own, own >= 600);
    }
    own.is_some()
}

/// `font: italic bold 14px/1.4 Georgia, serif`. In the first turn only the size.
fn font(look: &mut Look, value: &str, units: &Units, parent: &Look, turn: usize) {
    let words = split_top(value, ' ');
    let size_of = |word: &str| {
        let size = word.split('/').next().unwrap_or("");
        let plain = number(size).is_some_and(|n| n.1.is_empty());
        font_size(size, units, parent).filter(|_| !plain)
    };
    let Some(at) = words.iter().position(|w| size_of(w).is_some()) else {
        return;
    };
    if turn == 0 {
        look.px = size_of(words[at]).unwrap_or(look.px);
        look.sized = !words[at].ends_with(['%', 'm']) || words[at].ends_with("rem");
        return;
    }
    let before = &words[..at];
    (look.bold, look.weight) = (false, 400);
    look.cuts = None;
    for word in before {
        heavy(look, word, parent);
        if let Some(wide) = stretch(word) {
            Cuts::with(look, |c| c.wide = wide);
        }
    }
    look.italic = before.iter().any(|w| matches!(*w, "italic" | "oblique"));
    let high = words[at].split_once('/').map(|w| w.1);
    look.line = high
        .and_then(|h| line_height(h, units, look.px))
        .unwrap_or(LineHeight::Normal);
    let names = words[at + 1..].join(" ");
    look.family = family(&names).unwrap_or(look.family);
    look.families = Rc::from(names);
}

#[allow(clippy::too_many_lines)]
fn set(
    look: &mut Look,
    name: &str,
    raw: &str,
    value: &str,
    units: &Units,
    parent: &Look,
    turn: usize,
) {
    // What is said by where words begin and end is by the other side where they go left.
    let turned;
    let name = match look.leftward && (name.contains("inline") || name.starts_with("border-")) {
        true => {
            turned = other_way(name);
            turned.as_str()
        }
        false => name,
    };
    let len = |text: &str| length(text, units);
    let current = look.ink;
    let color = |text: &str| ink(text, current);
    match name {
        "font" => font(look, value, units, parent, turn),
        "font-size" => {
            if let Some(px) = font_size(value, units, parent) {
                look.px = px;
                let share = value.ends_with('%')
                    || (value.ends_with("em") && !value.ends_with("rem"))
                    || value.ends_with("er");
                let word = value.ends_with("small") || value.ends_with("large");
                look.sized = match value {
                    _ if share => parent.sized,
                    "medium" => false,
                    _ => !word,
                };
            }
        }
        "color" => look.ink = ink(value, parent.ink).unwrap_or(look.ink),
        "display" => {
            look.item = value.contains("list-item");
            look.closed = value == "flow-root";
            look.caption = value == "table-caption";
            look.lined_table = value == "inline-table" || value == "inline table";
            look.stands = match value {
                "table-header-group" => Stands::First,
                "table-footer-group" => Stands::Last,
                _ => Stands::Among,
            };
            look.display = match value {
                "none" => Display::None,
                "contents" => Display::Contents,
                "block" | "flow-root" | "list-item" | "block flow" => Display::Block,
                "inline" => Display::Inline,
                "inline-block" => Display::InlineBlock,
                "flex" | "-webkit-box" | "-webkit-flex" | "block flex" => Display::Flex,
                "inline-flex" | "inline flex" => Display::InlineFlex,
                "grid" | "block grid" => Display::Grid,
                "inline-grid" => Display::InlineGrid,
                "table" | "inline-table" | "block table" | "inline table" => Display::Table,
                "table-row-group" | "table-header-group" | "table-footer-group" => Display::Group,
                "table-row" => Display::Row,
                "table-cell" => Display::Cell,
                "table-caption" => Display::Block,
                "table-column" => Display::Column,
                "table-column-group" => Display::Columns,
                _ => return,
            };
        }
        "container-type" => {
            look.sealed = value.contains("size");
            look.holds = value
                .contains("size")
                .then(|| Rc::from(look.holds.as_deref().unwrap_or("")));
        }
        "contain" => {
            let keeps = ["layout", "paint", "content", "strict"];
            look.contained = value.split(' ').any(|w| keeps.contains(&w));
        }
        "content-visibility" => look.contained = value != "visible",
        "container-name" if value != "none" => look.holds = Some(Rc::from(value)),
        "container" => {
            let (named, kind) = value.split_once('/').unwrap_or((value, ""));
            look.sealed = kind.contains("size");
            look.holds = look.sealed.then(|| Rc::from(named.trim()));
        }
        "position" => {
            look.position = match value {
                "static" => Position::Normal,
                "relative" | "sticky" | "-webkit-sticky" => Position::Moved,
                "absolute" => Position::Free,
                "fixed" => Position::Fixed,
                _ => return,
            };
            look.sticks = value.ends_with("sticky");
        }
        "top" | "right" | "bottom" | "left" => four(name, value, len, &mut look.inset),
        "inset" => four("", value, len, &mut look.inset),
        "inset-block" | "inset-inline" | "inset-block-start" | "inset-block-end"
        | "inset-inline-start" | "inset-inline-end" | "inset-inline-back" => {
            four(&name[6..], value, len, &mut look.inset);
        }
        "float" => {
            look.float = match value {
                "left" => Some(Side::Left),
                "right" => Some(Side::Right),
                "inline-start" if parent.leftward => Some(Side::Right),
                "inline-start" => Some(Side::Left),
                "inline-end" if parent.leftward => Some(Side::Left),
                "inline-end" => Some(Side::Right),
                _ => None,
            };
        }
        "clear" => {
            look.clear = match value {
                "left" => [true, false],
                "right" => [false, true],
                "inline-start" => [!parent.leftward, parent.leftward],
                "inline-end" => [parent.leftward, !parent.leftward],
                "both" => [true; 2],
                _ => [false; 2],
            };
        }
        "margin" => four("", value, len, &mut look.margin),
        "padding" => four("", value, |w| len(w).filter(not_below), &mut look.padding),
        "width" | "inline-size" => {
            look.width = size_said(name, value, units).unwrap_or(look.width.clone());
        }
        "height" | "block-size" => {
            look.height = size_said(name, value, units).unwrap_or(look.height.clone());
        }
        "min-width" | "min-inline-size" => {
            look.least[0] = size_said(name, value, units).unwrap_or(look.least[0].clone());
        }
        "min-height" | "min-block-size" => {
            look.least[1] = size_said(name, value, units).unwrap_or(look.least[1].clone());
        }
        "max-width" | "max-inline-size" => {
            look.most[0] = size_said(name, value, units).unwrap_or(look.most[0].clone());
        }
        "max-height" | "max-block-size" => {
            look.most[1] = size_said(name, value, units).unwrap_or(look.most[1].clone());
        }
        "box-sizing" => look.border_box = value == "border-box",
        "object-fit" => {
            look.fit = match value {
                "cover" => Fit::Cover,
                "contain" | "scale-down" => Fit::Contain,
                _ => Fit::Stretch,
            };
        }
        "appearance" | "-webkit-appearance" | "-moz-appearance" => look.bare = value == "none",
        "object-position" => look.object_at = Some(placed_at(value, units)),
        "aspect-ratio" => {
            let (w, h) = value.split_once('/').unwrap_or((value, "1"));
            let last = w.split_whitespace().last().unwrap_or("");
            let pair = last.parse::<f32>().ok().zip(h.trim().parse::<f32>().ok());
            look.ratio = pair.filter(|p| p.0 > 0.0 && p.1 > 0.0).map(|p| p.0 / p.1);
        }
        "border-radius" => {
            let read = |text: &str| -> Option<[Len; 4]> {
                let parts: Vec<Len> = split_top(text, ' ').iter().filter_map(|w| len(w)).collect();
                let first = parts.first()?;
                let part = |n: usize, or: usize| parts.get(n).or(parts.get(or)).unwrap_or(first);
                Some([part(0, 0), part(1, 0), part(2, 0), part(3, 1)].map(Len::clone))
            };
            let mut halves = value.split('/');
            if let Some(across) = halves.next().and_then(read) {
                look.radius = across;
                look.radius_down = halves.next().and_then(read);
            }
        }
        "border-top-left-radius" | "border-start-start-radius" => corner(look, 0, value, units),
        "border-top-right-radius" | "border-start-end-radius" => corner(look, 1, value, units),
        "border-bottom-right-radius" | "border-end-end-radius" => corner(look, 2, value, units),
        "border-bottom-left-radius" | "border-end-start-radius" => corner(look, 3, value, units),
        "outline" => {
            let mut own = (3, look.ink, Stroke::Solid);
            let mut lined = false;
            for word in split_top(value, ' ') {
                if let Some(on) = line_style(word) {
                    lined = on;
                    own.2 = stroke(word).unwrap_or_default();
                } else if let Some(w) = width_of_line(word, units) {
                    own.0 = w;
                } else if let Some(c) = color(word) {
                    own.1 = c;
                }
            }
            look.outline = lined.then_some(own);
        }
        "outline-offset" => look.outline_off = len(value).map_or(0, |l| l.of(0).clamp(-100, 100)),
        "text-shadow" => look.word_shades = shades(value, units, current),
        "text-indent" => look.indent = len(value).unwrap_or(Len::ZERO),
        "border-color" => four("", value, color, &mut look.border_ink),
        "border-style" => {
            four("", value, line_style, &mut look.lined);
            four("", value, stroke, &mut look.strokes);
            four("", value, |w| Some(w == "hidden"), &mut look.veiled);
        }
        "border-width" => four("", value, |w| width_of_line(w, units), &mut look.border),
        "background-color" => look.paper = color(value).unwrap_or(look.paper),
        "background-image" => look.blends = blends(raw, value, units, current),
        "background" => {
            look.blends = blends(raw, value, units, current);
            (look.sizes, look.places, look.again) = (Vec::new(), Vec::new(), Vec::new());
            (look.begins_in, look.seen_in) = (Vec::new(), Vec::new());
            let layers = split_top(value, ',');
            for layer in layers.iter().take(16) {
                let bare: Vec<&str> = split_top(layer, ' ')
                    .into_iter()
                    .filter(|w| !w.contains("gradient(") && !w.starts_with("url("))
                    .collect();
                // Where it stands is before the stroke, and how large it is after it.
                let bare = bare.join(" ").replace('/', " / ");
                let mut halves = bare.split('/');
                let place = halves.next().unwrap_or("");
                let size = halves.next().unwrap_or("");
                look.places.push(placed_at(place, units));
                look.sizes.push(sized_as(size, units));
                look.again.push(goes_on(&bare));
                let mut parts = bare.split_ascii_whitespace().filter_map(Part::named);
                let first = parts.next();
                look.begins_in.push(first.unwrap_or(Part::Padding));
                let seen = parts.next().or(first);
                look.seen_in.push(seen.unwrap_or(Part::Border));
            }
            look.paper = Ink::NONE;
            // The last of several layers is the one that has a colour.
            for word in split_top(layers.last().unwrap_or(&""), ' ') {
                if let Some(paper) = color(word) {
                    look.paper = paper;
                }
            }
        }
        "font-weight" => {
            heavy(look, value, parent);
        }
        "font-style" => look.italic = value.starts_with("italic") || value.starts_with("oblique"),
        "font-stretch" | "font-width" => {
            if let Some(wide) = stretch(value) {
                Cuts::with(look, |c| c.wide = wide);
            }
        }
        "font-variation-settings" => {
            let axes = split_top(value, ',').into_iter().filter_map(axis);
            Cuts::with(look, |c| c.axes = axes.collect());
        }
        "font-kerning" => Cuts::with(look, |c| c.apart = value == "none"),
        "font-optical-sizing" => Cuts::with(look, |c| c.alike = value == "none"),
        "font-family" => {
            look.family = family(value).unwrap_or(look.family);
            look.families = Rc::from(value);
        }
        "line-height" => {
            look.line = line_height(value, units, look.px).unwrap_or(look.line);
        }
        "letter-spacing" => {
            look.spacing = match len(value) {
                Some(Len::Sum(px, share)) => px + share * look.px / 100.0,
                _ => 0.0,
            };
        }
        "direction" => look.leftward = value == "rtl",
        _ if moves(name) => {
            let name = name.strip_prefix("-webkit-").unwrap_or(name);
            let own = look.moving.get_or_insert_default();
            Rc::make_mut(own).say(name, raw, value);
        }
        "text-align" => {
            look.across = match value {
                "end" if look.leftward => Across::Left,
                "center" | "-webkit-center" => Across::Middle,
                "right" | "end" => Across::End,
                "justify" => Across::Even,
                "start" => Across::Start,
                _ => Across::Left,
            };
        }
        "text-decoration" | "text-decoration-line" => {
            look.underline = value.contains("underline");
            look.struck = value.contains("line-through");
            let mut rule = Rule {
                over: value.contains("overline"),
                ..Rule::default()
            };
            if name == "text-decoration" {
                for word in split_top(value, ' ') {
                    match word {
                        "wavy" => rule.how = Drawn::Wavy,
                        "dotted" => rule.how = Drawn::Dotted,
                        "dashed" => rule.how = Drawn::Dashed,
                        "double" => rule.how = Drawn::Double,
                        _ => match len(word) {
                            Some(l) if !l.is_auto() => rule.thick = Some(l.exact(look.px)),
                            _ => rule.ink = color(word).or(rule.ink),
                        },
                    }
                }
            }
            look.rule = (rule != Rule::default()).then(|| Rc::new(rule));
        }
        "text-decoration-color"
        | "text-decoration-style"
        | "text-decoration-thickness"
        | "text-underline-offset" => {
            let rule = Rc::make_mut(look.rule.get_or_insert_default());
            let size = len(value).filter(|l| !l.is_auto());
            let size = size.map(|l| l.exact(look.px));
            match name {
                "text-decoration-color" => rule.ink = color(value),
                "text-decoration-thickness" => rule.thick = size,
                "text-underline-offset" => rule.off = size,
                _ => {
                    rule.how = match value {
                        "wavy" => Drawn::Wavy,
                        "dotted" => Drawn::Dotted,
                        "dashed" => Drawn::Dashed,
                        "double" => Drawn::Double,
                        _ => Drawn::Solid,
                    };
                }
            }
        }
        // Seen through, it stands for the colour of the words of the field itself.
        "accent-color" if value == "currentcolor" => look.accent = Some(Ink::NONE),
        "accent-color" => look.accent = color(value),
        "overflow-wrap" | "word-wrap" | "word-break" => {
            let anywhere = matches!(value, "anywhere" | "break-word" | "break-all");
            look.breaks = anywhere || (look.breaks && value == "normal" && name == "word-break");
            if name == "word-break" {
                look.breaks_all = value == "break-all";
            }
        }
        "caption-side" => look.below = value == "bottom",
        "table-layout" => look.fixed = value == "fixed",
        "text-overflow" => look.dots = value.contains("ellipsis"),
        "-webkit-line-clamp" | "line-clamp" => look.clamp = value.parse().ok().filter(|n| *n > 0),
        "counter-reset" => counts(raw, Counts::Begins, 0, &mut look.counts),
        "counter-increment" => counts(raw, Counts::Adds, 1, &mut look.counts),
        "counter-set" => counts(raw, Counts::Is, 0, &mut look.counts),
        "isolation" if value == "isolate" => look.layer = look.layer.or(Some(0)),
        "text-transform" => {
            look.letters = match value {
                "uppercase" => Letters::Upper,
                "lowercase" => Letters::Lower,
                "capitalize" => Letters::Capital,
                _ => Letters::AsWritten,
            };
        }
        "white-space" => {
            look.spaces = match value {
                "nowrap" => Spaces::NoWrap,
                "pre" => Spaces::Pre,
                "pre-wrap" | "break-spaces" => Spaces::Kept,
                "pre-line" => Spaces::Lines,
                "normal" => Spaces::Normal,
                _ => look.spaces,
            };
        }
        // The two halves of `white-space`. What one says does not undo the other: a
        // line that may not be broken stays so when its spaces are to be kept.
        "white-space-collapse" => {
            look.spaces = match (value, look.spaces) {
                ("preserve" | "break-spaces", was) if was.holds() => Spaces::Pre,
                (_, was) if was.holds() => Spaces::NoWrap,
                ("preserve" | "break-spaces", _) => Spaces::Kept,
                ("preserve-breaks", _) => Spaces::Lines,
                ("collapse", _) => Spaces::Normal,
                (_, was) => was,
            };
        }
        "text-wrap" | "text-wrap-mode" => {
            look.spaces = match (value, look.spaces) {
                ("nowrap", was) if was.kept() => Spaces::Pre,
                ("nowrap", _) => Spaces::NoWrap,
                ("wrap", Spaces::Pre) => Spaces::Kept,
                ("wrap", Spaces::NoWrap) => Spaces::Normal,
                (_, was) => was,
            };
        }
        "vertical-align" => {
            look.hang = match value {
                "middle" => Hang::Middle,
                "top" => Hang::Top,
                "bottom" => Hang::Bottom,
                "text-top" => Hang::WordsTop,
                "text-bottom" => Hang::WordsBottom,
                _ => Hang::Line,
            };
            look.lift = match value {
                "super" => parent.px / 3.0 + 1.0,
                "sub" => -(parent.px / 5.0 + 1.0),
                _ => match len(value) {
                    Some(l) if !l.is_auto() => l.exact(look.line_exact()),
                    _ => 0.0,
                },
            };
            look.raised = parent.raised + round(look.lift);
        }
        "opacity" => {
            if let Some((v, unit)) = number(value) {
                let v = if unit == "%" { v / 100.0 } else { v };
                look.opacity = v.clamp(0.0, 1.0);
            }
        }
        "visibility" => {
            look.hidden = value != "visible";
            look.fallen = value == "collapse";
        }
        "overflow" | "overflow-x" | "overflow-y" => {
            let cut = split_top(value, ' ').iter().any(|v| *v != "visible");
            look.cut = cut || (look.cut && name != "overflow");
            let words = split_top(value, ' ');
            let turns = |w: Option<&&str>| matches!(w, Some(&("auto" | "scroll" | "overlay")));
            if name != "overflow-y" {
                look.scrolls[0] = turns(words.first());
            }
            if name != "overflow-x" {
                look.scrolls[1] = turns(words.last());
            }
        }
        "scrollbar-width" => look.barless = value == "none",
        "clip" => {
            let inner = value
                .strip_prefix("rect(")
                .and_then(|v| v.strip_suffix(')'));
            let sides = inner.map(|v| {
                let at = if v.contains(',') { ',' } else { ' ' };
                split_top(v, at)
                    .iter()
                    .map(|w| len(w))
                    .collect::<Option<Vec<Len>>>()
            });
            match sides {
                Some(Some(sides)) => look.clip = <[Len; 4]>::try_from(sides).ok(),
                None if value == "auto" => look.clip = None,
                _ => {}
            }
        }
        "filter" | "-webkit-filter" => {
            if let Some(all) = filters(value, units, current) {
                Rc::make_mut(look.finish.get_or_insert_default()).filters = all;
            }
        }
        "backdrop-filter" | "-webkit-backdrop-filter" => {
            if let Some(all) = filters(value, units, current) {
                look.behind = (!all.is_empty()).then(|| Rc::from(all));
            }
        }
        "mix-blend-mode" => {
            if let Some(mix) = Mix::read(value) {
                Rc::make_mut(look.finish.get_or_insert_default()).mix = mix;
            }
        }
        "clip-path" => {
            let shape = Shape::read(value, units);
            if shape.is_some() || value == "none" {
                Rc::make_mut(look.finish.get_or_insert_default()).shape = shape;
            }
            // Used to hide words that are only to be read aloud.
            if value.replace(' ', "") == "inset(50%)" || value.starts_with("inset(100%") {
                look.width = Len::px(1.0);
                look.height = Len::px(1.0);
                look.cut = true;
            }
        }
        "background-size" => {
            let each = split_top(value, ',').into_iter().take(16);
            look.sizes = each.map(|v| sized_as(v, units)).collect();
        }
        "background-position" => {
            let each = split_top(value, ',').into_iter().take(16);
            look.places = each.map(|v| placed_at(v, units)).collect();
        }
        "background-repeat" => {
            let each = split_top(value, ',').into_iter().take(16);
            look.again = each.map(goes_on).collect();
        }
        "background-position-x" | "background-position-y" => {
            let side = usize::from(name.ends_with('y'));
            for (n, one) in split_top(value, ',').into_iter().take(16).enumerate() {
                let one = match one {
                    "x-start" => "left",
                    "x-end" => "right",
                    "y-start" => "top",
                    "y-end" => "bottom",
                    one => one,
                };
                let named = ["left", "right", "top", "bottom", "center"].contains(&one);
                let whole = match side {
                    1 if !named => format!("0 {one}"),
                    _ => one.to_string(),
                };
                if look.places.len() <= n {
                    look.places.push([Place::default(); 2]);
                }
                look.places[n][side] = placed_at(&whole, units)[side];
            }
        }
        "background-origin" => {
            look.begins_in = split_top(value, ',')
                .into_iter()
                .filter_map(Part::named)
                .collect();
        }
        "background-clip" | "-webkit-background-clip" => {
            look.in_words = value.contains("text");
            look.seen_in = split_top(value, ',')
                .into_iter()
                .filter_map(Part::named)
                .collect();
        }
        "-webkit-text-fill-color" => look.ink = color(value).unwrap_or(look.ink),
        "box-shadow" => look.shades = shades(value, units, current),
        "mask"
        | "mask-image"
        | "mask-size"
        | "mask-position"
        | "mask-repeat"
        | "-webkit-mask"
        | "-webkit-mask-image"
        | "-webkit-mask-size"
        | "-webkit-mask-position"
        | "-webkit-mask-repeat" => mask(look, name, raw, value, units),
        "z-index" => {
            let far = |v: i64| v.clamp(i32::MIN.into(), i32::MAX.into()) as i32;
            match value.parse::<i64>() {
                Ok(v) => look.layer = Some(far(v)),
                Err(_) if value == "auto" => look.layer = None,
                Err(_) => {}
            }
        }
        "transform"
        | "translate"
        | "rotate"
        | "scale"
        | "transform-origin"
        | "-webkit-transform"
        | "-webkit-transform-origin" => {
            shifted(
                look,
                name.strip_prefix("-webkit-").unwrap_or(name),
                value,
                units,
            );
        }
        "list-style-position" => look.sign_inside = value == "inside",
        "list-style" | "list-style-type" => {
            // Words of the page's own stand in quotes, and may hold spaces.
            let quoted = raw.trim_start().starts_with(['"', '\'']);
            let said = content(raw).filter(|_| quoted);
            look.sign_said = said.and_then(|p| match p.into_iter().next() {
                Some(Piece::Text(text)) => Some(Rc::from(text)),
                _ => None,
            });
            if look.sign_said.is_some() {
                look.sign = Sign::Dot;
                return;
            }
            for word in split_top(value, ' ') {
                look.sign_inside |= word == "inside";
                look.sign = match word {
                    "none" => Sign::None,
                    "disc" => Sign::Dot,
                    "circle" => Sign::Ring,
                    "square" => Sign::Square,
                    "disclosure-closed" => Sign::Arrow(false),
                    "disclosure-open" => Sign::Arrow(true),
                    _ => match Digits::of(word) {
                        Some(digits) => Sign::Number(digits),
                        None => continue,
                    },
                };
            }
        }
        "content" => look.content = content(raw),
        "flex-direction" => {
            look.down = value.starts_with("column");
            look.backwards = value.ends_with("reverse");
        }
        "flex-wrap" => look.wraps = value.starts_with("wrap"),
        "flex-flow" => {
            for word in split_top(value, ' ') {
                match word {
                    "wrap" | "wrap-reverse" => look.wraps = true,
                    "nowrap" => look.wraps = false,
                    _ => {
                        look.down = word.starts_with("column");
                        look.backwards = word.ends_with("reverse");
                    }
                }
            }
        }
        "flex" => {
            let (grow, shrink, basis) = match value {
                "none" => (0.0, 0.0, Len::Auto),
                "auto" => (1.0, 1.0, Len::Auto),
                _ => {
                    let mut numbers = Vec::new();
                    let mut basis = None;
                    for word in split_top(value, ' ') {
                        match number(word) {
                            Some((v, "")) if numbers.len() < 2 => numbers.push(v),
                            _ => basis = sized(word, units).or(basis),
                        }
                    }
                    if numbers.is_empty() && basis.is_none() {
                        return;
                    }
                    let grow = numbers.first().copied().unwrap_or(1.0);
                    let shrink = numbers.get(1).copied().unwrap_or(1.0);
                    (grow, shrink, basis.unwrap_or(Len::ZERO))
                }
            };
            look.grow = grow.clamp(0.0, 1.0e4);
            look.shrink = shrink.clamp(0.0, 1.0e4);
            look.basis = basis;
        }
        "flex-grow" => look.grow = number(value).map_or(0.0, |n| n.0.clamp(0.0, 1.0e4)),
        "flex-shrink" => look.shrink = number(value).map_or(1.0, |n| n.0.clamp(0.0, 1.0e4)),
        "flex-basis" => look.basis = sized(value, units).unwrap_or(Len::Auto),
        "order" => look.order = value.parse().unwrap_or(0),
        "justify-content" => look.justify = align(value).unwrap_or(look.justify),
        "align-items" => look.align = align(value).unwrap_or(look.align),
        "align-content" => look.align_all = align(value).unwrap_or(look.align_all),
        "align-self" => look.align_self = align(value).unwrap_or(Align::Auto),
        "justify-items" => look.justify_items = align(value).unwrap_or(look.justify_items),
        "justify-self" => look.justify_self = align(value).unwrap_or(Align::Auto),
        "place-items" | "place-content" | "place-self" => {
            let words = split_top(value, ' ');
            let (Some(a), Some(b)) = (
                words.first().and_then(|w| align(w)),
                words.last().and_then(|w| align(w)),
            ) else {
                return;
            };
            match name {
                "place-items" => (look.align, look.justify_items) = (a, b),
                "place-self" => (look.align_self, look.justify_self) = (a, b),
                _ => (look.align_all, look.justify) = (a, b),
            }
        }
        "gap" | "grid-gap" => {
            let words = split_top(value, ' ');
            let is_said = [words.first(), words.last()].map(|w| w.is_some_and(|w| *w != "normal"));
            let part = |w: &&str| {
                if *w == "normal" {
                    Some(Len::ZERO)
                } else {
                    len(w)
                }
            };
            let (row, column) = (words.first().and_then(part), words.last().and_then(part));
            if let (Some(row), Some(column)) = (row, column) {
                look.gap = [row, column];
                look.gapped = is_said;
            }
        }
        // The room between the cells of a table. Lines that are one lie on each other.
        "border-spacing" => {
            let parts = split_top(value, ' ');
            let part = |n: usize| parts.get(n).and_then(|w| len(w));
            look.gap[1] = part(0).unwrap_or(Len::ZERO);
            look.gap[0] = part(1).unwrap_or(look.gap[1].clone());
        }
        "border-collapse" => look.joins = value == "collapse",
        "row-gap" | "grid-row-gap" => {
            look.gap[0] = len(value).unwrap_or(Len::ZERO);
            look.gapped[0] = value != "normal";
        }
        "column-gap" | "grid-column-gap" => {
            look.gap[1] = len(value).unwrap_or(Len::ZERO);
            look.gapped[1] = value != "normal";
        }
        "columns" | "-webkit-columns" => {
            let words = || split_top(value, ' ').into_iter();
            look.columned.count = words().find_map(super::columns::count);
            look.columned.wide = words()
                .filter(|w| super::columns::count(w).is_none())
                .find_map(|w| super::columns::width(len(w)));
        }
        "column-fill" => look.columned.filled = value == "auto",
        "column-count" | "-webkit-column-count" => {
            look.columned.count = super::columns::count(value);
        }
        "column-width" | "-webkit-column-width" => {
            look.columned.wide = super::columns::width(len(value));
        }
        "column-rule" | "-webkit-column-rule" => {
            let (mut wide, mut ink, mut how) = (3, None, None);
            for word in split_top(value, ' ') {
                if let Some(on) = line_style(word) {
                    how = stroke(word).filter(|_| on);
                } else if let Some(w) = width_of_line(word, units) {
                    wide = w;
                } else {
                    ink = color(word);
                }
            }
            look.columned.rule = (if how.is_some() { wide } else { 0 }, ink, how);
        }
        "column-rule-color" => look.columned.rule.1 = color(value),
        "column-rule-style" => {
            look.columned.rule.2 = stroke(value).filter(|_| line_style(value) == Some(true));
            if look.columned.rule.0 == 0 && look.columned.rule.2.is_some() {
                look.columned.rule.0 = 3;
            }
        }
        "column-rule-width" => {
            look.columned.rule.0 = width_of_line(value, units).unwrap_or(3);
        }
        "column-span" | "-webkit-column-span" => look.spans_all = value == "all",
        "break-before"
        | "break-after"
        | "-webkit-column-break-before"
        | "-webkit-column-break-after" => {
            let last = name.ends_with("after");
            look.parted[usize::from(last)] = matches!(value, "column" | "always" | "all");
        }
        "break-inside" | "page-break-inside" | "-webkit-column-break-inside" => {
            look.stays = value.starts_with("avoid");
        }
        "grid-template-columns" => {
            look.columns = tracks(value, units, 0).unwrap_or_default();
            look.named[0] = named(value);
        }
        "grid-template-rows" => {
            look.rows = tracks(value, units, 0).unwrap_or_default();
            look.named[1] = named(value);
        }
        "grid-template-areas" => look.areas = areas(raw),
        "grid-template" | "grid" => {
            if raw.contains(['"', '\'']) {
                look.areas = areas(raw);
                let (rows, _) = value.rsplit_once('/').unwrap_or((value, ""));
                look.rows = beside_areas(rows, units);
                if let Some((_, columns)) = value.rsplit_once('/') {
                    look.columns = tracks(columns, units, 0).unwrap_or_default();
                }
            } else if let Some((rows, columns)) = value.split_once('/') {
                look.rows = tracks(rows, units, 0).unwrap_or_default();
                look.columns = tracks(columns, units, 0).unwrap_or_default();
                look.named = [named(columns), named(rows)];
            }
        }
        "grid-auto-flow" => {
            look.by_column = value.starts_with("column");
            look.dense = value.contains("dense");
        }
        "grid-auto-columns" => {
            look.auto_columns = track(value, units).unwrap_or(Track::Auto);
        }
        "grid-auto-rows" => look.auto_rows = track(value, units).unwrap_or(Track::Auto),
        "grid-column" => look.column = grid_lines(raw),
        "grid-row" => look.row = grid_lines(raw),
        "grid-column-start" => look.column[0] = grid_line(raw),
        "grid-column-end" => look.column[1] = grid_line(raw),
        "grid-row-start" => look.row[0] = grid_line(raw),
        "grid-row-end" => look.row[1] = grid_line(raw),
        "grid-area" => {
            let parts: Vec<&str> = raw.split('/').collect();
            if let [one] = parts.as_slice() {
                let line = grid_line(one);
                let both = matches!(line, Line::Area(_));
                let end = if both { line.clone() } else { Line::Auto };
                look.row = [line.clone(), end.clone()];
                look.column = if both {
                    [line, end]
                } else {
                    [Line::Auto, Line::Auto]
                };
            } else {
                let at = |n: usize| parts.get(n).map_or(Line::Auto, |p| grid_line(p));
                look.row = [at(0), at(2)];
                look.column = [at(1), at(3)];
            }
        }
        _ => {
            if let Some(side) = name.strip_prefix("margin-") {
                four(side, value, len, &mut look.margin);
            } else if let Some(side) = name.strip_prefix("padding-") {
                four(side, value, |w| len(w).filter(not_below), &mut look.padding);
            } else if let Some(rest) = name.strip_prefix("border") {
                border(look, rest.trim_start_matches('-'), value, units);
            }
        }
    }
}

/// A length for a side of a box, with the words that only sizes know.
fn sized(value: &str, units: &Units) -> Option<Len> {
    match value {
        "none" | "auto" | "content" => Some(Len::Auto),
        "fit-content" | "-moz-fit-content" | "-webkit-fit-content" => Some(Len::MaxContent),
        "stretch" | "-webkit-fill-available" | "-moz-available" => Some(Len::Sum(0.0, 100.0)),
        _ => length(value, units),
    }
}

/// The width or height of a box as it is said; `None` when it is no such thing, which is
/// then as if nobody had said it.
fn size_said(name: &str, value: &str, units: &Units) -> Option<Len> {
    match (value, name.starts_with("max-")) {
        ("none", false) | ("auto", true) | ("content", _) => return None,
        _ => {}
    }
    let sum = value.contains('(');
    sized(value, units).filter(|l| sum || not_below(l))
}

/// Whether a length is not below nothing, as far as can be told.
fn not_below(len: &Len) -> bool {
    !matches!(len, Len::Sum(px, share) if *px < 0.0 || *share < 0.0)
}

fn width_of_line(word: &str, units: &Units) -> Option<i32> {
    match word {
        "thin" => Some(1),
        "medium" => Some(3),
        "thick" => Some(5),
        _ => {
            let len = length(word, units)?;
            let Len::Sum(px, _) = len else {
                return None;
            };
            if px < 0.0 && !word.contains('(') {
                return None;
            }
            // The thinnest line that is there at all can be seen.
            Some(if px > 0.0 {
                (px as i32).clamp(1, 10_000)
            } else {
                0
            })
        }
    }
}

/// `border`, `border-top`, `border-top-color` and the like.
fn border(look: &mut Look, rest: &str, value: &str, units: &Units) {
    let current = look.ink;
    let (side, what) = match rest.rsplit_once('-') {
        Some((side, what @ ("color" | "style" | "width"))) => (side, what),
        _ => (rest, ""),
    };
    let which = sides(side);
    if which.is_empty() {
        return;
    }
    match what {
        "color" => four(side, value, |w| ink(w, current), &mut look.border_ink),
        "style" => {
            four(side, value, line_style, &mut look.lined);
            four(side, value, stroke, &mut look.strokes);
            four(side, value, |w| Some(w == "hidden"), &mut look.veiled);
        }
        "width" => four(side, value, |w| width_of_line(w, units), &mut look.border),
        _ => {
            let (mut lined, mut wide, mut color) = (false, 3, current);
            let (mut how, mut veiled) = (Stroke::Solid, false);
            // Each may be said once; with anything else in it nothing of it counts.
            let mut said = [false; 3];
            for word in split_top(value, ' ') {
                let kind = if let Some(on) = line_style(word) {
                    lined = on;
                    how = stroke(word).unwrap_or_default();
                    veiled = word == "hidden";
                    0
                } else if let Some(w) = width_of_line(word, units) {
                    wide = w;
                    1
                } else if let Some(c) = ink(word, current) {
                    color = c;
                    2
                } else {
                    return;
                };
                if core::mem::replace(&mut said[kind], true) {
                    return;
                }
            }
            for &side in which {
                look.lined[side] = lined;
                look.strokes[side] = how;
                look.veiled[side] = veiled;
                look.border[side] = wide;
                look.border_ink[side] = color;
            }
        }
    }
}

/// How a box is moved, turned and made larger: first by `translate`, `rotate` and `scale`,
/// and then by each step of `transform`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shift {
    first: [Option<Step>; 3],
    steps: Vec<Step>,
    /// The point that stays where it is; the middle if unsaid.
    origin: Option<[Place; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Move(Len, Len),
    By([f32; 4]),
}

/// `[a b c d e f]`: x goes to ax + cy + e and y to bx + dy + f.
pub type Matrix = [f32; 6];

impl Shift {
    pub fn is_none(&self) -> bool {
        self.steps.is_empty() && self.first.iter().all(Option::is_none)
    }

    /// Only what `transform` itself says.
    pub fn steps_only(&self) -> Shift {
        Shift {
            steps: self.steps.clone(),
            ..Shift::default()
        }
    }

    /// What it comes to for a box this large, about its own point.
    pub fn matrix(&self, (w, h): (f32, f32)) -> Matrix {
        let mut m: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        for step in self.first.iter().flatten().chain(&self.steps) {
            let [a, b, c, d, e, f] = m;
            let [oa, ob, oc, od, oe, of] = match step {
                Step::Move(x, y) => [1.0, 0.0, 0.0, 1.0, x.exact(w), y.exact(h)],
                Step::By([a, b, c, d]) => [*a, *b, *c, *d, 0.0, 0.0],
            };
            m = [
                a * oa + c * ob,
                b * oa + d * ob,
                a * oc + c * od,
                b * oc + d * od,
                a * oe + c * of + e,
                b * oe + d * of + f,
            ];
        }
        m
    }

    /// The point that stays where it is, from the corner of a box this large.
    pub fn origin(&self, (w, h): (f32, f32)) -> (i32, i32) {
        let (w, h) = (super::value::round(w), super::value::round(h));
        match self.origin {
            Some([x, y]) => (x.of(w, 0), y.of(h, 0)),
            None => (w / 2, h / 2),
        }
    }
}

/// `transform`, and what says one part of it.
fn shifted(look: &mut Look, name: &str, value: &str, units: &Units) {
    let mut own = look.shift.as_deref().cloned().unwrap_or_default();
    let len = |text: &str| length(text.trim(), units).filter(|l| !l.is_auto());
    let share = |text: &str| {
        let (v, unit) = number(text.trim())?;
        let v = if unit == "%" { v / 100.0 } else { v };
        matches!(unit, "" | "%").then_some(v)
    };
    let turn = |degrees: f32| {
        let (sine, cosine) = super::blend::turned(degrees);
        Step::By([cosine, sine, -sine, cosine])
    };
    let slope = |degrees: f32| {
        let (sine, cosine) = super::blend::turned(degrees);
        sine / if (-0.001..0.001).contains(&cosine) {
            0.001
        } else {
            cosine
        }
    };
    let words = split_top(value, ' ');
    match name {
        "transform-origin" => {
            own.origin = Some(placed_at(&words[..words.len().min(2)].join(" "), units))
        }
        "translate" if value == "none" => own.first[0] = None,
        "translate" => {
            let Some(x) = words.first().and_then(|w| len(w)) else {
                return;
            };
            let y = words.get(1).and_then(|w| len(w)).unwrap_or(Len::ZERO);
            own.first[0] = Some(Step::Move(x, y));
        }
        "rotate" if value == "none" => own.first[1] = None,
        "rotate" => {
            let Some(degrees) = words.last().and_then(|w| super::blend::angle(w)) else {
                return;
            };
            // Round another axis than the one toward the reader is not followed.
            let flat = words.len() == 1 || words[0] == "z";
            own.first[1] = flat.then(|| turn(degrees));
        }
        "scale" if value == "none" => own.first[2] = None,
        "scale" => {
            let Some(x) = words.first().and_then(|w| share(w)) else {
                return;
            };
            let y = words.get(1).and_then(|w| share(w)).unwrap_or(x);
            own.first[2] = Some(Step::By([x, 0.0, 0.0, y]));
        }
        _ => {
            let mut steps = Vec::new();
            for part in words.iter().filter(|_| value != "none") {
                let Some((kind, inner)) = part
                    .split_once('(')
                    .and_then(|(kind, inner)| Some((kind, inner.strip_suffix(')')?)))
                else {
                    return;
                };
                let parts = split_top(inner, ',');
                let first = parts[0];
                let second = parts.get(1).copied();
                let one = || super::blend::angle(first);
                let step = match kind {
                    "translate" | "translate3d" => {
                        len(first).map(|x| Step::Move(x, second.and_then(len).unwrap_or(Len::ZERO)))
                    }
                    "translatex" => len(first).map(|x| Step::Move(x, Len::ZERO)),
                    "translatey" => len(first).map(|y| Step::Move(Len::ZERO, y)),
                    "scale" | "scale3d" => share(first)
                        .map(|x| Step::By([x, 0.0, 0.0, second.and_then(share).unwrap_or(x)])),
                    "scalex" => share(first).map(|x| Step::By([x, 0.0, 0.0, 1.0])),
                    "scaley" => share(first).map(|y| Step::By([1.0, 0.0, 0.0, y])),
                    "rotate" | "rotatez" => one().map(turn),
                    // Seen from far away, what leans back is only less high.
                    "rotatex" => {
                        one().map(|a| Step::By([1.0, 0.0, 0.0, super::blend::turned(a).1]))
                    }
                    "rotatey" => {
                        one().map(|a| Step::By([super::blend::turned(a).1, 0.0, 0.0, 1.0]))
                    }
                    "skew" => one().map(|x| {
                        let y = second.and_then(super::blend::angle).unwrap_or(0.0);
                        Step::By([1.0, slope(y), slope(x), 1.0])
                    }),
                    "skewx" => one().map(|x| Step::By([1.0, 0.0, slope(x), 1.0])),
                    "skewy" => one().map(|y| Step::By([1.0, slope(y), 0.0, 1.0])),
                    "matrix" | "matrix3d" => {
                        let all: Vec<f32> = parts.iter().filter_map(|p| share(p)).collect();
                        let at: &[usize] = match all.len() {
                            6 => &[0, 1, 2, 3, 4, 5],
                            16 => &[0, 1, 4, 5, 12, 13],
                            _ => return,
                        };
                        let v = |n: usize| all[at[n]];
                        steps.push(Step::Move(Len::px(v(4)), Len::px(v(5))));
                        Some(Step::By([v(0), v(1), v(2), v(3)]))
                    }
                    "translatez" | "perspective" | "rotate3d" | "scalez" => continue,
                    _ => None,
                };
                // One that cannot be read makes nothing of all.
                let Some(step) = step else {
                    return;
                };
                steps.push(step);
            }
            own.steps = steps;
        }
    }
    look.shift = Some(Rc::new(own));
}

/// The sizes of the rows that stand after the names of what is in them.
fn beside_areas(rows: &str, units: &Units) -> Vec<Track> {
    let mut out: Vec<Track> = Vec::new();
    let mut named = false;
    for word in split_top(rows, ' ') {
        if word.starts_with(['"', '\'']) {
            if core::mem::replace(&mut named, true) {
                out.push(Track::Auto);
            }
        } else if let Some(size) = track(word, units).filter(|_| named) {
            out.push(size);
            named = false;
        }
    }
    if named {
        out.push(Track::Auto);
    }
    out
}

fn areas(raw: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = raw;
    while let Some(open) = rest.find(['"', '\'']) {
        let quote = rest.as_bytes()[open] as char;
        let Some(close) = rest[open + 1..].find(quote) else {
            break;
        };
        let row = &rest[open + 1..open + 1 + close];
        out.push(
            row.split_whitespace()
                .take(64)
                .map(str::to_string)
                .collect(),
        );
        rest = &rest[open + close + 2..];
        if out.len() >= 200 {
            break;
        }
    }
    out
}
