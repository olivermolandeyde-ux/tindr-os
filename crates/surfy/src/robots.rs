// SPDX-License-Identifier: Apache-2.0
//! `robots.txt` (RFC 9309): which paths of a site may be fetched.

/// The most rules one site may give, and the longest of them.
const MOST_RULES: usize = 1000;
const MOST_PATTERN: usize = 2048;

/// The rules that hold for Surfy on one site.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    /// Pattern, and whether it allows.
    rules: Vec<(String, bool)>,
    /// Seconds the site asks to have between two requests.
    pub delay: Option<u64>,
}

impl Rules {
    /// Nothing of the site may be fetched.
    pub fn nothing() -> Self {
        Rules {
            rules: vec![("/".to_string(), false)],
            delay: None,
        }
    }

    /// Reads the groups that name `agent`, or those for everyone when none does.
    pub fn parse(text: &str, agent: &str) -> Self {
        let mut mine = Rules::default();
        let mut all = Rules::default();
        let mut named = false;
        // Which of the two the lines being read belong to.
        let (mut to_mine, mut to_all, mut in_names) = (false, false, false);
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            if key == "user-agent" {
                if !in_names {
                    (to_mine, to_all) = (false, false);
                    in_names = true;
                }
                if value == "*" {
                    to_all = true;
                } else if value.eq_ignore_ascii_case(agent) {
                    to_mine = true;
                    named = true;
                }
                continue;
            }
            in_names = false;
            for (rules, wanted) in [(&mut mine, to_mine), (&mut all, to_all)] {
                if !wanted || rules.rules.len() >= MOST_RULES || value.len() > MOST_PATTERN {
                    continue;
                }
                match key.as_str() {
                    "allow" if !value.is_empty() => rules.rules.push((value.to_string(), true)),
                    "disallow" if !value.is_empty() => {
                        rules.rules.push((value.to_string(), false));
                    }
                    "crawl-delay" => rules.delay = value.parse().ok(),
                    _ => {}
                }
            }
        }
        if named { mine } else { all }
    }

    /// Whether the path, with its query, may be fetched: the longest rule that fits
    /// decides, and allowing wins a tie.
    pub fn allows(&self, path: &str) -> bool {
        let mut best: (usize, bool) = (0, true);
        for (pattern, allow) in &self.rules {
            let length = pattern.len();
            if fits(pattern, path) && (length > best.0 || (length == best.0 && *allow)) {
                best = (length, *allow);
            }
        }
        best.1
    }
}

/// Whether `path` begins as `pattern` says: `*` is anything, `$` at the end is the end.
fn fits(pattern: &str, path: &str) -> bool {
    let (pattern, whole) = match pattern.strip_suffix('$') {
        Some(rest) => (rest, true),
        None => (pattern, false),
    };
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = path.strip_prefix(first) else {
        return false;
    };
    let parts: Vec<&str> = parts.collect();
    for (i, part) in parts.iter().enumerate() {
        // The last part of a pattern that names the end must stand at the end.
        if whole && i + 1 == parts.len() {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    !whole || rest.is_empty()
}
