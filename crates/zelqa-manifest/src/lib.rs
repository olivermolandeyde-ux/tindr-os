// SPDX-License-Identifier: Apache-2.0
//! Hearth service manifests (D85).
//!
//! A manifest is a small UTF-8 text file of `key = value` lines. Empty lines
//! and lines whose first non-space byte is `#` are ignored. The keys are:
//!
//! - `name` (required): ASCII letters, digits, `-` or `_`, at most 32 bytes.
//! - `program` (required): an initrd path, at most 64 bytes, no `..`.
//! - `restart` (optional): `always` (default) or `never`.
//! - `grant` (optional): `screen` gives the program the display handle.
//! - `boot` (optional): `normal` starts the program on a normal boot.
//! - `kind` (optional): `service` (default) or `driver` (M7).
//! - `match` (optional): `<vendor>:<device>` in hex, for drivers (M7).
//!
//! Unknown keys, duplicate keys, missing required keys and oversized input are
//! refused. The parser never panics.
#![no_std]

#[cfg(test)]
extern crate std;

/// Longest manifest accepted, in bytes.
pub const MAX_BYTES: usize = 1024;
/// Most lines a manifest may have.
pub const MAX_LINES: usize = 16;
/// Longest service name accepted.
pub const MAX_NAME: usize = 32;
/// Longest program path accepted.
pub const MAX_PROGRAM: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    TooBig,
    TooManyLines,
    NotUtf8,
    BadLine,
    UnknownKey,
    DuplicateKey,
    MissingName,
    MissingProgram,
    BadName,
    BadProgram,
    BadRestart,
    BadKind,
    BadMatch,
    MatchOnService,
    BadGrant,
    BadBoot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Restart {
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Service,
    Driver,
}

/// PCI ids a driver claims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciMatch {
    pub vendor: u16,
    pub device: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manifest<'a> {
    pub name: &'a str,
    pub program: &'a str,
    pub restart: Restart,
    pub kind: Kind,
    pub pci: Option<PciMatch>,
    /// `match = class:CCSSPP`: any PCI function of this class, whoever made it.
    pub pci_class: Option<u32>,
    /// `grant = screen`: Hearth gives the program a copy of the display handle.
    pub screen: bool,
    /// `boot = normal`: started on a normal boot. Everything else only runs
    /// when a test boot asks for it, so a new program is off by default.
    pub normal_boot: bool,
}

fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r')
}

fn valid_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_NAME {
        return false;
    }
    let mut bytes = name.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The same path rules as the initrd (kept local so the manifest crate does not
/// depend on the archive crate).
fn valid_program(path: &str) -> bool {
    if path.is_empty() || path.len() > MAX_PROGRAM {
        return false;
    }
    if path.starts_with('/') || path.ends_with('/') {
        return false;
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
        if part.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\') {
            return false;
        }
    }
    true
}

