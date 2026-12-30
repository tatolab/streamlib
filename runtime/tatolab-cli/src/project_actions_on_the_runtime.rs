// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The projects the machine's runtime holds, managed one call at a time: `new`, `open`, `reload`,
//! `close`, `rm`, `cancel`, `projects` and `clock`, each the
//! local API tool of the same purpose, and the lines or table each prints. A verb naming one
//! project resolves its project argument to an id through `list_open_projects` first. `open`, `reload` and
//! `dev` share the project load request.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::Duration;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use serde::de::DeserializeOwned;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    CancelProjectActionToolResult, CreateProjectToolResult, DiagnosticKindOnTheWire,
    DiagnosticOnTheWire, DiagnosticPlaceOnTheWire, ListOpenProjectsToolResult,
    ListOpenProjectsToolResultProject, ListedProjectState, ProjectActionQueuedToolResult,
    ProjectActionStateOnTheWire, ProjectConditionOnTheWire, ProjectHealthOnTheWire,
    RemoveProjectToolResult, SetProjectClockScaleToolResult,
};

use crate::TatolabCommandFailure;
use crate::local_api_mcp_tool_client::ONE_SHOT_VERB_TOOL_CALL_TIMEOUT;
use crate::machine_runtime_local_api_socket::call_one_tool_of_the_running_runtime;
use crate::project_argument_resolution_through_the_listing::project_id_the_project_argument_names_on_the_running_runtime;
use crate::verb_output_table::rendered_padded_table;
use crate::verb_standard_output::write_verb_standard_output;

/// A local API tool that opens, closes or reads the projects the runtime holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectActionTool {
    /// Queues the open of a project, which loads each of its projects running.
    OpenProject,
    /// Queues a soft re-load from disk of every project of an open project.
    ReloadProject,
    /// Queues the close of an open project: every project of it stopped and unloaded.
    CloseProject,
    /// Creates a project and queues its load.
    CreateProject,
    /// Unloads every project of a project and forgets every record of it.
    RemoveProject,
    /// Drops a queued project action, or stops a running one at its step.
    CancelProjectAction,
    /// Lists the projects the runtime holds.
    ListOpenProjects,
    /// Runs a started project's scaled clock at a new scale.
    SetProjectClockScale,
}

impl ProjectActionTool {
    /// The tool's name on the local API.
    pub(crate) fn tool_name(self) -> &'static str {
        match self {
            ProjectActionTool::OpenProject => "open_project",
            ProjectActionTool::ReloadProject => "reload_project",
            ProjectActionTool::CloseProject => "close_project",
            ProjectActionTool::CreateProject => "create_project",
            ProjectActionTool::RemoveProject => "remove_project",
            ProjectActionTool::CancelProjectAction => "cancel_project_action",
            ProjectActionTool::ListOpenProjects => "list_open_projects",
            ProjectActionTool::SetProjectClockScale => "set_project_clock_scale",
        }
    }
}

/// The short help of a verb's project argument.
pub(crate) const PROJECT_ARGUMENT_HELP: &str = "The project: its id, or a display name only it holds \
    (default: the project loaded from the working directory)";

/// The long help of a verb's project argument.
pub(crate) const PROJECT_ARGUMENT_LONG_HELP: &str = "The project: a project id, or a display name \
    exactly one project holds. Omitted, it is the one project loaded from the working directory, \
    closed and failed ones included. An argument several projects match, or none, is refused \
    listing each candidate's id and display name.";

/// What `projects` prints when the runtime holds none.
const NO_PROJECTS_IN_THIS_RUNTIME_LINE: &str = "No projects in this runtime.\n";

/// What `projects` prints in place of a node count for a project that is not loaded.
const NOT_LOADED_NODE_COUNT_CELL: &str = "-";

/// What `projects` prints in place of a step for a preparing project whose action waits its turn.
const PROJECT_ACTION_STILL_QUEUED_CELL: &str = "queued";

/// The `PROJECT` cell of a project with no location: a record an earlier runtime
/// wrote.
const NO_LOCATION_CELL: &str = "-";

/// What `open`, `reload` and `dev` ask the runtime to load: the project, every project asset of its
/// `projects/` graph documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectLoadRequest {
    /// The absolute project directory the runtime loads, symlinks resolved.
    pub(crate) project_directory: String,
}

