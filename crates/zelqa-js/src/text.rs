// SPDX-License-Identifier: Apache-2.0
//! Strings as JavaScript has them: rows of 16-bit units. Those that fit are kept a byte
//! to a unit, and long ones that are put together are only joined when they are read, so
//! that building a text piece by piece does not copy it each time.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, OnceCell, RefCell};
use core::cmp::Ordering;

/// The most units of one string.
pub const LONGEST: usize = 1 << 28;
/// Shorter ones are joined at once.
const JOIN_AT_ONCE: usize = 32;

#[derive(Debug)]
pub enum Flat {
    Bytes(Box<[u8]>),
    Units(Box<[u16]>),
}

#[derive(Debug)]
struct Inner {
    flat: OnceCell<Flat>,
    halves: RefCell<Option<(Text, Text)>>,
    len: usize,
    hash: Cell<u32>,
}

/// A string. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Text(Rc<Inner>);

impl Text {
    /// Its part of the bytes that it and its copies share.
    pub fn weight(&self) -> usize {
        let wide = matches!(self.0.flat.get(), Some(Flat::Units(_)));
        (48 + (self.0.len << u32::from(wide))) / Rc::strong_count(&self.0)
    }
}

impl Drop for Inner {
    // Halves of halves are let go one by one: there may be very many inside each other.
    fn drop(&mut self) {
        let Some((a, b)) = self.halves.get_mut().take() else {
            return;
        };
        let mut left = alloc::vec![a, b];
        while let Some(text) = left.pop() {
            if let Some(mut inner) = Rc::into_inner(text.0)
                && let Some((a, b)) = inner.halves.get_mut().take()
            {
                left.push(a);
                left.push(b);
            }
        }
    }
}

impl From<&str> for Text {
    fn from(text: &str) -> Self {
        if text.is_ascii() {
            return Text::of(Flat::Bytes(text.as_bytes().into()));
        }
        Text::from_units(text.encode_utf16().collect())
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        if text.is_ascii() {
            return Text::of(Flat::Bytes(text.into_bytes().into()));
        }
        Text::from(text.as_str())
    }
}

impl Text {
    fn of(flat: Flat) -> Self {
        let len = match &flat {
            Flat::Bytes(b) => b.len(),
            Flat::Units(u) => u.len(),
        };
        let cell = OnceCell::new();
        let _ = cell.set(flat);
        Text(Rc::new(Inner {
            flat: cell,
            halves: RefCell::new(None),
            len,
            hash: Cell::new(0),
        }))
    }

    pub fn empty() -> Self {
        Text::of(Flat::Bytes(Box::default()))
    }

    pub fn from_units(units: Vec<u16>) -> Self {
        if units.iter().all(|&u| u < 256) {
            return Text::of(Flat::Bytes(units.into_iter().map(|u| u as u8).collect()));
        }
        Text::of(Flat::Units(units.into()))
    }

