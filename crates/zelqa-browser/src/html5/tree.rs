// SPDX-License-Identifier: Apache-2.0
//! The tree of a page, made from its tags and words (HTML § 13.2.6). Every rule there is
//! kept: what is left out is put in, what stands wrong is moved, and what crosses is
//! sorted out, in the same way in every browser.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use super::tokens::{Attrs, Kind, Token, Tokens};
use crate::html::{COMMENT, Element, Node};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quirks {
    #[default]
    No,
    /// Only the height of lines in tables is the old one.
    Limited,
    Yes,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Doctype {
    pub name: String,
    pub public: String,
    pub system: String,
}

/// How much of a page is kept.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub nodes: usize,
    /// What is deeper stands beside what it would have been in.
    pub depth: usize,
}

/// How a page is to be read.
#[derive(Debug, Clone, Copy)]
pub struct Way {
    /// Scripts are run, so that what is for those without them is only words.
    pub scripts: bool,
    pub limits: Limits,
}

#[derive(Debug)]
pub struct Read {
    pub nodes: Vec<Node>,
    pub quirks: Quirks,
    pub doctype: Option<Doctype>,
}

/// What language an element is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    Html,
    Svg,
    Math,
}

#[derive(Debug)]
enum What {
    Page,
    Tag { name: Rc<str>, of: Of, attrs: Attrs },
    Words(String),
    Note(String),
}

#[derive(Debug)]
struct One {
    what: What,
    parent: Option<usize>,
    kids: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Initial,
    BeforeHtml,
    BeforeHead,
    InHead,
    InHeadNoscript,
    AfterHead,
    InBody,
    Text,
    InTable,
    InCaption,
    InColumns,
    InTableBody,
    InRow,
    InCell,
    InTemplate,
    AfterBody,
    InFrameset,
    AfterFrameset,
    AfterAfterBody,
    AfterAfterFrameset,
}

/// What marks words and is begun again where it was broken off.
#[derive(Debug, Clone)]
enum Mark {
    Wall,
    Tag(usize, Rc<str>, Attrs),
}

const MARKS: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "nobr", "s", "small", "strike", "strong", "tt", "u",
];

const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Those that shut in what goes by the names of others.
const SPECIAL: &[&str] = &[
    "address",
    "applet",
    "area",
    "article",
    "aside",
    "base",
    "basefont",
    "bgsound",
    "blockquote",
    "body",
    "br",
    "button",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dir",
    "div",
    "dl",
    "dt",
    "embed",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "hr",
    "html",
    "iframe",
    "img",
    "input",
    "keygen",
    "li",
    "link",
    "listing",
    "main",
    "marquee",
    "menu",
    "meta",
    "nav",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "ol",
    "p",
    "param",
    "plaintext",
    "pre",
    "script",
    "search",
    "section",
    "select",
    "source",
    "style",
    "summary",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
    "wbr",
    "xmp",
];

/// Blocks that end a paragraph and are ended by their own end tags.
const BLOCKS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hgroup",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "search",
    "section",
    "summary",
    "ul",
];

/// Tags of HTML that no drawing or formula holds.
const BREAKS_OUT: &[&str] = &[
    "b",
    "big",
    "blockquote",
    "body",
    "br",
    "center",
    "code",
    "dd",
    "div",
    "dl",
    "dt",
    "em",
    "embed",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "hr",
    "i",
    "img",
    "li",
    "listing",
    "menu",
    "meta",
    "nobr",
    "ol",
    "p",
    "pre",
    "ruby",
    "s",
    "small",
    "span",
    "strong",
    "strike",
    "sub",
    "sup",
    "table",
    "tt",
    "u",
    "ul",
    "var",
];

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// What stops the search for an open element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Plain,
    Item,
    Button,
    Table,
}

struct Tree<'t> {
    tokens: Tokens<'t>,
    all: Vec<One>,
    stack: Vec<usize>,
    marks: Vec<Mark>,
    mode: Mode,
    /// Where to go on when the words of an element are over.
    back: Mode,
    templates: Vec<Mode>,
    head: Option<usize>,
    form: Option<usize>,
    /// What a part of a page is read as if it stood in.
    inside: Option<(Rc<str>, Of)>,
    frames: bool,
    fostering: bool,
    /// The line that ends right after the tag of a `<pre>` is not seen.
    skip_line: bool,
    scripts: bool,
    limits: Limits,
    quirks: Quirks,
    doctype: Option<Doctype>,
}

/// Whether the token has been used, or is to be read again in another way.
enum Did {
    Done,
    Again,
}

use Did::{Again, Done};

/// Reads a whole page.
pub fn read(text: &str, way: Way) -> Read {
    let mut tree = Tree::new(text, way);
    tree.run();
    let nodes = tree.finish(0);
    Read {
        nodes,
        quirks: tree.quirks,
        doctype: tree.doctype,
    }
}

/// Reads a part of a page as it would be read inside an element named `name`.
pub fn read_inside(text: &str, name: &str, of: Of, way: Way) -> Vec<Node> {
    let mut tree = Tree::new(text, way);
    tree.within(name, of);
    let html = tree.stack[0];
    tree.run();
    tree.finish(html)
}

impl<'t> Tree<'t> {
    fn new(text: &'t str, way: Way) -> Self {
        let page = One {
            what: What::Page,
            parent: None,
            kids: Vec::new(),
        };
        Tree {
            tokens: Tokens::new(text),
            all: Vec::from([page]),
            stack: Vec::new(),
            marks: Vec::new(),
            mode: Mode::Initial,
            back: Mode::Initial,
            templates: Vec::new(),
            head: None,
            form: None,
            inside: None,
            frames: true,
            fostering: false,
            skip_line: false,
            scripts: way.scripts,
            limits: way.limits,
            quirks: Quirks::No,
            doctype: None,
        }
    }

    pub fn within(&mut self, name: &str, of: Of) {
        if of == Of::Html {
            let kind = match name {
                // No tag began it, and so none ends it.
                "title" | "textarea" => Kind::Named,
                "style" | "xmp" | "iframe" | "noembed" | "noframes" | "script" | "plaintext" => {
                    Kind::Plain
                }
                "noscript" if self.scripts => Kind::Plain,
                _ => Kind::Data,
            };
            self.tokens.kind = kind;
            self.tokens.ends = "\0";
        }
        let html = self.make("html", Of::Html, Attrs::new());
        self.put(html, 0, None);
        self.stack.push(html);
        self.inside = Some((Rc::from(name), of));
        if name == "template" {
            self.templates.push(Mode::InTemplate);
        }
        if name == "form" {
            // Another cannot begin in it.
            self.form = Some(0);
        }
        self.reset_mode();
    }

    pub fn run(&mut self) {
        loop {
            self.tokens.foreign =
                self.stack.len() > 1 && self.now().1 != Of::Html || self.is_foreign_inside();
            let mut token = self.tokens.next();
            if core::mem::take(&mut self.skip_line)
                && let Token::Words(words) = &mut token
                && words.starts_with('\n')
            {
                words.remove(0);
                if words.is_empty() {
                    continue;
                }
            }
            let over = token == Token::Over;
            self.take(token);
            if over || self.all.len() > self.limits.nodes {
                break;
            }
        }
        // Scripts look for a head and a body in every page.
        if self.inside.is_none() && self.all.len() > self.limits.nodes {
            self.stack.clear();
        }
    }

    fn is_foreign_inside(&self) -> bool {
        let own = self.inside.as_ref().is_some_and(|i| i.1 != Of::Html);
        own && self.stack.len() == 1
    }

    /// What was made under `top`, as others know it.
    pub fn finish(&mut self, top: usize) -> Vec<Node> {
        let kids = core::mem::take(&mut self.all[top].kids);
        let mut out = Vec::with_capacity(kids.len());
        for kid in kids {
            let what = core::mem::replace(&mut self.all[kid].what, What::Page);
            out.push(match what {
                What::Words(text) => Node::Text(text),
                What::Note(text) => Node::Element(Element {
                    key: 0,
                    tag: String::from(COMMENT),
                    attrs: Vec::from([(String::new(), text)]),
                    children: Vec::new(),
                }),
                What::Tag { name, attrs, .. } => Node::Element(Element {
                    key: 0,
                    tag: String::from(&*name),
                    attrs,
                    children: self.finish(kid),
                }),
                What::Page => continue,
            });
        }
        out
    }

