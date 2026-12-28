// SPDX-License-Identifier: Apache-2.0
//! HTML parser for the ZELQA browser: a tokenizer and tolerant tree builder for
//! the subset of HTML that the browser renders (elements, text, comments,
//! attributes, entities and void elements).
//!
//! Parsing is defensive: depth, node count, attribute count and name lengths
//! are bounded, and truncated or broken markup yields an error instead of a
//! panic.

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

pub use crate::html5::{Doctype, Of, Quirks};
use crate::html5::{Limits, Way, read, read_inside};

/// Maximum element nesting depth.
pub const MAX_DEPTH: usize = 64;
/// Maximum number of nodes in one document.
pub const MAX_NODES: usize = 4096;
/// Maximum attributes on one element.
pub const MAX_ATTRS: usize = 32;
/// Maximum length of a tag or attribute name.
pub const MAX_NAME: usize = 32;
/// Maximum length of an attribute value or text chunk.
pub const MAX_TEXT: usize = 16_384;
/// How deep [`parse_page`] nests. The layout takes two steps for each level, so this is
/// less than half of what it follows, and nothing is lost.
const MAX_PAGE_DEPTH: usize = 100;
/// The most nodes [`parse_page`] keeps of a page.
pub const MAX_PAGE_NODES: usize = 50_000;
/// The most of one that scripts have hold of.
const MAX_WHOLE_NODES: usize = 400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HtmlError {
    /// A tag or comment was cut off before its closing delimiter.
    Truncated,
    /// Element nesting exceeded [`MAX_DEPTH`].
    TooDeep,
    /// The document exceeded [`MAX_NODES`] nodes.
    TooManyNodes,
    /// A tag or attribute name was empty or too long.
    BadName,
    /// An attribute value or text chunk was too long.
    TooLong,
    /// A quoted attribute value had no closing quote.
    UnterminatedQuote,
}

/// One node in the document tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Element(Element),
    Text(String),
}

/// An element with uppercase-normalized tag name? No: tag names are lower-case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    /// Its number where scripts have hold of it; 0 when none has.
    pub key: u32,
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn has_class(&self, want: &str) -> bool {
        self.attr("class")
            .is_some_and(|classes| classes.split_whitespace().any(|c| c == want))
    }

    /// Concatenated text of this element and its descendants.
    pub fn text(&self) -> String {
        let mut out = String::new();
        self.collect_text(&mut out);
        out
    }

    fn collect_text(&self, out: &mut String) {
        for child in &self.children {
            match child {
                Node::Text(text) => out.push_str(text),
                Node::Element(el) => el.collect_text(out),
            }
        }
    }

    /// The text a reader sees: not that of scripts and styles.
    pub fn text_shown(&self) -> String {
        if matches!(self.tag.as_str(), "script" | "style") {
            return String::new();
        }
        let mut out = String::new();
        for child in &self.children {
            match child {
                Node::Text(text) => out.push_str(text),
                Node::Element(el) => out.push_str(&el.text_shown()),
            }
        }
        out
    }

    /// The first element with this tag, to be changed.
    pub fn find_tag_mut(&mut self, tag: &str) -> Option<&mut Element> {
        if self.tag == tag {
            return Some(self);
        }
        self.children.iter_mut().find_map(|child| match child {
            Node::Element(el) => el.find_tag_mut(tag),
            Node::Text(_) => None,
        })
    }

    /// First descendant element with this id, depth first.
    pub fn find_id<'a>(&'a self, id: &str) -> Option<&'a Element> {
        if self.attr("id") == Some(id) {
            return Some(self);
        }
        for child in &self.children {
            if let Node::Element(el) = child
                && let Some(found) = el.find_id(id)
            {
                return Some(found);
            }
        }
        None
    }

    /// Mutable first descendant element with this id.
    pub fn find_id_mut<'a>(&'a mut self, id: &str) -> Option<&'a mut Element> {
        if self.attr("id") == Some(id) {
            return Some(self);
        }
        for child in &mut self.children {
            if let Node::Element(el) = child
                && let Some(found) = el.find_id_mut(id)
            {
                return Some(found);
            }
        }
        None
    }

    /// First descendant element with this tag.
    pub fn find_tag<'a>(&'a self, tag: &str) -> Option<&'a Element> {
        if self.tag == tag {
            return Some(self);
        }
        for child in &self.children {
            if let Node::Element(el) = child
                && let Some(found) = el.find_tag(tag)
            {
                return Some(found);
            }
        }
        None
    }

    /// All elements in document order.
    pub fn walk<'a>(&'a self, out: &mut Vec<&'a Element>) {
        out.push(self);
        for child in &self.children {
            if let Node::Element(el) = child {
                el.walk(out);
            }
        }
    }
}

