// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! No channel yet: attaching one is refused by name, so no helper process starts.

use std::convert::Infallible;
use std::io::{Read, Result as IoResult, Write};
use std::net::Shutdown;
use std::process::Command;
use std::time::Duration;

use super::EscalateTransportParentEnds;
use crate::core::error::{Error, Result};

/// One duplex channel to a helper process. None can exist.
#[derive(Debug)]
pub(crate) struct HelperProcessStream(Infallible);

impl HelperProcessStream {
    pub(crate) fn try_clone(&self) -> IoResult<Self> {
        match self.0 {}
    }

    pub(crate) fn shutdown(&self, _how: Shutdown) -> IoResult<()> {
        match self.0 {}
    }

    pub(crate) fn set_write_timeout(&self, _timeout: Option<Duration>) -> IoResult<()> {
        match self.0 {}
    }

    pub(crate) fn set_read_timeout(&self, _timeout: Option<Duration>) -> IoResult<()> {
        match self.0 {}
    }
}

impl Read for HelperProcessStream {
    fn read(&mut self, _buffer: &mut [u8]) -> IoResult<usize> {
        match self.0 {}
    }
}

impl Write for HelperProcessStream {
    fn write(&mut self, _bytes: &[u8]) -> IoResult<usize> {
        match self.0 {}
    }

    fn flush(&mut self) -> IoResult<()> {
        match self.0 {}
    }
}

/// The transport a helper process would be started with. None can exist.
pub(crate) struct EscalateTransport(Infallible);

impl EscalateTransport {
    /// Refused: the engine has no channel to a helper process here.
    pub(crate) fn attach(_command: &mut Command) -> Result<Self> {
        Err(Error::NotSupported(
            "running a node in a process of its own is not supported on Windows yet".into(),
        ))
    }

    pub(crate) fn release_child_end(&mut self) {
        match self.0 {}
    }

    pub(crate) fn into_parent_ends(self) -> EscalateTransportParentEnds {
        match self.0 {}
    }
}
