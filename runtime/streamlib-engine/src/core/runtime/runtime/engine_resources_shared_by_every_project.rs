// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What every project in the engine shares: the GPU context, the iceoryx2 node, the tokio runtime and the surface service.

use std::collections::BTreeMap;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Instant;

use parking_lot::Mutex;
use streamlib_runtime_client_contract::local_api_wire_contract::GraphicsDeviceOfARecording;
use streamlib_runtime_client_contract::streamlib_runtime_directory::StreamlibRuntimeDirectory;

use crate::core::compiler::node_thread_shutdown::{
    NodeThreadsAProjectAbandoned, the_abandoned_node_threads_still_running,
};
use crate::core::context::GpuContext;
use crate::core::performance_recording::{GraphicsWorkToCount, ReadsTheGraphicsCard};
use crate::core::runtime::MachineName;
use crate::core::runtime::RuntimeUniqueId;
use crate::core::runtime::node_interpreters::node_interpreter_launch_record::RuntimeUnitPathTheHostHandsTheEngineOnce;
use crate::core::runtime::projects_loaded_in_this_runtime::loaded_project::{
    LoadedProjectInThisRuntime, LoadedProjectOutOfTheTableUntilItsEndIsRecorded,
};
use crate::core::{Error, Result};
use crate::iceoryx2::Iceoryx2Node;
use crate::vulkan::rhi::HostVulkanDevice;

use super::graphics_card_the_engine_runs_on::GraphicsCardTheEngineRunsOn;
use super::{CreatedProjectFirstCommit, SetupHooksOfTheEngine, TokioRuntimeVariant};