/// A parsed document: the synthetic `#document` root plus whether it had a `<body>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub root: Element,
    /// Whether the page is to be shown as in the old days.
    pub quirks: Quirks,
    pub doctype: Option<Doctype>,
}

impl Document {
    /// With nothing said of how it is to be read.
    pub fn of(root: Element) -> Self {
        Document {
            root,
            quirks: Quirks::No,
            doctype: None,
        }
    }

    pub fn body(&self) -> Option<&Element> {
        self.root.find_tag("body")
    }
}

/// Void elements: never have children or a closing tag.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// Elements whose content is raw text until the matching closing tag.
const RAW_TEXT: &[&str] = &["script", "style"];

fn is_void(tag: &str) -> bool {
    VOID.contains(&tag)
}

fn is_raw(tag: &str) -> bool {
    RAW_TEXT.contains(&tag)
}

fn is_name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.')
}

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// Parses an HTML document. Unknown tags are kept as elements; malformed
/// nesting is closed at the end of its parent.
pub fn parse(input: &str) -> Result<Document, HtmlError> {
    build(input)
}

/// What comments are kept as, for scripts to find: an element with this name, whose first
/// attribute says what is in it.
pub const COMMENT: &str = "!--";

/// The attribute of an `<html>` whose page is to be shown as in the old days.
pub const OLD_WAYS: &str = "!old";

/// As [`parse_page`], with all that scripts ask of a page: themselves, comments, and what
/// is too long to be drawn.
pub fn parse_whole(input: &str) -> Document {
    page(input, true, MAX_WHOLE_NODES, MAX_PAGE_DEPTH)
}

/// As [`parse_whole`], for a part of a page that is to stand in an element `name`.
pub fn parse_inside(input: &str, name: &str, of: Of) -> Vec<Node> {
    let way = Way {
        scripts: true,
        limits: Limits {
            nodes: MAX_WHOLE_NODES,
            depth: MAX_PAGE_DEPTH,
        },
    };
    read_inside(&one_way(input), name, of, way)
}

/// Lines end in one way, however they were written (the input stream of HTML).
fn one_way(input: &str) -> Cow<'_, str> {
    match input.contains('\r') {
        true => Cow::Owned(input.replace("\r\n", "\n").replace('\r', "\n")),
        false => Cow::Borrowed(input),
    }
}

fn page(input: &str, scripts: bool, nodes: usize, depth: usize) -> Document {
    let limits = Limits { nodes, depth };
    let read = read(&one_way(input), Way { scripts, limits });
    Document {
        root: Element {
            key: 0,
            tag: String::from("#document"),
            attrs: Vec::new(),
            children: read.nodes,
        },
        quirks: read.quirks,
        doctype: read.doctype,
    }
}

/// Parses a page as it is found out in the world. It never gives up: what is too big is
/// cut or left out, scripts are dropped, and what is broken is read as well as it can be.
pub fn parse_page(input: &str) -> Document {
    let mut doc = page(input, false, MAX_PAGE_NODES, MAX_PAGE_DEPTH);
    bare(&mut doc.root);
    // Rules reach it by this, as nothing else of the document does.
    if doc.quirks == Quirks::Yes
        && let Some(html) = doc.root.find_tag_mut("html")
    {
        html.attrs.push((String::from(OLD_WAYS), String::new()));
    }
    doc
}

/// Takes away what is only for scripts.
fn bare(el: &mut Element) {
    el.children
        .retain(|n| !matches!(n, Node::Element(e) if e.tag == COMMENT));
    for child in &mut el.children {
        if let Node::Element(inner) = child {
            match &*inner.tag {
                // They are never run here, but that there are some counts.
                "script" => inner.children.clear(),
                _ => bare(inner),
            }
        }
    }
}

/// The letter a number from 128 to 159 stands for in the old Western set, which is what
/// pages mean by it.
pub fn windows_1252(code: u32) -> Option<char> {
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    HIGH.chars().nth(code.checked_sub(128)? as usize)
}