impl ProjectLoadRequest {
    /// The request for the project `--dir` names against `caller_working_directory`, else the
    /// working directory itself.
    pub(crate) fn of_the_project_a_verb_names(
        caller_working_directory: &Path,
        requested_project_directory: Option<&Path>,
    ) -> Result<Self, TatolabCommandFailure> {
        let project_directory = the_project_directory_a_verb_names(
            caller_working_directory,
            requested_project_directory,
        )?;
        Ok(Self {
            project_directory: utf8_text_of(
                "the project directory",
                project_directory.as_os_str(),
            )?,
        })
    }

    /// The arguments of every tool that names this request's project and nothing else.
    pub(crate) fn project_tool_arguments(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut project_arguments = serde_json::Map::new();
        project_arguments.insert(
            "project_directory".to_owned(),
            self.project_directory.clone().into(),
        );
        project_arguments
    }
}

/// `value` as text, refused naming `what_it_names` when it is not UTF-8: the local API carries
/// text.
fn utf8_text_of(
    what_it_names: &str,
    value: &std::ffi::OsStr,
) -> Result<String, TatolabCommandFailure> {
    value.to_str().map(str::to_owned).ok_or_else(|| {
        TatolabCommandFailure::refused(format!(
            "{what_it_names} {} is not UTF-8, which the runtime's local API cannot carry",
            Path::new(value).display()
        ))
    })
}

/// The answer `tool` gave, read as `ToolResult`, or the refusal naming what it was instead, for
/// each caller to wrap in its own failure.
pub(crate) fn tool_result_from<ToolResult: DeserializeOwned>(
    tool_name: &str,
    tool_result_text: &str,
) -> Result<ToolResult, String> {
    serde_json::from_str(tool_result_text).map_err(|parse_failure| {
        format!(
            "{tool_name} answered something other than its result ({parse_failure}): \
             {tool_result_text}"
        )
    })
}

/// Call `tool_name` once on the machine's running runtime, waiting at most `call_timeout`, and
/// read its result as `ToolResult`.
pub(crate) fn call_one_tool_reading_its_result<ToolResult: DeserializeOwned>(
    tool_name: &str,
    tool_arguments: serde_json::Map<String, serde_json::Value>,
    call_timeout: Duration,
) -> Result<ToolResult, TatolabCommandFailure> {
    let tool_result_text =
        call_one_tool_of_the_running_runtime(tool_name, tool_arguments, call_timeout)?;
    tool_result_from(tool_name, &tool_result_text).map_err(TatolabCommandFailure::refused)
}

/// Call `tool` once on the machine's running runtime, bounded as every one-shot verb is, and read
/// its result as `ToolResult`.
pub(crate) fn call_one_project_action_tool<ToolResult: DeserializeOwned>(
    tool: ProjectActionTool,
    tool_arguments: serde_json::Map<String, serde_json::Value>,
) -> Result<ToolResult, TatolabCommandFailure> {
    call_one_tool_reading_its_result(
        tool.tool_name(),
        tool_arguments,
        ONE_SHOT_VERB_TOOL_CALL_TIMEOUT,
    )
}

/// `tatolab open`, `reload` or `close [--dir DIR]`, each queuing the action
/// `project_action_tool` names on the project, of the kind `project_action_kind` prints: print the
/// action it queued and how to follow it, and return; the action's outcome is in the project's
/// log and in `tatolab projects`.
pub(crate) fn queue_a_project_action(
    project_action_tool: ProjectActionTool,
    project_action_kind: &str,
    caller_working_directory: &Path,
    requested_project_directory: Option<&Path>,
) -> Result<u8, TatolabCommandFailure> {
    queue_a_project_action_given(
        project_action_tool,
        project_action_kind,
        caller_working_directory,
        requested_project_directory,
        serde_json::Map::new(),
    )
}

/// `tatolab reload [--dir DIR] [--from-scratch [--remove-unrecorded-imports]]`: queue the
/// reload of the project, from scratch when `from_scratch` says so, as
/// [`queue_a_project_action`] queues an action.
pub(crate) fn reload_project(
    caller_working_directory: &Path,
    requested_project_directory: Option<&Path>,
    from_scratch: bool,
    remove_unrecorded_imports: bool,
) -> Result<u8, TatolabCommandFailure> {
    let mut from_scratch_arguments = serde_json::Map::new();
    if from_scratch {
        from_scratch_arguments.insert("from_scratch".to_owned(), true.into());
    }
    if remove_unrecorded_imports {
        from_scratch_arguments.insert("remove_unrecorded_import_folders".to_owned(), true.into());
    }
    queue_a_project_action_given(
        ProjectActionTool::ReloadProject,
        "load",
        caller_working_directory,
        requested_project_directory,
        from_scratch_arguments,
    )
}

