// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The local API's listener: a Unix socket in the runtime directory that only
//! the runtime's own user can open, and the only listener a runtime's control
//! plane has. File permission is the whole gate.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use streamlib::sdk::error::{Error, Result};
use streamlib::sdk::unix_socket_path_cleared_for_bind::{
    UnixSocketPathClearedForBind, UnixSocketPathRefusedForBind, clear_unix_socket_path_for_bind,
};
use tokio_util::sync::CancellationToken;

use crate::axum_router_served_until_stopped::AxumRouterServedUntilStopped;

/// Owner read-write only: the socket's file mode is what keeps every other user out.
pub(crate) const LOCAL_API_SOCKET_FILE_MODE: u32 = 0o600;

/// The local API's socket file, removed when this drops.
#[derive(Debug)]
struct LocalApiSocketFileRemovedOnDrop {
    local_api_socket_path: PathBuf,
}

impl Drop for LocalApiSocketFileRemovedOnDrop {
    fn drop(&mut self) {
        // Logged, not raised: the next bind at the path clears a stale file anyway.
        if let Err(error) = remove_local_api_socket_file(&self.local_api_socket_path) {
            tracing::warn!(
                %error,
                "failed to remove the local API socket {}",
                self.local_api_socket_path.display()
            );
        }
    }
}

/// The local API's listener, bound and not yet served. Dropping it closes the
/// listener and removes the socket file.
#[derive(Debug)]
pub(crate) struct LocalApiSocketBoundAndNotYetServed {
    local_api_listener: std::os::unix::net::UnixListener,
    local_api_socket_file: LocalApiSocketFileRemovedOnDrop,
}

/// Bind the local API's listener at `local_api_socket_path`, refusing a path a
/// live runtime answers on, replacing a stale file, and leaving the socket at
/// [`LOCAL_API_SOCKET_FILE_MODE`].
pub(crate) fn bind_local_api_socket(
    local_api_socket_path: &Path,
) -> Result<LocalApiSocketBoundAndNotYetServed> {
    let cleared =
        clear_unix_socket_path_for_bind(local_api_socket_path).map_err(
            |refusal| match refusal {
                UnixSocketPathRefusedForBind::HeldByALiveProcess { .. } => Error::Runtime(format!(
                    "Local API socket: {refusal}: another runtime serves this machine's local API \
                 there, or a stale process still holds the path. Stop that process, then start \
                 this runtime again"
                )),
                _ => Error::Runtime(format!("Local API socket: {refusal}")),
            },
        )?;
    if cleared == UnixSocketPathClearedForBind::StaleSocketFileRemoved {
        tracing::warn!(
            "Removed a stale local API socket left by a prior runtime: {}",
            local_api_socket_path.display()
        );
    }

    let local_api_listener = std::os::unix::net::UnixListener::bind(local_api_socket_path)
        .map_err(|bind_failure| {
            Error::Runtime(format!(
                "Failed to bind the local API socket {}: {bind_failure}",
                local_api_socket_path.display()
            ))
        })?;
    std::fs::set_permissions(
        local_api_socket_path,
        std::fs::Permissions::from_mode(LOCAL_API_SOCKET_FILE_MODE),
    )
    .map_err(|chmod_failure| {
        Error::Runtime(format!(
            "Failed to restrict the local API socket {} to its owner: {chmod_failure}",
            local_api_socket_path.display()
        ))
    })?;
    Ok(LocalApiSocketBoundAndNotYetServed {
        local_api_listener,
        local_api_socket_file: LocalApiSocketFileRemovedOnDrop {
            local_api_socket_path: local_api_socket_path.to_path_buf(),
        },
    })
}

impl LocalApiSocketBoundAndNotYetServed {
    /// Serve the router `build_control_plane_router` builds on this listener
    /// from `tokio_handle`, until the returned server is dropped.
    ///
    /// The builder is handed the token the server cancels as it stops, so
    /// whatever the router holds open can end before the graceful shutdown
    /// waits on it.
    pub(crate) fn serve_router(
        self,
        build_control_plane_router: impl FnOnce(CancellationToken) -> axum::Router,
        tokio_handle: &tokio::runtime::Handle,
    ) -> Result<RunningLocalApiSocketServer> {
        let Self {
            local_api_listener,
            local_api_socket_file,
        } = self;
        let local_api_socket_path = &local_api_socket_file.local_api_socket_path;
        let adopt_failure = |failure: std::io::Error| {
            Error::Runtime(format!(
                "Failed to serve the local API socket {}: {failure}",
                local_api_socket_path.display()
            ))
        };
        local_api_listener
            .set_nonblocking(true)
            .map_err(adopt_failure)?;
        let local_api_listener = {
            let _entered_tokio_runtime = tokio_handle.enter();
            tokio::net::UnixListener::from_std(local_api_listener).map_err(adopt_failure)?
        };
        let local_api_stopping_token = CancellationToken::new();
        Ok(RunningLocalApiSocketServer {
            _served: AxumRouterServedUntilStopped::serve(
                local_api_listener,
                build_control_plane_router(local_api_stopping_token.clone()),
                local_api_stopping_token,
                "the local API socket",
                tokio_handle,
            ),
            _local_api_socket_file: local_api_socket_file,
        })
    }
}

/// The local API socket being served. Dropping it stops serving and removes
/// the socket file.
#[must_use = "dropping this stops the local API server"]
#[derive(Debug)]
pub(crate) struct RunningLocalApiSocketServer {
    _served: AxumRouterServedUntilStopped,
    // Dropped after `_served`, so the socket file goes once serving has stopped.
    _local_api_socket_file: LocalApiSocketFileRemovedOnDrop,
}

/// Remove the local API's socket file. Already gone is not a failure.
fn remove_local_api_socket_file(local_api_socket_path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(local_api_socket_path) {
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removed_or_failed => removed_or_failed,
    }
}

#[cfg(test)]
mod tests;
