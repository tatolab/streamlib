// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Hosting the machine's projects: the engine built over the state directory,
//! the previous run's crash counted against the recorded projects, the local
//! API served at its fixed socket, every recorded
//! project neither closed nor failed re-loaded, the run until a machine shutdown is
//! requested and every project has ended, and a teardown that drops the engine
//! — or leaves it beneath the threads a project abandoned.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

use streamlib::sdk::execution::keep_this_process_at_its_full_rate_in_the_background;
use streamlib::sdk::logging::PrettyLogMirrorStandardStream;
use streamlib::sdk::runtime::{
    ArmedEngineTeardownWatchdog, DescriptionOfTheAbandonedNodeThreads,
    EXIT_STATUS_OF_A_TEARDOWN_THE_WATCHDOG_ENDED, HowALoadedProjectEnded,
    HowThePreviousRuntimeRunEnded, LoadedProjectInThisRuntime, OpenDescriptorSoftLimitRaise,
    ProjectActionQueued, Runner, RunnerConstructionOptions, RuntimeRunInProgressRecord,
    kill_every_helper_process_group_and_end_the_process_at_once,
    note_what_the_engine_teardown_is_waiting_on,
    raise_the_open_descriptor_soft_limit_to_its_ceiling,
};
use streamlib_api_server::{
    LocalApiServedForAnEngine, WhereExternalControlsAreKept, serve_the_local_api_for_an_engine,
};
use streamlib_runtime_client_contract::tatolab_state_directory::TatolabStateDirectory;

use crate::loopback_http_listener_of_this_runtime::serve_the_loopback_http_listener_of_this_runtime;
use crate::refusal_on_standard_error::{EXIT_STATUS_OF_A_REFUSAL, write_refusal_to_standard_error};

/// How long the end of the run waits for a project action the local API began —
/// a load the machine shutdown is giving up — to hand the engine back. Each
/// such action observes the shutdown within its own poll interval and kills
/// what it started.
const PROJECT_ACTIONS_IN_FLIGHT_RETURN_BUDGET: Duration = Duration::from_secs(10);

/// How long the engine teardown waits on the kernels still being built for
/// projects that closed: long enough for one about to finish.
const KERNEL_BUILDS_LEFT_RUNNING_RETURN_BUDGET: Duration = Duration::from_millis(250);

/// The most pages one browser host process renders before the next page goes
/// to a further one: every page's raster and compositing runs on its CEF GPU
/// process's one scheduler thread, which held 8 pages at 1080p60 to about
/// 43 fps on an RTX 3090, where two processes of 4 held all 8 at 60.
const MOST_TABS_ONE_BROWSER_HOST_PROCESS_TAKES: usize = 4;

/// Offer every node the browser host the runtime unit or its app bundle
/// carries, which a `BrowserSource` opens its tabs in, spread over as many
/// processes of it as the pages need; one built without it offers none.
fn offer_the_browser_host_when_the_runtime_unit_carries_it(
    engine: &Runner,
    lend_directory: &std::path::Path,
    tatolab_state_directory: &TatolabStateDirectory,
) {
    use streamlib::sdk::node_interpreter::{
        BROWSER_HOST_SHARED_NATIVE_SERVICE_NAME, browser_host_executable_for_the_lend,
    };
    let Some(browser_host_executable) = browser_host_executable_for_the_lend(lend_directory)
        .and_then(|executable| resolve_every_link_in(executable).ok())
    else {
        tracing::info!(
            "the runtime unit carries no browser host, so no BrowserSource can open a page"
        );
        return;
    };
    offer_the_shared_native_service(
        engine,
        tatolab_state_directory,
        BROWSER_HOST_SHARED_NATIVE_SERVICE_NAME,
        browser_host_executable,
        Some(MOST_TABS_ONE_BROWSER_HOST_PROCESS_TAKES),
    );
}

