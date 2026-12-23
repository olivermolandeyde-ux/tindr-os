// SPDX-License-Identifier: Apache-2.0
//! Reads a `.tindrapp`: the magic `VARDEPKG`, a format byte, the length of a JSON manifest
//! (u32, little endian), the manifest and the module.

use crate::Grant;
use alloc::string::String;
use alloc::vec::Vec;

const MAGIC: &[u8] = b"VARDEPKG";
const FORMAT: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package<'a> {
    pub name: String,
    /// The rights the app asks for, in the order its handles get their numbers.
    pub uses: Vec<Grant>,
    pub module: &'a [u8],
}

/// What is wrong with a package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BadPackage {
    NotAPackage,
    Manifest(&'static str),
    /// It asks for something ZELQA does not have.
    UnknownRight(String),
}

/// A JSON value, as far as a manifest needs it.
enum Json {
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
    Other,
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    depth: u8,
}

impl Reader<'_> {
    fn skip_space(&mut self) {
        while self
            .text
            .get(self.at)
            .is_some_and(|b| b.is_ascii_whitespace())
        {
            self.at += 1;
        }
    }

    fn take(&mut self, byte: u8) -> Option<()> {
        self.skip_space();
        (self.text.get(self.at) == Some(&byte)).then(|| self.at += 1)
    }

    fn string(&mut self) -> Option<String> {
        self.take(b'"')?;
        let mut out = Vec::new();
        loop {
            let b = *self.text.get(self.at)?;
            self.at += 1;
            match b {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let escaped = *self.text.get(self.at)?;
                    self.at += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'"' | b'\\' | b'/' => out.push(escaped),
                        b'u' => {
                            let digits = self.text.get(self.at..self.at + 4)?;
                            self.at += 4;
                            let code =
                                u32::from_str_radix(core::str::from_utf8(digits).ok()?, 16).ok()?;
                            let ch = char::from_u32(code)?;
                            out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        _ => return None,
                    }
                }
                _ => out.push(b),
            }
        }
    }

    fn value(&mut self) -> Option<Json> {
        self.skip_space();
        if self.depth > 16 {
            return None;
        }
        self.depth += 1;
        let value = match self.text.get(self.at)? {
            b'"' => Json::Text(self.string()?),
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                if self.take(b']').is_none() {
                    loop {
                        items.push(self.value()?);
                        if self.take(b',').is_none() {
                            self.take(b']')?;
                            break;
                        }
                    }
                }
                Json::List(items)
            }
            b'{' => {
                self.at += 1;
                let mut fields = Vec::new();
                if self.take(b'}').is_none() {
                    loop {
                        self.skip_space();
                        let name = self.string()?;
                        self.take(b':')?;
                        fields.push((name, self.value()?));
                        if self.take(b',').is_none() {
                            self.take(b'}')?;
                            break;
                        }
                    }
                }
                Json::Object(fields)
            }
            _ => {
                let start = self.at;
                while self
                    .text
                    .get(self.at)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || b"+-.".contains(b))
                {
                    self.at += 1;
                }
                if self.at == start {
                    return None;
                }
                Json::Other
            }
        };
        self.depth -= 1;
        Some(value)
    }
}

impl Json {
    fn field(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|f| f.0 == name).map(|f| &f.1),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        match self {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }
}

pub fn read(bytes: &[u8]) -> Result<Package<'_>, BadPackage> {
    let rest = bytes.strip_prefix(MAGIC).ok_or(BadPackage::NotAPackage)?;
    let (&format, rest) = rest.split_first().ok_or(BadPackage::NotAPackage)?;
    let (length, rest) = rest
        .split_first_chunk::<4>()
        .ok_or(BadPackage::NotAPackage)?;
    let length = u32::from_le_bytes(*length) as usize;
    if format != FORMAT || length > rest.len() {
        return Err(BadPackage::NotAPackage);
    }
    let (manifest, module) = rest.split_at(length);
    let mut reader = Reader {
        text: manifest,
        at: 0,
        depth: 0,
    };
    let manifest = reader
        .value()
        .ok_or(BadPackage::Manifest("it is not JSON"))?;
    let name = manifest.field("name").and_then(Json::text);
    let name = name.ok_or(BadPackage::Manifest("it has no name"))?;
    if manifest.field("kind").and_then(Json::text) != Some("app") {
        return Err(BadPackage::Manifest("it is not an app"));
    }
    let mut uses = Vec::new();
    if let Some(Json::List(asked)) = manifest.field("uses") {
        for right in asked {
            let kind = right.field("type").or(Some(right)).and_then(Json::text);
            let kind = kind.ok_or(BadPackage::Manifest("a right has no type"))?;
            let grant =
                Grant::from_name(kind).ok_or_else(|| BadPackage::UnknownRight(kind.into()))?;
            uses.push(grant);
        }
    }
    Ok(Package {
        name: name.into(),
        uses,
        module,
    })
}
