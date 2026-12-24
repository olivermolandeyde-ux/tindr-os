// SPDX-License-Identifier: Apache-2.0
//! ZELQA's declarative UI toolkit: views, integer layout, state, spring
//! animation, an accessibility tree, keyboard navigation and a component
//! gallery drawn with `zelqa-gfx` in light and dark appearance.
//!
//! The toolkit is `no_std` Rust for M11/M12; D94/D103 rewrites the UI layer in
//! Varde after M22. All drawing uses design tokens and integer arithmetic, so
//! the component golden images are bit-identical on host, x86-64 and AArch64.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

use zelqa_design::spring::Spring;
use zelqa_design::{Appearance, Color, radius, type_scale as ts};
use zelqa_gfx::vector::Path;
use zelqa_gfx::{Canvas, FP, Rect, Scale, Style as FontStyle, Typeface, scale_for, system_fonts};

#[cfg(test)]
mod tests;

/// Stable widget identifier, unique inside one view tree.
pub type Id = u32;

/// Light or dark appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    pub const fn appearance(self) -> Appearance {
        match self {
            Theme::Light => Appearance::Light,
            Theme::Dark => Appearance::Dark,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Theme::Light => "light",
            Theme::Dark => "dark",
        }
    }

    /// Returns the other appearance; cycling is deterministic.
    pub const fn toggled(self) -> Theme {
        match self {
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::Light,
        }
    }
}

/// Cross-axis alignment for children of a column or row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// The kind of a view node and its static properties.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Column,
    Row,
    Card,
    Label(&'static str),
    Button(&'static str),
    TextField {
        placeholder: &'static str,
    },
    Checkbox(&'static str),
    Radio {
        label: &'static str,
        group: u8,
    },
    Switch(&'static str),
    Slider {
        label: &'static str,
        min: i32,
        max: i32,
    },
    Tabs(&'static [&'static str]),
    List(&'static [&'static str]),
    Divider,
}

/// One node in a declarative view tree. Logical sizes are in pixels and are
/// multiplied by the display `Scale` during layout.
#[derive(Debug, Clone)]
pub struct View {
    pub id: Id,
    pub kind: Kind,
    pub children: Vec<View>,
    /// Inner padding in logical pixels (cards default to none unless set).
    pub pad: u16,
    /// Gap between children in logical pixels.
    pub gap: u16,
    pub align: Align,
    /// Fixed logical width, or `None` to use the intrinsic width.
    pub width: Option<u16>,
    /// Fixed logical height, or `None` to use the intrinsic height.
    pub height: Option<u16>,
    /// Grow to fill the remaining main axis space in a row or column.
    pub grow: bool,
    /// Disabled controls are skipped by focus and ignore activation.
    pub disabled: bool,
}

impl View {
    pub fn new(id: Id, kind: Kind) -> Self {
        View {
            id,
            kind,
            children: Vec::new(),
            pad: 0,
            gap: 0,
            align: Align::Start,
            width: None,
            height: None,
            grow: false,
            disabled: false,
        }
    }

    pub fn pad(mut self, pad: u16) -> Self {
        self.pad = pad;
        self
    }

    pub fn gap(mut self, gap: u16) -> Self {
        self.gap = gap;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn width(mut self, width: u16) -> Self {
        self.width = Some(width);
        self
    }

    pub fn height(mut self, height: u16) -> Self {
        self.height = Some(height);
        self
    }

    pub fn grow(mut self) -> Self {
        self.grow = true;
        self
    }

    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }

    pub fn child(mut self, child: View) -> Self {
        self.children.push(child);
        self
    }

    /// Whether this node can receive keyboard focus when enabled.
    pub fn is_focusable(&self) -> bool {
        matches!(
            self.kind,
            Kind::Button(_)
                | Kind::TextField { .. }
                | Kind::Checkbox(_)
                | Kind::Radio { .. }
                | Kind::Switch(_)
                | Kind::Slider { .. }
                | Kind::Tabs(_)
                | Kind::List(_)
        )
    }
}

/// A control value stored in [`State`]. Missing values fall back to the
/// control's neutral default (off, zero/neutral slider, empty text, first item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    Int(i32),
    Choice(usize),
    Text(String),
}

/// Keys delivered to the focused widget. `Char` carries ordinary text input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Tab,
    Backtab,
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Escape,
    Char(char),
    Backspace,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    /// Opens the search field (Ctrl+Space, or the key with the logo).
    Find,
}

/// Mutable UI state: theme, focused id, control values and running springs.
#[derive(Debug, Clone)]
pub struct State {
    pub theme: Theme,
    pub focused: Option<Id>,
    /// Most recent activated button or list item, for tests and announcements.
    pub activated: Option<Id>,
    pub time_ms: u64,
    values: Vec<(Id, Value)>,
    anims: Vec<(Id, Spring)>,
    focus_pulse: Spring,
}

impl State {
    pub fn new(theme: Theme) -> Self {
        State {
            theme,
            focused: None,
            activated: None,
            time_ms: 0,
            values: Vec::new(),
            anims: Vec::new(),
            focus_pulse: Spring::new(1000),
        }
    }

    pub fn toggle_theme(&mut self) {
        self.theme = self.theme.toggled();
    }

    pub fn set_bool(&mut self, id: Id, v: bool) {
        self.set(id, Value::Bool(v));
    }

    pub fn set_int(&mut self, id: Id, v: i32) {
        self.set(id, Value::Int(v));
    }

    pub fn set_choice(&mut self, id: Id, v: usize) {
        self.set(id, Value::Choice(v));
    }

    pub fn set_text(&mut self, id: Id, v: &str) {
        self.set(id, Value::Text(String::from(v)));
    }

    fn set(&mut self, id: Id, v: Value) {
        if let Some((_, slot)) = self.values.iter_mut().find(|(k, _)| *k == id) {
            *slot = v;
        } else {
            self.values.push((id, v));
        }
    }

