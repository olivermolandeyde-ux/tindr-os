// SPDX-License-Identifier: Apache-2.0
//! UTF-8 <-> UCS-2 conversion for UEFI text protocols.
//!
//! UEFI text output takes NUL-terminated UCS-2. Tindr keeps text in UTF-8 everywhere and
//! converts at the firmware boundary. Characters outside the Basic Multilingual Plane cannot be
//! represented in UCS-2 and become U+FFFD. `\n` is expanded to `\r\n` for the console.

/// Replacement character used for anything UCS-2 cannot carry.
pub const REPLACEMENT: u16 = 0xFFFD;

/// Encodes a `&str` into NUL-terminated UCS-2 chunks that fit a fixed buffer.
#[derive(Debug, Clone)]
pub struct ChunkEncoder<'a> {
    rest: core::str::Chars<'a>,
    pending_lf: bool,
}

impl<'a> ChunkEncoder<'a> {
    pub fn new(s: &'a str) -> Self {
        Self {
            rest: s.chars(),
            pending_lf: false,
        }
    }

    /// Fills `buf` with the next chunk, always NUL-terminated.
    ///
    /// Returns the number of UCS-2 units written (excluding the NUL), or `None` when the input is
    /// exhausted. `buf` must have room for at least two units (one character plus NUL); smaller
    /// buffers yield `None`.
    pub fn next_chunk(&mut self, buf: &mut [u16]) -> Option<usize> {
        if buf.len() < 2 {
            return None;
        }
        let cap = buf.len() - 1;
        let mut n = 0;
        while n < cap {
            if self.pending_lf {
                buf[n] = u16::from(b'\n');
                n += 1;
                self.pending_lf = false;
                continue;
            }
            let Some(c) = self.rest.next() else { break };
            if c == '\n' {
                buf[n] = u16::from(b'\r');
                n += 1;
                self.pending_lf = true;
            } else {
                buf[n] = encode_char(c);
                n += 1;
            }
        }
        buf[n] = 0;
        if n == 0 { None } else { Some(n) }
    }
}

/// Maps one Unicode scalar to a UCS-2 unit.
pub fn encode_char(c: char) -> u16 {
    let v = c as u32;
    if v <= 0xFFFF { v as u16 } else { REPLACEMENT }
}

/// Decodes UCS-2 units (stopping at the first NUL) into chars. Lone surrogates become U+FFFD.
pub fn decode(units: &[u16]) -> impl Iterator<Item = char> + '_ {
    units
        .iter()
        .take_while(|&&u| u != 0)
        .map(|&u| char::from_u32(u32::from(u)).unwrap_or(char::REPLACEMENT_CHARACTER))
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::string::String;
    use std::vec::Vec;

    fn encode_all(s: &str, chunk: usize) -> Vec<u16> {
        let mut enc = ChunkEncoder::new(s);
        let mut buf = std::vec![0xAAAAu16; chunk];
        let mut out = Vec::new();
        while let Some(n) = enc.next_chunk(&mut buf) {
            assert_eq!(buf[n], 0, "chunk must be NUL-terminated");
            assert!(!buf[..n].contains(&0));
            out.extend_from_slice(&buf[..n]);
        }
        out
    }

    #[test]
    fn norwegian_letters_round_trip() {
        let s = "Blåbærsyltetøy æøå ÆØÅ";
        let units = encode_all(s, 64);
        assert_eq!(units.len(), s.chars().count());
        assert_eq!(units[2], 0x00E5); // å
        assert_eq!(units[4], 0x00E6); // æ
        let back: String = decode(&units).collect();
        assert_eq!(back, s);
    }

    #[test]
    fn newline_expands_even_across_chunks() {
        for chunk in 2..8 {
            assert_eq!(
                encode_all("a\nb", chunk),
                [0x61, 0x0D, 0x0A, 0x62],
                "chunk {chunk}"
            );
        }
    }

    #[test]
    fn non_bmp_is_replaced() {
        assert_eq!(encode_all("x🦀y", 16), [0x78, REPLACEMENT, 0x79]);
    }

    #[test]
    fn tiny_buffer_and_empty_input() {
        let mut buf = [0u16; 1];
        assert_eq!(ChunkEncoder::new("abc").next_chunk(&mut buf), None);
        let mut buf = [0u16; 4];
        assert_eq!(ChunkEncoder::new("").next_chunk(&mut buf), None);
    }

    #[test]
    fn decode_stops_at_nul_and_replaces_surrogates() {
        let back: String = decode(&[0x41, 0xD800, 0x42, 0, 0x43]).collect();
        assert_eq!(back, "A\u{FFFD}B");
    }

    /// Randomised round trip ("fuzz") over BMP strings with many chunk sizes.
    #[test]
    fn fuzz_round_trip() {
        let mut rng = crate::memmap::tests::XorShift(0x1234_5678_9abc_def1);
        for _ in 0..2000 {
            let len = (rng.next() % 40) as usize;
            let s: String = (0..len)
                .map(|_| {
                    loop {
                        let v = (rng.next() % 0x1_0000) as u32;
                        if let Some(c) = char::from_u32(v).filter(|&c| c != '\0' && c != '\r') {
                            break c;
                        }
                    }
                })
                .collect();
            let chunk = 2 + (rng.next() % 20) as usize;
            let units = encode_all(&s, chunk);
            let back: String = decode(&units).collect::<String>().replace("\r\n", "\n");
            assert_eq!(back, s);
        }
    }
}
