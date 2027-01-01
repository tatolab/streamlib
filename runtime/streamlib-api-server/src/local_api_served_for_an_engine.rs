// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The local API of the machine's runtime: its socket at a fixed path in the
//! runtime directory, and the router served on the engine's tokio runtime
//! over every project the engine loads.

use std::path::PathBuf;
use std::sync::Arc;

use streamlib::sdk::error::{Error, Result};
use streamlib::sdk::runtime::{OperationsOnTheProjectsLoadedInThisRuntime, Runner};

use crate::external_controls_of_this_runtime::ExternalControlsOfThisRuntime;
use crate::local_api_socket::{RunningLocalApiSocketServer, bind_local_api_socket};
use crate::loopback_http_listener::ControlWebSocketRouteForTheLoopbackListener;

/// Serve `engine`'s local API until the returned holder is dropped: bind the runtime directory's local API socket
/// (its user's alone, a stale one replaced, a live one refused) and serve the router
/// on the engine's tokio runtime.
///
/// A socket that cannot be bound is refused here: a runtime nobody can reach
/// over its local API does not run.
///
/// Whether OSC messages are listened for is kept at `osc_listening_kept_at`, and they are listened
/// for from here on when it was left on; so are the projects that take events from other programs,
/// at `remote_events_kept_at`.
pub fn serve_the_local_api_for_an_engine(
    engine: &Arc<Runner>,
    osc_listening_kept_at: PathBuf,
    remote_events_kept_at: PathBuf,
) -> Result<LocalApiServedForAnEngine> {
    let local_api_socket_path = engine.runtime_directory().local_api_socket_path();
    let operations_on_the_loaded_projects =
        Arc::clone(engine) as Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>;
    let mut control_websocket_route_for_the_loopback_listener = None;
    let mut bound_inputs_moved = Ok(());
    let running_local_api_socket_server = bind_local_api_socket(&local_api_socket_path)?
        .serve_router(
            |local_api_stopping_token| {
                let external_controls = ExternalControlsOfThisRuntime::with_remote_events_kept_at(
                    Some(osc_listening_kept_at),
                    Some(remote_events_kept_at),
                    local_api_stopping_token.clone(),
                );
                let local_api_routers = crate::handlers::build_router(
                    Arc::clone(&operations_on_the_loaded_projects),
                    Arc::clone(&external_controls),
                    local_api_stopping_token,
                );
                bound_inputs_moved = external_controls.move_the_inputs_bound_in(
                    &operations_on_the_loaded_projects,
                    &local_api_routers.project_repositories_open_in_this_runtime,
                    &engine.tokio_handle(),
                );
                engine.tokio_handle().spawn(async move {
                    external_controls.listen_for_osc_as_it_was_left().await;
                    external_controls.take_remote_events_as_it_was_left().await;
                });
                control_websocket_route_for_the_loopback_listener =
                    Some(local_api_routers.control_websocket_route_for_the_loopback_listener);
                local_api_routers.local_api_socket_router
            },
            &engine.tokio_handle(),
        )?;
    bound_inputs_moved.map_err(|failure| {
        Error::Runtime(format!(
            "what moves the inputs bound to external controls could not start: {failure}"
        ))
    })?;
    tracing::info!("Local API listening on {}", local_api_socket_path.display());

    Ok(LocalApiServedForAnEngine {
        control_websocket_route_for_the_loopback_listener:
            control_websocket_route_for_the_loopback_listener.ok_or_else(|| {
                Error::Runtime(
                    "the local API was served without building its control WebSocket".to_owned(),
                )
            })?,
        _running_local_api_socket_server: running_local_api_socket_server,
    })
}

/// An engine's local API being served. Dropping it stops serving and removes
/// the socket file.
#[must_use = "dropping this stops serving the engine's local API"]
#[derive(Debug)]
pub struct LocalApiServedForAnEngine {
    control_websocket_route_for_the_loopback_listener: ControlWebSocketRouteForTheLoopbackListener,
    _running_local_api_socket_server: RunningLocalApiSocketServer,
}

impl LocalApiServedForAnEngine {
    /// This local API's control WebSocket, for the loopback listener to serve; it ends each
    /// connection when this local API stops.
    pub fn control_websocket_route_for_the_loopback_listener(
        &self,
    ) -> ControlWebSocketRouteForTheLoopbackListener {
        self.control_websocket_route_for_the_loopback_listener
            .clone()
    }
}
