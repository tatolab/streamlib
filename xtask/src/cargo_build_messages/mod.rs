// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What `cargo build --message-format=json` says it built, wherever a `CARGO_TARGET_DIR` or a
//! `--target` triple put it.

use std::path::PathBuf;

/// One crate target cargo built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltCargoTarget {
    pub name: String,
    /// `None` for a target that is no program.
    pub executable: Option<PathBuf>,
    pub files: Vec<PathBuf>,
}

/// Every target the messages say was built, in their order. A line that is no message is passed
/// over.
pub fn targets_cargo_built(
    cargo_build_messages: &str,
) -> impl Iterator<Item = BuiltCargoTarget> + '_ {
    cargo_build_messages
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["reason"] == "compiler-artifact")
        .map(|message| BuiltCargoTarget {
            name: message["target"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            executable: message["executable"].as_str().map(PathBuf::from),
            files: message["filenames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|file| file.as_str().map(PathBuf::from))
                .collect(),
        })
}

#[cfg(test)]
mod tests;
