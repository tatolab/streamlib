// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::VecDeque;
use std::convert::Infallible;
use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::time::Duration;

use streamlib_runtime_client_contract::windows_named_pipe_stream::{
    NamedPipeListener, NamedPipeStream,
};

/// How long a node waits for the host to take its connection.
const LONGEST_WAIT_FOR_THE_HOST_TO_TAKE_A_CONNECTION: Duration = Duration::from_secs(5);

/// How long one wait for a node lasts before the host waits again.
const ONE_WAIT_FOR_A_NODE: Duration = Duration::from_secs(60 * 60);

/// One end of a tab's connection.
pub type TabConnection = NamedPipeStream;

/// No message lends a descriptor over a named pipe.
pub type DescriptorLentToAMessage = Infallible;

/// No message brings a descriptor over a named pipe.
pub type DescriptorAMessageBrought = Infallible;

/// Connect to the browser host listening at `endpoint`.
pub fn connect_to_the_browser_host(endpoint: &Path) -> io::Result<TabConnection> {
    NamedPipeStream::connect_once_an_instance_is_free(
        endpoint,
        LONGEST_WAIT_FOR_THE_HOST_TO_TAKE_A_CONNECTION,
    )
}

/// The host's end, taking tab connections at one pipe path on the thread that
/// bound it.
pub struct TabConnectionListener(NamedPipeListener);

impl TabConnectionListener {
    /// Listen at `endpoint`, where nodes may still be connected to a host that ended.
    pub fn bind(endpoint: &Path) -> io::Result<Self> {
        NamedPipeListener::bind_in_the_place_of_a_server_that_ended(endpoint).map(Self)
    }

    /// The next node's connection.
    pub fn accept(&mut self) -> io::Result<TabConnection> {
        loop {
            if let Some(connection) = self.0.accept_within(ONE_WAIT_FOR_A_NODE)? {
                return Ok(connection);
            }
        }
    }
}

/// Both ends of a new connection.
#[cfg(any(test, feature = "test-support"))]
pub fn a_pair_of_tab_connections() -> io::Result<(TabConnection, TabConnection)> {
    NamedPipeStream::pair()
}

pub(crate) fn shut_down_both_ways(connection: &TabConnection) {
    connection.shut_down_both_ways();
}

pub(crate) fn send_with_descriptors(
    connection: &mut TabConnection,
    bytes: &[u8],
    descriptors: &[DescriptorLentToAMessage],
) -> io::Result<usize> {
    match descriptors.first() {
        Some(never) => match *never {},
        None => connection.write(bytes),
    }
}

pub(crate) fn receive_with_descriptors(
    connection: &mut TabConnection,
    buffer: &mut [u8],
    _received_descriptors: &mut VecDeque<DescriptorAMessageBrought>,
) -> io::Result<usize> {
    connection.read(buffer)
}
