// SPDX-License-Identifier: Apache-2.0
//! Raw firmware table layouts from the UEFI 2.10 specification.
//!
//! Only the members Tindr calls are typed; the rest are kept as opaque pointer-sized slots so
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
    pub allocate_pages: Slot,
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
    pub handle_protocol: Slot,
    pub reserved: Slot,
    pub register_protocol_notify: Slot,
    pub locate_handle: Slot,
    pub locate_device_path: Slot,
    pub install_configuration_table: Slot,
    pub load_image: Slot,
    pub start_image: Slot,
    pub exit: Slot,
    pub unload_image: Slot,
    pub exit_boot_services: Slot,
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
    pub locate_protocol: Slot,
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
    pub get_time: Slot,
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

/// `EfiLoaderData`, the pool type a UEFI application uses for its own allocations.
pub const LOADER_DATA: u32 = 2;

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
    }

    #[test]
    fn signatures_spell_ascii() {
        assert_eq!(&SYSTEM_TABLE_SIGNATURE.to_le_bytes(), b"IBI SYST");
        assert_eq!(&BOOT_SERVICES_SIGNATURE.to_le_bytes(), b"BOOTSERV");
        assert_eq!(&RUNTIME_SERVICES_SIGNATURE.to_le_bytes(), b"RUNTSERV");
    }
}
