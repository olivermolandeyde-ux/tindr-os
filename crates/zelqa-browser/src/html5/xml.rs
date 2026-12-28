// SPDX-License-Identifier: Apache-2.0
//! Pages that are written as XML: every `<x/>` is a whole element there, scripts and sheets
//! name letters as other words do, and `<![CDATA[` may stand anywhere. And XML as such
//! (XML 1.0), as scripts read it.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use super::tokens::{Token, Tokens};
use crate::html::{COMMENT, Element, Node};

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// The same page as it is written in HTML.
pub fn as_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut tokens = Tokens::new(text);
    tokens.foreign = true;
    // Within a script or a sheet, whose words stand as they are in HTML.
    let mut plain = false;
    loop {
        match tokens.next() {
            Token::Over => return out,
            Token::Words(words) if plain => out.push_str(&words),
            Token::Words(words) => escape(&words, &mut out),
            // `<?xml …?>` says nothing of the page.
            Token::Comment(note) if note.starts_with('?') => {}
            Token::Comment(note) => {
                out.push_str("<!--");
                out.push_str(&note);
                out.push_str("-->");
            }
            // One written so is never shown as in the old days.
            Token::Doctype { .. } => {}
            Token::Start {
                name,
                attrs,
                closed,
            } => {
                if name == "html" {
                    out.push_str("<!DOCTYPE html>");
                }
                // `<h:div>` is a `<div>` too.
                let name = name.rsplit(':').next().unwrap_or(&name);
                out.push('<');
                out.push_str(name);
                for (key, value) in &attrs {
                    out.push(' ');
                    out.push_str(key);
                    out.push_str("=\"");
                    escape(value, &mut out);
                    out.push('"');
                }
                out.push('>');
                let whole = closed && !VOID.contains(&name);
                if whole {
                    end(name, &mut out);
                }
                plain = !closed && matches!(name, "script" | "style");
            }
            Token::End(name) => {
                let name = name.rsplit(':').next().unwrap_or(&name);
                plain = false;
                if !VOID.contains(&name) {
                    end(name, &mut out);
                }
            }
        }
    }
}

