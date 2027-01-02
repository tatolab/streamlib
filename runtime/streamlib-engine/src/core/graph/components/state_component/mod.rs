// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    BackgroundWorkOfOneNode, DiagnosticKindOnTheWire, DiagnosticOnTheWire,
    DiagnosticPlaceOnTheWire, HelperProcessRestartsOnTheWire, NodeBackgroundWorkOnTheWire,
    NodeContentsHeldOnTheWire, NodeContentsRowOnTheWire, NodeHealthOnTheWire,
};

use super::GraphRenders;
use super::computed_value_build_diagnostics::{
    BuildsOfItsComputedValues, FirstBuildsOfItsComputedValues, the_diagnostics_of_the_builds_of,
};
use super::node_failure::{NodeFailure, NodeFailureCause};
use super::whether_a_node_works_on_the_gpu::WhetherANodeWorksOnTheGpu;
use crate::core::child_process_restart_backoff::{
    CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF, DoublingWait,
};
use crate::core::error::{Error, PrivacyGatedCaptureDevice};
use crate::core::graph::NodeRunId;
use crate::core::json_schema::GraphNodeComponentsOnTheWire;
use crate::core::nodes::NodeState;
use crate::core::pubsub::{LoadedProjectIdentity, RuntimeEvent};

/// What a node holds inside it, one row each, cloned cheaply each time the node's lifecycle
/// loop takes its helper's report.
pub type NodeContents = Arc<[NodeContentsRowOnTheWire]>;

/// What a node holds inside it, and the report it is of.
#[derive(Debug, Clone)]
pub struct NodeContentsOfOneReport {
    /// The rows reported.
    pub rows: NodeContents,
    /// Names this report: no other report of any node is given the same.
    pub revision: Arc<str>,
}

pub struct ObservableNodeState {
    current: Mutex<NodeState>,
    changed: Condvar,
    /// Why the node failed, while it stays failed.
    failure: Mutex<Option<NodeFailure>>,
    /// How many times the node was made anew in place since it was added, so a retry the
    /// runtime planned after a failure is dropped once the node was made anew since; a node
    /// failed again while still failed keeps its retry.
    made_anew_so_far: AtomicU64,
    /// The waits before the runtime makes the node anew after a failure whose cause lies outside
    /// the graph, and since when it has run.
    retries_by_the_runtime: Mutex<RetriesByTheRuntime>,
    /// Whether the node sets up beside one leaving in the same edit, which may still hold what
    /// its setup takes, until the retry this earns it is taken.
    sets_up_beside_a_node_leaving: AtomicBool,
    helper_process_restarts: Mutex<HelperProcessRestartRecord>,
    process_raising_because: Mutex<Option<String>>,
    /// Why the node, running, is not ready, in its own words, while it says
    /// so; the runtime keeps its outputs flowing meanwhile.
    not_ready_because: Mutex<Option<String>>,
    /// What the node holds inside it, as it last reported, such as a scene's prims; kept
    /// while the node lives, so a client reads it while the node is not ready too.
    contents: Mutex<Option<NodeContentsOfOneReport>>,
    /// The work the node does in the background, as it last reported; what it left unfinished
    /// is forgotten once it stops, fails or restarts.
    background_work: Mutex<BackgroundWorkOfOneNode>,
    /// How the builds of the computed values of the node's body stand, for a node written as one
    /// function whose body ran, here or in its helper; read whenever its health is, so it shows
    /// with no frame run.
    builds_of_its_computed_values: Mutex<Option<BuildsOfItsComputedValues>>,
    state_changes_published_as: Mutex<Option<NodeStateChangesPublishedOnItsProjectsTopic>>,
    works_on_the_gpu: WhetherANodeWorksOnTheGpu,
}

struct NodeStateChangesPublishedOnItsProjectsTopic {
    node_run_id: NodeRunId,
    project: LoadedProjectIdentity,
}

