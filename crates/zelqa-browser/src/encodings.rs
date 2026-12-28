// SPDX-License-Identifier: Apache-2.0
//! Text in the encodings of older pages, by the names they go by
//! (https://encoding.spec.whatwg.org).

use alloc::string::String;
use alloc::vec::Vec;

/// Which letter each byte or pair is; `assets/encodings/build.py` says how it is laid out.
static OLD: &[u8] = include_bytes!("../../../assets/encodings/old.bin");

/// How many sets of one byte a letter there are in it, before those of two.
const ONE: usize = 27;
const LEADS: usize = 0xff - 0x81;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16 {
        low_first: bool,
    },
    /// One byte a letter: which of the sets.
    One(u8),
    Jis,
    /// Chinese of the mainland, also with four bytes a letter.
    Gb,
    Big5,
    Korean,
    EucJp,
    /// Japanese that goes between sets by what follows an escape.
    Iso2022Jp,
}

/// That of most pages which do not say what they are written in.
pub const WESTERN: Encoding = Encoding::One(19);

/// The names of each, in small letters.
const NAMES: &[(&str, Encoding)] = &[
    ("utf-8 utf8 unicode-1-1-utf-8 unicode11utf8 unicode20utf8 x-unicode20utf8", Encoding::Utf8),
    ("utf-16 utf-16le unicode ucs-2 csunicode iso-10646-ucs-2 unicodefeff", Encoding::Utf16 { low_first: true }),
    ("utf-16be unicodefffe", Encoding::Utf16 { low_first: false }),
    ("866 cp866 csibm866 ibm866", Encoding::One(0)),
    ("iso-8859-2 iso8859-2 iso88592 iso_8859-2 latin2 l2 csisolatin2 iso-ir-101", Encoding::One(1)),
    ("iso-8859-3 iso8859-3 iso88593 iso_8859-3 latin3 l3 csisolatin3 iso-ir-109", Encoding::One(2)),
    ("iso-8859-4 iso8859-4 iso88594 iso_8859-4 latin4 l4 csisolatin4 iso-ir-110", Encoding::One(3)),
    ("iso-8859-5 iso8859-5 iso88595 iso_8859-5 cyrillic csisolatincyrillic iso-ir-144", Encoding::One(4)),
    ("iso-8859-6 iso8859-6 iso88596 iso_8859-6 arabic csisolatinarabic ecma-114 asmo-708 iso-8859-6-e iso-8859-6-i", Encoding::One(5)),
    ("iso-8859-7 iso8859-7 iso88597 iso_8859-7 greek greek8 csisolatingreek ecma-118 elot_928 sun_eu_greek", Encoding::One(6)),
    ("iso-8859-8 iso8859-8 iso88598 iso_8859-8 hebrew visual csisolatinhebrew iso-8859-8-e iso-8859-8-i logical", Encoding::One(7)),
    ("iso-8859-10 iso8859-10 iso885910 latin6 l6 csisolatin6 iso-ir-157", Encoding::One(8)),
    ("iso-8859-13 iso8859-13 iso885913", Encoding::One(9)),
    ("iso-8859-14 iso8859-14 iso885914", Encoding::One(10)),
    ("iso-8859-15 iso8859-15 iso885915 iso_8859-15 l9 csisolatin9", Encoding::One(11)),
    ("iso-8859-16", Encoding::One(12)),
    ("koi8-r koi8 koi8_r koi cskoi8r", Encoding::One(13)),
    ("koi8-u koi8-ru", Encoding::One(14)),
    ("macintosh mac x-mac-roman csmacintosh", Encoding::One(15)),
    ("windows-874 dos-874 iso-8859-11 iso8859-11 iso885911 tis-620", Encoding::One(16)),
    ("windows-1250 cp1250 x-cp1250", Encoding::One(17)),
    ("windows-1251 cp1251 x-cp1251", Encoding::One(18)),
    ("windows-1252 cp1252 x-cp1252 iso-8859-1 iso8859-1 iso88591 iso_8859-1 latin1 l1 ascii us-ascii cp819 ibm819 csisolatin1 iso-ir-100 ansi_x3.4-1968", Encoding::One(19)),
    ("windows-1253 cp1253 x-cp1253", Encoding::One(20)),
    ("windows-1254 cp1254 x-cp1254 iso-8859-9 iso8859-9 iso88599 iso_8859-9 latin5 l5 csisolatin5 iso-ir-148", Encoding::One(21)),
    ("windows-1255 cp1255 x-cp1255", Encoding::One(22)),
    ("windows-1256 cp1256 x-cp1256", Encoding::One(23)),
    ("windows-1257 cp1257 x-cp1257", Encoding::One(24)),
    ("windows-1258 cp1258 x-cp1258", Encoding::One(25)),
    ("x-mac-cyrillic x-mac-ukrainian", Encoding::One(26)),
    ("shift_jis shift-jis sjis x-sjis windows-31j ms932 ms_kanji csshiftjis", Encoding::Jis),
    ("gbk gb2312 gb_2312 gb_2312-80 x-gbk chinese csgb2312 iso-ir-58 csiso58gb231280 gb18030", Encoding::Gb),
    ("big5 big5-hkscs cn-big5 csbig5 x-x-big5", Encoding::Big5),
    ("euc-kr ks_c_5601-1987 ks_c_5601-1989 ksc5601 ksc_5601 korean windows-949 cseuckr iso-ir-149 csksc56011987", Encoding::Korean),
    ("euc-jp x-euc-jp cseucpkdfmtjapanese", Encoding::EucJp),
    ("iso-2022-jp csiso2022jp", Encoding::Iso2022Jp),
];

