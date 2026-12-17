// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wait for each Scene Render of a stress project to draw its first frame: bounded, and
//! given up at once when a node cannot start, naming it; the caller quotes the end of its log.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::Deserialize;

use super::own_runtime::{NodeNotReady, ProjectListing, ProjectState};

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

/// How many of the runtime's error-level records a give-up quotes, the last of them.
pub(super) const ERROR_RECORDS_QUOTED: usize = 10;

/// The levels of the records that say why a project or a node failed.
const ERROR_LEVELS: [&str; 3] = ["error", "critical", "fatal"];

/// What a give-up quotes of a project's log, each record as `[level] message`.
#[derive(Debug, Default, PartialEq)]
pub(super) struct QuotedLog {
    /// The last error-level records of the runtime's own and of the nodes not drawing: the
    /// runtime's reason, wherever in the log it was written.
    pub(super) errors: Vec<String>,
    /// The log's end: the last records of the nodes not drawing, or the log's last records when
    /// no such record is there.
    pub(super) end: Vec<String>,
}

/// `why` the wait gave up, followed by the runtime's errors and then the end of the log `quoted`.
pub(super) fn with_the_log(why: &str, quoted: &QuotedLog) -> String {
    let mut text = why.to_owned();
    if !quoted.errors.is_empty() {
        text.push_str("; the runtime's errors:\n  ");
        text.push_str(&quoted.errors.join("\n  "));
        text.push('\n');
    } else {
        text.push_str("; ");
    }
    if quoted.end.is_empty() {
        text.push_str("the project log holds no record of a node not drawing");
    } else {
        text.push_str("the end of the log:\n  ");
        text.push_str(&quoted.end.join("\n  "));
    }
    text
}

/// A line of `project.jsonl`, as far as a give-up quotes it.
#[derive(Deserialize)]
struct QuotedLogLine {
    level: Option<String>,
    message: String,
    node_run_id: Option<String>,
}

impl QuotedLogLine {
    fn quoted(&self) -> String {
        format!(
            "[{}] {}",
            self.level.as_deref().unwrap_or("log"),
            self.message
        )
    }

    fn is_an_error(&self) -> bool {
        self.level.as_deref().is_some_and(|level| {
            ERROR_LEVELS
                .iter()
                .any(|error_level| level.eq_ignore_ascii_case(error_level))
        })
    }
}

/// What a give-up quotes of `project_log`, the text of a project's `project.jsonl`: the last
/// `ERROR_RECORDS_QUOTED` error-level records written by the runtime or by a node run outside
/// `drawing`, the Scene Renders already drawing, and the last `count` records of the nodes
/// outside `drawing`, or the log's last records when none is there.
pub(super) fn quoted_log(project_log: &str, drawing: &BTreeSet<String>, count: usize) -> QuotedLog {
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
    let errors: Vec<&QuotedLogLine> = records
        .iter()
        .filter(|record| {
            record.is_an_error()
                && record
                    .node_run_id
                    .as_ref()
                    .is_none_or(|node_run_id| !drawing.contains(node_run_id))
        })
        .collect();
    let mut end: Vec<&QuotedLogLine> = records.iter().filter(of_a_node_not_drawing).collect();
    if end.is_empty() {
        end = records.iter().collect();
    }
    let last = |records: &[&QuotedLogLine], count: usize| -> Vec<String> {
        records[records.len().saturating_sub(count)..]
            .iter()
            .map(|record| record.quoted())
            .collect()
    };
    QuotedLog {
        errors: last(&errors, ERROR_RECORDS_QUOTED),
        end: last(&end, count),
    }
}

#[cfg(test)]
mod tests;
