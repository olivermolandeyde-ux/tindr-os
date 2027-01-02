// SPDX-License-Identifier: Apache-2.0
//! Words on lines: broken where they must be, with what stands among them, and with the
//! boxes parts of a line may have around them.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use zelqa_gfx::FP;

use super::boxes::{Bx, Kind, Word, wide};
use super::flow::{Flow, Frag, Mark};
use super::look::{Across, Display, Hang, Look};
use super::value::{Len, PARTS, in_parts};
use super::ways::{self, Way};

/// How far the letters go over and under their line, and half the room around them.
fn letters(look: &Look) -> (i32, i32) {
    let (over, under, _) = look.tall();
    (over * PARTS, under * PARTS)
}

/// How much of a line's height is over the line the letters stand on, and under it.
pub fn halves(look: &Look) -> (i32, i32) {
    let (over, under) = letters(look);
    let high = look.line_parts();
    // Letters stand on whole pixels from the top of their line.
    let up = over + (high - over - under).div_euclid(2 * PARTS) * PARTS;
    (up, high - up)
}

/// So many parts of words are one of those that boxes are laid out in.
const FINER: i32 = FP / PARTS;

fn parts(of_boxes: i32) -> i32 {
    of_boxes.saturating_mul(FINER)
}

/// The parts boxes are laid out in that hold so many of those of words.
pub fn whole(of_words: i32) -> i32 {
    of_words.div_euclid(FINER) + i32::from(of_words.rem_euclid(FINER) > 0)
}

#[derive(Debug)]
enum Put<'b> {
    Word {
        b: &'b Bx,
        text: String,
        wide: i32,
        /// It gets a stroke after it when the line ends there.
        soft: bool,
    },
    /// Between words of different kinds: it belongs to neither.
    Space(i32),
    Whole {
        frag: Box<Frag<'b>>,
        margin: [i32; 4],
    },
    Open(&'b Bx, i32),
    Close(i32),
    /// Something that stands free, and would have stood here.
    Free(&'b Bx),
}

impl Put<'_> {
    /// Whether the line has begun with it: not so for a mere place to end it.
    fn is_there(&self) -> bool {
        match self {
            Put::Word { text, .. } => !text.is_empty(),
            Put::Whole { .. } => true,
            _ => false,
        }
    }

    /// In parts of a pixel, as all along a line until it is done.
    fn wide(&self) -> i32 {
        match self {
            Put::Word { wide, .. } | Put::Space(wide) => *wide,
            Put::Whole { frag, margin } => parts(frag.w + margin[1] + margin[3]),
            Put::Open(_, wide) | Put::Close(wide) => parts(*wide),
            Put::Free(_) => 0,
        }
    }
}