/// Offer every video codec node the video codec host the runtime unit
/// carries beside this executable, which codes every node's frames on one
/// device per GPU and direction; a unit built without it offers none, so a
/// codec node's lease of it is refused.
#[cfg(any(target_os = "linux", target_os = "windows"))]
fn offer_the_video_codec_host_when_the_runtime_unit_carries_it(
    engine: &Runner,
    tatolab_state_directory: &TatolabStateDirectory,
) {
    use streamlib::sdk::node_interpreter::{
        VIDEO_CODEC_HOST_EXECUTABLE_FILE_NAME, VIDEO_CODEC_HOST_SHARED_NATIVE_SERVICE_NAME,
    };
    let video_codec_host_executable =
        match crate::runtime_unit_executable_beside_tatolabd::runtime_unit_executable_beside_this_one(
            VIDEO_CODEC_HOST_EXECUTABLE_FILE_NAME,
        ) {
            Ok(executable) => executable,
            Err(missing) => {
                tracing::info!("{missing}, so no video codec node can code");
                return;
            }
        };
    offer_the_shared_native_service(
        engine,
        tatolab_state_directory,
        VIDEO_CODEC_HOST_SHARED_NATIVE_SERVICE_NAME,
        video_codec_host_executable,
        None,
    );
}

/// Offer `executable` to every node as the shared native service
/// `service_name`, keeping its state under the state directory, with a
/// further process of it started for each `most_leases_per_process` leases.
fn offer_the_shared_native_service(
    engine: &Runner,
    tatolab_state_directory: &TatolabStateDirectory,
    service_name: &str,
    executable: PathBuf,
    most_leases_per_process: Option<usize>,
) {
    let offer = streamlib::sdk::shared_native_services::SharedNativeServiceOffer {
        service_name: service_name.to_string(),
        executable,
        most_leases_per_process,
        state_directory: tatolab_state_directory
            .shared_native_service_state_directory(service_name),
    };
    if let Err(refusal) = engine.offer_shared_native_service(offer) {
        tracing::warn!("the shared native service {service_name} was not offered: {refusal}");
    }
}

