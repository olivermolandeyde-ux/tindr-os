// SPDX-License-Identifier: Apache-2.0
//! `Nettside` (node kind 18): a page drawn by ZELQA's own engine. It runs no script,
//! sends no form and fetches nothing; a link that is followed is only told to the app.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use zelqa_browser::css::{Style, Stylesheet};
use zelqa_browser::html::{Document, Element, MAX_PAGE_NODES, Node, parse_page};
use zelqa_browser::layout::{
    Action, FormState, Layout, MAX_INTERACTIVE, MAX_ITEMS, Paint, PxRect, layout_document,
    text_width,
};
use zelqa_design::{Appearance, Color, Palette};
use zelqa_gfx::{Family, TextFace};

/// The most style text of a page that is read.
const MAX_STYLE: usize = 64 * 1024;
const MAX_TITLE: usize = 70;
const CUT: &str = "Siden er lengre enn det ZELQA viser.";
/// What every page starts from, as browsers do it: its words keep off the edges. The
/// page's own rules come after and win.
const OWN_STYLE: &str = "body { margin: 12px }\n";

/// One page, as long as the app shows the same content from the same address.
#[derive(Debug)]
pub struct Page {
    content: String,
    address: String,
    /// What the links are read from: the page's `<base>`, or its address.
    base: String,
    pub(crate) title: String,
    doc: Document,
    sheet: Stylesheet,
    laid: RefCell<Option<(i32, Rc<Layout>)>>,
    /// What the page wants behind its words, if it says.
    pub(crate) behind: Option<Color>,
}

/// Pages are white paper, also when the system is dark: that is what they are made for.
pub(crate) fn paper() -> &'static Palette {
    Appearance::Light.palette()
}

impl Page {
    pub(crate) fn new(content: &str, address: &str) -> Self {
        let mut doc = parse_page(content);
        drop_what_is_not_shown(&mut doc.root);
        let scripted = doc.root.find_tag("script").is_some();
        let base = doc.root.find_tag("base").and_then(|b| b.attr("href"));
        let base = base.and_then(|href| zelqa_fetch::Url::parse(address)?.join(href));
        let base = base.map_or_else(|| address.to_string(), |url| url.text());
        let title = doc.root.find_tag("title").map(|t| {
            let all = words(&t.text());
            // It has one line or two above the page, not the whole window.
            match all.char_indices().nth(MAX_TITLE) {
                Some((end, _)) => format!("{}…", &all[..end]),
                None => all,
            }
        });
        let mut style = String::from(OWN_STYLE);
        take_styles(&doc.root, &mut style);
        let mut forms = false;
        arrange(&mut doc.root, false, &mut forms);
        let count = nodes_of(&doc.root);
        let onward = sent_on(&doc.root);
        give_a_body(&mut doc.root);
        if let Some(body) = doc.root.find_tag_mut("body") {
            if count >= MAX_PAGE_NODES - 1 {
                body.children.push(paragraph(CUT));
            } else if forms {
                body.children
                    .push(paragraph("Skjemaene på siden kan ikke brukes ennå."));
            } else if let Some(to) = onward.filter(|_| words(&body.text_shown()).is_empty()) {
                body.children.push(Node::Element(Element {
                    tag: "a".to_string(),
                    attrs: alloc::vec![("href".to_string(), to)],
                    children: alloc::vec![Node::Text("Siden sender deg videre hit".to_string())],
                }));
            } else if scripted && words(&body.text_shown()).is_empty() {
                body.children.push(paragraph(
                    "Denne siden viser ingenting uten skript, og ZELQA kjører ikke skript.",
                ));
            }
        }
        // A sheet too big to be read leaves the page plain, but still with a margin.
        let sheet = Stylesheet::parse(&style)
            .or_else(|_| Stylesheet::parse(OWN_STYLE))
            .unwrap_or_default();
        let mut sheet = sheet;
        // The letters of the apps: easier to read in running text than the system's.
        sheet.plain = Family::Ui;
        let mut root = Style::defaults_for("html", &Style::default());
        if let Some(html) = doc.root.find_tag("html") {
            root = sheet.resolve(html, &[], &root, 800);
        }
        let body = doc.body().map(|body| sheet.resolve(body, &[], &root, 800));
        let behind = body.and_then(|b| b.background).or(root.background);
        Self {
            behind,
            content: content.to_string(),
            address: address.to_string(),
            base,
            title: title.unwrap_or_default(),
            sheet,
            doc,
            laid: RefCell::new(None),
        }
    }