/// Queue the action `project_action_tool` names on the project, its arguments the project's
/// directory and `arguments_beside_the_project`, and print it as
/// [`queue_a_project_action`] says.
fn queue_a_project_action_given(
    project_action_tool: ProjectActionTool,
    project_action_kind: &str,
    caller_working_directory: &Path,
    requested_project_directory: Option<&Path>,
    arguments_beside_the_project: serde_json::Map<String, serde_json::Value>,
) -> Result<u8, TatolabCommandFailure> {
    let project_load_request = ProjectLoadRequest::of_the_project_a_verb_names(
        caller_working_directory,
        requested_project_directory,
    )?;
    let mut tool_arguments = project_load_request.project_tool_arguments();
    tool_arguments.extend(arguments_beside_the_project);
    let project_action_queued: ProjectActionQueuedToolResult =
        call_one_project_action_tool(project_action_tool, tool_arguments)?;
    write_verb_standard_output(&rendered_project_action_queued_lines(
        &project_action_queued,
        project_action_kind,
        caller_working_directory,
    ))
}

/// `tatolab new [DIRECTORY] [--sample NAME]`: create a project in `requested_project_directory`
/// resolved against `caller_working_directory`, or with none in a folder the runtime draws under
/// `~/tatolab-projects`, from the starter or the sample `requested_sample_name` names, print the action
/// that writes and loads it and how to follow it, and return.
pub(crate) fn create_project(
    caller_working_directory: &Path,
    requested_project_directory: Option<&Path>,
    requested_sample_name: Option<&str>,
) -> Result<u8, TatolabCommandFailure> {
    let mut create_project_arguments = serde_json::Map::new();
    if let Some(requested_sample_name) = requested_sample_name {
        create_project_arguments.insert("sample".to_owned(), requested_sample_name.into());
    }
    if let Some(requested_project_directory) = requested_project_directory {
        create_project_arguments.insert(
            "project_directory".to_owned(),
            utf8_text_of(
                "the project directory",
                caller_working_directory
                    .join(requested_project_directory)
                    .as_os_str(),
            )?
            .into(),
        );
    }
    let create_project_result: CreateProjectToolResult =
        call_one_project_action_tool(ProjectActionTool::CreateProject, create_project_arguments)?;
    write_verb_standard_output(&rendered_create_project_lines(&create_project_result))
}

/// `<action> queued: create of <project>`, then how to follow it: the project's log by `--dir`.
fn rendered_create_project_lines(create_project_result: &CreateProjectToolResult) -> String {
    let project_directory = create_project_result
        .project_directory
        .display()
        .to_string();
    format!(
        "{}  follow it: tatolab logs -f --dir {project_directory}\n",
        rendered_queued_project_action_line(
            &create_project_result.action,
            "create",
            &project_directory,
        )
    )
}

/// `<action> queued: <kind> of <project>`, then how to follow it from
/// `caller_working_directory`: the project's log, named with `--dir` when the caller is elsewhere.
fn rendered_project_action_queued_lines(
    project_action_queued: &ProjectActionQueuedToolResult,
    project_action_kind: &str,
    caller_working_directory: &Path,
) -> String {
    let resolved_caller_working_directory = resolve_every_link_in(caller_working_directory)
        .unwrap_or_else(|_| caller_working_directory.to_path_buf());
    let project_directory = &project_action_queued.project_directory;
    let mut follow_it = "  follow it: tatolab logs -f".to_owned();
    if *project_directory != resolved_caller_working_directory {
        follow_it.push_str(&format!(" --dir {}", project_directory.display()));
    }
    format!(
        "{}{follow_it}\n",
        rendered_queued_project_action_line(
            &project_action_queued.action,
            project_action_kind,
            &project_directory.display().to_string(),
        )
    )
}

/// `{"project_id": project_id}`, the arguments of every tool that names one open project and
/// nothing else.
pub(crate) fn project_tool_arguments(
    project_id: &str,
) -> serde_json::Map<String, serde_json::Value> {
    let mut project_arguments = serde_json::Map::new();
    project_arguments.insert("project_id".to_owned(), project_id.into());
    project_arguments
}

