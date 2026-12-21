// SPDX-License-Identifier: Apache-2.0
//! System search index (M16 T7).
//!
//! A path index sorted by the case-folded file name. A query is a binary
//! search for the first name that is not smaller than the query, then a scan
//! over the matching prefix. With 100 000 entries a query touches O(log n)
//! keys plus the returned hits, independent of the disk or filesystem.
//! ASCII letters are folded to lower case; other UTF-8 bytes are compared as
//! they are, so `æ`, `ø` and `å` match exactly.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

use alloc::boxed::Box;
use alloc::vec::Vec;

/// One indexed file: the full path and the lower-cased file name used as key.
#[derive(Debug, Clone)]
struct Entry {
    key: Box<[u8]>,
    path: Box<str>,
}

/// A searchable set of file paths.
#[derive(Debug, Default, Clone)]
pub struct Index {
    entries: Vec<Entry>,
    sorted: bool,
}

/// The file name part of a path (after the last `/`).
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Lower-cases ASCII letters and keeps all other bytes unchanged.
pub fn fold(name: &str) -> Vec<u8> {
    name.bytes()
        .map(|b| if b.is_ascii_uppercase() { b + 32 } else { b })
        .collect()
}

impl Index {
    /// An empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one path. The index is sorted lazily on the first search.
    pub fn insert(&mut self, path: &str) {
        let key = fold(file_name(path)).into_boxed_slice();
        self.entries.push(Entry {
            key,
            path: path.into(),
        });
        self.sorted = false;
    }

    /// Number of indexed paths.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no path is indexed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Sorts the index by folded file name, then by path for a stable order.
    pub fn build(&mut self) {
        self.entries
            .sort_unstable_by(|a, b| a.key.cmp(&b.key).then_with(|| a.path.cmp(&b.path)));
        self.sorted = true;
    }

    /// Searches for paths whose file name starts with `query` (ASCII
    /// case-insensitive) and writes up to `max` paths into `out`. Returns the
    /// number of matches found, which can be larger than `max`. An empty
    /// query matches nothing.
    pub fn search<'a>(&'a self, query: &str, max: usize, out: &mut Vec<&'a str>) -> usize {
        out.clear();
        let needle = fold(query);
        if needle.is_empty() {
            return 0;
        }
        let entries = &self.entries;
        let start = entries.partition_point(|e| e.key.as_ref() < needle.as_slice());
        let mut total = 0usize;
        for entry in &entries[start..] {
            if !entry.key.starts_with(&needle) {
                break;
            }
            total += 1;
            if out.len() < max {
                out.push(&entry.path);
            }
        }
        total
    }

    /// True when the index has been sorted.
    pub fn is_sorted(&self) -> bool {
        self.sorted
    }

    /// Searches for paths whose folded file name equals, starts with or
    /// contains `query` (ASCII case-insensitive). Results are ordered by rank
    /// (exact, prefix, substring) and then by folded name and path, and at most
    /// `max` are written into `out`. Returns the total number of matches. An
    /// empty query or an unbuilt index matches nothing.
    pub fn query<'a>(&'a self, query: &str, max: usize, out: &mut Vec<Hit<'a>>) -> usize {
        out.clear();
        let needle = fold(query);
        if needle.is_empty() || !self.sorted {
            return 0;
        }
        let mut ranked: Vec<(&Entry, u8)> = Vec::new();
        for entry in &self.entries {
            let rank = if entry.key.as_ref() == needle.as_slice() {
                RANK_EXACT
            } else if entry.key.starts_with(&needle) {
                RANK_PREFIX
            } else if entry
                .key
                .windows(needle.len())
                .any(|window| window == needle.as_slice())
            {
                RANK_SUBSTRING
            } else {
                continue;
            };
            ranked.push((entry, rank));
        }
        ranked.sort_unstable_by(|(a, ra), (b, rb)| {
            ra.cmp(rb)
                .then_with(|| a.key.cmp(&b.key))
                .then_with(|| a.path.cmp(&b.path))
        });
        let total = ranked.len();
        for (entry, rank) in ranked.into_iter().take(max) {
            out.push(Hit {
                path: &entry.path,
                rank,
            });
        }
        total
    }
}

/// Exact file-name match.
pub const RANK_EXACT: u8 = 0;
/// File name starts with the query.
pub const RANK_PREFIX: u8 = 1;
/// File name contains the query.
pub const RANK_SUBSTRING: u8 = 2;