/// What is on a line, where some of it goes to the left, in the order it stands there.
#[inline(never)]
fn turned(row: Vec<Put<'_>>, left: bool) -> Vec<Put<'_>> {
    let mut all: Vec<Put<'_>> = Vec::with_capacity(row.len());
    let mut own: Vec<Option<Way>> = Vec::with_capacity(row.len());
    for put in row {
        let Put::Word {
            b,
            text,
            wide: whole,
            soft,
        } = put
        else {
            all.push(put);
            own.push(None);
            continue;
        };
        // The room before a word, and the signs at its ends, may go another way than it.
        let is_way = |c: char| ways::way(c).is_some();
        let from = text.find(is_way);
        let end = text.char_indices().rfind(|c| is_way(c.1));
        let end = end.map_or(text.len(), |(at, c)| at + c.len_utf8());
        let spaces = text.len() - text.trim_start_matches(' ').len();
        let from = match from {
            Some(from) if ways::goes_left(&text) => from,
            _ => spaces,
        };
        let end = if ways::goes_left(&text) {
            end
        } else {
            text.len()
        };
        let parts = [
            &text[..spaces],
            &text[spaces..from],
            &text[from..end],
            &text[end..],
        ];
        let mut room = whole;
        let last = parts.iter().rposition(|p| !p.is_empty());
        for (n, part) in parts.into_iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            // Together they are as wide as they were.
            let own_room = if Some(n) == last {
                room
            } else {
                wide(part, &b.look)
            };
            room -= own_room;
            // A number goes with what is written before it.
            let before = own.iter().rev().find_map(|w| *w);
            let before = before.unwrap_or(if left { Way::Left } else { Way::Right });
            let way = match ways::first_way(part) {
                None if part.contains(ways::is_digit) => Some(before),
                way => way,
            };
            own.push(way);
            all.push(Put::Word {
                b,
                text: String::from(part),
                wide: own_room,
                soft,
            });
        }
    }
    let (order, own) = ways::order(&own, left);
    for (put, way) in all.iter_mut().zip(own) {
        if let (Put::Word { text, .. }, Way::Left) = (put, way) {
            *text = ways::from_the_left(text);
        }
    }
    // What opens still does so before what closes it.
    let mut place: Vec<usize> = (0..all.len()).map(|_| 0).collect();
    for (at, n) in order.iter().enumerate() {
        place[*n] = at;
    }
    let mut open = Vec::new();
    let mut pairs = Vec::new();
    for (n, put) in all.iter().enumerate() {
        match put {
            Put::Open(..) => open.push(n),
            Put::Close(_) => pairs.extend(open.pop().map(|o| (o, n))),
            _ => {}
        }
    }
    let mut out: Vec<Option<Put<'_>>> = (0..all.len()).map(|_| None).collect();
    for (put, at) in all.into_iter().zip(&place) {
        out[*at] = Some(put);
    }
    for (a, b) in pairs {
        if place[b] < place[a] {
            out.swap(place[a], place[b]);
        }
    }
    out.into_iter().flatten().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Last {
    Nothing,
    Word,
    Whole,
    Space,
}

/// Where the next line may be, given how far down and how high it is, and how far down
/// there may be more room.
pub type Next<'f> = &'f mut dyn FnMut(i32, i32) -> ((i32, i32), i32);

#[derive(Debug)]
pub struct Lines<'b> {
    look: Rc<Look>,
    pub wide: i32,
    /// The top of the line being filled.
    pub y: i32,
    edges: (i32, i32),
    row: Vec<Put<'b>>,
    /// Whether something stands on it, and what came last of that and of the spaces.
    begun: bool,
    last_put: Last,
    used: i32,
    /// The last place in the line where it may be broken.
    may: Option<usize>,
    /// How wide the space after what came last is.
    pending: Option<i32>,
    /// The parts of a line that are open, and where they begin on this one.
    spans: Vec<(&'b Bx, i32, bool)>,
    /// All that is open where the next word comes.
    within: Vec<&'b Bx>,
    space: Option<(*const Look, i32)>,
    /// The break the line ends in: its element, how high its letters go, and from where in
    /// a line of its own.
    broken: Option<(usize, (i32, i32), i32)>,
    pub marks: Vec<Mark>,
    pub frags: Vec<Frag<'b>>,
    /// What floats, but has no room beside this line: it is placed when that is over.
    pub waits: Vec<&'b Bx>,
    pub free: Vec<(&'b Bx, i32, i32)>,
    pub base: Option<i32>,
    pub last: Option<i32>,
    ends: Option<&'b Bx>,
    /// The mark of an item stands on the first line, also when nothing else does.
    pub marked: bool,
    /// Each line says where it is.
    pub told: bool,
    /// How many lines there are, and whether there were more than may be shown.
    lines: u16,
    pub over: bool,
}

impl<'b> Lines<'b> {
    pub fn new(look: &Rc<Look>, wide: i32) -> Self {
        let mut lines = Lines {
            look: look.clone(),
            wide,
            y: 0,
            edges: (0, wide),
            row: Vec::new(),
            begun: false,
            last_put: Last::Nothing,
            used: 0,
            may: None,
            pending: None,
            spans: Vec::new(),
            within: Vec::new(),
            space: None,
            broken: None,
            marks: Vec::new(),
            frags: Vec::new(),
            waits: Vec::new(),
            free: Vec::new(),
            base: None,
            last: None,
            ends: None,
            marked: false,
            told: false,
            lines: 0,
            over: false,
        };
        let indent = look.indent.part(wide);
        if indent != 0 {
            lines.push(Put::Space(parts(indent)));
        }
        lines
    }

    pub fn is_begun(&self) -> bool {
        self.begun
    }

    /// Finds out anew what the line holds, when something has been taken off it.
    fn recount(&mut self) {
        self.begun = self.row.iter().any(Put::is_there);
        let stays = |p: &&Put<'_>| p.is_there() || matches!(p, Put::Space(_));
        self.last_put = match self.row.iter().rev().find(stays) {
            Some(Put::Space(_)) => Last::Space,
            Some(Put::Whole { .. }) => Last::Whole,
            Some(_) => Last::Word,
            None => Last::Nothing,
        };
    }

    /// Whether lines may not end where they are full, in what is open here.
    fn holds(&self) -> bool {
        let look = self.within.last().map_or(&self.look, |b| &b.look);
        look.spaces.holds()
    }

    /// Where the next line begins when what comes next has no room on this one: after the
    /// last space, or before what was opened since the last word.
    fn turns_at(&self) -> usize {
        let goes = |p: &Put<'_>| matches!(p, Put::Space(_) | Put::Open(..));
        let from = self.row.iter().rposition(|p| !goes(p)).map_or(0, |n| n + 1);
        let space = |p: &Put<'_>| matches!(p, Put::Space(_));
        let space = self.row[from..].iter().rposition(space);
        space.map_or(from, |n| from + n + 1)
    }

    /// The break that came last ends the line, now that something comes after it which
    /// is no more than the end of what it stands in.
    pub fn ended(&mut self) -> Option<&'b Bx> {
        self.ends.take()
    }

    /// Whether spaces are written for their own sake here.
    pub fn keeps(&self, b: &Bx) -> bool {
        b.look.spaces.kept()
    }

    /// At a break the line is over, but what is open there may still be closed on it.
    pub fn end_at(&mut self, b: &'b Bx) {
        self.ends = Some(b);
    }

    pub fn used(&self) -> i32 {
        whole(self.used)
    }

    /// Where the line being filled begins.
    pub fn start(&self) -> i32 {
        self.edges.0
    }

    /// About how high the line being filled is.
    pub fn high(&self) -> i32 {
        let each = self.row.iter().map(|p| match p {
            Put::Word { b, .. } => b.look.line_parts(),
            Put::Whole { frag, margin } => frag.h + margin[0] + margin[2],
            _ => 0,
        });
        each.max().unwrap_or(0).max(self.look.line_parts())
    }

    pub fn set_edges(&mut self, edges: (i32, i32)) {
        self.edges = edges;
    }

    fn room(&self) -> i32 {
        parts(self.edges.1 - self.edges.0)
    }

    /// Whether what was put on the line last is room between words.
    fn is_spaced(&self) -> bool {
        self.last_put == Last::Space
    }

    /// Room that waits for a word stands where it was written: before what now begins or
    /// ends. Of more in a row only the first is seen.
    fn put_space(&mut self) {
        if !self.is_begun() {
            return;
        }
        if let Some(space) = self.pending.take().filter(|_| !self.is_spaced()) {
            if !self.holds() {
                self.may = Some(self.row.len());
            }
            self.push(Put::Space(space));
        }
    }

    pub fn space(&mut self, after: bool, look: &Look) {
        if after {
            if look.spaces.kept() {
                let wide = wide(" ", look);
                self.push(Put::Space(wide));
            } else {
                self.pending = Some(wide(" ", look));
            }
        }
    }

    fn push(&mut self, put: Put<'b>) {
        self.used = self.used.saturating_add(put.wide());
        self.begun |= put.is_there();
        match &put {
            Put::Space(_) => self.last_put = Last::Space,
            Put::Whole { .. } => self.last_put = Last::Whole,
            put if put.is_there() => self.last_put = Last::Word,
            _ => {}
        }
        self.row.push(put);
    }

    /// The width of a space in these letters.
    fn space_of(&mut self, look: &Rc<Look>) -> i32 {
        let key = Rc::as_ptr(look);
        match self.space {
            Some((of, wide)) if core::ptr::eq(of, key) => wide,
            _ => {
                let wide = wide(" ", look);
                self.space = Some((key, wide));
                wide
            }
        }
    }

    /// Goes on to the next line, with what comes after the last place it may be broken.
    fn turn(&mut self, from: Option<usize>, next: Next<'_>) {
        let rest = from.map_or(Vec::new(), |at| self.row.split_off(at));
        self.recount();
        if let Some(Put::Word {
            b,
            text,
            wide: w,
            soft: true,
        }) = self.row.last_mut()
        {
            text.push('-');
            *w += wide("-", &b.look);
        }
        self.finish(self.look.across == Across::Even);
        let high = self.look.line_parts();
        self.edges = next(self.y, high).0;
        for mut put in rest {
            // The space at the turn is in neither line.
            if !self.is_begun() {
                match &mut put {
                    Put::Space(_) => continue,
                    Put::Word {
                        b, text, wide: w, ..
                    } if !b.look.spaces.kept() => {
                        let bare = text.trim_start_matches(' ');
                        if bare.len() < text.len() {
                            *text = String::from(bare);
                            *w = wide(text, &b.look);
                        }
                    }
                    _ => {}
                }
            }
            self.push(put);
        }
    }

    pub fn word(&mut self, b: &'b Bx, word: &Word, next: Next<'_>) {
        if word.text.is_empty() {
            // Nothing but a place where the line may end.
            if word.may && self.is_begun() {
                self.may = Some(self.row.len());
            }
            self.push(Put::Word {
                b,
                text: String::new(),
                wide: 0,
                soft: false,
            });
            return;
        }
        let kept = b.look.spaces.kept();
        let holds = b.look.spaces.holds();
        let mut spaces = word.spaces;
        let before = self.pending.take();
        let after = before.is_some();
        let may = word.may || (after && !holds);
        // A space after words of another kind stands by itself.
        let same =
            matches!(self.row.last(), Some(Put::Word { b: last, .. }) if core::ptr::eq(*last, b));
        let spaced = self.is_spaced();
        if spaced && !same && !kept {
            spaces = 0;
        } else if (after || (spaces > 0 && !same && !kept)) && self.is_begun() {
            let look = b.look.clone();
            let space = self.space_of(&look).max(before.unwrap_or(0));
            self.may = if may { Some(self.row.len()) } else { self.may };
            self.push(Put::Space(space));
            spaces = 0;
        }
        if !self.is_begun() && !kept {
            spaces = 0;
        }
        let look = b.look.clone();
        let gap = if spaces > 0 {
            self.space_of(&look) * i32::from(spaces) + if same { word.near } else { 0 }
        } else if same && word.spaces == 0 && self.is_begun() {
            word.near
        } else {
            0
        };
        // The stroke it may get must have room too.
        let stroke = if word.soft { wide("-", &look) } else { 0 };
        if self.used + gap + word.wide + stroke > self.room() && self.is_begun() {
            if may {
                // The space, if it stands by itself, stays behind; what was opened after
                // the last word goes along.
                let from = self.turns_at();
                self.turn(Some(from), next);
                spaces = 0;
            } else if let Some(at) = self.may.take().filter(|&at| at > 0) {
                self.turn(Some(at), next);
            }
        }
        let on =
            matches!(self.row.last(), Some(Put::Word { b: last, .. }) if core::ptr::eq(*last, b));
        let gap = if spaces > 0 || on { gap } else { 0 };
        self.go_down(word.wide, b.look.line_parts(), next);
        if may && self.is_begun() && !matches!(self.row.last(), Some(Put::Space(_))) {
            self.may = Some(self.row.len());
        }
        // Else it goes past the edge, as the page wants it, unless that is out of sight.
        let cuts = b.look.breaks || whole(word.wide) + 24 * PARTS > b.look.window * PARTS;
        if cuts && word.wide > self.room() && !self.is_begun() && !holds && self.room() > 0 {
            self.in_pieces(b, word, next);
            return;
        }
        if word.glued && self.is_begun() && !holds && self.used + word.wide > self.room() {
            if b.look.breaks {
                self.in_pieces(b, word, next);
                return;
            }
            if whole(self.used + word.wide) + 24 * PARTS > b.look.window * PARTS {
                self.turn(None, next);
            }
        }
        let mut text = String::with_capacity(word.text.len() + usize::from(spaces));
        for _ in 0..spaces {
            text.push(' ');
        }
        text.push_str(&word.text);
        self.push(Put::Word {
            b,
            text,
            wide: gap + word.wide,
            soft: word.soft,
        });
    }

    /// A word that is wider than the whole line, broken where the line ends.
    fn in_pieces(&mut self, b: &'b Bx, word: &Word, next: Next<'_>) {
        let mut piece = String::new();
        let mut filled = 0;
        let mut one = [0u8; 4];
        for c in word.text.chars() {
            let letter = wide(c.encode_utf8(&mut one), &b.look);
            if self.used + filled + letter > self.room() && !piece.is_empty() {
                let text = core::mem::take(&mut piece);
                let wide = core::mem::take(&mut filled);
                self.push(Put::Word {
                    b,
                    text,
                    wide,
                    soft: false,
                });
                self.turn(None, next);
            }
            piece.push(c);
            filled += letter;
        }
        if !piece.is_empty() {
            let wide = wide(&piece, &b.look);
            self.push(Put::Word {
                b,
                text: piece,
                wide,
                soft: false,
            });
        }
    }

    /// What floats may leave too little room for the first on a line: further down there is
    /// more.
    fn go_down(&mut self, wide: i32, high: i32, next: Next<'_>) {
        while !self.is_begun() && wide > self.room() && self.room() < parts(self.wide) {
            let further = next(self.y, high).1;
            if further <= self.y || further == i32::MAX {
                return;
            }
            self.y = further;
            self.edges = next(self.y, high).0;
        }
    }

    /// A box that stands in the line as if it were a word.
    pub fn whole(&mut self, frag: Frag<'b>, margin: [i32; 4], next: Next<'_>) {
        let holds = self.holds();
        let spaced = self.is_spaced();
        if let Some(space) = self.pending.take().filter(|_| self.is_begun() && !spaced) {
            self.push(Put::Space(space));
        }
        let wide = parts(frag.w + margin[1] + margin[3]);
        if self.used.saturating_add(wide) > self.room() && self.is_begun() {
            // Where it may not itself begin a line, what it is part of may.
            let from = match holds {
                true => self.may.take().filter(|&at| at > 0),
                false => Some(self.turns_at()),
            };
            if from.is_some() {
                self.turn(from, next);
            }
        }
        self.go_down(wide, frag.h, next);
        if self.is_begun() && !holds {
            self.may = Some(self.row.len());
        }
        self.push(Put::Whole {
            frag: Box::new(frag),
            margin,
        });
        // A word right after it may go on to the next line.
        if !holds {
            self.may = Some(self.row.len());
        }
    }

    /// One that stands free is where the words had come to.
    pub fn leave(&mut self, b: &'b Bx) {
        self.push(Put::Free(b));
    }

    pub fn open(&mut self, b: &'b Bx, w: i32) {
        self.put_space();
        // A line may end at both sides of a box that stands in it.
        if !self.holds() && self.last_put == Last::Whole {
            self.may = Some(self.row.len());
        }
        self.within.push(b);
        let side = edges(&b.look, w)[3] + b.look.margin[3].part(w);
        self.push(Put::Open(b, side));
    }

    pub fn close(&mut self, b: &'b Bx, w: i32) {
        self.put_space();
        self.within.pop();
        let side = edges(&b.look, w)[1] + b.look.margin[1].part(w);
        self.push(Put::Close(side));
    }

    /// The break at `at` is where the line has come to, with no width.
    pub fn stand(&mut self, at: usize, look: &Look) {
        self.broken = Some((at, letters(look), halves(look).0));
    }

    /// The line is over: by a break of `look`, or because there is no more.
    pub fn end(&mut self, broken: Option<&Look>) {
        let from = self.y;
        self.finish(false);
        if let Some(look) = broken.filter(|_| self.y == from) {
            self.y += look.line_parts();
        }
        self.pending = None;
    }

    /// Gives what is on the line its place, and when it is to be `full` shares out the
    /// room that is left between the words.
    fn finish(&mut self, full: bool) {
        // Space at the end is not seen, and moves nothing.
        let mut end = self.row.len();
        while end > 0 && !self.row[end - 1].is_there() {
            if matches!(self.row[end - 1], Put::Space(_)) {
                self.row.remove(end - 1);
            }
            end -= 1;
        }
        let mut row = core::mem::take(&mut self.row);
        (self.begun, self.last_put) = (false, Last::Nothing);
        let lefts = |p: &Put<'_>| matches!(p, Put::Word { text, .. } if ways::goes_left(text));
        if self.look.leftward || row.iter().any(lefts) {
            row = turned(row, self.look.leftward);
        }
        let used = row.iter().map(Put::wide).fold(0, i32::saturating_add);
        (self.used, self.may) = (0, None);
        if self.look.clamp.is_some_and(|most| self.lines >= most) {
            for put in &row {
                if let Put::Free(b) = put {
                    self.free.push((b, self.edges.0, self.y));
                }
            }
            if !self.over && row.iter().any(|p| matches!(p, Put::Word { .. })) {
                self.over = true;
                self.shorten(0);
            }
            return;
        }
        let first = self.marks.len();
        // In the old days a line with nothing but pictures was no higher than they are.
        let words = row.iter().any(|p| matches!(p, Put::Word { .. }));
        // A part with edges of its own is there, also with nothing in it.
        let edged = |b: &Bx| {
            let own = &b.look;
            let some = |l: &Len| !l.is_auto() && *l != Len::ZERO;
            [1, 3]
                .iter()
                .any(|&n| own.border[n] > 0 || some(&own.padding[n]) || some(&own.margin[n]))
        };
        let seen = row.iter().any(|p| match p {
            Put::Word { .. } | Put::Whole { .. } => true,
            Put::Open(b, _) => edged(b),
            _ => false,
        });
        let look = self.look.clone();
        let mut heights = Heights::new(&look, seen, words);
        for (b, ..) in &self.spans {
            heights.open(&b.look);
        }
        for put in row.iter().filter(|_| seen) {
            match put {
                Put::Word { b, .. } => heights.hold(halves(&b.look)),
                Put::Whole { frag, margin } => heights.whole(frag, margin),
                Put::Open(b, _) => heights.open(&b.look),
                Put::Close(_) => heights.close(),
                _ => {}
            }
        }
        let (up, down) = heights.end();
        // In the same order as before, and how far over the line each stands.
        let mut level = 0;
        let mut deep: Vec<usize> = Vec::from([0]);
        let mut next_level = 1;
        for _ in &self.spans {
            deep.push(next_level);
            level = next_level;
            next_level += 1;
        }
        let shown = seen || self.marked || self.broken.is_some();
        let base = self.y + if seen { up } else { halves(&self.look).0 };
        if seen {
            self.base = self.base.or(Some(base));
            self.last = Some(base);
        }
        let spare = self.room() - used;
        let left = spare.max(0);
        let mut x = parts(self.edges.0)
            + match self.look.across {
                // What does not have room goes out over the side the line ends at.
                _ if self.look.leftward && spare < 0 => spare,
                Across::Start | Across::Even if self.look.leftward => left,
                Across::Start | Across::Left | Across::Even => 0,
                Across::Middle => left / 2,
                Across::End => left,
            };
        if let Some((at, (over, under), up)) = self.broken.take() {
            let base = if seen { base } else { self.y + up };
            self.marks.push(Mark::Place {
                at,
                x: x.saturating_add(used) / FINER,
                y: base - over,
                w: 0,
                h: over + under,
            });
        }
        for span in &mut self.spans {
            (span.1, span.2) = (x / FINER, false);
        }
        let mut backs = Vec::new();
        // Room between words is either by itself or at the front of the one that follows.
        let front = |text: &str| text.starts_with(' ');
        let gaps = row.iter().enumerate().filter(|(n, put)| match put {
            Put::Space(_) => *n > 0,
            Put::Word { text, .. } => *n > 0 && front(text),
            _ => false,
        });
        let gaps = gaps.count() as i32;
        let more = if full && gaps > 0 { left / gaps } else { 0 };
        let mut words: Vec<Mark> = Vec::new();
        let mut run: Option<&'b Bx> = None;
        for (n, put) in row.into_iter().enumerate() {
            if more > 0 && n > 0 && matches!(&put, Put::Word { text, .. } if front(text)) {
                x += more;
                run = None;
            }
            // Where it begins and ends, in whole pixels.
            let mut own = put.wide();
            if n > 0 && matches!(put, Put::Space(_)) {
                own += more;
            }
            let (from, to) = (x / FINER, whole(x.saturating_add(own)));
            let wide = to - from;
            match put {
                Put::Word { b, text, .. } => {
                    if let (
                        Some(Mark::Words {
                            x: start,
                            text: held,
                            wide: w,
                            ..
                        }),
                        true,
                    ) = (words.last_mut(), run.is_some_and(|r| core::ptr::eq(r, b)))
                    {
                        held.push_str(&text);
                        *w = to + b.look.drift.0 * PARTS - *start;
                    } else {
                        words.push(Mark::Words {
                            x: from + b.look.drift.0 * PARTS,
                            base: base - heights.rise(level) + b.look.drift.1 * PARTS,
                            text,
                            wide,
                            look: b.look.clone(),
                            link: b.link,
                        });
                    }
                    run = Some(b);
                }
                Put::Space(_) => {
                    run = None;
                    // It looks as what it stands in: a line under that goes on under it.
                    let within = self.spans.last().map(|s| s.0);
                    let look = within.map_or(&self.look, |b| &b.look);
                    words.push(Mark::Words {
                        x: from + look.drift.0 * PARTS,
                        base: base - heights.rise(level) + look.drift.1 * PARTS,
                        text: String::from(" "),
                        wide,
                        look: look.clone(),
                        link: within.and_then(|b| b.link),
                    });
                }
                Put::Whole { mut frag, margin } => {
                    run = None;
                    frag.x = from + margin[3];
                    let whole = frag.h + margin[0] + margin[2];
                    frag.y = margin[0]
                        + match hangs(&frag) {
                            Hang::Top => self.y,
                            Hang::Bottom => self.y + up + down - whole,
                            _ => {
                                let over = whole_over(&frag, &margin, heights.look(level));
                                base - heights.rise(level) - over
                            }
                        };
                    if let Some(look) = &frag.look {
                        frag.x += look.drift.0 * PARTS;
                        frag.y += look.drift.1 * PARTS;
                    }
                    self.frags.push(*frag);
                }
                Put::Free(b) => self.free.push((b, from, self.y)),
                Put::Open(b, _) => {
                    run = None;
                    self.spans
                        .push((b, from + b.look.margin[3].part(self.wide), true));
                    if let Some(at) = b.at {
                        words.push(Mark::Name(at, self.y));
                    }
                    deep.push(next_level);
                    level = next_level;
                    next_level += 1;
                }
                Put::Close(_) => {
                    run = None;
                    if let Some((b, from, begun)) = self.spans.pop() {
                        let to = to - b.look.margin[1].part(self.wide);
                        let base = base - heights.rise(level);
                        let base = match shown {
                            true => base,
                            false => self.y,
                        };
                        back(
                            b,
                            (from, to),
                            (begun, true),
                            (base, shown),
                            self.wide,
                            &mut backs,
                        );
                    }
                    deep.pop();
                    level = deep.last().copied().unwrap_or(0);
                }
            }
            x = x.saturating_add(own);
        }
        for (&(b, from, begun), &level) in self.spans.iter().zip(deep.iter().skip(1)) {
            back(
                b,
                (from, x / FINER),
                (begun, false),
                (
                    if shown {
                        base - heights.rise(level)
                    } else {
                        self.y
                    },
                    shown,
                ),
                self.wide,
                &mut backs,
            );
        }
        self.marks.append(&mut backs);
        self.marks.append(&mut words);
        if seen {
            let top = self.y;
            self.y = (self.y + up + down).min(super::flow::FURTHEST);
            if self.told {
                self.marks.push(Mark::Line(top, self.y));
            }
            self.lines += 1;
        }
        let dots = self.look.dotted || (self.look.dots && self.look.cut);
        if dots && used > self.room() {
            self.shorten(first);
        }
    }

    /// Ends the last line in dots, with no more words than there is room for. Its marks are
    /// none of those before `first`.
    fn shorten(&mut self, first: usize) {
        let edge = self.edges.1;
        while self.marks.len() > first {
            let Some(Mark::Words {
                x,
                text,
                wide: w,
                look,
                ..
            }) = self.marks.last_mut()
            else {
                break;
            };
            let dots = whole(wide("…", look));
            while !text.is_empty() && *x + whole(wide(text, look)) + dots > edge {
                text.pop();
            }
            text.truncate(text.trim_end().len());
            if !text.is_empty() || *x <= self.edges.0 {
                text.push('…');
                *w = whole(wide(text, look));
                return;
            }
            self.marks.pop();
        }
    }
}

fn hangs(frag: &Frag<'_>) -> Hang {
    frag.look.as_ref().map_or(Hang::Line, |l| l.hang)
}

/// How much of a box in a line of `around` is over the line the words there stand on.
fn whole_over(frag: &Frag<'_>, margin: &[i32; 4], around: &Look) -> i32 {
    let whole = frag.h + margin[0] + margin[2];
    let look = frag.look.as_deref();
    match hangs(frag) {
        Hang::Middle => return whole / 2 + in_parts(around.middle()),
        Hang::WordsTop => return letters(around).0,
        Hang::WordsBottom => return whole - letters(around).1,
        _ => {}
    }
    // A row, a grid or a table stands by its first line, whatever it cuts off.
    let first = look.is_some_and(|l| {
        matches!(
            l.display,
            Display::InlineFlex | Display::InlineGrid | Display::Table
        )
    });
    let over = match (
        match look {
            _ if first => frag.base,
            // A table alone in a box is no line to stand by.
            Some(l) if l.display == Display::InlineBlock && !l.control => frag.last,
            _ => frag.last.or(frag.base),
        },
        look.is_some_and(|l| l.cut && !l.control) && !first,
    ) {
        (Some(base), false) => margin[0] + base,
        _ => whole,
    };
    over + look.map_or(0, |l| in_parts(l.lift))
}

/// How high a line is, by the parts of it that are in each other: every one of them
/// stands by the one around it.
struct Heights<'l> {
    all: Vec<Part<'l>>,
    /// Those that are open, the innermost last.
    open: Vec<usize>,
    /// What only stands at the top of the line or at its bottom.
    ends: (i32, i32),
    /// The line is as high as its words, also where it has none.
    words: bool,
    seen: bool,
}