/// `tatolab rm [--dir DIR]`: the removal of the whole project — `--dir` resolved against
/// `caller_working_directory`, else the working directory itself. A `--dir` that no longer
/// exists is passed as given, so the projects of a deleted project can still be forgotten.
pub(crate) fn remove_project(
    caller_working_directory: &Path,
    requested_project_directory: Option<&Path>,
) -> Result<u8, TatolabCommandFailure> {
    let project_directory = match requested_project_directory {
        Some(requested_project_directory)
            if !caller_working_directory
                .join(requested_project_directory)
                .exists() =>
        {
            caller_working_directory.join(requested_project_directory)
        }
        _ => the_project_directory_a_verb_names(
            caller_working_directory,
            requested_project_directory,
        )?,
    };
    let mut remove_project_arguments = serde_json::Map::new();
    remove_project_arguments.insert(
        "project_directory".to_owned(),
        project_directory.display().to_string().into(),
    );
    let remove_project_result: RemoveProjectToolResult =
        call_one_project_action_tool(ProjectActionTool::RemoveProject, remove_project_arguments)?;
    write_verb_standard_output(&rendered_queued_project_action_line(
        &remove_project_result.action,
        "remove",
        &remove_project_result
            .project_directory
            .display()
            .to_string(),
    ))
}

/// `tatolab cancel <ACTION>`: the action's state once the runtime took the cancel.
pub(crate) fn cancel_project_action(action: &str) -> Result<u8, TatolabCommandFailure> {
    let mut cancel_project_action_arguments = serde_json::Map::new();
    cancel_project_action_arguments.insert("action".to_owned(), action.into());
    let cancel_project_action_result: CancelProjectActionToolResult = call_one_project_action_tool(
        ProjectActionTool::CancelProjectAction,
        cancel_project_action_arguments,
    )?;
    write_verb_standard_output(&rendered_canceled_project_action_line(
        &cancel_project_action_result,
    ))
}

/// The line `cancel` prints: `<action> canceled`, or for a running action
/// `<action> canceling`, with what happens next.
fn rendered_canceled_project_action_line(canceled: &CancelProjectActionToolResult) -> String {
    match canceled.state {
        ProjectActionStateOnTheWire::InProgress => format!(
            "{} canceling: it stops at the step it is on, then ends canceled\n",
            canceled.action
        ),
        state => format!("{} {}\n", canceled.action, state.wire_spelling()),
    }
}

/// `<action> queued: <verb> of <what>`, the line a verb whose project action is queued prints.
pub(crate) fn rendered_queued_project_action_line(
    action: &str,
    verb: &str,
    what_it_acts_on: &str,
) -> String {
    format!("{action} queued: {verb} of {what_it_acts_on}\n")
}

/// The canonical project directory a verb names: `--dir` resolved against
/// `caller_working_directory`, else the working directory itself.
pub(crate) fn the_project_directory_a_verb_names(
    caller_working_directory: &Path,
    requested_project_directory: Option<&Path>,
) -> Result<PathBuf, TatolabCommandFailure> {
    let project_directory =
        caller_working_directory.join(requested_project_directory.unwrap_or(Path::new("")));
    resolve_every_link_in(&project_directory)
        .ok()
        .filter(|canonical_project_directory| canonical_project_directory.is_dir())
        .ok_or_else(|| {
            TatolabCommandFailure::refused(format!(
                "{} is not a directory",
                requested_project_directory.map_or_else(
                    || format!("the working directory {}", project_directory.display()),
                    |requested_project_directory| format!(
                        "--dir {}",
                        requested_project_directory.display()
                    ),
                )
            ))
        })
}

/// `tatolab projects`.
pub(crate) fn list_open_projects() -> Result<u8, TatolabCommandFailure> {
    let list_projects_result: ListOpenProjectsToolResult =
        call_one_project_action_tool(ProjectActionTool::ListOpenProjects, serde_json::Map::new())?;
    write_verb_standard_output(&rendered_projects_table(&list_projects_result.projects))
}