    pub(crate) fn is(&self, content: &str, address: &str) -> bool {
        self.content == content && self.address == address
    }

    /// The `#name` the page's address ends in.
    pub(crate) fn name(&self) -> Option<&str> {
        self.address.find('#').map(|at| &self.address[at..])
    }

    /// The page laid out `width` CSS pixels wide.
    pub(crate) fn laid(&self, width: i32) -> Rc<Layout> {
        if let Some((w, layout)) = &*self.laid.borrow()
            && *w == width
        {
            return layout.clone();
        }
        let form = FormState::new();
        let mut layout = layout_document(&self.doc, &self.sheet, paper(), width, &form);
        let cut = if layout.paints.len() >= MAX_ITEMS {
            // Said at the end of what is there, in the place of the last words.
            layout.paints.pop();
            Some(CUT)
        } else {
            let full = layout.interactive.len() >= MAX_INTERACTIVE;
            full.then_some("Siden har flere lenker enn ZELQA kan følge.")
        };
        if let Some(said) = cut {
            let px = 14;
            layout.paints.push(Paint::Text {
                x: 12,
                baseline: layout.height + 20,
                text: said.to_string(),
                px,
                bold: true,
                face: TextFace::default(),
                color: paper().text,
                underline: false,
                width: text_width(said, px, true, TextFace::default()),
            });
            layout.height += 32;
        }
        let layout = Rc::new(layout);
        *self.laid.borrow_mut() = Some((width, layout.clone()));
        layout
    }

    /// The links of the page laid out `width` wide, in the order they are read.
    pub(crate) fn links(&self, width: i32) -> Vec<(PxRect, String)> {
        let laid = self.laid(width);
        let links = laid.interactive.iter().filter_map(|i| match &i.action {
            Action::Link { href } => Some((i.rect, href.clone())),
            _ => None,
        });
        links.collect()
    }

    /// The full address a link of this page leads to. A link of another kind, as
    /// `mailto:`, is given as it is, for the app to say that it cannot be opened.
    pub(crate) fn lead(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        // An address with a name of its own before the path is no page.
        let head = href.split(['/', '?', '#']).next().unwrap_or("");
        // One that cannot be made out is given as it is, for the app to say so.
        let joined = |to: &str| {
            let url = zelqa_fetch::Url::parse(&self.base).and_then(|base| base.join(to));
            Some(url.map_or_else(|| to.to_string(), |url| url.text()))
        };
        let Some((scheme, rest)) = href.split_once(':').filter(|_| head.contains(':')) else {
            return joined(href);
        };
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Some(format!("{scheme}:{rest}"));
        }
        joined(&format!("{scheme}:{rest}"))
    }

    /// How far down the place a `#` link names is, laid out `width` wide.
    pub(crate) fn place(&self, href: &str, width: i32) -> Option<i32> {
        let name = href.trim().strip_prefix('#')?;
        if name.is_empty() || name == "top" {
            return Some(0);
        }
        let laid = self.laid(width);
        laid.anchors.iter().find(|a| a.0 == name).map(|a| a.1)
    }
}

/// Where a page that only sends its reader on wants them.
fn sent_on(root: &Element) -> Option<String> {
    let mut all = Vec::new();
    root.walk(&mut all);
    let refresh = all.into_iter().find(|e| {
        let kind = e.attr("http-equiv").unwrap_or("");
        e.tag == "meta" && kind.eq_ignore_ascii_case("refresh")
    })?;
    let said = refresh.attr("content")?;
    // As in `5; url='/new'`.
    let at = said.to_ascii_lowercase().find("url=")?;
    let to = said[at + 4..].trim().trim_matches(['\'', '"']);
    (!to.is_empty()).then(|| to.to_string())
}

/// The text with runs of white space made one space.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn take_styles(el: &Element, out: &mut String) {
    if el.tag == "style" {
        let text = el.text();
        if out.len() + text.len() <= MAX_STYLE {
            out.push_str(&text);
        }
        return;
    }
    for child in &el.children {
        if let Node::Element(child) = child {
            take_styles(child, out);
        }
    }
}

