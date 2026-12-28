// SPDX-License-Identifier: Apache-2.0
//! Boot services a loader needs: files on the boot volume, page allocation, the framebuffer and
//! `ExitBootServices`.
//!
//! These extend the invariant in `firmware.rs`: every method here may only be used before
//! [`Firmware::exit_boot_services`], which consumes the handle and clears the installed system
//! table so no later code (not even the panic handler) can call boot services again.

use crate::Firmware;
use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::Ordering;
use zelqa_efi::raw::{
    ALLOCATE_ANY_PAGES, FILE_MODE_READ, FILE_POSITION_END, FileProtocol, Handle, LOADER_DATA,
    LoadedImage, SimpleFileSystem,
};
use zelqa_efi::{Status, guid, ucs2};

/// Largest file the loader reads (the kernel image plus generous room).
pub const MAX_FILE: u64 = 256 << 20;

/// Why a file could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileError {
    NoLoadedImage,
    NoFileSystem,
    OpenVolume(Status),
    NotFound,
    PathTooLong,
    TooLarge,
    Read(Status),
    OutOfMemory,
}

/// Closes an open file on drop.
struct OpenFile(*mut FileProtocol);

impl Drop for OpenFile {
    fn drop(&mut self) {
        // SAFETY: the pointer came from a successful Open/OpenVolume and is closed exactly once.
        let _ = unsafe { ((*self.0).close)(self.0) };
    }
}

/// Linear framebuffer description from GOP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FramebufferInfo {
    pub base: u64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    /// GOP pixel format: 0 RGBX, 1 BGRX, 2 bitmask, 3 Blt only.
    pub format: u32,
    pub masks: [u32; 4],
}

/// The memory map captured by `ExitBootServices`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinalMap {
    pub map_size: usize,
    pub desc_size: usize,
    pub desc_version: u32,
}

impl Firmware {
    /// Opens a protocol on a handle.
    fn handle_protocol(&self, handle: Handle, g: &guid::Guid) -> Option<*mut c_void> {
        let mut iface: *mut c_void = ptr::null_mut();
        let s = (self.bs().handle_protocol)(handle, g, &mut iface);
        (!s.is_error() && !iface.is_null()).then_some(iface)
    }

