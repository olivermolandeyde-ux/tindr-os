// SPDX-License-Identifier: Apache-2.0
//! Safe wrappers over the UEFI system table and boot services.
//!
//! Invariant for every method: `Firmware` can only be created by [`Firmware::install`] from the
//! system table pointer given to `efi_main`, and boot services are active. Test applications
//! never exit boot services; a loader may, only through the consuming, `unsafe`
//! [`Firmware::exit_boot_services`] (see `loader.rs`), after which no `Firmware` is used again.

use core::ffi::c_void;
use core::fmt;
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};
use zelqa_efi::Status;
use zelqa_efi::guid;
use zelqa_efi::raw::{
    BootServices, ConfigurationTable, LOADER_DATA, ResetType, RuntimeServices,
    SYSTEM_TABLE_SIGNATURE, SystemTable,
};
use zelqa_efi::{rsdp, ucs2};

pub(crate) static SYSTEM_TABLE: AtomicPtr<SystemTable> = AtomicPtr::new(ptr::null_mut());

/// Handle to the firmware services.
#[derive(Clone, Copy, Debug)]
pub struct Firmware {
    st: &'static SystemTable,
}

impl Firmware {
    /// Validates and records the system table pointer.
    ///
    /// # Safety
    /// `st` must be the pointer passed by the firmware to the image entry point, and boot
    /// services must not be exited for the rest of the program.
    pub unsafe fn install(st: *mut SystemTable) -> Option<Self> {
        if st.is_null() {
            return None;
        }
        // SAFETY: non-null and valid per this function's contract.
        let table = unsafe { &*st };
        if table.hdr.signature != SYSTEM_TABLE_SIGNATURE
            || table.boot_services.is_null()
            || table.runtime_services.is_null()
            || table.con_out.is_null()
        {
            return None;
        }
        SYSTEM_TABLE.store(st, Ordering::Release);
        Some(Self { st: table })
    }

    /// The firmware handle recorded by [`Firmware::install`], if any (used by the panic handler).
    pub fn installed() -> Option<Self> {
        let st = SYSTEM_TABLE.load(Ordering::Acquire);
        if st.is_null() {
            return None;
        }
        // SAFETY: only `install` stores a non-null value, after validating it.
        let table = unsafe { &*st };
        Some(Self { st: table })
    }

