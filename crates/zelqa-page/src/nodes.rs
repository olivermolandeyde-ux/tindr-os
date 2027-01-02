// SPDX-License-Identifier: Apache-2.0
//! The elements of a page as scripts have hold of them. They are objects of the machine
//! that runs the scripts, so what nobody speaks of any more goes away by itself.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::Cell;

use zelqa_browser::html::{self, COMMENT, OLD_WAYS, Of, parse_inside, parse_whole};
use zelqa_browser::html5::read_xml;
use zelqa_browser::web::faults::{self, WRONG};
use zelqa_browser::web::fields::{ON, VALUE};
use zelqa_browser::web::pictures::{self, BOARD};
use zelqa_browser::web::sheet::{
    HOST, Live, MODAL, POPPED, SHADE, Selector, UNKNOWN, live_fits, read_selectors,
};
use zelqa_js::{Args, Id, Kind, Marker, NONE, Native, Res, Text, Thing, Value, Vm};

use crate::state::{Page, page, page_of};

/// The deepest that elements are gone into.
const DEEPEST: u32 = 400;

pub const ELEMENT: u8 = 1;
pub const TEXT: u8 = 3;
pub const NOTE: u8 = 8;
pub const DOCUMENT: u8 = 9;
pub const FRAGMENT: u8 = 11;

/// One element, text or comment.
#[derive(Debug)]
pub struct Node {
    pub kind: u8,
    /// The tag, in small letters unless it is of a drawing.
    pub tag: Rc<str>,
    /// Of a drawing (`svg`) and not of the page.
    pub drawn: bool,
    /// Of a document in XML: the namespace it is in, or nothing for none.
    pub ns: Option<Rc<str>>,
    pub attrs: Vec<(Rc<str>, Rc<str>)>,
    pub text: Text,
    /// Rules put in a `<style>` one by one.
    pub rules: String,
    /// The user has written in it, and no script since.
    pub typed: bool,
    /// What is marked in it, in units of its text; the caret is at the end.
    pub caret: Option<(u32, u32)>,
    pub parent: Id,
    pub first: Id,
    pub last: Id,
    pub next: Id,
    pub before: Id,
    /// What a `<template>` holds, or the shadow of an element; of a shadow, what casts it.
    pub inner: Id,
    /// What is written in a field, and whether it is ticked, once that is not as the page
    /// says it.
    pub value: Option<Text>,
    pub on: Option<bool>,
    /// Whether it stands over all else: 1 for a dialog that keeps from it, 2 for a popover.
    pub modal: u8,
    /// The page in a frame that has no address: what is in it is there as on this one.
    pub framed: bool,
    /// A script that has been run, or is to be.
    pub begun: bool,
    /// What the page was like when it, or something in it, was changed last.
    pub touched: u64,
}

impl Node {
    pub fn new(kind: u8, tag: Rc<str>) -> Self {
        Node {
            kind,
            tag,
            drawn: false,
            ns: None,
            attrs: Vec::new(),
            text: Text::empty(),
            rules: String::new(),
            typed: false,
            caret: None,
            parent: NONE,
            first: NONE,
            last: NONE,
            next: NONE,
            before: NONE,
            inner: NONE,
            value: None,
            on: None,
            modal: 0,
            framed: false,
            begun: false,
            touched: 0,
        }
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        let found = self.attrs.iter().find(|a| &*a.0 == name);
        found.map(|a| &*a.1)
    }
}

impl Thing for Node {
    fn see(&self, m: &mut Marker) {
        for id in [
            self.parent,
            self.first,
            self.last,
            self.next,
            self.before,
            self.inner,
        ] {
            m.id(id);
        }
    }
}

pub fn node(vm: &Vm, id: Id) -> Option<&Node> {
    if id == NONE {
        return None;
    }
    match &vm.heap.obj(id).kind {
        Kind::Host(thing) => {
            let any: &dyn core::any::Any = &**thing;
            any.downcast_ref()
        }
        _ => None,
    }
}

pub fn node_mut(vm: &mut Vm, id: Id) -> Option<&mut Node> {
    if id == NONE {
        return None;
    }
    match &mut vm.heap.obj_mut(id).kind {
        Kind::Host(thing) => {
            let any: &mut dyn core::any::Any = &mut **thing;
            any.downcast_mut()
        }
        _ => None,
    }
}

fn link(vm: &Vm, id: Id, f: fn(&Node) -> Id) -> Id {
    node(vm, id).map_or(NONE, f)
}

/// A node that is in no tree yet.
pub fn make(vm: &mut Vm, new: Node) -> Id {
    let proto = page(vm).proto_of(&new);
    vm.make(proto, Kind::Host(Box::new(new)))
}

/// Puts what `parse_whole` has read into the tree, under `to`.
pub fn plant(vm: &mut Vm, to: Id, all: Vec<html::Node>, drawn: bool) {
    for one in all {
        let id = match one {
            html::Node::Text(text) => {
                // The words of one place are one text, however they were read.
                let last = link(vm, to, |n| n.last);
                if let Some(old) = node_mut(vm, last)
                    && old.kind == TEXT
                {
                    old.text = old.text.join(&Text::from(text));
                    continue;
                }
                let mut new = Node::new(TEXT, Rc::from("#text"));
                new.text = Text::from(text);
                make(vm, new)
            }
            html::Node::Element(el) if el.tag == COMMENT => {
                let mut new = Node::new(NOTE, Rc::from("#comment"));
                new.text = Text::from(el.attrs.first().map_or("", |a| a.1.as_str()));
                make(vm, new)
            }
            // The shadow of what it stands in, written out in the page.
            html::Node::Element(el)
                if el.tag == "template"
                    && page(vm).shades
                    && el.attr("shadowrootmode").is_some()
                    && node(vm, to).is_some_and(|n| n.kind == ELEMENT && n.inner == NONE) =>
            {
                let into = make(vm, Node::new(FRAGMENT, Rc::from("#document-fragment")));
                for (one, other) in [(to, into), (into, to)] {
                    if let Some(node) = node_mut(vm, one) {
                        node.inner = other;
                    }
                }
                plant(vm, into, el.children, false);
                continue;
            }
            html::Node::Element(el) => {
                let is_drawn = drawn || el.tag == "svg";
                let own = |name: &str| match is_drawn {
                    true => drawn_name(name).to_string(),
                    false => name.to_string(),
                };
                let tag = page(vm).name(&own(&el.tag));
                let mut new = Node::new(ELEMENT, tag);
                new.drawn = is_drawn;
                for (name, value) in el.attrs {
                    let name = page(vm).name(&own(&name));
                    new.attrs.push((name, Rc::from(value)));
                }
                let inside = new.drawn && el.tag != "foreignobject";
                let id = make(vm, new);
                add(vm, to, id, NONE);
                let mut into = id;
                if el.tag == "template" {
                    into = make(vm, Node::new(FRAGMENT, Rc::from("#document-fragment")));
                    if let Some(node) = node_mut(vm, id) {
                        node.inner = into;
                    }
                }
                plant(vm, into, el.children, inside);
                continue;
            }
        };
        add(vm, to, id, NONE);
    }
}

pub const XHTML: &str = "http://www.w3.org/1999/xhtml";
pub const SVG: &str = "http://www.w3.org/2000/svg";

/// The namespaces that count where something stands: by their short names, the inner last.
type Spaces = Vec<(Rc<str>, Rc<str>)>;

/// As [`plant`], for what has been read as XML.
fn plant_xml(vm: &mut Vm, to: Id, all: Vec<html::Node>, spaces: &mut Spaces) {
    for one in all {
        let el = match one {
            html::Node::Element(el) if el.tag != COMMENT => el,
            plain => {
                plant(vm, to, Vec::from([plain]), false);
                continue;
            }
        };
        let around = spaces.len();
        for (name, value) in &el.attrs {
            let short = match name.strip_prefix("xmlns") {
                Some("") => "",
                Some(rest) => rest.strip_prefix(':').unwrap_or(""),
                None => continue,
            };
            let own = (page(vm).name(short), page(vm).name(value));
            spaces.push(own);
        }
        let short = el.tag.split_once(':').map_or("", |t| t.0);
        let space = spaces.iter().rev().find(|s| &*s.0 == short);
        let space = space.map_or_else(|| Rc::from(""), |s| s.1.clone());
        let mut new = Node::new(ELEMENT, page(vm).name(&el.tag));
        new.drawn = &*space != XHTML;
        new.ns = Some(space);
        for (name, value) in el.attrs {
            let name = page(vm).name(&name);
            new.attrs.push((name, Rc::from(value)));
        }
        let id = make(vm, new);
        add(vm, to, id, NONE);
        plant_xml(vm, id, el.children, spaces);
        spaces.truncate(around);
    }
}

