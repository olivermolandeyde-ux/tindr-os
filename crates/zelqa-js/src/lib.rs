// SPDX-License-Identifier: Apache-2.0
//! JavaScript for ZELQA's browser. A script is read into a tree ([`parse`]), made into
//! steps for a machine with a stack ([`compile`]), and run ([`Vm`]). There is no `unsafe`
//! here: objects are numbers in a list, and a mistake can give a wrong answer but not
//! reach other memory. What scripts may use of time and memory has an end.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod ast;
mod base;
mod big;
mod code;
mod compile;
mod lex;
mod lib_date;
mod lib_intl;
mod lib_list;
mod lib_more;
mod lib_regex;
mod lib_text;
mod math;
mod module;
mod names;
mod number;
mod parse;
mod promise;
mod proxy;
mod regex;
mod run;
mod table;
mod text;
mod value;
mod vm;

pub use base::{gather, inspect, items, maker, tag};
pub use big::Big;
pub use module::Wanted;
pub use names::{Name, n};
pub use regex::is_all;
pub use text::Text;
pub use value::{
    ALL, Args, CHANGE, Fault, HIDDEN, Id, Key, Kind, LIST, Marker, NONE, Native, Res, State, Thing,
    Value,
};
pub use vm::{Err, Host, Job, Vm, sym};

/// The most objects at once.
const MOST_OBJECTS: usize = 1_500_000;

#[cfg(test)]
mod tests;
