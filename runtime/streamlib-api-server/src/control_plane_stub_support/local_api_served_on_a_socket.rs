// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The real local API of a test, served on a socket of its own.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use tempfile::TempDir;

use super::local_api_socket_path_of_the_test_in;
use crate::external_controls_of_this_runtime::ExternalControlsOfThisRuntime;
use crate::handlers::build_router;
use crate::local_api_socket::{RunningLocalApiSocketServer, bind_local_api_socket};

/// The real router over `operations_on_the_loaded_projects`, served on a
/// local API socket at `local_api_socket_path` until the returned server is
/// dropped.
pub(crate) fn serve_the_control_plane_router_at(
    operations_on_the_loaded_projects: Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    local_api_socket_path: &Path,
) -> RunningLocalApiSocketServer {
    bind_local_api_socket(local_api_socket_path)
        .expect("the local API socket binds in a fresh directory")
        .serve_router(
            |local_api_stopping_token| {
                let external_controls = ExternalControlsOfThisRuntime::new(
                    Default::default(),
                    local_api_stopping_token.clone(),
                );
                let routers = build_router(
                    Arc::clone(&operations_on_the_loaded_projects),
                    Arc::clone(&external_controls),
                    local_api_stopping_token,
                );
                external_controls
                    .move_the_inputs_bound_in(
                        &operations_on_the_loaded_projects,
                        &routers.project_repositories_open_in_this_runtime,
                        &tokio::runtime::Handle::current(),
                    )
                    .expect("a thread starts");
                routers.local_api_socket_router
            },
            &tokio::runtime::Handle::current(),
        )
        .expect("the bound local API socket is served")
}

/// The real router over a runtime's loaded projects, served on a local API
/// socket in a fresh temp directory for as long as this lives.
pub(crate) struct LocalApiServedOnAFreshSocket {
    pub(crate) local_api_socket_path: PathBuf,
    running_server: Option<RunningLocalApiSocketServer>,
    _socket_directory: TempDir,
}

impl LocalApiServedOnAFreshSocket {
    /// Over `operations_on_the_loaded_projects`.
    pub(crate) fn over(
        operations_on_the_loaded_projects: Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    ) -> Self {
        // Owner-only by an explicit chmod: a plain temp directory made while
        // another test binds an iceoryx2 listener loses its search bit, and the
        // bind below is then refused with a permission error.
        let socket_directory =
            a_temporary_directory_at_owner_only_mode().expect("a temp directory");
        let local_api_socket_path = local_api_socket_path_of_the_test_in(socket_directory.path());
        Self {
            running_server: Some(serve_the_control_plane_router_at(
                operations_on_the_loaded_projects,
                &local_api_socket_path,
            )),
            local_api_socket_path,
            _socket_directory: socket_directory,
        }
    }

    /// Stop serving, as the node does when it stops.
    pub(crate) fn stop_serving(&mut self) {
        drop(self.running_server.take());
    }
}
