// SPDX-License-Identifier: Apache-2.0
//! The user of the machine: a name and a password. The password is never kept, only a
//! salt drawn at random and the Argon2id hash of the two (RFC 9106), which takes long
//! enough to make that guessing is slow. The record is a few lines of text in
//! `/home/.bruker`, and is read as what it may be: anything.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use argon2::{Algorithm, Argon2, Params, Version};

/// Bytes of a name, and characters of a password.
pub const MOST_NAME: usize = 48;
pub const LEAST_PASSWORD: usize = 4;
pub const MOST_PASSWORD: usize = 128;
/// Bytes of salt the maker must draw.
pub const SALT: usize = 16;
const HASH: usize = 32;
/// 12 MiB and three passes: about a third of a second on a laptop.
const COST: (u32, u32) = (12 * 1024, 3);
/// The most a stored record may ask for, so that a written file cannot use all there is.
const MOST_COST: (u32, u32) = (64 * 1024, 10);
const HEADER: &str = "zelqa-bruker 1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Empty, too long, or with characters that are not written.
    Name,
    TooShort,
    TooLong,
    /// The hash could not be made: too little memory.
    NoRoom,
}

#[derive(Clone, PartialEq, Eq)]
pub struct User {
    name: String,
    memory: u32,
    passes: u32,
    salt: [u8; SALT],
    hash: [u8; HASH],
}

/// Nothing of the salt or the hash is ever written out by printing a user.
impl core::fmt::Debug for User {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "User({})", self.name)
    }
}

fn hash(password: &str, salt: &[u8; SALT], memory: u32, passes: u32) -> Option<[u8; HASH]> {
    let params = Params::new(memory, passes, 1, Some(HASH)).ok()?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = [0; HASH];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut out)
        .ok()?;
    Some(out)
}

/// The name as it is kept: without space around it.
fn tidy(name: &str) -> Option<&str> {
    let name = name.trim();
    let written = !name.chars().any(char::is_control);
    (!name.is_empty() && name.len() <= MOST_NAME && written).then_some(name)
}

impl User {
    /// A new user. `salt` must be freshly drawn at random.
    pub fn new(name: &str, password: &str, salt: [u8; SALT]) -> Result<Self, Refused> {
        let name = tidy(name).ok_or(Refused::Name)?;
        let letters = password.chars().count();
        if letters < LEAST_PASSWORD {
            return Err(Refused::TooShort);
        }
        if letters > MOST_PASSWORD {
            return Err(Refused::TooLong);
        }
        let (memory, passes) = COST;
        let hash = hash(password, &salt, memory, passes).ok_or(Refused::NoRoom)?;
        Ok(User {
            name: name.into(),
            memory,
            passes,
            salt,
            hash,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether `password` is the one. Takes as long for a wrong one as for the right.
    pub fn verify(&self, password: &str) -> bool {
        if password.chars().count() > MOST_PASSWORD {
            return false;
        }
        let Some(made) = hash(password, &self.salt, self.memory, self.passes) else {
            return false;
        };
        // Every byte is looked at, so that the time says nothing about where they differ.
        let differences = made
            .iter()
            .zip(self.hash)
            .fold(0u8, |all, (a, b)| all | (a ^ b));
        differences == 0
    }

    /// The record as it is stored.
    pub fn record(&self) -> String {
        format!(
            "{HEADER}\n{}\n{} {}\n{}\n{}\n",
            self.name,
            self.memory,
            self.passes,
            hex(&self.salt),
            hex(&self.hash)
        )
    }

    /// Reads a stored record; `None` when it is not one.
    pub fn read(record: &str) -> Option<Self> {
        let mut lines = record.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let name = tidy(lines.next()?)?;
        let (memory, passes) = lines.next()?.split_once(' ')?;
        let (memory, passes): (u32, u32) = (memory.parse().ok()?, passes.parse().ok()?);
        if memory > MOST_COST.0 || passes > MOST_COST.1 {
            return None;
        }
        let salt = unhex(lines.next()?)?.try_into().ok()?;
        let hash = unhex(lines.next()?)?.try_into().ok()?;
        Some(User {
            name: name.into(),
            memory,
            passes,
            salt,
            hash,
        })
    }
}

/// Seconds to wait before the next try, after `failures` wrong ones in a row.
pub fn wait_after(failures: u32) -> u64 {
    match failures {
        0..=2 => 0,
        n => (1u64 << (n - 2).min(6)).min(60),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || text.len() > 128 || !text.is_ascii() {
        return None;
    }
    let pairs = (0..text.len()).step_by(2);
    pairs
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}
