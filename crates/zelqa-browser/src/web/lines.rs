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
fn halves(look: &Look) -> (i32, i32) {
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

/// Where the next line may be, given how far down and how high it is.
type Next<'f> = &'f mut dyn FnMut(i32, i32) -> (i32, i32);

#[derive(Debug)]
pub struct Lines<'b> {
    look: Rc<Look>,
    pub wide: i32,
    /// The top of the line being filled.
    pub y: i32,
    edges: (i32, i32),
    row: Vec<Put<'b>>,
    used: i32,
    /// The last place in the line where it may be broken.
    may: Option<usize>,
    /// How wide the space after what came last is.
    pending: Option<i32>,
    /// The parts of a line that are open, and where they begin on this one.
    spans: Vec<(&'b Bx, i32, bool)>,
    space: Option<(*const Look, i32)>,
    /// The break the line ends in: its element, how high its letters go, and from where in
    /// a line of its own.
    broken: Option<(usize, (i32, i32), i32)>,
    pub marks: Vec<Mark>,
    pub frags: Vec<Frag<'b>>,
    pub free: Vec<(&'b Bx, i32, i32)>,
    pub base: Option<i32>,
    pub last: Option<i32>,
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
            used: 0,
            may: None,
            pending: None,
            spans: Vec::new(),
            space: None,
            broken: None,
            marks: Vec::new(),
            frags: Vec::new(),
            free: Vec::new(),
            base: None,
            last: None,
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
        self.row
            .iter()
            .any(|p| matches!(p, Put::Word { .. } | Put::Whole { .. }))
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
        let passes = |p: &&Put<'_>| !matches!(p, Put::Open(..) | Put::Close(_) | Put::Free(_));
        matches!(self.row.iter().rev().find(passes), Some(Put::Space(_)))
    }

    /// Room that waits for a word stands where it was written: before what now begins or
    /// ends. Of more in a row only the first is seen.
    fn put_space(&mut self) {
        if !self.is_begun() {
            return;
        }
        if let Some(space) = self.pending.take().filter(|_| !self.is_spaced()) {
            if !self.look.spaces.holds() {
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
        self.edges = next(self.y, high);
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
            self.space_of(&look) * i32::from(spaces)
        } else {
            0
        };
        // The stroke it may get must have room too.
        let stroke = if word.soft { wide("-", &look) } else { 0 };
        if self.used + gap + word.wide + stroke > self.room() && self.is_begun() {
            if may {
                // The space, if it stands by itself, stays behind; what was opened after
                // the last word goes along.
                let goes = |p: &Put<'_>| matches!(p, Put::Space(_) | Put::Open(..));
                let from = self.row.iter().rposition(|p| !goes(p)).map_or(0, |n| n + 1);
                self.turn(Some(from), next);
                spaces = 0;
            } else if let Some(at) = self.may.take().filter(|&at| at > 0) {
                self.turn(Some(at), next);
            }
        }
        let gap = if spaces > 0 { gap } else { 0 };
        // What floats may leave too little room: further down there is more.
        let mut tries = 0;
        while !self.is_begun()
            && word.wide > self.room()
            && self.room() < parts(self.wide)
            && tries < 400
        {
            self.y += 8 * PARTS;
            self.edges = next(self.y, b.look.line_parts());
            tries += 1;
        }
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

    /// A box that stands in the line as if it were a word.
    pub fn whole(&mut self, frag: Frag<'b>, margin: [i32; 4], next: Next<'_>) {
        let holds = self.look.spaces.holds();
        let spaced = self.is_spaced();
        if let Some(space) = self.pending.take().filter(|_| self.is_begun() && !spaced) {
            self.push(Put::Space(space));
        }
        let wide = parts(frag.w + margin[1] + margin[3]);
        if self.used + wide > self.room() && self.is_begun() && !holds {
            let goes = |p: &Put<'_>| matches!(p, Put::Space(_) | Put::Open(..));
            let from = self.row.iter().rposition(|p| !goes(p)).map_or(0, |n| n + 1);
            self.turn(Some(from), next);
        }
        let mut tries = 0;
        while !self.is_begun()
            && wide > self.room()
            && self.room() < parts(self.wide)
            && tries < 400
        {
            self.y += 8 * PARTS;
            self.edges = next(self.y, frag.h);
            tries += 1;
        }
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
        let side = edges(&b.look, w)[3] + b.look.margin[3].part(w);
        self.push(Put::Open(b, side));
    }

    pub fn close(&mut self, b: &'b Bx, w: i32) {
        self.put_space();
        let side = edges(&b.look, w)[1] + b.look.margin[1].part(w);
        self.push(Put::Close(side));
    }

    /// The break at `at` is where the line has come to, with no width.
    pub fn stand(&mut self, at: usize, look: &Look) {
        self.broken = Some((at, letters(look), halves(look).0));
    }

    /// The line is over: by a break of `look`, or because there is no more.
    pub fn end(&mut self, broken: Option<&Look>) {
        let empty = !self.is_begun();
        self.finish(false);
        if let Some(look) = broken.filter(|_| empty) {
            self.y += look.line_parts();
        }
        self.pending = None;
    }

    /// Gives what is on the line its place, and when it is to be `full` shares out the
    /// room that is left between the words.
    fn finish(&mut self, full: bool) {
        // Space at the end is not seen, and moves nothing.
        let mut end = self.row.len();
        while end > 0 && !matches!(self.row[end - 1], Put::Word { .. } | Put::Whole { .. }) {
            if matches!(self.row[end - 1], Put::Space(_)) {
                self.row.remove(end - 1);
            }
            end -= 1;
        }
        let mut row = core::mem::take(&mut self.row);
        let lefts = |p: &Put<'_>| matches!(p, Put::Word { text, .. } if ways::goes_left(text));
        if self.look.leftward || row.iter().any(lefts) {
            row = turned(row, self.look.leftward);
        }
        let used: i32 = row.iter().map(Put::wide).sum();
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
        let (mut up, mut down) = (0, 0);
        let mut seen = false;
        let middle = |look: &Look| in_parts(look.middle());
        // In the old days a line with nothing but pictures was no higher than they are.
        let words = row.iter().any(|p| matches!(p, Put::Word { .. }));
        let least = |look: &Look| match look.old && !words {
            true => (0, 0),
            false => halves(look),
        };
        // What stands at the top or the bottom of the line only makes it high enough.
        let mut tall = 0;
        // A part with edges of its own is there, also with nothing in it.
        let edged = |b: &Bx| {
            let own = &b.look;
            let some = |l: &Len| !l.is_auto() && *l != Len::ZERO;
            [1, 3]
                .iter()
                .any(|&n| own.border[n] > 0 || some(&own.padding[n]) || some(&own.margin[n]))
        };
        if row.iter().any(|p| matches!(p, Put::Open(b, _) if edged(b))) {
            seen = true;
            (up, down) = least(&self.look);
        }
        for put in &row {
            let (over, under) = match put {
                Put::Word { b, .. } => {
                    let (over, under) = halves(&b.look);
                    (over + b.look.raised * PARTS, under - b.look.raised * PARTS)
                }
                Put::Whole { frag, margin } => {
                    let whole = frag.h + margin[0] + margin[2];
                    if hangs(frag) != Hang::Line && hangs(frag) != Hang::Middle {
                        tall = tall.max(whole);
                        if !core::mem::replace(&mut seen, true) {
                            (up, down) = least(&self.look);
                        }
                        continue;
                    }
                    let over = whole_over(frag, margin, middle(&self.look));
                    (over, whole - over)
                }
                _ => continue,
            };
            if !core::mem::replace(&mut seen, true) {
                (up, down) = least(&self.look);
            }
            up = up.max(over);
            down = down.max(under);
        }
        // What is open over the line is as high as its letters, also where it has none.
        if seen {
            let opened = row.iter().filter_map(|put| match put {
                Put::Open(b, _) => Some(*b),
                _ => None,
            });
            for b in opened.chain(self.spans.iter().map(|s| s.0)) {
                let (over, under) = least(&b.look);
                up = up.max(over + b.look.raised * PARTS);
                down = down.max(under - b.look.raised * PARTS);
            }
        }
        down = down.max(tall - up);
        let base = self.y + if seen { up } else { halves(&self.look).0 };
        if seen {
            self.base = self.base.or(Some(base));
            self.last = Some(base);
        }
        let left = (self.room() - used).max(0);
        let mut x = parts(self.edges.0)
            + match self.look.across {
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
                            base: base - b.look.raised * PARTS + b.look.drift.1 * PARTS,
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
                        base: base - look.raised * PARTS + look.drift.1 * PARTS,
                        text: String::from(" "),
                        wide,
                        look: look.clone(),
                        link: within.and_then(|b| b.link),
                    });
                }
                Put::Whole { mut frag, margin } => {
                    run = None;
                    let over = whole_over(&frag, &margin, middle(&self.look));
                    frag.x = from + margin[3];
                    let whole = frag.h + margin[0] + margin[2];
                    frag.y = margin[0]
                        + match hangs(&frag) {
                            Hang::Top => self.y,
                            Hang::Bottom => self.y + up + down - whole,
                            _ => base - over,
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
                }
                Put::Close(_) => {
                    run = None;
                    if let Some((b, from, begun)) = self.spans.pop() {
                        let to = to - b.look.margin[1].part(self.wide);
                        back(b, (from, to), (begun, true), base, self.wide, &mut backs);
                    }
                }
            }
            x = x.saturating_add(own);
        }
        for &(b, from, begun) in &self.spans {
            back(
                b,
                (from, x / FINER),
                (begun, false),
                base,
                self.wide,
                &mut backs,
            );
        }
        self.marks.append(&mut backs);
        self.marks.append(&mut words);
        if seen {
            self.y += up + down;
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

/// How much of a box in a line is over the line the words stand on.
fn whole_over(frag: &Frag<'_>, margin: &[i32; 4], middle: i32) -> i32 {
    let whole = frag.h + margin[0] + margin[2];
    let look = frag.look.as_deref();
    if hangs(frag) == Hang::Middle {
        return whole / 2 + middle;
    }
    let over = match (
        frag.last.or(frag.base),
        look.is_some_and(|l| l.cut && !l.control),
    ) {
        (Some(base), false) => margin[0] + base,
        _ => whole,
    };
    over + look.map_or(0, |l| l.raised * PARTS)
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
    base: i32,
    w: i32,
    out: &mut Vec<Mark>,
) {
    let look = &b.look;
    let (over, under) = letters(look);
    let edges = edges(look, w);
    let y = base - look.raised * PARTS - over - edges[0];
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

    pub fn take(&mut self, flow: &mut Flow, kids: &[Bx]) {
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
                        let own = i32::from(word.spaces) * space;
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
                    self.take(flow, &kid.kids);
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
                    self.part();
                    self.least = self.least.max(parts(least + m));
                    self.line = self.line.saturating_add(gap + parts(most + m));
                    self.begun = true;
                }
            }
        }
    }
}
