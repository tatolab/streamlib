// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wait for each Scene Render of a stress project to draw its first frame: bounded, and
//! given up at once when a node cannot start, naming it; the caller quotes the end of its log.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::Deserialize;

use super::{NodeNotReady, ProjectListing, ProjectState};

/// How many of the project log's last records a give-up quotes.
pub(super) const LOG_RECORDS_QUOTED: usize = 20;

/// What the project looked like on one pass of the wait.
pub(super) struct FirstFramesPass<'a> {
    /// How many Scene Renders have drawn a frame.
    pub(super) drawing: usize,
    pub(super) scene_render_count: usize,
    /// The project as `tatolab projects` lists it.
    pub(super) project: &'a ProjectListing,
    /// The first node not running, ready and healthy.
    pub(super) node_not_ready: Option<&'a NodeNotReady>,
    /// How long since the project was opened.
    pub(super) waited: Duration,
    /// How long the wait may take.
    pub(super) bound: Duration,
}

/// What the wait does after a pass.
#[derive(Debug, PartialEq)]
pub(super) enum FirstFramesWait {
    /// Every Scene Render has drawn.
    Drawn,
    KeepWaiting,
    /// Given up, saying why.
    GiveUp(String),
}

/// What the wait does after `pass`.
pub(super) fn after_the_pass(pass: &FirstFramesPass<'_>) -> FirstFramesWait {
    if pass.drawing >= pass.scene_render_count {
        return FirstFramesWait::Drawn;
    }
    match (pass.project.state, pass.node_not_ready) {
        (ProjectState::Failed, _) => {
            return FirstFramesWait::GiveUp(format!(
                "the project failed: {}",
                pass.project.line_or_not_listed()
            ));
        }
        // While its project is prepared, the runtime holds each node unread and calls it
        // unhealthy.
        (ProjectState::Running, Some(NodeNotReady::Unhealthy(why))) => {
            return FirstFramesWait::GiveUp(format!(
                "a node cannot start before every Scene Render draws: {why}"
            ));
        }
        _ => {}
    }
    if pass.waited >= pass.bound {
        let not_ready = pass.node_not_ready.map_or_else(
            || "every node reports itself running".to_owned(),
            |not_ready| format!("the first node not running: {not_ready}"),
        );
        return FirstFramesWait::GiveUp(format!(
            "{} of {} Scene Render(s) drew within {:?}; {not_ready}",
            pass.drawing, pass.scene_render_count, pass.bound
        ));
    }
    FirstFramesWait::KeepWaiting
}

/// `why` the wait gave up, followed by `end_of_the_log`, the end of the log of the nodes not
/// drawing.
pub(super) fn with_the_end_of_the_log(why: &str, end_of_the_log: &[String]) -> String {
    if end_of_the_log.is_empty() {
        format!("{why}; the project log holds no record of a node not drawing")
    } else {
        format!(
            "{why}; the end of the log:\n  {}",
            end_of_the_log.join("\n  ")
        )
    }
}

/// A line of `project.jsonl`, as far as a give-up quotes it.
#[derive(Deserialize)]
struct QuotedLogLine {
    level: Option<String>,
    message: String,
    node_run_id: Option<String>,
}

/// The last `count` records of `project_log`, the text of a project's `project.jsonl`, written
/// by a node run outside `drawing`, the Scene Renders already drawing; the log's last records
/// when no such record is there. Each is `[level] message`.
pub(super) fn end_of_the_log_of_the_nodes_not_drawing(
    project_log: &str,
    drawing: &BTreeSet<String>,
    count: usize,
) -> Vec<String> {
    let records: Vec<QuotedLogLine> = project_log
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let of_a_node_not_drawing = |record: &&QuotedLogLine| {
        record
            .node_run_id
            .as_ref()
            .is_some_and(|node_run_id| !drawing.contains(node_run_id))
    };
    let mut quoted: Vec<&QuotedLogLine> = records.iter().filter(of_a_node_not_drawing).collect();
    if quoted.is_empty() {
        quoted = records.iter().collect();
    }
    quoted[quoted.len().saturating_sub(count)..]
        .iter()
        .map(|record| {
            format!(
                "[{}] {}",
                record.level.as_deref().unwrap_or("log"),
                record.message
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
