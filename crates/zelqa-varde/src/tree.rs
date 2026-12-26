// SPDX-License-Identifier: Apache-2.0
//! The tree of views an app describes, as the contract numbers it.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

/// `kind` in `ui_node`.
use crate::canvas::Picture;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Column,
    Row,
    Text,
    Button,
    Field,
    Checkbox,
    Canvas,
    Grid,
    Scroll,
    Switch,
    Progress,
    Slider,
    Layers,
    Picker,
    /// A field with more than one line.
    TextArea,
    /// A small sign, told apart by its name.
    Icon,
    /// A picture from a file.
    Image,
    /// A web page.
    Web,
}

impl Kind {
    /// A kind from a newer contract is shown as a column, so that its children are seen.
    pub fn from_number(n: i32) -> Self {
        match n {
            2 => Kind::Row,
            3 => Kind::Text,
            4 => Kind::Button,
            5 => Kind::Field,
            6 => Kind::Checkbox,
            7 => Kind::Canvas,
            8 => Kind::Grid,
            9 => Kind::Scroll,
            10 => Kind::Switch,
            11 => Kind::Progress,
            12 => Kind::Slider,
            13 => Kind::Layers,
            14 => Kind::Picker,
            15 => Kind::TextArea,
            16 => Kind::Image,
            17 => Kind::Icon,
            18 => Kind::Web,
            _ => Kind::Column,
        }
    }
}

/// `prop` in `ui_prop`.
pub mod prop {
    pub const FILL: i32 = 17;
    pub const GAP: i32 = 1;
    pub const STYLE: i32 = 2;
    pub const PADDING: i32 = 3;
    pub const ON: i32 = 4;
    pub const ALIGN: i32 = 5;
    pub const SPREAD: i32 = 6;
    pub const COLUMNS: i32 = 7;
    pub const PERCENT: i32 = 8;
    pub const NUMBER: i32 = 9;
    pub const FROM: i32 = 10;
    pub const TO: i32 = 11;
    pub const MAX_WIDTH: i32 = 12;
    pub const MIN_HEIGHT: i32 = 13;
    pub const DRAGS: i32 = 14;
    pub const SHORTCUT: i32 = 15;
    /// Where the node comes when the user goes on with Tab; lower first.
    pub const TAB_ORDER: i32 = 16;
    /// A field whose text is not to be seen (`.hemmelig()`), 1 when so. Varde's
    /// contract numbers it 23.
    pub const SECRET: i32 = 23;
}

/// `event` in `ui_on`.
pub mod event {
    pub const PRESS: i32 = 1;
    pub const CHANGED: i32 = 2;
    pub const NUMBER: i32 = 3;
    pub const HOVER: i32 = 4;
    pub const RIGHT_CLICK: i32 = 5;
    pub const DROP: i32 = 6;
    /// The rest are for a `Lerret`; their data is text with spaces between.
    pub const POINTER_DOWN: i32 = 7;
    pub const POINTER_MOVE: i32 = 8;
    pub const POINTER_UP: i32 = 9;
    pub const KEY_DOWN: i32 = 10;
    pub const KEY_UP: i32 = 11;
    pub const SCROLL: i32 = 12;
    pub const SIZE: i32 = 13;
    /// A web page tells its title, and that a link of it was followed.
    pub const TITLE: i32 = 0;
    pub const LINK: i32 = 15;
}

/// How text looks: `prop` [`prop::STYLE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Normal,
    Muted,
    Strong,
    /// A large text, for an answer or a heading.
    Large,
    /// A third kind of button, beside the normal and the strong one.
    Tinted,
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: i32,
    pub kind: Kind,
    pub text: String,
    /// The placeholder of a field; for the others the name a screen reader says.
    pub hint: String,
    /// What a `Bilde` node shows; `None` when its file was no picture.
    pub image: Option<Rc<Picture>>,
    /// Where the content of a web page came from.
    pub address: String,
    /// The web page a `Nettside` node shows.
    pub(crate) page: Option<Rc<crate::web::Page>>,
    props: Vec<(i32, i32)>,
    on: Vec<(i32, i32)>,
    pub children: Vec<usize>,
}

impl Node {
    fn prop(&self, name: i32) -> Option<i32> {
        self.props.iter().rev().find(|p| p.0 == name).map(|p| p.1)
    }

    pub fn number(&self, name: i32, otherwise: i32) -> i32 {
        self.prop(name).unwrap_or(otherwise)
    }

