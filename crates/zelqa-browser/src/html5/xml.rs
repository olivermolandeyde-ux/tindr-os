// SPDX-License-Identifier: Apache-2.0
//! Pages that are written as XML: every `<x/>` is a whole element there, scripts and sheets
//! name letters as other words do, and `<![CDATA[` may stand anywhere.

use alloc::string::String;

use super::tokens::{Token, Tokens};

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
