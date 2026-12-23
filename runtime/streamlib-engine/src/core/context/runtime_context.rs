// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::ffi::c_void;
use std::marker::PhantomData;
use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    BackgroundWorkOfOneNode, BackgroundWorkReportRefused, NodeContentsRowOnTheWire,
};
use streamlib_runtime_client_contract::streamlib_runtime_directory::StreamlibRuntimeDirectory;

use super::{
    GpuContext, GpuContextFullAccess, GpuContextLimitedAccess,
    OneOffAcquisitionsCountedForOneNativeNode, ProjectClock, SharedAudioClock,
};
use crate::core::graph::{BuildsOfItsComputedValues, NodeRunId};
use crate::core::logging::ProjectLogRouteEntry;
use crate::core::pubsub::LoadedProjectIdentity;
use crate::core::runtime::{
    LoadedProjectTag, RuntimeOperations, RuntimeUniqueId, ShutdownEscalationOfOneProject,
    TeardownProgressNoteOfOneProject,
};
use crate::iceoryx2::Iceoryx2Node;

/// The loaded comp a [`RuntimeContext`] serves: its identity, its project
/// directory, its own shutdown escalation, its teardown's progress note and
/// its log route.
#[derive(Debug)]
pub(crate) struct LoadedProjectARuntimeContextBelongsTo {
    /// The runtime id, project id and tag the project's events carry.
    pub(crate) identity: LoadedProjectIdentity,
    /// The directory the project's project lives in.
    pub(crate) project_directory: Arc<std::path::Path>,
    /// How far the project's own shutdown has gone.
    pub(crate) shutdown_escalation: ShutdownEscalationOfOneProject,
    /// What the project's teardown is waiting on, read by its watchdog.
    pub(crate) teardown_progress_note: TeardownProgressNoteOfOneProject,
    /// Where the records the project's threads emit go.
    pub(crate) log_route: Arc<ProjectLogRouteEntry>,
    /// Whether the project's capture devices may ask the user for access
    /// nobody has answered yet.
    pub(crate) capture_device_access_prompting: super::CaptureDeviceAccessPrompting,
    /// The state of each of the project's stateful function nodes, carried
    /// across its helpers and its loads.
    pub(crate) function_node_states:
        Arc<crate::core::runtime::FunctionNodeStatesCarriedForOneProject>,
    /// The project store of every project this runtime opened, the comp's own among them.
    pub(crate) project_stores: Arc<super::ProjectStoresOpenInThisRuntime>,
}

/// One node's keys of its comp's project store, opened each time they are used.
#[derive(Clone, Debug)]
pub(crate) struct StoreOfOneNodeOpenedOnFirstUse {
    pub(crate) project_stores: Arc<super::ProjectStoresOpenInThisRuntime>,
    pub(crate) project_directory: Arc<std::path::Path>,
    pub(crate) node_uuid: Option<uuid::Uuid>,
}

impl StoreOfOneNodeOpenedOnFirstUse {
    /// Open the node's keys, refused when the context is no node's or the store does not open.
    pub(crate) fn open(&self) -> crate::core::error::Result<super::StoreScopedToThisNode> {
        let node_uuid = self.node_uuid.ok_or_else(|| {
            crate::core::error::Error::Runtime(
                "a context of no node has no store; only a node's own context does".to_string(),
            )
        })?;
        let project_store = self
            .project_stores
            .the_store_of_the_project_at(&self.project_directory)?;
        Ok(super::StoreScopedToThisNode::of_the_node(
            project_store,
            node_uuid,
        ))
    }
}

#[derive(Clone)]
pub struct RuntimeContext {
    pub(crate) gpu: GpuContext,
    /// The clock this context's project runs on; `now_ns` is project time.
    pub project_clock: Arc<ProjectClock>,
    /// Unique identifier for this runtime instance.
    runtime_id: Arc<RuntimeUniqueId>,
    node_run_id: Option<NodeRunId>,
    one_off_acquisitions_of_the_node: Option<Arc<OneOffAcquisitionsCountedForOneNativeNode>>,
    node_display_name: Option<String>,
    /// The placed node's UUID, the key its store is scoped to (None for the shared/global
    /// context).
    node_uuid: Option<uuid::Uuid>,
    node_state: Option<Arc<crate::core::graph::ObservableNodeState>>,
    /// The timings the node reports onto, which its metrics show; `None` for
    /// the shared/global context.
    node_timings: Option<Arc<crate::core::graph::NodeTimingsReportedInThisProcess>>,
    /// Runtime operations interface for graph mutations.
    runtime_ops: Arc<dyn RuntimeOperations>,
    /// Shared tokio runtime handle for async operations.
    tokio_handle: tokio::runtime::Handle,
    /// iceoryx2 Node for creating Services, Publishers, and Subscribers.
    iceoryx2_node: Iceoryx2Node,
    /// Audio clock for synchronized audio timing.
    audio_clock: SharedAudioClock,
    /// The runtime directory this runtime resolved as it started.
    runtime_directory: StreamlibRuntimeDirectory,
    /// Per-runtime surface-sharing Unix socket path. Polyglot subprocesses
    /// receive this via the `STREAMLIB_SURFACE_SOCKET` env var so their
    /// `streamlib-surface-client` connects to the runtime-internal service
    /// rather than an external daemon.
    #[cfg(target_os = "linux")]
    surface_socket_path: std::path::PathBuf,
    /// Per-runtime surface-sharing Mach service. Helper-process spawn ops
    /// hand the child its name as `STREAMLIB_SURFACE_MACH_SERVICE` and admit
    /// the child's pid through it.
    #[cfg(target_os = "macos")]
    surface_share_mach_service_rendezvous:
        crate::apple::surface_share::MachSurfaceShareServiceRendezvous,
    /// The native services the runtime's host offered every node.
    shared_native_services:
        Arc<crate::core::shared_native_services::SharedNativeServicesOfTheEngine>,
    /// The loaded project this context serves.
    loaded_project: Arc<LoadedProjectARuntimeContextBelongsTo>,
}

