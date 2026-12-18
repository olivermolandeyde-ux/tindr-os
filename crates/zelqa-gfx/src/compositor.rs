// SPDX-License-Identifier: Apache-2.0
//! Layer compositing with damage tracking and vsync-gated presentation (M10 T4).
//!
//! A [`Compositor`] owns a stack of [`Layer`]s (`0x00RRGGBB` pixels with a
//! uniform opacity), tracks damaged rectangles and produces `ready` damage.
//! [`Compositor::composite`] repaints only the pending damage rectangles into a
//! [`Canvas`], and [`Compositor::present`] hands the ready rectangles to a
//! backend at most once per vsync interval; frames drawn earlier are coalesced.
//! [`Compositor::present_now`] forces an immediate flush for one-shot screens
//! and the last frame of an animation.
//!
//! All arithmetic is integer, so the host and both firmware targets draw the
//! same pixels. A compositor created with [`Compositor::new`] fills damaged
//! pixels with its background colour before painting layers; the overlay mode
//! [`Compositor::overlay`] keeps whatever the caller drew in the canvas under
//! the layers; in overlay mode the caller must repaint the base under a moved,
//! removed or opacity-changed layer.

use alloc::vec::Vec;

use crate::{Canvas, Color, Rect, rgb};

/// Maximum pending or ready damage rectangles before the tracker falls back to
/// a full-screen rectangle. Small enough to live in the screen state without a heap.
pub const MAX_DAMAGE_RECTS: usize = 16;
/// Default frame interval for 60 Hz presentation, in microseconds.
pub const FRAME_INTERVAL_US: u64 = 16_666;

/// A clipped list of damage rectangles, merged when they touch or overlap.
#[derive(Debug, Clone)]
pub struct DamageTracker {
    width: i32,
    height: i32,
    rects: [Rect; MAX_DAMAGE_RECTS],
    len: usize,
    full: bool,
}

impl DamageTracker {
    /// Creates an empty tracker clipped to a `width` x `height` surface.
    pub fn new(width: i32, height: i32) -> Self {
        DamageTracker {
            width: width.max(0),
            height: height.max(0),
            rects: [Rect::new(0, 0, 0, 0); MAX_DAMAGE_RECTS],
            len: 0,
            full: false,
        }
    }