    fn take(&mut self, token: Token) {
        let mut token = token;
        // Words are read apart from the room before them, where that counts.
        if let Token::Words(words) = &token
            && self.mode != Mode::InBody
            && self.mode != Mode::Text
        {
            let end = words.find(|c| !is_space(c)).unwrap_or(words.len());
            if end > 0 && end < words.len() {
                let (room, rest) = words.split_at(end);
                let (room, rest) = (String::from(room), String::from(rest));
                // In a table all of them go the same way.
                let whole = matches!(
                    self.mode,
                    Mode::InTable
                        | Mode::InTableBody
                        | Mode::InRow
                        | Mode::InCell
                        | Mode::InCaption
                ) || self.is_foreign(&Token::Words(rest.clone()));
                if !whole {
                    self.take(Token::Words(room));
                    token = Token::Words(rest);
                }
            }
        }
        // A token is read again in another way at most as often as there are ways.
        for _ in 0..200 {
            let did = match self.is_foreign(&token) {
                true => self.foreign(&mut token),
                false => self.by_mode(self.mode, &mut token),
            };
            if matches!(did, Done) {
                break;
            }
        }
    }

    // ----- What is open -----

    fn tag(&self, at: usize) -> (&str, Of) {
        match &self.all[at].what {
            What::Tag { name, of, .. } => (name, *of),
            _ => ("", Of::Html),
        }
    }

    /// The innermost open element, or what a part is read inside when nothing is.
    fn now(&self) -> (&str, Of) {
        self.stack.last().map_or(("", Of::Html), |&at| self.tag(at))
    }

    /// The same, but the outermost of a part counts as what that is inside.
    fn adjusted(&self) -> (&str, Of) {
        match &self.inside {
            Some((name, of)) if self.stack.len() == 1 => (name, *of),
            _ => self.now(),
        }
    }

    fn is_now(&self, names: &[&str]) -> bool {
        let (name, of) = self.now();
        of == Of::Html && names.contains(&name)
    }

    fn is_open(&self, name: &str) -> bool {
        self.stack
            .iter()
            .any(|&at| self.tag(at) == (name, Of::Html))
    }

    fn in_a_template(&self) -> bool {
        let inside = self.inside.as_ref();
        self.is_open("template") || inside.is_some_and(|i| &*i.0 == "template")
    }

    fn in_reach(&self, names: &[&str], reach: Reach) -> bool {
        for &at in self.stack.iter().rev() {
            let (name, of) = self.tag(at);
            if of == Of::Html && names.contains(&name) {
                return true;
            }
            if stops(name, of, reach) {
                return false;
            }
        }
        false
    }

    fn holds(&self, node: usize) -> bool {
        for &at in self.stack.iter().rev() {
            if at == node {
                return true;
            }
            let (name, of) = self.tag(at);
            if stops(name, of, Reach::Plain) {
                return false;
            }
        }
        false
    }

    fn pop_to(&mut self, names: &[&str]) {
        while let Some(at) = self.stack.pop() {
            let (name, of) = self.tag(at);
            if of == Of::Html && names.contains(&name) {
                break;
            }
        }
    }

    /// Ends what ends without saying so.
    fn end_implied(&mut self, but: &str) {
        const IMPLIED: &[&str] = &[
            "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt", "rtc",
        ];
        while self.is_now(IMPLIED) && self.now().0 != but {
            self.stack.pop();
        }
    }

    fn end_implied_all(&mut self) {
        const IMPLIED: &[&str] = &[
            "caption", "colgroup", "dd", "dt", "li", "optgroup", "option", "p", "rb", "rp", "rt",
            "rtc", "tbody", "td", "tfoot", "th", "thead", "tr",
        ];
        while self.is_now(IMPLIED) {
            self.stack.pop();
        }
    }

    fn close_p(&mut self) {
        if self.in_reach(&["p"], Reach::Button) {
            self.end_implied("p");
            self.pop_to(&["p"]);
        }
    }

    // ----- Making things and putting them in their place -----

    fn make(&mut self, name: &str, of: Of, attrs: Attrs) -> usize {
        self.all.push(One {
            what: What::Tag {
                name: Rc::from(name),
                of,
                attrs,
            },
            parent: None,
            kids: Vec::new(),
        });
        self.all.len() - 1
    }

    /// Puts `node` in `to`, before the kid at `before` or last.
    fn put(&mut self, node: usize, to: usize, before: Option<usize>) {
        self.all[node].parent = Some(to);
        let kids = &mut self.all[to].kids;
        match before {
            Some(at) if at <= kids.len() => kids.insert(at, node),
            _ => kids.push(node),
        }
    }

    fn take_out(&mut self, node: usize) {
        if let Some(parent) = self.all[node].parent.take() {
            self.all[parent].kids.retain(|&k| k != node);
        }
    }

    fn place_of(&self, node: usize) -> Option<usize> {
        let parent = self.all[node].parent?;
        self.all[parent].kids.iter().rposition(|&k| k == node)
    }

    /// Where something new goes: into `to` or what is open, but before a table that may not
    /// hold it.
    fn place(&self, to: Option<usize>) -> (usize, Option<usize>) {
        let to = to.unwrap_or(self.stack.last().copied().unwrap_or(0));
        let (name, of) = self.tag(to);
        let table = ["table", "tbody", "tfoot", "thead", "tr"].contains(&name);
        if !self.fostering || !table || of != Of::Html {
            return (to, None);
        }
        let last = |name: &str| {
            let is = |&at: &usize| self.tag(at) == (name, Of::Html);
            self.stack.iter().rposition(is)
        };
        match (last("template"), last("table")) {
            (Some(template), table) if table.is_none_or(|t| template > t) => {
                (self.stack[template], None)
            }
            (_, Some(table)) => {
                let node = self.stack[table];
                match (self.all[node].parent, self.place_of(node)) {
                    (Some(parent), Some(at)) => (parent, Some(at)),
                    _ => (self.stack[table.saturating_sub(1)], None),
                }
            }
            _ => (self.stack.first().copied().unwrap_or(0), None),
        }
    }

    fn insert(&mut self, name: &str, of: Of, attrs: Attrs) -> usize {
        let node = self.make(name, of, attrs);
        let (to, before) = self.place(None);
        self.put(node, to, before);
        if self.stack.len() < self.limits.depth {
            self.stack.push(node);
        } else if let Some(last) = self.stack.last_mut() {
            // Deeper than is followed: what comes stands beside it.
            let parent = self.all[*last].parent;
            if let Some(parent) = parent.filter(|_| to == *last) {
                self.all[to].kids.pop();
                self.all[parent].kids.push(node);
                self.all[node].parent = Some(parent);
                *last = node;
            }
        }
        node
    }

    fn html(&mut self, name: &str, attrs: Attrs) -> usize {
        self.insert(name, Of::Html, attrs)
    }

    /// One that never holds anything.
    fn void(&mut self, name: &str, attrs: Attrs) {
        let node = self.make(name, Of::Html, attrs);
        let (to, before) = self.place(None);
        self.put(node, to, before);
    }

    fn words(&mut self, words: &str) {
        let (to, before) = self.place(None);
        if to == 0 || words.is_empty() {
            return;
        }
        let at = before.unwrap_or(self.all[to].kids.len());
        let last = at.checked_sub(1).map(|n| self.all[to].kids[n]);
        if let Some(last) = last
            && let What::Words(old) = &mut self.all[last].what
        {
            old.push_str(words);
            return;
        }
        self.all.push(One {
            what: What::Words(String::from(words)),
            parent: None,
            kids: Vec::new(),
        });
        let node = self.all.len() - 1;
        self.put(node, to, before);
    }

