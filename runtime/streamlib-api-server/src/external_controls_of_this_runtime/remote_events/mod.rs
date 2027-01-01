// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Taking a project's named events from other programs over HTTP, off until a person turns it on
//! for that project, and only from a program that holds the project's token. It serves nothing
//! else, and shares nothing with the local API, which has no credential.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DEFAULT_REMOTE_EVENTS_PORT, RemoteEventsOnTheWire, SetRemoteEventsToolResult,
};
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;
use tokio::net::TcpListener;
use uuid::Uuid;

use super::ExternalControlsOfThisRuntime;
use super::settings_kept_in_a_file::{keep_in, the_address_listened_on, what_is_kept_in};

mod allowance_of_requests;
mod event_requests_served;
#[cfg(test)]
mod tests;

use event_requests_served::{EventRequestsServed, ProjectsTakingEvents};

/// Why a project's events are not taken as asked.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RemoteEventsNotTaken {
    #[error("port 0 names no port")]
    PortZero,
    #[error("events cannot be taken on TCP port {port}: {failure}")]
    PortNotListenedOn { port: u16, failure: std::io::Error },
    #[error("whether events are taken could not be kept in {path}: {failure}")]
    NotKept {
        path: PathBuf,
        failure: std::io::Error,
    },
}

/// What `set_remote_events` asks for as it turns a project on; the port and who reaches it are every
/// project's, each left as it was when absent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RemoteEventsAsked {
    pub(crate) port: Option<u16>,
    pub(crate) from_other_machines: Option<bool>,
    pub(crate) replace_token: bool,
}

/// What is kept from one run to the next, in a file its owner alone reads: on this machine and
/// never in a project, whose files are shared.
#[derive(Clone, Serialize, Deserialize)]
struct RemoteEventsKept {
    port: u16,
    from_other_machines: bool,
    projects: BTreeMap<Uuid, ProjectKept>,
}

/// A project that takes events.
#[derive(Clone, Serialize, Deserialize)]
struct ProjectKept {
    token: String,
    /// Where it was as it was turned on, every link resolved, so it can be turned off once it is
    /// there no more.
    project_directory: PathBuf,
}

impl Default for RemoteEventsKept {
    fn default() -> Self {
        Self {
            port: DEFAULT_REMOTE_EVENTS_PORT,
            from_other_machines: false,
            projects: BTreeMap::new(),
        }
    }
}

/// Which projects take events, and the port they are taken on while one does.
pub(super) struct RemoteEvents {
    kept_at: Option<PathBuf>,
    asked_for: RemoteEventsKept,
    projects_taking_events: Arc<Mutex<ProjectsTakingEvents>>,
    served: Option<EventRequestsServed>,
    not_taking_because: Option<String>,
    /// Whether the file still says a project takes events that was turned off.
    a_turn_off_is_not_kept: bool,
}

impl RemoteEvents {
    /// As the file at `kept_at` says it was left, taking nothing yet.
    pub(super) fn kept_at(kept_at: Option<PathBuf>) -> Self {
        Self {
            asked_for: kept_at
                .as_deref()
                .and_then(|path| {
                    what_is_kept_in(
                        path,
                        "no project takes events from other programs until it is turned on again",
                    )
                })
                .unwrap_or_default(),
            kept_at,
            projects_taking_events: Arc::default(),
            served: None,
            not_taking_because: None,
            a_turn_off_is_not_kept: false,
        }
    }

    pub(super) fn on_the_wire(&self, project: Uuid) -> RemoteEventsOnTheWire {
        let taking = self.asked_for.projects.contains_key(&project);
        RemoteEventsOnTheWire {
            taking,
            port: self.asked_for.port,
            from_other_machines: self.asked_for.from_other_machines,
            not_taking_because: self.not_taking_because.clone().filter(|_| taking),
        }
    }

    pub(super) async fn take_them_as_it_was_left(
        &mut self,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) {
        if let Err(not_taken) = self.serve_what_is_asked_for(external_controls).await {
            tracing::warn!("{not_taken}");
            self.not_taking_because = Some(not_taken.to_string());
        }
    }

    /// The project that takes events and was last at `project_directory`.
    pub(super) fn the_project_last_at(&self, project_directory: &Path) -> Option<Uuid> {
        self.asked_for
            .projects
            .iter()
            .find(|(_, taking)| taking.project_directory == project_directory)
            .map(|(project, _)| *project)
    }

