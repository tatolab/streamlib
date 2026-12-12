// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project verb's project argument resolved to the one project id it means, through `list_open_projects`:
//! a project id, a display name exactly one project holds, or — omitted — the one project recorded
//! from the working directory. Anything else is refused listing the candidates' ids and display
//! names, so a script or an agent can name one by its id. The tools only ever see ids.

use std::path::{Path, PathBuf};

use streamlib_runtime_client_contract::local_api_wire_contract::{
    ListOpenProjectsToolResult, ListOpenProjectsToolResultProject,
};

use crate::TatolabCommandFailure;
use crate::project_actions_on_the_runtime::{ProjectActionTool, call_one_project_action_tool};

/// The id of the one project the runtime holds that `project_argument` names, or the one recorded
/// from the working directory when it is omitted.
pub(crate) fn project_id_the_project_argument_names_on_the_running_runtime(
    project_argument: Option<&str>,
) -> Result<String, TatolabCommandFailure> {
    let list_projects_result: ListOpenProjectsToolResult =
        call_one_project_action_tool(ProjectActionTool::ListOpenProjects, serde_json::Map::new())?;
    project_id_the_project_argument_names(&list_projects_result.projects, project_argument, || {
        let working_directory = crate::caller_working_directory()?;
        working_directory.canonicalize().map_err(|io_failure| {
            TatolabCommandFailure::refused(format!(
                "cannot resolve the working directory {}: {io_failure}",
                working_directory.display()
            ))
        })
    })
}

/// The id of the one project of `listed_projects` that `project_argument` names — its id, else a
/// display name only it holds — or, when it is omitted, the one whose project directory is the
/// one `read_the_resolved_working_directory` reads; else why not, listing the candidates. An empty
/// argument names nothing and is refused, so an unset variable never falls back to the working
/// directory.
pub(crate) fn project_id_the_project_argument_names(
    listed_projects: &[ListOpenProjectsToolResultProject],
    project_argument: Option<&str>,
    read_the_resolved_working_directory: impl FnOnce() -> Result<PathBuf, TatolabCommandFailure>,
) -> Result<String, TatolabCommandFailure> {
    match project_argument {
        Some("") => Err(
            "an empty project argument names no project; name one by its id or its display name, \
             or leave it out for the project loaded from the working directory"
                .to_owned(),
        ),
        Some(project_argument) => {
            project_id_named_by_id_or_display_name(listed_projects, project_argument)
        }
        None => project_id_recorded_from_the_directory(
            listed_projects,
            &read_the_resolved_working_directory()?,
        ),
    }
    .map_err(TatolabCommandFailure::refused)
}

fn project_id_named_by_id_or_display_name(
    listed_projects: &[ListOpenProjectsToolResultProject],
    project_argument: &str,
) -> Result<String, String> {
    if let Some(listed_project) = listed_projects
        .iter()
        .find(|listed_project| listed_project.project_id == project_argument)
    {
        return Ok(listed_project.project_id.clone());
    }
    the_one_candidates_project_id(
        listed_projects,
        |listed_project| listed_project.display_name == project_argument,
        || {
            format!(
                "no project in this runtime has the id or the display name \"{project_argument}\"{}",
                every_project_listed_as_a_candidate(listed_projects)
            )
        },
        |several| {
            format!("{several} projects are shown as \"{project_argument}\"; name one by its id")
        },
    )
}

fn project_id_recorded_from_the_directory(
    listed_projects: &[ListOpenProjectsToolResultProject],
    resolved_working_directory: &Path,
) -> Result<String, String> {
    let directory = resolved_working_directory.display();
    the_one_candidates_project_id(
        listed_projects,
        |listed_project| {
            listed_project.location.as_ref().is_some_and(|location| {
                location.project_directory.as_path() == resolved_working_directory
            })
        },
        || {
            format!(
                "no project in this runtime was loaded from {directory}; name one by its id or its \
                 display name{}",
                every_project_listed_as_a_candidate(listed_projects)
            )
        },
        |several| {
            format!(
                "{several} projects in this runtime were loaded from {directory}; name one by its id"
            )
        },
    )
}

/// The id of the one project of `listed_projects` that `is_a_candidate`; else `refusal_for_none`,
/// or `heading_for_several` over the candidates, one per line.
fn the_one_candidates_project_id(
    listed_projects: &[ListOpenProjectsToolResultProject],
    is_a_candidate: impl Fn(&ListOpenProjectsToolResultProject) -> bool,
    refusal_for_none: impl FnOnce() -> String,
    heading_for_several: impl FnOnce(usize) -> String,
) -> Result<String, String> {
    let candidates: Vec<&ListOpenProjectsToolResultProject> = listed_projects
        .iter()
        .filter(|listed_project| is_a_candidate(listed_project))
        .collect();
    match candidates.as_slice() {
        [the_one] => Ok(the_one.project_id.clone()),
        [] => Err(refusal_for_none()),
        several => Err(format!(
            "{}:\n{}",
            heading_for_several(several.len()),
            candidates_listed(several.iter().copied())
        )),
    }
}

/// `:` and every project the runtime holds, one per line, or that it holds none.
fn every_project_listed_as_a_candidate(
    listed_projects: &[ListOpenProjectsToolResultProject],
) -> String {
    if listed_projects.is_empty() {
        return ". This runtime holds no project.".to_owned();
    }
    format!(":\n{}", candidates_listed(listed_projects.iter()))
}

/// Each candidate on its own line: its id, then its display name in quotes.
fn candidates_listed<'listing>(
    candidates: impl Iterator<Item = &'listing ListOpenProjectsToolResultProject>,
) -> String {
    candidates
        .map(|candidate| format!("  {}  \"{}\"", candidate.project_id, candidate.display_name))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use streamlib_runtime_client_contract::local_api_wire_contract::{
        ListedProjectState, ProjectConditionOnTheWire, ProjectLoadOnTheWire,
        ProjectLocationOnTheWire,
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
            refusal.starts_with(
                "no project in this runtime has the id or the display name \"Hello\":\n"
            ),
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
        let refusal =
            project_id_the_project_argument_names(&the_machines_projects(), Some(""), || {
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
}