/// What every project loaded in one [`Runner`](super::Runner) shares: the engine's tokio
/// runtime, iceoryx2 node, surface-sharing service, GPU context, lend
/// directory and the table of loaded projects.
///
/// Fields drop in declaration order, so the hold on the process's logging
/// pathway, declared last, lets go after everything else is gone.
pub(crate) struct EngineResourcesSharedByEveryProject {
    /// Unique identifier for this runtime instance.
    pub(crate) runtime_id: Arc<RuntimeUniqueId>,
    /// The name this machine is addressed by, read once as the runtime starts.
    pub(crate) machine_name: Arc<MachineName>,
    /// When this engine's construction began, the origin of its uptime.
    pub(super) instant_this_engine_started: Instant,
    /// The projects loaded in this runtime, keyed by their project id.
    pub(crate) projects_loaded_in_this_runtime:
        Mutex<BTreeMap<String, Arc<LoadedProjectInThisRuntime>>>,
    /// Every project taken out of the table whose end may not be recorded yet,
    /// locked only inside the table's lock.
    pub(super) projects_out_of_the_table_until_their_end_is_recorded:
        Mutex<Vec<LoadedProjectOutOfTheTableUntilItsEndIsRecorded>>,
    /// The one GPU context, created by the first project that starts.
    pub(super) gpu_context_created_by_the_first_project_start: Mutex<Option<GpuContext>>,
    pub(super) threads_ended_projects_abandoned: Mutex<ThreadsEndedProjectsAbandoned>,
    /// The kernel builds that outlasted the projects that asked for them, each
    /// of which may hold the last reference to GPU memory.
    pub(crate) kernel_builds_left_running:
        Arc<crate::core::compiler::compiler_ops::subprocess_bridge::KernelBuildsLeftRunning>,
    pub(super) setup_hooks: Mutex<SetupHooksOfTheEngine>,
    /// The lend directory the host handed this runtime.
    pub(crate) node_interpreter_lend_directory: RuntimeUnitPathTheHostHandsTheEngineOnce,
    /// The uv the host handed this runtime, which makes every project's `.venv`.
    pub(crate) runtime_unit_uv_executable: RuntimeUnitPathTheHostHandsTheEngineOnce,
    /// What the host handed this runtime to check a project's views and controls with, and
    /// each check's outcome kept by what it checked.
    pub(crate) extension_code_checkers:
        crate::core::compiler::compiler_ops::extension_code_checked_against_the_kit::ExtensionCodeCheckersHeld,
    /// Where the host keeps the history of the core project the runtime unit carries, outside
    /// the unit, which may be read-only.
    pub(crate) core_project_history_directory: RuntimeUnitPathTheHostHandsTheEngineOnce,
    /// What the host commits a created project's files with, as its history's first commit.
    pub(crate) created_project_first_commit: OnceLock<CreatedProjectFirstCommit>,
    /// The project history the host records each move of a project's first-party packages
    /// in, `None` until the host hands one.
    pub(crate) project_history_recording_first_party_package_moves:
        Mutex<Option<Arc<dyn crate::core::runtime::ProjectHistoryRecordingFirstPartyPackageMoves>>>,
    /// The native services the host offered every node, such as the browser host.
    pub(crate) shared_native_services:
        Arc<crate::core::shared_native_services::SharedNativeServicesOfTheEngine>,
    /// Each project's function-node states, kept across its loads.
    pub(crate) function_node_states_carried_for_every_project:
        crate::core::runtime::FunctionNodeStatesCarriedForEveryProject,
    /// The store of each project a comp of this runtime opened, one per project.
    pub(crate) project_stores_open_in_this_runtime:
        Arc<crate::core::context::ProjectStoresOpenInThisRuntime>,
    /// Each project's performance recorder and the recordings made with them.
    pub(crate) performance_recordings:
        crate::core::performance_recording::PerformanceRecordingsOfThisRuntime,
    /// Whether [`Runner::shut_down`](super::Runner::shut_down) has run.
    pub(super) shut_down: AtomicBool,
    /// Whether this engine holds the machine's shutdown signals now, and so
    /// walks every loaded project to the machine's shutdown level as it waits.
    pub(super) owns_the_machine_shutdown_signals: AtomicBool,
    /// The runtime-internal surface-sharing service, alive for the engine's
    /// life; helper processes connect to it via `STREAMLIB_SURFACE_SOCKET`.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(super) surface_service:
        Mutex<Option<crate::linux_and_windows_surface_share::SurfaceShareService>>,
    /// Path of the surface-sharing socket, inside the runtime directory, or on Windows of its pipe.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) surface_share_service_path: PathBuf,
    /// The runtime-internal surface-sharing Mach service, alive for the
    /// engine's life; helper processes connect to it through
    /// `STREAMLIB_SURFACE_MACH_SERVICE`.
    #[cfg(target_os = "macos")]
    pub(super) mach_surface_share_service:
        Mutex<Option<crate::apple::surface_share::MachSurfaceShareService>>,
    /// The Mach service's name and helper-process admissions.
    #[cfg(target_os = "macos")]
    pub(crate) surface_share_mach_service_rendezvous:
        crate::apple::surface_share::MachSurfaceShareServiceRendezvous,
    /// The surfaces cross-process consumers currently hold checked out, owned
    /// by the service above and read through each project's surface store.
    pub(crate) surface_check_out_leases: Arc<crate::core::context::SurfaceCheckOutLeaseRegistry>,
    /// The service's registrations by owner, from which a stopping project's
    /// go: the service keeps a registration from this process past its
    /// connection's close.
    pub(super) surface_share_registrations_by_owner:
        Arc<dyn crate::core::context::SurfaceShareRegistrationsByRuntime + Send + Sync>,
    /// The Mach service's table of engine timeline pairs by surface, shared
    /// with each project's surface store.
    #[cfg(target_os = "macos")]
    pub(crate) surface_share_cross_process_timeline_pairs:
        Arc<crate::apple::surface_share::CrossProcessTimelinePairsBySurface>,
    /// The runtime directory this runtime resolved as it was built.
    pub(crate) runtime_directory: StreamlibRuntimeDirectory,
    /// iceoryx2 Node for creating Services, Publishers, and Subscribers.
    pub(crate) iceoryx2_node: Iceoryx2Node,
    /// The engine's tokio runtime by handle: the `Runner`'s own, or an external one.
    pub(crate) tokio_runtime_variant: TokioRuntimeVariant,
    /// The runtime's own log, when the host asked for one; closed before the
    /// hold on the logging pathway lets go.
    pub(super) runtime_own_log: Option<crate::core::logging::TheRuntimesOwnLogWhileItsEngineLives>,
    /// This engine's hold on the process's logging pathway, which keeps the
    /// standard streams intercepted while any engine lives.
    pub(super) process_logging_pathway_hold: crate::core::logging::ProcessLoggingPathwayHold,
}

