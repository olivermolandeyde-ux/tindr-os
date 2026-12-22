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

/// Set while a user Task has the framebuffer mapped: the kernel then leaves the
/// screen alone, except for the panic screen.
static HANDED_OVER: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_handed_over(on: bool) {
    HANDED_OVER.store(on, core::sync::atomic::Ordering::Release);
}

/// The framebuffer as a user Task may map it.
#[derive(Clone, Copy)]
pub struct Hardware {
    pub base: u64,
    pub bytes: u64,
    /// Width, height, stride and format (1 RGBX, 2 BGRX), as user code reads it.
    pub info: [u32; 4],
}

/// `None` without a screen, or with a pixel format user code cannot write.
pub fn hardware() -> Option<Hardware> {
    let guard = SCREEN.lock();
    let s = guard.as_ref()?;
    let format = match s.format {
        Format::Rgbx => 1,
        Format::Bgrx => 2,
        _ => return None,
    };
    Some(Hardware {
        base: s.fb,
        bytes: u64::from(s.stride) * u64::from(s.height) * 4,
        info: [s.width, s.height, s.stride, format],
    })
}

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
    if HANDED_OVER.load(core::sync::atomic::Ordering::Acquire) {
        return;
    }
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

/// Draws the M20 experience scene (`test=experience`).
pub fn experience() {
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, PresentMode::Now, zelqa_desktop::experience_scene);
    }
}

/// Draws the M21 browser home scene (`test=browser`).
pub fn browser() {
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, PresentMode::Now, zelqa_desktop::browser_scene);
    }
}

/// Draws the M21 browser article scene (`test=browser-article`).
pub fn browser_article() {
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, PresentMode::Now, zelqa_desktop::browser_article_scene);
    }
}

/// Draws the M21 browser form scene (`test=browser-form`).
pub fn browser_form() {
    if let Some(s) = SCREEN.lock().as_mut() {
        with_canvas(s, PresentMode::Now, zelqa_desktop::browser_form_scene);
    }
}

/// Benchmarks the vector showcase (`test=gfx-bench`, M16 T6): one warm-up
/// frame, then `FRAMES` complete frames (draw, composite, present) timed with
/// the 1 ns monotonic clock. Reports the median (`gfx_frame_us`) and the 99th
/// percentile as the worst of 12 samples (`gfx_p99_us`).
pub fn showcase_bench() -> Result<(), &'static str> {
    if !is_up() {
        return Err("no screen for the frame benchmark");
    }
    const FRAMES: usize = 12;
    showcase();
    let mut times = [0u64; FRAMES];
    for slot in &mut times {
        let start = crate::time::now();
        showcase();
        *slot = crate::time::now().saturating_sub(start);
    }
    let mut sorted = times;
    sorted.sort_unstable();
    let median_us = (sorted[FRAMES / 2 - 1] + sorted[FRAMES / 2]) / 2 / 1000;
    // With 12 samples the worst frame is the 99th-percentile upper bound.
    let p99_us = sorted[FRAMES - 1] / 1000;
    let min_us = sorted[0] / 1000;
    let max_us = sorted[FRAMES - 1] / 1000;
    crate::kprintln!(
        "gfx-bench: frames={FRAMES} median_us={median_us} p99_us={p99_us} min_us={min_us} max_us={max_us}"
    );
    crate::kprintln!("ZELQA-METRIC gfx_frame_us {median_us}");
    crate::kprintln!("ZELQA-METRIC gfx_p99_us {p99_us}");
    if median_us == 0 || p99_us == 0 {
        return Err("frame clock did not advance");
    }
    if p99_us < median_us {
        return Err("p99 frame time is below the median");
    }
    Ok(())
}

/// Draws the empty desktop (`test=mem-bench`, M16 T4) and returns the memory
/// footprint in bytes while the desktop state is alive.
pub fn empty_desktop_bench() -> Result<u64, &'static str> {
    let mut guard = SCREEN.lock();
    let Some(s) = guard.as_mut() else {
        return Err("no screen for the memory benchmark");
    };
    let desktop = zelqa_desktop::Desktop::new();
    with_canvas(s, PresentMode::Now, |c| desktop.render(c));
    let bytes = crate::memory::footprint_bytes();
    if bytes == 0 {
        return Err("no memory footprint reported");
    }
    crate::kprintln!(
        "mem-bench: empty desktop uses {} KiB ({} MiB)\n",
        bytes / 1024,
        bytes / (1024 * 1024)
    );
    crate::kprintln!("ZELQA-METRIC mem_desktop_kib {}", bytes / 1024);
    Ok(bytes)
}

/// Measures the first frame of a core app (`test=app-frame-bench`, M16 T5):
/// a fresh desktop opens the Files app and the first complete render
/// (draw, composite, present) is timed.
pub fn app_frame_bench() -> Result<(), &'static str> {
    let mut guard = SCREEN.lock();
    let Some(s) = guard.as_mut() else {
        return Err("no screen for the app frame benchmark");
    };
    let mut desktop = zelqa_desktop::Desktop::new();
    desktop.open_app(zelqa_desktop::AppId::Files);
    // The display service decodes the wallpaper once at start; a frame copies it.
    let wallpaper = zelqa_desktop::look::wallpaper_pixels(desktop.wallpaper(), s.width, s.height);
    let start = crate::time::now();
    with_canvas(s, PresentMode::Now, |c| {
        c.copy_from(&wallpaper);
        desktop.render_over(c);
    });
    let ns = crate::time::now().saturating_sub(start);
    let us = ns / 1000;
    if !desktop
        .a11y()
        .iter()
        .any(|line| line.starts_with("window ") && line.contains("app=files"))
    {
        return Err("the Files app window was not open for the first frame");
    }
    crate::kprintln!("app-frame-bench: first_frame_us={us}");
    crate::kprintln!("ZELQA-METRIC app_first_frame_us {us}");
    if us == 0 {
        return Err("app frame clock did not advance");
    }
    Ok(())
}

/// Draws white square number `step` near the top left corner, straight into the firmware's
/// framebuffer. For a machine that stays black: the squares show how far the kernel got
/// before it could draw anything else. The boot screen paints over them.
pub fn early_mark(fb: &zelqa_bootinfo::Framebuffer, step: u32) {
    const SIDE: u32 = 12;
    let (x0, y0) = (16 + step * 2 * SIDE, 16);
    if fb.memory.base == 0 || x0 + SIDE > fb.width || y0 + SIDE > fb.height {
        return;
    }
    for y in y0..y0 + SIDE {
        for x in x0..x0 + SIDE {
            let at = (u64::from(y) * u64::from(fb.stride) + u64::from(x)) * 4;
            if at + 4 <= fb.memory.size {
                // SAFETY: inside the framebuffer the loader described, which stays identity
                // mapped until the kernel switches to its own tables.
                unsafe { ((fb.memory.base + at) as *mut u32).write_volatile(u32::MAX) };
            }
        }
    }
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
        // A panic takes the screen back from whoever holds it.
        set_handed_over(false);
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
        // A panic takes the screen back from whoever holds it.
        set_handed_over(false);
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
