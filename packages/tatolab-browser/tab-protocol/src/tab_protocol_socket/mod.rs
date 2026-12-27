// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Length-prefixed msgpack messages over one [`TabConnection`], with the
//! descriptors a message carries.

use std::collections::VecDeque;
use std::io::Write;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::tab_connection::{
    DescriptorAMessageBrought, DescriptorLentToAMessage, TabConnection, receive_with_descriptors,
    send_with_descriptors, shut_down_both_ways,
};

/// The longest one message may be, room for one 3840×2160 RGBA page input
/// frame; a longer length prefix ends the connection.
pub const MOST_TAB_PROTOCOL_MESSAGE_BYTES: usize = 40 * 1024 * 1024;

const LENGTH_PREFIX_BYTES: usize = 4;

/// Why a message did not cross the socket.
#[derive(Debug)]
pub enum TabProtocolSocketFailure {
    /// The peer closed the connection between messages.
    Ended,
    Io(std::io::Error),
    Encoding(String),
    /// A message named more descriptors than arrived with it.
    MissingDescriptor,
}

impl std::fmt::Display for TabProtocolSocketFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ended => formatter.write_str("the connection ended"),
            Self::Io(failure) => write!(formatter, "{failure}"),
            Self::Encoding(failure) => write!(formatter, "a message did not decode: {failure}"),
            Self::MissingDescriptor => {
                formatter.write_str("a message arrived without the descriptor it carries")
            }
        }
    }
}

impl std::error::Error for TabProtocolSocketFailure {}

impl From<std::io::Error> for TabProtocolSocketFailure {
    fn from(failure: std::io::Error) -> Self {
        Self::Io(failure)
    }
}

/// The sending side of a tab connection.
pub struct TabProtocolMessageWriter {
    socket: TabConnection,
    longest_send: Option<Duration>,
}

impl TabProtocolMessageWriter {
    pub fn over(socket: TabConnection) -> Self {
        Self {
            socket,
            longest_send: None,
        }
    }

    /// Fail any send not finished within `longest_send`, however the peer drains it.
    pub fn sending_within(mut self, longest_send: Duration) -> Self {
        self.longest_send = Some(longest_send);
        self
    }

    /// Send `message`, with `attached_descriptors` riding on its first byte.
    pub fn send(
        &mut self,
        message: &impl Serialize,
        attached_descriptors: &[DescriptorLentToAMessage],
    ) -> Result<(), TabProtocolSocketFailure> {
        let encoded = rmp_serde::to_vec_named(message)
            .map_err(|failure| TabProtocolSocketFailure::Encoding(failure.to_string()))?;
        if encoded.len() > MOST_TAB_PROTOCOL_MESSAGE_BYTES {
            return Err(TabProtocolSocketFailure::Encoding(format!(
                "a {} byte message is past the {MOST_TAB_PROTOCOL_MESSAGE_BYTES} byte bound",
                encoded.len()
            )));
        }
        let mut framed = Vec::with_capacity(LENGTH_PREFIX_BYTES + encoded.len());
        framed.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
        framed.extend_from_slice(&encoded);
        let send_deadline = self
            .longest_send
            .map(|longest_send| Instant::now() + longest_send);
        let sent = if attached_descriptors.is_empty() {
            0
        } else {
            self.limit_the_next_write_to(send_deadline)?;
            send_with_descriptors(&mut self.socket, &framed, attached_descriptors)?
        };
        let mut unsent = &framed[sent..];
        while !unsent.is_empty() {
            self.limit_the_next_write_to(send_deadline)?;
            match self.socket.write(unsent) {
                Ok(0) => return Err(std::io::Error::from(std::io::ErrorKind::WriteZero).into()),
                Ok(written) => unsent = &unsent[written..],
                Err(failure) if failure.kind() == std::io::ErrorKind::Interrupted => {}
                Err(failure) => return Err(failure.into()),
            }
        }
        Ok(())
    }

    fn limit_the_next_write_to(
        &self,
        send_deadline: Option<Instant>,
    ) -> Result<(), TabProtocolSocketFailure> {
        let Some(send_deadline) = send_deadline else {
            return Ok(());
        };
        let remaining = send_deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
        }
        self.socket.set_write_timeout(Some(remaining))?;
        Ok(())
    }

    /// Shut both directions down, so the peer's reader sees the end.
    pub fn shut_down(&self) {
        shut_down_both_ways(&self.socket);
    }
}

