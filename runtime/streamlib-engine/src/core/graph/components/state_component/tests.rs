// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use serde_json::Value as JsonValue;

use super::*;

/// What `graph` renders of `component` under its key, null when it renders none: the one key
/// its rendering changes from that of a node keeping nothing.
fn the_rendering_of(component: &impl GraphRenders<GraphNodeComponentsOnTheWire>) -> JsonValue {
    let keeping_nothing = serde_json::to_value(GraphNodeComponentsOnTheWire::default()).unwrap();
    let mut components = GraphNodeComponentsOnTheWire::default();
    component.render_onto(&mut components);
    let rendered = serde_json::to_value(components).unwrap();
    rendered
        .as_object()
        .and_then(|rendered| {
            rendered
                .iter()
                .find(|(key, value)| keeping_nothing.get(key.as_str()) != Some(*value))
                .map(|(_, value)| value.clone())
        })
        .unwrap_or(JsonValue::Null)
}

#[test]
fn a_node_that_has_not_failed_carries_each_reason_as_null() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Running));
    let mut components = GraphNodeComponentsOnTheWire::default();
    NodeFailureReasonComponent(Arc::clone(&state)).render_onto(&mut components);
    ProcessRaisingBecauseComponent(Arc::clone(&state)).render_onto(&mut components);
    NodeNotReadyBecauseComponent(Arc::clone(&state)).render_onto(&mut components);
    StateComponent(state).render_onto(&mut components);

    let rendered = serde_json::to_value(components).unwrap();
    for reason in [
        "failed_because",
        "process_raising_because",
        "not_ready_because",
    ] {
        assert_eq!(
            rendered.get(reason),
            Some(&JsonValue::Null),
            "a healthy node carries `{reason}` as null, never leaves it out: {rendered}"
        );
    }
}

#[test]
fn a_nodes_health_answers_its_failure_raise_or_readiness_as_one_diagnostic_at_its_place() {
    let place = DiagnosticPlaceOnTheWire::Node {
        node_id: "n-1".to_owned(),
        node_name: "blur".to_owned(),
        comp: None,
    };
    let diagnostic =
        |kind, words: &str| DiagnosticOnTheWire::of(kind, place.clone(), words.to_owned());

    let healthy = ObservableNodeState::new(NodeState::Running);
    assert_eq!(
        healthy.the_health_of_the_node(&place),
        (NodeHealthOnTheWire::Healthy, Vec::new())
    );

    let not_ready = ObservableNodeState::new(NodeState::Running);
    not_ready.note_why_the_node_is_not_ready(Some("no frame yet".to_owned()));
    assert_eq!(
        not_ready.the_health_of_the_node(&place),
        (
            NodeHealthOnTheWire::NotReady,
            vec![diagnostic(
                DiagnosticKindOnTheWire::NodeNotReady,
                "no frame yet"
            )]
        )
    );

    let raising = ObservableNodeState::new(NodeState::Running);
    raising.note_why_process_is_raising(Some("ZeroDivisionError".to_owned()));
    assert_eq!(
        raising.the_health_of_the_node(&place),
        (
            NodeHealthOnTheWire::Raising,
            vec![diagnostic(
                DiagnosticKindOnTheWire::NodeRaising,
                "ZeroDivisionError"
            )]
        )
    );
    raising.note_why_process_is_raising(None);
    assert_eq!(
        raising.the_health_of_the_node(&place).0,
        NodeHealthOnTheWire::Healthy,
        "a node that stops raising is healthy again"
    );

    let failed = ObservableNodeState::new(NodeState::Running);
    failed.fail_as(NodeFailureCause::SetupRefused, "setup failed: no camera");
    assert_eq!(
        failed.the_health_of_the_node(&place),
        (
            NodeHealthOnTheWire::Failed,
            vec![diagnostic(
                DiagnosticKindOnTheWire::NodeSetupRefused,
                "setup failed: no camera"
            )]
        )
    );

    let placeholder = ObservableNodeState::new(NodeState::Idle);
    placeholder.hold_as_a_placeholder("its node code did not describe `old:Filter`");
    assert_eq!(
        placeholder.the_health_of_the_node(&place),
        (
            NodeHealthOnTheWire::Failed,
            vec![diagnostic(
                DiagnosticKindOnTheWire::NodeTypeNotDescribed,
                "its node code did not describe `old:Filter`"
            )]
        )
    );
}