impl RuntimeContext {
    pub(crate) fn new(
        gpu: GpuContext,
        project_clock: Arc<ProjectClock>,
        runtime_id: Arc<RuntimeUniqueId>,
        runtime_ops: Arc<dyn RuntimeOperations>,
        tokio_handle: tokio::runtime::Handle,
        iceoryx2_node: Iceoryx2Node,
        audio_clock: SharedAudioClock,
        runtime_directory: StreamlibRuntimeDirectory,
        #[cfg(target_os = "linux")] surface_socket_path: std::path::PathBuf,
        #[cfg(target_os = "macos")]
        surface_share_mach_service_rendezvous: crate::apple::surface_share::MachSurfaceShareServiceRendezvous,
        shared_native_services: Arc<
            crate::core::shared_native_services::SharedNativeServicesOfTheEngine,
        >,
        loaded_project: Arc<LoadedProjectARuntimeContextBelongsTo>,
    ) -> Self {
        Self {
            gpu,
            project_clock,
            runtime_id,
            node_run_id: None,
            one_off_acquisitions_of_the_node: None,
            node_display_name: None,
            node_uuid: None,
            node_state: None,
            node_timings: None,
            runtime_ops,
            tokio_handle,
            iceoryx2_node,
            audio_clock,
            runtime_directory,
            #[cfg(target_os = "linux")]
            surface_socket_path,
            #[cfg(target_os = "macos")]
            surface_share_mach_service_rendezvous,
            shared_native_services,
            loaded_project,
        }
    }

    /// The native services the runtime's host offered every node.
    pub(crate) fn shared_native_services(
        &self,
    ) -> &Arc<crate::core::shared_native_services::SharedNativeServicesOfTheEngine> {
        &self.shared_native_services
    }

