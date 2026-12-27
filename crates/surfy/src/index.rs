// SPDX-License-Identifier: Apache-2.0
//! The pages Surfy knows, which words each has, and how well each answers a question
//! (BM25, with the words of the title counted several times).

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;

/// How many times a word of the title counts.
const TITLE_WEIGHT: u32 = 6;
const SNIPPET: usize = 220;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub url: String,
    pub title: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Index {
    /// Each site's little picture, a PNG, by the site's name.
    icons: HashMap<String, Vec<u8>>,
    documents: Vec<Document>,
    /// For each word, the documents that have it and how often.
    words: HashMap<String, Vec<(u32, u32)>>,
    /// The number of words of each document.
    lengths: Vec<u32>,
    total: u64,
}

/// The words of a text: runs of letters and figures, in small letters.
pub fn words_of(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && w.len() <= 60)
        .map(str::to_lowercase)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub url: String,
    pub title: String,
    pub snippet: String,
    /// The name of the site, where its picture is at hand.
    pub icon: Option<String>,
}

impl Index {
    /// Keeps the little picture of the site called `host`.
    pub fn set_icon(&mut self, host: &str, png: Vec<u8>) {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
        if !host.is_empty() && host.bytes().all(plain) {
            self.icons.insert(host.to_string(), png);
        }
    }

    pub fn icon(&self, host: &str) -> Option<&[u8]> {
        self.icons.get(host).map(Vec::as_slice)
    }

    /// The names of the sites something has been read of, in order.
    pub fn sites(&self) -> Vec<&str> {
        let mut sites: Vec<&str> = self
            .documents
            .iter()
            .filter_map(|d| host_in(&d.url))
            .collect();
        sites.sort_unstable();
        sites.dedup();
        sites
    }

    pub fn len(&self) -> usize {
        self.documents.len()
    }

    pub fn is_empty(&self) -> bool {
        self.documents.is_empty()
    }

    pub fn add(&mut self, document: Document) {
        let Ok(number) = u32::try_from(self.documents.len()) else {
            return;
        };
        let mut counts: HashMap<String, u32> = HashMap::new();
        let mut length = 0;
        for word in words_of(&document.title) {
            *counts.entry(word).or_default() += TITLE_WEIGHT;
        }
        for word in words_of(&document.text) {
            *counts.entry(word).or_default() += 1;
            length += 1;
        }
        for (word, count) in counts {
            self.words.entry(word).or_default().push((number, count));
        }
        self.lengths.push(length);
        self.total += u64::from(length);
        self.documents.push(document);
    }

    /// The best `most` pages for the question. Pages with all its words come first.
    pub fn search(&self, question: &str, most: usize) -> Vec<Hit> {
        let mut wanted: Vec<String> = words_of(question).take(12).collect();
        wanted.sort_unstable();
        wanted.dedup();
        let pages = self.documents.len() as f64;
        let average = (self.total as f64 / pages.max(1.0)).max(1.0);
        // For each page: how many of the words it has, and its score.
        let mut found: HashMap<u32, (usize, f64)> = HashMap::new();
        for word in &wanted {
            let Some(list) = self.words.get(word) else {
                continue;
            };
            let rare = (1.0 + (pages - list.len() as f64 + 0.5) / (list.len() as f64 + 0.5)).ln();
            for &(number, count) in list {
                let length = f64::from(self.lengths[number as usize]);
                let count = f64::from(count);
                let weight = count * 2.2 / (count + 1.2 * (0.25 + 0.75 * length / average));
                let entry = found.entry(number).or_default();
                entry.0 += 1;
                entry.1 += rare * weight;
            }
        }
        let mut best: Vec<(u32, (usize, f64))> = found.into_iter().collect();
        best.sort_by(|a, b| {
            let score = |x: &(u32, (usize, f64))| (x.1.0, x.1.1);
            let (a_score, b_score) = (score(a), score(b));
            b_score
                .0
                .cmp(&a_score.0)
                .then(b_score.1.total_cmp(&a_score.1))
                .then(a.0.cmp(&b.0))
        });
        best.into_iter()
            .take(most)
            .map(|(number, _)| {
                let d = &self.documents[number as usize];
                Hit {
                    url: d.url.clone(),
                    title: match d.title.as_str() {
                        "" => d.url.clone(),
                        title => title.to_string(),
                    },
                    snippet: snippet(&d.text, &wanted),
                    icon: host_in(&d.url)
                        .filter(|h| self.icons.contains_key(*h))
                        .map(str::to_string),
                }
            })
            .collect()
    }

    /// Writes all pages to `path`, one a line, so that no half file is ever left there.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let new = path.with_extension("new");
        let mut file = std::io::BufWriter::new(std::fs::File::create(&new)?);
        for d in &self.documents {
            let flat = |s: &str| s.replace(['\t', '\n', '\r'], " ");
            writeln!(
                file,
                "{}\t{}\t{}",
                flat(&d.url),
                flat(&d.title),
                flat(&d.text)
            )?;
        }
        file.flush()?;
        file.get_ref().sync_all()?;
        std::fs::rename(&new, path)?;
        // The pictures, one a line: the site's name and the bytes in hex.
        let mut icons = String::new();
        for (host, png) in &self.icons {
            let hex: String = png.iter().map(|b| format!("{b:02x}")).collect();
            icons.push_str(&format!("{host}\t{hex}\n"));
        }
        std::fs::write(&new, icons)?;
        std::fs::rename(&new, path.with_extension("icons"))
    }

    pub fn load(path: &Path) -> std::io::Result<Self> {
        let mut index = Index::default();
        for line in std::fs::read_to_string(path)?.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(url), Some(title), Some(text)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            index.add(Document {
                url: url.to_string(),
                title: title.to_string(),
                text: text.to_string(),
            });
        }
        for line in std::fs::read_to_string(path.with_extension("icons"))
            .unwrap_or_default()
            .lines()
        {
            if let Some((host, hex)) = line.split_once('\t')
                && let Some(png) = unhex(hex)
            {
                index.set_icon(host, png);
            }
        }
        Ok(index)
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|&[high, low]| {
            let digit = |b: u8| char::from(b).to_digit(16);
            u8::try_from(digit(high)? * 16 + digit(low)?).ok()
        })
        .collect()
}

/// The name of the site an address is at, without a port.
pub fn host_in(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    Some(host.split(':').next().unwrap_or(host))
}

/// A piece of the text around the first word asked for.
fn snippet(text: &str, wanted: &[String]) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    let has = |w: &&str| words_of(w).any(|w| wanted.contains(&w));
    let at = words.iter().position(has).unwrap_or(0);
    let from = at.saturating_sub(8);
    // Where the piece does not begin the text, that is said.
    let mut out = String::from(if from > 0 { "… " } else { "" });
    for word in &words[from..] {
        if out.len() + word.len() > SNIPPET {
            out.push('…');
            break;
        }
        if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}
