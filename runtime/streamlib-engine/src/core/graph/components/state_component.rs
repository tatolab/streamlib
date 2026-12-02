// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticKindOnTheWire, DiagnosticOnTheWire, DiagnosticPlaceOnTheWire,
    HelperProcessRestartsOnTheWire, NodeHealthOnTheWire,
};

use super::GraphRenders;
use super::computed_value_build_diagnostics::{
    BuildsOfItsComputedValues, the_diagnostics_of_the_builds_of,
};
use super::node_failure::{NodeFailure, NodeFailureCause};
use crate::core::child_process_restart_backoff::{
    CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF, DoublingWait,
};
use crate::core::error::{Error, PrivacyGatedCaptureDevice};
use crate::core::graph::NodeRunId;
use crate::core::json_schema::GraphNodeComponentsOnTheWire;
use crate::core::nodes::NodeState;
use crate::core::pubsub::{LoadedStreamIdentity, RuntimeEvent};

pub struct ObservableNodeState {
    current: Mutex<NodeState>,
    changed: Condvar,
    /// Why the node failed, while it stays failed.
    failure: Mutex<Option<NodeFailure>>,
    /// How many times the node failed since it was added, so a retry the runtime planned after
    /// one failure is dropped once the node was made anew or failed again since.
    failures_so_far: Mutex<u64>,
    /// The waits before the runtime makes the node anew after a failure whose cause lies outside
    /// the graph, and when it was last made anew.
    retries_by_the_runtime: Mutex<RetriesByTheRuntime>,
    helper_process_restarts: Mutex<HelperProcessRestartRecord>,
    process_raising_because: Mutex<Option<String>>,
    /// Why the node, running, is not ready, in its own words, while it says
    /// so; the runtime keeps its outputs flowing meanwhile.
    not_ready_because: Mutex<Option<String>>,
    /// How the builds of the computed values of the node's body stand, for a node written as one
    /// function whose body ran, here or in its helper; read whenever its health is, so it shows
    /// with no frame run.
    builds_of_its_computed_values: Mutex<Option<BuildsOfItsComputedValues>>,
    state_changes_published_as: Mutex<Option<NodeStateChangesPublishedOnItsStreamsTopic>>,
}

struct NodeStateChangesPublishedOnItsStreamsTopic {
    node_run_id: NodeRunId,
    stream: LoadedStreamIdentity,
}

/// The waits before the runtime makes a failed node anew: doubling with each failure, and back
/// to the first once the node ran a healthy run since it was last made anew.
#[derive(Debug, Default)]
struct RetriesByTheRuntime {
    wait: DoublingWait,
    made_anew_at: Option<Instant>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelperProcessRestartRecord {
    /// New helper processes started since the stream loaded.
    pub restart_count: u32,
    /// The last death's exit and the end of its standard error.
    pub last_exit_reason: Option<String>,
}

impl ObservableNodeState {
    pub fn new(initial: NodeState) -> Self {
        Self {
            current: Mutex::new(initial),
            changed: Condvar::new(),
            failure: Mutex::new(None),
            failures_so_far: Mutex::new(0),
            retries_by_the_runtime: Mutex::new(RetriesByTheRuntime::default()),
            helper_process_restarts: Mutex::new(HelperProcessRestartRecord::default()),
            process_raising_because: Mutex::new(None),
            not_ready_because: Mutex::new(None),
            builds_of_its_computed_values: Mutex::new(None),
            state_changes_published_as: Mutex::new(None),
        }
    }

    pub fn publish_each_change_as_a_node_of(
        &self,
        node_run_id: NodeRunId,
        stream: LoadedStreamIdentity,
    ) {
        *self.state_changes_published_as.lock() =
            Some(NodeStateChangesPublishedOnItsStreamsTopic {
                node_run_id,
                stream,
            });
    }

    /// Write `new_state` over `current`, which the caller holds locked, wake every waiter, and
    /// publish the change under that lock so the changes publish in the order they were made.
    fn write_the_state_and_publish_the_change(
        &self,
        current: &mut NodeState,
        new_state: NodeState,
    ) {
        let old_state = std::mem::replace(current, new_state);
        if !new_state.holds_a_not_ready_report() {
            *self.not_ready_because.lock() = None;
        }
        self.changed.notify_all();
        if old_state == new_state {
            return;
        }
        if let Some(published_as) = &*self.state_changes_published_as.lock() {
            published_as
                .stream
                .publish_on_this_streams_topic(RuntimeEvent::NodeStateDidChange {
                    node_run_id: published_as.node_run_id.clone(),
                    old_state,
                    new_state,
                });
        }
    }

