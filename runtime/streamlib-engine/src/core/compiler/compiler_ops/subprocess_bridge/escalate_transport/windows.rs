// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The channels as named pipes, whose paths the helper is given and connects to.

use std::os::windows::io::AsHandle as _;
use std::path::PathBuf;
use std::process::{Child, Command};

use super::super::{ESCALATE_FD_ENV, NATIVE_ESCALATE_FD_ENV};
use super::EscalateTransportParentEnds;
use crate::core::error::{Error, Result};

/// One duplex channel to a helper process.
pub(crate) type HelperProcessStream =
    streamlib_runtime_client_contract::windows_named_pipe_stream::NamedPipeStream;

/// Close `stream` for every holder of this end, ending each read and write under way.
pub(crate) fn shut_down_both_ways(stream: &HelperProcessStream) {
    stream.shut_down_both_ways();
}

/// Wait up to `longest_wait` for the helper to connect, failing with
/// [`std::io::ErrorKind::TimedOut`] while it has not and with another kind once it never will.
pub(crate) fn wait_until_the_helper_opens_its_end(
    stream: &HelperProcessStream,
    longest_wait: std::time::Duration,
) -> std::io::Result<()> {
    stream.wait_until_the_client_connects(longest_wait)
}

/// The two named pipes a helper connects to, named to it in [`ESCALATE_FD_ENV`] and
/// [`NATIVE_ESCALATE_FD_ENV`].
pub(crate) struct EscalateTransport {
    parent_ends: EscalateTransportParentEnds,
}

impl EscalateTransport {
    /// Serve both pipes and name them in the command's environment.
    ///
    /// After `command.spawn()`, call [`Self::release_child_end`] so a helper that ends before it
    /// connects reads as gone.
    pub(crate) fn attach(command: &mut Command) -> Result<Self> {
        let (bridge, bridge_path) = serve_a_pipe_to_the_helper("escalate")?;
        let (native_escalate, native_escalate_path) =
            serve_a_pipe_to_the_helper("native escalate")?;
        command.env(ESCALATE_FD_ENV, bridge_path);
        command.env(NATIVE_ESCALATE_FD_ENV, native_escalate_path);
        Ok(Self {
            parent_ends: EscalateTransportParentEnds {
                bridge,
                native_escalate,
            },
        })
    }

    /// Wait for `child` to connect only while it runs.
    pub(crate) fn release_child_end(&mut self, child: &Child) {
        for stream in [&self.parent_ends.bridge, &self.parent_ends.native_escalate] {
            let only_while_the_child_runs = child
                .as_handle()
                .try_clone_to_owned()
                .and_then(|process| stream.wait_for_a_client_only_while_this_process_runs(process));
            if let Err(not_watched) = only_while_the_child_runs {
                tracing::warn!(
                    "helper process {} is not noticed gone if it ends before it connects to its \
                     parent: {not_watched}",
                    child.id()
                );
            }
        }
    }

    /// Consume the transport and return the parent-side pipes.
    pub(crate) fn into_parent_ends(self) -> EscalateTransportParentEnds {
        self.parent_ends
    }
}

fn serve_a_pipe_to_the_helper(channel: &str) -> Result<(HelperProcessStream, PathBuf)> {
    HelperProcessStream::serve_to_one_client().map_err(|not_served| {
        Error::Runtime(format!("failed to serve the {channel} pipe: {not_served}"))
    })
}