/// The waits before the runtime makes a failed node anew: doubling with each failure, and back
/// to the first once the node ran a healthy run since it was last made anew.
#[derive(Debug, Default)]
struct RetriesByTheRuntime {
    wait: DoublingWait,
    /// Whether the node was ever made anew in place.
    made_anew: bool,
    /// Since when the node has run, once it reached `Running` after it was last made anew.
    running_since: Option<Instant>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HelperProcessRestartRecord {
    /// New helper processes started since the project loaded.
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
            made_anew_so_far: AtomicU64::new(0),
            retries_by_the_runtime: Mutex::new(RetriesByTheRuntime::default()),
            sets_up_beside_a_node_leaving: AtomicBool::new(false),
            helper_process_restarts: Mutex::new(HelperProcessRestartRecord::default()),
            process_raising_because: Mutex::new(None),
            not_ready_because: Mutex::new(None),
            contents: Mutex::new(None),
            background_work: Mutex::new(BackgroundWorkOfOneNode::default()),
            builds_of_its_computed_values: Mutex::new(None),
            state_changes_published_as: Mutex::new(None),
            works_on_the_gpu: WhetherANodeWorksOnTheGpu::default(),
        }
    }

    pub fn publish_each_change_as_a_node_of(
        &self,
        node_run_id: NodeRunId,
        project: LoadedProjectIdentity,
    ) {
        *self.state_changes_published_as.lock() =
            Some(NodeStateChangesPublishedOnItsProjectsTopic {
                node_run_id,
                project,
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
            self.background_work.lock().forget_the_work_under_way();
        }
        self.changed.notify_all();
        if old_state == new_state {
            return;
        }
        if new_state == NodeState::Running {
            self.retries_by_the_runtime
                .lock()
                .running_since
                .get_or_insert_with(Instant::now);
        }
        if let Some(published_as) = &*self.state_changes_published_as.lock() {
            published_as
                .project
                .publish_on_this_projects_topic(RuntimeEvent::NodeStateDidChange {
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
        let mut current = self.current.lock();
        if self.is_failed_for_the_lost_gpu() {
            return;
        }
        self.write_the_state_and_publish_the_change(&mut current, state);
    }

    /// Fail the node for `cause`, in the runtime's `words`; a node that fails again keeps the
    /// newest cause and words, unless it failed for the lost GPU.
    pub fn fail_as(&self, cause: NodeFailureCause, words: impl Into<String>) {
        self.fail_holding_its_state(&mut self.current.lock(), cause, words.into());
    }

    /// Fail the node for `cause`, in the runtime's `words`, unless it has already failed; whether
    /// it did. Decided and written under the one lock, so a failure recorded meanwhile is kept, but
    /// for the lost GPU, which is recorded over any other.
    pub fn fail_as_unless_already_failed(
        &self,
        cause: NodeFailureCause,
        words: impl Into<String>,
    ) -> bool {
        let mut current = self.current.lock();
        let its_failure_is_kept =
            cause != NodeFailureCause::TheGpuIsLost || self.is_failed_for_the_lost_gpu();
        if *current == NodeState::Error && its_failure_is_kept {
            return false;
        }
        self.fail_holding_its_state(&mut current, cause, words.into());
        true
    }

    /// Fail the node for `cause`, in the runtime's `words`, only while it is `Running`; whether
    /// it did. A node still setting up, stopping or already failed is left as it is.
    #[must_use]
    pub(crate) fn fail_as_while_running(
        &self,
        cause: NodeFailureCause,
        words: impl Into<String>,
    ) -> bool {
        let mut current = self.current.lock();
        if *current != NodeState::Running {
            return false;
        }
        self.fail_holding_its_state(&mut current, cause, words.into());
        true
    }

    /// Fail the node in `words` for the lost GPU, unless it has already failed: this fails every
    /// node of a project that uses the GPU, and one failed before it may have failed for another
    /// reason, which it keeps. It stays failed for it while the project ends, whatever becomes of
    /// its helper process.
    pub(crate) fn fail_for_the_lost_gpu(&self, words: &str) {
        let mut current = self.current.lock();
        if *current == NodeState::Error {
            return;
        }
        self.fail_holding_its_state(
            &mut current,
            NodeFailureCause::TheGpuIsLost,
            words.to_string(),
        );
    }

    /// Whether the node is failed for the lost GPU, which nothing after it undoes or explains
    /// better; read holding `current`.
    fn is_failed_for_the_lost_gpu(&self) -> bool {
        self.failure_cause() == Some(NodeFailureCause::TheGpuIsLost)
    }

    pub(crate) fn whether_it_works_on_the_gpu(&self) -> &WhetherANodeWorksOnTheGpu {
        &self.works_on_the_gpu
    }

    /// Record why the node failed and move `current`, its state held, to `Error`.
    fn fail_holding_its_state(
        &self,
        current: &mut NodeState,
        cause: NodeFailureCause,
        words: String,
    ) {
        if self.is_failed_for_the_lost_gpu() {
            return;
        }
        *self.failure.lock() = Some(NodeFailure { cause, words });
        self.write_the_state_and_publish_the_change(current, NodeState::Error);
    }

    /// Forget why the node failed, if it did, and hold it `Pending`, for a compile that builds it
    /// anew in place.
    pub fn forget_its_failure_to_be_built_anew(&self) {
        let mut current = self.current.lock();
        if self.is_failed_for_the_lost_gpu() {
            return;
        }
        if self.failure.lock().take().is_some() {
            let mut retries = self.retries_by_the_runtime.lock();
            retries.made_anew = true;
            retries.running_since = None;
            self.made_anew_so_far.fetch_add(1, Ordering::Relaxed);
        }
        self.write_the_state_and_publish_the_change(&mut current, NodeState::Pending);
    }

    /// How many times the node was made anew in place since it was added.
    pub fn made_anew_so_far(&self) -> u64 {
        self.made_anew_so_far.load(Ordering::Relaxed)
    }

    /// The wait before the runtime makes the node anew after the failure it has now: the first
    /// wait once it ran for a healthy run since it was last made anew, or never was, and twice the
    /// last one otherwise, up to the longest wait.
    pub fn take_the_wait_before_the_runtime_makes_it_anew(&self) -> Duration {
        let mut retries = self.retries_by_the_runtime.lock();
        let ran_a_healthy_run = !retries.made_anew
            || retries.running_since.is_some_and(|running_since| {
                running_since.elapsed() >= CHILD_PROCESS_RUN_THAT_RESETS_THE_RESTART_BACKOFF
            });
        if ran_a_healthy_run {
            retries.wait = DoublingWait::new();
        }
        retries.wait.take()
    }

    /// Note that the node sets up while a node the same edit removes still stops.
    pub(crate) fn note_that_it_sets_up_beside_a_node_leaving(&self) {
        self.sets_up_beside_a_node_leaving
            .store(true, Ordering::Relaxed);
    }

    /// Whether the node, failed as it set up or started beside a node leaving, is owed one retry
    /// once that one left, which may have held its device, its port or its file; answered once.
    pub(crate) fn take_the_retry_a_node_leaving_beside_it_earns(&self) -> bool {
        matches!(
            self.failure_cause(),
            Some(
                NodeFailureCause::SetupRefused
                    | NodeFailureCause::StartFailed
                    | NodeFailureCause::DeviceRefused(_)
            )
        ) && self
            .sets_up_beside_a_node_leaving
            .swap(false, Ordering::Relaxed)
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

    /// How the first builds of the computed values its body declared stand; every one landed
    /// for a node whose builds were never read, which has none to wait for.
    pub(crate) fn first_builds_of_its_computed_values(&self) -> FirstBuildsOfItsComputedValues {
        let builds = self.builds_of_its_computed_values.lock().clone();
        FirstBuildsOfItsComputedValues::of(
            &builds
                .map(|builds| builds.of_each_computed_value())
                .unwrap_or_default(),
        )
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

    /// What failed the node, while it stays failed.
    pub fn failure_cause(&self) -> Option<NodeFailureCause> {
        self.failure.lock().as_ref().map(|failure| failure.cause)
    }

    /// Whether the node is failed for a cause a change of an input or a link of it, or a reload
    /// keeping it, makes anew in place.
    pub fn is_failed_for_a_cause_an_edit_makes_anew(&self) -> bool {
        self.current() == NodeState::Error
            && self
                .failure_cause()
                .is_some_and(NodeFailureCause::is_made_anew_by_an_edit)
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

    /// Keep what `report` makes of the work the node does in the background. A node that stopped,
    /// failed or restarts has none under way, whatever it still reports.
    pub fn note_the_background_work_of_the_node<Refusal>(
        &self,
        report: impl FnOnce(&mut BackgroundWorkOfOneNode) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        let current = self.current.lock();
        let mut background_work = self.background_work.lock();
        let reported = report(&mut background_work);
        if !current.holds_a_not_ready_report() {
            background_work.forget_the_work_under_way();
        }
        reported
    }

    /// Keep the work the node does in the background as its helper last reported it, in place of
    /// what was kept before.
    pub fn keep_the_background_work_its_helper_reports(&self, reported: BackgroundWorkOfOneNode) {
        let Ok(()) = self.note_the_background_work_of_the_node(|background_work| {
            *background_work = reported;
            Ok::<_, std::convert::Infallible>(())
        });
    }

    /// The node's state and the work it does in the background, as it last reported it, read
    /// together: a node read failed is never read with work it left under way.
    pub fn state_and_background_work_of_the_node(
        &self,
    ) -> (NodeState, Vec<NodeBackgroundWorkOnTheWire>) {
        let current = self.current.lock();
        (*current, self.background_work.lock().pieces().to_vec())
    }

    /// Keep what the node holds inside it as it reports it, or forget it for `None`. The same
    /// rows handed on again stay the report they were.
    pub fn note_the_contents_of_the_node(&self, contents: Option<NodeContents>) {
        let mut kept = self.contents.lock();
        let Some(rows) = contents else {
            *kept = None;
            return;
        };
        if kept
            .as_ref()
            .is_some_and(|kept| Arc::ptr_eq(&kept.rows, &rows) || kept.rows == rows)
        {
            return;
        }
        *kept = Some(NodeContentsOfOneReport {
            rows,
            revision: cuid2::create_id().into(),
        });
    }

    /// What the node holds inside it, as it last reported.
    pub fn contents_of_the_node(&self) -> Option<NodeContentsOfOneReport> {
        self.contents.lock().clone()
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
        if *current != only_from || self.is_failed_for_the_lost_gpu() {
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
        project: LoadedProjectIdentity,
    ) {
        self.0
            .publish_each_change_as_a_node_of(node_run_id, project);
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

/// What a node holds inside it, rendered as `contents`, its rows as it last reported them, and
/// as `contents_held`, how many they are and the report they are of.
pub struct NodeContentsComponent(pub Arc<ObservableNodeState>);

impl GraphRenders<GraphNodeComponentsOnTheWire> for NodeContentsComponent {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        let Some(NodeContentsOfOneReport { rows, revision }) = self.0.contents_of_the_node() else {
            return;
        };
        components.contents_held = Some(NodeContentsHeldOnTheWire {
            rows: rows.len() as u64,
            revision: revision.to_string(),
        });
        components.contents = Some(rows);
    }
}

/// The state, and the work the node does in the background as it last reported it, rendered as
/// `state` and `background_work`.
impl GraphRenders<GraphNodeComponentsOnTheWire> for StateComponent {
    fn render_onto(&self, components: &mut GraphNodeComponentsOnTheWire) {
        let (state, background_work) = self.0.state_and_background_work_of_the_node();
        components.state = Some(state.into());
        components.background_work = background_work;
    }
}

#[cfg(test)]
mod tests;
