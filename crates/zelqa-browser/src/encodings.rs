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
    /// Bytes as they are, those past the first half in a place where there are no letters.
    Bytes,
}

/// That of most pages which do not say what they are written in.
pub const WESTERN: Encoding = Encoding::One(19);

/// The names of each, in small letters.
const NAMES: &[(&str, Encoding)] = &[
    ("utf-8 utf8 unicode-1-1-utf-8 unicode11utf8 unicode20utf8 x-unicode20utf8", Encoding::Utf8),
    ("utf-16 utf-16le unicode ucs-2 csunicode iso-10646-ucs-2 unicodefeff", Encoding::Utf16 { low_first: true }),
    ("x-user-defined", Encoding::Bytes),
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
    // What stands in a comment says nothing.
    let mut bare = String::with_capacity(start.len());
    let mut rest = start.as_str();
    while let Some((before, after)) = rest.split_once("<!--") {
        bare.push_str(before);
        rest = after.split_once("-->").map_or("", |a| a.1);
    }
    bare.push_str(rest);
    for tag in bare.split("<meta").skip(1) {
        let tag = tag.split('>').next().unwrap_or("");
        // Only where it says so of the page, not where words speak of it.
        let mut parts = tag.split("charset").skip(1);
        let Some(name) = parts.find_map(|p| p.trim_start().strip_prefix('=')) else {
            continue;
        };
        let name = name.trim_start();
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
            let mut out = String::from_utf16_lossy(&units);
            if !bytes.len().is_multiple_of(2) {
                out.push('\u{fffd}');
            }
            out
        }
        Encoding::One(set) => bytes
            .iter()
            .map(|&b| match b {
                0..=127 => char::from(b),
                _ => one(set, b).unwrap_or('\u{fffd}'),
            })
            .collect(),
        Encoding::Iso2022Jp => escaped(bytes),
        Encoding::Bytes => bytes
            .iter()
            .map(|&b| match b {
                0..=127 => char::from(b),
                _ => char::from_u32(0xf700 + u32::from(b)).unwrap_or('\u{fffd}'),
            })
            .collect(),
        _ => pairs(bytes, encoding),
    }
}