/// How long an engine being dropped waits on the kernels still being built for
/// projects that closed, before it is kept for the life of the process.
const HOW_LONG_AN_ENGINE_WAITS_ON_KERNEL_BUILDS: std::time::Duration =
    std::time::Duration::from_secs(60);

/// The threads the projects that ended in this engine abandoned, each of which
/// still holds the engine.
#[derive(Default)]
pub(crate) struct ThreadsEndedProjectsAbandoned {
    node_threads: Vec<NodeThreadsAProjectAbandoned>,
    teardown_threads: Vec<JoinHandle<()>>,
}

impl ThreadsEndedProjectsAbandoned {
    /// Whether one of them may still be running.
    pub(super) fn may_one_still_run(&self) -> bool {
        self.may_a_teardown_still_run()
            || self
                .node_threads
                .iter()
                .any(|threads| !the_abandoned_node_threads_still_running(threads).is_empty())
    }

    pub(super) fn may_a_teardown_still_run(&self) -> bool {
        self.teardown_threads
            .iter()
            .any(|teardown| !teardown.is_finished())
    }
}

impl EngineResourcesSharedByEveryProject {
    /// Note the threads a project that ends abandoned: `node_threads`, and the
    /// `teardown_thread` tearing it down, where its watchdog abandoned that.
    pub(crate) fn note_the_threads_an_ended_project_abandoned(
        &self,
        node_threads: NodeThreadsAProjectAbandoned,
        teardown_thread: Option<JoinHandle<()>>,
    ) {
        // A teardown still going on may yet abandon a node thread of its own.
        let one_may_still_run = teardown_thread.is_some()
            || !the_abandoned_node_threads_still_running(&node_threads).is_empty();
        let mut abandoned = self.threads_ended_projects_abandoned.lock();
        abandoned
            .teardown_threads
            .retain(|teardown| !teardown.is_finished());
        abandoned.teardown_threads.extend(teardown_thread);
        if one_may_still_run {
            abandoned.node_threads.push(node_threads);
        }
    }

    /// Keep this engine for the life of the process where a thread a project
    /// abandoned, or a kernel build one left running, may still hold it, so
    /// that thread's return never tears the GPU down as the process exits.
    ///
    /// Waits [`HOW_LONG_AN_ENGINE_WAITS_ON_KERNEL_BUILDS`] on the builds first.
    pub(super) fn outlive_every_abandoned_thread_still_running(self: &Arc<Self>) {
        let builds_still_running = |longest_wait| {
            self.kernel_builds_left_running
                .how_many_still_run_after(longest_wait)
        };
        let mut kernel_builds_still_running =
            builds_still_running(HOW_LONG_AN_ENGINE_WAITS_ON_KERNEL_BUILDS);
        if kernel_builds_still_running == 0
            && !self
                .threads_ended_projects_abandoned
                .lock()
                .may_one_still_run()
        {
            // A thread that ended since the first count may have left a build.
            kernel_builds_still_running = builds_still_running(std::time::Duration::ZERO);
            if kernel_builds_still_running == 0 {
                return;
            }
        }
        tracing::warn!(
            kernel_builds_still_running,
            "a thread a project left behind is still running, so the engine is kept until this \
             process exits"
        );
        // An engine never dropped would keep the standard streams from the
        // process, and leave with its last records unwritten.
        self.process_logging_pathway_hold.let_go();
        std::mem::forget(Arc::clone(self));
    }

