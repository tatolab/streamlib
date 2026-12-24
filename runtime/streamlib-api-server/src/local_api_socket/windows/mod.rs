// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The local API's listener: a named pipe that only the runtime's own user can open. Its access
//! list is the whole gate.

mod local_api_named_pipe_stream;

use std::io;
use std::os::windows::io::{IntoRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use streamlib::sdk::error::{Error, Result};
use streamlib_runtime_client_contract::windows_named_pipe::{
    NamedPipeInstance, create_a_named_pipe_only_this_user_opens,
};
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio_util::sync::CancellationToken;

use crate::axum_router_served_until_stopped::AxumRouterServedUntilStopped;
use local_api_named_pipe_stream::LocalApiNamedPipeStream;

/// How long the listener waits before it creates a pipe instance again after Windows refused one.
const WAIT_AFTER_A_REFUSED_PIPE_INSTANCE: Duration = Duration::from_secs(1);

/// How long a bind waits for a pipe's name to come free: a client of a runtime that has ended keeps
/// the name until it closes its end.
const LONGEST_WAIT_FOR_THE_PIPE_NAME: Duration = Duration::from_secs(3);
const PAUSE_BETWEEN_TRIES_FOR_THE_PIPE_NAME: Duration = Duration::from_millis(20);

/// The local API's named pipe, created and not yet served. Dropping it closes the pipe.
#[derive(Debug)]
pub(crate) struct LocalApiSocketBoundAndNotYetServed {
    first_pipe_instance: OwnedHandle,
    local_api_pipe_path: PathBuf,
}

/// Create the local API's named pipe `local_api_pipe_path`, refusing a name another process
/// already serves.
pub(crate) fn bind_local_api_socket(
    local_api_pipe_path: &Path,
) -> Result<LocalApiSocketBoundAndNotYetServed> {
    let first_pipe_instance = create_the_first_pipe_instance_once_its_name_is_free(
        local_api_pipe_path,
    )
    .map_err(|create_failure| {
        let why_not = if create_failure.kind() == io::ErrorKind::PermissionDenied {
            "another process already serves it, or is still connected to a runtime that \
                     has ended. Stop that process, then start this runtime again"
                .to_owned()
        } else {
            create_failure.to_string()
        };
        Error::Runtime(format!(
            "Failed to create the local API's named pipe {}: {why_not}",
            local_api_pipe_path.display()
        ))
    })?;
    Ok(LocalApiSocketBoundAndNotYetServed {
        first_pipe_instance,
        local_api_pipe_path: local_api_pipe_path.to_path_buf(),
    })
}

fn create_the_first_pipe_instance_once_its_name_is_free(
    local_api_pipe_path: &Path,
) -> io::Result<OwnedHandle> {
    let gives_up_at = Instant::now() + LONGEST_WAIT_FOR_THE_PIPE_NAME;
    loop {
        match create_a_named_pipe_only_this_user_opens(
            local_api_pipe_path,
            NamedPipeInstance::TheFirst,
        ) {
            Err(failure)
                if failure.kind() == io::ErrorKind::PermissionDenied
                    && Instant::now() < gives_up_at =>
            {
                std::thread::sleep(PAUSE_BETWEEN_TRIES_FOR_THE_PIPE_NAME);
            }
            created => return created,
        }
    }
}

impl LocalApiSocketBoundAndNotYetServed {
    /// Serve the router `build_control_plane_router` builds on this pipe from `tokio_handle`,
    /// until the returned server is dropped.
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
            first_pipe_instance,
            local_api_pipe_path,
        } = self;
        let instance_awaiting_a_client = {
            let _entered_tokio_runtime = tokio_handle.enter();
            adopt_the_pipe_instance(first_pipe_instance).map_err(|failure| {
                Error::Runtime(format!(
                    "Failed to serve the local API's named pipe {}: {failure}",
                    local_api_pipe_path.display()
                ))
            })?
        };
        let local_api_stopping_token = CancellationToken::new();
        Ok(RunningLocalApiSocketServer {
            _served: AxumRouterServedUntilStopped::serve(
                LocalApiNamedPipeListener {
                    instance_awaiting_a_client,
                    local_api_pipe_path,
                },
                build_control_plane_router(local_api_stopping_token.clone()),
                local_api_stopping_token,
                "the local API's named pipe",
                tokio_handle,
            ),
        })
    }
}

/// The local API's named pipe being served. Dropping it stops serving, and Windows forgets the
/// pipe with its last instance.
#[must_use = "dropping this stops the local API server"]
#[derive(Debug)]
pub(crate) struct RunningLocalApiSocketServer {
    _served: AxumRouterServedUntilStopped,
}

/// Hands each client's connection on and keeps one more instance of the pipe waiting for the next.
#[derive(Debug)]
struct LocalApiNamedPipeListener {
    instance_awaiting_a_client: NamedPipeServer,
    local_api_pipe_path: PathBuf,
}

impl LocalApiNamedPipeListener {
    async fn one_more_pipe_instance(&self) -> NamedPipeServer {
        loop {
            let created = create_a_named_pipe_only_this_user_opens(
                &self.local_api_pipe_path,
                NamedPipeInstance::OneMore,
            )
            .and_then(adopt_the_pipe_instance);
            match created {
                Ok(pipe_instance) => return pipe_instance,
                Err(failure) => {
                    tracing::error!(
                        %failure,
                        "the local API cannot take its next client yet; trying again"
                    );
                    tokio::time::sleep(WAIT_AFTER_A_REFUSED_PIPE_INSTANCE).await;
                }
            }
        }
    }
}

impl axum::serve::Listener for LocalApiNamedPipeListener {
    type Io = LocalApiNamedPipeStream;
    type Addr = PathBuf;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let connected = self.instance_awaiting_a_client.connect().await;
            let next_instance = self.one_more_pipe_instance().await;
            let taken_instance =
                std::mem::replace(&mut self.instance_awaiting_a_client, next_instance);
            match connected {
                Ok(()) => {
                    return (
                        LocalApiNamedPipeStream::over(taken_instance),
                        self.local_api_pipe_path.clone(),
                    );
                }
                Err(failure) => {
                    tracing::debug!(%failure, "a local API client left as it connected");
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(self.local_api_pipe_path.clone())
    }
}

/// Hand `pipe_instance` to the tokio runtime this is called in.
fn adopt_the_pipe_instance(pipe_instance: OwnedHandle) -> io::Result<NamedPipeServer> {
    // SAFETY: the handle is the server end of a pipe created for overlapped use, and nothing else
    // holds it.
    unsafe { NamedPipeServer::from_raw_handle(pipe_instance.into_raw_handle()) }
}

#[cfg(test)]
mod tests;
