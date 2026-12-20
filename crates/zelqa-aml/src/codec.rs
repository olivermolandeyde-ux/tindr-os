// SPDX-License-Identifier: Apache-2.0
//! AML byte code primitives: cursors, package lengths, name strings and constants
//! (ACPI 6.5, 20.2).

use alloc::vec::Vec;

use crate::Error;
use crate::namespace::{NameSeg, ParsedName};

/// Deepest name path accepted (real firmware uses fewer than 8 segments).
pub const MAX_NAME_SEGMENTS: usize = 32;

/// First character of a name segment (`A`-`Z` or `_`).
pub fn is_lead_name_char(b: u8) -> bool {
    b == b'_' || b.is_ascii_uppercase()
}

/// A subsequent character of a name segment (lead character or digit).
pub fn is_name_char(b: u8) -> bool {
    is_lead_name_char(b) || b.is_ascii_digit()
}

/// True when `b` can start a NameString (including root and parent prefixes).
pub fn starts_name(b: u8) -> bool {
    matches!(b, 0x5C | 0x5E | 0x2E | 0x2F) || is_lead_name_char(b)
}

/// A bounds-checked cursor over AML bytes.
#[derive(Debug, Clone, Copy)]
pub struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    pub fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    pub fn next_u8(&mut self) -> Result<u8, Error> {
        let b = self.peek().ok_or(Error::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::Truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    /// The bytes not consumed yet.
    pub fn rest(&self) -> &'a [u8] {
        &self.bytes[self.pos.min(self.bytes.len())..]
    }

    pub fn u16(&mut self) -> Result<u16, Error> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn u64(&mut self) -> Result<u64, Error> {
        let b = self.bytes(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    /// Decodes a PkgLength value (ACPI 6.5, 20.2.4) and advances past its bytes. The
    /// returned number is the encoded value, without interpreting it as a package.
    pub fn pkglength(&mut self) -> Result<usize, Error> {
        let lead = self.next_u8()?;
        let follow = usize::from(lead >> 6);
        if follow == 0 {
            return Ok(usize::from(lead & 0x3F));
        }
        let mut len = usize::from(lead & 0x0F);
        for i in 0..follow {
            len |= usize::from(self.next_u8()?) << (4 + 8 * i);
        }
        Ok(len)
    }

    /// Decodes `PkgLength <body>`: consumes the package from this cursor, leaves the cursor
    /// just after it, and returns a cursor over the body. PkgLength counts its own bytes.
    pub fn package(&mut self) -> Result<Cursor<'a>, Error> {
        let start = self.pos;
        let len = self.pkglength()?;
        let used = self.pos - start;
        if len < used {
            return Err(Error::BadPkgLength);
        }
        let end = start.checked_add(len).ok_or(Error::BadPkgLength)?;
        let body = self.bytes.get(start + used..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(Cursor::new(body))
    }

    /// Decodes one NameSeg (four validated bytes).
    pub fn name_seg(&mut self) -> Result<NameSeg, Error> {
        let b = self.bytes(4)?;
        if !is_lead_name_char(b[0])
            || !is_name_char(b[1])
            || !is_name_char(b[2])
            || !is_name_char(b[3])
        {
            return Err(Error::BadName);
        }
        Ok(NameSeg::new([b[0], b[1], b[2], b[3]]))
    }

    /// Decodes a NameString (root character, parent prefixes, single, dual, multi or null
    /// name path; ACPI 6.5, 20.2.2).
    pub fn name_string(&mut self) -> Result<ParsedName, Error> {
        let mut root = false;
        let mut parents = 0u8;
        if self.peek() == Some(0x5C) {
            self.pos += 1;
            root = true;
        } else {
            while self.peek() == Some(0x5E) {
                self.pos += 1;
                parents = parents.checked_add(1).ok_or(Error::BadName)?;
                if usize::from(parents) > MAX_NAME_SEGMENTS {
                    return Err(Error::BadName);
                }
            }
        }
        let mut segs = Vec::new();
        match self.peek() {
            None => return Err(Error::Truncated),
            Some(0x00) => {
                self.pos += 1;
            }
            Some(0x2E) => {
                self.pos += 1;
                segs.push(self.name_seg()?);
                segs.push(self.name_seg()?);
            }
            Some(0x2F) => {
                self.pos += 1;
                let count = usize::from(self.next_u8()?);
                if count == 0 || count > MAX_NAME_SEGMENTS {
                    return Err(Error::BadName);
                }
                for _ in 0..count {
                    segs.push(self.name_seg()?);
                }
            }
            Some(b) if is_lead_name_char(b) => segs.push(self.name_seg()?),
            Some(_) => return Err(Error::BadName),
        }
        Ok(ParsedName {
            root,
            parents,
            segs,
        })
    }
}
