// SPDX-License-Identifier: Apache-2.0
//! Where everything on a page is: blocks under each other, what floats beside them, and
//! what is placed by rows, grids, tables or numbers of its own. Each box is laid out by
//! itself, in places counted from its own corner, so that it can be moved afterwards.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::string::ToString;
use alloc::vec::Vec;

use super::boxes::{Bx, Kind};
use super::joined::Joined;
use super::look::{Align, Display, Framed, Look, Position, Side};
use super::value::{Len, PARTS, in_parts, nearest, round};

/// The furthest anything is from anything.
const FAR: i32 = 1 << 26;
/// Where sums of sizes end, so that a few more may be added to them.
pub const FURTHEST: i32 = 1 << 28;

/// `a` and `b` together, but no further than anything goes.
pub fn on(a: i32, b: i32) -> i32 {
    a.saturating_add(b).clamp(-FURTHEST, FURTHEST)
}

/// Sums that stop at [`FURTHEST`]: pages may say any size, and many of them.
pub trait Total: Iterator<Item = i32> + Sized {
    fn total(self) -> i32 {
        let far = i64::from(FURTHEST);
        self.map(i64::from).sum::<i64>().clamp(-far, far) as i32
    }
}

impl<I: Iterator<Item = i32>> Total for I {}

/// So many of the same, no longer than anything is.
pub fn times(a: i32, count: i32) -> i32 {
    a.saturating_mul(count).clamp(-FURTHEST, FURTHEST)
}

/// How deep boxes are followed. Those further in are left out.
pub const DEEPEST: usize = 220;

/// Something drawn by a box itself.
#[derive(Debug)]
pub enum Mark {
    /// Words on a line: where they begin, their line, and how wide they are.
    Words {
        x: i32,
        base: i32,
        text: String,
        wide: i32,
        look: Rc<Look>,
        link: Option<usize>,
    },
    /// What lies behind a stretch of a line.
    Back {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        look: Rc<Look>,
    },
    /// Where an element that is part of a line begins.
    Name(usize, i32),
    /// Where a line begins and ends, for those that are cut into columns.
    Line(i32, i32),
    /// Where the part of an element that is on this line stands.
    Place {
        at: usize,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    },
}

/// A box that has its place.
#[derive(Debug, Default)]
pub struct Frag<'b> {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub look: Option<Rc<Look>>,
    pub at: Option<usize>,
    /// Where it is among the elements of the page, in the order they are written.
    pub order: usize,
    pub link: Option<usize>,
    pub marks: Vec<Mark>,
    pub kids: Vec<Frag<'b>>,
    /// A picture or a field, which is never cut.
    pub solid: bool,
    /// How far it is moved from where it stands.
    pub moved: (i32, i32),
    /// How it is turned and made larger, about which point from its corner.
    pub turn: Option<(super::look::Matrix, (i32, i32))>,
    /// How much of it, from the top and from the bottom, is not on its ground: what stands
    /// over and under a table.
    pub above: (i32, i32),
    /// The line its first words stand on.
    pub base: Option<i32>,
    /// The line its last words stand on, which others in a line stand on too.
    pub last: Option<i32>,
    /// How high what is in it is, with its edges, whatever height it was given.
    pub filled: i32,
    /// The empty room it wants over and under it, with that of what is at its edges.
    pub(super) margin: (Gap, Gap),
    /// What is to be placed by the first box around that others are placed by.
    pub(super) free: Vec<Free<'b>>,
}

impl Frag<'_> {
    /// How far to the right and down what is in it goes, from its corner.
    pub fn far(&self, deep: usize) -> (i32, i32) {
        let mut far = (0, 0);
        let mut add = |x: i32, y: i32| far = (far.0.max(x), far.1.max(y));
        for mark in &self.marks {
            match mark {
                Mark::Words { x, wide, .. } => add(x + wide, 0),
                Mark::Place { x, y, w, h, .. } => add(x + w, y + h),
                _ => {}
            }
        }
        for kid in &self.kids {
            let look = kid.look.as_ref();
            if look.is_some_and(|l| l.position == Position::Fixed) || deep > DEEPEST {
                continue;
            }
            let (mut w, mut h) = (kid.w, kid.h);
            if look.is_none_or(|l| !l.cut) {
                let inner = kid.far(deep + 1);
                (w, h) = (w.max(inner.0), h.max(inner.1));
            }
            let (x, y) = (kid.x + kid.moved.0, kid.y + kid.moved.1);
            let Some((m, origin)) = &kid.turn else {
                add(x + w, y + h);
                continue;
            };
            // Turned, one of its other corners may go further.
            for (cx, cy) in [(0, 0), (w, 0), (0, h), (w, h)] {
                let (cx, cy) = ((cx - origin.0) as f32, (cy - origin.1) as f32);
                add(
                    x + origin.0 + round(m[0] * cx + m[2] * cy + m[4]),
                    y + origin.1 + round(m[1] * cx + m[3] * cy + m[5]),
                );
            }
        }
        far
    }
}

#[derive(Debug)]
pub(super) struct Free<'b> {
    b: &'b Bx,
    x: i32,
    y: i32,
    /// In a row or a grid, the room it has there, and where in that it would stand.
    within: Option<((i32, i32), (Align, Align))>,
}

/// The room a box is given.
#[derive(Debug, Clone, Copy, Default)]
pub struct Room {
    /// What its shares are measured against.
    pub wide: i32,
    pub high: Option<i32>,
    /// Its size, when what is around it has decided that.
    pub w: Option<i32>,
    pub h: Option<i32>,
    /// No wider than its content wants.
    pub fits: bool,
    /// How much of the lines it shares with others is inside it, for a cell that does.
    pub lines: Option<[i32; 4]>,
}

/// What floats, by the corner of the box they all stand in: from where and to where down,
/// and its inner edge.
#[derive(Debug, Default)]
struct Floats {
    left: Vec<(i32, i32, i32)>,
    right: Vec<(i32, i32, i32)>,
}

impl Floats {
    fn is_empty(&self) -> bool {
        self.left.is_empty() && self.right.is_empty()
    }

    /// The room between them from `y` and `h` down, no wider than from `x0` to `x1`.
    fn between(&self, y: i32, h: i32, x0: i32, x1: i32) -> (i32, i32) {
        let touches = |f: &&(i32, i32, i32)| f.0 < y + h.max(1) && f.1 > y;
        let left = self.left.iter().filter(touches).map(|f| f.2).max();
        let right = self.right.iter().filter(touches).map(|f| f.2).min();
        (
            left.map_or(x0, |l| l.max(x0)),
            right.map_or(x1, |r| r.min(x1)),
        )
    }

    /// The next place below `y` where one of them ends.
    fn next(&self, y: i32) -> Option<i32> {
        let all = self.left.iter().chain(&self.right);
        all.map(|f| f.1).filter(|&end| end > y).min()
    }

    /// How far down what floats at the sides said by `clear` goes.
    fn cleared(&self, clear: [bool; 2]) -> i32 {
        let left = self.left.iter().filter(|_| clear[0]);
        let all = left.chain(self.right.iter().filter(|_| clear[1]));
        all.map(|f| f.1).max().unwrap_or(-FAR)
    }

    fn bottom(&self) -> i32 {
        let all = self.left.iter().chain(&self.right);
        all.map(|f| f.1).max().unwrap_or(-FAR)
    }
}

/// The edges of a box: its padding and lines together, and the lines alone.
#[derive(Debug, Clone, Copy)]
struct Edges {
    all: [i32; 4],
    line: [i32; 4],
}

impl Edges {
    fn of(look: &Look, wide: i32) -> Self {
        let line = look.border.map(|b| b * PARTS);
        let mut all = line;
        for (sum, pad) in all.iter_mut().zip(&look.padding) {
            *sum += pad.part(wide).clamp(0, FAR);
        }
        Edges { all, line }
    }

    /// As [`Self::of`], for one that may share its lines with others.
    fn of_shared(b: &Bx, wide: i32, lines: Option<[i32; 4]>) -> Self {
        // A table whose cells do has no room of its own inside them.
        if let Some(joined) = Joined::of(b) {
            return Edges {
                all: joined.edges,
                line: joined.edges,
            };
        }
        let mut own = Self::of(&b.look, wide);
        if let Some(lines) = lines {
            for (n, line) in lines.into_iter().enumerate() {
                own.all[n] += line - own.line[n];
            }
            own.line = lines;
        }
        own
    }

    fn across(&self) -> i32 {
        self.all[1] + self.all[3]
    }

    fn down(&self) -> i32 {
        self.all[0] + self.all[2]
    }
}

/// Whether nothing is between the inside of a box and its edge at side `n`, so that
/// margins meet through it. The least part of a pixel is enough to keep them apart.
fn opens(look: &Look, n: usize, wide: i32) -> bool {
    let some = matches!(look.padding[n], Len::Sum(px, share) if px > 0.0 || share > 0.0);
    look.border[n] == 0 && !some && look.padding[n].part(wide) <= 0
}

/// Whether a block has nothing at all in it, so that the margins over and under it meet.
fn holds_nothing(b: &Bx, wide: i32, depth: usize) -> bool {
    let look = &b.look;
    let empty = |len: &Len| len.is_auto() || *len == Len::ZERO;
    if depth > 0 && b.is_blank() && !look.spaces.kept() {
        return true;
    }
    let part = matches!(b.kind, Kind::Box) && depth < 8;
    let block =
        look.display == Display::Block && !Flow::is_closed(look) && look.clear == [false; 2];
    let shut = opens(look, 0, wide) && opens(look, 2, wide);
    let line =
        look.display == Display::Inline && edges_and_margins(look, wide) == 0 && b.at.is_some();
    part && (block && shut || line && depth > 0)
        && b.sign.is_none()
        && empty(&look.height)
        && empty(&look.least[1])
        && look.ratio.is_none()
        && b.kids.iter().all(|k| {
            k.look.is_free() || k.look.float.is_some() || holds_nothing(k, wide, depth + 1)
        })
}

/// All there is at the sides of a part of a line.
fn edges_and_margins(look: &Look, wide: i32) -> i32 {
    Edges::of(look, wide).across()
        + side(&look.margin, 1, wide).abs()
        + side(&look.margin, 3, wide).abs()
}

