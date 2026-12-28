// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project whose start was refused stays loaded and starts again by itself: after doubling
//! waits, at once on an edit, and at the runtime's next start; a project crashing the runtime never
//! does.

use super::*;
use crate::core::descriptors::{NodeClassShortName, NodeDescriptor};
use crate::core::nodes::{HowANodeOfADescribedTypeRuns, NodeSpec};
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticRecoveryOnTheWire;

/// How long a test waits for the runtime to start a project again by itself: past the first
/// wait of one second, with room for a slow start.
const A_START_AGAIN_TEST_DEADLINE: Duration = Duration::from_secs(20);

/// The type of a node whose constructor refuses, so a start whose graph holds one fails its
/// compile.
const NODE_TYPE_WHOSE_CONSTRUCTOR_REFUSES: &str = "test_nodes:ConstructorRefuses";

/// Install on `runner`, before any start, a setup hook that refuses the engine's GPU context
/// once: the GPU is not ready for the first start and is for every one after it.
fn the_gpu_refused_to_the_first_start_of(runner: &Runner) {
    runner
        .install_setup_hook(|_| Err(Error::Configuration("the GPU is not ready yet".into())))
        .expect("a hook installed before any start is queued");
}

/// The listing of the project `project_id` on `runner`.
fn the_listing_of(runner: &Runner, project_id: &str) -> OpenProjectListing {
    runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == project_id)
        .unwrap_or_else(|| panic!("`{project_id}` is listed"))
}

/// Whether `project` runs: started, not held from its document.
fn runs(loaded_project: &LoadedProjectInThisRuntime) -> bool {
    !loaded_project.is_held_from_its_document() && loaded_project.runtime_context.lock().is_some()
}

/// Wait until `project` runs and its record, in `projects_directory`, has forgotten its refused
/// start, which the start again writes once the project runs, and answer how long that took; fail
/// the test past `deadline`.
fn the_time_until_it_runs(
    loaded_project: &LoadedProjectInThisRuntime,
    projects_directory: &Path,
    deadline: Duration,
) -> Duration {
    let waited_from = Instant::now();
    while !runs(loaded_project)
        || the_record_of(projects_directory, loaded_project.project_id()).is_failed()
    {
        assert!(
            waited_from.elapsed() < deadline,
            "the project `{}` was never started again",
            loaded_project.project_id()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    waited_from.elapsed()
}

/// An open whose start the GPU refuses leaves the comp loaded, its graph there to read, and
/// listed failed as `gpu_context_not_made`, whose recovery is to wait for the start; once the GPU
/// is ready the runtime starts it by itself, with no `reload_project` sent, and forgets the
/// refusal.
///
/// Mental-revert: a refused start held without a start again never runs until its project is
/// opened again.
#[test]
#[serial]
fn an_open_the_gpu_refused_is_running_once_the_gpu_is_with_nothing_sent() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    the_gpu_refused_to_the_first_start_of(&runner);
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");

    let played = a_project_opened_on(&runner, &project);
    let held = runner.loaded_project_of_the_id(&camera).unwrap();

    assert_eq!(
        played
            .comps
            .iter()
            .map(|loaded_project| (loaded_project.project_id.as_str(), loaded_project.state))
            .collect::<Vec<_>>(),
        [(camera.as_str(), Some(OpenProjectListingState::Failed))],
        "{played:?}"
    );
    assert!(
        held.is_held_from_its_document(),
        "the refused project stays loaded"
    );
    assert_eq!(held.node_count(), 1);
    let record = the_record_of(state_directory.path(), &camera);
    assert!(
        record.starts_again_by_itself(),
        "a refused start waits to start again: {record:?}"
    );
    let listed = the_listing_of(&runner, &camera);
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(
        listed
            .condition
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.kind, diagnostic.recovery))
            .collect::<Vec<_>>(),
        [(
            DiagnosticKindOnTheWire::GpuContextNotMade,
            DiagnosticRecoveryOnTheWire::WaitForTheStart
        )],
        "{listed:?}"
    );

    the_time_until_it_runs(&held, state_directory.path(), A_START_AGAIN_TEST_DEADLINE);

    let still_loaded = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(Arc::ptr_eq(&held, &still_loaded), "started in place");
    assert!(!the_record_of(state_directory.path(), &camera).is_failed());
    let listed = the_listing_of(&runner, &camera);
    assert_eq!(listed.state, OpenProjectListingState::Running, "{listed:?}");
    assert!(listed.condition.diagnostics.is_empty(), "{listed:?}");
}