/// What is written in small letters by those who read HTML, and stands otherwise in a
/// drawing (HTML § 13.2.6.1 and § 13.2.6.5).
const DRAWN_NAMES: &str = "altGlyph altGlyphDef altGlyphItem animateColor animateMotion animateTransform clipPath \
    feBlend feColorMatrix feComponentTransfer feComposite feConvolveMatrix feDiffuseLighting \
    feDisplacementMap feDistantLight feDropShadow feFlood feFuncA feFuncB feFuncG feFuncR \
    feGaussianBlur feImage feMerge feMergeNode feMorphology feOffset fePointLight feSpecularLighting \
    feSpotLight feTile feTurbulence foreignObject glyphRef linearGradient radialGradient textPath \
    attributeName attributeType baseFrequency baseProfile calcMode clipPathUnits diffuseConstant \
    edgeMode filterUnits gradientTransform gradientUnits kernelMatrix kernelUnitLength keyPoints \
    keySplines keyTimes lengthAdjust limitingConeAngle markerHeight markerUnits markerWidth \
    maskContentUnits maskUnits numOctaves pathLength patternContentUnits patternTransform \
    patternUnits pointsAtX pointsAtY pointsAtZ preserveAlpha preserveAspectRatio primitiveUnits \
    refX refY repeatCount repeatDur requiredExtensions requiredFeatures specularConstant \
    specularExponent spreadMethod startOffset stdDeviation stitchTiles surfaceScale systemLanguage \
    tableValues targetX targetY textLength viewBox viewTarget xChannelSelector yChannelSelector \
    zoomAndPan";

/// The name of an element or an attribute in a drawing, as it is written there.
fn drawn_name(name: &str) -> &str {
    let mut all = DRAWN_NAMES.split_ascii_whitespace();
    all.find(|n| n.eq_ignore_ascii_case(name)).unwrap_or(name)
}

/// Links `id`, which is in no tree, under `to`, before `before` or last.
fn add(vm: &mut Vm, to: Id, id: Id, before: Id) {
    let after = match node(vm, before) {
        Some(b) => b.before,
        None => link(vm, to, |n| n.last),
    };
    if let Some(n) = node_mut(vm, id) {
        n.parent = to;
        n.before = after;
        n.next = before;
    }
    match node_mut(vm, after) {
        Some(n) => n.next = id,
        None => {
            if let Some(n) = node_mut(vm, to) {
                n.first = id;
            }
        }
    }
    match node_mut(vm, before) {
        Some(n) => n.before = id,
        None => {
            if let Some(n) = node_mut(vm, to) {
                n.last = id;
            }
        }
    }
}

/// Moves `id` without a word to anyone: for the page as it is being read.
pub fn move_to(vm: &mut Vm, to: Id, id: Id, before: Id) {
    if link(vm, id, |n| n.parent) != NONE {
        unlink(vm, id);
    }
    add(vm, to, id, before);
}

fn unlink(vm: &mut Vm, id: Id) {
    let Some(n) = node_mut(vm, id) else {
        return;
    };
    let (parent, before, next) = (n.parent, n.before, n.next);
    (n.parent, n.before, n.next) = (NONE, NONE, NONE);
    match node_mut(vm, before) {
        Some(b) => b.next = next,
        None => {
            if let Some(p) = node_mut(vm, parent) {
                p.first = next;
            }
        }
    }
    match node_mut(vm, next) {
        Some(n) => n.before = before,
        None => {
            if let Some(p) = node_mut(vm, parent) {
                p.last = before;
            }
        }
    }
}

/// What comes after a script on the page and is not there yet while it runs: for each
/// element it stands in, that element, and what of it is still to come, in a node that is
/// held on to by its number.
pub struct ToCome(Vec<(Id, Id, u32)>);

/// Takes away all that comes after `id` on the page.
pub fn cut_after(vm: &mut Vm, id: Id) -> ToCome {
    let mut all = Vec::new();
    let mut at = id;
    while is_connected(vm, id) || !all.is_empty() {
        let (parent, next) = (link(vm, at, |n| n.parent), link(vm, at, |n| n.next));
        if parent == NONE {
            break;
        }
        if next != NONE {
            let kept = make(vm, Node::new(FRAGMENT, Rc::from("#document-fragment")));
            let held = vm.hold(Value::Obj(kept));
            let last = link(vm, parent, |n| n.last);
            relink(vm, (parent, kept), (next, last), at);
            all.push((parent, kept, held));
        }
        at = parent;
    }
    ToCome(all)
}

/// Moves the children `first` to `last` of one node to the end of another.
fn relink(vm: &mut Vm, (from, to): (Id, Id), (first, last): (Id, Id), before: Id) {
    let mut at = first;
    while at != NONE {
        let Some(n) = node_mut(vm, at) else {
            break;
        };
        n.parent = to;
        at = n.next;
    }
    match node_mut(vm, before) {
        Some(b) => b.next = NONE,
        None => {
            if let Some(n) = node_mut(vm, from) {
                n.first = NONE;
            }
        }
    }
    if let Some(n) = node_mut(vm, from) {
        n.last = before;
    }
    let after = link(vm, to, |n| n.last);
    if let Some(n) = node_mut(vm, first) {
        n.before = after;
    }
    match node_mut(vm, after) {
        Some(a) => a.next = first,
        None => {
            if let Some(n) = node_mut(vm, to) {
                n.first = first;
            }
        }
    }
    if let Some(n) = node_mut(vm, to) {
        n.last = last;
    }
}

/// Puts back what [`cut_after`] took away, after all that has been put there since. Gives
/// what it was, each with what is in it.
pub fn put_back(vm: &mut Vm, gone: ToCome) -> Vec<Id> {
    let mut all = Vec::new();
    for (parent, kept, held) in gone.0 {
        let (first, last) = (link(vm, kept, |n| n.first), link(vm, kept, |n| n.last));
        all.extend(children(vm, kept));
        if first != NONE {
            relink(vm, (kept, parent), (first, last), NONE);
        }
        vm.let_go(held);
    }
    all
}

/// Tells of the elements that have now been read, up to `end`: those of the page's own
/// come to life, and those who watch the page hear of it.
pub fn now_read(vm: &mut Vm, tops: Vec<Id>, end: Id) -> Res<()> {
    let (customs, observed) = (page(vm).customs, page(vm).observed);
    if !customs && !observed {
        return Ok(());
    }
    let mut new = Vec::new();
    'all: for top in tops {
        let mut at = top;
        while at != NONE {
            new.push(at);
            if at == end {
                break 'all;
            }
            at = onward(vm, top, at);
        }
    }
    for id in new {
        let own = node(vm, id).is_some_and(|n| n.kind == ELEMENT && n.tag.contains('-'));
        let told_all = [Value::Obj(id), Value::Bool(observed), Value::Bool(own)];
        if observed || own {
            told(vm, "parsed", &told_all)?;
        }
    }
    Ok(())
}

pub fn children(vm: &Vm, id: Id) -> Vec<Id> {
    let mut all = Vec::new();
    let mut at = link(vm, id, |n| n.first);
    while at != NONE {
        all.push(at);
        at = link(vm, at, |n| n.next);
    }
    all
}

/// The next inside `top` in the order they are read, `at` itself being the one before.
pub fn onward(vm: &Vm, top: Id, at: Id) -> Id {
    let first = link(vm, at, |n| n.first);
    if first != NONE {
        return first;
    }
    let mut up = at;
    while up != top && up != NONE {
        let next = link(vm, up, |n| n.next);
        if next != NONE {
            return next;
        }
        up = link(vm, up, |n| n.parent);
    }
    NONE
}

/// The top of the tree it is in; through shadows to what casts them when `out`.
fn root(vm: &Vm, id: Id) -> Id {
    let mut at = id;
    loop {
        let up = link(vm, at, |n| n.parent);
        if up == NONE {
            return at;
        }
        at = up;
    }
}

/// The page is changed at `id`, and so is all that holds it.
pub fn touch(vm: &mut Vm, id: Id) {
    page(vm).changed();
    let version = page(vm).version;
    let mut at = id;
    while let Some(n) = node_mut(vm, at) {
        n.touched = version;
        let up = if n.parent == NONE && n.kind == FRAGMENT {
            n.inner
        } else {
            n.parent
        };
        let p = page(vm);
        if at == p.doc {
            p.stirred = version;
        }
        at = up;
    }
}

/// What casts the shadow `id`, if it is one.
fn host_of(vm: &Vm, id: Id) -> Id {
    node(vm, id)
        .filter(|n| n.kind == FRAGMENT)
        .map_or(NONE, |n| n.inner)
}

pub fn is_connected(vm: &mut Vm, id: Id) -> bool {
    let mut at = root(vm, id);
    let doc = page(vm).doc;
    // A shadow is where its element is.
    for _ in 0..64 {
        if at == doc {
            return true;
        }
        match host_of(vm, at) {
            NONE => return node(vm, at).is_some_and(|n| n.framed),
            host => at = root(vm, host),
        }
    }
    false
}

fn holds(vm: &Vm, id: Id, inner: Id) -> bool {
    let mut at = inner;
    while at != NONE {
        if at == id {
            return true;
        }
        at = link(vm, at, |n| n.parent);
    }
    false
}