    fn value(&self, id: Id) -> Option<&Value> {
        self.values.iter().find(|(k, _)| *k == id).map(|(_, v)| v)
    }

    pub fn bool_value(&self, id: Id) -> bool {
        matches!(self.value(id), Some(Value::Bool(true)))
    }

    pub fn int_value(&self, id: Id, default: i32) -> i32 {
        match self.value(id) {
            Some(Value::Int(v)) => *v,
            _ => default,
        }
    }

    pub fn choice_value(&self, id: Id) -> usize {
        match self.value(id) {
            Some(Value::Choice(v)) => *v,
            _ => 0,
        }
    }

    pub fn text_value(&self, id: Id) -> &str {
        match self.value(id) {
            Some(Value::Text(s)) => s,
            _ => "",
        }
    }

    /// Current progress (0..=1000) of the spring keyed by `id`, if any.
    pub fn anim_progress(&self, id: Id) -> Option<u32> {
        self.anims
            .iter()
            .find(|(k, _)| *k == id)
            .map(|(_, s)| s.progress())
    }

    /// Progress of the focus-ring spring (0..=1000).
    pub fn focus_progress(&self) -> u32 {
        if self.focused.is_some() {
            self.focus_pulse.progress()
        } else {
            0
        }
    }

    fn anim_step(&mut self, id: Id, from: u32, to: u32) {
        let mut spring = Spring::new(from);
        spring.set_target(to);
        if let Some((_, slot)) = self.anims.iter_mut().find(|(k, _)| *k == id) {
            *slot = spring;
        } else {
            self.anims.push((id, spring));
        }
    }

    fn anim_to(&mut self, id: Id, from: u32, to: u32) {
        self.anim_step(id, from, to);
    }

    /// Advances the animation clock by `ms` milliseconds.
    pub fn step_ms(&mut self, ms: u32) {
        self.time_ms = self.time_ms.saturating_add(u64::from(ms));
        self.focus_pulse.step_by(ms);
        for (_, spring) in self.anims.iter_mut() {
            spring.step_by(ms);
        }
    }

    fn move_focus(&mut self, view: &View, dir: i32) -> bool {
        let mut ids = Vec::new();
        collect_focusable(view, &mut ids);
        if ids.is_empty() {
            self.focused = None;
            return false;
        }
        let cur = self.focused.and_then(|f| ids.iter().position(|&x| x == f));
        let next = match cur {
            Some(cur) => (cur as i32 + dir).rem_euclid(ids.len() as i32) as usize,
            None if dir >= 0 => 0,
            None => ids.len() - 1,
        };
        let target = ids[next];
        if self.focused != Some(target) {
            self.focused = Some(target);
            self.focus_pulse = Spring::new(0);
            self.focus_pulse.set_target(1000);
        }
        true
    }

    fn focus_on(&mut self, id: Id) {
        if self.focused != Some(id) {
            self.focused = Some(id);
            self.focus_pulse = Spring::new(0);
            self.focus_pulse.set_target(1000);
        }
    }

    fn toggle_switch(&mut self, id: Id) {
        let next = !self.bool_value(id);
        let from = if self.bool_value(id) { 1000 } else { 0 };
        self.set_bool(id, next);
        self.anim_to(id, from, if next { 1000 } else { 0 });
    }

    fn choose_radio(&mut self, view: &View, id: Id, group: u8) {
        let mut radios = Vec::new();
        collect_radios(view, group, &mut radios);
        for rid in radios {
            self.set_bool(rid, rid == id);
        }
    }

    /// Handles a pointer click at physical pixel `(x, y)` in the active layout.
    /// Focuses the topmost enabled control under the point and runs the same
    /// action as its keyboard activation. Returns `true` when a control handled it.
    pub fn click(&mut self, view: &View, layout: &Layout, x: i32, y: i32) -> bool {
        let Some(bx) = layout.boxes.iter().rev().find(|b| {
            let r = b.rect;
            x >= r.x
                && y >= r.y
                && x < r.x + r.w
                && y < r.y + r.h
                && find(view, b.id).is_some_and(|v| v.is_focusable() && !v.disabled)
        }) else {
            return false;
        };
        let id = bx.id;
        let r = bx.rect;
        let Some(node) = find(view, id) else {
            return false;
        };
        self.focus_on(id);
        match &node.kind {
            Kind::Button(_) | Kind::List(_) => {
                self.activated = Some(id);
                true
            }
            Kind::TextField { .. } | Kind::Tabs(_) => true,
            Kind::Checkbox(_) => {
                let next = !self.bool_value(id);
                self.set_bool(id, next);
                true
            }
            Kind::Switch(_) => {
                self.toggle_switch(id);
                true
            }
            Kind::Radio { group, .. } => {
                self.choose_radio(view, id, *group);
                true
            }
            Kind::Slider { min, max, .. } => {
                let span = (*max - *min).max(1);
                let w = r.w.max(1);
                let frac = i64::from((x - r.x).clamp(0, w)) * 1000 / i64::from(w);
                let new = (*min + (i64::from(span) * frac / 1000) as i32).clamp(*min, *max);
                let old = self.int_value(id, (*min + *max) / 2).clamp(*min, *max);
                let to_progress = |v: i32| -> u32 {
                    (((v - *min) as i64 * 1000) / i64::from(span)).clamp(0, 1000) as u32
                };
                let from = self.anim_progress(id).unwrap_or_else(|| to_progress(old));
                self.set_int(id, new);
                self.anim_to(id, from, to_progress(new));
                true
            }
            _ => false,
        }
    }

