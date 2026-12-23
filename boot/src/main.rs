// SPDX-License-Identifier: Apache-2.0
//! `zelqa-boot`: ZELQA's UEFI loader.
//!
//! Reads `\zelqa\kernel.elf` (and the optional `\zelqa\cmdline.txt`) from the boot volume,
//! loads and relocates the kernel anywhere in memory (it is a static PIE, D17), chooses a
//! screen mode, collects ACPI / device tree pointers, exits boot services and jumps to the
//! kernel with a `BootInfo`. Progress and errors go to the serial port; errors also go to the
//! screen, because a person may be looking at it.
#![no_std]
#![no_main]

mod arch;

use core::fmt::Write;
use zelqa_bootinfo::{BootInfo, Framebuffer, MemoryMap, PixelFormat, Range};
use zelqa_efi::Status;
use zelqa_efi::guid;
use zelqa_efi::raw::{Handle, LOADER_CODE, LOADER_DATA, SystemTable};
use zelqa_uefi_app::Firmware;
use zelqa_uefi_app::loader::FileError;
use zelqa_uefi_app::serial::SerialPort;

const KERNEL_PATH: &str = "\\zelqa\\kernel.elf";
const CMDLINE_PATH: &str = "\\zelqa\\cmdline.txt";
/// Screen modes in order of preference (decision D19).
const MODES: &[(u32, u32)] = &[(1280, 800), (1024, 768), (800, 600)];
/// The largest screen the desktop is run at. Arm virtual machines on a Mac have large
/// ones, where the largest mode up to this is taken.
#[cfg(target_arch = "aarch64")]
const LARGEST: (u32, u32) = (2880, 1864);
/// A PC's firmware starts in the screen's own size, which is kept up to this one, 4K.
#[cfg(target_arch = "x86_64")]
const NATIVE: (u32, u32) = (3840, 2400);
const PAGE: u64 = 4096;

/// Where loader messages go: the serial port (and the screen for errors).
struct Out {
    serial: Option<SerialPort>,
}

impl Write for Out {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        if let Some(p) = self.serial.as_mut() {
            p.write_str(s)?;
        }
        Ok(())
    }
}

#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(image: Handle, st: *mut SystemTable) -> Status {
    let start = arch::ticks();
    // SAFETY: the firmware passes a valid system table; boot services stay active until
    // `exit_boot_services`, after which `fw` is never used again.
    let Some(fw) = (unsafe { Firmware::install(st) }) else {
        return Status::LOAD_ERROR;
    };
    fw.disable_watchdog();
    let mut out = Out {
        serial: fw.serial(),
    };
    let _ = writeln!(out, "\nzelqa-boot {}", env!("CARGO_PKG_VERSION"));
    match load(fw, image, &mut out, start) {
        Ok(never) => match never {},
        Err(why) => {
            let _ = writeln!(out, "zelqa-boot: error: {why}");
            let _ = writeln!(fw.console(), "\nzelqa-boot: error: {why}");
            fw.stall(3_000_000);
            Status::LOAD_ERROR
        }
    }
}

enum Never {}

fn file_error(what: &'static str, e: FileError) -> &'static str {
    match e {
        FileError::NotFound => match what {
            "kernel" => "kernel not found at \\zelqa\\kernel.elf",
            _ => "file not found",
        },
        FileError::TooLarge => "kernel file is too large",
        FileError::OutOfMemory => "out of memory reading the kernel",
        FileError::NoLoadedImage | FileError::NoFileSystem | FileError::OpenVolume(_) => {
            "cannot open the boot volume"
        }
        _ => "error reading the kernel file",
    }
}

fn elf_error(e: zelqa_elf::Error) -> &'static str {
    use zelqa_elf::Error as E;
    match e {
        E::BadMagic | E::TooShort => "kernel.elf is not an ELF file",
        E::WrongMachine { .. } => "kernel.elf is for another CPU architecture",
        E::NotPositionIndependent => "kernel.elf is not position independent",
        E::WritableAndExecutable => "kernel.elf has a writable and executable segment",
        E::UnsupportedRelocation { .. } | E::UnsupportedRelType => {
            "kernel.elf needs relocations the loader does not support"
        }
        _ => "kernel.elf is malformed",
    }
}