/// The condition of `listed_project` while it is degraded: a node of it failed, keeps raising or
/// is not ready, or a link of it is not wired. A failed project is not: the line under the table
/// says its failure.
fn condition_of_a_degraded_project(
    listed_project: &ListOpenProjectsToolResultProject,
) -> Option<&ProjectConditionOnTheWire> {
    listed_project.condition.as_ref().filter(|condition| {
        listed_project.state != ListedProjectState::Failed
            && condition.health == ProjectHealthOnTheWire::Degraded
    })
}

/// The diagnostics behind `listed_project`'s health while it is degraded, each said in a line
/// under the table; none otherwise. Capture-device access nobody asked for is left out, since
/// the project's waiting line already says it and how to ask.
fn diagnostics_of_a_degraded_project(
    listed_project: &ListOpenProjectsToolResultProject,
) -> impl Iterator<Item = &DiagnosticOnTheWire> {
    condition_of_a_degraded_project(listed_project)
        .into_iter()
        .flat_map(|condition| condition.diagnostics.iter())
        .filter(|diagnostic| {
            diagnostic.kind != DiagnosticKindOnTheWire::CaptureDeviceAccessNeverAskedFor
        })
}

/// `listed_project`'s STATE cell: its state, with `(degraded)` after it while it is degraded.
fn project_state_cell(listed_project: &ListOpenProjectsToolResultProject) -> String {
    if condition_of_a_degraded_project(listed_project).is_some() {
        format!("{} (degraded)", listed_project.state)
    } else {
        listed_project.state.to_string()
    }
}

/// The `<comp>/` a node of the comp `comp` is named after; nothing for a node of no comp.
fn in_comp(comp: &Option<String>) -> String {
    comp.as_ref()
        .map_or_else(String::new, |comp| format!("{comp}/"))
}

/// The line under the projects table saying where in `project_id` `diagnostic` applies and the
/// runtime's words for it.
fn rendered_degraded_project_line(project_id: &str, diagnostic: &DiagnosticOnTheWire) -> String {
    let place: Cow<'_, str> = match &diagnostic.place {
        DiagnosticPlaceOnTheWire::Project => Cow::Borrowed(""),
        DiagnosticPlaceOnTheWire::Comp { comp } => Cow::Owned(format!("comp {comp}: ")),
        DiagnosticPlaceOnTheWire::Node {
            node_name, comp, ..
        } => Cow::Owned(format!("node {}{node_name}: ", in_comp(comp))),
        DiagnosticPlaceOnTheWire::Link {
            from_node,
            from_port,
            to_node,
            to_port,
            comp,
        } => Cow::Owned(format!(
            "link {comp}{from_node}.{from_port} -> {comp}{to_node}.{to_port}: ",
            comp = in_comp(comp)
        )),
    };
    format!("{project_id} is degraded: {place}{}.\n", diagnostic.words)
}