fn all_text(vm: &Vm, id: Id, out: &mut Vec<u16>) {
    let mut at = id;
    loop {
        if let Some(n) = node(vm, at)
            && n.kind == TEXT
        {
            out.extend(n.text.units());
        }
        at = onward(vm, id, at);
        if at == NONE {
            return;
        }
    }
}

// ----- what scripts call -----

fn this_id(vm: &mut Vm, a: Args) -> Res<Id> {
    if let Value::Obj(id) = vm.this(a)
        && node(vm, id).is_some()
    {
        return Ok(id);
    }
    vm.type_error("Illegal invocation")
}

fn node_arg(vm: &mut Vm, a: Args, at: usize) -> Res<Id> {
    if let Value::Obj(id) = vm.arg(a, at)
        && node(vm, id).is_some()
    {
        return Ok(id);
    }
    let at = at + 1;
    vm.type_error(&alloc::format!("parameter {at} is not of type 'Node'."))
}

fn some(id: Id) -> Value {
    if id == NONE {
        Value::Null
    } else {
        Value::Obj(id)
    }
}

pub fn string_arg(vm: &mut Vm, a: Args, at: usize) -> Res<String> {
    let v = vm.arg(a, at);
    vm.to_string(&v)
}

/// Tells the scripts of what has become of the tree, when they asked to be told.
fn told(vm: &mut Vm, hook: &str, args: &[Value]) -> Res<()> {
    let hooks = Value::Obj(page(vm).hooks);
    let key = vm.key(hook);
    let f = vm.get(&hooks, key)?;
    if vm.is_callable(&f) {
        vm.call(&f, &hooks, args)?;
    }
    Ok(())
}

/// Whether anything in `id` does something by being put on the page.
fn acts(vm: &mut Vm, id: Id) -> bool {
    let mut at = id;
    while at != NONE {
        if let Some(n) = node(vm, at)
            && n.kind == ELEMENT
        {
            let tag: &str = &n.tag;
            if tag.contains('-')
                || matches!(
                    tag,
                    "slot" | "script" | "link" | "img" | "iframe" | "style" | "template"
                )
                || n.attr("is").is_some()
                || n.inner != NONE
            {
                return true;
            }
        }
        at = onward(vm, id, at);
    }
    false
}

/// Puts `id` under `to`: a fragment is emptied into it.
fn put_in(vm: &mut Vm, to: Id, id: Id, before: Id) -> Res<()> {
    if holds(vm, id, to) {
        let why =
            "Failed to execute 'appendChild' on 'Node': The new child element contains the parent.";
        return fail(vm, "HierarchyRequestError", why);
    }
    let before = if before == id {
        link(vm, id, |n| n.next)
    } else {
        before
    };
    let all = match node(vm, id).map(|n| n.kind) {
        Some(FRAGMENT) => children(vm, id),
        _ => Vec::from([id]),
    };
    for &one in &all {
        take_out(vm, one)?;
        add(vm, to, one, before);
    }
    touch(vm, to);
    let connected = is_connected(vm, to);
    if page(vm).observed {
        let next = some(before);
        let last = all.first().map_or(NONE, |&f| link(vm, f, |n| n.before));
        let list: Vec<Value> = all.iter().map(|&id| Value::Obj(id)).collect();
        let list = vm.list(list);
        told(vm, "added", &[Value::Obj(to), list, some(last), next])?;
    }
    refilled(vm, to)?;
    if connected {
        for one in all {
            if acts(vm, one) {
                told(vm, "entered", &[Value::Obj(one)])?;
            }
        }
    }
    Ok(())
}

/// What is in `id` has changed: its shadow may have places for it.
fn refilled(vm: &mut Vm, id: Id) -> Res<()> {
    let casts = |n: &Node| n.kind == ELEMENT && n.inner != NONE && &*n.tag != "template";
    match node(vm, id).is_some_and(casts) {
        true => told(vm, "refill", &[Value::Obj(id)]),
        false => Ok(()),
    }
}

/// Takes `id` out of where it is.
fn take_out(vm: &mut Vm, id: Id) -> Res<()> {
    let Some(n) = node(vm, id) else {
        return Ok(());
    };
    let (parent, before, next) = (n.parent, n.before, n.next);
    if parent == NONE {
        return Ok(());
    }
    let left = page(vm).customs && is_connected(vm, id) && acts(vm, id);
    unlink(vm, id);
    touch(vm, parent);
    if page(vm).observed {
        let args = [Value::Obj(parent), Value::Obj(id), some(before), some(next)];
        told(vm, "removed", &args)?;
    }
    if left {
        told(vm, "left", &[Value::Obj(id)])?;
    }
    refilled(vm, parent)
}

/// A `DOMException`.
pub fn fail<T>(vm: &mut Vm, name: &str, why: &str) -> Res<T> {
    let hooks = Value::Obj(page(vm).hooks);
    let key = vm.key("fail");
    let f = vm.get(&hooks, key)?;
    let (name, why) = (vm.text(name), vm.text(why));
    vm.call(&f, &hooks, &[name, why])?;
    vm.type_error("failed")
}

fn append(vm: &mut Vm, a: Args) -> Res {
    let (to, id) = (this_id(vm, a)?, node_arg(vm, a, 0)?);
    put_in(vm, to, id, NONE)?;
    Ok(Value::Obj(id))
}

fn insert(vm: &mut Vm, a: Args) -> Res {
    let (to, id) = (this_id(vm, a)?, node_arg(vm, a, 0)?);
    let before = match vm.arg(a, 1) {
        Value::Undef | Value::Null => NONE,
        _ => node_arg(vm, a, 1)?,
    };
    if before != NONE && link(vm, before, |n| n.parent) != to {
        let why = "Failed to execute 'insertBefore' on 'Node': The node before which the new node is to be inserted is not a child of this node.";
        return fail(vm, "NotFoundError", why);
    }
    put_in(vm, to, id, before)?;
    Ok(Value::Obj(id))
}

fn remove_child(vm: &mut Vm, a: Args) -> Res {
    let (to, id) = (this_id(vm, a)?, node_arg(vm, a, 0)?);
    if link(vm, id, |n| n.parent) != to {
        let why = "Failed to execute 'removeChild' on 'Node': The node to be removed is not a child of this node.";
        return fail(vm, "NotFoundError", why);
    }
    take_out(vm, id)?;
    Ok(Value::Obj(id))
}

fn copied(vm: &mut Vm, id: Id, deep: bool, depth: u32) -> Id {
    let Some(n) = node(vm, id) else {
        return NONE;
    };
    let mut new = Node::new(n.kind, n.tag.clone());
    new.drawn = n.drawn;
    new.ns = n.ns.clone();
    new.attrs = n.attrs.clone();
    new.text = n.text.clone();
    let inner = if &*n.tag == "template" { n.inner } else { NONE };
    let made = make(vm, new);
    if depth > DEEPEST {
        return made;
    }
    // Held on to while the rest is made: nothing is let go before the script goes on.
    if inner != NONE {
        let inner = copied(vm, inner, true, depth + 1);
        if let Some(n) = node_mut(vm, made) {
            n.inner = inner;
        }
    }
    if deep {
        for child in children(vm, id) {
            let child = copied(vm, child, true, depth + 1);
            add(vm, made, child, NONE);
        }
    }
    made
}

/// All of the children go, and `new` come instead.
fn refill(vm: &mut Vm, to: Id, new: Vec<Id>) -> Res<()> {
    for old in children(vm, to) {
        take_out(vm, old)?;
    }
    for id in new {
        put_in(vm, to, id, NONE)?;
    }
    touch(vm, to);
    Ok(())
}

fn set_text(vm: &mut Vm, id: Id, text: Text) -> Res<()> {
    let kind = node(vm, id).map_or(0, |n| n.kind);
    if matches!(kind, TEXT | NOTE) {
        let old = node_mut(vm, id).map(|n| core::mem::replace(&mut n.text, text));
        touch(vm, id);
        if page(vm).observed {
            let old = old.map_or(Value::Null, Value::Str);
            told(vm, "said", &[Value::Obj(id), old])?;
        }
        return Ok(());
    }
    // The most common of all: the only text there is becomes another.
    let mut new = Vec::new();
    if !text.is_empty() {
        let mut n = Node::new(TEXT, Rc::from("#text"));
        n.text = text;
        new.push(make(vm, n));
    }
    refill(vm, id, new)
}

/// What markup stands for in the element `inside`, in a fragment of its own.
fn read_markup(vm: &mut Vm, text: &str, inside: Id) -> Id {
    let made = make(vm, Node::new(FRAGMENT, Rc::from("#document-fragment")));
    let (name, of) = match node(vm, inside) {
        Some(n) if n.kind == ELEMENT => {
            let of = match (n.drawn, &*n.tag) {
                (true, _) => Of::Svg,
                (_, "math") => Of::Math,
                _ => Of::Html,
            };
            (n.tag.to_ascii_lowercase(), of)
        }
        _ => (String::from("body"), Of::Html),
    };
    // What stands in these is HTML again.
    let drawn = of == Of::Svg && !matches!(&*name, "foreignobject" | "desc" | "title");
    let read = parse_inside(text, &name, of);
    plant(vm, made, read, drawn);
    // Scripts that come this way are not run.
    let mut left = children(vm, made);
    while let Some(at) = left.pop() {
        left.extend(children(vm, at));
        if let Some(n) = node_mut(vm, at).filter(|n| &*n.tag == "script") {
            n.begun = true;
        }
    }
    made
}