/// A deadline far enough out that reaching it means the wait failed to
/// observe the transition, rather than that the machine was slow.
const UNREACHABLE_DEADLINE: Duration = Duration::from_secs(30);

/// The whole point: the wait ends when the transition happens, not when
/// the deadline expires. A poll loop would pass the state assertion and
/// fail this one's timing bound.
#[test]
fn a_wait_ends_on_the_transition_rather_than_on_the_deadline() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Idle));

    let transitioning = Arc::clone(&state);
    let transition = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        transitioning.transition_to(NodeState::Running);
    });

    let began_waiting = Instant::now();
    let settled = state.wait_until_setup_resolved(began_waiting + UNREACHABLE_DEADLINE);
    let waited = began_waiting.elapsed();
    transition.join().expect("the transition thread panicked");

    assert_eq!(settled, NodeState::Running);
    assert!(
        waited < Duration::from_secs(5),
        "waited {waited:?} for a transition that happened after 50ms — the wait is not \
         riding the change signal"
    );
}

#[test]
fn a_failed_setup_ends_the_wait() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Idle));

    let failing = Arc::clone(&state);
    std::thread::spawn(move || failing.fail_as(NodeFailureCause::SetupRefused, "no camera"))
        .join()
        .expect("the transition thread panicked");

    assert_eq!(
        state.wait_until_setup_resolved(Instant::now() + UNREACHABLE_DEADLINE),
        NodeState::Error
    );
}

/// The missed-wakeup case: the transition already happened, so there is no
/// notification left to receive and the predicate alone has to end the wait.
#[test]
fn a_transition_that_already_happened_does_not_hang_the_wait() {
    let state = ObservableNodeState::new(NodeState::Pending);
    state.transition_to(NodeState::Running);

    assert_eq!(
        state.wait_until_setup_resolved(Instant::now() + UNREACHABLE_DEADLINE),
        NodeState::Running
    );
}

#[test]
fn a_failure_keeps_the_reason_it_failed_for() {
    let state = ObservableNodeState::new(NodeState::Pending);
    assert_eq!(state.failure_reason(), None);

    state.fail_as(
        NodeFailureCause::SetupRefused,
        "setup failed: no permission to create a camera",
    );
    state.transition_to_unless_already_failed(NodeState::Stopped);

    assert_eq!(state.current(), NodeState::Error);
    assert_eq!(
        state.failure_reason().as_deref(),
        Some("setup failed: no permission to create a camera")
    );
    assert_eq!(
        state.wait_until_setup_resolved(Instant::now() + UNREACHABLE_DEADLINE),
        NodeState::Error,
        "a failure with a reason ends the wait like one without"
    );
}

#[test]
fn a_not_ready_reason_is_held_while_the_node_runs_and_forgotten_once_it_stops() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Idle));
    let rendered = NodeNotReadyBecauseComponent(Arc::clone(&state));
    assert_eq!(the_rendering_of(&rendered), JsonValue::Null);

    state.note_why_the_node_is_not_ready(Some("`riv_path` is not set".to_string()));
    state.transition_to(NodeState::Running);
    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!("`riv_path` is not set"),
        "a report made from `setup()` survives into the run"
    );
    state.note_why_the_node_is_not_ready(None);

    state.note_why_the_node_is_not_ready(Some("`riv_path` is not set".to_string()));
    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!("`riv_path` is not set")
    );

    state.transition_to(NodeState::Running);
    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!("`riv_path` is not set")
    );

    state.note_why_the_node_is_not_ready(None);
    assert_eq!(the_rendering_of(&rendered), JsonValue::Null);

    state.note_why_the_node_is_not_ready(Some("`riv_path` is not set".to_string()));
    state.transition_to(NodeState::Stopped);
    assert_eq!(the_rendering_of(&rendered), JsonValue::Null);

    state.note_why_the_node_is_not_ready(Some("`riv_path` is not set".to_string()));
    assert_eq!(
        the_rendering_of(&rendered),
        JsonValue::Null,
        "a node that does not run holds no not-ready reason"
    );
}