/// Parses one manifest.
pub fn parse(bytes: &[u8]) -> Result<Manifest<'_>, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::TooBig);
    }
    let Ok(text) = core::str::from_utf8(bytes) else {
        return Err(Error::NotUtf8);
    };
    let mut name: Option<&str> = None;
    let mut program: Option<&str> = None;
    let mut restart: Option<Restart> = None;
    let mut kind: Option<Kind> = None;
    let mut pci: Option<PciMatch> = None;
    let mut pci_class: Option<u32> = None;
    let mut screen = false;
    let mut normal_boot = false;
    let mut lines = 0usize;
    for raw in text.lines() {
        lines += 1;
        if lines > MAX_LINES {
            return Err(Error::TooManyLines);
        }
        let line = trim(raw);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(Error::BadLine);
        };
        let key = trim(key);
        let value = trim(value);
        match key {
            "name" => {
                if name.is_some() {
                    return Err(Error::DuplicateKey);
                }
                if !valid_name(value) {
                    return Err(Error::BadName);
                }
                name = Some(value);
            }
            "program" => {
                if program.is_some() {
                    return Err(Error::DuplicateKey);
                }
                if !valid_program(value) {
                    return Err(Error::BadProgram);
                }
                program = Some(value);
            }
            "restart" => {
                if restart.is_some() {
                    return Err(Error::DuplicateKey);
                }
                restart = Some(match value {
                    "always" => Restart::Always,
                    "never" => Restart::Never,
                    _ => return Err(Error::BadRestart),
                });
            }
            "kind" => {
                if kind.is_some() {
                    return Err(Error::DuplicateKey);
                }
                kind = Some(match value {
                    "service" => Kind::Service,
                    "driver" => Kind::Driver,
                    _ => return Err(Error::BadKind),
                });
            }
            "match" => {
                if pci.is_some() || pci_class.is_some() {
                    return Err(Error::DuplicateKey);
                }
                match value.strip_prefix("class:") {
                    Some(class) => pci_class = Some(parse_class(class)?),
                    None => pci = Some(parse_match(value)?),
                }
            }
            "grant" => {
                // The only grant so far: a copy of Hearth's display handle.
                if screen {
                    return Err(Error::DuplicateKey);
                }
                if value != "screen" {
                    return Err(Error::BadGrant);
                }
                screen = true;
            }
            "boot" => {
                if normal_boot {
                    return Err(Error::DuplicateKey);
                }
                if value != "normal" {
                    return Err(Error::BadBoot);
                }
                normal_boot = true;
            }
            _ => return Err(Error::UnknownKey),
        }
    }
    let name = name.ok_or(Error::MissingName)?;
    let program = program.ok_or(Error::MissingProgram)?;
    let kind = kind.unwrap_or(Kind::Service);
    if (pci.is_some() || pci_class.is_some()) && kind != Kind::Driver {
        return Err(Error::MatchOnService);
    }
    Ok(Manifest {
        name,
        program,
        restart: restart.unwrap_or(Restart::Always),
        kind,
        pci,
        pci_class,
        screen,
        normal_boot,
    })
}

/// Parses `<vendor>:<device>` with 1 to 4 hex digits each.
/// Six hex digits: base class, subclass and programming interface.
fn parse_class(value: &str) -> Result<u32, Error> {
    if value.len() != 6 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::BadMatch);
    }
    u32::from_str_radix(value, 16).map_err(|_| Error::BadMatch)
}