fn escaped(text: &str, in_attr: bool, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            '"' if in_attr => out.push_str("&quot;"),
            '<' if !in_attr => out.push_str("&lt;"),
            '>' if !in_attr => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn write_markup(vm: &Vm, id: Id, itself: bool, out: &mut String, depth: u32) {
    let Some(n) = node(vm, id) else {
        return;
    };
    if depth > DEEPEST {
        return;
    }
    let raw = matches!(
        &*n.tag,
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes"
    );
    match n.kind {
        TEXT => {
            let above = link(vm, n.parent, |_| 1);
            let plain = above == 1
                && node(vm, n.parent).is_some_and(|p| matches!(&*p.tag, "script" | "style"));
            let text = n.text.read();
            if plain {
                out.push_str(&text);
            } else {
                escaped(&text, false, out);
            }
            return;
        }
        NOTE => {
            out.push_str("<!--");
            out.push_str(&n.text.read());
            out.push_str("-->");
            return;
        }
        _ => {}
    }
    let whole = itself && n.kind == ELEMENT;
    if whole {
        out.push('<');
        out.push_str(&n.tag);
        for (name, value) in &n.attrs {
            out.push(' ');
            out.push_str(name);
            out.push_str("=\"");
            escaped(value, true, out);
            out.push('"');
        }
        out.push('>');
        if VOID.contains(&&*n.tag) {
            return;
        }
    }
    let from = if &*n.tag == "template" && !raw {
        n.inner
    } else {
        id
    };
    for child in children(vm, from) {
        write_markup(vm, child, true, out, depth + 1);
    }
    if whole {
        out.push_str("</");
        out.push_str(&n.tag);
        out.push('>');
    }
}

/// The words of an element as they are seen: boxes stand on lines of their own.
fn words_shown(vm: &Vm, id: Id, out: &mut String, depth: u32) {
    let Some(n) = node(vm, id) else {
        return;
    };
    if n.kind == TEXT {
        for (at, word) in n.text.read().split(char::is_whitespace).enumerate() {
            if at > 0 && !out.is_empty() && !out.ends_with([' ', '\n']) {
                out.push(' ');
            }
            out.push_str(word);
        }
        return;
    }
    let tag: &str = &n.tag;
    if depth > DEEPEST
        || n.attr("hidden").is_some()
        || matches!(tag, "script" | "style" | "template" | "head" | "noscript")
    {
        return;
    }
    let line = |out: &mut String| {
        if !out.is_empty() && !out.ends_with('\n') {
            out.truncate(out.trim_end_matches(' ').len());
            out.push('\n');
        }
    };
    let own = matches!(
        tag,
        "div"
            | "p"
            | "li"
            | "ul"
            | "ol"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "main"
            | "nav"
            | "aside"
            | "table"
            | "tr"
            | "pre"
            | "blockquote"
            | "form"
            | "dl"
            | "dt"
            | "dd"
            | "figure"
    );
    if tag == "br" {
        out.push('\n');
    } else if own {
        line(out);
    }
    for child in children(vm, id) {
        words_shown(vm, child, out, depth + 1);
    }
    if own {
        line(out);
    }
}

// ----- attributes -----

/// The name as it is kept: in small letters unless it is of a drawing.
fn attr_name(vm: &mut Vm, id: Id, a: Args) -> Res<String> {
    let name = string_arg(vm, a, 0)?;
    let drawn = node(vm, id).is_some_and(|n| n.drawn);
    Ok(if drawn || !name.bytes().any(|b| b.is_ascii_uppercase()) {
        name
    } else {
        name.to_ascii_lowercase()
    })
}

/// Drawings are read with names in small letters, and scripts may ask for the others.
fn attr_of<'n>(n: &'n Node, name: &str) -> Option<&'n str> {
    n.attr(name).or_else(|| {
        let found = n
            .attrs
            .iter()
            .find(|a| n.drawn && a.0.eq_ignore_ascii_case(name));
        found.map(|a| &*a.1)
    })
}

fn get_attr(vm: &mut Vm, a: Args) -> Res {
    let id = this_id(vm, a)?;
    let name = attr_name(vm, id, a)?;
    Ok(match node(vm, id).and_then(|n| attr_of(n, &name)) {
        Some(v) => Value::Str(Text::from(v)),
        None => Value::Null,
    })
}

pub fn put_attr(vm: &mut Vm, id: Id, name: &str, value: Option<&str>) -> Res<()> {
    let name = page(vm).name(name);
    let watched = page(vm).observed || page(vm).customs;
    let Some(n) = node_mut(vm, id) else {
        return Ok(());
    };
    let at = n.attrs.iter().position(|x| x.0 == name);
    let old = match (at, value) {
        (Some(at), Some(v)) => {
            let old = core::mem::replace(&mut n.attrs[at].1, Rc::from(v));
            if &*old == v && !watched {
                return Ok(());
            }
            Some(old)
        }
        (None, Some(v)) => {
            n.attrs.push((name.clone(), Rc::from(v)));
            None
        }
        (Some(at), None) => Some(n.attrs.remove(at).1),
        (None, None) => return Ok(()),
    };
    let custom = n.tag.contains('-');
    touch(vm, id);
    if page(vm).observed || (custom && page(vm).customs) {
        let say = |v: Option<&str>| v.map_or(Value::Null, |v| Value::Str(Text::from(v)));
        let name = Value::Str(Text::from(&*name));
        told(
            vm,
            "written",
            &[Value::Obj(id), name, say(old.as_deref()), say(value)],
        )?;
    }
    Ok(())
}

fn set_attr(vm: &mut Vm, a: Args) -> Res {
    let id = this_id(vm, a)?;
    let (name, value) = (attr_name(vm, id, a)?, string_arg(vm, a, 1)?);
    if name.is_empty() || name.contains([' ', '>', '=', '"']) {
        let why =
            "Failed to execute 'setAttribute' on 'Element': this is not a valid attribute name.";
        return fail(vm, "InvalidCharacterError", why);
    }
    put_attr(vm, id, &name, Some(&value))?;
    Ok(Value::Undef)
}

// ----- finding -----

struct Seen<'v> {
    vm: &'v Vm,
    /// The list that was asked of last, and what is taken in it.
    taken: Cell<Option<(Id, Option<Id>)>>,
    scope: Option<u32>,
    page: &'v Page,
}

impl Live for Seen<'_> {
    fn tag(&self, at: u32) -> &str {
        // Of `<dc:title>` in XML the rules know the last part.
        node(self.vm, at).map_or("", |n| match (&n.ns, n.tag.split_once(':')) {
            (Some(_), Some((_, own))) => own,
            _ => &n.tag,
        })
    }
    fn attr(&self, at: u32, name: &str) -> Option<&str> {
        let n = node(self.vm, at)?;
        if name == UNKNOWN {
            return is_unknown(self.vm, n).then_some("");
        }
        n.attr(name)
    }
    fn parent(&self, at: u32) -> Option<u32> {
        let up = link(self.vm, at, |n| n.parent);
        node(self.vm, up).filter(|n| n.kind == ELEMENT).map(|_| up)
    }
    fn host(&self, at: u32) -> Option<u32> {
        Some(host_of(self.vm, link(self.vm, at, |n| n.parent))).filter(|h| *h != NONE)
    }
    fn beside(&self, at: u32, after: bool) -> Option<u32> {
        let mut at = at;
        loop {
            at = link(self.vm, at, if after { |n| n.next } else { |n| n.before });
            if node(self.vm, at)?.kind == ELEMENT {
                return Some(at);
            }
        }
    }
    fn first(&self, at: u32) -> Option<u32> {
        let first = link(self.vm, at, |n| n.first);
        match node(self.vm, first)?.kind {
            ELEMENT => Some(first),
            _ => self.beside(first, true),
        }
    }
    fn is_bare(&self, at: u32) -> bool {
        let real = |id: &Id| node(self.vm, *id).is_some_and(|n| n.kind != NOTE);
        !children(self.vm, at).iter().any(real)
    }
    fn ticked(&self, at: u32) -> bool {
        let Some(n) = node(self.vm, at) else {
            return false;
        };
        if &*n.tag == "option" {
            // Of those of a list one is taken, also when nobody has said which.
            let mut up = n.parent;
            while let Some(around) = node(self.vm, up) {
                if &*around.tag == "select" && around.attr("multiple").is_none() {
                    return chosen_in(self, up) == Some(at);
                }
                up = match &*around.tag {
                    "optgroup" => around.parent,
                    _ => break,
                };
            }
        }
        match n.on {
            Some(on) => on,
            None => self.attr(at, "checked").is_some() || self.attr(at, "selected").is_some(),
        }
    }
    fn focused(&self) -> Option<u32> {
        Some(self.page.focus).filter(|f| *f != NONE)
    }
    fn hovered(&self) -> Option<u32> {
        Some(self.page.hovered).filter(|f| *f != 0)
    }
    fn over_all(&self, at: u32) -> u8 {
        node(self.vm, at).map_or(0, |n| n.modal)
    }
    fn scope(&self) -> Option<u32> {
        self.scope
    }
    fn faults(&self, at: u32) -> Option<u16> {
        as_field(self.vm, at, faults::faults)?
    }
}

