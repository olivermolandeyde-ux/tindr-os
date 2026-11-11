// SPDX-License-Identifier: Apache-2.0
//! Small process and path helpers.

use std::path::PathBuf;
use std::process::Command;

pub fn repo_root() -> PathBuf {
    // xtask lives at <root>/xtask.
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().map(PathBuf::from).unwrap_or(manifest)
}

pub fn cmd(program: &str) -> Command {
    let mut c = Command::new(program);
    c.current_dir(repo_root());
    c
}

/// Runs a command to completion, echoing it, and fails on a non-zero exit.
pub fn run(c: &mut Command) -> Result<(), String> {
    let shown = format!(
        "{} {}",
        c.get_program().to_string_lossy(),
        c.get_args()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    );
    eprintln!("$ {shown}");
    let status = c
        .status()
        .map_err(|e| format!("failed to start `{shown}`: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`{shown}` failed with {status}"))
    }
}