    fn note(&mut self, text: &mut String, to: Option<usize>) {
        self.all.push(One {
            what: What::Note(core::mem::take(text)),
            parent: None,
            kids: Vec::new(),
        });
        let node = self.all.len() - 1;
        let (to, before) = match to {
            Some(to) => (to, None),
            None => self.place(None),
        };
        self.put(node, to, before);
    }

    /// An element with nothing but words in it.
    fn whole_words(&mut self, name: &str, attrs: Attrs, kind: Kind) {
        self.html(name, attrs);
        self.tokens.kind = kind;
        self.tokens.ends = ended_by(name);
        self.back = self.mode;
        self.mode = Mode::Text;
    }

    // ----- What marks words -----

    fn mark(&mut self, node: usize) {
        let What::Tag { name, attrs, .. } = &self.all[node].what else {
            return;
        };
        let (name, attrs) = (name.clone(), attrs.clone());
        // Of more than three that are the same the first is forgotten.
        let mut same = Vec::new();
        for (n, mark) in self.marks.iter().enumerate().rev() {
            match mark {
                Mark::Wall => break,
                Mark::Tag(_, own, said) => {
                    let all = said.len() == attrs.len() && said.iter().all(|a| attrs.contains(a));
                    if *own == name && all {
                        same.push(n);
                    }
                }
            }
        }
        if same.len() >= 3 {
            self.marks.remove(same[same.len() - 1]);
        }
        self.marks.push(Mark::Tag(node, name, attrs));
    }

    fn unmark_to_wall(&mut self) {
        while let Some(mark) = self.marks.pop() {
            if matches!(mark, Mark::Wall) {
                break;
            }
        }
    }

    /// Begins again what marked words and was ended by something else.
    fn mark_again(&mut self) {
        let is_shut = |tree: &Self, mark: &Mark| match mark {
            Mark::Wall => true,
            Mark::Tag(node, ..) => tree.stack.contains(node),
        };
        let mut from = self.marks.len();
        while from > 0 && !is_shut(self, &self.marks[from - 1]) {
            from -= 1;
        }
        for n in from..self.marks.len() {
            let Mark::Tag(_, name, attrs) = self.marks[n].clone() else {
                continue;
            };
            let node = self.html(&name, attrs.clone());
            self.marks[n] = Mark::Tag(node, name, attrs);
        }
    }

    fn marked(&self, name: &str) -> Option<usize> {
        for mark in self.marks.iter().rev() {
            match mark {
                Mark::Wall => return None,
                Mark::Tag(node, own, _) if &**own == name => return Some(*node),
                Mark::Tag(..) => {}
            }
        }
        None
    }

    fn mark_place(&self, node: usize) -> Option<usize> {
        let is = |m: &Mark| matches!(m, Mark::Tag(own, ..) if *own == node);
        self.marks.iter().rposition(is)
    }

    /// Ends a mark that others have been begun in, or that blocks stand in: each keeps what
    /// was in it ("the adoption agency").
    fn unmark(&mut self, name: &str) {
        if let Some(&last) = self.stack.last()
            && self.tag(last) == (name, Of::Html)
            && self.mark_place(last).is_none()
        {
            self.stack.pop();
            return;
        }
        for _ in 0..8 {
            let Some(mark) = self.marked(name) else {
                self.end_other(name);
                return;
            };
            let place = |tree: &Self, node: usize| tree.stack.iter().rposition(|&n| n == node);
            let Some(at) = place(self, mark) else {
                self.forget(mark);
                return;
            };
            if !self.holds(mark) {
                return;
            }
            // The first block in it.
            let block = self.stack[at + 1..].iter().position(|&n| {
                let (name, of) = self.tag(n);
                is_special(name, of)
            });
            let Some(block) = block.map(|b| b + at + 1) else {
                self.stack.truncate(at);
                self.forget(mark);
                return;
            };
            let block_node = self.stack[block];
            let above = self.stack[at - 1];
            let mut shelf = self.mark_place(mark).unwrap_or(0);
            let mut last = block_node;
            let mut node_at = block;
            let mut count = 0;
            loop {
                count += 1;
                node_at -= 1;
                let node = self.stack[node_at];
                if node == mark {
                    break;
                }
                let listed = self.mark_place(node);
                if count > 3
                    && let Some(n) = listed
                {
                    self.marks.remove(n);
                    if n < shelf {
                        shelf -= 1;
                    }
                    self.stack.remove(node_at);
                    continue;
                }
                let Some(n) = listed else {
                    self.stack.remove(node_at);
                    continue;
                };
                let Mark::Tag(_, own, attrs) = self.marks[n].clone() else {
                    break;
                };
                let new = self.make(&own, Of::Html, attrs.clone());
                self.marks[n] = Mark::Tag(new, own, attrs);
                self.stack[node_at] = new;
                if last == block_node {
                    shelf = n + 1;
                }
                self.take_out(last);
                self.put(last, new, None);
                last = new;
            }
            self.take_out(last);
            let foster = core::mem::replace(&mut self.fostering, true);
            let (to, before) = self.place(Some(above));
            self.fostering = foster;
            self.put(last, to, before);
            let (own, attrs) = match self.mark_place(mark).map(|n| &self.marks[n]) {
                Some(Mark::Tag(_, own, attrs)) => (own.clone(), attrs.clone()),
                _ => return,
            };
            let new = self.make(&own, Of::Html, attrs.clone());
            let kids = core::mem::take(&mut self.all[block_node].kids);
            for &kid in &kids {
                self.all[kid].parent = Some(new);
            }
            self.all[new].kids = kids;
            self.put(new, block_node, None);
            if let Some(n) = self.mark_place(mark) {
                self.marks.remove(n);
                if n < shelf {
                    shelf -= 1;
                }
            }
            let shelf = shelf.min(self.marks.len());
            self.marks.insert(shelf, Mark::Tag(new, own, attrs));
            self.stack.retain(|&n| n != mark);
            if let Some(block) = place(self, block_node) {
                self.stack.insert(block + 1, new);
            }
        }
    }

    fn forget(&mut self, node: usize) {
        if let Some(n) = self.mark_place(node) {
            self.marks.remove(n);
        }
    }

    /// An end tag that nothing more is said of.
    fn end_other(&mut self, name: &str) {
        for n in (0..self.stack.len()).rev() {
            let (own, of) = self.tag(self.stack[n]);
            if own == name && of == Of::Html {
                self.end_implied(name);
                self.stack
                    .truncate(n.min(self.stack.len()).max(usize::from(n == 0)));
                return;
            }
            if is_special(own, of) {
                return;
            }
        }
    }

    // ----- The modes -----

    /// The mode that what is open asks for.
    fn reset_mode(&mut self) {
        for n in (0..self.stack.len()).rev() {
            let last = n == 0;
            let (name, of) = match &self.inside {
                Some((name, of)) if last => (&**name, *of),
                _ => self.tag(self.stack[n]),
            };
            if of != Of::Html {
                if last {
                    break;
                }
                continue;
            }
            self.mode = match name {
                "td" | "th" if !last => Mode::InCell,
                "tr" => Mode::InRow,
                "tbody" | "thead" | "tfoot" => Mode::InTableBody,
                "caption" => Mode::InCaption,
                "colgroup" => Mode::InColumns,
                "table" => Mode::InTable,
                "template" => self.templates.last().copied().unwrap_or(Mode::InBody),
                "head" if !last => Mode::InHead,
                "body" => Mode::InBody,
                "frameset" => Mode::InFrameset,
                "html" if self.head.is_none() => Mode::BeforeHead,
                "html" => Mode::AfterHead,
                _ if last => Mode::InBody,
                _ => continue,
            };
            return;
        }
        self.mode = Mode::InBody;
    }

