// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Taking a project's named events from other programs over HTTP, off until a person turns it on
//! for that project, and only from a program that holds the project's token. It serves nothing
//! else, and shares nothing with the local API, which has no credential.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DEFAULT_REMOTE_EVENTS_PORT, RemoteEventsOnTheWire, SetRemoteEventsToolResult,
};
use streamlib_runtime_client_contract::owner_only_file_written_whole::write_an_owner_only_file_whole;
use tokio::net::TcpListener;
use uuid::Uuid;

use super::ExternalControlsOfThisRuntime;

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

/// What `set_remote_events` asks for of one project; the port and who reaches it are every
/// project's, each left as it was when absent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RemoteEventsAsked {
    pub(crate) taking: bool,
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
    /// Each project that takes events, with its token.
    projects: BTreeMap<Uuid, String>,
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
}

impl RemoteEvents {
    /// As the file at `kept_at` says it was left, taking nothing yet.
    pub(super) fn kept_at(kept_at: Option<PathBuf>) -> Self {
        Self {
            asked_for: kept_at
                .as_deref()
                .and_then(the_remote_events_kept_in)
                .unwrap_or_default(),
            kept_at,
            projects_taking_events: Arc::default(),
            served: None,
            not_taking_because: None,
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

    /// Change what `project` takes. Refused, everything is left as it was.
    pub(super) async fn change_to(
        &mut self,
        project: Uuid,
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
        if !asked.taking {
            self.asked_for.projects.remove(&project);
        } else if asked.replace_token || !self.asked_for.projects.contains_key(&project) {
            self.asked_for.projects.insert(project, a_new_token());
        }
        let changed = match self.serve_what_is_asked_for(external_controls).await {
            Ok(()) => self.keep_what_is_asked_for(),
            Err(not_taken) => Err(not_taken),
        };
        if let Err(not_taken) = changed {
            self.asked_for = as_it_was;
            // Turned off is off for this run, kept or not.
            if !asked.taking {
                self.asked_for.projects.remove(&project);
            }
            self.take_them_as_it_was_left(external_controls).await;
            return Err(not_taken);
        }
        Ok(SetRemoteEventsToolResult {
            remote_events: self.on_the_wire(project),
            token: self.asked_for.projects.get(&project).cloned(),
        })
    }

    /// Take the events of the projects asked for, on the port asked for while there is one.
    async fn serve_what_is_asked_for(
        &mut self,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) -> Result<(), RemoteEventsNotTaken> {
        self.not_taking_because = None;
        // First, so a token taken away is refused from here on.
        self.projects_taking_events
            .lock()
            .take_only(&self.asked_for.projects);
        let at = SocketAddrV4::new(
            if self.asked_for.from_other_machines {
                Ipv4Addr::UNSPECIFIED
            } else {
                Ipv4Addr::LOCALHOST
            },
            self.asked_for.port,
        );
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
        serde_json::to_vec_pretty(&self.asked_for)
            .map_err(std::io::Error::from)
            .and_then(|asked_for| write_an_owner_only_file_whole(path, &asked_for))
            .map_err(|failure| RemoteEventsNotTaken::NotKept {
                path: path.clone(),
                failure,
            })
    }
}

/// 244 bits from the system's source of randomness.
fn a_new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// What the file at `path` says, when there is one that reads.
fn the_remote_events_kept_in(path: &Path) -> Option<RemoteEventsKept> {
    let kept = match std::fs::read(path) {
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => return None,
        read => read.and_then(|kept| serde_json::from_slice(&kept).map_err(std::io::Error::from)),
    };
    kept.inspect_err(|failure| {
        tracing::warn!(
            "{} does not read, so no project takes events from other programs until it is turned \
             on again: {failure}",
            path.display()
        );
    })
    .ok()
}