/// Puts boxes in a room `w` wide as far from the right as they were from the left. The
/// margin of each stays on the side it is on.
#[inline(never)]
fn mirror(kids: &mut [Frag<'_>], w: i32) {
    for kid in kids {
        let margin = |side: usize| {
            kid.look
                .as_ref()
                .and_then(|l| l.margin[side].parts(Some(w)))
        };
        let floats = kid
            .look
            .as_ref()
            .is_some_and(|l| l.float.is_some() || l.is_free());
        let (left, right) = match kid.look {
            Some(_) => (margin(3), margin(1)),
            None => (Some(0), Some(0)),
        };
        // One pushed by the room on one side of it is where that puts it.
        if floats || left.is_some() != right.is_some() {
            continue;
        }
        let (left, right) = (left.unwrap_or(0), right.unwrap_or(0));
        kid.x = w - (kid.x + kid.w + right) + left;
    }
}

/// The ring or the square of an item, as a box.
pub fn shape_of(look: &Look) -> Look {
    let mut own = look.child();
    if look.sign == super::look::Sign::Ring {
        own.border = [1; 4];
        own.border_ink = [look.ink; 4];
        own.radius = own.radius.map(|_| Len::Sum(0.0, 50.0));
    } else {
        own.paper = look.ink;
        if look.sign == super::look::Sign::Dot {
            own.radius = own.radius.map(|_| Len::Sum(0.0, 50.0));
        }
    }
    own
}

/// How large the dot, the ring or the square of an item is, how far it stands from the
/// words, and how far its top is over the line they stand on, in pixels.
pub fn shape_size(look: &Look) -> (i32, i32, i32) {
    let over = look.tall().0;
    let size = ((over * 2 / 3 + 1) / 2).max(1);
    (size, over * 2 / 3 + 8 - size, over - over / 2)
}

/// Puts the mark of an item before its first line. Out of line: a look is large, and
/// boxes are laid out inside each other.
#[inline(never)]
fn mark_item<'b>(b: &'b Bx, sign: &str, corner: (i32, i32), frag: &mut Frag<'b>) {
    let look: &Look = &b.look;
    // The page may say how they look by themselves.
    let look: &Look = b.marker.as_deref().unwrap_or(look);
    let wide = super::lines::whole(super::boxes::wide(sign, look));
    let first = look.line_parts() * 3 / 4 + corner.1;
    // What there is between the words and the right side.
    let edge = b.look.border[1] * PARTS + b.look.padding[1].part(frag.w);
    let base = frag.first_line().unwrap_or(first);
    let sign = if sign.is_empty() {
        let (size, gap, up) = shape_size(look);
        let (size, gap) = (size * PARTS, gap * PARTS);
        Mark::Back {
            x: if b.look.leftward {
                frag.w - edge + gap
            } else {
                corner.0 - size - gap
            },
            y: base - up * PARTS,
            w: size,
            h: size,
            look: Rc::new(shape_of(look)),
        }
    } else {
        Mark::Words {
            x: if b.look.leftward {
                frag.w - edge + if sign == "•" { 8 } else { 5 } * PARTS
            } else {
                corner.0 - wide - if sign == "•" { 8 } else { 5 } * PARTS
            },
            base,
            text: sign.to_string(),
            wide,
            look: b.marker.clone().unwrap_or(b.look.clone()),
            link: None,
        }
    };
    // Read before what it stands in front of.
    frag.marks.insert(0, sign);
}

/// The padding and the lines at the left and the right together.
pub fn across(look: &Look) -> i32 {
    Edges::of(look, 0).across()
}

/// Its padding and lines at each side.
pub fn around(look: &Look, wide: i32) -> [i32; 4] {
    Edges::of(look, wide).all
}

/// What the inside of a box came to.
#[derive(Debug, Default)]
pub(super) struct Inside<'b> {
    pub kids: Vec<Frag<'b>>,
    pub marks: Vec<Mark>,
    pub free: Vec<Free<'b>>,
    pub h: i32,
    base: Option<i32>,
    last: Option<i32>,
    /// Room under the last block that goes out through an open bottom.
    under: Gap,
    above: (i32, i32),
}

/// Margins that have met: the largest of them, and the one that pulls back the most. They
/// are kept apart, for others may still meet them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Gap {
    more: i32,
    less: i32,
}

impl Gap {
    fn of(margin: i32) -> Self {
        Gap {
            more: margin.max(0),
            less: margin.min(0),
        }
    }

    /// The room they come to.
    fn room(self) -> i32 {
        self.more + self.less
    }
}

fn meet(a: Gap, b: Gap) -> Gap {
    Gap {
        more: a.more.max(b.more),
        less: a.less.min(b.less),
    }
}

#[derive(Debug)]
pub struct Flow {
    /// The window, which what is fixed is placed by.
    window: (i32, i32),
    /// Layouts done a second time, when the first gave a box its size: there is an end
    /// to them, or boxes in boxes would take twice as long for each level.
    again: u32,
    depth: usize,
    /// What the grid laid out next gets of the one around it, and what it then asks of the
    /// rows there: from which, over how many, and how high.
    pub(super) given: Option<super::grid::Given>,
    /// What is settled now stands in a grid.
    pub(super) in_grid: bool,
    /// How many grids are around what is laid out now.
    pub(super) nested: u32,
    /// What is laid out now is to be cut into columns.
    pub(super) in_columns: bool,
    pub(super) told: Vec<(usize, usize, i32)>,
    /// What the tracks of each grid came to, by its element.
    pub(super) tracks: BTreeMap<usize, Rc<[Vec<i32>; 2]>>,
    /// How high the inside of the next box may be, if it is not known how high it is.
    limit: Option<i32>,
}

/// The outside of a side that was found from the other by the box's shape: it is the
/// shape of its inside, unless the page says boxes are measured by their edges.
fn shaped_by(by_edges: bool, size: i32, edges: i32) -> i32 {
    if by_edges { size } else { size + edges }
}

/// `size` for the outside of a box, when it is said for its inside.
fn outer(look: &Look, size: i32, edges: i32) -> i32 {
    if look.border_box {
        size.max(edges)
    } else {
        size.max(0) + edges
    }
}

/// A side of `sides` that is `auto` gives 0.
pub fn side(sides: &[Len; 4], at: usize, wide: i32) -> i32 {
    sides[at].part(wide).clamp(-FAR, FAR)
}

/// One line of a row: its cells and where each starts, how high it is, and the base line
/// of each.
type RowLine<'b> = (Vec<(Cell<'b>, i32)>, i32, Vec<i32>);

impl Flow {
    pub fn new(window: (i32, i32)) -> Self {
        Flow {
            window: (window.0 * PARTS, window.1 * PARTS),
            again: 3000,
            depth: 0,
            given: None,
            in_grid: false,
            nested: 0,
            in_columns: false,
            told: Vec::new(),
            tracks: BTreeMap::new(),
            limit: None,
        }
    }