/// A letter of Big5 past the first plane. They stand last, in the order of their bytes.
fn far(lead: u8, trail: u8) -> Option<char> {
    let all = OLD.get((ONE * 128 + 6 * LEADS * 256) * 2..)?;
    let (all, _) = all.as_chunks::<4>();
    let of = |c: &[u8; 4]| u16::from_le_bytes([c[0], c[1]]);
    let found = all.binary_search_by_key(&u16::from_be_bytes([lead, trail]), of).ok()?;
    let [.., low, high] = all[found];
    char::from_u32(0x20000 + u32::from(u16::from_le_bytes([low, high])))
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
        if encoding == Encoding::Jis && lead == 0x80 {
            out.push('\u{80}');
            continue;
        }
        // One that never begins a letter is by itself.
        let begins = match encoding {
            Encoding::Jis => matches!(lead, 0x81..=0x9f | 0xe0..=0xfc),
            Encoding::EucJp => matches!(lead, 0x8e | 0x8f | 0xa1..=0xfe),
            _ => matches!(lead, 0x81..=0xfe),
        };
        if !begins {
            out.push('\u{fffd}');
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
            // When it is none, only the first of them is lost.
            let letter = four(lead, bytes.get(at..at + 3));
            at += if letter.is_some() { 3 } else { 0 };
            out.push(letter.unwrap_or('\u{fffd}'));
            continue;
        }
        // Rare letters, of a set of their own.
        if encoding == Encoding::EucJp && lead == 0x8f && trail >= 0xa1 {
            let last = bytes.get(at + 1).copied().unwrap_or(0);
            out.push(pair(5, trail, last).unwrap_or('\u{fffd}'));
            at = (at + 2).min(bytes.len());
            continue;
        }
        let set = match encoding {
            Encoding::Jis => 0,
            Encoding::Gb => 1,
            Encoding::Big5 => 2,
            Encoding::Korean => 3,
            _ => 4,
        };
        if encoding == Encoding::Big5 {
            // Two letters in one, and those past the first plane.
            let both = match (lead, trail) {
                (0x88, 0x62) => "\u{ca}\u{304}",
                (0x88, 0x64) => "\u{ca}\u{30c}",
                (0x88, 0xa3) => "\u{ea}\u{304}",
                (0x88, 0xa5) => "\u{ea}\u{30c}",
                _ => "",
            };
            out.push_str(both);
            let letter = far(lead, trail).filter(|_| both.is_empty());
            out.extend(letter);
            if letter.is_some() || !both.is_empty() {
                at += 1;
                continue;
            }
        }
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

/// From which number on letters of four bytes are in order from which letter on.
static FOUR: [(u16, u16); 206] = [(0, 0x80), (36, 0xa5), (38, 0xa9), (45, 0xb2), (50, 0xb8), (81, 0xd8), (89, 0xe2), (95, 0xeb), (96, 0xee), (100, 0xf4), (103, 0xf8), (104, 0xfb), (105, 0xfd), (109, 0x102), (126, 0x114), (133, 0x11c), (148, 0x12c), (172, 0x145), (175, 0x149), (179, 0x14e), (208, 0x16c), (306, 0x1cf), (307, 0x1d1), (308, 0x1d3), (309, 0x1d5), (310, 0x1d7), (311, 0x1d9), (312, 0x1db), (313, 0x1dd), (341, 0x1fa), (428, 0x252), (443, 0x262), (544, 0x2c8), (545, 0x2cc), (558, 0x2da), (741, 0x3a2), (742, 0x3aa), (749, 0x3c2), (750, 0x3ca), (805, 0x402), (819, 0x450), (820, 0x452), (7922, 0x2011), (7924, 0x2017), (7925, 0x201a), (7927, 0x201e), (7934, 0x2027), (7943, 0x2031), (7944, 0x2034), (7945, 0x2036), (7950, 0x203c), (8062, 0x20ad), (8148, 0x2104), (8149, 0x2106), (8152, 0x210a), (8164, 0x2117), (8174, 0x2122), (8236, 0x216c), (8240, 0x217a), (8262, 0x2194), (8264, 0x219a), (8374, 0x2209), (8380, 0x2210), (8381, 0x2212), (8384, 0x2216), (8388, 0x221b), (8390, 0x2221), (8392, 0x2224), (8393, 0x2226), (8394, 0x222c), (8396, 0x222f), (8401, 0x2238), (8406, 0x223e), (8416, 0x2249), (8419, 0x224d), (8424, 0x2253), (8437, 0x2262), (8439, 0x2268), (8445, 0x2270), (8482, 0x2296), (8485, 0x229a), (8496, 0x22a6), (8521, 0x22c0), (8603, 0x2313), (8936, 0x246a), (8946, 0x249c), (9046, 0x254c), (9050, 0x2574), (9063, 0x2590), (9066, 0x2596), (9076, 0x25a2), (9092, 0x25b4), (9100, 0x25be), (9108, 0x25c8), (9111, 0x25cc), (9113, 0x25d0), (9131, 0x25e6), (9162, 0x2607), (9164, 0x260a), (9218, 0x2641), (9219, 0x2643), (11329, 0x2e82), (11331, 0x2e85), (11334, 0x2e89), (11336, 0x2e8d), (11346, 0x2e98), (11361, 0x2ea8), (11363, 0x2eab), (11366, 0x2eaf), (11370, 0x2eb4), (11372, 0x2eb8), (11375, 0x2ebc), (11389, 0x2ecb), (11682, 0x2ffc), (11686, 0x3004), (11687, 0x3018), (11692, 0x301f), (11694, 0x302a), (11714, 0x303f), (11716, 0x3094), (11723, 0x309f), (11725, 0x30f7), (11730, 0x30ff), (11736, 0x312a), (11982, 0x322a), (11989, 0x3232), (12102, 0x32a4), (12336, 0x3390), (12348, 0x339f), (12350, 0x33a2), (12384, 0x33c5), (12393, 0x33cf), (12395, 0x33d3), (12397, 0x33d6), (12510, 0x3448), (12553, 0x3474), (12851, 0x359f), (12962, 0x360f), (12973, 0x361b), (13738, 0x3919), (13823, 0x396f), (13919, 0x39d1), (13933, 0x39e0), (14080, 0x3a74), (14298, 0x3b4f), (14585, 0x3c6f), (14698, 0x3ce1), (15583, 0x4057), (15847, 0x4160), (16318, 0x4338), (16434, 0x43ad), (16438, 0x43b2), (16481, 0x43de), (16729, 0x44d7), (17102, 0x464d), (17122, 0x4662), (17315, 0x4724), (17320, 0x472a), (17402, 0x477d), (17418, 0x478e), (17859, 0x4948), (17909, 0x497b), (17911, 0x497e), (17915, 0x4984), (17916, 0x4987), (17936, 0x499c), (17939, 0x49a0), (17961, 0x49b8), (18664, 0x4c78), (18703, 0x4ca4), (18814, 0x4d1a), (18962, 0x4daf), (19043, 0x9fa6), (33469, 0xe76c), (33470, 0xe7c8), (33471, 0xe7e7), (33484, 0xe815), (33485, 0xe819), (33490, 0xe81f), (33497, 0xe827), (33501, 0xe82d), (33505, 0xe833), (33513, 0xe83c), (33520, 0xe844), (33536, 0xe856), (33550, 0xe865), (37845, 0xf92d), (37921, 0xf97a), (37948, 0xf996), (38029, 0xf9e8), (38038, 0xf9f2), (38064, 0xfa10), (38065, 0xfa12), (38066, 0xfa15), (38069, 0xfa19), (38075, 0xfa22), (38076, 0xfa25), (38078, 0xfa2a), (39108, 0xfe32), (39109, 0xfe45), (39113, 0xfe53), (39114, 0xfe58), (39115, 0xfe67), (39116, 0xfe6c), (39265, 0xff5f), (39394, 0xffe6)];

/// A letter of four bytes: those past the first plane are in order there.
fn four(lead: u8, rest: Option<&[u8]>) -> Option<char> {
    let rest = rest.filter(|r| r[1] <= 0xfe && r[2] <= 0x39)?;
    let digit = |b: u8, from: u8| u32::from(b).checked_sub(u32::from(from));
    let at = ((digit(lead, 0x81)? * 10 + digit(rest[0], 0x30)?) * 126 + digit(rest[1], 0x81)?) * 10
        + digit(rest[2], 0x30)?;
    if let Some(past) = at.checked_sub(189_000) {
        return char::from_u32(0x10000 + past);
    }
    // Those before are the rest of the first plane, in the order they have there.
    let n = FOUR.partition_point(|r| u32::from(r.0) <= at).checked_sub(1)?;
    let (from, code) = FOUR[n];
    char::from_u32(u32::from(code) + at - u32::from(from)).filter(|_| at < 39_420)
}

fn escaped(bytes: &[u8]) -> String {
    #[derive(PartialEq)]
    enum Set {
        Plain,
        Half,
        Two,
    }
    let mut out = String::with_capacity(bytes.len());
    let mut set = Set::Plain;
    let mut at = 0;
    while let Some(&b) = bytes.get(at) {
        if b == 0x1b {
            set = match bytes.get(at + 1..at + 3) {
                Some(b"$@" | b"$B") => Set::Two,
                Some(b"(B" | b"(J") => Set::Plain,
                Some(b"(I") => Set::Half,
                // One that is not known takes nothing with it.
                _ => {
                    out.push('\u{fffd}');
                    at += 1;
                    continue;
                }
            };
            at += 3;
            continue;
        }
        if set == Set::Two && b >= 0x21 {
            // The same letters as in EUC, without the upper bit.
            let trail = bytes.get(at + 1).copied().unwrap_or(0);
            out.push(pair(4, b | 0x80, trail | 0x80).unwrap_or('\u{fffd}'));
            at += 2;
            continue;
        }
        let half = set == Set::Half && (0x21..=0x5f).contains(&b);
        out.push(match b {
            _ if half => char::from_u32(0xff61 + u32::from(b) - 0x21).unwrap_or('\u{fffd}'),
            // Those that would go to yet another set are not followed.
            0x0e | 0x0f | 0x80.. => '\u{fffd}',
            _ => char::from(b),
        });
        at += 1;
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
            ("gb18030", b"\x81\x30\x81\x30\x81\x32\xe8\x36", "\u{80}\u{f02}"),
            ("euc-jp", b"\x8f\xb0\xa1!", "丂!"),
            ("iso-2022-jp", b"\x1b<b>\x1b(I1", "\u{fffd}<b>ｱ"),
            ("Big5", b"\xa4\xa4\xa4\xe5", "中文"),
            ("Big5", b"\x8e\xb5\x88\x62", "\u{26121}\u{ca}\u{304}"),
            ("koi8-u", b"\xae\xbe", "ўЎ"),
            ("shift_jis", b"\xa0\x93\xfa\x80", "\u{fffd}日\u{80}"),
            ("gb18030", b"\xff\xeb\x85", "\u{fffd}雲"),
            ("gb18030", b"\xfe\x39a", "\u{fffd}9a"),
            ("x-user-defined", b"a\xff", "a\u{f7ff}"),
            ("utf-16le", b"h\0x", "h\u{fffd}"),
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
        let spoken = "<!--<meta charset=big5>--><meta content='about charset names'><meta charset=koi8-r>";
        assert_eq!(said(spoken), named("koi8-r"));
    }
}