/// Where `close` begins in `rest`, however its letters are written.
fn find_close(rest: &str, close: &str) -> Option<usize> {
    let (r, c) = (rest.as_bytes(), close.as_bytes());
    r.windows(c.len()).position(|w| w.eq_ignore_ascii_case(c))
}

/// The tree as it is being made: what is open, the innermost last.
struct Open {
    root: Element,
    stack: Vec<Element>,
    nodes: usize,
}

impl Open {
    fn push(&mut self, node: Node) -> Result<(), HtmlError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(HtmlError::TooManyNodes);
        }
        self.stack
            .last_mut()
            .unwrap_or(&mut self.root)
            .children
            .push(node);
        Ok(())
    }

    /// Ends all from `at` on.
    fn close(&mut self, at: usize) {
        while self.stack.len() > at {
            let Some(el) = self.stack.pop() else {
                break;
            };
            let parent = self.stack.last_mut().unwrap_or(&mut self.root);
            parent.children.push(Node::Element(el));
        }
    }
}

/// Ends what a new `tag` ends without saying so: a list item, row or cell before the next
/// one, and a paragraph before a block.
fn close_implied(tree: &mut Open, tag: &str) {
    let (ends, within): (&[&str], &[&str]) = match tag {
        "li" => (&["li"], &["ul", "ol"]),
        "dt" | "dd" => (&["dt", "dd"], &["dl"]),
        "tr" => (&["tr"], &["table"]),
        "td" | "th" => (&["td", "th"], &["tr", "table"]),
        "option" => (&["option"], &["select"]),
        "p" | "div" | "ul" | "ol" | "table" | "h1" | "h2" | "h3" | "pre" | "form" => {
            (&["p"], &["div", "td", "li", "form", "section"])
        }
        _ => return,
    };
    let is = |all: &[&str], el: &Element| all.contains(&el.tag.as_str());
    let from = tree.stack.iter().rposition(|el| is(within, el));
    let from = from.map_or(0, |n| n + 1);
    if let Some(at) = tree.stack[from..].iter().position(|el| is(ends, el)) {
        tree.close(from + at);
    }
}

type Attributes = Vec<(String, String)>;

/// The attributes of a tag from `i` on, whether it ends in `/>`, and where that is.
fn attributes(input: &str, mut i: usize) -> Result<(Attributes, bool, usize), HtmlError> {
    let bytes = input.as_bytes();
    let mut attrs = Attributes::new();
    loop {
        while i < bytes.len() && is_space(bytes[i]) {
            i += 1;
        }
        match bytes.get(i) {
            None => return Err(HtmlError::Truncated),
            Some(b'>') => return Ok((attrs, false, i + 1)),
            Some(b'/') if bytes.get(i + 1) == Some(&b'>') => return Ok((attrs, true, i + 2)),
            Some(b'/') => {
                i += 1;
                continue;
            }
            _ => {}
        }
        let start = i;
        while i < bytes.len() && is_name_char(bytes[i]) {
            i += 1;
        }
        if i == start || i - start > MAX_NAME {
            return Err(HtmlError::BadName);
        }
        let key = input[start..i].to_ascii_lowercase();
        while i < bytes.len() && is_space(bytes[i]) {
            i += 1;
        }
        let mut value = "";
        if bytes.get(i) == Some(&b'=') {
            i += 1;
            while i < bytes.len() && is_space(bytes[i]) {
                i += 1;
            }
            let Some(&first) = bytes.get(i) else {
                return Err(HtmlError::Truncated);
            };
            if matches!(first, b'"' | b'\'') {
                let inner = &input[i + 1..];
                let end = inner.find(first as char);
                let end = end.ok_or(HtmlError::UnterminatedQuote)?;
                value = &inner[..end];
                i += end + 2;
            } else {
                let start = i;
                // A `/` belongs to the value: `href=/a` and `http://`.
                while i < bytes.len() && !is_space(bytes[i]) && bytes[i] != b'>' {
                    i += 1;
                }
                value = &input[start..i];
            }
        }
        if value.len() > MAX_TEXT || attrs.len() >= MAX_ATTRS {
            return Err(HtmlError::TooLong);
        }
        if !attrs.iter().any(|(own, _)| *own == key) {
            attrs.push((key, decode_entities(value)?));
        }
    }
}