    /// Clears all tracked damage.
    pub fn clear(&mut self) {
        self.len = 0;
        self.full = false;
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Number of rectangles currently tracked.
    pub fn len(&self) -> usize {
        self.len
    }

    /// The tracked rectangles, clipped to the surface.
    pub fn rects(&self) -> &[Rect] {
        &self.rects[..self.len]
    }

    fn clip(&self, r: Rect) -> Option<Rect> {
        if r.w <= 0 || r.h <= 0 {
            return None;
        }
        let x0 = i64::from(r.x).max(0);
        let y0 = i64::from(r.y).max(0);
        let x1 = (i64::from(r.x) + i64::from(r.w)).min(i64::from(self.width));
        let y1 = (i64::from(r.y) + i64::from(r.h)).min(i64::from(self.height));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(Rect::new(
            x0 as i32,
            y0 as i32,
            (x1 - x0) as i32,
            (y1 - y0) as i32,
        ))
    }

    /// Adds a rectangle, clipping it to the surface and merging touching or
    /// overlapping rectangles. If merging would exceed [`MAX_DAMAGE_RECTS`],
    /// the whole surface becomes damaged.
    pub fn mark(&mut self, rect: Rect) {
        if self.full {
            return;
        }
        let Some(mut merged) = self.clip(rect) else {
            return;
        };
        let mut i = 0;
        while i < self.len {
            if touches(merged, self.rects[i]) {
                merged = union(merged, self.rects[i]);
                self.rects[i] = self.rects[self.len - 1];
                self.len -= 1;
                i = 0;
            } else {
                i += 1;
            }
        }
        if self.len < MAX_DAMAGE_RECTS {
            self.rects[self.len] = merged;
            self.len += 1;
        } else {
            self.rects[0] = Rect::new(0, 0, self.width, self.height);
            self.len = 1;
            self.full = true;
        }
    }

    /// Marks the whole surface.
    pub fn mark_all(&mut self) {
        self.rects[0] = Rect::new(0, 0, self.width, self.height);
        self.len = 1;
        self.full = true;
    }

    /// Bounding rectangle of all damage, if any.
    pub fn bounds(&self) -> Option<Rect> {
        let first = *self.rects.first()?;
        if self.len == 0 {
            return None;
        }
        let mut b = first;
        for &r in &self.rects[1..self.len] {
            b = union(b, r);
        }
        Some(b)
    }

    /// Moves all rectangles into `dst`, merging with its existing damage, and
    /// clears this tracker.
    pub fn drain_into(&mut self, dst: &mut DamageTracker) {
        for i in 0..self.len {
            dst.mark(self.rects[i]);
        }
        self.clear();
    }
}

fn touches(a: Rect, b: Rect) -> bool {
    let ax1 = i64::from(a.x) + i64::from(a.w);
    let ay1 = i64::from(a.y) + i64::from(a.h);
    let bx1 = i64::from(b.x) + i64::from(b.w);
    let by1 = i64::from(b.y) + i64::from(b.h);
    i64::from(a.x) <= bx1 && i64::from(b.x) <= ax1 && i64::from(a.y) <= by1 && i64::from(b.y) <= ay1
}

fn union(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (i64::from(a.x) + i64::from(a.w)).max(i64::from(b.x) + i64::from(b.w));
    let y1 = (i64::from(a.y) + i64::from(a.h)).max(i64::from(b.y) + i64::from(b.h));
    Rect::new(
        x0,
        y0,
        (x1 - i64::from(x0)) as i32,
        (y1 - i64::from(y0)) as i32,
    )
}

/// A surface composited above the background: opaque `0x00RRGGBB` pixels, its
/// position on screen, a uniform opacity and a visibility flag.
#[derive(Debug, Clone)]
pub struct Layer {
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    opacity: u8,
    visible: bool,
    pixels: Vec<u32>,
}

impl Layer {
    /// Allocates a transparent-black layer, or `None` for a zero size or a
    /// failed allocation.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let w = i32::try_from(width).ok()?;
        let h = i32::try_from(height).ok()?;
        if w <= 0 || h <= 0 {
            return None;
        }
        let n = (w as usize).checked_mul(h as usize)?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(n).ok()?;
        pixels.resize(n, 0);
        Some(Layer {
            width: w,
            height: h,
            x: 0,
            y: 0,
            opacity: 255,
            visible: true,
            pixels,
        })
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    /// Position of the layer's top-left corner on the screen.
    pub fn position(&self) -> (i32, i32) {
        (self.x, self.y)
    }

    pub fn opacity(&self) -> u8 {
        self.opacity
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Screen-space rectangle of the layer.
    pub fn screen_rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.width, self.height)
    }

    pub fn set_position(&mut self, x: i32, y: i32) {
        self.x = x;
        self.y = y;
    }

    pub fn set_opacity(&mut self, opacity: u8) {
        self.opacity = opacity;
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        &mut self.pixels
    }

    /// Fills the whole layer with `color` (opaque pixels).
    pub fn fill(&mut self, color: Color) {
        self.pixels.fill(rgb(color));
    }

    /// Clears the layer to black (`0x000000`).
    pub fn clear(&mut self) {
        self.pixels.fill(0);
    }

    /// A [`Canvas`] view over the layer's pixels for drawing its content.
    pub fn canvas(&mut self) -> Option<Canvas<'_>> {
        Canvas::new(&mut self.pixels, self.width as u32, self.height as u32)
    }
}

/// Presentation statistics from the vsync gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VsyncStats {
    pub interval_us: u64,
    pub presented: u64,
    pub coalesced: u64,
    pub late: u64,
    pub next_deadline_us: u64,
}

/// A 60 Hz-style frame gate driven by a caller-supplied monotonic clock in
/// microseconds. It only paces presentation; it does not sleep.
#[derive(Debug, Clone, Copy)]
pub struct Vsync {
    interval_us: u64,
    next_deadline_us: u64,
    started: bool,
    presented: u64,
    coalesced: u64,
    late: u64,
}

impl Vsync {
    /// `interval_us` of zero is treated as one microsecond.
    pub fn new(interval_us: u64) -> Self {
        Vsync {
            interval_us: interval_us.max(1),
            next_deadline_us: 0,
            started: false,
            presented: 0,
            coalesced: 0,
            late: 0,
        }
    }

    /// Whether a frame may be presented at `now_us`.
    pub fn due(&self, now_us: u64) -> bool {
        now_us >= self.next_deadline_us
    }

    /// Counts a frame that waited for the next vsync and was merged into a later one.
    pub fn note_coalesced(&mut self) {
        self.coalesced += 1;
    }