    /// Handles one key through the focused widget. Returns `true` when the key
    /// changed focus, a value or `activated`.
    pub fn handle(&mut self, view: &View, key: Key) -> bool {
        match key {
            Key::Tab => return self.move_focus(view, 1),
            Key::Backtab => return self.move_focus(view, -1),
            Key::Escape => {
                if self.focused.take().is_some() {
                    self.focus_pulse = Spring::new(0);
                    return true;
                }
                return false;
            }
            _ => {}
        }
        let Some(id) = self
            .focused
            .filter(|&f| find(view, f).is_some_and(|v| v.is_focusable() && !v.disabled))
        else {
            return false;
        };
        let Some(node) = find(view, id) else {
            return false;
        };
        if node.disabled {
            return false;
        }
        match &node.kind {
            Kind::Button(_) => {
                if matches!(key, Key::Enter | Key::Space) {
                    self.activated = Some(id);
                    return true;
                }
            }
            Kind::TextField { .. } => match key {
                Key::Char(c) if !c.is_control() => {
                    let mut text = String::from(self.text_value(id));
                    if text.len() < 64 {
                        text.push(c);
                        self.set(id, Value::Text(text));
                        return true;
                    }
                }
                Key::Backspace => {
                    let mut text = String::from(self.text_value(id));
                    if text.pop().is_some() {
                        self.set(id, Value::Text(text));
                        return true;
                    }
                }
                _ => {}
            },
            Kind::Checkbox(_) => {
                if matches!(key, Key::Space | Key::Enter) {
                    let next = !self.bool_value(id);
                    self.set_bool(id, next);
                    return true;
                }
            }
            Kind::Switch(_) => {
                if matches!(key, Key::Space | Key::Enter) {
                    self.toggle_switch(id);
                    return true;
                }
            }
            Kind::Radio { group, .. } => {
                if matches!(key, Key::Space | Key::Enter | Key::Right | Key::Down) {
                    self.choose_radio(view, id, *group);
                    return true;
                }
            }
            Kind::Slider { min, max, .. } => {
                let delta = match key {
                    Key::Left | Key::Down => -5,
                    Key::Right | Key::Up => 5,
                    _ => return false,
                };
                let span = (*max - *min).max(1);
                let old = self.int_value(id, (*min + *max) / 2).clamp(*min, *max);
                let new = (old + delta).clamp(*min, *max);
                if new == old {
                    return false;
                }
                let to_progress = |v: i32| -> u32 {
                    (((v - *min) as i64 * 1000) / i64::from(span)).clamp(0, 1000) as u32
                };
                let from = self.anim_progress(id).unwrap_or_else(|| to_progress(old));
                self.set_int(id, new);
                self.anim_to(id, from, to_progress(new));
                return true;
            }
            Kind::Tabs(items) | Kind::List(items) => {
                let len = items.len();
                if len == 0 {
                    return false;
                }
                let cur = self.choice_value(id).min(len - 1);
                let next = match key {
                    Key::Left | Key::Up => cur.saturating_sub(1),
                    Key::Right | Key::Down => (cur + 1).min(len - 1),
                    Key::Enter | Key::Space if matches!(&node.kind, Kind::List(_)) => {
                        self.activated = Some(id);
                        return true;
                    }
                    _ => return false,
                };
                if next != cur {
                    self.set_choice(id, next);
                    return true;
                }
            }
            _ => {}
        }
        false
    }
}

/// Accessibility roles exposed by the toolkit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Group,
    Card,
    Label,
    Button,
    TextField,
    Checkbox,
    Radio,
    Switch,
    Slider,
    Tabs,
    List,
    Divider,
}

impl Role {
    pub const fn as_str(self) -> &'static str {
        match self {
            Role::Group => "group",
            Role::Card => "card",
            Role::Label => "label",
            Role::Button => "button",
            Role::TextField => "textfield",
            Role::Checkbox => "checkbox",
            Role::Radio => "radio",
            Role::Switch => "switch",
            Role::Slider => "slider",
            Role::Tabs => "tabs",
            Role::List => "list",
            Role::Divider => "divider",
        }
    }
}

/// One node in the accessibility tree, derived from the view and state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A11yNode {
    pub id: Id,
    pub role: Role,
    pub name: String,
    pub value: String,
    pub focused: bool,
    pub checked: Option<bool>,
    pub selected: bool,
    pub disabled: bool,
    pub actions: Vec<&'static str>,
}

impl A11yNode {
    /// Canonical one-line dump, stable across host and both architectures.
    pub fn line(&self) -> String {
        let mut s = String::new();
        let checked = match self.checked {
            Some(true) => "true",
            Some(false) => "false",
            None => "none",
        };
        let _ = write!(
            s,
            "id={} role={} name=\"{}\" value=\"{}\" focused={} checked={} selected={} disabled={} actions={}",
            self.id,
            self.role.as_str(),
            self.name,
            self.value,
            self.focused,
            checked,
            self.selected,
            self.disabled,
            self.actions.join(",")
        );
        s
    }
}

fn collect_focusable(view: &View, out: &mut Vec<Id>) {
    if view.is_focusable() && !view.disabled {
        out.push(view.id);
    }
    for child in &view.children {
        collect_focusable(child, out);
    }
}

fn collect_radios(view: &View, group: u8, out: &mut Vec<Id>) {
    if let Kind::Radio { group: g, .. } = view.kind
        && g == group
    {
        out.push(view.id);
    }
    for child in &view.children {
        collect_radios(child, group, out);
    }
}

fn find(view: &View, id: Id) -> Option<&View> {
    if view.id == id {
        return Some(view);
    }
    for child in &view.children {
        if let Some(found) = find(child, id) {
            return Some(found);
        }
    }
    None
}

fn fmt_int(mut v: i32, buf: &mut [u8; 12]) -> &str {
    let neg = v < 0;
    if neg {
        v = -v;
    }
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    if neg {
        i -= 1;
        buf[i] = b'-';
    }
    core::str::from_utf8(&buf[i..]).unwrap_or("")
}

/// Builds the accessibility tree in pre-order from a view and state.
pub fn a11y(view: &View, state: &State) -> Vec<A11yNode> {
    let mut out = Vec::new();
    collect_a11y(view, state, &mut out);
    out
}