fn build(input: &str) -> Result<Document, HtmlError> {
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut tree = Open {
        root: Element {
            key: 0,
            tag: String::from("#document"),
            attrs: Vec::new(),
            children: Vec::new(),
        },
        stack: Vec::new(),
        nodes: 1,
    };
    while i < bytes.len() {
        if bytes[i] != b'<' {
            // Text until the next '<'.
            let end = input[i..].find('<').map_or(input.len(), |e| i + e);
            let text = &input[i..end];
            if text.len() > MAX_TEXT {
                return Err(HtmlError::TooLong);
            }
            tree.push(Node::Text(decode_entities(text)?))?;
            i = end;
            continue;
        }
        if input[i..].starts_with("<!--") {
            // From the second letter on: `<!-->` is a whole comment.
            let end = input[i + 2..].find("-->").ok_or(HtmlError::Truncated)?;
            i += 2 + end + 3;
            continue;
        }
        let next = bytes.get(i + 1).copied();
        if matches!(next, Some(b'!' | b'?' | b'/')) {
            let end = i + input[i..].find('>').ok_or(HtmlError::Truncated)?;
            if next == Some(b'/') {
                let name = input[i + 2..end].trim().to_ascii_lowercase();
                if name.is_empty() || name.len() > MAX_NAME {
                    return Err(HtmlError::BadName);
                }
                // Close the nearest matching open element, if any.
                if let Some(at) = tree.stack.iter().rposition(|el| el.tag == name) {
                    tree.close(at);
                }
            }
            i = end + 1;
            continue;
        }
        // Opening tag.
        let name_start = i + 1;
        let mut j = name_start;
        while j < bytes.len() && is_name_char(bytes[j]) {
            j += 1;
        }
        if j == name_start || j - name_start > MAX_NAME {
            return Err(HtmlError::BadName);
        }
        let tag = input[name_start..j].to_ascii_lowercase();
        let (attrs, self_close, after) = attributes(input, j)?;
        i = after;
        close_implied(&mut tree, &tag);
        let mut element = Element {
            key: 0,
            tag,
            attrs,
            children: Vec::new(),
        };
        if is_void(&element.tag) || self_close {
            tree.push(Node::Element(element))?;
            continue;
        }
        if is_raw(&element.tag) {
            // Raw text runs until the matching closing tag.
            let close = alloc::format!("</{}", element.tag);
            let end = find_close(&input[i..], &close).ok_or(HtmlError::Truncated)?;
            let text = &input[i..i + end];
            if text.len() > MAX_TEXT {
                return Err(HtmlError::TooLong);
            }
            if !text.is_empty() {
                element.children.push(Node::Text(String::from(text)));
            }
            i += end + close.len();
            if bytes.get(i) == Some(&b'>') {
                i += 1;
            }
            tree.push(Node::Element(element))?;
            continue;
        }
        if tree.stack.len() + 1 > MAX_DEPTH {
            return Err(HtmlError::TooDeep);
        }
        tree.stack.push(element);
    }
    // Close any elements left open at the end.
    tree.close(0);
    Ok(Document::of(tree.root))
}

/// `text` with the letters its `&name;` stand for. Names that are not known are kept as they
/// are, and so is a `&` that begins none.
pub fn decode_entities(text: &str) -> Result<String, HtmlError> {
    let out = crate::html5::read_references(text, false);
    match out.len() > MAX_TEXT * 2 {
        true => Err(HtmlError::TooLong),
        false => Ok(out),
    }
}

/// Serializes a node back to HTML (used by tests and simple scripts).
pub fn serialize(node: &Node) -> String {
    let mut out = String::new();
    match node {
        Node::Text(text) => escape_into(text, &mut out),
        Node::Element(el) => {
            out.push('<');
            out.push_str(&el.tag);
            for (key, value) in &el.attrs {
                out.push(' ');
                out.push_str(key);
                out.push_str("=\"");
                escape_into(value, &mut out);
                out.push('"');
            }
            out.push('>');
            if is_void(&el.tag) {
                return out;
            }
            for child in &el.children {
                out.push_str(&serialize(child));
            }
            out.push_str("</");
            out.push_str(&el.tag);
            out.push('>');
        }
    }
    out
}

