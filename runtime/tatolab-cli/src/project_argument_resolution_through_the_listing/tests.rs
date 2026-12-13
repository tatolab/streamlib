// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    ListedProjectState, ProjectConditionOnTheWire, ProjectLoadOnTheWire, ProjectLocationOnTheWire,
};

use super::*;

fn listed(
    project_id: &str,
    display_name: &str,
    project_directory: Option<&str>,
    state: ListedProjectState,
) -> ListOpenProjectsToolResultProject {
    ListOpenProjectsToolResultProject {
        project_id: project_id.to_owned(),
        display_name: display_name.to_owned(),
        location: project_directory.map(|project_directory| {
            serde_json::from_value::<ProjectLocationOnTheWire>(serde_json::json!({
                "project_directory": project_directory,
                "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10",
            }))
            .unwrap()
        }),
        state,
        condition: Some(ProjectConditionOnTheWire::healthy(
            ProjectLoadOnTheWire::NotLoaded,
        )),
        node_count: None,
        failed_because: None,
        capture_devices_whose_access_was_never_asked_for: Vec::new(),
        action: None,
        step: None,
        time_held: false,
    }
}

fn the_machines_projects() -> Vec<ListOpenProjectsToolResultProject> {
    vec![
        listed(
            "hello-main-3f2a9c",
            "Hello camera",
            Some("/srv/hello"),
            ListedProjectState::Running,
        ),
        listed(
            "rig-front-0a1b2c",
            "camera",
            Some("/srv/rig"),
            ListedProjectState::Closed,
        ),
        listed(
            "rig-back-9f8e7d",
            "camera",
            Some("/srv/rig"),
            ListedProjectState::Failed,
        ),
        listed("main", "main", None, ListedProjectState::Failed),
    ]
}

/// What `project_id_the_project_argument_names` answers over `listed_projects` from
/// `working_directory`, a refusal read as its message.
fn resolved_over(
    listed_projects: &[ListOpenProjectsToolResultProject],
    project_argument: Option<&str>,
    working_directory: &str,
) -> Result<String, String> {
    project_id_the_project_argument_names(listed_projects, project_argument, || {
        Ok(PathBuf::from(working_directory))
    })
    .map_err(|refusal| {
        refusal
            .message_for_the_user
            .expect("a refusal names its reason")
    })
}

fn resolved(project_argument: Option<&str>, working_directory: &str) -> Result<String, String> {
    resolved_over(
        &the_machines_projects(),
        project_argument,
        working_directory,
    )
}

#[test]
fn an_argument_naming_a_projects_id_resolves_to_it_wherever_the_command_runs() {
    assert_eq!(
        resolved(Some("rig-back-9f8e7d"), "/srv/hello"),
        Ok("rig-back-9f8e7d".to_owned())
    );
    assert_eq!(resolved(Some("main"), "/"), Ok("main".to_owned()));
}

#[test]
fn an_argument_naming_a_display_name_one_project_holds_resolves_to_that_projects_id() {
    assert_eq!(
        resolved(Some("Hello camera"), "/"),
        Ok("hello-main-3f2a9c".to_owned())
    );
}

#[test]
fn an_id_wins_over_a_display_name_another_project_holds() {
    let mut listed_projects = the_machines_projects();
    listed_projects.push(listed(
        "desk-main-112233",
        "hello-main-3f2a9c",
        Some("/srv/desk"),
        ListedProjectState::Running,
    ));

    assert_eq!(
        resolved_over(&listed_projects, Some("hello-main-3f2a9c"), "/"),
        Ok("hello-main-3f2a9c".to_owned())
    );
}

#[test]
fn a_display_name_several_projects_hold_is_refused_listing_each_by_id_and_display_name() {
    assert_eq!(
        resolved(Some("camera"), "/srv/hello"),
        Err(
            "2 projects are shown as \"camera\"; name one by its id:\n  \
             rig-front-0a1b2c  \"camera\"\n  rig-back-9f8e7d  \"camera\""
                .to_owned()
        )
    );
}

#[test]
fn an_argument_naming_no_project_is_refused_listing_every_project() {
    let refusal = resolved(Some("Hello"), "/srv/hello").unwrap_err();

    assert!(
        refusal
            .starts_with("no project in this runtime has the id or the display name \"Hello\":\n"),
        "{refusal}"
    );
    for project_id in [
        "hello-main-3f2a9c",
        "rig-front-0a1b2c",
        "rig-back-9f8e7d",
        "main",
    ] {
        assert!(
            refusal.contains(&format!("  {project_id}  \"")),
            "{refusal}"
        );
    }
}

#[test]
fn a_named_project_never_reads_the_working_directory() {
    let resolved = project_id_the_project_argument_names(
        &the_machines_projects(),
        Some("Hello camera"),
        || panic!("an explicit argument needs no working directory"),
    );

    assert_eq!(resolved.unwrap(), "hello-main-3f2a9c");
}

#[test]
fn an_omitted_argument_is_the_one_project_recorded_from_the_working_directory() {
    assert_eq!(
        resolved(None, "/srv/hello"),
        Ok("hello-main-3f2a9c".to_owned())
    );
}

#[test]
fn an_empty_argument_is_refused_and_never_read_as_the_working_directorys_project() {
    let refusal = project_id_the_project_argument_names(&the_machines_projects(), Some(""), || {
        panic!("an empty argument is not an omitted one")
    })
    .unwrap_err()
    .message_for_the_user
    .unwrap();

    assert!(
        refusal.starts_with("an empty project argument names no project"),
        "{refusal}"
    );
}

#[test]
fn an_omitted_argument_counts_closed_and_failed_projects_of_the_directory() {
    let listed_projects = vec![listed(
        "rig-back-9f8e7d",
        "camera",
        Some("/srv/rig"),
        ListedProjectState::Failed,
    )];

    assert_eq!(
        resolved_over(&listed_projects, None, "/srv/rig"),
        Ok("rig-back-9f8e7d".to_owned())
    );
}

#[test]
fn a_directory_several_projects_were_loaded_from_is_refused_listing_them() {
    assert_eq!(
        resolved(None, "/srv/rig"),
        Err(
            "2 projects in this runtime were loaded from /srv/rig; name one by its id:\n  \
             rig-front-0a1b2c  \"camera\"\n  rig-back-9f8e7d  \"camera\""
                .to_owned()
        )
    );
}

#[test]
fn a_directory_no_project_was_loaded_from_is_refused_listing_every_project() {
    let refusal = resolved(None, "/srv/hello/nodes").unwrap_err();

    assert!(
        refusal.starts_with(
            "no project in this runtime was loaded from /srv/hello/nodes; name one by its id \
             or its display name:\n"
        ),
        "a subdirectory of a project is not the project: {refusal}"
    );
    assert!(
        refusal.contains("  hello-main-3f2a9c  \"Hello camera\""),
        "{refusal}"
    );
}

#[test]
fn a_runtime_holding_no_project_says_so() {
    assert_eq!(
        resolved_over(&[], None, "/srv/hello"),
        Err(
            "no project in this runtime was loaded from /srv/hello; name one by its id or its \
             display name. This runtime holds no project."
                .to_owned()
        )
    );
}
