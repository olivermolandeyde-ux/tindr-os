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
pub mod time;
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

/// The resolution with the most pixels that fits in `limit` (width, height).
pub fn largest_mode(
    modes: impl Iterator<Item = (u32, u32)>,
    limit: (u32, u32),
) -> Option<(u32, u32)> {
    modes
        .filter(|&(w, h)| w <= limit.0 && h <= limit.1)
        .max_by_key(|&(w, h)| u64::from(w) * u64::from(h))
}

/// Whether the mode the firmware came up in is to be left as it is: larger than the
/// usual one and not larger than `limit`. A PC's firmware starts in the screen's own
/// size, which the usual modes would shrink.
pub fn keeps_current(current: (u32, u32), usual: (u32, u32), limit: (u32, u32)) -> bool {
    let area = |m: (u32, u32)| u64::from(m.0) * u64::from(m.1);
    area(current) > area(usual) && current.0 <= limit.0 && current.1 <= limit.1
}

#[cfg(test)]
mod mode_tests {
    use super::largest_mode;

    #[test]
    fn a_large_screen_keeps_the_mode_it_started_in() {
        let keeps = |m| super::keeps_current(m, (1280, 800), (2880, 1864));
        for mode in [(1920, 1080), (2560, 1440), (2880, 1800), (1600, 900)] {
            assert!(keeps(mode), "{mode:?}");
        }
        // The usual one or smaller is replaced by the usual, and so is one too large.
        for mode in [(1280, 800), (1024, 768), (800, 600), (3840, 2160)] {
            assert!(!keeps(mode), "{mode:?}");
        }
    }

    #[test]
    fn the_largest_mode_inside_the_limit_wins() {
        let modes = [(800, 600), (3840, 2160), (2560, 1600), (1920, 1080)];
        let pick = |limit| largest_mode(modes.into_iter(), limit);
        assert_eq!(pick((2880, 1800)), Some((2560, 1600)));
        assert_eq!(pick((2560, 1440)), Some((1920, 1080)), "too tall");
        assert_eq!(pick((640, 480)), None);
    }
}