fn collect_a11y(view: &View, state: &State, out: &mut Vec<A11yNode>) {
    let focused = state.focused == Some(view.id);
    let mut node = A11yNode {
        id: view.id,
        role: Role::Group,
        name: String::new(),
        value: String::new(),
        focused,
        checked: None,
        selected: false,
        disabled: view.disabled,
        actions: Vec::new(),
    };
    match &view.kind {
        Kind::Column | Kind::Row => node.role = Role::Group,
        Kind::Card => node.role = Role::Card,
        Kind::Label(text) => {
            node.role = Role::Label;
            node.name = String::from(*text);
        }
        Kind::Button(text) => {
            node.role = Role::Button;
            node.name = String::from(*text);
            node.actions = alloc::vec!["press"];
        }
        Kind::TextField { placeholder } => {
            node.role = Role::TextField;
            node.name = String::from(*placeholder);
            node.value = String::from(state.text_value(view.id));
            node.actions = alloc::vec!["type"];
        }
        Kind::Checkbox(label) => {
            node.role = Role::Checkbox;
            node.name = String::from(*label);
            node.checked = Some(state.bool_value(view.id));
            node.actions = alloc::vec!["toggle"];
        }
        Kind::Radio { label, group } => {
            node.role = Role::Radio;
            node.name = String::from(*label);
            node.checked = Some(state.bool_value(view.id));
            node.value = format!("group={group}");
            node.actions = alloc::vec!["select"];
        }
        Kind::Switch(label) => {
            node.role = Role::Switch;
            node.name = String::from(*label);
            node.checked = Some(state.bool_value(view.id));
            node.actions = alloc::vec!["toggle"];
        }
        Kind::Slider { label, min, max } => {
            node.role = Role::Slider;
            node.name = String::from(*label);
            node.value = format!("{} / {max}", state.int_value(view.id, (*min + *max) / 2));
            node.actions = alloc::vec!["adjust"];
        }
        Kind::Tabs(items) => {
            node.role = Role::Tabs;
            node.name = String::from("Tabs");
            let idx = state
                .choice_value(view.id)
                .min(items.len().saturating_sub(1));
            node.value = items.get(idx).copied().unwrap_or("").into();
            node.actions = alloc::vec!["select"];
            node.selected = !items.is_empty();
        }
        Kind::List(items) => {
            node.role = Role::List;
            node.name = String::from("List");
            let idx = state
                .choice_value(view.id)
                .min(items.len().saturating_sub(1));
            node.value = items.get(idx).copied().unwrap_or("").into();
            node.actions = alloc::vec!["choose"];
            node.selected = !items.is_empty();
        }
        Kind::Divider => node.role = Role::Divider,
    }
    out.push(node);
    for child in &view.children {
        collect_a11y(child, state, out);
    }
}

/// Size and background behind one laid-out box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutBox {
    pub id: Id,
    pub rect: Rect,
    /// Colour directly behind the node, used to clear the focus-ring gap.
    pub bg: Color,
}

/// A complete layout for one pass over a view tree.
#[derive(Debug, Clone)]
pub struct Layout {
    pub boxes: Vec<LayoutBox>,
    pub width: i32,
    pub height: i32,
}

fn px(logical: u16, k: i32) -> i32 {
    i32::from(logical) * k
}

fn text_style(size: u32, weight: u32, k: i32) -> FontStyle {
    FontStyle {
        size: size.saturating_mul(k as u32),
        weight,
        tracking: ts::TRACKING_BODY,
    }
}

fn text_w(text: &str, style: &FontStyle) -> i32 {
    (system_fonts().measure(text, style) / FP).max(0)
}

fn line_h(size: u32, k: i32) -> i32 {
    let s = (size as i32) * k;
    ((s * ts::LINE_HEIGHT as i32) / 1000).max(k)
}

const PAD_X: u16 = 14;
const BTN_H: u16 = 36;
const FIELD_H: u16 = 36;
const ROW_H: u16 = 24;
const SLIDER_H: u16 = 32;
const TABS_H: u16 = 32;
const LIST_ROW_H: u16 = 28;

/// Lays out the children of a row inside `inner_w`: returns the effective gap
/// and each child's `(width, height)` clamped so widths plus gaps fit exactly
/// inside `inner_w`. Shared by [`measure`] and [`place`] so both agree even
/// when fixed children must shrink to satisfy tight constraints.
fn row_layout(children: &[View], inner_w: i32, gap: i32, k: i32) -> (i32, Vec<(i32, i32)>) {
    let n = children.len();
    let inner_w = inner_w.max(0);
    let gap = if n > 1 {
        let max_gap = inner_w / (n as i32 - 1);
        gap.clamp(0, max_gap)
    } else {
        gap.max(0)
    };
    let gaps = gap.saturating_mul(n.saturating_sub(1) as i32);
    let child_space = inner_w.saturating_sub(gaps).max(0);
    let mut measured: Vec<(i32, i32, bool)> = Vec::with_capacity(n);
    let mut fixed_total = 0i32;
    for child in children {
        let (cw, ch) = measure(child, inner_w, k);
        let cw = cw.max(0);
        let ch = ch.max(0);
        if !child.grow {
            fixed_total = fixed_total.saturating_add(cw);
        }
        measured.push((cw, ch, child.grow));
    }
    // Fixed children keep their measured widths when they fit. When they do
    // not, shrink them in order and give grow children no share; later widths
    // are clamped to the remaining main-axis space.
    let mut fixed_left = child_space;
    let mut fixed_widths = Vec::with_capacity(n);
    if fixed_total > child_space {
        for (cw, _, grow) in &measured {
            if *grow {
                fixed_widths.push(0);
            } else {
                let w = (*cw).min(fixed_left);
                fixed_widths.push(w);
                fixed_left -= w;
            }
        }
    } else {
        for (cw, _, _) in &measured {
            fixed_widths.push(*cw);
        }
    }
    let mut effective_fixed = 0i32;
    for ((_, _, grow), w) in measured.iter().zip(fixed_widths.iter()) {
        if !*grow {
            effective_fixed = effective_fixed.saturating_add(*w);
        }
    }
    let n_grow = measured.iter().filter(|(_, _, grow)| *grow).count();
    let grow_w = if n_grow > 0 {
        (child_space - effective_fixed).max(0) / n_grow as i32
    } else {
        0
    };
    let cells = measured
        .iter()
        .zip(fixed_widths.iter())
        .map(|((_, ch, grow), w)| {
            let width = if *grow { grow_w } else { *w };
            (width.min(child_space), *ch)
        })
        .collect();
    (gap, cells)
}

