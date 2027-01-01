// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A plain `git clone` works on Windows: every repository path fits its path limit, is a name it
//! can hold, stays distinct where case is ignored, and is no symlink, which git for Windows
//! writes as a text file holding the link's target.

use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[cfg(test)]
mod tests;

const GATE_NAME: &str = "check-paths-windows-can-check-out";

/// Windows limits a whole path to 259 characters, which leaves 99 for the folder a clone sits in.
const LONGEST_REPOSITORY_PATH_IN_UTF_16_UNITS: usize = 160;

const CHARACTERS_WINDOWS_REFUSES_IN_A_NAME: &[char] = &['<', '>', ':', '"', '|', '?', '*', '\\'];

/// Refused with any extension too: `aux.rs` names the device `AUX`. The superscript digits are
/// Windows' own rule; `LPT0`, `CONIN$` and `CONOUT$` are refused by git for Windows.
const DEVICE_NAMES_WINDOWS_RESERVES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "COM¹", "COM²", "COM³", "CONIN$", "CONOUT$", "LPT0", "LPT¹", "LPT²", "LPT³", "LPT1",
    "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Run the gate over every repository file.
pub fn run(workspace_root: &Path) -> Result<()> {
    let repository_paths = crate::list_repository_files_under(workspace_root, ".")?;
    crate::ensure_source_walking_gate_read_source(
        GATE_NAME,
        "the repository",
        repository_paths.len(),
        "a path that breaks `git clone` on Windows",
    )?;

    let mut failure_lines = refusals_of_repository_paths(&repository_paths);
    failure_lines.extend(
        symlinks_git_tracks(workspace_root)?
            .iter()
            .map(|symlink| format!("{symlink}: is a symlink — check in a real file instead")),
    );
    anyhow::ensure!(
        failure_lines.is_empty(),
        "{GATE_NAME} found {} violation(s):\n{}",
        failure_lines.len(),
        failure_lines.join("\n"),
    );

    tracing::info!(
        "{GATE_NAME}: {} repository paths check out on Windows",
        repository_paths.len(),
    );
    Ok(())
}

/// Read from git's own record of each file, since a checkout on Windows holds a link as a text file.
fn symlinks_git_tracks(workspace_root: &Path) -> Result<Vec<String>> {
    let output = std::process::Command::new("git")
        .args(["ls-files", "-z", "--stage"])
        .current_dir(workspace_root)
        .output()
        .context("failed to run `git ls-files --stage`")?;
    anyhow::ensure!(
        output.status.success(),
        "`git ls-files --stage` failed: {}",
        String::from_utf8_lossy(&output.stderr),
    );

    let tracked_files = String::from_utf8(output.stdout)
        .context("`git ls-files --stage` emitted non-UTF-8 paths")?;
    Ok(tracked_files
        .split('\0')
        .filter(|tracked_file| tracked_file.starts_with("120000 "))
        .filter_map(|tracked_file| tracked_file.split_once('\t'))
        .map(|(_, repository_path)| repository_path.to_owned())
        .collect())
}

/// One line for each reason Windows could not check out one of `repository_paths`.
fn refusals_of_repository_paths(repository_paths: &[String]) -> Vec<String> {
    let mut refusals = Vec::new();
    for repository_path in repository_paths {
        let path_length = repository_path.encode_utf16().count();
        if path_length > LONGEST_REPOSITORY_PATH_IN_UTF_16_UNITS {
            refusals.push(format!(
                "{repository_path}: is {path_length} characters long, over the \
                 {LONGEST_REPOSITORY_PATH_IN_UTF_16_UNITS} a clone on Windows has room for"
            ));
        }
        refusals.extend(
            repository_path
                .split('/')
                .filter_map(reason_windows_cannot_hold_the_name)
                .map(|reason| format!("{repository_path}: {reason}")),
        );
    }
    refusals.extend(paths_differing_only_in_case(repository_paths));
    refusals
}

fn reason_windows_cannot_hold_the_name(name: &str) -> Option<String> {
    if let Some(refused) = name.chars().find(|character| {
        *character < ' ' || CHARACTERS_WINDOWS_REFUSES_IN_A_NAME.contains(character)
    }) {
        return Some(format!("`{name}` holds {refused:?}, which Windows refuses"));
    }
    if name.ends_with(['.', ' ']) {
        return Some(format!(
            "`{name}` ends in a dot or a space, which Windows drops"
        ));
    }
    let name_before_its_extension = name.split('.').next().unwrap_or(name).trim_end();
    DEVICE_NAMES_WINDOWS_RESERVES
        .iter()
        .find(|device_name| name_before_its_extension.eq_ignore_ascii_case(device_name))
        .map(|device_name| format!("`{name}` names the Windows device {device_name}"))
}

/// Compares directories as well as files: `Assets/a.png` and `assets/b.png` land in one folder.
fn paths_differing_only_in_case(repository_paths: &[String]) -> BTreeSet<String> {
    let mut path_by_lowercase_path: BTreeMap<String, &str> = BTreeMap::new();
    let mut refusals = BTreeSet::new();
    for repository_path in repository_paths {
        let ends_of_directories = repository_path.match_indices('/').map(|(end, _)| end);
        for end in ends_of_directories.chain([repository_path.len()]) {
            let path = &repository_path[..end];
            let first_path_seen = *path_by_lowercase_path
                .entry(path.to_lowercase())
                .or_insert(path);
            if first_path_seen != path {
                refusals.insert(format!(
                    "{path}: differs from `{first_path_seen}` only in case"
                ));
                break;
            }
        }
    }
    refusals
}
