// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

mod engine_resources_shared_by_every_project;
mod graphics_card_the_engine_runs_on;
mod runner_construction;
mod runner_identity_and_configuration;
#[cfg(any(target_os = "linux", target_os = "windows"))]
mod runner_linux_and_windows_surface_share;
#[cfg(target_os = "macos")]
mod runner_macos_surface_share;
mod runner_project_loading;
mod runner_project_shutdown;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::projects_loaded_in_this_runtime::loaded_project::LoadedProjectInThisRuntime;
use super::projects_loaded_in_this_runtime::project_actions_of_this_runtime::ProjectActionsOfTheEngine;
use super::{ProjectEnvironment, ProjectLocation, RuntimeShutdownEscalation};
use crate::core::context::{CaptureDeviceAccessPrompting, GpuContext};
use crate::core::graph::cast_exposed_name_to_url_safe;
use crate::core::signals::ScopedShutdownSignalOwnership;
use crate::core::{Error, Result};
pub(crate) use engine_resources_shared_by_every_project::EngineResourcesSharedByEveryProject;

/// The tokio runtime the engine runs on, as every project reaches it.
///
/// Enables Runner to work both standalone (owning its runtime) and
/// integrated into existing tokio applications (using the current handle).
pub(crate) enum TokioRuntimeVariant {
    /// The runtime the [`Runner`] owns (created when NOT in tokio context),
    /// reached by its handle.
    TokioRuntimeTheRunnerOwns(tokio::runtime::Handle),
    /// Runner uses an external tokio Handle (auto-detected when called from tokio context).
    ExternalTokioHandle(tokio::runtime::Handle),
}

impl TokioRuntimeVariant {
    /// Get a tokio Handle from either variant.
    pub(crate) fn handle(&self) -> tokio::runtime::Handle {
        match self {
            TokioRuntimeVariant::TokioRuntimeTheRunnerOwns(handle)
            | TokioRuntimeVariant::ExternalTokioHandle(handle) => handle.clone(),
        }
    }
}

/// How long dropping an owned tokio runtime waits for its tasks to stop.
///
/// A plain drop waits for every `spawn_blocking` task to return, without
/// limit, so one blocking call that never returns hangs the engine's teardown.
const OWNED_TOKIO_RUNTIME_SHUTDOWN_BUDGET: Duration = Duration::from_secs(2);

/// A tokio runtime the engine owns, shut down within
/// [`OWNED_TOKIO_RUNTIME_SHUTDOWN_BUDGET`] when dropped.
pub(crate) struct TokioRuntimeShutDownWithinItsBudget(
    std::mem::ManuallyDrop<tokio::runtime::Runtime>,
);

impl TokioRuntimeShutDownWithinItsBudget {
    pub(crate) fn owning(runtime: tokio::runtime::Runtime) -> Self {
        Self(std::mem::ManuallyDrop::new(runtime))
    }

    pub(crate) fn handle(&self) -> &tokio::runtime::Handle {
        self.0.handle()
    }
}

impl Drop for TokioRuntimeShutDownWithinItsBudget {
    fn drop(&mut self) {
        crate::core::runtime::note_what_the_engine_teardown_is_waiting_on(
            "the engine's tokio runtime",
        );
        // SAFETY: taken once, here, as this value is dropped; nothing reads the
        // runtime afterwards.
        let runtime = unsafe { std::mem::ManuallyDrop::take(&mut self.0) };
        runtime.shutdown_timeout(OWNED_TOKIO_RUNTIME_SHUTDOWN_BUDGET);
    }
}

/// What commits the files of a project [`Runner::create_project`] wrote, in the directory it
/// is handed, as the first commit of the project's history; the error says why it did not.
pub type CreatedProjectFirstCommit =
    Arc<dyn Fn(&Path) -> std::result::Result<(), String> + Send + Sync>;

/// A hook run once with the engine's GPU context.
type SetupHookOfTheEngine = Box<dyn FnOnce(&GpuContext) -> Result<()> + Send>;

/// The engine's setup hooks: queued until the GPU context is created, then
/// run once.
enum SetupHooksOfTheEngine {
    WaitingForTheGpuContext(Vec<SetupHookOfTheEngine>),
    RanAsTheGpuContextWasCreated,
}

/// The engine: a table of loaded projects under one GPU context, iceoryx2
/// node, tokio runtime and surface service.
///
/// Every graph operation is a comp's: load a comp, then use the
/// [`LoadedProjectInThisRuntime`] it hands back.
pub struct Runner {
    // Declared first so it drops before the engine resources: a task spawned on this runtime may
    // hold them, and their last drop must never land on one of this runtime's workers.
    _tokio_runtime_the_runner_owns: Option<TokioRuntimeShutDownWithinItsBudget>,
    pub(super) engine_resources_shared_by_every_project: Arc<EngineResourcesSharedByEveryProject>,
    /// Where this runtime keeps its comps, and the lock its project actions
    /// take one at a time.
    pub(super) project_actions: ProjectActionsOfTheEngine,
}

