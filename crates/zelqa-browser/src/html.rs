// SPDX-License-Identifier: Apache-2.0
//! HTML parser for the ZELQA browser: a tokenizer and tolerant tree builder for
//! the subset of HTML that the browser renders (elements, text, comments,
//! attributes, entities and void elements).
//!
//! Parsing is defensive: depth, node count, attribute count and name lengths
//! are bounded, and truncated or broken markup yields an error instead of a
//! panic.

use alloc::string::String;
use alloc::vec::Vec;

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
/// Maximum length of one `<style>` of a page.
const MAX_STYLE: usize = 1 << 20;
/// How deep [`parse_page`] nests. The layout takes two steps for each level, so this is
/// less than half of what it follows, and nothing is lost.
const MAX_PAGE_DEPTH: usize = 100;
/// The most nodes [`parse_page`] keeps of a page.
pub const MAX_PAGE_NODES: usize = 50_000;
/// The longest outline of a drawing that is kept.
const MAX_OUTLINE: usize = 1 << 20;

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
}

impl Document {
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
    build(input, false, false)
}

/// What comments are kept as, for scripts to find: an element with this name, whose first
/// attribute says what is in it.
pub const COMMENT: &str = "!--";

/// As [`parse_page`], with all that scripts ask of a page: themselves, comments, and what
/// is too long to be drawn.
pub fn parse_whole(input: &str) -> Document {
    let input = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut doc = build(&input, true, true).unwrap_or_else(|_| Document {
        root: Element {
            key: 0,
            tag: String::from("#document"),
            attrs: Vec::new(),
            children: Vec::new(),
        },
    });
    group_rows(&mut doc.root);
    doc
}

/// Rows written right in a table stand in a `<tbody>`, which scripts look for, and a line
/// that ends right where the words of a field begin is not one of them.
fn group_rows(el: &mut Element) {
    if el.tag == "textarea"
        && let Some(Node::Text(text)) = el.children.first_mut()
        && text.starts_with('\n')
    {
        text.remove(0);
    }
    let is = |n: &Node, tag: &str| matches!(n, Node::Element(e) if e.tag == tag);
    if el.tag == "table" && el.children.iter().any(|n| is(n, "tr")) {
        let mut out: Vec<Node> = Vec::new();
        let mut open = false;
        for n in core::mem::take(&mut el.children) {
            let row = is(&n, "tr");
            if row && !open {
                out.push(Node::Element(Element {
                    key: 0,
                    tag: String::from("tbody"),
                    attrs: Vec::new(),
                    children: Vec::new(),
                }));
            }
            // What is no element stays with the rows before it.
            open = row || (open && !matches!(n, Node::Element(_)));
            match out.last_mut() {
                Some(Node::Element(body)) if open => body.children.push(n),
                _ => out.push(n),
            }
        }
        el.children = out;
    }
    for n in &mut el.children {
        if let Node::Element(e) = n {
            group_rows(e);
        }
    }
}

/// Parses a page as it is found out in the world. It never gives up: what is too big is
/// cut or left out, scripts are dropped, and what is broken is read as well as it can be.
pub fn parse_page(input: &str) -> Document {
    // Lines end in one way, however they were written (the input stream of HTML).
    let lines;
    let input = match input.contains('\r') {
        true => {
            lines = input.replace("\r\n", "\n").replace('\r', "\n");
            lines.as_str()
        }
        false => input,
    };
    build(input, true, false).unwrap_or_else(|_| Document {
        root: Element {
            key: 0,
            tag: String::from("#document"),
            attrs: Vec::new(),
            children: Vec::new(),
        },
    })
}

/// The longest value of an attribute that is kept: outlines of drawings, and pictures
/// written out in the page, are long.
fn longest(key: &str, lenient: bool, value: &str) -> usize {
    // Pictures written out in the page are long as well.
    let written = key == "src" && value.starts_with("data:");
    if lenient && (matches!(key, "d" | "points" | "value" | "style") || written) {
        MAX_OUTLINE
    } else {
        MAX_TEXT
    }
}

/// Elements that cannot stand inside a paragraph, and so end one.
const ENDS_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "div",
    "dl",
    "fieldset",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "ul",
    "li",
    "dt",
    "dd",
];

