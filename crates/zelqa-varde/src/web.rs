// SPDX-License-Identifier: Apache-2.0
//! `Nettside` (node kind 18): a page drawn by ZELQA's own engine. It runs no script,
//! sends no form and fetches nothing; a link that is followed is only told to the app.

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::RefCell;
use zelqa_browser::css::Stylesheet;
use zelqa_browser::html::{Document, Element, Node, parse_page};
use zelqa_browser::layout::{Action, FormState, Layout, PxRect, layout_document};
use zelqa_design::{Appearance, Palette};

/// The most style text of a page that is read.
const MAX_STYLE: usize = 64 * 1024;
/// What every page starts from, as browsers do it: its words keep off the edges. The
/// page's own rules come after and win.
const OWN_STYLE: &str = "body { margin: 12px }\n";

/// One page, as long as the app shows the same content from the same address.
#[derive(Debug)]
pub struct Page {
    content: String,
    address: String,
    pub(crate) title: String,
    doc: Document,
    sheet: Stylesheet,
    laid: RefCell<Option<(i32, Rc<Layout>)>>,
}

/// Pages are white paper, also when the system is dark: that is what they are made for.
pub(crate) fn paper() -> &'static Palette {
    Appearance::Light.palette()
}

impl Page {
    pub(crate) fn new(content: &str, address: &str) -> Self {
        let mut doc = parse_page(content);
        let title = doc.root.find_tag("title").map(|t| words(&t.text()));
        let mut style = String::from(OWN_STYLE);
        take_styles(&doc.root, &mut style);
        name_the_pictures(&mut doc.root);
        Self {
            content: content.to_string(),
            address: address.to_string(),
            title: title.unwrap_or_default(),
            // A sheet too big to be read leaves the page plain, but still with a margin.
            sheet: Stylesheet::parse(&style)
                .or_else(|_| Stylesheet::parse(OWN_STYLE))
                .unwrap_or_default(),
            doc,
            laid: RefCell::new(None),
        }
    }

    pub(crate) fn is(&self, content: &str, address: &str) -> bool {
        self.content == content && self.address == address
    }

    /// The page laid out `width` CSS pixels wide.
    pub(crate) fn laid(&self, width: i32) -> Rc<Layout> {
        if let Some((w, layout)) = &*self.laid.borrow()
            && *w == width
        {
            return layout.clone();
        }
        let form = FormState::new();
        let layout = layout_document(&self.doc, &self.sheet, paper(), width, &form);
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

    /// The full address a link of this page leads to, if it leads to another page.
    pub(crate) fn lead(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        // An address with a name of its own before the path, as `mailto:`, is no page.
        let head = href.split(['/', '?', '#']).next().unwrap_or("");
        let other = head.ends_with(':') || (head.contains(':') && !href.contains("://"));
        if other && !href.starts_with("http:") && !href.starts_with("https:") {
            return None;
        }
        let base = zelqa_fetch::Url::parse(&self.address)?;
        Some(base.join(href)?.text())
    }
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

/// Pictures are not fetched yet: each stands as what its page calls it.
fn name_the_pictures(el: &mut Element) {
    for child in &mut el.children {
        let Node::Element(inner) = child else {
            continue;
        };
        if inner.tag == "img" {
            let name = words(inner.attr("alt").unwrap_or(""));
            let shown = if name.is_empty() {
                String::new()
            } else {
                format!(" [{name}] ")
            };
            *child = Node::Text(shown);
        } else {
            name_the_pictures(inner);
        }
    }
}