/// A setup that refused a capture device nobody asked access for keeps the
/// device beside its words; any other refusal names no device.
#[test]
fn a_setup_refusing_a_capture_device_never_asked_for_keeps_the_device() {
    let waiting_for_the_camera = ObservableNodeState::new(NodeState::Pending);
    waiting_for_the_camera.fail_with_the_setup_refusal(&Error::CaptureDeviceAccessNeverAskedFor {
        device: PrivacyGatedCaptureDevice::Camera,
        refusal: "Camera access has not been asked for yet".to_owned(),
    });
    assert_eq!(waiting_for_the_camera.current(), NodeState::Error);
    assert_eq!(
        waiting_for_the_camera.capture_device_access_never_asked_for(),
        Some(PrivacyGatedCaptureDevice::Camera)
    );
    assert_eq!(
        waiting_for_the_camera.failure_reason().as_deref(),
        Some("setup failed: Camera access has not been asked for yet")
    );

    let refused_otherwise = ObservableNodeState::new(NodeState::Pending);
    refused_otherwise
        .fail_with_the_setup_refusal(&Error::Configuration("no such camera".to_owned()));
    assert_eq!(refused_otherwise.current(), NodeState::Error);
    assert_eq!(
        refused_otherwise.capture_device_access_never_asked_for(),
        None
    );
    let place = DiagnosticPlaceOnTheWire::Project;
    assert_eq!(
        [&waiting_for_the_camera, &refused_otherwise]
            .map(|state| state.the_health_of_the_node(&place).1[0].kind),
        [
            DiagnosticKindOnTheWire::CaptureDeviceAccessNeverAskedFor,
            DiagnosticKindOnTheWire::NodeSetupRefused
        ],
        "a capture device never asked for and any other setup refusal are told apart"
    );
}

/// Each cause that fails a node for good is answered as a kind of its own, in the words the
/// runtime gave.
///
/// A move to `Error` that names no cause is refused, so a node never reads as failed with
/// no diagnostic behind it.
///
/// Mental-revert: a move that wrote `Error` leaves a failed node no diagnostic says why.
#[test]
fn a_move_to_error_without_its_cause_is_refused() {
    let state = ObservableNodeState::new(NodeState::Running);

    state.transition_to(NodeState::Error);
    assert!(!state.transition_to_only_from(NodeState::Running, NodeState::Error));
    state.transition_to_unless_already_failed(NodeState::Error);

    assert_eq!(state.current(), NodeState::Running);
    assert!(state.failure().is_none());
}

/// Mental-revert: a failure that kept one kind for every cause would answer every node
/// failed alike, and the kinds would not all differ.
#[test]
fn each_cause_that_fails_a_node_reads_as_a_kind_of_its_own() {
    let place = DiagnosticPlaceOnTheWire::Node {
        node_id: "n-1".to_owned(),
        node_name: "camera".to_owned(),
        comp: None,
    };
    let mut kinds_read = std::collections::HashSet::new();
    // The lost GPU alone shares its kind, the one of a node that failed itself.
    for cause in NodeFailureCause::EVERY
        .into_iter()
        .filter(|cause| *cause != NodeFailureCause::TheGpuIsLost)
    {
        let state = ObservableNodeState::new(NodeState::Running);
        let words = format!("failed as {cause:?}");
        state.fail_as(cause, words.clone());
        let (health, diagnostics) = state.the_health_of_the_node(&place);
        assert_eq!(health, NodeHealthOnTheWire::Failed, "{cause:?}");
        assert_eq!(
            diagnostics,
            vec![DiagnosticOnTheWire::of(
                cause.on_the_wire(),
                place.clone(),
                words
            )],
            "{cause:?}"
        );
        assert!(
            kinds_read.insert(cause.on_the_wire()),
            "{cause:?} reads as a kind another cause reads as too"
        );
    }
}

