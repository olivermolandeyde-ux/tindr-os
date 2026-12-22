// SPDX-License-Identifier: Apache-2.0
//! Raw firmware table layouts from the UEFI 2.10 specification.
//!
//! Only the members ZELQA calls are typed; the rest are kept as opaque pointer-sized slots so
//! the offsets stay exact. Nothing here dereferences anything: callers own all `unsafe`.

use crate::Status;
use crate::guid::Guid;
use core::ffi::c_void;

pub type Handle = *mut c_void;
type Slot = usize;

/// `EFI_SYSTEM_TABLE` signature ("IBI SYST").
pub const SYSTEM_TABLE_SIGNATURE: u64 = 0x5453_5953_2049_4249;
/// `EFI_BOOT_SERVICES` signature ("BOOTSERV").
pub const BOOT_SERVICES_SIGNATURE: u64 = 0x5652_4553_544f_4f42;
/// `EFI_RUNTIME_SERVICES` signature ("RUNTSERV").
pub const RUNTIME_SERVICES_SIGNATURE: u64 = 0x5652_4553_544e_5552;

/// Byte offset of `crc32` inside [`TableHeader`].
pub const TABLE_HEADER_CRC_OFFSET: usize = 16;

#[repr(C)]
#[derive(Debug)]
pub struct TableHeader {
    pub signature: u64,
    pub revision: u32,
    pub header_size: u32,
    pub crc32: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Debug)]
pub struct SystemTable {
    pub hdr: TableHeader,
    pub firmware_vendor: *const u16,
    pub firmware_revision: u32,
    pub console_in_handle: Handle,
    pub con_in: *mut c_void,
    pub console_out_handle: Handle,
    pub con_out: *mut SimpleTextOutput,
    pub standard_error_handle: Handle,
    pub std_err: *mut SimpleTextOutput,
    pub runtime_services: *mut RuntimeServices,
    pub boot_services: *mut BootServices,
    pub number_of_table_entries: usize,
    pub configuration_table: *const ConfigurationTable,
}

#[repr(C)]
#[derive(Debug)]
pub struct ConfigurationTable {
    pub vendor_guid: Guid,
    pub vendor_table: *const c_void,
}

#[repr(C)]
#[derive(Debug)]
pub struct SimpleTextOutput {
    pub reset: extern "efiapi" fn(this: *mut SimpleTextOutput, extended: bool) -> Status,
    pub output_string: extern "efiapi" fn(this: *mut SimpleTextOutput, s: *const u16) -> Status,
    pub test_string: Slot,
    pub query_mode: Slot,
    pub set_mode: Slot,
    pub set_attribute: Slot,
    pub clear_screen: Slot,
    pub set_cursor_position: Slot,
    pub enable_cursor: Slot,
    pub mode: *mut c_void,
}

#[repr(C)]
#[derive(Debug)]
pub struct BootServices {
    pub hdr: TableHeader,
    pub raise_tpl: Slot,
    pub restore_tpl: Slot,
    pub allocate_pages: extern "efiapi" fn(
        alloc_type: u32,
        memory_type: u32,
        pages: usize,
        memory: *mut u64,
    ) -> Status,
    pub free_pages: Slot,
    pub get_memory_map: extern "efiapi" fn(
        map_size: *mut usize,
        map: *mut c_void,
        map_key: *mut usize,
        desc_size: *mut usize,
        desc_version: *mut u32,
    ) -> Status,
    pub allocate_pool:
        extern "efiapi" fn(pool_type: u32, size: usize, buffer: *mut *mut c_void) -> Status,
    pub free_pool: extern "efiapi" fn(buffer: *mut c_void) -> Status,
    pub create_event: Slot,
    pub set_timer: Slot,
    pub wait_for_event: Slot,
    pub signal_event: Slot,
    pub close_event: Slot,
    pub check_event: Slot,
    pub install_protocol_interface: Slot,
    pub reinstall_protocol_interface: Slot,
    pub uninstall_protocol_interface: Slot,
    pub handle_protocol: extern "efiapi" fn(
        handle: Handle,
        protocol: *const Guid,
        interface: *mut *mut c_void,
    ) -> Status,
    pub reserved: Slot,
    pub register_protocol_notify: Slot,
    pub locate_handle: Slot,
    pub locate_device_path: Slot,
    pub install_configuration_table: Slot,
    pub load_image: Slot,
    pub start_image: Slot,
    pub exit: Slot,
    pub unload_image: Slot,
    pub exit_boot_services: extern "efiapi" fn(image: Handle, map_key: usize) -> Status,
    pub get_next_monotonic_count: Slot,
    pub stall: extern "efiapi" fn(microseconds: usize) -> Status,
    pub set_watchdog_timer:
        extern "efiapi" fn(timeout: usize, code: u64, data_size: usize, data: *const u16) -> Status,
    pub connect_controller: Slot,
    pub disconnect_controller: Slot,
    pub open_protocol: Slot,
    pub close_protocol: Slot,
    pub open_protocol_information: Slot,
    pub protocols_per_handle: Slot,
    pub locate_handle_buffer: Slot,
    pub locate_protocol: extern "efiapi" fn(
        protocol: *const Guid,
        registration: *mut c_void,
        interface: *mut *mut c_void,
    ) -> Status,
    pub install_multiple_protocol_interfaces: Slot,
    pub uninstall_multiple_protocol_interfaces: Slot,
    pub calculate_crc32:
        extern "efiapi" fn(data: *const c_void, size: usize, crc: *mut u32) -> Status,
    pub copy_mem: Slot,
    pub set_mem: Slot,
    pub create_event_ex: Slot,
}