/// What a page says to nobody: what it hides, and drawings that are not drawn here.
fn drop_what_is_not_shown(el: &mut Element) {
    el.children.retain_mut(|child| {
        let Node::Element(inner) = child else {
            return true;
        };
        let hidden = matches!(inner.tag.as_str(), "template" | "svg" | "iframe" | "object")
            || inner.attr("hidden").is_some();
        if !hidden {
            drop_what_is_not_shown(inner);
        }
        !hidden
    });
}

fn element(tag: &str, children: Vec<Node>) -> Node {
    Node::Element(Element {
        tag: tag.to_string(),
        attrs: Vec::new(),
        children,
    })
}

fn paragraph(text: &str) -> Node {
    element("p", alloc::vec![Node::Text(text.to_string())])
}

/// Makes the page readable by an engine that knows no tables, no forms and no pictures
/// from the net: cells are divided, a picture stands as what its page calls it, and
/// fields that could not be used are left out. `linked` is whether this is inside a link.
fn arrange(el: &mut Element, linked: bool, forms: &mut bool) {
    // The line break right after `<pre>` is not part of the text.
    if el.tag == "pre"
        && let Some(Node::Text(first)) = el.children.first_mut()
        && let Some(rest) = first.strip_prefix('\n').map(str::to_string)
    {
        *first = rest;
    }
    let linked = linked || el.tag == "a";
    let row = el.tag == "tr";
    let mut cells = 0;
    let mut children = Vec::with_capacity(el.children.len());
    for mut child in core::mem::take(&mut el.children) {
        if let Node::Element(inner) = &mut child {
            if row && matches!(inner.tag.as_str(), "td" | "th") {
                if cells > 0 {
                    children.push(Node::Text(" | ".to_string()));
                }
                cells += 1;
            }
            if matches!(inner.tag.as_str(), "td" | "th") {
                in_one_line(inner);
            }
            match inner.tag.as_str() {
                "input" | "select" | "textarea" => {
                    let kind = inner.attr("type").unwrap_or("");
                    *forms |= !kind.eq_ignore_ascii_case("hidden");
                    continue;
                }
                // What a button does takes a script or a form: only its words are left.
                "button" => inner.tag = "span".to_string(),
                "img" => {
                    let mut name = words(inner.attr("alt").unwrap_or(""));
                    // A picture that is a link must leave something to click.
                    if name.is_empty() && linked {
                        name = words(inner.attr("title").unwrap_or("bilde"));
                    }
                    if !name.is_empty() {
                        children.push(Node::Text(format!(" [{name}] ")));
                    }
                    continue;
                }
                _ => {}
            }
            arrange(inner, linked, forms);
        }
        children.push(child);
    }
    el.children = children;
}

/// A table's row is one line here: what stands as boxes in a cell stands in it.
fn in_one_line(el: &mut Element) {
    let mut children = Vec::with_capacity(el.children.len());
    for mut child in core::mem::take(&mut el.children) {
        if let Node::Element(inner) = &mut child {
            in_one_line(inner);
            if matches!(
                inner.tag.as_str(),
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            ) {
                inner.tag = "span".to_string();
                children.push(child);
                children.push(Node::Text(" ".to_string()));
                continue;
            }
        }
        children.push(child);
    }
    el.children = children;
}

fn nodes_of(el: &Element) -> usize {
    let below = el.children.iter().map(|child| match child {
        Node::Element(inner) => nodes_of(inner),
        Node::Text(_) => 1,
    });
    1 + below.sum::<usize>()
}

/// Every page has an `<html>` and a `<body>`, said or not, so that rules for them reach
/// it and it has a margin like every other.
fn give_a_body(root: &mut Element) {
    if root.find_tag("html").is_none() {
        let all = core::mem::take(&mut root.children);
        root.children.push(element("html", all));
    }
    if root.find_tag("body").is_some() {
        return;
    }
    let holder = match root.children.iter_mut().find_map(|c| match c {
        Node::Element(e) if e.tag == "html" => Some(e),
        _ => None,
    }) {
        Some(html) => html,
        None => root,
    };
    let all = core::mem::take(&mut holder.children);
    let (head, rest): (Vec<Node>, Vec<Node>) = all.into_iter().partition(|c| {
        matches!(c, Node::Element(e) if matches!(e.tag.as_str(), "head" | "title" | "style" | "meta"))
    });
    holder.children = head;
    holder.children.push(element("body", rest));
}