fn escape_into(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_elements_and_entities() {
        let doc = parse(
            "<!doctype html><html><body><h1 id=\"t\">Hei &amp; blåbær</h1>\
             <p class=\"lead\">A &lt; B &aring; &oslash; &aelig;</p><img src=\"a.png\"></body></html>",
        )
        .unwrap();
        let body = doc.body().unwrap();
        let h1 = body.find_tag("h1").unwrap();
        assert_eq!(h1.text(), "Hei & blåbær");
        assert_eq!(h1.attr("id"), Some("t"));
        let img = body.find_tag("img").unwrap();
        assert!(img.children.is_empty());
        assert_eq!(doc.root.find_id("t").unwrap().tag, "h1");
    }

    #[test]
    fn tolerates_unclosed_tags_and_auto_closes_list_items() {
        let doc = parse("<ul><li>en<li>to</ul><p>siste").unwrap();
        let ul = doc.root.find_tag("ul").unwrap();
        assert_eq!(ul.children.len(), 2);
        assert_eq!(doc.root.find_tag("p").unwrap().text(), "siste");
    }

    #[test]
    fn raw_text_script_and_comments() {
        let doc = parse(
            "<body><script>if (a < b) { x = \"</div>\"; }</script><!-- skjult --><p>ok</p></body>",
        )
        .unwrap();
        let script = doc.root.find_tag("script").unwrap();
        assert!(script.text().contains("<"));
        assert_eq!(doc.root.find_tag("p").unwrap().text(), "ok");
    }

    #[test]
    fn rejects_truncated_and_bad_names() {
        assert_eq!(parse("<div"), Err(HtmlError::Truncated));
        assert_eq!(parse("<!-- never ends"), Err(HtmlError::Truncated));
        assert_eq!(parse("<a href=\"x>"), Err(HtmlError::UnterminatedQuote));
        assert_eq!(parse("< div></div>"), Err(HtmlError::BadName));
    }

    #[test]
    fn enforces_depth_and_entity_rules() {
        let deep = "<div>".repeat(MAX_DEPTH + 1);
        assert_eq!(parse(&deep), Err(HtmlError::TooDeep));
        assert_eq!(
            decode_entities("&ukjent; &#65; &#x41; &").unwrap(),
            "&ukjent; A A &"
        );
    }

    #[test]
    fn fuzz_never_panics_and_roundtrips_clean_documents() {
        let clean = "<body><h1>Tittel</h1><p>Tekst med &amp; og &aelig;.</p><ul><li>a</li><li>b</li></ul></body>";
        let doc = parse(clean).unwrap();
        let mut round = String::new();
        for child in &doc.root.children {
            round.push_str(&serialize(child));
        }
        let again = parse(&round).unwrap();
        assert_eq!(doc, again);
        let alphabet = b"<>/=\"'&;# abcdivpscript\xc3\xa5\xc3\xb8";
        let mut state = 0x1234_5678u32;
        for _ in 0..600 {
            let mut s = String::new();
            let len = {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (state >> 16) as usize % 90
            };
            for _ in 0..len {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let b = alphabet[(state >> 16) as usize % alphabet.len()];
                s.push(char::from(b));
            }
            let _ = parse(&s);
        }
    }

    #[test]
    fn a_page_from_the_world_is_read_however_big_or_broken_it_is() {
        let big = [
            "<html><head><SCRIPT>",
            &"x".repeat(MAX_TEXT * 3),
            "</Script></head><body>",
            &"<div>".repeat(MAX_DEPTH + 5),
            "<p>dypt inne</p><p>",
            &"å".repeat(MAX_TEXT),
            "</p>1 < 2 <a href=x ~bad>lenke</a><p>siste<a href=\"uten slutt",
        ]
        .concat();
        assert!(parse(&big).is_err());
        let doc = parse_page(&big);
        let all = doc.root.text();
        assert!(all.contains("dypt inne") && all.contains("lenke") && all.contains("siste"));
        assert!(all.contains("1 < 2"), "a lone < is a letter");
        assert!(!all.contains("xxxx"), "scripts are dropped");
        let many = "<p>a</p>".repeat(MAX_PAGE_NODES);
        assert!(parse_page(&many).root.text().len() > MAX_NODES / 2);
    }

    #[test]
    fn no_bytes_stop_the_reading_of_a_page() {
        let alphabet: Vec<char> = "<>/=\"'&;#! -~abdivpscriptstyleåø".chars().collect();
        let mut state = 0x9e37_79b9u32;
        for _ in 0..3000 {
            let mut s = String::new();
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            for _ in 0..(state >> 16) % 120 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push(alphabet[(state >> 16) as usize % alphabet.len()]);
            }
            let _ = parse_page(&s);
        }
    }
}