    pub fn platform(&self) -> &'static str {
        #[cfg(target_os = "macos")]
        {
            "macos"
        }
        #[cfg(target_os = "ios")]
        {
            "ios"
        }
        #[cfg(target_os = "linux")]
        {
            "linux"
        }
        #[cfg(target_os = "windows")]
        {
            "windows"
        }
        #[cfg(not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "linux",
            target_os = "windows"
        )))]
        {
            "unknown"
        }
    }

    /// Get the runtime's unique identifier.
    pub fn runtime_id(&self) -> &RuntimeUniqueId {
        &self.runtime_id
    }

    /// The runtime directory this runtime resolved as it started.
    pub fn runtime_directory(&self) -> &StreamlibRuntimeDirectory {
        &self.runtime_directory
    }

    /// The id of the project this context serves.
    pub fn project_id(&self) -> &str {
        &self.loaded_project.identity.project_id
    }

    /// The project directory of the project this context serves.
    pub fn comp_project_directory(&self) -> &std::path::Path {
        &self.loaded_project.project_directory
    }

    /// Where the bytes of the asset `asset` sit — the project's own, or with
    /// `from_project` the file of that import's asset inside its folder, as a config's
    /// `{"asset", "from"}` names it: a file to open and read, never to write. Refused when no
    /// such asset is held there or its file is missing.
    pub fn asset_content_path(
        &self,
        asset: uuid::Uuid,
        from_project: Option<uuid::Uuid>,
    ) -> crate::core::Result<std::path::PathBuf> {
        match from_project {
            None => streamlib_project_repository::the_file_of_an_asset(
                self.comp_project_directory(),
                asset,
            ),
            Some(from_project) => streamlib_project_repository::the_file_of_an_imported_asset(
                self.comp_project_directory(),
                from_project,
                asset,
            ),
        }
        .map_err(|refusal| crate::core::Error::Configuration(refusal.to_string()))
    }

    /// The process-unique tag of the project this context serves.
    pub fn project_tag(&self) -> LoadedProjectTag {
        self.loaded_project.identity.project_tag
    }

    /// The runtime id and project name this context's project publishes its events under.
    pub fn loaded_project_identity(&self) -> &LoadedProjectIdentity {
        &self.loaded_project.identity
    }

    /// How far the shutdown of the project this context serves has gone.
    pub fn this_projects_shutdown_escalation(&self) -> &ShutdownEscalationOfOneProject {
        &self.loaded_project.shutdown_escalation
    }

    /// What the teardown of the project this context serves is waiting on.
    pub fn this_projects_teardown_progress_note(&self) -> &TeardownProgressNoteOfOneProject {
        &self.loaded_project.teardown_progress_note
    }

    /// Where the records the threads of the project this context serves emit go.
    pub fn this_projects_log_route(&self) -> &Arc<ProjectLogRouteEntry> {
        &self.loaded_project.log_route
    }

    /// Whether the capture devices of the project this context serves may ask
    /// the user for access nobody has answered yet.
    pub fn this_streams_capture_device_access_prompting(
        &self,
    ) -> super::CaptureDeviceAccessPrompting {
        self.loaded_project.capture_device_access_prompting
    }

    /// The state of each stateful function node of the project this context
    /// serves, carried across its helpers and its loads.
    pub(crate) fn this_projects_function_node_states(
        &self,
    ) -> &Arc<crate::core::runtime::FunctionNodeStatesCarriedForOneProject> {
        &self.loaded_project.function_node_states
    }

    /// Per-runtime surface-sharing Unix socket path. Polyglot subprocess
    /// spawn ops set `STREAMLIB_SURFACE_SOCKET` to this so the child's
    /// `streamlib-surface-client` connects to the runtime-internal service.
    #[cfg(target_os = "linux")]
    pub fn surface_socket_path(&self) -> &std::path::Path {
        &self.surface_socket_path
    }

    /// Per-runtime surface-sharing Mach service. Helper-process spawn ops
    /// hand the child its name and admit the child's pid through it, so the
    /// child's `streamlib-surface-client` can connect.
    #[cfg(target_os = "macos")]
    pub fn surface_share_mach_service_rendezvous(
        &self,
    ) -> &crate::apple::surface_share::MachSurfaceShareServiceRendezvous {
        &self.surface_share_mach_service_rendezvous
    }

    pub fn node_run_id(&self) -> Option<&NodeRunId> {
        self.node_run_id.as_ref()
    }

    /// The node's name (None for the
    /// shared/global context).
    pub fn node_display_name(&self) -> Option<&str> {
        self.node_display_name.as_deref()
    }

    pub fn runtime(&self) -> Arc<dyn RuntimeOperations> {
        Arc::clone(&self.runtime_ops)
    }

    pub fn tokio_handle(&self) -> &tokio::runtime::Handle {
        &self.tokio_handle
    }

    /// Get the iceoryx2 Node for creating Services, Publishers, and Subscribers.
    pub fn iceoryx2_node(&self) -> &Iceoryx2Node {
        &self.iceoryx2_node
    }

    /// Get the audio clock for synchronized audio timing.
    ///
    /// The audio clock provides timing callbacks for audio producers at
    /// a consistent sample rate and buffer size. Use this in audio generators
    /// to produce samples at the correct rate.
    pub fn audio_clock(&self) -> &SharedAudioClock {
        &self.audio_clock
    }

    pub fn with_node_run_id(&self, node_run_id: NodeRunId) -> Self {
        Self {
            gpu: self.gpu.clone(),
            project_clock: Arc::clone(&self.project_clock),
            runtime_id: Arc::clone(&self.runtime_id),
            node_run_id: Some(node_run_id),
            one_off_acquisitions_of_the_node: Some(OneOffAcquisitionsCountedForOneNativeNode::new()),
            node_display_name: self.node_display_name.clone(),
            node_uuid: self.node_uuid,
            node_state: self.node_state.clone(),
            node_timings: self.node_timings.clone(),
            runtime_ops: Arc::clone(&self.runtime_ops),
            tokio_handle: self.tokio_handle.clone(),
            iceoryx2_node: self.iceoryx2_node.clone(),
            audio_clock: Arc::clone(&self.audio_clock),
            runtime_directory: self.runtime_directory.clone(),
            #[cfg(target_os = "linux")]
            surface_socket_path: self.surface_socket_path.clone(),
            #[cfg(target_os = "macos")]
            surface_share_mach_service_rendezvous: self
                .surface_share_mach_service_rendezvous
                .clone(),
            shared_native_services: Arc::clone(&self.shared_native_services),
            loaded_project: Arc::clone(&self.loaded_project),
        }
    }

    pub fn with_node_display_name(&self, node_display_name: String) -> Self {
        Self {
            node_display_name: Some(node_display_name),
            ..self.clone()
        }
    }

    /// The mark of this context's node; one nobody reads for a context of no node.
    pub(crate) fn whether_its_node_works_on_the_gpu(
        &self,
    ) -> crate::core::graph::WhetherANodeWorksOnTheGpu {
        self.node_state
            .as_ref()
            .map(|node_state| node_state.whether_it_works_on_the_gpu().clone())
            .unwrap_or_default()
    }

    fn note_that_its_node_works_on_the_gpu(&self) {
        if let Some(node_state) = &self.node_state {
            node_state.whether_it_works_on_the_gpu().note_it_does();
        }
    }

    pub(crate) fn with_node_state(
        &self,
        node_state: Arc<crate::core::graph::ObservableNodeState>,
    ) -> Self {
        Self {
            node_state: Some(node_state),
            ..self.clone()
        }
    }

    pub(crate) fn with_node_timings_reported_in_this_process(
        &self,
        node_timings: Option<Arc<crate::core::graph::NodeTimingsReportedInThisProcess>>,
    ) -> Self {
        Self {
            node_timings,
            ..self.clone()
        }
    }

    pub(crate) fn report_a_timing_of_the_node(
        &self,
        name: &str,
        milliseconds: f64,
    ) -> crate::core::error::Result<()> {
        match &self.node_timings {
            Some(node_timings) => node_timings.note_a_node_timing(name, milliseconds),
            None => Ok(()),
        }
    }

    pub(crate) fn report_why_the_node_is_not_ready(&self, not_ready_because: Option<String>) {
        if let Some(node_state) = &self.node_state {
            node_state.note_why_the_node_is_not_ready(not_ready_because);
        }
    }

    pub(crate) fn report_background_work_of_the_node(
        &self,
        report: impl FnOnce(&mut BackgroundWorkOfOneNode) -> Result<(), BackgroundWorkReportRefused>,
    ) -> crate::core::error::Result<()> {
        let reported = match &self.node_state {
            Some(node_state) => node_state.note_the_background_work_of_the_node(report),
            None => report(&mut BackgroundWorkOfOneNode::default()),
        };
        reported.map_err(|refusal| crate::core::error::Error::Configuration(refusal.to_string()))
    }

    pub(crate) fn report_the_contents_of_the_node(
        &self,
        contents: Option<crate::core::graph::NodeContents>,
    ) {
        if let Some(node_state) = &self.node_state {
            node_state.note_the_contents_of_the_node(contents);
        }
    }

    /// Show how the builds of the computed values of the node's body stand in its health, read
    /// from `builds` whenever its health is.
    pub(crate) fn report_the_builds_of_the_computed_values_from(
        &self,
        builds: BuildsOfItsComputedValues,
    ) {
        if let Some(node_state) = &self.node_state {
            node_state.read_the_builds_of_its_computed_values_from(builds);
        }
    }

    pub(crate) fn with_node_uuid(&self, node_uuid: uuid::Uuid) -> Self {
        Self {
            node_uuid: Some(node_uuid),
            ..self.clone()
        }
    }

    /// The keys this node keeps in its project's store, opening the store on first use.
    pub fn store(&self) -> crate::core::error::Result<super::StoreScopedToThisNode> {
        self.store_of_this_node_opened_on_first_use().open()
    }

    /// The node's store, left unopened until something reads or writes it.
    pub(crate) fn store_of_this_node_opened_on_first_use(&self) -> StoreOfOneNodeOpenedOnFirstUse {
        StoreOfOneNodeOpenedOnFirstUse {
            project_stores: Arc::clone(&self.loaded_project.project_stores),
            project_directory: Arc::clone(&self.loaded_project.project_directory),
            node_uuid: self.node_uuid,
        }
    }
}