#[test]
fn stopping_a_node_does_not_bury_why_it_stopped() {
    let failed = ObservableNodeState::new(NodeState::Running);
    failed.fail_as(NodeFailureCause::FailedItself, "it failed");
    failed.transition_to_unless_already_failed(NodeState::Stopped);
    assert_eq!(failed.current(), NodeState::Error);

    let clean = ObservableNodeState::new(NodeState::Running);
    clean.transition_to_unless_already_failed(NodeState::Stopped);
    assert_eq!(clean.current(), NodeState::Stopped);
}

#[test]
fn a_transition_only_from_a_state_leaves_every_other_state_alone() {
    let running = ObservableNodeState::new(NodeState::Running);
    assert!(running.transition_to_only_from(NodeState::Running, NodeState::Stopping));
    assert_eq!(running.current(), NodeState::Stopping);

    for kept in [NodeState::Idle, NodeState::Error, NodeState::Stopped] {
        let state = ObservableNodeState::new(kept);
        assert!(!state.transition_to_only_from(NodeState::Running, NodeState::Stopping));
        assert_eq!(state.current(), kept);
    }
}

#[test]
fn an_expired_deadline_reports_the_state_it_gave_up_in() {
    let state = ObservableNodeState::new(NodeState::Pending);

    let settled = state.wait_until_setup_resolved(Instant::now() + Duration::from_millis(20));

    assert_eq!(settled, NodeState::Pending);
    assert!(settled.is_before_setup_completed());
}

/// Readiness waits through a helper restart for the state the next start
/// settles on.
#[test]
fn a_restarting_node_is_waited_on_until_its_next_start_resolves() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Restarting));
    let restarter = {
        let state = Arc::clone(&state);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            state.transition_to(NodeState::Running);
        })
    };

    let settled = state.wait_until_setup_resolved(Instant::now() + Duration::from_secs(5));
    restarter.join().expect("the restarting thread finishes");

    assert_eq!(settled, NodeState::Running);
}

#[test]
fn the_restart_record_renders_its_count_and_the_last_exit_reason() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Running));
    let rendered = HelperProcessRestartsComponent(Arc::clone(&state));
    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!({"restart_count": 0, "last_exit_reason": null})
    );

    state.note_a_helper_process_death("its helper process ended with exit status: 1".into());
    state.transition_to(NodeState::Restarting);
    state.note_a_helper_process_restart();

    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!({
            "restart_count": 1,
            "last_exit_reason": "its helper process ended with exit status: 1",
        })
    );
    assert_eq!(
        the_rendering_of(&StateComponent(state)),
        serde_json::json!("Restarting")
    );
}

#[test]
fn the_failure_reason_renders_only_once_the_node_has_failed() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Running));
    let rendered = NodeFailureReasonComponent(Arc::clone(&state));
    assert_eq!(the_rendering_of(&rendered), JsonValue::Null);

    state.fail_as(
        NodeFailureCause::StartFailed,
        "start() raised: no such file \"lower_third.riv\"",
    );
    state.transition_to_unless_already_failed(NodeState::Stopped);

    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!("start() raised: no such file \"lower_third.riv\"")
    );
}

#[test]
fn the_contents_render_as_the_node_last_reported_them_and_go_once_it_takes_them_away() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Running));
    let rendered = || {
        let mut components = GraphNodeComponentsOnTheWire::default();
        NodeContentsComponent(Arc::clone(&state)).render_onto(&mut components);
        components
    };
    assert_eq!(rendered(), GraphNodeComponentsOnTheWire::default());

    let chair_at = |x: f64| {
        Some(NodeContents::from(vec![NodeContentsRowOnTheWire {
            path: "/World/Chair".into(),
            kind: "Xform".into(),
            properties: serde_json::json!({ "translate": [x, 0.0, 0.0] })
                .as_object()
                .cloned()
                .unwrap(),
            wired: Default::default(),
            described: Default::default(),
            also_shows: None,
        }]))
    };
    state.note_the_contents_of_the_node(chair_at(1.0));
    let first = rendered();
    assert_eq!(first.contents, chair_at(1.0));
    let held = first.contents_held.clone().expect("how much it holds");
    assert_eq!(held.rows, 1);

    // The same rows told again are the same report, so no client reads them again.
    state.note_the_contents_of_the_node(chair_at(1.0));
    assert_eq!(rendered(), first);

    state.note_the_contents_of_the_node(chair_at(2.0));
    let moved = rendered();
    assert_eq!(moved.contents, chair_at(2.0));
    assert_ne!(moved.contents_held, Some(held));

    state.note_the_contents_of_the_node(None);
    assert_eq!(rendered(), GraphNodeComponentsOnTheWire::default());
}