fn measure(view: &View, avail_w: i32, k: i32) -> (i32, i32) {
    let avail_w = avail_w.max(0);
    let pad = px(view.pad, k);
    let gap = px(view.gap, k);
    let body = text_style(ts::BODY, ts::WEIGHT_REGULAR, k);
    let w_override = view.width.map(|w| px(w, k));
    let h_override = view.height.map(|h| px(h, k));
    let (w, h) = match &view.kind {
        Kind::Label(text) => (text_w(text, &body), line_h(ts::BODY, k)),
        Kind::Button(text) => (text_w(text, &body) + px(PAD_X * 2, k), px(BTN_H, k)),
        Kind::TextField { .. } => (avail_w, px(FIELD_H, k)),
        Kind::Checkbox(text) | Kind::Radio { label: text, .. } => {
            (px(18 + 8, k) + text_w(text, &body), px(ROW_H, k))
        }
        Kind::Switch(text) => (px(40 + 8, k) + text_w(text, &body), px(ROW_H, k)),
        Kind::Slider { .. } => (avail_w, px(SLIDER_H, k)),
        Kind::Tabs(items) => {
            let mut w = px(16, k);
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    w += px(20, k);
                }
                w += text_w(item, &body);
            }
            (w, px(TABS_H, k))
        }
        Kind::List(items) => {
            let mut w = 0;
            for item in items.iter() {
                w = w.max(text_w(item, &body) + px(20, k));
            }
            (
                w.max(px(160, k)).min(avail_w),
                (items.len().max(1) as i32) * px(LIST_ROW_H, k),
            )
        }
        Kind::Divider => (avail_w, k),
        Kind::Column | Kind::Card => {
            let inner_w = avail_w.saturating_sub(2 * pad).max(0);
            let mut max_w: i32 = 0;
            let mut total_h: i32 = 0;
            for (i, child) in view.children.iter().enumerate() {
                let (cw, ch) = measure(child, inner_w, k);
                max_w = max_w.max(cw);
                total_h = total_h.saturating_add(ch);
                if i > 0 {
                    total_h = total_h.saturating_add(gap);
                }
            }
            (
                max_w.saturating_add(2 * pad).max(2 * pad),
                total_h.saturating_add(2 * pad),
            )
        }
        Kind::Row => {
            let inner_w = avail_w.saturating_sub(2 * pad).max(0);
            let (used_gap, cells) = row_layout(&view.children, inner_w, gap, k);
            let mut total_w = 0i32;
            let mut max_h = 0i32;
            for (i, &(cw, ch)) in cells.iter().enumerate() {
                if i > 0 {
                    total_w = total_w.saturating_add(used_gap);
                }
                total_w = total_w.saturating_add(cw);
                max_h = max_h.max(ch);
            }
            (
                total_w.saturating_add(2 * pad),
                max_h.saturating_add(2 * pad),
            )
        }
    };
    let w = w.min(avail_w);
    (w_override.unwrap_or(w), h_override.unwrap_or(h))
}

#[allow(clippy::too_many_arguments)]
fn place(view: &View, state: &State, rect: Rect, k: i32, bg: Color, out: &mut Vec<LayoutBox>) {
    out.push(LayoutBox {
        id: view.id,
        rect,
        bg,
    });
    let pad = px(view.pad, k);
    let gap = px(view.gap, k);
    let inner = Rect::new(
        rect.x + pad,
        rect.y + pad,
        (rect.w - 2 * pad).max(0),
        (rect.h - 2 * pad).max(0),
    );
    let inner_right = inner.x.saturating_add(inner.w);
    let inner_bottom = inner.y.saturating_add(inner.h);
    let p = state.theme.appearance().palette();
    match &view.kind {
        Kind::Column | Kind::Card => {
            let child_bg = if matches!(&view.kind, Kind::Card) {
                p.surface_raised
            } else {
                bg
            };
            let mut y = inner.y;
            for (i, child) in view.children.iter().enumerate() {
                if i > 0 {
                    y = y.saturating_add(gap).min(inner_bottom);
                }
                let (cw, ch) = measure(child, inner.w, k);
                let cw = if child.grow { inner.w } else { cw.min(inner.w) };
                let ch = ch.clamp(0, (inner_bottom - y).max(0));
                let x = match view.align {
                    Align::Start => inner.x,
                    Align::Center => inner.x + (inner.w - cw) / 2,
                    Align::End => inner.x + inner.w - cw,
                };
                place(child, state, Rect::new(x, y, cw, ch), k, child_bg, out);
                y = y.saturating_add(ch);
            }
        }
        Kind::Row => {
            let (used_gap, cells) = row_layout(&view.children, inner.w, gap, k);
            let mut x = inner.x;
            for (i, (child, &(cw, ch))) in view.children.iter().zip(cells.iter()).enumerate() {
                if i > 0 {
                    x = x.saturating_add(used_gap).min(inner_right);
                }
                let w = cw.clamp(0, (inner_right - x).max(0));
                let ch = ch.clamp(0, inner.h);
                let y = match view.align {
                    Align::Start => inner.y,
                    Align::Center => inner.y + (inner.h - ch) / 2,
                    Align::End => inner.y + inner.h - ch,
                };
                place(child, state, Rect::new(x, y, w, ch), k, bg, out);
                x = x.saturating_add(w);
            }
        }
        _ => {}
    }
}