/// What a host chooses as it constructs a [`Runner`].
#[derive(Debug, Clone, Default)]
pub struct RunnerConstructionOptions {
    /// The standard stream the pretty log mirror writes to, when this runtime
    /// is the first in its process to install the process's logging pathway.
    pub pretty_log_mirror_stream: crate::core::logging::PrettyLogMirrorStandardStream,
    /// Where the records no project emits are also written as JSONL, to
    /// `tatolabd-<started_at_millis>.jsonl`, rotated as a project's log is.
    pub runtime_own_log_directory: Option<PathBuf>,
}

/// Where a loaded project's id comes from.
/// What a host chooses as it loads one comp of a project into a [`Runner`].
#[derive(Debug, Clone)]
pub struct OptionsForLoadingOneProject {
    /// The id the runtime records the project under, cast.
    pub project_id: String,
    /// The project and comp asset the project is.
    pub project_location: ProjectLocation,
    /// The label the project is shown under; the project id when none is given.
    pub display_name: Option<String>,
    pub project_environment: Option<ProjectEnvironment>,
    /// Whether the project's capture devices may ask the user for access nobody
    /// has answered yet.
    pub capture_device_access_prompting: CaptureDeviceAccessPrompting,
    /// Why none of the comp's node code is read: every node is held as a placeholder of its
    /// type, drawn from the graph as written; `None` reads its node code as a load does.
    pub why_none_of_its_node_code_is_read: Option<String>,
    /// Whether the project's time is held from its first start.
    pub project_time_held: bool,
}

impl OptionsForLoadingOneProject {
    pub fn at_project_location(
        project_id: impl Into<String>,
        project_location: ProjectLocation,
    ) -> Self {
        Self {
            project_id: project_id.into(),
            project_location,
            display_name: None,
            project_environment: None,
            capture_device_access_prompting: CaptureDeviceAccessPrompting::default(),
            why_none_of_its_node_code_is_read: None,
            project_time_held: false,
        }
    }

    /// These options, reading none of the project's node code for `why_none_of_it_is_read`.
    pub fn reading_none_of_its_node_code(self, why_none_of_it_is_read: String) -> Self {
        Self {
            why_none_of_its_node_code_is_read: Some(why_none_of_it_is_read),
            ..self
        }
    }

    pub fn in_project_environment(self, project_environment: ProjectEnvironment) -> Self {
        Self {
            project_environment: Some(project_environment),
            ..self
        }
    }

    /// These options, letting the project's capture devices ask the user as
    /// `capture_device_access_prompting` says.
    pub fn with_capture_device_access_prompting(
        self,
        capture_device_access_prompting: CaptureDeviceAccessPrompting,
    ) -> Self {
        Self {
            capture_device_access_prompting,
            ..self
        }
    }

    /// These options, holding the project's time from its first start when `project_time_held`.
    pub fn with_its_project_time_held(self, project_time_held: bool) -> Self {
        Self {
            project_time_held,
            ..self
        }
    }

    /// These options, showing the project as `display_name`.
    pub fn with_display_name(self, display_name: impl Into<String>) -> Self {
        Self {
            display_name: Some(display_name.into()),
            ..self
        }
    }

    /// The project's project directory, its location's, refused when its project environment
    /// lives in another.
    fn resolved_project_directory(&self, project_id: &str) -> Result<PathBuf> {
        let project_directory = &self.project_location.project_directory;
        match &self.project_environment {
            Some(project_environment)
                if project_environment.project_directory != *project_directory =>
            {
                Err(Error::Configuration(format!(
                    "the project `{project_id}` is of the project in `{}` and was given a \
                     comp environment in `{}`; a comp's environment lives in its project \
                     directory",
                    project_directory.display(),
                    project_environment.project_directory.display()
                )))
            }
            _ => Ok(project_directory.clone()),
        }
    }
}

/// How a load watched for an interrupt — a machine shutdown request, or the
/// cancel of the project action loading it — ended.
pub enum ProjectLoadObservingInterrupts {
    /// The project loaded and nothing interrupted it.
    Loaded(Arc<LoadedProjectInThisRuntime>),
    /// An interrupt came before the load or while it ran; the project was never
    /// loaded.
    AbandonedForAnInterrupt,
}

/// What [`Runner::wait_until_every_project_has_ended`] saw once every project had
/// ended.
pub struct EveryProjectEndedDuringTheWait {
    /// Every project loaded, or out of the table with its end not yet recorded,
    /// at any point of the wait, in the order it was first seen.
    pub projects_seen_during_the_wait: Vec<Arc<LoadedProjectInThisRuntime>>,
    /// How the first of them to end with a failure ended, or `Ok` when none did.
    pub how_the_first_failed_project_ended: Result<()>,
}

impl Drop for Runner {
    fn drop(&mut self) {
        if let Err(shut_down_failure) = self.shut_down() {
            tracing::error!("the engine shut down with a failure: {shut_down_failure}");
        }
        self.engine_resources_shared_by_every_project
            .outlive_every_abandoned_thread_still_running();
    }
}