    pub fn current(&self) -> NodeState {
        *self.current.lock()
    }

    /// Move the node to `state`, any state but `Error`: a node fails only through
    /// [`Self::fail_as`] or [`Self::fail_with_the_setup_refusal`], which name its cause, so a
    /// move to `Error` is refused and the node stays as it was.
    pub fn transition_to(&self, state: NodeState) {
        if refuse_a_failure_without_its_cause(state) {
            return;
        }
        self.write_the_state_and_publish_the_change(&mut self.current.lock(), state);
    }

    /// Fail the node for `cause`, in the runtime's `words`; a node that fails again keeps the
    /// newest cause and words.
    pub fn fail_as(&self, cause: NodeFailureCause, words: impl Into<String>) {
        let mut current = self.current.lock();
        *self.failure.lock() = Some(NodeFailure {
            cause,
            words: words.into(),
        });
        *self.failures_so_far.lock() += 1;
        self.write_the_state_and_publish_the_change(&mut current, NodeState::Error);
    }

    /// Forget why the node failed, if it did, and hold it `Pending`, for a compile that builds it
    /// anew in place.
    pub fn forget_its_failure_to_be_built_anew(&self) {
        let mut current = self.current.lock();
        if self.failure.lock().take().is_some() {
            self.retries_by_the_runtime.lock().made_anew_at = Some(Instant::now());
        }
        self.write_the_state_and_publish_the_change(&mut current, NodeState::Pending);
    }

    /// How many times the node failed since it was added.
    pub fn failures_so_far(&self) -> u64 {
        *self.failures_so_far.lock()
    }

    /// The wait before the runtime makes the node anew after the failure it has now: the first
    /// wait once it ran for a healthy run since it was last made anew, or never was, and twice the
    /// last one otherwise, up to the longest wait.
    pub fn take_the_wait_before_the_runtime_makes_it_anew(&self) -> Duration {
        let mut retries = self.retries_by_the_runtime.lock();
        let ran_a_healthy_run = retries.made_anew_at.is_none_or(|made_anew_at| {
            made_anew_at.elapsed() >= CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF
        });
        if ran_a_healthy_run {
            retries.wait = DoublingWait::new();
        }
        retries.wait.take()
    }

    /// Fail the node as a placeholder, its type not described by its project's node
    /// code, for `reason`.
    pub fn hold_as_a_placeholder(&self, reason: impl Into<String>) {
        self.fail_as(NodeFailureCause::TypeNotDescribed, reason);
    }

    /// Read how the builds of the computed values its body declared stand from `builds`, in
    /// place of the body that ran before.
    pub(crate) fn read_the_builds_of_its_computed_values_from(
        &self,
        builds: BuildsOfItsComputedValues,
    ) {
        *self.builds_of_its_computed_values.lock() = Some(builds);
    }