    /// The whole page. `root` is its outermost box.
    pub fn page<'b>(&mut self, root: &'b Bx) -> Frag<'b> {
        let room = Room {
            wide: self.window.0,
            high: Some(self.window.1),
            ..Room::default()
        };
        let mut floats = Floats::default();
        let mut page = self.block(root, room, &mut floats, (0, 0));
        page.y = page.margin.0.room();
        let mut free = core::mem::take(&mut page.free);
        let window = self.window;
        // The window begins above the margin at the top of the page. What is fixed in
        // something that stands free is found on the way.
        while let Some(one) = (!free.is_empty()).then(|| free.remove(0)) {
            let mut placed = self.placed(&one, window, (0, -page.y));
            free.append(&mut placed.free);
            page.kids.push(placed);
        }
        page.in_pixels((0, 0), (0, 0));
        page
    }

    /// The least and the most width a box could want, without its margins.
    pub fn wants(&mut self, b: &Bx) -> (i32, i32) {
        if let Some(found) = b.wants.get() {
            return found;
        }
        if self.depth > DEEPEST {
            return (0, 0);
        }
        self.depth += 1;
        let found = self.wanted(b);
        self.depth -= 1;
        b.wants.set(Some(found));
        found
    }

    fn wanted(&mut self, b: &Bx) -> (i32, i32) {
        let look = &b.look;
        let edges = Edges::of_shared(b, 0, None).across();
        let own = |len: &Len| len.parts(None).map(|w| outer(look, w, edges));
        // What a cell says itself counts only among the others of its column.
        let said = own(&look.width).filter(|_| look.display != Display::Cell);
        let (mut least, mut most) = match said {
            None if b.natural_wide > 0 => {
                let w = b.natural_wide * PARTS + edges;
                (w, w)
            }
            // A table is never narrower than what is in it.
            Some(w) if look.display == Display::Table => {
                let w = w.max(self.wanted_inside(b).0 + edges);
                (w, w)
            }
            Some(w) => (w, w),
            None if look.sealed => (edges, edges),
            None => {
                let (least, most) = self.wanted_inside(b);
                let least = if look.width == Len::MaxContent {
                    most
                } else {
                    least
                };
                (least + edges, most + edges)
            }
        };
        // A picture or a field that is held to a share of what is around it asks for no
        // room of its own.
        if (b.replaced || b.natural_wide > 0) && (look.width.is_share() || look.most[0].is_share())
        {
            least = edges;
        }
        // Shaped by its height.
        if let (Len::Auto, Some(ratio), Some(high)) =
            (&look.width, look.ratio, look.height.parts(None))
        {
            let wide = shaped_by(
                look.border_box && !b.replaced,
                round(high as f32 * ratio),
                edges,
            );
            (least, most) = (wide, wide);
        }
        if let Some(limit) = own(&look.most[0]) {
            (least, most) = (least.min(limit), most.min(limit));
        }
        if let Some(limit) = own(&look.least[0]) {
            (least, most) = (least.max(limit), most.max(limit));
        }
        (least.clamp(0, FAR), most.clamp(0, FAR))
    }

    /// As [`Self::wants`], with its margins.
    fn wants_outside(&mut self, b: &Bx) -> (i32, i32) {
        let (least, most) = self.wants(b);
        let margins = side(&b.look.margin, 1, 0) + side(&b.look.margin, 3, 0);
        ((least + margins).max(0), (most + margins).max(0))
    }

    #[inline(never)]
    fn wanted_inside(&mut self, b: &Bx) -> (i32, i32) {
        let look = &b.look;
        let mut sum = (0, 0);
        match look.display {
            Display::Flex | Display::InlineFlex if !look.down => {
                let gap = look.gap[1].part(0).max(0);
                for (n, kid) in b.kids.iter().filter(|k| !k.look.is_free()).enumerate() {
                    let (least, most) = self.wants_outside(kid);
                    let gap = if n > 0 { gap } else { 0 };
                    sum.1 += most + gap;
                    sum.0 = if look.wraps {
                        least.max(sum.0)
                    } else {
                        sum.0 + least + gap
                    };
                }
            }
            Display::Grid | Display::InlineGrid => sum = super::grid::wants(self, b),
            Display::Table | Display::Group => {
                let rows = super::table::rows_of(b);
                let joined = Joined::of(b);
                let between = match &joined {
                    Some(_) => 0,
                    None => look.gap[1].part(0),
                };
                let columns = super::table::columns_of(self, &rows, b, between, joined.as_deref());
                sum = super::table::wants(&columns, between);
                // One whose columns do not follow what is in them takes all the room.
                if look.fixed && look.width.is_share() {
                    sum.1 = sum.1.max(FAR);
                }
                // Never narrower than the longest word over it, which stands outside its lines.
                let edges = Edges::of_shared(b, 0, None).across();
                for kid in b.kids.iter().filter(|k| k.look.display == Display::Block) {
                    let least = self.wants_outside(kid).0;
                    let least = least - if kid.look.caption { edges } else { 0 };
                    sum = (sum.0.max(least), sum.1.max(least));
                }
            }
            Display::Row => {
                for kid in &b.kids {
                    let (least, most) = self.wants_outside(kid);
                    sum = (sum.0 + least, sum.1 + most);
                }
            }
            _ if b.in_lines() => {
                let mut line = super::lines::Wants::default();
                line.take(self, &b.look, &b.kids);
                sum = line.end();
            }
            _ => {
                let mut beside = 0;
                for kid in b.kids.iter().filter(|k| !k.look.is_free()) {
                    let (least, most) = self.wants_outside(kid);
                    // What floats may stand side by side.
                    beside = if kid.look.float.is_some() {
                        beside + most
                    } else {
                        0
                    };
                    sum = (sum.0.max(least), sum.1.max(most).max(beside));
                }
            }
        }
        if look.columned.any() && look.display == Display::Block {
            sum = super::columns::wants(look, sum);
        }
        sum
    }

    /// Lays out a box by itself: nothing outside floats into it.
    pub fn alone<'b>(&mut self, b: &'b Bx, room: Room) -> Frag<'b> {
        self.block(b, room, &mut Floats::default(), (0, 0))
    }

    /// Whether what floats inside stays inside, and what floats outside stays out.
    fn is_closed(look: &Look) -> bool {
        look.cut
            || look.closed
            || look.sealed
            || look.contained
            || look.framed == Framed::Box
            || look.columned.any()
            || look.float.is_some()
            || look.is_free()
            || !matches!(look.display, Display::Block | Display::Inline)
    }

    /// The margin over a box, together with those of the first boxes inside it when
    /// nothing is between them. `beside` is at which sides something still floats there: a
    /// box that goes below that keeps its margins to itself.
    fn over(&self, b: &Bx, wide: i32, beside: [bool; 2], depth: usize) -> Gap {
        let own = Gap::of(side(&b.look.margin, 0, wide));
        if !opens(&b.look, 0, wide) || Self::is_closed(&b.look) || depth > 40 || b.in_lines() {
            return own;
        }
        // One that must go below what floats before it has its margin beside that.
        let floats = b.kids.iter().take_while(|k| k.is_aside());
        let floats = floats.into_iter().any(|k| k.look.float.is_some());
        let mut own = own;
        for (n, kid) in b.kids.iter().filter(|k| !k.is_aside()).enumerate() {
            let clear = kid.look.clear;
            let below = (clear[0] && beside[0]) || (clear[1] && beside[1]);
            if below || (n == 0 && floats && clear != [false; 2]) {
                break;
            }
            own = meet(own, self.over(kid, wide, beside, depth + 1));
            // Through one with nothing in it those of the next meet too.
            if !holds_nothing(kid, wide, 0) {
                break;
            }
            own = meet(own, Gap::of(side(&kid.look.margin, 2, wide)));
        }
        own
    }

    /// Lays out a box whose border begins at `at`, counted from the corner of the box all
    /// that floats here stands in.
    fn block<'b>(
        &mut self,
        b: &'b Bx,
        room: Room,
        floats: &mut Floats,
        at: (i32, i32),
    ) -> Frag<'b> {
        let mut frag = Frag {
            look: Some(match room.lines.is_some() || b.look.joins {
                true => super::joined::bare(&b.look),
                false => b.look.clone(),
            }),
            at: b.at,
            order: b.at.map_or(b.beside, |at| 2 * at),
            solid: b.replaced || b.natural,
            link: b
                .link
                .filter(|_| b.at.is_some() || b.look.content.is_some()),
            ..Frag::default()
        };
        if self.depth > DEEPEST {
            return frag;
        }
        self.depth += 1;
        let look: &Look = &b.look;
        let edges = Edges::of_shared(b, room.wide, room.lines);
        let margins = side(&look.margin, 1, room.wide) + side(&look.margin, 3, room.wide);
        let avail = (room.wide - margins).max(0);
        // Its width.
        let own_w = |len: &Len| {
            let size = len.parts(Some(room.wide))?;
            Some(outer(look, size, edges.across()))
        };
        let table = matches!(look.display, Display::Table | Display::Group);
        let mut w = match (room.w, own_w(&look.width)) {
            (Some(w), _) => w,
            // A table is never narrower than what is in it, whatever it says.
            (None, Some(w)) if table => w.max(self.wants(b).0),
            (None, Some(w)) => w,
            // A picture with no width of its own: by its height, or as it is.
            _ if b.replaced && look.width.is_auto() => {
                match (look.ratio, look.height.parts(room.high)) {
                    (Some(ratio), Some(h)) => shaped_by(
                        false,
                        round(
                            (h - if look.border_box { edges.down() } else { 0 }).max(0) as f32
                                * ratio,
                        ),
                        edges.across(),
                    ),
                    _ if b.natural_wide > 0 => b.natural_wide * PARTS + edges.across(),
                    _ => avail,
                }
            }
            // A button is as wide as what it says, also as a block.
            _ if room.fits
                || table
                || look.width == Len::MaxContent
                || look.control && look.width.is_auto() =>
            {
                let (least, most) = self.wants(b);
                avail.min(most).max(least)
            }
            _ if look.width == Len::MinContent => self.wants(b).0,
            _ => match (look.ratio, look.height.parts(room.high)) {
                (Some(ratio), Some(h)) => shaped_by(
                    look.border_box && !b.replaced,
                    round(h as f32 * ratio),
                    edges.across(),
                ),
                _ => avail.max(edges.across()),
            },
        };
        if room.w.is_none() {
            if let Some(most) = own_w(&look.most[0]) {
                w = w.min(most);
            }
            if let Some(least) = own_w(&look.least[0]) {
                w = w.max(least);
            }
        }
        let w = w.clamp(0, FAR);
        let inner_w = (w - edges.across()).max(0);
        // Its height, where that is said.
        let own_h = |len: &Len| {
            let size = len.parts(room.high)?;
            Some(outer(look, size, edges.down()))
        };
        let least_h = own_h(&look.least[1]);
        let most_h = own_h(&look.most[1]);
        let within = |h: i32| {
            let h = most_h.map_or(h, |most| h.min(most));
            least_h.map_or(h, |least| h.max(least))
        };
        let said_h = room.h.or_else(|| own_h(&look.height).map(within));
        // By its width, but never lower than what is in it.
        let shaped = look.ratio.filter(|_| said_h.is_none());
        let said_h = said_h.or_else(|| {
            let by_edges = look.border_box && !b.replaced;
            let inner = if by_edges {
                w
            } else {
                (w - edges.across()).max(0)
            };
            let high = round(inner as f32 / shaped?);
            Some(within(shaped_by(by_edges, high, edges.down())))
        });
        let inner_h = said_h.map(|h| (h - edges.down()).max(0));
        let least_inner = least_h.map(|h| (h - edges.down()).max(0));
        let corner = (edges.all[3], edges.all[0]);
        self.limit = most_h.map(|h| (h - edges.down()).max(0));
        let inside = self.inside(
            b,
            (inner_w, inner_h, least_inner),
            floats,
            (on(at.0, corner.0), on(at.1, corner.1)),
        );
        let mut inside = inside;
        // An item with nothing in it still has the line its mark stands on.
        if inside.h == 0 && b.sign.is_some() {
            inside.h = look.line_parts();
        }
        let mut h = said_h.unwrap_or_else(|| within(inside.h + edges.down()));
        // A cell or a table is never lower than what is in it.
        let grows = shaped.is_some() && !look.cut;
        if grows || matches!(look.display, Display::Table | Display::Cell) {
            h = h.max(inside.h + edges.down());
        }
        frag.w = w;
        frag.h = h.clamp(0, FAR);
        frag.kids = inside.kids;
        frag.marks = inside.marks;
        frag.free = inside.free;
        // A button with nothing in it stands on the foot of its inside.
        let foot = (look.control && b.kids.is_empty()).then_some(frag.h - edges.all[2] - corner.1);
        frag.base = inside.base.or(foot);
        // A row or a grid is a line for what is around it; a table is not.
        let rows = matches!(
            look.display,
            Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
        );
        frag.last = inside.last.or(inside.base.filter(|_| rows));
        frag.filled = inside.h + edges.down();
        frag.above = inside.above;
        if look.leftward && !b.in_lines() {
            mirror(&mut frag.kids, inner_w);
        }
        // What a field or a button holds stands in its middle, however high it is made.
        let outer = matches!(
            look.display,
            Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
        );
        let spare = if look.control && !outer {
            (frag.h - frag.filled).max(0) / 2
        } else {
            0
        };
        frag.inwards(corner.0, corner.1 + spare);
        // The name of a box stands in the middle of its upper line.
        if look.framed == Framed::Box
            && let Some(name) = frag.kids.iter_mut().find(|k| {
                let look = k.look.as_ref();
                look.is_some_and(|l| l.framed == Framed::Name && l.float.is_none())
            })
            && name.y == corner.1
        {
            name.y = 0;
            // It takes the room of that line, and does not come after it.
            let (high, lift) = (name.h, edges.line[0].min(name.h));
            frag.above.0 = (high - edges.line[0]).max(0) / 2;
            frag.inwards(0, -lift);
            let is_name = |k: &&mut Frag<'_>| {
                let look = k.look.as_ref();
                look.is_some_and(|l| l.framed == Framed::Name && l.float.is_none())
            };
            if let Some(name) = frag.kids.iter_mut().find(is_name) {
                name.y = 0;
            }
            if said_h.is_none() {
                frag.h = (frag.h - lift).max(least_h.unwrap_or(0));
            }
        }
        // One held higher than what is in it keeps the margins in there to itself.
        let held = least_h.unwrap_or(0) > frag.filled;
        let open_below = opens(look, 2, room.wide) && said_h.is_none() && !held;
        let under = Gap::of(side(&look.margin, 2, room.wide));
        frag.margin = (
            self.over(b, room.wide, [false; 2], 0),
            if open_below {
                meet(under, inside.under)
            } else {
                under
            },
        );
        if let Some(sign) = &b.sign {
            mark_item(b, sign, corner, &mut frag);
        }
        // What is placed by this box, inside its lines.
        if look.position != Position::Normal || look.is_shifted() {
            let free = core::mem::take(&mut frag.free);
            let line = edges.line;
            let size = (frag.w - line[1] - line[3], frag.h - line[0] - line[2]);
            for one in free {
                if one.b.look.position == Position::Fixed {
                    frag.free.push(one);
                } else {
                    let mut placed = self.placed(&one, size, (line[3], line[0]));
                    frag.free.append(&mut placed.free);
                    frag.kids.push(placed);
                }
            }
        }
        // What sticks stands where it is until the page is moved.
        if look.position == Position::Moved && !look.sticks {
            let inset = &look.inset;
            let by = |near: usize, far: usize, whole: Option<i32>| {
                let near = inset[near].parts(whole);
                near.or_else(|| inset[far].parts(whole).map(|v| -v))
                    .unwrap_or(0)
            };
            frag.moved = (by(3, 1, Some(room.wide)), by(0, 2, room.high));
        }
        if let Some(shift) = look.shift.as_ref().filter(|s| !s.is_none()) {
            let px = |v: i32| v as f32 / PARTS as f32;
            let size = (px(frag.w), px(frag.h));
            let m = shift.matrix(size);
            if m[..4] == [1.0, 0.0, 0.0, 1.0] {
                frag.moved.0 += in_parts(m[4]);
                frag.moved.1 += in_parts(m[5]);
            } else {
                frag.turn = Some((m, shift.origin(size)));
            }
        }
        self.depth -= 1;
        frag
    }

    /// What is inside a box, by the way it lays out its children.
    fn inside<'b>(
        &mut self,
        b: &'b Bx,
        (w, h, least): (i32, Option<i32>, Option<i32>),
        floats: &mut Floats,
        at: (i32, i32),
    ) -> Inside<'b> {
        let limit = self.limit.take();
        match b.look.display {
            Display::Flex | Display::InlineFlex if b.look.down => {
                self.stack(b, w, h, (least, limit))
            }
            Display::Flex | Display::InlineFlex => self.row(b, w, h, (least, limit)),
            Display::Grid | Display::InlineGrid => {
                super::grid::lay(self, b, w, h, (least, limit)).0
            }
            Display::Table | Display::Group => super::table::lay(self, b, w, h).0,
            _ if b.look.columned.any() => super::columns::lay(self, b, w, h, limit),
            _ if Self::is_closed(&b.look) => self.some_of(b, &b.kids, w, h),
            _ => self.flowing(b, &b.kids, (w, h), floats, at, false),
        }
    }

    /// Some of what is in a box, by themselves.
    pub(super) fn some_of<'b>(
        &mut self,
        b: &'b Bx,
        kids: &'b [Bx],
        w: i32,
        h: Option<i32>,
    ) -> Inside<'b> {
        let mut own = Floats::default();
        let mut inside = self.flowing(b, kids, (w, h), &mut own, (0, 0), true);
        inside.h = inside.h.max(own.bottom());
        inside
    }

    /// One that stands across all the columns of what it is in.
    pub(super) fn across_all<'b>(&mut self, b: &'b Bx, w: i32, h: Option<i32>) -> Frag<'b> {
        let room = Room {
            wide: w,
            high: h,
            ..Room::default()
        };
        self.alone(b, room)
    }

    #[inline(never)]
    fn flowing<'b>(
        &mut self,
        b: &'b Bx,
        kids: &'b [Bx],
        (w, h): (i32, Option<i32>),
        floats: &mut Floats,
        at: (i32, i32),
        closed: bool,
    ) -> Inside<'b> {
        if b.in_lines() {
            let mut lines = super::lines::Lines::new(&b.look, w);
            lines.marked = b.sign.is_some();
            lines.told = self.in_columns;
            self.run(kids, &mut lines, h, floats, at);
            return self.end_of_lines(lines, h, floats, at);
        }
        let mut out = Inside::default();
        // Down to here is taken, and the last box wants this much room under it.
        let (mut y, mut under) = (0, Gap::default());
        let mut first = !closed && opens(&b.look, 0, w);
        // Whether the room under the last one stays in here for its sake.
        let mut kept = false;
        for kid in kids {
            if kid.look.is_free() {
                out.free.push(Free {
                    b: kid,
                    x: 0,
                    y: y + under.room(),
                    within: None,
                });
                continue;
            }
            if let Some(side) = kid.look.float {
                let from = (at.0, on(at.1, y + under.room()));
                let frag = self.float(kid, side, w, h, floats, from);
                out.kids.push(frag.moved_by(-at.0, -at.1));
                continue;
            }
            let beside = [[true, false], [false, true]].map(|n| floats.cleared(n) > at.1 + y);
            let over = self.over(kid, w, beside, 0);
            let first_here = first;
            first &= holds_nothing(kid, w, 0);
            let mut top = y + if first_here {
                0
            } else {
                meet(under, over).room()
            };
            let below = floats.cleared(kid.look.clear) - at.1;
            let cleared = below > top;
            top = top.max(below);
            let (left, right) = (side(&kid.look.margin, 3, w), side(&kid.look.margin, 1, w));
            let room = Room {
                wide: w,
                high: h,
                ..Room::default()
            };
            let auto = (kid.look.margin[3].is_auto(), kid.look.margin[1].is_auto());
            let (mut from, mut frag);
            if !floats.is_empty() && Self::is_closed(&kid.look) {
                (from, top, frag) = self.beside(kid, room, floats, (at.0, at.1 + top));
                top -= at.1;
            } else {
                from = left;
                frag = self.block(kid, room, floats, (on(at.0, from), on(at.1, top)));
                // Room left over goes to the sides that ask for it.
                let left_over = room.wide - frag.w - left - right;
                if left_over > 0 {
                    from += match auto {
                        (true, true) => left_over / 2,
                        (true, false) => left_over,
                        _ => 0,
                    };
                }
            }
            frag.x = from;
            frag.y = top;
            // The margins of a box with nothing in it meet through it.
            // One that holds a box by itself, as a table, keeps them apart.
            let whole = |k: &Frag<'_>| {
                let look = k.look.as_ref();
                look.is_some_and(|l| Self::is_closed(l) && l.float.is_none() && !l.is_free())
            };
            let nothing = frag.h == 0
                && frag.base.is_none()
                && !Self::is_closed(&kid.look)
                && !frag.kids.iter().any(whole);
            if nothing && cleared {
                // It is there only to bring what follows below what floats: its margins meet
                // those of the next as if it had been drawn down there by them.
                (y, under) = (top - over.room(), meet(over, frag.margin.1));
                kept = true;
                out.take(frag);
                continue;
            }
            if nothing && kid.look.border == [0; 4] && first_here && first {
                frag.y = y;
                out.take(frag);
                continue;
            }
            if nothing && kid.look.border == [0; 4] {
                frag.y = y + if first_here {
                    0
                } else {
                    meet(under, over).room()
                };
                under = meet(under, meet(over, frag.margin.1));
                out.take(frag);
                continue;
            }
            y = on(top, frag.h);
            under = frag.margin.1;
            kept = false;
            if kid.look.framed == Framed::Name && b.look.framed == Framed::Box {
                // What comes after the name of a box is by itself.
                y = on(y, under.room());
                under = Gap::default();
            }
            if out.base.is_none() {
                out.base = frag.base.map(|b| on(b, top));
            }
            out.last = frag.last.map(|b| on(b, top)).or(out.last);
            out.take(frag);
        }
        out.h = y;
        out.under = under;
        // A closed bottom keeps the room inside.
        let open = !closed && opens(&b.look, 2, w) && h.is_none();
        if !open || kept {
            // One that pulls back makes it lower.
            out.h = (out.h + under.room()).max(0);
            out.under = Gap::default();
        }
        out
    }

    /// Lays out a closed box, which stands beside what floats and not under it: where from
    /// the left it is then, and how far down.
    #[inline(never)]
    fn beside<'b>(
        &mut self,
        kid: &'b Bx,
        room: Room,
        floats: &Floats,
        (at, mut top): (i32, i32),
    ) -> (i32, i32, Frag<'b>) {
        let look = &kid.look;
        let w = room.wide;
        let (left, right) = (side(&look.margin, 3, w), side(&look.margin, 1, w));
        let auto = (look.margin[3].is_auto(), look.margin[1].is_auto());
        // One with no width of its own takes what there is, however little that is.
        let takes = look.width.is_auto() && !kid.replaced && look.display != Display::Table;
        let mut high = 1;
        for _ in 0..64 {
            let (x0, x1) = floats.between(top, high, at, at + w);
            // Only where something floats is it held back from going out over the side.
            let (near, far) = match (x0, x1) == (at, at + w) {
                true => (left, w - right),
                false => ((x0 - at).max(left), (x1 - at).min(w - right)),
            };
            let shrinks = look.width.is_auto() && look.display == Display::Table;
            let given = Room {
                wide: if shrinks {
                    far - near + left + right
                } else {
                    w
                },
                w: takes.then_some(far - near).map(|v| {
                    let most = look.most[0].parts(Some(w));
                    let least = look.least[0].parts(Some(w));
                    let edges = Edges::of(look, w).across();
                    let v = most.map_or(v, |m| v.min(outer(look, m, edges)));
                    let v = least.map_or(v, |m| v.max(outer(look, m, edges)));
                    v.max(edges)
                }),
                ..room
            };
            let frag = self.alone(kid, given);
            let open = (x0, x1) == (at, at + w);
            let fits = open
                || if takes {
                    far >= near
                } else {
                    frag.w <= far - near
                };
            if fits {
                // It must have that room all the way down.
                let further = floats.between(top, frag.h, at, at + w);
                if further == (x0, x1) || self.again == 0 {
                    let over = (far - near - frag.w).max(0);
                    let from = near
                        + match auto {
                            (true, true) => over / 2,
                            (true, false) => over,
                            _ => 0,
                        };
                    return (from, top, frag);
                }
                self.again -= 1;
                high = frag.h;
                continue;
            }
            match floats.next(top) {
                Some(next) => (top, high) = (next, 1),
                None => return (near, top, frag),
            }
        }
        (left, top, self.alone(kid, room))
    }

    /// Places something that floats: as high as it may, at its side.
    #[inline(never)]
    fn float<'b>(
        &mut self,
        b: &'b Bx,
        which: Side,
        w: i32,
        h: Option<i32>,
        floats: &mut Floats,
        at: (i32, i32),
    ) -> Frag<'b> {
        let room = Room {
            wide: w,
            high: h,
            fits: true,
            ..Room::default()
        };
        let mut frag = self.alone(b, room);
        let margin = [0, 1, 2, 3].map(|n| side(&b.look.margin, n, w));
        let (whole_w, whole_h) = (
            (frag.w + margin[1] + margin[3]).max(0),
            (frag.h + margin[0] + margin[2]).max(0),
        );
        let mut y = at.1;
        y = y.max(floats.cleared(b.look.clear));
        // Not over one that came before it.
        let before = floats.left.iter().chain(&floats.right).map(|f| f.0);
        y = y.max(before.max().unwrap_or(y).min(y.max(floats.bottom())));
        loop {
            let (x0, x1) = floats.between(y, whole_h, at.0, at.0 + w);
            if x1 - x0 >= whole_w || (x0, x1) == (at.0, at.0 + w) {
                let x = match which {
                    Side::Left => x0,
                    Side::Right => x1 - whole_w,
                };
                (frag.x, frag.y) = (x + margin[3], y + margin[0]);
                match which {
                    Side::Left => floats.left.push((y, y + whole_h, x + whole_w)),
                    Side::Right => floats.right.push((y, y + whole_h, x)),
                }
                return frag;
            }
            match floats.next(y) {
                Some(next) => y = next,
                None => return frag,
            }
        }
    }

    /// Puts what stands in lines on them, one after the other.
    fn run<'b>(
        &mut self,
        kids: &'b [Bx],
        lines: &mut super::lines::Lines<'b>,
        h: Option<i32>,
        floats: &mut Floats,
        at: (i32, i32),
    ) {
        for kid in kids {
            self.depth += 1;
            if self.depth > DEEPEST {
                self.depth -= 1;
                return;
            }
            self.on_lines(kid, lines, h, floats, at);
            self.depth -= 1;
        }
    }

    #[inline(never)]
    fn on_lines<'b>(
        &mut self,
        kid: &'b Bx,
        lines: &mut super::lines::Lines<'b>,
        h: Option<i32>,
        floats: &mut Floats,
        at: (i32, i32),
    ) {
        if !kid.is_blank() || lines.keeps(kid) {
            self.end_line(lines, h, floats, at);
        }
        let w = lines.wide;
        let edge = |floats: &Floats, y: i32, high: i32| {
            let (x0, x1) = floats.between(at.1 + y, high, at.0, at.0 + w);
            (x0 - at.0, x1 - at.0)
        };
        if kid.look.is_free() {
            if kid.look.was_inline {
                lines.leave(kid);
                return;
            }
            // A block would have begun a line of its own under this one.
            let down = if lines.is_begun() { lines.high() } else { 0 };
            lines.free.push((kid, lines.start(), lines.y + down));
            return;
        }
        if let Some(side) = kid.look.float {
            // Beside the line it stands in, where there is room, or else under it.
            let waits = !lines.waits.is_empty() || !self.room_beside(kid, lines, floats, at);
            if lines.is_begun() && waits {
                lines.waits.push(kid);
                return;
            }
            let frag = self.float(kid, side, w, h, floats, (at.0, at.1 + lines.y));
            lines.frags.push(frag.moved_by(-at.0, -at.1));
            lines.set_edges(edge(floats, lines.y, 1));
            return;
        }
        match &kid.kind {
            Kind::Words(words, after) => {
                if !lines.is_begun() {
                    lines.set_edges(edge(floats, lines.y, kid.look.line_parts()));
                }
                for word in words {
                    if lines.waits.is_empty() {
                        lines.word(kid, word, &mut |y, high| next_edges(floats, y, high, at, w));
                    } else {
                        self.with_waiting(lines, h, floats, at, |lines, next| {
                            lines.word(kid, word, next);
                        });
                    }
                }
                lines.space(*after, &kid.look);
            }
            Kind::Break => lines.end_at(kid),
            Kind::Box if kid.look.display == Display::Inline => {
                if !lines.is_begun() {
                    lines.set_edges(edge(floats, lines.y, 1));
                }
                lines.open(kid, w);
                self.run(&kid.kids, lines, h, floats, at);
                lines.close(kid, w);
            }
            Kind::Box => {
                let room = Room {
                    wide: w,
                    high: h,
                    fits: true,
                    ..Room::default()
                };
                let frag = self.alone(kid, room);
                let margin = [0, 1, 2, 3].map(|n| side(&kid.look.margin, n, w));
                if !lines.is_begun() {
                    let high = frag.h.max(kid.look.line_parts());
                    lines.set_edges(edge(floats, lines.y, high));
                }
                self.with_waiting(lines, h, floats, at, |lines, next| {
                    lines.whole(frag, margin, next);
                });
            }
        }
    }

    /// Puts something on a line, and what waits to float under it as soon as that is over.
    fn with_waiting<'b>(
        &mut self,
        lines: &mut super::lines::Lines<'b>,
        h: Option<i32>,
        floats: &mut Floats,
        at: (i32, i32),
        put: impl FnOnce(&mut super::lines::Lines<'b>, super::lines::Next<'_>),
    ) {
        let w = lines.wide;
        let mut waits = core::mem::take(&mut lines.waits);
        let mut placed = Vec::new();
        put(lines, &mut |y, high| {
            for kid in waits.drain(..) {
                let side = kid.look.float.unwrap_or(Side::Left);
                placed.push(self.float(kid, side, w, h, floats, (at.0, at.1 + y)));
            }
            next_edges(floats, y, high, at, w)
        });
        lines.waits = waits;
        let placed = placed.into_iter().map(|f| f.moved_by(-at.0, -at.1));
        lines.frags.extend(placed);
    }

    /// Places what waited for a line that is now over.
    fn place_waiting<'b>(
        &mut self,
        lines: &mut super::lines::Lines<'b>,
        h: Option<i32>,
        floats: &mut Floats,
        at: (i32, i32),
    ) {
        for kid in core::mem::take(&mut lines.waits) {
            let side = kid.look.float.unwrap_or(Side::Left);
            let frag = self.float(kid, side, lines.wide, h, floats, (at.0, at.1 + lines.y));
            lines.frags.push(frag.moved_by(-at.0, -at.1));
        }
    }

    /// Ends the line at a break that was put off.
    fn end_line<'b>(
        &mut self,
        lines: &mut super::lines::Lines<'b>,
        h: Option<i32>,
        floats: &mut Floats,
        at: (i32, i32),
    ) {
        let Some(kid) = lines.ended() else { return };
        if let Some(at) = kid.at {
            lines.stand(at, &kid.look);
        }
        lines.end(Some(&kid.look));
        self.place_waiting(lines, h, floats, at);
        lines.y = lines.y.max(floats.cleared(kid.look.clear) - at.1);
        lines.set_edges(next_edges(floats, lines.y, 1, at, lines.wide).0);
    }

    /// Whether what floats next still has room beside the words of this line.
    fn room_beside(
        &mut self,
        kid: &Bx,
        lines: &super::lines::Lines<'_>,
        floats: &Floats,
        at: (i32, i32),
    ) -> bool {
        let wide = self.wants_outside(kid).1;
        let (x0, x1) = floats.between(at.1 + lines.y, 1, at.0, at.0 + lines.wide);
        x1 - x0 - lines.used() >= wide
    }

    #[inline(never)]
    fn end_of_lines<'b>(
        &mut self,
        mut lines: super::lines::Lines<'b>,
        h: Option<i32>,
        floats: &mut Floats,
        at: (i32, i32),
    ) -> Inside<'b> {
        self.end_line(&mut lines, h, floats, at);
        lines.end(None);
        self.place_waiting(&mut lines, h, floats, at);
        let mut out = Inside {
            h: lines.y,
            base: lines.base,
            last: lines.last,
            marks: core::mem::take(&mut lines.marks),
            ..Inside::default()
        };
        for (b, x, y) in core::mem::take(&mut lines.free) {
            out.free.push(Free {
                b,
                x,
                y,
                within: None,
            });
        }
        for frag in core::mem::take(&mut lines.frags) {
            out.take(frag);
        }
        out
    }

    /// Places a box by the numbers it has, inside one of `size` whose corner is at `from`.
    #[inline(never)]
    fn placed<'b>(&mut self, one: &Free<'b>, size: (i32, i32), from: (i32, i32)) -> Frag<'b> {
        let b = one.b;
        let look = &b.look;
        let margin = [0, 1, 2, 3].map(|n| side(&look.margin, n, size.0));
        let inset =
            |n: usize| look.inset[n].parts(Some(if n.is_multiple_of(2) { size.1 } else { size.0 }));
        let (top, right, bottom, left) = (inset(0), inset(1), inset(2), inset(3));
        let mut room = Room {
            wide: size.0,
            high: Some(size.1),
            fits: true,
            ..Room::default()
        };
        if let (Some(l), Some(r)) = (left, right)
            && look.width.is_auto()
        {
            room.w = Some((size.0 - l - r - margin[1] - margin[3]).max(0));
        }
        if let (Some(t), Some(u)) = (top, bottom)
            && look.height.is_auto()
        {
            room.h = Some((size.1 - t - u - margin[0] - margin[2]).max(0));
        }
        let mut frag = self.alone(b, room);
        // Along the sides `n`: those at the left and right, or at the top and foot.
        let place = |near: Option<i32>, far: Option<i32>, own: i32, whole: i32, n: [usize; 2]| {
            let both = n.iter().all(|&n| look.margin[n].is_auto());
            let m = n.map(|n| margin[n]);
            match (near, far) {
                (Some(n), Some(f)) if both => n + (whole - n - f - own) / 2,
                (Some(n), _) => n + m[0],
                (None, Some(f)) => whole - f - own - m[1],
                (None, None) => FAR,
            }
        };
        let x = place(left, right, frag.w, size.0, [3, 1]);
        let y = place(top, bottom, frag.h, size.1, [0, 2]);
        // With no numbers it stands where it would have stood.
        let (mut still, mut down) = (one.x, one.y);
        if let Some((room, how)) = one.within {
            let place = |how: Align, room: i32, own: i32| match how {
                Align::Middle | Align::Around | Align::Evenly => (room - own) / 2,
                Align::End => room - own,
                _ => 0,
            };
            still += place(how.0, room.0, frag.w + margin[1] + margin[3]);
            down += place(how.1, room.1, frag.h + margin[0] + margin[2]);
        }
        frag.x = if x == FAR {
            still + margin[3]
        } else {
            from.0 + x
        };
        frag.y = if y == FAR {
            down + margin[0]
        } else {
            from.1 + y
        };
        for inner in &mut frag.free {
            inner.x += frag.x;
            inner.y += frag.y;
        }
        frag
    }

    /// Lays out a box once more, now that it is known how high it is to be.
    #[inline(never)]
    fn once_more<'b>(&mut self, b: &'b Bx, room: Room, frag: Frag<'b>, h: i32) -> Frag<'b> {
        // Shares of its height are known only now.
        let shares = |b: &Bx| b.kids.iter().any(|k| k.look.height.is_share());
        if frag.h == h && (!b.look.height.is_auto() || !shares(b)) {
            return frag;
        }
        let cares = !matches!(b.look.display, Display::Block | Display::Inline)
            || b.look.control
            || b.kids
                .iter()
                .any(|k| k.look.height.is_share() || k.look.is_free())
            || !frag.free.is_empty()
            || b.look.position != Position::Normal;
        if !cares || self.again == 0 {
            let mut frag = frag;
            frag.h = h;
            return frag;
        }
        self.again -= 1;
        self.alone(b, Room { h: Some(h), ..room })
    }

    /// Puts a box in a cell of a row or a grid. The cell is `w` wide, and `h` high when
    /// that is known.
    #[inline(never)]
    pub fn in_cell<'b>(
        &mut self,
        b: &'b Bx,
        across: Align,
        w: i32,
        h: Option<i32>,
        column: bool,
    ) -> Cell<'b> {
        let look = &b.look;
        let margin = [0, 1, 2, 3].map(|n| side(&look.margin, n, w));
        let auto = [0, 1, 2, 3].map(|n| look.margin[n].is_auto());
        // One that is shaped by its height is as wide as that makes it.
        let shaped = look.ratio.is_some() && !look.height.is_auto();
        // In a column a picture of no size is stretched across it, as it is not in a grid,
        // where a field of no size is.
        // Only pictures are `replaced`; what else has no size of its own is a field.
        let own = (!look.width.is_auto() || shaped) && !((column || !b.replaced) && b.natural);
        let fills = matches!(across, Align::Stretch | Align::Auto) && !own && !auto[1] && !auto[3];
        let mut inner = (w - margin[1] - margin[3]).max(0);
        for (limit, most) in [(&look.most[0], true), (&look.least[0], false)] {
            if let Some(limit) = limit.parts(Some(w)) {
                let limit = outer(look, limit, Edges::of(look, w).across());
                inner = if most {
                    inner.min(limit)
                } else {
                    inner.max(limit)
                };
            }
        }
        let room = Room {
            wide: w,
            high: h,
            w: fills.then_some(inner),
            fits: true,
            h: None,
            lines: None,
        };
        let frag = self.alone(b, room);
        Cell {
            b,
            room,
            margin,
            auto,
            row: false,
            frag: Box::new(frag),
        }
    }

    /// Gives the things of a cell their height and place in it: `x` and `y` is its corner.
    #[inline(never)]
    pub fn settle<'b>(
        &mut self,
        cell: Cell<'b>,
        (across, down): (Align, Align),
        (x, y, w, h): (i32, i32, i32, i32),
        out: &mut Vec<Frag<'b>>,
    ) {
        let Cell {
            b,
            room,
            margin,
            auto,
            row,
            frag,
        } = cell;
        let mut frag = *frag;
        let high = h - margin[0] - margin[2];
        let fills = matches!(down, Align::Stretch | Align::Auto)
            && b.look.height.is_auto()
            && (row || b.look.ratio.is_none())
            && !auto[0]
            && !auto[2];
        let edges = Edges::of(&b.look, room.wide).down();
        let high = high.max(edges);
        // In a grid a share of the height is one of its rows, as they are now known.
        let share = |len: &Len| len.parts(Some(h)).map(|v| outer(&b.look, v, edges));
        let shared = !row
            && self.in_grid
            && self.again > 0
            && [&b.look.height, &b.look.least[1], &b.look.most[1]]
                .iter()
                .any(|len| len.is_share());
        if shared {
            let own = share(&b.look.height).unwrap_or(match fills {
                true => high,
                false => frag.h,
            });
            let own = own.min(share(&b.look.most[1]).unwrap_or(FAR));
            let own = own.max(share(&b.look.least[1]).unwrap_or(0)).max(edges);
            self.again -= 1;
            frag = self.alone(
                b,
                Room {
                    h: Some(own),
                    high: Some(h),
                    ..room
                },
            );
        } else if fills {
            let most = b.look.most[1].parts(room.high);
            let high = most.map_or(high, |most| high.min(most));
            frag = match self.given {
                Some(_) => {
                    let h = Some(high);
                    self.alone(b, Room { h, ..room })
                }
                None => self.once_more(b, room, frag, high),
            };
        }
        let place = |own: i32, whole: i32, near: bool, far: bool, how: Align| {
            let left = whole - own;
            match (near, far) {
                (true, true) => (left / 2).max(0),
                (true, false) => left.max(0),
                (false, true) => 0,
                _ => match how {
                    Align::Middle => left / 2,
                    Align::End => left,
                    _ => 0,
                },
            }
        };
        let own_w = frag.w + margin[1] + margin[3];
        let own_h = frag.h + margin[0] + margin[2];
        frag.x = x + margin[3] + place(own_w, w, auto[3], auto[1], across);
        frag.y = y + margin[0] + place(own_h, h, auto[0], auto[2], down);
        out.push(frag);
    }

    /// The children of a flexible box, in their order, and those that stand free of it.
    fn members<'b>(b: &'b Bx, out: &mut Inside<'b>) -> Vec<&'b Bx> {
        let mut members = Vec::new();
        for kid in &b.kids {
            match kid.look.is_free() {
                true => out.leave_free(kid),
                false => members.push(kid),
            }
        }
        members.sort_by_key(|k| k.look.order);
        members
    }

    #[inline(never)]
    fn row<'b>(
        &mut self,
        b: &'b Bx,
        w: i32,
        h: Option<i32>,
        (least, limit): (Option<i32>, Option<i32>),
    ) -> Inside<'b> {
        let look = &b.look;
        let mut out = Inside::default();
        let members = Self::members(b, &mut out);
        let gap = look.gap[1].part(w).max(0);
        let row_gap = look.gap[0].part(h.unwrap_or(0)).max(0);
        // What each would like, and between what it must stay.
        struct Member<'b> {
            b: &'b Bx,
            base: i32,
            low: i32,
            high: i32,
            margin: i32,
            size: i32,
        }
        let mut all: Vec<Member<'b>> = Vec::with_capacity(members.len());
        for kid in members {
            let k = &kid.look;
            let edges = Edges::of(k, w).across();
            let said = |len: &Len| len.parts(Some(w)).map(|v| outer(k, v, edges));
            let mut basis = said(&k.basis).or_else(|| said(&k.width));
            // A picture stretched to the height of the row is as wide as its shape says.
            let stretched = matches!(own_align(kid, look.align), Align::Stretch | Align::Auto);
            if let (true, true, Some(h), Some(shape)) = (kid.natural, stretched, h, k.ratio) {
                let down = Edges::of(k, w).down() + side(&k.margin, 0, w) + side(&k.margin, 2, w);
                basis = Some(round((h - down).max(0) as f32 * shape) + edges);
            }
            // One with a height and no width is as wide as that makes it.
            if kid.replaced
                && k.width.is_auto()
                && let (Some(shape), Some(high)) = (k.ratio, k.height.parts(h))
            {
                basis = Some(round(high as f32 * shape) + edges);
            }
            let wants = self.wants(kid);
            // One that would be as wide as it could is as wide as there is room for.
            let endless = wants.1 >= super::table::MOST_WIDE;
            let base = basis.unwrap_or(if endless { w } else { wants.1 });
            let high = said(&k.most[0]).unwrap_or(FAR);
            let low = said(&k.least[0]).unwrap_or_else(|| {
                // A picture keeps its width, as far as it may be that wide.
                if kid.replaced && !kid.sizeless {
                    let own = said(&k.width).unwrap_or(wants.0).min(base);
                    return own.min(high);
                }
                // Never narrower than its longest word, unless it cuts what is inside.
                match said(&k.width) {
                    // A field the page gave no size keeps its own, unless it can be rolled.
                    Some(own) if kid.natural && k.scrolls == [false; 2] => own.min(high),
                    _ if k.cut => 0,
                    // With a width of its own it may still give way to that.
                    Some(own) => (self.wanted_inside(kid).0 + edges).min(own).min(high),
                    None => wants.0.min(high),
                }
            });
            all.push(Member {
                b: kid,
                base,
                low: low.max(edges),
                high: high.max(low).max(edges),
                margin: side(&k.margin, 1, w) + side(&k.margin, 3, w),
                size: base.clamp(low.max(edges), high.max(low).max(edges)),
            });
        }
        // Into lines, where they may be several.
        let mut lines: Vec<Vec<Member<'b>>> = Vec::new();
        let mut used = 0;
        for one in all {
            let wide = one.size + one.margin;
            match lines.last_mut() {
                Some(line) if !look.wraps || on(used, gap + wide) <= w => {
                    used = on(used, gap + wide);
                    line.push(one);
                }
                _ => {
                    used = wide;
                    lines.push(Vec::from([one]));
                }
            }
        }
        let single = !look.wraps || lines.len() == 1;
        let count = lines.len();
        let mut rows: Vec<RowLine<'b>> = Vec::new();
        for mut line in lines {
            let gaps = times(gap, line.len() as i32 - 1);
            let fixed: i32 = line.iter().map(|m| m.margin).total() + gaps;
            let mut parts: Vec<Flexed> = line
                .iter()
                .map(|m| Flexed {
                    base: m.base,
                    edges: Edges::of(&m.b.look, w).across(),
                    low: m.low,
                    high: m.high,
                    grow: m.b.look.grow,
                    shrink: m.b.look.shrink,
                    size: m.base,
                })
                .collect();
            share_out(&mut parts, w - fixed);
            for (m, part) in line.iter_mut().zip(parts) {
                m.size = part.size;
            }
            // Laid out as wide as each became.
            let mut cells = Vec::with_capacity(line.len());
            let (mut high, mut line_at, mut below) = (0, 0, 0);
            for m in &line {
                let margin = [0, 1, 2, 3].map(|n| side(&m.b.look.margin, n, w));
                let auto = [0, 1, 2, 3].map(|n| m.b.look.margin[n].is_auto());
                let room = Room {
                    wide: w,
                    high: h,
                    w: Some(m.size),
                    ..Room::default()
                };
                let frag = self.alone(m.b, room);
                let whole = frag.h + margin[0] + margin[2];
                let base = frag.base.unwrap_or(frag.h) + margin[0];
                if own_align(m.b, look.align) == Align::Baseline {
                    line_at = line_at.max(base);
                    below = below.max(whole - base);
                }
                high = high.max(whole);
                let cell = Cell {
                    row: true,
                    b: m.b,
                    room,
                    margin,
                    auto,
                    frag: Box::new(frag),
                };
                cells.push((cell, base));
            }
            high = high.max(line_at + below);
            if single {
                let own = limit.map_or(high, |most| high.min(most));
                high = h.unwrap_or(own.max(least.unwrap_or(0)));
            }
            let bases = alloc::vec![line_at];
            rows.push((cells, high, bases));
        }
        // Room left over under several lines.
        let sum: i32 = rows.iter().map(|r| r.1).total() + times(row_gap, (count as i32 - 1).max(0));
        let whole = h.unwrap_or(sum.max(least.unwrap_or(0)));
        let spare = (whole - sum).max(0);
        let (mut y, between, more) = match look.align_all {
            _ if single || count == 0 => (0, 0, 0),
            Align::Stretch | Align::Auto => (0, 0, spare / count as i32),
            how => {
                let (from, between) = spread(how, spare, count);
                (from, between, 0)
            }
        };
        for (cells, high, bases) in rows {
            let high = high + more;
            let used: i32 = cells
                .iter()
                .map(|(c, _)| c.frag.w + c.margin[1] + c.margin[3])
                .total()
                + times(gap, (cells.len() as i32 - 1).max(0));
            let spare = w - used;
            let autos = cells
                .iter()
                .map(|(c, _)| i32::from(c.auto[1]) + i32::from(c.auto[3]))
                .total();
            let each = if autos > 0 { spare.max(0) / autos } else { 0 };
            let (mut x, between_them) = match autos {
                0 => spread(turned(look.justify, look.backwards), spare, cells.len()),
                _ => (0, 0),
            };
            let order: Vec<(Cell<'b>, i32)> = match look.backwards {
                true => cells.into_iter().rev().collect(),
                false => cells,
            };
            for (cell, base) in order {
                let (left, right) = (cell.auto[3], cell.auto[1]);
                let wide = cell.frag.w + cell.margin[1] + cell.margin[3];
                x = on(x, if left { each } else { 0 });
                let down = own_align(cell.b, look.align);
                let drop = if down == Align::Baseline {
                    bases[0] - base
                } else {
                    0
                };
                let mut cell = cell;
                // The sides have had their share.
                (cell.auto[1], cell.auto[3]) = (false, false);
                let at = (x, y + drop, wide, high);
                self.settle(cell, (Align::Start, down), at, &mut out.kids);
                x = on(x, wide + gap + between_them + if right { each } else { 0 });
            }
            y = on(y, high + row_gap + between);
        }
        let along = turned(look.justify, look.backwards);
        out.stand_free((w, whole), |k| (along, own_align(k, look.align)));
        out.h = whole;
        out.finish();
        out.stand_by_first(look.align);
        out
    }

    /// A flexible box whose children stand under each other.
    #[inline(never)]
    fn stack<'b>(
        &mut self,
        b: &'b Bx,
        w: i32,
        h: Option<i32>,
        (least, limit): (Option<i32>, Option<i32>),
    ) -> Inside<'b> {
        let look = &b.look;
        let mut out = Inside::default();
        let members = Self::members(b, &mut out);
        let gap = look.gap[0].part(h.unwrap_or(0)).max(0);
        let mut cells: Vec<(Cell<'b>, i32)> = Vec::with_capacity(members.len());
        let mut flexed = Vec::with_capacity(members.len());
        for kid in members {
            let cell = self.in_cell(kid, own_align(kid, look.align), w, h, true);
            let edges = Edges::of(&kid.look, w).down();
            let k = &kid.look;
            let said = |len: &Len| len.parts(h).map(|v| outer(k, v, edges));
            let high = said(&k.most[1]).unwrap_or(FAR);
            // As high as what is in it, when that is all it says.
            let base = match said(&k.basis) {
                Some(basis) if h.is_some() || limit.is_some() => basis,
                Some(basis) => basis.max(cell.frag.h),
                None => cell.frag.h,
            };
            // Never lower than what is in it, unless it cuts that.
            let low = said(&k.least[1]).unwrap_or_else(|| {
                if k.cut {
                    0
                } else if kid.replaced || k.ratio.is_some() {
                    cell.frag.h.min(high)
                } else {
                    let own = if k.basis.is_auto() || !k.height.is_auto() {
                        cell.frag.filled.min(cell.frag.h)
                    } else {
                        cell.frag.filled
                    };
                    own.min(high)
                }
            });
            let low = low.max(edges);
            flexed.push(Flexed {
                base: base.max(edges),
                edges,
                low,
                high: high.max(low),
                grow: k.grow,
                shrink: k.shrink,
                size: base,
            });
            cells.push((cell, base.max(edges).clamp(low, high.max(low))));
        }
        let count = cells.len() as i32;
        let taken = |cells: &[(Cell<'b>, i32)]| {
            let each = cells.iter().map(|(c, h)| h + c.margin[0] + c.margin[2]);
            each.total() + times(gap, (count - 1).max(0))
        };
        let used = taken(&cells);
        let own = limit.map_or(used, |most| used.min(most));
        let whole = h.unwrap_or(own.max(least.unwrap_or(0)));
        if whole != used {
            let fixed = used - cells.iter().map(|c| c.1).total();
            share_out(&mut flexed, whole - fixed);
            for ((_, size), part) in cells.iter_mut().zip(&flexed) {
                *size = part.size;
            }
        }
        let spare = whole - taken(&cells);
        let autos = cells
            .iter()
            .map(|(c, _)| i32::from(c.auto[0]) + i32::from(c.auto[2]))
            .total();
        let each = if autos > 0 { spare.max(0) / autos } else { 0 };
        let (mut y, between) = match autos {
            0 => spread(turned(look.justify, look.backwards), spare, cells.len()),
            _ => (0, 0),
        };
        if look.backwards {
            cells.reverse();
        }
        for (cell, size) in cells {
            let Cell {
                b: kid,
                room,
                margin,
                auto,
                frag,
                ..
            } = cell;
            y += if auto[0] { each } else { 0 };
            let frag = self.once_more(kid, room, *frag, size);
            let high = frag.h + margin[0] + margin[2];
            let across = own_align(kid, look.align);
            let cell = Cell {
                row: false,
                b: kid,
                room,
                margin,
                auto: [false, auto[1], false, auto[3]],
                frag: Box::new(frag),
            };
            self.settle(cell, (across, Align::Start), (0, y, w, high), &mut out.kids);
            y = on(y, high + gap + between + if auto[2] { each } else { 0 });
        }
        let along = turned(look.justify, look.backwards);
        out.stand_free((w, whole), |k| (own_align(k, look.align), along));
        out.h = whole;
        out.finish();
        out.stand_by_first(look.align);
        out
    }
}

