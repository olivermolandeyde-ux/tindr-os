// SPDX-License-Identifier: Apache-2.0
//! Unpacks Brotli (RFC 7932), which the fonts of web pages are packed with.

use alloc::vec;
use alloc::vec::Vec;

/// The words of appendix A of the RFC, which any packed file may point at.
static WORDS: &[u8; 122_784] = include_bytes!("dictionary.bin");
/// How many bits count the words of each length.
const WORD_BITS: [u8; 25] = [
    0, 0, 0, 0, 10, 10, 11, 11, 10, 10, 10, 10, 10, 9, 9, 8, 7, 7, 8, 7, 7, 6, 6, 5, 5,
];

/// Appendix B: what is put before a word, what is done to it, and what is put after it.
/// 0 leaves it, 1 makes its first letter large, 2 all of them; 3 to 11 leave out its first
/// 1 to 9 bytes, and 12 to 20 its last.
static CHANGES: [(&str, u8, &str); 121] = [
    ("", 0, ""),
    ("", 0, " "),
    (" ", 0, " "),
    ("", 3, ""),
    ("", 1, " "),
    ("", 0, " the "),
    (" ", 0, ""),
    ("s ", 0, " "),
    ("", 0, " of "),
    ("", 1, ""),
    ("", 0, " and "),
    ("", 4, ""),
    ("", 12, ""),
    (", ", 0, " "),
    ("", 0, ", "),
    (" ", 1, " "),
    ("", 0, " in "),
    ("", 0, " to "),
    ("e ", 0, " "),
    ("", 0, "\""),
    ("", 0, "."),
    ("", 0, "\">"),
    ("", 0, "\n"),
    ("", 14, ""),
    ("", 0, "]"),
    ("", 0, " for "),
    ("", 5, ""),
    ("", 13, ""),
    ("", 0, " a "),
    ("", 0, " that "),
    (" ", 1, ""),
    ("", 0, ". "),
    (".", 0, ""),
    (" ", 0, ", "),
    ("", 6, ""),
    ("", 0, " with "),
    ("", 0, "'"),
    ("", 0, " from "),
    ("", 0, " by "),
    ("", 7, ""),
    ("", 8, ""),
    (" the ", 0, ""),
    ("", 15, ""),
    ("", 0, ". The "),
    ("", 2, ""),
    ("", 0, " on "),
    ("", 0, " as "),
    ("", 0, " is "),
    ("", 18, ""),
    ("", 12, "ing "),
    ("", 0, "\n\t"),
    ("", 0, ":"),
    (" ", 0, ". "),
    ("", 0, "ed "),
    ("", 11, ""),
    ("", 9, ""),
    ("", 17, ""),
    ("", 0, "("),
    ("", 1, ", "),
    ("", 19, ""),
    ("", 0, " at "),
    ("", 0, "ly "),
    (" the ", 0, " of "),
    ("", 16, ""),
    ("", 20, ""),
    (" ", 1, ", "),
    ("", 1, "\""),
    (".", 0, "("),
    ("", 2, " "),
    ("", 1, "\">"),
    ("", 0, "=\""),
    (" ", 0, "."),
    (".com/", 0, ""),
    (" the ", 0, " of the "),
    ("", 1, "'"),
    ("", 0, ". This "),
    ("", 0, ","),
    (".", 0, " "),
    ("", 1, "("),
    ("", 1, "."),
    ("", 0, " not "),
    (" ", 0, "=\""),
    ("", 0, "er "),
    (" ", 2, " "),
    ("", 0, "al "),
    (" ", 2, ""),
    ("", 0, "='"),
    ("", 2, "\""),
    ("", 1, ". "),
    (" ", 0, "("),
    ("", 0, "ful "),
    (" ", 1, ". "),
    ("", 0, "ive "),
    ("", 0, "less "),
    ("", 2, "'"),
    ("", 0, "est "),
    (" ", 1, "."),
    ("", 2, "\">"),
    (" ", 0, "='"),
    ("", 1, ","),
    ("", 0, "ize "),
    ("", 2, "."),
    ("\u{a0}", 0, ""),
    (" ", 0, ","),
    ("", 1, "=\""),
    ("", 2, "=\""),
    ("", 0, "ous "),
    ("", 2, ", "),
    ("", 1, "='"),
    (" ", 1, ","),
    (" ", 2, "=\""),
    (" ", 2, ", "),
    ("", 2, ","),
    ("", 2, "("),
    ("", 2, ". "),
    (" ", 2, "."),
    ("", 2, "='"),
    (" ", 2, ". "),
    (" ", 1, "=\""),
    (" ", 2, "='"),
    (" ", 1, "='"),
];