/// Computes the layout of `view` inside `origin` with a physical `max_w`/`max_h`.
pub fn layout(
    view: &View,
    state: &State,
    origin: (i32, i32),
    max_w: i32,
    max_h: i32,
    scale: Scale,
) -> Layout {
    let k = scale.factor() as i32;
    let (w, h) = measure(view, max_w, k);
    let w = w.clamp(0, max_w.max(0));
    let h = h.clamp(0, max_h.max(0));
    let mut boxes = Vec::new();
    let bg = state.theme.appearance().palette().background;
    place(
        view,
        state,
        Rect::new(origin.0, origin.1, w, h),
        k,
        bg,
        &mut boxes,
    );
    Layout {
        boxes,
        width: w,
        height: h,
    }
}

/// Baseline of centred text in `r`, in 1/256 px.
fn baseline(r: Rect, size: i32) -> i32 {
    (r.y + (r.h + size * 3 / 4) / 2) * FP
}

fn focus_ring(
    c: &mut Canvas<'_>,
    r: Rect,
    bg: Color,
    p: &zelqa_design::Palette,
    k: i32,
    alpha: u8,
) {
    if alpha < 8 {
        return;
    }
    let ring = Rect::new(r.x - 3 * k, r.y - 3 * k, r.w + 6 * k, r.h + 6 * k);
    let rad = radius::MEDIUM as i32 * k;
    c.fill_round_rect(ring, rad, p.accent, alpha);
    let inner = Rect::new(r.x - k, r.y - k, r.w + 2 * k, r.h + 2 * k);
    c.fill_round_rect(inner, (rad - 2 * k).max(0), bg, 255);
}

