// SPDX-License-Identifier: Apache-2.0
//! The kernel's screen: a back buffer in free RAM, the boot screen and the panic screen.
//!
//! Scenes are drawn by `zelqa-gfx` into the back buffer (`0x00RRGGBB`) and then copied to
//! the GOP framebuffer in its own pixel format. The host renders the same scenes for the
//! golden images, so what the kernel shows is checked pixel for pixel.

use crate::sync::SpinLock;
use zelqa_bootinfo::{BootInfo, PixelFormat};
use zelqa_design::Appearance;
use zelqa_efi::memmap::{MemoryMap, kind};
use zelqa_frames::{FRAME_SIZE, PhysRange};
use zelqa_gfx::{Canvas, Compositor, Format, Rect, scenes};

/// Where the back buffer may start: above the first 16 MiB, which firmware and the loader
/// like to use for their own things.
const BACK_BUFFER_MIN: u64 = 16 << 20;

/// One-shot screens force their frame out immediately; animated screens wait for vsync.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PresentMode {
    Now,
    Vsync,
}

#[derive(Debug)]
struct Screen {
    fb: u64,
    back: u64,
    width: u32,
    height: u32,
    stride: u32,
    format: Format,
    compositor: Compositor,
}

static SCREEN: SpinLock<Option<Screen>> = SpinLock::new(None);

/// Bytes the back buffer needs, rounded up to a whole frame.
pub fn back_buffer_bytes(bi: &BootInfo) -> Result<u64, &'static str> {
    bi.framebuffer.validate()?;
    if bi.framebuffer.format == PixelFormat::None {
        return Err("no framebuffer");
    }
    let need = u64::from(bi.framebuffer.width) * u64::from(bi.framebuffer.height) * 4;
    Ok(need.div_ceil(FRAME_SIZE) * FRAME_SIZE)
}

fn overlaps(a: &PhysRange, b: &PhysRange) -> bool {
    match (a.end(), b.end()) {
        (Some(ae), Some(be)) => a.base < be && b.base < ae,
        _ => false,
    }
}

/// Picks a conventional-memory run for the back buffer that does not overlap `reserved`.
pub fn choose_back_buffer(
    map: &MemoryMap<'_>,
    need: u64,
    reserved: &[PhysRange],
) -> Result<PhysRange, &'static str> {
    if need == 0 || !need.is_multiple_of(FRAME_SIZE) {
        return Err("back buffer size is not a whole number of frames");
    }
    map.iter()
        .filter(|d| d.kind == kind::CONVENTIONAL)
        .find_map(|d| {
            let start = d
                .phys_start
                .max(BACK_BUFFER_MIN)
                .next_multiple_of(FRAME_SIZE);
            let end = d.phys_end()?.div_euclid(FRAME_SIZE) * FRAME_SIZE;
            let mut pos = start;
            while pos.checked_add(need).is_some_and(|e| e <= end) {
                let cand = PhysRange {
                    base: pos,
                    size: need,
                };
                if let Some(r) = reserved.iter().find(|r| overlaps(&cand, r)) {
                    let next = r.end().unwrap_or(end).next_multiple_of(FRAME_SIZE);
                    pos = if next <= pos {
                        pos.saturating_add(FRAME_SIZE)
                    } else {
                        next
                    };
                    continue;
                }
                return Some(cand);
            }
            None
        })
        .ok_or("no free memory for the back buffer")
}

/// Sets up the screen if the loader handed over a usable framebuffer. `back` is the range
/// chosen by [`choose_back_buffer`] and reserved in the frame allocator.
pub fn init(bi: &BootInfo, back: PhysRange) -> Result<(u32, u32), &'static str> {
    let fb = &bi.framebuffer;
    fb.validate()?;
    let format = match fb.format {
        PixelFormat::None => return Err("no framebuffer"),
        PixelFormat::Rgbx => Format::Rgbx,
        PixelFormat::Bgrx => Format::Bgrx,
        PixelFormat::Bitmask => Format::Masks {
            r: fb.masks[0],
            g: fb.masks[1],
            b: fb.masks[2],
        },
    };
    let compositor = Compositor::overlay(fb.width as i32, fb.height as i32)
        .ok_or("unusable framebuffer size")?;
    *SCREEN.lock() = Some(Screen {
        fb: fb.memory.base,
        back: back.base,
        width: fb.width,
        height: fb.height,
        stride: fb.stride,
        format,
        compositor,
    });
    Ok((fb.width, fb.height))
}

fn with_canvas(screen: &mut Screen, mode: PresentMode, draw: impl FnOnce(&mut Canvas<'_>)) {
    let n = screen.width as usize * screen.height as usize;
    let fb_len = screen.stride as usize * (screen.height as usize - 1) + screen.width as usize;
    let (width, height, stride, format) =
        (screen.width, screen.height, screen.stride, screen.format);
    // SAFETY: `init` took `back` from a conventional (free) memory range of at least `n`
    // pixels that nothing else in the kernel uses, and the framebuffer range was validated
    // against its geometry. Both are identity mapped by the firmware's page tables. The
    // SCREEN lock (held by the caller) makes these the only references.
    let (back, fb) = unsafe {
        (
            core::slice::from_raw_parts_mut(screen.back as *mut u32, n),
            core::slice::from_raw_parts_mut(screen.fb as *mut u32, fb_len),
        )
    };
    let Some(mut canvas) = Canvas::new(back, width, height) else {
        return;
    };
    draw(&mut canvas);
    // The scene functions repaint the whole canvas, so this frame damages all of it.
    // The compositor owns the layer stack above that canvas and the ready-damage queue.
    screen.compositor.mark_all();
    screen.compositor.composite(&mut canvas);
    let now_us = crate::time::now() / 1000;
    let mut flush = |rects: &[Rect]| {
        zelqa_gfx::present_regions(&canvas, &mut *fb, width, height, stride, format, rects);
    };
    let _ = match mode {
        PresentMode::Now => screen.compositor.present_now(now_us, &mut flush),
        PresentMode::Vsync => screen.compositor.present(now_us, &mut flush),
    };
}

/// Whether the framebuffer and back buffer are online.
pub fn is_up() -> bool {
    SCREEN.lock().is_some()
}

/// Draws the boot screen (no-op without a screen). Animation frames wait for the 60 Hz
/// vsync gate; the completed frame at `BOOT_BAR_DONE` is presented immediately.
pub fn boot(progress: u32) {
    let mode = if progress >= crate::BOOT_BAR_DONE {
        PresentMode::Now
    } else {
        PresentMode::Vsync
    };
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, mode, |c| {
            scenes::boot_screen(
                c,
                &scenes::BootScreen {
                    appearance: Appearance::Dark,
                    caption: crate::arch::CAPTION,
                    progress,
                },
            )
        });
    }
}