// Host-internal compiler ops that still need direct access to the
// underlying `RuntimeContext` (e.g. `surface_socket_path`,
// `iceoryx2_node`) reach it via the `host_base()` crate-internal
// accessor. That accessor is host-only by construction: the shim is
// only ever constructed from a real `&RuntimeContext` today, and
// nothing outside the engine crate can call it.

/// Privileged-GPU [`RuntimeContext`] view passed to `setup` / `teardown` /
/// Manual-mode `start` / `stop`. Exposes [`GpuContextFullAccess`] for
/// resource allocation and device-wide operations.
///
/// Deliberately `!Clone` and borrow-scoped — the handle cannot be stashed
/// past the call boundary.
///
/// ```compile_fail
/// fn assert_not_clone<T: Clone>() {}
/// assert_not_clone::<streamlib::sdk::context::RuntimeContextFullAccess<'static>>();
/// ```
#[repr(C)]
pub struct RuntimeContextFullAccess<'a> {
    /// Opaque pointer to the host-owned [`RuntimeContext`].
    handle: *const c_void,
    gpu_full: GpuContextFullAccess,
    /// Limited-access handle held alongside the full-access one so privileged
    /// lifecycle methods (e.g. Manual-mode `start()` spawning a worker thread)
    /// can hand a stashable `GpuContextLimitedAccess` to downstream code
    /// without having to re-wrap the base `GpuContext`.
    gpu_limited: GpuContextLimitedAccess,
    _marker: PhantomData<&'a RuntimeContext>,
}

