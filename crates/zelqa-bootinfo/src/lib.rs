// SPDX-License-Identifier: Apache-2.0
//! `BootInfo`: everything `zelqa-boot` hands to the kernel.
//!
//! One `#[repr(C)]` definition shared by loader and kernel. Only fixed-size integer fields, so
//! the layout is identical on x86-64 and AArch64 and can be checked on the host. The kernel
//! validates the header (magic, version, size) before trusting anything else.
//!
//! All addresses are physical. At hand-off the firmware's identity mapping is still active, so
//! physical == virtual until the kernel installs its own page tables (M2).
#![no_std]

/// "ZELQABI1" in little-endian byte order.
pub const MAGIC: u64 = u64::from_le_bytes(*b"ZELQABI1");
/// Bumped on every incompatible layout change.
pub const VERSION: u32 = 2;

/// A physical address range.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Range {
    pub base: u64,
    pub size: u64,
}

impl Range {
    pub const EMPTY: Range = Range { base: 0, size: 0 };

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    pub fn end(&self) -> Option<u64> {
        self.base.checked_add(self.size)
    }

    pub fn contains(&self, other: &Range) -> bool {
        match (self.end(), other.end()) {
            (Some(e), Some(oe)) => other.base >= self.base && oe <= e,
            _ => false,
        }
    }
}

/// The final UEFI memory map, captured by `ExitBootServices`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemoryMap {
    /// Buffer holding the descriptors.
    pub buffer: Range,
    /// Bytes of the buffer that hold valid descriptors.
    pub map_size: u64,
    /// Stride between descriptors (may exceed the descriptor struct size).
    pub desc_size: u64,
    pub desc_version: u32,
    pub _reserved: u32,
}

/// Pixel layouts the kernel can draw into.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PixelFormat {
    /// No framebuffer (headless or Blt-only firmware): the kernel logs to serial only.
    #[default]
    None = 0,
    /// 32 bits per pixel, bytes in memory: R, G, B, reserved.
    Rgbx = 1,
    /// 32 bits per pixel, bytes in memory: B, G, R, reserved.
    Bgrx = 2,
    /// 32 bits per pixel, channel positions given by masks.
    Bitmask = 3,
}

/// A linear framebuffer.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Framebuffer {
    pub memory: Range,
    pub width: u32,
    pub height: u32,
    /// Pixels per scan line (>= width).
    pub stride: u32,
    pub format: PixelFormat,
    /// Red, green, blue, reserved masks (only meaningful for `Bitmask`).
    pub masks: [u32; 4],
}

impl Framebuffer {
    pub const BYTES_PER_PIXEL: u64 = 4;

    /// Checks that the geometry is self-consistent and fits in the memory range.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.format == PixelFormat::None {
            return Ok(());
        }
        if self.width == 0 || self.height == 0 {
            return Err("framebuffer has zero size");
        }
        if self.stride < self.width {
            return Err("framebuffer stride is smaller than its width");
        }
        let need = u64::from(self.stride)
            .checked_mul(u64::from(self.height))
            .and_then(|p| p.checked_mul(Self::BYTES_PER_PIXEL))
            .ok_or("framebuffer size overflows")?;
        if need > self.memory.size || self.memory.end().is_none() {
            return Err("framebuffer memory is smaller than its geometry");
        }
        if self.format == PixelFormat::Bitmask {
            let [r, g, b, _] = self.masks;
            if r == 0 || g == 0 || b == 0 || r & g != 0 || r & b != 0 || g & b != 0 {
                return Err("framebuffer colour masks are invalid");
            }
        }
        Ok(())
    }
}

/// The hand-off record. Created by the loader in memory it allocated as loader data.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootInfo {
    pub magic: u64,
    pub version: u32,
    /// `size_of::<BootInfo>()` as the loader saw it.
    pub size: u32,
    pub memory_map: MemoryMap,
    pub framebuffer: Framebuffer,
    /// ACPI RSDP (revision >= 2 preferred), or 0.
    pub acpi_rsdp: u64,
    /// Flattened device tree blob, or 0.
    pub device_tree: u64,
    /// UEFI runtime services table (identity mapped; used for power-off and the clock).
    pub uefi_runtime_services: u64,
    /// UEFI system table (only runtime-valid fields may be used after hand-off).
    pub uefi_system_table: u64,
    /// Where the kernel image was loaded.
    pub kernel_image: Range,
    /// UTF-8 command line (not NUL terminated).
    pub cmdline: Range,
    /// Loader timestamp counter value at entry and just before the jump (arch counter ticks).
    pub loader_start_ticks: u64,
    pub loader_end_ticks: u64,
    /// Frequency of the counter above in Hz, 0 if unknown.
    pub ticks_per_second: u64,
    /// Seconds since 1970 on the machine's own clock, in its local time; 0 if unknown.
    pub wall_seconds: u64,
}

/// Why a `BootInfo` header was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderError {
    BadMagic,
    WrongVersion(u32),
    WrongSize(u32),
}