fn draw_node(c: &mut Canvas<'_>, view: &View, state: &State, r: Rect, bg: Color, k: i32) {
    let p = state.theme.appearance().palette();
    let focused = state.focused == Some(view.id) && !view.disabled;
    if focused && view.is_focusable() {
        let alpha = (state.focus_progress() * 255 / 1000) as u8;
        focus_ring(c, r, bg, p, k, alpha);
    }
    let body = text_style(ts::BODY, ts::WEIGHT_REGULAR, k);
    let body_size = body.size as i32;
    match &view.kind {
        Kind::Column | Kind::Row | Kind::Card => {
            if matches!(&view.kind, Kind::Card) {
                c.fill_round_rect(r, radius::LARGE as i32 * k, p.surface_raised, 255);
                let line = Rect::new(r.x, r.y, r.w, k);
                c.fill_round_rect(line, radius::SMALL as i32 * k, p.line, 160);
            }
        }
        Kind::Label(text) => {
            c.text(text, r.x * FP, baseline(r, body_size), &body, p.text);
        }
        Kind::Button(text) => {
            let pressed = state.activated == Some(view.id);
            let fill = if pressed { p.accent_strong } else { p.accent };
            c.fill_round_rect(r, radius::MEDIUM as i32 * k, fill, 255);
            let tw = text_w(text, &body);
            let x = r.x + (r.w - tw) / 2;
            c.text(text, x * FP, baseline(r, body_size), &body, p.on_accent);
        }
        Kind::TextField { placeholder } => {
            c.fill_round_rect(r, radius::SMALL as i32 * k, p.surface, 255);
            let line_col = if focused { p.accent } else { p.line };
            c.fill_rect(Rect::new(r.x, r.y + r.h - k, r.w, k), line_col);
            let value = state.text_value(view.id);
            let (text, color) = if value.is_empty() {
                (*placeholder, p.text_muted)
            } else {
                (value, p.text)
            };
            let x = r.x + px(10, k);
            let bl = baseline(r, body_size);
            c.text(text, x * FP, bl, &body, color);
            if focused {
                let cx = x + text_w(text, &body) + 2 * k;
                c.fill_rect(Rect::new(cx, r.y + 8 * k, k, r.h - 16 * k), p.accent);
            }
        }
        Kind::Checkbox(text) => {
            let side = 18 * k;
            let bx = Rect::new(r.x, r.y + (r.h - side) / 2, side, side);
            let checked = state.bool_value(view.id);
            let border = if checked { p.accent } else { p.line };
            c.fill_round_rect(bx, radius::SMALL as i32 * k, border, 255);
            let inset = 2 * k;
            c.fill_round_rect(
                Rect::new(
                    bx.x + inset,
                    bx.y + inset,
                    bx.w - 2 * inset,
                    bx.h - 2 * inset,
                ),
                (radius::SMALL as i32 - 1).max(0) * k,
                if checked { p.accent } else { p.surface },
                255,
            );
            if checked {
                let mut tick = Path::new();
                tick.move_to((bx.x + 4 * k) * FP, (bx.y + 9 * k) * FP);
                tick.line_to((bx.x + 8 * k) * FP, (bx.y + 13 * k) * FP);
                tick.line_to((bx.x + 14 * k) * FP, (bx.y + 5 * k) * FP);
                c.stroke_path(&tick, 2 * k * FP, p.on_accent, 255);
            }
            let tx = r.x + side + px(8, k);
            c.text(text, tx * FP, baseline(r, body_size), &body, p.text);
        }
        Kind::Radio { label, .. } => {
            let side = 18 * k;
            let bx = Rect::new(r.x, r.y + (r.h - side) / 2, side, side);
            let checked = state.bool_value(view.id);
            let border = if checked { p.accent } else { p.line };
            c.fill_round_rect(bx, side / 2, border, 255);
            let inset = 2 * k;
            c.fill_round_rect(
                Rect::new(
                    bx.x + inset,
                    bx.y + inset,
                    bx.w - 2 * inset,
                    bx.h - 2 * inset,
                ),
                (bx.w - 2 * inset) / 2,
                p.surface,
                255,
            );
            if checked {
                let d = 8 * k;
                c.fill_round_rect(
                    Rect::new(bx.x + (side - d) / 2, bx.y + (side - d) / 2, d, d),
                    d / 2,
                    p.accent,
                    255,
                );
            }
            let tx = r.x + side + px(8, k);
            c.text(label, tx * FP, baseline(r, body_size), &body, p.text);
        }
        Kind::Switch(label) => {
            let on = state.bool_value(view.id);
            let progress = state
                .anim_progress(view.id)
                .unwrap_or(if on { 1000 } else { 0 });
            let track_w = 40 * k;
            let track_h = 22 * k;
            let ty = r.y + (r.h - track_h) / 2;
            let track_col = zelqa_gfx::mix(
                zelqa_gfx::rgb(p.line),
                zelqa_gfx::rgb(p.accent),
                (progress * 255 / 1000) as u8,
            );
            let track_col = Color::rgb(
                (track_col >> 16) as u8,
                (track_col >> 8) as u8,
                track_col as u8,
            );
            c.fill_round_rect(
                Rect::new(r.x, ty, track_w, track_h),
                track_h / 2,
                track_col,
                255,
            );
            let knob = 16 * k;
            let travel = track_w - 3 * k - knob;
            let kx = r.x + 3 * k + travel * progress as i32 / 1000;
            c.fill_round_rect(
                Rect::new(kx, ty + 3 * k, knob, knob),
                knob / 2,
                p.surface,
                255,
            );
            let tx = r.x + track_w + px(8, k);
            c.text(label, tx * FP, baseline(r, body_size), &body, p.text);
        }
        Kind::Slider { label, min, max } => {
            let value = state
                .int_value(view.id, (*min + *max) / 2)
                .clamp(*min, *max);
            let span = (*max - *min).max(1);
            let fallback =
                ((i64::from(value - *min) * 1000) / i64::from(span)).clamp(0, 1000) as u32;
            let progress = state.anim_progress(view.id).unwrap_or(fallback);
            let bl = baseline(r, body_size);
            c.text(label, r.x * FP, bl, &body, p.text);
            let track_x = r.x + 112 * k;
            let track_w = (r.w - 112 * k - 34 * k).max(20 * k);
            let track_h = 4 * k;
            let ty = r.y + (r.h - track_h) / 2;
            c.fill_round_rect(
                Rect::new(track_x, ty, track_w, track_h),
                track_h / 2,
                p.line,
                255,
            );
            let filled = track_w * progress as i32 / 1000;
            if filled > 0 {
                c.fill_round_rect(
                    Rect::new(track_x, ty, filled, track_h),
                    track_h / 2,
                    p.accent,
                    255,
                );
            }
            let knob = 12 * k;
            let kx = track_x + filled - knob / 2;
            let kx = kx.clamp(track_x - k, track_x + track_w - knob + k);
            c.fill_round_rect(
                Rect::new(kx, r.y + (r.h - knob) / 2, knob, knob),
                knob / 2,
                p.accent_strong,
                255,
            );
            let mut buf = [0u8; 12];
            let num = fmt_int(value, &mut buf);
            let nx = r.x + r.w - text_w(num, &body);
            c.text(num, nx * FP, bl, &body, p.text_muted);
        }
        Kind::Tabs(items) => {
            let selected = state
                .choice_value(view.id)
                .min(items.len().saturating_sub(1));
            let mut x = r.x + px(8, k);
            let bl = baseline(r, body_size);
            for (i, item) in items.iter().enumerate() {
                let tw = text_w(item, &body);
                let col = if i == selected {
                    p.accent
                } else {
                    p.text_muted
                };
                c.text(item, x * FP, bl, &body, col);
                if i == selected {
                    c.fill_rect(Rect::new(x, r.y + r.h - 2 * k, tw, 2 * k), p.accent);
                }
                x += tw + px(20, k);
            }
            c.fill_rect(Rect::new(r.x, r.y + r.h - k, r.w, k), p.line);
        }
        Kind::List(items) => {
            let selected = state
                .choice_value(view.id)
                .min(items.len().saturating_sub(1));
            let row_h = px(LIST_ROW_H, k);
            for (i, item) in items.iter().enumerate() {
                let ry = r.y + i as i32 * row_h;
                if i == selected {
                    c.fill_round_rect(
                        Rect::new(r.x, ry + k, r.w, row_h - 2 * k),
                        radius::SMALL as i32 * k,
                        p.accent,
                        48,
                    );
                }
                let bl = (ry + (row_h + body_size * 3 / 4) / 2) * FP;
                c.text(item, (r.x + px(10, k)) * FP, bl, &body, p.text);
            }
        }
        Kind::Divider => {
            c.fill_rect(Rect::new(r.x, r.y, r.w, k.max(1)), p.line);
        }
    }
    if view.disabled {
        c.fill_round_rect(r, radius::SMALL as i32 * k, p.background, 96);
    }
}

/// Draws `view` with `state` into `canvas` inside the given physical rectangle.
pub fn render(
    view: &View,
    state: &State,
    canvas: &mut Canvas<'_>,
    origin: (i32, i32),
    max_w: i32,
    max_h: i32,
    scale: Scale,
) {
    let lay = layout(view, state, origin, max_w, max_h, scale);
    let k = scale.factor() as i32;
    for b in &lay.boxes {
        if let Some(node) = find(view, b.id) {
            draw_node(canvas, node, state, b.rect, b.bg, k);
        }
    }
}

/// The component-gallery view used by the showcase, tests and `test=ui`.
pub fn demo_view() -> View {
    let buttons = View::new(3, Kind::Row)
        .gap(10)
        .child(View::new(4, Kind::Button("Lagre")))
        .child(View::new(5, Kind::Button("Avbryt")));
    let checks = View::new(7, Kind::Row)
        .gap(16)
        .child(View::new(8, Kind::Checkbox("Synkroniser")))
        .child(View::new(9, Kind::Switch("Mørk modus")));
    let radios = View::new(10, Kind::Row)
        .gap(16)
        .child(View::new(
            11,
            Kind::Radio {
                label: "Liten",
                group: 1,
            },
        ))
        .child(View::new(
            12,
            Kind::Radio {
                label: "Stor",
                group: 1,
            },
        ));
    let mut root = View::new(1, Kind::Card).pad(20).gap(12);
    root.children.push(View::new(2, Kind::Label("Komponenter")));
    root.children.push(buttons);
    root.children.push(View::new(
        6,
        Kind::TextField {
            placeholder: "Søk i filer",
        },
    ));
    root.children.push(checks);
    root.children.push(radios);
    root.children.push(View::new(
        13,
        Kind::Slider {
            label: "Lysstyrke",
            min: 0,
            max: 100,
        },
    ));
    root.children.push(View::new(14, Kind::Divider));
    root.children.push(View::new(
        15,
        Kind::Tabs(&["Oversikt", "Filer", "Innstillinger"]),
    ));
    root.children
        .push(View::new(16, Kind::List(&["Fjord", "Fjell", "Skog"])));
    root.children
        .push(View::new(17, Kind::Label("Tab · piler · Enter")));
    root
}

