// SPDX-License-Identifier: Apache-2.0
//! ELF64 parsing and loading for ZELQA's boot loader.
//!
//! Written from the System V ABI (gABI) ELF-64 specification and the x86-64 and AArch64 psABI
//! relocation tables. Scope: little-endian, 64-bit, position-independent executables (`ET_DYN`)
//! whose only dynamic relocations are `RELATIVE`. That is exactly what the ZELQA kernel is
//! (decision D17), so the loader never needs a fixed physical address.
//!
//! Every offset, size and address from the file is checked before use; hostile input yields an
//! [`Error`], never a panic or an out-of-bounds access (fuzzed in the tests).
#![no_std]

#[cfg(test)]
extern crate std;

use core::fmt;

/// Target machines the loader accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Machine {
    X86_64,
    Aarch64,
}

impl Machine {
    /// `e_machine` value from the gABI.
    pub const fn code(self) -> u16 {
        match self {
            Machine::X86_64 => 62,
            Machine::Aarch64 => 183,
        }
    }

    /// The `R_*_RELATIVE` relocation type for this machine (psABI).
    pub const fn relative_reloc(self) -> u32 {
        match self {
            Machine::X86_64 => 8,
            Machine::Aarch64 => 1027,
        }
    }
}

/// Why a file was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    TooShort,
    BadMagic,
    Not64Bit,
    NotLittleEndian,
    BadVersion,
    NotPositionIndependent,
    WrongMachine { found: u16 },
    BadProgramHeaderSize,
    ProgramHeadersOutOfFile,
    TooManyProgramHeaders,
    NoLoadSegments,
    SegmentOutOfFile,
    SegmentFileSizeExceedsMemSize,
    SegmentAddressOverflow,
    BadAlignment,
    SegmentsUnsortedOrOverlapping,
    WritableAndExecutable,
    ImageTooLarge,
    EntryOutsideCode,
    DynamicOutOfFile,
    AddressNotInFile,
    BadRelaEntrySize,
    BadRelaSize,
    UnsupportedRelType,
    UnsupportedRelocation { kind: u32 },
    RelocationOutOfImage,
    BufferTooSmall,
    BufferMisaligned,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::WrongMachine { found } => write!(f, "wrong machine (e_machine {found})"),
            Error::UnsupportedRelocation { kind } => {
                write!(f, "unsupported relocation type {kind}")
            }
            other => fmt::Debug::fmt(other, f),
        }
    }
}

/// Program header types and flags used here.
pub mod pt {
    pub const LOAD: u32 = 1;
    pub const DYNAMIC: u32 = 2;
    /// How large a stack the program wants, and whether it may be run.
    pub const STACK: u32 = 0x6474_e551;
    pub const FLAG_X: u32 = 1;
    pub const FLAG_W: u32 = 2;
    pub const FLAG_R: u32 = 4;
}

/// Dynamic section tags used here.
mod dt {
    pub const NULL: u64 = 0;
    pub const RELA: u64 = 7;
    pub const RELASZ: u64 = 8;
    pub const RELAENT: u64 = 9;
    pub const REL: u64 = 17;
    pub const RELR: u64 = 36;
}

const EHDR_SIZE: usize = 64;
const PHDR_SIZE: usize = 56;
const RELA_SIZE: usize = 24;
const MAX_PHDRS: usize = 64;
/// Upper bound for the loaded image span; a kernel far bigger than this is a broken file.
pub const MAX_IMAGE_BYTES: u64 = 256 << 20;
/// Page size used to round the image span.
pub const PAGE: u64 = 4096;

fn u16_at(d: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        d.get(off..off.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32_at(d: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        d.get(off..off.checked_add(4)?)?.try_into().ok()?,
    ))
}
fn u64_at(d: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(
        d.get(off..off.checked_add(8)?)?.try_into().ok()?,
    ))
}

