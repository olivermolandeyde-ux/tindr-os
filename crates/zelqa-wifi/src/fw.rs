// SPDX-License-Identifier: Apache-2.0
//! Reading an Intel `.ucode` file: a header and then pieces, each with its kind and
//! length. Only what starting the card needs is kept. The file comes from outside, so
//! every length is checked.

/// The pieces of one kind there can be: the files have some seventy.
pub const MOST_SECTIONS: usize = 128;

const HEADER: usize = 88;
const MAGIC: u32 = 0x0a4c_5749;
const SECTION: u32 = 19;
const PAGING: u32 = 32;
const IMAGE_LOADER: u32 = 52;
const CALIBRATION: u32 = 22;
const RADIO: u32 = 23;
const UPPER_ERRORS: u32 = 54;
const LOWER_ERRORS: u32 = 55;
const EXTRA_DATA: u32 = 74;
/// Section "addresses" that only say where one processor's sections end.
const PROCESSOR_END: u32 = 0xffff_cccc;
const PAGING_END: u32 = 0xaaaa_bbbb;

/// Which processor a section is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Lower,
    Upper,
    Paged,
}

#[derive(Debug, Clone, Copy)]
pub struct Section<'a> {
    pub part: Part,
    pub data: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NotFirmware,
    /// A piece says it is longer than what is left.
    CutOff,
    TooMany,
    /// There is no image loader, or no section for a processor.
    Incomplete,
}

#[derive(Debug, Clone)]
pub struct Firmware<'a> {
    /// The small program the card runs first, which fetches the rest.
    pub loader: &'a [u8],
    /// Memory the card is to have for itself, in bytes.
    pub paging: u32,
    /// How the radio is built, and the calibrations it is to run.
    pub radio: u32,
    pub calibration: (u32, u32),
    /// Where in the card each processor writes what went wrong, the lower one first:
    /// known before the firmware has said that it runs. 0 when the file does not say.
    pub errors: (u32, u32),
    /// The data the firmware asks for once it runs. Cards of this family take the copy
    /// inside the firmware file, not the loose `.pnvm` file beside it.
    pub extra: &'a [u8],
    sections: [Section<'a>; MOST_SECTIONS],
    count: usize,
}

impl<'a> Firmware<'a> {
    pub fn sections(&self) -> &[Section<'a>] {
        &self.sections[..self.count]
    }
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
}

pub fn parse(file: &[u8]) -> Result<Firmware<'_>, Error> {
    if file.len() < HEADER || word(file, 0) != Some(0) || word(file, 4) != Some(MAGIC) {
        return Err(Error::NotFirmware);
    }
    let empty = Section {
        part: Part::Lower,
        data: &[],
    };
    let mut found = Firmware {
        loader: &[],
        paging: 0,
        radio: 0,
        calibration: (0, 0),
        errors: (0, 0),
        extra: &[],
        sections: [empty; MOST_SECTIONS],
        count: 0,
    };
    let mut part = Part::Lower;
    let mut at = HEADER;
    while at < file.len() {
        let (Some(kind), Some(length)) = (word(file, at), word(file, at + 4)) else {
            return Err(Error::CutOff);
        };
        let from = at + 8;
        let end = from.checked_add(length as usize).ok_or(Error::CutOff)?;
        let data = file.get(from..end).ok_or(Error::CutOff)?;
        match kind {
            SECTION => {
                let address = word(data, 0).ok_or(Error::CutOff)?;
                match address {
                    PROCESSOR_END => part = Part::Upper,
                    PAGING_END => part = Part::Paged,
                    _ => {
                        let slot = found.sections.get_mut(found.count).ok_or(Error::TooMany)?;
                        *slot = Section {
                            part,
                            data: &data[4..],
                        };
                        found.count += 1;
                    }
                }
            }
            // The two highest bits are about the processor's cache.
            LOWER_ERRORS => found.errors.0 = word(data, 0).ok_or(Error::CutOff)? & 0x3fff_ffff,
            UPPER_ERRORS => found.errors.1 = word(data, 0).ok_or(Error::CutOff)? & 0x3fff_ffff,
            PAGING => found.paging = word(data, 0).ok_or(Error::CutOff)?,
            IMAGE_LOADER => found.loader = data,
            EXTRA_DATA if found.extra.is_empty() => found.extra = data,
            RADIO => found.radio = word(data, 0).ok_or(Error::CutOff)?,
            // One for each kind of firmware; the first kind is the one that runs.
            CALIBRATION if word(data, 0) == Some(0) => {
                let flow = word(data, 4).ok_or(Error::CutOff)?;
                found.calibration = (flow, word(data, 8).ok_or(Error::CutOff)?);
            }
            _ => {}
        }
        // Pieces are padded to a multiple of four.
        at = end.checked_add(3).ok_or(Error::CutOff)? & !3;
    }
    let has = |wanted| found.sections().iter().any(|s| s.part == wanted);
    if found.loader.is_empty() || !has(Part::Lower) || !has(Part::Upper) {
        return Err(Error::Incomplete);
    }
    Ok(found)
}