    /// The node's health, read from its state and why, and each diagnostic behind it, placed
    /// at `place`: failed while its state is `Error`, as a placeholder or for its failure;
    /// otherwise raising while its `process()` keeps raising or a build of a computed value
    /// failed, and not ready while it says so or a computed value has no first value yet.
    pub fn the_health_of_the_node(
        &self,
        place: &DiagnosticPlaceOnTheWire,
    ) -> (NodeHealthOnTheWire, Vec<DiagnosticOnTheWire>) {
        let diagnostic = |kind, words: String| DiagnosticOnTheWire::of(kind, place.clone(), words);
        // The reasons are read before the state: a failure clears them as it moves the node to
        // `Error`, so a failure landing between the reads is seen as `Error`, never as healthy.
        let raising = self
            .why_process_is_raising()
            .map(|words| diagnostic(DiagnosticKindOnTheWire::NodeRaising, words));
        let not_ready = self
            .why_the_node_is_not_ready()
            .map(|words| diagnostic(DiagnosticKindOnTheWire::NodeNotReady, words));
        if self.current() == NodeState::Error {
            let diagnostics = self
                .failure()
                .map(|failure| diagnostic(failure.cause.on_the_wire(), failure.words))
                .into_iter()
                .collect();
            return (NodeHealthOnTheWire::Failed, diagnostics);
        }
        // Read only while the node may report itself not ready, as its own report is: a node
        // stopping keeps its scope until its teardown, and reports neither.
        let builds = self
            .builds_of_its_computed_values
            .lock()
            .clone()
            .filter(|_| self.current().holds_a_not_ready_report());
        let (builds_failed, builds_pending): (Vec<_>, Vec<_>) = the_diagnostics_of_the_builds_of(
            &builds
                .map(|builds| builds.of_each_computed_value())
                .unwrap_or_default(),
        )
        .into_iter()
        .partition(|(health, _)| *health == NodeHealthOnTheWire::Raising);
        let [builds_failed, builds_pending] = [builds_failed, builds_pending].map(|builds| {
            builds
                .into_iter()
                .map(|(_, (kind, words))| diagnostic(kind, words))
                .collect::<Vec<_>>()
        });
        let health = if raising.is_some() || !builds_failed.is_empty() {
            NodeHealthOnTheWire::Raising
        } else if not_ready.is_some() || !builds_pending.is_empty() {
            NodeHealthOnTheWire::NotReady
        } else {
            NodeHealthOnTheWire::Healthy
        };
        let diagnostics = raising
            .into_iter()
            .chain(builds_failed)
            .chain(not_ready)
            .chain(builds_pending)
            .collect();
        (health, diagnostics)
    }

    /// Fail the node for `setup_refusal`, its `setup()`'s error.
    pub fn fail_with_the_setup_refusal(&self, setup_refusal: &Error) {
        self.fail_as(
            NodeFailureCause::of_the_setup_refusal(setup_refusal),
            format!("setup failed: {setup_refusal}"),
        );
    }

    /// Why the node failed, while it stays failed.
    pub fn failure(&self) -> Option<NodeFailure> {
        self.failure.lock().clone()
    }

    /// The runtime's words for why the node failed, while it stays failed.
    pub fn failure_reason(&self) -> Option<String> {
        self.failure
            .lock()
            .as_ref()
            .map(|failure| failure.words.clone())
    }

    /// The capture device whose access was never asked for, when that is why the node failed.
    pub fn capture_device_access_never_asked_for(&self) -> Option<PrivacyGatedCaptureDevice> {
        match self.failure()?.cause {
            NodeFailureCause::CaptureDeviceAccessNeverAskedFor(device) => Some(device),
            _ => None,
        }
    }

    pub fn note_a_helper_process_death(&self, exit_reason: String) {
        self.helper_process_restarts.lock().last_exit_reason = Some(exit_reason);
    }

    /// Note that a new helper process was started in place of one that died.
    pub fn note_a_helper_process_restart(&self) {
        self.helper_process_restarts.lock().restart_count += 1;
    }

    /// How often the helper process was restarted, and why it last died.
    pub fn helper_process_restart_record(&self) -> HelperProcessRestartRecord {
        self.helper_process_restarts.lock().clone()
    }

    pub fn note_why_process_is_raising(&self, raising_because: Option<String>) {
        *self.process_raising_because.lock() = raising_because;
    }

    /// Note that `process()` raised, keeping the words of the first raise of a
    /// run of them; `describe_the_raise` is called only when no raise is held.
    pub fn note_that_process_raised(&self, describe_the_raise: impl FnOnce() -> String) {
        let mut process_raising_because = self.process_raising_because.lock();
        if process_raising_because.is_none() {
            *process_raising_because = Some(describe_the_raise());
        }
    }

    /// Note that `process()` ran cleanly, ending a run of raises.
    pub fn note_that_process_ran_cleanly(&self) {
        let mut process_raising_because = self.process_raising_because.lock();
        if process_raising_because.is_some() {
            *process_raising_because = None;
        }
    }

    /// What `process()` raised, while it has not run cleanly since.
    pub fn why_process_is_raising(&self) -> Option<String> {
        self.process_raising_because.lock().clone()
    }

    pub fn note_why_the_node_is_not_ready(&self, not_ready_because: Option<String>) {
        let current = self.current.lock();
        let mut held = self.not_ready_because.lock();
        *held = if current.holds_a_not_ready_report() {
            not_ready_because
        } else {
            None
        };
    }

    /// Why the node, running, is not ready, while it says so.
    pub fn why_the_node_is_not_ready(&self) -> Option<String> {
        self.not_ready_because.lock().clone()
    }