const INSERT: [(u32, u8); 24] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 1),
    (8, 1),
    (10, 2),
    (14, 2),
    (18, 3),
    (26, 3),
    (34, 4),
    (50, 4),
    (66, 5),
    (98, 5),
    (130, 6),
    (194, 7),
    (322, 8),
    (578, 9),
    (1090, 10),
    (2114, 12),
    (6210, 14),
    (22594, 24),
];
const COPY: [(u32, u8); 24] = [
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 1),
    (12, 1),
    (14, 2),
    (18, 2),
    (22, 3),
    (30, 3),
    (38, 4),
    (54, 4),
    (70, 5),
    (102, 5),
    (134, 6),
    (198, 7),
    (326, 8),
    (582, 9),
    (1094, 10),
    (2118, 24),
];
const BLOCK: [(u32, u8); 26] = [
    (1, 2),
    (5, 2),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 3),
    (41, 3),
    (49, 4),
    (65, 4),
    (81, 4),
    (97, 4),
    (113, 5),
    (145, 5),
    (177, 5),
    (209, 5),
    (241, 6),
    (305, 6),
    (369, 7),
    (497, 8),
    (753, 9),
    (1265, 10),
    (2289, 11),
    (4337, 12),
    (8433, 13),
    (16625, 24),
];
/// Which insert and copy codes each stretch of 64 commands begins with.
const CELLS: [(u8, u8); 11] = [
    (0, 0),
    (0, 8),
    (0, 0),
    (0, 8),
    (8, 0),
    (8, 8),
    (0, 16),
    (16, 0),
    (8, 16),
    (16, 8),
    (16, 16),
];

/// The packed bytes are not Brotli, or would be larger than they may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Broken;

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 56 {
            // Past the end come zeros; [`Self::ended`] tells.
            let byte = self.data.get(self.at).copied().unwrap_or(0);
            self.held |= u64::from(byte) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }

    /// Whether more has been taken than there was.
    fn ended(&self) -> bool {
        self.at.saturating_sub(self.count as usize / 8) > self.data.len()
    }

    fn take(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        self.fill();
        let out = (self.held & ((1 << n) - 1)) as u32;
        self.held >>= n;
        self.count -= n;
        out
    }

    fn align(&mut self) {
        let odd = self.count % 8;
        self.held >>= odd;
        self.count -= odd;
    }

    /// 1 to 256, in 1 to 11 bits.
    fn small(&mut self) -> usize {
        if self.take(1) == 0 {
            return 1;
        }
        let n = self.take(3);
        1 + (1 << n) + self.take(n) as usize
    }
}

const QUICK: u32 = 9;

/// A prefix code: short codes are looked up at once, and longer ones a bit at a time.
#[derive(Debug, Default)]
struct Code {
    /// The length of the code that begins with these bits, and its symbol; 0 is longer.
    quick: Vec<(u8, u16)>,
    /// How many codes there are of each length.
    counts: [u16; 16],
    symbols: Vec<u16>,
    /// The one symbol there is, which takes no bits.
    only: Option<u16>,
}