struct Part<'l> {
    look: &'l Look,
    /// How far over and under its own line it goes, with all that is in it.
    up: i32,
    down: i32,
    /// How far over the line around it that is.
    rise: i32,
    around: usize,
}

impl<'l> Heights<'l> {
    fn new(look: &'l Look, seen: bool, words: bool) -> Self {
        let mut own = Heights {
            all: Vec::new(),
            open: Vec::new(),
            ends: (0, 0),
            words,
            seen,
        };
        own.open(look);
        own
    }

    fn open(&mut self, look: &'l Look) {
        let (up, down) = match self.seen && (self.words || !look.old) {
            true => halves(look),
            false => (0, 0),
        };
        let around = self.open.last().copied().unwrap_or(0);
        self.open.push(self.all.len());
        let rise = 0;
        self.all.push(Part {
            look,
            up,
            down,
            rise,
            around,
        });
    }

    fn hold(&mut self, (up, down): (i32, i32)) {
        if let Some(own) = self.open.last().and_then(|&n| self.all.get_mut(n)) {
            (own.up, own.down) = (own.up.max(up), own.down.max(down));
        }
    }

    fn whole(&mut self, frag: &Frag<'_>, margin: &[i32; 4]) {
        let whole = frag.h + margin[0] + margin[2];
        match hangs(frag) {
            Hang::Top => self.ends.0 = self.ends.0.max(whole),
            Hang::Bottom => self.ends.1 = self.ends.1.max(whole),
            _ => {
                let around = self.open.last().map_or(0, |&n| n);
                let over = whole_over(frag, margin, self.all[around].look);
                self.hold((over, whole - over));
            }
        }
    }