/// What is written in the field `at` now, or the value of what is chosen in it.
fn written_in(seen: &Seen<'_>, at: Id) -> String {
    let Some(n) = node(seen.vm, at) else {
        return String::new();
    };
    if &*n.tag == "select" {
        return chosen_in(seen, at).map_or_else(String::new, |o| match seen.attr(o, "value") {
            Some(v) => v.to_string(),
            None => said_in(seen.vm, o).trim().to_string(),
        });
    }
    match &n.value {
        Some(v) => v.read(),
        None if &*n.tag == "textarea" => said_in(seen.vm, at),
        None => n.attr("value").unwrap_or("").to_string(),
    }
}

/// The option of a list that is taken, or the first of them.
fn chosen_in(seen: &Seen<'_>, at: Id) -> Option<Id> {
    if let Some((_, taken)) = seen.taken.get().filter(|t| t.0 == at) {
        return taken;
    }
    let n = node(seen.vm, at)?;
    let mut options = Vec::new();
    let mut next = onward(seen.vm, at, at);
    while next != NONE {
        if node(seen.vm, next).is_some_and(|n| &*n.tag == "option") {
            options.push(next);
        }
        next = onward(seen.vm, at, next);
    }
    // Less than nothing when a script has taken none.
    let taken = n
        .value
        .as_ref()
        .map(|v| v.read().parse().unwrap_or(usize::MAX));
    let has = |o: &&Id, name: &str| seen.attr(**o, name).is_some();
    let many = n.attr("multiple").is_some();
    let chosen = match taken {
        _ if many => options.iter().find(|o| seen.ticked(**o)),
        Some(taken) => options.get(taken),
        None => options
            .iter()
            .rev()
            .find(|o| has(o, "selected"))
            .or_else(|| options.iter().find(|o| !has(o, "disabled"))),
    };
    let chosen = chosen.copied();
    seen.taken.set(Some((at, chosen)));
    chosen
}