/// Restricted-GPU [`RuntimeContext`] view passed to `process`. Exposes
/// [`GpuContextLimitedAccess`] — cheap, pool-backed, non-allocating operations only.
///
/// Deliberately `!Clone` and borrow-scoped — the handle cannot be stashed
/// past the call boundary. This is the type-system moat that prevents
/// `process()` bodies from doing setup-only work.
///
/// ```compile_fail
/// fn assert_not_clone<T: Clone>() {}
/// assert_not_clone::<streamlib::sdk::context::RuntimeContextLimitedAccess<'static>>();
/// ```
///
/// `gpu_full_access()` is intentionally absent from this type — a `process()`
/// body cannot reach privileged GPU operations:
///
/// ```compile_fail
/// fn reach_full(ctx: &streamlib::sdk::context::RuntimeContextLimitedAccess<'_>) {
///     let _ = ctx.gpu_full_access();
/// }
/// ```
#[repr(C)]
pub struct RuntimeContextLimitedAccess<'a> {
    handle: *const c_void,
    gpu_limited: GpuContextLimitedAccess,
    _marker: PhantomData<&'a RuntimeContext>,
}

impl<'a> RuntimeContextFullAccess<'a> {
    pub(crate) fn new(base: &'a RuntimeContext, _grant: super::isolation::FullAccessGrant) -> Self {
        Self {
            handle: base as *const RuntimeContext as *const c_void,
            gpu_full: GpuContextFullAccess::counting_one_offs_against_the_node(
                base.gpu.clone(),
                base.one_off_acquisitions_of_the_node.clone(),
            ),
            gpu_limited: GpuContextLimitedAccess::counting_one_offs_against_the_node(
                base.gpu.clone(),
                base.one_off_acquisitions_of_the_node.clone(),
            ),
            _marker: PhantomData,
        }
    }

    /// Privileged GPU capability — allocations, device-wide ops, escalate.
    /// Asking for it marks the node as one that works on the GPU.
    pub fn gpu_full_access(&self) -> &GpuContextFullAccess {
        self.host_base().note_that_its_node_works_on_the_gpu();
        &self.gpu_full
    }

    /// Restricted GPU capability. Cloneable — hand to a Manual-mode worker
    /// thread during `start()` so it can participate in the hot path with
    /// limited-access operations only. Asking for it marks the node as one
    /// that works on the GPU.
    pub fn gpu_limited_access(&self) -> &GpuContextLimitedAccess {
        self.host_base().note_that_its_node_works_on_the_gpu();
        &self.gpu_limited
    }

    /// Runtime unique id as an owned [`String`].
    pub fn runtime_id(&self) -> String {
        self.host_base().runtime_id().to_string()
    }

    pub fn node_run_id(&self) -> Option<String> {
        self.host_base().node_run_id().map(|id| id.to_string())
    }

    /// The node's name, or `None` for the
    /// shared/global context.
    pub fn node_display_name(&self) -> Option<String> {
        self.host_base().node_display_name().map(str::to_owned)
    }

    pub fn capture_device_access_prompting(&self) -> super::CaptureDeviceAccessPrompting {
        self.host_base()
            .this_streams_capture_device_access_prompting()
    }

    /// Report the node running but not ready, in `reason`'s words — a setting
    /// left unset, a file that is missing — in place of failing it: the comp
    /// keeps running and the graph shows `reason` on the node until
    /// [`Self::report_ready`]. An in-process node keeps its own outputs
    /// flowing meanwhile; the runtime sends transparent frames only for a node
    /// its helper process hosts.
    pub fn report_not_ready(&self, reason: impl Into<String>) {
        self.host_base()
            .report_why_the_node_is_not_ready(Some(reason.into()));
    }

    /// Report the node ready again after [`Self::report_not_ready`].
    pub fn report_ready(&self) {
        self.host_base().report_why_the_node_is_not_ready(None);
    }

