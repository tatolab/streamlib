// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A test's project on disk, so every stream a test loads is a stream of a real project.

use std::path::Path;

use streamlib_project_repository::{PROJECT_FILE_NAME, TatolabProjectFile};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use uuid::Uuid;

use super::{OptionsForLoadingOneStream, ProjectLocation, StreamEnvironment};

/// The name a test's project carries in its `tatolab-project.json`.
pub const THE_NAME_OF_A_PROJECT_ON_DISK_FOR_A_TEST: &str = "test-project";

/// The options loading the stream `stream_name` of the project in `project_directory` under
/// the id `stream_name`, writing the project's `tatolab-project.json` when it holds none.
pub fn options_loading_a_stream_of_the_test_project_at(
    project_directory: &Path,
    stream_name: &str,
) -> OptionsForLoadingOneStream {
    OptionsForLoadingOneStream::at_stream_location(
        stream_name,
        the_location_of_a_stream_of_the_test_project_at(project_directory, stream_name),
    )
}

/// Where the stream `stream_name` of the project in `project_directory` lives, writing the
/// project's `tatolab-project.json` when it holds none; its stream asset's UUID is derived
/// from the project's and the stream's name.
pub fn the_location_of_a_stream_of_the_test_project_at(
    project_directory: &Path,
    stream_name: &str,
) -> ProjectLocation {
    let project = the_test_project_at(project_directory);
    ProjectLocation {
        project_directory: project_directory.to_path_buf(),
        project,
        stream_asset: Uuid::new_v5(&project, stream_name.as_bytes()),
    }
}

/// The type a node of the view `view_folder_name` of the test project in `project_directory`
/// carries, writing the project's `tatolab-project.json` when it holds none.
pub fn the_view_type_of_the_test_project_at(
    project_directory: &Path,
    view_folder_name: &str,
) -> String {
    streamlib_project_repository::the_view_type_of(
        the_test_project_at(project_directory),
        view_folder_name,
    )
}

fn the_test_project_at(project_directory: &Path) -> Uuid {
    if let Ok(project_file) = TatolabProjectFile::read_from_project_directory(project_directory) {
        return project_file.project;
    }
    let project_file =
        TatolabProjectFile::of_a_new_project(THE_NAME_OF_A_PROJECT_ON_DISK_FOR_A_TEST);
    create_directory_and_its_missing_parents_at_the_process_umask(project_directory)
        .expect("a test project's directory");
    std::fs::write(
        project_directory.join(PROJECT_FILE_NAME),
        project_file
            .canonical_bytes()
            .expect("a test project's file serializes"),
    )
    .expect("a test project's tatolab-project.json");
    project_file.project
}

pub fn options_loading_a_stream_of_the_test_project_in(
    stream_environment: StreamEnvironment,
    stream_name: &str,
) -> OptionsForLoadingOneStream {
    options_loading_a_stream_of_the_test_project_at(
        &stream_environment.project_directory,
        stream_name,
    )
    .in_stream_environment(stream_environment)
}
