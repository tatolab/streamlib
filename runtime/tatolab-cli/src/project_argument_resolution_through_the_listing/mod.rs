// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project verb's project argument resolved to the one project id it means, through `list_open_projects`:
//! a project id, a display name exactly one project holds, or — omitted — the one project recorded
//! from the working directory. Anything else is refused listing the candidates' ids and display
//! names, so a script or an agent can name one by its id. The tools only ever see ids.

use std::path::{Path, PathBuf};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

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
        resolve_every_link_in(&working_directory).map_err(|io_failure| {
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
mod tests;
