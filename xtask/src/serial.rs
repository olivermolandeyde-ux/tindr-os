// SPDX-License-Identifier: Apache-2.0
//! Serial console decoding: splits raw bytes into lines, strips terminal escape sequences, and
//! recognises `ZELQA-TEST:` result markers.

/// A test result reported by the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marker {
    Pass(String),
    Fail { name: String, detail: String },
}

const PREFIX: &str = "ZELQA-TEST: ";

/// Finds a result marker in one cleaned line.
pub fn parse_marker(line: &str) -> Option<Marker> {
    let at = line.find(PREFIX)?;
    let rest = &line[at + PREFIX.len()..];
    let (verdict, rest) = rest.split_once(' ')?;
    let mut parts = rest.trim_end().splitn(2, char::is_whitespace);
    let name = parts.next().filter(|n| !n.is_empty())?.to_string();
    let valid_name = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c));
    if !valid_name {
        return None;
    }
    match verdict {
        "PASS" => Some(Marker::Pass(name)),
        "FAIL" => Some(Marker::Fail {
            name,
            detail: parts.next().unwrap_or("").trim().to_string(),
        }),
        _ => None,
    }
}

/// Incremental line splitter with ANSI/VT100 escape stripping.
#[derive(Debug, Default)]
pub struct LineDecoder {
    line: Vec<u8>,
    esc: EscState,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum EscState {
    #[default]
    Text,
    Esc,
    Csi,
}

impl LineDecoder {
    /// Feeds raw bytes; returns every completed (cleaned) line.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        for &b in bytes {
            match self.esc {
                EscState::Esc => {
                    self.esc = if b == b'[' {
                        EscState::Csi
                    } else {
                        EscState::Text
                    };
                }
                EscState::Csi => {
                    if (0x40..=0x7E).contains(&b) {
                        self.esc = EscState::Text;
                    }
                }
                EscState::Text => match b {
                    0x1B => self.esc = EscState::Esc,
                    b'\n' => out.push(self.take()),
                    b'\t' => self.line.push(b),
                    0x00..=0x1F | 0x7F => {}
                    _ => self.line.push(b),
                },
            }
        }
        out
    }

    /// Returns any unterminated trailing text.
    pub fn flush(&mut self) -> Option<String> {
        (!self.line.is_empty()).then(|| self.take())
    }

    fn take(&mut self) -> String {
        let s: String = String::from_utf8_lossy(&self.line)
            .chars()
            .filter(|&c| !c.is_control() || c == '\t')
            .collect();
        let s = s.trim_end().to_string();
        self.line.clear();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        assert_eq!(
            parse_marker("ZELQA-TEST: PASS boot"),
            Some(Marker::Pass("boot".into()))
        );
        assert_eq!(
            parse_marker("xx ZELQA-TEST: PASS boot  "),
            Some(Marker::Pass("boot".into()))
        );
        assert_eq!(
            parse_marker("ZELQA-TEST: FAIL boot (crc mismatch)"),
            Some(Marker::Fail {
                name: "boot".into(),
                detail: "(crc mismatch)".into()
            })
        );
        assert_eq!(parse_marker("ZELQA-TEST: PASS"), None);
        assert_eq!(parse_marker("ZELQA-TEST: MAYBE boot"), None);
        assert_eq!(parse_marker("ZELQA-TEST: PASS b\u{e6}d"), None);
        assert_eq!(parse_marker("ZELQA-TEST:PASS boot"), None);
        assert_eq!(parse_marker("nothing here"), None);
    }

    #[test]
    fn strips_escapes_and_splits_across_feeds() {
        let mut d = LineDecoder::default();
        let mut lines = d.feed(b"\x1b[2J\x1b[01;01HZELQA-TE");
        assert!(lines.is_empty());
        lines = d.feed(b"ST: \x1b[0m\x1b[37m\x1b[40mPASS boot\r\nnext");
        assert_eq!(lines, vec!["ZELQA-TEST: PASS boot".to_string()]);
        assert_eq!(d.flush(), Some("next".into()));
        assert_eq!(d.flush(), None);
    }

    #[test]
    fn invalid_utf8_is_lossy_not_fatal() {
        let mut d = LineDecoder::default();
        let lines = d.feed(b"Bl\xe5b\xe6r\n");
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("Bl"));
    }

    /// Random byte streams must never panic and never produce control characters.
    #[test]
    fn fuzz_decoder() {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut d = LineDecoder::default();
        for _ in 0..2000 {
            let chunk: Vec<u8> = (0..(x % 64))
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as u8
                })
                .collect();
            for line in d.feed(&chunk) {
                assert!(!line.chars().any(|c| c.is_control() && c != '\t'));
                let _ = parse_marker(&line);
            }
        }
    }
}
