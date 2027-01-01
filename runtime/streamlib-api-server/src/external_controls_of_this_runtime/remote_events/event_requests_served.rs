// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `POST /events/{name}` with a project's token as its bearer token, and nothing else. Each
//! connection carries one request. No answer names a project or lists an event.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddrV4};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use streamlib_external_control_devices::ExternalControlMove;
use streamlib_runtime_client_contract::local_api_wire_contract::ExternalControl;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use uuid::Uuid;

use super::allowance_of_requests::{
    AllowanceOfRequests, ConnectionsByMachine, REQUESTS_A_SECOND_OF_A_PROJECT,
};
use crate::external_controls_of_this_runtime::ExternalControlsOfThisRuntime;
use crate::external_controls_of_this_runtime::bindings_of_the_open_projects::WhetherAnEventIsListenedFor;

/// The most connections open at once, from every machine.
const MOST_CONNECTIONS_OPEN: usize = 64;

/// How long a connection may take from its first byte to its answer.
const A_REQUEST_ENDS_WITHIN: Duration = Duration::from_secs(5);

/// The most bytes the head of a request takes.
const MOST_BYTES_OF_A_REQUEST_HEAD: usize = 16 * 1024;

/// How long the listener waits after it could not accept, such as with no file left to open.
const ACCEPTS_AGAIN_AFTER: Duration = Duration::from_millis(100);

/// The digest of a token. Two are compared, never the tokens, so how long it takes says nothing
/// of a token.
#[derive(PartialEq, Eq)]
struct DigestOfAToken([u8; 32]);

impl DigestOfAToken {
    fn of(token: &str) -> Self {
        Self(Sha256::digest(token.as_bytes()).into())
    }
}

struct ProjectTakingEvents {
    token: DigestOfAToken,
    allowance: AllowanceOfRequests,
}

/// The projects whose events are taken now.
#[derive(Default)]
pub(super) struct ProjectsTakingEvents(BTreeMap<Uuid, ProjectTakingEvents>);

impl ProjectsTakingEvents {
    /// Take the events of `projects` alone from here on, each under its token.
    pub(super) fn take_only(&mut self, projects: &BTreeMap<Uuid, String>) {
        self.0.retain(|project, _| projects.contains_key(project));
        for (project, token) in projects {
            let token = DigestOfAToken::of(token);
            match self.0.get_mut(project) {
                Some(taking) => taking.token = token,
                None => {
                    let allowance =
                        AllowanceOfRequests::of(REQUESTS_A_SECOND_OF_A_PROJECT, Instant::now());
                    self.0
                        .insert(*project, ProjectTakingEvents { token, allowance });
                }
            }
        }
    }

    fn the_project_of(&mut self, token: &str) -> Option<(Uuid, &mut AllowanceOfRequests)> {
        let token = DigestOfAToken::of(token);
        self.0
            .iter_mut()
            .find(|(_, taking)| taking.token == token)
            .map(|(project, taking)| (*project, &mut taking.allowance))
    }
}

#[derive(Clone)]
struct EventRequestsAnswered {
    projects_taking_events: Arc<Mutex<ProjectsTakingEvents>>,
    external_controls: Weak<ExternalControlsOfThisRuntime>,
}

/// The listener being served on a task of its own. Dropping it ends every connection.
pub(super) struct EventRequestsServed {
    at: SocketAddrV4,
    serving: JoinHandle<()>,
}

impl EventRequestsServed {
    pub(super) fn serve(
        listener: TcpListener,
        at: SocketAddrV4,
        projects_taking_events: Arc<Mutex<ProjectsTakingEvents>>,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) -> Self {
        let router = axum::Router::new()
            .route("/events/{name}", post(take_the_event))
            .with_state(EventRequestsAnswered {
                projects_taking_events,
                external_controls: Arc::downgrade(external_controls),
            });
        let stopping = external_controls.local_api_stopping_token.clone();
        Self {
            at,
            serving: tokio::spawn(async move {
                tokio::select! {
                    () = answer_each_connection(listener, router) => {}
                    () = stopping.cancelled() => {}
                }
            }),
        }
    }