    pub(crate) fn bs(&self) -> &'static BootServices {
        // SAFETY: checked non-null in `install`; valid while boot services are active.
        unsafe { &*self.st.boot_services }
    }

    fn rt(&self) -> &'static RuntimeServices {
        // SAFETY: checked non-null in `install`; runtime services live for the whole boot.
        unsafe { &*self.st.runtime_services }
    }

    pub fn console(&self) -> Console {
        Console { fw: *self }
    }

    /// Address of the runtime services table (valid after ExitBootServices, identity mapped).
    pub fn runtime_services_address(&self) -> usize {
        ptr::from_ref(self.rt()) as usize
    }

    /// Seconds since 1970 as the machine's own clock shows them, when it has one.
    pub fn wall_seconds(&self) -> Option<u64> {
        let mut time = zelqa_efi::time::Time::default();
        let status = (self.rt().get_time)(&mut time, ptr::null_mut());
        (!status.is_error()).then(|| time.wall_seconds())?
    }

    pub fn system_table_address(&self) -> usize {
        ptr::from_ref(self.st) as usize
    }

    pub fn uefi_revision(&self) -> u32 {
        self.st.hdr.revision
    }

    pub fn system_table_crc(&self) -> u32 {
        self.st.hdr.crc32
    }

    /// The `HeaderSize` bytes of the system table, which the header CRC-32 covers.
    pub fn system_table_bytes(&self) -> Option<&'static [u8]> {
        let size = self.st.hdr.header_size as usize;
        if !(size_of::<SystemTable>()..=4096).contains(&size) {
            return None;
        }
        // SAFETY: the firmware guarantees the table is `header_size` bytes long; we bounded it.
        Some(unsafe { core::slice::from_raw_parts(ptr::from_ref(self.st).cast::<u8>(), size) })
    }

    pub fn boot_services_signature(&self) -> u64 {
        self.bs().hdr.signature
    }

    pub fn runtime_services_signature(&self) -> u64 {
        self.rt().hdr.signature
    }

    /// Firmware vendor string, decoded from UCS-2 (at most 128 units).
    pub fn vendor(&self) -> impl Iterator<Item = char> {
        let p = self.st.firmware_vendor;
        let units: &[u16] = if p.is_null() {
            &[]
        } else {
            let mut n = 0;
            // SAFETY: firmware_vendor is a NUL-terminated string; we stop at NUL or 128 units.
            while n < 128 && unsafe { *p.add(n) } != 0 {
                n += 1;
            }
            // SAFETY: the first `n` units were just read successfully.
            unsafe { core::slice::from_raw_parts(p, n) }
        };
        ucs2::decode(units)
    }

    pub fn disable_watchdog(&self) {
        let _ = (self.bs().set_watchdog_timer)(0, 0, 0, ptr::null());
    }

    pub fn firmware_crc32(&self, data: &[u8]) -> Result<u32, Status> {
        let mut crc = 0u32;
        let s = (self.bs().calculate_crc32)(data.as_ptr().cast(), data.len(), &mut crc);
        if s.is_error() { Err(s) } else { Ok(crc) }
    }

    /// Fetches the memory map into a pool buffer and passes `(bytes, map_size, desc_size)` to `f`.
    pub fn with_memory_map<R>(
        &self,
        f: impl FnOnce(&[u8], usize, usize) -> R,
    ) -> Result<R, Status> {
        let bs = self.bs();
        let (mut size, mut key, mut desc_size, mut version) = (0usize, 0usize, 0usize, 0u32);
        let s = (bs.get_memory_map)(
            &mut size,
            ptr::null_mut(),
            &mut key,
            &mut desc_size,
            &mut version,
        );
        if s != Status::BUFFER_TOO_SMALL {
            return Err(if s.is_error() {
                s
            } else {
                Status::INVALID_PARAMETER
            });
        }
        for _ in 0..4 {
            // Allocating may itself add descriptors, so leave generous slack.
            let cap = size + 8 * desc_size.max(48);
            let mut buf: *mut c_void = ptr::null_mut();
            let s = (bs.allocate_pool)(LOADER_DATA, cap, &mut buf);
            if s.is_error() {
                return Err(s);
            }
            size = cap;
            let s = (bs.get_memory_map)(&mut size, buf, &mut key, &mut desc_size, &mut version);
            if s == Status::BUFFER_TOO_SMALL {
                let _ = (bs.free_pool)(buf);
                continue;
            }
            let result = if s.is_error() {
                Err(s)
            } else {
                // SAFETY: the pool allocation is `cap` bytes; the firmware wrote `size <= cap`.
                let bytes = unsafe { core::slice::from_raw_parts(buf.cast::<u8>(), cap) };
                Ok(f(bytes, size, desc_size))
            };
            let _ = (bs.free_pool)(buf);
            return result;
        }
        Err(Status::BUFFER_TOO_SMALL)
    }

    pub fn configuration_tables(&self) -> &'static [ConfigurationTable] {
        let p = self.st.configuration_table;
        if p.is_null() || self.st.number_of_table_entries == 0 {
            return &[];
        }
        // SAFETY: the firmware provides `number_of_table_entries` contiguous entries.
        unsafe { core::slice::from_raw_parts(p, self.st.number_of_table_entries) }
    }

    /// Raw bytes of the ACPI 2.0 RSDP if the firmware publishes one.
    pub fn acpi_rsdp_bytes(&self) -> Option<&'static [u8]> {
        let t = self
            .configuration_tables()
            .iter()
            .find(|t| t.vendor_guid == guid::ACPI_20_TABLE)?;
        if t.vendor_table.is_null() {
            return None;
        }
        let base = t.vendor_table.cast::<u8>();
        // SAFETY: the ACPI 2.0 table GUID points at an RSDP; every RSDP starts with the 20-byte
        // ACPI 1.0 part.
        let v1 = unsafe { core::slice::from_raw_parts(base, rsdp::V1_LEN) };
        let head = if v1[15] >= 2 {
            // SAFETY: revision 2+ RSDPs are at least 36 bytes; we read the first 24 to get
            // the Length field.
            unsafe { core::slice::from_raw_parts(base, rsdp::V1_LEN + 4) }
        } else {
            v1
        };
        let len = rsdp::declared_len(head)?;
        // SAFETY: the RSDP declares its own total length (ACPI 6.5, 5.2.5.3); `declared_len`
        // bounds it to [36, 4096] for revision 2+ and returns 20 for revision 0/1.
        Some(unsafe { core::slice::from_raw_parts(base, len) })
    }

    fn locate(&self, guid: &guid::Guid) -> Option<*mut c_void> {
        let mut iface: *mut c_void = ptr::null_mut();
        let s = (self.bs().locate_protocol)(guid, ptr::null_mut(), &mut iface);
        (!s.is_error() && !iface.is_null()).then_some(iface)
    }

    /// The first serial port, written directly (never drawn on screen).
    pub fn serial(&self) -> Option<crate::serial::SerialPort> {
        self.locate(&guid::SERIAL_IO_PROTOCOL)
            .map(|p| crate::serial::SerialPort { io: p.cast() })
    }

    /// The graphics output device.
    pub fn gop(&self) -> Option<crate::gop::Gop> {
        self.locate(&guid::GRAPHICS_OUTPUT_PROTOCOL)
            .map(|p| crate::gop::Gop {
                gop: p.cast(),
                free_pool: self.bs().free_pool,
            })
    }

    /// Waits `micros` microseconds.
    pub fn stall(&self, micros: usize) {
        let _ = (self.bs().stall)(micros);
    }

    /// Powers the machine off (QEMU exits). Never returns.
    pub fn shutdown(&self, status: Status) -> ! {
        // Keep the final screen up briefly so the test runner can capture it over QMP, and let the
        // serial console drain, before power-off.
        let _ = (self.bs().stall)(1_500_000);
        (self.rt().reset_system)(ResetType::Shutdown, status, 0, ptr::null())
    }
}

/// UTF-8 text sink on the firmware console (`ConOut`).
#[derive(Debug)]
pub struct Console {
    fw: Firmware,
}

impl fmt::Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let out = self.fw.st.con_out;
        let mut enc = ucs2::ChunkEncoder::new(s);
        let mut buf = [0u16; 128];
        while enc.next_chunk(&mut buf).is_some() {
            // SAFETY: `con_out` was checked non-null in `install` and stays valid; `buf` is
            // NUL-terminated by the encoder.
            let status = unsafe { ((*out).output_string)(out, buf.as_ptr()) };
            // Warnings such as EFI_WARN_UNKNOWN_GLYPH are not errors.
            if status.is_error() {
                return Err(fmt::Error);
            }
        }
        Ok(())
    }
}