/// `EFI_RESET_TYPE`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetType {
    Cold = 0,
    Warm = 1,
    Shutdown = 2,
}

#[repr(C)]
#[derive(Debug)]
pub struct RuntimeServices {
    pub hdr: TableHeader,
    pub get_time:
        extern "efiapi" fn(time: *mut crate::time::Time, capabilities: *mut c_void) -> Status,
    pub set_time: Slot,
    pub get_wakeup_time: Slot,
    pub set_wakeup_time: Slot,
    pub set_virtual_address_map: Slot,
    pub convert_pointer: Slot,
    pub get_variable: Slot,
    pub get_next_variable_name: Slot,
    pub set_variable: Slot,
    pub get_next_high_monotonic_count: Slot,
    pub reset_system: extern "efiapi" fn(
        reset_type: ResetType,
        status: Status,
        data_size: usize,
        data: *const c_void,
    ) -> !,
}

/// `EFI_GRAPHICS_OUTPUT_BLT_PIXEL` (UEFI 2.10, 12.9).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BltPixel {
    pub blue: u8,
    pub green: u8,
    pub red: u8,
    pub reserved: u8,
}

/// `EFI_GRAPHICS_OUTPUT_BLT_OPERATION`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BltOperation {
    VideoFill = 0,
    VideoToBltBuffer = 1,
    BufferToVideo = 2,
    VideoToVideo = 3,
}

/// `EFI_GRAPHICS_OUTPUT_MODE_INFORMATION`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GraphicsModeInfo {
    pub version: u32,
    pub horizontal_resolution: u32,
    pub vertical_resolution: u32,
    pub pixel_format: u32,
    pub pixel_information: [u32; 4],
    pub pixels_per_scan_line: u32,
}

/// `EFI_GRAPHICS_OUTPUT_PROTOCOL_MODE`.
#[repr(C)]
#[derive(Debug)]
pub struct GraphicsMode {
    pub max_mode: u32,
    pub mode: u32,
    pub info: *mut GraphicsModeInfo,
    pub size_of_info: usize,
    pub frame_buffer_base: u64,
    pub frame_buffer_size: usize,
}

/// `EFI_GRAPHICS_OUTPUT_PROTOCOL`.
#[repr(C)]
#[derive(Debug)]
pub struct GraphicsOutput {
    pub query_mode: extern "efiapi" fn(
        this: *mut GraphicsOutput,
        mode_number: u32,
        size_of_info: *mut usize,
        info: *mut *mut GraphicsModeInfo,
    ) -> Status,
    pub set_mode: extern "efiapi" fn(this: *mut GraphicsOutput, mode_number: u32) -> Status,
    #[allow(clippy::type_complexity)]
    pub blt: extern "efiapi" fn(
        this: *mut GraphicsOutput,
        buffer: *mut BltPixel,
        operation: BltOperation,
        source_x: usize,
        source_y: usize,
        destination_x: usize,
        destination_y: usize,
        width: usize,
        height: usize,
        delta: usize,
    ) -> Status,
    pub mode: *mut GraphicsMode,
}

/// `EFI_SERIAL_IO_PROTOCOL` (UEFI 2.10, 12.8). Only `Write` is typed.
#[repr(C)]
#[derive(Debug)]
pub struct SerialIo {
    pub revision: u32,
    pub reset: Slot,
    pub set_attributes: Slot,
    pub set_control: Slot,
    pub get_control: Slot,
    pub write: extern "efiapi" fn(
        this: *mut SerialIo,
        buffer_size: *mut usize,
        buffer: *const c_void,
    ) -> Status,
    pub read: Slot,
    pub mode: *mut c_void,
}

/// `EfiLoaderCode`: memory for code an application loads (executable under edk2's NX policy).
pub const LOADER_CODE: u32 = 1;
/// `EfiLoaderData`, the pool type a UEFI application uses for its own allocations.
pub const LOADER_DATA: u32 = 2;
/// `AllocateAnyPages` for `AllocatePages`.
pub const ALLOCATE_ANY_PAGES: u32 = 0;