impl Code {
    fn new(lengths: &[u8]) -> Result<Self, Broken> {
        let mut code = Code::default();
        for &l in lengths.iter().filter(|&&l| l > 0) {
            code.counts[usize::from(l)] += 1;
        }
        for length in 1..16 {
            let of = lengths.iter().enumerate();
            code.symbols
                .extend(of.filter(|l| *l.1 == length).map(|l| l.0 as u16));
        }
        if let [one] = code.symbols[..] {
            code.only = Some(one);
            return Ok(code);
        }
        let room: u32 = (1..16).map(|l| u32::from(code.counts[l]) << (15 - l)).sum();
        if room != 1 << 15 {
            return Err(Broken);
        }
        code.quick = vec![(0, 0); 1 << QUICK];
        let (mut next, mut at) = (0u32, 0);
        for length in 1..=QUICK {
            next <<= 1;
            for _ in 0..code.counts[length as usize] {
                let first = next.reverse_bits() >> (32 - length);
                for more in 0..1 << (QUICK - length) {
                    let slot = (first | more << length) as usize;
                    code.quick[slot] = (length as u8, code.symbols[at]);
                }
                next += 1;
                at += 1;
            }
        }
        Ok(code)
    }

    fn read(&self, bits: &mut Bits<'_>) -> Result<usize, Broken> {
        if let Some(only) = self.only {
            return Ok(usize::from(only));
        }
        bits.fill();
        let held = bits.held;
        let (length, symbol) = self.quick[(held & ((1 << QUICK) - 1)) as usize];
        if length > 0 {
            bits.held >>= length;
            bits.count -= u32::from(length);
            return Ok(usize::from(symbol));
        }
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16 {
            code |= ((held >> (length - 1)) & 1) as i32;
            let count = i32::from(self.counts[length]);
            if code - count < first {
                bits.held >>= length;
                bits.count -= length as u32;
                return Ok(usize::from(self.symbols[(index + code - first) as usize]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Broken)
    }

    /// A code written in the packed file, for `size` symbols.
    fn written(bits: &mut Bits<'_>, size: usize) -> Result<Self, Broken> {
        let mut lengths = vec![0u8; size];
        let skip = bits.take(2) as usize;
        if skip == 1 {
            let wide = usize::BITS - (size - 1).leading_zeros();
            let count = bits.take(2) as usize + 1;
            let mut symbols = [0usize; 4];
            for symbol in &mut symbols[..count] {
                *symbol = bits.take(wide) as usize;
            }
            let own: &[u8] = match count {
                1 => &[1],
                2 => &[1, 1],
                3 => &[1, 2, 2],
                _ if bits.take(1) == 0 => &[2, 2, 2, 2],
                _ => &[1, 2, 3, 3],
            };
            for (&symbol, &length) in symbols.iter().zip(own) {
                match lengths.get_mut(symbol) {
                    Some(slot @ 0) => *slot = length,
                    _ => return Err(Broken),
                }
            }
            return Code::new(&lengths);
        }
        const ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let mut inner = [0u8; 18];
        let mut room = 32i32;
        for &symbol in &ORDER[skip..] {
            if room <= 0 {
                break;
            }
            bits.fill();
            let (length, wide) = match bits.held & 15 {
                n if n & 3 == 0 => (0, 2),
                n if n & 3 == 1 => (4, 2),
                n if n & 3 == 2 => (3, 2),
                n if n & 7 == 3 => (2, 3),
                7 => (1, 4),
                _ => (5, 4),
            };
            bits.take(wide);
            inner[symbol] = length;
            if length > 0 {
                room -= 32 >> length;
            }
        }
        let inner = Code::new(&inner)?;
        let (mut at, mut room, mut before) = (0, 1i32 << 15, 8u8);
        let (mut again, mut what) = (0usize, 0u8);
        while at < size && room > 0 {
            if bits.ended() {
                return Err(Broken);
            }
            let symbol = inner.read(bits)? as u8;
            if symbol < 16 {
                again = 0;
                lengths[at] = symbol;
                at += 1;
                if symbol > 0 {
                    before = symbol;
                    room -= (1 << 15) >> symbol;
                }
                continue;
            }
            let (wide, own) = if symbol == 16 { (2, before) } else { (3, 0) };
            if what != symbol {
                (again, what) = (0, symbol);
            }
            let old = again;
            if again > 0 {
                again = (again - 2) << wide;
            }
            again += bits.take(wide) as usize + 3;
            let more = again - old;
            if at + more > size {
                return Err(Broken);
            }
            lengths[at..at + more].fill(own);
            at += more;
            if own > 0 {
                room -= (more as i32) << (15 - own);
            }
        }
        Code::new(&lengths)
    }
}

/// How the letters, the commands or the distances of a part are divided into blocks, each
/// with codes of its own.
struct Blocks {
    kinds: usize,
    now: usize,
    before: usize,
    left: u32,
    codes: Option<(Code, Code)>,
}

impl Blocks {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Broken> {
        let kinds = bits.small();
        let mut blocks = Blocks {
            kinds,
            now: 0,
            before: 1,
            left: 1 << 24,
            codes: None,
        };
        if kinds > 1 {
            let kind = Code::written(bits, kinds + 2)?;
            let count = Code::written(bits, 26)?;
            blocks.left = long(&BLOCK, count.read(bits)?, bits);
            blocks.codes = Some((kind, count));
        }
        Ok(blocks)
    }

    /// The kind of the block that the next symbol is in.
    fn next(&mut self, bits: &mut Bits<'_>) -> Result<usize, Broken> {
        if self.left == 0 {
            let Some((kind, count)) = &self.codes else {
                return Err(Broken);
            };
            let next = match kind.read(bits)? {
                0 => self.before,
                1 => (self.now + 1) % self.kinds,
                n => n - 2,
            };
            (self.before, self.now) = (self.now, next);
            self.left = long(&BLOCK, count.read(bits)?, bits);
        }
        self.left -= 1;
        Ok(self.now)
    }
}

fn long(table: &[(u32, u8)], at: usize, bits: &mut Bits<'_>) -> u32 {
    let (from, wide) = table[at.min(table.len() - 1)];
    from + bits.take(u32::from(wide))
}

/// Which code each context has, and how many codes there are.
fn contexts(bits: &mut Bits<'_>, size: usize) -> Result<(Vec<u8>, usize), Broken> {
    let count = bits.small();
    let mut map = vec![0u8; size];
    if count < 2 {
        return Ok((map, count));
    }
    let runs = match bits.take(1) {
        0 => 0,
        _ => bits.take(4) as usize + 1,
    };
    let code = Code::written(bits, count + runs)?;
    let mut at = 0;
    while at < size {
        if bits.ended() {
            return Err(Broken);
        }
        match code.read(bits)? {
            0 => at += 1,
            run if run <= runs => at += (1 << run) + bits.take(run as u32) as usize,
            own => {
                map[at] = (own - runs) as u8;
                at += 1;
            }
        }
    }
    if at > size {
        return Err(Broken);
    }
    if bits.take(1) == 1 {
        // Each says how far back the code was last used.
        let mut recent: Vec<u8> = (0..=255).collect();
        for own in &mut map {
            let which = usize::from(*own);
            let value = recent.remove(which);
            recent.insert(0, value);
            *own = value;
        }
    }
    Ok((map, count))
}

/// What the last two bytes say of the next letter.
fn context(mode: u32, one: u8, two: u8) -> usize {
    let first = |c: u8| -> u8 {
        const SIGNS: [u8; 16] = [
            8, 12, 16, 12, 12, 20, 12, 16, 24, 28, 12, 12, 32, 12, 36, 12,
        ];
        let letter = |c: u8, vowel: u8| match c | 32 {
            b'a' | b'e' | b'i' | b'o' | b'u' => vowel,
            _ => vowel + 4,
        };
        match c {
            9 | 10 | 13 => 4,
            32..=47 => SIGNS[usize::from(c - 32)],
            b'0'..=b'9' => 44,
            b':' | b';' => 32,
            b'<' | b'[' | b'{' => 24,
            b'=' => 40,
            b'>' | b']' | b'}' => 28,
            b'A'..=b'Z' => letter(c, 48),
            b'a'..=b'z' => letter(c, 56),
            0..=31 | 127 => 0,
            64 | 92 | 94..=96 | 63 | 124 | 126 => 12,
            128..=191 => c & 1,
            192.. => 2 + (c & 1),
        }
    };
    let second = |c: u8| -> u8 {
        match c {
            b'0'..=b'9' | b'A'..=b'Z' | 224.. => 2,
            b'a'..=b'z' => 3,
            33..=126 => 1,
            _ => 0,
        }
    };
    let size = |c: u8| -> u8 {
        match c {
            0 => 0,
            1..=15 => 1,
            16..=63 => 2,
            64..=127 => 3,
            128..=191 => 4,
            192..=239 => 5,
            240..=254 => 6,
            255 => 7,
        }
    };
    usize::from(match mode {
        0 => one & 63,
        1 => one >> 2,
        2 => first(one) | second(two),
        _ => size(one) << 3 | size(two),
    })
}

/// A word from the list, changed as it says.
fn word(out: &mut Vec<u8>, id: usize, length: usize) -> Result<(), Broken> {
    if !(4..=24).contains(&length) {
        return Err(Broken);
    }
    let bits = WORD_BITS[length];
    let before: usize = (4..length).map(|l| l << WORD_BITS[l]).sum();
    let from = before + length * (id & ((1 << bits) - 1));
    let (prefix, how, suffix) = CHANGES.get(id >> bits).ok_or(Broken)?;
    let mut word = &WORDS[from..from + length];
    out.extend_from_slice(prefix.as_bytes());
    match how {
        3..=11 => word = &word[usize::from(how - 2).min(length)..],
        12..=20 => word = &word[..length.saturating_sub(usize::from(how - 11))],
        _ => {}
    }
    let begun = out.len();
    out.extend_from_slice(word);
    let own = &mut out[begun..];
    let mut at = 0;
    while matches!(how, 1 | 2) && at < own.len() {
        let (step, turned, by) = match own[at] {
            c if c < 192 => (1, 0, if c.is_ascii_lowercase() { 32 } else { 0 }),
            c if c < 224 => (2, 1, 32),
            _ => (3, 2, 5),
        };
        if let Some(byte) = own.get_mut(at + turned) {
            *byte ^= by;
        }
        at += step;
        if *how == 1 {
            break;
        }
    }
    out.extend_from_slice(suffix.as_bytes());
    Ok(())
}

/// Unpacks `data`, which may come to at most `most` bytes.
pub fn unpack(data: &[u8], most: usize) -> Result<Vec<u8>, Broken> {
    let mut bits = Bits {
        data,
        at: 0,
        held: 0,
        count: 0,
    };
    let wide = match bits.take(1) {
        0 => 16,
        _ => match bits.take(3) {
            0 => match bits.take(3) {
                0 => 17,
                1 => return Err(Broken),
                n => 8 + n,
            },
            n => 17 + n,
        },
    };
    let window = (1usize << wide) - 16;
    let mut out = Vec::new();
    // The last four distances, the latest first.
    let mut recent = [4usize, 11, 15, 16];
    loop {
        if bits.ended() {
            return Err(Broken);
        }
        let last = bits.take(1) == 1;
        if last && bits.take(1) == 1 {
            break;
        }
        let nibbles = match bits.take(2) {
            3 => 0,
            n => 4 + n,
        };
        if nibbles == 0 {
            // Only something to go past.
            if bits.take(1) == 1 {
                return Err(Broken);
            }
            let n = bits.take(2);
            let skip = if n == 0 { 0 } else { bits.take(8 * n) + 1 };
            bits.align();
            for _ in 0..skip {
                if bits.ended() {
                    return Err(Broken);
                }
                bits.take(8);
            }
            if last {
                break;
            }
            continue;
        }
        let length = bits.take(4 * nibbles) as usize + 1;
        let end = out.len() + length;
        if end > most {
            return Err(Broken);
        }
        if !last && bits.take(1) == 1 {
            bits.align();
            while out.len() < end {
                if bits.ended() {
                    return Err(Broken);
                }
                out.push(bits.take(8) as u8);
            }
            continue;
        }
        part(&mut bits, &mut out, end, window, &mut recent)?;
        if last {
            break;
        }
    }
    if bits.ended() { Err(Broken) } else { Ok(out) }
}

fn part(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    end: usize,
    window: usize,
    recent: &mut [usize; 4],
) -> Result<(), Broken> {
    let mut letters = Blocks::read(bits)?;
    let mut commands = Blocks::read(bits)?;
    let mut distances = Blocks::read(bits)?;
    let postfix = bits.take(2);
    let direct = (bits.take(4) as usize) << postfix;
    let modes: Vec<u32> = (0..letters.kinds).map(|_| bits.take(2)).collect();
    let (letter_map, count) = contexts(bits, 64 * letters.kinds)?;
    let (distance_map, far) = contexts(bits, 4 * distances.kinds)?;
    let mut codes = |count: usize, size: usize| -> Result<Vec<Code>, Broken> {
        (0..count).map(|_| Code::written(bits, size)).collect()
    };
    let letter_codes = codes(count, 256)?;
    let command_codes = codes(commands.kinds, 704)?;
    let distance_codes = codes(far, 16 + direct + (48 << postfix))?;
    while out.len() < end {
        if bits.ended() {
            return Err(Broken);
        }
        let command = command_codes[commands.next(bits)?].read(bits)?;
        let cell = CELLS[command >> 6];
        let insert = usize::from(cell.0) + ((command >> 3) & 7);
        let copy = usize::from(cell.1) + (command & 7);
        let insert = long(&INSERT, insert, bits) as usize;
        let copy = long(&COPY, copy, bits) as usize;
        if out.len() + insert > end {
            return Err(Broken);
        }
        for _ in 0..insert {
            let kind = letters.next(bits)?;
            let back = |n: usize| out.len().checked_sub(n).map_or(0, |at| out[at]);
            let context = context(modes[kind], back(1), back(2));
            let code = &letter_codes[usize::from(letter_map[64 * kind + context])];
            out.push(code.read(bits)? as u8);
            if bits.ended() {
                return Err(Broken);
            }
        }
        if out.len() == end {
            break;
        }
        // The first commands use the last distance without saying so.
        let said = if command < 128 {
            0
        } else {
            let kind = distances.next(bits)?;
            let context = copy.clamp(2, 5) - 2;
            distance_codes[usize::from(distance_map[4 * kind + context])].read(bits)?
        };
        let distance = match said {
            0..=3 => recent[said],
            4..=15 => {
                let from = recent[usize::from(said >= 10)] as i64;
                let step = ((said - 4) % 6) as i64;
                let by = step / 2 + 1;
                let to = if step % 2 == 0 { from - by } else { from + by };
                usize::try_from(to).ok().filter(|&d| d > 0).ok_or(Broken)?
            }
            _ if said < 16 + direct => said - 15,
            _ => {
                let own = said - direct - 16;
                let wide = 1 + (own >> (postfix + 1)) as u32;
                let high = (own >> postfix) & 1;
                let low = own & ((1 << postfix) - 1);
                let from = ((2 + high) << wide) - 4;
                ((from + bits.take(wide) as usize) << postfix) + low + direct + 1
            }
        };
        let reach = window.min(out.len());
        if distance > reach {
            word(out, distance - reach - 1, copy)?;
            if out.len() > end {
                return Err(Broken);
            }
            continue;
        }
        if said != 0 {
            *recent = [distance, recent[0], recent[1], recent[2]];
        }
        if out.len() + copy > end {
            return Err(Broken);
        }
        let from = out.len() - distance;
        for at in from..from + copy {
            out.push(out[at]);
        }
    }
    Ok(())
}