fn parse_match(value: &str) -> Result<PciMatch, Error> {
    let Some((vendor, device)) = value.split_once(':') else {
        return Err(Error::BadMatch);
    };
    let parse = |s: &str| -> Result<u16, Error> {
        if s.is_empty() || s.len() > 4 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::BadMatch);
        }
        u16::from_str_radix(s, 16).map_err(|_| Error::BadMatch)
    };
    Ok(PciMatch {
        vendor: parse(vendor)?,
        device: parse(device)?,
    })
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::string::String;

    #[test]
    fn parses_a_full_manifest() {
        let m = parse(
            b"# hello service\nname = hello\nprogram = services/hello.elf\nrestart = never\n",
        )
        .unwrap();
        assert_eq!(m.name, "hello");
        assert_eq!(m.program, "services/hello.elf");
        assert_eq!(m.restart, Restart::Never);
        assert_eq!(m.kind, Kind::Service);
        assert!(m.pci.is_none());
    }

    #[test]
    fn parses_a_driver_manifest_with_a_pci_match() {
        let m = parse(
            b"name = virtio-blk\nprogram = drivers/virtio-blk.elf\nkind = driver\nmatch = 1af4:1001\n",
        )
        .unwrap();
        assert_eq!(m.kind, Kind::Driver);
        assert_eq!(
            m.pci,
            Some(PciMatch {
                vendor: 0x1af4,
                device: 0x1001
            })
        );
        assert_eq!(m.restart, Restart::Always);
        assert_eq!(
            parse(b"name = a\nprogram = a\nkind = driver\n")
                .unwrap()
                .pci,
            None
        );
    }

    #[test]
    fn restart_defaults_to_always_and_whitespace_is_trimmed() {
        let m = parse(b"\r\n  name\t=  web-1 \r\nprogram=services/web.elf\r\n").unwrap();
        assert_eq!(m.name, "web-1");
        assert_eq!(m.program, "services/web.elf");
        assert_eq!(m.restart, Restart::Always);
    }

    #[test]
    fn rejects_bad_manifests() {
        assert_eq!(parse(b"name = a\n").unwrap_err(), Error::MissingProgram);
        assert_eq!(parse(b"program = a.elf\n").unwrap_err(), Error::MissingName);
        assert_eq!(
            parse(b"name = a\nname = b\nprogram = a\n").unwrap_err(),
            Error::DuplicateKey
        );
        assert_eq!(
            parse(b"name = a\nprogram = a\nextra = 1\n").unwrap_err(),
            Error::UnknownKey
        );
        assert_eq!(
            parse(b"name = a\nprogram = a\nrestart = maybe\n").unwrap_err(),
            Error::BadRestart
        );
        assert_eq!(parse(b"junk\n").unwrap_err(), Error::BadLine);
        assert_eq!(
            parse(b"name = bad name\nprogram = a\n").unwrap_err(),
            Error::BadName
        );
        assert_eq!(
            parse(b"name = -bad\nprogram = a\n").unwrap_err(),
            Error::BadName
        );
        assert_eq!(
            parse(b"name = a\nprogram = ../secret\n").unwrap_err(),
            Error::BadProgram
        );
        assert_eq!(
            parse(b"name = a\nprogram = /abs\n").unwrap_err(),
            Error::BadProgram
        );
        assert_eq!(
            parse(b"name = a\nprogram = a\0b\n").unwrap_err(),
            Error::BadProgram
        );
        assert_eq!(parse(&[0xff, 0xfe]).unwrap_err(), Error::NotUtf8);
        assert_eq!(parse(&[b' '; MAX_BYTES + 1]).unwrap_err(), Error::TooBig);
        assert_eq!(
            parse(b"name = a\nprogram = a\nkind = kernel\n").unwrap_err(),
            Error::BadKind
        );
        assert!(
            parse(b"name = a\nprogram = a\ngrant = screen\n")
                .unwrap()
                .screen
        );
        assert!(!parse(b"name = a\nprogram = a\n").unwrap().screen);
        assert!(!parse(b"name = a\nprogram = a\n").unwrap().normal_boot);
        assert!(
            parse(b"name = a\nprogram = a\nboot = normal\n")
                .unwrap()
                .normal_boot
        );
        assert_eq!(
            parse(b"name = a\nprogram = a\nboot = always\n").unwrap_err(),
            Error::BadBoot
        );
        assert_eq!(
            parse(b"name = a\nprogram = a\ngrant = disk\n").unwrap_err(),
            Error::BadGrant
        );
        assert_eq!(
            parse(b"name = a\nprogram = a\ngrant = screen\ngrant = screen\n").unwrap_err(),
            Error::DuplicateKey
        );
        assert_eq!(
            parse(b"name = a\nprogram = a\nmatch = 1af4:1001\n").unwrap_err(),
            Error::MatchOnService
        );
        let m = parse(b"name = a\nprogram = a\nkind = driver\nmatch = class:0c0330\n").unwrap();
        assert_eq!((m.pci, m.pci_class), (None, Some(0x000c_0330)));
        for bad in ["class:", "class:0c033", "class:0c03300", "class:+c0330"] {
            let text = std::format!("name = a\nprogram = a\nkind = driver\nmatch = {bad}\n");
            assert_eq!(parse(text.as_bytes()).unwrap_err(), Error::BadMatch);
        }
        for bad in [
            "1af4",
            "1af4:",
            ":1001",
            "1af4:10011",
            "zzzz:1001",
            "1af4:1001:0",
        ] {
            let mut m = String::from("name = a\nprogram = a\nkind = driver\nmatch = ");
            m.push_str(bad);
            m.push('\n');
            assert_eq!(parse(m.as_bytes()).unwrap_err(), Error::BadMatch, "{bad}");
        }
        let mut many = String::from("name = a\nprogram = a\n");
        for _ in 0..MAX_LINES {
            many.push('\n');
        }
        assert_eq!(parse(many.as_bytes()).unwrap_err(), Error::TooManyLines);
    }

    #[test]
    fn fuzz_mutated_manifests_never_panic() {
        let valid = b"name = hello\nprogram = services/hello.elf\nrestart = always\n";
        let mut state = 0x1234_5678_9abc_def1u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..5000 {
            let mut bytes = valid.to_vec();
            for _ in 0..4 {
                let at = (next() as usize) % bytes.len();
                bytes[at] = next() as u8;
            }
            let _ = parse(&bytes);
        }
        for len in 0..valid.len() {
            let _ = parse(&valid[..len]);
        }
    }
}
