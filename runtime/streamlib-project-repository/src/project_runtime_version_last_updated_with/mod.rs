// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which runtime version last brought a project's packages and `.venv` to itself. It is kept
//! in the project's `.tatolab/`, beside its history: it says what this machine's copy was last
//! made current with, so it is never a file the project's history tracks.

use std::path::{Path, PathBuf};

use crate::PROJECT_RUNTIME_DIRECTORY;
use crate::project_file::{THIS_RUNTIME_VERSION, TatolabProjectFile};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

/// The file in a project's `.tatolab/` holding the runtime version it was last updated with.
const RUNTIME_VERSION_LAST_UPDATED_WITH_FILE_NAME: &str = "runtime-version-last-updated-with";

fn the_runtime_version_last_updated_with_file_in(project_directory: &Path) -> PathBuf {
    project_directory
        .join(PROJECT_RUNTIME_DIRECTORY)
        .join(RUNTIME_VERSION_LAST_UPDATED_WITH_FILE_NAME)
}

/// The runtime version the project at `project_directory` was last updated with: the one a
/// from-scratch load recorded, or, before any, the one `project_file` says created it. `None`
/// for a project that records neither.
pub fn the_runtime_version_the_project_was_last_updated_with(
    project_directory: &Path,
    project_file: &TatolabProjectFile,
) -> Option<String> {
    std::fs::read_to_string(the_runtime_version_last_updated_with_file_in(
        project_directory,
    ))
    .ok()
    .map(|recorded| recorded.trim().to_owned())
    .filter(|recorded| !recorded.is_empty())
    .or_else(|| project_file.created_with_runtime.clone())
}

/// Record that the project at `project_directory` was updated with this runtime's version.
pub fn record_the_project_updated_with_this_runtime(
    project_directory: &Path,
) -> std::io::Result<()> {
    let version_file = the_runtime_version_last_updated_with_file_in(project_directory);
    if let Some(runtime_directory) = version_file.parent() {
        create_directory_and_its_missing_parents_at_the_process_umask(runtime_directory)?;
    }
    std::fs::write(version_file, format!("{THIS_RUNTIME_VERSION}\n"))
}

#[cfg(test)]
mod tests;