/// Host the machine's projects until a machine shutdown is requested and every
/// project has ended, tear the engine down, end `runtime_run_in_progress_record`
/// cleanly, and return the status `tatolabd` exits with. A start refused
/// before it counts `how_the_previous_run_ended` drops the record, which puts
/// that crash back for the next start. The loopback HTTP is served on
/// `loopback_http_listener_bound_by_the_machine_runtime_lock` when the lock
/// bound it.
pub(crate) fn host_the_machines_projects_until_a_machine_shutdown(
    tatolab_state_directory: &TatolabStateDirectory,
    node_interpreter_lend_directory: PathBuf,
    mut runtime_run_in_progress_record: RuntimeRunInProgressRecord,
    how_the_previous_run_ended: &HowThePreviousRuntimeRunEnded,
    loopback_http_listener_bound_by_the_machine_runtime_lock: Option<std::net::TcpListener>,
    closes_every_project_at_its_start: bool,
) -> ExitCode {
    let engine = match Runner::new_with_construction_options(RunnerConstructionOptions {
        pretty_log_mirror_stream: PrettyLogMirrorStandardStream::StandardError,
        runtime_own_log_directory: Some(tatolab_state_directory.runtime_log_directory()),
    }) {
        Ok(engine) => engine,
        Err(construction_refusal) => {
            return write_refusal_to_standard_error(&format!(
                "the engine could not be built: {construction_refusal}"
            ));
        }
    };
    log_the_open_descriptor_soft_limit_raise(&raise_the_open_descriptor_soft_limit_to_its_ceiling());
    if let Err(refusal) = keep_this_process_at_its_full_rate_in_the_background() {
        tracing::warn!(%refusal, "nodes may miss their rate while no window is in front");
    }
    // Once logging is up, so macOS's answer is logged; a runtime outside the app's
    // helper bundle carries no extension and asks nothing.
    #[cfg(target_os = "macos")]
    streamlib::sdk::engine::apple_coremediaio_camera::activate_the_carried_camera_extension();
    let lend_directory = node_interpreter_lend_directory.clone();
    if let Err(lend_directory_refusal) =
        engine.set_node_interpreter_lend_directory(node_interpreter_lend_directory)
    {
        return write_refusal_to_standard_error(&format!(
            "the engine could not be handed its lend directory: {lend_directory_refusal}"
        ));
    }
    match crate::runtime_unit_executable_beside_tatolabd::runtime_unit_executable_beside_this_one(
        streamlib::sdk::node_interpreter::RUNTIME_UNIT_UV_EXECUTABLE_FILE_NAME,
    ) {
        Ok(runtime_unit_uv) => {
            if let Err(uv_refusal) = engine.set_runtime_unit_uv_executable(runtime_unit_uv) {
                return write_refusal_to_standard_error(&format!(
                    "the engine could not be handed its uv: {uv_refusal}"
                ));
            }
        }
        Err(no_uv) => tracing::warn!(
            "{no_uv}; every comp whose project's .venv needs making is recorded failed"
        ),
    }
    if let Err(history_refusal) = engine.set_core_project_history_directory(
        tatolab_state_directory.core_project_history_directory(),
    ) {
        return write_refusal_to_standard_error(&format!(
            "the engine could not be handed where the core project's history is kept: \
             {history_refusal}"
        ));
    }
    let trace_processor =
        crate::runtime_unit_executable_beside_tatolabd::runtime_unit_executable_beside_this_one(
            streamlib::sdk::node_interpreter::RUNTIME_UNIT_TRACE_PROCESSOR_EXECUTABLE_FILE_NAME,
        );
    if let Err(no_trace_processor) = &trace_processor {
        tracing::warn!("{no_trace_processor}; no question of a performance recording is answered");
    }
    if let Err(recordings_refusal) = engine.set_performance_recordings_directory(
        tatolab_state_directory.recordings_directory(),
        trace_processor,
    ) {
        return write_refusal_to_standard_error(&format!(
            "the engine could not be handed where performance recordings are saved: \
             {recordings_refusal}"
        ));
    }
    let extension_code_checkers =
        crate::runtime_unit_executable_beside_tatolabd::extension_code_checkers_beside_this_one();
    for no_code_checker in [
        &extension_code_checkers.typescript_compiler,
        &extension_code_checkers.linter,
    ]
    .into_iter()
    .filter_map(|code_checker| code_checker.as_ref().err())
    {
        tracing::warn!("{no_code_checker}; a project's views and controls cannot be checked");
    }
    if let Err(checkers_refusal) = engine.set_extension_code_checkers(extension_code_checkers) {
        return write_refusal_to_standard_error(&format!(
            "the engine could not be handed what checks a project's views and controls: \
             {checkers_refusal}"
        ));
    }
    if let Err(first_commit_refusal) =
        engine.set_created_project_first_commit(std::sync::Arc::new(|project_directory| {
            streamlib_api_server::commit_a_created_project_with_its_modules_as_imports(
                project_directory,
            )
        }))
    {
        return write_refusal_to_standard_error(&format!(
            "the engine could not be handed what commits a created project: {first_commit_refusal}"
        ));
    }
    offer_the_browser_host_when_the_runtime_unit_carries_it(
        &engine,
        &lend_directory,
        tatolab_state_directory,
    );
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    offer_the_video_codec_host_when_the_runtime_unit_carries_it(&engine, tatolab_state_directory);
    streamlib_media_builtins::register_media_builtin_node_types();
    #[cfg(feature = "machine-directories-under-a-test-root")]
    crate::crash_on_demand_test_node::register_the_crash_on_demand_test_node();
    #[cfg(feature = "machine-directories-under-a-test-root")]
    crate::numbered_message_writer_test_node::register_the_numbered_message_writer_test_node();
    #[cfg(feature = "machine-directories-under-a-test-root")]
    crate::paired_group_writer_test_node::register_the_paired_group_writer_test_node();
    if let Err(project_records_refusal) = engine.record_projects_in_the_state_directory(
        &tatolab_state_directory.project_records_directory(),
    ) {
        return write_refusal_to_standard_error(&format!(
            "the runtime cannot record projects: {project_records_refusal}"
        ));
    }
    engine.finish_the_pending_project_actions_a_crash_left();
    engine.count_the_previous_runtime_runs_end_against_the_recorded_projects(
        how_the_previous_run_ended,
    );
    runtime_run_in_progress_record.mark_the_previous_runs_end_counted();
    // Before the local API serves, so no open a call asks for is recorded closed after it.
    if closes_every_project_at_its_start {
        let closed = engine.close_every_project_left_open_at_the_start();
        tracing::info!(
            "{} projects an earlier run left open are recorded closed, for the app that opens them",
            closed.len()
        );
    }

    let mut projects_loaded_at_or_after_the_machine_shutdown_request = Vec::new();
    let mut local_api_served_for_the_engine = None;
    let mut loopback_http_listener = None;
    let run_outcome = engine
        .run_owning_the_machine_shutdown_signals(|| {
            let local_api_served = serve_the_local_api_for_an_engine(
                &engine,
                WhereExternalControlsAreKept {
                    osc_listening: Some(tatolab_state_directory.osc_listening_path()),
                    remote_events: Some(tatolab_state_directory.remote_events_path()),
                },
            )?;
            loopback_http_listener = serve_the_loopback_http_listener_of_this_runtime(
                &engine,
                &local_api_served,
                loopback_http_listener_bound_by_the_machine_runtime_lock,
            );
            local_api_served_for_the_engine = Some(local_api_served);
            log_the_reloads_queued_at_the_start(&if closes_every_project_at_its_start {
                Vec::new()
            } else {
                engine.queue_the_reload_of_every_project_at_the_start()
            });
            engine.wait_until_a_machine_shutdown_is_requested();

            projects_loaded_at_or_after_the_machine_shutdown_request =
                engine.every_loaded_project();
            // First, so no call reaches a project as it ends.
            drop(local_api_served_for_the_engine.take());
            drop(loopback_http_listener.take());
            // Inside the run: a load the local API began gives itself up only
            // on reading the machine's shutdown, which the run's end clears.
            if !engine.wait_until_this_reference_alone_holds_the_engine(
                PROJECT_ACTIONS_IN_FLIGHT_RETURN_BUDGET,
            ) {
                tracing::warn!(
                    "a project action the local API began still held the engine \
                     {PROJECT_ACTIONS_IN_FLIGHT_RETURN_BUDGET:?} after it stopped serving"
                );
            }
            // Inside the run, so a second interrupt still forces every
            // project's teardown and a third still ends the process.
            let every_project_ended_during_the_wait = engine.wait_until_every_project_has_ended();
            // A load in flight at the request may have inserted its project
            // after the snapshot above; the wait saw it.
            add_each_project_not_already_among(
                &mut projects_loaded_at_or_after_the_machine_shutdown_request,
                every_project_ended_during_the_wait.projects_seen_during_the_wait,
            );
            if projects_loaded_at_or_after_the_machine_shutdown_request
                .iter()
                .any(|project| project_teardown_abandoned_by_its_watchdog(project).is_some())
            {
                // The teardown names the abandonment, so it is written once.
                return Ok(());
            }
            every_project_ended_during_the_wait.how_the_first_failed_project_ended
        })
        .map_err(|run_refusal| format!("the runtime stopped on a refusal: {run_refusal}"));
    if let Err(run_refusal) = &run_outcome {
        tracing::error!("{run_refusal}");
    }

    let engine_teardown_outcome = tear_the_engine_down(
        engine,
        projects_loaded_at_or_after_the_machine_shutdown_request,
        local_api_served_for_the_engine,
    );
    let exit_status =
        exit_status_once_the_engine_is_torn_down(&run_outcome, &engine_teardown_outcome);
    runtime_run_in_progress_record.end_this_run_cleanly();
    for refusal in
        refusals_written_once_the_engine_is_torn_down(run_outcome, &engine_teardown_outcome)
    {
        write_refusal_to_standard_error(&refusal);
    }
    if engine_teardown_outcome.leaves_the_engine_alive() {
        // Returning runs the exit handlers, which unload the GPU driver beneath
        // the engine's threads.
        kill_every_helper_process_group_and_end_the_process_at_once(exit_status.into());
    }
    ExitCode::from(exit_status)
}