/// Asks something of the field `at` as it is now.
pub fn as_field<T>(vm: &Vm, at: Id, ask: impl Fn(&faults::Held<'_>) -> T) -> Option<T> {
    let n = node(vm, at)?;
    if !matches!(&*n.tag, "input" | "select" | "textarea" | "button") {
        return None;
    }
    let seen = Seen {
        taken: Cell::new(None),
        vm,
        scope: None,
        page: page_of(vm),
    };
    let text = written_in(&seen, at);
    let of = n.attr("pattern").filter(|_| &*n.tag == "input");
    Some(ask(&faults::Held {
        live: &seen,
        at,
        text: &text,
        changed: n.typed,
        custom: !n.rules.is_empty(),
        odd: of.is_some_and(|of| !text.is_empty() && !zelqa_js::is_all(&text, of)),
    }))
}

/// The selectors a script has written, which are read once.
fn selectors(vm: &mut Vm, text: &str) -> Res<Rc<[Selector]>> {
    if let Some(known) = page(vm).asked.get(text) {
        return Ok(known.clone());
    }
    let Some(read) = read_selectors(text) else {
        let why = alloc::format!("'{text}' is not a valid selector.");
        return fail(vm, "SyntaxError", &why);
    };
    let read: Rc<[Selector]> = Rc::from(read);
    let asked = &mut page(vm).asked;
    if asked.len() > 500 {
        asked.clear();
    }
    asked.insert(text.to_string(), read.clone());
    Ok(read)
}

fn find(vm: &mut Vm, a: Args, most: usize) -> Res<Vec<Value>> {
    let top = this_id(vm, a)?;
    let text = string_arg(vm, a, 0)?;
    let all = selectors(vm, &text)?;
    let scope = node(vm, top).filter(|n| n.kind == ELEMENT).map(|_| top);
    let seen = Seen {
        taken: Cell::new(None),
        vm,
        scope,
        page: page_of(vm),
    };
    let mut found = Vec::new();
    let mut at = onward(vm, top, top);
    while at != NONE && found.len() < most {
        if node(vm, at).is_some_and(|n| n.kind == ELEMENT) && live_fits(&all, &seen, at) {
            found.push(Value::Obj(at));
        }
        at = onward(vm, top, at);
    }
    Ok(found)
}

fn node_list(vm: &mut Vm, all: Vec<Value>) -> Value {
    let proto = page(vm).list_proto;
    let list = vm.list(all);
    if let Value::Obj(id) = list
        && proto != NONE
    {
        vm.heap.obj_mut(id).proto = proto;
    }
    list
}

fn closest(vm: &mut Vm, a: Args, only: bool) -> Res<Id> {
    let id = this_id(vm, a)?;
    let text = string_arg(vm, a, 0)?;
    let all = selectors(vm, &text)?;
    let seen = Seen {
        taken: Cell::new(None),
        vm,
        scope: Some(id),
        page: page_of(vm),
    };
    let mut at = Some(id);
    while let Some(one) = at {
        if live_fits(&all, &seen, one) {
            return Ok(one);
        }
        at = if only { None } else { seen.parent(one) };
    }
    Ok(NONE)
}

/// All inside that `fits` says yes to.
fn all_inside(vm: &mut Vm, top: Id, fits: impl Fn(&Node) -> bool) -> Value {
    let mut found = Vec::new();
    let mut at = onward(vm, top, top);
    while at != NONE {
        if node(vm, at).is_some_and(|n| n.kind == ELEMENT && fits(n)) {
            found.push(Value::Obj(at));
        }
        at = onward(vm, top, at);
    }
    node_list(vm, found)
}

fn near(vm: &mut Vm, a: Args, from: fn(&Node) -> Id, on: fn(&Node) -> Id, element: bool) -> Res {
    let id = this_id(vm, a)?;
    let mut at = link(vm, id, from);
    while element && node(vm, at).is_some_and(|n| n.kind != ELEMENT) {
        at = link(vm, at, on);
    }
    Ok(some(at))
}

type Get = (&'static str, Native);

const GETTERS: &[Get] = &[
    ("nodeType", |vm, a| {
        let id = this_id(vm, a)?;
        Ok(Value::Num(f64::from(node(vm, id).map_or(0, |n| n.kind))))
    }),
    ("parentNode", |vm, a| {
        near(vm, a, |n| n.parent, |n| n.parent, false)
    }),
    ("parentElement", |vm, a| {
        let id = this_id(vm, a)?;
        let up = link(vm, id, |n| n.parent);
        let is = node(vm, up).is_some_and(|n| n.kind == ELEMENT);
        Ok(if is { Value::Obj(up) } else { Value::Null })
    }),
    ("firstChild", |vm, a| {
        near(vm, a, |n| n.first, |n| n.next, false)
    }),
    ("lastChild", |vm, a| {
        near(vm, a, |n| n.last, |n| n.before, false)
    }),
    ("nextSibling", |vm, a| {
        near(vm, a, |n| n.next, |n| n.next, false)
    }),
    ("previousSibling", |vm, a| {
        near(vm, a, |n| n.before, |n| n.before, false)
    }),
    ("firstElementChild", |vm, a| {
        near(vm, a, |n| n.first, |n| n.next, true)
    }),
    ("lastElementChild", |vm, a| {
        near(vm, a, |n| n.last, |n| n.before, true)
    }),
    ("nextElementSibling", |vm, a| {
        near(vm, a, |n| n.next, |n| n.next, true)
    }),
    ("previousElementSibling", |vm, a| {
        near(vm, a, |n| n.before, |n| n.before, true)
    }),
    ("childNodes", |vm, a| {
        let id = this_id(vm, a)?;
        let all = children(vm, id).into_iter().map(Value::Obj).collect();
        Ok(node_list(vm, all))
    }),
    ("children", |vm, a| {
        let id = this_id(vm, a)?;
        let all = children(vm, id).into_iter();
        let is = |id: &Id| node(vm, *id).is_some_and(|n| n.kind == ELEMENT);
        let all = all.filter(is).map(Value::Obj).collect();
        Ok(node_list(vm, all))
    }),
    ("childElementCount", |vm, a| {
        let id = this_id(vm, a)?;
        let is = |id: &&Id| node(vm, **id).is_some_and(|n| n.kind == ELEMENT);
        Ok(Value::Num(children(vm, id).iter().filter(is).count() as f64))
    }),
    ("isConnected", |vm, a| {
        let id = this_id(vm, a)?;
        Ok(Value::Bool(is_connected(vm, id)))
    }),
    ("localName", |vm, a| {
        let id = this_id(vm, a)?;
        Ok(Value::Str(node(vm, id).map_or(Text::empty(), |n| {
            Text::from(match (&n.ns, n.tag.split_once(':')) {
                (Some(_), Some((_, own))) => own,
                _ => &n.tag,
            })
        })))
    }),
    ("nodeName", |vm, a| {
        let id = this_id(vm, a)?;
        let name = node(vm, id).map(|n| match n.kind == ELEMENT && !n.drawn && n.ns.is_none() {
            true => n.tag.to_ascii_uppercase(),
            false => n.tag.to_string(),
        });
        Ok(Value::Str(Text::from(name.unwrap_or_default())))
    }),
];

type Do = (&'static str, u32, Native);

const METHODS: &[Do] = &[
    ("appendChild", 1, append),
    ("insertBefore", 2, insert),
    ("removeChild", 1, remove_child),
    ("remove", 0, |vm, a| {
        let id = this_id(vm, a)?;
        take_out(vm, id)?;
        Ok(Value::Undef)
    }),
    ("contains", 1, |vm, a| {
        let id = this_id(vm, a)?;
        Ok(Value::Bool(match vm.arg(a, 0) {
            Value::Obj(other) => holds(vm, id, other),
            _ => false,
        }))
    }),
    ("hasChildNodes", 0, |vm, a| {
        let id = this_id(vm, a)?;
        Ok(Value::Bool(link(vm, id, |n| n.first) != NONE))
    }),
    ("getAttribute", 1, get_attr),
    ("setAttribute", 2, set_attr),
    ("hasAttribute", 1, |vm, a| {
        let id = this_id(vm, a)?;
        let name = attr_name(vm, id, a)?;
        let has = node(vm, id).is_some_and(|n| attr_of(n, &name).is_some());
        Ok(Value::Bool(has))
    }),
    ("removeAttribute", 1, |vm, a| {
        let id = this_id(vm, a)?;
        let name = attr_name(vm, id, a)?;
        put_attr(vm, id, &name, None)?;
        Ok(Value::Undef)
    }),
    ("getAttributeNames", 0, |vm, a| {
        let id = this_id(vm, a)?;
        let names: Vec<Value> = match node(vm, id) {
            Some(n) => n
                .attrs
                .iter()
                .map(|x| Value::Str(Text::from(&*x.0)))
                .collect(),
            None => Vec::new(),
        };
        Ok(vm.list(names))
    }),
    ("querySelector", 1, |vm, a| {
        Ok(find(vm, a, 1)?.pop().unwrap_or(Value::Null))
    }),
    ("querySelectorAll", 1, |vm, a| {
        let all = find(vm, a, usize::MAX)?;
        Ok(node_list(vm, all))
    }),
    ("matches", 1, |vm, a| {
        Ok(Value::Bool(closest(vm, a, true)? != NONE))
    }),
    ("closest", 1, |vm, a| closest(vm, a, false).map(some)),
    ("getElementsByTagName", 1, |vm, a| {
        let id = this_id(vm, a)?;
        let tag = string_arg(vm, a, 0)?;
        Ok(all_inside(vm, id, |n| {
            tag == "*"
                || match n.ns {
                    Some(_) => *n.tag == *tag,
                    None => n.tag.eq_ignore_ascii_case(&tag),
                }
        }))
    }),
    ("getElementsByClassName", 1, |vm, a| {
        let id = this_id(vm, a)?;
        let names = string_arg(vm, a, 0)?;
        let has = |n: &Node, name: &str| {
            let all = n.attr("class").unwrap_or("");
            all.split_ascii_whitespace().any(|c| c == name)
        };
        Ok(all_inside(vm, id, |n| {
            let mut names = names.split_ascii_whitespace();
            names.clone().next().is_some() && names.all(|name| has(n, name))
        }))
    }),
];

/// What only the scripts of the page's own machine call, with the node first.
const HELPERS: &[Do] = &[
    ("make", 3, |vm, a| {
        // A tag, a text (3), a note (8) or a fragment (11), and whether of a drawing.
        let kind = vm.arg(a, 0);
        let kind = vm.to_num(&kind)? as u8;
        let what = string_arg(vm, a, 1)?;
        let drawn = vm.truthy(&vm.arg(a, 2));
        let mut new = match kind {
            ELEMENT => Node::new(ELEMENT, page(vm).name(&what)),
            TEXT => Node::new(TEXT, Rc::from("#text")),
            NOTE => Node::new(NOTE, Rc::from("#comment")),
            _ => Node::new(FRAGMENT, Rc::from("#document-fragment")),
        };
        new.drawn = drawn;
        if matches!(kind, TEXT | NOTE) {
            new.text = Text::from(what);
        }
        let template = kind == ELEMENT && &*new.tag == "template";
        let id = make(vm, new);
        if template {
            let inner = make(vm, Node::new(FRAGMENT, Rc::from("#document-fragment")));
            if let Some(n) = node_mut(vm, id) {
                n.inner = inner;
            }
        }
        Ok(Value::Obj(id))
    }),
    ("copy", 2, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        let deep = vm.truthy(&vm.arg(a, 1));
        Ok(some(copied(vm, id, deep, 0)))
    }),
    ("text", 1, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        if let Some(n) = node(vm, id)
            && matches!(n.kind, TEXT | NOTE)
        {
            return Ok(Value::Str(n.text.clone()));
        }
        let mut out = Vec::new();
        all_text(vm, id, &mut out);
        Ok(Value::Str(Text::from_units(out)))
    }),
    ("setText", 2, |vm, a| {
        let (id, text) = (node_arg(vm, a, 0)?, vm.arg(a, 1));
        let text = match text {
            Value::Null | Value::Undef => Text::empty(),
            v => vm.to_text(&v)?,
        };
        set_text(vm, id, text)?;
        Ok(Value::Undef)
    }),
    ("markup", 1, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        let mut out = String::new();
        write_markup(vm, id, false, &mut out, 0);
        Ok(Value::Str(Text::from(out)))
    }),
    ("whole", 1, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        let mut out = String::new();
        write_markup(vm, id, true, &mut out, 0);
        Ok(Value::Str(Text::from(out)))
    }),
    ("shown", 1, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        let mut out = String::new();
        words_shown(vm, id, &mut out, 0);
        Ok(Value::Str(Text::from(out.trim())))
    }),
    // Whether shadows that are written out in what is read next are cast.
    ("shades", 1, |vm, a| {
        page(vm).shades = vm.truthy(&vm.arg(a, 0));
        Ok(Value::Undef)
    }),
    ("setMarkup", 2, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        let text = match vm.arg(a, 1) {
            Value::Null => String::new(),
            v => vm.to_string(&v)?,
        };
        // In these what looks like tags is words.
        if node(vm, id).is_some_and(|n| matches!(&*n.tag, "script" | "style" | "xmp" | "noscript"))
        {
            set_text(vm, id, Text::from(text))?;
            return Ok(Value::Undef);
        }
        let inner = match node(vm, id) {
            Some(n) if &*n.tag == "template" => n.inner,
            _ => NONE,
        };
        // A shadow is read as what it is the shadow of.
        let inside = match node(vm, id) {
            Some(n) if n.kind != ELEMENT => n.parent,
            _ => id,
        };
        let read = read_markup(vm, &text, inside);
        vm.keep(&Value::Obj(read));
        let to = if inner == NONE { id } else { inner };
        let new = children(vm, read);
        // What comes this way does nothing by itself: scripts in it are not run.
        page(vm).quiet = true;
        let done = refill(vm, to, new);
        page(vm).quiet = false;
        done?;
        Ok(Value::Undef)
    }),
    ("read", 2, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        let inside = match vm.arg(a, 1) {
            Value::Obj(inside) => inside,
            _ => NONE,
        };
        Ok(Value::Obj(read_markup(vm, &text, inside)))
    }),
    // What is to be seen in a frame with no address of its own.
    ("fill", 2, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        let text = string_arg(vm, a, 1)?;
        if let Some(n) = node_mut(vm, id) {
            n.rules = text;
        }
        touch(vm, id);
        Ok(Value::Undef)
    }),
    ("live", 1, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        if let Some(n) = node_mut(vm, id) {
            n.framed = true;
        }
        // It is to be told when a frame is taken away.
        page(vm).customs = true;
        Ok(Value::Undef)
    }),
    // XML in a fragment, and what is wrong with it: the line, the place on it, and why.
    ("readXml", 1, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        let made = make(vm, Node::new(FRAGMENT, Rc::from("#document-fragment")));
        let (read, wrong) = read_xml(&text);
        plant_xml(vm, made, read, &mut Spaces::new());
        let wrong = match wrong {
            Some((line, place, why)) => {
                let why = vm.text(&why);
                vm.list(Vec::from([
                    Value::Num(line as f64),
                    Value::Num(place as f64),
                    why,
                ]))
            }
            None => Value::Null,
        };
        Ok(vm.list(Vec::from([Value::Obj(made), wrong])))
    }),
    // The namespace of an element, when it is said.
    ("space", 2, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        if let Value::Str(own) = vm.arg(a, 1) {
            let own = page(vm).name(&own.read());
            if let Some(n) = node_mut(vm, id) {
                n.ns = Some(own);
            }
        }
        Ok(match node(vm, id).and_then(|n| n.ns.clone()) {
            Some(ns) => Value::Str(Text::from(&*ns)),
            None => Value::Undef,
        })
    }),
    // A whole page, in a fragment.
    ("readPage", 1, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        let made = make(vm, Node::new(FRAGMENT, Rc::from("#document-fragment")));
        plant(vm, made, parse_whole(&text).root.children, false);
        Ok(Value::Obj(made))
    }),
    // What the page says it is, and whether it is shown as in the old days.
    ("doctype", 0, |vm, _| {
        let Some(said) = page(vm).doctype.clone() else {
            return Ok(Value::Null);
        };
        let all = [said.name, said.public, said.system].join("\n");
        Ok(Value::Str(Text::from(all)))
    }),
    ("isOld", 0, |vm, _| Ok(Value::Bool(page(vm).old_ways))),
    ("inner", 2, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        if let Value::Obj(new) = vm.arg(a, 1) {
            if let Some(n) = node_mut(vm, id) {
                n.inner = new;
            }
            if let Some(n) = node_mut(vm, new) {
                n.inner = id;
            }
            page(vm).changed();
        }
        Ok(some(link(vm, id, |n| n.inner)))
    }),
    ("hostOf", 1, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        Ok(some(host_of(vm, id)))
    }),
    ("root", 1, |vm, a| {
        let id = node_arg(vm, a, 0)?;
        Ok(Value::Obj(root(vm, id)))
    }),
    ("order", 2, |vm, a| {
        // As `compareDocumentPosition`.
        let (one, other) = (node_arg(vm, a, 0)?, node_arg(vm, a, 1)?);
        let v = if one == other {
            0
        } else if root(vm, one) != root(vm, other) {
            1 | 32 | 2
        } else if holds(vm, one, other) {
            16 | 4
        } else if holds(vm, other, one) {
            8 | 2
        } else {
            let top = root(vm, one);
            let mut at = one;
            while at != NONE && at != other {
                at = onward(vm, top, at);
            }
            if at == other { 4 } else { 2 }
        };
        Ok(Value::Num(f64::from(v)))
    }),
    ("rules", 2, |vm, a| {
        let (id, text) = (node_arg(vm, a, 0)?, string_arg(vm, a, 1)?);
        // Those of a `<style>` count only as long as it says what it did then.
        let text = match node(vm, id).is_some_and(|n| &*n.tag == "style") {
            true => format!("{}\0{text}", said_in(vm, id)),
            false => text,
        };
        if let Some(n) = node_mut(vm, id) {
            n.rules = text;
        }
        touch(vm, id);
        Ok(Value::Undef)
    }),
    ("splitRules", 1, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        let all = zelqa_browser::web::sheet::split_rules(&text);
        let all = all.iter().map(|one| vm.text(one)).collect();
        Ok(vm.list(all))
    }),
    ("isSelector", 1, |vm, a| {
        let text = string_arg(vm, a, 0)?;
        Ok(Value::Bool(read_selectors(&text).is_some()))
    }),
    ("byId", 1, |vm, a| {
        let id = string_arg(vm, a, 0)?;
        let top = match vm.arg(a, 1) {
            Value::Obj(top) => top,
            _ => page(vm).doc,
        };
        let mut at = onward(vm, top, top);
        while at != NONE {
            if node(vm, at).is_some_and(|n| n.kind == ELEMENT && n.attr("id") == Some(&id)) {
                return Ok(Value::Obj(at));
            }
            at = onward(vm, top, at);
        }
        Ok(Value::Null)
    }),
];

