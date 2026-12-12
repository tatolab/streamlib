// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolabd` names no project at its start: projects are loaded into it over its
//! local API.

/// `tatolabd`, with `--help`, `--version`, `--ends-with-its-standard-input` and
/// `--closes-every-project-at-its-start`.
#[derive(Debug, clap::Parser)]
#[command(
    name = "tatolabd",
    version,
    about = "The machine's runtime: hosts every project loaded into it over its local API, and \
             re-loads the recorded ones at its start. Runs in the foreground until it is stopped by a \
             signal."
)]
pub(crate) struct TatolabdCommandLine {
    /// End, as a first SIGTERM ends it, once standard input closes: an app running the runtime as
    /// its child holds the write end, so the runtime never outlives the app.
    #[arg(long)]
    pub(crate) ends_with_its_standard_input: bool,
    /// Record closed every project an earlier run left open, in place of re-loading it at the
    /// start: an app running the runtime as its child opens each project as its window shows it.
    #[arg(long)]
    pub(crate) closes_every_project_at_its_start: bool,
}