/// Draws the vector showcase (`test=gfx`).
pub fn showcase() {
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, PresentMode::Now, zelqa_gfx::showcase::vector_showcase);
    }
}

/// Draws the UI-toolkit gallery (`test=ui`).
pub fn ui() {
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, PresentMode::Now, zelqa_ui::ui_scene);
    }
}

/// Draws the desktop and core-app scene (`test=desktop`).
pub fn desktop() {
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, PresentMode::Now, zelqa_desktop::desktop_scene);
    }
}

/// Benchmarks the vector showcase (`test=gfx-bench`): one warm-up frame, then
/// `FRAMES` complete frames (draw, composite, present) timed with the 1 ns
/// monotonic clock. Prints `ZELQA-METRIC gfx_frame_us <avg>` for the runner.
pub fn showcase_bench() -> Result<(), &'static str> {
    if !is_up() {
        return Err("no screen for the frame benchmark");
    }
    const FRAMES: u32 = 3;
    showcase();
    let mut total = 0u64;
    let mut min = u64::MAX;
    let mut max = 0u64;
    for _ in 0..FRAMES {
        let start = crate::time::now();
        showcase();
        let dt = crate::time::now().saturating_sub(start);
        total = total.saturating_add(dt);
        min = min.min(dt);
        max = max.max(dt);
    }
    let avg_us = total / u64::from(FRAMES) / 1000;
    let min_us = min / 1000;
    let max_us = max / 1000;
    crate::kprintln!("gfx-bench: frames={FRAMES} avg_us={avg_us} min_us={min_us} max_us={max_us}");
    crate::kprintln!("ZELQA-METRIC gfx_frame_us {avg_us}");
    if avg_us == 0 {
        return Err("frame clock did not advance");
    }
    Ok(())
}

/// Draws the screen console with the log's recent lines (no-op without a screen).
pub fn console() {
    if let Some(s) = SCREEN.lock().as_mut() {
        let lines = crate::log::LINES.lock();
        with_canvas(s, PresentMode::Now, |c| {
            scenes::console_screen(
                c,
                &scenes::ConsoleScreen {
                    appearance: Appearance::Dark,
                    title: CONSOLE_TITLE,
                    caption: crate::arch::CAPTION,
                },
                lines.lines(),
            )
        });
    }
}

/// Caption of the screen console header.
pub const CONSOLE_TITLE: &str = "logg";

/// Draws the exception screen (vector, address, registers). Never blocks: if the screen
/// is busy, the exception is only reported over serial.
pub fn exception(info: &zelqa_gfx::scenes::ExceptionInfo<'_>) {
    if let Some(mut guard) = SCREEN.try_lock()
        && let Some(s) = guard.as_mut()
    {
        with_canvas(s, PresentMode::Now, |c| {
            scenes::panic_screen(
                c,
                &scenes::PanicScreen {
                    appearance: Appearance::Dark,
                    message: info.kind,
                    location: "",
                    serial: crate::log::has_serial_nonblocking(),
                    exception: Some(*info),
                },
            )
        });
    }
}

/// Draws the panic screen. Never blocks: if the screen is busy (a panic while drawing), the
/// panic is only reported over serial.
pub fn panic(message: &str, location: &str) {
    if let Some(mut guard) = SCREEN.try_lock()
        && let Some(s) = guard.as_mut()
    {
        with_canvas(s, PresentMode::Now, |c| {
            scenes::panic_screen(
                c,
                &scenes::PanicScreen {
                    appearance: Appearance::Dark,
                    message,
                    location,
                    serial: crate::log::has_serial_nonblocking(),
                    exception: None,
                },
            )
        });
    }
}

/// A fixed-size text buffer for formatting without a heap; output that does not fit is cut
/// at a character boundary and ends with "…".
#[derive(Debug)]
pub struct TextBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
    cut: bool,
}

impl<const N: usize> TextBuf<N> {
    pub const fn new() -> Self {
        TextBuf {
            buf: [0; N],
            len: 0,
            cut: false,
        }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> core::fmt::Write for TextBuf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        const ELLIPSIS: &str = "…";
        if self.cut {
            return Ok(());
        }
        for c in s.chars() {
            let w = c.len_utf8();
            if self.len + w + ELLIPSIS.len() > N {
                self.cut = true;
                self.buf[self.len..self.len + ELLIPSIS.len()].copy_from_slice(ELLIPSIS.as_bytes());
                self.len += ELLIPSIS.len();
                return Ok(());
            }
            c.encode_utf8(&mut self.buf[self.len..]);
            self.len += w;
        }
        Ok(())
    }
}