fn log_the_open_descriptor_soft_limit_raise(raise: &OpenDescriptorSoftLimitRaise) {
    match raise {
        OpenDescriptorSoftLimitRaise::Refused { .. } => tracing::warn!("{raise}"),
        OpenDescriptorSoftLimitRaise::Raised { .. }
        | OpenDescriptorSoftLimitRaise::AlreadyAtItsCeiling { .. }
        | OpenDescriptorSoftLimitRaise::NoLimitToRaise => tracing::info!("{raise}"),
    }
}

/// One line once the start's re-loads are queued, naming each action; the
/// engine has already logged the reason for each record it skipped.
fn log_the_reloads_queued_at_the_start(reloads: &[ProjectActionQueued]) {
    let actions: Vec<&str> = reloads
        .iter()
        .map(|reload| reload.action_id.as_str())
        .collect();
    tracing::info!(
        "the runtime is serving: {} project re-loads queued ({}); it runs until a signal stops it",
        reloads.len(),
        actions.join(", ")
    );
}

/// Add to `projects` each of `projects_to_add` it does not already hold.
fn add_each_project_not_already_among(
    projects: &mut Vec<Arc<LoadedProjectInThisRuntime>>,
    projects_to_add: Vec<Arc<LoadedProjectInThisRuntime>>,
) {
    for project in projects_to_add {
        if !projects.iter().any(|held| Arc::ptr_eq(held, &project)) {
            projects.push(project);
        }
    }
}