/// One ranked search hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit<'a> {
    pub path: &'a str,
    pub rank: u8,
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;
    use alloc::string::String;

    fn find(index: &Index, query: &str, max: usize) -> (usize, Vec<String>) {
        let mut out = Vec::new();
        let total = index.search(query, max, &mut out);
        (total, out.into_iter().map(String::from).collect())
    }

    #[test]
    fn folds_ascii_case_and_keeps_norwegian_letters() {
        assert_eq!(fold("Rapport.TXT"), b"rapport.txt");
        assert_eq!(fold("Årsregnskap_ÆØÅ"), "Årsregnskap_ÆØÅ".as_bytes());
        assert_eq!(file_name("/a/b/c.txt"), "c.txt");
        assert_eq!(file_name("plain"), "plain");
    }

    #[test]
    fn empty_query_matches_nothing() {
        let mut index = Index::new();
        index.insert("/a/b.txt");
        index.build();
        assert_eq!(find(&index, "", 10), (0, Vec::new()));
    }

    #[test]
    fn prefix_search_is_case_insensitive_and_ordered() {
        let mut index = Index::new();
        for p in [
            "/docs/rapport-2025.txt",
            "/docs/Rapport-2026.txt",
            "/docs/notat.txt",
            "/home/rapport.txt",
            "/docs/rapporter/x",
            "rapp",
        ] {
            index.insert(p);
        }
        index.build();
        let (total, hits) = find(&index, "RAPP", 10);
        assert_eq!(total, 4);
        assert_eq!(
            hits,
            alloc::vec![
                "rapp",
                "/docs/rapport-2025.txt",
                "/docs/Rapport-2026.txt",
                "/home/rapport.txt"
            ]
        );
        let (total, hits) = find(&index, "rapport-", 1);
        assert_eq!(total, 2);
        assert_eq!(hits, alloc::vec!["/docs/rapport-2025.txt"]);
        assert_eq!(find(&index, "ingen", 10).0, 0);
    }

    #[test]
    fn norwegian_letters_match_exactly() {
        let mut index = Index::new();
        index.insert("/hjem/Årsplan.txt");
        index.insert("/hjem/årsplan.txt");
        index.insert("/hjem/aarsplan.txt");
        index.build();
        assert_eq!(find(&index, "Års", 10).0, 1);
        assert_eq!(find(&index, "års", 10).0, 1);
        assert_eq!(find(&index, "aars", 10).0, 1);
    }

    #[test]
    fn hundred_thousand_files_are_found_by_prefix() {
        let mut index = Index::new();
        for i in 0..100_000u32 {
            let path = format!("/var/lib/dir{}/fil-{:06}.txt", i % 100, i);
            index.insert(&path);
        }
        index.insert("/docs/rapport-aarsregnskap-2026.txt");
        index.build();
        assert_eq!(index.len(), 100_001);
        assert!(index.is_sorted());
        // A name that exists as an exact prefix of one file.
        let (total, hits) = find(&index, "FIL-050000", 10);
        assert_eq!(total, 1);
        assert_eq!(hits, alloc::vec!["/var/lib/dir0/fil-050000.txt"]);
        // A prefix with 10 000 matches: the cap limits the output, not the count.
        let (total, hits) = find(&index, "fil-05", 25);
        assert_eq!(total, 10_000);
        assert_eq!(hits.len(), 25);
        assert!(hits.iter().all(|p| file_name(p).starts_with("fil-05")));
        // A hand-inserted document is found too.
        let (total, hits) = find(&index, "RAPPORT", 10);
        assert_eq!(total, 1);
        assert_eq!(hits, alloc::vec!["/docs/rapport-aarsregnskap-2026.txt"]);
        assert_eq!(find(&index, "finnes-ikke", 10).0, 0);
    }

    #[test]
    fn ranked_query_orders_exact_then_prefix_then_substring() {
        let mut index = Index::new();
        for p in [
            "/a/notat-report.txt",
            "/b/report.txt",
            "/c/report-2026.txt",
            "/d/Report.txt",
            "/e/unrelated.txt",
        ] {
            index.insert(p);
        }
        // An unbuilt index returns nothing.
        let mut out = Vec::new();
        assert_eq!(index.query("report", 10, &mut out), 0);
        drop(out);
        index.build();
        let mut out = Vec::new();
        let total = index.query("report.txt", 2, &mut out);
        assert_eq!(total, 3);
        assert_eq!(
            out,
            alloc::vec![
                Hit {
                    path: "/b/report.txt",
                    rank: RANK_EXACT,
                },
                Hit {
                    path: "/d/Report.txt",
                    rank: RANK_EXACT,
                },
            ]
        );
        let total = index.query("report", 10, &mut out);
        assert_eq!(total, 4);
        assert_eq!(out[0].rank, RANK_PREFIX);
        assert_eq!(out[0].path, "/c/report-2026.txt");
        assert_eq!(out[1].path, "/b/report.txt");
        assert_eq!(out[2].path, "/d/Report.txt");
        assert_eq!(out[3].rank, RANK_SUBSTRING);
        assert_eq!(out[3].path, "/a/notat-report.txt");
        let total = index.query("port", 10, &mut out);
        assert_eq!(total, 4);
        assert!(out.iter().all(|hit| hit.rank == RANK_SUBSTRING));
        assert_eq!(index.query("zzz", 10, &mut out), 0);
        assert_eq!(index.query("", 10, &mut out), 0);
        assert_eq!(index.query("report", 0, &mut out), 4);
        assert!(out.is_empty());
    }

    #[test]
    fn duplicate_paths_are_kept_and_stable() {
        let mut index = Index::new();
        index.insert("/b/same.txt");
        index.insert("/a/same.txt");
        index.insert("/a/same.txt");
        index.build();
        let (total, hits) = find(&index, "same", 10);
        assert_eq!(total, 3);
        assert_eq!(
            hits,
            alloc::vec!["/a/same.txt", "/a/same.txt", "/b/same.txt"]
        );
    }
}
