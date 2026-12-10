// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the OpenColorIO config a project takes its colour from offers, read in the project's own
//! interpreter, where its OpenColorIO is.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ColourSpaceInAnOcio, DisplayInAnOcio, ListColourSpacesToolResult, LookInAnOcio,
};

use super::entry_run_in_the_projects_interpreter::{
    EntryAnswerDocument, EntryAnswerWords, EntryRunBounds,
    entry_command_in_the_projects_interpreter, the_answer_of_an_entry_run,
};
use crate::core::error::{Error, Result};
use crate::core::runtime::the_projects_venv_interpreter;

/// The `tatolab.stream` module whose `-m` run lists the project's colour config on standard
/// output.
pub const PROJECT_COLOUR_CONFIG_LISTING_ENTRY_MODULE: &str =
    "tatolab.stream._colour_config_listing_entry";

const PROJECT_COLOUR_CONFIG_LISTING_RUN_BOUNDS: EntryRunBounds = EntryRunBounds {
    bound: Duration::from_secs(30),
    standard_output_kept_bytes: 16 * 1024 * 1024,
    standard_error_log_label: "project-colour-config-listing",
    what_runs: "a project colour config listing",
};

/// What the listing entry prints: the config the project names, and what it offers or why it
/// does not open.
#[derive(Deserialize)]
struct ProjectColourConfigListingDocument {
    ocio: String,
    listing: Option<WhatAColourConfigOffers>,
    failed_because: Option<String>,
}

/// What a config offers by name, as the listing entry prints it.
#[derive(Deserialize)]
struct WhatAColourConfigOffers {
    default_display: String,
    default_view: String,
    colour_spaces: Vec<ColourSpaceInAnOcio>,
    displays: Vec<DisplayInAnOcio>,
    looks: Vec<LookInAnOcio>,
}

impl EntryAnswerDocument for ProjectColourConfigListingDocument {
    type Answer = ListColourSpacesToolResult;
    fn answer_and_why_not(self) -> (Option<ListColourSpacesToolResult>, Option<String>) {
        let ocio = self.ocio;
        let answer = self.listing.map(|offers| ListColourSpacesToolResult {
            ocio,
            default_display: offers.default_display,
            default_view: offers.default_view,
            colour_spaces: offers.colour_spaces,
            displays: offers.displays,
            looks: offers.looks,
        });
        (answer, self.failed_because)
    }
}

/// The command that lists the colour config of the project at `project_directory` in
/// `interpreter`, its venv's.
fn project_ocio_listing_command(interpreter: &Path, project_directory: &Path) -> Command {
    entry_command_in_the_projects_interpreter(
        interpreter,
        project_directory,
        PROJECT_COLOUR_CONFIG_LISTING_ENTRY_MODULE,
    )
}

/// The config the project at `project_directory` names, and what it offers. Refused, saying
/// why, when the config does not open, or the project's interpreter could not start, ran past
/// its bound or printed no listing.
pub fn list_a_projects_colour_config(
    project_directory: &Path,
) -> Result<ListColourSpacesToolResult> {
    let interpreter = the_projects_venv_interpreter(project_directory);
    the_answer_of_an_entry_run::<ProjectColourConfigListingDocument>(
        &mut project_ocio_listing_command(&interpreter, project_directory),
        Vec::new(),
        &PROJECT_COLOUR_CONFIG_LISTING_RUN_BOUNDS,
        &interpreter,
        project_directory,
        &EntryAnswerWords {
            what_it_prints: "listing",
            what_an_older_sdk_predates: "the colour config listing",
            what_it_answers: "what the config offers",
        },
        |why| {
            Error::Configuration(format!(
                "the colour config of the project `{}` was not listed: {why}",
                project_directory.display()
            ))
        },
    )
}

#[cfg(test)]
mod tests;