    /// Report the work `name` names, such as a download, under way in the background while the
    /// node runs, `share_done` of it done from 0 to 1 where the node can tell. The graph shows it
    /// on the node; the node's outputs, pace and readiness stay as they are. Work left under way
    /// when the node stops or fails is no longer shown. Refused for an empty name or one over 200
    /// bytes of UTF-8, a share outside 0 to 1, and a 33rd piece under way at once.
    pub fn report_background_work(
        &self,
        name: &str,
        share_done: Option<f64>,
    ) -> crate::core::error::Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_under_way(name, share_done))
    }

    /// Report the background work `name` names done.
    pub fn report_background_work_done(&self, name: &str) -> crate::core::error::Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_done(name))
    }

    /// Report the background work `name` names failed, for `reason`, which is not empty.
    pub fn report_background_work_failed(
        &self,
        name: &str,
        reason: &str,
    ) -> crate::core::error::Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_failed(name, reason))
    }

    /// Report what the node holds inside it, such as a scene's prims, one row each with
    /// parents before their children: the graph shows them on the node until the next report,
    /// and `None` takes them away.
    pub fn report_contents(&self, contents: Option<Vec<NodeContentsRowOnTheWire>>) {
        self.host_base()
            .report_the_contents_of_the_node(contents.map(Into::into));
    }

    /// Report that the node spent `milliseconds` on what `name` names, such as its frame or
    /// one pass of it: the graph shows each name's average over the last second in the node's
    /// metrics, in the order the node first reported each. Refused for an empty name, a name
    /// over 32 bytes of UTF-8 or holding a zero byte, a 25th name, and a time that is negative
    /// or not a number.
    pub fn report_timing(&self, name: &str, milliseconds: f64) -> crate::core::error::Result<()> {
        self.host_base()
            .report_a_timing_of_the_node(name, milliseconds)
    }

    /// Host-owned audio clock. Borrow-scoped to the ctx; cannot outlive
    /// the lifecycle call.
    pub fn audio_clock(&self) -> &SharedAudioClock {
        self.host_base().audio_clock()
    }

    /// The tick this continuous run is for: its index, its exact project
    /// time and the project time since the node's previous run (`dt`). `None`
    /// outside a continuous run.
    pub fn tick(&self) -> Option<crate::core::execution::continuous_schedule::TickOfARun> {
        crate::core::execution::continuous_schedule::tick_of_the_run_in_progress()
    }

    pub fn runtime(&self) -> Arc<dyn RuntimeOperations> {
        self.host_base().runtime()
    }

    /// How this node writes its device's frames on the project's beat, which they drive when the
    /// project's clock names this node as its beat source. Clone it onto the capturing thread.
    pub fn device_frames_on_the_projects_beat(&self) -> super::DeviceFramesOnTheProjectsBeat {
        let host_base = self.host_base();
        super::DeviceFramesOnTheProjectsBeat::of_the_node(
            Arc::clone(&host_base.project_clock),
            host_base
                .node_run_id()
                .map(|node_run_id| node_run_id.to_string()),
        )
    }

    // ------------ Engine-internal host accessors ------------

    /// Direct reference to the underlying [`RuntimeContext`].
    /// Engine compiler ops that need direct access to
    /// `surface_socket_path` / `iceoryx2_node` / `tokio_handle` reach
    /// them through here.
    pub(crate) fn host_base(&self) -> &RuntimeContext {
        // SAFETY: shim is constructed from a real `&'a RuntimeContext`;
        // the borrow's lifetime is encoded in `'a`.
        unsafe { &*(self.handle as *const RuntimeContext) }
    }

    /// Per-runtime surface-sharing socket, for a spawn host to hand its child.
    ///
    /// The child's `streamlib-surface-client` dials it to import a surface
    /// this runtime exported.
    #[cfg(target_os = "linux")]
    pub fn surface_socket_path(&self) -> &std::path::Path {
        self.host_base().surface_socket_path()
    }

    /// Per-runtime surface-sharing Mach service, for a spawn host to hand its
    /// child the service name and admit the child's pid.
    #[cfg(target_os = "macos")]
    pub fn surface_share_mach_service_rendezvous(
        &self,
    ) -> &crate::apple::surface_share::MachSurfaceShareServiceRendezvous {
        self.host_base().surface_share_mach_service_rendezvous()
    }

    /// The runtime directory, for a control plane's registry and a spawn host's
    /// iceoryx2 domain root.
    pub fn runtime_directory(&self) -> &StreamlibRuntimeDirectory {
        self.host_base().runtime_directory()
    }

    pub fn project_id(&self) -> &str {
        self.host_base().project_id()
    }

    pub fn comp_project_directory(&self) -> &std::path::Path {
        self.host_base().comp_project_directory()
    }

    /// See [`RuntimeContext::store`].
    pub fn store(&self) -> crate::core::Result<super::StoreScopedToThisNode> {
        self.host_base().store()
    }

    /// See [`RuntimeContext::asset_content_path`].
    pub fn asset_content_path(
        &self,
        asset: uuid::Uuid,
        from_project: Option<uuid::Uuid>,
    ) -> crate::core::Result<std::path::PathBuf> {
        self.host_base().asset_content_path(asset, from_project)
    }
}

impl<'a> RuntimeContextLimitedAccess<'a> {
    /// Construct a limited-access view over `base`. Crate-internal: only the
    /// runtime's lifecycle dispatch is permitted to create these.
    pub(crate) fn new(base: &'a RuntimeContext) -> Self {
        Self {
            handle: base as *const RuntimeContext as *const c_void,
            gpu_limited: GpuContextLimitedAccess::counting_one_offs_against_the_node(
                base.gpu.clone(),
                base.one_off_acquisitions_of_the_node.clone(),
            ),
            _marker: PhantomData,
        }
    }

