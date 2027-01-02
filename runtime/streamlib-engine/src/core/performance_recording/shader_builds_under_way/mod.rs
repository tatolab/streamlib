// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The shaders being built for a project's nodes, kept whether or not it is recorded: a build may
//! take a minute, and one under way as a recording begins or ends is in it.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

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
    row: RowOfANodeInRecordings,
    tick: Option<TickOfARecordedRun>,
    name: String,
    thread: ThreadOfThisProcess,
    /// On the machine's monotonic clock.
    began_at_ns: u64,
}

impl ShaderBuildUnderWay {
    /// Hold it, as it is now, for the recording `finished_events` are of.
    fn hold_for(self, finished_events: &FinishedEventsAwaitingTheirFile, is_unfinished: bool) {
        let recording_began_at_ns = finished_events.recording_began_at_ns();
        let began_in_it_at_ns = self.began_at_ns.max(recording_began_at_ns);
        let before = began_in_it_at_ns - self.began_at_ns;
        finished_events.hold(FinishedEventOfARecording::EngineWork(Box::new(
            FinishedEngineWork {
                row: self.row,
                tick: self.tick,
                work: EngineWork::ShaderBuild(ShaderBuildOfARecording {
                    name: self.name,
                    began_before_the_recording: (before > 0)
                        .then_some(Duration::from_nanos(before)),
                    is_unfinished,
                }),
                thread: self.thread,
                began_at_ns: began_in_it_at_ns,
                elapsed_ns: (MediaClock::now().as_nanos() as u64).saturating_sub(began_in_it_at_ns),
            },
        )));
    }
}

/// Every build under way for one project's nodes, by a number of its own.
#[derive(Debug, Default)]
pub(super) struct ShaderBuildsUnderWay {
    builds: Mutex<(u64, HashMap<u64, ShaderBuildUnderWay>)>,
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
        for build in builds.1.values() {
            ShaderBuildUnderWay {
                name: build.name.clone(),
                ..*build
            }
            .hold_for(&finished_events, true);
        }
    }
}

/// A build of this thread's for a run of a node, recorded as it drops, a panic included.
#[derive(Debug)]
pub(crate) struct ShaderBuildByThisThread {
    recorder: Arc<PerformanceRecorderOfOneProject>,
    number: u64,
}

impl ShaderBuildByThisThread {
    /// This thread begins to build the shader or pipeline `name` for the run on `tick` of the node
    /// of `row`, whose project `recorder` records.
    pub(super) fn begun(
        recorder: Arc<PerformanceRecorderOfOneProject>,
        row: RowOfANodeInRecordings,
        tick: Option<TickOfARecordedRun>,
        name: String,
    ) -> Self {
        let number = {
            let (latest, builds) = &mut *recorder.shader_builds_under_way().builds.lock();
            *latest += 1;
            builds.insert(
                *latest,
                ShaderBuildUnderWay {
                    row,
                    tick,
                    name,
                    thread: ThreadOfThisProcess::this_one(),
                    began_at_ns: MediaClock::now().as_nanos() as u64,
                },
            );
            *latest
        };
        Self { recorder, number }
    }
}

impl Drop for ShaderBuildByThisThread {
    fn drop(&mut self) {
        // Held locked until it is handed over: see `hold_each_as_a_recording_ends`.
        let (_, builds) = &mut *self.recorder.shader_builds_under_way().builds.lock();
        if let Some(build) = builds.remove(&self.number) {
            self.recorder
                .with_the_recording_under_way(|finished_events| {
                    build.hold_for(finished_events, false);
                });
        }
    }
}

#[cfg(test)]
mod tests;
