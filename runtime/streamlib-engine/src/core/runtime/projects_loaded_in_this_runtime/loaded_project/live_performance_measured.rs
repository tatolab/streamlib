// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What this project does, measured once a second from its start to its stop.

use std::sync::{Arc, Weak};

use streamlib_runtime_client_contract::local_api_wire_contract::LivePerformanceMeasuredOnTheWire;

use super::{EndedWhenLetGo, LoadedProjectInThisRuntime};
use crate::core::context::RuntimeContext;
use crate::core::graph::GraphState;
use crate::core::live_performance::{
    LivePerformanceLastSent, WiresOfOneSecond, until_the_second_ends,
};
use crate::core::logging::polled_in_a_project_log_route_entry;
use crate::core::media_clock::MediaClock;
use crate::core::pubsub::RuntimeEvent;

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
                        tokio::time::sleep(until_the_second_ends()).await;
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
        let runtime_context = self.runtime_context.lock().clone();
        let clock_content_ages_on = runtime_context.as_ref().and_then(|runtime_context| {
            self.live_performance
                .clock_content_aged_on(&runtime_context.project_clock)
        });
        let measured = self.compiler.scope_reading(|graph| {
            let measured_at_ns = MediaClock::now().as_nanos() as u64;
            // A stop under way takes the graph's nodes out.
            (graph.state() == GraphState::Running).then(|| {
                (
                    measured_at_ns,
                    WiresOfOneSecond::read_off(graph, measured_at_ns, clock_content_ages_on),
                )
            })
        });
        let Some((measured_at_ns, wires)) = measured else {
            return;
        };
        self.live_performance.keep(measured_at_ns, wires);
        self.publish_on_this_projects_topic(RuntimeEvent::LivePerformanceDidGetMeasured);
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