/// Gives `proto`, which all nodes are made after, what is common to them.
pub fn common(vm: &mut Vm, proto: Id) {
    for (name, run) in GETTERS {
        let key = vm.key(name);
        vm.getter(proto, key, name, *run);
    }
    for (name, length, run) in METHODS {
        vm.method(proto, name, *length, *run);
    }
}

/// Gives `helper` what only the machine's own scripts know of.
pub fn set_up(vm: &mut Vm, helper: Id) {
    for (name, length, run) in HELPERS {
        vm.method(helper, name, *length, *run);
    }
}

/// The page as it is now, for it to be laid out: `None` for what is not drawn.
/// An `<img>` or what else shows a picture, without what is in it, with the set of files
/// that the `<source>` before it in a `<picture>` has where that is the one to use.
pub fn pictured(vm: &Vm, id: Id) -> Option<html::Element> {
    let bare = |id: Id| {
        let n = node(vm, id)?;
        let attrs = n.attrs.iter();
        Some(html::Element {
            key: id,
            tag: n.tag.to_string(),
            attrs: attrs.map(|a| (a.0.to_string(), a.1.to_string())).collect(),
            children: Vec::new(),
        })
    };
    let mut el = bare(id)?;
    let up = node(vm, id)?.parent;
    if el.tag == "img" && node(vm, up).is_some_and(|n| &*n.tag == "picture") {
        let window = page_of(vm).window;
        let before = children(vm, up).into_iter().take_while(|one| *one != id);
        let mut before = before.filter_map(bare);
        if let Some(set) = before.find(|el| pictures::is_taken(el, window)) {
            let of_set = |name: &str| matches!(name, "srcset" | "sizes");
            el.attrs.retain(|a| a.0 != "src" && !of_set(&a.0));
            el.attrs
                .extend(set.attrs.into_iter().filter(|a| of_set(&a.0)));
        }
    }
    Some(el)
}

pub fn picture_of(vm: &Vm, id: Id, depth: u32) -> Option<html::Node> {
    let n = node(vm, id)?;
    if depth > DEEPEST {
        return None;
    }
    match n.kind {
        TEXT => return Some(html::Node::Text(n.text.read())),
        ELEMENT | DOCUMENT => {}
        _ => return None,
    }
    let small = |name: &str| match n.drawn {
        true => name.to_ascii_lowercase(),
        false => name.to_string(),
    };
    let mut el = html::Element {
        key: id,
        tag: small(&n.tag),
        attrs: n
            .attrs
            .iter()
            .map(|x| (small(&x.0), x.1.to_string()))
            .collect(),
        children: Vec::new(),
    };
    if is_unknown(vm, n) {
        el.attrs.push((UNKNOWN.to_string(), String::new()));
    }
    if n.modal > 0 {
        let name = if n.modal == 1 { MODAL } else { POPPED };
        el.attrs.push((name.to_string(), String::new()));
    }
    if &*n.tag == "canvas" && page_of(vm).boards.contains_key(&id) {
        el.attrs.push((BOARD.to_string(), pictures::board(id)));
    }
    if matches!(&*n.tag, "input" | "select" | "textarea" | "button")
        && (!n.rules.is_empty() || n.typed || n.attr("pattern").is_some())
        && let Some(wrong) = as_field(vm, id, |held| {
            let all = [(held.custom, 'c'), (held.odd, 'p'), (held.changed, 't')];
            let of = all.into_iter().filter(|w| w.0);
            of.map(|w| w.1).collect::<String>()
        })
    {
        el.attrs.push((WRONG.to_string(), wrong));
    }
    if let Some(text) = n.value.as_ref().filter(|_| &*n.tag != "option") {
        el.attrs.push((VALUE.to_string(), text.read()));
    }
    if let Some(on) = n.on {
        el.attrs.push((ON.to_string(), u8::from(on).to_string()));
    }
    match &*n.tag {
        // Nothing of these is drawn, but that they are there may count.
        "script" | "template" | "noscript" => return Some(html::Node::Element(el)),
        // What scripts have put in a frame with no address of its own.
        "iframe" if !n.rules.is_empty() => el.attrs.push(("srcdoc".to_string(), n.rules.clone())),
        "html" if page_of(vm).old_ways => {
            el.attrs.push((OLD_WAYS.to_string(), String::new()));
        }
        "style" if !n.rules.is_empty() => {
            if let Some((was, text)) = n.rules.split_once('\0')
                && was == said_in(vm, id)
            {
                el.children.push(html::Node::Text(text.to_string()));
                return Some(html::Node::Element(el));
            }
        }
        _ => {}
    }
    let from = if n.inner == NONE { id } else { n.inner };
    if from != id {
        el.attrs.push((HOST.to_string(), String::new()));
    }
    for child in children(vm, from) {
        let mut made = picture_of(vm, child, depth + 1);
        if from != id
            && let Some(made) = &mut made
        {
            // What is in the element itself comes where its shadow has a place for it.
            fill_places(vm, id, made, id, depth + 1);
        }
        el.children.extend(made);
    }
    // The sheets scripts have put on the shadow, or on the page, come after its own.
    let put_on = match &*n.tag {
        "head" => page_of(vm).doc,
        _ => from,
    };
    if put_on != id {
        el.children.extend(sheets_on(vm, put_on));
    }
    Some(html::Node::Element(el))
}