#[test]
fn a_raise_renders_beside_a_running_state_until_process_runs_cleanly() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Running));
    let rendered = ProcessRaisingBecauseComponent(Arc::clone(&state));
    assert_eq!(the_rendering_of(&rendered), JsonValue::Null);

    state.note_that_process_raised(|| "process() failed: the first raise".to_string());
    state.note_that_process_raised(|| unreachable!("a raise is already held"));
    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!("process() failed: the first raise")
    );
    assert_eq!(state.current(), NodeState::Running);

    state.note_that_process_ran_cleanly();
    assert_eq!(the_rendering_of(&rendered), JsonValue::Null);

    state.note_why_process_is_raising(Some("process() raised KeyError: 'frame'".to_string()));
    assert_eq!(
        the_rendering_of(&rendered),
        serde_json::json!("process() raised KeyError: 'frame'")
    );
    state.note_why_process_is_raising(None);
    assert_eq!(the_rendering_of(&rendered), JsonValue::Null);
}

struct EveryStateChangeHeardOnOneTopic(std::sync::mpsc::Sender<(NodeRunId, NodeState, NodeState)>);

impl crate::core::pubsub::EventListener for EveryStateChangeHeardOnOneTopic {
    fn on_event(&mut self, event: &crate::core::pubsub::Event) -> crate::core::error::Result<()> {
        if let crate::core::pubsub::Event::OfALoadedProject {
            event:
                RuntimeEvent::NodeStateDidChange {
                    node_run_id,
                    old_state,
                    new_state,
                },
            ..
        } = event
        {
            let _ = self.0.send((node_run_id.clone(), *old_state, *new_state));
        }
        Ok(())
    }

    fn on_events_lost(&mut self, _lost_event_count: u64) -> crate::core::error::Result<()> {
        Ok(())
    }
}

/// Every write that changes a published state publishes it on its project's topic, in order,
/// and a write that leaves the state as it was, or one before publication starts, publishes
/// nothing.
///
/// Mental-revert: drop the publish from any one write path and its change is missing below.
#[test]
fn each_write_that_changes_a_published_state_is_published_on_its_projects_topic() {
    let project = LoadedProjectIdentity {
        runtime_id: "node-state-publication-test".to_string(),
        project_id: "main".to_string(),
        project_tag: crate::core::runtime::LoadedProjectTag::numbered_for_a_test(7),
    };
    let (heard, received) = std::sync::mpsc::channel();
    let listener: Arc<Mutex<dyn crate::core::pubsub::EventListener>> =
        Arc::new(Mutex::new(EveryStateChangeHeardOnOneTopic(heard)));
    crate::core::pubsub::PUBSUB
        .subscribe(
            &crate::core::pubsub::topics::loaded_project(&project),
            Arc::clone(&listener),
        )
        .expect("subscribe");
    let node_run_id = NodeRunId::from("camera");
    let state = ObservableNodeState::new(NodeState::Pending);
    state.transition_to(NodeState::Pending);
    state.publish_each_change_as_a_node_of(node_run_id.clone(), project);

    state.transition_to(NodeState::Idle);
    state.transition_to(NodeState::Idle);
    assert!(state.transition_to_only_from(NodeState::Idle, NodeState::Running));
    assert!(!state.transition_to_only_from(NodeState::Idle, NodeState::Stopped));
    state.transition_to_unless_already_failed(NodeState::Stopping);
    state.fail_as(NodeFailureCause::FailedItself, "the camera went away");
    state.transition_to_unless_already_failed(NodeState::Stopped);

    let every_change: Vec<_> = (0..4)
        .map(|_| {
            received
                .recv_timeout(UNREACHABLE_DEADLINE)
                .expect("a change was not published")
        })
        .collect();
    assert_eq!(
        every_change,
        vec![
            (node_run_id.clone(), NodeState::Pending, NodeState::Idle),
            (node_run_id.clone(), NodeState::Idle, NodeState::Running),
            (node_run_id.clone(), NodeState::Running, NodeState::Stopping),
            (node_run_id, NodeState::Stopping, NodeState::Error),
        ]
    );
    assert!(
        received.recv_timeout(Duration::from_millis(100)).is_err(),
        "a write that changed nothing was published"
    );
}

