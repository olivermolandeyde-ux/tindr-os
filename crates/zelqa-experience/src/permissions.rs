// SPDX-License-Identifier: Apache-2.0
//! Permission report: which rights each app declares, which the Ledger
//! granted and which it denied.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Access summary for one app.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AppAccess {
    pub app: String,
    pub declared: Vec<String>,
    pub granted: Vec<String>,
}

/// All apps' access summaries in insertion order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccessReport {
    apps: Vec<AppAccess>,
}

impl AccessReport {
    /// An empty report.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one app. Both lists are sorted and deduplicated; empty names are
    /// ignored. Returns `false` for an empty app name.
    pub fn add(&mut self, app: &str, declared: &[&str], granted: &[&str]) -> bool {
        if app.is_empty() {
            return false;
        }
        let declared = sorted_unique(declared);
        let granted = sorted_unique(granted);
        self.apps.push(AppAccess {
            app: String::from(app),
            declared,
            granted,
        });
        true
    }

    /// All entries.
    pub fn apps(&self) -> &[AppAccess] {
        &self.apps
    }

    /// Rights the app asked for but did not get.
    pub fn denied(&self, index: usize) -> Vec<String> {
        match self.apps.get(index) {
            Some(access) => access
                .declared
                .iter()
                .filter(|right| !access.granted.contains(right))
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    }

    /// Rights the app was granted without declaring them.
    pub fn extra(&self, index: usize) -> Vec<String> {
        match self.apps.get(index) {
            Some(access) => access
                .granted
                .iter()
                .filter(|right| !access.declared.contains(right))
                .cloned()
                .collect(),
            None => Vec::new(),
        }
    }

    /// Stable accessibility lines, one per app.
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.apps.len());
        for (index, access) in self.apps.iter().enumerate() {
            let denied = self.denied(index);
            let extra = self.extra(index);
            out.push(format!(
                "app {}: declared={} granted={} denied={} extra={}",
                access.app,
                join_or_dash(&access.declared),
                join_or_dash(&access.granted),
                join_or_dash(&denied),
                join_or_dash(&extra),
            ));
        }
        out
    }
}

/// The installed signed app packages and their manifest rights, read from the
/// shared permission file that also signs the initrd packages.
const INSTALLED: &str = include_str!("../../../assets/apps/permissions.txt");

/// System paths are read-only for applications; a declared write rule that
/// targets `/system` is denied by the sandbox policy.
pub fn policy_allows(right: &str) -> bool {
    match right.strip_prefix("perm.file.write = ") {
        Some(path) => !(path == "/system" || path.starts_with("/system/")),
        None => true,
    }
}

/// Builds the access report for the installed packages: every declared right
/// is granted unless the sandbox policy refuses it (writes under `/system`).
pub fn installed_packages() -> AccessReport {
    let mut report = AccessReport::new();
    let mut names: Vec<&str> = Vec::new();
    let mut declared: Vec<Vec<&str>> = Vec::new();
    let mut granted: Vec<Vec<&str>> = Vec::new();
    for line in INSTALLED.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (app, right) = line.split_once('|').unwrap_or((line, ""));
        let index = match names.iter().position(|name| *name == app) {
            Some(index) => index,
            None => {
                names.push(app);
                declared.push(Vec::new());
                granted.push(Vec::new());
                names.len() - 1
            }
        };
        if !right.is_empty() {
            declared[index].push(right);
            if policy_allows(right) {
                granted[index].push(right);
            }
        }
    }
    for index in 0..names.len() {
        let _ = report.add(names[index], &declared[index], &granted[index]);
    }
    report
}

fn sorted_unique(rights: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = rights
        .iter()
        .filter(|right| !right.is_empty())
        .map(|right| String::from(*right))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn join_or_dash(list: &[String]) -> String {
    if list.is_empty() {
        String::from("-")
    } else {
        list.join(",")
    }
}