/// The one that goes by this name.
pub fn named(name: &str) -> Option<Encoding> {
    let name = name.trim().to_ascii_lowercase();
    let is = |all: &&(&str, Encoding)| all.0.split(' ').any(|n| n == name);
    (!name.is_empty()).then(|| NAMES.iter().find(is).map(|n| n.1))?
}

fn letter(at: usize) -> Option<char> {
    let pair = OLD.get(2 * at..2 * at + 2)?;
    let code = u16::from_le_bytes([pair[0], pair[1]]);
    char::from_u32(u32::from(code)).filter(|c| *c != '\0')
}

fn one(set: u8, byte: u8) -> Option<char> {
    letter(usize::from(set) * 128 + usize::from(byte) - 128)
}

fn pair(set: usize, lead: u8, trail: u8) -> Option<char> {
    let lead = usize::from(lead).checked_sub(0x81).filter(|l| *l < LEADS)?;
    letter(ONE * 128 + (set * LEADS + lead) * 256 + usize::from(trail))
}

/// What a page says its encoding is in its first part: `<meta charset>`, or the older way.
pub fn said_in(page: &[u8]) -> Option<Encoding> {
    let start = String::from_utf8_lossy(&page[..page.len().min(2048)]).to_ascii_lowercase();
    // One written as XML says it in its first line.
    if let Some(line) = start.strip_prefix("<?xml").and_then(|s| s.split("?>").next())
        && let Some((_, name)) = line.split_once("encoding=")
    {
        let name = name.trim_start_matches(['"', '\'']);
        let end = name.find(['"', '\'']).unwrap_or(name.len());
        return named(&name[..end]);
    }
    for tag in start.split("<meta").skip(1) {
        let tag = tag.split('>').next().unwrap_or("");
        let Some((_, name)) = tag.split_once("charset") else {
            continue;
        };
        let name = name.trim_start().strip_prefix('=').unwrap_or("").trim_start();
        let name = name.trim_start_matches(['"', '\'']);
        let end = name.find(|c: char| matches!(c, '"' | '\'' | ';' | '/') || c.is_whitespace());
        let found = named(&name[..end.unwrap_or(name.len())]);
        // A page that can say so is not written in pairs of bytes.
        return found.map(|f| match f {
            Encoding::Utf16 { .. } => Encoding::Utf8,
            f => f,
        });
    }
    None
}

