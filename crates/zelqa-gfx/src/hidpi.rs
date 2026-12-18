// SPDX-License-Identifier: Apache-2.0
//! Integer HiDPI scaling for fonts, vector paths, images and layers.
//!
//! Every operation multiplies by a whole-number factor, so a scene rendered at
//! 1x and 2x has the same coordinates and pixels on host, x86-64 and AArch64.

use crate::compositor::Layer;
use crate::vector::Path;
use crate::{Rect, Style};

/// Largest accepted HiDPI factor.
pub const MAX_FACTOR: u32 = 8;

/// A validated integer HiDPI factor (1x..=8x).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale(u32);

impl Scale {
    /// Creates a scale for `factor`, or `None` when it is 0 or above [`MAX_FACTOR`].
    pub const fn new(factor: u32) -> Option<Self> {
        if factor == 0 || factor > MAX_FACTOR {
            None
        } else {
            Some(Scale(factor))
        }
    }

    pub const fn factor(self) -> u32 {
        self.0
    }

    /// Scales a length in pixels, saturating at the `i32` limits.
    pub fn length(self, v: i32) -> i32 {
        let scaled = i64::from(v) * i64::from(self.0);
        scaled.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }

    /// Scales a rectangle's position and size.
    pub fn rect(self, r: Rect) -> Rect {
        Rect::new(
            self.length(r.x),
            self.length(r.y),
            self.length(r.w),
            self.length(r.h),
        )
    }

    /// Scales a text style's em size for this display factor.
    pub fn style(self, style: &Style) -> Style {
        style.scaled(self.0)
    }

    /// Returns a copy of `path` scaled to physical pixels.
    pub fn path(self, path: &Path) -> Path {
        path.scaled(self.0 as i32)
    }

    /// Scales an RGBA image with nearest-neighbour sampling.
    pub fn image(self, image: &zelqa_png::Image) -> Option<zelqa_png::Image> {
        image.scaled(self.0)
    }

    /// Scales a layer to physical pixels: each logical pixel becomes a
    /// `factor × factor` block and the layer position moves with it.
    /// Opacity and visibility are kept.
    pub fn layer(self, src: &Layer) -> Option<Layer> {
        let f = self.0;
        let width = u32::try_from(src.width()).ok()?.checked_mul(f)?;
        let height = u32::try_from(src.height()).ok()?.checked_mul(f)?;
        let mut dst = Layer::new(width, height)?;
        let (x, y) = src.position();
        dst.set_position(self.length(x), self.length(y));
        dst.set_opacity(src.opacity());
        dst.set_visible(src.is_visible());
        let sw = src.width() as usize;
        let sh = src.height() as usize;
        let dw = dst.width() as usize;
        let f = f as usize;
        let src_px = src.pixels();
        let dst_px = dst.pixels_mut();
        for y in 0..sh {
            for x in 0..sw {
                let px = src_px[y * sw + x];
                let dx = x * f;
                let dy = y * f;
                for yy in 0..f {
                    let row = (dy + yy) * dw;
                    for xx in 0..f {
                        dst_px[row + dx + xx] = px;
                    }
                }
            }
        }
        Some(dst)
    }
}
