// SPDX-License-Identifier: Apache-2.0
//! Surfy: a small search engine for a chosen list of sites. It reads each site as its
//! `robots.txt` allows, keeps the words of every page, ranks them for a question and
//! serves a plain page that needs no scripts.
//!
//! It runs on an ordinary server. Fetching and HTML reading are ZELQA's own.

#![forbid(unsafe_code)]

pub mod crawl;
pub use zelqa_png::ico as icon;
pub mod index;
pub mod net;
pub mod robots;
pub mod server;
pub mod text;

#[cfg(test)]
mod tests;
