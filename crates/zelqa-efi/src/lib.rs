// SPDX-License-Identifier: Apache-2.0
//! ZELQA's own minimal UEFI layer.
//!
//! Written from the UEFI 2.10 and ACPI 6.5 specifications. The crate is split in two:
//! - pure, safe logic (`crc32`, `ucs2`, `memmap`, `rsdp`, `guid`) that is unit tested and
//!   randomly fuzzed on the host, and
//! - raw `#[repr(C)]` firmware table layouts (`raw`) used by UEFI applications.
#![no_std]

pub mod crc32;
pub mod guid;
pub mod memmap;
pub mod pattern;
pub mod raw;
pub mod rsdp;
pub mod ucs2;

/// A UEFI status code (`EFI_STATUS`).
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Status(pub usize);

impl Status {
    /// High bit marks errors.
    pub const ERROR_BIT: usize = 1 << (usize::BITS - 1);
    pub const SUCCESS: Status = Status(0);
    pub const LOAD_ERROR: Status = Status(Self::ERROR_BIT | 1);
    pub const INVALID_PARAMETER: Status = Status(Self::ERROR_BIT | 2);
    pub const UNSUPPORTED: Status = Status(Self::ERROR_BIT | 3);
    pub const BUFFER_TOO_SMALL: Status = Status(Self::ERROR_BIT | 5);
    pub const ABORTED: Status = Status(Self::ERROR_BIT | 21);

    /// True when the status is an error code.
    pub const fn is_error(self) -> bool {
        self.0 & Self::ERROR_BIT != 0
    }
}

#[cfg(test)]
mod tests {
    use super::Status;

    #[test]
    fn error_bit() {
        assert!(!Status::SUCCESS.is_error());
        assert!(Status::BUFFER_TOO_SMALL.is_error());
        assert_eq!(Status::BUFFER_TOO_SMALL.0 & !Status::ERROR_BIT, 5);
    }
}
