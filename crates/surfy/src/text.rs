// SPDX-License-Identifier: Apache-2.0
//! The words and links of a page.

use zelqa_browser::html::{Element, Node, parse_page, windows_1252};
use zelqa_fetch::Url;

/// The most text kept of one page, in bytes.
const MOST_TEXT: usize = 20_000;
const MOST_TITLE: usize = 160;
/// Less than this in what a page calls its content, and the whole page is read.
const LEAST_OWN: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct Read {
    pub title: String,
    pub text: String,
    pub links: Vec<String>,
    /// Where the page says its little picture is, the best first.
    pub icons: Vec<String>,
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
    let mut icons: Vec<(bool, String)> = all
        .iter()
        .filter(|el| el.tag == "link")
        .filter_map(|el| {
            let rel = el.attr("rel")?.to_ascii_lowercase();
            if !rel
                .split_whitespace()
                .any(|r| r == "icon" || r == "apple-touch-icon")
            {
                return None;
            }
            let to = base.join(el.attr("href")?)?.text();
            // A drawing in SVG is not one that can be read here.
            (!to.contains(".svg")).then_some((!to.contains(".png"), to))
        })
        .collect();
    icons.sort_by_key(|i| i.0);
    out.icons = icons.into_iter().map(|i| i.1).collect();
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
    // Where a page says which part is its own content, that part alone is read, unless it
    // is next to nothing.
    let text_of = |el: &Element| {
        let mut text = String::new();
        shown(el, &mut text);
        words(&text, MOST_TEXT)
    };
    // A page with many articles and no main part is a front page: all of it is read.
    let one = |tag: &str| {
        let mut found = all.iter().filter(|el| el.tag == tag);
        found.next().filter(|_| found.next().is_none())
    };
    let own = all
        .iter()
        .find(|el| el.tag == "main")
        .or_else(|| one("article"));
    out.text = own.map(|el| text_of(el)).unwrap_or_default();
    if out.text.len() < LEAST_OWN {
        out.text = text_of(doc.body().unwrap_or(&doc.root));
    }
    out
}

fn heading(el: &Element) -> bool {
    matches!(el.tag.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

/// Whether a link within the page is one for getting past the menus.
fn skips(link: &Element) -> bool {
    let said = link.text().trim().to_lowercase();
    let classed = link
        .attr("class")
        .is_some_and(|c| c.to_ascii_lowercase().contains("skip"));
    classed
        || [
            "hopp ",
            "gå til ",
            "til hovedinnhold",
            "til innhold",
            "skip ",
        ]
        .iter()
        .any(|start| said.starts_with(start))
}

/// The text a reader sees, without menus and what is around the content.
fn shown(el: &Element, out: &mut String) {
    const LEFT_OUT: &[&str] = &[
        "script", "style", "noscript", "template", "svg", "nav", "footer", "form", "head", "aside",
        "dialog",
    ];
    // A link to further down the same page is a way past the menus, not something to read.
    // Other links within the page stay: headings link to themselves, and text to text.
    let skip = el.tag == "a" && el.attr("href").is_some_and(|h| h.starts_with('#')) && skips(el);
    let menu = el
        .attr("role")
        .is_some_and(|r| ["navigation", "banner", "contentinfo", "dialog"].contains(&r));
    if LEFT_OUT.contains(&el.tag.as_str())
        || skip
        || menu
        || el.attr("hidden").is_some()
        || out.len() > MOST_TEXT
    {
        return;
    }
    for child in &el.children {
        match child {
            Node::Text(text) => out.push_str(text),
            // A button is a thing to press, except where it is what a heading says.
            Node::Element(inner) if inner.tag == "button" && !heading(el) => {}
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