/// The text a server sent with this `content-type`, in small letters: as that says it is
/// written, or else as a page says itself. When nobody says it is UTF-8 if it can be, and
/// else the older Western letters.
pub fn text_of(kind: &str, body: &[u8]) -> String {
    let name = kind.split_once("charset=").map_or("", |k| k.1);
    let name = name.trim_start_matches(['"', '\'']);
    let end = name.find(['"', '\'', ';', ' ']).unwrap_or(name.len());
    let page = kind.is_empty() || kind.contains("html") || kind.contains("xml");
    let said = named(&name[..end]).or_else(|| said_in(body).filter(|_| page));
    let otherwise = match core::str::from_utf8(body) {
        Ok(_) => Encoding::Utf8,
        Err(_) => WESTERN,
    };
    read(body, said.unwrap_or(otherwise))
}

/// The first of the names of the one that goes by this name.
pub fn first_name(name: &str) -> Option<&'static str> {
    let found = named(name)?;
    let all = NAMES.iter().find(|n| n.1 == found)?;
    all.0.split(' ').next()
}

/// The text of `bytes`. What stands first in it may say more surely what it is.
pub fn read(bytes: &[u8], encoding: Encoding) -> String {
    let (bytes, encoding) = match bytes {
        [0xef, 0xbb, 0xbf, rest @ ..] => (rest, Encoding::Utf8),
        [0xff, 0xfe, rest @ ..] => (rest, Encoding::Utf16 { low_first: true }),
        [0xfe, 0xff, rest @ ..] => (rest, Encoding::Utf16 { low_first: false }),
        _ => (bytes, encoding),
    };
    match encoding {
        Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Encoding::Utf16 { low_first } => {
            let units = bytes.as_chunks::<2>().0.iter().map(|p| match low_first {
                true => u16::from_le_bytes([p[0], p[1]]),
                false => u16::from_be_bytes([p[0], p[1]]),
            });
            let units: Vec<u16> = units.collect();
            String::from_utf16_lossy(&units)
        }
        Encoding::One(set) => bytes
            .iter()
            .map(|&b| match b {
                0..=127 => char::from(b),
                _ => one(set, b).unwrap_or('\u{fffd}'),
            })
            .collect(),
        Encoding::Iso2022Jp => escaped(bytes),
        _ => pairs(bytes, encoding),
    }
}

/// Text where some letters are one byte and others two or more.
fn pairs(bytes: &[u8], encoding: Encoding) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&lead) = bytes.get(at) {
        at += 1;
        if lead < 0x80 {
            out.push(char::from(lead));
            continue;
        }
        // Half a letter wide, in one byte.
        if encoding == Encoding::Jis && (0xa1..=0xdf).contains(&lead) {
            out.push(char::from_u32(0xff61 + u32::from(lead) - 0xa1).unwrap_or('\u{fffd}'));
            continue;
        }
        if encoding == Encoding::Gb && lead == 0x80 {
            out.push('€');
            continue;
        }
        let trail = bytes.get(at).copied().unwrap_or(0);
        if encoding == Encoding::EucJp
            && lead == 0x8e
            && (0xa1..=0xdf).contains(&trail)
        {
            at += 1;
            out.push(char::from_u32(0xff61 + u32::from(trail) - 0xa1).unwrap_or('\u{fffd}'));
            continue;
        }
        if encoding == Encoding::Gb && trail.is_ascii_digit() && lead <= 0xfe {
            out.push(four(lead, bytes.get(at..at + 3)).unwrap_or('\u{fffd}'));
            at = (at + 3).min(bytes.len());
            continue;
        }
        let set = match encoding {
            Encoding::Jis => 0,
            Encoding::Gb => 1,
            Encoding::Big5 => 2,
            Encoding::Korean => 3,
            _ => 4,
        };
        match pair(set, lead, trail) {
            Some(letter) => {
                out.push(letter);
                at += 1;
            }
            None => {
                out.push('\u{fffd}');
                // What could be a letter by itself is.
                at += usize::from(trail >= 0x80);
            }
        }
    }
    out
}