/// A node failed again soon after each make-anew waits twice as long each time, up to the
/// longest wait, so the runtime never retries it in a tight loop; each make-anew is counted, so a
/// retry planned before one can tell it is stale.
///
/// Mental-revert: a wait taken afresh on each failure retries a node whose cause stays every
/// second for good, and a count left unraised lets a stale retry make a newer failure anew.
#[test]
fn the_runtime_waits_twice_as_long_for_each_failure_soon_after_a_make_anew() {
    let state = ObservableNodeState::new(NodeState::Pending);
    let mut waits = Vec::new();
    for made_anew in 1..=7 {
        state.fail_as(
            NodeFailureCause::HelperProcessStoppedAnswering,
            "it stopped",
        );
        waits.push(
            state
                .take_the_wait_before_the_runtime_makes_it_anew()
                .as_secs(),
        );
        state.forget_its_failure_to_be_built_anew();
        assert_eq!(state.made_anew_so_far(), made_anew);
        assert_eq!(state.current(), NodeState::Pending);
        assert_eq!(state.failure_cause(), None);
    }
    assert_eq!(waits, vec![1, 2, 4, 8, 16, 30, 30]);
}

/// A node that ran a healthy run since it was last made anew waits the first wait again, and one
/// that never reached `Running` keeps doubling however long its setup took.
///
/// Mental-revert: a wait never reset keeps a node that failed once a day at thirty seconds, and
/// one reset on the time since the make-anew retries a setup that hangs a minute every second.
#[test]
fn only_a_healthy_run_since_the_last_make_anew_brings_the_wait_back_to_the_first() {
    let state = ObservableNodeState::new(NodeState::Pending);
    for _ in 0..3 {
        state.fail_as(
            NodeFailureCause::HelperProcessStoppedAnswering,
            "it stopped",
        );
        state.take_the_wait_before_the_runtime_makes_it_anew();
        state.forget_its_failure_to_be_built_anew();
    }
    state.fail_as(
        NodeFailureCause::HelperProcessStoppedAnswering,
        "it stopped",
    );
    assert_eq!(
        state.take_the_wait_before_the_runtime_makes_it_anew(),
        Duration::from_secs(8),
        "a node that never ran keeps doubling"
    );
    state.forget_its_failure_to_be_built_anew();

    state.transition_to(NodeState::Running);
    state.retries_by_the_runtime.lock().running_since = Instant::now()
        .checked_sub(CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF + Duration::from_secs(1));
    state.fail_as(
        NodeFailureCause::HelperProcessStoppedAnswering,
        "it stopped",
    );

    assert_eq!(
        state.take_the_wait_before_the_runtime_makes_it_anew(),
        Duration::from_secs(1)
    );
}

/// A failure recorded at a node's teardown keeps a failure the node already
/// has, rather than overwriting its cause and words.
#[test]
fn a_failure_unless_already_failed_keeps_the_failure_a_node_has() {
    let state = ObservableNodeState::new(NodeState::Running);
    state.fail_as(NodeFailureCause::SetupRefused, "no camera");
    assert!(!state.fail_as_unless_already_failed(
        NodeFailureCause::FailedItself,
        "its last batch of GPU work did not complete",
    ));
    let failure = state.failure().expect("the node keeps its failure");
    assert_eq!(failure.cause, NodeFailureCause::SetupRefused);
    assert_eq!(failure.words, "no camera");

    let stopping = ObservableNodeState::new(NodeState::Stopping);
    assert!(stopping.fail_as_unless_already_failed(
        NodeFailureCause::FailedItself,
        "its last batch of GPU work did not complete",
    ));
    assert_eq!(stopping.current(), NodeState::Error);
}