/// The URL-safe cast of the project id a load names, refused when it casts to
/// nothing and when there is none.
pub(super) fn the_cast_project_id_a_load_names(requested_project_id: &str) -> Result<String> {
    cast_exposed_name_to_url_safe(requested_project_id)
        .map(|cast| cast.into_owned())
        .map_err(|casts_to_nothing| {
            Error::GraphError(format!(
                "cannot load the project `{requested_project_id}`: {casts_to_nothing}"
            ))
        })
}

/// How a load refused for an id already loaded is told to go on.
const LOAD_UNDER_ANOTHER_PROJECT_ID_IN_CODE: &str =
    "load this one under another id with `OptionsForLoadingOneProject::at_project_location`";

/// The refusal of a load under the id `first` is loaded as, naming where it
/// was loaded from and ending with `how_to_load_this_one`.
pub(super) fn a_project_id_already_loaded_refusal(
    first: &LoadedProjectInThisRuntime,
    how_to_load_this_one: &str,
) -> Error {
    Error::GraphError(format!(
        "a project with the id `{}` is already loaded in this runtime, from `{}`; \
         {how_to_load_this_one}",
        first.project_id(),
        first.project_location()
    ))
}

/// What interrupted a load, as its log lines name it: a machine shutdown
/// request, else the cancel of the project action loading it.
pub(crate) fn what_interrupted_a_load() -> &'static str {
    if crate::core::runtime::is_the_machines_shutdown_requested() {
        "a machine shutdown was requested"
    } else {
        "its project action was canceled"
    }
}

/// Walk a project a load is still building — in no table the machine's walk
/// reaches — to the machine's shutdown level, and interrupt its runs of its interpreter out of
/// project.
fn walk_a_project_being_loaded_to_the_machines_shutdown_level(
    project: &LoadedProjectInThisRuntime,
) {
    let machines_level = crate::core::runtime::the_machines_shutdown_escalation();
    project
        .this_projects_shutdown_escalation()
        .raise_to_graceful();
    if machines_level >= RuntimeShutdownEscalation::Forced {
        project
            .this_projects_shutdown_escalation()
            .raise_to_forced();
    }
    project.interrupt_every_node_interpreter_run_out_of_project();
}

/// Ask `project` for its shutdown and block until it has ended. Once its
/// shutdown thread has started, the project's watchdog bounds the wait; until
/// then each poll asks again, retrying the thread's spawn. A machine shutdown
/// forced meanwhile forces this project too, whichever thread is waiting on the
/// machine.
pub(super) fn request_a_projects_shutdown_and_wait_until_it_has_ended(
    project: &LoadedProjectInThisRuntime,
    reason: &str,
) {
    loop {
        project.ask_for_this_projects_shutdown(reason);
        if crate::core::runtime::the_machines_shutdown_escalation()
            >= RuntimeShutdownEscalation::Forced
        {
            project.force_this_projects_shutdown("the machine's shutdown was forced");
        }
        if project.wait_for_this_projects_end_within(
            crate::core::runtime::RUNTIME_SHUTDOWN_REQUEST_OBSERVATION_POLL_INTERVAL,
        ) {
            return;
        }
    }
}

/// Marks an engine the owner of the machine's shutdown signals until dropped.
struct TheMachineShutdownSignalsOwnedByOneEngine<'engine>(
    &'engine EngineResourcesSharedByEveryProject,
);

impl<'engine> TheMachineShutdownSignalsOwnedByOneEngine<'engine> {
    fn mark(engine: &'engine EngineResourcesSharedByEveryProject) -> Self {
        engine
            .owns_the_machine_shutdown_signals
            .store(true, Ordering::SeqCst);
        Self(engine)
    }
}

impl Drop for TheMachineShutdownSignalsOwnedByOneEngine<'_> {
    fn drop(&mut self) {
        self.0
            .owns_the_machine_shutdown_signals
            .store(false, Ordering::SeqCst);
    }
}

/// Stop a project a refused load built, which never entered the table, and
/// close its JSONL log.
pub(in crate::core::runtime) fn tear_down_a_project_that_never_entered_the_table(
    project: &Arc<LoadedProjectInThisRuntime>,
) {
    if let Err(teardown_failure) = project.stop() {
        project.log_route().run_entered(|| {
            tracing::error!(
                "the project `{}`, refused before it was loaded, failed to tear down: \
                 {teardown_failure}",
                project.project_id()
            )
        });
    }
    project.log_route().write_every_record_it_emitted_and_sync();
}

/// Own SIGINT, SIGTERM and SIGHUP until the returned value drops.
fn take_shutdown_signal_ownership() -> Result<ScopedShutdownSignalOwnership> {
    ScopedShutdownSignalOwnership::take_until_dropped().map_err(|ownership_failure| {
        Error::Configuration(format!(
            "Failed to own shutdown signals: {}",
            ownership_failure
        ))
    })
}

#[cfg(test)]
mod tests;