    /// Take the events of `project`, at `project_directory`, as `asked`. Refused, everything is
    /// left as it was.
    pub(super) async fn turn_on(
        &mut self,
        project: Uuid,
        project_directory: PathBuf,
        asked: RemoteEventsAsked,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) -> Result<SetRemoteEventsToolResult, RemoteEventsNotTaken> {
        if asked.port == Some(0) {
            return Err(RemoteEventsNotTaken::PortZero);
        }
        let as_it_was = self.asked_for.clone();
        self.asked_for.port = asked.port.unwrap_or(as_it_was.port);
        self.asked_for.from_other_machines = asked
            .from_other_machines
            .unwrap_or(as_it_was.from_other_machines);
        let token = as_it_was
            .projects
            .get(&project)
            .filter(|_| !asked.replace_token)
            .map_or_else(a_new_token, |taking| taking.token.clone());
        self.asked_for.projects.insert(
            project,
            ProjectKept {
                token: token.clone(),
                project_directory: resolve_every_link_in(&project_directory)
                    .unwrap_or(project_directory),
            },
        );
        let changed = match self.serve_what_is_asked_for(external_controls).await {
            Ok(()) => self.keep_what_is_asked_for(),
            Err(not_taken) => Err(not_taken),
        };
        if let Err(not_taken) = changed {
            self.asked_for = as_it_was;
            self.take_them_as_it_was_left(external_controls).await;
            return Err(not_taken);
        }
        self.a_turn_off_is_not_kept = false;
        Ok(SetRemoteEventsToolResult {
            remote_events: self.on_the_wire(project),
            token: Some(token),
        })
    }

    /// Take no event of `project` from here on, whatever becomes of the others' port. Once no
    /// project takes any, other machines are let in only when asked for again. Refused, it is off
    /// for this run alone, until it is turned off once more and kept.
    pub(super) async fn turn_off(
        &mut self,
        project: Uuid,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) -> Result<SetRemoteEventsToolResult, RemoteEventsNotTaken> {
        let was_taking = self.asked_for.projects.remove(&project).is_some();
        if self.asked_for.projects.is_empty() {
            self.asked_for.from_other_machines = false;
        }
        self.take_them_as_it_was_left(external_controls).await;
        if was_taking || self.a_turn_off_is_not_kept {
            self.a_turn_off_is_not_kept = true;
            self.keep_what_is_asked_for()?;
            self.a_turn_off_is_not_kept = false;
        }
        Ok(SetRemoteEventsToolResult {
            remote_events: self.on_the_wire(project),
            token: None,
        })
    }

    /// Take the events of the projects asked for, on the port asked for while there is one.
    async fn serve_what_is_asked_for(
        &mut self,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) -> Result<(), RemoteEventsNotTaken> {
        self.not_taking_because = None;
        // First, so a token taken away is refused from here on.
        self.projects_taking_events.lock().take_only(
            self.asked_for
                .projects
                .iter()
                .map(|(project, taking)| (*project, taking.token.as_str())),
        );
        let at = the_address_listened_on(self.asked_for.port, self.asked_for.from_other_machines);
        let wanted = !self.asked_for.projects.is_empty();
        if wanted
            && self
                .served
                .as_ref()
                .is_some_and(|served| served.is_served_at(at))
        {
            return Ok(());
        }
        if let Some(served) = self.served.take() {
            served.let_go_of_the_port().await;
        }
        if !wanted {
            return Ok(());
        }
        let listener = TcpListener::bind(at).await.map_err(|failure| {
            RemoteEventsNotTaken::PortNotListenedOn {
                port: at.port(),
                failure,
            }
        })?;
        tracing::info!("Taking the named events of projects on http://{at}/events/");
        self.served = Some(EventRequestsServed::serve(
            listener,
            at,
            Arc::clone(&self.projects_taking_events),
            external_controls,
        ));
        Ok(())
    }

    fn keep_what_is_asked_for(&self) -> Result<(), RemoteEventsNotTaken> {
        let Some(path) = &self.kept_at else {
            return Ok(());
        };
        keep_in(path, &self.asked_for).map_err(|failure| RemoteEventsNotTaken::NotKept {
            path: path.clone(),
            failure,
        })
    }
}

/// 244 bits from the system's source of randomness.
fn a_new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