/// One of those a flexible box shares its room between.
#[derive(Debug, Clone, Copy)]
struct Flexed {
    /// What it would like to be, and between what it must stay.
    base: i32,
    /// How much of that is its edges, which do not give way.
    edges: i32,
    low: i32,
    high: i32,
    grow: f32,
    shrink: f32,
    size: i32,
}

/// Gives each its part of `room`, again while some reach their end.
fn share_out(all: &mut [Flexed], room: i32) {
    let hoped = all.iter().map(|m| m.base.clamp(m.low, m.high)).total();
    let grows = hoped < room;
    let mut held = alloc::vec![false; all.len()];
    for m in &mut *all {
        m.size = m.base;
    }
    for _ in 0..=all.len().min(64) {
        let taken: i32 = all
            .iter()
            .zip(&held)
            .map(|(m, held)| if *held { m.size } else { m.base })
            .total();
        let left = (room - taken) as f32;
        let part = |m: &Flexed| match grows {
            true => m.grow,
            false => m.shrink * (m.base - m.edges).max(0) as f32,
        };
        let parts: f32 = all
            .iter()
            .zip(&held)
            .filter(|(_, held)| !**held)
            .map(|(m, _)| part(m))
            .sum();
        // Fewer shares than one whole take only that much of the room.
        let shares = match grows {
            true => parts,
            false => all
                .iter()
                .zip(&held)
                .filter(|(_, held)| !**held)
                .map(|(m, _)| m.shrink)
                .sum(),
        };
        let left = if shares < 1.0 {
            // Of what there was at first, when that is less.
            let part = (room - all.iter().map(|m| m.base).total()) as f32 * shares;
            if part.abs() < left.abs() { part } else { left }
        } else {
            left
        };
        let mut over = 0;
        // Rounded where each ends, so that together they are the whole.
        let mut end = 0.0f32;
        let mut hoped = Vec::with_capacity(all.len());
        for (m, held) in all.iter_mut().zip(&held) {
            let before = round(end);
            if !*held && parts > 0.0 && (left > 0.0) == grows {
                end += left * part(m) / parts;
            }
            let size = m.base + round(end) - before;
            hoped.push(size);
            if !*held {
                m.size = size.clamp(m.low, m.high);
                over += m.size - size;
            }
        }
        let mut changed = false;
        for ((m, held), size) in all.iter().zip(&mut held).zip(hoped) {
            let hit = (over >= 0 && m.size > size) || (over <= 0 && m.size < size);
            if !*held && hit {
                *held = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/// The room left on a line that begins at `y`, and where further down there may be more.
fn next_edges(floats: &Floats, y: i32, high: i32, at: (i32, i32), w: i32) -> ((i32, i32), i32) {
    let (x0, x1) = floats.between(at.1 + y, high, at.0, at.0 + w);
    let further = floats.next(at.1 + y).map_or(i32::MAX, |n| n - at.1);
    ((x0 - at.0, x1 - at.0), further)
}

/// How a child wants to stand, or else how all of them do.
pub fn own_align(b: &Bx, all: Align) -> Align {
    match b.look.align_self {
        Align::Auto => all,
        own => own,
    }
}

/// The start is at the other end when all stands the other way round.
fn turned(how: Align, backwards: bool) -> Align {
    match (how, backwards) {
        (Align::Start | Align::Stretch | Align::Auto, true) => Align::End,
        (Align::End, true) => Align::Start,
        (how, _) => how,
    }
}

/// Where the first of `count` things begins, and the room between them, with `spare` left.
pub fn spread(how: Align, spare: i32, count: usize) -> (i32, i32) {
    let count = count as i32;
    match how {
        Align::Middle => (spare / 2, 0),
        Align::End => (spare, 0),
        Align::Between if count > 1 && spare > 0 => (0, spare / (count - 1)),
        Align::Around if count > 0 && spare > 0 => (spare / count / 2, spare / count),
        Align::Evenly if spare > 0 => (spare / (count + 1), spare / (count + 1)),
        _ => (0, 0),
    }
}

/// A box on its way into a cell.
#[derive(Debug)]
pub struct Cell<'b> {
    pub b: &'b Bx,
    room: Room,
    pub margin: [i32; 4],
    auto: [bool; 4],
    /// In a row even one with a shape of its own is stretched.
    row: bool,
    pub frag: Box<Frag<'b>>,
}

impl Cell<'_> {
    /// How high it is with its margins.
    pub fn high(&self) -> i32 {
        self.frag.h + self.margin[0] + self.margin[2]
    }
}

impl<'b> Frag<'b> {
    /// From the parts of a pixel it was laid out in to whole pixels, each edge to the
    /// nearest. `exact` is where the corner of the box around it is on the page, and `at`
    /// the pixel that became.
    fn in_pixels(&mut self, exact: (i32, i32), at: (i32, i32)) {
        let place = |v: i32, exact: i32, at: i32| nearest(on(exact, v)) - at;
        let (x, y) = (on(exact.0, self.x), on(exact.1, self.y));
        let still = (nearest(x), nearest(y));
        let exact = (on(x, self.moved.0), on(y, self.moved.1));
        let corner = (nearest(exact.0), nearest(exact.1));
        (self.x, self.y) = (still.0 - at.0, still.1 - at.1);
        self.moved = (corner.0 - still.0, corner.1 - still.1);
        self.w = place(self.w, exact.0, corner.0);
        self.h = place(self.h, exact.1, corner.1);
        let down = |v: i32| place(v, exact.1, corner.1);
        self.filled = down(self.filled);
        self.above = (nearest(self.above.0), nearest(self.above.1));
        self.base = self.base.map(down);
        self.last = self.last.map(down);
        for mark in &mut self.marks {
            match mark {
                Mark::Words { x, base, wide, .. } => {
                    let end = place(*x + *wide, exact.0, corner.0);
                    *x = place(*x, exact.0, corner.0);
                    *wide = end - *x;
                    *base = down(*base);
                }
                Mark::Back { x, y, w, h, .. } | Mark::Place { x, y, w, h, .. } => {
                    let end = (place(*x + *w, exact.0, corner.0), down(*y + *h));
                    (*x, *y) = (place(*x, exact.0, corner.0), down(*y));
                    (*w, *h) = (end.0 - *x, end.1 - *y);
                }
                Mark::Name(_, y) => *y = down(*y),
                Mark::Line(..) => {}
            }
        }
        for kid in &mut self.kids {
            kid.in_pixels(exact, corner);
        }
    }

    fn moved_by(mut self, x: i32, y: i32) -> Self {
        self.x += x;
        self.y += y;
        self
    }

    /// Moves all that is inside.
    pub fn inwards(&mut self, x: i32, y: i32) {
        for kid in &mut self.kids {
            kid.x += x;
            kid.y += y;
        }
        for free in &mut self.free {
            free.x += x;
            free.y += y;
        }
        for mark in &mut self.marks {
            match mark {
                Mark::Words { x: at, base, .. } => {
                    *at += x;
                    *base += y;
                }
                Mark::Back { x: at, y: down, .. } | Mark::Place { x: at, y: down, .. } => {
                    *at += x;
                    *down += y;
                }
                Mark::Name(_, down) => *down += y,
                Mark::Line(top, foot) => {
                    *top += y;
                    *foot += y;
                }
            }
        }
        self.base = self.base.map(|b| b + y);
        self.last = self.last.map(|b| b + y);
    }

    /// The first line there are words on, here or further in.
    fn first_line(&self) -> Option<i32> {
        let own = self.marks.iter().find_map(|m| match m {
            Mark::Words { base, .. } => Some(*base),
            _ => None,
        });
        own.or_else(|| {
            let kid = self.kids.first()?;
            kid.first_line().map(|b| b + kid.y)
        })
    }
}

impl<'b> Free<'b> {
    pub fn at(&self) -> (i32, i32) {
        (self.x, self.y)
    }

    pub fn moved(mut self, x: i32, y: i32) -> Self {
        self.x += x;
        self.y += y;
        self
    }
}

impl<'b> Inside<'b> {
    /// Takes in a box that has its place, and what in it is still to be placed.
    pub fn take(&mut self, mut frag: Frag<'b>) {
        for mut free in frag.free.drain(..) {
            free.x += frag.x;
            free.y += frag.y;
            self.free.push(free);
        }
        self.kids.push(frag);
    }

    /// The same for boxes that were put there directly.
    fn finish(&mut self) {
        for kid in &mut self.kids {
            for mut free in kid.free.drain(..) {
                free.x += kid.x;
                free.y += kid.y;
                self.free.push(free);
            }
        }
        self.base = self.kids.iter().find_map(|k| Some(k.y + k.base?));
    }

    /// What is in a row or a column stands on the line of the first that others are lined
    /// up with, or of the very first: one with no words stands by its foot.
    fn stand_by_first(&mut self, all: Align) {
        let first = self.kids.first();
        let lined = |k: &&Frag<'_>| {
            let own = k.look.as_ref().map_or(Align::Auto, |l| l.align_self);
            matches!(
                (own, all),
                (Align::Baseline, _) | (Align::Auto, Align::Baseline)
            )
        };
        let lead = self.kids.iter().find(lined).or(first);
        self.base = lead.map(|k| k.y + k.base.unwrap_or(k.h));
    }

    pub fn of(kids: Vec<Frag<'b>>, h: i32) -> Self {
        let mut out = Inside {
            kids,
            h,
            ..Inside::default()
        };
        out.finish();
        out
    }

    /// What stands free of a row or a grid with this much room stands where it would have
    /// stood there alone, when it says nothing else.
    fn stand_free(&mut self, room: (i32, i32), how: impl Fn(&Bx) -> (Align, Align)) {
        for free in &mut self.free {
            free.within = Some((room, how(free.b)));
        }
    }

    pub fn leave_free(&mut self, b: &'b Bx) {
        self.free.push(Free {
            b,
            x: 0,
            y: 0,
            within: None,
        });
    }
}

/// The inside of a box, as the grids and tables hand it back.
#[derive(Debug)]
pub struct InsideOf<'b>(Inside<'b>);