    pub fn transition_to_unless_already_failed(&self, state: NodeState) {
        if refuse_a_failure_without_its_cause(state) {
            return;
        }
        let mut current = self.current.lock();
        if *current == NodeState::Error {
            return;
        }
        self.write_the_state_and_publish_the_change(&mut current, state);
    }

    /// Move the node to `state` only while it reads `only_from`, answering whether it moved; a
    /// move to `Error` is refused as [`Self::transition_to`] refuses it.
    pub fn transition_to_only_from(&self, only_from: NodeState, state: NodeState) -> bool {
        if refuse_a_failure_without_its_cause(state) {
            return false;
        }
        let mut current = self.current.lock();
        if *current != only_from {
            return false;
        }
        self.write_the_state_and_publish_the_change(&mut current, state);
        true
    }

    pub fn wait_until_setup_resolved(&self, deadline: Instant) -> NodeState {
        let mut current = self.current.lock();
        while current.is_before_setup_completed() || *current == NodeState::Restarting {
            if self.changed.wait_until(&mut current, deadline).timed_out() {
                break;
            }
        }
        *current
    }
}

/// Whether a move to `state` is refused: `Error` is, since a node fails only with its cause.
fn refuse_a_failure_without_its_cause(state: NodeState) -> bool {
    if state != NodeState::Error {
        return false;
    }
    tracing::error!(
        "a move to `Error` without its cause is refused; a node fails through `fail_as`"
    );
    true
}

pub struct StateComponent(Arc<ObservableNodeState>);

impl StateComponent {
    pub fn new(initial: NodeState) -> Self {
        Self(Arc::new(ObservableNodeState::new(initial)))
    }

    pub fn current(&self) -> NodeState {
        self.0.current()
    }

    pub fn transition_to(&self, state: NodeState) {
        self.0.transition_to(state);
    }

    /// [`ObservableNodeState::fail_as`].
    pub fn fail_as(&self, cause: NodeFailureCause, words: impl Into<String>) {
        self.0.fail_as(cause, words);
    }

    /// [`ObservableNodeState::hold_as_a_placeholder`].
    pub fn hold_as_a_placeholder(&self, reason: impl Into<String>) {
        self.0.hold_as_a_placeholder(reason);
    }

    pub fn forget_its_failure_to_be_built_anew(&self) {
        self.0.forget_its_failure_to_be_built_anew();
    }

    /// [`ObservableNodeState::the_health_of_the_node`].
    pub fn the_health_of_the_node(
        &self,
        place: &DiagnosticPlaceOnTheWire,
    ) -> (NodeHealthOnTheWire, Vec<DiagnosticOnTheWire>) {
        self.0.the_health_of_the_node(place)
    }

    pub fn transition_to_only_from(&self, only_from: NodeState, state: NodeState) -> bool {
        self.0.transition_to_only_from(only_from, state)
    }

    pub fn publish_each_change_as_a_node_of(
        &self,
        node_run_id: NodeRunId,
        stream: LoadedStreamIdentity,
    ) {
        self.0.publish_each_change_as_a_node_of(node_run_id, stream);
    }

    pub fn clone_inner(&self) -> Arc<ObservableNodeState> {
        Arc::clone(&self.0)
    }
}

pub struct HelperProcessRestartsComponent(pub Arc<ObservableNodeState>);

impl GraphRenders<GraphNodeComponentsOnTheWire> for HelperProcessRestartsComponent {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        let record = self.0.helper_process_restart_record();
        components.helper_process_restarts = Some(HelperProcessRestartsOnTheWire {
            restart_count: record.restart_count,
            last_exit_reason: record.last_exit_reason,
        });
    }
}

pub struct NodeFailureReasonComponent(pub Arc<ObservableNodeState>);

impl GraphRenders<GraphNodeComponentsOnTheWire> for NodeFailureReasonComponent {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        components.failed_because = (self.0.current() == NodeState::Error)
            .then(|| self.0.failure_reason())
            .flatten();
    }
}

pub struct ProcessRaisingBecauseComponent(pub Arc<ObservableNodeState>);

impl GraphRenders<GraphNodeComponentsOnTheWire> for ProcessRaisingBecauseComponent {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        components.process_raising_because = self.0.why_process_is_raising();
    }
}