impl BootInfo {
    /// A zeroed record with a valid header, for the loader to fill in.
    pub const fn new() -> Self {
        BootInfo {
            magic: MAGIC,
            version: VERSION,
            size: core::mem::size_of::<BootInfo>() as u32,
            memory_map: MemoryMap {
                buffer: Range::EMPTY,
                map_size: 0,
                desc_size: 0,
                desc_version: 0,
                _reserved: 0,
            },
            framebuffer: Framebuffer {
                memory: Range::EMPTY,
                width: 0,
                height: 0,
                stride: 0,
                format: PixelFormat::None,
                masks: [0; 4],
            },
            acpi_rsdp: 0,
            device_tree: 0,
            uefi_runtime_services: 0,
            uefi_system_table: 0,
            kernel_image: Range::EMPTY,
            cmdline: Range::EMPTY,
            loader_start_ticks: 0,
            loader_end_ticks: 0,
            ticks_per_second: 0,
            wall_seconds: 0,
        }
    }

    /// Checks the header: the first thing the kernel does with the pointer it is given.
    pub fn check_header(&self) -> Result<(), HeaderError> {
        if self.magic != MAGIC {
            return Err(HeaderError::BadMagic);
        }
        if self.version != VERSION {
            return Err(HeaderError::WrongVersion(self.version));
        }
        if self.size as usize != core::mem::size_of::<BootInfo>() {
            return Err(HeaderError::WrongSize(self.size));
        }
        Ok(())
    }
}

impl Default for BootInfo {
    fn default() -> Self {
        Self::new()
    }
}

/// Command-line helpers: `key=value` words separated by spaces.
pub mod cmdline {
    /// Value of `key=` in `line`, if present (the last occurrence wins).
    pub fn value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
        line.split_ascii_whitespace()
            .rev()
            .filter_map(|w| w.split_once('='))
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
            .next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    /// The layout is part of the loader/kernel contract: pin it so a change is deliberate
    /// (and comes with a VERSION bump).
    #[test]
    fn layout_is_pinned() {
        assert_eq!(size_of::<Range>(), 16);
        assert_eq!(size_of::<MemoryMap>(), 40);
        assert_eq!(size_of::<Framebuffer>(), 48);
        assert_eq!(offset_of!(BootInfo, memory_map), 16);
        assert_eq!(offset_of!(BootInfo, framebuffer), 56);
        assert_eq!(offset_of!(BootInfo, acpi_rsdp), 104);
        assert_eq!(offset_of!(BootInfo, kernel_image), 136);
        assert_eq!(offset_of!(BootInfo, cmdline), 152);
        assert_eq!(offset_of!(BootInfo, ticks_per_second), 184);
        assert_eq!(size_of::<BootInfo>(), 200);
        assert_eq!(&MAGIC.to_le_bytes(), b"ZELQABI1");
    }

    #[test]
    fn header_check() {
        let mut b = BootInfo::new();
        assert_eq!(b.check_header(), Ok(()));
        b.version = VERSION + 1;
        assert_eq!(
            b.check_header(),
            Err(HeaderError::WrongVersion(VERSION + 1))
        );
        b = BootInfo::new();
        b.size = 191;
        assert_eq!(b.check_header(), Err(HeaderError::WrongSize(191)));
        b = BootInfo::new();
        b.magic ^= 1;
        assert_eq!(b.check_header(), Err(HeaderError::BadMagic));
    }

    #[test]
    fn framebuffer_validation() {
        let mut fb = Framebuffer {
            memory: Range {
                base: 0x8000_0000,
                size: 1280 * 800 * 4,
            },
            width: 1280,
            height: 800,
            stride: 1280,
            format: PixelFormat::Bgrx,
            masks: [0; 4],
        };
        assert_eq!(fb.validate(), Ok(()));
        fb.stride = 1279;
        assert!(fb.validate().is_err());
        fb.stride = 1344;
        assert!(
            fb.validate()
                .unwrap_err()
                .contains("smaller than its geometry")
        );
        fb.stride = 1280;
        fb.format = PixelFormat::Bitmask;
        fb.masks = [0xFF0000, 0xFF00, 0xFF, 0];
        assert_eq!(fb.validate(), Ok(()));
        fb.masks = [0xFF0000, 0xFF0000, 0xFF, 0];
        assert!(fb.validate().is_err());
        fb.width = 0;
        assert!(fb.validate().is_err());
        assert_eq!(Framebuffer::default().validate(), Ok(()));
        let huge = Framebuffer {
            memory: Range {
                base: u64::MAX - 10,
                size: 100,
            },
            width: 1,
            height: 1,
            stride: 1,
            format: PixelFormat::Rgbx,
            masks: [0; 4],
        };
        assert!(huge.validate().is_err());
    }

    #[test]
    fn ranges() {
        let r = Range {
            base: 0x1000,
            size: 0x2000,
        };
        assert!(r.contains(&Range {
            base: 0x1000,
            size: 0x2000
        }));
        assert!(!r.contains(&Range {
            base: 0x2000,
            size: 0x2000
        }));
        assert!(!r.contains(&Range {
            base: u64::MAX,
            size: 2
        }));
    }

    #[test]
    fn cmdline_values() {
        assert_eq!(
            cmdline::value("test=panic log=serial", "test"),
            Some("panic")
        );
        assert_eq!(cmdline::value("  test=a test=b ", "test"), Some("b"));
        assert_eq!(cmdline::value("testx=1 test", "test"), None);
        assert_eq!(cmdline::value("", "test"), None);
        assert_eq!(cmdline::value("motd=blåbær", "motd"), Some("blåbær"));
    }
}
