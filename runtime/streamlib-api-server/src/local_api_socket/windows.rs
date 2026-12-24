// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Refuses to serve the local API: a Windows runtime has no listener for it yet.

use std::path::Path;

use streamlib::sdk::error::{Error, Result};
use tokio_util::sync::CancellationToken;

/// A local API listener that cannot exist on Windows, as none can be bound.
#[derive(Debug)]
pub(crate) enum LocalApiSocketBoundAndNotYetServed {}

/// A running local API server that cannot exist on Windows, as none can be bound.
#[derive(Debug)]
pub(crate) enum RunningLocalApiSocketServer {}

/// Refuse to bind the local API, naming what is missing.
pub(crate) fn bind_local_api_socket(
    _local_api_socket_path: &Path,
) -> Result<LocalApiSocketBoundAndNotYetServed> {
    Err(Error::Runtime(
        "the runtime's local API is not supported on Windows yet".to_owned(),
    ))
}

impl LocalApiSocketBoundAndNotYetServed {
    pub(crate) fn serve_router(
        self,
        _build_control_plane_router: impl FnOnce(CancellationToken) -> axum::Router,
        _tokio_handle: &tokio::runtime::Handle,
    ) -> Result<RunningLocalApiSocketServer> {
        match self {}
    }
}
