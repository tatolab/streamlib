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
mod tests {
    use super::*;

    #[test]
    fn each_built_target_is_read_and_everything_else_passed_over() {
        let messages = r#"{"reason":"build-script-executed","package_id":"x"}
not a message
{"reason":"compiler-artifact","target":{"name":"a_library"},"filenames":["/t/a.dll.lib","/t/a.dll"],"executable":null}
{"reason":"compiler-artifact","target":{"name":"a-program"},"filenames":["/t/p"],"executable":"/t/p"}
{"reason":"compiler-artifact"}
{"reason":"build-finished","success":true}"#;
        let built = |name: &str, executable: Option<&str>, files: &[&str]| BuiltCargoTarget {
            name: name.to_owned(),
            executable: executable.map(PathBuf::from),
            files: files.iter().map(PathBuf::from).collect(),
        };
        assert_eq!(
            targets_cargo_built(messages).collect::<Vec<_>>(),
            [
                built("a_library", None, &["/t/a.dll.lib", "/t/a.dll"]),
                built("a-program", Some("/t/p"), &["/t/p"]),
                built("", None, &[]),
            ]
        );
    }
}