    /// Records a presentation at `now_us` and schedules the next deadline one
    /// interval later. A presentation that arrives more than one interval
    /// after the missed deadline counts as late.
    pub fn commit(&mut self, now_us: u64) {
        if self.started && now_us > self.next_deadline_us.saturating_add(self.interval_us) {
            self.late += 1;
        }
        self.next_deadline_us = now_us.saturating_add(self.interval_us);
        self.started = true;
        self.presented += 1;
    }

    /// Records an immediate, forced presentation (ignores the deadline).
    pub fn force(&mut self, now_us: u64) {
        self.next_deadline_us = now_us.saturating_add(self.interval_us);
        self.started = true;
        self.presented += 1;
    }

    /// Re-aligns the deadline after an idle period, without counting a frame.
    pub fn reset(&mut self, now_us: u64) {
        self.next_deadline_us = now_us.saturating_add(self.interval_us);
        self.started = true;
    }

    pub fn stats(&self) -> VsyncStats {
        VsyncStats {
            interval_us: self.interval_us,
            presented: self.presented,
            coalesced: self.coalesced,
            late: self.late,
            next_deadline_us: self.next_deadline_us,
        }
    }
}

/// A layer stack with damage tracking and a vsync-gated presentation front.
#[derive(Debug)]
pub struct Compositor {
    width: i32,
    height: i32,
    layers: Vec<Layer>,
    background: Option<Color>,
    pending: DamageTracker,
    ready: DamageTracker,
    vsync: Vsync,
    frames: u64,
    composite_count: u64,
}

impl Compositor {
    /// A compositor that fills damaged pixels with black before drawing layers.
    pub fn new(width: i32, height: i32) -> Option<Self> {
        Self::with_background(width, height, Some(Color::rgb(0, 0, 0)))
    }

    /// A compositor that keeps the caller's canvas pixels under its layers.
    pub fn overlay(width: i32, height: i32) -> Option<Self> {
        Self::with_background(width, height, None)
    }

    fn with_background(width: i32, height: i32, background: Option<Color>) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        Some(Compositor {
            width,
            height,
            layers: Vec::new(),
            background,
            pending: DamageTracker::new(width, height),
            ready: DamageTracker::new(width, height),
            vsync: Vsync::new(FRAME_INTERVAL_US),
            frames: 0,
            composite_count: 0,
        })
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    /// Background colour, or `None` in overlay mode.
    pub fn background(&self) -> Option<Color> {
        self.background
    }

    /// Changes the background colour. The next composition repaints all layers.
    pub fn set_background(&mut self, background: Option<Color>) {
        self.background = background;
        self.pending.mark_all();
    }

    /// Number of times [`Self::composite`] processed damage.
    pub fn composite_count(&self) -> u64 {
        self.composite_count
    }

