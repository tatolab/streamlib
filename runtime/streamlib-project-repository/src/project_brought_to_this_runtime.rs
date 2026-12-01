// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which runtime version last brought a project's packages and `.venv` to itself, and the
//! folders under its `imports/` its project file does not record. The version is kept in the
//! project's `.tatolab/`, beside its history: it says what this machine's copy was last made
//! current with, so it is never a file the project's history tracks.

use std::path::{Path, PathBuf};

use crate::PROJECT_RUNTIME_DIRECTORY;
use crate::core_project_import::CORE_PROJECT_IMPORT_FOLDER;
use crate::project_asset::PROJECT_IMPORTS_DIRECTORY;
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

/// Each folder under the `imports/` of the project at `project_directory` that `project_file`
/// records no import in, in name order: what an import leaves behind once the project file
/// stops recording it. The core project's link is never one, and neither is a file or a link.
pub fn every_unrecorded_import_folder_in(
    project_directory: &Path,
    project_file: &TatolabProjectFile,
) -> Vec<String> {
    let Ok(imports_directory) =
        std::fs::read_dir(project_directory.join(PROJECT_IMPORTS_DIRECTORY))
    else {
        return Vec::new();
    };
    let mut unrecorded_folders: Vec<String> = imports_directory
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|file_type| file_type.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|folder| {
            folder != CORE_PROJECT_IMPORT_FOLDER
                && !project_file
                    .dependencies
                    .iter()
                    .any(|import| &import.folder == folder)
        })
        .collect();
    unrecorded_folders.sort();
    unrecorded_folders
}

/// Remove each folder [`every_unrecorded_import_folder_in`] names, answering the ones removed.
/// The first folder that cannot be removed ends it, the ones before it gone.
pub fn remove_every_unrecorded_import_folder_in(
    project_directory: &Path,
    project_file: &TatolabProjectFile,
) -> std::io::Result<Vec<String>> {
    let unrecorded_folders = every_unrecorded_import_folder_in(project_directory, project_file);
    for folder in &unrecorded_folders {
        std::fs::remove_dir_all(
            project_directory
                .join(PROJECT_IMPORTS_DIRECTORY)
                .join(folder),
        )?;
    }
    Ok(unrecorded_folders)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project_file::ProjectImport;
    use std::collections::BTreeMap;
    use uuid::Uuid;

    fn a_project_recording_the_import_folders(folders: &[&str]) -> TatolabProjectFile {
        let mut project_file = TatolabProjectFile::of_a_new_project("desk");
        project_file.dependencies = folders
            .iter()
            .map(|folder| ProjectImport {
                project: Uuid::new_v4(),
                folder: (*folder).to_owned(),
                source: "/somewhere/else".to_owned(),
                version: "a-version".to_owned(),
                copied_files: BTreeMap::new(),
            })
            .collect();
        project_file
    }

    #[test]
    fn a_project_never_updated_was_last_updated_with_the_runtime_that_created_it() {
        let project = tempfile::tempdir().expect("a temporary directory");
        let mut project_file = TatolabProjectFile::of_a_new_project("desk");
        project_file.created_with_runtime = Some("0.71.3".to_owned());

        assert_eq!(
            the_runtime_version_the_project_was_last_updated_with(project.path(), &project_file),
            Some("0.71.3".to_owned())
        );
    }

    #[test]
    fn a_project_updated_with_this_runtime_says_so_whatever_created_it() {
        let project = tempfile::tempdir().expect("a temporary directory");
        let mut project_file = TatolabProjectFile::of_a_new_project("desk");
        project_file.created_with_runtime = Some("0.71.3".to_owned());

        record_the_project_updated_with_this_runtime(project.path()).expect("the record");

        assert_eq!(
            the_runtime_version_the_project_was_last_updated_with(project.path(), &project_file),
            Some(THIS_RUNTIME_VERSION.to_owned())
        );
    }

    #[test]
    fn a_project_recording_no_version_was_last_updated_with_none() {
        let project = tempfile::tempdir().expect("a temporary directory");
        let mut project_file = TatolabProjectFile::of_a_new_project("desk");
        project_file.created_with_runtime = None;

        assert_eq!(
            the_runtime_version_the_project_was_last_updated_with(project.path(), &project_file),
            None
        );
    }

    #[test]
    fn only_a_folder_the_project_file_does_not_record_is_unrecorded() {
        let project = tempfile::tempdir().expect("a temporary directory");
        let imports = project.path().join(PROJECT_IMPORTS_DIRECTORY);
        for folder in ["recorded", "left-behind", "another-left-behind"] {
            std::fs::create_dir_all(imports.join(folder)).expect("an import folder");
        }
        std::fs::write(imports.join("a-file"), b"").expect("a file");
        std::os::unix::fs::symlink(project.path(), imports.join(CORE_PROJECT_IMPORT_FOLDER))
            .expect("the core project's link");
        let project_file = a_project_recording_the_import_folders(&["recorded"]);

        assert_eq!(
            every_unrecorded_import_folder_in(project.path(), &project_file),
            ["another-left-behind", "left-behind"]
        );
    }

    #[test]
    fn removing_the_unrecorded_folders_leaves_every_recorded_one_and_the_core_link() {
        let project = tempfile::tempdir().expect("a temporary directory");
        let imports = project.path().join(PROJECT_IMPORTS_DIRECTORY);
        std::fs::create_dir_all(imports.join("recorded")).expect("an import folder");
        std::fs::create_dir_all(imports.join("left-behind").join("nodes")).expect("a folder");
        std::os::unix::fs::symlink(project.path(), imports.join(CORE_PROJECT_IMPORT_FOLDER))
            .expect("the core project's link");
        let project_file = a_project_recording_the_import_folders(&["recorded"]);

        let removed = remove_every_unrecorded_import_folder_in(project.path(), &project_file)
            .expect("the removal");

        assert_eq!(removed, ["left-behind"]);
        assert!(imports.join("recorded").is_dir());
        assert!(imports.join(CORE_PROJECT_IMPORT_FOLDER).is_symlink());
        assert!(!imports.join("left-behind").exists());
    }

    #[test]
    fn a_project_holding_no_imports_folder_has_no_unrecorded_folder() {
        let project = tempfile::tempdir().expect("a temporary directory");

        assert!(
            every_unrecorded_import_folder_in(
                project.path(),
                &TatolabProjectFile::of_a_new_project("desk")
            )
            .is_empty()
        );
    }
}