/// `EFI_LOADED_IMAGE_PROTOCOL` (UEFI 2.10, 9.1).
#[repr(C)]
#[derive(Debug)]
pub struct LoadedImage {
    pub revision: u32,
    pub parent_handle: Handle,
    pub system_table: *mut SystemTable,
    pub device_handle: Handle,
    pub file_path: *mut c_void,
    pub reserved: *mut c_void,
    pub load_options_size: u32,
    pub load_options: *mut c_void,
    pub image_base: *mut c_void,
    pub image_size: u64,
    pub image_code_type: u32,
    pub image_data_type: u32,
    pub unload: Slot,
}

/// `EFI_SIMPLE_FILE_SYSTEM_PROTOCOL` (UEFI 2.10, 13.4).
#[repr(C)]
#[derive(Debug)]
pub struct SimpleFileSystem {
    pub revision: u64,
    pub open_volume:
        extern "efiapi" fn(this: *mut SimpleFileSystem, root: *mut *mut FileProtocol) -> Status,
}

/// `EFI_FILE_PROTOCOL` (UEFI 2.10, 13.5), revision 1 members.
#[repr(C)]
#[derive(Debug)]
pub struct FileProtocol {
    pub revision: u64,
    pub open: extern "efiapi" fn(
        this: *mut FileProtocol,
        new_handle: *mut *mut FileProtocol,
        file_name: *const u16,
        open_mode: u64,
        attributes: u64,
    ) -> Status,
    pub close: extern "efiapi" fn(this: *mut FileProtocol) -> Status,
    pub delete: Slot,
    pub read: extern "efiapi" fn(
        this: *mut FileProtocol,
        buffer_size: *mut usize,
        buffer: *mut c_void,
    ) -> Status,
    pub write: Slot,
    pub get_position: extern "efiapi" fn(this: *mut FileProtocol, position: *mut u64) -> Status,
    pub set_position: extern "efiapi" fn(this: *mut FileProtocol, position: u64) -> Status,
    pub get_info: Slot,
    pub set_info: Slot,
    pub flush: Slot,
}

/// `EFI_FILE_MODE_READ`.
pub const FILE_MODE_READ: u64 = 1;
/// `SetPosition` value that moves to the end of the file.
pub const FILE_POSITION_END: u64 = u64::MAX;

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    // Offsets on 64-bit targets as given by the UEFI specification's table layouts.
    #[test]
    fn layouts_match_spec() {
        assert_eq!(size_of::<TableHeader>(), 24);
        assert_eq!(offset_of!(TableHeader, crc32), TABLE_HEADER_CRC_OFFSET);
        assert_eq!(offset_of!(SystemTable, con_out), 64);
        assert_eq!(offset_of!(SystemTable, runtime_services), 88);
        assert_eq!(offset_of!(SystemTable, boot_services), 96);
        assert_eq!(size_of::<SystemTable>(), 120);
        assert_eq!(offset_of!(BootServices, get_memory_map), 24 + 4 * 8);
        assert_eq!(offset_of!(BootServices, stall), 24 + 28 * 8);
        assert_eq!(offset_of!(BootServices, calculate_crc32), 24 + 40 * 8);
        assert_eq!(size_of::<BootServices>(), 24 + 44 * 8);
        assert_eq!(offset_of!(RuntimeServices, reset_system), 24 + 10 * 8);
        assert_eq!(size_of::<ConfigurationTable>(), 24);
        assert_eq!(offset_of!(BootServices, locate_protocol), 24 + 37 * 8);
        assert_eq!(size_of::<BltPixel>(), 4);
        assert_eq!(size_of::<GraphicsModeInfo>(), 36);
        assert_eq!(offset_of!(GraphicsMode, frame_buffer_base), 24);
        assert_eq!(size_of::<GraphicsOutput>(), 32);
        assert_eq!(offset_of!(SerialIo, write), 40);
        assert_eq!(size_of::<SerialIo>(), 64);
        assert_eq!(offset_of!(BootServices, allocate_pages), 24 + 2 * 8);
        assert_eq!(offset_of!(BootServices, handle_protocol), 24 + 16 * 8);
        assert_eq!(offset_of!(BootServices, exit_boot_services), 24 + 26 * 8);
        assert_eq!(offset_of!(LoadedImage, device_handle), 24);
        assert_eq!(offset_of!(LoadedImage, load_options_size), 48);
        assert_eq!(offset_of!(LoadedImage, image_base), 64);
        assert_eq!(size_of::<LoadedImage>(), 96);
        assert_eq!(size_of::<SimpleFileSystem>(), 16);
        assert_eq!(offset_of!(FileProtocol, read), 32);
        assert_eq!(offset_of!(FileProtocol, set_position), 56);
        assert_eq!(size_of::<FileProtocol>(), 88);
    }

    #[test]
    fn signatures_spell_ascii() {
        assert_eq!(&SYSTEM_TABLE_SIGNATURE.to_le_bytes(), b"IBI SYST");
        assert_eq!(&BOOT_SERVICES_SIGNATURE.to_le_bytes(), b"BOOTSERV");
        assert_eq!(&RUNTIME_SERVICES_SIGNATURE.to_le_bytes(), b"RUNTSERV");
    }
}
