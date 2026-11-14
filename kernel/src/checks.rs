// SPDX-License-Identifier: Apache-2.0
//! `test=kernel-boot`: proves the hand-off from tindr-boot is complete and correct.

use crate::kprintln;
use crate::phys::Identity;
use tindr_acpi::{Acpi, PhysMem};
use tindr_bootinfo::{BootInfo, PixelFormat, Range};
use tindr_efi::memmap::{MemoryMap, kind};

pub fn kernel_boot(
    bi: &BootInfo,
    map: &MemoryMap<'_>,
    mem: &Identity<'_>,
    acpi: Option<&Acpi<'_, Identity<'_>>>,
    entered: u64,
) -> Result<(), &'static str> {
    // Memory map: present, sane, and it accounts for the kernel and the BootInfo itself.
    if map.is_empty() || !map.is_non_overlapping() {
        return Err("memory map is empty or overlapping");
    }
    let usable = map.usable_bytes();
    kprintln!(
        "memory: {} descriptors, {} MiB usable",
        map.len(),
        usable >> 20
    );
    if usable < 64 << 20 {
        return Err("less than 64 MiB usable memory");
    }
    let inside = |r: Range, k: u32| {
        map.iter().any(|d| {
            d.kind == k
                && r.base >= d.phys_start
                && r.end().zip(d.phys_end()).is_some_and(|(e, de)| e <= de)
        })
    };
    if !inside(bi.kernel_image, kind::LOADER_CODE) {
        return Err("kernel image is not inside loader-code memory");
    }
    let me = Range {
        base: core::ptr::from_ref(bi) as u64,
        size: size_of::<BootInfo>() as u64,
    };
    if !inside(me, kind::LOADER_DATA) {
        return Err("BootInfo is not inside loader-data memory");
    }
    let here_va = kernel_boot as *const () as u64;
    let here_pa = tindr_paging::phys_from_virt(here_va).unwrap_or(here_va);
    let here = Range {
        base: here_pa,
        size: 1,
    };
    if !bi.kernel_image.contains(&here) {
        return Err("running code is outside the reported kernel image");
    }
    kprintln!(
        "kernel image: {:#x}..{:#x} ({} KiB)",
        bi.kernel_image.base,
        bi.kernel_image.base + bi.kernel_image.size,
        bi.kernel_image.size >> 10
    );

    // Framebuffer: valid geometry and really writable.
    let fb = &bi.framebuffer;
    fb.validate()?;
    if fb.format == PixelFormat::None {
        return Err("no framebuffer in BootInfo");
    }
    kprintln!(
        "framebuffer: {}x{} stride {} {:?} at {:#x}",
        fb.width,
        fb.height,
        fb.stride,
        fb.format,
        fb.memory.base
    );
    let last = fb.memory.base
        + (u64::from(fb.stride) * u64::from(fb.height - 1) + u64::from(fb.width - 1)) * 4;
    let px = last as *mut u32;
    // SAFETY: `validate` proved the last pixel lies inside the framebuffer range GOP reported;
    // it is identity mapped and owned by the kernel after ExitBootServices.
    let ok = unsafe {
        let old = px.read_volatile();
        px.write_volatile(0x00C0_FFEE);
        let seen = px.read_volatile();
        px.write_volatile(old);
        seen == 0x00C0_FFEE
    };
    if !ok {
        return Err("framebuffer write did not read back");
    }

    // ACPI: the RSDP the loader found leads to a valid XSDT with tables.
    let acpi = acpi.ok_or("no valid ACPI tables from the RSDP")?;
    let mut sigs = [[0u8; 4]; 24];
    let mut n = 0;
    for t in acpi.tables().take(sigs.len()) {
        sigs[n] = t.signature();
        n += 1;
    }
    if n == 0 {
        return Err("XSDT lists no valid tables");
    }
    let mut line = [0u8; 24 * 5];
    let mut len = 0;
    for s in &sigs[..n] {
        line[len..len + 4].copy_from_slice(s);
        line[len + 4] = b' ';
        len += 5;
    }
    kprintln!(
        "acpi: {} tables: {}",
        n,
        core::str::from_utf8(&line[..len]).unwrap_or("?").trim_end()
    );
    if !crate::log::has_serial() {
        return Err("no console UART found");
    }

    // The command line came through intact, and the loader's timestamps are ordered.
    if bi.cmdline.is_empty()
        || mem
            .read(bi.cmdline.base, bi.cmdline.size as usize)
            .is_none()
    {
        return Err("command line missing or unreadable");
    }
    if !(bi.loader_start_ticks <= bi.loader_end_ticks && bi.loader_end_ticks <= entered) {
        return Err("loader timestamps are out of order");
    }
    if bi.ticks_per_second != crate::arch::ticks_per_second() {
        return Err("loader and kernel disagree on the counter frequency");
    }
    if bi.ticks_per_second != 0 {
        let ms = |t: u64| t * 1000 / bi.ticks_per_second;
        kprintln!(
            "loader: {} ms in tindr-boot, counter at kernel entry {} ms",
            ms(bi.loader_end_ticks - bi.loader_start_ticks),
            ms(entered)
        );
    }
    let probe = "Blåbærsyltetøy æøå ÆØÅ";
    kprintln!("utf-8: {probe}");
    if !crate::memory::is_online() {
        return Err("kernel heap is not online");
    }
    if let Some((total, free)) =
        crate::memory::with_heap(|h| (h.frames().total_frames(), h.frames().free_frames()))
    {
        kprintln!(
            "memory: {} MiB managed, {} MiB free",
            (total * tindr_frames::FRAME_SIZE) >> 20,
            (free * tindr_frames::FRAME_SIZE) >> 20
        );
    }
    if let Some(st) = crate::memory::stats() {
        kprintln!(
            "heap: {} objects, {} bytes in use, {} frames held",
            st.user_objects,
            st.user_bytes,
            st.held_frames()
        );
        if st.user_objects != 0 {
            return Err("kernel heap is not empty at end of kernel-boot");
        }
    }
    Ok(())
}