/// Elements that only mark words, which pages often end in another order than they began.
const MARKS: &[&str] = &[
    "a", "b", "big", "code", "em", "font", "i", "s", "small", "strike", "strong", "tt", "u",
];

/// What may stand in `<head>`; anything else ends it, whether it was said or not.
const HEAD: &[&str] = &[
    "base", "link", "meta", "noscript", "script", "style", "template", "title",
];

/// The letter a number from 128 to 159 stands for in the old Western set, which is what
/// pages mean by it.
pub fn windows_1252(code: u32) -> Option<char> {
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    HIGH.chars().nth(code.checked_sub(128)? as usize)
}

/// Ends what a new `tag` ends without saying so: a paragraph before a block, a list item,
/// row or cell before the next one.
fn close_implied(stack: &mut Vec<Element>, root: &mut Element, tag: &str) {
    let (ends, within): (&[&str], &[&str]) = match tag {
        "li" => (&["li"], &["ul", "ol"]),
        "dt" | "dd" => (&["dt", "dd"], &["dl"]),
        "tr" => (&["tr"], &["table", "thead", "tbody", "tfoot"]),
        "td" | "th" => (&["td", "th"], &["tr", "table"]),
        "thead" | "tbody" | "tfoot" => (&["thead", "tbody", "tfoot", "tr"], &["table"]),
        "option" => (&["option"], &["select"]),
        _ => (&[], &[]),
    };
    let mut from = stack.len();
    for (at, el) in stack.iter().enumerate().rev() {
        if within.contains(&el.tag.as_str()) {
            break;
        }
        if ends.contains(&el.tag.as_str()) {
            from = at;
            // A row may be open in a part of the table.
            if el.tag != "tr" || tag == "tr" {
                break;
            }
        }
    }
    // An open paragraph above that, with only words and inline elements in between.
    if ENDS_P.contains(&tag) {
        let block = |el: &Element| ENDS_P.contains(&el.tag.as_str()) || el.tag == "td";
        if let Some(at) = stack.iter().rposition(block)
            && stack[at].tag == "p"
        {
            from = from.min(at);
        }
    }
    if !HEAD.contains(&tag)
        && tag != "head"
        && let Some(at) = stack.iter().position(|el| el.tag == "head")
    {
        from = from.min(at);
    }
    while stack.len() > from {
        let Some(el) = stack.pop() else {
            break;
        };
        match stack.last_mut() {
            Some(parent) => parent.children.push(Node::Element(el)),
            None => root.children.push(Node::Element(el)),
        }
    }
}

/// The longest beginning of `text` that is at most `max` bytes of whole letters.
fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Where `close` begins in `rest`, however its letters are written.
fn find_close(rest: &str, close: &str) -> Option<usize> {
    let (r, c) = (rest.as_bytes(), close.as_bytes());
    r.windows(c.len()).position(|w| w.eq_ignore_ascii_case(c))
}