    pub(crate) fn gpu_context_view_for_a_starting_project(
        &self,
        make_the_starting_projects_view: impl FnOnce(&GpuContext) -> Result<GpuContext>,
    ) -> Result<GpuContext> {
        let engine_gpu_context = {
            let mut gpu_context_slot = self.gpu_context_created_by_the_first_project_start.lock();
            let engine_gpu_context = match gpu_context_slot.as_ref() {
                Some(engine_gpu_context) => engine_gpu_context.clone(),
                None => {
                    tracing::info!("[start] Initializing the engine's GPU context...");
                    let created = GpuContext::init_for_platform_sync()?;
                    tracing::info!("[start] The engine's GPU context is initialized");
                    #[cfg(any(target_os = "linux", target_os = "windows"))]
                    self.reach_the_engine_gpu(Arc::new(created.clone()));
                    gpu_context_slot.insert(created).clone()
                }
            };
            // Retried by every start until it connects, and the hooks wait for
            // it, because they register the engine's host surfaces through it.
            if engine_gpu_context.engines_own_surface_store().is_none() {
                engine_gpu_context.install_the_engines_surface_store(
                    self.a_connected_surface_store_owned_by(self.runtime_id.to_string())?,
                )?;
            }
            self.run_the_setup_hooks_once(&engine_gpu_context)?;
            engine_gpu_context
        };
        make_the_starting_projects_view(&engine_gpu_context)
    }

    /// The graphics device as a recording names it, once a project has started on it.
    pub(crate) fn graphics_device_a_recording_names(&self) -> Option<GraphicsDeviceOfARecording> {
        self.gpu_context_created_by_the_first_project_start
            .lock()
            .as_ref()
            .map(|engine_gpu_context| {
                let device = &engine_gpu_context.device().inner;
                GraphicsDeviceOfARecording {
                    name: device.name(),
                    driver: device.driver_description().to_owned(),
                }
            })
    }

    /// What of `graphics_work` the graphics device counts: nothing before a project has started on
    /// one.
    pub(crate) fn what_the_graphics_device_counts_of(
        &self,
        graphics_work: GraphicsWorkToCount,
    ) -> GraphicsWorkToCount {
        self.gpu_context_created_by_the_first_project_start
            .lock()
            .as_ref()
            .map(|engine_gpu_context| {
                let device = &engine_gpu_context.device().inner;
                graphics_work.counted_by_a_card_that(
                    device.counts_the_work_of_passes(),
                    device.pixels_write_to_buffers(),
                )
            })
            .unwrap_or_default()
    }

    /// What reads the graphics card for a recording.
    pub(crate) fn reads_the_graphics_card_for_a_recording(
        self: &Arc<Self>,
    ) -> Box<dyn ReadsTheGraphicsCard> {
        Box::new(GraphicsCardTheEngineRunsOn::of(Arc::downgrade(self)))
    }

    /// The graphics device the engine runs on, once a project has started on it; `None` too while
    /// one is starting.
    pub(super) fn graphics_device_in_use(&self) -> Option<Arc<HostVulkanDevice>> {
        self.gpu_context_created_by_the_first_project_start
            .try_lock()?
            .as_ref()
            .map(|engine_gpu_context| Arc::clone(&engine_gpu_context.device().inner))
    }

    /// Hold the surface-sharing service's checkouts back and serve viewers'
    /// asks for frames through `engine_gpu` while it runs.
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    pub(crate) fn reach_the_engine_gpu(
        &self,
        engine_gpu: Arc<dyn crate::linux_and_windows_surface_share::EngineGpuOfTheSurfaces>,
    ) {
        if let Some(surface_service) = self.surface_service.lock().as_ref() {
            surface_service.reach_the_engine_gpu(engine_gpu);
        }
    }

    /// Run every setup hook once — each, even after one fails — and report
    /// the first failure. A later call runs none.
    pub(super) fn run_the_setup_hooks_once(&self, engine_gpu_context: &GpuContext) -> Result<()> {
        let hooks = match std::mem::replace(
            &mut *self.setup_hooks.lock(),
            SetupHooksOfTheEngine::RanAsTheGpuContextWasCreated,
        ) {
            SetupHooksOfTheEngine::WaitingForTheGpuContext(hooks) => hooks,
            SetupHooksOfTheEngine::RanAsTheGpuContextWasCreated => return Ok(()),
        };
        if hooks.is_empty() {
            return Ok(());
        }
        tracing::info!("[start] Running {} setup hook(s)", hooks.len());
        let mut first_failure = Ok(());
        for hook in hooks {
            if let Err(hook_failure) = hook(engine_gpu_context) {
                tracing::error!("[start] A setup hook failed: {hook_failure}");
                if first_failure.is_ok() {
                    first_failure = Err(hook_failure);
                }
            }
        }
        first_failure
    }