/// One program header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub kind: u32,
    pub flags: u32,
    pub offset: u64,
    pub vaddr: u64,
    pub filesz: u64,
    pub memsz: u64,
    pub align: u64,
}

impl Segment {
    fn parse(d: &[u8]) -> Option<Self> {
        Some(Segment {
            kind: u32_at(d, 0)?,
            flags: u32_at(d, 4)?,
            offset: u64_at(d, 8)?,
            vaddr: u64_at(d, 16)?,
            filesz: u64_at(d, 32)?,
            memsz: u64_at(d, 40)?,
            align: u64_at(d, 48)?,
        })
    }

    pub fn is_load(&self) -> bool {
        self.kind == pt::LOAD
    }
}

/// A validated ELF file.
#[derive(Debug, Clone, Copy)]
pub struct Elf<'a> {
    data: &'a [u8],
    machine: Machine,
    entry: u64,
    phoff: usize,
    phnum: usize,
    /// Page-aligned start of the lowest PT_LOAD segment.
    span_start: u64,
    /// Page-aligned end of the highest PT_LOAD segment.
    span_end: u64,
}

/// One `R_*_RELATIVE` relocation: write `load_bias + addend` at virtual address `offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relocation {
    pub offset: u64,
    pub addend: u64,
}

impl<'a> Elf<'a> {
    /// Parses and validates `data` as a position-independent executable for `machine`.
    pub fn parse(data: &'a [u8], machine: Machine) -> Result<Self, Error> {
        if data.len() < EHDR_SIZE {
            return Err(Error::TooShort);
        }
        if data[0..4] != [0x7F, b'E', b'L', b'F'] {
            return Err(Error::BadMagic);
        }
        if data[4] != 2 {
            return Err(Error::Not64Bit);
        }
        if data[5] != 1 {
            return Err(Error::NotLittleEndian);
        }
        let e_version = u32_at(data, 20).ok_or(Error::TooShort)?;
        if data[6] != 1 || e_version != 1 {
            return Err(Error::BadVersion);
        }
        if u16_at(data, 16) != Some(3) {
            return Err(Error::NotPositionIndependent);
        }
        let found = u16_at(data, 18).ok_or(Error::TooShort)?;
        if found != machine.code() {
            return Err(Error::WrongMachine { found });
        }
        let entry = u64_at(data, 24).ok_or(Error::TooShort)?;
        let phoff = u64_at(data, 32).ok_or(Error::TooShort)?;
        if u16_at(data, 54) != Some(PHDR_SIZE as u16) {
            return Err(Error::BadProgramHeaderSize);
        }
        let phnum = usize::from(u16_at(data, 56).ok_or(Error::TooShort)?);
        if phnum > MAX_PHDRS {
            return Err(Error::TooManyProgramHeaders);
        }
        let phoff = usize::try_from(phoff).map_err(|_| Error::ProgramHeadersOutOfFile)?;
        let ph_end = phnum
            .checked_mul(PHDR_SIZE)
            .and_then(|n| n.checked_add(phoff))
            .ok_or(Error::ProgramHeadersOutOfFile)?;
        if ph_end > data.len() {
            return Err(Error::ProgramHeadersOutOfFile);
        }
        let mut elf = Elf {
            data,
            machine,
            entry,
            phoff,
            phnum,
            span_start: 0,
            span_end: 0,
        };
        elf.validate_segments()?;
        Ok(elf)
    }

