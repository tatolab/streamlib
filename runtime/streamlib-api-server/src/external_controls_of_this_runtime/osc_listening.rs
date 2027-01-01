// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Listening for OSC messages over UDP, off until a person turns it on.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use streamlib_external_control_devices::the_moves_an_osc_packet_holds;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    DEFAULT_OSC_PORT, OscListeningOnTheWire,
};
use streamlib_runtime_client_contract::owner_only_file_written_whole::write_an_owner_only_file_whole;
use tokio::net::UdpSocket;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::ExternalControlsOfThisRuntime;

/// The most bytes one UDP datagram carries.
const LARGEST_DATAGRAM_BYTES: usize = 65_535;

/// Why OSC messages are not listened for as asked.
#[derive(Debug, thiserror::Error)]
pub(crate) enum OscNotListenedFor {
    #[error("port 0 names no port")]
    PortZero,
    #[error("OSC messages cannot be listened for on UDP port {port}: {failure}")]
    PortNotListenedOn { port: u16, failure: std::io::Error },
    #[error("whether OSC is listened for could not be kept in {path}: {failure}")]
    NotKept {
        path: PathBuf,
        failure: std::io::Error,
    },
}

/// What `set_osc_listening` asks for, each left as it was when absent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OscListeningAsked {
    pub(crate) listening: bool,
    pub(crate) port: Option<u16>,
    pub(crate) from_other_machines: Option<bool>,
}

/// Whether OSC was asked for, and the socket heard while it is.
pub(super) struct OscListening {
    kept_at: Option<PathBuf>,
    asked_for: OscListeningOnTheWire,
    socket_heard: Option<OscSocketHeard>,
}

impl OscListening {
    /// As the file at `kept_at` says it was left, listening for nothing yet.
    pub(super) fn kept_at(kept_at: Option<PathBuf>) -> Self {
        Self {
            asked_for: kept_at
                .as_deref()
                .and_then(the_osc_listening_kept_in)
                .unwrap_or(OscListeningOnTheWire {
                    listening: false,
                    port: DEFAULT_OSC_PORT,
                    from_other_machines: false,
                    not_listening_because: None,
                }),
            kept_at,
            socket_heard: None,
        }
    }

    #[cfg(test)]
    pub(super) fn is_listening(&self) -> bool {
        self.socket_heard
            .as_ref()
            .is_some_and(|heard| heard.ended_because.get().is_none())
    }

    pub(super) fn on_the_wire(&self) -> OscListeningOnTheWire {
        let ended_because = self
            .socket_heard
            .as_ref()
            .and_then(|heard| heard.ended_because.get().cloned());
        OscListeningOnTheWire {
            not_listening_because: ended_because
                .or_else(|| self.asked_for.not_listening_because.clone()),
            ..self.asked_for.clone()
        }
    }

    pub(super) async fn listen_as_it_was_left(
        &mut self,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) {
        if let Err(not_listened_for) = self.hear_what_is_asked_for(external_controls).await {
            tracing::warn!("{not_listened_for}");
            self.asked_for.not_listening_because = Some(not_listened_for.to_string());
        }
    }

    pub(super) async fn change_to(
        &mut self,
        OscListeningAsked {
            listening,
            port,
            from_other_machines,
        }: OscListeningAsked,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) -> Result<(), OscNotListenedFor> {
        if port == Some(0) {
            return Err(OscNotListenedFor::PortZero);
        }
        let asked_for = OscListeningOnTheWire {
            listening,
            port: port.unwrap_or(self.asked_for.port),
            from_other_machines: from_other_machines.unwrap_or(self.asked_for.from_other_machines),
            not_listening_because: None,
        };
        let as_it_was = std::mem::replace(&mut self.asked_for, asked_for);
        let changed = match self.hear_what_is_asked_for(external_controls).await {
            Ok(()) => self.keep_what_is_asked_for(),
            Err(not_listened_for) => Err(not_listened_for),
        };
        if changed.is_err() {
            self.asked_for = OscListeningOnTheWire {
                not_listening_because: None,
                ..as_it_was
            };
            self.listen_as_it_was_left(external_controls).await;
        }
        changed
    }