/// Deterministic demo state for one appearance.
pub fn demo_state(theme: Theme) -> State {
    let mut s = State::new(theme);
    match theme {
        Theme::Dark => {
            s.focused = Some(4);
            s.set_bool(8, true);
            s.set_bool(9, true);
            s.set_bool(11, false);
            s.set_bool(12, true);
            s.set_int(13, 72);
            s.set_text(6, "Zelqa");
            s.set_choice(15, 1);
            s.set_choice(16, 1);
        }
        Theme::Light => {
            s.focused = Some(6);
            s.set_bool(8, false);
            s.set_bool(9, false);
            s.set_bool(11, true);
            s.set_bool(12, false);
            s.set_int(13, 35);
            s.set_choice(15, 0);
            s.set_choice(16, 0);
        }
    }
    s
}

/// Canonical accessibility dump for both appearances, used by `test=ui` and
/// compared against the host-side computation in `xtask`.
pub fn a11y_dump() -> Vec<String> {
    let mut out = Vec::new();
    for theme in [Theme::Dark, Theme::Light] {
        let view = demo_view();
        let state = demo_state(theme);
        for node in a11y(&view, &state) {
            out.push(format!("{} {}", theme.as_str(), node.line()));
        }
    }
    out
}

/// Synthetic key sequence for the `test=ui` keyboard regression: navigation,
/// activation, typing, arrow adjustments, radio/tab/list choices and focus reset.
pub const DEMO_KEYS: &[Key] = &[
    Key::Tab,
    Key::Space,
    Key::Space,
    Key::Tab,
    Key::Right,
    Key::Right,
    Key::Left,
    Key::Enter,
    Key::Tab,
    Key::Space,
    Key::Backspace,
    Key::Char('æ'),
    Key::Escape,
    Key::Tab,
    Key::Tab,
    Key::Tab,
    Key::Tab,
    Key::Tab,
    Key::Tab,
    Key::Tab,
    Key::Tab,
    Key::Right,
    Key::Left,
    Key::Tab,
    Key::Right,
    Key::Tab,
    Key::Down,
    Key::Space,
    Key::Escape,
    Key::Tab,
];

/// Accessibility dump after [`DEMO_KEYS`] have been delivered with a 16 ms step
/// per key, for both appearances. Also compared against `xtask`'s host run.
pub fn key_dump() -> Vec<String> {
    let view = demo_view();
    let mut out = Vec::new();
    for theme in [Theme::Dark, Theme::Light] {
        let mut state = demo_state(theme);
        for &key in DEMO_KEYS {
            let _ = state.handle(&view, key);
            state.step_ms(16);
        }
        for node in a11y(&view, &state) {
            out.push(format!("key {} {}", theme.as_str(), node.line()));
        }
    }
    out
}

/// Draws the full M11 gallery: dark and light panels side by side.
pub fn ui_scene(c: &mut Canvas<'_>) {
    let (w, h) = (c.width(), c.height());
    let k = scale_for(w as u32, h as u32) as i32;
    let scale = Scale::new(k as u32).unwrap_or_else(|| Scale::new(1).unwrap());
    let p = Appearance::Dark.palette();
    c.vertical_gradient(Rect::new(0, 0, w, h), p.background_top, p.background_bottom);
    let title = FontStyle {
        size: ts::TITLE.saturating_mul(k as u32),
        weight: ts::WEIGHT_BOLD,
        tracking: ts::TRACKING_DISPLAY,
    };
    c.text("UI-toolkit", 32 * k * FP, 50 * k * FP, &title, p.text);
    let caption = FontStyle {
        size: ts::CAPTION.saturating_mul(k as u32),
        weight: ts::WEIGHT_REGULAR,
        tracking: ts::TRACKING_BODY,
    };
    c.text(
        "komponenter · lys og mørk · tilgjengelighet",
        32 * k * FP,
        72 * k * FP,
        &caption,
        p.text_muted,
    );
    let lw = (w / k).max(1);
    let lh = (h / k).max(1);
    let outer = 32u16;
    let gap = 24u16;
    let top = 92u16;
    let bottom = 28u16;
    let panel_w = ((lw - i32::from(outer) * 2 - i32::from(gap)) / 2).max(160) as u16;
    let panel_h = (lh - i32::from(top) - i32::from(bottom)).max(160);
    let themes = [Theme::Dark, Theme::Light];
    for (i, theme) in themes.into_iter().enumerate() {
        let x = i32::from(outer) * k + i as i32 * (i32::from(panel_w) + i32::from(gap)) * k;
        let y = i32::from(top) * k;
        let label = match theme {
            Theme::Dark => "Mørk",
            Theme::Light => "Lys",
        };
        let label_w = text_w(label, &caption);
        c.text(
            label,
            (x + (panel_w as i32 * k - label_w) / 2) * FP,
            (i32::from(top) - 10 * k) * FP,
            &caption,
            p.text_muted,
        );
        let mut view = demo_view();
        view.width = Some(panel_w);
        let state = demo_state(theme);
        render(
            &view,
            &state,
            c,
            (x, y),
            i32::from(panel_w) * k,
            panel_h * k,
            scale,
        );
    }
}