/// A project recorded refused its start is started again at the runtime's next start, and one
/// the GPU refuses then is held loaded and running once the GPU is, with nothing sent.
///
/// Mental-revert: a record held failed at the next start, as any other failure is, leaves the
/// comp held from its document.
#[test]
#[serial]
fn a_project_refused_its_start_starts_at_the_runtimes_next_start_and_again_once_the_gpu_is_ready() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("refused"));
    let refused = project.project_id_of("refused");
    let mut record = a_record_of(&project, "refused");
    record.fail_as(
        ProjectFailureKind::GpuContextNotMade,
        "the GPU was not ready".to_owned(),
    );
    records_in(state_directory.path()).write(&record).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    the_gpu_refused_to_the_first_start_of(&runner);

    runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
        &HowThePreviousRuntimeRunEnded::Cleanly,
    );
    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::HeldFromItsDocument { project_id }] if *project_id == refused
        ),
        "the project refused again is held loaded: {reloads:?}"
    );
    let held = runner.loaded_project_of_the_id(&refused).unwrap();
    assert!(held.is_held_from_its_document());
    let recorded = the_record_of(state_directory.path(), &refused);
    assert!(recorded.starts_again_by_itself(), "{recorded:?}");
    assert!(
        recorded
            .failed_because
            .as_deref()
            .is_some_and(|why| why.contains("the GPU is not ready yet")),
        "the record keeps the refusal of this start: {recorded:?}"
    );

    the_time_until_it_runs(&held, state_directory.path(), A_START_AGAIN_TEST_DEADLINE);

    assert!(!the_record_of(state_directory.path(), &refused).is_failed());
}

/// A project recorded refused its start whose start lands at the runtime's next start is
/// re-loaded running, and the refusal is forgotten.
#[test]
#[serial]
fn a_project_refused_its_start_is_reloaded_running_at_the_runtimes_next_start() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("refused"));
    let refused = project.project_id_of("refused");
    let mut record = a_record_of(&project, "refused");
    record.fail_as(
        ProjectFailureKind::GpuContextNotMade,
        "the GPU was not ready".to_owned(),
    );
    records_in(state_directory.path()).write(&record).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::Reloaded { project_id }] if *project_id == refused
        ),
        "{reloads:?}"
    );
    assert!(runs(&runner.loaded_project_of_the_id(&refused).unwrap()));
    assert!(!the_record_of(state_directory.path(), &refused).is_failed());
}