impl InsideOf<'_> {
    /// Its first line is here, when that is known.
    pub fn on_line(mut self, base: Option<i32>) -> Self {
        self.0.base = base.or(self.0.base);
        self
    }

    /// So much of it, from the top, stands over it and not in it.
    pub fn after(mut self, above: (i32, i32)) -> Self {
        self.0.above = above;
        self
    }
}

impl<'b> InsideOf<'b> {
    /// How those that stand free of it would stand in a grid this large.
    pub fn free_from(
        mut self,
        (x, y): (i32, i32),
        room: (i32, i32),
        how: impl Fn(&Bx) -> (Align, Align),
    ) -> Self {
        for free in self.0.free.iter_mut().filter(|f| f.within.is_none()) {
            (free.x, free.y) = (x, y);
            free.within = Some((room, how(free.b)));
        }
        self
    }

    pub fn free_in(mut self, room: (i32, i32), how: impl Fn(&Bx) -> (Align, Align)) -> Self {
        let own = self.0.free.iter_mut().filter(|f| f.within.is_none());
        for free in own {
            free.within = Some((room, how(free.b)));
        }
        self
    }

    pub fn new(kids: Vec<Frag<'b>>, h: i32, free: &[&'b Bx]) -> Self {
        let mut inside = Inside::of(kids, h);
        for b in free {
            inside.leave_free(b);
        }
        InsideOf(inside)
    }
}