    /// Restricted GPU capability. Asking for it marks the node as one that
    /// works on the GPU.
    pub fn gpu_limited_access(&self) -> &GpuContextLimitedAccess {
        self.host_base().note_that_its_node_works_on_the_gpu();
        &self.gpu_limited
    }

    pub fn runtime_id(&self) -> String {
        self.host_base().runtime_id().to_string()
    }

    pub fn node_run_id(&self) -> Option<String> {
        self.host_base().node_run_id().map(|id| id.to_string())
    }

    /// The node's name, or `None` for the
    /// shared/global context.
    pub fn node_display_name(&self) -> Option<String> {
        self.host_base().node_display_name().map(str::to_owned)
    }

    /// See [`RuntimeContextFullAccess::report_not_ready`].
    pub fn report_not_ready(&self, reason: impl Into<String>) {
        self.host_base()
            .report_why_the_node_is_not_ready(Some(reason.into()));
    }

    /// See [`RuntimeContextFullAccess::report_ready`].
    pub fn report_ready(&self) {
        self.host_base().report_why_the_node_is_not_ready(None);
    }

    /// See [`RuntimeContextFullAccess::report_background_work`].
    pub fn report_background_work(
        &self,
        name: &str,
        share_done: Option<f64>,
    ) -> crate::core::error::Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_under_way(name, share_done))
    }

    /// See [`RuntimeContextFullAccess::report_background_work_done`].
    pub fn report_background_work_done(&self, name: &str) -> crate::core::error::Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_done(name))
    }

    /// See [`RuntimeContextFullAccess::report_background_work_failed`].
    pub fn report_background_work_failed(
        &self,
        name: &str,
        reason: &str,
    ) -> crate::core::error::Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_failed(name, reason))
    }

    /// See [`RuntimeContextFullAccess::report_contents`].
    pub fn report_contents(&self, contents: Option<Vec<NodeContentsRowOnTheWire>>) {
        self.host_base()
            .report_the_contents_of_the_node(contents.map(Into::into));
    }

    /// See [`RuntimeContextFullAccess::report_timing`].
    pub fn report_timing(&self, name: &str, milliseconds: f64) -> crate::core::error::Result<()> {
        self.host_base()
            .report_a_timing_of_the_node(name, milliseconds)
    }

    /// Host-owned audio clock. See
    /// [`RuntimeContextFullAccess::audio_clock`].
    pub fn audio_clock(&self) -> &SharedAudioClock {
        self.host_base().audio_clock()
    }

    /// The tick this continuous run is for. See
    /// [`RuntimeContextFullAccess::tick`].
    pub fn tick(&self) -> Option<crate::core::execution::continuous_schedule::TickOfARun> {
        crate::core::execution::continuous_schedule::tick_of_the_run_in_progress()
    }

    /// Host-owned runtime operations. See
    /// [`RuntimeContextFullAccess::runtime`].
    pub fn runtime(&self) -> Arc<dyn RuntimeOperations> {
        self.host_base().runtime()
    }

    /// How this node writes its device's frames on the project's beat, which they drive when the
    /// project's clock names this node as its beat source. Clone it onto the capturing thread.
    pub fn device_frames_on_the_projects_beat(&self) -> super::DeviceFramesOnTheProjectsBeat {
        let host_base = self.host_base();
        super::DeviceFramesOnTheProjectsBeat::of_the_node(
            Arc::clone(&host_base.project_clock),
            host_base
                .node_run_id()
                .map(|node_run_id| node_run_id.to_string()),
        )
    }

    // ------------ Engine-internal host accessors ------------

    pub fn project_id(&self) -> &str {
        self.host_base().project_id()
    }

    pub fn comp_project_directory(&self) -> &std::path::Path {
        self.host_base().comp_project_directory()
    }

    /// See [`RuntimeContext::store`].
    pub fn store(&self) -> crate::core::Result<super::StoreScopedToThisNode> {
        self.host_base().store()
    }

    /// See [`RuntimeContext::asset_content_path`].
    pub fn asset_content_path(
        &self,
        asset: uuid::Uuid,
        from_project: Option<uuid::Uuid>,
    ) -> crate::core::Result<std::path::PathBuf> {
        self.host_base().asset_content_path(asset, from_project)
    }

    /// See [`RuntimeContextFullAccess::host_base`].
    pub(crate) fn host_base(&self) -> &RuntimeContext {
        unsafe { &*(self.handle as *const RuntimeContext) }
    }
}

// Mark the raw pointers as Send + Sync. The shim itself is `!Send` /
// `!Sync` via its `PhantomData<&'a RuntimeContext>` borrow — the
// unsafe impls below cover the inner field requirements that the
// borrow-checker enforces at the type level. The shim never outlives
// the `'a` borrow.
unsafe impl<'a> Send for RuntimeContextFullAccess<'a> {}
unsafe impl<'a> Sync for RuntimeContextFullAccess<'a> {}
unsafe impl<'a> Send for RuntimeContextLimitedAccess<'a> {}
unsafe impl<'a> Sync for RuntimeContextLimitedAccess<'a> {}