/// A letter of four bytes: those past the first plane are in order there.
fn four(lead: u8, rest: Option<&[u8]>) -> Option<char> {
    let rest = rest?;
    let digit = |b: u8, from: u8| u32::from(b).checked_sub(u32::from(from));
    let at = ((digit(lead, 0x81)? * 10 + digit(rest[0], 0x30)?) * 126 + digit(rest[1], 0x81)?) * 10
        + digit(rest[2], 0x30)?;
    char::from_u32(0x10000 + at.checked_sub(189_000)?)
}

fn escaped(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut two = false;
    let mut at = 0;
    while let Some(&b) = bytes.get(at) {
        if b == 0x1b {
            match bytes.get(at + 1..at + 3) {
                Some(b"$@" | b"$B") => two = true,
                _ => two = false,
            }
            at += 3;
            continue;
        }
        if !two || b < 0x21 {
            out.push(if b < 0x80 { char::from(b) } else { '\u{fffd}' });
            at += 1;
            continue;
        }
        // The same letters as in EUC, without the upper bit.
        let trail = bytes.get(at + 1).copied().unwrap_or(0);
        out.push(pair(4, b | 0x80, trail | 0x80).unwrap_or('\u{fffd}'));
        at += 2;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_pages_are_read_in_the_letters_they_say() {
        let all: &[(&str, &[u8], &str)] = &[
            ("Shift_JIS", b"\x93\xfa\x96{\x8c\xea \xb6\xc5", "日本語 ｶﾅ"),
            ("EUC-JP", b"\xc6\xfc\xcb\xdc\xb8\xec \x8e\xb6", "日本語 ｶ"),
            ("iso-2022-jp", b"a\x1b$BF|K\\8l\x1b(Bb", "a日本語b"),
            ("gb2312", b"\xd6\xd0\xce\xc4<b>", "中文<b>"),
            ("gb18030", b"\x94\x39\xda\x33x", "\u{1f4a9}x"),
            ("Big5", b"\xa4\xa4\xa4\xe5", "中文"),
            ("euc-kr", b"\xc7\xd1\xb1\xb9\xbe\xee", "한국어"),
            ("windows-1251", b"\xcf\xf0\xe8\xe2\xe5\xf2", "Привет"),
            ("koi8-r", b"\xf0\xd2\xc9\xd7\xc5\xd4", "Привет"),
            ("iso-8859-2", b"\xb1\xe6\xea", "ąćę"),
            ("windows-1254", b"\xfe\xf0", "şğ"),
            ("latin1", b"bl\xe5b\xe6r \x80 \x81", "blåbær € \u{81}"),
            ("utf-16le", b"h\0\xe5\0", "hå"),
            ("utf-8", b"\xef\xbb\xbfbl\xc3\xa5", "blå"),
        ];
        for (name, bytes, text) in all {
            assert_eq!(read(bytes, named(name).expect(name)), *text, "{name}");
        }
        // A byte that begins nothing takes nothing with it.
        assert_eq!(read(b"\x81<b>", Encoding::Korean), "\u{fffd}<b>");
        assert_eq!(named("tull"), None);
    }

    #[test]
    fn a_page_says_its_encoding_itself() {
        let said = |page: &str| said_in(page.as_bytes());
        assert_eq!(said("<head><meta charset=Shift_JIS>"), Some(Encoding::Jis));
        let older = "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=windows-1251\">";
        assert_eq!(said(older), named("windows-1251"));
        assert_eq!(said("<?xml version='1.0' encoding='euc-jp'?>"), Some(Encoding::EucJp));
        assert_eq!(said("<form accept-charset=big5><meta name=a>"), None);
        assert_eq!(said("<meta charset=utf-16>"), Some(Encoding::Utf8));
    }
}