    /// Number of layer frames that reached the front.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn vsync(&self) -> &Vsync {
        &self.vsync
    }

    pub fn vsync_mut(&mut self) -> &mut Vsync {
        &mut self.vsync
    }

    /// Pending damage not yet composited into the canvas.
    pub fn pending(&self) -> &[Rect] {
        self.pending.rects()
    }

    /// Damage already composited into the canvas and waiting for presentation.
    pub fn ready(&self) -> &[Rect] {
        self.ready.rects()
    }

    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    pub fn layer(&self, index: usize) -> Option<&Layer> {
        self.layers.get(index)
    }

    pub fn layer_mut(&mut self, index: usize) -> Option<&mut Layer> {
        self.layers.get_mut(index)
    }

    /// Appends a layer on top of the stack and marks its rectangle damaged.
    pub fn add_layer(&mut self, layer: Layer) -> usize {
        let rect = layer.screen_rect();
        self.layers.push(layer);
        self.pending.mark(rect);
        self.layers.len() - 1
    }

    /// Removes and returns a layer, marking the area it covered damaged.
    pub fn remove_layer(&mut self, index: usize) -> Option<Layer> {
        if index >= self.layers.len() {
            return None;
        }
        let rect = self.layers[index].screen_rect();
        self.pending.mark(rect);
        Some(self.layers.remove(index))
    }

    /// Moves a layer and marks both its old and new position damaged.
    pub fn move_layer(&mut self, index: usize, x: i32, y: i32) -> bool {
        let Some(layer) = self.layers.get_mut(index) else {
            return false;
        };
        let old = layer.screen_rect();
        layer.set_position(x, y);
        let new = layer.screen_rect();
        self.pending.mark(old);
        self.pending.mark(new);
        true
    }

    /// Changes a layer's opacity and marks its rectangle damaged.
    pub fn set_layer_opacity(&mut self, index: usize, opacity: u8) -> bool {
        let Some(layer) = self.layers.get_mut(index) else {
            return false;
        };
        layer.set_opacity(opacity);
        let rect = layer.screen_rect();
        self.pending.mark(rect);
        true
    }

    /// Shows or hides a layer and marks its rectangle damaged.
    pub fn set_layer_visible(&mut self, index: usize, visible: bool) -> bool {
        let Some(layer) = self.layers.get_mut(index) else {
            return false;
        };
        layer.set_visible(visible);
        let rect = layer.screen_rect();
        self.pending.mark(rect);
        true
    }

    /// Marks a layer's screen rectangle damaged (use after editing its pixels).
    pub fn invalidate_layer(&mut self, index: usize) -> bool {
        let Some(layer) = self.layers.get(index) else {
            return false;
        };
        let rect = layer.screen_rect();
        self.pending.mark(rect);
        true
    }

    /// Marks `rect` damaged, clipped to the compositor.
    pub fn mark_damage(&mut self, rect: Rect) {
        self.pending.mark(rect);
    }

    /// Marks the whole surface damaged.
    pub fn mark_all(&mut self) {
        self.pending.mark_all();
    }

    /// Repaints all pending damage in `canvas` (background when set, then
    /// layers bottom to top) and moves the pending rectangles to `ready`.
    /// Returns `true` when there was pending damage.
    pub fn composite(&mut self, canvas: &mut Canvas<'_>) -> bool {
        if self.pending.is_empty() {
            return false;
        }
        let n = self.pending.len().min(MAX_DAMAGE_RECTS);
        let mut rects = [Rect::new(0, 0, 0, 0); MAX_DAMAGE_RECTS];
        rects[..n].copy_from_slice(&self.pending.rects()[..n]);
        let (cw, ch) = (canvas.width(), canvas.height());
        for rect in &rects[..n] {
            let x0 = rect.x.max(0);
            let y0 = rect.y.max(0);
            let x1 = (i64::from(rect.x) + i64::from(rect.w)).min(i64::from(cw)) as i32;
            let y1 = (i64::from(rect.y) + i64::from(rect.h)).min(i64::from(ch)) as i32;
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            if let Some(bg) = self.background {
                canvas.fill_rect(Rect::new(x0, y0, x1 - x0, y1 - y0), bg);
            }
            for layer in &self.layers {
                if !layer.visible || layer.opacity == 0 {
                    continue;
                }
                let sr = layer.screen_rect();
                let ix0 = x0.max(sr.x);
                let iy0 = y0.max(sr.y);
                let ix1 = x1.min(sr.x.saturating_add(sr.w));
                let iy1 = y1.min(sr.y.saturating_add(sr.h));
                if ix1 <= ix0 || iy1 <= iy0 {
                    continue;
                }
                let lw = layer.width as usize;
                for y in iy0..iy1 {
                    let row = (y - sr.y) as usize * lw;
                    for x in ix0..ix1 {
                        let src = layer.pixels[row + (x - sr.x) as usize];
                        let color = Color::rgb((src >> 16) as u8, (src >> 8) as u8, src as u8);
                        canvas.blend(x, y, color, layer.opacity);
                    }
                }
            }
        }
        self.pending.drain_into(&mut self.ready);
        self.composite_count += 1;
        true
    }

    /// Presents the ready damage through `flush` if the vsync deadline has
    /// been reached. If the frame is too early it is coalesced, the ready
    /// damage stays queued and `false` is returned.
    pub fn present(&mut self, now_us: u64, mut flush: impl FnMut(&[Rect])) -> bool {
        if self.ready.is_empty() {
            return false;
        }
        if !self.vsync.due(now_us) {
            self.vsync.note_coalesced();
            return false;
        }
        flush(self.ready.rects());
        self.ready.clear();
        self.vsync.commit(now_us);
        self.frames += 1;
        true
    }

    /// Presents the ready damage immediately, regardless of the vsync
    /// deadline, and realigns the deadline to `now_us`.
    pub fn present_now(&mut self, now_us: u64, mut flush: impl FnMut(&[Rect])) -> bool {
        if self.ready.is_empty() {
            return false;
        }
        flush(self.ready.rects());
        self.ready.clear();
        self.vsync.force(now_us);
        self.frames += 1;
        true
    }
}

#[cfg(test)]
#[path = "compositor_tests.rs"]
mod tests;