mod _assert_capability_views_are_not_clone {
    use super::{RuntimeContextFullAccess, RuntimeContextLimitedAccess};

    trait AmbiguousIfClone<A> {
        fn some_item() {}
    }
    impl<T: ?Sized> AmbiguousIfClone<()> for T {}
    struct Invalid;
    impl<T: Clone> AmbiguousIfClone<Invalid> for T {}

    const _: fn() = || {
        let _ = <RuntimeContextFullAccess<'static> as AmbiguousIfClone<_>>::some_item;
        let _ = <RuntimeContextLimitedAccess<'static> as AmbiguousIfClone<_>>::some_item;
    };
}

#[cfg(test)]
mod one_off_acquisition_counting_tests {
    use crate::core::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
    use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
    use std::sync::Arc;

    use super::{RuntimeContext, RuntimeContextFullAccess, RuntimeContextLimitedAccess};
    use crate::core::Error;
    use crate::core::context::IsolationTier;
    use crate::core::graph::NodeRunId;
    use crate::core::rhi::TensorStorageBufferLayout;
    use crate::core::runtime::Runner;

    /// Run `body` against a started empty project's shared context, skipping
    /// only where there is no GPU device.
    fn with_a_started_projects_shared_context(body: impl FnOnce(&Arc<RuntimeContext>)) {
        if crate::core::context::GpuContext::init_for_platform().is_err() {
            println!("Skipping - no GPU device available");
            return;
        }
        let project_directory =
            a_temporary_directory_at_owner_only_mode().expect("a project directory");
        let runner = Runner::new().expect("a runner boots without a graph");
        let project = runner
            .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
                project_directory.path(),
                "main",
            ))
            .expect("an empty project loads");
        project.start().expect("the project starts");
        body(
            &project
                .runtime_context_while_started()
                .expect("a started project carries its runtime context"),
        );
        project.stop().expect("the project stops");
    }

    fn a_256_byte_storage_buffer() -> TensorStorageBufferLayout {
        TensorStorageBufferLayout::of_bytes(256).expect("a non-zero size")
    }

    /// A node's one-offs count against one count across every lifecycle
    /// call's capability view, and another node counts its own.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    #[serial_test::serial]
    fn a_nodes_one_offs_count_across_its_lifecycle_calls_while_another_node_counts_its_own() {
        with_a_started_projects_shared_context(|shared_context| {
            let node_context = shared_context.with_node_run_id(NodeRunId::from("Pcounted"));
            let another_node_context = shared_context.with_node_run_id(NodeRunId::from("Panother"));
            let layout = a_256_byte_storage_buffer();

            let mut held_by_the_node = Vec::new();
            for _ in 0..8 {
                held_by_the_node.push(
                    RuntimeContextLimitedAccess::new(&node_context)
                        .gpu_limited_access()
                        .acquire_storage_buffer(&layout)
                        .expect("each process call's view acquires against the node"),
                );
            }
            let full_access_grant = IsolationTier::TrustedInstalled
                .grant_full_access()
                .expect("the trusted tier grants full access");
            let setup_view = RuntimeContextFullAccess::new(&node_context, full_access_grant);
            for _ in 0..8 {
                held_by_the_node.push(
                    setup_view
                        .gpu_full_access()
                        .acquire_storage_buffer(&layout)
                        .expect("the setup view acquires against the same node"),
                );
            }

            let refusal = RuntimeContextLimitedAccess::new(&node_context)
                .gpu_limited_access()
                .acquire_storage_buffer(&layout)
                .expect_err("a fresh view refuses the node's seventeenth of one shape");
            assert!(
                matches!(
                    refusal,
                    Error::EveryOneOffAcquisitionOfThisShapeTheNodeMayHoldIsHeld { .. }
                ),
                "the refusal is the node's own count: {refusal:?}"
            );

            let _held_by_another_node = RuntimeContextLimitedAccess::new(&another_node_context)
                .gpu_limited_access()
                .acquire_storage_buffer(&layout)
                .expect("another node counts its own one-offs");
        });
    }

    /// The project's shared context belongs to no node, so it counts no
    /// one-offs and refuses none by count.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[cfg_attr(
        not(feature = "hardware-tests"),
        ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
    )]
    #[test]
    #[serial_test::serial]
    fn the_shared_context_counts_no_one_offs() {
        with_a_started_projects_shared_context(|shared_context| {
            let layout = a_256_byte_storage_buffer();
            let shared_view = RuntimeContextLimitedAccess::new(shared_context);
            let _held_by_no_node: Vec<_> = (0..17)
                .map(|_| {
                    shared_view
                        .gpu_limited_access()
                        .acquire_storage_buffer(&layout)
                        .expect("the shared context counts no one-offs")
                })
                .collect();
        });
    }
}
