// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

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