/// How `project`'s teardown was abandoned by its watchdog, or `None` when it
/// was not.
fn project_teardown_abandoned_by_its_watchdog(
    project: &LoadedProjectInThisRuntime,
) -> Option<String> {
    match project.how_this_project_ended() {
        Some(HowALoadedProjectEnded::AbandonedByItsTeardownWatchdog {
            what_its_teardown_was_waiting_on,
        }) => Some(format!(
            "the teardown of the project `{}` outlived its watchdog while waiting on \
             {what_its_teardown_was_waiting_on}, and was abandoned",
            project.project_id()
        )),
        _ => None,
    }
}

/// The status `tatolabd` exits with once the teardown is over: the
/// watchdog's for a project teardown it abandoned, a refusal's for anything
/// else written to standard error, and success otherwise.
fn exit_status_once_the_engine_is_torn_down(
    run_outcome: &Result<(), String>,
    engine_teardown_outcome: &EngineTeardownOutcome,
) -> u8 {
    match engine_teardown_outcome {
        EngineTeardownOutcome::LeftBeneathAProjectTeardownItsWatchdogAbandoned(_) => {
            EXIT_STATUS_OF_A_TEARDOWN_THE_WATCHDOG_ENDED as u8
        }
        EngineTeardownOutcome::LeftBeneathAbandonedNodeThreads(_)
        | EngineTeardownOutcome::StillReferenced(_) => EXIT_STATUS_OF_A_REFUSAL,
        EngineTeardownOutcome::Dropped | EngineTeardownOutcome::LeftBeneathKernelBuilds
            if run_outcome.is_err() =>
        {
            EXIT_STATUS_OF_A_REFUSAL
        }
        EngineTeardownOutcome::Dropped | EngineTeardownOutcome::LeftBeneathKernelBuilds => 0,
    }
}

/// What `tatolabd` writes to standard error once the teardown is over, in
/// order: the run's own refusal, then what the teardown left behind. Empty
/// for a clean exit.
///
/// The run's refusal is written again even though it was logged, because
/// under `STREAMLIB_QUIET` no log mirror carried it to standard error.
fn refusals_written_once_the_engine_is_torn_down(
    run_outcome: Result<(), String>,
    engine_teardown_outcome: &EngineTeardownOutcome,
) -> Vec<String> {
    let mut refusals = Vec::new();
    if let Err(run_refusal) = run_outcome {
        refusals.push(run_refusal);
    }
    match engine_teardown_outcome {
        EngineTeardownOutcome::Dropped | EngineTeardownOutcome::LeftBeneathKernelBuilds => {}
        EngineTeardownOutcome::LeftBeneathAbandonedNodeThreads(description)
        | EngineTeardownOutcome::LeftBeneathAProjectTeardownItsWatchdogAbandoned(description)
        | EngineTeardownOutcome::StillReferenced(description) => refusals.push(description.clone()),
    }
    refusals
}