/// The receiving side of a tab connection, keeping the descriptors that
/// arrive until the message carrying them takes them.
pub struct TabProtocolMessageReader {
    socket: TabConnection,
    received_bytes: Vec<u8>,
    received_descriptors: VecDeque<DescriptorAMessageBrought>,
    receive_deadline: Option<Instant>,
}

impl TabProtocolMessageReader {
    pub fn over(socket: TabConnection) -> Self {
        Self {
            socket,
            received_bytes: Vec::new(),
            received_descriptors: VecDeque::new(),
            receive_deadline: None,
        }
    }

    /// The next message, waiting for it.
    pub fn receive<Message: DeserializeOwned>(
        &mut self,
    ) -> Result<Message, TabProtocolSocketFailure> {
        self.receive_deadline = None;
        self.receive_framed()
    }

    /// The next message, failing with a timeout unless all of it arrives
    /// within `longest_wait`, however the peer paces its bytes; the socket
    /// waits without bound again afterwards.
    pub fn receive_within<Message: DeserializeOwned>(
        &mut self,
        longest_wait: Duration,
    ) -> Result<Message, TabProtocolSocketFailure> {
        self.receive_deadline = Some(Instant::now() + longest_wait);
        let received = self.receive_framed();
        self.receive_deadline = None;
        let unbounded_again = self.socket.set_read_timeout(None);
        let received = received?;
        unbounded_again?;
        Ok(received)
    }

    /// Close every descriptor that arrived and no message took.
    pub fn discard_attached_descriptors(&mut self) {
        self.received_descriptors.clear();
    }

    fn receive_framed<Message: DeserializeOwned>(
        &mut self,
    ) -> Result<Message, TabProtocolSocketFailure> {
        self.fill_to(LENGTH_PREFIX_BYTES)?;
        let mut length_prefix = [0u8; LENGTH_PREFIX_BYTES];
        length_prefix.copy_from_slice(&self.received_bytes[..LENGTH_PREFIX_BYTES]);
        let message_length = u32::from_le_bytes(length_prefix) as usize;
        if message_length > MOST_TAB_PROTOCOL_MESSAGE_BYTES {
            return Err(TabProtocolSocketFailure::Encoding(format!(
                "a {message_length} byte message is past the {MOST_TAB_PROTOCOL_MESSAGE_BYTES} \
                 byte bound"
            )));
        }
        self.fill_to(LENGTH_PREFIX_BYTES + message_length)?;
        let message = rmp_serde::from_slice(
            &self.received_bytes[LENGTH_PREFIX_BYTES..LENGTH_PREFIX_BYTES + message_length],
        )
        .map_err(|failure| TabProtocolSocketFailure::Encoding(failure.to_string()));
        self.received_bytes
            .drain(..LENGTH_PREFIX_BYTES + message_length);
        message
    }

    /// The oldest descriptor received and not yet taken.
    pub fn take_attached_descriptor(
        &mut self,
    ) -> Result<DescriptorAMessageBrought, TabProtocolSocketFailure> {
        self.received_descriptors
            .pop_front()
            .ok_or(TabProtocolSocketFailure::MissingDescriptor)
    }

    fn fill_to(&mut self, wanted_bytes: usize) -> Result<(), TabProtocolSocketFailure> {
        let mut chunk = [0u8; 64 * 1024];
        while self.received_bytes.len() < wanted_bytes {
            if let Some(receive_deadline) = self.receive_deadline {
                let remaining = receive_deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
                }
                self.socket.set_read_timeout(Some(remaining))?;
            }
            let read = receive_with_descriptors(
                &mut self.socket,
                &mut chunk,
                &mut self.received_descriptors,
            )?;
            if read == 0 {
                return Err(if self.received_bytes.is_empty() {
                    TabProtocolSocketFailure::Ended
                } else {
                    TabProtocolSocketFailure::Io(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "the connection ended inside a message",
                    ))
                });
            }
            self.received_bytes.extend_from_slice(&chunk[..read]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