/// Whether it is an element of the page's own that no script has said what is.
fn is_unknown(vm: &Vm, n: &Node) -> bool {
    n.kind == ELEMENT && !n.drawn && n.tag.contains('-') && !page_of(vm).defined.contains(&n.tag)
}

/// The words that stand in an element itself.
fn said_in(vm: &Vm, id: Id) -> String {
    let mut all = String::new();
    for child in children(vm, id) {
        if let Some(html::Node::Text(text)) = picture_of(vm, child, 1) {
            all.push_str(&text);
        }
    }
    all
}

/// What scripts have put on a page or a shadow of sheets, as a `<style>`.
fn sheets_on(vm: &Vm, id: Id) -> Option<html::Node> {
    let n = node(vm, id).filter(|n| n.kind != ELEMENT && !n.rules.is_empty())?;
    Some(html::Node::Element(html::Element {
        key: id,
        tag: "style".to_string(),
        attrs: Vec::new(),
        children: Vec::from([html::Node::Text(n.rules.clone())]),
    }))
}

/// What casts the shadow that `id` stands in, or nothing for what is in the page itself.
fn shade_of(vm: &Vm, id: Id) -> Id {
    host_of(vm, root(vm, id))
}

/// Tells of `made`, which stands in the shadow `around`, whose it is.
fn shade(vm: &Vm, made: &mut html::Node, id: Id, around: Id) {
    if let html::Node::Element(el) = made {
        let own = shade_of(vm, id);
        if own != around {
            let key = if own == NONE { 0 } else { own };
            el.attrs.push((SHADE.to_string(), key.to_string()));
        }
    }
}

/// Puts what is in `host` in the places its shadow has for it in `made`, which stands in
/// the shadow of `around`.
fn fill_places(vm: &Vm, host: Id, made: &mut html::Node, around: Id, depth: u32) {
    let html::Node::Element(el) = made else {
        return;
    };
    let own = match el.attr(SHADE).and_then(|k| k.parse().ok()) {
        Some(0) => NONE,
        Some(key) => key,
        None => around,
    };
    if el.tag == "slot" && own == host {
        let name = el.attr("name").unwrap_or("").to_string();
        let mut all = Vec::new();
        for child in children(vm, host) {
            let theirs = node(vm, child).and_then(|n| n.attr("slot")).unwrap_or("");
            if theirs == name {
                let mut made = picture_of(vm, child, depth + 1);
                if let Some(made) = &mut made {
                    shade(vm, made, child, host);
                }
                all.extend(made);
            }
        }
        if !all.is_empty() {
            el.children = all;
        }
        return;
    }
    let inside = if el.attr(HOST).is_some() { el.key } else { own };
    for child in &mut el.children {
        fill_places(vm, host, child, inside, depth);
    }
}

/// How many elements are laid out in all for scripts that ask, before the app has had its
/// turn: past that only the part that is asked about is.
const FULL_ROOM: u32 = 100_000;

/// The parts of one element, as the lines of a link, are one place.
pub fn join(all: Vec<(u32, crate::state::Place)>) -> BTreeMap<Id, crate::state::Place> {
    let mut places = BTreeMap::new();
    for (key, r) in all {
        let whole: &mut crate::state::Place = places.entry(key).or_insert(r);
        let (x, y) = (whole[0].min(r[0]), whole[1].min(r[1]));
        let right = (whole[0] + whole[2]).max(r[0] + r[2]);
        let foot = (whole[1] + whole[3]).max(r[1] + r[3]);
        *whole = [x, y, right - x, foot - y];
    }
    places
}

/// Where the element stands. When anything on the page has changed since it was laid out it
/// is laid out anew, since a rule or a neighbour moves what is not changed itself. Only a
/// script that asks again and again of a page it keeps changing is in the end told where
/// things stood, and then what it has changed is laid out by itself.
pub fn place_of(vm: &mut Vm, id: Id) -> Option<crate::state::Place> {
    let mut place = stood_at(vm, id)?;
    // What a script has scrolled since then has taken what is in it along.
    if page(vm).rolled.values().any(|[then, now]| then != now) {
        let mut at = link(vm, id, |n| n.parent);
        while at != NONE {
            if let Some([then, now]) = page(vm).rolled.get(&at) {
                place[0] += (then.0 - now.0) as f32;
                place[1] += (then.1 - now.1) as f32;
            }
            at = link(vm, at, |n| n.parent);
        }
    }
    Some(place)
}

/// How large all is that is in an element that cuts off some of it, as far as is known.
pub fn inside_of(vm: &mut Vm, id: Id) -> Option<(i32, i32)> {
    stood_at(vm, id)?;
    let touched = node(vm, id)?.touched;
    let p = page(vm);
    if p.laid && p.stirred <= p.laid_at {
        p.inside.get(&id).copied()
    } else if p.full_at > 0 && p.full_at >= p.stirred {
        p.full_inside.get(&id).copied()
    } else if p.laid && touched <= p.laid_at && p.places.contains_key(&id) {
        p.inside.get(&id).copied()
    } else {
        None
    }
}

fn stood_at(vm: &mut Vm, id: Id) -> Option<crate::state::Place> {
    let touched = node(vm, id)?.touched;
    let p = page(vm);
    let known = p.places.get(&id).copied();
    if p.laid && p.stirred <= p.laid_at {
        return known;
    }
    let Some(measure) = p.measure.clone() else {
        return known;
    };
    // The whole page, while that is quick; it is exact.
    if p.full_at > 0 && p.full_at >= p.stirred {
        return p.full.get(&id).copied();
    }
    if p.fulls < FULL_ROOM / (p.places.len() as u32 + 20) {
        p.fulls += 1;
        let doc = p.doc;
        if let Some(html::Node::Element(root)) = picture_of(vm, doc, 0) {
            let all = measure.places(&root);
            let p = page(vm);
            (p.full, p.full_at) = (join(all.places), p.version);
            p.full_inside = all.inside.into_iter().collect();
            p.tracks = all.tracks.into_iter().collect();
            return p.full.get(&id).copied();
        }
    }
    let p = page(vm);
    if p.laid && touched <= p.laid_at && known.is_some() {
        return known;
    }
    if p.measured_at != p.version {
        p.measured_at = p.version;
        p.measured.clear();
    }
    if let Some(place) = p.measured.get(&id) {
        return *place;
    }
    if !is_connected(vm, id) {
        return None;
    }
    let mut part = picture_of(vm, id, 0)?;
    let mut at = link(vm, id, |n| n.parent);
    let mut around = NONE;
    let mut last = id;
    let mut beside: Vec<html::Node> = Vec::new();
    while let Some(n) = node(vm, at) {
        if n.kind == FRAGMENT {
            // The sheets of a shadow count for what is in it.
            for one in self::children(vm, at) {
                let sheet = node(vm, one).is_some_and(|n| matches!(&*n.tag, "style" | "link"));
                if sheet && one != last {
                    beside.extend(picture_of(vm, one, 0));
                }
            }
            beside.extend(sheets_on(vm, at));
            at = n.inner;
            last = NONE;
            continue;
        }
        if around == NONE {
            around = at;
        }
        let attrs = n.attrs.iter().map(|x| (x.0.to_string(), x.1.to_string()));
        let mut attrs: Vec<(String, String)> = attrs.collect();
        if n.inner != NONE && &*n.tag != "template" {
            attrs.push((HOST.to_string(), String::new()));
            if last != NONE {
                shade(vm, &mut part, last, at);
            }
        }
        last = at;
        let mut children = Vec::from([part]);
        children.append(&mut beside);
        if &*n.tag == "html" {
            // What the page says of its own style counts.
            let head = self::children(vm, at).into_iter();
            let mut head = head.filter(|&c| node(vm, c).is_some_and(|n| &*n.tag == "head"));
            if let Some(head) = head.next().and_then(|h| picture_of(vm, h, 0)) {
                children.insert(0, head);
            }
        }
        part = html::Node::Element(html::Element {
            key: at,
            tag: n.tag.to_string(),
            attrs,
            children,
        });
        at = n.parent;
    }
    let html::Node::Element(root) = part else {
        return None;
    };
    let all = measure.part_places(&root);
    let mut found: Option<crate::state::Place> = None;
    let p = page(vm);
    p.tracks.extend(all.tracks);
    for (key, place) in all.places {
        if key == id && found.is_none_or(|f| f[2] * f[3] < place[2] * place[3]) {
            found = Some(place);
        }
    }
    // Its size is right; where it is, is told by where it was, or by what is around it.
    if let Some(place) = &mut found {
        let from = known.or_else(|| p.places.get(&around).copied());
        if let Some(from) = from {
            (place[0], place[1]) = (from[0], from[1]);
        }
    }
    p.measured.insert(id, found);
    found
}
