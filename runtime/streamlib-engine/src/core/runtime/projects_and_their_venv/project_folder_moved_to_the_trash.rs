// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::Path;

/// Move the project folder `project_directory` to this machine's Trash, so its owner can put it
/// back, answering why when it was not moved.
pub(crate) fn move_the_project_folder_to_the_trash(project_directory: &Path) -> Result<(), String> {
    let moved = move_a_folder_to_the_trash(project_directory);
    if moved.is_ok() {
        tracing::info!(
            project = %project_directory.display(),
            "moved the deleted project's folder to the Trash"
        );
    }
    moved
}

/// Move `folder` to this machine's Trash, so its owner can put it back, answering why when it
/// was not moved.
pub(crate) fn move_a_folder_to_the_trash(folder: &Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let moved = crate::apple::folder_moved_to_the_trash::move_the_folder_to_the_trash(folder);
    #[cfg(target_os = "linux")]
    let moved =
        crate::linux::folder_moved_to_the_freedesktop_trash::move_the_folder_to_the_trash(folder);
    #[cfg(windows)]
    let moved = Err(format!(
        "moving {} to the Recycle Bin is not supported on Windows yet",
        folder.display()
    ));
    moved
}