/// A start refused because a node of its graph cannot be built stays refused while that node
/// stays, through the runtime's timed starts; the edit that removes the node starts it at once,
/// before the next timed start is due.
///
/// Mental-revert: starting a refused project again only after its waits leaves it refused until
/// the next wait has passed, seconds after the edit that cured it.
#[test]
#[serial]
fn an_edit_that_removes_the_cause_of_a_refused_start_starts_the_project() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    the_gpu_refused_to_the_first_start_of(&runner);
    a_project_opened_on(&runner, &project);
    let held = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(
        held.is_held_from_its_document(),
        "its first start is refused"
    );
    let node_type = NodeClassImportPath::new(NODE_TYPE_WHOSE_CONSTRUCTOR_REFUSES).unwrap();
    held.node_types_this_project_resolves()
        .register_a_type_described_in_this_projects_node_interpreter(
            NodeDescriptor::new(
                NodeClassShortName::new("ConstructorRefuses").unwrap(),
                node_type.clone(),
                "a node type whose constructor refuses, for a test",
            ),
            HowANodeOfADescribedTypeRuns::AsANodeItsConstructorBuilds(Box::new(|node| {
                Err(Error::Configuration(format!(
                    "`{}` cannot be built in this test",
                    node.id
                )))
            })),
        )
        .unwrap();
    let unbuildable = held
        .add_node(NodeSpec::new(node_type, serde_json::Value::Null))
        .unwrap();

    let refused_at = Instant::now();
    let the_kinds_listed = || -> Vec<DiagnosticKindOnTheWire> {
        the_listing_of(&runner, &camera)
            .condition
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.kind)
            .collect()
    };
    while the_kinds_listed() != [DiagnosticKindOnTheWire::GraphCompileFailed] {
        assert!(
            refused_at.elapsed() < A_START_AGAIN_TEST_DEADLINE,
            "the edit adding the node is started again and refused: {:?}",
            the_kinds_listed()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        the_listing_of(&runner, &camera).state,
        OpenProjectListingState::Failed
    );
    // Past the timed starts at one and three seconds, each refused again; the next is due at
    // seven.
    std::thread::sleep(Duration::from_millis(4_500).saturating_sub(refused_at.elapsed()));
    {
        // A start holds this while it runs, and the project is not held from its document meanwhile.
        let _no_start_is_under_way = runner.project_actions.one_project_action_at_a_time.lock();
        assert!(
            held.is_held_from_its_document(),
            "the cause stays, so the project does"
        );
    }
    assert!(
        the_record_of(state_directory.path(), &camera).starts_again_by_itself(),
        "it still waits to start"
    );
    // The refused start put the graph back with nodes of its own, so the node is found again.
    let unbuildable = held
        .compiler
        .scope(|graph, _tx| {
            graph
                .traversal()
                .v(())
                .iter()
                .find(|node| node.node_type.as_str() == NODE_TYPE_WHOSE_CONSTRUCTOR_REFUSES)
                .map(|node| node.id.clone())
        })
        .unwrap_or_else(|| panic!("the held graph keeps `{unbuildable}`"));

    held.remove_node(&unbuildable).unwrap();
    let edited_at = refused_at.elapsed();

    the_time_until_it_runs(&held, state_directory.path(), A_START_AGAIN_TEST_DEADLINE);
    let started_at = refused_at.elapsed();
    assert!(
        started_at < Duration::from_millis(6_500),
        "the edit at {edited_at:?} started the project at {started_at:?}, after the timed start \
         due at seven seconds would have"
    );
    assert!(!the_record_of(state_directory.path(), &camera).is_failed());
}

/// A project that keeps crashing the runtime is held at the runtime's start, none of its node code
/// read, and the runtime never starts it by itself, past the waits a refused start is tried again
/// after.
///
/// Mental-revert: a project crashing the runtime retried like a refused start crashes it again.
#[test]
#[serial]
fn a_project_that_keeps_crashing_the_runtime_is_held_and_never_started_by_itself() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("crasher"));
    let crasher = project.project_id_of("crasher");
    records_in(state_directory.path())
        .write(&a_record_of(&project, "crasher"))
        .unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    for _ in 0..RUNTIME_CRASHES_IN_A_ROW_THAT_FAIL_A_PROJECT {
        runner.count_the_previous_runtime_runs_end_against_the_recorded_projects(
            &a_crash_pinned_on(&[crasher.as_str()]),
        );
    }
    let failed = the_record_of(state_directory.path(), &crasher);
    assert!(failed.is_failed_for_crashing_the_runtime(), "{failed:?}");
    assert!(!failed.starts_again_by_itself(), "{failed:?}");

    let reloads = runner.reload_every_recorded_project_not_closed_at_once();

    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::HeldFromItsDocument { project_id }] if *project_id == crasher
        ),
        "{reloads:?}"
    );
    let held = runner.loaded_project_of_the_id(&crasher).unwrap();
    std::thread::sleep(Duration::from_millis(3_500));
    assert!(
        held.is_held_from_its_document() && held.runtime_context.lock().is_none(),
        "the runtime never starts a project crashing it by itself"
    );
    let listed = the_listing_of(&runner, &crasher);
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(the_record_of(state_directory.path(), &crasher), failed);
}

