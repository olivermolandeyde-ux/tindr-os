// SPDX-License-Identifier: Apache-2.0
//! Binary PPM (P6) images as produced by QEMU `screendump`, and golden-image comparison.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    /// RGB, 3 bytes per pixel, row-major.
    pub rgb: Vec<u8>,
}

fn token<'a>(data: &'a [u8], pos: &mut usize) -> Result<&'a [u8], String> {
    loop {
        while *pos < data.len() && data[*pos].is_ascii_whitespace() {
            *pos += 1;
        }
        if *pos < data.len() && data[*pos] == b'#' {
            while *pos < data.len() && data[*pos] != b'\n' {
                *pos += 1;
            }
            continue;
        }
        break;
    }
    let start = *pos;
    while *pos < data.len() && !data[*pos].is_ascii_whitespace() {
        *pos += 1;
    }
    if start == *pos {
        Err("truncated PPM header".into())
    } else {
        Ok(&data[start..*pos])
    }
}

fn number(data: &[u8], pos: &mut usize) -> Result<usize, String> {
    let t = token(data, pos)?;
    std::str::from_utf8(t)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "bad number in PPM header".to_string())
}

impl Image {
    pub fn parse_ppm(data: &[u8]) -> Result<Self, String> {
        let mut pos = 0;
        if token(data, &mut pos)? != b"P6" {
            return Err("not a binary PPM (P6)".into());
        }
        let width = number(data, &mut pos)?;
        let height = number(data, &mut pos)?;
        let maxval = number(data, &mut pos)?;
        if maxval != 255 {
            return Err(format!("unsupported PPM maxval {maxval}"));
        }
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err(format!("unreasonable PPM size {width}x{height}"));
        }
        pos += 1; // exactly one whitespace byte after maxval
        let len = width * height * 3;
        let pixels = data
            .get(pos..pos + len)
            .ok_or("PPM pixel data is truncated")?;
        Ok(Self {
            width,
            height,
            rgb: pixels.to_vec(),
        })
    }

    #[cfg(test)]
    pub fn to_ppm(&self) -> Vec<u8> {
        let mut out = format!("P6\n{} {}\n255\n", self.width, self.height).into_bytes();
        out.extend_from_slice(&self.rgb);
        out
    }
}

/// Result of comparing an image against a golden reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub differing_pixels: usize,
    pub total_pixels: usize,
}

/// A rectangle of pixels ignored in a golden compare, in image coordinates (D40).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mask {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Mask {
    fn contains(self, x: u32, y: u32) -> bool {
        x >= self.x
            && y >= self.y
            && x < self.x.saturating_add(self.w)
            && y < self.y.saturating_add(self.h)
    }
}

/// Compares two images. A pixel differs if any channel differs by more than `channel_tolerance`.
/// Pixels inside `masks` are ignored (D40).
pub fn compare_masked(
    actual: &Image,
    golden: &Image,
    channel_tolerance: u8,
    masks: &[Mask],
) -> Result<Diff, String> {
    if (actual.width, actual.height) != (golden.width, golden.height) {
        return Err(format!(
            "size mismatch: actual {}x{}, golden {}x{}",
            actual.width, actual.height, golden.width, golden.height
        ));
    }
    let width = actual.width as u32;
    let differing_pixels = actual
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(golden.rgb.as_chunks::<3>().0)
        .enumerate()
        .filter(|(i, (a, g))| {
            let x = (*i as u32) % width;
            let y = (*i as u32) / width;
            if masks.iter().any(|m| m.contains(x, y)) {
                return false;
            }
            a.iter()
                .zip(g.iter())
                .any(|(x, y)| x.abs_diff(*y) > channel_tolerance)
        })
        .count();
    Ok(Diff {
        differing_pixels,
        total_pixels: actual.width * actual.height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: usize, h: usize, f: impl Fn(usize) -> u8) -> Image {
        Image {
            width: w,
            height: h,
            rgb: (0..w * h * 3).map(f).collect(),
        }
    }

    #[test]
    fn round_trip_with_comments() {
        let a = img(3, 2, |i| i as u8);
        assert_eq!(Image::parse_ppm(&a.to_ppm()).unwrap(), a);
        let mut commented = b"P6 # qemu\n3 2\n# x\n255\n".to_vec();
        commented.extend_from_slice(&a.rgb);
        assert_eq!(Image::parse_ppm(&commented).unwrap(), a);
    }

    #[test]
    fn rejects_bad_files() {
        assert!(Image::parse_ppm(b"P3\n1 1\n255\n").is_err());
        assert!(Image::parse_ppm(b"P6\n2 2\n255\nabc").is_err());
        assert!(Image::parse_ppm(b"P6\n1 1\n65535\n\0\0\0\0\0\0").is_err());
        assert!(Image::parse_ppm(b"").is_err());
    }

    #[test]
    fn compare_counts_pixels() {
        let g = img(4, 4, |_| 100);
        let mut a = g.clone();
        a.rgb[0] = 103; // pixel 0, within tolerance 3
        a.rgb[5] = 200; // pixel 1
        a.rgb[47] = 0; // pixel 15
        assert_eq!(compare_masked(&a, &g, 3, &[]).unwrap().differing_pixels, 2);
        assert_eq!(compare_masked(&a, &g, 0, &[]).unwrap().differing_pixels, 3);
        assert!(compare_masked(&img(2, 2, |_| 0), &g, 0, &[]).is_err());
        // A 1×1 mask over the first differing pixel leaves one difference (D40).
        let masks = [Mask {
            x: 1,
            y: 0,
            w: 1,
            h: 1,
        }];
        assert_eq!(
            compare_masked(&a, &g, 3, &masks).unwrap().differing_pixels,
            1
        );
    }

    #[test]
    fn fuzz_parse_never_panics() {
        let mut x: u64 = 0x1234_abcd_5678_ef01;
        let base = img(5, 3, |i| (i * 31) as u8).to_ppm();
        for _ in 0..3000 {
            let mut d = base.clone();
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            d.truncate((x % (base.len() as u64 + 1)) as usize);
            if !d.is_empty() {
                let i = (x >> 20) as usize % d.len();
                d[i] = (x >> 40) as u8;
            }
            let _ = Image::parse_ppm(&d);
        }
    }
}
