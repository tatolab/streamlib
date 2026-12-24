// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each package ships the repository's license files as copies of its own, since a wheel build
//! refuses a license file outside the package. This gate holds every copy equal to the original.

use anyhow::{Context, Result};
use std::path::Path;

#[cfg(test)]
mod tests;

const GATE_NAME: &str = "check-license-file-copies";

/// Run the gate over every copy under `packages/` and `sdk/`.
pub fn run(workspace_root: &Path) -> Result<()> {
    let mut repository_paths = crate::list_repository_files_under(workspace_root, "packages")?;
    repository_paths.extend(crate::list_repository_files_under(workspace_root, "sdk")?);

    let mut copies_compared = 0;
    let mut failure_lines = Vec::new();
    for copy_path in &repository_paths {
        let Some(original_path) = original_copied_at(copy_path) else {
            continue;
        };
        copies_compared += 1;
        let read = |repository_path: &str| {
            std::fs::read(workspace_root.join(repository_path))
                .with_context(|| format!("reading {repository_path}"))
        };
        if read(copy_path)? != read(original_path)? {
            failure_lines.push(format!(
                "{copy_path}: differs from {original_path} — run `cp {original_path} {copy_path}`"
            ));
        }
    }

    crate::ensure_source_walking_gate_read_source(
        GATE_NAME,
        "packages/ and sdk/",
        copies_compared,
        "a package shipping an out-of-date license",
    )?;
    anyhow::ensure!(
        failure_lines.is_empty(),
        "{GATE_NAME} found {} violation(s):\n{}",
        failure_lines.len(),
        failure_lines.join("\n"),
    );

    tracing::info!("{GATE_NAME}: {copies_compared} copies match their originals");
    Ok(())
}

/// The repository's own license file that `repository_path` is a copy of. A package under
/// `packages/` has third-party notices of its own; one under `sdk/` ships the engine workspace's.
fn original_copied_at(repository_path: &str) -> Option<&'static str> {
    let mut path_parts = repository_path.split('/');
    match (
        path_parts.next()?,
        path_parts.next()?,
        path_parts.next()?,
        path_parts.next(),
    ) {
        ("packages" | "sdk", _, "LICENSE", None) => Some("LICENSE"),
        ("sdk", _, "THIRD-PARTY-NOTICES.md", None) => Some("THIRD-PARTY-NOTICES.md"),
        _ => None,
    }
}
