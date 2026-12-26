// SPDX-License-Identifier: Apache-2.0
//! What an app shows, said in words: for one who cannot see the picture. Every part
//! that says or does something becomes an element with a role, a name and a state, in
//! the order the app declares them.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::tree::{Kind, Node, Tree, prop};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Text,
    Button,
    Switch,
    Checkbox,
    Field,
    Slider,
    Progress,
    Picture,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub role: Role,
    pub name: String,
    /// "på" or "av", a value, what a field holds, or "avslått"; empty when there is
    /// nothing more to say.
    pub state: String,
}

/// The label a node is given, when it has one; a field's hint is its own.
fn said(node: &Node) -> &str {
    match node.hint.is_empty() || node.is_text() {
        true => &node.text,
        false => &node.hint,
    }
}

/// The first words on the same line as node `at`, for a switch or a box that has none
/// of its own: "Høy kontrast" beside it.
fn beside(tree: &Tree, at: usize) -> String {
    let mut child = at;
    // Out through the groups it stands in, but no further than its line.
    while let Some(parent) = tree.nodes.iter().position(|n| n.children.contains(&child)) {
        if let Some(text) = first_text(tree, parent) {
            return text;
        }
        if tree.nodes[parent].kind == Kind::Row && tree.nodes[parent].children.len() > 1 {
            let lines = tree.nodes.iter().find(|n| n.children.contains(&parent));
            if lines.is_some_and(|n| n.kind == Kind::Column) {
                break;
            }
        }
        child = parent;
    }
    String::new()
}

fn first_text(tree: &Tree, at: usize) -> Option<String> {
    let node = &tree.nodes[at];
    if node.kind == Kind::Text && !node.text.is_empty() {
        return Some(node.text.clone());
    }
    node.children.iter().find_map(|&c| first_text(tree, c))
}

fn element(tree: &Tree, at: usize) -> Option<Element> {
    let node = &tree.nodes[at];
    let on = |on: bool| String::from(if on { "på" } else { "av" });
    let (role, name, state) = match node.kind {
        Kind::Text if !node.text.is_empty() => (Role::Text, node.text.clone(), String::new()),
        Kind::Button => {
            let full = said(node);
            match full.strip_suffix(", ikke tilgjengelig") {
                Some(name) => (Role::Button, name.to_string(), "avslått".into()),
                None => (Role::Button, full.to_string(), String::new()),
            }
        }
        Kind::Switch | Kind::Checkbox => {
            let role = match node.kind {
                Kind::Switch => Role::Switch,
                _ => Role::Checkbox,
            };
            let name = match said(node) {
                "" => beside(tree, at),
                name => name.to_string(),
            };
            (role, name, on(node.number(prop::ON, 0) != 0))
        }
        // What a secret holds is never said.
        Kind::Field | Kind::TextArea => {
            let held = match node.is_secret() && !node.text.is_empty() {
                true => "skjult".into(),
                false => node.text.clone(),
            };
            (Role::Field, node.hint.clone(), held)
        }
        Kind::Slider => {
            let value = node.number(prop::NUMBER, 0);
            let to = node.number(prop::TO, 100);
            let name = match said(node) {
                "" => beside(tree, at),
                name => name.to_string(),
            };
            (Role::Slider, name, format!("{value} av {to}"))
        }
        Kind::Progress => {
            let part = node.number(prop::PERCENT, 0);
            (Role::Progress, said(node).to_string(), format!("{part} %"))
        }
        Kind::Image if !node.hint.is_empty() => (Role::Picture, node.hint.clone(), String::new()),
        _ => return None,
    };
    Some(Element { role, name, state })
}

/// Every element of the picture, in the order of the app.
pub fn describe(tree: &Tree) -> Vec<Element> {
    let mut out = Vec::new();
    let mut stack: Vec<usize> = tree.roots.iter().rev().copied().collect();
    while let Some(at) = stack.pop() {
        out.extend(element(tree, at));
        stack.extend(tree.nodes[at].children.iter().rev());
    }
    out
}

/// The elements as lines of role, name and state with tabs between, as they are sent to
/// the desktop.
pub fn lines(elements: &[Element]) -> String {
    let clean = |text: &str| text.replace(['\t', '\n'], " ");
    let mut out = String::new();
    for e in elements {
        let role = match e.role {
            Role::Text => "tekst",
            Role::Button => "knapp",
            Role::Switch => "bryter",
            Role::Checkbox => "avkrysning",
            Role::Field => "felt",
            Role::Slider => "glidebryter",
            Role::Progress => "framdrift",
            Role::Picture => "bilde",
        };
        out.push_str(&format!(
            "{role}\t{}\t{}\n",
            clean(&e.name),
            clean(&e.state)
        ));
    }
    out
}