fn load(fw: Firmware, image: Handle, out: &mut Out, start: u64) -> Result<Never, &'static str> {
    // 1. Kernel file -> validated ELF.
    let file = fw
        .read_boot_file(image, KERNEL_PATH)
        .map_err(|e| file_error("kernel", e))?;
    let elf = zelqa_elf::Elf::parse(file, arch::MACHINE).map_err(elf_error)?;
    let pages = elf.image_size().div_ceil(PAGE) as usize;
    let base = fw
        .allocate_pages(LOADER_CODE, pages)
        .map_err(|_| "cannot allocate memory for the kernel")?;
    // SAFETY: AllocatePages just gave us `pages` pages at `base`, identity mapped.
    let dest = unsafe { core::slice::from_raw_parts_mut(base as *mut u8, pages * PAGE as usize) };
    let loaded = elf.load_into(dest, base).map_err(elf_error)?;
    // SAFETY: the pages just allocated and written.
    unsafe { arch::sync_code(base, pages as u64 * PAGE) };
    let _ = writeln!(
        out,
        "kernel: {} KiB at {:#x}, entry {:#x}, {} relocations",
        loaded.size >> 10,
        loaded.base,
        loaded.entry,
        loaded.relocations
    );

    // 2. Command line (optional).
    let cmdline: &[u8] = match fw.read_boot_file(image, CMDLINE_PATH) {
        Ok(b) => {
            let s = core::str::from_utf8(b).map_err(|_| "cmdline.txt is not UTF-8")?;
            s.trim_end_matches(['\n', '\r', ' ']).as_bytes()
        }
        Err(FileError::NotFound) => &[],
        Err(e) => return Err(file_error("cmdline", e)),
    };
    let _ = writeln!(
        out,
        "cmdline: \"{}\"",
        core::str::from_utf8(cmdline).unwrap_or("")
    );

    // 3. Screen.
    let framebuffer = match fw.gop() {
        Some(mut gop) => {
            #[cfg(target_arch = "aarch64")]
            let chosen = {
                let _ = write!(out, "screen modes:");
                for (w, h) in gop.resolutions() {
                    let _ = write!(out, " {w}x{h}");
                }
                let _ = writeln!(out);
                let largest = zelqa_efi::largest_mode(gop.resolutions(), LARGEST);
                largest
                    .filter(|&(w, h)| gop.set_resolution(w, h).is_ok())
                    .or_else(|| gop.set_preferred(MODES))
            };
            #[cfg(target_arch = "x86_64")]
            let chosen = gop
                .framebuffer()
                .map(|fb| (fb.width, fb.height))
                .filter(|&current| zelqa_efi::keeps_current(current, MODES[0], NATIVE))
                .or_else(|| gop.set_preferred(MODES));
            match gop.framebuffer() {
                Some(fb) if fb.format <= 2 => {
                    let _ = writeln!(
                        out,
                        "screen: {}x{} (stride {}, format {}){}",
                        fb.width,
                        fb.height,
                        fb.stride,
                        fb.format,
                        if chosen.is_some() {
                            ""
                        } else {
                            ", firmware default"
                        }
                    );
                    Framebuffer {
                        memory: Range {
                            base: fb.base,
                            size: fb.size,
                        },
                        width: fb.width,
                        height: fb.height,
                        stride: fb.stride,
                        format: match fb.format {
                            0 => PixelFormat::Rgbx,
                            1 => PixelFormat::Bgrx,
                            _ => PixelFormat::Bitmask,
                        },
                        masks: fb.masks,
                    }
                }
                _ => {
                    let _ = writeln!(out, "screen: no linear framebuffer");
                    Framebuffer::default()
                }
            }
        }
        None => {
            let _ = writeln!(out, "screen: none");
            Framebuffer::default()
        }
    };
    framebuffer
        .validate()
        .map_err(|_| "the firmware's framebuffer description is inconsistent")?;

    // 4. Hardware description.
    let acpi_rsdp = fw.acpi_rsdp_bytes().map_or(0, |b| b.as_ptr() as u64);
    let mut device_tree = fw
        .configuration_tables()
        .iter()
        .find(|t| t.vendor_guid == guid::DTB_TABLE)
        .map_or(0, |t| t.vendor_table as u64);
    if acpi_rsdp == 0 && device_tree == 0 {
        return Err("the firmware provides neither ACPI nor a device tree");
    }
    if wants_no_console(cmdline) {
        device_tree = hide_console_tree(&fw, device_tree)?;
    }

    // 5. BootInfo, the command line copy and the final memory map buffer, all in loader data.
    let map_cap = fw.memory_map_capacity() as u64;
    let info_bytes = size_of::<BootInfo>() as u64;
    let total = info_bytes.next_multiple_of(16) + cmdline.len() as u64 + 16 + map_cap;
    let block = fw
        .allocate_pages(LOADER_DATA, total.div_ceil(PAGE) as usize)
        .map_err(|_| "cannot allocate memory for the boot information")?;
    let info_ptr = block as *mut BootInfo;
    let cmd_base = block + info_bytes.next_multiple_of(16);
    let map_base = (cmd_base + cmdline.len() as u64).next_multiple_of(16);
    // SAFETY: the block is ours, `total` bytes long and suitably aligned (page aligned base);
    // the three regions do not overlap.
    let (cmd_dst, map_buf) = unsafe {
        (
            core::slice::from_raw_parts_mut(cmd_base as *mut u8, cmdline.len()),
            core::slice::from_raw_parts_mut(map_base as *mut u8, map_cap as usize),
        )
    };
    cmd_dst.copy_from_slice(cmdline);

    let mut info = BootInfo::new();
    info.framebuffer = framebuffer;
    info.acpi_rsdp = acpi_rsdp;
    info.device_tree = device_tree;
    info.uefi_system_table = fw.system_table_address() as u64;
    info.uefi_runtime_services = fw.runtime_services_address() as u64;
    info.kernel_image = Range {
        base: loaded.base,
        size: loaded.size,
    };
    info.cmdline = Range {
        base: cmd_base,
        size: cmdline.len() as u64,
    };
    info.loader_start_ticks = start;
    info.ticks_per_second = arch::ticks_per_second();
    info.wall_seconds = fw.wall_seconds().unwrap_or(0);
    let _ = writeln!(out, "handing over to the kernel");

    // 6. Exit boot services. From here on: no firmware calls, no output. The serial handle is
    // parked so it can report a failure, and is never touched again on success.
    let serial = out.serial.take();
    // SAFETY: on success nothing obtained from `fw` (including `serial`) is used again: the
    // remaining code only writes our own memory and jumps to the kernel.
    let exited = unsafe { fw.exit_boot_services(image, map_buf) };
    let Ok(final_map) = exited else {
        out.serial = serial;
        return Err("ExitBootServices failed");
    };
    info.memory_map = MemoryMap {
        buffer: Range {
            base: map_base,
            size: map_cap,
        },
        map_size: final_map.map_size as u64,
        desc_size: final_map.desc_size as u64,
        desc_version: final_map.desc_version,
        _reserved: 0,
    };
    info.loader_end_ticks = arch::ticks();
    // SAFETY: `info_ptr` points at our loader-data block, large and aligned enough.
    unsafe { info_ptr.write(info) };
    // SAFETY: `loaded.entry` is the relocated entry of the validated kernel in loader-code
    // pages; boot services are gone; the BootInfo lives in memory the kernel inherits.
    unsafe { arch::enter_kernel(loaded.entry, info_ptr) }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    if let Some(fw) = Firmware::installed() {
        if let Some(mut s) = fw.serial() {
            let _ = writeln!(s, "zelqa-boot: panic: {}", info.message());
        }
        let _ = writeln!(fw.console(), "zelqa-boot: panic: {}", info.message());
        fw.stall(3_000_000);
        fw.shutdown(Status::ABORTED)
    }
    loop {
        core::hint::spin_loop();
    }
}