    fn validate_segments(&mut self) -> Result<(), Error> {
        let mut prev_end: Option<u64> = None;
        let mut start = None;
        let mut entry_ok = false;
        for s in self.segments() {
            if s.kind != pt::LOAD && s.kind != pt::DYNAMIC {
                continue;
            }
            let file_end = s
                .offset
                .checked_add(s.filesz)
                .ok_or(Error::SegmentOutOfFile)?;
            if file_end > self.data.len() as u64 {
                return Err(if s.is_load() {
                    Error::SegmentOutOfFile
                } else {
                    Error::DynamicOutOfFile
                });
            }
            if !s.is_load() {
                continue;
            }
            if s.filesz > s.memsz {
                return Err(Error::SegmentFileSizeExceedsMemSize);
            }
            if s.align > 1
                && (!s.align.is_power_of_two() || s.vaddr % s.align != s.offset % s.align)
            {
                return Err(Error::BadAlignment);
            }
            if s.flags & pt::FLAG_W != 0 && s.flags & pt::FLAG_X != 0 {
                return Err(Error::WritableAndExecutable);
            }
            let end = s
                .vaddr
                .checked_add(s.memsz)
                .ok_or(Error::SegmentAddressOverflow)?;
            if let Some(p) = prev_end
                && s.vaddr < p
            {
                return Err(Error::SegmentsUnsortedOrOverlapping);
            }
            prev_end = Some(end);
            start.get_or_insert(s.vaddr);
            if s.flags & pt::FLAG_X != 0 && s.vaddr <= self.entry && self.entry < end {
                entry_ok = true;
            }
        }
        let (Some(start), Some(end)) = (start, prev_end) else {
            return Err(Error::NoLoadSegments);
        };
        let span_start = start & !(PAGE - 1);
        let span_end = end
            .checked_add(PAGE - 1)
            .ok_or(Error::SegmentAddressOverflow)?
            & !(PAGE - 1);
        if span_end - span_start > MAX_IMAGE_BYTES {
            return Err(Error::ImageTooLarge);
        }
        if !entry_ok {
            return Err(Error::EntryOutsideCode);
        }
        self.span_start = span_start;
        self.span_end = span_end;
        Ok(())
    }

    pub fn machine(&self) -> Machine {
        self.machine
    }

    /// Entry point as a link-time virtual address.
    pub fn entry(&self) -> u64 {
        self.entry
    }

    /// Bytes of memory the loaded image needs (page multiple).
    pub fn image_size(&self) -> u64 {
        self.span_end - self.span_start
    }

    /// Link-time virtual address of the first byte of the image span.
    pub fn image_base(&self) -> u64 {
        self.span_start
    }