    /// Let go of the socket heard, and hear the one asked for, if any.
    async fn hear_what_is_asked_for(
        &mut self,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
    ) -> Result<(), OscNotListenedFor> {
        self.asked_for.not_listening_because = None;
        if let Some(heard) = self.socket_heard.take() {
            heard.let_go_of_the_port().await;
        }
        if !self.asked_for.listening {
            return Ok(());
        }
        let port = self.asked_for.port;
        let from = if self.asked_for.from_other_machines {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let socket = UdpSocket::bind(SocketAddrV4::new(from, port))
            .await
            .map_err(|failure| OscNotListenedFor::PortNotListenedOn { port, failure })?;
        tracing::info!("Listening for OSC messages on {from}:{port}");
        self.socket_heard = Some(OscSocketHeard::hear(socket, external_controls));
        Ok(())
    }

    fn keep_what_is_asked_for(&self) -> Result<(), OscNotListenedFor> {
        let Some(path) = &self.kept_at else {
            return Ok(());
        };
        serde_json::to_vec_pretty(&self.asked_for)
            .map_err(std::io::Error::from)
            .and_then(|asked_for| write_an_owner_only_file_whole(path, &asked_for))
            .map_err(|failure| OscNotListenedFor::NotKept {
                path: path.clone(),
                failure,
            })
    }
}

/// What the file at `path` says, when there is one that reads.
fn the_osc_listening_kept_in(path: &Path) -> Option<OscListeningOnTheWire> {
    let kept = match std::fs::read(path) {
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => return None,
        read => read.and_then(|kept| serde_json::from_slice(&kept).map_err(std::io::Error::from)),
    };
    kept.inspect_err(|failure| {
        tracing::warn!(
            "{} does not read, so OSC messages are not listened for until it is turned on again: \
             {failure}",
            path.display()
        );
    })
    .ok()
}

/// A socket heard on a task of its own, until this is dropped.
struct OscSocketHeard {
    hearing: JoinHandle<()>,
    ended_because: Arc<OnceLock<String>>,
}

impl OscSocketHeard {
    fn hear(socket: UdpSocket, external_controls: &Arc<ExternalControlsOfThisRuntime>) -> Self {
        let ended_because = Arc::new(OnceLock::new());
        Self {
            hearing: tokio::spawn(hear_the_osc_socket(
                socket,
                Arc::downgrade(external_controls),
                external_controls.local_api_stopping_token.clone(),
                Arc::clone(&ended_because),
            )),
            ended_because,
        }
    }

    async fn let_go_of_the_port(mut self) {
        self.hearing.abort();
        let _ = (&mut self.hearing).await;
    }
}

impl Drop for OscSocketHeard {
    fn drop(&mut self) {
        self.hearing.abort();
    }
}

/// Take every move the packets sent to `socket` hold to `external_controls`.
async fn hear_the_osc_socket(
    socket: UdpSocket,
    external_controls: Weak<ExternalControlsOfThisRuntime>,
    local_api_stopping_token: CancellationToken,
    ended_because: Arc<OnceLock<String>>,
) {
    let mut datagram = vec![0; LARGEST_DATAGRAM_BYTES];
    loop {
        let received = tokio::select! {
            received = socket.recv_from(&mut datagram) => received,
            () = local_api_stopping_token.cancelled() => return,
        };
        let bytes = match received {
            Ok((bytes, _sender)) => bytes,
            Err(failure) => {
                tracing::warn!("OSC messages are no longer listened for: {failure}");
                let _ = ended_because.set(format!("the socket failed: {failure}"));
                return;
            }
        };
        let Some(external_controls) = external_controls.upgrade() else {
            return;
        };
        match the_moves_an_osc_packet_holds(&datagram[..bytes]) {
            Ok(moves) => {
                for moved in moves {
                    external_controls.take_a_move(moved, None);
                }
            }
            Err(refused) => tracing::debug!("An OSC packet was not read: {refused}"),
        }
    }
}
