// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Threads a project left running as it ended: a held node callback, and a teardown its watchdog
//! abandoned.

use super::loaded_projects_shutdown_and_wait_tests::the_escalation_once_it_reaches;
use super::*;

/// Set once [`CallbackHeldUntilTheTestLetsGo`] is inside its callback.
static THE_HELD_CALLBACK_HAS_BEGUN: AtomicBool = AtomicBool::new(false);

/// Set by the test to let [`CallbackHeldUntilTheTestLetsGo`] return.
static THE_HELD_CALLBACK_MAY_RETURN: AtomicBool = AtomicBool::new(false);

/// A source whose first callback does not return until the test lets it,
/// or for a minute.
#[crate::node(execution = continuous(interval_ms = 5))]
pub(crate) fn callback_held_until_the_test_lets_go()
-> impl FnMut(&crate::core::context::RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        THE_HELD_CALLBACK_HAS_BEGUN.store(true, Ordering::SeqCst);
        let held_until = std::time::Instant::now() + Duration::from_secs(60);
        while !THE_HELD_CALLBACK_MAY_RETURN.load(Ordering::SeqCst)
            && std::time::Instant::now() < held_until
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn a_forced_machine_shutdown_abandons_a_held_native_callback_an_unload_is_waiting_on() {
    const NATIVE_NODE_THREAD_GRACEFUL_JOIN_BUDGET: Duration = Duration::from_secs(5);

    let _machine_level_cleared =
        crate::core::runtime::TheMachinesShutdownEscalationClearedOnDrop::clear_now_and_on_drop();
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let holding = a_project_whose_native_callback_is_held(&runner, project_directory.path());

    let (unload_returned, the_unload_has_returned) = std::sync::mpsc::channel();
    let unloading_runner = Arc::clone(&runner);
    let unload_began = std::time::Instant::now();
    let unload = std::thread::spawn(move || {
        let outcome = unloading_runner.unload_project("holding");
        let _ = unload_returned.send((outcome, unload_began.elapsed()));
    });
    the_escalation_once_it_reaches(
        RuntimeShutdownEscalation::Graceful,
        A_PROJECT_ENDS_WITHIN,
        || holding.this_projects_shutdown_escalation().escalation(),
    );
    crate::core::runtime::escalate_the_machines_shutdown_for_a_delivered_signal("unit test");
    crate::core::runtime::escalate_the_machines_shutdown_for_a_delivered_signal("unit test");
    let unload_outcome = the_unload_has_returned.recv_timeout(A_PROJECT_ENDS_WITHIN);
    let abandoned_threads = holding.node_threads_abandoned_and_still_running().len();
    THE_HELD_CALLBACK_MAY_RETURN.store(true, Ordering::SeqCst);

    let (_ended_reporting, unloaded_in) =
        unload_outcome.expect("the unload never returned after the machine's shutdown was forced");
    unload.join().expect("the unload's thread ends");
    wait_until_every_abandoned_thread_returned(&holding);
    assert_eq!(
        holding.this_projects_shutdown_escalation().escalation(),
        RuntimeShutdownEscalation::Forced
    );
    assert!(
        unloaded_in < NATIVE_NODE_THREAD_GRACEFUL_JOIN_BUDGET / 2,
        "the unload took {unloaded_in:?}; a forced shutdown abandons a held native callback \
         well inside the {NATIVE_NODE_THREAD_GRACEFUL_JOIN_BUDGET:?} graceful budget"
    );
    assert_eq!(
        abandoned_threads, 1,
        "the held callback's thread is abandoned, not joined"
    );
    assert!(runner.ids_of_the_loaded_projects().is_empty());
}

/// A started project in `runner` whose one node's native callback has begun,
/// and returns only once `THE_HELD_CALLBACK_MAY_RETURN` is set.
fn a_project_whose_native_callback_is_held(
    runner: &Arc<Runner>,
    project_directory: &std::path::Path,
) -> Arc<LoadedProjectInThisRuntime> {
    use crate::core::nodes::{NODE_REGISTRY, NodeSpec};

    THE_HELD_CALLBACK_HAS_BEGUN.store(false, Ordering::SeqCst);
    THE_HELD_CALLBACK_MAY_RETURN.store(false, Ordering::SeqCst);
    NODE_REGISTRY.register::<CallbackHeldUntilTheTestLetsGo::Node>();
    let holding = an_empty_project_loaded_into(runner, project_directory, "holding");
    holding
        .add_node(NodeSpec::new(
            CallbackHeldUntilTheTestLetsGo::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("the holding source is added");
    holding.start().expect("the project starts");
    let callback_begun_by = std::time::Instant::now() + Duration::from_secs(30);
    while !THE_HELD_CALLBACK_HAS_BEGUN.load(Ordering::SeqCst) {
        assert!(
            std::time::Instant::now() < callback_begun_by,
            "the holding source never entered its callback"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    holding
}

fn wait_until_every_abandoned_thread_returned(project: &LoadedProjectInThisRuntime) {
    let returned_by = std::time::Instant::now() + Duration::from_secs(10);
    while !project
        .node_threads_abandoned_and_still_running()
        .is_empty()
    {
        assert!(
            std::time::Instant::now() < returned_by,
            "the abandoned thread never returned"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An engine dropped above a project teardown its watchdog abandoned outlives
/// that teardown while it runs, and is torn down as any other once it finished.
#[test]
#[serial]
fn an_engine_outlives_a_teardown_it_abandoned_only_while_it_runs() {
    for the_teardown_finishes_before_the_engine_drops in [false, true] {
        let project_directory = a_project_directory_this_test_owns();
        let runner = Runner::new().expect("Runner::new");
        let resources = Arc::clone(&runner.engine_resources_shared_by_every_project);
        let hung = runner
            .load_an_empty_project_whose_teardown_watchdog_fires_after(
                options_loading_a_comp_of_the_test_project_at(project_directory.path(), "hung"),
                Duration::from_millis(300),
            )
            .expect("the project loads");
        let the_hung_teardown_waits_on = hung.runtime_context.lock();
        hung.ask_for_this_projects_shutdown("the test hangs this project's teardown");
        assert!(hung.wait_for_this_projects_end_within(A_PROJECT_ENDS_WITHIN));
        let a_thread_may_still_run = || {
            resources
                .threads_ended_projects_abandoned
                .lock()
                .may_one_still_run()
        };
        assert!(a_thread_may_still_run(), "the hung teardown is not counted");
        let mut the_hung_teardown_waits_on = Some(the_hung_teardown_waits_on);
        if the_teardown_finishes_before_the_engine_drops {
            the_hung_teardown_waits_on.take();
            let finished_by = std::time::Instant::now() + A_PROJECT_ENDS_WITHIN;
            while a_thread_may_still_run() {
                assert!(
                    std::time::Instant::now() < finished_by,
                    "a teardown that finished is still counted as running"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let engine = Arc::downgrade(&resources);
        let logging_was_held = resources.process_logging_pathway_hold.is_held();
        drop(resources);
        drop(runner);
        drop(the_hung_teardown_waits_on);
        // The released teardown lets go of the project, and of the engine
        // with it, as it returns.
        let returned_by = std::time::Instant::now() + A_PROJECT_ENDS_WITHIN;
        while Arc::strong_count(&hung) > 1 {
            assert!(
                std::time::Instant::now() < returned_by,
                "the released teardown never finished"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(hung);

        assert!(logging_was_held, "the engine holds no logging to let go of");
        if let Some(kept) = engine.upgrade() {
            assert!(
                !kept.process_logging_pathway_hold.is_held(),
                "an engine kept for the life of the process still holds its logging"
            );
        }
        assert_eq!(
            engine.upgrade().is_some(),
            !the_teardown_finishes_before_the_engine_drops,
            "the_teardown_finishes_before_the_engine_drops: \
             {the_teardown_finishes_before_the_engine_drops}"
        );
    }
}

/// An engine dropped above a node thread it abandoned outlives that thread:
/// the thread's return, which may come as the process exits, drops neither the
/// engine nor its GPU context. One whose abandoned threads have all returned is
/// torn down as any other.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn an_engine_outlives_a_node_thread_it_abandoned() {
    for the_thread_returns_before_the_engine_drops in [false, true] {
        let _machine_level_cleared =
            crate::core::runtime::TheMachinesShutdownEscalationClearedOnDrop::clear_now_and_on_drop(
            );
        let project_directory = a_project_directory_this_test_owns();
        let runner = Runner::new().expect("Runner::new");
        let engine = Arc::downgrade(&runner.engine_resources_shared_by_every_project);
        let holding = a_project_whose_native_callback_is_held(&runner, project_directory.path());

        crate::core::runtime::escalate_the_machines_shutdown_for_a_delivered_signal("unit test");
        crate::core::runtime::escalate_the_machines_shutdown_for_a_delivered_signal("unit test");
        let _reported = runner.unload_project("holding");
        assert_eq!(holding.node_threads_abandoned_and_still_running().len(), 1);
        let abandoned = holding.compiler.node_threads_it_abandoned();
        if the_thread_returns_before_the_engine_drops {
            THE_HELD_CALLBACK_MAY_RETURN.store(true, Ordering::SeqCst);
            wait_until_every_abandoned_thread_returned(&holding);
        }
        drop(holding);
        drop(runner);
        THE_HELD_CALLBACK_MAY_RETURN.store(true, Ordering::SeqCst);
        for thread in abandoned.lock().drain(..) {
            thread
                .join_handle
                .join()
                .expect("the abandoned thread returns");
        }

        assert_eq!(
            engine.upgrade().is_some(),
            !the_thread_returns_before_the_engine_drops,
            "the_thread_returns_before_the_engine_drops: \
             {the_thread_returns_before_the_engine_drops}"
        );
    }
}

/// A project's node threads are noted with the teardown its watchdog
/// abandoned, though none was abandoned yet: the teardown goes on, abandons a
/// held node thread and ends, and that thread still holds the engine.
#[test]
#[serial]
fn a_node_thread_an_abandoned_teardown_abandons_later_is_counted() {
    use crate::core::compiler::node_thread_shutdown::{
        AbandonedNodeThreadStillRunning, NodeDisplayNameAndId, NodeThreadsAProjectAbandoned,
    };

    let runner = Runner::new().expect("Runner::new");
    let resources = &runner.engine_resources_shared_by_every_project;
    let node_threads = NodeThreadsAProjectAbandoned::default();
    let (let_the_teardown_end, teardown_ends) = std::sync::mpsc::channel::<()>();
    let teardown = std::thread::spawn(move || {
        let _ = teardown_ends.recv();
    });
    resources
        .note_the_threads_an_ended_project_abandoned(Arc::clone(&node_threads), Some(teardown));

    let (let_the_node_return, node_returns) = std::sync::mpsc::channel::<()>();
    node_threads.lock().push(AbandonedNodeThreadStillRunning {
        node: NodeDisplayNameAndId {
            node_display_name: "held".to_owned(),
            node_run_id: "held".into(),
        },
        join_handle: std::thread::spawn(move || {
            let _ = node_returns.recv();
        }),
    });
    drop(let_the_teardown_end);
    let waiting_since = std::time::Instant::now();
    while resources
        .threads_ended_projects_abandoned
        .lock()
        .may_a_teardown_still_run()
    {
        assert!(
            waiting_since.elapsed() < Duration::from_secs(10),
            "the teardown never ended"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(
        resources
            .threads_ended_projects_abandoned
            .lock()
            .may_one_still_run(),
        "the node thread the ended teardown abandoned is not counted"
    );
    drop(let_the_node_return);
}