/// The `ID  NAME  STATE  NODES  PROJECT` table, each column as wide as its widest cell,
/// then an `<id> <step>` line per preparing project, a line per failed project saying why it
/// failed, a line per diagnostic of a degraded project saying where it applies, and a line per
/// project waiting for capture-device access nobody has asked for; one line when there is no
/// project.
fn rendered_projects_table(listed_projects: &[ListOpenProjectsToolResultProject]) -> String {
    if listed_projects.is_empty() {
        return NO_PROJECTS_IN_THIS_RUNTIME_LINE.to_owned();
    }
    let header_row = [
        "ID".to_owned(),
        "NAME".to_owned(),
        "STATE".to_owned(),
        "NODES".to_owned(),
        "PROJECT".to_owned(),
    ];
    let project_rows = listed_projects.iter().map(|listed_project| {
        let project_cell = match &listed_project.location {
            Some(location) => location.project_directory.display().to_string(),
            None => NO_LOCATION_CELL.to_owned(),
        };
        [
            listed_project.project_id.clone(),
            listed_project.display_name.clone(),
            project_state_cell(listed_project),
            listed_project.node_count.map_or_else(
                || NOT_LOADED_NODE_COUNT_CELL.to_owned(),
                |node_count| node_count.to_string(),
            ),
            project_cell,
        ]
    });
    let table_rows: Vec<[String; 5]> = std::iter::once(header_row).chain(project_rows).collect();
    let mut rendered_table = rendered_padded_table(&table_rows);
    if listed_projects.iter().any(|listed_project| {
        listed_project.failed_because.is_some()
            || diagnostics_of_a_degraded_project(listed_project)
                .next()
                .is_some()
            || listed_project.state == ListedProjectState::Preparing
            || !listed_project
                .capture_devices_whose_access_was_never_asked_for
                .is_empty()
    }) {
        rendered_table.push('\n');
    }
    for listed_project in listed_projects
        .iter()
        .filter(|listed_project| listed_project.state == ListedProjectState::Preparing)
    {
        let step_cell = listed_project
            .step
            .map_or(PROJECT_ACTION_STILL_QUEUED_CELL, |step| {
                step.wire_spelling()
            });
        rendered_table.push_str(&format!("{} {step_cell}\n", listed_project.project_id));
    }
    for listed_project in listed_projects {
        let Some(failed_because) = &listed_project.failed_because else {
            continue;
        };
        let project_id = &listed_project.project_id;
        let failed_line = match &listed_project.location {
            Some(location) => format!(
                "{project_id} failed: {failed_because}. `tatolab reload --dir {project_directory}` \
                 retries it, `tatolab rm --dir {project_directory}` forgets its project.\n",
                project_directory = location.project_directory.display()
            ),
            None => format!("{project_id} failed: {failed_because}.\n"),
        };
        rendered_table.push_str(&failed_line);
    }
    for listed_project in listed_projects {
        for diagnostic in diagnostics_of_a_degraded_project(listed_project) {
            rendered_table.push_str(&rendered_degraded_project_line(
                &listed_project.project_id,
                diagnostic,
            ));
        }
    }
    for listed_project in listed_projects {
        if listed_project
            .capture_devices_whose_access_was_never_asked_for
            .is_empty()
        {
            continue;
        }
        let capture_devices = listed_project
            .capture_devices_whose_access_was_never_asked_for
            .iter()
            .map(|capture_device| capture_device.wire_spelling())
            .collect::<Vec<_>>()
            .join(" and ");
        let project_id = &listed_project.project_id;
        let waiting_line = match &listed_project.location {
            Some(location) => format!(
                "{project_id} is waiting for {capture_devices} access, which nobody has asked for \
                 yet: `tatolab close --dir {project_directory}` then `tatolab open --dir \
                 {project_directory}` asks for it.\n",
                project_directory = location.project_directory.display()
            ),
            None => format!(
                "{project_id} is waiting for {capture_devices} access, which nobody has asked for \
                 yet.\n"
            ),
        };
        rendered_table.push_str(&waiting_line);
    }
    rendered_table
}

/// `set_project_clock_scale`'s arguments for `project` at `scale`.
fn set_project_clock_scale_tool_arguments(
    project: &str,
    scale: f64,
) -> serde_json::Map<String, serde_json::Value> {
    let mut set_project_clock_scale_arguments = project_tool_arguments(project);
    set_project_clock_scale_arguments.insert("scale".to_owned(), scale.into());
    set_project_clock_scale_arguments
}

/// `tatolab clock [PROJECT] --scale SCALE`: run the project's scaled clock at `scale` from now on.
pub(crate) fn set_project_clock_scale(
    project_argument: Option<&str>,
    scale: f64,
) -> Result<u8, TatolabCommandFailure> {
    let project = project_id_the_project_argument_names_on_the_running_runtime(project_argument)?;
    let rescaled: SetProjectClockScaleToolResult = call_one_project_action_tool(
        ProjectActionTool::SetProjectClockScale,
        set_project_clock_scale_tool_arguments(&project, scale),
    )?;
    write_verb_standard_output(&rendered_project_clock_scale_line(&rescaled))
}