    fn close(&mut self) {
        if self.open.len() < 2 {
            return;
        }
        let Some(at) = self.open.pop() else { return };
        let Part {
            look,
            up,
            down,
            around,
            ..
        } = self.all[at];
        let by = self.all[around].look;
        let rise = match look.hang {
            Hang::Top => {
                self.ends.0 = self.ends.0.max(up + down);
                return;
            }
            Hang::Bottom => {
                self.ends.1 = self.ends.1.max(up + down);
                return;
            }
            Hang::Middle => in_parts(by.middle()) - (up - down) / 2,
            Hang::WordsTop => letters(by).0 - up,
            Hang::WordsBottom => down - letters(by).1,
            Hang::Line => in_parts(look.lift),
        };
        self.all[at].rise = rise;
        self.hold((up + rise, down - rise));
    }

    /// The whole line is over: how far it goes over its base line, and under it.
    fn end(&mut self) -> (i32, i32) {
        while self.open.len() > 1 {
            self.close();
        }
        let (mut up, mut down) = (self.all[0].up, self.all[0].down);
        let more = |tall: i32| (tall - up - down).max(0);
        // What stands at an end makes it higher at the other.
        if self.ends.1 > self.ends.0 {
            up += more(self.ends.1);
        } else {
            down += more(self.ends.0);
        }
        for n in 1..self.all.len() {
            let own = &self.all[n];
            let rise = match own.look.hang {
                Hang::Top => up - own.up,
                Hang::Bottom => own.down - down,
                _ => own.rise + self.all[own.around].rise,
            };
            self.all[n].rise = rise;
        }
        (up, down)
    }

