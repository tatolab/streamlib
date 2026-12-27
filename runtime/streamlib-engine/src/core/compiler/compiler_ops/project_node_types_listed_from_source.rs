// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project's node types and graph generators, read from source in the project's own
//! interpreter without running any of its code.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::entry_run_in_the_projects_interpreter::{
    EntryAnswerDocument, EntryAnswerWords, EntryRunBounds,
    entry_command_in_the_projects_interpreter, the_answer_of_an_entry_run,
};
use crate::core::error::{Error, Result};
use crate::core::runtime::the_projects_venv_interpreter;

/// The `tatolab.sdk` module whose `-m` run reads a project's node types and graph
/// generators from source and prints the listing on standard output.
pub const PROJECT_NODE_TYPE_LISTING_ENTRY_MODULE: &str =
    "tatolab.sdk._project_node_type_listing_entry";

/// How long one listing may take before it is killed and refused.
pub(crate) const PROJECT_NODE_TYPE_LISTING_BOUND: Duration = Duration::from_secs(60);

/// The most of a listing's standard output read: the one document it prints.
const PROJECT_NODE_TYPE_LISTING_STANDARD_OUTPUT_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// The label each line of a listing's standard error is logged under.
const PROJECT_NODE_TYPE_LISTING_STANDARD_ERROR_LOG_LABEL: &str = "project-node-type-listing";

const PROJECT_NODE_TYPE_LISTING_RUN_BOUNDS: EntryRunBounds = EntryRunBounds {
    bound: PROJECT_NODE_TYPE_LISTING_BOUND,
    standard_output_kept_bytes: PROJECT_NODE_TYPE_LISTING_STANDARD_OUTPUT_KEPT_BYTES,
    standard_error_log_label: PROJECT_NODE_TYPE_LISTING_STANDARD_ERROR_LOG_LABEL,
    what_runs: "a project node type listing",
};

/// An imported project's Python files as its folder under `imports/` holds them now, as the
/// listing reads them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ImportedProjectPythonSources {
    /// The imported project's UUID.
    pub project: String,
    /// Its folder under `imports/`.
    pub folder: String,
    /// The version its copy carried.
    pub version: String,
    /// Each `.py` file of its folder, by its path inside the folder.
    pub files: BTreeMap<String, String>,
}

/// What the listing entry reads on standard input: every import's Python sources.
#[derive(Serialize)]
struct ProjectNodeTypeListingRequest<'request> {
    dependencies: &'request [ImportedProjectPythonSources],
}

/// What the listing entry prints: every source's listing, or why there is none.
#[derive(Deserialize)]
struct ProjectNodeTypeListingDocument {
    sources: Option<Vec<Value>>,
    failed_because: Option<String>,
}

impl EntryAnswerDocument for ProjectNodeTypeListingDocument {
    type Answer = Vec<Value>;
    fn answer_and_why_not(self) -> (Option<Vec<Value>>, Option<String>) {
        (self.sources, self.failed_because)
    }
}

/// The command that lists the node types and graph generators of the project at
/// `project_directory` in its venv's interpreter.
fn project_node_type_listing_command(project_directory: &Path) -> Command {
    entry_command_in_the_projects_interpreter(
        &the_projects_venv_interpreter(project_directory),
        project_directory,
        PROJECT_NODE_TYPE_LISTING_ENTRY_MODULE,
    )
}

/// Every source's node types and graph generators for the project at `project_directory`:
/// the project's own node code outside `imports/`, each import's from `import_sources`, and each installed distribution's that declares `tatolab.nodes`.
/// Each source is `{source, node_types, graph_generators, unreadable_modules}`. Refused when
/// the project's interpreter could not start, ran past its bound or printed no listing.
pub fn list_a_projects_node_types_and_graph_generators_from_source(
    project_directory: &Path,
    import_sources: &[ImportedProjectPythonSources],
) -> Result<Vec<Value>> {
    let interpreter_path = the_projects_venv_interpreter(project_directory);
    let refused = |why: String| {
        Error::Configuration(format!(
            "the node types of the project `{}` were not listed: {why}",
            project_directory.display()
        ))
    };
    let request_json = serde_json::to_vec(&ProjectNodeTypeListingRequest {
        dependencies: import_sources,
    })
    .map_err(|not_written| refused(format!("its request does not write as JSON: {not_written}")))?;
    the_answer_of_an_entry_run::<ProjectNodeTypeListingDocument>(
        &mut project_node_type_listing_command(project_directory),
        request_json,
        &PROJECT_NODE_TYPE_LISTING_RUN_BOUNDS,
        &interpreter_path,
        project_directory,
        &EntryAnswerWords {
            what_it_prints: "listing",
            what_an_older_sdk_predates: "the node type listing",
            what_it_answers: "its sources",
        },
        refused,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

    #[test]
    fn the_listing_runs_its_entry_isolated_in_the_projects_venv() {
        let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();

        let command = project_node_type_listing_command(project_directory.path());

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
                PROJECT_NODE_TYPE_LISTING_ENTRY_MODULE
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

        let refusal = list_a_projects_node_types_and_graph_generators_from_source(
            project_directory.path(),
            &[],
        )
        .unwrap_err()
        .to_string();

        assert!(
            refusal.contains("were not listed") && refusal.contains("could not be started"),
            "{refusal}"
        );
    }
}