    fn by_mode(&mut self, mode: Mode, token: &mut Token) -> Did {
        match mode {
            Mode::Initial => self.initial(token),
            Mode::BeforeHtml => self.before_html(token),
            Mode::BeforeHead => self.before_head(token),
            Mode::InHead => self.in_head(token),
            Mode::InHeadNoscript => self.in_head_noscript(token),
            Mode::AfterHead => self.after_head(token),
            Mode::InBody => self.in_body(token),
            Mode::Text => self.in_text(token),
            Mode::InTable => self.in_table(token),
            Mode::InCaption => self.in_caption(token),
            Mode::InColumns => self.in_columns(token),
            Mode::InTableBody => self.in_table_body(token),
            Mode::InRow => self.in_row(token),
            Mode::InCell => self.in_cell(token),
            Mode::InTemplate => self.in_template(token),
            Mode::AfterBody => self.after_body(token),
            Mode::InFrameset => self.in_frameset(token),
            Mode::AfterFrameset => self.after_frameset(token),
            Mode::AfterAfterBody => self.after_after_body(token),
            Mode::AfterAfterFrameset => self.after_after_frameset(token),
        }
    }

    fn go(&mut self, mode: Mode) -> Did {
        self.mode = mode;
        Again
    }

    fn initial(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(w) if w.chars().all(is_space) => Done,
            Token::Comment(text) => {
                self.note(text, Some(0));
                Done
            }
            Token::Doctype {
                name,
                public,
                system,
                broken,
            } => {
                self.quirks = quirks(name, public.as_deref(), system.as_deref(), *broken);
                self.doctype = Some(Doctype {
                    name: core::mem::take(name),
                    public: public.take().unwrap_or_default(),
                    system: system.take().unwrap_or_default(),
                });
                self.mode = Mode::BeforeHtml;
                Done
            }
            _ => {
                self.quirks = Quirks::Yes;
                self.go(Mode::BeforeHtml)
            }
        }
    }

    fn before_html(&mut self, token: &mut Token) -> Did {
        let attrs = match token {
            Token::Doctype { .. } => return Done,
            Token::Comment(text) => {
                self.note(text, Some(0));
                return Done;
            }
            Token::Words(w) if w.chars().all(is_space) => return Done,
            Token::Start { name, attrs, .. } if name == "html" => Some(core::mem::take(attrs)),
            Token::End(name) if !matches!(&**name, "head" | "body" | "html" | "br") => return Done,
            _ => None,
        };
        let said = attrs.is_some();
        let html = self.make("html", Of::Html, attrs.unwrap_or_default());
        self.put(html, 0, None);
        self.stack.push(html);
        self.mode = Mode::BeforeHead;
        if said { Done } else { Again }
    }

    fn before_head(&mut self, token: &mut Token) -> Did {
        let attrs = match token {
            Token::Words(w) if w.chars().all(is_space) => return Done,
            Token::Comment(text) => {
                self.note(text, None);
                return Done;
            }
            Token::Doctype { .. } => return Done,
            Token::Start { name, .. } if name == "html" => return self.in_body(token),
            Token::Start { name, attrs, .. } if name == "head" => Some(core::mem::take(attrs)),
            Token::End(name) if !matches!(&**name, "head" | "body" | "html" | "br") => return Done,
            _ => None,
        };
        let said = attrs.is_some();
        self.head = Some(self.html("head", attrs.unwrap_or_default()));
        self.mode = Mode::InHead;
        if said { Done } else { Again }
    }

    fn in_head(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(w) if w.chars().all(is_space) => {
                self.words(w);
                return Done;
            }
            Token::Comment(text) => {
                self.note(text, None);
                return Done;
            }
            Token::Doctype { .. } => return Done,
            Token::Start { name, attrs, .. } => match &**name {
                "html" => return self.in_body(token),
                "base" | "basefont" | "bgsound" | "link" | "meta" => {
                    self.void(name, core::mem::take(attrs));
                    return Done;
                }
                "title" => {
                    self.whole_words("title", core::mem::take(attrs), Kind::Named);
                    return Done;
                }
                "noframes" | "style" => {
                    self.whole_words(name, core::mem::take(attrs), Kind::Raw);
                    return Done;
                }
                "noscript" if self.scripts => {
                    self.whole_words(name, core::mem::take(attrs), Kind::Raw);
                    return Done;
                }
                "noscript" => {
                    self.html(name, core::mem::take(attrs));
                    self.mode = Mode::InHeadNoscript;
                    return Done;
                }
                "script" => {
                    self.whole_words(name, core::mem::take(attrs), Kind::Script);
                    return Done;
                }
                "template" => {
                    self.html(name, core::mem::take(attrs));
                    self.marks.push(Mark::Wall);
                    self.mode = Mode::InTemplate;
                    self.templates.push(Mode::InTemplate);
                    return Done;
                }
                "head" => return Done,
                _ => {}
            },
            Token::End(name) => match &**name {
                "head" => {
                    self.stack.pop();
                    self.mode = Mode::AfterHead;
                    return Done;
                }
                "template" => {
                    self.end_template();
                    return Done;
                }
                "body" | "html" | "br" => {}
                _ => return Done,
            },
            _ => {}
        }
        self.stack.pop();
        self.go(Mode::AfterHead)
    }

    fn end_template(&mut self) {
        if !self.is_open("template") {
            return;
        }
        self.end_implied_all();
        self.pop_to(&["template"]);
        self.unmark_to_wall();
        self.templates.pop();
        self.reset_mode();
    }

    fn in_head_noscript(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Doctype { .. } => return Done,
            Token::Words(w) if w.chars().all(is_space) => return self.in_head(token),
            Token::Comment(_) => return self.in_head(token),
            Token::Start { name, .. } => match &**name {
                "html" => return self.in_body(token),
                "basefont" | "bgsound" | "link" | "meta" | "noframes" | "style" => {
                    return self.in_head(token);
                }
                "head" | "noscript" => return Done,
                _ => {}
            },
            Token::End(name) if name == "noscript" => {
                self.stack.pop();
                self.mode = Mode::InHead;
                return Done;
            }
            Token::End(name) if name != "br" => return Done,
            _ => {}
        }
        self.stack.pop();
        self.go(Mode::InHead)
    }

    fn after_head(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(w) if w.chars().all(is_space) => {
                self.words(w);
                return Done;
            }
            Token::Comment(text) => {
                self.note(text, None);
                return Done;
            }
            Token::Doctype { .. } => return Done,
            Token::Start { name, attrs, .. } => match &**name {
                "html" => return self.in_body(token),
                "body" => {
                    self.html("body", core::mem::take(attrs));
                    self.frames = false;
                    self.mode = Mode::InBody;
                    return Done;
                }
                "frameset" => {
                    self.html("frameset", core::mem::take(attrs));
                    self.mode = Mode::InFrameset;
                    return Done;
                }
                "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script"
                | "style" | "template" | "title" => {
                    let Some(head) = self.head else {
                        return Done;
                    };
                    self.stack.push(head);
                    self.in_head(token);
                    self.stack.retain(|&n| n != head);
                    return Done;
                }
                "head" => return Done,
                _ => {}
            },
            Token::End(name) if name == "template" => return self.in_head(token),
            Token::End(name) if !matches!(&**name, "body" | "html" | "br") => return Done,
            _ => {}
        }
        self.html("body", Attrs::new());
        self.go(Mode::InBody)
    }

    /// Whether it is, and stays, a part of a page inside a `<select>`.
    fn is_inside_select(&self) -> bool {
        self.inside.as_ref().is_some_and(|i| &*i.0 == "select")
    }

    #[inline(never)]
    fn in_body(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(words) => {
                if words.contains('\0') {
                    words.retain(|c| c != '\0');
                }
                if words.is_empty() {
                    return Done;
                }
                self.mark_again();
                self.words(words);
                if words.contains(|c| !is_space(c)) {
                    self.frames = false;
                }
                Done
            }
            Token::Comment(text) => {
                self.note(text, None);
                Done
            }
            Token::Doctype { .. } => Done,
            Token::Over => {
                if self.templates.is_empty() {
                    return Done;
                }
                self.in_template(token)
            }
            Token::Start { .. } => self.start_in_body(token),
            Token::End(name) => {
                let name = core::mem::take(name);
                self.end_in_body(&name, token)
            }
        }
    }

    #[inline(never)]
    fn start_in_body(&mut self, token: &mut Token) -> Did {
        let Token::Start {
            name,
            attrs,
            closed,
        } = token
        else {
            return Done;
        };
        let closed = *closed;
        match &**name {
            "html" => {
                if !self.is_open("template")
                    && let Some(&html) = self.stack.first()
                {
                    self.add_attrs(html, core::mem::take(attrs));
                }
            }
            "template" => {
                self.frames = false;
                return self.in_head(token);
            }
            "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script" | "style"
            | "title" => return self.in_head(token),
            "body" => {
                let body = self.stack.get(1).copied();
                let body = body.filter(|&b| self.tag(b) == ("body", Of::Html));
                if let Some(body) = body.filter(|_| !self.is_open("template")) {
                    self.frames = false;
                    self.add_attrs(body, core::mem::take(attrs));
                }
            }
            "frameset" => {
                let body = self.stack.get(1).copied();
                let body = body.filter(|&b| self.tag(b) == ("body", Of::Html));
                if let Some(body) = body.filter(|_| self.frames) {
                    self.take_out(body);
                    self.stack.truncate(1);
                    self.html("frameset", core::mem::take(attrs));
                    self.mode = Mode::InFrameset;
                }
            }
            n if BLOCKS.contains(&n) => {
                self.close_p();
                self.html(name, core::mem::take(attrs));
            }
            n if HEADINGS.contains(&n) => {
                self.close_p();
                if self.is_now(HEADINGS) {
                    self.stack.pop();
                }
                self.html(name, core::mem::take(attrs));
            }
            "pre" | "listing" => {
                self.close_p();
                self.html(name, core::mem::take(attrs));
                self.skip_line = true;
                self.frames = false;
            }
            "form" => {
                let template = self.in_a_template();
                if self.form.is_some() && !template {
                    return Done;
                }
                self.close_p();
                let form = self.html(name, core::mem::take(attrs));
                if !template {
                    self.form = Some(form);
                }
            }
            "li" | "dd" | "dt" => {
                self.frames = false;
                let ends: &[&str] = if name == "li" { &["li"] } else { &["dd", "dt"] };
                for n in (0..self.stack.len()).rev() {
                    let (own, of) = self.tag(self.stack[n]);
                    if of == Of::Html && ends.contains(&own) {
                        let own = Rc::<str>::from(own);
                        self.end_implied(&own);
                        self.pop_to(&[&own]);
                        break;
                    }
                    if is_special(own, of) && !["address", "div", "p"].contains(&own) {
                        break;
                    }
                }
                self.close_p();
                self.html(name, core::mem::take(attrs));
            }
            "plaintext" => {
                self.close_p();
                self.html(name, core::mem::take(attrs));
                self.tokens.kind = Kind::Plain;
            }
            "button" => {
                if self.in_reach(&["button"], Reach::Plain) {
                    self.end_implied("");
                    self.pop_to(&["button"]);
                }
                self.mark_again();
                self.html(name, core::mem::take(attrs));
                self.frames = false;
            }
            "a" => {
                if let Some(old) = self.marked("a") {
                    self.unmark("a");
                    self.forget(old);
                    self.stack.retain(|&n| n != old);
                }
                self.mark_again();
                let node = self.html(name, core::mem::take(attrs));
                self.mark(node);
            }
            "nobr" => {
                self.mark_again();
                if self.in_reach(&["nobr"], Reach::Plain) {
                    self.unmark("nobr");
                    self.mark_again();
                }
                let node = self.html(name, core::mem::take(attrs));
                self.mark(node);
            }
            n if MARKS.contains(&n) => {
                self.mark_again();
                let node = self.html(name, core::mem::take(attrs));
                self.mark(node);
            }
            "applet" | "marquee" | "object" => {
                self.mark_again();
                self.html(name, core::mem::take(attrs));
                self.marks.push(Mark::Wall);
                self.frames = false;
            }
            "table" => {
                if self.quirks != Quirks::Yes {
                    self.close_p();
                }
                self.html(name, core::mem::take(attrs));
                self.frames = false;
                self.mode = Mode::InTable;
            }
            "area" | "br" | "embed" | "img" | "keygen" | "wbr" => {
                self.mark_again();
                self.void(name, core::mem::take(attrs));
                self.frames = false;
            }
            "input" => {
                if self.is_inside_select() {
                    return Done;
                }
                if self.in_reach(&["select"], Reach::Plain) {
                    self.pop_to(&["select"]);
                }
                self.mark_again();
                let kind = attrs.iter().find(|a| a.0 == "type");
                if kind.is_none_or(|a| !a.1.eq_ignore_ascii_case("hidden")) {
                    self.frames = false;
                }
                self.void(name, core::mem::take(attrs));
            }
            "param" | "source" | "track" => self.void(name, core::mem::take(attrs)),
            "hr" => {
                self.close_p();
                if self.in_reach(&["select"], Reach::Plain) {
                    self.end_implied("");
                }
                self.void(name, core::mem::take(attrs));
                self.frames = false;
            }
            "image" => {
                *name = String::from("img");
                return Again;
            }
            "textarea" => {
                self.whole_words(name, core::mem::take(attrs), Kind::Named);
                self.skip_line = true;
                self.frames = false;
            }
            "xmp" => {
                self.close_p();
                self.mark_again();
                self.frames = false;
                self.whole_words(name, core::mem::take(attrs), Kind::Raw);
            }
            "iframe" => {
                self.frames = false;
                self.whole_words(name, core::mem::take(attrs), Kind::Raw);
            }
            "noembed" => self.whole_words(name, core::mem::take(attrs), Kind::Raw),
            "noscript" if self.scripts => {
                self.whole_words(name, core::mem::take(attrs), Kind::Raw);
            }
            "select" => {
                if self.is_inside_select() {
                    return Done;
                }
                if self.in_reach(&["select"], Reach::Plain) {
                    self.pop_to(&["select"]);
                    return Done;
                }
                self.mark_again();
                self.html(name, core::mem::take(attrs));
                self.frames = false;
            }
            "option" | "optgroup" => {
                if self.in_reach(&["select"], Reach::Plain) {
                    let but = if name == "option" { "optgroup" } else { "" };
                    self.end_implied(but);
                } else if self.is_now(&["option"]) {
                    self.stack.pop();
                }
                self.mark_again();
                self.html(name, core::mem::take(attrs));
            }
            "rb" | "rtc" | "rp" | "rt" => {
                if self.in_reach(&["ruby"], Reach::Plain) {
                    let but = if matches!(&**name, "rp" | "rt") {
                        "rtc"
                    } else {
                        ""
                    };
                    self.end_implied(but);
                }
                self.html(name, core::mem::take(attrs));
            }
            "math" | "svg" => {
                self.mark_again();
                let of = if name == "svg" { Of::Svg } else { Of::Math };
                self.insert(name, of, core::mem::take(attrs));
                if closed {
                    self.stack.pop();
                }
            }
            "caption" | "col" | "colgroup" | "frame" | "head" | "tbody" | "td" | "tfoot" | "th"
            | "thead" | "tr" => {}
            _ => {
                self.mark_again();
                self.html(name, core::mem::take(attrs));
            }
        }
        Done
    }

    fn add_attrs(&mut self, node: usize, more: Attrs) {
        if let What::Tag { attrs, .. } = &mut self.all[node].what {
            for (name, value) in more {
                if !attrs.iter().any(|(own, _)| *own == name) {
                    attrs.push((name, value));
                }
            }
        }
    }

    #[inline(never)]
    fn end_in_body(&mut self, name: &str, token: &mut Token) -> Did {
        match name {
            "template" => self.end_template(),
            "body" | "html" => {
                if !self.in_reach(&["body"], Reach::Plain) {
                    return Done;
                }
                self.mode = Mode::AfterBody;
                if name == "html" {
                    *token = Token::End(String::from(name));
                    return Again;
                }
            }
            "p" => {
                if !self.in_reach(&["p"], Reach::Button) {
                    self.html("p", Attrs::new());
                }
                self.end_implied("p");
                self.pop_to(&["p"]);
            }
            n if BLOCKS.contains(&n) || matches!(n, "button" | "listing" | "pre" | "select") => {
                if self.in_reach(&[name], Reach::Plain) {
                    self.end_implied("");
                    self.pop_to(&[name]);
                }
            }
            "form" => {
                if self.in_a_template() {
                    if self.in_reach(&["form"], Reach::Plain) {
                        self.end_implied("");
                        self.pop_to(&["form"]);
                    }
                    return Done;
                }
                let form = self.form.take();
                if let Some(form) = form.filter(|&f| self.holds(f)) {
                    self.end_implied("");
                    self.stack.retain(|&n| n != form);
                }
            }
            "li" => {
                if self.in_reach(&["li"], Reach::Item) {
                    self.end_implied("li");
                    self.pop_to(&["li"]);
                }
            }
            "dd" | "dt" => {
                if self.in_reach(&[name], Reach::Plain) {
                    self.end_implied(name);
                    self.pop_to(&[name]);
                }
            }
            n if HEADINGS.contains(&n) => {
                if self.in_reach(HEADINGS, Reach::Plain) {
                    self.end_implied("");
                    self.pop_to(HEADINGS);
                }
            }
            n if MARKS.contains(&n) => self.unmark(name),
            "applet" | "marquee" | "object" => {
                if self.in_reach(&[name], Reach::Plain) {
                    self.end_implied("");
                    self.pop_to(&[name]);
                    self.unmark_to_wall();
                }
            }
            "br" => {
                self.mark_again();
                self.void("br", Attrs::new());
                self.frames = false;
            }
            _ => self.end_other(name),
        }
        Done
    }

    fn in_text(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(words) => {
                self.words(words);
                Done
            }
            Token::Over => {
                self.stack.pop();
                self.go(self.back)
            }
            _ => {
                self.stack.pop();
                self.mode = self.back;
                Done
            }
        }
    }

    /// Ends all in the table that is open but the table itself, or what is said.
    fn back_to(&mut self, names: &[&str]) {
        while !self.is_now(names) && !self.is_now(&["template", "html"]) && self.stack.len() > 1 {
            self.stack.pop();
        }
    }

    fn fostered(&mut self, token: &mut Token) -> Did {
        self.fostering = true;
        let did = self.in_body(token);
        self.fostering = false;
        did
    }

    fn in_table(&mut self, token: &mut Token) -> Did {
        const TABLE: &[&str] = &["table"];
        match token {
            Token::Words(words) => {
                if !self.is_now(&["table", "tbody", "template", "tfoot", "thead", "tr"]) {
                    return self.fostered(token);
                }
                words.retain(|c| c != '\0');
                if words.chars().all(is_space) {
                    self.words(words);
                    return Done;
                }
                return self.fostered(token);
            }
            Token::Comment(text) => self.note(text, None),
            Token::Doctype { .. } => {}
            Token::Start { name, attrs, .. } => match &**name {
                "caption" => {
                    self.back_to(TABLE);
                    self.marks.push(Mark::Wall);
                    self.html("caption", core::mem::take(attrs));
                    self.mode = Mode::InCaption;
                }
                "colgroup" => {
                    self.back_to(TABLE);
                    self.html("colgroup", core::mem::take(attrs));
                    self.mode = Mode::InColumns;
                }
                "col" => {
                    self.back_to(TABLE);
                    self.html("colgroup", Attrs::new());
                    return self.go(Mode::InColumns);
                }
                "tbody" | "tfoot" | "thead" => {
                    self.back_to(TABLE);
                    self.html(name, core::mem::take(attrs));
                    self.mode = Mode::InTableBody;
                }
                "td" | "th" | "tr" => {
                    self.back_to(TABLE);
                    self.html("tbody", Attrs::new());
                    return self.go(Mode::InTableBody);
                }
                "table" => {
                    if self.in_reach(TABLE, Reach::Table) {
                        self.pop_to(TABLE);
                        self.reset_mode();
                        return Again;
                    }
                }
                "style" | "script" | "template" => return self.in_head(token),
                "input" => {
                    let kind = attrs.iter().find(|a| a.0 == "type");
                    if kind.is_none_or(|a| !a.1.eq_ignore_ascii_case("hidden")) {
                        return self.fostered(token);
                    }
                    self.void("input", core::mem::take(attrs));
                }
                "form" => {
                    let template = self.in_a_template();
                    if self.form.is_none() || template {
                        let form = self.html("form", core::mem::take(attrs));
                        self.stack.pop();
                        if !template {
                            self.form = Some(form);
                        }
                    }
                }
                _ => return self.fostered(token),
            },
            Token::End(name) => match &**name {
                "table" => {
                    if self.in_reach(TABLE, Reach::Table) {
                        self.pop_to(TABLE);
                        self.reset_mode();
                    }
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot"
                | "th" | "thead" | "tr" => {}
                "template" => self.end_template(),
                _ => return self.fostered(token),
            },
            Token::Over => return self.in_body(token),
        }
        Done
    }

    fn in_caption(&mut self, token: &mut Token) -> Did {
        let (ends, again) = match token {
            Token::End(name) => match &**name {
                "caption" => (true, false),
                "table" => (true, true),
                "body" | "col" | "colgroup" | "html" | "tbody" | "td" | "tfoot" | "th"
                | "thead" | "tr" => return Done,
                _ => (false, false),
            },
            Token::Start { name, .. } => {
                let ends = matches!(
                    &**name,
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                );
                (ends, ends)
            }
            _ => (false, false),
        };
        if !ends {
            return self.in_body(token);
        }
        if !self.in_reach(&["caption"], Reach::Table) {
            return Done;
        }
        self.end_implied("");
        self.pop_to(&["caption"]);
        self.unmark_to_wall();
        self.mode = Mode::InTable;
        if again { Again } else { Done }
    }

    fn in_columns(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(w) if w.chars().all(is_space) => {
                self.words(w);
                return Done;
            }
            Token::Comment(text) => {
                self.note(text, None);
                return Done;
            }
            Token::Doctype { .. } => return Done,
            Token::Start { name, attrs, .. } => match &**name {
                "html" => return self.in_body(token),
                "col" => {
                    self.void("col", core::mem::take(attrs));
                    return Done;
                }
                "template" => return self.in_head(token),
                _ => {}
            },
            Token::End(name) => match &**name {
                "colgroup" => {
                    if self.is_now(&["colgroup"]) {
                        self.stack.pop();
                        self.mode = Mode::InTable;
                    }
                    return Done;
                }
                "col" => return Done,
                "template" => return self.in_head(token),
                _ => {}
            },
            Token::Over => return self.in_body(token),
            Token::Words(_) => {}
        }
        if !self.is_now(&["colgroup"]) {
            return Done;
        }
        self.stack.pop();
        self.go(Mode::InTable)
    }

    fn in_table_body(&mut self, token: &mut Token) -> Did {
        const PARTS: &[&str] = &["tbody", "tfoot", "thead"];
        match token {
            Token::Start { name, attrs, .. } => match &**name {
                "tr" => {
                    self.back_to(PARTS);
                    self.html("tr", core::mem::take(attrs));
                    self.mode = Mode::InRow;
                    return Done;
                }
                "th" | "td" => {
                    self.back_to(PARTS);
                    self.html("tr", Attrs::new());
                    return self.go(Mode::InRow);
                }
                "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" => {
                    if !self.in_reach(PARTS, Reach::Table) {
                        return Done;
                    }
                    self.back_to(PARTS);
                    self.stack.pop();
                    return self.go(Mode::InTable);
                }
                _ => {}
            },
            Token::End(name) => match &**name {
                "tbody" | "tfoot" | "thead" => {
                    if self.in_reach(&[name], Reach::Table) {
                        self.back_to(PARTS);
                        self.stack.pop();
                        self.mode = Mode::InTable;
                    }
                    return Done;
                }
                "table" => {
                    if !self.in_reach(PARTS, Reach::Table) {
                        return Done;
                    }
                    self.back_to(PARTS);
                    self.stack.pop();
                    return self.go(Mode::InTable);
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" | "tr" => {
                    return Done;
                }
                _ => {}
            },
            _ => {}
        }
        self.in_table(token)
    }

    fn in_row(&mut self, token: &mut Token) -> Did {
        const ROW: &[&str] = &["tr"];
        let ends = match token {
            Token::Start { name, attrs, .. } => match &**name {
                "th" | "td" => {
                    self.back_to(ROW);
                    self.html(name, core::mem::take(attrs));
                    self.mode = Mode::InCell;
                    self.marks.push(Mark::Wall);
                    return Done;
                }
                "caption" | "col" | "colgroup" | "tbody" | "tfoot" | "thead" | "tr" => true,
                _ => false,
            },
            Token::End(name) => match &**name {
                "tr" => {
                    if self.in_reach(ROW, Reach::Table) {
                        self.back_to(ROW);
                        self.stack.pop();
                        self.mode = Mode::InTableBody;
                    }
                    return Done;
                }
                "table" => true,
                "tbody" | "tfoot" | "thead" => {
                    if !self.in_reach(&[name], Reach::Table) {
                        return Done;
                    }
                    true
                }
                "body" | "caption" | "col" | "colgroup" | "html" | "td" | "th" => return Done,
                _ => false,
            },
            _ => false,
        };
        if !ends {
            return self.in_table(token);
        }
        if !self.in_reach(ROW, Reach::Table) {
            return Done;
        }
        self.back_to(ROW);
        self.stack.pop();
        self.go(Mode::InTableBody)
    }

    fn end_cell(&mut self) {
        self.end_implied("");
        self.pop_to(&["td", "th"]);
        self.unmark_to_wall();
        self.mode = Mode::InRow;
    }

    fn in_cell(&mut self, token: &mut Token) -> Did {
        match token {
            Token::End(name) => match &**name {
                "td" | "th" => {
                    if self.in_reach(&[name], Reach::Table) {
                        self.end_implied("");
                        self.pop_to(&[name]);
                        self.unmark_to_wall();
                        self.mode = Mode::InRow;
                    }
                    return Done;
                }
                "body" | "caption" | "col" | "colgroup" | "html" => return Done,
                "table" | "tbody" | "tfoot" | "thead" | "tr" => {
                    if !self.in_reach(&[name], Reach::Table) {
                        return Done;
                    }
                    self.end_cell();
                    return Again;
                }
                _ => {}
            },
            Token::Start { name, .. }
                if matches!(
                    &**name,
                    "caption"
                        | "col"
                        | "colgroup"
                        | "tbody"
                        | "td"
                        | "tfoot"
                        | "th"
                        | "thead"
                        | "tr"
                ) =>
            {
                if !self.in_reach(&["td", "th"], Reach::Table) {
                    return Done;
                }
                self.end_cell();
                return Again;
            }
            _ => {}
        }
        self.in_body(token)
    }

    fn in_template(&mut self, token: &mut Token) -> Did {
        let mode = match token {
            Token::Words(_) | Token::Comment(_) | Token::Doctype { .. } => {
                let frames = self.frames;
                let did = self.in_body(token);
                self.frames = frames;
                return did;
            }
            Token::Start { name, .. } => match &**name {
                "base" | "basefont" | "bgsound" | "link" | "meta" | "noframes" | "script"
                | "style" | "template" | "title" => return self.in_head(token),
                "caption" | "colgroup" | "tbody" | "tfoot" | "thead" => Mode::InTable,
                "col" => Mode::InColumns,
                "tr" => Mode::InTableBody,
                "td" | "th" => Mode::InRow,
                _ => Mode::InBody,
            },
            Token::End(name) => {
                if name == "template" {
                    self.end_template();
                }
                return Done;
            }
            Token::Over => {
                if !self.is_open("template") {
                    return Done;
                }
                self.pop_to(&["template"]);
                self.unmark_to_wall();
                self.templates.pop();
                self.reset_mode();
                return Again;
            }
        };
        self.templates.pop();
        self.templates.push(mode);
        self.go(mode)
    }

    fn after_body(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(w) if w.chars().all(is_space) => return self.in_body(token),
            Token::Comment(text) => {
                let html = self.stack.first().copied();
                self.note(text, html);
                return Done;
            }
            Token::Doctype { .. } | Token::Over => return Done,
            Token::Start { name, .. } if name == "html" => return self.in_body(token),
            Token::End(name) if name == "html" => {
                if self.inside.is_none() {
                    self.mode = Mode::AfterAfterBody;
                }
                return Done;
            }
            _ => {}
        }
        self.go(Mode::InBody)
    }

    fn only_room(&mut self, words: &mut String) {
        words.retain(is_space);
        self.words(words);
    }

    fn in_frameset(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(words) => self.only_room(words),
            Token::Comment(text) => self.note(text, None),
            Token::Start { name, attrs, .. } => match &**name {
                "html" => return self.in_body(token),
                "frameset" => {
                    self.html("frameset", core::mem::take(attrs));
                }
                "frame" => self.void("frame", core::mem::take(attrs)),
                "noframes" => return self.in_head(token),
                _ => {}
            },
            Token::End(name) if name == "frameset" && self.stack.len() > 1 => {
                self.stack.pop();
                if self.inside.is_none() && !self.is_now(&["frameset"]) {
                    self.mode = Mode::AfterFrameset;
                }
            }
            _ => {}
        }
        Done
    }

    fn after_frameset(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(words) => self.only_room(words),
            Token::Comment(text) => self.note(text, None),
            Token::Start { name, .. } if name == "html" => return self.in_body(token),
            Token::Start { name, .. } if name == "noframes" => return self.in_head(token),
            Token::End(name) if name == "html" => self.mode = Mode::AfterAfterFrameset,
            _ => {}
        }
        Done
    }

    fn after_after_body(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Comment(text) => {
                self.note(text, Some(0));
                Done
            }
            Token::Words(w) if w.chars().all(is_space) => self.in_body(token),
            Token::Doctype { .. } | Token::Over => Done,
            Token::Start { name, .. } if name == "html" => self.in_body(token),
            _ => self.go(Mode::InBody),
        }
    }

    fn after_after_frameset(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Comment(text) => self.note(text, Some(0)),
            Token::Words(words) => {
                words.retain(is_space);
                return self.in_body(token);
            }
            Token::Start { name, .. } if name == "html" => return self.in_body(token),
            Token::Start { name, .. } if name == "noframes" => return self.in_head(token),
            _ => {}
        }
        Done
    }

    // ----- Drawings and formulas -----

    fn is_foreign(&self, token: &Token) -> bool {
        if self.stack.is_empty() {
            return false;
        }
        let (name, of) = self.adjusted();
        if of == Of::Html || *token == Token::Over {
            return false;
        }
        let start = match token {
            Token::Start { name, .. } => Some(&**name),
            _ => None,
        };
        let words = matches!(token, Token::Words(_));
        let formula = of == Of::Math && ["mi", "mo", "mn", "ms", "mtext"].contains(&name);
        if formula && (words || start.is_some_and(|n| n != "mglyph" && n != "malignmark")) {
            return false;
        }
        if of == Of::Math && name == "annotation-xml" && start == Some("svg") {
            return false;
        }
        !(self.holds_html(name, of) && (start.is_some() || words))
    }

    /// Whether what is open is one of those in a drawing or formula that hold HTML.
    fn holds_html(&self, name: &str, of: Of) -> bool {
        match of {
            Of::Svg => matches!(name, "foreignobject" | "desc" | "title"),
            Of::Math if name == "annotation-xml" => {
                let node = self.stack.last().map(|&n| &self.all[n].what);
                let Some(What::Tag { attrs, .. }) = node else {
                    return false;
                };
                attrs.iter().any(|(name, value)| {
                    name == "encoding"
                        && (value.eq_ignore_ascii_case("text/html")
                            || value.eq_ignore_ascii_case("application/xhtml+xml"))
                })
            }
            _ => false,
        }
    }

    fn foreign(&mut self, token: &mut Token) -> Did {
        match token {
            Token::Words(words) => {
                if words.contains(|c| !is_space(c) && c != '\0') {
                    self.frames = false;
                }
                if words.contains('\0') {
                    *words = words.replace('\0', "\u{fffd}");
                }
                self.words(words);
            }
            Token::Comment(text) => self.note(text, None),
            Token::Start {
                name,
                attrs,
                closed,
            } => {
                let font = name == "font"
                    && attrs
                        .iter()
                        .any(|a| matches!(&*a.0, "color" | "face" | "size"));
                if BREAKS_OUT.contains(&&**name) || font {
                    self.leave_foreign();
                    return self.by_mode(self.mode, token);
                }
                let of = self.adjusted().1;
                let closed = *closed;
                self.insert(name, of, core::mem::take(attrs));
                if closed {
                    self.stack.pop();
                }
            }
            Token::End(name) if matches!(&**name, "br" | "p") => {
                self.leave_foreign();
                return self.by_mode(self.mode, token);
            }
            Token::End(name) => {
                for n in (0..self.stack.len()).rev() {
                    let (own, of) = self.tag(self.stack[n]);
                    if n == 0 {
                        return Done;
                    }
                    if n + 1 < self.stack.len() && of == Of::Html {
                        return self.by_mode(self.mode, token);
                    }
                    if own == name {
                        self.stack.truncate(n);
                        return Done;
                    }
                }
            }
            Token::Doctype { .. } | Token::Over => {}
        }
        Done
    }

    fn leave_foreign(&mut self) {
        while self.stack.len() > 1 {
            let (name, of) = self.now();
            let formula = of == Of::Math && ["mi", "mo", "mn", "ms", "mtext"].contains(&name);
            if of == Of::Html || formula || self.holds_html(name, of) {
                break;
            }
            self.stack.pop();
        }
    }
}

