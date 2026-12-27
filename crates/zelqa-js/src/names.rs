// SPDX-License-Identifier: Apache-2.0
//! Names of properties and variables as numbers, so that two are compared at once. Those
//! the machine itself speaks of have a number that is known when it is built.

use alloc::vec::Vec;

use super::table::Table;
use super::text::Text;

/// The number of a name.
pub type Name = u32;

macro_rules! known {
    ($($id:ident = $text:literal),* $(,)?) => {
        /// The names known from the start.
        #[allow(non_upper_case_globals, dead_code)]
        pub mod n {
            #[repr(u32)]
            #[allow(non_camel_case_types, clippy::enum_variant_names, clippy::upper_case_acronyms)]
            enum At { $($id),* }
            $(pub const $id: u32 = At::$id as u32;)*
        }
        const KNOWN: &[&str] = &[$($text),*];
    };
}

known! {
    // Words that cannot be names, up to `kw_last`.
    kw_break = "break", kw_case = "case", kw_catch = "catch", kw_class = "class",
    kw_const = "const", kw_continue = "continue", kw_debugger = "debugger",
    kw_default = "default", kw_delete = "delete", kw_do = "do", kw_else = "else",
    kw_enum = "enum", kw_export = "export", kw_extends = "extends", kw_false = "false",
    kw_finally = "finally", kw_for = "for", kw_function = "function", kw_if = "if",
    kw_import = "import", kw_in = "in", kw_instanceof = "instanceof", kw_new = "new",
    kw_null = "null", kw_return = "return", kw_super = "super", kw_switch = "switch",
    kw_this = "this", kw_throw = "throw", kw_true = "true", kw_try = "try",
    kw_typeof = "typeof", kw_var = "var", kw_void = "void", kw_while = "while",
    kw_with = "with", kw_last = "\u{0}last",
    // Words that are only sometimes words.
    let_ = "let", static_ = "static", yield_ = "yield", await_ = "await",
    async_ = "async", of = "of", get = "get", set = "set", as_ = "as", from = "from",
    target = "target", meta = "meta",
    // What the machine speaks of.
    empty = "", length = "length", prototype = "prototype", constructor = "constructor",
    name = "name", message = "message", stack = "stack", cause = "cause", errors = "errors",
    arguments = "arguments", callee = "callee", eval = "eval", undefined = "undefined",
    value = "value", done = "done", next = "next", return_ = "\u{0}return", then = "then",
    proto = "__proto__", to_string = "toString", value_of = "valueOf", to_json = "toJSON",
    index = "index", input = "input", groups = "groups", indices = "indices",
    last_index = "lastIndex", raw = "raw", writable = "writable",
    enumerable = "enumerable", configurable = "configurable", global_this = "globalThis",
    star_default = "\u{0}default", this_ = "\u{0}this", new_target = "\u{0}target",
    home = "\u{0}home", fields = "\u{0}fields", resolve = "resolve", reject = "reject",
    promise = "promise", status = "status", reason = "reason", add = "add", has = "has",
    delete = "\u{0}delete", exec = "exec", flags = "flags", source = "source",
    apply = "apply", construct = "construct", define_property = "defineProperty",
    delete_property = "deleteProperty",
    get_own_property_descriptor = "getOwnPropertyDescriptor",
    get_prototype_of = "getPrototypeOf", set_prototype_of = "setPrototypeOf",
    is_extensible = "isExtensible", prevent_extensions = "preventExtensions",
    own_keys = "ownKeys", size = "size", keys = "keys", anonymous = "anonymous",
    url = "url", proxy = "proxy", revoke = "revoke", join = "join", key = "key",
    object = "object", module_env = "\u{0}module",
}

/// All names there are.
#[derive(Debug)]
pub struct Names {
    texts: Vec<Text>,
    table: Table,
}

impl Default for Names {
    fn default() -> Self {
        let mut names = Names {
            texts: Vec::new(),
            table: Table::default(),
        };
        for text in KNOWN {
            // Two of those with a mark before them are words of the language as well.
            names.add(&Text::from(*text));
        }
        names
    }
}

impl Names {
    fn look(&self, text: &Text) -> Option<Name> {
        self.table
            .find(text.hash(), |at| self.texts[at as usize] == *text)
    }

    pub fn add(&mut self, text: &Text) -> Name {
        if let Some(found) = self.look(text) {
            return found;
        }
        let new = self.texts.len() as u32;
        self.texts.push(text.clone());
        let texts = &self.texts;
        self.table
            .insert(text.hash(), new, |at| texts[at as usize].hash());
        new
    }

    pub fn of(&mut self, text: &str) -> Name {
        self.add(&Text::from(text))
    }

    pub fn text(&self, name: Name) -> &Text {
        &self.texts[name as usize]
    }
}