/// How a teardown ended.
enum EngineTeardownOutcome {
    /// Every engine thread joined, and the engine dropped.
    Dropped,
    /// The driver still builds a kernel for a project that closed, which
    /// nothing can cut short, so the process ends beneath it: a clean end.
    LeftBeneathKernelBuilds,
    LeftBeneathAbandonedNodeThreads(String),
    /// A project's teardown outlived its watchdog and its thread was
    /// abandoned, so the engine is left alive beneath it and the process ends
    /// with the watchdog's status.
    LeftBeneathAProjectTeardownItsWatchdogAbandoned(String),
    /// Something else still held the engine, so its threads were not joined.
    StillReferenced(String),
}

impl EngineTeardownOutcome {
    /// Whether threads of the engine may still run, in the GPU driver among
    /// other places.
    fn leaves_the_engine_alive(&self) -> bool {
        !matches!(self, Self::Dropped)
    }
}

/// Stop serving the local API, shut the engine down and drop it under the
/// engine's teardown watchdog, whether or not the run reached a machine
/// shutdown.
fn tear_the_engine_down(
    engine: Arc<Runner>,
    projects_loaded_at_or_after_the_machine_shutdown_request: Vec<Arc<LoadedProjectInThisRuntime>>,
    local_api_served_for_the_engine: Option<LocalApiServedForAnEngine>,
) -> EngineTeardownOutcome {
    let _watchdog = ArmedEngineTeardownWatchdog::arm("the engine teardown tatolabd began");
    // First, because its router holds the engine.
    note_what_the_engine_teardown_is_waiting_on("the local API to stop serving");
    drop(local_api_served_for_the_engine);
    if let Err(shut_down_failure) = engine.shut_down() {
        tracing::warn!(%shut_down_failure, "the engine shut down reporting a failure");
    }

    let teardowns_abandoned_by_their_watchdogs: Vec<String> =
        projects_loaded_at_or_after_the_machine_shutdown_request
            .iter()
            .filter_map(|project| project_teardown_abandoned_by_its_watchdog(project))
            .collect();
    let abandoned_node_threads: Vec<_> = projects_loaded_at_or_after_the_machine_shutdown_request
        .iter()
        .flat_map(|project| project.node_threads_abandoned_and_still_running())
        .collect();
    if !teardowns_abandoned_by_their_watchdogs.is_empty() || !abandoned_node_threads.is_empty() {
        // The report goes straight to the real standard error, because the
        // forgotten engine never drops its hold on the process logging
        // pathway, which is what writes the last records and gives the
        // standard streams back.
        engine.let_go_of_the_process_logging();
        std::mem::forget(projects_loaded_at_or_after_the_machine_shutdown_request);
        std::mem::forget(engine);
        return if teardowns_abandoned_by_their_watchdogs.is_empty() {
            EngineTeardownOutcome::LeftBeneathAbandonedNodeThreads(
                DescriptionOfTheAbandonedNodeThreads(&abandoned_node_threads).to_string(),
            )
        } else {
            EngineTeardownOutcome::LeftBeneathAProjectTeardownItsWatchdogAbandoned(
                teardowns_abandoned_by_their_watchdogs.join("; "),
            )
        };
    }
    let kernel_builds_still_running = engine
        .how_many_kernel_builds_of_closed_projects_still_run_after(
            KERNEL_BUILDS_LEFT_RUNNING_RETURN_BUDGET,
        );
    if kernel_builds_still_running > 0 {
        tracing::info!(
            kernel_builds_still_running,
            "the driver still builds kernels for projects that closed, so this process ends \
             without waiting on them"
        );
        engine.let_go_of_the_process_logging();
        std::mem::forget(projects_loaded_at_or_after_the_machine_shutdown_request);
        std::mem::forget(engine);
        return EngineTeardownOutcome::LeftBeneathKernelBuilds;
    }
    drop(projects_loaded_at_or_after_the_machine_shutdown_request);

    note_what_the_engine_teardown_is_waiting_on("the engine's own drop");
    match Arc::try_unwrap(engine) {
        Ok(owned_engine) => {
            drop(owned_engine);
            EngineTeardownOutcome::Dropped
        }
        Err(still_referenced_engine) => {
            // Its stdio interceptor is still installed, so the report would
            // otherwise land in the intercept pipe and die with the process.
            still_referenced_engine.let_go_of_the_process_logging();
            std::mem::forget(still_referenced_engine);
            EngineTeardownOutcome::StillReferenced(
                "engine teardown left a live reference behind, so its threads were not joined"
                    .to_owned(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_clean_run_and_a_dropped_engine_write_nothing() {
        assert!(
            refusals_written_once_the_engine_is_torn_down(Ok(()), &EngineTeardownOutcome::Dropped)
                .is_empty()
        );
    }

    #[test]
    fn a_refused_run_whose_engine_dropped_writes_the_run_refusal() {
        assert_eq!(
            refusals_written_once_the_engine_is_torn_down(
                Err("the runtime stopped on a refusal: refused".to_owned()),
                &EngineTeardownOutcome::Dropped,
            ),
            ["the runtime stopped on a refusal: refused"]
        );
    }

    #[test]
    fn an_engine_left_alive_after_a_refused_run_writes_the_run_refusal_then_the_teardown() {
        for (engine_teardown_outcome, teardown_description) in [
            (
                EngineTeardownOutcome::LeftBeneathAbandonedNodeThreads(
                    "a node thread was abandoned".to_owned(),
                ),
                "a node thread was abandoned",
            ),
            (
                EngineTeardownOutcome::LeftBeneathAProjectTeardownItsWatchdogAbandoned(
                    "a project teardown was abandoned".to_owned(),
                ),
                "a project teardown was abandoned",
            ),
            (
                EngineTeardownOutcome::StillReferenced("a live reference was left".to_owned()),
                "a live reference was left",
            ),
        ] {
            assert_eq!(
                refusals_written_once_the_engine_is_torn_down(
                    Err("the runtime stopped on a refusal: refused".to_owned()),
                    &engine_teardown_outcome,
                ),
                [
                    "the runtime stopped on a refusal: refused",
                    teardown_description
                ]
            );
        }
    }

    #[test]
    fn a_project_teardown_the_watchdog_abandoned_exits_with_the_watchdogs_status() {
        for run_outcome in [
            Ok(()),
            Err("the runtime stopped on a refusal: refused".to_owned()),
        ] {
            assert_eq!(
                exit_status_once_the_engine_is_torn_down(
                    &run_outcome,
                    &EngineTeardownOutcome::LeftBeneathAProjectTeardownItsWatchdogAbandoned(
                        "a project teardown was abandoned".to_owned(),
                    ),
                ),
                124
            );
        }
    }

    #[test]
    fn every_other_outcome_exits_as_a_refusal_or_succeeds() {
        let refused_run: Result<(), String> =
            Err("the runtime stopped on a refusal: refused".to_owned());
        assert_eq!(
            exit_status_once_the_engine_is_torn_down(&Ok(()), &EngineTeardownOutcome::Dropped),
            0
        );
        assert_eq!(
            exit_status_once_the_engine_is_torn_down(
                &Ok(()),
                &EngineTeardownOutcome::LeftBeneathKernelBuilds
            ),
            0
        );
        assert_eq!(
            exit_status_once_the_engine_is_torn_down(
                &refused_run,
                &EngineTeardownOutcome::LeftBeneathKernelBuilds
            ),
            EXIT_STATUS_OF_A_REFUSAL
        );
        assert_eq!(
            exit_status_once_the_engine_is_torn_down(&refused_run, &EngineTeardownOutcome::Dropped),
            EXIT_STATUS_OF_A_REFUSAL
        );
        for engine_teardown_outcome in [
            EngineTeardownOutcome::LeftBeneathAbandonedNodeThreads(
                "a node thread was abandoned".to_owned(),
            ),
            EngineTeardownOutcome::StillReferenced("a live reference was left".to_owned()),
        ] {
            assert_eq!(
                exit_status_once_the_engine_is_torn_down(&Ok(()), &engine_teardown_outcome),
                EXIT_STATUS_OF_A_REFUSAL
            );
        }
    }

    #[test]
    fn an_engine_left_alive_after_a_clean_run_writes_the_teardown() {
        assert_eq!(
            refusals_written_once_the_engine_is_torn_down(
                Ok(()),
                &EngineTeardownOutcome::StillReferenced("a live reference was left".to_owned()),
            ),
            ["a live reference was left"]
        );
    }
}
