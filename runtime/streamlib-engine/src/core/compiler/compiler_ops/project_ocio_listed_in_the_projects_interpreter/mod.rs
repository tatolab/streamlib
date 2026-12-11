// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the OpenColorIO config a project takes its color from offers, read in the project's own
//! interpreter, where its OpenColorIO is.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ColorSpaceInAnOcio, DisplayInAnOcio, ListColorSpacesToolResult, LookInAnOcio,
};

use super::entry_run_in_the_projects_interpreter::{
    EntryAnswerDocument, EntryAnswerWords, EntryRunBounds,
    entry_command_in_the_projects_interpreter, the_answer_of_an_entry_run,
};
use crate::core::error::{Error, Result};
use crate::core::runtime::the_projects_venv_interpreter;

/// The `tatolab.stream` module whose `-m` run lists the project's color config on standard
/// output.
pub const PROJECT_COLOR_CONFIG_LISTING_ENTRY_MODULE: &str =
    "tatolab.stream._color_config_listing_entry";

const PROJECT_COLOR_CONFIG_LISTING_RUN_BOUNDS: EntryRunBounds = EntryRunBounds {
    bound: Duration::from_secs(30),
    standard_output_kept_bytes: 16 * 1024 * 1024,
    standard_error_log_label: "project-color-config-listing",
    what_runs: "a project color config listing",
};

/// What the listing entry prints: the config the project names, and what it offers or why it
/// does not open.
#[derive(Deserialize)]
struct ProjectColorConfigListingDocument {
    ocio: String,
    listing: Option<WhatAColorConfigOffers>,
    failed_because: Option<String>,
}

/// What a config offers by name, as the listing entry prints it.
#[derive(Deserialize)]
struct WhatAColorConfigOffers {
    default_display: String,
    default_view: String,
    color_spaces: Vec<ColorSpaceInAnOcio>,
    displays: Vec<DisplayInAnOcio>,
    looks: Vec<LookInAnOcio>,
}

impl EntryAnswerDocument for ProjectColorConfigListingDocument {
    type Answer = ListColorSpacesToolResult;
    fn answer_and_why_not(self) -> (Option<ListColorSpacesToolResult>, Option<String>) {
        let ocio = self.ocio;
        let answer = self.listing.map(|offers| ListColorSpacesToolResult {
            ocio,
            default_display: offers.default_display,
            default_view: offers.default_view,
            color_spaces: offers.color_spaces,
            displays: offers.displays,
            looks: offers.looks,
        });
        (answer, self.failed_because)
    }
}

/// The command that lists the color config of the project at `project_directory` in
/// `interpreter`, its venv's.
fn project_ocio_listing_command(interpreter: &Path, project_directory: &Path) -> Command {
    entry_command_in_the_projects_interpreter(
        interpreter,
        project_directory,
        PROJECT_COLOR_CONFIG_LISTING_ENTRY_MODULE,
    )
}

/// The config the project at `project_directory` names, and what it offers. Refused, saying
/// why, when the config does not open, or the project's interpreter could not start, ran past
/// its bound or printed no listing.
pub fn list_a_projects_color_config(project_directory: &Path) -> Result<ListColorSpacesToolResult> {
    let interpreter = the_projects_venv_interpreter(project_directory);
    the_answer_of_an_entry_run::<ProjectColorConfigListingDocument>(
        &mut project_ocio_listing_command(&interpreter, project_directory),
        Vec::new(),
        &PROJECT_COLOR_CONFIG_LISTING_RUN_BOUNDS,
        &interpreter,
        project_directory,
        &EntryAnswerWords {
            what_it_prints: "listing",
            what_an_older_sdk_predates: "the color config listing",
            what_it_answers: "what the config offers",
        },
        |why| {
            Error::Configuration(format!(
                "the color config of the project `{}` was not listed: {why}",
                project_directory.display()
            ))
        },
    )
}

#[cfg(test)]
mod tests;