    /// All program headers in file order.
    pub fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        (0..self.phnum).filter_map(move |i| {
            let off = self.phoff + i * PHDR_SIZE;
            Segment::parse(self.data.get(off..off + PHDR_SIZE)?)
        })
    }

    /// Maps a link-time virtual address to a file offset through the PT_LOAD segments.
    fn file_offset(&self, vaddr: u64, len: u64) -> Result<usize, Error> {
        for s in self.segments().filter(Segment::is_load) {
            let Some(rel) = vaddr.checked_sub(s.vaddr) else {
                continue;
            };
            if rel.checked_add(len).is_some_and(|e| e <= s.filesz) {
                return usize::try_from(s.offset + rel).map_err(|_| Error::AddressNotInFile);
            }
        }
        Err(Error::AddressNotInFile)
    }

    /// The RELA table (file offset and entry count) from the dynamic section, if any.
    fn rela_table(&self) -> Result<Option<(usize, usize)>, Error> {
        let Some(dynamic) = self.segments().find(|s| s.kind == pt::DYNAMIC) else {
            return Ok(None);
        };
        // Bounds were checked in validate_segments.
        let base = dynamic.offset as usize;
        let count = dynamic.filesz as usize / 16;
        let (mut rela, mut relasz, mut relaent) = (None, None, None);
        for i in 0..count {
            let tag = u64_at(self.data, base + i * 16).ok_or(Error::DynamicOutOfFile)?;
            let val = u64_at(self.data, base + i * 16 + 8).ok_or(Error::DynamicOutOfFile)?;
            match tag {
                dt::NULL => break,
                dt::RELA => rela = Some(val),
                dt::RELASZ => relasz = Some(val),
                dt::RELAENT => relaent = Some(val),
                dt::REL | dt::RELR => return Err(Error::UnsupportedRelType),
                _ => {}
            }
        }
        match (rela, relasz) {
            (None, None) => Ok(None),
            (Some(addr), Some(size)) => {
                if relaent.unwrap_or(RELA_SIZE as u64) != RELA_SIZE as u64 {
                    return Err(Error::BadRelaEntrySize);
                }
                if !size.is_multiple_of(RELA_SIZE as u64) {
                    return Err(Error::BadRelaSize);
                }
                let off = self.file_offset(addr, size)?;
                Ok(Some((off, size as usize / RELA_SIZE)))
            }
            _ => Err(Error::BadRelaSize),
        }
    }

    /// Every dynamic relocation, validated: only `RELATIVE` (and `NONE`) are allowed, and each
    /// target must lie inside the image.
    pub fn relocations(&self) -> Result<impl Iterator<Item = Relocation> + '_, Error> {
        self.relocations_from_table(self.rela_table()?)
    }

    /// Like [`relocations`], but `data` is a loaded PT_LOAD span (the image in
    /// memory), not the original ELF file. `load_bias` is
    /// `load_base.wrapping_sub(image_base())`. `DT_RELA` may still be a link-time
    /// address, or already relocated by a prior [`Elf::load_into`].
    pub fn relocations_in_memory(
        &self,
        load_bias: u64,
    ) -> Result<impl Iterator<Item = Relocation> + '_, Error> {
        self.relocations_from_table(self.rela_table_in_memory(load_bias)?)
    }

    fn relocations_from_table(
        &self,
        table: Option<(usize, usize)>,
    ) -> Result<impl Iterator<Item = Relocation> + '_, Error> {
        let (off, n) = table.unwrap_or((0, 0));
        // Validate everything first so the iterator below cannot fail.
        for i in 0..n {
            let e = off + i * RELA_SIZE;
            let info = u64_at(self.data, e + 8).ok_or(Error::AddressNotInFile)?;
            let kind = info as u32;
            if kind == 0 {
                continue;
            }
            if kind != self.machine.relative_reloc() {
                return Err(Error::UnsupportedRelocation { kind });
            }
            let target = u64_at(self.data, e).ok_or(Error::AddressNotInFile)?;
            if target < self.span_start || target.checked_add(8).is_none_or(|t| t > self.span_end) {
                return Err(Error::RelocationOutOfImage);
            }
        }
        Ok((0..n).filter_map(move |i| {
            let e = off + i * RELA_SIZE;
            let info = u64_at(self.data, e + 8)?;
            (info as u32 != 0).then(|| Relocation {
                offset: u64_at(self.data, e).unwrap_or(0),
                addend: u64_at(self.data, e + 16).unwrap_or(0),
            })
        }))
    }

    /// Maps a link-time virtual address to a byte offset in a *loaded* image
    /// (the PT_LOAD span, whose first byte is `image_base()`).
    fn memory_offset(&self, vaddr: u64, len: u64) -> Result<usize, Error> {
        let Some(rel) = vaddr.checked_sub(self.span_start) else {
            return Err(Error::AddressNotInFile);
        };
        let span = self.span_end - self.span_start;
        if rel.checked_add(len).is_none_or(|e| e > span) {
            return Err(Error::AddressNotInFile);
        }
        for s in self.segments().filter(Segment::is_load) {
            if vaddr >= s.vaddr
                && vaddr
                    .checked_add(len)
                    .is_some_and(|e| e <= s.vaddr + s.filesz)
            {
                return usize::try_from(rel).map_err(|_| Error::AddressNotInFile);
            }
        }
        Err(Error::AddressNotInFile)
    }

    /// Interprets a DYNAMIC pointer as a link-time virtual address. The value may
    /// still be the link-time address, or `load_bias + link-time` after a prior load.
    fn as_link_vaddr(&self, val: u64, load_bias: u64) -> Option<u64> {
        if val >= self.span_start && val < self.span_end {
            return Some(val);
        }
        let link = val.wrapping_sub(load_bias);
        if link >= self.span_start && link < self.span_end {
            return Some(link);
        }
        None
    }

    /// The RELA table in a loaded image (byte offset and entry count).
    fn rela_table_in_memory(&self, load_bias: u64) -> Result<Option<(usize, usize)>, Error> {
        let Some(dynamic) = self.segments().find(|s| s.kind == pt::DYNAMIC) else {
            return Ok(None);
        };
        let base = self.memory_offset(dynamic.vaddr, dynamic.filesz)?;
        let count = dynamic.filesz as usize / 16;
        let (mut rela, mut relasz, mut relaent) = (None, None, None);
        for i in 0..count {
            let tag = u64_at(self.data, base + i * 16).ok_or(Error::DynamicOutOfFile)?;
            let val = u64_at(self.data, base + i * 16 + 8).ok_or(Error::DynamicOutOfFile)?;
            match tag {
                dt::NULL => break,
                dt::RELA => rela = Some(val),
                dt::RELASZ => relasz = Some(val),
                dt::RELAENT => relaent = Some(val),
                dt::REL | dt::RELR => return Err(Error::UnsupportedRelType),
                _ => {}
            }
        }
        match (rela, relasz) {
            (None, None) => Ok(None),
            (Some(addr), Some(size)) => {
                if relaent.unwrap_or(RELA_SIZE as u64) != RELA_SIZE as u64 {
                    return Err(Error::BadRelaEntrySize);
                }
                if !size.is_multiple_of(RELA_SIZE as u64) {
                    return Err(Error::BadRelaSize);
                }
                let link = self
                    .as_link_vaddr(addr, load_bias)
                    .ok_or(Error::AddressNotInFile)?;
                let off = self.memory_offset(link, size)?;
                Ok(Some((off, size as usize / RELA_SIZE)))
            }
            _ => Err(Error::BadRelaSize),
        }
    }

    /// Loads the image into `buf`, which will live at physical/virtual address `buf_addr`:
    /// copies file bytes, zeroes the rest (`.bss`), applies relocations, and returns the
    /// relocated entry point. `buf` must be at least [`Elf::image_size`] bytes and `buf_addr`
    /// page aligned.
    pub fn load_into(&self, buf: &mut [u8], buf_addr: u64) -> Result<LoadedImage, Error> {
        if (buf.len() as u64) < self.image_size() {
            return Err(Error::BufferTooSmall);
        }
        if !buf_addr.is_multiple_of(PAGE) {
            return Err(Error::BufferMisaligned);
        }
        let relocs = self.relocations()?;
        let size = self.image_size() as usize;
        buf[..size].fill(0);
        for s in self.segments().filter(Segment::is_load) {
            let dst = (s.vaddr - self.span_start) as usize;
            let src = s.offset as usize;
            let n = s.filesz as usize;
            buf[dst..dst + n].copy_from_slice(&self.data[src..src + n]);
        }
        // Address the image's link-time vaddr 0 ends up at (wrapping: the bias may be "negative").
        let bias = buf_addr.wrapping_sub(self.span_start);
        let mut count = 0;
        for r in relocs {
            let at = (r.offset - self.span_start) as usize;
            buf[at..at + 8].copy_from_slice(&bias.wrapping_add(r.addend).to_le_bytes());
            count += 1;
        }
        Ok(LoadedImage {
            entry: bias.wrapping_add(self.entry),
            base: buf_addr,
            size: self.image_size(),
            relocations: count,
        })
    }
}

/// Result of [`Elf::load_into`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadedImage {
    /// Relocated entry point address.
    pub entry: u64,
    /// Address of the image span.
    pub base: u64,
    /// Size of the image span in bytes.
    pub size: u64,
    /// Number of relocations applied.
    pub relocations: usize,
}

#[cfg(test)]
mod tests;