/// True when the command line asks for a machine whose firmware describes no console UART.
fn wants_no_console(cmdline: &[u8]) -> bool {
    core::str::from_utf8(cmdline)
        .ok()
        .map(|s| s.split_whitespace().any(|w| w == "console=none"))
        .unwrap_or(false)
}

/// Copies the firmware device tree into loader data and hides its console properties
/// so the kernel still sees the GIC and the timer, but no UART.
fn hide_console_tree(fw: &Firmware, device_tree: u64) -> Result<u64, &'static str> {
    if device_tree == 0 {
        return Err("console=none needs a device tree to hide the UART in");
    }
    // SAFETY: the firmware published this table; we only read the header, then the
    // declared size, before ExitBootServices.
    let header = unsafe { core::slice::from_raw_parts(device_tree as *const u8, 40) };
    let size = zelqa_fdt::total_size(header).ok_or("device tree header is not valid")?;
    // SAFETY: `size` came from the header of the same table, and is within MAX_SIZE.
    let src = unsafe { core::slice::from_raw_parts(device_tree as *const u8, size) };
    let pages = (size as u64).div_ceil(PAGE) as usize;
    let dest = fw
        .allocate_pages(LOADER_DATA, pages)
        .map_err(|_| "cannot allocate a copy of the device tree")?;
    // SAFETY: `dest` is a fresh loader-data buffer of `pages` pages, at least `size` bytes.
    let dst = unsafe { core::slice::from_raw_parts_mut(dest as *mut u8, size) };
    dst.copy_from_slice(src);
    zelqa_fdt::hide_console(dst).map_err(|e| match e {
        zelqa_fdt::Error::NoConsole => "device tree names no console UART; nothing to hide",
        zelqa_fdt::Error::BadMagic | zelqa_fdt::Error::BadHeader | zelqa_fdt::Error::Truncated => {
            "copied device tree is not valid"
        }
        zelqa_fdt::Error::ConsoleRemains => "console still described after the edit",
        _ => "failed to hide the console in the device tree",
    })?;
    Ok(dest)
}