    /// Of units that each fit in a byte.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        Text::of(Flat::Bytes(bytes.into()))
    }

    pub fn from_unit(unit: u16) -> Self {
        match u8::try_from(unit) {
            Ok(b) => Text::of(Flat::Bytes(Box::new([b]))),
            Err(_) => Text::of(Flat::Units(Box::new([unit]))),
        }
    }

    pub fn len(&self) -> usize {
        self.0.len
    }

    pub fn is_empty(&self) -> bool {
        self.0.len == 0
    }

    pub fn same_place(&self, other: &Text) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// All of it in one piece.
    pub fn flat(&self) -> &Flat {
        self.0.flat.get_or_init(|| {
            let halves = self.0.halves.borrow_mut().take();
            let mut bytes: Vec<u8> = Vec::with_capacity(self.0.len);
            let mut units: Option<Vec<u16>> = None;
            let mut left: Vec<Text> = Vec::new();
            if let Some((a, b)) = halves {
                left.push(b);
                left.push(a);
            }
            while let Some(text) = left.pop() {
                if text.0.flat.get().is_none()
                    && let Some((a, b)) = &*text.0.halves.borrow()
                {
                    left.push(b.clone());
                    left.push(a.clone());
                    continue;
                }
                match (text.flat(), &mut units) {
                    (Flat::Bytes(b), None) => bytes.extend_from_slice(b),
                    (Flat::Bytes(b), Some(u)) => u.extend(b.iter().map(|&b| u16::from(b))),
                    (Flat::Units(new), Some(u)) => u.extend_from_slice(new),
                    (Flat::Units(new), None) => {
                        let mut all: Vec<u16> = Vec::with_capacity(self.0.len);
                        all.extend(bytes.iter().map(|&b| u16::from(b)));
                        all.extend_from_slice(new);
                        bytes = Vec::new();
                        units = Some(all);
                    }
                }
            }
            match units {
                Some(units) => Flat::Units(units.into()),
                None => Flat::Bytes(bytes.into()),
            }
        })
    }

    /// The unit at `at`, which must be inside.
    pub fn at(&self, at: usize) -> u16 {
        match self.flat() {
            Flat::Bytes(b) => u16::from(b[at]),
            Flat::Units(u) => u[at],
        }
    }

    pub fn get(&self, at: usize) -> Option<u16> {
        (at < self.len()).then(|| self.at(at))
    }

    /// The character that begins at `at`, and how many units it takes.
    pub fn point_at(&self, at: usize) -> (u32, usize) {
        let first = u32::from(self.at(at));
        if (0xd800..0xdc00).contains(&first)
            && let Some(second) = self.get(at + 1)
            && (0xdc00..0xe000).contains(&second)
        {
            return (
                0x1_0000 + ((first - 0xd800) << 10) + (u32::from(second) - 0xdc00),
                2,
            );
        }
        (first, 1)
    }

    pub fn units(&self) -> Vec<u16> {
        match self.flat() {
            Flat::Bytes(b) => b.iter().map(|&b| u16::from(b)).collect(),
            Flat::Units(u) => u.to_vec(),
        }
    }

    /// From `from` up to `to`, both inside.
    pub fn part(&self, from: usize, to: usize) -> Text {
        if from >= to {
            return Text::empty();
        }
        if from == 0 && to == self.len() {
            return self.clone();
        }
        match self.flat() {
            Flat::Bytes(b) => Text::of(Flat::Bytes(b[from..to].into())),
            Flat::Units(u) => Text::from_units(u[from..to].to_vec()),
        }
    }

    /// `self` with `other` after it; the caller sees to [`LONGEST`].
    pub fn join(&self, other: &Text) -> Text {
        if self.is_empty() {
            return other.clone();
        }
        if other.is_empty() {
            return self.clone();
        }
        let len = self.len() + other.len();
        if len <= JOIN_AT_ONCE {
            return match (self.flat(), other.flat()) {
                (Flat::Bytes(a), Flat::Bytes(b)) => {
                    let mut all = Vec::with_capacity(len);
                    all.extend_from_slice(a);
                    all.extend_from_slice(b);
                    Text::of(Flat::Bytes(all.into()))
                }
                _ => {
                    let mut all = self.units();
                    all.extend(other.units());
                    Text::of(Flat::Units(all.into()))
                }
            };
        }
        Text(Rc::new(Inner {
            flat: OnceCell::new(),
            halves: RefCell::new(Some((self.clone(), other.clone()))),
            len,
            hash: Cell::new(0),
        }))
    }

    pub fn hash(&self) -> u32 {
        let known = self.0.hash.get();
        if known != 0 {
            return known;
        }
        let step = |h: u32, u: u16| (h ^ u32::from(u)).wrapping_mul(0x0100_0193);
        let hash = match self.flat() {
            Flat::Bytes(b) => b.iter().fold(0x811c_9dc5, |h, &b| step(h, u16::from(b))),
            Flat::Units(u) => u.iter().fold(0x811c_9dc5, |h, &u| step(h, u)),
        };
        let hash = super::table::mix(hash).max(1);
        self.0.hash.set(hash);
        hash
    }

    /// Where `needle` is found at or after `from`.
    pub fn find(&self, needle: &Text, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), needle.len());
        if m > n || from > n - m {
            return None;
        }
        if m == 0 {
            return Some(from);
        }
        match (self.flat(), needle.flat()) {
            (Flat::Bytes(hay), Flat::Bytes(nee)) => {
                let first = nee[0];
                (from..=n - m).find(|&i| hay[i] == first && hay[i..i + m] == **nee)
            }
            (Flat::Bytes(_), Flat::Units(_)) => None,
            (Flat::Units(hay), _) => {
                let nee = needle.units();
                (from..=n - m).find(|&i| hay[i] == nee[0] && hay[i..i + m] == *nee)
            }
        }
    }

    /// The last place at or before `from` where `needle` is found.
    pub fn rfind(&self, needle: &Text, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), needle.len());
        if m > n {
            return None;
        }
        let fits = |i: usize| (0..m).all(|k| self.at(i + k) == needle.at(k));
        (0..=from.min(n - m)).rev().find(|&i| fits(i))
    }

    pub fn ascii(&self) -> Option<&str> {
        match self.flat() {
            Flat::Bytes(b) if b.is_ascii() => core::str::from_utf8(b).ok(),
            _ => None,
        }
    }

    /// As Rust has text; halves of characters become `�`.
    pub fn read(&self) -> String {
        match self.flat() {
            Flat::Bytes(b) => b.iter().map(|&b| char::from(b)).collect(),
            Flat::Units(u) => String::from_utf16_lossy(u),
        }
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        if self.same_place(other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        match (self.flat(), other.flat()) {
            (Flat::Bytes(a), Flat::Bytes(b)) => a == b,
            (Flat::Units(a), Flat::Units(b)) => a == b,
            // What fits in bytes is always kept so.
            _ => false,
        }
    }
}

impl Eq for Text {}

impl PartialOrd for Text {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Text {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.flat(), other.flat()) {
            (Flat::Bytes(a), Flat::Bytes(b)) => a.cmp(b),
            (Flat::Units(a), Flat::Units(b)) => a.cmp(b),
            _ => self.units().cmp(&other.units()),
        }
    }
}