    /// A surface store that registers under `owner_key`, connected to the
    /// engine's surface-sharing service.
    pub(crate) fn a_connected_surface_store_owned_by(
        &self,
        owner_key: String,
    ) -> Result<crate::core::context::SurfaceStore> {
        use crate::core::context::SurfaceStore;

        let surface_share_address = self.surface_share_address();
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        let surface_store = SurfaceStore::new_reading_check_out_leases(
            surface_share_address.clone(),
            owner_key.clone(),
            Arc::clone(&self.surface_check_out_leases),
        );
        #[cfg(target_os = "macos")]
        let surface_store = SurfaceStore::new_sharing_the_mach_services_tables(
            surface_share_address.clone(),
            owner_key.clone(),
            Arc::clone(&self.surface_check_out_leases),
            Arc::clone(&self.surface_share_cross_process_timeline_pairs),
        );
        surface_store.connect().map_err(|connect_failure| {
            Error::Runtime(format!(
                "the surface store of `{owner_key}` failed to connect to the runtime-internal \
                 surface-sharing service at {surface_share_address}: {connect_failure}"
            ))
        })?;
        Ok(surface_store)
    }

    /// Release every surface registered under `owner_key` — a stopping
    /// project's — from the engine's surface-sharing service.
    pub(crate) fn release_every_surface_registered_by(&self, owner_key: &str) {
        crate::core::context::surfaces_and_their_stores::surface_share_wire_verbs::release_every_surface_registered_by(
            self.surface_share_registrations_by_owner.as_ref(),
            owner_key,
        );
    }

    /// The address a project's surface store connects to.
    pub(crate) fn surface_share_address(&self) -> String {
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            self.surface_share_service_path
                .to_string_lossy()
                .to_string()
        }
        #[cfg(target_os = "macos")]
        {
            self.surface_share_mach_service_rendezvous
                .service_name()
                .to_string()
        }
    }

    /// Take `project` out of the table, unless another project has taken its
    /// name since, into the projects whose end is not yet recorded — under the
    /// table's lock, so a wait always finds it in one or the other.
    pub(crate) fn remove_from_the_project_table(&self, project: &Arc<LoadedProjectInThisRuntime>) {
        let mut projects = self.projects_loaded_in_this_runtime.lock();
        let it_is_this_project = projects
            .get(project.project_id())
            .is_some_and(|loaded| Arc::ptr_eq(loaded, project));
        if it_is_this_project {
            projects.remove(project.project_id());
            let mut projects_out_of_the_table = self
                .projects_out_of_the_table_until_their_end_is_recorded
                .lock();
            projects_out_of_the_table.retain(|left| !left.has_its_end_recorded());
            projects_out_of_the_table
                .push(LoadedProjectOutOfTheTableUntilItsEndIsRecorded::leaving_the_table(project));
        }
    }

    /// The loaded project whose id is exactly `project_id`, if one is loaded.
    pub(crate) fn loaded_project_of_the_id_when_loaded(
        &self,
        project_id: &str,
    ) -> Option<Arc<LoadedProjectInThisRuntime>> {
        self.projects_loaded_in_this_runtime
            .lock()
            .get(project_id)
            .cloned()
    }

    pub(crate) fn every_loaded_project(&self) -> Vec<Arc<LoadedProjectInThisRuntime>> {
        self.projects_loaded_in_this_runtime
            .lock()
            .values()
            .cloned()
            .collect()
    }

    /// Every loaded project, then every project out of the table whose end is
    /// not yet recorded that anything still holds, read under the table's lock.
    pub(super) fn every_project_still_held_whose_end_is_not_yet_recorded(
        &self,
    ) -> Vec<Arc<LoadedProjectInThisRuntime>> {
        let projects = self.projects_loaded_in_this_runtime.lock();
        let projects_out_of_the_table = self
            .projects_out_of_the_table_until_their_end_is_recorded
            .lock();
        projects
            .values()
            .cloned()
            .chain(
                projects_out_of_the_table
                    .iter()
                    .filter(|left| !left.has_its_end_recorded())
                    .filter_map(|left| left.project_while_anything_still_holds_it()),
            )
            .collect()
    }
}
