// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the OpenColorIO config a project takes its colour from offers, read in the project's own
//! interpreter, where its OpenColorIO is.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::entry_run_in_the_projects_interpreter::{
    EntryRunBounds, entry_command_in_the_projects_interpreter,
    run_an_entry_in_the_projects_interpreter,
};
use crate::core::error::{Error, Result};
use crate::core::runtime::the_projects_venv_interpreter;

/// The `tatolab.stream` module whose `-m` run lists the project's colour config on standard
/// output.
pub const PROJECT_COLOUR_CONFIG_LISTING_ENTRY_MODULE: &str =
    "tatolab.stream._colour_config_listing_entry";

/// How long one listing may take before it is killed and refused.
const PROJECT_COLOUR_CONFIG_LISTING_BOUND: Duration = Duration::from_secs(30);

const PROJECT_COLOUR_CONFIG_LISTING_RUN_BOUNDS: EntryRunBounds = EntryRunBounds {
    bound: PROJECT_COLOUR_CONFIG_LISTING_BOUND,
    standard_output_kept_bytes: 16 * 1024 * 1024,
    standard_error_log_label: "project-colour-config-listing",
    what_runs: "a project colour config listing",
};

/// What the listing entry prints: the config the project names, and what it offers or why it
/// does not open.
#[derive(Deserialize)]
struct ProjectColourConfigListingDocument {
    config: String,
    listing: Option<Value>,
    failed_because: Option<String>,
}

/// The command that lists the colour config of the project at `project_directory` in its venv's
/// interpreter.
fn project_colour_config_listing_command(project_directory: &Path) -> Command {
    entry_command_in_the_projects_interpreter(
        &the_projects_venv_interpreter(project_directory),
        project_directory,
        PROJECT_COLOUR_CONFIG_LISTING_ENTRY_MODULE,
    )
}

/// The config the project at `project_directory` names, and what it offers:
/// `{default_display, default_view, colour_spaces, displays, looks}`. Refused, saying why, when
/// the config does not open, or the project's interpreter could not start, ran past its bound
/// or printed no listing.
pub fn list_a_projects_colour_config(project_directory: &Path) -> Result<(String, Value)> {
    let interpreter_path = the_projects_venv_interpreter(project_directory);
    let interpreter = interpreter_path.display();
    let refused = |why: String| {
        Error::Configuration(format!(
            "the colour config of the project `{}` was not listed: {why}",
            project_directory.display()
        ))
    };
    let listing = run_an_entry_in_the_projects_interpreter(
        &mut project_colour_config_listing_command(project_directory),
        Vec::new(),
        &PROJECT_COLOUR_CONFIG_LISTING_RUN_BOUNDS,
    )
    .map_err(|spawn_failure| {
        refused(format!(
            "the project's interpreter `{interpreter}` could not be started: {spawn_failure}"
        ))
    })?;
    let quoted_standard_error = &listing.quoted_standard_error;
    if listing.ran_past_its_bound {
        return Err(refused(format!(
            "it ran past {}s in `{interpreter}` and was killed. {quoted_standard_error}",
            PROJECT_COLOUR_CONFIG_LISTING_BOUND.as_secs()
        )));
    }
    let document: ProjectColourConfigListingDocument =
        serde_json::from_slice(&listing.standard_output).map_err(|not_a_document| {
            refused(format!(
                "`{interpreter}` exited with {} and printed no listing ({not_a_document}); its \
                 `tatolab-stream` may predate the colour config listing. {quoted_standard_error}",
                listing.exit_status_rendered
            ))
        })?;
    match (document.listing, document.failed_because) {
        (Some(listing), None) => Ok((document.config, listing)),
        (_, Some(failed_because)) => Err(refused(failed_because)),
        (None, None) => Err(refused(format!(
            "`{interpreter}` printed a listing naming neither what the config offers nor why. \
             {quoted_standard_error}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

    #[test]
    fn the_listing_runs_its_entry_isolated_in_the_projects_venv() {
        let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();

        let command = project_colour_config_listing_command(project_directory.path());

        let arguments: Vec<_> = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            arguments,
            ["-I", "-m", PROJECT_COLOUR_CONFIG_LISTING_ENTRY_MODULE]
        );
        assert_eq!(command.get_current_dir(), Some(project_directory.path()));
        assert_eq!(
            command.get_program(),
            project_directory.path().join(".venv/bin/python")
        );
    }

    #[test]
    fn a_listing_whose_interpreter_cannot_start_is_refused_naming_the_project() {
        let project_directory = a_temporary_directory_at_owner_only_mode().unwrap();

        let refusal = list_a_projects_colour_config(project_directory.path())
            .unwrap_err()
            .to_string();

        assert!(
            refusal.contains("colour config") && refusal.contains("could not be started"),
            "{refusal}"
        );
    }
}