    /// How far over the base line of the whole line the part `n` of it stands.
    fn rise(&self, n: usize) -> i32 {
        self.all.get(n).map_or(0, |p| p.rise)
    }

    fn look(&self, n: usize) -> &'l Look {
        self.all[n.min(self.all.len() - 1)].look
    }
}

/// Padding and lines together.
fn edges(look: &Look, w: i32) -> [i32; 4] {
    let mut all = look.border.map(|b| b * PARTS);
    for (sum, pad) in all.iter_mut().zip(&look.padding) {
        *sum += pad.part(w).max(0);
    }
    all
}

/// What lies behind a stretch of a line, where anything does.
fn back(
    b: &Bx,
    (from, to): (i32, i32),
    (begins, ends): (bool, bool),
    (base, seen): (i32, bool),
    w: i32,
    out: &mut Vec<Mark>,
) {
    let look = &b.look;
    let (over, under) = letters(look);
    let edges = edges(look, w);
    let y = base - over - edges[0];
    if !seen && edges == [0; 4] {
        // In a line with nothing to see it is a place alone.
        if let Some(at) = b.at {
            out.push(Mark::Place {
                at,
                x: from,
                y: base,
                w: 0,
                h: 0,
            });
        }
        return;
    }
    if let Some(at) = b.at {
        out.push(Mark::Place {
            at,
            x: from + look.drift.0 * PARTS,
            y: y + look.drift.1 * PARTS,
            w: (to - from).max(0),
            h: over + under + edges[0] + edges[2],
        });
    }
    let drawn = look.paper.a > 0 || !look.blends.is_empty() || look.border != [0; 4];
    if !drawn || to <= from {
        return;
    }
    // One that goes on to the next line has no line at that side.
    let mut look = look.clone();
    if !(begins && ends) && (look.border[1] > 0 || look.border[3] > 0) {
        let own = Rc::make_mut(&mut look);
        own.border[3] *= i32::from(begins);
        own.border[1] *= i32::from(ends);
    }
    out.push(Mark::Back {
        x: from + look.drift.0 * PARTS,
        y: y + look.drift.1 * PARTS,
        w: to - from,
        h: over + under + edges[0] + edges[2],
        look,
    });
}