fn build(input: &str, lenient: bool, whole: bool) -> Result<Document, HtmlError> {
    let (most_attrs, most_name, most_text) = match whole {
        true => (512, 256, usize::MAX),
        false => (MAX_ATTRS, MAX_NAME, MAX_TEXT),
    };
    let longest = |key: &str, lenient: bool, value: &str| match whole {
        true => MAX_STYLE * 4,
        false => longest(key, lenient, value),
    };
    let most_nodes = if lenient { MAX_PAGE_NODES } else { MAX_NODES };
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut root = Element {
        key: 0,
        tag: String::from("#document"),
        attrs: Vec::new(),
        children: Vec::new(),
    };
    // Stack of open elements; root is the bottom entry.
    let mut stack: Vec<Element> = Vec::new();
    let mut nodes = 1usize;

    let push_child = |stack: &mut Vec<Element>,
                      root: &mut Element,
                      node: Node,
                      nodes: &mut usize|
     -> Result<(), HtmlError> {
        *nodes += 1;
        if *nodes > most_nodes {
            return Err(HtmlError::TooManyNodes);
        }
        if let Some(top) = stack.last_mut() {
            top.children.push(node);
        } else {
            root.children.push(node);
        }
        Ok(())
    };

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if input[i..].starts_with("<!--") {
                // From the second letter on: `<!-->` is a whole comment.
                let Some(end) = input[i + 2..].find("-->") else {
                    if lenient {
                        break;
                    }
                    return Err(HtmlError::Truncated);
                };
                if whole {
                    let said = input[i + 2..i + 2 + end].strip_prefix("--").unwrap_or("");
                    let comment = Element {
                        key: 0,
                        tag: String::from(COMMENT),
                        attrs: Vec::from([(String::new(), String::from(said))]),
                        children: Vec::new(),
                    };
                    let node = Node::Element(comment);
                    if push_child(&mut stack, &mut root, node, &mut nodes).is_err() {
                        break;
                    }
                }
                i += 2 + end + 3;
                continue;
            }
            let next = bytes.get(i + 1).copied();
            if next == Some(b'!') || next == Some(b'?') {
                let Some(end) = input[i..].find('>') else {
                    if lenient {
                        break;
                    }
                    return Err(HtmlError::Truncated);
                };
                i += end + 1;
                continue;
            }
            if next == Some(b'/') {
                let Some(end) = input[i..].find('>') else {
                    if lenient {
                        break;
                    }
                    return Err(HtmlError::Truncated);
                };
                let name = input[i + 2..i + end].trim().to_ascii_lowercase();
                if (name.is_empty() || name.len() > MAX_NAME) && !lenient {
                    return Err(HtmlError::BadName);
                }
                i += end + 1;
                // Close the nearest matching open element, if any.
                if let Some(pos) = stack.iter().rposition(|el| el.tag == name) {
                    // What marks words goes on after the end of another it was begun in.
                    let marks = |el: &Element| MARKS.contains(&el.tag.as_str());
                    let mut again = Vec::new();
                    if lenient && stack[pos..].iter().all(marks) {
                        again.extend(stack[pos + 1..].iter().map(|el| Element {
                            key: 0,
                            tag: el.tag.clone(),
                            attrs: el.attrs.clone(),
                            children: Vec::new(),
                        }));
                    }
                    while stack.len() > pos {
                        let el = stack.pop().unwrap();
                        if let Some(parent) = stack.last_mut() {
                            parent.children.push(Node::Element(el));
                        } else {
                            root.children.push(Node::Element(el));
                        }
                    }
                    nodes += again.len();
                    stack.append(&mut again);
                } else if name == "p" && lenient {
                    // The end of one that is not open is an empty one.
                    let empty = Element {
                        key: 0,
                        tag: name,
                        attrs: Vec::new(),
                        children: Vec::new(),
                    };
                    let done = push_child(&mut stack, &mut root, Node::Element(empty), &mut nodes);
                    if done.is_err() {
                        break;
                    }
                }
                continue;
            }
            // Opening tag.
            let name_start = i + 1;
            let mut j = name_start;
            while j < bytes.len() && is_name_char(bytes[j]) {
                j += 1;
            }
            if j == name_start || j - name_start > most_name {
                if !lenient {
                    return Err(HtmlError::BadName);
                }
                // A `<` that begins nothing is a letter like any other.
                push_child(
                    &mut stack,
                    &mut root,
                    Node::Text(String::from("<")),
                    &mut nodes,
                )
                .ok();
                i += 1;
                continue;
            }
            let tag = input[name_start..j].to_ascii_lowercase();
            i = j;
            let mut attrs: Vec<(String, String)> = Vec::new();
            let mut self_close = false;
            loop {
                while i < bytes.len() && is_space(bytes[i]) {
                    i += 1;
                }
                if i >= bytes.len() {
                    if lenient {
                        break;
                    }
                    return Err(HtmlError::Truncated);
                }
                if bytes[i] == b'>' {
                    i += 1;
                    break;
                }
                if bytes[i] == b'/' {
                    if bytes.get(i + 1) == Some(&b'>') {
                        self_close = true;
                        i += 2;
                        break;
                    }
                    i += 1;
                    continue;
                }
                let start = i;
                // Out in the world a name goes on to what ends it: `@click`, `:class`, `[x]`
                // and `hidden$` are names that pages find their own meaning in.
                let ends = |b: u8| is_space(b) || matches!(b, b'/' | b'>' | b'=');
                while i < bytes.len()
                    && if lenient {
                        !ends(bytes[i])
                    } else {
                        is_name_char(bytes[i])
                    }
                {
                    i += 1;
                }
                if i == start || i - start > most_name {
                    if !lenient {
                        return Err(HtmlError::BadName);
                    }
                    // Past what is no name: at least one byte, so that it ends.
                    i = i.max(start + 1);
                    while i < bytes.len() && !is_space(bytes[i]) && bytes[i] != b'>' {
                        i += 1;
                    }
                    continue;
                }
                let key = input[start..i].to_ascii_lowercase();
                while i < bytes.len() && is_space(bytes[i]) {
                    i += 1;
                }
                let mut value = String::new();
                if i < bytes.len() && bytes[i] == b'=' {
                    i += 1;
                    while i < bytes.len() && is_space(bytes[i]) {
                        i += 1;
                    }
                    if i >= bytes.len() {
                        if lenient {
                            break;
                        }
                        return Err(HtmlError::Truncated);
                    }
                    if bytes[i] == b'"' || bytes[i] == b'\'' {
                        let quote = bytes[i];
                        i += 1;
                        let vstart = i;
                        while i < bytes.len() && bytes[i] != quote {
                            i += 1;
                        }
                        if i >= bytes.len() {
                            if lenient {
                                break;
                            }
                            return Err(HtmlError::UnterminatedQuote);
                        }
                        if i - vstart <= longest(&key, lenient, &input[vstart..i]) {
                            value = decode_at_most(
                                &input[vstart..i],
                                longest(&key, lenient, &input[vstart..i]) * 2,
                            )?;
                        } else if !lenient {
                            return Err(HtmlError::TooLong);
                        }
                        i += 1;
                    } else {
                        let vstart = i;
                        // A `/` belongs to the value: `href=/a` and `http://`.
                        while i < bytes.len() && !is_space(bytes[i]) && bytes[i] != b'>' {
                            i += 1;
                        }
                        if i - vstart <= longest(&key, lenient, &input[vstart..i]) {
                            value = decode_at_most(
                                &input[vstart..i],
                                longest(&key, lenient, &input[vstart..i]) * 2,
                            )?;
                        } else if !lenient {
                            return Err(HtmlError::TooLong);
                        }
                    }
                }
                if attrs.len() >= most_attrs {
                    if lenient {
                        continue;
                    }
                    return Err(HtmlError::TooLong);
                }
                if !attrs.iter().any(|(k, _)| *k == key) {
                    attrs.push((key, value));
                }
            }
            close_implied(&mut stack, &mut root, &tag);
            // All that follows is text, as it stands: there is no end tag.
            if tag == "plaintext" {
                let mut pre = Element {
                    key: 0,
                    tag: String::from("pre"),
                    attrs: Vec::new(),
                    children: Vec::new(),
                };
                let mut rest = &input[i..];
                while !rest.is_empty() && nodes < most_nodes {
                    let piece = cut(rest, MAX_TEXT);
                    rest = &rest[piece.len()..];
                    pre.children.push(Node::Text(String::from(piece)));
                    nodes += 1;
                }
                match push_child(&mut stack, &mut root, Node::Element(pre), &mut nodes) {
                    Err(_) if lenient => break,
                    done => done?,
                }
                break;
            }
            // What is in a text area is text, tags and all.
            let area = lenient && tag == "textarea";
            let raw = is_raw(&tag) || area;
            let void = is_void(&tag);
            let element = Element {
                key: 0,
                tag: tag.clone(),
                attrs,
                children: Vec::new(),
            };
            if void || self_close {
                match push_child(&mut stack, &mut root, Node::Element(element), &mut nodes) {
                    Err(_) if lenient => break,
                    done => done?,
                }
                continue;
            }
            if raw {
                // Raw text runs until the matching closing tag.
                let close = {
                    let mut pat = String::from("</");
                    pat.push_str(&tag);
                    pat
                };
                let end = match find_close(&input[i..], &close) {
                    Some(end) => end,
                    None if lenient => input.len() - i,
                    None => return Err(HtmlError::Truncated),
                };
                let mut text = &input[i..i + end];
                if whole {
                } else if lenient {
                    // Scripts are never run here, so there is no reason to keep them.
                    text = if tag == "script" {
                        ""
                    } else {
                        cut(text, MAX_STYLE)
                    };
                } else if text.len() > MAX_TEXT {
                    return Err(HtmlError::TooLong);
                }
                let mut element = element;
                if !text.is_empty() {
                    // Unlike that of scripts, the text of an area may name signs.
                    let read = area.then(|| decode_at_most(text, 2 * MAX_STYLE).ok());
                    let text = read.flatten().unwrap_or_else(|| String::from(text));
                    element.children.push(Node::Text(text));
                }
                i = (i + end + close.len()).min(input.len());
                if bytes.get(i) == Some(&b'>') {
                    i += 1;
                }
                match push_child(&mut stack, &mut root, Node::Element(element), &mut nodes) {
                    Err(_) if lenient => break,
                    done => done?,
                }
                continue;
            }
            let deepest = if lenient { MAX_PAGE_DEPTH } else { MAX_DEPTH };
            if stack.len() + 1 > deepest {
                if !lenient {
                    return Err(HtmlError::TooDeep);
                }
                // Deeper than we follow: what is inside stands beside it instead.
                match push_child(&mut stack, &mut root, Node::Element(element), &mut nodes) {
                    Err(_) => break,
                    Ok(()) => continue,
                }
            }
            // A page's elements count towards its limit too, not only its words.
            if lenient {
                nodes += 1;
                if nodes > most_nodes {
                    break;
                }
            }
            stack.push(element);
        } else {
            // Text until the next '<'.
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b'<' {
                i += 1;
            }
            let mut rest = &input[start..i];
            if rest.len() > MAX_TEXT && !lenient {
                return Err(HtmlError::TooLong);
            }
            // Words straight in an unclosed `<head>` end it too.
            if stack.last().is_some_and(|el| el.tag == "head") && !rest.trim().is_empty() {
                close_implied(&mut stack, &mut root, "p");
            }
            // A very long text is kept as several pieces, divided between words.
            while !rest.is_empty() {
                let mut piece = cut(rest, most_text);
                if piece.len() < rest.len()
                    && let Some(space) = piece.rfind(char::is_whitespace)
                    && space > 0
                {
                    piece = &piece[..space];
                }
                rest = &rest[piece.len()..];
                let text = decode_entities(piece)?;
                if !text.is_empty() {
                    match push_child(&mut stack, &mut root, Node::Text(text), &mut nodes) {
                        Err(_) if lenient => break,
                        done => done?,
                    }
                }
            }
        }
    }
    // Close any elements left open at the end.
    while let Some(el) = stack.pop() {
        if let Some(parent) = stack.last_mut() {
            parent.children.push(Node::Element(el));
        } else {
            root.children.push(Node::Element(el));
        }
    }
    Ok(Document { root })
}

