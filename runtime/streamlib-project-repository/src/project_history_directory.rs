// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a project holds its history, and the room its directory's path must leave for it.

use std::path::Path;

use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// Where a project's history sits, relative to the project: a bare Git repository the runtime alone writes.
pub const PROJECT_HISTORY_DIRECTORY: &str = ".tatolab/history.git";

/// How many characters a project directory's path may have on Windows: libgit2 refuses there a
/// history whose longest file, a pack being written, passes `MAX_PATH`.
const LONGEST_PROJECT_DIRECTORY_ON_WINDOWS: usize = {
    const MAX_PATH: usize = 260;
    const SHA1_HEX_DIGITS: usize = 40;
    MAX_PATH
        - "/".len()
        - PROJECT_HISTORY_DIRECTORY.len()
        - "/objects/pack/pack-.pack.lock".len()
        - SHA1_HEX_DIGITS
};

/// On Windows, refuse `project_directory` when its path leaves no room for the project's history
/// inside it.
pub fn refuse_a_project_directory_with_no_room_for_its_history(
    project_directory: &Path,
) -> Result<(), ProjectRepositoryRefusal> {
    let character_count = project_directory.to_string_lossy().chars().count();
    if cfg!(windows) && character_count > LONGEST_PROJECT_DIRECTORY_ON_WINDOWS {
        return Err(
            ProjectRepositoryRefusal::ProjectDirectoryTooLongForWindows {
                project_directory: project_directory.to_path_buf(),
                character_count,
                longest: LONGEST_PROJECT_DIRECTORY_ON_WINDOWS,
            },
        );
    }
    Ok(())
}