/// Why a running node is not ready, rendered beside its state as
/// `not_ready_because`: the node's own words while it says so, else null.
pub struct NodeNotReadyBecauseComponent(pub Arc<ObservableNodeState>);

impl GraphRenders<GraphNodeComponentsOnTheWire> for NodeNotReadyBecauseComponent {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        components.not_ready_because = self.0.why_the_node_is_not_ready();
    }
}

impl GraphRenders<GraphNodeComponentsOnTheWire> for StateComponent {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        components.state = Some(self.current().into());
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::Value as JsonValue;

    use super::*;

    /// What `graph` renders of `component` under its key, null when it renders none: the one key
    /// its rendering changes from that of a node keeping nothing.
    fn the_rendering_of(component: &impl GraphRenders<GraphNodeComponentsOnTheWire>) -> JsonValue {
        let keeping_nothing =
            serde_json::to_value(GraphNodeComponentsOnTheWire::default()).unwrap();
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

        state.transition_to(NodeState::Paused);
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
        waiting_for_the_camera.fail_with_the_setup_refusal(
            &Error::CaptureDeviceAccessNeverAskedFor {
                device: PrivacyGatedCaptureDevice::Camera,
                refusal: "Camera access has not been asked for yet".to_owned(),
            },
        );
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
        let place = DiagnosticPlaceOnTheWire::Stream;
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
    /// runtime gave, and none as the catch-all `node_failed`.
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
        };
        let mut kinds_read = std::collections::HashSet::new();
        for cause in NodeFailureCause::EVERY {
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
            assert_ne!(
                cause.on_the_wire(),
                DiagnosticKindOnTheWire::NodeFailed,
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
        assert!(running.transition_to_only_from(NodeState::Running, NodeState::Paused));
        assert_eq!(running.current(), NodeState::Paused);

        for kept in [NodeState::Idle, NodeState::Error, NodeState::Stopping] {
            let state = ObservableNodeState::new(kept);
            assert!(!state.transition_to_only_from(NodeState::Running, NodeState::Paused));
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

    struct EveryStateChangeHeardOnOneTopic(
        std::sync::mpsc::Sender<(NodeRunId, NodeState, NodeState)>,
    );

    impl crate::core::pubsub::EventListener for EveryStateChangeHeardOnOneTopic {
        fn on_event(
            &mut self,
            event: &crate::core::pubsub::Event,
        ) -> crate::core::error::Result<()> {
            if let crate::core::pubsub::Event::OfALoadedStream {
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

    /// Every write that changes a published state publishes it on its stream's topic, in order,
    /// and a write that leaves the state as it was, or one before publication starts, publishes
    /// nothing.
    ///
    /// Mental-revert: drop the publish from any one write path and its change is missing below.
    #[test]
    fn each_write_that_changes_a_published_state_is_published_on_its_streams_topic() {
        let stream = LoadedStreamIdentity {
            runtime_id: "node-state-publication-test".to_string(),
            stream_id: "main".to_string(),
            stream_tag: crate::core::runtime::LoadedStreamTag::numbered_for_a_test(7),
        };
        let (heard, received) = std::sync::mpsc::channel();
        let listener: Arc<Mutex<dyn crate::core::pubsub::EventListener>> =
            Arc::new(Mutex::new(EveryStateChangeHeardOnOneTopic(heard)));
        crate::core::pubsub::PUBSUB
            .subscribe(
                &crate::core::pubsub::topics::loaded_stream(&stream),
                Arc::clone(&listener),
            )
            .expect("subscribe");
        let node_run_id = NodeRunId::from("camera");
        let state = ObservableNodeState::new(NodeState::Pending);
        state.transition_to(NodeState::Pending);
        state.publish_each_change_as_a_node_of(node_run_id.clone(), stream);

        state.transition_to(NodeState::Idle);
        state.transition_to(NodeState::Idle);
        assert!(state.transition_to_only_from(NodeState::Idle, NodeState::Running));
        assert!(!state.transition_to_only_from(NodeState::Idle, NodeState::Stopped));
        state.transition_to_unless_already_failed(NodeState::Paused);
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
                (node_run_id.clone(), NodeState::Running, NodeState::Paused),
                (node_run_id, NodeState::Paused, NodeState::Error),
            ]
        );
        assert!(
            received.recv_timeout(Duration::from_millis(100)).is_err(),
            "a write that changed nothing was published"
        );
    }
}
