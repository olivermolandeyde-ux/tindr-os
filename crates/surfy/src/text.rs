// SPDX-License-Identifier: Apache-2.0
//! The words and links of a page.

use zelqa_browser::html::{Element, Node, parse_page, windows_1252};
use zelqa_fetch::Url;

/// The most text kept of one page, in bytes.
const MOST_TEXT: usize = 20_000;
const MOST_TITLE: usize = 160;

#[derive(Debug, Clone, Default)]
pub struct Read {
    pub title: String,
    pub text: String,
    pub links: Vec<String>,
    /// The page asks not to be in a search engine.
    pub hidden: bool,
}

/// The bytes of an answer as text: UTF-8, or the older Western letters.
pub fn decode(body: &[u8]) -> String {
    match std::str::from_utf8(body) {
        Ok(text) => text.to_string(),
        Err(_) => body
            .iter()
            .map(|&b| windows_1252(u32::from(b)).unwrap_or(char::from(b)))
            .collect(),
    }
}

/// Reads the page found at `address`.
pub fn read(html: &str, address: &Url) -> Read {
    let doc = parse_page(html);
    let mut out = Read::default();
    let mut follow = true;
    let mut base = address.clone();
    let mut all = Vec::new();
    doc.root.walk(&mut all);
    for el in &all {
        match el.tag.as_str() {
            "title" if out.title.is_empty() => out.title = words(&el.text(), MOST_TITLE),
            "base" => {
                if let Some(to) = el.attr("href").and_then(|href| address.join(href)) {
                    base = to;
                }
            }
            "meta"
                if el
                    .attr("name")
                    .is_some_and(|n| n.eq_ignore_ascii_case("robots")) =>
            {
                let said = el.attr("content").unwrap_or("").to_ascii_lowercase();
                out.hidden |= said.contains("noindex") || said.contains("none");
                follow &= !(said.contains("nofollow") || said.contains("none"));
            }
            _ => {}
        }
    }
    if follow {
        for el in &all {
            let nofollow = el.attr("rel").is_some_and(|r| r.contains("nofollow"));
            if el.tag == "a"
                && !nofollow
                && let Some(to) = el.attr("href").and_then(|href| base.join(href))
            {
                out.links.push(to.text());
            }
        }
    }
    let mut text = String::new();
    shown(doc.body().unwrap_or(&doc.root), &mut text);
    out.text = words(&text, MOST_TEXT);
    out
}

/// The text a reader sees, without menus and what is around the content.
fn shown(el: &Element, out: &mut String) {
    const LEFT_OUT: &[&str] = &[
        "script", "style", "noscript", "template", "svg", "nav", "footer", "form", "head",
    ];
    if LEFT_OUT.contains(&el.tag.as_str()) || el.attr("hidden").is_some() || out.len() > MOST_TEXT {
        return;
    }
    for child in &el.children {
        match child {
            Node::Text(text) => out.push_str(text),
            Node::Element(inner) => shown(inner, out),
        }
    }
    out.push(' ');
}

/// The text with runs of white space made one space, cut to `most` bytes.
fn words(text: &str, most: usize) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if out.len() + word.len() + 1 > most {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}
