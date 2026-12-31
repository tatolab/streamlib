// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What this project does, measured once a second from its start to its stop.

use std::sync::{Arc, Weak};
use std::time::Duration;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    LivePerformanceMeasuredOnTheWire, ReadPastHourToolResult,
};
use uuid::Uuid;

use super::{EndedWhenLetGo, LoadedProjectInThisRuntime};
use crate::core::context::RuntimeContext;
use crate::core::graph::GraphState;
use crate::core::live_performance::{
    LivePerformanceLastSent, MeasuredOfOneSecond, MomentOfAMeasurement, NodesOfOneSecond,
    StepsAndValuesOfOneSecond, WiresOfOneSecond, milliseconds, until_the_second_ends,
};
use crate::core::logging::{clock_time_now_unix_ns, polled_in_a_project_log_route_entry};
use crate::core::media_clock::MediaClock;
use crate::core::pubsub::RuntimeEvent;
use crate::iceoryx2::NAMES_ARE_WRITTEN_AFTER_A_SECOND_ENDED;

/// How long after a second ended every helper has written what its node's steps and values came to
/// in it, on a machine that wakes it twenty milliseconds late.
const LATE_COUNTS_ARE_IN_WITHIN: Duration =
    NAMES_ARE_WRITTEN_AFTER_A_SECOND_ENDED.saturating_add(Duration::from_millis(20));

impl LoadedProjectInThisRuntime {
    /// Start measuring what this project does as each second ends, on `runtime_context`'s async
    /// runtime, in place of the measuring an earlier start began.
    pub(super) fn start_measuring_its_live_performance(&self, runtime_context: &RuntimeContext) {
        let this_project = Weak::clone(&self.this_project);
        let measuring = runtime_context
            .tokio_handle()
            .spawn(polled_in_a_project_log_route_entry(
                Arc::clone(runtime_context.this_projects_log_route()),
                async move {
                    loop {
                        tokio::time::sleep(until_the_second_ends() + LATE_COUNTS_ARE_IN_WITHIN)
                            .await;
                        let this_project = Weak::clone(&this_project);
                        // Off the async threads: a commit under way holds the graph.
                        let measured = tokio::task::spawn_blocking(move || {
                            this_project
                                .upgrade()
                                .map(|project| project.measure_its_live_performance())
                        });
                        match measured.await {
                            Ok(Some(())) => {}
                            Ok(None) => return,
                            Err(failure) => {
                                tracing::warn!("a second was not measured: {failure}");
                            }
                        }
                    }
                },
            ));
        *self.measuring_its_live_performance.lock() = Some(EndedWhenLetGo(measuring));
    }

    fn measure_its_live_performance(&self) {
        // Before a helper writes over them: a client may ask for them for a minute.
        self.performance_recorder()
            .note_what_the_helpers_ran_lately();
        let runtime_context = self.runtime_context.lock().clone();
        let clock_content_ages_on = runtime_context.as_ref().and_then(|runtime_context| {
            self.live_performance
                .clock_content_aged_on(&runtime_context.project_clock)
        });
        let ticks_skipped_for_the_graphics_card_so_far =
            runtime_context.as_ref().map_or(0, |runtime_context| {
                let budget = runtime_context.gpu.graphics_frames_in_flight_budget();
                budget.ticks_skipped() as u64
            });
        let measured = self.compiler.scope_reading(|graph| {
            let measured_at_ns = MediaClock::now().as_nanos() as u64;
            // A stop under way takes the graph's nodes out.
            (graph.state() == GraphState::Running).then(|| {
                let wires =
                    WiresOfOneSecond::read_off(graph, measured_at_ns, clock_content_ages_on);
                let nodes = NodesOfOneSecond::read_off(graph, measured_at_ns);
                let steps_and_values = StepsAndValuesOfOneSecond::read_off(graph, measured_at_ns);
                (
                    measured_at_ns,
                    MeasuredOfOneSecond {
                        wires,
                        nodes,
                        steps_and_values,
                        ticks_skipped_for_the_graphics_card_so_far,
                    },
                )
            })
        });
        let Some((measured_at_ns, second)) = measured else {
            return;
        };
        let measured_at = MomentOfAMeasurement {
            monotonic_ns: measured_at_ns,
            unix_ms: clock_time_now_unix_ns() / 1_000_000,
        };
        let recorder = self.performance_recorder();
        recorder.past_hour().count(measured_at, &second, recorder);
        self.live_performance.keep(measured_at_ns, second);
        self.publish_on_this_projects_topic(RuntimeEvent::LivePerformanceDidGetMeasured);
    }

    /// What the project did over the past hour, with that of each of the nodes of the UUIDs `nodes`
    /// and of the wires `graph` gives the ids `links`.
    pub(crate) fn past_hour(&self, nodes: &[Uuid], links: &[String]) -> ReadPastHourToolResult {
        ReadPastHourToolResult {
            tick_ms: self.tick_ms(),
            ..self.performance_recorder().past_hour().read(
                MediaClock::now().as_nanos() as u64,
                nodes,
                links,
            )
        }
    }

    /// How long one tick of the project's clock is, in the machine's time; `None` while it does not
    /// play, and for a clock that steps as fast as it can or faster than real time.
    pub(super) fn tick_ms(&self) -> Option<f64> {
        let project_clock = self.runtime_context.lock().as_ref()?.project_clock.clone();
        let ns = project_clock.machine_ns_between_ticks()?;
        Some(milliseconds(ns as u64))
    }

    /// Every second of the last minute a viewer last sent `last_sent` was not sent, beside what it
    /// is then last sent; `None` where there is none.
    pub(crate) fn live_performance_since(
        &self,
        last_sent: Option<LivePerformanceLastSent>,
    ) -> Option<(LivePerformanceMeasuredOnTheWire, LivePerformanceLastSent)> {
        self.live_performance
            .measured_since(last_sent, self.project_id(), self.project_tag())
    }
}
