// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[test]
fn the_listing_runs_its_entry_isolated_in_the_projects_venv() {
    let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();

    let command = project_ocio_listing_command(
        &the_projects_venv_interpreter(project_directory.path()),
        project_directory.path(),
    );

    let arguments: Vec<_> = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        arguments,
        [
            "-X",
            "utf8",
            "-I",
            "-m",
            PROJECT_COLOR_CONFIG_LISTING_ENTRY_MODULE
        ]
    );
    assert_eq!(command.get_current_dir(), Some(project_directory.path()));
    assert_eq!(
        command.get_program(),
        the_projects_venv_interpreter(project_directory.path())
    );
}

#[test]
fn a_listing_whose_interpreter_cannot_start_is_refused_naming_the_project() {
    let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();

    let refusal = list_a_projects_color_config(project_directory.path())
        .unwrap_err()
        .to_string();

    assert!(
        refusal.contains("color config") && refusal.contains("could not be started"),
        "{refusal}"
    );
}
