// SPDX-License-Identifier: Apache-2.0
//! Screen access through `EFI_GRAPHICS_OUTPUT_PROTOCOL` (GOP), using only `Blt` so pixel
//! formats never matter.

use core::ptr;
use zelqa_efi::Status;
use zelqa_efi::raw::{BltOperation, BltPixel, GraphicsModeInfo, GraphicsOutput};

/// Handle to the firmware's graphics output.
#[derive(Debug)]
pub struct Gop {
    pub(crate) gop: *mut GraphicsOutput,
    pub(crate) free_pool: extern "efiapi" fn(*mut core::ffi::c_void) -> Status,
}

impl Gop {
    fn mode_info(&self, mode: u32) -> Result<GraphicsModeInfo, Status> {
        let mut size = 0usize;
        let mut info: *mut GraphicsModeInfo = ptr::null_mut();
        // SAFETY: `gop` came from LocateProtocol and is valid while boot services run.
        let s = unsafe { ((*self.gop).query_mode)(self.gop, mode, &mut size, &mut info) };
        if s.is_error() || info.is_null() || size < size_of::<GraphicsModeInfo>() {
            return Err(if s.is_error() {
                s
            } else {
                Status::INVALID_PARAMETER
            });
        }
        // SAFETY: QueryMode returned a pool buffer of `size` bytes holding the mode info.
        let copy = unsafe { ptr::read_unaligned(info) };
        let _ = (self.free_pool)(info.cast());
        Ok(copy)
    }

    /// Number of modes the device offers.
    pub fn mode_count(&self) -> u32 {
        // SAFETY: `gop` is valid; `mode` is maintained by the firmware.
        unsafe { (*self.gop).mode.as_ref().map_or(0, |m| m.max_mode) }
    }

    /// The resolutions the device offers.
    pub fn resolutions(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        (0..self.mode_count())
            .filter_map(|m| self.mode_info(m).ok())
            .map(|i| (i.horizontal_resolution, i.vertical_resolution))
    }

    /// Switches to a mode with exactly `width` x `height`.
    pub fn set_resolution(&mut self, width: u32, height: u32) -> Result<(), &'static str> {
        let wanted = (0..self.mode_count()).find(|&m| {
            self.mode_info(m)
                .is_ok_and(|i| i.horizontal_resolution == width && i.vertical_resolution == height)
        });
        let mode = wanted.ok_or("GOP offers no mode with the requested resolution")?;
        // SAFETY: `gop` is valid and `mode` is a mode number the device just reported.
        let s = unsafe { ((*self.gop).set_mode)(self.gop, mode) };
        if s.is_error() {
            return Err("GOP SetMode failed");
        }
        if self.resolution() != Some((width, height)) {
            return Err("GOP reports a different resolution after SetMode");
        }
        Ok(())
    }

    /// Current resolution.
    pub fn resolution(&self) -> Option<(u32, u32)> {
        // SAFETY: `gop` is valid; `mode` and `mode.info` are maintained by the firmware.
        unsafe {
            let mode = (*self.gop).mode.as_ref()?;
            let info = mode.info.as_ref()?;
            Some((info.horizontal_resolution, info.vertical_resolution))
        }
    }

    /// Writes `row` to the screen at (0, y).
    pub fn write_row(&mut self, y: u32, row: &mut [BltPixel]) -> Result<(), Status> {
        self.blt(BltOperation::BufferToVideo, y, row)
    }

    /// Reads `row.len()` pixels from the screen at (0, y).
    pub fn read_row(&mut self, y: u32, row: &mut [BltPixel]) -> Result<(), Status> {
        self.blt(BltOperation::VideoToBltBuffer, y, row)
    }

    fn blt(&mut self, op: BltOperation, y: u32, row: &mut [BltPixel]) -> Result<(), Status> {
        let (sx, sy, dx, dy) = match op {
            BltOperation::VideoToBltBuffer => (0, y as usize, 0, 0),
            _ => (0, 0, 0, y as usize),
        };
        // SAFETY: `gop` is valid; the buffer holds exactly `row.len()` pixels for a 1-row
        // transfer, and Delta 0 means "tightly packed".
        let s = unsafe {
            ((*self.gop).blt)(
                self.gop,
                row.as_mut_ptr(),
                op,
                sx,
                sy,
                dx,
                dy,
                row.len(),
                1,
                0,
            )
        };
        if s.is_error() { Err(s) } else { Ok(()) }
    }
}