    /// Reads `path` (e.g. `\zelqa\kernel.elf`) from the volume this image was loaded from into
    /// a fresh `EfiLoaderData` pool buffer that is never freed (it outlives boot services).
    pub fn read_boot_file(
        &self,
        image: Handle,
        path: &str,
    ) -> Result<&'static mut [u8], FileError> {
        let li = self
            .handle_protocol(image, &guid::LOADED_IMAGE_PROTOCOL)
            .ok_or(FileError::NoLoadedImage)?
            .cast::<LoadedImage>();
        // SAFETY: HandleProtocol returned the image's loaded-image protocol, valid while it runs.
        let device = unsafe { (*li).device_handle };
        let fs = self
            .handle_protocol(device, &guid::SIMPLE_FILE_SYSTEM_PROTOCOL)
            .ok_or(FileError::NoFileSystem)?
            .cast::<SimpleFileSystem>();
        let mut root: *mut FileProtocol = ptr::null_mut();
        // SAFETY: `fs` is a valid file system protocol on the boot device.
        let s = unsafe { ((*fs).open_volume)(fs, &mut root) };
        if s.is_error() || root.is_null() {
            return Err(FileError::OpenVolume(s));
        }
        let root = OpenFile(root);
        let mut name = [0u16; 128];
        // One chunk must hold the whole path (no newlines, so units == chars).
        if path.is_empty() || path.contains('\n') || path.chars().count() >= name.len() - 1 {
            return Err(FileError::PathTooLong);
        }
        ucs2::ChunkEncoder::new(path).next_chunk(&mut name);
        let mut f: *mut FileProtocol = ptr::null_mut();
        // SAFETY: `root.0` is open; `name` is NUL-terminated UCS-2.
        let s = unsafe { ((*root.0).open)(root.0, &mut f, name.as_ptr(), FILE_MODE_READ, 0) };
        if s.is_error() || f.is_null() {
            return Err(FileError::NotFound);
        }
        let f = OpenFile(f);
        let mut size = 0u64;
        // SAFETY: `f.0` is an open file; moving to the end and reading the position gives the
        // file size (UEFI 2.10, 13.5 SetPosition).
        unsafe {
            let s = ((*f.0).set_position)(f.0, FILE_POSITION_END);
            if s.is_error() {
                return Err(FileError::Read(s));
            }
            let s = ((*f.0).get_position)(f.0, &mut size);
            if s.is_error() {
                return Err(FileError::Read(s));
            }
            let s = ((*f.0).set_position)(f.0, 0);
            if s.is_error() {
                return Err(FileError::Read(s));
            }
        }
        if size > MAX_FILE {
            return Err(FileError::TooLarge);
        }
        let len = size as usize;
        let mut buf: *mut c_void = ptr::null_mut();
        let s = (self.bs().allocate_pool)(LOADER_DATA, len.max(1), &mut buf);
        if s.is_error() || buf.is_null() {
            return Err(FileError::OutOfMemory);
        }
        let mut done = 0usize;
        while done < len {
            let mut n = len - done;
            // SAFETY: `buf` has `len` bytes; we read into the unfilled tail.
            let s = unsafe { ((*f.0).read)(f.0, &mut n, buf.cast::<u8>().add(done).cast()) };
            if s.is_error() {
                return Err(FileError::Read(s));
            }
            if n == 0 {
                return Err(FileError::Read(Status::LOAD_ERROR));
            }
            done += n;
        }
        // SAFETY: the pool buffer holds `len` initialised bytes and is never freed.
        Ok(unsafe { core::slice::from_raw_parts_mut(buf.cast::<u8>(), len) })
    }

    /// Allocates `pages` 4 KiB pages of `memory_type` anywhere; returns the physical address.
    pub fn allocate_pages(&self, memory_type: u32, pages: usize) -> Result<u64, Status> {
        let mut addr = 0u64;
        let s = (self.bs().allocate_pages)(ALLOCATE_ANY_PAGES, memory_type, pages, &mut addr);
        if s.is_error() { Err(s) } else { Ok(addr) }
    }

    /// Exits boot services, capturing the final memory map into `map`.
    ///
    /// Retries when the map key goes stale between `GetMemoryMap` and `ExitBootServices`
    /// (UEFI 2.10, 7.4: only memory-map calls are allowed in between). Consumes the handle and
    /// clears the installed system table, so no boot service can be called afterwards.
    ///
    /// # Safety
    /// No copy of this `Firmware` (or any object obtained from it, such as `Console`, `Gop` or
    /// `SerialPort`) may be used after this returns `Ok`.
    pub unsafe fn exit_boot_services(
        self,
        image: Handle,
        map: &mut [u8],
    ) -> Result<FinalMap, Status> {
        let bs = self.bs();
        let mut last = Status::ABORTED;
        for _ in 0..8 {
            let (mut size, mut key, mut desc_size, mut version) = (map.len(), 0usize, 0usize, 0u32);
            let s = (bs.get_memory_map)(
                &mut size,
                map.as_mut_ptr().cast(),
                &mut key,
                &mut desc_size,
                &mut version,
            );
            if s.is_error() {
                return Err(s);
            }
            let s = (bs.exit_boot_services)(image, key);
            if !s.is_error() {
                crate::firmware::SYSTEM_TABLE.store(ptr::null_mut(), Ordering::Release);
                return Ok(FinalMap {
                    map_size: size,
                    desc_size,
                    desc_version: version,
                });
            }
            last = s;
        }
        Err(last)
    }

    /// Size the final memory map buffer should have: the current map plus room for growth.
    pub fn memory_map_capacity(&self) -> usize {
        let (mut size, mut key, mut desc_size, mut version) = (0usize, 0usize, 0usize, 0u32);
        let _ = (self.bs().get_memory_map)(
            &mut size,
            ptr::null_mut(),
            &mut key,
            &mut desc_size,
            &mut version,
        );
        size + 32 * desc_size.max(48)
    }
}

impl crate::gop::Gop {
    /// Switches to the first available resolution from `preferred`; returns it.
    pub fn set_preferred(&mut self, preferred: &[(u32, u32)]) -> Option<(u32, u32)> {
        preferred
            .iter()
            .copied()
            .find(|&(w, h)| self.set_resolution(w, h).is_ok())
    }

    /// The current mode's linear framebuffer, if it has one.
    pub fn framebuffer(&self) -> Option<FramebufferInfo> {
        // SAFETY: `gop` is valid; `mode` and `mode.info` are maintained by the firmware.
        unsafe {
            let mode = (*self.gop).mode.as_ref()?;
            let info = mode.info.as_ref()?;
            Some(FramebufferInfo {
                base: mode.frame_buffer_base,
                size: mode.frame_buffer_size as u64,
                width: info.horizontal_resolution,
                height: info.vertical_resolution,
                stride: info.pixels_per_scan_line,
                format: info.pixel_format,
                masks: info.pixel_information,
            })
        }
    }
}