/// Fail-without-fix: keep the failure a node has whatever its teardown found,
/// and a node whose start failed on a lost GPU is made anew by an edit.
#[test]
fn a_lost_gpu_found_at_teardown_is_recorded_over_the_failure_a_node_has() {
    let state = ObservableNodeState::new(NodeState::Running);
    state.fail_as(NodeFailureCause::StartFailed, "start() failed");
    let lost = "the GPU `a GPU` is lost";
    assert!(state.fail_as_unless_already_failed(NodeFailureCause::TheGpuIsLost, lost));
    assert!(!state.fail_as_unless_already_failed(NodeFailureCause::TheGpuIsLost, "lost again"));
    let failure = state.failure().expect("the node is failed");
    assert_eq!(failure.cause, NodeFailureCause::TheGpuIsLost);
    assert_eq!(failure.words, lost);
}

/// A node failed for the lost GPU stays failed for it: its helper process dying of the same loss,
/// started again or made anew does not hide why it failed.
///
/// Fail-without-fix: let the death write over it, and the node reads as restarting.
#[test]
fn a_node_failed_for_the_lost_gpu_stays_failed_for_it() {
    let state = ObservableNodeState::new(NodeState::Running);
    state.fail_for_the_lost_gpu("the GPU `a GPU` is lost");
    state.transition_to(NodeState::Restarting);
    state.fail_as(
        NodeFailureCause::HelperProcessKeepsDying,
        "its helper process ended 5 times in a row",
    );
    state.forget_its_failure_to_be_built_anew();
    assert_eq!(state.current(), NodeState::Error);
    assert_eq!(
        state.failure_reason().as_deref(),
        Some("the GPU `a GPU` is lost")
    );
}

fn the_background_work_rendered_of(state: &StateComponent) -> JsonValue {
    let mut components = GraphNodeComponentsOnTheWire::default();
    state.render_onto(&mut components);
    serde_json::to_value(components.background_work).unwrap()
}

#[test]
fn background_work_renders_while_the_node_runs_and_what_it_left_unfinished_goes_with_the_run() {
    let report_two_pieces = |state: &ObservableNodeState| {
        state
            .note_the_background_work_of_the_node(|work| {
                work.report_under_way("fetch", Some(0.5))?;
                work.report_done("bake")
            })
            .unwrap();
    };
    for ends_as in [
        NodeState::Stopping,
        NodeState::Stopped,
        NodeState::Error,
        NodeState::Restarting,
    ] {
        let state = Arc::new(ObservableNodeState::new(NodeState::Running));
        let rendered = || the_background_work_rendered_of(&StateComponent(Arc::clone(&state)));
        assert_eq!(rendered(), serde_json::json!([]));

        report_two_pieces(&state);
        assert_eq!(
            rendered(),
            serde_json::json!([
                { "name": "fetch", "state": "under_way", "share_done": 0.5 },
                { "name": "bake", "state": "done" },
            ])
        );
        assert_eq!(state.current(), NodeState::Running);
        assert_eq!(state.why_the_node_is_not_ready(), None);

        if ends_as == NodeState::Error {
            state.fail_as(NodeFailureCause::FailedItself, "it raised");
        } else {
            state.transition_to(ends_as);
        }
        assert_eq!(state.current(), ends_as);
        let only_what_ended = serde_json::json!([{ "name": "bake", "state": "done" }]);
        assert_eq!(
            rendered(),
            only_what_ended,
            "work left under way still shows on a node that is {ends_as}"
        );
        report_two_pieces(&state);
        assert_eq!(
            rendered(),
            only_what_ended,
            "a report that arrives late shows work under way on a node that is {ends_as}"
        );
    }
}