/// Decodes the HTML entities the browser supports. Unknown entities are kept
/// verbatim; stray ampersands are literal.
pub fn decode_entities(text: &str) -> Result<String, HtmlError> {
    decode_at_most(text, MAX_TEXT * 2)
}

/// As [`decode_entities`], to at most `most` bytes.
fn decode_at_most(text: &str, most: usize) -> Result<String, HtmlError> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let semi = after.find(';').filter(|&semi| semi <= 12);
        // The oldest names are read without their `;` too, when no letter follows.
        let bare = [
            ("nbsp", "\u{a0}"),
            ("amp", "&"),
            ("copy", "©"),
            ("quot", "\""),
        ]
        .into_iter()
        .find(|(name, _)| {
            after.strip_prefix(name).is_some_and(|next| {
                !next.starts_with(|c: char| c.is_ascii_alphanumeric() || c == ';' || c == '=')
            })
        });
        if let Some((name, ch)) = bare {
            out.push_str(ch);
            rest = &after[name.len()..];
            continue;
        }
        let Some(semi) = semi else {
            out.push('&');
            rest = after;
            continue;
        };
        let name = &after[..semi];
        let replacement = match name {
            "amp" => Some("&"),
            "lt" => Some("<"),
            "gt" => Some(">"),
            "quot" => Some("\""),
            "apos" => Some("'"),
            // Stays a space that neither breaks nor runs together with others.
            "nbsp" => Some("\u{a0}"),
            // Where a word may be divided: seen only when it is.
            "shy" => Some("\u{ad}"),
            "times" => Some("×"),
            "divide" => Some("÷"),
            "rarr" => Some("→"),
            "larr" => Some("←"),
            "euro" => Some("€"),
            "pound" => Some("£"),
            "trade" => Some("™"),
            "reg" => Some("®"),
            "deg" => Some("°"),
            "plusmn" => Some("±"),
            "sect" => Some("§"),
            "frac12" => Some("½"),
            "ouml" => Some("ö"),
            "Ouml" => Some("Ö"),
            "auml" => Some("ä"),
            "Auml" => Some("Ä"),
            "uuml" => Some("ü"),
            "Uuml" => Some("Ü"),
            "egrave" => Some("è"),
            "agrave" => Some("à"),
            "ccedil" => Some("ç"),
            "aacute" => Some("á"),
            "iacute" => Some("í"),
            "oacute" => Some("ó"),
            "uacute" => Some("ú"),
            "Eacute" => Some("É"),
            "acirc" => Some("â"),
            "ecirc" => Some("ê"),
            "icirc" => Some("î"),
            "ocirc" => Some("ô"),
            "ucirc" => Some("û"),
            "ntilde" => Some("ñ"),
            "szlig" => Some("ß"),
            "thinsp" | "ensp" | "emsp" => Some(" "),
            "hearts" => Some("♥"),
            "lsaquo" => Some("‹"),
            "rsaquo" => Some("›"),
            "uarr" => Some("↑"),
            "darr" => Some("↓"),
            "sbquo" => Some("‚"),
            "bdquo" => Some("„"),
            "prime" => Some("′"),
            "cent" => Some("¢"),
            "yen" => Some("¥"),
            "frac14" => Some("¼"),
            "frac34" => Some("¾"),
            "sup2" => Some("²"),
            "sup3" => Some("³"),
            "micro" => Some("µ"),
            "iquest" => Some("¿"),
            "ordm" => Some("º"),
            "frasl" => Some("⁄"),
            "sup1" => Some("¹"),
            "igrave" => Some("ì"),
            "ograve" => Some("ò"),
            "ugrave" => Some("ù"),
            "atilde" => Some("ã"),
            "otilde" => Some("õ"),
            "iuml" => Some("ï"),
            "euml" => Some("ë"),
            "aring" => Some("å"),
            "Aring" => Some("Å"),
            "oslash" => Some("ø"),
            "Oslash" => Some("Ø"),
            "aelig" => Some("æ"),
            "AElig" => Some("Æ"),
            "mdash" => Some("—"),
            "ndash" => Some("–"),
            "hellip" => Some("…"),
            "copy" => Some("©"),
            "laquo" => Some("«"),
            "raquo" => Some("»"),
            "ldquo" => Some("“"),
            "rdquo" => Some("”"),
            "lsquo" => Some("‘"),
            "rsquo" => Some("’"),
            "middot" => Some("·"),
            "bull" => Some("•"),
            "eacute" => Some("é"),
            _ => None,
        };
        if let Some(ch) = replacement {
            out.push_str(ch);
            rest = &after[semi + 1..];
        } else if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
            if let Ok(code) = u32::from_str_radix(hex, 16)
                && let Some(ch) = windows_1252(code).or_else(|| char::from_u32(code))
            {
                out.push(ch);
                rest = &after[semi + 1..];
            } else {
                out.push('&');
                rest = after;
            }
        } else if let Some(dec) = name.strip_prefix('#') {
            if let Ok(code) = dec.parse::<u32>()
                && let Some(ch) = windows_1252(code).or_else(|| char::from_u32(code))
            {
                out.push(ch);
                rest = &after[semi + 1..];
            } else {
                out.push('&');
                rest = after;
            }
        } else {
            out.push('&');
            rest = after;
        }
        if out.len() > most {
            return Err(HtmlError::TooLong);
        }
    }
    out.push_str(rest);
    finish(out, most)
}

fn finish(out: String, most: usize) -> Result<String, HtmlError> {
    if out.len() > most {
        Err(HtmlError::TooLong)
    } else {
        Ok(out)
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
