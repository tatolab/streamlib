// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The channels as socketpairs, whose child ends the helper inherits.

use std::os::unix::io::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

use super::super::{ESCALATE_FD_ENV, NATIVE_ESCALATE_FD_ENV};
use super::EscalateTransportParentEnds;
use crate::core::error::{Error, Result};

/// One duplex channel to a helper process.
pub(crate) type HelperProcessStream = std::os::unix::net::UnixStream;

/// Shut `stream` down for every holder of this end, ending each read and write under way.
pub(crate) fn shut_down_both_ways(stream: &HelperProcessStream) {
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// Nothing to wait for: the helper inherits its end open, and what is written to it before it
/// reads is held for it.
pub(crate) fn wait_until_the_helper_opens_its_end(
    _stream: &HelperProcessStream,
    _longest_wait: std::time::Duration,
) -> std::io::Result<()> {
    Ok(())
}

/// Socketpair-backed escalate IPC transport: the bridge socket the subprocess
/// inherits via [`ESCALATE_FD_ENV`], and the native escalate socket it
/// inherits via [`NATIVE_ESCALATE_FD_ENV`].
pub(crate) struct EscalateTransport {
    parent_end: HelperProcessStream,
    native_escalate_parent_end: HelperProcessStream,
    /// Kept alive so the child fds stay open across `Command::spawn`. The
    /// caller drops them after spawn so only the subprocess holds the child
    /// ends.
    child_ends: Option<(HelperProcessStream, HelperProcessStream)>,
}

impl EscalateTransport {
    /// Create both socketpairs, register `pre_exec` on `command` to clear
    /// `FD_CLOEXEC` on each child-end fd, and name them in the command's
    /// environment.
    ///
    /// After `command.spawn()`, call [`Self::release_child_end`] so only
    /// the subprocess retains the child-side fds.
    pub(crate) fn attach(command: &mut Command) -> Result<Self> {
        let (parent_end, child_end) = HelperProcessStream::pair()
            .map_err(|e| Error::Runtime(format!("failed to create escalate socketpair: {e}")))?;
        let (native_escalate_parent_end, native_escalate_child_end) = HelperProcessStream::pair()
            .map_err(|e| {
            Error::Runtime(format!("failed to create native escalate socketpair: {e}"))
        })?;

        let child_fds: [RawFd; 2] = [child_end.as_raw_fd(), native_escalate_child_end.as_raw_fd()];

        // Clear FD_CLOEXEC on the child-end fds between fork and exec so
        // the execed subprocess inherits them. `fcntl` is async-signal-safe
        // so it's legal to call from `pre_exec`.
        unsafe {
            command.pre_exec(move || {
                for child_fd in child_fds {
                    let flags = libc::fcntl(child_fd, libc::F_GETFD);
                    if flags < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let rc = libc::fcntl(child_fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
                    if rc < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }

        command.env(ESCALATE_FD_ENV, child_fds[0].to_string());
        command.env(NATIVE_ESCALATE_FD_ENV, child_fds[1].to_string());

        Ok(Self {
            parent_end,
            native_escalate_parent_end,
            child_ends: Some((child_end, native_escalate_child_end)),
        })
    }

    /// Drop the parent's references to the child-end fds. Call this after
    /// `command.spawn()` succeeds so only the subprocess keeps them open.
    pub(crate) fn release_child_end(&mut self, _child: &Child) {
        self.child_ends.take();
    }

    /// Consume the transport and return the parent-side sockets.
    pub(crate) fn into_parent_ends(mut self) -> EscalateTransportParentEnds {
        self.child_ends.take();
        EscalateTransportParentEnds {
            bridge: self.parent_end,
            native_escalate: self.native_escalate_parent_end,
        }
    }
}
