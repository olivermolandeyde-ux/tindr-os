// SPDX-License-Identifier: Apache-2.0
//! Minimal QEMU Machine Protocol client over a Unix socket (capabilities, commands, screendump).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

#[derive(Debug)]
pub struct Qmp {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

/// Escapes a string as a JSON string literal.
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Qmp {
    /// Connects, reads the greeting and negotiates capabilities.
    pub fn connect(path: &Path, timeout: Duration) -> Result<Self, String> {
        let stream = UnixStream::connect(path).map_err(|e| format!("QMP connect: {e}"))?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| e.to_string())?;
        let writer = stream.try_clone().map_err(|e| e.to_string())?;
        let mut qmp = Self {
            reader: BufReader::new(stream),
            writer,
        };
        let greeting = qmp.read_line()?;
        if !greeting.contains("\"QMP\"") {
            return Err(format!("unexpected QMP greeting: {greeting}"));
        }
        qmp.execute("qmp_capabilities", None)?;
        Ok(qmp)
    }

    fn read_line(&mut self) -> Result<String, String> {
        let mut line = String::new();
        let n = self
            .reader
            .read_line(&mut line)
            .map_err(|e| format!("QMP read: {e}"))?;
        if n == 0 {
            return Err("QMP connection closed".into());
        }
        Ok(line)
    }

    /// Runs a command and waits for its reply, skipping asynchronous events.
    pub fn execute(&mut self, command: &str, arguments: Option<&str>) -> Result<String, String> {
        let msg = match arguments {
            Some(a) => format!(
                "{{\"execute\":{},\"arguments\":{a}}}\n",
                json_string(command)
            ),
            None => format!("{{\"execute\":{}}}\n", json_string(command)),
        };
        self.writer
            .write_all(msg.as_bytes())
            .map_err(|e| format!("QMP write: {e}"))?;
        loop {
            let line = self.read_line()?;
            if line.contains("\"return\"") {
                return Ok(line);
            }
            if line.contains("\"error\"") {
                return Err(format!("QMP {command} failed: {}", line.trim()));
            }
            // Anything else is an event; keep reading.
        }
    }

    /// Runs a human monitor command (e.g. `info registers`) and returns its text output.
    pub fn hmp(&mut self, command_line: &str) -> Result<String, String> {
        let args = format!("{{\"command-line\":{}}}", json_string(command_line));
        let reply = self.execute("human-monitor-command", Some(&args))?;
        let start = reply
            .find("\"return\"")
            .and_then(|i| reply[i..].find(':').map(|j| i + j + 1))
            .ok_or("QMP reply without return value")?;
        Ok(json_unescape(reply[start..].trim().trim_start_matches('"')))
    }

    /// Saves the current display as a PPM file.
    pub fn screendump(&mut self, file: &Path) -> Result<(), String> {
        let args = format!("{{\"filename\":{}}}", json_string(&file.to_string_lossy()));
        self.execute("screendump", Some(&args)).map(|_| ())
    }
}

/// Decodes the body of a JSON string up to its closing quote (enough for QMP replies).
pub fn json_unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => break,
            '\\' => match it.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let hex: String = it.by_ref().take(4).collect();
                    if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                        out.push(ch);
                    }
                }
                Some(other) => out.push(other),
                None => break,
            },
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn json_unescaping() {
        assert_eq!(
            json_unescape(r#"RIP=0000 \"x\"\r\nPC=1\u0041"}"#),
            "RIP=0000 \"x\"\r\nPC=1A"
        );
    }

    #[test]
    fn json_escaping() {
        assert_eq!(json_string("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
        assert_eq!(json_string("\u{1}"), "\"\\u0001\"");
        assert_eq!(json_string("bl\u{e5}"), "\"bl\u{e5}\"");
    }

    /// Talks to a fake QMP server that follows the documented protocol.
    #[test]
    fn handshake_events_and_errors() {
        let dir = std::env::temp_dir().join(format!("zelqa-qmp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("qmp.sock");
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            w.write_all(b"{\"QMP\": {\"version\": {}, \"capabilities\": []}}\n")
                .unwrap();
            let mut seen = Vec::new();
            for reply in [
                "{\"return\": {}}\n",
                "{\"event\": \"RESET\"}\n{\"return\": {}}\n",
                "{\"error\": {\"class\": \"GenericError\", \"desc\": \"nope\"}}\n",
            ] {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                seen.push(l);
                w.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        let mut q = Qmp::connect(&sock, Duration::from_secs(5)).unwrap();
        q.screendump(Path::new("/tmp/x \"y\".ppm")).unwrap();
        assert!(q.execute("quit", None).unwrap_err().contains("nope"));
        let seen = server.join().unwrap();
        assert_eq!(seen[0].trim(), "{\"execute\":\"qmp_capabilities\"}");
        assert_eq!(
            seen[1].trim(),
            "{\"execute\":\"screendump\",\"arguments\":{\"filename\":\"/tmp/x \\\"y\\\".ppm\"}}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