/// Finds out how narrow and how wide words want to be.
#[derive(Debug, Default)]
pub struct Wants {
    least: i32,
    most: i32,
    /// Of the piece that cannot be broken, and of the line, so far.
    piece: i32,
    line: i32,
    /// Something stands on the line.
    begun: bool,
    /// How wide the space after what came last is.
    pending: Option<i32>,
    /// The room after the last word, before parts of a line that hold nothing.
    tail: i32,
    beside: i32,
}

impl Wants {
    fn part(&mut self) {
        self.least = self.least.max(self.piece);
        self.piece = 0;
    }

    pub fn end(mut self) -> (i32, i32) {
        self.part();
        let line = self.line - self.tail;
        let most = self.most.max(line.saturating_add(parts(self.beside)));
        (whole(self.least), whole(most))
    }

    /// `around` is what they stand in.
    pub fn take(&mut self, flow: &mut Flow, around: &Look, kids: &[Bx]) {
        for kid in kids {
            if kid.look.is_free() {
                continue;
            }
            let margins = |look: &Look, n: usize| look.margin[n].part(0);
            if kid.look.float.is_some() {
                let (least, most) = flow.wants(kid);
                let m = margins(&kid.look, 1) + margins(&kid.look, 3);
                self.least = self.least.max(parts(least + m));
                self.beside += most + m;
                continue;
            }
            match &kid.kind {
                Kind::Words(words, after) => {
                    let space = wide(" ", &kid.look);
                    for word in words {
                        let pending = core::mem::take(&mut self.pending);
                        let own = i32::from(word.spaces) * space + word.near;
                        let gap = own.max(pending.map_or(0, |p| p.max(space)));
                        let gap = if core::mem::take(&mut self.tail) > 0 {
                            0
                        } else {
                            gap
                        };
                        let gap = if self.begun { gap } else { 0 };
                        let holds = kid.look.spaces.holds();
                        let cut = word.glued && kid.look.breaks;
                        if word.may || cut || (pending.is_some() && !holds) {
                            self.part();
                            self.piece = word.wide;
                        } else {
                            self.piece = self.piece.saturating_add(gap + word.wide);
                        }
                        self.line = self.line.saturating_add(gap + word.wide);
                        self.begun = true;
                    }
                    if *after {
                        self.pending = Some(space);
                    }
                }
                Kind::Break => {
                    self.part();
                    let line = self.line - self.tail;
                    self.most = self.most.max(line.saturating_add(parts(self.beside)));
                    self.tail = 0;
                    (self.line, self.beside, self.pending) = (0, 0, None);
                    self.begun = false;
                }
                Kind::Box if kid.look.display == Display::Inline => {
                    // The space before it is that of what it stands in.
                    if let Some(gap) = self.pending.take_if(|_| self.begun) {
                        if !kid.look.spaces.holds() {
                            self.part();
                        }
                        // Of more in a row only one is seen.
                        if self.tail == 0 {
                            self.line = self.line.saturating_add(gap);
                            self.tail = gap;
                        }
                    }
                    let e = edges(&kid.look, 0);
                    let (left, right) = (
                        parts(e[3] + margins(&kid.look, 3)),
                        parts(e[1] + margins(&kid.look, 1)),
                    );
                    self.piece += left;
                    self.line += left;
                    self.take(flow, &kid.look, &kid.kids);
                    self.piece += right;
                    self.line += right;
                }
                Kind::Box => {
                    let (least, most) = flow.wants(kid);
                    let m = margins(&kid.look, 1) + margins(&kid.look, 3);
                    let gap = core::mem::take(&mut self.pending).filter(|_| self.begun);
                    let gap = gap.unwrap_or(0);
                    let gap = if core::mem::take(&mut self.tail) > 0 {
                        0
                    } else {
                        gap
                    };
                    if around.spaces.holds() {
                        let own = gap.saturating_add(parts(least + m));
                        self.piece = self.piece.saturating_add(own);
                    } else {
                        self.part();
                        self.least = self.least.max(parts(least + m));
                    }
                    self.line = self.line.saturating_add(gap + parts(most + m));
                    self.begun = true;
                }
            }
        }
    }
}
