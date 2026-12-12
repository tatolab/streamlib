// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::{Duration, Instant};
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

use serial_test::serial;
use streamlib::sdk::nodes::NodeSpec;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner, RuntimeStatus};
use streamlib_engine::core::nodes::NODE_REGISTRY;
use streamlib_engine::core::{Result, RuntimeContextFullAccess};

/// How long the host's wait is allowed to run before the test gives up on the
/// request being observed. Generous against the wait's 100 ms poll — the point
/// is that the wait ends because of the request, not because of this bound.
const SHUTDOWN_OBSERVED_WATCHDOG: Duration = Duration::from_secs(5);

#[streamlib::sdk::node(
    execution = manual,
)]
pub fn shutdown_requesting_test_node(ctx: &RuntimeContextFullAccess<'_>) -> Result<()> {
    ctx.runtime()
        .request_this_projects_shutdown("integration test: the node decided the run is over")
}

fn an_empty_project_loaded_into(
    runner: &Runner,
    project_directory: &std::path::Path,
) -> Arc<LoadedProjectInThisRuntime> {
    runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory,
            "main",
        ))
        .expect("an empty project loads")
}

/// Run `wait` on a thread of its own under a watchdog, and assert it ended
/// cleanly before the watchdog with the project stopped and unloaded.
/// `what_requested_the_shutdown` names the leg under test in the failure
/// message.
fn assert_the_wait_ends_before_the_watchdog(
    runner: &Arc<Runner>,
    project: &Arc<LoadedProjectInThisRuntime>,
    what_requested_the_shutdown: &str,
    wait: impl FnOnce() -> Result<()> + Send + 'static,
) {
    let started = Instant::now();
    let (wait_ended, wait_has_ended) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = wait_ended.send(wait());
    });
    let wait_outcome = wait_has_ended
        .recv_timeout(SHUTDOWN_OBSERVED_WATCHDOG)
        .unwrap_or_else(|_| {
            panic!(
                "the wait did not end on {what_requested_the_shutdown} within \
                 {SHUTDOWN_OBSERVED_WATCHDOG:?}"
            )
        });
    wait_outcome.expect("the wait must end cleanly");

    assert!(
        started.elapsed() < SHUTDOWN_OBSERVED_WATCHDOG,
        "the wait must end on {what_requested_the_shutdown}; ran for {:?}",
        started.elapsed()
    );
    assert_eq!(
        project.status(),
        RuntimeStatus::Stopped,
        "the project must run its normal teardown after {what_requested_the_shutdown}",
    );
    assert!(
        runner.ids_of_the_loaded_projects().is_empty(),
        "a project that ended must leave the project table"
    );
}

#[test]
#[serial]
fn a_node_shutdown_request_ends_the_hosts_wait_on_its_project() {
    NODE_REGISTRY.register::<ShutdownRequestingTestNode::Node>();

    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path());
    project
        .add_node(NodeSpec::new(
            ShutdownRequestingTestNode::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("add the shutdown-requesting node");
    project.start().expect("project start");

    let waiting_runner = Arc::clone(&runner);
    let waited_on = Arc::clone(&project);
    assert_the_wait_ends_before_the_watchdog(
        &runner,
        &project,
        "the node's shutdown request",
        move || waiting_runner.wait_until_the_project_ends(&waited_on),
    );
}

/// A request issued from the host thread after `start()` and before the host
/// waits is never lost to the wait starting late.
#[test]
#[serial]
fn a_request_issued_before_the_host_waits_still_ends_the_wait() {
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path());
    project.start().expect("project start");

    project.ask_for_this_projects_shutdown("integration test: requested before the host waited");

    let waiting_runner = Arc::clone(&runner);
    let waited_on = Arc::clone(&project);
    assert_the_wait_ends_before_the_watchdog(
        &runner,
        &project,
        "the request issued before the wait",
        move || waiting_runner.wait_until_the_project_ends(&waited_on),
    );
}

/// A host that decides to abort asks for the machine's shutdown before it
/// starts its project. The machine's level is cleared when the signal owner's
/// run ends, never when a project starts, so the request survives to the wait
/// instead of being discarded — otherwise the caller gets `Ok(())` and a
/// project that never stops.
///
/// Mental revert: clear the machine's level at the top of
/// `run_owning_the_machine_shutdown_signals` and the wait runs to the
/// watchdog — the elapsed-time assertion then fails.
#[test]
#[serial]
fn a_machine_shutdown_requested_before_start_is_observed_by_the_signal_owners_wait() {
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path());

    runner
        .request_the_shutdown_of_every_loaded_project(
            "integration test: the host aborted before start()",
        )
        .expect("the machine's shutdown is requested");

    let waiting_runner = Arc::clone(&runner);
    let waited_on = Arc::clone(&project);
    assert_the_wait_ends_before_the_watchdog(
        &runner,
        &project,
        "the machine's shutdown requested before start",
        move || {
            waiting_runner.run_owning_the_machine_shutdown_signals(|| {
                waited_on.start()?;
                waiting_runner.wait_until_the_project_ends(&waited_on)
            })
        },
    );
}
