// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wait for each Scene Render of a stress project to draw its first frame: bounded, and
//! given up at once when a node cannot start, naming it and quoting the end of its log.

use std::collections::BTreeSet;
use std::time::Duration;

use serde::Deserialize;

use super::NodeNotReady;

/// How many of the project log's last records a give-up quotes.
pub const LOG_RECORDS_QUOTED: usize = 20;

/// What the project looked like on one pass of the wait.
pub struct FirstFramesPass<'a> {
    /// How many Scene Renders have drawn a frame.
    pub drawing: usize,
    pub scene_render_count: usize,
    /// The `tatolab projects` line of the project, when it failed.
    pub failed_project: Option<&'a str>,
    /// Whether `tatolab projects` lists the project running: loaded, past its preparing.
    pub project_running: bool,
    /// The first node not running, ready and healthy.
    pub node_not_ready: Option<&'a NodeNotReady>,
    /// How long since the project was opened.
    pub waited: Duration,
    /// How long the wait may take.
    pub bound: Duration,
}

/// What the wait does after a pass.
#[derive(Debug, PartialEq)]
pub enum FirstFramesWait {
    /// Every Scene Render has drawn.
    Drawn,
    KeepWaiting,
    /// Given up, saying why.
    GiveUp(String),
}

/// What the wait does after `pass`, quoting `end_of_the_log` when it gives up.
pub fn after_the_pass(pass: &FirstFramesPass<'_>, end_of_the_log: &[String]) -> FirstFramesWait {
    if pass.drawing >= pass.scene_render_count {
        return FirstFramesWait::Drawn;
    }
    let quoted = || {
        if end_of_the_log.is_empty() {
            "the project log holds no record of a node not drawing".to_owned()
        } else {
            format!("the end of the log:\n  {}", end_of_the_log.join("\n  "))
        }
    };
    if let Some(failed) = pass.failed_project {
        return FirstFramesWait::GiveUp(format!("the project failed: {failed}; {}", quoted()));
    }
    // While its project is prepared, the runtime holds each node unread and calls it unhealthy.
    if let (true, Some(NodeNotReady::Unhealthy(why))) = (pass.project_running, pass.node_not_ready)
    {
        return FirstFramesWait::GiveUp(format!(
            "a node cannot start before every Scene Render draws: {why}; {}",
            quoted()
        ));
    }
    if pass.waited >= pass.bound {
        let not_ready = pass.node_not_ready.map_or_else(
            || "every node reports itself running".to_owned(),
            |not_ready| format!("the first node not running: {not_ready}"),
        );
        return FirstFramesWait::GiveUp(format!(
            "{} of {} Scene Render(s) drew within {:?}; {not_ready}; {}",
            pass.drawing,
            pass.scene_render_count,
            pass.bound,
            quoted()
        ));
    }
    FirstFramesWait::KeepWaiting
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
pub fn end_of_the_log_of_the_nodes_not_drawing(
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