    pub(super) fn is_served_at(&self, at: SocketAddrV4) -> bool {
        self.at == at && !self.serving.is_finished()
    }

    pub(super) async fn let_go_of_the_port(mut self) {
        self.serving.abort();
        let _ = (&mut self.serving).await;
    }
}

impl Drop for EventRequestsServed {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// Dropped with the connections it holds, which ends each.
async fn answer_each_connection(listener: TcpListener, router: axum::Router) {
    let connections_by_machine = Arc::new(Mutex::new(ConnectionsByMachine::default()));
    let mut connections = JoinSet::new();
    loop {
        while connections.try_join_next().is_some() {}
        let (stream, machine) = match listener.accept().await {
            Ok((stream, sender)) => (stream, sender.ip()),
            Err(failure) => {
                tracing::debug!("a connection that sends an event was not accepted: {failure}");
                tokio::time::sleep(ACCEPTS_AGAIN_AFTER).await;
                continue;
            }
        };
        if connections.len() >= MOST_CONNECTIONS_OPEN
            || !connections_by_machine
                .lock()
                .takes_one_from(machine, Instant::now())
        {
            continue;
        }
        let open = ConnectionOpen {
            machine,
            connections_by_machine: Arc::clone(&connections_by_machine),
        };
        connections.spawn(answer_one_request(stream, router.clone(), open));
    }
}

/// A connection counted open until this is dropped.
struct ConnectionOpen {
    machine: IpAddr,
    connections_by_machine: Arc<Mutex<ConnectionsByMachine>>,
}

impl Drop for ConnectionOpen {
    fn drop(&mut self) {
        self.connections_by_machine.lock().one_closed(self.machine);
    }
}

async fn answer_one_request(stream: TcpStream, router: axum::Router, _open: ConnectionOpen) {
    let answered = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(A_REQUEST_ENDS_WITHIN)
        .max_buf_size(MOST_BYTES_OF_A_REQUEST_HEAD)
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), TowerToHyperService::new(router));
    match tokio::time::timeout(A_REQUEST_ENDS_WITHIN, answered).await {
        Ok(Ok(())) => {}
        Ok(Err(failure)) => tracing::debug!("a request that sends an event failed: {failure}"),
        Err(_) => tracing::debug!("a request that sends an event took too long"),
    }
}

async fn take_the_event(
    State(answered): State<EventRequestsAnswered>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let project = {
        let mut projects = answered.projects_taking_events.lock();
        let Some((project, allowance)) =
            the_bearer_token_in(&headers).and_then(|token| projects.the_project_of(token))
        else {
            return (
                StatusCode::UNAUTHORIZED,
                [(WWW_AUTHENTICATE, "Bearer")],
                "send the project's token as `Authorization: Bearer <token>`",
            )
                .into_response();
        };
        if !allowance.takes_one(Instant::now()) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                "the project takes no more events this second",
            )
                .into_response();
        }
        project
    };
    let Some(external_controls) = answered.external_controls.upgrade() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let asked = name.clone();
    // Off the async workers, as it waits while moves are applied.
    let listened_for = tokio::task::spawn_blocking({
        let external_controls = Arc::clone(&external_controls);
        move || external_controls.whether_an_event_is_listened_for(project, &asked)
    })
    .await;
    match listened_for {
        Ok(WhetherAnEventIsListenedFor::Yes) => {
            external_controls.take_a_move(
                ExternalControlMove {
                    control: ExternalControl::Event { name },
                    position: 1.0,
                    is_a_press_with_no_release: true,
                    source: None,
                },
                Some(project),
            );
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(WhetherAnEventIsListenedFor::No) => (
            StatusCode::NOT_FOUND,
            "the project listens for no event of that name",
        )
            .into_response(),
        Ok(WhetherAnEventIsListenedFor::TheProjectIsNotOpen) => {
            (StatusCode::CONFLICT, "the project is not open").into_response()
        }
        Err(panicked) => {
            tracing::error!("whether an event is listened for was not read: {panicked}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn the_bearer_token_in(headers: &HeaderMap) -> Option<&str> {
    let (scheme, token) = headers.get(AUTHORIZATION)?.to_str().ok()?.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then_some(token.trim())
}