fn rendered_project_clock_scale_line(rescaled: &SetProjectClockScaleToolResult) -> String {
    format!(
        "{} runs its clock at {}× from now on.\n",
        rescaled.project_id, rescaled.scale
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    #[test]
    fn open_and_reload_ask_for_the_canonical_project_and_refuses_a_dir_that_is_not_one() {
        let scratch_directory = tempfile::tempdir().unwrap();
        let project_directory = scratch_directory.path().join("project");
        std::fs::create_dir(&project_directory).unwrap();

        let project_load_request = ProjectLoadRequest::of_the_project_a_verb_names(
            scratch_directory.path(),
            Some(Path::new("./project/.")),
        )
        .unwrap();
        assert_eq!(
            serde_json::Value::Object(project_load_request.project_tool_arguments()),
            json!({
                "project_directory": resolve_every_link_in(project_directory).unwrap().to_str().unwrap()
            })
        );
        assert_eq!(
            TatolabCommandFailure::refusal_message_of(
                ProjectLoadRequest::of_the_project_a_verb_names(
                    scratch_directory.path(),
                    Some(Path::new("absent")),
                )
            ),
            "--dir absent is not a directory"
        );
    }

    #[test]
    fn the_queued_project_action_lines_name_the_action_and_how_to_follow_it() {
        let project_action_queued = ProjectActionQueuedToolResult {
            action: "Rabc-1".to_owned(),
            project_directory: PathBuf::from("/srv/project"),
        };

        assert_eq!(
            rendered_project_action_queued_lines(
                &project_action_queued,
                "open",
                Path::new("/srv/project")
            ),
            "Rabc-1 queued: open of /srv/project\n  follow it: tatolab logs -f\n"
        );
        assert_eq!(
            rendered_project_action_queued_lines(&project_action_queued, "load", Path::new("/srv")),
            "Rabc-1 queued: load of /srv/project\n  follow it: tatolab logs -f --dir /srv/project\n"
        );
    }

    #[test]
    fn close_and_rm_say_which_action_they_queued() {
        assert_eq!(
            rendered_queued_project_action_line("R-7", "close", "/srv/project"),
            "R-7 queued: close of /srv/project\n"
        );
        assert_eq!(
            rendered_queued_project_action_line("R-9", "remove", "/srv/project"),
            "R-9 queued: remove of /srv/project\n"
        );
    }

    #[test]
    fn the_projects_table_lists_each_project_by_id_with_its_name_and_location() {
        let list_projects_result: ListOpenProjectsToolResult = serde_json::from_value(json!({
            "projects": [
                {"project_id": "cam-main-0a1b2c", "display_name": "Desk camera", "state": "running",
                 "location": {"project_directory": "/srv/cam", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": 4, "capture_devices_whose_access_was_never_asked_for": [], "condition": {"load": "loaded", "health": "healthy", "diagnostics": []}},
                {"project_id": "a-back-9f8e7d", "display_name": "back", "state": "closed",
                 "location": {"project_directory": "/srv/a", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": null, "capture_devices_whose_access_was_never_asked_for": [], "condition": {"load": "not_loaded", "health": "healthy", "diagnostics": []}},
            ]
        }))
        .unwrap();

        assert_eq!(
            rendered_projects_table(&list_projects_result.projects),
            "ID               NAME         STATE    NODES  PROJECT\n\
             cam-main-0a1b2c  Desk camera  running  4      /srv/cam\n\
             a-back-9f8e7d    back         closed   -      /srv/a\n"
        );
        assert_eq!(
            rendered_projects_table(&[]),
            "No projects in this runtime.\n"
        );
    }

    #[test]
    fn the_projects_table_says_under_it_why_each_failed_project_failed() {
        let list_projects_result: ListOpenProjectsToolResult = serde_json::from_value(json!({
            "projects": [
                {"project_id": "cam-main-0a1b2c", "display_name": "main", "state": "running",
                 "location": {"project_directory": "/srv/cam", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": 4, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null,
                 "condition": {"load": "loaded", "health": "healthy", "diagnostics": []}},
                {"project_id": "main", "display_name": "main", "state": "failed", "location": null,
                 "node_count": null, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": "an earlier runtime recorded it",
                 "condition": {"load": "not_loaded", "health": "failed", "diagnostics": [{"kind": "recorded_by_an_earlier_runtime", "place": {"on": "project"}, "words": "an earlier runtime recorded it", "recovery": "remove_the_project"}]}},
            ]
        }))
        .unwrap();

        assert_eq!(
            rendered_projects_table(&list_projects_result.projects),
            "ID               NAME  STATE    NODES  PROJECT\n\
             cam-main-0a1b2c  main  running  4      /srv/cam\n\
             main             main  failed   -      -\n\
             \n\
             main failed: an earlier runtime recorded it.\n"
        );
    }

    #[test]
    fn the_projects_table_shows_a_degraded_project_as_degraded_and_says_under_it_what_is_wrong_where()
     {
        let list_projects_result: ListOpenProjectsToolResult = serde_json::from_value(json!({
            "projects": [
                {"project_id": "mic-main-0a1b2c", "display_name": "main", "state": "running",
                 "location": {"project_directory": "/srv/mic", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": 3, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null,
                 "condition": {"load": "loaded", "health": "degraded", "diagnostics": [
                     {"kind": "node_setup_refused", "place": {"on": "node", "node_id": "N1", "node_name": "microphone"}, "words": "no audio input has the id 'usb-9'", "recovery": "change_an_input"},
                     {"kind": "link_not_wired", "place": {"on": "link", "from_node": "microphone", "from_port": "audio", "to_node": "meter", "to_port": "audio_in"}, "words": "its output has no frames", "recovery": "fix_the_link"}]}},
                {"project_id": "cam-main-9f8e7d", "display_name": "main", "state": "running", "location": null,
                 "node_count": 2, "capture_devices_whose_access_was_never_asked_for": [], "failed_because": null,
                 "condition": {"load": "loaded", "health": "healthy", "diagnostics": []}},
            ]
        }))
        .unwrap();

        assert_eq!(
            rendered_projects_table(&list_projects_result.projects),
            "ID               NAME  STATE               NODES  PROJECT\n\
             mic-main-0a1b2c  main  running (degraded)  3      /srv/mic\n\
             cam-main-9f8e7d  main  running             2      -\n\
             \n\
             mic-main-0a1b2c is degraded: node microphone: no audio input has the id 'usb-9'.\n\
             mic-main-0a1b2c is degraded: link microphone.audio -> meter.audio_in: its output has no frames.\n"
        );
    }

    #[test]
    fn the_projects_table_says_under_it_which_access_each_waiting_project_needs_asked_for() {
        let list_projects_result: ListOpenProjectsToolResult = serde_json::from_value(json!({
            "projects": [
                {"project_id": "desk-0a1b2c", "display_name": "desk", "state": "running",
                 "location": {"project_directory": "/srv/desk", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": 3,
                 "capture_devices_whose_access_was_never_asked_for": ["camera", "microphone"], "condition": {"load": "loaded", "health": "degraded", "diagnostics": [
                     {"kind": "capture_device_access_never_asked_for", "place": {"on": "node", "node_id": "n1", "node_name": "camera"}, "words": "camera access was never asked for", "recovery": "close_and_open_the_project"}]}},
            ]
        }))
        .unwrap();

        assert_eq!(
            rendered_projects_table(&list_projects_result.projects),
            "ID           NAME  STATE               NODES  PROJECT\n\
             desk-0a1b2c  desk  running (degraded)  3      /srv/desk\n\
             \n\
             desk-0a1b2c is waiting for camera and microphone access, which nobody has asked \
             for yet: `tatolab close --dir /srv/desk` then `tatolab open --dir /srv/desk` asks for it.\n"
        );
    }

    #[test]
    fn the_projects_table_says_under_it_the_step_each_preparing_project_is_on() {
        let list_projects_result: ListOpenProjectsToolResult = serde_json::from_value(json!({
            "projects": [
                {"project_id": "desk-0a1b2c", "display_name": "desk", "state": "preparing",
                 "location": {"project_directory": "/srv/desk", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": null, "capture_devices_whose_access_was_never_asked_for": [], "action": "Rabc-1", "step": "making_the_venv", "condition": {"load": "loading", "health": "healthy", "diagnostics": []}},
                {"project_id": "hall-3d4e5f", "display_name": "hall", "state": "preparing",
                 "location": {"project_directory": "/srv/hall", "project": "4b2a8c58-9d9f-4f43-9a52-1f1f6b7f2a10"},
                 "node_count": null, "capture_devices_whose_access_was_never_asked_for": [], "action": "Rabc-2", "step": null, "condition": {"load": "loading", "health": "healthy", "diagnostics": []}},
            ]
        }))
        .unwrap();

        assert_eq!(
            rendered_projects_table(&list_projects_result.projects),
            "ID           NAME  STATE      NODES  PROJECT\n\
             desk-0a1b2c  desk  preparing  -      /srv/desk\n\
             hall-3d4e5f  hall  preparing  -      /srv/hall\n\
             \n\
             desk-0a1b2c making_the_venv\n\
             hall-3d4e5f queued\n"
        );
    }

    #[test]
    fn an_answer_that_is_not_the_tools_result_is_refused_naming_the_tool() {
        let refusal = tool_result_from::<ProjectActionQueuedToolResult>(
            ProjectActionTool::CloseProject.tool_name(),
            "{}",
        )
        .unwrap_err();

        assert!(
            refusal.starts_with("close_project answered something other than its result ("),
            "{refusal}"
        );
    }
}
