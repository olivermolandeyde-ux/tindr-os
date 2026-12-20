// SPDX-License-Identifier: Apache-2.0
//! M18 T7: decodes the first-party JPEG fixtures inside the kernel and logs
//! their dimensions, checksums and selected pixels. xtask compares these
//! lines with its own host decode of the same files.

use zelqa_jpeg::{Image, decode};

fn log_fixture(name: &str, bytes: &[u8]) -> Result<(), &'static str> {
    let image = decode(bytes).map_err(|_| "JPEG fixture did not decode in the kernel")?;
    if image.width == 0 || image.height == 0 {
        return Err("JPEG fixture decoded to an empty image");
    }
    let pixel = |x: u32, y: u32| -> u32 {
        image.pixel(x, y).map_or(0, |p| {
            (u32::from(p.r) << 16) | (u32::from(p.g) << 8) | u32::from(p.b)
        })
    };
    let w = image.width;
    let h = image.height;
    let checksum = image.checksum();
    crate::log::serial_line(format_args!(
        "media-jpeg: {name} {w}x{h} checksum={checksum:08x} p00={:06x} pm={:06x} pz={:06x}",
        pixel(0, 0),
        pixel(w / 2, h / 2),
        pixel(w - 1, h - 1)
    ));
    image.pixels_ok()
}

/// Small helper trait so the fixture logger keeps one expression; checks that
/// the full pixel buffer matches the advertised dimensions.
trait PixelCheck {
    fn pixels_ok(&self) -> Result<(), &'static str>;
}

impl PixelCheck for Image {
    fn pixels_ok(&self) -> Result<(), &'static str> {
        if self.pixels.len() as u64 != u64::from(self.width) * u64::from(self.height) {
            return Err("JPEG pixel count does not match the dimensions");
        }
        Ok(())
    }
}

/// Decodes the demo, gray and full fixtures, rejects a truncated JPEG and
/// returns success; the serial log carries the values xtask checks.
pub fn test_media() -> Result<(), &'static str> {
    log_fixture("demo", include_bytes!("../../assets/jpeg/zelqa-demo.jpg"))?;
    log_fixture("gray", include_bytes!("../../assets/jpeg/zelqa-gray.jpg"))?;
    log_fixture("full", include_bytes!("../../assets/jpeg/zelqa-full.jpg"))?;
    let truncated = [0xffu8, 0xd8, 0xff, 0xdb, 0x00];
    if decode(&truncated).is_ok() {
        return Err("a truncated JPEG was accepted");
    }
    Ok(())
}