/// A close reaches a project waiting to start again: it is unloaded and recorded closed, and the
/// runtime starts it no more.
///
/// Mental-revert: a close that skipped a failed project left the runtime starting it behind the
/// close.
#[test]
#[serial]
fn a_close_ends_the_starts_again_of_a_project_whose_start_was_refused() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    the_gpu_refused_to_the_first_start_of(&runner);
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let held = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(
        held.is_held_from_its_document(),
        "its first start is refused"
    );

    let closed = runner.close_project(project.path()).unwrap();
    let closed = the_project_action_once_finished(&runner, &closed.action_id);

    assert_eq!(
        closed.state,
        ProjectLifecycleActionState::Done,
        "{closed:?}"
    );
    assert!(the_record_of(state_directory.path(), &camera).closed);
    std::thread::sleep(Duration::from_millis(2_500));
    assert!(held.has_ended() && held.runtime_context.lock().is_none());
    assert!(
        runner.ids_of_the_loaded_projects().is_empty(),
        "a closed project is not started again"
    );
}

/// A project the lost GPU refused its start is held loaded and never started again by the runtime
/// that lost it, whose wait would otherwise end in a start; its record leaves the start to the
/// next runtime, which makes it.
///
/// Mental-revert: started again after its waits as other refused starts are, it is refused for as
/// long as the runtime runs, or, the loss faked on this thread alone, it runs.
#[cfg(target_os = "linux")]
#[test]
#[serial]
fn a_project_the_lost_gpu_refused_its_start_is_started_again_by_the_next_runtime_alone() {
    use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_the_gpu_lost_on_this_thread;

    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("refused"));
    let refused = project.project_id_of("refused");
    records_in(state_directory.path())
        .write(&a_record_of(&project, "refused"))
        .unwrap();
    let that_lost_it = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let reloads = with_the_gpu_lost_on_this_thread(|| {
        that_lost_it.reload_every_recorded_project_not_closed_at_once()
    });

    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::HeldFromItsDocument { project_id }] if *project_id == refused
        ),
        "{reloads:?}"
    );
    let held = that_lost_it.loaded_project_of_the_id(&refused).unwrap();
    std::thread::sleep(Duration::from_millis(2_500));
    assert!(
        held.is_held_from_its_document() && held.runtime_context.lock().is_none(),
        "the runtime that lost the GPU starts nothing again"
    );
    let recorded = the_record_of(state_directory.path(), &refused);
    assert!(
        recorded.starts_again_by_itself()
            && recorded
                .failed_because
                .as_deref()
                .is_some_and(|why| why.contains("until the runtime is restarted")),
        "the record leaves the start to the next runtime: {recorded:?}"
    );
    drop(held);
    drop(that_lost_it);

    let next = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let reloads = next.reload_every_recorded_project_not_closed_at_once();

    assert!(
        matches!(
            reloads.as_slice(),
            [ProjectReloadAtTheStart::Reloaded { project_id }] if *project_id == refused
        ),
        "{reloads:?}"
    );
    assert!(runs(&next.loaded_project_of_the_id(&refused).unwrap()));
    assert!(!the_record_of(state_directory.path(), &refused).is_failed());
}

/// A project the lost GPU shut down is listed failed for it, asking for the runtime to be
/// restarted, while its record stays as it was, so the next runtime starts it; a closed one is
/// listed closed.
///
/// Mental-revert: listed as its record says, it reads as running with nothing loaded.
#[cfg(target_os = "linux")]
#[test]
#[serial]
fn a_project_the_lost_gpu_shut_down_is_listed_asking_for_a_restart_of_the_runtime() {
    use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_the_gpu_lost_on_this_thread;

    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    project.write_the_graph_document(the_graph_of_a_comp_named("shut-down"));
    let shut_down = project.project_id_of("shut-down");
    let mut record = a_record_of(&project, "shut-down");
    records_in(state_directory.path()).write(&record).unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));

    let listed = with_the_gpu_lost_on_this_thread(|| the_listing_of(&runner, &shut_down));

    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(
        listed
            .condition
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.kind, diagnostic.recovery))
            .collect::<Vec<_>>(),
        [(
            DiagnosticKindOnTheWire::GpuLost,
            DiagnosticRecoveryOnTheWire::RestartTheRuntime
        )],
        "{listed:?}"
    );
    assert!(!the_record_of(state_directory.path(), &shut_down).is_failed());

    record.mark_closed();
    records_in(state_directory.path()).write(&record).unwrap();
    let closed = with_the_gpu_lost_on_this_thread(|| the_listing_of(&runner, &shut_down));
    assert_eq!(closed.state, OpenProjectListingState::Closed);
    assert!(closed.condition.diagnostics.is_empty(), "{closed:?}");
}
