// SPDX-License-Identifier: Apache-2.0
//! The Registry: a small table from a UTF-8 name to a capability value.
//!
//! Names are compared as raw bytes (UTF-8 is required at the edge that accepts them).
//! A name that is already registered is refused, so a later Task cannot replace a
//! service it does not own (D59).
#![no_std]

#[cfg(test)]
extern crate std;

/// Longest name, in bytes.
pub const NAME_MAX: usize = 32;
/// Names the table holds.
pub const CAPACITY: usize = 16;

/// Why a registration or lookup failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    EmptyName,
    NameTooLong,
    NotUtf8,
    Exists,
    Full,
    NotFound,
}

#[derive(Debug)]
struct Entry<T> {
    name: [u8; NAME_MAX],
    len: u8,
    value: T,
}

/// Name to capability map. `T` is the capability the kernel stores (an object id and
/// its rights); this crate does not interpret it.
#[derive(Debug)]
pub struct Registry<T> {
    entries: [Option<Entry<T>>; CAPACITY],
    len: usize,
}

impl<T> Default for Registry<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Registry<T> {
    pub const fn new() -> Self {
        Self {
            entries: [const { None }; CAPACITY],
            len: 0,
        }
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Binds `name` to `value`. The name must be non-empty UTF-8 of at most [`NAME_MAX`] bytes.
    pub fn register(&mut self, name: &[u8], value: T) -> Result<(), Error> {
        let len = check_name(name)?;
        if self.find(name).is_some() {
            return Err(Error::Exists);
        }
        let slot = self
            .entries
            .iter()
            .position(|e| e.is_none())
            .ok_or(Error::Full)?;
        let mut stored = [0u8; NAME_MAX];
        stored[..len].copy_from_slice(name);
        self.entries[slot] = Some(Entry {
            name: stored,
            len: len as u8,
            value,
        });
        self.len += 1;
        Ok(())
    }

    /// Takes out the first entry that `mine` accepts, so its name is free again.
    pub fn remove(&mut self, mine: impl Fn(&T) -> bool) -> Option<T> {
        let slot = self
            .entries
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| mine(&e.value)))?;
        self.len -= 1;
        self.entries[slot].take().map(|e| e.value)
    }

    /// The value registered under `name`.
    pub fn lookup(&self, name: &[u8]) -> Result<&T, Error> {
        check_name(name)?;
        let slot = self.find(name).ok_or(Error::NotFound)?;
        Ok(&self.entries[slot].as_ref().ok_or(Error::NotFound)?.value)
    }

    fn find(&self, name: &[u8]) -> Option<usize> {
        self.entries.iter().position(|e| {
            e.as_ref()
                .is_some_and(|e| e.name[..e.len as usize] == *name)
        })
    }
}

fn check_name(name: &[u8]) -> Result<usize, Error> {
    if name.is_empty() {
        return Err(Error::EmptyName);
    }
    if name.len() > NAME_MAX {
        return Err(Error::NameTooLong);
    }
    if core::str::from_utf8(name).is_err() {
        return Err(Error::NotUtf8);
    }
    Ok(name.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    #[test]
    fn register_lookup_and_duplicates() {
        let mut reg = Registry::new();
        assert_eq!(reg.lookup(b"echo"), Err(Error::NotFound));
        reg.register(b"echo", 7u32).unwrap();
        assert_eq!(*reg.lookup(b"echo").unwrap(), 7);
        assert_eq!(reg.register(b"echo", 8), Err(Error::Exists));
        assert_eq!(reg.register(b"", 1), Err(Error::EmptyName));
        assert_eq!(reg.register(&[0xff, 0xfe], 1), Err(Error::NotUtf8));
        assert_eq!(
            reg.register(&[b'a'; NAME_MAX + 1], 1),
            Err(Error::NameTooLong)
        );
        reg.register("æøå".as_bytes(), 3u32).unwrap();
        assert_eq!(*reg.lookup("æøå".as_bytes()).unwrap(), 3);
    }

    #[test]
    fn the_table_fills() {
        let mut reg = Registry::new();
        for i in 0..CAPACITY {
            let name = [b'a' + (i as u8)];
            reg.register(&name, i as u32).unwrap();
        }
        assert_eq!(reg.register(b"overflow", 1u32), Err(Error::Full));
        assert_eq!(reg.len(), CAPACITY);
    }

    /// Random names, including invalid UTF-8, never panic. A name that was registered
    /// is found, and a name that was not is [`Error::NotFound`].
    #[test]
    fn a_removed_name_is_free_again() {
        let mut reg = Registry::new();
        reg.register(b"input", 1).unwrap();
        reg.register(b"audio", 2).unwrap();
        assert_eq!(reg.remove(|&v| v == 7), None);
        assert_eq!(reg.remove(|&v| v == 1), Some(1));
        assert_eq!(reg.len(), 1);
        assert_eq!(reg.lookup(b"input"), Err(Error::NotFound));
        assert_eq!(reg.lookup(b"audio"), Ok(&2));
        reg.register(b"input", 3).unwrap();
        assert_eq!(reg.lookup(b"input"), Ok(&3));
    }

    #[test]
    fn fuzz_register_and_lookup() {
        let mut rng = 0x51a7_u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut reg = Registry::new();
        let mut names: Vec<Vec<u8>> = Vec::new();
        for _ in 0..2_000 {
            let n = (next() as usize % (NAME_MAX + 4)) + 1;
            let bytes: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            match reg.register(&bytes, next() as u32) {
                Ok(()) => names.push(bytes),
                Err(Error::NotUtf8 | Error::NameTooLong | Error::Exists | Error::Full) => {}
                Err(other) => panic!("{other:?}"),
            }
            if !names.is_empty() && next() % 2 == 0 {
                let i = next() as usize % names.len();
                assert!(reg.lookup(&names[i]).is_ok());
            }
            let missing = b"no-such-name-xyz";
            if !names.iter().any(|n| n.as_slice() == missing) {
                assert_eq!(reg.lookup(missing), Err(Error::NotFound));
            }
        }
    }
}
