// SPDX-License-Identifier: Apache-2.0
//! The fonts web pages bring along: WOFF2, WOFF and OpenType files, with outlines of either
//! kind and weights that glide.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod brotli;
mod cff;
mod colour;
mod face;
mod font;
mod glide;
mod pairs;
mod swaps;
#[cfg(test)]
mod tests;
mod unwrap;

pub use colour::{Sign, Signs};
pub use face::Face;
pub use font::Font;
pub use glide::Cut;

/// The bytes are no font that can be used, or go past what a page may bring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Broken;

impl From<brotli::Broken> for Broken {
    fn from(_: brotli::Broken) -> Self {
        Broken
    }
}

/// Numbers in a table, the largest byte first. Past the end there is nothing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Data<'a>(pub &'a [u8]);

impl<'a> Data<'a> {
    pub fn part(self, at: usize, size: usize) -> Result<&'a [u8], Broken> {
        let end = at.checked_add(size).ok_or(Broken)?;
        self.0.get(at..end).ok_or(Broken)
    }

    pub fn from(self, at: usize) -> Result<Data<'a>, Broken> {
        self.0.get(at..).map(Data).ok_or(Broken)
    }

    pub fn u8(self, at: usize) -> Result<u8, Broken> {
        self.0.get(at).copied().ok_or(Broken)
    }

    pub fn u16(self, at: usize) -> Result<u16, Broken> {
        self.part(at, 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn i16(self, at: usize) -> Result<i16, Broken> {
        self.u16(at).map(|v| v as i16)
    }

    pub fn u32(self, at: usize) -> Result<u32, Broken> {
        self.part(at, 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// An offset, as wide as a place in memory.
    pub fn at(self, at: usize) -> Result<usize, Broken> {
        self.u16(at).map(usize::from)
    }

    pub fn far(self, at: usize) -> Result<usize, Broken> {
        self.u32(at).map(|v| v as usize)
    }
}

/// Reads one number after the other.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stream<'a> {
    pub data: Data<'a>,
    pub at: usize,
}

impl<'a> Stream<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Stream {
            data: Data(data),
            at: 0,
        }
    }

    pub fn u8(&mut self) -> Result<u8, Broken> {
        self.at += 1;
        self.data.u8(self.at - 1)
    }

    pub fn u16(&mut self) -> Result<u16, Broken> {
        self.at += 2;
        self.data.u16(self.at - 2)
    }

    pub fn i16(&mut self) -> Result<i16, Broken> {
        self.u16().map(|v| v as i16)
    }

    pub fn u32(&mut self) -> Result<u32, Broken> {
        self.at += 4;
        self.data.u32(self.at - 4)
    }

    pub fn take(&mut self, size: usize) -> Result<&'a [u8], Broken> {
        let part = self.data.part(self.at, size)?;
        self.at += size;
        Ok(part)
    }
}
