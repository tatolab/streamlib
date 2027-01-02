// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Fixtures shared by the engine's tests.

use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::core::graph::graph_snapshot::GraphSnapshot;
use crate::core::runtime::RuntimeShutdownEscalation;
use crate::core::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use crate::core::runtime::projects_loaded_in_this_runtime::loaded_project::LoadedProjectInThisRuntime;
use crate::core::runtime::{HowALoadedProjectEnded, RuntimeStatus};
use crate::core::{Error, Result};
use serial_test::serial;

mod a_failed_node_made_anew_in_place_tests;
mod a_follower_told_its_beat_links_by_each_compile_tests;
mod a_graph_change_compiled_off_the_async_runtime_tests;
mod a_knob_turned_beside_a_source_slow_to_set_up_tests;
mod a_link_changed_while_its_node_runs_long_tests;
mod a_node_failed_for_each_cause_tests;
mod a_port_following_its_device_switched_live_tests;
mod a_source_swapped_in_one_edit_tests;
mod a_start_refused_for_each_cause_tests;
mod a_start_whose_wiring_fails_tests;
mod a_viewer_opened_on_a_fused_shader_node_tests;
mod an_edit_reads_the_graph_without_what_its_nodes_hold_tests;
mod loaded_projects_shutdown_and_wait_tests;
mod only_the_wired_node_waits_for_a_slow_source_tests;
mod runner_construction_and_description_tests;
mod surface_share_service_tests;
mod threads_ended_projects_abandoned_tests;
mod two_projects_sharing_one_engine_tests;

/// An empty comp named `project_id` loaded into `runner`, its project in
/// `project_directory`.
fn an_empty_project_loaded_into(
    runner: &Runner,
    project_directory: &std::path::Path,
    project_id: &str,
) -> Arc<LoadedProjectInThisRuntime> {
    runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory,
            project_id,
        ))
        .expect("an empty project loads")
}

/// A project directory the test owns, removed with everything its projects
/// wrote when the test drops it.
fn a_project_directory_this_test_owns() -> tempfile::TempDir {
    crate::core::test_support::a_temporary_directory_at_owner_only_mode()
        .expect("a temporary project directory")
}

/// How long a test waits for a project to end before calling it hung.
const A_PROJECT_ENDS_WITHIN: Duration = Duration::from_secs(10);

/// Records every event published on one project's topic.
struct EveryEventOnOneProjectsTopic(Arc<Mutex<Vec<crate::core::pubsub::Event>>>);

impl crate::core::pubsub::EventListener for EveryEventOnOneProjectsTopic {
    fn on_event(&mut self, event: &crate::core::pubsub::Event) -> Result<()> {
        self.0.lock().push(event.clone());
        Ok(())
    }

    fn on_events_lost(&mut self, _lost_event_count: u64) -> Result<()> {
        Ok(())
    }
}

/// Subscribe a recorder to `project`'s topic, returning what it records and
/// the listener that keeps the subscription alive.
fn record_every_event_on_the_topic_of(
    project: &LoadedProjectInThisRuntime,
) -> (
    Arc<Mutex<Vec<crate::core::pubsub::Event>>>,
    Arc<Mutex<dyn crate::core::pubsub::EventListener>>,
) {
    use crate::core::pubsub::{PUBSUB, topics};

    let recorded = Arc::new(Mutex::new(Vec::new()));
    let listener: Arc<Mutex<dyn crate::core::pubsub::EventListener>> = Arc::new(Mutex::new(
        EveryEventOnOneProjectsTopic(Arc::clone(&recorded)),
    ));
    PUBSUB
        .subscribe(
            &topics::loaded_project(project.loaded_project_identity()),
            Arc::clone(&listener),
        )
        .expect("subscribe establishes the subscriber");
    (recorded, listener)
}

/// Publish a sentinel on `project`'s topic and wait for `recorded` to hold
/// it, returning everything recorded before it. A listener's queue is FIFO,
/// so the sentinel arriving means every event published before it that
/// reached this topic already has.
fn recorded_before_a_sentinel_on_the_topic_of(
    project: &LoadedProjectInThisRuntime,
    recorded: &Mutex<Vec<crate::core::pubsub::Event>>,
) -> Vec<crate::core::pubsub::Event> {
    use crate::core::pubsub::{Event, PUBSUB, topics};

    let topic = topics::loaded_project(project.loaded_project_identity());
    let sentinel = Event::custom(&topic, serde_json::json!({"sentinel": true}));
    PUBSUB.publish(&topic, &sentinel);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        {
            let recorded = recorded.lock();
            if let Some(sentinel_at) = recorded.iter().position(|event| *event == sentinel) {
                return recorded[..sentinel_at].to_vec();
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the sentinel published on the project's topic never arrived"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