fn end(name: &str, out: &mut String) {
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// What is wrong with a text that is not XML: the line, the place on it, and why.
pub type Wrong = (usize, usize, String);

/// The deepest that elements may stand in each other.
const DEEPEST: usize = 2000;

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

type Attrs = Vec<(String, String)>;

fn is_name(c: char, first: bool) -> bool {
    c.is_alphabetic()
        || matches!(c, '_' | ':')
        || !first
            && (c.is_alphanumeric() || matches!(c, '-' | '.' | '\u{b7}' | '\u{300}'..='\u{36f}'))
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    fn take(&mut self, what: &str) -> bool {
        let found = self.rest().starts_with(what);
        if found {
            self.at += what.len();
        }
        found
    }

    fn space(&mut self) -> bool {
        let rest = self.rest();
        let long = rest.len() - rest.trim_start_matches([' ', '\t', '\r', '\n']).len();
        self.at += long;
        long > 0
    }

    fn name(&mut self) -> Result<&'a str, &'static str> {
        let rest = self.rest();
        let mut first = true;
        let end = rest.find(|c| !is_name(c, core::mem::take(&mut first)));
        let name = &rest[..end.unwrap_or(rest.len())];
        self.at += name.len();
        if name.is_empty() {
            return Err("StartTag: invalid element name");
        }
        Ok(name)
    }

    /// All up to `end`, which is passed by.
    fn until(&mut self, end: &str, why: &'static str) -> Result<&'a str, &'static str> {
        let long = self.rest().find(end).ok_or(why)?;
        let found = &self.rest()[..long];
        self.at += long + end.len();
        Ok(found)
    }

    /// Words with what stands for letters made those.
    fn words(&self, text: &str) -> Result<String, String> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut out = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(at) = rest.find('&') {
            out.push_str(&rest[..at]);
            let inner = &rest[at + 1..];
            let end = inner.find(';').ok_or("EntityRef: expecting ';'")?;
            let name = &inner[..end];
            let number = name.strip_prefix('#').map(|n| match n.strip_prefix('x') {
                Some(hex) => u32::from_str_radix(hex, 16),
                None => n.parse(),
            });
            out.push(match (name, number) {
                (_, Some(n)) => n
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or("xmlParseCharRef: invalid xmlChar value")?,
                ("lt", _) => '<',
                ("gt", _) => '>',
                ("amp", _) => '&',
                ("quot", _) => '"',
                ("apos", _) => '\'',
                _ => return Err(alloc::format!("Entity '{name}' not defined")),
            });
            rest = &inner[end + 1..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// What stands in a tag after its name, and whether it is closed at once.
    fn attrs(&mut self, name: &str) -> Result<(Attrs, bool), String> {
        let mut all = Attrs::new();
        loop {
            let apart = self.space();
            if self.take("/>") {
                return Ok((all, true));
            }
            if self.take(">") {
                return Ok((all, false));
            }
            if self.rest().is_empty() || !apart && !all.is_empty() {
                return Err(match all.is_empty() {
                    true => alloc::format!("Couldn't find end of Start Tag {name}"),
                    false => "attributes construct error".to_string(),
                });
            }
            let key = self.name().map_err(|_| "error parsing attribute name")?;
            self.space();
            if !self.take("=") {
                return Err(alloc::format!(
                    "Specification mandates value for attribute {key}"
                ));
            }
            self.space();
            let quote = match self.rest().chars().next() {
                Some('"') => "\"",
                Some('\'') => "'",
                _ => return Err("AttValue: \" or ' expected".to_string()),
            };
            self.at += 1;
            let value = self.until(quote, "AttValue: ' expected")?;
            if value.contains('<') {
                return Err("Unescaped '<' not allowed in attributes values".to_string());
            }
            let value = self.words(value)?.replace(['\n', '\t'], " ");
            if all.iter().any(|a| a.0 == key) {
                return Err(alloc::format!("Attribute {key} redefined"));
            }
            all.push((key.to_string(), value));
        }
    }
}

/// Reads XML: what stands outermost, and what is wrong with the rest of it.
pub fn read(text: &str) -> (Vec<Node>, Option<Wrong>) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut r = Reader { text, at: 0 };
    let mut open: Vec<Element> = Vec::new();
    let mut top: Vec<Node> = Vec::new();
    let wrong = parts(&mut r, &mut open, &mut top).err();
    while let Some(last) = open.pop() {
        let to = open.last_mut().map_or(&mut top, |o| &mut o.children);
        to.push(Node::Element(last));
    }
    let wrong = wrong.map(|why| {
        let before = &text[..r.at.min(text.len())];
        let line = before.matches('\n').count() + 1;
        let place = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        (line, place, why)
    });
    (top, wrong)
}

fn parts(r: &mut Reader<'_>, open: &mut Vec<Element>, top: &mut Vec<Node>) -> Result<(), String> {
    let mut whole = false;
    if r.rest().trim_start().starts_with("<?xml") && !r.rest().starts_with("<?xml") {
        r.space();
        return Err("XML or text declaration not at start of entity".to_string());
    }
    loop {
        let rest = r.rest();
        if rest.is_empty() {
            return match (open.last(), whole) {
                (Some(last), _) => Err(alloc::format!(
                    "Premature end of data in tag {} line 1",
                    last.tag
                )),
                (None, false) => Err("Document is empty".to_string()),
                _ => Ok(()),
            };
        }
        let long = rest.find('<').unwrap_or(rest.len());
        if long > 0 {
            let words = &rest[..long];
            match open.last_mut() {
                Some(last) => {
                    let words = r.words(words)?;
                    last.children.push(Node::Text(words));
                }
                None if words.trim().is_empty() => {}
                None if whole => return Err("Extra content at the end of the document".to_string()),
                None => return Err("Start tag expected, '<' not found".to_string()),
            }
            r.at += long;
            continue;
        }
        if r.take("<!--") {
            let note = r.until("-->", "Comment not terminated")?;
            let note = Node::Element(Element {
                key: 0,
                tag: COMMENT.to_string(),
                attrs: Vec::from([(String::new(), note.to_string())]),
                children: Vec::new(),
            });
            open.last_mut()
                .map_or(&mut *top, |o| &mut o.children)
                .push(note);
        } else if r.take("<![CDATA[") {
            let words = r.until("]]>", "CData section not finished")?;
            let last = open.last_mut().ok_or("Start tag expected, '<' not found")?;
            last.children.push(Node::Text(words.to_string()));
        } else if r.take("<?") {
            r.until("?>", "ParsePI: PI never end ...")?;
        } else if r.take("<!DOCTYPE") {
            // What it may define is not read.
            let (mut deep, mut end) = (0, None);
            for (i, c) in r.rest().char_indices() {
                match c {
                    '[' => deep += 1,
                    ']' => deep -= 1,
                    '>' if deep <= 0 => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            r.at += end.ok_or("DOCTYPE improperly terminated")? + 1;
        } else if r.take("</") {
            let name = r.name()?;
            r.space();
            if !r.take(">") {
                return Err("expected '>'".to_string());
            }
            match open.pop() {
                Some(last) if last.tag == name => {
                    whole |= open.is_empty();
                    let to = open.last_mut().map_or(&mut *top, |o| &mut o.children);
                    to.push(Node::Element(last));
                }
                Some(last) => {
                    let why = alloc::format!(
                        "Opening and ending tag mismatch: {} line 1 and {name}",
                        last.tag
                    );
                    open.push(last);
                    return Err(why);
                }
                None => return Err("Extra content at the end of the document".to_string()),
            }
        } else {
            r.at += 1;
            if open.is_empty() && whole {
                r.at -= 1;
                return Err("Extra content at the end of the document".to_string());
            }
            let name = r.name()?;
            let (attrs, closed) = r.attrs(name)?;
            if open.len() >= DEEPEST {
                return Err("Excessive depth in document".to_string());
            }
            let new = Element {
                key: 0,
                tag: name.to_string(),
                attrs,
                children: Vec::new(),
            };
            if closed {
                whole |= open.is_empty();
                let to = open.last_mut().map_or(&mut *top, |o| &mut o.children);
                to.push(Node::Element(new));
            } else {
                open.push(new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_is_read_by_its_own_rules() {
        let (top, wrong) = read(
            "<?xml version=\"1.0\"?><!DOCTYPE a [<!ENTITY x \"y\">]>\n<a b='1 &lt; 2'><C:d/>x &amp; &#229;\
             <![CDATA[<b>]]><!-- n --><br>i</br></a>\n",
        );
        assert_eq!(wrong, None);
        let Node::Element(a) = &top[0] else {
            panic!("no element")
        };
        assert_eq!((a.tag.as_str(), a.attr("b")), ("a", Some("1 < 2")));
        assert_eq!(a.children.len(), 5);
        assert!(matches!(&a.children[0], Node::Element(e) if e.tag == "C:d"));
        assert!(matches!(&a.children[1], Node::Text(t) if t == "x & å"));
        assert!(matches!(&a.children[2], Node::Text(t) if t == "<b>"));
        for (bad, line) in [
            ("<a>", 1),
            ("<a></b>", 1),
            ("<a/><b/>", 1),
            ("<a>\n&nbsp;</a>", 1),
            ("<a b=1/>", 1),
            ("<a b='1' b='2'/>", 1),
            ("", 1),
            ("bare ord", 1),
            ("<a>\n\n<b></a>", 3),
            ("<a <", 1),
            ("<", 1),
            ("<!--", 1),
        ] {
            assert_eq!(read(bad).1.map(|w| w.0), Some(line), "{bad}");
        }
        // However it is cut, it comes to an end.
        let all = "<a b='&lt;'><!-- x --><c>å</c><![CDATA[x]]></a>";
        for end in (0..all.len()).filter(|&n| all.is_char_boundary(n)) {
            read(&all[..end]);
        }
        read(&"<a>".repeat(100_000));
    }
}
