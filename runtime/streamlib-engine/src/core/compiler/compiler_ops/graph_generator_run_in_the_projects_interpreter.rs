// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One run of a project's graph generator in the project's own interpreter, for a fragment's
//! import or refresh: the fragment node it is stored as, or the project's own traceback.

use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::entry_run_in_the_projects_interpreter::{
    EntryAnswerDocument, EntryAnswerWords, EntryRunBounds,
    entry_command_in_the_projects_interpreter, the_answer_of_an_entry_run,
};
use crate::core::error::{Error, Result};
use crate::core::runtime::ProjectEnvironment;

/// The `tatolab.sdk` module whose `-m` run runs one graph generator and prints the
/// document of that run on standard output.
pub(crate) const GRAPH_GENERATOR_RUN_ENTRY_MODULE: &str = "tatolab.sdk._graph_generator_run_entry";

/// How long one generator run may take before it is killed and refused.
pub(crate) const GRAPH_GENERATOR_RUN_BOUND: Duration = Duration::from_secs(60);

/// The most of a run's standard output read: the one document it prints.
const GRAPH_GENERATOR_RUN_STANDARD_OUTPUT_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// The label each line of a run's standard error is logged under.
const GRAPH_GENERATOR_RUN_STANDARD_ERROR_LOG_LABEL: &str = "graph-generator-run";

const GRAPH_GENERATOR_RUN_BOUNDS: EntryRunBounds = EntryRunBounds {
    bound: GRAPH_GENERATOR_RUN_BOUND,
    standard_output_kept_bytes: GRAPH_GENERATOR_RUN_STANDARD_OUTPUT_KEPT_BYTES,
    standard_error_log_label: GRAPH_GENERATOR_RUN_STANDARD_ERROR_LOG_LABEL,
    what_runs: "a graph generator run",
};

/// What the run entry prints: the fragment node placed, or why none was.
#[derive(Deserialize)]
struct GraphGeneratorRunDocument {
    placed: Option<Value>,
    failed_because: Option<String>,
}

impl EntryAnswerDocument for GraphGeneratorRunDocument {
    type Answer = Value;
    fn answer_and_why_not(self) -> (Option<Value>, Option<String>) {
        (self.placed, self.failed_because)
    }
}

/// The command that runs `generator` over `promoted_inputs` as a fragment named
/// `fragment_name` in the project of `project_environment`.
pub(crate) fn graph_generator_run_command(
    project_environment: &ProjectEnvironment,
    generator: &str,
    fragment_name: Option<&str>,
    promoted_inputs: &Map<String, Value>,
) -> Result<Command> {
    let promoted_inputs_json = serde_json::to_string(promoted_inputs).map_err(|not_written| {
        Error::Configuration(format!(
            "graph generator `{generator}`'s promoted inputs do not write as JSON: {not_written}"
        ))
    })?;
    let mut command = entry_command_in_the_projects_interpreter(
        &project_environment.interpreter,
        &project_environment.project_directory,
        GRAPH_GENERATOR_RUN_ENTRY_MODULE,
    );
    command
        .arg(generator)
        .args(
            fragment_name
                .map(|name| ["--name", name])
                .into_iter()
                .flatten(),
        )
        .args(["--inputs", &promoted_inputs_json]);
    Ok(command)
}

/// Run `generator` over `promoted_inputs` as a fragment named `fragment_name`, or its own
/// name, in the project of `project_environment`, answering the fragment node it is stored as:
/// `{name, type, input_values, fragment}`, its nodes and links by name. Refused with the project's
/// own traceback when the generator did not run, and when the run could not start, ran past
/// [`GRAPH_GENERATOR_RUN_BOUND`] or printed no document.
pub(crate) fn run_a_graph_generator_in_the_projects_interpreter(
    project_environment: &ProjectEnvironment,
    generator: &str,
    fragment_name: Option<&str>,
    promoted_inputs: &Map<String, Value>,
) -> Result<Value> {
    let refused = |why: String| {
        Error::Configuration(format!("graph generator `{generator}` did not run: {why}"))
    };
    let mut command = graph_generator_run_command(
        project_environment,
        generator,
        fragment_name,
        promoted_inputs,
    )?;
    the_answer_of_an_entry_run::<GraphGeneratorRunDocument>(
        &mut command,
        Vec::new(),
        &GRAPH_GENERATOR_RUN_BOUNDS,
        &project_environment.interpreter,
        &project_environment.project_directory,
        &EntryAnswerWords {
            what_it_prints: "run document",
            what_an_older_sdk_predates: "graph generators",
            what_it_answers: "the fragment",
        },
        refused,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

    #[test]
    fn the_run_names_its_entry_isolated_with_the_generator_name_and_inputs() {
        let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let project_environment = ProjectEnvironment {
            project_directory: project_directory.path().to_path_buf(),
            interpreter: project_directory.path().join(".venv/bin/python"),
        };
        let mut promoted_inputs = Map::new();
        promoted_inputs.insert("radius".to_owned(), Value::from(8));

        let command = graph_generator_run_command(
            &project_environment,
            "generators.look:look",
            Some("front-look"),
            &promoted_inputs,
        )
        .unwrap();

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
                GRAPH_GENERATOR_RUN_ENTRY_MODULE,
                "generators.look:look",
                "--name",
                "front-look",
                "--inputs",
                r#"{"radius":8}"#,
            ]
        );
        assert_eq!(command.get_current_dir(), Some(project_directory.path()));
        assert_eq!(command.get_program(), project_environment.interpreter);
    }

    #[test]
    fn a_run_whose_interpreter_cannot_start_is_refused_naming_the_generator() {
        let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let project_environment = ProjectEnvironment {
            project_directory: project_directory.path().to_path_buf(),
            interpreter: project_directory.path().join(".venv/bin/python"),
        };

        let refusal = run_a_graph_generator_in_the_projects_interpreter(
            &project_environment,
            "generators.look:look",
            None,
            &Map::new(),
        )
        .unwrap_err()
        .to_string();

        assert!(
            refusal.contains("graph generator `generators.look:look` did not run")
                && refusal.contains("could not be started"),
            "{refusal}"
        );
    }
}
