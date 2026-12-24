// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::core_project_import::CORE_PROJECT_IMPORT_FOLDER;
use crate::project_asset::PROJECT_IMPORTS_DIRECTORY;
use crate::project_file::{ProjectImport, TatolabProjectFile};
use crate::project_import_folders::every_unrecorded_import_folder_in;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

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
fn only_a_folder_the_project_file_does_not_record_is_unrecorded() {
    let project = tempfile::tempdir().expect("a temporary directory");
    let imports = project.path().join(PROJECT_IMPORTS_DIRECTORY);
    for folder in ["recorded", "left-behind", "another-left-behind"] {
        create_directory_and_its_missing_parents_at_the_process_umask(imports.join(folder))
            .expect("an import folder");
    }
    std::fs::write(imports.join("a-file"), b"").expect("a file");
    crate::directory_link::link_a_directory(
        project.path(),
        &imports.join(CORE_PROJECT_IMPORT_FOLDER),
    )
    .expect("the core project's link");
    let project_file = a_project_recording_the_import_folders(&["recorded"]);

    assert_eq!(
        every_unrecorded_import_folder_in(project.path(), &project_file),
        ["another-left-behind", "left-behind"]
    );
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