fn stops(name: &str, of: Of, reach: Reach) -> bool {
    if reach == Reach::Table {
        return of == Of::Html && matches!(name, "html" | "table" | "template");
    }
    match of {
        Of::Html => match name {
            "applet" | "caption" | "html" | "table" | "td" | "th" | "marquee" | "object"
            | "select" | "template" => true,
            "ol" | "ul" => reach == Reach::Item,
            "button" => reach == Reach::Button,
            _ => false,
        },
        Of::Math => matches!(name, "mi" | "mo" | "mn" | "ms" | "mtext" | "annotation-xml"),
        Of::Svg => matches!(name, "foreignobject" | "desc" | "title"),
    }
}

fn is_special(name: &str, of: Of) -> bool {
    match of {
        Of::Html => SPECIAL.contains(&name),
        _ => stops(name, of, Reach::Plain),
    }
}

/// The name of an element that holds only words, as long as the program runs.
fn ended_by(name: &str) -> &'static str {
    const ALL: &[&str] = &[
        "title", "textarea", "style", "xmp", "iframe", "noembed", "noframes", "script", "noscript",
    ];
    ALL.iter().find(|n| **n == name).copied().unwrap_or("")
}

/// Whether a page means to be shown as in the old days, by what it says it is.
fn quirks(name: &str, public: Option<&str>, system: Option<&str>, broken: bool) -> Quirks {
    const OLD: &[&str] = &[
        "+//silmaril//dtd html pro v0r11 19970101//",
        "-//as//dtd html 3.0 aswedit + extensions//",
        "-//advasoft ltd//dtd html 3.0 aswedit + extensions//",
        "-//ietf//dtd html 2.0 level 1//",
        "-//ietf//dtd html 2.0 level 2//",
        "-//ietf//dtd html 2.0 strict level 1//",
        "-//ietf//dtd html 2.0 strict level 2//",
        "-//ietf//dtd html 2.0 strict//",
        "-//ietf//dtd html 2.0//",
        "-//ietf//dtd html 2.1e//",
        "-//ietf//dtd html 3.0//",
        "-//ietf//dtd html 3.2 final//",
        "-//ietf//dtd html 3.2//",
        "-//ietf//dtd html 3//",
        "-//ietf//dtd html level 0//",
        "-//ietf//dtd html level 1//",
        "-//ietf//dtd html level 2//",
        "-//ietf//dtd html level 3//",
        "-//ietf//dtd html strict level 0//",
        "-//ietf//dtd html strict level 1//",
        "-//ietf//dtd html strict level 2//",
        "-//ietf//dtd html strict level 3//",
        "-//ietf//dtd html strict//",
        "-//ietf//dtd html//",
        "-//metrius//dtd metrius presentational//",
        "-//microsoft//dtd internet explorer 2.0 html strict//",
        "-//microsoft//dtd internet explorer 2.0 html//",
        "-//microsoft//dtd internet explorer 2.0 tables//",
        "-//microsoft//dtd internet explorer 3.0 html strict//",
        "-//microsoft//dtd internet explorer 3.0 html//",
        "-//microsoft//dtd internet explorer 3.0 tables//",
        "-//netscape comm. corp.//dtd html//",
        "-//netscape comm. corp.//dtd strict html//",
        "-//o'reilly and associates//dtd html 2.0//",
        "-//o'reilly and associates//dtd html extended 1.0//",
        "-//o'reilly and associates//dtd html extended relaxed 1.0//",
        "-//sq//dtd html 2.0 hotmetal + extensions//",
        "-//softquad software//dtd hotmetal pro 6.0::19990601::extensions to html 4.0//",
        "-//softquad//dtd hotmetal pro 4.0::19971010::extensions to html 4.0//",
        "-//spyglass//dtd html 2.0 extended//",
        "-//sun microsystems corp.//dtd hotjava html//",
        "-//sun microsystems corp.//dtd hotjava strict html//",
        "-//w3c//dtd html 3 1995-03-24//",
        "-//w3c//dtd html 3.2 draft//",
        "-//w3c//dtd html 3.2 final//",
        "-//w3c//dtd html 3.2//",
        "-//w3c//dtd html 3.2s draft//",
        "-//w3c//dtd html 4.0 frameset//",
        "-//w3c//dtd html 4.0 transitional//",
        "-//w3c//dtd html experimental 19960712//",
        "-//w3c//dtd html experimental 970421//",
        "-//w3c//dtd w3 html//",
        "-//w3o//dtd w3 html 3.0//",
        "-//webtechs//dtd mozilla html 2.0//",
        "-//webtechs//dtd mozilla html//",
    ];
    const FRAMES: &[&str] = &[
        "-//w3c//dtd html 4.01 frameset//",
        "-//w3c//dtd html 4.01 transitional//",
    ];
    if broken && name != "html" {
        return Quirks::Yes;
    }
    let low = |t: Option<&str>| t.map(str::to_ascii_lowercase);
    let (public, system) = (low(public), low(system));
    let begins = |all: &[&str]| {
        let own = public.as_deref();
        own.is_some_and(|p| all.iter().any(|a| p.starts_with(a)))
    };
    let named = public.as_deref().is_some_and(|p| {
        matches!(
            p,
            "-//w3o//dtd w3 html strict 3.0//en//" | "-/w3c/dtd html 4.0 transitional/en" | "html"
        )
    });
    let of_ibm =
        system.as_deref() == Some("http://www.ibm.com/data/dtd/v11/ibmxhtml1-transitional.dtd");
    if name != "html"
        || broken
        || named
        || of_ibm
        || begins(OLD)
        || (system.is_none() && begins(FRAMES))
    {
        return Quirks::Yes;
    }
    let new = &[
        "-//w3c//dtd xhtml 1.0 frameset//",
        "-//w3c//dtd xhtml 1.0 transitional//",
    ];
    match begins(new) || begins(FRAMES) {
        true => Quirks::Limited,
        false => Quirks::No,
    }
}
