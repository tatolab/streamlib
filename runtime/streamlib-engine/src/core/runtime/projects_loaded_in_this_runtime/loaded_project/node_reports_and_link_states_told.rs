// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Telling this project's clients of what its nodes report and its links come to that no graph
//! event tells, looked at once for all of them, from its start to its stop.

use std::sync::Weak;
use std::time::Duration;

use super::LoadedProjectInThisRuntime;
use super::tasks_ended_when_let_go::{EndedWhenLetGo, asked_off_the_async_threads};
use crate::core::context::RuntimeContext;
use crate::core::graph::{GraphState, NodeReportsAndLinkStates};
use crate::core::pubsub::RuntimeEvent;

/// How often they are looked at, and so the most often clients are told they changed.
const NODE_REPORTS_AND_LINK_STATES_LOOKED_AT_EVERY: Duration = Duration::from_millis(500);

impl LoadedProjectInThisRuntime {
    /// Start telling of each change of what this project's nodes report and of its links' states,
    /// on `runtime_context`'s async runtime, in place of the telling an earlier start began.
    pub(super) fn start_telling_of_its_node_reports_and_link_states(
        &self,
        runtime_context: &RuntimeContext,
    ) {
        let this_project = Weak::clone(&self.this_project);
        let telling = EndedWhenLetGo::started_on(runtime_context, async move {
            let mut looks = tokio::time::interval(NODE_REPORTS_AND_LINK_STATES_LOOKED_AT_EVERY);
            looks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_seen = NodeReportsAndLinkStates::default();
            loop {
                looks.tick().await;
                let look = asked_off_the_async_threads(&this_project, move |project| {
                    project.tell_where_it_differs_from(last_seen)
                });
                last_seen = match look.await {
                    Ok(Some(seen)) => seen,
                    Ok(None) => return,
                    Err(failure) => {
                        tracing::warn!(
                            "what the project's nodes report was not looked at: {failure}"
                        );
                        NodeReportsAndLinkStates::default()
                    }
                };
            }
        });
        *self.telling_of_its_node_reports_and_link_states.lock() = Some(telling);
    }

    /// Tell of a change where what the nodes report and the links' states differ from `last_seen`,
    /// answering how they stand; `last_seen` where the project does not run.
    fn tell_where_it_differs_from(
        &self,
        last_seen: NodeReportsAndLinkStates,
    ) -> NodeReportsAndLinkStates {
        let seen = self.compiler.scope_reading(|graph| {
            (graph.state() == GraphState::Running)
                .then(|| NodeReportsAndLinkStates::read_off(graph))
        });
        match seen {
            Some(seen) if seen != last_seen => {
                self.publish_on_this_projects_topic(RuntimeEvent::NodeReportsOrLinkStatesDidChange);
                seen
            }
            _ => last_seen,
        }
    }
}
