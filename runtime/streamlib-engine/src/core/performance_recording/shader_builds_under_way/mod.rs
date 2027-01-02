// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The shaders being built for a project's nodes, kept whether or not it is recorded: a build may
//! take a minute, and one under way as a recording begins or ends is in it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::RunGraphicsWorkIsFor;
use super::finished_engine_work::{EngineWork, FinishedEngineWork, ThreadOfThisProcess};
use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::finished_node_run::TickOfARecordedRun;
use super::performance_recorder_of_one_project::{
    PerformanceRecorderOfOneProject, RowOfANodeInRecordings,
};
use crate::core::media_clock::MediaClock;

/// A shader compiled, or a pipeline of them made, as a recording holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShaderBuildOfARecording {
    pub(super) name: String,
    /// How long before the recording it began; `None` for one that began in it.
    pub(super) began_before_the_recording: Option<Duration>,
    /// Whether the recording ended before it did.
    pub(super) is_unfinished: bool,
}

/// A build a thread is at.
#[derive(Debug)]
struct ShaderBuildUnderWay {
    /// Each node it is for, once, with the tick of its run.
    for_nodes: Vec<(RowOfANodeInRecordings, Option<TickOfARecordedRun>)>,
    name: String,
    thread: ThreadOfThisProcess,
    /// On the machine's monotonic clock.
    began_at_ns: u64,
}

impl ShaderBuildUnderWay {
    /// Hold it, as it is now, for the recording `finished_events` are of: on the row of each node it
    /// is for, from and to the same moments.
    fn hold_for(&self, finished_events: &FinishedEventsAwaitingTheirFile, is_unfinished: bool) {
        let recording_began_at_ns = finished_events.recording_began_at_ns();
        let began_in_it_at_ns = self.began_at_ns.max(recording_began_at_ns);
        let before = began_in_it_at_ns - self.began_at_ns;
        let elapsed_ns = (MediaClock::now().as_nanos() as u64).saturating_sub(began_in_it_at_ns);
        for (row, tick) in &self.for_nodes {
            finished_events.hold(FinishedEventOfARecording::EngineWork(Box::new(
                FinishedEngineWork {
                    row: *row,
                    tick: *tick,
                    work: EngineWork::ShaderBuild(ShaderBuildOfARecording {
                        name: self.name.clone(),
                        began_before_the_recording: (before > 0)
                            .then_some(Duration::from_nanos(before)),
                        is_unfinished,
                    }),
                    thread: self.thread,
                    began_at_ns: began_in_it_at_ns,
                    elapsed_ns,
                },
            )));
        }
    }
}

/// Every build under way for one project's nodes.
#[derive(Debug, Default)]
pub(super) struct ShaderBuildsUnderWay {
    builds: Mutex<NumberedShaderBuilds>,
}

#[derive(Debug, Default)]
struct NumberedShaderBuilds {
    latest_number: u64,
    by_number: HashMap<u64, ShaderBuildUnderWay>,
}

impl ShaderBuildsUnderWay {
    /// Hold each as unfinished for the recording that `take_the_recording` answers, which ends with
    /// it: a build that ends meanwhile is in it once, finished or not.
    pub(super) fn hold_each_as_a_recording_ends(
        &self,
        take_the_recording: impl FnOnce() -> Option<Arc<FinishedEventsAwaitingTheirFile>>,
    ) {
        let builds = self.builds.lock();
        let Some(finished_events) = take_the_recording() else {
            return;
        };
        for build in builds.by_number.values() {
            build.hold_for(&finished_events, true);
        }
    }
}

/// A build of this thread's for nodes of one project, recorded as it drops, a panic included.
#[derive(Debug)]
pub(crate) struct ShaderBuildByThisThread {
    recorder: Arc<PerformanceRecorderOfOneProject>,
    number: u64,
}

impl ShaderBuildByThisThread {
    /// This thread begins to build the shader or pipeline `name` for `runs`, of nodes whose project
    /// `recorder` records.
    pub(super) fn begun<'a>(
        recorder: Arc<PerformanceRecorderOfOneProject>,
        runs: impl IntoIterator<Item = &'a RunGraphicsWorkIsFor>,
        name: String,
    ) -> Self {
        let mut for_nodes: Vec<(RowOfANodeInRecordings, _)> = Vec::new();
        for run in runs {
            if for_nodes.iter().all(|(row, _)| *row != run.row) {
                for_nodes.push((run.row, run.tick));
            }
        }
        let build = ShaderBuildUnderWay {
            for_nodes,
            name,
            thread: ThreadOfThisProcess::this_one(),
            began_at_ns: MediaClock::now().as_nanos() as u64,
        };
        let number = {
            let mut builds = recorder.shader_builds_under_way().builds.lock();
            builds.latest_number += 1;
            let number = builds.latest_number;
            builds.by_number.insert(number, build);
            number
        };
        Self { recorder, number }
    }
}

impl Drop for ShaderBuildByThisThread {
    fn drop(&mut self) {
        // Held locked until it is handed over: see `hold_each_as_a_recording_ends`.
        let mut builds = self.recorder.shader_builds_under_way().builds.lock();
        if let Some(build) = builds.by_number.remove(&self.number) {
            self.recorder
                .with_the_recording_under_way(|finished_events| {
                    build.hold_for(finished_events, false);
                });
        }
    }
}

#[cfg(test)]
mod tests;
