// SPDX-License-Identifier: Apache-2.0
//! The M0 test screen: a deterministic picture drawn by Tindr's own code.
//!
//! The same function runs in the guest (to draw and read back via GOP) and on the host (to prove
//! the committed golden PNG is exactly this picture). Integer math only, so both sides agree to
//! the bit.

/// Resolution the test app selects through GOP.
pub const WIDTH: u32 = 800;
pub const HEIGHT: u32 = 600;

/// Calm Nordic palette for the bar strip (slate, fjord, moss, birch, lingonberry, cloudberry,
/// heather, snow).
const BARS: [[u8; 3]; 8] = [
    [0x2B, 0x33, 0x3B],
    [0x2F, 0x6F, 0x8F],
    [0x5B, 0x7F, 0x4A],
    [0xE8, 0xE2, 0xD4],
    [0xB2, 0x2E, 0x3A],
    [0xE8, 0x9F, 0x3C],
    [0x7A, 0x5C, 0x8E],
    [0xF7, 0xF8, 0xF9],
];
const DARK: [u8; 3] = [0x16, 0x1C, 0x22];
const LIGHT: [u8; 3] = [0x22, 0x2A, 0x33];
const ACCENT: [u8; 3] = [0xD9, 0xE7, 0xF0];
const LINE: [u8; 3] = [0xE8, 0x9F, 0x3C];

/// RGB colour of pixel (x, y) on a `w` x `h` screen.
pub fn pixel(x: u32, y: u32, w: u32, h: u32) -> [u8; 3] {
    let (w, h) = (w.max(2), h.max(2));
    let band = h / 6;
    if y < band {
        return BARS[(x * 8 / w) as usize % 8];
    }
    if y >= h - band {
        // Horizontal gradient, red rising left to right, blue falling, green by row.
        let r = (x * 255 / (w - 1)) as u8;
        let g = ((y - (h - band)) * 255 / band.max(1)) as u8;
        return [r, g / 2, 255 - r];
    }
    let (cx, cy) = (w as i64 / 2, h as i64 / 2);
    let (dx, dy) = (x as i64 - cx, y as i64 - cy);
    let radius = (h / 5) as i64;
    let d2 = dx * dx + dy * dy;
    if d2 <= radius * radius && d2 >= (radius - 6) * (radius - 6) {
        return ACCENT; // ring
    }
    if (x as i64 - y as i64 - (cx - cy)).abs() <= 1 {
        return LINE; // diagonal through the centre
    }
    if ((x / 40) + (y / 40)).is_multiple_of(2) {
        DARK
    } else {
        LIGHT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions() {
        assert_eq!(pixel(0, 0, WIDTH, HEIGHT), BARS[0]);
        assert_eq!(pixel(WIDTH - 1, 0, WIDTH, HEIGHT), BARS[7]);
        assert_eq!(pixel(0, HEIGHT - 1, WIDTH, HEIGHT)[0], 0);
        assert_eq!(pixel(WIDTH - 1, HEIGHT - 1, WIDTH, HEIGHT)[0], 255);
        assert_eq!(
            pixel(WIDTH / 2 + HEIGHT / 5 - 2, HEIGHT / 2, WIDTH, HEIGHT),
            ACCENT
        );
        assert_eq!(pixel(WIDTH / 2, HEIGHT / 2, WIDTH, HEIGHT), LINE);
    }

    #[test]
    fn rich_enough_for_screen_checks() {
        extern crate std;
        let mut colours = std::vec::Vec::new();
        for y in (0..HEIGHT).step_by(3) {
            for x in (0..WIDTH).step_by(3) {
                let p = pixel(x, y, WIDTH, HEIGHT);
                if !colours.contains(&p) {
                    colours.push(p);
                }
            }
        }
        assert!(colours.len() > 100, "{} colours", colours.len());
    }

    #[test]
    fn total_for_odd_sizes() {
        for (w, h) in [(0u32, 0u32), (1, 1), (3, 7), (1920, 1080)] {
            for (x, y) in [(0, 0), (w.saturating_sub(1), h.saturating_sub(1))] {
                let _ = pixel(x, y, w, h);
            }
        }
    }
}