    /// Every value given for `name`: a node can have more than one shortcut.
    pub fn all(&self, name: i32) -> impl Iterator<Item = i32> + '_ {
        let given = self.props.iter().filter(move |p| p.0 == name);
        given.map(|p| p.1)
    }

    pub fn has(&self, name: i32) -> bool {
        self.prop(name).is_some()
    }

    pub fn look(&self) -> Look {
        match self.prop(prop::STYLE) {
            Some(1) => Look::Muted,
            Some(2) => Look::Strong,
            Some(3) => Look::Large,
            Some(4) => Look::Tinted,
            _ => Look::Normal,
        }
    }

    /// A button that says it cannot be used now.
    pub fn is_off(&self) -> bool {
        self.kind == Kind::Button && self.hint.ends_with("ikke tilgjengelig")
    }

    /// A button for something that is not made yet.
    pub fn is_coming(&self) -> bool {
        self.kind == Kind::Button && self.hint.ends_with("kommer, ikke tilgjengelig")
    }

    /// A field that shows dots for what is written: it is not drawn, read aloud or
    /// copied.
    pub fn is_secret(&self) -> bool {
        self.kind == Kind::Field && self.number(prop::SECRET, 0) == 1
    }

    /// A field the user writes in.
    pub fn is_text(&self) -> bool {
        matches!(self.kind, Kind::Field | Kind::TextArea)
    }

    /// Something happens when the pointer presses it.
    pub fn takes_press(&self) -> bool {
        self.is_text()
            || matches!(self.kind, Kind::Slider | Kind::Picker | Kind::Web)
            || self.callback(event::PRESS).is_some()
    }

    /// A picture one chooses with the pointer, and so with the keyboard.
    pub fn is_choosable(&self) -> bool {
        self.kind == Kind::Image && self.callback(event::POINTER_DOWN).is_some()
    }

    /// The keyboard can be on it.
    pub fn takes_focus(&self) -> bool {
        // A key without a face is for its letter only.
        let faceless = self.kind == Kind::Button && self.text.is_empty();
        !faceless
            && (self.takes_press()
                || self.is_choosable()
                || self.callback(event::KEY_DOWN).is_some())
    }

    pub fn callback(&self, event: i32) -> Option<i32> {
        self.on.iter().rev().find(|e| e.0 == event).map(|e| e.1)
    }
}

/// One picture of the app: nodes in the order they were declared, so that a parent always
/// comes before its children.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    /// The app's number for this picture; goes back with every event.
    pub generation: i32,
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
}

/// The most nodes one picture can have. More is a mistake in the app.
pub const MAX_NODES: usize = 20_000;

impl Tree {
    pub fn new(generation: i32) -> Self {
        Self {
            generation,
            ..Self::default()
        }
    }

    pub fn find(&self, id: i32) -> Option<usize> {
        // Mostly asked about the node that was declared last.
        self.nodes.iter().rposition(|n| n.id == id)
    }

    /// Declares a node. The error is what the app did wrong.
    pub fn add(&mut self, id: i32, parent: i32, kind: i32) -> Result<(), &'static str> {
        if self.nodes.len() >= MAX_NODES {
            return Err("too many nodes");
        }
        if self.find(id).is_some() {
            return Err("a node id is used twice");
        }
        let at = self.nodes.len();
        if parent == 0 {
            self.roots.push(at);
        } else {
            let parent = self.find(parent).ok_or("a node has an unknown parent")?;
            self.nodes[parent].children.push(at);
        }
        self.nodes.push(Node {
            id,
            kind: Kind::from_number(kind),
            text: String::new(),
            hint: String::new(),
            image: None,
            address: String::new(),
            page: None,
            props: Vec::new(),
            on: Vec::new(),
            children: Vec::new(),
        });
        Ok(())
    }

    pub fn set_address(&mut self, id: i32, address: String) -> bool {
        let Some(at) = self.find(id) else {
            return false;
        };
        self.nodes[at].address = address;
        true
    }

    pub fn set_prop(&mut self, id: i32, name: i32, value: i32) -> bool {
        let Some(at) = self.find(id) else {
            return false;
        };
        self.nodes[at].props.push((name, value));
        true
    }

    pub fn set_callback(&mut self, id: i32, event: i32, callback: i32) -> bool {
        let Some(at) = self.find(id) else {
            return false;
        };
        self.nodes[at].on.push((event, callback));
        true
    }

    pub fn set_text(&mut self, id: i32, text: String, hint: bool) -> bool {
        let Some(at) = self.find(id) else {
            return false;
        };
        let node = &mut self.nodes[at];
        if hint {
            node.hint = text;
        } else {
            node.text = text;
        }
        true
    }
}
