// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The engine's surface-sharing service on Linux and Windows.

use std::sync::Arc;

use streamlib_runtime_client_contract::streamlib_runtime_directory::StreamlibRuntimeDirectory;

use crate::core::runtime::RuntimeUniqueId;
use crate::core::{Error, Result};

use super::{EngineResourcesSharedByEveryProject, Runner};

impl Runner {
    /// Path of the runtime-internal surface-sharing service, bound during
    /// [`Runner::new`]: the Unix socket
    /// `<runtime directory>/surface-share-<runtime_id>.sock`, or a named pipe on Windows.
    pub fn surface_share_service_path(&self) -> &std::path::Path {
        &self
            .engine_resources_shared_by_every_project
            .surface_share_service_path
    }
}

/// Bring the surface-sharing service up where this runtime's helpers and surface stores connect.
pub(super) fn bring_up_surface_service(
    #[cfg_attr(
        windows,
        expect(unused_variables, reason = "a pipe is in no directory")
    )]
    runtime_directory: &StreamlibRuntimeDirectory,
    runtime_id: &RuntimeUniqueId,
) -> Result<(
    crate::linux_and_windows_surface_share::SurfaceShareService,
    std::path::PathBuf,
    Arc<crate::core::context::SurfaceCheckOutLeaseRegistry>,
    Arc<dyn crate::core::context::SurfaceShareRegistrationsByRuntime + Send + Sync>,
)> {
    use crate::linux_and_windows_surface_share::{SurfaceShareService, SurfaceShareState};

    #[cfg(target_os = "linux")]
    let service_path = a_surface_share_socket_path_cleared_for_bind(runtime_directory, runtime_id)?;
    // No file to clear or sweep: a pipe goes with the process that serves it.
    #[cfg(target_os = "windows")]
    let service_path =
        streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses(
            &format!("streamlib-surface-share-{runtime_id}"),
        );

    let state = SurfaceShareState::new();
    let check_out_leases = Arc::clone(state.check_out_leases());
    let registrations_by_owner: Arc<
        dyn crate::core::context::SurfaceShareRegistrationsByRuntime + Send + Sync,
    > = Arc::new(state.clone());
    let mut service = SurfaceShareService::new(state, service_path.clone());
    service.start().map_err(|e| {
        Error::Runtime(format!(
            "Failed to start runtime-internal surface-sharing service at {}: {}",
            service_path.display(),
            e
        ))
    })?;

    tracing::info!(
        "[new] Runtime-internal surface-sharing service bound at {}",
        service_path.display()
    );
    #[cfg(target_os = "linux")]
    remove_the_sockets_dead_runtimes_left_behind(runtime_directory);

    Ok((
        service,
        service_path,
        check_out_leases,
        registrations_by_owner,
    ))
}

/// The path of this runtime's surface-sharing socket, refused while another live runtime is bound
/// there and cleared of the socket file a crashed one left.
#[cfg(target_os = "linux")]
fn a_surface_share_socket_path_cleared_for_bind(
    runtime_directory: &StreamlibRuntimeDirectory,
    runtime_id: &RuntimeUniqueId,
) -> Result<std::path::PathBuf> {
    use crate::core::unix_socket_path_cleared_for_bind::{
        UnixSocketPathClearedForBind, UnixSocketPathRefusedForBind, clear_unix_socket_path_for_bind,
    };

    let socket_path = runtime_directory.surface_share_socket_path(runtime_id);
    let cleared = clear_unix_socket_path_for_bind(&socket_path).map_err(|refusal| match refusal {
        UnixSocketPathRefusedForBind::HeldByALiveProcess { .. } => Error::Runtime(format!(
            "Surface-sharing socket: {refusal}; each runtime needs a unique runtime_id, so check \
             for a duplicate STREAMLIB_RUNTIME_ID or another runtime in the same session"
        )),
        _ => Error::Runtime(format!("Surface-sharing socket: {refusal}")),
    })?;
    if cleared == UnixSocketPathClearedForBind::StaleSocketFileRemoved {
        tracing::warn!(
            "[new] Removed stale surface-sharing socket left by prior runtime: {}",
            socket_path.display()
        );
    }
    Ok(socket_path)
}

#[cfg(target_os = "linux")]
fn remove_the_sockets_dead_runtimes_left_behind(runtime_directory: &StreamlibRuntimeDirectory) {
    match crate::linux_and_windows_surface_share::remove_the_surface_share_sockets_left_by_dead_runtimes(
        runtime_directory,
    ) {
        Ok(removed_socket_paths) if !removed_socket_paths.is_empty() => tracing::info!(
            removed_socket_count = removed_socket_paths.len(),
            "[new] Removed the surface-sharing sockets runtimes that died without unbinding left behind"
        ),
        Ok(_) => {}
        Err(sweep_failure) => tracing::warn!(
            "[new] The surface-sharing sockets of dead runtimes were not swept: {sweep_failure}"
        ),
    }
}

/// Stop the surface-sharing service here rather than leaving it to its
/// `Drop`, so no socket file is left before the engine's shutdown returns.
pub(super) fn stop_the_surface_share_service(engine: &EngineResourcesSharedByEveryProject) {
    crate::core::runtime::note_what_the_engine_teardown_is_waiting_on(
        "the surface-sharing service",
    );
    if let Some(mut surface_service) = engine.surface_service.lock().take() {
        surface_service.stop();
        tracing::debug!(
            "[shut_down] Runtime-internal surface-sharing service stopped at {}",
            engine.surface_share_service_path.display()
        );
    }
}
